//! Setting ranges, encodings and inter-setting dependency rules.
//!
//! These mirror what the official LAMZU web app (Aurora / WEB HUB 1.0.40)
//! enforces in its UI, expressed as plain data and functions so that the
//! CLI, a GUI and a background agent apply the same rules. Nothing here
//! talks to a device.

use crate::device_db::{Capabilities, Connection, MODELS};
use crate::error::{Error, Result};
use crate::types::{DEFAULT_PROFILE_COUNT, DpiStage, PerformanceMode};

/// Maximum number of DPI stages a profile can have (`DPIMaxStageNum` is 5
/// for every model). The device's stage buffer has 6 slots; never write 6.
pub const MAX_DPI_STAGES: u8 = 5;

/// Lowest DPI value the app allows.
pub const MIN_DPI: u16 = 50;

/// DPI step for most sensors (the PAW3955 uses a step of 1).
pub const DPI_STEP: u16 = 50;

/// Valid debounce times in milliseconds.
pub const DEBOUNCE_RANGE_MS: std::ops::RangeInclusive<u8> = 0..=15;

/// Valid angle-tune values in degrees.
pub const ANGLE_TUNE_RANGE: std::ops::RangeInclusive<i8> = -30..=30;

/// Default DPI values for stages 1..=6 when a stage is added (the last one
/// is replaced by the model's max DPI).
pub const DEFAULT_STAGE_DPI: [u16; 6] = [400, 800, 1600, 3200, 6400, 0];

/// Check a 1-based profile number (1..=[`DEFAULT_PROFILE_COUNT`]).
pub fn check_profile(profile_id: u8) -> Result<()> {
    if (1..=DEFAULT_PROFILE_COUNT).contains(&profile_id) {
        Ok(())
    } else {
        Err(Error::InvalidArgument(format!(
            "profile {profile_id} out of range (1-{DEFAULT_PROFILE_COUNT})"
        )))
    }
}

/// Check a 1-based DPI stage number (1..=[`MAX_DPI_STAGES`]).
///
/// Whether the stage is enabled on a given profile depends on that
/// profile's stage count, which the caller has to check separately.
pub fn check_dpi_stage(stage: u8) -> Result<()> {
    if (1..=MAX_DPI_STAGES).contains(&stage) {
        Ok(())
    } else {
        Err(Error::InvalidArgument(format!(
            "DPI stage {stage} out of range (1-{MAX_DPI_STAGES})"
        )))
    }
}

/// Why 20K FPS cannot be turned on in High-Speed mode.
pub const RULE_20K_FPS_NEEDS_COMPETITION: &str =
    "20K FPS requires Competition mode; set the performance mode to Competition first";

/// Highest DPI accepted for a device without a known model.
pub const FALLBACK_MAX_DPI: u16 = 30000;

fn invalid(message: String) -> Error {
    Error::InvalidArgument(message)
}

/// Check a polling rate against the model's options for this connection
/// (when both are known) and return its raw code.
pub fn check_polling_rate(
    hz: u16,
    caps: Option<&Capabilities>,
    connection: Option<Connection>,
) -> Result<u8> {
    let code =
        polling_rate_code(hz).ok_or_else(|| invalid(format!("unknown polling rate {hz} Hz")))?;
    if let (Some(caps), Some(connection)) = (caps, connection) {
        let options = caps.polling_rates(connection);
        if !options.contains(&hz) {
            return Err(invalid(format!(
                "{hz} Hz is not available on this connection (options: {})",
                join(options.iter().map(|hz| format!("{hz}")))
            )));
        }
    }
    Ok(code)
}

/// Check a lift-off distance against the model's options and return its raw
/// code.
pub fn check_lod(mm: f32, caps: Option<&Capabilities>) -> Result<u8> {
    let code = lod_code(mm).ok_or_else(|| invalid(format!("invalid lift-off distance {mm} mm")))?;
    if let Some(caps) = caps
        && !caps.lod_mm.iter().any(|&o| lod_code(o) == Some(code))
    {
        return Err(invalid(format!(
            "{mm} mm is not a lift-off option of this model (options: {})",
            join(caps.lod_mm.iter().map(|mm| format!("{mm}")))
        )));
    }
    Ok(code)
}

/// Check a debounce time.
pub fn check_debounce(ms: u8) -> Result<()> {
    if DEBOUNCE_RANGE_MS.contains(&ms) {
        Ok(())
    } else {
        Err(invalid(format!("debounce {ms} ms out of range (0-15)")))
    }
}

/// Check an angle-tune value.
pub fn check_angle_tune(degrees: i8) -> Result<()> {
    if ANGLE_TUNE_RANGE.contains(&degrees) {
        Ok(())
    } else {
        Err(invalid(format!(
            "angle tune {degrees} out of range (-30-30)"
        )))
    }
}

/// Check a sleep time against the model's options (or, for an unknown
/// model, against every known option set).
pub fn check_sleep_time(seconds: u16, caps: Option<&Capabilities>) -> Result<()> {
    let ok = match caps {
        Some(caps) => caps.sleep_times_s.contains(&seconds),
        None => MODELS
            .iter()
            .any(|m| m.capabilities.sleep_times_s.contains(&seconds)),
    };
    if ok {
        Ok(())
    } else {
        let options = caps.map_or_else(
            || "see the model's sleep options".to_string(),
            |c| join(c.sleep_times_s.iter().map(|s| format!("{s}"))),
        );
        Err(invalid(format!(
            "sleep time {seconds} s is not an option (seconds: {options})"
        )))
    }
}

/// Check a DPI stage count (1..=[`MAX_DPI_STAGES`]).
pub fn check_stage_count(count: usize) -> Result<()> {
    if (1..=usize::from(MAX_DPI_STAGES)).contains(&count) {
        Ok(())
    } else {
        Err(invalid(format!(
            "{count} DPI stages out of range (1-{MAX_DPI_STAGES})"
        )))
    }
}

/// Highest DPI for the model (or [`FALLBACK_MAX_DPI`]).
pub fn max_dpi(caps: Option<&Capabilities>) -> u16 {
    caps.map_or(FALLBACK_MAX_DPI, |c| c.max_dpi)
}

/// Check both axes of a DPI stage: `MIN_DPI..=max_dpi`, a multiple of
/// [`DPI_STEP`].
pub fn check_dpi(stage: DpiStage, max_dpi: u16) -> Result<()> {
    for v in [stage.x, stage.y] {
        if !(MIN_DPI..=max_dpi).contains(&v) || v % DPI_STEP != 0 {
            return Err(invalid(format!(
                "DPI {v} invalid (must be {MIN_DPI}-{max_dpi} in steps of {DPI_STEP})"
            )));
        }
    }
    Ok(())
}

fn join(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(", ")
}

/// Raw polling-rate code for a rate in Hz (new protocol, VID 0x373E /
/// 0x37B0). The original Atlantis (VID 0x3554) uses a different table.
pub fn polling_rate_code(hz: u16) -> Option<u8> {
    Some(match hz {
        125 => 0x08,
        250 => 0x04,
        500 => 0x02,
        1000 => 0x01,
        2000 => 0x20,
        4000 => 0x40,
        8000 => 0x80,
        _ => return None,
    })
}

/// Raw LOD code for a distance in millimeters, as the web app encodes it:
/// below 1 mm `tenths | 0x80` (0.7 mm = 0x87), between 1 and 2 mm one
/// decimal digit per nibble (1.5 mm = 0x15, PAW3955 only), otherwise whole
/// millimeters.
pub fn lod_code(mm: f32) -> Option<u8> {
    let tenths = (mm * 10.0).round();
    if !(1.0..=20.0).contains(&tenths) {
        return None;
    }
    let tenths = tenths as u8;
    Some(match tenths {
        1..=9 => tenths | 0x80,
        11..=19 => 0x10 | (tenths - 10),
        t if t % 10 == 0 => t / 10,
        _ => return None,
    })
}

/// Decode a raw LOD code to millimeters (inverse of [`lod_code`]).
pub fn decode_lod(raw: u8) -> f32 {
    match raw {
        r if r & 0x80 != 0 => f32::from(r & 0x7F) / 10.0,
        // Packed digits for 1.1..=1.9 mm (PAW3955 sensors).
        r @ 0x11..=0x19 => f32::from((r >> 4) * 10 + (r & 0x0F)) / 10.0,
        r => f32::from(r),
    }
}

/// Decode a raw sleep-time value (big-endian seconds). 0, 0xFF00 and
/// 0xFFFF mean "disabled / not supported".
pub fn decode_sleep_time(raw: u16) -> Option<u16> {
    match raw {
        0 | 0xFF00 | 0xFFFF => None,
        s => Some(s),
    }
}

/// 20K FPS can only be enabled in Competition mode.
pub fn extreme_20k_fps_allowed(mode: PerformanceMode) -> bool {
    mode == PerformanceMode::Competition
}

/// Writes required to switch the performance mode: leaving Competition
/// also turns 20K FPS off (the app sends both writes). Returns the 20K FPS
/// value to write after the mode, if any.
pub fn extreme_20k_fps_after_mode_change(new_mode: PerformanceMode) -> Option<bool> {
    match new_mode {
        PerformanceMode::HighSpeed => Some(false),
        _ => None,
    }
}

/// With X/Y split off, every stage is written with Y = X.
pub fn stages_without_xy_split(stages: &[DpiStage]) -> Vec<DpiStage> {
    stages.iter().map(|s| DpiStage { x: s.x, y: s.x }).collect()
}

/// When the stage count changes, the active stage is first clamped to the
/// new count (1-based).
pub fn clamp_active_stage(active: u8, new_count: u8) -> u8 {
    active.clamp(1, new_count.max(1))
}

/// Round a DPI value down to the sensor's step and into `MIN_DPI..=max_dpi`.
pub fn normalize_dpi(dpi: u16, max_dpi: u16, step: u16) -> u16 {
    let step = step.max(1);
    (dpi / step * step).clamp(MIN_DPI, max_dpi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_and_stage_ranges() {
        assert!(check_profile(0).is_err());
        assert!(check_profile(1).is_ok());
        assert!(check_profile(DEFAULT_PROFILE_COUNT).is_ok());
        assert!(matches!(
            check_profile(DEFAULT_PROFILE_COUNT + 1),
            Err(Error::InvalidArgument(_))
        ));
        assert!(check_dpi_stage(0).is_err());
        assert!(check_dpi_stage(5).is_ok());
        assert!(check_dpi_stage(6).is_err());
    }

    #[test]
    fn polling_codes() {
        assert_eq!(polling_rate_code(2000), Some(0x20));
        assert_eq!(polling_rate_code(8000), Some(0x80));
        assert_eq!(polling_rate_code(3000), None);
        for hz in [125, 250, 500, 1000, 2000, 4000, 8000] {
            let code = polling_rate_code(hz).unwrap();
            assert_eq!(crate::protocol::polling_rate_to_hz(code), hz);
        }
    }

    #[test]
    fn lod_round_trip() {
        for (mm, code) in [
            (0.7, 0x87),
            (1.0, 0x01),
            (1.3, 0x13),
            (1.5, 0x15),
            (2.0, 0x02),
        ] {
            assert_eq!(lod_code(mm), Some(code), "{mm}");
            assert!((decode_lod(code) - mm).abs() < 1e-6, "{code:#x}");
        }
        assert_eq!(lod_code(0.0), None);
    }

    #[test]
    fn capability_checks() {
        let maya_x = crate::lookup_device(0x373E, 0x001E)
            .and_then(|d| d.model())
            .map(|m| &m.capabilities);
        let dongle = Some(Connection::Dongle8K);
        assert_eq!(check_polling_rate(8000, maya_x, dongle).unwrap(), 0x80);
        assert!(check_polling_rate(250, maya_x, dongle).is_err());
        // Unknown model: any encodable rate.
        assert_eq!(check_polling_rate(250, None, None).unwrap(), 0x04);
        assert!(check_polling_rate(300, None, None).is_err());
        assert_eq!(check_lod(0.7, maya_x).unwrap(), 0x87);
        assert!(check_lod(1.7, maya_x).is_err());
        assert_eq!(check_lod(1.7, None).unwrap(), 0x17);
        assert!(check_sleep_time(10, maya_x).is_ok());
        assert!(check_sleep_time(1200, maya_x).is_err());
        assert!(check_sleep_time(1200, None).is_ok());
        assert!(check_sleep_time(11, None).is_err());
        assert!(check_debounce(15).is_ok() && check_debounce(16).is_err());
        assert!(check_angle_tune(-30).is_ok() && check_angle_tune(-31).is_err());
        assert!(check_stage_count(5).is_ok() && check_stage_count(6).is_err());
        assert!(check_dpi(DpiStage { x: 50, y: 30000 }, 30000).is_ok());
        assert!(check_dpi(DpiStage { x: 30050, y: 800 }, 30000).is_err());
        assert!(check_dpi(DpiStage { x: 800, y: 810 }, 30000).is_err());
    }

    #[test]
    fn sleep_sentinels() {
        assert_eq!(decode_sleep_time(0), None);
        assert_eq!(decode_sleep_time(0xFFFF), None);
        assert_eq!(decode_sleep_time(0xFF00), None);
        assert_eq!(decode_sleep_time(300), Some(300));
    }

    #[test]
    fn dependency_rules() {
        assert!(extreme_20k_fps_allowed(PerformanceMode::Competition));
        assert!(!extreme_20k_fps_allowed(PerformanceMode::HighSpeed));
        assert_eq!(
            extreme_20k_fps_after_mode_change(PerformanceMode::HighSpeed),
            Some(false)
        );
        assert_eq!(
            extreme_20k_fps_after_mode_change(PerformanceMode::Competition),
            None
        );
        assert_eq!(clamp_active_stage(5, 3), 3);
        assert_eq!(clamp_active_stage(2, 3), 2);
        assert_eq!(clamp_active_stage(0, 3), 1);
        let split = [DpiStage { x: 800, y: 1600 }];
        let merged = stages_without_xy_split(&split);
        assert_eq!((merged[0].x, merged[0].y), (800, 800));
        assert_eq!(normalize_dpi(1234, 30000, 50), 1200);
        assert_eq!(normalize_dpi(10, 30000, 50), 50);
        assert_eq!(normalize_dpi(40000, 30000, 50), 30000);
    }
}
