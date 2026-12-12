//! Shared agent state: the current device and snapshot, IPC subscribers and
//! local watchers (the tray). The device worker publishes into it; IPC
//! client threads read from it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use lamzu_ipc::{
    Cause, DeviceInfo, DevicesChanged, Message, ShuttingDown, Snapshot, StateChanged, method, topic,
};

/// How long [`Hub::begin_shutdown`] waits for clients' writer threads to
/// send the `agent.shutting_down` notice.
const SHUTDOWN_FLUSH: Duration = Duration::from_secs(1);

/// What a client connection's writer thread is asked to do.
#[derive(Debug)]
pub enum Outgoing {
    /// Write one encoded line.
    Line(String),
    /// Signal once everything queued before this has been written.
    Flush(Sender<()>),
}

/// One subscribed IPC client.
struct Subscriber {
    state: bool,
    devices: bool,
    visible: bool,
    /// The client's writer thread.
    tx: Sender<Outgoing>,
}

type Watcher = Box<dyn Fn() + Send>;

#[derive(Default)]
struct Inner {
    devices: Vec<DeviceInfo>,
    snapshot: Option<Snapshot>,
    subscribers: HashMap<u64, Subscriber>,
    watchers: Vec<Watcher>,
}

/// See the module docs.
#[derive(Default)]
pub struct Hub {
    inner: Mutex<Inner>,
    /// `begin_shutdown` has started.
    stopping: AtomicBool,
    /// Subscribers have been told; the process should exit.
    stopped: AtomicBool,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The current device's snapshot, if a device has been seen.
    pub fn snapshot(&self) -> Option<Snapshot> {
        self.lock().snapshot.clone()
    }

    /// Devices currently present.
    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.lock().devices.clone()
    }

    /// Call `f` (from the publishing thread) after every change.
    pub fn watch(&self, f: impl Fn() + Send + 'static) {
        self.lock().watchers.push(Box::new(f));
    }

    /// Store a new snapshot and notify `state` subscribers and watchers.
    pub fn publish_state(&self, snapshot: Snapshot, cause: Cause, origin_client: Option<u64>) {
        let mut inner = self.lock();
        inner.snapshot = Some(snapshot.clone());
        let line = Message::notification(
            method::STATE_CHANGED,
            StateChanged {
                snapshot,
                cause,
                origin_client,
            },
        )
        .encode();
        inner
            .subscribers
            .retain(|_, s| !s.state || s.tx.send(Outgoing::Line(line.clone())).is_ok());
        for w in &inner.watchers {
            w();
        }
    }

    /// Store the device list and notify `devices` subscribers and watchers.
    pub fn publish_devices(&self, devices: Vec<DeviceInfo>) {
        let mut inner = self.lock();
        if inner.devices == devices {
            return;
        }
        inner.devices = devices.clone();
        let line =
            Message::notification(method::DEVICES_CHANGED, DevicesChanged { devices }).encode();
        inner
            .subscribers
            .retain(|_, s| !s.devices || s.tx.send(Outgoing::Line(line.clone())).is_ok());
        for w in &inner.watchers {
            w();
        }
    }

    /// Add or replace a subscription. Returns whether "any client visible"
    /// changed.
    pub fn subscribe(
        &self,
        client: u64,
        topics: &[String],
        visible: bool,
        tx: Sender<Outgoing>,
    ) -> bool {
        let mut inner = self.lock();
        let before = any_visible(&inner);
        inner.subscribers.insert(
            client,
            Subscriber {
                state: topics.iter().any(|t| t == topic::STATE),
                devices: topics.iter().any(|t| t == topic::DEVICES),
                visible,
                tx,
            },
        );
        before != any_visible(&inner)
    }

    /// Update a subscriber's visibility. Returns whether "any client
    /// visible" changed. Clients that never subscribed are ignored.
    pub fn set_visible(&self, client: u64, visible: bool) -> bool {
        let mut inner = self.lock();
        let before = any_visible(&inner);
        if let Some(s) = inner.subscribers.get_mut(&client) {
            s.visible = visible;
        }
        before != any_visible(&inner)
    }

    /// Drop a client. Returns whether "any client visible" changed.
    pub fn remove(&self, client: u64) -> bool {
        let mut inner = self.lock();
        let before = any_visible(&inner);
        inner.subscribers.remove(&client);
        before != any_visible(&inner)
    }

    /// Whether some subscriber currently shows device state.
    pub fn any_visible(&self) -> bool {
        any_visible(&self.lock())
    }

    /// Quit on purpose: tell every subscriber (whatever its topics) with
    /// `agent.shutting_down`, wait up to a second for the notices to be
    /// written, then mark the agent stopped and wake the watchers so the
    /// process can exit. Only the first call does anything.
    pub fn begin_shutdown(&self, reason: &str) {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        log::info!("shutting down ({reason})");
        let line = Message::notification(
            method::AGENT_SHUTTING_DOWN,
            ShuttingDown {
                reason: reason.to_string(),
            },
        )
        .encode();
        let acks: Vec<_> = self
            .lock()
            .subscribers
            .values()
            .filter_map(|s| {
                let (ack, rx) = mpsc::channel();
                s.tx.send(Outgoing::Line(line.clone())).ok()?;
                s.tx.send(Outgoing::Flush(ack)).ok()?;
                Some(rx)
            })
            .collect();
        let deadline = Instant::now() + SHUTDOWN_FLUSH;
        for rx in acks {
            let _ = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        }
        self.stopped.store(true, Ordering::Release);
        for w in &self.lock().watchers {
            w();
        }
    }

    /// Whether [`Self::begin_shutdown`] has finished: subscribers were told
    /// and the process should exit.
    pub fn shutdown_requested(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

fn any_visible(inner: &Inner) -> bool {
    inner.subscribers.values().any(|s| s.visible)
}
