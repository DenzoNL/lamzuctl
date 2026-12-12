//! Print every input report the mouse pushes on its event interface.
//!
//! Read-only: this opens the vendor event interface (usage page 0xFFA0,
//! usage 0x0001, MI_01) and only reads from it. It never sends a command.
//!
//! Usage:
//!
//! ```text
//! cargo run -p lamzu-core --example listen [-- <device>]
//! ```
//!
//! `<device>` is the same selector as `lamzuctl --device` (index from
//! `lamzuctl list`, PID such as 001e, or a name substring). Stop with Ctrl+C.

use std::time::Instant;

use lamzu_core::{DeviceEvent, HidTransport, Transport};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let selector = std::env::args().nth(1);

    let devices = lamzu_core::list_devices()?;
    // Without a selector take the first device rather than letting
    // select_device probe each one (that probe sends a profile query).
    let device = match selector.as_deref() {
        Some(sel) => lamzu_core::select_device(&devices, Some(sel))?,
        None => {
            if devices.len() > 1 {
                eprintln!("Several devices found; using the first. Pass a selector to choose.");
            }
            devices.first().ok_or(lamzu_core::Error::NotFound)?
        }
    };
    let name = device.product_string.as_deref().unwrap_or("Lamzu device");

    let Some(events) = lamzu_core::find_event_interface(device)? else {
        eprintln!(
            "No event interface (usage page 0xFFA0, usage 0x0001) found for {name} \
             ({:04x}:{:04x}). Interfaces of all Lamzu devices:",
            device.vendor_id, device.product_id
        );
        for i in lamzu_core::list_interfaces()? {
            eprintln!(
                "  {:04x}:{:04x} interface {:?} usage {:04x}:{:04x}  {}",
                i.vendor_id, i.product_id, i.interface_number, i.usage_page, i.usage, i.path
            );
        }
        std::process::exit(1);
    };

    let transport = HidTransport::open(&events.path)?;

    println!(
        "Listening for events from {name} ({:04x}:{:04x})",
        device.vendor_id, device.product_id
    );
    println!("  interface: {}", events.path);
    println!();
    println!("Read-only: nothing is sent to the device. Try, one at a time:");
    println!("  1. press the DPI button on the mouse (a few times)");
    println!("  2. switch profile on the mouse, if it has a button combo for it");
    println!("  3. plug in the charging cable, then unplug it");
    println!("  4. leave the mouse alone until it sleeps, then move it to wake it");
    println!("Each report is printed as: seconds since start, raw hex, decoded event.");
    println!("Press Ctrl+C to stop.");
    println!();

    let start = Instant::now();
    let mut buf = [0u8; 65];
    loop {
        let len = transport.read_timeout(&mut buf, 1000)?;
        if len == 0 {
            continue;
        }
        let report = &buf[..len];
        let hex: Vec<String> = report.iter().map(|b| format!("{b:02x}")).collect();
        let decoded = match DeviceEvent::parse(report) {
            Some(event) => format!("{event:?}"),
            None => "(not an event report)".to_string(),
        };
        println!(
            "{:>9.3}s  {}  {}",
            start.elapsed().as_secs_f64(),
            hex.join(" "),
            decoded
        );
    }
}
