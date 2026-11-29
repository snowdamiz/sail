//! Local notification transitions, unread/attention badges, and in-app toast queue.
//!
//! Notification preferences are strictly device-local and never synchronized to the server.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationMode {
    Off,
    #[default]
    Unfocused,
    Always,
}

impl NotificationMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Unfocused,
            Self::Unfocused => Self::Always,
            Self::Always => Self::Off,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Unfocused => "unfocused",
            Self::Always => "always",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" => Self::Off,
            "always" | "all" => Self::Always,
            _ => Self::Unfocused,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastSeverity {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub title: String,
    pub body: Option<String>,
    pub severity: ToastSeverity,
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NotificationState {
    next_toast_id: u64,
    pub toasts: Vec<ToastItem>,
    /// Threads with unread completion / approval / error activity.
    pub unread_threads: HashSet<String>,
    /// Tracks last observed run status per thread for edge-triggered notifications.
    last_thread_running: HashMap<String, bool>,
}

impl NotificationState {
    pub fn push_toast(
        &mut self,
        title: impl Into<String>,
        body: Option<String>,
        severity: ToastSeverity,
        thread_id: Option<String>,
    ) -> u64 {
        self.next_toast_id += 1;
        let id = self.next_toast_id;
        self.toasts.push(ToastItem {
            id,
            title: title.into(),
            body,
            severity,
            thread_id,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        id
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
    }

    pub fn mark_thread_read(&mut self, thread_id: &str) {
        self.unread_threads.remove(thread_id);
    }

    pub fn unread_count(&self) -> usize {
        self.unread_threads.len()
    }

    /// Observes a thread's running state transition and emits a notification when a background
    /// thread finishes a turn.
    #[allow(clippy::too_many_arguments)]
    pub fn observe_thread_running(
        &mut self,
        thread_id: &str,
        thread_title: &str,
        is_running: bool,
        is_selected_thread: bool,
        window_focused: bool,
        mode: NotificationMode,
        in_app_enabled: bool,
    ) -> Option<ToastItem> {
        let was_running = self
            .last_thread_running
            .insert(thread_id.to_owned(), is_running)
            .unwrap_or(false);

        if was_running && !is_running && (!is_selected_thread || !window_focused) {
            self.unread_threads.insert(thread_id.to_owned());
            let should_notify = match mode {
                NotificationMode::Off => false,
                NotificationMode::Unfocused => !window_focused || !is_selected_thread,
                NotificationMode::Always => true,
            };
            if should_notify && in_app_enabled {
                let id = self.push_toast(
                    format!("Finished: {thread_title}"),
                    None,
                    ToastSeverity::Success,
                    Some(thread_id.to_owned()),
                );
                return self.toasts.iter().find(|t| t.id == id).cloned();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_toast_and_unread_badge_on_background_completion() {
        let mut state = NotificationState::default();
        assert!(
            state
                .observe_thread_running(
                    "t-1",
                    "Deploy checks",
                    true,
                    false,
                    true,
                    NotificationMode::Unfocused,
                    true,
                )
                .is_none()
        );
        let toast = state
            .observe_thread_running(
                "t-1",
                "Deploy checks",
                false,
                false,
                true,
                NotificationMode::Unfocused,
                true,
            )
            .expect("should notify");
        assert!(toast.title.contains("Deploy checks"));
        assert_eq!(state.unread_count(), 1);
        state.mark_thread_read("t-1");
        assert_eq!(state.unread_count(), 0);
    }
}
