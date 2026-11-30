//! Transport-independent terminal session state. The caller owns RPC subscriptions and dispatch.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_HISTORY_BYTES: usize = 512 * 1024;
pub const MAX_WRITE_UNITS: usize = 65_536;
const CLEAR_SCREEN: &str = "\x1b[H\x1b[2J\x1b[3J";
const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalTarget {
    pub environment_id: String,
    pub thread_id: String,
    pub terminal_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    None,
    Observe,
    Operate,
}

impl Access {
    pub fn from_scopes(scopes: &[&str]) -> Self {
        if scopes.contains(&"terminal:operate") {
            Self::Operate
        } else if scopes.contains(&"terminal:read") {
            Self::Observe
        } else {
            Self::None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    cols: u16,
    rows: u16,
}

impl Grid {
    pub fn new(cols: u16, rows: u16) -> Option<Self> {
        (1..=1000).contains(&cols).then_some(())?;
        (1..=500).contains(&rows).then_some(())?;
        Some(Self { cols, rows })
    }

    pub fn cols(self) -> u16 {
        self.cols
    }
    pub fn rows(self) -> u16 {
        self.rows
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sequence {
    #[default]
    Ground,
    Escape,
    Intermediate,
    Csi,
    Dcs,
    String,
    Osc,
}

impl Sequence {
    // Ghostty treats UTF-8 C1 continuation bytes as controls outside ground and OSC.
    fn step(self, byte: u8) -> Self {
        use Sequence::*;
        if byte == 0x1b {
            return Escape;
        }
        if self == Ground || matches!(byte, 0x18 | 0x1a) {
            return Ground;
        }
        if byte >= 0x80 {
            if self == Osc {
                return Osc;
            }
            return match byte {
                0x90 => Dcs,
                0x98 | 0x9e | 0x9f => String,
                0x9b => Csi,
                0x9d => Osc,
                0x80..=0x9f => Ground,
                _ => self,
            };
        }
        match self {
            Escape => match byte {
                0x00..=0x1f | 0x7f => Escape,
                0x20..=0x2f => Intermediate,
                b'[' => Csi,
                b']' => Osc,
                b'P' => Dcs,
                b'X' | b'^' | b'_' => String,
                _ => Ground,
            },
            Intermediate if (0x30..0x7f).contains(&byte) => Ground,
            Csi if (0x40..0x7f).contains(&byte) => Ground,
            Osc if byte == 0x07 => Ground,
            _ => self,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputCursor {
    revision: u64,
    offset: u64,
    skipped_sequence: Sequence,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OutputUpdate {
    Reset(String),
    Append(String),
    None,
}

/// Byte offsets are local to this buffer, not the wire event sequence or UTF-16 indices.
#[derive(Debug)]
pub struct OutputBuffer {
    bytes: VecDeque<u8>,
    limit: usize,
    next_offset: u64,
    revision: u64,
    head_sequence: Sequence,
    text_start: u64,
}

impl OutputBuffer {
    pub fn new() -> Self {
        Self::with_limit(MAX_HISTORY_BYTES)
    }

    fn with_limit(limit: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            limit,
            next_offset: 0,
            revision: next_generation(),
            head_sequence: Sequence::Ground,
            text_start: 0,
        }
    }

    pub fn retained_bytes(&self) -> usize {
        self.bytes.len()
    }

    fn first_offset(&self) -> u64 {
        self.next_offset - self.bytes.len() as u64
    }

    fn append_with_limit(&mut self, data: &str, limit: usize) {
        let mut drop = self
            .bytes
            .len()
            .saturating_add(data.len())
            .saturating_sub(limit);
        while drop > 0 && !self.bytes.is_empty() {
            self.head_sequence = self.head_sequence.step(self.bytes.pop_front().unwrap());
            drop -= 1;
        }
        while self.bytes.front().is_some_and(|b| b & 0xc0 == 0x80) {
            self.head_sequence = self.head_sequence.step(self.bytes.pop_front().unwrap());
        }
        while !data.is_char_boundary(drop) {
            drop += 1;
        }
        for &byte in &data.as_bytes()[..drop] {
            self.head_sequence = self.head_sequence.step(byte);
        }
        self.bytes.extend(data.as_bytes()[drop..].iter().copied());
        self.next_offset += data.len() as u64;
    }

    pub fn append(&mut self, data: &str) {
        if !data.is_empty() {
            self.append_with_limit(data, self.limit);
        }
    }

    pub fn reset(&mut self, history: &str) {
        self.bytes.clear();
        self.next_offset = 0;
        self.revision = next_generation();
        self.head_sequence = Sequence::Ground;
        self.text_start = 0;
        self.append(history);
    }

    pub fn clear(&mut self) {
        // Preserve negotiated terminal modes; only erase screen and scrollback.
        let limit = if self.limit == 0 {
            0
        } else {
            self.limit + CLEAR_SCREEN.len()
        };
        self.append_with_limit(CLEAR_SCREEN, limit);
        self.text_start = self.next_offset;
    }

    fn skip_sequence(&self, offset: usize, mut state: Sequence) -> (usize, Sequence) {
        let mut end = offset;
        for &byte in self.bytes.iter().skip(offset) {
            if state == Sequence::Ground && byte & 0xc0 != 0x80 {
                break;
            }
            state = state.step(byte);
            end += 1;
        }
        (end, state)
    }

    fn suffix(&self, start: usize) -> String {
        String::from_utf8(self.bytes.iter().skip(start).copied().collect()).expect("UTF-8 boundary")
    }

    pub fn replay(&self) -> String {
        let (start, _) = self.skip_sequence(0, self.head_sequence);
        self.suffix(start)
    }

    /// Retained stream since the last clear, intended for non-emulator views.
    pub fn text_since_clear(&self) -> String {
        let (start, _) = self.skip_sequence(0, self.head_sequence);
        self.suffix(start.max(self.text_start.saturating_sub(self.first_offset()) as usize))
    }

    pub fn read(&self, cursor: Option<OutputCursor>) -> (OutputUpdate, OutputCursor) {
        let valid = cursor.filter(|c| {
            c.revision == self.revision
                && (self.first_offset()..=self.next_offset).contains(&c.offset)
        });
        let (start, state) = valid.map_or((0, self.head_sequence), |c| {
            (
                (c.offset - self.first_offset()) as usize,
                c.skipped_sequence,
            )
        });
        let (start, skipped_sequence) = self.skip_sequence(start, state);
        let next = OutputCursor {
            revision: self.revision,
            offset: self.next_offset,
            skipped_sequence,
        };
        let update = if valid.is_none() {
            OutputUpdate::Reset(self.suffix(start))
        } else if start == self.bytes.len() {
            OutputUpdate::None
        } else {
            OutputUpdate::Append(self.suffix(start))
        };
        (update, next)
    }
}

impl Default for OutputBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running,
    Exited,
    Error,
    Closed,
}

#[derive(Debug)]
pub struct Snapshot<'a> {
    pub history: &'a str,
    pub status: Status,
    pub grid: Option<Grid>,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub error: Option<&'a str>,
}

#[derive(Debug)]
pub enum Event<'a> {
    Snapshot(Snapshot<'a>),
    Restarted(Snapshot<'a>),
    Output(&'a str),
    Cleared,
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
    },
    Closed,
    Error(&'a str),
    Activity {
        grid: Option<Grid>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscription {
    pub epoch: u64,
    pub access: Access,
    pub resume: bool,
    pub max_history_bytes: usize,
}

pub struct TerminalSession {
    target: TerminalTarget,
    epoch: u64,
    active: bool,
    attach_replied: bool,
    stream_replied: bool,
    access: Access,
    pub output: OutputBuffer,
    pub status: Status,
    pub grid: Option<Grid>,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub error: Option<String>,
}

impl TerminalSession {
    pub fn new(target: TerminalTarget) -> Self {
        Self {
            target,
            epoch: 0,
            active: false,
            attach_replied: false,
            stream_replied: false,
            access: Access::None,
            output: OutputBuffer::new(),
            status: Status::Closed,
            grid: None,
            pid: None,
            exit_code: None,
            exit_signal: None,
            error: None,
        }
    }

    pub fn target(&self) -> &TerminalTarget {
        &self.target
    }

    /// Called for every subscription attempt, including reconnects. A fresh explicit
    /// reopen should create a new session rather than resume an old attachment.
    pub fn subscribe(&mut self, access: Access) -> Option<Subscription> {
        self.epoch = next_generation();
        self.stream_replied = false;
        self.active = access != Access::None;
        self.access = access;
        if !self.active {
            self.output.reset("");
            self.status = Status::Closed;
            self.grid = None;
            self.pid = None;
            self.exit_code = None;
            self.exit_signal = None;
            self.error = None;
            return None;
        }
        Some(Subscription {
            epoch: self.epoch,
            access,
            resume: access == Access::Operate && self.attach_replied,
            max_history_bytes: MAX_HISTORY_BYTES,
        })
    }

    pub fn detach(&mut self) {
        self.active = false;
    }

    pub fn can_write(&self, target: &TerminalTarget) -> bool {
        self.active
            && self.access == Access::Operate
            && self.status == Status::Running
            && self.stream_replied
            && &self.target == target
    }

    pub fn begin_input<'a>(
        &self,
        target: &TerminalTarget,
        data: &'a str,
    ) -> Option<InputBatch<'a>> {
        self.can_write(target).then(|| InputBatch::new(self, data))
    }

    /// Events arrive in attach-stream order. The server removes snapshot duplicates;
    /// wire event sequences are not a globally increasing cursor across PTY lifetimes.
    pub fn apply(&mut self, target: &TerminalTarget, epoch: u64, event: Event<'_>) -> bool {
        if !self.active || &self.target != target || self.epoch != epoch {
            return false;
        }
        self.stream_replied = true;
        if self.access == Access::Operate {
            self.attach_replied = true;
        }
        match event {
            Event::Snapshot(s) | Event::Restarted(s) => {
                self.output.reset(s.history);
                self.status = s.status;
                self.grid = s.grid.or(self.grid);
                self.pid = s.pid;
                self.exit_code = s.exit_code;
                self.exit_signal = s.exit_signal;
                self.error = s.error.map(str::to_owned);
            }
            Event::Output(data) => {
                self.output.append(data);
                if self.status == Status::Closed {
                    self.status = Status::Running;
                }
                self.error = None;
            }
            Event::Cleared => {
                self.output.clear();
                self.error = None;
            }
            Event::Exited { code, signal } => {
                self.status = Status::Exited;
                self.pid = None;
                self.exit_code = code;
                self.exit_signal = signal;
                self.error = None;
            }
            Event::Closed => {
                self.status = Status::Closed;
                self.pid = None;
                self.error = None;
            }
            Event::Error(message) => {
                self.status = Status::Error;
                self.pid = None;
                self.exit_code = None;
                self.exit_signal = None;
                self.error = Some(message.into());
            }
            Event::Activity { grid } => {
                self.grid = grid.or(self.grid);
            }
        }
        true
    }
}

/// Splits at the server's UTF-16 limit without splitting a Unicode scalar value.
pub fn write_chunks(mut data: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if data.is_empty() {
            return None;
        }
        let mut units = 0;
        let end = data
            .char_indices()
            .find_map(|(index, ch)| {
                units += ch.len_utf16();
                (units > MAX_WRITE_UNITS).then_some(index)
            })
            .unwrap_or(data.len());
        let (chunk, remaining) = data.split_at(end);
        data = remaining;
        Some(chunk)
    })
}

/// Binary writes carry one byte per UTF-16 code unit, with the RPC `binary` flag set.
pub fn binary_write_data(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    Acknowledged,
    NotDispatched,
    Uncertain,
}

/// A split-input transaction. The caller serializes it behind outstanding small writes and
/// holds subsequent input until it finishes. Never replay unacknowledged payload on reconnect.
pub struct InputBatch<'a> {
    target: TerminalTarget,
    epoch: u64,
    revision: u64,
    pid: Option<u32>,
    remaining: &'a str,
    bracketed: bool,
    opened: bool,
    in_flight: bool,
    recovery: bool,
}

impl<'a> InputBatch<'a> {
    fn new(session: &TerminalSession, data: &'a str) -> Self {
        let bracketed = data.starts_with(PASTE_START)
            && data.ends_with(PASTE_END)
            && data.encode_utf16().count() > MAX_WRITE_UNITS;
        Self {
            target: session.target.clone(),
            epoch: session.epoch,
            revision: session.output.revision,
            pid: session.pid,
            remaining: data,
            bracketed,
            opened: false,
            in_flight: false,
            recovery: false,
        }
    }

    pub fn next_write(&mut self, session: &TerminalSession) -> Option<&'a str> {
        if self.in_flight || self.target != session.target {
            return None;
        }
        if !self.recovery
            && (!session.can_write(&self.target)
                || self.epoch != session.epoch
                || self.revision != session.output.revision
                || self.pid != session.pid)
        {
            self.remaining = "";
            self.recovery = self.opened;
            self.opened = false;
        }
        if self.recovery {
            let current_pid = session.pid?;
            if self.pid.is_some_and(|pid| pid != current_pid) {
                self.recovery = false;
                return None;
            }
            if !session.can_write(&self.target) {
                return None;
            }
            self.in_flight = true;
            return Some(PASTE_END);
        }
        let chunk = write_chunks(self.remaining).next()?;
        self.remaining = &self.remaining[chunk.len()..];
        self.in_flight = true;
        Some(chunk)
    }

    pub fn complete(&mut self, outcome: WriteOutcome) {
        if !self.in_flight {
            return;
        }
        self.in_flight = false;
        if self.recovery {
            if outcome == WriteOutcome::Acknowledged {
                self.recovery = false;
            }
            return;
        }
        if outcome == WriteOutcome::Acknowledged {
            self.opened = self.bracketed && !self.remaining.is_empty();
        } else {
            self.recovery = self.bracketed && (self.opened || outcome == WriteOutcome::Uncertain);
            self.remaining = "";
            self.opened = false;
        }
    }

    pub fn is_finished(&self) -> bool {
        !self.in_flight && !self.recovery && self.remaining.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(environment: &str) -> TerminalTarget {
        TerminalTarget {
            environment_id: environment.into(),
            thread_id: "thread-1".into(),
            terminal_id: "term-1".into(),
        }
    }

    fn snapshot(history: &str, pid: u32) -> Snapshot<'_> {
        Snapshot {
            history,
            status: Status::Running,
            grid: Grid::new(80, 24),
            pid: Some(pid),
            exit_code: None,
            exit_signal: None,
            error: None,
        }
    }

    fn running_session() -> (TerminalTarget, TerminalSession, u64) {
        let target = target("local");
        let mut session = TerminalSession::new(target.clone());
        let epoch = session.subscribe(Access::Operate).unwrap().epoch;
        assert!(session.apply(&target, epoch, Event::Snapshot(snapshot("ready\r\n", 42))));
        (target, session, epoch)
    }

    #[test]
    fn ordered_incremental_output_then_reset_after_eviction() {
        let mut output = OutputBuffer::with_limit(12);
        output.append("abc");
        let (update, initial) = output.read(None);
        assert_eq!(update, OutputUpdate::Reset("abc".into()));
        output.append("日本");
        let (update, latest) = output.read(Some(initial));
        assert_eq!(update, OutputUpdate::Append("日本".into()));
        output.append("🙂xyz");
        assert_eq!(output.retained_bytes(), 10);
        assert_eq!(
            output.read(Some(latest)).0,
            OutputUpdate::Append("🙂xyz".into())
        );
        assert_eq!(
            output.read(Some(initial)).0,
            OutputUpdate::Reset("本🙂xyz".into())
        );
        assert_eq!(output.replay(), "本🙂xyz");
    }

    #[test]
    fn a_new_buffer_cannot_reuse_an_old_renderer_cursor() {
        let mut first = OutputBuffer::new();
        first.reset("old");
        let (_, cursor) = first.read(None);
        let mut second = OutputBuffer::new();
        second.reset("new data");
        assert_eq!(
            second.read(Some(cursor)).0,
            OutputUpdate::Reset("new data".into())
        );
    }

    #[test]
    fn trimmed_control_sequence_is_not_printed_on_replay_or_later_append() {
        let mut output = OutputBuffer::with_limit(8);
        output.append("\x1b]0;long title");
        let (update, cursor) = output.read(None);
        assert_eq!(update, OutputUpdate::Reset(String::new()));
        output.append("\x07ready");
        assert_eq!(output.replay(), "ready");
        assert_eq!(
            output.read(Some(cursor)).0,
            OutputUpdate::Append("ready".into())
        );
        output.reset("before\x1b[123456mOK");
        assert_eq!(output.replay(), "OK");
    }

    #[test]
    fn clear_preserves_mode_replay_and_bounds_repeated_erases() {
        let mut output = OutputBuffer::with_limit(32);
        output.append("\x1b[?2004hhello");
        let (_, cursor) = output.read(None);
        output.clear();
        assert_eq!(
            output.read(Some(cursor)).0,
            OutputUpdate::Append(CLEAR_SCREEN.into())
        );
        assert_eq!(output.replay(), format!("\x1b[?2004hhello{CLEAR_SCREEN}"));
        assert_eq!(output.text_since_clear(), "");
        output.append("new\r\n");
        assert_eq!(output.text_since_clear(), "new\r\n");
        for _ in 0..100 {
            output.clear();
        }
        assert!(output.retained_bytes() <= 32 + CLEAR_SCREEN.len());
    }

    #[test]
    fn byte_budget_and_unicode_boundaries() {
        let mut output = OutputBuffer::new();
        let large = "🙂".repeat(MAX_HISTORY_BYTES / 4 + 100);
        output.reset(&large);
        assert_eq!(output.retained_bytes(), MAX_HISTORY_BYTES);
        assert_eq!(output.replay(), "🙂".repeat(MAX_HISTORY_BYTES / 4));
        let mut tiny = OutputBuffer::with_limit(2);
        tiny.append("🙂é");
        assert_eq!(tiny.replay(), "é");
        tiny.append("\u{feff}");
        assert_eq!(tiny.replay(), "");
    }

    #[test]
    fn failed_restart_clears_previous_process_metadata() {
        let (target, mut session, epoch) = running_session();
        assert!(session.apply(
            &target,
            epoch,
            Event::Exited {
                code: Some(1),
                signal: Some(9),
            }
        ));
        assert!(session.apply(&target, epoch, Event::Error("restart failed")));
        assert_eq!(session.status, Status::Error);
        assert_eq!(session.pid, None);
        assert_eq!(session.exit_code, None);
        assert_eq!(session.exit_signal, None);
        assert!(!session.can_write(&target));

        assert!(session.apply(&target, epoch, Event::Restarted(snapshot("new", 43))));
        assert!(session.apply(&target, epoch, Event::Error("restart failed")));
        assert_eq!(session.pid, None);
        assert!(!session.can_write(&target));
    }

    #[test]
    fn attach_retry_scope_and_lifecycle() {
        let local = target("local");
        let remote = target("remote");
        let mut session = TerminalSession::new(local.clone());
        let first = session.subscribe(Access::Operate).unwrap();
        let retry = session.subscribe(Access::Operate).unwrap();
        assert!(!first.resume && !retry.resume);
        assert_eq!(retry.max_history_bytes, MAX_HISTORY_BYTES);
        assert!(!session.apply(&local, first.epoch, Event::Output("stale")));
        assert!(!session.apply(&remote, retry.epoch, Event::Output("wrong environment")));
        assert!(session.apply(&local, retry.epoch, Event::Snapshot(snapshot("first", 42))));
        assert!(session.can_write(&local));
        assert!(!session.can_write(&remote));
        let (_, cursor) = session.output.read(None);
        let reconnect = session.subscribe(Access::Operate).unwrap();
        assert!(reconnect.resume);
        assert!(!session.can_write(&local));
        assert!(session.apply(
            &local,
            reconnect.epoch,
            Event::Snapshot(snapshot("first second", 42))
        ));
        assert_eq!(
            session.output.read(Some(cursor)).0,
            OutputUpdate::Reset("first second".into())
        );
        session.apply(
            &local,
            reconnect.epoch,
            Event::Activity {
                grid: Grid::new(100, 40),
            },
        );
        assert_eq!(session.grid, Grid::new(100, 40));
        session.apply(
            &local,
            reconnect.epoch,
            Event::Exited {
                code: Some(0),
                signal: None,
            },
        );
        assert_eq!(session.status, Status::Exited);
        assert_eq!(session.exit_code, Some(0));
        assert!(!session.can_write(&local));
        let observe = session.subscribe(Access::Observe).unwrap();
        assert!(!observe.resume);
        assert!(session.apply(
            &local,
            observe.epoch,
            Event::Snapshot(snapshot("read only", 43))
        ));
        assert!(session.begin_input(&local, "a").is_none());
        assert!(session.subscribe(Access::None).is_none());
        assert!(session.output.replay().is_empty());
        assert!(!session.apply(&local, observe.epoch, Event::Output("late")));
    }

    #[test]
    fn fresh_session_rejects_events_from_its_predecessor() {
        let (target, _, old_epoch) = running_session();
        let mut session = TerminalSession::new(target.clone());
        let current = session.subscribe(Access::Operate).unwrap();
        assert!(!session.apply(&target, old_epoch, Event::Output("stale")));
        assert!(session.apply(&target, current.epoch, Event::Snapshot(snapshot("new", 43))));
        assert_eq!(session.output.replay(), "new");
    }

    #[test]
    fn scopes_grid_and_unicode_write_contract() {
        assert_eq!(Access::from_scopes(&[]), Access::None);
        assert_eq!(Access::from_scopes(&["terminal:read"]), Access::Observe);
        assert_eq!(Access::from_scopes(&["terminal:operate"]), Access::Operate);
        assert!(Grid::new(0, 80).is_none());
        assert!(Grid::new(80, 501).is_none());
        assert!(Grid::new(1000, 500).is_some());
        let data = format!("{}🙂日本\r\n", "a".repeat(MAX_WRITE_UNITS - 1));
        let chunks: Vec<_> = write_chunks(&data).collect();
        assert_eq!(chunks[0].len(), MAX_WRITE_UNITS - 1);
        assert_eq!(chunks[1], "🙂日本\r\n");
        assert!(
            chunks
                .iter()
                .all(|c| c.encode_utf16().count() <= MAX_WRITE_UNITS)
        );
        assert_eq!(chunks.concat(), data);
        assert_eq!(write_chunks("").count(), 0);
        assert_eq!(
            binary_write_data(&[0, 127, 128, 255])
                .encode_utf16()
                .collect::<Vec<_>>(),
            [0, 127, 128, 255]
        );
    }

    #[test]
    fn paste_round_trips_and_recovery_only_to_owning_process() {
        let (target, mut session, _) = running_session();
        let data = format!("{PASTE_START}{}{PASTE_END}", "p".repeat(140_000));
        let mut batch = session.begin_input(&target, &data).unwrap();
        assert_eq!(
            batch.next_write(&session).unwrap(),
            &data[..MAX_WRITE_UNITS]
        );
        assert_eq!(batch.next_write(&session), None);
        batch.complete(WriteOutcome::Acknowledged);
        assert_eq!(
            batch.next_write(&session).unwrap(),
            &data[MAX_WRITE_UNITS..2 * MAX_WRITE_UNITS]
        );
        batch.complete(WriteOutcome::Uncertain);
        let retry = session.subscribe(Access::Operate).unwrap();
        assert_eq!(batch.next_write(&session), None);
        session.apply(
            &target,
            retry.epoch,
            Event::Snapshot(snapshot("continued", 42)),
        );
        assert_eq!(batch.next_write(&session), Some(PASTE_END));
        batch.complete(WriteOutcome::Uncertain);
        assert_eq!(batch.next_write(&session), Some(PASTE_END));
        batch.complete(WriteOutcome::Acknowledged);
        assert!(batch.is_finished());

        let mut interrupted = session.begin_input(&target, &data).unwrap();
        interrupted.next_write(&session).unwrap();
        interrupted.complete(WriteOutcome::Acknowledged);
        session.apply(
            &target,
            retry.epoch,
            Event::Restarted(snapshot("new shell", 43)),
        );
        assert_eq!(interrupted.next_write(&session), None);
        assert!(interrupted.is_finished());
    }

    #[test]
    fn failed_first_dispatch_drops_payload_without_closing_unopened_paste() {
        let (target, session, _) = running_session();
        let data = format!("{PASTE_START}{}{PASTE_END}", "p".repeat(70_000));
        let mut batch = session.begin_input(&target, &data).unwrap();
        batch.next_write(&session).unwrap();
        batch.complete(WriteOutcome::NotDispatched);
        assert_eq!(batch.next_write(&session), None);
        assert!(batch.is_finished());
    }
}
