//! Developer tool: list visible windows with their desktop (1-based).
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
unsafe extern "system" fn collect(hwnd: HWND, l: LPARAM) -> BOOL {
    unsafe { let v = &mut *(l.0 as *mut Vec<HWND>); if IsWindowVisible(hwnd).as_bool() { v.push(hwnd); } }
    BOOL(1)
}
fn main() {
    let mut f: Vec<HWND> = Vec::new();
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut f as *mut _ as isize)); }
    for h in f {
        let Ok(d) = winvd::get_desktop_by_window(h) else { continue };
        let mut buf = [0u16; 200];
        let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
        println!("Desktop {} {:?}", d.get_index().map(|i| i + 1).unwrap_or(0), String::from_utf16_lossy(&buf[..n]));
    }
}
