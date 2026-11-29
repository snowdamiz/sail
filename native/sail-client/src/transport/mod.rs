//! Platform-specific auth, pairing, and Effect RPC WebSocket transport adapters.

pub mod protocol;

#[cfg(not(target_arch = "wasm32"))]
pub mod native;

#[cfg(target_arch = "wasm32")]
pub mod wasm;

use std::time::Duration;

use futures_channel::mpsc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::wire::{
    AttachmentUploadUrlResult, AuthSessionState, ChatAttachment, DispatchMode, ModelSelection,
    ProjectSearchEntry, RpcFailure, SecretAnswer, ServerEnvironmentInfo, ShellStreamItem,
    ThreadProjection, ThreadStreamItem, TurnItem,
};

pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
pub const SILENCE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientLaunchConfig {
    pub server_url: String,
    #[serde(default)]
    pub incumbent_url: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub environment_id: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub credential: Option<String>,
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
    #[serde(default)]
    pub window_width: Option<f32>,
    #[serde(default)]
    pub window_height: Option<f32>,
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default)]
    pub caret: Option<usize>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub state_dir: Option<String>,
}

impl ClientLaunchConfig {
    pub fn parsed_server_url(&self) -> anyhow::Result<Url> {
        let url = Url::parse(&self.server_url)?;
        if !matches!(url.scheme(), "http" | "https") {
            anyhow::bail!("Server URL must use http:// or https://");
        }
        Ok(url)
    }

    pub fn parsed_incumbent_url(&self) -> Option<Url> {
        self.incumbent_url
            .as_deref()
            .and_then(|raw| Url::parse(raw).ok())
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .or_else(|| self.parsed_server_url().ok())
    }

    pub fn server_label(&self) -> String {
        self.parsed_server_url()
            .ok()
            .and_then(|u| u.host_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| self.server_url.clone())
    }
}

#[derive(Clone)]
pub enum TransportCommand {
    SelectThread {
        thread_id: String,
        after_sequence: Option<u64>,
    },
    SendMessage {
        command_id: String,
        thread_id: String,
        message_id: String,
        text: String,
    },
    SendMessageFull {
        command_id: String,
        thread_id: String,
        message_id: String,
        text: String,
        attachments: Vec<ChatAttachment>,
        model_selection: Option<ModelSelection>,
        dispatch_mode: DispatchMode,
        manual_continuation_of_run_id: Option<String>,
    },
    DispatchCommand {
        command_id: String,
        payload: Value,
    },
    StopThread {
        command_id: String,
        thread_id: String,
        active_run_id: Option<String>,
        supports_thread_stop: bool,
    },
    ForceStopThread {
        thread_id: String,
        run_id: Option<String>,
    },
    LoadTurnItem {
        thread_id: String,
        item_id: String,
    },
    LoadOlderHistory {
        thread_id: String,
        before_cursor: String,
    },
    SearchProjectEntries {
        query_id: u64,
        cwd: String,
        query: String,
        limit: usize,
    },
    UploadAttachment {
        local_id: String,
        name: String,
        mime_type: String,
        bytes: Vec<u8>,
    },
    DeleteAttachment {
        attachment_id: String,
    },
    AnswerSecretRequest {
        thread_id: String,
        turn_item_id: String,
        answer: SecretAnswer,
    },
    SubmitCredential {
        credential: String,
    },
    RetryNow,
    /// Force-drop the active socket (used by deterministic reconnect/fault tests).
    ForceDisconnect,
    CancelThreadStream,
    Shutdown,
}

impl std::fmt::Debug for TransportCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SelectThread {
                thread_id,
                after_sequence,
            } => f
                .debug_struct("SelectThread")
                .field("thread_id", thread_id)
                .field("after_sequence", after_sequence)
                .finish(),
            Self::SendMessage {
                command_id,
                thread_id,
                message_id,
                ..
            } => f
                .debug_struct("SendMessage")
                .field("command_id", command_id)
                .field("thread_id", thread_id)
                .field("message_id", message_id)
                .finish(),
            Self::SendMessageFull {
                command_id,
                thread_id,
                message_id,
                ..
            } => f
                .debug_struct("SendMessageFull")
                .field("command_id", command_id)
                .field("thread_id", thread_id)
                .field("message_id", message_id)
                .finish(),
            Self::DispatchCommand { command_id, .. } => f
                .debug_struct("DispatchCommand")
                .field("command_id", command_id)
                .finish(),
            Self::StopThread {
                command_id,
                thread_id,
                active_run_id,
                supports_thread_stop,
            } => f
                .debug_struct("StopThread")
                .field("command_id", command_id)
                .field("thread_id", thread_id)
                .field("active_run_id", active_run_id)
                .field("supports_thread_stop", supports_thread_stop)
                .finish(),
            Self::ForceStopThread { thread_id, run_id } => f
                .debug_struct("ForceStopThread")
                .field("thread_id", thread_id)
                .field("run_id", run_id)
                .finish(),
            Self::LoadTurnItem { thread_id, item_id } => f
                .debug_struct("LoadTurnItem")
                .field("thread_id", thread_id)
                .field("item_id", item_id)
                .finish(),
            Self::LoadOlderHistory {
                thread_id,
                before_cursor,
            } => f
                .debug_struct("LoadOlderHistory")
                .field("thread_id", thread_id)
                .field("before_cursor", before_cursor)
                .finish(),
            Self::SearchProjectEntries {
                query_id,
                cwd,
                query,
                limit,
            } => f
                .debug_struct("SearchProjectEntries")
                .field("query_id", query_id)
                .field("cwd", cwd)
                .field("query", query)
                .field("limit", limit)
                .finish(),
            Self::UploadAttachment {
                local_id,
                name,
                mime_type,
                bytes,
            } => f
                .debug_struct("UploadAttachment")
                .field("local_id", local_id)
                .field("name", name)
                .field("mime_type", mime_type)
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::DeleteAttachment { attachment_id } => f
                .debug_struct("DeleteAttachment")
                .field("attachment_id", attachment_id)
                .finish(),
            Self::AnswerSecretRequest {
                thread_id,
                turn_item_id,
                answer,
            } => f
                .debug_struct("AnswerSecretRequest")
                .field("thread_id", thread_id)
                .field("turn_item_id", turn_item_id)
                .field("answer", answer)
                .finish(),
            Self::SubmitCredential { .. } => f
                .debug_struct("SubmitCredential")
                .field("credential", &"<redacted>")
                .finish(),
            Self::RetryNow => f.write_str("RetryNow"),
            Self::ForceDisconnect => f.write_str("ForceDisconnect"),
            Self::CancelThreadStream => f.write_str("CancelThreadStream"),
            Self::Shutdown => f.write_str("Shutdown"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum TransportEvent {
    Connecting,
    Pairing,
    SessionUpdated(AuthSessionState),
    EnvironmentInfo(ServerEnvironmentInfo),
    Live,
    Disconnected {
        attempt: u32,
        reason: String,
        offline: bool,
    },
    Revoked {
        reason: String,
    },
    IncompatibleProtocol {
        message: String,
        required_version: u32,
    },
    ShellItem(ShellStreamItem),
    ThreadSelected(String),
    ThreadItem {
        thread_id: String,
        item: ThreadStreamItem,
    },
    TurnItemLoaded {
        thread_id: String,
        item: Box<TurnItem>,
    },
    OlderHistoryLoaded {
        thread_id: String,
        projection: Box<ThreadProjection>,
        history_cursor: Option<String>,
        has_more_history: bool,
    },
    ProjectSearchResults {
        query_id: u64,
        entries: Vec<ProjectSearchEntry>,
    },
    /// Internal step between WS RPC `attachments.createUploadUrl` and HTTP POST upload.
    AttachmentUploadUrlReady {
        local_id: String,
        result: AttachmentUploadUrlResult,
    },
    AttachmentUploaded {
        local_id: String,
        attachment: ChatAttachment,
    },
    AttachmentUploadFailed {
        local_id: String,
        message: String,
    },
    AttachmentDeleted {
        attachment_id: String,
    },
    SecretRequestAnswered {
        thread_id: String,
        turn_item_id: String,
        saved: bool,
    },
    SecretRequestFailed {
        thread_id: String,
        turn_item_id: String,
        message: String,
    },
    CommandAccepted {
        command_id: String,
        receipt: Value,
    },
    CommandFailed {
        command_id: String,
        failure: RpcFailure,
    },
    PairingFailed {
        message: String,
    },
}

pub struct TransportHandle {
    pub tx: mpsc::UnboundedSender<TransportCommand>,
    pub rx: mpsc::UnboundedReceiver<TransportEvent>,
}

impl TransportHandle {
    pub fn send(&self, command: TransportCommand) {
        let _ = self.tx.unbounded_send(command);
    }
}

pub fn generate_id(prefix: &str) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        format!("{prefix}-{}", uuid::Uuid::new_v4())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let suffix = web_sys::window()
            .and_then(|w| w.crypto().ok())
            .map(|c| c.random_uuid())
            .unwrap_or_else(|| {
                let n = (js_sys::Math::random() * 1_000_000_000_000.0) as u64;
                format!("{n:x}")
            });
        format!("{prefix}-{suffix}")
    }
}

pub fn spawn(config: ClientLaunchConfig) -> TransportHandle {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::spawn_native_transport(config)
    }
    #[cfg(target_arch = "wasm32")]
    {
        wasm::spawn_wasm_transport(config)
    }
}

/// Opens an incumbent fallback URL on the active platform.
pub fn open_incumbent_url(url: &Url) -> anyhow::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::open_incumbent_url(url)
    }
    #[cfg(target_arch = "wasm32")]
    {
        wasm::open_incumbent_url(url)
    }
}
