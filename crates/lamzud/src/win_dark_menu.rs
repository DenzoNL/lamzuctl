//! Make the tray context menu follow the Windows light/dark theme (SPEC Â§14.1).
//!
//! Win32 popup menus (which muda creates and tray-icon shows with
//! `TrackPopupMenu`) are always drawn light unless the process opts in through
//! undocumented uxtheme exports. muda's own `MenuTheme` only themes window
//! *menu bars*, not context menus, so we do it here:
//!
//! - `SetPreferredAppMode` (uxtheme ordinal 135, Windows 10 1903 / build 18362+)
//!   with `ForceDark` or `ForceLight`, chosen from the `AppsUseLightTheme`
//!   registry value. Forcing (rather than `AllowDark`) means we don't need
//!   `AllowDarkModeForWindow` (#133) on tray-icon's hidden window, whose HWND
//!   we don't own.
//! - `FlushMenuThemes` (ordinal 136) so already-cached menu themes are redrawn.
//!
//! This is the technique used by Notepad++, Windows Terminal, Explorer-style
//! apps and the win32-darkmode reference (ysc3839). Everything fails safe: the
//! exports are loaded by ordinal only on build >= 18362, and any failure makes
//! the call a no-op (the menu simply stays light).
//!
//! Theme switches while running: WM_SETTINGCHANGE("ImmersiveColorSet") is
//! broadcast to top-level windows only, so this module creates one hidden
//! top-level window on the calling thread. Its window procedure re-applies the
//! menu mode and raises a flag that the agent polls with [`take_theme_change`]
//! to swap the tray glyph (`SystemUsesLightTheme`).
//!
//! On non-Windows targets every function is a no-op.

pub use imp::{follow_system_theme, system_uses_light_theme, take_theme_change};

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, PostMessageW, RegisterClassW, WM_APP, WM_SETTINGCHANGE,
        WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };

    /// `PreferredAppMode` values accepted by uxtheme #135.
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;
    /// Windows 10 1903, the first build where ordinal 135 is `SetPreferredAppMode`
    /// (on 1809 the same ordinal was `AllowDarkModeForApp(BOOL)`).
    const MIN_BUILD: u32 = 18362;

    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    /// What GetProcAddress returns (`FARPROC` without the Option).
    type RawProc = unsafe extern "system" fn() -> isize;
    type RtlGetVersion = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;

    struct UxTheme {
        set_preferred_app_mode: SetPreferredAppMode,
        flush_menu_themes: FlushMenuThemes,
    }

    static UXTHEME: OnceLock<Option<UxTheme>> = OnceLock::new();
    static CHANGED: AtomicBool = AtomicBool::new(false);
    static STARTED: AtomicBool = AtomicBool::new(false);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// The real OS build number (`GetVersionExW` lies without a manifest).
    fn os_build() -> Option<u32> {
        let ntdll = wide("ntdll.dll");
        // SAFETY: valid NUL-terminated wide string; ntdll is always loaded.
        let module = unsafe { GetModuleHandleW(ntdll.as_ptr()) };
        if module.is_null() {
            return None;
        }
        // SAFETY: valid module handle and NUL-terminated ANSI name.
        let proc = unsafe { GetProcAddress(module, c"RtlGetVersion".as_ptr().cast()) }?;
        // SAFETY: RtlGetVersion has this documented signature.
        let rtl_get_version: RtlGetVersion = unsafe { std::mem::transmute(proc) };
        // SAFETY: OSVERSIONINFOW is plain old data.
        let mut info: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
        info.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        // SAFETY: `info` is a valid, correctly sized out-parameter.
        let status = unsafe { rtl_get_version(&mut info) };
        (status == 0).then_some(info.dwBuildNumber)
    }

    fn load_uxtheme() -> Option<UxTheme> {
        if os_build()? < MIN_BUILD {
            return None;
        }
        let name = wide("uxtheme.dll");
        // SAFETY: valid wide string; restricted to System32 to avoid DLL planting.
        let module = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return None;
        }
        // Ordinal lookup: MAKEINTRESOURCEA(n) is the integer smuggled in a pointer.
        // SAFETY: `module` is valid (never freed; uxtheme stays loaded for the
        // process lifetime anyway), and ordinal pointers are accepted by GetProcAddress.
        let p135 = unsafe { GetProcAddress(module, 135usize as *const u8) }?;
        // SAFETY: as above.
        let p136 = unsafe { GetProcAddress(module, 136usize as *const u8) }?;
        // SAFETY: on build >= 18362 these ordinals are SetPreferredAppMode(int)->int
        // and FlushMenuThemes(void), the signatures used by Windows Terminal,
        // Notepad++ and win32-darkmode.
        unsafe {
            Some(UxTheme {
                set_preferred_app_mode: std::mem::transmute::<RawProc, SetPreferredAppMode>(p135),
                flush_menu_themes: std::mem::transmute::<RawProc, FlushMenuThemes>(p136),
            })
        }
    }

    /// Read a DWORD under HKCU\...\Themes\Personalize; `None` if absent.
    fn personalize_dword(value: &str) -> Option<u32> {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = wide(value);
        let mut data: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: valid NUL-terminated strings, a 4-byte buffer and its size.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast::<c_void>(),
                &mut size,
            )
        };
        (status == ERROR_SUCCESS).then_some(data)
    }

    fn apps_use_light_theme() -> bool {
        personalize_dword("AppsUseLightTheme").is_none_or(|v| v != 0)
    }

    /// Whether the taskbar / notification area is light (`SystemUsesLightTheme`).
    /// Defaults to dark (the Windows 11 taskbar default) if the value is absent.
    pub fn system_uses_light_theme() -> bool {
        personalize_dword("SystemUsesLightTheme").is_some_and(|v| v != 0)
    }

    fn apply_menu_mode() {
        let Some(ux) = UXTHEME.get_or_init(load_uxtheme) else {
            return;
        };
        let mode = if apps_use_light_theme() {
            FORCE_LIGHT
        } else {
            FORCE_DARK
        };
        // SAFETY: function pointers resolved and validated in `load_uxtheme`.
        unsafe {
            (ux.set_preferred_app_mode)(mode);
            (ux.flush_menu_themes)();
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_SETTINGCHANGE && lparam != 0 && is_color_set(lparam as *const u16) {
            apply_menu_mode();
            CHANGED.store(true, Ordering::Relaxed);
            // WM_SETTINGCHANGE is a sent message, so GetMessageW doesn't return
            // for it; post a no-op so the agent's loop wakes and polls the flag.
            // SAFETY: `hwnd` is our live window.
            unsafe { PostMessageW(hwnd, WM_APP, 0, 0) };
        }
        // SAFETY: forwarding the original arguments to the default procedure.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// Compare a NUL-terminated wide string with "ImmersiveColorSet".
    fn is_color_set(p: *const u16) -> bool {
        let want = wide("ImmersiveColorSet");
        for (i, &w) in want.iter().enumerate() {
            // SAFETY: for WM_SETTINGCHANGE a non-null lParam points to a
            // NUL-terminated string; we stop at its NUL or at the first mismatch.
            let c = unsafe { *p.add(i) };
            if c != w {
                return false;
            }
        }
        true
    }

    /// Create the hidden top-level window that receives theme broadcasts.
    fn create_listener() {
        let class = wide("lamzud-theme-listener");
        // SAFETY: a null module name returns this executable's handle.
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: class.as_ptr(),
            // SAFETY: remaining WNDCLASSW fields are nullable handles/ints.
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: `wc` is fully initialised and `class` outlives the call.
        if unsafe { RegisterClassW(&wc) } == 0 {
            return;
        }
        // A real (never shown) top-level window, not HWND_MESSAGE: message-only
        // windows don't receive broadcasts. It lives until the process exits.
        // SAFETY: registered class, null parent/menu/param are allowed.
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
    }

    /// Make popup menus follow the system theme, now and on later theme
    /// switches. Call once, on the thread that runs the message loop, before
    /// the tray menu is created. Never fails; on unsupported systems it is a no-op.
    pub fn follow_system_theme() {
        if STARTED.swap(true, Ordering::Relaxed) {
            return;
        }
        apply_menu_mode();
        create_listener();
    }

    /// True once after each light/dark switch since the last call.
    pub fn take_theme_change() -> bool {
        CHANGED.swap(false, Ordering::Relaxed)
    }
}

#[cfg(not(windows))]
mod imp {
    /// No-op: only Win32 menus need opting in to dark mode.
    pub fn follow_system_theme() {}

    /// Not tracked off Windows. Only the Windows loop polls it.
    #[allow(dead_code)]
    pub fn take_theme_change() -> bool {
        false
    }

    /// Off Windows the glyph is either a template image (macOS) or white (KSNI).
    pub fn system_uses_light_theme() -> bool {
        false
    }
}
