//! Idle-action countdown warning: the topmost no-activate popup styled with
//! CandyKit v3.0 solid L3 surface + rounded corners.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::{FirstFrameGate, popups, theme, wide};

pub(crate) const IDC_WARN_TEXT: usize = 130;
pub(crate) const IDC_WARN_CANCEL: usize = 131;
const WARN_TIMER: usize = 2;

pub(crate) static WARNING: AtomicIsize = AtomicIsize::new(0);
static WARN_TEXT: AtomicIsize = AtomicIsize::new(0);
static WARNING_ACTIVE: AtomicBool = AtomicBool::new(false);
static WARN_SECONDS_LEFT: AtomicI32 = AtomicI32::new(0);
static WARN_SECONDS_TOTAL: AtomicI32 = AtomicI32::new(30);
pub(crate) static WARNING_PREVIEW_SESSION: AtomicBool = AtomicBool::new(false);
static WARN_ACTION: Mutex<String> = Mutex::new(String::new());

fn hwnd(slot: &AtomicIsize) -> HWND {
    HWND(slot.load(Ordering::SeqCst) as *mut _)
}

pub(crate) fn hwnd_of_warning() -> HWND {
    hwnd(&WARNING)
}

fn scale(v: i32) -> i32 {
    crate::dpi::scale(v)
}

fn t(key: &str) -> String {
    crate::t_pub(key)
}

pub(crate) unsafe fn ensure_created() {
    unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        let font = crate::dpi::font(14, 400, false);
        let warning = CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0),
            w!("CandyKitIdleWarning"),
            w!("CandyKit"),
            WINDOW_STYLE(WS_POPUP.0 | WS_SYSMENU.0),
            scale(600),
            scale(300),
            scale(400),
            scale(164),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("warning window");
        WARNING.store(warning.0 as isize, Ordering::SeqCst);
        theme::apply_to_window(warning);
        popups::set_warning_dwm_rounded(theme::apply_popup_chrome(warning));

        let warn_text = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | 0x0080),
            scale(20),
            scale(18),
            scale(360),
            scale(72),
            Some(warning),
            Some(HMENU(IDC_WARN_TEXT as *mut _)),
            Some(instance.into()),
            None,
        )
        .expect("warning text");
        let _ = SendMessageW(
            warn_text,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        WARN_TEXT.store(warn_text.0 as isize, Ordering::SeqCst);

        let warn_cancel = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            PCWSTR(wide(&t("common_cancel")).as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_OWNERDRAW as u32),
            scale(244),
            scale(108),
            scale(136),
            scale(34),
            Some(warning),
            Some(HMENU(IDC_WARN_CANCEL as *mut _)),
            Some(instance.into()),
            None,
        )
        .expect("warning cancel");
        let _ = SendMessageW(
            warn_cancel,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

pub(crate) unsafe extern "system" fn warning_proc(
    hwnd_: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    crate::guarded_proc("warning", hwnd_, msg, wparam, lparam, move || unsafe {
        match msg {
            WM_COMMAND if (wparam.0 & 0xFFFF) == IDC_WARN_CANCEL => {
                cancel_warning("user");
                LRESULT(0)
            }
            WM_CLOSE => {
                cancel_warning("user");
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == WARN_TIMER => {
                tick_warning();
                LRESULT(0)
            }
            WM_DRAWITEM => popups::draw_warning_button(lparam),
            WM_PAINT => {
                popups::paint_warning_frame(hwnd_);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                popups::erase_warning_bg(hwnd_, wparam);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                popups::paint_warning_static(wparam, lparam);
                LRESULT(theme::elevated_brush().0 as isize)
            }
            _ => DefWindowProcW(hwnd_, msg, wparam, lparam),
        }
    })
}

pub(crate) fn show_warning() {
    if !WARNING_PREVIEW_SESSION.load(Ordering::SeqCst) {
        crate::sample_idle_clock();
        let countdown =
            crate::runtime::lock(&crate::IDLE_CLOCK).countdown(std::time::Instant::now());
        let Some((seconds, action)) = countdown else {
            return;
        };
        WARN_SECONDS_LEFT.store(seconds as i32, Ordering::SeqCst);
        WARN_SECONDS_TOTAL.store((seconds as i32).max(1), Ordering::SeqCst);
        *crate::runtime::lock(&WARN_ACTION) = action;
    } else {
        let left = WARN_SECONDS_LEFT.load(Ordering::SeqCst).max(1);
        WARN_SECONDS_TOTAL.store(left, Ordering::SeqCst);
    }
    WARNING_ACTIVE.store(true, Ordering::SeqCst);
    if WARN_SECONDS_LEFT.load(Ordering::SeqCst) == 0 {
        tick_warning();
        return;
    }
    update_warning_text(WARN_SECONDS_LEFT.load(Ordering::SeqCst));
    unsafe {
        let warning = hwnd(&WARNING);
        if let Ok(cancel) = GetDlgItem(Some(warning), IDC_WARN_CANCEL as i32) {
            let w = wide(&t("common_cancel"));
            let _ = SetWindowTextW(cancel, PCWSTR(w.as_ptr()));
        }
        popups::layout_warning(warning, hwnd(&WARN_TEXT), &[IDC_WARN_CANCEL]);
        center_on_screen(warning);
        theme::apply_to_window(warning);
        popups::set_warning_dwm_rounded(theme::apply_popup_chrome(warning));
        FirstFrameGate::begin(warning).reveal_no_activate();
        let _ = SetTimer(Some(warning), WARN_TIMER, 1000, None);
    }
    crate::log_line("idle warning shown");
}

pub(crate) fn update_warning_text(seconds: i32) {
    let action = t(&format!(
        "menu_action_{}",
        crate::runtime::lock(&WARN_ACTION).clone()
    ));
    let text = crate::t_args("msg_idle_warning", &[&action, &seconds.to_string()]);
    let w = wide(&text);
    unsafe {
        let _ = SetWindowTextW(hwnd(&WARN_TEXT), PCWSTR(w.as_ptr()));
    }
}

fn center_on_screen(hwnd_: HWND) {
    unsafe {
        let mut wr = RECT::default();
        if GetWindowRect(hwnd_, &mut wr).is_err() {
            return;
        }
        let width = wr.right - wr.left;
        let height = wr.bottom - wr.top;
        let anchor = GetForegroundWindow();
        let (x, y) = crate::display::centered_on(anchor, width, height);
        let _ = MoveWindow(hwnd_, x, y, width, height, false);
    }
}

pub(crate) fn is_active() -> bool {
    WARNING_ACTIVE.load(Ordering::SeqCst)
}

pub(crate) fn active_seconds_left() -> Option<i32> {
    if !WARNING_ACTIVE.load(Ordering::SeqCst) {
        return None;
    }
    let left = WARN_SECONDS_LEFT.load(Ordering::SeqCst);
    (left > 0).then_some(left)
}

pub(crate) fn progress_basis_points() -> u32 {
    let total = WARN_SECONDS_TOTAL.load(Ordering::SeqCst).max(1) as u64;
    let left = WARN_SECONDS_LEFT.load(Ordering::SeqCst).max(0) as u64;
    ((left.min(total) * 1000) / total) as u32
}

pub(crate) fn tick_warning() {
    if !WARNING_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let (left, action) = if WARNING_PREVIEW_SESSION.load(Ordering::SeqCst) {
        (
            WARN_SECONDS_LEFT.fetch_sub(1, Ordering::SeqCst) - 1,
            crate::runtime::lock(&WARN_ACTION).clone(),
        )
    } else {
        crate::sample_idle_clock();
        let countdown =
            crate::runtime::lock(&crate::IDLE_CLOCK).countdown(std::time::Instant::now());
        let Some((seconds, action)) = countdown else {
            hide_warning("session no longer active");
            return;
        };
        (seconds as i32, action)
    };
    if left <= 0 {
        cancel_warning("timeout");
        crate::log_line("idle action executing");
        crate::execute_system_action(&action);
    } else {
        WARN_SECONDS_LEFT.store(left, Ordering::SeqCst);
        *crate::runtime::lock(&WARN_ACTION) = action;
        update_warning_text(left);
        unsafe {
            let _ =
                windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd(&WARNING)), None, false);
        }
    }
}

pub(crate) fn cancel_warning(reason: &str) {
    crate::runtime::lock(&crate::IDLE_CLOCK).restart(std::time::Instant::now());
    WARNING_PREVIEW_SESSION.store(false, Ordering::SeqCst);
    hide_warning(reason);
}

pub(crate) fn hide_warning(reason: &str) {
    if !WARNING_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    unsafe {
        let warning = hwnd(&WARNING);
        let _ = KillTimer(Some(warning), WARN_TIMER);
        let _ = ShowWindow(warning, SW_HIDE);
    }
    crate::log_line(&format!("idle warning closed ({reason})"));
}

#[cfg(feature = "devtools")]
pub fn popups_show_warning_preview() {
    WARNING_PREVIEW_SESSION.store(true, Ordering::SeqCst);
    *crate::runtime::lock(&WARN_ACTION) = crate::cfg_map(|c| c.idle_action.clone());
    WARNING_ACTIVE.store(true, Ordering::SeqCst);
    WARN_SECONDS_LEFT.store(10, Ordering::SeqCst);
    show_warning();
}
