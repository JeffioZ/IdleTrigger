//! Minimal GDI+ antialiased rounded-rectangle & button painter used exclusively
//! by the retained Win32 countdown warning cards and lock-key HUD.

use std::sync::OnceLock;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, FillRect, HDC,
    HFONT, HGDIOBJ, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArcI, GdipClosePathFigure, GdipCreateFontFromLogfontW,
    GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill, GdipCreateStringFormat,
    GdipDeleteBrush, GdipDeleteFont, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen,
    GdipDeleteStringFormat, GdipDrawPath, GdipDrawString, GdipFillPath, GdipMeasureString,
    GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdipSetStringFormatAlign,
    GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, GdiplusStartup, GdiplusStartupInput,
    GpBrush, GpFont, GpGraphics, GpPath, GpPen, GpSolidFill, GpStringFormat,
    PixelOffsetModeHighQuality, RectF, SmoothingModeAntiAlias, Status, StringAlignmentCenter,
    StringAlignmentNear, TextRenderingHintAntiAlias, UnitPixel,
};
use windows::core::PCWSTR;

use crate::theme::Palette;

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

pub fn fill_rect(dc: HDC, rect: &RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(COLORREF(color));
        let _ = FillRect(dc, rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

/// Draws an antialiased rounded rectangle with GDI+. Falls back to plain GDI
/// fill when GDI+ cannot start.
pub fn fill_rounded_rect(dc: HDC, rect: &RECT, radius: i32, fill: u32, border: u32) {
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return;
    }
    if !ensure_gdiplus() {
        fill_rect(dc, rect, fill);
        return;
    }
    unsafe {
        let mut g: *mut GpGraphics = std::ptr::null_mut();
        if GdipCreateFromHDC(dc, &mut g) != Status(0) || g.is_null() {
            fill_rect(dc, rect, fill);
            return;
        }
        let _ = GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);

        let mut path: *mut GpPath = std::ptr::null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) == Status(0) && !path.is_null() {
            let r = radius.clamp(1, (w.min(h) / 2).max(1));
            let d = r * 2;
            let (x, y) = (rect.left, rect.top);
            let _ = GdipAddPathArcI(path, x, y, d, d, 180.0, 90.0);
            let _ = GdipAddPathArcI(path, x + w - d - 1, y, d, d, 270.0, 90.0);
            let _ = GdipAddPathArcI(path, x + w - d - 1, y + h - d - 1, d, d, 0.0, 90.0);
            let _ = GdipAddPathArcI(path, x, y + h - d - 1, d, d, 90.0, 90.0);
            let _ = GdipClosePathFigure(path);

            let mut brush: *mut GpSolidFill = std::ptr::null_mut();
            if GdipCreateSolidFill(argb(fill), &mut brush) == Status(0) && !brush.is_null() {
                let _ = GdipFillPath(g, brush as *mut GpBrush, path);
                let _ = GdipDeleteBrush(brush as *mut GpBrush);
            }
            if border != fill {
                let mut pen: *mut GpPen = std::ptr::null_mut();
                if GdipCreatePen1(argb(border), 1.0, UnitPixel, &mut pen) == Status(0)
                    && !pen.is_null()
                {
                    let _ = GdipDrawPath(g, pen, path);
                    let _ = GdipDeletePen(pen);
                }
            }
            let _ = GdipDeletePath(path);
        }
        let _ = GdipDeleteGraphics(g);
    }
}

/// Paints a CandyKit v3.0 button on the Win32 countdown warning card.
pub fn draw_warning_btn(
    dc: HDC,
    rect: &RECT,
    font: HFONT,
    caption: &str,
    p: &Palette,
    danger: bool,
    pressed: bool,
) {
    fill_rect(dc, rect, p.elevated);
    let (fill, border, text_color) = if danger {
        let bg = if pressed {
            p.danger_pressed
        } else {
            p.danger_bg
        };
        (bg, bg, p.danger_text)
    } else {
        let bg = if pressed { p.border } else { p.surface };
        (bg, p.border, p.text)
    };
    let radius = crate::dpi::scale(6).max(4);
    fill_rounded_rect(dc, rect, radius, fill, border);

    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(text_color));
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let mut wide: Vec<u16> = caption.encode_utf16().collect();
        let mut text_rect = *rect;
        let _ = DrawTextW(
            dc,
            &mut wide,
            &mut text_rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dc, old);
    }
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
