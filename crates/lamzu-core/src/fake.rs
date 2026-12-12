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
//! Like the real Maya X, a profile switch from the host makes it re-link
//! its radio (PROTOCOL.md §3.3): mouse commands answer 0xA0 for a while
//! ([`DEFAULT_RELINK_A0`] by default), then it emits `04 06 01` + `04 A5`,
//! twice by default. See [`FakeMouse::set_relink`].
//!
//! Handles are cheap clones over shared state, so one can live in a device
//! worker thread, one in an event thread and one in a test.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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

/// How long mouse commands answer 0xA0 after a profile switch (the real
/// Maya X: 0 to ~1 s).
pub const DEFAULT_RELINK_A0: Duration = Duration::from_millis(600);

/// How many `04 06 01` + `04 A5` pairs the fake emits when a re-link ends
/// (the real Maya X sends one or two).
pub const DEFAULT_RELINK_LINK_UPS: u8 = 2;

/// Re-read interval the 0xA0 window is measured in, for controllers that
/// skip their waits (so the window ends after a fixed number of reads).
const REREAD_INTERVAL: Duration = Duration::from_millis(15);

/// A re-link in progress after a profile switch.
struct Relink {
    started: Instant,
    /// Feature-report reads left before it ends.
    reads_left: u64,
}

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
    /// 0xA0 window after a profile switch (zero: no re-link).
    relink_a0: Duration,
    /// Link-up + identity pairs emitted when a re-link ends.
    relink_link_ups: u8,
    /// A profile write was just answered; the re-link starts with the next
    /// command (the write itself is acknowledged with 0xA1, as on hardware).
    relink_pending: bool,
    relinking: Option<Relink>,
    /// Whether the last command was sent to the mouse (target 2).
    last_to_mouse: bool,
    /// Commands received, by (target, category, opcode).
    sent: HashMap<(u8, u8, u8), usize>,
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
                    relink_a0: DEFAULT_RELINK_A0,
                    relink_link_ups: DEFAULT_RELINK_LINK_UPS,
                    relink_pending: false,
                    relinking: None,
                    last_to_mouse: false,
                    sent: HashMap::new(),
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

    /// Configure the re-link a profile switch causes: mouse commands answer
    /// 0xA0 for `a0` (or, for a controller that skips its waits, for as many
    /// 15 ms re-reads), then `link_ups` pairs of `04 06 01` + `04 A5` are
    /// emitted. `Duration::ZERO` turns the re-link off. Defaults:
    /// [`DEFAULT_RELINK_A0`], [`DEFAULT_RELINK_LINK_UPS`].
    pub fn set_relink(&self, a0: Duration, link_ups: u8) {
        let mut inner = self.lock();
        inner.relink_a0 = a0;
        inner.relink_link_ups = link_ups;
    }

    /// Whether a re-link after a profile switch is in progress.
    pub fn is_relinking(&self) -> bool {
        let mut inner = self.lock();
        self.tick(&mut inner, false);
        inner.relinking.is_some()
    }

    /// Advance a running re-link (`read`: a feature-report read happened);
    /// when it is over, emit the link-up events. Returns whether it is still
    /// running.
    fn tick(&self, inner: &mut Inner, read: bool) -> bool {
        let Some(relink) = &mut inner.relinking else {
            return false;
        };
        if read {
            relink.reads_left = relink.reads_left.saturating_sub(1);
        }
        if relink.reads_left > 0 && relink.started.elapsed() < inner.relink_a0 {
            return true;
        }
        inner.relinking = None;
        for _ in 0..inner.relink_link_ups {
            self.push_event(inner, &[0x06, 0x01]);
            self.push_event(inner, &[0xA5, 0x37, 0x3E]);
        }
        false
    }

    /// Time left in a running re-link.
    fn relink_remaining(inner: &Inner) -> Option<Duration> {
        inner
            .relinking
            .as_ref()
            .map(|r| inner.relink_a0.saturating_sub(r.started.elapsed()))
    }

    /// Number of commands received for `target`, `category`, `opcode`
    /// (e.g. `(2, 0, 0x81)`, the mouse firmware read, is sent once per full
    /// state read).
    pub fn sent_count(&self, target: u8, category: u8, opcode: u8) -> usize {
        self.lock()
            .sent
            .get(&(target, category, opcode))
            .copied()
            .unwrap_or(0)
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
                inner.relink_pending = !inner.relink_a0.is_zero();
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
        if std::mem::take(&mut inner.relink_pending) {
            let reads = inner.relink_a0.as_millis() / REREAD_INTERVAL.as_millis();
            inner.relinking = Some(Relink {
                started: Instant::now(),
                reads_left: u64::try_from(reads).unwrap_or(u64::MAX).max(1),
            });
        }
        inner.last_to_mouse = cmd[3] == DEVICE_ID_MOUSE;
        *inner.sent.entry((cmd[3], cmd[5], cmd[6])).or_default() += 1;
        inner.last_reply = Self::answer(&mut inner, &cmd);
        Ok(())
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize> {
        let mut inner = self.lock();
        if inner.unplugged {
            return Err(Error::Disconnected);
        }
        let mut reply = inner.last_reply.clone();
        if inner.last_to_mouse && self.tick(&mut inner, true) {
            // Re-linking: the dongle answers like for a sleeping mouse
            // (0xA0, echo intact, zero payload).
            reply[1] = STATUS_NOT_READY;
            reply[7..].fill(0);
        }
        let len = reply.len().min(buf.len());
        buf[..len].copy_from_slice(&reply[..len]);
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
        let mouse = FakeMouse {
            shared: self.shared.clone(),
        };
        let mut inner = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        // A re-link that ran out while nobody was reading ends now.
        mouse.tick(&mut inner, false);
        let wait = |inner: &Inner| !inner.unplugged && inner.events.is_empty();
        // Wake up when a running re-link is due to end.
        let relink_left = FakeMouse::relink_remaining(&inner);
        let timeout = match (timeout_ms, relink_left) {
            (t, None) if t < 0 => None,
            (t, Some(left)) if t < 0 => Some(left),
            (t, left) => {
                let t = Duration::from_millis(t as u64);
                Some(left.map_or(t, |l| l.min(t)))
            }
        };
        inner = match timeout {
            None => self
                .shared
                .event_ready
                .wait_while(inner, |i| wait(i))
                .unwrap_or_else(|e| e.into_inner()),
            Some(timeout) => {
                self.shared
                    .event_ready
                    .wait_timeout_while(inner, timeout, |i| wait(i))
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
        };
        mouse.tick(&mut inner, false);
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

    fn drain(events: &FakeEvents) -> Vec<DeviceEvent> {
        let mut buf = [0u8; 9];
        let mut seen = Vec::new();
        while events.read_timeout(&mut buf, 0).unwrap() > 0 {
            seen.push(DeviceEvent::parse(&buf).unwrap());
        }
        seen
    }

    #[test]
    fn profile_switch_relinks_the_radio() {
        let fake = FakeMouse::new();
        let events = fake.events();
        let c = fake.controller();
        // The settling window rides out the 0xA0.
        assert_eq!(c.set_active_profile(2).unwrap(), 2);
        assert!(!fake.is_relinking());
        let seen = drain(&events);
        assert_eq!(
            seen,
            [
                DeviceEvent::Link { connected: true },
                DeviceEvent::LinkIdentity { vid: 0x373E },
                DeviceEvent::Link { connected: true },
                DeviceEvent::LinkIdentity { vid: 0x373E },
            ]
        );
    }

    #[test]
    fn relink_a0_looks_asleep_without_a_window() {
        let fake = FakeMouse::new();
        let writer = fake.controller();
        fake.set_relink(Duration::from_secs(5), 1);
        writer.set_profile(1).unwrap_err();
        // A second controller (another process) knows nothing about the
        // switch: 0xA0 past ~450 ms reads as asleep.
        let other = fake.controller();
        assert!(fake.is_relinking());
        assert!(matches!(other.get_battery(), Err(Error::MouseAsleep)));
    }

    #[test]
    fn relink_ends_on_time_without_reads() {
        let fake = FakeMouse::new();
        fake.set_relink(Duration::from_millis(50), 1);
        let events = fake.events();
        // Write without reading back: the re-link starts with the next
        // command and then runs on the clock alone.
        let mut set_profile = [0u8; 65];
        set_profile[3..8].copy_from_slice(&[DEVICE_ID_MOUSE, 1, 0, OP_SET_PROFILE, 2]);
        fake.send_feature_report(&set_profile).unwrap();
        let mut battery = [0u8; 65];
        battery[3..7].copy_from_slice(&[DEVICE_ID_MOUSE, 2, 0, OP_GET_BATTERY]);
        fake.send_feature_report(&battery).unwrap();
        assert!(fake.is_relinking());
        let mut buf = [0u8; 9];
        assert_eq!(events.read_timeout(&mut buf, 1000).unwrap(), 9);
        assert_eq!(
            DeviceEvent::parse(&buf),
            Some(DeviceEvent::Link { connected: true })
        );
        assert!(!fake.is_relinking());
    }

    #[test]
    fn relink_can_be_turned_off() {
        let fake = FakeMouse::new();
        fake.set_relink(Duration::ZERO, 0);
        let events = fake.events();
        let c = fake.controller();
        c.set_profile(2).unwrap();
        assert!(!fake.is_relinking());
        assert!(drain(&events).is_empty());
    }
}
