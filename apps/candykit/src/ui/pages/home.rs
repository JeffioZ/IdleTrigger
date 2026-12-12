//! Page 1: Home — Overview header, two Bento dashboard cards (Stay Awake +
//! Day/Night), and the 4-row More features card. Fits cleanly inside the
//! fixed `700 × 540` window without scroll.
//!
//! Business redlines:
//! - NEVER re-add the removed Lock / Turn off display / Sleep quick buttons.
//! - Timed Stay Awake is a pure runtime overlay (never writes `config.toml`).

use cpui::{IconName, Sizing, Ui};

use crate::ui::state::{Page, ToastKind, UiState};
use crate::ui::tokens::{
    CandyPalette, FS_BODY, FS_CARD, FS_CTRL, FS_META, FS_PAGE, FS_SUB, R_CARD, decel,
};
use crate::ui::widgets::{
    ContainerDynExt, TagTone, animated_icon_badge, chip_button, draw_solar_micro_bar, l1_card,
    pill_tag, row_divider, row_icon_box, vertical_row_divider,
};
use crate::{cfg_map, t_args, t_pub};

fn fmt_mm_ss(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins:02}:{rem:02}")
}

fn local_now_minutes() -> i32 {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    i32::from(now.wHour) * 60 + i32::from(now.wMinute)
}

pub fn render_header(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState, window_h: f32) {
    let threshold = cfg_map(|c| c.nosleep_battery_threshold);
    let (on_ac, bat_pct) = crate::power_supply_snapshot();
    let mut open_power = false;
    ui.row()
        .w_fill()
        .justify_between()
        .items_center()
        .body(|ui| {
            ui.text(t_pub("home_title"))
                .text_size(FS_PAGE)
                .font_semibold()
                .text_color(p.text1);
            // Only show the power-supply pill on battery-equipped devices
            // (desktops without a battery are always on AC power).
            if let Some(pct) = bat_pct {
                let supply_text = if on_ac {
                    t_args("home_supply_ac_pct", &[&pct.to_string()])
                } else {
                    t_args("home_supply_battery_pct", &[&pct.to_string()])
                };
                let low_bat = !on_ac && pct < threshold.max(15);
                let warn_t = ui.animate_with(
                    "home_supply_warn",
                    if low_bat { 1.0 } else { 0.0 },
                    decel(0.15, state.reduced_motion),
                );
                let supply_dot = p.success.mix(p.warning, warn_t);
                let pill_resp = ui
                    .row()
                    .items_center()
                    .gap(6.0)
                    .px(10.0)
                    .py(4.0)
                    .rounded(99.0)
                    .bg(p.l1)
                    .border(1.0, p.outline)
                    .hover(move |s| s.bg(p.row_hover).border(1.0, p.outline_hover))
                    .active(move |s| s.bg(p.row_active))
                    .body_with_response(|ui| {
                        ui.container(
                            cpui::Style::default()
                                .w(6.0)
                                .h(6.0)
                                .rounded(99.0)
                                .bg(supply_dot),
                        );
                        ui.text(&supply_text)
                            .text_size(FS_SUB)
                            .font_medium()
                            .tabular_nums(true)
                            .text_color(p.text2);
                    });
                ui.tooltip_with(&pill_resp, t_pub("tip_home_power_supply"));
                if pill_resp.clicked() {
                    open_power = true;
                }
            }
        });
    if open_power {
        state.navigate_to(Page::Power, window_h);
    }
}

pub fn render(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState, window_h: f32) {
    let cfg = cfg_map(Clone::clone);
    let power = crate::effective_power_state();
    let timed = crate::timed_nosleep_state();
    let timed_secs = timed.map(|(d, _)| d.as_secs()).unwrap_or(0);
    let awake = power.awake || cfg.nosleep_enabled || timed.is_some();
    let reduced = state.reduced_motion;

    // ---- Top 2-column Bento grid -------------------------------------------
    ui.grid_cols(2).w_fill().gap(11.0).body(|ui| {
        // ---- Bento 1: Stay Awake -------------------------------------------
        {
            let mut card = ui
                .column()
                .w_fill()
                .h_fill()
                .bg(p.l1)
                .border(1.0, p.outline)
                .rounded(R_CARD)
                .px(14.0)
                .py(12.0)
                .gap(9.0);
            if !p.dark {
                card = card.shadow(4.0, 1.0, p.shadow_card);
            }
            card.body(|ui| {
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .gap(8.0)
                    .body(|ui| {
                        ui.row()
                            .w(Sizing::FILL)
                            .items_center()
                            .gap(10.0)
                            .body(|ui| {
                                animated_icon_badge(
                                    ui,
                                    "home_awake",
                                    p,
                                    IconName::Zap,
                                    awake,
                                    false,
                                    reduced,
                                );
                                ui.column().w(Sizing::FILL).gap(1.0).body(|ui| {
                                    ui.text(t_pub("power_nosleep"))
                                        .text_size(FS_CARD)
                                        .font_semibold()
                                        .text_color(p.text1);
                                    let sub = if timed_secs > 0 {
                                        t_args("home_awake_timed", &[&fmt_mm_ss(timed_secs)])
                                    } else if power.paused {
                                        t_pub("status_paused_by_automation")
                                    } else if power.lock_paused {
                                        t_pub("status_paused_by_lock")
                                    } else if power.requested && !power.battery_allowed {
                                        t_pub("status_paused")
                                    } else if cfg.nosleep_enabled {
                                        if cfg.keep_screen_on {
                                            t_pub("home_awake_on_screen")
                                        } else {
                                            t_pub("home_awake_on")
                                        }
                                    } else if power.awake {
                                        t_pub("home_awake_on")
                                    } else {
                                        t_pub("home_awake_off")
                                    };
                                    ui.text(sub)
                                        .text_size(FS_SUB)
                                        .tabular_nums(true)
                                        .text_color(p.text2)
                                        .truncate();
                                });
                            });

                        let mut on = cfg.nosleep_enabled;
                        if ui
                            .switch(&mut on, "")
                            .tooltip(t_pub("tip_nosleep"))
                            .changed()
                        {
                            toggle_nosleep(state, on);
                        }
                    });

                // Timed preset chips (pure runtime overlay)
                let timed_tip = t_pub("tip_nosleep_timed_presets");
                let armed_mins = crate::timed_armed_minutes();
                ui.row().w_fill().gap(5.0).body(|ui| {
                    for (mins, key) in [
                        (30u64, "chip_30m_short"),
                        (60, "chip_1h_short"),
                        (120, "chip_2h_short"),
                    ] {
                        let active = timed.is_some() && armed_mins == Some(mins);
                        if chip_button(
                            ui,
                            ("timed", mins),
                            p,
                            &t_pub(key),
                            active,
                            Some(&timed_tip),
                            false,
                            reduced,
                        ) {
                            if active {
                                crate::clear_timed_nosleep();
                                state.timed_total_secs = 0;
                            } else {
                                let secs = mins * 60;
                                state.timed_total_secs = secs;
                                crate::set_timed_nosleep_preset(mins);
                            }
                        }
                    }
                });

                ui.spacer();
                ui.separator();

                // In-place bottom micro-strip: timed countdown progress when active,
                // otherwise compact power policy summary (zero height jump on toggle).
                if timed_secs > 0 {
                    let total = state.timed_total_secs.max(timed_secs).max(1);
                    let frac = (timed_secs as f64 / total as f64).clamp(0.0, 1.0);
                    ui.column().w_fill().gap(5.0).body(|ui| {
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .body(|ui| {
                                ui.text(t_args("home_timed_left", &[&fmt_mm_ss(timed_secs)]))
                                    .text_size(FS_META)
                                    .font_medium()
                                    .tabular_nums(true)
                                    .text_color(p.primary_variant);
                                if ui
                                    .button(t_pub("menu_nosleep_timed_cancel"))
                                    .link()
                                    .small()
                                    .clicked()
                                {
                                    crate::clear_timed_nosleep();
                                    state.timed_total_secs = 0;
                                }
                            });
                        ui.progress(frac).w_fill();
                    });
                } else {
                    let policy_val = t_pub(if cfg.keep_screen_on {
                        "home_policy_screen_on"
                    } else {
                        "home_policy_system_only"
                    });
                    let battery_val = if cfg.nosleep_on_battery {
                        t_args(
                            "home_battery_threshold",
                            &[&cfg.nosleep_battery_threshold.to_string()],
                        )
                    } else {
                        t_pub("home_battery_ac_only")
                    };
                    ui.column().w_fill().gap(3.0).body(|ui| {
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .body(|ui| {
                                ui.text(t_pub("home_policy_label"))
                                    .text_size(FS_META)
                                    .text_color(p.text3);
                                ui.text(&policy_val)
                                    .text_size(FS_META)
                                    .font_medium()
                                    .text_color(p.text2);
                            });
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .body(|ui| {
                                ui.text(t_pub("home_battery_label"))
                                    .text_size(FS_META)
                                    .text_color(p.text3);
                                ui.text(&battery_val)
                                    .text_size(FS_META)
                                    .tabular_nums(true)
                                    .text_color(p.text2);
                            });
                    });
                }
            });
        }

        // ---- Bento 2: Day / Night ------------------------------------------
        {
            let mut card = ui
                .column()
                .w_fill()
                .h_fill()
                .bg(p.l1)
                .border(1.0, p.outline)
                .rounded(R_CARD)
                .px(14.0)
                .py(12.0)
                .gap(9.0);
            if !p.dark {
                card = card.shadow(4.0, 1.0, p.shadow_card);
            }
            card.body(|ui| {
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .gap(8.0)
                    .body(|ui| {
                        ui.row()
                            .w(Sizing::FILL)
                            .items_center()
                            .gap(10.0)
                            .body(|ui| {
                                let icon = if state.dark {
                                    IconName::Moon
                                } else {
                                    IconName::Sun
                                };
                                animated_icon_badge(
                                    ui,
                                    "home_theme",
                                    p,
                                    icon,
                                    false,
                                    true,
                                    reduced,
                                );
                                ui.column().w(Sizing::FILL).gap(1.0).body(|ui| {
                                    ui.text(t_pub("menu_theme_switch"))
                                        .text_size(FS_CARD)
                                        .font_semibold()
                                        .text_color(p.text1);
                                    ui.text(home_theme_subtitle(&cfg, state.dark))
                                        .text_size(FS_SUB)
                                        .tabular_nums(true)
                                        .text_color(p.text2)
                                        .truncate();
                                });
                            });

                        let mut auto_on = cfg.theme_switch_enabled;
                        if ui.switch(&mut auto_on, "").changed() {
                            crate::theme::engine::toggle_enabled();
                            crate::refresh_status();
                        }
                    });

                let snooze_tip = t_pub("tip_theme_snooze_presets");
                let snooze_armed = crate::snooze_armed_kind();
                let snooze_disabled = !cfg.theme_switch_enabled;
                let snooze_until = crate::theme::engine::snooze_deadline_text();
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .gap(6.0)
                    .body(|ui| {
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

                        // Single native disable dim (no parent opacity double-dimming)
                        ui.row().gap(5.0).body(|ui| {
                            for (kind, key) in [(1u8, "chip_snooze_30m"), (2, "chip_1h_short")] {
                                let active = snooze_until.is_some() && snooze_armed == Some(kind);
                                if chip_button(
                                    ui,
                                    ("home_snooze", kind),
                                    p,
                                    &t_pub(key),
                                    active,
                                    Some(&snooze_tip),
                                    snooze_disabled,
                                    reduced,
                                ) {
                                    if active {
                                        crate::clear_theme_snooze();
                                    } else {
                                        crate::set_theme_snooze_preset(kind);
                                    }
                                }
                            }
                        });
                    });

                ui.spacer();
                ui.separator();

                // Compute 24h light/dark window for the compact solar micro-bar
                let is_sunrise = cfg.theme_mode == "sunrise";
                let (rise_min, set_min) = if is_sunrise {
                    crate::theme::engine::solar_window(cfg.theme_ip_location_enabled)
                        .unwrap_or_else(|| {
                            (
                                candykit_core::automation::parse_hhmm(&cfg.theme_light_time)
                                    .unwrap_or(420),
                                candykit_core::automation::parse_hhmm(&cfg.theme_dark_time)
                                    .unwrap_or(1140),
                            )
                        })
                } else {
                    (
                        candykit_core::automation::parse_hhmm(&cfg.theme_light_time).unwrap_or(420),
                        candykit_core::automation::parse_hhmm(&cfg.theme_dark_time).unwrap_or(1140),
                    )
                };
                let now_min = local_now_minutes();

                // In-place bottom micro-strip: snooze status + solar bar when snoozed,
                // otherwise 24h solar progress micro-bar + sunrise/now/sunset ticks.
                if let Some(ref until_str) = snooze_until
                    && cfg.theme_switch_enabled
                {
                    ui.column().w_fill().gap(5.0).body(|ui| {
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .body(|ui| {
                                ui.text(t_args("home_snooze_until", &[until_str]))
                                    .text_size(FS_META)
                                    .font_medium()
                                    .tabular_nums(true)
                                    .text_color(p.primary_variant);
                                if ui
                                    .button(t_pub("btn_cancel_snooze"))
                                    .link()
                                    .small()
                                    .clicked()
                                {
                                    crate::clear_theme_snooze();
                                }
                            });
                        draw_solar_micro_bar(ui, p, rise_min, set_min, now_min, reduced);
                    });
                } else {
                    let solar_op = ui.animate_with(
                        "home_solar_op",
                        if cfg.theme_switch_enabled { 1.0 } else { 0.54 },
                        decel(0.15, reduced),
                    );
                    let rise_hhmm = format!("{:02}:{:02}", rise_min / 60, rise_min % 60);
                    let set_hhmm = format!("{:02}:{:02}", set_min / 60, set_min % 60);
                    let now_hhmm = format!(
                        "{:02}:{:02}",
                        (now_min / 60).clamp(0, 23),
                        (now_min % 60).clamp(0, 59)
                    );
                    let rise_lbl = format!(
                        "{rise_hhmm} {}",
                        t_pub(if is_sunrise {
                            "theme_sunrise_short"
                        } else {
                            "theme_light_short"
                        })
                    );
                    let set_lbl = format!(
                        "{set_hhmm} {}",
                        t_pub(if is_sunrise {
                            "theme_sunset_short"
                        } else {
                            "theme_dark_short"
                        })
                    );
                    let now_lbl = t_args("theme_solar_now", &[&now_hhmm]);
                    ui.column().w_fill().gap(4.0).opacity(solar_op).body(|ui| {
                        draw_solar_micro_bar(ui, p, rise_min, set_min, now_min, reduced);
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .body(|ui| {
                                ui.text(&rise_lbl)
                                    .text_size(FS_META)
                                    .tabular_nums(true)
                                    .text_color(p.text3);
                                ui.text(&now_lbl)
                                    .text_size(FS_META)
                                    .font_medium()
                                    .tabular_nums(true)
                                    .text_color(p.text2);
                                ui.text(&set_lbl)
                                    .text_size(FS_META)
                                    .tabular_nums(true)
                                    .text_color(p.text3);
                            });
                    });
                }
            });
        }
    });

    // ---- Section: More features (4 rows) -----------------------------------
    ui.text(t_pub("section_more_features"))
        .text_size(FS_CTRL)
        .font_semibold()
        .text_color(p.text3)
        .mt(11.0)
        .mb(6.0)
        .ml(2.0);
    l1_card(ui, p, |ui| {
        // Row 1: Idle Monitoring
        let (idle_tag, idle_tone) = if let Some(left) = crate::warning::active_seconds_left() {
            (
                t_args(
                    "status_monitor_warning",
                    &[
                        &left.to_string(),
                        &t_pub(&format!("menu_action_{}", cfg.idle_action)),
                    ],
                ),
                TagTone::Warning,
            )
        } else if awake {
            (t_pub("status_paused_by_nosleep"), TagTone::Neutral)
        } else if cfg.idle_enabled {
            (t_pub("home_idle_running"), TagTone::Primary)
        } else {
            (t_pub("home_awake_off"), TagTone::Neutral)
        };
        let idle_sub = t_args(
            "home_idle_sub",
            &[
                &cfg.idle_timeout_minutes.to_string(),
                &t_pub(&format!("menu_action_{}", cfg.idle_action)),
            ],
        );
        let (nav, tog) = home_feature_row(
            ui,
            p,
            IconName::Hourglass,
            &t_pub("power_idle"),
            &idle_tag,
            idle_tone,
            &idle_sub,
            &t_pub("tip_idle"),
            cfg.idle_enabled,
        );
        if nav {
            state.navigate_to(Page::Power, window_h);
        }
        if let Some(next) = tog {
            toggle_idle(state, next);
        }

        row_divider(ui, p);

        // Row 2: Automatic Tasks
        let (auto_total, auto_enabled) = {
            let rules = crate::runtime::lock(&crate::automation::RULES);
            (rules.len(), rules.iter().filter(|r| r.enabled).count())
        };
        let (auto_tag, auto_tone) = if cfg.automation_enabled {
            (
                t_args("status_automation_count", &[&auto_enabled.to_string()]),
                TagTone::Success,
            )
        } else {
            (t_pub("home_auto_paused"), TagTone::Neutral)
        };
        let auto_sub = if auto_total == 0 {
            t_pub("automation_overview_empty")
        } else if !cfg.automation_enabled {
            t_args("automation_overview_paused", &[&auto_total.to_string()])
        } else if let Some(next) = crate::automation::next_scheduled() {
            t_args("automation_next_format", &[&next])
        } else {
            t_pub("automation_no_upcoming")
        };
        let (nav, tog) = home_feature_row(
            ui,
            p,
            IconName::Clock,
            &t_pub("menu_automation_section"),
            &auto_tag,
            auto_tone,
            &auto_sub,
            "",
            cfg.automation_enabled,
        );
        if nav {
            state.navigate_to(Page::Auto, window_h);
        }
        if let Some(next) = tog {
            if let Err(err) = crate::edit_config(|c| c.automation_enabled = next) {
                state.toast(ToastKind::Error, err);
            } else {
                crate::apply_stay_awake();
                crate::refresh_status();
            }
        }

        row_divider(ui, p);

        // Row 3: Context Menu+
        let ctx_rule_cnt = crate::runtime::lock(&crate::ctx::exec::CTX_RULES)
            .iter()
            .filter(|r| !r.separator)
            .count();
        let (ctx_tag, ctx_tone) = if cfg.ctx_menu_enabled {
            (t_pub("status_enabled"), TagTone::Primary)
        } else {
            (t_pub("home_awake_off"), TagTone::Neutral)
        };
        let ctx_sub = if cfg.ctx_copy_enabled {
            t_args("home_ctx_sub", &[&ctx_rule_cnt.to_string()])
        } else {
            t_args("home_ctx_sub_rules_only", &[&ctx_rule_cnt.to_string()])
        };
        let (nav, tog) = home_feature_row(
            ui,
            p,
            IconName::Menu,
            &t_pub("ctx_manager_title"),
            &ctx_tag,
            ctx_tone,
            &ctx_sub,
            "",
            cfg.ctx_menu_enabled,
        );
        if nav {
            state.navigate_to(Page::Ctx, window_h);
        }
        if let Some(next) = tog {
            if let Err(err) = crate::edit_config(|c| c.ctx_menu_enabled = next) {
                state.toast(ToastKind::Error, err);
            } else {
                crate::ctx::menu::sync("home-toggle");
                crate::refresh_status();
            }
        }

        row_divider(ui, p);

        // Row 4: Screen HUD (Lock Keys)
        let lock_tag = if cfg.lock_keys_enabled {
            let mut parts = Vec::new();
            if cfg.lock_keys_caps_enabled {
                parts.push("Caps");
            }
            if cfg.lock_keys_num_enabled {
                parts.push("Num");
            }
            if cfg.lock_keys_scroll_enabled {
                parts.push("Scroll");
            }
            if parts.is_empty() {
                t_pub("hud_keys_none_tag")
            } else {
                parts.join(" / ")
            }
        } else {
            t_pub("home_awake_off")
        };
        let lock_sub = t_pub(if cfg.lock_keys_skip_fullscreen {
            "home_hud_sub"
        } else {
            "home_hud_sub_always"
        });
        let (nav, tog) = home_feature_row(
            ui,
            p,
            IconName::Keyboard,
            &t_pub("page_hud"),
            &lock_tag,
            TagTone::Neutral,
            &lock_sub,
            "",
            cfg.lock_keys_enabled,
        );
        if nav {
            state.navigate_to(Page::Hud, window_h);
        }
        if let Some(next) = tog {
            if let Err(err) = crate::edit_config(|c| c.lock_keys_enabled = next) {
                state.toast(ToastKind::Error, err);
            } else {
                crate::refresh_status();
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn home_feature_row(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    icon: IconName,
    title: &str,
    tag_text: &str,
    tag_tone: TagTone,
    sub: &str,
    tip: &str,
    mut checked: bool,
) -> (bool, Option<bool>) {
    let mut navigated = false;
    let mut toggled = None;
    // Split-row pattern: navigable left zone with subtle chevron + vertical
    // divider separating the independent right-hand Switch.
    ui.row()
        .w_fill()
        .justify_between()
        .items_center()
        .gap(8.0)
        .pl(3.0)
        .pr(12.0)
        .py(3.0)
        .body(|ui| {
            let lead_resp = ui
                .row()
                .w(Sizing::FILL)
                .items_center()
                .gap(11.0)
                .px(9.0)
                .py(7.5)
                .rounded(9.0)
                .hover(move |s| s.bg(p.row_hover))
                .active(move |s| s.bg(p.row_active))
                .body_with_response(|ui| {
                    row_icon_box(ui, p, icon);
                    ui.column().w(Sizing::FILL).gap(1.0).body(|ui| {
                        ui.row().items_center().gap(7.0).body(|ui| {
                            ui.text(title)
                                .text_size(FS_BODY)
                                .font_medium()
                                .text_color(p.text1);
                            pill_tag(ui, p, tag_text, tag_tone);
                        });
                        ui.text(sub)
                            .text_size(FS_SUB)
                            .text_color(p.text2)
                            .truncate();
                    });
                    ui.icon(IconName::ChevronRight)
                        .size(13.0)
                        .text_color(p.text3);
                });
            if lead_resp.clicked() {
                navigated = true;
            }
            vertical_row_divider(ui, p);
            let mut sw = ui.switch(&mut checked, "");
            if !tip.is_empty() {
                sw = sw.tooltip(tip);
            }
            if sw.changed() {
                toggled = Some(checked);
            }
        });
    (navigated, toggled)
}

fn home_theme_subtitle(cfg: &candykit_core::config::Config, dark: bool) -> String {
    if !cfg.theme_switch_enabled {
        return t_pub(if dark {
            "home_theme_off_dark"
        } else {
            "home_theme_off_light"
        });
    }
    if let Some(manual) = crate::theme::engine::manual_override_status() {
        return manual;
    }
    if cfg.theme_mode == "sunrise"
        && let Some((rise, set)) = crate::theme::engine::solar_window(cfg.theme_ip_location_enabled)
    {
        let (key, mins) = if dark {
            ("home_theme_dark_rise", rise)
        } else {
            ("home_theme_light_set", set)
        };
        let hhmm = format!("{:02}:{:02}", mins / 60, mins % 60);
        return t_args(key, &[&hhmm]);
    }
    let (key, hhmm) = if dark {
        ("home_theme_dark_fixed", cfg.theme_light_time.as_str())
    } else {
        ("home_theme_light_fixed", cfg.theme_dark_time.as_str())
    };
    t_args(key, &[hhmm])
}

/// Shared Stay Awake toggle enforcing mutual exclusion with Idle Monitoring.
pub fn toggle_nosleep(state: &mut UiState, next: bool) {
    let was_idle = cfg_map(|c| c.idle_enabled);
    if let Err(err) = crate::edit_config(|c| {
        c.nosleep_enabled = next;
        if next {
            c.idle_enabled = false;
        }
    }) {
        state.toast(ToastKind::Error, err);
        return;
    }
    if next && was_idle {
        state.toast(ToastKind::Warning, t_pub("toast_nosleep_paused_idle"));
    }
    if !next {
        state.timed_total_secs = 0;
    }
    crate::apply_stay_awake();
    crate::refresh_status();
}

/// Shared Idle Monitoring toggle enforcing mutual exclusion with Stay Awake.
pub fn toggle_idle(state: &mut UiState, next: bool) {
    let was_awake = cfg_map(|c| c.nosleep_enabled) || crate::timed_nosleep_state().is_some();
    if let Err(err) = crate::edit_config(|c| {
        c.idle_enabled = next;
        if next {
            c.nosleep_enabled = false;
        }
    }) {
        state.toast(ToastKind::Error, err);
        return;
    }
    if next {
        crate::clear_timed_nosleep();
        state.timed_total_secs = 0;
        if was_awake {
            state.toast(ToastKind::Warning, t_pub("toast_idle_paused_nosleep"));
        }
    }
    crate::apply_stay_awake();
    crate::refresh_status();
}
