//! Explorer context-menu registration, execution host, and UI helpers.

pub(crate) mod exec;
pub(crate) mod menu;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use candykit_core::ctx_menu as core_ctx;
use windows::Win32::Foundation::{LPARAM, WPARAM};

static CLASSIC_BUSY: AtomicBool = AtomicBool::new(false);
static CLASSIC_RESULT: Mutex<Option<Result<bool, String>>> = Mutex::new(None);
static CLASSIC_WORKER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

pub(crate) fn classic_busy() -> bool {
    CLASSIC_BUSY.load(Ordering::SeqCst)
}

/// Joins any in-flight Explorer restart before process exit so we never leave
/// the user without a shell.
pub(crate) fn finish_classic_restart() {
    let worker = crate::runtime::lock(&CLASSIC_WORKER).take();
    if let Some(worker) = worker {
        crate::finish_worker_on_ui_thread(worker);
    }
    if let Some(Err(error)) = crate::runtime::lock(&CLASSIC_RESULT).take() {
        crate::log_line(&format!("Explorer restart failed during exit: {error}"));
    }
}

/// Drains the completed Win11 classic-menu toggle result (Ok(enabled) / Err).
pub(crate) fn take_classic_result() -> Option<Result<bool, String>> {
    let result = crate::runtime::lock(&CLASSIC_RESULT).take()?;
    CLASSIC_BUSY.store(false, Ordering::SeqCst);
    Some(result)
}

/// Applies the Win11 classic-menu registry change and restarts Explorer on a
/// background worker thread. Caller must have already confirmed with the user.
pub(crate) fn start_classic_toggle(enable: bool) -> Result<(), String> {
    if CLASSIC_BUSY.load(Ordering::SeqCst) || !crate::system::is_windows_11() {
        return Ok(());
    }
    let state = menu::classic_state();
    if state == menu::ClassicState::Unavailable {
        return Err(crate::t_pub("ctx_registry_failed"));
    }
    menu::set_classic(enable).map_err(|err| crate::t_args("ctx_classic_failed", &[&err]))?;
    if let Err(err) = crate::edit_config(|c| c.ctx_win11_classic = enable) {
        crate::log_line(&format!("ctx win11 flag save failed: {err}"));
    }
    CLASSIC_BUSY.store(true, Ordering::SeqCst);
    let worker = std::thread::Builder::new()
        .name("explorer-restart".into())
        .spawn(move || {
            #[cfg(panic = "unwind")]
            let result = std::panic::catch_unwind(menu::restart_explorer)
                .unwrap_or_else(|_| Err(crate::t_pub("ctx_restart_failed")))
                .map(|()| enable);
            #[cfg(not(panic = "unwind"))]
            let result = menu::restart_explorer().map(|()| enable);
            *crate::runtime::lock(&CLASSIC_RESULT) = Some(result);
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(crate::hwnd(&crate::HIDDEN)),
                    crate::WM_REFRESH_UI,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    match worker {
        Ok(worker) => {
            *crate::runtime::lock(&CLASSIC_WORKER) = Some(worker);
            Ok(())
        }
        Err(_) => {
            CLASSIC_BUSY.store(false, Ordering::SeqCst);
            Err(crate::t_pub("ctx_restart_failed"))
        }
    }
}

/// One-line coexistence warning naming detected third-party menu managers;
/// empty when none was found.
pub(crate) fn conflict_text() -> String {
    let hits = menu::detect_conflicts();
    if hits.is_empty() {
        return String::new();
    }
    let names = hits
        .iter()
        .map(|hit| match hit.as_str() {
            "nilesoft" => crate::t_pub("ctx_conflict_nilesoft"),
            "openxx" => crate::t_pub("ctx_conflict_openxx"),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    crate::t_args("ctx_conflict_warning", &[&names])
}

/// Builds a preset `CtxRule`: 0 = Open with app, 1 = Open terminal here, 2 = Blank.
pub(crate) fn preset_rule(kind: usize) -> core_ctx::CtxRule {
    let id = format!(
        "rule-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    match kind {
        0 => core_ctx::CtxRule {
            id,
            title: crate::t_pub("ctx_preset_open_with_title"),
            enabled: true,
            scope: core_ctx::SCOPE_FILE.into(),
            patterns: Vec::new(),
            command: "notepad.exe".into(),
            args: "\"%1\"".into(),
            icon: String::new(),
            hidden_console: false,
            separator: false,
            working_dir: String::new(),
            selection_mode: core_ctx::SelectionMode::Each,
        },
        1 => core_ctx::CtxRule {
            id,
            title: crate::t_pub("ctx_preset_terminal_title"),
            enabled: true,
            scope: core_ctx::SCOPE_BACKGROUND.into(),
            patterns: Vec::new(),
            command: "wt.exe".into(),
            args: "-d \"%V\"".into(),
            icon: String::new(),
            hidden_console: false,
            separator: false,
            working_dir: String::new(),
            selection_mode: core_ctx::SelectionMode::Single,
        },
        _ => core_ctx::CtxRule {
            id,
            title: String::new(),
            enabled: true,
            scope: core_ctx::SCOPE_FILE_DIR.into(),
            patterns: Vec::new(),
            command: String::new(),
            args: "\"%1\"".into(),
            icon: String::new(),
            hidden_console: false,
            separator: false,
            working_dir: String::new(),
            selection_mode: core_ctx::SelectionMode::Single,
        },
    }
}

/// Builds a new separator entry.
pub(crate) fn new_separator() -> core_ctx::CtxRule {
    let id = format!(
        "sep-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    core_ctx::CtxRule {
        id,
        title: String::new(),
        enabled: true,
        scope: core_ctx::SCOPE_ALL.into(),
        patterns: Vec::new(),
        command: String::new(),
        args: String::new(),
        icon: String::new(),
        hidden_console: false,
        separator: true,
        working_dir: String::new(),
        selection_mode: core_ctx::SelectionMode::Single,
    }
}

/// Formats the live command preview line for the context-menu rule drawer.
pub(crate) fn preview_command(rule: &core_ctx::CtxRule) -> String {
    let cmd = rule.command.trim();
    if cmd.is_empty() {
        return crate::t_pub("ctx_preview_empty_cmd");
    }
    let sample = match rule.scope.as_str() {
        core_ctx::SCOPE_DIR | core_ctx::SCOPE_BACKGROUND => r"D:\Work",
        _ => r"D:\Work\notes.md",
    };
    let args =
        if rule.selection_mode == core_ctx::SelectionMode::Together && rule.args.contains("%*") {
            rule.args
                .replace("%*", &format!("\"{sample}\" \"D:\\Work\\readme.txt\""))
        } else {
            core_ctx::substitute_args(&rule.args, sample)
        };
    if args.trim().is_empty() {
        cmd.to_string()
    } else {
        format!("{cmd} {args}")
    }
}
