//! Data-location resolution and the one-time relocation of EXE-adjacent
//! runtime files into `%LOCALAPPDATA%`.
//!
//! The tray owns the move (single winning instance, once per machine);
//! out-of-process readers (`ctxexec`, CLI probes) only ever resolve, in the
//! same order the tray would use. When AppData is unusable the session
//! falls back to legacy EXE-adjacent mode with the old file names, so a
//! later launch still recognizes those files and retries the move.

use std::io::Read;
use std::path::{Path, PathBuf};

const APP_DIR: &str = "CandyKit";
// Pre-v3.0 AppData folder: migrated automatically into `APP_DIR` on tray
// startup (fast folder rename, falling back to verified file-by-file copy).
const LEGACY_APP_DIR: &str = "IdleTrigger";
const CONFIG: &str = "config.toml";
const STATE: &str = "state.json";
const LEGACY_CONFIG: &str = "IdleTrigger.toml";
const LEGACY_STATE: &str = "IdleTrigger.state.json";

/// Where this session keeps its writable runtime data.
pub(crate) struct DataLocation {
    dir: PathBuf,
    /// Legacy mode: files stay beside the EXE under the old names (AppData
    /// unavailable, or a devtools run without an explicit data override).
    legacy: bool,
}

impl DataLocation {
    pub(crate) fn config_file(&self) -> PathBuf {
        self.dir
            .join(if self.legacy { LEGACY_CONFIG } else { CONFIG })
    }

    pub(crate) fn state_file(&self) -> PathBuf {
        self.dir
            .join(if self.legacy { LEGACY_STATE } else { STATE })
    }
}

/// The new name for a legacy EXE-adjacent file, if it is one of ours.
/// Prefix rules cover the rotation sibling (`.log.1`), the save backup
/// (`.bak`), and crash leftovers (hidden `.{name}-{pid}.tmp`,
/// `.corrupt-{unix}` state copies).
fn mapped_name(name: &str) -> Option<String> {
    let prefixes = [
        (".IdleTrigger.toml", ".config.toml"),
        ("IdleTrigger.toml", CONFIG),
        ("IdleTrigger.log", "app.log"),
        ("IdleTrigger.state.json", STATE),
        // Crash leftover of the state file's atomic save.
        (".IdleTrigger-state", ".state"),
    ];
    for (prefix, replacement) in prefixes {
        if name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            return Some(format!("{replacement}{}", &name[prefix.len()..]));
        }
    }
    None
}

/// Recognizes both legacy EXE-adjacent names and canonical AppData names when
/// falling back to a file-by-file migration from `%LOCALAPPDATA%\IdleTrigger`
/// into `%LOCALAPPDATA%\CandyKit`.
fn app_data_mapped_name(name: &str) -> Option<String> {
    if let Some(mapped) = mapped_name(name) {
        return Some(mapped);
    }
    let prefixes = [
        ".config.toml",
        CONFIG,
        "app.log",
        STATE,
        ".state",
        "panic.txt",
    ];
    for prefix in prefixes {
        if name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            return Some(name.to_string());
        }
    }
    None
}

fn local_app_data() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None).ok()?;
        if raw.is_null() {
            return None;
        }
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.as_ptr() as _));
        path.map(PathBuf::from)
    }
}

#[cfg(feature = "devtools")]
fn devtools_master_on() -> bool {
    std::env::var("CANDYKIT_DEVTOOLS")
        .or_else(|_| std::env::var("IDLETRIGGER_DEVTOOLS"))
        .as_deref()
        == Ok("1")
}

#[cfg(feature = "devtools")]
fn devtools_scratch_dir() -> Option<PathBuf> {
    if !devtools_master_on() {
        return None;
    }
    std::env::var("CANDYKIT_DEVTOOLS_APPDATA")
        .or_else(|_| std::env::var("IDLETRIGGER_DEVTOOLS_APPDATA"))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(not(feature = "devtools"))]
fn devtools_scratch_dir() -> Option<PathBuf> {
    None
}

#[cfg(feature = "devtools")]
fn devtools_legacy_mode() -> bool {
    devtools_master_on() && devtools_scratch_dir().is_none()
}

#[cfg(not(feature = "devtools"))]
fn devtools_legacy_mode() -> bool {
    false
}

/// Panic-hook target folder: the AppData data folder (or a devtools
/// scratch). `None` means the hook should fall back to the EXE-adjacent
/// legacy location — panic recording must not depend on the resolver.
pub(crate) fn panic_file_dir() -> Option<PathBuf> {
    if let Some(scratch) = devtools_scratch_dir() {
        return Some(scratch);
    }
    if devtools_legacy_mode() {
        return None;
    }
    local_app_data().map(|base| base.join(APP_DIR))
}

/// Read-only resolution for out-of-process readers (CLI language probe,
/// context-menu host). Mirrors the tray's preference order but never
/// moves anything: current `CandyKit` folder, pre-v3.0 `IdleTrigger` folder,
/// legacy EXE-adjacent file, then the canonical default.
pub(crate) fn read_config_path() -> PathBuf {
    let base = local_app_data();
    if let Some(base) = &base {
        let current = base.join(APP_DIR).join(CONFIG);
        if current.is_file() {
            return current;
        }
        let legacy_dir = base.join(LEGACY_APP_DIR).join(CONFIG);
        if legacy_dir.is_file() {
            return legacy_dir;
        }
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let legacy = exe_dir.join(LEGACY_CONFIG);
        if legacy.is_file() {
            return legacy;
        }
    }
    base.map(|base| base.join(APP_DIR).join(CONFIG))
        .unwrap_or_else(|| PathBuf::from(LEGACY_CONFIG))
}

/// Tray-only relocation plus resolution. Runs exactly once per session,
/// after the single-instance guard and before the first configuration
/// read. Notes are human-readable diagnostics for the startup log (this
/// runs before the log exists).
pub(crate) fn establish(exe_dir: &Path) -> (DataLocation, Vec<String>) {
    let mut notes = Vec::new();
    if let Some(scratch) = devtools_scratch_dir() {
        let ready = app_data_dir_ready(&scratch);
        let relocated = ready && relocate(&scratch, exe_dir, &mut notes);
        if relocated {
            return (
                DataLocation {
                    dir: scratch,
                    legacy: false,
                },
                notes,
            );
        }
        notes.push("devtools data folder rejected the relocation; using EXE-adjacent files".into());
        return (
            DataLocation {
                dir: exe_dir.to_path_buf(),
                legacy: true,
            },
            notes,
        );
    }
    if devtools_legacy_mode() {
        return (
            DataLocation {
                dir: exe_dir.to_path_buf(),
                legacy: true,
            },
            notes,
        );
    }
    let Some(base) = local_app_data() else {
        notes.push("AppData (Local) unavailable; keeping data files beside the EXE".into());
        return (
            DataLocation {
                dir: exe_dir.to_path_buf(),
                legacy: true,
            },
            notes,
        );
    };
    let dir = resolve_and_migrate_app_dir(&base, &mut notes);
    let ready = app_data_dir_ready(&dir);
    let relocated = ready && relocate(&dir, exe_dir, &mut notes);
    if !relocated {
        notes.push(if ready {
            format!(
                "relocation into {} incomplete; keeping data files beside the EXE for this session",
                dir.display()
            )
        } else {
            format!(
                "{} is not writable; keeping data files beside the EXE",
                dir.display()
            )
        });
        return (
            DataLocation {
                dir: exe_dir.to_path_buf(),
                legacy: true,
            },
            notes,
        );
    }
    (DataLocation { dir, legacy: false }, notes)
}

/// The folder must both exist (or be creatable) and accept writes; a
/// created-but-read-only AppData path must fall back to legacy mode, not
/// trap the session's saves.
fn app_data_dir_ready(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".write-probe-{}", std::process::id()));
    let writable = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&probe)
        .is_ok();
    let _ = std::fs::remove_file(&probe);
    writable
}

/// Resolves `%LOCALAPPDATA%\CandyKit`, migrating any pre-v3.0
/// `%LOCALAPPDATA%\IdleTrigger` folder once on startup.
///
/// Strategy:
/// 1. If only `IdleTrigger` exists, try an atomic `std::fs::rename` first.
/// 2. If `CandyKit` already exists (or rename fails because a handle is open),
///    fall back to verified file-by-file migration where existing `CandyKit`
///    files always win, and remove `IdleTrigger` once empty.
/// 3. If critical files cannot move into `CandyKit` and `CandyKit` has no
///    config yet, stay on `IdleTrigger` for this session so user data stays
///    intact and retries next launch.
fn resolve_and_migrate_app_dir(base: &Path, notes: &mut Vec<String>) -> PathBuf {
    let current = base.join(APP_DIR);
    let legacy = base.join(LEGACY_APP_DIR);
    if !legacy.is_dir() {
        return current;
    }

    if !current.exists() {
        match std::fs::rename(&legacy, &current) {
            Ok(()) => {
                notes.push(format!(
                    "migrated data folder from {} to {}",
                    legacy.display(),
                    current.display()
                ));
                return current;
            }
            Err(err) => {
                notes.push(format!(
                    "folder rename {} -> {} failed ({err}); falling back to file-by-file migration",
                    legacy.display(),
                    current.display()
                ));
            }
        }
    }

    if !app_data_dir_ready(&current) {
        notes.push(format!(
            "{} is not writable; keeping {} for this session",
            current.display(),
            legacy.display()
        ));
        return legacy;
    }

    let moved = relocate_with(&current, &legacy, app_data_mapped_name, notes);
    if moved {
        let _ = std::fs::remove_dir(&legacy);
        return current;
    }

    if !current.join(CONFIG).is_file()
        && (legacy.join(CONFIG).is_file() || legacy.join(STATE).is_file())
    {
        notes.push(format!(
            "migration into {} incomplete; keeping {} for this session",
            current.display(),
            legacy.display()
        ));
        return legacy;
    }
    current
}

/// One-way, idempotent move of legacy EXE-adjacent files into `dir`.
/// Existing files under `dir` always win (a stale EXE-side file is not
/// evidence of newer content); leftover sources are removed either way,
/// which is what makes "no legacy files beside the EXE" the natural no-op
/// on later launches.
///
/// Returns false when a critical data file (the main configuration or the
/// automation state) has no copy at the destination afterwards: the caller
/// must keep this session in legacy mode, so the untouched source keeps
/// serving reads and saves until the move succeeds on a later launch.
fn relocate(dir: &Path, exe_dir: &Path, notes: &mut Vec<String>) -> bool {
    relocate_with(dir, exe_dir, mapped_name, notes)
}

fn relocate_with(
    dir: &Path,
    src_dir: &Path,
    mapper: fn(&str) -> Option<String>,
    notes: &mut Vec<String>,
) -> bool {
    let mut critical_ready = true;
    let Ok(entries) = std::fs::read_dir(src_dir) else {
        return false;
    };
    // Phase 1: copy and verify everything while keeping all legacy sources
    // intact. Deleting any source before we know all critical files succeeded
    // would leave a fallback-to-legacy session without its config or state.
    enum RemovalKind {
        Moved,
        Superseded { identical: bool },
    }
    let mut deferred_removals: Vec<(PathBuf, String, RemovalKind)> = Vec::new();
    let mut newly_copied: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let Some(new_name) = mapper(&name) else {
            continue;
        };
        let critical =
            new_name.eq_ignore_ascii_case(CONFIG) || new_name.eq_ignore_ascii_case(STATE);
        let src = src_dir.join(&name);
        let dst = dir.join(&new_name);
        // A zero-byte destination beside a non-empty source is a torn
        // earlier migration (a legal data file is never empty): drop it so
        // the copy below repopulates from the intact source, instead of the
        // AppData-wins rule deleting that source as "superseded".
        if dst.exists()
            && std::fs::metadata(&dst).is_ok_and(|meta| meta.is_file() && meta.len() == 0)
            && std::fs::metadata(&src).is_ok_and(|meta| meta.len() > 0)
        {
            notes.push(format!(
                "relocation: replacing a zero-byte {new_name} with the intact source"
            ));
            let _ = std::fs::remove_file(&dst);
        }
        if dst.exists() {
            // AppData wins. Byte-identical is the common crash-between-
            // copy-and-delete case; differing bytes are an older
            // process's output whose mtime proves nothing.
            match same_bytes(&src, &dst) {
                None => notes.push(format!(
                    "relocation: could not compare {name}; both copies kept for the next launch"
                )),
                Some(identical) => {
                    deferred_removals.push((src, name, RemovalKind::Superseded { identical }));
                }
            }
        } else if let Err(err) = copy_with_mtime(&src, &dst) {
            notes.push(format!("relocation: {name} stays beside the EXE ({err})"));
            // A half-written copy that cannot be removed would still pass
            // the dst check below, then win next launch's AppData-first
            // rule over the intact source.
            if critical && dst.is_file() && std::fs::remove_file(&dst).is_err() {
                critical_ready = false;
            }
        } else if same_bytes(&src, &dst) != Some(true) {
            notes.push(format!(
                "relocation: {name} copy failed verification; retrying next launch"
            ));
            if critical && std::fs::remove_file(&dst).is_err() {
                critical_ready = false;
            }
        } else {
            newly_copied.push(dst.clone());
            deferred_removals.push((src, name, RemovalKind::Moved));
        }
        if critical && !dst.is_file() {
            critical_ready = false;
        }
    }
    // Phase 2: remove legacy sources only when every critical file is safely
    // in place at the destination; otherwise roll back newly created
    // destination copies so a fallback session cannot split-brain or let the
    // next launch's AppData-wins rule discard edits made during the fallback.
    if critical_ready {
        for (src, name, kind) in deferred_removals {
            match (std::fs::remove_file(&src), kind) {
                (Err(err), RemovalKind::Moved) => notes.push(format!(
                    "relocation: moved {name} but could not remove the original ({err})"
                )),
                (Err(err), RemovalKind::Superseded { .. }) => notes.push(format!(
                    "relocation: keeping duplicate {name} beside the EXE ({err})"
                )),
                (Ok(()), RemovalKind::Superseded { identical: false }) => notes.push(format!(
                    "relocation: discarded superseded {name} beside the EXE"
                )),
                (Ok(()), _) => {}
            }
        }
    } else {
        for dst in newly_copied {
            let _ = std::fs::remove_file(&dst);
        }
    }
    critical_ready
}

fn copy_with_mtime(src: &Path, dst: &Path) -> std::io::Result<()> {
    let modified = std::fs::metadata(src)?.modified().ok();
    // Copy through a same-directory temp file: a crash mid-copy must not
    // leave a truncated destination, which the AppData-wins rule would
    // treat as the winner and delete the intact source for on the next
    // launch. Same tmp-name convention as config::save_candidate.
    let file_name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data")
        .to_string();
    let tmp = dst.with_file_name(format!(".{file_name}-{}.tmp", std::process::id()));
    let cleanup_tmp = |err: std::io::Error| -> std::io::Error {
        let _ = std::fs::remove_file(&tmp);
        err
    };
    std::fs::copy(src, &tmp).map_err(cleanup_tmp)?;
    // fs::copy replicates FILE_ATTRIBUTE_READONLY onto the temp file, which
    // would make both the sync handle and the cleanup remove fail on a
    // read-only source; drop the attribute (the destination must stay
    // writable for later saves anyway). The lint guards a Unix-only world-
    // writable hazard; on Windows set_readonly(false) just clears the
    // read-only attribute.
    #[allow(clippy::permissions_set_readonly_false)]
    if let Ok(mut permissions) = std::fs::metadata(&tmp).map(|meta| meta.permissions())
        && permissions.readonly()
    {
        permissions.set_readonly(false);
        if let Err(err) = std::fs::set_permissions(&tmp, permissions) {
            return Err(cleanup_tmp(err));
        }
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp)
        .and_then(|file| file.sync_all())
        .map_err(cleanup_tmp)?;
    std::fs::rename(&tmp, dst).map_err(cleanup_tmp)?;
    if let (Some(modified), Ok(file)) =
        (modified, std::fs::OpenOptions::new().write(true).open(dst))
    {
        let _ = file.set_modified(modified);
    }
    Ok(())
}

fn read_full(file: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// `Some(equal)` when both files were fully readable; `None` when either
/// side could not be read, which callers must treat as "not comparable"
/// rather than evidence of difference.
fn same_bytes(a: &Path, b: &Path) -> Option<bool> {
    let (Ok(mut file_a), Ok(mut file_b)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return None;
    };
    let (mut chunk_a, mut chunk_b) = ([0u8; 64 * 1024], [0u8; 64 * 1024]);
    loop {
        let (Ok(read_a), Ok(read_b)) = (
            read_full(&mut file_a, &mut chunk_a),
            read_full(&mut file_b, &mut chunk_b),
        ) else {
            return None;
        };
        if read_a != read_b {
            return Some(false);
        }
        if read_a == 0 {
            return Some(true);
        }
        if chunk_a[..read_a] != chunk_b[..read_b] {
            return Some(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "idletrigger-paths-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, contents: &str) {
        fs::write(path, contents).unwrap();
    }

    #[test]
    fn mapped_names_cover_family_and_leave_others_alone() {
        assert_eq!(
            mapped_name("IdleTrigger.toml").as_deref(),
            Some("config.toml")
        );
        assert_eq!(
            mapped_name("IdleTrigger.toml.bak").as_deref(),
            Some("config.toml.bak")
        );
        assert_eq!(
            mapped_name(".IdleTrigger.toml-1234.tmp").as_deref(),
            Some(".config.toml-1234.tmp")
        );
        assert_eq!(mapped_name("IdleTrigger.log").as_deref(), Some("app.log"));
        assert_eq!(
            mapped_name("IdleTrigger.log.1").as_deref(),
            Some("app.log.1")
        );
        assert_eq!(
            mapped_name("IdleTrigger.state.json").as_deref(),
            Some("state.json")
        );
        assert_eq!(
            mapped_name("IdleTrigger.state.json.corrupt-77").as_deref(),
            Some("state.json.corrupt-77")
        );
        assert_eq!(
            mapped_name(".IdleTrigger-state-1234.json.tmp").as_deref(),
            Some(".state-1234.json.tmp")
        );
        assert_eq!(mapped_name("IdleTrigger-x64.exe"), None);
        assert_eq!(mapped_name("IdleTrigger.example.toml"), None);
        assert_eq!(mapped_name("config.toml"), None);
    }

    #[test]
    fn relocate_moves_the_family_and_clears_the_source() {
        let root = temp_root("move");
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        write(&exe_dir.join("IdleTrigger.toml"), "toml");
        write(&exe_dir.join("IdleTrigger.toml.bak"), "bak");
        write(&exe_dir.join("IdleTrigger.log"), "log");
        write(&exe_dir.join("IdleTrigger.log.1"), "log1");
        write(&exe_dir.join("IdleTrigger.state.json"), "state");
        write(&exe_dir.join("IdleTrigger-x64.exe"), "binary");

        let mut notes = Vec::new();
        assert!(relocate(&data_dir, &exe_dir, &mut notes));

        assert_eq!(
            fs::read_to_string(data_dir.join("config.toml")).unwrap(),
            "toml"
        );
        assert_eq!(
            fs::read_to_string(data_dir.join("config.toml.bak")).unwrap(),
            "bak"
        );
        assert_eq!(fs::read_to_string(data_dir.join("app.log")).unwrap(), "log");
        assert_eq!(
            fs::read_to_string(data_dir.join("app.log.1")).unwrap(),
            "log1"
        );
        assert_eq!(
            fs::read_to_string(data_dir.join("state.json")).unwrap(),
            "state"
        );
        // Only the untouched family outsider remains beside the EXE.
        assert_eq!(
            fs::read_to_string(exe_dir.join("IdleTrigger-x64.exe")).unwrap(),
            "binary"
        );
        for name in [
            "IdleTrigger.toml",
            "IdleTrigger.toml.bak",
            "IdleTrigger.log",
            "IdleTrigger.log.1",
            "IdleTrigger.state.json",
        ] {
            assert!(!exe_dir.join(name).exists(), "{name} should be gone");
        }
        assert!(notes.is_empty(), "{notes:?}");
        // The atomic copy must not leave its temp file behind on success.
        assert!(std::fs::read_dir(&data_dir).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        }));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn uncomparable_destination_keeps_the_source() {
        let root = temp_root("uncomparable");
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        write(&exe_dir.join("IdleTrigger.toml"), "toml");
        // A directory named like the destination makes the comparison
        // unreadable: the source must survive instead of being deleted on
        // the assumption that the destination is the newer copy.
        fs::create_dir_all(data_dir.join("config.toml")).unwrap();

        let mut notes = Vec::new();
        assert!(!relocate(&data_dir, &exe_dir, &mut notes));

        assert!(exe_dir.join("IdleTrigger.toml").exists());
        assert!(notes.iter().any(|note| note.contains("could not compare")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn zero_byte_destination_is_rebuilt_from_the_intact_source() {
        let root = temp_root("zero-dst");
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        write(&exe_dir.join("IdleTrigger.toml"), "real config");
        // What a torn pre-atomicity migration left behind: a readable but
        // empty destination. The intact source must win and repopulate it,
        // not be deleted as "superseded".
        write(&data_dir.join("config.toml"), "");

        let mut notes = Vec::new();
        assert!(relocate(&data_dir, &exe_dir, &mut notes));

        assert_eq!(
            fs::read_to_string(data_dir.join("config.toml")).unwrap(),
            "real config"
        );
        assert!(!exe_dir.join("IdleTrigger.toml").exists());
        assert!(
            notes
                .iter()
                .any(|note| note.contains("replacing a zero-byte"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn relocate_is_idempotent_when_nothing_remains() {
        let root = temp_root("idempotent");
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        let mut notes = Vec::new();
        assert!(relocate(&data_dir, &exe_dir, &mut notes));
        assert!(relocate(&data_dir, &exe_dir, &mut notes));
        assert!(notes.is_empty(), "{notes:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incomplete_relocation_reports_unready() {
        let root = temp_root("incomplete");
        let exe_dir = root.join("exe");
        fs::create_dir_all(&exe_dir).unwrap();
        write(&exe_dir.join("IdleTrigger.toml"), "toml");
        write(&exe_dir.join("IdleTrigger.log"), "log");
        // A data path nested under a plain file can never be created.
        let blocker = root.join("blocker");
        write(&blocker, "file");
        let bad_dir = blocker.join("data");

        let mut notes = Vec::new();
        assert!(!relocate(&bad_dir, &exe_dir, &mut notes));

        // The sources stay intact for the legacy-mode session and retry.
        assert!(exe_dir.join("IdleTrigger.toml").is_file());
        assert!(exe_dir.join("IdleTrigger.log").is_file());
        assert!(!notes.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_appdata_files_win_over_stale_sources() {
        let root = temp_root("conflict");
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        // A stale EXE-side file written later by an old version after the
        // move (defaults + one edit) must not clobber the real config.
        write(&exe_dir.join("IdleTrigger.toml"), "stale-but-newer");
        write(&data_dir.join("config.toml"), "real");

        let mut notes = Vec::new();
        relocate(&data_dir, &exe_dir, &mut notes);

        assert_eq!(
            fs::read_to_string(data_dir.join("config.toml")).unwrap(),
            "real"
        );
        assert!(!exe_dir.join("IdleTrigger.toml").exists());
        assert_eq!(notes.len(), 1, "{notes:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn identical_source_after_failed_delete_is_silent() {
        let root = temp_root("identical");
        let exe_dir = root.join("exe");
        let data_dir = root.join("data");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        write(&exe_dir.join("IdleTrigger.log"), "same");
        write(&data_dir.join("app.log"), "same");

        let mut notes = Vec::new();
        relocate(&data_dir, &exe_dir, &mut notes);

        assert!(notes.is_empty(), "{notes:?}");
        assert!(!exe_dir.join("IdleTrigger.log").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_and_migrate_renames_legacy_folder_and_merges_conflicts() {
        let root = temp_root("migrate-dir");

        // Fresh machine: neither folder exists → CandyKit.
        let empty = root.join("empty");
        fs::create_dir_all(&empty).unwrap();
        let mut notes = Vec::new();
        let dir = resolve_and_migrate_app_dir(&empty, &mut notes);
        assert_eq!(dir, empty.join(APP_DIR));
        assert!(notes.is_empty(), "{notes:?}");

        // Upgrade from v2.8: only IdleTrigger exists → renamed atomically to CandyKit.
        let upgrade = root.join("upgrade");
        let old = upgrade.join(LEGACY_APP_DIR);
        fs::create_dir_all(&old).unwrap();
        write(&old.join(CONFIG), "language = \"zh-CN\"\n");
        write(&old.join(STATE), "{\"window_pinned\":true}");
        notes.clear();
        let dir = resolve_and_migrate_app_dir(&upgrade, &mut notes);
        assert_eq!(dir, upgrade.join(APP_DIR));
        assert!(!old.exists(), "legacy folder should be renamed away");
        assert_eq!(
            fs::read_to_string(dir.join(CONFIG)).unwrap(),
            "language = \"zh-CN\"\n"
        );
        assert_eq!(
            fs::read_to_string(dir.join(STATE)).unwrap(),
            "{\"window_pinned\":true}"
        );
        assert!(!notes.is_empty());

        // Fallback file-by-file merge when CandyKit already exists:
        // CandyKit config wins, missing state.json is copied, empty IdleTrigger removed.
        let mixed = root.join("mixed");
        let mixed_old = mixed.join(LEGACY_APP_DIR);
        let mixed_new = mixed.join(APP_DIR);
        fs::create_dir_all(&mixed_old).unwrap();
        fs::create_dir_all(&mixed_new).unwrap();
        write(&mixed_old.join(CONFIG), "old-config");
        write(&mixed_old.join(STATE), "real-state");
        write(&mixed_new.join(CONFIG), "new-config");
        notes.clear();
        let dir = resolve_and_migrate_app_dir(&mixed, &mut notes);
        assert_eq!(dir, mixed_new);
        assert_eq!(
            fs::read_to_string(mixed_new.join(CONFIG)).unwrap(),
            "new-config"
        );
        assert_eq!(
            fs::read_to_string(mixed_new.join(STATE)).unwrap(),
            "real-state"
        );
        assert!(!mixed_old.exists(), "empty legacy folder should be removed");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_names_stay_beside_the_exe_in_legacy_mode() {
        let dir = PathBuf::from("somewhere");
        let location = DataLocation {
            dir: dir.clone(),
            legacy: true,
        };
        assert_eq!(location.config_file(), dir.join("IdleTrigger.toml"));
        assert_eq!(location.state_file(), dir.join("IdleTrigger.state.json"));
        let location = DataLocation {
            dir: dir.clone(),
            legacy: false,
        };
        assert_eq!(location.config_file(), dir.join("config.toml"));
        assert_eq!(location.state_file(), dir.join("state.json"));
    }

    #[test]
    fn mapped_name_is_ascii_case_insensitive() {
        assert_eq!(mapped_name("idletrigger.toml").as_deref(), Some(CONFIG));
        assert_eq!(
            mapped_name("IDLETRIGGER.TOML.bak").as_deref(),
            Some("config.toml.bak")
        );
        assert_eq!(
            mapped_name("idletrigger.state.json").as_deref(),
            Some(STATE)
        );
        assert_eq!(
            mapped_name("IdleTrigger.LOG.1").as_deref(),
            Some("app.log.1")
        );
    }

    #[test]
    fn partial_migration_failure_keeps_all_legacy_sources_intact() {
        let root = temp_root("partial");
        let exe_dir = root.join("exe");
        let dst_dir = root.join("appdata");
        fs::create_dir_all(&exe_dir).unwrap();
        // Block `state.json` at the destination with a directory so its copy
        // fails while `IdleTrigger.toml` succeeds.
        fs::create_dir_all(dst_dir.join(STATE)).unwrap();
        write(&exe_dir.join(LEGACY_CONFIG), "language = \"zh-CN\"\n");
        write(&exe_dir.join(LEGACY_STATE), "{\"runs\":1}");

        let mut notes = Vec::new();
        assert!(!relocate(&dst_dir, &exe_dir, &mut notes));
        // Because critical_ready is false, the session will fall back to
        // exe_dir — so IdleTrigger.toml must still be intact beside the EXE
        // and the newly copied config.toml in AppData must be rolled back.
        assert!(!dst_dir.join(CONFIG).exists());
        assert_eq!(
            fs::read_to_string(exe_dir.join(LEGACY_CONFIG)).unwrap(),
            "language = \"zh-CN\"\n"
        );
        assert_eq!(
            fs::read_to_string(exe_dir.join(LEGACY_STATE)).unwrap(),
            "{\"runs\":1}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
