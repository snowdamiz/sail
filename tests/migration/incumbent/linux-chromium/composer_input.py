from hashlib import file_digest, sha256
import json
from pathlib import Path
from runpy import run_path
from subprocess import CalledProcessError
import time
from urllib.parse import quote
from uuid import uuid4

from browser_capture import PROFILE, SETTLE, snapshot
from display import DOCKED, ORIGIN, SIDEBAR, click, evaluate, resize
from navigation_commands import press
from stop_relink import PARTIAL, STOP


WIDTH, HEIGHT = 960, 720
TITLE = "Compatibility replay"
QUEUE_TITLE = "Composer queue fixture"
EDITOR = 'main [contenteditable="true"][aria-label="Message {title}"]'
FILE_PATH = "src/fixture-reference.ts"
FILE_NAME = "fixture-reference.ts"
CHIP = '[data-composer-mention-chip][aria-label="Preview ' + FILE_PATH + '"]'
OPTION = '[role="option"][data-composer-item-id="path:file:' + FILE_PATH + '"]'
SLASH = '[role="option"][data-composer-item-id="slash:model"]'
HIGHLIGHTED_CODE = "main .chat-markdown-shiki pre code .line:first-child"
ATTACHMENT = "composer-attachment.txt"
FILE_CHIP = f'[aria-label^="File attachment, {ATTACHMENT},"]'
REMOVE_FILE = f'button[aria-label="Remove {ATTACHMENT}"]'
QUEUE = 'li[aria-label="Queued message 1 of 1, not sent"]'
EDIT = 'button[aria-label="Edit queued message"]'
SAVE = 'button[aria-label="Update queued message"]'
DRAFT = "Write this draft before reload."
PASTED = "Pasted from the fixture clipboard."
FIRST = "Show me the fixture."
FOLLOW_UP = "Review "
EDITED = "Review the revised fixture."
OBSERVE = """((editorSelector, attachmentSelector, queueSelector) => {
  const editor = document.querySelector(editorSelector);
  const queue = document.querySelector(queueSelector);
  const file = document.querySelector(attachmentSelector);
  const main = document.querySelector("main");
  const profile = """ + PROFILE + """;
  const code = main?.querySelector(".chat-markdown-shiki pre code");
  if (code) profile.fonts.push(getComputedStyle(code).fontFamily);
  return {
    profile, path: location.pathname, document: performance.timeOrigin,
    observed: {
      editor: editor?.innerText.trim() ?? null,
      mentions: [...(editor?.querySelectorAll("[data-composer-mention-chip]") ?? [])].map(chip => ({
        label: chip.ariaLabel, name: chip.innerText.trim(),
      })),
      slashOption: document.querySelector('[data-composer-item-id="slash:model"]')?.getAttribute("role") === "option",
      attachment: file?.ariaLabel ?? null,
      queue: queue?.ariaLabel ?? null,
      queueMention: queue?.innerText.includes("fixture-reference.ts") ?? false,
      queueShowsPath: queue?.innerText.includes("src/fixture-reference.ts") ?? false,
      queueEditing: queue?.getAttribute("aria-current") === "true",
      queueSaving: queue?.innerText.includes("Saving") ?? false,
      stopVisible: !!main?.querySelector('button[aria-label="Stop generation"]'),
      replayVisible: main?.innerText.includes("This turn is a replay.") ?? false,
    },
  };
})"""


def observe(call, tab, editor):
    return evaluate(call, tab, f"({OBSERVE})(...{json.dumps([editor, FILE_CHIP, QUEUE])})")


def capture(root, call, tab, editor, name, path, action, *, clock=None):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    if clock:
        call("preview_wait_for", **tab, text=clock, timeoutMs=25000)
    before = observe(call, tab, editor)
    assert before["path"] == path and before["observed"]["editor"] is not None
    record = {"action": action, "observed": before["observed"], "profile": before["profile"]}
    assert record["profile"]["viewport"] == {"width": WIDTH, "height": HEIGHT, "scale": 2, "zoom": 1}
    result = snapshot(root, call, tab, name, record, dimensions=(WIDTH * 2, HEIGHT * 2))
    after = observe(call, tab, editor)
    assert after == before, (name, before["observed"], after["observed"])
    if clock:
        assert evaluate(call, tab, f"document.body.innerText.includes({json.dumps(clock)})")
    return result


def text(call, tab, editor, value):
    call("preview_act", **tab, action="type", selector=editor, text=value)


def clear(call, tab, editor):
    click(call, tab, editor)
    press(call, tab, "a", "Control")
    press(call, tab, "Backspace")
    assert observe(call, tab, editor)["observed"]["editor"] == ""


def mention(call, tab, editor):
    text(call, tab, editor, FOLLOW_UP + "@fixture-reference")
    click(call, tab, OPTION)
    call("preview_wait_for", **tab, selector=CHIP)
    assert observe(call, tab, editor)["observed"]["mentions"] == [{"label": "Preview " + FILE_PATH, "name": FILE_NAME}]


def navigate(call, tab, path, editor):
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, selector=editor)
    if evaluate(call, tab, f"!!document.querySelector({json.dumps(DOCKED)})"):
        click(call, tab, SIDEBAR)


def capture_draft_inputs(root, call, tab, editor, path):
    captures = {}
    text(call, tab, editor, DRAFT)
    document = observe(call, tab, editor)["document"]
    navigate(call, tab, path, editor)
    call("preview_wait_for", **tab, selector=HIGHLIGHTED_CODE)
    restored = observe(call, tab, editor)
    assert restored["document"] != document and restored["observed"]["editor"] == DRAFT
    captures["draft-restored"] = capture(root, call, tab, editor, "draft-restored", path, {"reload": True})
    clear(call, tab, editor)

    mention(call, tab, editor)
    captures["mention"] = capture(root, call, tab, editor, "mention", path, {"inserted": FILE_PATH})
    clear(call, tab, editor)

    text(call, tab, editor, "/model")
    call("preview_wait_for", **tab, selector=SLASH)
    captures["slash-command"] = capture(root, call, tab, editor, "slash-command", path, {"typed": "/model"})
    click(call, tab, SLASH)
    call("preview_wait_for", **tab, selector='[data-chat-provider-model-picker][aria-expanded="true"]')
    captures["slash-command"]["action"]["openedModelPicker"] = True
    press(call, tab, "Escape")
    assert observe(call, tab, editor)["observed"]["editor"] == ""

    click(call, tab, editor)
    evaluate(call, tab, f"""(async () => {{
      document.addEventListener("paste", event => {{
        window.composerFixturePaste = {{trusted: event.isTrusted, text: event.clipboardData.getData("text/plain")}};
      }}, {{once: true}});
      await navigator.clipboard.writeText({json.dumps(PASTED)});
    }})()""")
    press(call, tab, "v", "Control")
    assert evaluate(call, tab, "window.composerFixturePaste") == {"trusted": True, "text": PASTED}
    assert observe(call, tab, editor)["observed"]["editor"] == PASTED
    captures["pasted"] = capture(root, call, tab, editor, "pasted", path, {"keys": "Ctrl+V", "trustedPaste": True})
    clear(call, tab, editor)

    attachment = root / ATTACHMENT
    attachment.write_text("A synthetic attachment for Sail.\n")
    click(call, tab, 'button[aria-label="Attach files"]')
    assert call("preview_status", **tab)["fileChooser"]
    call("preview_act", **tab, action="upload", paths=[str(attachment)])
    call("preview_wait_for", **tab, selector=f"{editor} {FILE_CHIP}")
    captures["attachment"] = capture(root, call, tab, editor, "attachment", path, {"picker": "Attach files", "selected": ATTACHMENT})
    clear(call, tab, editor)
    if evaluate(call, tab, f"!!document.querySelector({json.dumps(REMOVE_FILE)})"):
        click(call, tab, REMOVE_FILE)
    call("preview_wait_for", **tab, selector='button[aria-label="Submit message"]:disabled')
    assert evaluate(call, tab, f"!document.querySelector({json.dumps(REMOVE_FILE)})")
    assert not observe(call, tab, editor)["observed"]["attachment"]
    captures["attachment"]["action"]["removed"] = True
    return captures


def capture_ime(root, call, tab, editor, path, command):
    click(call, tab, editor)
    marker = str(uuid4())
    evaluate(call, tab, f"""(() => {{
      const target = document.querySelector({json.dumps(editor)});
      const events = [];
      const inputs = [];
      for (const type of ["compositionstart", "compositionupdate", "compositionend"]) {{
        document.addEventListener(type, event => {{
          if (target.contains(event.target)) events.push({{type, data: event.data, trusted: event.isTrusted}});
        }}, true);
      }}
      document.addEventListener("input", event => {{
        if (target.contains(event.target)) inputs.push({{
          data: event.data, inputType: event.inputType, trusted: event.isTrusted,
        }});
      }}, true);
      document.addEventListener("keydown", event => {{
        if (target.contains(event.target) && event.key === "Enter") events.push({{
          type: "keydown", key: event.key, composing: event.isComposing, trusted: event.isTrusted,
        }});
      }}, true);
      window.composerFixtureIme = {{events, inputs, marker: {json.dumps(marker)}}};
    }})()""")
    try:
        proof = json.loads(command(
            ["node", "/fixture/linux-chromium/compose-ime.mjs"],
            input=json.dumps({"path": path, "marker": marker, "editor": editor}),
        ))
    except CalledProcessError as error:
        (root / "ime-error.private.log").write_text(error.stderr or "")
        raise
    assert observe(call, tab, editor)["observed"]["editor"] == proof["after"]["editor"]
    with Path("/japanese-font.otf").open("rb") as font:
        proof["fontSha256"] = file_digest(font, "sha256").hexdigest()
    result = capture(root, call, tab, editor, "ime-composition", path, proof)
    result["profile"]["fonts"].append(proof["renderedFont"]["family"])
    clear(call, tab, editor)
    return result


def capture_queue(root, call, tab, path, cli, state_api, database):
    run = json.loads(cli("thread", "start", "--provider", "heldReplay", "--model", "showcase",
                         "--title", QUEUE_TITLE, "--json", root / "project", FIRST))
    thread = run["threadId"]
    path = path.rsplit("/", 1)[0] + "/" + quote(thread, safe="")
    editor = EDITOR.format(title=QUEUE_TITLE)
    navigate(call, tab, path, editor)
    call("preview_wait_for", **tab, text=PARTIAL)
    call("preview_wait_for", **tab, selector=STOP)
    raw = state_api["recorded_state"](database, thread)
    assert [(row[0], row[1]) for row in raw["runs"]] == [(run["runId"], "running")]

    mention(call, tab, editor)
    press(call, tab, "Enter", "Control")
    call("preview_wait_for", **tab, selector=f"{QUEUE} {EDIT}:not(:disabled)")
    raw = state_api["recorded_state"](database, thread)
    ((queued_id, _, queued),) = [row for row in raw["runs"] if row[1] == "queued"]
    assert queued_id != run["runId"]
    queued_message = queued["userMessageId"]
    queued_text = next(row[-1]["text"] for row in raw["messages"] if row[0] == queued_message)
    assert queued_text == f"Review [{FILE_NAME}]({FILE_PATH})", queued_text
    captures = {
        "queued": capture(root, call, tab, editor, "queued", path,
                          {"keys": "Ctrl+Enter", "status": "queued", "savedPrompt": queued_text,
                           "workingLabel": "Working for 14s"},
                          clock="Working for 14s"),
    }
    click(call, tab, f"{QUEUE} {EDIT}")
    call("preview_wait_for", **tab, selector=SAVE)
    call("preview_wait_for", **tab, selector=f'{editor}:has-text("{FILE_NAME}")')
    original = observe(call, tab, editor)["observed"]["editor"]
    assert original == queued_text, original
    clear(call, tab, editor)
    text(call, tab, editor, EDITED)
    captures["editing"] = capture(root, call, tab, editor, "editing", path,
                                  {"enteredEdit": True, "originalText": original, "workingLabel": "Working for 19s"},
                                  clock="Working for 19s")
    click(call, tab, SAVE)
    call("preview_wait_for", **tab, selector=f'{QUEUE}:has-text("{EDITED}") {EDIT}:not(:disabled)')
    updated = state_api["recorded_state"](database, thread)
    assert [(row[0], row[1]) for row in updated["runs"] if row[1] == "queued"] == [(queued_id, "queued")]
    assert next(row[-1]["text"] for row in updated["messages"] if row[0] == queued_message) == EDITED
    (root / "resume-provider").touch()
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        settled = state_api["recorded_state"](database, thread)
        if {row[0]: row[1] for row in settled["runs"]} == {run["runId"]: "completed", queued_id: "completed"}:
            break
        time.sleep(0.1)
    else:
        raise AssertionError("Queued run did not complete after resuming the first run")
    assert [row[-1]["text"] for row in settled["messages"] if row[3] == "user"] == [FIRST, EDITED]
    assert next(row for row in settled["messages"] if row[0] == queued_message)[1] == queued_id
    assert sum(row[3] == "assistant" and "This turn is a replay." in row[-1].get("text", "")
               for row in settled["messages"]) == 2
    captures["editing"]["action"].update(savedInQueue=True, sameRunDelivered=True)
    return captures, {"first": "completed", "followUp": "completed", "userMessages": [FIRST, EDITED], "replyCount": 2}


def capture_composer_input(root, source, call, prepare, command):
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    thread = Path("/thread-id").read_text().strip()
    original = state_api["recorded_state"](database, thread)
    tab, path, identity = prepare(call, source)
    resize(call, tab, WIDTH, HEIGHT)
    editor = EDITOR.format(title=TITLE)
    navigate(call, tab, path, editor)
    call("preview_wait_for", **tab, selector=HIGHLIGHTED_CODE)
    captures = capture_draft_inputs(root, call, tab, editor, path)
    captures["ime-composition"] = capture_ime(root, call, tab, editor, path, command)
    assert original == state_api["recorded_state"](database, thread)
    captures["ime-composition"]["action"]["savedThreadUnchanged"] = True

    def cli(*args):
        return command([root / "runtime/t3", *args, "--base-dir", root / "state"])

    queued_captures, delivery = capture_queue(root, call, tab, path, cli, state_api, database)
    captures.update(queued_captures)
    assert original == state_api["recorded_state"](database, thread)
    with Path("/seed.sqlite").open("rb") as seed:
        seed_digest = file_digest(seed, "sha256").hexdigest()
    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"], "seedSha256": seed_digest,
        "stateFingerprint": state_api["state_fingerprint"](original), "delivery": delivery,
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(), "composerStates": captures,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
