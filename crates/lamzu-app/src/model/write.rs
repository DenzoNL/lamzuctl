//! Per-row write feedback (SPEC §7.1) and the undo stack.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use lamzu_ipc::{Change, ClientError, ErrorCode};

use super::RowKey;

/// The spinner appears only when a write takes longer than this.
pub const SPINNER_DELAY: Duration = Duration::from_millis(150);
/// How long the "confirmed" check stays (it fades out over this time).
pub const CONFIRMED_FOR: Duration = Duration::from_millis(1200);
/// How long an external change stays highlighted.
pub const HIGHLIGHT_FOR: Duration = Duration::from_millis(1000);

/// Why a write failed, as shown under the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteFailure {
    /// The agent's stable error code, when it answered.
    pub code: Option<ErrorCode>,
    /// One line for the user.
    pub reason: String,
}

impl WriteFailure {
    /// Turn a client error into one line of copy.
    pub fn from_client(e: &ClientError) -> Self {
        let code = match e {
            ClientError::Rpc(rpc) => Some(rpc.kind()),
            _ => None,
        };
        let reason = match e {
            ClientError::Rpc(rpc) => match rpc.kind() {
                ErrorCode::Asleep => "The mouse is asleep. Move it, then try again.".into(),
                ErrorCode::Disconnected | ErrorCode::NotFound => {
                    "The mouse is not connected.".into()
                }
                ErrorCode::Blocked => rpc
                    .data
                    .as_ref()
                    .and_then(|d| d.reason.clone())
                    .unwrap_or_else(|| rpc.message.clone()),
                ErrorCode::NotApplied => "The mouse did not keep this value.".into(),
                ErrorCode::Busy => "Another program is using the mouse. Try again.".into(),
                ErrorCode::Unsupported => "This model does not support that.".into(),
                _ => capitalize(&rpc.message),
            },
            ClientError::Timeout => "The agent did not answer in time.".into(),
            ClientError::Closed | ClientError::NotRunning(_) | ClientError::Io(_) => {
                "Lost the connection to the lamzuctl agent.".into()
            }
            other => capitalize(&other.to_string()),
        };
        Self { code, reason }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => {
            let mut out: String = f.to_uppercase().collect();
            out.push_str(c.as_str());
            if !out.ends_with('.') {
                out.push('.');
            }
            out
        }
        None => String::new(),
    }
}

/// What a row shows right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowStatus {
    /// Nothing.
    Idle,
    /// A write is in flight; `spinner` once it took longer than
    /// [`SPINNER_DELAY`].
    Writing {
        /// Show the 12 px spinner.
        spinner: bool,
    },
    /// Read back and confirmed; the check fades out.
    Confirmed {
        /// Identifies this confirmation (restart the fade per write).
        id: u64,
        /// Set when the device stored a different value than requested.
        note: Option<String>,
    },
    /// The write failed and the value reverted.
    Failed {
        /// One line under the row.
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum Phase {
    Writing { since: Instant },
    Confirmed { at: Instant, note: Option<String> },
    Failed { reason: String },
}

#[derive(Debug, Clone)]
pub(crate) struct RowState {
    /// ID of the latest write on this row.
    pub id: u64,
    pub phase: Phase,
}

/// Per-row write states and external-change highlights.
#[derive(Debug, Default)]
pub struct RowStates {
    rows: HashMap<RowKey, RowState>,
    highlights: HashMap<RowKey, Instant>,
}

impl RowStates {
    /// A write `id` on `key` started.
    pub fn start(&mut self, key: RowKey, id: u64, now: Instant) {
        self.highlights.remove(&key);
        self.rows.insert(
            key,
            RowState {
                id,
                phase: Phase::Writing { since: now },
            },
        );
    }

    /// Write `id` finished. A result for an older write on the same row
    /// (superseded by a newer one) is ignored.
    pub fn finish(
        &mut self,
        key: RowKey,
        id: u64,
        outcome: Result<Option<String>, String>,
        now: Instant,
    ) {
        let Some(row) = self.rows.get_mut(&key) else {
            return;
        };
        if row.id != id {
            return;
        }
        row.phase = match outcome {
            Ok(note) => Phase::Confirmed { at: now, note },
            Err(reason) => Phase::Failed { reason },
        };
    }

    /// Any interaction clears failure lines ("until the next interaction").
    pub fn clear_failures(&mut self) {
        self.rows
            .retain(|_, r| !matches!(r.phase, Phase::Failed { .. }));
    }

    /// Highlight `key` after an external change (unless it is being
    /// written right now).
    pub fn highlight(&mut self, key: RowKey, now: Instant) {
        if self.is_writing(key) {
            return;
        }
        self.highlights.insert(key, now);
    }

    /// Whether a write on `key` is in flight.
    pub fn is_writing(&self, key: RowKey) -> bool {
        self.rows
            .get(&key)
            .is_some_and(|r| matches!(r.phase, Phase::Writing { .. }))
    }

    /// Whether `key` is highlighted at `now`.
    pub fn is_highlighted(&self, key: RowKey, now: Instant) -> bool {
        self.highlights
            .get(&key)
            .is_some_and(|t| now.duration_since(*t) < HIGHLIGHT_FOR)
    }

    /// The status of `key` at `now`.
    pub fn status(&self, key: RowKey, now: Instant) -> RowStatus {
        let Some(row) = self.rows.get(&key) else {
            return RowStatus::Idle;
        };
        match &row.phase {
            Phase::Writing { since } => RowStatus::Writing {
                spinner: now.duration_since(*since) >= SPINNER_DELAY,
            },
            Phase::Confirmed { at, note } if now.duration_since(*at) < CONFIRMED_FOR => {
                RowStatus::Confirmed {
                    id: row.id,
                    note: note.clone(),
                }
            }
            Phase::Confirmed { .. } => RowStatus::Idle,
            Phase::Failed { reason } => RowStatus::Failed {
                reason: reason.clone(),
            },
        }
    }

    /// The next moment a status or highlight changes by itself (to
    /// schedule a re-render), if any.
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let rows = self.rows.values().filter_map(|r| match r.phase {
            Phase::Writing { since } => Some(since + SPINNER_DELAY),
            Phase::Confirmed { at, .. } => Some(at + CONFIRMED_FOR),
            Phase::Failed { .. } => None,
        });
        let highlights = self.highlights.values().map(|t| *t + HIGHLIGHT_FOR);
        rows.chain(highlights).filter(|t| *t > now).min()
    }

    /// Forget everything (device changed).
    pub fn clear(&mut self) {
        self.rows.clear();
        self.highlights.clear();
    }
}

/// One confirmed write, undoable.
#[derive(Debug, Clone, PartialEq)]
pub struct UndoEntry {
    /// Profile it was written to (`None` for a profile switch).
    pub profile: Option<u8>,
    /// The value before.
    pub before: Change,
    /// The value the device confirmed.
    pub after: Change,
}

/// Session undo/redo stacks of confirmed writes (SPEC §7.1.5).
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
}

/// Cap on remembered writes.
const UNDO_LIMIT: usize = 200;

impl UndoStack {
    /// A new user write was confirmed: push it, and drop the redo branch.
    pub fn push_new(&mut self, entry: UndoEntry) {
        self.redo.clear();
        self.push_undo(entry);
    }

    fn push_undo(&mut self, entry: UndoEntry) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(entry);
    }

    /// Take the entry to undo.
    pub fn pop_undo(&mut self) -> Option<UndoEntry> {
        self.undo.pop()
    }

    /// Take the entry to redo.
    pub fn pop_redo(&mut self) -> Option<UndoEntry> {
        self.redo.pop()
    }

    /// An undo was confirmed: it can be redone.
    pub fn undone(&mut self, entry: UndoEntry) {
        self.redo.push(entry);
    }

    /// A redo was confirmed: it can be undone again.
    pub fn redone(&mut self, entry: UndoEntry) {
        self.push_undo(entry);
    }

    /// An undo failed: put it back.
    pub fn undo_failed(&mut self, entry: UndoEntry) {
        self.push_undo(entry);
    }

    /// A redo failed: put it back.
    pub fn redo_failed(&mut self, entry: UndoEntry) {
        self.redo.push(entry);
    }

    /// Number of undoable writes.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Number of redoable writes.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Forget everything (device changed).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lamzu_core::Setting;

    #[test]
    fn write_state_machine() {
        let t0 = Instant::now();
        let mut rows = RowStates::default();
        let k = RowKey::Polling;
        assert_eq!(rows.status(k, t0), RowStatus::Idle);
        rows.start(k, 1, t0);
        assert_eq!(rows.status(k, t0), RowStatus::Writing { spinner: false });
        assert_eq!(rows.next_deadline(t0), Some(t0 + SPINNER_DELAY));
        let t1 = t0 + Duration::from_millis(200);
        assert_eq!(rows.status(k, t1), RowStatus::Writing { spinner: true });
        rows.finish(k, 1, Ok(None), t1);
        assert_eq!(
            rows.status(k, t1),
            RowStatus::Confirmed { id: 1, note: None }
        );
        assert_eq!(rows.next_deadline(t1), Some(t1 + CONFIRMED_FOR));
        assert_eq!(rows.status(k, t1 + CONFIRMED_FOR), RowStatus::Idle);

        rows.start(k, 2, t1);
        rows.finish(k, 2, Err("nope".into()), t1);
        assert_eq!(
            rows.status(k, t1 + Duration::from_secs(60)),
            RowStatus::Failed {
                reason: "nope".into()
            }
        );
        rows.clear_failures();
        assert_eq!(rows.status(k, t1), RowStatus::Idle);
    }

    #[test]
    fn superseded_results_are_ignored() {
        let t = Instant::now();
        let mut rows = RowStates::default();
        rows.start(RowKey::Debounce, 1, t);
        rows.start(RowKey::Debounce, 2, t);
        rows.finish(RowKey::Debounce, 1, Err("old".into()), t);
        assert!(rows.is_writing(RowKey::Debounce));
    }

    #[test]
    fn highlights_expire_and_skip_rows_being_written() {
        let t = Instant::now();
        let mut rows = RowStates::default();
        rows.highlight(RowKey::Stage(2), t);
        assert!(rows.is_highlighted(RowKey::Stage(2), t));
        assert!(!rows.is_highlighted(RowKey::Stage(2), t + HIGHLIGHT_FOR));
        rows.start(RowKey::Sleep, 1, t);
        rows.highlight(RowKey::Sleep, t);
        assert!(!rows.is_highlighted(RowKey::Sleep, t));
    }

    fn entry(n: u16) -> UndoEntry {
        UndoEntry {
            profile: Some(1),
            before: Change::Setting(Setting::PollingRate(1000)),
            after: Change::Setting(Setting::PollingRate(n)),
        }
    }

    #[test]
    fn undo_redo_stack() {
        let mut s = UndoStack::default();
        s.push_new(entry(2000));
        s.push_new(entry(4000));
        let e = s.pop_undo().unwrap();
        assert_eq!(e, entry(4000));
        s.undone(e);
        assert_eq!((s.undo_len(), s.redo_len()), (1, 1));
        let r = s.pop_redo().unwrap();
        s.redone(r);
        assert_eq!((s.undo_len(), s.redo_len()), (2, 0));
        let e = s.pop_undo().unwrap();
        s.undone(e);
        // A new write drops the redo branch.
        s.push_new(entry(8000));
        assert_eq!((s.undo_len(), s.redo_len()), (2, 0));
        let e = s.pop_undo().unwrap();
        s.undo_failed(e.clone());
        assert_eq!(s.pop_undo(), Some(e));
    }

    #[test]
    fn failure_copy() {
        let e = ClientError::Rpc(lamzu_ipc::RpcError::new(ErrorCode::Asleep, "x"));
        let f = WriteFailure::from_client(&e);
        assert_eq!(f.code, Some(ErrorCode::Asleep));
        assert!(f.reason.contains("asleep"));
        let f = WriteFailure::from_client(&ClientError::Timeout);
        assert_eq!(f.code, None);
    }
}
