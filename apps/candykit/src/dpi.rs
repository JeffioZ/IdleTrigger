//! Lightweight DPI and Windows text-scale helpers for the retained Win32
//! layered lock-key HUD and action/idle countdown warning cards.

use std::cell::Cell;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateFontIndirectW, HFONT, LOGFONTW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SystemParametersInfoW,
};

thread_local! { static CURRENT: Cell<i32> = const { Cell::new(0) }; }
static TEXT_PERCENT: LazyLock<AtomicU32> = LazyLock::new(|| AtomicU32::new(query_text_percent()));

pub fn text_percent() -> u32 {
    TEXT_PERCENT.load(Ordering::SeqCst)
}

pub fn refresh_text_scale() {
    TEXT_PERCENT.store(query_text_percent(), Ordering::SeqCst);
}

fn query_text_percent() -> u32 {
    let factor = query_text_factor().unwrap_or(1.0);
    if factor.is_finite() && (1.0..=2.25).contains(&factor) {
        (factor * 100.0).round() as u32
    } else {
        100
    }
}

fn query_text_factor() -> Option<f64> {
    unsafe {
        use windows::Win32::System::WinRT::{
            RO_INIT_MULTITHREADED, RoActivateInstance, RoInitialize, RoUninitialize,
        };
        use windows::core::Interface;
        let initialized = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        let factor = RoActivateInstance(&windows::core::HSTRING::from(
            "Windows.UI.ViewManagement.UISettings",
        ))
        .and_then(|instance| instance.cast::<windows::UI::ViewManagement::UISettings>())
        .and_then(|s| s.TextScaleFactor())
        .ok();
        if initialized {
            RoUninitialize();
        }
        factor
    }
}

pub struct Scope(i32);

impl Scope {
    pub fn window(hwnd: HWND) -> Self {
        let dpi = if !hwnd.is_invalid() {
            unsafe { GetDpiForWindow(hwnd) as i32 }
        } else {
            0
        };
        let eff = if dpi > 0 {
            dpi
        } else {
            crate::DPI_SCALE.load(Ordering::SeqCst).max(96)
        };
        let prev = CURRENT.replace(eff);
        Self(prev)
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

pub fn scale(v: i32) -> i32 {
    let base = CURRENT.get();
    let dpi = if base > 0 {
        base
    } else {
        crate::DPI_SCALE.load(Ordering::SeqCst).max(96)
    };
    let eff = (dpi as i64 * text_percent() as i64 + 50) / 100;
    ((v as i64 * eff + 48) / 96) as i32
}

pub fn font(size_px: i32, weight: i32, italic: bool) -> HFONT {
    unsafe {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let _ = SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut core::ffi::c_void),
            Default::default(),
        );
        let mut lf: LOGFONTW = metrics.lfMessageFont;
        lf.lfHeight = -scale(size_px).max(1);
        lf.lfWeight = weight;
        lf.lfItalic = u8::from(italic);
        CreateFontIndirectW(&lf)
    }
}
