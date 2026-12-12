//! Minimal GDI+ antialiased vector text painter used exclusively by the
//! retained Win32 layered lock-key HUD (`popups.rs`).

use std::sync::OnceLock;

use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::{
    GdipCreateFontFromLogfontW, GdipCreateFromHDC, GdipCreateSolidFill, GdipCreateStringFormat,
    GdipDeleteBrush, GdipDeleteFont, GdipDeleteGraphics, GdipDeleteStringFormat, GdipDrawString,
    GdipMeasureString, GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdipSetStringFormatAlign,
    GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, GdiplusStartup, GdiplusStartupInput,
    GpBrush, GpFont, GpGraphics, GpSolidFill, GpStringFormat, PixelOffsetModeHighQuality, RectF,
    SmoothingModeAntiAlias, Status, StringAlignmentCenter, StringAlignmentNear,
    TextRenderingHintAntiAlias,
};
use windows::core::PCWSTR;

static GDIPLUS_READY: OnceLock<bool> = OnceLock::new();

fn ensure_gdiplus() -> bool {
    *GDIPLUS_READY.get_or_init(|| unsafe {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let mut token: usize = 0;
        GdiplusStartup(&mut token, &input, std::ptr::null_mut()) == Status(0)
    })
}

fn argb(colorref: u32) -> u32 {
    let r = colorref & 0xFF;
    let g = (colorref >> 8) & 0xFF;
    let b = (colorref >> 16) & 0xFF;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

fn make_logfont(face: &str, size_px: f32, weight: i32) -> windows::Win32::Graphics::Gdi::LOGFONTW {
    let mut lf = windows::Win32::Graphics::Gdi::LOGFONTW {
        lfHeight: -(size_px.round() as i32).max(1),
        lfWeight: weight,
        ..Default::default()
    };
    for (dst, src) in lf.lfFaceName.iter_mut().zip(face.encode_utf16().take(31)) {
        *dst = src;
    }
    lf
}

/// Measures text with GDI+ `TextRenderingHintAntiAlias` (full 256-level vector
/// grayscale AA, avoiding GDI ClearType color fringes and synthetic bold jaggies).
pub fn measure_aa_text(dc: HDC, face: &str, size_px: f32, weight: i32, text: &str) -> (f32, f32) {
    if text.is_empty() || !ensure_gdiplus() {
        return (0.0, size_px);
    }
    unsafe {
        let mut g: *mut GpGraphics = std::ptr::null_mut();
        if GdipCreateFromHDC(dc, &mut g) != Status(0) || g.is_null() {
            return (0.0, size_px);
        }
        let _ = GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
        let lf = make_logfont(face, size_px, weight);
        let mut font: *mut GpFont = std::ptr::null_mut();
        let mut fmt: *mut GpStringFormat = std::ptr::null_mut();
        let mut result = (0.0f32, size_px);
        if GdipCreateFontFromLogfontW(dc, &lf, &mut font) == Status(0)
            && !font.is_null()
            && GdipCreateStringFormat(0x0000_1000, 0, &mut fmt) == Status(0)
            && !fmt.is_null()
        {
            let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let layout = RectF {
                X: 0.0,
                Y: 0.0,
                Width: 2000.0,
                Height: 200.0,
            };
            let mut bounds = RectF::default();
            if GdipMeasureString(
                g,
                PCWSTR(wide.as_ptr()),
                (wide.len() - 1) as i32,
                font,
                &layout,
                fmt,
                &mut bounds,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == Status(0)
            {
                result = (bounds.Width, bounds.Height);
            }
        }
        if !fmt.is_null() {
            let _ = GdipDeleteStringFormat(fmt);
        }
        if !font.is_null() {
            let _ = GdipDeleteFont(font);
        }
        let _ = GdipDeleteGraphics(g);
        result
    }
}

/// Draws smooth 256-level vector antialiased text into `dc` using GDI+.
#[allow(clippy::too_many_arguments)]
pub fn draw_aa_text(
    dc: HDC,
    face: &str,
    size_px: f32,
    weight: i32,
    text: &str,
    rect: (f32, f32, f32, f32),
    color: u32,
    center_h: bool,
) {
    if text.is_empty() || !ensure_gdiplus() {
        return;
    }
    unsafe {
        let mut g: *mut GpGraphics = std::ptr::null_mut();
        if GdipCreateFromHDC(dc, &mut g) != Status(0) || g.is_null() {
            return;
        }
        let _ = GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
        let _ = GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);

        let lf = make_logfont(face, size_px, weight);
        let mut font: *mut GpFont = std::ptr::null_mut();
        let mut fmt: *mut GpStringFormat = std::ptr::null_mut();
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        if GdipCreateFontFromLogfontW(dc, &lf, &mut font) == Status(0)
            && !font.is_null()
            && GdipCreateStringFormat(0x0000_1000, 0, &mut fmt) == Status(0)
            && !fmt.is_null()
            && GdipCreateSolidFill(argb(color), &mut brush) == Status(0)
            && !brush.is_null()
        {
            let _ = GdipSetStringFormatAlign(
                fmt,
                if center_h {
                    StringAlignmentCenter
                } else {
                    StringAlignmentNear
                },
            );
            let _ = GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
            let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let layout = RectF {
                X: rect.0,
                Y: rect.1,
                Width: rect.2,
                Height: rect.3,
            };
            let _ = GdipDrawString(
                g,
                PCWSTR(wide.as_ptr()),
                (wide.len() - 1) as i32,
                font,
                &layout,
                fmt,
                brush as *const GpBrush,
            );
        }
        if !brush.is_null() {
            let _ = GdipDeleteBrush(brush as *mut GpBrush);
        }
        if !fmt.is_null() {
            let _ = GdipDeleteStringFormat(fmt);
        }
        if !font.is_null() {
            let _ = GdipDeleteFont(font);
        }
        let _ = GdipDeleteGraphics(g);
    }
}
