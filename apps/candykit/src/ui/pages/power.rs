//! Page 2: Power Management — Stay Awake settings & Idle Monitoring settings.

use cpui::Ui;

use crate::settings::model::IDLE_ACTIONS;
use crate::ui::pages::home::{toggle_idle, toggle_nosleep};
use crate::ui::state::{ToastKind, UiState};
use crate::ui::tokens::CandyPalette;
use crate::ui::widgets::{
    TagTone, int_input, l1_card, page_header, pill_tag, row_divider, section_label,
    section_label_first, setting_row,
};
use crate::{cfg_map, t_pub};

pub fn render_header(ui: &mut Ui<'_>, p: &CandyPalette) {
    let power = crate::effective_power_state();
    // Only show a pause-reason warning pill here (running states already live
    // in the global topbar badge — avoiding duplicate identical pills).
    let pause_pill = if !power.awake && power.paused {
        Some(t_pub("status_paused_by_automation"))
    } else if !power.awake && power.lock_paused {
        Some(t_pub("status_paused_by_lock"))
    } else if !power.awake && power.requested && !power.battery_allowed {
        Some(t_pub("status_paused"))
    } else {
        None
    };

    page_header(ui, p, &t_pub("page_power"), |ui| {
        if let Some(ref lbl) = pause_pill {
            pill_tag(ui, p, lbl, TagTone::Warning);
        }
    });
}

pub fn render(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let cfg = cfg_map(Clone::clone);
    let timed = crate::timed_nosleep_state();
    let awake = cfg.nosleep_enabled || timed.is_some();

    // ---- Section 1: Stay Awake ---------------------------------------------
    section_label_first(ui, p, &t_pub("settings_power_title"));
    l1_card(ui, p, |ui| {
        let mut nosleep = cfg.nosleep_enabled;
        setting_row(
            ui,
            p,
            &t_pub("power_enable_awake"),
            Some(&t_pub("power_enable_awake_sub")),
            false,
            |ui| {
                if ui
                    .switch(&mut nosleep, "")
                    .tooltip(t_pub("tip_nosleep"))
                    .changed()
                {
                    toggle_nosleep(state, nosleep);
                }
            },
        );

        row_divider(ui, p);
        let mut keep_screen = cfg.keep_screen_on;
        setting_row(ui, p, &t_pub("power_keep_screen"), None, !awake, |ui| {
            if ui.switch(&mut keep_screen, "").changed() {
                if let Err(err) = crate::edit_config(|c| c.keep_screen_on = keep_screen) {
                    state.toast(ToastKind::Error, err);
                } else {
                    crate::apply_stay_awake();
                    crate::refresh_status();
                }
            }
        });

        row_divider(ui, p);
        let mut pause_lock = cfg.nosleep_pause_on_lock;
        setting_row(
            ui,
            p,
            &t_pub("power_pause_lock"),
            Some(&t_pub("power_pause_lock_sub")),
            !awake,
            |ui| {
                if ui.switch(&mut pause_lock, "").changed() {
                    if let Err(err) = crate::edit_config(|c| c.nosleep_pause_on_lock = pause_lock) {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::apply_stay_awake();
                        crate::refresh_status();
                    }
                }
            },
        );

        row_divider(ui, p);
        let mut on_battery = cfg.nosleep_on_battery;
        setting_row(
            ui,
            p,
            &t_pub("settings_battery_allowed"),
            Some(&t_pub("power_battery_sub")),
            !awake,
            |ui| {
                if ui.switch(&mut on_battery, "").changed() {
                    if let Err(err) = crate::edit_config(|c| c.nosleep_on_battery = on_battery) {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::apply_stay_awake();
                        crate::refresh_status();
                    }
                }
            },
        );

        row_divider(ui, p);
        let mut threshold = cfg.nosleep_battery_threshold;
        setting_row(
            ui,
            p,
            &t_pub("settings_battery_threshold"),
            Some(&t_pub("power_threshold_sub")),
            !awake || !cfg.nosleep_on_battery,
            |ui| {
                if int_input(ui, "power_bat_threshold", &mut threshold, 0, 100, None) {
                    if let Err(err) =
                        crate::edit_config(|c| c.nosleep_battery_threshold = threshold)
                    {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::apply_stay_awake();
                        crate::refresh_status();
                    }
                }
            },
        );
    });

    // ---- Section 2: Idle Monitoring ----------------------------------------
    section_label(ui, p, &t_pub("settings_idle_title"));
    l1_card(ui, p, |ui| {
        let mut idle_on = cfg.idle_enabled;
        setting_row(
            ui,
            p,
            &t_pub("power_enable_idle"),
            Some(&t_pub("power_enable_idle_sub")),
            false,
            |ui| {
                if ui
                    .switch(&mut idle_on, "")
                    .tooltip(t_pub("tip_idle"))
                    .changed()
                {
                    toggle_idle(state, idle_on);
                }
            },
        );

        let idle_disabled = !cfg.idle_enabled;
        row_divider(ui, p);
        let mut enhanced = cfg.idle_enhanced_monitor;
        setting_row(
            ui,
            p,
            &t_pub("menu_idle_enhanced"),
            Some(&t_pub("power_enhanced_sub")),
            idle_disabled,
            |ui| {
                if ui.switch(&mut enhanced, "").changed()
                    && let Err(err) = crate::edit_config(|c| c.idle_enhanced_monitor = enhanced)
                {
                    state.toast(ToastKind::Error, err);
                }
            },
        );

        row_divider(ui, p);
        let mut pause_fs = cfg.idle_pause_fullscreen;
        setting_row(
            ui,
            p,
            &t_pub("settings_idle_pause_fullscreen"),
            Some(&t_pub("power_fullscreen_sub")),
            idle_disabled,
            |ui| {
                if ui.switch(&mut pause_fs, "").changed()
                    && let Err(err) = crate::edit_config(|c| c.idle_pause_fullscreen = pause_fs)
                {
                    state.toast(ToastKind::Error, err);
                }
            },
        );

        row_divider(ui, p);
        let mut timeout_min = cfg.idle_timeout_minutes;
        let mut warn_sec = cfg.idle_warning_seconds;
        let mut t_changed = false;
        let mut w_changed = false;
        setting_row(
            ui,
            p,
            &t_pub("power_idle_timeout_label"),
            None,
            idle_disabled,
            |ui| {
                t_changed = int_input(ui, "power_idle_timeout", &mut timeout_min, 1, 10080, None);
            },
        );

        row_divider(ui, p);
        setting_row(
            ui,
            p,
            &t_pub("power_idle_warning_label"),
            None,
            idle_disabled,
            |ui| {
                w_changed = int_input(
                    ui,
                    "power_idle_warn",
                    &mut warn_sec,
                    10,
                    3600,
                    Some(&t_pub("tip_idle_warning_seconds")),
                );
            },
        );

        if t_changed || w_changed {
            let max_warn = (timeout_min * 60 - 10).clamp(10, 3600);
            if warn_sec > max_warn {
                warn_sec = max_warn;
                state.toast(ToastKind::Error, t_pub("settings_error_warning_ge_idle"));
            }
            if let Err(err) = crate::edit_config(|c| {
                c.idle_timeout_minutes = timeout_min;
                c.idle_warning_seconds = warn_sec;
            }) {
                state.toast(ToastKind::Error, err);
            } else {
                crate::refresh_status();
            }
        }

        row_divider(ui, p);
        let action_options: Vec<(String, String)> = IDLE_ACTIONS
            .iter()
            .map(|key| ((*key).to_string(), t_pub(&format!("menu_action_{key}"))))
            .collect();
        let mut selected_action = cfg.idle_action.clone();
        setting_row(
            ui,
            p,
            &t_pub("settings_idle_action"),
            None,
            idle_disabled,
            |ui| {
                if ui
                    .select(&mut selected_action, &action_options)
                    .small()
                    .w(120.0)
                    .changed()
                {
                    if let Err(err) =
                        crate::edit_config(|c| c.idle_action = selected_action.clone())
                    {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::refresh_status();
                    }
                }
            },
        );
    });
}
