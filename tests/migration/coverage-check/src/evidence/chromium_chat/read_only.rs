use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::Capture;

pub(super) fn verify(state: &Value, records: &Value, name: &str, capture: &Capture) -> Result<()> {
    let seed: Value = serde_json::from_str(include_str!(
        "../../../../incumbent/runtime/cli-lifecycle-seed.json"
    ))?;
    ensure!(
        state["seedSha256"] == seed["seedDatabaseSha256"]
            && state["stateFingerprint"] == seed["fingerprint"],
        "read-only capture does not use the pinned Replay projection"
    );
    let contract: Value =
        serde_json::from_str(include_str!("../../../../wire/incumbent-replay-v2.json"))?;
    let restricted = &records["composer-restricted"]["observed"];
    let denied = &records["server-denial"]["observed"];
    let read_only_grants = json!({
        "status": 200, "authenticated": true, "method": "browser-session-cookie",
        "scopes": ["orchestration:read"], "permissions": ["orchestration:read"],
    });
    for observed in [restricted, denied] {
        ensure!(
            observed["grants"] == read_only_grants
                && observed["title"] == "Compatibility replay"
                && observed["draft"] == "A read-only draft"
                && observed["editable"] == true
                && observed["composer"] == "Message Compatibility replay"
                && observed["focused"] == false
                && observed["submitDisabled"] == true
                && observed["submitLabel"] == "This connection cannot change threads."
                && observed["reply"] == true
                && observed["code"] == "clamp(12, 0, 10); // 10\nclamp(-3, 0, 10); // 0"
                && observed["table"]
                    == json!([
                        ["Step", "Tool", "Result"],
                        ["Read", "read", "1 file"],
                        ["Edit", "edit", "+4 lines"],
                        ["Test", "execute", "12 passed"],
                    ]),
            "capture does not show the read-only composer and saved Replay content"
        );
    }
    ensure!(
        restricted["enterPreservedDraftAndFocus"] == true
            && restricted["permissionsNoticeDismissed"] == true,
        "read-only Enter did not preserve the draft and composer focus"
    );
    ensure!(
        denied["sameCookieReadAndDispatch"] == true
            && denied["storedPayloadsPreserved"] == true
            && denied["denial"]
                == json!({
                    "ticketStatus": 200, "readBefore": {"runs": 1, "messages": 3},
                    "readAfter": {"runs": 1, "messages": 3}, "projectionUnchanged": true,
                    "dispatch": contract["expected"]["deniedExit"],
                }),
        "read-only dispatch did not return the published scope denial and preserve the projection"
    );

    let control = &state["operateControl"];
    let scopes = ["orchestration:operate", "orchestration:read"];
    ensure!(
        *control
            == json!({
                "grants": {
                    "status": 200, "authenticated": true, "method": "browser-session-cookie",
                    "scopes": scopes, "permissions": scopes,
                },
                "submitEnabled": true, "samePayload": true, "accepted": true,
                "runsAfter": 2, "exactlyOneNewUserMessage": true,
            }),
        "the writable control did not accept the same payload exactly once"
    );
    let required = match name {
        "composer-restricted" => 1,
        "server-denial" => 3,
        _ => anyhow::bail!("unknown Linux Chromium read-only state {name}"),
    };
    ensure!(
        capture.trace.len() == required,
        "unexpected read-only chat trace length"
    );
    for ((action, observed), step) in [
        ("pressEnterInReadOnlyComposer", restricted),
        ("dispatchFromReadOnlyCookie", denied),
        ("dispatchSameCommandAsOperator", control),
    ]
    .into_iter()
    .zip(&capture.trace)
    {
        ensure!(
            step.action == action && serde_json::to_value(&step.observed)? == *observed,
            "read-only chat trace disagrees with the observed {action} result"
        );
    }
    Ok(())
}
