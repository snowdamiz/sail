use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::{Capture, is_hex};

pub(super) fn verify(state: &Value, record: &Value, name: &str, capture: &Capture) -> Result<()> {
    ensure!(
        state["seedSha256"] == "b76ac23ca172ea7223867b52aef8eb2af96ba46db04d2a829f7531bdce8b4dc6"
            && state["fontSha256"]
                == "68a3fc98800b2a27b371f2fb79991daf3633bd89309d4ffaa6946fd587f375b5"
            && state["stateFingerprint"]
                == json!({
                    "messages": "575ae62e5027b648775dcb0ab7eada7005d996a4c71223daff6948d104b6d4d6",
                    "runs": "a543ae94a7af7d28ce23d8149c516a62fd9fb4e1da3ce6ebfe152550aac6ef47",
                })
            && state["runtimeOwnerSha256"]
                .as_str()
                .is_some_and(|sha| is_hex(sha, 64))
            && state["auth"]["authenticated"] == true
            && state["auth"]["method"] == "browser-session-cookie"
            && state["auth"]["scopes"].as_array().is_some_and(|scopes| [
                "orchestration:read",
                "orchestration:operate"
            ]
            .into_iter()
            .all(|required| scopes.iter().any(|scope| scope == required))),
        "transcript evidence disagrees with the Replay seed or browser grants"
    );
    let (expected_action, expected_view) = match name {
        "streaming" => (
            json!({"serverStatus": "running", "workingLabel": "Working for 12s", "completedSameRun": true}),
            json!({"partial": true, "completed": false, "stop": true}),
        ),
        "tool-output" => (
            json!({"expanded": ["work", "command"], "workingLabel": "Worked for 12s"}),
            json!({
                "line": r#"{"stdout":"line 1\n行 2 🚀","stderr":"é warning","interrupted":false,"requestId":"keep-me"}"#,
                "reply": true,
            }),
        ),
        "question" => (
            json!({"status": "pending", "selected": "UI flexibility",
                   "workingLabel": "Working for 12s",
                   "resolvedSameRequest": true, "reply": "plan questions fixture complete",
                   "answer": {"schema_vs_ui_flexibility": "UI flexibility"}}),
            json!({"question": true, "choices": ["Strict schemas (Recommended)", "UI flexibility"]}),
        ),
        "citation" => (
            json!({"path": "reports/100% #1? draft.md", "line": 2}),
            json!({"selected": true, "text": "TitleQuarterly draft body", "crumbs": ["Capture fixture", "reports", "100% #1? draft.md"]}),
        ),
        "diff" => (
            json!({"opened": "Diff", "file": "notes.txt", "panel": "maximized"}),
            json!({"oldLine": true, "newLine": true, "expanded": true, "maximized": true, "opacity": "1"}),
        ),
        "checkpoint-restored" => (
            json!({"confirmed": "Revert files too", "fileRestored": true,
                   "firstRunPreserved": true, "rewoundRunStatus": "rolled_back"}),
            json!({"composer": "Review the edited line.", "priorMessagesVisible": true,
                   "rewoundMessagesVisible": false}),
        ),
        _ => anyhow::bail!("unexpected transcript tools state {name}"),
    };
    ensure!(
        record["action"] == expected_action && record["observed"] == expected_view,
        "transcript evidence disagrees with the observed control or result"
    );
    let [action, view] = capture.trace.as_slice() else {
        anyhow::bail!("expected a transcript action followed by its observed result");
    };
    ensure!(
        action.action == "exerciseTranscript"
            && serde_json::to_value(&action.observed)? == expected_action
            && view.action == "observeTranscript"
            && serde_json::to_value(&view.observed)? == expected_view,
        "transcript trace disagrees with the observed control or result"
    );
    Ok(())
}
