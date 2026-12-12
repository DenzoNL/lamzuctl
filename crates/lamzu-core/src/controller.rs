//! Device controller for communicating with Lamzu mice

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Duration;

use crate::device::list_devices;
use crate::error::{Error, Result};
use crate::lock::DeviceLock;
use crate::protocol::*;
use crate::transport::{HidTransport, Transport};
use crate::types::*;

/// Main device controller.
///
/// Generic over the [`Transport`] so the protocol layer can run against
/// fixtures in tests; normally it drives a [`HidTransport`].
pub struct DeviceController<T: Transport = HidTransport> {
    transport: Option<T>,
    /// Advisory cross-process lock serializing HID transactions on this
    /// device (see the `lock` module).
    lock: Option<DeviceLock>,
    /// Whether to wait between send and receive and between retries.
    /// Disabled only for fixture tests.
    delays: bool,
    /// Replies accepted through the status compatibility fallback.
    compat_accepts: Cell<u32>,
}

impl DeviceController<HidTransport> {
    /// Create a controller that is not yet connected to a device.
    pub fn new() -> Result<Self> {
        Ok(Self {
            transport: None,
            lock: None,
            delays: true,
            compat_accepts: Cell::new(0),
        })
    }

    /// Connect to the first available Lamzu device
    ///
    /// Tries to connect to any Lamzu device by using the deduplicated device list.
    /// This ensures we connect to the control interface (MI_02).
    pub fn connect(&mut self) -> Result<()> {
        let devices = list_devices()?;
        let first = devices.first().ok_or(Error::NotFound)?;
        self.connect_path(&first.path)
    }

    /// Connect to a specific device by path
    pub fn connect_path(&mut self, path: &str) -> Result<()> {
        self.transport = Some(HidTransport::open(path)?);
        self.lock = Some(DeviceLock::for_device(path));
        Ok(())
    }
}

impl<T: Transport> DeviceController<T> {
    /// Create a controller over an already-open transport.
    ///
    /// No cross-process lock is taken; the owner of the transport is
    /// responsible for serializing access.
    pub fn with_transport(transport: T) -> Self {
        Self {
            transport: Some(transport),
            lock: None,
            delays: true,
            compat_accepts: Cell::new(0),
        }
    }

    /// The underlying transport, if connected.
    pub fn transport(&self) -> Option<&T> {
        self.transport.as_ref()
    }

    /// Skip all waits (fixture tests only).
    #[cfg(test)]
    pub(crate) fn without_delays(mut self) -> Self {
        self.delays = false;
        self
    }

    fn sleep(&self, duration: Duration) {
        if self.delays {
            std::thread::sleep(duration);
        }
    }

    fn sleep_ms(&self, ms: u64) {
        self.sleep(Duration::from_millis(ms));
    }

    /// Send a command and return its complete, matching reply.
    ///
    /// Follows the official web app's retry logic (see the `protocol`
    /// module): after sending, wait (15 ms, or 100 ms for slow reads) and
    /// read the reply. A status below 0xA1 means "not ready": read again
    /// without resending, up to `NOT_READY_REREADS` times. A status above
    /// 0xA1, or a finished reply to a different command (category or opcode
    /// echo mismatch, e.g. left over from another process), means: resend.
    ///
    /// After `MAX_SENDS` sends, the last reply is still accepted if its
    /// status is in 0xA0..=0xAF and its echo matches (compatibility with
    /// earlier behavior, pending hardware verification; counted in
    /// [`Self::compat_accepts`]). Otherwise fail with
    /// [`Error::StaleResponse`] rather than parsing an unfinished reply.
    ///
    /// Set `LAMZU_TRACE=1` to log every command's status bytes to stderr.
    fn send_and_receive(&self, command: &[u8; 64]) -> Result<Response> {
        check_command_allowed(command)?;
        let transport = self.transport.as_ref().ok_or(Error::Disconnected)?;
        let mut trace = Trace::new(command);
        let mut last = Vec::new();

        for _ in 0..MAX_SENDS {
            // Serialize each send + read sequence against other processes:
            // a read landing between another process's send and read would
            // pick up the wrong reply.
            let _transaction = match &self.lock {
                Some(lock) => Some(lock.transaction()?),
                None => None,
            };

            // hidapi buffers carry the report ID (0) in front.
            let mut send_buf = [0u8; 65];
            send_buf[1..].copy_from_slice(command);
            transport.send_feature_report(&send_buf)?;
            trace.sends += 1;
            self.sleep(response_delay(command));

            let mut rereads = 0;
            loop {
                let mut recv_buf = [0u8; 65];
                let len = transport.get_feature_report(&mut recv_buf)?;
                let bytes = recv_buf[..len].to_vec();
                trace.statuses.push(reply_status(&bytes));
                last.clone_from(&bytes);
                match classify_reply(command, bytes) {
                    Reply::Ready(response) => {
                        trace.finish("ready");
                        return Ok(response);
                    }
                    Reply::NotReady if rereads < NOT_READY_REREADS => {
                        rereads += 1;
                        self.sleep(REREAD_INTERVAL);
                    }
                    Reply::NotReady | Reply::Resend => break,
                }
            }
        }

        if let Some(response) = compat_response(command, &last) {
            self.compat_accepts.set(self.compat_accepts.get() + 1);
            trace.finish("accepted (compat: status != 0xA1, echo matches)");
            return Ok(response);
        }
        trace.finish("stale");
        Err(Error::StaleResponse {
            expected_category: command_category(command),
            expected_opcode: command_opcode(command),
        })
    }

    /// How many replies were accepted through the 0xA0..=0xAF compatibility
    /// fallback (see [`Self::send_and_receive`]). Non-zero values are worth
    /// reporting: they show which status bytes the hardware really uses.
    pub fn compat_accepts(&self) -> u32 {
        self.compat_accepts.get()
    }

    /// Send a read command and return its validated response, detecting a
    /// sleeping mouse.
    ///
    /// While the mouse is asleep, powered off or out of range, the dongle
    /// still answers mouse queries with a valid header but all-zero data. An
    /// awake mouse never answers that way for the queries we use (profile
    /// and per-profile queries echo a non-zero profile ID, firmware and
    /// battery are never all zero), so an all-zero answer is either a sleeping
    /// mouse or a short transient after a write. Tell the two apart with the
    /// profile probe ([`Self::get_profile`]): if the mouse is asleep, fail
    /// with [`Error::MouseAsleep`]; otherwise read once more.
    ///
    /// Dongle queries (device ID 0x00) and writes are passed through.
    fn query(&self, command: &[u8; 64]) -> Result<Response> {
        let response = self.send_and_receive(command)?;
        let is_mouse_read =
            command_device(command) == DEVICE_ID_MOUSE && command_opcode(command) & 0x80 != 0;
        if !is_mouse_read || !response.has_zero_data() {
            return Ok(response);
        }
        self.get_profile()?;
        self.send_and_receive(command)
    }

    // ========================================================================
    // High-level read commands
    // ========================================================================

    /// Get the active profile (1-based), verifying that the mouse itself is
    /// answering.
    ///
    /// The dongle acknowledges commands even when the mouse is asleep or out
    /// of range, reporting profile 0 — a value an awake mouse never returns
    /// (profiles are 1-based). Profile 0 can also be a short transient while
    /// the device settles after a write (possibly from another process), so
    /// a zero reading is re-checked a few times before failing with
    /// [`Error::MouseAsleep`].
    pub fn get_profile(&self) -> Result<u8> {
        const ATTEMPTS: u32 = 3;
        let cmd = build_command(DEVICE_ID_MOUSE, 0x01, CATEGORY_GENERAL, OP_GET_PROFILE, &[]);
        for attempt in 1..=ATTEMPTS {
            let profile = self.send_and_receive(&cmd)?.data(DATA_PROFILE)?;
            if profile != 0 {
                return Ok(profile);
            }
            if attempt < ATTEMPTS {
                self.sleep_ms(100);
            }
        }
        Err(Error::MouseAsleep)
    }

    /// Alias for [`Self::get_profile`].
    pub fn active_profile(&self) -> Result<u8> {
        self.get_profile()
    }

    /// Check whether the mouse itself is answering (see [`Self::get_profile`]).
    pub fn is_mouse_responding(&self) -> Result<bool> {
        match self.get_profile() {
            Ok(_) => Ok(true),
            Err(Error::MouseAsleep) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Get battery status (percentage and charging state)
    pub fn get_battery(&self) -> Result<BatteryStatus> {
        let cmd = build_command(DEVICE_ID_MOUSE, 0x02, CATEGORY_GENERAL, OP_GET_BATTERY, &[]);
        let response = self.query(&cmd)?;

        Ok(BatteryStatus {
            percentage: response.data(DATA_BATTERY_PERCENT)?,
            charging: response.data(DATA_BATTERY_CHARGING)? != 0,
        })
    }

    /// Get the polling rate in Hz for the given profile
    pub fn get_polling_rate(&self, profile_id: u8) -> Result<u16> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_POLLING_RATE,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        let raw = response.data(DATA_PROFILE_VALUE)?;
        Ok(polling_rate_to_hz(raw))
    }

    /// Get the active DPI stage index (1-based)
    pub fn get_active_dpi_stage(&self, profile_id: u8) -> Result<u8> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_ACTIVE_DPI,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        response.data(DATA_PROFILE_VALUE)
    }

    /// Get all DPI stages for the given profile
    ///
    /// `stage_count` is the number of stages to request (typically 6)
    pub fn get_dpi_stages(&self, profile_id: u8, stage_count: u8) -> Result<Vec<DpiStage>> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x0A, // payload length for DPI query
            CATEGORY_CONFIG,
            OP_GET_DPI_STAGES,
            &[profile_id, stage_count],
        );
        let response = self.query(&cmd)?;

        // Data: profile echo, stage count, then X_hi, X_lo, Y_hi, Y_lo per stage.
        let num_stages = usize::from(response.data(DATA_DPI_STAGE_COUNT)?);
        // A truncated trailing stage (fewer than 4 bytes) is dropped.
        let stages = response
            .data_from(DATA_DPI_STAGES)
            .as_chunks::<4>()
            .0
            .iter()
            .take(num_stages)
            .map(|c| DpiStage {
                x: u16::from_be_bytes([c[0], c[1]]),
                y: u16::from_be_bytes([c[2], c[3]]),
            })
            .collect();

        Ok(stages)
    }

    /// Get the RGB color of each of the first `stage_count` DPI stages
    /// (the stage count from [`Self::get_dpi_stages`]; the reply itself does
    /// not carry a count).
    pub fn get_dpi_colors(&self, profile_id: u8, stage_count: usize) -> Result<Vec<RgbColor>> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x13, // payload length for color query
            CATEGORY_LIGHTING,
            OP_GET_DPI_COLORS,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        // Data: profile echo, then R, G, B per stage.
        let colors = response
            .data_from(DATA_DPI_COLORS)
            .as_chunks::<3>()
            .0
            .iter()
            .take(stage_count)
            .map(|c| RgbColor::new(c[0], c[1], c[2]))
            .collect();

        Ok(colors)
    }

    /// Get detailed information for a specific profile
    ///
    /// A read taken while the device is still settling (right after a profile
    /// switch) can come back zeroed, which would make a configured profile look
    /// unconfigured. Retry such a read a few times before believing it.
    pub fn get_profile_info(&self, profile_id: u8) -> Result<ProfileInfo> {
        const MAX_ATTEMPTS: u32 = 3;

        let mut info = self.read_profile_info(profile_id)?;
        for _ in 1..MAX_ATTEMPTS {
            if info.is_configured() {
                break;
            }
            self.sleep_ms(30);
            info = self.read_profile_info(profile_id)?;
        }

        Ok(info)
    }

    /// One pass of reading a profile's settings, without retry.
    fn read_profile_info(&self, profile_id: u8) -> Result<ProfileInfo> {
        let polling_rate = self.get_polling_rate(profile_id)?;
        let active_dpi_stage = self.get_active_dpi_stage(profile_id)?;
        let dpi_stages = self.get_dpi_stages(profile_id, DEFAULT_DPI_STAGE_COUNT)?;

        Ok(ProfileInfo {
            id: profile_id,
            polling_rate,
            active_dpi_stage,
            dpi_stages,
        })
    }

    /// Get information for all profiles
    pub fn get_all_profiles(&self) -> Result<Vec<ProfileInfo>> {
        let mut profiles = Vec::with_capacity(DEFAULT_PROFILE_COUNT as usize);
        for profile_id in 1..=DEFAULT_PROFILE_COUNT {
            profiles.push(self.get_profile_info(profile_id)?);
        }
        Ok(profiles)
    }

    /// Get information for all configured profiles (filters out unconfigured ones)
    pub fn get_configured_profiles(&self) -> Result<Vec<ProfileInfo>> {
        let all = self.get_all_profiles()?;
        Ok(all.into_iter().filter(|p| p.is_configured()).collect())
    }

    /// Get the mouse firmware version
    pub fn get_firmware_version(&self) -> Result<FirmwareVersion> {
        self.get_firmware_version_for_device(DEVICE_ID_MOUSE)
    }

    /// Get the dongle/receiver firmware version
    pub fn get_dongle_firmware_version(&self) -> Result<FirmwareVersion> {
        self.get_firmware_version_for_device(DEVICE_ID_DONGLE)
    }

    /// Get firmware version for a specific device ID
    fn get_firmware_version_for_device(&self, device_id: u8) -> Result<FirmwareVersion> {
        // Based on Lamzu source: [2]=device_id, [3]=16, [5]=129 (0x81)
        // No category byte used
        let mut cmd = [0u8; 64];
        cmd[2] = device_id;
        cmd[3] = 0x10; // payload length = 16
        cmd[5] = OP_GET_FIRMWARE_VERSION;

        let response = self.query(&cmd)?;

        // Data: major, minor, patch, build. A Maya X 8K mouse answers
        // 00 00 00 12 00 1c: firmware 0.0.0.18 (the official app ships
        // v0.0.0.19), followed by the wired USB PID 0x001C.
        Ok(FirmwareVersion {
            major: response.data(DATA_FIRMWARE)?,
            minor: response.data(DATA_FIRMWARE + 1)?,
            patch: response.data(DATA_FIRMWARE + 2)?,
            build: response.data(DATA_FIRMWARE + 3)?,
        })
    }

    /// Get the sleep timeout in seconds for the given profile, or `None`
    /// when the device reports it as disabled / unsupported.
    pub fn get_sleep_time(&self, profile_id: u8) -> Result<Option<u16>> {
        // Category 0x00, length 3 (profile + u16).
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x03,
            CATEGORY_GENERAL,
            OP_GET_SLEEP_TIME,
            &[profile_id],
        );
        let response = self.query(&cmd)?;
        let raw = u16::from_be_bytes([
            response.data(DATA_SLEEP_TIME)?,
            response.data(DATA_SLEEP_TIME + 1)?,
        ]);
        Ok(crate::rules::decode_sleep_time(raw))
    }

    /// Get debounce time in milliseconds for the given profile
    pub fn get_debounce_time(&self, profile_id: u8) -> Result<u8> {
        // Based on Lamzu source: [2]=2, [3]=2, [5]=136 (0x88), [6]=profile_id
        // No category byte (differs from LOD which uses category 0x01)
        let mut cmd = [0u8; 64];
        cmd[2] = DEVICE_ID_MOUSE;
        cmd[3] = 0x02;
        cmd[5] = OP_GET_DEBOUNCE;
        cmd[6] = profile_id;

        let response = self.query(&cmd)?;

        response.data(DATA_PROFILE_VALUE)
    }

    /// Get lift-off distance (LOD) for the given profile
    ///
    /// Returns the LOD in millimeters (0.7, 1 or 2 mm on most models; 1.3,
    /// 1.5 and 1.7 mm on PAW3955 models).
    pub fn get_lod(&self, profile_id: u8) -> Result<f32> {
        // Based on Lamzu source: [2]=2, [3]=2, [4]=1 (category), [5]=136 (0x88), [6]=profile_id
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_LOD,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        Ok(crate::rules::decode_lod(response.data(DATA_PROFILE_VALUE)?))
    }

    /// Get motion sync setting for the given profile
    ///
    /// Motion sync synchronizes sensor polling with USB polling rate.
    pub fn get_motion_sync(&self, profile_id: u8) -> Result<bool> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_MOTION_SYNC,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        Ok(response.data(DATA_PROFILE_VALUE)? == 1)
    }

    /// Get angle snap setting for the given profile
    ///
    /// Angle snap (also called line correction) straightens diagonal mouse movements.
    pub fn get_angle_snap(&self, profile_id: u8) -> Result<bool> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_ANGLE_SNAP,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        Ok(response.data(DATA_PROFILE_VALUE)? == 1)
    }

    /// Get angle tuning value for the given profile
    ///
    /// Returns the angle adjustment in degrees (the app allows -30..=30).
    pub fn get_angle_tune(&self, profile_id: u8) -> Result<i8> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_ANGLE_TUNE,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        // Value is stored as unsigned but represents signed
        Ok(response.data(DATA_PROFILE_VALUE)? as i8)
    }

    /// Get 20K FPS extreme mode for the given profile
    ///
    /// When enabled, uses 20K scanning rate for extreme performance.
    /// Higher power consumption than Competition Mode.
    /// Requires Competition Mode to be enabled first.
    pub fn get_extreme_20k_fps(&self, profile_id: u8) -> Result<bool> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_TRACKING_MODE,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        Ok(response.data(DATA_PROFILE_VALUE)? == 1)
    }

    /// Get ripple control setting for the given profile
    ///
    /// Ripple control reduces cursor jitter at low movement speeds.
    pub fn get_ripple_control(&self, profile_id: u8) -> Result<bool> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_RIPPLE_CONTROL,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        Ok(response.data(DATA_PROFILE_VALUE)? == 1)
    }

    /// Get performance mode for the given profile
    ///
    /// Opcode 0x8B: 1 = Competition, 0 = High-Speed.
    pub fn get_performance_mode(&self, profile_id: u8) -> Result<PerformanceMode> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_GET_HYPER_MODE,
            &[profile_id],
        );
        let response = self.query(&cmd)?;

        Ok(if response.data(DATA_PROFILE_VALUE)? == 1 {
            PerformanceMode::Competition
        } else {
            PerformanceMode::HighSpeed
        })
    }

    /// Get all sensor settings for the given profile
    pub fn get_sensor_settings(&self, profile_id: u8) -> Result<SensorSettings> {
        Ok(SensorSettings {
            motion_sync: self.get_motion_sync(profile_id)?,
            angle_snap: self.get_angle_snap(profile_id)?,
            angle_tune: self.get_angle_tune(profile_id)?,
            ripple_control: self.get_ripple_control(profile_id)?,
            lod_mm: self.get_lod(profile_id)?,
            extreme_20k_fps: self.get_extreme_20k_fps(profile_id)?,
            performance_mode: self.get_performance_mode(profile_id)?,
            debounce_ms: self.get_debounce_time(profile_id)?,
        })
    }

    // ========================================================================
    // High-level write commands
    // ========================================================================

    /// Set the active profile
    ///
    /// # Arguments
    /// * `profile_id` - Profile number (1-based, typically 1-5)
    ///
    /// # Errors
    /// Returns an error if the device rejects the command
    pub fn set_profile(&self, profile_id: u8) -> Result<()> {
        crate::rules::check_profile(profile_id)?;
        // Based on official Lamzu software:
        // [2] = 0x02 (device ID)
        // [3] = 0x01 (payload length)
        // [4] = 0x00 (no category - left as zero)
        // [5] = 0x05 (set profile opcode)
        // [6] = profile_id (1-based, passed directly)
        let mut cmd = [0u8; 64];
        cmd[2] = DEVICE_ID_MOUSE;
        cmd[3] = 0x01;
        // cmd[4] = 0 (no category for profile commands)
        cmd[5] = OP_SET_PROFILE;
        cmd[6] = profile_id;

        // The dongle would acknowledge the write even if the mouse is asleep.
        self.get_profile()?;
        self.send_and_receive(&cmd)?;

        // A profile switch takes a moment to apply. Returning immediately lets
        // the next command (often a separate process, e.g. a Stream Deck key)
        // read stale data back.
        self.sleep_ms(150);

        Ok(())
    }

    /// Set the active DPI stage for the given profile
    ///
    /// # Arguments
    /// * `profile_id` - Profile number (1-based, typically 1-5)
    /// * `stage` - DPI stage number (1-based, typically 1-6)
    ///
    /// # Errors
    /// Returns an error if the device rejects the command
    pub fn set_dpi_stage(&self, profile_id: u8, stage: u8) -> Result<()> {
        crate::rules::check_profile(profile_id)?;
        crate::rules::check_dpi_stage(stage)?;
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x02,
            CATEGORY_CONFIG,
            OP_SET_ACTIVE_DPI,
            &[profile_id, stage],
        );

        // The dongle would acknowledge the write even if the mouse is asleep.
        self.get_profile()?;
        self.send_and_receive(&cmd)?;

        Ok(())
    }

    // ========================================================================
    // Convenience methods
    // ========================================================================

    /// Get the current DPI value (from active profile and stage)
    ///
    /// This is a convenience method that combines getting the active profile,
    /// active DPI stage, and DPI stages to return the current DPI value.
    pub fn get_current_dpi(&self) -> Result<DpiStage> {
        let profile = self.get_profile()?;
        let active_stage = self.get_active_dpi_stage(profile)?;
        let stages = self.get_dpi_stages(profile, DEFAULT_DPI_STAGE_COUNT)?;

        stage_at(&stages, active_stage).ok_or_else(|| Error::BadResponse {
            opcode: OP_GET_ACTIVE_DPI,
            reason: format!("active DPI stage {active_stage} not found in stages list"),
        })
    }
}

#[cfg(test)]
mod tests;

/// Per-command status trace, printed to stderr when `LAMZU_TRACE` is set to
/// anything but empty or `0`.
struct Trace {
    device: u8,
    category: u8,
    opcode: u8,
    sends: u32,
    statuses: Vec<u8>,
}

impl Trace {
    fn new(command: &[u8; 64]) -> Self {
        Self {
            device: command_device(command),
            category: command_category(command),
            opcode: command_opcode(command),
            sends: 0,
            statuses: Vec::new(),
        }
    }

    fn enabled() -> bool {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        *ENABLED
            .get_or_init(|| std::env::var("LAMZU_TRACE").is_ok_and(|v| !v.is_empty() && v != "0"))
    }

    fn finish(&self, outcome: &str) {
        if Self::enabled() {
            let statuses: Vec<String> = self.statuses.iter().map(|s| format!("{s:02X}")).collect();
            eprintln!(
                "lamzu-trace dev={:02X} cat={:02X} op={:02X} sends={} reads={} status=[{}] -> {}",
                self.device,
                self.category,
                self.opcode,
                self.sends,
                self.statuses.len(),
                statuses.join(" "),
                outcome
            );
        }
    }
}
