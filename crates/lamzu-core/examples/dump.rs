//! Read every per-profile setting of one profile and print the raw replies.
//!
//! Read-only: only read commands (opcode bit 7 set) are sent. Useful for
//! capturing fixtures and for snapshotting a profile before experiments.
//!
//! Usage:
//!
//! ```text
//! cargo run -p lamzu-core --example dump -- <profile> [<device>]
//! ```
//!
//! Prints one line per command: the name, the reply bytes from the status
//! byte on (hidapi index 1..), and the decoded value; then a one-line
//! summary.

use lamzu_core::DeviceController;

/// (name, category, opcode, length byte, extra param after the profile)
const READS: &[(&str, u8, u8, u8, Option<u8>)] = &[
    ("polling", 0x01, 0x80, 0x02, None),
    ("dpi_table", 0x01, 0x81, 0x0A, Some(6)),
    ("active_stage", 0x01, 0x82, 0x02, None),
    ("angle_snap", 0x01, 0x84, 0x02, None),
    ("lod", 0x01, 0x88, 0x02, None),
    ("motion_sync", 0x01, 0x89, 0x02, None),
    ("ripple", 0x01, 0x8A, 0x02, None),
    ("performance", 0x01, 0x8B, 0x02, None),
    ("xy_split", 0x01, 0x8D, 0x02, None),
    ("fps_20k", 0x01, 0x93, 0x02, None),
    ("angle_tune", 0x01, 0x94, 0x02, None),
    ("debounce", 0x00, 0x88, 0x02, None),
    ("sleep", 0x00, 0x87, 0x03, None),
    ("dpi_colors", 0x02, 0x81, 0x13, None),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let profile: u8 = args
        .next()
        .ok_or("usage: dump <profile> [<device>]")?
        .parse()?;
    lamzu_core::rules::check_profile(profile)?;
    let selector = args.next();

    let devices = lamzu_core::list_devices()?;
    let device = lamzu_core::select_device(&devices, selector.as_deref())?;
    let mut c = DeviceController::new()?;
    c.connect_path(&device.path)?;

    println!(
        "{:04x}:{:04x} active profile {}, dumping profile {profile}",
        device.vendor_id,
        device.product_id,
        c.get_profile()?
    );
    for &(name, category, opcode, len, extra) in READS {
        let mut params = vec![profile];
        params.extend(extra);
        let reply = c.read_raw(0x02, len, category, opcode, &params)?;
        let hex: Vec<String> = reply[1..].iter().map(|b| format!("{b:02x}")).collect();
        println!("{name:<13} {}", hex.join(" "));
    }

    let stages = c.get_dpi_stages(profile, 6)?;
    let summary = format!(
        "polling={} lod={} debounce={} sleep={:?} motion_sync={} angle_snap={} angle_tune={} \
         ripple={} performance={} fps_20k={} xy_split={} active_stage={} stages={:?} colors={:?}",
        c.get_polling_rate(profile)?,
        c.get_lod(profile)?,
        c.get_debounce_time(profile)?,
        c.get_sleep_time(profile)?,
        c.get_motion_sync(profile)?,
        c.get_angle_snap(profile)?,
        c.get_angle_tune(profile)?,
        c.get_ripple_control(profile)?,
        c.get_performance_mode(profile)?,
        c.get_extreme_20k_fps(profile)?,
        c.get_xy_split(profile)?,
        c.get_active_dpi_stage(profile)?,
        stages.iter().map(|s| (s.x, s.y)).collect::<Vec<_>>(),
        c.get_dpi_colors(profile, 6)?
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
    );
    println!("summary {summary}");
    Ok(())
}
