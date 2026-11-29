# Sail migration fixtures

The [release inventory](incumbent/release-inventory.json) pins the compatibility reference to Sail v0.1.17. The [coverage catalog](incumbent/coverage-catalog.json) lists the cases required by the migration plan. The [wire fixture](wire/README.md) checks HTTP protocol alignment and Effect RPC frames against a running server.

## Audit the coverage catalog

From the repository root, use Rust 1.100 or newer and a checkout with the pinned release tag and migration base commit.

```sh
cargo run --locked --manifest-path tests/migration/coverage-check/Cargo.toml
cargo test --locked --manifest-path tests/migration/coverage-check/Cargo.toml
```

The audit checks the release and source references, observation keys, and artifact SHA-256 values. For each passing incumbent visual reference, the capture receipts identify the coverage cell, configuration, origin, and installed package. Packaged and same-host served references must use a published installer for their target OS and architecture. The comparator output identifies the two capture receipts and the diff by SHA-256. The audit checks those links and verifies that the profiles, screenshot hashes, and ordered traces agree. Pass `-- --list-missing` to include every unobserved case, platform, state, and entrypoint in the JSON report. Add a catalog path after `--` to audit a scratch copy with its artifacts beside it.

Passing visual references also need a case-specific runtime verifier or an exact match to the capture and state receipts in the [archived reference ledger](incumbent/runtime/archived-visual-witnesses.json). The ledger records both runs and their coverage cell.

The report counts catalog observations at the case, platform, state, and entrypoint level. It lists supplemental receipts and unresolved applicability separately. Use the capture comparator below to check physical dimensions and decoded pixels. Live actions, configuration coverage, and performance retain their own qualification checks. An incomplete catalog can pass this audit when its recorded evidence is consistent.

## Record a visual and behavior capture

1. Use an isolated home and the pinned release, or the candidate at the exact SHA under review. For a Replay fixture, build the state through the CLI or API so the runtime writes its own events and projections.
2. Reproduce the reference profile and run the same actions in order. Use the Browser panel for web. On macOS, use the actual desktop window and capture it by the PID of the fixture app that you started.

   ```sh
   swift tests/migration/capture-macos.swift "$app_pid" "$capture_dir/capture.png"
   ```

3. Save `receipt.json` beside `capture.png`. Record `schemaVersion` as `1`, the catalog `fixtureId`, the full `sourceSha`, and the actual `client` and `server` implementations. Include the `profile` with `surface`, `platform`, `browser`, `origin`, `locale`, `theme`, `motion`, `fonts`, and `viewport`. For `desktop`, record the renderer in `client` and set `browser` to `null`. List the pinned fonts in order. The `viewport` holds `width` and `height` in CSS pixels or window points, its effective device `scale`, and the `zoom` multiplier. Save screenshots at the physical dimensions implied by the width, height, and scale. Use the same profile values for both implementations within a comparison.
4. Set `trace` to the ordered array of `{ "action": "…", "observed": { … } }` steps. Record visible behavior and relevant server outcomes. Use stable names for fixture entities, and keep tokens and random identifiers out of the trace. Set `screenshotSha256` to the value printed by `python3 tests/migration/compare.py digest "$capture_dir/capture.png"`.
5. For a catalog reference, record `coverage` with the case, platform, state, entrypoint, and configuration IDs. Assign each acquisition its own `captureRunId` and keep that ID with the receipt. Put the published package digest in `packageSha256` when the reference uses one. Keep the comparator's JSON output with the linked diff.

## Compare two captures

Use Python 3.11 or newer and Pillow. Pass the two capture directories and both expected commit SHAs.

```sh
python3 tests/migration/compare.py compare "$reference" "$candidate" \
  --baseline-sha "$reference_sha" --candidate-sha "$candidate_sha" \
  --diff "$evidence_dir/diff.png"
```

The command reports pixel differences and the positions of changed, added, or missing trace steps. Exit code `1` means a difference. Exit code `2` means the inputs could not be compared. The diff path must be new, so each check can retain its result. Compare a capture against its own surface and display profile.

For a GPUI visual qualification, also export the incumbent component bounds and computed styles with `extractElectronStyleSpec` from `gpui/style-parity.mjs`. Save the returned object as `style-spec.json` and run:

```sh
python3 tests/migration/gpui/region-parity.py \
  "$reference/capture.png" "$candidate/capture.png" \
  --spec "$reference/style-spec.json" --out "$evidence_dir/regions"
```

The report counts exact differing pixels in the full frame and each incumbent component rectangle. Each region image shows the reference, candidate, and difference from left to right. Any differing pixel fails the audit, including those outside the recorded rectangles. A missing or invalid region specification is an error. The style/color audit and the capture receipt comparison above remain separate required checks.

### Exercise the recorded tool-call diff on macOS

Use an isolated Replay thread with a recorded file change. Open its tool-call diff in the Electron development fixture at 1100 by 780 points. The reference driver captures the collapsed, expanded, split, unwrapped, whitespace, file-tree, maximized, and scope-menu states and checks that the renderer and actual window have identical panel pixels. With the fixture session in `SAIL_ACCESS_TOKEN`, run:

```sh
swiftc tests/migration/gpui/native-chat-driver.swift -o "$scratch/native-chat-driver"
node tests/migration/gpui/capture-p07-recorded-diff-reference.mjs \
  --cdp "$fixture_cdp" --window-id "$electron_window_id" \
  --thread "$thread_id" --file src/math.ts --out "$reference"
node tests/migration/gpui/run-p07-recorded-diff.mjs \
  --driver "$scratch/native-chat-driver" --native native/sail-client/target/debug/sail-client \
  --server "$fixture_server" --incumbent "$fixture_incumbent" \
  --environment "$environment_id" --thread "$thread_id" --file src/math.ts \
  --reference "$reference" --spec "$reference/style-spec.json" --out "$scratch/recorded-diff"
```

The runner opens the recorded change, waits for the loaded file, exercises the view controls, and closes the panel. It checks exact Electron-to-GPUI pixels and same-client repeatability. The experimental view and this single lane do not qualify P07 on their own.

### Compare terminal engine state

Build the native adapter against the revision in `native/libghostty-vt/VERSION`, then compare the fixed terminal frames against the actual Electron development fixture (no PTY or shell is required):

```sh
export SAIL_GHOSTTY_VT_LIB_DIR="$(native/sail-client/build-ghostty.sh)"
cargo build --locked --manifest-path native/sail-client/Cargo.toml \
  --features ghostty-native --example terminal_snapshot
node tests/migration/gpui/compare-p07-terminal-core.mjs \
  --cdp "$fixture_cdp" --thread "$thread_id" \
  --native native/sail-client/target/debug/examples/terminal_snapshot \
  --out "$scratch/terminal-core"
```

This compares every viewport cell, resolved colors, text styles, wrapping, cursor and dirty-row state exactly. It is an engine-state check, not a terminal renderer pixel or interactive PTY qualification.

For an isolated macOS renderer comparison, also build `--example terminal_viewport`, compile the native chat driver above, and add `--viewport native/sail-client/target/debug/examples/terminal_viewport --driver "$scratch/native-chat-driver"` to the comparison command. The Electron fixture draws the same frames using its Canvas renderer; the GPUI fixture draws them in an actual native window. Pass `--window-id "$electron_window_id"` to mount the reference Canvas in the isolated Electron window and compare actual window captures on both sides rather than the Canvas's sRGB export. The harness requires consecutive identical captures, extracts the fixed viewport rectangle, converts the native display ICC profile to sRGB, and checks every pixel and each frame region without a tolerance. This fixture does not qualify the interactive drawer or main-window parity.

### Exercise the native source editor

The source-editor fixture uses an in-memory document, the native editor input handler, and the editor draft state. It checks keyboard typing, undo/redo, cancellation of an incoming conflicting revision, preservation of the exact draft, and explicit discard. No filesystem or transport operation is involved.

```sh
cargo build --locked --manifest-path native/sail-client/Cargo.toml --example source_editor_fixture
node tests/migration/gpui/run-p07-source-editor.mjs \
  --native native/sail-client/target/debug/examples/source_editor_fixture \
  --driver "$scratch/native-chat-driver" --out "$scratch/source-editor"
node tests/migration/gpui/compare-p07-source-editor.mjs \
  --cdp "$fixture_cdp" --thread "$thread_id" --captures "$scratch/source-editor" \
  --out "$scratch/source-editor-pixels"
```

The reference uses the real incumbent file renderer and syntax highlighter inside the isolated Electron page. The comparison covers the full source viewport and the gutter and code regions in canonical sRGB, with no tolerance. On macOS, pass `--window-id "$electron_window_id"` for an additional actual-window reference: the fixture moves clear of the native controls and compares the settled window pixels rather than the CDP capture. It does not qualify the main-window file drawer, live persistence, or the rendered conflict controls.

### Compare the shared macOS glyph rasterizer

Run the installed, pinned Electron executable against the isolated glyph fixture and compare its white antialiased glyph masks to GPUI at the same font, size, scale, and fractional coordinates:

```sh
env -u ELECTRON_RUN_AS_NODE \
  apps/desktop/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron \
  tests/migration/gpui/capture-text-raster-reference.cjs "$scratch/glyph-reference" --actual-window
cargo run --locked --manifest-path native/sail-client/Cargo.toml \
  --example text_raster_probe > "$scratch/glyph-masks.json"
python3 tests/migration/gpui/compare-text-raster.py \
  --reference "$scratch/glyph-reference" --masks "$scratch/glyph-masks.json" \
  --out "$scratch/glyph-audit"
```

The strict mask audit must report 32 exact matches and zero differing pixels; repeat with `--example text_raster_probe -- --stock` and a separate output path to verify the original GPUI raster mode fails. This isolates mask construction from color compositing, text layout, and UI drawing; the complete viewport comparisons remain separate gates.

The actual-window glyph grid verifies the complete Metal draw path on both black and white backgrounds, using 192 tiles with matched fractional glyph positions. Compile the native chat driver as above, then run:

```sh
cargo build --locked --manifest-path native/sail-client/Cargo.toml --example text_render_fixture
node tests/migration/gpui/compare-text-render.mjs \
  --reference "$scratch/glyph-reference" \
  --native native/sail-client/target/debug/examples/text_render_fixture \
  --driver "$scratch/native-chat-driver" --out "$scratch/glyph-window-audit"
```

Both windows must produce consecutive identical captures. The comparator applies the recorded display profiles, compares all 786,432 pixels in the same viewport, and requires zero differences. This tests glyph rendering and compositing, not DOM layout or text shaping parity for an entire application.

The native editor uses the same pinned Highlights WebAssembly lexer and resolved themes as the incumbent. After changing the incumbent Highlights dependency or syntax themes, regenerate its native assets and token oracle from the installed web dependencies:

```sh
node native/pierre-highlights/generate.mjs
vp fmt native/pierre-highlights/manifest.json native/pierre-highlights/fixtures.json
cargo test --locked --manifest-path native/sail-client/Cargo.toml highlights
```

Run the unit controls with `python3 -m unittest discover -s tests/migration -p 'test_*.py'`.
To reproduce the [archived Replay controls](incumbent/observations/harness-controls/replay/comparisons.json), use Pillow 10.1 or newer and pass a new output directory.

```sh
python3 tests/migration/record-harness-controls.py "$scratch/controls"
vp fmt "$scratch/controls/receipt.json" "$scratch/controls/comparisons.json"
```

The script compares the two archived Chromium captures twice, then changes one input in each scratch copy. It records the mutation, the comparator result, and a PNG rendered from the five results. Format both JSON outputs before comparing their file hashes with the catalog.

## Reuse the macOS capture process

For repeated native captures on macOS 14.2 or later, compile the
[ScreenCaptureKit driver](capture-macos-session.swift) with
`swiftc -parse-as-library -O tests/migration/capture-macos-session.swift -o "$scratch/capture-macos-session"`.
Start it once and wait for `ready` on stdout. For each capture, send one line of JSON
with the owned app's PID in `processID` and an unused absolute PNG path in `output`.
Read one JSON line after each request. It contains the window size in points and pixels
and the elapsed frame and PNG encoding times. Keep one request in flight and close stdin
after the last capture.

Use the same capture driver for every installation compared in a timing run. Verify
geometry and decoded pixels against the existing reference before changing the driver
for a profile. Record which processes start inside the timed interval and retain
separate durations for activation, trace, and screenshot.
