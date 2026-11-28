from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
from runpy import run_path
import sqlite3
import time
from urllib.parse import quote
from uuid import uuid4

from browser_capture import PROFILE, SETTLE, snapshot


ORIGIN = "http://127.0.0.1:47717"
TITLE = "Compatibility stop"
PROMPT = "Give me a short tour"
CHUNKS = ["The project has ", "a single math "]
PARTIAL = "".join(CHUNKS).strip()
STOP = 'button[aria-label="Stop generation"]'
COMPOSER = f'main [contenteditable="true"][aria-label="Message {TITLE}"]'
BANNER = "Run interrupted"
PAIRING = "Pair with this environment"
WORKING = "Working for 12s"
AUTH = """(async () => {
  const response = await fetch("/api/auth/session", {cache: "no-store"});
  const session = await response.json();
  return {status: response.status, authenticated: session.authenticated,
          method: session.sessionMethod ?? null};
})()"""
WATCH_SOCKET = """(async () => {
  const response = await fetch("/api/auth/websocket-ticket/rpc", {method: "POST"});
  if (!response.ok) throw new Error("Socket witness ticket rejected");
  const {ticket} = await response.json();
  const url = new URL("/ws?orchestrationProtocol=2", location.origin);
  url.protocol = "ws:";
  url.searchParams.set("wsTicket", ticket);
  const socket = new WebSocket(url);
  window.stopFixtureSocket = {pong: false, closed: false};
  socket.addEventListener("close", () => window.stopFixtureSocket.closed = true, {once: true});
  socket.addEventListener("message", event => {
    if (JSON.parse(event.data)._tag === "Pong") window.stopFixtureSocket.pong = true;
  });
  socket.addEventListener("open", () => socket.send(JSON.stringify({_tag: "Ping"})), {once: true});
  const deadline = performance.now() + 5000;
  while (!window.stopFixtureSocket.pong && performance.now() < deadline)
    await new Promise(requestAnimationFrame);
  return window.stopFixtureSocket.pong && !window.stopFixtureSocket.closed;
})()"""
CLOSED = """(async () => {
  const deadline = performance.now() + 5000;
  while (!window.stopFixtureSocket?.closed && performance.now() < deadline)
    await new Promise(requestAnimationFrame);
  return window.stopFixtureSocket?.closed === true;
})()"""
OBSERVE = """(() => {
  const main = document.querySelector("main");
  const text = main?.innerText ?? "";
  return {
    path: location.pathname,
    profile: """ + PROFILE + """,
    observed: {
      title: main?.querySelector("h2")?.textContent ?? null,
      stopVisible: !!document.querySelector('button[aria-label="Stop generation"]')?.getClientRects().length,
      composer: main?.querySelector('[contenteditable="true"]')?.ariaLabel ?? null,
      partialReply: text.includes("The project has a single math"),
      completedReply: text.includes("This turn is a replay."),
      banner: text.includes("Run interrupted") && text.includes("Stopped by user"),
      pairHeading: [...document.querySelectorAll("h1, h2")].some(
        element => element.textContent.trim() === "Pair with this environment"),
    },
  };
})()"""


def evaluate(call, tab, expression):
    return call("preview_evaluate", **tab, expression=expression)["value"]


def active_session(database):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        rows = db.execute(
            """SELECT session_id, last_connected_at FROM auth_sessions
               WHERE method = 'browser-session-cookie' AND revoked_at IS NULL""",
        ).fetchall()
    assert len(rows) == 1 and rows[0][1] is not None
    return rows[0][0]


def view(call, tab, path):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    observed = evaluate(call, tab, OBSERVE)
    assert observed.pop("path") == path
    return observed


def capture_stop_relink(root, source, call, prepare, pair, command):
    tab, seed_path, identity = prepare(call, source)
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    auth_ok = {"status": 200, "authenticated": True, "method": "browser-session-cookie"}

    def cli(*args):
        return command([root / "runtime/t3", *args, "--base-dir", root / "state"])

    run = json.loads(cli("thread", "start", "--provider", "heldReplay", "--model", "showcase",
                         "--title", TITLE, "--json", root / "project", PROMPT))
    assert run["runId"]
    thread = run["threadId"]
    path = seed_path.rsplit("/", 1)[0] + "/" + quote(thread, safe="")
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, text=PARTIAL)
    call("preview_wait_for", **tab, selector=STOP)
    assert evaluate(call, tab, AUTH) == auth_ok
    session = active_session(database)
    states = {}

    def server_state(status, streaming):
        raw = state_api["recorded_state"](database, thread)
        assert [(row[0], row[1]) for row in raw["runs"]] == [(run["runId"], status)]
        if not streaming:
            deadline = time.monotonic() + 15
            while not raw["runs"][0][2]["checkpointId"] and time.monotonic() < deadline:
                time.sleep(0.05)
                raw = state_api["recorded_state"](database, thread)
            assert raw["runs"][0][2]["checkpointId"], "The stopped run did not finish its checkpoint"
        assert [row[3] for row in raw["messages"]] == ["user", "assistant"]
        assert bool(raw["messages"][1][4]) == streaming
        state = json.loads(cli("thread", "show", "--json", "--messages", "10", thread))
        record = state["thread"]
        assert record["latestRunId"] == run["runId"] and record["pendingRequestCount"] == 0
        assert record["activeRunId"] == (run["runId"] if streaming else None)
        messages = [{key: row[key] for key in ("role", "text")} for row in state["messages"]]
        assert messages == [
            {"role": "user", "text": PROMPT}, {"role": "assistant", "text": "".join(CHUNKS)},
        ], messages
        return raw, {"status": status, "streaming": streaming, "sameRun": True,
                     "active": streaming, "runCount": 1, "pendingRequests": 0, "messages": messages,
                     "checkpointCommitted": bool(raw["runs"][0][2]["checkpointId"])}

    _, running = server_state("running", True)
    streaming = view(call, tab, path)
    assert streaming["observed"]["stopVisible"] and streaming["observed"]["partialReply"]
    assert not streaming["observed"]["completedReply"] and not streaming["observed"]["banner"]
    call("preview_wait_for", **tab, text=WORKING)
    streaming["observed"].update(server=running, workingLabel=WORKING)
    states["streaming"] = snapshot(root, call, tab, "streaming", streaming)
    assert evaluate(call, tab, f"document.body.innerText.includes({json.dumps(WORKING)})")

    call("preview_act", **tab, action="click", selector=STOP)
    call("preview_wait_for", **tab, text=BANNER)
    call("preview_wait_for", **tab, selector=COMPOSER)
    stopped_state, stopped_run = server_state("interrupted", False)
    (root / "stopped-state.private.json").write_text(json.dumps(stopped_state) + "\n")
    provider = json.loads((root / "held-replay.json").read_text())
    assert provider == {"chunks": CHUNKS, "cancelled": True, "stopReason": "cancelled"}
    stopped = view(call, tab, path)
    assert stopped["observed"]["banner"] and not stopped["observed"]["stopVisible"]
    assert stopped["observed"]["partialReply"] and stopped["observed"]["composer"] == f"Message {TITLE}"
    stopped["observed"].update(server=stopped_run, provider=provider)
    states["stopped"] = snapshot(root, call, tab, "stopped", stopped)

    assert evaluate(call, tab, WATCH_SOCKET)
    assert cli("auth", "session", "revoke", session).strip() == f"Revoked session {session}."
    assert evaluate(call, tab, CLOSED)
    auth_denied = {"status": 200, "authenticated": False, "method": None}
    assert evaluate(call, tab, AUTH) == auth_denied
    assert evaluate(call, tab, "location.pathname") == path
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, text=PAIRING)
    revoked = view(call, tab, "/pair")
    assert revoked["observed"]["pairHeading"]
    revoked["observed"].update(auth=auth_denied, witnessSocketClosed=True, fromOriginalRoute=True)
    states["session-revoked"] = snapshot(root, call, tab, "session-revoked", revoked)

    opened = call("preview_open", open=False, reuseExistingTab=False)
    assert opened["tabId"] != tab["tabId"]
    tab = {"tabId": opened["tabId"]}
    call("preview_resize", **tab, mode="freeform", width=640, height=600)
    call("preview_set_appearance", **tab, colorScheme="light")
    pair(call, tab)
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, selector=COMPOSER)
    call("preview_wait_for", **tab, text=BANNER)
    assert evaluate(call, tab, AUTH) == auth_ok
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        old = db.execute("SELECT revoked_at FROM auth_sessions WHERE session_id=?", (session,)).fetchone()
    assert old and old[0] is not None and active_session(database) != session
    reopened, same_run = server_state("interrupted", False)
    (root / "relinked-state.private.json").write_text(json.dumps(reopened) + "\n")
    assert reopened == stopped_state
    relink = view(call, tab, path)
    relink["observed"].update(auth=auth_ok, newSession=True, server=same_run, payloadsPreserved=True)
    states["relink"] = snapshot(root, call, tab, "relink", relink)

    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"],
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(),
        "stopRelinkStates": states,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
