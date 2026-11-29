# Sail Release Process

Sail ships unsigned ad-hoc macOS desktop packages, Linux desktop packages, Linux standalone CLI archives, a multi-arch GHCR server OCI image, and the shared opt-in GPUI WASM client under `snowdamiz/sail`.

Release builds and release promotion are intentionally split across two `workflow_dispatch` workflows with separate permissions (tag pushes do not auto-build releases):

1. **Candidate & Draft Build** (`.github/workflows/release.yml`): runs a lightweight `preflight` immutability check (rejecting any duplicate Git tag, existing draft/published GitHub release, or existing GHCR OCI version tag before any build runs), builds every platform artifact from a pinned commit SHA (`source_ref`), verifies checksums, WASM `boot-meta.json` provenance, and updater manifests, records an exact `release-receipt.json`, and creates an **immutable draft** GitHub release. It never publishes live releases, never replaces assets (`--clobber` is forbidden), and never advances `:latest`.
2. **Digest-Guarded Promotion** (`.github/workflows/promote-release.yml`): verifies the draft release assets, `SHA256SUMS`, updater YAML `sha512` hashes, `source_sha`, `receipt_sha256`, `boot-meta.json` provenance, and live GHCR OCI index + flattened platform digests before publishing the exact verified draft release and its Git tag and advancing `ghcr.io/snowdamiz/sail-server:latest`.

---

## Shipped Artifacts (Hybrid R1)

Every Sail release bundles the incumbent Electron/React client as the default alongside the opt-in GPUI chat clients:

- **macOS Desktop (arm64 + x64, ad-hoc signed):**
  - `Sail-<version>-arm64.dmg`, `Sail-<version>-arm64.zip`, `Sail-<version>-x64.dmg`, `Sail-<version>-x64.zip` (plus `.blockmap` files and merged `latest-mac.yml`).
  - Preserves desktop app identity (`com.sail.desktop`, `Sail.app`) and bundles `sail-client` under `Contents/Resources/sail-client/sail-client` plus shared GPUI WASM assets under `apps/server/dist/client/gpui/`.
- **Linux Desktop (x86_64 + arm64):**
  - `Sail-x86_64.AppImage`, `Sail-arm64.AppImage`, `Sail-<version>-x64.deb`, `Sail-<version>-arm64.deb`, and updater manifests (`latest-linux.yml`, `latest-linux-arm64.yml`).
  - Bundles `sail-client` under `resources/sail-client/sail-client` and shared GPUI WASM assets under `apps/server/dist/client/gpui/`.
- **Linux Standalone CLI Archives (x64 + arm64):**
  - `t3-<version>-linux-x64.tar.gz`, `t3-<version>-linux-arm64.tar.gz`, and `install.sh`.
  - Contains `t3`, `sail-boatd`, `t3-resource-monitor`, and the server static client including `/gpui/`.
- **Multi-Arch Server OCI Image:**
  - `ghcr.io/snowdamiz/sail-server@sha256:<digest>` (tagged `<version>` and `<source_sha>`; lane builds publish to `ghcr.io/snowdamiz/sail-server-lane-v2`).
  - Serves the incumbent web UI at `/` (default) and the opt-in GPUI WASM client at `/gpui/`.
- **Installers & Provenance:**
  - `install-desktop.sh` (verifies `SHA256SUMS` before installing), `SHA256SUMS`, and `release-receipt.json`.

---

## Opt-In Hybrid Client Behavior

- **Desktop:** Electron launches as the default window and supervises **one** local Sail backend. Users opt into the bundled GPUI binary via **View -> Open GPUI Chat Preview** or by launching with `--gpui-chat` (or `SAIL_GPUI_CHAT=1`). If `sail-client` crashes or is killed, Electron keeps the local backend running and remains in the same thread.
- **Web / Hosted:** `/` serves the incumbent web app by default. `/gpui` redirects to `/gpui/` and serves the shared GPUI WASM client connected to the same server and existing thread history. Missing assets under `/gpui/*` return `404` instead of falling back to the incumbent SPA HTML.

---

## Qualification & Promotion Steps

### 1. Lane Candidate Qualification (`-lane.<name>`)

Dispatch `.github/workflows/release.yml` with a unique lane version (for example `0.1.19-lane.r1`) and a pinned `source_ref` (full 40-char commit SHA):

```bash
gh workflow run release.yml \
  -f version="0.1.19-lane.r1" \
  -f source_ref="$(git rev-parse HEAD)"
```

Verify the draft artifacts against the `release-receipt.json` attached to the draft release:

- Desktop macOS arm64 & x64 (`DMG`, `ZIP`, `latest-mac.yml` SHA-512 hashes, `SHA256SUMS`).
- Desktop Linux x86_64 & arm64 (`AppImage`, `DEB`, same desktop identity).
- Linux CLI archives (`t3-<version>-linux-{x64,arm64}.tar.gz` version output and `SHA256SUMS`).
- Exact OCI digest serving `/` (incumbent) and `/gpui/` (GPUI WASM).

### 2. Final Stable Draft (Pinned Source Ref)

Once the lane candidate passes qualification, run `.github/workflows/release.yml` with the next unused stable version (for example `0.1.19`) pinned to the exact qualified `source_ref` commit SHA:

```bash
gh workflow run release.yml \
  -f version="0.1.19" \
  -f source_ref="<40-char-qualified-sha>"
```

Record the four immutable provenance pins printed in the `draft-release` job summary:

- `version` (e.g. `0.1.19`)
- `source_sha` (40-char commit SHA)
- `receipt_sha256` (64-char SHA-256 of `release-receipt.json`)
- `oci_digest` (`sha256:...` multi-arch manifest digest)

### 3. Digest-Guarded Promotion

Rehearse first with `dry_run=true`, then promote with `dry_run=false`:

```bash
gh workflow run promote-release.yml \
  -f version="0.1.19" \
  -f source_sha="<40-char-qualified-sha>" \
  -f receipt_sha256="<64-char-receipt-sha256>" \
  -f oci_digest="sha256:<64-char-oci-digest>" \
  -f promote_latest=true \
  -f dry_run=false
```

`promote-release.yml` runs `scripts/release-promotion.ts verify-promotion` and aborts without changing any release, tag, or `:latest` alias if:

- the tag or a published release already exists (reused lane or stable version),
- the receipt digest, version, run ID, or draft state is stale,
- `source_sha` does not match the receipt, `boot-meta.json`, or draft `target_commitish`,
- the live GHCR OCI repository, index digest, or flattened platform digests differ from the receipt, or
- any release asset, `SHA256SUMS` entry, or updater manifest `sha512` hash drifted.

---

## Immutability Rules

- **No version reuse:** Both `.github/workflows/release.yml` (`preflight`) and `scripts/release-promotion.ts` reject any duplicate Git tag, existing draft/published release, or existing GHCR OCI version tag for both `-lane.*` and stable versions before any build or upload starts. Always increment the version instead of overwriting.
- **No asset replacement:** `gh release upload --clobber` is never used. If a draft is broken, delete the unpublished draft (never a published release) and rebuild a new version.

---

## Rollback

- **Hosted / Web Rollback:** Re-point the hosted deployment or `:latest` alias to the previous verified OCI digest (`ghcr.io/snowdamiz/sail-server@sha256:<previous-digest>`). Because both clients share the same server state database, returning to `/` or the previous OCI revision preserves all current thread history.
- **Desktop Fallback:** Because Electron remains the default desktop window and shares the same `SAIL_HOME` / `statev2.sqlite`, closing or stopping the opt-in GPUI client returns immediately to the incumbent Electron window. To roll back the installed desktop binary itself, re-run the previous release's `install-desktop.sh` (`https://github.com/snowdamiz/sail/releases/download/v<previous>/install-desktop.sh`), which atomically replaces the app bundle while keeping all thread history intact.
