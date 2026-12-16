//! A tiny log file (parrot.log) so we can see which GPU was picked and how long
//! each step takes. Open it from the tray menu → "Open log".

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static LOG: OnceLock<(Mutex<File>, PathBuf)> = OnceLock::new();

pub fn init(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("parrot.log");
    // Keep the log small: start fresh if it grew past 1 MB.
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = LOG.set((Mutex::new(f), path));
    }
}

pub fn path() -> Option<PathBuf> {
    LOG.get().map(|(_, p)| p.clone())
}

pub fn write(msg: &str) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // HH:MM:SS in UTC is enough to line events up.
    let line = format!("[{:02}:{:02}:{:02}] {msg}\n", (secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    eprint!("{line}");
    if let Some((f, _)) = LOG.get() {
        if let Ok(mut f) = f.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[macro_export]
macro_rules! plog {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
