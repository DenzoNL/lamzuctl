//! lamzuctl - Control utility for Lamzu gaming mice
//!
//! This library provides functionality for communicating with Lamzu gaming mice
//! over HID, allowing you to read and modify device settings.

mod controller;
mod device;
mod device_db;
mod error;
mod events;
#[cfg(feature = "fake-device")]
pub mod fake;
mod lock;
mod protocol;
pub mod rules;
mod state;
mod transport;
mod types;

// Re-export public API
pub use controller::DeviceController;
pub use device::{
    COMMAND_USAGE, DeviceInfo, EVENT_USAGE, find_event_interface, list_devices, list_interfaces,
    select_device,
};
pub use device_db::*;
pub use error::{Error, Result};
pub use events::{DeviceEvent, EVENT_REPORT_ID};
pub use state::{DeviceState, EventEffect, ProfileState, SettingEffect};
pub use transport::{HidTransport, Transport};
pub use types::*;
