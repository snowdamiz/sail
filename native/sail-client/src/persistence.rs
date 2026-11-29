//! Cross-platform persistence for non-secret client preferences and per-thread drafts.
//!
//! Secret request inputs are NEVER passed to or persisted by this module.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::i18n::Locale;
use crate::theme::ThemeMode;
use crate::wire::ModelSelection;

#[cfg(target_arch = "wasm32")]
const STORAGE_KEY: &str = "sail.gpui.client.state.v1";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDraft {
    pub text: String,
    #[serde(default)]
    pub caret_utf16: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedClientState {
    #[serde(default)]
    pub theme: Option<ThemeMode>,
    #[serde(default)]
    pub locale: Locale,
    #[serde(default)]
    pub selected_model: Option<ModelSelection>,
    #[serde(default)]
    pub runtime_mode: Option<String>,
    #[serde(default)]
    pub interaction_mode: Option<String>,
    #[serde(default)]
    pub drafts: HashMap<String, StoredDraft>,
}

impl PersistedClientState {
    pub fn set_draft(&mut self, thread_id: &str, text: String, caret_utf16: usize) {
        if text.is_empty() {
            self.drafts.remove(thread_id);
        } else {
            let max_utf16 = text.encode_utf16().count();
            self.drafts.insert(
                thread_id.to_owned(),
                StoredDraft {
                    text,
                    caret_utf16: caret_utf16.min(max_utf16),
                },
            );
        }
    }

    pub fn draft_for(&self, thread_id: &str) -> Option<&StoredDraft> {
        self.drafts.get(thread_id)
    }

    pub fn clear_draft(&mut self, thread_id: &str) {
        self.drafts.remove(thread_id);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native_state_file_path(override_dir: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(dir) = override_dir.filter(|s| !s.is_empty()) {
        return Some(std::path::PathBuf::from(dir).join("state.json"));
    }
    if let Ok(dir) = std::env::var("SAIL_CLIENT_STATE_DIR")
        && !dir.is_empty()
    {
        return Some(std::path::PathBuf::from(dir).join("state.json"));
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(
            std::path::PathBuf::from(xdg)
                .join("sail-client")
                .join("state.json"),
        );
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        #[cfg(target_os = "macos")]
        {
            return Some(
                std::path::PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("sail-client")
                    .join("state.json"),
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Some(
                std::path::PathBuf::from(home)
                    .join(".config")
                    .join("sail-client")
                    .join("state.json"),
            );
        }
    }
    None
}

pub fn load_state(state_dir_override: Option<&str>) -> PersistedClientState {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = native_state_file_path(state_dir_override) else {
            return PersistedClientState::default();
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return PersistedClientState::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = state_dir_override;
        let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
            return PersistedClientState::default();
        };
        let Ok(Some(raw)) = storage.get_item(STORAGE_KEY) else {
            return PersistedClientState::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }
}

pub fn save_state(state: &PersistedClientState, state_dir_override: Option<&str>) {
    let Ok(json) = serde_json::to_string_pretty(state) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = native_state_file_path(state_dir_override) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = state_dir_override;
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item(STORAGE_KEY, &json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_preferences_and_draft_caret_without_secrets() {
        let dir =
            std::env::temp_dir().join(format!("sail-client-persist-test-{}", uuid::Uuid::new_v4()));
        let dir_str = dir.to_string_lossy().to_string();

        let mut state = PersistedClientState {
            theme: Some(ThemeMode::Light),
            locale: Locale::Es,
            runtime_mode: Some("auto-accept-edits".to_owned()),
            interaction_mode: Some("plan".to_owned()),
            ..Default::default()
        };
        state.set_draft("thread-1", "Hello draft world".to_owned(), 5);
        save_state(&state, Some(&dir_str));

        let reloaded = load_state(Some(&dir_str));
        assert_eq!(reloaded.theme, Some(ThemeMode::Light));
        assert_eq!(reloaded.locale, Locale::Es);
        assert_eq!(reloaded.runtime_mode.as_deref(), Some("auto-accept-edits"));
        assert_eq!(reloaded.interaction_mode.as_deref(), Some("plan"));
        assert_eq!(
            reloaded.draft_for("thread-1"),
            Some(&StoredDraft {
                text: "Hello draft world".to_owned(),
                caret_utf16: 5,
            })
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
