from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import subprocess
import time
from urllib.request import Request, urlopen

from browser_capture import PROFILE, SETTLE, snapshot


THREAD = "latency-00"
TITLE = "Compatibility replay 00"
PROMPT = "Give me a short tour"
BANNER = "Compatibility fixture is reconnecting"
COMPOSER = f'main [contenteditable="true"][aria-label="Message {TITLE}"]'
SUBMIT = 'main button[aria-label="Submit message"]'
WORK_GROUP = 'main button[aria-expanded]:has-text("Worked for ")'
OBSERVE = """(selector => {
  const main = document.querySelector("main");
  const composer = main.querySelector(selector);
  const code = main.querySelector(".chat-markdown-shiki pre code");
  const profile = """ + PROFILE + """;
  if (code) profile.fonts.push(getComputedStyle(code).fontFamily);
  const submit = main.querySelector('button[aria-label="Submit message"]');
  return {
    document: {path: location.pathname, timeOrigin: performance.timeOrigin},
    profile,
    observed: {
      title: main.querySelector("h2")?.textContent ?? null,
      draft: composer?.innerText.trim() ?? null,
      submitAvailable: !!submit && !submit.disabled,
      promptRows: [...main.querySelectorAll('[data-message-role="user"]')]
        .map(row => row.querySelector(".chat-markdown")?.innerText.trim()),
      finalReply: main.innerText.includes("This turn is a replay."),
      reconnecting: main.innerText.includes("Compatibility fixture is reconnecting"),
      code: code?.innerText.trim() ?? null,
      table: [...(main.querySelector("table")?.rows ?? [])].map(
        row => [...row.cells].map(cell => cell.innerText.trim())),
    },
  };
})"""
TRANSCRIPT = r"""[...document.querySelectorAll("main [data-message-role]")].map(row =>
  [row.dataset.messageRole, row.querySelector(".chat-markdown")?.innerText.replace(/\s+/g, " ").trim()])"""
SCROLL_TO_END = """(() => {
  const timeline = document.querySelector(".messages-timeline-scroll");
  if (!timeline) return false;
  timeline.scrollTo({top: timeline.scrollHeight, behavior: "instant"});
  return true;
})()"""


def evaluate(call, tab, expression):
    return call("preview_evaluate", **tab, expression=expression)["value"]


def seed(root, command):
    workspace = root / "recovery-project"
    command(["git", "init", "--quiet", "--initial-branch=main", workspace])
    token = command([
        root / "runtime/t3", "auth", "session", "issue", "--base-dir", root / "state", "--token-only",
        "--scope", "orchestration:read", "--scope", "orchestration:operate",
    ]).strip()
    observed = command(
        ["/usr/local/bin/node", "/fixture/chat-latency/seed.mjs", "http://127.0.0.1:47717", workspace, "1"],
        env=os.environ | {"SAIL_WIRE_OPERATE_TOKEN": token},
    )
    assert json.loads(observed) == [THREAD]


@contextmanager
def wire_gate(root, script, log_name, *options):
    log = root / log_name
    with log.open("w") as output, subprocess.Popen(
        ["/usr/local/bin/node", f"/fixture/{script}", "47717", THREAD, *options],
        stdout=output, stderr=output, env=os.environ | {"SAIL_MIGRATION_WS_MODULE": "/usr/share/nodejs/ws"},
    ) as proxy:
        try:
            deadline = time.monotonic() + 12
            while time.monotonic() < deadline and proxy.poll() is None:
                if bound := re.search(r"^Listening on (127\.0\.0\.1:[0-9]+)$", log.read_text(), re.M):
                    yield "http://" + bound[1], log
                    return
                time.sleep(0.05)
            raise RuntimeError("The loopback wire gate did not start")
        finally:
            if proxy.poll() is None:
                proxy.terminate()
                try:
                    proxy.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proxy.kill()
                    proxy.wait()


def gate_request(origin, path, method="GET"):
    with urlopen(Request(origin + path, method=method), timeout=5) as response:
        return json.load(response)


def capture(root, call, tab, name, document, details, *, full_transcript=False):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    expected = None
    if full_transcript:
        frozen = json.loads(
            Path("/fixture/observations/served-chromium-macos/send-once/receipt.json").read_text()
        )
        expected = frozen["runs"][0]["browser"]["ordered"]

    def read():
        state = evaluate(call, tab, f"({OBSERVE})({json.dumps(COMPOSER)})")
        assert state.pop("document") == document
        assert state["observed"]["title"] == TITLE
        state["observed"].update(details)
        if expected is not None:
            rendered = evaluate(call, tab, TRANSCRIPT)
            assert rendered == expected, "The displayed transcript differs from Replay"
            state["observed"]["orderedMessages"] = rendered
        return state

    state = read()
    captured = snapshot(root, call, tab, name, state.copy())
    if full_transcript:
        assert read() == state, "The recovered view changed during screenshot capture"
    return captured


def open_replay_thread(call, source, prepare, origin):
    tab, seed_path, identity = prepare(call, source, origin)
    path = seed_path.rsplit("/", 1)[0] + "/" + THREAD
    call("preview_navigate", **tab, url=origin + path)
    call("preview_wait_for", **tab, selector=COMPOSER)
    call("preview_wait_for", **tab, text="Showcase")
    document = evaluate(call, tab, "({path: location.pathname, timeOrigin: performance.timeOrigin})")
    assert document["path"] == path
    return tab, document, identity


def reveal_recovered_transcript(call, tab):
    call("preview_wait_for", **tab, selector=WORK_GROUP)
    call("preview_act", **tab, action="click", selector=WORK_GROUP + '[aria-expanded="false"]')
    call("preview_wait_for", **tab, selector=WORK_GROUP + '[aria-expanded="true"]')
    assert evaluate(call, tab, SCROLL_TO_END)
