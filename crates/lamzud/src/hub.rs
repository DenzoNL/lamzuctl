//! Shared agent state: the current device and snapshot, IPC subscribers and
//! local watchers (the tray). The device worker publishes into it; IPC
//! client threads read from it.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard};

use lamzu_ipc::{
    Cause, DeviceInfo, DevicesChanged, Message, Snapshot, StateChanged, method, topic,
};

/// One subscribed IPC client.
struct Subscriber {
    state: bool,
    devices: bool,
    visible: bool,
    /// Encoded lines for the client's writer thread.
    tx: Sender<String>,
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
            .retain(|_, s| !s.state || s.tx.send(line.clone()).is_ok());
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
            .retain(|_, s| !s.devices || s.tx.send(line.clone()).is_ok());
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
        tx: Sender<String>,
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
}

fn any_visible(inner: &Inner) -> bool {
    inner.subscribers.values().any(|s| s.visible)
}
