//! Cross-process serialization of HID transactions.
//!
//! Several lamzuctl processes (CLI invocations, the GUI, the Stream Deck
//! plugin, status-bar widgets polling the battery) may talk to the same
//! device at once. The device keeps a single feature-report response buffer,
//! so a read that lands between another process's send and receive picks up
//! that process's response — or zeroed garbage while a write is being
//! applied. An advisory file lock held around each send/receive round trip
//! serializes the transactions across processes.
//!
//! The lock is best-effort: if the lock file cannot be created (unwritable
//! directory, another user's file in a shared temp dir) we degrade to the
//! old unsynchronized behavior rather than refusing to run.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

/// How long to wait for another process to release the device.
///
/// A transaction holds the lock for tens of milliseconds, so hitting this
/// timeout means the holder is wedged (the OS releases the lock automatically
/// if the holder merely dies).
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// How often to re-attempt a contended lock.
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(10);

/// A cross-process lock for one physical device.
///
/// Created once per connection; locked once per HID transaction via
/// [`DeviceLock::transaction`].
pub(crate) struct DeviceLock {
    file: Option<File>,
}

impl DeviceLock {
    /// Create the lock for the device at `device_path`.
    ///
    /// Never fails: when the lock file cannot be opened the lock degrades to
    /// a no-op, since it is only advisory.
    pub(crate) fn for_device(device_path: &str) -> Self {
        Self {
            file: open_lock_file(device_path).ok(),
        }
    }

    /// Take the lock for the duration of the returned guard.
    ///
    /// Fails only when another process holds the lock for longer than
    /// [`LOCK_TIMEOUT`].
    pub(crate) fn transaction(&self) -> Result<TransactionGuard<'_>> {
        self.transaction_with_timeout(LOCK_TIMEOUT)
    }

    fn transaction_with_timeout(&self, timeout: Duration) -> Result<TransactionGuard<'_>> {
        let Some(file) = &self.file else {
            return Ok(TransactionGuard { file: None });
        };

        let deadline = Instant::now() + timeout;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(TransactionGuard { file: Some(file) }),
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(Error::LockTimeout);
                    }
                    std::thread::sleep(LOCK_RETRY_INTERVAL);
                }
                // Locking is not supported here (unusual filesystem):
                // degrade to unsynchronized access.
                Err(TryLockError::Error(_)) => return Ok(TransactionGuard { file: None }),
            }
        }
    }
}

/// Releases the lock when dropped.
pub(crate) struct TransactionGuard<'a> {
    file: Option<&'a File>,
}

impl Drop for TransactionGuard<'_> {
    fn drop(&mut self) {
        if let Some(file) = self.file {
            let _ = file.unlock();
        }
    }
}

/// Directory for lock files: the user's runtime dir where available,
/// otherwise the system temp dir.
fn lock_dir() -> PathBuf {
    #[cfg(unix)]
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return path;
        }
    }
    std::env::temp_dir()
}

/// 64-bit FNV-1a hash (stable across builds and platforms).
fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    bytes.iter().fold(OFFSET_BASIS, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(PRIME)
    })
}

fn open_lock_file(device_path: &str) -> std::io::Result<File> {
    // The name must be identical for every binary that may open the device
    // (CLI, plugin, future agent), whatever compiler built it. std's
    // DefaultHasher makes no such promise across Rust versions, so use a
    // fixed, documented hash.
    let name = format!("lamzuctl-{:016x}.lock", fnv1a_64(device_path.as_bytes()));

    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_dir().join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_reference_values() {
        // Published FNV-1a 64 test vectors.
        assert_eq!(fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a_64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn lock_and_release() {
        let lock = DeviceLock::for_device("/dev/test-lamzuctl-lock-release");
        {
            let _guard = lock.transaction().unwrap();
        }
        let _guard = lock.transaction().unwrap();
    }

    #[test]
    fn separate_handles_exclude_each_other() {
        // File locks belong to the open file handle (LockFileEx on Windows,
        // flock on Unix), not to the process: two handles on the same lock
        // file exclude each other even within one process, which is what
        // makes this test possible.
        let path = "/dev/test-lamzuctl-lock-exclusive";
        let first = DeviceLock::for_device(path);
        let second = DeviceLock::for_device(path);
        if first.file.is_none() {
            return; // lock dir not writable here; the lock is a no-op
        }

        let guard = first.transaction().unwrap();
        assert!(matches!(
            second.transaction_with_timeout(Duration::from_millis(50)),
            Err(Error::LockTimeout)
        ));
        drop(guard);
        let _guard = second.transaction().unwrap();
    }
}
