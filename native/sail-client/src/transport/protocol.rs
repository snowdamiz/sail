//! Shared Effect RPC v2 session driver: request IDs, chunk Acks, Interrupts,
//! cursor resume, heartbeat tracking, and typed failure decoding.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::transport::TransportEvent;
use crate::wire::{
    ClientFrame, METHOD_DISPATCH_COMMAND, METHOD_SERVER_GET_CONFIG, METHOD_SUBSCRIBE_SHELL,
    METHOD_SUBSCRIBE_THREAD, RpcExit, RpcFailure, ServerEnvironmentInfo, ServerFrame,
    ShellStreamItem, ThreadStreamItem, build_message_dispatch_command, build_run_interrupt_command,
    build_thread_stop_command, subscribe_shell_payload, subscribe_thread_payload,
};

#[derive(Debug, Clone)]
enum RequestKind {
    ServerConfig,
    ShellStream,
    ThreadStream { thread_id: String },
    DispatchCommand { command_id: String },
}

#[derive(Debug, Clone)]
pub struct PendingSend {
    pub command_id: String,
    pub thread_id: String,
    pub message_id: String,
    pub text: String,
    pub creation_source: String,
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

        // 1. Fetch server config (environment ID, label, threadStop capability).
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
        let mut step = DriverStep::default();
        let payload = build_message_dispatch_command(
            &command_id,
            &thread_id,
            &message_id,
            &text,
            &self.creation_source,
        );
        self.pending_send = Some(PendingSend {
            command_id: command_id.clone(),
            thread_id,
            message_id,
            text,
            creation_source: self.creation_source.clone(),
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

    pub fn stop_thread(
        &mut self,
        command_id: String,
        thread_id: String,
        active_run_id: Option<String>,
        supports_thread_stop: bool,
    ) -> DriverStep {
        let mut step = DriverStep::default();
        let payload = if supports_thread_stop || active_run_id.is_none() {
            build_thread_stop_command(&command_id, &thread_id)
        } else {
            build_run_interrupt_command(
                &command_id,
                &thread_id,
                active_run_id.as_deref().unwrap_or_default(),
            )
        };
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
                    let payload = build_message_dispatch_command(
                        &pending.command_id,
                        &pending.thread_id,
                        &pending.message_id,
                        &pending.text,
                        &pending.creation_source,
                    );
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
                        payload,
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

        // Incoming thread snapshot chunk must elicit Ack for requestId "3".
        let frames = decode_server_frames(
            r#"{"_tag":"Chunk","requestId":"3","values":[{"kind":"snapshot","snapshotSequence":4,"projection":{"thread":{"id":"thread-a","projectId":"p1","title":"A"},"updatedAt":"2026-11-28T00:00:00Z","messages":[],"runs":[],"turnItems":[],"visibleTurnItems":[]}},{"kind":"synchronized"}]}"#,
        )
        .unwrap();
        let step = driver.on_server_frame(frames[0].clone());
        assert_eq!(step.outbound, vec![ClientFrame::ack("3")]);
        assert_eq!(driver.thread_cursor("thread-a"), Some(4));

        // Switching threads interrupts request "3" and opens request "4".
        let switched = driver.select_thread("thread-b".to_owned(), None);
        assert_eq!(switched.outbound[0], ClientFrame::interrupt("3"));
        assert!(matches!(
            &switched.outbound[1],
            ClientFrame::Request { id, tag, payload, .. }
                if id == "4" && tag == METHOD_SUBSCRIBE_THREAD && payload["threadId"] == "thread-b"
        ));

        // Reconnecting resumes both shell and thread from their saved cursors.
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

        // Simulate disconnect before Exit arrives, then reconnect.
        let _reopen = driver.on_socket_open();

        // Resumed stream delivers message "msg-once" -> settles pending send.
        let msg_frame = decode_server_frames(
            r#"{"_tag":"Chunk","requestId":"3","values":[{"kind":"event","sequence":9,"event":{"id":"e9","threadId":"t1","occurredAt":"2026-11-28T00:00:00Z","type":"message.updated","payload":{"id":"msg-once","role":"user","text":"hello","streaming":false}}},{"kind":"synchronized"}]}"#,
        )
        .unwrap();
        let step = driver.on_server_frame(msg_frame[0].clone());
        // Only Ack is sent — NO duplicate dispatchCommand!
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

        // Advance thread-a cursor to 10.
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

        // Selecting thread-a with after_sequence = None clears stale cursor and requests a snapshot.
        let _ = driver.select_thread("thread-b".to_owned(), None);
        let reselect = driver.select_thread("thread-a".to_owned(), None);
        assert_eq!(driver.thread_cursor("thread-a"), None);
        assert!(matches!(
            reselect.outbound.last(),
            Some(ClientFrame::Request { tag, payload, .. })
                if tag == METHOD_SUBSCRIBE_THREAD && payload.get("afterSequence").is_none()
        ));

        // Queueing a selection while disconnected ensures reconnect subscribes to thread-c.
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

        // Late chunk arriving for interrupted requestId "3" must not be Acked.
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

        // Auth failure on ServerConfig (requestId "1") must set fatal_auth_error.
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
}
