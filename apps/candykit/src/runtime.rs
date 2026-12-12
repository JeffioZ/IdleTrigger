//! Runtime state layer: the loaded configuration (values, TOML document,
//! source snapshot), the serialized write transaction around it, and the
//! log file. Configuration internals are private; readers get owned snapshots
//! and writers publish only after persistence or validated external reload.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use candykit_core::config;

// Production callers use snapshots and transactions. Direct access remains
// available only to the existing in-process test fixtures.
mod config_state {
    use super::*;
    pub(crate) static CONFIG: Mutex<Option<config::Config>> = Mutex::new(None);
    pub(crate) static CONFIG_DOC: Mutex<Option<candykit_core::DocumentMut>> = Mutex::new(None);
    pub(crate) static CONFIG_WRITER: Mutex<()> = Mutex::new(());
    pub(crate) static CONFIG_SOURCE: Mutex<Option<String>> = Mutex::new(None);
    pub(crate) static CONFIG_LOAD_FAILED: AtomicBool = AtomicBool::new(false);
    pub(crate) static CONFIG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
}
#[cfg(not(test))]
use config_state::*;
#[cfg(test)]
pub(crate) use config_state::*;
#[cfg(test)]
pub(crate) static CONFIG_TEST_LOCK: Mutex<()> = Mutex::new(());
pub(crate) static CTX_SYNC_BLOCKED: AtomicBool = AtomicBool::new(false);
pub(crate) static LOG_FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

/// Serializes consumers that must not run across a configuration publication.
/// Do not hold this guard while calling edit_config/commit_config.
pub(crate) fn config_writer() -> std::sync::MutexGuard<'static, ()> {
    lock(&CONFIG_WRITER)
}
pub(crate) fn config_snapshot() -> Option<config::Config> {
    lock(&CONFIG).clone()
}
pub(crate) fn config_document() -> Option<candykit_core::DocumentMut> {
    lock(&CONFIG_DOC).clone()
}
pub(crate) fn config_path() -> Option<PathBuf> {
    lock(&CONFIG_PATH).clone()
}
pub(crate) fn config_source() -> Option<String> {
    lock(&CONFIG_SOURCE).clone()
}
pub(crate) fn config_load_failed() -> bool {
    CONFIG_LOAD_FAILED.load(Ordering::SeqCst)
}
pub(crate) fn ensure_config_path(path: PathBuf) {
    lock(&CONFIG_PATH).get_or_insert(path);
}
pub(crate) fn initialize_config(path: PathBuf, loaded: &config::Loaded) {
    let _writer = config_writer();
    *lock(&CONFIG_PATH) = Some(path);
    *lock(&CONFIG) = Some(loaded.config.clone());
    *lock(&CONFIG_DOC) = Some(loaded.document.clone());
    *lock(&CONFIG_SOURCE) = loaded.source_text.clone();
    CONFIG_LOAD_FAILED.store(loaded.load_error.is_some(), Ordering::SeqCst);
    CTX_SYNC_BLOCKED.store(
        loaded.load_error.is_some() || loaded.field_errors.is_some(),
        Ordering::SeqCst,
    );
}

/// Locks a runtime mutex, recovering from poisoning. A panic caught by the
/// window-proc guard may have poisoned the lock mid-hold; published state is
/// only ever swapped in from prepared clones, so the last consistent value
/// stays usable. Without recovery every later access would panic again and
/// degrade the process into a zombie that only logs.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Extracts a human-readable message from a caught panic payload.
pub(crate) fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|value| (*value).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "opaque panic payload".into())
}

/// Runs a background-thread body, logging instead of letting the panic kill
/// the thread silently under unwind builds. Under `panic = "abort"` release
/// builds, the panic hook writes `panic.txt` before the process terminates.
#[cfg(panic = "unwind")]
pub(crate) fn catch_and_log(name: &str, body: impl FnOnce()) -> bool {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(()) => false,
        Err(payload) => {
            log_line(&format!("{name} thread panic: {}", panic_message(payload)));
            true
        }
    }
}

#[cfg(not(panic = "unwind"))]
#[inline]
pub(crate) fn catch_and_log(_name: &str, body: impl FnOnce()) -> bool {
    body();
    false
}

pub(crate) fn cfg_map<T>(f: impl FnOnce(&config::Config) -> T) -> T {
    let guard = lock(&CONFIG);
    #[cfg(feature = "devtools")]
    if crate::devtools::ENABLED.load(Ordering::SeqCst) {
        let mut runtime = guard.as_ref().expect("config initialized").clone();
        drop(guard);
        crate::devtools::apply_idle_test(&mut runtime);
        crate::devtools::apply_config_overrides(&mut runtime);
        return f(&runtime);
    }
    f(guard.as_ref().expect("config initialized"))
}

#[cfg(test)]
pub(crate) fn cfg_edit<T>(f: impl FnOnce(&mut config::Config) -> T) -> T {
    let mut guard = lock(&CONFIG);
    f(guard.as_mut().expect("config initialized"))
}

pub(crate) fn log_line(msg: &str) {
    use std::io::Write;
    // The recovering lock keeps the panic path logging: the window-proc
    // guard may log right after another thread poisoned LOG_FILE mid-write.
    let mut guard = lock(&LOG_FILE);
    if guard
        .as_ref()
        .and_then(|file| file.metadata().ok())
        .is_some_and(|meta| meta.len() >= 5 * 1024 * 1024)
    {
        guard.take();
        if let Some(log_path) = log_file_path() {
            // Rotation renames the live file; when another program holds it
            // (AV scan, a viewer) the rename fails — keep appending to the
            // original instead of silently dropping the session's logs.
            *guard = open_log(&log_path)
                .or_else(|_| {
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&log_path)
                })
                .ok();
        }
    }
    if let Some(file) = guard.as_mut() {
        let _ = writeln!(
            file,
            "[{}] [{}] {msg}",
            local_timestamp(),
            crate::APP_VERSION
        );
        let _ = file.flush();
    }
}

/// Wall-clock local time for log lines; far easier to correlate with user
/// reports than raw Unix seconds.
fn local_timestamp() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

/// Log location follows the configuration: `app.log` beside the AppData
/// `config.toml`, or the legacy `IdleTrigger.log` beside an EXE-adjacent
/// `IdleTrigger.toml` (fallback and devtools sessions).
fn log_file_path() -> Option<PathBuf> {
    let config = lock(&CONFIG_PATH).as_ref()?.clone();
    let name = if config
        .file_name()
        .is_some_and(|name| name == "IdleTrigger.toml")
    {
        "IdleTrigger.log"
    } else {
        "app.log"
    };
    Some(
        config
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(name),
    )
}

pub(crate) fn init_log() {
    use std::io::Write;
    let Some(path) = log_file_path() else {
        return;
    };
    let mut current = lock(&LOG_FILE);
    if current.is_some() {
        return;
    }
    if let Ok(mut file) = open_log(&path) {
        let _ = writeln!(file, "---- session {} ----", std::process::id());
        *current = Some(file);
    }
}

pub(crate) fn open_log(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() >= 5 * 1024 * 1024) {
        std::fs::rename(path, path.with_extension("log.1"))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
}

pub(crate) fn sync_logging() {
    if cfg_map(|c| c.logging_enabled) {
        init_log();
    } else {
        lock(&LOG_FILE).take();
    }
}

/// The most recent reason an external reload was rejected, so save-time
/// conflict messages can name the underlying cause. Cleared on the next
/// successful reload.
pub(crate) static LAST_RELOAD_ERROR: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn commit_config(
    edit: impl FnOnce(&mut config::Config, &mut candykit_core::DocumentMut) -> Result<(), String>,
) -> Result<(), String> {
    let writer = lock(&CONFIG_WRITER);
    if CONFIG_LOAD_FAILED.load(Ordering::SeqCst) {
        return Err(crate::t_pub("warning_config_recovery"));
    }
    let path = lock(&CONFIG_PATH)
        .clone()
        .ok_or_else(|| crate::t_pub("config_unavailable"))?;
    let source = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.to_string()),
    };
    // A deleted file is not a conflict: let the save rebuild it instead of
    // wedging every future save on a mismatch against the remembered
    // source text (only a restart could clear that state before).
    if source.is_some() && source != *lock(&CONFIG_SOURCE) {
        // Most conflicts trace back to a hand edit that failed validation
        // and left the watcher's view of the file stale; name that reason
        // when we have one instead of a bare "retry later".
        let mut message = crate::t_pub("settings_save_conflict");
        if let Some(reason) = lock(&LAST_RELOAD_ERROR).clone() {
            message.push('\n');
            message.push_str(&reason);
        }
        return Err(message);
    }
    let mut candidate = lock(&CONFIG)
        .clone()
        .ok_or_else(|| crate::t_pub("config_unavailable"))?;
    let mut doc = lock(&CONFIG_DOC)
        .clone()
        .ok_or_else(|| crate::t_pub("config_unavailable"))?;
    let nosleep_was_on = candidate.nosleep_enabled;
    edit(&mut candidate, &mut doc)?;
    let stay_awake_turned_off = nosleep_was_on && !candidate.nosleep_enabled;
    config::save(&path, &mut doc, &candidate)
        .map_err(|e| crate::t_args("msg_config_save_failed", &[&e.to_string()]))?;
    *lock(&CONFIG_SOURCE) = Some(doc.to_string());
    *lock(&CONFIG) = Some(candidate);
    *lock(&CONFIG_DOC) = Some(doc);
    CTX_SYNC_BLOCKED.store(false, Ordering::SeqCst);
    // Rule publication is inside the writer boundary, preventing a later
    // reload from being overwritten by an older save's publication.
    crate::automation::reload_rules();
    crate::ctx::exec::reload_rules();
    drop(writer);
    // "Off" always means off: a save that turned the Stay Awake switch off —
    // a direct toggle or the monitor's mutual exclusion — also drops the
    // timed overlay. Unrelated saves (monitor off, automation, rules) leave
    // the runtime overlay alone; it expires on its own.
    if stay_awake_turned_off {
        crate::sync_timed_with_manual();
    }
    crate::theme::engine::wake();
    sync_logging();
    log_line("configuration saved");
    Ok(())
}

pub(crate) fn has_reload_error() -> bool {
    lock(&LAST_RELOAD_ERROR).is_some()
}

pub(crate) fn edit_config(edit: impl FnOnce(&mut config::Config)) -> Result<(), String> {
    commit_config(|config, _| {
        edit(config);
        Ok(())
    })
}

/// Resets global preferences in `config.toml` back to `Config::default()`,
/// preserving `[[automation_rules]]`, `[[ctx_rules]]`, comments, appearance
/// restore snapshots, and the Win11 classic-menu intent flag. Also works as a
/// one-click recovery path when `CONFIG_LOAD_FAILED` is active (backing up the
/// broken file to `.bak` and rebuilding from the embedded template).
pub(crate) fn reset_settings() -> Result<(), String> {
    let writer = lock(&CONFIG_WRITER);
    let path = lock(&CONFIG_PATH)
        .clone()
        .ok_or_else(|| crate::t_pub("config_unavailable"))?;
    let load_failed = CONFIG_LOAD_FAILED.load(Ordering::SeqCst);
    if !load_failed {
        let source = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.to_string()),
        };
        if source.is_some() && source != *lock(&CONFIG_SOURCE) {
            let mut message = crate::t_pub("settings_save_conflict");
            if let Some(reason) = lock(&LAST_RELOAD_ERROR).clone() {
                message.push('\n');
                message.push_str(&reason);
            }
            return Err(message);
        }
    }

    let mut defaults = config::Config::default();
    let mut doc = if load_failed {
        config::template_document()
    } else {
        if let Some(current) = lock(&CONFIG).as_ref() {
            // Keep baseline appearance snapshots so "Restore default appearance"
            // remains functional, and leave Win11 classic-menu intent untouched
            // (reset never restarts Explorer behind the user's back).
            defaults.theme_restore_wallpaper = current.theme_restore_wallpaper.clone();
            defaults.theme_restore_cursor = current.theme_restore_cursor.clone();
            defaults.ctx_win11_classic = current.ctx_win11_classic;
        }
        lock(&CONFIG_DOC)
            .clone()
            .unwrap_or_else(config::template_document)
    };

    config::save(&path, &mut doc, &defaults)
        .map_err(|e| crate::t_args("msg_config_save_failed", &[&e.to_string()]))?;
    *lock(&CONFIG_SOURCE) = Some(doc.to_string());
    *lock(&CONFIG) = Some(defaults);
    *lock(&CONFIG_DOC) = Some(doc);
    *lock(&LAST_RELOAD_ERROR) = None;
    CONFIG_LOAD_FAILED.store(false, Ordering::SeqCst);
    CTX_SYNC_BLOCKED.store(false, Ordering::SeqCst);
    crate::automation::reload_rules();
    crate::ctx::exec::reload_rules();
    drop(writer);
    crate::theme::engine::wake();
    sync_logging();
    log_line("settings reset to defaults");
    Ok(())
}

pub(crate) fn save_automation_rules(
    base: &[candykit_core::automation::Rule],
    rules: &[candykit_core::automation::Rule],
) -> Result<(), String> {
    commit_config(|_, doc| {
        candykit_core::rule_document::update(doc, base, rules).map_err(|err| {
            if err == "automation_changed_external" {
                crate::t_pub(&err)
            } else {
                // Structural diagnostics stay in English (distinguishable
                // from user-facing text), but ride a localized lead-in so
                // the dialog is not half untranslated.
                crate::t_args("automation_save_failed", &[&err])
            }
        })
    })
}

pub(crate) enum SaveCtxError {
    /// Config commit was rejected or failed — nothing was written to disk.
    Config(String),
    /// Config was written, but syncing the Windows registry verbs failed.
    RegistrySync(String),
}

impl SaveCtxError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Config(msg) | Self::RegistrySync(msg) => msg,
        }
    }

    pub(crate) fn saved(&self) -> bool {
        matches!(self, Self::RegistrySync(_))
    }
}

/// Saves the context-menu rule list and resyncs the registry verbs; rule
/// publication itself happens inside commit_config like automation's.
pub(crate) fn save_ctx_rules(
    base: &[candykit_core::ctx_menu::CtxRule],
    rules: &[candykit_core::ctx_menu::CtxRule],
) -> Result<(), SaveCtxError> {
    commit_config(|_, doc| {
        candykit_core::ctx_menu::update_rules(doc, base, rules).map_err(|err| {
            if err == "ctx_rules_changed_external" {
                crate::t_pub("ctx_changed_external")
            } else {
                crate::t_args("ctx_save_failed", &[&err])
            }
        })
    })
    .map_err(SaveCtxError::Config)?;
    crate::ctx::menu::sync("rules");
    // The config is saved; verify the registry actually caught up. A
    // silent drift here would leave the UI claiming success while the
    // menu still runs the previous rules. Skipped while the menu is
    // disabled — then nothing needs to be registered.
    if crate::cfg_map(|c| c.ctx_menu_enabled) && !crate::ctx::menu::registration_healthy() {
        return Err(SaveCtxError::RegistrySync(crate::t_pub(
            "ctx_save_sync_failed",
        )));
    }
    Ok(())
}

/// Validate and publish an external edit under the same writer boundary as saves.
pub(crate) fn reload_config() -> Result<(config::Config, bool), String> {
    let writer = lock(&CONFIG_WRITER);
    let config_path = lock(&CONFIG_PATH)
        .clone()
        .ok_or("configuration path unavailable")?;
    let loaded = config::load(&config_path);
    if loaded.created_from_template {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "configuration file is missing",
        )
        .to_string());
    }
    // Startup may recover mistyped fields with defaults, but a live reload
    // must not replace a working configuration with those fallback values.
    // Validate rule containers as well before publishing any shared state;
    // individual rule issues still use the editors' fault-isolation policy.
    let validation = (|| {
        if let Some(err) = loaded.load_error.as_ref().or(loaded.field_errors.as_ref()) {
            return Err(err.clone());
        }
        candykit_core::ctx_menu::read_rules(&loaded.document)?;
        candykit_core::rule_document::read(&loaded.document)?;
        Ok::<(), String>(())
    })();
    if let Err(err) = validation {
        log_line(&format!(
            "config reload rejected; retaining last valid configuration: {err}"
        ));
        *lock(&LAST_RELOAD_ERROR) = Some(err.clone());
        return Err(err);
    }
    let nosleep_was_on = lock(&CONFIG).as_ref().is_some_and(|c| c.nosleep_enabled);
    *lock(&CONFIG) = Some(loaded.config.clone());
    *lock(&CONFIG_DOC) = Some(loaded.document);
    *lock(&CONFIG_SOURCE) = loaded.source_text;
    *lock(&LAST_RELOAD_ERROR) = None;
    CONFIG_LOAD_FAILED.store(false, Ordering::SeqCst);
    CTX_SYNC_BLOCKED.store(false, Ordering::SeqCst);
    crate::automation::reload_rules();
    crate::ctx::exec::reload_rules();
    drop(writer);
    let turned_off = nosleep_was_on && !loaded.config.nosleep_enabled;
    Ok((loaded.config, turned_off))
}
