//! Developer tool: move all visible windows from desktop A to desktop B (1-based).
//! `cargo run --example movewin -- 3 2`
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};

unsafe extern "system" fn collect(hwnd: HWND, l: LPARAM) -> BOOL {
    unsafe {
        let v = &mut *(l.0 as *mut Vec<HWND>);
        if IsWindowVisible(hwnd).as_bool() { v.push(hwnd); }
    }
    BOOL(1)
}

fn main() {
    let mut args = std::env::args().skip(1).map(|s| s.parse::<u32>().unwrap());
    let (from, to) = (args.next().unwrap_or(3) - 1, args.next().unwrap_or(2) - 1);
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut hwnds as *mut _ as isize)); }
    for h in hwnds {
        let Ok(d) = winvd::get_desktop_by_window(h) else { continue };
        if d.get_index().ok() != Some(from) { continue; }
        let mut buf = [0u16; 200];
        let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        let r = winvd::move_window_to_desktop(to, &h);
        println!("{:?} {title:?} -> {r:?}", h.0);
    }
    println!("switch: {:?}", winvd::switch_desktop(to));
}
