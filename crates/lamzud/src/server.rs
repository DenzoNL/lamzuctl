//! IPC server: an accept thread, then per client a reader thread (handles
//! requests) and a writer thread (responses and notifications, so a slow
//! client never blocks the device worker).

use std::io::{BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use interprocess::local_socket::Listener;
use interprocess::local_socket::prelude::*;
use lamzu_ipc::codec::parse_params;
use lamzu_ipc::endpoint::Conn;
use lamzu_ipc::{
    DeviceParams, ErrorCode, HelloParams, HelloResult, Message, PROTO_VERSION, RpcError, SetParams,
    SubscribeParams, VisibilityParams, method, read_line,
};
use serde_json::Value;

use crate::hub::{Hub, Outgoing};
use crate::worker::WorkerMsg;

/// How long a client request may wait for the device worker.
const WORKER_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct Server {
    pub(crate) hub: Arc<Hub>,
    pub(crate) worker: Sender<WorkerMsg>,
    pub(crate) agent_version: String,
    next_client: AtomicU64,
}

impl Server {
    pub(crate) fn new(hub: Arc<Hub>, worker: Sender<WorkerMsg>, agent_version: String) -> Self {
        Self {
            hub,
            worker,
            agent_version,
            next_client: AtomicU64::new(1),
        }
    }

    /// Accept clients until the listener fails.
    pub(crate) fn accept_loop(self: Arc<Self>, listener: Listener) {
        loop {
            match listener.accept() {
                Ok(stream) => {
                    let id = self.next_client.fetch_add(1, Ordering::Relaxed);
                    let server = self.clone();
                    let spawned = std::thread::Builder::new()
                        .name(format!("lamzud-client-{id}"))
                        .spawn(move || server.serve(id, Conn::new(stream)));
                    if let Err(e) = spawned {
                        log::error!("cannot start client thread: {e}");
                    }
                }
                Err(e) => {
                    log::error!("accept failed: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
    }

    fn serve(&self, id: u64, conn: Conn) {
        log::debug!("client {id} connected");
        let (tx, rx) = mpsc::channel::<Outgoing>();
        let mut writer = conn.clone();
        let _ = std::thread::Builder::new()
            .name(format!("lamzud-client-{id}-tx"))
            .spawn(move || {
                for out in rx {
                    match out {
                        Outgoing::Line(line) => {
                            if writer
                                .write_all(line.as_bytes())
                                .and_then(|()| writer.flush())
                                .is_err()
                            {
                                break;
                            }
                        }
                        Outgoing::Flush(ack) => {
                            let _ = ack.send(());
                        }
                    }
                }
            });

        let mut reader = BufReader::new(conn);
        let mut session = Session {
            id,
            hello: false,
            shutdown: false,
            tx: tx.clone(),
        };
        while let Ok(Some(line)) = read_line(&mut reader) {
            if line.trim().is_empty() {
                continue;
            }
            let response = match Message::decode(&line) {
                Ok(Message::Request { id, method, params }) => {
                    Some(match self.handle(&mut session, &method, params) {
                        Ok(result) => Message::ok(id, result),
                        Err(e) => Message::err(id, e),
                    })
                }
                Ok(Message::Notification { method, params }) => {
                    // Accept `visibility` as a notification too.
                    let _ = self.handle(&mut session, &method, params);
                    None
                }
                Ok(Message::Response { .. }) => None,
                Err(e) => Some(Message::err(Value::Null, e)),
            };
            if let Some(response) = response
                && tx.send(Outgoing::Line(response.encode())).is_err()
            {
                break;
            }
            if session.shutdown {
                // Answer the requester before the process goes away, then
                // tell the subscribers; the main thread exits after that.
                let (ack, done) = mpsc::channel();
                if tx.send(Outgoing::Flush(ack)).is_ok() {
                    let _ = done.recv_timeout(Duration::from_secs(1));
                }
                self.hub.begin_shutdown(lamzu_ipc::shutdown_reason::REQUEST);
                break;
            }
        }
        if self.hub.remove(id) {
            let _ = self.worker.send(WorkerMsg::VisibilityChanged);
        }
        log::debug!("client {id} disconnected");
    }

    fn handle(&self, s: &mut Session, method: &str, params: Value) -> Result<Value, RpcError> {
        if method == method::HELLO {
            let p: HelloParams = parse_params(params)?;
            if p.proto != PROTO_VERSION {
                return Err(RpcError::new(
                    ErrorCode::ProtocolMismatch,
                    format!(
                        "protocol mismatch: client speaks {}, agent {PROTO_VERSION}; update lamzuctl",
                        p.proto
                    ),
                ));
            }
            log::debug!("client {} is {} {}", s.id, p.client, p.version);
            s.hello = true;
            return to_value(HelloResult {
                proto: PROTO_VERSION,
                agent_version: self.agent_version.clone(),
                client_id: s.id,
            });
        }
        if !s.hello {
            return Err(RpcError::new(ErrorCode::InvalidRequest, "send hello first"));
        }
        match method {
            method::DEVICES_LIST => to_value(self.hub.devices()),
            method::STATE_GET => {
                let p: DeviceParams = parse_params(params)?;
                let snapshot = self.hub.snapshot().ok_or_else(not_found)?;
                check_device(p.device.as_deref(), &snapshot.device)?;
                if self.hub.devices().is_empty() {
                    // Only the last known state of a device that is gone.
                    return Err(RpcError::from(lamzu_core::Error::NotFound));
                }
                if snapshot.state.is_none() && snapshot.link == lamzu_ipc::Link::Asleep {
                    // Asleep since the agent started: nothing to show yet.
                    return Err(RpcError::from(lamzu_core::Error::MouseAsleep));
                }
                to_value(snapshot)
            }
            method::SUBSCRIBE => {
                let p: SubscribeParams = parse_params(params)?;
                if self.hub.subscribe(s.id, &p.topics, p.visible, s.tx.clone()) {
                    let _ = self.worker.send(WorkerMsg::VisibilityChanged);
                }
                Ok(Value::Null)
            }
            method::VISIBILITY => {
                let p: VisibilityParams = parse_params(params)?;
                if self.hub.set_visible(s.id, p.visible) {
                    let _ = self.worker.send(WorkerMsg::VisibilityChanged);
                }
                Ok(Value::Null)
            }
            method::SET => {
                let p: SetParams = parse_params(params)?;
                if let Some(snapshot) = self.hub.snapshot() {
                    check_device(p.device.as_deref(), &snapshot.device)?;
                }
                let (reply, rx) = mpsc::channel();
                self.send(WorkerMsg::Set {
                    profile: p.profile,
                    change: p.change,
                    origin: Some(s.id),
                    reply: Some(reply),
                })?;
                to_value(rx.recv_timeout(WORKER_TIMEOUT).map_err(|_| busy())??)
            }
            method::REFRESH => {
                let p: DeviceParams = parse_params(params)?;
                if let Some(snapshot) = self.hub.snapshot() {
                    check_device(p.device.as_deref(), &snapshot.device)?;
                }
                let (reply, rx) = mpsc::channel();
                self.send(WorkerMsg::Refresh(reply))?;
                to_value(rx.recv_timeout(WORKER_TIMEOUT).map_err(|_| busy())??)
            }
            method::AGENT_SHUTDOWN => {
                log::info!("client {} asked the agent to quit", s.id);
                s.shutdown = true;
                Ok(Value::Null)
            }
            other => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method '{other}'"),
            )),
        }
    }

    fn send(&self, msg: WorkerMsg) -> Result<(), RpcError> {
        self.worker
            .send(msg)
            .map_err(|_| RpcError::new(ErrorCode::Internal, "device worker stopped"))
    }
}

struct Session {
    id: u64,
    hello: bool,
    /// `agent.shutdown` was accepted: quit after answering.
    shutdown: bool,
    tx: Sender<Outgoing>,
}

fn to_value(v: impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| RpcError::new(ErrorCode::Internal, e.to_string()))
}

fn not_found() -> RpcError {
    RpcError::from(lamzu_core::Error::NotFound)
}

fn busy() -> RpcError {
    RpcError::new(ErrorCode::Busy, "the device worker did not answer in time")
}

fn check_device(requested: Option<&str>, current: &str) -> Result<(), RpcError> {
    match requested {
        Some(id) if !id.eq_ignore_ascii_case(current) => Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no device '{id}'"),
        )),
        _ => Ok(()),
    }
}
