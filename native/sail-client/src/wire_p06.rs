//! P06 wire protocol extensions: server config sync, client preferences, keybindings,
//! projects & worktrees, boats, scheduled tasks, provider auth, and environment discovery.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::connection::ReportedEndpoint;
use crate::keybindings::KeybindingRule;
use crate::wire::{ServerEnvironmentInfo, ServerProviderInfo};

pub const WELL_KNOWN_ENVIRONMENT_PATH: &str = "/.well-known/t3/environment";
pub const AUTH_CLIENTS_REVOKE_PATH: &str = "/api/auth/clients/revoke";

pub const METHOD_SUBSCRIBE_SERVER_CONFIG: &str = "subscribeServerConfig";
pub const METHOD_SERVER_UPDATE_SETTINGS: &str = "server.updateSettings";
pub const METHOD_SERVER_UPSERT_KEYBINDING: &str = "server.upsertKeybinding";
pub const METHOD_SERVER_REMOVE_KEYBINDING: &str = "server.removeKeybinding";
pub const METHOD_SERVER_REFRESH_PROVIDERS: &str = "server.refreshProviders";
pub const METHOD_SERVER_UPDATE_PROVIDER: &str = "server.updateProvider";

pub const METHOD_PROJECTS_MUTATE: &str = "projects.mutate";
pub const METHOD_VCS_LIST_REFS: &str = "vcs.listRefs";
pub const METHOD_VCS_CREATE_WORKTREE: &str = "vcs.createWorktree";
pub const METHOD_VCS_REMOVE_WORKTREE: &str = "vcs.removeWorktree";

pub const METHOD_SUBSCRIBE_BOATS: &str = "subscribeBoats";
pub const METHOD_BOATS_INVOKE: &str = "boats.invoke";

pub const METHOD_SCHEDULED_TASKS_SUBSCRIBE: &str = "scheduledTasks.subscribe";
pub const METHOD_SCHEDULED_TASKS_UPSERT: &str = "scheduledTasks.upsert";
pub const METHOD_SCHEDULED_TASKS_SET_ENABLED: &str = "scheduledTasks.setEnabled";
pub const METHOD_SCHEDULED_TASKS_DELETE: &str = "scheduledTasks.delete";
pub const METHOD_SCHEDULED_TASKS_RUN_NOW: &str = "scheduledTasks.runNow";

pub const METHOD_PROVIDER_AUTH_START: &str = "provider.auth.start";
pub const METHOD_PROVIDER_AUTH_CANCEL: &str = "provider.auth.cancel";
pub const METHOD_PROVIDER_AUTH_LOGOUT: &str = "provider.auth.logout";

/// Response from `GET /.well-known/t3/environment`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentDiscoveryDocument {
    #[serde(default)]
    pub environment_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub direct_endpoints: Vec<ReportedEndpoint>,
}

/// Full config snapshot parsed from `server.getConfig` or `subscribeServerConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerConfigSnapshot {
    pub environment: ServerEnvironmentInfo,
    pub client_preferences_revision: u64,
    pub client_preferences_values: Map<String, Value>,
    pub keybindings: Vec<KeybindingRule>,
    pub direct_endpoints: Vec<ReportedEndpoint>,
}

impl ServerConfigSnapshot {
    pub fn from_value(value: &Value) -> Self {
        let environment = ServerEnvironmentInfo::from_config_value(value);
        let (revision, values) =
            parse_client_preferences_from_settings(value.get("settings").unwrap_or(&Value::Null));
        let keybindings = parse_keybinding_rules(value.get("keybindings"));
        let direct_endpoints = value
            .get("environment")
            .and_then(|env| env.get("directEndpoints"))
            .and_then(|v| serde_json::from_value::<Vec<ReportedEndpoint>>(v.clone()).ok())
            .unwrap_or_default();
        Self {
            environment,
            client_preferences_revision: revision,
            client_preferences_values: values,
            keybindings,
            direct_endpoints,
        }
    }
}

pub fn parse_client_preferences_from_settings(settings: &Value) -> (u64, Map<String, Value>) {
    let Some(cp) = settings.get("clientPreferences") else {
        return (0, Map::new());
    };
    let revision = cp.get("revision").and_then(Value::as_u64).unwrap_or(0);
    let values = cp
        .get("values")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (revision, values)
}

pub fn parse_keybinding_rules(value: Option<&Value>) -> Vec<KeybindingRule> {
    let Some(arr) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut rules = Vec::new();
    for item in arr {
        let Some(command) = item.get("command").and_then(Value::as_str) else {
            continue;
        };
        let key = item
            .get("key")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| {
                // ResolvedKeybindingRule encodes `shortcut: { key, modKey, shiftKey, altKey, ctrlKey, metaKey }`
                let sc = item.get("shortcut")?;
                let k = sc.get("key")?.as_str()?;
                let mut parts = Vec::new();
                if sc.get("modKey").and_then(Value::as_bool).unwrap_or(false) {
                    parts.push("mod");
                }
                if sc.get("ctrlKey").and_then(Value::as_bool).unwrap_or(false) {
                    parts.push("ctrl");
                }
                if sc.get("altKey").and_then(Value::as_bool).unwrap_or(false) {
                    parts.push("alt");
                }
                if sc.get("shiftKey").and_then(Value::as_bool).unwrap_or(false) {
                    parts.push("shift");
                }
                if sc.get("metaKey").and_then(Value::as_bool).unwrap_or(false) {
                    parts.push("meta");
                }
                parts.push(if k == " " { "space" } else { k });
                Some(parts.join("+"))
            });
        let Some(key) = key else {
            continue;
        };
        let when = item
            .get("when")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        rules.push(KeybindingRule {
            key,
            command: command.to_owned(),
            when,
        });
    }
    rules
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerConfigStreamItem {
    Snapshot(ServerConfigSnapshot),
    SettingsUpdated {
        revision: u64,
        values: Map<String, Value>,
    },
    KeybindingsUpdated {
        keybindings: Vec<KeybindingRule>,
    },
    ProvidersUpdated {
        providers: Vec<ServerProviderInfo>,
    },
    Unknown,
}

impl ServerConfigStreamItem {
    pub fn from_value(value: &Value) -> Self {
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "snapshot" => {
                let cfg = value.get("config").unwrap_or(value);
                Self::Snapshot(ServerConfigSnapshot::from_value(cfg))
            }
            "settingsUpdated" => {
                let settings = value
                    .get("payload")
                    .and_then(|p| p.get("settings"))
                    .or_else(|| value.get("settings"))
                    .unwrap_or(&Value::Null);
                let (revision, values) = parse_client_preferences_from_settings(settings);
                Self::SettingsUpdated { revision, values }
            }
            "keybindingsUpdated" => {
                let kb_val = value
                    .get("payload")
                    .and_then(|p| p.get("keybindings"))
                    .or_else(|| value.get("keybindings"));
                Self::KeybindingsUpdated {
                    keybindings: parse_keybinding_rules(kb_val),
                }
            }
            "providerStatuses" => {
                let payload = value.get("payload").unwrap_or(value);
                let info = ServerEnvironmentInfo::from_config_value(payload);
                Self::ProvidersUpdated {
                    providers: info.providers,
                }
            }
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRefEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_remote: bool,
    #[serde(default)]
    pub worktree_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsWorktreeEntry {
    pub path: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub is_main: bool,
}

pub fn parse_vcs_refs_result(value: &Value) -> (Vec<VcsRefEntry>, Vec<VcsWorktreeEntry>) {
    let mut refs = Vec::new();
    let mut worktrees = Vec::new();
    if let Some(arr) = value.get("refs").and_then(Value::as_array) {
        for item in arr {
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let current = item
                .get("current")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_default = item
                .get("isDefault")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_remote = item
                .get("isRemote")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let worktree_path = item
                .get("worktreePath")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            if let Some(wt_path) = &worktree_path {
                worktrees.push(VcsWorktreeEntry {
                    path: wt_path.clone(),
                    branch: Some(name.to_owned()),
                    is_main: is_default && current,
                });
            }
            refs.push(VcsRefEntry {
                name: name.to_owned(),
                current,
                is_default,
                is_remote,
                worktree_path,
            });
        }
    }
    (refs, worktrees)
}

pub fn parse_created_worktree(value: &Value) -> Option<VcsWorktreeEntry> {
    let wt = value.get("worktree").unwrap_or(value);
    let path = wt.get("path").and_then(Value::as_str)?.to_owned();
    let branch = wt
        .get("branch")
        .or_else(|| wt.get("refName"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    Some(VcsWorktreeEntry {
        path,
        branch,
        is_main: false,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoatMachineEntry {
    pub id: String,
    pub name: String,
    /// `"running"`, `"idle"`, `"working"`, `"sleeping"`, `"asleep"`, `"waking"`, `"stopped"`, `"error"`
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub hourly_label: Option<String>,
    #[serde(default)]
    pub project_count: usize,
    #[serde(default)]
    pub environment_id: Option<String>,
    #[serde(default)]
    pub latest_thread_id: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub keep_awake: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoatCostsSummary {
    pub today_label: String,
    pub month_label: String,
    pub starts_today: u32,
    pub starts_limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoatStreamEvent {
    Status {
        phase: String,
        error: Option<String>,
    },
    State {
        machines: Vec<BoatMachineEntry>,
        costs: Option<BoatCostsSummary>,
    },
    Unknown,
}

impl BoatStreamEvent {
    pub fn from_value(value: &Value) -> Self {
        let tag = value
            .get("_tag")
            .or_else(|| value.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match tag {
            "status" => {
                let status = value.get("status").unwrap_or(value);
                let phase = status
                    .get("phase")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned();
                let error = status
                    .get("error")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                Self::Status { phase, error }
            }
            "state" => {
                let state = value.get("state").unwrap_or(value);
                let size_hourly: std::collections::HashMap<String, f64> = state
                    .get("sizes")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|s| {
                                let id = s.get("id").and_then(Value::as_str)?.to_owned();
                                let hourly = s.get("hourly").and_then(Value::as_f64)?;
                                Some((id, hourly))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let costs = state.get("costs").and_then(|c| {
                    let today = c.get("today").and_then(Value::as_f64)?;
                    let month = c.get("month").and_then(Value::as_f64)?;
                    let starts_today =
                        c.get("startsToday").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let starts_limit =
                        c.get("startsLimit").and_then(Value::as_u64).unwrap_or(0) as u32;
                    Some(BoatCostsSummary {
                        today_label: format!("${today:.2}"),
                        month_label: format!("${month:.2}"),
                        starts_today,
                        starts_limit,
                    })
                });
                let machines = state
                    .get("machines")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                let id = m.get("id").and_then(Value::as_str)?.to_owned();
                                let name = m
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or(&id)
                                    .to_owned();
                                let status = m
                                    .get("status")
                                    .or_else(|| m.get("state"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown")
                                    .to_owned();
                                let size = m
                                    .get("size")
                                    .and_then(Value::as_str)
                                    .map(ToOwned::to_owned);
                                let hourly_label = size
                                    .as_deref()
                                    .and_then(|s| size_hourly.get(s).copied())
                                    .map(|h| format!("${h:.2}/hr"));
                                let detail = m
                                    .get("detail")
                                    .and_then(Value::as_str)
                                    .filter(|d| !d.trim().is_empty())
                                    .map(ToOwned::to_owned);
                                let project_count = m
                                    .get("projects")
                                    .and_then(Value::as_array)
                                    .map_or(0, Vec::len);
                                Some(BoatMachineEntry {
                                    id,
                                    name,
                                    status,
                                    provider: m
                                        .get("provider")
                                        .and_then(Value::as_str)
                                        .map(ToOwned::to_owned),
                                    region: m
                                        .get("region")
                                        .and_then(Value::as_str)
                                        .map(ToOwned::to_owned),
                                    size,
                                    detail,
                                    hourly_label,
                                    project_count,
                                    environment_id: m
                                        .get("environmentId")
                                        .and_then(Value::as_str)
                                        .map(ToOwned::to_owned),
                                    latest_thread_id: m
                                        .get("latestThreadId")
                                        .and_then(Value::as_str)
                                        .map(ToOwned::to_owned),
                                    url: m
                                        .get("url")
                                        .and_then(Value::as_str)
                                        .map(ToOwned::to_owned),
                                    keep_awake: m
                                        .get("keepAwake")
                                        .or_else(|| m.get("keepAwakeForever"))
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Self::State { machines, costs }
            }
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskEntry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub schedule_label: String,
    #[serde(default)]
    pub next_run_at: Option<String>,
    #[serde(default)]
    pub last_run_at: Option<String>,
}

impl ScheduledTaskEntry {
    pub fn from_value(v: &Value) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_owned();
        let title = v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Scheduled task")
            .to_owned();
        let prompt = v
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let project_id = v
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let schedule_label = v
            .get("schedule")
            .map(|s| {
                if let Some(expr) = s
                    .get("cron")
                    .or_else(|| s.get("expression"))
                    .and_then(Value::as_str)
                {
                    expr.to_owned()
                } else if let Some(kind) = s.get("kind").and_then(Value::as_str) {
                    kind.to_owned()
                } else {
                    "Recurring".to_owned()
                }
            })
            .unwrap_or_else(|| "Recurring".to_owned());
        Some(Self {
            id,
            title,
            prompt,
            enabled,
            project_id,
            schedule_label,
            next_run_at: v
                .get("nextRunAt")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            last_run_at: v
                .get("lastRunAt")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduledTaskStreamEvent {
    Snapshot(Vec<ScheduledTaskEntry>),
    Upserted(ScheduledTaskEntry),
    Deleted(String),
    Unknown,
}

impl ScheduledTaskStreamEvent {
    pub fn from_value(v: &Value) -> Self {
        let kind = v
            .get("type")
            .or_else(|| v.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "snapshot" => {
                let tasks = v
                    .get("tasks")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(ScheduledTaskEntry::from_value)
                            .collect()
                    })
                    .unwrap_or_default();
                Self::Snapshot(tasks)
            }
            "upserted" | "updated" | "created" => v
                .get("task")
                .and_then(ScheduledTaskEntry::from_value)
                .map(Self::Upserted)
                .unwrap_or(Self::Unknown),
            "deleted" | "removed" => v
                .get("taskId")
                .or_else(|| v.get("id"))
                .and_then(Value::as_str)
                .map(|id| Self::Deleted(id.to_owned()))
                .unwrap_or(Self::Unknown),
            _ => Self::Unknown,
        }
    }
}

// ---------------------------------------------------------------------------
// P06 RPC Payload Builders
// ---------------------------------------------------------------------------

pub fn build_update_client_preferences_payload(
    writer_id: &str,
    sequence: u64,
    changes: &Map<String, Value>,
    initialize: Option<&Map<String, Value>>,
) -> Value {
    let mut write_obj = Map::new();
    write_obj.insert("writerId".to_owned(), json!(writer_id));
    write_obj.insert("sequence".to_owned(), json!(sequence.max(1)));
    write_obj.insert("changes".to_owned(), Value::Object(changes.clone()));
    if let Some(init) = initialize {
        write_obj.insert("initialize".to_owned(), Value::Object(init.clone()));
    }
    json!({
        "patch": {
            "writeClientPreferences": Value::Object(write_obj)
        }
    })
}

pub fn build_upsert_keybinding_payload(
    rule: &KeybindingRule,
    replace: Option<&KeybindingRule>,
) -> Value {
    let mut map = Map::new();
    map.insert("key".to_owned(), json!(rule.key));
    map.insert("command".to_owned(), json!(rule.command));
    if let Some(when) = &rule.when {
        map.insert("when".to_owned(), json!(when));
    }
    if let Some(rep) = replace {
        let mut r = Map::new();
        r.insert("key".to_owned(), json!(rep.key));
        r.insert("command".to_owned(), json!(rep.command));
        if let Some(when) = &rep.when {
            r.insert("when".to_owned(), json!(when));
        }
        map.insert("replace".to_owned(), Value::Object(r));
    }
    Value::Object(map)
}

pub fn build_remove_keybinding_payload(rule: &KeybindingRule) -> Value {
    let mut map = Map::new();
    map.insert("key".to_owned(), json!(rule.key));
    map.insert("command".to_owned(), json!(rule.command));
    if let Some(when) = &rule.when {
        map.insert("when".to_owned(), json!(when));
    }
    Value::Object(map)
}

pub fn build_project_create_payload(
    command_id: &str,
    project_id: &str,
    workspace_root: &str,
    title: &str,
) -> Value {
    json!({
        "type": "project.create",
        "commandId": command_id,
        "projectId": project_id,
        "workspaceRoot": workspace_root,
        "title": title
    })
}

pub fn build_project_delete_payload(command_id: &str, project_id: &str) -> Value {
    json!({
        "type": "project.delete",
        "commandId": command_id,
        "projectId": project_id
    })
}

pub fn build_thread_create_command(
    command_id: &str,
    thread_id: &str,
    project_id: &str,
    title: &str,
    worktree_path: Option<&str>,
    branch: Option<&str>,
    creation_source: &str,
) -> Value {
    let mut map = Map::new();
    map.insert("type".to_owned(), json!("thread.create"));
    map.insert("commandId".to_owned(), json!(command_id));
    map.insert("threadId".to_owned(), json!(thread_id));
    map.insert("projectId".to_owned(), json!(project_id));
    map.insert("title".to_owned(), json!(title));
    map.insert("createdBy".to_owned(), json!("user"));
    map.insert("creationSource".to_owned(), json!(creation_source));
    if let Some(wt) = worktree_path.filter(|s| !s.is_empty()) {
        map.insert("worktreePath".to_owned(), json!(wt));
    }
    if let Some(br) = branch.filter(|s| !s.is_empty()) {
        map.insert("branch".to_owned(), json!(br));
    }
    Value::Object(map)
}

pub fn build_thread_triage_command(command_id: &str, thread_id: &str, command_type: &str) -> Value {
    json!({
        "type": command_type,
        "commandId": command_id,
        "threadId": thread_id
    })
}

pub fn build_vcs_list_refs_payload(cwd: &str) -> Value {
    json!({ "cwd": cwd })
}

pub fn build_vcs_create_worktree_payload(
    cwd: &str,
    ref_name: &str,
    new_ref_name: Option<&str>,
    base_ref_name: Option<&str>,
) -> Value {
    let mut map = Map::new();
    map.insert("cwd".to_owned(), json!(cwd));
    map.insert("refName".to_owned(), json!(ref_name));
    if let Some(new_ref) = new_ref_name.filter(|s| !s.is_empty()) {
        map.insert("newRefName".to_owned(), json!(new_ref));
    }
    if let Some(base_ref) = base_ref_name.filter(|s| !s.is_empty()) {
        map.insert("baseRefName".to_owned(), json!(base_ref));
    }
    // Sail requires explicit `path: null` for managed worktree folder creation.
    map.insert("path".to_owned(), Value::Null);
    Value::Object(map)
}

pub fn build_vcs_remove_worktree_payload(cwd: &str, path: &str, force: bool) -> Value {
    json!({
        "cwd": cwd,
        "path": path,
        "force": force
    })
}

pub fn build_boats_invoke_payload(command: &str, args: Option<Value>) -> Value {
    let mut map = Map::new();
    map.insert("command".to_owned(), json!(command));
    if let Some(args) = args {
        map.insert("args".to_owned(), args);
    }
    Value::Object(map)
}

pub fn build_scheduled_task_set_enabled_payload(task_id: &str, enabled: bool) -> Value {
    json!({
        "taskId": task_id,
        "enabled": enabled
    })
}

pub fn build_scheduled_task_run_now_payload(task_id: &str) -> Value {
    json!({ "taskId": task_id })
}

pub fn build_scheduled_task_delete_payload(task_id: &str) -> Value {
    json!({ "taskId": task_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_p06_wire_payloads() {
        let mut changes = Map::new();
        changes.insert("timestampFormat".to_owned(), json!("24-hour"));
        let payload = build_update_client_preferences_payload(
            "00000000-0000-4000-8000-000000000001",
            3,
            &changes,
            None,
        );
        assert_eq!(
            payload["patch"]["writeClientPreferences"]["sequence"],
            json!(3)
        );
        assert_eq!(
            payload["patch"]["writeClientPreferences"]["changes"]["timestampFormat"],
            json!("24-hour")
        );

        let wt =
            build_vcs_create_worktree_payload("/tmp/repo", "main", Some("t3/disposable-1"), None);
        assert_eq!(wt["path"], Value::Null);
        assert_eq!(wt["newRefName"], json!("t3/disposable-1"));

        let stream_item = ServerConfigStreamItem::from_value(&json!({
            "version": 1,
            "type": "settingsUpdated",
            "payload": {
                "settings": {
                    "clientPreferences": {
                        "revision": 7,
                        "values": {
                            "timestampFormat": "24-hour",
                            "wordWrap": true
                        }
                    }
                }
            }
        }));
        match stream_item {
            ServerConfigStreamItem::SettingsUpdated { revision, values } => {
                assert_eq!(revision, 7);
                assert_eq!(values.get("timestampFormat"), Some(&json!("24-hour")));
            }
            other => panic!("unexpected item: {other:?}"),
        }
    }
}
