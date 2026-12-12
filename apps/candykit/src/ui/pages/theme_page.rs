//! Page 3: Day/Night Theme — Schedule (24h read-only solar timeline, snooze,
//! sunrise/fixed settings, theme repair) & Appearance Linking (wallpapers,
//! cursor schemes, restore previous / system defaults).

use cpui::{FileDialog, Sizing, Ui};

use crate::settings::model::AppearanceChanges;
use crate::ui::state::{ConfirmModal, ThemeSubTab, ToastKind, UiState};
use crate::ui::tokens::{CandyPalette, FS_CARD, FS_SUB, decel};
use crate::ui::widgets::{
    ContainerDynExt, MenuChoice, UiDynExt, chip_button, draw_solar_timeline, l1_card, menu_select,
    page_header, row_divider, section_label, segmented_theme, setting_row, time_hhmm_input,
};
use crate::{cfg_map, t_args, t_pub};

const ACTION_BROWSE_WALL: &str = "__action_browse_wall__";
const ACTION_REMOVE_WALL: &str = "__action_remove_wall__";
const ACTION_INSTALL_INF: &str = "__action_install_inf__";

fn local_now_minutes() -> i32 {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    st.wHour as i32 * 60 + st.wMinute as i32
}

pub fn render_header(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let enabled_now = cfg_map(|c| c.theme_switch_enabled);
    ui.column().w_fill().gap(10.0).body(|ui| {
        // ---- Top header: Title + Master switch -----------------------------
        page_header(ui, p, &t_pub("page_theme"), |ui| {
            let mut enabled = enabled_now;
            if ui.switch(&mut enabled, "").changed() {
                crate::theme::engine::toggle_enabled();
                crate::refresh_status();
            }
        });

        // ---- Sub-toolbar: Segmented tabs + Repair & Switch Now actions -----
        let repairing = crate::theme::engine::repair_running();
        ui.row()
            .w_fill()
            .justify_between()
            .items_center()
            .body(|ui| {
                let seg_th = segmented_theme(ui, p);
                ui.with_theme_body(seg_th, |ui| {
                    if ui.segmented(&mut state.theme_tab).small().children(|g| {
                        g.item(ThemeSubTab::Schedule, t_pub("theme_tab_schedule"));
                        g.item(ThemeSubTab::Appearance, t_pub("theme_tab_appearance"));
                    }) {
                        state.reset_scroll = true;
                        state.theme_tab_flip = !state.theme_tab_flip;
                    }
                });
                ui.row().items_center().gap(6.0).body(|ui| {
                    let repair_lbl = if repairing {
                        t_pub("theme_repair_started")
                    } else {
                        t_pub("theme_repair_title")
                    };
                    if ui
                        .button(repair_lbl)
                        .outline()
                        .small()
                        .disabled(repairing)
                        .tooltip(t_pub("tip_theme_repair"))
                        .clicked()
                    {
                        crate::theme::engine::repair();
                    }
                    let switch_lbl = t_pub(if state.dark {
                        "btn_switch_light"
                    } else {
                        "btn_switch_dark"
                    });
                    if ui
                        .button(switch_lbl)
                        .primary()
                        .small()
                        .tooltip(t_pub("tip_theme_switch"))
                        .clicked()
                    {
                        crate::theme::engine::manual_switch();
                    }
                });
            });
    });
}

pub fn render(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let cfg = cfg_map(Clone::clone);

    // Handle async FileDialog results for wallpaper browse & cursor .inf install
    if let Some([path]) = ui.file_dialog_result("browse_wallpaper") {
        let path_str = path.to_string_lossy().to_string();
        let dark_side = state.browse_wallpaper_dark;
        let result = crate::edit_config(|c| {
            c.theme_wallpapers
                .retain(|p| !p.eq_ignore_ascii_case(&path_str));
            c.theme_wallpapers.push(path_str.clone());
            if c.theme_wallpapers.len() > 8 {
                let extra = c.theme_wallpapers.len() - 8;
                c.theme_wallpapers.drain(..extra);
            }
            if dark_side {
                c.theme_dark_wallpaper = path_str.clone();
            } else {
                c.theme_light_wallpaper = path_str.clone();
            }
        });
        match result {
            Ok(()) => {
                let mut changes = AppearanceChanges::default();
                changes.wallpaper[usize::from(dark_side)] = true;
                crate::theme::engine::apply_current_side(changes);
            }
            Err(err) => state.toast(ToastKind::Error, err),
        }
    }
    if let Some([path]) = ui.file_dialog_result("install_cursor_inf") {
        let path_str = path.to_string_lossy().to_string();
        crate::appearance::install_cursor_inf(&path_str);
        state.cursor_schemes_loaded = false;
    }

    let raw_tab = ui.animate_with(
        "theme_subtab_fade",
        if state.theme_tab_flip { 1.0 } else { 0.0 },
        decel(0.11, state.reduced_motion),
    );
    let tab_t = if state.theme_tab_flip {
        raw_tab
    } else {
        1.0 - raw_tab
    };
    let tab_opacity = (0.72 + 0.28 * tab_t).clamp(0.0, 1.0);
    ui.column()
        .w_fill()
        .opacity(tab_opacity)
        .body(|ui| match state.theme_tab {
            ThemeSubTab::Schedule => render_schedule(ui, p, state, &cfg),
            ThemeSubTab::Appearance => render_appearance(ui, p, state, &cfg),
        });
}

fn render_schedule(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    state: &mut UiState,
    cfg: &candykit_core::config::Config,
) {
    let disabled = !cfg.theme_switch_enabled;
    let is_sunrise = cfg.theme_mode == "sunrise";

    // Compute light/dark boundary minutes for headline + solar timeline
    let (rise_min, set_min) = if is_sunrise {
        crate::theme::engine::solar_window(cfg.theme_ip_location_enabled).unwrap_or_else(|| {
            (
                candykit_core::automation::parse_hhmm(&cfg.theme_light_time).unwrap_or(420),
                candykit_core::automation::parse_hhmm(&cfg.theme_dark_time).unwrap_or(1140),
            )
        })
    } else {
        (
            candykit_core::automation::parse_hhmm(&cfg.theme_light_time).unwrap_or(420),
            candykit_core::automation::parse_hhmm(&cfg.theme_dark_time).unwrap_or(1140),
        )
    };
    let rise_hhmm = format!("{:02}:{:02}", rise_min / 60, rise_min % 60);
    let set_hhmm = format!("{:02}:{:02}", set_min / 60, set_min % 60);
    let headline = if is_sunrise {
        format!(
            "{} {rise_hhmm} · {} {set_hhmm}",
            t_pub("theme_sunrise_short"),
            t_pub("theme_sunset_short")
        )
    } else {
        format!(
            "{} {rise_hhmm} · {} {set_hhmm}",
            t_pub("theme_light_short"),
            t_pub("theme_dark_short")
        )
    };
    let loc_status = location_status_text(cfg);

    // ---- Top Solar Card ----------------------------------------------------
    l1_card(ui, p, |ui| {
        ui.column().w_fill().px(16.0).py(14.0).gap(10.0).body(|ui| {
            ui.row()
                .w_fill()
                .justify_between()
                .items_center()
                .body(|ui| {
                    ui.text(&headline)
                        .text_size(FS_CARD)
                        .font_semibold()
                        .tabular_nums(true)
                        .text_color(p.text1);
                    ui.text(&loc_status).text_size(FS_SUB).text_color(p.text2);
                });

            let solar_op = ui.animate_with(
                "theme_solar_op",
                if disabled { 0.54 } else { 1.0 },
                decel(0.15, state.reduced_motion),
            );
            let rise_tag = if is_sunrise {
                format!("{rise_hhmm} {}", t_pub("theme_sunrise_short"))
            } else {
                format!("{rise_hhmm} {}", t_pub("theme_light_short"))
            };
            let set_tag = if is_sunrise {
                format!("{set_hhmm} {}", t_pub("theme_sunset_short"))
            } else {
                format!("{set_hhmm} {}", t_pub("theme_dark_short"))
            };
            ui.column().w_fill().gap(10.0).body(|ui| {
                ui.column().w_fill().opacity(solar_op).body(|ui| {
                    draw_solar_timeline(
                        ui,
                        p,
                        rise_min,
                        set_min,
                        local_now_minutes(),
                        rise_tag,
                        set_tag,
                        "",
                        state.reduced_motion,
                    );
                });

                ui.separator();

                let snooze_tip = t_pub("tip_theme_snooze_presets");
                let armed = crate::snooze_armed_kind();
                let snooze_active = crate::theme::engine::snooze_deadline().is_some();
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .body(|ui| {
                        let snooze_lbl = crate::theme::engine::snooze_deadline_text()
                            .map(|until| t_args("theme_schedule_snoozed_line", &[&until]))
                            .unwrap_or_else(|| t_pub("theme_snooze_label"));
                        ui.row().opacity(solar_op).body(|ui| {
                            ui.text(snooze_lbl).text_size(FS_SUB).text_color(p.text2);
                        });
                        // Chips rely on cpui's single native `.disabled(disabled)` dim
                        ui.row().gap(5.0).body(|ui| {
                            for (kind, key) in [
                                (1u8, "chip_30m_short"),
                                (2, "chip_1h_short"),
                                (3, "chip_snooze_morning"),
                            ] {
                                let is_on = snooze_active && armed == Some(kind);
                                if chip_button(
                                    ui,
                                    ("theme_snooze", kind),
                                    p,
                                    &t_pub(key),
                                    is_on,
                                    Some(&snooze_tip),
                                    disabled,
                                    state.reduced_motion,
                                ) {
                                    if is_on {
                                        crate::clear_theme_snooze();
                                    } else {
                                        crate::set_theme_snooze_preset(kind);
                                    }
                                }
                            }
                        });
                    });
            });
        });
    });

    // ---- Auto-switch Settings Card -----------------------------------------
    section_label(ui, p, &t_pub("section_auto_switch"));
    l1_card(ui, p, |ui| {
        let mut mode_idx: u8 = if is_sunrise { 0 } else { 1 };
        setting_row(ui, p, &t_pub("settings_theme_mode"), None, disabled, |ui| {
            let seg_th = segmented_theme(ui, p);
            ui.with_theme_body(seg_th, |ui| {
                if ui.segmented(&mut mode_idx).small().children(|g| {
                    g.item(0u8, t_pub("settings_theme_sunrise"));
                    g.item(1u8, t_pub("settings_theme_fixed"));
                }) {
                    let next_mode = if mode_idx == 0 { "sunrise" } else { "fixed" };
                    if let Err(err) = crate::edit_config(|c| c.theme_mode = next_mode.into()) {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::refresh_status();
                    }
                }
            });
        });

        row_divider(ui, p);
        if is_sunrise {
            let loc_options = [
                (false, t_pub("settings_location_auto")),
                (true, t_pub("settings_location_ip")),
            ];
            let mut ip_on = cfg.theme_ip_location_enabled;
            setting_row(
                ui,
                p,
                &t_pub("settings_location_source"),
                Some(&t_pub("settings_theme_hint")),
                disabled,
                |ui| {
                    if ui
                        .select(&mut ip_on, &loc_options)
                        .small()
                        .w(140.0)
                        .tooltip(t_pub("tip_theme_location_source"))
                        .changed()
                    {
                        if let Err(err) =
                            crate::edit_config(|c| c.theme_ip_location_enabled = ip_on)
                        {
                            state.toast(ToastKind::Error, err);
                        } else {
                            if ip_on {
                                let _ = crate::iplocate::request();
                            }
                            crate::refresh_status();
                        }
                    }
                },
            );
        } else {
            let mut light_time = cfg.theme_light_time.clone();
            let mut dark_time = cfg.theme_dark_time.clone();
            setting_row(ui, p, &t_pub("theme_fixed_times"), None, disabled, |ui| {
                ui.row().items_center().gap(6.0).body(|ui| {
                    let c1 = time_hhmm_input(ui, &mut light_time, "07:00", None);
                    ui.text("/").text_color(p.text3);
                    let c2 = time_hhmm_input(ui, &mut dark_time, "19:00", None);
                    if c1 || c2 {
                        if light_time == dark_time {
                            state.toast(ToastKind::Error, t_pub("settings_error_same_time"));
                        } else if let Err(err) = crate::edit_config(|c| {
                            c.theme_light_time = light_time.clone();
                            c.theme_dark_time = dark_time.clone();
                        }) {
                            state.toast(ToastKind::Error, err);
                        } else {
                            crate::refresh_status();
                        }
                    }
                });
            });
        }

        row_divider(ui, p);
        let mut dark_bat = cfg.theme_dark_on_battery;
        setting_row(
            ui,
            p,
            &t_pub("menu_theme_battery_dark"),
            None,
            disabled,
            |ui| {
                if ui
                    .switch(&mut dark_bat, "")
                    .tooltip(t_pub("tip_battery_theme"))
                    .changed()
                    && let Err(err) = crate::edit_config(|c| c.theme_dark_on_battery = dark_bat)
                {
                    state.toast(ToastKind::Error, err);
                }
            },
        );

        row_divider(ui, p);
        let mut skip_fs = cfg.theme_skip_fullscreen;
        setting_row(
            ui,
            p,
            &t_pub("menu_theme_skip_fullscreen"),
            None,
            disabled,
            |ui| {
                if ui.switch(&mut skip_fs, "").changed()
                    && let Err(err) = crate::edit_config(|c| c.theme_skip_fullscreen = skip_fs)
                {
                    state.toast(ToastKind::Error, err);
                }
            },
        );
    });
}

fn wallpaper_label(path: &str) -> String {
    if path.trim().is_empty() {
        return t_pub("settings_appearance_none");
    }
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn cursor_label(scheme: &str) -> String {
    if scheme.trim().is_empty() {
        t_pub("settings_appearance_none")
    } else {
        scheme.to_string()
    }
}

fn remove_wallpaper_from_library(state: &mut UiState, path: &str) {
    if let Err(err) = crate::edit_config(|c| {
        c.theme_wallpapers.retain(|p| !p.eq_ignore_ascii_case(path));
        if c.theme_light_wallpaper.eq_ignore_ascii_case(path) {
            c.theme_light_wallpaper.clear();
        }
        if c.theme_dark_wallpaper.eq_ignore_ascii_case(path) {
            c.theme_dark_wallpaper.clear();
        }
    }) {
        state.toast(ToastKind::Error, err);
    }
}

fn render_appearance(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    state: &mut UiState,
    cfg: &candykit_core::config::Config,
) {
    if !state.cursor_schemes_loaded {
        state.cursor_schemes = crate::appearance::cursor_schemes();
        state.cursor_schemes_loaded = true;
    }

    let disabled = !cfg.theme_switch_enabled;
    let light_wall_choices = build_wallpaper_choices(cfg, &cfg.theme_light_wallpaper);
    let dark_wall_choices = build_wallpaper_choices(cfg, &cfg.theme_dark_wallpaper);
    let cursor_choices = build_cursor_choices(&state.cursor_schemes);

    l1_card(ui, p, |ui| {
        // Light wallpaper (grouped dropdown: None + library --- Browse / Remove)
        let cur_lw = cfg.theme_light_wallpaper.clone();
        setting_row(ui, p, &t_pub("theme_light_wall"), None, disabled, |ui| {
            if let Some(picked) = menu_select(
                ui,
                p,
                &wallpaper_label(&cur_lw),
                &cur_lw,
                &light_wall_choices,
                Sizing::Fixed(184.0),
                disabled,
                None,
            ) {
                if picked == ACTION_BROWSE_WALL {
                    state.browse_wallpaper_dark = false;
                    open_wallpaper_dialog(ui, state);
                } else if picked == ACTION_REMOVE_WALL {
                    remove_wallpaper_from_library(state, &cur_lw);
                } else if let Err(err) =
                    crate::edit_config(|c| c.theme_light_wallpaper = picked.clone())
                {
                    state.toast(ToastKind::Error, err);
                } else {
                    let mut ch = AppearanceChanges::default();
                    ch.wallpaper[0] = true;
                    crate::theme::engine::apply_current_side(ch);
                }
            }
        });

        row_divider(ui, p);
        // Dark wallpaper
        let cur_dw = cfg.theme_dark_wallpaper.clone();
        setting_row(ui, p, &t_pub("theme_dark_wall"), None, disabled, |ui| {
            if let Some(picked) = menu_select(
                ui,
                p,
                &wallpaper_label(&cur_dw),
                &cur_dw,
                &dark_wall_choices,
                Sizing::Fixed(184.0),
                disabled,
                None,
            ) {
                if picked == ACTION_BROWSE_WALL {
                    state.browse_wallpaper_dark = true;
                    open_wallpaper_dialog(ui, state);
                } else if picked == ACTION_REMOVE_WALL {
                    remove_wallpaper_from_library(state, &cur_dw);
                } else if let Err(err) =
                    crate::edit_config(|c| c.theme_dark_wallpaper = picked.clone())
                {
                    state.toast(ToastKind::Error, err);
                } else {
                    let mut ch = AppearanceChanges::default();
                    ch.wallpaper[1] = true;
                    crate::theme::engine::apply_current_side(ch);
                }
            }
        });

        row_divider(ui, p);
        // Light cursor
        let cur_lc = cfg.theme_light_cursor_scheme.clone();
        setting_row(ui, p, &t_pub("theme_light_cursor"), None, disabled, |ui| {
            if let Some(picked) = menu_select(
                ui,
                p,
                &cursor_label(&cur_lc),
                &cur_lc,
                &cursor_choices,
                Sizing::Fixed(184.0),
                disabled,
                None,
            ) {
                if picked == ACTION_INSTALL_INF {
                    open_inf_dialog(ui, state);
                } else if let Err(err) =
                    crate::edit_config(|c| c.theme_light_cursor_scheme = picked.clone())
                {
                    state.toast(ToastKind::Error, err);
                } else {
                    let mut ch = AppearanceChanges::default();
                    ch.cursor[0] = true;
                    crate::theme::engine::apply_current_side(ch);
                }
            }
        });

        row_divider(ui, p);
        // Dark cursor
        let cur_dc = cfg.theme_dark_cursor_scheme.clone();
        setting_row(ui, p, &t_pub("theme_dark_cursor"), None, disabled, |ui| {
            if let Some(picked) = menu_select(
                ui,
                p,
                &cursor_label(&cur_dc),
                &cur_dc,
                &cursor_choices,
                Sizing::Fixed(184.0),
                disabled,
                None,
            ) {
                if picked == ACTION_INSTALL_INF {
                    open_inf_dialog(ui, state);
                } else if let Err(err) =
                    crate::edit_config(|c| c.theme_dark_cursor_scheme = picked.clone())
                {
                    state.toast(ToastKind::Error, err);
                } else {
                    let mut ch = AppearanceChanges::default();
                    ch.cursor[1] = true;
                    crate::theme::engine::apply_current_side(ch);
                }
            }
        });
    });

    // ---- Appearance Restore Card -------------------------------------------
    section_label(ui, p, &t_pub("section_appearance_restore"));
    let restore_busy = crate::theme::engine::restore_running();
    l1_card(ui, p, |ui| {
        let has_snap = crate::appearance::has_restore_snapshot();
        setting_row(
            ui,
            p,
            &t_pub("theme_restore_prev_title"),
            Some(&t_pub(if has_snap {
                "theme_restore_prev_sub"
            } else {
                "settings_restore_prev_missing"
            })),
            false,
            |ui| {
                if ui
                    .button(t_pub("btn_restore"))
                    .outline()
                    .small()
                    .disabled(restore_busy || !has_snap)
                    .tooltip(t_pub("tip_theme_restore_prev"))
                    .clicked()
                    && crate::theme::engine::restore_appearance(false, 1)
                {
                    state.toast(ToastKind::Info, t_pub("settings_restore_started"));
                }
            },
        );

        row_divider(ui, p);
        setting_row(
            ui,
            p,
            &t_pub("theme_restore_def_title"),
            Some(&t_pub("theme_restore_def_sub")),
            false,
            |ui| {
                if ui
                    .button(t_pub("btn_reset"))
                    .outline()
                    .small()
                    .disabled(restore_busy)
                    .clicked()
                {
                    state.open_confirm(ConfirmModal::RestoreDefaultAppearance);
                }
            },
        );
    });
}

fn open_wallpaper_dialog(ui: &mut Ui<'_>, state: &mut UiState) {
    crate::ui::prepare_file_dialog(ui, state);
    let dlg = FileDialog::open_file()
        .title(t_pub("settings_wallpaper_browse_title"))
        .filter(
            t_pub("settings_wallpaper_filter"),
            &[
                "jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp", "heic",
            ],
        );
    ui.show_file_dialog("browse_wallpaper", dlg);
}

fn open_inf_dialog(ui: &mut Ui<'_>, state: &mut UiState) {
    crate::ui::prepare_file_dialog(ui, state);
    let dlg = FileDialog::open_file()
        .title(t_pub("settings_inf_browse_title"))
        .filter(t_pub("settings_inf_filter"), &["inf"]);
    ui.show_file_dialog("install_cursor_inf", dlg);
}

fn build_wallpaper_choices(
    cfg: &candykit_core::config::Config,
    current: &str,
) -> Vec<MenuChoice<String>> {
    let mut opts = vec![MenuChoice::Option {
        value: String::new(),
        label: t_pub("settings_appearance_none"),
    }];
    let mut seen: Vec<String> = Vec::new();
    for path in cfg
        .theme_wallpapers
        .iter()
        .chain(std::iter::once(&cfg.theme_light_wallpaper))
        .chain(std::iter::once(&cfg.theme_dark_wallpaper))
    {
        let trimmed = path.trim();
        if trimmed.is_empty() || seen.iter().any(|s| s.eq_ignore_ascii_case(trimmed)) {
            continue;
        }
        seen.push(trimmed.to_string());
        opts.push(MenuChoice::Option {
            value: trimmed.to_string(),
            label: wallpaper_label(trimmed),
        });
    }
    opts.push(MenuChoice::Sep);
    opts.push(MenuChoice::Action {
        value: ACTION_BROWSE_WALL.to_string(),
        label: t_pub("theme_browse_wall"),
        danger: false,
    });
    if !current.trim().is_empty() {
        opts.push(MenuChoice::Action {
            value: ACTION_REMOVE_WALL.to_string(),
            label: t_pub("settings_wall_remove_row"),
            danger: true,
        });
    }
    opts
}

fn build_cursor_choices(schemes: &[String]) -> Vec<MenuChoice<String>> {
    let mut opts = vec![MenuChoice::Option {
        value: String::new(),
        label: t_pub("settings_appearance_none"),
    }];
    for scheme in schemes {
        opts.push(MenuChoice::Option {
            value: scheme.clone(),
            label: scheme.clone(),
        });
    }
    opts.push(MenuChoice::Sep);
    opts.push(MenuChoice::Action {
        value: ACTION_INSTALL_INF.to_string(),
        label: t_pub("theme_install_inf"),
        danger: false,
    });
    opts
}

fn location_status_text(cfg: &candykit_core::config::Config) -> String {
    if cfg.theme_mode != "sunrise" {
        return t_pub("settings_theme_fixed");
    }
    let fallback = t_pub(crate::theme::engine::location(false).2);
    if !cfg.theme_ip_location_enabled {
        return t_args("settings_location_auto_status", &[&fallback]);
    }
    match crate::iplocate::status() {
        crate::iplocate::Status::Resolved(city) => {
            t_args("settings_location_ip_resolved", &[&city])
        }
        crate::iplocate::Status::Querying => t_args("settings_location_ip_pending", &[&fallback]),
        crate::iplocate::Status::Failed => t_args("settings_location_ip_failed", &[&fallback]),
        crate::iplocate::Status::NotRequested => {
            t_args("settings_location_ip_not_requested", &[&fallback])
        }
    }
}
