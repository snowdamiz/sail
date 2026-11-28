#!/bin/bash
set -euo pipefail

root=$1
fixture=/fixture
umask 077
mkdir "$root"
case "${2:-}" in
  --chat-states) touch "$root/chat-states" ;;
  --reconnect) touch "$root/reconnect" ;;
  --browser-preview) touch "$root/browser-preview" ;;
  --approval) touch "$root/approval" ;;
  --version-rejection) touch "$root/version-rejection" ;;
  --entrypoints) touch "$root/entrypoints" ;;
  --navigation-commands) touch "$root/navigation-commands" ;;
  --display) touch "$root/display" ;;
  --appearance-settings) touch "$root/appearance-settings" ;;
  --composer-input) touch "$root/composer-input" ;;
  --transcript-tools) touch "$root/transcript-tools" ;;
  --stop-relink) touch "$root/stop-relink" ;;
  --read-only) touch "$root/read-only" ;;
  --send-once) touch "$root/send-once" ;;
  --replay-resume) touch "$root/replay-resume" ;;
  --reading-position) touch "$root/reading-position" ;;
  "") ;;
  *) exit 2 ;;
esac
mkdir -p "$root"/{runtime,home,state/userdata,project,replay}
edition=0.1.17
archive_sha=207e0ad49666c4f1f71ddbeae944bc7f6db304350055e0a49ed40f27bfdc42df
if test -f /capture-source.json; then
  read -r edition archive_sha runtime_sha < <(python3 -I - <<'PY'
import json
from pathlib import Path
import re

source = json.loads(Path("/capture-source.json").read_text())
assert re.fullmatch(r"\d+\.\d+\.\d+", source["version"])
assert re.fullmatch(r"[0-9a-f]{64}", source["archiveSha256"])
assert re.fullmatch(r"[0-9a-f]{64}", source["runtimeSha256"])
print(source["version"], source["archiveSha256"], source["runtimeSha256"])
PY
  )
fi
printf '%s  %s\n' \
  "$archive_sha" /release.tar.gz \
  9f89b7ef6574e4bbf6ddda9f17f1fab5626e93d6f7d852653232d0d3554df975 /chrome.zip \
  | sha256sum -c -
test "$(uname -m)" = aarch64
tar -xzf /release.tar.gz --strip-components=1 -C "$root/runtime"
if test -f /capture-source.json; then
  printf '%s  %s\n' "$runtime_sha" "$root/runtime/t3" | sha256sum -c -
fi
tar -xf /replay-source.tar -C "$root/replay"
git init --quiet --initial-branch=main "$root/project"
if [ -f "$root/transcript-tools" ]; then
  mkdir "$root/project/reports"
  printf 'Title\nQuarterly draft body\n' > "$root/project/reports/100% #1? draft.md"
  printf 'Original fixture line\n' > "$root/project/notes.txt"
  git -C "$root/project" add .
  git -C "$root/project" -c user.name='Sail fixture' -c user.email='fixture@example.invalid' commit --quiet -m 'Fixture files'
fi

configured="$root/state/tools/chrome-headless-shell/linux-arm64"
mkdir -p "$configured"
unzip -q /chrome.zip -d "$configured"
mv "$configured/chrome-headless-shell-linux-arm64" "$configured/158.0.8127.88"
chrome="$configured/158.0.8127.88/chrome-headless-shell"
test "$("$chrome" --version)" = "Google Chrome for Testing 158.0.8127.88"
if [ -f "$root/composer-input" ] || [ -f "$root/transcript-tools" ]; then
  printf '%s  %s\n' 68a3fc98800b2a27b371f2fb79991daf3633bd89309d4ffaa6946fd587f375b5 /japanese-font.otf | sha256sum -c -
  mkdir -p "$root/home/.local/share/fonts"
  cp /japanese-font.otf "$root/home/.local/share/fonts/NotoSansCJKjp-Regular.otf"
fi
if [ -f "$root/composer-input" ]; then
  mv "$chrome" "$chrome.pinned"
  cat > "$chrome" <<'SH'
#!/bin/sh
exec "$0.pinned" "$@" --remote-debugging-address=127.0.0.1 --remote-debugging-port=47725
SH
  chmod +x "$chrome"
fi

python3 - "$root" <<'PY'
import json
from pathlib import Path
import shutil
import sqlite3
import sys

root = Path(sys.argv[1])
with sqlite3.connect("file:/seed.sqlite?immutable=1", uri=True) as source:
    with sqlite3.connect(root / "state/userdata/statev2.sqlite") as target:
        source.backup(target)
    if any((root / case).is_file() for case in ("approval", "read-only", "reading-position", "navigation-commands", "composer-input")):
        workspace, = source.execute(
            "SELECT workspace_root FROM projection_projects WHERE title='Compatibility demo'"
        ).fetchone()
        workspace = Path(workspace)
        assert Path("/tmp") in workspace.parents and workspace.name == "project"
        shutil.copytree(root / "project", workspace)
        if (root / "composer-input").is_file():
            (workspace / "src").mkdir()
            (workspace / "src/fixture-reference.ts").write_text("export const value = 1;\n")
            (root / "project/src").mkdir()
            shutil.copyfile(workspace / "src/fixture-reference.ts", root / "project/src/fixture-reference.ts")
settings = {"providerInstances": {
    "devReplay": {
        "displayName": "Replay (dev)",
        "driver": "acpRegistry",
        "config": {
            "source": "local",
            "commandPath": "/usr/local/bin/node",
            "commandArgs": [str(root / "replay/apps/server/scripts/dev-replay-agent.ts")],
        },
    },
    "captureProbe": {
        "displayName": "Capture fixture",
        "driver": "acpRegistry",
        "config": {
            "source": "local",
            "commandPath": "/usr/bin/python3",
            "commandArgs": ["/fixture/linux-chromium/provider.py", str(root)],
        },
    },
}}
if (root / "stop-relink").is_file():
    settings["providerInstances"]["heldReplay"] = {
        "displayName": "Replay (held stream)",
        "driver": "acpRegistry",
        "config": {
            "source": "local",
            "commandPath": "/usr/local/bin/node",
            "commandArgs": [
                "/fixture/linux-chromium/hold-replay.mjs",
                str(root / "replay/apps/server/scripts/dev-replay-agent.ts"),
                str(root / "held-replay.json"),
            ],
        },
    }
if (root / "replay-resume").is_file():
    replay = settings["providerInstances"]["devReplay"]["config"]
    replay["commandArgs"] = [
        "/fixture/linux-chromium/hold-replay.mjs", replay["commandArgs"][0],
        str(root / "held-replay.json"), str(root / "resume-provider"),
    ]
if (root / "composer-input").is_file() or (root / "transcript-tools").is_file():
    settings["providerInstances"]["heldReplay"] = {
        "displayName": "Replay (held stream)",
        "driver": "acpRegistry",
        "config": {
            "source": "local",
            "commandPath": "/usr/local/bin/node",
            "commandArgs": [
                "/fixture/linux-chromium/hold-replay.mjs",
                str(root / "replay/apps/server/scripts/dev-replay-agent.ts"),
                str(root / "held-replay.json"), str(root / "resume-provider"),
                *(["--follow-up"] if (root / "composer-input").is_file() else []),
            ],
        },
    }
if (root / "transcript-tools").is_file():
    replay = settings["providerInstances"]["devReplay"]["config"]
    settings["providerInstances"]["pacedReplay"] = {
        "displayName": "Replay (dev)",
        "driver": "acpRegistry",
        "config": {
            **replay,
            "commandArgs": ["/fixture/linux-chromium/pace-replay.mjs", *replay["commandArgs"]],
        },
    }
(root / "state/userdata/settings.json").write_text(json.dumps(settings))
PY

export HOME="$root/home"
export SAIL_HOME="$root/state"
export T3CODE_HOME="$root/state"
export T3CODE_TELEMETRY_ENABLED=false
export T3CODE_SERVER_BROWSER_SANDBOX=0
case "${2:-}" in
  --version-rejection|--display|--appearance-settings|--stop-relink|--read-only|--send-once|--replay-resume|--reading-position|--navigation-commands|--composer-input|--transcript-tools)
    export T3CODE_ENVIRONMENT_LABEL="Compatibility fixture" ;;
esac
cli="$root/runtime/t3"
test "$("$cli" --version)" = "t3 v$edition"
"$cli" serve --base-dir "$root/state" --host 127.0.0.1 --port 47717 --startup-pairing off \
  > "$root/server.private.log" 2>&1 &
server_pid=$!
trap 'kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true' EXIT
for i in $(seq 1 100); do
  if curl -fsS http://127.0.0.1:47717/.well-known/t3/environment > "$root/descriptor.private.json" 2>/dev/null; then
    break
  fi
  kill -0 "$server_pid"
  sleep 0.3
done
test -s "$root/descriptor.private.json"
"$cli" project add --base-dir "$root/state" --title 'Capture fixture' "$root/project" > "$root/cli.private.log"
"$cli" thread start --base-dir "$root/state" --provider captureProbe --model default \
  --title 'Capture fixture' --wait --json "$root/project" 'Capture the saved Replay thread' \
  > "$root/capture-run.private.json"
test -s "$root/state.json"
if [ -f "$root/chat-states" ]; then
  for state in empty initial-loading error; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/reconnect" ]; then
  for state in online offline reconnecting recovered; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/browser-preview" ]; then
  for state in preview-rendered tool-result; do
    test -s "$root/$state/capture.png"
  done
  python3 "$fixture/linux-chromium/browser_preview.py" "$root"
elif [ -f "$root/approval" ]; then
  for state in requested approved denied; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/version-rejection" ]; then
  for state in exact-version-rejected retry-update; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/entrypoints" ]; then
  for state in chat-link palette-link; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/navigation-commands" ]; then
  for state in known-thread unknown-thread linked-thread searched selected created new-thread switch-thread panel-toggle; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/display" ]; then
  for state in light dark zoomed translated compact wide; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/appearance-settings" ]; then
  for state in light dark zoomed translated persisted wide compact sidebar-collapsed panel-open; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/composer-input" ]; then
  for state in attachment draft-restored editing ime-composition mention pasted queued slash-command; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/transcript-tools" ]; then
  for state in streaming tool-output question citation diff checkpoint-restored; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/stop-relink" ]; then
  for state in streaming stopped session-revoked relink; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/read-only" ]; then
  for state in composer-restricted server-denial; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/send-once" ]; then
  for state in draft accepted-reply-lost reconnected; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/replay-resume" ]; then
  for state in streaming disconnected-between-chunks cursor-replayed; do
    test -s "$root/$state/capture.png"
  done
elif [ -f "$root/reading-position" ]; then
  for state in long-settled panel-open empty; do
    test -s "$root/$state/capture.png"
  done
else
  test -s "$root/receipt.json"
  test -s "$root/capture.png"
fi
