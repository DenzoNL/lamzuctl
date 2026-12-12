//! The gpui-free half of the lamzuctl desktop app.
//!
//! - [`agent`]: the connection to `lamzud` on a background thread (blocking
//!   `lamzu-ipc` client), reporting [`agent::AgentEvent`]s to a sink.
//! - [`model`]: the view-model. It turns snapshots into rows, applies the
//!   capability rules, tracks per-row write state (SPEC §7.1), the undo
//!   stack and external-change highlights. Time is passed in, so all of it
//!   is unit-testable without a window.
//!
//! The binary (`main.rs`) adds the gpui views on top.

pub mod agent;
pub mod model;
