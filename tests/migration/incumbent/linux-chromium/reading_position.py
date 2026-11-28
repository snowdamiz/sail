from hashlib import file_digest, sha256
import json
from pathlib import Path
from runpy import run_path
from urllib.parse import quote
from uuid import uuid4

from browser_capture import PROFILE, snapshot
from display import DOCKED, SIDEBAR, click, evaluate, resize


ORIGIN = "http://127.0.0.1:47717"
LONG_TITLE = "Reading position"
EMPTY_TITLE = "Empty reading position"
EMPTY_THREAD = "p01-empty-reading-position"
ANCHOR = 2500
WIDTH, HEIGHT = 1440, 1000
RIGHT_PANEL = 'button[aria-label="Toggle right panel"]'
DETAILS = 'button[aria-label="Toggle thread details panel"]'
SETTLE = """(async () => {
  await document.fonts.ready;
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  await Promise.allSettled(document.getAnimations().filter(animation =>
    animation.playState === "running" && Number.isFinite(animation.effect?.getComputedTiming().endTime)
  ).map(animation => animation.finished));
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
})()"""
ANCHOR_STATE = """(async (offset, place) => {
  const main = document.querySelector("main");
  const scroll = main.querySelector(".messages-timeline-scroll");
  const message = [...scroll.querySelectorAll("[data-user-message-body]")]
    .find(element => element.textContent.length === 8600 && element.dataset.userMessageCollapsed === "false");
  const walker = document.createTreeWalker(message, NodeFilter.SHOW_TEXT);
  let node = walker.nextNode();
  while (node && node.textContent.length < 3000) node = walker.nextNode();
  if (!node) throw new Error("The expanded reading fixture is missing");
  const range = document.createRange();
  range.setStart(node, offset);
  range.collapse(true);
  if (place) scroll.scrollTop += range.getBoundingClientRect().top - scroll.getBoundingClientRect().top - 48;
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const rect = range.getBoundingClientRect();
  const viewport = scroll.getBoundingClientRect();
  const text = new TextEncoder().encode(message.textContent);
  const hash = await crypto.subtle.digest("SHA-256", text);
  return {
    document: {path: location.pathname, timeOrigin: performance.timeOrigin},
    profile: """ + PROFILE + """,
    observed: {
      title: main.querySelector("h2").textContent,
      characterOffset: offset,
      excerpt: node.textContent.slice(offset, offset + 30),
      textSha256: Array.from(new Uint8Array(hash), byte => byte.toString(16).padStart(2, "0")).join(""),
      relativeY: rect.top - viewport.top,
      anchorVisible: rect.top >= viewport.top && rect.bottom <= viewport.bottom,
      timelineWidth: viewport.width,
      scrollTop: scroll.scrollTop,
      focus: document.activeElement?.ariaLabel ?? null,
      panelOpen: main.querySelector('button[aria-label="Toggle right panel"]')?.getAttribute("aria-pressed") === "true",
    },
  };
})"""
EMPTY_STATE = """(() => {
  const main = document.querySelector("main");
  const focus = document.activeElement;
  return {
    document: {path: location.pathname, timeOrigin: performance.timeOrigin},
    profile: """ + PROFILE + """,
    observed: {
      title: main.querySelector("h2").textContent,
      emptyHint: main.innerText.includes("Send a message to start the conversation."),
      messageRows: main.querySelectorAll("[data-message-role]").length,
      focus: focus?.ariaLabel ?? null,
      editable: focus?.isContentEditable ?? false,
      draft: focus?.innerText.trim() ?? null,
      submitDisabled: main.querySelector('button[aria-label="Submit message"]')?.disabled,
    },
  };
})()"""


def fixture_text():
    return " ".join(
        f"Sentence {index}. Opening a side panel should keep the sentence being read visible "
        "while the text wraps to the available width."
        for index in range(1, 71)
    )


def open_thread(call, tab, path, title):
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, selector=f'main h2:has-text("{title}")')
    call("preview_wait_for", **tab, selector=f'main [contenteditable="true"][aria-label="Message {title}"]')
    evaluate(call, tab, SETTLE)
    if evaluate(call, tab, f"!!document.querySelector({json.dumps(DOCKED)})"):
        click(call, tab, SIDEBAR)
    for selector in (DETAILS, RIGHT_PANEL):
        if evaluate(call, tab, f"document.querySelector({json.dumps(selector)}).getAttribute('aria-pressed')") == "true":
            click(call, tab, selector)
    evaluate(call, tab, SETTLE)


def stable_capture(root, call, tab, name, observe, path):
    call("preview_act", **tab, action="hover", x=1, y=44)
    evaluate(call, tab, SETTLE)
    state = observe()
    assert state["document"]["path"] == path
    assert state["profile"]["viewport"] == {"width": WIDTH, "height": HEIGHT, "scale": 2, "zoom": 1}
    assert observe() == state, f"The {name} view did not settle"
    capture = snapshot(root, call, tab, name, state.copy(), dimensions=(WIDTH * 2, HEIGHT * 2))
    assert observe() == state, f"The {name} view changed during screenshot capture"
    return capture


def capture_reading_position(root, source, call, prepare):
    text = fixture_text()
    text_digest = sha256(text.encode()).hexdigest()
    thread = Path("/thread-id").read_text().strip()
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    original = {
        key: state_api["recorded_state"](database, thread_id)
        for key, thread_id in (("long", thread), ("empty", EMPTY_THREAD))
    }
    assert [(row[3], row[-1]["text"]) for row in original["long"]["messages"]] == [
        ("user", "Start"), ("assistant", "first fixture turn complete"),
        ("user", text), ("assistant", "second fixture turn complete"),
    ]
    assert [run[1] for run in original["long"]["runs"]] == ["completed", "completed"]
    assert original["empty"] == {"messages": [], "runs": []}

    tab, long_path, identity = prepare(call, source)
    empty_path = long_path.rsplit("/", 1)[0] + "/" + quote(EMPTY_THREAD, safe="")
    resize(call, tab, WIDTH, HEIGHT)
    open_thread(call, tab, long_path, LONG_TITLE)
    call("preview_wait_for", **tab, text="second fixture turn complete")
    click(call, tab, 'main [data-user-message-footer] button[aria-expanded="false"]')
    evaluate(call, tab, SETTLE)

    def anchor(place=False):
        return evaluate(call, tab, f"({ANCHOR_STATE})({ANCHOR}, {json.dumps(place)})")

    for _ in range(2):
        if abs(anchor(True)["observed"]["relativeY"] - 48) <= 2:
            break
    closed = stable_capture(root, call, tab, "long-settled", anchor, long_path)
    click(call, tab, RIGHT_PANEL)
    opened = stable_capture(root, call, tab, "panel-open", anchor, long_path)
    before, after = closed["observed"], opened["observed"]
    assert closed["document"] == opened["document"]
    for observed in (before, after):
        assert observed["title"] == LONG_TITLE
        assert observed["textSha256"] == text_digest and observed["anchorVisible"]
        assert observed["excerpt"] == text[ANCHOR:ANCHOR + 30]
    assert not before["panelOpen"] and after["panelOpen"]
    assert abs(before["relativeY"] - 48) <= 2 and abs(after["relativeY"] - before["relativeY"]) < 30
    assert before["timelineWidth"] > after["timelineWidth"] > 0
    assert after["focus"] == "Open a surface"

    open_thread(call, tab, empty_path, EMPTY_TITLE)
    call("preview_wait_for", **tab, text="Send a message to start the conversation.")
    click(call, tab, f'main [contenteditable="true"][aria-label="Message {EMPTY_TITLE}"]')
    empty = stable_capture(
        root, call, tab, "empty", lambda: evaluate(call, tab, EMPTY_STATE), empty_path,
    )
    assert empty["observed"] == {
        "title": EMPTY_TITLE, "emptyHint": True, "messageRows": 0, "focus": f"Message {EMPTY_TITLE}",
        "editable": True, "draft": "", "submitDisabled": True,
    }
    assert empty["document"] != closed["document"]

    assert state_api["recorded_state"](database, thread) == original["long"]
    assert state_api["recorded_state"](database, EMPTY_THREAD) == original["empty"]
    for capture in (closed, opened, empty):
        del capture["document"]
    with (database.parent / "server-runtime.json").open("rb") as owner:
        owner_digest = file_digest(owner, "sha256").hexdigest()
    with Path("/seed.sqlite").open("rb") as seed:
        seed_digest = file_digest(seed, "sha256").hexdigest()
    receipt = {
        "schemaVersion": 1, "captureRunId": f"linux-chromium-reading-position-{uuid4()}",
        "sourceSha": source["sourceSha"], "packageSha256": source["archiveSha256"],
        "osVersion": identity["distribution"], "arch": identity["platform"]["arch"],
        "browser": identity["browser"], "pairing": identity["pairing"], "runtimeOwnerSha256": owner_digest,
        "seedSha256": seed_digest,
        "savedThreads": {key: {
            "messages": len(state["messages"]), "runs": len(state["runs"]),
            **{f"{kind}Sha256": digest for kind, digest in state_api["state_fingerprint"](state).items()},
        } for key, state in original.items()},
        "sameDocumentAcrossResize": True, "openedSeparateEmptyThread": True,
        "readingPositionStates": {"long-settled": closed, "panel-open": opened, "empty": empty},
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
