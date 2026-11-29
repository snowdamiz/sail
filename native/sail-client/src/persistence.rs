//! Cross-platform persistence for non-secret client preferences, synced preference cache,
//! multi-environment connection catalog, keybindings cache, per-thread drafts, and
//! separate owner-only (`0600`) credential/DPoP storage.
//!
//! Secret request inputs and paired tokens are NEVER written into `state.json` or `localStorage`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::connection::ConnectionCatalogDocument;
use crate::i18n::Locale;
use crate::keybindings::KeybindingRule;
use crate::notifications::NotificationMode;
use crate::theme::ThemeMode;
use crate::wire::{ModelSelection, zeroize_string};

#[cfg(target_arch = "wasm32")]
const STORAGE_KEY: &str = "sail.gpui.client.state.v1";
#[cfg(target_arch = "wasm32")]
const SESSION_CREDS_KEY: &str = "sail.gpui.client.creds.v1";

/// Allowlist matching `SHARED_CLIENT_PREFERENCE_KEYS` in `packages/contracts/src/settings.ts`.
/// Device-local settings (`theme`, `syncClientPreferences`, `notificationMode`,
/// `inAppNotificationsEnabled`) are explicitly excluded and never synced.
pub const SHARED_PREFERENCE_KEYS: &[&str] = &[
    "diffColorScheme",
    "chatWidth",
    "htmlPreviewWidth",
    "effortDisplay",
    "appearanceContrast",
    "confirmThreadArchive",
    "confirmThreadDelete",
    "confirmThreadUnpin",
    "diffFilesCollapsed",
    "diffIgnoreWhitespace",
    "diffLayout",
    "environmentIdentificationMode",
    "fontSizeInterface",
    "fontSizePrompt",
    "fontSizeCode",
    "fontSizeTerminal",
    "persistComposerContextStrip",
    "pullRequestLinksOpenInApp",
    "composerRichTextEnabled",
    "sendShortcut",
    "followUpBehavior",
    "sideThreadOpenTarget",
    "proactivePanelsEnabled",
    "showSkillsInSlashMenu",
    "boringSidebarEnabled",
    "boringSidebarMultilineRows",
    "toolCallVisibility",
    "threadDetailsUsageEnabled",
    "threadDetailsItems",
    "sidebarWorkingShelfEnabled",
    "sidebarProjectGroupingMode",
    "sidebarProjectSortOrder",
    "sidebarThreadSortOrder",
    "timestampFormat",
    "speechLanguage",
    "speechTranslateToEnglish",
    "speechSilenceFiltering",
    "speechRemoveFillerWords",
    "language",
    "wordWrap",
    "mathRenderingEnabled",
];

pub fn is_shared_preference_key(key: &str) -> bool {
    SHARED_PREFERENCE_KEYS.contains(&key)
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDraft {
    pub text: String,
    #[serde(default)]
    pub caret_utf16: usize,
}

/// Synchronized client preferences snapshot & monotonic write sequence matching
/// `ClientPreferencesSnapshot` / `ClientPreferencesWrite` in `packages/contracts/src/settings.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedPreferencesState {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub writer_id: String,
    #[serde(default)]
    pub sequence: u64,
    #[serde(default)]
    pub values: Map<String, Value>,
}

impl Default for SyncedPreferencesState {
    fn default() -> Self {
        Self {
            revision: 0,
            writer_id: generate_writer_id(),
            sequence: 0,
            values: Map::new(),
        }
    }
}

impl SyncedPreferencesState {
    pub fn ensure_writer_id(&mut self) -> &str {
        if self.writer_id.is_empty() {
            self.writer_id = generate_writer_id();
        }
        &self.writer_id
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.values.get(key).and_then(Value::as_str)
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.values
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }

    /// Sets a shared preference locally and returns a `(writer_id, sequence, changes)` tuple
    /// suitable for `server.updateSettings({ writeClientPreferences })`.
    /// Returns `None` if `key` is device-local (not in `SHARED_PREFERENCE_KEYS`).
    pub fn set_shared_value(
        &mut self,
        key: &str,
        value: Value,
    ) -> Option<(String, u64, Map<String, Value>)> {
        if !is_shared_preference_key(key) {
            return None;
        }
        self.ensure_writer_id();
        self.values.insert(key.to_owned(), value.clone());
        self.sequence += 1;
        let mut changes = Map::new();
        changes.insert(key.to_owned(), value);
        Some((self.writer_id.clone(), self.sequence, changes))
    }

    /// Reconciles an incoming server `clientPreferences` snapshot into local state.
    /// Returns `true` if values changed.
    pub fn reconcile_server_snapshot(
        &mut self,
        revision: u64,
        server_values: &Map<String, Value>,
    ) -> bool {
        if revision < self.revision {
            return false;
        }
        let mut changed = revision != self.revision;
        self.revision = revision;
        // Authoritative server revisions (> 0) omit keys that were reset back to default.
        if revision > 0 {
            let before_len = self.values.len();
            self.values.retain(|k, _| server_values.contains_key(k));
            if self.values.len() != before_len {
                changed = true;
            }
        }
        for (key, value) in server_values {
            if !is_shared_preference_key(key) {
                continue;
            }
            if self.values.get(key) != Some(value) {
                self.values.insert(key.clone(), value.clone());
                changed = true;
            }
        }
        changed
    }
}

fn generate_writer_id() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        uuid::Uuid::new_v4().to_string()
    }
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(crypto) = web_sys::window().and_then(|w| w.crypto().ok()) {
            return crypto.random_uuid();
        }
        // Fallback deterministic UUID-v4 shaped identifier if WebCrypto unavailable.
        "00000000-0000-4000-8000-000000000001".to_owned()
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedClientState {
    // Device-local settings (NEVER synced to server)
    #[serde(default)]
    pub theme: Option<ThemeMode>,
    #[serde(default)]
    pub locale: Locale,
    #[serde(default = "default_true")]
    pub sync_client_preferences: bool,
    #[serde(default)]
    pub notification_mode: NotificationMode,
    #[serde(default = "default_true")]
    pub in_app_notifications_enabled: bool,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub selected_model: Option<ModelSelection>,
    #[serde(default)]
    pub runtime_mode: Option<String>,
    #[serde(default)]
    pub interaction_mode: Option<String>,

    // Synchronized preferences cache (only SHARED_PREFERENCE_KEYS)
    #[serde(default)]
    pub synced_preferences: SyncedPreferencesState,

    // Cached server-synced custom keybindings
    #[serde(default)]
    pub keybindings: Vec<KeybindingRule>,

    // Multi-environment connection catalog (non-secret metadata only)
    #[serde(default)]
    pub catalog: ConnectionCatalogDocument,

    // Per-thread drafts (keyed by thread_id or env_id:thread_id)
    #[serde(default)]
    pub drafts: HashMap<String, StoredDraft>,
}

impl Default for PersistedClientState {
    fn default() -> Self {
        Self {
            theme: None,
            locale: Locale::default(),
            sync_client_preferences: true,
            notification_mode: NotificationMode::default(),
            in_app_notifications_enabled: false,
            sidebar_collapsed: false,
            selected_model: None,
            runtime_mode: None,
            interaction_mode: None,
            synced_preferences: SyncedPreferencesState::default(),
            keybindings: Vec::new(),
            catalog: ConnectionCatalogDocument::default(),
            drafts: HashMap::new(),
        }
    }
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

/// Separate credential store for paired environment bearer tokens.
/// Never serialized into `state.json` or browser `localStorage`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialStore {
    /// Keyed by `<environment_id>:<route_id>`.
    #[serde(default)]
    pub bearer_tokens: HashMap<String, String>,
}

impl CredentialStore {
    pub fn token_key(environment_id: &str, route_id: &str) -> String {
        format!("{environment_id}:{route_id}")
    }

    pub fn set_token(&mut self, environment_id: &str, route_id: &str, token: String) {
        let key = Self::token_key(environment_id, route_id);
        if let Some(mut prev) = self.bearer_tokens.insert(key, token) {
            zeroize_string(&mut prev);
        }
    }

    pub fn get_token(&self, environment_id: &str, route_id: &str) -> Option<&str> {
        self.bearer_tokens
            .get(&Self::token_key(environment_id, route_id))
            .map(String::as_str)
    }

    /// Wipes all tokens for `environment_id` (used on revocation or removal).
    pub fn clear_environment(&mut self, environment_id: &str) {
        let prefix = format!("{environment_id}:");
        let keys: Vec<String> = self
            .bearer_tokens
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        for key in keys {
            if let Some(mut tok) = self.bearer_tokens.remove(&key) {
                zeroize_string(&mut tok);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn native_state_dir(override_dir: Option<&str>) -> Option<std::path::PathBuf> {
    if let Some(dir) = override_dir.filter(|s| !s.is_empty()) {
        return Some(std::path::PathBuf::from(dir));
    }
    if let Ok(dir) = std::env::var("SAIL_CLIENT_STATE_DIR")
        && !dir.is_empty()
    {
        return Some(std::path::PathBuf::from(dir));
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(std::path::PathBuf::from(xdg).join("sail-client"));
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
                    .join("sail-client"),
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Some(
                std::path::PathBuf::from(home)
                    .join(".config")
                    .join("sail-client"),
            );
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub fn native_credentials_dir(override_dir: Option<&str>) -> Option<std::path::PathBuf> {
    native_state_dir(override_dir).map(|d| d.join("credentials"))
}

#[cfg(not(target_arch = "wasm32"))]
fn native_state_file_path(override_dir: Option<&str>) -> Option<std::path::PathBuf> {
    native_state_dir(override_dir).map(|d| d.join("state.json"))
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
        let mut state: PersistedClientState = serde_json::from_str(&raw).unwrap_or_default();
        state.synced_preferences.ensure_writer_id();
        state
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
        let mut state: PersistedClientState = serde_json::from_str(&raw).unwrap_or_default();
        state.synced_preferences.ensure_writer_id();
        state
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

pub fn load_credentials(state_dir_override: Option<&str>) -> CredentialStore {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(dir) = native_credentials_dir(state_dir_override) else {
            return CredentialStore::default();
        };
        let Ok(mut raw) = std::fs::read_to_string(dir.join("tokens.json")) else {
            return CredentialStore::default();
        };
        let store = serde_json::from_str(&raw).unwrap_or_default();
        zeroize_string(&mut raw);
        store
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = state_dir_override;
        let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten())
        else {
            return CredentialStore::default();
        };
        let Ok(Some(mut raw)) = storage.get_item(SESSION_CREDS_KEY) else {
            return CredentialStore::default();
        };
        let store = serde_json::from_str(&raw).unwrap_or_default();
        zeroize_string(&mut raw);
        store
    }
}

pub fn save_credentials(store: &CredentialStore, state_dir_override: Option<&str>) {
    let Ok(mut json) = serde_json::to_string(store) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(dir) = native_credentials_dir(state_dir_override) else {
            zeroize_string(&mut json);
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let target = dir.join("tokens.json");
        let tmp = dir.join("tokens.json.tmp");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)
                && f.write_all(json.as_bytes()).is_ok()
                && f.sync_all().is_ok()
            {
                let _ = std::fs::rename(&tmp, &target);
            }
        }
        #[cfg(not(unix))]
        {
            if std::fs::write(&tmp, &json).is_ok() {
                let _ = std::fs::rename(&tmp, &target);
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = state_dir_override;
        if let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
            let _ = storage.set_item(SESSION_CREDS_KEY, &json);
        }
    }
    zeroize_string(&mut json);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::ConnectionRoute;

    #[test]
    fn persists_preferences_catalog_and_isolated_credentials() {
        let dir =
            std::env::temp_dir().join(format!("sail-client-persist-test-{}", uuid::Uuid::new_v4()));
        let dir_str = dir.to_string_lossy().to_string();

        let mut state = PersistedClientState {
            theme: Some(ThemeMode::Light),
            locale: Locale::Es,
            notification_mode: NotificationMode::Always,
            runtime_mode: Some("auto-accept-edits".to_owned()),
            interaction_mode: Some("plan".to_owned()),
            ..Default::default()
        };
        state.set_draft("thread-1", "Hello draft world".to_owned(), 5);
        assert!(
            state
                .synced_preferences
                .set_shared_value("timestampFormat", Value::String("24-hour".to_owned()))
                .is_some()
        );
        // Local-only keys MUST be rejected from synced preferences.
        assert!(
            state
                .synced_preferences
                .set_shared_value("theme", Value::String("light".to_owned()))
                .is_none()
        );
        assert!(
            state
                .synced_preferences
                .set_shared_value("notificationMode", Value::String("always".to_owned()))
                .is_none()
        );

        state.catalog.upsert_direct_environment(
            "env-1",
            "Local Mac",
            ConnectionRoute::primary("http://127.0.0.1:3773"),
            vec!["orchestration:operate".to_owned()],
        );
        save_state(&state, Some(&dir_str));

        let mut creds = CredentialStore::default();
        creds.set_token("env-1", "primary", "super-secret-bearer".to_owned());
        save_credentials(&creds, Some(&dir_str));

        // Verify state.json never contains the bearer token.
        let raw_state = std::fs::read_to_string(dir.join("state.json")).unwrap();
        assert!(!raw_state.contains("super-secret-bearer"));

        let reloaded = load_state(Some(&dir_str));
        assert_eq!(reloaded.theme, Some(ThemeMode::Light));
        assert_eq!(reloaded.locale, Locale::Es);
        assert_eq!(reloaded.notification_mode, NotificationMode::Always);
        assert_eq!(
            reloaded.synced_preferences.get_str("timestampFormat"),
            Some("24-hour")
        );
        assert!(reloaded.catalog.get("env-1").is_some());

        let mut reloaded_creds = load_credentials(Some(&dir_str));
        assert_eq!(
            reloaded_creds.get_token("env-1", "primary"),
            Some("super-secret-bearer")
        );
        reloaded_creds.clear_environment("env-1");
        assert_eq!(reloaded_creds.get_token("env-1", "primary"), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(dir.join("credentials").join("tokens.json")).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_server_snapshot_clears_keys_reset_to_default() {
        let mut synced = SyncedPreferencesState::default();
        let mut v1 = Map::new();
        v1.insert("chatWidth".to_owned(), serde_json::json!("wide"));
        assert!(synced.reconcile_server_snapshot(1, &v1));
        assert_eq!(synced.get_str("chatWidth"), Some("wide"));

        // Server omits key when reset to default and bumps revision
        let v2 = Map::new();
        assert!(synced.reconcile_server_snapshot(2, &v2));
        assert_eq!(synced.get_str("chatWidth"), None);
    }
}
