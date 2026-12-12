//! Device discovery and selection

use hidapi::HidApi;

use crate::controller::DeviceController;
use crate::device_db::is_lamzu_vendor;
use crate::error::{Error, Result};

/// Information about a detected device
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    /// Vendor ID
    pub vendor_id: u16,
    /// Product ID
    pub product_id: u16,
    /// Product string
    pub product_string: Option<String>,
    /// Manufacturer string
    pub manufacturer_string: Option<String>,
    /// Serial number
    pub serial_number: Option<String>,
    /// Device path (the control interface path for HID communication)
    pub path: String,
    /// Interface number extracted from path
    pub interface_number: Option<u8>,
    /// Usage page (if available)
    pub usage_page: u16,
    /// Usage (if available)
    pub usage: u16,
}

/// Create a [`HidApi`] context configured for shared device access.
///
/// On macOS hidapi opens devices exclusively by default, so a second process
/// (CLI next to the Stream Deck plugin, or a future background agent) could
/// not open the mouse at all. Switch to non-exclusive opens there; on other
/// platforms device opens are already shared. Cross-process transactions are
/// serialized by the lock in the `lock` module instead.
pub(crate) fn new_hid_api() -> Result<HidApi> {
    let api = HidApi::new()?;
    #[cfg(target_os = "macos")]
    api.set_open_exclusive(false);
    Ok(api)
}

/// Extract interface number from Windows HID path
/// e.g., "\\?\HID#VID_373E&PID_001E&MI_02#..." -> Some(2)
fn extract_interface_number(path: &str) -> Option<u8> {
    // Look for MI_XX pattern in the path
    let path_upper = path.to_uppercase();
    if let Some(mi_pos) = path_upper.find("MI_") {
        let after_mi = &path_upper[mi_pos + 3..];
        // Extract the two hex digits after MI_
        if after_mi.len() >= 2
            && let Ok(num) = u8::from_str_radix(&after_mi[..2], 16)
        {
            return Some(num);
        }
    }
    None
}

/// Usage page / usage of the command interface (MI_02): 64-byte feature
/// report, no report IDs.
pub const COMMAND_USAGE: (u16, u16) = (0xFFFF, 0x0000);

/// Usage page / usage of the event interface (one collection of MI_01):
/// input report ID 4 carries push events (see [`crate::DeviceEvent`]).
pub const EVENT_USAGE: (u16, u16) = (0xFFA0, 0x0001);

/// Bootloader-mode PIDs on VID 0x37B0 that don't follow the 0xB0xx pattern,
/// from the official web app's model table (`DeviceBLPID`,
/// `Receiver*BLPID`). Mice: TACHI, INCA, Maya, PARO, THORN, THORN V2 (54H20),
/// ORCUS. Receivers: 8K, 1K and the 54H20 8K receivers.
///
/// Not listed: the LM20 models, whose bootloader PID equals their normal PID
/// (0x0044, 0x0048, ...), so no PID check can tell them apart.
const BOOTLOADER_37B0: &[u16] = &[
    0x0006, 0x0008, 0x000A, 0x0012, 0x0018, 0x0041, 0x0043, // mice
    0x0002, 0x0004, 0x002F, 0x0033, 0x0037, // receivers
];

/// Bootloader-mode devices (e.g. 373E:B01C mouse, 373E:B01E dongle,
/// 37B0:0006 TACHI) must never be opened by this library.
fn is_bootloader(vid: u16, pid: u16) -> bool {
    pid & 0xFF00 == 0xB000 || (vid == 0x37B0 && BOOTLOADER_37B0.contains(&pid))
}

impl DeviceInfo {
    fn physical_key(&self) -> (u16, u16, String) {
        (
            self.vendor_id,
            self.product_id,
            self.serial_number.clone().unwrap_or_default(),
        )
    }

    fn has_usage(&self, (page, usage): (u16, u16)) -> bool {
        self.usage_page == page && self.usage == usage
    }
}

/// Enumerate all HID interfaces/collections of connected Lamzu devices
/// (unfiltered, except that bootloader-mode devices are skipped).
pub fn list_interfaces() -> Result<Vec<DeviceInfo>> {
    let api = new_hid_api()?;

    let mut devices = Vec::new();

    for device in api.device_list() {
        // Filter for Lamzu devices (check all known vendor IDs)
        if is_lamzu_vendor(device.vendor_id())
            && !is_bootloader(device.vendor_id(), device.product_id())
        {
            let path = device.path().to_string_lossy().to_string();
            devices.push(DeviceInfo {
                vendor_id: device.vendor_id(),
                product_id: device.product_id(),
                product_string: device.product_string().map(|s| s.to_string()),
                manufacturer_string: device.manufacturer_string().map(|s| s.to_string()),
                serial_number: device.serial_number().map(|s| s.to_string()),
                interface_number: device
                    .interface_number()
                    .try_into()
                    .ok()
                    .or_else(|| extract_interface_number(&path)),
                usage_page: device.usage_page(),
                usage: device.usage(),
                path,
            });
        }
    }

    Ok(devices)
}

/// Pick one interface per physical device, by preference.
fn pick_per_device(all: &[DeviceInfo], prefs: &[&dyn Fn(&DeviceInfo) -> bool]) -> Vec<DeviceInfo> {
    let mut seen = std::collections::HashSet::new();
    let mut picked = Vec::new();
    for pref in prefs {
        for device in all.iter().filter(|d| pref(d)) {
            if seen.insert(device.physical_key()) {
                picked.push(device.clone());
            }
        }
    }
    picked
}

/// Enumerate connected Lamzu devices, one entry per physical device.
///
/// Each physical device exposes several HID interfaces; the returned entry
/// is the command interface: usage page/usage [`COMMAND_USAGE`] where the
/// platform reports usages, else interface 2 (MI_02), else any interface.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    Ok(select_command_interfaces(&list_interfaces()?))
}

fn select_command_interfaces(all: &[DeviceInfo]) -> Vec<DeviceInfo> {
    pick_per_device(
        all,
        &[
            &|d: &DeviceInfo| d.has_usage(COMMAND_USAGE),
            &|d: &DeviceInfo| d.interface_number == Some(2),
            &|_: &DeviceInfo| true,
        ],
    )
}

/// Find the event (push notification) interface of the same physical
/// device as `device` (an entry from [`list_devices`]).
///
/// Matches usage page/usage [`EVENT_USAGE`] (Windows, macOS). On Linux,
/// where each interface is one hidraw node whose usage is that of its first
/// collection, falls back to interface 1 (MI_01).
pub fn find_event_interface(device: &DeviceInfo) -> Result<Option<DeviceInfo>> {
    Ok(select_event_interface(&list_interfaces()?, device))
}

fn select_event_interface(all: &[DeviceInfo], device: &DeviceInfo) -> Option<DeviceInfo> {
    let key = device.physical_key();
    let same: Vec<_> = all.iter().filter(|d| d.physical_key() == key).collect();
    same.iter()
        .find(|d| d.has_usage(EVENT_USAGE))
        .or_else(|| {
            // hidraw reports only the first collection's usage per node, so
            // the event collection hides behind MI_01's consumer usage.
            if cfg!(target_os = "linux") {
                same.iter().find(|d| d.interface_number == Some(1))
            } else {
                None
            }
        })
        .map(|d| (*d).clone())
}

/// Probe a device to check if it responds with valid data
///
/// This is used when multiple devices are found (e.g., both wired and dongle
/// connections) to auto-select the one that's actually active. A device that's
/// connected but not in use (e.g., dongle when mouse is in wired mode) keeps
/// answering "not ready", failing this check.
fn probe_device(device: &DeviceInfo) -> bool {
    // `connect_path` also takes the cross-process lock.
    DeviceController::new()
        .and_then(|mut c| {
            c.connect_path(&device.path)?;
            c.is_mouse_responding()
        })
        .unwrap_or(false)
}

/// Select a device from the list based on a selector string
///
/// Selector can be:
/// - Index (1-based, e.g., "1", "2")
/// - PID in hex (e.g., "001c", "0x001E")
/// - Name substring (case-insensitive, e.g., "wired", "dongle")
///
/// If no selector is provided and multiple devices exist, probes each device
/// to find one that responds with valid data.
pub fn select_device<'a>(
    devices: &'a [DeviceInfo],
    selector: Option<&str>,
) -> Result<&'a DeviceInfo> {
    if devices.is_empty() {
        return Err(Error::NotFound);
    }

    match selector {
        Some(sel) => {
            // Try index (1-based)
            if let Ok(idx) = sel.parse::<usize>() {
                return idx
                    .checked_sub(1)
                    .and_then(|i| devices.get(i))
                    .ok_or_else(|| {
                        Error::InvalidArgument(format!(
                            "device index {idx} out of range (1-{})",
                            devices.len()
                        ))
                    });
            }
            // Try PID (hex)
            let sel_clean = sel.trim_start_matches("0x").trim_start_matches("0X");
            if let Ok(pid) = u16::from_str_radix(sel_clean, 16)
                && let Some(d) = devices.iter().find(|d| d.product_id == pid)
            {
                return Ok(d);
            }
            // Try name substring (case-insensitive)
            let sel_lower = sel.to_lowercase();
            if let Some(d) = devices.iter().find(|d| {
                d.product_string
                    .as_ref()
                    .map(|s| s.to_lowercase().contains(&sel_lower))
                    .unwrap_or(false)
            }) {
                return Ok(d);
            }
            Err(Error::InvalidArgument(format!(
                "no device matching '{sel}' found"
            )))
        }
        None => {
            // With multiple devices (e.g. wired + dongle), prefer the one that
            // actually responds; otherwise fall back to the first.
            if devices.len() > 1
                && let Some(d) = devices.iter().find(|d| probe_device(d))
            {
                return Ok(d);
            }
            Ok(&devices[0])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(pid: u16, serial: &str, interface: u8, usage: (u16, u16)) -> DeviceInfo {
        DeviceInfo {
            vendor_id: 0x373E,
            product_id: pid,
            product_string: None,
            manufacturer_string: None,
            serial_number: Some(serial.into()),
            path: format!("{pid:04x}-{serial}-{interface}-{:04x}", usage.0),
            interface_number: Some(interface),
            usage_page: usage.0,
            usage: usage.1,
        }
    }

    /// The Maya X 8K dongle's collections on Windows (HidP_GetCaps).
    fn dongle_8k(serial: &str) -> Vec<DeviceInfo> {
        vec![
            iface(0x001E, serial, 0, (0x0001, 0x0002)),
            iface(0x001E, serial, 1, (0x000C, 0x0001)),
            iface(0x001E, serial, 1, (0x0001, 0x0080)),
            iface(0x001E, serial, 1, (0x0001, 0x0006)),
            iface(0x001E, serial, 1, EVENT_USAGE),
            iface(0x001E, serial, 1, (0xFFFF, 0x0001)),
            iface(0x001E, serial, 2, COMMAND_USAGE),
        ]
    }

    #[test]
    fn command_and_event_interfaces() {
        let mut all = dongle_8k("A");
        all.extend(dongle_8k("B"));
        let cmds = select_command_interfaces(&all);
        assert_eq!(cmds.len(), 2);
        assert!(cmds.iter().all(|d| d.has_usage(COMMAND_USAGE)));

        let events = select_event_interface(&all, &cmds[1]).unwrap();
        assert!(events.has_usage(EVENT_USAGE));
        assert_eq!(events.serial_number.as_deref(), Some("B"));
    }

    #[test]
    fn linux_style_fallbacks() {
        // hidraw: one node per interface, usage of its first collection.
        let all = vec![
            iface(0x001E, "A", 0, (0x0001, 0x0002)),
            iface(0x001E, "A", 1, (0x000C, 0x0001)),
            iface(0x001E, "A", 2, COMMAND_USAGE),
        ];
        let cmds = select_command_interfaces(&all);
        assert_eq!(cmds[0].interface_number, Some(2));
        if cfg!(target_os = "linux") {
            let ev = select_event_interface(&all, &cmds[0]).unwrap();
            assert_eq!(ev.interface_number, Some(1));
        }
    }

    #[test]
    fn bootloader_pids() {
        assert!(is_bootloader(0x373E, 0xB01C));
        assert!(is_bootloader(0x373E, 0xB01E));
        assert!(!is_bootloader(0x373E, 0x001E));
        assert!(is_bootloader(0x37B0, 0x0006));
        assert!(is_bootloader(0x37B0, 0x0002));
        assert!(is_bootloader(0x37B0, 0x0037));
        assert!(!is_bootloader(0x37B0, 0x0005));
        assert!(!is_bootloader(0x37B0, 0x001F));
    }

    fn dev(pid: u16, name: &str) -> DeviceInfo {
        DeviceInfo {
            vendor_id: 0x373E,
            product_id: pid,
            product_string: Some(name.to_string()),
            manufacturer_string: None,
            serial_number: None,
            path: String::new(),
            interface_number: Some(2),
            usage_page: 0,
            usage: 0,
        }
    }

    #[test]
    fn interface_number_from_path() {
        let path = r"\?\HID#VID_373E&PID_001E&MI_02#9&189fb621&0&0000#{4d1e55b2}";
        assert_eq!(extract_interface_number(path), Some(2));
        assert_eq!(
            extract_interface_number(r"\?\HID#VID_373E&PID_001E#x"),
            None
        );
    }

    #[test]
    fn select_by_index_name_and_pid() {
        let devices = [dev(0x001C, "Maya X Wired"), dev(0x001E, "Maya X 8K Dongle")];
        assert_eq!(
            select_device(&devices, Some("2")).unwrap().product_id,
            0x001E
        );
        assert!(select_device(&devices, Some("0")).is_err());
        assert!(select_device(&devices, Some("3")).is_err());
        assert_eq!(
            select_device(&devices, Some("dongle")).unwrap().product_id,
            0x001E
        );
        assert_eq!(
            select_device(&devices, Some("0x001c")).unwrap().product_id,
            0x001C
        );
        assert!(select_device(&devices, Some("nothing")).is_err());
        assert!(select_device(&[], None).is_err());
    }
}
