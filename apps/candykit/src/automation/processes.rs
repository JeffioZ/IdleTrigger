//! Backend process enumeration, PE `FileDescription` lookup, and executable
//! validation for the inline Process Picker in the CandyKit automation drawer.

use std::path::Path;

use candykit_core::automation as auto;

use crate::wide;

/// One row in the process picker list.
#[derive(Clone, Debug)]
pub(crate) struct PickItem {
    pub(crate) target: auto::ProcessTarget,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) count: u32,
}

/// Takes a snapshot of currently running user-space processes (excluding kernel
/// pseudo-processes and self), merged with any already-selected targets.
pub(crate) fn list_running_processes(
    selected: &[auto::ProcessTarget],
) -> Result<Vec<PickItem>, String> {
    let snapshot =
        crate::automation::Snapshot::take().ok_or_else(|| "snapshot unavailable".to_string())?;
    let self_pid = std::process::id();
    let mut targets: Vec<auto::ProcessTarget> = snapshot
        .names()
        .iter()
        .filter(|name| {
            !name.starts_with('[')
                && snapshot
                    .pid_names()
                    .iter()
                    .any(|(n, pid)| n == *name && *pid != self_pid)
        })
        .map(|name| auto::ProcessTarget {
            kind: auto::MATCH_NAME.into(),
            executable: snapshot.display_of(name).to_string(),
            path: String::new(),
        })
        .collect();
    for target in selected {
        if !targets.iter().any(|t| t.key() == target.key()) {
            targets.push(target.clone());
        }
    }

    let cached_desc = crate::runtime::lock(&crate::automation::rules::DESCRIPTIONS).clone();
    let mut items = Vec::with_capacity(targets.len());
    for target in targets {
        let count = snapshot.count_target(&target);
        let description = cached_desc.get(&target.key()).cloned().unwrap_or_default();
        let name = if target.kind == auto::MATCH_PATH {
            target.path.clone()
        } else {
            target.executable.clone()
        };
        items.push(PickItem {
            target,
            name,
            description,
            count,
        });
    }
    Ok(items)
}

/// Enriches a process list with PE `FileDescription` strings and caches them.
pub(crate) fn enrich_descriptions(items: &mut [PickItem]) {
    let Some(snapshot) = crate::automation::Snapshot::take() else {
        return;
    };
    for item in items.iter_mut() {
        if !item.description.is_empty() {
            continue;
        }
        let path = if item.target.kind == auto::MATCH_PATH {
            Some(item.target.path.clone())
        } else {
            snapshot.path_of(&item.target.executable.to_lowercase())
        };
        if let Some(desc) = path.as_deref().and_then(file_description) {
            item.description = desc;
        }
    }
    let mut cache = crate::runtime::lock(&crate::automation::rules::DESCRIPTIONS);
    if cache.len() > 2048 {
        cache.clear();
    }
    for item in items.iter() {
        if !item.description.is_empty() {
            cache.insert(item.target.key(), item.description.clone());
        }
    }
}

/// Validates a browsed file path as a real Windows `.exe` binary and returns a
/// path-matched `ProcessTarget`.
pub(crate) fn validate_exe_path(path: &Path) -> Result<auto::ProcessTarget, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext != "exe" {
        return Err(crate::t_pub("process_picker_invalid_exe"));
    }
    let path_str = path.to_string_lossy().trim().to_string();
    let wide_path = wide(&path_str);
    let mut binary_type: u32 = 0;
    let valid = unsafe {
        windows::Win32::Storage::FileSystem::GetBinaryTypeW(
            windows::core::PCWSTR(wide_path.as_ptr()),
            &mut binary_type,
        )
        .is_ok()
    };
    if !valid {
        return Err(crate::t_pub("process_picker_invalid_exe"));
    }
    let executable = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(auto::ProcessTarget {
        kind: auto::MATCH_PATH.into(),
        executable,
        path: path_str,
    })
}

/// Reads the `FileDescription` string from a PE version resource.
pub(crate) fn file_description(path: &str) -> Option<String> {
    use windows::core::PCWSTR;
    unsafe {
        let wide_path = wide(path);
        let size = windows::Win32::Storage::FileSystem::GetFileVersionInfoSizeW(
            PCWSTR(wide_path.as_ptr()),
            None,
        );
        if size == 0 || size > 16 * 1024 * 1024 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if windows::Win32::Storage::FileSystem::GetFileVersionInfoW(
            PCWSTR(wide_path.as_ptr()),
            None,
            size,
            data.as_mut_ptr().cast(),
        )
        .is_err()
        {
            return None;
        }
        let mut block: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        let query = windows::core::w!("\\VarFileInfo\\Translation");
        if !windows::Win32::Storage::FileSystem::VerQueryValueW(
            data.as_ptr().cast(),
            query,
            &mut block,
            &mut len,
        )
        .as_bool()
            || len < 4
        {
            return None;
        }
        let start = data.as_ptr() as usize;
        let end = start + data.len();
        if block.is_null()
            || (block as usize) < start
            || (block as usize)
                .checked_add(len as usize)
                .is_none_or(|p| p > end)
        {
            return None;
        }
        for index in 0..(len / 4) as usize {
            let lang = (block as *const u16).add(index * 2).read_unaligned();
            let code_page = (block as *const u16).add(index * 2 + 1).read_unaligned();
            let sub = format!(
                "\\StringFileInfo\\{:04x}{:04x}\\FileDescription",
                lang, code_page
            );
            let sub_wide = wide(&sub);
            let mut text: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut text_len: u32 = 0;
            if !windows::Win32::Storage::FileSystem::VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(sub_wide.as_ptr()),
                &mut text,
                &mut text_len,
            )
            .as_bool()
                || text.is_null()
            {
                continue;
            }
            if (text as usize) < start
                || (text as usize)
                    .checked_add(text_len as usize * 2)
                    .is_none_or(|p| p > end)
            {
                continue;
            }
            let chars: Vec<u16> = (0..text_len as usize)
                .map(|i| (text as *const u16).add(i).read_unaligned())
                .collect();
            let trimmed = String::from_utf16_lossy(&chars)
                .trim_matches('\0')
                .trim()
                .to_string();
            if !trimmed.is_empty() {
                return Some(crate::automation::rules::clean_single_line(&trimmed));
            }
        }
        None
    }
}
