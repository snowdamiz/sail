use std::{collections::BTreeMap, fs, io::Write, path::Path};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Evidence, ReceiptWitness, capture_witness, is_hex, one_artifact, process_terminal};
use crate::catalog::{Inventory, Observation, Run};

const ARM64_REFERENCE: &str =
    include_str!("../../../incumbent/observations/electron-linux-arm64/deb-update/receipt.json");
const X64_REFERENCE: &str =
    include_str!("../../../incumbent/observations/electron-linux-x64/deb-update/receipt.json");
const WITNESSES: &str = include_str!("../../../incumbent/runtime/deb-update-witnesses.json");
const FROM_VERSION: &str = "0.1.17";
const TO_VERSION: &str = "0.1.18";
const TO_SOURCE_SHA: &str = "8337252d5112501cc06bae39921b84c807c662fc";
const DISTRIBUTION: &str = "Debian 13.8";

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Package {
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
    container_sha256: String,
    seed_database_sha256: String,
    fingerprints: Value,
    screenshots: BTreeMap<String, String>,
}

fn reference(arch: &str) -> Result<Value> {
    Ok(serde_json::from_str(match arch {
        "arm64" => ARM64_REFERENCE,
        "x64" => X64_REFERENCE,
        _ => anyhow::bail!("unsupported Debian package architecture {arch}"),
    })?)
}

fn verify_process(process: &Value, state: &State, arch: &str, expected: &Value) -> Result<()> {
    ensure!(
        process["schemaVersion"] == 1
            && process["arch"] == arch
            && process["distribution"] == DISTRIBUTION
            && state.schema_version == 1
            && is_hex(&state.container_sha256, 64),
        "Debian updater receipt has a different architecture or runtime identity"
    );
    for phase in ["before", "after"] {
        let release: Package = serde_json::from_value(expected["packages"][phase].clone())?;
        let captured: Package = serde_json::from_value(process["artifacts"][phase].clone())?;
        ensure!(
            captured == release
                && process["packageInstall"][phase] == expected["packageInstall"][phase],
            "Debian updater archive or installed payload differs at {phase}"
        );
    }
    let dpkg_arch = if arch == "arm64" { "arm64" } else { "amd64" };
    ensure!(
        process["packageInstall"]["appUid"]
            .as_u64()
            .is_some_and(|uid| uid > 0)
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
    for phase in ["offered", "failed", "recovered", "ready"] {
        let mut step = expected["reportedStates"][phase].clone();
        step["enabled"] = json!(true);
        step["channel"] = json!("latest");
        ensure!(
            process["reportedStates"][phase] == step,
            "Debian updater reported an unexpected {phase} state"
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
            && state.fingerprints == expected["stateFingerprints"],
        "Debian updater did not preserve the seed, backend or relaunch contract"
    );
    verify_feed(process, arch, expected)
}

fn verify_feed(process: &Value, arch: &str, expected: &Value) -> Result<()> {
    let feed = &process["feed"];
    ensure!(
        feed["mode"] == expected["feed"]["mode"]
            && process["badManifestSha256"] == expected["feed"]["checksumControlManifestSha256"]
            && process["badManifestSha256"] != process["artifacts"]["after"]["manifestSha256"],
        "Debian updater did not use the pinned checksum control and loopback feed"
    );
    let requests: Vec<(String, u16, bool)> = serde_json::from_value(feed["requests"].clone())?;
    let manifest = if arch == "arm64" {
        "/latest-linux-arm64.yml"
    } else {
        "/latest-linux.yml"
    };
    let package = format!("/Sail-{TO_VERSION}-{arch}.deb");
    let mut corrupt_manifest_seen = false;
    let mut rejected_download_seen = false;
    let mut good_manifest_seen = false;
    let mut installed_download_seen = false;
    for (path, status, corrupt) in requests {
        ensure!(
            status == 200,
            "Debian updater did not receive a full download"
        );
        match (path.as_str(), corrupt) {
            (path, true) if path == manifest && !good_manifest_seen => {
                corrupt_manifest_seen = true;
            }
            (path, true) if path == package && corrupt_manifest_seen && !rejected_download_seen => {
                rejected_download_seen = true;
            }
            (path, false) if path == manifest && rejected_download_seen => {
                good_manifest_seen = true;
            }
            (path, false) if path == package && good_manifest_seen && !installed_download_seen => {
                installed_download_seen = true;
            }
            _ => anyhow::bail!("unexpected Debian updater feed request {path}"),
        }
    }
    ensure!(
        installed_download_seen,
        "Debian updater did not retry the target download with the published manifest"
    );
    Ok(())
}

fn terminal(arch: &str, state: &State, process_sha: &str, state_sha: &str) -> Result<Vec<u8>> {
    let rows = [
        "Sail published Debian updater".to_owned(),
        format!("{DISTRIBUTION} / {arch} / v{FROM_VERSION} to v{TO_VERSION}"),
        format!("Container witness {}", &state.container_sha256[..16]),
        "Update offered. Bad checksum rejected.".to_owned(),
        "Published retry installed with dpkg and relaunched.".to_owned(),
        "Original environment, reply and saved run preserved.".to_owned(),
    ];
    process_terminal::encode(
        &rows,
        &[
            ("SailBoot", &state.container_sha256),
            ("SailTranscriptSha256", process_sha),
            ("SailStateSha256", state_sha),
        ],
    )
}

pub(crate) fn render_deb_update_terminal(directory: &Path) -> Result<()> {
    let process_bytes = fs::read(directory.join("process.json"))?;
    let state_bytes = fs::read(directory.join("state.json"))?;
    let process: Value = serde_json::from_slice(&process_bytes)?;
    let state: State = serde_json::from_slice(&state_bytes)?;
    let arch = process["arch"]
        .as_str()
        .context("missing Debian updater arch")?;
    verify_process(&process, &state, arch, &reference(arch)?)?;
    let bytes = terminal(
        arch,
        &state,
        &format!("{:x}", Sha256::digest(process_bytes)),
        &format!("{:x}", Sha256::digest(state_bytes)),
    )?;
    fs::File::create_new(directory.join("terminal.png"))?.write_all(&bytes)?;
    Ok(())
}

pub(crate) fn verify_deb_update(
    evidence: &Evidence,
    inventory: &Inventory,
    observation: &Observation,
) -> Result<()> {
    let arch = match observation.cell.platform_id.as_str() {
        "electron-linux-arm64" => "arm64",
        "electron-linux-x64" => "x64",
        _ => anyhow::bail!("Debian updater requires a Linux Electron platform"),
    };
    let expected = reference(arch)?;
    let [first, repeat] = observation.runs.as_slice() else {
        anyhow::bail!("expected two Debian updater installations");
    };
    let file = match observation.cell.state.as_str() {
        "available" => "update-available.png",
        "failed-recovery" => "update-rejected.png",
        "installed" => "update-reopened.png",
        state => anyhow::bail!("unknown Debian updater state {state}"),
    };
    ensure!(
        observation.cell.entrypoint == "settings"
            && observation.configuration_id
                == format!("debian-13.8-{arch}-deb-loopback-full-download")
            && first.role == "incumbent-first"
            && repeat.role == "incumbent-repeat"
            && first.environment == repeat.environment,
        "Debian updater reference configuration or roles differ"
    );
    let predecessor = &expected["packages"]["before"];
    let archive_name = format!("Sail-{FROM_VERSION}-{arch}.deb");
    let source_digest = predecessor["sha256"]
        .as_str()
        .context("missing predecessor digest")?;
    ensure!(
        predecessor["name"] == archive_name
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
        "Debian updater archive identity differs from the release inventory"
    );
    let witnesses: BTreeMap<String, ReceiptWitness> = serde_json::from_str(WITNESSES)?;
    let verify = |run: &Run| -> Result<State> {
        ensure!(
            run.fixture_id == "debian-desktop-update"
                && run.server_implementation == "Node"
                && run.environment.os_version.as_deref() == Some(DISTRIBUTION)
                && run.environment.arch.as_deref() == Some(arch)
                && run.environment.client_version.as_deref() == Some(FROM_VERSION)
                && run.environment.origin.as_deref() == Some("desktop loopback feed")
                && run.environment.connection_mode.as_deref() == Some("loopback")
                && run.environment.installer_asset_digest.as_deref() == Some(source_digest),
            "Debian updater run provenance disagrees with its release or configuration"
        );
        let transcript = one_artifact(&run.artifacts, "process-transcript")?;
        let receipt = one_artifact(&run.artifacts, "state-receipt")?;
        let terminal_image = one_artifact(&run.artifacts, "terminal-screenshot")?;
        let screenshot = one_artifact(&run.artifacts, "updater-screenshot")?;
        let process: Value = super::read_json(&evidence.resolve(&transcript.path)?)?;
        let state: State = super::read_json(&evidence.resolve(&receipt.path)?)?;
        verify_process(&process, &state, arch, &expected)?;
        let witness = witnesses
            .get(&state.container_sha256)
            .context("missing observed Debian updater witness")?;
        ensure!(
            witness.process_sha256 == transcript.sha256 && witness.state_sha256 == receipt.sha256,
            "Debian updater receipts disagree with their observed installation"
        );
        ensure!(
            state.screenshots.get(&observation.cell.state) == Some(&screenshot.sha256)
                && screenshot.path.file_name().is_some_and(|name| name == file)
                && screenshot.path.parent() == receipt.path.parent(),
            "Debian updater screenshot does not show the claimed phase"
        );
        capture_witness::verify_png(&evidence.resolve(&screenshot.path)?, 1100, 780)?;
        ensure!(
            fs::read(evidence.resolve(&terminal_image.path)?)?
                == terminal(arch, &state, &transcript.sha256, &receipt.sha256)?,
            "Debian updater terminal image disagrees with its witnessed report"
        );
        Ok(state)
    };
    ensure!(
        verify(first)?.container_sha256 != verify(repeat)?.container_sha256,
        "Debian updater references reuse one installation"
    );
    Ok(())
}
