//! Page 5: Context Menu+ — Custom Rules (3 presets, separators, reordering with
//! boundary disables, undoable delete, grouped L1-card right sheet with
//! collapsible Advanced Options & native FileDialog browse buttons) and Menu
//! Options (submenu grouping, Win11 classic menu with Explorer restart confirm,
//! repair menu, Copy Path settings).

use candykit_core::ctx_menu as core_ctx;
use cpui::{Align, FileDialog, IconName, Side, Sizing, Ui};

use crate::ui::state::{ConfirmModal, CtxDrawer, CtxSubTab, ToastKind, UiState, UndoPayload};
use crate::ui::tokens::{CandyPalette, FS_BODY, FS_CTRL, FS_SUB, R_SHEET_CARD, decel};
use crate::ui::widgets::{
    ContainerDynExt, SheetDynExt, TagTone, UiDynExt, animated_paused_banner, ghost_icon_btn,
    l1_card, page_header, pill_tag, row_divider, section_label, section_label_first,
    segmented_theme, setting_row, sheet_canvas_theme, sheet_card, sheet_inner_theme,
    vertical_row_divider,
};
use crate::{cfg_map, t_args, t_pub};

const SCOPES: [(&str, &str); 5] = [
    (core_ctx::SCOPE_FILE, "ctx_scope_file"),
    (core_ctx::SCOPE_DIR, "ctx_scope_dir"),
    (core_ctx::SCOPE_FILE_DIR, "ctx_scope_file_dir"),
    (core_ctx::SCOPE_BACKGROUND, "ctx_scope_background"),
    (core_ctx::SCOPE_ALL, "ctx_scope_all"),
];

pub fn render_header(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let ctx_enabled = cfg_map(|c| c.ctx_menu_enabled);
    let master_disabled = !ctx_enabled;

    ui.column().w_fill().gap(10.0).body(|ui| {
        // ---- Top header: Title + Master switch -----------------------------
        page_header(ui, p, &t_pub("page_ctx"), |ui| {
            let mut enabled = ctx_enabled;
            if ui.switch(&mut enabled, "").changed() {
                if let Err(err) = crate::edit_config(|c| c.ctx_menu_enabled = enabled) {
                    state.toast(ToastKind::Error, err);
                } else {
                    crate::ctx::menu::sync("master-toggle");
                    crate::refresh_status();
                }
            }
        });

        // ---- Sub-toolbar: Segmented tabs stay freely navigable even when off
        ui.row()
            .w_fill()
            .justify_between()
            .items_center()
            .body(|ui| {
                let seg_th = segmented_theme(ui, p);
                ui.with_theme_body(seg_th, |ui| {
                    if ui.segmented(&mut state.ctx_tab).small().children(|g| {
                        g.item(CtxSubTab::Rules, t_pub("ctx_tab_rules"));
                        g.item(CtxSubTab::Options, t_pub("ctx_tab_options"));
                    }) {
                        state.reset_scroll = true;
                        state.ctx_tab_flip = !state.ctx_tab_flip;
                    }
                });

                let mut actions = ui.row().items_center().gap(6.0);
                if master_disabled {
                    actions = actions.disabled(true);
                }
                actions.body(|ui| match state.ctx_tab {
                    CtxSubTab::Rules => {
                        if ui
                            .button(t_pub("ctx_add_separator"))
                            .outline()
                            .small()
                            .tooltip(t_pub("tip_ctx_add_separator"))
                            .clicked()
                        {
                            let base = crate::runtime::lock(&crate::ctx::exec::CTX_RULES).clone();
                            if base.len() >= core_ctx::MAX_CTX_RULES {
                                state.toast(
                                    ToastKind::Error,
                                    t_args(
                                        "ctx_issue_limit",
                                        &[&core_ctx::MAX_CTX_RULES.to_string()],
                                    ),
                                );
                            } else {
                                let mut next = base.clone();
                                next.push(crate::ctx::new_separator());
                                if let Err(err) = crate::runtime::save_ctx_rules(&base, &next) {
                                    state.toast(ToastKind::Error, err.message());
                                }
                            }
                        }

                        let btn = ui
                            .button(t_pub("ctx_add"))
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .icon_end(IconName::ChevronDown)
                            .response();
                        ui.dropdown_menu(&btn)
                            .side(Side::Bottom)
                            .align(Align::End)
                            .children(|ui| {
                                if ui.menu_item(t_pub("ctx_preset_open_with")).clicked() {
                                    state.open_ctx_drawer(None, crate::ctx::preset_rule(0));
                                }
                                if ui.menu_item(t_pub("ctx_preset_terminal")).clicked() {
                                    state.open_ctx_drawer(None, crate::ctx::preset_rule(1));
                                }
                                if ui.menu_item(t_pub("ctx_preset_blank")).clicked() {
                                    state.open_ctx_drawer(None, crate::ctx::preset_rule(2));
                                }
                            });
                    }
                    CtxSubTab::Options => {
                        if ui
                            .button(t_pub("ctx_repair_action"))
                            .outline()
                            .small()
                            .tooltip(t_pub("tip_ctx_repair"))
                            .clicked()
                        {
                            crate::ctx::menu::sync("repair");
                            if crate::ctx::menu::registration_healthy() {
                                state.toast(ToastKind::Success, t_pub("toast_ctx_repaired"));
                            } else {
                                state.toast(ToastKind::Error, t_pub("ctx_save_sync_failed"));
                            }
                        }
                    }
                });
            });
    });
}

pub fn render(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let cfg = cfg_map(Clone::clone);

    animated_paused_banner(
        ui,
        "ctx",
        p,
        !cfg.ctx_menu_enabled,
        &t_pub("ctx_manager_disabled"),
        state.reduced_motion,
    );

    let conflict = crate::ctx::conflict_text();
    let blocked = crate::ctx::menu::registration_blocked();
    if cfg.ctx_menu_enabled && (blocked || !conflict.is_empty()) {
        let msg = if blocked {
            t_pub("ctx_config_blocked")
        } else {
            conflict
        };
        ui.column().w_fill().mb(10.0).body(|ui| {
            ui.alert(&msg).warning();
        });
    }

    let master_disabled = !cfg.ctx_menu_enabled;
    let text_op = ui.animate_with(
        "ctx_body_op",
        if cfg.ctx_menu_enabled { 1.0 } else { 0.54 },
        decel(0.15, state.reduced_motion),
    );

    let raw_tab = ui.animate_with(
        "ctx_subtab_fade",
        if state.ctx_tab_flip { 1.0 } else { 0.0 },
        decel(0.11, state.reduced_motion),
    );
    let tab_t = if state.ctx_tab_flip {
        raw_tab
    } else {
        1.0 - raw_tab
    };
    let tab_opacity = (0.72 + 0.28 * tab_t).clamp(0.0, 1.0);
    ui.column()
        .w_fill()
        .opacity(tab_opacity)
        .body(|ui| match state.ctx_tab {
            CtxSubTab::Rules => {
                let mut wrap = ui.column().w_fill();
                if master_disabled {
                    wrap = wrap.disabled(true);
                }
                wrap.body(|ui| {
                    render_rules_list(ui, p, state, text_op, master_disabled);
                });
            }
            CtxSubTab::Options => render_options_tab(ui, p, state, &cfg, master_disabled),
        });
}

fn scope_label(scope: &str) -> String {
    SCOPES
        .iter()
        .find(|(k, _)| *k == scope)
        .map(|(_, lk)| t_pub(lk))
        .unwrap_or_else(|| scope.to_string())
}

fn render_rules_list(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    state: &mut UiState,
    text_op: f32,
    master_disabled: bool,
) {
    let rules = crate::runtime::lock(&crate::ctx::exec::CTX_RULES).clone();
    l1_card(ui, p, |ui| {
        if rules.is_empty() {
            let empty = t_pub("ctx_manager_empty");
            let mut lines = empty.lines();
            let title = lines.next().unwrap_or("");
            let sub = lines.next().unwrap_or("");
            ui.column().w_fill().py(24.0).body(|ui| {
                let mut e = ui.empty(title).icon(IconName::Menu);
                if !sub.is_empty() {
                    e = e.description(sub);
                }
                drop(e);
            });
            return;
        }

        let last = rules.len().saturating_sub(1);
        let mut to_move: Option<(usize, isize)> = None;
        let mut to_del: Option<usize> = None;
        let mut to_toggle: Option<(usize, bool)> = None;
        let mut to_edit: Option<core_ctx::CtxRule> = None;

        for (idx, rule) in rules.iter().enumerate() {
            if idx > 0 {
                row_divider(ui, p);
            }
            let is_first = idx == 0;
            let is_last = idx == last;

            if rule.separator {
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(10.0)
                    .px(12.0)
                    .py(7.0)
                    .body(|ui| {
                        ui.row().w(Sizing::FILL).body(|ui| {
                            ui.separator();
                        });
                        ui.badge(t_pub("ctx_sep_badge"));
                        ui.row().w(Sizing::FILL).body(|ui| {
                            ui.separator();
                        });
                        ui.row().items_center().gap(2.0).body(|ui| {
                            if ghost_icon_btn(
                                ui,
                                p,
                                IconName::ChevronUp,
                                &t_pub("ctx_up_short"),
                                false,
                                is_first || master_disabled,
                            ) {
                                to_move = Some((idx, -1));
                            }
                            if ghost_icon_btn(
                                ui,
                                p,
                                IconName::ChevronDown,
                                &t_pub("ctx_down_short"),
                                false,
                                is_last || master_disabled,
                            ) {
                                to_move = Some((idx, 1));
                            }
                            if ghost_icon_btn(
                                ui,
                                p,
                                IconName::Trash,
                                &t_pub("ctx_delete"),
                                true,
                                master_disabled,
                            ) {
                                to_del = Some(idx);
                            }
                        });
                    });
            } else {
                let cmd_line = format!("{} {}", rule.command, rule.args);
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .gap(8.0)
                    .pl(3.0)
                    .pr(12.0)
                    .py(3.0)
                    .body(|ui| {
                        let info_resp = ui
                            .column()
                            .w(Sizing::FILL)
                            .gap(2.0)
                            .px(9.0)
                            .py(7.0)
                            .rounded(9.0)
                            .hover(move |s| s.bg(p.row_hover))
                            .active(move |s| s.bg(p.row_active))
                            .opacity(text_op)
                            .body_with_response(|ui| {
                                ui.row().items_center().gap(7.0).body(|ui| {
                                    ui.text(&rule.title)
                                        .text_size(FS_BODY)
                                        .font_medium()
                                        .text_color(p.text1)
                                        .truncate();
                                    pill_tag(ui, p, &scope_label(&rule.scope), TagTone::Neutral);
                                });
                                ui.text(cmd_line.trim())
                                    .mono()
                                    .text_size(FS_SUB)
                                    .text_color(p.text2)
                                    .truncate();
                            });
                        if info_resp.clicked() {
                            to_edit = Some(rule.clone());
                        }

                        ui.row().items_center().gap(2.0).body(|ui| {
                            if ghost_icon_btn(
                                ui,
                                p,
                                IconName::ChevronUp,
                                &t_pub("ctx_up_short"),
                                false,
                                is_first || master_disabled,
                            ) {
                                to_move = Some((idx, -1));
                            }
                            if ghost_icon_btn(
                                ui,
                                p,
                                IconName::ChevronDown,
                                &t_pub("ctx_down_short"),
                                false,
                                is_last || master_disabled,
                            ) {
                                to_move = Some((idx, 1));
                            }
                            if ghost_icon_btn(
                                ui,
                                p,
                                IconName::Trash,
                                &t_pub("ctx_delete"),
                                true,
                                master_disabled,
                            ) {
                                to_del = Some(idx);
                            }
                            ui.row().px(4.0).body(|ui| {
                                vertical_row_divider(ui, p);
                            });
                            let mut enabled = rule.enabled;
                            if ui.switch(&mut enabled, "").changed() {
                                to_toggle = Some((idx, enabled));
                            }
                        });
                    });
            }
        }

        if let Some(rule) = to_edit {
            let id = rule.id.clone();
            state.open_ctx_drawer(Some(id), rule);
        } else if let Some((idx, delta)) = to_move {
            let target = (idx as isize + delta) as usize;
            let mut next = rules.clone();
            let item = next.remove(idx);
            next.insert(target, item);
            if let Err(err) = crate::runtime::save_ctx_rules(&rules, &next) {
                state.toast(ToastKind::Error, err.message());
            }
        } else if let Some(idx) = to_del {
            let mut next = rules.clone();
            let removed = next.remove(idx);
            let msg = if removed.separator {
                t_pub("toast_sep_deleted")
            } else {
                t_args("toast_ctx_deleted", &[&removed.title])
            };
            if let Err(err) = crate::runtime::save_ctx_rules(&rules, &next) {
                state.toast(ToastKind::Error, err.message());
            } else {
                state.toast_undo(
                    msg,
                    UndoPayload::RestoreCtxRule {
                        index: idx,
                        rule: removed,
                    },
                );
            }
        } else if let Some((idx, enabled)) = to_toggle {
            let mut next = rules.clone();
            next[idx].enabled = enabled;
            if let Err(err) = crate::runtime::save_ctx_rules(&rules, &next) {
                state.toast(ToastKind::Error, err.message());
            }
        }
    });
}

fn render_options_tab(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    state: &mut UiState,
    cfg: &candykit_core::config::Config,
    master_disabled: bool,
) {
    // ---- Menu Display Card -------------------------------------------------
    section_label_first(ui, p, &t_pub("ctx_layout_title"));
    l1_card(ui, p, |ui| {
        let mut grouped = cfg.ctx_menu_grouped;
        setting_row(
            ui,
            p,
            &t_pub("ctx_submenu_label"),
            Some(&t_pub("ctx_submenu_sub")),
            master_disabled,
            |ui| {
                if ui.switch(&mut grouped, "").changed() {
                    if let Err(err) = crate::edit_config(|c| c.ctx_menu_grouped = grouped) {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::ctx::menu::sync("grouped");
                    }
                }
            },
        );

        if crate::system::is_windows_11() {
            row_divider(ui, p);
            let classic_state = crate::ctx::menu::classic_state();
            let mut classic_on = matches!(
                classic_state,
                crate::ctx::menu::ClassicState::ByUs | crate::ctx::menu::ClassicState::ByOther
            );
            let busy = crate::ctx::classic_busy();
            let sub = if busy {
                t_pub("ctx_classic_busy")
            } else {
                t_pub("ctx_win11_sub")
            };
            setting_row(
                ui,
                p,
                &t_pub("ctx_win11_switch"),
                Some(&sub),
                master_disabled || busy,
                |ui| {
                    if ui
                        .switch(&mut classic_on, "")
                        .tooltip(t_pub("tip_ctx_win11"))
                        .changed()
                    {
                        state.open_confirm(ConfirmModal::Win11ClassicToggle(classic_on));
                    }
                },
            );
        }
    });

    // ---- Copy Path Card ----------------------------------------------------
    section_label(ui, p, &t_pub("ctx_copy_section"));
    l1_card(ui, p, |ui| {
        let mut copy_on = cfg.ctx_copy_enabled;
        setting_row(
            ui,
            p,
            &t_pub("settings_ctx_copy"),
            Some(&t_pub("ctx_copy_sub")),
            master_disabled,
            |ui| {
                if ui.switch(&mut copy_on, "").changed() {
                    if let Err(err) = crate::edit_config(|c| c.ctx_copy_enabled = copy_on) {
                        state.toast(ToastKind::Error, err);
                    } else {
                        crate::ctx::menu::sync("copy-toggle");
                    }
                }
            },
        );

        let sub_disabled = master_disabled || !cfg.ctx_copy_enabled;
        row_divider(ui, p);
        let quote_opts = [
            ("auto".to_string(), t_pub("ctx_quote_auto")),
            ("always".to_string(), t_pub("ctx_quote_always")),
            ("none".to_string(), t_pub("ctx_quote_none")),
        ];
        let mut quote = cfg.ctx_copy_quote.clone();
        setting_row(ui, p, &t_pub("ctx_quote_label"), None, sub_disabled, |ui| {
            if ui
                .select(&mut quote, &quote_opts)
                .small()
                .w(176.0)
                .changed()
                && let Err(err) = crate::edit_config(|c| c.ctx_copy_quote = quote.clone())
            {
                state.toast(ToastKind::Error, err);
            }
        });

        row_divider(ui, p);
        let sep_opts = [
            ("newline".to_string(), t_pub("ctx_sep_newline")),
            ("space".to_string(), t_pub("ctx_sep_space")),
        ];
        let mut sep = cfg.ctx_copy_separator.clone();
        setting_row(ui, p, &t_pub("ctx_sep_label"), None, sub_disabled, |ui| {
            if ui.select(&mut sep, &sep_opts).small().w(176.0).changed()
                && let Err(err) = crate::edit_config(|c| c.ctx_copy_separator = sep.clone())
            {
                state.toast(ToastKind::Error, err);
            }
        });
    });
}

/// Renders the Context-Menu Rule Editor right-side `cpui::Sheet`.
pub fn render_drawer(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    // Handle async FileDialog results for program, icon, and working dir
    if let Some([path]) = ui.file_dialog_result("ctx_browse_program")
        && let Some(drawer) = state.ctx_drawer.as_mut()
    {
        let s = path.to_string_lossy().to_string();
        drawer.draft.command = s.clone();
        if drawer.draft.title.trim().is_empty()
            && let Some(stem) = path.file_stem()
        {
            drawer.draft.title = t_args("ctx_default_rule_title", &[&stem.to_string_lossy()]);
        }
        drawer.error = None;
    }
    if let Some([path]) = ui.file_dialog_result("ctx_browse_icon")
        && let Some(drawer) = state.ctx_drawer.as_mut()
    {
        drawer.draft.icon = path.to_string_lossy().to_string();
    }
    if let Some([path]) = ui.file_dialog_result("ctx_browse_workdir")
        && let Some(drawer) = state.ctx_drawer.as_mut()
    {
        drawer.draft.working_dir = path.to_string_lossy().to_string();
    }

    if ui.dialog_dismissed("ctx_drawer") {
        if state.ctx_drawer.as_ref().is_some_and(CtxDrawer::is_dirty) {
            ui.open_dialog("ctx_drawer");
            state.open_confirm(ConfirmModal::DiscardCtxDrawer);
        } else {
            state.ctx_drawer = None;
            return;
        }
    }
    if state.ctx_drawer.is_none() {
        return;
    }

    let mut request_close = false;
    let mut force_close = false;
    let mut save_now = false;
    let mut pending_dialog: Option<u8> = None;

    let sheet_th = sheet_canvas_theme(ui, p);
    let inner_th = sheet_inner_theme(ui, p);
    ui.with_theme_body(sheet_th, |ui| {
        ui.sheet("ctx_drawer")
            .side(Side::Right)
            .size(404.0)
            .body(|ui| {
                ui.with_theme_body(inner_th, |ui| {
                    ui.column().fill().body(|ui| {
                        let Some(drawer) = state.ctx_drawer.as_mut() else {
                            return;
                        };

                        // Header
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .pb(10.0)
                            .body(|ui| {
                                let title = if drawer.editing_id.is_some() {
                                    t_pub("ctx_form_saved_title")
                                } else {
                                    t_pub("ctx_form_new_title")
                                };
                                ui.text(title)
                                    .text_size(14.0)
                                    .font_semibold()
                                    .text_color(p.text1);
                                if ghost_icon_btn(
                                    ui,
                                    p,
                                    IconName::Close,
                                    &t_pub("btn_close"),
                                    true,
                                    false,
                                ) {
                                    request_close = true;
                                }
                            });

                        ui.separator();

                        let scope_opts: Vec<(String, String)> = SCOPES
                            .iter()
                            .map(|(k, lk)| ((*k).to_string(), t_pub(lk)))
                            .collect();
                        let sel_opts = [
                            (
                                core_ctx::SelectionMode::Single,
                                t_pub("ctx_selection_single"),
                            ),
                            (core_ctx::SelectionMode::Each, t_pub("ctx_selection_each")),
                            (
                                core_ctx::SelectionMode::Together,
                                t_pub("ctx_selection_together"),
                            ),
                        ];

                        ui.scroll()
                            .w_fill()
                            .h(Sizing::FILL)
                            .py(12.0)
                            .pr(10.0)
                            .gap(12.0)
                            .body(|ui| {
                                // ---- Basic Config Card -------------------------
                                sheet_card(ui, p, &t_pub("ctx_form_title"), |ui| {
                                    ui.column().w_fill().gap(4.0).body(|ui| {
                                        ui.text(t_pub("ctx_field_title"))
                                            .text_size(FS_SUB)
                                            .font_medium()
                                            .text_color(p.text2);
                                        if ui
                                            .text_input(&mut drawer.draft.title)
                                            .small()
                                            .w_fill()
                                            .max_length(64)
                                            .placeholder(t_pub("ctx_title_placeholder"))
                                            .changed()
                                        {
                                            drawer.error = None;
                                        }
                                    });

                                    ui.column().w_fill().gap(4.0).body(|ui| {
                                        ui.text(t_pub("ctx_field_program"))
                                            .text_size(FS_SUB)
                                            .font_medium()
                                            .text_color(p.text2);
                                        ui.row().w_fill().items_center().gap(6.0).body(|ui| {
                                            if ui
                                                .text_input(&mut drawer.draft.command)
                                                .small()
                                                .mono()
                                                .w(Sizing::FILL)
                                                .max_length(512)
                                                .placeholder(t_pub("ctx_program_placeholder"))
                                                .changed()
                                            {
                                                drawer.error = None;
                                            }
                                            if ui
                                                .button("")
                                                .outline()
                                                .small()
                                                .icon(IconName::Folder)
                                                .icon_only()
                                                .tooltip(t_pub("ctx_browse_title"))
                                                .clicked()
                                            {
                                                pending_dialog = Some(1);
                                            }
                                        });
                                    });

                                    ui.grid_cols(2).w_fill().gap(8.0).body(|ui| {
                                        ui.column().w_fill().gap(4.0).body(|ui| {
                                            ui.text(t_pub("ctx_field_args"))
                                                .text_size(FS_SUB)
                                                .font_medium()
                                                .text_color(p.text2);
                                            if ui
                                                .text_input(&mut drawer.draft.args)
                                                .small()
                                                .mono()
                                                .w_fill()
                                                .max_length(512)
                                                .placeholder(t_pub("ctx_cue_args"))
                                                .tooltip(t_pub("tip_ctx_f_args"))
                                                .changed()
                                            {
                                                drawer.error = None;
                                            }
                                        });
                                        ui.column().w_fill().gap(4.0).body(|ui| {
                                            ui.text(t_pub("ctx_field_scope"))
                                                .text_size(FS_SUB)
                                                .font_medium()
                                                .text_color(p.text2);
                                            ui.select(&mut drawer.draft.scope, &scope_opts)
                                                .small()
                                                .w_fill();
                                        });
                                    });
                                });

                                // ---- Command Preview Box -----------------------
                                let preview = t_args(
                                    "ctx_live_preview_line",
                                    &[&crate::ctx::preview_command(&drawer.draft)],
                                );
                                ui.row()
                                    .w_fill()
                                    .bg(p.l2)
                                    .border(1.0, p.outline)
                                    .rounded(R_SHEET_CARD)
                                    .px(13.0)
                                    .py(10.0)
                                    .body(|ui| {
                                        ui.text(preview)
                                            .mono()
                                            .text_size(FS_SUB)
                                            .text_color(p.text2);
                                    });

                                // ---- Collapsible Advanced Options --------------
                                ui.collapsible(t_pub("ctx_adv_summary"))
                                    .open(&mut drawer.advanced_open)
                                    .children(|ui| {
                                        sheet_card(ui, p, "", |ui| {
                                            ui.grid_cols(2).w_fill().gap(8.0).body(|ui| {
                                                ui.column().w_fill().gap(4.0).body(|ui| {
                                                    ui.text(t_pub("ctx_field_match"))
                                                        .text_size(FS_SUB)
                                                        .font_medium()
                                                        .text_color(p.text2);
                                                    if ui
                                                        .text_input(&mut drawer.match_text)
                                                        .small()
                                                        .mono()
                                                        .w_fill()
                                                        .max_length(256)
                                                        .placeholder(t_pub("ctx_cue_match"))
                                                        .tooltip(t_pub("tip_ctx_f_match"))
                                                        .changed()
                                                    {
                                                        drawer.match_text.retain(|c| {
                                                            c.is_ascii_alphanumeric()
                                                                || matches!(
                                                                    c,
                                                                    '*' | '.'
                                                                        | ';'
                                                                        | ','
                                                                        | '_'
                                                                        | '-'
                                                                        | ' '
                                                                )
                                                        });
                                                        drawer.error = None;
                                                    }
                                                });
                                                ui.column().w_fill().gap(4.0).body(|ui| {
                                                    ui.text(t_pub("ctx_selection_mode"))
                                                        .text_size(FS_SUB)
                                                        .font_medium()
                                                        .text_color(p.text2);
                                                    ui.select(
                                                        &mut drawer.draft.selection_mode,
                                                        &sel_opts,
                                                    )
                                                    .small()
                                                    .w_fill()
                                                    .tooltip(t_pub("tip_ctx_selection"));
                                                });
                                            });

                                            ui.column().w_fill().gap(4.0).body(|ui| {
                                                ui.text(t_pub("ctx_field_icon"))
                                                    .text_size(FS_SUB)
                                                    .font_medium()
                                                    .text_color(p.text2);
                                                ui.row().w_fill().items_center().gap(6.0).body(
                                                    |ui| {
                                                        ui.text_input(&mut drawer.draft.icon)
                                                            .small()
                                                            .mono()
                                                            .w(Sizing::FILL)
                                                            .max_length(512)
                                                            .placeholder(t_pub(
                                                                "ctx_icon_placeholder",
                                                            ));
                                                        if ui
                                                            .button("")
                                                            .outline()
                                                            .small()
                                                            .icon(IconName::Folder)
                                                            .icon_only()
                                                            .tooltip(t_pub("ctx_browse_icon_title"))
                                                            .clicked()
                                                        {
                                                            pending_dialog = Some(2);
                                                        }
                                                    },
                                                );
                                            });

                                            ui.column().w_fill().gap(4.0).body(|ui| {
                                                ui.text(t_pub("ctx_working_dir"))
                                                    .text_size(FS_SUB)
                                                    .font_medium()
                                                    .text_color(p.text2);
                                                ui.row().w_fill().items_center().gap(6.0).body(
                                                    |ui| {
                                                        ui.text_input(
                                                            &mut drawer.draft.working_dir,
                                                        )
                                                        .small()
                                                        .mono()
                                                        .w(Sizing::FILL)
                                                        .max_length(512)
                                                        .placeholder(t_pub(
                                                            "ctx_workdir_placeholder",
                                                        ));
                                                        if ui
                                                            .button("")
                                                            .outline()
                                                            .small()
                                                            .icon(IconName::Folder)
                                                            .icon_only()
                                                            .tooltip(t_pub("ctx_browse_work_title"))
                                                            .clicked()
                                                        {
                                                            pending_dialog = Some(3);
                                                        }
                                                    },
                                                );
                                            });

                                            ui.row()
                                                .w_fill()
                                                .justify_between()
                                                .items_center()
                                                .body(|ui| {
                                                    ui.text(t_pub("ctx_console_label"))
                                                        .text_size(FS_CTRL)
                                                        .font_medium()
                                                        .text_color(p.text1);
                                                    ui.switch(&mut drawer.draft.hidden_console, "")
                                                        .tooltip(t_pub("tip_ctx_f_console"));
                                                });
                                        });
                                    });
                            });

                        // Validation error docked ABOVE the fixed footer!
                        if let Some(err) = &drawer.error {
                            ui.column().w_fill().pt(4.0).pb(10.0).body(|ui| {
                                ui.alert(err).danger();
                            });
                        }

                        ui.separator();

                        ui.row()
                            .w_fill()
                            .justify_end()
                            .items_center()
                            .gap(8.0)
                            .pt(10.0)
                            .body(|ui| {
                                if ui
                                    .button(t_pub("common_cancel"))
                                    .outline()
                                    .small()
                                    .clicked()
                                {
                                    request_close = true;
                                }
                                if ui.button(t_pub("common_save")).primary().small().clicked() {
                                    save_now = true;
                                }
                            });
                    });
                });
            });
    });

    if let Some(kind) = pending_dialog {
        crate::ui::prepare_file_dialog(ui, state);
        match kind {
            1 => {
                let dlg = FileDialog::open_file()
                    .title(t_pub("ctx_browse_title"))
                    .filter("Programs", &["exe", "bat", "cmd", "py", "pyw"]);
                ui.show_file_dialog("ctx_browse_program", dlg);
            }
            2 => {
                let dlg = FileDialog::open_file()
                    .title(t_pub("ctx_browse_icon_title"))
                    .filter("Icons", &["ico", "exe", "dll"]);
                ui.show_file_dialog("ctx_browse_icon", dlg);
            }
            _ => {
                let dlg = FileDialog::open_folder().title(t_pub("ctx_browse_work_title"));
                ui.show_file_dialog("ctx_browse_workdir", dlg);
            }
        }
    }

    if save_now && let Some(drawer) = state.ctx_drawer.as_mut() {
        let mut rule = drawer.draft.clone();
        rule.title = rule.title.trim().to_string();
        rule.command = rule.command.trim().to_string();
        rule.args = rule.args.trim().to_string();
        rule.icon = rule.icon.trim().to_string();
        rule.working_dir = rule.working_dir.trim().to_string();
        rule.patterns = core_ctx::patterns_from_text(&drawer.match_text);

        let err = if rule.title.is_empty() {
            Some(t_pub("ctx_issue_title"))
        } else if rule.command.is_empty() {
            Some(t_pub("ctx_issue_program"))
        } else if rule.selection_mode == core_ctx::SelectionMode::Together
            && !rule.args.split_whitespace().any(|tok| tok == "%*")
        {
            Some(t_pub("ctx_issue_args"))
        } else if !drawer.match_text.trim().is_empty() && rule.patterns.is_empty() {
            Some(t_pub("ctx_issue_pattern"))
        } else {
            None
        };

        if let Some(msg) = err {
            drawer.error = Some(msg);
        } else {
            let base = crate::runtime::lock(&crate::ctx::exec::CTX_RULES).clone();
            let mut proposed = base.clone();
            if let Some(id) = &drawer.editing_id {
                if let Some(slot) = proposed.iter_mut().find(|r| &r.id == id) {
                    *slot = rule;
                } else {
                    proposed.push(rule);
                }
            } else {
                if proposed.len() >= core_ctx::MAX_CTX_RULES {
                    drawer.error = Some(t_args(
                        "ctx_issue_limit",
                        &[&core_ctx::MAX_CTX_RULES.to_string()],
                    ));
                    return;
                }
                proposed.push(rule);
            }
            match crate::runtime::save_ctx_rules(&base, &proposed) {
                Ok(()) => {
                    force_close = true;
                }
                Err(save_err) => {
                    if save_err.saved() {
                        state.toast(ToastKind::Warning, save_err.message());
                        force_close = true;
                    } else {
                        drawer.error = Some(save_err.message().to_string());
                    }
                }
            }
        }
    }

    if force_close {
        state.ctx_drawer = None;
        ui.close_dialog("ctx_drawer");
    } else if request_close {
        if state.ctx_drawer.as_ref().is_some_and(CtxDrawer::is_dirty) {
            state.open_confirm(ConfirmModal::DiscardCtxDrawer);
        } else {
            state.ctx_drawer = None;
            ui.close_dialog("ctx_drawer");
        }
    }
}
