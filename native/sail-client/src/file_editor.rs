use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

/// Identity of an already-selected document, not a path or a filesystem capability.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DocumentId {
    pub environment: String,
    pub workspace: String,
    pub document: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentVersion {
    pub revision: String,
    pub contents: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EditorLease {
    document: DocumentId,
    generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveIntent {
    document: DocumentId,
    ticket: u64,
    local_revision: u64,
    pub base_revision: String,
    pub contents: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Confirmed { revision: String },
    Rejected,
    Conflict(DocumentVersion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorStatus {
    Clean,
    Pending,
    Saving,
    Unwritable,
    Rejected,
    Conflict,
    ConflictCancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Conflict {
    incoming: DocumentVersion,
    cancelled: bool,
}

#[derive(Debug)]
struct DocumentSession {
    confirmed: DocumentVersion,
    draft: Arc<str>,
    local_revision: u64,
    confirmed_local_revision: u64,
    active_leases: HashSet<u64>,
    writable: bool,
    due_at: Option<Duration>,
    in_flight: Option<SaveIntent>,
    flushing: bool,
    rejected: bool,
    conflict: Option<Conflict>,
}

impl DocumentSession {
    fn new(version: DocumentVersion, writable: bool) -> Self {
        Self {
            draft: version.contents.clone(),
            confirmed: version,
            local_revision: 0,
            confirmed_local_revision: 0,
            active_leases: HashSet::new(),
            writable,
            due_at: None,
            in_flight: None,
            flushing: false,
            rejected: false,
            conflict: None,
        }
    }

    fn pending(&self) -> bool {
        self.local_revision != self.confirmed_local_revision
    }

    fn status(&self) -> EditorStatus {
        if let Some(conflict) = &self.conflict {
            if conflict.cancelled {
                EditorStatus::ConflictCancelled
            } else {
                EditorStatus::Conflict
            }
        } else if self.in_flight.is_some() {
            EditorStatus::Saving
        } else if !self.pending() {
            EditorStatus::Clean
        } else if !self.writable {
            EditorStatus::Unwritable
        } else if self.rejected && self.due_at.is_none() {
            EditorStatus::Rejected
        } else {
            EditorStatus::Pending
        }
    }

    fn edit(&mut self, contents: Arc<str>, now: Duration) {
        if self.draft == contents {
            return;
        }
        self.draft = contents;
        self.local_revision = self
            .local_revision
            .checked_add(1)
            .expect("editor revision exhausted");
        self.rejected = false;
        self.schedule(now);
    }

    fn schedule(&mut self, now: Duration) {
        self.due_at = (self.writable && self.pending() && self.conflict.is_none()).then(|| {
            if self.flushing {
                now
            } else {
                now.saturating_add(SAVE_DEBOUNCE)
            }
        });
    }

    fn observe(&mut self, version: DocumentVersion) {
        if version == self.confirmed {
            return;
        }
        if self.pending() || self.in_flight.is_some() || self.conflict.is_some() {
            if self
                .conflict
                .as_ref()
                .is_some_and(|conflict| conflict.incoming == version)
            {
                return;
            }
            self.conflict = Some(Conflict {
                incoming: version,
                cancelled: false,
            });
            self.due_at = None;
        } else {
            self.draft = version.contents.clone();
            self.confirmed = version;
        }
    }
}

/// Pure editor state. Time and acknowledgements are supplied by the owner; this
/// module neither reads documents from a host nor performs persistence.
#[derive(Default, Debug)]
pub struct EditorSessions {
    sessions: HashMap<DocumentId, DocumentSession>,
    generation: u64,
}

impl EditorSessions {
    fn next_generation(&mut self) -> u64 {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("editor generation exhausted");
        self.generation
    }

    pub fn acquire(
        &mut self,
        document: DocumentId,
        initial: DocumentVersion,
        writable: bool,
        now: Duration,
    ) -> EditorLease {
        let generation = self.next_generation();
        let session = self
            .sessions
            .entry(document.clone())
            .or_insert_with(|| DocumentSession::new(initial, writable));
        let restored = writable && !session.writable;
        session.writable = writable;
        let was_closed = session.active_leases.is_empty();
        session.active_leases.insert(generation);
        if !writable {
            session.due_at = None;
        } else if restored
            || (was_closed && session.in_flight.is_none() && session.due_at.is_none())
        {
            session.flushing = false;
            session.schedule(now);
        }
        EditorLease {
            document,
            generation,
        }
    }

    fn active(&mut self, lease: &EditorLease) -> Option<&mut DocumentSession> {
        self.sessions
            .get_mut(&lease.document)
            .filter(|session| session.active_leases.contains(&lease.generation))
    }

    pub fn change(&mut self, lease: &EditorLease, contents: Arc<str>, now: Duration) -> bool {
        let Some(session) = self.active(lease) else {
            return false;
        };
        session.edit(contents, now);
        true
    }

    pub fn release(&mut self, lease: &EditorLease, now: Duration) -> bool {
        let Some(session) = self.active(lease) else {
            return false;
        };
        session.active_leases.remove(&lease.generation);
        if session.active_leases.is_empty() {
            session.flushing = true;
            session.schedule(now);
        }
        self.prune(&lease.document);
        true
    }

    pub fn set_writable(&mut self, document: &DocumentId, writable: bool, now: Duration) {
        let Some(session) = self.sessions.get_mut(document) else {
            return;
        };
        let restored = writable && !session.writable;
        session.writable = writable;
        if !writable {
            session.due_at = None;
        } else if restored && !session.active_leases.is_empty() {
            session.schedule(now);
        }
    }

    pub fn observe(&mut self, document: &DocumentId, version: DocumentVersion) {
        if let Some(session) = self.sessions.get_mut(document) {
            session.observe(version);
        }
    }

    pub fn contents(&self, document: &DocumentId) -> Option<&str> {
        self.sessions
            .get(document)
            .map(|session| session.draft.as_ref())
    }

    pub fn status(&self, document: &DocumentId) -> Option<EditorStatus> {
        self.sessions.get(document).map(DocumentSession::status)
    }

    pub fn has_pending(&self, document: &DocumentId) -> bool {
        self.sessions
            .get(document)
            .is_some_and(DocumentSession::pending)
    }

    pub fn next_intent(&mut self, document: &DocumentId, now: Duration) -> Option<SaveIntent> {
        let session = self.sessions.get(document)?;
        if !session.writable
            || !session.pending()
            || session.conflict.is_some()
            || session.in_flight.is_some()
            || session.due_at.is_none_or(|due| due > now)
        {
            return None;
        }
        let ticket = self.next_generation();
        let session = self.sessions.get_mut(document)?;
        let intent = SaveIntent {
            document: document.clone(),
            ticket,
            local_revision: session.local_revision,
            base_revision: session.confirmed.revision.clone(),
            contents: session.draft.clone(),
        };
        session.due_at = None;
        session.in_flight = Some(intent.clone());
        Some(intent)
    }

    pub fn complete(&mut self, intent: &SaveIntent, outcome: SaveOutcome, now: Duration) -> bool {
        let Some(session) = self.sessions.get_mut(&intent.document) else {
            return false;
        };
        if session.in_flight.as_ref() != Some(intent) {
            return false;
        }
        session.in_flight = None;
        let newer = session.local_revision != intent.local_revision;
        match outcome {
            SaveOutcome::Confirmed { revision } => {
                session.confirmed_local_revision = intent.local_revision;
                session.confirmed = DocumentVersion {
                    revision,
                    contents: intent.contents.clone(),
                };
                session.rejected = false;
                if session
                    .conflict
                    .as_ref()
                    .is_some_and(|conflict| conflict.incoming == session.confirmed)
                {
                    session.conflict = None;
                }
            }
            SaveOutcome::Rejected => session.rejected = true,
            SaveOutcome::Conflict(incoming) => {
                session.conflict = Some(Conflict {
                    incoming,
                    cancelled: false,
                });
                session.due_at = None;
            }
        }
        if newer && session.flushing && session.conflict.is_none() {
            session.schedule(now);
        } else if !newer
            && session.rejected
            && session.flushing
            && !session.active_leases.is_empty()
        {
            // A rejoining surface shares the retired write, then retries once after it settles.
            session.flushing = false;
            session.schedule(now);
        } else if !session.pending() || !newer || session.conflict.is_some() {
            session.flushing = false;
        }
        if !session.writable || session.conflict.is_some() || !session.pending() {
            session.due_at = None;
        }
        self.prune(&intent.document);
        true
    }

    pub fn cancel_conflicting_save(&mut self, lease: &EditorLease) -> bool {
        let Some(session) = self.active(lease) else {
            return false;
        };
        let Some(conflict) = session.conflict.as_mut() else {
            return false;
        };
        conflict.cancelled = true;
        session.due_at = None;
        true
    }

    pub fn discard_conflicting_draft(&mut self, lease: &EditorLease) -> bool {
        let Some(session) = self.active(lease) else {
            return false;
        };
        if session.in_flight.is_some() {
            return false;
        }
        let Some(conflict) = session.conflict.take() else {
            return false;
        };
        session.draft = conflict.incoming.contents.clone();
        session.confirmed = conflict.incoming;
        session.confirmed_local_revision = session.local_revision;
        session.due_at = None;
        session.rejected = false;
        session.flushing = false;
        true
    }

    pub fn resolve_conflict_with_draft(
        &mut self,
        lease: &EditorLease,
        contents: Arc<str>,
        now: Duration,
    ) -> bool {
        let Some(session) = self.active(lease) else {
            return false;
        };
        if session.in_flight.is_some() {
            return false;
        }
        let Some(conflict) = session.conflict.take() else {
            return false;
        };
        session.confirmed = conflict.incoming;
        session.draft = session.confirmed.contents.clone();
        session.confirmed_local_revision = session.local_revision;
        session.flushing = false;
        session.rejected = false;
        session.edit(contents, now);
        true
    }

    fn prune(&mut self, document: &DocumentId) {
        if self.sessions.get(document).is_some_and(|session| {
            session.active_leases.is_empty()
                && !session.pending()
                && session.in_flight.is_none()
                && session.conflict.is_none()
        }) {
            self.sessions.remove(document);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }
    fn version(revision: &str, contents: &str) -> DocumentVersion {
        DocumentVersion {
            revision: revision.to_owned(),
            contents: contents.into(),
        }
    }
    fn document(environment: &str) -> DocumentId {
        DocumentId {
            environment: environment.into(),
            workspace: "fixture".into(),
            document: "document-1".into(),
        }
    }

    #[test]
    fn debounces_and_keeps_latest_edit_pending_during_save() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let lease = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.change(&lease, "a".into(), time(0));
        sessions.change(&lease, "ab".into(), time(100));
        assert!(sessions.next_intent(&id, time(599)).is_none());
        let first = sessions.next_intent(&id, time(600)).unwrap();
        assert_eq!(first.contents.as_ref(), "ab");
        sessions.change(&lease, "abc".into(), time(700));
        assert!(sessions.next_intent(&id, time(1300)).is_none());
        assert!(sessions.complete(
            &first,
            SaveOutcome::Confirmed {
                revision: "v2".into()
            },
            time(1300)
        ));
        assert!(sessions.has_pending(&id));
        let latest = sessions.next_intent(&id, time(1300)).unwrap();
        assert_eq!(latest.contents.as_ref(), "abc");
        assert_eq!(latest.base_revision, "v2");
        assert!(!sessions.complete(&first, SaveOutcome::Rejected, time(1301)));
        assert!(sessions.complete(
            &latest,
            SaveOutcome::Confirmed {
                revision: "v3".into()
            },
            time(1400)
        ));
        assert_eq!(sessions.status(&id), Some(EditorStatus::Clean));
    }

    #[test]
    fn last_release_flushes_and_rejoining_editor_shares_inflight_save() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let first = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        let second = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.change(&first, "draft".into(), time(10));
        sessions.release(&first, time(20));
        assert!(sessions.next_intent(&id, time(20)).is_none());
        sessions.release(&second, time(21));
        let intent = sessions.next_intent(&id, time(21)).unwrap();
        assert!(!sessions.change(&first, "stale".into(), time(22)));
        let third = sessions.acquire(id.clone(), version("v1", "initial"), true, time(23));
        sessions.change(&third, "latest".into(), time(24));
        assert!(sessions.next_intent(&id, time(24)).is_none());
        sessions.complete(
            &intent,
            SaveOutcome::Confirmed {
                revision: "v2".into(),
            },
            time(25),
        );
        assert_eq!(
            sessions
                .next_intent(&id, time(25))
                .unwrap()
                .contents
                .as_ref(),
            "latest"
        );
    }

    #[test]
    fn permission_loss_preserves_draft_and_environment_identity() {
        let mut sessions = EditorSessions::default();
        let a = document("a");
        let b = document("b");
        let lease_a = sessions.acquire(a.clone(), version("v1", "A"), true, time(0));
        let lease_b = sessions.acquire(b.clone(), version("v1", "B"), true, time(0));
        sessions.change(&lease_a, "A edited".into(), time(0));
        sessions.change(&lease_b, "B edited".into(), time(0));
        sessions.set_writable(&a, false, time(20));
        assert!(sessions.next_intent(&a, time(500)).is_none());
        assert_eq!(sessions.status(&a), Some(EditorStatus::Unwritable));
        assert_eq!(
            sessions
                .next_intent(&b, time(500))
                .unwrap()
                .contents
                .as_ref(),
            "B edited"
        );
        sessions.release(&lease_a, time(600));
        let reopened = sessions.acquire(a.clone(), version("v1", "A"), true, time(700));
        assert_eq!(sessions.contents(&a), Some("A edited"));
        assert!(sessions.next_intent(&a, time(1199)).is_none());
        assert_eq!(
            sessions
                .next_intent(&a, time(1200))
                .unwrap()
                .contents
                .as_ref(),
            "A edited"
        );
        assert!(sessions.release(&reopened, time(1201)));
    }

    #[test]
    fn conflicting_version_blocks_save_and_cancel_preserves_draft() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let lease = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.change(&lease, "draft".into(), time(1));
        sessions.observe(&id, version("v2", "external"));
        assert_eq!(sessions.status(&id), Some(EditorStatus::Conflict));
        assert!(sessions.cancel_conflicting_save(&lease));
        assert_eq!(sessions.status(&id), Some(EditorStatus::ConflictCancelled));
        assert_eq!(sessions.contents(&id), Some("draft"));
        assert!(sessions.next_intent(&id, time(10000)).is_none());
        sessions.observe(&id, version("v2", "external"));
        assert_eq!(sessions.status(&id), Some(EditorStatus::ConflictCancelled));
        assert!(sessions.discard_conflicting_draft(&lease));
        assert_eq!(sessions.contents(&id), Some("external"));
        assert_eq!(sessions.status(&id), Some(EditorStatus::Clean));
    }

    #[test]
    fn rejected_save_stays_pending_and_retries_on_close() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let lease = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.change(&lease, "draft".into(), time(0));
        let first = sessions.next_intent(&id, time(500)).unwrap();
        sessions.complete(&first, SaveOutcome::Rejected, time(501));
        assert_eq!(sessions.status(&id), Some(EditorStatus::Rejected));
        assert!(sessions.next_intent(&id, time(1000)).is_none());
        sessions.release(&lease, time(1000));
        let retry = sessions.next_intent(&id, time(1000)).unwrap();
        sessions.complete(
            &retry,
            SaveOutcome::Confirmed {
                revision: "v2".into(),
            },
            time(1001),
        );
        assert!(sessions.status(&id).is_none());
    }

    #[test]
    fn stale_join_cannot_replace_shared_buffer_and_explicit_merge_uses_incoming_revision() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let lease = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.observe(&id, version("v2", "external"));
        let joined = sessions.acquire(id.clone(), version("v1", "initial"), true, time(1));
        assert_eq!(sessions.contents(&id), Some("external"));
        sessions.change(&joined, "draft".into(), time(2));
        sessions.observe(&id, version("v3", "other editor"));
        sessions.cancel_conflicting_save(&lease);
        assert!(sessions.resolve_conflict_with_draft(&joined, "merged".into(), time(3)));
        assert_eq!(sessions.contents(&id), Some("merged"));
        assert!(sessions.next_intent(&id, time(502)).is_none());
        let merged = sessions.next_intent(&id, time(503)).unwrap();
        assert_eq!(merged.base_revision, "v3");
        assert_eq!(merged.contents.as_ref(), "merged");
    }

    #[test]
    fn rejected_retired_flush_retries_once_for_rejoining_surface() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let lease = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.change(&lease, "draft".into(), time(1));
        sessions.release(&lease, time(2));
        let original = sessions.next_intent(&id, time(2)).unwrap();
        sessions.acquire(id.clone(), version("v1", "initial"), true, time(3));
        sessions.complete(&original, SaveOutcome::Rejected, time(4));
        assert!(sessions.next_intent(&id, time(503)).is_none());
        let retry = sessions.next_intent(&id, time(504)).unwrap();
        assert_eq!(retry.contents.as_ref(), "draft");
        sessions.complete(&retry, SaveOutcome::Rejected, time(505));
        assert!(sessions.next_intent(&id, time(1000)).is_none());
        assert_eq!(sessions.status(&id), Some(EditorStatus::Rejected));
    }

    #[test]
    fn conflicting_ack_freezes_newer_draft_without_losing_it() {
        let mut sessions = EditorSessions::default();
        let id = document("local");
        let lease = sessions.acquire(id.clone(), version("v1", "initial"), true, time(0));
        sessions.change(&lease, "first".into(), time(0));
        let intent = sessions.next_intent(&id, time(500)).unwrap();
        sessions.change(&lease, "newer".into(), time(510));
        assert!(sessions.complete(
            &intent,
            SaveOutcome::Conflict(version("v2", "external")),
            time(520)
        ));
        assert_eq!(sessions.contents(&id), Some("newer"));
        assert!(sessions.next_intent(&id, time(2000)).is_none());
        assert!(!sessions.complete(
            &intent,
            SaveOutcome::Confirmed {
                revision: "stale".into()
            },
            time(2001)
        ));
        assert!(sessions.cancel_conflicting_save(&lease));
        assert_eq!(sessions.status(&id), Some(EditorStatus::ConflictCancelled));
    }
}
