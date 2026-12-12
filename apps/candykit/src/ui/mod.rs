//! CandyKit v3.0 × `cpui` main window shell, custom `cpui` tray right-click
//! menu, event bridge, navigation rail, custom draggable topbar, unified update
//! modal, confirm dialogs, toast host, and 2-tier idle memory reclamation.

pub mod countdown;
pub mod pages;
pub mod state;
pub mod tokens;
pub mod tray_menu;
pub mod widgets;

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use cpui::{
    App, AppControl, Appearance, Edges, IconName, Options, Sizing, Style, ToastPosition, Ui, Waker,
    Window,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::UI::WindowsAndMessaging::{
    IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED, LoadImageW, SendMessageW,
};
use windows::core::PCWSTR;

use crate::selfupdate::{Phase, UpdateOffer};
use crate::ui::state::{
    ConfirmModal, Page, ToastKind, TrayMenuState, UiCmd, UiState, UndoPayload, UpdateModal,
};
use crate::ui::tokens::{
    CandyPalette, DARK, FS_BODY, FS_CTRL, FS_META, LIGHT, R_MENU, build_cpui_theme, candy_fonts,
    candy_locale, decel,
};
use crate::ui::widgets::{ContainerDynExt, TagTone, UiDynExt, draw_brand_logo, pill_tag};
use crate::{t_args, t_pub};

cpui::actions! {
    enum AppAction {
        Undo = "candykit.undo",
    }
}

const WINDOW_W: u32 = 700;
const WINDOW_H: u32 = 540;
/// Grace period (seconds) a hidden main window stays warm for instant reopen
/// before being destroyed to drop `View`, `FontSystem`, and trim working set.
const IDLE_RECLAIM_SECS: u64 = 30;

static CPUI_WAKER: Mutex<Option<Waker>> = Mutex::new(None);
static UI_QUEUE: Mutex<VecDeque<UiCmd>> = Mutex::new(VecDeque::new());
/// Lock-free visibility & idle-reclaim clocks queried by `main.rs`'s `STATUS_TIMER`.
static MAIN_VISIBLE: AtomicBool = AtomicBool::new(false);
static MAIN_HIDDEN_SINCE: AtomicU64 = AtomicU64::new(0);

fn unix_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn is_main_visible() -> bool {
    MAIN_VISIBLE.load(Ordering::SeqCst)
}

/// Returns true once the hidden main window has sat idle in tray past the grace
/// period; atomically clears the clock so only one reclaim command fires.
pub fn take_idle_reclaim_due() -> bool {
    let since = MAIN_HIDDEN_SINCE.load(Ordering::SeqCst);
    if since == 0 || MAIN_VISIBLE.load(Ordering::SeqCst) {
        return false;
    }
    if unix_secs_now().saturating_sub(since) >= IDLE_RECLAIM_SECS {
        return MAIN_HIDDEN_SINCE
            .compare_exchange(since, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
    }
    false
}

/// Asks Windows to trim freed heap/renderer pages from the process working set
/// once no `cpui` windows remain alive in tray-only background mode.
pub fn trim_working_set() {
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn send_cmd(cmd: UiCmd) {
    crate::runtime::lock(&UI_QUEUE).push_back(cmd);
    if let Some(waker) = crate::runtime::lock(&CPUI_WAKER).clone() {
        waker.wake();
    }
}

pub fn show_main_window() {
    send_cmd(UiCmd::ShowMainWindow);
}

pub fn open_page(page: Page) {
    send_cmd(UiCmd::OpenPage(page));
}

pub fn toggle_main_window() {
    send_cmd(UiCmd::ToggleMainWindow);
}

pub fn show_tray_menu(cursor_px: (i32, i32), work_area_px: (i32, i32, i32, i32), dpi: u32) {
    send_cmd(UiCmd::ShowTrayMenu {
        cursor_px,
        work_area_px,
        dpi,
    });
}

pub fn open_countdown(kind: countdown::CountdownKind) {
    send_cmd(UiCmd::OpenCountdown(kind));
}

pub fn close_countdown(kind: countdown::CountdownKind) {
    send_cmd(UiCmd::CloseCountdown(kind));
}

pub fn notify_refresh() {
    send_cmd(UiCmd::Refresh);
}

pub fn notify_theme_changed() {
    send_cmd(UiCmd::ThemeChanged);
}

pub fn open_update_offer(offer: UpdateOffer) {
    send_cmd(UiCmd::OpenUpdateOffer(offer));
}

pub fn push_toast(kind: ToastKind, message: impl Into<String>) {
    send_cmd(UiCmd::Toast {
        kind,
        message: message.into(),
    });
}

pub fn request_reclaim_idle() {
    send_cmd(UiCmd::ReclaimIdleResources);
}

pub fn request_quit() {
    send_cmd(UiCmd::Quit);
}

/// Runs the `cpui` background-capable event loop on the main Win32 thread.
/// All hidden Win32 system windows (`tray`, `LOCK_POLL_TIMER`, layered HUDs)
/// created on this thread pump seamlessly inside winit's `GetMessageW` loop.
pub fn run(start_visible: bool) {
    let initial_pinned = crate::automation::saved_window_pinned();
    let dark = crate::theme::is_dark();
    let reduced = !crate::popups::client_area_animations();
    let chinese = crate::i18n_is_chinese();

    let options = Options::new("CandyKit")
        .app_id("JeffioZ.CandyKit")
        .themes(
            build_cpui_theme(false, reduced),
            build_cpui_theme(true, reduced),
        )
        .appearance(if dark {
            Appearance::Dark
        } else {
            Appearance::Light
        })
        .locale(candy_locale(chinese))
        .fonts(candy_fonts(chinese));

    let app = CandyKitApp {
        state: UiState::new(initial_pinned),
        waker_installed: false,
        start_visible,
    };

    if let Err(err) = cpui::run_in_background(options, app) {
        crate::log_line(&format!("cpui event loop error: {err}"));
    }
}

struct CandyKitApp {
    state: UiState,
    waker_installed: bool,
    start_visible: bool,
}

impl CandyKitApp {
    fn main_window_options(&self) -> Options {
        let dark = self.state.dark;
        let reduced = self.state.reduced_motion;
        Options::new("CandyKit")
            .size(WINDOW_W, WINDOW_H)
            .centered()
            .resizable(false)
            .decorations(false)
            .transparent(false)
            .always_on_top(self.state.pinned)
            .themes(
                build_cpui_theme(false, reduced),
                build_cpui_theme(true, reduced),
            )
            .appearance(if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            })
            .locale(candy_locale(self.state.chinese))
            .fonts(candy_fonts(self.state.chinese))
    }

    fn open_or_focus_main(&mut self, app: &mut AppControl<'_>) {
        // Close tray menu if open
        let tray_win = tray_menu::tray_window_key();
        if app.windows().contains(&tray_win) {
            app.close_window(tray_win);
            self.state.tray_menu = None;
        }
        MAIN_VISIBLE.store(true, Ordering::SeqCst);
        MAIN_HIDDEN_SINCE.store(0, Ordering::SeqCst);
        if app.windows().contains(&Window::MAIN) {
            self.state.last_applied_pinned = None;
            app.focus_window(Window::MAIN);
        } else {
            self.state.hwnd_configured = false;
            self.state.cloak_stage = 2;
            self.state.last_icon_sys_dark = None;
            self.state.last_border_dark = None;
            self.state.last_applied_pinned = Some(self.state.pinned);
            self.state.theme_dirty = false;
            self.state.locale_dirty = false;
            app.open_window(Window::MAIN, self.main_window_options());
        }
        crate::selfupdate::on_panel_shown();
        self.sync_passive_update_pill();
    }

    fn hide_main_to_tray(&mut self, app: &mut AppControl<'_>) {
        MAIN_VISIBLE.store(false, Ordering::SeqCst);
        MAIN_HIDDEN_SINCE.store(unix_secs_now().max(1), Ordering::SeqCst);
        app.hide_window(Window::MAIN);
    }

    fn sync_passive_update_pill(&mut self) {
        self.state.show_stable_update_pill = crate::selfupdate::pending_update_version().is_some();
    }
}

impl App for CandyKitApp {
    fn close_requested(&mut self, window: Window) -> bool {
        if window == Window::MAIN {
            MAIN_VISIBLE.store(false, Ordering::SeqCst);
            MAIN_HIDDEN_SINCE.store(unix_secs_now().max(1), Ordering::SeqCst);
            return false;
        }
        // Tray menu window always destroys cleanly on close
        if window == tray_menu::tray_window_key() {
            self.state.tray_menu = None;
            return true;
        }
        if window == countdown::window_key(countdown::CountdownKind::Idle) {
            self.state.idle_countdown_chrome_dark = None;
            crate::warning::cancel_warning("user");
            return true;
        }
        if window == countdown::window_key(countdown::CountdownKind::Action) {
            self.state.action_countdown_chrome_dark = None;
            crate::popups::cancel_action();
            return true;
        }
        true
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if !self.waker_installed {
            *crate::runtime::lock(&CPUI_WAKER) = Some(app.waker());
            self.waker_installed = true;
            if self.start_visible {
                self.open_or_focus_main(app);
            }
        }

        // If a secondary popup just closed and NO cpui windows remain alive,
        // immediately trim freed working-set pages back to the OS.
        let tray_win = tray_menu::tray_window_key();
        let idle_win = countdown::window_key(countdown::CountdownKind::Idle);
        let action_win = countdown::window_key(countdown::CountdownKind::Action);
        let mut secondary_closed = false;
        if self.state.tray_menu.is_some() && !app.windows().contains(&tray_win) {
            self.state.tray_menu = None;
            secondary_closed = true;
        }
        if self.state.idle_countdown_chrome_dark.is_some() && !app.windows().contains(&idle_win) {
            self.state.idle_countdown_chrome_dark = None;
            secondary_closed = true;
        }
        if self.state.action_countdown_chrome_dark.is_some() && !app.windows().contains(&action_win)
        {
            self.state.action_countdown_chrome_dark = None;
            secondary_closed = true;
        }
        if secondary_closed && app.windows().is_empty() {
            trim_working_set();
        }

        let cmds: Vec<UiCmd> = {
            let mut q = crate::runtime::lock(&UI_QUEUE);
            q.drain(..).collect()
        };
        for cmd in cmds {
            match cmd {
                UiCmd::ShowMainWindow => {
                    self.open_or_focus_main(app);
                }
                UiCmd::OpenPage(page) => {
                    self.state.navigate_to(page, WINDOW_H as f32);
                    self.open_or_focus_main(app);
                }
                UiCmd::ToggleMainWindow => {
                    if app.windows().contains(&Window::MAIN)
                        && app.is_window_visible(Window::MAIN)
                        && !app.is_window_minimized(Window::MAIN)
                    {
                        self.hide_main_to_tray(app);
                    } else {
                        self.open_or_focus_main(app);
                    }
                }
                UiCmd::ShowTrayMenu {
                    cursor_px,
                    work_area_px,
                    dpi,
                } => {
                    // Close any existing tray menu first so position updates cleanly
                    if app.windows().contains(&tray_win) {
                        app.close_window(tray_win);
                    }
                    let placement = tray_menu::compute_placement(cursor_px, work_area_px, dpi);
                    self.state.dark = crate::theme::is_dark();
                    self.state.reduced_motion = !crate::popups::client_area_animations();
                    self.state.chinese = crate::i18n_is_chinese();
                    self.state.tray_menu = Some(TrayMenuState {
                        placement,
                        had_focus: false,
                        chrome_dark: None,
                        timed_expanded: false,
                        active_idx: None,
                        keyboard_nav: false,
                    });
                    let opts = tray_menu::window_options(
                        placement,
                        self.state.dark,
                        self.state.reduced_motion,
                        self.state.chinese,
                    );
                    app.open_window(tray_win, opts);
                }
                UiCmd::OpenCountdown(kind) => {
                    let key = countdown::window_key(kind);
                    self.state.dark = crate::theme::is_dark();
                    self.state.reduced_motion = !crate::popups::client_area_animations();
                    self.state.chinese = crate::i18n_is_chinese();
                    if app.windows().contains(&key) {
                        app.close_window(key);
                    }
                    match kind {
                        countdown::CountdownKind::Idle => {
                            self.state.idle_countdown_chrome_dark = None;
                        }
                        countdown::CountdownKind::Action => {
                            self.state.action_countdown_chrome_dark = None;
                        }
                    }
                    let opts = countdown::window_options(
                        self.state.dark,
                        self.state.reduced_motion,
                        self.state.chinese,
                    );
                    app.open_window(key, opts);
                }
                UiCmd::CloseCountdown(kind) => {
                    let key = countdown::window_key(kind);
                    if app.windows().contains(&key) {
                        app.close_window(key);
                    }
                    match kind {
                        countdown::CountdownKind::Idle => {
                            self.state.idle_countdown_chrome_dark = None;
                        }
                        countdown::CountdownKind::Action => {
                            self.state.action_countdown_chrome_dark = None;
                        }
                    }
                    if app.windows().is_empty() {
                        trim_working_set();
                    }
                }
                UiCmd::Refresh => {
                    let now_chinese = crate::i18n_is_chinese();
                    if now_chinese != self.state.chinese {
                        self.state.chinese = now_chinese;
                        self.state.locale_dirty = true;
                    }
                    let now_reduced = !crate::popups::client_area_animations();
                    if now_reduced != self.state.reduced_motion {
                        self.state.reduced_motion = now_reduced;
                        self.state.theme_dirty = true;
                    }
                    self.sync_passive_update_pill();
                }
                UiCmd::ThemeChanged => {
                    let now_dark = crate::theme::is_dark();
                    let now_reduced = !crate::popups::client_area_animations();
                    if now_dark != self.state.dark || now_reduced != self.state.reduced_motion {
                        self.state.dark = now_dark;
                        self.state.reduced_motion = now_reduced;
                        self.state.theme_dirty = true;
                    }
                }
                UiCmd::OpenUpdateOffer(offer) => {
                    self.open_or_focus_main(app);
                    self.state.open_update(UpdateModal {
                        version: offer.version.clone(),
                        prerelease: offer.prerelease,
                        offer: Some(offer),
                    });
                }
                UiCmd::Toast { kind, message } => {
                    self.state.toast(kind, message);
                }
                UiCmd::ReclaimIdleResources => {
                    // Destroy hidden main window after grace period so winit/softbuffer/
                    // AccessKit/Touchpad/FrameClock/FontSystem & glyph cache all release.
                    if !MAIN_VISIBLE.load(Ordering::SeqCst)
                        && !app.windows().contains(&tray_win)
                        && app.windows().contains(&Window::MAIN)
                    {
                        app.close_window(Window::MAIN);
                        self.state.hwnd_configured = false;
                        self.state.release_transient_caches();
                        if app.windows().is_empty() {
                            trim_working_set();
                        }
                        crate::log_line("reclaimed idle UI resources in tray mode");
                    }
                }
                UiCmd::Quit => {
                    app.quit();
                    return;
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        // Keep shared cpui themes/appearance/locale synced even when only a
        // secondary window (tray menu or countdown card) is currently alive.
        if self.state.theme_dirty {
            self.state.theme_dirty = false;
            ui.set_themes(
                build_cpui_theme(false, self.state.reduced_motion),
                build_cpui_theme(true, self.state.reduced_motion),
            );
            ui.set_appearance(if self.state.dark {
                Appearance::Dark
            } else {
                Appearance::Light
            });
        }
        if self.state.locale_dirty {
            self.state.locale_dirty = false;
            ui.set_locale(candy_locale(self.state.chinese));
        }

        // Dispatch secondary custom tray-menu window
        if ui.window() == tray_menu::tray_window_key() {
            let p = if self.state.dark { DARK } else { LIGHT };
            let should_close = if let Some(menu) = self.state.tray_menu.as_mut() {
                tray_menu::render(ui, &p, menu, self.state.dark)
            } else {
                true
            };
            if should_close {
                self.state.tray_menu = None;
                ui.close_window();
            }
            return;
        }

        // Dispatch unified non-activating countdown warning windows
        if ui.window() == countdown::window_key(countdown::CountdownKind::Idle) {
            let p = if self.state.dark { DARK } else { LIGHT };
            if countdown::render(
                ui,
                &p,
                countdown::CountdownKind::Idle,
                &mut self.state.idle_countdown_chrome_dark,
                self.state.dark,
                self.state.reduced_motion,
            ) {
                self.state.idle_countdown_chrome_dark = None;
                ui.close_window();
            }
            return;
        }
        if ui.window() == countdown::window_key(countdown::CountdownKind::Action) {
            let p = if self.state.dark { DARK } else { LIGHT };
            if countdown::render(
                ui,
                &p,
                countdown::CountdownKind::Action,
                &mut self.state.action_countdown_chrome_dark,
                self.state.dark,
                self.state.reduced_motion,
            ) {
                self.state.action_countdown_chrome_dark = None;
                ui.close_window();
            }
            return;
        }

        // ---- Main Window (`Window::MAIN`) ----------------------------------
        sync_native_window_chrome(ui, &mut self.state);

        let (_, lh) = ui.window_size();

        for key in self.state.open_dialog_queue.drain(..) {
            ui.open_dialog(key);
        }
        for key in self.state.close_dialog_queue.drain(..) {
            ui.close_dialog(key);
        }

        ui.set_toast_position(ToastPosition::BottomRight);
        ui.set_toast_insets(Edges {
            left: 68.0,
            top: 40.0,
            ..Edges::default()
        });
        flush_toasts(ui, &mut self.state);

        if ui.action(AppAction::Undo)
            && let Some(payload) = self.state.last_undo.take()
        {
            execute_undo(&mut self.state, payload);
        }

        // Synchronized 170ms Decelerate theme palette interpolation
        let theme_t = ui.animate_with(
            "candy_theme_mix",
            if self.state.dark { 1.0 } else { 0.0 },
            decel(0.17, self.state.reduced_motion),
        );
        self.state.theme_t = theme_t;
        let p = CandyPalette::lerp(&LIGHT, &DARK, theme_t);

        // Crisp Operate-mode directional page entrance (115ms Decelerate, no dark flash)
        let raw_enter = ui.animate_with(
            "candy_page_enter",
            if self.state.page_flip { 1.0 } else { 0.0 },
            decel(0.115, self.state.reduced_motion),
        );
        let page_enter_t = if self.state.page_flip {
            raw_enter
        } else {
            1.0 - raw_enter
        };
        let header_opacity = (0.78 + 0.22 * page_enter_t).clamp(0.0, 1.0);
        let page_opacity = (0.68 + 0.32 * page_enter_t).clamp(0.0, 1.0);
        let page_slide_y = if self.state.reduced_motion {
            0.0
        } else {
            (1.0 - page_enter_t) * 3.0 * self.state.page_dir
        };

        // ---- Root Layout: Full-Height 68px Left Rail + Main Column ---------
        let mut root = ui.row().fill().bg(p.l0);
        if self.state.cloak_stage == 0 {
            // Subtle opacity toggle forces cpui to blit every dark pixel to the
            // now-shown DWM redirection surface right before uncloaking.
            root = root.opacity(0.996);
        }
        if !crate::system::is_windows_11() {
            root = root.border(1.0, p.outline);
        }
        root.body(|ui| {
            render_left_rail(ui, &p, &mut self.state, lh);

            // Native cpui vertical separator between rail and main column
            ui.vertical_separator();

            // Main column: 40px custom draggable topbar + sticky page header + scrollable body
            ui.column().w(Sizing::FILL).h_fill().bg(p.l0).body(|ui| {
                render_topbar(ui, &p, &mut self.state);

                // Sticky page header stays anchored while body scrolls
                ui.column()
                    .w_fill()
                    .px(20.0)
                    .pt(6.0)
                    .pb(8.0)
                    .opacity(header_opacity)
                    .body(|ui| match self.state.page {
                        Page::Home => pages::home::render_header(ui, &p, &mut self.state, lh),
                        Page::Power => pages::power::render_header(ui, &p),
                        Page::Theme => pages::theme_page::render_header(ui, &p, &mut self.state),
                        Page::Auto => pages::auto_page::render_header(ui, &p, &mut self.state),
                        Page::Ctx => pages::ctx_page::render_header(ui, &p, &mut self.state),
                        Page::Hud => pages::hud_page::render_header(ui, &p, &mut self.state),
                        Page::Settings => pages::settings_page::render_header(ui, &p),
                    });

                // Subtle 1px divider emerges cleanly only when scrolled
                let scroll_t = ui.animate_with(
                    "page_scroll_chrome",
                    if self.state.page_scrolled { 1.0 } else { 0.0 },
                    decel(0.12, self.state.reduced_motion),
                );
                ui.container(
                    Style::default()
                        .w_fill()
                        .h(1.0)
                        .bg(p.divider.alpha(scroll_t)),
                );

                let scroll_resp = ui
                    .scroll()
                    .w_fill()
                    .h(Sizing::FILL)
                    .px(20.0)
                    .pt(2.0)
                    .pb(16.0)
                    .body_with_response(|ui| {
                        ui.column()
                            .w_fill()
                            .opacity(page_opacity)
                            .offset(0.0, page_slide_y)
                            .body(|ui| match self.state.page {
                                Page::Home => pages::home::render(ui, &p, &mut self.state, lh),
                                Page::Power => pages::power::render(ui, &p, &mut self.state),
                                Page::Theme => pages::theme_page::render(ui, &p, &mut self.state),
                                Page::Auto => pages::auto_page::render(ui, &p, &mut self.state),
                                Page::Ctx => pages::ctx_page::render(ui, &p, &mut self.state),
                                Page::Hud => pages::hud_page::render(ui, &p, &mut self.state),
                                Page::Settings => {
                                    pages::settings_page::render(ui, &p, &mut self.state)
                                }
                            });
                    });
                if self.state.reset_scroll {
                    self.state.reset_scroll = false;
                    self.state.page_scrolled = false;
                    ui.set_scroll_offset(&scroll_resp, 0.0);
                } else {
                    self.state.page_scrolled = ui.scroll_offset(&scroll_resp) > 2.0;
                }
            });
        });

        // ---- Right-side grouped L1-card sheets & modals --------------------
        pages::auto_page::render_drawer(ui, &p, &mut self.state);
        pages::ctx_page::render_drawer(ui, &p, &mut self.state);
        pages::settings_page::render_licenses_drawer(ui, &p, &mut self.state);
        render_confirm_dialog(ui, &mut self.state);
        render_update_modal(ui, &p, &mut self.state);
    }
}

fn render_left_rail(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState, window_h: f32) {
    let raw_slide = ui.animate_with(
        "candy_rail_slide",
        if state.rail_flip { 1.0 } else { 0.0 },
        decel(0.165, state.reduced_motion),
    );
    let slide_t = if state.rail_flip {
        raw_slide
    } else {
        1.0 - raw_slide
    };
    if state.page == Page::Settings {
        let next_y = UiState::rail_y_for(Page::Settings, window_h);
        state.rail_to_y = next_y;
        if slide_t >= 0.999 {
            state.rail_from_y = next_y;
        }
    }
    let indicator_y = state.rail_from_y + (state.rail_to_y - state.rail_from_y) * slide_t;
    state.rail_shown_y = indicator_y;

    ui.stack().w(68.0).h_fill().bg(p.l0).body(|ui| {
        // Sliding PrimaryContainer active indicator pill (200ms Decelerate)
        ui.container(
            Style::default()
                .absolute()
                .left(7.0)
                .top(indicator_y)
                .w(54.0)
                .h(46.0)
                .rounded(R_MENU)
                .bg(p.primary_container),
        );

        ui.column()
            .w(68.0)
            .h_fill()
            .px(6.0)
            .py(12.0)
            .items_center()
            .gap(3.0)
            .body(|ui| {
                let logo_resp = ui
                    .row()
                    .w(34.0)
                    .h(34.0)
                    .items_center()
                    .justify_center()
                    .mb(8.0)
                    .body_with_response(|ui| {
                        draw_brand_logo(ui, 28.0, state.theme_t);
                    });
                ui.tooltip_with(
                    &logo_resp,
                    format!("CandyKit v{}", crate::version_with_arch()),
                );

                let mut next_page: Option<Page> = None;
                for (page, icon, key) in [
                    (Page::Home, IconName::Modules, "nav_home"),
                    (Page::Power, IconName::Zap, "nav_power"),
                    (Page::Theme, IconName::Sun, "nav_theme"),
                    (Page::Auto, IconName::Clock, "nav_auto"),
                    (Page::Ctx, IconName::Menu, "nav_ctx"),
                    (Page::Hud, IconName::Keyboard, "nav_hud"),
                ] {
                    if rail_button(
                        ui,
                        p,
                        icon,
                        &t_pub(key),
                        state.page == page,
                        state.reduced_motion,
                    ) {
                        next_page = Some(page);
                    }
                }

                ui.spacer();

                if rail_button(
                    ui,
                    p,
                    IconName::Gear,
                    &t_pub("nav_settings"),
                    state.page == Page::Settings,
                    state.reduced_motion,
                ) {
                    next_page = Some(Page::Settings);
                }

                if let Some(target) = next_page {
                    state.navigate_to(target, window_h);
                }
            });
    });
}

fn rail_button(
    ui: &mut Ui<'_>,
    p: &CandyPalette,
    icon: IconName,
    label: &str,
    active: bool,
    reduced_motion: bool,
) -> bool {
    let t = ui.animate_with(
        ("rail_fg", label),
        if active { 1.0 } else { 0.0 },
        decel(0.14, reduced_motion),
    );
    let fg = p.text2.mix(p.on_primary_container, t);
    let mut btn = ui
        .column()
        .w(54.0)
        .h(46.0)
        .rounded(R_MENU)
        .items_center()
        .justify_center()
        .gap(3.0);
    if !active {
        btn = btn
            .hover(move |s| s.bg(p.l2))
            .active(move |s| s.bg(p.row_active));
    }
    let resp = btn.body_with_response(|ui| {
        ui.icon(icon).size(16.0).text_color(fg);
        ui.text(label)
            .text_size(FS_META)
            .font_medium()
            .text_color(fg);
    });
    resp.clicked()
}

fn render_topbar(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    let power = crate::effective_power_state();
    let timed = crate::timed_nosleep_state();
    let status_pill: Option<String> = if let Some((rem, _)) = timed {
        let secs = rem.as_secs();
        let mmss = format!("{:02}:{:02}", secs / 60, secs % 60);
        Some(t_args("status_pill_timed", &[&mmss]))
    } else if power.awake {
        Some(t_pub("status_pill_awake"))
    } else if power.idle_running() {
        Some(t_pub("status_pill_idle"))
    } else {
        None
    };

    let stable_update_ver = if state.show_stable_update_pill {
        crate::selfupdate::pending_update_version()
    } else {
        None
    };

    ui.row()
        .w_fill()
        .h(40.0)
        .pl(20.0)
        .pr(8.0)
        .justify_between()
        .items_center()
        .drag_window()
        .body(|ui| {
            ui.row().items_center().gap(9.0).body(|ui| {
                ui.text("CandyKit")
                    .text_size(FS_BODY)
                    .font_semibold()
                    .text_color(p.text1);

                if let Some(pill_text) = &status_pill {
                    ui.badge(pill_text).primary();
                }
            });

            ui.row().items_center().gap(4.0).body(|ui| {
                if let Some(ver) = &stable_update_ver {
                    let mut upd_th = ui.theme();
                    upd_th.secondary = p.primary_container;
                    upd_th.secondary_foreground = p.on_primary_container;
                    let mut open_upd = false;
                    ui.with_theme_body(upd_th, |ui| {
                        if ui
                            .button(t_args("title_update_pill", &[ver]))
                            .small()
                            .clicked()
                        {
                            open_upd = true;
                        }
                    });
                    if open_upd {
                        state.open_update(UpdateModal {
                            version: ver.clone(),
                            prerelease: false,
                            offer: None,
                        });
                    }
                }

                // Native cpui always-on-top pin button (always Ghost — no resting
                // box; switches quietly from muted neutral `text3` to understated
                // dusty mineral cobalt when pinned, with subtle tinted hover/press).
                let pin_tip = t_pub(if state.pinned {
                    "tip_unpin_window"
                } else {
                    "tip_pin_window"
                });
                let mut pin_th = ui.theme();
                if state.pinned {
                    pin_th.foreground = p.text3.mix(p.primary, 0.65);
                    pin_th.muted = p.l2.mix(p.primary_container, 0.60);
                } else {
                    pin_th.foreground = p.text3;
                    pin_th.muted = p.l2;
                }
                let mut pin_clicked = false;
                ui.with_theme_body(pin_th, |ui| {
                    pin_clicked = ui
                        .button(&pin_tip)
                        .ghost()
                        .small()
                        .icon(IconName::Pin)
                        .icon_only()
                        .tooltip(&pin_tip)
                        .clicked();
                });
                if pin_clicked {
                    state.pinned = !state.pinned;
                    apply_window_pinned(ui, state);
                    crate::automation::save_window_pinned(state.pinned);
                }

                if crate::ui::widgets::ghost_icon_btn(
                    ui,
                    p,
                    IconName::Close,
                    &t_pub("tip_close_tray"),
                    true,
                    false,
                ) {
                    MAIN_VISIBLE.store(false, Ordering::SeqCst);
                    MAIN_HIDDEN_SINCE.store(unix_secs_now().max(1), Ordering::SeqCst);
                    ui.hide_window();
                }
            });
        });
}

fn render_confirm_dialog(ui: &mut Ui<'_>, state: &mut UiState) {
    let Some(kind) = state.confirm_modal else {
        return;
    };
    let (title, body, cancel_lbl, ok_lbl, danger) = match kind {
        ConfirmModal::RestoreDefaultAppearance => (
            t_pub("settings_restore_default_confirm_title"),
            t_pub("settings_restore_default_confirm"),
            t_pub("common_cancel"),
            t_pub("btn_restore_default"),
            true,
        ),
        ConfirmModal::ResetSettings => (
            t_pub("settings_reset_confirm_title"),
            t_pub("settings_reset_confirm_body"),
            t_pub("common_cancel"),
            t_pub("settings_reset_btn"),
            true,
        ),
        ConfirmModal::Win11ClassicToggle(enable) => (
            t_pub("ctx_win11_switch"),
            t_pub(if enable {
                "ctx_win11_confirm_on"
            } else {
                "ctx_win11_confirm_off"
            }),
            t_pub("common_cancel"),
            t_pub("btn_continue_restart"),
            false,
        ),
        ConfirmModal::DiscardAutoDrawer | ConfirmModal::DiscardCtxDrawer => (
            t_pub("drawer_discard_title"),
            t_pub("drawer_discard_body"),
            t_pub("btn_keep_editing"),
            t_pub("btn_discard"),
            true,
        ),
    };

    let mut dlg = ui
        .alert_dialog("confirm_modal", title)
        .description(body)
        .cancel(cancel_lbl)
        .confirm(ok_lbl);
    if danger {
        dlg = dlg.danger();
    }
    let confirmed = dlg.confirmed();
    if confirmed {
        state.confirm_modal = None;
        match kind {
            ConfirmModal::RestoreDefaultAppearance => {
                if crate::theme::engine::restore_appearance(true, 2) {
                    state.toast(ToastKind::Info, t_pub("settings_restore_started"));
                }
            }
            ConfirmModal::ResetSettings => match crate::runtime::reset_settings() {
                Ok(()) => {
                    crate::clear_timed_nosleep();
                    state.timed_total_secs = 0;
                    crate::clear_theme_snooze();
                    crate::warning::cancel_warning("settings reset");
                    crate::popups::cancel_action();

                    state.pinned = false;
                    apply_window_pinned(ui, state);
                    crate::automation::save_window_pinned(false);

                    let autostart_failed = crate::system::autostart_is_enabled()
                        && !crate::system::autostart_disable();

                    crate::apply_language("auto");
                    state.chinese = crate::i18n_is_chinese();
                    state.locale_dirty = true;
                    crate::system::unregister_all();
                    crate::ctx::menu::sync("reset");
                    crate::refresh_battery();
                    crate::apply_stay_awake();
                    crate::refresh_status();
                    crate::theme::apply_to_all();

                    if autostart_failed {
                        state.toast(ToastKind::Warning, t_pub("settings_reset_autostart_warn"));
                    } else {
                        state.toast(ToastKind::Success, t_pub("settings_reset_done"));
                    }
                }
                Err(err) => {
                    state.toast(ToastKind::Error, err);
                }
            },
            ConfirmModal::Win11ClassicToggle(enable) => {
                if let Err(err) = crate::ctx::start_classic_toggle(enable) {
                    state.toast(ToastKind::Error, err);
                }
            }
            ConfirmModal::DiscardAutoDrawer => {
                state.auto_drawer = None;
                ui.close_dialog("auto_drawer");
            }
            ConfirmModal::DiscardCtxDrawer => {
                state.ctx_drawer = None;
                ui.close_dialog("ctx_drawer");
            }
        }
    } else if ui.dialog_dismissed("confirm_modal") {
        state.confirm_modal = None;
    }
}

fn render_update_modal(ui: &mut Ui<'_>, p: &CandyPalette, state: &mut UiState) {
    if ui.dialog_dismissed("update_modal") {
        if let Some(m) = state.update_modal.take()
            && !m.prerelease
        {
            state.show_stable_update_pill = true;
        }
        return;
    }
    let Some(modal) = state.update_modal.clone() else {
        return;
    };

    let mut dismiss = false;
    let mut start_update = false;
    let phase = crate::selfupdate::phase();
    let downloading_pct = match phase {
        Phase::Downloading { percent, .. } => Some(percent),
        _ => None,
    };

    ui.dialog("update_modal").children(|ui| {
        ui.column().w_fill().gap(14.0).body(|ui| {
            ui.row()
                .w_fill()
                .justify_between()
                .items_center()
                .gap(8.0)
                .body(|ui| {
                    ui.text(t_pub("update_dialog_title"))
                        .text_size(15.0)
                        .font_semibold()
                        .text_color(p.text1);
                    let badge_text = if modal.prerelease {
                        t_args("update_badge_prerelease", &[&modal.version])
                    } else {
                        t_args("update_badge_stable", &[&modal.version])
                    };
                    pill_tag(
                        ui,
                        p,
                        &badge_text,
                        if modal.prerelease {
                            TagTone::Warning
                        } else {
                            TagTone::Primary
                        },
                    );
                });

            let sub = t_args(
                if modal.prerelease {
                    "update_confirm_prerelease_body"
                } else {
                    "update_confirm_body"
                },
                &[crate::APP_VERSION],
            );
            ui.text(&sub).text_size(FS_CTRL).text_color(p.text2);

            ui.column()
                .w_fill()
                .bg(p.l0)
                .border(1.0, p.outline)
                .rounded(R_MENU)
                .px(14.0)
                .py(12.0)
                .gap(10.0)
                .body(|ui| {
                    let hint = t_pub(if modal.prerelease {
                        "update_notes_hint_pre"
                    } else {
                        "update_notes_hint_stable"
                    });
                    ui.text(&hint).text_size(FS_CTRL).text_color(p.text2);
                    if let Some(pct) = downloading_pct {
                        let fraction = (pct > 0).then(|| (pct as f64 / 100.0).clamp(0.0, 1.0));
                        ui.progress(fraction).w_fill();
                    }
                });

            ui.separator();

            ui.row()
                .w_fill()
                .justify_between()
                .items_center()
                .gap(8.0)
                .body(|ui| {
                    if ui
                        .button(t_pub("update_view_notes"))
                        .ghost()
                        .small()
                        .icon_end(IconName::ArrowUpRight)
                        .clicked()
                    {
                        let url = format!(
                            "https://github.com/{}/releases/tag/v{}",
                            crate::selfupdate::source_repo(),
                            modal.version
                        );
                        pages::settings_page::open_shell_target(&url);
                    }

                    ui.row().items_center().gap(8.0).body(|ui| {
                        let later_lbl = if downloading_pct.is_some() {
                            t_pub("update_background")
                        } else {
                            t_pub("update_later")
                        };
                        if ui.button(later_lbl).outline().small().clicked() {
                            dismiss = true;
                        }
                        let ok_lbl = if let Some(pct) = downloading_pct {
                            t_args("panel_update_downloading", &[&pct.to_string()])
                        } else if modal.prerelease {
                            t_pub("update_now_prerelease")
                        } else {
                            t_pub("update_now")
                        };
                        if ui
                            .button(&ok_lbl)
                            .primary()
                            .small()
                            .disabled(downloading_pct.is_some())
                            .clicked()
                        {
                            start_update = true;
                        }
                    });
                });
        });
    });

    if start_update {
        let ver = modal.version.clone();
        if let Some(offer) = modal.offer {
            crate::selfupdate::begin_update_offer(offer);
        } else {
            crate::selfupdate::begin_update(ver.clone());
        }
        state.show_stable_update_pill = false;
        state.toast(ToastKind::Info, t_args("toast_downloading_update", &[&ver]));
    } else if dismiss {
        if !modal.prerelease && downloading_pct.is_none() {
            state.show_stable_update_pill = true;
        }
        state.update_modal = None;
        ui.close_dialog("update_modal");
    }
}

fn flush_toasts(ui: &mut Ui<'_>, state: &mut UiState) {
    let pending = std::mem::take(&mut state.toasts);
    for item in pending {
        let mut toast = ui.toast(&item.message);
        toast = match item.kind {
            ToastKind::Info => toast.primary().icon(IconName::Info),
            ToastKind::Success => toast.success().icon(IconName::Success),
            ToastKind::Warning => toast.warning().icon(IconName::Warning),
            ToastKind::Error => toast.danger().icon(IconName::Error),
        };
        if let Some(undo) = item.undo {
            state.last_undo = Some(undo);
            toast = toast
                .action(t_pub("btn_undo"), AppAction::Undo)
                .duration(Duration::from_millis(4500));
        } else {
            toast = toast.duration(Duration::from_millis(2600));
        }
        drop(toast);
    }
}

fn execute_undo(state: &mut UiState, payload: UndoPayload) {
    match payload {
        UndoPayload::RestoreAutoRule { index, rule } => {
            let base = crate::runtime::lock(&crate::automation::RULES).clone();
            let mut next = base.clone();
            let pos = index.min(next.len());
            next.insert(pos, rule);
            if let Err(err) = crate::automation::rules::save_rules_to_config(&base, next) {
                state.toast(ToastKind::Error, err);
            } else {
                crate::apply_stay_awake();
                crate::refresh_status();
            }
        }
        UndoPayload::RestoreCtxRule { index, rule } => {
            let base = crate::runtime::lock(&crate::ctx::exec::CTX_RULES).clone();
            let mut next = base.clone();
            let pos = index.min(next.len());
            next.insert(pos, rule);
            if let Err(err) = crate::runtime::save_ctx_rules(&base, &next) {
                state.toast(ToastKind::Error, err.message());
            }
        }
    }
}

fn sync_native_window_chrome(ui: &Ui<'_>, state: &mut UiState) {
    let Ok(handle) = ui.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);

    // 2-frame DWMWA_CLOAK cold-start gate: keeps the window invisible while
    // `winit` executes `ShowWindow` (preventing the 1-frame white DWM flash in
    // dark mode), forces a full post-show paint onto the live surface, then
    // uncloaks cleanly once painted.
    match state.cloak_stage {
        2 => {
            unsafe {
                let one: u32 = 1;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(13), // DWMWA_CLOAK
                    &one as *const u32 as *const core::ffi::c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
            state.cloak_stage = 1;
            notify_refresh();
        }
        1 => {
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
            }
            state.cloak_stage = 0;
            notify_refresh();
        }
        0 => {
            unsafe {
                let zero: u32 = 0;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(13), // DWMWA_CLOAK
                    &zero as *const u32 as *const core::ffi::c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
            state.cloak_stage = 255;
        }
        _ => {}
    }

    if !state.hwnd_configured || state.last_border_dark != Some(state.dark) {
        let first_configure = !state.hwnd_configured;
        state.hwnd_configured = true;
        state.last_border_dark = Some(state.dark);
        if first_configure {
            install_dpi_drag_subclass(hwnd);
        }
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::GCLP_HBRBACKGROUND;
            #[cfg(target_pointer_width = "64")]
            use windows::Win32::UI::WindowsAndMessaging::SetClassLongPtrW;
            #[cfg(target_pointer_width = "32")]
            use windows::Win32::UI::WindowsAndMessaging::SetClassLongW as SetClassLongPtrW;

            // Sync underlying Win32 class background brush to L0 BEFORE ShowWindow
            // so dark-mode cold startup never flashes a white COLOR_WINDOW frame.
            SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, crate::theme::bg_brush().0 as _);
            let dark_val: i32 = i32::from(state.dark);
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
                // client edge so the fixed-size borderless window keeps a native
                // drop shadow without a 1px top bar.
                let margins = windows::Win32::UI::Controls::MARGINS {
                    cxLeftWidth: 0,
                    cxRightWidth: 0,
                    cyTopHeight: 1,
                    cyBottomHeight: 0,
                };
                let _ = windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea(hwnd, &margins);
            }
            let border: u32 = if state.dark { 0x0040_332D } else { 0x00EC_E2DC };
            let _ = DwmSetWindowAttribute(
                hwnd,
                windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(34),
                &border as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    if state.file_dialog_open {
        let enabled =
            unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd).as_bool() };
        if !enabled || !ui.window_focused() {
            state.file_dialog_saw_blur = true;
        } else if state.file_dialog_saw_blur {
            state.file_dialog_open = false;
            state.file_dialog_saw_blur = false;
            state.last_applied_pinned = None;
        }
    }

    let effective_pinned = state.pinned && !state.file_dialog_open;
    if state.last_applied_pinned != Some(effective_pinned) {
        apply_window_pinned(ui, state);
    }

    let sys_dark = crate::theme::is_system_dark();
    if state.last_icon_sys_dark != Some(sys_dark) {
        state.last_icon_sys_dark = Some(sys_dark);
        let res_id: usize = if sys_dark { 5 } else { 1 };
        unsafe {
            if let Ok(module) = windows::Win32::System::LibraryLoader::GetModuleHandleW(None) {
                for (kind, size) in [(0usize, 16i32), (1usize, 32i32)] {
                    if let Ok(icon) = LoadImageW(
                        Some(module.into()),
                        PCWSTR(res_id as *const u16),
                        IMAGE_ICON,
                        size,
                        size,
                        LR_DEFAULTCOLOR | LR_SHARED,
                    ) {
                        let _ = SendMessageW(
                            hwnd,
                            0x0080,
                            Some(WPARAM(kind)),
                            Some(LPARAM(icon.0 as isize)),
                        );
                    }
                }
            }
        }
    }
}

/// Immediately yields `HWND_TOPMOST` before spawning a native OS `FileDialog`
/// so the dialog always opens in front of a pinned CandyKit window.
pub fn prepare_file_dialog(ui: &Ui<'_>, state: &mut UiState) {
    state.mark_file_dialog_open();
    apply_window_pinned(ui, state);
}

/// Applies Z-order topmost directly via `SetWindowPos` without triggering
/// `winit`'s `SetWindowLongW` + `SWP_FRAMECHANGED` frame rebuild (which causes
/// a full-window white flash on Windows). Automatically yields topmost while a
/// native OS `FileDialog` is open so the dialog is never covered.
fn apply_window_pinned(ui: &Ui<'_>, state: &mut UiState) {
    let Ok(handle) = ui.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
    let effective = state.pinned && !state.file_dialog_open;
    state.last_applied_pinned = Some(effective);
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        let insert_after = if effective {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

const DPI_DRAG_SUBCLASS_ID: usize = 0x434B_4450; // "CKDP"

thread_local! {
    /// HWND currently inside a modal move/size loop (`WM_ENTERSIZEMOVE`..`WM_EXITSIZEMOVE`).
    static DPI_MOVING_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// System-suggested outer top-left `(hwnd, x, y)` captured during `WM_DPICHANGED`.
    static DPI_SUGGESTED_POS: std::cell::Cell<Option<(isize, i32, i32)>> =
        const { std::cell::Cell::new(None) };
}

fn install_dpi_drag_subclass(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(
            hwnd,
            Some(dpi_drag_subclass),
            DPI_DRAG_SUBCLASS_ID,
            0,
        );
    }
}

/// Preserves Windows' suggested outer window origin during mixed-DPI monitor
/// drags (matching Winc's `windows/dpi.rs` fix for `winit 0.30`'s
/// `WM_DPICHANGED` ping-pong / runaway window growth).
unsafe extern "system" fn dpi_drag_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOMOVE, WINDOWPOS, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_NCDESTROY,
        WM_WINDOWPOSCHANGING,
    };

    let raw = hwnd.0 as isize;
    match msg {
        WM_ENTERSIZEMOVE => {
            DPI_MOVING_HWND.set(raw);
        }
        WM_EXITSIZEMOVE => {
            if DPI_MOVING_HWND.get() == raw {
                DPI_MOVING_HWND.set(0);
            }
        }
        WM_WINDOWPOSCHANGING => {
            if let Some((owner, x, y)) = DPI_SUGGESTED_POS.get()
                && owner == raw
                && lparam.0 != 0
            {
                let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
                if (pos.flags & SWP_NOMOVE).0 == 0 {
                    pos.x = x;
                    pos.y = y;
                }
            }
        }
        WM_DPICHANGED if DPI_MOVING_HWND.get() == raw && lparam.0 != 0 => {
            let rect = unsafe { *(lparam.0 as *const RECT) };
            let outer = DPI_SUGGESTED_POS.replace(Some((raw, rect.left, rect.top)));
            let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            DPI_SUGGESTED_POS.set(outer);
            return result;
        }
        WM_NCDESTROY => {
            if DPI_MOVING_HWND.get() == raw {
                DPI_MOVING_HWND.set(0);
            }
            if DPI_SUGGESTED_POS
                .get()
                .is_some_and(|(owner, _, _)| owner == raw)
            {
                DPI_SUGGESTED_POS.set(None);
            }
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(dpi_drag_subclass), id);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
