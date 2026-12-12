//! Where devices come from: real HID devices, or the simulated mouse.

use lamzu_core::{
    DeviceController, HidTransport, Result, Transport, find_event_interface, list_devices,
    lookup_device, select_device,
};
use lamzu_ipc::{Capabilities, DeviceInfo};

/// An opened device: the command controller, owned by the device worker,
/// and the event handle, owned by the event thread.
pub struct Opened<C: Transport, E> {
    /// What clients see in `devices.list`.
    pub info: DeviceInfo,
    /// Command channel.
    pub controller: DeviceController<C>,
    /// Push-event channel (FFA0:0001), when the device has one.
    pub events: Option<E>,
}

/// A source of devices.
pub trait Backend: Send + 'static {
    /// Command transport.
    type Cmd: Transport;
    /// Event transport (read with [`Transport::read_timeout`]).
    type Events: Transport + Send + 'static;

    /// Find and open a device. `Ok(None)` when none is present.
    fn open(&mut self) -> Result<Option<Opened<Self::Cmd, Self::Events>>>;
}

/// Build the IPC description of a USB device.
pub fn device_info(vendor_id: u16, product_id: u16, product: Option<String>) -> DeviceInfo {
    let known = lookup_device(vendor_id, product_id);
    let model = known.and_then(|d| d.model());
    DeviceInfo {
        id: format!("{vendor_id:04x}:{product_id:04x}"),
        model: model.map(|m| m.name.to_string()),
        product,
        connection: known.map(|d| d.connection),
        vendor_id,
        product_id,
        capabilities: model
            .zip(known)
            .map(|(m, d)| Capabilities::from_core(&m.capabilities, d.connection)),
    }
}

/// Real devices through hidapi.
#[derive(Default)]
pub struct HidBackend;

impl Backend for HidBackend {
    type Cmd = HidTransport;
    type Events = HidTransport;

    fn open(&mut self) -> Result<Option<Opened<HidTransport, HidTransport>>> {
        let devices = list_devices()?;
        if devices.is_empty() {
            return Ok(None);
        }
        // With several (wired + dongle), probe for the one that answers.
        let device = select_device(&devices, None)?;
        let mut controller = DeviceController::new()?;
        controller.connect_path(&device.path)?;
        let events = match find_event_interface(device)? {
            Some(iface) => match HidTransport::open(&iface.path) {
                Ok(t) => Some(t),
                Err(e) => {
                    log::warn!("cannot open event interface: {e}; falling back to polling");
                    None
                }
            },
            None => {
                log::warn!("no event interface found; falling back to polling");
                None
            }
        };
        Ok(Some(Opened {
            info: device_info(
                device.vendor_id,
                device.product_id,
                device.product_string.clone(),
            ),
            controller,
            events,
        }))
    }
}

/// The simulated Maya X (`lamzud --mock`, tests).
#[cfg(feature = "fake-device")]
pub struct FakeBackend {
    mouse: lamzu_core::fake::FakeMouse,
}

#[cfg(feature = "fake-device")]
impl FakeBackend {
    /// Serve `mouse`; keep a clone to drive it (sleep, events, unplug).
    pub fn new(mouse: lamzu_core::fake::FakeMouse) -> Self {
        Self { mouse }
    }
}

#[cfg(feature = "fake-device")]
impl Backend for FakeBackend {
    type Cmd = lamzu_core::fake::FakeMouse;
    type Events = lamzu_core::fake::FakeEvents;

    fn open(&mut self) -> Result<Option<Opened<Self::Cmd, Self::Events>>> {
        if self.mouse.is_unplugged() {
            return Ok(None);
        }
        let (vid, pid) = lamzu_core::fake::FAKE_USB_IDS;
        Ok(Some(Opened {
            info: device_info(vid, pid, Some("Simulated Maya X".into())),
            controller: self.mouse.controller(),
            events: Some(self.mouse.events()),
        }))
    }
}
