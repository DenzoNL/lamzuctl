//! lamzud — SPIKE E3: the tray half of the background agent (SPEC §4.2, §9).
//!
//! Plain process, no gpui, no device access. Shows a tray icon with the §9
//! menu over FAKE state, enforces single-instance with a lock file (§4.4), and
//! launches `lamzu-app` from next to its own executable.
//!
//! Event loop per platform:
//! - Windows: a bare Win32 `GetMessageW` pump on the main thread (see
//!   [`win32`]). tray-icon's hidden window lives on this thread.
//! - Linux: tray-icon's `ksni` backend (StatusNotifierItem over D-Bus) runs its
//!   own worker thread, so the main thread just blocks on the menu channel.
//! - macOS (not built in this spike): tray-icon needs an `NSApplication` run
//!   loop on the main thread, e.g. `objc2-app-kit`'s
//!   `NSApplication::sharedApplication(mtm).run()` with the activation policy
//!   set to `Accessory` (no Dock icon), quitting via `NSApp.stop`. The icon is
//!   already passed as a template image (`with_icon_templated`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icon;
mod instance;
mod win_dark_menu;

use std::process::Command;

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};

/// Spike-only stand-in for the agent's `DeviceState`. Not real data.
struct FakeState {
    model: &'static str,
    battery: u8,
    profile: usize,
    stage: usize,
    stages: [u32; 5],
}

impl FakeState {
    fn tooltip(&self) -> String {
        format!(
            "{} · {}% · Profile {} · {} DPI",
            self.model,
            self.battery,
            self.profile + 1,
            self.stages[self.stage]
        )
    }
}

struct Tray {
    state: FakeState,
    icon: TrayIcon,
    profiles: Vec<CheckMenuItem>,
    stages: Vec<CheckMenuItem>,
    open_id: MenuId,
    quit_id: MenuId,
}

/// What the loop should do after handling a menu event.
enum Flow {
    Continue,
    Quit,
}

impl Tray {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let state = FakeState {
            model: "Maya X",
            battery: 72,
            profile: 1,
            stage: 1,
            stages: [400, 800, 1600, 3200, 6400],
        };

        let menu = Menu::new();
        let header = MenuItem::new(format!("{} · {}%", state.model, state.battery), false, None);
        menu.append(&header)?;
        menu.append(&PredefinedMenuItem::separator())?;

        // muda has no radio item; check items with manual exclusivity instead.
        let profiles: Vec<CheckMenuItem> = (0..3)
            .map(|i| {
                CheckMenuItem::with_id(
                    format!("profile-{i}"),
                    format!("Profile {}", i + 1),
                    true,
                    i == state.profile,
                    None,
                )
            })
            .collect();
        for item in &profiles {
            menu.append(item)?;
        }
        menu.append(&PredefinedMenuItem::separator())?;

        let stages: Vec<CheckMenuItem> = state
            .stages
            .iter()
            .enumerate()
            .map(|(i, dpi)| {
                CheckMenuItem::with_id(
                    format!("stage-{i}"),
                    format!("{dpi} DPI"),
                    true,
                    i == state.stage,
                    None,
                )
            })
            .collect();
        for item in &stages {
            menu.append(item)?;
        }
        menu.append(&PredefinedMenuItem::separator())?;

        let open = MenuItem::with_id("open", "Open lamzuctl…", true, None);
        let quit = MenuItem::with_id("quit", "Quit", true, None);
        menu.append(&open)?;
        menu.append(&quit)?;

        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(state.tooltip());
        // Template image = macOS menu-bar convention (macOS-only API).
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon::mouse_glyph()?);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon::mouse_glyph()?);
        let icon = builder.build()?;

        Ok(Self {
            state,
            icon,
            profiles,
            stages,
            open_id: open.into_id(),
            quit_id: quit.into_id(),
        })
    }

    fn handle(&mut self, event: &MenuEvent) -> Flow {
        let id = event.id.as_ref();
        if event.id == self.quit_id {
            return Flow::Quit;
        }
        if event.id == self.open_id {
            open_app();
        } else if let Some(i) = id.strip_prefix("profile-").and_then(|s| s.parse().ok()) {
            self.state.profile = i;
        } else if let Some(i) = id.strip_prefix("stage-").and_then(|s| s.parse().ok()) {
            self.state.stage = i;
        }
        self.sync();
        Flow::Continue
    }

    /// Re-apply state to the menu (radio exclusivity) and tooltip.
    fn sync(&self) {
        for (i, item) in self.profiles.iter().enumerate() {
            item.set_checked(i == self.state.profile);
        }
        for (i, item) in self.stages.iter().enumerate() {
            item.set_checked(i == self.state.stage);
        }
        if let Err(e) = self.icon.set_tooltip(Some(self.state.tooltip())) {
            eprintln!("lamzud: tooltip: {e}");
        }
    }
}

/// "Open lamzuctl…": spawn the GUI binary that sits next to this one.
fn open_app() {
    let exe = std::env::current_exe().ok().and_then(|p| {
        p.parent()
            .map(|d| d.join(format!("lamzu-app{}", std::env::consts::EXE_SUFFIX)))
    });
    match exe {
        Some(path) => {
            if let Err(e) = Command::new(&path).spawn() {
                eprintln!("lamzud: could not start {}: {e}", path.display());
            }
        }
        None => eprintln!("lamzud: cannot locate own executable"),
    }
}

fn main() {
    // Held for the whole process lifetime; released by the OS on exit/crash.
    let _instance = match instance::acquire() {
        Ok(lock) => lock,
        Err(instance::AcquireError::AlreadyRunning(path)) => {
            eprintln!("lamzud is already running (lock held: {}).", path.display());
            std::process::exit(1);
        }
        Err(instance::AcquireError::Io(e)) => {
            eprintln!("lamzud: cannot create instance lock: {e}");
            std::process::exit(1);
        }
    };

    win_dark_menu::follow_system_theme();
    let mut tray = match Tray::new() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("lamzud: cannot create tray icon: {e}");
            std::process::exit(1);
        }
    };

    run_loop(&mut tray);
}

#[cfg(windows)]
fn run_loop(tray: &mut Tray) {
    // tray-icon queues menu events from its window procedure into a channel;
    // drain it after each dispatched message.
    win32::pump(|| {
        if win_dark_menu::take_theme_change() {
            let _ = tray.icon.set_icon(icon::mouse_glyph().ok());
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Flow::Quit = tray.handle(&event) {
                return false;
            }
        }
        true
    });
}

#[cfg(not(windows))]
fn run_loop(tray: &mut Tray) {
    // KSNI (Linux) delivers events from its own thread. NOTE: on macOS this
    // loop is not sufficient — see the crate docs.
    while let Ok(event) = MenuEvent::receiver().recv() {
        if let Flow::Quit = tray.handle(&event) {
            break;
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, TranslateMessage,
    };

    /// Run the thread's message loop until `after_each` returns false or the
    /// queue receives WM_QUIT.
    pub fn pump(mut after_each: impl FnMut() -> bool) {
        // SAFETY: MSG is plain old data; zeroed is a valid initial value.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            // SAFETY: `msg` is a valid out-pointer; a null hwnd means "any
            // window on this thread". Returns 0 on WM_QUIT, -1 on error.
            let r = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if r <= 0 {
                break;
            }
            // SAFETY: `msg` was just filled in by GetMessageW.
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !after_each() {
                break;
            }
        }
    }
}
