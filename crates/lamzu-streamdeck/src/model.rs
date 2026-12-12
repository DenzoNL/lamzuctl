//! What the plugin knows about the agent and the mouse, what each key shows
//! for it, and what a key press should do.
//!
//! Everything here is pure (no I/O), so it's unit-testable with fake
//! snapshots.

use lamzu_core::{DeviceState, Setting};
use lamzu_ipc::{Change, DeviceInfo, Link, Snapshot};

use crate::image::{alert_image, battery_bar_image, dimmed_image};
use crate::settings::{ActionConfig, ActionKind, DpiAction, ProfileAction};

/// Connection to the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentStatus {
    /// Not tried yet (plugin just started).
    #[default]
    Connecting,
    /// No agent listening.
    NotRunning,
    /// The agent speaks another protocol version.
    Mismatch,
    /// Connected and subscribed.
    Connected,
}

/// Everything keys are rendered from.
#[derive(Debug, Clone, Default)]
pub struct World {
    pub agent: AgentStatus,
    /// The agent's current device; `None` when it has none.
    pub snapshot: Option<Snapshot>,
    /// Devices the agent knows (for names in the Property Inspector).
    pub devices: Vec<DeviceInfo>,
}

/// The mouse as far as keys are concerned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseView<'a> {
    Connecting,
    NoAgent,
    Mismatch,
    NoMouse,
    /// Asleep / out of range, with the last known state if any.
    Asleep(Option<&'a DeviceState>),
    Ready(&'a DeviceState),
}

impl World {
    pub fn view(&self) -> MouseView<'_> {
        match self.agent {
            AgentStatus::Connecting => return MouseView::Connecting,
            AgentStatus::NotRunning => return MouseView::NoAgent,
            AgentStatus::Mismatch => return MouseView::Mismatch,
            AgentStatus::Connected => {}
        }
        let Some(snapshot) = &self.snapshot else {
            return MouseView::NoMouse;
        };
        match (snapshot.link, &snapshot.state) {
            (Link::Connected, Some(state)) => MouseView::Ready(state),
            (Link::Asleep, state) => MouseView::Asleep(state.as_ref()),
            (Link::Disconnected, _) | (Link::Connected, None) => MouseView::NoMouse,
        }
    }

    /// Display name of the current device.
    pub fn device_name(&self) -> Option<String> {
        let snapshot = self.snapshot.as_ref()?;
        let model = snapshot.state.as_ref().and_then(|s| s.model.clone());
        model.or_else(|| {
            self.devices
                .iter()
                .find(|d| d.id.eq_ignore_ascii_case(&snapshot.device))
                .and_then(|d| d.model.clone().or_else(|| d.product.clone()))
        })
    }
}

/// Everything Stream Deck needs to draw a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Render {
    pub title: String,
    /// Data URI, or empty to use the manifest default image
    pub image: String,
    /// 0 = default, 1 = active/highlighted
    pub state: u8,
}

impl Render {
    fn title(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            image: String::new(),
            state: 0,
        }
    }
}

/// DPI (X) of the active stage, e.g. "1600".
fn current_dpi(state: &DeviceState) -> String {
    let stages = state
        .active()
        .map(|p| p.dpi_stages.as_slice())
        .unwrap_or_default();
    lamzu_core::stage_at(stages, state.active_dpi_stage)
        .map(|s| s.x.to_string())
        .unwrap_or_else(|| "--".into())
}

fn stage_count(state: &DeviceState) -> u8 {
    state
        .active()
        .map_or(0, |p| u8::try_from(p.dpi_stages.len()).unwrap_or(u8::MAX))
}

fn profile_count(state: &DeviceState) -> u8 {
    u8::try_from(state.profiles.len())
        .ok()
        .filter(|&n| n > 0)
        .unwrap_or(lamzu_core::DEFAULT_PROFILE_COUNT)
}

/// Short value text for a key, e.g. "P2", "1600".
fn value_text(cfg: &ActionConfig, state: &DeviceState) -> String {
    match &cfg.kind {
        ActionKind::Profile(ProfileAction::Set(p)) => format!("P{p}"),
        ActionKind::Profile(ProfileAction::Cycle(_)) => format!("P{}", state.active_profile),
        ActionKind::Dpi(DpiAction::Set(stage)) => state
            .active()
            .and_then(|p| lamzu_core::stage_at(&p.dpi_stages, *stage))
            .map_or_else(|| format!("S{stage}"), |s| s.x.to_string()),
        ActionKind::Dpi(DpiAction::Up) => format!("{}\n\u{25B2}", current_dpi(state)),
        ActionKind::Dpi(DpiAction::Down) => format!("{}\n\u{25BC}", current_dpi(state)),
        ActionKind::Dpi(DpiAction::Cycle) | ActionKind::Status => current_dpi(state),
    }
}

/// Whether the key is highlighted (state 1).
fn is_active(cfg: &ActionConfig, state: &DeviceState) -> bool {
    match &cfg.kind {
        ActionKind::Profile(ProfileAction::Set(p)) => state.active_profile == *p,
        ActionKind::Profile(ProfileAction::Cycle(list)) => list.contains(&state.active_profile),
        ActionKind::Dpi(DpiAction::Set(stage)) => state.active_dpi_stage == *stage,
        _ => false,
    }
}

/// What a key shows.
pub fn render(cfg: &ActionConfig, world: &World) -> Render {
    let alert = |title: &str| Render {
        title: title.into(),
        image: alert_image(),
        state: 0,
    };
    match world.view() {
        MouseView::Connecting => Render::title("..."),
        MouseView::NoAgent => alert("lamzuctl"),
        MouseView::Mismatch => alert("Update\nlamzuctl"),
        MouseView::NoMouse => Render::title("--\nno mouse"),
        MouseView::Asleep(state) => Render {
            title: String::new(),
            image: dimmed_image(
                &state.map_or_else(|| "--".into(), |s| value_text(cfg, s).replace('\n', " ")),
                "asleep",
            ),
            state: 0,
        },
        MouseView::Ready(state) => {
            let text = value_text(cfg, state);
            let active = u8::from(is_active(cfg, state));
            if cfg.show_battery || cfg.kind == ActionKind::Status {
                Render {
                    title: String::new(),
                    image: battery_bar_image(&text.replace('\n', " "), Some(state.battery), ""),
                    state: active,
                }
            } else {
                Render {
                    title: text,
                    image: String::new(),
                    state: active,
                }
            }
        }
    }
}

/// Footer of a key whose value is waiting for the mouse to confirm it.
pub const PENDING_FOOTER: &str = "applying";

/// `world` with the targets of `pending` sets (in the order they will be
/// sent) applied to the mouse state: what keys show, and what a further
/// press builds on, while those sets are in flight. Two quick presses of a
/// profile cycle therefore go 1 -> 2 -> 1 instead of asking for 2 twice.
pub fn optimistic<'a>(world: &World, pending: impl IntoIterator<Item = &'a Change>) -> World {
    let mut world = world.clone();
    let Some(state) = world.snapshot.as_mut().and_then(|s| s.state.as_mut()) else {
        return world;
    };
    for change in pending {
        match change {
            Change::ActiveProfile(p) => {
                state.active_profile = *p;
                if let Some(stage) = state.active().map(|p| p.active_dpi_stage) {
                    state.active_dpi_stage = stage;
                }
            }
            Change::Setting(Setting::ActiveDpiStage(n)) => {
                state.active_dpi_stage = *n;
                let id = state.active_profile;
                if let Some(p) = state.profiles.iter_mut().find(|p| p.id == id) {
                    p.active_dpi_stage = *n;
                }
            }
            Change::Setting(_) => {}
        }
    }
    world
}

/// What a key shows while sets are in flight: the optimistic value,
/// dimmed, where it differs from the confirmed one.
pub fn render_pending(cfg: &ActionConfig, confirmed: &World, optimistic: &World) -> Render {
    let target = render(cfg, optimistic);
    if target == render(cfg, confirmed) {
        return target;
    }
    match optimistic.view() {
        MouseView::Ready(state) => Render {
            title: String::new(),
            image: dimmed_image(&value_text(cfg, state).replace('\n', " "), PENDING_FOOTER),
            state: target.state,
        },
        _ => target,
    }
}

/// What a key press should do.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    /// Send this `set` to the agent (on the active profile).
    Set(Change),
    /// Ask the agent to re-read the mouse.
    Refresh,
    /// Try to start the agent.
    LaunchAgent,
    /// Open the download page (agent too old or too new).
    OpenReleases,
    /// Can't do anything right now: show the alert and log why.
    Alert(String),
    /// Nothing to do (already there, or at the end of the range).
    Nothing,
}

/// The next profile to cycle to from `current`.
fn next_profile(list: &[u8], current: u8, count: u8) -> Option<u8> {
    let mut values: Vec<u8> = if list.is_empty() {
        (1..=count).collect()
    } else {
        list.iter()
            .copied()
            .filter(|&p| (1..=count).contains(&p))
            .collect()
    };
    values.sort_unstable();
    values.dedup();
    values
        .iter()
        .copied()
        .find(|&v| v > current)
        .or_else(|| values.first().copied())
}

/// Decide what a key press does.
pub fn press(cfg: &ActionConfig, world: &World) -> Press {
    let state = match world.view() {
        MouseView::Connecting | MouseView::NoAgent => return Press::LaunchAgent,
        MouseView::Mismatch => return Press::OpenReleases,
        MouseView::NoMouse => return Press::Alert("no mouse connected".into()),
        MouseView::Asleep(_) => return Press::Alert("mouse is asleep".into()),
        MouseView::Ready(state) => state,
    };
    let stage = |n: u8| Press::Set(Change::Setting(Setting::ActiveDpiStage(n)));
    let count = stage_count(state);
    let current = state.active_dpi_stage;
    match &cfg.kind {
        ActionKind::Status => Press::Refresh,
        ActionKind::Profile(ProfileAction::Set(p)) => {
            if *p == state.active_profile {
                Press::Nothing
            } else if (1..=profile_count(state)).contains(p) {
                Press::Set(Change::ActiveProfile(*p))
            } else {
                Press::Alert(format!("profile {p} does not exist"))
            }
        }
        ActionKind::Profile(ProfileAction::Cycle(list)) => {
            match next_profile(list, state.active_profile, profile_count(state)) {
                Some(p) if p != state.active_profile => Press::Set(Change::ActiveProfile(p)),
                Some(_) => Press::Nothing,
                None => Press::Alert("no valid profiles selected".into()),
            }
        }
        ActionKind::Dpi(_) if count == 0 => Press::Alert("no DPI stages configured".into()),
        ActionKind::Dpi(DpiAction::Cycle) => {
            let next = if current >= count { 1 } else { current + 1 };
            if next == current {
                Press::Nothing
            } else {
                stage(next)
            }
        }
        ActionKind::Dpi(DpiAction::Set(n)) => {
            if *n == current {
                Press::Nothing
            } else if (1..=count).contains(n) {
                stage(*n)
            } else {
                Press::Alert(format!("DPI stage {n} is not configured ({count} stages)"))
            }
        }
        ActionKind::Dpi(DpiAction::Up) if current < count => stage((current + 1).clamp(1, count)),
        ActionKind::Dpi(DpiAction::Down) if current > 1 => stage((current - 1).min(count)),
        ActionKind::Dpi(DpiAction::Up | DpiAction::Down) => Press::Nothing,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::{ACTION_DPI, ACTION_PROFILE, ACTION_STATUS};
    use lamzu_core::{
        BatteryStatus, DpiStage, FirmwareVersion, PerformanceMode, ProfileState, SensorSettings,
    };
    use serde_json::json;

    pub(crate) fn state(profile: u8, stage: u8, dpis: &[u16]) -> DeviceState {
        let profiles = (1..=4)
            .map(|id| ProfileState {
                id,
                polling_rate: 1000,
                active_dpi_stage: stage,
                dpi_stages: dpis.iter().map(|&d| DpiStage { x: d, y: d }).collect(),
                dpi_colors: vec![Default::default(); dpis.len()],
            })
            .collect();
        DeviceState {
            vendor_id: 0x3554,
            product_id: 0xF5D5,
            model: Some("Maya X".into()),
            connection: None,
            active_profile: profile,
            active_dpi_stage: stage,
            profiles,
            sensor: SensorSettings {
                motion_sync: false,
                angle_snap: false,
                angle_tune: 0,
                ripple_control: false,
                lod_mm: 1.0,
                extreme_20k_fps: false,
                performance_mode: PerformanceMode::HighSpeed,
                debounce_ms: 2,
            },
            xy_split: false,
            sleep_time_s: None,
            battery: BatteryStatus {
                percentage: 80,
                charging: false,
            },
            firmware: FirmwareVersion {
                major: 1,
                minor: 0,
                patch: 0,
                build: 0,
            },
            dongle_firmware: None,
        }
    }

    pub(crate) fn world(link: Link, state: Option<DeviceState>) -> World {
        World {
            agent: AgentStatus::Connected,
            snapshot: Some(Snapshot {
                device: "3554:f5d5".into(),
                link,
                state,
            }),
            devices: vec![],
        }
    }

    fn ready(profile: u8, stage: u8) -> World {
        world(
            Link::Connected,
            Some(state(profile, stage, &[400, 800, 1600])),
        )
    }

    fn cfg(action: &str, v: serde_json::Value) -> ActionConfig {
        ActionConfig::from_settings(action, &v)
    }

    fn set_stage(n: u8) -> Press {
        Press::Set(Change::Setting(Setting::ActiveDpiStage(n)))
    }

    #[test]
    fn dpi_cycle_wraps() {
        let c = cfg(ACTION_DPI, json!({}));
        assert_eq!(press(&c, &ready(1, 1)), set_stage(2));
        assert_eq!(press(&c, &ready(1, 3)), set_stage(1));
        // a zero stage (never seen from the agent, but be safe) goes to 1
        assert_eq!(press(&c, &ready(1, 0)), set_stage(1));
        let one = world(Link::Connected, Some(state(1, 1, &[800])));
        assert_eq!(press(&c, &one), Press::Nothing);
        let none = world(Link::Connected, Some(state(1, 1, &[])));
        assert!(matches!(press(&c, &none), Press::Alert(_)));
    }

    #[test]
    fn dpi_set_and_step() {
        let set2 = cfg(ACTION_DPI, json!({"press": "set", "stage": 2}));
        assert_eq!(press(&set2, &ready(1, 1)), set_stage(2));
        assert_eq!(press(&set2, &ready(1, 2)), Press::Nothing);
        let set9 = cfg(ACTION_DPI, json!({"press": "set", "stage": 9}));
        assert!(matches!(press(&set9, &ready(1, 1)), Press::Alert(_)));

        let up = cfg(ACTION_DPI, json!({"press": "up"}));
        let down = cfg(ACTION_DPI, json!({"press": "down"}));
        assert_eq!(press(&up, &ready(1, 2)), set_stage(3));
        assert_eq!(press(&up, &ready(1, 3)), Press::Nothing);
        assert_eq!(press(&down, &ready(1, 2)), set_stage(1));
        assert_eq!(press(&down, &ready(1, 1)), Press::Nothing);
    }

    #[test]
    fn profile_set_and_cycle() {
        let set3 = cfg(ACTION_PROFILE, json!({"press": "set", "profile": 3}));
        assert_eq!(
            press(&set3, &ready(1, 1)),
            Press::Set(Change::ActiveProfile(3))
        );
        assert_eq!(press(&set3, &ready(3, 1)), Press::Nothing);
        let set9 = cfg(ACTION_PROFILE, json!({"press": "set", "profile": 9}));
        assert!(matches!(press(&set9, &ready(1, 1)), Press::Alert(_)));

        let cycle = cfg(ACTION_PROFILE, json!({"selectedValues": [3, 1, 3, 9]}));
        assert_eq!(
            press(&cycle, &ready(1, 1)),
            Press::Set(Change::ActiveProfile(3))
        );
        assert_eq!(
            press(&cycle, &ready(3, 1)),
            Press::Set(Change::ActiveProfile(1))
        );
        assert_eq!(
            press(&cycle, &ready(2, 1)),
            Press::Set(Change::ActiveProfile(3))
        );
        // empty = all profiles the mouse has (4 in the fake state)
        let all = cfg(ACTION_PROFILE, json!({}));
        assert_eq!(
            press(&all, &ready(4, 1)),
            Press::Set(Change::ActiveProfile(1))
        );
        let invalid = cfg(ACTION_PROFILE, json!({"selectedValues": [7]}));
        assert!(matches!(press(&invalid, &ready(1, 1)), Press::Alert(_)));
    }

    #[test]
    fn presses_when_not_ready() {
        let c = cfg(ACTION_DPI, json!({}));
        let mut w = ready(1, 1);
        w.agent = AgentStatus::NotRunning;
        assert_eq!(press(&c, &w), Press::LaunchAgent);
        w.agent = AgentStatus::Mismatch;
        assert_eq!(press(&c, &w), Press::OpenReleases);
        let asleep = world(Link::Asleep, Some(state(1, 1, &[800])));
        assert!(matches!(press(&c, &asleep), Press::Alert(_)));
        let gone = world(Link::Disconnected, None);
        assert!(matches!(press(&c, &gone), Press::Alert(_)));
        let status = cfg(ACTION_STATUS, json!({}));
        assert_eq!(press(&status, &ready(1, 1)), Press::Refresh);
    }

    #[test]
    fn render_ready() {
        let dpi = cfg(ACTION_DPI, json!({}));
        assert_eq!(render(&dpi, &ready(1, 3)), Render::title("1600"));

        let set2 = cfg(ACTION_DPI, json!({"press": "set", "stage": 2}));
        let r = render(&set2, &ready(1, 2));
        assert_eq!((r.title.as_str(), r.state), ("800", 1));
        assert_eq!(render(&set2, &ready(1, 1)).state, 0);

        let up = cfg(ACTION_DPI, json!({"press": "up"}));
        assert_eq!(render(&up, &ready(1, 1)).title, "400\n\u{25B2}");

        let profile = cfg(ACTION_PROFILE, json!({"selectedValues": [2]}));
        let r = render(&profile, &ready(2, 1));
        assert_eq!((r.title.as_str(), r.state), ("P2", 1));

        let set3 = cfg(ACTION_PROFILE, json!({"press": "set", "profile": 3}));
        let r = render(&set3, &ready(1, 1));
        assert_eq!((r.title.as_str(), r.state), ("P3", 0));
    }

    #[test]
    fn render_status_and_battery_bar() {
        let status = cfg(ACTION_STATUS, json!({}));
        let r = render(&status, &ready(1, 2));
        assert!(r.title.is_empty());
        let svg = crate::image::tests::decode(&r.image);
        assert!(svg.contains(">800<") && svg.contains(">80%<"));

        let dpi = cfg(ACTION_DPI, json!({"showBattery": true}));
        let r = render(&dpi, &ready(1, 3));
        assert!(crate::image::tests::decode(&r.image).contains(">1600<"));
    }

    #[test]
    fn render_special_states() {
        let c = cfg(ACTION_PROFILE, json!({}));
        let mut w = ready(2, 1);

        w.agent = AgentStatus::NotRunning;
        let r = render(&c, &w);
        assert_eq!(r.title, "lamzuctl");
        assert!(!r.image.is_empty());

        w.agent = AgentStatus::Mismatch;
        assert_eq!(render(&c, &w).title, "Update\nlamzuctl");

        w.agent = AgentStatus::Connecting;
        assert_eq!(render(&c, &w).title, "...");

        let gone = world(Link::Disconnected, Some(state(1, 1, &[800])));
        assert_eq!(render(&c, &gone).title, "--\nno mouse");
        let mut none = gone.clone();
        none.snapshot = None;
        assert_eq!(render(&c, &none).title, "--\nno mouse");

        // asleep: dimmed last-known value, no title, never highlighted
        let asleep = world(Link::Asleep, Some(state(2, 1, &[800])));
        let r = render(&c, &asleep);
        assert_eq!((r.title.as_str(), r.state), ("", 0));
        let svg = crate::image::tests::decode(&r.image);
        assert!(svg.contains(">P2<") && svg.contains(">asleep<"));
        let r = render(&c, &world(Link::Asleep, None));
        assert!(crate::image::tests::decode(&r.image).contains(">--<"));
    }

    #[test]
    fn cycle_presses_build_on_the_pending_target() {
        let cycle = cfg(ACTION_PROFILE, json!({"selectedValues": [1, 2]}));
        let confirmed = ready(1, 1);
        let first = press(&cycle, &confirmed);
        assert_eq!(first, Press::Set(Change::ActiveProfile(2)));
        // While P2 is in flight, the next press goes back to 1, not 2 again.
        let Press::Set(in_flight) = first else {
            unreachable!()
        };
        let pending = optimistic(&confirmed, [&in_flight]);
        let second = press(&cycle, &pending);
        assert_eq!(second, Press::Set(Change::ActiveProfile(1)));
        // And a third, with both pending, to 2 again.
        let Press::Set(queued) = second else {
            unreachable!()
        };
        let both = optimistic(&confirmed, [&in_flight, &queued]);
        assert_eq!(press(&cycle, &both), Press::Set(Change::ActiveProfile(2)));

        let dpi = cfg(ACTION_DPI, json!({}));
        let stage2 = Change::Setting(Setting::ActiveDpiStage(2));
        let pending = optimistic(&ready(1, 1), [&stage2]);
        assert_eq!(press(&dpi, &pending), set_stage(3));
    }

    #[test]
    fn pending_target_renders_dimmed() {
        let cycle = cfg(ACTION_PROFILE, json!({}));
        let confirmed = ready(1, 1);
        let to2 = Change::ActiveProfile(2);
        let pending = optimistic(&confirmed, [&to2]);
        let r = render_pending(&cycle, &confirmed, &pending);
        assert!(r.title.is_empty());
        let svg = crate::image::tests::decode(&r.image);
        assert!(
            svg.contains(">P2<") && svg.contains(PENDING_FOOTER),
            "{svg}"
        );
        // A key whose value does not change renders as usual.
        let dpi = cfg(ACTION_DPI, json!({}));
        assert_eq!(
            render_pending(&dpi, &confirmed, &pending),
            render(&dpi, &confirmed)
        );
        // Confirmed: back to normal.
        let done = ready(2, 1);
        assert_eq!(
            render_pending(&cycle, &done, &optimistic(&done, [&to2])),
            render(&cycle, &done)
        );
    }

    #[test]
    fn renders_without_panicking_on_odd_states() {
        let configs = [
            cfg(ACTION_DPI, json!({})),
            cfg(ACTION_DPI, json!({"press": "set", "stage": 0})),
            cfg(ACTION_DPI, json!({"press": "down"})),
            cfg(ACTION_PROFILE, json!({"press": "set", "profile": 0})),
            cfg(ACTION_STATUS, json!({})),
        ];
        let mut odd = state(0, 0, &[]);
        odd.profiles.clear();
        for c in &configs {
            for link in [Link::Connected, Link::Asleep, Link::Disconnected] {
                let w = world(link, Some(odd.clone()));
                let _ = render(c, &w);
                let _ = press(c, &w);
            }
        }
    }
}
