//! Developer diagnostics, compiled only with `--features devtools` and
//! enabled at runtime by `CANDYKIT_DEVTOOLS=1` (legacy `IDLETRIGGER_DEVTOOLS=1`
//! also accepted). Diagnostic overrides are runtime-only and do not rewrite
//! the user's configuration.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

pub static FORCE_LOG: AtomicBool = AtomicBool::new(false);
pub static ENABLED: AtomicBool = AtomicBool::new(false);
pub static INPUT_TRACE: AtomicBool = AtomicBool::new(false);
pub static IDLE_MONITOR_TEST: AtomicBool = AtomicBool::new(false);
pub static IDLE_TEST_SECONDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static WARNING_PREVIEW: AtomicBool = AtomicBool::new(false);
static ACTION_WARNING_PREVIEW: AtomicBool = AtomicBool::new(false);
pub static UPDATE_PREVIEW: AtomicBool = AtomicBool::new(false);
static THEME_OVERRIDE: AtomicI32 = AtomicI32::new(0); // 0 none, 1 dark, 2 light

fn env_var(suffix: &str) -> Result<String, std::env::VarError> {
    std::env::var(format!("CANDYKIT_DEVTOOLS{suffix}"))
        .or_else(|_| std::env::var(format!("IDLETRIGGER_DEVTOOLS{suffix}")))
}

/// Preview sessions never dispatch real system actions.
pub fn preview_only() -> bool {
    WARNING_PREVIEW.load(Ordering::SeqCst) || ACTION_WARNING_PREVIEW.load(Ordering::SeqCst)
}

pub fn load() -> bool {
    let Ok(master) = env_var("") else {
        return false;
    };
    if master != "1" {
        return false;
    }
    ENABLED.store(true, Ordering::SeqCst);
    let mut active = false;
    if env_var("_LOG").as_deref() == Ok("1") {
        FORCE_LOG.store(true, Ordering::SeqCst);
        active = true;
    }
    if env_var("_INPUT_TRACE").as_deref() == Ok("1") {
        INPUT_TRACE.store(true, Ordering::SeqCst);
        FORCE_LOG.store(true, Ordering::SeqCst);
        active = true;
    }
    if let Ok(secs) = env_var("_IDLE_MONITOR_SECONDS")
        && let Ok(secs) = secs.parse::<u32>()
        && (10..=600).contains(&secs)
    {
        IDLE_MONITOR_TEST.store(true, Ordering::SeqCst);
        IDLE_TEST_SECONDS.store(secs, Ordering::SeqCst);
        active = true;
    }
    if env_var("_WARNING_PREVIEW").as_deref() == Ok("1") {
        WARNING_PREVIEW.store(true, Ordering::SeqCst);
        active = true;
    }
    if env_var("_ACTION_WARNING").as_deref() == Ok("1") {
        ACTION_WARNING_PREVIEW.store(true, Ordering::SeqCst);
        active = true;
    }
    if env_var("_UPDATE_PREVIEW").as_deref() == Ok("1") {
        UPDATE_PREVIEW.store(true, Ordering::SeqCst);
        active = true;
    }
    if let Ok(theme) = env_var("_THEME") {
        match theme.as_str() {
            "dark" => {
                THEME_OVERRIDE.store(1, Ordering::SeqCst);
                active = true;
            }
            "light" => {
                THEME_OVERRIDE.store(2, Ordering::SeqCst);
                active = true;
            }
            _ => {}
        }
    }
    active
}

pub fn apply_theme_override() {
    match THEME_OVERRIDE.load(Ordering::SeqCst) {
        1 => crate::theme::force_dark(true),
        2 => crate::theme::force_dark(false),
        _ => {}
    }
}

pub fn apply_config_overrides(config: &mut candykit_core::config::Config) {
    for pair in env_var("_CONFIG_KV")
        .unwrap_or_default()
        .split(';')
        .filter(|kv| !kv.is_empty())
    {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key {
            "theme_mode" => config.theme_mode = value.to_string(),
            "theme_ip_location_enabled" => {
                config.theme_ip_location_enabled = value == "1" || value == "true"
            }
            "lock_keys_enabled" => config.lock_keys_enabled = value == "1" || value == "true",
            _ => {}
        }
    }
}

pub fn apply_idle_test(config: &mut candykit_core::config::Config) {
    if IDLE_MONITOR_TEST.load(Ordering::SeqCst) {
        config.idle_enabled = true;
        config.idle_timeout_minutes =
            ((IDLE_TEST_SECONDS.load(Ordering::SeqCst) / 60) as i32).max(1);
        config.idle_action = "lock".into();
        config.idle_warning_seconds = 5;
    }
    if FORCE_LOG.load(Ordering::SeqCst) {
        config.logging_enabled = true;
    }
}

pub fn maybe_show_warning_preview() {
    if WARNING_PREVIEW.load(Ordering::SeqCst) {
        crate::warning::popups_show_warning_preview();
    }
    if ACTION_WARNING_PREVIEW.load(Ordering::SeqCst) {
        let pending = crate::automation::PendingAction {
            rule: None,
            action: "restart".into(),
            seconds: 10,
            once_date: None,
            rule_id: crate::t_pub("countdown_preview_rule"),
        };
        *crate::runtime::lock(&crate::automation::PENDING_ACTION) = Some(pending);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(crate::hwnd(&crate::HIDDEN)),
                crate::WM_ACTION_SHOW,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
}

pub fn trace_input(event: &str) {
    if INPUT_TRACE.load(Ordering::SeqCst) {
        crate::log_line(&format!("input-trace: {event}"));
    }
}

pub fn trace_idle_sample(tick: Option<u32>) {
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
    if !INPUT_TRACE.load(Ordering::SeqCst) {
        return;
    }
    let current = tick.unwrap_or(u32::MAX);
    if LAST.swap(current, Ordering::SeqCst) != current {
        trace_input(if tick.is_some() {
            "last-input timestamp changed"
        } else {
            "input state unavailable"
        });
    }
}
