//! Bring a running app window to the front (tray double-click), so the
//! tray never starts a second `lamzu-app`.
//!
//! The app is found by its executable path: the first visible, unowned
//! top-level window whose process runs exactly `exe`.

use std::path::Path;

/// Activate a window of a process running `exe`. Returns false when there
/// is none (the caller then starts the app).
#[cfg(windows)]
pub fn activate(exe: &Path) -> bool {
    imp::find(exe).is_some_and(imp::bring_to_front)
}

#[cfg(not(windows))]
pub fn activate(_exe: &Path) -> bool {
    false
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, TRUE};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    use windows_sys::core::BOOL;

    struct Search {
        exe: PathBuf,
        found: Option<HWND>,
    }

    fn image_path(pid: u32) -> Option<PathBuf> {
        // SAFETY: plain call; a null handle means "no access / gone".
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` UTF-16 units; `process` is valid.
        let ok = unsafe {
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
        };
        // SAFETY: `process` was opened above.
        unsafe { CloseHandle(process) };
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }

    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Search` passed to EnumWindows, alive
        // for the whole enumeration.
        let search = unsafe { &mut *(data as *mut Search) };
        // SAFETY: `hwnd` comes from EnumWindows.
        let candidate =
            unsafe { IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() };
        if !candidate {
            return TRUE;
        }
        let mut pid = 0u32;
        // SAFETY: valid hwnd and out-pointer.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let same = image_path(pid).is_some_and(|p| {
            p.to_string_lossy()
                .eq_ignore_ascii_case(&search.exe.to_string_lossy())
        });
        if same {
            search.found = Some(hwnd);
            return 0; // stop
        }
        TRUE
    }

    pub fn find(exe: &Path) -> Option<HWND> {
        let mut search = Search {
            exe: exe.to_path_buf(),
            found: None,
        };
        // SAFETY: `visit` only uses `search` during this call.
        unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
        search.found
    }

    pub fn bring_to_front(hwnd: HWND) -> bool {
        // SAFETY: `hwnd` was a live window a moment ago; these calls fail
        // harmlessly if it is gone. The tray click gives this process the
        // right to set the foreground window.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
        true
    }
}
