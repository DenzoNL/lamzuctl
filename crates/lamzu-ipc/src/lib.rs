//! IPC protocol v1 between `lamzud` (the agent) and its clients: the GUI,
//! the Stream Deck plugin, the tray and the CLI (SPEC §5).
//!
//! - **Wire format:** newline-delimited JSON-RPC 2.0, one message per line
//!   ([`codec`]). Unknown fields are ignored everywhere so older clients
//!   keep working against newer agents.
//! - **Messages:** typed params/results in [`messages`]. Device data reuses
//!   `lamzu-core`'s types (`DeviceState`, `Setting`, ...) with its `serde`
//!   feature.
//! - **Errors:** [`RpcError`] with a stable string code ([`ErrorCode`]) in
//!   `error.data.code`.
//! - **Transport:** named pipe / Unix socket, see [`endpoint`].
//! - **Client:** the blocking [`Client`]. The codec does no I/O of its own
//!   beyond reading lines from a `BufRead`, so an async client can reuse it.

pub mod client;
pub mod codec;
pub mod endpoint;
mod error;
pub mod messages;

pub use client::{Client, ClientError, Notification};
pub use codec::{Message, read_line};
pub use error::{ErrorCode, ErrorData, RpcError};
pub use messages::*;

/// Protocol version. Any mismatch between client and agent is reported as
/// "Update lamzuctl" (SPEC §5).
pub const PROTO_VERSION: u32 = 1;
