//! The connection to `lamzud`, on background threads.
//!
//! ```text
//!             AgentCmd (std mpsc)                       blocking lamzu-ipc Client
//! UI ───────────────────────────────▶ lamzu-app-agent ─────────────────────────────▶ lamzud
//!    ◀── AgentEvent (sink) ─────────┬ (connect, set, refresh, visibility)
//!                                   └ lamzu-app-notify  ◀── state.changed / devices.changed
//! ```
//!
//! The command thread connects (starting `lamzud` from next to this binary
//! if nothing answers, then retrying for [`AgentOptions::connect_for`]),
//! subscribes, reads the initial state, then executes commands one at a
//! time. A second thread forwards notifications. When the connection
//! closes the command thread reconnects (and may start the agent again),
//! unless the agent announced `agent.shutting_down` first: then it was
//! quit on purpose (tray "Quit", `lamzuctl agent stop`, an installer), the
//! thread reports [`AgentEvent::Stopped`] and waits for [`AgentCmd::Retry`].
//! Everything the UI needs arrives through the sink as [`AgentEvent`]s; the
//! UI never blocks.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use lamzu_ipc::{
    Change, Client, ClientError, DeviceInfo, ErrorCode, HelloResult, Link, Notification, SetResult,
    Snapshot, StateChanged, client_kind, endpoint, topic,
};

use crate::model::WriteFailure;

/// App version sent in `hello`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set to `1` to never start `lamzud` (tests, screenshots of the
/// "agent not reachable" state).
pub const NO_SPAWN_ENV: &str = "LAMZU_NO_SPAWN";

/// What the agent thread reports.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    /// Trying to reach the agent (possibly after starting it).
    Connecting,
    /// Connected and subscribed. `snapshot` is `None` when no device has
    /// been seen; a device that is asleep and was never read comes as a
    /// snapshot without state.
    Connected {
        /// The agent's hello.
        hello: HelloResult,
        /// Devices present.
        devices: Vec<DeviceInfo>,
        /// Current state.
        snapshot: Option<Snapshot>,
    },
    /// Nobody answered within the connect window.
    Unreachable {
        /// What went wrong, for the error line.
        reason: String,
    },
    /// The agent speaks another protocol version.
    Mismatch {
        /// Agent's version (0 = unknown).
        agent: u32,
        /// Ours.
        client: u32,
    },
    /// `state.changed`.
    State(StateChanged),
    /// `devices.changed`.
    Devices(Vec<DeviceInfo>),
    /// Result of a refresh.
    Refreshed(Result<Snapshot, WriteFailure>),
    /// Result of [`AgentCmd::Set`].
    SetDone {
        /// The write's ID.
        id: u64,
        /// Snapshot after read-back, or why it failed.
        result: Result<SetResult, WriteFailure>,
    },
    /// The connection closed; reconnecting.
    Lost,
    /// The agent quit on purpose. It is not started again until
    /// [`AgentCmd::Retry`].
    Stopped,
}

/// What the UI asks the agent thread to do.
#[derive(Debug, Clone)]
pub enum AgentCmd {
    /// Write a change; answered with [`AgentEvent::SetDone`].
    Set {
        /// Write ID chosen by the caller.
        id: u64,
        /// Profile (`None` = active).
        profile: Option<u8>,
        /// The change.
        change: Change,
    },
    /// Force a full re-read.
    Refresh,
    /// Window focus changed.
    Visible(bool),
    /// Try to connect again (after `Unreachable` / `Mismatch`).
    Retry,
    /// Stop the thread.
    Shutdown,
    #[doc(hidden)]
    ConnectionLost,
    #[doc(hidden)]
    AgentStopping,
}

/// How to reach the agent.
#[derive(Debug, Clone)]
pub struct AgentOptions {
    /// Endpoint (default: `LAMZU_IPC_ENDPOINT` or the per-user default).
    pub endpoint: Option<String>,
    /// Start `lamzud` from next to this binary when nothing answers.
    pub spawn: bool,
    /// How long to keep trying before reporting `Unreachable`.
    pub connect_for: Duration,
    /// Initial visibility.
    pub visible: bool,
}

impl Default for AgentOptions {
    fn default() -> Self {
        Self {
            endpoint: None,
            spawn: std::env::var(NO_SPAWN_ENV).map_or(true, |v| v != "1"),
            connect_for: Duration::from_secs(3),
            visible: true,
        }
    }
}

/// Handle to the agent thread.
#[derive(Clone)]
pub struct AgentLink {
    tx: Sender<AgentCmd>,
}

impl AgentLink {
    /// Start the agent thread. `sink` is called from background threads.
    pub fn start(options: AgentOptions, sink: impl Fn(AgentEvent) + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let self_tx = tx.clone();
        let sink: Arc<dyn Fn(AgentEvent) + Send + Sync> = Arc::new(sink);
        std::thread::Builder::new()
            .name("lamzu-app-agent".into())
            .spawn(move || run(options, rx, self_tx, sink))
            .expect("spawn agent thread");
        Self { tx }
    }

    /// Queue a command.
    pub fn send(&self, cmd: AgentCmd) {
        let _ = self.tx.send(cmd);
    }
}

type Sink = Arc<dyn Fn(AgentEvent) + Send + Sync>;

/// `lamzud` next to the running executable.
fn agent_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(
        exe.parent()?
            .join(format!("lamzud{}", std::env::consts::EXE_SUFFIX)),
    )
}

fn spawn_agent() -> Result<(), String> {
    let path = agent_path().ok_or("cannot locate the app's own directory")?;
    if !path.exists() {
        return Err(format!("{} not found", path.display()));
    }
    Command::new(&path)
        .spawn()
        .map(drop)
        .map_err(|e| format!("could not start {}: {e}", path.display()))
}

fn connect(options: &AgentOptions, sink: &Sink) -> Result<Client, Box<AgentEvent>> {
    let endpoint = match &options.endpoint {
        Some(e) => e.clone(),
        None => endpoint::endpoint().map_err(|e| {
            Box::new(AgentEvent::Unreachable {
                reason: format!("Cannot determine the agent's address: {e}"),
            })
        })?,
    };
    sink(AgentEvent::Connecting);
    let deadline = Instant::now() + options.connect_for;
    let mut spawned: Option<Result<(), String>> = None;
    loop {
        match Client::connect_to(
            &endpoint,
            client_kind::APP,
            VERSION,
            lamzu_ipc::client::CONNECT_TIMEOUT,
        ) {
            Ok(c) => return Ok(c),
            Err(ClientError::ProtocolMismatch { agent, client }) => {
                return Err(Box::new(AgentEvent::Mismatch { agent, client }));
            }
            Err(e) => {
                if options.spawn && spawned.is_none() {
                    let r = spawn_agent();
                    if let Err(why) = &r {
                        log(&format!("not starting lamzud: {why}"));
                    }
                    spawned = Some(r);
                }
                if Instant::now() >= deadline {
                    let reason = match spawned {
                        Some(Err(why)) => format!("The agent is not running, and {why}."),
                        Some(Ok(())) => "The agent was started but did not answer.".into(),
                        None => match e {
                            ClientError::NotRunning(_) => "The agent is not running.".into(),
                            other => format!("The agent did not answer ({other})."),
                        },
                    };
                    return Err(Box::new(AgentEvent::Unreachable { reason }));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn log(msg: &str) {
    eprintln!("lamzu-app: {msg}");
}

/// Subscribe and read the initial state.
fn handshake(client: &Client, visible: bool) -> Result<AgentEvent, ClientError> {
    client.subscribe(&[topic::STATE, topic::DEVICES], visible)?;
    let devices = client.devices()?;
    let snapshot = match client.state(None) {
        Ok(s) => Some(s),
        Err(ClientError::Rpc(e)) if e.kind() == ErrorCode::NotFound => None,
        Err(ClientError::Rpc(e)) if e.kind() == ErrorCode::Asleep => {
            devices.first().map(|d| Snapshot {
                device: d.id.clone(),
                link: Link::Asleep,
                state: None,
            })
        }
        Err(e) => return Err(e),
    };
    Ok(AgentEvent::Connected {
        hello: client.hello().clone(),
        devices,
        snapshot,
    })
}

/// Wait for `Retry` (or `Shutdown`); fail writes meanwhile. Returns false
/// on shutdown.
fn wait_for_retry(rx: &Receiver<AgentCmd>, sink: &Sink) -> bool {
    loop {
        match rx.recv() {
            Ok(AgentCmd::Retry) => return true,
            Ok(AgentCmd::Shutdown) | Err(_) => return false,
            Ok(AgentCmd::Set { id, .. }) => sink(AgentEvent::SetDone {
                id,
                result: Err(WriteFailure::from_client(&ClientError::Closed)),
            }),
            Ok(_) => {}
        }
    }
}

fn run(options: AgentOptions, rx: Receiver<AgentCmd>, self_tx: Sender<AgentCmd>, sink: Sink) {
    let mut visible = options.visible;
    loop {
        let client = match connect(&options, &sink) {
            Ok(c) => Arc::new(c),
            Err(event) => {
                sink(*event);
                if !wait_for_retry(&rx, &sink) {
                    return;
                }
                continue;
            }
        };
        match handshake(&client, visible) {
            Ok(event) => sink(event),
            Err(e) => {
                sink(AgentEvent::Unreachable {
                    reason: format!("The agent did not answer: {e}."),
                });
                if !wait_for_retry(&rx, &sink) {
                    return;
                }
                continue;
            }
        }

        // Forward notifications until the connection closes.
        let (notify_client, notify_sink, lost_tx) = (client.clone(), sink.clone(), self_tx.clone());
        let spawned = std::thread::Builder::new()
            .name("lamzu-app-notify".into())
            .spawn(move || {
                for n in notify_client.notifications() {
                    match n {
                        Notification::StateChanged(s) => notify_sink(AgentEvent::State(s)),
                        Notification::DevicesChanged(d) => {
                            notify_sink(AgentEvent::Devices(d.devices));
                        }
                        Notification::ShuttingDown(_) => {
                            // Not `ConnectionLost`: that would start it again.
                            let _ = lost_tx.send(AgentCmd::AgentStopping);
                            return;
                        }
                        Notification::Other { .. } => {}
                    }
                }
                let _ = lost_tx.send(AgentCmd::ConnectionLost);
            });
        if spawned.is_err() {
            return;
        }

        loop {
            let Ok(cmd) = rx.recv() else { return };
            match cmd {
                AgentCmd::Set {
                    id,
                    profile,
                    change,
                } => {
                    let result = client
                        .set(None, profile, change)
                        .map_err(|e| WriteFailure::from_client(&e));
                    sink(AgentEvent::SetDone { id, result });
                }
                AgentCmd::Refresh => {
                    let r = client
                        .refresh(None)
                        .map_err(|e| WriteFailure::from_client(&e));
                    sink(AgentEvent::Refreshed(r));
                }
                AgentCmd::Visible(v) => {
                    visible = v;
                    let _ = client.set_visible(v);
                }
                AgentCmd::Retry => {}
                AgentCmd::Shutdown => return,
                AgentCmd::ConnectionLost => {
                    sink(AgentEvent::Lost);
                    break;
                }
                AgentCmd::AgentStopping => {
                    sink(AgentEvent::Stopped);
                    if !wait_for_retry(&rx, &sink) {
                        return;
                    }
                    break;
                }
            }
        }
    }
}
