from hashlib import file_digest, sha256
import json
from pathlib import Path
from runpy import run_path
from uuid import uuid4

from browser_capture import PROFILE, REPLAY_CODE, REPLAY_TABLE, REPLAY_TITLE, SETTLE, snapshot


ORIGIN = "http://127.0.0.1:47717"
READER_ORIGIN = "http://localhost:47717"
WRITER_SCOPES = ["orchestration:operate", "orchestration:read"]
DRAFT = "A read-only draft"
RESTRICTED = "This connection cannot change threads."
COMPOSER = f'main [contenteditable="true"][aria-label="Message {REPLAY_TITLE}"]'
NOTICE = "Permissions have changed for Compatibility fixture"
GRANTS = """(async () => {
  const response = await fetch("/api/auth/session", {cache: "no-store"});
  const session = await response.json();
  return {status: response.status, authenticated: session.authenticated, method: session.sessionMethod,
          scopes: session.scopes, permissions: session.permissions};
})()"""
OBSERVE = """(selector => {
  const editor = document.querySelector(selector);
  const main = editor.closest("main");
  const submit = editor.closest("form").querySelector('button[type="submit"]');
  const code = main.querySelector(".chat-markdown-shiki pre code");
  const profile = """ + PROFILE + """;
  profile.fonts.push(getComputedStyle(code).fontFamily);
  return {
    path: location.pathname,
    profile,
    observed: {
      title: main.querySelector("h2")?.textContent,
      draft: editor.innerText.trim(),
      editable: editor.isContentEditable,
      composer: editor.ariaLabel,
      focused: document.activeElement === editor,
      submitDisabled: submit.disabled,
      submitLabel: submit.ariaLabel,
      reply: main.innerText.includes("This turn is a replay."),
      code: code.innerText.trim(),
      table: [...main.querySelector("table").rows].map(row =>
        [...row.cells].map(cell => cell.innerText.trim())),
    },
  };
})"""
DISPATCH = """(async payload => {
  const response = await fetch("/api/auth/websocket-ticket/rpc", {method: "POST"});
  if (!response.ok) throw new Error("Cookie RPC ticket was refused");
  const {ticket} = await response.json();
  const url = new URL("/ws?orchestrationProtocol=2", location.origin);
  url.protocol = "ws:";
  url.searchParams.set("wsTicket", ticket);
  const socket = new WebSocket(url);
  function send(id, tag, payload) {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        socket.removeEventListener("message", received);
        reject(new Error("Fixture RPC did not complete"));
      }, 5000);
      function received(event) {
        const frame = JSON.parse(event.data);
        if (frame._tag !== "Exit" || String(frame.requestId) !== id) return;
        clearTimeout(timer);
        socket.removeEventListener("message", received);
        resolve(frame.exit);
      }
      socket.addEventListener("message", received);
      socket.send(JSON.stringify({_tag: "Request", id, tag, payload, headers: []}));
    });
  }
  try {
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("Cookie WebSocket upgrade timed out")), 5000);
      socket.addEventListener("open", () => { clearTimeout(timer); resolve(); }, {once: true});
      socket.addEventListener("error", () => {
        clearTimeout(timer);
        reject(new Error("Cookie WebSocket upgrade failed"));
      }, {once: true});
    });
    const target = {threadId: payload.threadId};
    const before = await send("1", "orchestration.getThreadProjection", target);
    const dispatch = await send("2", "orchestration.dispatchCommand", payload);
    const after = await send("3", "orchestration.getThreadProjection", target);
    if (before._tag !== "Success" || after._tag !== "Success")
      throw new Error("Read of the fixture thread failed");
    return {
      ticketStatus: response.status,
      readBefore: {runs: before.value.runs.length, messages: before.value.messages.length},
      readAfter: {runs: after.value.runs.length, messages: after.value.messages.length},
      projectionUnchanged: JSON.stringify(before.value) === JSON.stringify(after.value),
      dispatch,
    };
  } finally {
    socket.close();
  }
})"""


def evaluate(call, tab, expression):
    return call("preview_evaluate", **tab, expression=expression)["value"]


def open_thread(call, tab, origin, path):
    call("preview_navigate", **tab, url=origin + path)
    call("preview_wait_for", **tab, selector=COMPOSER)
    call("preview_wait_for", **tab, selector="main .chat-markdown-shiki pre code .line:first-child")
    call("preview_wait_for", **tab, text="This turn is a replay.")


def view(call, tab, path):
    state = evaluate(call, tab, f"({OBSERVE})({json.dumps(COMPOSER)})")
    assert state.pop("path") == path
    observed = state["observed"]
    assert observed["title"] == REPLAY_TITLE and observed["reply"]
    assert observed["code"] == REPLAY_CODE and observed["table"] == REPLAY_TABLE
    assert observed["draft"] == DRAFT and observed["editable"] and observed["composer"] == f"Message {REPLAY_TITLE}"
    return state


def capture_view(root, call, tab, path, name, details):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    state = view(call, tab, path)
    assert not state["observed"]["focused"] and state["observed"]["submitDisabled"]
    assert not evaluate(call, tab, f"document.body.innerText.includes({json.dumps(NOTICE)})")
    state["observed"].update(details)
    return snapshot(root, call, tab, name, state)


def capture_read_only(root, source, call, prepare, pair):
    writer, path, identity = prepare(call, source, scopes=WRITER_SCOPES)
    reader = {"tabId": call("preview_open", open=False, reuseExistingTab=False)["tabId"]}
    call("preview_resize", **reader, mode="freeform", width=640, height=600)
    call("preview_set_appearance", **reader, colorScheme="light")
    pair(call, reader, READER_ORIGIN, scopes=("orchestration:read",))
    open_thread(call, reader, READER_ORIGIN, path)
    reader_grants = evaluate(call, reader, GRANTS)
    assert reader_grants == {
        "status": 200, "authenticated": True, "method": "browser-session-cookie",
        "scopes": ["orchestration:read"], "permissions": ["orchestration:read"],
    }
    call("preview_wait_for", **reader, text=NOTICE)
    call("preview_act", **reader, action="click", selector='button:has-text("Dismiss")')

    thread = Path("/thread-id").read_text().strip()
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    original = state_api["recorded_state"](database, thread)
    pinned = json.loads(Path("/fixture/runtime/cli-lifecycle-seed.json").read_text())
    with Path("/seed.sqlite").open("rb") as seed:
        seed_digest = file_digest(seed, "sha256").hexdigest()
    assert seed_digest == pinned["seedDatabaseSha256"]
    assert state_api["state_fingerprint"](original) == pinned["fingerprint"]

    call("preview_act", **reader, action="type", selector=COMPOSER, text=DRAFT)
    before = view(call, reader, path)["observed"]
    call("preview_act", **reader, action="press", key="Enter")
    after = view(call, reader, path)["observed"]
    assert before == after and after["focused"] and after["submitDisabled"] and after["submitLabel"] == RESTRICTED
    assert state_api["recorded_state"](database, thread) == original
    captures = {"composer-restricted": capture_view(root, call, reader, path, "composer-restricted", {
        "grants": reader_grants, "enterPreservedDraftAndFocus": True, "permissionsNoticeDismissed": True,
    })}

    contract = json.loads(Path("/wire/incumbent-replay-v2.json").read_text())
    payload = contract["sendMessage"] | {
        "threadId": thread, "commandId": "p01-read-only-send", "messageId": "p01-read-only-message", "text": DRAFT,
    }
    expression = f"({DISPATCH})({json.dumps(payload)})"
    denial = evaluate(call, reader, expression)
    assert denial == {
        "ticketStatus": 200, "readBefore": {"runs": 1, "messages": 3}, "readAfter": {"runs": 1, "messages": 3},
        "projectionUnchanged": True, "dispatch": contract["expected"]["deniedExit"],
    }, denial
    assert state_api["recorded_state"](database, thread) == original
    captures["server-denial"] = capture_view(root, call, reader, path, "server-denial", {
        "grants": reader_grants, "sameCookieReadAndDispatch": True, "denial": denial, "storedPayloadsPreserved": True,
    })

    open_thread(call, writer, ORIGIN, path)
    writer_grants = evaluate(call, writer, GRANTS)
    for field in ("scopes", "permissions"):
        writer_grants[field] = sorted(writer_grants[field])
    assert writer_grants == {
        "status": 200, "authenticated": True, "method": "browser-session-cookie",
        "scopes": WRITER_SCOPES, "permissions": WRITER_SCOPES,
    }, writer_grants
    call("preview_act", **writer, action="type", selector=COMPOSER, text=DRAFT)
    assert not view(call, writer, path)["observed"]["submitDisabled"]
    accepted = evaluate(call, writer, expression)
    assert accepted["ticketStatus"] == 200 and accepted["dispatch"]["_tag"] == "Success"
    assert type(accepted["dispatch"]["value"]["sequence"]) is int
    assert accepted["readBefore"] == {"runs": 1, "messages": 3} and accepted["readAfter"]["runs"] == 2
    assert not accepted["projectionUnchanged"] and accepted["readAfter"]["messages"] >= 4
    after_write = state_api["recorded_state"](database, thread)
    expected_messages = [row for row in after_write["messages"] if row[0] == payload["messageId"]]
    assert len(expected_messages) == 1 and expected_messages[0][3] == "user" and expected_messages[0][-1]["text"] == DRAFT

    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"],
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(),
        "seedSha256": seed_digest, "stateFingerprint": pinned["fingerprint"], "readOnlyStates": captures,
        "operateControl": {"grants": writer_grants, "submitEnabled": True, "samePayload": True,
                           "accepted": True, "runsAfter": 2, "exactlyOneNewUserMessage": True},
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
