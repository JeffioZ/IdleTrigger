//! Custom CandyKit v3.0 `cpui` opaque rounded tray right-click menu
//! (`Window::named("candykit_tray_menu")`).
//!
//! Uses a non-transparent (`transparent(false)`) borderless `cpui` window with
//! native Win11 `DwmSetWindowAttribute(DWMWCP_ROUND)`, `DWMWA_BORDER_COLOR`,
//! and a pre-show themed class brush (`L3` solid surface). Menu rows use
//! `gap(2.0)`, instant crisp hover (`motion = 0.0`), and unified single-row
//! mouse/keyboard focus (`↑ / ↓ / Enter / Esc`) so adjacent items never fuse.

use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use cpui::{IconName, Key, Options, Sizing, Ui, Window};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::UI::WindowsAndMessaging::{GCLP_HBRBACKGROUND, SetForegroundWindow};

use crate::ui::state::{TrayMenuPlacement, TrayMenuState};
use crate::ui::tokens::{
    CandyPalette, DARK, FS_CTRL, FS_SUB, LIGHT, R_SM, build_cpui_theme, candy_fonts, candy_locale,
};
use crate::ui::widgets::ContainerDynExt;
use crate::{cfg_map, t_pub};

pub const MENU_W: f32 = 188.0;
/// Exact height (Win11 borderless):
/// 4 (top) + 8×28 (224) + 3×5 (15) + 10×2 (20) + 4 (bottom) = 267px.
/// Every outer edge AND both sides of every separator equal exactly 4px!
pub const MENU_H_COLLAPSED: f32 = 267.0;
/// Expanded adds recessed L0 sub-group (2 gap + 2 border + 6 pad + 4×25 + 3×2 = +116px).
pub const MENU_H_EXPANDED: f32 = 383.0;

fn menu_height(expanded: bool) -> f32 {
    let base = if expanded {
        MENU_H_EXPANDED
    } else {
        MENU_H_COLLAPSED
    };
    if crate::system::is_windows_11() {
        base
    } else {
        base + 2.0
    }
}

pub fn tray_window_key() -> Window {
    Window::named("candykit_tray_menu")
}

/// Computes logical window position anchored above the cursor inside the
/// target monitor's work area at its per-monitor DPI.
pub fn compute_placement(
    cursor_px: (i32, i32),
    work_px: (i32, i32, i32, i32),
    dpi: u32,
) -> TrayMenuPlacement {
    let scale = (dpi.max(96) as f32) / 96.0;
    let cx = cursor_px.0 as f32 / scale;
    let cy = cursor_px.1 as f32 / scale;
    let wl = work_px.0 as f32 / scale;
    let wt = work_px.1 as f32 / scale;
    let wr = work_px.2 as f32 / scale;
    let wb = work_px.3 as f32 / scale;

    let h0 = menu_height(false);
    let win_x = (cx - MENU_W + 16.0).clamp(wl + 6.0, (wr - MENU_W - 6.0).max(wl + 6.0));
    let bottom_y = (cy - 6.0).clamp(wt + h0 + 6.0, wb - 6.0);
    let win_y = (bottom_y - h0).max(wt + 6.0);

    TrayMenuPlacement {
        win_x,
        win_y,
        anchor_bottom: win_y + h0,
        work_top: wt + 6.0,
    }
}

pub fn window_options(
    placement: TrayMenuPlacement,
    dark: bool,
    _reduced_motion: bool,
    chinese: bool,
) -> Options {
    // Crisp zero-trail hover matching native OS context menus (prevents
    // adjacent rows from fusing during fast pointer sweeps).
    let mut light_t = build_cpui_theme(false, true);
    let mut dark_t = build_cpui_theme(true, true);
    light_t.background = LIGHT.l3;
    dark_t.background = DARK.l3;

    Options::new("CandyKit Tray Menu")
        .size(MENU_W, menu_height(false))
        .position(placement.win_x, placement.win_y)
        .decorations(false)
        .transparent(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true)
        .themes(light_t, dark_t)
        .appearance(if dark {
            cpui::Appearance::Dark
        } else {
            cpui::Appearance::Light
        })
        .locale(candy_locale(chinese))
        .fonts(candy_fonts(chinese))
}

#[derive(Clone, Copy)]
enum TrayAction {
    OpenPanel,
    ToggleNoSleep,
    ToggleTimedExpand,
    TimedPreset(u64),
    TimedCancel,
    ToggleIdle,
    SwitchTheme,
    OpenSettings,
    CheckUpdates,
    Exit,
}

struct RowSpec {
    action: TrayAction,
    disabled: bool,
}

/// Renders the opaque rounded `cpui` tray menu. Returns `true` to close.
pub fn render(ui: &mut Ui<'_>, p: &CandyPalette, menu: &mut TrayMenuState, dark: bool) -> bool {
    if menu.chrome_dark != Some(dark) {
        let first_frame = menu.chrome_dark.is_none();
        menu.chrome_dark = Some(dark);
        apply_tray_window_chrome(ui, dark, first_frame);
    }

    let focused = ui.window_focused();
    if focused {
        menu.had_focus = true;
    }
    if ui.key_pressed(Key::Escape) || (menu.had_focus && !focused) {
        return true;
    }

    let (nosleep_on, idle_on) = cfg_map(|c| (c.nosleep_enabled, c.idle_enabled));
    let timed_active = crate::timed_nosleep_state().is_some();
    let armed = crate::timed_armed_minutes();

    // Build flat action table so keyboard ↑/↓/Enter and pointer hover share ONE
    // authoritative active index (at most ONE row highlighted at any instant).
    let mut rows = vec![
        RowSpec {
            action: TrayAction::OpenPanel,
            disabled: false,
        },
        RowSpec {
            action: TrayAction::ToggleNoSleep,
            disabled: false,
        },
        RowSpec {
            action: TrayAction::ToggleTimedExpand,
            disabled: false,
        },
    ];
    if menu.timed_expanded {
        rows.push(RowSpec {
            action: TrayAction::TimedPreset(30),
            disabled: false,
        });
        rows.push(RowSpec {
            action: TrayAction::TimedPreset(60),
            disabled: false,
        });
        rows.push(RowSpec {
            action: TrayAction::TimedPreset(120),
            disabled: false,
        });
        rows.push(RowSpec {
            action: TrayAction::TimedCancel,
            disabled: !timed_active,
        });
    }
    rows.extend([
        RowSpec {
            action: TrayAction::ToggleIdle,
            disabled: false,
        },
        RowSpec {
            action: TrayAction::SwitchTheme,
            disabled: false,
        },
        RowSpec {
            action: TrayAction::OpenSettings,
            disabled: false,
        },
        RowSpec {
            action: TrayAction::CheckUpdates,
            disabled: false,
        },
        RowSpec {
            action: TrayAction::Exit,
            disabled: false,
        },
    ]);

    if let Some(idx) = menu.active_idx
        && idx >= rows.len()
    {
        menu.active_idx = None;
    }
    if ui.key_pressed(Key::Down) {
        menu.active_idx = step_active(&rows, menu.active_idx, 1);
        menu.keyboard_nav = true;
    } else if ui.key_pressed(Key::Up) {
        menu.active_idx = step_active(&rows, menu.active_idx, -1);
        menu.keyboard_nav = true;
    }

    let mut triggered: Option<TrayAction> = None;
    if (ui.key_pressed(Key::Enter) || ui.key_pressed(Key::Space))
        && let Some(idx) = menu.active_idx
        && let Some(spec) = rows.get(idx)
        && !spec.disabled
    {
        triggered = Some(spec.action);
    } else if ui.key_pressed(Key::Right)
        && !menu.timed_expanded
        && let Some(idx) = menu.active_idx
        && matches!(
            rows.get(idx).map(|r| r.action),
            Some(TrayAction::ToggleTimedExpand)
        )
    {
        triggered = Some(TrayAction::ToggleTimedExpand);
    } else if ui.key_pressed(Key::Left)
        && menu.timed_expanded
        && let Some(idx) = menu.active_idx
        && matches!(
            rows.get(idx).map(|r| r.action),
            Some(
                TrayAction::ToggleTimedExpand
                    | TrayAction::TimedPreset(_)
                    | TrayAction::TimedCancel
            )
        )
    {
        menu.active_idx = Some(2);
        triggered = Some(TrayAction::ToggleTimedExpand);
    }

    let mut hovered_any: Option<usize> = None;
    let active_idx = menu.active_idx;

    let mut root = ui.column().fill().p(4.0).gap(2.0).bg(p.l3);
    if !crate::system::is_windows_11() {
        root = root.border(1.0, p.outline);
    }
    root.body(|ui| {
        let mut cursor = 0usize;

        // 0. Open CandyKit
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("menu_open_panel"),
            true,
            false,
            None,
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::OpenPanel);
        }
        cursor += 1;

        menu_sep(ui);

        // 1. Stay Awake
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("power_nosleep"),
            false,
            nosleep_on,
            None,
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::ToggleNoSleep);
        }
        cursor += 1;

        // 2. Timed Stay Awake (inline expand)
        let chev = if menu.timed_expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("tray_timed_submenu"),
            false,
            timed_active,
            Some(chev),
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::ToggleTimedExpand);
        }
        cursor += 1;

        // Recessed L0 group for inline timed presets (5px inner + 3px pad = 8px exact concentricity)
        if menu.timed_expanded {
            ui.column()
                .w_fill()
                .bg(p.l0)
                .border(1.0, p.divider)
                .rounded(8.0)
                .p(3.0)
                .gap(2.0)
                .body(|ui| {
                    for (mins, key) in [
                        (30u64, "chip_30m_short"),
                        (60, "chip_1h_short"),
                        (120, "chip_2h_short"),
                    ] {
                        let is_on = timed_active && armed == Some(mins);
                        let (clk, hov) = menu_row(
                            ui,
                            p,
                            &t_pub(key),
                            false,
                            is_on,
                            None,
                            false,
                            false,
                            true,
                            active_idx == Some(cursor),
                        );
                        if hov {
                            hovered_any = Some(cursor);
                        }
                        if clk {
                            triggered = Some(TrayAction::TimedPreset(mins));
                        }
                        cursor += 1;
                    }
                    let (clk, hov) = menu_row(
                        ui,
                        p,
                        &t_pub("menu_nosleep_timed_cancel"),
                        false,
                        false,
                        None,
                        false,
                        !timed_active,
                        true,
                        active_idx == Some(cursor),
                    );
                    if hov {
                        hovered_any = Some(cursor);
                    }
                    if clk {
                        triggered = Some(TrayAction::TimedCancel);
                    }
                    cursor += 1;
                });
        }

        // Idle Monitoring
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("power_idle"),
            false,
            idle_on,
            None,
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::ToggleIdle);
        }
        cursor += 1;

        // Switch to Dark / Light (grouped with quick toggles)
        let theme_lbl = t_pub(if dark {
            "tray_switch_light"
        } else {
            "tray_switch_dark"
        });
        let (clk, hov) = menu_row(
            ui,
            p,
            &theme_lbl,
            false,
            false,
            None,
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::SwitchTheme);
        }
        cursor += 1;

        menu_sep(ui);

        // App Settings (opens main window directly to Settings page)
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("page_settings"),
            false,
            false,
            None,
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::OpenSettings);
        }
        cursor += 1;

        // Check for Updates
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("menu_check_updates"),
            false,
            false,
            None,
            false,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::CheckUpdates);
        }
        cursor += 1;

        menu_sep(ui);

        // Exit (semantic error red)
        let (clk, hov) = menu_row(
            ui,
            p,
            &t_pub("menu_exit"),
            false,
            false,
            None,
            true,
            false,
            false,
            active_idx == Some(cursor),
        );
        if hov {
            hovered_any = Some(cursor);
        }
        if clk {
            triggered = Some(TrayAction::Exit);
        }
    });

    if let Some(h) = hovered_any {
        menu.active_idx = Some(h);
        menu.keyboard_nav = false;
    } else if !menu.keyboard_nav {
        // Clear pointer hover immediately when cursor leaves the menu window
        menu.active_idx = None;
    }

    let mut close_now = false;
    if let Some(action) = triggered {
        match action {
            TrayAction::OpenPanel => {
                crate::show_panel();
                close_now = true;
            }
            TrayAction::ToggleNoSleep => {
                crate::toggle_nosleep_from_outside();
                close_now = true;
            }
            TrayAction::ToggleTimedExpand => {
                menu.timed_expanded = !menu.timed_expanded;
                let next_h = menu_height(menu.timed_expanded);
                let next_y = (menu.placement.anchor_bottom - next_h).max(menu.placement.work_top);
                ui.set_window_position(menu.placement.win_x, next_y);
                ui.set_window_size(MENU_W, next_h);
            }
            TrayAction::TimedPreset(mins) => {
                if timed_active && armed == Some(mins) {
                    crate::clear_timed_nosleep();
                } else {
                    crate::set_timed_nosleep_preset(mins);
                }
                close_now = true;
            }
            TrayAction::TimedCancel => {
                crate::clear_timed_nosleep();
                close_now = true;
            }
            TrayAction::ToggleIdle => {
                crate::toggle_idle_from_outside();
                close_now = true;
            }
            TrayAction::SwitchTheme => {
                crate::theme::engine::manual_switch();
                close_now = true;
            }
            TrayAction::OpenSettings => {
                crate::show_settings();
                close_now = true;
            }
            TrayAction::CheckUpdates => {
                crate::tray_check_update();
                close_now = true;
            }
            TrayAction::Exit => {
                crate::request_app_quit();
                close_now = true;
            }
        }
    }

    close_now
}

fn step_active(rows: &[RowSpec], current: Option<usize>, delta: isize) -> Option<usize> {
    let n = rows.len();
    if n == 0 {
        return None;
    }
    let mut idx = match current {
        Some(c) => (c as isize + delta).rem_euclid(n as isize) as usize,
        None if delta > 0 => 0,
        None => n - 1,
    };
    for _ in 0..n {
        if !rows[idx].disabled {
            return Some(idx);
        }
        idx = (idx as isize + delta).rem_euclid(n as isize) as usize;
    }
    None
}

fn apply_tray_window_chrome(ui: &Ui<'_>, dark: bool, take_foreground: bool) {
    let Ok(handle) = ui.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
    unsafe {
        #[cfg(target_pointer_width = "64")]
        use windows::Win32::UI::WindowsAndMessaging::SetClassLongPtrW;
        #[cfg(target_pointer_width = "32")]
        use windows::Win32::UI::WindowsAndMessaging::SetClassLongW as SetClassLongPtrW;

        SetClassLongPtrW(
            hwnd,
            GCLP_HBRBACKGROUND,
            crate::theme::elevated_brush().0 as _,
        );
        let dark_val: i32 = i32::from(dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(20),
            &dark_val as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let round: u32 = 2; // DWMWCP_ROUND
        let rounded = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(33),
            &round as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok();
        if !rounded {
            // Windows 10 (no DWMWCP_ROUND): extend DWM frame 1px into the top
            // client edge so the non-resizable borderless menu gets a native
            // drop shadow without a 1px black bar (same pattern as Winc).
            let margins = windows::Win32::UI::Controls::MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 1,
                cyBottomHeight: 0,
            };
            let _ = windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        let border: u32 = if dark { 0x0040_332D } else { 0x00EC_E2DC };
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(34),
            &border as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if take_foreground {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn menu_sep(ui: &mut Ui<'_>) {
    // 2px vertical pad + 2px column gap above & below = exact 4px symmetry with outer p(4).
    ui.row().w_fill().px(6.0).py(2.0).body(|ui| {
        ui.separator();
    });
}

#[allow(clippy::too_many_arguments)]
fn menu_row(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    label: &str,
    bold: bool,
    checked: bool,
    trail_icon: Option<IconName>,
    danger: bool,
    disabled: bool,
    indented: bool,
    highlighted: bool,
) -> (bool, bool) {
    let fg = if danger {
        p.error
    } else if indented {
        p.text2
    } else {
        p.text1
    };
    let hover_bg = if danger { p.error_bg } else { p.menu_hover };
    let active_bg = if danger {
        p.error_bg.mix(p.error, 0.16)
    } else {
        p.menu_active
    };
    let row_h = if indented { 25.0 } else { 28.0 };
    let left_pad = if indented { 12.0 } else { 8.0 };
    let mut row = ui
        .row()
        .w_fill()
        .h(row_h)
        .pl(left_pad)
        .pr(8.0)
        .rounded(if indented { 5.0 } else { R_SM })
        .items_center()
        .justify_between()
        .gap(8.0);
    if disabled {
        row = row.disabled(true).opacity(0.44);
    } else {
        if highlighted {
            row = row.bg(hover_bg);
        }
        row = row.active(move |s| s.bg(active_bg));
    }
    let resp = row.body_with_response(|ui| {
        ui.row().w(Sizing::FILL).items_center().gap(6.0).body(|ui| {
            ui.row()
                .w(14.0)
                .h(14.0)
                .items_center()
                .justify_center()
                .body(|ui| {
                    if checked {
                        ui.icon(IconName::Check).size(12.0).text_color(p.primary);
                    }
                });
            let txt = ui
                .text(label)
                .text_size(if indented { FS_SUB } else { FS_CTRL })
                .text_color(fg);
            if bold {
                txt.font_semibold();
            } else {
                txt.font_medium();
            }
        });
        if let Some(ico) = trail_icon {
            ui.icon(ico).size(12.0).text_color(p.text3);
        }
    });
    (!disabled && resp.clicked(), !disabled && resp.hovered())
}
