//! System light/dark detection, CandyKit v3.0 Mineral Cobalt palettes for the
//! retained Win32 layered cards/popups, and DWM chrome helpers.

pub(crate) mod com;
pub(crate) mod contrast;
pub(crate) mod engine;
pub(crate) mod refresh;
pub(crate) mod repair;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, HBRUSH, InvalidateRect};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::core::BOOL;

/// COLORREF (0x00BBGGRR) helper from 0xRRGGBB hex.
const fn rgb(hex: u32) -> u32 {
    let r = (hex >> 16) & 0xFF;
    let g = (hex >> 8) & 0xFF;
    let b = hex & 0xFF;
    (b << 16) | (g << 8) | r
}

/// Semantic palette (COLORREF 0x00BBGGRR) shared by Win32 layered HUD cards,
/// countdown warnings, and high-contrast fallback.
#[derive(Clone, Copy)]
pub struct Palette {
    pub window_bg: u32,
    pub surface: u32,
    pub elevated: u32,
    pub hover_surface: u32,
    pub border: u32,
    pub text: u32,
    pub text2: u32,
    pub muted: u32,
    pub accent: u32,
    pub danger_bg: u32,
    pub danger_pressed: u32,
    pub danger_text: u32,
}

/// CandyKit v3.0 Mineral Cobalt — Light (Pure Solid L0–L3).
const LIGHT_PALETTE: Palette = Palette {
    window_bg: rgb(0xF4F6F9),     // L0
    surface: rgb(0xFFFFFF),       // L1
    elevated: rgb(0xFFFFFF),      // L3
    hover_surface: rgb(0xEAEFF5), // L2
    border: rgb(0xDCE2EC),        // Outline
    text: rgb(0x111622),          // Text1
    text2: rgb(0x4E586B),         // Text2
    muted: rgb(0x616D82),         // Text3
    accent: rgb(0x2558D4),        // Primary
    danger_bg: rgb(0xC42B37),     // Error
    danger_pressed: rgb(0x9F212B),
    danger_text: rgb(0xFFFFFF),
};

/// CandyKit v3.0 Mineral Cobalt — Dark (Pure Solid L0–L3).
const DARK_PALETTE: Palette = Palette {
    window_bg: rgb(0x0F1115),     // L0
    surface: rgb(0x171A20),       // L1
    elevated: rgb(0x252A34),      // L3
    hover_surface: rgb(0x20242D), // L2
    border: rgb(0x2D3340),        // Outline
    text: rgb(0xEEF1F6),          // Text1
    text2: rgb(0xA4AEBF),         // Text2
    muted: rgb(0x8993A6),         // Text3
    accent: rgb(0x6B96FF),        // Primary
    danger_bg: rgb(0xC42B37),
    danger_pressed: rgb(0x9E202A),
    danger_text: rgb(0xFFFFFF),
};

/// Live palette for the active theme.
pub fn palette() -> &'static Palette {
    if let Some(p) = crate::theme::contrast::palette() {
        return p;
    }
    if is_dark() {
        &DARK_PALETTE
    } else {
        &LIGHT_PALETTE
    }
}

/// App light/dark preference (`AppsUseLightTheme`).
static DARK: AtomicBool = AtomicBool::new(false);
/// System shell/taskbar light/dark preference (`SystemUsesLightTheme`).
static SYSTEM_DARK: AtomicBool = AtomicBool::new(false);

pub fn is_dark() -> bool {
    DARK.load(Ordering::SeqCst)
}

/// Whether the Windows taskbar / system chrome is dark (`SystemUsesLightTheme == 0`).
/// Used for hot-switching `tray-light`/`tray-dark` and `WM_SETICON` window/taskbar icons.
pub fn is_system_dark() -> bool {
    SYSTEM_DARK.load(Ordering::SeqCst)
}

pub fn bg_color() -> u32 {
    palette().window_bg
}

pub fn bg_brush() -> HBRUSH {
    cached_brush(bg_color())
}

pub fn elevated_brush() -> HBRUSH {
    cached_brush(palette().elevated)
}

/// Applies Windows 11 rounded corners (`DWMWCP_ROUND`) and themed native border
/// (`DWMWA_BORDER_COLOR`) to a borderless window or popup card.
pub fn apply_popup_chrome(hwnd: HWND) -> bool {
    unsafe {
        let round: u32 = 2; // DWMWCP_ROUND
        let rounded = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(33),
            &round as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok();
        if rounded {
            let border = palette().border;
            let _ = DwmSetWindowAttribute(
                hwnd,
                windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(34), // DWMWA_BORDER_COLOR
                &border as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
        rounded
    }
}

fn cached_brush(color: u32) -> HBRUSH {
    static CACHE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, isize>>> =
        std::sync::LazyLock::new(Default::default);
    HBRUSH(
        *crate::runtime::lock(&CACHE)
            .entry(color)
            .or_insert_with(|| unsafe { CreateSolidBrush(COLORREF(color)).0 as isize })
            as *mut _,
    )
}

/// Devtools/test override: force both app and system theme regardless of registry.
#[cfg(feature = "devtools")]
pub fn force_dark(value: bool) {
    DARK.store(value, Ordering::SeqCst);
    SYSTEM_DARK.store(value, Ordering::SeqCst);
}

/// Reads the registry light/dark preferences. Returns true when either changed.
pub fn refresh_from_registry() -> bool {
    let contrast = crate::theme::contrast::refresh();
    let app_dark = read_light_preference("AppsUseLightTheme")
        .map(|light| !light)
        .unwrap_or(false);
    let sys_dark = read_light_preference("SystemUsesLightTheme")
        .map(|light| !light)
        .unwrap_or(app_dark);
    let app_changed = app_dark != DARK.swap(app_dark, Ordering::SeqCst);
    let sys_changed = sys_dark != SYSTEM_DARK.swap(sys_dark, Ordering::SeqCst);
    app_changed || sys_changed || contrast
}

pub(crate) const PERSONALIZE_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

pub(crate) fn read_registry_dword(subkey: &str, value: &str) -> Option<u32> {
    crate::reg::read_dword(HKEY_CURRENT_USER, subkey, value, false)
}

pub fn read_light_preference(name: &str) -> Option<bool> {
    read_registry_dword(PERSONALIZE_KEY, name).map(|value| value != 0)
}

/// Applies the immersive dark-mode DWM attribute to a top-level HWND.
pub fn apply_to_window(hwnd: HWND) {
    unsafe {
        set_preferred_app_mode_allow_dark();
        allow_dark_for_window(hwnd, is_dark());
        let value: i32 = if is_dark() { 1 } else { 0 };
        let attr20 = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(DWMWA_USE_IMMERSIVE_DARK_MODE as i32),
            &value as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
        if attr20.is_err() {
            let _ = DwmSetWindowAttribute(
                hwnd,
                windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(
                    DWMWA_USE_IMMERSIVE_DARK_MODE_LEGACY as i32,
                ),
                &value as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

pub fn apply_to_all() {
    sync_process_dark_mode(is_dark());
    for hwnd in [
        crate::warning::hwnd_of_warning(),
        crate::hwnd(&crate::ACTION_WARN_HWND),
    ] {
        if !hwnd.is_invalid()
            && unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() }
        {
            apply_to_window(hwnd);
            apply_popup_chrome(hwnd);
        }
    }
    crate::tray::refresh_theme_icon();
    crate::ui::notify_theme_changed();
}

unsafe fn get_proc_by_ordinal(
    module: windows::Win32::Foundation::HMODULE,
    ordinal: u16,
) -> windows::Win32::Foundation::FARPROC {
    if crate::system::windows_build() < 17763 {
        return None;
    }
    unsafe {
        windows::Win32::System::LibraryLoader::GetProcAddress(
            module,
            windows::core::PCSTR(ordinal as usize as *const u8),
        )
    }
}

fn uxtheme() -> Option<windows::Win32::Foundation::HMODULE> {
    static MODULE: OnceLock<isize> = OnceLock::new();
    let module = *MODULE.get_or_init(|| unsafe {
        windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::w!("uxtheme.dll"))
            .map(|module| module.0 as isize)
            .unwrap_or(0)
    });
    (module != 0).then_some(windows::Win32::Foundation::HMODULE(module as *mut _))
}

fn allow_dark_for_window(hwnd: HWND, allow: bool) {
    type AllowDarkModeForWindow = unsafe extern "system" fn(HWND, BOOL) -> BOOL;
    static FN: OnceLock<Option<AllowDarkModeForWindow>> = OnceLock::new();
    let func = *FN.get_or_init(|| unsafe {
        let uxtheme = uxtheme()?;
        get_proc_by_ordinal(uxtheme, 133).map(|p| std::mem::transmute(p))
    });
    if let Some(func) = func {
        let _ = unsafe { func(hwnd, BOOL::from(allow)) };
    }
}

fn preferred_app_mode() -> Option<unsafe extern "system" fn(i32) -> i32> {
    static FN: OnceLock<Option<unsafe extern "system" fn(i32) -> i32>> = OnceLock::new();
    *FN.get_or_init(|| unsafe {
        let uxtheme = uxtheme()?;
        get_proc_by_ordinal(uxtheme, 135).map(|p| std::mem::transmute(p))
    })
}

fn set_preferred_app_mode_allow_dark() {
    static CALLED: AtomicBool = AtomicBool::new(false);
    if let Some(func) = preferred_app_mode()
        && !CALLED.swap(true, Ordering::SeqCst)
    {
        let _ = unsafe { func(1) };
    }
}

/// Syncs process-level uxtheme dark preference so native dialogs (e.g.
/// `IFileOpenDialog` used by `cpui::FileDialog`) match the active theme.
fn sync_process_dark_mode(dark: bool) {
    type NoArg = unsafe extern "system" fn();
    static FLUSH: OnceLock<Option<NoArg>> = OnceLock::new();
    static REFRESH: OnceLock<Option<NoArg>> = OnceLock::new();
    unsafe {
        let Some(uxtheme) = uxtheme() else { return };
        let refresh = *REFRESH.get_or_init(|| {
            get_proc_by_ordinal(uxtheme, 104).map(|p| std::mem::transmute::<_, NoArg>(p))
        });
        if let Some(func) = refresh {
            func();
        }
        set_preferred_app_mode_for(dark);
        let flush = *FLUSH.get_or_init(|| {
            get_proc_by_ordinal(uxtheme, 136).map(|p| std::mem::transmute::<_, NoArg>(p))
        });
        if let Some(func) = flush {
            func();
        }
    }
}

fn set_preferred_app_mode_for(dark: bool) {
    if let Some(func) = preferred_app_mode() {
        let mode = if crate::system::windows_build() < 18362 {
            i32::from(dark)
        } else if dark {
            2
        } else {
            3
        };
        let _ = unsafe { func(mode) };
    }
}

pub fn is_color_set_change(lparam: isize) -> bool {
    if lparam == 0 {
        return false;
    }
    unsafe {
        let mut buffer = [0u16; 64];
        let mut index = 0;
        while index < buffer.len() {
            let wide = *(lparam as *const u16).add(index);
            if wide == 0 {
                break;
            }
            buffer[index] = wide;
            index += 1;
        }
        let name = String::from_utf16_lossy(&buffer[..index]);
        name.eq_ignore_ascii_case("ImmersiveColorSet")
    }
}

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_USE_IMMERSIVE_DARK_MODE_LEGACY: u32 = 19;
