//! CLI for lamzuctl

mod commands;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "lamzuctl")]
#[command(about = "Control utility for Lamzu gaming mice", long_about = None)]
#[command(
    after_help = "Exit codes:\n  0  success\n  1  error\n  2  mouse not responding (asleep, powered off, or out of range)"
)]
struct Cli {
    /// Device to use (index from `list`, name substring, or PID like "001c")
    #[arg(short, long, global = true)]
    device: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// List connected devices
    List,

    /// Show device info (profile, polling rate, DPI) - default command
    Info,

    /// List all profiles with their settings
    Profiles,

    /// Get device settings
    Get {
        #[command(subcommand)]
        setting: GetCommands,
    },

    /// Set device settings (each write is read back and confirmed)
    Set {
        /// Profile to write (1-3); defaults to the active profile. The
        /// active profile is not changed.
        #[arg(long, global = true, value_name = "N")]
        profile: Option<u8>,

        #[command(subcommand)]
        setting: SetCommands,
    },
}

#[derive(Subcommand)]
enum GetCommands {
    /// Get current profile number
    Profile,

    /// Check whether the mouse is responding (exit code 2 if asleep)
    Status,

    /// Get polling rate in Hz
    PollingRate,

    /// Get DPI configuration
    Dpi,

    /// Get battery level and charging status
    Battery,

    /// Get firmware version
    Firmware,

    /// Get sensor settings (motion sync, LOD, angle snap, etc.)
    Sensor,

    /// Get debounce time in milliseconds
    Debounce,

    /// Get lift-off distance (LOD) in millimeters
    Lod,

    /// Get motion sync setting
    MotionSync,

    /// Get angle snap setting
    AngleSnap,

    /// Get angle tuning value
    AngleTune,

    /// Get performance mode (High-Speed or Competition)
    PerformanceMode,

    /// Get ripple control setting
    Ripple,

    /// Get 20K FPS setting
    #[command(name = "20k-fps")]
    Fps20k,

    /// Get X/Y split setting
    XySplit,

    /// Get sleep timeout
    Sleep,
}

#[derive(Subcommand)]
enum SetCommands {
    /// Set active profile
    Profile {
        /// Profile number (1 to number of configured profiles)
        #[arg(value_name = "ID")]
        id: u8,
    },

    /// Set active DPI stage, by stage number or by DPI value
    Dpi {
        /// DPI stage number (1-5), or a DPI value configured on a stage (e.g. 3200)
        #[arg(value_name = "STAGE_OR_DPI")]
        stage: u16,
    },

    /// Set the whole DPI stage table; the number of values is the stage count
    DpiStages {
        /// Comma-separated stages, e.g. 400,800,1600 (XxY with X/Y split on, e.g. 800x400)
        #[arg(value_name = "DPI,DPI,...")]
        stages: String,
    },

    /// Set the number of DPI stages (1-5); new stages get default values
    DpiCount {
        #[arg(value_name = "COUNT")]
        count: u8,
    },

    /// Set the DPI value of one stage
    DpiValue {
        /// Stage number (1-based)
        stage: u8,
        /// DPI, or XxY with X/Y split on (e.g. 800x400)
        dpi: String,
    },

    /// Set the LED colour of one DPI stage
    DpiColor {
        /// Stage number (1-based)
        stage: u8,
        /// Colour as hex, e.g. FF0000 or #00ff00
        color: String,
    },

    /// Set polling rate in Hz
    PollingRate {
        #[arg(value_name = "HZ")]
        hz: u16,
    },

    /// Set lift-off distance in millimeters (e.g. 0.7, 1, 2)
    Lod {
        #[arg(value_name = "MM")]
        mm: f32,
    },

    /// Set debounce time in milliseconds (0-15)
    Debounce {
        #[arg(value_name = "MS")]
        ms: u8,
    },

    /// Turn motion sync on or off
    MotionSync {
        #[arg(value_parser = parse_toggle, action = clap::ArgAction::Set, value_name = "on|off")]
        state: bool,
    },

    /// Turn angle snapping on or off
    AngleSnap {
        #[arg(value_parser = parse_toggle, action = clap::ArgAction::Set, value_name = "on|off")]
        state: bool,
    },

    /// Set angle tune in degrees (-30 to 30)
    AngleTune {
        #[arg(allow_negative_numbers = true, value_name = "DEGREES")]
        degrees: i8,
    },

    /// Turn ripple control on or off
    Ripple {
        #[arg(value_parser = parse_toggle, action = clap::ArgAction::Set, value_name = "on|off")]
        state: bool,
    },

    /// Set performance mode (high-speed also turns 20K FPS off)
    PerformanceMode {
        #[arg(value_parser = parse_mode, value_name = "high-speed|competition")]
        mode: lamzu_core::PerformanceMode,
    },

    /// Turn 20K FPS on or off (on requires Competition mode)
    #[command(name = "20k-fps")]
    Fps20k {
        #[arg(value_parser = parse_toggle, action = clap::ArgAction::Set, value_name = "on|off")]
        state: bool,
    },

    /// Set sleep timeout in seconds (Maya X: 10, 30, 60, 300, 600, 1800)
    Sleep {
        #[arg(value_name = "SECONDS")]
        seconds: u16,
    },

    /// Turn X/Y split on or off (off rewrites every stage with Y = X)
    XySplit {
        #[arg(value_parser = parse_toggle, action = clap::ArgAction::Set, value_name = "on|off")]
        state: bool,
    },
}

fn parse_toggle(s: &str) -> Result<bool, String> {
    match s.to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "yes" => Ok(true),
        "off" | "false" | "0" | "no" => Ok(false),
        _ => Err(format!("expected on or off, got '{s}'")),
    }
}

fn parse_mode(s: &str) -> Result<lamzu_core::PerformanceMode, String> {
    match s.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
        "highspeed" | "high" => Ok(lamzu_core::PerformanceMode::HighSpeed),
        "competition" | "comp" => Ok(lamzu_core::PerformanceMode::Competition),
        _ => Err(format!("expected high-speed or competition, got '{s}'")),
    }
}

fn main() {
    if let Err(err) = run() {
        // A sleeping mouse is a distinct state, not an error: give it its
        // own exit code so pollers (status bars, scripts) can tell it apart
        // from real failures.
        if matches!(
            err.downcast_ref::<lamzu_core::Error>(),
            Some(lamzu_core::Error::MouseAsleep)
        ) {
            eprintln!("{err}");
            std::process::exit(2);
        }
        eprintln!("Error: {err:?}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let device = cli.device.as_deref();

    // Default to Info command when no subcommand is given
    let command = cli.command.unwrap_or(Commands::Info);

    match command {
        Commands::List => commands::list(),
        Commands::Info => commands::info(device),
        Commands::Profiles => commands::profiles(device),
        Commands::Get { setting } => match setting {
            GetCommands::Profile => commands::get::profile(device),
            GetCommands::Status => commands::get::status(device),
            GetCommands::PollingRate => commands::get::polling_rate(device),
            GetCommands::Dpi => commands::get::dpi(device),
            GetCommands::Battery => commands::get::battery(device),
            GetCommands::Firmware => commands::get::firmware(device),
            GetCommands::Sensor => commands::get::sensor(device),
            GetCommands::Debounce => commands::get::debounce(device),
            GetCommands::Lod => commands::get::lod(device),
            GetCommands::MotionSync => commands::get::motion_sync(device),
            GetCommands::AngleSnap => commands::get::angle_snap(device),
            GetCommands::AngleTune => commands::get::angle_tune(device),
            GetCommands::PerformanceMode => commands::get::performance_mode(device),
            GetCommands::Ripple => commands::get::ripple(device),
            GetCommands::Fps20k => commands::get::fps_20k(device),
            GetCommands::XySplit => commands::get::xy_split(device),
            GetCommands::Sleep => commands::get::sleep(device),
        },
        Commands::Set { profile, setting } => {
            use lamzu_core::Setting;
            let setting = match setting {
                SetCommands::Profile { id } => {
                    if profile.is_some() {
                        anyhow::bail!("--profile does not apply to `set profile`");
                    }
                    return commands::set::profile(device, id);
                }
                SetCommands::Dpi { stage } => return commands::set::dpi(device, profile, stage),
                SetCommands::DpiStages { stages } => {
                    Setting::DpiStages(commands::parse_stages(&stages)?)
                }
                SetCommands::DpiCount { count } => Setting::DpiStageCount(count),
                SetCommands::DpiValue { stage, dpi } => Setting::DpiStageValue {
                    stage,
                    dpi: commands::parse_stage(&dpi)?,
                },
                SetCommands::DpiColor { stage, color } => Setting::DpiColor {
                    stage,
                    rgb: commands::parse_color(&color)?,
                },
                SetCommands::PollingRate { hz } => Setting::PollingRate(hz),
                SetCommands::Lod { mm } => Setting::LiftOff(mm),
                SetCommands::Debounce { ms } => Setting::Debounce(ms),
                SetCommands::MotionSync { state } => Setting::MotionSync(state),
                SetCommands::AngleSnap { state } => Setting::AngleSnap(state),
                SetCommands::AngleTune { degrees } => Setting::AngleTune(degrees),
                SetCommands::Ripple { state } => Setting::Ripple(state),
                SetCommands::PerformanceMode { mode } => Setting::PerformanceMode(mode),
                SetCommands::Fps20k { state } => Setting::Fps20k(state),
                SetCommands::Sleep { seconds } => Setting::SleepTime(seconds),
                SetCommands::XySplit { state } => Setting::XySplit(state),
            };
            commands::set::apply(device, profile, &setting)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn set_arguments_parse() {
        for args in [
            &["lamzuctl", "set", "motion-sync", "off", "--profile", "3"][..],
            &["lamzuctl", "set", "angle-tune", "-10"],
            &["lamzuctl", "set", "--profile", "3", "20k-fps", "on"],
            &["lamzuctl", "set", "performance-mode", "high-speed"],
            &["lamzuctl", "set", "dpi-stages", "400,800x400"],
            &["lamzuctl", "get", "sleep"],
        ] {
            Cli::try_parse_from(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        }
        let Some(Commands::Set {
            profile: Some(3),
            setting: SetCommands::MotionSync { state: false },
        }) = Cli::parse_from(["lamzuctl", "set", "motion-sync", "off", "--profile", "3"]).command
        else {
            panic!("motion-sync off --profile 3 parsed wrong");
        };
        assert!(Cli::try_parse_from(["lamzuctl", "set", "ripple", "maybe"]).is_err());
    }
}
