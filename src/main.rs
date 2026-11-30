#![windows_subsystem = "windows"]

mod autostart;
mod config;
mod crash;
mod hook;
mod hotkey;
mod icon;
mod log;
mod settings;
mod tray;
mod worker;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{NIN_SELECT, NINF_KEY, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    IsDialogMessageW, KillTimer, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW,
    PBT_APMRESUMEAUTOMATIC, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SW_SHOWNORMAL, SetForegroundWindow, SetMenuDefaultItem, SetTimer, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_ENDSESSION, WM_NULL, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WS_OVERLAPPED, WTS_SESSION_UNLOCK,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::config::Config;
use crate::tray::{Tray, WM_APP_TRAY};
use crate::worker::{Msg, STATUS, WM_APP_STATUS};

/// Tray icon selected via keyboard (Enter/Space); windows-rs doesn't define it.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

/// Second instance → running instance: open the settings.
const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 3;

const CMD_EXIT: usize = 1;
const CMD_SETTINGS: usize = 10;
const CMD_AUTOSTART: usize = 11;
const CMD_OPEN_CONFIG: usize = 12;
const CMD_RELOAD: usize = 13;
const CMD_OPEN_LOG_FOLDER: usize = 14;
/// Tray menu: CMD_DESKTOP + index switches to that desktop.
const CMD_DESKTOP: usize = 1000;

/// Retries NIM_ADD in case the taskbar wasn't ready yet at startup.
const TIMER_TRAY_RETRY: usize = 1;
const TRAY_RETRY_MS: u32 = 2000;
const TRAY_RETRY_MAX: u32 = 30;

/// Sent by Explorer after the taskbar (re)starts.
static WM_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
    static WORKER: RefCell<Option<Sender<Msg>>> = const { RefCell::new(None) };
    static TRAY_RETRIES: Cell<u32> = const { Cell::new(0) };
    /// Config currently in effect (template for the settings window).
    static CONFIG: RefCell<Config> = RefCell::new(Config::default());
}

fn main() {
    log::init();
    crash::install();

    // Single instance: a second launch exits quietly. ACCESS_DENIED means
    // the object exists but belongs to another security context.
    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\vdkeys-single-instance")) };
    let last = unsafe { GetLastError() };
    if last == ERROR_ALREADY_EXISTS || last == ERROR_ACCESS_DENIED {
        // Second launch: open the settings of the running instance.
        info!("Already running, opening its settings");
        if let Ok(running) = unsafe { FindWindowW(w!("vdkeys"), w!("vdkeys")) } {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                if let Err(e) = PostMessageW(running, WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0)) {
                    error!("Running instance not reachable (is it running as administrator?): {e}");
                }
            }
        }
        return;
    }

    info!("Starting, version {}", env!("CARGO_PKG_VERSION"));
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let icc = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    let _ = unsafe { InitCommonControlsEx(&icc) };

    let previous = crash::check_previous_run();
    if let Err(e) = run(previous) {
        error!("Startup failed: {e}");
    }
    crash::clean_exit();
    if let Ok(m) = mutex {
        let _ = unsafe { CloseHandle(m) };
    }
    info!("Exiting");
}

fn run(previous_crash: Option<String>) -> windows::core::Result<()> {
    let hwnd = create_window()?;
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    WM_TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
    // For WM_WTSSESSION_CHANGE (unlock → reinstall the hook).
    let _ = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) };

    // Store the tray first so a TaskbarCreated message during add() isn't lost.
    TRAY.with(|t| *t.borrow_mut() = Some(Tray::new(hwnd)));
    if !with_tray(|t| t.add()).unwrap_or(false) {
        info!("Tray icon not registered yet, retrying every {TRAY_RETRY_MS} ms");
        unsafe { SetTimer(hwnd, TIMER_TRAY_RETRY, TRAY_RETRY_MS, None) };
    }

    let cfg = match config::load() {
        Ok((cfg, warnings)) => {
            report_warnings(hwnd, &warnings);
            cfg
        }
        Err(e) => {
            error!("Load config file: {e}");
            worker::report_error(hwnd.0 as isize, format!("Config file has errors, using defaults: {e}"));
            Config::default()
        }
    };

    if let Some(text) = previous_crash {
        worker::report_error(hwnd.0 as isize, text);
    }

    let (tx, worker) = worker::spawn(hwnd);
    WORKER.with(|w| *w.borrow_mut() = Some(tx.clone()));
    let _ = tx.send(Msg::SetAutoCreate(cfg.auto_create));
    let hook = hook::spawn(cfg.bindings(), tx.clone(), hwnd);
    CONFIG.with(|c| *c.borrow_mut() = cfg);

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        // Tab, Enter and Esc in the settings window.
        if let Some(dialog) = settings::hwnd()
            && unsafe { IsDialogMessageW(dialog, &msg) }.as_bool()
        {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    hook::stop();
    let _ = hook.join();
    let _ = tx.send(Msg::Quit);
    // Wait briefly so the listener can unregister from Explorer.
    let deadline = Instant::now() + Duration::from_secs(2);
    while !worker.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Puts a new config into effect (after saving or reloading).
fn apply_config(cfg: Config) {
    hook::set_bindings(cfg.bindings());
    send_worker(Msg::SetAutoCreate(cfg.auto_create));
    info!("Config applied ({} hotkeys)", cfg.bindings().len());
    CONFIG.with(|c| *c.borrow_mut() = cfg);
}

fn report_warnings(hwnd: HWND, warnings: &[String]) {
    for w in warnings {
        error!("config.toml: {w}");
    }
    if let Some(first) = warnings.first() {
        let more = if warnings.len() > 1 {
            format!(" (and {} more, see log)", warnings.len() - 1)
        } else {
            String::new()
        };
        worker::report_error(hwnd.0 as isize, format!("Problem in config.toml: {first}{more}"));
    }
}

fn reload_config(hwnd: HWND) {
    match config::load() {
        Ok((cfg, warnings)) => {
            settings::reload(&cfg);
            apply_config(cfg);
            report_warnings(hwnd, &warnings);
        }
        Err(e) => {
            error!("Reload config file: {e}");
            worker::report_error(
                hwnd.0 as isize,
                format!("Config file not loaded, keeping previous settings: {e}"),
            );
        }
    }
}

fn open_config_file(hwnd: HWND) {
    let Some(path) = config::path() else { return };
    if !path.exists() {
        let cfg = CONFIG.with(|c| c.borrow().clone());
        if let Err(e) = config::save(&cfg) {
            error!("Create config file: {e}");
        }
    }
    let file = HSTRING::from(path.as_os_str());
    unsafe {
        // With the program associated with .toml; otherwise Notepad.
        let r = ShellExecuteW(hwnd, w!("open"), &file, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        if r.0 as isize <= 32 {
            let args = HSTRING::from(format!("\"{}\"", path.display()));
            ShellExecuteW(hwnd, w!("open"), w!("notepad.exe"), &args, PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

fn create_window() -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            lpszClassName: w!("vdkeys"),
            ..Default::default()
        };
        RegisterClassW(&class);
        // Deliberately not HWND_MESSAGE: only regular top-level windows receive
        // TaskbarCreated and WM_POWERBROADCAST. The window is never shown.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("vdkeys"),
            w!("vdkeys"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )?;
        // If vdkeys runs elevated, UIPI would otherwise block the message
        // from a second, non-elevated launch.
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_APP_OPEN_SETTINGS, MSGFLT_ALLOW, None);
        Ok(hwnd)
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_APP_OPEN_SETTINGS => {
            open_settings();
            LRESULT(0)
        }
        WM_APP_STATUS => {
            let (number, name, err) = {
                let mut st = STATUS.lock().unwrap_or_else(|p| p.into_inner());
                (st.number, st.name.clone(), st.error.take())
            };
            with_tray(|t| {
                t.set(number, &name);
                if let Some(err) = err {
                    t.balloon("vdkeys", &err);
                }
            });
            LRESULT(0)
        }
        WM_APP_TRAY => {
            // NOTIFYICON_VERSION_4: event in the LOWORD of lParam, position in wParam.
            let event = (lparam.0 & 0xFFFF) as u32;
            if matches!(event, WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT) {
                let x = (wparam.0 & 0xFFFF) as i16 as i32;
                let y = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                // Left click: desktops and Settings only; right click: everything.
                show_menu(hwnd, x, y, event == WM_CONTEXTMENU);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_TRAY_RETRY => {
            // NIM_MODIFY succeeds if an earlier NIM_ADD went through despite a timeout.
            let ok = with_tray(|t| t.modify() || t.add()).unwrap_or(false);
            let tries = TRAY_RETRIES.with(|c| {
                c.set(c.get() + 1);
                c.get()
            });
            if ok || tries >= TRAY_RETRY_MAX {
                let _ = unsafe { KillTimer(hwnd, TIMER_TRAY_RETRY) };
                if ok {
                    info!("Tray icon registered");
                    send_worker(Msg::Refresh);
                } else {
                    error!("Tray icon not registered after {tries} attempts, waiting for TaskbarCreated");
                }
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                info!("Resumed from standby");
                hook::reinstall();
                send_worker(Msg::Refresh);
            }
            LRESULT(1)
        }
        WM_WTSSESSION_CHANGE => {
            if wparam.0 as u32 == WTS_SESSION_UNLOCK {
                hook::reinstall();
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            with_tray(|t| t.rerender());
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ENDSESSION => {
            // Windows ends the process after this without WM_DESTROY.
            if wparam.0 != 0 {
                info!("Windows is shutting down or signing out");
                crash::clean_exit();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            with_tray(|t| t.remove());
            let _ = unsafe { WTSUnRegisterSessionNotification(hwnd) };
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ if msg != 0 && msg == WM_TASKBAR_CREATED.load(Ordering::Relaxed) => {
            info!("TaskbarCreated: re-registering tray icon");
            if with_tray(|t| {
                t.rerender();
                t.add()
            }) == Some(true)
            {
                let _ = unsafe { KillTimer(hwnd, TIMER_TRAY_RETRY) };
            }
            hook::reinstall();
            send_worker(Msg::Refresh);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn with_tray<T>(f: impl FnOnce(&mut Tray) -> T) -> Option<T> {
    TRAY.with(|t| t.try_borrow_mut().ok()?.as_mut().map(f))
}

fn send_worker(msg: Msg) {
    WORKER.with(|w| {
        if let Some(tx) = w.borrow().as_ref() {
            let _ = tx.send(msg);
        }
    });
}

fn open_settings() {
    let cfg = CONFIG.with(|c| c.borrow().clone());
    settings::open(&cfg, apply_config);
}

/// Menu text for desktop `number` (1-based): “Desktop 2” or “3: Work”.
fn desktop_label(number: usize, name: &str) -> String {
    // & marks the mnemonic in menus, a literal one is written as &&.
    let name = name.trim().replace('&', "&&");
    let number = if number <= 9 { format!("&{number}") } else { number.to_string() };
    if name.is_empty() { format!("Desktop {number}") } else { format!("{number}: {name}") }
}

/// Tray menu: the desktops, then Settings; with `full` also the other commands.
fn show_menu(hwnd: HWND, x: i32, y: i32, full: bool) {
    let (current, desktops) = {
        let st = STATUS.lock().unwrap_or_else(|p| p.into_inner());
        (st.number as usize, st.desktops.clone())
    };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i, name) in desktops.iter().enumerate() {
            let flags = if i + 1 == current { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, flags, CMD_DESKTOP + i, &HSTRING::from(desktop_label(i + 1, name)));
        }
        if !desktops.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, w!("&Settings…"));
        if full {
            let autostart_flag = if autostart::is_enabled() { MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, MF_STRING | autostart_flag, CMD_AUTOSTART, w!("Start with &Windows"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_CONFIG, w!("&Open config file"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_RELOAD, w!("&Reload config"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_LOG_FOLDER, w!("Open &log folder"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("E&xit"));
        }
        let _ = SetMenuDefaultItem(menu, CMD_SETTINGS as u32, 0);
        // Without SetForegroundWindow the menu doesn't close when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, None);
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 as usize {
            CMD_SETTINGS => open_settings(),
            CMD_AUTOSTART => {
                let on = !autostart::is_enabled();
                match autostart::set(on) {
                    Ok(()) => info!("Autostart {}", if on { "on" } else { "off" }),
                    Err(e) => {
                        error!("Change autostart: {e}");
                        worker::report_error(hwnd.0 as isize, format!("Couldn't change autostart: {e}"));
                    }
                }
            }
            CMD_OPEN_CONFIG => open_config_file(hwnd),
            CMD_RELOAD => reload_config(hwnd),
            CMD_OPEN_LOG_FOLDER => {
                if let Some(dir) = crash::dir() {
                    let dir = HSTRING::from(dir.as_os_str());
                    ShellExecuteW(hwnd, w!("open"), &dir, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                }
            }
            CMD_EXIT => {
                let _ = DestroyWindow(hwnd);
            }
            cmd if cmd >= CMD_DESKTOP && cmd - CMD_DESKTOP < desktops.len() => {
                let index = (cmd - CMD_DESKTOP) as u32;
                if index + 1 != current as u32 {
                    send_worker(Msg::SwitchTo(index));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_labels() {
        assert_eq!(desktop_label(1, ""), "Desktop &1");
        assert_eq!(desktop_label(3, " Work "), "&3: Work");
        assert_eq!(desktop_label(10, ""), "Desktop 10");
        assert_eq!(desktop_label(2, "R&D"), "&2: R&&D");
    }
}
