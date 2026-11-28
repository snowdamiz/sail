//! Replays the frozen P01 v2 wire and Replay fixtures (`tests/migration/wire/incumbent-v2.json`
//! and `incumbent-replay-v2.json`) directly through the Rust `sail-client` wire, protocol driver,
//! and shared state reducer.

use sail_client::state::{ChatState, ConnectionPhase, PendingMessageDispatch, ThreadState};
use sail_client::transport::TransportEvent;
use sail_client::transport::protocol::RpcProtocolDriver;
use sail_client::wire::{
    AuthSessionState, ClientFrame, ConversationMessage, METHOD_DISPATCH_COMMAND,
    METHOD_SUBSCRIBE_SHELL, METHOD_SUBSCRIBE_THREAD, OrchestrationRun, RpcExit, RpcFailure,
    ServerFrame, ShellSnapshot, ShellStreamItem, ThreadProjection, ThreadShell, ThreadStreamItem,
    build_message_dispatch_command, build_run_interrupt_command, build_thread_stop_command,
    decode_server_frames, incumbent_fallback_url,
};
use serde_json::{Value, json};
use url::Url;

const INCUMBENT_V2_JSON: &str = include_str!("../../../tests/migration/wire/incumbent-v2.json");
const INCUMBENT_REPLAY_V2_JSON: &str =
    include_str!("../../../tests/migration/wire/incumbent-replay-v2.json");

#[test]
fn replays_incumbent_v2_http_and_socket_fixture_through_rust_client() {
    let fixture: Value = serde_json::from_str(INCUMBENT_V2_JSON).expect("parse incumbent-v2.json");

    // 1. Verify all HTTP 426 incompatible-protocol responses decode cleanly.
    let http_steps = fixture["http"].as_array().expect("http steps");
    let mut incompatible_count = 0;
    for step in http_steps {
        let status = step["status"].as_u64().unwrap() as u16;
        let body = serde_json::to_string(&step["body"]).unwrap();
        if status == 426 {
            incompatible_count += 1;
            let failure = RpcFailure::from_http_status(status, &body)
                .expect("426 must decode as ProtocolIncompatible");
            assert_eq!(
                failure,
                RpcFailure::ProtocolIncompatible {
                    message: "Update this client to one that supports orchestration protocol 2."
                        .to_owned(),
                    required_version: 2,
                }
            );
        } else {
            assert!(RpcFailure::from_http_status(status, &body).is_none());
        }
    }
    assert_eq!(incompatible_count, 3);

    // 2. Verify every WebSocket step in incumbent-v2.json round-trips through ClientFrame / ServerFrame.
    let mut shell = sail_client::state::ShellState::default();
    shell.apply_snapshot(ShellSnapshot {
        schema_version: 1,
        snapshot_sequence: 1,
        projects: vec![sail_client::wire::ProjectShell {
            id: "wire-project".to_owned(),
            title: "Wire fixture".to_owned(),
            workspace_root: "/tmp/wire".to_owned(),
        }],
        threads: Vec::new(),
        archived_threads: Vec::new(),
    });

    let steps = fixture["socket"]["steps"].as_array().expect("socket steps");
    let mut saw_not_found = false;
    let mut saw_scope_denial = false;
    let mut saw_interrupt_exit = false;
    let mut ack_count = 0;

    for step in steps {
        if let Some(send) = step.get("send") {
            let parsed: ClientFrame =
                serde_json::from_value(send.clone()).expect("ClientFrame decode");
            if matches!(parsed, ClientFrame::Ack { .. }) {
                ack_count += 1;
            }
            let reencoded: Value = serde_json::from_str(&parsed.to_json_text()).unwrap();
            assert_eq!(&reencoded, send);
        }
        if let Some(receive) = step.get("receive") {
            let raw = serde_json::to_string(receive).unwrap();
            let frames = decode_server_frames(&raw).expect("ServerFrame decode");
            assert_eq!(frames.len(), 1);
            match &frames[0] {
                ServerFrame::Pong => {}
                ServerFrame::Chunk { request_id, values } => {
                    assert_eq!(request_id, "4");
                    for value in values {
                        let item: ShellStreamItem =
                            serde_json::from_value(value.clone()).expect("ShellStreamItem decode");
                        shell.apply_item(item);
                    }
                }
                ServerFrame::Exit { request_id, exit } => match request_id.as_str() {
                    "1" => assert!(matches!(exit, RpcExit::Success { .. })),
                    "2" => {
                        let failure = RpcFailure::from_exit(exit).expect("expected failure");
                        assert!(matches!(
                            failure,
                            RpcFailure::GetThreadProjection {
                                ref thread_id,
                                not_found: true,
                                ..
                            } if thread_id == "wire-missing-thread"
                        ));
                        saw_not_found = true;
                    }
                    "3" => {
                        let failure = RpcFailure::from_exit(exit).expect("expected failure");
                        assert!(matches!(
                            failure,
                            RpcFailure::EnvironmentAuthorization {
                                ref required_scope,
                                ref required_permission,
                                ..
                            } if required_scope.as_deref() == Some("orchestration:operate")
                                && required_permission.as_deref() == Some("orchestration:operate")
                        ));
                        saw_scope_denial = true;
                    }
                    "4" => {
                        let failure = RpcFailure::from_exit(exit).expect("expected interrupt");
                        assert_eq!(failure, RpcFailure::Interrupted);
                        saw_interrupt_exit = true;
                    }
                    other => panic!("Unexpected requestId {other}"),
                },
                other => panic!("Unexpected server frame {other:?}"),
            }
        }
    }

    assert!(saw_not_found);
    assert!(saw_scope_denial);
    assert!(saw_interrupt_exit);
    assert_eq!(ack_count, 2);
    assert!(shell.synchronized);
    assert_eq!(shell.snapshot_sequence, 2);
    assert!(shell.projects.is_empty());
}

#[test]
fn replays_incumbent_replay_v2_across_disconnect_and_cursor_resume() {
    let fixture: Value =
        serde_json::from_str(INCUMBENT_REPLAY_V2_JSON).expect("parse incumbent-replay-v2.json");

    // 1. Command builder matches published `sendMessage` wire payload exactly.
    let expected_send = &fixture["sendMessage"];
    let built_send = build_message_dispatch_command(
        expected_send["commandId"].as_str().unwrap(),
        expected_send["threadId"].as_str().unwrap(),
        expected_send["messageId"].as_str().unwrap(),
        expected_send["text"].as_str().unwrap(),
        expected_send["creationSource"].as_str().unwrap(),
    );
    assert_eq!(&built_send, expected_send);

    // 2. Denied & cancelled exits decode to exact typed failures.
    let denied_exit: RpcExit =
        serde_json::from_value(fixture["expected"]["deniedExit"].clone()).unwrap();
    assert!(matches!(
        RpcFailure::from_exit(&denied_exit),
        Some(RpcFailure::EnvironmentAuthorization {
            required_scope: Some(ref s),
            ..
        }) if s == "orchestration:operate"
    ));
    let cancelled_exit: RpcExit =
        serde_json::from_value(fixture["expected"]["cancelledExit"].clone()).unwrap();
    assert_eq!(
        RpcFailure::from_exit(&cancelled_exit),
        Some(RpcFailure::Interrupted)
    );

    // 3. Replay snapshot -> streaming chunk -> disconnect -> cursor resume -> synchronized -> completed.
    let thread_id = fixture["createThread"]["threadId"].as_str().unwrap();
    let mut driver = RpcProtocolDriver::new(Some(thread_id.to_owned()), "web");
    let mut state = ChatState::new("Replay host", Some(thread_id.to_owned()));
    state.apply_session(AuthSessionState {
        authenticated: true,
        session_method: Some("bearer-access-token".to_owned()),
        scopes: vec![
            "orchestration:read".to_owned(),
            "orchestration:operate".to_owned(),
        ],
        permissions: Some(vec![
            "orchestration:read".to_owned(),
            "orchestration:operate".to_owned(),
        ]),
        expires_at: None,
    });
    state.mark_live();

    let open = driver.on_socket_open();
    assert_eq!(open.outbound.len(), 3);
    assert!(matches!(
        &open.outbound[1],
        ClientFrame::Request { tag, .. } if tag == METHOD_SUBSCRIBE_SHELL
    ));
    assert!(matches!(
        &open.outbound[2],
        ClientFrame::Request { id, tag, .. } if id == "3" && tag == METHOD_SUBSCRIBE_THREAD
    ));

    let initial_seq = fixture["publishedExamples"]["initialSnapshotSequence"]
        .as_u64()
        .unwrap();
    let initial_snapshot = json!({
        "_tag": "Chunk",
        "requestId": "3",
        "values": [
            {
                "kind": "snapshot",
                "snapshotSequence": initial_seq,
                "projection": {
                    "thread": {
                        "id": thread_id,
                        "projectId": "wire-replay-project",
                        "title": "Compatibility replay",
                        "modelSelection": { "instanceId": "devReplay", "model": "showcase" },
                        "runtimeMode": "full-access",
                        "interactionMode": "default"
                    },
                    "updatedAt": "2026-11-28T07:15:40.000Z",
                    "messages": [],
                    "runs": [],
                    "turnItems": [],
                    "visibleTurnItems": []
                }
            },
            fixture["publishedExamples"]["synchronized"]
        ]
    });
    for frame in decode_server_frames(&initial_snapshot.to_string()).unwrap() {
        let step = driver.on_server_frame(frame);
        assert_eq!(step.outbound, vec![ClientFrame::ack("3")]);
        for ev in step.events {
            if let TransportEvent::ThreadItem { thread_id, item } = ev {
                state.apply_thread_item(&thread_id, item);
            }
        }
    }
    assert_eq!(driver.thread_cursor(thread_id), Some(2));
    assert!(!state.is_stale());

    // Send prompt and receive accepted receipt (seq 10) + streaming assistant chunk at disconnect (seq 32).
    let send_step = driver.send_message(
        "wire-replay-send".to_owned(),
        thread_id.to_owned(),
        "wire-replay-message".to_owned(),
        "Give me a short tour".to_owned(),
    );
    assert!(matches!(
        &send_step.outbound[0],
        ClientFrame::Request { id, tag, .. } if id == "4" && tag == METHOD_DISPATCH_COMMAND
    ));
    state.pending_dispatch = Some(PendingMessageDispatch {
        command_id: "wire-replay-send".to_owned(),
        thread_id: thread_id.to_owned(),
        message_id: "wire-replay-message".to_owned(),
        text: "Give me a short tour".to_owned(),
        sent_on_wire: true,
    });

    let accepted_frame = json!({
        "_tag": "Exit",
        "requestId": "4",
        "exit": fixture["publishedExamples"]["acceptedExit"]
    });
    for frame in decode_server_frames(&accepted_frame.to_string()).unwrap() {
        let step = driver.on_server_frame(frame);
        for ev in step.events {
            if let TransportEvent::CommandAccepted {
                command_id,
                receipt,
            } = ev
            {
                state.record_command_accepted(&command_id, &receipt);
            }
        }
    }
    assert_eq!(state.last_receipt_sequence, Some(10));
    assert!(state.pending_dispatch.is_none());

    // Deliver user message (seq 10) and assistantAtDisconnect (seq 32).
    let pre_disconnect_chunk = json!({
        "_tag": "Chunk",
        "requestId": "3",
        "values": [
            {
                "kind": "event",
                "sequence": 10,
                "event": {
                    "id": "ev-user",
                    "threadId": thread_id,
                    "occurredAt": "2026-11-28T07:15:42.000Z",
                    "type": "message.updated",
                    "payload": {
                        "id": "wire-replay-message",
                        "role": "user",
                        "text": "Give me a short tour",
                        "streaming": false
                    }
                }
            },
            fixture["publishedExamples"]["assistantAtDisconnect"]
        ]
    });
    for frame in decode_server_frames(&pre_disconnect_chunk.to_string()).unwrap() {
        let step = driver.on_server_frame(frame);
        assert_eq!(step.outbound, vec![ClientFrame::ack("3")]);
        for ev in step.events {
            if let TransportEvent::ThreadItem { thread_id, item } = ev {
                state.apply_thread_item(&thread_id, item);
            }
        }
    }
    assert_eq!(driver.thread_cursor(thread_id), Some(32));

    // Simulate network disconnect between replay chunks!
    state.mark_disconnected(1, "socket reset".to_owned(), true);
    assert!(state.connection.is_offline());
    assert!(state.is_stale());

    // Reconnect: driver MUST subscribe with `afterSequence: 32`!
    let reopen = driver.on_socket_open();
    assert!(matches!(
        &reopen.outbound[2],
        ClientFrame::Request { id, tag, payload, .. }
            if id == "3"
                && tag == METHOD_SUBSCRIBE_THREAD
                && payload["threadId"] == thread_id
                && payload["afterSequence"] == 32
    ));

    // Duplicate seq 32 must be ignored, while resumedCompletion (seq 59) + synchronized + resumedIdle (seq 61) apply cleanly!
    let resumed_chunk = json!({
        "_tag": "Chunk",
        "requestId": "3",
        "values": [
            fixture["publishedExamples"]["assistantAtDisconnect"],
            fixture["publishedExamples"]["resumedCompletion"],
            fixture["publishedExamples"]["synchronized"],
            fixture["publishedExamples"]["resumedIdle"]
        ]
    });
    for frame in decode_server_frames(&resumed_chunk.to_string()).unwrap() {
        let step = driver.on_server_frame(frame);
        assert_eq!(step.outbound, vec![ClientFrame::ack("3")]);
        for ev in step.events {
            if let TransportEvent::ThreadItem { thread_id, item } = ev {
                state.apply_thread_item(&thread_id, item);
            }
        }
    }
    state.mark_live();

    assert_eq!(driver.thread_cursor(thread_id), Some(61));
    assert!(!state.is_stale());
    let thread = state.thread.as_ref().unwrap();
    assert_eq!(thread.sequence, 61);
    assert_eq!(thread.latest_run_status(), Some("completed"));
    let ordered = thread.ordered_messages();
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0].text, "Give me a short tour");
    assert_eq!(ordered[1].role, "assistant");
    assert!(ordered[1].text.contains("single math module"));
}

#[test]
fn stop_commands_and_incumbent_fallback_preserve_thread_and_stop_semantics() {
    let stop_cmd = build_thread_stop_command("stop-1", "thread-42");
    assert_eq!(
        stop_cmd,
        json!({
            "type": "thread.stop",
            "commandId": "stop-1",
            "threadId": "thread-42"
        })
    );

    let interrupt_cmd = build_run_interrupt_command("stop-2", "thread-42", "run-7");
    assert_eq!(
        interrupt_cmd,
        json!({
            "type": "run.interrupt",
            "commandId": "stop-2",
            "threadId": "thread-42",
            "runId": "run-7",
            "holdQueue": true
        })
    );

    let mut thread = ThreadState::new("thread-42");
    let proj = ThreadProjection {
        thread: ThreadShell {
            id: "thread-42".to_owned(),
            project_id: "proj-1".to_owned(),
            title: "Compatibility stop".to_owned(),
            updated_at: String::new(),
            created_at: String::new(),
            archived_at: None,
            deleted_at: None,
            model_selection: None,
            runtime_mode: None,
            interaction_mode: None,
        },
        updated_at: String::new(),
        messages: vec![ConversationMessage {
            id: "m1".to_owned(),
            role: "user".to_owned(),
            text: "Give me a short tour".to_owned(),
            streaming: false,
            run_id: Some("run-7".to_owned()),
            created_at: None,
            updated_at: None,
        }],
        runs: vec![OrchestrationRun {
            id: "run-7".to_owned(),
            thread_id: "thread-42".to_owned(),
            ordinal: 1,
            user_message_id: Some("m1".to_owned()),
            status: "running".to_owned(),
        }],
        turn_items: Vec::new(),
        visible_turn_items: Vec::new(),
    };
    thread.apply_item(ThreadStreamItem::Snapshot {
        snapshot_sequence: 5,
        projection: Box::new(proj),
        history_cursor: None,
        has_more_history: false,
    });
    assert_eq!(thread.active_run().map(|r| r.id.as_str()), Some("run-7"));

    // Run transitions to interrupted after Stop.
    let interrupted = ThreadStreamItem::from_value(json!({
        "kind": "event",
        "sequence": 6,
        "event": {
            "id": "ev-stop",
            "threadId": "thread-42",
            "occurredAt": "2026-11-28T07:15:50.000Z",
            "type": "run.updated",
            "payload": {
                "id": "run-7",
                "threadId": "thread-42",
                "ordinal": 1,
                "userMessageId": "m1",
                "status": "interrupted"
            }
        }
    }))
    .unwrap();
    thread.apply_item(interrupted);
    assert!(thread.active_run().is_none());
    assert_eq!(thread.latest_run_status(), Some("interrupted"));

    // Incumbent fallback preserves environment + selected thread.
    let incumbent = Url::parse("http://127.0.0.1:3773").unwrap();
    let fallback = incumbent_fallback_url(
        &incumbent,
        Some("env-local"),
        Some("thread-42"),
        Some("terminal"),
    )
    .unwrap();
    assert_eq!(
        fallback.as_str(),
        "http://127.0.0.1:3773/env-local/thread-42?panel=terminal"
    );

    // Revocation clears live state and enters Relink phase.
    let mut app = ChatState::new("Local", Some("thread-42".to_owned()));
    app.mark_revoked("revoked".to_owned());
    assert!(matches!(app.connection, ConnectionPhase::Revoked { .. }));
}
