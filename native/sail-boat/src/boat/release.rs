use crate::process::command;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{cmp::Ordering, path::Path, time::Duration};
use tokio::{process::Child, time::Instant};

pub(super) const SELF_UPDATE_TIMEOUT: Duration = Duration::from_secs(120);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const SPAWN_BUSY_RETRY_CAP: Duration = Duration::from_secs(2);

pub(super) async fn spawn_with_busy_retry(
    cmd: &mut tokio::process::Command,
    deadline: Instant,
) -> std::io::Result<Child> {
    let busy_deadline = deadline.min(Instant::now() + SPAWN_BUSY_RETRY_CAP);
    loop {
        match cmd.spawn() {
            Err(error) if is_spawn_busy(&error) && Instant::now() < busy_deadline => {
                tokio::time::sleep_until(
                    (Instant::now() + Duration::from_millis(20)).min(busy_deadline),
                )
                .await;
            }
            result => return result,
        }
    }
}

pub(super) async fn output_with_timeout(
    cmd: &mut tokio::process::Command,
    timeout: Duration,
    context: &str,
) -> Result<(bool, String, String)> {
    let deadline = Instant::now() + timeout;
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let out = tokio::time::timeout_at(deadline, async {
        spawn_with_busy_retry(cmd, deadline)
            .await?
            .wait_with_output()
            .await
    })
    .await
    .map_err(|_| anyhow!("{context} timed out"))?
    .with_context(|| context.to_owned())?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

pub(super) fn is_spawn_busy(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::ExecutableFileBusy {
        return true;
    }
    #[cfg(windows)]
    if err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5 | 32))
    {
        return true;
    }
    false
}

pub(super) async fn run_boat_raw(
    bin: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(bool, String, String)> {
    let mut cmd = command(bin);
    cmd.args(args).env("BOAT_NO_UPDATE", "1").kill_on_drop(true);
    output_with_timeout(&mut cmd, timeout, "running boat CLI").await
}

pub(super) async fn probe_version(bin: &Path) -> Result<String> {
    let (ok, stdout, stderr) = run_boat_raw(bin, &["--version"], VERSION_PROBE_TIMEOUT).await?;
    anyhow::ensure!(
        ok,
        "boat --version failed: {}",
        if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        }
    );
    parse_version(&stdout).ok_or_else(|| anyhow!("could not parse boat --version output: {stdout}"))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SelfUpdateOutcome {
    UpToDate,
    Updated,
    Unsupported,
}

pub(super) fn parse_self_update(ok: bool, stdout: &str, stderr: &str) -> Result<SelfUpdateOutcome> {
    if ok {
        let line = stdout
            .lines()
            .rev()
            .find(|l| l.trim_start().starts_with('{'))
            .ok_or_else(|| anyhow!("boat self-update printed no JSON"))?;
        let value: Value = serde_json::from_str(line).context("parsing boat self-update JSON")?;
        return match value["event"].as_str() {
            Some("up_to_date") => Ok(SelfUpdateOutcome::UpToDate),
            Some("updated") => Ok(SelfUpdateOutcome::Updated),
            other => bail!("unexpected boat self-update event: {other:?}"),
        };
    }

    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    let is_unsupported = [
        "unrecognized subcommand",
        "unknown subcommand",
        "unknown command",
        "unrecognized command",
        "no such subcommand",
        "invalid subcommand",
        "\"unknown_command\"",
        "\"unsupported\"",
    ]
    .iter()
    .any(|needle| combined.contains(needle));

    if is_unsupported {
        return Ok(SelfUpdateOutcome::Unsupported);
    }

    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    bail!("boat self-update failed: {detail}")
}

fn parse_version(stdout: &str) -> Option<String> {
    let line = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let rest = if let Some(after) = line
        .strip_prefix("boat")
        .or_else(|| line.strip_prefix("BOAT"))
    {
        if after.is_empty() || after.starts_with(char::is_whitespace) {
            after.trim_start()
        } else {
            line
        }
    } else {
        line
    };
    let token = rest.split_whitespace().next()?;
    let version = token.strip_prefix('v').unwrap_or(token);
    parse_semver(version)?;
    Some(version.to_owned())
}

#[derive(Debug, PartialEq, Eq)]
struct Semver<'a> {
    core: [&'a str; 3],
    pre: Option<&'a str>,
}

fn numeric(identifier: &str) -> bool {
    !identifier.is_empty() && identifier.bytes().all(|b| b.is_ascii_digit())
}

fn valid_number(identifier: &str) -> bool {
    numeric(identifier) && (identifier.len() == 1 || !identifier.starts_with('0'))
}

fn valid_identifiers(identifiers: &str) -> bool {
    identifiers
        .split('.')
        .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn compare_number(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn parse_semver(input: &str) -> Option<Semver<'_>> {
    let without_build = match input.split_once('+') {
        Some((version, build)) if valid_identifiers(build) => version,
        Some(_) => return None,
        None => input,
    };
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p))
            if valid_identifiers(p) && p.split('.').all(|id| !numeric(id) || valid_number(id)) =>
        {
            (c, Some(p))
        }
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let core = [parts.next()?, parts.next()?, parts.next()?];
    if parts.next().is_some() || !core.iter().all(|part| valid_number(part)) {
        return None;
    }
    Some(Semver { core, pre })
}

pub(super) fn compare_semver(a: &str, b: &str) -> Option<Ordering> {
    let a = parse_semver(a)?;
    let b = parse_semver(b)?;
    let base = a
        .core
        .into_iter()
        .zip(b.core)
        .map(|(a, b)| compare_number(a, b))
        .find(|order| *order != Ordering::Equal)
        .unwrap_or(Ordering::Equal);
    if base != Ordering::Equal {
        return Some(base);
    }
    Some(match (a.pre, b.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(ap), Some(bp)) => {
            let mut ai = ap.split('.');
            let mut bi = bp.split('.');
            loop {
                match (ai.next(), bi.next()) {
                    (None, None) => break Ordering::Equal,
                    (None, Some(_)) => break Ordering::Less,
                    (Some(_), None) => break Ordering::Greater,
                    (Some(x), Some(y)) => {
                        let ord = match (numeric(x), numeric(y)) {
                            (true, true) => compare_number(x, y),
                            (true, false) => Ordering::Less,
                            (false, true) => Ordering::Greater,
                            (false, false) => x.cmp(y),
                        };
                        if ord != Ordering::Equal {
                            break ord;
                        }
                    }
                }
            }
        }
    })
}

pub(super) fn platform_id() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("darwin-arm64"),
        ("macos", "x86_64") => Ok("darwin-x64"),
        ("linux", "aarch64") => Ok("linux-arm64"),
        ("linux", "x86_64") => Ok("linux-x64"),
        ("windows", "x86_64") => Ok("windows-x64"),
        (os, arch) => bail!("unsupported platform: {os}-{arch}"),
    }
}

pub(super) fn asset_name(platform: &str) -> String {
    if platform.starts_with("windows-") {
        format!("boat-{platform}.exe")
    } else {
        format!("boat-{platform}")
    }
}

fn parse_sha256sums(contents: &str, asset: &str) -> Result<String> {
    let mut matched: Option<String> = None;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut split = line.split_whitespace();
        let Some(hash) = split.next() else { continue };
        let Some(raw_name) = split.next() else {
            continue;
        };
        if split.next().is_some() {
            continue;
        }
        let name = raw_name.strip_prefix('*').unwrap_or(raw_name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name != asset {
            continue;
        }
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("checksum integrity error: invalid SHA-256 entry for {asset}");
        }
        if matched.is_some() {
            bail!("checksum integrity error: duplicate SHA-256 entries for {asset}");
        }
        matched = Some(hash.to_ascii_lowercase());
    }
    matched.ok_or_else(|| anyhow!("checksum integrity error: no SHA-256 entry for {asset}"))
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn sanitize_error(err: &anyhow::Error) -> String {
    let text = format!("{err:#}").to_ascii_lowercase();
    if text.contains("timed out") || text.contains("timeout") {
        "Boat CLI update timed out.".to_owned()
    } else if text.contains("checksum") || text.contains("integrity") {
        "Downloaded Boat CLI failed integrity verification.".to_owned()
    } else if text.contains("unsupported platform") {
        "Automatic Boat CLI downloads are not available for this platform.".to_owned()
    } else if text.contains("verifying updated") || text.contains("verifying downloaded") {
        "Updated Boat CLI failed verification.".to_owned()
    } else if text.contains("network error")
        || text.contains("dns")
        || text.contains("connection refused")
        || text.contains("error sending request")
    {
        "Could not reach boat.dev to check for Boat CLI updates.".to_owned()
    } else {
        "Could not update the Boat CLI.".to_owned()
    }
}

pub(super) async fn verified_download(download_base_url: &str) -> Result<impl AsRef<[u8]>> {
    let platform = platform_id()?;
    let asset = asset_name(platform);
    let base = download_base_url.trim_end_matches('/');
    let checksum_url =
        format!("{base}/api/boat/cli/download?platform={platform}&channel=prod&integrity=sha256");
    let binary_url = format!("{base}/api/boat/cli/download?platform={platform}&channel=prod");

    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .context("building HTTP client for Boat CLI download")?;

    let sums_resp = client
        .get(&checksum_url)
        .send()
        .await
        .context("network error fetching Boat CLI checksums")?;
    if !sums_resp.status().is_success() {
        bail!(
            "network error: checksum endpoint returned HTTP {}",
            sums_resp.status()
        );
    }
    let sums_text = sums_resp
        .text()
        .await
        .context("network error reading Boat CLI checksums")?;
    let expected_sha256 = parse_sha256sums(&sums_text, &asset)?;

    let bin_resp = client
        .get(&binary_url)
        .send()
        .await
        .context("network error downloading Boat CLI")?;
    if !bin_resp.status().is_success() {
        bail!(
            "network error: download endpoint returned HTTP {}",
            bin_resp.status()
        );
    }
    let bytes = bin_resp
        .bytes()
        .await
        .context("network error reading Boat CLI binary")?;

    let actual_sha256 = sha256_hex(&bytes);
    if actual_sha256 != expected_sha256 {
        bail!("checksum mismatch for {asset}");
    }

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_version_strings() {
        assert_eq!(parse_version("boat 1.0.111\n"), Some("1.0.111".into()));
        assert_eq!(
            parse_version("boat v1.2.3-rc.1+abc\n"),
            Some("1.2.3-rc.1+abc".into())
        );
        assert_eq!(parse_version("1.0.0-fake\n"), Some("1.0.0-fake".into()));
        assert_eq!(
            parse_version("boat 1.0.111 (extra)"),
            Some("1.0.111".into())
        );
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("boat notaversion"), None);
        for invalid in ["01.0.0", "1.0.0-01", "1.0.0+", "1.0.0+a..b"] {
            assert_eq!(parse_version(invalid), None);
        }
    }

    #[test]
    fn compares_semver_correctly() {
        assert_eq!(
            compare_semver("1.0.0-99999999999999999999", "1.0.0-100000000000000000000"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_semver("1.0.111", "1.0.110"),
            Some(Ordering::Greater)
        );
        assert_eq!(compare_semver("1.0.110", "1.0.111"), Some(Ordering::Less));
        assert_eq!(compare_semver("1.0.111", "1.0.111"), Some(Ordering::Equal));
        assert_eq!(
            compare_semver("1.0.0", "1.0.0-beta.1"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver("1.0.0-beta.2", "1.0.0-beta.10"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_semver("1.0.0-1", "1.0.0-alpha"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_semver("1.0.0+build1", "1.0.0+build2"),
            Some(Ordering::Equal)
        );
    }

    #[test]
    fn parses_self_update_responses() {
        assert_eq!(
            parse_self_update(true, "{\"event\":\"up_to_date\"}\n", "").unwrap(),
            SelfUpdateOutcome::UpToDate
        );
        assert_eq!(
            parse_self_update(
                true,
                "checking...\n{\"event\":\"updated\",\"version\":\"1.0.111\"}\n",
                ""
            )
            .unwrap(),
            SelfUpdateOutcome::Updated
        );
        assert_eq!(
            parse_self_update(false, "", "error: unrecognized subcommand 'self-update'").unwrap(),
            SelfUpdateOutcome::Unsupported
        );
        assert_eq!(
            parse_self_update(
                false,
                "",
                "{\"code\":\"unknown_command\",\"error\":\"nope\"}"
            )
            .unwrap(),
            SelfUpdateOutcome::Unsupported
        );
        assert!(parse_self_update(false, "", "connection reset by peer").is_err());
    }

    #[test]
    fn validates_sha256sums_strictly() {
        let valid_hash = "a".repeat(64);
        let sums = format!(
            "{valid_hash}  boat-darwin-arm64\n{}  boat-linux-x64\n",
            "b".repeat(64)
        );
        assert_eq!(
            parse_sha256sums(&sums, "boat-darwin-arm64").unwrap(),
            valid_hash
        );

        let with_star = format!("{} *./boat-windows-x64.exe\n", "C".repeat(64));
        assert_eq!(
            parse_sha256sums(&with_star, "boat-windows-x64.exe").unwrap(),
            "c".repeat(64)
        );

        assert!(parse_sha256sums(&sums, "boat-missing").is_err());
        let duplicate =
            format!("{valid_hash}  boat-darwin-arm64\n{valid_hash}  boat-darwin-arm64\n");
        assert!(parse_sha256sums(&duplicate, "boat-darwin-arm64").is_err());
        let short = "abcd  boat-darwin-arm64\n";
        assert!(parse_sha256sums(short, "boat-darwin-arm64").is_err());
    }
}
