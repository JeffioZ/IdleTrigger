//! Idle-action countdown warning state machine rendered by the unified `cpui`
//! non-activating countdown card (`ui::countdown::CountdownKind::Idle`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::ui::countdown::{CountdownKind, CountdownSnapshot};

static WARNING_ACTIVE: AtomicBool = AtomicBool::new(false);
static WARN_SECONDS_LEFT: AtomicI32 = AtomicI32::new(0);
static WARN_SECONDS_TOTAL: AtomicI32 = AtomicI32::new(30);
pub(crate) static WARNING_PREVIEW_SESSION: AtomicBool = AtomicBool::new(false);
static WARN_ACTION: Mutex<String> = Mutex::new(String::new());
static WARN_DEADLINE: Mutex<Option<Instant>> = Mutex::new(None);

fn t(key: &str) -> String {
    crate::t_pub(key)
}

pub(crate) fn show_warning() {
    let secs = if !WARNING_PREVIEW_SESSION.load(Ordering::SeqCst) {
        crate::sample_idle_clock();
        let countdown = crate::runtime::lock(&crate::IDLE_CLOCK).countdown(Instant::now());
        let Some((seconds, action)) = countdown else {
            return;
        };
        WARN_SECONDS_LEFT.store(seconds as i32, Ordering::SeqCst);
        WARN_SECONDS_TOTAL.store((seconds as i32).max(1), Ordering::SeqCst);
        *crate::runtime::lock(&WARN_ACTION) = action;
        seconds as i32
    } else {
        let left = WARN_SECONDS_LEFT.load(Ordering::SeqCst).max(1);
        WARN_SECONDS_TOTAL.store(left, Ordering::SeqCst);
        left
    };
    WARNING_ACTIVE.store(true, Ordering::SeqCst);
    if secs <= 0 {
        tick_warning();
        return;
    }
    *crate::runtime::lock(&WARN_DEADLINE) = Some(Instant::now() + Duration::from_secs(secs as u64));
    unsafe {
        let _ = SetTimer(
            Some(crate::hwnd(&crate::HIDDEN)),
            crate::IDLE_WARN_TIMER,
            1000,
            None,
        );
    }
    crate::ui::open_countdown(CountdownKind::Idle);
    crate::log_line("idle warning shown");
}

pub(crate) fn is_active() -> bool {
    WARNING_ACTIVE.load(Ordering::SeqCst)
}

pub(crate) fn active_seconds_left() -> Option<i32> {
    if !WARNING_ACTIVE.load(Ordering::SeqCst) {
        return None;
    }
    let left = WARN_SECONDS_LEFT.load(Ordering::SeqCst);
    (left > 0).then_some(left)
}

pub(crate) fn snapshot() -> Option<CountdownSnapshot> {
    if !is_active() {
        return None;
    }
    let total = WARN_SECONDS_TOTAL.load(Ordering::SeqCst).max(1) as f64;
    let (secs, progress) = if let Some(deadline) = *crate::runtime::lock(&WARN_DEADLINE) {
        let rem_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis();
        let secs = rem_ms.div_ceil(1000).clamp(1, u128::from(u32::MAX)) as u32;
        let progress = (rem_ms as f64 / (total * 1000.0)).clamp(0.0, 1.0);
        (secs, progress)
    } else {
        let left = WARN_SECONDS_LEFT.load(Ordering::SeqCst).max(1) as u32;
        let progress = (f64::from(left) / total).clamp(0.0, 1.0);
        (left, progress)
    };
    let action_key = crate::runtime::lock(&WARN_ACTION).clone();
    let action_label = t(&format!("menu_action_{action_key}"));
    Some(CountdownSnapshot {
        action: action_key,
        title: crate::t_args("countdown_title", &[&action_label]),
        subtitle: t("countdown_idle_sub"),
        remaining_pill: crate::t_args("countdown_remaining", &[&secs.to_string()]),
        progress,
        cancel_label: t("common_cancel"),
        execute_label: None,
    })
}

pub(crate) fn tick_warning() {
    if !WARNING_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let (left, action) = if WARNING_PREVIEW_SESSION.load(Ordering::SeqCst) {
        (
            WARN_SECONDS_LEFT.fetch_sub(1, Ordering::SeqCst) - 1,
            crate::runtime::lock(&WARN_ACTION).clone(),
        )
    } else {
        crate::sample_idle_clock();
        let countdown = crate::runtime::lock(&crate::IDLE_CLOCK).countdown(Instant::now());
        let Some((seconds, action)) = countdown else {
            hide_warning("session no longer active");
            return;
        };
        (seconds as i32, action)
    };
    if left <= 0 {
        cancel_warning("timeout");
        crate::log_line("idle action executing");
        crate::execute_system_action(&action);
    } else {
        WARN_SECONDS_LEFT.store(left, Ordering::SeqCst);
        *crate::runtime::lock(&WARN_ACTION) = action;
        if !WARNING_PREVIEW_SESSION.load(Ordering::SeqCst) {
            let mut slot = crate::runtime::lock(&WARN_DEADLINE);
            let drifted = slot.is_none_or(|d| {
                let d_secs = d.saturating_duration_since(Instant::now()).as_secs() as i32;
                (d_secs - left).abs() > 1
            });
            if drifted {
                *slot = Some(Instant::now() + Duration::from_secs(left as u64));
            }
        }
        crate::ui::notify_refresh();
    }
}

pub(crate) fn cancel_warning(reason: &str) {
    crate::runtime::lock(&crate::IDLE_CLOCK).restart(Instant::now());
    WARNING_PREVIEW_SESSION.store(false, Ordering::SeqCst);
    hide_warning(reason);
}

pub(crate) fn hide_warning(reason: &str) {
    if !WARNING_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    *crate::runtime::lock(&WARN_DEADLINE) = None;
    unsafe {
        let _ = KillTimer(Some(crate::hwnd(&crate::HIDDEN)), crate::IDLE_WARN_TIMER);
    }
    crate::ui::close_countdown(CountdownKind::Idle);
    crate::log_line(&format!("idle warning closed ({reason})"));
}

#[cfg(feature = "devtools")]
pub fn popups_show_warning_preview() {
    WARNING_PREVIEW_SESSION.store(true, Ordering::SeqCst);
    *crate::runtime::lock(&WARN_ACTION) = crate::cfg_map(|c| c.idle_action.clone());
    WARNING_ACTIVE.store(true, Ordering::SeqCst);
    WARN_SECONDS_LEFT.store(10, Ordering::SeqCst);
    show_warning();
}
