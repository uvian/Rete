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
#[cfg(target_os = "windows")]
const MAX_FONT_POOL_ENTRIES: usize = 24;

/// Rendering quality hint modeled on Snow Shot's `Transform` vs `Exact` pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintQuality {
    /// Full-resolution GDI rasterization + exact cached outline dilation.
    Exact,
    /// Fast O(1) bilinear mask scaling from an existing cached base glyph mask (zero GDI churn).
    Transform,
}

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
    dilated: HashMap<(TextMaskCacheKey, i32), CachedAlphaMask>,
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    clock: u64,
    #[cfg(test)]
    dilated_hits: u64,
    #[cfg(test)]
    dilated_misses: u64,
}

impl TextAlphaMaskCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_entries.min(128)),
            dilated: HashMap::with_capacity(max_entries.min(64)),
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            total_bytes: 0,
            clock: 0,
            #[cfg(test)]
            dilated_hits: 0,
            #[cfg(test)]
            dilated_misses: 0,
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

    fn evict_one_oldest(&mut self) -> bool {
        let oldest_base = self
            .entries
            .iter()
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, v)| (v.last_used, k.clone()));
        let oldest_dilated = self
            .dilated
            .iter()
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, v)| (v.last_used, k.clone()));
        match (oldest_base, oldest_dilated) {
            (Some((bt, bk)), Some((dt, dk))) => {
                if bt <= dt {
                    if let Some(removed) = self.entries.remove(&bk) {
                        self.total_bytes = self.total_bytes.saturating_sub(removed.alpha.len());
                        return true;
                    }
                } else if let Some(removed) = self.dilated.remove(&dk) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.alpha.len());
                    return true;
                }
                false
            }
            (Some((_, bk)), None) => {
                if let Some(removed) = self.entries.remove(&bk) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.alpha.len());
                    true
                } else {
                    false
                }
            }
            (None, Some((_, dk))) => {
                if let Some(removed) = self.dilated.remove(&dk) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.alpha.len());
                    true
                } else {
                    false
                }
            }
            (None, None) => false,
        }
    }

    fn insert(&mut self, key: TextMaskCacheKey, width: i32, height: i32, alpha: Vec<u8>) {
        let byte_len = alpha.len();
        if byte_len > self.max_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.alpha.len());
        }
        while self.entries.len() >= self.max_entries && !self.entries.is_empty() {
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
        while self.total_bytes.saturating_add(byte_len) > self.max_bytes {
            if !self.evict_one_oldest() {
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

    fn insert_dilated(
        &mut self,
        key: TextMaskCacheKey,
        radius: i32,
        width: i32,
        height: i32,
        alpha: Vec<u8>,
    ) {
        let r = radius.clamp(1, 3);
        let byte_len = alpha.len();
        if byte_len > self.max_bytes {
            return;
        }
        let dkey = (key, r);
        if let Some(prev) = self.dilated.remove(&dkey) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.alpha.len());
        }
        while self.dilated.len() >= self.max_entries && !self.dilated.is_empty() {
            let lru_key = self
                .dilated
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = lru_key
                && let Some(removed) = self.dilated.remove(&k)
            {
                self.total_bytes = self.total_bytes.saturating_sub(removed.alpha.len());
            } else {
                break;
            }
        }
        while self.total_bytes.saturating_add(byte_len) > self.max_bytes {
            if !self.evict_one_oldest() {
                break;
            }
        }
        let tick = self.next_tick();
        self.total_bytes = self.total_bytes.saturating_add(byte_len);
        self.dilated.insert(
            dkey,
            CachedAlphaMask {
                width,
                height,
                alpha,
                last_used: tick,
            },
        );
    }

    fn get_or_build_dilated(
        &mut self,
        key: &TextMaskCacheKey,
        radius: i32,
    ) -> Option<(i32, i32, &[u8])> {
        let r = radius.clamp(1, 3);
        let dkey = (key.clone(), r);
        if self.dilated.contains_key(&dkey) {
            let tick = self.next_tick();
            if let Some(entry) = self.dilated.get_mut(&dkey) {
                entry.last_used = tick;
            }
            #[cfg(test)]
            {
                self.dilated_hits += 1;
            }
            return self
                .dilated
                .get(&dkey)
                .map(|e| (e.width, e.height, e.alpha.as_slice()));
        }
        let (bw, bh, built) = {
            let base = self.entries.get(key)?;
            build_dilated_alpha_mask(&base.alpha, base.width, base.height, r)?
        };
        #[cfg(test)]
        {
            self.dilated_misses += 1;
        }
        if (bw as usize).saturating_mul(bh as usize) > MAX_SINGLE_MASK_PIXELS
            || built.len() > self.max_bytes
        {
            return None;
        }
        self.insert_dilated(key.clone(), r, bw, bh, built);
        self.dilated
            .get(&dkey)
            .map(|e| (e.width, e.height, e.alpha.as_slice()))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn dilated_len(&self) -> usize {
        self.dilated.len()
    }

    #[cfg(test)]
    fn dilated_stats(&self) -> (u64, u64) {
        (self.dilated_hits, self.dilated_misses)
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

#[cfg(target_os = "windows")]
struct GdiResourcePool {
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    fonts: HashMap<(i32, bool, bool), (windows_sys::Win32::Graphics::Gdi::HFONT, u64)>,
    clock: u64,
}

#[cfg(target_os = "windows")]
impl GdiResourcePool {
    fn new() -> Self {
        Self {
            hdc: std::ptr::null_mut(),
            fonts: HashMap::with_capacity(MAX_FONT_POOL_ENTRIES),
            clock: 0,
        }
    }

    fn with_dc_and_font<R>(
        &mut self,
        font_px: i32,
        bold: bool,
        italic: bool,
        f: impl FnOnce(
            windows_sys::Win32::Graphics::Gdi::HDC,
            windows_sys::Win32::Graphics::Gdi::HFONT,
        ) -> R,
    ) -> Option<R> {
        use windows_sys::Win32::Graphics::Gdi::{
            ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW,
            DEFAULT_CHARSET, DEFAULT_PITCH, DeleteObject, FF_DONTCARE, FW_BOLD, FW_NORMAL,
            OUT_DEFAULT_PRECIS, SelectObject,
        };

        let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        // SAFETY: Thread-local memory DC and HFONT LRU pool; every selected HFONT is restored
        // immediately after `f` returns, and all handles are destroyed on eviction or Drop.
        unsafe {
            if self.hdc.is_null() {
                self.hdc = CreateCompatibleDC(std::ptr::null_mut());
                if self.hdc.is_null() {
                    return None;
                }
            }
            let key = (clamped_px, bold, italic);
            self.clock = self.clock.wrapping_add(1);
            let tick = self.clock;
            let hfont = if let Some((existing, used)) = self.fonts.get_mut(&key) {
                *used = tick;
                *existing
            } else {
                while self.fonts.len() >= MAX_FONT_POOL_ENTRIES && !self.fonts.is_empty() {
                    let lru_key = self
                        .fonts
                        .iter()
                        .min_by_key(|(_, (_, u))| *u)
                        .map(|(&k, _)| k);
                    if let Some(k) = lru_key
                        && let Some((evicted, _)) = self.fonts.remove(&k)
                        && !evicted.is_null()
                    {
                        DeleteObject(evicted as _);
                    } else {
                        break;
                    }
                }
                let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
                let weight = if bold { FW_BOLD } else { FW_NORMAL } as i32;
                let created = CreateFontW(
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
                if created.is_null() {
                    return None;
                }
                self.fonts.insert(key, (created, tick));
                created
            };

            let old_font = SelectObject(self.hdc, hfont as _);
            let out = f(self.hdc, hfont);
            if !old_font.is_null() && old_font as isize != -1 {
                SelectObject(self.hdc, old_font);
            }
            Some(out)
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for GdiResourcePool {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject};
        // SAFETY: No pooled HFONT remains selected in `self.hdc` outside `with_dc_and_font`.
        unsafe {
            for (_, (hfont, _)) in self.fonts.drain() {
                if !hfont.is_null() {
                    DeleteObject(hfont as _);
                }
            }
            if !self.hdc.is_null() {
                DeleteDC(self.hdc);
                self.hdc = std::ptr::null_mut();
            }
        }
    }
}

thread_local! {
    static TEXT_MASK_CACHE: RefCell<TextAlphaMaskCache> = RefCell::new(
        TextAlphaMaskCache::new(MAX_MASK_CACHE_ENTRIES, MAX_MASK_CACHE_BYTES)
    );
    static TEXT_MEASURE_CACHE: RefCell<TextMeasureCache> = RefCell::new(TextMeasureCache::new());
    #[cfg(target_os = "windows")]
    static GDI_RESOURCE_POOL: RefCell<GdiResourcePool> = RefCell::new(GdiResourcePool::new());
}

/// Returns the exact single-line pixel pitch (`tmHeight`) for `Microsoft YaHei UI` at `font_px`,
/// matching Win32 multiline `EDIT` control line spacing and cached per `(font_px, bold, italic)`.
#[cfg(target_os = "windows")]
pub fn measure_font_line_height_styled(font_px: i32, bold: bool, italic: bool) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{GetTextMetricsW, TEXTMETRICW};

    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    if let Ok(Some(cached)) = TEXT_MEASURE_CACHE.try_with(|c| {
        c.borrow()
            .line_heights
            .get(&(clamped_px, bold, italic))
            .copied()
    }) {
        return cached;
    }

    let line_h = GDI_RESOURCE_POOL
        .try_with(|pool| {
            pool.borrow_mut()
                .with_dc_and_font(clamped_px, bold, italic, |hdc, _hfont| unsafe {
                    let mut tm: TEXTMETRICW = std::mem::zeroed();
                    let ok = GetTextMetricsW(hdc, &mut tm);
                    if ok != 0 && tm.tmHeight > 0 {
                        tm.tmHeight.max(clamped_px.max(12))
                    } else {
                        ((clamped_px as f32) * 1.35).round() as i32
                    }
                })
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| ((clamped_px as f32) * 1.35).round() as i32);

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

/// Measures cumulative horizontal pixel widths for every UTF-8 character in a single line
/// (without `\n`) using a single GDI `GetTextExtentExPointW` call backed by `GdiResourcePool`.
///
/// Each returned element is `(utf8_char_end_byte, cumulative_x_px)` relative to the start of `line`.
/// Non-BMP characters (e.g., emoji surrogate pairs) are mapped accurately to their full UTF-8 end
/// byte offset and complete glyph cumulative width.
#[cfg(target_os = "windows")]
pub fn measure_line_char_offsets_styled(
    line: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
) -> Vec<(usize, i32)> {
    use windows_sys::Win32::Foundation::SIZE;
    use windows_sys::Win32::Graphics::Gdi::GetTextExtentExPointW;

    if line.is_empty() {
        return Vec::new();
    }

    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    let wide: Vec<u16> = line.encode_utf16().collect();
    let Ok(wide_len_i32) = i32::try_from(wide.len()) else {
        return Vec::new();
    };

    let measured = GDI_RESOURCE_POOL
        .try_with(|pool| {
            pool.borrow_mut()
                .with_dc_and_font(clamped_px, bold, italic, |hdc, _hfont| {
                    let mut dx = vec![0i32; wide.len()];
                    let mut size = SIZE { cx: 0, cy: 0 };
                    // SAFETY: `wide` and `dx` share exact length `wide_len_i32`; passing `lpnFit = null`
                    // instructs `GetTextExtentExPointW` to populate cumulative extents for every UTF-16 unit.
                    let ok = unsafe {
                        GetTextExtentExPointW(
                            hdc,
                            wide.as_ptr(),
                            wide_len_i32,
                            0,
                            std::ptr::null_mut(),
                            dx.as_mut_ptr(),
                            &mut size,
                        )
                    };
                    (ok != 0).then_some(dx)
                })
        })
        .ok()
        .flatten()
        .flatten();

    let mut out = Vec::with_capacity(line.chars().count());
    let mut u16_end = 0usize;
    let mut fallback_x = 0i32;
    for (byte_idx, ch) in line.char_indices() {
        u16_end += ch.len_utf16();
        let cum_x = if let Some(ref dx) = measured
            && let Some(&x) = u16_end.checked_sub(1).and_then(|i| dx.get(i))
        {
            x.max(fallback_x)
        } else {
            let est = if ch.is_ascii() {
                (clamped_px * 6 / 10).max(1)
            } else {
                clamped_px
            };
            fallback_x.saturating_add(est)
        };
        fallback_x = cum_x;
        out.push((byte_idx + ch.len_utf8(), cum_x));
    }
    out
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
        DT_CALCRECT, DT_EDITCONTROL, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK, DrawTextW,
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

    let (mut w, mut h) = GDI_RESOURCE_POOL
        .try_with(|pool| {
            pool.borrow_mut()
                .with_dc_and_font(clamped_px, bold, italic, |hdc, _hfont| unsafe {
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
                    (
                        (rect.right - rect.left).max(1),
                        (rect.bottom - rect.top).max(clamped_px.max(12)),
                    )
                })
        })
        .ok()
        .flatten()
        .unwrap_or((text.chars().count() as i32 * clamped_px / 2, clamped_px));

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
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DT_CENTER,
        DT_EDITCONTROL, DT_LEFT, DT_NOCLIP, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
        DeleteObject, DrawTextW, GdiFlush, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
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

    GDI_RESOURCE_POOL
        .try_with(|pool| {
            pool.borrow_mut().with_dc_and_font(
                clamped_px,
                bold,
                italic,
                |hdc, _hfont| unsafe {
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
                        return None;
                    }

                    let Some(pixel_count) = (buf_w as usize).checked_mul(buf_h as usize) else {
                        DeleteObject(hbmp as _);
                        return None;
                    };
                    let Some(byte_len) = pixel_count.checked_mul(4) else {
                        DeleteObject(hbmp as _);
                        return None;
                    };
                    let old_bmp = SelectObject(hdc, hbmp as _);
                    std::ptr::write_bytes(bits as *mut u8, 0, byte_len);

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

                    if !old_bmp.is_null() && old_bmp as isize != -1 {
                        SelectObject(hdc, old_bmp);
                    }
                    DeleteObject(hbmp as _);

                    Some((buf_w, buf_h, alpha))
                },
            )
        })
        .ok()
        .flatten()
        .flatten()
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
        if !cache.entries.contains_key(&key) {
            return false;
        }
        if let Some((oc, r)) = outline {
            let cr = r.clamp(1, 3);
            if let Some((dw, dh, d_alpha)) = cache.get_or_build_dilated(&key, cr) {
                composite_coverage_onto_pixmap(pixmap, d_alpha, dw, dh, dst_x - cr, dst_y - cr, oc);
            } else if let Some((bw, bh, b_alpha)) = cache.get(&key) {
                composite_dilated_outline_onto_pixmap(
                    pixmap, b_alpha, bw, bh, dst_x, dst_y, cr, oc,
                );
            }
        }
        if let Some((w, h, alpha)) = cache.get(&key) {
            composite_coverage_onto_pixmap(pixmap, alpha, w, h, dst_x, dst_y, color);
        }
        true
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
    let fits = (buf_w as usize).saturating_mul(buf_h as usize) <= MAX_SINGLE_MASK_PIXELS;
    if fits {
        let _ = TEXT_MASK_CACHE.try_with(|cache_cell| {
            let mut cache = cache_cell.borrow_mut();
            cache.insert(key.clone(), buf_w, buf_h, alpha);
            if let Some((oc, r)) = outline {
                let cr = r.clamp(1, 3);
                if let Some((dw, dh, d_alpha)) = cache.get_or_build_dilated(&key, cr) {
                    composite_coverage_onto_pixmap(
                        pixmap,
                        d_alpha,
                        dw,
                        dh,
                        dst_x - cr,
                        dst_y - cr,
                        oc,
                    );
                } else if let Some((bw, bh, b_alpha)) = cache.get(&key) {
                    composite_dilated_outline_onto_pixmap(
                        pixmap, b_alpha, bw, bh, dst_x, dst_y, cr, oc,
                    );
                }
            }
            if let Some((bw, bh, b_alpha)) = cache.get(&key) {
                composite_coverage_onto_pixmap(pixmap, b_alpha, bw, bh, dst_x, dst_y, color);
            }
        });
    } else {
        if let Some((oc, r)) = outline {
            composite_dilated_outline_onto_pixmap(
                pixmap, &alpha, buf_w, buf_h, dst_x, dst_y, r, oc,
            );
        }
        composite_coverage_onto_pixmap(pixmap, &alpha, buf_w, buf_h, dst_x, dst_y, color);
    }
}

/// Snow Shot `Transform` fast-path: scales an already-cached base glyph mask (and its cached
/// dilated outline halo, if any) using fixed-point bilinear interpolation with ZERO GDI
/// rasterization and ZERO outline re-dilation during interactive corner dragging.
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
    if text.is_empty() || color.a == 0 {
        return;
    }
    let orig_px = orig_font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    let target_px = target_font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    if target_px == orig_px {
        draw_edit_text_onto_pixmap_styled(
            pixmap,
            text,
            dst_x,
            dst_y,
            orig_px,
            bold,
            italic,
            color,
            outline,
            orig_max_width,
        );
        return;
    }
    let scale = (target_px as f32) / (orig_px as f32);
    let key = TextMaskCacheKey {
        text: text.to_string(),
        font_px: orig_px,
        bold,
        italic,
        max_width: orig_max_width.map(|w| w.max(1)),
        centered_in: None,
        edit_control: true,
    };

    let ensured = TEXT_MASK_CACHE
        .try_with(|c| c.borrow().entries.contains_key(&key))
        .unwrap_or(false);
    if !ensured {
        if let Some((bw, bh, alpha)) =
            rasterize_alpha_mask(text, orig_px, bold, italic, orig_max_width, None, true)
        {
            if (bw as usize).saturating_mul(bh as usize) <= MAX_SINGLE_MASK_PIXELS {
                let _ = TEXT_MASK_CACHE.try_with(|c| {
                    c.borrow_mut().insert(key.clone(), bw, bh, alpha);
                });
            } else {
                let dw = ((bw as f32) * scale).round().max(1.0) as i32;
                let dh = ((bh as f32) * scale).round().max(1.0) as i32;
                composite_scaled_coverage_onto_pixmap(
                    pixmap, &alpha, bw, bh, dst_x, dst_y, dw, dh, color,
                );
                return;
            }
        } else {
            return;
        }
    }

    let _ = TEXT_MASK_CACHE.try_with(|cache_cell| {
        let mut cache = cache_cell.borrow_mut();
        if let Some((oc, r)) = outline {
            let cr = r.clamp(1, 3);
            if let Some((ow, oh, d_alpha)) = cache.get_or_build_dilated(&key, cr) {
                let dw = ((ow as f32) * scale).round().max(1.0) as i32;
                let dh = ((oh as f32) * scale).round().max(1.0) as i32;
                let pad = (cr as f32 * scale).round() as i32;
                composite_scaled_coverage_onto_pixmap(
                    pixmap,
                    d_alpha,
                    ow,
                    oh,
                    dst_x - pad,
                    dst_y - pad,
                    dw,
                    dh,
                    oc,
                );
            }
        }
        if let Some((bw, bh, alpha)) = cache.get(&key) {
            let dw = ((bw as f32) * scale).round().max(1.0) as i32;
            let dh = ((bh as f32) * scale).round().max(1.0) as i32;
            composite_scaled_coverage_onto_pixmap(
                pixmap, alpha, bw, bh, dst_x, dst_y, dw, dh, color,
            );
        }
    });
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

fn build_dilated_alpha_mask(
    alpha_mask: &[u8],
    src_w: i32,
    src_h: i32,
    radius: i32,
) -> Option<(i32, i32, Vec<u8>)> {
    let r = radius.clamp(1, 3);
    if src_w <= 0 || src_h <= 0 {
        return None;
    }
    let out_w = src_w.saturating_add(r * 2);
    let out_h = src_h.saturating_add(r * 2);
    let pixel_count = (out_w as usize).checked_mul(out_h as usize)?;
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
    Some((out_w, out_h, dilated))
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
    if color.a == 0 {
        return;
    }
    let Some((out_w, out_h, dilated)) = build_dilated_alpha_mask(alpha_mask, src_w, src_h, r)
    else {
        return;
    };
    composite_coverage_onto_pixmap(pixmap, &dilated, out_w, out_h, dst_x - r, dst_y - r, color);
}

/// Scales a single-channel alpha mask into `(dst_x, dst_y, dst_w, dst_h)` using fast fixed-point
/// bilinear sampling and Porter-Duff SrcOver blending.
#[allow(clippy::too_many_arguments)]
fn composite_scaled_coverage_onto_pixmap(
    pixmap: &mut Pixmap,
    alpha_mask: &[u8],
    src_w: i32,
    src_h: i32,
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
    color: TextColor,
) {
    if src_w <= 0 || src_h <= 0 || dst_w <= 0 || dst_h <= 0 || color.a == 0 {
        return;
    }
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let min_x = 0.max(-dst_x);
    let min_y = 0.max(-dst_y);
    let max_x = dst_w.min(pw - dst_x);
    let max_y = dst_h.min(ph - dst_y);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let dst = pixmap.data_mut();
    let ca = u32::from(color.a);
    let cr = u32::from(color.r);
    let cg = u32::from(color.g);
    let cb = u32::from(color.b);
    let sw_u = src_w as usize;
    let max_sx = src_w - 1;
    let max_sy = src_h - 1;
    let step_x_fp = ((src_w as i64) << 8) / (dst_w as i64);
    let step_y_fp = ((src_h as i64) << 8) / (dst_h as i64);

    for dy in min_y..max_y {
        let sy_fp = (dy as i64 * step_y_fp + (step_y_fp >> 1) - 128).max(0);
        let y0 = ((sy_fp >> 8) as i32).clamp(0, max_sy);
        let y1 = (y0 + 1).min(max_sy);
        let fy = (sy_fp & 0xFF) as u32;
        let inv_fy = 256 - fy;
        let row0 = (y0 as usize) * sw_u;
        let row1 = (y1 as usize) * sw_u;
        let dst_row = ((dst_y + dy) * pw) as usize;

        for dx in min_x..max_x {
            let sx_fp = (dx as i64 * step_x_fp + (step_x_fp >> 1) - 128).max(0);
            let x0 = ((sx_fp >> 8) as i32).clamp(0, max_sx);
            let x1 = (x0 + 1).min(max_sx);
            let fx = (sx_fp & 0xFF) as u32;
            let inv_fx = 256 - fx;

            let a00 = u32::from(alpha_mask[row0 + x0 as usize]);
            let a10 = u32::from(alpha_mask[row0 + x1 as usize]);
            let a01 = u32::from(alpha_mask[row1 + x0 as usize]);
            let a11 = u32::from(alpha_mask[row1 + x1 as usize]);
            let top = a00 * inv_fx + a10 * fx;
            let bot = a01 * inv_fx + a11 * fx;
            let cov = (top * inv_fy + bot * fy + 32768) >> 16;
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

            let d_idx = (dst_row + (dst_x + dx) as usize) * 4;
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
    fn dilated_outline_mask_cache_hits_and_evicts_within_budget() {
        let mut cache = TextAlphaMaskCache::new(4, 256);
        let key = TextMaskCacheKey {
            text: "描边".to_string(),
            font_px: 20,
            bold: false,
            italic: false,
            max_width: Some(120),
            centered_in: None,
            edit_control: true,
        };
        let mut base = vec![0u8; 4 * 4];
        base[5] = 255;
        base[10] = 180;
        cache.insert(key.clone(), 4, 4, base);

        // First call computes dilated mask (miss=1, hit=0), second call reuses cache (miss=1, hit=1).
        let first_len = {
            let (dw, dh, mask) = cache.get_or_build_dilated(&key, 1).expect("dilated mask");
            assert_eq!((dw, dh), (6, 6));
            // Halo expands around (1,1) -> shifted to (2,2) in 6×6 dilated mask.
            assert_eq!(mask[2 * 6 + 2], 255);
            assert_eq!(mask[2 * 6 + 1], 255);
            mask.len()
        };
        assert_eq!(first_len, 36);
        assert_eq!(cache.dilated_len(), 1);
        assert_eq!(cache.dilated_stats(), (0, 1));

        let _ = cache.get_or_build_dilated(&key, 1).expect("cached hit");
        assert_eq!(cache.dilated_stats(), (1, 1));

        // Different radius creates a distinct cache entry; total bytes stay within budget.
        let _ = cache.get_or_build_dilated(&key, 2).expect("radius 2 mask");
        assert_eq!(cache.dilated_len(), 2);
        assert_eq!(cache.dilated_stats(), (1, 2));
        assert!(cache.total_bytes <= 256);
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
