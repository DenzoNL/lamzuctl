//! lamzuctl - Control utility for Lamzu gaming mice
//!
//! This library provides functionality for communicating with Lamzu gaming mice
//! over HID, allowing you to read and modify device settings.

//!
//! Without the default `hid` feature only the data types, rules, device
//! database and event decoding are built (no hidapi): enough for IPC clients
//! such as the Stream Deck plugin, which never touch the device.

#[cfg(feature = "hid")]
mod controller;
#[cfg(feature = "hid")]
mod device;
mod device_db;
mod error;
mod events;
#[cfg(feature = "fake-device")]
pub mod fake;
#[cfg(feature = "hid")]
mod lock;
#[cfg_attr(not(feature = "hid"), allow(dead_code))]
mod protocol;
pub mod rules;
#[cfg(feature = "hid")]
mod settle;
mod state;
#[cfg(feature = "hid")]
mod transport;
mod types;

// Re-export public API
#[cfg(feature = "hid")]
pub use controller::DeviceController;
#[cfg(feature = "hid")]
pub use device::{
    COMMAND_USAGE, DeviceInfo, EVENT_USAGE, find_event_interface, list_devices, list_interfaces,
    select_device,
};
pub use device_db::*;
pub use error::{Error, Result};
pub use events::{DeviceEvent, EVENT_REPORT_ID};
#[cfg(feature = "hid")]
pub use settle::{LINK_UP_SETTLE, PROFILE_SWITCH_SETTLE, SettleHandle};
pub use state::{DeviceState, EventEffect, ProfileState, SettingEffect};
#[cfg(feature = "hid")]
pub use transport::{HidTransport, Transport};
pub use types::*;
