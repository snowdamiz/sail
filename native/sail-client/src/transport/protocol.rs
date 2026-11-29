//! Shared Effect RPC v2 session driver: request IDs, chunk Acks, Interrupts,
//! cursor resume, heartbeat tracking, and typed failure decoding.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::transport::{TransportCommand, TransportEvent};
use crate::wire::{
    AttachmentUploadUrlResult, ChatAttachment, ClientFrame, DispatchMode,
    METHOD_ATTACHMENTS_CREATE_UPLOAD_URL, METHOD_ATTACHMENTS_DELETE, METHOD_DISPATCH_COMMAND,
    METHOD_FORCE_STOP_THREAD, METHOD_GET_TURN_ITEM, METHOD_PROJECTS_SEARCH_ENTRIES,
    METHOD_SECRETS_ANSWER_REQUEST, METHOD_SERVER_GET_CONFIG, METHOD_SUBSCRIBE_SHELL,
    METHOD_SUBSCRIBE_THREAD, ModelSelection, ProjectSearchEntry, RpcExit, RpcFailure, SecretAnswer,
    ServerFrame, ShellStreamItem, ThreadStreamItem, TurnItem,
    build_attachments_create_upload_url_payload, build_attachments_delete_payload,
    build_force_stop_thread_payload, build_get_turn_item_payload,
    build_message_dispatch_command_full, build_projects_search_entries_payload,
    build_run_interrupt_command, build_secrets_answer_request_payload, build_thread_stop_command,
    subscribe_shell_payload, subscribe_thread_payload,
};
use crate::wire_p06::{
    BoatStreamEvent, METHOD_BOATS_INVOKE, METHOD_PROJECTS_MUTATE, METHOD_PROVIDER_AUTH_LOGOUT,
    METHOD_PROVIDER_AUTH_START, METHOD_SCHEDULED_TASKS_DELETE, METHOD_SCHEDULED_TASKS_RUN_NOW,
    METHOD_SCHEDULED_TASKS_SET_ENABLED, METHOD_SCHEDULED_TASKS_SUBSCRIBE,
    METHOD_SERVER_REFRESH_PROVIDERS, METHOD_SERVER_REMOVE_KEYBINDING,
    METHOD_SERVER_UPDATE_SETTINGS, METHOD_SERVER_UPSERT_KEYBINDING, METHOD_SUBSCRIBE_BOATS,
    METHOD_SUBSCRIBE_SERVER_CONFIG, METHOD_VCS_CREATE_WORKTREE, METHOD_VCS_LIST_REFS,
    METHOD_VCS_REMOVE_WORKTREE, ScheduledTaskStreamEvent, ServerConfigSnapshot,
    ServerConfigStreamItem, build_boats_invoke_payload, build_remove_keybinding_payload,
    build_scheduled_task_delete_payload, build_scheduled_task_run_now_payload,
    build_scheduled_task_set_enabled_payload, build_update_client_preferences_payload,
    build_upsert_keybinding_payload, build_vcs_create_worktree_payload,
    build_vcs_list_refs_payload, build_vcs_remove_worktree_payload,
    parse_client_preferences_from_settings, parse_created_worktree, parse_keybinding_rules,
    parse_vcs_refs_result,
};

#[derive(Debug, Clone)]
enum RequestKind {
    ServerConfig,
    ServerConfigStream,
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
        item_id: String,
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
    // P06 single-WS RPCs & streams
    UpdateClientPreferences,
    UpsertKeybinding,
    RemoveKeybinding,
    RefreshProviders,
    ProjectsMutate {
        command_id: String,
    },
    VcsListRefs {
        cwd: String,
    },
    VcsCreateWorktree {
        cwd: String,
    },
    VcsRemoveWorktree {
        cwd: String,
        path: String,
    },
    BoatsStream,
    BoatsInvoke {
        command: String,
    },
    ScheduledTasksStream,
    ScheduledTaskAction,
    ProviderAuth {
        instance_id: String,
        action: &'static str,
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
    config_stream_request_id: Option<String>,
    boats_stream_request_id: Option<String>,
    scheduled_tasks_stream_request_id: Option<String>,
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
            config_stream_request_id: None,
            boats_stream_request_id: None,
            scheduled_tasks_stream_request_id: None,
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

    /// Resets cursors when switching to a different environment.
    pub fn reset_for_environment_switch(&mut self) {
        self.shell_sequence = None;
        self.thread_sequences.clear();
        self.pending_send = None;
    }

    /// Called right after a new WebSocket connection opens.
    /// Resets per-socket request IDs while preserving monotonic replay cursors.
    pub fn on_socket_open(&mut self) -> DriverStep {
        self.next_id = 1;
        self.in_flight.clear();
        self.shell_request_id = None;
        self.thread_request_id = None;
        self.config_stream_request_id = None;
        self.boats_stream_request_id = None;
        self.scheduled_tasks_stream_request_id = None;

        let mut step = DriverStep::default();

        // 1. Fetch server config (environment ID, label, capabilities, providers, settings, keybindings).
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

    fn start_server_config_subscription(&mut self, step: &mut DriverStep) {
        if let Some(old_id) = self.config_stream_request_id.take() {
            self.in_flight.remove(&old_id);
            step.outbound.push(ClientFrame::interrupt(old_id));
        }
        let req_id = self.alloc_id();
        self.config_stream_request_id = Some(req_id.clone());
        self.in_flight
            .insert(req_id.clone(), RequestKind::ServerConfigStream);
        step.outbound.push(ClientFrame::request(
            req_id,
            METHOD_SUBSCRIBE_SERVER_CONFIG,
            json!({}),
        ));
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
        for slot in [
            &mut self.thread_request_id,
            &mut self.shell_request_id,
            &mut self.config_stream_request_id,
            &mut self.boats_stream_request_id,
            &mut self.scheduled_tasks_stream_request_id,
        ] {
            if let Some(id) = slot.take() {
                self.in_flight.remove(&id);
                frames.push(ClientFrame::interrupt(id));
            }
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

    pub fn force_stop_thread(&mut self, thread_id: String, run_id: Option<String>) -> DriverStep {
        let mut step = DriverStep::default();
        let req_id = self.alloc_id();
        let payload = build_force_stop_thread_payload(&thread_id, run_id.as_deref());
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
        self.in_flight.insert(
            req_id.clone(),
            RequestKind::GetTurnItem { thread_id, item_id },
        );
        step.outbound
            .push(ClientFrame::request(req_id, METHOD_GET_TURN_ITEM, payload));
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

    /// Multiplexes all P06 RPC requests & subscriptions over the single active WebSocket.
    /// Returns `None` for non-P06 or socket-lifecycle commands.
    pub fn handle_p06_command(&mut self, cmd: &TransportCommand) -> Option<DriverStep> {
        let mut step = DriverStep::default();
        match cmd {
            TransportCommand::UpdateClientPreferences {
                writer_id,
                sequence,
                changes,
                initialize,
            } => {
                let req_id = self.alloc_id();
                let payload = build_update_client_preferences_payload(
                    writer_id,
                    *sequence,
                    changes,
                    initialize.as_ref(),
                );
                self.in_flight
                    .insert(req_id.clone(), RequestKind::UpdateClientPreferences);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SERVER_UPDATE_SETTINGS,
                    payload,
                ));
                Some(step)
            }
            TransportCommand::UpsertKeybinding { rule, replace } => {
                let req_id = self.alloc_id();
                let payload = build_upsert_keybinding_payload(rule, replace.as_ref());
                self.in_flight
                    .insert(req_id.clone(), RequestKind::UpsertKeybinding);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SERVER_UPSERT_KEYBINDING,
                    payload,
                ));
                Some(step)
            }
            TransportCommand::RemoveKeybinding { rule } => {
                let req_id = self.alloc_id();
                let payload = build_remove_keybinding_payload(rule);
                self.in_flight
                    .insert(req_id.clone(), RequestKind::RemoveKeybinding);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SERVER_REMOVE_KEYBINDING,
                    payload,
                ));
                Some(step)
            }
            TransportCommand::RefreshProviders => {
                let req_id = self.alloc_id();
                self.in_flight
                    .insert(req_id.clone(), RequestKind::RefreshProviders);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SERVER_REFRESH_PROVIDERS,
                    json!({ "fresh": true }),
                ));
                Some(step)
            }
            TransportCommand::ProjectsMutate {
                command_id,
                payload,
            } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::ProjectsMutate {
                        command_id: command_id.clone(),
                    },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_PROJECTS_MUTATE,
                    payload.clone(),
                ));
                Some(step)
            }
            TransportCommand::VcsListRefs { cwd } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::VcsListRefs { cwd: cwd.clone() },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_VCS_LIST_REFS,
                    build_vcs_list_refs_payload(cwd),
                ));
                Some(step)
            }
            TransportCommand::VcsCreateWorktree {
                cwd,
                ref_name,
                new_ref_name,
                base_ref_name,
            } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::VcsCreateWorktree { cwd: cwd.clone() },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_VCS_CREATE_WORKTREE,
                    build_vcs_create_worktree_payload(
                        cwd,
                        ref_name,
                        new_ref_name.as_deref(),
                        base_ref_name.as_deref(),
                    ),
                ));
                Some(step)
            }
            TransportCommand::VcsRemoveWorktree { cwd, path, force } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::VcsRemoveWorktree {
                        cwd: cwd.clone(),
                        path: path.clone(),
                    },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_VCS_REMOVE_WORKTREE,
                    build_vcs_remove_worktree_payload(cwd, path, *force),
                ));
                Some(step)
            }
            TransportCommand::SubscribeBoats => {
                if let Some(old_id) = self.boats_stream_request_id.take() {
                    self.in_flight.remove(&old_id);
                    step.outbound.push(ClientFrame::interrupt(old_id));
                }
                let req_id = self.alloc_id();
                self.boats_stream_request_id = Some(req_id.clone());
                self.in_flight
                    .insert(req_id.clone(), RequestKind::BoatsStream);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SUBSCRIBE_BOATS,
                    json!({}),
                ));
                Some(step)
            }
            TransportCommand::BoatsInvoke { command, args } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::BoatsInvoke {
                        command: command.clone(),
                    },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_BOATS_INVOKE,
                    build_boats_invoke_payload(command, args.clone()),
                ));
                Some(step)
            }
            TransportCommand::SubscribeScheduledTasks => {
                if let Some(old_id) = self.scheduled_tasks_stream_request_id.take() {
                    self.in_flight.remove(&old_id);
                    step.outbound.push(ClientFrame::interrupt(old_id));
                }
                let req_id = self.alloc_id();
                self.scheduled_tasks_stream_request_id = Some(req_id.clone());
                self.in_flight
                    .insert(req_id.clone(), RequestKind::ScheduledTasksStream);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SCHEDULED_TASKS_SUBSCRIBE,
                    json!({}),
                ));
                Some(step)
            }
            TransportCommand::ScheduledTaskSetEnabled { task_id, enabled } => {
                let req_id = self.alloc_id();
                self.in_flight
                    .insert(req_id.clone(), RequestKind::ScheduledTaskAction);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SCHEDULED_TASKS_SET_ENABLED,
                    build_scheduled_task_set_enabled_payload(task_id, *enabled),
                ));
                Some(step)
            }
            TransportCommand::ScheduledTaskRunNow { task_id } => {
                let req_id = self.alloc_id();
                self.in_flight
                    .insert(req_id.clone(), RequestKind::ScheduledTaskAction);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SCHEDULED_TASKS_RUN_NOW,
                    build_scheduled_task_run_now_payload(task_id),
                ));
                Some(step)
            }
            TransportCommand::ScheduledTaskDelete { task_id } => {
                let req_id = self.alloc_id();
                self.in_flight
                    .insert(req_id.clone(), RequestKind::ScheduledTaskAction);
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_SCHEDULED_TASKS_DELETE,
                    build_scheduled_task_delete_payload(task_id),
                ));
                Some(step)
            }
            TransportCommand::ProviderAuthStart { instance_id } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::ProviderAuth {
                        instance_id: instance_id.clone(),
                        action: "start",
                    },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_PROVIDER_AUTH_START,
                    json!({ "instanceId": instance_id }),
                ));
                Some(step)
            }
            TransportCommand::ProviderAuthLogout { instance_id } => {
                let req_id = self.alloc_id();
                self.in_flight.insert(
                    req_id.clone(),
                    RequestKind::ProviderAuth {
                        instance_id: instance_id.clone(),
                        action: "logout",
                    },
                );
                step.outbound.push(ClientFrame::request(
                    req_id,
                    METHOD_PROVIDER_AUTH_LOGOUT,
                    json!({ "instanceId": instance_id }),
                ));
                Some(step)
            }
            _ => None,
        }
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
                    RequestKind::ServerConfigStream => {
                        for val in values {
                            let item = ServerConfigStreamItem::from_value(&val);
                            if !matches!(item, ServerConfigStreamItem::Unknown) {
                                step.events.push(TransportEvent::ServerConfigEvent(item));
                            }
                        }
                    }
                    RequestKind::BoatsStream => {
                        for val in values {
                            let ev = BoatStreamEvent::from_value(&val);
                            if !matches!(ev, BoatStreamEvent::Unknown) {
                                step.events.push(TransportEvent::BoatEvent(ev));
                            }
                        }
                    }
                    RequestKind::ScheduledTasksStream => {
                        for val in values {
                            let ev = ScheduledTaskStreamEvent::from_value(&val);
                            if !matches!(ev, ScheduledTaskStreamEvent::Unknown) {
                                step.events.push(TransportEvent::ScheduledTaskEvent(ev));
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
                if self.config_stream_request_id.as_deref() == Some(request_id.as_str()) {
                    self.config_stream_request_id = None;
                }
                if self.boats_stream_request_id.as_deref() == Some(request_id.as_str()) {
                    self.boats_stream_request_id = None;
                }
                if self.scheduled_tasks_stream_request_id.as_deref() == Some(request_id.as_str()) {
                    self.scheduled_tasks_stream_request_id = None;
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
                    let snapshot = ServerConfigSnapshot::from_value(&value);
                    step.events.push(TransportEvent::EnvironmentInfo(
                        snapshot.environment.clone(),
                    ));
                    step.events
                        .push(TransportEvent::ServerConfigLoaded(Box::new(snapshot)));
                    // Multiplex live config stream on the same single WebSocket.
                    self.start_server_config_subscription(step);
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
            RequestKind::DispatchCommand { command_id }
            | RequestKind::ProjectsMutate { command_id } => match exit {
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
            RequestKind::ForceStopThread
            | RequestKind::RefreshProviders
            | RequestKind::ScheduledTaskAction => {
                if let Some(failure) = RpcFailure::from_exit(&exit)
                    && !matches!(failure, RpcFailure::Interrupted)
                {
                    step.events.push(TransportEvent::CommandFailed {
                        command_id: String::new(),
                        failure,
                    });
                }
            }
            RequestKind::UpdateClientPreferences => match exit {
                RpcExit::Success { value } => {
                    let (revision, values) = parse_client_preferences_from_settings(&value);
                    step.events
                        .push(TransportEvent::ClientPreferencesSynced { revision, values });
                }
                RpcExit::Failure { .. } => {
                    if let Some(failure) = RpcFailure::from_exit(&exit)
                        && !matches!(failure, RpcFailure::Interrupted)
                    {
                        step.events.push(TransportEvent::CommandFailed {
                            command_id: String::new(),
                            failure,
                        });
                    }
                }
            },
            RequestKind::UpsertKeybinding | RequestKind::RemoveKeybinding => match exit {
                RpcExit::Success { value } => {
                    let rules = parse_keybinding_rules(value.get("keybindings"));
                    step.events.push(TransportEvent::KeybindingsUpdated(rules));
                }
                RpcExit::Failure { .. } => {
                    if let Some(failure) = RpcFailure::from_exit(&exit)
                        && !matches!(failure, RpcFailure::Interrupted)
                    {
                        step.events.push(TransportEvent::CommandFailed {
                            command_id: String::new(),
                            failure,
                        });
                    }
                }
            },
            RequestKind::VcsListRefs { cwd } => match exit {
                RpcExit::Success { value } => {
                    let (refs, worktrees) = parse_vcs_refs_result(&value);
                    step.events.push(TransportEvent::VcsRefsLoaded {
                        cwd,
                        refs,
                        worktrees,
                    });
                }
                RpcExit::Failure { .. } => {
                    let message = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| "Could not list git refs.".to_owned());
                    step.events
                        .push(TransportEvent::WorktreeError { cwd, message });
                }
            },
            RequestKind::VcsCreateWorktree { cwd } => match exit {
                RpcExit::Success { value } => {
                    if let Some(worktree) = parse_created_worktree(&value) {
                        step.events
                            .push(TransportEvent::WorktreeCreated { cwd, worktree });
                    }
                }
                RpcExit::Failure { .. } => {
                    let message = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| "Could not create worktree.".to_owned());
                    step.events
                        .push(TransportEvent::WorktreeError { cwd, message });
                }
            },
            RequestKind::VcsRemoveWorktree { cwd, path } => match exit {
                RpcExit::Success { .. } => {
                    step.events
                        .push(TransportEvent::WorktreeRemoved { cwd, path });
                }
                RpcExit::Failure { .. } => {
                    let message = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| "Could not remove worktree.".to_owned());
                    step.events
                        .push(TransportEvent::WorktreeError { cwd, message });
                }
            },
            RequestKind::BoatsInvoke { command } => match exit {
                RpcExit::Success { value } => {
                    step.events.push(TransportEvent::BoatInvokeResult {
                        command,
                        result: value,
                    });
                }
                RpcExit::Failure { .. } => {
                    let message = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| format!("Boat command `{command}` failed."));
                    step.events
                        .push(TransportEvent::BoatInvokeFailed { command, message });
                }
            },
            RequestKind::ProviderAuth {
                instance_id,
                action,
            } => match exit {
                RpcExit::Success { .. } => {
                    step.events.push(TransportEvent::ProviderAuthUpdated {
                        instance_id,
                        message: format!("Provider auth `{action}` completed."),
                    });
                }
                RpcExit::Failure { .. } => {
                    let message = RpcFailure::from_exit(&exit)
                        .map(|f| f.display_message())
                        .unwrap_or_else(|| format!("Provider auth `{action}` failed."));
                    step.events.push(TransportEvent::ProviderAuthUpdated {
                        instance_id,
                        message,
                    });
                }
            },
            RequestKind::GetTurnItem { thread_id, item_id } => {
                if let RpcExit::Success { value } = &exit {
                    let item_val = value.get("item").unwrap_or(value);
                    if let Ok(item) = serde_json::from_value::<TurnItem>(item_val.clone())
                        && item.id == item_id
                        && item.thread_id == thread_id
                    {
                        step.events.push(TransportEvent::TurnItemLoaded {
                            thread_id: thread_id.clone(),
                            item: Box::new(item),
                        });
                        return;
                    }
                }
                let message = RpcFailure::from_exit(&exit)
                    .map(|failure| failure.display_message())
                    .unwrap_or_else(|| "No recorded item is available.".to_owned());
                step.events.push(TransportEvent::TurnItemLoadFailed {
                    thread_id,
                    item_id,
                    message,
                });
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
            RequestKind::ServerConfigStream
            | RequestKind::BoatsStream
            | RequestKind::ScheduledTasksStream => {
                // Optional auxiliary streams degrade gracefully if unsupported by a server build.
            }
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
    use crate::keybindings::KeybindingRule;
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
    fn turn_item_detail_replies_are_bound_to_the_requested_item() {
        let mut driver = RpcProtocolDriver::new(Some("t1".to_owned()), "web");
        let _ = driver.on_socket_open();
        for (item, expected) in [
            (
                json!({"id":"file-1","threadId":"t1","type":"file_change","fileName":"sample.ts","diffStr":"@@ -1 +1 @@\n-a\n+b"}),
                true,
            ),
            (
                json!({"id":"file-2","threadId":"t1","type":"file_change","fileName":"other.ts"}),
                false,
            ),
            (
                json!({"id":"file-1","threadId":"other","type":"file_change","fileName":"other.ts"}),
                false,
            ),
            (Value::Null, false),
        ] {
            let request = driver.load_turn_item("t1".to_owned(), "file-1".to_owned());
            let ClientFrame::Request {
                id, tag, payload, ..
            } = &request.outbound[0]
            else {
                panic!("expected request")
            };
            assert_eq!(tag, METHOD_GET_TURN_ITEM);
            assert_eq!(payload["threadId"], "t1");
            assert_eq!(payload["itemId"], "file-1");
            let reply = json!({"_tag":"Exit","requestId":id,"exit":{"_tag":"Success","value":{"item":item}}});
            let step = driver.on_server_frame(
                decode_server_frames(&reply.to_string())
                    .unwrap()
                    .pop()
                    .unwrap(),
            );
            if expected {
                assert!(
                    matches!(step.events.first(), Some(TransportEvent::TurnItemLoaded { thread_id, item }) if thread_id == "t1" && item.id == "file-1" && item.diff_str.is_some())
                );
            } else {
                assert!(
                    matches!(step.events.first(), Some(TransportEvent::TurnItemLoadFailed { thread_id, item_id, .. }) if thread_id == "t1" && item_id == "file-1")
                );
            }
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

    #[test]
    fn multiplexes_p06_config_sync_worktrees_keybindings_and_boats_over_single_ws() {
        let mut driver = RpcProtocolDriver::new(None, "desktop");
        let _ = driver.on_socket_open();

        // Server config exit automatically subscribes to `subscribeServerConfig` on the same WS.
        let cfg_exit = json!({
            "_tag": "Exit",
            "requestId": "1",
            "exit": {
                "_tag": "Success",
                "value": {
                    "environment": { "environmentId": "env-1", "label": "Local" },
                    "settings": { "clientPreferences": { "revision": 2, "values": { "timestampFormat": "24-hour" } } },
                    "keybindings": [{ "command": "commandPalette.toggle", "key": "mod+p" }]
                }
            }
        });
        let step = driver.on_server_frame(
            decode_server_frames(&cfg_exit.to_string())
                .unwrap()
                .pop()
                .unwrap(),
        );
        assert!(step.outbound.iter().any(|f| matches!(
            f,
            ClientFrame::Request { tag, .. } if tag == METHOD_SUBSCRIBE_SERVER_CONFIG
        )));
        assert!(
            step.events
                .iter()
                .any(|e| matches!(e, TransportEvent::ServerConfigLoaded(_)))
        );

        // Keybinding upsert over the same socket.
        let kb_cmd = TransportCommand::UpsertKeybinding {
            rule: KeybindingRule {
                key: "mod+shift+k".to_owned(),
                command: "commandPalette.toggle".to_owned(),
                when: None,
            },
            replace: None,
        };
        let kb_step = driver.handle_p06_command(&kb_cmd).expect("handled");
        let kb_id = match &kb_step.outbound[0] {
            ClientFrame::Request { id, tag, .. } => {
                assert_eq!(tag, METHOD_SERVER_UPSERT_KEYBINDING);
                id.clone()
            }
            other => panic!("unexpected {other:?}"),
        };
        let kb_exit = json!({
            "_tag": "Exit",
            "requestId": kb_id,
            "exit": {
                "_tag": "Success",
                "value": {
                    "keybindings": [{ "command": "commandPalette.toggle", "key": "mod+shift+k" }]
                }
            }
        });
        let kb_res = driver.on_server_frame(
            decode_server_frames(&kb_exit.to_string())
                .unwrap()
                .pop()
                .unwrap(),
        );
        assert!(matches!(
            kb_res.events.first(),
            Some(TransportEvent::KeybindingsUpdated(rules)) if rules.len() == 1
        ));

        // Worktree create over the same socket.
        let wt_cmd = TransportCommand::VcsCreateWorktree {
            cwd: "/tmp/repo".to_owned(),
            ref_name: "main".to_owned(),
            new_ref_name: Some("t3/test-wt".to_owned()),
            base_ref_name: None,
        };
        let wt_step = driver.handle_p06_command(&wt_cmd).expect("handled");
        assert!(matches!(
            &wt_step.outbound[0],
            ClientFrame::Request { tag, payload, .. }
                if tag == METHOD_VCS_CREATE_WORKTREE && payload["path"].is_null()
        ));
    }
}
