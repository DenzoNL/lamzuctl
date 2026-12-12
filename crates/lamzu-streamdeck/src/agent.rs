//! Connection to the lamzud agent.
//!
//! `lamzu-ipc`'s client is blocking, so one dedicated thread owns the
//! connection lifecycle:
//!
//! 1. connect + `hello`; on failure report [`AgentEvent::NotRunning`] /
//!    [`AgentEvent::Mismatch`] and retry with backoff (1 s doubling to 30 s,
//!    or immediately when [`Bridge::kick`] is called, e.g. after launching
//!    the agent);
//! 2. `subscribe` to `state` + `devices` with the current visibility, then
//!    `devices.list` and `state.get` for the initial picture, reported as
//!    [`AgentEvent::Connected`];
//! 3. forward every notification until the connection closes, then report
//!    [`AgentEvent::Disconnected`] and go back to 1.
//!
//! The thread blocks in `recv` the whole time: no polling. Requests (`set`,
//! `visibility`, `refresh`) are made by the plugin on the shared
//! [`Client`] from tokio's blocking pool.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use crate::log::log;
use lamzu_ipc::{
    Client, ClientError, DeviceInfo, DevicesChanged, ErrorCode, Link, Notification, Snapshot,
    StateChanged, client::CONNECT_TIMEOUT, client_kind, topic,
};

/// First retry delay after the agent was not found / went away.
pub const MIN_BACKOFF: Duration = Duration::from_secs(1);
/// Longest retry delay.
pub const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// What the connection thread reports.
#[derive(Clone)]
pub enum AgentEvent {
    /// Connected and subscribed.
    Connected {
        client: Arc<Client>,
        /// The agent's current device (`None` if it has none).
        snapshot: Option<Snapshot>,
        devices: Vec<DeviceInfo>,
        /// The visibility sent with `subscribe`.
        visible: bool,
    },
    /// No agent is listening (reported once per outage).
    NotRunning,
    /// The agent speaks another protocol version (reported once).
    Mismatch,
    /// `state.changed`.
    State(StateChanged),
    /// `devices.changed`.
    Devices(DevicesChanged),
    /// The connection closed; reconnecting.
    Disconnected,
}

impl std::fmt::Debug for AgentEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connected { snapshot, .. } => write!(f, "Connected({snapshot:?})"),
            Self::NotRunning => f.write_str("NotRunning"),
            Self::Mismatch => f.write_str("Mismatch"),
            Self::State(s) => write!(f, "State({s:?})"),
            Self::Devices(d) => write!(f, "Devices({d:?})"),
            Self::Disconnected => f.write_str("Disconnected"),
        }
    }
}

/// Handle to the connection thread.
#[derive(Clone)]
pub struct Bridge {
    kick: mpsc::Sender<()>,
    visible: Arc<AtomicBool>,
}

impl Bridge {
    /// Start the connection thread for `endpoint`. Events go to `sink`,
    /// which returns false once nobody listens any more; the thread then
    /// exits.
    pub fn spawn(endpoint: String, sink: impl Fn(AgentEvent) -> bool + Send + 'static) -> Self {
        let (kick, kick_rx) = mpsc::channel();
        let visible = Arc::new(AtomicBool::new(false));
        let flag = visible.clone();
        let spawned = std::thread::Builder::new()
            .name("lamzud-connection".into())
            .spawn(move || run(&endpoint, &flag, &sink, &kick_rx));
        if let Err(e) = spawned {
            log(format!("Cannot start the agent connection thread: {e}"));
        }
        Self { kick, visible }
    }

    /// Retry connecting now instead of waiting out the backoff.
    pub fn kick(&self) {
        let _ = self.kick.send(());
    }

    /// Visibility to announce on the next `subscribe`.
    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::Relaxed);
    }

    /// The visibility the next `subscribe` will announce.
    pub fn visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }
}

/// Last thing reported while not connected, so retries don't repeat it.
#[derive(PartialEq)]
enum Reported {
    Nothing,
    NotRunning,
    Mismatch,
}

fn run(
    endpoint: &str,
    visible: &AtomicBool,
    sink: &dyn Fn(AgentEvent) -> bool,
    kick: &mpsc::Receiver<()>,
) {
    let mut backoff = MIN_BACKOFF;
    let mut reported = Reported::Nothing;
    loop {
        match Client::connect_to(
            endpoint,
            client_kind::STREAMDECK,
            env!("CARGO_PKG_VERSION"),
            CONNECT_TIMEOUT,
        ) {
            Ok(client) => {
                log(format!(
                    "Connected to lamzud {} (client {})",
                    client.hello().agent_version,
                    client.hello().client_id
                ));
                reported = Reported::Nothing;
                backoff = MIN_BACKOFF;
                if !serve(Arc::new(client), visible, sink) {
                    return;
                }
                log("Connection to lamzud closed; reconnecting");
                if !sink(AgentEvent::Disconnected) {
                    return;
                }
                // Kicks sent while connected are stale.
                while kick.try_recv().is_ok() {}
            }
            Err(ClientError::ProtocolMismatch { agent, client }) => {
                if reported != Reported::Mismatch {
                    log(format!(
                        "lamzud speaks protocol {agent}, this plugin {client}: update lamzuctl"
                    ));
                    reported = Reported::Mismatch;
                    if !sink(AgentEvent::Mismatch) {
                        return;
                    }
                }
            }
            Err(e) => {
                if reported != Reported::NotRunning {
                    log(format!("lamzud not available: {e}"));
                    reported = Reported::NotRunning;
                    if !sink(AgentEvent::NotRunning) {
                        return;
                    }
                }
            }
        }
        match kick.recv_timeout(backoff) {
            Ok(()) => backoff = MIN_BACKOFF,
            Err(RecvTimeoutError::Timeout) => backoff = (backoff * 2).min(MAX_BACKOFF),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Subscribe, report the initial state, then forward notifications until
/// the connection closes. Returns false when the plugin has gone away.
fn serve(client: Arc<Client>, visible: &AtomicBool, sink: &dyn Fn(AgentEvent) -> bool) -> bool {
    let visible_now = visible.load(Ordering::Relaxed);
    if let Err(e) = client.subscribe(&[topic::STATE, topic::DEVICES], visible_now) {
        log(format!("subscribe failed: {e}"));
        return true;
    }
    let devices = client.devices().unwrap_or_else(|e| {
        log(format!("devices.list failed: {e}"));
        Vec::new()
    });
    let snapshot = match client.state(None) {
        Ok(s) => Some(s),
        Err(ClientError::Rpc(e)) if e.kind() == ErrorCode::Asleep => Some(Snapshot {
            device: devices.first().map(|d| d.id.clone()).unwrap_or_default(),
            link: Link::Asleep,
            state: None,
        }),
        Err(ClientError::Rpc(e)) if e.kind() == ErrorCode::NotFound => None,
        Err(e) => {
            log(format!("state.get failed: {e}"));
            None
        }
    };
    let connected = AgentEvent::Connected {
        client: client.clone(),
        snapshot,
        devices,
        visible: visible_now,
    };
    if !sink(connected) {
        return false;
    }
    for notification in client.notifications() {
        let event = match notification {
            Notification::StateChanged(s) => AgentEvent::State(s),
            Notification::DevicesChanged(d) => AgentEvent::Devices(d),
            // The connection drop that follows is handled like any other:
            // retry with backoff, and start the agent only on a key press.
            Notification::ShuttingDown(_) | Notification::Other { .. } => continue,
        };
        if !sink(event) {
            return false;
        }
    }
    true
}
