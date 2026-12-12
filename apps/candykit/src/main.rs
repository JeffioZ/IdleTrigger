//! CandyKit (v3.0, upgraded from IdleTrigger) — lightweight native Windows
//! power, day/night theme, automation, context-menu, and screen HUD utility.
//!
//! Hybrid architecture:
//! - Unique main window (`700 × 496`, resizable, remembered in `state.json`)
//!   and custom opaque rounded tray menu (`ui/tray_menu.rs`) rendered with
//!   `cpui` (CPU software rendering, system fonts, zero WebView).
//! - Lightweight Win32 system layer hosted on the main message-pumping thread:
//!   `Shell_NotifyIconW` system tray icon (`tray.rs`), `UpdateLayeredWindow`
//!   lock-key pill HUD (`popups.rs`, 50ms `GetKeyState` polling), and
//!   non-activating action/idle countdown warning cards.

#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicIsize, AtomicU8, AtomicU32, AtomicU64, Ordering,
};
use std::time::Duration;

use candykit_core::config;
use candykit_core::i18n::I18n;
use runtime::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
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
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, IDC_ARROW, KillTimer, LoadCursorW, LoadIconW, PostMessageW,
    RegisterClassW, RegisterWindowMessageW, SC_MONITORPOWER, SMTO_ABORTIFHUNG, SW_HIDE,
    SW_SHOWNOACTIVATE, SendMessageTimeoutW, SetTimer, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_DISPLAYCHANGE, WM_HOTKEY, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE,
    WM_SYSCOMMAND, WM_THEMECHANGED, WM_TIMECHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

mod appearance;
mod automation;
mod background_io;
mod ctx;
#[cfg(feature = "devtools")]
mod devtools;
mod display;
mod display_recovery;
mod dpi;
mod gpu_activity;
mod idle_monitor;
mod ipc;
mod iplocate;
mod messages;
mod net;
mod paint;
mod paths;
mod popups;
mod reg;
mod runtime;
mod selfupdate;
mod settings;
mod single_instance;
mod system;
mod theme;
mod tray;
mod ui;
mod warning;

use messages::{
    WM_ACTION_SHOW, WM_EXTERNAL_RELOAD, WM_IDLE_CANCEL, WM_IDLE_WARN, WM_IPC_REQUEST,
    WM_LOCK_NOTIFY, WM_REFRESH_THEME, WM_REFRESH_UI,
};

const APP_VERSION: &str = match option_env!("CANDYKIT_VERSION") {
    Some(v) => v,
    None => match option_env!("IDLETRIGGER_VERSION") {
        Some(v) => v,
        None => env!("CARGO_PKG_VERSION"),
    },
};

#[cfg(target_arch = "x86_64")]
const APP_ARCH: &str = "x64";
#[cfg(target_arch = "x86")]
const APP_ARCH: &str = "x86";
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
const APP_ARCH: &str = "";

pub(crate) fn build_suffix() -> &'static str {
    static SUFFIX: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    match option_env!("CANDYKIT_BUILD").or(option_env!("IDLETRIGGER_BUILD")) {
        Some(build) if !build.is_empty() => SUFFIX.get_or_init(|| format!(".{build}")),
        _ => "",
    }
}

pub(crate) fn version_with_arch() -> String {
    if APP_ARCH.is_empty() {
        format!("{APP_VERSION}{}", build_suffix())
    } else {
        format!("{APP_VERSION}{} ({APP_ARCH})", build_suffix())
    }
}

static THEME_REFRESH: theme::refresh::Requests = theme::refresh::Requests::new();

pub(crate) fn request_theme_repair_refresh() {
    enqueue_theme_refresh(true);
}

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

const STATUS_TIMER: usize = 1;
const POWER_STATUS_TIMER: usize = 3;
const LOCK_POLL_TIMER: usize = 4;
const NOSLEEP_TIMED_TIMER: usize = 5;
const BATTERY_POLL_TICKS: u32 = 120; // 250ms * 120 = 30s

#[cfg(debug_assertions)]
const SHOW_PANEL_MSG_NAME: &str = "CandyKitShowPanelDebug";
#[cfg(not(debug_assertions))]
const SHOW_PANEL_MSG_NAME: &str = "CandyKitShowPanel";

#[cfg(debug_assertions)]
const LEGACY_SHOW_PANEL_MSG_NAME: &str = "IdleTriggerShowPanelDebug";
#[cfg(not(debug_assertions))]
const LEGACY_SHOW_PANEL_MSG_NAME: &str = "IdleTriggerShowPanel";

static I18N: std::sync::RwLock<Option<I18n>> = std::sync::RwLock::new(None);
static REGISTERED_SHOW_PANEL: AtomicU32 = AtomicU32::new(0);
static REGISTERED_LEGACY_SHOW_PANEL: AtomicU32 = AtomicU32::new(0);
static DPI_SCALE: AtomicI32 = AtomicI32::new(96);

static HIDDEN: AtomicIsize = AtomicIsize::new(0);
pub static ACTION_WARN_HWND: AtomicIsize = AtomicIsize::new(0);
pub static LOCK_NOTIFY_HWND: AtomicIsize = AtomicIsize::new(0);

static IDLE_MS: AtomicI64 = AtomicI64::new(0);
static IDLE_CLOCK: std::sync::LazyLock<Mutex<idle_monitor::Clock>> =
    std::sync::LazyLock::new(|| Mutex::new(idle_monitor::Clock::default()));
static ON_AC: AtomicBool = AtomicBool::new(true);
static BATTERY_PERCENT: AtomicI32 = AtomicI32::new(100);
static BATTERY_BLOCKED: AtomicBool = AtomicBool::new(false);
static NOSLEEP_EXECUTION_ON: AtomicBool = AtomicBool::new(false);
static EXITING: AtomicBool = AtomicBool::new(false);
static SESSION_LOCKED: AtomicBool = AtomicBool::new(false);

/// Which preset chip armed timed Stay Awake (minutes: 0 = none / CLI).
static TIMED_ARMED_MINS: AtomicU64 = AtomicU64::new(0);
/// Which preset chip armed theme snooze (1 = 30m, 2 = 1h, 3 = morning, 0 = none).
static SNOOZE_ARMED_KIND: AtomicU8 = AtomicU8::new(0);

struct TimedNosleep {
    until: std::time::Instant,
    keep_screen: bool,
}
static NOSLEEP_TIMED: Mutex<Option<TimedNosleep>> = Mutex::new(None);
pub(crate) const NOSLEEP_TIMED_MAX_SECS: u64 = 24 * 60 * 60;

pub(crate) fn i18n_is_chinese() -> bool {
    match cfg_map(|c| c.language.clone()).as_str() {
        "en" => false,
        "zh-CN" => true,
        _ => unsafe { GetUserDefaultUILanguage() == 0x0804 },
    }
}

fn t(key: &str) -> String {
    I18N.read()
        .ok()
        .and_then(|guard| guard.as_ref().map(|i| i.t(key).to_string()))
        .unwrap_or_else(|| key.to_string())
}

pub(crate) fn auto_language() -> &'static str {
    let native = unsafe { GetUserDefaultUILanguage() };
    if native == 0x0804 { "zh-CN" } else { "en" }
}

pub(crate) fn apply_language(lang: &str) {
    let resolved = match lang {
        "en" => "en".to_string(),
        "zh-CN" => "zh-CN".to_string(),
        _ => auto_language().to_string(),
    };
    if let Ok(mut guard) = I18N.write() {
        *guard = Some(I18n::load(&resolved));
    }
}

pub(crate) fn hwnd(slot: &AtomicIsize) -> HWND {
    HWND(slot.load(Ordering::SeqCst) as *mut core::ffi::c_void)
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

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
            targets.push(exe_dir.join("CandyKit-panic.txt"));
        }
        if targets.is_empty() {
            targets.push(PathBuf::from("CandyKit-panic.txt"));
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

    // COM selection host arm
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "ctx-selection")
    {
        std::process::exit(ctx::menu::run());
    }

    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if raw_args.first().is_some_and(|arg| arg == "ctx") {
        std::process::exit(ctx::exec::run_ctx(&raw_args[1..]));
    }

    let (start_minimized, startup_delay, cli_args) = parse_startup_args(&raw_args);
    if !cli_args.is_empty() {
        let language = config::load(&paths::read_config_path()).config.language;
        apply_language(&language);
        #[cfg(feature = "devtools")]
        let _ = devtools::load();
        ipc::attach_console();
        std::process::exit(ipc::run_cli(&cli_args));
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    apply_language(&config::load(&paths::read_config_path()).config.language);

    let _instance_guard = match single_instance::acquire() {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            request_show_from_second_instance();
            log_line("another instance is running; requested window show and exiting");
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

    if cfg_map(|c| c.logging_enabled) {
        init_log();
    }
    for note in &relocate_notes {
        log_line(note);
    }
    log_line(&format!("data location: {}", config_path.display()));
    log_line("CandyKit starting");

    ctx::exec::reload_rules();
    if loaded.load_error.is_none() && loaded.field_errors.is_none() {
        ctx::menu::sync("startup");
    }

    selfupdate::restore_ready_phase();
    #[cfg(feature = "devtools")]
    let diagnostics = devtools::ENABLED.load(Ordering::SeqCst);
    #[cfg(not(feature = "devtools"))]
    let diagnostics = false;
    if !diagnostics
        && !cfg!(debug_assertions)
        && let Err(error) = system::autostart_ensure_current()
    {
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
        log_line(&format!("config fields reset to defaults: {fields}"));
        warn_dialog("", &t_args("warning_config_fields", &[fields]));
    }

    if startup_delay > 0 {
        std::thread::sleep(Duration::from_secs(startup_delay));
    }

    unsafe {
        DPI_SCALE.store(GetDpiForSystem() as i32, Ordering::SeqCst);
    }
    theme::refresh_from_registry();
    #[cfg(feature = "devtools")]
    devtools::apply_theme_override();

    unsafe {
        let name = wide(SHOW_PANEL_MSG_NAME);
        REGISTERED_SHOW_PANEL.store(
            RegisterWindowMessageW(PCWSTR(name.as_ptr())),
            Ordering::SeqCst,
        );
        let legacy_name = wide(LEGACY_SHOW_PANEL_MSG_NAME);
        REGISTERED_LEGACY_SHOW_PANEL.store(
            RegisterWindowMessageW(PCWSTR(legacy_name.as_ptr())),
            Ordering::SeqCst,
        );
    }

    create_system_windows();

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

    let tray_alive = tray::add(hwnd(&HIDDEN));
    if !tray_alive {
        log_line("tray creation failed; keeping main window visible");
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
    let theme_worker = theme::engine::spawn();
    spawn_config_watcher();
    #[cfg(feature = "devtools")]
    devtools::maybe_show_warning_preview();
    ipc::spawn_server();

    refresh_battery();
    apply_stay_awake();
    refresh_status();
    spawn_idle_thread();
    selfupdate::cleanup_on_startup();

    // Run cpui background-capable event loop on this Win32 main thread.
    ui::run(!start_minimized || !tray_alive);

    // Graceful shutdown after cpui exits
    EXITING.store(true, Ordering::SeqCst);
    display_recovery::changed();
    theme::engine::wake();
    system::unregister_all();
    tray::set_tooltip(&t("status_exiting"));
    unsafe {
        let _ = SetThreadExecutionState(ES_CONTINUOUS);
        for window in [warning::hwnd_of_warning(), hwnd(&ACTION_WARN_HWND)] {
            if !window.is_invalid() {
                let _ = ShowWindow(window, SW_HIDE);
            }
        }
    }
    finish_worker_on_ui_thread(theme_worker);
    ctx::finish_classic_restart();
    tray::remove();
    log_line("CandyKit exited");
}

pub(crate) fn finish_worker_on_ui_thread(worker: std::thread::JoinHandle<()>) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW,
    };
    let mut msg = MSG::default();
    let mut next_notice = std::time::Instant::now();
    while !worker.is_finished() {
        if std::time::Instant::now() >= next_notice {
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

fn request_show_from_second_instance() {
    if ipc::send("open").is_some_and(|reply| !reply.starts_with("err:")) {
        return;
    }
    unsafe {
        for (msg_name, slot) in [
            (SHOW_PANEL_MSG_NAME, &REGISTERED_SHOW_PANEL),
            (LEGACY_SHOW_PANEL_MSG_NAME, &REGISTERED_LEGACY_SHOW_PANEL),
        ] {
            let name = wide(msg_name);
            let message = RegisterWindowMessageW(PCWSTR(name.as_ptr()));
            if message == 0 {
                continue;
            }
            slot.store(message, Ordering::SeqCst);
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
}

// ---- Retained Win32 hidden message host & popup cards --------------------

fn create_system_windows() {
    if runtime::config_path().is_none() {
        let path = std::env::temp_dir().join(format!("candykit-ui-{}.toml", std::process::id()));
        runtime::ensure_config_path(path);
    }
    unsafe {
        let instance = GetModuleHandleW(None).expect("module handle");
        register_class(
            instance,
            w!("CandyKitHiddenWindow"),
            hidden_proc,
            windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES(0),
        );
        register_class(
            instance,
            w!("CandyKitIdleWarning"),
            warning::warning_proc,
            windows::Win32::UI::WindowsAndMessaging::CS_DROPSHADOW,
        );

        let hidden = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("CandyKitHiddenWindow"),
            w!("CandyKitHidden"),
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

        // 50ms lock-key polling strictly on this message-pumping UI thread.
        let _ = SetTimer(Some(hidden), LOCK_POLL_TIMER, 50, None);
        // 1s status ticker keeping tray tooltip & timed overlay countdown live.
        let _ = SetTimer(Some(hidden), STATUS_TIMER, 1000, None);

        if windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(
            hidden,
            windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
        )
        .is_err()
        {
            log_line("WTSRegisterSessionNotification failed; lock triggers disabled");
        }

        warning::ensure_created();
        popups::create();
        popups::lock_create();
    }
}

fn register_class(
    instance: windows::Win32::Foundation::HMODULE,
    name: PCWSTR,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    style: windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES,
) {
    unsafe {
        #[allow(clippy::manual_dangling_ptr)]
        let icon =
            LoadIconW(Some(instance.into()), PCWSTR(1usize as *const u16)).unwrap_or_default();
        let wc = WNDCLASSW {
            style,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon,
            hbrBackground: theme::bg_brush(),
            ..Default::default()
        };
        let atom = RegisterClassW(&wc);
        assert!(atom != 0, "RegisterClassW failed");
    }
}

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
        let legacy_registered = REGISTERED_LEGACY_SHOW_PANEL.load(Ordering::SeqCst);
        if (registered != 0 && msg == registered)
            || (legacy_registered != 0 && msg == legacy_registered)
        {
            show_panel();
            return LRESULT(0);
        }
        if tray::is_taskbar_created(msg) {
            tray::on_taskbar_created();
            return LRESULT(0);
        }
        match msg {
            WM_REFRESH_THEME => {
                let _force = THEME_REFRESH.begin();
                if theme::refresh_from_registry() {
                    log_line("system theme changed");
                }
                theme::apply_to_all();
                refresh_status();
                if THEME_REFRESH.finish() {
                    post_theme_refresh();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == STATUS_TIMER => {
                static LAST_MIN: AtomicI32 = AtomicI32::new(-1);
                refresh_status();
                let st = windows::Win32::System::SystemInformation::GetLocalTime();
                let cur_min = st.wHour as i32 * 60 + st.wMinute as i32;
                let minute_flipped = LAST_MIN.swap(cur_min, Ordering::SeqCst) != cur_min;
                if timed_nosleep_state().is_some() || (minute_flipped && ui::is_main_visible()) {
                    ui::notify_refresh();
                }
                if ui::take_idle_reclaim_due() {
                    ui::request_reclaim_idle();
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == POWER_STATUS_TIMER => {
                let _ = KillTimer(Some(hwnd_), POWER_STATUS_TIMER);
                refresh_battery();
                apply_stay_awake();
                refresh_status();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == NOSLEEP_TIMED_TIMER => {
                let _ = KillTimer(Some(hwnd_), NOSLEEP_TIMED_TIMER);
                if crate::runtime::lock(&NOSLEEP_TIMED).take().is_some() {
                    TIMED_ARMED_MINS.store(0, Ordering::SeqCst);
                    apply_stay_awake();
                    refresh_status();
                    ui::push_toast(ui::state::ToastKind::Info, t_pub("toast_timed_ended"));
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == LOCK_POLL_TIMER => {
                drain_classic_restart_result();
                popups::poll();
                popups::poll_escape();
                LRESULT(0)
            }
            WM_WTSSESSION_CHANGE => {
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
                    request_app_quit();
                    return LRESULT(0);
                }
                drain_classic_restart_result();
                apply_stay_awake();
                refresh_status();
                if let Some(error) = selfupdate::take_error() {
                    ui::push_toast(ui::state::ToastKind::Error, error);
                }
                if let Some(message) = selfupdate::take_feedback() {
                    ui::push_toast(ui::state::ToastKind::Success, message);
                }
                if let Some(offer) = selfupdate::take_update_prompt() {
                    ui::open_update_offer(offer);
                }
                finish_theme_requests();
                automation::show_save_errors();
                ui::notify_refresh();
                LRESULT(0)
            }
            WM_POWERBROADCAST if wparam.0 == 0x8013 => {
                let _ = SetTimer(Some(hwnd_), POWER_STATUS_TIMER, 1000, None);
                LRESULT(1)
            }
            WM_POWERBROADCAST => {
                if wparam.0 == 18 || wparam.0 == 7 {
                    log_line("power resume detected");
                    if wparam.0 == 18 {
                        automation::on_resume();
                        crate::runtime::lock(&IDLE_CLOCK).restart(std::time::Instant::now());
                        warning::hide_warning("power resume");
                        popups::restart_after_resume();
                    }
                    retire_expired_timed_nosleep();
                    refresh_battery();
                    apply_stay_awake();
                    display_recovery::environment_changed(false, true);
                    theme::refresh_from_registry();
                    theme::apply_to_all();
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
                static ANNOUNCED: Mutex<Option<String>> = Mutex::new(None);
                if let Err(error) = hot_reload_config() {
                    let first_time = runtime::lock(&ANNOUNCED).as_deref() != Some(error.as_str());
                    if first_time {
                        *runtime::lock(&ANNOUNCED) = Some(error.clone());
                        log_line(&format!("external config reload failed: {error}"));
                        ui::push_toast(
                            ui::state::ToastKind::Error,
                            t_args("warning_config_reload_rejected", &[&error]),
                        );
                    }
                } else {
                    *runtime::lock(&ANNOUNCED) = None;
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                display_recovery::environment_changed(true, false);
                LRESULT(0)
            }
            WM_TIMECHANGE => {
                theme::engine::wake();
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                dpi::refresh_text_scale();
                if theme::contrast::refresh() || theme::is_color_set_change(lparam.0) {
                    request_theme_refresh();
                }
                ui::notify_refresh();
                LRESULT(0)
            }
            WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                request_theme_refresh();
                LRESULT(0)
            }
            WM_HOTKEY => {
                let id = wparam.0 as u32;
                if id == system::HOTKEY_IDS[0] {
                    log_line("hotkey: sleep");
                    execute_system_action("sleep");
                } else if id == system::HOTKEY_IDS[1] {
                    log_line("hotkey: lock");
                    execute_system_action("lock");
                } else if id == system::HOTKEY_IDS[2] {
                    log_line("hotkey: toggle stay awake");
                    toggle_nosleep_from_outside();
                } else if id == system::HOTKEY_IDS[3] {
                    log_line("hotkey: manual theme switch");
                    theme::engine::manual_switch();
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd_, msg, wparam, lparam),
        }
    })
}

fn drain_classic_restart_result() {
    if let Some(res) = ctx::take_classic_result() {
        match res {
            Ok(enabled) => {
                ui::push_toast(
                    ui::state::ToastKind::Success,
                    t_pub(if enabled {
                        "toast_win11_classic_on"
                    } else {
                        "toast_win11_classic_off"
                    }),
                );
            }
            Err(err) => {
                ui::push_toast(ui::state::ToastKind::Error, err);
            }
        }
        ui::notify_refresh();
    }
}

fn finish_theme_requests() {
    use theme::engine::Completion;
    let completions = theme::engine::take_completions();
    for completion in completions {
        match completion {
            Completion::Switch(Err(error)) => {
                log_line(&format!("manual theme switch failed: {error}"));
                ui::push_toast(
                    ui::state::ToastKind::Error,
                    t_args("theme_switch_failed", &[&error]),
                );
            }
            Completion::Switch(Ok(())) => {}
            Completion::Appearance(Err(error)) => {
                ui::push_toast(
                    ui::state::ToastKind::Error,
                    t_args("theme_appearance_failed", &[&error]),
                );
            }
            Completion::Appearance(Ok(())) => {}
            Completion::Restore(_id, (wall_res, cur_res)) => {
                let mut ok_parts = Vec::new();
                let mut err_parts = Vec::new();
                if let Some(res) = wall_res {
                    match res {
                        Ok(()) => ok_parts.push(t_pub("settings_row_wallpaper")),
                        Err(e) => {
                            err_parts.push(format!("{}: {e}", t_pub("settings_row_wallpaper")))
                        }
                    }
                }
                if let Some(res) = cur_res {
                    match res {
                        Ok(()) => ok_parts.push(t_pub("settings_row_cursor")),
                        Err(e) => err_parts.push(format!("{}: {e}", t_pub("settings_row_cursor"))),
                    }
                }
                if err_parts.is_empty() && !ok_parts.is_empty() {
                    ui::push_toast(
                        ui::state::ToastKind::Success,
                        t_args("settings_restore_done", &[&ok_parts.join(" / ")]),
                    );
                } else if !ok_parts.is_empty() {
                    ui::push_toast(
                        ui::state::ToastKind::Warning,
                        t_args(
                            "settings_restore_partial",
                            &[&ok_parts.join(" / "), &err_parts.join("; ")],
                        ),
                    );
                } else if !err_parts.is_empty() {
                    ui::push_toast(
                        ui::state::ToastKind::Error,
                        t_args("settings_restore_failed", &[&err_parts.join("; ")]),
                    );
                }
            }
            Completion::Repair(result) => {
                request_theme_repair_refresh();
                match result {
                    Ok(()) => {
                        log_line("theme repair completed");
                        ui::push_toast(ui::state::ToastKind::Success, t_pub("theme_repair_done"));
                    }
                    Err(error) => {
                        log_line(&format!("theme repair failed: {error}"));
                        ui::push_toast(
                            ui::state::ToastKind::Error,
                            t_args("theme_repair_failed", &[&error]),
                        );
                    }
                }
            }
        }
    }
}

pub(crate) fn guarded_proc(
    name: &str,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    body: impl FnOnce() -> LRESULT,
) -> LRESULT {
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

// ---- Window & Tray commands ----------------------------------------------

pub fn show_panel() {
    ui::show_main_window();
}

pub fn toggle_panel() {
    ui::toggle_main_window();
}

pub fn request_app_quit() {
    ui::request_quit();
}

pub fn tray_check_update() {
    selfupdate::manual_check_prompting();
}

pub fn toggle_nosleep_from_outside() {
    let was_idle = cfg_map(|c| c.idle_enabled);
    let next = !cfg_map(|c| c.nosleep_enabled);
    if let Err(err) = edit_config(|c| {
        c.nosleep_enabled = next;
        if next {
            c.idle_enabled = false;
        }
    }) {
        ui::push_toast(ui::state::ToastKind::Error, err);
        return;
    }
    if next && was_idle {
        ui::push_toast(
            ui::state::ToastKind::Warning,
            t_pub("toast_nosleep_paused_idle"),
        );
    }
    apply_stay_awake();
    refresh_status();
    ui::notify_refresh();
}

pub fn toggle_idle_from_outside() {
    let was_awake = cfg_map(|c| c.nosleep_enabled) || timed_nosleep_state().is_some();
    let next = !cfg_map(|c| c.idle_enabled);
    if let Err(err) = edit_config(|c| {
        c.idle_enabled = next;
        if next {
            c.nosleep_enabled = false;
        }
    }) {
        ui::push_toast(ui::state::ToastKind::Error, err);
        return;
    }
    if next {
        clear_timed_nosleep();
        if was_awake {
            ui::push_toast(
                ui::state::ToastKind::Warning,
                t_pub("toast_idle_paused_nosleep"),
            );
        }
    }
    apply_stay_awake();
    refresh_status();
    ui::notify_refresh();
}

pub(crate) fn timed_armed_minutes() -> Option<u64> {
    let v = TIMED_ARMED_MINS.load(Ordering::SeqCst);
    (v > 0).then_some(v)
}

pub(crate) fn set_timed_nosleep_preset(mins: u64) {
    set_timed_nosleep(mins * 60, false);
    TIMED_ARMED_MINS.store(mins, Ordering::SeqCst);
}

pub(crate) fn snooze_armed_kind() -> Option<u8> {
    let v = SNOOZE_ARMED_KIND.load(Ordering::SeqCst);
    (v > 0).then_some(v)
}

pub(crate) fn set_theme_snooze_preset(kind: u8) {
    match kind {
        1 => theme::engine::snooze(30),
        2 => theme::engine::snooze(60),
        _ => theme::engine::snooze_until_morning(),
    }
    SNOOZE_ARMED_KIND.store(kind, Ordering::SeqCst);
    refresh_status();
}

pub(crate) fn clear_theme_snooze() {
    theme::engine::snooze_cancel();
    SNOOZE_ARMED_KIND.store(0, Ordering::SeqCst);
    refresh_status();
}

pub(crate) fn warn_dialog(heading: &str, body: &str) {
    let text = match (heading.is_empty(), body.is_empty()) {
        (true, _) => body.to_string(),
        (_, true) => heading.to_string(),
        _ => format!("{heading}\r\n\r\n{body}"),
    };
    let text_wide = wide(&text);
    let title_wide = wide(&t_pub("app_title"));
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            None,
            PCWSTR(text_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::MB_OK
                | windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING,
        );
    }
}

// ---- External config hot reload ------------------------------------------

fn hot_reload_config() -> Result<(), String> {
    let (config, stay_awake_turned_off) = runtime::reload_config()?;
    if stay_awake_turned_off {
        sync_timed_with_manual();
    }
    apply_language(&config.language);
    ctx::menu::sync("reload");
    theme::engine::wake();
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
    refresh_status();
    theme::apply_to_all();
    ui::notify_refresh();
    log_line("config reloaded from external change");
    Ok(())
}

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
                    if runtime::config_source().as_ref() != Some(&text)
                        || runtime::has_reload_error()
                    {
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

// ---- Effective Power State & Tray Tooltip --------------------------------

pub(crate) struct EffectivePowerState {
    pub requested: bool,
    pub paused: bool,
    pub lock_paused: bool,
    pub battery_allowed: bool,
    pub awake: bool,
    pub keep_screen: bool,
    pub idle_requested: bool,
    pub idle_paused: bool,
    pub idle_minutes: i32,
}

impl EffectivePowerState {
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

pub(crate) fn refresh_status() {
    if timed_nosleep_state().is_none() {
        TIMED_ARMED_MINS.store(0, Ordering::SeqCst);
    }
    if theme::engine::snooze_deadline().is_none() {
        SNOOZE_ARMED_KIND.store(0, Ordering::SeqCst);
    }
    let power = effective_power_state();
    let effective_nosleep = NOSLEEP_EXECUTION_ON.load(Ordering::SeqCst);
    let idle_running = power.idle_requested && !power.idle_paused && !effective_nosleep;
    tray_update_tooltip(&build_tray_tooltip(effective_nosleep, idle_running, &power));
    tray::refresh_theme_icon();
}

fn tray_update_tooltip(lines: &[(u8, String)]) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let utf16_len = |text: &str| text.encode_utf16().count();
    let mut text = lines
        .iter()
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if utf16_len(&text) > 118
        && let Some((first, rest)) = text.split_once('\n')
        && let Some((bare_name, _)) = first.split_once(" v")
    {
        let candidate = format!("{bare_name}\n{rest}");
        if utf16_len(&candidate) <= 118 {
            text = candidate;
        }
    }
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
    if tray::set_tooltip(&text) {
        *last = Some(text);
    }
}

fn build_tray_tooltip(
    effective_nosleep: bool,
    idle_running: bool,
    power: &EffectivePowerState,
) -> Vec<(u8, String)> {
    let line = |key: &str, value: String| t_args("status_line", &[&t(key), &value]);
    let mut lines = vec![(
        0u8,
        if APP_VERSION.is_empty() || APP_VERSION == "dev" {
            "CandyKit".to_string()
        } else {
            format!("CandyKit v{APP_VERSION}")
        },
    )];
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
            t("home_awake_on")
        }
    } else if power.requested && !power.awake {
        t("status_paused")
    } else {
        t("home_awake_off")
    };
    lines.push((0, line("tooltip_nosleep", stay_awake)));

    if effective_nosleep
        && (manual_on || task_awake)
        && let Some((remaining, _)) = timed
    {
        lines.push((
            3,
            line("tooltip_nosleep_timed", format_remaining(remaining)),
        ));
    }

    if idle_running {
        let action_label = t(&format!(
            "menu_action_{}",
            cfg_map(|c| c.idle_action.clone())
        ));
        lines.push((
            1,
            line(
                "tooltip_idle",
                t_args(
                    "tray_idle_format",
                    &[&power.idle_minutes.to_string(), &action_label],
                ),
            ),
        ));
    } else if power.idle_requested && (effective_nosleep || power.idle_paused) {
        lines.push((1, line("tooltip_idle", t("status_paused"))));
    } else {
        lines.push((1, line("tooltip_idle", t("home_awake_off"))));
    }

    let enabled_count = runtime::lock(&automation::RULES)
        .iter()
        .filter(|r| r.enabled)
        .count();
    if enabled_count > 0 {
        lines.push((
            2,
            line(
                "tooltip_automation",
                t_args("status_automation_count", &[&enabled_count.to_string()]),
            ),
        ));
    }
    lines
}

fn format_remaining(duration: Duration) -> String {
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

// ---- Stay Awake & Timed Overlay ------------------------------------------

pub(crate) fn timed_nosleep_state() -> Option<(Duration, bool)> {
    let guard = runtime::lock(&NOSLEEP_TIMED);
    let timed = guard.as_ref()?;
    let now = std::time::Instant::now();
    (now < timed.until).then(|| (timed.until - now, timed.keep_screen))
}

pub(crate) fn set_timed_nosleep(seconds: u64, keep_screen: bool) {
    let seconds = seconds.clamp(1, NOSLEEP_TIMED_MAX_SECS);
    TIMED_ARMED_MINS.store(0, Ordering::SeqCst);
    *runtime::lock(&NOSLEEP_TIMED) = Some(TimedNosleep {
        until: std::time::Instant::now() + Duration::from_secs(seconds),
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
    }
    apply_stay_awake();
    refresh_status();
    ui::notify_refresh();
}

pub(crate) fn clear_timed_nosleep() {
    TIMED_ARMED_MINS.store(0, Ordering::SeqCst);
    if runtime::lock(&NOSLEEP_TIMED).take().is_some() {
        unsafe {
            let _ = KillTimer(Some(hwnd(&HIDDEN)), NOSLEEP_TIMED_TIMER);
        }
        apply_stay_awake();
        refresh_status();
        ui::notify_refresh();
    }
}

fn retire_expired_timed_nosleep() {
    let expired = runtime::lock(&NOSLEEP_TIMED)
        .as_ref()
        .is_some_and(|timed| std::time::Instant::now() >= timed.until);
    if expired {
        clear_timed_nosleep();
    }
}

pub(crate) fn sync_timed_with_manual() {
    if !cfg_map(|c| c.nosleep_enabled) {
        clear_timed_nosleep();
    }
}

pub(crate) fn apply_stay_awake() {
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

// ---- FirstFrameGate (used by retained Win32 countdown warning cards) -----

pub struct FirstFrameGate {
    window: HWND,
    cloaked: bool,
    transitions_disabled: bool,
}

const DWMWA_TRANSITIONS_FORCED_DISABLED: u32 = 3;
const DWMWA_CLOAK: u32 = 13;

fn set_dwm_boolean(window: HWND, attribute: u32, enabled: bool) -> bool {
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

fn present_frame(window: HWND) {
    use windows::Win32::Graphics::Gdi::{
        InvalidateRect, RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
        REDRAW_WINDOW_FLAGS, RedrawWindow,
    };
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
        let _ = RedrawWindow(
            Some(window),
            None,
            None,
            REDRAW_WINDOW_FLAGS(
                RDW_INVALIDATE.0 | RDW_ALLCHILDREN.0 | RDW_UPDATENOW.0 | RDW_FRAME.0,
            ),
        );
    }
}

impl FirstFrameGate {
    pub fn begin(window: HWND) -> Self {
        let transitions_disabled = set_dwm_boolean(window, DWMWA_TRANSITIONS_FORCED_DISABLED, true);
        let cloaked = set_dwm_boolean(window, DWMWA_CLOAK, true);
        Self {
            window,
            cloaked,
            transitions_disabled,
        }
    }

    pub fn reveal_no_activate(self) {
        self.reveal_with(SW_SHOWNOACTIVATE);
    }

    fn reveal_with(mut self, command: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD) {
        unsafe {
            let _ = ShowWindow(self.window, command);
            present_frame(self.window);
            if self.cloaked {
                let _ = set_dwm_boolean(self.window, DWMWA_CLOAK, false);
                present_frame(self.window);
            }
            if self.transitions_disabled {
                set_dwm_boolean(self.window, DWMWA_TRANSITIONS_FORCED_DISABLED, false);
                self.transitions_disabled = false;
            }
        }
    }
}

// ---- Idle Monitor & Battery Polling --------------------------------------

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
    let min_warning = Duration::from_secs(candykit_core::automation::MIN_WARNING_SECONDS as u64);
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
    runtime::lock(&IDLE_CLOCK).sample(std::time::Instant::now(), input, settings)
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
                            runtime::lock(&IDLE_CLOCK).restart(std::time::Instant::now());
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
                theme::engine::wake();
            }
            let percent = if status.BatteryLifePercent <= 100 {
                status.BatteryLifePercent as i32
            } else {
                100
            };
            let old_percent = BATTERY_PERCENT.swap(percent, Ordering::SeqCst);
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
            let ac_known = status.ACLineStatus == 0 || status.ACLineStatus == 1;
            let has_battery = status.BatteryFlag & 128 == 0;
            if ac_known && has_battery && status.BatteryLifePercent <= 100 {
                automation::on_battery(status.ACLineStatus == 1, status.BatteryLifePercent as i32);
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

// ---- System Actions ------------------------------------------------------

pub fn execute_system_action(action: &str) {
    if let Err(error) = try_system_action(action) {
        log_line(&format!("{action} failed: {error}"));
        ui::push_toast(
            ui::state::ToastKind::Error,
            t_args(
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
                SendMessageTimeoutW(
                    windows::Win32::UI::WindowsAndMessaging::HWND_BROADCAST,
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
        let name = wide("SeShutdownPrivilege");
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
    candykit_core::i18n::format(&t(key), arguments)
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
    assert_eq!(result.0, 0);
}
