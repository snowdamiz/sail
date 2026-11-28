use std::path::Path;

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use super::{Capture, Evidence, capture_witness, is_hex};
use crate::catalog::{Observation, Run};

pub(super) fn verify(
    evidence: &Evidence,
    observation: &Observation,
    run: &Run,
    capture: &Capture,
    image: &Path,
) -> Result<()> {
    let state = capture_witness::observed_state(evidence, observation, run, capture)?;
    let name = observation.cell.state.as_str();
    let case = observation.cell.case_id.as_str();
    let (group, entrypoint, width, height, action, observed) = match case {
        "appearance-settings" => {
            let (action, observed) = appearance(name)?;
            ("appearanceStates", "settings", 960, 720, action, observed)
        }
        "workspace-chrome" => {
            let (width, height, action, observed) = workspace(name)?;
            ("workspaceStates", "chat", width, height, action, observed)
        }
        _ => anyhow::bail!("unexpected settings or workspace case {case}"),
    };
    let record = &state[group][name];
    let profile = &record["profile"];
    let viewport = &profile["viewport"];
    let renderer = &record["rendererViewport"];
    let theme = if matches!(name, "dark" | "persisted") {
        "dark"
    } else {
        "light"
    };
    let locale = if name == "translated" { "de" } else { "en" };
    let zoom = if name == "zoomed" { 1.25 } else { 1.0 };

    ensure!(
        state["browser"] == "Google Chrome for Testing 158.0.8127.88"
            && state["browser"].as_str() == run.environment.browser_version.as_deref()
            && state["osVersion"] == "Debian 12.15"
            && state["arch"] == "arm64"
            && state["pairing"] == "browser-session-cookie"
            && state["runtimeOwnerSha256"]
                .as_str()
                .is_some_and(|sha| is_hex(sha, 64))
            && state["seedSha256"]
                == "b76ac23ca172ea7223867b52aef8eb2af96ba46db04d2a829f7531bdce8b4dc6"
            && state["stateFingerprint"]
                == json!({
                    "messages": "575ae62e5027b648775dcb0ab7eada7005d996a4c71223daff6948d104b6d4d6",
                    "runs": "a543ae94a7af7d28ce23d8149c516a62fd9fb4e1da3ce6ebfe152550aac6ef47",
                })
            && observation.cell.entrypoint == entrypoint
            && observation.configuration_id == format!("chrome-158.0.8127.88-debian-arm64-{name}")
            && capture.profile["surface"] == "server-served-web"
            && capture.profile["origin"] == "server-served loopback",
        "settings or workspace evidence disagrees with release, fixture, or entrypoint"
    );
    ensure!(
        profile["browser"] == "Chrome/158.0.0.0"
            && profile["locale"] == locale
            && profile["theme"] == theme
            && profile["motion"] == "standard"
            && viewport["width"] == width
            && viewport["height"] == height
            && viewport["scale"] == 2
            && viewport["zoom"].as_f64() == Some(zoom)
            && renderer["width"] == (f64::from(width) / zoom).round() as u32
            && renderer["height"] == (f64::from(height) / zoom).round() as u32
            && renderer["scale"].as_f64() == Some(2.0 * zoom)
            && renderer["zoom"] == 1
            && record["screenshotSha256"] == capture.screenshot_sha256,
        "settings or workspace evidence disagrees with the observed display or pixels"
    );
    for key in ["browser", "locale", "theme", "motion", "fonts", "viewport"] {
        ensure!(
            profile[key] == capture.profile[key],
            "capture display differs on {key}"
        );
    }
    ensure!(
        record["action"] == action && record["observed"] == observed,
        "settings or workspace evidence disagrees with the observed controls"
    );
    let [performed, recorded] = capture.trace.as_slice() else {
        anyhow::bail!("expected an action followed by the resulting view");
    };
    ensure!(
        performed.action == "changeView"
            && serde_json::to_value(&performed.observed)? == action
            && recorded.action == "observeView"
            && serde_json::to_value(&recorded.observed)? == observed,
        "settings or workspace trace disagrees with the observed controls"
    );
    capture_witness::verify_png(image, width * 2, height * 2)
}

fn appearance(name: &str) -> Result<(Value, Value)> {
    let selected_theme = match name {
        "dark" | "persisted" => "Use dark mode",
        _ => "Use light mode",
    };
    let action = match name {
        "light" | "dark" => json!({"control": selected_theme, "selected": true}),
        "persisted" => json!({"reload": true, "retainedTheme": "dark"}),
        "translated" => {
            json!({"control": "Language", "selected": "Deutsch", "retainedOnReload": true})
        }
        "zoomed" => {
            json!({"control": "Browser panel zoom", "rpc": "preview.adjust", "acceptedFactor": 1.25})
        }
        _ => anyhow::bail!("unexpected appearance settings state {name}"),
    };
    let translated = name == "translated";
    Ok((
        action,
        json!({
            "themeControl": (!translated).then_some(selected_theme),
            "languageControl": translated.then_some("Sprache"),
            "selectedLanguage": translated.then_some("Deutsch"),
        }),
    ))
}

fn workspace(name: &str) -> Result<(u32, u32, Value, Value)> {
    let (sidebar, action) = match name {
        "compact" => (
            "mobile sheet",
            json!({"resize": name, "sidebarOpened": true}),
        ),
        "wide" => ("docked", json!({"resize": name, "sidebarOpened": true})),
        "sidebar-collapsed" => ("collapsed", json!({"toggle": "main sidebar"})),
        "panel-open" => (
            "collapsed",
            json!({"toggle": "right panel", "closedOnRepeat": true, "sameDocument": true}),
        ),
        _ => anyhow::bail!("unexpected workspace state {name}"),
    };
    let compact = name == "compact";
    let panel = name == "panel-open";
    let (width, height) = if compact { (640, 600) } else { (1280, 780) };
    Ok((
        width,
        height,
        action,
        json!({
            "compact": compact, "sidebar": sidebar,
            "savedThreadInSidebar": sidebar != "collapsed",
            "title": "Compatibility replay",
            "code": "clamp(12, 0, 10); // 10\nclamp(-3, 0, 10); // 0",
            "table": [["Step", "Tool", "Result"], ["Read", "read", "1 file"], ["Edit", "edit", "+4 lines"], ["Test", "execute", "12 passed"]],
            "reply": true, "attachment": true, "panelOpen": panel, "panelChooser": panel,
        }),
    ))
}
