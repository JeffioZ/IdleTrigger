//! Countdown state for automation actions (rendered by `ui::countdown`) and
//! retained Win32 layered lock-key HUD (`UpdateLayeredWindow` per-pixel alpha,
//! polled on the message-pumping Win32 UI thread via `GetKeyState` 50ms timer).
#![allow(clippy::manual_dangling_ptr)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetMonitorInfoW, HBITMAP, HDC,
    HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, GetKeyState, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
    HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, NONCLIENTMETRICSW, PostMessageW,
    RegisterClassW, SPI_GETCLIENTAREAANIMATION, SPI_GETNONCLIENTMETRICS, SW_HIDE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetTimer, SetWindowPos, ShowWindow,
    SystemParametersInfoW, UpdateLayeredWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROY,
    WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::automation::{self, ACTION_BUSY, PENDING_ACTION};
use crate::ui::countdown::{CountdownKind, CountdownSnapshot};

#[derive(Clone)]
struct Countdown {
    pending: automation::PendingAction,
    deadline: std::time::Instant,
    last_secs: u64,
}
static CURRENT: Mutex<Option<Countdown>> = Mutex::new(None);

pub fn is_action_active() -> bool {
    crate::runtime::lock(&CURRENT).is_some()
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
    unsafe {
        let _ = SetTimer(
            Some(crate::hwnd(&crate::HIDDEN)),
            crate::ACTION_WARN_TIMER,
            1000,
            None,
        );
    }
    crate::ui::open_countdown(CountdownKind::Action);
    crate::log_line(&format!(
        "action countdown started: {} in {}s (rule {})",
        pending.action, pending.seconds, pending.rule_id
    ));
}

pub(crate) fn action_snapshot() -> Option<CountdownSnapshot> {
    let current = crate::runtime::lock(&CURRENT).clone()?;
    let action_key = current.pending.action.clone();
    let action_label = crate::t_pub(&format!("menu_action_{action_key}"));
    let name = current
        .pending
        .rule
        .as_ref()
        .map_or_else(|| current.pending.rule_id.clone(), automation::display_name);
    let rem_ms = current
        .deadline
        .saturating_duration_since(std::time::Instant::now())
        .as_millis();
    let total_ms = (current.pending.seconds.max(1) as f64) * 1000.0;
    let secs = rem_ms.div_ceil(1000).clamp(1, u128::from(u32::MAX)) as u32;
    let progress = (rem_ms as f64 / total_ms).clamp(0.0, 1.0);
    Some(CountdownSnapshot {
        action: action_key,
        title: crate::t_args("countdown_title", &[&action_label]),
        subtitle: crate::t_args("countdown_action_sub", &[&name]),
        remaining_pill: crate::t_args("countdown_remaining", &[&secs.to_string()]),
        progress,
        cancel_label: crate::t_pub("automation_cancel_once"),
        execute_label: Some(crate::t_args("countdown_run_named", &[&action_label])),
    })
}

pub fn tick_action() {
    let current = crate::runtime::lock(&CURRENT).clone();
    let Some(current) = current else {
        return;
    };
    if !current.pending.is_current() {
        close_action(false);
        return;
    }
    let left = current
        .deadline
        .saturating_duration_since(std::time::Instant::now());
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() != 0);
    if seconds == 0 && current.last_secs > 3 {
        restart(current);
    } else if seconds == 0 {
        execute_action_now();
    } else {
        let mut current = current;
        current.last_secs = seconds;
        *crate::runtime::lock(&CURRENT) = Some(current);
        crate::ui::notify_refresh();
    }
}

fn restart(current: Countdown) {
    let seconds = current.pending.seconds as u64;
    let mut current = current;
    current.deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    current.last_secs = seconds;
    *crate::runtime::lock(&CURRENT) = Some(current);
    crate::ui::notify_refresh();
    crate::log_line("action countdown restarted after a time jump or resume");
}

pub fn restart_after_resume() {
    let current = crate::runtime::lock(&CURRENT).clone();
    if let Some(current) = current {
        restart(current);
    }
}

pub fn poll_escape() {
    let action_active = is_action_active();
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
                cancel_action();
            } else {
                crate::warning::cancel_warning("escape");
            }
        }
    }
}

pub fn cancel_action() {
    close_action(true);
}

fn close_action(cancelled: bool) {
    let current = crate::runtime::lock(&CURRENT).take();
    if current.is_none() {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(crate::hwnd(&crate::HIDDEN)), crate::ACTION_WARN_TIMER);
    }
    crate::ui::close_countdown(CountdownKind::Action);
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

pub fn execute_action_now() {
    let current = crate::runtime::lock(&CURRENT).clone();
    let Some(current) = current else {
        return;
    };
    let valid = current.pending.is_current();
    close_action(false);
    if valid {
        if current.pending.once_date.is_some() {
            automation::disable_rule_after_cancel(&current.pending.rule_id);
        }
        crate::log_line(&format!("action executing: {}", current.pending.action));
        crate::execute_system_action(&current.pending.action);
    }
}

// ---- Lock-key layered capsule HUD (CandyKit v3.0 translucent L3 concentric pill) ----

const LN_TIMER: usize = 2;
const SHADOW_INSET: i32 = 22;
const PILL_H: i32 = 38;
const ENTER_MS: u128 = 120;
const HOLD_MS: u128 = 1450;
const EXIT_MS: u128 = 150;
/// ~92.5% opaque hold phase: keeps an airy floating-OSD translucency while
/// preserving crisp legibility for key names and status badges.
const HOLD_OPACITY: u8 = 236;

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

/// Alpha-blends a tightly cropped glyph coverage mask onto an opaque BGRA buffer,
/// applying `cpui-render`'s exact dark/light text coverage gamma curve
/// (`1 - (1 - cov)^exp`, 1.25 dark / 1.10 light) so stroke weight matches the
/// main `cpui` window 1:1.
#[allow(clippy::too_many_arguments)]
fn blend_text_mask(
    slice: &mut [u8],
    sw: i32,
    sh: i32,
    mask: &crate::paint::TextMask,
    dst_x: i32,
    dst_y: i32,
    colorref: u32,
    dark: bool,
) {
    let (tb, tg, tr) = unpack_bgr(colorref);
    let exponent = if dark { 1.25 } else { 1.1 };
    for my in 0..mask.h {
        let y = dst_y + my;
        if y < 0 || y >= sh {
            continue;
        }
        let m_row = (my * mask.w) as usize;
        let d_row = (y * sw * 4) as usize;
        for mx in 0..mask.w {
            let a = mask.alpha[m_row + mx as usize];
            if a == 0 {
                continue;
            }
            let x = dst_x + mx;
            if x < 0 || x >= sw {
                continue;
            }
            let raw = a as f64 / 255.0;
            let cov = 1.0 - (1.0 - raw).powf(exponent);
            let inv = 1.0 - cov;
            let idx = d_row + (x as usize) * 4;
            slice[idx] = (slice[idx] as f64 * inv + tb * cov).round() as u8;
            slice[idx + 1] = (slice[idx + 1] as f64 * inv + tg * cov).round() as u8;
            slice[idx + 2] = (slice[idx + 2] as f64 * inv + tr * cov).round() as u8;
        }
    }
}

/// Renders CandyKit v3.0 L3 floating HUD card (`● Caps Lock  (已开启)`) using
/// analytical subpixel SDF geometry + tightly cropped GDI+ antialiased glyph
/// masks so Latin and CJK text optically dead-center with the status dot and
/// full-capsule badge (matching `hud_page.rs` preview 1:1).
fn render_surface(dpi: u32, dark: bool, on: bool, name: &str, badge: &str) -> Option<Surface> {
    let eff_dpi = (dpi * crate::dpi::text_percent() + 50) / 100;
    let scale_f = eff_dpi as f64 / 96.0;
    let scale = |v: i32| -> i32 { ((v as i64 * eff_dpi as i64 + 48) / 96) as i32 };
    let p = crate::theme::palette();

    let name_face = "Segoe UI Semibold";
    let badge_face = system_ui_face();
    // Aligned to DESIGN.md's 6-step scale: FS_CARD (13.5px) for key title,
    // FS_META (11.0px) for CJK status badges (optical match to Latin FS_SUB 11.5px).
    let name_size = (13.5 * scale_f) as f32;
    let badge_size = (if badge.is_ascii() { 11.5 } else { 11.0 } * scale_f) as f32;

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let name_mask = crate::paint::rasterize_aa_text(dc, name_face, name_size, 600, name);
        // Reference cap-only mask (`"CL"`) gives the exact cap-top..baseline
        // span in the same scratch coordinates so descenders (like `'p'` in
        // `"Caps Lock"`) never push the title upward off the card centerline.
        let name_cap_ref = crate::paint::rasterize_aa_text(dc, name_face, name_size, 600, "CL");
        let badge_mask = crate::paint::rasterize_aa_text(dc, &badge_face, badge_size, 400, badge);
        let name_w = name_mask.as_ref().map_or(scale(48), |m| m.w);
        let badge_tw = badge_mask.as_ref().map_or(scale(24), |m| m.w);
        let badge_th = badge_mask.as_ref().map_or(scale(12), |m| m.h);

        let pad = scale(SHADOW_INSET);
        let dot_d = scale(8);
        let gap_dot = scale(8);
        let gap_badge = scale(12);
        let badge_px = scale(8);
        let badge_w = badge_tw + badge_px * 2;
        let badge_h = (badge_th + scale(8)).max(scale(22));
        let height = scale(PILL_H).max(badge_h + scale(14));
        // True concentric capsule ends: dot centered on left semicircle center
        // (`left_pad + dot_d/2 == height/2`) and uniform top/bottom/right margin
        // around the right inner pill (`badge_r + right_pad == height/2`).
        let left_pad = ((height - dot_d) / 2).max(scale(14));
        let right_pad = ((height - badge_h) / 2).max(scale(8));
        let width = left_pad + dot_d + gap_dot + name_w + gap_badge + badge_w + right_pad;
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

        // Unified semantic colors (Emerald when ON, elevated neutral badge when
        // OFF matching `cpui::Badge`, system highlight pair in High Contrast).
        let hc = crate::theme::contrast::active();
        let (dot_color, badge_bg, badge_fg) = if on {
            if hc {
                (p.accent, p.accent, p.danger_text)
            } else if dark {
                (0x00AAE05C, 0x00404A24, 0x00AEE362) // #5CE0AA dot, #244A40 lifted emerald bg, #62E3AE fg
            } else {
                (0x00557A13, 0x00E8F2DC, 0x00507311) // #137A55 dot, #DCF2E8 bg, #117350 fg
            }
        } else if hc {
            (p.muted, p.hover_surface, p.text2)
        } else if dark {
            (p.muted, 0x0044362F, 0x00CBBCB2) // #2F3644 elevated pill, #B2BCCB fg
        } else {
            (p.muted, p.hover_surface, p.text2)
        };

        let dot_cx = (pad + left_pad) as f64 + dot_d as f64 * 0.5;
        let dot_cy = pad as f64 + height as f64 * 0.5;
        let dot_r = 3.8 * scale_f;

        let name_x = pad + left_pad + dot_d + gap_dot;
        let badge_x = name_x + name_w + gap_badge;
        let badge_cx = badge_x as f64 + badge_w as f64 * 0.5;
        let badge_cy = dot_cy;
        let badge_hw = badge_w as f64 * 0.5;
        let badge_hh = badge_h as f64 * 0.5;
        let badge_r = badge_hh;

        // Pass 1: Fill opaque L3 base + analytical subpixel SDF dot & full-capsule badge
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

        // Pass 2: Composite tightly cropped antialiased glyph masks at exact optical centers
        if let Some(mask) = &name_mask {
            let cap_center_in_mask = if let Some(cap) = &name_cap_ref {
                (cap.origin_y - mask.origin_y) as f64 + cap.h as f64 * 0.5
            } else {
                mask.h as f64 * 0.5
            };
            let ny = pad + (height as f64 * 0.5 - cap_center_in_mask).round() as i32;
            blend_text_mask(slice, sw, sh, mask, name_x, ny, p.text, dark);
        }
        if let Some(mask) = &badge_mask {
            let bx = (badge_cx - mask.w as f64 * 0.5).round() as i32;
            let by = (badge_cy - mask.h as f64 * 0.5).round() as i32;
            blend_text_mask(slice, sw, sh, mask, bx, by, badge_fg, dark);
        }

        // Pass 3: Compose concentric full-capsule Mineral Cobalt HUD SDF + 1px
        // Outline rim + cool-navy (#0B0F19) dual-layer soft drop shadow (premultiplied).
        let (cx, cy) = (sw as f64 * 0.5, sh as f64 * 0.5);
        let (card_hw, card_hh) = (width as f64 * 0.5, height as f64 * 0.5);
        let radius = card_hh;
        let border_w = if hc { 1.5 * scale_f } else { 1.0 * scale_f };
        let rim_color = if !hc && dark { 0x004F3E36 } else { p.border };
        let (bb, bg_, br_) = unpack_bgr(rim_color);
        let (sb, sg, sr) = unpack_bgr(0x0019_0F0B); // #0B0F19 cool navy shadow

        let (ambient_str, contact_str) = if hc {
            (0.0, 0.0)
        } else if dark {
            (0.24, 0.12)
        } else {
            (0.095, 0.055)
        };
        let ambient_sigma = 5.6 * scale_f;
        let ambient_dy = 2.8 * scale_f;
        let contact_sigma = 1.8 * scale_f;
        let contact_dy = 1.0 * scale_f;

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
                    (s1 + s2).min(0.36)
                };

                let shadow_w = shadow * (1.0 - coverage);
                let alpha = (coverage + shadow_w).clamp(0.0, 1.0);
                let alpha_u8 = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                let index = ((y * sw + x) * 4) as usize;
                for (c, border_channel, shadow_channel) in
                    [(0usize, bb, sb), (1, bg_, sg), (2, br_, sr)]
                {
                    let v = slice[index + c] as f64 * inner
                        + border_channel * rim
                        + shadow_channel * shadow_w;
                    slice[index + c] = (v.round().clamp(0.0, 255.0) as u8).min(alpha_u8);
                }
                slice[index + 3] = alpha_u8;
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
        let any_warning_visible = is_action_active() || crate::warning::is_active();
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
