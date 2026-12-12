//! Minimal GDI+ antialiased vector text rasterizer used exclusively by the
//! retained Win32 layered lock-key HUD (`popups.rs`).
//!
//! Renders each text run onto a temporary `PixelFormat32bppPARGB` surface using
//! `GenericTypographic` + `TextRenderingHintAntiAliasGridFit`, then crops strictly to
//! the non-zero glyph ink bounding box so callers can optically center CJK and
//! Latin text to sub-pixel accuracy without GDI+ overhang or font-cell bias.

use std::sync::OnceLock;

use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromScan0, GdipCreateFontFromLogfontW, GdipCreateSolidFill, GdipDeleteBrush,
    GdipDeleteFont, GdipDeleteGraphics, GdipDeleteStringFormat, GdipDisposeImage, GdipDrawString,
    GdipGetImageGraphicsContext, GdipGetStringFormatFlags, GdipMeasureString,
    GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdipSetStringFormatFlags,
    GdipSetTextRenderingHint, GdipStringFormatGetGenericTypographic, GdiplusStartup,
    GdiplusStartupInput, GpBitmap, GpBrush, GpFont, GpGraphics, GpImage, GpSolidFill,
    GpStringFormat, PixelFormatAlpha, PixelFormatGDI, PixelFormatPAlpha,
    PixelOffsetModeHighQuality, RectF, SmoothingModeAntiAlias, Status,
    TextRenderingHintAntiAliasGridFit,
};
use windows::core::PCWSTR;

const PIXEL_FORMAT_32BPP_PARGB: i32 =
    (11 | (32 << 8) | PixelFormatAlpha | PixelFormatPAlpha | PixelFormatGDI) as i32;
const STRING_FORMAT_NO_WRAP: i32 = 0x0000_1000;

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

/// Tightly cropped 8-bit antialiased glyph coverage mask (`w × h`), plus
/// `origin_y` (top ink coordinate in the scratch buffer) so callers can align
/// mixed-case strings by cap-height baseline rather than descender extent.
pub struct TextMask {
    pub w: i32,
    pub h: i32,
    pub origin_y: i32,
    pub alpha: Vec<u8>,
}

/// Rasterizes `text` with GDI+ `TextRenderingHintAntiAliasGridFit` + `GenericTypographic`
/// and returns its tightly cropped glyph ink mask.
pub fn rasterize_aa_text(
    dc: HDC,
    face: &str,
    size_px: f32,
    weight: i32,
    text: &str,
) -> Option<TextMask> {
    if text.is_empty() || !ensure_gdiplus() {
        return None;
    }
    unsafe {
        let lf = make_logfont(face, size_px, weight);
        let mut font: *mut GpFont = std::ptr::null_mut();
        if GdipCreateFontFromLogfontW(dc, &lf, &mut font) != Status(0) || font.is_null() {
            return None;
        }
        let mut fmt: *mut GpStringFormat = std::ptr::null_mut();
        if GdipStringFormatGetGenericTypographic(&mut fmt) != Status(0) || fmt.is_null() {
            let _ = GdipDeleteFont(font);
            return None;
        }
        let mut flags: i32 = 0;
        if GdipGetStringFormatFlags(fmt, &mut flags) == Status(0) {
            let _ = GdipSetStringFormatFlags(fmt, flags | STRING_FORMAT_NO_WRAP);
        }

        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let text_len = (wide.len() - 1) as i32;

        // First measure with a tiny 1x1 PARGB surface so we allocate a compact scratch buffer.
        let mut probe_px = [0u8; 4];
        let mut probe_bmp: *mut GpBitmap = std::ptr::null_mut();
        let mut probe_g: *mut GpGraphics = std::ptr::null_mut();
        let mut bounds = RectF::default();
        let measured = GdipCreateBitmapFromScan0(
            1,
            1,
            4,
            PIXEL_FORMAT_32BPP_PARGB,
            Some(probe_px.as_mut_ptr().cast_const()),
            &mut probe_bmp,
        ) == Status(0)
            && !probe_bmp.is_null()
            && GdipGetImageGraphicsContext(probe_bmp as *mut GpImage, &mut probe_g) == Status(0)
            && !probe_g.is_null()
            && {
                let _ = GdipSetTextRenderingHint(probe_g, TextRenderingHintAntiAliasGridFit);
                let layout = RectF {
                    X: 0.0,
                    Y: 0.0,
                    Width: 2000.0,
                    Height: 300.0,
                };
                GdipMeasureString(
                    probe_g,
                    PCWSTR(wide.as_ptr()),
                    text_len,
                    font,
                    &layout,
                    fmt,
                    &mut bounds,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) == Status(0)
            };
        if !probe_g.is_null() {
            let _ = GdipDeleteGraphics(probe_g);
        }
        if !probe_bmp.is_null() {
            let _ = GdipDisposeImage(probe_bmp as *mut GpImage);
        }

        let pad: i32 = 8;
        let est_w = if measured {
            (bounds.Width.ceil() as i32).max(4)
        } else {
            ((text.chars().count() as f32 * size_px * 1.2).ceil() as i32).max(16)
        };
        let est_h = if measured {
            (bounds.Height.ceil() as i32).max((size_px * 1.6).ceil() as i32)
        } else {
            (size_px * 2.0).ceil() as i32
        };
        let buf_w = (est_w + pad * 2 + 8).min(1024);
        let buf_h = (est_h + pad * 2 + 8).min(256);
        let mut buf = vec![0u8; (buf_w * buf_h * 4) as usize];

        let mut bmp: *mut GpBitmap = std::ptr::null_mut();
        let mut g: *mut GpGraphics = std::ptr::null_mut();
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        let ok = GdipCreateBitmapFromScan0(
            buf_w,
            buf_h,
            buf_w * 4,
            PIXEL_FORMAT_32BPP_PARGB,
            Some(buf.as_mut_ptr().cast_const()),
            &mut bmp,
        ) == Status(0)
            && !bmp.is_null()
            && GdipGetImageGraphicsContext(bmp as *mut GpImage, &mut g) == Status(0)
            && !g.is_null()
            && GdipCreateSolidFill(0xFFFF_FFFF, &mut brush) == Status(0)
            && !brush.is_null()
            && {
                let _ = GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
                let _ = GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
                let layout = RectF {
                    X: pad as f32,
                    Y: pad as f32,
                    Width: (buf_w - pad) as f32,
                    Height: (buf_h - pad) as f32,
                };
                GdipDrawString(
                    g,
                    PCWSTR(wide.as_ptr()),
                    text_len,
                    font,
                    &layout,
                    fmt,
                    brush as *const GpBrush,
                ) == Status(0)
            };

        if !brush.is_null() {
            let _ = GdipDeleteBrush(brush as *mut GpBrush);
        }
        if !g.is_null() {
            let _ = GdipDeleteGraphics(g);
        }
        if !bmp.is_null() {
            let _ = GdipDisposeImage(bmp as *mut GpImage);
        }
        let _ = GdipDeleteStringFormat(fmt);
        let _ = GdipDeleteFont(font);

        if !ok {
            return None;
        }

        // Crop tightly to the exact non-zero glyph ink bounding box.
        let mut min_x = buf_w;
        let mut min_y = buf_h;
        let mut max_x = -1;
        let mut max_y = -1;
        for y in 0..buf_h {
            let row = (y * buf_w * 4) as usize;
            for x in 0..buf_w {
                let a = buf[row + (x as usize) * 4 + 3];
                if a > 0 {
                    if x < min_x {
                        min_x = x;
                    }
                    if x > max_x {
                        max_x = x;
                    }
                    if y < min_y {
                        min_y = y;
                    }
                    if y > max_y {
                        max_y = y;
                    }
                }
            }
        }
        if max_x < min_x || max_y < min_y {
            return None;
        }

        let w = max_x - min_x + 1;
        let h = max_y - min_y + 1;
        let mut alpha = Vec::with_capacity((w * h) as usize);
        for y in min_y..=max_y {
            let row = (y * buf_w * 4) as usize;
            for x in min_x..=max_x {
                alpha.push(buf[row + (x as usize) * 4 + 3]);
            }
        }
        Some(TextMask {
            w,
            h,
            origin_y: min_y,
            alpha,
        })
    }
}
