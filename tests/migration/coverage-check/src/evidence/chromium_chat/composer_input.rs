use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::{Capture, is_hex};

const FILE_PATH: &str = "src/fixture-reference.ts";
const FILE_NAME: &str = "fixture-reference.ts";
const QUEUED_TEXT: &str = "Review [fixture-reference.ts](src/fixture-reference.ts)";
const QUEUED_LABEL: &str = "Queued message 1 of 1, not sent";
const EDITED: &str = "Review the revised fixture.";

fn ime_action() -> Value {
    let preedit = [
        json!({"type": "compositionstart", "data": "", "trusted": true}),
        json!({"type": "compositionupdate", "data": "nihon", "trusted": true}),
        json!({"type": "compositionupdate", "data": "日本", "trusted": true}),
        json!({"type": "keydown", "key": "Enter", "composing": true, "trusted": true}),
    ];
    let committed: Vec<_> = preedit
        .iter()
        .cloned()
        .chain([
            json!({"type": "compositionupdate", "data": "日本語", "trusted": true}),
            json!({"type": "compositionend", "data": "日本語", "trusted": false}),
        ])
        .collect();
    let inputs = ["nihon", "日本", "日本語"]
        .map(|data| json!({"data": data, "inputType": "insertCompositionText", "trusted": true}));
    json!({
        "before": {"events": preedit, "editor": "日本"},
        "after": {"events": committed, "editor": "日本語"},
        "inputs": inputs,
        "dispatchRequests": 0, "savedThreadUnchanged": true,
        "renderedFont": {"family": "Noto Sans CJK JP", "glyphCount": 3},
        "fontSha256": "68a3fc98800b2a27b371f2fb79991daf3633bd89309d4ffaa6946fd587f375b5",
    })
}

pub(super) fn verify(state: &Value, record: &Value, name: &str, capture: &Capture) -> Result<()> {
    ensure!(
        state["seedSha256"] == "b76ac23ca172ea7223867b52aef8eb2af96ba46db04d2a829f7531bdce8b4dc6"
            && state["runtimeOwnerSha256"]
                .as_str()
                .is_some_and(|sha| is_hex(sha, 64))
            && state["stateFingerprint"]
                == json!({
                    "messages": "575ae62e5027b648775dcb0ab7eada7005d996a4c71223daff6948d104b6d4d6",
                    "runs": "a543ae94a7af7d28ce23d8149c516a62fd9fb4e1da3ce6ebfe152550aac6ef47",
                }),
        "composer input did not preserve the published Replay seed"
    );
    ensure!(
        state["delivery"]
            == json!({
                "first": "completed", "followUp": "completed", "replyCount": 2,
                "userMessages": ["Show me the fixture.", EDITED],
            }),
        "composer input did not deliver the edited queued prompt"
    );
    let (editor, action) = match name {
        "ime-composition" => {
            ensure!(
                capture.profile["fonts"]
                    .as_array()
                    .is_some_and(|fonts| fonts.iter().any(|font| font == "Noto Sans CJK JP")),
                "composer IME capture must include the resolved Japanese font"
            );
            ("日本語", ime_action())
        }
        "draft-restored" => ("Write this draft before reload.", json!({"reload": true})),
        "pasted" => (
            "Pasted from the fixture clipboard.",
            json!({"keys": "Ctrl+V", "trustedPaste": true}),
        ),
        "mention" => (
            "Review \nfixture-reference.ts",
            json!({"inserted": FILE_PATH}),
        ),
        "slash-command" => (
            "/model",
            json!({"typed": "/model", "openedModelPicker": true}),
        ),
        "attachment" => (
            "composer-attachment.txt\n1 KB",
            json!({
                "picker": "Attach files", "selected": "composer-attachment.txt", "removed": true,
            }),
        ),
        "queued" => (
            "",
            json!({
                "keys": "Ctrl+Enter", "status": "queued", "savedPrompt": QUEUED_TEXT,
                "workingLabel": "Working for 14s",
            }),
        ),
        "editing" => (
            EDITED,
            json!({
                "enteredEdit": true, "originalText": QUEUED_TEXT, "workingLabel": "Working for 19s",
                "savedInQueue": true, "sameRunDelivered": true,
            }),
        ),
        _ => anyhow::bail!("unexpected composer input state {name}"),
    };
    let queued = matches!(name, "queued" | "editing");
    let mentions = if name == "mention" {
        json!([{"label": format!("Preview {FILE_PATH}"), "name": FILE_NAME}])
    } else {
        json!([])
    };
    let observed = json!({
        "editor": editor, "mentions": mentions, "slashOption": name == "slash-command",
        "attachment": (name == "attachment").then_some("File attachment, composer-attachment.txt, 1 KB"),
        "queue": queued.then_some(QUEUED_LABEL), "queueMention": queued, "queueShowsPath": false,
        "queueEditing": name == "editing", "queueSaving": false,
        "stopVisible": name == "queued", "replayVisible": !queued,
    });
    ensure!(
        record["action"] == action && record["observed"] == observed,
        "composer state disagrees with the recorded input or queue"
    );
    let [performed, recorded] = capture.trace.as_slice() else {
        anyhow::bail!("expected a composer action followed by the recorded input");
    };
    ensure!(
        performed.action == "changeComposer"
            && serde_json::to_value(&performed.observed)? == action
            && recorded.action == "observeComposer"
            && serde_json::to_value(&recorded.observed)? == observed,
        "composer trace disagrees with the observed input or queue"
    );
    Ok(())
}
