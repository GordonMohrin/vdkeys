//! Settings window (plain Win32): record, clear and reset hotkeys, plus
//! autostart and automatic creation of desktops.
//!
//! Recording goes through our own keyboard hook, because the built-in
//! Windows hotkey control doesn't know the Win key.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, COLOR_WINDOWTEXT, CreateFontIndirectW, DeleteObject, GetSysColor, GetSysColorBrush, HBRUSH,
    HDC, HFONT, SetBkColor, SetTextColor,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    BST_CHECKED, BST_UNCHECKED, LIST_VIEW_ITEM_STATE_FLAGS, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVGF_GROUPID,
    LVGF_HEADER, LVGROUP, LVIF_GROUPID, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW, LVM_ENABLEGROUPVIEW,
    LVM_ENSUREVISIBLE, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTGROUP, LVM_INSERTITEMW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVM_SETITEMTEXTW, LVN_KEYDOWN,
    LVNI_SELECTED, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_NOSORTHEADER, LVS_REPORT,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, NM_DBLCLK, NMHDR, NMLVKEYDOWN,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_DELETE, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GetClientRect, HICON, HMENU, ICON_BIG,
    ICON_SMALL, IDC_ARROW, IsChild, LoadCursorW, MINMAXINFO, MoveWindow, NONCLIENTMETRICSW, RegisterClassW,
    SM_CXICON, SM_CXSMICON, SM_CXVSCROLL, SPI_GETNONCLIENTMETRICS, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos, SetWindowTextW, ShowWindow,
    WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DPICHANGED, WM_GETMINMAXINFO, WM_NOTIFY, WM_SETFONT, WM_SETICON, WM_SIZE, WNDCLASSW,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CLIENTEDGE, WS_EX_CONTROLPARENT, WS_MAXIMIZEBOX,
    WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::config::{self, Action, Config};
use crate::hook::{self, WM_APP_CAPTURED};
use crate::hotkey::Hotkey;
use crate::icon;
use crate::{autostart, error};

const ID_LIST: usize = 100;
const ID_RECORD: usize = 101;
const ID_CLEAR: usize = 102;
const ID_DEFAULT: usize = 103;
const ID_AUTO_CREATE: usize = 104;
const ID_AUTOSTART: usize = 105;
const ID_STATUS: usize = 106;
// IDOK/IDCANCEL: IsDialogMessage sends these on Enter and Esc.
const ID_SAVE: usize = 1;
const ID_CANCEL: usize = 2;

const HINT: &str =
    "Double-click an action or click Record, then press the new key combination. Del clears the hotkey.";

/// ListView groups; index = group ID.
const GROUPS: [&str; 4] =
    ["Switch to desktop", "Move active window and follow", "Move active window without switching", "Pin"];

/// Group and short row text (the group header provides the context).
fn row(action: &Action) -> (i32, String) {
    match *action {
        Action::Switch(n) => (0, format!("Desktop {n}")),
        Action::MoveFollow(n) => (1, format!("Desktop {n}")),
        Action::Move(n) => (2, format!("Desktop {n}")),
        Action::TogglePin => (3, "Pin/unpin active window on all desktops".into()),
    }
}

struct Ui {
    hwnd: HWND,
    list: HWND,
    record: HWND,
    clear: HWND,
    default: HWND,
    auto_create: HWND,
    autostart: HWND,
    status: HWND,
    save: HWND,
    cancel: HWND,
    font: HFONT,
    /// Window icons (small, large) in the style of the tray icon.
    icons: [HICON; 2],
    dpi: u32,
    /// Working copy; only applied on save.
    cfg: Config,
    /// Row a key combination is currently being recorded for.
    capturing: Option<usize>,
    /// Control that had focus on deactivation; gets it back on activation.
    focus: HWND,
    on_save: fn(Config),
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Window for IsDialogMessage (Tab navigation, Enter, Esc).
pub fn hwnd() -> Option<HWND> {
    UI.with(|u| u.try_borrow().ok()?.as_ref().map(|ui| ui.hwnd))
}

pub fn open(cfg: &Config, on_save: fn(Config)) {
    if let Some(hwnd) = hwnd() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    match create(cfg.clone(), on_save) {
        Ok(()) => {}
        Err(e) => error!("Open settings: {e}"),
    }
}

/// Applies a reloaded config to an open window, so that saving doesn't
/// overwrite it with the old state.
pub fn reload(cfg: &Config) {
    with_ui(|ui| {
        if ui.capturing.is_some() {
            ui.stop_capture();
        }
        ui.cfg = cfg.clone();
        for i in 0..ui.cfg.hotkeys.len() {
            ui.update_row(i);
        }
        set_check(ui.auto_create, ui.cfg.auto_create);
        set_check(ui.autostart, autostart::is_enabled());
        ui.set_status("Config reloaded.");
    });
}

fn create(cfg: Config, on_save: fn(Config)) -> windows::core::Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance.into(),
            lpszClassName: w!("vdkeys-settings"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut c_void),
            ..Default::default()
        };
        RegisterClassW(&class); // fails the second time: the class already exists

        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            w!("vdkeys-settings"),
            w!("vdkeys – Settings"),
            (WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX) | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            600,
            660,
            None,
            None,
            instance,
            None,
        )?;
        // Only the window knows its monitor's DPI (Per-Monitor v2).
        let dpi = GetDpiForWindow(hwnd);
        let s = |v: i32| v * dpi as i32 / 96;
        let _ = SetWindowPos(hwnd, None, 0, 0, s(600), s(660), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);

        let child = |class: PCWSTR, text: &str, style: u32, ex: WINDOW_EX_STYLE, id: usize| {
            CreateWindowExW(
                ex,
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(style),
                0,
                0,
                0,
                0,
                hwnd,
                HMENU(id as *mut c_void),
                instance,
                None,
            )
            .unwrap_or_default()
        };
        let button = |text: &str, style: i32, id: usize| {
            child(w!("BUTTON"), text, WS_TABSTOP.0 | style as u32, WINDOW_EX_STYLE(0), id)
        };

        let list = child(
            w!("SysListView32"),
            "",
            WS_TABSTOP.0 | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER,
            WS_EX_CLIENTEDGE,
            ID_LIST,
        );
        let mut ui = Ui {
            hwnd,
            list,
            record: button("&Record", BS_PUSHBUTTON, ID_RECORD),
            clear: button("&Clear", BS_PUSHBUTTON, ID_CLEAR),
            default: button("&Default", BS_PUSHBUTTON, ID_DEFAULT),
            status: child(w!("STATIC"), HINT, 0, WINDOW_EX_STYLE(0), ID_STATUS),
            auto_create: button("Automatically create &missing desktops", BS_AUTOCHECKBOX, ID_AUTO_CREATE),
            autostart: button("Start with &Windows", BS_AUTOCHECKBOX, ID_AUTOSTART),
            save: button("Save", BS_DEFPUSHBUTTON, ID_SAVE),
            cancel: button("Cancel", BS_PUSHBUTTON, ID_CANCEL),
            font: HFONT::default(),
            icons: [HICON::default(); 2],
            dpi,
            cfg,
            capturing: None,
            focus: list,
            on_save,
        };

        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            WPARAM(0),
            LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize),
        );
        for (i, title) in ["Action", "Hotkey"].into_iter().enumerate() {
            let mut text: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
            let col = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH,
                cx: 100,
                pszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            SendMessageW(list, LVM_INSERTCOLUMNW, WPARAM(i), LPARAM(&col as *const _ as isize));
        }
        SendMessageW(list, LVM_ENABLEGROUPVIEW, WPARAM(1), LPARAM(0));
        for (id, header) in GROUPS.iter().enumerate() {
            let mut text: Vec<u16> = header.encode_utf16().chain(Some(0)).collect();
            let group = LVGROUP {
                cbSize: size_of::<LVGROUP>() as u32,
                mask: LVGF_HEADER | LVGF_GROUPID,
                pszHeader: PWSTR(text.as_mut_ptr()),
                iGroupId: id as i32,
                ..Default::default()
            };
            SendMessageW(list, LVM_INSERTGROUP, WPARAM(usize::MAX), LPARAM(&group as *const _ as isize));
        }
        for (i, (action, _)) in ui.cfg.hotkeys.iter().enumerate() {
            let (group, label) = row(action);
            let mut text: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
            let item = LVITEMW {
                mask: LVIF_TEXT | LVIF_GROUPID,
                iItem: i as i32,
                pszText: PWSTR(text.as_mut_ptr()),
                iGroupId: group,
                ..Default::default()
            };
            SendMessageW(list, LVM_INSERTITEMW, WPARAM(0), LPARAM(&item as *const _ as isize));
        }
        for i in 0..ui.cfg.hotkeys.len() {
            ui.update_row(i);
        }
        set_check(ui.auto_create, ui.cfg.auto_create);
        set_check(ui.autostart, autostart::is_enabled());
        ui.apply_font();
        ui.layout();
        ui.select(0); // only after layout, otherwise the list scrolls wrong

        UI.with(|u| *u.borrow_mut() = Some(ui));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(list);
    }
    Ok(())
}

impl Ui {
    fn scale(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    fn controls(&self) -> [HWND; 9] {
        [
            self.list,
            self.record,
            self.clear,
            self.default,
            self.status,
            self.auto_create,
            self.autostart,
            self.save,
            self.cancel,
        ]
    }

    fn apply_font(&mut self) {
        self.apply_icons();
        let old = std::mem::replace(&mut self.font, message_font(self.dpi));
        for c in self.controls() {
            unsafe { SendMessageW(c, WM_SETFONT, WPARAM(self.font.0 as usize), LPARAM(1)) };
        }
        if !old.is_invalid() {
            let _ = unsafe { DeleteObject(old) };
        }
    }

    fn apply_icons(&mut self) {
        for (i, (which, metric)) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)].into_iter().enumerate()
        {
            let size = unsafe { GetSystemMetricsForDpi(metric, self.dpi) };
            let Some(new) = icon::render("vd", size) else { continue };
            unsafe { SendMessageW(self.hwnd, WM_SETICON, WPARAM(which as usize), LPARAM(new.0 as isize)) };
            let old = std::mem::replace(&mut self.icons[i], new);
            if !old.is_invalid() {
                let _ = unsafe { DestroyIcon(old) };
            }
        }
    }

    fn layout(&self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        let (w, h) = (rc.right, rc.bottom);
        let m = self.scale(12);
        let gap = self.scale(8);
        let bh = self.scale(28);
        let bw = self.scale(110);
        let ch = self.scale(24);
        let place = |c: HWND, x: i32, y: i32, cw: i32, chh: i32| unsafe {
            let _ = MoveWindow(c, x, y, cw.max(0), chh.max(0), true);
        };

        let y_bottom = h - m - bh;
        place(self.cancel, w - m - bw, y_bottom, bw, bh);
        place(self.save, w - m - 2 * bw - gap, y_bottom, bw, bh);
        let y_autostart = y_bottom - self.scale(14) - ch;
        place(self.autostart, m, y_autostart, w - 2 * m, ch);
        let y_auto = y_autostart - ch;
        place(self.auto_create, m, y_auto, w - 2 * m, ch);
        let sh = self.scale(40);
        let y_status = y_auto - gap - sh;
        place(self.status, m, y_status, w - 2 * m, sh);
        let y_buttons = y_status - gap - bh;
        for (i, b) in [self.record, self.clear, self.default].into_iter().enumerate() {
            place(b, m + i as i32 * (bw + gap), y_buttons, bw, bh);
        }
        let list_w = w - 2 * m;
        place(self.list, m, m, list_w, y_buttons - gap - m);

        let inner = list_w - unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, self.dpi) } - self.scale(6);
        let first = inner * 66 / 100;
        unsafe {
            SendMessageW(self.list, LVM_SETCOLUMNWIDTH, WPARAM(0), LPARAM(first as isize));
            SendMessageW(self.list, LVM_SETCOLUMNWIDTH, WPARAM(1), LPARAM((inner - first) as isize));
            let _ = InvalidateRect(self.hwnd, None, true);
        }
    }

    fn update_row(&self, i: usize) {
        let text = self.cfg.hotkeys[i].1.map_or_else(|| "–".to_string(), |h| h.to_string());
        let mut text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        let item = LVITEMW { iSubItem: 1, pszText: PWSTR(text.as_mut_ptr()), ..Default::default() };
        unsafe { SendMessageW(self.list, LVM_SETITEMTEXTW, WPARAM(i), LPARAM(&item as *const _ as isize)) };
    }

    fn select(&self, i: usize) {
        let state = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0);
        let item = LVITEMW { state, stateMask: state, ..Default::default() };
        unsafe {
            SendMessageW(self.list, LVM_SETITEMSTATE, WPARAM(i), LPARAM(&item as *const _ as isize));
            SendMessageW(self.list, LVM_ENSUREVISIBLE, WPARAM(i), LPARAM(0));
        }
    }

    fn selected(&self) -> Option<usize> {
        let r = unsafe {
            SendMessageW(self.list, LVM_GETNEXTITEM, WPARAM(usize::MAX), LPARAM(LVNI_SELECTED as isize))
        };
        usize::try_from(r.0).ok().filter(|&i| i < self.cfg.hotkeys.len())
    }

    fn set_status(&self, text: &str) {
        let _ = unsafe { SetWindowTextW(self.status, &HSTRING::from(text)) };
    }

    fn label(&self, i: usize) -> String {
        self.cfg.hotkeys[i].0.label()
    }

    fn toggle_record(&mut self) {
        if self.capturing.is_some() {
            self.stop_capture();
            self.set_status("Recording canceled.");
            return;
        }
        let Some(i) = self.selected() else {
            self.set_status("Select an action first.");
            return;
        };
        self.capturing = Some(i);
        hook::start_capture(self.hwnd);
        let _ = unsafe { SetWindowTextW(self.record, w!("Cancel (Esc)")) };
        self.set_status(&format!("Press the new key combination for “{}” (Esc to cancel)…", self.label(i)));
    }

    fn stop_capture(&mut self) {
        self.capturing = None;
        hook::cancel_capture();
        let _ = unsafe { SetWindowTextW(self.record, w!("&Record")) };
    }

    fn captured(&mut self, packed: usize) {
        let Some(i) = self.capturing else { return };
        self.stop_capture();
        let hotkey = Hotkey { mods: (packed >> 8) as u8, vk: packed as u8 };
        if hotkey.mods == 0 && hotkey.vk as u16 == VK_ESCAPE.0 {
            self.set_status("Recording canceled.");
            return;
        }
        if let Err(e) = hotkey.validate() {
            self.set_status(&format!("“{hotkey}” can't be used: {e}."));
            return;
        }
        let msg = self.assign(i, Some(hotkey));
        self.set_status(&msg);
    }

    /// Sets the hotkey of row `i`; takes it away from another action that already has it.
    fn assign(&mut self, i: usize, hotkey: Option<Hotkey>) -> String {
        let mut msg = match hotkey {
            Some(h) => format!("“{}”: {h}", self.label(i)),
            None => format!("“{}”: no hotkey", self.label(i)),
        };
        if let Some(h) = hotkey
            && let Some(j) = (0..self.cfg.hotkeys.len()).find(|&j| j != i && self.cfg.hotkeys[j].1 == Some(h))
        {
            self.cfg.hotkeys[j].1 = None;
            self.update_row(j);
            msg = format!("{msg} – removed from “{}”.", self.label(j));
        }
        self.cfg.hotkeys[i].1 = hotkey;
        self.update_row(i);
        msg
    }

    fn clear_selected(&mut self) {
        if let Some(i) = self.selected() {
            let msg = self.assign(i, None);
            self.set_status(&msg);
        }
    }

    fn default_selected(&mut self) {
        if let Some(i) = self.selected() {
            let h = self.cfg.hotkeys[i].0.default_hotkey();
            let msg = self.assign(i, Some(h));
            self.set_status(&msg);
        }
    }

    /// `true` if it was saved and the window may close.
    fn save(&mut self) -> bool {
        self.stop_capture();
        self.cfg.auto_create = is_checked(self.auto_create);
        if let Err(e) = config::save(&self.cfg) {
            error!("Save config: {e}");
            self.set_status(&format!("Saving failed: {e}"));
            return false;
        }
        let want_autostart = is_checked(self.autostart);
        if want_autostart != autostart::is_enabled()
            && let Err(e) = autostart::set(want_autostart)
        {
            error!("Change autostart: {e}");
            self.set_status(&format!("Saved, but autostart couldn't be changed: {e}"));
            (self.on_save)(self.cfg.clone());
            return false;
        }
        (self.on_save)(self.cfg.clone());
        true
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                with_ui(|ui| {
                    let focus = unsafe { GetFocus() };
                    if unsafe { IsChild(hwnd, focus) }.as_bool() {
                        ui.focus = focus;
                    }
                    if ui.capturing.is_some() {
                        ui.stop_capture();
                        ui.set_status("Recording canceled (window no longer in the foreground).");
                    }
                });
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            } else {
                // DefWindowProc puts the focus on the window itself; the list or
                // the last focused control should keep it.
                let r = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                if let Some(focus) = with_ui(|ui| ui.focus) {
                    let _ = unsafe { SetFocus(focus) };
                }
                r
            }
        }
        WM_APP_CAPTURED => {
            with_ui(|ui| ui.captured(wparam.0));
            LRESULT(0)
        }
        WM_COMMAND => {
            let close = match wparam.0 & 0xFFFF {
                ID_RECORD => with_ui(|ui| ui.toggle_record()).map(|_| false),
                ID_CLEAR => with_ui(|ui| ui.clear_selected()).map(|_| false),
                ID_DEFAULT => with_ui(|ui| ui.default_selected()).map(|_| false),
                ID_SAVE => with_ui(|ui| ui.save()),
                ID_CANCEL => Some(true),
                _ => None,
            };
            if close == Some(true) {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            let hdr = unsafe { &*(lparam.0 as *const NMHDR) };
            if hdr.idFrom == ID_LIST {
                if hdr.code == NM_DBLCLK {
                    with_ui(|ui| {
                        if ui.capturing.is_none() {
                            ui.toggle_record();
                        }
                    });
                } else if hdr.code == LVN_KEYDOWN {
                    let key = unsafe { &*(lparam.0 as *const NMLVKEYDOWN) };
                    if key.wVKey == VK_DELETE.0 {
                        with_ui(|ui| ui.clear_selected());
                    }
                }
            }
            LRESULT(0)
        }
        WM_SIZE => {
            with_ui(|ui| ui.layout());
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let dpi = with_ui(|ui| ui.dpi).unwrap_or_else(|| unsafe { GetDpiForWindow(hwnd) });
            info.ptMinTrackSize.x = 480 * dpi as i32 / 96;
            info.ptMinTrackSize.y = 480 * dpi as i32 / 96;
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            with_ui(|ui| {
                ui.dpi = (wparam.0 & 0xFFFF) as u32;
                ui.apply_font();
            });
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            with_ui(|ui| ui.layout());
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            // Checkboxes and text on the white window background instead of dialog gray.
            unsafe {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkColor(hdc, COLORREF(GetSysColor(COLOR_WINDOW)));
                SetTextColor(hdc, COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
                LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
            }
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            hook::cancel_capture();
            UI.with(|u| {
                if let Ok(mut u) = u.try_borrow_mut()
                    && let Some(ui) = u.take()
                {
                    let _ = unsafe { DeleteObject(ui.font) };
                    for icon in ui.icons.into_iter().filter(|i| !i.is_invalid()) {
                        let _ = unsafe { DestroyIcon(icon) };
                    }
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Access to the UI state. Controls send some notifications back synchronously;
/// they are ignored while an access is in progress.
fn with_ui<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|u| u.try_borrow_mut().ok()?.as_mut().map(f))
}

fn set_check(hwnd: HWND, on: bool) {
    let state = if on { BST_CHECKED } else { BST_UNCHECKED };
    unsafe { SendMessageW(hwnd, BM_SETCHECK, WPARAM(state.0 as usize), LPARAM(0)) };
}

fn is_checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)) }.0 == BST_CHECKED.0 as isize
}

/// System dialog font (Segoe UI) at the right size for `dpi`.
fn message_font(dpi: u32) -> HFONT {
    let mut ncm = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    unsafe {
        match SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut c_void),
            0,
            dpi,
        ) {
            Ok(()) => CreateFontIndirectW(&ncm.lfMessageFont),
            Err(_) => HFONT::default(),
        }
    }
}
