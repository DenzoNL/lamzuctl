//! List every HID interface of every connected Lamzu device.
//!
//! Sends nothing and opens nothing: this is OS enumeration only (the same
//! data `lamzuctl list` uses, without collapsing each device to its command
//! interface). Useful when adding a model: it shows the VID/PID of the mouse
//! and its receiver(s) and which usage pages they expose.
//!
//! Usage:
//!
//! ```text
//! cargo run -p lamzu-core --example interfaces
//! ```
//!
//! Bootloader-mode devices whose PID is 0xB0xx are skipped, as everywhere
//! in lamzu-core.

use lamzu_core::{COMMAND_USAGE, EVENT_USAGE, lookup_device};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut interfaces = lamzu_core::list_interfaces()?;
    if interfaces.is_empty() {
        println!("No Lamzu HID interfaces found.");
        return Ok(());
    }
    interfaces.sort_by_key(|i| {
        let serial = i.serial_number.clone();
        (i.vendor_id, i.product_id, serial, i.interface_number)
    });

    for i in &interfaces {
        let usage = (i.usage_page, i.usage);
        let role = if usage == COMMAND_USAGE {
            "commands"
        } else if usage == EVENT_USAGE {
            "events"
        } else {
            ""
        };
        let known = lookup_device(i.vendor_id, i.product_id).map_or("not in device_db", |d| d.name);
        println!(
            "{:04x}:{:04x}  if {:<4} usage {:04x}:{:04x}  {:<8}  {}  [{}]",
            i.vendor_id,
            i.product_id,
            i.interface_number
                .map_or_else(|| "?".to_string(), |n| n.to_string()),
            i.usage_page,
            i.usage,
            role,
            i.product_string.as_deref().unwrap_or("-"),
            known,
        );
        println!("           {}", i.path);
    }
    Ok(())
}
