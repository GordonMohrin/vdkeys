//! Tray icon via Shell_NotifyIconW.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, FindWindowW, GetSystemMetrics, HICON, SM_CXSMICON, WM_APP,
};
use windows::core::w;

use crate::icon;

/// Tray → window: mouse/keyboard events on the icon.
pub const WM_APP_TRAY: u32 = WM_APP + 2;
const ID: u32 = 1;

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    /// Edge length `icon` is rendered at.
    size: i32,
    number: u32,
    tip: String,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Tray {
        let mut tray = Tray { hwnd, icon: HICON::default(), size: 0, number: 0, tip: "vdkeys".into() };
        tray.render();
        tray
    }

    /// Registers the icon (at startup and after `TaskbarCreated`).
    pub fn add(&self) -> bool {
        let mut nid = self.data();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &nid) };
        added
    }

    pub fn remove(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }

    pub fn set(&mut self, number: u32, name: &str) {
        self.tip = match (number, name.trim()) {
            (0, _) => "vdkeys".into(),
            (n, "") => format!("Desktop {n}"),
            (n, name) => format!("Desktop {n} – {name}"),
        };
        if number != self.number {
            self.number = number;
            self.render();
        }
        let _ = self.modify();
    }

    /// Redraws if the icon size has changed (DPI, monitor).
    pub fn rerender(&mut self) {
        if icon_size() != self.size {
            self.render();
            let _ = self.modify();
        }
    }

    pub fn balloon(&self, title: &str, text: &str) {
        let mut nid = self.data();
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_WARNING;
        copy_wstr(&mut nid.szInfoTitle, title);
        copy_wstr(&mut nid.szInfo, text);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    /// Updates icon and tooltip; `false` if the icon isn't registered.
    pub fn modify(&self) -> bool {
        let mut nid = self.data();
        nid.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool()
    }

    fn render(&mut self) {
        let text = if self.number == 0 { "?".to_string() } else { self.number.to_string() };
        let size = icon_size();
        if let Some(new) = icon::render(&text, size) {
            self.size = size;
            let old = std::mem::replace(&mut self.icon, new);
            if !old.is_invalid() {
                let _ = unsafe { DestroyIcon(old) };
            }
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            hIcon: self.icon,
            ..Default::default()
        };
        copy_wstr(&mut nid.szTip, &self.tip);
        nid
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if !self.icon.is_invalid() {
            let _ = unsafe { DestroyIcon(self.icon) };
        }
    }
}

/// Icon size for the DPI of the monitor that has the taskbar.
fn icon_size() -> i32 {
    unsafe {
        if let Ok(taskbar) = FindWindowW(w!("Shell_TrayWnd"), None) {
            let monitor = MonitorFromWindow(taskbar, MONITOR_DEFAULTTOPRIMARY);
            let (mut dpi_x, mut dpi_y) = (0, 0);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() {
                return GetSystemMetricsForDpi(SM_CXSMICON, dpi_x);
            }
        }
        GetSystemMetrics(SM_CXSMICON)
    }
}

/// Copies `s` null-terminated, truncated if needed, into a fixed UTF-16 buffer.
fn copy_wstr(dst: &mut [u16], s: &str) {
    let max = dst.len() - 1;
    let mut len = 0;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16()).take(max) {
        *d = c;
        len += 1;
    }
    dst[len] = 0;
}
