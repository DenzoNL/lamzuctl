//! Method names, parameters and results of protocol v1 (SPEC §5).
//!
//! | Method | Params | Result |
//! |---|---|---|
//! | `hello` | [`HelloParams`] | [`HelloResult`] |
//! | `devices.list` | — | `Vec<`[`DeviceInfo`]`>` |
//! | `state.get` | [`DeviceParams`] | [`Snapshot`] |
//! | `subscribe` | [`SubscribeParams`] | `null` |
//! | `visibility` | [`VisibilityParams`] | `null` |
//! | `set` | [`SetParams`] | [`SetResult`] (snapshot after read-back) |
//! | `refresh` | [`DeviceParams`] | [`Snapshot`] |
//! | `agent.shutdown` | — | `null` (then the agent exits) |
//!
//! Notifications (agent → client, only after `subscribe`):
//! `state.changed` ([`StateChanged`]) and `devices.changed`
//! ([`DevicesChanged`]) for the subscribed topics, and
//! `agent.shutting_down` ([`ShuttingDown`]) to every subscriber, whatever
//! its topics, when the agent quits on purpose (tray "Quit" or
//! `agent.shutdown`). A client that sees it must not restart the agent on
//! its own.
//!
//! Every struct ignores unknown fields and gives new optional fields a
//! default, so either side can be newer.

use lamzu_core::{Connection, DeviceState, Setting};
use serde::{Deserialize, Serialize};

/// Method and notification names.
pub mod method {
    /// Handshake; must be the first request.
    pub const HELLO: &str = "hello";
    /// List devices.
    pub const DEVICES_LIST: &str = "devices.list";
    /// Current snapshot of a device.
    pub const STATE_GET: &str = "state.get";
    /// Start receiving notifications.
    pub const SUBSCRIBE: &str = "subscribe";
    /// Update this client's visibility (drives the poll scheduler).
    pub const VISIBILITY: &str = "visibility";
    /// Write one setting.
    pub const SET: &str = "set";
    /// Force a full re-read.
    pub const REFRESH: &str = "refresh";
    /// Ask the agent to quit (`lamzuctl agent stop`, installers). Answered
    /// before the agent announces [`AGENT_SHUTTING_DOWN`] and exits.
    pub const AGENT_SHUTDOWN: &str = "agent.shutdown";
    /// Notification: a device's state changed.
    pub const STATE_CHANGED: &str = "state.changed";
    /// Notification: the device list changed.
    pub const DEVICES_CHANGED: &str = "devices.changed";
    /// Notification: the agent is quitting on purpose; don't restart it.
    pub const AGENT_SHUTTING_DOWN: &str = "agent.shutting_down";
}

/// Subscription topics.
pub mod topic {
    /// `state.changed` notifications.
    pub const STATE: &str = "state";
    /// `devices.changed` notifications.
    pub const DEVICES: &str = "devices";
}

/// Client kinds sent in `hello` (informational; any string is accepted).
pub mod client_kind {
    /// The GUI.
    pub const APP: &str = "app";
    /// The Stream Deck plugin.
    pub const STREAMDECK: &str = "streamdeck";
    /// The CLI.
    pub const CLI: &str = "cli";
}

/// `hello` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloParams {
    /// The client's [`crate::PROTO_VERSION`].
    pub proto: u32,
    /// What kind of client this is (see [`client_kind`]).
    pub client: String,
    /// The client's version string.
    pub version: String,
}

/// `hello` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloResult {
    /// The agent's protocol version.
    pub proto: u32,
    /// The agent's version string.
    pub agent_version: String,
    /// ID the agent assigned to this connection; `state.changed` carries it
    /// as `origin_client` for changes this client caused.
    #[serde(default)]
    pub client_id: u64,
}

/// What a model supports, flattened for the device's connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    /// Highest DPI value.
    pub max_dpi: u16,
    /// Maximum number of DPI stages.
    pub max_dpi_stages: u8,
    /// Number of onboard profiles.
    pub profiles: u8,
    /// Polling rates (Hz) selectable over this connection.
    pub polling_rates: Vec<u16>,
    /// Lift-off distance options (mm).
    pub lod_mm: Vec<f32>,
    /// Sleep timeout options (s).
    pub sleep_times_s: Vec<u16>,
    /// 20K FPS mode.
    #[serde(default)]
    pub extreme_20k_fps: bool,
    /// Angle tune.
    #[serde(default)]
    pub angle_tune: bool,
    /// Separate X/Y DPI.
    #[serde(default)]
    pub xy_split: bool,
}

impl Capabilities {
    /// Flatten `lamzu-core`'s capability entry for one connection.
    pub fn from_core(caps: &lamzu_core::Capabilities, connection: Connection) -> Self {
        Self {
            max_dpi: caps.max_dpi,
            max_dpi_stages: caps.max_dpi_stages,
            profiles: caps.profiles,
            polling_rates: caps.polling_rates(connection).to_vec(),
            lod_mm: caps.lod_mm.to_vec(),
            sleep_times_s: caps.sleep_times_s.to_vec(),
            extreme_20k_fps: caps.extreme_20k_fps,
            angle_tune: caps.angle_tune,
            xy_split: caps.xy_split,
        }
    }
}

/// One device known to the agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Stable ID for `device` parameters, `"vid:pid"` in hex (plus
    /// `":serial"` when the device reports one).
    pub id: String,
    /// Model name from the device database.
    #[serde(default)]
    pub model: Option<String>,
    /// USB product string.
    #[serde(default)]
    pub product: Option<String>,
    /// Wired or which dongle.
    #[serde(default)]
    pub connection: Option<Connection>,
    /// USB vendor ID.
    pub vendor_id: u16,
    /// USB product ID.
    pub product_id: u16,
    /// Model capabilities, when the model is known.
    #[serde(default)]
    pub capabilities: Option<Capabilities>,
}

/// Whether the mouse itself is reachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// The mouse answers.
    Connected,
    /// The receiver is there, the mouse does not answer (asleep, off, out
    /// of range). `state` holds the last known values, if any.
    Asleep,
    /// The device went away. `state` holds the last known values.
    Disconnected,
}

/// A device's state as the agent knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Device ID (see [`DeviceInfo::id`]).
    pub device: String,
    /// Whether the mouse answers.
    pub link: Link,
    /// Last full state read (patched by events and writes since). `None`
    /// when the mouse has never been read, e.g. asleep since the agent
    /// started.
    #[serde(default)]
    pub state: Option<DeviceState>,
}

/// Params naming an optional device (default: the current one).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceParams {
    /// Device ID; omit for the current device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

fn all_topics() -> Vec<String> {
    vec![topic::STATE.to_string(), topic::DEVICES.to_string()]
}

/// `subscribe` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubscribeParams {
    /// Topics (see [`topic`]); default both.
    #[serde(default = "all_topics")]
    pub topics: Vec<String>,
    /// Whether this client currently shows device state to the user.
    #[serde(default)]
    pub visible: bool,
}

/// `visibility` params.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisibilityParams {
    /// Whether this client currently shows device state to the user.
    pub visible: bool,
}

/// A change requested with `set`: a per-profile [`Setting`] or a switch of
/// the active profile.
///
/// JSON: `{"ActiveProfile": 2}`, or the setting itself, e.g.
/// `{"PollingRate": 4000}`, `{"MotionSync": true}`,
/// `{"DpiColor": {"stage": 1, "rgb": {"r": 255, "g": 0, "b": 0}}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Change {
    /// Make a profile (1-based) the active one.
    ActiveProfile(u8),
    /// Write a setting to a profile.
    #[serde(untagged)]
    Setting(Setting),
}

/// `set` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetParams {
    /// Device ID; omit for the current device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Profile to write (1-based); default the active profile. Ignored for
    /// [`Change::ActiveProfile`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<u8>,
    /// What to change.
    pub change: Change,
}

/// `set` result: the snapshot after read-back, plus the change as the
/// device reports it (which also covers settings of inactive profiles,
/// which the snapshot does not hold).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetResult {
    /// The snapshot after the write.
    #[serde(flatten)]
    pub snapshot: Snapshot,
    /// The profile that was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<u8>,
    /// The value read back from the device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<Change>,
}

/// Why a `state.changed` was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// A scheduled read, discovery, or a `refresh`.
    Poll,
    /// A `set` from a client (see `origin_client`) or the tray.
    Write,
    /// A push event from the mouse.
    Event,
}

/// `state.changed` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateChanged {
    /// The new snapshot.
    #[serde(flatten)]
    pub snapshot: Snapshot,
    /// Why it changed.
    pub cause: Cause,
    /// For `cause: write`, the `client_id` of the writer (absent for the
    /// tray).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_client: Option<u64>,
}

/// `devices.changed` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevicesChanged {
    /// All devices now known.
    pub devices: Vec<DeviceInfo>,
}

/// Why the agent is quitting (see [`ShuttingDown::reason`]).
pub mod shutdown_reason {
    /// An `agent.shutdown` request (`lamzuctl agent stop`, an installer).
    pub const REQUEST: &str = "request";
    /// "Quit" in the tray menu.
    pub const TRAY: &str = "tray";
}

/// `agent.shutting_down` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShuttingDown {
    /// Why (see [`shutdown_reason`]; informational, any string).
    #[serde(default)]
    pub reason: String,
}
