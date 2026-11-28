use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::{Capture, is_hex};

const TITLE: &str = "Compatibility replay";
const SOURCE: &str = "Navigation source";

pub(super) fn verify(
    state: &Value,
    record: &Value,
    case: &str,
    name: &str,
    capture: &Capture,
) -> Result<()> {
    ensure!(
        state["seedSha256"] == "64fd80ad657dbcaaa159795b1581ede5a7a9e3875d98cac4a8825c12f16cae95"
            && state["runtimeOwnerSha256"]
                .as_str()
                .is_some_and(|sha| is_hex(sha, 64))
            && state["savedThread"]
                == json!({
                    "messages": "f43a5141ecb019bc1e7cb6a32925600c5414a3d2d0310fb68aa228c1420433f5",
                    "runs": "47828771de717dca1fd8a0d75397dc09f74f73f5cf57a5e6ba7e8e410129e5f4",
                })
            && state["sourceThread"]
                == json!({
                    "messages": "7a0ce70a987223ecaba09577f41a20a4376a5ad780648b5e6cb78142744ee59b",
                    "runs": "dd33c0d1344d438f9b4c76a888a89c0363e0606379e3520cc8b4146e2f8d41c1",
                }),
        "navigation did not preserve the source and destination Replay payloads"
    );
    let saved_url =
        |entry| json!({"entry": entry, "sameEnvironment": true, "openedSavedThread": true});
    let select = |query, group| {
        json!({
            "keys": "Ctrl+K", "query": query, "highlighted": query, "highlightedGroup": group, "inputFocused": true,
            "selection": "Enter", "composerFocused": true, "sameDocument": true,
        })
    };
    let (label, title, action) = match (case, name) {
        ("direct-thread-url", "known-thread") => {
            ("openSavedUrl", TITLE, saved_url("canonical-thread-url"))
        }
        ("direct-thread-url", "linked-thread") => {
            ("openCopiedLink", TITLE, saved_url("copied-thread-link"))
        }
        ("direct-thread-url", "unknown-thread") => (
            "openUnknownUrl",
            "New thread",
            json!({"entry": "unknown-thread-url", "redirectedToEmptyDraft": true,
                   "recoveredSavedThread": true, "sameEnvironment": true}),
        ),
        ("thread-palette", "searched") => (
            "searchPalette",
            SOURCE,
            json!({"keys": "Ctrl+K", "query": TITLE, "highlighted": TITLE, "highlightedGroup": "Threads", "inputFocused": true}),
        ),
        ("thread-palette", "selected") => ("selectPaletteThread", TITLE, select(TITLE, "Threads")),
        ("thread-palette", "created") => (
            "createPaletteThread",
            "New thread",
            select("New thread in Compatibility demo", "Actions"),
        ),
        ("thread-shortcuts", "new-thread") => (
            "createThreadInProject",
            "New thread",
            json!({"keys": "Ctrl+Shift+N", "composerFocused": true, "sameDocument": true}),
        ),
        ("thread-shortcuts", "switch-thread") => (
            "switchThread",
            TITLE,
            json!({"keys": "Ctrl+Shift+]", "from": SOURCE, "composerFocused": true, "sameDocument": true}),
        ),
        ("thread-shortcuts", "panel-toggle") => (
            "toggleRightPanel",
            TITLE,
            json!({"keys": "Ctrl+Alt+B", "sameThread": true, "sameDocument": true, "closedOnRepeat": true}),
        ),
        _ => anyhow::bail!("unexpected Chromium navigation state {case}/{name}"),
    };
    let replay = title == TITLE;
    let searching = name == "searched";
    let panel_open = name == "panel-toggle";
    let expected = json!({
        "title": title,
        "code": replay.then_some("clamp(12, 0, 10); // 10\nclamp(-3, 0, 10); // 0"),
        "table": if replay { json!([["Step", "Tool", "Result"], ["Read", "read", "1 file"],
                                   ["Edit", "edit", "+4 lines"], ["Test", "execute", "12 passed"]]) }
                 else { json!([]) },
        "reply": replay, "unavailable": false, "paletteOpen": searching,
        "paletteQuery": searching.then_some(TITLE), "draftEmpty": title == "New thread",
        "panelOpen": panel_open,
    });
    ensure!(
        record["action"] == action && record["observed"] == expected,
        "navigation state disagrees with the observed action or destination"
    );
    let [performed, observed] = capture.trace.as_slice() else {
        anyhow::bail!("expected a navigation action and the resulting browser state");
    };
    ensure!(
        performed.action == label
            && serde_json::to_value(&performed.observed)? == action
            && observed.action == "observeNavigationState"
            && serde_json::to_value(&observed.observed)? == expected,
        "navigation trace disagrees with the observed action or browser state"
    );
    Ok(())
}
