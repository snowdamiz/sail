use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::Capture;

pub(super) fn verify(records: &Value, case_id: &str, name: &str, capture: &Capture) -> Result<()> {
    let steps = [
        ("stop-turn", "streaming", "holdAfterReplyChunks"),
        ("stop-turn", "stopped", "clickStopGeneration"),
        ("session-revoked", "session-revoked", "revokeBrowserSession"),
        (
            "session-revoked",
            "relink",
            "pairAgainAndOpenOriginalThread",
        ),
    ];
    let end = steps
        .iter()
        .position(|(case, state_name, _)| (*case, *state_name) == (case_id, name))
        .context("unknown Linux Chromium Stop or relink state")?;
    ensure!(
        capture.trace.len() == end + 1,
        "unexpected Stop and relink action trace length"
    );
    for ((_, state, action), step) in steps.iter().zip(&capture.trace) {
        let observed = &records[state]["observed"];
        ensure!(
            step.action == *action && serde_json::to_value(&step.observed)? == *observed,
            "Stop and relink trace disagrees with the observed {action} result"
        );
        if *state == "session-revoked" {
            ensure!(
                observed["pairHeading"] == true
                    && observed["auth"]
                        == json!({"status": 200, "authenticated": false, "method": null})
                    && observed["witnessSocketClosed"] == true
                    && observed["fromOriginalRoute"] == true,
                "revocation did not close the same-cookie socket and expose the pairing view"
            );
            continue;
        }
        let streaming = *state == "streaming";
        let status = if streaming { "running" } else { "interrupted" };
        ensure!(
            observed["title"] == "Compatibility stop"
                && observed["stopVisible"] == streaming
                && observed["partialReply"] == true
                && observed["completedReply"] == false
                && observed["pairHeading"] == false
                && observed["banner"] == !streaming
                && observed["server"]
                    == json!({
                        "status": status, "streaming": streaming, "active": streaming,
                        "sameRun": true, "runCount": 1, "pendingRequests": 0,
                        "checkpointCommitted": !streaming,
                        "messages": [
                            {"role": "user", "text": "Give me a short tour"},
                            {"role": "assistant", "text": "The project has a single math "},
                        ],
                    }),
            "Stop and relink did not record the same partial Replay run in {state}"
        );
        if streaming {
            ensure!(
                observed["workingLabel"] == "Working for 12s",
                "streaming screenshot lacks the pinned elapsed label"
            );
            continue;
        }
        ensure!(
            observed["composer"] == "Message Compatibility stop",
            "the composer did not return after Stop"
        );
        if *state == "stopped" {
            ensure!(
                observed["provider"]
                    == json!({
                        "chunks": ["The project has ", "a single math "],
                        "cancelled": true, "stopReason": "cancelled",
                    }),
                "the held Replay provider did not acknowledge cancellation"
            );
        } else {
            ensure!(
                observed["auth"]
                    == json!({"status": 200, "authenticated": true, "method": "browser-session-cookie"})
                    && observed["newSession"] == true
                    && observed["payloadsPreserved"] == true,
                "relink did not authenticate a new cookie and reopen the saved interrupted run"
            );
        }
    }
    Ok(())
}
