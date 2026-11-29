//! Shared Effect RPC v2 session driver: request IDs, chunk Acks, Interrupts,
//! cursor resume, heartbeat tracking, and typed failure decoding.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::transport::TransportEvent;
use crate::wire::{
    AttachmentUploadUrlResult, ChatAttachment, ClientFrame, DispatchMode,
    METHOD_ATTACHMENTS_CREATE_UPLOAD_URL, METHOD_ATTACHMENTS_DELETE, METHOD_DISPATCH_COMMAND,
    METHOD_FORCE_STOP_THREAD, METHOD_GET_THREAD_PROJECTION, METHOD_GET_TURN_ITEM,
    METHOD_PROJECTS_SEARCH_ENTRIES, METHOD_SECRETS_ANSWER_REQUEST, METHOD_SERVER_GET_CONFIG,
    METHOD_SUBSCRIBE_SHELL, METHOD_SUBSCRIBE_THREAD, ModelSelection, ProjectSearchEntry, RpcExit,
    RpcFailure, SecretAnswer, ServerEnvironmentInfo, ServerFrame, ShellStreamItem,
    ThreadProjection, ThreadStreamItem, TurnItem, build_attachments_create_upload_url_payload,
    build_attachments_delete_payload, build_force_stop_thread_payload,
    build_get_thread_projection_payload, build_get_turn_item_payload,
    build_message_dispatch_command_full, build_projects_search_entries_payload,
    build_run_interrupt_command, build_secrets_answer_request_payload, build_thread_stop_command,
    subscribe_shell_payload, subscribe_thread_payload,
};

#[derive(Debug, Clone)]
enum RequestKind {
    ServerConfig,
    ShellStream,
    ThreadStream {
        thread_id: String,
    },
    DispatchCommand {
        command_id: String,
    },
    ForceStopThread,
    GetTurnItem {
        thread_id: String,
    },
    LoadOlderHistory {
        thread_id: String,
    },
    SearchProjectEntries {
        query_id: u64,
    },
    CreateAttachmentUploadUrl {
        local_id: String,
    },
    DeleteAttachment {
        attachment_id: String,
    },
    AnswerSecretRequest {
        thread_id: String,
        turn_item_id: String,
        saved: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PendingSend {
    pub command_id: String,
    pub thread_id: String,
    pub message_id: String,
    pub payload: Value,
}

#[derive(Debug, Default)]
pub struct DriverStep {
    pub outbound: Vec<ClientFrame>,
    pub events: Vec<TransportEvent>,
    pub saw_pong: bool,
    pub fatal_auth_error: Option<String>,
}

/// Pure, platform-agnostic protocol v2 session controller.
pub struct RpcProtocolDriver {
    next_id: u64,
    in_flight: HashMap<String, RequestKind>,
    shell_request_id: Option<String>,
    thread_request_id: Option<String>,
    active_thread_id: Option<String>,
    shell_sequence: Option<u64>,
    thread_sequences: HashMap<String, u64>,
    creation_source: String,
    pending_send: Option<PendingSend>,
}

impl RpcProtocolDriver {
    pub fn new(initial_thread_id: Option<String>, creation_source: impl Into<String>) -> Self {
        Self {
            next_id: 1,
            in_flight: HashMap::new(),
            shell_request_id: None,
            thread_request_id: None,
            active_thread_id: initial_thread_id,
            shell_sequence: None,
            thread_sequences: HashMap::new(),
            creation_source: creation_source.into(),
            pending_send: None,
        }
    }

    fn alloc_id(&mut self) -> String {
        let id = self.next_id.to_string();
        self.next_id += 1;
        id
    }

    pub fn active_thread_id(&self) -> Option<&str> {
        self.active_thread_id.as_deref()
    }

    pub fn shell_cursor(&self) -> Option<u64> {
        self.shell_sequence
    }

    pub fn thread_cursor(&self, thread_id: &str) -> Option<u64> {
        self.thread_sequences.get(thread_id).copied()
    }

    /// Called right after a new WebSocket connection opens.
    /// Resets per-socket request IDs while preserving monotonic replay cursors.
    pub fn on_socket_open(&mut self) -> DriverStep {
        self.next_id = 1;
        self.in_flight.clear();
        self.shell_request_id = None;
        self.thread_request_id = None;

        let mut step = DriverStep::default();

        // 1. Fetch server config (environment ID, label, capabilities, providers & models).
        let config_id = self.alloc_id();
        self.in_flight
            .insert(config_id.clone(), RequestKind::ServerConfig);
        step.outbound.push(ClientFrame::request(
            config_id,
            METHOD_SERVER_GET_CONFIG,
            json!({}),
        ));

        // 2. Subscribe to shell stream from last known sequence cursor.
        self.start_shell_subscription(&mut step, self.shell_sequence);

        // 3. Subscribe to selected thread from last known sequence cursor.
        if let Some(thread_id) = self.active_thread_id.clone() {
            let after = self.thread_sequences.get(&thread_id).copied();
            self.start_thread_subscription(&mut step, thread_id, after);
        }

        step
    }

    fn start_shell_subscription(&mut self, step: &mut DriverStep, after_sequence: Option<u64>) {
        if let Some(old_id) = self.shell_request_id.take() {
            self.in_flight.remove(&old_id);
            step.outbound.push(ClientFrame::interrupt(old_id));
        }
        let req_id = self.alloc_id();
        self.shell_request_id = Some(req_id.clone());
        self.in_flight
            .insert(req_id.clone(), RequestKind::ShellStream);
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_SUBSCRIBE_SHELL,
            subscribe_shell_payload(after_sequence, false),
        ));
    }

    fn start_thread_subscription(
        &mut self,
        step: &mut DriverStep,
        thread_id: String,
        after_sequence: Option<u64>,
    ) {
        if let Some(old_id) = self.thread_request_id.take() {
            self.in_flight.remove(&old_id);
            step.outbound.push(ClientFrame::interrupt(old_id));
        }
        let req_id = self.alloc_id();
        self.thread_request_id = Some(req_id.clone());
        self.active_thread_id = Some(thread_id.clone());
        self.in_flight.insert(
            req_id.clone(),
            RequestKind::ThreadStream {
                thread_id: thread_id.clone(),
            },
        );
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_SUBSCRIBE_THREAD,
            subscribe_thread_payload(&thread_id, after_sequence),
        ));
    }

    pub fn select_thread(&mut self, thread_id: String, after_sequence: Option<u64>) -> DriverStep {
        let mut step = DriverStep::default();
        step.events
            .push(TransportEvent::ThreadSelected(thread_id.clone()));
        match after_sequence {
            Some(seq) => {
                self.thread_sequences.insert(thread_id.clone(), seq);
            }
            None => {
                self.thread_sequences.remove(&thread_id);
            }
        }
        self.start_thread_subscription(&mut step, thread_id, after_sequence);
        step
    }

    /// Records a thread selection while disconnected so reconnect subscribes to the latest thread.
    pub fn queue_thread_selection(&mut self, thread_id: String, after_sequence: Option<u64>) {
        self.active_thread_id = Some(thread_id.clone());
        match after_sequence {
            Some(seq) => {
                self.thread_sequences.insert(thread_id, seq);
            }
            None => {
                self.thread_sequences.remove(&thread_id);
            }
        }
    }

    pub fn cancel_thread_stream(&mut self) -> DriverStep {
        let mut step = DriverStep::default();
        if let Some(old_id) = self.thread_request_id.take() {
            self.in_flight.remove(&old_id);
            step.outbound.push(ClientFrame::interrupt(old_id));
        }
        step
    }

    pub fn shutdown_frames(&mut self) -> Vec<ClientFrame> {
        let mut frames = Vec::new();
        if let Some(id) = self.thread_request_id.take() {
            self.in_flight.remove(&id);
            frames.push(ClientFrame::interrupt(id));
        }
        if let Some(id) = self.shell_request_id.take() {
            self.in_flight.remove(&id);
            frames.push(ClientFrame::interrupt(id));
        }
        frames
    }

    pub fn send_message(
        &mut self,
        command_id: String,
        thread_id: String,
        message_id: String,
        text: String,
    ) -> DriverStep {
        self.send_message_full(
            command_id,
            thread_id,
            message_id,
            text,
            &[],
            None,
            &DispatchMode::StartImmediately,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_message_full(
        &mut self,
        command_id: String,
        thread_id: String,
        message_id: String,
        text: String,
        attachments: &[ChatAttachment],
        model_selection: Option<&ModelSelection>,
        dispatch_mode: &DispatchMode,
        manual_continuation_of_run_id: Option<&str>,
    ) -> DriverStep {
        let mut step = DriverStep::default();
        let payload = build_message_dispatch_command_full(
            &command_id,
            &thread_id,
            &message_id,
            &text,
            &self.creation_source,
            attachments,
            model_selection,
            dispatch_mode,
            manual_continuation_of_run_id,
        );
        self.pending_send = Some(PendingSend {
            command_id: command_id.clone(),
            thread_id,
            message_id,
            payload: payload.clone(),
        });
        let req_id = self.alloc_id();
        self.in_flight
            .insert(req_id.clone(), RequestKind::DispatchCommand { command_id });
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_DISPATCH_COMMAND,
            payload,
        ));
        step
    }

    pub fn dispatch_command(&mut self, command_id: String, payload: Value) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        self.in_flight
            .insert(req_id.clone(), RequestKind::DispatchCommand { command_id });
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_DISPATCH_COMMAND,
            payload,
        ));
        step
    }

    pub fn stop_thread(
        &mut self,
        command_id: String,
        thread_id: String,
        active_run_id: Option<String>,
        supports_thread_stop: bool,
    ) -> DriverStep {
        let payload = if supports_thread_stop || active_run_id.is_none() {
            build_thread_stop_command(&command_id, &thread_id)
        } else {
            build_run_interrupt_command(
                &command_id,
                &thread_id,
                active_run_id.as_deref().unwrap_or_default(),
            )
        };
        self.dispatch_command(command_id, payload)
    }

    pub fn force_stop_thread(&mut self, thread_id: String) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_force_stop_thread_payload(&thread_id);
        self.in_flight
            .insert(req_id.clone(), RequestKind::ForceStopThread);
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_FORCE_STOP_THREAD,
            payload,
        ));
        step
    }

    pub fn load_turn_item(&mut self, thread_id: String, item_id: String) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_get_turn_item_payload(&thread_id, &item_id);
        self.in_flight
            .insert(req_id.clone(), RequestKind::GetTurnItem { thread_id });
        step.outbound
            .push(ClientFrame::request(req_id, METHOD_GET_TURN_ITEM, payload));
        step
    }

    pub fn load_older_history(&mut self, thread_id: String, before_cursor: String) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_get_thread_projection_payload(&thread_id, Some(&before_cursor));
        self.in_flight
            .insert(req_id.clone(), RequestKind::LoadOlderHistory { thread_id });
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_GET_THREAD_PROJECTION,
            payload,
        ));
        step
    }

    pub fn search_project_entries(
        &mut self,
        query_id: u64,
        cwd: String,
        query: String,
        limit: usize,
    ) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_projects_search_entries_payload(&cwd, &query, limit);
        self.in_flight.insert(
            req_id.clone(),
            RequestKind::SearchProjectEntries { query_id },
        );
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_PROJECTS_SEARCH_ENTRIES,
            payload,
        ));
        step
    }

    pub fn create_attachment_upload_url(
        &mut self,
        local_id: String,
        name: &str,
        mime_type: &str,
        size_bytes: u64,
    ) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_attachments_create_upload_url_payload(name, mime_type, size_bytes);
        self.in_flight.insert(
            req_id.clone(),
            RequestKind::CreateAttachmentUploadUrl { local_id },
        );
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_ATTACHMENTS_CREATE_UPLOAD_URL,
            payload,
        ));
        step
    }

    pub fn delete_attachment(&mut self, attachment_id: String) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_attachments_delete_payload(&attachment_id);
        self.in_flight.insert(
            req_id.clone(),
            RequestKind::DeleteAttachment { attachment_id },
        );
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_ATTACHMENTS_DELETE,
            payload,
        ));
        step
    }

    pub fn answer_secret_request(
        &mut self,
        thread_id: String,
        turn_item_id: String,
        answer: &SecretAnswer,
    ) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let saved = !matches!(answer, SecretAnswer::Decline);
        let payload = build_secrets_answer_request_payload(&thread_id, &turn_item_id, answer);
        self.in_flight.insert(
            req_id.clone(),
            RequestKind::AnswerSecretRequest {
                thread_id,
                turn_item_id,
                saved,
            },
        );
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_SECRETS_ANSWER_REQUEST,
            payload,
        ));
        step
    }

    pub fn on_server_frame(&mut self, frame: ServerFrame) -> DriverStep {
        let mut step = DriverStep::default();
        match frame {
            ServerFrame::Pong => {
                step.saw_pong = true;
            }
            ServerFrame::Chunk { request_id, values } => {
                let Some(kind) = self.in_flight.get(&request_id).cloned() else {
                    return step;
                };
                // Ack chunks for active streams so Effect RPC keeps streaming.
                step.outbound.push(ClientFrame::ack(request_id.clone()));
                match kind {
                    RequestKind::ShellStream => {
                        let mut needs_full_snapshot = false;
                        for val in values {
                            if let Ok(item) = serde_json::from_value::<ShellStreamItem>(val) {
                                match &item {
                                    ShellStreamItem::Snapshot {
                                        snapshot,
                                        resolved_repository_identity_roots,
                                    } => {
                                        if resolved_repository_identity_roots.is_none()
                                            || self.shell_sequence.is_none()
                                        {
                                            self.shell_sequence = Some(snapshot.snapshot_sequence);
                                        }
                                    }
                                    ShellStreamItem::ProjectUpdated { sequence, .. }
                                    | ShellStreamItem::ProjectRemoved { sequence, .. }
                                    | ShellStreamItem::ThreadUpdated { sequence, .. }
                                    | ShellStreamItem::ThreadRemoved { sequence, .. } => {
                                        let next = self
                                            .shell_sequence
                                            .map_or(*sequence, |cur| cur.max(*sequence));
                                        self.shell_sequence = Some(next);
                                    }
                                    ShellStreamItem::SnapshotRequired => {
                                        needs_full_snapshot = true;
                                    }
                                    ShellStreamItem::Synchronized => {}
                                }
                                step.events.push(TransportEvent::ShellItem(item));
                            }
                        }
                        if needs_full_snapshot {
                            self.shell_sequence = None;
                            self.start_shell_subscription(&mut step, None);
                        }
                    }
                    RequestKind::ThreadStream { thread_id } => {
                        for val in values {
                            if let Ok(item) = ThreadStreamItem::from_value(val) {
                                self.track_thread_item(&thread_id, &item, &mut step);
                                step.events.push(TransportEvent::ThreadItem {
                                    thread_id: thread_id.clone(),
                                    item,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            ServerFrame::Exit { request_id, exit } => {
                let Some(kind) = self.in_flight.remove(&request_id) else {
                    return step;
                };
                if self.shell_request_id.as_deref() == Some(request_id.as_str()) {
                    self.shell_request_id = None;
                }
                if self.thread_request_id.as_deref() == Some(request_id.as_str()) {
                    self.thread_request_id = None;
                }
                self.handle_exit(kind, exit, &mut step);
            }
            ServerFrame::Defect { .. } | ServerFrame::Unknown(_) => {}
        }
        step
    }

    fn track_thread_item(
        &mut self,
        thread_id: &str,
        item: &ThreadStreamItem,
        step: &mut DriverStep,
    ) {
        match item {
            ThreadStreamItem::Snapshot {
                snapshot_sequence,
                projection,
                ..
            } => {
                self.thread_sequences
                    .insert(thread_id.to_owned(), *snapshot_sequence);
                if let Some(pending) = &self.pending_send
                    && pending.thread_id == thread_id
                    && (projection
                        .messages
                        .iter()
                        .any(|m| m.id == pending.message_id)
                        || projection
                            .runs
                            .iter()
                            .any(|r| r.user_message_id.as_deref() == Some(&pending.message_id)))
                {
                    let cmd_id = pending.command_id.clone();
                    self.pending_send = None;
                    step.events.push(TransportEvent::CommandAccepted {
                        command_id: cmd_id,
                        receipt: json!({ "sequence": snapshot_sequence }),
                    });
                }
            }
            ThreadStreamItem::Event { sequence, event } => {
                let entry = self
                    .thread_sequences
                    .entry(thread_id.to_owned())
                    .or_insert(0);
                if *sequence > *entry {
                    *entry = *sequence;
                }
                if let Some(pending) = &self.pending_send
                    && pending.thread_id == thread_id
                {
                    let matches_msg = event.event_type == "message.updated"
                        && event.payload.get("id").and_then(Value::as_str)
                            == Some(&pending.message_id);
                    let matches_run = (event.event_type == "run.created"
                        || event.event_type == "run.updated")
                        && event.payload.get("userMessageId").and_then(Value::as_str)
                            == Some(&pending.message_id);
                    if matches_msg || matches_run {
                        let cmd_id = pending.command_id.clone();
                        self.pending_send = None;
                        step.events.push(TransportEvent::CommandAccepted {
                            command_id: cmd_id,
                            receipt: json!({ "sequence": sequence }),
                        });
                    }
                }
            }
            ThreadStreamItem::UnknownEvent { sequence, .. } => {
                let entry = self
                    .thread_sequences
                    .entry(thread_id.to_owned())
                    .or_insert(0);
                if *sequence > *entry {
                    *entry = *sequence;
                }
            }
            ThreadStreamItem::Synchronized => {
                // If we reconnected while a message dispatch had no Exit AND did not appear
                // in the resumed replay stream, retry once using the exact same commandId.
                if let Some(pending) = self.pending_send.clone()
                    && pending.thread_id == thread_id
                    && !self.has_in_flight_command(&pending.command_id)
                {
                    let req_id = self.alloc_id();
                    self.in_flight.insert(
                        req_id.clone(),
                        RequestKind::DispatchCommand {
                            command_id: pending.command_id,
                        },
                    );
                    step.outbound.push(ClientFrame::request(
                        req_id,
                        METHOD_DISPATCH_COMMAND,
                        pending.payload,
                    ));
                }
            }
        }
    }

    fn has_in_flight_command(&self, command_id: &str) -> bool {
        self.in_flight.values().any(|kind| {
            matches!(
                kind,
                RequestKind::DispatchCommand { command_id: id } if id == command_id
            )
        })
    }

    fn handle_exit(&mut self, kind: RequestKind, exit: RpcExit, step: &mut DriverStep) {
        match kind {
            RequestKind::ServerConfig => match exit {
                RpcExit::Success { value } => {
                    let info = ServerEnvironmentInfo::from_config_value(&value);
                    step.events.push(TransportEvent::EnvironmentInfo(info));
                }
                RpcExit::Failure { .. } => {
                    if let Some(failure) = RpcFailure::from_exit(&exit) {
                        match failure {
                            RpcFailure::Interrupted => {}
                            RpcFailure::EnvironmentAuthorization { message, .. } => {
                                step.fatal_auth_error = Some(message);
                            }
                            other => {
                                step.events.push(TransportEvent::CommandFailed {
                                    command_id: String::new(),
                                    failure: other,
                                });
                            }
                        }
                    }
                }
            },
            RequestKind::DispatchCommand { command_id } => match exit {
                RpcExit::Success { value } => {
                    if self
                        .pending_send
                        .as_ref()
                        .is_some_and(|p| p.command_id == command_id)
                    {
                        self.pending_send = None;
                    }
                    step.events.push(TransportEvent::CommandAccepted {
                        command_id,
                        receipt: value,
                    });
                }
                RpcExit::Failure { .. } => {
                    let failure = RpcFailure::from_exit(&exit).unwrap_or(RpcFailure::Other {
                        tag: None,
                        message: "Command failed.".to_owned(),
                    });
                    if self
                        .pending_send
                        .as_ref()
                        .is_some_and(|p| p.command_id == command_id)
                    {
                        self.pending_send = None;
                    }
                    step.events.push(TransportEvent::CommandFailed {
                        command_id,
                        failure,
                    });
                }
            },
            RequestKind::ForceStopThread => {
                if let Some(failure) = RpcFailure::from_exit(&exit)
                    && !matches!(failure, RpcFailure::Interrupted)
                {
                    step.events.push(TransportEvent::CommandFailed {
                        command_id: String::new(),
                        failure,
                    });
                }
            }
            RequestKind::GetTurnItem { thread_id } => {
                if let RpcExit::Success { value } = exit {
                    let item_val = value.get("item").cloned().unwrap_or(value);
                    if let Ok(item) = serde_json::from_value::<TurnItem>(item_val) {
                        step.events.push(TransportEvent::TurnItemLoaded {
                            thread_id,
                            item: Box::new(item),
                        });
                    }
                }
            }
            RequestKind::LoadOlderHistory { thread_id } => {
                if let RpcExit::Success { value } = exit {
                    let proj_val = value.get("projection").cloned().unwrap_or(value.clone());
                    if let Ok(projection) = serde_json::from_value::<ThreadProjection>(proj_val) {
                        let history_cursor = value
                            .get("historyCursor")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned);
                        let has_more_history = value
                            .get("hasMoreHistory")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        step.events.push(TransportEvent::OlderHistoryLoaded {
                            thread_id,
                            projection: Box::new(projection),
                            history_cursor,
                            has_more_history,
                        });
                    }
                }
            }
            RequestKind::SearchProjectEntries { query_id } => {
                if let RpcExit::Success { value } = exit {
                    let entries = value
                        .get("entries")
                        .cloned()
                        .and_then(|v| serde_json::from_value::<Vec<ProjectSearchEntry>>(v).ok())
                        .unwrap_or_default();
                    step.events
                        .push(TransportEvent::ProjectSearchResults { query_id, entries });
                }
            }
            RequestKind::CreateAttachmentUploadUrl { local_id } => match exit {
                RpcExit::Success { value } => {
                    match serde_json::from_value::<AttachmentUploadUrlResult>(value) {
                        Ok(result) => {
                            step.events.push(TransportEvent::AttachmentUploadUrlReady {
                                local_id,
                                result,
                            });
                        }
                        Err(err) => {
                            step.events.push(TransportEvent::AttachmentUploadFailed {
                                local_id,
                                message: format!("Invalid upload URL response: {err}"),
                            });
                        }
                    }
                }
                RpcExit::Failure { .. } => {
                    let msg = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| "Failed to allocate upload URL.".to_owned());
                    step.events.push(TransportEvent::AttachmentUploadFailed {
                        local_id,
                        message: msg,
                    });
                }
            },
            RequestKind::DeleteAttachment { attachment_id } => {
                if matches!(exit, RpcExit::Success { .. }) {
                    step.events
                        .push(TransportEvent::AttachmentDeleted { attachment_id });
                }
            }
            RequestKind::AnswerSecretRequest {
                thread_id,
                turn_item_id,
                saved,
            } => match exit {
                RpcExit::Success { .. } => {
                    step.events.push(TransportEvent::SecretRequestAnswered {
                        thread_id,
                        turn_item_id,
                        saved,
                    });
                }
                RpcExit::Failure { .. } => {
                    let message = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| "Failed to submit secret response.".to_owned());
                    step.events.push(TransportEvent::SecretRequestFailed {
                        thread_id,
                        turn_item_id,
                        message,
                    });
                }
            },
            RequestKind::ShellStream | RequestKind::ThreadStream { .. } => {
                if let Some(failure) = RpcFailure::from_exit(&exit) {
                    match failure {
                        RpcFailure::Interrupted => {}
                        RpcFailure::EnvironmentAuthorization { message, .. } => {
                            step.fatal_auth_error = Some(message);
                        }
                        other => {
                            step.events.push(TransportEvent::CommandFailed {
                                command_id: String::new(),
                                failure: other,
                            });
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::decode_server_frames;

    #[test]
    fn acks_every_chunk_tracks_cursor_and_emits_interrupt_on_thread_switch() {
        let mut driver = RpcProtocolDriver::new(Some("thread-a".to_owned()), "web");
        let open = driver.on_socket_open();
        assert_eq!(open.outbound.len(), 3);
        assert!(matches!(
            &open.outbound[0],
            ClientFrame::Request { id, tag, .. } if id == "1" && tag == METHOD_SERVER_GET_CONFIG
        ));
        assert!(matches!(
            &open.outbound[1],
            ClientFrame::Request { id, tag, .. } if id == "2" && tag == METHOD_SUBSCRIBE_SHELL
        ));
        assert!(matches!(
            &open.outbound[2],
            ClientFrame::Request { id, tag, .. } if id == "3" && tag == METHOD_SUBSCRIBE_THREAD
        ));

        let frames = decode_server_frames(
            r#"{"_tag":"Chunk","requestId":"3","values":[{"kind":"snapshot","snapshotSequence":4,"projection":{"thread":{"id":"thread-a","projectId":"p1","title":"A"},"updatedAt":"2026-11-28T00:00:00Z","messages":[],"runs":[],"turnItems":[],"visibleTurnItems":[]}},{"kind":"synchronized"}]}"#,
        )
        .unwrap();
        let step = driver.on_server_frame(frames[0].clone());
        assert_eq!(step.outbound, vec![ClientFrame::ack("3")]);
        assert_eq!(driver.thread_cursor("thread-a"), Some(4));

        let switched = driver.select_thread("thread-b".to_owned(), None);
        assert_eq!(switched.outbound[0], ClientFrame::interrupt("3"));
        assert!(matches!(
            &switched.outbound[1],
            ClientFrame::Request { id, tag, payload, .. }
                if id == "4" && tag == METHOD_SUBSCRIBE_THREAD && payload["threadId"] == "thread-b"
        ));

        let reopened = driver.on_socket_open();
        assert!(matches!(
            &reopened.outbound[2],
            ClientFrame::Request { payload, .. } if payload["threadId"] == "thread-b"
        ));
    }

    #[test]
    fn disconnect_after_send_reconciles_once_without_duplicate_dispatch() {
        let mut driver = RpcProtocolDriver::new(Some("t1".to_owned()), "web");
        let _ = driver.on_socket_open();
        let send = driver.send_message(
            "cmd-once".to_owned(),
            "t1".to_owned(),
            "msg-once".to_owned(),
            "hello".to_owned(),
        );
        assert_eq!(send.outbound.len(), 1);

        let _reopen = driver.on_socket_open();

        let msg_frame = decode_server_frames(
            r#"{"_tag":"Chunk","requestId":"3","values":[{"kind":"event","sequence":9,"event":{"id":"e9","threadId":"t1","occurredAt":"2026-11-28T00:00:00Z","type":"message.updated","payload":{"id":"msg-once","role":"user","text":"hello","streaming":false}}},{"kind":"synchronized"}]}"#,
        )
        .unwrap();
        let step = driver.on_server_frame(msg_frame[0].clone());
        assert_eq!(step.outbound, vec![ClientFrame::ack("3")]);
        assert!(step.events.iter().any(|ev| matches!(
            ev,
            TransportEvent::CommandAccepted { command_id, .. } if command_id == "cmd-once"
        )));
    }

    #[test]
    fn select_thread_without_cursor_requests_fresh_snapshot_and_queue_survives_reconnect() {
        let mut driver = RpcProtocolDriver::new(Some("thread-a".to_owned()), "web");
        let _ = driver.on_socket_open();

        let chunk = serde_json::json!({
            "_tag": "Chunk",
            "requestId": "3",
            "values": [{
                "kind": "snapshot",
                "snapshotSequence": 10,
                "projection": {
                    "thread": { "id": "thread-a", "projectId": "p1", "title": "A" },
                    "updatedAt": "2026-11-28T00:00:00Z",
                    "messages": [],
                    "runs": [],
                    "turnItems": [],
                    "visibleTurnItems": []
                }
            }]
        });
        for frame in decode_server_frames(&chunk.to_string()).unwrap() {
            let _ = driver.on_server_frame(frame);
        }
        assert_eq!(driver.thread_cursor("thread-a"), Some(10));

        let _ = driver.select_thread("thread-b".to_owned(), None);
        let reselect = driver.select_thread("thread-a".to_owned(), None);
        assert_eq!(driver.thread_cursor("thread-a"), None);
        assert!(matches!(
            reselect.outbound.last(),
            Some(ClientFrame::Request { tag, payload, .. })
                if tag == METHOD_SUBSCRIBE_THREAD && payload.get("afterSequence").is_none()
        ));

        driver.queue_thread_selection("thread-c".to_owned(), Some(25));
        let reopened = driver.on_socket_open();
        assert!(reopened.outbound.iter().any(|frame| matches!(
            frame,
            ClientFrame::Request { tag, payload, .. }
                if tag == METHOD_SUBSCRIBE_THREAD
                    && payload.get("threadId").and_then(Value::as_str) == Some("thread-c")
                    && payload.get("afterSequence").and_then(Value::as_u64) == Some(25)
        )));
    }

    #[test]
    fn ignores_chunks_for_interrupted_streams_and_surfaces_server_config_auth_failure() {
        let mut driver = RpcProtocolDriver::new(Some("thread-a".to_owned()), "web");
        let _ = driver.on_socket_open();
        let _ = driver.cancel_thread_stream();

        let late_chunk = serde_json::json!({
            "_tag": "Chunk",
            "requestId": "3",
            "values": [{ "kind": "synchronized" }]
        });
        for frame in decode_server_frames(&late_chunk.to_string()).unwrap() {
            let step = driver.on_server_frame(frame);
            assert!(step.outbound.is_empty());
            assert!(step.events.is_empty());
        }

        let auth_exit = serde_json::json!({
            "_tag": "Exit",
            "requestId": "1",
            "exit": {
                "_tag": "Failure",
                "cause": [{
                    "_tag": "Fail",
                    "error": {
                        "_tag": "EnvironmentAuthorizationError",
                        "message": "Session revoked"
                    }
                }]
            }
        });
        for frame in decode_server_frames(&auth_exit.to_string()).unwrap() {
            let step = driver.on_server_frame(frame);
            assert_eq!(step.fatal_auth_error.as_deref(), Some("Session revoked"));
        }
    }

    #[test]
    fn routes_p05_rpc_requests_and_decodes_results() {
        let mut driver = RpcProtocolDriver::new(Some("t1".to_owned()), "web");
        let _ = driver.on_socket_open();

        let search = driver.search_project_entries(7, "/repo".to_owned(), "math".to_owned(), 10);
        let search_id = match &search.outbound[0] {
            ClientFrame::Request { id, tag, .. } => {
                assert_eq!(tag, METHOD_PROJECTS_SEARCH_ENTRIES);
                id.clone()
            }
            other => panic!("expected request, got {other:?}"),
        };
        let search_exit = json!({
            "_tag": "Exit",
            "requestId": search_id,
            "exit": {
                "_tag": "Success",
                "value": {
                    "entries": [{ "path": "src/math.ts", "kind": "file" }],
                    "truncated": false
                }
            }
        });
        let step = driver.on_server_frame(
            decode_server_frames(&search_exit.to_string())
                .unwrap()
                .pop()
                .unwrap(),
        );
        assert!(matches!(
            step.events.first(),
            Some(TransportEvent::ProjectSearchResults { query_id: 7, entries })
                if entries.len() == 1 && entries[0].path == "src/math.ts"
        ));

        let secret = driver.answer_secret_request(
            "t1".to_owned(),
            "item-sec".to_owned(),
            &SecretAnswer::SaveSingle {
                secret: "never-log-me".to_owned(),
            },
        );
        let secret_id = match &secret.outbound[0] {
            ClientFrame::Request { id, tag, .. } => {
                assert_eq!(tag, METHOD_SECRETS_ANSWER_REQUEST);
                id.clone()
            }
            other => panic!("expected secret request, got {other:?}"),
        };
        let secret_exit = json!({
            "_tag": "Exit",
            "requestId": secret_id,
            "exit": { "_tag": "Success", "value": {} }
        });
        let sec_step = driver.on_server_frame(
            decode_server_frames(&secret_exit.to_string())
                .unwrap()
                .pop()
                .unwrap(),
        );
        assert!(matches!(
            sec_step.events.first(),
            Some(TransportEvent::SecretRequestAnswered {
                thread_id,
                turn_item_id,
                saved: true
            }) if thread_id == "t1" && turn_item_id == "item-sec"
        ));
    }
}
