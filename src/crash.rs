//! Crash reports in %LOCALAPPDATA%\vdkeys\crash-*.txt.
//!
//! Three cases are covered: a Rust panic, a native exception (e.g. an access
//! violation inside a COM call) and a run that ended without a clean exit and
//! without either of the two (killed, power loss, a crash Windows swallowed).
//! The last one is detected on the next start via the `running` marker file.

use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::core::{PCWSTR, w};

use crate::error;

/// Older reports beyond this number are deleted.
const KEEP_REPORTS: usize = 10;
/// Log lines copied into a report.
const LOG_TAIL: usize = 40;

/// %LOCALAPPDATA%\vdkeys, the folder of the log and the reports.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("vdkeys"))
}

fn marker() -> Option<PathBuf> {
    dir().map(|d| d.join("running"))
}

/// Installs the panic hook and the native exception filter.
pub fn install() {
    std::panic::set_hook(Box::new(|p| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        error!("Panic in thread {name}: {p}");
        let backtrace = std::backtrace::Backtrace::force_capture();
        write_report(&format!("Panic in thread \"{name}\":\n{p}\n\nBacktrace:\n{backtrace}"));
    }));
    unsafe { SetUnhandledExceptionFilter(Some(on_exception)) };
}

unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    let (code, address) = unsafe {
        match info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            Some(r) => (r.ExceptionCode.0 as u32, r.ExceptionAddress as usize),
            None => (0, 0),
        }
    };
    let base = unsafe { GetModuleHandleW(None) }.map(|m| m.0 as usize).unwrap_or(0);
    let location = if base != 0 && address >= base && address - base < 0x0100_0000 {
        format!("vdkeys.exe+0x{:x}", address - base)
    } else {
        format!("0x{address:x} (outside vdkeys.exe, e.g. in a Windows DLL)")
    };
    error!("Native exception 0x{code:08x} at {location}");
    write_report(&format!("Native exception 0x{code:08x} at {location}"));
    // EXCEPTION_CONTINUE_SEARCH: let Windows Error Reporting handle it as usual.
    0
}

/// Call at startup: reports a previous run that vanished without a clean
/// exit, then marks this run as running. Returns a message for the user if
/// the previous run ended unexpectedly.
pub fn check_previous_run() -> Option<String> {
    let marker = marker()?;
    let mut message = None;
    if let Ok(previous) = fs::read_to_string(&marker) {
        let started = fs::metadata(&marker).and_then(|m| m.modified()).ok();
        let reported = latest_report().filter(|(_, t)| started.is_none_or(|s| *t >= s));
        let name = match reported {
            Some((path, _)) => path.file_name().map(|n| n.to_string_lossy().into_owned()),
            None => write_report(&format!(
                "The previous run ({}) ended without a clean exit and without an error.\n\
                 Possible causes: the process was killed (Task Manager, a closing terminal, an \
                 installer), power loss, or a crash that Windows didn't report.",
                previous.trim()
            ))
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
        };
        error!("Previous run ended unexpectedly ({})", previous.trim());
        message = Some(match name {
            Some(n) => format!(
                "vdkeys stopped unexpectedly last time. Crash report: {n} (tray menu → Open log folder)"
            ),
            None => "vdkeys stopped unexpectedly last time.".to_string(),
        });
    }
    let _ =
        fs::write(&marker, format!("pid {}, started {}", unsafe { GetCurrentProcessId() }, timestamp(" ")));
    message
}

/// Call on a clean exit (also on Windows shutdown/sign-out).
pub fn clean_exit() {
    if let Some(marker) = marker() {
        let _ = fs::remove_file(marker);
    }
}

/// Writes a report with version, Windows build and the end of the log.
fn write_report(what: &str) -> Option<PathBuf> {
    let dir = dir()?;
    let _ = fs::create_dir_all(&dir);
    // Milliseconds keep two reports in the same second (e.g. a vanished
    // previous run and a crash right at startup) apart.
    let ms = unsafe { GetLocalTime() }.wMilliseconds;
    let path = dir.join(format!("crash-{}-{ms:03}.txt", timestamp("-")));
    let log_tail = fs::read_to_string(dir.join("vdkeys.log"))
        .map(|log| {
            let lines: Vec<&str> = log.lines().collect();
            lines[lines.len().saturating_sub(LOG_TAIL)..].join("\n")
        })
        .unwrap_or_default();
    let text = format!(
        "vdkeys crash report\n\
         Time:    {}\n\
         Version: {}\n\
         Windows: build {}\n\n\
         {what}\n\n\
         Last {LOG_TAIL} log lines:\n{log_tail}\n\n\
         Please attach this file to an issue: https://github.com/GordonMohrin/vdkeys/issues\n",
        timestamp(" "),
        env!("CARGO_PKG_VERSION"),
        windows_build(),
    );
    fs::write(&path, text).ok()?;
    prune(&dir);
    Some(path)
}

fn reports(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut list: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("crash-") && n.ends_with(".txt")
        })
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
        .collect();
    list.sort_by_key(|(_, t)| *t);
    list
}

fn latest_report() -> Option<(PathBuf, SystemTime)> {
    reports(&dir()?).pop()
}

fn prune(dir: &Path) {
    let list = reports(dir);
    for (path, _) in &list[..list.len().saturating_sub(KEEP_REPORTS)] {
        let _ = fs::remove_file(path);
    }
}

/// Local time; `sep` between date and time ("-" for file names).
fn timestamp(sep: &str) -> String {
    let t = unsafe { GetLocalTime() };
    let colon = if sep == " " { ":" } else { "" };
    format!(
        "{:04}-{:02}-{:02}{sep}{:02}{colon}{:02}{colon}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// E.g. "26200.7171" from the registry (GetVersionEx lies without a manifest entry).
fn windows_build() -> String {
    const KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let mut buf = [0u16; 32];
    let mut size = size_of_val(&buf) as u32;
    let build = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("CurrentBuild"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if build != ERROR_SUCCESS {
        return "unknown".to_string();
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let mut s = String::from_utf16_lossy(&buf[..len]);
    let mut ubr = 0u32;
    let mut size = size_of::<u32>() as u32;
    let res = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("UBR"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut ubr as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if res == ERROR_SUCCESS {
        s.push_str(&format!(".{ubr}"));
    }
    s
}
