//! Worker thread for all winvd/COM calls.
//!
//! winvd keeps its COM objects per thread, so every call runs here.
//! Results go to the tray window via `STATUS` + PostMessage.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOTOWNER, GW_HWNDNEXT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetShellWindow, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PostMessageW, SetForegroundWindow, WM_APP, WS_EX_TOOLWINDOW,
};
use winvd::{DesktopEvent, Error};

use crate::config::Action;
use crate::{error, info};

/// Worker → tray window: `STATUS` has changed.
pub const WM_APP_STATUS: u32 = WM_APP + 1;

#[derive(Clone, Debug)]
pub enum Msg {
    Action(Action),
    /// Switch to an existing desktop by index (0-based), never creates one.
    SwitchTo(u32),
    /// New value of the “create missing desktops” setting.
    SetAutoCreate(bool),
    /// Query the display again (e.g. after an Explorer restart).
    Refresh,
    Event(DesktopEvent),
    Quit,
}

impl From<DesktopEvent> for Msg {
    fn from(e: DesktopEvent) -> Self {
        Msg::Event(e)
    }
}

pub struct Status {
    /// Current desktop number (1-based), 0 = not known yet.
    pub number: u32,
    pub name: String,
    /// Names of all desktops in order (empty string = unnamed).
    pub desktops: Vec<String>,
    /// Error message for a tray balloon; the window takes it out.
    pub error: Option<String>,
}

pub static STATUS: Mutex<Status> =
    Mutex::new(Status { number: 0, name: String::new(), desktops: Vec::new(), error: None });

/// Store an error for a tray balloon and notify the window.
pub fn report_error(notify: isize, text: String) {
    STATUS.lock().unwrap_or_else(|p| p.into_inner()).error = Some(text);
    post(notify);
}

fn post(notify: isize) {
    let hwnd = HWND(notify as *mut _);
    let _ = unsafe { PostMessageW(hwnd, WM_APP_STATUS, WPARAM(0), LPARAM(0)) };
}

pub fn spawn(notify: HWND) -> (Sender<Msg>, JoinHandle<()>) {
    let (tx, rx) = channel();
    let events_tx = tx.clone();
    let notify = notify.0 as isize; // HWND is not Send
    let handle = thread::Builder::new()
        .name("vdkeys-worker".into())
        .spawn(move || run(rx, events_tx, notify))
        .expect("spawn worker thread");
    (tx, handle)
}

fn run(rx: Receiver<Msg>, events_tx: Sender<Msg>, notify: isize) {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() {
        error!("CoInitializeEx: {hr:?}");
    }
    let mut worker = Worker { notify, auto_create: true, shown: None, retry_in: None, failing: false };

    // Must stay alive; Drop unregisters the listener and joins its thread.
    // winvd 0.0.49 always returns Ok here and re-registers by itself when the
    // connection is lost; the Err branch is only a safeguard for later versions.
    let _events = match winvd::listen_desktop_events(events_tx) {
        Ok(t) => Some(t),
        Err(e) => {
            worker.fail("Subscribe to desktop events", &e);
            None
        }
    };

    worker.refresh();
    loop {
        // After a failed query (e.g. Explorer is still starting) retry on our
        // own, otherwise the display would stay wrong until the next event.
        let msg = match worker.retry_in {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => {
                    worker.refresh();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => break,
            },
        };
        match msg {
            Msg::Action(Action::Switch(n)) => worker.switch(n),
            Msg::Action(Action::MoveFollow(n)) => worker.move_window(n, true),
            Msg::Action(Action::Move(n)) => worker.move_window(n, false),
            Msg::Action(Action::TogglePin) => worker.toggle_pin(),
            Msg::SwitchTo(index) => worker.switch_to(index),
            Msg::SetAutoCreate(on) => worker.auto_create = on,
            Msg::Event(DesktopEvent::WindowChanged(_)) => {}
            Msg::Event(_) | Msg::Refresh => worker.refresh(),
            Msg::Quit => break,
        }
    }
    info!("Worker stopped");
}

struct Worker {
    notify: isize,
    auto_create: bool,
    /// Last reported display, to skip duplicate updates.
    shown: Option<(u32, Vec<String>)>,
    /// Delay until the next automatic query after an error.
    retry_in: Option<Duration>,
    /// Already reported since the last success: don't show further errors again.
    failing: bool,
}

impl Worker {
    fn switch(&mut self, number: u32) {
        let Some(index) = self.ensure_desktop(number) else { return };
        if self.retry("Switch desktop", || winvd::switch_desktop(index)).is_some() {
            self.refresh();
        }
    }

    /// From the tray menu: the desktop may have been removed in the meantime.
    fn switch_to(&mut self, index: u32) {
        let exists = self.retry("Count desktops", winvd::get_desktop_count).is_some_and(|n| index < n);
        if !exists {
            info!("Desktop {} no longer exists", index + 1);
            self.refresh();
            return;
        }
        if self.retry("Switch desktop", || winvd::switch_desktop(index)).is_some() {
            self.refresh();
        }
    }

    fn move_window(&mut self, number: u32, follow: bool) {
        let Some(hwnd) = target_window() else {
            info!("Move: no movable window in the foreground");
            return;
        };
        let Some(index) = self.ensure_desktop(number) else { return };
        let moved =
            self.retry_window("Move window", hwnd, || winvd::move_window_to_desktop(index, &vd_hwnd(hwnd)));
        if moved.is_none() {
            return;
        }
        if !follow {
            focus_next(hwnd);
            return;
        }
        if self.retry("Switch desktop", || winvd::switch_desktop(index)).is_some() {
            // Focus the window we took along; Windows doesn't always allow that.
            let _ = unsafe { SetForegroundWindow(hwnd) };
            self.refresh();
        }
    }

    fn toggle_pin(&mut self) {
        let Some(hwnd) = target_window() else {
            info!("Pin: no suitable window in the foreground");
            return;
        };
        let pinned = self.retry_window("Pin window", hwnd, || {
            let h = vd_hwnd(hwnd);
            if winvd::is_pinned_window(h)? {
                winvd::unpin_window(h)?;
                Ok(false)
            } else {
                winvd::pin_window(h)?;
                Ok(true)
            }
        });
        if let Some(pinned) = pinned {
            info!("Window {}", if pinned { "pinned to all desktops" } else { "unpinned" });
        }
    }

    /// Index (0-based) of desktop `number`; creates missing desktops if allowed.
    fn ensure_desktop(&mut self, number: u32) -> Option<u32> {
        let index = number.checked_sub(1)?;
        let auto_create = self.auto_create;
        let exists = self.retry("Count desktops", || {
            if winvd::get_desktop_count()? > index {
                return Ok(true);
            }
            if !auto_create {
                return Ok(false);
            }
            // Idempotent in case retry() runs the closure again.
            while winvd::get_desktop_count()? <= index {
                winvd::create_desktop()?;
            }
            info!("Created desktops up to number {number}");
            Ok(true)
        })?;
        if !exists {
            info!("Desktop {number} doesn't exist (automatic creation is off)");
        }
        exists.then_some(index)
    }

    fn refresh(&mut self) {
        let Some((index, names)) = self.retry("Query desktop", || {
            let index = winvd::get_current_desktop()?.get_index()?;
            let names = winvd::get_desktops()?.iter().map(|d| d.get_name()).collect::<winvd::Result<_>>()?;
            Ok((index, names))
        }) else {
            // Backoff 1 s, 2 s, 4 s … at most 10 s.
            let next = self.retry_in.map_or(Duration::from_secs(1), |d| (d * 2).min(Duration::from_secs(10)));
            self.retry_in = Some(next);
            return;
        };
        self.retry_in = None;
        self.failing = false;
        let shown = (index + 1, names);
        if self.shown.as_ref() == Some(&shown) {
            return;
        }
        {
            let mut st = STATUS.lock().unwrap_or_else(|p| p.into_inner());
            st.number = shown.0;
            st.name = shown.1.get(index as usize).cloned().unwrap_or_default();
            st.desktops = shown.1.clone();
        }
        self.shown = Some(shown);
        post(self.notify);
    }

    /// Runs `f`; on connection errors (Explorer restart) retries exactly once
    /// after a short pause. In between, winvd discards its COM proxies
    /// internally and rebuilds them.
    fn retry<T>(&mut self, what: &str, f: impl Fn() -> winvd::Result<T>) -> Option<T> {
        let first = match f() {
            Ok(v) => {
                self.failing = false;
                return Some(v);
            }
            Err(e) => e,
        };
        if matches!(first, Error::WindowNotFound) {
            // Window without a taskbar view (helper window, just closed): not a malfunction.
            info!("{what}: window isn't assigned to any desktop");
            return None;
        }
        if !is_connection_error(&first) {
            self.fail(what, &first);
            return None;
        }
        info!("{what}: {first:?}, retrying");
        thread::sleep(Duration::from_millis(500));
        match f() {
            Ok(v) => {
                self.failing = false;
                Some(v)
            }
            Err(e) => {
                self.fail(what, &e);
                None
            }
        }
    }

    /// Like `retry`, but explains admin windows (UIPI) in plain words instead
    /// of reporting a COM error.
    fn retry_window<T>(&mut self, what: &str, hwnd: HWND, f: impl Fn() -> winvd::Result<T>) -> Option<T> {
        if is_elevated(hwnd) && !is_elevated_self() {
            let text = format!("{what}: windows running as administrator can't be moved or pinned");
            info!("{text}");
            report_error(self.notify, text);
            return None;
        }
        self.retry(what, f)
    }

    fn fail(&mut self, what: &str, e: &Error) {
        // After an error, make sure the display gets set again next time.
        self.shown = None;
        if std::mem::replace(&mut self.failing, true) {
            return; // malfunction already reported
        }
        error!("{what}: {e:?}");
        report_error(self.notify, format!("{what} failed ({e:?})"));
    }
}

/// Main window of the foreground app; not the desktop or taskbar.
fn target_window() -> Option<HWND> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return None;
    }
    // Dialogs belong to the window that owns them; the whole window gets
    // moved. Invisible owners (Java, Delphi) have no view, though.
    let mut hwnd = fg;
    while let Ok(owner) = unsafe { GetWindow(hwnd, GW_OWNER) }
        && unsafe { IsWindowVisible(owner) }.as_bool()
    {
        hwnd = owner;
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    let class = String::from_utf16_lossy(&buf[..len]);
    let shell = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];
    (!shell.contains(&class.as_str())).then_some(hwnd)
}

/// After moving without following: if the (now invisible) window is still in
/// the foreground, activate the next visible window on this desktop,
/// otherwise keystrokes go nowhere.
fn focus_next(moved: HWND) {
    let fg = unsafe { GetForegroundWindow() };
    let root = |h| unsafe { GetAncestor(h, GA_ROOTOWNER) };
    if fg != moved && root(fg) != root(moved) {
        return;
    }
    let mut next = moved;
    while let Ok(h) = unsafe { GetWindow(next, GW_HWNDNEXT) } {
        next = h;
        let usable = unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() }
            && unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 == 0
            && unsafe { GetWindow(h, GW_OWNER) }.is_err()
            && winvd::is_window_on_current_desktop(vd_hwnd(h)).unwrap_or(false);
        if usable {
            let _ = unsafe { SetForegroundWindow(h) };
            return;
        }
    }
    let _ = unsafe { SetForegroundWindow(GetShellWindow()) };
}

/// winvd brings the HWND of its own `windows` version. Both are pointer
/// newtypes; this way a fork with a different windows version can be used via
/// [patch.crates-io] without code changes.
fn vd_hwnd<T: Copy>(hwnd: HWND) -> T {
    const { assert!(size_of::<T>() == size_of::<HWND>()) };
    unsafe { std::mem::transmute_copy(&hwnd) }
}

fn is_elevated_self() -> bool {
    token_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
}

/// Does the window's process run with administrator rights? No access to the
/// token practically always means yes.
fn is_elevated(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return false;
    }
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return true;
    };
    let elevated = token_elevated(process).unwrap_or(true);
    let _ = unsafe { CloseHandle(process) };
    elevated
}

fn token_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut len = 0;
    let res = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(token) };
    res.ok()?;
    Some(elevation.TokenIsElevated != 0)
}

fn is_connection_error(e: &Error) -> bool {
    matches!(
        e,
        Error::RpcServerNotAvailable
            | Error::ClassNotRegistered
            | Error::ComObjectNotConnected
            | Error::ComNotInitialized
            | Error::ComAllocatedNullPtr
    )
}
