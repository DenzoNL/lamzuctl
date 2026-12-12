//! The main screen as data: one struct per control, each with its row
//! status, highlight and the rule-based enabled/disabled state.

use lamzu_core::rules::{ANGLE_TUNE_RANGE, DEBOUNCE_RANGE_MS, DPI_STEP, MIN_DPI};
use lamzu_core::{DeviceState, DpiStage, PerformanceMode, RgbColor};
use lamzu_ipc::Link;

use super::caps::EffectiveCaps;
use super::write::{RowStates, RowStatus};
use super::{RowKey, format, led};
use std::time::Instant;

/// Why 20K FPS is disabled in High-Speed mode (SPEC §3, PROTOCOL §11 #1).
pub const REASON_NEEDS_COMPETITION: &str = "Needs Competition mode";

/// Status and highlight of one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowMeta {
    /// Which row.
    pub key: RowKey,
    /// Write feedback.
    pub status: RowStatus,
    /// Changed from outside (mouse button, Stream Deck, CLI) just now.
    pub highlight: bool,
}

/// An on/off setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toggle {
    /// Row status.
    pub meta: RowMeta,
    /// Current value.
    pub on: bool,
    /// Whether it can be changed now.
    pub enabled: bool,
    /// Why it is disabled, when a rule blocks it.
    pub reason: Option<&'static str>,
}

/// One option of a [`Choice`].
#[derive(Debug, Clone, PartialEq)]
pub struct Opt<T> {
    /// The value.
    pub value: T,
    /// Label with unit ("1000 Hz").
    pub label: String,
}

/// A pick-one setting (segmented control or select).
#[derive(Debug, Clone, PartialEq)]
pub struct Choice<T> {
    /// Row status.
    pub meta: RowMeta,
    /// Options in display order.
    pub options: Vec<Opt<T>>,
    /// Index of the current value, if it is one of the options.
    pub selected: Option<usize>,
    /// Whether it can be changed now.
    pub enabled: bool,
}

/// A numeric setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Number {
    /// Row status.
    pub meta: RowMeta,
    /// Current value.
    pub value: i32,
    /// Lowest value.
    pub min: i32,
    /// Highest value.
    pub max: i32,
    /// Unit shown in the field ("ms", "°").
    pub unit: &'static str,
    /// Formatted value with unit.
    pub label: String,
    /// Whether it can be changed now.
    pub enabled: bool,
}

/// One DPI stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRow {
    /// Row status.
    pub meta: RowMeta,
    /// 1-based.
    pub stage: u8,
    /// Value.
    pub dpi: DpiStage,
    /// Stored LED colour.
    pub color: RgbColor,
    /// Muted swatch to paint (0xRRGGBB).
    pub swatch: u32,
    /// The active stage.
    pub active: bool,
}

/// The DPI stage list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stages {
    /// Status of add/remove.
    pub meta: RowMeta,
    /// The stages.
    pub rows: Vec<StageRow>,
    /// Another stage can be added.
    pub can_add: bool,
    /// A stage can be removed.
    pub can_remove: bool,
    /// Lowest DPI.
    pub min_dpi: u16,
    /// Highest DPI.
    pub max_dpi: u16,
    /// DPI step.
    pub step: u16,
    /// X/Y split is on: rows show X and Y.
    pub split: bool,
    /// Whether anything can be changed now.
    pub enabled: bool,
}

/// The profile bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    /// Row status.
    pub meta: RowMeta,
    /// Number of onboard profiles.
    pub count: u8,
    /// Active profile (1-based).
    pub active: u8,
    /// Whether it can be changed now.
    pub enabled: bool,
}

/// Battery in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    /// 0–100.
    pub percent: u8,
    /// Charging.
    pub charging: bool,
}

/// The device header line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// "Maya X", or "Lamzu device (PID 0x001E)" for an unknown model.
    pub model: String,
    /// The model is not in the capability table.
    pub unknown_model: bool,
    /// "8K Dongle", "Wired".
    pub connection: Option<&'static str>,
    /// Link state: battery is shown only when connected.
    pub link: Link,
    /// Battery, when the mouse reports it.
    pub battery: Option<Battery>,
    /// Mouse firmware (dongle firmware is not shown).
    pub firmware: Option<String>,
    /// "373E:001E".
    pub usb_ids: String,
}

/// Banner above read-only values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Banner {
    /// Dongle present, mouse silent.
    Asleep,
    /// The device went away after having been seen.
    Disconnected,
}

impl Banner {
    /// The banner's one line.
    pub fn text(self) -> &'static str {
        match self {
            Banner::Asleep => "Mouse is asleep. Move it to wake it.",
            Banner::Disconnected => "Disconnected. Reconnect the mouse or its receiver.",
        }
    }
}

/// Everything the main screen shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// Device header.
    pub header: Header,
    /// Values are last-known and cannot be changed.
    pub read_only: bool,
    /// Why, when read-only.
    pub banner: Option<Banner>,
    /// Profile bar.
    pub profiles: Profiles,
    /// DPI stages.
    pub stages: Stages,
    /// X/Y split (hidden when unsupported).
    pub xy_split: Option<Toggle>,
    /// Polling rate.
    pub polling: Choice<u16>,
    /// Lift-off distance.
    pub lift_off: Choice<f32>,
    /// Debounce.
    pub debounce: Number,
    /// Motion sync.
    pub motion_sync: Toggle,
    /// Angle snapping.
    pub angle_snap: Toggle,
    /// Ripple control.
    pub ripple: Toggle,
    /// Angle tune (hidden when unsupported).
    pub angle_tune: Option<Number>,
    /// High-Speed / Competition.
    pub perf_mode: Choice<PerformanceMode>,
    /// 20K FPS (hidden when unsupported).
    pub fps20k: Option<Toggle>,
    /// Sleep timeout (hidden when the mouse reports none).
    pub sleep: Option<Choice<u16>>,
    /// Undo is possible.
    pub can_undo: bool,
    /// Redo is possible.
    pub can_redo: bool,
}

pub(crate) struct Inputs<'a> {
    pub state: &'a DeviceState,
    pub caps: &'a EffectiveCaps,
    pub link: Link,
    pub rows: &'a RowStates,
    pub now: Instant,
    pub can_undo: bool,
    pub can_redo: bool,
}

pub(crate) fn build(i: Inputs<'_>) -> Screen {
    let Inputs {
        state,
        caps,
        link,
        rows,
        now,
        ..
    } = i;
    let c = &caps.caps;
    let writable = link == Link::Connected;
    let meta = |key: RowKey| RowMeta {
        key,
        status: rows.status(key, now),
        highlight: rows.is_highlighted(key, now),
    };
    let toggle = |key: RowKey, on: bool| Toggle {
        meta: meta(key),
        on,
        enabled: writable,
        reason: None,
    };
    fn choice<T>(
        meta: RowMeta,
        options: Vec<Opt<T>>,
        selected: Option<usize>,
        enabled: bool,
    ) -> Choice<T> {
        Choice {
            meta,
            options,
            selected,
            enabled,
        }
    }

    let model = match &state.model {
        Some(m) if !caps.unknown_model => m.clone(),
        _ => format!("Lamzu device (PID 0x{:04X})", state.product_id),
    };
    let header = Header {
        model,
        unknown_model: caps.unknown_model,
        connection: state.connection.map(format::connection),
        link,
        // "Asleep" replaces the battery (SPEC §8): the level is stale.
        battery: (state.battery.percentage > 0 && link == Link::Connected).then_some(Battery {
            percent: state.battery.percentage,
            charging: state.battery.charging,
        }),
        firmware: Some(state.firmware.to_string()).filter(|f| f != "0.0.0.0"),
        usb_ids: format!("{:04X}:{:04X}", state.vendor_id, state.product_id),
    };
    let banner = match link {
        Link::Connected => None,
        Link::Asleep => Some(Banner::Asleep),
        Link::Disconnected => Some(Banner::Disconnected),
    };

    let empty = lamzu_core::ProfileState {
        id: state.active_profile,
        polling_rate: 0,
        active_dpi_stage: 0,
        dpi_stages: Vec::new(),
        dpi_colors: Vec::new(),
    };
    let profile = state.active().unwrap_or(&empty);

    let stage_rows: Vec<StageRow> = profile
        .dpi_stages
        .iter()
        .enumerate()
        .map(|(i, dpi)| {
            let stage = (i + 1) as u8;
            let color = profile.dpi_colors.get(i).copied().unwrap_or_default();
            StageRow {
                meta: meta(RowKey::Stage(stage)),
                stage,
                dpi: *dpi,
                color,
                swatch: led::swatch(color),
                active: stage == state.active_dpi_stage,
            }
        })
        .collect();
    let n = stage_rows.len();
    let stages = Stages {
        meta: meta(RowKey::Stages),
        can_add: writable && n < usize::from(c.max_dpi_stages),
        can_remove: writable && n > 1,
        rows: stage_rows,
        min_dpi: MIN_DPI,
        max_dpi: c.max_dpi,
        step: DPI_STEP,
        split: state.xy_split && c.xy_split,
        enabled: writable,
    };

    let polling_opts: Vec<Opt<u16>> = c
        .polling_rates
        .iter()
        .map(|&hz| Opt {
            value: hz,
            label: format::hz(hz),
        })
        .collect();
    let polling_sel = polling_opts
        .iter()
        .position(|o| o.value == profile.polling_rate);

    let lod_opts: Vec<Opt<f32>> = c
        .lod_mm
        .iter()
        .map(|&mm| Opt {
            value: mm,
            label: format::mm(mm),
        })
        .collect();
    let lod_sel = lod_opts
        .iter()
        .position(|o| (o.value - state.sensor.lod_mm).abs() < 0.05);

    let s = &state.sensor;
    let modes = [PerformanceMode::HighSpeed, PerformanceMode::Competition];
    let perf_opts: Vec<Opt<PerformanceMode>> = modes
        .iter()
        .map(|&m| Opt {
            value: m,
            label: format::perf_mode(m),
        })
        .collect();
    let perf_sel = modes.iter().position(|&m| m == s.performance_mode);
    let competition = lamzu_core::rules::extreme_20k_fps_allowed(s.performance_mode);

    let sleep = state.sleep_time_s.map(|current| {
        let opts: Vec<Opt<u16>> = c
            .sleep_times_s
            .iter()
            .map(|&s| Opt {
                value: s,
                label: format::sleep(s),
            })
            .collect();
        let sel = opts.iter().position(|o| o.value == current);
        choice(meta(RowKey::Sleep), opts, sel, writable)
    });

    Screen {
        header,
        read_only: !writable,
        banner,
        profiles: Profiles {
            meta: meta(RowKey::Profile),
            count: c.profiles,
            active: state.active_profile,
            enabled: writable,
        },
        stages,
        xy_split: c.xy_split.then(|| toggle(RowKey::XySplit, state.xy_split)),
        polling: choice(meta(RowKey::Polling), polling_opts, polling_sel, writable),
        lift_off: choice(meta(RowKey::LiftOff), lod_opts, lod_sel, writable),
        debounce: Number {
            meta: meta(RowKey::Debounce),
            value: i32::from(s.debounce_ms),
            min: i32::from(*DEBOUNCE_RANGE_MS.start()),
            max: i32::from(*DEBOUNCE_RANGE_MS.end()),
            unit: "ms",
            label: format::ms(s.debounce_ms),
            enabled: writable,
        },
        motion_sync: toggle(RowKey::MotionSync, s.motion_sync),
        angle_snap: toggle(RowKey::AngleSnap, s.angle_snap),
        ripple: toggle(RowKey::Ripple, s.ripple_control),
        angle_tune: c.angle_tune.then(|| Number {
            meta: meta(RowKey::AngleTune),
            value: i32::from(s.angle_tune),
            min: i32::from(*ANGLE_TUNE_RANGE.start()),
            max: i32::from(*ANGLE_TUNE_RANGE.end()),
            unit: "°",
            label: format::degrees(s.angle_tune),
            enabled: writable,
        }),
        perf_mode: choice(meta(RowKey::PerfMode), perf_opts, perf_sel, writable),
        fps20k: c.extreme_20k_fps.then(|| Toggle {
            meta: meta(RowKey::Fps20k),
            on: s.extreme_20k_fps,
            enabled: writable && competition,
            reason: (!competition).then_some(REASON_NEEDS_COMPETITION),
        }),
        sleep,
        can_undo: i.can_undo && writable,
        can_redo: i.can_redo && writable,
    }
}
