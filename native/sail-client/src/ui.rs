//! Shared GPUI chat workflow view rendered identically on native desktop and browser WASM.

use std::collections::HashMap;

use futures_util::StreamExt;
use gpui::{
    Context, Entity, FocusHandle, FontWeight, Role, ScrollHandle, SharedString, Subscription,
    WeakEntity, Window, div, prelude::*, px, rgb,
};
use url::Url;

use crate::composer::{Composer, ComposerEvent};
use crate::state::{ChatState, ConnectionPhase, PendingMessageDispatch, TranscriptMessage};
use crate::transport::{
    ClientLaunchConfig, TransportCommand, TransportEvent, TransportHandle, generate_id,
    open_incumbent_url,
};
use crate::wire::incumbent_fallback_url;
use crate::{ACCENT, FONT, NextFocus, PreviousFocus};

const BG_MAIN: u32 = 0x18181b;
const BG_SIDEBAR: u32 = 0x202024;
const BG_ACTIVE_ROW: u32 = 0x323237;
const BG_USER_BUBBLE: u32 = 0x34343b;
const BG_BANNER_WARN: u32 = 0x3b2f1e;
const BG_BANNER_ERR: u32 = 0x3f1d24;
const BORDER_SUBTLE: u32 = 0x333337;
const BORDER_WARN: u32 = 0x78592b;
const BORDER_ERR: u32 = 0x7f2d3a;
const TEXT_PRIMARY: u32 = 0xe8e8eb;
const TEXT_MUTED: u32 = 0xa1a1aa;
const TEXT_WARN: u32 = 0xf5d08a;
const TEXT_ERR: u32 = 0xfca5a5;
const BTN_SEND_BG: u32 = 0x3b82f6;
const BTN_STOP_BG: u32 = 0xdc2626;
const BTN_DISABLED_BG: u32 = 0x2c2c32;

pub struct ChatApp {
    config: ClientLaunchConfig,
    incumbent_base: Option<Url>,
    pub state: ChatState,
    transport_tx: futures_channel::mpsc::UnboundedSender<TransportCommand>,
    composer: Entity<Composer>,
    credential_input: Entity<Composer>,
    sidebar_focus: FocusHandle,
    transcript_scroll: ScrollHandle,
    last_message_count: usize,
    last_text_len: usize,
    _subscriptions: Vec<Subscription>,
}

impl ChatApp {
    pub fn new(config: ClientLaunchConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let incumbent_base = config.parsed_incumbent_url();
        let initial_thread = config.thread_id.clone();
        let mut state = ChatState::new(config.server_label(), initial_thread);
        if let Some(env_id) = config.environment_id.clone() {
            state.environment.environment_id = Some(env_id);
        }

        let TransportHandle { tx, mut rx } = crate::transport::spawn(config.clone());

        let sidebar_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let composer = cx.new(|cx| {
            Composer::new(cx.focus_handle().tab_index(1).tab_stop(true)).with_metadata(
                "Message Sail",
                "Message Sail",
                "sail.composer",
                true,
            )
        });
        let credential_input = cx.new(|cx| {
            Composer::new(cx.focus_handle().tab_index(2).tab_stop(true)).with_metadata(
                "Paste pairing credential or token…",
                "Pairing credential",
                "sail.pairing.credential",
                false,
            )
        });

        let composer_focus = composer.read(cx).focus.clone();
        composer_focus.focus(window, cx);

        let sub_composer = cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            let ComposerEvent::Submit(text) = event;
            this.submit_message(text.clone(), window, cx);
        });
        let sub_credential =
            cx.subscribe_in(&credential_input, window, |this, _, event, window, cx| {
                let ComposerEvent::Submit(credential) = event;
                this.submit_credential(credential.clone(), window, cx);
            });

        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some(event) = rx.next().await {
                let updated = this.update(cx, |app, cx| {
                    app.handle_transport_event(event, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            config,
            incumbent_base,
            state,
            transport_tx: tx,
            composer,
            credential_input,
            sidebar_focus,
            transcript_scroll: ScrollHandle::new(),
            last_message_count: 0,
            last_text_len: 0,
            _subscriptions: vec![sub_composer, sub_credential],
        }
    }

    pub fn command_sender(&self) -> futures_channel::mpsc::UnboundedSender<TransportCommand> {
        self.transport_tx.clone()
    }

    fn handle_transport_event(&mut self, event: TransportEvent, cx: &mut Context<Self>) {
        match event {
            TransportEvent::Connecting => {
                if !self.state.connection.is_reconnecting() {
                    self.state.connection = ConnectionPhase::Connecting;
                }
            }
            TransportEvent::Pairing => {
                self.state.connection = ConnectionPhase::Pairing;
                self.state.error_banner = None;
            }
            TransportEvent::SessionUpdated(session) => {
                self.state.apply_session(session);
            }
            TransportEvent::EnvironmentInfo(info) => {
                self.state.apply_environment(info);
            }
            TransportEvent::Live => {
                self.state.mark_live();
            }
            TransportEvent::Disconnected {
                attempt,
                reason,
                offline,
            } => {
                self.state.mark_disconnected(attempt, reason, offline);
            }
            TransportEvent::Revoked { reason } => {
                self.state.mark_revoked(reason);
            }
            TransportEvent::IncompatibleProtocol {
                message,
                required_version,
            } => {
                self.state
                    .mark_incompatible_protocol(message, required_version);
            }
            TransportEvent::ShellItem(item) => {
                let prev_selected = self.state.selected_thread_id.clone();
                self.state.apply_shell_item(item);
                if prev_selected.is_none()
                    && let Some(selected) = self.state.selected_thread_id.clone()
                {
                    let _ = self
                        .transport_tx
                        .unbounded_send(TransportCommand::SelectThread {
                            thread_id: selected,
                            after_sequence: None,
                        });
                }
            }
            TransportEvent::ThreadSelected(thread_id) => {
                if self.state.select_thread(thread_id) {
                    self.last_message_count = 0;
                    self.last_text_len = 0;
                }
            }
            TransportEvent::ThreadItem { thread_id, item } => {
                self.state.apply_thread_item(&thread_id, item);
                let msgs = self
                    .state
                    .thread
                    .as_ref()
                    .map(|t| t.ordered_messages())
                    .unwrap_or_default();
                let total_len: usize = msgs.iter().map(|m| m.text.len()).sum();
                if msgs.len() != self.last_message_count || total_len != self.last_text_len {
                    self.last_message_count = msgs.len();
                    self.last_text_len = total_len;
                    self.transcript_scroll.scroll_to_bottom();
                }
            }
            TransportEvent::CommandAccepted {
                command_id,
                receipt,
            } => {
                self.state.record_command_accepted(&command_id, &receipt);
            }
            TransportEvent::CommandFailed {
                command_id,
                failure,
            } => {
                self.state.record_command_failed(&command_id, &failure);
            }
            TransportEvent::PairingFailed { message } => {
                self.state.error_banner = Some(message);
            }
        }

        let title = self.state.active_thread_title();
        let label = format!("Message {title}");
        self.composer.update(cx, |composer, cx| {
            composer.set_placeholder_and_label(label.clone(), label, cx);
        });
        self.publish_dom_state();
        cx.notify();
    }

    fn select_thread(&mut self, thread_id: String, cx: &mut Context<Self>) {
        if self.state.select_thread(thread_id.clone()) {
            self.last_message_count = 0;
            self.last_text_len = 0;
            let after_sequence = self.state.selected_thread_cursor();
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::SelectThread {
                    thread_id,
                    after_sequence,
                });
            let title = self.state.active_thread_title();
            let label = format!("Message {title}");
            self.composer.update(cx, |composer, cx| {
                composer.set_placeholder_and_label(label.clone(), label, cx);
            });
            self.publish_dom_state();
            cx.notify();
        }
    }

    fn submit_message(&mut self, raw_text: String, window: &Window, cx: &mut Context<Self>) {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return;
        }
        // In read-only or disconnected state, preserve draft and focus without dispatching.
        if !self.state.can_send() {
            if self.state.is_read_only() {
                self.state.error_banner = Some("This connection cannot change threads.".to_owned());
                self.publish_dom_state();
                cx.notify();
            }
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };

        let command_id = generate_id("cmd");
        let message_id = generate_id("msg");
        let text = trimmed.to_owned();
        self.state.pending_dispatch = Some(PendingMessageDispatch {
            command_id: command_id.clone(),
            thread_id: thread_id.clone(),
            message_id: message_id.clone(),
            text: text.clone(),
            sent_on_wire: true,
        });
        self.state.error_banner = None;
        self.composer.update(cx, |composer, cx| {
            composer.clear(window, cx);
        });
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::SendMessage {
                command_id,
                thread_id,
                message_id,
                text,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn stop_active_run(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_operate() || !self.state.connection.is_live() {
            return;
        }
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let active_run_id = self.state.active_run_id().map(ToOwned::to_owned);
        if active_run_id.is_none() {
            return;
        }
        self.state.stop_in_flight = true;
        let command_id = generate_id("stop");
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::StopThread {
                command_id,
                thread_id,
                active_run_id,
                supports_thread_stop: self.state.environment.supports_thread_stop,
            });
        self.publish_dom_state();
        cx.notify();
    }

    fn submit_credential(&mut self, raw: String, window: &Window, cx: &mut Context<Self>) {
        let credential = raw.trim().to_owned();
        if credential.is_empty() {
            return;
        }
        self.credential_input.update(cx, |input, cx| {
            input.clear(window, cx);
        });
        self.state.error_banner = None;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::SubmitCredential { credential });
        self.publish_dom_state();
        cx.notify();
    }

    fn retry_now(&mut self, cx: &mut Context<Self>) {
        let _ = self.transport_tx.unbounded_send(TransportCommand::RetryNow);
        self.publish_dom_state();
        cx.notify();
    }

    pub fn fallback_url(&self, feature: Option<&str>) -> Option<Url> {
        let base = self.incumbent_base.as_ref()?;
        incumbent_fallback_url(
            base,
            self.state
                .environment
                .environment_id
                .as_deref()
                .or(self.config.environment_id.as_deref()),
            self.state.selected_thread_id.as_deref(),
            feature,
        )
    }

    fn open_incumbent(&mut self, feature: Option<&str>, cx: &mut Context<Self>) {
        let Some(url) = self.fallback_url(feature) else {
            self.state.error_banner = Some("No incumbent Sail URL is configured.".to_owned());
            cx.notify();
            return;
        };
        if let Err(error) = open_incumbent_url(&url) {
            self.state.error_banner = Some(format!("Could not open incumbent Sail: {error}"));
        } else {
            self.state.fallback_notice = Some(format!("Opened in Sail: {}", url.as_str()));
        }
        self.publish_dom_state();
        cx.notify();
    }

    fn publish_dom_state(&self) {
        let messages = self
            .state
            .thread
            .as_ref()
            .map(|t| t.ordered_messages())
            .unwrap_or_default();
        let thread_seq = self.state.thread.as_ref().map_or(0, |t| t.sequence);
        let run_status = self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.latest_run_status())
            .unwrap_or("idle");
        let user_messages = messages.iter().filter(|m| m.role == "user").count();
        let assistant_messages = messages.iter().filter(|m| m.role != "user").count();
        let assistant_chars: usize = messages
            .iter()
            .filter(|m| m.role != "user")
            .map(|m| m.text.len())
            .sum();
        let last_assistant = messages
            .iter()
            .rev()
            .find(|m| m.role != "user")
            .map(|m| m.text.as_str())
            .unwrap_or("");
        let env_id = self
            .state
            .environment
            .environment_id
            .as_deref()
            .or(self.config.environment_id.as_deref())
            .unwrap_or("");
        let fallback_url = self.fallback_url(None);

        #[cfg(target_arch = "wasm32")]
        {
            crate::web::attribute("mode", "chat");
            crate::web::attribute("connection", self.state.connection.status_slug());
            crate::web::attribute(
                "offline",
                if self.state.connection.is_offline() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "stale",
                if self.state.is_stale() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "can-operate",
                if self.state.can_operate() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute(
                "read-only",
                if self.state.is_read_only() {
                    "true"
                } else {
                    "false"
                },
            );
            crate::web::attribute("env-id", env_id);
            crate::web::attribute(
                "thread",
                self.state.selected_thread_id.as_deref().unwrap_or(""),
            );
            crate::web::attribute("title", &self.state.active_thread_title());
            crate::web::attribute("shell-seq", &self.state.shell.snapshot_sequence.to_string());
            crate::web::attribute("thread-seq", &thread_seq.to_string());
            crate::web::attribute("messages", &messages.len().to_string());
            crate::web::attribute("user-messages", &user_messages.to_string());
            crate::web::attribute("assistant-messages", &assistant_messages.to_string());
            crate::web::attribute("assistant-chars", &assistant_chars.to_string());
            crate::web::attribute(
                "last-assistant",
                &last_assistant.chars().take(240).collect::<String>(),
            );
            crate::web::attribute("run-status", run_status);
            crate::web::attribute("active-run", self.state.active_run_id().unwrap_or(""));
            crate::web::attribute(
                "receipt",
                &self
                    .state
                    .last_receipt_sequence
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
            );
            crate::web::attribute(
                "error-banner",
                self.state.error_banner.as_deref().unwrap_or(""),
            );
            crate::web::attribute(
                "fallback-url",
                fallback_url.as_ref().map(Url::as_str).unwrap_or(""),
            );
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(path) = std::env::var("SAIL_EVENTS_LOG")
            && !path.is_empty()
        {
            use std::io::Write;
            let ts_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            let record = serde_json::json!({
                "tsMs": ts_ms,
                "connection": self.state.connection.status_slug(),
                "offline": self.state.connection.is_offline(),
                "stale": self.state.is_stale(),
                "canOperate": self.state.can_operate(),
                "readOnly": self.state.is_read_only(),
                "envId": env_id,
                "threadId": self.state.selected_thread_id,
                "title": self.state.active_thread_title(),
                "shellSeq": self.state.shell.snapshot_sequence,
                "threadSeq": thread_seq,
                "messages": messages.len(),
                "userMessages": user_messages,
                "assistantMessages": assistant_messages,
                "assistantChars": assistant_chars,
                "lastAssistant": last_assistant.chars().take(240).collect::<String>(),
                "runStatus": run_status,
                "activeRun": self.state.active_run_id(),
                "receipt": self.state.last_receipt_sequence,
                "errorBanner": self.state.error_banner,
                "fallbackUrl": fallback_url.as_ref().map(Url::as_str),
            });
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(file, "{record}");
            }
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let projects_by_id: HashMap<&str, &str> = self
            .state
            .shell
            .projects
            .iter()
            .map(|p| (p.id.as_str(), p.title.as_str()))
            .collect();
        let active_threads = self.state.shell.active_threads();
        let selected_id = self.state.selected_thread_id.clone();

        let mut list = div().flex_1().min_h_0().flex().flex_col().gap_1();
        if active_threads.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(rgb(TEXT_MUTED))
                    .child(if self.state.shell.has_snapshot {
                        "No threads yet"
                    } else {
                        "Loading threads…"
                    }),
            );
        } else {
            for (index, thread) in active_threads.iter().enumerate() {
                let is_selected = selected_id.as_deref() == Some(thread.id.as_str());
                let tid = thread.id.clone();
                let project_title = projects_by_id
                    .get(thread.project_id.as_str())
                    .copied()
                    .unwrap_or("");
                let row = div()
                    .id(("thread-row", index))
                    .role(Role::Button)
                    .aria_label(thread.title.clone())
                    .when(index == 0, |el| el.track_focus(&self.sidebar_focus))
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if is_selected {
                        rgb(0x4a4a55)
                    } else {
                        rgb(BG_SIDEBAR)
                    })
                    .bg(if is_selected {
                        rgb(BG_ACTIVE_ROW)
                    } else {
                        rgb(BG_SIDEBAR)
                    })
                    .focus(|style| style.border_color(rgb(ACCENT)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_thread(tid.clone(), cx);
                    }))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .font_weight(if is_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(thread.title.clone()),
                    )
                    .when(!project_title.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(TEXT_MUTED))
                                .child(project_title.to_owned()),
                        )
                    });
                list = list.child(row);
            }
        }

        let host_label = if self.state.server_label.is_empty() {
            "Sail".to_owned()
        } else {
            self.state.server_label.clone()
        };

        div()
            .w(px(236.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .border_r_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(BG_SIDEBAR))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(host_label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(TEXT_MUTED))
                            .child("GPUI"),
                    ),
            )
            .child(list)
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .text_size(px(11.))
                            .text_color(rgb(TEXT_MUTED))
                            .child("More in Sail"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(self.fallback_chip("diff-fallback", "Diff", Some("diff"), cx))
                            .child(self.fallback_chip(
                                "terminal-fallback",
                                "Terminal",
                                Some("terminal"),
                                cx,
                            ))
                            .child(self.fallback_chip(
                                "settings-fallback",
                                "Settings",
                                Some("settings"),
                                cx,
                            )),
                    ),
            )
    }

    fn fallback_chip(
        &self,
        id: &'static str,
        label: &'static str,
        feature: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("Open {label} in Sail"))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .bg(rgb(0x28282e))
            .text_size(px(12.))
            .text_color(rgb(TEXT_PRIMARY))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_incumbent(feature, cx);
            }))
            .child(label)
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        match &self.state.connection {
            ConnectionPhase::IncompatibleProtocol { message, .. } => {
                return Some(
                    div()
                        .mx_5()
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER_ERR))
                        .bg(rgb(BG_BANNER_ERR))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(TEXT_ERR))
                                .child(message.clone()),
                        )
                        .child(self.fallback_chip(
                            "incompatible-fallback",
                            "Open in Sail",
                            None,
                            cx,
                        )),
                );
            }
            ConnectionPhase::Reconnecting {
                offline, reason, ..
            } => {
                let stale = self.state.is_stale();
                let headline = if *offline {
                    if stale {
                        format!(
                            "{} is offline — showing saved transcript",
                            self.state.server_label
                        )
                    } else {
                        format!("{} is offline ({reason})", self.state.server_label)
                    }
                } else if stale {
                    format!(
                        "{} is reconnecting — catching up saved transcript",
                        self.state.server_label
                    )
                } else {
                    format!("{} is reconnecting", self.state.server_label)
                };
                return Some(
                    div()
                        .mx_5()
                        .mt_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER_WARN))
                        .bg(rgb(BG_BANNER_WARN))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(TEXT_WARN))
                                .child(headline),
                        )
                        .child(
                            div()
                                .id("retry-now")
                                .role(Role::Button)
                                .aria_label("Retry now")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(BORDER_WARN))
                                .bg(rgb(0x4c3a20))
                                .text_size(px(12.))
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.retry_now(cx)))
                                .child("Retry now"),
                        ),
                );
            }
            _ => {}
        }

        if let Some(error) = &self.state.error_banner {
            return Some(
                div()
                    .mx_5()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER_ERR))
                    .bg(rgb(BG_BANNER_ERR))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_ERR))
                            .child(error.clone()),
                    )
                    .child(
                        div()
                            .id("dismiss-error")
                            .role(Role::Button)
                            .aria_label("Dismiss")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.error_banner = None;
                                this.publish_dom_state();
                                cx.notify();
                            }))
                            .child("Dismiss"),
                    ),
            );
        }

        if self
            .state
            .thread
            .as_ref()
            .and_then(|t| t.latest_run_status())
            == Some("interrupted")
        {
            return Some(
                div()
                    .mx_5()
                    .mt_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .bg(rgb(0x27272d))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_MUTED))
                            .child("Turn stopped."),
                    ),
            );
        }

        None
    }

    fn render_transcript(&self) -> impl IntoElement {
        let mut container = div()
            .id("transcript-scroll")
            .track_scroll(&self.transcript_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_4()
            .px_5()
            .py_5();

        let Some(thread) = &self.state.thread else {
            return container.child(
                div()
                    .py_6()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Select a thread to begin."),
            );
        };

        if thread.projection.is_none() {
            return container.child(
                div()
                    .py_6()
                    .text_color(rgb(TEXT_MUTED))
                    .child("Loading transcript…"),
            );
        }

        let messages = thread.ordered_messages();
        if messages.is_empty() {
            let title = self.state.active_thread_title();
            return container.child(
                div()
                    .py_8()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT_PRIMARY))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .child("No messages yet. Send a prompt below to start a turn."),
                    ),
            );
        }

        for msg in messages {
            container = container.child(render_message_bubble(msg));
        }

        if self.state.active_run_id().is_some() {
            container = container.child(div().text_size(px(12.)).text_color(rgb(ACCENT)).child(
                if self.state.stop_in_flight {
                    "Stopping…"
                } else {
                    "Working…"
                },
            ));
        }

        container
    }

    fn render_relink_screen(&self, reason: String, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(TEXT_PRIMARY))
            .bg(rgb(BG_MAIN))
            .child(
                div()
                    .w(px(440.))
                    .p_6()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .bg(rgb(BG_SIDEBAR))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .id("pair-heading")
                            .role(Role::Heading)
                            .aria_label("Sign in again")
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Sign in again"),
                    )
                    .child(div().text_color(rgb(TEXT_MUTED)).child(reason))
                    .when_some(self.state.error_banner.clone(), |el, err| {
                        el.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(BORDER_ERR))
                                .bg(rgb(BG_BANNER_ERR))
                                .text_size(px(13.))
                                .text_color(rgb(TEXT_ERR))
                                .child(err),
                        )
                    })
                    .child(self.credential_input.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id("submit-pair")
                                    .role(Role::Button)
                                    .aria_label("Sign in")
                                    .px_4()
                                    .py_2()
                                    .rounded_md()
                                    .bg(rgb(BTN_SEND_BG))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let cred = this.credential_input.read(cx).text().to_owned();
                                        this.submit_credential(cred, window, cx);
                                    }))
                                    .child("Sign in"),
                            )
                            .child(self.fallback_chip("relink-fallback", "Open in Sail", None, cx)),
                    ),
            )
    }
}

fn render_message_bubble(msg: TranscriptMessage) -> impl IntoElement {
    if msg.role == "user" {
        div()
            .w_full()
            .flex()
            .justify_end()
            .child(
                div()
                    .max_w(px(560.))
                    .rounded_lg()
                    .px_3()
                    .py_2()
                    .bg(rgb(BG_USER_BUBBLE))
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(msg.text),
            )
            .into_any_element()
    } else {
        let label = if msg.streaming {
            format!("{} ▍", msg.text)
        } else {
            msg.text
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(SharedString::from(label)),
            )
            .into_any_element()
    }
}

impl Render for ChatApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let ConnectionPhase::Revoked { reason } = &self.state.connection {
            return self
                .render_relink_screen(reason.clone(), cx)
                .into_any_element();
        }

        let title = self.state.active_thread_title();
        let active_run = self.state.active_run_id().is_some();
        let read_only = self.state.is_read_only();
        let can_send = self.state.can_send();
        let status_badge = match &self.state.connection {
            ConnectionPhase::Live if read_only => "Read-only",
            ConnectionPhase::Live if self.state.is_stale() => "Syncing…",
            ConnectionPhase::Live => "Live",
            ConnectionPhase::Connecting => "Connecting…",
            ConnectionPhase::Pairing => "Signing in…",
            ConnectionPhase::Reconnecting { offline: true, .. } => "Offline",
            ConnectionPhase::Reconnecting { offline: false, .. } => "Reconnecting…",
            ConnectionPhase::Revoked { .. } => "Sign in required",
            ConnectionPhase::IncompatibleProtocol { .. } => "Update required",
        };

        let action_button = if active_run && self.state.can_operate() {
            div()
                .id("stop-button")
                .accessibility_id("sail.stop")
                .role(Role::Button)
                .aria_label("Stop")
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(BTN_STOP_BG))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xffffff))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.stop_active_run(cx)))
                .child(if self.state.stop_in_flight {
                    "Stopping…"
                } else {
                    "Stop"
                })
                .into_any_element()
        } else {
            let label = if read_only {
                "This connection cannot change threads."
            } else {
                "Send"
            };
            div()
                .id("send-button")
                .accessibility_id("sail.send")
                .role(Role::Button)
                .aria_label(label)
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if can_send {
                    rgb(BTN_SEND_BG)
                } else {
                    rgb(BTN_DISABLED_BG)
                })
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if can_send {
                    rgb(0xffffff)
                } else {
                    rgb(TEXT_MUTED)
                })
                .when(can_send, |el| el.cursor_pointer())
                .on_click(cx.listener(|this, _, window, cx| {
                    let draft = this.composer.read(cx).text().to_owned();
                    this.submit_message(draft, window, cx);
                }))
                .child("Send")
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(TEXT_PRIMARY))
            .bg(rgb(BG_MAIN))
            .on_action(|_: &NextFocus, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousFocus, window, cx| window.focus_prev(cx))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_5()
                            .py_3()
                            .border_b_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .id("thread-heading")
                                    .role(Role::Heading)
                                    .aria_label(title.clone())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .bg(rgb(0x27272e))
                                            .text_size(px(12.))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(status_badge),
                                    )
                                    .child(self.fallback_chip(
                                        "header-open-sail",
                                        "Open in Sail",
                                        None,
                                        cx,
                                    )),
                            ),
                    )
                    .children(self.render_banner(cx))
                    .child(self.render_transcript())
                    .child(
                        div()
                            .px_5()
                            .pb_5()
                            .pt_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .when(read_only, |el| {
                                el.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("This connection cannot change threads."),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(self.composer.clone()))
                                    .child(action_button),
                            ),
                    ),
            )
            .into_any_element()
    }
}
