from hashlib import file_digest, sha256
import json
from pathlib import Path
from runpy import run_path
from urllib.parse import unquote
from uuid import uuid4

from browser_capture import PROFILE, REPLAY_CODE, REPLAY_TABLE, REPLAY_TITLE, SETTLE, snapshot
from browser_preview import provider_path
from display import DOCKED, MOBILE, ORIGIN, SIDEBAR, click, evaluate, language, resize, theme, zoom


WIDTH, HEIGHT = 960, 720
APPEARANCE = "/settings/appearance"
GENERAL = "/settings/general"
PANEL = "button[data-right-panel-toggle]"
GERMAN_LANGUAGE = '[data-slot="select-trigger"][aria-label="Sprache"]'
SETTINGS_STATE = """((languageSelector) => {
  const visible = element => {
    const rect = element?.getBoundingClientRect();
    return !!rect && rect.width > 0 && rect.height > 0 && rect.top >= 0 && rect.bottom <= innerHeight;
  };
  const pressed = Array.from(document.querySelectorAll('button[aria-pressed="true"]'))
    .find(button => ["Use light mode", "Use dark mode"].includes(button.ariaLabel));
  const language = document.querySelector(languageSelector);
  return {themeControl: visible(pressed) ? pressed.ariaLabel : null,
          languageControl: visible(language) ? language.ariaLabel : null,
          selectedLanguage: visible(language) ? language.innerText.trim() : null};
})(""" + json.dumps(GERMAN_LANGUAGE) + ")"
WORKSPACE_STATE = """((mobile, docked) => {
  const main = document.querySelector("main");
  const sidebar = document.querySelector(mobile) ?? document.querySelector(docked);
  const code = main?.querySelector(".chat-markdown-shiki pre code");
  const panel = document.querySelector("button[data-right-panel-toggle]");
  return {
    compact: matchMedia("(max-width: 767px)").matches,
    sidebar: sidebar ? (sidebar.dataset.mobile === "true" ? "mobile sheet" : "docked") : "collapsed",
    savedThreadInSidebar: sidebar?.innerText.includes("Compatibility replay") ?? false,
    title: main?.querySelector("h2")?.textContent ?? null,
    code: code?.innerText.trim() ?? null,
    table: [...(main?.querySelector("table")?.rows ?? [])].map(row => [...row.cells].map(cell => cell.innerText.trim())),
    reply: main?.innerText.includes("This turn is a replay.") ?? false,
    attachment: !!main?.querySelector('button[aria-label="Attach files"]'),
    panelOpen: panel?.getAttribute("aria-pressed") === "true",
    panelChooser: document.body.innerText.includes("Open a surface"),
  };
})"""


def observe(call, tab, expression):
    return evaluate(call, tab, f"""(() => {{
      const profile = {PROFILE};
      const code = document.querySelector("main .chat-markdown-shiki pre code");
      if (code) profile.fonts.push(getComputedStyle(code).fontFamily);
      return {{path: location.pathname, document: performance.timeOrigin, profile, observed: {expression}}};
    }})()""")


def capture(root, call, tab, name, path, action, expression, *, width=WIDTH, height=HEIGHT,
            color="light", locale="en", factor=1):
    call("preview_act", **tab, action="hover", x=1, y=45)
    evaluate(call, tab, SETTLE)
    before = observe(call, tab, expression)
    assert before["path"] == path
    profile = before["profile"]
    assert (profile["theme"], profile["locale"], profile["motion"]) == (color, locale, "standard")
    renderer = {"width": round(width / factor), "height": round(height / factor),
                "scale": 2 * factor, "zoom": 1}
    assert profile["viewport"] == renderer, (name, profile)
    result = snapshot(root, call, tab, name, {
        "action": action, "observed": before["observed"],
        "rendererViewport": renderer,
        "profile": {**profile, "viewport": {"width": width, "height": height, "scale": 2, "zoom": factor}},
    }, dimensions=(width * 2, height * 2))
    assert observe(call, tab, expression) == before, name
    return result


def workspace(root, call, tab, path):
    expression = f"({WORKSPACE_STATE})(...{json.dumps([MOBILE, DOCKED])})"
    captures = {}
    call("preview_navigate", **tab, url=ORIGIN + path)
    call("preview_wait_for", **tab, selector="main .chat-markdown-shiki pre code .line:first-child")
    document = observe(call, tab, expression)["document"]
    for name, width, height, selector in (("compact", 640, 600, MOBILE), ("wide", 1280, 780, DOCKED)):
        resize(call, tab, width, height)
        if not evaluate(call, tab, f"!!document.querySelector({json.dumps(selector)})"):
            click(call, tab, SIDEBAR)
        call("preview_wait_for", **tab, selector=selector)
        captures[name] = capture(root, call, tab, name, path, {"resize": name, "sidebarOpened": True},
                                 expression, width=width, height=height)
        if name == "compact":
            call("preview_act", **tab, action="press", key="Escape")
    click(call, tab, SIDEBAR)
    captures["sidebar-collapsed"] = capture(root, call, tab, "sidebar-collapsed", path,
                                           {"toggle": "main sidebar"}, expression, width=1280, height=780)
    click(call, tab, PANEL + '[aria-pressed="false"]')
    call("preview_wait_for", **tab, selector=PANEL + '[aria-pressed="true"]')
    call("preview_wait_for", **tab, text="Open a surface")
    captures["panel-open"] = capture(root, call, tab, "panel-open", path,
                                    {"toggle": "right panel"}, expression, width=1280, height=780)
    click(call, tab, PANEL + '[aria-pressed="true"]')
    call("preview_wait_for", **tab, selector=PANEL + '[aria-pressed="false"]')
    closed = observe(call, tab, expression)
    assert closed["path"] == path and closed["document"] == document and not closed["observed"]["panelOpen"]
    captures["panel-open"]["action"].update(closedOnRepeat=True, sameDocument=True)
    for name, variant in captures.items():
        sidebar = {"wide": "docked", "compact": "mobile sheet"}.get(name, "collapsed")
        assert variant["observed"] == {
            "compact": name == "compact", "sidebar": sidebar, "savedThreadInSidebar": sidebar != "collapsed",
            "title": REPLAY_TITLE, "code": REPLAY_CODE, "table": REPLAY_TABLE, "reply": True,
            "attachment": True, "panelOpen": name == "panel-open", "panelChooser": name == "panel-open",
        }, (name, variant["observed"])
    return captures


def capture_appearance_settings(root, source, call, prepare):
    state_api = run_path("/fixture/runtime/upgrade_state.py")
    database = root / "state/userdata/statev2.sqlite"
    thread = Path("/thread-id").read_text().strip()
    original = state_api["recorded_state"](database, thread)
    tab, path, identity = prepare(call, source)
    workspace_captures = workspace(root, call, tab, path)
    resize(call, tab, WIDTH, HEIGHT)
    captures = {}
    for color in ("light", "dark"):
        action = theme(call, tab, color)
        captures[color] = capture(root, call, tab, color, APPEARANCE, action, SETTINGS_STATE, color=color)
    document = observe(call, tab, SETTINGS_STATE)["document"]
    call("preview_navigate", **tab, url=ORIGIN + APPEARANCE)
    call("preview_wait_for", **tab, selector='button[aria-label="Use dark mode"][aria-pressed="true"]')
    assert observe(call, tab, SETTINGS_STATE)["document"] != document
    captures["persisted"] = capture(root, call, tab, "persisted", APPEARANCE,
                                    {"reload": True, "retainedTheme": "dark"}, SETTINGS_STATE, color="dark")

    theme(call, tab, "light")
    action = language(call, tab, "Language", "Deutsch", "de")
    document = observe(call, tab, SETTINGS_STATE)["document"]
    call("preview_navigate", **tab, url=ORIGIN + GENERAL)
    call("preview_wait_for", **tab, selector=f'html[lang="de"] {GERMAN_LANGUAGE}')
    assert observe(call, tab, SETTINGS_STATE)["document"] != document
    evaluate(call, tab, f"document.querySelector({json.dumps(GERMAN_LANGUAGE)}).scrollIntoView({{block: 'center'}})")
    captures["translated"] = capture(root, call, tab, "translated", GENERAL,
                                     {**action, "retainedOnReload": True}, SETTINGS_STATE, locale="de")
    language(call, tab, "Sprache", "English", "en")
    theme(call, tab, "light")
    controller = unquote(provider_path(root).rsplit("/", 1)[1])
    action = zoom(call, tab, controller, 1.25, WIDTH, HEIGHT)
    captures["zoomed"] = capture(root, call, tab, "zoomed", APPEARANCE, action, SETTINGS_STATE, factor=1.25)
    for name, variant in captures.items():
        translated = name == "translated"
        expected_theme = None if translated else f'Use {"dark" if name in ("dark", "persisted") else "light"} mode'
        assert variant["observed"] == {
            "themeControl": expected_theme,
            "languageControl": "Sprache" if translated else None,
            "selectedLanguage": "Deutsch" if translated else None,
        }, (name, variant["observed"])

    assert state_api["recorded_state"](database, thread) == original
    with Path("/seed.sqlite").open("rb") as seed:
        seed_digest = file_digest(seed, "sha256").hexdigest()
    runtime = json.loads((root / "state/userdata/server-runtime.json").read_text())
    receipt = {
        "schemaVersion": 1, "captureRunId": str(uuid4()), "sourceSha": source["sourceSha"],
        "packageSha256": source["archiveSha256"], "arch": "arm64", "osVersion": identity["distribution"],
        "browser": identity["browser"], "pairing": identity["pairing"], "seedSha256": seed_digest,
        "stateFingerprint": state_api["state_fingerprint"](original),
        "runtimeOwnerSha256": sha256(runtime["ownerId"].encode()).hexdigest(),
        "appearanceStates": captures, "workspaceStates": workspace_captures,
    }
    (root / "state.json").write_text(json.dumps(receipt, indent=2) + "\n")
