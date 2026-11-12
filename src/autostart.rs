//! Autostart via HKCU\Software\Microsoft\Windows\CurrentVersion\Run (no admin rights needed).
//!
//! If vdkeys is turned off in Windows Settings (Apps › Startup) or in Task
//! Manager, the Run entry stays; Windows records that under
//! Explorer\StartupApproved\Run instead. Both are taken into account.

use std::ffi::c_void;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const VALUE: PCWSTR = w!("vdkeys");

/// Launch command for this EXE, quoted because the path may contain spaces.
fn command() -> Option<String> {
    std::env::current_exe().ok().map(|p| format!("\"{}\"", p.display()))
}

/// On if the Run entry exists, points to exactly this EXE and Windows hasn't
/// disabled it.
pub fn is_enabled() -> bool {
    let (Some(cmd), Some(current)) = (command(), read()) else { return false };
    cmd.eq_ignore_ascii_case(&current) && !disabled_by_windows()
}

/// First byte of StartupApproved: even = enabled (02, 06), odd = disabled (01, 03).
fn disabled_by_windows() -> bool {
    let mut buf = [0u8; 12];
    let mut size = buf.len() as u32;
    let res = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED_KEY,
            VALUE,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    res == ERROR_SUCCESS && size > 0 && buf[0] & 1 == 1
}

fn read() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let res = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if res != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

pub fn set(enabled: bool) -> Result<(), String> {
    let res = if enabled {
        let cmd = command().ok_or("EXE path unknown")?;
        let wide: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE,
                REG_SZ.0,
                Some(wide.as_ptr() as *const c_void),
                (wide.len() * 2) as u32,
            )
        }
    } else {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) } {
            ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
            other => other,
        }
    };
    // Drop Windows' own disable flag: lifts it when enabling, removes it with the entry when disabling.
    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, VALUE) };
    if res == ERROR_SUCCESS { Ok(()) } else { Err(format!("Registry: {}", res.to_hresult().message())) }
}
