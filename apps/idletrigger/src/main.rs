//! IdleTrigger — native Windows power automation tray utility.
//!
//! Single-instance tray app with a control panel for Stay
//! Awake and Idle Monitoring (lock/sleep/hibernate/shutdown/restart actions
//! with a cancellable non-activating countdown), config persisted to
//! `config.toml` under `%LOCALAPPDATA%\IdleTrigger` using stable
//! configuration fields (one-time migration from `IdleTrigger.toml` beside
//! the EXE).

#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicIsize, AtomicU32, AtomicUsize, Ordering,
};
use std::time::Duration;

use idletrigger_core::config;
use idletrigger_core::i18n::I18n;

use crate::panel_controls::*;
use kit::layout::{
    BUTTON_H, CARD_GAP, CARD_PAD_X, CARD_PAD_Y, CHIP_H, GAP, LABEL_GAP, LINK_BOX_H, PAD, SECTION_H,
    SUBTITLE_H, SWITCH_HIT_W, TITLE_GAP, row_slot,
};
use runtime::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Gdi::{HDC, HFONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE, GetSystemPowerStatus,
    SYSTEM_POWER_STATUS, SetSuspendState, SetThreadExecutionState,
};
use windows::Win32::System::Shutdown::{
    EWX_FORCEIFHUNG, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, ExitWindowsEx, LockWorkStation,
};
use windows::Win32::System::StationsAndDesktops::{
    BSF_POSTMESSAGE, BSM_APPLICATIONS, BroadcastSystemMessageW,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Controls::{
    ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW,
    FindWindowW, GetClientRect, GetDlgCtrlID, GetDlgItem, GetMessageW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, HWND_BROADCAST, IDC_ARROW, IDC_HAND, IsWindowVisible,
    KillTimer, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SC_MONITORPOWER, SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageTimeoutW, SendMessageW, SetCursor,
    SetTimer, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DRAWITEM, WM_SYSCOMMAND, WM_TIMER,
    WNDCLASSW, WS_EX_TOPMOST, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU,
};
use windows::core::{PCWSTR, w};

const APP_VERSION: &str = match option_env!("IDLETRIGGER_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

// Release asset suffix of the running architecture (see selfupdate's
// PRIMARY_ASSET/LEGACY_ASSET); the compiler target is authoritative for a
// running binary.
#[cfg(target_arch = "x86_64")]
const APP_ARCH: &str = "x64";
#[cfg(target_arch = "x86")]
const APP_ARCH: &str = "x86";
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
const APP_ARCH: &str = "";

/// Version with the running architecture's release-asset note, e.g.
/// Compile-injected build number (".612" = commit count; the workflow may
/// override it). Empty when the source tree has no git history.
pub(crate) fn build_suffix() -> &'static str {
    static SUFFIX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    match option_env!("IDLETRIGGER_BUILD") {
        Some(build) if !build.is_empty() => SUFFIX.get_or_init(|| format!(".{build}")),
        _ => "",
    }
}

/// "2.5.0.7 (x64)" for the settings header; unshipped architectures return
/// the bare version instead of an empty parenthetical.
pub(crate) fn version_with_arch() -> String {
    if APP_ARCH.is_empty() {
        format!("{APP_VERSION}{}", build_suffix())
    } else {
        format!("{APP_VERSION}{} ({APP_ARCH})", build_suffix())
    }
}

// Control identifiers.
const IDC_NOSLEEP: usize = 110;
const IDC_IDLE: usize = 112;
// 211-213 deliberately land inside the subtitle static range below so the
// panel's summary rows draw through the subtitle painter; adding ordinary
// controls at 214-219 would silently render them as subtitles too.
const IDC_POWER_SUMMARY: usize = 211;
const IDC_AUTOMATION_SUMMARY: usize = 212;
const IDC_THEME_SCHEDULE: usize = 213;
const IDC_AUTOMATION: usize = 141;
const IDC_MANAGE_BUTTON: usize = 147;
const IDC_AUTOMATION_NEW: usize = 162;
const IDC_APPEARANCE: usize = 163;
const IDC_SCREEN_ENABLE: usize = 165;
// 190: must stay clear of the owner-draw static ranges (201-219) and the
// row-label range (221-229) — an id inside those draws as a static/label
// instead of a link (that is how the footer ctx link lost its style).
const IDC_CTX_BUTTON: usize = 190;
/// Muted version label on the More card (footer convention; fills the row
/// and keeps the chip group from stretching across the card).
pub(crate) const IDC_FOOTER_VERSION: usize = 191;
const IDC_SETTINGS_BUTTON: usize = 148;
const IDC_THEME_ENABLE: usize = 149;
const IDC_THEME_SWITCH: usize = 150;
const IDC_THEME_REPAIR: usize = 151;
const IDC_NOSLEEP_TIMED_30M: usize = 152;
const IDC_NOSLEEP_TIMED_1H: usize = 153;
const IDC_NOSLEEP_TIMED_2H: usize = 154;
const IDC_NOSLEEP_TIMED_CANCEL: usize = 155;
const IDC_THEME_SNOOZE_30M: usize = 156;
const IDC_THEME_SNOOZE_1H: usize = 157;
const IDC_THEME_SNOOZE_MORNING: usize = 158;
const IDC_THEME_SNOOZE_CANCEL: usize = 159;
const IDC_EXIT_BUTTON: usize = 140;
// Panel update action link (header-link grammar) centered in the left slot
// of the on-demand row below the footer; hidden until a check finds a newer
// release.
const IDC_UPDATE_BUTTON: usize = 160;
// Opens the release page for the pending update version (same row, middle
// slot, centered).
const IDC_UPDATE_NOTES_LINK: usize = 161;

// Owner-drawn static ranges: 201-209 section headers, 211-219 subtitles,
// 221-229 plain row labels, 230-239 section card backgrounds.
const STATIC_SECTION_BASE: usize = 201;
const STATIC_SUBTITLE_BASE: usize = 211;
const IDC_ROW_LABEL_BASE: usize = 221;
const IDC_CARD_BASE: usize = 230;

// Fonts retained for WM_DRAWITEM painting (Go keeps them on the panel).

/// Go panel.create: "IdleTrigger" or "IdleTrigger v{version}".
fn panel_title_text() -> String {
    // Version lives on the More card now; the header title stays bare.
    "IdleTrigger".to_string()
}

fn panel_font_body() -> HFONT {
    make_font(14, 400)
}

fn panel_font_section() -> HFONT {
    make_font(14, 700)
}

/// Quiet meta text (footer version tag): regular weight, subtitle size.
fn panel_font_meta() -> HFONT {
    make_font(12, 400)
}

fn panel_font_subtitle() -> HFONT {
    make_font(12, 600)
}

/// Status lines use regular weight so they read a step quieter than the
/// semibold action links sharing their rows.
fn panel_font_status() -> HFONT {
    make_font(12, 400)
}

// Layout tokens (96-DPI logical pixels). One rounded card per feature
// section: group label, single-control rows, and a status line on the card
// face; section actions sit at the right end of the header row. A bare
// button row closes the panel — the cards separate it, no hairline needed.
pub(crate) const PANEL_CLIENT_WIDTH: i32 = 486;
// Three feature cards and a footer with lock-key controls and navigation.
// An available update adds its own row below this fixed content height.
const PANEL_CLIENT_HEIGHT: i32 = 530;
// Internal window messages are centrally registered in `messages.rs`.
use messages::{
    WM_ACTION_SHOW, WM_EXTERNAL_RELOAD, WM_FOCUSTIP_DISMISS, WM_IDLE_CANCEL, WM_IDLE_WARN,
    WM_IPC_REQUEST, WM_LOCK_NOTIFY, WM_PANEL_NEW_TASK, WM_REFRESH_THEME, WM_REFRESH_UI,
};
static THEME_REFRESH: theme_refresh::Requests = theme_refresh::Requests::new();

pub(crate) fn request_theme_repair_refresh() {
    enqueue_theme_refresh(true);
}

/// Queue one update-prompt refresh on the UI thread (posted so callers from
/// any window's message handling stay re-entrancy-free).
pub(crate) fn request_update_refresh() {
    unsafe {
        let _ = PostMessageW(Some(hwnd(&HIDDEN)), WM_REFRESH_UI, WPARAM(0), LPARAM(0));
    }
}
pub(crate) fn request_theme_refresh() {
    enqueue_theme_refresh(false);
}

fn enqueue_theme_refresh(force: bool) {
    if hwnd(&HIDDEN).is_invalid() {
        return;
    }
    if THEME_REFRESH.request(force) {
        post_theme_refresh();
    }
}

fn post_theme_refresh() {
    if unsafe { PostMessageW(Some(hwnd(&HIDDEN)), WM_REFRESH_THEME, WPARAM(0), LPARAM(0)) }.is_err()
    {
        THEME_REFRESH.post_failed();
    }
}

mod accessibility;
mod appearance;
mod automation;
mod automation_picker;
mod automation_rules;
mod automation_ui;
mod background_io;
#[cfg(feature = "devtools")]
mod capture;
mod choice;
mod ctx_ui;
mod ctxexec;
mod ctxmenu;
#[cfg(feature = "devtools")]
mod devtools;
mod display;
mod display_recovery;
mod dpi;
mod gpu_activity;
mod idle_monitor;
mod ipc;
mod iplocate;
mod kit;
mod list_style;
mod messages;
mod nativeform;
mod net;
mod paint;
mod panel_controls;
mod paths;
mod popups;
mod reg;
#[cfg(test)]
mod render_tests;
mod runtime;
mod selfupdate;
mod settings_model;
mod settings_pages;
mod settings_ui;
mod single_instance;
mod system;
mod theme;
mod theme_com;
mod theme_contrast;
mod theme_engine;
mod theme_refresh;
mod theme_repair;
mod tooltips;
mod tray;
mod viewport;
mod warning;

const PANEL_TIMER: usize = 1;
const POWER_STATUS_TIMER: usize = 3;
const LOCK_POLL_TIMER: usize = 4;
const NOSLEEP_TIMED_TIMER: usize = 5;
const BATTERY_POLL_TICKS: u32 = 120; // 250ms * 120 = 30s

// ---- Shared runtime state ------------------------------------------------
// CONFIG state and logging live in runtime.rs, re-exported here so every
// sibling keeps resolving crate::CONFIG and friends unchanged.

static I18N: std::sync::RwLock<Option<I18n>> = std::sync::RwLock::new(None);

static REGISTERED_SHOW_PANEL: AtomicU32 = AtomicU32::new(0);
static DPI_SCALE: AtomicI32 = AtomicI32::new(96);

static HIDDEN: AtomicIsize = AtomicIsize::new(0);
static PANEL: AtomicIsize = AtomicIsize::new(0);
pub static ACTION_WARN_HWND: AtomicIsize = AtomicIsize::new(0);
pub static LOCK_NOTIFY_HWND: AtomicIsize = AtomicIsize::new(0);
static CHK_NOSLEEP: AtomicIsize = AtomicIsize::new(0);
static CHK_IDLE: AtomicIsize = AtomicIsize::new(0);
static CHK_AUTOMATION: AtomicIsize = AtomicIsize::new(0);
static LBL_POWER_SUMMARY: AtomicIsize = AtomicIsize::new(0);
static LBL_AUTOMATION_SUMMARY: AtomicIsize = AtomicIsize::new(0);
static LBL_THEME_SCHEDULE: AtomicIsize = AtomicIsize::new(0);

static IDLE_MS: AtomicI64 = AtomicI64::new(0);
// Recovering lock: a torn mid-update clock reads as stale, and the next
// 250ms sample self-heals — the worst case is a cancelled warning, never a
// spurious one (a deadline is always set after the flag that guards it).
static IDLE_CLOCK: std::sync::LazyLock<Mutex<idle_monitor::Clock>> =
    std::sync::LazyLock::new(|| Mutex::new(idle_monitor::Clock::default()));
static ON_AC: AtomicBool = AtomicBool::new(true);
static BATTERY_PERCENT: AtomicI32 = AtomicI32::new(100);
static BATTERY_BLOCKED: AtomicBool = AtomicBool::new(false);
static NOSLEEP_EXECUTION_ON: AtomicBool = AtomicBool::new(false);
static EXITING: AtomicBool = AtomicBool::new(false);
static BTN_NOSLEEP_TIMED_CANCEL: AtomicIsize = AtomicIsize::new(0);
static BTN_THEME_SNOOZE_CANCEL: AtomicIsize = AtomicIsize::new(0);
/// Workstation lock state (this session), kept current by WTS events.
static SESSION_LOCKED: AtomicBool = AtomicBool::new(false);
/// Which panel chip armed each preset row (control id, 0 = none or armed
/// from the CLI). The two rows are independent features, so each tracks its
/// own armed chip; within a row the latest click replaces the previous one.
static TIMED_ARMED_CHIP: AtomicUsize = AtomicUsize::new(0);
static SNOOZE_ARMED_CHIP: AtomicUsize = AtomicUsize::new(0);

/// Switch thumb animation: per-control fractional position and travel
/// direction, driven by the panel timer while a run is in flight.
struct SwitchFlight {
    /// Whether the flight heads toward the switch's on position.
    to_now: bool,
    started: std::time::Instant,
    /// The control being flown: flights drive any window's switch rows
    /// (panel, settings, editor), invalidating the control directly. HWNDs
    /// are only ever touched on the UI thread; the wrapper keeps the
    /// static Mutex happy.
    control: SendHwnd,
}

/// HWND that asserts UI-thread confinement for cross-window flight driving.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SendHwnd(usize);

impl SendHwnd {
    fn get(self) -> HWND {
        HWND(self.0 as *mut _)
    }
}

unsafe impl Send for SendHwnd {}

static SWITCH_FLIGHTS: Mutex<Vec<SwitchFlight>> = Mutex::new(Vec::new());
/// Switch thumb flight duration (ms). The paint eases the progress, so
/// USER32's coarse timer granularity still reads as a smooth glide.
const SWITCH_ANIM_MS: u64 = 180;
const SWITCH_ANIM_TICK: u64 = 15;

/// Every quiet chip on the panel: the power strip's timed presets, the theme
/// strip's snooze presets and instant switch, and the More card's footer row
/// — one draw path (the exit chip alone overrides to danger ink).
fn is_chip_id(id: usize) -> bool {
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
fn is_link_id(id: usize) -> bool {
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
fn theme_switch_chip_label() -> String {
    if theme::is_dark() {
        t("theme_switch_to_light")
    } else {
        t("theme_switch_to_dark")
    }
}

/// Whether this chip's preset is the armed one in its row.
fn chip_armed(id: usize) -> bool {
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

/// Timed stay-awake override: a runtime-only overlay source above the saved
/// switch. Expiry rides a one-shot timer on the hidden window; restarts drop
/// it because nothing is persisted (task overrides behave the same way).
struct TimedNosleep {
    until: std::time::Instant,
    keep_screen: bool,
}
static NOSLEEP_TIMED: Mutex<Option<TimedNosleep>> = Mutex::new(None);
pub(crate) const NOSLEEP_TIMED_MAX_SECS: u64 = 24 * 60 * 60;

/// Panel timer id for switch thumb animation ticks. IDs 1-5 are taken by
/// the panel/warning/power/lock/timed timers on the same window.
const SWITCH_ANIM_TIMER: usize = 6;

/// Resolved display language is Chinese (Go ResolveLanguage short unit).
pub(crate) fn i18n_is_chinese() -> bool {
    match cfg_map(|c| c.language.clone()).as_str() {
        "en" => false,
        "zh-CN" => true,
        _ => unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() == 0x0804 },
    }
}

fn t(key: &str) -> String {
    I18N.read()
        .ok()
        .and_then(|guard| guard.as_ref().map(|i| i.t(key).to_string()))
        .unwrap_or_else(|| key.to_string())
}

/// The locale "auto" resolves to, from the Windows UI language.
pub(crate) fn auto_language() -> &'static str {
    let native = unsafe { GetUserDefaultUILanguage() };
    if native == 0x0804 { "zh-CN" } else { "en" }
}

/// Resolves and hot-swaps the active locale; all future `t()` calls use it.
fn apply_language(lang: &str) {
    let previous = t("settings_title");
    let resolved = match lang {
        "en" => "en".to_string(),
        "zh-CN" => "zh-CN".to_string(),
        _ => auto_language().to_string(),
    };
    if let Ok(mut guard) = I18N.write() {
        *guard = Some(I18n::load(&resolved));
    }
    if previous != t("settings_title") && !hwnd(&PANEL).is_invalid() {
        refresh_language();
    }
}

fn refresh_language() {
    let panel = hwnd(&PANEL);
    let _dpi = dpi::Scope::window(panel);
    set_control_text(panel, &panel_title_text());
    for (id, key) in [
        (STATIC_SECTION_BASE, "menu_power_management"),
        (STATIC_SECTION_BASE + 1, "menu_automation_section"),
        (STATIC_SECTION_BASE + 2, "menu_theme_switch"),
        (STATIC_SECTION_BASE + 3, "panel_other_section"),
        (IDC_ROW_LABEL_BASE + 2, "power_nosleep"),
        (IDC_ROW_LABEL_BASE + 3, "power_idle"),
        // Switch controls carry the same text as their row labels for
        // screen readers (their painter draws geometry only).
        (IDC_NOSLEEP, "power_nosleep"),
        (IDC_IDLE, "power_idle"),
        (IDC_NOSLEEP_TIMED_30M, "chip_timed_30m"),
        (IDC_NOSLEEP_TIMED_1H, "chip_timed_1h"),
        (IDC_NOSLEEP_TIMED_2H, "chip_timed_2h"),
        (IDC_ROW_LABEL_BASE, "automation_master"),
        (IDC_ROW_LABEL_BASE + 1, "menu_theme_enable"),
        // Switch controls carry the same text as their row labels for
        // screen readers (their painter draws geometry only).
        (IDC_AUTOMATION, "automation_master"),
        (IDC_THEME_ENABLE, "menu_theme_enable"),
        (IDC_THEME_SNOOZE_30M, "chip_snooze_30m"),
        (IDC_THEME_SNOOZE_1H, "chip_snooze_1h"),
        (IDC_THEME_SNOOZE_MORNING, "chip_snooze_morning"),
        (IDC_NOSLEEP_TIMED_CANCEL, "menu_nosleep_timed_cancel"),
        (IDC_THEME_SNOOZE_CANCEL, "menu_theme_snooze_cancel"),
        (IDC_MANAGE_BUTTON, "panel_manage_link"),
        (IDC_AUTOMATION_NEW, "panel_new_task_link"),
        (IDC_CTX_BUTTON, "panel_ctx_link"),
        (IDC_THEME_REPAIR, "panel_repair_link"),
        (IDC_APPEARANCE, "panel_appearance_link"),
        (IDC_SCREEN_ENABLE, "settings_lock_keys"),
        (IDC_ROW_LABEL_BASE + 4, "settings_lock_keys"),
        (IDC_SETTINGS_BUTTON, "settings_open"),
        (IDC_EXIT_BUTTON, "menu_exit_panel"),
        (IDC_UPDATE_NOTES_LINK, "panel_update_notes"),
    ] {
        let control = unsafe { GetDlgItem(Some(panel), id as i32).unwrap_or_default() };
        set_control_text(control, &t(key));
    }
    let theme_chip =
        unsafe { GetDlgItem(Some(panel), IDC_THEME_SWITCH as i32) }.unwrap_or_default();
    set_control_text(theme_chip, &theme_switch_chip_label());
    // The update action link's caption is phase-formatted; re-derive it in
    // the new language (and re-place both update links).
    refresh_update_button();
    layout_header_links(panel);
    layout_footer_links(panel);
    // The tray menu is rebuilt at popup time, so language changes apply on
    // the next right click without any explicit rebuild here.
    // Registry verb titles carry the locale: re-sync after the swap.
    ctxmenu::sync("language");
    settings_ui::refresh_language();
    automation_ui::refresh_language();
    ctx_ui::refresh_language();
    tooltips::refresh_all(panel);
    refresh_status();
}

fn hwnd(slot: &AtomicIsize) -> HWND {
    HWND(slot.load(Ordering::SeqCst) as *mut core::ffi::c_void)
}

fn scale(v: i32) -> i32 {
    dpi::scale(v)
}

/// Splits raw command-line arguments (excluding argv[0]) into tray startup
/// options and CLI tokens. Unknown `--*` startup flags are ignored only before
/// any CLI subcommand appears (preserving forward compatibility when a newer
/// updater relaunches this EXE), whereas `--version`, `--help`, and every flag
/// after a subcommand (such as `nosleep on --for 30m --screen`) pass through
/// verbatim to `ipc::run_cli`.
fn parse_startup_args(raw_args: &[std::ffi::OsString]) -> (bool, u64, Vec<String>) {
    let mut start_minimized = false;
    let mut startup_delay = 0u64;
    let mut cli_args: Vec<String> = Vec::new();
    for arg in raw_args {
        let Ok(text) = arg.clone().into_string() else {
            continue;
        };
        if !cli_args.is_empty() {
            cli_args.push(text);
        } else if text == "--minimized" {
            start_minimized = true;
        } else if let Some(v) = text.strip_prefix("--delay=") {
            startup_delay = v.parse().unwrap_or(0).clamp(0, 60);
        } else if text == "--version" || text == "--help" || !text.starts_with("--") {
            cli_args.push(text);
        }
    }
    (start_minimized, startup_delay, cli_args)
}

fn main() {
    // GUI-process panics are otherwise invisible; keep them diagnosable by
    // writing into the data folder, falling back to the EXE directory (a
    // CWD-relative path can point at system32, and a panic must not depend
    // on the AppData resolver succeeding).
    std::panic::set_hook(Box::new(|info| {
        let mut targets = Vec::new();
        if let Some(dir) = crate::paths::panic_file_dir() {
            let _ = std::fs::create_dir_all(&dir);
            targets.push(dir.join("panic.txt"));
        }
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        {
            targets.push(exe_dir.join("IdleTrigger-panic.txt"));
        }
        if targets.is_empty() {
            targets.push(std::path::PathBuf::from("IdleTrigger-panic.txt"));
        }
        for path in targets {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                use std::io::Write;
                let _ = writeln!(f, "{info:?}");
                let _ = f.flush();
                break;
            }
        }
    }));
    // COM activation must precede both CLI parsing and the tray mutex.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "ctx-selection")
    {
        std::process::exit(ctxmenu::run());
    }
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // Registry verbs: `ctx copy <fmt> "<path>"` / `ctx rule <id> "<path>"`.
    // Runs before startup-flag filtering and the single-instance handshake so
    // Explorer paths or rule tokens starting with `--` are never stripped.
    if raw_args.first().is_some_and(|arg| arg == "ctx") {
        std::process::exit(ctxexec::run_ctx(&raw_args[1..]));
    }
    let (start_minimized, startup_delay, cli_args) = parse_startup_args(&raw_args);
    if !cli_args.is_empty() {
        let language = config::load(&paths::read_config_path()).config.language;
        apply_language(&language);
        #[cfg(feature = "devtools")]
        let _ = devtools::load();
        // CLI mode: attach to the parent console and exit.
        ipc::attach_console();
        std::process::exit(ipc::run_cli(&cli_args));
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    // Dialogs on this stretch (single-instance failures) precede the real
    // configuration; the read-only probe keeps them in the user's language.
    apply_language(&config::load(&paths::read_config_path()).config.language);
    // The single-instance guard must precede the data relocation and the
    // first configuration read: only the winning instance may move the
    // EXE-adjacent files, and losing instances exit without touching them.
    let _instance_guard = match single_instance::acquire() {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            request_show_from_second_instance();
            log_line("another instance is running; requested panel show and exiting");
            return;
        }
        Err(err) => {
            warn_dialog("", &crate::t_args("error_single_instance", &[&err]));
            return;
        }
    };

    let (data_location, relocate_notes) = paths::establish(&exe_dir);
    let config_path = data_location.config_file();
    let loaded = config::load(&config_path);

    let effective_config = loaded.config.clone();
    #[cfg(feature = "devtools")]
    let _ = devtools::load();

    runtime::initialize_config(config_path.clone(), &loaded);
    apply_language(&effective_config.language);

    // Runtime diagnostic reads never mutate the persisted configuration.
    if cfg_map(|c| c.logging_enabled) {
        init_log();
    }
    for note in &relocate_notes {
        log_line(note);
    }
    // The one-line answer to "where do my files live this session" — the
    // first thing to check when verifying the relocation on a real machine.
    log_line(&format!("data location: {}", config_path.display()));
    log_line("IdleTrigger starting");
    // Publish the context-menu rules and self-heal their registry verbs
    // (stale EXE paths after a move, entries lost to external tools).
    ctxexec::reload_rules();
    if loaded.load_error.is_none() && loaded.field_errors.is_none() {
        ctxmenu::sync("startup");
    }

    // Restore a staged-update phase so the panel can offer "restart and
    // update". Reclamation waits until runtime initialization succeeds.
    selfupdate::restore_ready_phase();
    #[cfg(feature = "devtools")]
    let diagnostics = devtools::ENABLED.load(Ordering::SeqCst);
    #[cfg(not(feature = "devtools"))]
    let diagnostics = false;
    if !diagnostics && let Err(error) = system::autostart_ensure_current() {
        log_line(&format!("autostart registration repair failed: {error}"));
    }
    if let Some(err) = &loaded.load_error {
        log_line(&format!("config load failed, defaults used: {err}"));
        let body = format!(
            "{}\n{}\n\n{}",
            t_pub("warning_config_defaults"),
            t_pub("warning_config_recovery"),
            err
        );
        warn_dialog("", &body);
    } else if let Some(fields) = &loaded.field_errors {
        // Field-level type mistakes keep the document parseable; one save
        // rewrites the offenders, so this must not lock committing.
        log_line(&format!("config fields reset to defaults: {fields}"));
        warn_dialog("", &t_args("warning_config_fields", &[fields]));
    }

    if startup_delay > 0 {
        std::thread::sleep(Duration::from_secs(startup_delay));
    }

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        DPI_SCALE.store(GetDpiForSystem() as i32, Ordering::SeqCst);
    }
    theme::refresh_from_registry();
    #[cfg(feature = "devtools")]
    devtools::apply_theme_override();
    // Register the second-instance broadcast message on THIS (primary)
    // instance so its hidden window actually handles it.
    unsafe {
        let name: Vec<u16> = "IdleTriggerShowPanel".encode_utf16().chain([0]).collect();
        let message = RegisterWindowMessageW(PCWSTR(name.as_ptr()));
        REGISTERED_SHOW_PANEL.store(message, Ordering::SeqCst);
    }

    create_windows();
    // Register power-source and battery-percentage notifications on the
    // hidden window so AC/battery changes arrive instantly (Go power_windows).
    unsafe {
        use windows::Win32::System::Power::RegisterPowerSettingNotification;
        use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;
        let recipient = windows::Win32::Foundation::HANDLE(hwnd(&HIDDEN).0);
        for guid in [
            windows::Win32::System::SystemServices::GUID_ACDC_POWER_SOURCE,
            windows::Win32::System::SystemServices::GUID_BATTERY_PERCENTAGE_REMAINING,
        ] {
            let _ = RegisterPowerSettingNotification(recipient, &guid, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
    }
    // The native tray icon lives on the hidden window for the whole run;
    // tray::remove takes it down after the message loop ends.
    let tray_alive = tray::add(hwnd(&HIDDEN));
    if !tray_alive {
        log_line("tray creation failed; keeping the control panel visible");
    }

    if crate::cfg_map(|c| c.hotkeys_enabled) {
        let failed = system::register_all();
        if failed.is_empty() {
            log_line("global hotkeys registered");
        } else {
            log_line(&format!("hotkeys failed: {}", failed.join(", ")));
            let body: String = failed.iter().map(|f| format!("\u{2022} {f}\n")).collect();
            warn_dialog(&t_pub("msg_hotkey_conflict"), &body);
        }
    }

    automation::reload_rules();
    automation::spawn(data_location.state_file());
    theme::apply_to_all();
    let theme_worker = theme_engine::spawn();
    spawn_config_watcher();
    #[cfg(feature = "devtools")]
    devtools::maybe_show_warning_preview();
    #[cfg(feature = "devtools")]
    devtools::start_capture_sequence();
    ipc::spawn_server();

    // Single startup read (after the workers exist so the battery
    // thresholds reach the automation scanner in one pass).
    refresh_battery();
    apply_stay_awake();
    refresh_checkboxes();
    refresh_status();
    spawn_idle_thread();

    if !start_minimized || !tray_alive {
        // Atomic first presentation: no light flash in dark mode.
        FirstFrameGate::begin(hwnd(&PANEL)).reveal();
        selfupdate::on_panel_shown();
        refresh_update_button();
    }

    // Confirm an applied update only after UI and runtime initialization.
    selfupdate::cleanup_on_startup();
    let mut msg = msg_default();
    loop {
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        unsafe {
            if !pre_translate_dialog(&msg) {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Tray clicks and menu choices arrive as hidden-window messages now
        // and are handled inside hidden_proc; the pump only transports.
    }

    EXITING.store(true, Ordering::SeqCst);
    display_recovery::changed();
    theme_engine::wake();
    system::unregister_all();
    // Keep an observable exit state until critical system recovery finishes.
    // The hidden window rejects commands while EXITING is set.
    tray::set_tooltip(&t("status_exiting"));
    unsafe {
        let _ = SetThreadExecutionState(ES_CONTINUOUS);
        for window in [
            hwnd(&PANEL),
            warning::hwnd_of_warning(),
            hwnd(&ACTION_WARN_HWND),
        ] {
            let _ = ShowWindow(window, SW_HIDE);
        }
        use kit::registry::{Kind, hwnd_of};
        for kind in [
            Kind::Settings,
            Kind::Automation,
            Kind::ContextRules,
            Kind::ProcessPicker,
        ] {
            if let Some(window) = hwnd_of(kind) {
                let _ = ShowWindow(window, SW_HIDE);
            }
        }
    }
    // An in-flight repair must restore the user's theme before process exit.
    // Wake cancels preparation/waits; queued operations are left unstarted.
    finish_worker_on_ui_thread(theme_worker);
    // Likewise, never terminate between stopping and restoring Explorer.
    ctx_ui::finish_classic_restart();
    tray::remove();
    log_line("IdleTrigger exited");
}

/// Shutdown still services synchronous Windows notifications from workers.
/// A plain join can deadlock a system call that sends to our UI thread;
/// posted commands, timers and input must not start new work after exit.
pub(crate) fn finish_worker_on_ui_thread(worker: std::thread::JoinHandle<()>) {
    use windows::Win32::UI::WindowsAndMessaging::{PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW};
    let mut msg = msg_default();
    let mut next_notice = std::time::Instant::now();
    while !worker.is_finished() {
        if std::time::Instant::now() >= next_notice {
            // Explorer may have been restarted by the worker. Re-add the
            // retained tray icon if needed, with the same exit status.
            if !tray::set_tooltip(&t("status_exiting")) {
                tray::on_taskbar_created();
                tray::set_tooltip(&t("status_exiting"));
            }
            next_notice = std::time::Instant::now() + Duration::from_secs(1);
        }
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Err(payload) = worker.join() {
        log_line(&format!(
            "shutdown worker panic: {}",
            runtime::panic_message(payload)
        ));
    }
}

fn msg_default() -> windows::Win32::UI::WindowsAndMessaging::MSG {
    Default::default()
}

// ---- Single instance -----------------------------------------------------

fn request_show_from_second_instance() {
    if ipc::send("open").is_some_and(|reply| !reply.starts_with("err:")) {
        return;
    }
    unsafe {
        let name: Vec<u16> = "IdleTriggerShowPanel".encode_utf16().chain([0]).collect();
        let message = RegisterWindowMessageW(PCWSTR(name.as_ptr()));
        if message == 0 {
            // Fall back to finding the panel window class directly.
            if let Ok(panel) = FindWindowW(w!("IdleTriggerPanel"), None) {
                let _ = ShowWindow(panel, SW_SHOW);
            }
            return;
        }
        REGISTERED_SHOW_PANEL.store(message, Ordering::SeqCst);
        let mut info = BSM_APPLICATIONS;
        let _ = BroadcastSystemMessageW(
            BSF_POSTMESSAGE,
            Some(&mut info as *mut _),
            message,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

// ---- Windows creation ----------------------------------------------------

unsafe extern "system" fn hidden_proc(
    hwnd_: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded_proc("hidden", hwnd_, msg, wparam, lparam, move || unsafe {
        if EXITING.load(Ordering::SeqCst) {
            return DefWindowProcW(hwnd_, msg, wparam, lparam);
        }
        let registered = REGISTERED_SHOW_PANEL.load(Ordering::SeqCst);
        if registered != 0 && msg == registered {
            show_panel();
            return LRESULT(0);
        }
        // Explorer restarted: re-register the tray icon.
        if tray::is_taskbar_created(msg) {
            tray::on_taskbar_created();
            return LRESULT(0);
        }
        match msg {
            WM_REFRESH_THEME => {
                let force = THEME_REFRESH.begin();
                if theme::refresh_from_registry() {
                    log_line("system theme changed");
                }
                if force {
                    theme::apply_to_all_after_repair();
                } else {
                    theme::apply_to_all();
                }
                refresh_status();
                if THEME_REFRESH.finish() {
                    post_theme_refresh();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == POWER_STATUS_TIMER => {
                // Coalesced power-status re-read (drivers broadcast before
                // the status settles).
                let _ = KillTimer(Some(hwnd_), POWER_STATUS_TIMER);
                refresh_battery();
                apply_stay_awake();
                refresh_status();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == NOSLEEP_TIMED_TIMER => {
                // Timed stay-awake expiry: drop the overlay and re-merge.
                let _ = KillTimer(Some(hwnd_), NOSLEEP_TIMED_TIMER);
                if crate::runtime::lock(&NOSLEEP_TIMED).take().is_some() {
                    apply_stay_awake();
                    refresh_status();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == LOCK_POLL_TIMER => {
                ctx_ui::refresh_classic_restart();
                // Lock-key sampling must stay on this message-pumping thread.
                popups::poll();
                // The countdown card never takes focus, so its Esc escape
                // rides the same poll.
                popups::poll_escape();
                LRESULT(0)
            }

            windows::Win32::UI::WindowsAndMessaging::WM_WTSSESSION_CHANGE => {
                // WTS_SESSION_LOCK (0x7) / WTS_SESSION_UNLOCK (0x8) for this
                // session. The lock pause re-merges the effective state; the
                // lock/unlock triggers wake the automation scanner.
                let locked = match wparam.0 {
                    0x7 => Some(true),
                    0x8 => Some(false),
                    _ => None,
                };
                if let Some(locked) = locked {
                    SESSION_LOCKED.store(locked, Ordering::SeqCst);
                    if !locked {
                        popups::reseed_lock_keys();
                    }
                    log_line(&format!(
                        "session {}",
                        if locked { "locked" } else { "unlocked" }
                    ));
                    automation::on_session_event(locked);
                    apply_stay_awake();
                    refresh_status();
                }
                LRESULT(0)
            }
            tray::CALLBACK_MSG => {
                tray::handle_callback(wparam, lparam);
                LRESULT(0)
            }
            WM_IDLE_WARN => {
                warning::show_warning();
                LRESULT(0)
            }
            WM_IDLE_CANCEL => {
                let cancelled = crate::runtime::lock(&IDLE_CLOCK)
                    .countdown(std::time::Instant::now())
                    .is_none();
                if cancelled && !warning::WARNING_PREVIEW_SESSION.load(Ordering::SeqCst) {
                    warning::hide_warning("session changed");
                }
                LRESULT(0)
            }
            WM_IPC_REQUEST => {
                ipc::process_requests();
                LRESULT(0)
            }

            WM_REFRESH_UI => {
                if selfupdate::take_exit_request() {
                    log_line("exit via self-update");
                    PostQuitMessage(0);
                    // The replacement helper is already waiting for exit.
                    // Do not open another modal dialog from this refresh.
                    return LRESULT(0);
                }
                ctx_ui::refresh_classic_restart();
                settings_ui::refresh_location_status();
                refresh_update_button();
                settings_ui::refresh_update_status();
                // Apply execution-state and panel updates before any modal
                // dialog can block the UI thread on an unattended machine.
                apply_stay_awake();
                refresh_checkboxes();
                refresh_status();
                let mut showed_dialog = false;
                if let Some(error) = selfupdate::take_error() {
                    showed_dialog = true;
                    warn_dialog("", &error);
                }
                if let Some(message) = selfupdate::take_feedback() {
                    showed_dialog = true;
                    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK};
                    let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                        Some(hwnd(&PANEL)),
                        PCWSTR(wide(&message).as_ptr()),
                        PCWSTR(wide(&t_pub("app_title")).as_ptr()),
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                // An explicit check (tray menu or the settings button) found a
                // newer release (stable or prerelease): open the confirm dialog.
                if let Some(offer) = selfupdate::take_update_prompt() {
                    showed_dialog = true;
                    update_prompt_offer(offer);
                }
                finish_theme_requests();
                automation::show_save_errors();
                if showed_dialog {
                    apply_stay_awake();
                    refresh_checkboxes();
                    refresh_status();
                }
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_POWERBROADCAST if wparam.0 == 0x8013 => {
                // PBT_POWERSETTINGCHANGE from our registered GUIDs:
                // AC/DC source flipped or battery percentage changed. The
                // payload's GUID tells which; both refresh the same state.
                let _ = SetTimer(Some(hwnd_), POWER_STATUS_TIMER, 1000, None);
                LRESULT(1)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_POWERBROADCAST => {
                // PBT_APMRESUMEAUTOMATIC = 18 (always sent on wake);
                // PBT_APMRESUMESUSPEND = 7 (follows 18 when the user input
                // triggered the wake). Re-assert Stay Awake —
                // SetThreadExecutionState flags do not survive sleep — and
                // refresh battery + theme state.
                if wparam.0 == 18 || wparam.0 == 7 {
                    log_line("power resume detected");
                    // AUTOMATIC arrives for every resume; RESUMESUSPEND may
                    // follow it for the same wake and must not fire twice.
                    if wparam.0 == 18 {
                        automation::on_resume();
                        // QPC-based deadlines and GetLastInputInfo both
                        // count the suspend: without a reset, the first
                        // post-wake sample would see the idle threshold as
                        // already passed and execute the action with no
                        // cancel window. Restart both clocks so the wake
                        // itself is the start of a fresh idle session, and
                        // re-arm any visible action countdown in full.
                        crate::runtime::lock(&IDLE_CLOCK).restart(std::time::Instant::now());
                        warning::hide_warning("power resume");
                        popups::restart_after_resume();
                    }
                    refresh_battery();
                    apply_stay_awake();
                    display_recovery::environment_changed(false, true);
                    crate::theme::refresh_from_registry();
                    crate::theme::apply_to_all();
                }
                LRESULT(1)
            }
            WM_ACTION_SHOW => {
                popups::show_pending();
                LRESULT(0)
            }
            WM_LOCK_NOTIFY => {
                popups::show(wparam.0 as i32, lparam.0 != 0);
                LRESULT(0)
            }
            WM_EXTERNAL_RELOAD => {
                // A hand-edited file that no longer validates keeps the last
                // good config running — silently. Surface the reason once
                // per distinct failure; the log stays default-off, and every
                // later save only reports a vague conflict without this.
                static ANNOUNCED: Mutex<Option<String>> = Mutex::new(None);
                if let Err(error) = hot_reload_config() {
                    let first_time = runtime::lock(&ANNOUNCED).as_deref() != Some(error.as_str());
                    if first_time {
                        *runtime::lock(&ANNOUNCED) = Some(error.clone());
                        log_line(&format!("external config reload failed: {error}"));
                        warn_dialog("", &t_args("warning_config_reload_rejected", &[&error]));
                    }
                } else {
                    *runtime::lock(&ANNOUNCED) = None;
                }
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE => {
                display_recovery::environment_changed(true, false);
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_TIMECHANGE => {
                theme_engine::wake();
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE => {
                dpi::refresh_text_scale();
                if theme_contrast::refresh() || theme::is_color_set_change(lparam.0) {
                    request_theme_refresh();
                }
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_SYSCOLORCHANGE
            | windows::Win32::UI::WindowsAndMessaging::WM_THEMECHANGED => {
                request_theme_refresh();
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY => {
                // Index into system::HOTKEY_IDS so the dispatch cannot drift
                // from the registration order in system::bindings().
                let id = wparam.0 as u32;
                if id == system::HOTKEY_IDS[0] {
                    log_line("hotkey: sleep");
                    execute_system_action("sleep");
                } else if id == system::HOTKEY_IDS[1] {
                    log_line("hotkey: lock");
                    execute_system_action("lock");
                } else if id == system::HOTKEY_IDS[2] {
                    log_line("hotkey: toggle stay awake");
                    on_toggle(IDC_NOSLEEP);
                } else if id == system::HOTKEY_IDS[3] {
                    log_line("hotkey: manual theme switch");
                    theme_engine::manual_switch();
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd_, msg, wparam, lparam),
        }
    })
}

/// Reads a control's window text (owner-drawn controls carry their label in
/// the native text slot, like Go p.labels).
fn window_text(control: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(control);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(control, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

/// Wide string with a NUL terminator for PCWSTR call sites.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Full (un-ellipsized) text of a panel status line, for its tooltip. The
/// drawn line truncates with an end ellipsis, so the tooltip is where the
/// complete attribution lives.
pub(crate) fn status_line_text(id: usize) -> String {
    let panel = hwnd(&PANEL);
    if panel.is_invalid() {
        return String::new();
    }
    window_text(unsafe { GetDlgItem(Some(panel), id as i32) }.unwrap_or_default())
}

/// Verbose power overview for the summary line's tooltip: the panel line
/// itself uses the compact wording to stay on one row, so the tooltip is
/// the place for the detailed statuses.
pub(crate) fn power_overview_verbose() -> String {
    let (awake, idle) = power_status();
    format!(
        "{}{}{}{}",
        t("power_overview_prefix"),
        awake,
        t("power_overview_separator"),
        idle
    )
}

/// Runs a window-proc body with a panic guard. A panic crossing the
/// "system" ABI aborts the process before anything else could react, so
/// each proc catches its own body here, logs, and degrades to
/// DefWindowProcW instead of taking the tray down silently.
pub(crate) fn guarded_proc(
    name: &str,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    body: impl FnOnce() -> LRESULT,
) -> LRESULT {
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCACTIVATE
        && let Some(result) = choice::handle_owner_ncactivate(hwnd, wparam, lparam)
    {
        return result;
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(payload) => {
            log_line(&format!(
                "panic in {name} proc (msg 0x{msg:04X}): {}",
                runtime::panic_message(payload)
            ));
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Windows holding the control panel modal (owner-disable pattern). Nested
/// modals each hold independently — settings → rule manager → closing the
/// manager must NOT re-enable the panel while settings is still open, and
/// the reverse chain leaked the same way. The panel re-enables only when
/// the last holder goes away.
static PANEL_MODAL_HOLDERS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Disables the panel for a modal secondary window (idempotent per holder).
pub(crate) fn hold_panel_modal(holder: HWND) {
    {
        let mut holders = crate::runtime::lock(&PANEL_MODAL_HOLDERS);
        let key = holder.0 as isize;
        if holders.contains(&key) {
            return;
        }
        holders.push(key);
    }
    unsafe {
        let _ = EnableWindow(hwnd(&PANEL), false);
    }
}

/// Releases one holder; the panel comes back only with the last one.
pub(crate) fn release_panel_modal(holder: HWND) {
    let last = {
        let mut holders = crate::runtime::lock(&PANEL_MODAL_HOLDERS);
        holders.retain(|key| *key != holder.0 as isize);
        holders.is_empty()
    };
    if last {
        unsafe {
            let _ = EnableWindow(hwnd(&PANEL), true);
        }
    }
}

fn invalidate_control(id: usize) {
    unsafe {
        let control = GetDlgItem(Some(hwnd(&PANEL)), id as i32).unwrap_or_default();
        if !control.is_invalid() {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(control), None, false);
        }
    }
}

/// Progress (0..=1) of a running switch animation, if any.
pub(crate) fn switch_animation_progress(control: HWND) -> Option<f32> {
    let flights = crate::runtime::lock(&SWITCH_FLIGHTS);
    let flight = flights.iter().find(|f| f.control.get() == control)?;
    let elapsed = flight.started.elapsed().as_millis() as f32;
    let t = (elapsed / SWITCH_ANIM_MS as f32).clamp(0.0, 1.0);
    // Ease-out: fast start, soft landing. Few frames with a coarse system
    // timer still read as a glide instead of steps.
    let eased = 1.0 - (1.0 - t) * (1.0 - t);
    // The paint state (state.active) is already the DESTINATION. The thumb
    // position passed to draw_switch is measured from the OFF end, so a
    // flight toward on sweeps 0->1 while a flight toward off sweeps 1->0.
    // Without the direction term a to-off flight would draw at the
    // destination and visibly snap back mid-run.
    Some(if flight.to_now { eased } else { 1.0 - eased })
}

/// Arms a thumb flight for the control (no-op when animations are off or
/// the state did not change). The panel timer advances and retires runs
/// for every window's switches.
pub(crate) fn start_switch_animation(control: HWND, from: bool, to: bool) {
    if from == to || !popups::client_area_animations() {
        return;
    }
    let mut flights = crate::runtime::lock(&SWITCH_FLIGHTS);
    flights.retain(|f| f.control.get() != control);
    flights.push(SwitchFlight {
        to_now: to,
        started: std::time::Instant::now(),
        control: SendHwnd(control.0 as usize),
    });
    unsafe {
        let _ = SetTimer(
            Some(hwnd(&PANEL)),
            SWITCH_ANIM_TIMER,
            SWITCH_ANIM_TICK as u32,
            None,
        );
    }
}

/// Arms the flights for a toggle and releases the click's refresh gate when
/// none runs (animations disabled, or the toggle never changed state), so
/// suppression cannot outlive the click handler.
fn arm_switch_flights(flights: &[(usize, bool)]) {
    for &(id, from) in flights {
        let control = unsafe { GetDlgItem(Some(hwnd(&PANEL)), id as i32) }.unwrap_or_default();
        if !control.is_invalid() {
            start_switch_animation(control, from, toggle_value(id));
        }
    }
    if crate::runtime::lock(&SWITCH_FLIGHTS).is_empty() {
        crate::tooltips::set_suppressed(false);
    }
}

/// Advances in-flight switch animations; returns true while any remain.
fn tick_switch_animations() -> bool {
    let running = {
        let flights = crate::runtime::lock(&SWITCH_FLIGHTS);
        !flights.is_empty()
    };
    if running {
        crate::tooltips::set_suppressed(true);
    }
    let mut flights = crate::runtime::lock(&SWITCH_FLIGHTS);
    flights.retain(|flight| {
        let done = flight.started.elapsed().as_millis() >= SWITCH_ANIM_MS as u128;
        if !done {
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(
                    Some(flight.control.get()),
                    None,
                    false,
                );
            }
        }
        !done
    });
    let still = !flights.is_empty();
    if !still {
        crate::tooltips::set_suppressed(false);
    }
    still
}

/// Semantic on/off state for the owner-drawn toggles (Go p.toggles).
fn toggle_value(id: usize) -> bool {
    match id {
        IDC_NOSLEEP => cfg_map(|c| c.nosleep_enabled),
        IDC_IDLE => cfg_map(|c| c.idle_enabled),
        IDC_AUTOMATION => cfg_map(|c| c.automation_enabled),
        IDC_THEME_ENABLE => cfg_map(|c| c.theme_switch_enabled),
        IDC_SCREEN_ENABLE => cfg_map(|c| c.lock_keys_enabled),
        _ => false,
    }
}

/// WM_DRAWITEM dispatcher for the panel (Go drawItemBuffered).
fn draw_panel_item(item: &nativeform::DrawItem) {
    // Buffered blit first (Go drawItemBuffered); fall back to direct paint.
    unsafe {
        if crate::nativeform::draw_buffered(item.dc, &item.bounds, |dc, bounds| {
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
            crate::paint::fill_rect(dc, bounds, p.surface);
            crate::paint::draw_label(dc, bounds, panel_font_meta(), &label, p.muted, false, 0, 0);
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
    let mut measured = *bounds;
    unsafe {
        gdi::SetTextColor(dc, COLORREF(color));
        gdi::SetBkMode(dc, gdi::TRANSPARENT);
        let old = gdi::SelectObject(dc, gdi::HGDIOBJ(font.0));
        let _ = gdi::DrawTextW(
            dc,
            &mut text,
            &mut measured,
            gdi::DT_LEFT | gdi::DT_VCENTER | gdi::DT_SINGLELINE | gdi::DT_CALCRECT,
        );
        let mut text_bounds = *bounds;
        if !high_contrast && !text.is_empty() {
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
            gdi::DT_LEFT | gdi::DT_VCENTER | gdi::DT_SINGLELINE | gdi::DT_END_ELLIPSIS,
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

unsafe extern "system" fn panel_proc(
    hwnd_: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded_proc("panel", hwnd_, msg, wparam, lparam, move || unsafe {
        match msg {
            WM_PANEL_NEW_TASK => {
                automation_ui::show_template(wparam.0);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd_, SW_HIDE);
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_SHOWWINDOW if wparam.0 == 0 => {
                // Every hide path (close, Esc, tray toggle) lands here; a
                // tracked focus tip would otherwise stay afloat on the
                // desktop above a hidden panel, and a flight cut by hiding
                // must not leave tooltip text refreshes suppressed.
                crate::tooltips::hide_focus_tip();
                crate::tooltips::set_suppressed(false);
                // Only drop flights belonging to the panel itself so child
                // windows' switch animations sharing this timer keep running.
                let empty = {
                    let mut flights = crate::runtime::lock(&SWITCH_FLIGHTS);
                    flights.retain(|f| {
                        windows::Win32::UI::WindowsAndMessaging::GetParent(f.control.get())
                            != Ok(hwnd_)
                    });
                    flights.is_empty()
                };
                if empty {
                    let _ = KillTimer(Some(hwnd_), SWITCH_ANIM_TIMER);
                }
                DefWindowProcW(hwnd_, msg, wparam, lparam)
            }
            WM_FOCUSTIP_DISMISS => {
                // Focus-tip dismissals must run in a plain dispatch: sent
                // from inside ShowWindow/DestroyWindow handling they poison
                // the tooltip control and no tip ever hides again.
                let control = HWND(lparam.0 as *mut _);
                if crate::tooltips::focus_tip_active(control) {
                    crate::tooltips::set_focus_tip(control, false);
                }
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_NCDESTROY => {
                crate::tooltips::on_panel_destroyed();
                DefWindowProcW(hwnd_, msg, wparam, lparam)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE => {
                // Blank-area moves are mouse input too: keyboard focus tips
                // yield to the pointer wherever it lands.
                crate::tooltips::yield_focus_tip(hwnd_);
                DefWindowProcW(hwnd_, msg, wparam, lparam)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN
                if wparam.0 as u16 == windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE.0 =>
            {
                let _ = ShowWindow(hwnd_, SW_HIDE);
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_SETCURSOR => {
                // Link-styled controls advertise clickability with the hand
                // cursor; children forward WM_SETCURSOR here.
                let child = HWND(wparam.0 as *mut core::ffi::c_void);
                let id = GetDlgCtrlID(child);
                if id != 0
                    && is_link_id(id.unsigned_abs() as usize)
                    && let Ok(hand) = LoadCursorW(None, IDC_HAND)
                {
                    let _ = SetCursor(Some(hand));
                    LRESULT(1)
                } else {
                    DefWindowProcW(hwnd_, msg, wparam, lparam)
                }
            }
            WM_COMMAND => {
                let code = wparam.0 & 0xFFFF;
                if matches!(code, IDC_NOSLEEP | IDC_IDLE | IDC_AUTOMATION) {
                    let before = toggle_value(code);
                    let twin = match code {
                        IDC_NOSLEEP => Some(IDC_IDLE),
                        IDC_IDLE => Some(IDC_NOSLEEP),
                        _ => None,
                    };
                    let twin_before = twin.map(toggle_value);
                    // Gate before the toggle: on_toggle refreshes
                    // synchronously and would push the new state line into
                    // a tooltip that is still on screen under the cursor.
                    crate::tooltips::set_suppressed(true);
                    on_toggle(code);
                    let mut flights = vec![(code, before)];
                    if let (Some(twin_id), Some(before)) = (twin, twin_before) {
                        flights.push((twin_id, before));
                    }
                    arm_switch_flights(&flights);
                    // Owner-drawn toggles need a repaint after the state
                    // flip; the mutual-exclusion twin flips too.
                    invalidate_control(code);
                    if let Some(twin_id) = twin {
                        invalidate_control(twin_id);
                    }
                } else if matches!(
                    code,
                    IDC_NOSLEEP_TIMED_30M | IDC_NOSLEEP_TIMED_1H | IDC_NOSLEEP_TIMED_2H
                ) {
                    // Clicking the armed preset again cancels the overlay —
                    // the same affordance the header cancel link offers.
                    if TIMED_ARMED_CHIP.load(Ordering::SeqCst) == code {
                        clear_timed_nosleep();
                    } else {
                        let seconds = match code {
                            IDC_NOSLEEP_TIMED_30M => 30 * 60,
                            IDC_NOSLEEP_TIMED_1H => 60 * 60,
                            _ => 2 * 60 * 60,
                        };
                        set_timed_nosleep(seconds, false);
                        // Repaint both ends of the swap: the newly armed chip
                        // gains the outline, the previous one must lose it.
                        let previous = TIMED_ARMED_CHIP.swap(code, Ordering::SeqCst);
                        if previous != code {
                            invalidate_control(previous);
                        }
                        invalidate_control(code);
                    }
                } else if code == IDC_NOSLEEP_TIMED_CANCEL {
                    clear_timed_nosleep();
                } else if code == IDC_AUTOMATION_NEW {
                    let button =
                        GetDlgItem(Some(hwnd_), IDC_AUTOMATION_NEW as i32).unwrap_or_default();
                    if ((wparam.0 >> 16) & 0xFFFF) == 1 {
                        // CBN_SELCHANGE
                        if let Ok(index) = choice::value(button).parse::<usize>() {
                            // Let the flyout finish tearing down before changing modal owners.
                            let _ = PostMessageW(
                                Some(hwnd_),
                                WM_PANEL_NEW_TASK,
                                WPARAM(index),
                                LPARAM(0),
                            );
                        }
                    } else {
                        automation_ui::show_template_menu(button, hwnd_, IDC_AUTOMATION_NEW);
                    }
                } else if code == IDC_MANAGE_BUTTON {
                    automation_ui::show();
                } else if code == IDC_CTX_BUTTON {
                    ctx_ui::show();
                } else if code == IDC_SETTINGS_BUTTON {
                    settings_ui::show();
                } else if code == IDC_APPEARANCE {
                    settings_ui::show_appearance();
                } else if code == IDC_SCREEN_ENABLE {
                    let before = toggle_value(code);
                    if !before
                        && !cfg_map(|c| {
                            c.lock_keys_caps_enabled
                                || c.lock_keys_num_enabled
                                || c.lock_keys_scroll_enabled
                        })
                    {
                        settings_ui::configure_notification_keys();
                        return LRESULT(0);
                    }
                    if let Err(error) = edit_config(|config| config.lock_keys_enabled = !before) {
                        warn_dialog("", &error);
                    } else {
                        start_switch_animation(
                            GetDlgItem(Some(hwnd_), code as i32).unwrap_or_default(),
                            before,
                            !before,
                        );
                    }
                    refresh_status();
                } else if code == IDC_THEME_ENABLE {
                    let before = toggle_value(code);
                    crate::tooltips::set_suppressed(true);
                    theme_engine::toggle_enabled();
                    arm_switch_flights(&[(code, before)]);
                    refresh_checkboxes();
                    refresh_status();
                    invalidate_control(IDC_THEME_ENABLE);
                } else if code == IDC_THEME_SWITCH {
                    theme_engine::manual_switch();
                } else if code == IDC_THEME_REPAIR {
                    theme_engine::repair();
                    // Surface the "repairing…" state right away: the DWM
                    // round plus its broadcasts take seconds to finish.
                    refresh_status();
                } else if matches!(
                    code,
                    IDC_THEME_SNOOZE_30M | IDC_THEME_SNOOZE_1H | IDC_THEME_SNOOZE_MORNING
                ) {
                    if !cfg_map(|c| c.theme_switch_enabled) {
                        return LRESULT(0);
                    }
                    // Clicking the armed snooze again cancels it, mirroring
                    // the header cancel link.
                    if SNOOZE_ARMED_CHIP.load(Ordering::SeqCst) == code {
                        theme_engine::snooze_cancel();
                    } else {
                        match code {
                            IDC_THEME_SNOOZE_30M => theme_engine::snooze(30),
                            IDC_THEME_SNOOZE_1H => theme_engine::snooze(60),
                            _ => theme_engine::snooze_until_morning(),
                        }
                        let previous = SNOOZE_ARMED_CHIP.swap(code, Ordering::SeqCst);
                        if previous != code {
                            invalidate_control(previous);
                        }
                        invalidate_control(code);
                    }
                    refresh_status();
                } else if code == IDC_THEME_SNOOZE_CANCEL {
                    theme_engine::snooze_cancel();
                    refresh_status();
                } else if code == IDC_UPDATE_BUTTON {
                    update_prompt_and_begin();
                } else if code == IDC_UPDATE_NOTES_LINK {
                    open_update_notes();
                } else if code == IDC_EXIT_BUTTON {
                    log_line("exit via panel button");
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_DRAWITEM => {
                if let Some(item) = nativeform::draw_item(lparam) {
                    draw_panel_item(&item);
                    LRESULT(1)
                } else {
                    DefWindowProcW(hwnd_, msg, wparam, lparam)
                }
            }
            windows::Win32::UI::WindowsAndMessaging::WM_NCHITTEST => {
                // Blank client areas drag the window (HTCAPTION gives the
                // system's move + snap for free). Latched probe (see
                // nativeform::blank_drag_hit): statics and switch-row
                // blanks fall through and drag, interactive controls keep
                // native hit-testing, and the internal WindowFromPoint
                // probe cannot recurse into this handler.
                crate::nativeform::blank_drag_hit(hwnd_, msg, wparam, lparam)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_NCRBUTTONUP => {
                // The panel carries WS_SYSMENU, so a right-click on a blank
                // drag area would open the system menu — blanks never had a
                // right-click action before and must not grow one now.
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == PANEL_TIMER => {
                tooltips::reconcile_focus_tip();
                refresh_status();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == SWITCH_ANIM_TIMER => {
                // A flight paints each tick through WM_DRAWITEM; when the
                // last one lands, kill the timer.
                if !tick_switch_animations() {
                    let _ = KillTimer(Some(hwnd_), SWITCH_ANIM_TIMER);
                }
                LRESULT(0)
            }
            #[cfg(feature = "devtools")]
            WM_TIMER if wparam.0 == devtools::CAPTURE_TIMER => {
                devtools::handle_capture_timer();
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_ERASEBKGND => {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
                let mut client = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd_, &mut client);
                let _ = windows::Win32::Graphics::Gdi::FillRect(hdc, &client, theme::bg_brush());
                LRESULT(1)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_CTLCOLORSTATIC
            | windows::Win32::UI::WindowsAndMessaging::WM_CTLCOLORBTN
            | windows::Win32::UI::WindowsAndMessaging::WM_CTLCOLOREDIT
            | windows::Win32::UI::WindowsAndMessaging::WM_CTLCOLORLISTBOX => {
                paint_static(wparam, lparam);
                LRESULT(theme::bg_brush().0 as isize)
            }

            WM_DESTROY => {
                // UI reconstruction is not application shutdown.
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd_, msg, wparam, lparam),
        }
    })
}

/// Uniform static backgrounds: primary text for section headers and the
/// warning body, subtle color for summary lines.
pub(crate) unsafe fn paint_static(wparam: WPARAM, lparam: LPARAM) {
    use windows::Win32::Graphics::Gdi::{SetBkColor, SetTextColor};
    unsafe {
        let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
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

fn pre_translate_dialog(msg: &windows::Win32::UI::WindowsAndMessaging::MSG) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled};
    use windows::Win32::UI::WindowsAndMessaging::*;
    if msg.message != WM_KEYDOWN || !choice::open_popup().is_invalid() {
        return false;
    }
    unsafe {
        let root = GetAncestor(msg.hwnd, GA_ROOT);
        if root.is_invalid() {
            return false;
        }
        if ctx_ui::handle_key(root, msg.wParam.0) || automation_ui::handle_key(root, msg.wParam.0) {
            return true;
        }
        let default = ctx_ui::default_button(root)
            .or_else(|| automation_ui::default_button(root))
            .or_else(|| {
                (root
                    == crate::kit::registry::hwnd_of(crate::kit::registry::Kind::Settings)
                        .unwrap_or_default())
                .then(settings_ui::default_button)
            })
            .or_else(|| {
                (root == warning::hwnd_of_warning())
                    .then(|| GetDlgItem(Some(root), warning::IDC_WARN_CANCEL as i32).ok())
                    .flatten()
            });
        if default.is_none() && root != hwnd(&PANEL) {
            return false;
        }
        match msg.wParam.0 {
            0x09 => {
                nativeform::keyboard_navigation();
                let handled = IsDialogMessageW(root, msg).as_bool();
                viewport::reveal_control(root, GetFocus());
                handled
            }
            0x1b => {
                SendMessageW(root, WM_CLOSE, None, None);
                true
            }
            0x0d => {
                let focus = GetFocus();
                let mut class = [0u16; 32];
                let len = GetClassNameW(focus, &mut class);
                let is_button = String::from_utf16_lossy(&class[..len.max(0) as usize])
                    .eq_ignore_ascii_case("BUTTON");
                // Switch rows are BUTTONs whose only hit area is the pill
                // column; BM_CLICK synthesizes its press at (0, 0), which
                // lands in the drag region and never toggles (it can start
                // a caption drag instead). Route those to the default
                // button so Enter still means "confirm".
                let is_switch_row = is_button && nativeform::hover_column(focus) > 0;
                let button = if is_button && !is_switch_row {
                    Some(focus)
                } else {
                    default
                };
                if let Some(button) = button
                    && IsWindowEnabled(button).as_bool()
                {
                    SendMessageW(button, BM_CLICK, None, None);
                }
                true
            }
            _ => automation_ui::weekday_key(root, msg.wParam.0),
        }
    }
}

static CLASSES_REGISTERED: AtomicBool = AtomicBool::new(false);

/// Creates the application windows; DPI changes preserve these handles.
fn create_windows() {
    // Test/devtools callers build the UI without main()'s startup: give
    // config commits a real temp path so save paths succeed silently
    // instead of popping a blocking "configuration path unavailable"
    // dialog (which stalled test children until someone clicked OK).
    if runtime::config_path().is_none() {
        let path = std::env::temp_dir().join(format!("idletrigger-ui-{}.toml", std::process::id()));
        runtime::ensure_config_path(path);
    }
    unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        if !CLASSES_REGISTERED.swap(true, Ordering::SeqCst) {
            register_class(instance, w!("IdleTriggerHiddenWindow"), hidden_proc);
            register_class(instance, w!("IdleTriggerPanel"), panel_proc);
            register_class_with_style(
                instance,
                w!("IdleTriggerIdleWarning"),
                warning::warning_proc,
                windows::Win32::UI::WindowsAndMessaging::CS_DROPSHADOW,
            );
        }

        if hwnd(&HIDDEN).is_invalid() {
            let hidden = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("IdleTriggerHiddenWindow"),
                w!("IdleTriggerHidden"),
                WINDOW_STYLE(WS_OVERLAPPED.0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .expect("hidden window");
            HIDDEN.store(hidden.0 as isize, Ordering::SeqCst);
            // Lock-key polling lives here on the UI thread; Go used a 50ms
            // timer on the notification window itself.
            let _ = SetTimer(Some(hidden), LOCK_POLL_TIMER, 50, None);
            // Session notifications feed the lock pause and the lock/unlock
            // triggers. The session starts unlocked (auto-start runs at
            // logon); events keep the flag current from here on.
            if windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(
                hidden,
                windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
            )
            .is_err()
            {
                // Without the subscription the lock pause and the lock/unlock
                // triggers silently never fire; leave a trace for support.
                log_line("WTSRegisterSessionNotification failed; lock triggers disabled");
            }
        }

        // Floating-panel shell copied from Go: a topmost popup with a slim
        // caption owned by the tray's hidden window, created on the cursor's
        // monitor so per-monitor DPI is correct before the first layout.
        let panel_style = WINDOW_STYLE(
            (WS_POPUP.0 | windows::Win32::UI::WindowsAndMessaging::WS_CAPTION.0 | WS_SYSMENU.0)
                | windows::Win32::UI::WindowsAndMessaging::WS_CLIPCHILDREN.0,
        );
        let panel_ex_style = WINDOW_EX_STYLE(WS_EX_TOPMOST.0);
        let (create_x, create_y) = cursor_work_area()
            .map(|work| (work.right - 1, work.bottom - 1))
            .unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
        let title: Vec<u16> = panel_title_text().encode_utf16().chain([0]).collect();
        let panel = CreateWindowExW(
            panel_ex_style,
            w!("IdleTriggerPanel"),
            PCWSTR(title.as_ptr()),
            panel_style,
            create_x,
            create_y,
            1,
            1,
            Some(hwnd(&HIDDEN)),
            None,
            Some(instance.into()),
            None,
        )
        .expect("panel window");
        PANEL.store(panel.0 as isize, Ordering::SeqCst);
        dpi::install(panel);
        // Per-monitor DPI beats the system-wide guess now that the window
        // exists on its destination monitor.
        let window_dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(panel);
        if window_dpi > 0 {
            DPI_SCALE.store(window_dpi as i32, Ordering::SeqCst);
        }
        let _dpi = dpi::Scope::window(panel);
        let font = make_font(14, 400);
        let subtitle_font = make_font(12, 600);
        // Created compact: sync_update_row grows the panel on demand by
        // comparing the live client height with the phase's demand.
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: scale(PANEL_CLIENT_WIDTH),
            bottom: scale(PANEL_CLIENT_HEIGHT),
        };
        let _ = AdjustWindowRectEx(&mut frame, panel_style, false, panel_ex_style);
        let panel_w = frame.right - frame.left;
        let panel_h = frame.bottom - frame.top;
        // Two-step commit: position first, show later (Go behavior).
        let (x, y) = cursor_work_area()
            .map(|work| panel_origin(work, panel_w, panel_h))
            .unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            panel,
            Some(windows::Win32::Foundation::HWND::default()),
            x,
            y,
            panel_w,
            panel_h,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
        );
        let _ = SetTimer(Some(panel), PANEL_TIMER, 1000, None);
        theme::apply_to_window(panel);
        set_window_icons(panel, instance);

        // Vertical flow: one rounded card per feature section (Win11
        // settings grouping) with its title OUTSIDE the card — the title's
        // left edge and the links' right edge ride the card's border axes.
        // The card static is created before its rows so the rows stay above
        // it; statics are click-transparent either way.
        let card_w = PANEL_CLIENT_WIDTH - 2 * PAD; // 462
        let row_x = PAD + CARD_PAD_X;
        let row_width = card_w - 2 * CARD_PAD_X; // 438
        let mut y = PAD;
        let card_height = |rows: i32| 2 * CARD_PAD_Y + rows;
        let make_card = |id: usize, top: i32, height: i32| {
            owner_static(
                &ControlSpec {
                    parent: panel,
                    label: String::new(),
                    x: scale(PAD),
                    y: scale(top),
                    width: scale(card_w),
                    id,
                    font,
                },
                scale(height),
            )
        };

        // ---- 电源管理 ----
        section_header(
            panel,
            &t("menu_power_management"),
            y,
            STATIC_SECTION_BASE,
            subtitle_font,
        );
        HEADER_LINK_ROWS[0].store(y as isize, Ordering::SeqCst);
        // Section actions share the outside title line, right-aligned to
        // the card's right border (the standard "header + action" pattern);
        // the timed cancel link occupies a fixed slot that stays hidden
        // until something is armed.
        let timed_cancel = owner_button(
            &ControlSpec {
                parent: panel,
                label: t("menu_nosleep_timed_cancel"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_NOSLEEP_TIMED_CANCEL,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        BTN_NOSLEEP_TIMED_CANCEL.store(timed_cancel.0 as isize, Ordering::SeqCst);
        if timed_nosleep_state().is_none() {
            let _ = ShowWindow(timed_cancel, SW_HIDE);
        }
        y += SECTION_H + TITLE_GAP;
        make_card(
            IDC_CARD_BASE,
            y,
            card_height(BUTTON_H + LABEL_GAP + CHIP_H + LABEL_GAP + SUBTITLE_H),
        );
        let mut row = y + CARD_PAD_Y;
        // Two label+switch groups share the row: Stay Awake and Idle
        // Monitoring are mutually exclusive in the saved config (on_toggle
        // forces the other off), so enabling one visibly flips the other
        // switch off — the same live-feedback pattern the status line
        // explains.
        let half_w = (row_width - GAP) / 2; // 215
        let label_w = half_w - SWITCH_HIT_W - GAP; // 147
        for (index, (label_id, switch_id, key)) in [
            (IDC_ROW_LABEL_BASE + 2, IDC_NOSLEEP, "power_nosleep"),
            (IDC_ROW_LABEL_BASE + 3, IDC_IDLE, "power_idle"),
        ]
        .into_iter()
        .enumerate()
        {
            let group_x = row_x + index as i32 * (half_w + GAP);
            owner_static(
                &ControlSpec {
                    parent: panel,
                    label: t(key),
                    x: scale(group_x),
                    y: scale(row),
                    width: scale(label_w),
                    id: label_id,
                    font,
                },
                scale(BUTTON_H),
            );
            // The switch's window text is its accessible name.
            let switch = owner_button(
                &ControlSpec {
                    parent: panel,
                    label: t(key),
                    x: scale(group_x + label_w + GAP),
                    y: scale(row),
                    width: scale(SWITCH_HIT_W),
                    id: switch_id,
                    font,
                },
                scale(BUTTON_H),
            );
            match switch_id {
                IDC_NOSLEEP => CHK_NOSLEEP.store(switch.0 as isize, Ordering::SeqCst),
                _ => CHK_IDLE.store(switch.0 as isize, Ordering::SeqCst),
            }
        }
        row += BUTTON_H + LABEL_GAP;
        // Timed stay-awake preset chips: one click arms the runtime overlay
        // (set_timed_nosleep) without touching the saved switches. The strip
        // splits the full row so its right edge aligns with the segments
        // above.
        for (index, (id, key)) in [
            (IDC_NOSLEEP_TIMED_30M, "chip_timed_30m"),
            (IDC_NOSLEEP_TIMED_1H, "chip_timed_1h"),
            (IDC_NOSLEEP_TIMED_2H, "chip_timed_2h"),
        ]
        .into_iter()
        .enumerate()
        {
            let (slot_x, slot_w) = row_slot(row_width, 3, index as i32);
            owner_button(
                &ControlSpec {
                    parent: panel,
                    label: t(key),
                    x: scale(row_x + slot_x),
                    y: scale(row),
                    width: scale(slot_w),
                    id,
                    font,
                },
                scale(CHIP_H),
            );
        }
        row += CHIP_H + LABEL_GAP;
        let power_summary = owner_static(
            &ControlSpec {
                parent: panel,
                label: String::new(),
                x: scale(row_x),
                y: scale(row),
                width: scale(row_width),
                id: IDC_POWER_SUMMARY,
                font: panel_font_status(),
            },
            scale(SUBTITLE_H),
        );
        LBL_POWER_SUMMARY.store(power_summary.0 as isize, Ordering::SeqCst);
        y += card_height(BUTTON_H + LABEL_GAP + CHIP_H + LABEL_GAP + SUBTITLE_H) + CARD_GAP;

        // ---- 自动任务 ----
        section_header(
            panel,
            &t("menu_automation_section"),
            y,
            STATIC_SECTION_BASE + 1,
            subtitle_font,
        );
        HEADER_LINK_ROWS[1].store(y as isize, Ordering::SeqCst);
        owner_button(
            &ControlSpec {
                parent: panel,
                label: t("panel_new_task_link"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_AUTOMATION_NEW,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        owner_button(
            &ControlSpec {
                parent: panel,
                label: t("panel_manage_link"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_MANAGE_BUTTON,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        y += SECTION_H + TITLE_GAP;
        make_card(
            IDC_CARD_BASE + 1,
            y,
            card_height(BUTTON_H + LABEL_GAP + SUBTITLE_H),
        );
        let mut row = y + CARD_PAD_Y;
        // Label-left row with a right-aligned pill switch.
        owner_static(
            &ControlSpec {
                parent: panel,
                label: t("automation_master"),
                x: scale(row_x),
                y: scale(row),
                width: scale(row_width - SWITCH_HIT_W - GAP),
                id: IDC_ROW_LABEL_BASE,
                font,
            },
            scale(BUTTON_H),
        );
        // The switch's window text is its accessible name; draw_switch
        // paints geometry only, so the label costs nothing visually.
        let chk_automation = owner_button(
            &ControlSpec {
                parent: panel,
                label: t("automation_master"),
                x: scale(row_x + row_width - SWITCH_HIT_W),
                y: scale(row),
                width: scale(SWITCH_HIT_W),
                id: IDC_AUTOMATION,
                font,
            },
            scale(BUTTON_H),
        );
        CHK_AUTOMATION.store(chk_automation.0 as isize, Ordering::SeqCst);
        row += BUTTON_H + LABEL_GAP;
        let automation_summary = owner_static(
            &ControlSpec {
                parent: panel,
                label: String::new(),
                x: scale(row_x),
                y: scale(row),
                width: scale(row_width),
                id: IDC_AUTOMATION_SUMMARY,
                font: panel_font_status(),
            },
            scale(SUBTITLE_H),
        );
        LBL_AUTOMATION_SUMMARY.store(automation_summary.0 as isize, Ordering::SeqCst);
        y += card_height(BUTTON_H + LABEL_GAP + SUBTITLE_H) + CARD_GAP;

        // ---- 昼夜模式 ----
        section_header(
            panel,
            &t("menu_theme_switch"),
            y,
            STATIC_SECTION_BASE + 2,
            subtitle_font,
        );
        HEADER_LINK_ROWS[2].store(y as isize, Ordering::SeqCst);
        owner_button(
            &ControlSpec {
                parent: panel,
                label: t("panel_appearance_link"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_APPEARANCE,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        let snooze_cancel = owner_button(
            &ControlSpec {
                parent: panel,
                label: t("menu_theme_snooze_cancel"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_THEME_SNOOZE_CANCEL,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        BTN_THEME_SNOOZE_CANCEL.store(snooze_cancel.0 as isize, Ordering::SeqCst);
        if theme_engine::snooze_deadline().is_none() {
            let _ = ShowWindow(snooze_cancel, SW_HIDE);
        }
        owner_button(
            &ControlSpec {
                parent: panel,
                label: t("panel_repair_link"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_THEME_REPAIR,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        y += SECTION_H + TITLE_GAP;
        make_card(
            IDC_CARD_BASE + 2,
            y,
            card_height(BUTTON_H + LABEL_GAP + CHIP_H + LABEL_GAP + SUBTITLE_H),
        );
        let mut row = y + CARD_PAD_Y;
        // Label-left row with a right-aligned pill switch.
        owner_static(
            &ControlSpec {
                parent: panel,
                label: t("menu_theme_enable"),
                x: scale(row_x),
                y: scale(row),
                width: scale(row_width - SWITCH_HIT_W - GAP),
                id: IDC_ROW_LABEL_BASE + 1,
                font,
            },
            scale(BUTTON_H),
        );
        owner_button(
            &ControlSpec {
                parent: panel,
                label: t("menu_theme_enable"),
                x: scale(row_x + row_width - SWITCH_HIT_W),
                y: scale(row),
                width: scale(SWITCH_HIT_W),
                id: IDC_THEME_ENABLE,
                font,
            },
            scale(BUTTON_H),
        );
        row += BUTTON_H + LABEL_GAP;
        // The instant switch-now action shares the snooze strip; its
        // link-colored ink sets "acts immediately" apart from the deferred
        // snoozes beside it.
        for (index, (id, label)) in [
            (IDC_THEME_SWITCH, theme_switch_chip_label()),
            (IDC_THEME_SNOOZE_30M, t("chip_snooze_30m")),
            (IDC_THEME_SNOOZE_1H, t("chip_snooze_1h")),
            (IDC_THEME_SNOOZE_MORNING, t("chip_snooze_morning")),
        ]
        .into_iter()
        .enumerate()
        {
            let (slot_x, slot_w) = row_slot(row_width, 4, index as i32);
            owner_button(
                &ControlSpec {
                    parent: panel,
                    label,
                    x: scale(row_x + slot_x),
                    y: scale(row),
                    width: scale(slot_w),
                    id,
                    font,
                },
                scale(CHIP_H),
            );
        }
        row += CHIP_H + LABEL_GAP;
        let theme_schedule = owner_static(
            &ControlSpec {
                parent: panel,
                label: String::new(),
                x: scale(row_x),
                y: scale(row),
                width: scale(row_width),
                id: IDC_THEME_SCHEDULE,
                font: panel_font_status(),
            },
            scale(SUBTITLE_H),
        );
        LBL_THEME_SCHEDULE.store(theme_schedule.0 as isize, Ordering::SeqCst);
        y += card_height(BUTTON_H + LABEL_GAP + CHIP_H + LABEL_GAP + SUBTITLE_H) + CARD_GAP;

        // ---- 其他功能 / More (footer card) ----
        // The footer entries ride their own section card: the card face
        // groups them (a bare link row floated without structure beside the
        // transient update row), while links keep the row light. The exit
        // link stays the one danger-inked entry.
        section_header(
            panel,
            &t("panel_other_section"),
            y,
            STATIC_SECTION_BASE + 3,
            subtitle_font,
        );
        y += SECTION_H + TITLE_GAP;
        let footer_card_h = BUTTON_H + LABEL_GAP + CHIP_H + 2 * CARD_PAD_Y;
        make_card(IDC_CARD_BASE + 3, y, footer_card_h);
        let screen_y = y + CARD_PAD_Y;
        owner_static(
            &ControlSpec {
                parent: panel,
                label: t("settings_lock_keys"),
                x: scale(row_x),
                y: scale(screen_y),
                width: scale(row_width - SWITCH_HIT_W - GAP),
                id: IDC_ROW_LABEL_BASE + 4,
                font,
            },
            scale(BUTTON_H),
        );
        owner_button(
            &ControlSpec {
                parent: panel,
                label: t("settings_lock_keys"),
                x: scale(row_x + row_width - SWITCH_HIT_W),
                y: scale(screen_y),
                width: scale(SWITCH_HIT_W),
                id: IDC_SCREEN_ENABLE,
                font,
            },
            scale(BUTTON_H),
        );
        FOOTER_LINK_Y.store(
            (y + CARD_PAD_Y + BUTTON_H + LABEL_GAP) as isize,
            Ordering::SeqCst,
        );
        for (id, key) in FOOTER_LINKS {
            owner_button(
                &ControlSpec {
                    parent: panel,
                    label: t(key),
                    x: 0,
                    y: 0,
                    width: scale(4),
                    id,
                    font,
                },
                scale(CHIP_H),
            );
        }
        // Four-part form (v2.5.0.37): the trailing number is the local
        // compile counter from build.rs — dev iterations get distinguishable
        // builds without touching the crate version.
        let version_label = if APP_VERSION.is_empty() || APP_VERSION == "dev" {
            String::new()
        } else if APP_ARCH.is_empty() {
            format!("v{APP_VERSION}{}", build_suffix())
        } else {
            format!("v{APP_VERSION}{} ({APP_ARCH})", build_suffix())
        };
        if !version_label.is_empty() {
            mk_footer_version(
                panel,
                &version_label,
                panel_font_meta(),
                y + (footer_card_h - SUBTITLE_H) / 2,
            );
        }

        // On-demand update row below the footer buttons: two header-grammar
        // text links — the action (更新到 vX) centered in the left grid slot,
        // the release-notes link centered in the middle slot. Created hidden;
        // positioned while hidden and shown only afterwards by
        // refresh_update_button (never show an owner-draw control at its stub
        // geometry — see the crash note there).
        let update_link = owner_button(
            &ControlSpec {
                parent: panel,
                label: String::new(),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_UPDATE_BUTTON,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        let _ = ShowWindow(update_link, SW_HIDE);
        let notes_link = owner_button(
            &ControlSpec {
                parent: panel,
                label: t("panel_update_notes"),
                x: 0,
                y: 0,
                width: scale(4),
                id: IDC_UPDATE_NOTES_LINK,
                font: subtitle_font,
            },
            scale(LINK_BOX_H),
        );
        let _ = ShowWindow(notes_link, SW_HIDE);

        // Header links get their exact-fit geometry from the labels.
        layout_header_links(panel);
        layout_footer_links(panel);

        // Tooltips for every panel control (Go tooltips.go parity).
        tooltips::create_for_panel(panel);
        viewport::fit(panel);
        // Control visual styles follow the active light/dark mode from the
        // start (Go ApplyControl at creation).
        theme::retheme_children(panel);
        // Paint the full frame once before the window is ever shown so dark
        // mode never flashes a blank frame (Go first-frame presenter). Each
        // child gets its own synchronous paint too — owner-draw children
        // otherwise blit the default (light) class surface on first show.
        unsafe extern "system" fn paint_child(hwnd: HWND, _: LPARAM) -> windows::core::BOOL {
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
            }
            windows::core::BOOL(1)
        }
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumChildWindows(
            Some(panel),
            Some(paint_child),
            LPARAM(0),
        );
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(panel);

        warning::ensure_created(font);
        popups::create();
        popups::lock_create();
    }
}

fn register_class(
    instance: windows::Win32::Foundation::HMODULE,
    name: PCWSTR,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) {
    register_class_with_style(
        instance,
        name,
        proc,
        windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES(0),
    );
}

fn register_class_with_style(
    instance: windows::Win32::Foundation::HMODULE,
    name: PCWSTR,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    style: windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES,
) {
    unsafe {
        // winresource embeds the app icon as the first icon group; title
        // bars stay blank without a class icon.
        #[allow(clippy::manual_dangling_ptr)]
        let icon =
            LoadIconW(Some(instance.into()), PCWSTR(1usize as *const u16)).unwrap_or_else(|_| {
                LoadIconW(
                    None,
                    windows::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
                )
                .unwrap_or_default()
            });
        let wc = WNDCLASSW {
            style,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon,
            // Background is painted per-theme in WM_ERASEBKGND; the class
            // brush covers the brief pre-first-paint flash — it must be the
            // themed brush or dark mode shows one white frame at startup.
            hbrBackground: theme::bg_brush(),
            ..Default::default()
        };
        let atom = RegisterClassW(&wc);
        assert!(atom != 0, "RegisterClassW failed");
    }
}

/// Shared resource icons are cached by Windows for each theme and size.
pub fn set_window_icons(hwnd_: HWND, instance: windows::Win32::Foundation::HMODULE) {
    use windows::Win32::UI::WindowsAndMessaging::{LR_DEFAULTCOLOR, LoadImageW};
    // Go WindowIcons parity: the title bar uses the theme-specific tray icon
    // mark (resource 3 dark strokes on light captions, 4 light on dark).
    let resource: isize = if theme::is_dark() { 4 } else { 3 };
    unsafe {
        for (kind, size) in [(0usize, 16), (1, 32)] {
            if let Ok(icon) = LoadImageW(
                Some(instance.into()),
                PCWSTR(resource as *const u16),
                windows::Win32::UI::WindowsAndMessaging::IMAGE_ICON,
                scale(size),
                scale(size),
                LR_DEFAULTCOLOR | windows::Win32::UI::WindowsAndMessaging::LR_SHARED,
            ) {
                let _ = SendMessageW(
                    hwnd_,
                    0x0080, // WM_SETICON
                    Some(WPARAM(kind)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
        }
    }
}

fn cursor_work_area() -> Option<RECT> {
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
fn panel_origin(work: RECT, width: i32, height: i32) -> (i32, i32) {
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
fn position_panel_for_show(panel: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOSIZE};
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
static HEADER_LINK_ROWS: [AtomicIsize; 3] = [
    AtomicIsize::new(0),
    AtomicIsize::new(0),
    AtomicIsize::new(0),
];

/// Physical y of the footer link row (same re-fit-after-swap contract).
static FOOTER_LINK_Y: AtomicIsize = AtomicIsize::new(0);

/// Footer card row order: system actions, settings, context menu, exit.
const FOOTER_LINKS: [(usize, &str); 3] = [
    (IDC_SETTINGS_BUTTON, "settings_open"),
    (IDC_CTX_BUTTON, "panel_ctx_link"),
    (IDC_EXIT_BUTTON, "menu_exit_panel"),
];

/// Header action links wrap their text exactly (hit box == display box) and
/// align with the content right edge below; the theme's snooze cancel
/// parks in a fixed slot left of the repair link.
fn layout_header_links(panel: HWND) {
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
                SWP_NOZORDER | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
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
fn layout_footer_links(panel: HWND) {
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
                SWP_NOZORDER | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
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
                SWP_NOZORDER | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            )
        };
    }
}

/// Builds a scaled UI font from the message font family (Go makeFont).
fn make_font(size_px: i32, weight: i32) -> HFONT {
    dpi::font(size_px, weight, false)
}

// ---- Tray ----------------------------------------------------------------

/// Updates the tray tooltip with a status line capped like Go's 120 UTF-16
/// units. Only call on the UI thread. Skips the `Shell_NotifyIconW` round
/// trip when the truncated text is unchanged: this runs every second from
/// `refresh_status`.
/// Graceful degradation for the 120-unit tooltip cap: rank 0 lines never
/// drop; higher ranks drop first when the joined text overflows.
fn tray_update_tooltip(lines: &[(u8, String)]) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let utf16_len = |text: &str| text.encode_utf16().count();
    let mut text = lines
        .iter()
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    // First tier: dropping the version suffix from the first line usually
    // frees room for the last status line.
    if utf16_len(&text) > 118
        && let Some((first, rest)) = text.split_once('\n')
        && let Some((bare_name, _)) = first.split_once(" v")
    {
        let candidate = format!("{bare_name}\n{rest}");
        if utf16_len(&candidate) <= 118 {
            text = candidate;
        }
    }
    // Second tier: drop whole lines by ascending importance (highest rank
    // first, cumulatively — each round also keeps every lower rank dropped)
    // instead of hard-cutting the tail mid-word.
    if utf16_len(&text) > 118 {
        let mut drop_rank = lines.iter().filter(|(r, _)| *r > 0).map(|(r, _)| *r).max();
        while let Some(rank) = drop_rank {
            text = lines
                .iter()
                .filter(|(r, _)| *r < rank)
                .map(|(_, l)| l.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if utf16_len(&text) <= 118 {
                break;
            }
            drop_rank = lines
                .iter()
                .filter(|(r, _)| *r > 0 && *r < rank)
                .map(|(r, _)| *r)
                .max();
        }
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.len() > 118 {
        // Back off one unit when the cut would split a UTF-16 surrogate
        // pair; the ellipsis must not follow an orphaned half-character.
        let mut cut = 118;
        if (0xD800..0xDC00).contains(&wide[cut - 1]) {
            cut -= 1;
        }
        wide.truncate(cut);
        wide.extend_from_slice("…".encode_utf16().collect::<Vec<u16>>().as_slice());
    }
    let text = String::from_utf16_lossy(&wide);
    let mut last = runtime::lock(&LAST);
    if last.as_deref() == Some(text.as_str()) {
        return;
    }
    // Cache only after the modify succeeds, so a failed round trip
    // retries on the next refresh.
    if tray::set_tooltip(&text) {
        *last = Some(text);
    }
}

/// Go buildTooltip parity: title + 保持唤醒/空闲监测/主题/自动任务 lines,
/// "%s：%s" per line, joined by newlines, capped at 120 UTF-16 units.
/// Each line carries a drop rank: 0 never drops; higher ranks drop first
/// when the joined text exceeds the cap (see tray_update_tooltip).
fn build_tray_tooltip(
    effective_nosleep: bool,
    idle_running: bool,
    power: &EffectivePowerState,
) -> Vec<(u8, String)> {
    let line = |key: &str, value: String| t_args("status_line", &[&t(key), &value]);

    let mut lines = vec![(
        0u8,
        if APP_VERSION.is_empty() || APP_VERSION == "dev" {
            "IdleTrigger".to_string()
        } else {
            format!("IdleTrigger v{APP_VERSION}")
        },
    )];

    // Stay awake: effective state, paused wording under battery block. When
    // the saved switch is off and only the timed overlay is awake, the line
    // says so directly.
    let manual_on = cfg_map(|c| c.nosleep_enabled);
    let task_awake = !automation::overrides().stay_awake_sources.is_empty();
    let timed = timed_nosleep_state();
    let stay_awake = if effective_nosleep {
        if !manual_on
            && !task_awake
            && let Some((remaining, _)) = timed
        {
            t_args("status_short_timed", &[&format_remaining(remaining)])
        } else {
            t("status_short_on")
        }
    } else if power.requested && !power.awake {
        t("status_paused")
    } else {
        t("status_short_off")
    };
    lines.push((0, line("tooltip_nosleep", stay_awake)));

    // Timed override: a distinct line only when the first line doesn't
    // already carry it (manual switch or a task is the primary source).
    if effective_nosleep
        && (manual_on || task_awake)
        && let Some((remaining, _)) = timed
    {
        lines.push((
            3,
            line("tooltip_nosleep_timed", format_remaining(remaining)),
        ));
    }

    // Idle monitor: paused by stay-awake, or "Nm 动作" when running.
    if idle_running {
        let unit = if crate::i18n_is_chinese() { "分" } else { "m" };
        let action_label = t(&format!(
            "menu_action_{}",
            cfg_map(|c| c.idle_action.clone())
        ));
        lines.push((
            1,
            line(
                "tooltip_idle",
                format!("{} {unit} {action_label}", power.idle_minutes),
            ),
        ));
    } else if power.idle_requested && (effective_nosleep || power.idle_paused) {
        lines.push((1, line("tooltip_idle", t("status_paused"))));
    } else {
        lines.push((1, line("tooltip_idle", t("status_short_off"))));
    }

    // Go line order keeps 主题 before 自动任务; only the drop rank (theme
    // first to go when the cap forces a choice) is our addition.
    lines.push((4, line("tooltip_theme", theme_tooltip_value_short())));

    let enabled_count = crate::runtime::lock(&automation::RULES)
        .iter()
        .filter(|r| r.enabled)
        .count();
    if enabled_count > 0 {
        lines.push((
            2,
            line(
                "tooltip_automation",
                crate::t_args("status_automation_count", &[&enabled_count.to_string()]),
            ),
        ));
    }
    lines
}

/// Go themeTooltipValueShort: 开 + short schedule, 关, or 不支持.
fn theme_tooltip_value_short() -> String {
    let (enabled, _mode) = cfg_map(|c| (c.theme_switch_enabled, c.theme_mode.clone()));
    if !enabled {
        return t("status_short_off");
    }
    let schedule = theme_schedule_text_short();
    if schedule.is_empty() {
        return t("status_short_on");
    }
    format!("{} {}", t("status_short_on"), schedule)
}

/// Short theme schedule for the tooltip (Go formatThemeSchedule short=true):
/// 浅7:00/深19:00, 日出6:33/日落18:34, with the fixed-fallback suffix.
fn theme_schedule_text_short() -> String {
    theme_schedule_summary(true)
}

// ---- Panel behavior ------------------------------------------------------

/// Go nativeform/first_frame.go parity: keeps a newly created top-level
/// window out of the DWM composition stream (cloaked, transitions disabled)
/// until its layout and first synchronous paint are complete, so a dark
/// window never flashes the default light surface on first show.
pub struct FirstFrameGate {
    window: HWND,
    cloaked: bool,
    transitions_disabled: bool,
}

const DWMWA_TRANSITIONS_FORCED_DISABLED: u32 = 3;
const DWMWA_CLOAK: u32 = 13;
const FRAME_RECOVERY_TIMER: usize = 0x49544652;
const FRAME_RECOVERY_PROP: PCWSTR = w!("IdleTrigger.FrameRecovery");

#[cfg(test)]
thread_local! {
    static FAIL_UNCLOAK: std::cell::Cell<(isize, u32)> = const { std::cell::Cell::new((0, 0)) };
}

fn set_dwm_boolean(window: HWND, attribute: u32, enabled: bool) -> bool {
    #[cfg(test)]
    if attribute == DWMWA_CLOAK && !enabled {
        let (target, remaining) = FAIL_UNCLOAK.get();
        if target == window.0 as isize && remaining > 0 {
            FAIL_UNCLOAK.set((target, remaining - 1));
            return false;
        }
    }
    let value: u32 = if enabled { 1 } else { 0 };
    unsafe {
        windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            window,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(attribute as i32),
            &value as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
    }
}

fn clear_frame_recovery(window: HWND) {
    unsafe {
        let _ = KillTimer(Some(window), FRAME_RECOVERY_TIMER);
        let _ = windows::Win32::UI::WindowsAndMessaging::RemovePropW(window, FRAME_RECOVERY_PROP);
    }
}

fn schedule_frame_recovery(window: HWND) {
    unsafe {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::UI::WindowsAndMessaging::SetPropW;
        let _ = SetPropW(window, FRAME_RECOVERY_PROP, Some(HANDLE(window.0)));
        if SetTimer(
            Some(window),
            FRAME_RECOVERY_TIMER,
            500,
            Some(frame_recovery_proc),
        ) == 0
        {
            log_line("frame recovery timer failed; retrying on next window show");
        }
    }
}

fn recover_pending_frame(window: HWND) {
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetPropW, IsWindowVisible};
        if GetPropW(window, FRAME_RECOVERY_PROP).is_invalid() {
            return; // Ignore a timer message already queued before cancellation.
        }
        if set_dwm_boolean(window, DWMWA_CLOAK, false) {
            clear_frame_recovery(window);
            if IsWindowVisible(window).as_bool() {
                present_layout(window);
            }
        }
    }
}

unsafe extern "system" fn frame_recovery_proc(window: HWND, _: u32, _: usize, _: u32) {
    // USER32 removes this timer and its window properties at destruction.
    recover_pending_frame(window);
}

/// Synchronous full-subtree paint (Go PresentFrame): invalidate the window
/// and every child, then RedrawWindow with UPDATENOW.
fn present_frame(window: HWND) {
    use windows::Win32::Graphics::Gdi::{
        InvalidateRect, RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
        REDRAW_WINDOW_FLAGS,
    };
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
        let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
            Some(window),
            None,
            None,
            REDRAW_WINDOW_FLAGS(
                RDW_INVALIDATE.0 | RDW_ALLCHILDREN.0 | RDW_UPDATENOW.0 | RDW_FRAME.0,
            ),
        );
    }
}

/// Layout moves suppress intermediate erases, so clear the vacated area when
/// committing the final frame (child paints are included by present_frame).
fn present_layout(window: HWND) {
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(window), None, true);
    }
    present_frame(window);
}

impl FirstFrameGate {
    /// Prepares a still-hidden top-level window for atomic presentation.
    /// Unsupported DWM attributes safely keep the normal hidden path.
    pub fn begin(window: HWND) -> Self {
        let transitions_disabled = set_dwm_boolean(window, DWMWA_TRANSITIONS_FORCED_DISABLED, true);
        let cloaked = set_dwm_boolean(window, DWMWA_CLOAK, true);
        Self {
            window,
            cloaked,
            transitions_disabled,
        }
    }

    /// Marks the window visible while cloaked, commits one complete frame,
    /// then uncloaks — and presents once more, because DWM can retain the
    /// pre-cloak surface for one composition cycle.
    pub fn reveal(self) {
        self.reveal_with(SW_SHOW);
    }

    /// Present a warning without taking activation from the user's window.
    pub fn reveal_no_activate(self) {
        self.reveal_with(SW_SHOWNOACTIVATE);
    }

    fn reveal_with(mut self, command: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD) {
        unsafe {
            let _ = ShowWindow(self.window, command);
            present_frame(self.window);
            if self.cloaked {
                if set_dwm_boolean(self.window, DWMWA_CLOAK, false) {
                    clear_frame_recovery(self.window);
                    present_frame(self.window);
                } else {
                    schedule_frame_recovery(self.window);
                }
            }
            if self.transitions_disabled {
                set_dwm_boolean(self.window, DWMWA_TRANSITIONS_FORCED_DISABLED, false);
                self.transitions_disabled = false;
            }
        }
    }
}

/// Go BeginFrameTransition: repaint a visible form while DWM keeps the
/// incomplete palette out of the presentation stream, without changing focus.
pub struct FrameTransition(FirstFrameGate);

impl FrameTransition {
    pub fn begin(window: HWND) -> Option<Self> {
        // A nested DPI/theme callback must not uncloak its caller's frame.
        let mut cloaked = 0u32;
        unsafe {
            let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                window,
                windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            );
        }
        if cloaked & 1 != 0 {
            return None;
        }
        unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(window) }
            .as_bool()
            .then(|| Self(FirstFrameGate::begin(window)))
    }
}

impl Drop for FrameTransition {
    fn drop(&mut self) {
        let gate = &mut self.0;
        if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(gate.window)) }
            .as_bool()
        {
            return;
        }
        present_layout(gate.window);
        if gate.cloaked {
            for _ in 0..3 {
                if set_dwm_boolean(gate.window, DWMWA_CLOAK, false) {
                    gate.cloaked = false;
                    clear_frame_recovery(gate.window);
                    present_layout(gate.window);
                    break;
                }
            }
            if gate.cloaked {
                log_line("theme frame uncloak failed");
                schedule_frame_recovery(gate.window);
            }
        }
        if gate.transitions_disabled {
            set_dwm_boolean(gate.window, DWMWA_TRANSITIONS_FORCED_DISABLED, false);
        }
    }
}

fn show_panel() {
    unsafe {
        let target = active_modal_window().unwrap_or_else(|| hwnd(&PANEL));
        recover_pending_frame(target);
        if windows::Win32::UI::WindowsAndMessaging::IsIconic(target).as_bool() {
            let _ = ShowWindow(target, windows::Win32::UI::WindowsAndMessaging::SW_RESTORE);
        } else if !IsWindowVisible(target).as_bool() {
            // Reopening a retained panel needs the same complete first frame
            // as startup; ShowWindow alone can expose an unfinished surface.
            let frame = FirstFrameGate::begin(target);
            if target == hwnd(&PANEL) {
                position_panel_for_show(target);
            }
            frame.reveal();
        } else {
            let _ = ShowWindow(target, SW_SHOW);
        }
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(target);
        // Panel shown (and no modal in front): one throttled update check,
        // and the update row re-syncs with the current updater phase.
        if target == hwnd(&PANEL) {
            selfupdate::on_panel_shown();
            refresh_update_button();
        }
    }
}

fn active_modal_window() -> Option<HWND> {
    use crate::kit::registry::Kind;
    // Modal-depth priority: the picker outranks the embedded editor pane,
    // which outranks the manager root; the ctx manager and settings ride
    // the panel behind them. Top-level HWNDs come from the kit registry;
    // the editor pane is a manager child, so surface its root — callers
    // do SetForegroundWindow/restore on the result, which are no-ops on a
    // child window.
    [
        crate::kit::registry::hwnd_of(Kind::ProcessPicker),
        Some(unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                automation_ui::editor_hwnd(),
                windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
            )
        }),
        crate::kit::registry::hwnd_of(Kind::Automation),
        crate::kit::registry::hwnd_of(Kind::ContextRules),
        crate::kit::registry::hwnd_of(Kind::Settings),
    ]
    .into_iter()
    .flatten()
    .find(|window| !window.is_invalid() && unsafe { IsWindowVisible(*window).as_bool() })
}

fn toggle_panel() {
    if active_modal_window().is_some() {
        show_panel();
        return;
    }
    unsafe {
        if IsWindowVisible(hwnd(&PANEL)).as_bool() {
            let _ = ShowWindow(hwnd(&PANEL), SW_HIDE);
        } else {
            show_panel();
        }
    }
}

/// Tray menu "Check for Updates": explicit user intent, so it ignores the
/// auto-check switch and cooldown. The panel stays hidden — every outcome
/// arrives as a standalone dialog (up to date / failure / the one-click
/// update confirm), and a confirmed download runs headless until the
/// verified restart (or a failure dialog).
pub fn tray_check_update() {
    selfupdate::manual_check_prompting();
}

/// The update action's phase-dependent caption, shared by the panel link and
/// the settings button: 更新到 vX / 下载更新 N% / 检查中… / 检查更新.
pub(crate) fn update_action_caption() -> String {
    match selfupdate::phase() {
        // Available and Ready share one caption: a single confirm always
        // runs the whole tail (download if needed → apply → restart).
        selfupdate::Phase::Available(version) | selfupdate::Phase::Ready(version) => {
            crate::t_args("panel_update_caption", &[&version])
        }
        selfupdate::Phase::Downloading { percent, .. } => {
            t_args("panel_update_downloading", &[&percent.to_string()])
        }
        selfupdate::Phase::Checking => t_pub("update_checking"),
        _ => t_pub("menu_check_updates"),
    }
}

/// Grows or shrinks the panel by the on-demand update row below the footer
/// buttons. Growing is UPWARD (the panel anchors at its bottom edge near the
/// tray; growing downward would push it past the work-area bottom), so the
/// footer buttons never move — the fresh space appears at the client bottom
/// and the row lands there. Idempotent — only acts on a visibility flip.
fn sync_update_row() {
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
        if client.bottom - client.top == scale(target) {
            return; // Already at the demanded height.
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
            crate::viewport::fit(panel);
        }
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(panel), None, true);
    }
}

/// Panel update row (two text links below the footer buttons): caption and
/// visibility follow the updater phase.
fn refresh_update_button() {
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
        // every other outer margin.
        let link_h = scale(LINK_BOX_H);
        let link_y = client.bottom - scale(PAD) - link_h;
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
                SWP_NOZORDER | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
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

/// Opens the pending update's release page (update info lives there).
fn open_update_notes() {
    let Some(version) = selfupdate::pending_update_version() else {
        return;
    };
    let url = format!(
        "https://github.com/{}/releases/tag/v{}",
        selfupdate::source_repo(),
        version
    );
    unsafe {
        let _ = windows::Win32::UI::Shell::ShellExecuteW(
            Some(hwnd(&PANEL)),
            windows::core::w!("open"),
            PCWSTR(wide(&url).as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Consume worker results on the UI thread. Never hold queue locks while
/// changing controls or opening a dialog (which can pump more messages).
fn finish_theme_requests() {
    use theme_engine::Completion;
    let completions = theme_engine::take_completions();
    for completion in completions {
        match completion {
            Completion::Switch(Err(error)) => {
                crate::log_line(&format!("manual theme switch failed: {error}"));
                crate::warn_dialog("", &crate::t_args("theme_switch_failed", &[&error]));
            }
            Completion::Switch(Ok(())) => {}
            Completion::Appearance(result) => {
                crate::settings_ui::refresh_appearance_state();
                if let Err(error) = result {
                    crate::warn_dialog("", &crate::t_args("theme_appearance_failed", &[&error]));
                }
            }
            Completion::Restore(id, sides) => {
                crate::settings_ui::finish_appearance_restore(id, sides);
            }
            Completion::Repair(result) => {
                crate::request_theme_repair_refresh();
                match result {
                    Ok(()) => {
                        crate::log_line("theme repair completed");
                        theme_engine::show_notice(crate::t_pub("theme_repair_done"));
                    }
                    Err(error) => {
                        crate::log_line(&format!("theme repair failed: {error}"));
                        crate::warn_dialog("", &crate::t_args("theme_repair_failed", &[&error]));
                    }
                }
            }
        }
    }
}
/// One-click update from the panel link (always a stable offer).
pub fn update_prompt_and_begin() {
    let Some(version) = selfupdate::pending_update_version() else {
        return;
    };
    if !confirm_update_dialog(&version, false) {
        return;
    }
    selfupdate::begin_update(version);
    refresh_update_button();
    settings_ui::refresh_update_status();
}

/// One-click update from an explicit manual check (may be a prerelease).
fn update_prompt_offer(offer: selfupdate::UpdateOffer) {
    if !confirm_update_dialog(&offer.version, offer.prerelease) {
        return;
    }
    selfupdate::begin_update_offer(offer);
    refresh_update_button();
    settings_ui::refresh_update_status();
}

fn confirm_update_dialog(version: &str, prerelease: bool) -> bool {
    let body = t_args(
        if prerelease {
            "update_confirm_prerelease_body"
        } else {
            "update_confirm_body"
        },
        &[version],
    );
    use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO};
    let owner = active_modal_window().unwrap_or_else(|| hwnd(&PANEL));
    let choice = unsafe {
        windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            Some(owner),
            PCWSTR(wide(&body).as_ptr()),
            PCWSTR(wide(&t_pub("update_restart")).as_ptr()),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    choice == IDYES
}

fn on_toggle(code: usize) {
    if !matches!(code, IDC_NOSLEEP | IDC_IDLE | IDC_AUTOMATION) {
        return;
    }
    if let Err(err) = edit_config(|c| match code {
        IDC_NOSLEEP => {
            c.nosleep_enabled = !c.nosleep_enabled;
            if c.nosleep_enabled {
                c.idle_enabled = false;
            }
        }
        IDC_IDLE => {
            c.idle_enabled = !c.idle_enabled;
            if c.idle_enabled {
                c.nosleep_enabled = false;
            }
        }
        IDC_AUTOMATION => c.automation_enabled = !c.automation_enabled,
        _ => unreachable!(),
    }) {
        warn_dialog("", &err);
        return;
    }
    // A toggle that turned the Stay Awake switch off (directly or via the
    // idle mutual exclusion) drops the timed overlay inside commit_config.
    apply_stay_awake();
    refresh_checkboxes();
    refresh_status();
}

/// Keep warnings modal to this thread's active window when one exists.
pub(crate) fn warn_dialog(heading: &str, body: &str) {
    let text = match (heading.is_empty(), body.is_empty()) {
        (true, _) => body.to_string(),
        (_, true) => heading.to_string(),
        _ => format!("{heading}\r\n\r\n{body}"),
    };
    let text_wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let title_wide: Vec<u16> = t_pub("app_title").encode_utf16().chain([0]).collect();
    unsafe {
        let active = windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow();
        let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            (!active.is_invalid()).then_some(active),
            PCWSTR(text_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::MB_OK
                | windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING,
        );
    }
}

/// Publish a valid external configuration and apply its UI/platform settings.
fn hot_reload_config() -> Result<(), String> {
    let (config, stay_awake_turned_off) = runtime::reload_config()?;
    // Same rule as commit_config: an external edit that turned the Stay
    // Awake switch off also drops the timed overlay; an edit that leaves
    // the switch untouched does not.
    if stay_awake_turned_off {
        sync_timed_with_manual();
    }
    apply_language(&config.language);
    ctxmenu::sync("reload");
    ctx_ui::refresh_config_state();
    theme_engine::wake();
    sync_logging();
    system::unregister_all();
    if config.hotkeys_enabled {
        let failed = system::register_all();
        if !failed.is_empty() {
            log_line(&format!("hotkeys failed: {}", failed.join(", ")));
        }
    }
    refresh_battery();
    apply_stay_awake();
    refresh_checkboxes();
    refresh_status();
    theme::apply_to_all();
    log_line("config reloaded from external change");
    Ok(())
}

/// Poll exact file contents so atomic replacements and edits with preserved
/// timestamps are detected; our own saved document is skipped automatically.
fn spawn_config_watcher() {
    let Some(path) = runtime::config_path() else {
        return;
    };
    std::thread::Builder::new()
        .name("config-watch".into())
        .spawn(move || {
            let mut observed = runtime::config_source();
            while !EXITING.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(3));
                runtime::catch_and_log("config-watch", || {
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        return;
                    };
                    if observed.as_ref() == Some(&text) {
                        return;
                    }
                    if runtime::config_source().as_ref() != Some(&text) {
                        let posted = unsafe {
                            PostMessageW(
                                Some(hwnd(&HIDDEN)),
                                WM_EXTERNAL_RELOAD,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                        if posted.is_err() {
                            return;
                        }
                    }
                    observed = Some(text);
                });
            }
        })
        .expect("spawn config watcher");
}

fn set_checkbox(slot: &AtomicIsize, checked: bool) {
    accessibility::check(hwnd(slot), checked);
    // Owner-draw buttons repaint from config via WM_DRAWITEM.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd(slot)), None, false);
    }
}

fn refresh_checkboxes() {
    set_checkbox(&CHK_NOSLEEP, cfg_map(|c| c.nosleep_enabled));
    set_checkbox(&CHK_IDLE, cfg_map(|c| c.idle_enabled));
    set_checkbox(&CHK_AUTOMATION, cfg_map(|c| c.automation_enabled));
    accessibility::check(
        unsafe { GetDlgItem(Some(hwnd(&PANEL)), IDC_THEME_ENABLE as i32).unwrap_or_default() },
        cfg_map(|c| c.theme_switch_enabled),
    );
    invalidate_control(IDC_THEME_ENABLE);
}

/// Single derivation of the effective power-management state, consumed by
/// the panel status text, the tray tooltip, the execution-state flags, and
/// the idle monitor settings. Low battery is a runtime pause layered over
/// the manual toggles (Go battery.go contract); automation overrides layer
/// on top without rewriting them.
pub(crate) struct EffectivePowerState {
    /// Manual toggle or automation override requested Stay Awake.
    pub requested: bool,
    /// Automation asked to pause Stay Awake.
    pub paused: bool,
    /// The workstation is locked and the lock pause is enabled.
    pub lock_paused: bool,
    /// Battery allows Stay Awake right now.
    pub battery_allowed: bool,
    /// Stay Awake is actually in effect.
    pub awake: bool,
    /// Screen keep-awake accompanies Stay Awake.
    pub keep_screen: bool,
    /// Idle monitoring is requested (manual or override).
    pub idle_requested: bool,
    /// Automation paused the idle monitor.
    pub idle_paused: bool,
    /// Idle monitor minutes in effect (an override wins over the config).
    pub idle_minutes: i32,
}

impl EffectivePowerState {
    /// Idle monitor actually runs: requested, not paused, and Stay Awake —
    /// which outranks it — is off.
    pub fn idle_running(&self) -> bool {
        self.idle_requested && !self.idle_paused && !self.awake
    }
}

pub(crate) fn effective_power_state() -> EffectivePowerState {
    let overrides = automation::overrides();
    let config = cfg_map(Clone::clone);
    let timed = timed_nosleep_state();
    let requested = config.nosleep_enabled || overrides.stay_awake || timed.is_some();
    let battery_allowed = ON_AC.load(Ordering::SeqCst)
        || (config.nosleep_on_battery
            && BATTERY_PERCENT.load(Ordering::SeqCst) >= config.nosleep_battery_threshold);
    let lock_paused = config.nosleep_pause_on_lock && SESSION_LOCKED.load(Ordering::SeqCst);
    EffectivePowerState {
        requested,
        paused: overrides.pause_stay_awake,
        lock_paused,
        battery_allowed,
        awake: requested && !overrides.pause_stay_awake && !lock_paused && battery_allowed,
        keep_screen: (config.nosleep_enabled && config.keep_screen_on)
            || (overrides.stay_awake && overrides.keep_screen_on)
            || timed.is_some_and(|(_, keep_screen)| keep_screen),
        idle_requested: config.idle_enabled || overrides.enable_idle,
        idle_paused: overrides.pause_idle,
        idle_minutes: if overrides.enable_idle {
            overrides.idle_minutes
        } else {
            config.idle_timeout_minutes
        },
    }
}

/// Verbose statuses for tooltips and narration.
pub(crate) fn power_status() -> (String, String) {
    power_status_impl(false)
}

/// Compact statuses for the panel's one-line overview: short on/off words
/// and tight parentheticals keep even attributed states on a single line.
fn power_status_compact() -> (String, String) {
    power_status_impl(true)
}

/// Mirrors the active branch of `power_status_impl`'s idle status: running,
/// not paused by Stay Awake or a task. The idle row tooltip uses it to keep
/// its dedicated enhanced line from duplicating the runtime suffix.
pub(crate) fn idle_status_active() -> bool {
    let power = effective_power_state();
    power.idle_requested && !power.awake && !power.idle_paused
}

fn power_status_impl(compact: bool) -> (String, String) {
    let power = effective_power_state();
    let (idle_action, idle_enhanced, idle_warning, idle_pause_fullscreen) = cfg_map(|c| {
        (
            c.idle_action.clone(),
            c.idle_enhanced_monitor,
            c.idle_warning_seconds,
            c.idle_pause_fullscreen,
        )
    });
    // Reason attribution: which task and/or the timed overlay is keeping the
    // machine awake. Shown only while actually awake.
    let mut reasons: Vec<String> = Vec::new();
    let sources = automation::overrides().stay_awake_sources;
    if !sources.is_empty() {
        let separator = if i18n_is_chinese() { "、" } else { ", " };
        let key = if compact {
            "panel_status_reason_task"
        } else {
            "status_reason_task"
        };
        reasons.push(t_args(key, &[&sources.join(separator)]));
    }
    if let Some((remaining, _)) = timed_nosleep_state() {
        let key = if compact {
            "panel_status_reason_timed"
        } else {
            "status_reason_timed"
        };
        reasons.push(t_args(key, &[&format_remaining(remaining)]));
    }
    let manual_on = cfg_map(|c| c.nosleep_enabled);
    // Reasons read as a natural list, not a formula.
    let reason_sep = if i18n_is_chinese() { "、" } else { ", " };
    let pick =
        |compact_key: &str, verbose_key: &str| t(if compact { compact_key } else { verbose_key });
    // When the saved switch is off, the machine is kept awake purely by task
    // rules and/or the timed overlay — say so directly instead of claiming
    // the switch is "enabled".
    let mut awake_status = if !power.requested {
        pick("status_short_off", "status_disabled")
    } else if power.paused {
        pick(
            "panel_status_paused_automation",
            "status_paused_by_automation",
        )
    } else if power.lock_paused {
        pick("panel_status_paused_lock", "status_paused_by_lock")
    } else if !power.battery_allowed {
        // Fold the live percentage in: the user's next question is always
        // "how far until it recovers" (data already polled every 30s).
        let percent = BATTERY_PERCENT.load(Ordering::SeqCst).to_string();
        t_args(
            if compact {
                "panel_status_paused_battery_pct"
            } else {
                "status_paused_by_battery_pct"
            },
            &[&percent],
        )
    } else if !manual_on && !reasons.is_empty() {
        let key = if compact {
            "panel_status_awake_overrides"
        } else {
            "status_awake_overrides"
        };
        t_args(key, &[&reasons.join(reason_sep)])
    } else if power.keep_screen {
        pick("panel_status_keep_screen", "status_enabled_keep_screen")
    } else {
        pick("status_short_on", "status_enabled")
    };
    if power.awake && manual_on && !reasons.is_empty() {
        awake_status.push_str(&t_args(
            "status_reason_suffix",
            &[&reasons.join(reason_sep)],
        ));
    }
    let idle_status = if !power.idle_requested {
        pick("status_short_off", "status_disabled")
    } else if power.awake {
        pick("panel_status_paused_nosleep", "status_paused_by_nosleep")
    } else if power.idle_paused {
        pick(
            "panel_status_paused_automation",
            "status_paused_by_automation",
        )
    } else if idle_pause_fullscreen && display::foreground_is_fullscreen() {
        pick(
            "panel_status_paused_fullscreen",
            "status_paused_by_fullscreen",
        )
    } else if let Some(left) = warning::active_seconds_left() {
        let key = if compact {
            "status_monitor_warning"
        } else {
            "status_monitor_warning_verbose"
        };
        t_args(
            key,
            &[&left.to_string(), &t(&format!("menu_action_{idle_action}"))],
        )
    } else {
        // Compact feeds the one-row panel summary (arrow, minimal words);
        // verbose reads as a sentence and folds in the reminder so the idle
        // row tooltip never repeats the plan line. The compact templates
        // simply leave the third argument unused.
        let key = match (compact, idle_enhanced) {
            (true, false) => "status_monitor_active",
            (true, true) => "status_monitor_enhanced",
            (false, false) => "status_monitor_active_verbose",
            _ => "status_monitor_enhanced_verbose",
        };
        t_args(
            key,
            &[
                &power.idle_minutes.to_string(),
                &t(&format!("menu_action_{idle_action}")),
                &idle_warning.to_string(),
            ],
        )
    };
    (awake_status, idle_status)
}

fn refresh_status() {
    accessibility::check(
        unsafe { GetDlgItem(Some(hwnd(&PANEL)), IDC_SCREEN_ENABLE as i32).unwrap_or_default() },
        cfg_map(|c| c.lock_keys_enabled),
    );
    invalidate_control(IDC_SCREEN_ENABLE);
    automation_ui::refresh_runtime_state();
    // Cancel chips are only visible while their row has something armed. An
    // expired preset must also lose its accent outline: the chip never
    // repaints on its own, so invalidate it when the marker is cleared.
    let timed_armed = timed_nosleep_state().is_some();
    let snooze_armed = theme_engine::snooze_deadline().is_some();
    let automatic_theme = cfg_map(|c| c.theme_switch_enabled);
    for id in [
        IDC_THEME_SNOOZE_30M,
        IDC_THEME_SNOOZE_1H,
        IDC_THEME_SNOOZE_MORNING,
    ] {
        if let Ok(button) = unsafe { GetDlgItem(Some(hwnd(&PANEL)), id as i32) } {
            unsafe {
                if windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(button).as_bool()
                    != automatic_theme
                {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                        button,
                        automatic_theme,
                    );
                }
            }
        }
    }
    let previous_timed = TIMED_ARMED_CHIP.load(Ordering::SeqCst);
    if previous_timed != 0 && !timed_armed {
        TIMED_ARMED_CHIP.store(0, Ordering::SeqCst);
        invalidate_control(previous_timed);
    }
    let previous_snooze = SNOOZE_ARMED_CHIP.load(Ordering::SeqCst);
    if previous_snooze != 0 && !snooze_armed {
        SNOOZE_ARMED_CHIP.store(0, Ordering::SeqCst);
        invalidate_control(previous_snooze);
    }
    unsafe {
        let show = if timed_armed { SW_SHOW } else { SW_HIDE };
        let _ = ShowWindow(hwnd(&BTN_NOSLEEP_TIMED_CANCEL), show);
        let show = if snooze_armed { SW_SHOW } else { SW_HIDE };
        let _ = ShowWindow(hwnd(&BTN_THEME_SNOOZE_CANCEL), show);
    }
    let (nosleep_status, idle_status) = power_status_compact();
    let overview = format!(
        "{}{}{}{}",
        t("power_overview_prefix"),
        nosleep_status,
        t("power_overview_separator"),
        idle_status
    );
    set_text(&LBL_POWER_SUMMARY, &overview);

    let automation_on = cfg_map(|c| c.automation_enabled);
    // One lock for both counts: two separate samples could pair a total
    // from before a rule save with an enabled count from after it.
    let (rule_count, enabled_count) = {
        let rules = crate::runtime::lock(&automation::RULES);
        (rules.len(), rules.iter().filter(|r| r.enabled).count())
    };
    // Go automationOverviewText four states.
    let automation = if rule_count == 0 {
        t("automation_overview_empty")
    } else if !automation_on {
        crate::t_args("automation_overview_paused", &[&rule_count.to_string()])
    } else {
        match automation::next_scheduled() {
            Some(next) => crate::t_args(
                "automation_overview_next",
                &[&enabled_count.to_string(), &next],
            ),
            None => crate::t_args("automation_overview_enabled", &[&enabled_count.to_string()]),
        }
    };

    set_text(&LBL_AUTOMATION_SUMMARY, &automation);
    set_text(&LBL_THEME_SCHEDULE, &theme_schedule_text());
    // The switch-now chip names the side it will switch to; it flips after
    // every manual switch or system theme change.
    let panel = hwnd(&PANEL);
    if !panel.is_invalid() {
        let chip = unsafe { GetDlgItem(Some(panel), IDC_THEME_SWITCH as i32) }.unwrap_or_default();
        let label = theme_switch_chip_label();
        if !chip.is_invalid() && window_text(chip) != label {
            set_control_text(chip, &label);
        }
    }

    // Tray tooltip mirrors the effective power-management state. The tray
    // line reads the latched execution flag (apply_stay_awake owns it), the
    // paused wording reads the recomputed derivation.
    let power = effective_power_state();
    let effective_nosleep = NOSLEEP_EXECUTION_ON.load(Ordering::SeqCst);
    let idle_running = power.idle_requested && !power.idle_paused && !effective_nosleep;
    tray_update_tooltip(&build_tray_tooltip(effective_nosleep, idle_running, &power));
    tray::refresh_theme_icon();
    tooltips::refresh_all(hwnd(&PANEL));
}

pub(crate) fn set_text(slot: &AtomicIsize, text: &str) {
    if window_text(hwnd(slot)) == text {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd(slot), PCWSTR(wide.as_ptr()));
    }
}

/// Theme schedule subtitle under the theme row (Go formatThemeSchedule,
/// showSource = true). While a snooze is armed it replaces the whole line so
/// the postponed state is unmistakable; otherwise the schedule shows with
/// its location source.
fn theme_schedule_text() -> String {
    // A running repair owns the line: the operation takes seconds (theme
    // apply plus system notifications), so an instantly visible state beats
    // a short-lived completion notice.
    if theme_engine::repair_running() {
        return t("theme_repair_started");
    }
    if let Some(notice) = theme_engine::active_notice() {
        return notice;
    }
    if !cfg_map(|c| c.theme_switch_enabled) {
        return t("theme_schedule_disabled");
    }
    if let Some(manual) = theme_engine::manual_override_status() {
        return manual;
    }
    // Battery dark outranks the schedule and its snooze, after manual intent.
    if battery_dark_forced() {
        return t("theme_schedule_battery_dark");
    }
    match theme_engine::snooze_deadline_text() {
        Some(until) => t_args("theme_schedule_snoozed_line", &[&until]),
        None => theme_schedule_summary(false),
    }
}

/// Mirrors the engine's battery-dark gating (target computation plus the
/// fullscreen deferral) so the line never claims a state the screen does
/// not show.
fn battery_dark_forced() -> bool {
    let (enabled, dark_on_battery, skip_fullscreen) = cfg_map(|c| {
        (
            c.theme_switch_enabled,
            c.theme_dark_on_battery,
            c.theme_skip_fullscreen,
        )
    });
    !ON_AC.load(Ordering::SeqCst)
        && enabled
        && dark_on_battery
        && !(skip_fullscreen && display::foreground_is_fullscreen())
}

/// Go formatThemeSchedule for both consumers: the panel schedule row (long,
/// with source attribution and fixed-time fallback) and the compact tray
/// tooltip line.
fn theme_schedule_summary(short: bool) -> String {
    let (mode, light, dark, ip_enabled) = cfg_map(|c| {
        (
            c.theme_mode.clone(),
            c.theme_light_time.clone(),
            c.theme_dark_time.clone(),
            c.theme_ip_location_enabled,
        )
    });
    let hhmm = |v: &str| -> String {
        if v.len() == 5 {
            v.to_string()
        } else {
            "--:--".to_string()
        }
    };
    if mode == "sunrise" {
        match theme_engine::solar_window(ip_enabled) {
            Some((rise, set)) => {
                let times = [
                    format!("{:02}:{:02}", rise / 60, rise % 60),
                    format!("{:02}:{:02}", set / 60, set % 60),
                ];
                if short {
                    t_args(
                        "theme_schedule_sunrise_short_format",
                        &[times[0].as_str(), times[1].as_str()],
                    )
                } else {
                    let schedule = t_args(
                        "theme_schedule_sunrise_format",
                        &[times[0].as_str(), times[1].as_str()],
                    );
                    let source = t(theme_engine::location(ip_enabled).2);
                    t_args("theme_schedule_source_format", &[&schedule, &source])
                }
            }
            None if short => t("theme_schedule_unavailable"),
            None => {
                let fixed = t_args(
                    "theme_schedule_format",
                    &[hhmm(&light).as_str(), hhmm(&dark).as_str()],
                );
                t_args("theme_schedule_fallback_format", &[&fixed])
            }
        }
    } else {
        let key = if short {
            "theme_schedule_short_format"
        } else {
            "theme_schedule_format"
        };
        t_args(key, &[hhmm(&light).as_str(), hhmm(&dark).as_str()])
    }
}

// ---- Stay awake ----------------------------------------------------------

/// Remaining duration and screen flag of the timed override. Pure read: an
/// expired entry reports as absent but stays armed until the expiry timer
/// (or an explicit cancel) removes it — both of those paths run
/// `apply_stay_awake` right after, so the execution state can never stay
/// pinned when a background reader happens to observe the expiry first
/// (clearing here would let the timer's `take()` find nothing and skip the
/// release).
pub(crate) fn timed_nosleep_state() -> Option<(std::time::Duration, bool)> {
    let guard = crate::runtime::lock(&NOSLEEP_TIMED);
    let timed = guard.as_ref()?;
    let now = std::time::Instant::now();
    (now < timed.until).then(|| (timed.until - now, timed.keep_screen))
}

/// Arms the timed override (seconds are clamped) and schedules the one-shot
/// expiry. The saved switch and idle monitoring stay untouched: the runtime
/// merge handles both, so expiry simply restores the previous state.
pub(crate) fn set_timed_nosleep(seconds: u64, keep_screen: bool) {
    let seconds = seconds.clamp(1, NOSLEEP_TIMED_MAX_SECS);
    // Any non-panel caller (e.g. CLI `nosleep on --for`) invalidates the
    // previously highlighted preset chip; panel chip clicks re-arm it right
    // after calling this function.
    let prev_chip = TIMED_ARMED_CHIP.swap(0, Ordering::SeqCst);
    *runtime::lock(&NOSLEEP_TIMED) = Some(TimedNosleep {
        until: std::time::Instant::now() + std::time::Duration::from_secs(seconds),
        keep_screen,
    });
    unsafe {
        let _ = KillTimer(Some(hwnd(&HIDDEN)), NOSLEEP_TIMED_TIMER);
        let _ = SetTimer(
            Some(hwnd(&HIDDEN)),
            NOSLEEP_TIMED_TIMER,
            u32::try_from(seconds * 1000).unwrap_or(u32::MAX),
            None,
        );
        if prev_chip != 0
            && let Ok(chip) = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(
                Some(hwnd(&PANEL)),
                prev_chip as i32,
            )
            && !chip.is_invalid()
        {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(chip), None, false);
        }
    }
    apply_stay_awake();
    refresh_status();
}

/// Drops the timed override; no-op when nothing is armed.
pub(crate) fn clear_timed_nosleep() {
    if crate::runtime::lock(&NOSLEEP_TIMED).take().is_some() {
        unsafe {
            let _ = KillTimer(Some(hwnd(&HIDDEN)), NOSLEEP_TIMED_TIMER);
        }
        apply_stay_awake();
        refresh_status();
    }
}

/// "Off" always means off: called when a save or an external reload turned
/// the Stay Awake switch off (commit_config and hot_reload_config catch
/// every such transition, including the monitor's mutual exclusion) and
/// after explicit nosleep-off requests. Monitor and automation edits never
/// call this — the timed overlay is independent of them and expires on its
/// own.
pub(crate) fn sync_timed_with_manual() {
    if !cfg_map(|c| c.nosleep_enabled) {
        clear_timed_nosleep();
    }
}

/// Short countdown for tooltip/status: whole hours (with leftover minutes)
/// at an hour or more, whole minutes below that, seconds under a minute.
/// Matches the preset chips' "1 hour / 2 hours" wording instead of reading
/// "120 minutes" back at the user.
fn format_remaining(duration: std::time::Duration) -> String {
    let secs = duration.as_secs();
    let chinese = i18n_is_chinese();
    if secs >= 3600 {
        let hours = secs / 3600;
        let minutes = (secs % 3600) / 60;
        if minutes == 0 {
            format!("{} {}", hours, if chinese { "小时" } else { "h" })
        } else {
            format!(
                "{} {} {} {}",
                hours,
                if chinese { "小时" } else { "h" },
                minutes,
                if chinese { "分钟" } else { "min" }
            )
        }
    } else if secs >= 60 {
        format!("{} {}", secs / 60, if chinese { "分钟" } else { "min" })
    } else {
        format!("{} {}", secs, if chinese { "秒" } else { "s" })
    }
}

fn apply_stay_awake() {
    let power = effective_power_state();
    let effective = power.awake;
    let keep_screen = power.keep_screen;

    unsafe {
        let mut flags = ES_CONTINUOUS.0;
        if effective {
            flags |= ES_SYSTEM_REQUIRED.0;
            if keep_screen {
                flags |= ES_DISPLAY_REQUIRED.0;
            }
        }
        if SetThreadExecutionState(EXECUTION_STATE(flags)).0 == 0 {
            log_line("SetThreadExecutionState failed; retaining previous execution status");
            return;
        }
    }
    let previous = NOSLEEP_EXECUTION_ON.swap(effective, Ordering::SeqCst);
    if previous != effective {
        log_line(&format!("stay awake effective={effective}"));
    }
}

// ---- Idle monitor --------------------------------------------------------

fn idle_settings() -> idle_monitor::Settings {
    let power = effective_power_state();
    let (warning, action, enhanced, pause_fullscreen) = cfg_map(|c| {
        (
            c.idle_warning_seconds,
            c.idle_action.clone(),
            c.idle_enhanced_monitor,
            c.idle_pause_fullscreen,
        )
    });
    let threshold = Duration::from_secs(power.idle_minutes as u64 * 60);
    #[cfg(feature = "devtools")]
    let threshold = if devtools::IDLE_MONITOR_TEST.load(Ordering::SeqCst) {
        Duration::from_secs(devtools::IDLE_TEST_SECONDS.load(Ordering::SeqCst) as u64)
    } else {
        threshold
    };
    // Runtime safety net mirroring the settings cross-check (warning may
    // use at most threshold−10s so the countdown keeps its cancel window):
    // older configs, or task-driven idle monitors whose threshold comes
    // from a rule while the warning stays global, bypass the form's
    // validation. The floor keeps a sane window on tiny devtools
    // thresholds.
    let min_warning = Duration::from_secs(idletrigger_core::automation::MIN_WARNING_SECONDS as u64);
    let warn_ceiling = threshold
        .saturating_sub(min_warning)
        .max(min_warning)
        .as_secs() as i32;
    let warning = warning.min(warn_ceiling);
    let fullscreen_paused = pause_fullscreen && display::foreground_is_fullscreen();
    idle_monitor::Settings {
        enabled: power.idle_running() && !fullscreen_paused,
        threshold,
        warning: Duration::from_secs(warning as u64),
        action,
        enhanced,
    }
}

fn input_sample() -> Option<(u32, Duration)> {
    unsafe {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if !GetLastInputInfo(&mut info).as_bool() {
            return None;
        }
        let delta = GetTickCount().wrapping_sub(info.dwTime);
        let delta = if delta > i32::MAX as u32 { 0 } else { delta };
        Some((info.dwTime, Duration::from_millis(u64::from(delta))))
    }
}

pub(crate) fn sample_idle_clock() -> idle_monitor::Update {
    let settings = idle_settings();
    let input = input_sample();
    #[cfg(feature = "devtools")]
    devtools::trace_idle_sample(input.map(|(tick, _)| tick));
    IDLE_MS.store(
        input.map_or(0, |(_, idle)| idle.as_millis() as i64),
        Ordering::SeqCst,
    );
    crate::runtime::lock(&IDLE_CLOCK).sample(std::time::Instant::now(), input, settings)
}

fn spawn_idle_thread() {
    std::thread::Builder::new()
        .name("idle-monitor".into())
        .spawn(|| {
            let mut tick: u32 = 0;
            while !EXITING.load(Ordering::SeqCst) {
                runtime::catch_and_log("idle-monitor", || {
                    let update = sample_idle_clock();
                    unsafe {
                        if update.cancel {
                            let _ = PostMessageW(
                                Some(hwnd(&HIDDEN)),
                                WM_IDLE_CANCEL,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        if update.show
                            && PostMessageW(Some(hwnd(&HIDDEN)), WM_IDLE_WARN, WPARAM(0), LPARAM(0))
                                .is_err()
                        {
                            crate::runtime::lock(&IDLE_CLOCK).restart(std::time::Instant::now());
                        }
                    }
                    tick = tick.wrapping_add(1);
                    if tick.is_multiple_of(BATTERY_POLL_TICKS) {
                        refresh_battery();
                    }
                });
                std::thread::sleep(Duration::from_millis(250));
            }
        })
        .expect("spawn idle monitor");
}
fn refresh_battery() {
    unsafe {
        let mut status = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut status).is_ok() {
            let old_ac = ON_AC.swap(status.ACLineStatus != 0, Ordering::SeqCst);
            if old_ac != (status.ACLineStatus != 0) {
                theme_engine::wake();
            }
            let percent = if status.BatteryLifePercent <= 100 {
                status.BatteryLifePercent as i32
            } else {
                100
            };
            let old_percent = BATTERY_PERCENT.swap(percent, Ordering::SeqCst);
            // Go contract: low battery *pauses* Stay Awake at runtime and
            // restores it when AC returns — the user's manual toggle is
            // never rewritten.
            let was_blocked = BATTERY_BLOCKED.load(Ordering::SeqCst);
            let blocked = status.ACLineStatus == 0
                && cfg_map(|c| c.nosleep_enabled)
                && percent < cfg_map(|c| c.nosleep_battery_threshold);
            if blocked != was_blocked {
                BATTERY_BLOCKED.store(blocked, Ordering::SeqCst);
                log_line(&format!(
                    "stay awake {} by low battery (runtime pause)",
                    if blocked { "paused" } else { "resumed" }
                ));
            }
            // Battery-threshold triggers edge-detect on the polled percent;
            // on AC the battery percent is meaningless, so skip dispatch.
            if status.ACLineStatus != 0 {
                automation::on_battery(100);
            } else {
                automation::on_battery(percent);
            }
            if blocked != was_blocked
                || old_ac != (status.ACLineStatus != 0)
                || old_percent != percent
            {
                let _ = PostMessageW(Some(hwnd(&HIDDEN)), WM_REFRESH_UI, WPARAM(0), LPARAM(0));
            }
        }
    }
}

// ---- Idle warning overlay -------------------------------------------------

/// Executes one built-in system action by its config name. Shared by the
/// idle monitor, automatic tasks, the system-controls menu, and hotkeys.
pub fn execute_system_action(action: &str) {
    if let Err(error) = try_system_action(action) {
        log_line(&format!("{action} failed: {error}"));
        warn_dialog(
            "",
            &t_args(
                "msg_action_failed",
                &[&t(&format!("menu_action_{action}")), &error],
            ),
        );
    }
}

fn try_system_action(action: &str) -> Result<(), String> {
    if !system::SYSTEM_ACTIONS.contains(&action) {
        return Err(format!("unsupported system action: {action}"));
    }
    #[cfg(feature = "devtools")]
    if devtools::preview_only() {
        log_line(&format!("preview: suppressed system action {action}"));
        return Ok(());
    }
    unsafe {
        match action {
            "lock" => LockWorkStation().map_err(|error| error.to_string()),
            "screen_off" => {
                // Broadcast-only: SC_MONITORPOWER(2) powers the display(s)
                // down. Any input wakes them again; a hung window must not
                // stall the request, hence the timeout variant. The call has
                // no useful failure signal, so it always reports success.
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SYSCOMMAND,
                    WPARAM(SC_MONITORPOWER as usize),
                    LPARAM(2),
                    SMTO_ABORTIFHUNG,
                    1000,
                    None,
                );
                Ok(())
            }
            "logoff" => {
                // Logging off ends this session (and this process); no
                // shutdown privilege is required for it.
                ExitWindowsEx(EWX_LOGOFF, Default::default()).map_err(|error| error.to_string())
            }
            "sleep" | "hibernate" => {
                if !ipc::suspend_available(action == "hibernate") {
                    return Err(t_pub(if action == "hibernate" {
                        "cli_error_hibernate_unavailable"
                    } else {
                        "cli_error_sleep_unavailable"
                    }));
                }
                if SetSuspendState(u8::from(action == "hibernate"), 0, 0) != 0 {
                    Ok(())
                } else {
                    let error = windows::core::Error::from_thread();
                    // A FALSE return without a last-error code would render
                    // as "operation completed successfully".
                    Err(if error.code().0 == 0 {
                        "suspend request was rejected".to_string()
                    } else {
                        error.to_string()
                    })
                }
            }
            _ => {
                enable_shutdown_privilege()?;
                let flags = if action == "shutdown" {
                    EWX_POWEROFF | EWX_FORCEIFHUNG
                } else {
                    EWX_REBOOT | EWX_FORCEIFHUNG
                };
                ExitWindowsEx(flags, Default::default()).map_err(|error| error.to_string())
            }
        }
    }
}
/// Enables SeShutdownPrivilege in the current process token so
/// `ExitWindowsEx` can actually power off or reboot. Mirrors Go's
/// `systemaction.go` LookupPrivilegeValue + AdjustTokenPrivileges flow.
unsafe fn enable_shutdown_privilege() -> Result<(), String> {
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return Err(windows::core::Error::from_thread().to_string());
        }
        let name: Vec<u16> = "SeShutdownPrivilege".encode_utf16().chain([0]).collect();
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, PCWSTR(name.as_ptr()), &mut luid).is_err() {
            let error = windows::core::Error::from_thread().to_string();
            let _ = windows::Win32::Foundation::CloseHandle(token);
            return Err(error);
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let result = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let last_error = windows::Win32::Foundation::GetLastError();
        let _ = windows::Win32::Foundation::CloseHandle(token);
        result.map_err(|error| error.to_string())?;
        if last_error == windows::Win32::Foundation::ERROR_NOT_ALL_ASSIGNED {
            return Err(last_error.to_hresult().message().to_string());
        }
        Ok(())
    }
}

// ---- Module-facing helpers -----------------------------------------------

pub fn t_pub(key: &str) -> String {
    t(key)
}

pub fn t_args(key: &str, arguments: &[&str]) -> String {
    idletrigger_core::i18n::format(&t(key), arguments)
}

/// Window capture for devtools.
#[cfg(feature = "devtools")]
pub fn capture_client_bmp_pub(hwnd_: HWND, path: &std::path::Path) -> std::io::Result<()> {
    capture::capture_client_bmp(hwnd_, path)
}

/// Title-bar icons for secondary windows (file-based extraction).
pub fn set_window_icons_pub(hwnd_: HWND) {
    set_window_icons(hwnd_, unsafe {
        windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default()
    });
}

pub fn scale_pub(v: i32) -> i32 {
    scale(v)
}

pub fn make_font_pub(size_px: i32, weight: i32) -> windows::Win32::Graphics::Gdi::HFONT {
    make_font(size_px, weight)
}

pub fn set_control_font_pub(control: HWND, font: windows::Win32::Graphics::Gdi::HFONT) -> bool {
    set_control_font(control, font)
}

#[cfg(test)]
#[test]
fn guarded_proc_catches_panics_and_degrades_to_default() {
    let result = guarded_proc(
        "test",
        HWND(std::ptr::null_mut()),
        0x0010,
        WPARAM(1),
        LPARAM(2),
        || panic!("boom"),
    );
    // DefWindowProcW on a null HWND returns 0; reaching here at all proves
    // the panic was caught instead of aborting the process.
    assert_eq!(result.0, 0);
}

#[cfg(test)]
#[test]
fn theme_changes_survive_native_messages() {
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, PM_REMOVE, PeekMessageW, WM_THEMECHANGED,
    };
    static NATIVE_REFRESHES: AtomicU32 = AtomicU32::new(0);
    static UNGUARDED_SHOWS: AtomicU32 = AtomicU32::new(0);
    unsafe extern "system" fn observe_show(
        window: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == windows::Win32::UI::WindowsAndMessaging::WM_SHOWWINDOW && wp.0 != 0 {
            let mut cloaked = 0u32;
            unsafe {
                let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                    window,
                    windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast(),
                    size_of::<u32>() as u32,
                );
            }
            if cloaked & 1 == 0 {
                UNGUARDED_SHOWS.fetch_add(1, Ordering::SeqCst);
            }
        }
        unsafe { DefSubclassProc(window, msg, wp, lp) }
    }
    unsafe extern "system" fn observe_theme(
        window: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_THEMECHANGED {
            NATIVE_REFRESHES.fetch_add(1, Ordering::SeqCst);
            // Reentrant native notifications must not retheme the subtree again.
            theme::apply_to_all();
            request_theme_refresh();
        }
        unsafe { DefSubclassProc(window, msg, wp, lp) }
    }
    const CHILD: &str = "IDLETRIGGER_TEST_THEME_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // Separate processes still share USER32's foreground window. Hold
        // the UI test lock until the child exits, just like in-process tests.
        let _ui_test = crate::runtime::lock(&CONFIG_TEST_LOCK);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "theme_changes_survive_native_messages",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .spawn()
            .unwrap();
        // A wedged child would hold the UI test lock forever and stall every
        // other native UI test in this binary.
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("theme child timed out");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "theme child failed: {status}");
        return;
    }
    *crate::runtime::lock(&CONFIG) = Some(Default::default());
    *I18N.write().unwrap() = Some(I18n::load("en"));
    create_windows();
    assert!(tray::add(hwnd(&HIDDEN)), "test tray");
    FirstFrameGate::begin(hwnd(&PANEL)).reveal();
    unsafe {
        assert!(SetWindowSubclass(hwnd(&PANEL), Some(observe_show), 2, 0).as_bool());
        for warning in [warning::hwnd_of_warning(), hwnd(&ACTION_WARN_HWND)] {
            assert!(SetWindowSubclass(warning, Some(observe_show), 2, 0).as_bool());
        }
    }
    {
        let frame = FrameTransition::begin(hwnd(&PANEL)).expect("visible panel");
        assert!(
            FrameTransition::begin(hwnd(&PANEL)).is_none(),
            "nested update must not own the outer cloak"
        );
        drop(frame);
    }
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::GetPropW;
        let panel = hwnd(&PANEL);
        let frame = FrameTransition::begin(panel).unwrap();
        FAIL_UNCLOAK.set((panel.0 as isize, 4));
        drop(frame); // All three immediate attempts fail.
        assert!(!GetPropW(panel, FRAME_RECOVERY_PROP).is_invalid());
        frame_recovery_proc(panel, WM_TIMER, FRAME_RECOVERY_TIMER, 0);
        assert!(!GetPropW(panel, FRAME_RECOVERY_PROP).is_invalid());
        frame_recovery_proc(panel, WM_TIMER, FRAME_RECOVERY_TIMER, 0);
        assert!(GetPropW(panel, FRAME_RECOVERY_PROP).is_invalid());
        let mut cloaked = 1u32;
        windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
            panel,
            windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .unwrap();
        assert_eq!(cloaked, 0, "delayed recovery must restore visibility");
        let frame = FrameTransition::begin(panel).unwrap();
        frame_recovery_proc(panel, WM_TIMER, FRAME_RECOVERY_TIMER, 0);
        windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
            panel,
            windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .unwrap();
        assert_eq!(
            cloaked & 1,
            1,
            "stale timers must not reveal a new transaction"
        );
        drop(frame);
        let frame = FrameTransition::begin(panel).unwrap();
        FAIL_UNCLOAK.set((panel.0 as isize, 3));
        drop(frame);
        show_panel(); // User-initiated recovery does not wait for the timer.
        assert!(GetPropW(panel, FRAME_RECOVERY_PROP).is_invalid());
    }
    unsafe {
        let button = GetDlgItem(Some(hwnd(&PANEL)), IDC_THEME_SWITCH as i32).unwrap();
        assert!(SetWindowSubclass(button, Some(observe_theme), 1, 0).as_bool());
    }
    for dark in [true, false, true, false] {
        theme::force_dark(dark);
        theme::apply_to_all();
        toggle_panel();
        assert!(!unsafe { IsWindowVisible(hwnd(&PANEL)) }.as_bool());
        toggle_panel();
        assert!(unsafe { IsWindowVisible(hwnd(&PANEL)) }.as_bool());
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
            for warning in [warning::hwnd_of_warning(), hwnd(&ACTION_WARN_HWND)] {
                let foreground = GetForegroundWindow();
                let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
                FirstFrameGate::begin(warning).reveal_no_activate();
                assert!(IsWindowVisible(warning).as_bool());
                assert_eq!(GetForegroundWindow(), foreground);
                assert_eq!(
                    windows::Win32::UI::Input::KeyboardAndMouse::GetFocus(),
                    focus
                );
                let mut cloaked = 1u32;
                windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                    warning,
                    windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast(),
                    size_of::<u32>() as u32,
                )
                .unwrap();
                assert_eq!(cloaked, 0, "warning must be visible after its first frame");
                let _ = ShowWindow(warning, SW_HIDE);
            }
        }
        assert_eq!(UNGUARDED_SHOWS.load(Ordering::SeqCst), 0);
        let refreshes = NATIVE_REFRESHES.load(Ordering::SeqCst);
        assert!(refreshes > 0);
        theme::apply_to_all();
        assert_eq!(NATIVE_REFRESHES.load(Ordering::SeqCst), refreshes);
        theme::apply_to_all_after_repair();
        assert!(
            NATIVE_REFRESHES.load(Ordering::SeqCst) > refreshes,
            "system repair must refresh native styles even with the same palette"
        );
        refresh_status();
        present_layout(hwnd(&PANEL));
        unsafe {
            let setting: Vec<u16> = "ImmersiveColorSet".encode_utf16().chain([0]).collect();
            SendMessageW(
                hwnd(&HIDDEN),
                windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE,
                None,
                Some(LPARAM(setting.as_ptr() as isize)),
            );
            SendMessageW(
                hwnd(&HIDDEN),
                windows::Win32::UI::WindowsAndMessaging::WM_THEMECHANGED,
                None,
                None,
            );
            let mut msg = msg_default();
            while PeekMessageW(
                &mut msg,
                None,
                WM_REFRESH_THEME,
                WM_REFRESH_THEME,
                PM_REMOVE,
            )
            .as_bool()
            {
                DispatchMessageW(&msg);
            }
            assert!(THEME_REFRESH.is_idle());
            let mut cloaked = 1u32;
            windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                hwnd(&PANEL),
                windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
            .unwrap();
            assert_eq!(cloaked, 0, "completed frame must be visible to DWM");
        }
    }
    tray::remove();
    unsafe {
        DestroyWindow(hwnd(&PANEL)).unwrap();
        DestroyWindow(hwnd(&HIDDEN)).unwrap();
    }
}

#[cfg(test)]
mod power_state_tests {
    use super::*;

    /// Locks the truth table of the single power derivation shared by the
    /// panel status, tray tooltip, execution flags, and idle settings.
    #[test]
    fn effective_power_state_truth_table() {
        let _test = crate::runtime::lock(&CONFIG_TEST_LOCK);
        let previous_config = crate::runtime::lock(&CONFIG).replace(Default::default());
        let previous_overrides = automation::overrides();
        let previous_ac = ON_AC.swap(true, Ordering::SeqCst);
        let previous_battery = BATTERY_PERCENT.swap(100, Ordering::SeqCst);

        let set_config = |nosleep: bool, on_battery: bool, keep_screen: bool, idle: bool| {
            *crate::runtime::lock(&CONFIG) = Some(idletrigger_core::config::Config {
                nosleep_enabled: nosleep,
                nosleep_on_battery: on_battery,
                keep_screen_on: keep_screen,
                idle_enabled: idle,
                ..Default::default()
            });
        };
        let set_overrides = |stay_awake: bool,
                             pause_stay_awake: bool,
                             enable_idle: bool,
                             keep_screen_on: bool,
                             idle_minutes: i32| {
            automation::set_test_overrides(idletrigger_core::automation::EffectiveState {
                stay_awake,
                pause_stay_awake,
                enable_idle,
                keep_screen_on,
                idle_minutes,
                ..Default::default()
            });
        };

        // Manual off, idle on: idle runs, nothing requested.
        set_config(false, true, false, true);
        set_overrides(false, false, false, false, 0);
        let state = effective_power_state();
        assert!(!state.requested && !state.awake && state.idle_running());

        // Manual on: awake outranks and pauses the idle monitor.
        set_config(true, true, false, true);
        let state = effective_power_state();
        assert!(state.requested && state.awake && !state.keep_screen && !state.idle_running());

        // Battery below the threshold pauses Stay Awake at runtime only.
        ON_AC.store(false, Ordering::SeqCst);
        BATTERY_PERCENT.store(19, Ordering::SeqCst);
        let state = effective_power_state();
        assert!(state.requested && !state.awake && state.idle_running());
        // The pause is a runtime state; the config toggle stays untouched.
        assert!(
            crate::runtime::lock(&CONFIG)
                .as_ref()
                .is_some_and(|c| c.nosleep_enabled)
        );

        // Automation override keeps the screen awake alongside.
        ON_AC.store(true, Ordering::SeqCst);
        set_overrides(true, false, false, true, 0);
        let state = effective_power_state();
        assert!(state.awake && state.keep_screen);

        // Automation pause beats the override request.
        set_overrides(true, true, false, false, 0);
        let state = effective_power_state();
        assert!(state.requested && state.paused && !state.awake);

        // Idle override supplies its own minutes.
        set_config(false, true, false, false);
        set_overrides(false, false, true, false, 42);
        let state = effective_power_state();
        assert!(state.idle_requested && state.idle_running());
        // The override wins over the config's idle timeout minutes.
        assert_eq!(state.idle_minutes, 42);

        ON_AC.store(previous_ac, Ordering::SeqCst);
        BATTERY_PERCENT.store(previous_battery, Ordering::SeqCst);
        automation::set_test_overrides(previous_overrides);
        *crate::runtime::lock(&CONFIG) = previous_config;
    }

    #[test]
    fn timed_override_actives_stay_awake_without_touching_the_switch() {
        let _test = crate::runtime::lock(&CONFIG_TEST_LOCK);
        let previous_config = crate::runtime::lock(&CONFIG).replace(Default::default());
        let previous_overrides = automation::overrides();
        let previous_ac = ON_AC.swap(true, Ordering::SeqCst);
        let previous_battery = BATTERY_PERCENT.swap(100, Ordering::SeqCst);
        let previous_timed = crate::runtime::lock(&NOSLEEP_TIMED).take();

        // The overlay alone keeps the machine awake; the saved switch stays
        // off and the screen flag comes from the timed entry itself.
        *crate::runtime::lock(&NOSLEEP_TIMED) = Some(TimedNosleep {
            until: std::time::Instant::now() + std::time::Duration::from_secs(60),
            keep_screen: true,
        });
        let state = effective_power_state();
        assert!(state.requested && state.awake && state.keep_screen);
        assert!(!cfg_map(|c| c.nosleep_enabled));

        *crate::runtime::lock(&NOSLEEP_TIMED) = None;
        let state = effective_power_state();
        assert!(!state.requested && !state.awake);

        *crate::runtime::lock(&NOSLEEP_TIMED) = previous_timed;
        ON_AC.store(previous_ac, Ordering::SeqCst);
        BATTERY_PERCENT.store(previous_battery, Ordering::SeqCst);
        automation::set_test_overrides(previous_overrides);
        *crate::runtime::lock(&CONFIG) = previous_config;
    }
}

#[cfg(test)]
mod config_transaction_tests {
    use super::*;

    #[test]
    fn failed_or_stale_saves_leave_runtime_and_document_unchanged() {
        let _test = crate::runtime::lock(&CONFIG_TEST_LOCK);
        let dir = std::env::temp_dir().join(format!(
            "idletrigger-transaction-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("config.toml");
        let old_config = crate::runtime::lock(&CONFIG).replace(config::Config::default());
        let old_doc = crate::runtime::lock(&CONFIG_DOC).replace("custom = 42\n".parse().unwrap());
        let old_path = crate::runtime::lock(&CONFIG_PATH).replace(path.clone());
        let old_source = crate::runtime::lock(&CONFIG_SOURCE).take();
        let old_failed = CONFIG_LOAD_FAILED.swap(false, Ordering::SeqCst);
        edit_config(|c| c.nosleep_enabled = true).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(cfg_map(|c| c.nosleep_enabled));
        assert_eq!(
            crate::runtime::lock(&CONFIG_DOC).as_ref().unwrap()["custom"].as_integer(),
            Some(42)
        );

        std::fs::write(&path, format!("{saved}# external edit\n")).unwrap();
        assert!(edit_config(|c| c.nosleep_enabled = false).is_err());
        assert!(cfg_map(|c| c.nosleep_enabled));
        assert_eq!(
            crate::runtime::lock(&CONFIG_DOC)
                .as_ref()
                .unwrap()
                .to_string(),
            saved
        );
        std::fs::write(&path, &saved).unwrap();

        // A read-only destination makes the atomic replacement fail, after
        // candidate construction. Neither in-memory view may change.
        let original_permissions = std::fs::metadata(&path).unwrap().permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).unwrap();
        let result = edit_config(|c| c.nosleep_enabled = false);
        std::fs::set_permissions(&path, original_permissions).unwrap();
        assert!(result.is_err());
        assert!(cfg_map(|c| c.nosleep_enabled));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        assert_eq!(
            crate::runtime::lock(&CONFIG_DOC)
                .as_ref()
                .unwrap()
                .to_string(),
            saved
        );

        // Rejected external edits must not publish fallback switches, clear
        // rule caches, or advance the source baseline used for conflict checks.
        let previous_ctx_rules = crate::runtime::lock(&ctxexec::CTX_RULES).clone();
        for invalid in [
            "nosleep_enabled = \"false\"\n",
            "ctx_menu_enabled = \"true\"\n",
            "ctx_rules = 42\n",
            "automation_rules = 42\n",
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(hot_reload_config().is_err(), "accepted {invalid}");
            assert!(cfg_map(|c| c.nosleep_enabled));
            assert_eq!(
                crate::runtime::lock(&CONFIG_DOC)
                    .as_ref()
                    .unwrap()
                    .to_string(),
                saved
            );
            assert_eq!(
                crate::runtime::lock(&CONFIG_SOURCE).as_deref(),
                Some(saved.as_str())
            );
            assert_eq!(
                *crate::runtime::lock(&ctxexec::CTX_RULES),
                previous_ctx_rules
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
            assert!(!CONFIG_LOAD_FAILED.load(Ordering::SeqCst));
            assert!(edit_config(|c| c.nosleep_enabled = false).is_err());
        }
        std::fs::write(&path, &saved).unwrap();
        CONFIG_LOAD_FAILED.store(true, Ordering::SeqCst);
        assert!(edit_config(|c| c.nosleep_enabled = false).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        std::fs::remove_file(&path).unwrap();
        assert!(hot_reload_config().is_err());
        assert!(cfg_map(|c| c.nosleep_enabled));
        *crate::runtime::lock(&CONFIG) = old_config;
        *crate::runtime::lock(&CONFIG_DOC) = old_doc;
        *crate::runtime::lock(&CONFIG_PATH) = old_path;
        *crate::runtime::lock(&CONFIG_SOURCE) = old_source;
        CONFIG_LOAD_FAILED.store(old_failed, Ordering::SeqCst);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stay_awake_off_transitions_drop_the_timed_overlay_by_any_path() {
        // The overlay is cancelled by expiry, an explicit cancel, or the
        // saved switch turning off — through a panel/IPC save or an external
        // reload. A save or reload that does not touch the switch leaves it
        // armed even while the switch is already off.
        let _test = crate::runtime::lock(&CONFIG_TEST_LOCK);
        let dir = std::env::temp_dir().join(format!(
            "idletrigger-timed-overlay-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("config.toml");
        let old_config = crate::runtime::lock(&CONFIG).replace(config::Config::default());
        let old_doc = crate::runtime::lock(&CONFIG_DOC).replace("custom = 42\n".parse().unwrap());
        let old_path = crate::runtime::lock(&CONFIG_PATH).replace(path.clone());
        let old_source = crate::runtime::lock(&CONFIG_SOURCE).take();
        let old_failed = CONFIG_LOAD_FAILED.swap(false, Ordering::SeqCst);
        let previous_timed = crate::runtime::lock(&NOSLEEP_TIMED).take();
        let arm = || {
            *crate::runtime::lock(&NOSLEEP_TIMED) = Some(TimedNosleep {
                until: std::time::Instant::now() + std::time::Duration::from_secs(60),
                keep_screen: false,
            });
        };

        // Unrelated save while the switch is already off: the overlay survives.
        arm();
        edit_config(|c| c.automation_enabled = !c.automation_enabled).unwrap();
        assert!(timed_nosleep_state().is_some());

        // Turning the switch on never drops; turning it directly off does.
        edit_config(|c| c.nosleep_enabled = true).unwrap();
        assert!(timed_nosleep_state().is_some());
        edit_config(|c| c.nosleep_enabled = false).unwrap();
        assert!(timed_nosleep_state().is_none());

        // The monitor's mutual exclusion (idle on forces the switch off) drops.
        edit_config(|c| c.nosleep_enabled = true).unwrap();
        arm();
        edit_config(|c| {
            c.idle_enabled = true;
            c.nosleep_enabled = false;
        })
        .unwrap();
        assert!(timed_nosleep_state().is_none());

        // An external edit turning the switch off drops; an external edit
        // that leaves the already-off switch alone does not.
        edit_config(|c| {
            c.nosleep_enabled = true;
            c.idle_enabled = false;
        })
        .unwrap();
        arm();
        let external = std::fs::read_to_string(&path)
            .unwrap()
            .replace("nosleep_enabled = true", "nosleep_enabled = false");
        std::fs::write(&path, external).unwrap();
        hot_reload_config().unwrap();
        assert!(timed_nosleep_state().is_none());
        arm();
        let touched = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{touched}# touch\n")).unwrap();
        hot_reload_config().unwrap();
        assert!(timed_nosleep_state().is_some());

        *crate::runtime::lock(&NOSLEEP_TIMED) = previous_timed;
        *crate::runtime::lock(&CONFIG) = old_config;
        *crate::runtime::lock(&CONFIG_DOC) = old_doc;
        *crate::runtime::lock(&CONFIG_PATH) = old_path;
        *crate::runtime::lock(&CONFIG_SOURCE) = old_source;
        CONFIG_LOAD_FAILED.store(old_failed, Ordering::SeqCst);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parse_startup_args_preserves_cli_flags_and_ignores_unknown_tray_flags() {
        let os = |items: &[&str]| {
            items
                .iter()
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        };

        // Unknown `--*` before any subcommand stays ignored (forward-compat).
        let (min, delay, cli) =
            parse_startup_args(&os(&["--minimized", "--delay=12", "--future-flag"]));
        assert!(min);
        assert_eq!(delay, 12);
        assert!(cli.is_empty());

        // `--version` and `--help` route to CLI instead of launching the tray.
        let (_, _, cli) = parse_startup_args(&os(&["--version"]));
        assert_eq!(cli, vec!["--version"]);
        let (_, _, cli) = parse_startup_args(&os(&["--help"]));
        assert_eq!(cli, vec!["--help"]);

        // Flags after a CLI subcommand pass through verbatim.
        let (_, _, cli) = parse_startup_args(&os(&["nosleep", "on", "--for", "30m", "--screen"]));
        assert_eq!(cli, vec!["nosleep", "on", "--for", "30m", "--screen"]);
    }
}
