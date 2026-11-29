//! Browser WASM HTTP (cookie/bearer) + Effect RPC v2 WebSocket transport adapter.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures_channel::{mpsc, oneshot};
use futures_util::{FutureExt, StreamExt};
use url::Url;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    CloseEvent, ErrorEvent, Headers, MessageEvent, Request, RequestCredentials, RequestInit,
    RequestMode, Response, WebSocket,
};

use crate::connection::verify_route_identity_and_scopes;
use crate::transport::protocol::RpcProtocolDriver;
use crate::transport::{
    ClientLaunchConfig, HEARTBEAT_INTERVAL, SILENCE_TIMEOUT, TransportCommand, TransportEvent,
    TransportHandle,
};
use crate::wire::{
    AUTH_BROWSER_SESSION_PATH, AUTH_SESSION_PATH, AuthSessionState, BrowserSessionRequest,
    ChatAttachment, ClientFrame, RpcFailure, SCOPE_ORCHESTRATION_READ, WS_TICKET_LEGACY_PATH,
    WS_TICKET_RPC_PATH, WebSocketTicketResponse, decode_server_frames, endpoint_url, rpc_ws_url,
};
use crate::wire_p06::{
    AUTH_CLIENTS_REVOKE_PATH, EnvironmentDiscoveryDocument, WELL_KNOWN_ENVIRONMENT_PATH,
};

struct StagedUpload {
    name: String,
    mime_type: String,
    bytes: Vec<u8>,
}

struct WasmRouteState {
    base_url: Url,
    expected_environment_id: Option<String>,
    bearer_token: Option<String>,
    pending_credential: Option<String>,
    route_switched: bool,
}

pub fn spawn_wasm_transport(config: ClientLaunchConfig) -> TransportHandle {
    let (cmd_tx, cmd_rx) = mpsc::unbounded();
    let (evt_tx, evt_rx) = mpsc::unbounded();

    wasm_bindgen_futures::spawn_local(run_wasm_loop(config, cmd_rx, evt_tx));

    TransportHandle {
        tx: cmd_tx,
        rx: evt_rx,
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

fn is_supported_image_mime(mime: &str) -> bool {
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

fn resolve_same_origin_url(base_url: &Url, relative_url: &str) -> Result<Url, String> {
    let resolved = base_url
        .join(relative_url)
        .map_err(|err| format!("Invalid attachment upload URL: {err}"))?;
    if resolved.origin() != base_url.origin() {
        return Err("Refusing cross-origin attachment upload URL".to_owned());
    }
    Ok(resolved)
}

pub fn open_incumbent_url(url: &Url) -> anyhow::Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        anyhow::bail!("Refusing to navigate to non-HTTP(S) incumbent URL");
    }
    if !url.username().is_empty() || url.password().is_some() {
        anyhow::bail!("Refusing to navigate to incumbent URL containing credentials");
    }
    let window = web_sys::window().ok_or_else(|| anyhow::anyhow!("No browser window"))?;
    let current_href = window
        .location()
        .href()
        .map_err(|err| anyhow::anyhow!("Cannot read window location: {err:?}"))?;
    let current = Url::parse(&current_href)?;
    let same_origin = current.origin() == url.origin();
    let loopback_dev = current.host_str().is_some_and(is_loopback_host)
        && url.host_str().is_some_and(is_loopback_host);
    if !same_origin && !loopback_dev {
        anyhow::bail!("Refusing to navigate to disallowed cross-origin incumbent URL");
    }
    window
        .location()
        .assign(url.as_str())
        .map_err(|err| anyhow::anyhow!("Navigation failed: {err:?}"))?;
    Ok(())
}

enum WsInbound {
    Open,
    Text(String),
    Closed { code: u16, reason: String },
    Error(String),
}

enum AuthOutcome {
    Ready {
        session: AuthSessionState,
        ws_url: Url,
    },
    Revoked(String),
    RouteVerificationFailed(String),
    Incompatible {
        message: String,
        required_version: u32,
    },
    Transient {
        reason: String,
        offline: bool,
    },
}

async fn run_wasm_loop(
    config: ClientLaunchConfig,
    mut cmd_rx: mpsc::UnboundedReceiver<TransportCommand>,
    evt_tx: mpsc::UnboundedSender<TransportEvent>,
) {
    let initial_base_url = match config.parsed_server_url() {
        Ok(url) => url,
        Err(error) => {
            let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                attempt: 1,
                reason: error.to_string(),
                offline: true,
            });
            return;
        }
    };

    let mut route = WasmRouteState {
        base_url: initial_base_url,
        expected_environment_id: config.environment_id.clone(),
        bearer_token: config.token.clone(),
        pending_credential: config.credential.clone(),
        route_switched: false,
    };
    let mut driver = RpcProtocolDriver::new(config.thread_id.clone(), "web");
    let mut staged_uploads: HashMap<String, StagedUpload> = HashMap::new();
    let mut attempt: u32 = 0;
    let mut start_revoked = config.start_revoked.clone();

    loop {
        if let Some(reason) = start_revoked.take() {
            let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
            if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                return;
            }
            continue;
        }
        if route.route_switched {
            driver = RpcProtocolDriver::new(None, "web");
            route.route_switched = false;
        }

        // 1. Exchange pairing credential for browser session cookie via /api/auth/browser-session.
        if let Some(credential) = route.pending_credential.take() {
            route.bearer_token = None;
            let _ = evt_tx.unbounded_send(TransportEvent::Pairing);
            match create_browser_session(&route.base_url, &credential).await {
                Ok(()) => {
                    attempt = 0;
                }
                Err(message) => {
                    let _ = evt_tx.unbounded_send(TransportEvent::PairingFailed {
                        message: message.clone(),
                    });
                    let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason: message });
                    if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                        return;
                    }
                    continue;
                }
            }
        }

        let _ = evt_tx.unbounded_send(TransportEvent::Connecting);

        // 2. Verify host identity, browser session (or bearer token), and resolve RPC socket URL.
        // Race against `cmd_rx` so switching away from a slow/unreachable host preempts immediately.
        let auth_outcome = {
            let prep_url = route.base_url.clone();
            let prep_bearer = route.bearer_token.clone();
            let prep_expected = route.expected_environment_id.clone();
            let mut prep = Box::pin(
                async move {
                    prepare_wasm_connection(
                        &prep_url,
                        prep_bearer.as_deref(),
                        prep_expected.as_deref(),
                    )
                    .await
                }
                .fuse(),
            );
            let mut preempted: Option<bool> = None;
            let outcome = loop {
                futures_util::select_biased! {
                    res = prep => break Some(res),
                    cmd = cmd_rx.next() => {
                        let Some(cmd) = cmd else {
                            preempted = Some(false);
                            break None;
                        };
                        if let Some(should_continue) = handle_disconnected_command_wasm(cmd, &mut route, &mut driver, &evt_tx) {
                            preempted = Some(should_continue);
                            break None;
                        }
                    }
                }
            };
            if let Some(should_continue) = preempted {
                if !should_continue {
                    return;
                }
                continue;
            }
            outcome.unwrap()
        };
        let ws_url = match auth_outcome {
            AuthOutcome::Ready { session, ws_url } => {
                let _ = evt_tx.unbounded_send(TransportEvent::SessionUpdated(session));
                ws_url
            }
            AuthOutcome::RouteVerificationFailed(message) => {
                let _ = evt_tx.unbounded_send(TransportEvent::RouteVerificationFailed { message });
                if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                    return;
                }
                continue;
            }
            AuthOutcome::Revoked(reason) => {
                route.bearer_token = None;
                let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
                if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                    return;
                }
                continue;
            }
            AuthOutcome::Incompatible {
                message,
                required_version,
            } => {
                let _ = evt_tx.unbounded_send(TransportEvent::IncompatibleProtocol {
                    message,
                    required_version,
                });
                if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                    return;
                }
                continue;
            }
            AuthOutcome::Transient { reason, offline } => {
                attempt = attempt.saturating_add(1);
                let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                    attempt,
                    reason,
                    offline,
                });
                if !wait_delay_or_command_wasm(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    backoff_ms(attempt),
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        // 3. Open the single browser WebSocket for this environment.
        let socket = match WebSocket::new(ws_url.as_str()) {
            Ok(ws) => ws,
            Err(err) => {
                attempt = attempt.saturating_add(1);
                let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                    attempt,
                    reason: format!("Could not open WebSocket: {err:?}"),
                    offline: true,
                });
                if !wait_delay_or_command_wasm(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    backoff_ms(attempt),
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        let (ws_tx, mut ws_rx) = mpsc::unbounded::<WsInbound>();

        let open_tx = ws_tx.clone();
        let on_open = Closure::<dyn FnMut()>::new(move || {
            let _ = open_tx.unbounded_send(WsInbound::Open);
        });
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));

        let msg_tx = ws_tx.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(text) = event.data().as_string() {
                let _ = msg_tx.unbounded_send(WsInbound::Text(text));
            }
        });
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

        let err_tx = ws_tx.clone();
        let on_error = Closure::<dyn FnMut(ErrorEvent)>::new(move |_event: ErrorEvent| {
            let _ = err_tx.unbounded_send(WsInbound::Error("WebSocket transport error".to_owned()));
        });
        socket.set_onerror(Some(on_error.as_ref().unchecked_ref()));

        let close_tx = ws_tx.clone();
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
            let _ = close_tx.unbounded_send(WsInbound::Closed {
                code: event.code(),
                reason: event.reason(),
            });
        });
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        // Wait for socket open or immediate failure.
        let mut opened = false;
        let mut disconnect_reason = "WebSocket closed before opening.".to_owned();
        let mut disconnect_offline = true;
        while let Some(ev) = ws_rx.next().await {
            match ev {
                WsInbound::Open => {
                    opened = true;
                    break;
                }
                WsInbound::Error(reason) => {
                    disconnect_reason = reason;
                }
                WsInbound::Closed { code, reason } => {
                    disconnect_reason = if reason.is_empty() {
                        format!("WebSocket closed (code {code}).")
                    } else {
                        reason
                    };
                    break;
                }
                WsInbound::Text(_) => {}
            }
        }

        if !opened {
            detach_socket_handlers(&socket);
            let _ = socket.close();
            match check_wasm_revocation(&route.base_url, route.bearer_token.as_deref()).await {
                AuthOutcome::Revoked(reason) => {
                    route.bearer_token = None;
                    let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
                    if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                        return;
                    }
                    continue;
                }
                AuthOutcome::Incompatible {
                    message,
                    required_version,
                } => {
                    let _ = evt_tx.unbounded_send(TransportEvent::IncompatibleProtocol {
                        message,
                        required_version,
                    });
                    if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                        return;
                    }
                    continue;
                }
                _ => {}
            }
            attempt = attempt.saturating_add(1);
            let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                attempt,
                reason: disconnect_reason,
                offline: disconnect_offline,
            });
            if !wait_delay_or_command_wasm(
                &mut cmd_rx,
                &mut route,
                &mut driver,
                &evt_tx,
                backoff_ms(attempt),
            )
            .await
            {
                return;
            }
            continue;
        }

        // Socket is open — send initial handshake frames before marking Live/resetting backoff.
        let initial = driver.on_socket_open();
        let mut initial_send_failed = false;
        for frame in initial.outbound {
            if socket.send_with_str(&frame.to_json_text()).is_err() {
                initial_send_failed = true;
                break;
            }
        }
        if initial_send_failed {
            detach_socket_handlers(&socket);
            let _ = socket.close();
            drop((on_open, on_message, on_error, on_close));
            attempt = attempt.saturating_add(1);
            let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                attempt,
                reason: "Connection dropped during initial handshake.".to_owned(),
                offline: false,
            });
            if !wait_delay_or_command_wasm(
                &mut cmd_rx,
                &mut route,
                &mut driver,
                &evt_tx,
                backoff_ms(attempt),
            )
            .await
            {
                return;
            }
            continue;
        }
        attempt = 0;
        let _ = evt_tx.unbounded_send(TransportEvent::Live);

        // Periodic heartbeat ticker via browser setInterval.
        let (tick_tx, mut tick_rx) = mpsc::unbounded::<()>();
        let tick_closure = Closure::<dyn FnMut()>::new(move || {
            let _ = tick_tx.unbounded_send(());
        });
        let interval_id = web_sys::window()
            .and_then(|w| {
                w.set_interval_with_callback_and_timeout_and_arguments_0(
                    tick_closure.as_ref().unchecked_ref(),
                    HEARTBEAT_INTERVAL.as_millis() as i32,
                )
                .ok()
            })
            .unwrap_or(0);

        let mut last_inbound_ms = js_sys::Date::now();
        let mut shutdown_requested = false;
        let mut auth_revoked = false;
        disconnect_reason = "Host disconnected.".to_owned();
        disconnect_offline = false;

        'session: loop {
            futures_util::select_biased! {
                _ = tick_rx.next() => {
                    let elapsed_ms = js_sys::Date::now() - last_inbound_ms;
                    if elapsed_ms >= SILENCE_TIMEOUT.as_millis() as f64 {
                        disconnect_reason = format!(
                            "Host stopped responding for {}s.",
                            SILENCE_TIMEOUT.as_secs()
                        );
                        disconnect_offline = true;
                        let _ = socket.close();
                        break 'session;
                    }
                    if socket.send_with_str(&ClientFrame::Ping.to_json_text()).is_err() {
                        disconnect_reason = "Connection lost during heartbeat.".to_owned();
                        disconnect_offline = true;
                        break 'session;
                    }
                }
                cmd = cmd_rx.next() => {
                    let Some(cmd) = cmd else {
                        shutdown_requested = true;
                        break 'session;
                    };
                    match cmd {
                        TransportCommand::SelectThread { thread_id, after_sequence } => {
                            let step = driver.select_thread(thread_id, after_sequence);
                            for ev in step.events {
                                let _ = evt_tx.unbounded_send(ev);
                            }
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost switching threads.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::SendMessage { command_id, thread_id, message_id, text } => {
                            let step = driver.send_message(command_id, thread_id, message_id, text);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost sending message.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::SendMessageFull {
                            command_id,
                            thread_id,
                            message_id,
                            text,
                            attachments,
                            model_selection,
                            dispatch_mode,
                            manual_continuation_of_run_id,
                        } => {
                            let step = driver.send_message_full(
                                command_id,
                                thread_id,
                                message_id,
                                text,
                                &attachments,
                                model_selection.as_ref(),
                                &dispatch_mode,
                                manual_continuation_of_run_id.as_deref(),
                            );
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost sending message.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::DispatchCommand { command_id, payload } => {
                            let step = driver.dispatch_command(command_id, payload);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost dispatching command.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::StopThread { command_id, thread_id, active_run_id, supports_thread_stop } => {
                            let step = driver.stop_thread(command_id, thread_id, active_run_id, supports_thread_stop);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost stopping run.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::ForceStopThread { thread_id, run_id } => {
                            let step = driver.force_stop_thread(thread_id, run_id);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost force-stopping thread.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::LoadTurnItem { thread_id, item_id } => {
                            let step = driver.load_turn_item(thread_id, item_id);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost loading turn item.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::LoadOlderHistory { thread_id, before_cursor } => {
                            spawn_wasm_history_fetch(
                                route.base_url.clone(),
                                route.bearer_token.clone(),
                                thread_id,
                                before_cursor,
                                evt_tx.clone(),
                            );
                        }
                        TransportCommand::SearchProjectEntries { query_id, cwd, query, limit } => {
                            let step = driver.search_project_entries(query_id, cwd, query, limit);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost searching files.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::UploadAttachment { local_id, name, mime_type, bytes } => {
                            let mime_type = mime_type.trim().to_ascii_lowercase();
                            let size_bytes = bytes.len() as u64;
                            staged_uploads.insert(
                                local_id.clone(),
                                StagedUpload {
                                    name: name.clone(),
                                    mime_type: mime_type.clone(),
                                    bytes,
                                },
                            );
                            let step = driver.create_attachment_upload_url(
                                local_id,
                                &name,
                                &mime_type,
                                size_bytes,
                            );
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost uploading attachment.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::DeleteAttachment { attachment_id } => {
                            let step = driver.delete_attachment(attachment_id);
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost removing attachment.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::AnswerSecretRequest { thread_id, turn_item_id, answer } => {
                            let mut step = driver.answer_secret_request(thread_id, turn_item_id, &answer);
                            drop(answer);
                            for mut frame in step.outbound.drain(..) {
                                let mut payload_text = frame.to_json_text();
                                if let crate::wire::ClientFrame::Request { payload, .. } = &mut frame {
                                    crate::wire::zeroize_json_value(payload);
                                }
                                let send_res = socket.send_with_str(&payload_text);
                                crate::wire::zeroize_string(&mut payload_text);
                                if send_res.is_err() {
                                    disconnect_reason = "Connection lost answering secret request.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::CancelThreadStream => {
                            let step = driver.cancel_thread_stream();
                            for frame in step.outbound {
                                if socket.send_with_str(&frame.to_json_text()).is_err() {
                                    disconnect_reason = "Connection lost cancelling stream.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::SubmitCredential { credential } => {
                            route.bearer_token = None;
                            route.pending_credential = Some(credential);
                            let _ = socket.close();
                            break 'session;
                        }
                        TransportCommand::SwitchRoute {
                            server_url,
                            expected_environment_id,
                            token,
                            credential,
                        } => {
                            match Url::parse(&server_url) {
                                Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => {
                                    route.base_url = parsed;
                                    route.expected_environment_id = expected_environment_id;
                                    route.bearer_token = token;
                                    route.pending_credential = credential;
                                    route.route_switched = true;
                                    let _ = socket.close();
                                    break 'session;
                                }
                                _ => {
                                    let _ = evt_tx.unbounded_send(
                                        TransportEvent::RouteVerificationFailed {
                                            message: format!("Invalid route URL: {server_url}"),
                                        },
                                    );
                                }
                            }
                        }
                        TransportCommand::RevokeSession { reason } => {
                            revoke_remote_session_wasm(&route.base_url, route.bearer_token.as_deref())
                                .await;
                            route.bearer_token = None;
                            route.pending_credential = None;
                            auth_revoked = true;
                            disconnect_reason = reason;
                            let _ = socket.close();
                            break 'session;
                        }
                        TransportCommand::RetryNow | TransportCommand::ForceDisconnect => {
                            disconnect_reason = "Reconnecting…".to_owned();
                            disconnect_offline = false;
                            let _ = socket.close();
                            break 'session;
                        }
                        TransportCommand::Shutdown => {
                            for frame in driver.shutdown_frames() {
                                let _ = socket.send_with_str(&frame.to_json_text());
                            }
                            let _ = socket.close();
                            shutdown_requested = true;
                            break 'session;
                        }
                        other => {
                            if let Some(step) = driver.handle_p06_command(&other) {
                                for ev in step.events {
                                    let _ = evt_tx.unbounded_send(ev);
                                }
                                for frame in step.outbound {
                                    if socket.send_with_str(&frame.to_json_text()).is_err() {
                                        disconnect_reason = "Connection lost sending RPC command.".to_owned();
                                        break 'session;
                                    }
                                }
                            }
                        }
                    }
                }
                msg = ws_rx.next() => {
                    match msg {
                        Some(WsInbound::Text(text)) => {
                            last_inbound_ms = js_sys::Date::now();
                            if let Ok(frames) = decode_server_frames(&text) {
                                for frame in frames {
                                    let step = driver.on_server_frame(frame);
                                    for ev in step.events {
                                        if let TransportEvent::AttachmentUploadUrlReady {
                                            local_id,
                                            result,
                                        } = ev
                                        {
                                            let staged = staged_uploads.remove(&local_id);
                                            spawn_wasm_attachment_upload(
                                                route.base_url.clone(),
                                                route.bearer_token.clone(),
                                                local_id,
                                                result.attachment_id,
                                                result.relative_url,
                                                staged,
                                                evt_tx.clone(),
                                            );
                                        } else {
                                            let _ = evt_tx.unbounded_send(ev);
                                        }
                                    }
                                    for out in step.outbound {
                                        if socket.send_with_str(&out.to_json_text()).is_err() {
                                            disconnect_reason = "Connection lost acknowledging chunk.".to_owned();
                                            break 'session;
                                        }
                                    }
                                    if let Some(reason) = step.fatal_auth_error {
                                        disconnect_reason = reason;
                                        auth_revoked = true;
                                        break;
                                    }
                                }
                                if auth_revoked {
                                    let _ = socket.close();
                                    break 'session;
                                }
                            }
                        }
                        Some(WsInbound::Error(reason)) => {
                            disconnect_reason = reason;
                            disconnect_offline = true;
                        }
                        Some(WsInbound::Closed { code, reason }) => {
                            if code == 1008 || reason.contains("revoked") || reason.contains("unauthenticated") {
                                auth_revoked = true;
                                disconnect_reason = "This session was revoked. Sign in again.".to_owned();
                            } else if !reason.is_empty() {
                                disconnect_reason = reason;
                            }
                            break;
                        }
                        Some(WsInbound::Open) => {}
                        None => break,
                    }
                }
            }
        }

        if interval_id != 0
            && let Some(w) = web_sys::window()
        {
            w.clear_interval_with_handle(interval_id);
        }
        drop(tick_closure);
        detach_socket_handlers(&socket);
        let _ = socket.close();
        drop((on_open, on_message, on_error, on_close));

        for (local_id, _) in staged_uploads.drain() {
            let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploadFailed {
                local_id,
                message: "Upload interrupted by disconnect.".to_owned(),
            });
        }

        if shutdown_requested {
            return;
        }
        if route.route_switched || route.pending_credential.is_some() {
            attempt = 0;
            continue;
        }
        if auth_revoked {
            route.bearer_token = None;
            let _ = evt_tx.unbounded_send(TransportEvent::Revoked {
                reason: disconnect_reason,
            });
            if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                return;
            }
            continue;
        }

        match check_wasm_revocation(&route.base_url, route.bearer_token.as_deref()).await {
            AuthOutcome::Revoked(reason) => {
                route.bearer_token = None;
                let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
                if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                    return;
                }
                continue;
            }
            AuthOutcome::Incompatible {
                message,
                required_version,
            } => {
                let _ = evt_tx.unbounded_send(TransportEvent::IncompatibleProtocol {
                    message,
                    required_version,
                });
                if !wait_for_relink_wasm(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                    return;
                }
                continue;
            }
            _ => {}
        }

        attempt = attempt.saturating_add(1);
        let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
            attempt,
            reason: disconnect_reason,
            offline: disconnect_offline,
        });
        if !wait_delay_or_command_wasm(
            &mut cmd_rx,
            &mut route,
            &mut driver,
            &evt_tx,
            backoff_ms(attempt),
        )
        .await
        {
            return;
        }
    }
}

fn spawn_wasm_attachment_upload(
    base_url: Url,
    bearer: Option<String>,
    local_id: String,
    attachment_id: String,
    relative_url: String,
    staged: Option<StagedUpload>,
    evt_tx: mpsc::UnboundedSender<TransportEvent>,
) {
    let Some(staged) = staged else {
        let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploadFailed {
            local_id,
            message: "Staged attachment data was missing.".to_owned(),
        });
        return;
    };
    wasm_bindgen_futures::spawn_local(async move {
        let upload_url = match resolve_same_origin_url(&base_url, &relative_url) {
            Ok(url) => url,
            Err(message) => {
                let _ = evt_tx
                    .unbounded_send(TransportEvent::AttachmentUploadFailed { local_id, message });
                return;
            }
        };
        let size_bytes = staged.bytes.len() as u64;
        match upload_bytes_wasm(
            &upload_url,
            bearer.as_deref(),
            &staged.mime_type,
            &staged.bytes,
        )
        .await
        {
            Ok(()) => {
                let attachment_type = if is_supported_image_mime(&staged.mime_type) {
                    "image"
                } else {
                    "file"
                };
                let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploaded {
                    local_id,
                    attachment: ChatAttachment {
                        attachment_type: attachment_type.to_owned(),
                        id: attachment_id,
                        name: staged.name,
                        mime_type: staged.mime_type,
                        size_bytes,
                    },
                });
            }
            Err(message) => {
                let _ = evt_tx
                    .unbounded_send(TransportEvent::AttachmentUploadFailed { local_id, message });
            }
        }
    });
}

async fn upload_bytes_wasm(
    url: &Url,
    bearer: Option<&str>,
    mime_type: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_owned())?;
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_credentials(RequestCredentials::Include);
    init.set_mode(RequestMode::Cors);

    let headers = Headers::new().map_err(|e| format!("{e:?}"))?;
    headers
        .set("Content-Type", mime_type)
        .map_err(|e| format!("{e:?}"))?;
    if let Some(tok) = bearer {
        headers
            .set("Authorization", &format!("Bearer {tok}"))
            .map_err(|e| format!("{e:?}"))?;
    }
    init.set_headers(&headers);

    let body_array = js_sys::Uint8Array::from(bytes);
    init.set_body(&body_array.into());

    let request = Request::new_with_str_and_init(url.as_str(), &init)
        .map_err(|e| format!("Invalid upload request: {e:?}"))?;
    let resp_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("Upload network error: {e:?}"))?;
    let resp: Response = resp_value
        .dyn_into()
        .map_err(|_| "Unexpected upload response type".to_owned())?;
    let status = resp.status();
    if (200..300).contains(&status) {
        Ok(())
    } else {
        let text = resp.text().ok().map(JsFuture::from);
        let detail = if let Some(fut) = text {
            fut.await
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        Err(format!(
            "Upload rejected (HTTP {status}): {}",
            detail.trim()
        ))
    }
}

fn detach_socket_handlers(socket: &WebSocket) {
    socket.set_onopen(None);
    socket.set_onmessage(None);
    socket.set_onerror(None);
    socket.set_onclose(None);
}

async fn fetch_json(
    url: &Url,
    method: &str,
    bearer: Option<&str>,
    body: Option<String>,
) -> Result<(u16, String), String> {
    fetch_json_with_headers(url, method, bearer, body, &[]).await
}

async fn fetch_json_with_headers(
    url: &Url,
    method: &str,
    bearer: Option<&str>,
    body: Option<String>,
    extra_headers: &[(&str, &str)],
) -> Result<(u16, String), String> {
    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_owned())?;
    let init = RequestInit::new();
    init.set_method(method);
    init.set_credentials(RequestCredentials::Include);
    init.set_mode(RequestMode::Cors);

    let headers = Headers::new().map_err(|e| format!("{e:?}"))?;
    if let Some(tok) = bearer {
        headers
            .set("Authorization", &format!("Bearer {tok}"))
            .map_err(|e| format!("{e:?}"))?;
    }
    for (name, val) in extra_headers {
        headers.set(name, val).map_err(|e| format!("{e:?}"))?;
    }
    if let Some(payload) = body {
        headers
            .set("Content-Type", "application/json")
            .map_err(|e| format!("{e:?}"))?;
        init.set_body(&JsValue::from_str(&payload));
    }
    init.set_headers(&headers);

    let request = Request::new_with_str_and_init(url.as_str(), &init)
        .map_err(|e| format!("Invalid request: {e:?}"))?;
    let resp_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("Network request failed: {e:?}"))?;
    let resp: Response = resp_value
        .dyn_into()
        .map_err(|_| "Unexpected fetch response type".to_owned())?;
    let status = resp.status();
    let text_promise = resp.text().map_err(|e| format!("{e:?}"))?;
    let text = JsFuture::from(text_promise)
        .await
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    Ok((status, text))
}

async fn create_browser_session(base_url: &Url, credential: &str) -> Result<(), String> {
    let url = endpoint_url(base_url, AUTH_BROWSER_SESSION_PATH).map_err(|e| e.to_string())?;
    let payload = serde_json::to_string(&BrowserSessionRequest {
        credential: credential.to_owned(),
    })
    .map_err(|e| e.to_string())?;
    let (status, text) = fetch_json(&url, "POST", None, Some(payload)).await?;
    if !(200..300).contains(&status) {
        return Err(format!("Sign-in failed (HTTP {status}): {}", text.trim()));
    }
    Ok(())
}

async fn revoke_remote_session_wasm(base_url: &Url, bearer: Option<&str>) {
    let Ok(url) = endpoint_url(base_url, AUTH_CLIENTS_REVOKE_PATH) else {
        return;
    };
    let _ = fetch_json(&url, "POST", bearer, Some("{}".to_owned())).await;
}

async fn fetch_environment_discovery_wasm(base_url: &Url) -> Option<EnvironmentDiscoveryDocument> {
    let url = endpoint_url(base_url, WELL_KNOWN_ENVIRONMENT_PATH).ok()?;
    let (status, text) = fetch_json(&url, "GET", None, None).await.ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    serde_json::from_str::<EnvironmentDiscoveryDocument>(&text).ok()
}

async fn check_wasm_revocation(base_url: &Url, bearer: Option<&str>) -> AuthOutcome {
    let Ok(url) = endpoint_url(base_url, AUTH_SESSION_PATH) else {
        return AuthOutcome::Transient {
            reason: "Invalid session URL".to_owned(),
            offline: false,
        };
    };
    match fetch_json(&url, "GET", bearer, None).await {
        Ok((status, text)) => {
            if status == 401 || status == 403 {
                return AuthOutcome::Revoked(
                    "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
                );
            }
            if let Some(RpcFailure::ProtocolIncompatible {
                message,
                required_version,
            }) = RpcFailure::from_http_status(status, &text)
            {
                return AuthOutcome::Incompatible {
                    message,
                    required_version,
                };
            }
            if let Ok(session) = serde_json::from_str::<AuthSessionState>(&text)
                && !session.authenticated
            {
                return AuthOutcome::Revoked(
                    "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
                );
            }
            AuthOutcome::Transient {
                reason: "Reconnecting…".to_owned(),
                offline: false,
            }
        }
        Err(reason) => AuthOutcome::Transient {
            reason,
            offline: true,
        },
    }
}

async fn prepare_wasm_connection(
    base_url: &Url,
    bearer: Option<&str>,
    expected_environment_id: Option<&str>,
) -> AuthOutcome {
    let url = match endpoint_url(base_url, AUTH_SESSION_PATH) {
        Ok(url) => url,
        Err(e) => {
            return AuthOutcome::Transient {
                reason: e.to_string(),
                offline: true,
            };
        }
    };
    let (status, text) = match fetch_json(&url, "GET", bearer, None).await {
        Ok(res) => res,
        Err(reason) => {
            return AuthOutcome::Transient {
                reason,
                offline: true,
            };
        }
    };
    if status == 401 || status == 403 {
        return AuthOutcome::Revoked(
            "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
        );
    }
    if !(200..300).contains(&status) {
        return AuthOutcome::Transient {
            reason: format!("Session check returned HTTP {status}"),
            offline: false,
        };
    }
    let session = match serde_json::from_str::<AuthSessionState>(&text) {
        Ok(s) => s,
        Err(e) => {
            return AuthOutcome::Transient {
                reason: format!("Invalid session payload: {e}"),
                offline: false,
            };
        }
    };
    if !session.authenticated {
        return AuthOutcome::Revoked(
            "Sign in with a pairing credential to connect to this Sail host.".to_owned(),
        );
    }

    if let Some(expected_env) = expected_environment_id
        && !expected_env.is_empty()
        && let Some(discovery) = fetch_environment_discovery_wasm(base_url).await
        && !discovery.environment_id.is_empty()
        && let Err(err) = verify_route_identity_and_scopes(
            Some(expected_env),
            &discovery.environment_id,
            &session.scopes,
            &[SCOPE_ORCHESTRATION_READ],
        )
    {
        return AuthOutcome::RouteVerificationFailed(err.to_string());
    }

    let ticket = if bearer.is_some() {
        match mint_wasm_ticket(base_url, bearer).await {
            Ok(ticket) => Some(ticket),
            Err(AuthOutcome::Revoked(reason)) => return AuthOutcome::Revoked(reason),
            Err(AuthOutcome::Incompatible {
                message,
                required_version,
            }) => {
                return AuthOutcome::Incompatible {
                    message,
                    required_version,
                };
            }
            Err(AuthOutcome::Transient { reason, offline }) => {
                return AuthOutcome::Transient { reason, offline };
            }
            Err(AuthOutcome::Ready { .. }) | Err(AuthOutcome::RouteVerificationFailed(_)) => None,
        }
    } else {
        match mint_wasm_ticket(base_url, None).await {
            Ok(ticket) => Some(ticket),
            Err(AuthOutcome::Revoked(reason)) => return AuthOutcome::Revoked(reason),
            Err(AuthOutcome::Incompatible {
                message,
                required_version,
            }) => {
                return AuthOutcome::Incompatible {
                    message,
                    required_version,
                };
            }
            Err(AuthOutcome::Transient { .. })
            | Err(AuthOutcome::Ready { .. })
            | Err(AuthOutcome::RouteVerificationFailed(_)) => None,
        }
    };

    let ws_url = match rpc_ws_url(base_url, ticket.as_deref()) {
        Ok(url) => url,
        Err(e) => {
            return AuthOutcome::Transient {
                reason: e.to_string(),
                offline: false,
            };
        }
    };
    AuthOutcome::Ready { session, ws_url }
}

async fn mint_wasm_ticket(base_url: &Url, bearer: Option<&str>) -> Result<String, AuthOutcome> {
    for (index, path) in [WS_TICKET_RPC_PATH, WS_TICKET_LEGACY_PATH]
        .iter()
        .enumerate()
    {
        let url = endpoint_url(base_url, path).map_err(|e| AuthOutcome::Transient {
            reason: e.to_string(),
            offline: false,
        })?;
        let (status, text) = fetch_json(&url, "POST", bearer, None)
            .await
            .map_err(|reason| AuthOutcome::Transient {
                reason,
                offline: true,
            })?;
        if index == 0 && status == 404 {
            continue;
        }
        if status == 401 || status == 403 {
            return Err(AuthOutcome::Revoked(
                "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
            ));
        }
        if let Some(RpcFailure::ProtocolIncompatible {
            message,
            required_version,
        }) = RpcFailure::from_http_status(status, &text)
        {
            return Err(AuthOutcome::Incompatible {
                message,
                required_version,
            });
        }
        if !(200..300).contains(&status) {
            return Err(AuthOutcome::Transient {
                reason: format!("Ticket request returned HTTP {status}"),
                offline: false,
            });
        }
        let parsed: WebSocketTicketResponse =
            serde_json::from_str(&text).map_err(|e| AuthOutcome::Transient {
                reason: format!("Invalid ticket payload: {e}"),
                offline: false,
            })?;
        return Ok(parsed.ticket);
    }
    Err(AuthOutcome::Transient {
        reason: "Server does not expose a WebSocket ticket endpoint.".to_owned(),
        offline: false,
    })
}

fn backoff_ms(attempt: u32) -> i32 {
    match attempt {
        0 | 1 => 250,
        2 => 600,
        3 => 1_200,
        4 => 2_500,
        _ => 5_000,
    }
}

fn handle_disconnected_command_wasm(
    cmd: TransportCommand,
    route: &mut WasmRouteState,
    driver: &mut RpcProtocolDriver,
    evt_tx: &mpsc::UnboundedSender<TransportEvent>,
) -> Option<bool> {
    match cmd {
        TransportCommand::SubmitCredential { credential } => {
            route.pending_credential = Some(credential);
            Some(true)
        }
        TransportCommand::SwitchRoute {
            server_url,
            expected_environment_id,
            token,
            credential,
        } => match Url::parse(&server_url) {
            Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => {
                route.base_url = parsed;
                route.expected_environment_id = expected_environment_id;
                route.bearer_token = token;
                route.pending_credential = credential;
                route.route_switched = true;
                Some(true)
            }
            _ => {
                let _ = evt_tx.unbounded_send(TransportEvent::RouteVerificationFailed {
                    message: format!("Invalid route URL: {server_url}"),
                });
                None
            }
        },
        TransportCommand::RevokeSession { reason } => {
            route.bearer_token = None;
            route.pending_credential = None;
            let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
            None
        }
        TransportCommand::RetryNow => Some(true),
        TransportCommand::Shutdown => Some(false),
        TransportCommand::SelectThread {
            thread_id,
            after_sequence,
        } => {
            driver.queue_thread_selection(thread_id.clone(), after_sequence);
            let _ = evt_tx.unbounded_send(TransportEvent::ThreadSelected(thread_id));
            None
        }
        TransportCommand::SendMessage { command_id, .. }
        | TransportCommand::SendMessageFull { command_id, .. }
        | TransportCommand::DispatchCommand { command_id, .. }
        | TransportCommand::ProjectsMutate { command_id, .. }
        | TransportCommand::StopThread { command_id, .. } => {
            let _ = evt_tx.unbounded_send(TransportEvent::CommandFailed {
                command_id,
                failure: RpcFailure::Other {
                    tag: Some("Disconnected".to_owned()),
                    message: "Host is disconnected; action was not sent.".to_owned(),
                },
            });
            None
        }
        TransportCommand::UploadAttachment { local_id, .. } => {
            let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploadFailed {
                local_id,
                message: "Host is disconnected; attachment was not uploaded.".to_owned(),
            });
            None
        }
        TransportCommand::AnswerSecretRequest {
            thread_id,
            turn_item_id,
            ..
        } => {
            let _ = evt_tx.unbounded_send(TransportEvent::SecretRequestFailed {
                thread_id,
                turn_item_id,
                message: "Host is disconnected; secret was not sent.".to_owned(),
            });
            None
        }
        _ => None,
    }
}

async fn wait_for_relink_wasm(
    cmd_rx: &mut mpsc::UnboundedReceiver<TransportCommand>,
    route: &mut WasmRouteState,
    driver: &mut RpcProtocolDriver,
    evt_tx: &mpsc::UnboundedSender<TransportEvent>,
) -> bool {
    while let Some(cmd) = cmd_rx.next().await {
        if let Some(keep_going) = handle_disconnected_command_wasm(cmd, route, driver, evt_tx) {
            return keep_going;
        }
    }
    false
}

async fn wait_delay_or_command_wasm(
    cmd_rx: &mut mpsc::UnboundedReceiver<TransportCommand>,
    route: &mut WasmRouteState,
    driver: &mut RpcProtocolDriver,
    evt_tx: &mpsc::UnboundedSender<TransportEvent>,
    delay_ms: i32,
) -> bool {
    let (done_tx, mut done_rx) = oneshot::channel::<()>();
    let tx_cell = Rc::new(RefCell::new(Some(done_tx)));
    let tx_clone = tx_cell.clone();
    let timeout_cb = Closure::<dyn FnMut()>::new(move || {
        if let Some(tx) = tx_clone.borrow_mut().take() {
            let _ = tx.send(());
        }
    });
    let timeout_id = web_sys::window()
        .and_then(|w| {
            w.set_timeout_with_callback_and_timeout_and_arguments_0(
                timeout_cb.as_ref().unchecked_ref(),
                delay_ms,
            )
            .ok()
        })
        .unwrap_or(0);

    let keep_going = loop {
        futures_util::select_biased! {
            _ = done_rx => break true,
            cmd = cmd_rx.next() => {
                let Some(cmd) = cmd else {
                    break false;
                };
                if let Some(keep_going) =
                    handle_disconnected_command_wasm(cmd, route, driver, evt_tx)
                {
                    break keep_going;
                }
            }
        }
    };

    if timeout_id != 0
        && let Some(w) = web_sys::window()
    {
        w.clear_timeout_with_handle(timeout_id);
    }
    drop(timeout_cb);
    keep_going
}

fn spawn_wasm_history_fetch(
    base_url: Url,
    bearer_token: Option<String>,
    thread_id: String,
    before_cursor: String,
    evt_tx: mpsc::UnboundedSender<TransportEvent>,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let send_err = |message: String, thread_id: String| {
            let _ = evt_tx.unbounded_send(TransportEvent::CommandFailed {
                command_id: "history-load".to_owned(),
                failure: crate::wire::RpcFailure::GetThreadProjection {
                    thread_id,
                    message,
                    not_found: false,
                },
            });
        };
        let url = match crate::wire::thread_history_url(&base_url, &thread_id, &before_cursor) {
            Ok(url) => url,
            Err(err) => {
                send_err(format!("Invalid thread history URL: {err}"), thread_id);
                return;
            }
        };
        let proto_ver = crate::wire::ORCHESTRATION_PROTOCOL_VERSION.to_string();
        let extra_headers = [(
            crate::wire::ORCHESTRATION_PROTOCOL_HEADER,
            proto_ver.as_str(),
        )];
        match fetch_json_with_headers(&url, "GET", bearer_token.as_deref(), None, &extra_headers)
            .await
        {
            Ok((status, body)) if (200..300).contains(&status) => {
                let value: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                let (projection, history_cursor, has_more_history) =
                    crate::wire::parse_thread_history_page(value);
                let _ = evt_tx.unbounded_send(TransportEvent::OlderHistoryLoaded {
                    thread_id,
                    projection: Box::new(projection),
                    history_cursor,
                    has_more_history,
                });
            }
            Ok((status, _)) => send_err(
                format!("Failed to load older history (HTTP {status})."),
                thread_id,
            ),
            Err(err) => send_err(format!("Failed to load older history: {err}"), thread_id),
        }
    });
}
