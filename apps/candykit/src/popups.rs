//! Retained Win32 layered cards:
//! 1. Cancellable non-activating action countdown popup (`WS_EX_NOACTIVATE`),
//!    styled with CandyKit v3.0 solid L3 surface + rounded corners.
//! 2. Lock-key status pill (`UpdateLayeredWindow` per-pixel alpha), polled on
//!    the message-pumping Win32 UI thread (`GetKeyState` 50ms timer).
#![allow(clippy::manual_dangling_ptr)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint,
    CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS, DT_CALCRECT,
    DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
    GdiFlush, GetDC, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow, PAINTSTRUCT,
    ReleaseDC, SelectObject, SetBkColor, SetTextColor,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, GetKeyState, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, DefWindowProcW, GetClientRect, GetCursorPos, GetDlgItem,
    GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, HMENU, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, KillTimer,
    LoadCursorW, LoadIconW, MoveWindow, NONCLIENTMETRICSW, PostMessageW, RegisterClassW,
    SPI_GETCLIENTAREAANIMATION, SPI_GETNONCLIENTMETRICS, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW, SetTimer, SetWindowPos, SetWindowTextW,
    ShowWindow, SystemParametersInfoW, UpdateLayeredWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_GETFONT,
    WM_MOUSEACTIVATE, WM_PAINT, WM_SETFONT, WM_TIMER, WNDCLASSW, WS_CHILD, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};
use windows::core::PCWSTR;

use crate::automation::{self, ACTION_BUSY, PENDING_ACTION};
use crate::wide;

const IDC_TEXT: usize = 230;
const IDC_CANCEL: usize = 231;
const IDC_EXECUTE: usize = 232;
const TIMER: usize = 7;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static TEXT: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone)]
struct Countdown {
    pending: automation::PendingAction,
    deadline: std::time::Instant,
    last_secs: u64,
}
static CURRENT: Mutex<Option<Countdown>> = Mutex::new(None);
static WARN_DWM_ROUNDED: AtomicBool = AtomicBool::new(false);
/// Countdown progress ratio in basis points (`0..=1000`) for the action warning card.
static ACTION_PROGRESS_BP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1000);

pub(crate) fn set_warning_dwm_rounded(rounded: bool) {
    WARN_DWM_ROUNDED.store(rounded, Ordering::SeqCst);
}

pub fn create() {
    unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        let font = crate::dpi::font(14, 400, false);
        let class_name = windows::core::w!("CandyKitActionWarning");
        let icon =
            LoadIconW(Some(instance.into()), PCWSTR(1usize as *const u16)).unwrap_or_default();
        let wc = WNDCLASSW {
            style: windows::Win32::UI::WindowsAndMessaging::CS_DROPSHADOW,
            lpfnWndProc: Some(action_wnd_proc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon,
            hbrBackground: crate::theme::elevated_brush(),
            ..Default::default()
        };
        let atom = RegisterClassW(&wc);
        if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            panic!("RegisterClassW action warning failed");
        }
        let s = crate::dpi::scale;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0),
            class_name,
            PCWSTR(wide(&crate::t_pub("app_title")).as_ptr()),
            WINDOW_STYLE(WS_POPUP.0 | WS_SYSMENU.0),
            s(600),
            s(300),
            s(400),
            s(164),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("action warning window");
        WINDOW.store(hwnd.0 as isize, Ordering::SeqCst);
        crate::ACTION_WARN_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        crate::theme::apply_to_window(hwnd);
        set_warning_dwm_rounded(crate::theme::apply_popup_chrome(hwnd));

        let text = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("STATIC"),
            windows::core::w!(""),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | 0x0080),
            s(20),
            s(18),
            s(360),
            s(72),
            Some(hwnd),
            Some(HMENU(IDC_TEXT as *mut _)),
            Some(instance.into()),
            None,
        )
        .expect("action warning text");
        let _ = SendMessageW(
            text,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        TEXT.store(text.0 as isize, Ordering::SeqCst);

        for (id, key, x) in [
            (IDC_CANCEL, "automation_cancel_once", 20),
            (IDC_EXECUTE, "automation_execute_now", 204),
        ] {
            let btn = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("BUTTON"),
                PCWSTR(wide(&crate::t_pub(key)).as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32),
                s(x),
                s(108),
                s(176),
                s(34),
                Some(hwnd),
                Some(HMENU(id as *mut _)),
                Some(instance.into()),
                None,
            )
            .expect("action warning button");
            let _ = SendMessageW(
                btn,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

pub fn show_pending() {
    let Some(pending) = crate::runtime::lock(&PENDING_ACTION).take() else {
        return;
    };
    if !pending.is_current() {
        ACTION_BUSY.store(false, Ordering::SeqCst);
        return;
    }
    *crate::runtime::lock(&CURRENT) = Some(Countdown {
        pending: pending.clone(),
        deadline: std::time::Instant::now()
            + std::time::Duration::from_secs(pending.seconds as u64),
        last_secs: pending.seconds as u64,
    });
    ACTION_BUSY.store(true, Ordering::SeqCst);
    ACTION_PROGRESS_BP.store(1000, Ordering::SeqCst);
    update_text(&pending, pending.seconds);
    unsafe {
        let hwnd = HWND(WINDOW.load(Ordering::SeqCst) as *mut _);
        for (id, key) in [
            (IDC_CANCEL, "automation_cancel_once"),
            (IDC_EXECUTE, "automation_execute_now"),
        ] {
            if let Ok(button) = GetDlgItem(Some(hwnd), id as i32) {
                let _ = SetWindowTextW(button, PCWSTR(wide(&crate::t_pub(key)).as_ptr()));
            }
        }
        layout_warning(
            hwnd,
            HWND(TEXT.load(Ordering::SeqCst) as *mut _),
            &[IDC_CANCEL, IDC_EXECUTE],
        );
        center(hwnd);
        crate::theme::apply_to_window(hwnd);
        set_warning_dwm_rounded(crate::theme::apply_popup_chrome(hwnd));
        crate::FirstFrameGate::begin(hwnd).reveal_no_activate();
        let _ = SetTimer(Some(hwnd), TIMER, 1000, None);
    }
    crate::log_line(&format!(
        "action countdown started: {} in {}s (rule {})",
        pending.action, pending.seconds, pending.rule_id
    ));
}

pub fn layout_warning(hwnd: HWND, label: HWND, buttons: &[usize]) {
    let _dpi = crate::dpi::Scope::window(hwnd);
    let s = crate::dpi::scale;
    unsafe {
        let len = GetWindowTextLengthW(label).max(0) as usize;
        let mut text = vec![0u16; len + 1];
        let count = GetWindowTextW(label, &mut text).max(0) as usize;
        let dc = GetDC(Some(label));
        if dc.is_invalid() {
            return;
        }
        let font = SendMessageW(label, WM_GETFONT, None, None);
        let old = SelectObject(dc, HGDIOBJ(font.0 as *mut _));
        let mut rect = RECT {
            right: s(360),
            ..Default::default()
        };
        DrawTextW(
            dc,
            &mut text[..count],
            &mut rect,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(Some(label), dc);

        let body = rect.bottom.max(s(52));
        let _ = MoveWindow(label, s(20), s(18), s(360), body, true);
        // Leave 24px slot between text and buttons for the 4px CandyKit red progress bar
        let btn_y = s(42) + body;
        let btn_h = s(34);
        if buttons.len() == 1 {
            if let Ok(button) = GetDlgItem(Some(hwnd), buttons[0] as i32) {
                let btn_w = s(136);
                let _ = MoveWindow(button, s(20) + s(360) - btn_w, btn_y, btn_w, btn_h, true);
            }
        } else {
            let gap = s(8);
            let total_w = s(360);
            let count = buttons.len().max(1) as i32;
            let each_w = (total_w - gap * (count - 1)) / count;
            for (index, id) in buttons.iter().enumerate() {
                if let Ok(button) = GetDlgItem(Some(hwnd), *id as i32) {
                    let x = s(20) + index as i32 * (each_w + gap);
                    let _ = MoveWindow(button, x, btn_y, each_w, btn_h, true);
                }
            }
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            s(400),
            btn_y + btn_h + s(18),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn update_text(pending: &automation::PendingAction, seconds: i32) {
    let action_label = crate::t_pub(&format!("menu_action_{}", pending.action));
    let name = pending
        .rule
        .as_ref()
        .map_or_else(|| pending.rule_id.clone(), automation::display_name);
    let text = crate::t_args(
        "automation_warning_body",
        &[&name, &action_label, &seconds.to_string()],
    );
    let w = wide(&text);
    unsafe {
        let _ = SetWindowTextW(
            HWND(TEXT.load(Ordering::SeqCst) as *mut _),
            PCWSTR(w.as_ptr()),
        );
    }
}

unsafe fn center(hwnd: HWND) {
    unsafe {
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return;
        }
        let w = wr.right - wr.left;
        let h = wr.bottom - wr.top;
        let fg = GetForegroundWindow();
        let anchor = if !fg.is_invalid() { fg } else { hwnd };
        let (x, y) = crate::display::centered_on(anchor, w, h);
        let _ = MoveWindow(hwnd, x, y, w, h, false);
    }
}

fn tick() {
    let current = crate::runtime::lock(&CURRENT).clone();
    let Some(current) = current else {
        return;
    };
    if !current.pending.is_current() {
        close(false);
        return;
    }
    let left = current
        .deadline
        .saturating_duration_since(std::time::Instant::now());
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() != 0);
    if seconds == 0 && current.last_secs > 3 {
        restart(current);
    } else if seconds == 0 {
        execute_now();
    } else {
        let mut current = current;
        current.last_secs = seconds;
        let total = (current.pending.seconds as u64).max(1);
        let bp = ((seconds.min(total) * 1000) / total) as u32;
        ACTION_PROGRESS_BP.store(bp, Ordering::SeqCst);
        *crate::runtime::lock(&CURRENT) = Some(current.clone());
        update_text(&current.pending, seconds as i32);
        unsafe {
            let hwnd = HWND(WINDOW.load(Ordering::SeqCst) as *mut _);
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn restart(current: Countdown) {
    let seconds = current.pending.seconds as u64;
    let mut current = current;
    current.deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    current.last_secs = seconds;
    *crate::runtime::lock(&CURRENT) = Some(current.clone());
    update_text(&current.pending, seconds as i32);
    crate::log_line("action countdown restarted after a time jump or resume");
}

pub fn restart_after_resume() {
    let current = crate::runtime::lock(&CURRENT).clone();
    if let Some(current) = current {
        restart(current);
    }
}

pub fn poll_escape() {
    let action_active = crate::runtime::lock(&CURRENT).is_some();
    let idle_active = crate::warning::is_active();
    if !action_active && !idle_active {
        return;
    }
    unsafe {
        if !GetFocus().is_invalid() {
            return;
        }
        let foreground = GetForegroundWindow();
        let mut foreground_pid = 0u32;
        GetWindowThreadProcessId(foreground, Some(&mut foreground_pid));
        if foreground.is_invalid() || foreground_pid != std::process::id() {
            return;
        }
        let state = GetAsyncKeyState(i32::from(VK_ESCAPE.0));
        if state as u32 & 0x8000 != 0 {
            if action_active {
                close(true);
            } else {
                crate::warning::cancel_warning("escape");
            }
        }
    }
}

fn close(cancelled: bool) {
    let current = crate::runtime::lock(&CURRENT).take();
    if current.is_none() {
        return;
    }
    unsafe {
        let hwnd = HWND(WINDOW.load(Ordering::SeqCst) as *mut _);
        let _ = KillTimer(Some(hwnd), TIMER);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    if cancelled {
        if let Some(current) = &current
            && current.pending.is_current()
            && current.pending.once_date.is_some()
        {
            automation::disable_rule_after_cancel(&current.pending.rule_id);
        }
        crate::log_line("action countdown cancelled");
    }
    ACTION_BUSY.store(false, Ordering::SeqCst);
}

fn execute_now() {
    let current = crate::runtime::lock(&CURRENT).clone();
    let Some(current) = current else {
        return;
    };
    let valid = current.pending.is_current();
    close(false);
    if valid {
        if current.pending.once_date.is_some() {
            automation::disable_rule_after_cancel(&current.pending.rule_id);
        }
        crate::log_line(&format!("action executing: {}", current.pending.action));
        crate::execute_system_action(&current.pending.action);
    }
}

unsafe extern "system" fn action_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    crate::guarded_proc(
        "action-warning",
        hwnd,
        msg,
        wparam,
        lparam,
        move || unsafe {
            match msg {
                WM_COMMAND if (wparam.0 & 0xFFFF) == IDC_CANCEL => {
                    close(true);
                    LRESULT(0)
                }
                WM_COMMAND if (wparam.0 & 0xFFFF) == IDC_EXECUTE => {
                    execute_now();
                    LRESULT(0)
                }
                WM_CLOSE => {
                    close(true);
                    LRESULT(0)
                }
                WM_TIMER if wparam.0 == TIMER => {
                    tick();
                    LRESULT(0)
                }
                WM_DRAWITEM => draw_warning_button(lparam),
                WM_PAINT => {
                    paint_warning_frame(hwnd);
                    LRESULT(0)
                }
                WM_ERASEBKGND => {
                    erase_warning_bg(hwnd, wparam);
                    LRESULT(1)
                }
                WM_CTLCOLORSTATIC => {
                    paint_warning_static(wparam, lparam);
                    LRESULT(crate::theme::elevated_brush().0 as isize)
                }
                WM_DESTROY => {
                    if crate::runtime::lock(&CURRENT).take().is_some() {
                        ACTION_BUSY.store(false, Ordering::SeqCst);
                    }
                    WINDOW.store(0, Ordering::SeqCst);
                    TEXT.store(0, Ordering::SeqCst);
                    crate::ACTION_WARN_HWND.store(0, Ordering::SeqCst);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        },
    )
}

pub fn draw_warning_button(lparam: LPARAM) -> LRESULT {
    if lparam.0 == 0 {
        return LRESULT(0);
    }
    unsafe {
        let item = &*(lparam.0 as *const DRAWITEMSTRUCT);
        let _dpi = crate::dpi::Scope::window(item.hwndItem);
        let mut text = [0u16; 128];
        let len = GetWindowTextW(item.hwndItem, &mut text);
        let caption = String::from_utf16_lossy(&text[..len.max(0) as usize]);
        let font = crate::dpi::font(13, 500, false);
        let p = crate::theme::palette();
        let pressed = (item.itemState.0 & ODS_SELECTED.0) != 0;
        let danger = item.CtlID as usize == IDC_EXECUTE;
        crate::paint::draw_warning_btn(item.hDC, &item.rcItem, font, &caption, p, danger, pressed);
        if !font.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }
    LRESULT(1)
}

pub unsafe fn paint_warning_frame(hwnd: HWND) {
    let bp = if hwnd == HWND(WINDOW.load(Ordering::SeqCst) as *mut _) {
        ACTION_PROGRESS_BP.load(Ordering::SeqCst)
    } else {
        crate::warning::progress_basis_points()
    };
    unsafe {
        let _dpi = crate::dpi::Scope::window(hwnd);
        let s = crate::dpi::scale;
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let p = crate::theme::palette();
        let _ = FillRect(hdc, &client, crate::theme::elevated_brush());

        // CandyKit v3.0 red countdown progress bar above the button row
        let bar_h = s(4).max(3);
        let bar_y = client.bottom - s(18) - s(34) - s(14) - bar_h;
        let bar_l = s(20);
        let bar_r = (client.right - s(20)).max(bar_l + 4);
        let track_color = if crate::theme::is_dark() {
            0x0022_1D33 // #331D22 (ErrorBg) in COLORREF
        } else {
            0x00EC_EBFC // #FCEBEC (ErrorBg) in COLORREF
        };
        let track_rect = RECT {
            left: bar_l,
            top: bar_y,
            right: bar_r,
            bottom: bar_y + bar_h,
        };
        crate::paint::fill_rounded_rect(
            hdc,
            &track_rect,
            (bar_h / 2).max(1),
            track_color,
            track_color,
        );
        let fill_w = (((bar_r - bar_l) as u64 * u64::from(bp.min(1000))) / 1000) as i32;
        if fill_w > 1 {
            let fill_rect = RECT {
                left: bar_l,
                top: bar_y,
                right: bar_l + fill_w,
                bottom: bar_y + bar_h,
            };
            crate::paint::fill_rounded_rect(
                hdc,
                &fill_rect,
                (bar_h / 2).max(1),
                p.danger_bg,
                p.danger_bg,
            );
        }

        if !WARN_DWM_ROUNDED.load(Ordering::SeqCst) {
            let border = CreateSolidBrush(COLORREF(p.border));
            let _ = FrameRect(hdc, &client, border);
            let _ = DeleteObject(HGDIOBJ(border.0));
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

pub unsafe fn erase_warning_bg(hwnd: HWND, wparam: WPARAM) {
    unsafe {
        let hdc = HDC(wparam.0 as *mut _);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let _ = FillRect(hdc, &client, crate::theme::elevated_brush());
    }
}

pub unsafe fn paint_warning_static(wparam: WPARAM, _lparam: LPARAM) {
    unsafe {
        let hdc = HDC(wparam.0 as *mut _);
        let p = crate::theme::palette();
        SetTextColor(hdc, COLORREF(p.text));
        SetBkColor(hdc, COLORREF(p.elevated));
    }
}

// ---- Lock-key layered card HUD (CandyKit v3.0 translucent L3 + 12px radius) ----

const LN_TIMER: usize = 2;
const SHADOW_INSET: i32 = 20;
const PILL_H: i32 = 38;
const ENTER_MS: u128 = 120;
const HOLD_MS: u128 = 1450;
const EXIT_MS: u128 = 150;
/// ~91% opaque hold phase: crisp glanceable legibility while staying lightly
/// translucent so underlying desktop content is never harshly blocked.
const HOLD_OPACITY: u8 = 232;

pub const VK_CAPITAL: i32 = 0x14;
pub const VK_NUMLOCK: i32 = 0x90;
pub const VK_SCROLL: i32 = 0x91;

static LN_WINDOW: AtomicIsize = AtomicIsize::new(0);

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
    inset: i32,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

unsafe impl Send for Surface {}

struct NoticeState {
    surface: Option<Surface>,
    shown: Option<std::time::Instant>,
    alpha: u8,
    initial_alpha: u8,
    rise: i32,
    animated: bool,
    position: (i32, i32),
    last_rendered: Option<((i32, i32), u8)>,
}

static NOTICE: Mutex<Option<NoticeState>> = Mutex::new(None);

fn notice() -> std::sync::MutexGuard<'static, Option<NoticeState>> {
    crate::runtime::lock(&NOTICE)
}

pub fn lock_create() {
    unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        let class_name = windows::core::w!("CandyKitLockNotify");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(lock_wnd_proc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let atom = RegisterClassW(&wc);
        if atom == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            panic!("RegisterClassW lock notify failed");
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(
                WS_EX_LAYERED.0
                    | WS_EX_TRANSPARENT.0
                    | WS_EX_NOACTIVATE.0
                    | WS_EX_TOPMOST.0
                    | WS_EX_TOOLWINDOW.0,
            ),
            class_name,
            windows::core::w!("CandyKit"),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("lock notify window");
        LN_WINDOW.store(hwnd.0 as isize, Ordering::SeqCst);
        crate::LOCK_NOTIFY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
    }
}

fn system_ui_face() -> String {
    unsafe {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut core::ffi::c_void),
            Default::default(),
        )
        .is_ok()
        {
            let raw = &metrics.lfMessageFont.lfFaceName;
            let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            let name = String::from_utf16_lossy(&raw[..len]);
            if !name.trim().is_empty() {
                return name;
            }
        }
    }
    "Segoe UI".to_string()
}

/// Signed distance to an axis-aligned rounded rectangle centered at `(cx, cy)`
/// with half-extents `(hw, hh)` and corner radius `r`. Negative inside.
#[inline]
fn rounded_rect_sdf(px: f64, py: f64, cx: f64, cy: f64, hw: f64, hh: f64, r: f64) -> f64 {
    let r = r.clamp(0.0, hw.min(hh));
    let dx = (px - cx).abs() - hw + r;
    let dy = (py - cy).abs() - hh + r;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

#[inline]
fn unpack_bgr(colorref: u32) -> (f64, f64, f64) {
    (
        ((colorref >> 16) & 0xFF) as f64,
        ((colorref >> 8) & 0xFF) as f64,
        (colorref & 0xFF) as f64,
    )
}

/// Renders CandyKit v3.0 translucent L3 floating HUD card (`● Caps Lock  [已开启]`)
/// using analytical subpixel SDF geometry + GDI+ `TextRenderingHintAntiAlias`
/// vector text (native `Segoe UI Semibold` for Latin key names to eliminate
/// synthetic-bold jaggies), 12px corners, 1px Outline rim, and whisper-light shadow.
fn render_surface(dpi: u32, dark: bool, on: bool, name: &str, badge: &str) -> Option<Surface> {
    let eff_dpi = (dpi * crate::dpi::text_percent() + 50) / 100;
    let scale_f = eff_dpi as f64 / 96.0;
    let scale = |v: i32| -> i32 { ((v as i64 * eff_dpi as i64 + 48) / 96) as i32 };
    let p = crate::theme::palette();

    let name_face = "Segoe UI Semibold";
    let badge_face = system_ui_face();
    let name_size = (13.5 * scale_f) as f32;
    let badge_size = (11.5 * scale_f) as f32;

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let (nw_f, _nh_f) = crate::paint::measure_aa_text(dc, name_face, name_size, 400, name);
        let (bw_f, bh_f) = crate::paint::measure_aa_text(dc, &badge_face, badge_size, 400, badge);
        let name_w = (nw_f.ceil() as i32).max(scale(40));
        let badge_tw = (bw_f.ceil() as i32).max(scale(20));
        let badge_th = (bh_f.ceil() as i32).max(scale(14));

        let pad = scale(SHADOW_INSET);
        let h_pad = scale(14);
        let dot_d = scale(8);
        let gap_dot = scale(9);
        let gap_badge = scale(10);
        let badge_px = scale(8);
        let badge_w = badge_tw + badge_px * 2;
        let badge_h = (badge_th + scale(5)).max(scale(21));
        let width = h_pad + dot_d + gap_dot + name_w + gap_badge + badge_w + h_pad;
        let height = scale(PILL_H).max(badge_h + scale(14));
        let (sw, sh) = (width + 2 * pad, height + 2 * pad);

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: sw,
                biHeight: -sh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(dc);
                return None;
            }
        };
        if bitmap.is_invalid() || bits.is_null() {
            if !bitmap.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
            }
            let _ = DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let pixels = bits as *mut u8;
        let count = (sw * sh * 4) as usize;
        let slice = std::slice::from_raw_parts_mut(pixels, count);

        // Unified semantic colors (Emerald when ON, quiet neutral when OFF,
        // system highlight pair when Windows High Contrast is active).
        let hc = crate::theme::contrast::active();
        let (dot_color, badge_bg, badge_fg) = if on {
            if hc {
                (p.accent, p.accent, p.danger_text)
            } else if dark {
                (0x009DD14D, 0x00262B17, 0x009DD14D) // #4DD19D dot, #172B26 bg, #4DD19D fg
            } else {
                (0x00557A13, 0x00EEF5E5, 0x00557A13) // #137A55 dot, #E5F5EE bg, #137A55 fg
            }
        } else {
            (p.muted, p.hover_surface, p.text2)
        };

        let dot_cx = (pad + h_pad) as f64 + dot_d as f64 * 0.5;
        let dot_cy = pad as f64 + height as f64 * 0.5;
        let dot_r = 3.6 * scale_f;

        let name_x = pad + h_pad + dot_d + gap_dot;
        let badge_x = name_x + name_w + gap_badge;
        let badge_top = pad + (height - badge_h) / 2;
        let badge_cx = badge_x as f64 + badge_w as f64 * 0.5;
        let badge_cy = badge_top as f64 + badge_h as f64 * 0.5;
        let badge_hw = badge_w as f64 * 0.5;
        let badge_hh = badge_h as f64 * 0.5;
        let badge_r = 6.0 * scale_f;

        // Pass 1: Fill opaque L3 base + analytical subpixel SDF dot & badge
        let (fb, fg, fr) = unpack_bgr(p.elevated);
        let (db, dg, dr) = unpack_bgr(dot_color);
        let (ab, ag, ar) = unpack_bgr(badge_bg);
        for y in 0..sh {
            let py = y as f64 + 0.5;
            for x in 0..sw {
                let px = x as f64 + 0.5;
                let (mut b, mut g, mut r) = (fb, fg, fr);

                let dd = (px - dot_cx).hypot(py - dot_cy) - dot_r;
                if dd < 1.0 {
                    let cov = (0.5 - dd).clamp(0.0, 1.0);
                    b = b * (1.0 - cov) + db * cov;
                    g = g * (1.0 - cov) + dg * cov;
                    r = r * (1.0 - cov) + dr * cov;
                }

                let bd = rounded_rect_sdf(px, py, badge_cx, badge_cy, badge_hw, badge_hh, badge_r);
                if bd < 1.0 {
                    let cov = (0.5 - bd).clamp(0.0, 1.0);
                    b = b * (1.0 - cov) + ab * cov;
                    g = g * (1.0 - cov) + ag * cov;
                    r = r * (1.0 - cov) + ar * cov;
                }

                let idx = ((y * sw + x) * 4) as usize;
                slice[idx] = b.round() as u8;
                slice[idx + 1] = g.round() as u8;
                slice[idx + 2] = r.round() as u8;
                slice[idx + 3] = 255;
            }
        }

        // Pass 2: Draw silky 256-level vector antialiased text with GDI+
        crate::paint::draw_aa_text(
            dc,
            name_face,
            name_size,
            400,
            name,
            (
                name_x as f32,
                pad as f32,
                (name_w + scale(4)) as f32,
                height as f32,
            ),
            p.text,
            false,
        );
        crate::paint::draw_aa_text(
            dc,
            &badge_face,
            badge_size,
            400,
            badge,
            (
                badge_x as f32,
                badge_top as f32,
                badge_w as f32,
                badge_h as f32,
            ),
            badge_fg,
            true,
        );
        let _ = GdiFlush();

        // Pass 3: Compose 12px Mineral Cobalt rounded card SDF + 1px Outline rim
        // + whisper-light soft drop shadow (premultiplied alpha).
        let (cx, cy) = (sw as f64 * 0.5, sh as f64 * 0.5);
        let (card_hw, card_hh) = (width as f64 * 0.5, height as f64 * 0.5);
        let radius = (12.0 * scale_f).min(card_hh);
        let border_w = if hc { 1.5 * scale_f } else { 1.0 * scale_f };
        let (bb, bg_, br_) = unpack_bgr(p.border);

        let (ambient_str, contact_str) = if hc {
            (0.0, 0.0)
        } else if dark {
            (0.18, 0.09)
        } else {
            (0.07, 0.035)
        };
        let ambient_sigma = 5.2 * scale_f;
        let ambient_dy = 2.6 * scale_f;
        let contact_sigma = 1.6 * scale_f;
        let contact_dy = 0.8 * scale_f;

        for y in 0..sh {
            let py = y as f64 + 0.5;
            for x in 0..sw {
                let px = x as f64 + 0.5;
                let d = rounded_rect_sdf(px, py, cx, cy, card_hw, card_hh, radius);
                let coverage = (0.5 - d).clamp(0.0, 1.0);
                let inner = (0.5 - d - border_w).clamp(0.0, 1.0);
                let rim = coverage - inner;

                let shadow = if coverage >= 1.0 || hc {
                    0.0
                } else {
                    let sd1 =
                        rounded_rect_sdf(px, py, cx, cy + ambient_dy, card_hw, card_hh, radius)
                            .max(0.0);
                    let sd2 =
                        rounded_rect_sdf(px, py, cx, cy + contact_dy, card_hw, card_hh, radius)
                            .max(0.0);
                    let s1 =
                        ambient_str * (-sd1 * sd1 / (2.0 * ambient_sigma * ambient_sigma)).exp();
                    let s2 =
                        contact_str * (-sd2 * sd2 / (2.0 * contact_sigma * contact_sigma)).exp();
                    (s1 + s2).min(0.32)
                };

                let alpha = (coverage + shadow * (1.0 - coverage)).clamp(0.0, 1.0);
                let index = ((y * sw + x) * 4) as usize;
                for (c, border_channel) in [(0usize, bb), (1, bg_), (2, br_)] {
                    let v = slice[index + c] as f64 * inner + border_channel * rim;
                    slice[index + c] = v.round().clamp(0.0, 255.0) as u8;
                }
                slice[index + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        Some(Surface {
            dc,
            bitmap,
            old,
            w: sw,
            h: sh,
            inset: pad,
        })
    }
}

impl Surface {
    unsafe fn present(&self, hwnd: HWND, position: (i32, i32), alpha: u8) -> bool {
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT {
                    x: position.0,
                    y: position.1,
                }),
                Some(&SIZE {
                    cx: self.w,
                    cy: self.h,
                }),
                Some(self.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                }),
                windows::Win32::UI::WindowsAndMessaging::ULW_ALPHA,
            )
            .is_ok()
        }
    }
}

fn lock_key_name(vk: i32) -> &'static str {
    match vk {
        VK_CAPITAL => "Caps Lock",
        VK_NUMLOCK => "Num Lock",
        _ => "Scroll Lock",
    }
}

pub(crate) fn client_area_animations() -> bool {
    unsafe {
        let mut value: i32 = 0;
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut value as *mut i32 as *mut core::ffi::c_void),
            Default::default(),
        );
        value != 0
    }
}

fn entry_progress(elapsed_ms: u128) -> f64 {
    let t = (elapsed_ms.min(ENTER_MS) as f64) / ENTER_MS as f64;
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

fn opacity_at(elapsed_ms: u128, initial: u8, animated: bool) -> u8 {
    let hold_end = ENTER_MS + HOLD_MS;
    if elapsed_ms >= hold_end + EXIT_MS {
        return 0;
    }
    if !animated {
        return HOLD_OPACITY;
    }
    if elapsed_ms < ENTER_MS {
        return initial
            + (HOLD_OPACITY.saturating_sub(initial) as f64 * entry_progress(elapsed_ms)) as u8;
    }
    if elapsed_ms > hold_end {
        let t = (elapsed_ms - hold_end) as f64 / EXIT_MS as f64;
        return (HOLD_OPACITY as f64 * (1.0 - t * t)) as u8;
    }
    HOLD_OPACITY
}

fn rise_at(elapsed_ms: u128, rise: i32, animated: bool) -> i32 {
    if !animated {
        return 0;
    }
    (rise as f64 * (1.0 - entry_progress(elapsed_ms)) + 0.5) as i32
}

fn hide_notice() {
    unsafe {
        let hwnd = HWND(LN_WINDOW.load(Ordering::SeqCst) as *mut _);
        let _ = KillTimer(Some(hwnd), LN_TIMER);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    if let Some(state) = notice().as_mut() {
        state.shown = None;
        state.alpha = 0;
        state.last_rendered = None;
    }
}

fn next_notice_delay_ms(elapsed_ms: u128, animated: bool) -> u32 {
    let hold_end = ENTER_MS + HOLD_MS;
    if !animated {
        return (hold_end + EXIT_MS).saturating_sub(elapsed_ms).max(1) as u32;
    }
    if (ENTER_MS..hold_end).contains(&elapsed_ms) {
        return (hold_end - elapsed_ms).max(1) as u32;
    }
    15
}

fn animate_notice(hwnd: HWND) {
    let (elapsed, animated, rise) = {
        let guard = notice();
        let Some(state) = guard.as_ref() else {
            return;
        };
        (
            state
                .shown
                .map(|t| t.elapsed().as_millis())
                .unwrap_or(u128::MAX),
            state.animated,
            state.rise,
        )
    };
    if elapsed >= ENTER_MS + HOLD_MS + EXIT_MS {
        hide_notice();
        return;
    }
    let (mut position, alpha, prev_rendered) = {
        let mut guard = notice();
        let Some(state) = guard.as_mut() else {
            return;
        };
        state.alpha = opacity_at(elapsed, state.initial_alpha, animated);
        (state.position, state.alpha, state.last_rendered)
    };
    position.1 += rise_at(elapsed, rise, animated);
    if prev_rendered != Some((position, alpha)) {
        let ok = notice()
            .as_ref()
            .and_then(|s| s.surface.as_ref())
            .map(|surface| unsafe { surface.present(hwnd, position, alpha) })
            .unwrap_or(false);
        if !ok {
            hide_notice();
            return;
        }
        if let Some(state) = notice().as_mut() {
            state.last_rendered = Some((position, alpha));
        }
    }
    unsafe {
        if SetTimer(
            Some(hwnd),
            LN_TIMER,
            next_notice_delay_ms(elapsed, animated),
            None,
        ) == 0
        {
            hide_notice();
        }
    }
}

pub fn show(vk: i32, on: bool) {
    unsafe {
        let hwnd = HWND(LN_WINDOW.load(Ordering::SeqCst) as *mut _);
        if hwnd.is_invalid() {
            return;
        }
        let action_warning = crate::hwnd(&crate::ACTION_WARN_HWND);
        let idle_warning = crate::warning::hwnd_of_warning();
        let any_warning_visible = (!action_warning.is_invalid()
            && IsWindowVisible(action_warning).as_bool())
            || (!idle_warning.is_invalid() && IsWindowVisible(idle_warning).as_bool());
        if any_warning_visible {
            hide_notice();
            return;
        }
        let name = lock_key_name(vk);
        let badge = crate::t_pub(if on { "lock_keys_on" } else { "lock_keys_off" });
        let foreground = GetForegroundWindow();
        let monitor = if !foreground.is_invalid() {
            MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            }
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) != monitor {
            hide_notice();
            let _ = SetWindowPos(
                hwnd,
                None,
                info.rcWork.left,
                info.rcWork.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let eff_dpi = (dpi * crate::dpi::text_percent() + 50) / 100;
        let scale = |v: i32| ((v as i64 * eff_dpi as i64 + 48) / 96) as i32;
        let Some(surface) = render_surface(dpi, crate::theme::is_dark(), on, name, &badge) else {
            hide_notice();
            return;
        };
        let (sw, sh, inset) = (surface.w, surface.h, surface.inset);
        let mut position = (
            info.rcWork.left + (info.rcWork.right - info.rcWork.left - sw) / 2,
            info.rcWork.bottom - scale(48) - sh + inset,
        );
        let max_x = (info.rcWork.right - sw).max(info.rcWork.left);
        let max_y = (info.rcWork.bottom - sh - scale(4)).max(info.rcWork.top);
        position.0 = position.0.clamp(info.rcWork.left, max_x);
        position.1 = position.1.clamp(info.rcWork.top, max_y);
        let animated = client_area_animations();
        {
            let mut guard = notice();
            let state = guard.get_or_insert_with(|| NoticeState {
                surface: None,
                shown: None,
                alpha: 0,
                initial_alpha: 0,
                rise: 0,
                animated: false,
                position: (0, 0),
                last_rendered: None,
            });
            state.surface = Some(surface);
            state.initial_alpha = state.alpha;
            state.rise = if state.alpha >= HOLD_OPACITY {
                0
            } else {
                scale(6)
            };
            state.animated = animated;
            state.position = position;
            state.last_rendered = None;
            state.shown = Some(std::time::Instant::now());
        }
        animate_notice(hwnd);
        if reveal_notice(hwnd).is_err() {
            hide_notice();
        }
    }
}

fn reveal_notice(hwnd: HWND) -> windows::core::Result<()> {
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    }
}

unsafe extern "system" fn lock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    crate::guarded_proc("lock-notify", hwnd, msg, wparam, lparam, move || unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(3),
            WM_TIMER if wparam.0 == LN_TIMER => {
                animate_notice(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                *notice() = None;
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    })
}

static LOCK_BASELINE_SEEDED: AtomicBool = AtomicBool::new(false);

pub fn reseed_lock_keys() {
    LOCK_BASELINE_SEEDED.store(false, Ordering::SeqCst);
}

fn key_toggled(vk: i32) -> i16 {
    unsafe { GetKeyState(vk) & 1 }
}

/// Polls Caps/Num/Scroll Lock on the message-pumping Win32 UI thread (`GetKeyState`
/// toggle bit requirement). Posts `WM_LOCK_NOTIFY` on transitions.
pub fn poll() {
    static LAST_STATES: Mutex<[(i32, i16); 3]> =
        Mutex::new([(VK_CAPITAL, 0), (VK_NUMLOCK, 0), (VK_SCROLL, 0)]);
    let mut last_states = crate::runtime::lock(&LAST_STATES);
    if !LOCK_BASELINE_SEEDED.swap(true, Ordering::SeqCst) {
        for (vk, last) in last_states.iter_mut() {
            *last = key_toggled(*vk);
        }
        return;
    }
    let (enabled, caps, num, scroll, skip_fs) = crate::cfg_map(|c| {
        (
            c.lock_keys_enabled,
            c.lock_keys_caps_enabled,
            c.lock_keys_num_enabled,
            c.lock_keys_scroll_enabled,
            c.lock_keys_skip_fullscreen,
        )
    });
    for (vk, last) in last_states.iter_mut() {
        let now = key_toggled(*vk);
        if now != *last {
            *last = now;
            if !enabled {
                continue;
            }
            let key_on = match *vk {
                VK_CAPITAL => caps,
                VK_NUMLOCK => num,
                _ => scroll,
            };
            if !key_on {
                continue;
            }
            if skip_fs && crate::display::foreground_is_fullscreen() {
                continue;
            }
            #[cfg(feature = "devtools")]
            crate::devtools::trace_input("lock-key state changed");
            unsafe {
                let _ = PostMessageW(
                    Some(crate::hwnd(&crate::HIDDEN)),
                    crate::WM_LOCK_NOTIFY,
                    WPARAM(*vk as usize),
                    LPARAM(isize::from(now != 0)),
                );
            }
        }
    }
}
