//! The device worker: the only thread that touches the command channel
//! (`DeviceController` is not `Sync`), plus the event thread per device.
//!
//! Scheduling (SPEC §4.3, as amended by E1/E2):
//! - Event-driven first: DPI, battery, LOD, polling and performance events
//!   patch the cached state; `04 06 00` marks the mouse asleep; `04 06 01`
//!   and "profile changed" trigger a full re-read; 0xA5 is ignored; losing
//!   the event interface means the device is gone.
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
    DeviceController, DeviceEvent, DeviceState, Error, EventEffect, SettingEffect, Transport,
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
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            health: Duration::from_secs(120),
            visible: Duration::from_secs(10),
            asleep_probe: Duration::from_secs(120),
            discovery: Duration::from_secs(5),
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
}

/// A link-up this soon after a full read does not trigger another one.
const LINK_UP_DEDUP: Duration = Duration::from_secs(3);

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
        match dev.link {
            Link::Connected if self.hub.any_visible() => dev.next_health.min(dev.next_visible),
            Link::Connected => dev.next_health,
            Link::Asleep | Link::Disconnected => dev.next_probe,
        }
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
        if let Some(events) = opened.events {
            spawn_event_thread(events, generation, self.tx.clone(), stop.clone());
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

    fn on_timer(&mut self) {
        let Some(dev) = &mut self.dev else { return };
        let now = Instant::now();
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
            EventEffect::Unchanged => {}
            EventEffect::LinkDown => self.mark_asleep(),
            // The Maya X sends `04 06 01` twice on wake-up: skip the second
            // re-read if the first just finished.
            EventEffect::LinkUp
                if dev.link == Link::Connected && dev.last_full_read.elapsed() < LINK_UP_DEDUP =>
            {
                log::debug!("duplicate link-up ignored");
            }
            EventEffect::LinkUp | EventEffect::Reread => {
                log::info!("mouse back or profile changed: re-reading");
                let _ = self.full_read(Cause::Event, None);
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
                if dev.state.is_none() {
                    self.full_read(Cause::Write, origin)?;
                } else {
                    self.publish(Cause::Write, origin);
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
                ctl.set_profile(id)?;
                let actual = ctl.get_profile()?;
                if let Some(state) = &mut dev.state {
                    // Everything below the profile bar belongs to the new
                    // profile.
                    state.active_profile = actual;
                    state.set_profile_state(ctl.read_profile_state(actual)?);
                    state.sensor = ctl.get_sensor_settings(actual)?;
                    state.xy_split = ctl.get_xy_split(actual)?;
                    state.sleep_time_s = ctl.get_sleep_time(actual)?;
                }
                if actual != id {
                    return Err(Error::WriteNotApplied {
                        setting: "active profile",
                        expected: id.to_string(),
                        actual: actual.to_string(),
                    });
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
) {
    let spawned = std::thread::Builder::new()
        .name("lamzud-events".into())
        .spawn(move || {
            let mut buf = [0u8; 64];
            while !stop.load(Ordering::Relaxed) {
                match events.read_timeout(&mut buf, 1000) {
                    Ok(0) => {}
                    Ok(n) => {
                        if let Some(event) = DeviceEvent::parse(&buf[..n])
                            && tx.send(WorkerMsg::Event(generation, event)).is_err()
                        {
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
