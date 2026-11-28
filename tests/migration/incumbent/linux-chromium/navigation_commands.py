from hashlib import file_digest, sha256
import json
from pathlib import Path
from runpy import run_path
import sqlite3
from urllib.parse import quote
from uuid import uuid4

from browser_capture import PROFILE, REPLAY_CODE, REPLAY_TABLE, SETTLE, snapshot
from display import DOCKED, SIDEBAR, click, evaluate, resize
from entrypoints import COMPOSER, ORIGIN, PALETTE, SOURCE, TITLE


WIDTH, HEIGHT = 960, 720
MISSING = "p01-missing-navigation-thread"
NEW_COMMAND = "New thread in Compatibility demo"
RIGHT_PANEL = 'button[aria-label="Toggle right panel"]'
DRAFT = 'main [contenteditable="true"][aria-label="Message New thread"]:focus'
OBSERVE = """(() => {
  const main = document.querySelector("main");
  const input = document.querySelector('input[placeholder="Search commands, projects, and threads..."]');
  const code = main?.querySelector(".chat-markdown-shiki pre code");
  const draft = main?.querySelector('[contenteditable="true"][aria-label="Message New thread"]');
  const profile = """ + PROFILE + """;
  if (code) profile.fonts.push(getComputedStyle(code).fontFamily);
  return {
    path: location.pathname, timeOrigin: performance.timeOrigin, profile,
    observed: {
      title: main?.querySelector("h2")?.textContent ?? null,
      code: code?.innerText.trim() ?? null,
      table: [...(main?.querySelector("table")?.rows ?? [])].map(row => [...row.cells].map(cell => cell.innerText.trim())),
      reply: main?.innerText.includes("This turn is a replay.") ?? false,
      unavailable: document.body.innerText.includes("Thread unavailable"),
      paletteOpen: !!input,
      paletteQuery: input?.value ?? null,
      draftEmpty: !!draft && draft.innerText.trim() === "",
      panelOpen: document.querySelector('button[aria-label="Toggle right panel"]')?.getAttribute("aria-pressed") === "true",
    },
  };
})()"""


def press(call, tab, key, *modifiers):
    call("preview_act", **tab, action="press", key=key, modifiers=list(modifiers))


def current(call, tab):
    return evaluate(call, tab, OBSERVE)


def navigate(call, tab, path, selector):
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, selector=selector)
    return current(call, tab)["timeOrigin"]


def record(root, call, tab, name, path, action):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    value = current(call, tab)
    assert value.pop("path") == path, name
    document = value.pop("timeOrigin")
    value["action"] = action
    captured = snapshot(root, call, tab, name, value, dimensions=(WIDTH * 2, HEIGHT * 2))
    after = current(call, tab)
    assert after["path"] == path and after["timeOrigin"] == document and after["observed"] == value["observed"]
    return captured


def saved_destination(call, tab, route, *, focused=True):
    selector = COMPOSER + (":focus" if focused else "")
    call("preview_wait_for", **tab, selector=selector)
    call("preview_wait_for", **tab, selector="main .chat-markdown-shiki pre code .line:first-child")
    state = current(call, tab)
    result = state["observed"]
    assert state["path"] == route and result["title"] == TITLE and result["reply"]
    assert result["code"] == REPLAY_CODE and result["table"] == REPLAY_TABLE
    return state


def highlighted_option(call, tab, query, group):
    result = evaluate(call, tab, """(() => {
      const input = document.querySelector('input[placeholder="Search commands, projects, and threads..."]');
      const selected = document.getElementById(input.getAttribute("aria-activedescendant") ?? "");
      const palette = selected?.closest("[data-command-palette]");
      const top = selected?.getBoundingClientRect().top;
      const section = [...(palette?.querySelectorAll('[data-slot="command-group-label"]') ?? [])]
        .filter(heading => heading.getBoundingClientRect().top < top)
        .sort((left, right) => right.getBoundingClientRect().top - left.getBoundingClientRect().top)[0];
      return {
        inputFocused: document.activeElement === input,
        query: input.value,
        highlighted: selected?.matches('[role="option"]') ? selected.querySelector("span.truncate")?.textContent.trim() : null,
        highlightedGroup: section?.textContent.trim() ?? null,
      };
    })()""")
    assert result == {
        "inputFocused": True, "query": query, "highlighted": query, "highlightedGroup": group,
    }, result
    return result


def palette(call, tab, query, group):
    press(call, tab, "k", "Control")
    call("preview_wait_for", **tab, selector=PALETTE + ":focus")
    call("preview_act", **tab, action="type", selector=PALETTE, text=query)
    selector = '[role="option"]:has-text(' + json.dumps(query) + ')'
    call("preview_wait_for", **tab, selector=selector)
    return {"keys": "Ctrl+K", **highlighted_option(call, tab, query, group)}


def draft(call, tab, previous_document):
    call("preview_wait_for", **tab, selector=f"body:not(:has({PALETTE})) {DRAFT}")
    state = current(call, tab)
    assert state["timeOrigin"] == previous_document
    assert state["path"].startswith("/draft/") and state["observed"]["title"] == "New thread", state["observed"]
    assert not state["observed"]["paletteOpen"] and state["observed"]["draftEmpty"], state["observed"]
    return state["path"]


def capture_navigation_commands(root, source, call, prepare):
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    thread = Path("/thread-id").read_text().strip()
    source_thread = Path("/source-thread-id").read_text().strip()
    before = [state_api["recorded_state"](database, identifier) for identifier in (thread, source_thread)]
    with sqlite3.connect("file:/seed.sqlite?immutable=1", uri=True) as seed:
        matching = seed.execute(
            "SELECT thread_id FROM orchestration_v2_projection_threads WHERE title = ? AND deleted_at IS NULL",
            (TITLE,),
        ).fetchall()
    assert matching == [(thread,)]
    tab, route, identity = prepare(call, source)
    resize(call, tab, WIDTH, HEIGHT)
    environment = route.rsplit("/", 1)[0]
    source_route = environment + "/" + quote(source_thread, safe="")
    missing_route = environment + "/" + MISSING
    captures = {}

    for name, target, alias in (("known-thread", route, False), ("linked-thread", "/threads" + route, True)):
        navigate(call, tab, target, COMPOSER)
        if evaluate(call, tab, f"!!document.querySelector({json.dumps(DOCKED)})"):
            click(call, tab, SIDEBAR)
        saved_destination(call, tab, route, focused=False)
        captures[name] = record(root, call, tab, name, route, {
            "entry": "copied-thread-link" if alias else "canonical-thread-url",
            "sameEnvironment": True, "openedSavedThread": True,
        })
    missing_document = navigate(call, tab, missing_route, DRAFT)
    fallback = draft(call, tab, missing_document)
    captures["unknown-thread"] = record(root, call, tab, "unknown-thread", fallback, {
        "entry": "unknown-thread-url", "redirectedToEmptyDraft": True,
    })
    navigate(call, tab, route, COMPOSER)
    saved_destination(call, tab, route, focused=False)
    captures["unknown-thread"]["action"]["recoveredSavedThread"] = True
    captures["unknown-thread"]["action"]["sameEnvironment"] = True

    source_composer = f'main [contenteditable="true"][aria-label="Message {SOURCE}"]'
    document = navigate(call, tab, source_route, source_composer)
    search = palette(call, tab, TITLE, "Threads")
    captures["searched"] = record(root, call, tab, "searched", source_route, search)
    call("preview_act", **tab, action="click", selector=PALETTE)
    selected = highlighted_option(call, tab, TITLE, "Threads")
    press(call, tab, "Enter")
    assert saved_destination(call, tab, route)["timeOrigin"] == document
    captures["selected"] = record(root, call, tab, "selected", route, {
        "keys": "Ctrl+K", **selected, "selection": "Enter", "composerFocused": True, "sameDocument": True,
    })

    creation = palette(call, tab, NEW_COMMAND, "Actions")
    press(call, tab, "Enter")
    new_route = draft(call, tab, document)
    captures["created"] = record(root, call, tab, "created", new_route, {
        **creation, "selection": "Enter", "composerFocused": True, "sameDocument": True,
    })

    document = navigate(call, tab, route, COMPOSER)
    press(call, tab, "n", "Control", "Shift")
    shortcut_route = draft(call, tab, document)
    captures["new-thread"] = record(root, call, tab, "new-thread", shortcut_route, {
        "keys": "Ctrl+Shift+N", "composerFocused": True, "sameDocument": True,
    })

    document = navigate(call, tab, source_route, source_composer)
    press(call, tab, "]", "Control", "Shift")
    assert saved_destination(call, tab, route)["timeOrigin"] == document
    captures["switch-thread"] = record(root, call, tab, "switch-thread", route, {
        "keys": "Ctrl+Shift+]", "from": SOURCE, "composerFocused": True, "sameDocument": True,
    })

    press(call, tab, "b", "Control", "Alt")
    call("preview_wait_for", **tab, selector=RIGHT_PANEL + '[aria-pressed="true"]')
    opened = current(call, tab)
    assert opened["path"] == route and opened["timeOrigin"] == document and opened["observed"]["panelOpen"]
    captures["panel-toggle"] = record(root, call, tab, "panel-toggle", route, {
        "keys": "Ctrl+Alt+B", "sameThread": True, "sameDocument": True,
    })
    press(call, tab, "b", "Control", "Alt")
    call("preview_wait_for", **tab, selector=RIGHT_PANEL + '[aria-pressed="false"]')
    closed = saved_destination(call, tab, route, focused=False)
    assert closed["timeOrigin"] == document and not closed["observed"]["panelOpen"]
    captures["panel-toggle"]["action"]["closedOnRepeat"] = True

    after = [state_api["recorded_state"](database, identifier) for identifier in (thread, source_thread)]
    assert before == after
    with Path("/seed.sqlite").open("rb") as seed:
        seed_digest = file_digest(seed, "sha256").hexdigest()
    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"], "seedSha256": seed_digest,
        "savedThread": state_api["state_fingerprint"](before[0]),
        "sourceThread": state_api["state_fingerprint"](before[1]),
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(),
        "navigationStates": captures,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
