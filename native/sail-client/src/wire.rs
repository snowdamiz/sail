//! Typed Sail Orchestration Protocol v2 wire framing, auth payloads, and commands.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Overwrites a String's UTF-8 buffer with zeroes using volatile writes and a compiler fence
/// so dead-store elimination cannot elide secret wiping in release builds.
pub fn zeroize_string(s: &mut String) {
    // SAFETY: Overwriting every byte with 0x00 keeps valid UTF-8 before `.clear()`.
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    s.clear();
}

/// Recursively overwrites every `Value::String` inside a JSON value with volatile zeroes.
pub fn zeroize_json_value(value: &mut Value) {
    match value {
        Value::String(s) => zeroize_string(s),
        Value::Array(arr) => {
            for item in arr {
                zeroize_json_value(item);
            }
        }
        Value::Object(map) => {
            for val in map.values_mut() {
                zeroize_json_value(val);
            }
        }
        _ => {}
    }
}

pub const ORCHESTRATION_PROTOCOL_VERSION: u32 = 2;
pub const ORCHESTRATION_PROTOCOL_QUERY_PARAM: &str = "orchestrationProtocol";
pub const ORCHESTRATION_PROTOCOL_HEADER: &str = "x-t3-orchestration-protocol";

pub const WS_RPC_PATH: &str = "/ws";
pub const WS_TICKET_RPC_PATH: &str = "/api/auth/websocket-ticket/rpc";
pub const WS_TICKET_LEGACY_PATH: &str = "/api/auth/websocket-ticket";
pub const AUTH_SESSION_PATH: &str = "/api/auth/session";
pub const AUTH_BROWSER_SESSION_PATH: &str = "/api/auth/browser-session";
pub const OAUTH_TOKEN_PATH: &str = "/oauth/token";
pub const SHELL_HTTP_PATH: &str = "/api/orchestration/shell";

pub const AUTH_TOKEN_EXCHANGE_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
pub const AUTH_ENVIRONMENT_BOOTSTRAP_TOKEN_TYPE: &str =
    "urn:t3:params:oauth:token-type:environment-bootstrap";
pub const AUTH_ACCESS_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:access_token";

pub const SCOPE_ORCHESTRATION_READ: &str = "orchestration:read";
pub const SCOPE_ORCHESTRATION_OPERATE: &str = "orchestration:operate";

pub const METHOD_SERVER_GET_CONFIG: &str = "server.getConfig";
pub const METHOD_SUBSCRIBE_SHELL: &str = "orchestration.subscribeShell";
pub const METHOD_SUBSCRIBE_THREAD: &str = "orchestration.subscribeThread";
pub const METHOD_GET_THREAD_TITLES: &str = "orchestration.getThreadTitles";
pub const METHOD_DISPATCH_COMMAND: &str = "orchestration.dispatchCommand";
pub const METHOD_GET_TURN_ITEM: &str = "orchestration.getTurnItem";
pub const METHOD_FORCE_STOP_THREAD: &str = "orchestration.forceStopThread";
pub const METHOD_PROJECTS_SEARCH_ENTRIES: &str = "projects.searchEntries";
pub const METHOD_ATTACHMENTS_CREATE_UPLOAD_URL: &str = "attachments.createUploadUrl";
pub const METHOD_ATTACHMENTS_DELETE: &str = "attachments.delete";
pub const METHOD_SECRETS_ANSWER_REQUEST: &str = "secrets.answerRequest";

// ---------------------------------------------------------------------------
// Effect RPC WebSocket framing (matching native/sail-boat/src/proxy/upstream.rs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "_tag")]
pub enum ClientFrame {
    Request {
        id: String,
        tag: String,
        payload: Value,
        #[serde(default)]
        headers: Vec<(String, String)>,
    },
    Ack {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    Interrupt {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    Ping,
}

impl ClientFrame {
    pub fn request(id: impl Into<String>, tag: impl Into<String>, payload: Value) -> Self {
        Self::Request {
            id: id.into(),
            tag: tag.into(),
            payload,
            headers: Vec::new(),
        }
    }

    pub fn ack(request_id: impl Into<String>) -> Self {
        Self::Ack {
            request_id: request_id.into(),
        }
    }

    pub fn interrupt(request_id: impl Into<String>) -> Self {
        Self::Interrupt {
            request_id: request_id.into(),
        }
    }

    pub fn to_json_text(&self) -> String {
        serde_json::to_string(self).expect("ClientFrame serialization is infallible")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServerFrame {
    Pong,
    Chunk {
        request_id: String,
        values: Vec<Value>,
    },
    Exit {
        request_id: String,
        exit: RpcExit,
    },
    Defect {
        defect: Value,
    },
    Unknown(Value),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "_tag")]
pub enum RpcExit {
    Success { value: Value },
    Failure { cause: Vec<RpcCause> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "_tag")]
pub enum RpcCause {
    Fail {
        error: Value,
    },
    Interrupt {
        #[serde(rename = "fiberId", default)]
        fiber_id: Value,
    },
    Die {
        defect: Value,
    },
    #[serde(other)]
    Unknown,
}

/// Normalize Effect RPC request IDs that may be encoded as JSON string or integer.
pub fn id_key(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Decode one WebSocket text message into one or more Effect RPC server frames.
/// Effect RPC may batch multiple frames in a single JSON array or send a single object.
pub fn decode_server_frames(text: &str) -> Result<Vec<ServerFrame>, serde_json::Error> {
    let parsed: Value = serde_json::from_str(text)?;
    let items = match parsed {
        Value::Array(items) => items,
        single => vec![single],
    };
    let mut frames = Vec::with_capacity(items.len());
    for item in items {
        frames.push(parse_server_frame(item)?);
    }
    Ok(frames)
}

fn parse_server_frame(value: Value) -> Result<ServerFrame, serde_json::Error> {
    let Some(tag) = value.get("_tag").and_then(Value::as_str) else {
        return Ok(ServerFrame::Unknown(value));
    };
    match tag {
        "Pong" => Ok(ServerFrame::Pong),
        "Chunk" => {
            let request_id = value.get("requestId").map(id_key).unwrap_or_default();
            let values = value
                .get("values")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(ServerFrame::Chunk { request_id, values })
        }
        "Exit" => {
            let request_id = value.get("requestId").map(id_key).unwrap_or_default();
            let exit_val = value.get("exit").cloned().unwrap_or(Value::Null);
            let exit: RpcExit = serde_json::from_value(exit_val)?;
            Ok(ServerFrame::Exit { request_id, exit })
        }
        "Defect" => Ok(ServerFrame::Defect {
            defect: value.get("defect").cloned().unwrap_or(Value::Null),
        }),
        _ => Ok(ServerFrame::Unknown(value)),
    }
}

// ---------------------------------------------------------------------------
// Typed failures
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcFailure {
    EnvironmentAuthorization {
        message: String,
        required_scope: Option<String>,
        required_permission: Option<String>,
    },
    GetThreadProjection {
        thread_id: String,
        message: String,
        not_found: bool,
    },
    DispatchCommand {
        command_id: String,
        command_type: String,
        message: String,
        retryable: bool,
        detail: Option<String>,
    },
    ProtocolIncompatible {
        message: String,
        required_version: u32,
    },
    Interrupted,
    Other {
        tag: Option<String>,
        message: String,
    },
}

impl RpcFailure {
    pub fn from_exit(exit: &RpcExit) -> Option<Self> {
        let RpcExit::Failure { cause } = exit else {
            return None;
        };
        for entry in cause {
            match entry {
                RpcCause::Interrupt { .. } => return Some(Self::Interrupted),
                RpcCause::Fail { error } => return Some(Self::from_error_value(error)),
                RpcCause::Die { defect } => {
                    let message = defect
                        .as_str()
                        .map(ToOwned::to_owned)
                        .or_else(|| {
                            defect
                                .get("message")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned)
                        })
                        .unwrap_or_else(|| defect.to_string());
                    return Some(Self::Other {
                        tag: Some("Die".to_owned()),
                        message,
                    });
                }
                RpcCause::Unknown => {}
            }
        }
        Some(Self::Other {
            tag: None,
            message: "The request failed.".to_owned(),
        })
    }

    pub fn from_error_value(error: &Value) -> Self {
        let tag = error.get("_tag").and_then(Value::as_str);
        match tag {
            Some("EnvironmentAuthorizationError") => Self::EnvironmentAuthorization {
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("This connection lacks the required permission.")
                    .to_owned(),
                required_scope: error
                    .get("requiredScope")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                required_permission: error
                    .get("requiredPermission")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            },
            Some("OrchestrationV2GetThreadProjectionError") => {
                let not_found = contains_error_name(error, "ProjectionStoreThreadNotFoundError");
                Self::GetThreadProjection {
                    thread_id: error
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    message: error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Failed to load thread projection.")
                        .to_owned(),
                    not_found,
                }
            }
            Some("OrchestrationV2DispatchCommandError") => Self::DispatchCommand {
                command_id: error
                    .get("commandId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                command_type: error
                    .get("commandType")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Failed to dispatch command.")
                    .to_owned(),
                retryable: error
                    .get("retryable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                detail: error
                    .get("detail")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            },
            other => {
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| error.get("detail").and_then(Value::as_str))
                    .or(other)
                    .unwrap_or("The request failed.")
                    .to_owned();
                Self::Other {
                    tag: other.map(ToOwned::to_owned),
                    message,
                }
            }
        }
    }

    pub fn from_http_status(status: u16, body: &str) -> Option<Self> {
        if status != 426 {
            return None;
        }
        let parsed: Value = serde_json::from_str(body).ok()?;
        if parsed.get("code").and_then(Value::as_str) != Some("orchestration_protocol_incompatible")
        {
            return None;
        }
        let message = parsed
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Update this client to one that supports orchestration protocol 2.")
            .to_owned();
        let required_version = parsed
            .get("orchestrationProtocolVersion")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(ORCHESTRATION_PROTOCOL_VERSION);
        Some(Self::ProtocolIncompatible {
            message,
            required_version,
        })
    }

    pub fn display_message(&self) -> String {
        match self {
            Self::EnvironmentAuthorization { message, .. } => message.clone(),
            Self::GetThreadProjection { message, .. } => message.clone(),
            Self::DispatchCommand {
                message, detail, ..
            } => detail.clone().unwrap_or_else(|| message.clone()),
            Self::ProtocolIncompatible { message, .. } => message.clone(),
            Self::Interrupted => "Request cancelled.".to_owned(),
            Self::Other { message, .. } => message.clone(),
        }
    }
}

fn contains_error_name(value: &Value, expected: &str) -> bool {
    if value.get("name").and_then(Value::as_str) == Some(expected) {
        return true;
    }
    if let Some(cause) = value.get("cause") {
        return contains_error_name(cause, expected);
    }
    false
}

// ---------------------------------------------------------------------------
// Auth & Pairing payloads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AuthSessionState {
    #[serde(default)]
    pub authenticated: bool,
    #[serde(rename = "sessionMethod", default)]
    pub session_method: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub permissions: Option<Vec<String>>,
    #[serde(rename = "expiresAt", default)]
    pub expires_at: Option<String>,
}

impl AuthSessionState {
    /// Mirrors `sessionGrantsScope` in `packages/contracts/src/auth.ts`.
    pub fn grants_scope(&self, scope: &str) -> bool {
        if !self.authenticated {
            return false;
        }
        if let Some(permissions) = &self.permissions {
            return permissions.iter().any(|entry| entry == scope);
        }
        self.scopes.iter().any(|entry| entry == scope)
    }

    pub fn can_read(&self) -> bool {
        self.grants_scope(SCOPE_ORCHESTRATION_READ)
    }

    pub fn can_operate(&self) -> bool {
        self.grants_scope(SCOPE_ORCHESTRATION_OPERATE)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSessionRequest {
    pub credential: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenExchangeRequest {
    pub grant_type: String,
    pub subject_token: String,
    pub subject_token_type: String,
    pub requested_token_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_device_type: Option<String>,
}

impl TokenExchangeRequest {
    pub fn bootstrap(credential: impl Into<String>, scopes: Option<&[String]>) -> Self {
        Self {
            grant_type: AUTH_TOKEN_EXCHANGE_GRANT_TYPE.to_owned(),
            subject_token: credential.into(),
            subject_token_type: AUTH_ENVIRONMENT_BOOTSTRAP_TOKEN_TYPE.to_owned(),
            requested_token_type: AUTH_ACCESS_TOKEN_TYPE.to_owned(),
            scope: scopes.filter(|s| !s.is_empty()).map(|s| s.join(" ")),
            client_label: Some("Sail GPUI".to_owned()),
            client_device_type: Some("desktop".to_owned()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenExchangeResponse {
    pub access_token: String,
    #[serde(default)]
    pub token_type: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSocketTicketResponse {
    pub ticket: String,
    #[serde(rename = "expiresAt")]
    pub expires_at: String,
}

// ---------------------------------------------------------------------------
// Server environment & provider/model catalog
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerModelInfo {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProviderInfo {
    pub instance_id: String,
    pub driver: String,
    pub display_name: String,
    pub enabled: bool,
    pub models: Vec<ServerModelInfo>,
    pub supported_runtime_modes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerEnvironmentInfo {
    pub environment_id: Option<String>,
    pub label: Option<String>,
    pub supports_thread_stop: bool,
    pub supports_force_stop: bool,
    pub providers: Vec<ServerProviderInfo>,
}

impl ServerEnvironmentInfo {
    pub fn from_config_value(value: &Value) -> Self {
        let env = value.get("environment").unwrap_or(value);
        let environment_id = env
            .get("environmentId")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let label = env
            .get("label")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let caps = env.get("capabilities");
        let supports_thread_stop = caps
            .and_then(|c| c.get("threadStop"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let supports_force_stop = caps
            .and_then(|c| {
                c.get("threadForceStop")
                    .or_else(|| c.get("forceStopThread"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let mut providers = Vec::new();
        if let Some(arr) = value.get("providers").and_then(Value::as_array) {
            for p in arr {
                let Some(instance_id) = p.get("instanceId").and_then(Value::as_str) else {
                    continue;
                };
                let driver = p
                    .get("driver")
                    .and_then(Value::as_str)
                    .unwrap_or("custom")
                    .to_owned();
                let display_name = p
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or(instance_id)
                    .to_owned();
                let enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let models = p
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|m| {
                                let slug = m.get("slug").and_then(Value::as_str)?;
                                let name = m.get("name").and_then(Value::as_str).unwrap_or(slug);
                                Some(ServerModelInfo {
                                    slug: slug.to_owned(),
                                    name: name.to_owned(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let supported_runtime_modes = p
                    .get("supportedRuntimeModes")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(ToOwned::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                providers.push(ServerProviderInfo {
                    instance_id: instance_id.to_owned(),
                    driver,
                    display_name,
                    enabled,
                    models,
                    supported_runtime_modes,
                });
            }
        }

        Self {
            environment_id,
            label,
            supports_thread_stop,
            supports_force_stop,
            providers,
        }
    }
}

// ---------------------------------------------------------------------------
// Attachments & Project Search DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChatAttachment {
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub attachment_type: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(
        rename = "mimeType",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub mime_type: String,
    #[serde(
        rename = "sizeBytes",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentUploadUrlResult {
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    #[serde(rename = "relativeUrl")]
    pub relative_url: String,
    #[serde(rename = "expiresAt")]
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSearchEntry {
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub ignored: bool,
}

// ---------------------------------------------------------------------------
// Orchestration v2 Shell & Thread DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectShell {
    pub id: String,
    pub title: String,
    #[serde(rename = "workspaceRoot", default)]
    pub workspace_root: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSelection {
    #[serde(rename = "instanceId")]
    pub instance_id: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ThreadWorkspace {
    #[default]
    Unknown,
    Project,
    Worktree(String),
}

impl ThreadWorkspace {
    fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }
}

impl Serialize for ThreadWorkspace {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Worktree(path) => serializer.serialize_str(path),
            Self::Unknown | Self::Project => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for ThreadWorkspace {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            None => Ok(Self::Project),
            Some(path) if !path.trim().is_empty() => Ok(Self::Worktree(path)),
            Some(_) => Err(serde::de::Error::custom("worktreePath must not be empty")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ThreadShell {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(
        rename = "projectId",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub project_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(
        rename = "updatedAt",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub updated_at: String,
    #[serde(
        rename = "createdAt",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub created_at: String,
    #[serde(rename = "settledAt", default)]
    pub settled_at: Option<String>,
    #[serde(rename = "archivedAt", default)]
    pub archived_at: Option<String>,
    #[serde(rename = "deletedAt", default)]
    pub deleted_at: Option<String>,
    #[serde(rename = "modelSelection", default)]
    pub model_selection: Option<ModelSelection>,
    #[serde(rename = "runtimeMode", default)]
    pub runtime_mode: Option<String>,
    #[serde(rename = "interactionMode", default)]
    pub interaction_mode: Option<String>,
    #[serde(rename = "forkedFrom", default)]
    pub forked_from: Option<Value>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(
        rename = "worktreePath",
        default,
        skip_serializing_if = "ThreadWorkspace::is_unknown"
    )]
    pub workspace: ThreadWorkspace,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(rename = "latestRunCompletedAt", default)]
    pub latest_run_completed_at: Option<String>,
    #[serde(rename = "lastVisitedAt", default)]
    pub last_visited_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ShellSnapshot {
    #[serde(rename = "schemaVersion", default)]
    pub schema_version: u32,
    #[serde(rename = "snapshotSequence", default)]
    pub snapshot_sequence: u64,
    #[serde(default)]
    pub projects: Vec<ProjectShell>,
    #[serde(default)]
    pub threads: Vec<ThreadShell>,
    #[serde(rename = "archivedThreads", default)]
    pub archived_threads: Vec<ThreadShell>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ShellStreamItem {
    #[serde(rename = "synchronized")]
    Synchronized,
    #[serde(rename = "snapshot-required")]
    SnapshotRequired,
    #[serde(rename = "snapshot")]
    Snapshot {
        snapshot: ShellSnapshot,
        #[serde(rename = "resolvedRepositoryIdentityRoots", default)]
        resolved_repository_identity_roots: Option<Vec<String>>,
    },
    #[serde(rename = "project.updated")]
    ProjectUpdated {
        sequence: u64,
        project: ProjectShell,
    },
    #[serde(rename = "project.removed")]
    ProjectRemoved {
        sequence: u64,
        #[serde(rename = "projectId")]
        project_id: String,
    },
    #[serde(rename = "thread.updated")]
    ThreadUpdated {
        sequence: u64,
        location: String,
        thread: Box<ThreadShell>,
    },
    #[serde(rename = "thread.removed")]
    ThreadRemoved {
        sequence: u64,
        location: String,
        #[serde(rename = "threadId")]
        thread_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ConversationMessage {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub role: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub text: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub streaming: bool,
    #[serde(rename = "runId", default)]
    pub run_id: Option<String>,
    #[serde(rename = "createdAt", default)]
    pub created_at: Option<String>,
    #[serde(rename = "startedAt", default)]
    pub started_at: Option<String>,
    #[serde(rename = "completedAt", default)]
    pub completed_at: Option<String>,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub attachments: Vec<ChatAttachment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OrchestrationRun {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(
        rename = "threadId",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub thread_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ordinal: u64,
    #[serde(rename = "userMessageId", default)]
    pub user_message_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(rename = "createdAt", default)]
    pub created_at: Option<String>,
    #[serde(rename = "startedAt", default)]
    pub started_at: Option<String>,
    #[serde(rename = "completedAt", default)]
    pub completed_at: Option<String>,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<String>,
    #[serde(rename = "queuePosition", default)]
    pub queue_position: Option<u64>,
    #[serde(rename = "queueHeld", default)]
    pub queue_held: Option<bool>,
    #[serde(rename = "modelSelection", default)]
    pub model_selection: Option<ModelSelection>,
}

impl OrchestrationRun {
    pub fn is_active(&self) -> bool {
        matches!(
            self.status.as_str(),
            "preparing" | "starting" | "running" | "waiting"
        )
    }

    pub fn is_queued(&self) -> bool {
        self.status == "queued"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RuntimeRequest {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub answers: Option<Value>,
    #[serde(rename = "createdAt", default)]
    pub created_at: Option<String>,
    #[serde(rename = "resolvedAt", default)]
    pub resolved_at: Option<String>,
}

impl RuntimeRequest {
    pub fn is_pending(&self) -> bool {
        self.status == "pending"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UserInputOption {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub label: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub description: String,
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UserInputQuestion {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub header: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub question: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub options: Vec<UserInputOption>,
    #[serde(
        rename = "multiSelect",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub multi_select: bool,
    #[serde(rename = "allowCustomAnswer", default)]
    pub allow_custom_answer: Option<bool>,
    #[serde(rename = "initialAnswer", default)]
    pub initial_answer: Option<String>,
    #[serde(default)]
    pub required: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ApprovalOption {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub decision: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub label: String,
    #[serde(default)]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SecretRequestField {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub label: String,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub secret: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PlanStep {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(
        rename = "text",
        alias = "step",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub step: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FileSearchResult {
    #[serde(
        rename = "fileName",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub file_name: String,
    #[serde(default)]
    pub line: Option<u64>,
    #[serde(default)]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WebSearchResult {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeDetail {
    pub operation: String,
    pub path: String,
    #[serde(default)]
    pub old_path: Option<String>,
    #[serde(default)]
    pub file_type: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TurnItem {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub id: String,
    #[serde(
        rename = "threadId",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub thread_id: String,
    #[serde(rename = "runId", default)]
    pub run_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ordinal: u64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub status: String,
    #[serde(rename = "createdAt", default)]
    pub created_at: Option<String>,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<String>,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub item_type: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(rename = "messageId", default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(
        rename = "textOmitted",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub text_omitted: bool,
    #[serde(default)]
    pub streaming: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub attachments: Vec<ChatAttachment>,
    // Proposed plan / todo list
    #[serde(default)]
    pub markdown: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub steps: Vec<PlanStep>,
    #[serde(default)]
    pub explanation: Option<String>,
    // Command execution / dynamic tool
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub output: Option<Value>,
    #[serde(
        rename = "outputOmitted",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub output_omitted: bool,
    #[serde(rename = "exitCode", default)]
    pub exit_code: Option<i64>,
    #[serde(rename = "toolName", default)]
    pub tool_name: Option<String>,
    // File change
    #[serde(rename = "fileName", default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub additions: Option<u64>,
    #[serde(default)]
    pub deletions: Option<u64>,
    #[serde(rename = "diffStr", default)]
    pub diff_str: Option<String>,
    #[serde(rename = "oldStr", default)]
    pub old_str: Option<String>,
    #[serde(rename = "newStr", default)]
    pub new_str: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub changes: Vec<FileChangeDetail>,
    // Search
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub patterns: Vec<String>,
    #[serde(default)]
    pub results: Option<Value>,
    // Approval / user input request
    #[serde(rename = "requestId", default)]
    pub request_id: Option<String>,
    #[serde(rename = "requestKind", default)]
    pub request_kind: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub options: Vec<ApprovalOption>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub questions: Vec<UserInputQuestion>,
    // Secret request (NEVER contains secret values — only metadata & status)
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub fields: Vec<SecretRequestField>,
    #[serde(rename = "secretStatus", default)]
    pub secret_status: Option<String>,
    // System notice / interrupt / error / fork / compaction
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(rename = "unresponsiveAt", default)]
    pub unresponsive_at: Option<String>,
    #[serde(default)]
    pub failure: Option<Value>,
    #[serde(rename = "targetThreadId", default)]
    pub target_thread_id: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
}

impl TurnItem {
    pub fn command_input_text(&self) -> Option<String> {
        match self.input.as_ref()? {
            Value::String(s) => Some(s.clone()),
            other => {
                Some(serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()))
            }
        }
    }

    pub fn command_output_text(&self) -> Option<String> {
        match self.output.as_ref()? {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => {
                Some(serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()))
            }
        }
    }

    pub fn failure_message(&self) -> Option<String> {
        let f = self.failure.as_ref()?;
        f.get("message")
            .and_then(Value::as_str)
            .or_else(|| f.get("detail").and_then(Value::as_str))
            .map(ToOwned::to_owned)
    }

    pub fn file_search_results(&self) -> Vec<FileSearchResult> {
        self.results
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }

    pub fn web_search_results(&self) -> Vec<WebSearchResult> {
        self.results
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisibleTurnItem {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub position: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub visibility: String,
    #[serde(
        rename = "sourceThreadId",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub source_thread_id: String,
    #[serde(
        rename = "sourceItemId",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub source_item_id: String,
    pub item: TurnItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ThreadProjection {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub thread: ThreadShell,
    #[serde(
        rename = "updatedAt",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub updated_at: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub messages: Vec<ConversationMessage>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub runs: Vec<OrchestrationRun>,
    #[serde(
        rename = "runtimeRequests",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub runtime_requests: Vec<RuntimeRequest>,
    #[serde(
        rename = "turnItems",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub turn_items: Vec<TurnItem>,
    #[serde(
        rename = "visibleTurnItems",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub visible_turn_items: Vec<VisibleTurnItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomainEvent {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "runId", default)]
    pub run_id: Option<String>,
    #[serde(rename = "occurredAt", default)]
    pub occurred_at: String,
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ThreadStreamItem {
    Synchronized,
    Snapshot {
        snapshot_sequence: u64,
        projection: Box<ThreadProjection>,
        history_cursor: Option<String>,
        has_more_history: bool,
    },
    Event {
        sequence: u64,
        event: DomainEvent,
    },
    UnknownEvent {
        sequence: u64,
        event_type: String,
    },
}

impl ThreadStreamItem {
    pub fn from_value(value: Value) -> Result<Self, serde_json::Error> {
        let kind = value
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match kind {
            "synchronized" => Ok(Self::Synchronized),
            "snapshot" => {
                let snapshot_sequence = value
                    .get("snapshotSequence")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let projection_val = value.get("projection").cloned().unwrap_or(Value::Null);
                let projection: ThreadProjection = serde_json::from_value(projection_val)?;
                let history_cursor = value
                    .get("historyCursor")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                let has_more_history = value
                    .get("hasMoreHistory")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Ok(Self::Snapshot {
                    snapshot_sequence,
                    projection: Box::new(projection),
                    history_cursor,
                    has_more_history,
                })
            }
            "event" => {
                let sequence = value.get("sequence").and_then(Value::as_u64).unwrap_or(0);
                let event_val = value.get("event").cloned().unwrap_or(Value::Null);
                match serde_json::from_value::<DomainEvent>(event_val.clone()) {
                    Ok(event) => Ok(Self::Event { sequence, event }),
                    Err(_) => {
                        let event_type = event_val
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned();
                        Ok(Self::UnknownEvent {
                            sequence,
                            event_type,
                        })
                    }
                }
            }
            "unknown-event" => {
                let sequence = value.get("sequence").and_then(Value::as_u64).unwrap_or(0);
                let event_type = value
                    .get("eventType")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned();
                Ok(Self::UnknownEvent {
                    sequence,
                    event_type,
                })
            }
            _ => {
                let sequence = value.get("sequence").and_then(Value::as_u64).unwrap_or(0);
                Ok(Self::UnknownEvent {
                    sequence,
                    event_type: kind.to_owned(),
                })
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Subscription & Command payload builders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchMode {
    StartImmediately,
    QueueAfterActive,
    SteerActive { target_run_id: String },
    RestartActive { target_run_id: String },
}

impl DispatchMode {
    pub fn to_json(&self) -> Value {
        match self {
            Self::StartImmediately => json!({ "type": "start_immediately" }),
            Self::QueueAfterActive => json!({ "type": "queue_after_active" }),
            Self::SteerActive { target_run_id } => json!({
                "type": "steer_active",
                "targetRunId": target_run_id,
            }),
            Self::RestartActive { target_run_id } => json!({
                "type": "restart_active",
                "targetRunId": target_run_id,
            }),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum SecretAnswer {
    SaveSingle { secret: String },
    SaveFields { values: HashMap<String, String> },
    Decline,
}

impl std::fmt::Debug for SecretAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SaveSingle { .. } => f
                .debug_struct("SaveSingle")
                .field("secret", &"<redacted>")
                .finish(),
            Self::SaveFields { values } => f
                .debug_struct("SaveFields")
                .field("field_count", &values.len())
                .finish(),
            Self::Decline => f.write_str("Decline"),
        }
    }
}

impl Drop for SecretAnswer {
    fn drop(&mut self) {
        match self {
            Self::SaveSingle { secret } => zeroize_string(secret),
            Self::SaveFields { values } => {
                for val in values.values_mut() {
                    zeroize_string(val);
                }
                values.clear();
            }
            Self::Decline => {}
        }
    }
}

impl SecretAnswer {
    pub fn to_json(&self) -> Value {
        match self {
            Self::SaveSingle { secret } => json!({
                "type": "save",
                "secret": secret,
            }),
            Self::SaveFields { values } => json!({
                "type": "save",
                "values": values,
            }),
            Self::Decline => json!({ "type": "decline" }),
        }
    }
}

pub fn subscribe_shell_payload(after_sequence: Option<u64>, http_snapshot_fallback: bool) -> Value {
    let mut map = serde_json::Map::new();
    if let Some(seq) = after_sequence {
        map.insert("afterSequence".to_owned(), json!(seq));
    }
    if http_snapshot_fallback {
        map.insert("httpSnapshotFallback".to_owned(), json!(true));
    }
    map.insert("requestCompletionMarker".to_owned(), json!(true));
    Value::Object(map)
}

pub fn subscribe_thread_payload(thread_id: &str, after_sequence: Option<u64>) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("threadId".to_owned(), json!(thread_id));
    if let Some(seq) = after_sequence {
        map.insert("afterSequence".to_owned(), json!(seq));
    }
    map.insert("requestCompletionMarker".to_owned(), json!(true));
    map.insert("acceptBoundedSnapshot".to_owned(), json!(true));
    Value::Object(map)
}

pub fn build_message_dispatch_command(
    command_id: &str,
    thread_id: &str,
    message_id: &str,
    text: &str,
    creation_source: &str,
) -> Value {
    build_message_dispatch_command_full(
        command_id,
        thread_id,
        message_id,
        text,
        creation_source,
        &[],
        None,
        &DispatchMode::StartImmediately,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_message_dispatch_command_full(
    command_id: &str,
    thread_id: &str,
    message_id: &str,
    text: &str,
    creation_source: &str,
    attachments: &[ChatAttachment],
    model_selection: Option<&ModelSelection>,
    dispatch_mode: &DispatchMode,
    manual_continuation_of_run_id: Option<&str>,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("type".to_owned(), json!("message.dispatch"));
    map.insert("commandId".to_owned(), json!(command_id));
    map.insert("threadId".to_owned(), json!(thread_id));
    map.insert("createdBy".to_owned(), json!("user"));
    map.insert("creationSource".to_owned(), json!(creation_source));
    map.insert("messageId".to_owned(), json!(message_id));
    map.insert("text".to_owned(), json!(text));
    map.insert("attachments".to_owned(), json!(attachments));
    map.insert("dispatchMode".to_owned(), dispatch_mode.to_json());
    if let Some(model) = model_selection {
        map.insert("modelSelection".to_owned(), json!(model));
    }
    if let Some(run_id) = manual_continuation_of_run_id {
        map.insert("manualContinuationOfRunId".to_owned(), json!(run_id));
    }
    Value::Object(map)
}

pub fn build_thread_stop_command(command_id: &str, thread_id: &str) -> Value {
    json!({
        "type": "thread.stop",
        "commandId": command_id,
        "threadId": thread_id
    })
}

pub fn build_run_interrupt_command(command_id: &str, thread_id: &str, run_id: &str) -> Value {
    json!({
        "type": "run.interrupt",
        "commandId": command_id,
        "threadId": thread_id,
        "runId": run_id,
        "holdQueue": true
    })
}

pub fn build_queued_run_edit_command(
    command_id: &str,
    thread_id: &str,
    run_id: &str,
    text: &str,
    attachments: Option<&[ChatAttachment]>,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("type".to_owned(), json!("queued-run.edit"));
    map.insert("commandId".to_owned(), json!(command_id));
    map.insert("threadId".to_owned(), json!(thread_id));
    map.insert("runId".to_owned(), json!(run_id));
    map.insert("text".to_owned(), json!(text));
    if let Some(atts) = attachments {
        map.insert("attachments".to_owned(), json!(atts));
    }
    Value::Object(map)
}

pub fn build_queued_run_cancel_command(command_id: &str, thread_id: &str, run_id: &str) -> Value {
    json!({
        "type": "queued-run.cancel",
        "commandId": command_id,
        "threadId": thread_id,
        "runId": run_id
    })
}

pub fn build_queued_run_start_command(command_id: &str, thread_id: &str, run_id: &str) -> Value {
    json!({
        "type": "queued-run.start",
        "commandId": command_id,
        "threadId": thread_id,
        "runId": run_id
    })
}

pub fn build_queued_promote_to_steer_command(
    command_id: &str,
    thread_id: &str,
    queued_run_id: &str,
    target_run_id: &str,
) -> Value {
    json!({
        "type": "queued-message.promote-to-steer",
        "commandId": command_id,
        "threadId": thread_id,
        "queuedRunId": queued_run_id,
        "targetRunId": target_run_id
    })
}

pub fn build_queue_resume_command(command_id: &str, thread_id: &str) -> Value {
    json!({
        "type": "queue.resume",
        "commandId": command_id,
        "threadId": thread_id
    })
}

pub fn build_runtime_request_respond_command(
    command_id: &str,
    thread_id: &str,
    request_id: &str,
    decision: Option<&str>,
    feedback: Option<&str>,
    answers: Option<&Value>,
) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("type".to_owned(), json!("runtime-request.respond"));
    map.insert("commandId".to_owned(), json!(command_id));
    map.insert("threadId".to_owned(), json!(thread_id));
    map.insert("requestId".to_owned(), json!(request_id));
    if let Some(d) = decision {
        map.insert("decision".to_owned(), json!(d));
    }
    if let Some(f) = feedback.filter(|s| !s.trim().is_empty()) {
        map.insert("feedback".to_owned(), json!(f));
    }
    if let Some(a) = answers {
        map.insert("answers".to_owned(), a.clone());
    }
    Value::Object(map)
}

pub fn build_user_input_dismiss_command(
    command_id: &str,
    thread_id: &str,
    request_id: &str,
) -> Value {
    json!({
        "type": "thread.user-input.dismiss",
        "commandId": command_id,
        "threadId": thread_id,
        "requestId": request_id
    })
}

pub fn build_thread_fork_command(
    command_id: &str,
    source_thread_id: &str,
    target_thread_id: &str,
    source_run_id: Option<&str>,
    title: Option<&str>,
    creation_source: &str,
) -> Value {
    let source_point = match source_run_id {
        Some(run_id) => json!({ "type": "run", "runId": run_id }),
        None => json!({ "type": "latest_stable" }),
    };
    let mut map = serde_json::Map::new();
    map.insert("type".to_owned(), json!("thread.fork"));
    map.insert("commandId".to_owned(), json!(command_id));
    map.insert("createdBy".to_owned(), json!("user"));
    map.insert("creationSource".to_owned(), json!(creation_source));
    map.insert("sourceThreadId".to_owned(), json!(source_thread_id));
    map.insert("targetThreadId".to_owned(), json!(target_thread_id));
    map.insert("sourcePoint".to_owned(), source_point);
    if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
        map.insert("title".to_owned(), json!(t));
    }
    Value::Object(map)
}

pub fn build_thread_model_selection_set_command(
    command_id: &str,
    thread_id: &str,
    model_selection: &ModelSelection,
) -> Value {
    json!({
        "type": "thread.model-selection.set",
        "commandId": command_id,
        "threadId": thread_id,
        "modelSelection": model_selection
    })
}

pub fn build_thread_runtime_mode_set_command(
    command_id: &str,
    thread_id: &str,
    runtime_mode: &str,
) -> Value {
    json!({
        "type": "thread.runtime-mode.set",
        "commandId": command_id,
        "threadId": thread_id,
        "runtimeMode": runtime_mode
    })
}

pub fn build_thread_interaction_mode_set_command(
    command_id: &str,
    thread_id: &str,
    interaction_mode: &str,
) -> Value {
    json!({
        "type": "thread.interaction-mode.set",
        "commandId": command_id,
        "threadId": thread_id,
        "interactionMode": interaction_mode
    })
}

pub fn build_get_turn_item_payload(thread_id: &str, item_id: &str) -> Value {
    json!({
        "threadId": thread_id,
        "itemId": item_id
    })
}

pub fn build_force_stop_thread_payload(thread_id: &str, run_id: Option<&str>) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("threadId".to_owned(), json!(thread_id));
    if let Some(run_id) = run_id.filter(|s| !s.trim().is_empty()) {
        map.insert("runId".to_owned(), json!(run_id));
    }
    Value::Object(map)
}

pub fn build_projects_search_entries_payload(cwd: &str, query: &str, limit: usize) -> Value {
    json!({
        "cwd": cwd,
        "query": query,
        "limit": limit.max(1)
    })
}

pub fn build_attachments_create_upload_url_payload(
    name: &str,
    mime_type: &str,
    size_bytes: u64,
) -> Value {
    let normalized_mime = mime_type.trim().to_ascii_lowercase();
    let is_supported_image = matches!(
        normalized_mime.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    );
    json!({
        "type": if is_supported_image { "image" } else { "file" },
        "name": name,
        "mimeType": if is_supported_image { normalized_mime.as_str() } else { mime_type.trim() },
        "sizeBytes": size_bytes.max(1)
    })
}

pub fn build_attachments_delete_payload(attachment_id: &str) -> Value {
    json!({ "attachmentId": attachment_id })
}

pub fn build_secrets_answer_request_payload(
    thread_id: &str,
    turn_item_id: &str,
    answer: &SecretAnswer,
) -> Value {
    json!({
        "threadId": thread_id,
        "turnItemId": turn_item_id,
        "answer": answer.to_json()
    })
}

// ---------------------------------------------------------------------------
// URL builders (v2 RPC socket & incumbent fallback handoff)
// ---------------------------------------------------------------------------

pub fn thread_history_url(base: &Url, thread_id: &str, cursor: &str) -> anyhow::Result<Url> {
    let mut url = base.clone();
    url.set_query(None);
    url.set_fragment(None);
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Server URL cannot be a base"))?;
        segments.clear();
        segments.push("api");
        segments.push("orchestration");
        segments.push("threads");
        segments.push(thread_id);
        segments.push("history");
    }
    url.query_pairs_mut().append_pair("cursor", cursor);
    Ok(url)
}

/// Parses an `OrchestrationV2ThreadHistoryPage` JSON payload returned by
/// `GET /api/orchestration/threads/:threadId/history?cursor=...`.
pub fn parse_thread_history_page(value: Value) -> (ThreadProjection, Option<String>, bool) {
    let mut visible_items = Vec::new();
    let mut turn_items = Vec::new();
    if let Some(arr) = value.get("items").and_then(Value::as_array) {
        for (idx, entry) in arr.iter().enumerate() {
            if let Ok(vti) = serde_json::from_value::<VisibleTurnItem>(entry.clone()) {
                turn_items.push(vti.item.clone());
                visible_items.push(vti);
            } else if let Ok(item) =
                serde_json::from_value::<TurnItem>(entry.get("item").unwrap_or(entry).clone())
            {
                let id = item.id.clone();
                turn_items.push(item.clone());
                visible_items.push(VisibleTurnItem {
                    position: idx,
                    visibility: "local".to_owned(),
                    source_thread_id: String::new(),
                    source_item_id: id,
                    item,
                });
            }
        }
    }
    let next_cursor = value
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let has_more_history = value
        .get("hasMoreHistory")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let projection = ThreadProjection {
        turn_items,
        visible_turn_items: visible_items,
        ..Default::default()
    };
    (projection, next_cursor, has_more_history)
}

pub fn endpoint_url(base: &Url, path: &str) -> anyhow::Result<Url> {
    let mut url = base.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.set_path(path);
    Ok(url)
}

pub fn rpc_ws_url(http_base: &Url, ws_ticket: Option<&str>) -> anyhow::Result<Url> {
    let mut url = endpoint_url(http_base, WS_RPC_PATH)?;
    let ws_scheme = match url.scheme() {
        "https" | "wss" => "wss",
        "http" | "ws" => "ws",
        other => anyhow::bail!("Unsupported server URL scheme: {other}"),
    };
    url.set_scheme(ws_scheme)
        .map_err(|()| anyhow::anyhow!("Could not set WebSocket scheme"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair(
            ORCHESTRATION_PROTOCOL_QUERY_PARAM,
            &ORCHESTRATION_PROTOCOL_VERSION.to_string(),
        );
        if let Some(ticket) = ws_ticket {
            pairs.append_pair("wsTicket", ticket);
        }
    }
    Ok(url)
}

/// Builds the normal incumbent web URL for unsupported workflows, preserving
/// the destination environment and selected thread when available.
pub fn incumbent_fallback_url(
    incumbent_base: &Url,
    environment_id: Option<&str>,
    thread_id: Option<&str>,
    feature: Option<&str>,
) -> Option<Url> {
    if !matches!(incumbent_base.scheme(), "http" | "https") {
        return None;
    }
    let mut url = incumbent_base.clone();
    url.set_query(None);
    url.set_fragment(None);
    match feature {
        Some("pull-requests") => {
            url.set_path("/pull-requests");
            return Some(url);
        }
        Some("issues") => {
            url.set_path("/issues");
            return Some(url);
        }
        _ => {}
    }
    if let (Some(env_id), Some(tid)) = (environment_id, thread_id)
        && !env_id.is_empty()
        && !tid.is_empty()
    {
        url.set_path(&format!("/{env_id}/{tid}"));
        if let Some(feat) = feature
            && !feat.is_empty()
        {
            url.query_pairs_mut().append_pair("panel", feat);
        }
        return Some(url);
    }
    if let Some(feat) = feature
        && feat == "settings"
    {
        url.set_path("/settings");
        return Some(url);
    }
    url.set_path("/");
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_workspace_distinguishes_project_worktree_and_absent_metadata() {
        for (value, expected) in [
            (json!({}), ThreadWorkspace::Unknown),
            (json!({"worktreePath": null}), ThreadWorkspace::Project),
            (
                json!({"worktreePath": "/fixture/worktree"}),
                ThreadWorkspace::Worktree("/fixture/worktree".into()),
            ),
        ] {
            let shell: ThreadShell = serde_json::from_value(value).unwrap();
            assert_eq!(shell.workspace, expected);
            let encoded = serde_json::to_value(&shell).unwrap();
            match expected {
                ThreadWorkspace::Unknown => assert!(encoded.get("worktreePath").is_none()),
                ThreadWorkspace::Project => assert!(encoded["worktreePath"].is_null()),
                ThreadWorkspace::Worktree(path) => assert_eq!(encoded["worktreePath"], path),
            }
        }
        assert!(serde_json::from_value::<ThreadShell>(json!({"worktreePath": ""})).is_err());
    }

    #[test]
    fn rpc_ws_url_forces_protocol_v2_and_optional_ticket() {
        let http = Url::parse("http://127.0.0.1:3773").unwrap();
        assert_eq!(
            rpc_ws_url(&http, None).unwrap().as_str(),
            "ws://127.0.0.1:3773/ws?orchestrationProtocol=2"
        );
        let https = Url::parse("https://sail.example.test/subpath").unwrap();
        assert_eq!(
            rpc_ws_url(&https, Some("tok-123")).unwrap().as_str(),
            "wss://sail.example.test/ws?orchestrationProtocol=2&wsTicket=tok-123"
        );
    }

    #[test]
    fn decodes_http_426_protocol_incompatible() {
        let body = r#"{"code":"orchestration_protocol_incompatible","message":"Update this client to one that supports orchestration protocol 2.","orchestrationProtocolVersion":2}"#;
        let failure = RpcFailure::from_http_status(426, body).unwrap();
        assert_eq!(
            failure,
            RpcFailure::ProtocolIncompatible {
                message: "Update this client to one that supports orchestration protocol 2."
                    .to_owned(),
                required_version: 2,
            }
        );
        assert!(RpcFailure::from_http_status(200, body).is_none());
    }

    #[test]
    fn auth_session_state_respects_permissions_and_scopes() {
        let read_only = AuthSessionState {
            authenticated: true,
            session_method: Some("browser-session-cookie".to_owned()),
            scopes: vec!["orchestration:read".to_owned()],
            permissions: Some(vec!["orchestration:read".to_owned()]),
            expires_at: None,
        };
        assert!(read_only.can_read());
        assert!(!read_only.can_operate());

        let unauthenticated = AuthSessionState {
            authenticated: false,
            scopes: vec!["orchestration:operate".to_owned()],
            ..Default::default()
        };
        assert!(!unauthenticated.can_read());
        assert!(!unauthenticated.can_operate());
    }

    #[test]
    fn incumbent_fallback_url_preserves_environment_and_thread() {
        let base = Url::parse("https://sail.example.test").unwrap();
        let url = incumbent_fallback_url(&base, Some("env-1"), Some("thread-9"), None).unwrap();
        assert_eq!(url.as_str(), "https://sail.example.test/env-1/thread-9");
        let diff_url =
            incumbent_fallback_url(&base, Some("env-1"), Some("thread-9"), Some("diff")).unwrap();
        assert_eq!(
            diff_url.as_str(),
            "https://sail.example.test/env-1/thread-9?panel=diff"
        );
    }

    #[test]
    fn incumbent_fallback_opens_forge_workspace_pages() {
        let base = Url::parse("https://sail.example.test/gpui/?workspace=chat#preview").unwrap();
        for (feature, destination) in [
            ("pull-requests", "https://sail.example.test/pull-requests"),
            ("issues", "https://sail.example.test/issues"),
        ] {
            let with_thread =
                incumbent_fallback_url(&base, Some("env-1"), Some("thread-9"), Some(feature))
                    .unwrap();
            let without_thread = incumbent_fallback_url(&base, None, None, Some(feature)).unwrap();
            assert_eq!(with_thread.as_str(), destination);
            assert_eq!(without_thread.as_str(), destination);
        }
    }

    #[test]
    fn builds_p05_commands_matching_v2_contracts() {
        let att = ChatAttachment {
            attachment_type: "file".to_owned(),
            id: "att_1".to_owned(),
            name: "notes.txt".to_owned(),
            mime_type: "text/plain".to_owned(),
            size_bytes: 12,
        };
        let dispatch = build_message_dispatch_command_full(
            "cmd-1",
            "t-1",
            "msg-1",
            "Queued prompt",
            "web",
            &[att],
            Some(&ModelSelection {
                instance_id: "openai".to_owned(),
                model: "gpt-6.2-sol".to_owned(),
                options: None,
            }),
            &DispatchMode::QueueAfterActive,
            None,
        );
        assert_eq!(dispatch["type"], "message.dispatch");
        assert_eq!(dispatch["dispatchMode"]["type"], "queue_after_active");
        assert_eq!(dispatch["attachments"][0]["id"], "att_1");
        assert_eq!(dispatch["modelSelection"]["model"], "gpt-6.2-sol");

        let fork = build_thread_fork_command(
            "cmd-f",
            "t-src",
            "t-dst",
            Some("run-2"),
            Some("Forked"),
            "web",
        );
        assert_eq!(fork["type"], "thread.fork");
        assert_eq!(fork["sourcePoint"]["type"], "run");
        assert_eq!(fork["sourcePoint"]["runId"], "run-2");

        let secret = build_secrets_answer_request_payload(
            "t-1",
            "item-secret",
            &SecretAnswer::SaveSingle {
                secret: "top-secret-value".to_owned(),
            },
        );
        assert_eq!(secret["threadId"], "t-1");
        assert_eq!(secret["turnItemId"], "item-secret");
        assert_eq!(secret["answer"]["type"], "save");
    }
}
