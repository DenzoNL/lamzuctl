//! Data structures for lamzuctl

/// Number of onboard profiles.
///
/// The official web app exposes 3 profiles for every VID 0x373E / 0x37B0
/// model (4 only for the original Atlantis, which we do not support).
/// Earlier versions of this crate assumed 5. Pending hardware verification
/// of what profiles 4 and 5 return.
pub const DEFAULT_PROFILE_COUNT: u8 = 3;

/// Number of DPI stage slots requested when reading the stage table.
///
/// The web app always asks for 6; the reply's count byte says how many are
/// in use (at most [`crate::rules::MAX_DPI_STAGES`] = 5).
pub const DEFAULT_DPI_STAGE_COUNT: u8 = 6;

/// Battery status information
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BatteryStatus {
    /// Battery percentage (0-100)
    pub percentage: u8,
    /// Whether the device is currently charging
    pub charging: bool,
}

/// DPI stage configuration
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DpiStage {
    /// X-axis DPI value
    pub x: u16,
    /// Y-axis DPI value
    pub y: u16,
}

/// RGB color value
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RgbColor {
    /// Red component (0-255)
    pub r: u8,
    /// Green component (0-255)
    pub g: u8,
    /// Blue component (0-255)
    pub b: u8,
}

impl RgbColor {
    /// Create a new RGB color
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Convert to hex string (e.g., "#FF0000")
    pub fn to_hex(&self) -> String {
        self.to_string()
    }
}

impl std::fmt::Display for RgbColor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Performance mode setting (High-Speed vs Competition)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum PerformanceMode {
    /// High-Speed Mode - standard performance, lower power consumption.
    /// (The app has an unused hint that it cannot be combined with 2K/4K/8K
    /// polling; no such rule is enforced anywhere. Unverified.)
    HighSpeed,
    /// Competition Mode - maximum performance, higher power consumption
    Competition,
}

impl std::fmt::Display for PerformanceMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PerformanceMode::HighSpeed => write!(f, "High-Speed"),
            PerformanceMode::Competition => write!(f, "Competition"),
        }
    }
}

/// One writable per-profile setting with its value, for
/// [`crate::DeviceController::apply`]. Profile reset and the active profile
/// are deliberately not part of it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Setting {
    /// Active DPI stage (1-based).
    ActiveDpiStage(u8),
    /// The whole DPI stage table; its length is the stage count (1..=5).
    DpiStages(Vec<DpiStage>),
    /// Number of DPI stages (1..=5); new stages get default values.
    DpiStageCount(u8),
    /// The value of one DPI stage (1-based).
    DpiStageValue {
        /// Stage, 1-based.
        stage: u8,
        /// New X and Y DPI.
        dpi: DpiStage,
    },
    /// LED colour of one DPI stage (1-based).
    DpiColor {
        /// Stage, 1-based.
        stage: u8,
        /// New colour.
        rgb: RgbColor,
    },
    /// Polling rate in Hz.
    PollingRate(u16),
    /// Lift-off distance in millimeters.
    LiftOff(f32),
    /// Debounce time in milliseconds.
    Debounce(u8),
    /// Motion sync.
    MotionSync(bool),
    /// Angle snapping.
    AngleSnap(bool),
    /// Angle tune in degrees.
    AngleTune(i8),
    /// Ripple control.
    Ripple(bool),
    /// High-Speed or Competition.
    PerformanceMode(PerformanceMode),
    /// 20K FPS (Competition mode only).
    Fps20k(bool),
    /// Sleep timeout in seconds.
    SleepTime(u16),
    /// Separate X/Y DPI.
    XySplit(bool),
}

/// Firmware version information
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FirmwareVersion {
    pub major: u8,
    pub minor: u8,
    pub patch: u8,
    pub build: u8,
}

impl std::fmt::Display for FirmwareVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}.{}.{}.{}",
            self.major, self.minor, self.patch, self.build
        )
    }
}

/// Sensor settings that can be queried from the device
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SensorSettings {
    /// Motion sync enabled (synchronizes sensor polling with USB polling)
    pub motion_sync: bool,
    /// Angle snapping enabled (straightens diagonal movements)
    pub angle_snap: bool,
    /// Angle tuning value in degrees (-30..=30 in the official app)
    pub angle_tune: i8,
    /// Ripple control enabled (reduces jitter at low speeds)
    pub ripple_control: bool,
    /// Lift-off distance in mm (how high mouse can be lifted before tracking stops)
    pub lod_mm: f32,
    /// 20K FPS extreme performance mode (requires Competition mode)
    pub extreme_20k_fps: bool,
    /// Performance mode (High-Speed or Competition)
    pub performance_mode: PerformanceMode,
    /// Debounce time in milliseconds
    pub debounce_ms: u8,
}

/// Profile information
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ProfileInfo {
    /// Profile ID (1-based)
    pub id: u8,
    /// Polling rate in Hz
    pub polling_rate: u16,
    /// Active DPI stage (1-based)
    pub active_dpi_stage: u8,
    /// DPI stages configured for this profile
    pub dpi_stages: Vec<DpiStage>,
}

impl ProfileInfo {
    /// Check if this profile has been configured
    ///
    /// A profile is considered unconfigured if it has 0 Hz polling rate
    /// or no DPI stages defined.
    pub fn is_configured(&self) -> bool {
        self.polling_rate > 0 && !self.dpi_stages.is_empty()
    }

    /// The DPI values of the active stage, if the active stage index is valid
    pub fn active_dpi(&self) -> Option<DpiStage> {
        stage_at(&self.dpi_stages, self.active_dpi_stage)
    }
}

/// Look up a 1-based DPI stage number in a list of stages.
///
/// Returns `None` for stage 0 (what a sleeping mouse reports) or an out-of-range stage.
pub fn stage_at(stages: &[DpiStage], stage: u8) -> Option<DpiStage> {
    stages.get(usize::from(stage).checked_sub(1)?).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_at_is_one_based_and_safe() {
        let stages = [DpiStage { x: 400, y: 400 }, DpiStage { x: 800, y: 800 }];
        assert_eq!(stage_at(&stages, 0).map(|s| s.x), None);
        assert_eq!(stage_at(&stages, 1).map(|s| s.x), Some(400));
        assert_eq!(stage_at(&stages, 2).map(|s| s.x), Some(800));
        assert_eq!(stage_at(&stages, 3).map(|s| s.x), None);
    }

    #[test]
    fn rgb_hex() {
        assert_eq!(RgbColor::new(255, 0, 16).to_hex(), "#FF0010");
    }
}
