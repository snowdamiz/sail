use std::{collections::BTreeMap, fs, io::Write, path::Path};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Evidence, ReceiptWitness, capture_witness, is_hex, one_artifact, process_terminal};
use crate::catalog::{Inventory, Observation, Run};

mod mac_zip;

const ARM64_REFERENCE: &str =
    include_str!("../../../incumbent/observations/electron-linux-arm64/deb-update/receipt.json");
const X64_REFERENCE: &str =
    include_str!("../../../incumbent/observations/electron-linux-x64/deb-update/receipt.json");
const APPIMAGE_REFERENCE: &str = include_str!(
    "../../../incumbent/observations/electron-linux-arm64/appimage-update/receipt.json"
);
const DEB_WITNESSES: &str = include_str!("../../../incumbent/runtime/deb-update-witnesses.json");
const APPIMAGE_WITNESSES: &str =
    include_str!("../../../incumbent/runtime/appimage-update-witnesses.json");
const MAC_WITNESSES: &str =
    include_str!("../../../incumbent/runtime/mac-zip-update-witnesses.json");
const FROM_VERSION: &str = "0.1.17";
const TO_VERSION: &str = "0.1.18";
const TO_SOURCE_SHA: &str = "8337252d5112501cc06bae39921b84c807c662fc";
const DISTRIBUTION: &str = "Debian 13.8";
const EXTRACT_AND_RUN: &str = "APPIMAGE_EXTRACT_AND_RUN=1";
const MAC_ZIP: &str = "macOS archive updater";

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum DesktopUpdateKind {
    Debian,
    AppImage,
    MacZip,
}

#[derive(Clone, Copy)]
struct Fixture {
    kind: DesktopUpdateKind,
    arch: &'static str,
}

impl Fixture {
    fn configuration(self) -> String {
        let package = match self.kind {
            DesktopUpdateKind::Debian => "deb-loopback-full-download",
            DesktopUpdateKind::AppImage => "appimage-extract-and-run-loopback-full-download",
            DesktopUpdateKind::MacZip => return "macos-27.0.1-arm64-zip-loopback".to_owned(),
        };
        format!("debian-13.8-{}-{package}", self.arch)
    }

    fn fixture_id(self) -> &'static str {
        match self.kind {
            DesktopUpdateKind::Debian => "debian-desktop-update",
            DesktopUpdateKind::AppImage => "arm64-appimage-update",
            DesktopUpdateKind::MacZip => "arm64-mac-zip-update",
        }
    }

    fn label(self) -> &'static str {
        match self.kind {
            DesktopUpdateKind::Debian => "Debian",
            DesktopUpdateKind::AppImage => "AppImage",
            DesktopUpdateKind::MacZip => "macOS archive",
        }
    }

    fn os_version(self) -> &'static str {
        match self.kind {
            DesktopUpdateKind::MacZip => "macOS 27.0.1",
            _ => DISTRIBUTION,
        }
    }

    fn archive_name(self, version: &str) -> String {
        match self.kind {
            DesktopUpdateKind::Debian => format!("Sail-{version}-{}.deb", self.arch),
            DesktopUpdateKind::AppImage => "Sail-arm64.AppImage".to_owned(),
            DesktopUpdateKind::MacZip => format!("Sail-{version}-arm64.zip"),
        }
    }

    fn reference(self) -> Result<Value> {
        Ok(serde_json::from_str(match (self.kind, self.arch) {
            (DesktopUpdateKind::Debian, "arm64") => ARM64_REFERENCE,
            (DesktopUpdateKind::Debian, "x64") => X64_REFERENCE,
            (DesktopUpdateKind::AppImage, "arm64") => APPIMAGE_REFERENCE,
            (DesktopUpdateKind::MacZip, "arm64") => return mac_zip::reference(),
            _ => anyhow::bail!("unsupported desktop updater configuration"),
        })?)
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Package {
    #[serde(alias = "asset")]
    name: String,
    sha256: String,
    sha512: String,
    size: u64,
    manifest_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    schema_version: u64,
    #[serde(alias = "containerSha256")]
    runtime_sha256: String,
    seed_database_sha256: String,
    fingerprints: Value,
    screenshots: BTreeMap<String, String>,
}

fn verify_process(
    process: &Value,
    state: &State,
    fixture: Fixture,
    expected: &Value,
) -> Result<()> {
    let label = fixture.label();
    ensure!(
        process["schemaVersion"] == 1
            && process["arch"] == fixture.arch
            && process["distribution"] == fixture.os_version()
            && state.schema_version == 1
            && is_hex(&state.runtime_sha256, 64),
        "{label} updater receipt has a different architecture or runtime identity"
    );
    for phase in ["before", "after"] {
        let release: Package = serde_json::from_value(expected["packages"][phase].clone())?;
        let captured: Package = serde_json::from_value(process["artifacts"][phase].clone())?;
        ensure!(
            captured == release,
            "{label} updater archive differs at {phase}"
        );
    }
    let fingerprints = match fixture.kind {
        DesktopUpdateKind::Debian => {
            verify_debian_install(process, fixture.arch, expected)?;
            &expected["stateFingerprints"]
        }
        DesktopUpdateKind::AppImage => {
            ensure!(
                process["execution"] == EXTRACT_AND_RUN
                    && process["installedAppImage"]
                        == json!({
                            "before": expected["packages"]["before"]["sha256"],
                            "afterChecksumRejection": expected["packages"]["before"]["sha256"],
                            "afterInstall": expected["packages"]["after"]["sha256"],
                        })
                    && process["transitions"]
                        == json!([
                            "checksum-mismatch",
                            "downloaded",
                            "appimage-relaunch",
                            "before-quit",
                        ]),
                "AppImage updater did not preserve and replace the matching executable"
            );
            &expected["payloadRecheck"]["fingerprints"]
        }
        DesktopUpdateKind::MacZip => {
            mac_zip::verify_install(process, state)?;
            &expected["stateFingerprints"]
        }
    };
    for phase in ["offered", "failed", "recovered", "ready"] {
        let mut step = expected["reportedStates"][phase].clone();
        step["enabled"] = json!(true);
        step["channel"] = json!("latest");
        ensure!(
            process["reportedStates"][phase] == step,
            "{label} updater reported an unexpected {phase} state"
        );
    }
    ensure!(
        process["before"] == expected["before"]
            && process["after"]
                == json!({
                    "version": TO_VERSION, "migration": 118, "protocol": 2,
                    "environmentIdentityPreserved": true, "sameRunAndMessages": true,
                    "runs": 1, "messages": 3, "automaticRelaunch": true,
                })
            && process["confirmationText"] == expected["confirmationText"]
            && state.seed_database_sha256 == expected["fixture"]["databaseSha256"]
            && state.fingerprints == *fingerprints,
        "{label} updater did not preserve the seed, backend or relaunch contract"
    );
    verify_feed(process, fixture, expected)
}

fn verify_debian_install(process: &Value, arch: &str, expected: &Value) -> Result<()> {
    let dpkg_arch = if arch == "arm64" { "arm64" } else { "amd64" };
    ensure!(
        process["packageInstall"]["appUid"]
            .as_u64()
            .is_some_and(|uid| uid > 0)
            && process["packageInstall"]["before"] == expected["packageInstall"]["before"]
            && process["packageInstall"]["after"] == expected["packageInstall"]["after"]
            && process["packageInstall"]["privilegeCommand"] == "sudo"
            && process["packageInstall"]["packageManager"] == "dpkg"
            && process["packageManagerTransitions"]
                == json!([
                    format!("upgrade sail:{dpkg_arch} {FROM_VERSION} {TO_VERSION}"),
                    format!("status installed sail:{dpkg_arch} {TO_VERSION}"),
                ])
            && process["transitions"]
                == json!([
                    "checksum-mismatch",
                    "downloaded",
                    "dpkg-install",
                    "before-quit"
                ]),
        "Debian updater did not reject, download, install and quit in order"
    );
    Ok(())
}

fn verify_feed(process: &Value, fixture: Fixture, expected: &Value) -> Result<()> {
    let label = fixture.label();
    let feed = &process["feed"];
    ensure!(
        feed["mode"] == expected["feed"]["mode"]
            && process["badManifestSha256"] == expected["feed"]["checksumControlManifestSha256"]
            && process["badManifestSha256"] != process["artifacts"]["after"]["manifestSha256"],
        "{label} updater did not use the pinned checksum control and loopback feed"
    );
    let requests: Vec<(String, u16, bool)> = serde_json::from_value(feed["requests"].clone())?;
    let manifest = match (fixture.kind, fixture.arch) {
        (DesktopUpdateKind::MacZip, _) => "/latest-mac.yml",
        (_, "arm64") => "/latest-linux-arm64.yml",
        _ => "/latest-linux.yml",
    };
    let package = format!("/{}", fixture.archive_name(TO_VERSION));
    let appimage = fixture.kind == DesktopUpdateKind::AppImage;
    let mut ranges = [false; 2];
    let mut corrupt_manifest_seen = false;
    let mut rejected_download_seen = false;
    let mut good_manifest_seen = false;
    let mut installed_download_seen = false;
    for (path, status, corrupt) in requests {
        match (path.as_str(), status, corrupt) {
            (path, 200, true) if path == manifest && !good_manifest_seen => {
                corrupt_manifest_seen = true;
            }
            (path, 416, true)
                if appimage
                    && path == package
                    && corrupt_manifest_seen
                    && !rejected_download_seen =>
            {
                ranges[0] = true;
            }
            (path, 200, true)
                if path == package && corrupt_manifest_seen && !rejected_download_seen =>
            {
                rejected_download_seen = true;
            }
            (path, 200, false) if path == manifest && rejected_download_seen => {
                good_manifest_seen = true;
            }
            (path, 416, false)
                if appimage
                    && path == package
                    && good_manifest_seen
                    && !installed_download_seen =>
            {
                ranges[1] = true;
            }
            (path, 200, false)
                if path == package && good_manifest_seen && !installed_download_seen =>
            {
                installed_download_seen = true;
            }
            _ => {
                anyhow::bail!("unexpected {label} updater feed request {path} with status {status}")
            }
        }
    }
    ensure!(
        installed_download_seen,
        "{label} updater did not retry the target download with the published manifest"
    );
    ensure!(
        !appimage || ranges == [true, true],
        "AppImage updater did not fall back to both full downloads after range rejection"
    );
    Ok(())
}

fn terminal(
    fixture: Fixture,
    state: &State,
    process_sha: &str,
    state_sha: &str,
) -> Result<Vec<u8>> {
    let install = match fixture.kind {
        DesktopUpdateKind::Debian => "Published retry installed with dpkg and relaunched.",
        DesktopUpdateKind::AppImage => "Full download replaced AppImage and relaunched.",
        DesktopUpdateKind::MacZip => "Verified ZIP replaced the app and relaunched.",
    };
    let witness = match fixture.kind {
        DesktopUpdateKind::MacZip => "Runtime witness",
        _ => "Container witness",
    };
    let rows = [
        format!("Sail published {} updater", fixture.label()),
        format!(
            "{} / {} / v{FROM_VERSION} to v{TO_VERSION}",
            fixture.os_version(),
            fixture.arch
        ),
        format!("{witness} {}", &state.runtime_sha256[..16]),
        "Update offered. Bad checksum rejected.".to_owned(),
        install.to_owned(),
        "Original environment, reply and saved run preserved.".to_owned(),
    ];
    process_terminal::encode(
        &rows,
        &[
            ("SailBoot", &state.runtime_sha256),
            ("SailTranscriptSha256", process_sha),
            ("SailStateSha256", state_sha),
        ],
    )
}

pub(crate) fn render_desktop_update_terminal(directory: &Path) -> Result<()> {
    let process_bytes = fs::read(directory.join("process.json"))?;
    let state_bytes = fs::read(directory.join("state.json"))?;
    let process: Value = serde_json::from_slice(&process_bytes)?;
    let state: State = serde_json::from_slice(&state_bytes)?;
    let arch = match process["arch"].as_str() {
        Some("arm64") => "arm64",
        Some("x64") => "x64",
        _ => anyhow::bail!("unsupported desktop updater architecture"),
    };
    let kind = match process["execution"].as_str() {
        Some(EXTRACT_AND_RUN) => DesktopUpdateKind::AppImage,
        Some(MAC_ZIP) => DesktopUpdateKind::MacZip,
        None if process["execution"].is_null() => DesktopUpdateKind::Debian,
        _ => anyhow::bail!("unsupported desktop updater execution mode"),
    };
    let fixture = Fixture { kind, arch };
    verify_process(&process, &state, fixture, &fixture.reference()?)?;
    let bytes = terminal(
        fixture,
        &state,
        &format!("{:x}", Sha256::digest(process_bytes)),
        &format!("{:x}", Sha256::digest(state_bytes)),
    )?;
    fs::File::create_new(directory.join("terminal.png"))?.write_all(&bytes)?;
    Ok(())
}

pub(crate) fn verify_desktop_update(
    evidence: &Evidence,
    inventory: &Inventory,
    observation: &Observation,
) -> Result<DesktopUpdateKind> {
    let (arch, kinds): (_, &[_]) = match observation.cell.platform_id.as_str() {
        "electron-linux-arm64" => (
            "arm64",
            &[DesktopUpdateKind::Debian, DesktopUpdateKind::AppImage],
        ),
        "electron-linux-x64" => ("x64", &[DesktopUpdateKind::Debian]),
        "electron-macos-arm64" => ("arm64", &[DesktopUpdateKind::MacZip]),
        _ => anyhow::bail!("unsupported desktop updater platform"),
    };
    let fixture = kinds
        .iter()
        .copied()
        .map(|kind| Fixture { kind, arch })
        .find(|fixture| fixture.configuration() == observation.configuration_id)
        .context("unsupported desktop updater configuration")?;
    let label = fixture.label();
    let expected = fixture.reference()?;
    let [first, repeat] = observation.runs.as_slice() else {
        anyhow::bail!("expected two {label} updater installations");
    };
    let file = match observation.cell.state.as_str() {
        "available" => "update-available.png",
        "failed-recovery" => "update-rejected.png",
        "installed" => "update-reopened.png",
        state => anyhow::bail!("unknown {label} updater state {state}"),
    };
    ensure!(
        observation.cell.entrypoint == "settings"
            && first.role == "incumbent-first"
            && repeat.role == "incumbent-repeat"
            && first.environment == repeat.environment,
        "{label} updater reference entrypoint or roles differ"
    );
    let predecessor = &expected["packages"]["before"];
    let archive: Package = serde_json::from_value(predecessor.clone())?;
    let archive_name = fixture.archive_name(FROM_VERSION);
    let source_digest = predecessor["sha256"]
        .as_str()
        .context("missing predecessor digest")?;
    ensure!(
        archive.name == archive_name
            && predecessor["release"] == inventory.github_release.tag_name
            && predecessor["sourceSha"] == inventory.incumbent_source_sha
            && expected["packages"]["after"]["sourceSha"] == TO_SOURCE_SHA
            && expected["packages"]["after"]["release"] == format!("v{TO_VERSION}")
            && inventory
                .github_release
                .assets
                .iter()
                .any(|asset| asset.name == archive_name
                    && asset.digest == format!("sha256:{source_digest}")),
        "{label} updater archive identity differs from the release inventory"
    );
    let witnesses: BTreeMap<String, ReceiptWitness> = serde_json::from_str(match fixture.kind {
        DesktopUpdateKind::Debian => DEB_WITNESSES,
        DesktopUpdateKind::AppImage => APPIMAGE_WITNESSES,
        DesktopUpdateKind::MacZip => MAC_WITNESSES,
    })?;
    let verify = |run: &Run| -> Result<State> {
        ensure!(
            run.fixture_id == fixture.fixture_id()
                && run.server_implementation == "Node"
                && run.environment.os_version.as_deref() == Some(fixture.os_version())
                && run.environment.arch.as_deref() == Some(arch)
                && run.environment.client_version.as_deref() == Some(FROM_VERSION)
                && run.environment.origin.as_deref() == Some("desktop loopback feed")
                && run.environment.connection_mode.as_deref() == Some("loopback")
                && run.environment.installer_asset_digest.as_deref() == Some(source_digest),
            "{label} updater run provenance disagrees with its release or configuration"
        );
        let transcript = one_artifact(&run.artifacts, "process-transcript")?;
        let receipt = one_artifact(&run.artifacts, "state-receipt")?;
        let terminal_image = one_artifact(&run.artifacts, "terminal-screenshot")?;
        let screenshot = one_artifact(&run.artifacts, "updater-screenshot")?;
        let process: Value = super::read_json(&evidence.resolve(&transcript.path)?)?;
        let state: State = super::read_json(&evidence.resolve(&receipt.path)?)?;
        verify_process(&process, &state, fixture, &expected)?;
        let witness = witnesses
            .get(&state.runtime_sha256)
            .with_context(|| format!("missing observed {label} updater witness"))?;
        ensure!(
            witness.process_sha256 == transcript.sha256 && witness.state_sha256 == receipt.sha256,
            "{label} updater receipts disagree with their observed installation"
        );
        ensure!(
            state.screenshots.get(&observation.cell.state) == Some(&screenshot.sha256)
                && screenshot.path.file_name().is_some_and(|name| name == file)
                && screenshot.path.parent() == receipt.path.parent(),
            "{label} updater screenshot does not show the claimed phase"
        );
        let scale = if fixture.kind == DesktopUpdateKind::MacZip {
            2
        } else {
            1
        };
        capture_witness::verify_png(
            &evidence.resolve(&screenshot.path)?,
            1100 * scale,
            780 * scale,
        )?;
        ensure!(
            fs::read(evidence.resolve(&terminal_image.path)?)?
                == terminal(fixture, &state, &transcript.sha256, &receipt.sha256)?,
            "{label} updater terminal image disagrees with its witnessed report"
        );
        Ok(state)
    };
    ensure!(
        verify(first)?.runtime_sha256 != verify(repeat)?.runtime_sha256,
        "{label} updater references reuse one installation"
    );
    Ok(fixture.kind)
}
