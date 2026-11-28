use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::{FROM_VERSION, MAC_ZIP, State, TO_VERSION, is_hex};

const BASELINE: &str = include_str!(
    "../../../../incumbent/observations/electron-macos-arm64/archive-update/receipt.json"
);
const BEFORE_ASAR: &str = "79f7bb0f0cae130f6fd90bdcc2cdfea7d07942c7e5488917dbdcf37529b43ffb";
const AFTER_ASAR: &str = "1eba0b549a9613f3cba01f6b529fa77029df34933c69f9c4fb157b20c6b5d6ba";
const SEED: &str = "84b10b976c546179059ed6200c7e6e5ef2c883ee9cbf6795c0c85c2995f1adbd";

pub(super) fn reference() -> Result<Value> {
    let archived: Value = serde_json::from_str(BASELINE)?;
    let package = |version| {
        let name = format!("Sail-{version}-arm64.zip");
        let release = &archived["assets"][version];
        let archive = &release["assets"][&name];
        json!({
            "name": name, "size": archive["size"], "sha256": archive["sha256"],
            "sha512": archive["sha512"], "manifestSha256": release["assets"]["latest-mac.yml"]["sha256"],
            "release": release["tag"], "sourceSha": release["sourceSha"],
        })
    };
    let observed = |phase| {
        let step = &archived["steps"][phase];
        json!({
            "enabled": step["enabled"], "status": step["status"], "channel": step["channel"],
            "currentVersion": step["currentVersion"], "availableVersion": step["availableVersion"],
            "downloadedVersion": step["downloadedVersion"], "errorContext": step["errorContext"],
            "canRetry": step["canRetry"],
        })
    };
    let fingerprint = &archived["state"]["fingerprints"];
    Ok(json!({
        "fixture": {"databaseSha256": SEED},
        "packages": {"before": package(FROM_VERSION), "after": package(TO_VERSION)},
        "before": {"version": FROM_VERSION, "migration": 118},
        "reportedStates": {
            "offered": observed("available"), "failed": observed("checksumRejected"),
            "recovered": observed("retryOffered"), "ready": observed("downloaded"),
        },
        "confirmationText": archived["steps"]["confirmation"],
        "feed": {
            "mode": "packaged test-feed override to a loopback mirror",
            "checksumControlManifestSha256": archived["changedChecksumManifestSha256"],
        },
        "stateFingerprints": {
            "before": fingerprint, "afterChecksumRejection": fingerprint, "afterInstall": fingerprint,
        },
    }))
}

pub(super) fn verify_install(process: &Value, state: &State) -> Result<()> {
    let bundle = |sha| json!({"asarSha256": sha, "entries": 327});
    ensure!(
        process["execution"] == MAC_ZIP
            && process["packageInstall"]
                == json!({
                    "before": bundle(BEFORE_ASAR),
                    "afterChecksumRejection": bundle(BEFORE_ASAR),
                    "afterInstall": bundle(AFTER_ASAR),
                })
            && process["checksumRejection"] == "archive-checksum"
            && process["installedBundleDirectoryMode"] == "0700",
        "macOS ZIP updater did not preserve and replace the matching bundle"
    );
    let owners = &process["owners"];
    ensure!(
        owners["before"] == state.runtime_sha256
            && owners["after"].as_str().is_some_and(|sha| is_hex(sha, 64))
            && owners["before"] != owners["after"]
            && process["reopenedThroughLaunchServices"] == true,
        "macOS ZIP updater did not reopen through the relaunched runtime"
    );
    Ok(())
}
