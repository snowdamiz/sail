from contextlib import closing, contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import time
from urllib.request import Request, urlopen
from uuid import uuid4

from browser_capture import PROFILE, REPLAY_CODE, REPLAY_TABLE, SETTLE, snapshot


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
PAUSE_SPINNER = """(async () => {
  const glyph = document.querySelector('main button[aria-busy="true"] svg[role="status"]');
  const spin = glyph?.getAnimations().find(animation => animation.animationName === "spin");
  if (!spin) return false;
  spin.pause();
  spin.currentTime = 0;
  await spin.ready;
  window.fixtureSendSpinner = spin;
  return spin.playState === "paused" && spin.currentTime === 0;
})()"""
RESUME_SPINNER = "window.fixtureSendSpinner?.play()"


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
def gate(root):
    log = root / "send-once-wire.ndjson"
    with log.open("w") as output, subprocess.Popen(
        ["/usr/local/bin/node", "/fixture/send-once-gate.mjs", "47717", THREAD, "--hold"],
        stdout=output, stderr=output, env=os.environ | {"SAIL_MIGRATION_WS_MODULE": "/usr/share/nodejs/ws"},
    ) as proxy:
        try:
            deadline = time.monotonic() + 12
            while time.monotonic() < deadline and proxy.poll() is None:
                if bound := re.search(r"^Listening on (127\.0\.0\.1:[0-9]+)$", log.read_text(), re.M):
                    yield "http://" + bound[1], log
                    return
                time.sleep(0.05)
            raise RuntimeError("The send receipt gate did not start")
        finally:
            if proxy.poll() is None:
                proxy.terminate()
                try:
                    proxy.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proxy.kill()
                    proxy.wait()


def gate_request(origin, action, method="GET"):
    with urlopen(Request(origin + "/__send_once/" + action, method=method), timeout=5) as response:
        return json.load(response)


def capture(root, call, tab, name, document, details):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    state = evaluate(call, tab, f"({OBSERVE})({json.dumps(COMPOSER)})")
    assert state.pop("document") == document
    assert state["observed"]["title"] == TITLE
    state["observed"].update(details)
    return snapshot(root, call, tab, name, state)


def verify_persisted(database, events, expected_messages):
    assert [event["event"] for event in events] == ["send", "receipt-dropped", "restored", "send", "receipt-delivered"]
    sent, dropped, restored, retried, delivered = events
    assert sent["connection"] != retried["connection"] and sent["commandId"] == retried["commandId"]
    assert sent["commandSha256"] == retried["commandSha256"] and restored["blockedAttempts"] > 0
    assert (sent["connection"], sent["requestId"]) == (dropped["connection"], dropped["requestId"])
    assert (retried["connection"], retried["requestId"]) == (delivered["connection"], delivered["requestId"])
    assert dropped["receipt"] == delivered["receipt"]
    sequence = dropped["receipt"]["sequence"]
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("BEGIN")
        receipts = db.execute(
            """SELECT command_id, result_sequence, status FROM orchestration_command_receipts
               WHERE aggregate_id=? AND aggregate_kind='thread' AND command_type='message.dispatch'""",
            (THREAD,),
        ).fetchall()
        assert receipts == [(sent["commandId"], sequence, "accepted")]
        runs = db.execute(
            "SELECT run_id,status FROM orchestration_v2_projection_runs WHERE thread_id=?", (THREAD,),
        ).fetchall()
        assert len(runs) == 1 and runs[0][1] == "completed"
        rows = db.execute(
            """SELECT message_id, role, payload_json FROM orchestration_v2_projection_messages
               WHERE thread_id=? ORDER BY created_at, message_id""", (THREAD,),
        ).fetchall()
        messages = [{"role": role, "text": payload["text"], "streaming": payload["streaming"]}
                    for _, role, body in rows for payload in [json.loads(body)]]
        assert messages == expected_messages
        applied = db.execute(
            """SELECT sequence, event_type, payload_json FROM orchestration_events
               WHERE command_id=? AND stream_id=? ORDER BY sequence""", (sent["commandId"], THREAD),
        ).fetchall()
        assert applied[-1][0] == sequence
        created, = [json.loads(body) for _, kind, body in applied if kind == "run.created"]
        assert created["id"] == runs[0][0] and created["userMessageId"] == rows[0][0]
    return {"commandId": sent["commandId"], "receipt": {"sequence": sequence}, "receiptCount": 1,
            "runCount": 1, "runStatus": "completed", "messages": messages, "linkedUserMessageAndRun": True}


def capture_send_once(root, source, call, prepare, command):
    seed(root, command)
    states = {}
    with gate(root) as (origin, log):
        tab, seed_path, identity = prepare(call, source, origin)
        path = seed_path.rsplit("/", 1)[0] + "/" + THREAD
        call("preview_navigate", **tab, url=origin + path)
        call("preview_wait_for", **tab, selector=COMPOSER)
        call("preview_wait_for", **tab, text="Showcase")
        document = evaluate(call, tab, "({path: location.pathname, timeOrigin: performance.timeOrigin})")
        assert document["path"] == path
        call("preview_act", **tab, action="type", selector=COMPOSER, text=PROMPT)
        states["draft"] = capture(root, call, tab, "draft", document, {})
        draft = states["draft"]["observed"]
        assert draft["draft"] == PROMPT and draft["submitAvailable"] and draft["promptRows"] == []
        call("preview_act", **tab, action="click", selector=SUBMIT)

        call("preview_wait_for", **tab, text=BANNER, timeoutMs=25000)
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            status = gate_request(origin, "status")
            if status["blockedAttempts"] > 0:
                break
            time.sleep(0.05)
        assert status["held"] and status["receiptDropped"] and not status["receiptDelivered"]
        assert status["blockedAttempts"] > 0
        assert evaluate(call, tab, PAUSE_SPINNER)
        try:
            states["accepted-reply-lost"] = capture(root, call, tab, "accepted-reply-lost", document, {
                "receiptDropped": True, "retryBlockedBeforeRestore": True, "spinnerAtStart": True,
            })
        finally:
            evaluate(call, tab, RESUME_SPINNER)
        assert states["accepted-reply-lost"]["observed"]["reconnecting"]

        restored = gate_request(origin, "restore", "POST")
        assert not restored["held"] and restored["receiptDropped"] and not restored["receiptDelivered"]
        call("preview_wait_for", **tab, text="This turn is a replay.", timeoutMs=45000)
        call("preview_wait_for", **tab, selector="main .chat-markdown-shiki pre code .line:first-child")
        assert gate_request(origin, "status")["receiptDelivered"]
        call("preview_wait_for", **tab, selector=WORK_GROUP)
        call("preview_act", **tab, action="click", selector=WORK_GROUP + '[aria-expanded="false"]')
        call("preview_wait_for", **tab, selector=WORK_GROUP + '[aria-expanded="true"]')
        rendered = evaluate(call, tab, TRANSCRIPT)
        frozen = json.loads(
            Path("/fixture/observations/served-chromium-macos/send-once/receipt.json").read_text()
        )
        assert rendered == frozen["runs"][0]["browser"]["ordered"]
        call("preview_act", **tab, action="click", selector=WORK_GROUP + '[aria-expanded="true"]')
        assert evaluate(call, tab, SCROLL_TO_END)
        states["reconnected"] = capture(root, call, tab, "reconnected", document, {
            "orderedMessages": rendered, "sameBrowserDocument": True, "receiptDelivered": True,
        })
        recovered = states["reconnected"]["observed"]
        assert recovered["draft"] == "" and recovered["promptRows"] == [PROMPT] and recovered["finalReply"]
        assert not recovered["reconnecting"] and recovered["code"] == REPLAY_CODE and recovered["table"] == REPLAY_TABLE

        events = [json.loads(line) for line in log.read_text().splitlines() if line.startswith("{")]

    expected = json.loads(Path("/wire/incumbent-replay-v2.json").read_text())["expected"]["messages"]
    server = verify_persisted(root / "state/userdata/statev2.sqlite", events, expected)
    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"],
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(),
        "sendOnceStates": states, "wire": events, "server": server,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
