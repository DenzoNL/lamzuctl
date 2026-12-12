//! Pure operations on a `DeviceState`: apply a change optimistically, find
//! the change that undoes another, and diff two states into rows.

use lamzu_core::rules::{DEFAULT_STAGE_DPI, clamp_active_stage};
use lamzu_core::{DeviceState, DpiStage, ProfileState, RgbColor, Setting};
use lamzu_ipc::Change;

use super::RowKey;
use super::led::PRESETS;

/// The row a change belongs to.
pub fn key_of(change: &Change) -> RowKey {
    match change {
        Change::ActiveProfile(_) => RowKey::Profile,
        Change::Setting(s) => match *s {
            Setting::ActiveDpiStage(n) => RowKey::Stage(n),
            Setting::DpiStageValue { stage, .. } | Setting::DpiColor { stage, .. } => {
                RowKey::Stage(stage)
            }
            Setting::DpiStages(_) | Setting::DpiStageCount(_) => RowKey::Stages,
            Setting::XySplit(_) => RowKey::XySplit,
            Setting::PollingRate(_) => RowKey::Polling,
            Setting::LiftOff(_) => RowKey::LiftOff,
            Setting::Debounce(_) => RowKey::Debounce,
            Setting::MotionSync(_) => RowKey::MotionSync,
            Setting::AngleSnap(_) => RowKey::AngleSnap,
            Setting::AngleTune(_) => RowKey::AngleTune,
            Setting::Ripple(_) => RowKey::Ripple,
            Setting::PerformanceMode(_) => RowKey::PerfMode,
            Setting::Fps20k(_) => RowKey::Fps20k,
            Setting::SleepTime(_) => RowKey::Sleep,
            // `Setting` is non-exhaustive; a new variant shows feedback on
            // the stage list until it gets its own row.
            _ => RowKey::Stages,
        },
    }
}

fn profile_mut(state: &mut DeviceState, id: u8) -> Option<&mut ProfileState> {
    state.profiles.iter_mut().find(|p| p.id == id)
}

/// Default colour for a new stage slot (only until the read-back).
fn default_color(i: usize) -> RgbColor {
    PRESETS[i % PRESETS.len()].device
}

fn resize_stages(p: &mut ProfileState, n: usize, max_dpi: u16) {
    while p.dpi_stages.len() > n {
        p.dpi_stages.pop();
    }
    while p.dpi_stages.len() < n {
        let i = p.dpi_stages.len();
        let v = match DEFAULT_STAGE_DPI.get(i) {
            Some(0) | None => max_dpi,
            Some(&v) => v.min(max_dpi),
        };
        p.dpi_stages.push(DpiStage { x: v, y: v });
    }
    p.dpi_colors.truncate(n);
    while p.dpi_colors.len() < n {
        p.dpi_colors.push(default_color(p.dpi_colors.len()));
    }
}

/// Apply `change` to `state` the way the device will (optimistic update).
/// `profile` is the profile written (`None` = the active one).
pub fn apply_change(state: &mut DeviceState, profile: Option<u8>, change: &Change, max_dpi: u16) {
    let setting = match change {
        Change::ActiveProfile(id) => {
            state.active_profile = *id;
            if let Some(p) = state.profiles.iter().find(|p| p.id == *id) {
                state.active_dpi_stage = p.active_dpi_stage;
            }
            return;
        }
        Change::Setting(s) => s,
    };
    let target = profile.unwrap_or(state.active_profile);
    let active = target == state.active_profile;
    match setting {
        Setting::DpiStages(stages) => {
            if let Some(p) = profile_mut(state, target) {
                resize_stages(p, stages.len(), max_dpi);
                p.dpi_stages.clone_from(stages);
                p.active_dpi_stage = clamp_active_stage(p.active_dpi_stage, stages.len() as u8);
            }
        }
        Setting::DpiStageCount(n) => {
            if let Some(p) = profile_mut(state, target) {
                resize_stages(p, usize::from(*n), max_dpi);
                p.active_dpi_stage = clamp_active_stage(p.active_dpi_stage, *n);
            }
        }
        Setting::DpiStageValue { stage, dpi } => {
            if let Some(slot) = profile_mut(state, target).and_then(|p| {
                usize::from(*stage)
                    .checked_sub(1)
                    .and_then(|i| p.dpi_stages.get_mut(i))
            }) {
                *slot = *dpi;
            }
        }
        Setting::XySplit(on) => {
            if active {
                state.xy_split = *on;
            }
            if !on && let Some(p) = profile_mut(state, target) {
                for s in &mut p.dpi_stages {
                    s.y = s.x;
                }
            }
        }
        other => {
            let _ = state.apply_setting(target, other);
            return;
        }
    }
    // Keep the top-level active stage in sync after table edits.
    if active && let Some(p) = state.profiles.iter().find(|p| p.id == target) {
        state.active_dpi_stage = p.active_dpi_stage;
    }
}

/// The change that restores what `change` is about to overwrite, read from
/// `state` (which must show `profile`). `None` when the state does not hold
/// the old value.
pub fn inverse(state: &DeviceState, profile: Option<u8>, change: &Change) -> Option<Change> {
    let setting = match change {
        Change::ActiveProfile(_) => return Some(Change::ActiveProfile(state.active_profile)),
        Change::Setting(s) => s,
    };
    let target = profile.unwrap_or(state.active_profile);
    let p = state.profiles.iter().find(|p| p.id == target)?;
    let active = target == state.active_profile;
    let stage_ix = |stage: u8| usize::from(stage).checked_sub(1);
    let old = match *setting {
        Setting::ActiveDpiStage(_) => Setting::ActiveDpiStage(p.active_dpi_stage),
        Setting::DpiStages(_) | Setting::DpiStageCount(_) => {
            Setting::DpiStages(p.dpi_stages.clone())
        }
        Setting::DpiStageValue { stage, .. } => Setting::DpiStageValue {
            stage,
            dpi: *p.dpi_stages.get(stage_ix(stage)?)?,
        },
        Setting::DpiColor { stage, .. } => Setting::DpiColor {
            stage,
            rgb: *p.dpi_colors.get(stage_ix(stage)?)?,
        },
        Setting::PollingRate(_) => Setting::PollingRate(p.polling_rate),
        // The rest is only in the snapshot for the active profile.
        _ if !active => return None,
        Setting::XySplit(_) => Setting::XySplit(state.xy_split),
        Setting::LiftOff(_) => Setting::LiftOff(state.sensor.lod_mm),
        Setting::Debounce(_) => Setting::Debounce(state.sensor.debounce_ms),
        Setting::MotionSync(_) => Setting::MotionSync(state.sensor.motion_sync),
        Setting::AngleSnap(_) => Setting::AngleSnap(state.sensor.angle_snap),
        Setting::AngleTune(_) => Setting::AngleTune(state.sensor.angle_tune),
        Setting::Ripple(_) => Setting::Ripple(state.sensor.ripple_control),
        Setting::PerformanceMode(_) => Setting::PerformanceMode(state.sensor.performance_mode),
        Setting::Fps20k(_) => Setting::Fps20k(state.sensor.extreme_20k_fps),
        Setting::SleepTime(_) => Setting::SleepTime(state.sleep_time_s?),
        _ => return None,
    };
    Some(Change::Setting(old))
}

/// Rows whose shown value differs between two states of the same device.
/// A profile switch reports only [`RowKey::Profile`]: everything below it
/// changes with it.
pub fn diff(old: &DeviceState, new: &DeviceState) -> Vec<RowKey> {
    if old.active_profile != new.active_profile {
        return vec![RowKey::Profile];
    }
    let mut keys = Vec::new();
    let (Some(a), Some(b)) = (old.active(), new.active()) else {
        return keys;
    };
    if a.dpi_stages.len() != b.dpi_stages.len() {
        keys.push(RowKey::Stages);
    }
    for i in 0..a.dpi_stages.len().max(b.dpi_stages.len()) {
        let stage = (i + 1) as u8;
        let changed = a.dpi_stages.get(i) != b.dpi_stages.get(i)
            || a.dpi_colors.get(i) != b.dpi_colors.get(i)
            || (old.active_dpi_stage == stage) != (new.active_dpi_stage == stage);
        if changed && i < b.dpi_stages.len() {
            keys.push(RowKey::Stage(stage));
        }
    }
    let (s, t) = (&old.sensor, &new.sensor);
    let checks = [
        (old.xy_split != new.xy_split, RowKey::XySplit),
        (a.polling_rate != b.polling_rate, RowKey::Polling),
        (s.lod_mm != t.lod_mm, RowKey::LiftOff),
        (s.debounce_ms != t.debounce_ms, RowKey::Debounce),
        (s.motion_sync != t.motion_sync, RowKey::MotionSync),
        (s.angle_snap != t.angle_snap, RowKey::AngleSnap),
        (s.angle_tune != t.angle_tune, RowKey::AngleTune),
        (s.ripple_control != t.ripple_control, RowKey::Ripple),
        (s.performance_mode != t.performance_mode, RowKey::PerfMode),
        (s.extreme_20k_fps != t.extreme_20k_fps, RowKey::Fps20k),
        (old.sleep_time_s != new.sleep_time_s, RowKey::Sleep),
    ];
    keys.extend(checks.iter().filter(|c| c.0).map(|c| c.1));
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use lamzu_core::PerformanceMode;
    use lamzu_core::fake::FakeMouse;

    fn state() -> DeviceState {
        FakeMouse::new().controller().read_state().unwrap()
    }

    fn set(s: Setting) -> Change {
        Change::Setting(s)
    }

    #[test]
    fn apply_and_inverse_round_trip() {
        let original = state();
        let changes = [
            set(Setting::PollingRate(4000)),
            set(Setting::Debounce(7)),
            set(Setting::DpiStageValue {
                stage: 2,
                dpi: DpiStage { x: 950, y: 950 },
            }),
            set(Setting::DpiStageCount(5)),
            set(Setting::DpiColor {
                stage: 1,
                rgb: RgbColor::new(1, 2, 3),
            }),
            set(Setting::PerformanceMode(PerformanceMode::Competition)),
            set(Setting::SleepTime(300)),
            set(Setting::ActiveDpiStage(3)),
            Change::ActiveProfile(2),
        ];
        for change in changes {
            let mut s = original.clone();
            let undo = inverse(&s, None, &change).expect("inverse");
            apply_change(&mut s, None, &change, 30000);
            assert_ne!(s, original, "{change:?} changed nothing");
            apply_change(&mut s, None, &undo, 30000);
            if !matches!(change, Change::Setting(Setting::DpiStageCount(_))) {
                assert_eq!(s, original, "{change:?} did not round-trip");
            } else {
                assert_eq!(s.active().unwrap().dpi_stages.len(), 3);
            }
        }
    }

    #[test]
    fn stage_count_grows_with_defaults_and_clamps_active() {
        let mut s = state();
        apply_change(&mut s, None, &set(Setting::DpiStageCount(5)), 26000);
        let p = s.active().unwrap();
        assert_eq!(p.dpi_stages.len(), 5);
        assert_eq!(p.dpi_colors.len(), 5);
        assert_eq!(p.dpi_stages[4].x, 6400);
        apply_change(&mut s, None, &set(Setting::ActiveDpiStage(5)), 26000);
        apply_change(&mut s, None, &set(Setting::DpiStageCount(2)), 26000);
        assert_eq!(s.active_dpi_stage, 2);
    }

    #[test]
    fn xy_split_off_writes_y_equals_x() {
        let mut s = state();
        apply_change(&mut s, None, &set(Setting::XySplit(true)), 30000);
        apply_change(
            &mut s,
            None,
            &set(Setting::DpiStageValue {
                stage: 1,
                dpi: DpiStage { x: 400, y: 800 },
            }),
            30000,
        );
        assert_eq!(s.active().unwrap().dpi_stages[0].y, 800);
        apply_change(&mut s, None, &set(Setting::XySplit(false)), 30000);
        assert_eq!(s.active().unwrap().dpi_stages[0].y, 400);
        assert!(!s.xy_split);
    }

    #[test]
    fn diff_finds_changed_rows() {
        let a = state();
        let mut b = a.clone();
        assert!(diff(&a, &b).is_empty());
        apply_change(&mut b, None, &set(Setting::ActiveDpiStage(3)), 30000);
        apply_change(&mut b, None, &set(Setting::MotionSync(true)), 30000);
        assert_eq!(
            diff(&a, &b),
            vec![RowKey::Stage(2), RowKey::Stage(3), RowKey::MotionSync]
        );
        let mut c = a.clone();
        apply_change(&mut c, None, &Change::ActiveProfile(3), 30000);
        assert_eq!(diff(&a, &c), vec![RowKey::Profile]);
    }

    #[test]
    fn inactive_profile_sensor_values_are_unknown() {
        let s = state();
        assert!(inverse(&s, Some(2), &set(Setting::Debounce(3))).is_none());
        assert!(inverse(&s, Some(2), &set(Setting::PollingRate(500))).is_some());
        assert_eq!(key_of(&set(Setting::Debounce(3))), RowKey::Debounce);
    }
}
