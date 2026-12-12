//! "Start at login" (SPEC §9, §14): a value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` holding the quoted
//! path of `lamzud.exe`. The installer writes the same value.
//!
//! Only Windows is implemented; elsewhere [`supported`] is false and the
//! tray hides the item.

use std::io;
use std::path::Path;

/// The Run value the agent and the installer use.
pub const VALUE_NAME: &str = "lamzuctl";

/// Whether this platform has a "Start at login" switch yet.
pub fn supported() -> bool {
    cfg!(windows)
}

/// The command line stored in the Run value for `exe`.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Whether a Run command line starts `exe`: the program part (quoted or
/// not, arguments ignored) names the same file, compared case-insensitively.
pub fn command_starts(command: &str, exe: &Path) -> bool {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        // Unquoted: up to the first ".exe" (ASCII lowercasing keeps byte
        // offsets).
        None => command
            .to_ascii_lowercase()
            .find(".exe")
            .map_or(command, |i| &command[..i + 4]),
    };
    program.eq_ignore_ascii_case(&exe.display().to_string())
}

/// Whether the Run value `name` exists and starts `exe`.
pub fn is_enabled(name: &str, exe: &Path) -> bool {
    imp::get(name).is_some_and(|cmd| command_starts(&cmd, exe))
}

/// Point the Run value `name` at `exe`, or remove it.
pub fn set_enabled(name: &str, exe: &Path, enabled: bool) -> io::Result<()> {
    if enabled {
        imp::set(name, &command_for(exe))
    } else {
        imp::delete(name)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::ffi::c_void;
    use std::io;

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn check(status: u32) -> io::Result<()> {
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(status as i32))
        }
    }

    pub fn get(name: &str) -> Option<String> {
        let (key, value) = (wide(RUN_KEY), wide(name));
        let mut size: u32 = 0;
        // SAFETY: valid NUL-terminated strings; a null buffer asks for the
        // size in bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `size` bytes; RegGetValueW NUL-terminates.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast::<c_void>(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    pub fn set(name: &str, data: &str) -> io::Result<()> {
        let (key, value, data) = (wide(RUN_KEY), wide(name), wide(data));
        // SAFETY: valid NUL-terminated strings; `data` is `len * 2` bytes
        // including its NUL, as REG_SZ requires.
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast::<c_void>(),
                (data.len() * 2) as u32,
            )
        })
    }

    pub fn delete(name: &str) -> io::Result<()> {
        let (key, value) = (wide(RUN_KEY), wide(name));
        // SAFETY: valid NUL-terminated strings.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(status)
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;

    pub fn get(_name: &str) -> Option<String> {
        None
    }

    pub fn set(_name: &str, _data: &str) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub fn delete(_name: &str) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn matches_quoted_and_bare_commands() {
        let exe = PathBuf::from(r"C:\Users\x\AppData\Local\Programs\lamzuctl\lamzud.exe");
        assert!(command_starts(&command_for(&exe), &exe));
        assert!(command_starts(
            r#""c:\users\X\AppData\Local\Programs\lamzuctl\LAMZUD.EXE" --verbose"#,
            &exe
        ));
        assert!(command_starts(
            r"C:\Users\x\AppData\Local\Programs\lamzuctl\lamzud.exe --verbose",
            &exe
        ));
        assert!(!command_starts(r#""C:\other\lamzud.exe""#, &exe));
        assert!(!command_starts("", &exe));
    }

    /// Writes and removes a test-only Run value (never [`VALUE_NAME`]).
    #[cfg(windows)]
    #[test]
    fn run_value_round_trip() {
        let name = format!("lamzuctl-test-{}", std::process::id());
        let exe = PathBuf::from(r"C:\nowhere\lamzud-test.exe");
        assert!(!is_enabled(&name, &exe));
        set_enabled(&name, &exe, true).unwrap();
        let on = is_enabled(&name, &exe);
        let stored = imp::get(&name);
        set_enabled(&name, &exe, false).unwrap();
        assert!(on, "stored {stored:?}");
        assert_eq!(stored.as_deref(), Some(r#""C:\nowhere\lamzud-test.exe""#));
        assert!(!is_enabled(&name, &exe));
        assert!(imp::get(&name).is_none());
        // Deleting a missing value is fine.
        set_enabled(&name, &exe, false).unwrap();
    }
}
