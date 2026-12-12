//! Page 6: Screen HUD — independent top-level page for Lock Key HUD notices.
//!
//! Features a unified header master toggle (matching Theme/Auto/Ctx) and a
//! live WYSIWYG desktop-bottom pill preview stage that mirrors the active
//! settings and triggers the real desktop `UpdateLayeredWindow` HUD on click
//! (alternating On/Off states so users can test both appearances directly).

use cpui::{Style, Ui};

use crate::ui::state::{ToastKind, UiState};
use crate::ui::tokens::{CandyPalette, FS_BODY, FS_META, R_CARD, decel};
use crate::ui::widgets::{
    ContainerDynExt, TagTone, chip_button, l1_card, page_header, pill_tag, row_divider, setting_row,
};
use crate::{cfg_map, t_pub};

fn first_enabled_vk(cfg: &candykit_core::config::Config) -> Option<i32> {
    if cfg.lock_keys_caps_enabled {
        Some(crate::popups::VK_CAPITAL)
    } else if cfg.lock_keys_num_enabled {
        Some(crate::popups::VK_NUMLOCK)
    } else if cfg.lock_keys_scroll_enabled {
        Some(crate::popups::VK_SCROLL)
    } else {
        None
    }
}

fn vk_is_enabled(cfg: &candykit_core::config::Config, vk: i32) -> bool {
    match vk {
        crate::popups::VK_CAPITAL => cfg.lock_keys_caps_enabled,
        crate::popups::VK_NUMLOCK => cfg.lock_keys_num_enabled,
        crate::popups::VK_SCROLL => cfg.lock_keys_scroll_enabled,
        _ => false,
    }
}

fn vk_label(vk: i32) -> &'static str {
    match vk {
        crate::popups::VK_CAPITAL => "Caps Lock",
        crate::popups::VK_NUMLOCK => "Num Lock",
        _ => "Scroll Lock",
    }
}

pub fn render_header(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let lock_on = cfg_map(|c| c.lock_keys_enabled);
    page_header(ui, p, &t_pub("page_hud"), |ui| {
        let mut enabled = lock_on;
        if ui.switch(&mut enabled, "").changed() {
            if let Err(err) = crate::edit_config(|c| c.lock_keys_enabled = enabled) {
                state.toast(ToastKind::Error, err);
            } else {
                crate::refresh_status();
            }
        }
    });
}

pub fn render(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let cfg = cfg_map(Clone::clone);
    let any_key = first_enabled_vk(&cfg);
    if !vk_is_enabled(&cfg, state.hud_preview_vk)
        && let Some(vk) = any_key
    {
        state.hud_preview_vk = vk;
    }
    let stage_interactive = cfg.lock_keys_enabled && any_key.is_some();

    // ---- Live WYSIWYG Desktop HUD Preview Stage ----------------------------
    let stage_op = ui.animate_with(
        "hud_stage_op",
        if stage_interactive { 1.0 } else { 0.54 },
        decel(0.15, state.reduced_motion),
    );
    let mut stage = ui
        .column()
        .w_fill()
        .bg(p.l1)
        .border(1.0, p.outline)
        .rounded(R_CARD)
        .px(16.0)
        .mb(12.0)
        .items_center()
        .opacity(stage_op);
    if !p.dark {
        stage = stage.shadow(4.0, 1.0, p.shadow_card);
    }
    if stage_interactive {
        stage = stage
            .hover(move |s| s.bg(p.row_hover).border(1.0, p.outline_hover))
            .active(move |s| s.bg(p.row_active).border(1.0, p.outline_hover));
    }
    let stage_resp = stage.body_with_response(|ui| {
        // Equal 16px breathing space above and below the preview pill
        ui.row()
            .w_fill()
            .py(16.0)
            .justify_center()
            .items_center()
            .body(|ui| {
                // Miniature 1:1 desktop L3 floating card (fixed 38px height prevents layout shift)
                let mut pill = ui
                    .row()
                    .h(38.0)
                    .bg(p.l3)
                    .border(1.0, p.outline)
                    .rounded(12.0)
                    .px(14.0)
                    .gap(10.0)
                    .items_center();
                if !p.dark {
                    pill = pill.shadow(8.0, 2.0, p.shadow_l3);
                }
                pill.body(|ui| {
                    let dot_color = if stage_interactive && state.hud_preview_on {
                        p.success
                    } else {
                        p.text3
                    };
                    ui.container(Style::default().w(8.0).h(8.0).rounded(4.0).bg(dot_color));
                    let title = if !cfg.lock_keys_enabled {
                        t_pub("hud_preview_off")
                    } else if any_key.is_none() {
                        t_pub("hud_preview_none")
                    } else {
                        vk_label(state.hud_preview_vk).to_string()
                    };
                    ui.text(title)
                        .text_size(FS_BODY)
                        .font_semibold()
                        .text_color(p.text1);
                    if stage_interactive {
                        let (badge_lbl, badge_tone) = if state.hud_preview_on {
                            (t_pub("lock_keys_on"), TagTone::Success)
                        } else {
                            (t_pub("lock_keys_off"), TagTone::Neutral)
                        };
                        pill_tag(ui, p, &badge_lbl, badge_tone);
                    }
                });
            });

        ui.separator();

        ui.row()
            .w_fill()
            .py(10.0)
            .justify_between()
            .items_center()
            .body(|ui| {
                let status_sub = if !cfg.lock_keys_enabled {
                    t_pub("hud_preview_sub_off")
                } else if any_key.is_none() {
                    t_pub("hud_preview_sub_none")
                } else if cfg.lock_keys_skip_fullscreen {
                    t_pub("hud_preview_sub_fs")
                } else {
                    t_pub("hud_preview_sub_always")
                };
                ui.text(status_sub).text_size(FS_META).text_color(p.text3);
                if stage_interactive {
                    ui.text(t_pub("hud_preview_click_hint"))
                        .text_size(FS_META)
                        .font_medium()
                        .text_color(p.primary);
                }
            });
    });

    if stage_interactive && stage_resp.clicked() {
        state.hud_preview_on = !state.hud_preview_on;
        crate::popups::show(state.hud_preview_vk, state.hud_preview_on);
    }

    // ---- Lock Key Options Card ---------------------------------------------
    let sub_disabled = !cfg.lock_keys_enabled;
    l1_card(ui, p, |ui| {
        setting_row(
            ui,
            p,
            &t_pub("hud_keys_label"),
            Some(&t_pub("hud_keys_sub")),
            sub_disabled,
            |ui| {
                ui.row().gap(5.0).body(|ui| {
                    if chip_button(
                        ui,
                        "lock_caps",
                        p,
                        "Caps Lock",
                        cfg.lock_keys_caps_enabled,
                        None,
                        sub_disabled,
                        state.reduced_motion,
                    ) {
                        let next = !cfg.lock_keys_caps_enabled;
                        if let Err(err) = crate::edit_config(|c| c.lock_keys_caps_enabled = next) {
                            state.toast(ToastKind::Error, err);
                        } else if next {
                            state.hud_preview_vk = crate::popups::VK_CAPITAL;
                            state.hud_preview_on = true;
                        }
                    }
                    if chip_button(
                        ui,
                        "lock_num",
                        p,
                        "Num Lock",
                        cfg.lock_keys_num_enabled,
                        None,
                        sub_disabled,
                        state.reduced_motion,
                    ) {
                        let next = !cfg.lock_keys_num_enabled;
                        if let Err(err) = crate::edit_config(|c| c.lock_keys_num_enabled = next) {
                            state.toast(ToastKind::Error, err);
                        } else if next {
                            state.hud_preview_vk = crate::popups::VK_NUMLOCK;
                            state.hud_preview_on = true;
                        }
                    }
                    if chip_button(
                        ui,
                        "lock_scroll",
                        p,
                        "Scroll Lock",
                        cfg.lock_keys_scroll_enabled,
                        None,
                        sub_disabled,
                        state.reduced_motion,
                    ) {
                        let next = !cfg.lock_keys_scroll_enabled;
                        if let Err(err) = crate::edit_config(|c| c.lock_keys_scroll_enabled = next)
                        {
                            state.toast(ToastKind::Error, err);
                        } else if next {
                            state.hud_preview_vk = crate::popups::VK_SCROLL;
                            state.hud_preview_on = true;
                        }
                    }
                });
            },
        );

        row_divider(ui, p);
        let mut skip_fs = cfg.lock_keys_skip_fullscreen;
        setting_row(
            ui,
            p,
            &t_pub("settings_notification_fullscreen"),
            Some(&t_pub("hud_fullscreen_sub")),
            sub_disabled,
            |ui| {
                if ui.switch(&mut skip_fs, "").changed()
                    && let Err(err) = crate::edit_config(|c| c.lock_keys_skip_fullscreen = skip_fs)
                {
                    state.toast(ToastKind::Error, err);
                }
            },
        );
    });
}
