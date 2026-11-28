from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import time
from uuid import uuid4

from browser_capture import REPLAY_CODE, REPLAY_TABLE
from browser_replay import (
    BANNER, COMPOSER, PROMPT, SUBMIT, THREAD, TRANSCRIPT, capture, evaluate, gate_request,
    open_replay_thread, reveal_recovered_transcript, seed, wire_gate,
)


CHUNKS = ["The project has ", "a single math "]
PARTIAL = "".join(CHUNKS)
STREAMING_TIMER = "Working for 12s"
OFFLINE_TIMER = "Working for 18s"
STOP = 'button[aria-label="Stop generation"]'


def server_state(database):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("BEGIN")
        run, = db.execute(
            "SELECT run_id, status, payload_json FROM orchestration_v2_projection_runs WHERE thread_id=?",
            (THREAD,),
        ).fetchall()
        messages = []
        for identifier, body in db.execute(
            """SELECT message_id, payload_json FROM orchestration_v2_projection_messages
               WHERE thread_id=? ORDER BY created_at, message_id""", (THREAD,),
        ):
            row = json.loads(body)
            messages.append({"id": identifier, **{key: row[key] for key in ("role", "text", "streaming")}})
    return {"runId": run[0], "status": run[1], "checkpointCommitted": bool(json.loads(run[2])["checkpointId"]),
            "messages": messages}


def wait_for(check, label, seconds=20):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.05)
    raise RuntimeError(f"Timed out waiting for {label}")


def capture_partial(root, call, tab, name, document, timer, *, offline):
    call("preview_wait_for", **tab, text=timer)
    transcript = [["user", PROMPT], ["assistant", PARTIAL.strip()]]
    assert evaluate(call, tab, TRANSCRIPT) == transcript
    stop_visible = evaluate(call, tab, f"!!document.querySelector({json.dumps(STOP)})?.getClientRects().length")
    assert type(stop_visible) is bool
    value = capture(root, call, tab, name, document, {
        "orderedMessages": transcript, "workingLabel": timer, "stopVisible": stop_visible,
    })
    assert evaluate(call, tab, f"document.body.innerText.includes({json.dumps(timer)})")
    assert evaluate(call, tab, TRANSCRIPT) == transcript
    observed = value["observed"]
    assert observed["promptRows"] == [PROMPT] and not observed["finalReply"]
    assert observed["reconnecting"] == offline
    return value


def verify_resumed(wire, before, after, expected, acknowledged_before_capture):
    cut, resumed = wire["cut"], wire["resumed"]
    assert wire["blockedAttempts"] > 0 and not wire["held"]
    assert wire["httpSnapshotsAfterCut"] == wire["rpcProjectionReadsAfterCut"] == 0
    assert cut["connection"] <= wire["openedThrough"] < resumed["connection"]
    assert resumed["afterSequence"] == cut["sequence"]
    assert resumed["requestCompletionMarker"] is True
    partial = cut["partial"]
    assert partial["runId"] == before["runId"] == after["runId"] and partial["sequence"] <= cut["sequence"]
    assert {key: partial[key] for key in ("id", "role", "text", "streaming")} == before["messages"][1]
    events = resumed["events"]
    sequences = [cut["sequence"], *(record["sequence"] for record in events)]
    assert len(sequences) == len(set(sequences)) and sequences == sorted(sequences)
    assert sequences[-1] == resumed["synchronizedThrough"] == resumed["acknowledgedThrough"] == acknowledged_before_capture
    cursor = sequences[-1]
    for event in resumed["postSynchronization"]:
        assert event["type"] == "thread.visit-recorded" and event["sequence"] > cursor
        cursor = event["sequence"]
    assert any(record.get("run") == {"id": before["runId"], "status": "completed"} for record in events)

    by_id = {row["id"]: row for row in before["messages"]}
    for event in events:
        if (message := event.get("message")) is not None:
            assert message["runId"] == before["runId"]
            by_id[message["id"]] = {key: message[key] for key in ("id", "role", "text", "streaming")}
    assert list(by_id.values()) == after["messages"]
    assert [{key: row[key] for key in ("role", "text", "streaming")} for row in after["messages"]] == expected


def capture_replay_resume(root, source, call, prepare, command):
    seed(root, command)
    database = root / "state/userdata/statev2.sqlite"
    states = {}
    with wire_gate(root, "replay-resume-gate.mjs", "replay-resume-wire.private.log") as (origin, _):
        tab, document, identity = open_replay_thread(call, source, prepare, origin)
        call("preview_act", **tab, action="type", selector=COMPOSER, text=PROMPT)
        call("preview_act", **tab, action="click", selector=SUBMIT)
        call("preview_wait_for", **tab, text=PARTIAL.strip())
        call("preview_wait_for", **tab, selector=STOP)
        states["streaming"] = capture_partial(root, call, tab, "streaming", document, STREAMING_TIMER, offline=False)
        before = server_state(database)
        assert before["status"] == "running" and not before["checkpointCommitted"]
        assert [row["role"] for row in before["messages"]] == ["user", "assistant"]
        assert before["messages"][1]["text"] == PARTIAL and before["messages"][1]["streaming"]
        cut = gate_request(origin, "/__replay_resume/cut", "POST")
        assert cut["partial"]["text"] == PARTIAL and cut["partial"]["streaming"]

        call("preview_wait_for", **tab, text=BANNER)
        states["disconnected-between-chunks"] = capture_partial(
            root, call, tab, "disconnected-between-chunks", document, OFFLINE_TIMER, offline=True,
        )
        blocked = gate_request(origin, "/__replay_resume/status")
        assert blocked["held"] and blocked["blockedAttempts"] > 0 and blocked["resumed"] is None
        assert server_state(database) == before
        (root / "resume-provider").touch()

        def offline_completion():
            result = server_state(database)
            return result if result["status"] == "completed" and result["checkpointCommitted"] else None

        offline = wait_for(offline_completion, "the completed run and checkpoint while offline")
        still_blocked = gate_request(origin, "/__replay_resume/status")
        assert still_blocked["held"] and still_blocked["resumed"] is None
        assert evaluate(call, tab, TRANSCRIPT) == [["user", PROMPT], ["assistant", PARTIAL.strip()]]
        restore = gate_request(origin, "/__replay_resume/restore", "POST")
        assert restore["blockedAttempts"] > 0

        def acknowledged_resume():
            result = gate_request(origin, "/__replay_resume/status")
            return result if (result["resumed"] or {}).get("acknowledgedThrough") else None

        synchronized = wait_for(acknowledged_resume, "browser acknowledgement through synchronization", seconds=45)
        acknowledged_before_capture = synchronized["resumed"]["acknowledgedThrough"]
        call("preview_wait_for", **tab, text="This turn is a replay.", timeoutMs=45000)
        call("preview_wait_for", **tab, selector="main .chat-markdown-shiki pre code .line:first-child")
        reveal_recovered_transcript(call, tab)
        states["cursor-replayed"] = capture(root, call, tab, "cursor-replayed", document, {
            "sameBrowserDocument": True, "completedWhileOffline": True,
        }, full_transcript=True)
        observed = states["cursor-replayed"]["observed"]
        assert observed["finalReply"] and not observed["reconnecting"]
        assert observed["code"] == REPLAY_CODE and observed["table"] == REPLAY_TABLE

        wire = gate_request(origin, "/__replay_resume/status")
        expected = json.loads(Path("/wire/incumbent-replay-v2.json").read_text())["expected"]["messages"]
        verify_resumed(wire, before, offline, expected, acknowledged_before_capture)
        assert server_state(database) == offline

    provider = json.loads((root / "held-replay.json").read_text())
    assert provider == {"chunks": CHUNKS, "cancelled": False, "stopReason": "end_turn"}
    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"],
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(),
        "acknowledgedBeforeCapture": acknowledged_before_capture,
        "replayResumeStates": states, "wire": wire, "before": before, "completedOffline": offline, "provider": provider,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
