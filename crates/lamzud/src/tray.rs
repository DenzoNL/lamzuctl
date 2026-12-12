//! The tray icon and its menu (SPEC §9), built from the agent's snapshot.
//!
//! Menu (right click only): a header (model and battery), profile items
//! 1..N, DPI stage items of the active profile, "Start at login" (where
//! supported) and "Quit". On Windows a double click on the icon opens the
//! app; elsewhere (no double-click events) the menu has "Open lamzuctl…". muda has no radio
//! items, so profiles and stages are check items kept exclusive by hand.
//! The menu is rebuilt only when its shape changes (profile count, stage
//! values); otherwise texts, checks and enabled states are updated in place.

use lamzu_core::DeviceState;
use lamzu_ipc::{Change, DeviceInfo, Link, Snapshot};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};

use crate::icon;

/// What the tray shows, derived from the agent state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// Tooltip text.
    pub tooltip: String,
    /// Disabled header line.
    pub header: String,
    /// (profile ID, label, checked).
    pub profiles: Vec<(u8, String, bool)>,
    /// (stage, label, checked) for the active profile.
    pub stages: Vec<(u8, String, bool)>,
    /// Whether profile/stage items can be clicked (mouse awake).
    pub enabled: bool,
}

impl View {
    /// Profile and stage labels: when they change the menu is rebuilt.
    fn shape(&self) -> (Vec<String>, Vec<String>) {
        (
            self.profiles.iter().map(|p| p.1.clone()).collect(),
            self.stages.iter().map(|s| s.1.clone()).collect(),
        )
    }
}

fn dpi_label(x: u16, y: u16) -> String {
    if x == y {
        format!("{x} DPI")
    } else {
        format!("{x}x{y} DPI")
    }
}

fn battery_label(state: &DeviceState) -> String {
    if state.battery.charging {
        format!("{}% charging", state.battery.percentage)
    } else {
        format!("{}%", state.battery.percentage)
    }
}

/// Build the view. `snapshot` is `None` when no device was ever seen.
pub fn view(snapshot: Option<&Snapshot>, devices: &[DeviceInfo]) -> View {
    let none = View {
        tooltip: "No mouse found".into(),
        header: "No mouse found".into(),
        profiles: Vec::new(),
        stages: Vec::new(),
        enabled: false,
    };
    let Some(snapshot) = snapshot else {
        return none;
    };
    if snapshot.link == Link::Disconnected || devices.is_empty() {
        return none;
    }
    let state = snapshot.state.as_ref();
    let model = state
        .and_then(|s| s.model.clone())
        .or_else(|| devices.first().and_then(|d| d.model.clone()))
        .unwrap_or_else(|| "Lamzu mouse".into());

    let profiles = state
        .map(|s| {
            s.profiles
                .iter()
                .map(|p| (p.id, format!("Profile {}", p.id), p.id == s.active_profile))
                .collect()
        })
        .unwrap_or_default();
    let stages = state
        .and_then(|s| s.active().map(|p| (s, p)))
        .map(|(s, p)| {
            p.dpi_stages
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let stage = i as u8 + 1;
                    (stage, dpi_label(d.x, d.y), stage == s.active_dpi_stage)
                })
                .collect()
        })
        .unwrap_or_default();

    let (tooltip, header) = match (snapshot.link, state) {
        (Link::Connected, Some(s)) => {
            let dpi = s
                .active()
                .and_then(|p| lamzu_core::stage_at(&p.dpi_stages, s.active_dpi_stage))
                .map(|d| dpi_label(d.x, d.y))
                .unwrap_or_else(|| "? DPI".into());
            (
                format!(
                    "{model} · {} · Profile {} · {dpi}",
                    battery_label(s),
                    s.active_profile
                ),
                format!("{model} · {}", battery_label(s)),
            )
        }
        (Link::Connected, None) => (model.clone(), model),
        _ => (format!("{model} · asleep"), format!("{model} · asleep")),
    };
    View {
        tooltip,
        header,
        profiles,
        stages,
        enabled: snapshot.link == Link::Connected,
    }
}

/// What a menu click asks for.
pub enum Action {
    /// Nothing to do.
    None,
    /// Quit the agent.
    Quit,
    /// Start the GUI.
    Open,
    /// Write a change to the mouse.
    Set(Change),
    /// Flip "Start at login".
    ToggleAutostart,
}

/// The tray icon and the menu items it owns.
pub struct Tray {
    pub icon: TrayIcon,
    header: MenuItem,
    profiles: Vec<(u8, CheckMenuItem)>,
    stages: Vec<(u8, CheckMenuItem)>,
    open_id: MenuId,
    quit_id: MenuId,
    autostart_id: MenuId,
    /// "Start at login"; `None` where unsupported or before the first build.
    autostart: Option<CheckMenuItem>,
    autostart_on: bool,
    shown: Option<View>,
}

impl Tray {
    pub fn new(initial: &View, autostart_on: bool) -> Result<Self, Box<dyn std::error::Error>> {
        // Left click does nothing (a double click opens the app); the menu
        // is on the right button, like every other tray icon.
        let builder = TrayIconBuilder::new()
            .with_tooltip(&initial.tooltip)
            .with_menu_on_left_click(false);
        // Template image = macOS menu-bar convention (macOS-only API).
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon::mouse_glyph()?);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon::mouse_glyph()?);
        let icon = builder.build()?;
        let mut tray = Self {
            icon,
            header: MenuItem::new("", false, None),
            profiles: Vec::new(),
            stages: Vec::new(),
            open_id: MenuId::new("open"),
            quit_id: MenuId::new("quit"),
            autostart_id: MenuId::new("autostart"),
            autostart: None,
            autostart_on,
            shown: None,
        };
        tray.show(initial);
        Ok(tray)
    }

    fn rebuild(&mut self, view: &View) -> Result<(), tray_icon::menu::Error> {
        let menu = Menu::new();
        self.header = MenuItem::new(&view.header, false, None);
        menu.append(&self.header)?;
        menu.append(&PredefinedMenuItem::separator())?;

        self.profiles = view
            .profiles
            .iter()
            .map(|(id, label, checked)| {
                let item = CheckMenuItem::with_id(
                    format!("profile-{id}"),
                    label,
                    view.enabled,
                    *checked,
                    None,
                );
                (*id, item)
            })
            .collect();
        for (_, item) in &self.profiles {
            menu.append(item)?;
        }
        if !self.profiles.is_empty() {
            menu.append(&PredefinedMenuItem::separator())?;
        }

        self.stages = view
            .stages
            .iter()
            .map(|(stage, label, checked)| {
                let item = CheckMenuItem::with_id(
                    format!("stage-{stage}"),
                    label,
                    view.enabled,
                    *checked,
                    None,
                );
                (*stage, item)
            })
            .collect();
        for (_, item) in &self.stages {
            menu.append(item)?;
        }
        if !self.stages.is_empty() {
            menu.append(&PredefinedMenuItem::separator())?;
        }

        if !cfg!(windows) {
            menu.append(&MenuItem::with_id(
                self.open_id.clone(),
                "Open lamzuctl…",
                true,
                None,
            ))?;
        }
        if lamzud::autostart::supported() {
            let item = CheckMenuItem::with_id(
                self.autostart_id.clone(),
                "Start at login",
                true,
                self.autostart_on,
                None,
            );
            menu.append(&item)?;
            self.autostart = Some(item);
        }
        menu.append(&MenuItem::with_id(self.quit_id.clone(), "Quit", true, None))?;
        self.icon.set_menu(Some(Box::new(menu)));
        Ok(())
    }

    /// Bring menu and tooltip in line with `view`.
    pub fn show(&mut self, view: &View) {
        if self.shown.as_ref() == Some(view) {
            return;
        }
        let same_shape = self
            .shown
            .as_ref()
            .is_some_and(|v| v.shape() == view.shape());
        if same_shape {
            self.header.set_text(&view.header);
            for ((_, item), (_, _, checked)) in self.profiles.iter().zip(&view.profiles) {
                item.set_checked(*checked);
                item.set_enabled(view.enabled);
            }
            for ((_, item), (_, _, checked)) in self.stages.iter().zip(&view.stages) {
                item.set_checked(*checked);
                item.set_enabled(view.enabled);
            }
        } else if let Err(e) = self.rebuild(view) {
            log::error!("tray menu: {e}");
        }
        if let Err(e) = self.icon.set_tooltip(Some(&view.tooltip)) {
            log::warn!("tray tooltip: {e}");
        }
        self.shown = Some(view.clone());
    }

    /// Show "Start at login" as on or off.
    pub fn set_autostart(&mut self, on: bool) {
        self.autostart_on = on;
        if let Some(item) = &self.autostart {
            item.set_checked(on);
        }
    }

    /// Translate a menu click. Check items toggle themselves when clicked,
    /// so the current view is re-applied to keep them exclusive until the
    /// write's `state.changed` arrives.
    pub fn handle(&mut self, event: &MenuEvent) -> Action {
        if event.id == self.quit_id {
            return Action::Quit;
        }
        if event.id == self.open_id {
            return Action::Open;
        }
        if event.id == self.autostart_id {
            return Action::ToggleAutostart;
        }
        let id = event.id.as_ref();
        let action = if let Some(p) = id.strip_prefix("profile-").and_then(|s| s.parse().ok()) {
            Action::Set(Change::ActiveProfile(p))
        } else if let Some(s) = id.strip_prefix("stage-").and_then(|s| s.parse().ok()) {
            Action::Set(Change::Setting(lamzu_core::Setting::ActiveDpiStage(s)))
        } else {
            Action::None
        };
        if let Some(view) = &self.shown {
            for ((_, item), (_, _, checked)) in self.profiles.iter().zip(&view.profiles) {
                item.set_checked(*checked);
            }
            for ((_, item), (_, _, checked)) in self.stages.iter().zip(&view.stages) {
                item.set_checked(*checked);
            }
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lamzu_core::fake::FakeMouse;

    fn snapshot(link: Link) -> Snapshot {
        Snapshot {
            device: "373e:001e".into(),
            link,
            state: Some(FakeMouse::new().controller().read_state().unwrap()),
        }
    }

    fn devices() -> Vec<DeviceInfo> {
        vec![lamzud::backend::device_info(0x373E, 0x001E, None)]
    }

    #[test]
    fn connected() {
        let v = view(Some(&snapshot(Link::Connected)), &devices());
        assert_eq!(v.tooltip, "Maya X · 100% · Profile 1 · 800 DPI");
        assert_eq!(v.header, "Maya X · 100%");
        assert_eq!(v.profiles.len(), 3);
        assert!(v.profiles[0].2 && !v.profiles[1].2);
        let stages: Vec<_> = v.stages.iter().map(|s| (s.1.as_str(), s.2)).collect();
        assert_eq!(
            stages,
            [("400 DPI", false), ("800 DPI", true), ("1600 DPI", false)]
        );
        assert!(v.enabled);
    }

    #[test]
    fn asleep_and_absent() {
        let v = view(Some(&snapshot(Link::Asleep)), &devices());
        assert_eq!(v.tooltip, "Maya X · asleep");
        assert!(!v.enabled);
        let asleep_unread = Snapshot {
            state: None,
            ..snapshot(Link::Asleep)
        };
        assert_eq!(
            view(Some(&asleep_unread), &devices()).tooltip,
            "Maya X · asleep"
        );
        assert_eq!(view(None, &[]).tooltip, "No mouse found");
        let gone = view(Some(&snapshot(Link::Disconnected)), &[]);
        assert_eq!(gone.tooltip, "No mouse found");
    }
}
