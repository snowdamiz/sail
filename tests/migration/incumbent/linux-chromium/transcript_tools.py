from contextlib import closing
from hashlib import file_digest, sha256
import json
from pathlib import Path
from runpy import run_path
import sqlite3
import time
from urllib.parse import quote
from uuid import uuid4

from approval import PIN_SHINE, RESUME_SHINE
from browser_capture import PROFILE, SETTLE, snapshot
from display import DOCKED, ORIGIN, SIDEBAR, click, evaluate, resize
from stop_relink import PARTIAL, STOP


WIDTH, HEIGHT = 960, 720
CITATION_FILE = "reports/100% #1? draft.md"
CITATION_BODY = "Quarterly draft body"
CITATION_PROMPT = f'See :codex-file-citation{{path="{CITATION_FILE}" line_range_start="2"}}'
QUESTION = "Should this fixture prefer strict schemas or UI flexibility?"
CHOICE = "UI flexibility"
QUESTION_REPLY = "plan questions fixture complete"
QUESTION_TOGGLE = "[data-pending-user-input-toggle]"
COMMAND_REPLY = "The command printed one JSON line."
COMMAND_RESULT = r'{"stdout":"line 1\n行 2 🚀","stderr":"é warning","interrupted":false,"requestId":"keep-me"}'
NOTES = "notes.txt"
ORIGINAL_NOTES = "Original fixture line\n"
EDITED_NOTES = "Edited fixture line\n"
REWIND_PROMPT = "Review the edited line."
EDITOR = 'main [contenteditable="true"]'
FILE_STATE = """(() => {
  const roots = [...document.querySelectorAll("*")].flatMap(host => host.shadowRoot ? [host.shadowRoot] : []);
  const content = roots.map(root => root.querySelector("[data-content]")).find(Boolean);
  const row = roots.map(root => root.querySelector('[data-item-path="reports/100% #1? draft.md"]')).find(Boolean);
  return {text: content?.textContent.trim() ?? null, selected: row?.getAttribute("aria-selected") === "true",
          crumbs: [...document.querySelectorAll("[data-file-crumb]")].map(crumb => crumb.textContent.trim())};
})()"""
DIFF_STATE = """(() => {
  const diff = [...document.querySelectorAll("*")].map(host => host.shadowRoot?.querySelector("[data-diff]")).find(Boolean);
  return {oldLine: diff?.textContent.includes("Original fixture line") ?? false,
          newLine: diff?.textContent.includes("Edited fixture line") ?? false,
          expanded: document.querySelector('button[aria-label="Collapse notes.txt"]')?.getAttribute("aria-expanded") === "true",
          maximized: !!document.querySelector('[data-chat-column-maximized-away="true"]'),
          opacity: diff ? getComputedStyle(diff).opacity : null};
})()"""


def button(label):
    return "button:has-text(" + json.dumps(label) + ")"


def wait(get, predicate, label):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        value = get()
        if predicate(value):
            return value
        time.sleep(0.08)
    raise AssertionError(f"Timed out waiting for {label}: {value}")


def observe(call, tab, expression):
    return evaluate(call, tab, f"""(() => {{
      const profile = {PROFILE};
      const mono = document.querySelector("main .font-mono, main code");
      if (mono) profile.fonts.push(getComputedStyle(mono).fontFamily);
      return {{path: location.pathname, document: performance.timeOrigin, profile, observed: {expression}}};
    }})()""")


def capture(root, call, tab, state, path, expression, action, clock=None):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    if clock:
        call("preview_wait_for", **tab, text=clock, timeoutMs=25000)
    before = observe(call, tab, expression)
    assert before["path"] == path
    assert before["profile"]["viewport"] == {"width": WIDTH, "height": HEIGHT, "scale": 2, "zoom": 1}
    result = snapshot(root, call, tab, state, {
        "profile": before["profile"], "observed": before["observed"], "action": action,
    }, dimensions=(WIDTH * 2, HEIGHT * 2))
    assert observe(call, tab, expression) == before, state
    if clock:
        assert evaluate(call, tab, f"document.body.innerText.includes({json.dumps(clock)})")
    return result


def read_request(database, thread):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        rows = db.execute("""
          SELECT runtime_request_id, status, payload_json
          FROM orchestration_v2_projection_runtime_requests WHERE thread_id = ?
        """, (thread,)).fetchall()
    (request_id, status, payload), = rows
    return request_id, status, json.loads(payload)


def read_answer(database, thread, request_id):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        row = db.execute("""
          SELECT json_extract(payload_json, '$.questionAnswer')
          FROM orchestration_v2_projection_turn_items
          WHERE thread_id = ? AND type = 'user_input_request' AND status = 'completed'
            AND json_extract(payload_json, '$.questionAnswer.requestId') = ?
        """, (thread, request_id)).fetchone()
    return json.loads(row[0])["answers"] if row else None


def capture_transcript_tools(root, source, call, prepare, command):
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    seed_thread = Path("/thread-id").read_text().strip()
    original = state_api["recorded_state"](database, seed_thread)
    tab, path, identity = prepare(call, source)
    environment = path.rsplit("/", 1)[0]
    resize(call, tab, WIDTH, HEIGHT)
    captures = {}

    def cli(*args):
        return json.loads(command([root / "runtime/t3", *args, "--json", "--base-dir", root / "state"]))

    def start(title, prompt, *, model="showcase", provider="devReplay", options=()):
        return cli("thread", "start", "--title", title, "--provider", provider, "--model", model,
                   *options, root / "project", prompt)

    def open_thread(run, title):
        destination = environment + "/" + quote(run["threadId"], safe="")
        call("preview_navigate", **tab, url=ORIGIN + destination)
        call("preview_wait_for", **tab, selector=f'main h2:has-text("{title}")')
        if evaluate(call, tab, f"!!document.querySelector({json.dumps(DOCKED)})"):
            click(call, tab, SIDEBAR)
        return destination

    def stored(run):
        return state_api["recorded_state"](database, run["threadId"])

    def settled(run, count=1):
        def completed(state):
            return len(state["runs"]) == count and all(row[1] == "completed" and row[2]["checkpointId"] for row in state["runs"])
        return wait(lambda: stored(run), completed, "completed run and checkpoint")

    auth = evaluate(call, tab, """(async () => {
      const session = await (await fetch("/api/auth/session", { cache: "no-store" })).json();
      return {authenticated: session.authenticated, method: session.sessionMethod, scopes: [...session.scopes].sort()};
    })()""")
    assert auth["authenticated"] and auth["method"] == "browser-session-cookie"
    assert {"orchestration:read", "orchestration:operate"} <= set(auth["scopes"])

    stream = start("Transcript stream", "Show the stream.", provider="heldReplay")
    path = open_thread(stream, "Transcript stream")
    call("preview_wait_for", **tab, text=PARTIAL)
    call("preview_wait_for", **tab, selector=STOP)
    running = stored(stream)
    ((run_id, status, _),) = running["runs"]
    assert (run_id, status) == (stream["runId"], "running")
    assert [(row[3], row[4]) for row in running["messages"]] == [("user", 0), ("assistant", 1)]
    stream_expression = """({
      partial: document.querySelector("main").innerText.includes("The project has a single math"),
      completed: document.querySelector("main").innerText.includes("This turn is a replay."),
      stop: !!document.querySelector('button[aria-label="Stop generation"]'),
    })"""
    captures["streaming"] = capture(root, call, tab, "streaming", path, stream_expression,
                                    {"serverStatus": "running", "workingLabel": "Working for 12s"},
                                    clock="Working for 12s")
    assert captures["streaming"]["observed"] == {"partial": True, "completed": False, "stop": True}
    (root / "resume-provider").touch()
    call("preview_wait_for", **tab, text="This turn is a replay.")
    assert settled(stream)["runs"][0][0] == run_id
    captures["streaming"]["action"]["completedSameRun"] = True

    tool = start("Transcript output", "Print the JSON.", model="command-output", provider="pacedReplay")
    settled(tool)
    path = open_thread(tool, "Transcript output")
    call("preview_wait_for", **tab, text=COMMAND_REPLY)
    click(call, tab, button("Worked for"))
    click(call, tab, 'main [role="button"][aria-label*="node -e"]')
    output_expression = r"""(() => {
      const text = document.querySelector("main").innerText;
      return {line: text.split("\n").find(line => line.trim().startsWith("{") && line.includes('"requestId":"keep-me"'))?.trim() ?? null,
              reply: text.includes("The command printed one JSON line.")};
    })()"""
    wait(lambda: evaluate(call, tab, output_expression), lambda output: output["line"], "literal command output")
    captures["tool-output"] = capture(root, call, tab, "tool-output", path, output_expression,
                                      {"expanded": ["work", "command"], "workingLabel": "Worked for 12s"},
                                      clock="Worked for 12s")
    assert captures["tool-output"]["observed"]["line"] == COMMAND_RESULT
    assert captures["tool-output"]["observed"]["reply"]

    question = start("Transcript question", "Ask a fixture question.", model="question")
    path = open_thread(question, "Transcript question")
    call("preview_wait_for", **tab, selector=QUESTION_TOGGLE)
    if evaluate(call, tab, f"document.querySelector({json.dumps(QUESTION_TOGGLE)}).dataset.pendingUserInputToggle") == "collapsed":
        click(call, tab, QUESTION_TOGGLE)
    call("preview_wait_for", **tab, text=QUESTION)
    request_id, status, prompt = read_request(database, question["threadId"])
    assert status == "pending"
    question_expression = """({
      question: document.body.innerText.includes("Should this fixture prefer strict schemas or UI flexibility?"),
      choices: ["Strict schemas (Recommended)", "UI flexibility"].filter(label =>
        [...document.querySelectorAll("button[aria-pressed]")].some(button =>
          !button.disabled && button.textContent.includes(label))),
    })"""
    assert evaluate(call, tab, PIN_SHINE) > 0
    try:
        captures["question"] = capture(root, call, tab, "question", path, question_expression,
                                       {"status": "pending", "selected": CHOICE, "workingLabel": "Working for 12s"},
                                       clock="Working for 12s")
    finally:
        evaluate(call, tab, RESUME_SHINE)
    assert captures["question"]["observed"] == {"question": True, "choices": ["Strict schemas (Recommended)", CHOICE]}
    click(call, tab, button(CHOICE))
    call("preview_wait_for", **tab, text=QUESTION_REPLY)
    request_after, status_after, resolved = wait(lambda: read_request(database, question["threadId"]),
                                                 lambda request: request[1] == "resolved", "resolved question")
    assert request_after == request_id and status_after == "resolved"
    answer = read_answer(database, question["threadId"], request_id)
    (root / "question.private.json").write_text(json.dumps({"before": prompt, "after": resolved, "answers": answer}) + "\n")
    assert answer == {"schema_vs_ui_flexibility": CHOICE}, answer
    assert settled(question)["runs"][0][0] == question["runId"]
    captures["question"]["action"].update(resolvedSameRequest=True, answer=answer, reply=QUESTION_REPLY)

    cited = start("Transcript citation", CITATION_PROMPT, model="command-output", provider="pacedReplay")
    cited_state = settled(cited)
    assert [message[-1]["text"] for message in cited_state["messages"] if message[3] == "user"] == [CITATION_PROMPT]
    path = open_thread(cited, "Transcript citation")
    citation_row = 'main [data-message-role="user"]'
    call("preview_wait_for", **tab, selector=citation_row)
    folded = citation_row + ' button[aria-expanded="false"]'
    if evaluate(call, tab, f"!!document.querySelector({json.dumps(folded)})"):
        click(call, tab, folded)
    click(call, tab, citation_row + ' a:has-text("100% #1? draft.md")')
    wait(lambda: evaluate(call, tab, FILE_STATE), lambda file: file["selected"] and CITATION_BODY in (file["text"] or ""),
         "selected cited file")
    captures["citation"] = capture(root, call, tab, "citation", path, FILE_STATE,
                                   {"path": CITATION_FILE, "line": 2})
    file = captures["citation"]["observed"]
    assert file["selected"] and "." not in file["crumbs"] and CITATION_BODY in file["text"]

    rewind = start("Transcript checkpoint", "Start the worktree fixture.", model="command-output", provider="pacedReplay",
                   options=("--worktree", "main", "--branch", "fixture-checkpoint"))
    first = settled(rewind)
    details = cli("thread", "show", rewind["threadId"])
    worktree = Path(details["thread"]["worktreePath"]).resolve()
    assert worktree.is_relative_to(root.resolve()) and worktree != (root / "project").resolve()
    notes = worktree / NOTES
    assert notes.read_text() == ORIGINAL_NOTES
    notes.write_text(EDITED_NOTES)
    cli("thread", "send", rewind["threadId"], REWIND_PROMPT)
    before_rewind = settled(rewind, 2)
    _, tail = [row for row in before_rewind["messages"] if row[3] == "user"]
    assert tail[-1]["text"] == REWIND_PROMPT
    first_run = first["runs"][0]
    rewound_run = tail[1]
    assert first_run[0] == rewind["runId"] and rewound_run != first_run[0]

    path = open_thread(rewind, "Transcript checkpoint")
    click(call, tab, 'button[aria-label="Toggle right panel"]')
    click(call, tab, button("Diff"))
    click(call, tab, 'button[aria-label="Maximize panel"]')
    expanded = 'button[aria-label="Collapse notes.txt"]'
    if not evaluate(call, tab, f"!!document.querySelector({json.dumps(expanded)})"):
        click(call, tab, 'button[aria-label="Expand notes.txt"]')
    expected_diff = {"oldLine": True, "newLine": True, "expanded": True, "maximized": True, "opacity": "1"}
    wait(lambda: evaluate(call, tab, DIFF_STATE), lambda diff: diff == expected_diff, "fully visible notes patch")
    captures["diff"] = capture(root, call, tab, "diff", path, DIFF_STATE,
                               {"opened": "Diff", "file": NOTES, "panel": "maximized"})
    assert captures["diff"]["observed"] == expected_diff

    click(call, tab, 'button[aria-label="Restore panel size"]')
    click(call, tab, 'button[aria-label="Toggle right panel"]')
    row = f'[data-message-id={json.dumps(tail[0])}]'
    folded = row + ' button[aria-expanded="false"]'
    if evaluate(call, tab, f"!!document.querySelector({json.dumps(folded)})"):
        click(call, tab, folded)
    call("preview_act", **tab, action="hover", selector=row + " [data-user-message-bubble]")
    click(call, tab, row + ' button[aria-label="Edit from here"]')
    click(call, tab, button("Revert files too"))
    prior_ids = [message[0] for message in first["messages"]]
    rewound_ids = [message[0] for message in before_rewind["messages"] if message[1] == rewound_run]
    assert len(prior_ids) == len(rewound_ids) == 2
    rewind_expression = f"""(() => {{
      const messages = [...document.querySelectorAll('main [data-message-role]')].map(row => row.dataset.messageId);
      return {{composer: document.querySelector({json.dumps(EDITOR)})?.innerText.trim() ?? null,
               priorMessagesVisible: {json.dumps(prior_ids)}.every(id => messages.includes(id)),
               rewoundMessagesVisible: {json.dumps(rewound_ids)}.some(id => messages.includes(id))}};
    }})()"""
    restored_view = {"composer": REWIND_PROMPT, "priorMessagesVisible": True, "rewoundMessagesVisible": False}
    wait(lambda: evaluate(call, tab, rewind_expression), lambda view: view == restored_view, "rewound conversation")
    restored = wait(lambda: stored(rewind),
                    lambda state: any(row[:2] == (rewound_run, "rolled_back") for row in state["runs"]),
                    "rewound run status")
    assert notes.read_text() == ORIGINAL_NOTES
    assert [message for message in restored["messages"] if message[1] == first_run[0]] == first["messages"]
    assert [row for row in restored["runs"] if row[0] == first_run[0]] == [first_run]
    captures["checkpoint-restored"] = capture(root, call, tab, "checkpoint-restored", path, rewind_expression,
                                              {"confirmed": "Revert files too", "fileRestored": True,
                                               "firstRunPreserved": True, "rewoundRunStatus": "rolled_back"})
    assert captures["checkpoint-restored"]["observed"] == restored_view
    assert (root / "project" / NOTES).read_text() == ORIGINAL_NOTES
    assert stored({"threadId": seed_thread}) == original
    with Path("/seed.sqlite").open("rb") as seed:
        seed_sha = file_digest(seed, "sha256").hexdigest()
    with (root / "home/.local/share/fonts/NotoSansCJKjp-Regular.otf").open("rb") as font:
        font_sha = file_digest(font, "sha256").hexdigest()
    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "arch": "arm64", "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "osVersion": identity["distribution"], "browser": identity["browser"],
        "pairing": identity["pairing"], "auth": auth, "seedSha256": seed_sha, "fontSha256": font_sha,
        "stateFingerprint": state_api["state_fingerprint"](original),
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(), "transcriptStates": captures,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
