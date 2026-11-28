use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Capture;

const PROMPT: &str = "Give me a short tour";
const PARTIAL: &str = "The project has a single math ";

#[derive(Clone, Deserialize, PartialEq)]
struct Message {
    id: String,
    role: String,
    text: String,
    streaming: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageChange {
    run_id: String,
    #[serde(flatten)]
    message: Message,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunState {
    run_id: String,
    status: String,
    checkpoint_committed: bool,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReplayWire {
    held: bool,
    blocked_attempts: u64,
    opened_through: u64,
    http_snapshots_after_cut: u64,
    rpc_projection_reads_after_cut: u64,
    cut: Cut,
    resumed: Resumed,
}

#[derive(Deserialize)]
struct Cut {
    connection: u64,
    sequence: u64,
    partial: PartialReply,
}

#[derive(Deserialize)]
struct PartialReply {
    sequence: u64,
    #[serde(flatten)]
    change: MessageChange,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resumed {
    connection: u64,
    after_sequence: u64,
    request_completion_marker: bool,
    synchronized_through: u64,
    acknowledged_through: u64,
    events: Vec<ReplayEvent>,
    post_synchronization: Vec<ReplayEvent>,
}

#[derive(Deserialize)]
struct ReplayEvent {
    sequence: u64,
    #[serde(rename = "type")]
    kind: String,
    message: Option<MessageChange>,
    run: Option<RunEvent>,
}

#[derive(Deserialize)]
struct RunEvent {
    id: String,
    status: String,
}

pub(super) fn verify(
    state: &Value,
    records: &Value,
    case: &str,
    name: &str,
    capture: &Capture,
) -> Result<()> {
    let required = match (case, name) {
        ("chat-turn", "streaming") => 1,
        ("replay-resume", "disconnected-between-chunks") => 2,
        ("replay-resume", "cursor-replayed") => 3,
        _ => anyhow::bail!("unknown Linux Chromium cursor replay state {case}/{name}"),
    };
    verify_projection(state)?;
    let frozen: Value = serde_json::from_str(include_str!(
        "../../../../incumbent/observations/served-chromium-macos/send-once/receipt.json"
    ))?;
    let partial_view = |offline, timer| {
        json!({
            "title": "Compatibility replay 00", "draft": "", "submitAvailable": false,
            "promptRows": [PROMPT], "finalReply": false, "reconnecting": offline, "code": null,
            "table": [], "orderedMessages": [["user", PROMPT], ["assistant", PARTIAL.trim_end()]],
            "workingLabel": timer, "stopVisible": true,
        })
    };
    let expected = [
        (
            "streaming",
            "observeVisiblePartialReply",
            partial_view(false, "Working for 12s"),
        ),
        (
            "disconnected-between-chunks",
            "disconnectAfterAcknowledgedChunk",
            partial_view(true, "Working for 18s"),
        ),
        (
            "cursor-replayed",
            "resumeThroughSynchronization",
            json!({
                "title": "Compatibility replay 00", "draft": "", "submitAvailable": false,
                "promptRows": [PROMPT], "finalReply": true, "reconnecting": false,
                "code": "clamp(12, 0, 10); // 10\nclamp(-3, 0, 10); // 0",
                "table": [["Step","Tool","Result"],["Read","read","1 file"],
                          ["Edit","edit","+4 lines"],["Test","execute","12 passed"]],
                "sameBrowserDocument": true, "completedWhileOffline": true,
                "orderedMessages": frozen["runs"][0]["browser"]["ordered"],
            }),
        ),
    ];
    ensure!(
        capture.trace.len() == required,
        "unexpected cursor replay trace length"
    );
    for ((phase, action, observed), step) in expected.into_iter().zip(&capture.trace) {
        ensure!(
            records[phase]["observed"] == observed
                && step.action == action
                && serde_json::to_value(&step.observed)? == observed,
            "cursor replay trace disagrees with the observed {action} result"
        );
    }
    Ok(())
}

fn verify_projection(state: &Value) -> Result<()> {
    let before: RunState = serde_json::from_value(state["before"].clone())?;
    let after: RunState = serde_json::from_value(state["completedOffline"].clone())?;
    let wire: ReplayWire = serde_json::from_value(state["wire"].clone())?;
    let partial = &wire.cut.partial;
    let [user, assistant] = before.messages.as_slice() else {
        anyhow::bail!("expected the user message and one partial reply at the cut");
    };
    ensure!(
        before.status == "running"
            && !before.checkpoint_committed
            && !before.run_id.is_empty()
            && user.role == "user"
            && user.text == PROMPT
            && !user.streaming
            && assistant.role == "assistant"
            && assistant.text == PARTIAL
            && assistant.streaming
            && user.id != assistant.id
            && partial.change.message == *assistant
            && partial.change.run_id == before.run_id
            && partial.sequence > 0
            && partial.sequence <= wire.cut.sequence
            && state["provider"]
                == json!({
                    "chunks": ["The project has ", "a single math "],
                    "cancelled": false, "stopReason": "end_turn",
                }),
        "disconnect did not follow acknowledged streaming text from the pinned Replay turn"
    );
    let resumed = wire.resumed;
    ensure!(
        !wire.held
            && wire.blocked_attempts > 0
            && wire.cut.connection > 0
            && wire.cut.connection <= wire.opened_through
            && resumed.connection > wire.opened_through
            && resumed.after_sequence == wire.cut.sequence
            && resumed.request_completion_marker,
        "browser did not resume its acknowledged cursor on a fresh connection"
    );
    ensure!(
        wire.http_snapshots_after_cut == 0 && wire.rpc_projection_reads_after_cut == 0,
        "browser attempted to replace the replay with a projection read"
    );
    ensure!(
        state["acknowledgedBeforeCapture"] == resumed.acknowledged_through,
        "browser did not acknowledge synchronization before the recovered capture"
    );
    let mut cursor = wire.cut.sequence;
    let mut messages = before.messages.clone();
    let mut completed = false;
    for event in resumed.events {
        ensure!(
            event.sequence > cursor,
            "replay repeated or reversed a cursor"
        );
        cursor = event.sequence;
        match event.kind.as_str() {
            "message.updated" => {
                let change = event.message.context("missing replayed message")?;
                ensure!(change.run_id == before.run_id && !change.message.id.is_empty());
                if let Some(prior) = messages.iter_mut().find(|row| row.id == change.message.id) {
                    ensure!(
                        prior.role == change.message.role
                            && change.message.text.starts_with(&prior.text)
                            && (prior.streaming || !change.message.streaming),
                        "replayed message rewrote or reopened visible text"
                    );
                    *prior = change.message;
                } else {
                    messages.push(change.message);
                }
            }
            "run.updated" => {
                let run = event.run.context("missing replayed run")?;
                ensure!(run.id == before.run_id);
                ensure!(
                    !completed || run.status == "completed",
                    "replayed run reopened"
                );
                completed = run.status == "completed";
            }
            _ => ensure!(event.message.is_none() && event.run.is_none()),
        }
    }
    let contract: Value =
        serde_json::from_str(include_str!("../../../../wire/incumbent-replay-v2.json"))?;
    let projected: Vec<_> = messages
        .iter()
        .map(|row| json!({"role": row.role, "text": row.text, "streaming": row.streaming}))
        .collect();
    ensure!(
        completed
            && after.run_id == before.run_id
            && after.status == "completed"
            && after.checkpoint_committed
            && messages == after.messages
            && Value::Array(projected) == contract["expected"]["messages"]
            && cursor == resumed.synchronized_through
            && cursor == resumed.acknowledged_through,
        "replay through synchronization did not reconstruct the exact saved run and transcript"
    );
    for event in resumed.post_synchronization {
        ensure!(
            event.sequence > cursor
                && event.kind == "thread.visit-recorded"
                && event.message.is_none()
                && event.run.is_none(),
            "target conversation changed after replay synchronization"
        );
        cursor = event.sequence;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::verify_projection;
    use serde_json::{Value, json};

    fn sample() -> Value {
        serde_json::from_str(include_str!(
            "../../../../incumbent/observations/served-chromium-linux/replay-resume/a/state.json"
        ))
        .unwrap()
    }

    #[test]
    fn rejects_a_replayed_event_at_the_cut_cursor() {
        let mut state = sample();
        verify_projection(&state).unwrap();
        state["wire"]["resumed"]["events"][0]["sequence"] =
            state["wire"]["cut"]["sequence"].clone();
        let error = verify_projection(&state).unwrap_err();
        assert_eq!(error.to_string(), "replay repeated or reversed a cursor");
    }

    #[test]
    fn rejects_a_transcript_update_after_synchronization() {
        let mut state = sample();
        let sequence = state["wire"]["resumed"]["synchronizedThrough"]
            .as_u64()
            .unwrap()
            + 1;
        state["wire"]["resumed"]["postSynchronization"] =
            json!([{"type": "message.updated", "sequence": sequence}]);
        let error = verify_projection(&state).unwrap_err();
        assert_eq!(
            error.to_string(),
            "target conversation changed after replay synchronization"
        );
    }

    #[test]
    fn rejects_projection_reads_and_late_acknowledgement() {
        for key in ["httpSnapshotsAfterCut", "rpcProjectionReadsAfterCut"] {
            let mut state = sample();
            state["wire"][key] = json!(1);
            let error = verify_projection(&state).unwrap_err();
            assert_eq!(
                error.to_string(),
                "browser attempted to replace the replay with a projection read"
            );
        }
        let mut state = sample();
        state["acknowledgedBeforeCapture"] = Value::Null;
        let error = verify_projection(&state).unwrap_err();
        assert_eq!(
            error.to_string(),
            "browser did not acknowledge synchronization before the recovered capture"
        );
    }
}
