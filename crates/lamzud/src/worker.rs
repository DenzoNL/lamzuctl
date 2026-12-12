//! The device worker: the only thread that touches the command channel
//! (`DeviceController` is not `Sync`), plus the event thread per device.
//!
//! Scheduling (SPEC §4.3, as amended by E1/E2):
//! - Event-driven first: DPI, battery, LOD, polling and performance events
//!   patch the cached state; `04 06 00` marks the mouse asleep; `04 06 01`
//!   and "profile changed" trigger a full re-read; losing the event
//!   interface means the device is gone.
//! - Settling (PROTOCOL.md §3.3): a profile switch from the host makes the
//!   mouse re-link its radio, answering 0xA0 for up to ~1 s and then
//!   sending `04 06 01` + `04 A5`, sometimes twice. The controller rides
//!   out the 0xA0 (its settle window, which the event thread also extends
//!   on every link-up), a `04 06 00` inside the window is confirmed by a
//!   re-read instead of believed, and re-read triggers (link-up, profile
//!   changed, 0xA5) are coalesced into one re-read once they stop
//!   arriving. Link-ups provoked by our own profile write cause no
//!   re-read beyond that one.
//! - Awake: a health read (battery + active profile) every 120 s.
//! - Asleep: nothing, except a probe every 120 s in case an event was
//!   missed.
//! - Some subscriber visible: a full snapshot every 10 s.
//! - No device: re-enumerate every 5 s.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use lamzu_core::{
    DeviceController, DeviceEvent, DeviceState, Error, EventEffect, LINK_UP_SETTLE, SettingEffect,
    SettleHandle, Transport,
};
use lamzu_ipc::{Cause, Change, DeviceInfo, Link, RpcError, SetResult, Snapshot};

use crate::backend::Backend;
use crate::hub::Hub;

/// Poll intervals.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// Health read while awake.
    pub health: Duration,
    /// Full snapshot while a subscriber is visible.
    pub visible: Duration,
    /// Probe while asleep.
    pub asleep_probe: Duration,
    /// Re-enumeration while no device is present.
    pub discovery: Duration,
    /// Re-read triggers (link-up, profile changed, 0xA5) closer together
    /// than this are coalesced into one re-read, done this long after the
    /// last of them.
    pub reread_coalesce: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            health: Duration::from_secs(120),
            visible: Duration::from_secs(10),
            asleep_probe: Duration::from_secs(120),
            discovery: Duration::from_secs(5),
            reread_coalesce: Duration::from_secs(1),
        }
    }
}

/// Reply channel of a request to the worker.
pub type Reply<T> = Sender<Result<T, RpcError>>;

/// Messages to the worker.
pub enum WorkerMsg {
    /// Write a change. `origin` is the IPC client ID (`None` = tray).
    Set {
        /// Profile to write (default: active).
        profile: Option<u8>,
        /// What to write.
        change: Change,
        /// Writer's client ID.
        origin: Option<u64>,
        /// Where to send the result (`None`: fire and forget).
        reply: Option<Reply<SetResult>>,
    },
    /// Full re-read.
    Refresh(Reply<Snapshot>),
    /// A push event from the event thread of device generation `gen`.
    Event(u64, DeviceEvent),
    /// The event thread of generation `gen` lost its device.
    EventsLost(u64),
    /// Some subscriber's visibility changed.
    VisibilityChanged,
    /// Stop the worker.
    Shutdown,
}

struct Dev<C: Transport> {
    info: DeviceInfo,
    ctl: DeviceController<C>,
    link: Link,
    state: Option<DeviceState>,
    /// Device generation: events from older event threads are ignored.
    generation: u64,
    stop_events: Arc<AtomicBool>,
    next_health: Instant,
    next_visible: Instant,
    next_probe: Instant,
    /// When the last successful full read finished.
    last_full_read: Instant,
    /// The controller's settle window (shared with the event thread).
    settle: SettleHandle,
    /// A coalesced re-read waiting for its triggers to stop.
    reread: Option<PendingReread>,
    /// Until when link-ups are the re-link our own profile write provoked.
    own_switch_until: Option<Instant>,
}

impl<C: Transport> Dev<C> {
    /// Whether the mouse may still be re-linking after a profile switch or
    /// a link-up: 0xA0 and `04 06 00` do not mean "asleep" yet.
    fn settling(&self) -> bool {
        self.settle.is_settling() || self.own_switch_until.is_some_and(|t| Instant::now() < t)
    }
}

/// A full re-read, deferred until re-read triggers stop arriving.
struct PendingReread {
    due: Instant,
    /// When the first trigger arrived (caps how far later ones defer it).
    first: Instant,
    cause: Cause,
    origin: Option<u64>,
}

/// A link-up this soon after a full read does not trigger another one.
const LINK_UP_DEDUP: Duration = Duration::from_secs(3);

/// Further triggers push a pending re-read back by at most this much in
/// total, so a chatty device cannot starve it.
const REREAD_MAX_DEFER: Duration = Duration::from_secs(3);

/// After our own profile write, link-ups for this long are the re-link it
/// provoked (seen on hardware up to 3.7 s later): they get no re-read
/// beyond the one the write schedules.
const OWN_SWITCH_RELINK: Duration = Duration::from_secs(6);

/// How long one event read blocks. Events wake the read at once; the
/// timeout only bounds how long an event thread outlives its device after
/// the worker dropped it (it then sees `stop`), which only happens when
/// the device is gone or the agent quits. It was 1 s, the agent's only
/// wakeup more often than the SPEC §4.3 polls (docs/FOOTPRINT.md).
const EVENT_READ_TIMEOUT_MS: i32 = 30_000;

impl<C: Transport> Drop for Dev<C> {
    fn drop(&mut self) {
        self.stop_events.store(true, Ordering::Relaxed);
    }
}

/// Errors after which the device is treated as gone.
fn is_gone(e: &Error) -> bool {
    matches!(e, Error::Hid(_) | Error::Disconnected | Error::NotFound)
}

pub(crate) struct Worker<B: Backend> {
    backend: B,
    rx: Receiver<WorkerMsg>,
    tx: Sender<WorkerMsg>,
    hub: Arc<Hub>,
    timings: Timings,
    dev: Option<Dev<B::Cmd>>,
    generation: u64,
    next_discovery: Instant,
    /// Last state of a device that went away (served as `disconnected`).
    last_seen: Option<Snapshot>,
}

impl<B: Backend> Worker<B> {
    pub(crate) fn new(
        backend: B,
        rx: Receiver<WorkerMsg>,
        tx: Sender<WorkerMsg>,
        hub: Arc<Hub>,
        timings: Timings,
    ) -> Self {
        Self {
            backend,
            rx,
            tx,
            hub,
            timings,
            dev: None,
            generation: 0,
            next_discovery: Instant::now(),
            last_seen: None,
        }
    }

    pub(crate) fn run(mut self) {
        loop {
            let now = Instant::now();
            if self.dev.is_none() && now >= self.next_discovery {
                self.discover();
                self.next_discovery = Instant::now() + self.timings.discovery;
            }
            if let Some(dev) = self.dev.as_ref() {
                let due = self.next_deadline(dev);
                if Instant::now() >= due {
                    self.on_timer();
                    continue;
                }
            }
            let deadline = match &self.dev {
                Some(dev) => self.next_deadline(dev),
                None => self.next_discovery,
            };
            let wait = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(wait) {
                Ok(WorkerMsg::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        log::info!("device worker stopped");
    }

    fn next_deadline(&self, dev: &Dev<B::Cmd>) -> Instant {
        let poll = match dev.link {
            Link::Connected if self.hub.any_visible() => dev.next_health.min(dev.next_visible),
            Link::Connected => dev.next_health,
            Link::Asleep | Link::Disconnected => dev.next_probe,
        };
        dev.reread.as_ref().map_or(poll, |r| poll.min(r.due))
    }

    // ------------------------------------------------------------------
    // Discovery
    // ------------------------------------------------------------------

    fn discover(&mut self) {
        let opened = match self.backend.open() {
            Ok(Some(o)) => o,
            Ok(None) => return,
            Err(e) => {
                log::debug!("discovery: {e}");
                return;
            }
        };
        self.generation += 1;
        let generation = self.generation;
        log::info!(
            "device found: {} ({})",
            opened.info.model.as_deref().unwrap_or("unknown model"),
            opened.info.id
        );
        let stop = Arc::new(AtomicBool::new(false));
        let settle = opened.controller.settle_handle();
        if let Some(events) = opened.events {
            spawn_event_thread(
                events,
                generation,
                self.tx.clone(),
                stop.clone(),
                settle.clone(),
            );
        }
        let now = Instant::now();
        // Keep the last known values if the same device comes back.
        let state = self
            .last_seen
            .take()
            .filter(|s| s.device == opened.info.id)
            .and_then(|s| s.state);
        self.dev = Some(Dev {
            info: opened.info.clone(),
            ctl: opened.controller,
            // Not known until the first read, which then always publishes.
            link: Link::Disconnected,
            state,
            generation,
            stop_events: stop,
            next_health: now + self.timings.health,
            next_visible: now + self.timings.visible,
            next_probe: now + self.timings.asleep_probe,
            // Only consulted once the link is known to be up.
            last_full_read: now,
            settle,
            reread: None,
            own_switch_until: None,
        });
        self.hub.publish_devices(vec![opened.info]);
        let _ = self.full_read(Cause::Poll, None);
    }

    fn lose_device(&mut self, why: &str) {
        let Some(dev) = self.dev.take() else { return };
        log::info!("device lost: {why}");
        let snapshot = Snapshot {
            device: dev.info.id.clone(),
            link: Link::Disconnected,
            state: dev.state.clone(),
        };
        self.last_seen = Some(snapshot.clone());
        self.hub.publish_devices(Vec::new());
        self.hub.publish_state(snapshot, Cause::Event, None);
        self.next_discovery = Instant::now() + self.timings.discovery;
    }

    // ------------------------------------------------------------------
    // Reads
    // ------------------------------------------------------------------

    fn snapshot(dev: &Dev<B::Cmd>) -> Snapshot {
        Snapshot {
            device: dev.info.id.clone(),
            link: dev.link,
            state: dev.state.clone(),
        }
    }

    fn publish(&self, cause: Cause, origin: Option<u64>) {
        if let Some(dev) = &self.dev {
            self.hub.publish_state(Self::snapshot(dev), cause, origin);
        }
    }

    /// Handle an error from a device read/write. Returns the IPC error.
    fn on_error(&mut self, e: Error) -> RpcError {
        let rpc = RpcError::from(&e);
        match e {
            Error::MouseAsleep => self.mark_asleep(),
            ref e if is_gone(e) => self.lose_device(&e.to_string()),
            // Rejected before anything was sent: the caller's problem.
            Error::InvalidArgument(_) | Error::Blocked(_) | Error::Unsupported(_) => {}
            e => log::warn!("device error: {e}"),
        }
        rpc
    }

    fn mark_asleep(&mut self) {
        if let Some(dev) = &mut self.dev
            && dev.link != Link::Asleep
        {
            log::info!("mouse asleep");
            dev.link = Link::Asleep;
            dev.next_probe = Instant::now() + self.timings.asleep_probe;
            self.publish(Cause::Event, None);
        }
    }

    /// Full re-read; publishes the result. Returns the snapshot or error.
    fn full_read(&mut self, cause: Cause, origin: Option<u64>) -> Result<Snapshot, RpcError> {
        let Some(dev) = &mut self.dev else {
            return Err(RpcError::from(Error::NotFound));
        };
        let started = Instant::now();
        match dev.ctl.read_state() {
            Ok(state) => {
                log::debug!("full read in {:?}", started.elapsed());
                let changed = dev.state.as_ref() != Some(&state) || dev.link != Link::Connected;
                dev.state = Some(state);
                dev.last_full_read = Instant::now();
                dev.link = Link::Connected;
                let now = Instant::now();
                dev.next_health = now + self.timings.health;
                dev.next_visible = now + self.timings.visible;
                let snapshot = Self::snapshot(dev);
                if changed || cause != Cause::Poll {
                    self.hub.publish_state(snapshot.clone(), cause, origin);
                }
                Ok(snapshot)
            }
            Err(e) => Err(self.on_error(e)),
        }
    }

    /// Schedule a full re-read once triggers stop arriving: the first
    /// trigger schedules it [`Timings::reread_coalesce`] ahead, later ones
    /// push it back (up to [`REREAD_MAX_DEFER`] after the first).
    fn schedule_reread(&mut self, cause: Cause, origin: Option<u64>) {
        let coalesce = self.timings.reread_coalesce;
        let Some(dev) = &mut self.dev else { return };
        let now = Instant::now();
        match &mut dev.reread {
            Some(r) => {
                r.due = r.due.max((now + coalesce).min(r.first + REREAD_MAX_DEFER));
                if cause == Cause::Write {
                    r.cause = cause;
                    r.origin = origin;
                }
                log::debug!("re-read trigger coalesced");
            }
            None => {
                dev.reread = Some(PendingReread {
                    due: now + coalesce,
                    first: now,
                    cause,
                    origin,
                });
            }
        }
    }

    fn on_timer(&mut self) {
        let Some(dev) = &mut self.dev else { return };
        let now = Instant::now();
        if let Some(r) = dev.reread.take_if(|r| now >= r.due) {
            log::debug!("re-reading after re-read triggers settled");
            let _ = self.full_read(r.cause, r.origin);
            return;
        }
        match dev.link {
            Link::Asleep | Link::Disconnected => {
                dev.next_probe = now + self.timings.asleep_probe;
                match dev.ctl.is_mouse_responding() {
                    Ok(true) => {
                        log::info!("probe: mouse is awake");
                        let _ = self.full_read(Cause::Poll, None);
                    }
                    Ok(false) => log::debug!("probe: still asleep"),
                    Err(e) => {
                        self.on_error(e);
                    }
                }
            }
            Link::Connected => {
                // Reschedule first so a failing read cannot spin.
                if self.hub.any_visible() && now >= dev.next_visible {
                    dev.next_visible = now + self.timings.visible;
                    dev.next_health = now + self.timings.health;
                    let _ = self.full_read(Cause::Poll, None);
                } else if now >= dev.next_health {
                    dev.next_health = now + self.timings.health;
                    self.health_check();
                }
            }
        }
    }

    /// Battery and active profile; a full read if the profile moved.
    fn health_check(&mut self) {
        let Some(dev) = &mut self.dev else { return };
        let result = dev
            .ctl
            .get_profile()
            .and_then(|p| Ok((p, dev.ctl.get_battery()?)));
        match result {
            Ok((profile, battery)) => match &mut dev.state {
                Some(state) if state.active_profile == profile => {
                    if state.battery != battery {
                        state.battery = battery;
                        self.publish(Cause::Poll, None);
                    }
                }
                _ => {
                    let _ = self.full_read(Cause::Poll, None);
                }
            },
            Err(e) => {
                self.on_error(e);
            }
        }
    }

    // ------------------------------------------------------------------
    // Messages
    // ------------------------------------------------------------------

    fn handle(&mut self, msg: WorkerMsg) {
        match msg {
            WorkerMsg::Set {
                profile,
                change,
                origin,
                reply,
            } => {
                let result = self.set(profile, change, origin);
                if let Err(e) = &result {
                    log::info!("set failed: {e}");
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            WorkerMsg::Refresh(reply) => {
                let _ = reply.send(self.full_read(Cause::Poll, None));
            }
            WorkerMsg::Event(generation, event) => self.on_event(generation, event),
            WorkerMsg::EventsLost(generation) => {
                if self
                    .dev
                    .as_ref()
                    .is_some_and(|d| d.generation == generation)
                {
                    self.lose_device("event interface closed");
                }
            }
            WorkerMsg::VisibilityChanged => {
                if let Some(dev) = &mut self.dev
                    && self.hub.any_visible()
                {
                    // Give a client that just became visible fresh data.
                    dev.next_visible = Instant::now();
                }
            }
            WorkerMsg::Shutdown => {}
        }
    }

    fn on_event(&mut self, generation: u64, event: DeviceEvent) {
        let Some(dev) = &mut self.dev else { return };
        if dev.generation != generation {
            return;
        }
        log::debug!("event: {event:?}");
        let is_identity = matches!(event, DeviceEvent::LinkIdentity { .. });
        let effect = match &mut dev.state {
            Some(state) => state.apply_event(&event),
            // Nothing to patch yet: any sign of life means "read".
            None => match event {
                DeviceEvent::Link { connected: false } => EventEffect::LinkDown,
                DeviceEvent::LinkIdentity { .. } | DeviceEvent::Unknown { .. } => {
                    EventEffect::Unchanged
                }
                _ => EventEffect::LinkUp,
            },
        };
        match effect {
            EventEffect::Updated => {
                if dev.link != Link::Connected {
                    // Events only come from an awake mouse.
                    dev.link = Link::Connected;
                }
                self.publish(Cause::Event, None);
            }
            // `04 A5` comes with a link-up: it defers a pending re-read
            // but does not start one.
            EventEffect::Unchanged if is_identity && dev.reread.is_some() => {
                self.schedule_reread(Cause::Event, None);
            }
            EventEffect::Unchanged => {}
            // Re-linking after a profile switch, not asleep: let a re-read
            // (which rides out the settle window) decide.
            EventEffect::LinkDown if dev.settling() => {
                log::debug!("link-down while settling: confirming with a re-read");
                self.schedule_reread(Cause::Event, None);
            }
            EventEffect::LinkDown => self.mark_asleep(),
            EventEffect::LinkUp | EventEffect::Reread if dev.reread.is_some() => {
                self.schedule_reread(Cause::Event, None);
            }
            // The Maya X sends `04 06 01` twice on wake-up, and re-links
            // (more link-ups) after our own profile write: skip re-reads the
            // last one already covers.
            EventEffect::LinkUp
                if dev.link == Link::Connected
                    && (dev.own_switch_until.is_some_and(|t| Instant::now() < t)
                        || dev.last_full_read.elapsed() < LINK_UP_DEDUP) =>
            {
                log::debug!("redundant link-up ignored");
            }
            EventEffect::LinkUp | EventEffect::Reread => {
                log::info!("mouse back or profile changed: re-reading once it settles");
                self.schedule_reread(Cause::Event, None);
            }
        }
    }

    fn set(
        &mut self,
        profile: Option<u8>,
        change: Change,
        origin: Option<u64>,
    ) -> Result<SetResult, RpcError> {
        let Some(dev) = &mut self.dev else {
            return Err(RpcError::from(Error::NotFound));
        };
        let result = Self::write(dev, profile, &change);
        match result {
            Ok((profile, applied)) => {
                dev.link = Link::Connected;
                let switched = matches!(change, Change::ActiveProfile(_));
                if switched {
                    dev.own_switch_until = Some(Instant::now() + OWN_SWITCH_RELINK);
                }
                if dev.state.is_none() {
                    self.full_read(Cause::Write, origin)?;
                } else {
                    self.publish(Cause::Write, origin);
                }
                if switched {
                    // The reply carries the new profile at once; the new
                    // profile's sensor settings follow in one re-read once
                    // the re-link it provokes is over.
                    self.schedule_reread(Cause::Write, origin);
                }
                let dev = self
                    .dev
                    .as_ref()
                    .ok_or_else(|| RpcError::from(Error::Disconnected))?;
                Ok(SetResult {
                    snapshot: Self::snapshot(dev),
                    profile: Some(profile),
                    applied: Some(applied),
                })
            }
            Err(e) => Err(self.on_error(e)),
        }
    }

    /// Write `change` and patch the cached state with the read-back.
    fn write(
        dev: &mut Dev<B::Cmd>,
        profile: Option<u8>,
        change: &Change,
    ) -> lamzu_core::Result<(u8, Change)> {
        let ctl = &dev.ctl;
        match *change {
            Change::ActiveProfile(id) => {
                // Rides out the re-link (0xA0) and fails with
                // `WriteNotApplied` if another profile reads back.
                let actual = ctl.set_active_profile(id)?;
                if let Some(state) = &mut dev.state {
                    // DPI stages, colours and polling of every profile are
                    // cached; the active profile's sensor settings, X/Y
                    // split and sleep time are re-read by the re-read the
                    // caller schedules, so the reply does not wait for the
                    // radio to settle.
                    state.active_profile = actual;
                    if let Some(p) = state.profiles.iter().find(|p| p.id == actual) {
                        state.active_dpi_stage = p.active_dpi_stage;
                    }
                }
                Ok((actual, Change::ActiveProfile(actual)))
            }
            Change::Setting(ref setting) => {
                let profile = match (profile, &dev.state) {
                    (Some(p), _) => p,
                    (None, Some(state)) => state.active_profile,
                    (None, None) => ctl.get_profile()?,
                };
                let applied = ctl.apply(profile, setting)?;
                if let Some(state) = &mut dev.state
                    && state.apply_setting(profile, &applied) == SettingEffect::RereadProfile
                {
                    state.set_profile_state(ctl.read_profile_state(profile)?);
                    if profile == state.active_profile {
                        state.xy_split = ctl.get_xy_split(profile)?;
                    }
                }
                Ok((profile, Change::Setting(applied)))
            }
        }
    }
}

fn spawn_event_thread<E: Transport + Send + 'static>(
    events: E,
    generation: u64,
    tx: Sender<WorkerMsg>,
    stop: Arc<AtomicBool>,
    settle: SettleHandle,
) {
    let spawned = std::thread::Builder::new()
        .name("lamzud-events".into())
        .spawn(move || {
            let mut buf = [0u8; 64];
            while !stop.load(Ordering::Relaxed) {
                match events.read_timeout(&mut buf, EVENT_READ_TIMEOUT_MS) {
                    Ok(0) => {}
                    Ok(n) => {
                        let Some(event) = DeviceEvent::parse(&buf[..n]) else {
                            continue;
                        };
                        // A link-up can be followed by another short 0xA0
                        // window [HW]. Extend the settle window here, not in
                        // the worker: the worker may be in the middle of a
                        // read that is about to hit it.
                        if matches!(
                            event,
                            DeviceEvent::Link { connected: true }
                                | DeviceEvent::LinkIdentity { .. }
                        ) {
                            settle.extend(LINK_UP_SETTLE);
                        }
                        if tx.send(WorkerMsg::Event(generation, event)).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        log::info!("event interface: {e}");
                        let _ = tx.send(WorkerMsg::EventsLost(generation));
                        return;
                    }
                }
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start event thread: {e}");
    }
}
