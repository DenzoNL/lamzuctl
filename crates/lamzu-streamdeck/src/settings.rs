//! Action UUIDs and per-key settings (as stored by the Property Inspector).
//!
//! Settings JSON (camelCase, every field optional):
//!
//! | Action | Fields |
//! |---|---|
//! | Profile | `press`: `"cycle"` (default) or `"set"`; `profile` (for set); `selectedValues` (profiles to cycle through, empty = all); `showBattery` |
//! | DPI | `press`: `"cycle"` (default), `"set"`, `"up"`, `"down"`; `stage` (for set); `showBattery` |
//! | Status | — |
//! | Mouse Control (legacy, pre-agent) | `mode`: `"profile"`, `"dpi"`, `"battery"`; `selectedValues`; `showBattery` |
//!
//! Malformed or missing settings fall back to defaults, never an error.

use serde::Deserialize;
use serde_json::Value;

/// Profile action: set a profile or cycle through profiles.
pub const ACTION_PROFILE: &str = "io.github.denzonl.lamzuctl.profile";
/// DPI action: set a stage, cycle, or step up/down.
pub const ACTION_DPI: &str = "io.github.denzonl.lamzuctl.dpi";
/// Status action: battery and DPI.
pub const ACTION_STATUS: &str = "io.github.denzonl.lamzuctl.status";
/// The single mode-based action of plugin 1.x, kept so existing keys keep
/// working (hidden from the actions list).
pub const ACTION_LEGACY: &str = "io.github.denzonl.lamzuctl.action";

/// What a profile key does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileAction {
    /// Cycle through these profiles (sorted; empty = all profiles).
    Cycle(Vec<u8>),
    /// Switch to this profile.
    Set(u8),
}

/// What a DPI key does (on the active profile).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpiAction {
    /// Next stage, wrapping.
    Cycle,
    /// Switch to this stage (1-based).
    Set(u8),
    /// Next stage, stopping at the last.
    Up,
    /// Previous stage, stopping at the first.
    Down,
}

/// The kind of key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionKind {
    Profile(ProfileAction),
    Dpi(DpiAction),
    /// Battery and DPI display; a press asks the agent to re-read.
    Status,
}

/// A key's configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionConfig {
    pub kind: ActionKind,
    /// Draw the battery level as a background bar (profile/DPI keys).
    pub show_battery: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Raw {
    mode: Option<String>,
    press: Option<String>,
    profile: Option<u8>,
    stage: Option<u8>,
    selected_values: Vec<u8>,
    show_battery: bool,
}

impl ActionConfig {
    /// Build the configuration from an action UUID and its settings.
    pub fn from_settings(action: &str, settings: &Value) -> Self {
        let raw = Raw::deserialize(settings).unwrap_or_default();
        let press = raw.press.as_deref().unwrap_or("cycle");
        let kind = match action {
            ACTION_PROFILE => match (press, raw.profile) {
                ("set", Some(p)) => ActionKind::Profile(ProfileAction::Set(p)),
                _ => ActionKind::Profile(ProfileAction::Cycle(raw.selected_values)),
            },
            ACTION_DPI => ActionKind::Dpi(match press {
                "set" => DpiAction::Set(raw.stage.unwrap_or(1)),
                "up" => DpiAction::Up,
                "down" => DpiAction::Down,
                _ => DpiAction::Cycle,
            }),
            ACTION_STATUS => ActionKind::Status,
            // Legacy (and unknown) actions: the 1.x `mode` setting.
            _ => match raw.mode.as_deref() {
                Some("profile") => ActionKind::Profile(ProfileAction::Cycle(raw.selected_values)),
                Some("dpi") => ActionKind::Dpi(DpiAction::Cycle),
                _ => ActionKind::Status,
            },
        };
        Self {
            kind,
            show_battery: raw.show_battery,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg(action: &str, v: Value) -> ActionConfig {
        ActionConfig::from_settings(action, &v)
    }

    #[test]
    fn profile_settings() {
        assert_eq!(
            cfg(ACTION_PROFILE, json!({})).kind,
            ActionKind::Profile(ProfileAction::Cycle(vec![]))
        );
        assert_eq!(
            cfg(ACTION_PROFILE, json!({"press": "set", "profile": 3})).kind,
            ActionKind::Profile(ProfileAction::Set(3))
        );
        // "set" without a profile falls back to cycling
        assert_eq!(
            cfg(
                ACTION_PROFILE,
                json!({"press": "set", "selectedValues": [2]})
            )
            .kind,
            ActionKind::Profile(ProfileAction::Cycle(vec![2]))
        );
    }

    #[test]
    fn dpi_settings() {
        for (press, want) in [
            ("cycle", DpiAction::Cycle),
            ("up", DpiAction::Up),
            ("down", DpiAction::Down),
            ("bogus", DpiAction::Cycle),
        ] {
            assert_eq!(
                cfg(ACTION_DPI, json!({ "press": press })).kind,
                ActionKind::Dpi(want)
            );
        }
        let c = cfg(
            ACTION_DPI,
            json!({"press": "set", "stage": 4, "showBattery": true}),
        );
        assert_eq!(c.kind, ActionKind::Dpi(DpiAction::Set(4)));
        assert!(c.show_battery);
    }

    #[test]
    fn legacy_modes() {
        assert_eq!(
            cfg(
                ACTION_LEGACY,
                json!({"mode": "profile", "selectedValues": [1, 3]})
            )
            .kind,
            ActionKind::Profile(ProfileAction::Cycle(vec![1, 3]))
        );
        assert_eq!(
            cfg(ACTION_LEGACY, json!({"mode": "dpi"})).kind,
            ActionKind::Dpi(DpiAction::Cycle)
        );
        assert_eq!(
            cfg(ACTION_LEGACY, json!({"mode": "battery"})).kind,
            ActionKind::Status
        );
        assert_eq!(cfg(ACTION_LEGACY, json!(null)).kind, ActionKind::Status);
    }

    #[test]
    fn garbage_falls_back_to_defaults() {
        let c = cfg(ACTION_DPI, json!({"stage": "x", "press": "set"}));
        assert_eq!(c.kind, ActionKind::Dpi(DpiAction::Cycle));
        assert!(!c.show_battery);
        assert_eq!(cfg(ACTION_STATUS, json!([1, 2])).kind, ActionKind::Status);
    }
}
