//! System integration: global hotkeys (Ctrl+Win+Shift+S sleep,
//! Win+Shift+L lock, Win+Shift+N toggle Stay Awake, Win+Shift+D manual
//! day/night switch), the autostart registration and its startup repair,
//! and the cached Windows build number.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};

pub const HOTKEY_IDS: [u32; 4] = [10, 11, 12, 13];
static HOTKEYS_INCOMPLETE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The built-in system actions this binary can execute (the whitelist
/// behind `main::try_system_action`).
pub const SYSTEM_ACTIONS: [&str; 7] = [
    candykit_core::automation::ACTION_LOCK,
    candykit_core::automation::ACTION_SLEEP,
    candykit_core::automation::ACTION_HIBERNATE,
    candykit_core::automation::ACTION_SHUTDOWN,
    candykit_core::automation::ACTION_RESTART,
    candykit_core::automation::ACTION_SCREEN_OFF,
    candykit_core::automation::ACTION_LOGOFF,
];

struct Binding {
    vk: u16,
    modifiers: u32,
}

fn bindings() -> [Binding; 4] {
    [
        Binding {
            vk: b'S' as u16,
            modifiers: MOD_CONTROL.0 | MOD_WIN.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0,
        },
        Binding {
            vk: b'L' as u16,
            modifiers: MOD_WIN.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0,
        },
        Binding {
            vk: b'N' as u16,
            modifiers: MOD_WIN.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0,
        },
        Binding {
            vk: b'D' as u16,
            modifiers: MOD_WIN.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0,
        },
    ]
}

/// Registers on the calling thread (must own the hidden window).
pub fn register_all() -> Vec<&'static str> {
    let mut failed = Vec::new();
    unsafe {
        for (index, binding) in bindings().into_iter().enumerate() {
            let ok = RegisterHotKey(
                Some(crate::hwnd(&crate::HIDDEN)),
                HOTKEY_IDS[index] as i32,
                windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS(binding.modifiers),
                binding.vk as u32,
            )
            .is_ok();
            if !ok {
                failed.push(
                    [
                        "Ctrl+Win+Shift+S",
                        "Win+Shift+L",
                        "Win+Shift+N",
                        "Win+Shift+D",
                    ][index],
                );
            }
        }
    }
    HOTKEYS_INCOMPLETE.store(!failed.is_empty(), std::sync::atomic::Ordering::SeqCst);
    failed
}

pub fn unregister_all() {
    HOTKEYS_INCOMPLETE.store(false, std::sync::atomic::Ordering::SeqCst);
    unsafe {
        for id in HOTKEY_IDS {
            let _ = UnregisterHotKey(Some(crate::hwnd(&crate::HIDDEN)), id as i32);
        }
    }
}

// ---- Autostart --------------------------------------------------------

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::core::PCWSTR;

const VALUE_NAME: &str = "CandyKit";
const LEGACY_VALUE_NAME: &str = "IdleTrigger";
const SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

use crate::wide;

fn extract_registered_exe(command: &str) -> String {
    command
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"'))
        .map(|(target, _)| target.to_string())
        .unwrap_or_else(|| command.split_whitespace().next().unwrap_or("").to_string())
}

unsafe fn query_run_value(key: HKEY, value_name: &str) -> Result<Option<String>, String> {
    unsafe {
        let mut size = 0;
        let name = wide(value_name);
        let mut kind = windows::Win32::System::Registry::REG_VALUE_TYPE::default();
        let status = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        );
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS || kind != REG_SZ || size > 128 * 1024 {
            crate::log_line("autostart registration is damaged; rewriting it");
            return Ok(Some(String::new()));
        }
        let mut data = vec![0u8; size as usize];
        let status = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(data.as_mut_ptr()),
            Some(&mut size),
        );
        if status != ERROR_SUCCESS || !size.is_multiple_of(2) {
            crate::log_line("autostart registration is unreadable; rewriting it");
            return Ok(Some(String::new()));
        }
        data.truncate(size as usize);
        Ok(Some(String::from_utf16_lossy(
            &data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .take_while(|c| *c != 0)
                .collect::<Vec<_>>(),
        )))
    }
}

unsafe fn delete_run_value(value_name: &str) -> bool {
    unsafe {
        let subkey = wide(SUBKEY);
        let name = wide(value_name);
        let mut hkey = HKEY::default();
        let opened = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_WRITE,
            &mut hkey,
        );
        if opened != ERROR_SUCCESS {
            return opened == ERROR_FILE_NOT_FOUND;
        }
        let result = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
        let _ = RegCloseKey(hkey);
        result == ERROR_SUCCESS || result == ERROR_FILE_NOT_FOUND
    }
}

pub fn autostart_is_enabled() -> bool {
    unsafe {
        let subkey = wide(SUBKEY);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let present = [VALUE_NAME, LEGACY_VALUE_NAME].iter().any(|entry| {
            let name = wide(entry);
            let mut size: u32 = 0;
            RegQueryValueExW(
                hkey,
                PCWSTR(name.as_ptr()),
                None,
                None,
                None,
                Some(&mut size),
            ) == ERROR_SUCCESS
        });
        let _ = RegCloseKey(hkey);
        present
    }
}

/// Repair only an existing registration (and smoothly migrate a legacy
/// `IdleTrigger` Run value to `CandyKit`); never opt the user into autostart.
pub fn autostart_ensure_current() -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let opened = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide(SUBKEY).as_ptr()),
            None,
            KEY_READ,
            &mut key,
        );
        if opened == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if opened != ERROR_SUCCESS {
            return Err(format!("open autostart: {}", opened.0));
        }
        let result = (|| {
            let current = query_run_value(key, VALUE_NAME)?;
            let legacy = query_run_value(key, LEGACY_VALUE_NAME)?;
            let path = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            let expected = format!("\"{path}\" --minimized");

            match (current, legacy) {
                // Not registered under either name: user turned autostart off.
                (None, None) => Ok(()),
                // Pre-v3.0 legacy entry only: migrate to `CandyKit` if it
                // points at this EXE or a missing/damaged path; never hijack
                // another existing copy.
                (None, Some(old_cmd)) => {
                    let reg_path = extract_registered_exe(&old_cmd);
                    if !reg_path.is_empty()
                        && !reg_path.eq_ignore_ascii_case(&path)
                        && std::path::Path::new(&reg_path).exists()
                    {
                        crate::log_line(&format!(
                            "legacy autostart points at another existing copy; left as registered: {reg_path}"
                        ));
                        return Ok(());
                    }
                    if !autostart_enable(&path) {
                        return Err("could not migrate autostart registration".into());
                    }
                    crate::log_line("migrated autostart entry from IdleTrigger to CandyKit");
                    Ok(())
                }
                // Current `CandyKit` entry exists: repair if stale, and drop
                // any redundant legacy entry pointing to us or a missing path.
                (Some(cur_cmd), old_opt) => {
                    if let Some(old_cmd) = old_opt {
                        let old_path = extract_registered_exe(&old_cmd);
                        if old_path.is_empty()
                            || old_path.eq_ignore_ascii_case(&path)
                            || !std::path::Path::new(&old_path).exists()
                        {
                            let _ = delete_run_value(LEGACY_VALUE_NAME);
                        }
                    }
                    if cur_cmd != expected {
                        let registered_path = extract_registered_exe(&cur_cmd);
                        if std::path::Path::new(&registered_path).exists() {
                            crate::log_line(&format!(
                                "autostart points at another existing copy; left as registered: {registered_path}"
                            ));
                            return Ok(());
                        }
                        if !autostart_enable(&path) {
                            return Err("could not update autostart registration".into());
                        }
                    }
                    Ok(())
                }
            }
        })();
        let _ = RegCloseKey(key);
        result
    }
}

pub fn autostart_enable(exe_path: &str) -> bool {
    if exe_path.is_empty() || exe_path.contains(['\0', '"']) {
        return false;
    }
    unsafe {
        let subkey = wide(SUBKEY);
        let name = wide(VALUE_NAME);
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let value: Vec<u8> = format!("\"{exe_path}\" --minimized")
            .encode_utf16()
            .chain([0])
            .flat_map(|c| c.to_le_bytes())
            .collect();
        let ok = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&value))
            == ERROR_SUCCESS;
        if ok {
            let legacy = wide(LEGACY_VALUE_NAME);
            let _ = RegDeleteValueW(hkey, PCWSTR(legacy.as_ptr()));
        }
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn autostart_disable() -> bool {
    unsafe {
        let ok_cur = delete_run_value(VALUE_NAME);
        let ok_old = delete_run_value(LEGACY_VALUE_NAME);
        ok_cur && ok_old
    }
}
/// Windows 11 client only; newer Server builds do not use its menu switch.
pub fn is_windows_11() -> bool {
    static CLIENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    windows_build() >= 22000
        && *CLIENT.get_or_init(|| {
            crate::reg::read_sz(
                HKEY_LOCAL_MACHINE,
                "SYSTEM\\CurrentControlSet\\Control\\ProductOptions",
                Some("ProductType"),
                true,
            )
            .is_some_and(|product| product.eq_ignore_ascii_case("WinNT"))
        })
}

/// OS build from the machine registry; HKCU does not contain this version key.
pub fn windows_build() -> u32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        crate::reg::read_sz(
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
            Some("CurrentBuildNumber"),
            true,
        )
        .and_then(|build| build.parse().ok())
        .unwrap_or(0)
    })
}
