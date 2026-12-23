//! Crisp Chinese & Latin text rasterizer backed by Win32 GDI (`Microsoft YaHei UI` + `DrawTextW`).
//!
//! Renders text onto a temporary black 32bpp top-down DIB section in pure white, extracts accurate
//! 1-byte-per-pixel anti-aliased coverage alpha masks, caches them in a bounded LRU cache so
//! repeated frames avoid GDI object churn, and composites directly into a `tiny_skia::Pixmap`
//! with premultiplied RGBA blending. Zero external font files, 100% offline, crisp at any DPI.

use std::cell::RefCell;
use std::collections::HashMap;

use tiny_skia::Pixmap;

const MAX_MASK_CACHE_ENTRIES: usize = 128;
const MAX_MASK_CACHE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SINGLE_MASK_PIXELS: usize = 1024 * 512;
const MAX_MEASURE_CACHE_ENTRIES: usize = 256;

/// Shared physical pixel font-size bounds used consistently across GDI measurement,
/// rasterization, inline Win32 `EDIT` controls, and committed `Annotation::Text` rendering
/// (covers `72dp` at up to `400%` DPI scaling).
pub const MIN_FONT_SIZE_PX: i32 = 9;
pub const MAX_FONT_SIZE_PX: i32 = 288;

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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextMaskCacheKey {
    text: String,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
    centered_in: Option<(i32, i32)>,
    edit_control: bool,
}

struct CachedAlphaMask {
    width: i32,
    height: i32,
    /// Single-channel glyph coverage mask (`0..=255`, length = `width * height`).
    alpha: Vec<u8>,
    last_used: u64,
}

struct TextAlphaMaskCache {
    entries: HashMap<TextMaskCacheKey, CachedAlphaMask>,
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    clock: u64,
}

impl TextAlphaMaskCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_entries.min(128)),
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            total_bytes: 0,
            clock: 0,
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get(&mut self, key: &TextMaskCacheKey) -> Option<(i32, i32, &[u8])> {
        let tick = self.next_tick();
        if let Some(entry) = self.entries.get_mut(key) {
            entry.last_used = tick;
        }
        self.entries
            .get(key)
            .map(|e| (e.width, e.height, e.alpha.as_slice()))
    }

    fn insert(&mut self, key: TextMaskCacheKey, width: i32, height: i32, alpha: Vec<u8>) {
        let byte_len = alpha.len();
        if byte_len > self.max_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.alpha.len());
        }
        while (self.entries.len() >= self.max_entries
            || self.total_bytes.saturating_add(byte_len) > self.max_bytes)
            && !self.entries.is_empty()
        {
            let lru_key = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = lru_key
                && let Some(removed) = self.entries.remove(&k)
            {
                self.total_bytes = self.total_bytes.saturating_sub(removed.alpha.len());
            } else {
                break;
            }
        }
        let tick = self.next_tick();
        self.total_bytes = self.total_bytes.saturating_add(byte_len);
        self.entries.insert(
            key,
            CachedAlphaMask {
                width,
                height,
                alpha,
                last_used: tick,
            },
        );
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextMeasureCacheKey {
    text: String,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
    edit_control: bool,
}

struct TextMeasureCache {
    entries: HashMap<TextMeasureCacheKey, ((i32, i32), u64)>,
    line_heights: HashMap<(i32, bool, bool), i32>,
    clock: u64,
}

impl TextMeasureCache {
    fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(64),
            line_heights: HashMap::with_capacity(16),
            clock: 0,
        }
    }

    fn get(&mut self, key: &TextMeasureCacheKey) -> Option<(i32, i32)> {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some((size, used)) = self.entries.get_mut(key) {
            *used = tick;
            return Some(*size);
        }
        None
    }

    fn insert(&mut self, key: TextMeasureCacheKey, size: (i32, i32)) {
        if self.entries.len() >= MAX_MEASURE_CACHE_ENTRIES
            && !self.entries.contains_key(&key)
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&lru_key);
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(key, (size, self.clock));
    }
}

thread_local! {
    static TEXT_MASK_CACHE: RefCell<TextAlphaMaskCache> = RefCell::new(
        TextAlphaMaskCache::new(MAX_MASK_CACHE_ENTRIES, MAX_MASK_CACHE_BYTES)
    );
    static TEXT_MEASURE_CACHE: RefCell<TextMeasureCache> = RefCell::new(TextMeasureCache::new());
}

/// Returns the exact single-line pixel pitch (`tmHeight`) for `Microsoft YaHei UI` at `font_px`,
/// matching Win32 multiline `EDIT` control line spacing and cached per `(font_px, bold, italic)`.
#[cfg(target_os = "windows")]
pub fn measure_font_line_height_styled(font_px: i32, bold: bool, italic: bool) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW, DEFAULT_CHARSET,
        DEFAULT_PITCH, DeleteDC, DeleteObject, FF_DONTCARE, FW_BOLD, FW_NORMAL, GetTextMetricsW,
        OUT_DEFAULT_PRECIS, SelectObject, TEXTMETRICW,
    };

    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    if let Ok(Some(cached)) = TEXT_MEASURE_CACHE.try_with(|c| {
        c.borrow()
            .line_heights
            .get(&(clamped_px, bold, italic))
            .copied()
    }) {
        return cached;
    }

    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let weight = if bold { FW_BOLD } else { FW_NORMAL } as i32;
    // SAFETY: Standard GDI font + memory DC lifecycle; all objects restored and freed.
    let line_h = unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() {
            return clamped_px.max(12);
        }
        let hfont = CreateFontW(
            -clamped_px,
            0,
            0,
            0,
            weight,
            u32::from(italic),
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

        let mut tm: TEXTMETRICW = std::mem::zeroed();
        let ok = GetTextMetricsW(hdc, &mut tm);

        if !old_font.is_null() && old_font as isize != -1 {
            SelectObject(hdc, old_font);
        }
        if !hfont.is_null() {
            DeleteObject(hfont as _);
        }
        DeleteDC(hdc);

        if ok != 0 && tm.tmHeight > 0 {
            tm.tmHeight.max(clamped_px.max(12))
        } else {
            ((clamped_px as f32) * 1.35).round() as i32
        }
    };

    let _ = TEXT_MEASURE_CACHE.try_with(|c| {
        c.borrow_mut()
            .line_heights
            .insert((clamped_px, bold, italic), line_h);
    });
    line_h
}

#[cfg(not(target_os = "windows"))]
pub fn measure_font_line_height_styled(font_px: i32, _bold: bool, _italic: bool) -> i32 {
    ((font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX) as f32) * 1.35).round() as i32
}

#[cfg(target_os = "windows")]
fn measure_text_internal(
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
    edit_control: bool,
) -> (i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW, DEFAULT_CHARSET,
        DEFAULT_PITCH, DT_CALCRECT, DT_EDITCONTROL, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK, DeleteDC,
        DeleteObject, DrawTextW, FF_DONTCARE, FW_BOLD, FW_NORMAL, OUT_DEFAULT_PRECIS, SelectObject,
    };

    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    if text.is_empty() {
        let lh = if edit_control {
            measure_font_line_height_styled(clamped_px, bold, italic)
        } else {
            clamped_px.max(12)
        };
        return (0, lh);
    }

    let norm_max_w = max_width.map(|w| w.max(1));
    let key = TextMeasureCacheKey {
        text: text.to_string(),
        font_px: clamped_px,
        bold,
        italic,
        max_width: norm_max_w,
        edit_control,
    };
    if let Ok(Some(hit)) = TEXT_MEASURE_CACHE.try_with(|c| c.borrow_mut().get(&key)) {
        return hit;
    }

    let wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let weight = if bold { FW_BOLD } else { FW_NORMAL } as i32;

    // SAFETY: Standard GDI font + memory DC lifecycle, all objects properly restored and deleted.
    let (mut w, mut h) = unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() {
            return (text.chars().count() as i32 * clamped_px / 2, clamped_px);
        }
        let hfont = CreateFontW(
            -clamped_px,
            0,
            0,
            0,
            weight,
            u32::from(italic),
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
            right: norm_max_w.unwrap_or(0),
            bottom: 0,
        };
        let mut flags = DT_CALCRECT | DT_LEFT | DT_NOPREFIX;
        if norm_max_w.is_some() {
            flags |= DT_WORDBREAK;
            if edit_control {
                flags |= DT_EDITCONTROL;
            }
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
            (rect.bottom - rect.top).max(clamped_px.max(12)),
        )
    };

    if italic {
        // Reserve small italic slant overhang on the right so glyphs & hit-tests never clip.
        w = w.saturating_add((clamped_px / 5).max(3));
    }

    // `DrawTextW` omits height for trailing empty lines after `\n`; match real multiline EDIT behavior.
    if edit_control && text.ends_with('\n') {
        h = h.saturating_add(measure_font_line_height_styled(clamped_px, bold, italic));
    }

    let result = (w, h);
    let _ = TEXT_MEASURE_CACHE.try_with(|c| {
        c.borrow_mut().insert(key, result);
    });
    result
}

/// Measures single-line or multi-line text pixel bounds using GDI `DrawTextW(..., DT_CALCRECT)`.
#[cfg(target_os = "windows")]
pub fn measure_text(text: &str, font_px: i32, bold: bool, max_width: Option<i32>) -> (i32, i32) {
    measure_text_internal(text, font_px, bold, false, max_width, false)
}

/// Measures text using `DT_EDITCONTROL | DT_WORDBREAK` so word-wrapping and line height match
/// both the live Win32 multiline `EDIT` control and committed `Annotation::Text` rendering.
#[cfg(target_os = "windows")]
pub fn measure_text_edit_control_styled(
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
) -> (i32, i32) {
    measure_text_internal(text, font_px, bold, italic, max_width, true)
}

#[cfg(not(target_os = "windows"))]
pub fn measure_text(text: &str, font_px: i32, _bold: bool, _max_width: Option<i32>) -> (i32, i32) {
    let lines = text.lines().count().max(1) as i32;
    let max_chars = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as i32;
    ((max_chars * font_px * 6 / 10).max(1), lines * font_px)
}

#[cfg(not(target_os = "windows"))]
pub fn measure_text_edit_control_styled(
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
) -> (i32, i32) {
    let (mut w, mut h) = measure_text(text, font_px, bold, max_width);
    if italic {
        w = w.saturating_add((font_px / 5).max(3));
    }
    let lh = measure_font_line_height_styled(font_px, bold, italic);
    if text.ends_with('\n') {
        h = h.saturating_add(lh);
    }
    (w, h.max(lh))
}

#[cfg(target_os = "windows")]
fn rasterize_alpha_mask(
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
    centered_in: Option<(i32, i32)>,
    edit_control: bool,
) -> Option<(i32, i32, Vec<u8>)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
        DIB_RGB_COLORS, DT_CENTER, DT_EDITCONTROL, DT_LEFT, DT_NOCLIP, DT_NOPREFIX, DT_SINGLELINE,
        DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FF_DONTCARE, FW_BOLD,
        FW_NORMAL, GdiFlush, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
        TRANSPARENT,
    };

    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    let norm_max_w = max_width.map(|w| w.max(1));
    let (box_w, box_h) = if let Some((cw, ch)) = centered_in {
        (cw.max(4), ch.max(4))
    } else {
        let (mw, mh) =
            measure_text_internal(text, clamped_px, bold, italic, norm_max_w, edit_control);
        // Reserve right/bottom margin so anti-aliased & italic glyph overhang never clips.
        let right_pad = if italic { (clamped_px / 4).max(8) } else { 6 };
        (mw + right_pad, mh + 4)
    };

    let buf_w = box_w.clamp(1, 4096);
    let buf_h = box_h.clamp(1, 4096);
    let draw_right = if centered_in.is_some() {
        buf_w
    } else if let Some(limit) = norm_max_w {
        limit.clamp(1, 4096)
    } else {
        buf_w
    };

    let wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let weight = if bold { FW_BOLD } else { FW_NORMAL } as i32;

    // SAFETY: Standard Win32 GDI off-screen 32bpp DIB section lifecycle. Every created GDI object
    // is selected out and freed before returning.
    unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() {
            return None;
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
            return None;
        }

        let Some(pixel_count) = (buf_w as usize).checked_mul(buf_h as usize) else {
            DeleteObject(hbmp as _);
            DeleteDC(hdc);
            return None;
        };
        let Some(byte_len) = pixel_count.checked_mul(4) else {
            DeleteObject(hbmp as _);
            DeleteDC(hdc);
            return None;
        };
        let old_bmp = SelectObject(hdc, hbmp as _);
        std::ptr::write_bytes(bits as *mut u8, 0, byte_len);

        let hfont = CreateFontW(
            -clamped_px,
            0,
            0,
            0,
            weight,
            u32::from(italic),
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
            right: draw_right,
            bottom: buf_h,
        };
        let flags = if centered_in.is_some() {
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
        } else if norm_max_w.is_some() {
            let mut f = DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_NOCLIP;
            if edit_control {
                f |= DT_EDITCONTROL;
            }
            f
        } else {
            DT_LEFT | DT_NOPREFIX
        };

        DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rect, flags);
        GdiFlush();

        let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
        let mut alpha = Vec::with_capacity(pixel_count);
        for px in src.as_chunks::<4>().0 {
            // White-on-black GDI output: max(B, G, R) gives anti-aliased glyph coverage.
            alpha.push(px[0].max(px[1]).max(px[2]));
        }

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

        Some((buf_w, buf_h, alpha))
    }
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn draw_text_onto_pixmap_internal(
    pixmap: &mut Pixmap,
    text: &str,
    dst_x: i32,
    dst_y: i32,
    font_px: i32,
    bold: bool,
    italic: bool,
    color: TextColor,
    outline: Option<(TextColor, i32)>,
    max_width: Option<i32>,
    centered_in: Option<(i32, i32)>,
    edit_control: bool,
) {
    if text.is_empty() || color.a == 0 {
        return;
    }

    let key = TextMaskCacheKey {
        text: text.to_string(),
        font_px: font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX),
        bold,
        italic,
        max_width: max_width.map(|w| w.max(1)),
        centered_in: centered_in.map(|(w, h)| (w.max(4), h.max(4))),
        edit_control,
    };

    let hit = TEXT_MASK_CACHE.try_with(|cache_cell| {
        let mut cache = cache_cell.borrow_mut();
        if let Some((w, h, alpha)) = cache.get(&key) {
            if let Some((oc, r)) = outline {
                composite_dilated_outline_onto_pixmap(pixmap, alpha, w, h, dst_x, dst_y, r, oc);
            }
            composite_coverage_onto_pixmap(pixmap, alpha, w, h, dst_x, dst_y, color);
            true
        } else {
            false
        }
    });
    if matches!(hit, Ok(true)) {
        return;
    }

    let Some((buf_w, buf_h, alpha)) = rasterize_alpha_mask(
        text,
        font_px,
        bold,
        italic,
        max_width,
        centered_in,
        edit_control,
    ) else {
        return;
    };
    if let Some((oc, r)) = outline {
        composite_dilated_outline_onto_pixmap(pixmap, &alpha, buf_w, buf_h, dst_x, dst_y, r, oc);
    }
    composite_coverage_onto_pixmap(pixmap, &alpha, buf_w, buf_h, dst_x, dst_y, color);

    if (buf_w as usize).saturating_mul(buf_h as usize) <= MAX_SINGLE_MASK_PIXELS {
        let _ = TEXT_MASK_CACHE.try_with(|cache_cell| {
            cache_cell.borrow_mut().insert(key, buf_w, buf_h, alpha);
        });
    }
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
    draw_text_onto_pixmap_internal(
        pixmap,
        text,
        dst_x,
        dst_y,
        font_px,
        bold,
        false,
        color,
        None,
        max_width,
        centered_in,
        false,
    );
}

/// Renders anti-aliased text with explicit `bold` and `italic` styling (used by sub-bar `B`/`I`/`A` buttons).
#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
pub fn draw_text_onto_pixmap_styled(
    pixmap: &mut Pixmap,
    text: &str,
    dst_x: i32,
    dst_y: i32,
    font_px: i32,
    bold: bool,
    italic: bool,
    color: TextColor,
    outline: Option<(TextColor, i32)>,
    max_width: Option<i32>,
    centered_in: Option<(i32, i32)>,
) {
    draw_text_onto_pixmap_internal(
        pixmap,
        text,
        dst_x,
        dst_y,
        font_px,
        bold,
        italic,
        color,
        outline,
        max_width,
        centered_in,
        false,
    );
}

/// Renders multiline annotation text with `DT_EDITCONTROL | DT_WORDBREAK` so line breaks match
/// the live Win32 `EDIT` control identically after commit.
#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
pub fn draw_edit_text_onto_pixmap_styled(
    pixmap: &mut Pixmap,
    text: &str,
    dst_x: i32,
    dst_y: i32,
    font_px: i32,
    bold: bool,
    italic: bool,
    color: TextColor,
    outline: Option<(TextColor, i32)>,
    max_width: Option<i32>,
) {
    draw_text_onto_pixmap_internal(
        pixmap, text, dst_x, dst_y, font_px, bold, italic, color, outline, max_width, None, true,
    );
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

#[cfg(not(target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
pub fn draw_text_onto_pixmap_styled(
    _pixmap: &mut Pixmap,
    _text: &str,
    _dst_x: i32,
    _dst_y: i32,
    _font_px: i32,
    _bold: bool,
    _italic: bool,
    _color: TextColor,
    _outline: Option<(TextColor, i32)>,
    _max_width: Option<i32>,
    _centered_in: Option<(i32, i32)>,
) {
}

#[cfg(not(target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
pub fn draw_edit_text_onto_pixmap_styled(
    _pixmap: &mut Pixmap,
    _text: &str,
    _dst_x: i32,
    _dst_y: i32,
    _font_px: i32,
    _bold: bool,
    _italic: bool,
    _color: TextColor,
    _outline: Option<(TextColor, i32)>,
    _max_width: Option<i32>,
) {
}

/// Builds a dilated circular halo mask from `alpha_mask` and composites it once so outlined text
/// stays razor legible on busy backgrounds with zero double-alpha-darkening seams.
#[allow(clippy::too_many_arguments)]
fn composite_dilated_outline_onto_pixmap(
    pixmap: &mut Pixmap,
    alpha_mask: &[u8],
    src_w: i32,
    src_h: i32,
    dst_x: i32,
    dst_y: i32,
    radius: i32,
    color: TextColor,
) {
    let r = radius.clamp(1, 3);
    if src_w <= 0 || src_h <= 0 || color.a == 0 {
        return;
    }
    let out_w = src_w.saturating_add(r * 2);
    let out_h = src_h.saturating_add(r * 2);
    let Some(pixel_count) = (out_w as usize).checked_mul(out_h as usize) else {
        return;
    };
    let mut dilated = vec![0u8; pixel_count];
    let r_sq = r * r;
    for sy in 0..src_h {
        let s_row = (sy * src_w) as usize;
        for sx in 0..src_w {
            let cov = alpha_mask[s_row + sx as usize];
            if cov == 0 {
                continue;
            }
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx * dx + dy * dy > r_sq + r.min(1) {
                        continue;
                    }
                    let ox = (sx + r + dx) as usize;
                    let oy = (sy + r + dy) as usize;
                    let d_idx = oy * (out_w as usize) + ox;
                    if cov > dilated[d_idx] {
                        dilated[d_idx] = cov;
                    }
                }
            }
        }
    }
    composite_coverage_onto_pixmap(pixmap, &dilated, out_w, out_h, dst_x - r, dst_y - r, color);
}

/// Composites a single-channel alpha coverage mask onto a premultiplied-RGBA `tiny_skia::Pixmap`
/// using standard Porter-Duff SrcOver blending.
fn composite_coverage_onto_pixmap(
    pixmap: &mut Pixmap,
    alpha_mask: &[u8],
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
            let cov = u32::from(alpha_mask[src_row + sx as usize]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_mask_lru_cache_hits_evicts_lru_and_respects_byte_budget() {
        let mut cache = TextAlphaMaskCache::new(3, 100);
        let mk = |t: &str| TextMaskCacheKey {
            text: t.to_string(),
            font_px: 14,
            bold: false,
            italic: false,
            max_width: None,
            centered_in: None,
            edit_control: false,
        };

        cache.insert(mk("a"), 4, 4, vec![10; 16]);
        cache.insert(mk("b"), 4, 4, vec![20; 16]);
        cache.insert(mk("c"), 4, 4, vec![30; 16]);
        assert_eq!(cache.len(), 3);

        // Touch "a" so "b" becomes least recently used.
        assert!(cache.get(&mk("a")).is_some());
        cache.insert(mk("d"), 4, 4, vec![40; 16]);
        assert_eq!(cache.len(), 3);
        assert!(cache.get(&mk("b")).is_none());
        assert!(cache.get(&mk("a")).is_some());
        assert!(cache.get(&mk("c")).is_some());
        assert!(cache.get(&mk("d")).is_some());

        // Oversized entry exceeding budget is ignored; large fitting entry evicts only LRU entries needed.
        cache.insert(mk("too_big"), 20, 10, vec![1; 200]);
        assert_eq!(cache.len(), 3);
        cache.insert(mk("big"), 8, 10, vec![55; 80]);
        // Budget is 100 bytes: 80 + 16 (most recently used "d") = 96 <= 100, while "a" and "c" are evicted.
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes <= 100);
        assert!(cache.get(&mk("big")).is_some());
        assert!(cache.get(&mk("d")).is_some());
        assert!(cache.get(&mk("a")).is_none());
        assert!(cache.get(&mk("c")).is_none());
    }

    #[test]
    fn edit_control_measurement_grows_monotonically_with_font_size_and_trailing_newline() {
        let sample = "这是一段用于测试滚轮缩放与自动换行的中英文混排标注文本 2026";
        let mut prev_h = 0;
        for fpx in (14..=72).step_by(2) {
            let (tw, th) = measure_text_edit_control_styled(sample, fpx, false, false, Some(260));
            assert!(tw > 0);
            assert!(
                th >= prev_h,
                "height should not decrease while zooming up: fpx={fpx}, prev_h={prev_h}, th={th}"
            );
            prev_h = th;
        }
        let lh = measure_font_line_height_styled(24, false, false);
        assert!(lh >= 24);
        let (_, h_single) = measure_text_edit_control_styled("abc", 24, false, false, Some(260));
        let (_, h_trailing) =
            measure_text_edit_control_styled("abc\n", 24, false, false, Some(260));
        assert!(h_trailing >= h_single + lh - 2);
    }
}
