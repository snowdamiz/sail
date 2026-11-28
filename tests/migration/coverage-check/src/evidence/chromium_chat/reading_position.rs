use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Capture, Evidence, Run, capture_witness, one_artifact};
use crate::evidence::TraceStep;

const TEXT_SHA256: &str = "77c871890179b71e36db116239c7b6f5032d3ca9cffb6be8e2cd8b1b52b59f41";
const EMPTY_ROWS_SHA256: &str = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Anchor {
    title: String,
    character_offset: usize,
    excerpt: String,
    text_sha256: String,
    relative_y: f64,
    anchor_visible: bool,
    timeline_width: f64,
    scroll_top: f64,
    focus: Option<String>,
    panel_open: bool,
}

pub(super) fn verify(
    evidence: &Evidence,
    run: &Run,
    state: &Value,
    records: &Value,
    name: &str,
    capture: &Capture,
) -> Result<()> {
    ensure!(
        state["seedSha256"] == "40953a143b474589191d9e141ae4005c4f01ad7ea0c681dcbba7dbde1d706aca"
            && state["savedThreads"]
                == json!({
                    "long": {"messages": 4, "runs": 2,
                    "messagesSha256": "332584c1ef062dcac308fef7a37107b4e63fe54589b2c0d44d405db44631cd7a",
                    "runsSha256": "e804185d7228a80a3b6fe6d7833854f0068b66d35f01521e7a90caed714f1d14"},
                    "empty": {"messages": 0, "runs": 0,
                        "messagesSha256": EMPTY_ROWS_SHA256, "runsSha256": EMPTY_ROWS_SHA256},
                })
            && state["sameDocumentAcrossResize"] == true
            && state["openedSeparateEmptyThread"] == true,
        "reading-position capture did not preserve the seeded threads or expected navigation"
    );
    let trace = match name {
        "long-settled" => {
            let before = &records["long-settled"]["observed"];
            let panel = &records["panel-open"];
            let after = &panel["observed"];
            verify_anchors(before, after)?;
            let panel_image = one_artifact(&run.artifacts, "panel-open-screenshot")?;
            ensure!(
                panel["screenshotSha256"] == panel_image.sha256
                    && panel["profile"] == records["long-settled"]["profile"],
                "opened panel screenshot disagrees with the observed layout or pixels"
            );
            let path = evidence.resolve(&panel_image.path)?;
            capture_witness::verify_png(&path, 2880, 2000)?;
            json!([
                {"action": "positionExpandedMessage", "observed": before},
                {"action": "openRightPanel", "observed": {
                    "anchor": after, "screenshotSha256": panel_image.sha256,
                }},
            ])
        }
        "empty" => {
            let observed = &records["empty"]["observed"];
            ensure!(
                *observed
                    == json!({
                        "title": "Empty reading position", "emptyHint": true, "messageRows": 0,
                        "focus": "Message Empty reading position", "editable": true,
                        "draft": "", "submitDisabled": true,
                    }),
                "empty thread did not focus the unsent composer"
            );
            json!([{"action": "openEmptyThreadAndFocusComposer", "observed": observed}])
        }
        _ => anyhow::bail!("unknown reading-position state {name}"),
    };
    ensure!(
        capture.trace == serde_json::from_value::<Vec<TraceStep>>(trace)?,
        "reading-position trace disagrees with the observed actions"
    );
    Ok(())
}

fn verify_anchors(before: &Value, after: &Value) -> Result<()> {
    let before: Anchor =
        serde_json::from_value(before.clone()).context("invalid closed-panel anchor")?;
    let after: Anchor =
        serde_json::from_value(after.clone()).context("invalid open-panel anchor")?;
    for anchor in [&before, &after] {
        ensure!(
            anchor.title == "Reading position"
                && anchor.character_offset == 2500
                && anchor.excerpt == " sentence being read visible w"
                && anchor.text_sha256 == TEXT_SHA256
                && anchor.anchor_visible
                && anchor.relative_y >= 0.0
                && anchor.scroll_top > 0.0,
            "capture did not display the requested position in the expanded message"
        );
    }
    ensure!(
        !before.panel_open
            && after.panel_open
            && before.timeline_width == 1440.0
            && after.timeline_width < before.timeline_width
            && after.timeline_width > 0.0
            && (before.relative_y - 48.0).abs() <= 2.0
            && (after.relative_y - before.relative_y).abs() < 30.0
            && after.focus.as_deref() == Some("Open a surface"),
        "opening the right panel moved the reading position or focus unexpectedly"
    );
    Ok(())
}
