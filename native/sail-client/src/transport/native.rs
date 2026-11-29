//! Native (macOS/Linux) HTTP auth/pairing + Effect RPC v2 WebSocket adapter.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_channel::mpsc;
use futures_util::{SinkExt, StreamExt};
use reqwest::StatusCode;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use url::Url;

use crate::connection::verify_route_identity_and_scopes;
use crate::dpop::DpopKeyPair;
use crate::persistence::native_credentials_dir;
use crate::transport::protocol::RpcProtocolDriver;
use crate::transport::{
    ClientLaunchConfig, HEARTBEAT_INTERVAL, SILENCE_TIMEOUT, TransportCommand, TransportEvent,
    TransportHandle,
};
use crate::wire::{
    AUTH_SESSION_PATH, AuthSessionState, ChatAttachment, ClientFrame, OAUTH_TOKEN_PATH, RpcFailure,
    SCOPE_ORCHESTRATION_READ, TokenExchangeRequest, TokenExchangeResponse, WS_TICKET_LEGACY_PATH,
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

struct NativeRouteState {
    base_url: Url,
    expected_environment_id: Option<String>,
    token: Option<String>,
    pending_credential: Option<String>,
    route_switched: bool,
}

pub fn spawn_native_transport(config: ClientLaunchConfig) -> TransportHandle {
    let (cmd_tx, cmd_rx) = mpsc::unbounded();
    let (evt_tx, evt_rx) = mpsc::unbounded();

    std::thread::Builder::new()
        .name("sail-client-transport".to_owned())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(error) => {
                    let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                        attempt: 1,
                        reason: format!("Could not start transport runtime: {error}"),
                        offline: true,
                    });
                    return;
                }
            };
            runtime.block_on(run_native_loop(config, cmd_rx, evt_tx));
        })
        .expect("failed to spawn sail-client transport thread");

    TransportHandle {
        tx: cmd_tx,
        rx: evt_rx,
    }
}

pub fn open_incumbent_url(url: &Url) -> anyhow::Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        anyhow::bail!("Refusing to open non-HTTP(S) incumbent URL");
    }
    if let Ok(record_path) = std::env::var("SAIL_FALLBACK_RECORD_PATH")
        && !record_path.is_empty()
    {
        std::fs::write(&record_path, format!("{}\n", url.as_str()))?;
    }
    if std::env::var("SAIL_FALLBACK_NO_LAUNCH").as_deref() == Ok("1") {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url.as_str())
            .spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(url.as_str())
            .spawn()?;
    }
    Ok(())
}

enum AuthOutcome {
    Ready {
        session: AuthSessionState,
        ws_url: Url,
        bearer: Option<String>,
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

fn is_supported_image_mime(mime: &str) -> bool {
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

fn resolve_same_origin_url(base_url: &Url, relative_url: &str) -> anyhow::Result<Url> {
    let resolved = base_url.join(relative_url)?;
    if resolved.origin() != base_url.origin() {
        anyhow::bail!("Refusing cross-origin attachment upload URL");
    }
    Ok(resolved)
}

async fn run_native_loop(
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

    let http = match reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                attempt: 1,
                reason: format!("HTTP client error: {error}"),
                offline: true,
            });
            return;
        }
    };

    let dpop_keypair = native_credentials_dir(config.state_dir.as_deref())
        .and_then(|dir| DpopKeyPair::load_or_create(&dir).ok());

    let mut route = NativeRouteState {
        base_url: initial_base_url,
        expected_environment_id: config.environment_id.clone(),
        token: config.token.clone(),
        pending_credential: config.credential.clone(),
        route_switched: false,
    };
    let scopes = config.scopes.clone();
    let mut driver = RpcProtocolDriver::new(config.thread_id.clone(), "web");
    let mut staged_uploads: HashMap<String, StagedUpload> = HashMap::new();
    let mut attempt: u32 = 0;
    let mut start_revoked = config.start_revoked.clone();

    loop {
        if let Some(reason) = start_revoked.take() {
            let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
            if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                return;
            }
            continue;
        }
        if route.route_switched {
            driver = RpcProtocolDriver::new(None, "desktop");
            route.route_switched = false;
        }

        // 1. Exchange any bootstrap pairing credential into a bearer access token (with DPoP proof).
        if let Some(credential) = route.pending_credential.take() {
            let _ = evt_tx.unbounded_send(TransportEvent::Pairing);
            match exchange_bootstrap_token(
                &http,
                &route.base_url,
                &credential,
                scopes.as_deref(),
                dpop_keypair.as_ref(),
            )
            .await
            {
                Ok(exchanged) => {
                    route.token = Some(exchanged.access_token);
                    attempt = 0;
                }
                Err(error) => {
                    let _ = evt_tx.unbounded_send(TransportEvent::PairingFailed {
                        message: error.to_string(),
                    });
                    let _ = evt_tx.unbounded_send(TransportEvent::Revoked {
                        reason: error.to_string(),
                    });
                    if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await
                    {
                        return;
                    }
                    continue;
                }
            }
        }

        let _ = evt_tx.unbounded_send(TransportEvent::Connecting);

        // 2. Verify host identity, session scopes & mint RPC WebSocket ticket.
        let (ws_url, bearer_header) = match prepare_connection(
            &http,
            &route.base_url,
            route.token.as_deref(),
            route.expected_environment_id.as_deref(),
        )
        .await
        {
            AuthOutcome::Ready {
                session,
                ws_url,
                bearer,
            } => {
                let _ = evt_tx.unbounded_send(TransportEvent::SessionUpdated(session));
                (ws_url, bearer)
            }
            AuthOutcome::RouteVerificationFailed(message) => {
                let _ = evt_tx.unbounded_send(TransportEvent::RouteVerificationFailed { message });
                if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                    return;
                }
                continue;
            }
            AuthOutcome::Revoked(reason) => {
                route.token = None;
                let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
                if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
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
                if !wait_for_retry_or_shutdown(&mut cmd_rx, &mut route, &mut driver, &evt_tx, None)
                    .await
                {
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
                let delay = backoff_delay(attempt);
                if !wait_for_retry_or_shutdown(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    Some(delay),
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        // 3. Open the single protocol v2 WebSocket for this environment.
        let mut req = match ws_url.as_str().into_client_request() {
            Ok(req) => req,
            Err(error) => {
                attempt = attempt.saturating_add(1);
                let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                    attempt,
                    reason: format!("Invalid WebSocket request: {error}"),
                    offline: true,
                });
                let delay = backoff_delay(attempt);
                if !wait_for_retry_or_shutdown(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    Some(delay),
                )
                .await
                {
                    return;
                }
                continue;
            }
        };
        if let Some(bearer) = &bearer_header
            && let Ok(val) = HeaderValue::from_str(&format!("Bearer {bearer}"))
        {
            req.headers_mut().insert("authorization", val);
        }

        let ws_connect = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(req),
        )
        .await;

        let mut ws = match ws_connect {
            Ok(Ok((stream, _))) => stream,
            Ok(Err(WsError::Http(resp))) => {
                let status = resp.status().as_u16();
                let body = resp
                    .body()
                    .as_deref()
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default();
                if let Some(RpcFailure::ProtocolIncompatible {
                    message,
                    required_version,
                }) = RpcFailure::from_http_status(status, &body)
                {
                    let _ = evt_tx.unbounded_send(TransportEvent::IncompatibleProtocol {
                        message,
                        required_version,
                    });
                    if !wait_for_retry_or_shutdown(
                        &mut cmd_rx,
                        &mut route,
                        &mut driver,
                        &evt_tx,
                        None,
                    )
                    .await
                    {
                        return;
                    }
                    continue;
                }
                if status == 401 || status == 403 {
                    route.token = None;
                    let _ = evt_tx.unbounded_send(TransportEvent::Revoked {
                        reason: "The server rejected this session. Sign in again.".to_owned(),
                    });
                    if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await
                    {
                        return;
                    }
                    continue;
                }
                attempt = attempt.saturating_add(1);
                let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                    attempt,
                    reason: format!("WebSocket upgrade failed with HTTP {status}"),
                    offline: false,
                });
                let delay = backoff_delay(attempt);
                if !wait_for_retry_or_shutdown(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    Some(delay),
                )
                .await
                {
                    return;
                }
                continue;
            }
            Ok(Err(error)) => {
                attempt = attempt.saturating_add(1);
                let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                    attempt,
                    reason: format!("WebSocket connection failed: {error}"),
                    offline: true,
                });
                let delay = backoff_delay(attempt);
                if !wait_for_retry_or_shutdown(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    Some(delay),
                )
                .await
                {
                    return;
                }
                continue;
            }
            Err(_) => {
                attempt = attempt.saturating_add(1);
                let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                    attempt,
                    reason: "WebSocket connection timed out.".to_owned(),
                    offline: true,
                });
                let delay = backoff_delay(attempt);
                if !wait_for_retry_or_shutdown(
                    &mut cmd_rx,
                    &mut route,
                    &mut driver,
                    &evt_tx,
                    Some(delay),
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        // Connected — send initial handshake frames before marking Live/resetting backoff.
        let initial = driver.on_socket_open();
        let mut send_failed = false;
        for frame in initial.outbound {
            if ws
                .send(Message::Text(frame.to_json_text().into()))
                .await
                .is_err()
            {
                send_failed = true;
                break;
            }
        }
        if send_failed {
            attempt = attempt.saturating_add(1);
            let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
                attempt,
                reason: "Connection dropped during initial handshake.".to_owned(),
                offline: false,
            });
            let delay = backoff_delay(attempt);
            if !wait_for_retry_or_shutdown(
                &mut cmd_rx,
                &mut route,
                &mut driver,
                &evt_tx,
                Some(delay),
            )
            .await
            {
                return;
            }
            continue;
        }
        attempt = 0;
        let _ = evt_tx.unbounded_send(TransportEvent::Live);

        let mut last_inbound = Instant::now();
        let mut ping_interval = tokio::time::interval(HEARTBEAT_INTERVAL);
        ping_interval.tick().await; // consume immediate tick

        let mut shutdown_requested = false;
        let mut disconnect_reason = "Connection closed.".to_owned();
        let mut disconnect_offline = false;
        let mut auth_revoked = false;

        'session: loop {
            tokio::select! {
                _ = ping_interval.tick() => {
                    if last_inbound.elapsed() >= SILENCE_TIMEOUT {
                        disconnect_reason = format!(
                            "Host stopped responding for {}s.",
                            SILENCE_TIMEOUT.as_secs()
                        );
                        disconnect_offline = true;
                        let _ = ws.close(None).await;
                        break 'session;
                    }
                    if ws.send(Message::Text(ClientFrame::Ping.to_json_text().into())).await.is_err() {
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
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost switching threads.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::SendMessage { command_id, thread_id, message_id, text } => {
                            let step = driver.send_message(command_id, thread_id, message_id, text);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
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
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost sending message.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::DispatchCommand { command_id, payload } => {
                            let step = driver.dispatch_command(command_id, payload);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost dispatching command.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::StopThread { command_id, thread_id, active_run_id, supports_thread_stop } => {
                            let step = driver.stop_thread(command_id, thread_id, active_run_id, supports_thread_stop);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost stopping run.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::ForceStopThread { thread_id, run_id } => {
                            let step = driver.force_stop_thread(thread_id, run_id);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost force-stopping thread.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::LoadTurnItem { thread_id, item_id } => {
                            let step = driver.load_turn_item(thread_id, item_id);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost loading turn item.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::LoadOlderHistory { thread_id, before_cursor } => {
                            spawn_native_history_fetch(
                                http.clone(),
                                route.base_url.clone(),
                                bearer_header.clone(),
                                thread_id,
                                before_cursor,
                                evt_tx.clone(),
                            );
                        }
                        TransportCommand::SearchProjectEntries { query_id, cwd, query, limit } => {
                            let step = driver.search_project_entries(query_id, cwd, query, limit);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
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
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost uploading attachment.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::DeleteAttachment { attachment_id } => {
                            let step = driver.delete_attachment(attachment_id);
                            for frame in step.outbound {
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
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
                                let send_res = ws.send(Message::Text(payload_text.as_str().into())).await;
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
                                if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                    disconnect_reason = "Connection lost cancelling stream.".to_owned();
                                    break 'session;
                                }
                            }
                        }
                        TransportCommand::SubmitCredential { credential } => {
                            route.pending_credential = Some(credential);
                            let _ = ws.close(None).await;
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
                                    route.token = token;
                                    route.pending_credential = credential;
                                    route.route_switched = true;
                                    let _ = ws.close(None).await;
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
                            revoke_remote_session(&http, &route.base_url, route.token.as_deref())
                                .await;
                            route.token = None;
                            route.pending_credential = None;
                            auth_revoked = true;
                            disconnect_reason = reason;
                            let _ = ws.close(None).await;
                            break 'session;
                        }
                        TransportCommand::RetryNow | TransportCommand::ForceDisconnect => {
                            disconnect_reason = "Reconnecting…".to_owned();
                            disconnect_offline = false;
                            let _ = ws.close(None).await;
                            break 'session;
                        }
                        TransportCommand::Shutdown => {
                            for frame in driver.shutdown_frames() {
                                let _ = ws.send(Message::Text(frame.to_json_text().into())).await;
                            }
                            let _ = ws.close(None).await;
                            shutdown_requested = true;
                            break 'session;
                        }
                        other => {
                            if let Some(step) = driver.handle_p06_command(&other) {
                                for ev in step.events {
                                    let _ = evt_tx.unbounded_send(ev);
                                }
                                for frame in step.outbound {
                                    if ws.send(Message::Text(frame.to_json_text().into())).await.is_err() {
                                        disconnect_reason = "Connection lost sending RPC command.".to_owned();
                                        break 'session;
                                    }
                                }
                            }
                        }
                    }
                }
                incoming = ws.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            last_inbound = Instant::now();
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
                                            spawn_native_attachment_upload(
                                                http.clone(),
                                                route.base_url.clone(),
                                                bearer_header.clone(),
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
                                        if ws.send(Message::Text(out.to_json_text().into())).await.is_err() {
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
                                    let _ = ws.close(None).await;
                                    break 'session;
                                }
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            last_inbound = Instant::now();
                            let _ = ws.send(Message::Pong(payload)).await;
                        }
                        Some(Ok(Message::Pong(_))) => {
                            last_inbound = Instant::now();
                        }
                        Some(Ok(Message::Close(frame))) => {
                            if let Some(cf) = frame
                                && (cf.code == tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Policy
                                    || cf.reason.contains("revoked")
                                    || cf.reason.contains("unauthenticated"))
                            {
                                auth_revoked = true;
                                disconnect_reason = "This session was revoked. Sign in again.".to_owned();
                            } else {
                                disconnect_reason = "Host disconnected.".to_owned();
                            }
                            break;
                        }
                        Some(Ok(_)) => {
                            last_inbound = Instant::now();
                        }
                        Some(Err(error)) => {
                            disconnect_reason = format!("Connection interrupted: {error}");
                            disconnect_offline = true;
                            break;
                        }
                        None => {
                            disconnect_reason = "Host disconnected.".to_owned();
                            break;
                        }
                    }
                }
            }
        }

        // Fail any remaining staged uploads whose URL RPC never completed before disconnect.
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
            route.token = None;
            let _ = evt_tx.unbounded_send(TransportEvent::Revoked {
                reason: disconnect_reason,
            });
            if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                return;
            }
            continue;
        }

        // Check immediately if the disconnect was actually caused by session revocation.
        if let AuthOutcome::Revoked(reason) =
            check_session_revocation(&http, &route.base_url, route.token.as_deref()).await
        {
            route.token = None;
            let _ = evt_tx.unbounded_send(TransportEvent::Revoked { reason });
            if !wait_for_relink_command(&mut cmd_rx, &mut route, &mut driver, &evt_tx).await {
                return;
            }
            continue;
        }

        attempt = attempt.saturating_add(1);
        let _ = evt_tx.unbounded_send(TransportEvent::Disconnected {
            attempt,
            reason: disconnect_reason,
            offline: disconnect_offline,
        });
        let delay = backoff_delay(attempt);
        if !wait_for_retry_or_shutdown(&mut cmd_rx, &mut route, &mut driver, &evt_tx, Some(delay))
            .await
        {
            return;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_native_attachment_upload(
    http: reqwest::Client,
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
    tokio::spawn(async move {
        let upload_url = match resolve_same_origin_url(&base_url, &relative_url) {
            Ok(url) => url,
            Err(error) => {
                let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploadFailed {
                    local_id,
                    message: error.to_string(),
                });
                return;
            }
        };
        let size_bytes = staged.bytes.len() as u64;
        let mut req = http
            .post(upload_url)
            .header("content-type", &staged.mime_type)
            .body(staged.bytes);
        if let Some(tok) = &bearer {
            req = req.bearer_auth(tok);
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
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
            Ok(resp) => {
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploadFailed {
                    local_id,
                    message: format!("Upload rejected (HTTP {status}): {}", text.trim()),
                });
            }
            Err(error) => {
                let _ = evt_tx.unbounded_send(TransportEvent::AttachmentUploadFailed {
                    local_id,
                    message: format!("Upload failed: {error}"),
                });
            }
        }
    });
}

async fn exchange_bootstrap_token(
    http: &reqwest::Client,
    base_url: &Url,
    credential: &str,
    scopes: Option<&[String]>,
    dpop_keypair: Option<&DpopKeyPair>,
) -> anyhow::Result<TokenExchangeResponse> {
    let url = endpoint_url(base_url, OAUTH_TOKEN_PATH)?;
    let body = TokenExchangeRequest::bootstrap(credential, scopes);
    let mut req = http.post(url.clone()).form(&body);
    if let Some(kp) = dpop_keypair
        && let Ok(proof) = kp.create_proof("POST", url.as_str(), None, None)
    {
        req = req.header("DPoP", proof);
    }
    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("Pairing failed (HTTP {}): {}", status.as_u16(), text.trim());
    }
    Ok(resp.json::<TokenExchangeResponse>().await?)
}

async fn revoke_remote_session(http: &reqwest::Client, base_url: &Url, token: Option<&str>) {
    let Ok(url) = endpoint_url(base_url, AUTH_CLIENTS_REVOKE_PATH) else {
        return;
    };
    let mut req = http.post(url).json(&serde_json::json!({}));
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let _ = req.send().await;
}

async fn fetch_environment_discovery(
    http: &reqwest::Client,
    base_url: &Url,
) -> Option<EnvironmentDiscoveryDocument> {
    let url = endpoint_url(base_url, WELL_KNOWN_ENVIRONMENT_PATH).ok()?;
    let resp = http.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<EnvironmentDiscoveryDocument>().await.ok()
}

async fn check_session_revocation(
    http: &reqwest::Client,
    base_url: &Url,
    token: Option<&str>,
) -> AuthOutcome {
    let Ok(url) = endpoint_url(base_url, AUTH_SESSION_PATH) else {
        return AuthOutcome::Transient {
            reason: "Invalid session URL".to_owned(),
            offline: false,
        };
    };
    let mut req = http.get(url);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    match req.send().await {
        Ok(resp) => {
            if resp.status() == StatusCode::UNAUTHORIZED || resp.status() == StatusCode::FORBIDDEN {
                return AuthOutcome::Revoked(
                    "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
                );
            }
            if let Ok(session) = resp.json::<AuthSessionState>().await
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
        Err(error) => AuthOutcome::Transient {
            reason: format!("Host unreachable: {error}"),
            offline: true,
        },
    }
}

async fn prepare_connection(
    http: &reqwest::Client,
    base_url: &Url,
    token: Option<&str>,
    expected_environment_id: Option<&str>,
) -> AuthOutcome {
    let session_url = match endpoint_url(base_url, AUTH_SESSION_PATH) {
        Ok(url) => url,
        Err(error) => {
            return AuthOutcome::Transient {
                reason: error.to_string(),
                offline: true,
            };
        }
    };

    let mut req = http.get(session_url);
    if let Some(tok) = token {
        req = req.bearer_auth(tok);
    }
    let session_resp = match req.send().await {
        Ok(resp) => resp,
        Err(error) => {
            return AuthOutcome::Transient {
                reason: format!("Could not reach host: {error}"),
                offline: true,
            };
        }
    };
    let status = session_resp.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return AuthOutcome::Revoked(
            "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
        );
    }
    if !status.is_success() {
        return AuthOutcome::Transient {
            reason: format!("Session check returned HTTP {}", status.as_u16()),
            offline: false,
        };
    }
    let session = match session_resp.json::<AuthSessionState>().await {
        Ok(state) => state,
        Err(error) => {
            return AuthOutcome::Transient {
                reason: format!("Invalid session response: {error}"),
                offline: false,
            };
        }
    };
    if !session.authenticated {
        return AuthOutcome::Revoked(
            "Sign in with a pairing credential to connect to this Sail host.".to_owned(),
        );
    }

    // Verify environment identity and scopes when an expected environment ID is bound to the route.
    if let Some(expected_env) = expected_environment_id
        && !expected_env.is_empty()
        && let Some(discovery) = fetch_environment_discovery(http, base_url).await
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

    // Mint an RPC WebSocket ticket if we have a bearer token.
    let ticket = if let Some(tok) = token {
        match mint_ws_ticket(http, base_url, tok).await {
            Ok(ticket) => Some(ticket),
            Err(TicketError::Revoked(reason)) => return AuthOutcome::Revoked(reason),
            Err(TicketError::Incompatible {
                message,
                required_version,
            }) => {
                return AuthOutcome::Incompatible {
                    message,
                    required_version,
                };
            }
            Err(TicketError::Transient { reason, offline }) => {
                return AuthOutcome::Transient { reason, offline };
            }
        }
    } else {
        None
    };

    let ws_url = match rpc_ws_url(base_url, ticket.as_deref()) {
        Ok(url) => url,
        Err(error) => {
            return AuthOutcome::Transient {
                reason: error.to_string(),
                offline: false,
            };
        }
    };
    AuthOutcome::Ready {
        session,
        ws_url,
        bearer: token.map(ToOwned::to_owned),
    }
}

enum TicketError {
    Revoked(String),
    Incompatible {
        message: String,
        required_version: u32,
    },
    Transient {
        reason: String,
        offline: bool,
    },
}

async fn mint_ws_ticket(
    http: &reqwest::Client,
    base_url: &Url,
    token: &str,
) -> Result<String, TicketError> {
    for (index, path) in [WS_TICKET_RPC_PATH, WS_TICKET_LEGACY_PATH]
        .iter()
        .enumerate()
    {
        let url = endpoint_url(base_url, path).map_err(|e| TicketError::Transient {
            reason: e.to_string(),
            offline: false,
        })?;
        let resp = http
            .post(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| TicketError::Transient {
                reason: format!("Could not mint RPC ticket: {e}"),
                offline: true,
            })?;
        let status = resp.status();
        if index == 0 && status == StatusCode::NOT_FOUND {
            continue;
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(TicketError::Revoked(
                "This device's sign-in expired or was revoked. Sign in again.".to_owned(),
            ));
        }
        let text = resp.text().await.unwrap_or_default();
        if let Some(RpcFailure::ProtocolIncompatible {
            message,
            required_version,
        }) = RpcFailure::from_http_status(status.as_u16(), &text)
        {
            return Err(TicketError::Incompatible {
                message,
                required_version,
            });
        }
        if !status.is_success() {
            return Err(TicketError::Transient {
                reason: format!("Ticket request failed with HTTP {}", status.as_u16()),
                offline: false,
            });
        }
        let parsed: WebSocketTicketResponse =
            serde_json::from_str(&text).map_err(|e| TicketError::Transient {
                reason: format!("Invalid ticket payload: {e}"),
                offline: false,
            })?;
        return Ok(parsed.ticket);
    }
    Err(TicketError::Transient {
        reason: "Server does not expose a WebSocket ticket endpoint.".to_owned(),
        offline: false,
    })
}

fn backoff_delay(attempt: u32) -> Duration {
    let millis = match attempt {
        0 | 1 => 250,
        2 => 600,
        3 => 1_200,
        4 => 2_500,
        _ => 5_000,
    };
    Duration::from_millis(millis)
}

fn handle_disconnected_command(
    cmd: TransportCommand,
    route: &mut NativeRouteState,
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
                route.token = token;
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
            route.token = None;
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

async fn wait_for_relink_command(
    cmd_rx: &mut mpsc::UnboundedReceiver<TransportCommand>,
    route: &mut NativeRouteState,
    driver: &mut RpcProtocolDriver,
    evt_tx: &mpsc::UnboundedSender<TransportEvent>,
) -> bool {
    while let Some(cmd) = cmd_rx.next().await {
        if let Some(keep_going) = handle_disconnected_command(cmd, route, driver, evt_tx) {
            return keep_going;
        }
    }
    false
}

async fn wait_for_retry_or_shutdown(
    cmd_rx: &mut mpsc::UnboundedReceiver<TransportCommand>,
    route: &mut NativeRouteState,
    driver: &mut RpcProtocolDriver,
    evt_tx: &mpsc::UnboundedSender<TransportEvent>,
    delay: Option<Duration>,
) -> bool {
    match delay {
        Some(duration) => {
            let sleep = tokio::time::sleep(duration);
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut sleep => return true,
                    cmd = cmd_rx.next() => {
                        let Some(cmd) = cmd else {
                            return false;
                        };
                        if let Some(keep_going) =
                            handle_disconnected_command(cmd, route, driver, evt_tx)
                        {
                            return keep_going;
                        }
                    }
                }
            }
        }
        None => wait_for_relink_command(cmd_rx, route, driver, evt_tx).await,
    }
}

fn spawn_native_history_fetch(
    http: reqwest::Client,
    base_url: Url,
    bearer_header: Option<String>,
    thread_id: String,
    before_cursor: String,
    evt_tx: mpsc::UnboundedSender<TransportEvent>,
) {
    tokio::spawn(async move {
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
        let mut req = http.get(url).header(
            crate::wire::ORCHESTRATION_PROTOCOL_HEADER,
            crate::wire::ORCHESTRATION_PROTOCOL_VERSION.to_string(),
        );
        if let Some(auth) = bearer_header {
            req = req.bearer_auth(auth);
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                match resp.json::<serde_json::Value>().await {
                    Ok(value) => {
                        let (projection, history_cursor, has_more_history) =
                            crate::wire::parse_thread_history_page(value);
                        let _ = evt_tx.unbounded_send(TransportEvent::OlderHistoryLoaded {
                            thread_id,
                            projection: Box::new(projection),
                            history_cursor,
                            has_more_history,
                        });
                    }
                    Err(err) => send_err(
                        format!("Failed to decode thread history page: {err}"),
                        thread_id,
                    ),
                }
            }
            Ok(resp) => send_err(
                format!(
                    "Failed to load older history (HTTP {}).",
                    resp.status().as_u16()
                ),
                thread_id,
            ),
            Err(err) => send_err(format!("Failed to load older history: {err}"), thread_id),
        }
    });
}
