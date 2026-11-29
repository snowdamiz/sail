//! Shared deterministic client state and Orchestration v2 projection reducer.
//!
//! Mirrors `packages/client-runtime/src/state/shellReducer.ts`,
//! `packages/client-runtime/src/state/threadStream.ts`, and
//! `packages/client-runtime/src/state/orchestrationV2Projection.ts`.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;

use serde_json::Value;

use crate::connection::{
    CloudAccountState, ConnectionCatalogDocument, ConnectionRoute, RelayHostRegistration,
    SshTargetConfig, merge_learned_routes,
};
use crate::deeplink::DeepLinkAction;
use crate::i18n::Locale;
use crate::keybindings::{KeymapState, default_keybinding_descriptors};
use crate::notifications::{NotificationMode, NotificationState, ToastSeverity};
use crate::palette::{
    PaletteCandidate, PaletteCategory, PaletteItemAction, RankedPaletteItem,
    rank_palette_candidates,
};
use crate::persistence::{
    CredentialStore, PersistedClientState, is_shared_preference_key, load_credentials, load_state,
    save_credentials, save_state,
};
use crate::theme::ThemeMode;
use crate::transport::TransportCommand;
use crate::wire::{
    AuthSessionState, ChatAttachment, ConversationMessage, DomainEvent, ModelSelection,
    OrchestrationRun, ProjectSearchEntry, ProjectShell, RpcFailure, RuntimeRequest,
    ServerEnvironmentInfo, ShellSnapshot, ShellStreamItem, ThreadProjection, ThreadShell,
    ThreadStreamItem, ThreadWorkspace, TurnItem, VisibleTurnItem,
};
use crate::wire_p06::{
    BoatCostsSummary, BoatMachineEntry, BoatStreamEvent, ScheduledTaskEntry,
    ScheduledTaskStreamEvent, ServerConfigSnapshot, ServerConfigStreamItem, VcsRefEntry,
    VcsWorktreeEntry,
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

    pub fn settled_thread_count(&self) -> usize {
        self.threads
            .iter()
            .filter(|t| {
                t.deleted_at.is_none() && (t.settled_at.is_some() || t.archived_at.is_some())
            })
            .count()
    }

    pub fn active_threads(&self) -> Vec<&ThreadShell> {
        let mut threads: Vec<&ThreadShell> = self
            .threads
            .iter()
            .filter(|t| t.archived_at.is_none() && t.deleted_at.is_none() && t.settled_at.is_none())
            .collect();
        threads.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.created_at.cmp(&a.created_at))
                .then_with(|| b.id.cmp(&a.id))
        });
        threads
    }

    pub fn settled_threads(&self) -> Vec<&ThreadShell> {
        let mut threads: Vec<&ThreadShell> = self
            .threads
            .iter()
            .filter(|t| {
                t.deleted_at.is_none() && (t.settled_at.is_some() || t.archived_at.is_some())
            })
            .collect();
        threads.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        threads
    }

    pub fn project_by_id(&self, project_id: &str) -> Option<&ProjectShell> {
        self.projects.iter().find(|p| p.id == project_id)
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

    /// Hydrates a single turn item whose output/text was omitted in the initial projection.
    pub fn apply_loaded_turn_item(&mut self, item: TurnItem) {
        let Some(projection) = self.projection.as_mut() else {
            return;
        };
        upsert_by_id(&mut projection.turn_items, item.clone(), |t| t.id.as_str());
        if let Some(existing) = projection
            .visible_turn_items
            .iter_mut()
            .find(|r| r.source_item_id == item.id || r.item.id == item.id)
        {
            existing.item = item;
        } else {
            upsert_visible_turn_item(&mut projection.visible_turn_items, item);
        }
    }

    /// Prepends an older page of history loaded via `orchestration.getThreadProjection`.
    pub fn prepend_older_history(
        &mut self,
        older: ThreadProjection,
        next_cursor: Option<String>,
        has_more: bool,
    ) {
        let Some(projection) = self.projection.as_mut() else {
            self.projection = Some(older);
            self.history_cursor = if has_more { next_cursor } else { None };
            self.has_more_history = has_more;
            return;
        };

        let existing_msg_ids: HashSet<String> =
            projection.messages.iter().map(|m| m.id.clone()).collect();
        let mut new_msgs: Vec<ConversationMessage> = older
            .messages
            .into_iter()
            .filter(|m| !existing_msg_ids.contains(&m.id))
            .collect();
        new_msgs.append(&mut projection.messages);
        projection.messages = new_msgs;

        let existing_run_ids: HashSet<String> =
            projection.runs.iter().map(|r| r.id.clone()).collect();
        let mut new_runs: Vec<OrchestrationRun> = older
            .runs
            .into_iter()
            .filter(|r| !existing_run_ids.contains(&r.id))
            .collect();
        new_runs.append(&mut projection.runs);
        projection.runs = new_runs;

        let existing_req_ids: HashSet<String> = projection
            .runtime_requests
            .iter()
            .map(|r| r.id.clone())
            .collect();
        let mut new_reqs: Vec<RuntimeRequest> = older
            .runtime_requests
            .into_iter()
            .filter(|r| !existing_req_ids.contains(&r.id))
            .collect();
        new_reqs.append(&mut projection.runtime_requests);
        projection.runtime_requests = new_reqs;

        let existing_item_ids: HashSet<String> =
            projection.turn_items.iter().map(|i| i.id.clone()).collect();
        let mut new_items: Vec<TurnItem> = older
            .turn_items
            .into_iter()
            .filter(|i| !existing_item_ids.contains(&i.id))
            .collect();
        new_items.append(&mut projection.turn_items);
        projection.turn_items = new_items;

        let existing_vis_ids: HashSet<String> = projection
            .visible_turn_items
            .iter()
            .map(|v| v.source_item_id.clone())
            .collect();
        let mut new_vis: Vec<VisibleTurnItem> = older
            .visible_turn_items
            .into_iter()
            .filter(|v| !existing_vis_ids.contains(&v.source_item_id))
            .collect();
        new_vis.append(&mut projection.visible_turn_items);
        for (idx, row) in new_vis.iter_mut().enumerate() {
            row.position = idx;
        }
        projection.visible_turn_items = new_vis;

        self.has_more_history = has_more;
        self.history_cursor = if has_more { next_cursor } else { None };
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

    pub fn queued_runs(&self) -> Vec<&OrchestrationRun> {
        let Some(projection) = &self.projection else {
            return Vec::new();
        };
        let mut queued: Vec<&OrchestrationRun> = projection
            .runs
            .iter()
            .filter(|run| run.is_queued())
            .collect();
        queued.sort_by_key(|r| (r.queue_position.unwrap_or(r.ordinal), r.ordinal));
        queued
    }

    pub fn is_queue_held(&self) -> bool {
        self.queued_runs()
            .iter()
            .any(|run| run.queue_held == Some(true))
    }

    pub fn message_for_run(&self, run: &OrchestrationRun) -> Option<&ConversationMessage> {
        let mid = run.user_message_id.as_deref()?;
        self.projection
            .as_ref()?
            .messages
            .iter()
            .find(|m| m.id == mid)
    }

    pub fn latest_run(&self) -> Option<&OrchestrationRun> {
        self.projection.as_ref()?.runs.last()
    }

    pub fn latest_run_status(&self) -> Option<&str> {
        self.latest_run().map(|run| run.status.as_str())
    }

    pub fn resumable_run(&self) -> Option<&OrchestrationRun> {
        if self.active_run().is_some() {
            return None;
        }
        let latest = self.latest_run()?;
        if matches!(
            latest.status.as_str(),
            "interrupted" | "stopped" | "failed" | "cancelled" | "aborted"
        ) {
            Some(latest)
        } else {
            None
        }
    }

    pub fn is_stop_unresponsive(&self) -> bool {
        let Some(active) = self.active_run() else {
            return false;
        };
        let Some(projection) = &self.projection else {
            return false;
        };
        projection.visible_turn_items.iter().any(|row| {
            row.item.item_type == "run_interrupt_request"
                && row.item.unresponsive_at.is_some()
                && row.item.status != "completed"
                && row
                    .item
                    .run_id
                    .as_deref()
                    .is_none_or(|rid| rid == active.id)
        })
    }

    pub fn pending_approvals(&self) -> Vec<&TurnItem> {
        let Some(projection) = &self.projection else {
            return Vec::new();
        };
        projection
            .visible_turn_items
            .iter()
            .map(|r| &r.item)
            .filter(|item| item.item_type == "approval_request")
            .filter(|item| is_runtime_request_pending(projection, item))
            .collect()
    }

    pub fn pending_user_inputs(&self) -> Vec<&TurnItem> {
        let Some(projection) = &self.projection else {
            return Vec::new();
        };
        projection
            .visible_turn_items
            .iter()
            .map(|r| &r.item)
            .filter(|item| item.item_type == "user_input_request")
            .filter(|item| is_runtime_request_pending(projection, item))
            .collect()
    }

    pub fn pending_secret_requests(&self) -> Vec<&TurnItem> {
        let Some(projection) = &self.projection else {
            return Vec::new();
        };
        projection
            .visible_turn_items
            .iter()
            .map(|r| &r.item)
            .filter(|item| item.item_type == "secret_request")
            .filter(|item| {
                matches!(item.secret_status.as_deref(), None | Some("pending"))
                    && !matches!(item.status.as_str(), "completed" | "cancelled" | "failed")
            })
            .collect()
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

    /// Canonical ordered rich timeline items combining `visible_turn_items` with
    /// live streaming message text and any fallback `messages` not yet in `visible_turn_items`.
    pub fn visible_timeline_items(&self) -> Vec<TurnItem> {
        let Some(projection) = &self.projection else {
            return Vec::new();
        };
        let msg_by_id: HashMap<&str, &ConversationMessage> = projection
            .messages
            .iter()
            .map(|m| (m.id.as_str(), m))
            .collect();

        let mut out = Vec::with_capacity(
            projection
                .visible_turn_items
                .len()
                .max(projection.messages.len()),
        );
        let mut represented_msg_ids: HashSet<String> = HashSet::new();

        for row in &projection.visible_turn_items {
            let mut item = row.item.clone();
            if matches!(
                item.item_type.as_str(),
                "user_message" | "assistant_message"
            ) {
                let mid = item.message_id.clone().unwrap_or_else(|| item.id.clone());
                represented_msg_ids.insert(mid.clone());
                if let Some(msg) = msg_by_id.get(mid.as_str()) {
                    if item.text.as_deref().unwrap_or("").is_empty()
                        || item.text_omitted
                        || msg.text.len() > item.text.as_deref().unwrap_or("").len()
                    {
                        item.text = Some(msg.text.clone());
                        item.text_omitted = false;
                    }
                    item.streaming = Some(msg.streaming);
                    if item.attachments.is_empty() && !msg.attachments.is_empty() {
                        item.attachments = msg.attachments.clone();
                    }
                }
            }
            out.push(item);
        }

        // Synthesize items for messages not represented in `visible_turn_items`.
        let queued_msg_ids: HashSet<&str> = projection
            .runs
            .iter()
            .filter(|r| r.is_queued())
            .filter_map(|r| r.user_message_id.as_deref())
            .collect();

        for (idx, msg) in projection.messages.iter().enumerate() {
            if represented_msg_ids.contains(&msg.id) || queued_msg_ids.contains(msg.id.as_str()) {
                continue;
            }
            let item_type = match msg.role.as_str() {
                "user" => "user_message",
                "assistant" => "assistant_message",
                _ => "system_notice",
            };
            out.push(TurnItem {
                id: format!("msg-{}", msg.id),
                thread_id: projection.thread.id.clone(),
                run_id: msg.run_id.clone(),
                ordinal: (out.len() + idx) as u64,
                status: if msg.streaming {
                    "in_progress".to_owned()
                } else {
                    "completed".to_owned()
                },
                item_type: item_type.to_owned(),
                message_id: Some(msg.id.clone()),
                text: Some(msg.text.clone()),
                streaming: Some(msg.streaming),
                attachments: msg.attachments.clone(),
                ..Default::default()
            });
        }

        out
    }
}

fn is_runtime_request_pending(projection: &ThreadProjection, item: &TurnItem) -> bool {
    if let Some(req_id) = item.request_id.as_deref()
        && let Some(req) = projection.runtime_requests.iter().find(|r| r.id == req_id)
    {
        return req.is_pending();
    }
    matches!(item.status.as_str(), "pending" | "in_progress" | "")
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
        "runtime-request.updated" => {
            if let Ok(req) = serde_json::from_value::<RuntimeRequest>(event.payload.clone()) {
                upsert_by_id(&mut projection.runtime_requests, req, |r| r.id.as_str());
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
                if let Some(mid) = &item.message_id
                    && let Some(msg) = projection.messages.iter().rev().find(|m| &m.id == mid)
                {
                    if item.text.is_none() || item.text_omitted || item.text.as_deref() == Some("")
                    {
                        item.text = Some(msg.text.clone());
                        item.text_omitted = false;
                    }
                    if item.attachments.is_empty() && !msg.attachments.is_empty() {
                        item.attachments = msg.attachments.clone();
                    }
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentUploadStatus {
    Uploading,
    Ready(ChatAttachment),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAttachment {
    pub local_id: String,
    pub name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub status: AttachmentUploadStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivePopover {
    #[default]
    None,
    ModelPicker,
    PermissionPicker,
    LocalePicker,
    ShortcutsHelp,
    SettingsMenu,
    ThreadDetailsMenu,
}

/// Primary workspace route displayed in the right pane (`SidebarInset`) beside the app sidebar.
/// Matches Electron Sail's `_chat` layout where Boats renders in-pane while keeping the sidebar open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspaceView {
    #[default]
    Chat,
    Boats,
}

impl WorkspaceView {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Boats => "boats",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
    Chat,
    Diffs,
    Keybindings,
    Voice,
    SnapShots,
    Providers,
    Threads,
    Browser,
    Devices,
    Automations,
    Projects,
    SourceControl,
    Worktrees,
    Environments,
    Access,
    Maintenance,
    Labs,
    About,
    Archive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsNavGroup {
    pub heading: Option<&'static str>,
    pub sections: &'static [SettingsSection],
}

impl SettingsSection {
    pub const ALL: &'static [SettingsSection] = &[
        SettingsSection::General,
        SettingsSection::Appearance,
        SettingsSection::Chat,
        SettingsSection::Diffs,
        SettingsSection::Keybindings,
        SettingsSection::Voice,
        SettingsSection::SnapShots,
        SettingsSection::Providers,
        SettingsSection::Threads,
        SettingsSection::Browser,
        SettingsSection::Devices,
        SettingsSection::Automations,
        SettingsSection::Projects,
        SettingsSection::SourceControl,
        SettingsSection::Worktrees,
        SettingsSection::Environments,
        SettingsSection::Access,
        SettingsSection::Maintenance,
        SettingsSection::Labs,
        SettingsSection::About,
        SettingsSection::Archive,
    ];

    /// Exact Electron Sail `ALL_SETTINGS_NAV_GROUPS` order and group headings.
    pub const NAV_GROUPS: &'static [SettingsNavGroup] = &[
        SettingsNavGroup {
            heading: None,
            sections: &[
                SettingsSection::General,
                SettingsSection::Appearance,
                SettingsSection::Chat,
                SettingsSection::Diffs,
                SettingsSection::Keybindings,
                SettingsSection::Voice,
                SettingsSection::SnapShots,
            ],
        },
        SettingsNavGroup {
            heading: Some("Agents"),
            sections: &[
                SettingsSection::Providers,
                SettingsSection::Threads,
                SettingsSection::Browser,
                SettingsSection::Devices,
                SettingsSection::Automations,
            ],
        },
        SettingsNavGroup {
            heading: Some("Code"),
            sections: &[
                SettingsSection::Projects,
                SettingsSection::SourceControl,
                SettingsSection::Worktrees,
            ],
        },
        SettingsNavGroup {
            heading: Some("Connections"),
            sections: &[SettingsSection::Environments, SettingsSection::Access],
        },
        SettingsNavGroup {
            heading: None,
            sections: &[
                SettingsSection::Maintenance,
                SettingsSection::Labs,
                SettingsSection::About,
                SettingsSection::Archive,
            ],
        },
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Chat => "chat",
            Self::Diffs => "diffs",
            Self::Keybindings => "keybindings",
            Self::Voice => "voice",
            Self::SnapShots => "snap-shot",
            Self::Providers => "providers",
            Self::Threads => "threads",
            Self::Browser => "browser",
            Self::Devices => "devices",
            Self::Automations => "automations",
            Self::Projects => "projects",
            Self::SourceControl => "source-control",
            Self::Worktrees => "worktrees",
            Self::Environments => "environments",
            Self::Access => "access",
            Self::Maintenance => "maintenance",
            Self::Labs => "labs",
            Self::About => "about",
            Self::Archive => "archived",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "appearance" | "theme" => Self::Appearance,
            "chat" | "composer" => Self::Chat,
            "diffs" | "pull-requests" => Self::Diffs,
            "keybindings" | "shortcuts" => Self::Keybindings,
            "voice" => Self::Voice,
            "snap-shot" | "snapshots" | "snapshot" => Self::SnapShots,
            "providers" | "integrations" => Self::Providers,
            "threads" => Self::Threads,
            "browser" => Self::Browser,
            "devices" => Self::Devices,
            "automations" | "scheduled" | "scheduled-tasks" => Self::Automations,
            "projects" => Self::Projects,
            "source-control" | "git" | "vcs" => Self::SourceControl,
            "worktrees" => Self::Worktrees,
            "environments" | "connections" | "hosts" => Self::Environments,
            "access" | "sharing" => Self::Access,
            "maintenance" | "diagnostics" => Self::Maintenance,
            "labs" => Self::Labs,
            "about" => Self::About,
            "archived" | "archive" => Self::Archive,
            _ => Self::General,
        }
    }

    pub fn label(self, locale: Locale) -> &'static str {
        let p = locale.p06();
        match self {
            Self::General => p.general,
            Self::Appearance => p.appearance,
            Self::Chat => p.chat,
            Self::Diffs => "Diffs & pull requests",
            Self::Keybindings => p.keybindings,
            Self::Voice => "Voice",
            Self::SnapShots => "SnapShots",
            Self::Providers => p.providers,
            Self::Threads => "Threads",
            Self::Browser => "Browser",
            Self::Devices => "Devices",
            Self::Automations => p.scheduled_tasks,
            Self::Projects => p.projects,
            Self::SourceControl => "Source control & issues",
            Self::Worktrees => p.worktrees,
            Self::Environments => p.environments,
            Self::Access => "Sharing & access",
            Self::Maintenance => "Maintenance",
            Self::Labs => "Labs",
            Self::About => "About",
            Self::Archive => "Archive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionsViewMode {
    #[default]
    Map,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveModal {
    #[default]
    None,
    CommandPalette,
    Settings(SettingsSection),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserInputDraft {
    pub step_index: usize,
    pub selected_options: HashMap<String, Vec<String>>,
    pub custom_answers: HashMap<String, String>,
}

/// Ephemeral in-memory secret input state.
/// NEVER serialized, NEVER persisted, NEVER logged.
#[derive(Clone, Default)]
pub struct SecretDraft {
    pub single_value: String,
    pub field_values: HashMap<String, String>,
    pub revealed: bool,
    pub submitting: bool,
    pub error: Option<String>,
}

impl std::fmt::Debug for SecretDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretDraft")
            .field("has_single_value", &!self.single_value.is_empty())
            .field("field_count", &self.field_values.len())
            .field("revealed", &self.revealed)
            .field("submitting", &self.submitting)
            .field("error", &self.error)
            .finish()
    }
}

impl SecretDraft {
    pub fn clear_and_zero(&mut self) {
        crate::wire::zeroize_string(&mut self.single_value);
        for val in self.field_values.values_mut() {
            crate::wire::zeroize_string(val);
        }
        self.field_values.clear();
        self.revealed = false;
        self.submitting = false;
        self.error = None;
    }
}

impl Drop for SecretDraft {
    fn drop(&mut self) {
        self.clear_and_zero();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranscriptSelection {
    pub anchor_index: usize,
    pub focus_index: usize,
}

impl TranscriptSelection {
    pub fn range(&self) -> RangeInclusive<usize> {
        self.anchor_index.min(self.focus_index)..=self.anchor_index.max(self.focus_index)
    }

    pub fn selected_plain_text(&self, items: &[TurnItem]) -> String {
        let range = self.range();
        let mut parts = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            if !range.contains(&idx) {
                continue;
            }
            if let Some(text) = turn_item_copyable_text(item)
                && !text.trim().is_empty()
            {
                parts.push(text);
            }
        }
        parts.join("\n\n")
    }
}

/// Extracts plain copyable text for a timeline item (never including secrets).
pub fn turn_item_copyable_text(item: &TurnItem) -> Option<String> {
    match item.item_type.as_str() {
        "user_message" | "assistant_message" | "reasoning" => item.text.clone(),
        "proposed_plan" => item.markdown.clone().or_else(|| item.text.clone()),
        "command_execution" => {
            let mut out = String::new();
            if let Some(cmd) = item.command_input_text() {
                out.push_str("$ ");
                out.push_str(&cmd);
            }
            if let Some(output) = item.command_output_text() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&output);
            }
            (!out.is_empty()).then_some(out)
        }
        "file_change" => item.diff_str.clone().or_else(|| item.file_name.clone()),
        "system_notice" | "error" => item
            .message
            .clone()
            .or_else(|| item.failure_message())
            .or_else(|| item.text.clone()),
        "secret_request" => item.label.clone().or_else(|| item.title.clone()),
        _ => item
            .text
            .clone()
            .or_else(|| item.summary.clone())
            .or_else(|| item.title.clone()),
    }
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
    pub status_toast: Option<String>,
    pub fallback_notice: Option<String>,
    // P05 preferences & persistence
    pub theme: ThemeMode,
    pub locale: Locale,
    pub state_dir: Option<String>,
    pub persisted: PersistedClientState,
    // P05 composer & attachments
    pub pending_attachments: Vec<PendingAttachment>,
    pub editing_queued_run_id: Option<String>,
    pub mention_query: Option<(usize, String)>,
    pub mention_query_id: u64,
    pub mention_results: Vec<ProjectSearchEntry>,
    pub mention_selected_index: usize,
    // P05 transcript & cards
    pub sidebar_collapsed: bool,
    pub expanded_work_groups: HashSet<String>,
    pub expanded_items: HashSet<String>,
    pub loading_turn_items: HashSet<String>,
    pub loading_older_history: bool,
    pub wrapped_code_blocks: HashSet<String>,
    pub copied_code_block: Option<String>,
    pub transcript_selection: Option<TranscriptSelection>,
    pub user_input_drafts: HashMap<String, UserInputDraft>,
    pub secret_drafts: HashMap<String, SecretDraft>,
    pub active_popover: ActivePopover,
    pub pending_fork_target_id: Option<String>,
    pub scroll_anchored_to_bottom: bool,
    // P06 modals, navigation, palette, keymap, synced prefs, environments, worktrees, boats, automations, notifications
    pub workspace_view: WorkspaceView,
    pub active_modal: ActiveModal,
    pub settings_search_query: String,
    pub connections_view_mode: ConnectionsViewMode,
    pub selected_env_node: Option<String>,
    pub worktree_advanced_open: bool,
    pub nav_back_stack: Vec<String>,
    pub nav_forward_stack: Vec<String>,
    pub show_settled_threads: bool,
    pub selected_project_id: Option<String>,
    pub palette_query: String,
    pub palette_selected_index: usize,
    pub palette_results: Vec<RankedPaletteItem>,
    pub keymap: KeymapState,
    pub rebinding_command: Option<String>,
    pub rebind_conflict: Option<String>,
    pub catalog: ConnectionCatalogDocument,
    pub credentials: CredentialStore,
    pub active_server_url: String,
    pub route_verification_error: Option<String>,
    pub vcs_refs_by_cwd: HashMap<String, Vec<VcsRefEntry>>,
    pub vcs_worktrees_by_cwd: HashMap<String, Vec<VcsWorktreeEntry>>,
    pub worktree_busy_cwd: Option<String>,
    pub worktree_status: Option<String>,
    pub boats_phase: String,
    pub boats_machines: Vec<BoatMachineEntry>,
    pub boats_costs: Option<BoatCostsSummary>,
    pub boats_error: Option<String>,
    pub boats_waking_machine_id: Option<String>,
    pub forwarded_boat_machine_id: Option<String>,
    pub scheduled_tasks: Vec<ScheduledTaskEntry>,
    pub scheduled_tasks_loaded: bool,
    pub notifications: NotificationState,
    pub window_focused: bool,
    pub pending_deep_link: Option<DeepLinkAction>,
    pub server_config_revision: u64,
}

impl ChatState {
    pub fn new(server_label: impl Into<String>, initial_thread_id: Option<String>) -> Self {
        Self::with_options(
            server_label,
            initial_thread_id,
            None,
            ThemeMode::default(),
            None,
            None,
        )
    }

    pub fn with_options(
        server_label: impl Into<String>,
        initial_thread_id: Option<String>,
        theme_override: Option<ThemeMode>,
        system_theme: ThemeMode,
        locale_override: Option<Locale>,
        state_dir: Option<String>,
    ) -> Self {
        let persisted = load_state(state_dir.as_deref());
        let credentials = load_credentials(state_dir.as_deref());
        let theme = theme_override.or(persisted.theme).unwrap_or(system_theme);
        let synced_locale = persisted
            .sync_client_preferences
            .then(|| {
                persisted
                    .synced_preferences
                    .get_str("language")
                    .and_then(Locale::parse)
            })
            .flatten();
        let locale = locale_override
            .or(synced_locale)
            .unwrap_or(persisted.locale);
        let mut keymap = KeymapState::default();
        keymap.apply_server_rules(&persisted.keybindings);
        let catalog = persisted.catalog.clone();
        let notifications = NotificationState::default();
        let sidebar_collapsed = persisted.sidebar_collapsed;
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
            status_toast: None,
            fallback_notice: None,
            theme,
            locale,
            state_dir,
            persisted,
            pending_attachments: Vec::new(),
            editing_queued_run_id: None,
            mention_query: None,
            mention_query_id: 0,
            mention_results: Vec::new(),
            mention_selected_index: 0,
            sidebar_collapsed,
            expanded_work_groups: HashSet::new(),
            expanded_items: HashSet::new(),
            loading_turn_items: HashSet::new(),
            loading_older_history: false,
            wrapped_code_blocks: HashSet::new(),
            copied_code_block: None,
            transcript_selection: None,
            user_input_drafts: HashMap::new(),
            secret_drafts: HashMap::new(),
            active_popover: ActivePopover::None,
            pending_fork_target_id: None,
            scroll_anchored_to_bottom: true,
            workspace_view: WorkspaceView::Chat,
            active_modal: ActiveModal::None,
            settings_search_query: String::new(),
            connections_view_mode: ConnectionsViewMode::Map,
            selected_env_node: None,
            worktree_advanced_open: false,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            show_settled_threads: false,
            selected_project_id: None,
            palette_query: String::new(),
            palette_selected_index: 0,
            palette_results: Vec::new(),
            keymap,
            rebinding_command: None,
            rebind_conflict: None,
            catalog,
            credentials,
            active_server_url: String::new(),
            route_verification_error: None,
            vcs_refs_by_cwd: HashMap::new(),
            vcs_worktrees_by_cwd: HashMap::new(),
            worktree_busy_cwd: None,
            worktree_status: None,
            boats_phase: "disabled".to_owned(),
            boats_machines: Vec::new(),
            boats_costs: None,
            boats_error: None,
            boats_waking_machine_id: None,
            forwarded_boat_machine_id: None,
            scheduled_tasks: Vec::new(),
            scheduled_tasks_loaded: false,
            notifications,
            window_focused: true,
            pending_deep_link: None,
            server_config_revision: 0,
        }
    }

    pub fn persist_preferences(&mut self) {
        self.persisted.locale = self.locale;
        self.persisted.sidebar_collapsed = self.sidebar_collapsed;
        self.persisted.keybindings = self.keymap.overrides.values().cloned().collect();
        self.persisted.catalog = self.catalog.clone();
        save_state(&self.persisted, self.state_dir.as_deref());
    }

    pub fn persist_credentials(&self) {
        save_credentials(&self.credentials, self.state_dir.as_deref());
    }

    pub fn set_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
        self.persisted.theme = Some(theme);
        self.persist_preferences();
    }

    pub fn apply_system_theme(&mut self, system_theme: ThemeMode) -> bool {
        if self.persisted.theme.is_some() || self.theme == system_theme {
            return false;
        }
        self.theme = system_theme;
        true
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        self.persist_preferences();
    }

    pub fn save_draft(&mut self, thread_id: &str, text: String, caret_utf16: usize) {
        self.persisted.set_draft(thread_id, text, caret_utf16);
        save_state(&self.persisted, self.state_dir.as_deref());
    }

    pub fn clear_draft(&mut self, thread_id: &str) {
        self.persisted.clear_draft(thread_id);
        save_state(&self.persisted, self.state_dir.as_deref());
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
            && !self.has_uploading_attachments()
    }

    pub fn has_uploading_attachments(&self) -> bool {
        self.pending_attachments
            .iter()
            .any(|a| matches!(a.status, AttachmentUploadStatus::Uploading))
    }

    pub fn ready_attachments(&self) -> Vec<ChatAttachment> {
        self.pending_attachments
            .iter()
            .filter_map(|a| match &a.status {
                AttachmentUploadStatus::Ready(att) => Some(att.clone()),
                _ => None,
            })
            .collect()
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

    pub fn active_thread_shell(&self) -> Option<&ThreadShell> {
        if let Some(proj) = self.thread.as_ref().and_then(|t| t.projection.as_ref()) {
            return Some(&proj.thread);
        }
        let id = self.selected_thread_id.as_deref()?;
        self.shell.threads.iter().find(|t| t.id == id)
    }

    pub fn active_project_cwd(&self) -> Option<String> {
        let project_id = self.active_thread_shell()?.project_id.as_str();
        self.shell
            .project_by_id(project_id)
            .map(|p| p.workspace_root.clone())
            .filter(|s| !s.is_empty())
    }

    pub fn active_thread_cwd(&self) -> Option<&str> {
        let thread = self.active_thread_shell()?;
        if self.selected_thread_id.as_deref() != Some(thread.id.as_str()) {
            return None;
        }
        match &thread.workspace {
            ThreadWorkspace::Unknown => None,
            ThreadWorkspace::Project => self
                .shell
                .project_by_id(&thread.project_id)
                .map(|project| project.workspace_root.as_str())
                .filter(|root| !root.trim().is_empty()),
            ThreadWorkspace::Worktree(path) => Some(path.as_str()),
        }
    }

    pub fn active_model_display_name(&self) -> String {
        let Some(sel) = self.active_model_selection() else {
            return "Model".to_owned();
        };
        for prov in &self.environment.providers {
            if prov.instance_id == sel.instance_id
                && let Some(m) = prov.models.iter().find(|m| m.slug == sel.model)
                && !m.name.trim().is_empty()
            {
                return m.name.clone();
            }
        }
        sel.model
    }

    pub fn provider_display_name(&self, selection: Option<&ModelSelection>) -> String {
        if let Some(sel) = selection
            && let Some(prov) = self
                .environment
                .providers
                .iter()
                .find(|p| p.instance_id == sel.instance_id)
            && !prov.display_name.trim().is_empty()
        {
            return prov.display_name.clone();
        }
        self.environment
            .providers
            .first()
            .map(|p| p.display_name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Provider".to_owned())
    }

    pub fn active_provider_display_name(&self) -> String {
        let sel = self.active_model_selection();
        self.provider_display_name(sel.as_ref())
    }

    pub fn active_model_selection(&self) -> Option<ModelSelection> {
        if let Some(ms) = self
            .active_thread_shell()
            .and_then(|t| t.model_selection.clone())
        {
            return Some(ms);
        }
        if let Some(ms) = self.persisted.selected_model.clone() {
            return Some(ms);
        }
        self.environment
            .providers
            .iter()
            .find(|p| p.enabled && !p.models.is_empty())
            .map(|p| ModelSelection {
                instance_id: p.instance_id.clone(),
                model: p.models[0].slug.clone(),
                options: None,
            })
    }

    pub fn active_runtime_mode(&self) -> String {
        self.active_thread_shell()
            .and_then(|t| t.runtime_mode.clone())
            .or_else(|| self.persisted.runtime_mode.clone())
            .unwrap_or_else(|| "full-access".to_owned())
    }

    pub fn active_interaction_mode(&self) -> String {
        self.active_thread_shell()
            .and_then(|t| t.interaction_mode.clone())
            .or_else(|| self.persisted.interaction_mode.clone())
            .unwrap_or_else(|| "default".to_owned())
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

    pub fn clear_all_secret_drafts(&mut self) {
        for draft in self.secret_drafts.values_mut() {
            draft.clear_and_zero();
        }
        self.secret_drafts.clear();
    }

    pub fn select_thread(&mut self, thread_id: String) -> bool {
        self.select_thread_with_history(thread_id, true)
    }

    pub fn select_thread_with_history(&mut self, thread_id: String, record_history: bool) -> bool {
        if self.selected_thread_id.as_deref() == Some(thread_id.as_str()) {
            self.notifications.mark_thread_read(&thread_id);
            return false;
        }
        if record_history && let Some(prev_id) = self.selected_thread_id.clone() {
            if self.nav_back_stack.last().map(String::as_str) != Some(prev_id.as_str()) {
                self.nav_back_stack.push(prev_id);
                if self.nav_back_stack.len() > 50 {
                    self.nav_back_stack.remove(0);
                }
            }
            self.nav_forward_stack.clear();
        }
        if let Some(prev) = self.thread.take()
            && prev.projection.is_some()
        {
            self.thread_cache.insert(prev.thread_id.clone(), prev);
        }
        self.workspace_view = WorkspaceView::Chat;
        self.notifications.mark_thread_read(&thread_id);
        self.selected_thread_id = Some(thread_id.clone());
        let next = self
            .thread_cache
            .remove(&thread_id)
            .unwrap_or_else(|| ThreadState::new(thread_id));
        self.thread = Some(next);
        self.stop_in_flight = false;
        self.error_banner = None;
        self.pending_attachments.clear();
        self.editing_queued_run_id = None;
        self.mention_query = None;
        self.mention_results.clear();
        self.mention_selected_index = 0;
        self.transcript_selection = None;
        self.active_popover = ActivePopover::None;
        self.loading_older_history = false;
        self.loading_turn_items.clear();
        self.scroll_anchored_to_bottom = true;
        self.clear_all_secret_drafts();
        true
    }

    pub fn apply_session(&mut self, session: AuthSessionState) {
        let was_authenticated = self.session.authenticated;
        self.session = session;
        if !self.session.authenticated {
            self.clear_all_secret_drafts();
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
        if let Some(active_id) = self.catalog.active_environment_id.clone()
            && let Some(entry) = self.catalog.get_mut(&active_id)
            && entry.revoked
        {
            entry.revoked = false;
            entry.revoked_reason = None;
            self.persist_preferences();
        }
    }

    pub fn mark_disconnected(&mut self, attempt: u32, reason: String, offline: bool) {
        self.loading_turn_items.clear();
        self.shell.mark_disconnected();
        if let Some(thread) = &mut self.thread {
            thread.mark_disconnected();
        }
        for cached in self.thread_cache.values_mut() {
            cached.mark_disconnected();
        }
        self.stop_in_flight = false;
        self.loading_older_history = false;
        self.connection = ConnectionPhase::Reconnecting {
            attempt,
            reason,
            offline,
        };
    }

    pub fn mark_revoked(&mut self, reason: String) {
        self.loading_turn_items.clear();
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
        self.loading_older_history = false;
        self.clear_all_secret_drafts();
        self.connection = ConnectionPhase::Revoked { reason };
    }

    pub fn mark_incompatible_protocol(&mut self, message: String, required_version: u32) {
        self.connection = ConnectionPhase::IncompatibleProtocol {
            message,
            required_version,
        };
    }

    pub fn apply_shell_item(&mut self, item: ShellStreamItem) -> Option<String> {
        self.shell.apply_item(item);
        if let Some(fork_target) = self.pending_fork_target_id.clone()
            && self.shell.threads.iter().any(|t| t.id == fork_target)
        {
            self.pending_fork_target_id = None;
            return Some(fork_target);
        }
        if self.selected_thread_id.is_none()
            && let Some(first) = self.shell.active_threads().first()
        {
            let first_id = first.id.clone();
            self.selected_thread_id = Some(first_id.clone());
            self.thread = Some(ThreadState::new(first_id.clone()));
            return Some(first_id);
        }
        None
    }

    pub fn apply_thread_item(&mut self, thread_id: &str, item: ThreadStreamItem) {
        if self.selected_thread_id.as_deref() != Some(thread_id) {
            return;
        }
        let thread = self
            .thread
            .get_or_insert_with(|| ThreadState::new(thread_id.to_owned()));
        thread.apply_item(item);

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

    pub fn apply_loaded_turn_item(&mut self, thread_id: &str, item: TurnItem) {
        if self.selected_thread_id.as_deref() == Some(thread_id)
            && let Some(thread) = self.thread.as_mut()
        {
            self.loading_turn_items.remove(&item.id);
            thread.apply_loaded_turn_item(item);
        }
    }

    pub fn apply_older_history(
        &mut self,
        thread_id: &str,
        projection: ThreadProjection,
        history_cursor: Option<String>,
        has_more_history: bool,
    ) {
        self.loading_older_history = false;
        if self.selected_thread_id.as_deref() == Some(thread_id)
            && let Some(thread) = self.thread.as_mut()
        {
            thread.prepend_older_history(projection, history_cursor, has_more_history);
        }
    }

    pub fn apply_project_search_results(
        &mut self,
        query_id: u64,
        entries: Vec<ProjectSearchEntry>,
    ) {
        if query_id != self.mention_query_id || self.mention_query.is_none() {
            return;
        }
        self.mention_results = entries;
        if self.mention_selected_index >= self.mention_results.len() {
            self.mention_selected_index = 0;
        }
    }

    pub fn apply_attachment_uploaded(&mut self, local_id: &str, attachment: ChatAttachment) {
        if let Some(entry) = self
            .pending_attachments
            .iter_mut()
            .find(|a| a.local_id == local_id)
        {
            entry.status = AttachmentUploadStatus::Ready(attachment);
        }
    }

    pub fn apply_attachment_failed(&mut self, local_id: &str, message: String) {
        if let Some(entry) = self
            .pending_attachments
            .iter_mut()
            .find(|a| a.local_id == local_id)
        {
            entry.status = AttachmentUploadStatus::Failed(message);
        }
    }

    pub fn apply_secret_answered(&mut self, thread_id: &str, turn_item_id: &str, saved: bool) {
        if let Some(mut draft) = self.secret_drafts.remove(turn_item_id) {
            draft.clear_and_zero();
        }
        if self.selected_thread_id.as_deref() == Some(thread_id)
            && let Some(thread) = self.thread.as_mut()
            && let Some(proj) = thread.projection.as_mut()
        {
            let next_status = if saved { "saved" } else { "declined" };
            for row in &mut proj.visible_turn_items {
                if row.item.id == turn_item_id {
                    row.item.secret_status = Some(next_status.to_owned());
                    row.item.status = "completed".to_owned();
                }
            }
        }
        let s = self.locale.strings();
        self.status_toast = Some(if saved {
            s.secret_saved_badge.to_owned()
        } else {
            s.secret_declined_badge.to_owned()
        });
    }

    pub fn apply_secret_failed(&mut self, turn_item_id: &str, message: String) {
        if let Some(draft) = self.secret_drafts.get_mut(turn_item_id) {
            draft.submitting = false;
            draft.error = Some(message);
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
        if command_id == "history-load" {
            self.loading_older_history = false;
        }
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

    // ── P06 Navigation History ──────────────────────────────────────────────────────────────

    pub fn can_go_back(&self) -> bool {
        !self.nav_back_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.nav_forward_stack.is_empty()
    }

    pub fn navigate_back(&mut self) -> Option<String> {
        let target = self.nav_back_stack.pop()?;
        if let Some(curr) = self.selected_thread_id.clone() {
            self.nav_forward_stack.push(curr);
        }
        self.select_thread_with_history(target.clone(), false);
        Some(target)
    }

    pub fn navigate_forward(&mut self) -> Option<String> {
        let target = self.nav_forward_stack.pop()?;
        if let Some(curr) = self.selected_thread_id.clone() {
            self.nav_back_stack.push(curr);
        }
        self.select_thread_with_history(target.clone(), false);
        Some(target)
    }

    // ── P06 Modals & Command Palette ────────────────────────────────────────────────────────

    pub fn open_modal(&mut self, modal: ActiveModal) {
        self.active_popover = ActivePopover::None;
        self.rebinding_command = None;
        self.rebind_conflict = None;
        self.active_modal = modal;
        if modal == ActiveModal::CommandPalette {
            self.palette_query.clear();
            self.palette_selected_index = 0;
            self.refresh_palette_results();
        } else if matches!(
            modal,
            ActiveModal::Settings(SettingsSection::Projects | SettingsSection::Worktrees)
        ) && self.selected_project_id.is_none()
        {
            self.selected_project_id = self.shell.projects.first().map(|p| p.id.clone());
        }
    }

    pub fn close_modal(&mut self) {
        self.active_modal = ActiveModal::None;
        self.rebinding_command = None;
        self.rebind_conflict = None;
    }

    pub fn set_palette_query(&mut self, query: String) {
        self.palette_query = query;
        self.palette_selected_index = 0;
        self.refresh_palette_results();
    }

    pub fn move_palette_selection(&mut self, delta: isize) {
        let len = self.palette_results.len();
        if len == 0 {
            self.palette_selected_index = 0;
            return;
        }
        let next = (self.palette_selected_index as isize + delta).rem_euclid(len as isize);
        self.palette_selected_index = next as usize;
    }

    pub fn refresh_palette_results(&mut self) {
        let mut candidates: Vec<PaletteCandidate> = Vec::new();
        let locale = self.locale;
        let is_mac = cfg!(target_os = "macos");

        for project in &self.shell.projects {
            candidates.push(PaletteCandidate {
                id: format!("project:{}", project.id),
                category: PaletteCategory::Project,
                title: project.title.clone(),
                subtitle: Some(project.workspace_root.clone()),
                keywords: vec![project.workspace_root.clone()],
                shortcut: None,
                activity_at_ms: None,
                action: PaletteItemAction::OpenProject {
                    project_id: project.id.clone(),
                },
            });
        }

        for thread in &self.shell.threads {
            if thread.deleted_at.is_some() {
                continue;
            }
            let project_title = self
                .shell
                .project_by_id(&thread.project_id)
                .map(|p| p.title.clone());
            let mut keywords = Vec::new();
            if let Some(branch) = &thread.branch {
                keywords.push(branch.clone());
            }
            if let Some(proj) = &project_title {
                keywords.push(proj.clone());
            }
            candidates.push(PaletteCandidate {
                id: format!("thread:{}", thread.id),
                category: PaletteCategory::Thread,
                title: if thread.title.trim().is_empty() {
                    thread.id.clone()
                } else {
                    thread.title.clone()
                },
                subtitle: project_title,
                keywords,
                shortcut: None,
                activity_at_ms: None,
                action: PaletteItemAction::OpenThread {
                    thread_id: thread.id.clone(),
                },
            });
        }

        for (cwd, worktrees) in &self.vcs_worktrees_by_cwd {
            let project_id = self
                .shell
                .projects
                .iter()
                .find(|p| &p.workspace_root == cwd)
                .map(|p| p.id.clone())
                .unwrap_or_else(|| cwd.clone());
            for wt in worktrees {
                let branch = wt.branch.clone().unwrap_or_else(|| "detached".to_owned());
                candidates.push(PaletteCandidate {
                    id: format!("worktree:{}", wt.path),
                    category: PaletteCategory::Worktree,
                    title: branch.clone(),
                    subtitle: Some(wt.path.clone()),
                    keywords: vec![cwd.clone(), wt.path.clone(), branch],
                    shortcut: None,
                    activity_at_ms: None,
                    action: PaletteItemAction::OpenWorktree {
                        project_id: project_id.clone(),
                        path: wt.path.clone(),
                    },
                });
            }
        }

        for env in &self.catalog.entries {
            let route_badge = env
                .primary_route()
                .map(|r| r.kind().slug().to_owned())
                .unwrap_or_else(|| "offline".to_owned());
            candidates.push(PaletteCandidate {
                id: format!("env:{}", env.environment_id),
                category: PaletteCategory::Environment,
                title: env.label.clone(),
                subtitle: Some(format!("{} · {route_badge}", env.environment_id)),
                keywords: vec![env.environment_id.clone(), route_badge],
                shortcut: None,
                activity_at_ms: env.last_connected_at_ms,
                action: PaletteItemAction::SwitchEnvironment {
                    environment_id: env.environment_id.clone(),
                },
            });
        }

        for desc in default_keybinding_descriptors() {
            let sc = self.keymap.display_shortcut(&desc.command, is_mac);
            candidates.push(PaletteCandidate {
                id: format!("cmd:{}", desc.command),
                category: PaletteCategory::Command,
                title: desc.label.clone(),
                subtitle: Some(desc.category.clone()),
                keywords: vec![desc.command.clone(), desc.category.clone()],
                shortcut: (!sc.is_empty()).then_some(sc),
                activity_at_ms: None,
                action: PaletteItemAction::RunCommand {
                    command_id: desc.command,
                },
            });
        }

        for section in SettingsSection::ALL {
            candidates.push(PaletteCandidate {
                id: format!("settings:{}", section.slug()),
                category: PaletteCategory::Setting,
                title: format!("{} › {}", locale.p06().settings, section.label(locale)),
                subtitle: Some(section.slug().to_owned()),
                keywords: vec!["settings".to_owned(), section.slug().to_owned()],
                shortcut: None,
                activity_at_ms: None,
                action: PaletteItemAction::OpenSettingsSection {
                    section: section.slug().to_owned(),
                },
            });
        }

        self.palette_results = rank_palette_candidates(&candidates, &self.palette_query, 0, 40);
        if self.palette_selected_index >= self.palette_results.len() {
            self.palette_selected_index = 0;
        }
    }

    // ── P06 Synced vs Device-Local Preferences ──────────────────────────────────────────────

    pub fn set_sync_client_preferences(&mut self, enabled: bool) {
        self.persisted.sync_client_preferences = enabled;
        self.persist_preferences();
    }

    pub fn set_notification_mode(&mut self, mode: NotificationMode) {
        self.persisted.notification_mode = mode;
        self.persist_preferences();
    }

    pub fn set_in_app_notifications(&mut self, enabled: bool) {
        self.persisted.in_app_notifications_enabled = enabled;
        self.persist_preferences();
    }

    /// Updates a preference key. Only keys in `SHARED_PREFERENCE_KEYS` emit a
    /// `server.updateSettings({ writeClientPreferences })` RPC when `sync_client_preferences`
    /// is enabled; device-local settings (`theme`, `notification_mode`, etc.) stay local.
    pub fn update_synced_preference(
        &mut self,
        key: &str,
        value: Value,
    ) -> Option<TransportCommand> {
        if !is_shared_preference_key(key) {
            return None;
        }
        if key == "language"
            && let Some(code) = value.as_str()
            && let Some(parsed) = Locale::parse(code)
        {
            self.locale = parsed;
        }
        let write = self
            .persisted
            .synced_preferences
            .set_shared_value(key, value)?;
        self.persist_preferences();
        if !self.persisted.sync_client_preferences {
            return None;
        }
        let (writer_id, sequence, changes) = write;
        Some(TransportCommand::UpdateClientPreferences {
            writer_id,
            sequence,
            changes,
            initialize: None,
        })
    }

    pub fn synced_pref_str(&self, key: &str, default: &str) -> String {
        self.persisted
            .synced_preferences
            .get_str(key)
            .unwrap_or(default)
            .to_owned()
    }

    pub fn synced_pref_bool(&self, key: &str, default: bool) -> bool {
        self.persisted.synced_preferences.get_bool(key, default)
    }

    pub fn apply_server_preferences(
        &mut self,
        revision: u64,
        values: &serde_json::Map<String, Value>,
    ) {
        if !self.persisted.sync_client_preferences {
            return;
        }
        let changed = self
            .persisted
            .synced_preferences
            .reconcile_server_snapshot(revision, values);
        if changed {
            if let Some(code) = self.persisted.synced_preferences.get_str("language")
                && let Some(parsed) = Locale::parse(code)
            {
                self.locale = parsed;
            }
            self.persist_preferences();
        }
    }

    pub fn apply_server_config_snapshot(&mut self, snapshot: ServerConfigSnapshot) {
        self.apply_environment(snapshot.environment);
        self.server_config_revision = self
            .server_config_revision
            .max(snapshot.client_preferences_revision);
        self.apply_server_preferences(
            snapshot.client_preferences_revision,
            &snapshot.client_preferences_values,
        );
        self.keymap.apply_server_rules(&snapshot.keybindings);

        // Learn shareable direct endpoints without adding loopback or downgrading HTTPS tokens.
        if !snapshot.direct_endpoints.is_empty()
            && let Some(active_id) = self.catalog.active_environment_id.clone()
            && let Some(entry) = self.catalog.get_mut(&active_id)
            && let Some(active_route) = entry.primary_route().cloned()
            && let Some(merged) =
                merge_learned_routes(entry, &active_route, &snapshot.direct_endpoints, false)
        {
            entry.routes = merged;
        }
        self.persist_preferences();
    }

    pub fn apply_server_config_event(&mut self, item: ServerConfigStreamItem) {
        match item {
            ServerConfigStreamItem::Snapshot(snapshot) => {
                self.apply_server_config_snapshot(snapshot);
            }
            ServerConfigStreamItem::KeybindingsUpdated { keybindings } => {
                self.keymap.apply_server_rules(&keybindings);
                self.persist_preferences();
            }
            ServerConfigStreamItem::SettingsUpdated { revision, values } => {
                self.server_config_revision = self.server_config_revision.max(revision);
                self.apply_server_preferences(revision, &values);
            }
            ServerConfigStreamItem::ProvidersUpdated { providers } => {
                self.environment.providers = providers;
            }
            ServerConfigStreamItem::Unknown => {}
        }
    }

    // ── P06 Keybindings ─────────────────────────────────────────────────────────────────────

    pub fn rebind_command(&mut self, command: &str, key: &str) -> Result<TransportCommand, String> {
        let previous = self.keymap.overrides.get(command).cloned();
        let conflict = self.keymap.find_conflict(command, key);
        self.rebind_conflict =
            conflict.map(|other| format!("{} {other}", self.locale.p06().conflict_warning));
        let rule = self
            .keymap
            .rebind(command, key)
            .ok_or_else(|| format!("Invalid keybinding shortcut: {key}"))?;
        self.rebinding_command = None;
        self.status_toast = Some(self.locale.p06().keybinding_saved.to_owned());
        self.persist_preferences();
        Ok(TransportCommand::UpsertKeybinding {
            rule,
            replace: previous,
        })
    }

    pub fn reset_keybinding(&mut self, command: &str) -> Option<TransportCommand> {
        let existing = self.keymap.reset_command(command)?;
        self.rebind_conflict = None;
        self.persist_preferences();
        Some(TransportCommand::RemoveKeybinding { rule: existing })
    }

    // ── P06 Multi-Environment Catalog, Direct Pairing, Cloud Relay & Revocation ─────────────

    pub fn ensure_active_catalog_entry(&mut self, server_url: &str, environment_id: Option<&str>) {
        self.active_server_url = server_url.to_owned();
        let env_id = environment_id
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                self.environment
                    .environment_id
                    .clone()
                    .filter(|id| !id.is_empty())
            })
            .unwrap_or_else(|| {
                url::Url::parse(server_url)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| format!("env-{h}")))
                    .unwrap_or_else(|| "env-local".to_owned())
            });
        let label = self
            .environment
            .label
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.server_label.clone());
        let prev_revoked = self
            .catalog
            .get(&env_id)
            .map(|e| (e.revoked, e.revoked_reason.clone()));
        let route = ConnectionRoute::bearer(format!("direct:{env_id}"), server_url, None);
        self.catalog.upsert_direct_environment(
            env_id.clone(),
            label,
            route,
            self.session.scopes.clone(),
        );
        if let Some((true, reason)) = prev_revoked
            && let Some(entry) = self.catalog.get_mut(&env_id)
        {
            entry.revoked = true;
            entry.revoked_reason = reason;
        }
        if self.catalog.active_environment_id.is_none() {
            self.catalog.active_environment_id = Some(env_id);
        }
        self.persist_preferences();
    }

    pub fn pair_direct_environment(
        &mut self,
        environment_id: String,
        label: String,
        http_base_url: String,
        ssh_target: Option<SshTargetConfig>,
        token: Option<String>,
    ) {
        let route_id = format!("direct:{environment_id}");
        let mut route = match ssh_target {
            Some(target) => ConnectionRoute::ssh(&route_id, target),
            None => ConnectionRoute::bearer(&route_id, &http_base_url, None),
        };
        if let crate::connection::RouteTransport::Ssh {
            forwarded_http_base_url,
            ..
        } = &mut route.transport
            && !http_base_url.is_empty()
        {
            *forwarded_http_base_url = Some(http_base_url);
        }
        if let Some(tok) = token {
            self.credentials.set_token(&environment_id, &route.id, tok);
            self.persist_credentials();
        }
        self.catalog.upsert_direct_environment(
            environment_id.clone(),
            label,
            route,
            vec![
                crate::wire::SCOPE_ORCHESTRATION_READ.to_owned(),
                crate::wire::SCOPE_ORCHESTRATION_OPERATE.to_owned(),
            ],
        );
        self.catalog.active_environment_id = Some(environment_id);
        self.persist_preferences();
    }

    pub fn switch_cloud_account(
        &mut self,
        account: CloudAccountState,
        relay_hosts: Vec<RelayHostRegistration>,
    ) {
        self.catalog
            .switch_cloud_account(account, relay_hosts, false);
        self.persist_preferences();
    }

    pub fn revoke_active_environment(&mut self, reason: String) {
        if let Some(env_id) = self.catalog.active_environment_id.clone() {
            self.catalog.revoke_environment(&env_id, reason.clone());
            self.credentials.clear_environment(&env_id);
            self.persist_credentials();
        }
        self.mark_revoked(reason);
        self.persist_preferences();
    }

    pub fn has_revoked_active_environment(&self) -> bool {
        self.connection.is_revoked()
            || self
                .catalog
                .active_entry()
                .is_some_and(|entry| entry.revoked)
    }

    // ── P06 Worktrees, Boats, Automations & Notifications ───────────────────────────────────

    pub fn apply_vcs_refs(
        &mut self,
        cwd: String,
        refs: Vec<VcsRefEntry>,
        worktrees: Vec<VcsWorktreeEntry>,
    ) {
        self.vcs_refs_by_cwd.insert(cwd.clone(), refs);
        self.vcs_worktrees_by_cwd.insert(cwd.clone(), worktrees);
        if self.worktree_busy_cwd.as_deref() == Some(cwd.as_str()) {
            self.worktree_busy_cwd = None;
        }
    }

    pub fn apply_worktree_created(&mut self, cwd: String, worktree: VcsWorktreeEntry) {
        let list = self.vcs_worktrees_by_cwd.entry(cwd.clone()).or_default();
        if !list.iter().any(|w| w.path == worktree.path) {
            list.push(worktree.clone());
        }
        if self.worktree_busy_cwd.as_deref() == Some(cwd.as_str()) {
            self.worktree_busy_cwd = None;
        }
        let branch = worktree.branch.as_deref().unwrap_or(&worktree.path);
        self.worktree_status = Some(format!("Worktree created: {branch}"));
        self.status_toast = self.worktree_status.clone();
    }

    pub fn apply_worktree_removed(&mut self, cwd: String, path: String) {
        if let Some(list) = self.vcs_worktrees_by_cwd.get_mut(&cwd) {
            list.retain(|w| w.path != path);
        }
        if self.worktree_busy_cwd.as_deref() == Some(cwd.as_str()) {
            self.worktree_busy_cwd = None;
        }
        self.worktree_status = Some(format!("Worktree removed: {path}"));
        self.status_toast = self.worktree_status.clone();
    }

    pub fn apply_worktree_error(&mut self, cwd: String, message: String) {
        if self.worktree_busy_cwd.as_deref() == Some(cwd.as_str()) {
            self.worktree_busy_cwd = None;
        }
        self.error_banner = Some(message);
    }

    pub fn apply_boat_event(&mut self, event: BoatStreamEvent) {
        match event {
            BoatStreamEvent::Status { phase, error } => {
                self.boats_phase = phase;
                self.boats_error = error;
            }
            BoatStreamEvent::State { machines, costs } => {
                self.boats_machines = machines;
                if costs.is_some() {
                    self.boats_costs = costs;
                }
                if let Some(waking) = &self.boats_waking_machine_id
                    && self.boats_machines.iter().any(|m| {
                        &m.id == waking
                            && matches!(
                                m.status.to_ascii_lowercase().as_str(),
                                "running" | "idle" | "working"
                            )
                    })
                {
                    self.boats_waking_machine_id = None;
                    self.status_toast = Some(self.locale.p06().boat_ready.to_owned());
                }
            }
            BoatStreamEvent::Unknown => {}
        }
    }

    pub fn active_forwarded_boat(&self) -> Option<&BoatMachineEntry> {
        if let Some(id) = &self.forwarded_boat_machine_id
            && let Some(machine) = self.boats_machines.iter().find(|m| &m.id == id)
        {
            return Some(machine);
        }
        if let Some(thread_id) = &self.selected_thread_id {
            return self
                .boats_machines
                .iter()
                .find(|m| m.latest_thread_id.as_deref() == Some(thread_id.as_str()));
        }
        None
    }

    pub fn apply_scheduled_task_event(&mut self, event: ScheduledTaskStreamEvent) {
        match event {
            ScheduledTaskStreamEvent::Snapshot(tasks) => {
                self.scheduled_tasks = tasks;
                self.scheduled_tasks_loaded = true;
            }
            ScheduledTaskStreamEvent::Upserted(task) => {
                if let Some(existing) = self.scheduled_tasks.iter_mut().find(|t| t.id == task.id) {
                    *existing = task;
                } else {
                    self.scheduled_tasks.push(task);
                }
            }
            ScheduledTaskStreamEvent::Deleted(task_id) => {
                self.scheduled_tasks.retain(|t| t.id != task_id);
            }
            ScheduledTaskStreamEvent::Unknown => {}
        }
    }

    pub fn observe_background_thread_update(
        &mut self,
        thread_id: &str,
        thread_title: &str,
        is_running: bool,
    ) {
        let is_selected = self.selected_thread_id.as_deref() == Some(thread_id);
        self.notifications.observe_thread_running(
            thread_id,
            thread_title,
            is_running,
            is_selected,
            self.window_focused,
            self.persisted.notification_mode,
            self.persisted.in_app_notifications_enabled,
        );
    }

    pub fn push_toast(
        &mut self,
        title: impl Into<String>,
        body: Option<String>,
        severity: ToastSeverity,
    ) {
        self.notifications.push_toast(title, body, severity, None);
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
                runtime_mode: Some("full-access".to_owned()),
                interaction_mode: Some("default".to_owned()),
                ..Default::default()
            },
            updated_at: "2026-11-28T00:00:00.000Z".to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn thread_workspace_resolves_only_authoritative_selected_thread_location() {
        let mut state = ChatState::new("Fixture", Some("thread-1".into()));
        state.shell.projects = vec![ProjectShell {
            id: "proj-1".into(),
            title: "Fixture project".into(),
            workspace_root: "/fixture/project".into(),
        }];
        state.shell.threads = vec![ThreadShell {
            id: "thread-1".into(),
            project_id: "proj-1".into(),
            ..Default::default()
        }];
        assert_eq!(state.active_thread_cwd(), None);
        state.shell.threads[0].workspace = ThreadWorkspace::Project;
        assert_eq!(state.active_thread_cwd(), Some("/fixture/project"));
        state.shell.threads[0].workspace = ThreadWorkspace::Worktree("/fixture/worktree".into());
        assert_eq!(state.active_thread_cwd(), Some("/fixture/worktree"));
        state.selected_thread_id = Some("thread-2".into());
        assert_eq!(state.active_thread_cwd(), None);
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

        assert!(thread.apply_item(ThreadStreamItem::UnknownEvent {
            sequence: 12,
            event_type: "future.event".to_owned(),
        }));
        assert_eq!(thread.sequence, 12);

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
            ..Default::default()
        });
        resumed.runs.push(OrchestrationRun {
            id: "run-1".to_owned(),
            thread_id: "t-1".to_owned(),
            ordinal: 1,
            user_message_id: Some("msg-1".to_owned()),
            status: "running".to_owned(),
            ..Default::default()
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
                    ..Default::default()
                }],
                archived_threads: vec![],
            },
            resolved_repository_identity_roots: None,
        });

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

        assert!(state.select_thread("t-1".to_owned()));
        assert_eq!(state.selected_thread_cursor(), Some(7));
        assert_eq!(state.active_thread_title(), "Thread One");
    }

    #[test]
    fn secret_drafts_are_zeroed_on_answer_and_never_formatted_in_debug() {
        let mut state = ChatState::new("Local Sail", Some("t-1".to_owned()));
        let mut draft = SecretDraft::default();
        draft.single_value = "super-secret-token-123".to_owned();
        state.secret_drafts.insert("item-sec".to_owned(), draft);
        let dbg = format!("{:?}", state.secret_drafts);
        assert!(!dbg.contains("super-secret-token-123"));

        state.apply_secret_answered("t-1", "item-sec", true);
        assert!(state.secret_drafts.is_empty());
    }

    #[test]
    fn cross_block_selection_copies_plain_text_and_excludes_secrets() {
        let items = vec![
            TurnItem {
                id: "i1".to_owned(),
                item_type: "user_message".to_owned(),
                text: Some("Check src/math.ts".to_owned()),
                ..Default::default()
            },
            TurnItem {
                id: "i2".to_owned(),
                item_type: "command_execution".to_owned(),
                input: Some(json!("npm test")),
                output: Some(json!("12 passed")),
                ..Default::default()
            },
            TurnItem {
                id: "i3".to_owned(),
                item_type: "assistant_message".to_owned(),
                text: Some("All green.".to_owned()),
                ..Default::default()
            },
        ];
        let sel = TranscriptSelection {
            anchor_index: 2,
            focus_index: 0,
        };
        let copied = sel.selected_plain_text(&items);
        assert!(copied.contains("Check src/math.ts"));
        assert!(copied.contains("$ npm test\n12 passed"));
        assert!(copied.contains("All green."));
    }

    #[test]
    fn synced_preferences_update_shared_keys_and_keep_local_settings_isolated() {
        let tmp =
            std::env::temp_dir().join(format!("sail-state-p06-pref-{}", uuid::Uuid::new_v4()));
        let dir_str = tmp.to_string_lossy().into_owned();
        let mut state = ChatState::with_options(
            "local",
            None,
            None,
            ThemeMode::Dark,
            None,
            Some(dir_str.clone()),
        );
        // Theme is strictly local-only.
        state.set_theme(ThemeMode::Light);
        assert!(
            state
                .update_synced_preference("theme", json!("dark"))
                .is_none()
        );
        assert_eq!(state.theme, ThemeMode::Light);

        // Shared preference emits UpdateClientPreferences RPC.
        let cmd = state.update_synced_preference("chatWidth", json!("wide"));
        assert!(matches!(
            cmd,
            Some(TransportCommand::UpdateClientPreferences { sequence: 1, .. })
        ));
        assert_eq!(state.synced_pref_str("chatWidth", "comfortable"), "wide");

        // Incoming server snapshot updates synced preference without clobbering local theme.
        let mut server_vals = serde_json::Map::new();
        server_vals.insert("chatWidth".to_owned(), json!("full"));
        server_vals.insert("language".to_owned(), json!("de"));
        server_vals.insert("theme".to_owned(), json!("dark")); // must be ignored!
        state.apply_server_preferences(2, &server_vals);
        assert_eq!(state.synced_pref_str("chatWidth", "comfortable"), "full");
        assert_eq!(state.locale, Locale::De);
        assert_eq!(state.theme, ThemeMode::Light);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn revocation_persists_across_restart_and_clears_credentials() {
        let tmp =
            std::env::temp_dir().join(format!("sail-state-p06-revoke-{}", uuid::Uuid::new_v4()));
        let dir_str = tmp.to_string_lossy().into_owned();
        let mut state = ChatState::with_options(
            "host-1",
            None,
            None,
            ThemeMode::Dark,
            None,
            Some(dir_str.clone()),
        );
        state.pair_direct_environment(
            "env-1".to_owned(),
            "Work Mac".to_owned(),
            "https://work.example.ts.net".to_owned(),
            None,
            Some("secret-token-123".to_owned()),
        );
        assert_eq!(
            state.credentials.get_token("env-1", "direct:env-1"),
            Some("secret-token-123")
        );

        state.revoke_active_environment("Revoked by operator".to_owned());
        assert!(state.has_revoked_active_environment());
        assert_eq!(state.credentials.get_token("env-1", "direct:env-1"), None);

        // Restart client from same isolated state_dir: revoked state persists -> Re-pair appears.
        let restarted = ChatState::with_options(
            "host-1",
            None,
            None,
            ThemeMode::Dark,
            None,
            Some(dir_str.clone()),
        );
        assert!(restarted.has_revoked_active_environment());
        assert_eq!(
            restarted.credentials.get_token("env-1", "direct:env-1"),
            None
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn navigation_history_tracks_back_and_forward() {
        let mut state = ChatState::new("local", Some("t-1".to_owned()));
        assert!(!state.can_go_back());
        assert!(state.select_thread("t-2".to_owned()));
        assert!(state.select_thread("t-3".to_owned()));
        assert!(state.can_go_back());
        assert_eq!(state.navigate_back().as_deref(), Some("t-2"));
        assert!(state.can_go_forward());
        assert_eq!(state.navigate_forward().as_deref(), Some("t-3"));
    }
}
