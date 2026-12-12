use std::time::Instant;

use lamzu_core::DeviceState;
use lamzu_ipc::{Cause, Change, DeviceInfo, Link, SetResult, Snapshot, StateChanged};

use super::RowKey;
use super::caps::{EffectiveCaps, effective};
use super::screen::{Inputs, Screen, build};
use super::state_ops::{apply_change, diff, inverse, key_of};
use super::write::{RowStates, UndoEntry, UndoStack, WriteFailure};
use crate::agent::AgentEvent;

/// Which full-window state to show (SPEC §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// "Starting lamzuctl agent…".
    Connecting,
    /// The agent could not be reached; error and Retry.
    Unreachable {
        /// Error line.
        reason: String,
    },
    /// The agent was quit on purpose (tray "Quit", `lamzuctl agent stop`);
    /// "Start agent" starts it again.
    Stopped,
    /// Protocol versions differ.
    Mismatch,
    /// Connected, no device ever seen.
    NoDevice,
    /// A device is present (or was): show the main screen. Its state may
    /// still be unknown (asleep since the agent started).
    Device,
}

/// A write to send to the agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    /// Write ID (echoed in `SetDone`).
    pub id: u64,
    /// Profile (`None` = active).
    pub profile: Option<u8>,
    /// The change.
    pub change: Change,
}

#[derive(Debug, Clone)]
enum Kind {
    User,
    Undo(UndoEntry),
    Redo(UndoEntry),
}

#[derive(Debug, Clone)]
struct Pending {
    id: u64,
    key: RowKey,
    profile: Option<u8>,
    change: Change,
    before: Option<Change>,
    kind: Kind,
}

/// The app's state, fed by [`AgentEvent`]s and user intents.
#[derive(Debug)]
pub struct ViewModel {
    phase: Phase,
    client_id: Option<u64>,
    agent_version: String,
    devices: Vec<DeviceInfo>,
    /// Last state the agent confirmed.
    snapshot: Option<Snapshot>,
    /// Writes in flight, applied on top of `snapshot` (optimistic).
    pending: Vec<Pending>,
    rows: RowStates,
    undo: UndoStack,
    next_id: u64,
}

impl Default for ViewModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewModel {
    /// Before the first agent event.
    pub fn new() -> Self {
        Self {
            phase: Phase::Connecting,
            client_id: None,
            agent_version: String::new(),
            devices: Vec::new(),
            snapshot: None,
            pending: Vec::new(),
            rows: RowStates::default(),
            undo: UndoStack::default(),
            next_id: 1,
        }
    }

    /// Full-window state.
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// The agent's version, once connected.
    pub fn agent_version(&self) -> &str {
        &self.agent_version
    }

    /// Link of the device on screen.
    pub fn link(&self) -> Option<Link> {
        self.snapshot.as_ref().map(|s| s.link)
    }

    /// The confirmed snapshot.
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// The state shown: confirmed plus writes in flight.
    pub fn displayed(&self) -> Option<DeviceState> {
        let mut state = self.snapshot.as_ref()?.state.clone()?;
        let max = self.caps_for(&state).caps.max_dpi;
        for p in &self.pending {
            apply_change(&mut state, p.profile, &p.change, max);
        }
        Some(state)
    }

    fn caps_for(&self, state: &DeviceState) -> EffectiveCaps {
        let id = self.snapshot.as_ref().map(|s| s.device.as_str());
        let info = self.devices.iter().find(|d| Some(d.id.as_str()) == id);
        effective(state, info)
    }

    /// Capabilities of the device on screen.
    pub fn caps(&self) -> Option<EffectiveCaps> {
        let state = self.snapshot.as_ref()?.state.as_ref()?;
        Some(self.caps_for(state))
    }

    /// Whether writes are possible now.
    pub fn can_write(&self) -> bool {
        self.phase == Phase::Device
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.link == Link::Connected && s.state.is_some())
    }

    /// The main screen at `now`, when there is a state to show.
    pub fn screen(&self, now: Instant) -> Option<Screen> {
        let state = self.displayed()?;
        let caps = self.caps_for(&state);
        Some(build(Inputs {
            state: &state,
            caps: &caps,
            link: self.link().unwrap_or(Link::Disconnected),
            rows: &self.rows,
            now,
            can_undo: self.undo.undo_len() > 0,
            can_redo: self.undo.redo_len() > 0,
        }))
    }

    /// When the screen next changes by itself (spinner, fade, highlight).
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        self.rows.next_deadline(now)
    }

    /// Undoable / redoable write counts.
    pub fn undo_depth(&self) -> (usize, usize) {
        (self.undo.undo_len(), self.undo.redo_len())
    }

    /// Whether a write is in flight.
    pub fn is_busy(&self) -> bool {
        !self.pending.is_empty()
    }

    // ------------------------------------------------------------------
    // Agent events
    // ------------------------------------------------------------------

    /// Apply an event from the agent thread.
    pub fn on_event(&mut self, event: AgentEvent, now: Instant) {
        match event {
            AgentEvent::Connecting => {
                if self.phase != Phase::Device && self.phase != Phase::NoDevice {
                    self.phase = Phase::Connecting;
                }
            }
            AgentEvent::Connected {
                hello,
                devices,
                snapshot,
            } => {
                self.client_id = Some(hello.client_id);
                self.agent_version = hello.agent_version;
                self.devices = devices;
                match snapshot {
                    Some(s) => self.take_snapshot(s, false, now),
                    None => {
                        self.snapshot = None;
                        self.reset_device();
                    }
                }
                self.update_phase();
            }
            AgentEvent::Unreachable { reason } => {
                self.phase = Phase::Unreachable { reason };
                self.fail_all_pending(now);
            }
            AgentEvent::Mismatch { .. } => {
                self.phase = Phase::Mismatch;
                self.fail_all_pending(now);
            }
            AgentEvent::Lost => {
                self.phase = Phase::Connecting;
                self.fail_all_pending(now);
            }
            AgentEvent::Stopped => {
                self.phase = Phase::Stopped;
                self.fail_all_pending(now);
            }
            AgentEvent::State(sc) => self.on_state_changed(sc, now),
            AgentEvent::Devices(devices) => {
                self.devices = devices;
                self.update_phase();
            }
            AgentEvent::Refreshed(Ok(s)) => self.take_snapshot(s, true, now),
            AgentEvent::Refreshed(Err(_)) => {}
            AgentEvent::SetDone { id, result } => self.on_set_done(id, result, now),
        }
    }

    /// Only called while connected.
    fn update_phase(&mut self) {
        self.phase = if self.snapshot.is_some() || !self.devices.is_empty() {
            Phase::Device
        } else {
            Phase::NoDevice
        };
    }

    fn reset_device(&mut self) {
        self.pending.clear();
        self.rows.clear();
        self.undo.clear();
    }

    /// Store a new confirmed snapshot; highlight rows that changed when the
    /// change came from outside this app.
    fn take_snapshot(&mut self, new: Snapshot, external: bool, now: Instant) {
        let same_device = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.device == new.device);
        if !same_device {
            self.reset_device();
        }
        if external
            && let (Some(old), Some(new_state)) = (
                self.snapshot.as_ref().and_then(|s| s.state.as_ref()),
                new.state.as_ref(),
            )
        {
            for key in diff(old, new_state) {
                self.rows.highlight(key, now);
            }
        }
        // Keep the last-known values if a snapshot comes without them.
        let mut new = new;
        if new.state.is_none() && same_device {
            new.state = self.snapshot.as_mut().and_then(|s| s.state.take());
        }
        self.snapshot = Some(new);
        self.update_phase();
    }

    fn on_state_changed(&mut self, sc: StateChanged, now: Instant) {
        let ours = sc.cause == Cause::Write
            && sc.origin_client.is_some()
            && sc.origin_client == self.client_id;
        self.take_snapshot(sc.snapshot, !ours, now);
    }

    fn on_set_done(&mut self, id: u64, result: Result<SetResult, WriteFailure>, now: Instant) {
        let Some(ix) = self.pending.iter().position(|p| p.id == id) else {
            return;
        };
        let p = self.pending.remove(ix);
        match result {
            Ok(r) => {
                let applied = r.applied.clone().unwrap_or_else(|| p.change.clone());
                let note =
                    (applied != p.change).then(|| "The mouse adjusted this value.".to_string());
                if r.snapshot.state.is_some() {
                    // Our own write: no highlight.
                    self.take_snapshot(r.snapshot, false, now);
                }
                self.rows.finish(p.key, p.id, Ok(note), now);
                let entry = p.before.map(|before| UndoEntry {
                    profile: p.profile,
                    before,
                    after: applied,
                });
                match (p.kind, entry) {
                    (Kind::User, Some(e)) => self.undo.push_new(e),
                    (Kind::Undo(e), _) => self.undo.undone(e),
                    (Kind::Redo(e), _) => self.undo.redone(e),
                    (Kind::User, None) => {}
                }
            }
            Err(f) => {
                self.rows.finish(p.key, p.id, Err(f.reason), now);
                match p.kind {
                    Kind::Undo(e) => self.undo.undo_failed(e),
                    Kind::Redo(e) => self.undo.redo_failed(e),
                    Kind::User => {}
                }
            }
        }
    }

    fn fail_all_pending(&mut self, now: Instant) {
        for p in std::mem::take(&mut self.pending) {
            self.rows.finish(
                p.key,
                p.id,
                Err("Lost the connection to the lamzuctl agent.".into()),
                now,
            );
            match p.kind {
                Kind::Undo(e) => self.undo.undo_failed(e),
                Kind::Redo(e) => self.undo.redo_failed(e),
                Kind::User => {}
            }
        }
    }

    // ------------------------------------------------------------------
    // User intents
    // ------------------------------------------------------------------

    fn start(
        &mut self,
        change: Change,
        profile: Option<u8>,
        kind: Kind,
        now: Instant,
    ) -> Option<Outgoing> {
        if !self.can_write() {
            return None;
        }
        let state = self.displayed()?;
        let before = inverse(&state, profile, &change);
        if matches!(kind, Kind::User) && before.as_ref() == Some(&change) {
            // Already the value: nothing to write.
            return None;
        }
        self.rows.clear_failures();
        let id = self.next_id;
        self.next_id += 1;
        let key = key_of(&change);
        self.rows.start(key, id, now);
        self.pending.push(Pending {
            id,
            key,
            profile,
            change: change.clone(),
            before,
            kind,
        });
        Some(Outgoing {
            id,
            profile,
            change,
        })
    }

    /// The user changed something on the active profile (or switched
    /// profile). Returns the write to send, or `None` when nothing needs
    /// writing or writing is not possible now.
    pub fn request(&mut self, change: Change, now: Instant) -> Option<Outgoing> {
        let profile = match change {
            Change::ActiveProfile(_) => None,
            Change::Setting(_) => Some(self.displayed()?.active_profile),
        };
        self.start(change, profile, Kind::User, now)
    }

    /// Undo the last confirmed write.
    pub fn undo(&mut self, now: Instant) -> Option<Outgoing> {
        if !self.can_write() {
            return None;
        }
        let e = self.undo.pop_undo()?;
        let out = self.start(e.before.clone(), e.profile, Kind::Undo(e.clone()), now);
        if out.is_none() {
            self.undo.undo_failed(e);
        }
        out
    }

    /// Redo the last undone write.
    pub fn redo(&mut self, now: Instant) -> Option<Outgoing> {
        if !self.can_write() {
            return None;
        }
        let e = self.undo.pop_redo()?;
        let out = self.start(e.after.clone(), e.profile, Kind::Redo(e.clone()), now);
        if out.is_none() {
            self.undo.redo_failed(e);
        }
        out
    }

    /// Dismiss failure lines (any interaction).
    pub fn touch(&mut self) {
        self.rows.clear_failures();
    }
}
