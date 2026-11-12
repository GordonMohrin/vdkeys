//! Global keyboard hook (WH_KEYBOARD_LL) in its own thread.
//!
//! The callback must return immediately (LowLevelHooksTimeout), so it only
//! sends a message to the worker and decides whether the key gets
//! swallowed. The hook thread does nothing else, so tray, GDI or log can
//! never hold it up. Windows silently removes LL hooks on timeout; that's
//! why it gets reinstalled regularly and after standby/unlock.
//!
//! The settings UI has a capture mode: the next combination isn't executed
//! but sent to the UI window.

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    SendInput, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN, WM_TIMER, WM_USER,
};

use crate::config::Action;
use crate::hotkey::{Hotkey, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN, is_modifier, is_reserved};
use crate::worker::{self, Msg};
use crate::{error, info};

/// Unassigned key we send so that releasing Win doesn't open the Start menu
/// (or releasing Alt doesn't activate the menu bar).
const VK_MENU_MASK: u16 = 0xE8;

/// Longer than the maximum keyboard delay (1 s) plus margin: another keydown
/// after this pause isn't autorepeat but a new press whose keyup we missed
/// (e.g. admin window in the foreground).
const REPEAT_WINDOW_MS: u32 = 1300;

const REINSTALL_INTERVAL_MS: u32 = 5 * 60 * 1000;
const WM_APP_REINSTALL: u32 = WM_APP + 10;
const WM_APP_BINDINGS: u32 = WM_APP + 11;

/// Hook → UI window: captured combination, wParam = (mods << 8) | vk.
pub const WM_APP_CAPTURED: u32 = WM_APP + 20;

static THREAD_ID: AtomicU32 = AtomicU32::new(0);
/// New bindings for the hook thread (picked up on WM_APP_BINDINGS).
static PENDING: Mutex<Option<Vec<(Hotkey, Action)>>> = Mutex::new(None);
/// UI window that gets the next combination; 0 = no capture mode.
static CAPTURE: AtomicIsize = AtomicIsize::new(0);

struct State {
    bindings: Vec<(Hotkey, Action)>,
    /// Keys whose keydown we swallowed: swallow autorepeat and keyup too.
    held: [bool; 256],
    /// Timestamp (kb.time) of the last swallowed keydown per key.
    last: [u32; 256],
    tx: Sender<Msg>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Starts the hook thread. `notify` is the tray window for error messages.
pub fn spawn(bindings: Vec<(Hotkey, Action)>, tx: Sender<Msg>, notify: HWND) -> JoinHandle<()> {
    let notify = notify.0 as isize;
    let (ready_tx, ready_rx) = channel();
    let handle = thread::Builder::new()
        .name("vdkeys-hook".into())
        .spawn(move || run(bindings, tx, notify, ready_tx))
        .expect("spawn hook thread");
    // Wait until the message queue exists, otherwise PostThreadMessage calls get lost.
    let _ = ready_rx.recv();
    handle
}

/// Have the hook reinstalled (after standby, unlock, Explorer restart).
pub fn reinstall() {
    post(WM_APP_REINSTALL);
}

pub fn stop() {
    post(WM_QUIT);
}

/// Replace the bindings (after saving or reloading the config).
pub fn set_bindings(bindings: Vec<(Hotkey, Action)>) {
    *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = Some(bindings);
    post(WM_APP_BINDINGS);
}

/// Send the next combination to `hwnd` instead of executing it.
pub fn start_capture(hwnd: HWND) {
    CAPTURE.store(hwnd.0 as isize, Ordering::Release);
}

pub fn cancel_capture() {
    CAPTURE.store(0, Ordering::Release);
}

fn post(msg: u32) {
    let id = THREAD_ID.load(Ordering::Acquire);
    if id != 0 {
        let _ = unsafe { PostThreadMessageW(id, msg, WPARAM(0), LPARAM(0)) };
    }
}

fn run(bindings: Vec<(Hotkey, Action)>, tx: Sender<Msg>, notify: isize, ready: Sender<()>) {
    let mut msg = MSG::default();
    unsafe {
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE); // create the queue
        THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);
    }
    let _ = ready.send(());
    STATE.with(|s| *s.borrow_mut() = Some(State { bindings, held: [false; 256], last: [0; 256], tx }));

    let mut hook = match install() {
        Ok(h) => Some(h),
        Err(e) => {
            error!("Install keyboard hook: {e}");
            worker::report_error(notify, format!("Hotkeys inactive: keyboard hook failed ({e})"));
            None
        }
    };
    // Thread timer without a window: arrives as WM_TIMER in this queue.
    unsafe { SetTimer(None, 0, REINSTALL_INTERVAL_MS, None) };

    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        if msg.message == WM_APP_BINDINGS
            && let Some(bindings) = PENDING.lock().unwrap_or_else(|p| p.into_inner()).take()
        {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.bindings = bindings;
                }
            });
        }
        if msg.message == WM_TIMER || msg.message == WM_APP_REINSTALL {
            // Set the new hook first, then remove the old one: no gap.
            match install() {
                Ok(new) => {
                    if let Some(old) = hook.replace(new) {
                        let _ = unsafe { UnhookWindowsHookEx(old) };
                    }
                    clear_held();
                    if msg.message == WM_APP_REINSTALL {
                        info!("Keyboard hook reinstalled");
                    }
                }
                Err(e) => error!("Reinstall keyboard hook: {e}"),
            }
        }
    }

    if let Some(h) = hook {
        let _ = unsafe { UnhookWindowsHookEx(h) };
    }
    THREAD_ID.store(0, Ordering::Release);
}

fn install() -> windows::core::Result<HHOOK> {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), GetModuleHandleW(None)?, 0) }
}

fn clear_held() {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.held = [false; 256];
        }
    });
}

enum Decision {
    Pass,
    Swallow,
    SwallowAndMask,
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // Never touch injected events (our vkE8, other tools' SendInput).
        if (kb.flags & LLKHF_INJECTED).0 == 0 {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            match decide(kb.vkCode, down, kb.time) {
                Decision::Pass => {}
                Decision::Swallow => return LRESULT(1),
                Decision::SwallowAndMask => {
                    send_menu_mask();
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn decide(vk: u32, down: bool, time: u32) -> Decision {
    let vk = (vk & 0xFF) as usize;
    STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else { return Decision::Pass };
        let Some(st) = guard.as_mut() else { return Decision::Pass };

        if !down {
            return if std::mem::take(&mut st.held[vk]) { Decision::Swallow } else { Decision::Pass };
        }
        if st.held[vk] {
            if time.wrapping_sub(st.last[vk]) < REPEAT_WINDOW_MS {
                st.last[vk] = time;
                return Decision::Swallow; // autorepeat of a combination that already fired
            }
            st.held[vk] = false; // missed the keyup: treat as a new press
        }
        let mods = current_mods();

        let capture = CAPTURE.load(Ordering::Acquire);
        // Only capture while the settings window is in front; otherwise e.g.
        // Alt+Tab or keys meant for other programs would end up in the UI.
        if capture != 0 && !is_modifier(vk as u32) && unsafe { GetForegroundWindow() }.0 as isize == capture {
            // In the LL hook the async state is still the one before this event:
            // pressed means autorepeat of the key that started the capture.
            if unsafe { GetAsyncKeyState(vk as i32) } < 0 {
                return Decision::Swallow;
            }
            CAPTURE.store(0, Ordering::Release);
            let hwnd = HWND(capture as *mut _);
            if is_reserved(mods, vk as u8) {
                // Alt+Tab & co. belong to Windows: don't capture, pass through, end capture.
                let _ =
                    unsafe { PostMessageW(hwnd, WM_APP_CAPTURED, WPARAM(VK_ESCAPE.0 as usize), LPARAM(0)) };
                return Decision::Pass;
            }
            st.held[vk] = true;
            st.last[vk] = time;
            let packed = ((mods as usize) << 8) | vk;
            let _ = unsafe { PostMessageW(hwnd, WM_APP_CAPTURED, WPARAM(packed), LPARAM(0)) };
            return if mods & (MOD_WIN | MOD_ALT) != 0 {
                Decision::SwallowAndMask
            } else {
                Decision::Swallow
            };
        }

        let Some((hotkey, action)) = st.bindings.iter().find(|(h, _)| h.vk as usize == vk && h.mods == mods)
        else {
            return Decision::Pass;
        };
        st.held[vk] = true;
        st.last[vk] = time;
        let _ = st.tx.send(Msg::Action(*action));
        if hotkey.mods & (MOD_WIN | MOD_ALT) != 0 { Decision::SwallowAndMask } else { Decision::Swallow }
    })
}

fn current_mods() -> u8 {
    let pressed = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(vk.0 as i32) } < 0;
    let mut mods = 0;
    if pressed(VK_LWIN) || pressed(VK_RWIN) {
        mods |= MOD_WIN;
    }
    if pressed(VK_SHIFT) {
        mods |= MOD_SHIFT;
    }
    if pressed(VK_CONTROL) {
        mods |= MOD_CTRL;
    }
    if pressed(VK_MENU) {
        mods |= MOD_ALT;
    }
    mods
}

/// Dummy keystroke while Win is still held down. Windows only opens the Start
/// menu if no other key came between Win down and Win up.
fn send_menu_mask() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(VK_MENU_MASK), dwFlags: flags, ..Default::default() },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}
