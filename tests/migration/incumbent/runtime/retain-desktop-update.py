import argparse
from base64 import b64encode
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from zipfile import ZipFile

from check import compare_bundle
from upgrade_state import recorded_state, state_fingerprint


BEFORE = "0.1.17"
AFTER = "0.1.18"
PHASE_SCREENSHOTS = {
    "available": "update-available.png",
    "failed-recovery": "update-rejected.png",
    "installed": "update-reopened.png",
}
UPDATER_FIELDS = (
    "enabled", "status", "channel", "currentVersion", "availableVersion",
    "downloadedVersion", "errorContext", "canRetry",
)


def digest(path, algorithm="sha256"):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, algorithm).hexdigest()


def manifest(directory, name, archive):
    document = (directory / name).read_bytes()
    checksum, size = re.search(
        rb"url: " + re.escape(archive.name.encode()) + rb"\n    sha512: (\S+)\n    size: (\d+)",
        document,
    ).groups()
    sha256 = digest(archive)
    listed, = [
        row.split()[0]
        for row in (directory / "SHA256SUMS").read_text().splitlines()
        if row.split()[-1] == archive.name
    ]
    assert listed == sha256
    assert int(size) == archive.stat().st_size
    assert checksum == b64encode(bytes.fromhex(digest(archive, "sha512")))
    return {
        "name": archive.name, "sha256": sha256, "sha512": checksum.decode(), "size": int(size),
        "manifestSha256": hashlib.sha256(document).hexdigest(),
    }, document


def bundled_asar(archive):
    with subprocess.Popen(["tar", "-xOf", archive, "data.tar.xz"], stdout=subprocess.PIPE) as outer:
        with subprocess.Popen(
            ["tar", "-xOf", "-", "./opt/Sail (Beta)/resources/app.asar"],
            stdin=outer.stdout, stdout=subprocess.PIPE,
        ) as inner:
            outer.stdout.close()
            sha = hashlib.file_digest(inner.stdout, "sha256").hexdigest()
            assert inner.wait() == 0 and outer.wait() == 0
    return sha


def zip_bundle(archive):
    with ZipFile(archive) as zipped:
        names = zipped.namelist()
        roots = {Path(name).parts[0] for name in names}
        root, = roots
        assert len(names) == len(set(names))
        assert f"{root}/" in names
        with zipped.open(f"{root}/Contents/Resources/app.asar") as stream:
            return {"asarSha256": hashlib.file_digest(stream, "sha256").hexdigest(), "entries": len(names) - 1}


def archive_receipts(args):
    dpkg_arch = {"arm64": "arm64", "x64": "amd64"}[args.arch]
    manifest_name = (
        "latest-mac.yml" if args.mac_zip
        else "latest-linux-arm64.yml" if args.arch == "arm64"
        else "latest-linux.yml"
    )
    packages, installed = {}, {}
    for phase, version, directory in (("before", BEFORE, args.before), ("after", AFTER, args.after)):
        name = (
            f"Sail-{version}-{args.arch}.zip" if args.mac_zip
            else "Sail-arm64.AppImage" if args.appimage
            else f"Sail-{version}-{args.arch}.deb"
        )
        path = directory / name
        packages[phase], document = manifest(directory, manifest_name, path)
        if args.mac_zip:
            installed[phase] = zip_bundle(path)
        elif not args.appimage:
            installed[phase] = {
                "status": "installed", "version": version, "architecture": dpkg_arch,
                "appAsarSha256": bundled_asar(path), "dpkgVerify": "clean",
            }
    checksum = packages["after"]["sha512"].encode()
    assert document.count(checksum) == (2 if args.appimage else 1)
    bad_manifest = document.replace(checksum, b"A" * 86 + b"==")
    return packages, installed, hashlib.sha256(bad_manifest).hexdigest()


def verified_checkpoints(raw, seed):
    phases = ("before", "afterChecksumRejection", "afterInstall")
    checkpoints = json.loads((raw / "state-checkpoints.private.json").read_text())
    assert checkpoints == dict.fromkeys(phases, json.loads(json.dumps(seed)))
    return dict.fromkeys(phases, state_fingerprint(seed))


def write_capture(raw, output, screenshots, state, process):
    output.mkdir()
    for name in PHASE_SCREENSHOTS.values():
        assert digest(raw / name) == screenshots[name]
        shutil.copyfile(raw / name, output / name)
    state["screenshots"] = {phase: screenshots[name] for phase, name in PHASE_SCREENSHOTS.items()}
    for label, value in (("process", process), ("state", state)):
        (output / f"{label}.json").write_text(json.dumps(value, indent=2) + "\n")


def package_install(raw, receipt, packages, installed):
    if installed:
        assert receipt["artifacts"] == packages
        assert {key: receipt["packageInstall"][key] for key in ("before", "after")} == installed
        dpkg_arch = installed["after"]["architecture"]
        upgrade = f"upgrade sail:{dpkg_arch} {BEFORE} {AFTER}"
        install = f"status installed sail:{dpkg_arch} {AFTER}"
        dpkg_log = (raw / "dpkg-upgrade.txt").read_text()
        assert dpkg_log.count(upgrade) == 1 and dpkg_log.index(upgrade) < dpkg_log.index(install)
        return (
            {"packageInstall": receipt["packageInstall"]},
            {"packageManagerTransitions": [upgrade, install]},
            ("dpkg-install", "Executing: sudo with args: /bin/bash,-c,'dpkg -i "),
        )

    original, target = (packages[phase]["sha256"] for phase in ("before", "after"))
    assert receipt["artifacts"] == {
        "before": original, "after": target, "manifestSha256": packages["after"]["manifestSha256"],
    }
    assert receipt["execution"] == "APPIMAGE_EXTRACT_AND_RUN=1"
    assert receipt["installedAppImage"] == {
        "before": original, "afterChecksumRejection": original, "afterInstall": target,
    }
    return (
        {"execution": receipt["execution"], "installedAppImage": receipt["installedAppImage"]},
        {},
        ("appimage-relaunch", "Executing: bash with args:"),
    )


def retain(raw, output, arch, packages, installed, bad_manifest, seed, seed_sha):
    receipt = json.loads((raw / "receipt.json").read_text())
    extension = ".deb" if installed else "AppImage"
    assert receipt["scope"] == f"Linux {arch} {extension} in a disposable Debian 13.8 container under Xvfb"
    assert receipt["badManifestSha256"] == bad_manifest
    installed_state, package_log, installer_transition = package_install(raw, receipt, packages, installed)
    assert receipt["stateFingerprints"] == verified_checkpoints(raw, seed)

    update_log = (raw / "desktop.private.log").read_text()
    transitions = (
        ("checksum-mismatch", "Error [ERR_CHECKSUM_MISMATCH]"),
        ("downloaded", f"New version {AFTER} has been downloaded"),
        installer_transition,
        ("before-quit", "before-quit received"),
    )
    offsets = [update_log.index(marker) for _, marker in transitions]
    assert offsets == sorted(set(offsets))
    install_log = update_log[offsets[2]:offsets[3]]
    if installed:
        assert packages["after"]["name"] in install_log
    else:
        fallback = "Cannot download differentially, fallback to full download:"
        range_rejected = fallback + " HttpError: 416 Range Not Satisfiable"
        assert update_log.count(fallback) == 2, "Expected two AppImage fallback attempts"
        assert range_rejected in update_log[:offsets[0]], "Missing corrupt download range rejection"
        assert range_rejected in update_log[offsets[0]:offsets[1]], "Missing retry range rejection"
        root = re.search(r"^  logDir: (/tmp/sail-appimage-upgrade-[\w-]+)/state/userdata/logs$", update_log, re.M)[1]
        assert f"{root}/Sail.AppImage,{root}/Sail.AppImage" in install_log

    container = (raw / "container.id").read_text().strip()
    assert re.fullmatch(r"[0-9a-f]{64}", container)
    screenshots = {item["file"]: item["sha256"] for item in receipt["screenshots"]}
    state = {
        "schemaVersion": 1, "containerSha256": hashlib.sha256(container.encode()).hexdigest(),
        "seedDatabaseSha256": seed_sha, "fingerprints": receipt["stateFingerprints"],
    }
    process = {
        "schemaVersion": 1, "arch": arch, "distribution": "Debian 13.8",
        "artifacts": packages,
        **installed_state,
        **{key: receipt[key] for key in (
            "badManifestSha256", "feed", "before", "after", "confirmationText",
        )},
        "reportedStates": {
            phase: {key: receipt[phase][key] for key in UPDATER_FIELDS}
            for phase in ("offered", "failed", "recovered", "ready")
        },
        "transitions": [name for name, _ in transitions],
        **package_log,
    }
    write_capture(raw, output, screenshots, state, process)


def verify_mac_download(log):
    events = re.findall(
        r"(?m)^\[[^\n]+?\] (?:INFO|ERROR) \(#\d+\): "
        r"(downloading update|update downloaded|before-quit received)$"
        r"|^  cause: Error: (The update archive failed checksum verification\.)$",
        log,
    )
    assert [event or cause for event, cause in events] == [
        "downloading update",
        "The update archive failed checksum verification.",
        "downloading update",
        "update downloaded",
        "before-quit received",
    ], "expected checksum rejection during the first download and completion on retry"


def verify_mac_launch(raw, receipt, thread):
    witness = json.loads((raw / "launch-witness.json").read_text())
    internal = json.loads((raw / "internal.json").read_text())
    runtime = witness["runtime"]
    before, after = runtime["before"], runtime["afterRelaunch"]
    assert runtime["afterChecksumRejection"] == before and runtime["afterReopen"] == after
    assert [before["version"], after["version"]] == [BEFORE, AFTER]
    assert before["environment"] == after["environment"] == internal["environment"]
    assert before["port"] == after["port"] and 0 < before["port"] < 65536
    pids = [stage[key] for stage in (before, after) for key in ("desktopPid", "backendPid")]
    assert all(type(pid) is int and pid > 0 for pid in pids) and len(set(pids)) == len(pids)
    assert after["desktopPid"] == internal["restartedPid"]
    assert internal["thread"] == thread
    assert witness["activation"] == {
        "method": "Launch Services", "exitCode": 0, "thread": thread,
        "capturedPid": after["desktopPid"],
        "screenshotSha256": receipt["screenshots"]["reopened"]["sha256"],
    }
    assert receipt["launch"]["reopenedThroughLaunchServices"] is True
    owners = {"before": before["ownerSha256"], "after": after["ownerSha256"]}
    assert owners == receipt["owners"] and owners["before"] != owners["after"]
    assert all(re.fullmatch(r"[0-9a-f]{64}", owner) for owner in owners.values())
    return owners


def retain_mac_zip(raw, output, args, packages, installed, bad_manifest, seed, seed_sha, seen_owners):
    receipt = json.loads((raw / "receipt.json").read_text())
    assert receipt["osVersion"] == "27.0.1"
    assert receipt["changedChecksumManifestSha256"] == bad_manifest
    for phase, version in (("before", BEFORE), ("after", AFTER)):
        release = receipt["assets"][version]["assets"]
        expected = packages[phase]
        assert release[expected["name"]]["sha256"] == expected["sha256"]
        assert release[expected["name"]]["sha512"] == expected["sha512"]
        assert release[expected["name"]]["size"] == expected["size"]
        assert release["latest-mac.yml"]["sha256"] == expected["manifestSha256"]
    assert receipt["packageInstall"] == {
        "before": installed["before"],
        "afterChecksumRejection": installed["before"],
        "afterInstall": installed["after"],
    }
    app = (raw / "Installed/Sail.app").resolve()
    assert compare_bundle(args.after / packages["after"]["name"], app) == installed["after"]["entries"]
    mode = f"{app.stat().st_mode & 0o777:04o}"
    assert mode == "0700"
    launch = receipt["launch"]
    assert launch["initialVersion"] == BEFORE and launch["restartedVersion"] == AFTER
    assert launch["automaticRelaunch"] and launch["sameEnvironment"] and launch["samePort"] and launch["newPid"]
    assert launch["protocol"] == 2 and launch["sqliteMigration"] == 118

    fingerprints = verified_checkpoints(raw, seed)
    saved = receipt["state"]
    assert saved["unchangedAfterChecksumRejection"] and saved["unchangedAfterRelaunch"]
    assert saved["fingerprints"] == fingerprints["afterInstall"]
    requests = []
    target = packages["after"]
    manifest_size = (args.after / "latest-mac.yml").stat().st_size
    for request in receipt["mirrorRequests"]:
        assert request["asset"] in ("latest-mac.yml", target["name"])
        assert request["bytes"] == (manifest_size if request["asset"] == "latest-mac.yml" else target["size"])
        requests.append(["/" + request["asset"], 200, request["badManifest"]])
    assert "failed checksum verification" in receipt["steps"]["checksumRejected"]["message"]
    verify_mac_download((raw / "desktop.private.log").read_text())
    screenshots = {}
    for phase in ("available", "checksumRejected", "reopened"):
        frame = receipt["screenshots"][phase]
        assert [frame["width"], frame["height"], frame["pixelWidth"], frame["pixelHeight"]] == [1100, 780, 2200, 1560]
        screenshots[frame["name"]] = frame["sha256"]
    owners = verify_mac_launch(raw, receipt, args.thread)
    assert seen_owners.isdisjoint(owners.values()), "both captures must have distinct predecessor and successor owners"
    seen_owners.update(owners.values())
    state = {
        "schemaVersion": 1, "runtimeSha256": owners["before"],
        "seedDatabaseSha256": seed_sha, "fingerprints": fingerprints,
    }
    process = {
        "schemaVersion": 1, "arch": args.arch, "distribution": "macOS " + receipt["osVersion"],
        "artifacts": packages, "execution": "macOS archive updater", "owners": owners,
        "packageInstall": receipt["packageInstall"], "installedBundleDirectoryMode": mode,
        "checksumRejection": "archive-checksum", "reopenedThroughLaunchServices": launch["reopenedThroughLaunchServices"],
        "badManifestSha256": bad_manifest,
        "feed": {"mode": "packaged test-feed override to a loopback mirror", "requests": requests},
        "before": {"version": launch["initialVersion"], "migration": launch["sqliteMigration"]},
        "after": {
            "version": launch["restartedVersion"], "migration": launch["sqliteMigration"],
            "protocol": launch["protocol"], "environmentIdentityPreserved": launch["sameEnvironment"],
            "sameRunAndMessages": saved["unchangedAfterRelaunch"], "runs": saved["runs"],
            "messages": saved["messages"], "automaticRelaunch": launch["automaticRelaunch"],
        },
        "confirmationText": receipt["steps"]["confirmation"],
        "reportedStates": {
            phase: {key: receipt["steps"][step][key] for key in UPDATER_FIELDS}
            for phase, step in (
                ("offered", "available"), ("failed", "checksumRejected"),
                ("recovered", "retryOffered"), ("ready", "downloaded"),
            )
        },
    }
    write_capture(raw, output, screenshots, state, process)


def main():
    parser = argparse.ArgumentParser(description="Verify and retain a pair of desktop updater captures")
    parser.add_argument("arch", choices=("arm64", "x64"))
    formats = parser.add_mutually_exclusive_group()
    formats.add_argument("--appimage", action="store_true")
    formats.add_argument("--mac-zip", action="store_true")
    for name in ("before", "after", "seed", "first", "repeat", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("thread")
    args = parser.parse_args()
    if (args.appimage or args.mac_zip) and args.arch != "arm64":
        parser.error("AppImage and macOS ZIP captures currently require arm64")
    packages, installed, bad_manifest = archive_receipts(args)
    seed_sha = digest(args.seed)
    with tempfile.TemporaryDirectory() as directory:
        copied = Path(directory) / "fixture.sqlite"
        shutil.copyfile(args.seed, copied)
        seed = recorded_state(copied, args.thread)
    assert len(seed["messages"]) == 3 and len(seed["runs"]) == 1
    args.output.mkdir()
    seen_owners = set()
    for label, raw in (("a", args.first), ("b", args.repeat)):
        if args.mac_zip:
            retain_mac_zip(raw, args.output / label, args, packages, installed, bad_manifest, seed, seed_sha, seen_owners)
        else:
            retain(raw, args.output / label, args.arch, packages, installed, bad_manifest, seed, seed_sha)


if __name__ == "__main__":
    main()
