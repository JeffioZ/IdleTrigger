//! Windows 11 22H2+ DWM colorization repair: apply an auxiliary theme through
//! COM, restore the original theme and color preferences, then notify apps.

use std::io;
use std::path::PathBuf;

use windows::Win32::Foundation::{
    ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, ERROR_SUCCESS, LPARAM, WPARAM,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, RegCloseKey, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE,
    WM_THEMECHANGED,
};
use windows::core::PCWSTR;

use crate::theme::{PERSONALIZE_KEY, read_registry_dword};
use crate::wide;

/// Runs the full DWM refresh.
pub fn refresh_dwm_colorization() -> io::Result<()> {
    let session = crate::theme::com::Session::new()?;
    let (snapshot, encoding) = match crate::background_io::read("theme snapshot", || {
        current_theme_snapshot().map_err(|error| error.to_string())
    }) {
        Ok(parsed) => parsed,
        Err(error) => {
            // Auto Dark Mode's light path: without a theme file to patch,
            // a broadcast refresh still nudges DWM (its "Standard" level).
            // The full colorization round needs a real .theme file, which
            // the user can create by switching themes once in Windows
            // Personalization.
            crate::log_line(&format!(
                "dwm refresh: no theme file ({error}); broadcast-only refresh"
            ));
            // The caller broadcasts after releasing the operation lock,
            // including this fallback path.
            return Ok(());
        }
    };
    let apps_light = read_registry_dword(PERSONALIZE_KEY, "AppsUseLightTheme")
        .map(|v| v != 0)
        .unwrap_or_else(|| theme_mode(&snapshot, "AppMode"));
    let system_light = read_registry_dword(PERSONALIZE_KEY, "SystemUsesLightTheme")
        .map(|v| v != 0)
        .unwrap_or_else(|| theme_mode(&snapshot, "SystemMode"));
    let accent = current_accent_color()
        .ok_or_else(|| io::Error::other("Windows accent color is unavailable"))?;
    let original_dwm =
        read_registry_dword("Software\\Microsoft\\Windows\\DWM", "ColorizationColor");
    let patched = patch_theme_file(&snapshot, apps_light, system_light, accent);
    let path = write_refresh_theme(&patched, encoding)?;
    crate::background_io::ensure_running().map_err(io::Error::other)?;
    // Apply with every mutable section ignored, the way Auto Dark Mode's
    // DwmRefreshHandler does: wallpaper, cursors, sounds and screensavers
    // stay untouched — the legacy flag-less ApplyTheme would reset them to
    // whatever the theme file happened to store.
    let applied = session.add_and_select(
        &path.to_string_lossy(),
        crate::theme::com::IGNORE_MUTABLE_SECTIONS,
        crate::theme::com::PACK_SILENT,
    );
    if applied.is_ok() {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    // Always attempt recovery, including when applying the helper theme failed.
    let mut errors = Vec::new();
    if let Err(error) = applied {
        errors.push(format!("apply helper theme: {error}"));
    }
    if let Err(error) = session.restore()
        && let Err(retry) = session.restore()
    {
        errors.push(format!("restore original theme: {error}; retry: {retry}"));
    }
    if let Some(color) = original_dwm
        && let Err(error) = write_dwm_colorization(color)
    {
        errors.push(error.to_string());
    }
    for (key, light) in [
        ("AppsUseLightTheme", apps_light),
        ("SystemUsesLightTheme", system_light),
    ] {
        if let Err(error) = write_personalize(key, light) {
            errors.push(error.to_string());
        } else if read_registry_dword(PERSONALIZE_KEY, key) != Some(light as u32) {
            errors.push(format!("Windows did not retain {key}"));
        }
    }
    let result = if errors.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(errors.join("; ")))
    };
    // The helper theme file stays put: the apply registers it in the theme
    // list, and deleting the file would leave a ghost entry (Auto Dark Mode
    // keeps its DwmRefreshTheme for the same reason). The next repair
    // overwrites it with a fresh ThemeId.
    result
}

fn theme_mode(source: &str, key: &str) -> bool {
    let mut section = false;
    for line in source.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.eq_ignore_ascii_case("[VisualStyles]");
        } else if section
            && let Some((name, value)) = line.split_once('=')
            && name.trim().eq_ignore_ascii_case(key)
        {
            return !value.trim().eq_ignore_ascii_case("Dark");
        }
    }
    true
}
fn themes_dir() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("LOCALAPPDATA is unavailable"))?;
    Ok(local.join("Microsoft\\Windows\\Themes"))
}

fn current_theme_snapshot() -> io::Result<(String, ThemeEncoding)> {
    let mut candidates = Vec::new();
    if let Some(path) = read_registry_string(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes",
        "CurrentTheme",
    ) {
        // Windows stores CurrentTheme as REG_SZ even when it contains %SystemRoot%.
        candidates.push(crate::reg::expand_env_vars(&path));
    }
    candidates.push(
        themes_dir()?
            .join("Custom.theme")
            .to_string_lossy()
            .to_string(),
    );
    for path in &candidates {
        if let Ok((text, encoding)) = read_theme_snapshot(path)
            && has_section(&text, "Theme")
            && has_section(&text, "VisualStyles")
        {
            return Ok((text, encoding));
        }
    }
    Err(io::Error::other(
        "no current theme file path is available (switch themes once in Windows \
         Personalization so a theme file exists, then repair again)",
    ))
}

/// The .theme encodings we round-trip. Windows writes UTF-16LE; UTF-8 and
/// ANSI (code-page) sources keep a byte-compatible image, which works because
/// every line we patch is ASCII-only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThemeEncoding {
    Utf16,
    Utf8,
    /// themeui writes code-page (e.g. GBK) files when the theme carries local
    /// text; those bytes are never valid UTF-8 as a whole.
    Ansi,
}

/// Sharing (32) and lock (33) violations are the transient theme-file locks
/// worth waiting out; consts because `matches!` patterns take no arithmetic.
const SHARING_VIOLATION: i32 = ERROR_SHARING_VIOLATION.0 as i32;
const LOCK_VIOLATION: i32 = ERROR_LOCK_VIOLATION.0 as i32;

/// Reads a theme file, waiting out transient locks: themeui can hold the
/// file briefly while applying themes (Auto Dark Mode reads with the same
/// retry budget). Missing or malformed candidates fail fast instead.
fn read_theme_snapshot(path: &str) -> io::Result<(String, ThemeEncoding)> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match read_theme_file(path) {
            Ok(parsed) => return Ok(parsed),
            Err(error) => {
                let transient = matches!(
                    error.raw_os_error(),
                    Some(SHARING_VIOLATION | LOCK_VIOLATION)
                );
                if !transient || attempt >= 5 {
                    return Err(error);
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        }
    }
}

fn read_theme_file(path: &str) -> io::Result<(String, ThemeEncoding)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take((1 << 20) + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1 << 20 {
        return Err(io::Error::other("theme snapshot exceeds the size limit"));
    }
    decode_theme_bytes(&bytes).ok_or_else(|| io::Error::other("unsupported theme file encoding"))
}

fn decode_theme_bytes(bytes: &[u8]) -> Option<(String, ThemeEncoding)> {
    if bytes.starts_with(&[0xff, 0xfe]) {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        return Some((String::from_utf16(&units).ok()?, ThemeEncoding::Utf16));
    }
    if let Ok(text) = String::from_utf8(bytes.to_vec()) {
        return Some((
            text.trim_start_matches('\u{feff}').to_string(),
            ThemeEncoding::Utf8,
        ));
    }
    // Code-page file: map each byte onto U+0000..U+00FF so unpatched lines
    // survive verbatim when written back. GBK lead/trail bytes never collide
    // with '=', '\r' or '\n' and can never start a line, so the ASCII-only
    // line parsing below stays sound inside this image.
    Some((
        bytes.iter().map(|&byte| byte as char).collect(),
        ThemeEncoding::Ansi,
    ))
}

fn has_section(text: &str, section: &str) -> bool {
    let header = format!("[{section}]");
    text.lines().any(|l| l.trim().eq_ignore_ascii_case(&header))
}

fn read_registry_string(subkey: &str, value: &str) -> Option<String> {
    crate::reg::read_sz(HKEY_CURRENT_USER, subkey, Some(value), false)
}

fn current_accent_color() -> Option<u32> {
    if let Some(data) = read_registry_binary(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent",
        "AccentPalette",
    ) && data.len() >= 16
    {
        return Some(
            0xFF00_0000 | (data[12] as u32) << 16 | (data[13] as u32) << 8 | data[14] as u32,
        );
    }
    if let Some(v) = read_registry_dword("Software\\Microsoft\\Windows\\DWM", "ColorizationColor") {
        // DWM\ColorizationColor is already 0xAARRGGBB; force opaque alpha
        // for the helper theme file.
        return Some(0xFF00_0000 | (v & 0x00FF_FFFF));
    }
    None
}

fn read_registry_binary(subkey: &str, value: &str) -> Option<Vec<u8>> {
    crate::reg::read_binary(HKEY_CURRENT_USER, subkey, value, false)
}

fn nudged_colorization(color: u32) -> u32 {
    if color & 0xF >= 9 {
        color - 1
    } else {
        color + 1
    }
}

fn patch_theme_file(source: &str, apps_light: bool, system_light: bool, accent: u32) -> String {
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let id = format!("{{{}}}", pseudo_guid_upper());
    let color = format!("0X{:08X}", nudged_colorization(accent));
    for (section, values) in [
        (
            "Theme",
            vec![("DisplayName", "CandyKit DWM Refresh"), ("ThemeId", &id)],
        ),
        (
            "VisualStyles",
            vec![
                ("AutoColorization", "0"),
                ("ColorizationColor", &color),
                ("AppMode", if apps_light { "Light" } else { "Dark" }),
                ("SystemMode", if system_light { "Light" } else { "Dark" }),
            ],
        ),
    ] {
        let header = format!("[{section}]");
        let Some(start) = lines
            .iter()
            .position(|line| line.trim().eq_ignore_ascii_case(&header))
            .map(|i| i + 1)
        else {
            continue;
        };
        let end = (start..lines.len())
            .find(|i| lines[*i].trim().starts_with('['))
            .unwrap_or(lines.len());
        let mut missing = Vec::new();
        for (key, value) in values {
            let mut found = false;
            for line in &mut lines[start..end] {
                if line
                    .split_once('=')
                    .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case(key))
                {
                    *line = format!("{key}={value}");
                    found = true;
                }
            }
            if !found {
                missing.push(format!("{key}={value}"));
            }
        }
        lines.splice(end..end, missing);
    }
    lines.join(newline) + newline
}
fn pseudo_guid_upper() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let raw = t.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ pid.rotate_left(64);
    format!(
        "{:08X}-{:04X}-{:04X}-{:04X}-{:012X}",
        (raw >> 96) as u32,
        (raw >> 80) as u16,
        (raw >> 64) as u16,
        (raw >> 48) as u16,
        raw & 0xFFFF_FFFF_FFFF
    )
}

fn write_refresh_theme(content: &str, encoding: ThemeEncoding) -> io::Result<PathBuf> {
    let dir = themes_dir()?;
    std::fs::create_dir_all(&dir)?;
    let _ = std::fs::remove_file(dir.join("IdleTriggerDwmRefresh.theme"));
    let path = dir.join("CandyKitDwmRefresh.theme");
    std::fs::write(&path, theme_bytes_for(content, encoding))?;
    Ok(path)
}

/// Serializes in the source encoding: themeui re-reads this file, and a
/// UTF-16LE theme must not come back as UTF-8 — non-ASCII paths (localized
/// user names, wallpaper folders) would mangle when re-read as ANSI.
fn theme_bytes_for(content: &str, encoding: ThemeEncoding) -> Vec<u8> {
    match encoding {
        ThemeEncoding::Utf16 => {
            let mut bytes = vec![0xff, 0xfe];
            bytes.extend(content.encode_utf16().flat_map(|unit| unit.to_le_bytes()));
            bytes
        }
        ThemeEncoding::Utf8 => content.as_bytes().to_vec(),
        // Every character came in as one byte (or is an ASCII patch value);
        // anything wider would mean the caller mixed encodings.
        ThemeEncoding::Ansi => content
            .chars()
            .map(|c| u8::try_from(c).unwrap_or(b'?'))
            .collect(),
    }
}

/// Nudges `HKCU\...\DWM\ColorizationColor` by ±1: the signal that makes
/// DWM re-commit (what Go achieved via the auxiliary-theme COM round-trip).
fn write_dwm_colorization(value: u32) -> io::Result<()> {
    let key = wide("Software\\Microsoft\\Windows\\DWM");
    let val = wide("ColorizationColor");
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return Err(io::Error::other("open DWM key"));
        }
        let bytes = value.to_le_bytes();
        let result = RegSetValueExW(hkey, PCWSTR(val.as_ptr()), None, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if result != ERROR_SUCCESS {
            return Err(io::Error::other("write ColorizationColor"));
        }
        Ok(())
    }
}

fn write_personalize(value_name: &str, light: bool) -> io::Result<()> {
    let key = wide(PERSONALIZE_KEY);
    let val = wide(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return Err(io::Error::other("open Personalize"));
        }
        let bytes = (light as u32).to_le_bytes();
        let result = RegSetValueExW(hkey, PCWSTR(val.as_ptr()), None, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if result != ERROR_SUCCESS {
            return Err(io::Error::other(format!("write {value_name}")));
        }
        Ok(())
    }
}

/// Sends the 5-notification theme-change broadcast (Go notifyThemeChanged):
/// WM_SETTINGCHANGE ×3 + WM_SYSCOLORCHANGE + WM_THEMECHANGED, 250ms each.
pub fn notify_theme_changed() {
    unsafe {
        let _ = send_timeout(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            LPARAM(wide("ImmersiveColorSet").as_ptr() as isize),
        );
        let _ = send_timeout(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            LPARAM(wide("WindowsThemeElement").as_ptr() as isize),
        );
        let _ = send_timeout(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            LPARAM(wide("Policy").as_ptr() as isize),
        );
        let _ = send_timeout(HWND_BROADCAST, WM_SYSCOLORCHANGE, LPARAM(0));
        let _ = send_timeout(HWND_BROADCAST, WM_THEMECHANGED, LPARAM(0));
    }
}

unsafe fn send_timeout(hwnd: windows::Win32::Foundation::HWND, msg: u32, lp: LPARAM) -> bool {
    unsafe { SendMessageTimeoutW(hwnd, msg, WPARAM(0), lp, SMTO_ABORTIFHUNG, 250, None).0 != 0 }
}

/// Whether the OS supports the full DWM refresh (Win11 22H2+, build ≥ 22621).
pub fn full_dwm_refresh_available() -> bool {
    crate::system::windows_build() >= 22621
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helper_theme_updates_only_the_correct_sections_and_preserves_modes() {
        let source = "[theme]\r\nDisplayName=Original\r\n[Control Panel\\Desktop]\r\nWallpaper=keep.jpg\r\n[visualstyles]\r\nappmode=Dark\r\nSystemMode=Light\r\nPath=keep.msstyles\r\n[Sounds]\r\nAppMode=untouched\r\n";
        let patched = patch_theme_file(source, false, true, 0xff123456);
        assert!(patched.contains("Wallpaper=keep.jpg\r\n"));
        assert!(patched.contains("Path=keep.msstyles\r\n"));
        assert!(patched.contains("[Sounds]\r\nAppMode=untouched\r\n"));
        let visual = patched
            .split("[visualstyles]")
            .nth(1)
            .unwrap()
            .split("[Sounds]")
            .next()
            .unwrap();
        assert!(visual.contains("ColorizationColor=0XFF123457"));
        assert!(!visual.contains("DisplayName="));
        assert!(!theme_mode(&patched, "AppMode"));
        assert!(theme_mode(&patched, "SystemMode"));
    }
    #[test]
    fn theme_bytes_round_trip_preserves_the_source_encoding() {
        let content = "[Theme]\r\nDisplayName=壁纸 Wallpaper\r\n";
        let utf16 = theme_bytes_for(content, ThemeEncoding::Utf16);
        assert_eq!(&utf16[..2], &[0xff, 0xfe]);
        assert_eq!(
            decode_theme_bytes(&utf16),
            Some((content.to_string(), ThemeEncoding::Utf16))
        );
        assert_eq!(
            decode_theme_bytes(&theme_bytes_for(content, ThemeEncoding::Utf8)),
            Some((content.to_string(), ThemeEncoding::Utf8))
        );
        // A UTF-16 body with an odd trailing byte is rejected, not guessed.
        assert!(decode_theme_bytes(&[0xff, 0xfe, 0x41]).is_none());
    }
    #[test]
    fn ansi_theme_files_round_trip_byte_for_byte() {
        // GBK for "中文": a CJK Windows writes Custom.theme in the ANSI code
        // page, which is not valid UTF-8 — the reader used to reject it and
        // every repair silently degraded to the broadcast-only no-op.
        let gbk: &[u8] = b"[Theme]\r\nDisplayName=x\r\n[Control Panel\\Desktop]\r\n\
Wallpaper=C:\\\xD6\xD0\xCE\xC4.bmp\r\n[VisualStyles]\r\nAppMode=Light\r\n";
        let (text, encoding) = decode_theme_bytes(gbk).unwrap();
        assert_eq!(encoding, ThemeEncoding::Ansi);
        assert_eq!(theme_bytes_for(&text, ThemeEncoding::Ansi), gbk.to_vec());
        // Patched lines become ASCII; untouched GBK bytes survive verbatim.
        let patched = patch_theme_file(&text, false, true, 0xff123456);
        assert!(patched.contains("DisplayName=CandyKit DWM Refresh"));
        let bytes = theme_bytes_for(&patched, ThemeEncoding::Ansi);
        assert!(bytes.starts_with(b"[Theme]\r\n"));
        let wallpaper = bytes
            .split(|&b| b == b'\n')
            .find(|line| line.starts_with(b"Wallpaper="))
            .unwrap();
        assert_eq!(wallpaper, b"Wallpaper=C:\\\xD6\xD0\xCE\xC4.bmp\r");
    }
}
