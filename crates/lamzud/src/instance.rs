//! Single-instance enforcement (SPEC §4.4): an exclusive lock on a lock file,
//! held for the whole process lifetime. The OS releases it when the process
//! exits or crashes, so a stale file never blocks a restart, and the presence
//! of the file alone is never treated as proof the agent is alive.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::PathBuf;

pub enum AcquireError {
    AlreadyRunning(PathBuf),
    Io(io::Error),
}

/// Per-user runtime directory for the lock file.
fn lock_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("lamzuctl"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches/lamzuctl"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    base.unwrap_or_else(std::env::temp_dir)
}

/// Take the instance lock. The returned file must be kept alive.
pub fn acquire() -> Result<File, AcquireError> {
    let dir = lock_dir();
    std::fs::create_dir_all(&dir).map_err(AcquireError::Io)?;
    let path = dir.join("lamzud.lock");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(AcquireError::Io)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(AcquireError::AlreadyRunning(path)),
        Err(TryLockError::Error(e)) => Err(AcquireError::Io(e)),
    }
}
