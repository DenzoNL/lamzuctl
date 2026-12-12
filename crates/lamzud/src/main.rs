//! lamzud — the lamzuctl background agent (SPEC §4.2, §9).
//!
//! Owns the mouse (device worker + event thread), serves IPC clients and
//! shows the tray icon. See the library docs for the thread layout.
//!
//! ```text
//! lamzud [--mock] [--verbose]
//!   --mock     serve a simulated Maya X instead of real hardware
//!   --verbose  also log to stderr, at debug level
//! ```
//!
//! `LAMZU_IPC_ENDPOINT` overrides the pipe/socket (and the instance lock is
//! then per endpoint, so a development agent can run next to the real one).
//!
//! `--mock` scenarios for UI work (environment variables):
//! - `LAMZU_MOCK_WRITE_DELAY_MS=n`: every write command takes n ms.
//! - `LAMZU_MOCK_REJECT_WRITES=1`: writes are acknowledged but not stored,
//!   so every `set` fails its read-back (`not_applied`).
//! - `LAMZU_MOCK_SLEEP_AFTER_S=n`: the mouse falls asleep after n seconds.
//! - `LAMZU_MOCK_ABSENT=1`: no device is present.
//! - `LAMZU_MOCK_QUIET=1`: no timed battery/DPI-button events.
//!
//! Event loop per platform:
//! - Windows: a bare Win32 `GetMessageW` pump on the main thread (see
//!   [`win32`]). tray-icon's hidden window lives on this thread; agent state
//!   changes wake the loop with a thread message.
//! - Linux: tray-icon's `ksni` backend runs its own worker thread, so the
//!   main thread blocks on a channel fed by menu events and state changes.
//! - macOS (not built yet): tray-icon needs an `NSApplication` run loop on
//!   the main thread, e.g. `objc2-app-kit`'s
//!   `NSApplication::sharedApplication(mtm).run()` with the activation policy
//!   set to `Accessory` (no Dock icon), quitting via `NSApp.stop`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_window;
mod icon;
mod instance;
mod logging;
mod tray;
mod win_dark_menu;

use std::process::Command;
use std::time::Duration;

use lamzud::{Agent, Timings};
use tray_icon::menu::MenuEvent;
#[cfg(windows)]
use tray_icon::{MouseButton, TrayIconEvent};

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Args {
    mock: bool,
    verbose: bool,
}

fn parse_args() -> Args {
    let mut args = Args {
        mock: false,
        verbose: false,
    };
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--mock" => args.mock = true,
            "--verbose" | "-v" => args.verbose = true,
            "--version" | "-V" => {
                println!("lamzud {VERSION}");
                std::process::exit(0);
            }
            "--help" | "-h" => {
                println!(
                    "lamzud {VERSION}: lamzuctl background agent\n\n\
                     Usage: lamzud [--mock] [--verbose]\n\n  \
                     --mock     serve a simulated Maya X instead of real hardware\n  \
                     --verbose  also log to stderr, at debug level\n\n\
                     LAMZU_IPC_ENDPOINT overrides the IPC pipe/socket."
                );
                std::process::exit(0);
            }
            other => {
                eprintln!("lamzud: unknown argument '{other}' (try --help)");
                std::process::exit(2);
            }
        }
    }
    args
}

fn fail(msg: String) -> ! {
    log::error!("{msg}");
    eprintln!("lamzud: {msg}");
    std::process::exit(1);
}

fn main() {
    let args = parse_args();
    let log_path = logging::init(args.verbose);
    log::info!(
        "lamzud {VERSION} starting (pid {}, log {})",
        std::process::id(),
        log_path.display()
    );

    let endpoint = match lamzu_ipc::endpoint::endpoint() {
        Ok(e) => e,
        Err(e) => fail(format!("cannot determine IPC endpoint: {e}")),
    };
    let lock_name = match std::env::var_os(lamzu_ipc::endpoint::ENDPOINT_ENV) {
        Some(_) => format!("lamzud-{}.lock", instance::sanitize(&endpoint)),
        None => "lamzud.lock".to_string(),
    };

    // Held for the whole process lifetime; released by the OS on exit/crash.
    let _instance = match instance::acquire(&lock_name) {
        Ok(lock) => lock,
        Err(instance::AcquireError::AlreadyRunning(path)) => {
            fail(format!("already running (lock held: {})", path.display()))
        }
        Err(instance::AcquireError::Io(e)) => fail(format!("cannot create instance lock: {e}")),
    };

    let agent = if args.mock {
        start_mock(&endpoint)
    } else {
        Agent::start(lamzud::HidBackend, &endpoint, VERSION, Timings::default())
    };
    let agent = match agent {
        Ok(a) => a,
        Err(e) => fail(format!("cannot listen on {endpoint}: {e}")),
    };

    run_tray(&agent);
    // Tray "Quit" has already announced it; this covers a WM_QUIT or a
    // failed tray loop, so clients never restart an agent that meant to go.
    agent.hub().begin_shutdown(lamzu_ipc::shutdown_reason::TRAY);
    log::info!("quitting");
    agent.shutdown();
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

/// Serve a simulated mouse that also produces events on a timer: battery
/// drain every 20 s and a DPI button press every 30 s. See the crate docs
/// for the `LAMZU_MOCK_*` scenario variables.
fn start_mock(endpoint: &str) -> std::io::Result<Agent> {
    let mouse = lamzu_core::fake::FakeMouse::new();
    if let Some(ms) = env_u64("LAMZU_MOCK_WRITE_DELAY_MS") {
        mouse.set_write_delay(Duration::from_millis(ms));
    }
    mouse.set_reject_writes(env_flag("LAMZU_MOCK_REJECT_WRITES"));
    if env_flag("LAMZU_MOCK_ABSENT") {
        mouse.unplug();
    }
    if let Some(s) = env_u64("LAMZU_MOCK_SLEEP_AFTER_S") {
        let sleeper = mouse.clone();
        std::thread::Builder::new()
            .name("lamzud-mock-sleep".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(s));
                sleeper.set_asleep(true);
            })?;
    }
    // Quiet: no event timer thread at all, so `--mock` idles like the real
    // agent (footprint measurements).
    if !env_flag("LAMZU_MOCK_QUIET") {
        let driver = mouse.clone();
        std::thread::Builder::new()
            .name("lamzud-mock".into())
            .spawn(move || {
                let mut tick = 0u64;
                loop {
                    std::thread::sleep(Duration::from_secs(10));
                    tick += 1;
                    if driver.is_asleep() {
                        continue;
                    }
                    if tick.is_multiple_of(2) {
                        let level = driver.battery();
                        let next = if level <= 5 { 100 } else { level - 1 };
                        driver.set_battery(next, false);
                    }
                    if tick.is_multiple_of(3) {
                        driver.press_dpi_button();
                    }
                }
            })?;
    }
    log::info!("serving a simulated Maya X (--mock)");
    Agent::start(
        lamzud::FakeBackend::new(mouse),
        endpoint,
        VERSION,
        Timings::default(),
    )
}

/// Tray double-click (Windows) or "Open lamzuctl…": bring the running app
/// to the front, or start the GUI binary that sits next to this one.
fn open_app() {
    let exe = std::env::current_exe().ok().and_then(|p| {
        p.parent()
            .map(|d| d.join(format!("lamzu-app{}", std::env::consts::EXE_SUFFIX)))
    });
    match exe {
        Some(path) => {
            if app_window::activate(&path) {
                return;
            }
            if let Err(e) = Command::new(&path).spawn() {
                log::error!("could not start {}: {e}", path.display());
            }
        }
        None => log::error!("cannot locate own executable"),
    }
}

fn current_view(agent: &Agent) -> tray::View {
    let hub = agent.hub();
    tray::view(hub.snapshot().as_ref(), &hub.devices())
}

/// This executable, for the "Start at login" Run value.
fn own_exe() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok()
}

/// Whether the Run value starts this executable.
fn autostart_enabled() -> bool {
    own_exe().is_some_and(|exe| lamzud::autostart::is_enabled(lamzud::autostart::VALUE_NAME, &exe))
}

fn set_autostart(enabled: bool) {
    let Some(exe) = own_exe() else {
        log::error!("cannot locate own executable");
        return;
    };
    match lamzud::autostart::set_enabled(lamzud::autostart::VALUE_NAME, &exe, enabled) {
        Ok(()) => log::info!(
            "start at login {} ({})",
            if enabled { "on" } else { "off" },
            exe.display()
        ),
        Err(e) => log::error!("cannot change start at login: {e}"),
    }
}

/// Handle a menu click. Returns false to quit.
fn on_menu(agent: &Agent, tray: &mut tray::Tray, event: &MenuEvent) -> bool {
    match tray.handle(event) {
        tray::Action::Quit => {
            // Tell clients first, so the app doesn't start the agent again.
            agent.hub().begin_shutdown(lamzu_ipc::shutdown_reason::TRAY);
            return false;
        }
        tray::Action::Open => open_app(),
        tray::Action::Set(change) => agent.set(None, change),
        tray::Action::ToggleAutostart => {
            set_autostart(!autostart_enabled());
            tray.set_autostart(autostart_enabled());
        }
        tray::Action::None => {}
    }
    true
}

#[cfg(windows)]
fn run_tray(agent: &Agent) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    // Dark/light context menu following the system theme; set before the
    // menu is created.
    win_dark_menu::follow_system_theme();
    let mut tray = match tray::Tray::new(&current_view(agent), autostart_enabled()) {
        Ok(t) => t,
        Err(e) => fail(format!("cannot create tray icon: {e}")),
    };

    // State changes arrive on the device worker's thread: flag them and
    // wake this thread's message loop.
    let dirty = Arc::new(AtomicBool::new(true));
    let flag = dirty.clone();
    let thread = win32::current_thread();
    agent.hub().watch(move || {
        flag.store(true, Ordering::Release);
        win32::wake(thread);
    });

    // tray-icon queues menu events from its window procedure into a channel;
    // drain it after each dispatched message.
    win32::pump(|| {
        if win_dark_menu::take_theme_change() {
            let _ = tray.icon.set_icon(icon::mouse_glyph().ok());
        }
        if agent.hub().shutdown_requested() {
            // `agent.shutdown` from a client.
            return false;
        }
        if dirty.swap(false, Ordering::AcqRel) {
            tray.show(&current_view(agent));
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if !on_menu(agent, &mut tray, &event) {
                return false;
            }
        }
        // Icon events (clicks, hovers) queue up too; only a left double
        // click means something.
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                open_app();
            }
        }
        true
    });
}

#[cfg(not(windows))]
fn run_tray(agent: &Agent) {
    use std::sync::mpsc;

    enum Msg {
        Menu(MenuEvent),
        Changed,
    }
    // Without a D-Bus session bus (a bare TTY, a CI runner) there is no
    // tray, but the agent is still useful to the CLI and the app: keep
    // serving and quit on a signal instead.
    let mut tray = match tray::Tray::new(&current_view(agent), autostart_enabled()) {
        Ok(t) => Some(t),
        Err(e) => {
            log::warn!("no tray icon, running without one: {e}");
            None
        }
    };
    let (tx, rx) = mpsc::channel();
    let menu_tx = std::sync::Mutex::new(tx.clone());
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e| {
        let _ = menu_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Msg::Menu(e));
    })));
    let changed_tx = std::sync::Mutex::new(tx);
    agent.hub().watch(move || {
        let _ = changed_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Msg::Changed);
    });
    // NOTE: on macOS this loop is not sufficient — see the crate docs.
    while let Ok(msg) = rx.recv() {
        if agent.hub().shutdown_requested() {
            break;
        }
        let Some(tray) = tray.as_mut() else {
            continue;
        };
        match msg {
            Msg::Changed => tray.show(&current_view(agent)),
            Msg::Menu(event) => {
                if !on_menu(agent, tray, &event) {
                    break;
                }
            }
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, TranslateMessage, WM_APP,
    };

    /// ID of the calling thread, for [`wake`].
    pub fn current_thread() -> u32 {
        // SAFETY: no preconditions.
        unsafe { GetCurrentThreadId() }
    }

    /// Wake `thread`'s message loop (from any thread).
    pub fn wake(thread: u32) {
        // SAFETY: posting a message with no pointers in it; failure (queue
        // gone at shutdown) is harmless.
        unsafe { PostThreadMessageW(thread, WM_APP, 0, 0) };
    }

    /// Run the thread's message loop until `after_each` returns false or the
    /// queue receives WM_QUIT.
    pub fn pump(mut after_each: impl FnMut() -> bool) {
        if !after_each() {
            return;
        }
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
