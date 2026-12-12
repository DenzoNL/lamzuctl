//! Full device snapshot, for a GUI or an agent serving clients over IPC.

#[cfg(feature = "hid")]
use crate::controller::DeviceController;
use crate::device_db::Connection;
#[cfg(feature = "hid")]
use crate::error::Result;
use crate::events::DeviceEvent;
#[cfg(feature = "hid")]
use crate::transport::Transport;
use crate::types::*;

/// One profile's DPI and polling configuration.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ProfileState {
    /// Profile ID (1-based).
    pub id: u8,
    /// Polling rate in Hz (0 for an unconfigured profile).
    pub polling_rate: u16,
    /// Active DPI stage (1-based).
    pub active_dpi_stage: u8,
    /// DPI stages in use.
    pub dpi_stages: Vec<DpiStage>,
    /// Indicator color per DPI stage (same length as `dpi_stages`).
    pub dpi_colors: Vec<RgbColor>,
}

impl ProfileState {
    /// Same rule as [`ProfileInfo::is_configured`].
    pub fn is_configured(&self) -> bool {
        self.polling_rate > 0 && !self.dpi_stages.is_empty()
    }
}

/// Snapshot of everything a UI shows for a device.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DeviceState {
    /// USB vendor ID of the opened device (0 if unknown).
    pub vendor_id: u16,
    /// USB product ID of the opened device (0 if unknown).
    pub product_id: u16,
    /// Model name from the device database, when the USB IDs identify one.
    pub model: Option<String>,
    /// Wired or which kind of dongle, from the device database (`None` for
    /// devices not in the database).
    pub connection: Option<Connection>,
    /// Active profile (1-based).
    pub active_profile: u8,
    /// Active DPI stage of the active profile (1-based).
    pub active_dpi_stage: u8,
    /// Every profile, 1..=[`DEFAULT_PROFILE_COUNT`].
    pub profiles: Vec<ProfileState>,
    /// Sensor and performance settings of the active profile.
    pub sensor: SensorSettings,
    /// Separate X/Y DPI on the active profile.
    #[cfg_attr(feature = "serde", serde(default))]
    pub xy_split: bool,
    /// Sleep timeout of the active profile in seconds (`None` = disabled /
    /// unsupported).
    pub sleep_time_s: Option<u16>,
    /// Battery state.
    pub battery: BatteryStatus,
    /// Mouse firmware version.
    pub firmware: FirmwareVersion,
    /// Receiver firmware version (dongle connections only).
    pub dongle_firmware: Option<FirmwareVersion>,
}

/// What [`DeviceState::apply_event`] did with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventEffect {
    /// The state was updated from the event's payload.
    Updated,
    /// Nothing changed (informational event, or the same value again).
    Unchanged,
    /// The mouse went to sleep or out of range (`04 06 00`).
    LinkDown,
    /// The mouse is back (`04 06 01`); re-read everything.
    LinkUp,
    /// The event says something changed that it does not carry (profile
    /// changed); re-read everything.
    Reread,
}

/// What [`DeviceState::apply_setting`] could do with a read-back value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingEffect {
    /// The state now reflects the setting.
    Updated,
    /// The setting has side effects the value does not carry (stage count
    /// and colours, X/Y split rewriting stages): re-read the profile with
    /// [`DeviceController::read_profile_state`].
    RereadProfile,
}

impl DeviceState {
    /// The active profile's entry in [`Self::profiles`].
    pub fn active(&self) -> Option<&ProfileState> {
        self.profiles.iter().find(|p| p.id == self.active_profile)
    }

    fn active_mut(&mut self) -> Option<&mut ProfileState> {
        let id = self.active_profile;
        self.profile_mut(id)
    }

    fn profile_mut(&mut self, id: u8) -> Option<&mut ProfileState> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    /// Replace one profile's entry (after re-reading it), keeping the
    /// top-level active stage in sync.
    pub fn set_profile_state(&mut self, profile: ProfileState) {
        if profile.id == self.active_profile {
            self.active_dpi_stage = profile.active_dpi_stage;
        }
        match self.profile_mut(profile.id) {
            Some(slot) => *slot = profile,
            None => self.profiles.push(profile),
        }
    }

    /// Apply a push event to the snapshot, following the official app: DPI,
    /// battery, LOD, polling and performance events carry their value;
    /// link and profile events need the caller to act.
    pub fn apply_event(&mut self, event: &DeviceEvent) -> EventEffect {
        let before = self.clone();
        match *event {
            DeviceEvent::DpiChanged { stage, dpi } => {
                self.active_dpi_stage = stage;
                if let Some(p) = self.active_mut() {
                    p.active_dpi_stage = stage;
                    if let Some(slot) = usize::from(stage)
                        .checked_sub(1)
                        .and_then(|i| p.dpi_stages.get_mut(i))
                    {
                        *slot = dpi;
                    }
                }
            }
            DeviceEvent::ProfileChanged => return EventEffect::Reread,
            DeviceEvent::Battery {
                percentage,
                charging,
            } => {
                // The app ignores 0 %, which is reported while the level is
                // unknown.
                if percentage > 0 {
                    self.battery = BatteryStatus {
                        percentage,
                        charging,
                    };
                }
            }
            DeviceEvent::Link { connected: false } => return EventEffect::LinkDown,
            DeviceEvent::Link { connected: true } => return EventEffect::LinkUp,
            DeviceEvent::LodChanged { lod_mm } => self.sensor.lod_mm = lod_mm,
            DeviceEvent::PollingRateChanged { hz } => {
                if let Some(p) = self.active_mut() {
                    p.polling_rate = hz;
                }
            }
            DeviceEvent::PerformanceChanged {
                mode,
                extreme_20k_fps,
            } => {
                self.sensor.performance_mode = mode;
                self.sensor.extreme_20k_fps = extreme_20k_fps;
            }
            DeviceEvent::LinkIdentity { .. } | DeviceEvent::Unknown { .. } => {}
        }
        if *self == before {
            EventEffect::Unchanged
        } else {
            EventEffect::Updated
        }
    }

    /// Apply a setting as read back by [`DeviceController::apply`] after
    /// writing it to `profile`.
    pub fn apply_setting(&mut self, profile: u8, setting: &Setting) -> SettingEffect {
        let active = profile == self.active_profile;
        match *setting {
            Setting::ActiveDpiStage(stage) => {
                if active {
                    self.active_dpi_stage = stage;
                }
                if let Some(p) = self.profile_mut(profile) {
                    p.active_dpi_stage = stage;
                }
            }
            Setting::DpiColor { stage, rgb } => {
                let slot = self.profile_mut(profile).and_then(|p| {
                    usize::from(stage)
                        .checked_sub(1)
                        .and_then(|i| p.dpi_colors.get_mut(i))
                });
                match slot {
                    Some(slot) => *slot = rgb,
                    None => return SettingEffect::RereadProfile,
                }
            }
            Setting::PollingRate(hz) => {
                if let Some(p) = self.profile_mut(profile) {
                    p.polling_rate = hz;
                }
            }
            Setting::XySplit(on) => {
                if active {
                    self.xy_split = on;
                }
                // Turning it off rewrites every stage with Y = X.
                return SettingEffect::RereadProfile;
            }
            Setting::DpiStages(_) | Setting::DpiStageCount(_) | Setting::DpiStageValue { .. } => {
                return SettingEffect::RereadProfile;
            }
            // The rest are per-profile settings the snapshot only holds for
            // the active profile.
            _ if !active => {}
            Setting::LiftOff(mm) => self.sensor.lod_mm = mm,
            Setting::Debounce(ms) => self.sensor.debounce_ms = ms,
            Setting::MotionSync(on) => self.sensor.motion_sync = on,
            Setting::AngleSnap(on) => self.sensor.angle_snap = on,
            Setting::AngleTune(d) => self.sensor.angle_tune = d,
            Setting::Ripple(on) => self.sensor.ripple_control = on,
            Setting::PerformanceMode(mode) => {
                self.sensor.performance_mode = mode;
                if let Some(fps) = crate::rules::extreme_20k_fps_after_mode_change(mode) {
                    self.sensor.extreme_20k_fps = fps;
                }
            }
            Setting::Fps20k(on) => self.sensor.extreme_20k_fps = on,
            Setting::SleepTime(s) => self.sleep_time_s = Some(s),
        }
        SettingEffect::Updated
    }
}

#[cfg(feature = "hid")]
impl<T: Transport> DeviceController<T> {
    /// Read one profile's DPI and polling configuration (four round trips).
    pub fn read_profile_state(&self, id: u8) -> Result<ProfileState> {
        let dpi_stages = self.get_dpi_stages(id, DEFAULT_DPI_STAGE_COUNT)?;
        Ok(ProfileState {
            id,
            polling_rate: self.get_polling_rate(id)?,
            active_dpi_stage: self.get_active_dpi_stage(id)?,
            dpi_colors: self.get_dpi_colors(id, dpi_stages.len())?,
            dpi_stages,
        })
    }

    /// Read a full [`DeviceState`] snapshot.
    ///
    /// One round trip per value: active profile, then polling rate, active
    /// stage, DPI stages and colors for each profile, the active profile's
    /// sensor settings, X/Y split and sleep time, battery, mouse firmware and (for
    /// dongles) receiver firmware. Fails with [`crate::Error::MouseAsleep`]
    /// as soon as the mouse is found not to answer.
    pub fn read_state(&self) -> Result<DeviceState> {
        let known = self.known_device();
        let active_profile = self.get_profile()?;

        let profiles = (1..=DEFAULT_PROFILE_COUNT)
            .map(|id| self.read_profile_state(id))
            .collect::<Result<Vec<_>>>()?;
        let active_dpi_stage = profiles
            .iter()
            .find(|p| p.id == active_profile)
            .map_or(0, |p| p.active_dpi_stage);

        let connection = known.map(|d| d.connection);
        let dongle_firmware = if connection.is_some_and(Connection::is_dongle) {
            Some(self.get_dongle_firmware_version()?)
        } else {
            None
        };

        let (vendor_id, product_id) = self.usb_ids();
        Ok(DeviceState {
            vendor_id,
            product_id,
            model: known.and_then(|d| d.model()).map(|m| m.name.to_string()),
            connection,
            active_profile,
            active_dpi_stage,
            profiles,
            sensor: self.get_sensor_settings(active_profile)?,
            xy_split: self.get_xy_split(active_profile)?,
            sleep_time_s: self.get_sleep_time(active_profile)?,
            battery: self.get_battery()?,
            firmware: self.get_firmware_version()?,
            dongle_firmware,
        })
    }
}

#[cfg(all(test, feature = "fake-device"))]
mod tests {
    use super::*;
    use crate::fake::FakeMouse;

    #[test]
    fn events_patch_the_snapshot() {
        let mut s = FakeMouse::new().controller().read_state().unwrap();
        let ev = DeviceEvent::DpiChanged {
            stage: 1,
            dpi: DpiStage { x: 450, y: 450 },
        };
        assert_eq!(s.apply_event(&ev), EventEffect::Updated);
        assert_eq!(s.active_dpi_stage, 1);
        assert_eq!(s.active().unwrap().dpi_stages[0].x, 450);
        assert_eq!(s.apply_event(&ev), EventEffect::Unchanged);
        let battery = DeviceEvent::Battery {
            percentage: 0,
            charging: true,
        };
        assert_eq!(s.apply_event(&battery), EventEffect::Unchanged);
        let battery = DeviceEvent::Battery {
            percentage: 55,
            charging: false,
        };
        assert_eq!(s.apply_event(&battery), EventEffect::Updated);
        assert_eq!(s.battery.percentage, 55);
        let link = DeviceEvent::Link { connected: false };
        assert_eq!(s.apply_event(&link), EventEffect::LinkDown);
        let link = DeviceEvent::Link { connected: true };
        assert_eq!(s.apply_event(&link), EventEffect::LinkUp);
        assert_eq!(
            s.apply_event(&DeviceEvent::ProfileChanged),
            EventEffect::Reread
        );
        let id = DeviceEvent::LinkIdentity { vid: 0x373E };
        assert_eq!(s.apply_event(&id), EventEffect::Unchanged);
        let poll = DeviceEvent::PollingRateChanged { hz: 8000 };
        assert_eq!(s.apply_event(&poll), EventEffect::Updated);
        assert_eq!(s.active().unwrap().polling_rate, 8000);
        let perf = DeviceEvent::PerformanceChanged {
            mode: PerformanceMode::Competition,
            extreme_20k_fps: true,
        };
        assert_eq!(s.apply_event(&perf), EventEffect::Updated);
        assert!(s.sensor.extreme_20k_fps);
        s.apply_event(&DeviceEvent::LodChanged { lod_mm: 2.0 });
        assert_eq!(s.sensor.lod_mm, 2.0);
    }

    #[test]
    fn settings_patch_the_snapshot() {
        let mut s = FakeMouse::new().controller().read_state().unwrap();
        let eff = s.apply_setting(1, &Setting::ActiveDpiStage(3));
        assert_eq!(eff, SettingEffect::Updated);
        assert_eq!(s.active_dpi_stage, 3);
        s.apply_setting(2, &Setting::ActiveDpiStage(1));
        assert_eq!(s.active_dpi_stage, 3);
        assert_eq!(s.profiles[1].active_dpi_stage, 1);
        // Sensor settings of an inactive profile are not in the snapshot.
        s.apply_setting(2, &Setting::Debounce(9));
        assert_eq!(s.sensor.debounce_ms, 2);
        s.apply_setting(1, &Setting::Debounce(9));
        assert_eq!(s.sensor.debounce_ms, 9);
        s.sensor.extreme_20k_fps = true;
        s.apply_setting(1, &Setting::PerformanceMode(PerformanceMode::HighSpeed));
        assert!(!s.sensor.extreme_20k_fps);
        assert_eq!(
            s.apply_setting(1, &Setting::DpiStageCount(4)),
            SettingEffect::RereadProfile
        );
        assert_eq!(
            s.apply_setting(1, &Setting::XySplit(true)),
            SettingEffect::RereadProfile
        );
        assert!(s.xy_split);
    }
}
