//! Shared deterministic client state and Orchestration v2 projection reducer.
//!
//! Mirrors `packages/client-runtime/src/state/shellReducer.ts`,
//! `packages/client-runtime/src/state/threadStream.ts`, and
//! `packages/client-runtime/src/state/orchestrationV2Projection.ts`.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::wire::{
    AuthSessionState, ConversationMessage, DomainEvent, OrchestrationRun, ProjectShell, RpcFailure,
    ServerEnvironmentInfo, ShellSnapshot, ShellStreamItem, ThreadProjection, ThreadShell,
    ThreadStreamItem, TurnItem, VisibleTurnItem,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionPhase {
    Connecting,
    Pairing,
    Live,
    /// Transport lost or resuming.
    /// `offline == true` distinguishes network-offline from a transient reconnect while catching up.
    Reconnecting {
        attempt: u32,
        reason: String,
        offline: bool,
    },
    /// Active session was revoked or became unauthenticated; user must re-pair / sign in again.
    Revoked {
        reason: String,
    },
    /// Server rejected orchestration protocol alignment (HTTP 426).
    IncompatibleProtocol {
        message: String,
        required_version: u32,
    },
}

impl ConnectionPhase {
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Live)
    }

    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Reconnecting { offline: true, .. })
    }

    pub fn is_reconnecting(&self) -> bool {
        matches!(self, Self::Reconnecting { .. })
    }

    pub fn is_revoked(&self) -> bool {
        matches!(self, Self::Revoked { .. })
    }

    pub fn status_slug(&self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Pairing => "pairing",
            Self::Live => "live",
            Self::Reconnecting { offline: true, .. } => "offline",
            Self::Reconnecting { offline: false, .. } => "reconnecting",
            Self::Revoked { .. } => "revoked",
            Self::IncompatibleProtocol { .. } => "incompatible",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShellState {
    pub snapshot_sequence: u64,
    pub has_snapshot: bool,
    pub synchronized: bool,
    pub stale: bool,
    pub projects: Vec<ProjectShell>,
    pub threads: Vec<ThreadShell>,
}

impl ShellState {
    pub fn apply_snapshot(&mut self, snapshot: ShellSnapshot) {
        self.snapshot_sequence = snapshot.snapshot_sequence;
        self.has_snapshot = true;
        self.projects = snapshot.projects;
        self.threads = snapshot.threads;
    }

    pub fn apply_enrichment_snapshot(
        &mut self,
        snapshot: ShellSnapshot,
        resolved_roots: &[String],
    ) {
        if !self.has_snapshot {
            self.apply_snapshot(snapshot);
            return;
        }
        let resolved: HashSet<&str> = resolved_roots.iter().map(String::as_str).collect();
        let next_by_id: HashMap<&str, &ProjectShell> = snapshot
            .projects
            .iter()
            .map(|p| (p.id.as_str(), p))
            .collect();
        for project in &mut self.projects {
            if let Some(candidate) = next_by_id.get(project.id.as_str())
                && candidate.workspace_root == project.workspace_root
                && (resolved.is_empty() || resolved.contains(project.workspace_root.as_str()))
            {
                project.title = candidate.title.clone();
            }
        }
    }

    pub fn mark_disconnected(&mut self) {
        self.synchronized = false;
        if self.has_snapshot {
            self.stale = true;
        }
    }

    pub fn apply_item(&mut self, item: ShellStreamItem) {
        match item {
            ShellStreamItem::Synchronized => {
                self.synchronized = true;
                self.stale = false;
            }
            ShellStreamItem::SnapshotRequired => {
                self.synchronized = false;
                if self.has_snapshot {
                    self.stale = true;
                }
            }
            ShellStreamItem::Snapshot {
                snapshot,
                resolved_repository_identity_roots,
            } => {
                if let Some(roots) = resolved_repository_identity_roots {
                    self.apply_enrichment_snapshot(snapshot, &roots);
                } else {
                    self.apply_snapshot(snapshot);
                }
            }
            ShellStreamItem::ProjectUpdated { sequence, project } => {
                if sequence <= self.snapshot_sequence {
                    return;
                }
                self.snapshot_sequence = sequence;
                if let Some(existing) = self.projects.iter_mut().find(|p| p.id == project.id) {
                    *existing = project;
                } else {
                    self.projects.push(project);
                }
            }
            ShellStreamItem::ProjectRemoved {
                sequence,
                project_id,
            } => {
                if sequence <= self.snapshot_sequence {
                    return;
                }
                self.snapshot_sequence = sequence;
                self.projects.retain(|p| p.id != project_id);
            }
            ShellStreamItem::ThreadUpdated {
                sequence,
                location,
                thread,
            } => {
                if sequence <= self.snapshot_sequence {
                    return;
                }
                self.snapshot_sequence = sequence;
                if location == "active" {
                    let thread = *thread;
                    if let Some(existing) = self.threads.iter_mut().find(|t| t.id == thread.id) {
                        *existing = thread;
                    } else {
                        self.threads.push(thread);
                    }
                } else {
                    self.threads.retain(|t| t.id != thread.id);
                }
            }
            ShellStreamItem::ThreadRemoved {
                sequence,
                thread_id,
                ..
            } => {
                if sequence <= self.snapshot_sequence {
                    return;
                }
                self.snapshot_sequence = sequence;
                self.threads.retain(|t| t.id != thread_id);
            }
        }
    }

    pub fn active_threads(&self) -> Vec<&ThreadShell> {
        self.threads
            .iter()
            .filter(|t| t.archived_at.is_none() && t.deleted_at.is_none())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThreadState {
    pub thread_id: String,
    pub sequence: u64,
    pub synchronized: bool,
    /// True when showing previously cached projection data while disconnected/catching up.
    pub stale: bool,
    pub has_more_history: bool,
    pub history_cursor: Option<String>,
    pub projection: Option<ThreadProjection>,
}

impl ThreadState {
    pub fn new(thread_id: impl Into<String>) -> Self {
        Self {
            thread_id: thread_id.into(),
            ..Default::default()
        }
    }

    pub fn mark_disconnected(&mut self) {
        self.synchronized = false;
        if self.projection.is_some() {
            self.stale = true;
        }
    }

    /// Atomically applies a snapshot (with its `snapshotSequence` cursor) or monotonic event.
    pub fn apply_item(&mut self, item: ThreadStreamItem) -> bool {
        match item {
            ThreadStreamItem::Snapshot {
                snapshot_sequence,
                projection,
                history_cursor,
                has_more_history,
            } => {
                self.thread_id = projection.thread.id.clone();
                self.sequence = snapshot_sequence;
                self.projection = Some(*projection);
                self.has_more_history = has_more_history;
                self.history_cursor = if has_more_history {
                    history_cursor
                } else {
                    None
                };
                self.stale = false;
                true
            }
            ThreadStreamItem::Synchronized => {
                self.synchronized = true;
                self.stale = false;
                true
            }
            ThreadStreamItem::UnknownEvent { sequence, .. } => {
                if sequence <= self.sequence {
                    return false;
                }
                self.sequence = sequence;
                true
            }
            ThreadStreamItem::Event { sequence, event } => {
                if sequence <= self.sequence {
                    return false;
                }
                let Some(projection) = self.projection.as_mut() else {
                    return false;
                };
                if event.thread_id != projection.thread.id {
                    return false;
                }
                apply_domain_event(projection, &event);
                self.sequence = sequence;
                true
            }
        }
    }

    pub fn title(&self) -> Option<&str> {
        self.projection.as_ref().map(|p| p.thread.title.as_str())
    }

    pub fn active_run(&self) -> Option<&OrchestrationRun> {
        self.projection
            .as_ref()?
            .runs
            .iter()
            .rev()
            .find(|run| run.is_active())
    }

    pub fn latest_run(&self) -> Option<&OrchestrationRun> {
        self.projection.as_ref()?.runs.last()
    }

    pub fn latest_run_status(&self) -> Option<&str> {
        self.latest_run().map(|run| run.status.as_str())
    }

    pub fn contains_message_id(&self, message_id: &str) -> bool {
        let Some(projection) = &self.projection else {
            return false;
        };
        if projection.messages.iter().any(|m| m.id == message_id) {
            return true;
        }
        projection
            .runs
            .iter()
            .any(|r| r.user_message_id.as_deref() == Some(message_id))
    }

    /// Ordered user & assistant conversation messages matching incumbent projection ordering.
    pub fn ordered_messages(&self) -> Vec<TranscriptMessage> {
        let Some(projection) = &self.projection else {
            return Vec::new();
        };
        let mut out: Vec<TranscriptMessage> = projection
            .messages
            .iter()
            .map(|m| TranscriptMessage {
                id: m.id.clone(),
                role: m.role.clone(),
                text: m.text.clone(),
                streaming: m.streaming,
            })
            .collect();
        let mut seen: HashSet<String> = out.iter().map(|m| m.id.clone()).collect();
        for row in &projection.visible_turn_items {
            let role = match row.item.item_type.as_str() {
                "user_message" => "user",
                "assistant_message" => "assistant",
                _ => continue,
            };
            let id = row
                .item
                .message_id
                .clone()
                .unwrap_or_else(|| row.item.id.clone());
            if seen.insert(id.clone()) {
                out.push(TranscriptMessage {
                    id,
                    role: role.to_owned(),
                    text: row.item.text.clone().unwrap_or_default(),
                    streaming: row.item.streaming.unwrap_or(false),
                });
            }
        }
        out
    }
}

fn apply_domain_event(projection: &mut ThreadProjection, event: &DomainEvent) {
    let keep_updated_at = matches!(
        event.event_type.as_str(),
        "thread.visited" | "thread.tags-updated" | "thread.marked-unread" | "thread.visit-recorded"
    );
    if !keep_updated_at && !event.occurred_at.is_empty() {
        projection.updated_at = event.occurred_at.clone();
    }

    match event.event_type.as_str() {
        "thread.created"
        | "thread.archived"
        | "thread.unarchived"
        | "thread.deleted"
        | "thread.settled"
        | "thread.unsettled"
        | "thread.snoozed"
        | "thread.unsnoozed"
        | "thread.auto-settle-set"
        | "thread.pinned"
        | "thread.unpinned"
        | "thread.pin-reordered"
        | "thread.active-reordered"
        | "thread.metadata-updated"
        | "thread.pull-request-synced"
        | "thread.issue-synced"
        | "thread.runtime-mode-updated"
        | "thread.interaction-mode-updated"
        | "thread.model-selection-updated"
        | "thread.provider-switched"
        | "thread.guest-share-updated"
        | "thread.transfer-state-updated"
        | "thread.visited"
        | "thread.tags-updated"
        | "thread.marked-unread" => {
            if let Ok(thread) = serde_json::from_value::<ThreadShell>(event.payload.clone()) {
                projection.thread = thread;
            }
        }
        "run.created" | "run.updated" => {
            if let Ok(run) = serde_json::from_value::<OrchestrationRun>(event.payload.clone()) {
                upsert_by_id(&mut projection.runs, run, |r| r.id.as_str());
            }
        }
        "message.updated" => {
            if let Ok(message) =
                serde_json::from_value::<ConversationMessage>(event.payload.clone())
            {
                upsert_by_id(&mut projection.messages, message, |m| m.id.as_str());
            }
        }
        "turn-item.updated" => {
            if let Ok(mut item) = serde_json::from_value::<TurnItem>(event.payload.clone()) {
                // Restore deduped message body if the server omitted text on a turn item.
                if (item.text.is_none() || item.text_omitted || item.text.as_deref() == Some(""))
                    && let Some(mid) = &item.message_id
                    && let Some(msg) = projection.messages.iter().rev().find(|m| &m.id == mid)
                {
                    item.text = Some(msg.text.clone());
                    item.text_omitted = false;
                }
                upsert_by_id(&mut projection.turn_items, item.clone(), |t| t.id.as_str());
                upsert_visible_turn_item(&mut projection.visible_turn_items, item);
            }
        }
        _ => {}
    }
}

fn upsert_by_id<T>(items: &mut Vec<T>, value: T, id_of: impl Fn(&T) -> &str) {
    let target_id = id_of(&value).to_owned();
    if let Some(existing) = items.iter_mut().find(|item| id_of(item) == target_id) {
        *existing = value;
    } else {
        items.push(value);
    }
}

fn upsert_visible_turn_item(rows: &mut Vec<VisibleTurnItem>, item: TurnItem) {
    if let Some(existing) = rows.iter_mut().rev().find(|r| r.source_item_id == item.id)
        && existing.item.ordinal == item.ordinal
    {
        existing.item = item;
        return;
    }
    rows.retain(|r| r.source_item_id != item.id);
    let insert_at = rows
        .iter()
        .position(|row| {
            row.visibility == "local"
                && (row.item.ordinal > item.ordinal
                    || (row.item.ordinal == item.ordinal && row.item.id > item.id))
        })
        .unwrap_or(rows.len());
    rows.insert(
        insert_at,
        VisibleTurnItem {
            position: insert_at,
            visibility: "local".to_owned(),
            source_thread_id: item.thread_id.clone(),
            source_item_id: item.id.clone(),
            item,
        },
    );
    for (idx, row) in rows.iter_mut().enumerate() {
        row.position = idx;
    }
}

/// Tracks an in-flight user message dispatch so a disconnect after acceptance
/// never produces duplicate turns (same `command_id` and `message_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingMessageDispatch {
    pub command_id: String,
    pub thread_id: String,
    pub message_id: String,
    pub text: String,
    pub sent_on_wire: bool,
}

/// Complete shared state of the Sail GPUI chat client.
#[derive(Debug, Clone)]
pub struct ChatState {
    pub server_label: String,
    pub environment: ServerEnvironmentInfo,
    pub session: AuthSessionState,
    pub connection: ConnectionPhase,
    pub shell: ShellState,
    pub selected_thread_id: Option<String>,
    pub thread: Option<ThreadState>,
    pub thread_cache: HashMap<String, ThreadState>,
    pub pending_dispatch: Option<PendingMessageDispatch>,
    pub stop_in_flight: bool,
    pub last_receipt_sequence: Option<u64>,
    pub error_banner: Option<String>,
    pub fallback_notice: Option<String>,
}

impl ChatState {
    pub fn new(server_label: impl Into<String>, initial_thread_id: Option<String>) -> Self {
        let thread = initial_thread_id.as_deref().map(ThreadState::new);
        Self {
            server_label: server_label.into(),
            environment: ServerEnvironmentInfo::default(),
            session: AuthSessionState::default(),
            connection: ConnectionPhase::Connecting,
            shell: ShellState::default(),
            selected_thread_id: initial_thread_id,
            thread,
            thread_cache: HashMap::new(),
            pending_dispatch: None,
            stop_in_flight: false,
            last_receipt_sequence: None,
            error_banner: None,
            fallback_notice: None,
        }
    }

    pub fn can_operate(&self) -> bool {
        self.session.can_operate()
    }

    pub fn is_read_only(&self) -> bool {
        self.session.authenticated && !self.session.can_operate()
    }

    pub fn can_send(&self) -> bool {
        self.connection.is_live()
            && self.session.can_operate()
            && self.selected_thread_id.is_some()
            && self.pending_dispatch.is_none()
    }

    pub fn is_stale(&self) -> bool {
        self.shell.stale || self.thread.as_ref().is_some_and(|t| t.stale)
    }

    pub fn active_run_id(&self) -> Option<&str> {
        self.thread
            .as_ref()
            .and_then(|t| t.active_run())
            .map(|r| r.id.as_str())
    }

    pub fn active_thread_title(&self) -> String {
        if let Some(title) = self.thread.as_ref().and_then(ThreadState::title) {
            return title.to_owned();
        }
        if let Some(id) = &self.selected_thread_id
            && let Some(shell_thread) = self.shell.threads.iter().find(|t| &t.id == id)
        {
            return shell_thread.title.clone();
        }
        "Sail".to_owned()
    }

    pub fn selected_thread_cursor(&self) -> Option<u64> {
        self.thread
            .as_ref()
            .filter(|t| t.projection.is_some())
            .map(|t| t.sequence)
    }

    pub fn select_thread(&mut self, thread_id: String) -> bool {
        if self.selected_thread_id.as_deref() == Some(thread_id.as_str()) {
            return false;
        }
        if let Some(prev) = self.thread.take()
            && prev.projection.is_some()
        {
            self.thread_cache.insert(prev.thread_id.clone(), prev);
        }
        self.selected_thread_id = Some(thread_id.clone());
        let next = self
            .thread_cache
            .remove(&thread_id)
            .unwrap_or_else(|| ThreadState::new(thread_id));
        self.thread = Some(next);
        self.stop_in_flight = false;
        self.error_banner = None;
        true
    }

    pub fn apply_session(&mut self, session: AuthSessionState) {
        let was_authenticated = self.session.authenticated;
        self.session = session;
        if !self.session.authenticated {
            self.connection = ConnectionPhase::Revoked {
                reason: if was_authenticated {
                    "This device's sign-in expired or was revoked. Sign in again with a pairing credential."
                        .to_owned()
                } else {
                    "Sign in with a pairing credential to connect to this Sail host.".to_owned()
                },
            };
        }
    }

    pub fn apply_environment(&mut self, info: ServerEnvironmentInfo) {
        if let Some(label) = &info.label
            && !label.is_empty()
        {
            self.server_label = label.clone();
        }
        self.environment = info;
    }

    pub fn mark_live(&mut self) {
        self.connection = ConnectionPhase::Live;
        self.error_banner = None;
    }

    pub fn mark_disconnected(&mut self, attempt: u32, reason: String, offline: bool) {
        self.shell.mark_disconnected();
        if let Some(thread) = &mut self.thread {
            thread.mark_disconnected();
        }
        for cached in self.thread_cache.values_mut() {
            cached.mark_disconnected();
        }
        self.stop_in_flight = false;
        self.connection = ConnectionPhase::Reconnecting {
            attempt,
            reason,
            offline,
        };
    }

    pub fn mark_revoked(&mut self, reason: String) {
        self.session.authenticated = false;
        self.shell.mark_disconnected();
        if let Some(thread) = &mut self.thread {
            thread.mark_disconnected();
        }
        for cached in self.thread_cache.values_mut() {
            cached.mark_disconnected();
        }
        self.pending_dispatch = None;
        self.stop_in_flight = false;
        self.connection = ConnectionPhase::Revoked { reason };
    }

    pub fn mark_incompatible_protocol(&mut self, message: String, required_version: u32) {
        self.connection = ConnectionPhase::IncompatibleProtocol {
            message,
            required_version,
        };
    }

    pub fn apply_shell_item(&mut self, item: ShellStreamItem) {
        self.shell.apply_item(item);
        if self.selected_thread_id.is_none()
            && let Some(first) = self.shell.active_threads().first()
        {
            self.selected_thread_id = Some(first.id.clone());
            self.thread = Some(ThreadState::new(first.id.clone()));
        }
    }

    pub fn apply_thread_item(&mut self, thread_id: &str, item: ThreadStreamItem) {
        if self.selected_thread_id.as_deref() != Some(thread_id) {
            return;
        }
        let thread = self
            .thread
            .get_or_insert_with(|| ThreadState::new(thread_id.to_owned()));
        thread.apply_item(item);

        // If a pending message is already reflected in the resumed/live thread projection,
        // settle the pending dispatch immediately so reconnect never sends a duplicate turn.
        if let Some(pending) = &self.pending_dispatch
            && pending.thread_id == thread_id
            && thread.contains_message_id(&pending.message_id)
        {
            self.pending_dispatch = None;
        }
        if thread.active_run().is_none() {
            self.stop_in_flight = false;
        }
    }

    pub fn record_command_accepted(&mut self, command_id: &str, receipt: &Value) {
        if let Some(seq) = receipt.get("sequence").and_then(Value::as_u64) {
            self.last_receipt_sequence = Some(seq);
        }
        if self
            .pending_dispatch
            .as_ref()
            .is_some_and(|p| p.command_id == command_id)
        {
            self.pending_dispatch = None;
        }
        self.error_banner = None;
    }

    pub fn record_command_failed(&mut self, command_id: &str, failure: &RpcFailure) {
        if self
            .pending_dispatch
            .as_ref()
            .is_some_and(|p| p.command_id == command_id)
        {
            self.pending_dispatch = None;
        }
        self.stop_in_flight = false;
        self.error_banner = Some(failure.display_message());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{ConversationMessage, OrchestrationRun, ThreadProjection, ThreadShell};
    use serde_json::json;

    fn sample_projection(thread_id: &str, title: &str) -> ThreadProjection {
        ThreadProjection {
            thread: ThreadShell {
                id: thread_id.to_owned(),
                project_id: "proj-1".to_owned(),
                title: title.to_owned(),
                updated_at: "2026-11-28T00:00:00.000Z".to_owned(),
                created_at: "2026-11-28T00:00:00.000Z".to_owned(),
                archived_at: None,
                deleted_at: None,
                model_selection: None,
                runtime_mode: Some("full-access".to_owned()),
                interaction_mode: Some("default".to_owned()),
            },
            updated_at: "2026-11-28T00:00:00.000Z".to_owned(),
            messages: Vec::new(),
            runs: Vec::new(),
            turn_items: Vec::new(),
            visible_turn_items: Vec::new(),
        }
    }

    #[test]
    fn thread_state_applies_snapshot_cursor_atomically_and_deduplicates_replay() {
        let mut thread = ThreadState::new("t-1");
        assert!(thread.apply_item(ThreadStreamItem::Snapshot {
            snapshot_sequence: 10,
            projection: Box::new(sample_projection("t-1", "Replay")),
            history_cursor: None,
            has_more_history: false,
        }));
        assert_eq!(thread.sequence, 10);
        assert!(!thread.stale);

        // Stale sequence (<= 10) must be ignored.
        let stale_event = ThreadStreamItem::Event {
            sequence: 10,
            event: DomainEvent {
                id: "ev-10".to_owned(),
                thread_id: "t-1".to_owned(),
                run_id: None,
                occurred_at: "2026-11-28T00:00:01.000Z".to_owned(),
                event_type: "message.updated".to_owned(),
                payload: json!({
                    "id": "m-stale",
                    "role": "user",
                    "text": "Should not appear",
                    "streaming": false
                }),
            },
        };
        assert!(!thread.apply_item(stale_event));
        assert!(thread.ordered_messages().is_empty());

        // Monotonic event advances cursor and updates messages.
        let live_event = ThreadStreamItem::Event {
            sequence: 11,
            event: DomainEvent {
                id: "ev-11".to_owned(),
                thread_id: "t-1".to_owned(),
                run_id: Some("r-1".to_owned()),
                occurred_at: "2026-11-28T00:00:02.000Z".to_owned(),
                event_type: "message.updated".to_owned(),
                payload: json!({
                    "id": "m-1",
                    "role": "assistant",
                    "text": "Hello",
                    "streaming": true
                }),
            },
        };
        assert!(thread.apply_item(live_event));
        assert_eq!(thread.sequence, 11);
        assert_eq!(thread.ordered_messages().len(), 1);
        assert!(thread.ordered_messages()[0].streaming);

        // Unknown event advances cursor without corrupting state.
        assert!(thread.apply_item(ThreadStreamItem::UnknownEvent {
            sequence: 12,
            event_type: "future.event".to_owned(),
        }));
        assert_eq!(thread.sequence, 12);

        // Disconnect marks cached projection stale, then synchronized clears stale.
        thread.mark_disconnected();
        assert!(thread.stale);
        assert!(!thread.synchronized);
        thread.apply_item(ThreadStreamItem::Synchronized);
        assert!(!thread.stale);
        assert!(thread.synchronized);
    }

    #[test]
    fn distinguishes_offline_from_stale_and_settles_pending_dispatch_on_resume() {
        let mut state = ChatState::new("Local Sail", Some("t-1".to_owned()));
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
        state.apply_thread_item(
            "t-1",
            ThreadStreamItem::Snapshot {
                snapshot_sequence: 2,
                projection: Box::new(sample_projection("t-1", "Tour")),
                history_cursor: None,
                has_more_history: false,
            },
        );
        state.apply_thread_item("t-1", ThreadStreamItem::Synchronized);
        assert!(!state.is_stale());
        assert!(!state.connection.is_offline());

        // Dispatch started, then connection drops offline before Exit returns.
        state.pending_dispatch = Some(PendingMessageDispatch {
            command_id: "cmd-1".to_owned(),
            thread_id: "t-1".to_owned(),
            message_id: "msg-1".to_owned(),
            text: "Give me a short tour".to_owned(),
            sent_on_wire: true,
        });
        state.mark_disconnected(1, "network unreachable".to_owned(), true);
        assert!(state.connection.is_offline());
        assert!(state.is_stale());
        assert!(!state.can_send());

        // Reconnect resumes with message already committed on the server:
        // pending dispatch settles cleanly with zero duplicate send!
        state.mark_disconnected(2, "resuming stream".to_owned(), false);
        assert!(!state.connection.is_offline());
        assert!(state.is_stale());
        let mut resumed = sample_projection("t-1", "Tour");
        resumed.messages.push(ConversationMessage {
            id: "msg-1".to_owned(),
            role: "user".to_owned(),
            text: "Give me a short tour".to_owned(),
            streaming: false,
            run_id: Some("run-1".to_owned()),
            created_at: None,
            updated_at: None,
        });
        resumed.runs.push(OrchestrationRun {
            id: "run-1".to_owned(),
            thread_id: "t-1".to_owned(),
            ordinal: 1,
            user_message_id: Some("msg-1".to_owned()),
            status: "running".to_owned(),
        });
        state.apply_thread_item(
            "t-1",
            ThreadStreamItem::Snapshot {
                snapshot_sequence: 10,
                projection: Box::new(resumed),
                history_cursor: None,
                has_more_history: false,
            },
        );
        state.apply_thread_item("t-1", ThreadStreamItem::Synchronized);
        state.mark_live();
        assert!(state.pending_dispatch.is_none());
        assert!(!state.is_stale());
        assert_eq!(state.active_run_id(), Some("run-1"));
    }

    #[test]
    fn read_only_session_blocks_send_and_revocation_transitions_to_relink() {
        let mut state = ChatState::new("Remote Sail", Some("t-1".to_owned()));
        state.apply_session(AuthSessionState {
            authenticated: true,
            session_method: Some("browser-session-cookie".to_owned()),
            scopes: vec!["orchestration:read".to_owned()],
            permissions: Some(vec!["orchestration:read".to_owned()]),
            expires_at: None,
        });
        state.mark_live();
        assert!(state.is_read_only());
        assert!(!state.can_send());

        state.apply_session(AuthSessionState {
            authenticated: false,
            ..Default::default()
        });
        assert!(state.connection.is_revoked());
        assert!(!state.can_send());
    }

    #[test]
    fn enrichment_snapshot_preserves_threads_and_non_matching_projects() {
        let mut shell = ShellState::default();
        shell.apply_item(ShellStreamItem::Snapshot {
            snapshot: ShellSnapshot {
                schema_version: 2,
                snapshot_sequence: 12,
                projects: vec![
                    ProjectShell {
                        id: "p-1".to_owned(),
                        title: "Alpha".to_owned(),
                        workspace_root: "/repo/a".to_owned(),
                    },
                    ProjectShell {
                        id: "p-2".to_owned(),
                        title: "Beta".to_owned(),
                        workspace_root: "/repo/b".to_owned(),
                    },
                ],
                threads: vec![ThreadShell {
                    id: "t-1".to_owned(),
                    project_id: "p-1".to_owned(),
                    title: "Existing thread".to_owned(),
                    updated_at: "2026-11-28T00:00:00Z".to_owned(),
                    created_at: "2026-11-28T00:00:00Z".to_owned(),
                    archived_at: None,
                    deleted_at: None,
                    model_selection: None,
                    runtime_mode: None,
                    interaction_mode: None,
                }],
                archived_threads: vec![],
            },
            resolved_repository_identity_roots: None,
        });

        // Enrichment refresh carries only a subset of projects and an empty threads array.
        shell.apply_item(ShellStreamItem::Snapshot {
            snapshot: ShellSnapshot {
                schema_version: 2,
                snapshot_sequence: 0,
                projects: vec![ProjectShell {
                    id: "p-1".to_owned(),
                    title: "Alpha Enriched".to_owned(),
                    workspace_root: "/repo/a".to_owned(),
                }],
                threads: vec![],
                archived_threads: vec![],
            },
            resolved_repository_identity_roots: Some(vec!["/repo/a".to_owned()]),
        });

        assert_eq!(shell.snapshot_sequence, 12);
        assert_eq!(shell.threads.len(), 1);
        assert_eq!(shell.threads[0].id, "t-1");
        assert_eq!(shell.projects.len(), 2);
        assert_eq!(shell.projects[0].title, "Alpha Enriched");
        assert_eq!(shell.projects[1].title, "Beta");
    }

    #[test]
    fn reselecting_previously_visited_thread_preserves_projection_and_cursor() {
        let mut state = ChatState::new("Local Sail", Some("t-1".to_owned()));
        state.apply_thread_item(
            "t-1",
            ThreadStreamItem::Snapshot {
                snapshot_sequence: 7,
                projection: Box::new(sample_projection("t-1", "Thread One")),
                history_cursor: None,
                has_more_history: false,
            },
        );
        assert_eq!(state.selected_thread_cursor(), Some(7));

        assert!(state.select_thread("t-2".to_owned()));
        assert_eq!(state.selected_thread_cursor(), None);

        // Switching back to t-1 restores its cached projection & cursor immediately.
        assert!(state.select_thread("t-1".to_owned()));
        assert_eq!(state.selected_thread_cursor(), Some(7));
        assert_eq!(state.active_thread_title(), "Thread One");
    }
}
