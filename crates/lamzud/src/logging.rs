//! File logging with simple rotation: `lamzud.log` up to 1 MB, then it is
//! renamed to `lamzud.log.1` (replacing the previous one), so at most 2 × 1
//! MB are kept. `--verbose` also logs to stderr, at debug level.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};

const MAX_BYTES: u64 = 1024 * 1024;

struct Logger {
    file: Mutex<Option<(File, u64)>>,
    path: PathBuf,
    stderr: bool,
    level: LevelFilter,
}

/// Per-user log directory.
pub fn log_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("lamzuctl"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Logs/lamzuctl"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|d| d.join("lamzuctl"));
    base.unwrap_or_else(std::env::temp_dir).join("logs")
}

fn open(path: &Path) -> Option<(File, u64)> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    Some((file, len))
}

/// Install the logger. Returns the log file path.
pub fn init(verbose: bool) -> PathBuf {
    let dir = log_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("lamzud.log");
    let logger = Logger {
        file: Mutex::new(open(&path)),
        path: path.clone(),
        stderr: verbose,
        level: if verbose {
            LevelFilter::Debug
        } else {
            LevelFilter::Info
        },
    };
    log::set_max_level(logger.level);
    let _ = log::set_boxed_logger(Box::new(logger));
    path
}

impl Logger {
    fn rotate(&self, slot: &mut Option<(File, u64)>) {
        *slot = None;
        let old = self.path.with_extension("log.1");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&self.path, &old);
        *slot = open(&self.path);
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level && metadata.target().starts_with("lamzu")
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let line = format!("{secs:.3} {:<5} {}\n", record.level(), record.args());
        if self.stderr {
            eprint!("{line}");
        }
        let mut slot = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|(_, len)| *len >= MAX_BYTES) {
            self.rotate(&mut slot);
        }
        if let Some((file, len)) = slot.as_mut()
            && file.write_all(line.as_bytes()).is_ok()
        {
            *len += line.len() as u64;
        }
    }

    fn flush(&self) {
        if let Some((file, _)) = self.file.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = file.flush();
        }
    }
}
