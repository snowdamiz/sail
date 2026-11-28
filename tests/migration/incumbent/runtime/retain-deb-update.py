import argparse
from base64 import b64encode
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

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


def archive_receipts(args):
    dpkg_arch = {"arm64": "arm64", "x64": "amd64"}[args.arch]
    manifest_name = "latest-linux-arm64.yml" if args.arch == "arm64" else "latest-linux.yml"
    packages, installed = {}, {}
    for phase, version, directory in (("before", BEFORE, args.before), ("after", AFTER, args.after)):
        path = directory / f"Sail-{version}-{args.arch}.deb"
        packages[phase], document = manifest(directory, manifest_name, path)
        installed[phase] = {
            "status": "installed", "version": version, "architecture": dpkg_arch,
            "appAsarSha256": bundled_asar(path), "dpkgVerify": "clean",
        }
    checksum = packages["after"]["sha512"].encode()
    assert document.count(checksum) == 1
    bad_manifest = document.replace(checksum, b"A" * 86 + b"==")
    return packages, installed, hashlib.sha256(bad_manifest).hexdigest()


def retain(raw, output, arch, packages, installed, bad_manifest, seed, seed_sha):
    receipt = json.loads((raw / "receipt.json").read_text())
    assert receipt["scope"] == f"Linux {arch} .deb in a disposable Debian 13.8 container under Xvfb"
    assert receipt["artifacts"] == packages and receipt["badManifestSha256"] == bad_manifest
    assert {key: receipt["packageInstall"][key] for key in ("before", "after")} == installed
    phases = ("before", "afterChecksumRejection", "afterInstall")
    checkpoints = json.loads((raw / "state-checkpoints.private.json").read_text())
    raw_seed = json.loads(json.dumps(seed))
    assert checkpoints == dict.fromkeys(phases, raw_seed)
    fingerprint = state_fingerprint(seed)
    assert receipt["stateFingerprints"] == dict.fromkeys(phases, fingerprint)

    update_log = (raw / "desktop.private.log").read_text()
    dpkg_arch = installed["after"]["architecture"]
    upgrade = f"upgrade sail:{dpkg_arch} {BEFORE} {AFTER}"
    install = f"status installed sail:{dpkg_arch} {AFTER}"
    dpkg_log = (raw / "dpkg-upgrade.txt").read_text()
    assert dpkg_log.count(upgrade) == 1 and dpkg_log.index(upgrade) < dpkg_log.index(install)
    transitions = (
        ("checksum-mismatch", "Error [ERR_CHECKSUM_MISMATCH]"),
        ("downloaded", f"New version {AFTER} has been downloaded"),
        ("dpkg-install", "Executing: sudo with args: /bin/bash,-c,'dpkg -i "),
        ("before-quit", "before-quit received"),
    )
    offsets = [update_log.index(marker) for _, marker in transitions]
    assert offsets == sorted(set(offsets))
    assert packages["after"]["name"] in update_log[offsets[2]:offsets[3]]

    container = (raw / "container.id").read_text().strip()
    assert re.fullmatch(r"[0-9a-f]{64}", container)
    screenshots = {item["file"]: item["sha256"] for item in receipt["screenshots"]}
    output.mkdir()
    for name in PHASE_SCREENSHOTS.values():
        assert digest(raw / name) == screenshots[name]
        shutil.copyfile(raw / name, output / name)
    state = {
        "schemaVersion": 1, "containerSha256": hashlib.sha256(container.encode()).hexdigest(),
        "seedDatabaseSha256": seed_sha, "fingerprints": receipt["stateFingerprints"],
        "screenshots": {phase: screenshots[name] for phase, name in PHASE_SCREENSHOTS.items()},
    }
    process = {
        "schemaVersion": 1, "arch": arch, "distribution": "Debian 13.8",
        **{key: receipt[key] for key in (
            "artifacts", "packageInstall", "badManifestSha256", "feed", "before", "after",
            "confirmationText",
        )},
        "reportedStates": {
            phase: {key: receipt[phase][key] for key in UPDATER_FIELDS}
            for phase in ("offered", "failed", "recovered", "ready")
        },
        "transitions": [name for name, _ in transitions],
        "packageManagerTransitions": [upgrade, install],
    }
    for label, value in (("process", process), ("state", state)):
        (output / f"{label}.json").write_text(json.dumps(value, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description="Verify and retain a pair of Debian updater captures")
    parser.add_argument("arch", choices=("arm64", "x64"))
    for name in ("before", "after", "seed", "first", "repeat", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("thread")
    args = parser.parse_args()
    packages, installed, bad_manifest = archive_receipts(args)
    seed_sha = digest(args.seed)
    with tempfile.TemporaryDirectory() as directory:
        copied = Path(directory) / "fixture.sqlite"
        shutil.copyfile(args.seed, copied)
        seed = recorded_state(copied, args.thread)
    assert len(seed["messages"]) == 3 and len(seed["runs"]) == 1
    args.output.mkdir()
    for label, raw in (("a", args.first), ("b", args.repeat)):
        retain(raw, args.output / label, args.arch, packages, installed, bad_manifest, seed, seed_sha)


if __name__ == "__main__":
    main()
