//! Device controller for communicating with Lamzu mice

use std::sync::OnceLock;
use std::time::Duration;

use crate::device::list_devices;
use crate::device_db::{KnownDevice, lookup_device};
use crate::error::{Error, Result};
use crate::lock::DeviceLock;
use crate::protocol::*;
use crate::settle::{PROFILE_SWITCH_SETTLE, SettleHandle};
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
    /// USB vendor/product ID of the device (0 if unknown).
    usb_ids: (u16, u16),
    /// Settling window after a profile switch or re-link (see the `settle`
    /// module): persistent 0xA0 is re-read instead of meaning "asleep".
    settle: SettleHandle,
}

impl DeviceController<HidTransport> {
    /// Create a controller that is not yet connected to a device.
    pub fn new() -> Result<Self> {
        Ok(Self {
            transport: None,
            lock: None,
            delays: true,
            usb_ids: (0, 0),
            settle: SettleHandle::new(),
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
        let transport = HidTransport::open(path)?;
        self.usb_ids = (transport.vendor_id(), transport.product_id());
        self.transport = Some(transport);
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
            usb_ids: (0, 0),
            settle: SettleHandle::new(),
        }
    }

    /// Tell the controller which USB device the transport talks to (done
    /// automatically by [`DeviceController::connect_path`]).
    pub fn with_usb_ids(mut self, vendor_id: u16, product_id: u16) -> Self {
        self.usb_ids = (vendor_id, product_id);
        self
    }

    /// USB vendor and product ID of the device ((0, 0) if unknown).
    pub fn usb_ids(&self) -> (u16, u16) {
        self.usb_ids
    }

    /// The device's entry in the device database, if known.
    pub fn known_device(&self) -> Option<&'static KnownDevice> {
        lookup_device(self.usb_ids.0, self.usb_ids.1)
    }

    /// The underlying transport, if connected.
    pub fn transport(&self) -> Option<&T> {
        self.transport.as_ref()
    }

    /// Skip all waits (fixture tests and the simulated device only).
    #[cfg(any(test, feature = "fake-device"))]
    pub(crate) fn without_delays(mut self) -> Self {
        self.delays = false;
        self
    }

    fn sleep(&self, duration: Duration) {
        if self.delays {
            std::thread::sleep(duration);
        } else {
            // Keep settle deadlines meaningful without waiting.
            self.settle.advance(duration);
        }
    }

    /// The device's settling window, shared: an event thread can extend it
    /// on a link-up (`04 06 01` / `04 A5`) while this controller is busy.
    pub fn settle_handle(&self) -> SettleHandle {
        self.settle.clone()
    }

    /// Treat persistent 0xA0 from the mouse as "still settling" rather than
    /// "asleep" for at least `window` from now.
    pub fn settle_for(&self, window: Duration) {
        self.settle.extend(window);
    }

    /// Whether the device is in a settling window (after a profile switch
    /// or a link-up).
    pub fn is_settling(&self) -> bool {
        self.settle.is_settling()
    }

    fn sleep_ms(&self, ms: u64) {
        self.sleep(Duration::from_millis(ms));
    }

    /// Send a command and return its complete, matching reply.
    ///
    /// Follows the official web app's retry logic (see the `protocol`
    /// module), adjusted by hardware observation on a Maya X 8K:
    /// - after sending, wait 15 ms (100 ms for slow reads) and read;
    /// - status 0xA1 with matching category/opcode echo: done (an awake
    ///   mouse answers every read command this way on the first read);
    /// - status below 0xA1: not ready, read again without resending, up to
    ///   `NOT_READY_REREADS` times at 15 ms (about 450 ms);
    /// - if a mouse command (device 0x02) is still 0xA0 after that, the
    ///   mouse is asleep / off / out of range: the dongle answers 0xA0 with
    ///   the echo intact and a zero payload for as long as it sleeps.
    ///   Fail with [`Error::MouseAsleep`] right away rather than continuing
    ///   into the app's ~2.4 s resend loop;
    /// - except while settling (after a profile switch or a link-up, see
    ///   [`Self::settle_handle`]): the radio is re-linking and answers 0xA0
    ///   the same way, so keep re-reading every 15 ms until the window ends
    ///   and only then report [`Error::MouseAsleep`];
    /// - status above 0xA1, or a finished reply to a different command
    ///   (e.g. left over from another process): resend, up to `MAX_SENDS`
    ///   times, then fail with [`Error::StaleResponse`].
    ///
    /// Set `LAMZU_TRACE=1` to log every command's status bytes to stderr.
    fn send_and_receive(&self, command: &[u8; 64]) -> Result<Response> {
        check_command_allowed(command)?;
        let transport = self.transport.as_ref().ok_or(Error::Disconnected)?;
        let mut trace = Trace::new(command);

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
                trace.record(&bytes);
                let asleep = is_mouse_asleep_reply(command, &bytes);
                match classify_reply(command, bytes) {
                    Reply::Ready(response) => {
                        trace.finish("ready");
                        return Ok(response);
                    }
                    Reply::NotReady if rereads < NOT_READY_REREADS => {
                        rereads += 1;
                        self.sleep(REREAD_INTERVAL);
                    }
                    Reply::NotReady if asleep && self.settle.is_settling() => {
                        trace.settling = true;
                        self.sleep(REREAD_INTERVAL);
                    }
                    Reply::NotReady if asleep => {
                        trace.finish("mouse asleep");
                        return Err(Error::MouseAsleep);
                    }
                    Reply::NotReady | Reply::Resend => break,
                }
            }
        }

        trace.finish("stale");
        Err(Error::StaleResponse {
            expected_category: command_category(command),
            expected_opcode: command_opcode(command),
        })
    }

    /// Send a raw **read** command (opcode bit 7 set) and return the full
    /// hidapi reply buffer (report ID at `[0]`, status at `[1]`).
    ///
    /// For diagnostics and capturing fixtures. Writes are refused with
    /// [`Error::Unsupported`].
    pub fn read_raw(
        &self,
        device_id: u8,
        len: u8,
        category: u8,
        opcode: u8,
        params: &[u8],
    ) -> Result<Vec<u8>> {
        if opcode & 0x80 == 0 {
            return Err(Error::Unsupported("read_raw only sends read commands"));
        }
        if params.len() > 58 {
            return Err(Error::InvalidArgument("too many parameters".into()));
        }
        let cmd = build_command(device_id, len, category, opcode, params);
        Ok(self.send_and_receive(&cmd)?.into_bytes())
    }

    // ========================================================================
    // High-level read commands
    // ========================================================================

    /// Get the active profile (1-based).
    ///
    /// Fails with [`Error::MouseAsleep`] when the mouse does not answer
    /// (like every other mouse query, see [`Self::send_and_receive`]).
    pub fn get_profile(&self) -> Result<u8> {
        let cmd = build_command(DEVICE_ID_MOUSE, 0x01, CATEGORY_GENERAL, OP_GET_PROFILE, &[]);
        match self.send_and_receive(&cmd)?.data(DATA_PROFILE)? {
            // Profiles are 1-based; 0 is never a valid answer.
            0 => Err(Error::MouseAsleep),
            profile => Ok(profile),
        }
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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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

        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;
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

        let response = self.send_and_receive(&cmd)?;

        response.data(DATA_PROFILE_VALUE)
    }

    /// Get lift-off distance (LOD) for the given profile
    ///
    /// Returns the LOD in millimeters (0.7, 1 or 2 mm on most models; 1.3,
    /// 1.5 and 1.7 mm on PAW3955 models).
    pub fn get_lod(&self, profile_id: u8) -> Result<f32> {
        Ok(crate::rules::decode_lod(self.get_lod_code(profile_id)?))
    }

    /// Raw LOD code (see [`crate::rules::lod_code`]).
    fn get_lod_code(&self, profile_id: u8) -> Result<u8> {
        self.get_profile_byte(CATEGORY_CONFIG, OP_GET_LOD, profile_id)
    }

    /// Get whether separate X and Y DPI values are enabled for the given
    /// profile.
    pub fn get_xy_split(&self, profile_id: u8) -> Result<bool> {
        Ok(self.get_profile_byte(CATEGORY_CONFIG, OP_GET_XY_SPLIT, profile_id)? == 1)
    }

    /// Per-profile single-byte read: `[4] = 2`, `[7]` = profile, value at
    /// `[8]` of the reply.
    fn get_profile_byte(&self, category: u8, opcode: u8, profile_id: u8) -> Result<u8> {
        let cmd = build_command(DEVICE_ID_MOUSE, 0x02, category, opcode, &[profile_id]);
        self.send_and_receive(&cmd)?.data(DATA_PROFILE_VALUE)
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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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
        let response = self.send_and_receive(&cmd)?;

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

    /// Set the active profile.
    ///
    /// See [`Self::set_active_profile`]; this variant drops the read-back.
    pub fn set_profile(&self, profile_id: u8) -> Result<()> {
        self.set_active_profile(profile_id).map(drop)
    }

    /// Set the active profile and return the profile read back.
    ///
    /// A host profile switch makes the mouse re-link its radio [HW]: for up
    /// to ~1 s mouse commands answer 0xA0 as if it were asleep. The write
    /// therefore opens a settling window of [`PROFILE_SWITCH_SETTLE`]
    /// during which every command (this read-back included) re-reads
    /// instead of failing with [`Error::MouseAsleep`]. This returns as soon
    /// as the device reports the new profile; if it still reports another
    /// one when the window ends, it fails with [`Error::WriteNotApplied`].
    pub fn set_active_profile(&self, profile_id: u8) -> Result<u8> {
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

        self.send_and_receive(&cmd)?;
        self.settle.extend(PROFILE_SWITCH_SETTLE);

        // A profile switch takes a moment to apply; a read straight away
        // can still see the old profile. Re-read until the new one shows,
        // for as long as the window runs.
        self.sleep(PROFILE_APPLY_DELAY);
        loop {
            match self.get_profile() {
                Ok(actual) if actual == profile_id => return Ok(actual),
                Ok(_) | Err(Error::MouseAsleep) if self.settle.is_settling() => {
                    self.sleep(REREAD_INTERVAL * 2);
                }
                Ok(actual) => {
                    return Err(Error::WriteNotApplied {
                        setting: "active profile",
                        expected: profile_id.to_string(),
                        actual: actual.to_string(),
                    });
                }
                Err(e) => return Err(e),
            }
        }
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

/// Wait after a set-active-profile write before reading the profile back.
const PROFILE_APPLY_DELAY: Duration = Duration::from_millis(50);

mod setters;
#[cfg(test)]
mod tests;

/// Per-command status trace, printed to stderr when `LAMZU_TRACE` is set to
/// anything but empty or `0`.
struct Trace {
    device: u8,
    category: u8,
    opcode: u8,
    sends: u32,
    /// Whether a persistent 0xA0 was re-read through a settling window.
    settling: bool,
    /// Status byte per read, with the category/opcode echo appended when
    /// it does not match the command, e.g. `A1(01/80)`.
    statuses: Vec<String>,
}

impl Trace {
    fn new(command: &[u8; 64]) -> Self {
        Self {
            device: command_device(command),
            category: command_category(command),
            opcode: command_opcode(command),
            sends: 0,
            settling: false,
            statuses: Vec::new(),
        }
    }

    fn enabled() -> bool {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        *ENABLED
            .get_or_init(|| std::env::var("LAMZU_TRACE").is_ok_and(|v| !v.is_empty() && v != "0"))
    }

    fn record(&mut self, reply: &[u8]) {
        if !Self::enabled() {
            return;
        }
        let status = reply_status(reply);
        let echo = (
            reply.get(LAYOUT.category).copied(),
            reply.get(LAYOUT.opcode).copied(),
        );
        self.statuses.push(match echo {
            (Some(c), Some(o)) if (c, o) != (self.category, self.opcode) => {
                format!("{status:02X}({c:02X}/{o:02X})")
            }
            _ => format!("{status:02X}"),
        });
    }

    fn finish(&self, outcome: &str) {
        if Self::enabled() {
            let statuses = &self.statuses;
            eprintln!(
                "lamzu-trace dev={:02X} cat={:02X} op={:02X} sends={} reads={} status=[{}] -> {}{}",
                self.device,
                self.category,
                self.opcode,
                self.sends,
                self.statuses.len(),
                statuses.join(" "),
                outcome,
                if self.settling { " (settling)" } else { "" }
            );
        }
    }
}
