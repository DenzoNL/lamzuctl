//! Blocking client.
//!
//! A reader thread owns the receive half of the connection: responses are
//! routed to the waiting [`Client::call`], notifications are queued for
//! [`Client::next_notification`] / [`Client::notifications`]. Calls can be
//! made from several threads at once.

use std::collections::HashMap;
use std::io::{self, BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::PROTO_VERSION;
use crate::codec::{Message, read_line};
use crate::endpoint::{self, Conn};
use crate::error::{ErrorCode, RpcError};
use crate::messages::*;

/// How long [`Client::connect`] waits for the pipe/socket.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(150);

/// Default time a call waits for its response. A `set` with read-back can
/// take a few seconds on hardware when the device needs retries.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(15);

/// Client errors.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// No agent is listening (or it did not accept within the timeout).
    #[error("lamzuctl agent is not running")]
    NotRunning(#[source] io::Error),
    /// Agent and client speak different protocol versions: "Update
    /// lamzuctl".
    #[error("protocol mismatch (agent speaks {agent}, this client {client}); update lamzuctl")]
    ProtocolMismatch {
        /// The agent's protocol version (0 if unknown).
        agent: u32,
        /// This client's [`PROTO_VERSION`].
        client: u32,
    },
    /// The agent answered with an error.
    #[error(transparent)]
    Rpc(#[from] RpcError),
    /// No response within the call timeout.
    #[error("timed out waiting for the lamzuctl agent")]
    Timeout,
    /// The connection closed.
    #[error("connection to the lamzuctl agent closed")]
    Closed,
    /// I/O error on an established connection.
    #[error("IPC I/O error: {0}")]
    Io(#[from] io::Error),
    /// A result did not have the expected shape.
    #[error("unexpected response from the agent: {0}")]
    Decode(String),
}

/// A notification from the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Notification {
    /// `state.changed`.
    StateChanged(StateChanged),
    /// `devices.changed`.
    DevicesChanged(DevicesChanged),
    /// `agent.shutting_down`: the agent is quitting on purpose and must not
    /// be restarted automatically.
    ShuttingDown(ShuttingDown),
    /// A notification this version does not know.
    Other {
        /// Method name.
        method: String,
        /// Raw params.
        params: Value,
    },
}

impl Notification {
    fn parse(method: String, params: Value) -> Self {
        let typed = match method.as_str() {
            method::STATE_CHANGED => serde_json::from_value(params.clone())
                .ok()
                .map(Self::StateChanged),
            method::DEVICES_CHANGED => serde_json::from_value(params.clone())
                .ok()
                .map(Self::DevicesChanged),
            method::AGENT_SHUTTING_DOWN => serde_json::from_value(params.clone())
                .ok()
                .map(Self::ShuttingDown),
            _ => None,
        };
        typed.unwrap_or(Self::Other { method, params })
    }
}

type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, RpcError>>>>>;

/// A connection to the agent, after a successful `hello`.
pub struct Client {
    writer: Mutex<Conn>,
    pending: Pending,
    notifications: Mutex<Receiver<Notification>>,
    next_id: AtomicU64,
    hello: HelloResult,
    timeout: Duration,
}

impl Client {
    /// Connect to the agent at the default (or `LAMZU_IPC_ENDPOINT`)
    /// endpoint and say hello. `kind` is one of [`client_kind`].
    pub fn connect(kind: &str, version: &str) -> Result<Self, ClientError> {
        let endpoint = endpoint::endpoint().map_err(ClientError::NotRunning)?;
        Self::connect_to(&endpoint, kind, version, CONNECT_TIMEOUT)
    }

    /// Connect to a specific endpoint and say hello.
    pub fn connect_to(
        endpoint: &str,
        kind: &str,
        version: &str,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        Self::connect_with_proto(endpoint, kind, version, timeout, PROTO_VERSION)
    }

    /// Like [`Self::connect_to`], announcing a given protocol version
    /// (for testing the mismatch path).
    #[doc(hidden)]
    pub fn connect_with_proto(
        endpoint: &str,
        kind: &str,
        version: &str,
        timeout: Duration,
        proto: u32,
    ) -> Result<Self, ClientError> {
        let stream = endpoint::connect(endpoint, timeout).map_err(ClientError::NotRunning)?;
        let conn = Conn::new(stream);
        let recv = conn.clone();
        let pending: Pending = Arc::default();
        let (notify_tx, notify_rx) = mpsc::channel();
        let reader_pending = pending.clone();
        std::thread::Builder::new()
            .name("lamzu-ipc-client".into())
            .spawn(move || reader_loop(BufReader::new(recv), reader_pending, notify_tx))?;

        let mut client = Self {
            writer: Mutex::new(conn),
            pending,
            notifications: Mutex::new(notify_rx),
            next_id: AtomicU64::new(1),
            hello: HelloResult {
                proto: 0,
                agent_version: String::new(),
                client_id: 0,
            },
            timeout: CALL_TIMEOUT,
        };
        let params = HelloParams {
            proto,
            client: kind.to_string(),
            version: version.to_string(),
        };
        let hello: HelloResult = match client.call(method::HELLO, params) {
            Ok(h) => h,
            Err(ClientError::Rpc(e)) if e.kind() == ErrorCode::ProtocolMismatch => {
                return Err(ClientError::ProtocolMismatch {
                    agent: 0,
                    client: proto,
                });
            }
            Err(e) => return Err(e),
        };
        if hello.proto != proto {
            return Err(ClientError::ProtocolMismatch {
                agent: hello.proto,
                client: proto,
            });
        }
        client.hello = hello;
        Ok(client)
    }

    /// The agent's `hello` answer.
    pub fn hello(&self) -> &HelloResult {
        &self.hello
    }

    /// Change the call timeout (default [`CALL_TIMEOUT`]).
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Call a method and decode its result.
    pub fn call<R: DeserializeOwned>(
        &self,
        method: &str,
        params: impl Serialize,
    ) -> Result<R, ClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        lock(&self.pending).insert(id, tx);
        let line = Message::request(id, method, params).encode();
        let sent = {
            let mut w = lock(&self.writer);
            w.write_all(line.as_bytes()).and_then(|()| w.flush())
        };
        if let Err(e) = sent {
            lock(&self.pending).remove(&id);
            return Err(e.into());
        }
        let result = match rx.recv_timeout(self.timeout) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                lock(&self.pending).remove(&id);
                return Err(ClientError::Timeout);
            }
            Err(RecvTimeoutError::Disconnected) => return Err(ClientError::Closed),
        }?;
        serde_json::from_value(result).map_err(|e| ClientError::Decode(e.to_string()))
    }

    /// `devices.list`.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>, ClientError> {
        self.call(method::DEVICES_LIST, ())
    }

    /// `state.get` for a device (default: the current one).
    pub fn state(&self, device: Option<&str>) -> Result<Snapshot, ClientError> {
        self.call(method::STATE_GET, device_params(device))
    }

    /// `subscribe`. Notifications then arrive via
    /// [`Self::next_notification`].
    pub fn subscribe(&self, topics: &[&str], visible: bool) -> Result<(), ClientError> {
        let params = SubscribeParams {
            topics: topics.iter().map(|t| t.to_string()).collect(),
            visible,
        };
        self.call::<Value>(method::SUBSCRIBE, params).map(drop)
    }

    /// `visibility`.
    pub fn set_visible(&self, visible: bool) -> Result<(), ClientError> {
        self.call::<Value>(method::VISIBILITY, VisibilityParams { visible })
            .map(drop)
    }

    /// `set`: write one change; returns the snapshot after read-back and the
    /// value the device reports.
    pub fn set(
        &self,
        device: Option<&str>,
        profile: Option<u8>,
        change: Change,
    ) -> Result<SetResult, ClientError> {
        let params = SetParams {
            device: device.map(str::to_string),
            profile,
            change,
        };
        self.call(method::SET, params)
    }

    /// `refresh`: force a full re-read.
    pub fn refresh(&self, device: Option<&str>) -> Result<Snapshot, ClientError> {
        self.call(method::REFRESH, device_params(device))
    }

    /// `agent.shutdown`: ask the agent to quit. It answers first, then
    /// tells its subscribers and exits; the endpoint stops accepting
    /// connections when the process is gone.
    pub fn shutdown_agent(&self) -> Result<(), ClientError> {
        self.call::<Value>(method::AGENT_SHUTDOWN, ()).map(drop)
    }

    /// Wait up to `timeout` for the next notification. `None` on timeout or
    /// when the connection closed.
    pub fn next_notification(&self, timeout: Duration) -> Option<Notification> {
        lock(&self.notifications).recv_timeout(timeout).ok()
    }

    /// Blocking iterator over notifications; ends when the connection
    /// closes.
    pub fn notifications(&self) -> impl Iterator<Item = Notification> + '_ {
        std::iter::from_fn(move || lock(&self.notifications).recv().ok())
    }
}

fn device_params(device: Option<&str>) -> DeviceParams {
    DeviceParams {
        device: device.map(str::to_string),
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn reader_loop<R: io::BufRead>(mut reader: R, pending: Pending, notify: Sender<Notification>) {
    while let Ok(Some(line)) = read_line(&mut reader) {
        match Message::decode(&line) {
            Ok(Message::Response { id, result }) => {
                if let Some(tx) = id.as_u64().and_then(|id| lock(&pending).remove(&id)) {
                    let _ = tx.send(result);
                }
            }
            Ok(Message::Notification { method, params }) => {
                let _ = notify.send(Notification::parse(method, params));
            }
            // The agent does not send requests; ignore them and garbage.
            Ok(Message::Request { .. }) | Err(_) => {}
        }
    }
    // Connection closed: wake every waiting call with `Closed`.
    lock(&pending).clear();
}
