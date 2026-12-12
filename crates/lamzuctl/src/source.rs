//! Where the CLI gets its data: the running agent (preferred) or the device
//! itself. Commands are written against [`Source`] so their output and exit
//! codes are identical either way.

use anyhow::{Result, anyhow};
use lamzu_core::{
    BatteryStatus, DEFAULT_DPI_STAGE_COUNT, DeviceController, DeviceState, DpiStage,
    FirmwareVersion, PerformanceMode, ProfileInfo, RgbColor, SensorSettings, Setting,
};
use lamzu_ipc::{Change, Client, ClientError, DeviceInfo, Link, RpcError, Snapshot};

/// Device data and writes, independent of the access path.
pub trait Source {
    /// USB product string (the "Device" row of `info`).
    fn device_name(&self) -> String;
    fn profile(&self) -> Result<u8>;
    fn is_responding(&self) -> Result<bool>;
    fn battery(&self) -> Result<BatteryStatus>;
    fn polling_rate(&self, profile: u8) -> Result<u16>;
    fn active_dpi_stage(&self, profile: u8) -> Result<u8>;
    fn dpi_stages(&self, profile: u8) -> Result<Vec<DpiStage>>;
    fn dpi_colors(&self, profile: u8, count: usize) -> Result<Vec<RgbColor>>;
    fn profile_info(&self, profile: u8) -> Result<ProfileInfo>;
    fn configured_profiles(&self) -> Result<Vec<ProfileInfo>>;
    fn firmware(&self) -> Result<FirmwareVersion>;
    fn dongle_firmware(&self) -> Result<FirmwareVersion>;
    fn sensor(&self, profile: u8) -> Result<SensorSettings>;
    fn xy_split(&self, profile: u8) -> Result<bool>;
    fn sleep_time(&self, profile: u8) -> Result<Option<u16>>;

    fn debounce(&self, profile: u8) -> Result<u8> {
        Ok(self.sensor(profile)?.debounce_ms)
    }
    fn lod(&self, profile: u8) -> Result<f32> {
        Ok(self.sensor(profile)?.lod_mm)
    }
    fn motion_sync(&self, profile: u8) -> Result<bool> {
        Ok(self.sensor(profile)?.motion_sync)
    }
    fn angle_snap(&self, profile: u8) -> Result<bool> {
        Ok(self.sensor(profile)?.angle_snap)
    }
    fn angle_tune(&self, profile: u8) -> Result<i8> {
        Ok(self.sensor(profile)?.angle_tune)
    }
    fn performance_mode(&self, profile: u8) -> Result<PerformanceMode> {
        Ok(self.sensor(profile)?.performance_mode)
    }
    fn ripple(&self, profile: u8) -> Result<bool> {
        Ok(self.sensor(profile)?.ripple_control)
    }
    fn fps_20k(&self, profile: u8) -> Result<bool> {
        Ok(self.sensor(profile)?.extreme_20k_fps)
    }

    /// Make `id` the active profile.
    fn set_profile(&self, id: u8) -> Result<()>;
    /// Write `setting` to `profile` and return the read-back value.
    fn apply(&self, profile: u8, setting: &Setting) -> Result<Setting>;
}

// ----------------------------------------------------------------------
// Direct HID access
// ----------------------------------------------------------------------

/// Talks to the device itself (no agent, or `--direct`).
pub struct Direct {
    controller: DeviceController,
    name: String,
}

impl Direct {
    pub fn connect(selector: Option<&str>) -> Result<Self> {
        let devices = lamzu_core::list_devices()?;
        let device = lamzu_core::select_device(&devices, selector)?;
        let mut controller = DeviceController::new()?;
        controller.connect_path(&device.path)?;
        Ok(Self {
            controller,
            name: device
                .product_string
                .clone()
                .unwrap_or_else(|| "Unknown".into()),
        })
    }
}

impl Source for Direct {
    fn device_name(&self) -> String {
        self.name.clone()
    }
    fn profile(&self) -> Result<u8> {
        Ok(self.controller.get_profile()?)
    }
    fn is_responding(&self) -> Result<bool> {
        Ok(self.controller.is_mouse_responding()?)
    }
    fn battery(&self) -> Result<BatteryStatus> {
        Ok(self.controller.get_battery()?)
    }
    fn polling_rate(&self, profile: u8) -> Result<u16> {
        Ok(self.controller.get_polling_rate(profile)?)
    }
    fn active_dpi_stage(&self, profile: u8) -> Result<u8> {
        Ok(self.controller.get_active_dpi_stage(profile)?)
    }
    fn dpi_stages(&self, profile: u8) -> Result<Vec<DpiStage>> {
        Ok(self
            .controller
            .get_dpi_stages(profile, DEFAULT_DPI_STAGE_COUNT)?)
    }
    fn dpi_colors(&self, profile: u8, count: usize) -> Result<Vec<RgbColor>> {
        Ok(self.controller.get_dpi_colors(profile, count)?)
    }
    fn profile_info(&self, profile: u8) -> Result<ProfileInfo> {
        Ok(self.controller.get_profile_info(profile)?)
    }
    fn configured_profiles(&self) -> Result<Vec<ProfileInfo>> {
        Ok(self.controller.get_configured_profiles()?)
    }
    fn firmware(&self) -> Result<FirmwareVersion> {
        Ok(self.controller.get_firmware_version()?)
    }
    fn dongle_firmware(&self) -> Result<FirmwareVersion> {
        Ok(self.controller.get_dongle_firmware_version()?)
    }
    fn sensor(&self, profile: u8) -> Result<SensorSettings> {
        Ok(self.controller.get_sensor_settings(profile)?)
    }
    fn debounce(&self, profile: u8) -> Result<u8> {
        Ok(self.controller.get_debounce_time(profile)?)
    }
    fn lod(&self, profile: u8) -> Result<f32> {
        Ok(self.controller.get_lod(profile)?)
    }
    fn motion_sync(&self, profile: u8) -> Result<bool> {
        Ok(self.controller.get_motion_sync(profile)?)
    }
    fn angle_snap(&self, profile: u8) -> Result<bool> {
        Ok(self.controller.get_angle_snap(profile)?)
    }
    fn angle_tune(&self, profile: u8) -> Result<i8> {
        Ok(self.controller.get_angle_tune(profile)?)
    }
    fn performance_mode(&self, profile: u8) -> Result<PerformanceMode> {
        Ok(self.controller.get_performance_mode(profile)?)
    }
    fn ripple(&self, profile: u8) -> Result<bool> {
        Ok(self.controller.get_ripple_control(profile)?)
    }
    fn fps_20k(&self, profile: u8) -> Result<bool> {
        Ok(self.controller.get_extreme_20k_fps(profile)?)
    }
    fn xy_split(&self, profile: u8) -> Result<bool> {
        Ok(self.controller.get_xy_split(profile)?)
    }
    fn sleep_time(&self, profile: u8) -> Result<Option<u16>> {
        Ok(self.controller.get_sleep_time(profile)?)
    }
    fn set_profile(&self, id: u8) -> Result<()> {
        Ok(self.controller.set_profile(id)?)
    }
    fn apply(&self, profile: u8, setting: &Setting) -> Result<Setting> {
        Ok(self.controller.apply(profile, setting)?)
    }
}

// ----------------------------------------------------------------------
// Through the agent
// ----------------------------------------------------------------------

/// Turn an agent error into what direct access would have reported, so the
/// message and exit code match.
pub fn agent_error(e: ClientError) -> anyhow::Error {
    match e {
        ClientError::Rpc(rpc) => rpc_error(rpc),
        other => anyhow!(other),
    }
}

fn rpc_error(rpc: RpcError) -> anyhow::Error {
    match rpc.to_core() {
        Some(core) => core.into(),
        None => anyhow!(rpc.message),
    }
}

/// Answers from the agent's snapshot; writes go through the agent.
pub struct Agent {
    client: Client,
    info: DeviceInfo,
    snapshot: Snapshot,
}

impl Agent {
    /// Use the running agent if its device matches `selector` (same rules
    /// as `--device`: 1-based index, PID in hex, or name substring).
    /// `Ok(None)` means "use direct access instead".
    pub fn connect(client: Client, selector: Option<&str>) -> Result<Option<Self>> {
        let devices = client.devices().map_err(agent_error)?;
        let info = match selector {
            None => devices.into_iter().next(),
            Some(sel) => select(devices, sel),
        };
        let Some(info) = info else {
            // No device known to the agent. Without a selector this is the
            // same "not found" direct access would report; with one, the
            // device may simply not be the agent's.
            return match selector {
                None => Err(lamzu_core::Error::NotFound.into()),
                Some(_) => Ok(None),
            };
        };
        let snapshot = client.state(Some(&info.id)).map_err(agent_error)?;
        Ok(Some(Self {
            client,
            info,
            snapshot,
        }))
    }

    /// The state, failing like a direct read would when the mouse sleeps.
    fn state(&self) -> Result<&DeviceState> {
        match (self.snapshot.link, &self.snapshot.state) {
            (Link::Connected, Some(state)) => Ok(state),
            (Link::Asleep, _) | (Link::Connected, None) => {
                Err(lamzu_core::Error::MouseAsleep.into())
            }
            (Link::Disconnected, _) => Err(lamzu_core::Error::NotFound.into()),
        }
    }

    fn profile_state(&self, profile: u8) -> Result<&lamzu_core::ProfileState> {
        lamzu_core::rules::check_profile(profile)?;
        self.state()?
            .profiles
            .iter()
            .find(|p| p.id == profile)
            .ok_or_else(|| anyhow!("profile {profile} not reported by the agent"))
    }

    /// Per-profile sensor values are only cached for the active profile.
    fn active_only(&self, profile: u8) -> Result<&DeviceState> {
        let state = self.state()?;
        if profile != state.active_profile {
            anyhow::bail!("the agent only caches settings of the active profile");
        }
        Ok(state)
    }

    fn set(&self, profile: Option<u8>, change: Change) -> Result<lamzu_ipc::SetResult> {
        self.client
            .set(Some(&self.info.id), profile, change)
            .map_err(agent_error)
    }
}

fn select(devices: Vec<DeviceInfo>, sel: &str) -> Option<DeviceInfo> {
    if let Ok(idx) = sel.parse::<usize>() {
        return idx.checked_sub(1).and_then(|i| devices.into_iter().nth(i));
    }
    let hex = sel.trim_start_matches("0x").trim_start_matches("0X");
    if let Ok(pid) = u16::from_str_radix(hex, 16)
        && let Some(d) = devices.iter().find(|d| d.product_id == pid)
    {
        return Some(d.clone());
    }
    let lower = sel.to_lowercase();
    devices.into_iter().find(|d| {
        [&d.product, &d.model]
            .into_iter()
            .flatten()
            .any(|s| s.to_lowercase().contains(&lower))
    })
}

fn to_info(p: &lamzu_core::ProfileState) -> ProfileInfo {
    ProfileInfo {
        id: p.id,
        polling_rate: p.polling_rate,
        active_dpi_stage: p.active_dpi_stage,
        dpi_stages: p.dpi_stages.clone(),
    }
}

impl Source for Agent {
    fn device_name(&self) -> String {
        self.info
            .product
            .clone()
            .unwrap_or_else(|| "Unknown".into())
    }
    fn profile(&self) -> Result<u8> {
        Ok(self.state()?.active_profile)
    }
    fn is_responding(&self) -> Result<bool> {
        match self.state() {
            Ok(_) => Ok(true),
            Err(e)
                if matches!(
                    e.downcast_ref::<lamzu_core::Error>(),
                    Some(lamzu_core::Error::MouseAsleep)
                ) =>
            {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
    fn battery(&self) -> Result<BatteryStatus> {
        Ok(self.state()?.battery)
    }
    fn polling_rate(&self, profile: u8) -> Result<u16> {
        Ok(self.profile_state(profile)?.polling_rate)
    }
    fn active_dpi_stage(&self, profile: u8) -> Result<u8> {
        Ok(self.profile_state(profile)?.active_dpi_stage)
    }
    fn dpi_stages(&self, profile: u8) -> Result<Vec<DpiStage>> {
        Ok(self.profile_state(profile)?.dpi_stages.clone())
    }
    fn dpi_colors(&self, profile: u8, count: usize) -> Result<Vec<RgbColor>> {
        let colors = &self.profile_state(profile)?.dpi_colors;
        Ok(colors.iter().take(count).copied().collect())
    }
    fn profile_info(&self, profile: u8) -> Result<ProfileInfo> {
        Ok(to_info(self.profile_state(profile)?))
    }
    fn configured_profiles(&self) -> Result<Vec<ProfileInfo>> {
        Ok(self
            .state()?
            .profiles
            .iter()
            .filter(|p| p.is_configured())
            .map(to_info)
            .collect())
    }
    fn firmware(&self) -> Result<FirmwareVersion> {
        Ok(self.state()?.firmware)
    }
    fn dongle_firmware(&self) -> Result<FirmwareVersion> {
        let state = self.state()?;
        // Wired devices have no receiver; the agent does not read one.
        Ok(state.dongle_firmware.unwrap_or(FirmwareVersion {
            major: 0,
            minor: 0,
            patch: 0,
            build: 0,
        }))
    }
    fn sensor(&self, profile: u8) -> Result<SensorSettings> {
        Ok(self.active_only(profile)?.sensor)
    }
    fn xy_split(&self, profile: u8) -> Result<bool> {
        Ok(self.active_only(profile)?.xy_split)
    }
    fn sleep_time(&self, profile: u8) -> Result<Option<u16>> {
        Ok(self.active_only(profile)?.sleep_time_s)
    }
    fn set_profile(&self, id: u8) -> Result<()> {
        self.set(None, Change::ActiveProfile(id)).map(drop)
    }
    fn apply(&self, profile: u8, setting: &Setting) -> Result<Setting> {
        let result = self.set(Some(profile), Change::Setting(setting.clone()))?;
        match result.applied {
            Some(Change::Setting(applied)) => Ok(applied),
            _ => Err(anyhow!("the agent did not report the written value")),
        }
    }
}
