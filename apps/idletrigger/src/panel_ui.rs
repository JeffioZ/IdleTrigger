//! Control-panel painting, dynamic layout, and monitor positioning.
//!
//! Extracted from `main.rs` so panel visuals and row geometry live in one
//! focused module, while keeping control-ID ownership and runtime state in the
//! crate root.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{HDC, HFONT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetDlgItem, GetWindowRect, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowPos, ShowWindow,
};

use crate::kit::layout::{
    CARD_GAP, CARD_PAD_X, CHIP_H, GAP, LINK_BOX_H, PAD, SECTION_H, SUBTITLE_H,
};
use crate::panel_controls::{measured_text_width, set_control_text};
use crate::{
    IDC_APPEARANCE, IDC_AUTOMATION, IDC_AUTOMATION_NEW, IDC_CARD_BASE, IDC_CTX_BUTTON,
    IDC_EXIT_BUTTON, IDC_FOOTER_VERSION, IDC_IDLE, IDC_MANAGE_BUTTON, IDC_NOSLEEP,
    IDC_NOSLEEP_TIMED_1H, IDC_NOSLEEP_TIMED_2H, IDC_NOSLEEP_TIMED_30M, IDC_NOSLEEP_TIMED_CANCEL,
    IDC_ROW_LABEL_BASE, IDC_SCREEN_ENABLE, IDC_SETTINGS_BUTTON, IDC_THEME_ENABLE, IDC_THEME_REPAIR,
    IDC_THEME_SNOOZE_1H, IDC_THEME_SNOOZE_30M, IDC_THEME_SNOOZE_CANCEL, IDC_THEME_SNOOZE_MORNING,
    IDC_THEME_SWITCH, IDC_UPDATE_BUTTON, IDC_UPDATE_NOTES_LINK, LBL_AUTOMATION_SUMMARY,
    LBL_POWER_SUMMARY, LBL_THEME_SCHEDULE, PANEL, PANEL_CLIENT_HEIGHT, PANEL_CLIENT_WIDTH,
    SNOOZE_ARMED_CHIP, STATIC_SECTION_BASE, STATIC_SUBTITLE_BASE, TIMED_ARMED_CHIP, accessibility,
    automation, cfg_map, display, dpi, effective_power_state, hwnd, make_font, nativeform, paint,
    scale, selfupdate, switch_animation_progress, t, theme, theme_engine, timed_nosleep_state,
    update_action_caption, viewport, warning, window_text,
};

// ---- Panel fonts & titles ------------------------------------------------

/// Go panel.create: "IdleTrigger" or "IdleTrigger v{version}".
pub(crate) fn panel_title_text() -> String {
    // Version lives on the More card now; the header title stays bare.
    "IdleTrigger".to_string()
}

pub(crate) fn panel_font_body() -> HFONT {
    make_font(14, 400)
}

pub(crate) fn panel_font_section() -> HFONT {
    make_font(14, 700)
}

/// Quiet meta text (footer version tag): regular weight, subtitle size.
pub(crate) fn panel_font_meta() -> HFONT {
    make_font(12, 400)
}

pub(crate) fn panel_font_subtitle() -> HFONT {
    make_font(12, 600)
}

/// Status lines use regular weight so they read a step quieter than the
/// semibold action links sharing their rows.
pub(crate) fn panel_font_status() -> HFONT {
    make_font(12, 400)
}

// ---- Control classification & state helpers ------------------------------

/// Every quiet chip on the panel: the power strip's timed presets, the theme
/// strip's snooze presets and instant switch, and the More card's footer row
/// — one draw path (the exit chip alone overrides to danger ink).
pub(crate) fn is_chip_id(id: usize) -> bool {
    matches!(
        id,
        IDC_NOSLEEP_TIMED_30M
            | IDC_NOSLEEP_TIMED_1H
            | IDC_NOSLEEP_TIMED_2H
            | IDC_THEME_SNOOZE_30M
            | IDC_THEME_SNOOZE_1H
            | IDC_THEME_SNOOZE_MORNING
            | IDC_THEME_SWITCH
            | IDC_SETTINGS_BUTTON
            | IDC_CTX_BUTTON
            | IDC_EXIT_BUTTON
    )
}

/// Action links on section header rows (owner-draw buttons drawn as
/// hyperlinks so they keep native input, tab order, and accessibility).
pub(crate) fn is_link_id(id: usize) -> bool {
    matches!(
        id,
        IDC_NOSLEEP_TIMED_CANCEL
            | IDC_THEME_SNOOZE_CANCEL
            | IDC_MANAGE_BUTTON
            | IDC_AUTOMATION_NEW
            | IDC_THEME_REPAIR
            | IDC_APPEARANCE
            | IDC_UPDATE_BUTTON
            | IDC_UPDATE_NOTES_LINK
    )
}

/// The instant-action theme chip names the side it will switch to.
pub(crate) fn theme_switch_chip_label() -> String {
    if theme::is_dark() {
        t("theme_switch_to_light")
    } else {
        t("theme_switch_to_dark")
    }
}

/// Whether this chip's preset is the armed one in its row.
pub(crate) fn chip_armed(id: usize) -> bool {
    match id {
        IDC_NOSLEEP_TIMED_30M | IDC_NOSLEEP_TIMED_1H | IDC_NOSLEEP_TIMED_2H => {
            TIMED_ARMED_CHIP.load(Ordering::SeqCst) == id
        }
        IDC_THEME_SNOOZE_30M | IDC_THEME_SNOOZE_1H | IDC_THEME_SNOOZE_MORNING => {
            SNOOZE_ARMED_CHIP.load(Ordering::SeqCst) == id
        }
        _ => false,
    }
}

/// Semantic on/off state for the owner-drawn toggles (Go p.toggles).
pub(crate) fn toggle_value(id: usize) -> bool {
    match id {
        IDC_NOSLEEP => cfg_map(|c| c.nosleep_enabled),
        IDC_IDLE => cfg_map(|c| c.idle_enabled),
        IDC_AUTOMATION => cfg_map(|c| c.automation_enabled),
        IDC_THEME_ENABLE => cfg_map(|c| c.theme_switch_enabled),
        IDC_SCREEN_ENABLE => cfg_map(|c| c.lock_keys_enabled),
        _ => false,
    }
}

// ---- Owner-draw painting -------------------------------------------------

/// WM_DRAWITEM dispatcher for the panel (Go drawItemBuffered).
pub(crate) fn draw_panel_item(item: &nativeform::DrawItem) {
    // Buffered blit first (Go drawItemBuffered); fall back to direct paint.
    unsafe {
        if nativeform::draw_buffered(item.dc, &item.bounds, |dc, bounds| {
            draw_panel_item_impl(item, dc, bounds);
        }) {
            return;
        }
        draw_panel_item_impl(item, item.dc, &item.bounds);
    }
}

fn draw_panel_item_impl(item: &nativeform::DrawItem, dc: HDC, bounds: &RECT) {
    let p = theme::palette();
    let scale = scale(96);
    let id = item.control_id as usize;
    let label = window_text(item.control);
    unsafe {
        if (STATIC_SECTION_BASE..STATIC_SECTION_BASE + 9).contains(&id) {
            draw_section_static(dc, bounds, id - STATIC_SECTION_BASE, &label, p, scale);
        } else if (STATIC_SUBTITLE_BASE..STATIC_SUBTITLE_BASE + 9).contains(&id) {
            draw_subtitle_static(
                dc,
                bounds,
                &label,
                p,
                subtitle_dot_color(item.control, p),
                scale,
            );
        } else if (IDC_CARD_BASE..IDC_CARD_BASE + 9).contains(&id) {
            // Section card face: the rounded surface that groups its rows.
            paint::draw_surface(
                dc,
                bounds,
                p.window_bg,
                p.surface,
                p.subtle_border,
                paint::control_radius(),
            );
        } else if (IDC_ROW_LABEL_BASE..IDC_ROW_LABEL_BASE + 9).contains(&id) {
            paint::draw_row_label(dc, bounds, panel_font_body(), &label, p, p.surface);
        } else if matches!(
            id,
            IDC_NOSLEEP | IDC_IDLE | IDC_AUTOMATION | IDC_THEME_ENABLE | IDC_SCREEN_ENABLE
        ) {
            // Right-aligned pill switches for label-left rows.
            let mut state = nativeform::control_state(item.control, item.state);
            state.active = toggle_value(id);
            accessibility::check(item.control, state.active);
            let progress = switch_animation_progress(item.control);
            paint::draw_switch(dc, bounds, p, p.surface, state, scale, progress);
        } else if id == IDC_FOOTER_VERSION {
            // Muted meta text, regular weight, on the card face. The fill is
            // mandatory: the buffered blit's bitmap starts black, and every
            // other static arm paints its own background first.
            paint::fill_rect(dc, bounds, p.surface);
            paint::draw_label(dc, bounds, panel_font_meta(), &label, p.muted, false, 0, 0);
        } else if is_chip_id(id) {
            // One quiet-chip grammar for every chip: normal ink at rest,
            // tinted hover, deeper press, accent outline while an armed
            // preset runs. The exit chip alone overrides to the danger ink
            // family so the destructive action stays flagged.
            let mut state = nativeform::control_state(item.control, item.state);
            // The armed preset keeps an accent outline until it expires.
            state.active = chip_armed(id);
            accessibility::clear(item.control);
            let mut ink = *p;
            if id == IDC_EXIT_BUTTON {
                ink.text2 = p.danger_surface_text;
                // danger_text is the white label for FILLED danger buttons —
                // on the light hover tint it vanishes. The red surface ink
                // stays legible in every state.
                ink.text = p.danger_surface_text;
                ink.border = p.danger_border;
                // The quiet grammar takes its pressed border from `accent`
                // Pressed uses ink.link on non-emphasis chips (and
                // accent_pressed on emphasis) — override all three so pressing
                // Exit never flashes accent blue.
                ink.accent = p.danger_pressed;
                ink.link = p.danger_pressed;
                ink.accent_pressed = p.danger_pressed;
                ink.focus = p.danger_border;
            }
            paint::draw_chip(
                dc,
                bounds,
                panel_font_body(),
                &label,
                &ink,
                p.surface,
                state,
                paint::control_radius(),
                id == IDC_THEME_SWITCH,
            );
        } else if is_link_id(id) {
            let state = nativeform::control_state(item.control, item.state);
            let mut ink = *p;
            if id == IDC_UPDATE_NOTES_LINK {
                // Secondary half of the update pair: muted ink that still
                // reads as a link (underline on approach), stepping up in
                // emphasis toward the press while the action link stays the
                // primary.
                ink.link = p.muted;
                ink.link_hover = p.text2;
                ink.link_pressed = p.text;
            }
            paint::draw_text_link(
                dc,
                bounds,
                panel_font_subtitle(),
                &label,
                &ink,
                p.window_bg,
                state,
                scale,
            );
        } else {
            let state = nativeform::control_state(item.control, item.state);
            paint::draw_button(
                dc,
                bounds,
                panel_font_body(),
                &label,
                p,
                p.window_bg,
                state,
                paint::control_radius(),
            );
        }
    }
}

/// Section group label: small secondary text, separated from neighbors by
/// whitespace alone. High contrast keeps the old accent bar and divider —
/// with no color gradation available, the extra structure is the only
/// grouping cue that survives.
unsafe fn draw_section_static(
    dc: HDC,
    bounds: &RECT,
    section_index: usize,
    label: &str,
    p: &theme::Palette,
    scale: i32,
) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi as gdi;
    paint::fill_rect(dc, bounds, p.window_bg);
    let high_contrast = crate::theme_contrast::palette().is_some();
    let font = if high_contrast {
        panel_font_section()
    } else {
        panel_font_subtitle()
    };
    let color = if high_contrast { p.text } else { p.text2 };
    let mut text: Vec<u16> = label.encode_utf16().collect();
    if text.is_empty() {
        return;
    }
    let mut measured = *bounds;
    unsafe {
        gdi::SetTextColor(dc, COLORREF(color));
        gdi::SetBkMode(dc, gdi::TRANSPARENT);
        let old = gdi::SelectObject(dc, gdi::HGDIOBJ(font.0));
        let _ = gdi::DrawTextW(
            dc,
            &mut text,
            &mut measured,
            gdi::DT_LEFT
                | gdi::DT_VCENTER
                | gdi::DT_SINGLELINE
                | gdi::DT_NOPREFIX
                | gdi::DT_CALCRECT,
        );
        let mut text_bounds = *bounds;
        if !high_contrast {
            let glyph = match section_index {
                0 => Some("\u{E7E8}"), // Power & Idle
                1 => Some("\u{E823}"), // Automation
                2 => Some("\u{E706}"), // Day/Night Theme
                3 => Some("\u{E712}"), // More
                _ => None,
            };
            if let (Some(glyph), Some(icon_font)) = (glyph, dpi::icon_font(12)) {
                let icon_w = paint::sp(15, scale);
                let icon_rect = RECT {
                    left: bounds.left,
                    top: bounds.top,
                    right: bounds.left + icon_w,
                    bottom: bounds.bottom,
                };
                paint::draw_label(dc, &icon_rect, icon_font, glyph, p.accent, true, 0, 0);
                gdi::SetTextColor(dc, COLORREF(color));
                text_bounds.left += icon_w + paint::sp(5, scale);
            }
        }
        if high_contrast {
            // The measured title leaves room for the divider that follows.
            text_bounds.left += paint::sp(10, scale);
        }
        let _ = gdi::DrawTextW(
            dc,
            &mut text,
            &mut text_bounds,
            gdi::DT_LEFT
                | gdi::DT_VCENTER
                | gdi::DT_SINGLELINE
                | gdi::DT_NOPREFIX
                | gdi::DT_END_ELLIPSIS,
        );
        gdi::SelectObject(dc, old);
    }
    if high_contrast {
        let accent_height = paint::sp(16, scale);
        let accent = RECT {
            left: bounds.left,
            top: bounds.top + (bounds.bottom - bounds.top - accent_height) / 2,
            right: bounds.left + paint::sp(3, scale),
            bottom: bounds.top + (bounds.bottom - bounds.top + accent_height) / 2,
        };
        paint::fill_rect(dc, &accent, p.accent);
        let divider = RECT {
            left: (measured.right + paint::sp(14, scale)).min(bounds.right),
            top: bounds.top + paint::sp(10, scale),
            right: bounds.right,
            bottom: bounds.top + paint::sp(10, scale) + 1,
        };
        if divider.left < divider.right {
            paint::fill_rect(dc, &divider, p.subtle_border);
        }
    }
}

/// Muted status line under a row (Go drawStatic subtitle). One line with an
/// end ellipsis — long attributions never wrap into a half-clipped second
/// line; the full text rides the line's tooltip.
fn subtitle_dot_color(control: HWND, p: &theme::Palette) -> Option<u32> {
    let amber = p.warning;
    if control == hwnd(&LBL_POWER_SUMMARY) {
        let power = effective_power_state();
        if warning::active_seconds_left().is_some() {
            Some(p.danger_border)
        } else if timed_nosleep_state().is_some()
            || (power.requested && !power.awake)
            || (power.idle_requested && !power.idle_running())
            || (power.idle_running()
                && cfg_map(|c| c.idle_pause_fullscreen)
                && display::foreground_is_fullscreen())
        {
            Some(amber)
        } else if power.awake || power.idle_running() {
            Some(p.accent)
        } else {
            Some(p.muted)
        }
    } else if control == hwnd(&LBL_AUTOMATION_SUMMARY) {
        let enabled_rules = crate::runtime::lock(&automation::RULES)
            .iter()
            .any(|r| r.enabled);
        if cfg_map(|c| c.automation_enabled) && enabled_rules {
            Some(p.accent)
        } else {
            Some(p.muted)
        }
    } else if control == hwnd(&LBL_THEME_SCHEDULE) {
        if theme_engine::snooze_deadline().is_some() {
            Some(amber)
        } else if cfg_map(|c| c.theme_switch_enabled) {
            Some(p.accent)
        } else {
            Some(p.muted)
        }
    } else {
        None
    }
}

unsafe fn draw_subtitle_static(
    dc: HDC,
    bounds: &RECT,
    label: &str,
    p: &theme::Palette,
    dot_color: Option<u32>,
    scale: i32,
) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi as gdi;
    paint::fill_rect(dc, bounds, p.surface);
    if label.is_empty() {
        return;
    }
    unsafe {
        let mut text: Vec<u16> = label.encode_utf16().collect();
        let mut text_bounds = *bounds;
        if let Some(color) = dot_color {
            let d = paint::sp(6, scale).max(4);
            let cy = bounds.top + (bounds.bottom - bounds.top - d) / 2;
            paint::draw_status_dot(dc, bounds.left, cy, d, color);
            text_bounds.left += d + paint::sp(6, scale);
        }
        gdi::SetTextColor(dc, COLORREF(p.muted));
        gdi::SetBkMode(dc, gdi::TRANSPARENT);
        let old = gdi::SelectObject(dc, gdi::HGDIOBJ(panel_font_status().0));
        let _ = gdi::DrawTextW(
            dc,
            &mut text,
            &mut text_bounds,
            gdi::DT_LEFT
                | gdi::DT_VCENTER
                | gdi::DT_SINGLELINE
                | gdi::DT_NOPREFIX
                | gdi::DT_END_ELLIPSIS,
        );
        gdi::SelectObject(dc, old);
    }
}

/// Uniform static backgrounds: primary text for section headers and the
/// warning body, subtle color for summary lines.
pub(crate) unsafe fn paint_static(wparam: WPARAM, lparam: LPARAM) {
    use windows::Win32::Graphics::Gdi::{SetBkColor, SetTextColor};
    unsafe {
        let hdc = HDC(wparam.0 as *mut _);
        let control = HWND(lparam.0 as *mut _);
        let summary = control.0 as isize == LBL_POWER_SUMMARY.load(Ordering::SeqCst)
            || control.0 as isize == LBL_AUTOMATION_SUMMARY.load(Ordering::SeqCst);
        let color = if summary {
            theme::subtle_color()
        } else {
            theme::text_color()
        };
        SetTextColor(hdc, windows::Win32::Foundation::COLORREF(color));
        SetBkColor(hdc, windows::Win32::Foundation::COLORREF(theme::bg_color()));
    }
}

// ---- Positioning & dynamic row layout ------------------------------------

pub(crate) fn cursor_work_area() -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    unsafe {
        let mut point = windows::Win32::Foundation::POINT::default();
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point).ok()?;
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        if monitor.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        Some(RECT {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        })
    }
}

/// Panel origin: bottom-right of the work area with a 16-logical-px margin,
/// clamped inside, matching the Go `panelOrigin`.
pub(crate) fn panel_origin(work: RECT, width: i32, height: i32) -> (i32, i32) {
    let margin = scale(16);
    let mut x = work.right - width - margin;
    let mut y = work.bottom - height - margin;
    if x < work.left {
        x = work.left;
    }
    if y < work.top {
        y = work.top;
    }
    (x, y)
}

/// Re-anchor a retained, hidden panel using the current monitor topology.
pub(crate) fn position_panel_for_show(panel: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE;
    let Some(work) = cursor_work_area() else {
        return;
    };
    unsafe {
        // Move onto the destination monitor first so WM_DPICHANGED can resize
        // the panel and its controls before we measure its final outer bounds.
        if SetWindowPos(
            panel,
            None,
            work.left,
            work.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .is_err()
        {
            return;
        }
        viewport::fit_work_area(panel, work);
        let mut bounds = RECT::default();
        if GetWindowRect(panel, &mut bounds).is_err() {
            return;
        }
        let _dpi = dpi::Scope::window(panel);
        let (x, y) = panel_origin(work, bounds.right - bounds.left, bounds.bottom - bounds.top);
        let _ = SetWindowPos(
            panel,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Physical y of each section's outside title row, captured at creation so
/// the header links can be re-fitted after language swaps move their text.
pub(crate) static HEADER_LINK_ROWS: [AtomicIsize; 3] = [
    AtomicIsize::new(0),
    AtomicIsize::new(0),
    AtomicIsize::new(0),
];

/// Physical y of the footer link row (same re-fit-after-swap contract).
pub(crate) static FOOTER_LINK_Y: AtomicIsize = AtomicIsize::new(0);

/// Footer card row order: system actions, settings, context menu, exit.
pub(crate) const FOOTER_LINKS: [(usize, &str); 3] = [
    (IDC_SETTINGS_BUTTON, "settings_open"),
    (IDC_CTX_BUTTON, "panel_ctx_link"),
    (IDC_EXIT_BUTTON, "menu_exit_panel"),
];

/// Header action links wrap their text exactly (hit box == display box) and
/// align with the content right edge below; the theme's snooze cancel
/// parks in a fixed slot left of the repair link.
pub(crate) fn layout_header_links(panel: HWND) {
    let card_w = PANEL_CLIENT_WIDTH - 2 * PAD;
    let right = PAD + card_w - CARD_PAD_X;
    let place = |id: usize, section: usize, left_of: Option<usize>| {
        let Ok(link) = (unsafe { GetDlgItem(Some(panel), id as i32) }) else {
            return;
        };
        let text = window_text(link);
        let width = scale((measured_text_width(panel, panel_font_subtitle(), &text) + 2).max(16));
        let x = match left_of {
            Some(other) => {
                let Ok(anchor) = (unsafe { GetDlgItem(Some(panel), other as i32) }) else {
                    return;
                };
                let mut rect = RECT::default();
                let _ = unsafe { GetWindowRect(anchor, &mut rect) };
                let mut pt = windows::Win32::Foundation::POINT {
                    x: rect.left,
                    y: rect.top,
                };
                let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(panel, &mut pt) };
                pt.x - scale(GAP) - width
            }
            None => scale(right) - width,
        };
        let row = scale(HEADER_LINK_ROWS[section].load(Ordering::SeqCst) as i32);
        let height = scale(LINK_BOX_H);
        let y = row + (scale(SECTION_H) - height) / 2;
        let _ = unsafe {
            SetWindowPos(
                link,
                None,
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    };
    // The update prompt owns its own row below the footer
    // (refresh_update_button); header links never move because of it.
    place(IDC_NOSLEEP_TIMED_CANCEL, 0, None);
    place(IDC_MANAGE_BUTTON, 1, None);
    place(IDC_AUTOMATION_NEW, 1, Some(IDC_MANAGE_BUTTON));
    place(IDC_THEME_REPAIR, 2, None);
    place(IDC_APPEARANCE, 2, Some(IDC_THEME_REPAIR));
    place(IDC_THEME_SNOOZE_CANCEL, 2, Some(IDC_APPEARANCE));
}

/// Footer buttons share the cards' content left edge. Version metadata
/// is centered in the remaining space to the content right edge.
pub(crate) fn layout_footer_links(panel: HWND) {
    let card_w = PANEL_CLIENT_WIDTH - 2 * PAD;
    let row_x = PAD + CARD_PAD_X;
    let y = scale(FOOTER_LINK_Y.load(Ordering::SeqCst) as i32);
    if y == 0 {
        return;
    }
    let widths: Vec<i32> = FOOTER_LINKS
        .iter()
        .map(|(id, _)| {
            let Ok(link) = (unsafe { GetDlgItem(Some(panel), *id as i32) }) else {
                return 0;
            };
            let text = window_text(link);
            scale(measured_text_width(panel, panel_font_body(), &text).max(16))
        })
        .collect();
    let pad = scale(12);
    let mut widths: Vec<i32> = widths.into_iter().map(|w| w + 2 * pad).collect();
    let gap = scale(GAP);
    let mut version_gap = scale(24);
    let version = unsafe { GetDlgItem(Some(panel), IDC_FOOTER_VERSION as i32) }.unwrap_or_default();
    let version_text = if version.is_invalid() {
        String::new()
    } else {
        window_text(version)
    };
    let mut vw = if version_text.is_empty() {
        0
    } else {
        // Two logical pixels of slack: GetTextExtentPoint32 and DrawTextW
        // can disagree by a pixel at an exact fit, and DT_END_ELLIPSIS then
        // eats the tail ("(x64)" → "(x6…").
        scale(measured_text_width(panel, panel_font_meta(), &version_text).max(8) + 2)
    };
    let row_w = scale(card_w - 2 * CARD_PAD_X);
    let count = widths.len() as i32;
    let has_version = !version_text.is_empty();
    let action_gaps = gap * (count - 1);
    if widths.iter().sum::<i32>() + action_gaps + vw + if has_version { version_gap } else { 0 }
        > row_w
    {
        version_gap = scale(12);
        for width in &mut widths {
            *width -= 2 * scale(4);
        }
        vw = vw.min((row_w - widths.iter().sum::<i32>() - action_gaps - version_gap).max(0));
    }
    let mut x = scale(row_x);
    for ((id, _), width) in FOOTER_LINKS.into_iter().zip(widths) {
        let Ok(link) = (unsafe { GetDlgItem(Some(panel), id as i32) }) else {
            continue;
        };
        let _ = unsafe {
            SetWindowPos(
                link,
                None,
                x,
                y,
                width,
                scale(CHIP_H),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        x += width + gap;
    }
    if has_version {
        let min_x = x;
        x = (scale(row_x) + row_w - vw).max(min_x);
        let _ = unsafe {
            SetWindowPos(
                version,
                None,
                x,
                y + (scale(CHIP_H) - scale(SUBTITLE_H)) / 2,
                vw,
                scale(SUBTITLE_H),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

/// Grows or shrinks the panel to host the on-demand update row below the footer
/// buttons. Growing is UPWARD (the panel anchors at its bottom edge near the
/// tray; growing downward would push it past the work-area bottom), so the
/// footer buttons never move — the fresh space appears at the client bottom
/// and the row lands there. Idempotent — only acts on a visibility flip.
pub(crate) fn sync_update_row() {
    let want = matches!(
        selfupdate::phase(),
        selfupdate::Phase::Available(_)
            | selfupdate::Phase::Ready(_)
            | selfupdate::Phase::Downloading { .. }
    );
    // Self-healing height sync: compare the CURRENT client height against
    // the height the phase demands instead of remembering the last intent.
    // Reopening the panel runs viewport::fit_work_area, which resets the
    // window to the viewport's recorded content height — a remembered flag
    // would skip the re-grow and drop the update row onto the footer.
    // The zone buys CARD_GAP below the footer card, the link row, and a PAD
    // bottom margin (the old LABEL_GAP rhythm hugged the rounded card).
    let zone = LINK_BOX_H + CARD_GAP + PAD;
    let target = if want {
        PANEL_CLIENT_HEIGHT + zone - PAD
    } else {
        PANEL_CLIENT_HEIGHT
    };
    unsafe {
        let panel = hwnd(&PANEL);
        if panel.is_invalid() {
            return;
        }
        // Tray/show paths call this outside any window proc, where scale()
        // would fall back to the DPI captured when the panel was created;
        // after a monitor hot-plug that resizes the panel for the wrong
        // monitor and leaves a blank strip below the content. Scale at the
        // panel's live per-monitor DPI instead.
        let _dpi = dpi::Scope::window(panel);
        let mut client = RECT::default();
        if GetClientRect(panel, &mut client).is_err() {
            return;
        }
        let current_h = viewport::content_size(panel)
            .map(|(_, h)| h)
            .unwrap_or(client.bottom - client.top);
        if current_h == scale(target) {
            return; // Already at the demanded content height.
        }
        // The link row sits in its own zone below the footer card: CARD_GAP
        // above the link, LINK_BOX_H for the link, PAD below it. The zone
        // REPLACES the footer's trailing PAD (counting both double-books
        // 12px), so the grow delta is zone − PAD. The panel anchors at its
        // bottom edge, so the window grows or shrinks UPWARD and the footer
        // card never moves.
        let dy = scale(target) - (client.bottom - client.top);
        let mut window = RECT::default();
        if GetWindowRect(panel, &mut window).is_ok() {
            viewport::begin_layout(panel);
            let _ = SetWindowPos(
                panel,
                None,
                window.left,
                window.top - dy,
                window.right - window.left,
                (window.bottom - window.top) + dy,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            // Keep the viewport's recorded content height in step, or the
            // next show's fit_work_area resets the panel to the old height
            // again (the original overlap bug).
            viewport::fit(panel);
        }
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(panel), None, true);
    }
}

/// Panel update row (two text links below the footer buttons): caption and
/// visibility follow the updater phase.
pub(crate) fn refresh_update_button() {
    unsafe {
        let panel = hwnd(&PANEL);
        if panel.is_invalid() {
            return;
        }
        // Same hot-plug hazard as sync_update_row: link geometry must scale
        // at the panel's live DPI on tray/show call paths, not the
        // creation-time fallback.
        let _dpi = dpi::Scope::window(panel);
        sync_update_row();
        let control = GetDlgItem(Some(panel), IDC_UPDATE_BUTTON as i32).unwrap_or_default();
        if control.is_invalid() {
            return;
        }
        let notes = GetDlgItem(Some(panel), IDC_UPDATE_NOTES_LINK as i32).unwrap_or_default();
        if notes.is_invalid() {
            return;
        }
        // The row's links stay hidden while idle or checking (the settings
        // page owns the explicit-check affordance, and a transient "checking"
        // row would grow/shrink the panel on every show).
        let show = matches!(
            selfupdate::phase(),
            selfupdate::Phase::Available(_)
                | selfupdate::Phase::Ready(_)
                | selfupdate::Phase::Downloading { .. }
        );
        if !show {
            let _ = ShowWindow(control, SW_HIDE);
            let _ = ShowWindow(notes, SW_HIDE);
            return;
        }
        let text = update_action_caption();
        // Row geometry from the LIVE client rect (after sync_update_row's
        // resize).
        let mut client = RECT::default();
        if GetClientRect(panel, &mut client).is_err() {
            return;
        }
        // Update-row rhythm: CARD_GAP below the footer card above (it is a
        // separate block, not a card row), PAD to the bottom border like
        // every other outer margin. Anchor to the full content height minus
        // the live vertical scroll offset so constrained/scrolled viewports
        // never overlap middle cards with the update links.
        let (content_h, scroll_y) = viewport::metrics(panel)
            .map(|(h, _, pos)| (h, pos))
            .unwrap_or((client.bottom - client.top, 0));
        let link_h = scale(LINK_BOX_H);
        let link_y = content_h - scale(PAD) - link_h - scroll_y;
        let card_w = PANEL_CLIENT_WIDTH - 2 * PAD;
        // The links lay out as one centered group, not per-slot: an English
        // caption can run wider than a quarter slot, and a slot-centered
        // link would bleed past its slot. Sequential layout with a gap keeps
        // any language inside the row.
        let notes_text = window_text(notes);
        let action_w = scale(measured_text_width(panel, panel_font_subtitle(), &text).max(16));
        let notes_w = scale(measured_text_width(panel, panel_font_subtitle(), &notes_text).max(16));
        // Position while STILL HIDDEN, show only afterwards: a freshly
        // created owner-draw control must never be shown at its 4px creation
        // stub geometry (first-paint at the stub crashes the button wndproc;
        // verified by bisection — show-at-stub crashed 5/5, position-first
        // runs clean).
        set_control_text(control, &text);
        let mut links = vec![(control, action_w), (notes, notes_w)];
        let mut gap = scale(16);
        let mut total: i32 = links.iter().map(|link| link.1).sum();
        // English worst case still fits the row; squeeze the gap first if a
        // localization ever runs wider than the card.
        if total + gap * (links.len() as i32 - 1) > scale(card_w) {
            gap = scale(8);
            if total + gap * (links.len() as i32 - 1) > scale(card_w) {
                let shrink = scale(card_w) - gap * (links.len() as i32 - 1);
                let width_sum = total;
                links = links
                    .into_iter()
                    .map(|(hwnd, width)| {
                        let scaled = (i64::from(width) * i64::from(shrink)
                            / i64::from(width_sum.max(1)))
                            as i32;
                        (hwnd, scaled.max(scale(24)))
                    })
                    .collect();
                total = links.iter().map(|link| link.1).sum();
            }
        }
        let mut x =
            scale(PAD) + (scale(card_w) - total - gap * (links.len() as i32 - 1)).max(0) / 2;
        for (link, width) in links {
            let _ = SetWindowPos(
                link,
                None,
                x,
                link_y,
                width,
                link_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            x += width + gap;
        }
        let _ = ShowWindow(control, SW_SHOW);
        let _ = ShowWindow(notes, SW_SHOW);
        for window in [control, notes] {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(window), None, false);
        }
    }
}
