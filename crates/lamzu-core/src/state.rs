//! Full device snapshot, for a GUI or an agent serving clients over IPC.

use crate::controller::DeviceController;
use crate::device_db::Connection;
use crate::error::Result;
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

impl DeviceState {
    /// The active profile's entry in [`Self::profiles`].
    pub fn active(&self) -> Option<&ProfileState> {
        self.profiles.iter().find(|p| p.id == self.active_profile)
    }
}

impl<T: Transport> DeviceController<T> {
    /// Read a full [`DeviceState`] snapshot.
    ///
    /// One round trip per value: active profile, then polling rate, active
    /// stage, DPI stages and colors for each profile, the active profile's
    /// sensor settings and sleep time, battery, mouse firmware and (for
    /// dongles) receiver firmware. Fails with [`crate::Error::MouseAsleep`]
    /// as soon as the mouse is found not to answer.
    pub fn read_state(&self) -> Result<DeviceState> {
        let known = self.known_device();
        let active_profile = self.get_profile()?;

        let profiles = (1..=DEFAULT_PROFILE_COUNT)
            .map(|id| {
                let dpi_stages = self.get_dpi_stages(id, DEFAULT_DPI_STAGE_COUNT)?;
                Ok(ProfileState {
                    id,
                    polling_rate: self.get_polling_rate(id)?,
                    active_dpi_stage: self.get_active_dpi_stage(id)?,
                    dpi_colors: self.get_dpi_colors(id, dpi_stages.len())?,
                    dpi_stages,
                })
            })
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
            sleep_time_s: self.get_sleep_time(active_profile)?,
            battery: self.get_battery()?,
            firmware: self.get_firmware_version()?,
            dongle_firmware,
        })
    }
}
