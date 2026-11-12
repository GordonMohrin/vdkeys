//! Small rotating log file at %LOCALAPPDATA%\vdkeys\vdkeys.log.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

/// Above this size the file is moved to vdkeys.log.1.
const MAX_SIZE: u64 = 256 * 1024;

static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn init() {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(base).join("vdkeys");
    if fs::create_dir_all(&dir).is_ok() {
        *PATH.lock().unwrap_or_else(|p| p.into_inner()) = Some(dir.join("vdkeys.log"));
    }
}

pub fn write(level: &str, msg: &str) {
    // Hold the lock for the whole write so lines don't interleave.
    let guard = PATH.lock().unwrap_or_else(|p| p.into_inner());
    let Some(path) = guard.as_ref() else { return };
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_SIZE) {
        let _ = fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let t = unsafe { GetLocalTime() };
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {level} {msg}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        );
    }
}

#[macro_export]
macro_rules! info {
    ($($a:tt)*) => { $crate::log::write("INFO ", &format!($($a)*)) };
}

#[macro_export]
macro_rules! error {
    ($($a:tt)*) => { $crate::log::write("ERROR", &format!($($a)*)) };
}
