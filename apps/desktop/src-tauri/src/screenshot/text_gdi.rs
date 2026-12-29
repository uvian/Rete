//! Public text measurement & `tiny_skia::Pixmap` rendering facade for the native screenshot
//! pipeline.
//!
//! Session 15C: On Windows, all measurement, character hit-testing, and `Pixmap` rasterization
//! delegate directly to [`super::text_dwrite`] (DirectWrite + Direct2D 1.1 with shared
//! `draw_text_layout_with_outline_d2d` and a bounded 16 MB premultiplied RGBA8 LRU cache).
//! All legacy Win32 GDI font/DC pools (`CreateFontW`, `DrawTextW`, `GetTextExtentExPointW`,
//! `GetTextMetricsW`, `GdiResourcePool`) and CPU alpha-dilation loops have been retired.

use tiny_skia::Pixmap;

/// Rendering quality hint modeled on Snow Shot's `Transform` vs `Exact` pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintQuality {
    /// Full-resolution DirectWrite/Direct2D rasterization + unified outline halo.
    Exact,
    /// Fast cached preview scaling during interactive `TextCorner` drags (CPU fallback path;
    /// live GPU overlay performs pure vector scaling via `dc.SetTransform`).
    Transform,
}

/// Shared physical pixel font-size bounds used consistently across DirectWrite measurement,
/// rasterization, inline canvas editing, and committed `Annotation::Text` rendering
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

/// Returns the exact single-line pixel pitch for `Microsoft YaHei UI` at `font_px`,
/// measured via DirectWrite `GetLineMetrics` and cached per `(font_px, bold, italic)`.
#[cfg(target_os = "windows")]
pub fn measure_font_line_height_styled(font_px: i32, bold: bool, italic: bool) -> i32 {
    super::text_dwrite::dwrite_measure_font_line_height(font_px, bold, italic)
}

#[cfg(not(target_os = "windows"))]
pub fn measure_font_line_height_styled(font_px: i32, _bold: bool, _italic: bool) -> i32 {
    ((font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX) as f32) * 1.35).round() as i32
}

/// Measures cumulative horizontal pixel widths for every UTF-8 character in a single line
/// (without `\n`) using DirectWrite `HitTestTextPosition(..., isTrailingHit = true, ...)`.
///
/// Each returned element is `(utf8_char_end_byte, cumulative_x_px)` relative to the start of `line`.
/// Non-BMP characters (e.g., color emoji surrogate pairs) map accurately to their full UTF-8 end
/// byte offset and complete glyph cumulative width.
#[cfg(target_os = "windows")]
pub fn measure_line_char_offsets_styled(
    line: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
) -> Vec<(usize, i32)> {
    super::text_dwrite::dwrite_measure_line_char_offsets(line, font_px, bold, italic)
}

#[cfg(not(target_os = "windows"))]
pub fn measure_line_char_offsets_styled(
    line: &str,
    font_px: i32,
    _bold: bool,
    _italic: bool,
) -> Vec<(usize, i32)> {
    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    let mut out = Vec::with_capacity(line.chars().count());
    let mut cum_x = 0i32;
    for (byte_idx, ch) in line.char_indices() {
        let step = if ch.is_ascii() {
            (clamped_px * 6 / 10).max(1)
        } else {
            clamped_px
        };
        cum_x = cum_x.saturating_add(step);
        out.push((byte_idx + ch.len_utf8(), cum_x));
    }
    out
}

/// Measures single-line or multi-line text pixel bounds using DirectWrite.
#[cfg(target_os = "windows")]
pub fn measure_text(text: &str, font_px: i32, bold: bool, max_width: Option<i32>) -> (i32, i32) {
    super::text_dwrite::dwrite_measure_text(text, font_px, bold, false, max_width, false)
}

/// Measures multiline annotation text with uniform line spacing and trailing `\n` line height
/// matching both the live canvas editor and committed `Annotation::Text` rendering.
#[cfg(all(test, target_os = "windows"))]
pub fn measure_text_edit_control_styled(
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
) -> (i32, i32) {
    super::text_dwrite::dwrite_measure_text(text, font_px, bold, italic, max_width, true)
}

#[cfg(not(target_os = "windows"))]
pub fn measure_text(text: &str, font_px: i32, _bold: bool, _max_width: Option<i32>) -> (i32, i32) {
    let lines = text.lines().count().max(1) as i32;
    let max_chars = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as i32;
    ((max_chars * font_px * 6 / 10).max(1), lines * font_px)
}

#[cfg(all(test, not(target_os = "windows")))]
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

/// Renders anti-aliased text (including color Emoji) onto `pixmap` at top-left `(dst_x, dst_y)`
/// via the unified DirectWrite + Direct2D offscreen pipeline.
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
    super::text_dwrite::dwrite_draw_text_onto_pixmap_internal(
        pixmap,
        text,
        dst_x,
        dst_y,
        font_px,
        bold,
        false,
        color,
        None,
        false,
        max_width,
        centered_in,
        false,
    );
}

/// Renders multiline annotation text with uniform line spacing and unified Direct2D outline halo
/// so PNG exports match the live GPU overlay 100%.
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
    super::text_dwrite::dwrite_draw_text_onto_pixmap_internal(
        pixmap, text, dst_x, dst_y, font_px, bold, italic, color, outline, false, max_width, None,
        true,
    );
}

/// Fast CPU fallback scaled preview for interactive `TextCorner` drags (reuses the cached
/// Direct2D premultiplied RGBA8 raster; live GPU overlay performs pure vector scaling instead).
#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
pub fn draw_edit_text_scaled_preview_onto_pixmap(
    pixmap: &mut Pixmap,
    text: &str,
    dst_x: i32,
    dst_y: i32,
    orig_font_px: i32,
    target_font_px: i32,
    bold: bool,
    italic: bool,
    color: TextColor,
    outline: Option<(TextColor, i32)>,
    orig_max_width: Option<i32>,
) {
    super::text_dwrite::dwrite_draw_edit_text_scaled_preview_onto_pixmap(
        pixmap,
        text,
        dst_x,
        dst_y,
        orig_font_px,
        target_font_px,
        bold,
        italic,
        color,
        outline,
        orig_max_width,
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

#[cfg(not(target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
pub fn draw_edit_text_scaled_preview_onto_pixmap(
    _pixmap: &mut Pixmap,
    _text: &str,
    _dst_x: i32,
    _dst_y: i32,
    _orig_font_px: i32,
    _target_font_px: i32,
    _bold: bool,
    _italic: bool,
    _color: TextColor,
    _outline: Option<(TextColor, i32)>,
    _orig_max_width: Option<i32>,
) {
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn raster_cache_hits_evicts_lru_and_respects_byte_budget() {
        use crate::screenshot::text_dwrite::{TextRasterCache, TextRasterCacheKey};

        let mut cache = TextRasterCache::new(3, 192);
        let mk = |t: &str| TextRasterCacheKey {
            text: t.to_string(),
            font_px: 14,
            bold: false,
            italic: false,
            color: (15, 23, 42, 255),
            outline: None,
            light_shadow: false,
            max_width: None,
            centered_in: None,
            edit_control: false,
        };

        cache.insert(mk("a"), 4, 4, 0, 0, vec![10; 64]);
        cache.insert(mk("b"), 4, 4, 0, 0, vec![20; 64]);
        cache.insert(mk("c"), 4, 4, 0, 0, vec![30; 64]);
        assert_eq!(cache.len(), 3);

        // Touch "a" so "b" becomes least recently used.
        assert!(cache.get(&mk("a")).is_some());
        cache.insert(mk("d"), 4, 4, 0, 0, vec![40; 64]);
        assert_eq!(cache.len(), 3);
        assert!(cache.get(&mk("b")).is_none());
        assert!(cache.get(&mk("a")).is_some());
        assert!(cache.get(&mk("c")).is_some());
        assert!(cache.get(&mk("d")).is_some());

        // Oversized entry exceeding budget is ignored; fitting entry stays within budget.
        cache.insert(mk("too_big"), 16, 16, 0, 0, vec![1; 1024]);
        assert_eq!(cache.len(), 3);
        assert!(cache.total_bytes <= 192);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn outlined_raster_cache_hits_on_repeated_draws() {
        use crate::screenshot::text_dwrite::{TextRasterCache, TextRasterCacheKey};

        let mut cache = TextRasterCache::new(4, 512);
        let key = TextRasterCacheKey {
            text: "描边".to_string(),
            font_px: 20,
            bold: false,
            italic: false,
            color: (239, 68, 68, 255),
            outline: Some(((255, 255, 255, 240), 1)),
            light_shadow: false,
            max_width: Some(120),
            centered_in: None,
            edit_control: true,
        };
        assert!(cache.get(&key).is_none());
        assert_eq!((cache.hits, cache.misses), (0, 1));
        cache.insert(key.clone(), 8, 8, 2, 2, vec![255; 256]);
        assert!(cache.get(&key).is_some());
        assert_eq!((cache.hits, cache.misses), (1, 1));

        let mut key_r2 = key;
        key_r2.outline = Some(((255, 255, 255, 240), 2));
        cache.insert(key_r2, 8, 8, 2, 2, vec![200; 256]);
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes <= 512);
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

    #[test]
    fn line_char_offsets_are_monotonic_and_respect_utf8_boundaries_including_emoji() {
        let sample = "Hi中文😀!";
        let offsets = measure_line_char_offsets_styled(sample, 22, false, false);
        assert_eq!(offsets.len(), sample.chars().count());
        let mut prev_x = 0;
        let mut prev_b = 0;
        for (end_b, x) in offsets {
            assert!(end_b > prev_b);
            assert!(sample.is_char_boundary(end_b));
            assert!(x >= prev_x);
            prev_b = end_b;
            prev_x = x;
        }
        assert_eq!(prev_b, sample.len());
        assert!(prev_x > 0);
        assert!(measure_line_char_offsets_styled("", 22, false, false).is_empty());
    }
}
