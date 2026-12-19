//! Crisp Chinese & Latin text rasterizer backed by Win32 GDI (`Microsoft YaHei UI` + `DrawTextW`).
//!
//! Renders text onto a temporary black 32bpp top-down DIB section in pure white, extracts accurate
//! anti-aliased coverage alpha per pixel, and composites it directly into a `tiny_skia::Pixmap`
//! with premultiplied RGBA blending. Zero external font files, 100% offline, crisp at any DPI.

use tiny_skia::Pixmap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl TextColor {
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
}

/// Measures single-line or multi-line text pixel bounds using GDI `DrawTextW(..., DT_CALCRECT)`.
#[cfg(target_os = "windows")]
pub fn measure_text(text: &str, font_px: i32, bold: bool, max_width: Option<i32>) -> (i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW, DEFAULT_CHARSET,
        DEFAULT_PITCH, DT_CALCRECT, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject,
        DrawTextW, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, OUT_DEFAULT_PRECIS, SelectObject,
    };

    if text.is_empty() {
        return (0, font_px.max(12));
    }

    let wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let height = -font_px.clamp(9, 200);
    let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL } as i32;

    // SAFETY: Standard GDI font + memory DC lifecycle, all objects properly restored and deleted.
    unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() {
            return (text.chars().count() as i32 * font_px / 2, font_px);
        }
        let hfont = CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        );
        let old_font = if !hfont.is_null() {
            SelectObject(hdc, hfont as _)
        } else {
            std::ptr::null_mut()
        };

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: max_width.unwrap_or(0).max(0),
            bottom: 0,
        };
        let mut flags = DT_CALCRECT | DT_LEFT | DT_NOPREFIX;
        if max_width.is_some() {
            flags |= DT_WORDBREAK;
        }
        DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rect, flags);

        if !old_font.is_null() && old_font as isize != -1 {
            SelectObject(hdc, old_font);
        }
        if !hfont.is_null() {
            DeleteObject(hfont as _);
        }
        DeleteDC(hdc);

        (
            (rect.right - rect.left).max(1),
            (rect.bottom - rect.top).max(font_px.max(12)),
        )
    }
}

#[cfg(not(target_os = "windows"))]
pub fn measure_text(text: &str, font_px: i32, _bold: bool, _max_width: Option<i32>) -> (i32, i32) {
    let lines = text.lines().count().max(1) as i32;
    let max_chars = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as i32;
    ((max_chars * font_px * 6 / 10).max(1), lines * font_px)
}

/// Renders anti-aliased text onto `pixmap` at top-left `(dst_x, dst_y)`.
/// When `centered_in` is provided (`Some((box_w, box_h))`), centers the text neatly within that box.
#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
pub fn draw_text_onto_pixmap(
    pixmap: &mut Pixmap,
    text: &str,
    dst_x: i32,
    dst_y: i32,
    font_px: i32,
    bold: bool,
    color: TextColor,
    max_width: Option<i32>,
    centered_in: Option<(i32, i32)>,
) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
        DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
        DeleteDC, DeleteObject, DrawTextW, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, GdiFlush,
        OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };

    if text.is_empty() || color.a == 0 {
        return;
    }

    let (box_w, box_h) = if let Some((cw, ch)) = centered_in {
        (cw.max(4), ch.max(4))
    } else {
        let (mw, mh) = measure_text(text, font_px, bold, max_width);
        // Add small padding so anti-aliased overhang pixels never clip.
        (mw + 6, mh + 4)
    };

    let buf_w = box_w.clamp(1, 4096);
    let buf_h = box_h.clamp(1, 4096);

    let wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let height = -font_px.clamp(9, 200);
    let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL } as i32;

    // SAFETY: Standard Win32 GDI off-screen 32bpp DIB section lifecycle. Every created GDI object
    // is selected out and freed before returning.
    unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() {
            return;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: buf_w,
                biHeight: -buf_h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed(); 1],
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(
            hdc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if hbmp.is_null() || bits.is_null() {
            DeleteDC(hdc);
            return;
        }

        let Some(pixel_count) = (buf_w as usize).checked_mul(buf_h as usize) else {
            DeleteObject(hbmp as _);
            DeleteDC(hdc);
            return;
        };
        let Some(byte_len) = pixel_count.checked_mul(4) else {
            DeleteObject(hbmp as _);
            DeleteDC(hdc);
            return;
        };
        let old_bmp = SelectObject(hdc, hbmp as _);
        std::ptr::write_bytes(bits as *mut u8, 0, byte_len);

        let hfont = CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        );
        let old_font = if !hfont.is_null() {
            SelectObject(hdc, hfont as _)
        } else {
            std::ptr::null_mut()
        };

        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, 0x00FF_FFFF); // Pure white on pure black -> exact luminance alpha mask

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: buf_w,
            bottom: buf_h,
        };
        let flags = if centered_in.is_some() {
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
        } else if max_width.is_some() {
            DT_LEFT | DT_WORDBREAK | DT_NOPREFIX
        } else {
            DT_LEFT | DT_NOPREFIX
        };

        DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rect, flags);
        GdiFlush();

        let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
        composite_alpha_mask_onto_pixmap(pixmap, src, buf_w, buf_h, dst_x, dst_y, color);

        if !old_font.is_null() && old_font as isize != -1 {
            SelectObject(hdc, old_font);
        }
        if !hfont.is_null() {
            DeleteObject(hfont as _);
        }
        if !old_bmp.is_null() && old_bmp as isize != -1 {
            SelectObject(hdc, old_bmp);
        }
        DeleteObject(hbmp as _);
        DeleteDC(hdc);
    }
}

#[cfg(not(target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
pub fn draw_text_onto_pixmap(
    _pixmap: &mut Pixmap,
    _text: &str,
    _dst_x: i32,
    _dst_y: i32,
    _font_px: i32,
    _bold: bool,
    _color: TextColor,
    _max_width: Option<i32>,
    _centered_in: Option<(i32, i32)>,
) {
}

/// Composites a BGRA white-on-black alpha mask onto a premultiplied-RGBA `tiny_skia::Pixmap`
/// using standard Porter-Duff SrcOver blending.
fn composite_alpha_mask_onto_pixmap(
    pixmap: &mut Pixmap,
    src_bgra: &[u8],
    src_w: i32,
    src_h: i32,
    dst_x: i32,
    dst_y: i32,
    color: TextColor,
) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let dst = pixmap.data_mut();

    let min_x = 0.max(-dst_x);
    let min_y = 0.max(-dst_y);
    let max_x = src_w.min(pw - dst_x);
    let max_y = src_h.min(ph - dst_y);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let ca = u32::from(color.a);
    let cr = u32::from(color.r);
    let cg = u32::from(color.g);
    let cb = u32::from(color.b);

    for sy in min_y..max_y {
        let dy = dst_y + sy;
        let src_row = (sy * src_w) as usize;
        let dst_row = (dy * pw) as usize;
        for sx in min_x..max_x {
            let s_idx = (src_row + sx as usize) * 4;
            // White-on-black GDI output: max(B, G, R) gives anti-aliased glyph coverage.
            let cov = u32::from(
                src_bgra[s_idx]
                    .max(src_bgra[s_idx + 1])
                    .max(src_bgra[s_idx + 2]),
            );
            if cov == 0 {
                continue;
            }
            let alpha = (cov * ca + 127) / 255;
            if alpha == 0 {
                continue;
            }
            let inv_a = 255 - alpha;
            let sr = (cr * alpha + 127) / 255;
            let sg = (cg * alpha + 127) / 255;
            let sb = (cb * alpha + 127) / 255;

            let d_idx = (dst_row + (dst_x + sx) as usize) * 4;
            let dr = u32::from(dst[d_idx]);
            let dg = u32::from(dst[d_idx + 1]);
            let db = u32::from(dst[d_idx + 2]);
            let da = u32::from(dst[d_idx + 3]);

            dst[d_idx] = (sr + (dr * inv_a + 127) / 255).min(255) as u8;
            dst[d_idx + 1] = (sg + (dg * inv_a + 127) / 255).min(255) as u8;
            dst[d_idx + 2] = (sb + (db * inv_a + 127) / 255).min(255) as u8;
            dst[d_idx + 3] = (alpha + (da * inv_a + 127) / 255).min(255) as u8;
        }
    }
}
