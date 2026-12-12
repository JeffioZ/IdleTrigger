//! Shared UI state, navigation pages, drawers, dialogs, and toast queue.

use std::sync::mpsc;

use candykit_core::automation as auto;
use candykit_core::ctx_menu as core_ctx;

use crate::automation::processes::PickItem;
use crate::selfupdate::UpdateOffer;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Home,
    Power,
    Theme,
    Auto,
    Ctx,
    Hud,
    Settings,
}

impl Page {
    pub fn order(self) -> usize {
        match self {
            Page::Home => 0,
            Page::Power => 1,
            Page::Theme => 2,
            Page::Auto => 3,
            Page::Ctx => 4,
            Page::Hud => 5,
            Page::Settings => 6,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeSubTab {
    #[default]
    Schedule,
    Appearance,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CtxSubTab {
    #[default]
    Rules,
    Options,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone)]
pub enum UndoPayload {
    RestoreAutoRule {
        index: usize,
        rule: auto::Rule,
    },
    RestoreCtxRule {
        index: usize,
        rule: core_ctx::CtxRule,
    },
}

pub struct PendingToast {
    pub kind: ToastKind,
    pub message: String,
    pub undo: Option<UndoPayload>,
}

/// Active update modal (shared 4-section skeleton for stable & prerelease).
#[derive(Clone)]
pub struct UpdateModal {
    pub version: String,
    pub prerelease: bool,
    pub offer: Option<UpdateOffer>,
}

/// Pending confirmation dialog payload.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfirmModal {
    RestoreDefaultAppearance,
    ResetSettings,
    Win11ClassicToggle(bool),
    DiscardAutoDrawer,
    DiscardCtxDrawer,
}

/// Automation rule editor drawer + inline process picker subview.
pub struct AutoDrawer {
    /// `None` when creating a new rule; `Some(id)` when editing an existing rule.
    pub editing_id: Option<String>,
    pub draft: auto::Rule,
    pub initial_draft: auto::Rule,
    pub previous: Option<auto::Rule>,
    pub error: Option<String>,
    /// Inline Process Picker subview inside the same drawer.
    pub picker_open: bool,
    pub picker_query: String,
    pub picker_items: Vec<PickItem>,
    pub picker_backup: Vec<auto::ProcessTarget>,
    pub picker_loading: bool,
    pub picker_rx: Option<mpsc::Receiver<Result<Vec<PickItem>, String>>>,
    pub picker_error: Option<String>,
}

impl AutoDrawer {
    pub fn new(editing_id: Option<String>, draft: auto::Rule) -> Self {
        let initial_draft = draft.clone();
        let previous = editing_id.as_ref().map(|_| draft.clone());
        Self {
            editing_id,
            draft,
            initial_draft,
            previous,
            error: None,
            picker_open: false,
            picker_query: String::new(),
            picker_items: Vec::new(),
            picker_backup: Vec::new(),
            picker_loading: false,
            picker_rx: None,
            picker_error: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.draft != self.initial_draft
    }
}

/// Context-menu rule editor drawer.
pub struct CtxDrawer {
    pub editing_id: Option<String>,
    pub draft: core_ctx::CtxRule,
    pub initial_draft: core_ctx::CtxRule,
    pub match_text: String,
    pub initial_match_text: String,
    pub advanced_open: bool,
    pub error: Option<String>,
}

impl CtxDrawer {
    pub fn new(editing_id: Option<String>, draft: core_ctx::CtxRule) -> Self {
        let match_text = draft.patterns.join(";");
        let initial_draft = draft.clone();
        let initial_match_text = match_text.clone();
        Self {
            editing_id,
            draft,
            initial_draft,
            match_text,
            initial_match_text,
            advanced_open: false,
            error: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.draft != self.initial_draft || self.match_text != self.initial_match_text
    }
}

#[derive(Clone, Copy)]
pub struct TrayMenuPlacement {
    pub win_x: f32,
    pub win_y: f32,
    pub anchor_bottom: f32,
    pub work_top: f32,
}

pub struct TrayMenuState {
    pub placement: TrayMenuPlacement,
    pub had_focus: bool,
    pub chrome_dark: Option<bool>,
    pub timed_expanded: bool,
    /// Currently active (hovered or keyboard-selected) menu row index.
    pub active_idx: Option<usize>,
    /// True when `active_idx` was set via keyboard arrows (so pointer-out
    /// does not clear keyboard focus; pointer hover resets this to false).
    pub keyboard_nav: bool,
}

/// Commands delivered from the Win32 tray/hidden-window layer to `CandyKitApp`.
pub enum UiCmd {
    ShowMainWindow,
    OpenPage(Page),
    ToggleMainWindow,
    ShowTrayMenu {
        cursor_px: (i32, i32),
        work_area_px: (i32, i32, i32, i32),
        dpi: u32,
    },
    OpenCountdown(crate::ui::countdown::CountdownKind),
    CloseCountdown(crate::ui::countdown::CountdownKind),
    Refresh,
    ThemeChanged,
    OpenUpdateOffer(UpdateOffer),
    Toast {
        kind: ToastKind,
        message: String,
    },
    ReclaimIdleResources,
    Quit,
}

pub struct UiState {
    pub page: Page,
    pub theme_tab: ThemeSubTab,
    pub ctx_tab: CtxSubTab,
    pub dark: bool,
    pub reduced_motion: bool,
    pub chinese: bool,
    /// Pending toasts emitted by pages or backend notifications.
    pub toasts: Vec<PendingToast>,
    /// Last undoable deletion payload for `AppAction::Undo`.
    pub last_undo: Option<UndoPayload>,
    /// Active automation drawer.
    pub auto_drawer: Option<AutoDrawer>,
    /// Active context-menu drawer.
    pub ctx_drawer: Option<CtxDrawer>,
    /// Open-source licenses right-side sheet.
    pub licenses_open: bool,
    /// HUD page live preview key (VK_CAPITAL / VK_NUMLOCK / VK_SCROLL) and on/off state.
    pub hud_preview_vk: i32,
    pub hud_preview_on: bool,
    /// Active unified update modal (stable or prerelease).
    pub update_modal: Option<UpdateModal>,
    /// Whether user dismissed a stable update modal ("稍后再说") and wants the
    /// passive topbar update pill visible (prereleases NEVER set this!).
    pub show_stable_update_pill: bool,
    /// Active confirmation alert dialog.
    pub confirm_modal: Option<ConfirmModal>,
    /// Pending Win32 dialog trigger flags consumed inside `ui()`.
    pub open_dialog_queue: Vec<&'static str>,
    pub close_dialog_queue: Vec<&'static str>,
    /// Cached cursor schemes list for the Appearance tab (refreshed on visit/install).
    pub cursor_schemes: Vec<String>,
    pub cursor_schemes_loaded: bool,
    /// Window HWND chrome tracking.
    pub hwnd_configured: bool,
    /// 2-frame DWM cloak gate on fresh window creation so Windows DWM never
    /// flashes an uninitialized white frame on dark-mode cold start.
    /// (`2` = cloak pre-show, `1` = force dark blit post-show, `0` = uncloak, `255` = idle)
    pub cloak_stage: u8,
    pub last_icon_sys_dark: Option<bool>,
    pub last_border_dark: Option<bool>,
    pub last_applied_pinned: Option<bool>,
    /// Whether the main window is pinned always-on-top.
    pub pinned: bool,
    /// True while a native OS `FileDialog` is open so we temporarily lower
    /// `HWND_TOPMOST` (preventing our pinned main window from covering the
    /// dialog) and restore it automatically when the main window re-enables.
    pub file_dialog_open: bool,
    pub file_dialog_saw_blur: bool,
    /// Which wallpaper side (`false` = light, `true` = dark) initiated Browse.
    pub browse_wallpaper_dark: bool,
    /// Tracks timed Stay Awake total seconds so the Bento progress track fills accurately.
    pub timed_total_secs: u64,
    /// Whether we need to re-sync cpui theme / locale on next frame.
    pub theme_dirty: bool,
    pub locale_dirty: bool,
    /// Animated light→dark blend progress (`0.0 = Light`, `1.0 = Dark`) for this frame.
    pub theme_t: f32,
    /// Directional page entrance animation state (`115ms Decelerate`).
    pub page_flip: bool,
    pub page_dir: f32,
    /// Sub-tab cross-fade flip toggles for Theme and Context Menu pages.
    pub theme_tab_flip: bool,
    pub ctx_tab_flip: bool,
    /// Latched on `navigate_to` so the page canvas resets scroll offset to 0.
    pub reset_scroll: bool,
    /// True when the active page's scroll container is scrolled past the top,
    /// driving the sticky-header divider and top fade scrim.
    pub page_scrolled: bool,
    /// Left-rail sliding indicator state (`200ms Decelerate`).
    pub rail_from_y: f32,
    pub rail_to_y: f32,
    pub rail_shown_y: f32,
    pub rail_flip: bool,
    /// Custom `cpui` tray right-click menu state while open.
    pub tray_menu: Option<TrayMenuState>,
    /// Chrome theme sync state for active `cpui` countdown popup windows.
    pub idle_countdown_chrome_dark: Option<bool>,
    pub action_countdown_chrome_dark: Option<bool>,
}

impl UiState {
    pub fn new(initial_pinned: bool) -> Self {
        let dark = crate::theme::is_dark();
        // Top padding 12 + Logo 34 + mb 8 + column gap 3 = 57.0
        let initial_rail_y = 57.0;
        Self {
            page: Page::Home,
            theme_tab: ThemeSubTab::Schedule,
            ctx_tab: CtxSubTab::Rules,
            dark,
            reduced_motion: !crate::popups::client_area_animations(),
            chinese: crate::i18n_is_chinese(),
            toasts: Vec::new(),
            last_undo: None,
            auto_drawer: None,
            ctx_drawer: None,
            licenses_open: false,
            hud_preview_vk: crate::popups::VK_CAPITAL,
            hud_preview_on: true,
            update_modal: None,
            show_stable_update_pill: false,
            confirm_modal: None,
            open_dialog_queue: Vec::new(),
            close_dialog_queue: Vec::new(),
            cursor_schemes: Vec::new(),
            cursor_schemes_loaded: false,
            hwnd_configured: false,
            cloak_stage: 2,
            last_icon_sys_dark: None,
            last_border_dark: None,
            last_applied_pinned: Some(initial_pinned),
            pinned: initial_pinned,
            file_dialog_open: false,
            file_dialog_saw_blur: false,
            browse_wallpaper_dark: false,
            timed_total_secs: 0,
            theme_dirty: false,
            locale_dirty: false,
            theme_t: if dark { 1.0 } else { 0.0 },
            page_flip: false,
            page_dir: 1.0,
            theme_tab_flip: false,
            ctx_tab_flip: false,
            reset_scroll: false,
            page_scrolled: false,
            rail_from_y: initial_rail_y,
            rail_to_y: initial_rail_y,
            rail_shown_y: initial_rail_y,
            rail_flip: false,
            tray_menu: None,
            idle_countdown_chrome_dark: None,
            action_countdown_chrome_dark: None,
        }
    }

    /// Computes the exact Y coordinate (in logical px) of a page's left-rail button.
    pub fn rail_y_for(page: Page, window_h: f32) -> f32 {
        // Win10 draws a 1px outer border inside the window bounds (2px total height).
        let inner_h = if crate::system::is_windows_11() {
            window_h
        } else {
            window_h - 2.0
        };
        // Top padding 12 + Logo 34 + mb 8 + gap 3 = 57; each nav btn is 46px + 3px gap = 49px.
        match page {
            Page::Settings => (inner_h - 12.0 - 46.0).max(57.0 + 6.0 * 49.0),
            other => 57.0 + other.order() as f32 * 49.0,
        }
    }

    /// Switches active page with directional entrance slide, rail-indicator glide,
    /// scroll reset, and automatic drawer dismissal.
    pub fn navigate_to(&mut self, next: Page, window_h: f32) {
        if self.page == next {
            return;
        }
        self.page_dir = if next.order() >= self.page.order() {
            1.0
        } else {
            -1.0
        };
        self.page = next;
        self.page_flip = !self.page_flip;
        self.reset_scroll = true;
        self.page_scrolled = false;
        self.rail_from_y = self.rail_shown_y;
        self.rail_to_y = Self::rail_y_for(next, window_h);
        self.rail_flip = !self.rail_flip;
        if self.auto_drawer.take().is_some() {
            self.close_dialog_queue.push("auto_drawer");
        }
        if self.ctx_drawer.take().is_some() {
            self.close_dialog_queue.push("ctx_drawer");
        }
        if self.licenses_open {
            self.licenses_open = false;
            self.close_dialog_queue.push("licenses_drawer");
        }
    }

    /// Releases transient caches when the app goes into deep tray idle.
    pub fn release_transient_caches(&mut self) {
        self.cursor_schemes.clear();
        self.cursor_schemes.shrink_to_fit();
        self.cursor_schemes_loaded = false;
        self.last_undo = None;
        self.toasts.clear();
        self.toasts.shrink_to_fit();
        self.auto_drawer = None;
        self.ctx_drawer = None;
        self.licenses_open = false;
    }

    pub fn toast(&mut self, kind: ToastKind, message: impl Into<String>) {
        self.toasts.push(PendingToast {
            kind,
            message: message.into(),
            undo: None,
        });
    }

    pub fn toast_undo(&mut self, message: impl Into<String>, undo: UndoPayload) {
        self.toasts.push(PendingToast {
            kind: ToastKind::Info,
            message: message.into(),
            undo: Some(undo),
        });
    }

    pub fn open_auto_drawer(&mut self, editing_id: Option<String>, draft: auto::Rule) {
        self.ctx_drawer = None;
        self.auto_drawer = Some(AutoDrawer::new(editing_id, draft));
        self.open_dialog_queue.push("auto_drawer");
    }

    pub fn open_ctx_drawer(&mut self, editing_id: Option<String>, draft: core_ctx::CtxRule) {
        self.auto_drawer = None;
        self.ctx_drawer = Some(CtxDrawer::new(editing_id, draft));
        self.open_dialog_queue.push("ctx_drawer");
    }

    pub fn open_licenses_drawer(&mut self) {
        self.licenses_open = true;
        self.open_dialog_queue.push("licenses_drawer");
    }

    /// Marks that a native OS `FileDialog` has been launched so topmost mode
    /// temporarily yields until the dialog closes.
    pub fn mark_file_dialog_open(&mut self) {
        self.file_dialog_open = true;
        self.file_dialog_saw_blur = false;
        self.last_applied_pinned = None;
    }

    pub fn open_confirm(&mut self, kind: ConfirmModal) {
        self.confirm_modal = Some(kind);
        self.open_dialog_queue.push("confirm_modal");
    }

    pub fn open_update(&mut self, modal: UpdateModal) {
        self.update_modal = Some(modal);
        self.open_dialog_queue.push("update_modal");
    }
}
