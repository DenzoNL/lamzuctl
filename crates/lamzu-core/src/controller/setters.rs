//! Per-profile setters.
//!
//! Every setter validates its arguments (and the model's capabilities, when
//! the USB IDs identify the model) before anything is sent, writes, waits
//! for the device to apply the value, reads the setting back and returns
//! the value the device reports. If that differs from what was written the
//! setter fails with [`Error::WriteNotApplied`].
//!
//! Each write persists to the mouse's flash immediately; there is no
//! separate save command. Callers should write on commit, not on every
//! slider tick.
//!
//! Dependency rules (PROTOCOL.md §11) are applied here:
//! - 20K FPS can only be turned on in Competition mode
//!   ([`Error::Blocked`] otherwise).
//! - Switching to High-Speed also writes 20K FPS off, after the mode.
//! - Turning X/Y split off rewrites every stage with Y = X.
//! - Changing the stage count first clamps the active stage to the new
//!   count.

use std::fmt::Debug;

use super::DeviceController;
use crate::device_db::{Capabilities, Connection};
use crate::error::{Error, Result};
use crate::protocol::*;
use crate::rules::{self, DEFAULT_STAGE_DPI};
use crate::transport::Transport;
use crate::types::*;

/// The raw stage table of a profile: stage count and all six slots (slots
/// past the count are not in use and may hold leftovers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DpiTable {
    pub(crate) count: u8,
    pub(crate) slots: [DpiStage; DPI_TABLE_SLOTS],
}

impl DpiTable {
    fn stages(&self) -> &[DpiStage] {
        &self.slots[..usize::from(self.count).min(DPI_TABLE_SLOTS)]
    }
}

const ZERO_STAGE: DpiStage = DpiStage { x: 0, y: 0 };

/// Fail with [`Error::WriteNotApplied`] unless `actual == expected`.
fn confirm<V: PartialEq + Debug>(setting: &'static str, expected: V, actual: V) -> Result<V> {
    if actual == expected {
        Ok(actual)
    } else {
        Err(Error::WriteNotApplied {
            setting,
            expected: format!("{expected:?}"),
            actual: format!("{actual:?}"),
        })
    }
}

fn check_bool_byte(value: u8) -> bool {
    value == 1
}

impl<T: Transport> DeviceController<T> {
    /// Capabilities of the connected model, when the USB IDs identify one.
    pub fn capabilities(&self) -> Option<&'static Capabilities> {
        self.known_device()
            .and_then(|d| d.model())
            .map(|m| &m.capabilities)
    }

    /// Connection type, when the USB IDs are in the device database.
    pub fn connection(&self) -> Option<Connection> {
        self.known_device().map(|d| d.connection)
    }

    /// Send a mouse write and wait for it to settle before a read-back.
    fn write(&self, len: u8, category: u8, opcode: u8, params: &[u8]) -> Result<()> {
        let cmd = build_command(DEVICE_ID_MOUSE, len, category, opcode, params);
        self.send_and_receive(&cmd)?;
        self.sleep(settle_delay(&cmd));
        Ok(())
    }

    /// Per-profile single-byte write: `[4] = 2`, `[7]` = profile, `[8]` = value.
    fn write_profile_byte(
        &self,
        category: u8,
        opcode: u8,
        profile_id: u8,
        value: u8,
    ) -> Result<()> {
        self.write(0x02, category, opcode, &[profile_id, value])
    }

    /// Write a boolean setting and read it back.
    fn set_flag(
        &self,
        setting: &'static str,
        get_op: u8,
        set_op: u8,
        profile_id: u8,
        on: bool,
    ) -> Result<bool> {
        rules::check_profile(profile_id)?;
        self.write_profile_byte(CATEGORY_CONFIG, set_op, profile_id, u8::from(on))?;
        let actual = check_bool_byte(self.get_profile_byte(CATEGORY_CONFIG, get_op, profile_id)?);
        confirm(setting, on, actual)
    }

    // ------------------------------------------------------------------
    // Single-value settings
    // ------------------------------------------------------------------

    /// Set the polling rate (Hz). Returns the rate read back.
    pub fn set_polling_rate(&self, profile_id: u8, hz: u16) -> Result<u16> {
        rules::check_profile(profile_id)?;
        let code = rules::check_polling_rate(hz, self.capabilities(), self.connection())?;
        self.write_profile_byte(CATEGORY_CONFIG, OP_SET_POLLING_RATE, profile_id, code)?;
        confirm("polling rate", hz, self.get_polling_rate(profile_id)?)
    }

    /// Set the lift-off distance (mm). Returns the distance read back.
    pub fn set_lod(&self, profile_id: u8, mm: f32) -> Result<f32> {
        rules::check_profile(profile_id)?;
        let code = rules::check_lod(mm, self.capabilities())?;
        self.write_profile_byte(CATEGORY_CONFIG, OP_SET_LOD, profile_id, code)?;
        let actual = self.get_lod_code(profile_id)?;
        confirm("lift-off distance", code, actual).map(rules::decode_lod)
    }

    /// Set the debounce time (0..=15 ms). Returns the time read back.
    pub fn set_debounce_time(&self, profile_id: u8, ms: u8) -> Result<u8> {
        rules::check_profile(profile_id)?;
        rules::check_debounce(ms)?;
        self.write_profile_byte(CATEGORY_GENERAL, OP_SET_DEBOUNCE, profile_id, ms)?;
        confirm("debounce", ms, self.get_debounce_time(profile_id)?)
    }

    /// Set motion sync. Returns the state read back.
    pub fn set_motion_sync(&self, profile_id: u8, on: bool) -> Result<bool> {
        self.set_flag(
            "motion sync",
            OP_GET_MOTION_SYNC,
            OP_SET_MOTION_SYNC,
            profile_id,
            on,
        )
    }

    /// Set angle snapping. Returns the state read back.
    pub fn set_angle_snap(&self, profile_id: u8, on: bool) -> Result<bool> {
        self.set_flag(
            "angle snap",
            OP_GET_ANGLE_SNAP,
            OP_SET_ANGLE_SNAP,
            profile_id,
            on,
        )
    }

    /// Set ripple control. Returns the state read back.
    pub fn set_ripple_control(&self, profile_id: u8, on: bool) -> Result<bool> {
        self.set_flag(
            "ripple control",
            OP_GET_RIPPLE_CONTROL,
            OP_SET_RIPPLE_CONTROL,
            profile_id,
            on,
        )
    }

    /// Set angle tune (-30..=30 degrees, sent as two's complement). Returns
    /// the value read back.
    pub fn set_angle_tune(&self, profile_id: u8, degrees: i8) -> Result<i8> {
        rules::check_profile(profile_id)?;
        if self.capabilities().is_some_and(|c| !c.angle_tune) {
            return Err(Error::Unsupported("this model has no angle tune"));
        }
        rules::check_angle_tune(degrees)?;
        self.write_profile_byte(
            CATEGORY_CONFIG,
            OP_SET_ANGLE_TUNE,
            profile_id,
            degrees.to_be_bytes()[0],
        )?;
        confirm("angle tune", degrees, self.get_angle_tune(profile_id)?)
    }

    /// Set the sleep timeout (seconds, one of the model's options). Returns
    /// the timeout read back.
    pub fn set_sleep_time(&self, profile_id: u8, seconds: u16) -> Result<u16> {
        rules::check_profile(profile_id)?;
        rules::check_sleep_time(seconds, self.capabilities())?;
        let [hi, lo] = seconds.to_be_bytes();
        self.write(
            0x03,
            CATEGORY_GENERAL,
            OP_SET_SLEEP_TIME,
            &[profile_id, hi, lo],
        )?;
        confirm(
            "sleep time",
            Some(seconds),
            self.get_sleep_time(profile_id)?,
        )
        .map(|_| seconds)
    }

    /// Set the performance mode. Switching to High-Speed also turns 20K FPS
    /// off afterwards, as the official app does. Returns the mode read back.
    pub fn set_performance_mode(
        &self,
        profile_id: u8,
        mode: PerformanceMode,
    ) -> Result<PerformanceMode> {
        rules::check_profile(profile_id)?;
        let value = u8::from(mode == PerformanceMode::Competition);
        self.write_profile_byte(CATEGORY_CONFIG, OP_SET_HYPER_MODE, profile_id, value)?;
        if let Some(fps) = rules::extreme_20k_fps_after_mode_change(mode) {
            self.write_profile_byte(
                CATEGORY_CONFIG,
                OP_SET_TRACKING_MODE,
                profile_id,
                u8::from(fps),
            )?;
            confirm("20K FPS", fps, self.get_extreme_20k_fps(profile_id)?)?;
        }
        confirm(
            "performance mode",
            mode,
            self.get_performance_mode(profile_id)?,
        )
    }

    /// Turn 20K FPS on or off. Turning it on requires Competition mode
    /// ([`Error::Blocked`] otherwise; nothing is written). Returns the state
    /// read back.
    pub fn set_extreme_20k_fps(&self, profile_id: u8, on: bool) -> Result<bool> {
        rules::check_profile(profile_id)?;
        if on && !rules::extreme_20k_fps_allowed(self.get_performance_mode(profile_id)?) {
            return Err(Error::Blocked(rules::RULE_20K_FPS_NEEDS_COMPETITION));
        }
        self.set_flag(
            "20K FPS",
            OP_GET_TRACKING_MODE,
            OP_SET_TRACKING_MODE,
            profile_id,
            on,
        )
    }

    // ------------------------------------------------------------------
    // DPI
    // ------------------------------------------------------------------

    /// Read the raw stage table (count and all six slots).
    pub(crate) fn read_dpi_table(&self, profile_id: u8) -> Result<DpiTable> {
        let cmd = build_command(
            DEVICE_ID_MOUSE,
            0x0A,
            CATEGORY_CONFIG,
            OP_GET_DPI_STAGES,
            &[profile_id, DEFAULT_DPI_STAGE_COUNT],
        );
        let response = self.send_and_receive(&cmd)?;
        let count = response.data(DATA_DPI_STAGE_COUNT)?;
        let mut slots = [ZERO_STAGE; DPI_TABLE_SLOTS];
        for (slot, c) in slots
            .iter_mut()
            .zip(response.data_from(DATA_DPI_STAGES).as_chunks::<4>().0)
        {
            *slot = DpiStage {
                x: u16::from_be_bytes([c[0], c[1]]),
                y: u16::from_be_bytes([c[2], c[3]]),
            };
        }
        Ok(DpiTable { count, slots })
    }

    /// Write the stage table: `[4] = 0x1A`, `[7]` profile, `[8]` count,
    /// then `count` stages; the remaining slots are zero (as the app sends
    /// it).
    fn write_dpi_table(&self, profile_id: u8, stages: &[DpiStage]) -> Result<()> {
        let mut params = [0u8; 2 + 4 * DPI_TABLE_SLOTS];
        params[0] = profile_id;
        params[1] = stages.len() as u8;
        for (chunk, s) in params[2..].as_chunks_mut::<4>().0.iter_mut().zip(stages) {
            chunk[..2].copy_from_slice(&s.x.to_be_bytes());
            chunk[2..].copy_from_slice(&s.y.to_be_bytes());
        }
        self.write(
            DPI_TABLE_WRITE_LEN,
            CATEGORY_CONFIG,
            OP_SET_DPI_STAGES,
            &params,
        )
    }

    /// Validate stage values against the model's DPI range and the X/Y
    /// split rule.
    fn check_stages(&self, profile_id: u8, stages: &[DpiStage]) -> Result<()> {
        rules::check_stage_count(stages.len())?;
        let max = rules::max_dpi(self.capabilities());
        for &s in stages {
            rules::check_dpi(s, max)?;
        }
        if stages.iter().any(|s| s.x != s.y) && !self.get_xy_split(profile_id)? {
            return Err(Error::InvalidArgument(
                "X and Y differ but X/Y split is off; turn X/Y split on first".into(),
            ));
        }
        Ok(())
    }

    /// Write the table after clamping the active stage to the new count
    /// (when it shrinks), then read both back.
    fn apply_dpi_table(
        &self,
        profile_id: u8,
        current: &DpiTable,
        stages: &[DpiStage],
    ) -> Result<Vec<DpiStage>> {
        let count = stages.len() as u8;
        if count < current.count {
            let active = self.get_active_dpi_stage(profile_id)?;
            let clamped = rules::clamp_active_stage(active, count);
            if clamped != active {
                self.write_active_dpi_stage(profile_id, clamped)?;
            }
        }
        self.write_dpi_table(profile_id, stages)?;
        let after = self.read_dpi_table(profile_id)?;
        confirm("DPI stages", stages, after.stages())?;
        Ok(after.stages().to_vec())
    }

    /// Replace the whole stage table; the number of stages (1..=5) becomes
    /// the stage count. With X/Y split off every stage must have X == Y.
    /// Returns the table read back.
    pub fn set_dpi_stages(&self, profile_id: u8, stages: &[DpiStage]) -> Result<Vec<DpiStage>> {
        rules::check_profile(profile_id)?;
        self.check_stages(profile_id, stages)?;
        let current = self.read_dpi_table(profile_id)?;
        self.apply_dpi_table(profile_id, &current, stages)
    }

    /// Change the value of one stage (1-based, within the stage count),
    /// keeping the others (read-modify-write). Returns the table read back.
    pub fn set_dpi_stage_value(
        &self,
        profile_id: u8,
        stage: u8,
        dpi: DpiStage,
    ) -> Result<Vec<DpiStage>> {
        rules::check_profile(profile_id)?;
        rules::check_dpi_stage(stage)?;
        let current = self.read_dpi_table(profile_id)?;
        if stage > current.count {
            return Err(Error::InvalidArgument(format!(
                "DPI stage {stage} is not enabled (profile {profile_id} has {} stages)",
                current.count
            )));
        }
        let mut stages = current.stages().to_vec();
        stages[usize::from(stage - 1)] = dpi;
        self.check_stages(profile_id, &stages)?;
        self.apply_dpi_table(profile_id, &current, &stages)
    }

    /// Change the number of stages (1..=5). New stages keep a leftover slot
    /// value if there is one, otherwise get 400 / 800 / 1600 / 3200 / 6400
    /// DPI. The active stage is clamped first. Returns the table read back.
    pub fn set_dpi_stage_count(&self, profile_id: u8, count: u8) -> Result<Vec<DpiStage>> {
        rules::check_profile(profile_id)?;
        rules::check_stage_count(usize::from(count))?;
        let current = self.read_dpi_table(profile_id)?;
        let max = rules::max_dpi(self.capabilities());
        let stages: Vec<DpiStage> = (0..usize::from(count))
            .map(|i| match current.slots[i] {
                s if s.x != 0 => s,
                _ => {
                    let dpi = match DEFAULT_STAGE_DPI[i] {
                        0 => max,
                        d => d,
                    };
                    DpiStage { x: dpi, y: dpi }
                }
            })
            .collect();
        self.check_stages(profile_id, &stages)?;
        self.apply_dpi_table(profile_id, &current, &stages)
    }

    fn write_active_dpi_stage(&self, profile_id: u8, stage: u8) -> Result<()> {
        self.write_profile_byte(CATEGORY_CONFIG, OP_SET_ACTIVE_DPI, profile_id, stage)
    }

    /// Set the active DPI stage (1-based, within the profile's stage count).
    /// Returns the stage read back.
    pub fn set_dpi_stage(&self, profile_id: u8, stage: u8) -> Result<u8> {
        rules::check_profile(profile_id)?;
        rules::check_dpi_stage(stage)?;
        let count = self.read_dpi_table(profile_id)?.count;
        if stage > count {
            return Err(Error::InvalidArgument(format!(
                "DPI stage {stage} is not enabled (profile {profile_id} has {count} stages)"
            )));
        }
        self.write_active_dpi_stage(profile_id, stage)?;
        confirm(
            "active DPI stage",
            stage,
            self.get_active_dpi_stage(profile_id)?,
        )
    }

    /// Turn separate X/Y DPI on or off. Turning it off rewrites every stage
    /// with Y = X (as the app does). Returns the state read back.
    pub fn set_xy_split(&self, profile_id: u8, on: bool) -> Result<bool> {
        rules::check_profile(profile_id)?;
        if self.capabilities().is_some_and(|c| !c.xy_split) {
            return Err(Error::Unsupported("this model has no X/Y split"));
        }
        let state = self.set_flag(
            "X/Y split",
            OP_GET_XY_SPLIT,
            OP_SET_XY_SPLIT,
            profile_id,
            on,
        )?;
        if !on {
            let current = self.read_dpi_table(profile_id)?;
            let merged = rules::stages_without_xy_split(current.stages());
            if merged != current.stages() {
                self.apply_dpi_table(profile_id, &current, &merged)?;
            }
        }
        Ok(state)
    }

    /// Set the LED colours of the first `colors.len()` stages (1..=6);
    /// the remaining triplets are written as zero, as the app does.
    /// Returns the colours read back.
    pub fn set_dpi_colors(&self, profile_id: u8, colors: &[RgbColor]) -> Result<Vec<RgbColor>> {
        rules::check_profile(profile_id)?;
        if colors.is_empty() || colors.len() > DPI_TABLE_SLOTS {
            return Err(Error::InvalidArgument(format!(
                "{} DPI colours out of range (1-{DPI_TABLE_SLOTS})",
                colors.len()
            )));
        }
        let mut params = [0u8; 1 + 3 * DPI_TABLE_SLOTS];
        params[0] = profile_id;
        for (chunk, c) in params[1..].as_chunks_mut::<3>().0.iter_mut().zip(colors) {
            chunk.copy_from_slice(&[c.r, c.g, c.b]);
        }
        self.write(
            DPI_COLORS_LEN,
            CATEGORY_LIGHTING,
            OP_SET_DPI_COLORS,
            &params,
        )?;
        let actual = self.get_dpi_colors(profile_id, colors.len())?;
        confirm("DPI colours", colors, &actual)?;
        Ok(actual)
    }

    /// Set the LED colour of one stage (1-based, within the stage count),
    /// keeping the other stages' colours. Returns the colours read back.
    pub fn set_dpi_color(&self, profile_id: u8, stage: u8, rgb: RgbColor) -> Result<Vec<RgbColor>> {
        rules::check_profile(profile_id)?;
        rules::check_dpi_stage(stage)?;
        let count = self.read_dpi_table(profile_id)?.count;
        if stage > count {
            return Err(Error::InvalidArgument(format!(
                "DPI stage {stage} is not enabled (profile {profile_id} has {count} stages)"
            )));
        }
        let mut colors = self.get_dpi_colors(profile_id, usize::from(count))?;
        colors[usize::from(stage - 1)] = rgb;
        self.set_dpi_colors(profile_id, &colors)
    }

    // ------------------------------------------------------------------
    // Generic entry point
    // ------------------------------------------------------------------

    /// Apply one [`Setting`] to a profile and return the setting as read
    /// back from the device.
    pub fn apply(&self, profile_id: u8, setting: &Setting) -> Result<Setting> {
        Ok(match *setting {
            Setting::ActiveDpiStage(s) => {
                Setting::ActiveDpiStage(self.set_dpi_stage(profile_id, s)?)
            }
            Setting::DpiStages(ref stages) => {
                Setting::DpiStages(self.set_dpi_stages(profile_id, stages)?)
            }
            Setting::DpiStageCount(n) => {
                Setting::DpiStages(self.set_dpi_stage_count(profile_id, n)?)
            }
            Setting::DpiStageValue { stage, dpi } => {
                Setting::DpiStages(self.set_dpi_stage_value(profile_id, stage, dpi)?)
            }
            Setting::DpiColor { stage, rgb } => {
                let colors = self.set_dpi_color(profile_id, stage, rgb)?;
                Setting::DpiColor {
                    stage,
                    rgb: colors[usize::from(stage - 1)],
                }
            }
            Setting::PollingRate(hz) => {
                Setting::PollingRate(self.set_polling_rate(profile_id, hz)?)
            }
            Setting::LiftOff(mm) => Setting::LiftOff(self.set_lod(profile_id, mm)?),
            Setting::Debounce(ms) => Setting::Debounce(self.set_debounce_time(profile_id, ms)?),
            Setting::MotionSync(on) => Setting::MotionSync(self.set_motion_sync(profile_id, on)?),
            Setting::AngleSnap(on) => Setting::AngleSnap(self.set_angle_snap(profile_id, on)?),
            Setting::AngleTune(d) => Setting::AngleTune(self.set_angle_tune(profile_id, d)?),
            Setting::Ripple(on) => Setting::Ripple(self.set_ripple_control(profile_id, on)?),
            Setting::PerformanceMode(m) => {
                Setting::PerformanceMode(self.set_performance_mode(profile_id, m)?)
            }
            Setting::Fps20k(on) => Setting::Fps20k(self.set_extreme_20k_fps(profile_id, on)?),
            Setting::SleepTime(s) => Setting::SleepTime(self.set_sleep_time(profile_id, s)?),
            Setting::XySplit(on) => Setting::XySplit(self.set_xy_split(profile_id, on)?),
        })
    }
}
