//! A simulated Lamzu mouse for tests and app development (feature
//! `fake-device`).
//!
//! [`FakeMouse`] answers the command protocol like a Maya X on its 8K
//! dongle: every per-profile setting lives in a register that writes update
//! and reads return, so set/read-back works. It can be put to sleep (mouse
//! commands then stay at status 0xA0, like the real dongle), unplugged, and
//! made to emit push events, which are read from the event handle returned
//! by [`FakeMouse::events`].
//!
//! Handles are cheap clones over shared state, so one can live in a device
//! worker thread, one in an event thread and one in a test.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::controller::DeviceController;
use crate::error::{Error, Result};
use crate::events::EVENT_REPORT_ID;
use crate::protocol::{
    CATEGORY_CONFIG, CATEGORY_GENERAL, CATEGORY_LIGHTING, DEVICE_ID_MOUSE, OP_GET_BATTERY,
    OP_GET_FIRMWARE_VERSION, OP_GET_PROFILE, OP_SET_PROFILE, STATUS_READY,
};
use crate::transport::Transport;

/// USB IDs the fake reports: a Maya X on its 8K dongle.
pub const FAKE_USB_IDS: (u16, u16) = (0x373E, 0x001E);

/// Status the dongle answers mouse commands with while the mouse sleeps.
const STATUS_NOT_READY: u8 = 0xA0;

/// (category, read opcode, profile) -> data after the profile echo.
type Registers = HashMap<(u8, u8, u8), Vec<u8>>;

struct Inner {
    registers: Registers,
    active_profile: u8,
    battery: u8,
    charging: bool,
    asleep: bool,
    unplugged: bool,
    /// Reply to the last command, returned by the next feature-report read.
    last_reply: Vec<u8>,
    /// Push events not yet read from the event handle.
    events: VecDeque<[u8; 9]>,
    /// Number of write commands received.
    writes: usize,
    /// How long each write command takes (to show write feedback in a UI).
    write_delay: Duration,
    /// Acknowledge writes without storing them, so read-back fails.
    reject_writes: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    event_ready: Condvar,
}

/// Command handle of a simulated mouse. Implements [`Transport`].
#[derive(Clone)]
pub struct FakeMouse {
    shared: Arc<Shared>,
}

/// Event handle of a simulated mouse: [`Transport::read_timeout`] returns
/// queued push events.
#[derive(Clone)]
pub struct FakeEvents {
    shared: Arc<Shared>,
}

fn stage_bytes(dpi: &[u16]) -> Vec<u8> {
    let mut out = vec![dpi.len() as u8];
    for slot in 0..6 {
        let v = dpi.get(slot).copied().unwrap_or(0);
        out.extend_from_slice(&v.to_be_bytes());
        out.extend_from_slice(&v.to_be_bytes());
    }
    out
}

impl Default for FakeMouse {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeMouse {
    /// An awake Maya X with three configured profiles, profile 1 active.
    pub fn new() -> Self {
        let mut registers = Registers::new();
        let polling = [0x01u8, 0x40, 0x80]; // 1000, 4000, 8000 Hz
        for p in 1..=3u8 {
            let mut set = |cat: u8, op: u8, data: Vec<u8>| {
                registers.insert((cat, op, p), data);
            };
            set(CATEGORY_CONFIG, 0x80, vec![polling[usize::from(p - 1)]]);
            set(
                CATEGORY_CONFIG,
                0x81,
                stage_bytes(&[400, 800, 1600, 3200, 6400][..usize::from(p + 2)]),
            );
            set(CATEGORY_CONFIG, 0x82, vec![2]);
            set(
                CATEGORY_LIGHTING,
                0x81,
                vec![
                    0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0xFF,
                    0x00, 0xFF, 0x00, 0xFF, 0xFF,
                ],
            );
            set(CATEGORY_CONFIG, 0x88, vec![0x01]); // LOD 1 mm
            set(CATEGORY_GENERAL, 0x88, vec![2]); // debounce 2 ms
            set(CATEGORY_GENERAL, 0x87, vec![0x00, 0x3C]); // sleep 60 s
            for op in [0x84, 0x89, 0x8A, 0x8B, 0x93, 0x94, 0x8D] {
                set(CATEGORY_CONFIG, op, vec![0]);
            }
        }
        Self {
            shared: Arc::new(Shared {
                inner: Mutex::new(Inner {
                    registers,
                    active_profile: 1,
                    battery: 100,
                    charging: false,
                    asleep: false,
                    unplugged: false,
                    last_reply: Vec::new(),
                    events: VecDeque::new(),
                    writes: 0,
                    write_delay: Duration::ZERO,
                    reject_writes: false,
                }),
                event_ready: Condvar::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.shared.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A controller over this fake, identified as a Maya X 8K dongle, with
    /// the protocol's waits disabled.
    pub fn controller(&self) -> DeviceController<FakeMouse> {
        DeviceController::with_transport(self.clone())
            .with_usb_ids(FAKE_USB_IDS.0, FAKE_USB_IDS.1)
            .without_delays()
    }

    /// The event handle (input reports on the FFA0:0001 interface).
    pub fn events(&self) -> FakeEvents {
        FakeEvents {
            shared: self.shared.clone(),
        }
    }

    fn push_event(&self, inner: &mut Inner, bytes: &[u8]) {
        let mut report = [0u8; 9];
        report[0] = EVENT_REPORT_ID;
        report[1..1 + bytes.len()].copy_from_slice(bytes);
        inner.events.push_back(report);
        self.shared.event_ready.notify_all();
    }

    /// Put the mouse to sleep (`04 06 00`) or wake it (`04 06 01`, followed
    /// by `04 A5 37 3E` like the real Maya X).
    pub fn set_asleep(&self, asleep: bool) {
        let mut inner = self.lock();
        inner.asleep = asleep;
        if asleep {
            self.push_event(&mut inner, &[0x06, 0x00]);
        } else {
            self.push_event(&mut inner, &[0x06, 0x01]);
            self.push_event(&mut inner, &[0xA5, 0x37, 0x3E]);
        }
    }

    /// Change the battery level and emit a battery event (`04 03`).
    pub fn set_battery(&self, percentage: u8, charging: bool) {
        let mut inner = self.lock();
        inner.battery = percentage;
        inner.charging = charging;
        self.push_event(&mut inner, &[0x03, percentage, u8::from(charging)]);
    }

    /// Battery level.
    pub fn battery(&self) -> u8 {
        self.lock().battery
    }

    /// Press the DPI button: cycle the active profile's stage and emit a
    /// DPI event (`04 01`).
    pub fn press_dpi_button(&self) {
        let mut inner = self.lock();
        let p = inner.active_profile;
        let table = inner.registers[&(CATEGORY_CONFIG, 0x81, p)].clone();
        let count = table[0].max(1);
        let stage = inner.registers[&(CATEGORY_CONFIG, 0x82, p)][0] % count + 1;
        inner
            .registers
            .insert((CATEGORY_CONFIG, 0x82, p), vec![stage]);
        let i = 1 + 4 * usize::from(stage - 1);
        let xy = table[i..i + 4].to_vec();
        self.push_event(&mut inner, &[0x01, stage, xy[0], xy[1], xy[2], xy[3]]);
    }

    /// Emit an arbitrary event (type byte and payload, without report ID).
    pub fn emit_raw(&self, bytes: &[u8]) {
        let mut inner = self.lock();
        self.push_event(&mut inner, bytes);
    }

    /// Simulate unplugging the receiver: every command and the event read
    /// fail with [`Error::Disconnected`] from now on.
    pub fn unplug(&self) {
        self.lock().unplugged = true;
        self.shared.event_ready.notify_all();
    }

    /// Plug the receiver back in (undoes [`Self::unplug`]; pending events
    /// are dropped).
    pub fn replug(&self) {
        let mut inner = self.lock();
        inner.unplugged = false;
        inner.events.clear();
    }

    /// Whether [`Self::unplug`] is in effect.
    pub fn is_unplugged(&self) -> bool {
        self.lock().unplugged
    }

    /// Whether the mouse is asleep.
    pub fn is_asleep(&self) -> bool {
        self.lock().asleep
    }

    /// Make every write command take `delay` (default zero), to exercise a
    /// UI's "writing" state.
    pub fn set_write_delay(&self, delay: Duration) {
        self.lock().write_delay = delay;
    }

    /// Acknowledge writes without storing them (default off): the
    /// read-back then fails with [`Error::WriteNotApplied`].
    pub fn set_reject_writes(&self, reject: bool) {
        self.lock().reject_writes = reject;
    }

    /// Number of write commands the fake has received.
    pub fn write_count(&self) -> usize {
        self.lock().writes
    }

    fn answer(inner: &mut Inner, cmd: &[u8]) -> Vec<u8> {
        // cmd is the 65-byte hidapi buffer: [0] report ID, [3] target,
        // [4] length, [5] category, [6] opcode, [7..] params.
        let (target, category, opcode) = (cmd[3], cmd[5], cmd[6]);
        let mut reply = vec![0u8; 65];
        reply[1] = STATUS_READY;
        reply[3..7].copy_from_slice(&cmd[3..7]);
        let data = &mut reply[7..];

        if target == DEVICE_ID_MOUSE && inner.asleep {
            reply[1] = STATUS_NOT_READY;
            return reply;
        }

        let is_write = opcode & 0x80 == 0;
        if is_write {
            inner.writes += 1;
            // A write reply is an echo of the request.
            reply[7..].copy_from_slice(&cmd[7..65]);
            if inner.reject_writes {
                return reply;
            }
            if category == CATEGORY_GENERAL && opcode == OP_SET_PROFILE {
                inner.active_profile = cmd[7];
            } else {
                let profile = cmd[7];
                let len = usize::from(cmd[4]).clamp(1, 58);
                inner
                    .registers
                    .insert((category, opcode | 0x80, profile), cmd[8..7 + len].to_vec());
            }
            return reply;
        }

        match (category, opcode) {
            (CATEGORY_GENERAL, OP_GET_FIRMWARE_VERSION) => {
                let fw: &[u8] = if target == DEVICE_ID_MOUSE {
                    &[0, 0, 0, 0x12, 0x00, 0x1C]
                } else {
                    &[0, 0, 0, 0x12, 0x00, 0x37, 0xB0, 0x00, 0x01]
                };
                data[..fw.len()].copy_from_slice(fw);
            }
            (CATEGORY_GENERAL, OP_GET_BATTERY) => {
                data[0] = u8::from(inner.charging);
                data[1] = inner.battery;
            }
            (CATEGORY_GENERAL, OP_GET_PROFILE) => data[0] = inner.active_profile,
            _ => {
                let profile = cmd[7];
                data[0] = profile;
                if let Some(value) = inner.registers.get(&(category, opcode, profile)) {
                    data[1..1 + value.len()].copy_from_slice(value);
                }
            }
        }
        reply
    }
}

impl Transport for FakeMouse {
    fn send_feature_report(&self, data: &[u8]) -> Result<()> {
        let is_write = data.get(6).is_some_and(|op| op & 0x80 == 0);
        let delay = self.lock().write_delay;
        if is_write && !delay.is_zero() {
            std::thread::sleep(delay);
        }
        let mut inner = self.lock();
        if inner.unplugged {
            return Err(Error::Disconnected);
        }
        let mut cmd = data.to_vec();
        cmd.resize(65, 0);
        inner.last_reply = Self::answer(&mut inner, &cmd);
        Ok(())
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize> {
        let inner = self.lock();
        if inner.unplugged {
            return Err(Error::Disconnected);
        }
        let len = inner.last_reply.len().min(buf.len());
        buf[..len].copy_from_slice(&inner.last_reply[..len]);
        Ok(len)
    }

    fn read_timeout(&self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
        Ok(0)
    }
}

impl Transport for FakeEvents {
    fn send_feature_report(&self, _data: &[u8]) -> Result<()> {
        Err(Error::Unsupported("the event handle takes no commands"))
    }

    fn get_feature_report(&self, _buf: &mut [u8]) -> Result<usize> {
        Err(Error::Unsupported("the event handle takes no commands"))
    }

    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        let inner = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        let wait = |inner: &Inner| !inner.unplugged && inner.events.is_empty();
        let mut inner = if timeout_ms < 0 {
            self.shared
                .event_ready
                .wait_while(inner, |i| wait(i))
                .unwrap_or_else(|e| e.into_inner())
        } else {
            let timeout = Duration::from_millis(timeout_ms as u64);
            self.shared
                .event_ready
                .wait_timeout_while(inner, timeout, |i| wait(i))
                .unwrap_or_else(|e| e.into_inner())
                .0
        };
        if inner.unplugged {
            return Err(Error::Disconnected);
        }
        match inner.events.pop_front() {
            Some(report) => {
                let len = report.len().min(buf.len());
                buf[..len].copy_from_slice(&report[..len]);
                Ok(len)
            }
            None => Ok(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceEvent, PerformanceMode, Setting};

    #[test]
    fn reads_a_full_state() {
        let fake = FakeMouse::new();
        let state = fake.controller().read_state().unwrap();
        assert_eq!(state.model.as_deref(), Some("Maya X"));
        assert_eq!(state.active_profile, 1);
        assert_eq!(state.active_dpi_stage, 2);
        assert_eq!(state.profiles[0].polling_rate, 1000);
        assert_eq!(state.profiles[0].dpi_stages.len(), 3);
        assert_eq!(state.profiles[2].dpi_stages.len(), 5);
        assert_eq!(state.sleep_time_s, Some(60));
        assert_eq!(state.sensor.debounce_ms, 2);
        assert_eq!(state.battery.percentage, 100);
    }

    #[test]
    fn writes_read_back() {
        let fake = FakeMouse::new();
        let c = fake.controller();
        assert_eq!(
            c.apply(2, &Setting::PollingRate(2000)).unwrap(),
            Setting::PollingRate(2000)
        );
        assert_eq!(c.get_polling_rate(2).unwrap(), 2000);
        c.apply(1, &Setting::PerformanceMode(PerformanceMode::Competition))
            .unwrap();
        c.apply(1, &Setting::Fps20k(true)).unwrap();
        assert!(c.get_extreme_20k_fps(1).unwrap());
        c.apply(1, &Setting::DpiStageCount(5)).unwrap();
        assert_eq!(c.get_dpi_stages(1, 6).unwrap().len(), 5);
        c.apply(1, &Setting::SleepTime(300)).unwrap();
        assert_eq!(c.get_sleep_time(1).unwrap(), Some(300));
        c.set_profile(3).unwrap();
        assert_eq!(c.get_profile().unwrap(), 3);
        assert!(fake.write_count() >= 5);
    }

    #[test]
    fn rejected_and_slow_writes() {
        let fake = FakeMouse::new();
        let c = fake.controller();
        fake.set_reject_writes(true);
        assert!(matches!(
            c.apply(1, &Setting::PollingRate(2000)),
            Err(Error::WriteNotApplied { .. })
        ));
        fake.set_reject_writes(false);
        fake.set_write_delay(Duration::from_millis(30));
        let started = std::time::Instant::now();
        c.apply(1, &Setting::Debounce(4)).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(30));
    }

    #[test]
    fn sleep_and_events() {
        let fake = FakeMouse::new();
        let events = fake.events();
        let c = fake.controller();
        fake.set_asleep(true);
        assert!(matches!(c.get_battery(), Err(Error::MouseAsleep)));
        // The dongle still answers.
        assert!(c.get_dongle_firmware_version().is_ok());
        let mut buf = [0u8; 9];
        assert_eq!(events.read_timeout(&mut buf, 0).unwrap(), 9);
        assert_eq!(
            DeviceEvent::parse(&buf),
            Some(DeviceEvent::Link { connected: false })
        );
        assert_eq!(events.read_timeout(&mut buf, 10).unwrap(), 0);
        fake.set_asleep(false);
        fake.press_dpi_button();
        let mut seen = Vec::new();
        while events.read_timeout(&mut buf, 0).unwrap() > 0 {
            seen.push(DeviceEvent::parse(&buf).unwrap());
        }
        assert_eq!(seen.len(), 3);
        assert!(matches!(
            seen[2],
            DeviceEvent::DpiChanged { stage: 3, dpi } if dpi.x == 1600
        ));
        fake.unplug();
        assert!(matches!(
            events.read_timeout(&mut buf, -1),
            Err(Error::Disconnected)
        ));
    }
}
