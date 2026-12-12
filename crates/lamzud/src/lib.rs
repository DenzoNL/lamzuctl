//! The lamzuctl agent (SPEC §4.2) as a library, so tests can run it
//! in-process against the simulated mouse. The `lamzud` binary adds the
//! tray, logging and the single-instance lock.
//!
//! Threads and channels:
//!
//! ```text
//! event thread ──WorkerMsg::Event──▶ ┌──────────────┐ ──publish──▶ Hub ──lines──▶ client writer threads
//! client threads ──Set/Refresh────▶ │ device worker │                 └─watch──▶ tray (wakes the Win32 loop)
//! tray ──────────Set──────────────▶ └──────────────┘
//! accept thread ──spawn──▶ client reader thread (+ writer thread) per connection
//! ```
//!
//! The device worker is the only owner of the `DeviceController`; it
//! answers each `set` with the snapshot after read-back.
//!
//! Quitting on purpose (tray "Quit", the `agent.shutdown` method) goes
//! through [`Hub::begin_shutdown`]: subscribers get `agent.shutting_down`
//! so they don't restart the agent, then the watchers wake the main loop,
//! which sees [`Hub::shutdown_requested`] and exits.

pub mod autostart;
pub mod backend;
pub mod hub;
mod server;
pub mod worker;

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

use lamzu_ipc::{Change, RpcError, SetResult};

#[cfg(feature = "fake-device")]
pub use backend::FakeBackend;
pub use backend::{Backend, HidBackend};
pub use hub::Hub;
pub use worker::{Timings, WorkerMsg};

/// A running agent.
pub struct Agent {
    hub: Arc<Hub>,
    worker: Sender<WorkerMsg>,
}

impl Agent {
    /// Start the device worker on `backend` and listen on `endpoint`.
    pub fn start<B: Backend>(
        backend: B,
        endpoint: &str,
        agent_version: &str,
        timings: Timings,
    ) -> io::Result<Self> {
        let listener = lamzu_ipc::endpoint::listen(endpoint)?;
        let hub = Arc::new(Hub::default());
        let (tx, rx) = mpsc::channel();

        // The controller is created on, and never leaves, the worker thread.
        let (worker_tx, worker_hub) = (tx.clone(), hub.clone());
        std::thread::Builder::new()
            .name("lamzud-device".into())
            .spawn(move || {
                worker::Worker::new(backend, rx, worker_tx, worker_hub, timings).run()
            })?;

        let server = Arc::new(server::Server::new(
            hub.clone(),
            tx.clone(),
            agent_version.to_string(),
        ));
        std::thread::Builder::new()
            .name("lamzud-accept".into())
            .spawn(move || server.accept_loop(listener))?;

        log::info!("listening on {endpoint}");
        Ok(Self { hub, worker: tx })
    }

    /// Shared state (snapshot, devices, watchers).
    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// Queue a write from the agent itself (the tray). The result arrives
    /// as `state.changed`; failures are logged.
    pub fn set(&self, profile: Option<u8>, change: Change) {
        let _ = self.worker.send(WorkerMsg::Set {
            profile,
            change,
            origin: None,
            reply: None,
        });
    }

    /// Write and wait for the result.
    pub fn set_blocking(&self, profile: Option<u8>, change: Change) -> Result<SetResult, RpcError> {
        let (reply, rx) = mpsc::channel();
        let _ = self.worker.send(WorkerMsg::Set {
            profile,
            change,
            origin: None,
            reply: Some(reply),
        });
        rx.recv().unwrap_or_else(|_| {
            Err(RpcError::new(
                lamzu_ipc::ErrorCode::Internal,
                "device worker stopped",
            ))
        })
    }

    /// Stop the device worker (the listener stays until process exit).
    pub fn shutdown(&self) {
        let _ = self.worker.send(WorkerMsg::Shutdown);
    }
}
