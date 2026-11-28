# Capture the published Sail baseline

Use the [release inventory](release-inventory.json) to select the asset and check its SHA-256. The published reference uses the v0.1.17 macOS arm64 ZIP and Linux arm64 CLI archive. Settled Replay is repeatable in the recorded Chromium, Electron, and Firefox ESR profiles. The [coverage catalog](coverage-catalog.json) tracks qualification per state and profile.

## Seed the Replay fixture on macOS

Install the archive into a scratch directory with the release's `install-desktop.sh`. Set `SAIL_INSTALL_DIR` and `SAIL_INSTALL_BIN_DIR` to directories under that scratch directory. Keep the installed app's absolute path in `app` and choose a new absolute path for `fixture`.

```sh
sh tests/migration/incumbent/replay-fixture.sh prepare "$fixture"
executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")
env -u ELECTRON_RUN_AS_NODE HOME="$fixture/home" SAIL_HOME="$fixture/state" \
  T3CODE_HOME="$fixture/state" T3CODE_ENVIRONMENT_LABEL='Compatibility fixture' \
  T3CODE_DISABLE_AUTO_UPDATE=1 "$app/Contents/MacOS/$executable"
```

Once the fixture server opens a window, seed the project and Replay turn from a second terminal. The command checks for a completed response and writes `replay-result.json` under the fixture directory. It runs the pinned Replay recording through the installed server's provider adapter.

```sh
sh tests/migration/incumbent/replay-fixture.sh seed "$fixture" "$app"
```

## Capture the settled Chromium replay

1. Pair the Browser panel to the isolated host. For a second incumbent or a source build, copy the seeded `statev2.sqlite` with SQLite's backup command and use a separate scratch home and port. The hosts need the same fixture project, thread, and Replay settings.
2. Set the Chromium viewport to 640 × 600 CSS pixels at scale 2 and zoom 1, with English, the light theme, and standard motion. Open **Compatibility replay** by its direct URL. Wait for `This turn is a replay.` and the first highlighted code line at `main .chat-markdown-shiki pre code .line:first-child`.
3. Press Tab once to focus **Attach files**. Move the pointer to the blank header margin at CSS point `(1, 45)`. Run [the settled replay probe](settled-replay-browser.js) as a browser expression and await its result. It checks the highlighted code, transcript, focus, and menu state. Save the screenshot and use the returned profile and trace in the capture receipt.
4. For capture timing, repeat the navigation, focus, trace and screenshot sequence on each host in turn. Discard two warmup rounds and retain twelve measured rounds.

The [settled captures and timings](observations/served-chromium-macos/settled) contain two v0.1.17 runs and one local v0.1.18 source build. All 42 captures have the same PNG hash and trace. The earlier heading-click captures remain in `first` and `repeat`. Those captures opened the thread menu. A longer trial also caught frames taken before syntax highlighting had rendered. The settled sequence waits for the highlighted code and checks that the menu is closed.

Capture timing includes Browser panel calls and rendering waits. In this run, waiting for the highlighted reply took the largest share on the published build. The three p95 values are 984 ms, 962 ms, and 953 ms. These results cover one capture profile and one settled thread.

The [packaged migration-head comparison](observations/served-chromium-macos/migration-head-4807bdae) uses Chromium headless shell 156.0.8078.4 in three isolated Playwright profiles. Both v0.1.17 copies matched. The web client built at `4807bdae` differed by 3,478 pixels in the composer and exposed the Poteto control. Its capture p95 was 572 ms against 1,137 and 1,696 ms for the incumbent copies, within the budget for this fixture.

### Linux

Build the fixture image for Linux arm64. Use the pinned CLI archive, the [Chrome for Testing archive](https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.88/linux-arm64/chrome-headless-shell-linux-arm64.zip), and a standalone SQLite backup of the completed Replay seed. Set `$seed_thread_id` to the saved thread ID. Provide absolute paths to the archives and backup.

```sh
fixture="$PWD/tests/migration/incumbent"
mkdir "$scratch/runs"
printf '%s\n' "$seed_thread_id" > "$scratch/thread-id"
git archive -o "$scratch/replay.tar" v0.1.17 \
  apps/server/scripts/dev-replay-agent.ts apps/server/scripts/dev-replay \
  apps/server/src/orchestration-v2/testkit/fixtures
docker build --platform linux/arm64 -t sail-migration-chromium "$fixture/linux-chromium"
for copy in a b; do
  docker run --rm --init --network none --platform linux/arm64 --user "$(id -u):$(id -g)" \
    -v "$fixture:/fixture:ro" -v "$scratch/runs:/runs" -v "$seed_database:/seed.sqlite:ro" \
    -v "$scratch/replay.tar:/replay-source.tar:ro" -v "$chrome_archive:/chrome.zip:ro" \
    -v "$scratch/thread-id:/thread-id:ro" -v "$published_archive:/release.tar.gz:ro" \
    sail-migration-chromium bash /fixture/linux-chromium/capture.sh "/runs/$copy"
done
```

Each server gets its own installed package, home, paired Chrome profile, and capture. The probe calls the released server's Browser panel tools through a fixture ACP session. It checks the launch binary on Linux arm64, pairs through the served page, and requires an available Showcase model, the exact settled table, and **Attach files** focus. Use each run's `capture.png`, `receipt.json`, and `state.json` with the [capture comparator](../README.md#compare-two-captures).

Both Debian 12.15 arm64 captures matched pixel for pixel and had identical action traces at 640 × 600 CSS pixels and 2× scale. Chrome reports `Linux x86_64` through `navigator.platform`. The probe identifies the running browser from its AArch64 executable. [Linux Chromium reference](observations/served-chromium-linux/settled)

To measure capture time, put the same inputs in one directory as `published.tar.gz`, `chrome.zip`, `seed.sqlite`, `thread-id`, and `replay.tar`. For the candidate run, add `head.tar.gz`, the Git archive used to build it as `head-source.tar`, and the receipt from that build as `head-source.json`. The receipt supplies `version`, `sourceSha`, `sourceTarSha256`, `archiveSha256`, `databaseMigration`, and `runtimeSha256` for the packaged `t3` executable. The runner checks the installed executable against that digest and rejects the published executable even if it comes from a different archive.

```sh
bash "$fixture/linux-chromium/run-timings.sh" "$inputs" "$scratch/incumbents" sail-migration-chromium 2 12
bash "$fixture/linux-chromium/run-timings.sh" "$inputs" "$scratch/paired" sail-migration-chromium 2 12 \
  --candidate "$scratch/incumbents/timings.json"
```

The Rust runner rotates which host starts each round and allows one capture at a time. Timing starts at direct navigation and includes all trace steps through screenshot return. Each sample records the time for the final composer-control read separately. Startup and pairing happen before timing. Keep `timings.json` beside its `runs/` directory. The candidate run checks the earlier report against its samples and screenshots. Qualification requires warmups and at least 12 measured rounds per install. The candidate must meet both the 15% and 2 s limits against each published install in both series.

The [full-trace rerun](observations/served-chromium-linux/full-trace-635b4157/receipt.json) measures all three trace steps. The candidate p95 of 3.416 s met both timing limits against both published installs in both series. It finished 29 ms inside the closest limit. The published captures matched each other. Exact candidate parity failed on the Poteto control and Showcase shift, which changed 5,560 composer pixels and the final trace step.

The [earlier comparison for `87ca7814`](observations/served-chromium-linux/migration-head-87ca7814/receipt.json) preserves the run that read the composer controls after timing. Its candidate passed the paired comparisons and exceeded both limits against the earlier incumbent-only series.

## Capture the settled Firefox replay

### Linux

Run the published Linux arm64 CLI archive twice under separate scratch homes with copies of the seeded database. Pair a fresh Firefox ESR profile to each server under Xvfb. Use the same viewport, Tab action, and pointer position as the Chromium capture. Record the installed Firefox version from GeckoDriver. The [Linux Firefox receipts](observations/served-firefox-linux/settled) contain both matching captures and the installed package versions.

Both installs of the Linux arm64 archive built at `03c866c2` matched the published reference on the first capture of the settled chat with no provider configured. Subsequent captures also showed a sync status, a scroll offset, or reply hover controls across the incumbent and candidate installs. The [first comparisons](observations/served-firefox-linux/migration-head-03c866c2/first-round-comparisons.json) and [incomplete timing runs](observations/served-firefox-linux/migration-head-03c866c2/repeat-receipt.json) retain those outcomes.

Use the paired runner in a disposable Debian arm64 environment with Firefox ESR 153.8.0, GeckoDriver 0.36.0, DejaVu fonts, Xvfb, xdotool, Pillow, and Python's `websocket-client`. Provide the published and locally built archives and the seed database and settings from a scratch fixture. The runner uses one fresh Firefox profile and WebDriver session across four separate loopback origins, each with an independent server home. The measured navigations use that profile after two warmups.

```sh
xvfb-run -a --server-args="-screen 0 1920x1400x24" \
  python3 tests/migration/incumbent/firefox-capture.py \
  --incumbent-archive "$published_archive" --candidate-archive "$candidate_archive" \
  --candidate-sha "$candidate_commit" --seed "$seed_database" --settings "$seed_settings" \
  --thread-id "$seed_thread_id" --out "$new_capture_dir"
```

The runner waits for the thread's v2 synchronization marker and highlighted transcript, then focuses **Attach files** and settles the transcript at the end of its scroll range. It checks synchronization and geometry again after rendering and after the screenshot. The timer starts at WebDriver navigation and ends when the screenshot arrives. Setup, pairing, and the recorded composer control check run outside that interval. Each install has two warmups and 24 measured rounds by default.

The synchronized run captured 104 identical PNGs and action traces across the two published and two candidate installs. Incumbent p95 was 2.886 and 3.248 seconds. Candidate p95 was 2.910 and 2.655 seconds, within both limits against each incumbent. The four copies shared the light English 640 × 600 CSS-pixel profile at scale 2 and a saved conversation with no configured provider. [Comparisons and raw timing samples](observations/served-firefox-linux/migration-head-03c866c2/synchronized)

### macOS

Use stock Firefox 161.0 and GeckoDriver 0.36.0 with Pillow and Python's `websocket-client`. Pass the two installed macOS arm64 bundles and the seed database and settings from a scratch fixture. The runner starts four packaged servers and four headless Firefox instances. Each has its own home, cookie session, and profile. On macOS 27, the runner uses `MOZ_APP_DATA` to keep Firefox's application data in the scratch directory. It selects non-overlay scrollbars so fading scrollbars do not change the capture.

```sh
python3 tests/migration/incumbent/firefox-capture.py \
  --incumbent-bundle "$published_app" --candidate-bundle "$candidate_app" \
  --browser-binary "$firefox_app/Contents/MacOS/firefox" --browser-version 161.0 \
  --candidate-sha "$candidate_commit" --seed "$seed_database" --settings "$seed_settings" \
  --thread-id "$seed_thread_id" --out "$new_capture_dir"
```

The [macOS Firefox captures](observations/served-firefox-macos/settled) use the light English 640 × 600 CSS-pixel profile at scale 2, with Replay configured. The timer and rotation use the same boundaries as Linux.

## Capture the settled Electron replay on macOS

1. Launch two copies of the published app with separate scratch homes, each populated from the same seeded database backup. Give each copy its own server port and pass `--remote-debugging-address=127.0.0.1 --remote-debugging-port=<fixture-port>` to the app executable. Use DevTools only for these test windows.
2. Open **Compatibility replay**. Use a window of 1100 × 780 points at display scale 2, zoom 1, English, and the dark theme with standard motion. Close both side panels. Move keyboard focus out of the composer and hover the reply at window point `(570, 543)`.
3. Run `node tests/migration/incumbent/settled-replay-electron.mjs "$devtools_port"` to verify the settled transcript and reply actions. Capture the whole window with `swift tests/migration/capture-macos.swift "$fixture_pid" "$capture_dir/capture.png"`. Keep the windows on the same display and take a new screenshot for each sample.
4. For timing, activate each already-loaded window, hover the reply, run the probe, and take the screenshot. Run hosts in turn for each round and retain two warmups and twelve measured rounds per host.

The [Electron comparisons](observations/electron-macos-arm64/settled-hover/comparisons.json) record zero changed pixels and trace steps between the two v0.1.17 copies and between v0.1.17 and the [published v0.1.18 build](observations/release-revisions/v0.1.18.json). All 42 samples produced matching PNGs and traces. The [native capture timings](observations/electron-macos-arm64/settled-hover/capture-timings.json) show p95s of 710 and 1,050 ms for the two v0.1.17 copies and 968 ms for v0.1.18. The newer release exceeded the 15% budget against the first incumbent. The screenshot stage took 621 ms in that v0.1.18 sample. This timing covers the already-loaded fixture and includes the macOS screenshot command.

The local macOS package built at `4807bdae` includes the Poteto composer control from trunk. Two v0.1.17 copies matched again. The migration-head package differed by 3,417 pixels in the composer and one control observation. Its capture p95 was 1,085 ms against 1,125 and 544 ms for the incumbent copies. It exceeded the budget against the faster copy. [Package and comparison receipts](observations/electron-macos-arm64/migration-head-4807bdae)

The later package built at `9982ba07` kept protocol 2, applied SQLite migration 119, and passed the published wire fixture. The two separately installed copies of each build matched within their build. Across builds, 3,417 composer pixels and the post-timing Poteto control observation differed. In the rotated capture run, the two incumbent p95s were 1,023 and 559 ms. The two copies of the exact-head package measured 516 and 1,956 ms. The slower copy exceeded the 15% limit against both incumbents and stayed within the 2 s absolute limit. Its slowest sample spent 1,072 ms in the screenshot and geometry stage. [Package, comparisons, and raw timings](observations/electron-macos-arm64/migration-head-9982ba07)

For that four-installation repeat, select **Settings → Appearance → Dark** in each window, open the copied thread, close both panels, and click outside the composer before the warmups. Compile the capture program once with `swiftc -O tests/migration/capture-macos.swift -o "$scratch/capture-macos"`. For each timed sample, activate the window, move the native pointer to `(570, 543)`, call the trace probe with `--blur-composer` before its port argument, and run the compiled capture program with the fixture PID and a fresh PNG path. This probe clears any composer focus restored by activation once before it waits for the settled state. Rotate the order `a, head-a, b, head-b` one position per round and retain two warmups and 12 measured rounds per installation.

The persistent capture retest uses the same window setup and trace probe. Start the [capture process](../README.md#reuse-the-macos-capture-process) before warmups and send it the fixture PID and fresh PNG path at the screenshot stage. Rotate the four installations as before. This retest kept two warmups and 48 measured rounds per installation. A capture-only pilot first verified identical decoded pixels from both screenshot paths. The retest reproduced the decoded reference pixels on all 200 captures and passed the timing limits against both incumbents. The cross-build comparison still differs by 3,417 composer pixels and one control observation. [Pilot, raw samples, and comparisons](observations/electron-macos-arm64/native-capture-session)

## Capture Electron display variants

Open the settled thread in the packaged macOS app. Use **Settings → Appearance** for light and dark modes and **Settings → General → Language** for German. For 120% zoom, choose **View → Actual Size**, then **View → Zoom In** twice. Read the zoom factor from the desktop bridge and keep the physical capture dimensions with the renderer's CSS dimensions. Capture the docked sidebar at 1100 × 780 points and the thread and sidebar sheet at 640 × 780 points. [Display receipts](observations/electron-macos-arm64/display/receipt.json)

## Check approval and client compatibility

The [approval receipt](observations/served-chromium-macos/approval/receipt.json) records the published Chromium client's supervised Replay approval and decline paths, SQLite outcomes, and disabled approval controls in a read-only session. The [version rejection receipt](observations/served-chromium-macos/version-rejection/receipt.json) records the published server's HTTP 426 and the published client's **Update** and **Retry update** states against the [simulated older service](version-rejection/README.md).

## Capture Stop and browser relink

Prepare an isolated published package with the pinned Replay provider. Add the fixture project, then run its CLI with `thread start "$fixture/project" "Ask me something" --provider devReplay --model question --title "Compatibility stop" --json`. Pair a browser through a one-time link labeled for this run and open the new thread. The Question recording keeps the run active until the user answers or stops it.

Close the sidebar and thread details, capture the pending question, then click **Stop generation**. Confirm **Run interrupted · Stopped by user** appears, the composer returns, and `thread show --json` reports the original run as interrupted with no pending request. Keep the paired page open. Use `auth session list --json` to find the scratch browser's labeled cookie session and `auth session revoke` to revoke that session.

Reopen the same thread URL. The published client shows **Pair with this environment** on that fresh visit. Redeem a new link in the same browser profile and reopen the original thread. The [capture receipt](observations/served-chromium-macos/stop-and-relink/receipt.json) records socket closure, rejection of the revoked cookie, and restoration of the same interrupted run. This covers the directly served loopback browser and a Replay run awaiting input.

For Linux Chromium, append `--stop-relink` to the [Linux capture command](#linux). Mount each run's own output directory at `/runs` and use `/runs/turn` inside both containers. The transcript shows the fixture project path. The fixture pauses the pinned Replay process after two visible reply chunks and takes the streaming capture when the work timer reads **Working for 12s**. Click **Stop generation** and wait until the saved run commits its checkpoint.

The Linux probe then revokes the active cookie while a second v2 socket authenticated by that cookie is open. It checks the socket closure and the pairing screen on a fresh visit. A new link in a fresh tab restores the same interrupted run and both message payloads. [Linux Stop and relink comparisons](observations/served-chromium-linux/stop-and-relink/)

## Capture read-only chat

Start the scratch server with `T3CODE_ENVIRONMENT_LABEL="Compatibility host"` so the permissions notice shows the fixture name. Seed the Showcase turn, mint a pairing link with `pair --scope orchestration:read`, and open the settled thread. Type **A read-only draft** and press Enter. The composer keeps the draft and Send stays disabled with the accessible label **This connection cannot change threads.**

Use the same browser cookie to request a v2 WebSocket ticket. Read the projection, send the [Replay fixture's message request](../wire/incumbent-replay-v2.json) with a fresh command ID and this thread's ID, and read the projection again. The server returns `EnvironmentAuthorizationError` requiring `orchestration:operate` and preserves one run and three messages. In a separate browser profile with both scopes, the same request succeeds and creates a second run.

The [read-only receipt](observations/served-chromium-macos/read-only-chat/receipt.json) records the published and candidate behavior. The candidate shows the Poteto control alongside the disabled Send action. The whole-window comparison records 3,478 changed composer pixels and 219 changed pixels from the independently seeded runs' elapsed-time labels.

For Linux Chromium, mount `tests/migration/wire` read-only at `/wire` and append `--read-only` to the [Linux capture command](#linux). Both tabs talk to the same published host. They use `localhost` and `127.0.0.1` to keep their cookies separate. The fixture dismisses the permissions notice, checks that Enter preserves the editable draft, and clears focus for the screenshots. The operator's cookie has `orchestration:read` and `orchestration:operate`. [Linux read-only comparisons](observations/served-chromium-linux/read-only-chat/)

## Capture the reading position and empty thread

On the published scratch host, start a Replay **Multi turn** thread with **Start**. Submit the [70-sentence reading fixture](../../../scripts/scenarios/side-panel-preserves-reading-position.e2e.ts) through the browser composer and wait for **second fixture turn complete**. Create an empty thread using the Replay wire fixture's `thread.create` request. Use a different thread ID and title and leave its transcript empty. Back up this SQLite state for the candidate host.

In the long thread, close the sidebar and details, expand the full user message, and position character 2,500 at 48 CSS pixels from the timeline's top. Open the right panel and check the same character and active control. In the empty thread, focus the composer and check the empty hint and zero saved runs and messages.

The [reading position receipt](observations/served-chromium-macos/reading-position/receipt.json) records Browser panel actions and two full-resolution Chromium captures per state and build. The anchor stayed at 47.75 CSS pixels across the panel transition, and the empty composer kept focus. The cross-build images differ by 3,170 pixels in the composer row where Poteto shifts the model control.

For Linux Chromium, use the backup containing the browser-submitted thread and the idle empty thread as `/seed.sqlite`. Set `$seed_thread_id` to the long thread and append `--reading-position` to the [Linux capture command](#linux). The Browser panel captures at 1440 × 1000 CSS pixels and 2× scale, with geometry and focus checked around each screenshot. The [Linux receipts](observations/served-chromium-linux/reading-position) bind the panel-open screenshot to the ordered long-thread trace.

## Capture hosted HTTPS pairing

Build the web client at the release tag with `VITE_HOSTED_APP_CHANNEL=latest` and `VITE_HOSTED_APP_URL` set to the hosted fixture's HTTPS origin. Serve the static assets with an index fallback for application routes. Expose the isolated installed backend on a second HTTPS origin with HTTP and WebSocket forwarding. Keep the backend's CORS responses and forward the public host and scheme.

Mint a one-time link with `pair --scope orchestration:read`. Observe request starts and WebSocket connections to the backend before opening the hosted `/pair` route. Pass the backend origin as `host` and the pairing token in the fragment. Verify **Add this backend?** names the backend. Capture the dialog and confirm that the browser has started zero backend requests before clicking **Add backend**. Open the seeded thread and reload it. Check that the same DPoP session remains active and a fresh browser context cannot redeem the used link.

The [hosted pairing receipt](observations/hosted-chromium-macos/approved-pairing/receipt.json) records the two loopback HTTPS fixture origins, the confirmation and thread screenshots, and the sanitized exchange through WSS. The official hosted deployment identity remains open.

## Capture the bundled desktop connection and thread link

1. Back up a seeded Replay database with zero active sessions. Copy the backup, `environment-id`, and Replay `settings.json` into `state/userdata` in a new scratch home per launch.
2. Use the isolated launch environment from the seed procedure. Set `T3CODE_PORT` to a free loopback port and pass `sail://threads/<environment-id>/<encoded-thread-id>` as an argument to the installed executable. Set the window to 1100 × 780 points on a 2× display in dark mode.
3. Use `lsof -nP -iTCP:<port> -sTCP:LISTEN` and `ps` to check that the listener is a child of the app. Read the environment descriptor and check protocol 2 and the `desktop-managed` update capability. Use the packaged CLI to list sessions in the scratch home and check for the new desktop bearer session.
4. Verify **Compatibility replay** opens with its saved reply and the composer focused. Capture the whole window with [the macOS capture tool](../capture-macos.swift). Check that the copied database retains the original run and messages.

The [desktop activation comparison](observations/electron-macos-arm64/local-activation/comparison.json) records one launch per build. The launch traces match. The screenshots differ by 3,485 pixels, including the candidate's Poteto control and the shifted Showcase control.

## Repeat the Linux Debian desktop capture

Put the pinned `Sail-0.1.17-arm64.deb` or `Sail-0.1.17-x64.deb` in `$input` with the activation fixture's `seed.sqlite`, `thread-id`, and `replay.tar`. The [Replay setup script](replay-fixture.sh) generates the source archive as `replay-source.tar`. Use the same SQLite backup for both installations and a new output directory for each.

```sh
platform=linux/arm64
fixture="$PWD/tests/migration"
docker build --platform "$platform" -t sail-migration-deb "$fixture/incumbent/linux-electron"
docker run --platform "$platform" --rm --init --network none \
  --hostname sail-migration-fixture --shm-size 256m \
  --mount "type=bind,src=$input,dst=/input,readonly" \
  --mount "type=bind,src=$fixture,dst=/fixtures,readonly" \
  --mount "type=bind,src=$output,dst=/out" \
  sail-migration-deb sh /fixtures/incumbent/linux-electron/capture.sh
```

Use `linux/amd64` for the x64 package. The archived x64 runs use Rosetta in Docker on arm64. Each run installs the release in a fresh container, then starts Sail as an unprivileged user under Xvfb with `--no-sandbox` and software compositing. The probe checks that the argv link opens the copied thread with composer focus on the bundled protocol-2 server. It closes the sidebar and details panel, clears composer focus, and resizes the X11 window from 1100 to 1101 and back to 1100 pixels to repaint the settled layout. It captures the whole 1100 × 780 window in light English at 1× scale after the layout stabilizes. After desktop shutdown it checks listener cleanup and compares the full saved message and run payloads against the seed.

Use `capture.png` and the sanitized `state.json` in the comparison. Keep `desktop.private.log` in scratch. The [arm64](observations/electron-linux-arm64/deb-settled/) and [x64](observations/electron-linux-x64/deb-settled/) receipts cover settled Replay and bundled-server activation for this profile.

Append `--display` to the capture command to repeat the six chat display states. The probe selects light and dark in Appearance, applies native zoom with Ctrl+0 and two Ctrl+= presses, and selects Deutsch in General. It also opens and closes the mobile sidebar sheet at 640 × 780 and the docked sidebar at 1280 × 780. The latter captures keep both panels closed. Each state has its own full-window PNG. The run receipt records physical window dimensions and the renderer's CSS dimensions separately.

The [arm64](observations/electron-linux-arm64/display/) and [x64](observations/electron-linux-x64/display/) comparison receipts use separate desktop installations and scratch homes. Compare repeat runs within the same architecture and profile.

### Capture Linux Chromium display variants

Append `--display` to the [Linux Chromium capture command](#linux). The fixture selects light and dark in Appearance and Deutsch in General, then verifies each change on the reloaded Replay thread. It opens and closes the responsive sidebar at 640 × 600 and 1280 × 780. The wide layout shows the host label, so both hosts use **Compatibility fixture**. The capture records the exact saved reply, code, and table in each state.

Capture Browser panel zoom last. The fixture calls the published `preview.adjust` operation for 125% and measures the resulting 768 × 576 CSS viewport at DPR 2.5 inside the 1920 × 1440 capture. A pilot reset to 100% left the renderer at the prior scale. The [comparison receipts](observations/served-chromium-linux/display/) compare two separate released installations and browser sessions.

### Repeat chat-link and palette navigation

Use the pinned arm64 OCI image from the release inventory to prepare a copy of the existing activation fixture.

```sh
python3 tests/migration/incumbent/linux-electron/seed-entrypoints.py "$input" "$navigation_input"
```

The seed script adds a second Replay thread through the packaged CLI. Its isolated Replay recording replies with an internal link to the existing `Compatibility replay` thread. Put the published Debian packages in `$navigation_input` and use it as the `/input` mount. Append `--entrypoints` to the Linux capture command. The probe opens the source thread before each action, clicks the rendered link chip, and then uses Ctrl+K, search, and Enter for the palette. It checks the saved destination and composer focus before clearing focus for each full-window capture.

For served web, use the same navigation seed and thread IDs with the [Linux Chromium capture command](#linux). Mount `$navigation_input/source-thread-id` at `/source-thread-id` read-only and append `--entrypoints`. Both actions must open the saved thread in its original environment, focus its composer, and preserve the stored Replay payloads. The screenshots capture the destination after clearing focus. [Linux Chromium navigation](observations/served-chromium-linux/entrypoints)

Use `--navigation-commands` with the same seed and mounts to capture direct URLs, palette search and creation, and the keyboard shortcuts. Repeat in a fresh capture directory within the same clock interval so the palette's relative timestamps match. An unknown thread URL in the paired environment opens an empty draft. The probe then returns to the saved thread. The keyboard checks use Ctrl+Shift+N, Ctrl+Shift+], and Ctrl+Alt+B. [Linux Chromium capture pairs](observations/served-chromium-linux/navigation-commands)

Use `--appearance-settings` with the original Replay seed in the Linux Chromium capture command. It opens the compact and wide sidebars, collapses the wide sidebar, and opens and closes the right panel on the saved thread. In Settings it captures light mode, dark mode, the German language selector after reload, and 125% Browser panel zoom. A separate reload checks that the selected dark mode survives. The probe checks both the CSS viewport and the physical PNG dimensions. [Appearance and workspace capture pairs](observations/served-chromium-linux/appearance-workspace)

### Capture Linux Chromium composer input

Use `--composer-input` with the original Replay seed. Mount a separate host output directory at `/runs` for each run and pass `/runs/chat` as the capture directory. The rendered Replay tool path stays the same across both containers.

Mount `NotoSansCJKjp-Regular.otf` from Noto Sans CJK 2.004 at `/japanese-font.otf` read-only. The runner checks the font hash and installs it in the scratch home. The Chrome process opens a loopback DevTools port inside the container for the composition probe. Keep the container's network disabled and leave its ports unpublished. [Pinned font source](https://github.com/notofonts/noto-cjk/blob/523d033d6cb47f4a80c58a35753646f5c3608a78/Sans/OTF/Japanese/NotoSansCJKjp-Regular.otf)

The probe captures draft restoration, a file mention, the model slash command, a clipboard paste, and a text attachment. It uses the Browser panel's Chromium page to compose and commit Japanese text, checks that Enter during composition leaves the saved thread unchanged, and records the rendered font. A separate held Replay turn queues a follow-up, then checks that editing and releasing the queue preserves that run ID and delivers the revised prompt once. [Composer capture pairs](observations/served-chromium-linux/composer-input)

The Rust verifier binds each capture to the observed route and raw state digest in the [Linux capture witness ledger](runtime/linux-capture-witnesses.json). The same ledger pins the display captures to their observed pixels and independent runs.

### Capture Linux Chromium transcript tools

Use `--transcript-tools` with the same seed, font mount, and `/runs/chat` layout as the composer capture. Start two containers with separate `/runs` mounts. The fixture pauses Replay after a partial reply and resumes the same run after capture. For finished command runs, it delays the provider's completion response so Sail renders its own whole-second elapsed label. The question capture pauses the label animation at its first frame and resumes it after the screenshot.

The probe expands the command output, answers the pending question, and opens the punctuated workspace citation. In a disposable Git worktree, it opens the `notes.txt` diff, maximizes the panel, and waits for the patch to finish fading in. It restores the panel size, then uses **Edit from here** to restore the file and return the second prompt to the composer. [Transcript capture pairs](observations/served-chromium-linux/transcript-tools)

## Capture Replay approval and denied access

Append `--approval` to the [Linux Chromium capture command](#linux) and start the two isolated runs together so the displayed reply time can match. The container restores the copied seed's project directory before running Replay. The probe creates two fresh threads, selects **Supervised**, and captures the prompt and both operator decisions. It waits for the visible work timer before the prompt capture and before declining. It samples the pending tool's animated highlight at the first frame, then resumes the animation.

The probe pairs a second browser origin with only `orchestration:read`. It verifies the pending controls are disabled, sends the approval command over that same cookie session, and checks the typed scope denial and unchanged request before the operator responds. [Linux Chromium approval](observations/served-chromium-linux/approval)

## Capture chat loading and reconnect

Append `--chat-states` to the [Linux Chromium capture command](#linux) for two new output directories. Each run pairs at its own gate, waits for the empty draft to resolve the fixture's `main` branch, and captures the loading view while the gate holds its thread subscription. The probe clears focus before each screenshot and checks the saved reply and exact table after release. After capturing the unavailable-thread view, it clicks **Open Environments** and verifies the Settings route. Each run writes three full-viewport PNGs and one state receipt. [Linux Chromium chat states](observations/served-chromium-linux/chat-states)

Run the packaged server with the seeded home. Put [the loopback gate](thread-load-gate.mjs) in front of it and pair the browser at the gate's port. Use a fresh origin or browser profile so the client has no saved transcript for the thread.

```sh
printf '%s\n' hold > "$gate_file"
node tests/migration/incumbent/thread-load-gate.mjs "$gate_port" "$server_port" "$thread_id" "$gate_file"
```

Capture the empty draft, then open the seeded thread. The gate holds the thread detail request while the released client shows **Loading messages...**. Write `open` to the gate file and confirm the Replay reply appears. For the error view, open that thread under an unpaired environment ID and follow **Open Environments**. [Chat states receipt](observations/served-chromium-macos/chat-states/receipt.json)

For reconnect, keep the gate open and leave an unsent draft in the loaded thread. Stop only the isolated packaged server. Capture the reconnect banner and use **Retry now**. Restart the same server and confirm the warning clears and the transcript and draft are present in that tab. [Reconnect receipt](observations/served-chromium-macos/disconnect-recover/receipt.json)

Append `--reconnect` to the [Linux Chromium capture command](#linux) for two new output directories. The Browser panel runs on a separate packaged server from the thread host. The probe stops the thread host with SIGINT and confirms its listener refuses connections before and after **Retry now**. It restarts the same home and confirms the saved cookie session opens a new WebSocket. The original tab, draft, and saved Replay payloads must survive. Each run writes online, offline, reconnecting, and recovered screenshots beside its state receipt. [Linux Chromium reconnect](observations/served-chromium-linux/disconnect-recover)

## Capture the Browser panel fixture

For two Linux Chromium repeats, use the [Linux capture command](#linux) with separate output directories. Mount `$PWD/scripts/scenarios/browser-tab-follows-page-title.e2e.ts` at `/preview-scenario.ts` read-only and append `--browser-preview`. The probe opens and maximizes the packaged Browser panel inside its fixture thread and clicks the page canvas. It checks the inner tab ID before and after the title change, after releasing client control, and again after evaluation. It reads the completed provider reply from the fixture database and compares it with the exact tool result. [Linux Chromium Browser panel](observations/served-chromium-linux/browser-panel)

Serve the page from [the title-change scenario](../../../scripts/scenarios/browser-tab-follows-page-title.e2e.ts) on loopback. Open it in the seeded thread's **Browser** panel and click the page canvas. Wait for the tab to display **Updated title** at the same address. Select **Release control** and use the thread provider's `preview_status` to locate the tab. Call `preview_evaluate` on that tab with the expression in the [Browser panel receipt](observations/served-chromium-macos/browser-panel/receipt.json). The receipt includes the packaged v0.1.17 screenshots and the tool's returned value.

The [browser availability receipt](observations/browser-availability.json) records earlier WebDriver startup attempts. The [coverage catalog](coverage-catalog.json) lists the current qualification targets.

The [run receipt](observations/run.json) records the installer, wire, and SQLite checks. Use the [launcher and runtime probe](runtime/README.md) to reproduce the installed package's startup and capability observations.
