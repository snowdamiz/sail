from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import time
from uuid import uuid4

from browser_capture import REPLAY_CODE, REPLAY_TABLE
from browser_replay import (
    BANNER, COMPOSER, PROMPT, SUBMIT, THREAD, capture, evaluate, gate_request,
    open_replay_thread, reveal_recovered_transcript, seed, wire_gate,
)


PAUSE_PENDING = """(async () => {
  const glyph = document.querySelector('main button[aria-busy="true"] svg[role="status"]');
  const spin = glyph?.getAnimations().find(animation => animation.animationName === "spin");
  if (!spin) return null;
  const pending = document.querySelector("main").getAnimations({subtree: true}).filter(animation =>
    animation === spin || (animation.playState === "running" && animation.effect?.getComputedTiming().endTime === Infinity)
  );
  for (const animation of pending) {
    animation.pause();
    animation.currentTime = 0;
  }
  await Promise.all(pending.map(animation => animation.ready));
  window.fixturePendingAnimations = pending;
  return pending.every(animation => animation.playState === "paused" && animation.currentTime === 0)
    ? pending.map(animation => animation.animationName).sort()
    : null;
})()"""
RESUME_PENDING = "window.fixturePendingAnimations?.forEach(animation => animation.play())"
OFFLINE_TIMER = "Working for 8s"


def verify_persisted(database, events, expected_messages):
    assert [event["event"] for event in events] == ["send", "receipt-dropped", "restored", "send", "receipt-delivered"]
    sent, dropped, restored, retried, delivered = events
    assert sent["connection"] <= restored["openedThrough"] < retried["connection"]
    assert sent["commandId"] == retried["commandId"]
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
    with wire_gate(root, "send-once-gate.mjs", "send-once-wire.ndjson", "--hold") as (origin, log):
        tab, document, identity = open_replay_thread(call, source, prepare, origin)
        call("preview_act", **tab, action="type", selector=COMPOSER, text=PROMPT)
        states["draft"] = capture(root, call, tab, "draft", document, {})
        draft = states["draft"]["observed"]
        assert draft["draft"] == PROMPT and draft["submitAvailable"] and draft["promptRows"] == []
        call("preview_act", **tab, action="click", selector=SUBMIT)

        call("preview_wait_for", **tab, text=BANNER, timeoutMs=25000)
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            status = gate_request(origin, "/__send_once/status")
            if status["blockedAttempts"] > 0:
                break
            time.sleep(0.05)
        assert status["held"] and status["receiptDropped"] and not status["receiptDelivered"]
        assert status["blockedAttempts"] > 0
        call("preview_wait_for", **tab, text=OFFLINE_TIMER)
        animations = evaluate(call, tab, PAUSE_PENDING)
        assert animations and "spin" in animations
        try:
            states["accepted-reply-lost"] = capture(root, call, tab, "accepted-reply-lost", document, {
                "receiptDropped": True, "retryBlockedBeforeRestore": True, "pendingAnimationsAtStart": animations,
                "workingLabel": OFFLINE_TIMER,
            })
        finally:
            evaluate(call, tab, RESUME_PENDING)
        assert states["accepted-reply-lost"]["observed"]["reconnecting"]
        assert evaluate(call, tab, f"document.body.innerText.includes({json.dumps(OFFLINE_TIMER)})")

        restored = gate_request(origin, "/__send_once/restore", "POST")
        assert not restored["held"] and restored["receiptDropped"] and not restored["receiptDelivered"]
        call("preview_wait_for", **tab, text="This turn is a replay.", timeoutMs=45000)
        call("preview_wait_for", **tab, selector="main .chat-markdown-shiki pre code .line:first-child")
        assert gate_request(origin, "/__send_once/status")["receiptDelivered"]
        reveal_recovered_transcript(call, tab)
        states["reconnected"] = capture(root, call, tab, "reconnected", document, {
            "sameBrowserDocument": True, "receiptDelivered": True,
        }, full_transcript=True)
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
