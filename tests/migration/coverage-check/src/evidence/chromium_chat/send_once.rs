use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Capture, is_hex};

#[derive(Deserialize)]
#[serde(
    tag = "event",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
enum WireEvent {
    Send(Submission),
    ReceiptDropped(WireReceipt),
    Restored {
        blocked_attempts: u64,
        opened_through: u64,
    },
    ReceiptDelivered(WireReceipt),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submission {
    connection: u64,
    request_id: String,
    command_id: String,
    command_sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireReceipt {
    connection: u64,
    request_id: String,
    receipt: Receipt,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    sequence: u64,
}

pub(super) fn verify(
    state: &Value,
    records: &Value,
    case_id: &str,
    name: &str,
    capture: &Capture,
) -> Result<()> {
    let required = match (case_id, name) {
        ("chat-turn", "draft") => 1,
        ("send-once", "accepted-reply-lost") => 2,
        ("send-once", "reconnected") => 3,
        _ => anyhow::bail!("unknown Linux Chromium send receipt state {case_id}/{name}"),
    };
    verify_wire_and_state(state)?;
    let frozen: Value = serde_json::from_str(include_str!(
        "../../../../incumbent/observations/served-chromium-macos/send-once/receipt.json"
    ))?;
    let prompt = "Give me a short tour";
    let expected = [
        (
            "draft",
            "typeReplayPrompt",
            json!({
                "title": "Compatibility replay 00", "draft": prompt, "submitAvailable": true,
                "promptRows": [], "finalReply": false, "reconnecting": false, "code": null, "table": [],
            }),
        ),
        (
            "accepted-reply-lost",
            "submitAndLoseAcceptedReceipt",
            json!({
                "title": "Compatibility replay 00", "draft": "", "submitAvailable": false,
                "promptRows": [prompt], "finalReply": false, "reconnecting": true, "code": null, "table": [],
            "receiptDropped": true, "retryBlockedBeforeRestore": true,
            "pendingAnimationsAtStart": ["live-activity-focus", "live-activity-focus-counter", "spin"],
            "workingLabel": "Working for 8s",
            }),
        ),
        (
            "reconnected",
            "restoreAndApplyOriginalReceipt",
            json!({
                "title": "Compatibility replay 00", "draft": "", "submitAvailable": false,
                "promptRows": [prompt], "finalReply": true, "reconnecting": false,
                "code": "clamp(12, 0, 10); // 10\nclamp(-3, 0, 10); // 0",
                "table": [["Step","Tool","Result"],["Read","read","1 file"],
                          ["Edit","edit","+4 lines"],["Test","execute","12 passed"]],
                "orderedMessages": frozen["runs"][0]["browser"]["ordered"],
                "sameBrowserDocument": true, "receiptDelivered": true,
            }),
        ),
    ];
    ensure!(
        capture.trace.len() == required,
        "unexpected send receipt trace length"
    );
    for ((phase, action, observed), step) in expected.into_iter().zip(&capture.trace) {
        ensure!(
            records[phase]["observed"] == observed,
            "browser did not observe the published send receipt state {phase}"
        );
        ensure!(
            step.action == action && serde_json::to_value(&step.observed)? == observed,
            "send receipt trace disagrees with the observed {action} result"
        );
    }
    Ok(())
}

fn verify_wire_and_state(state: &Value) -> Result<()> {
    let events: Vec<WireEvent> = serde_json::from_value(state["wire"].clone())?;
    let [
        WireEvent::Send(initial),
        WireEvent::ReceiptDropped(dropped),
        WireEvent::Restored {
            blocked_attempts,
            opened_through,
        },
        WireEvent::Send(retry),
        WireEvent::ReceiptDelivered(delivered),
    ] = events.as_slice()
    else {
        anyhow::bail!("send receipt wire evidence is out of order");
    };
    ensure!(
        initial.connection > 0
            && initial.connection <= *opened_through
            && *opened_through < retry.connection
            && !initial.request_id.is_empty()
            && !retry.request_id.is_empty()
            && !initial.command_id.is_empty()
            && is_hex(&initial.command_sha256, 64)
            && retry.command_id == initial.command_id
            && retry.command_sha256 == initial.command_sha256
            && (dropped.connection, &dropped.request_id)
                == (initial.connection, &initial.request_id)
            && (delivered.connection, &delivered.request_id)
                == (retry.connection, &retry.request_id)
            && dropped.receipt.sequence > 0
            && dropped.receipt == delivered.receipt
            && *blocked_attempts > 0,
        "the reconnect did not retry the same accepted command on a new connection"
    );
    let contract: Value =
        serde_json::from_str(include_str!("../../../../wire/incumbent-replay-v2.json"))?;
    ensure!(
        state["server"]
            == json!({
                "commandId": initial.command_id,
                "receipt": {"sequence": dropped.receipt.sequence},
                "receiptCount": 1,
                "runCount": 1,
                "runStatus": "completed",
                "messages": contract["expected"]["messages"],
                "linkedUserMessageAndRun": true,
            }),
        "the saved command receipt and single Replay run do not match the wire"
    );
    Ok(())
}
