//! Unified DirectWrite + Direct2D 1.1 text layout, measurement, GPU vector drawing, and
//! offscreen PNG/Pixmap rasterization engine for the native screenshot pipeline.
//!
//! Replaces Win32 GDI (`CreateFontW` / `DrawTextW` / `GetTextExtentExPointW` / CPU dilation)
//! with a single source of truth shared between:
//! - Live GPU overlay rendering (`overlay_render_d2d.rs`): pure GPU vector drawing during
//!   inline typing, box dragging, and `TextCorner` scaling (zero CPU `Pixmap` uploads).
//! - Offscreen `tiny_skia::Pixmap` rendering (`text_gdi.rs` facade for PNG export, toolbar
//!   labels, and `scrolling_win.rs`): reuses `GpuContext::new()` (Hardware -> WARP fallback)
//!   and calls the exact same [`draw_text_layout_with_outline_d2d`] helper, backed by a bounded
//!   16 MB premultiplied RGBA8 LRU cache (0 GPU calls on cache hit).

#![cfg(target_os = "windows")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;

use tiny_skia::Pixmap;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2U, D2D_RECT_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_DRAWING_STATE_DESCRIPTION, D2D1_ELLIPSE,
    D2D1_MAP_OPTIONS_READ, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Bitmap1, ID2D1DeviceContext,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::PCWSTR;

use super::gpu_d2d::GpuContext;
use super::text_gdi::{MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX, TextColor};

const DEFAULT_FONT_FAMILY: &str = "Microsoft YaHei UI";
const DEFAULT_LOCALE: &str = "zh-CN";
const UNBOUNDED_LAYOUT_EXTENT: f32 = 16_384.0;
const MAX_MEASURE_CACHE_ENTRIES: usize = 256;
const MAX_FORMAT_CACHE_ENTRIES: usize = 64;
const MAX_RASTER_CACHE_ENTRIES: usize = 128;
pub(crate) const MAX_RASTER_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_SINGLE_RASTER_PIXELS: usize = 1024 * 512;
const MAX_OFFSCREEN_DIM: u32 = 4096;

/// Uses `D2D1_ELLIPSE::default().point` to obtain the exact `windows_numerics::Vector2` type
/// expected by `ID2D1DeviceContext::DrawTextLayout`.
#[inline]
fn draw_text_layout_raw(
    dc: &ID2D1DeviceContext,
    origin_x: f32,
    origin_y: f32,
    layout: &IDWriteTextLayout,
    brush: &ID2D1SolidColorBrush,
    options: windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS,
) {
    let mut pt = D2D1_ELLIPSE::default().point;
    pt.X = origin_x;
    pt.Y = origin_y;
    // SAFETY: Caller invokes inside an active `BeginDraw`..`EndDraw` block on the owning thread.
    unsafe {
        dc.DrawTextLayout(pt, layout, brush, options);
    }
}

/// Sets a uniform scale around `(anchor_x, anchor_y)` on `dc` (`T(-anchor) * S(s, s) * T(anchor)`).
#[inline]
pub(crate) unsafe fn set_dc_scale_around(
    dc: &ID2D1DeviceContext,
    anchor_x: f32,
    anchor_y: f32,
    scale: f32,
) {
    let mut m = D2D1_DRAWING_STATE_DESCRIPTION::default().transform;
    m.M11 = scale;
    m.M12 = 0.0;
    m.M21 = 0.0;
    m.M22 = scale;
    m.M31 = anchor_x * (1.0 - scale);
    m.M32 = anchor_y * (1.0 - scale);
    // SAFETY: Caller executes on the owning Direct2D thread during rendering.
    unsafe {
        dc.SetTransform(&m);
    }
}

/// Resets `dc`'s world transform back to identity.
#[inline]
pub(crate) unsafe fn reset_dc_transform(dc: &ID2D1DeviceContext) {
    let mut m = D2D1_DRAWING_STATE_DESCRIPTION::default().transform;
    m.M11 = 1.0;
    m.M12 = 0.0;
    m.M21 = 0.0;
    m.M22 = 1.0;
    m.M31 = 0.0;
    m.M32 = 0.0;
    // SAFETY: Caller executes on the owning Direct2D thread during rendering.
    unsafe {
        dc.SetTransform(&m);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DWriteFormatKey {
    font_px: i32,
    bold: bool,
    italic: bool,
    centered: bool,
    wrap: bool,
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

struct DWriteMeasureCache {
    formats: HashMap<DWriteFormatKey, (IDWriteTextFormat, u64)>,
    line_heights: HashMap<(i32, bool, bool), i32>,
    measures: HashMap<TextMeasureCacheKey, ((i32, i32), u64)>,
    clock: u64,
}

impl DWriteMeasureCache {
    fn new() -> Self {
        Self {
            formats: HashMap::with_capacity(16),
            line_heights: HashMap::with_capacity(16),
            measures: HashMap::with_capacity(64),
            clock: 0,
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get_measure(&mut self, key: &TextMeasureCacheKey) -> Option<(i32, i32)> {
        let tick = self.next_tick();
        if let Some((sz, used)) = self.measures.get_mut(key) {
            *used = tick;
            return Some(*sz);
        }
        None
    }

    fn insert_measure(&mut self, key: TextMeasureCacheKey, size: (i32, i32)) {
        if self.measures.len() >= MAX_MEASURE_CACHE_ENTRIES
            && !self.measures.contains_key(&key)
            && let Some(lru) = self
                .measures
                .iter()
                .min_by_key(|(_, (_, u))| *u)
                .map(|(k, _)| k.clone())
        {
            self.measures.remove(&lru);
        }
        let tick = self.next_tick();
        self.measures.insert(key, (size, tick));
    }

    fn get_or_create_format(
        &mut self,
        factory: &IDWriteFactory,
        font_px: i32,
        bold: bool,
        italic: bool,
        centered: bool,
        wrap: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        let key = DWriteFormatKey {
            font_px: clamped_px,
            bold,
            italic,
            centered,
            wrap,
        };
        if self.formats.contains_key(&key) {
            let tick = self.next_tick();
            if let Some((fmt, used)) = self.formats.get_mut(&key) {
                *used = tick;
                return Ok(fmt.clone());
            }
        }
        let fmt = create_dwrite_text_format(factory, clamped_px, bold, italic, centered)?;
        if wrap && !centered {
            // SAFETY: Enables wrapping on the newly created format when `max_width` is bounded.
            unsafe {
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
        }
        if self.formats.len() >= MAX_FORMAT_CACHE_ENTRIES
            && let Some(lru) = self
                .formats
                .iter()
                .min_by_key(|(_, (_, u))| *u)
                .map(|(&k, _)| k)
        {
            self.formats.remove(&lru);
        }
        let tick = self.next_tick();
        self.formats.insert(key, (fmt.clone(), tick));
        Ok(fmt)
    }
}

/// Cache key for offscreen Direct2D premultiplied RGBA8 text rasters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TextRasterCacheKey {
    pub(crate) text: String,
    pub(crate) font_px: i32,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) color: (u8, u8, u8, u8),
    pub(crate) outline: Option<((u8, u8, u8, u8), i32)>,
    pub(crate) light_shadow: bool,
    pub(crate) max_width: Option<i32>,
    pub(crate) centered_in: Option<(i32, i32)>,
    pub(crate) edit_control: bool,
}

pub(crate) struct CachedTextRaster {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) pad_x: i32,
    pub(crate) pad_y: i32,
    /// Premultiplied RGBA8 pixel buffer (`width * height * 4` bytes).
    pub(crate) rgba: Vec<u8>,
    last_used: u64,
}

pub(crate) struct TextRasterCache {
    entries: HashMap<TextRasterCacheKey, CachedTextRaster>,
    max_entries: usize,
    max_bytes: usize,
    pub(crate) total_bytes: usize,
    clock: u64,
    #[cfg(test)]
    pub(crate) hits: u64,
    #[cfg(test)]
    pub(crate) misses: u64,
}

impl TextRasterCache {
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_entries.min(128)),
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            total_bytes: 0,
            clock: 0,
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: 0,
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    pub(crate) fn get(&mut self, key: &TextRasterCacheKey) -> Option<&CachedTextRaster> {
        if self.entries.contains_key(key) {
            let tick = self.next_tick();
            if let Some(entry) = self.entries.get_mut(key) {
                entry.last_used = tick;
            }
            #[cfg(test)]
            {
                self.hits += 1;
            }
            return self.entries.get(key);
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        None
    }

    fn evict_lru(&mut self) -> bool {
        let lru = self
            .entries
            .iter()
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| k.clone());
        if let Some(k) = lru
            && let Some(removed) = self.entries.remove(&k)
        {
            self.total_bytes = self.total_bytes.saturating_sub(removed.rgba.len());
            return true;
        }
        false
    }

    pub(crate) fn insert(
        &mut self,
        key: TextRasterCacheKey,
        width: i32,
        height: i32,
        pad_x: i32,
        pad_y: i32,
        rgba: Vec<u8>,
    ) {
        let byte_len = rgba.len();
        if byte_len > self.max_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.rgba.len());
        }
        while self.entries.len() >= self.max_entries && !self.entries.is_empty() {
            if !self.evict_lru() {
                break;
            }
        }
        while self.total_bytes.saturating_add(byte_len) > self.max_bytes {
            if !self.evict_lru() {
                break;
            }
        }
        let tick = self.next_tick();
        self.total_bytes = self.total_bytes.saturating_add(byte_len);
        self.entries.insert(
            key,
            CachedTextRaster {
                width,
                height,
                pad_x,
                pad_y,
                rgba,
                last_used: tick,
            },
        );
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Thread-local lazy offscreen Direct2D 1.1 rasterizer producing premultiplied RGBA8 buffers
/// for PNG export, toolbar labels, and `scrolling_win.rs` using the exact same
/// [`draw_text_layout_with_outline_d2d`] pipeline as the live GPU overlay.
///
/// Field drop order ensures `target` and `staging` are detached and released before
/// `brush`, `d2d_context`, and `_gpu`.
struct OffscreenD2dTextRasterizer {
    target: Option<(u32, u32, ID2D1Bitmap1)>,
    staging: Option<(u32, u32, ID2D1Bitmap1)>,
    brush: ID2D1SolidColorBrush,
    d2d_context: ID2D1DeviceContext,
    _gpu: GpuContext,
}

impl OffscreenD2dTextRasterizer {
    fn new() -> Result<Self, String> {
        let gpu = GpuContext::new()?;
        // SAFETY: Creates an offscreen D2D1 device context sharing this thread's D3D11/WARP device.
        let d2d_context: ID2D1DeviceContext = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
        }
        .map_err(|e| format!("创建离屏 ID2D1DeviceContext 失败：{e}"))?;
        // SAFETY: 96 DPI ensures 1 DIP == 1 physical pixel; grayscale AA avoids ClearType fringes
        // when compositing onto arbitrary transparent pixmaps or exported PNGs.
        unsafe {
            d2d_context.SetDpi(96.0, 96.0);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        let brush = unsafe {
            d2d_context.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )
        }
        .map_err(|e| format!("创建离屏 SolidColorBrush 失败：{e}"))?;

        Ok(Self {
            target: None,
            staging: None,
            brush,
            d2d_context,
            _gpu: gpu,
        })
    }

    fn ensure_surfaces(
        &mut self,
        min_w: u32,
        min_h: u32,
    ) -> Result<(ID2D1Bitmap1, ID2D1Bitmap1), String> {
        // SAFETY: Queries device's maximum supported bitmap dimension.
        let max_dim =
            unsafe { self.d2d_context.GetMaximumBitmapSize() }.clamp(512, MAX_OFFSCREEN_DIM);
        let req_w = min_w.clamp(1, max_dim);
        let req_h = min_h.clamp(1, max_dim);

        let needs_resize = self
            .target
            .as_ref()
            .is_none_or(|(tw, th, _)| *tw < req_w || *th < req_h)
            || self
                .staging
                .as_ref()
                .is_none_or(|(sw, sh, _)| *sw < req_w || *sh < req_h);

        if needs_resize {
            let prev_w = self.target.as_ref().map_or(0, |(w, _, _)| *w);
            let prev_h = self.target.as_ref().map_or(0, |(_, h, _)| *h);
            let alloc_w = req_w.max(prev_w).next_multiple_of(64).min(max_dim);
            let alloc_h = req_h.max(prev_h).next_multiple_of(64).min(max_dim);

            // Detach existing target before replacing it.
            // SAFETY: Releases active render target reference before dropping old bitmap.
            unsafe {
                self.d2d_context.SetTarget(None);
            }
            self.target = None;
            self.staging = None;

            let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                width: alloc_w,
                height: alloc_h,
            };
            let target_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                colorContext: ManuallyDrop::new(None),
            };
            let staging_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            // SAFETY: Creates matching TARGET and CPU_READ staging bitmaps on this D2D context.
            let target_bmp: ID2D1Bitmap1 =
                unsafe { self.d2d_context.CreateBitmap(size, None, 0, &target_props) }
                    .map_err(|e| format!("创建离屏 TARGET 位图失败：{e}"))?;
            let staging_bmp: ID2D1Bitmap1 =
                unsafe { self.d2d_context.CreateBitmap(size, None, 0, &staging_props) }
                    .map_err(|e| format!("创建离屏 CPU_READ 位图失败：{e}"))?;

            unsafe {
                self.d2d_context.SetTarget(&target_bmp);
            }
            self.target = Some((alloc_w, alloc_h, target_bmp));
            self.staging = Some((alloc_w, alloc_h, staging_bmp));
        }

        let target_bmp = self
            .target
            .as_ref()
            .map(|(_, _, b)| b.clone())
            .ok_or_else(|| "离屏 TARGET 位图未就绪".to_string())?;
        let staging_bmp = self
            .staging
            .as_ref()
            .map(|(_, _, b)| b.clone())
            .ok_or_else(|| "离屏 CPU_READ 位图未就绪".to_string())?;
        Ok((target_bmp, staging_bmp))
    }

    #[allow(clippy::too_many_arguments)]
    fn rasterize_layout(
        &mut self,
        layout: &IDWriteTextLayout,
        buf_w: u32,
        buf_h: u32,
        origin_x: f32,
        origin_y: f32,
        fg: D2D1_COLOR_F,
        outline: Option<(D2D1_COLOR_F, i32)>,
        light_shadow: bool,
    ) -> Result<Vec<u8>, String> {
        let max_dim =
            unsafe { self.d2d_context.GetMaximumBitmapSize() }.clamp(512, MAX_OFFSCREEN_DIM);
        let rw = buf_w.clamp(1, max_dim);
        let rh = buf_h.clamp(1, max_dim);
        let (target_bmp, staging_bmp) = self.ensure_surfaces(rw, rh)?;
        let clear_color = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };

        // SAFETY: Renders `layout` using the exact shared GPU helper onto the cleared TARGET bitmap.
        let end_res = unsafe {
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            reset_dc_transform(&self.d2d_context);
            self.d2d_context.Clear(Some(&clear_color));
            draw_text_layout_with_outline_d2d(
                &self.d2d_context,
                &self.brush,
                layout,
                origin_x,
                origin_y,
                fg,
                outline,
                light_shadow,
            );
            self.d2d_context.EndDraw(None, None)
        };
        if let Err(err) = end_res {
            return Err(format!("离屏 Direct2D 文字绘制失败：{err}"));
        }

        let dst_pt = D2D_POINT_2U { x: 0, y: 0 };
        let src_rect = D2D_RECT_U {
            left: 0,
            top: 0,
            right: rw,
            bottom: rh,
        };
        // SAFETY: `EndDraw` has completed; copies rendered sub-rect to CPU_READ staging bitmap.
        unsafe {
            staging_bmp
                .CopyFromBitmap(Some(&dst_pt), &target_bmp, Some(&src_rect))
                .map_err(|e| format!("离屏 CopyFromBitmap 回读失败：{e}"))?;
        }

        // SAFETY: Maps staging bitmap for CPU read and strictly pairs `Unmap` before returning.
        let mapped = unsafe {
            staging_bmp
                .Map(D2D1_MAP_OPTIONS_READ)
                .map_err(|e| format!("离屏 staging Map 失败：{e}"))?
        };
        let row_bytes = (rw as usize).saturating_mul(4);
        let total_bytes = row_bytes.saturating_mul(rh as usize);
        let mut out = vec![0u8; total_bytes];
        let pitch = mapped.pitch as usize;
        if !mapped.bits.is_null() && pitch >= row_bytes {
            unsafe {
                for y in 0..(rh as usize) {
                    let src_row = std::slice::from_raw_parts(mapped.bits.add(y * pitch), row_bytes);
                    let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                    let (src_px, _) = src_row.as_chunks::<4>();
                    let (dst_px, _) = dst_row.as_chunks_mut::<4>();
                    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
                        // Direct2D premultiplied BGRA8 -> tiny-skia premultiplied RGBA8.
                        d[0] = s[2];
                        d[1] = s[1];
                        d[2] = s[0];
                        d[3] = s[3];
                    }
                }
            }
        }
        unsafe {
            let _ = staging_bmp.Unmap();
        }
        Ok(out)
    }

    fn is_device_lost_err(msg: &str) -> bool {
        msg.contains("0x887A0005") || msg.contains("0x887A0007") || msg.contains("0x8899000C")
    }
}

impl Drop for OffscreenD2dTextRasterizer {
    fn drop(&mut self) {
        // Critical COM teardown order: detach render target before releasing target bitmap & DC.
        // SAFETY: Clears the active target reference on `d2d_context`.
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        self.target = None;
        self.staging = None;
    }
}

thread_local! {
    static DWRITE_FACTORY: RefCell<Option<IDWriteFactory>> = const { RefCell::new(None) };
    static DWRITE_MEASURE_CACHE: RefCell<DWriteMeasureCache> = RefCell::new(DWriteMeasureCache::new());
    static TEXT_RASTER_CACHE: RefCell<TextRasterCache> = RefCell::new(
        TextRasterCache::new(MAX_RASTER_CACHE_ENTRIES, MAX_RASTER_CACHE_BYTES)
    );
    static OFFSCREEN_RASTERIZER: RefCell<Option<OffscreenD2dTextRasterizer>> = const { RefCell::new(None) };
}

/// Explicitly drops thread-local offscreen D2D/DirectWrite COM objects before `CoUninitialize()`.
pub(crate) fn release_thread_text_resources() {
    let _ = OFFSCREEN_RASTERIZER.try_with(|cell| {
        *cell.borrow_mut() = None;
    });
    let _ = DWRITE_MEASURE_CACHE.try_with(|cell| {
        cell.borrow_mut().formats.clear();
    });
    let _ = DWRITE_FACTORY.try_with(|cell| {
        *cell.borrow_mut() = None;
    });
}

/// Returns the thread-local shared `IDWriteFactory` (`DWRITE_FACTORY_TYPE_SHARED`), creating it
/// lazily without requiring an HWND or any GDI state.
pub fn with_dwrite_factory<R>(
    f: impl FnOnce(&IDWriteFactory) -> Result<R, String>,
) -> Result<R, String> {
    let factory = DWRITE_FACTORY
        .try_with(|cell| {
            let mut slot = cell.borrow_mut();
            if let Some(existing) = slot.as_ref() {
                return Ok::<IDWriteFactory, String>(existing.clone());
            }
            // SAFETY: `DWRITE_FACTORY_TYPE_SHARED` shares Windows' system font cache cleanly.
            let created: IDWriteFactory =
                unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                    .map_err(|e| format!("创建 IDWriteFactory 失败：{e}"))?;
            *slot = Some(created.clone());
            Ok(created)
        })
        .map_err(|e| format!("访问线程局部 IDWriteFactory 失败：{e}"))??;
    f(&factory)
}

/// Creates a `Microsoft YaHei UI` (`zh-CN`) `IDWriteTextFormat` with `DWRITE_WORD_WRAPPING_NO_WRAP`
/// (explicit `\n` breaks managed by `WrappedTextLayout`).
pub fn create_dwrite_text_format(
    factory: &IDWriteFactory,
    font_px: i32,
    bold: bool,
    italic: bool,
    centered: bool,
) -> Result<IDWriteTextFormat, String> {
    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX) as f32;
    let family_w: Vec<u16> = DEFAULT_FONT_FAMILY
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let locale_w: Vec<u16> = DEFAULT_LOCALE
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let weight = if bold {
        DWRITE_FONT_WEIGHT_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let style = if italic {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    };
    // SAFETY: Both wide strings are null-terminated and outlive `CreateTextFormat`.
    let fmt = unsafe {
        factory.CreateTextFormat(
            PCWSTR(family_w.as_ptr()),
            None,
            weight,
            style,
            DWRITE_FONT_STRETCH_NORMAL,
            clamped_px,
            PCWSTR(locale_w.as_ptr()),
        )
    }
    .map_err(|e| format!("创建 DirectWrite 文本格式失败：{e}"))?;
    // SAFETY: Configures alignment and wrapping on the newly created format.
    unsafe {
        let _ = fmt.SetTextAlignment(if centered {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = fmt.SetParagraphAlignment(if centered {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    Ok(fmt)
}

/// Creates an `IDWriteTextLayout` configured for exact WYSIWYG parity across live GPU rendering
/// and offscreen PNG exports.
///
/// When `uniform_line_h` is `Some(lh)`, enforces `DWRITE_LINE_SPACING_METHOD_UNIFORM` with
/// `line_spacing = lh` and `baseline = (lh * 0.80).round()`, guaranteeing CJK/Latin/color-Emoji
/// mixed lines always sit at `y = i * line_h`.
#[allow(clippy::too_many_arguments)]
pub fn create_dwrite_text_layout(
    factory: &IDWriteFactory,
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<f32>,
    centered_in: Option<(f32, f32)>,
    uniform_line_h: Option<i32>,
) -> Result<IDWriteTextLayout, String> {
    let centered = centered_in.is_some();
    let wrap = !centered && max_width.is_some();
    let fmt = DWRITE_MEASURE_CACHE
        .try_with(|c| {
            c.borrow_mut()
                .get_or_create_format(factory, font_px, bold, italic, centered, wrap)
        })
        .map_err(|e| format!("访问 DirectWrite 格式缓存失败：{e}"))??;

    let (layout_w, layout_h) = if let Some((cw, ch)) = centered_in {
        (cw.max(1.0), ch.max(1.0))
    } else if let Some(mw) = max_width {
        (mw.max(1.0), UNBOUNDED_LAYOUT_EXTENT)
    } else {
        (UNBOUNDED_LAYOUT_EXTENT, UNBOUNDED_LAYOUT_EXTENT)
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: `wide` and `fmt` remain valid for the duration of `CreateTextLayout`.
    let layout: IDWriteTextLayout =
        unsafe { factory.CreateTextLayout(&wide, &fmt, layout_w, layout_h) }
            .map_err(|e| format!("创建 IDWriteTextLayout 失败：{e}"))?;

    if let Some(lh) = uniform_line_h {
        let lh_f = lh.max(1) as f32;
        let baseline = (lh_f * 0.80).round();
        // SAFETY: Applies uniform line spacing directly to our freshly created layout.
        unsafe {
            layout
                .SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh_f, baseline)
                .map_err(|e| format!("设置 DirectWrite Uniform 行高失败：{e}"))?;
        }
    }
    Ok(layout)
}

/// Measures single-line pitch (`ceil(line_metrics.height)`) for `Microsoft YaHei UI` using
/// sample `"汉Ag"` via DirectWrite `GetLineMetrics`, cached per `(font_px, bold, italic)`.
pub fn dwrite_measure_font_line_height(font_px: i32, bold: bool, italic: bool) -> i32 {
    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    if let Ok(Some(cached)) = DWRITE_MEASURE_CACHE.try_with(|c| {
        c.borrow()
            .line_heights
            .get(&(clamped_px, bold, italic))
            .copied()
    }) {
        return cached;
    }

    let fallback = ((clamped_px as f32) * 1.35).round() as i32;
    let measured = with_dwrite_factory(|factory| {
        let layout =
            create_dwrite_text_layout(factory, "汉Ag", clamped_px, bold, italic, None, None, None)?;
        let mut metrics = [DWRITE_LINE_METRICS::default(); 4];
        let mut line_count = 0u32;
        // SAFETY: `metrics` has 4 initialized slots and receives the single line's metrics.
        unsafe {
            layout
                .GetLineMetrics(Some(&mut metrics), &mut line_count)
                .map_err(|e| format!("GetLineMetrics 失败：{e}"))?;
        }
        if line_count > 0 && metrics[0].height > 0.0 {
            Ok((metrics[0].height.ceil() as i32).max(clamped_px.max(12)))
        } else {
            Ok(fallback.max(clamped_px.max(12)))
        }
    })
    .unwrap_or_else(|err| {
        tracing::warn!(%err, clamped_px, "DirectWrite line-height probe failed; using fallback");
        fallback.max(clamped_px.max(12))
    });

    let _ = DWRITE_MEASURE_CACHE.try_with(|c| {
        c.borrow_mut()
            .line_heights
            .insert((clamped_px, bold, italic), measured);
    });
    measured
}

/// Measures cumulative horizontal pixel offsets for every UTF-8 character in a single line
/// (without `\n`) using `IDWriteTextLayout::HitTestTextPosition(..., isTrailingHit = true, ...)`.
///
/// Correctly handles CJK, Latin kerning, trailing spaces, and non-BMP color Emoji surrogate pairs,
/// returning a monotonically non-decreasing sequence of `(utf8_char_end_byte, cumulative_x_px)`.
pub fn dwrite_measure_line_char_offsets(
    line: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
) -> Vec<(usize, i32)> {
    if line.is_empty() {
        return Vec::new();
    }
    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    let layout_opt = with_dwrite_factory(|factory| {
        create_dwrite_text_layout(factory, line, clamped_px, bold, italic, None, None, None)
    })
    .ok();

    let mut out = Vec::with_capacity(line.chars().count());
    let mut u16_pos = 0usize;
    let mut prev_x = 0i32;
    for (byte_idx, ch) in line.char_indices() {
        let cum_x = if let Some(ref layout) = layout_opt
            && let Ok(u16_idx) = u32::try_from(u16_pos)
        {
            let mut px = 0.0f32;
            let mut py = 0.0f32;
            let mut metrics = DWRITE_HIT_TEST_METRICS::default();
            // SAFETY: `u16_idx` is a valid character boundary in `layout`'s UTF-16 buffer;
            // passing `isTrailingHit = true` snaps surrogate pairs to their full cluster width.
            let ok = unsafe {
                layout.HitTestTextPosition(u16_idx, true, &mut px, &mut py, &mut metrics)
            }
            .is_ok();
            if ok && px.is_finite() {
                (px.ceil().max(0.0) as i32).max(prev_x)
            } else {
                let est = if ch.is_ascii() {
                    (clamped_px * 6 / 10).max(1)
                } else {
                    clamped_px
                };
                prev_x.saturating_add(est)
            }
        } else {
            let est = if ch.is_ascii() {
                (clamped_px * 6 / 10).max(1)
            } else {
                clamped_px
            };
            prev_x.saturating_add(est)
        };
        u16_pos += ch.len_utf16();
        prev_x = cum_x;
        out.push((byte_idx + ch.len_utf8(), cum_x));
    }
    out
}

/// Measures single-line or multi-line text pixel bounds using DirectWrite `IDWriteTextLayout::GetMetrics`.
/// Preserves italic right overhang safety padding `(font_px / 5).max(3)` and trailing `\n` empty-line height.
pub fn dwrite_measure_text(
    text: &str,
    font_px: i32,
    bold: bool,
    italic: bool,
    max_width: Option<i32>,
    edit_control: bool,
) -> (i32, i32) {
    let clamped_px = font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    if text.is_empty() {
        let lh = if edit_control {
            dwrite_measure_font_line_height(clamped_px, bold, italic)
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
    if let Ok(Some(hit)) = DWRITE_MEASURE_CACHE.try_with(|c| c.borrow_mut().get_measure(&key)) {
        return hit;
    }

    let uniform_lh =
        edit_control.then(|| dwrite_measure_font_line_height(clamped_px, bold, italic));
    let min_h = uniform_lh.unwrap_or_else(|| clamped_px.max(12));
    let (mut w, mut h) = with_dwrite_factory(|factory| {
        let layout = create_dwrite_text_layout(
            factory,
            text,
            clamped_px,
            bold,
            italic,
            norm_max_w.map(|mw| mw as f32),
            None,
            uniform_lh,
        )?;
        let mut tm = DWRITE_TEXT_METRICS::default();
        // SAFETY: Queries layout metrics on our freshly built `IDWriteTextLayout`.
        unsafe {
            layout
                .GetMetrics(&mut tm)
                .map_err(|e| format!("GetMetrics 失败：{e}"))?;
        }
        let width_f = tm.widthIncludingTrailingWhitespace.max(tm.width);
        let tw = (width_f.ceil() as i32).max(1);
        let th = (tm.height.ceil() as i32).max(min_h);
        Ok((tw, th))
    })
    .unwrap_or_else(|err| {
        tracing::warn!(%err, clamped_px, "DirectWrite text measurement failed; using fallback");
        let lines = text.split('\n').count().max(1) as i32;
        let max_chars = text
            .split('\n')
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0) as i32;
        ((max_chars * clamped_px * 6 / 10).max(1), lines * min_h)
    });

    if italic {
        // Reserve italic slant overhang on the right so glyphs & hit-tests never clip.
        w = w.saturating_add((clamped_px / 5).max(3));
    }

    // Ensure trailing `\n` empty lines always contribute a full line pitch in edit-control mode
    // without double-counting when DirectWrite already included them in `metrics.height`.
    if edit_control && text.ends_with('\n') {
        let lh = uniform_lh.unwrap_or(min_h);
        let explicit_lines = text.chars().filter(|&c| c == '\n').count() as i32 + 1;
        h = h.max(explicit_lines.saturating_mul(lh));
    }

    let result = (w, h);
    let _ = DWRITE_MEASURE_CACHE.try_with(|c| {
        c.borrow_mut().insert_measure(key, result);
    });
    result
}

/// Shared GPU vector text renderer used by BOTH the live DXGI Flip-Model overlay
/// (`overlay_render_d2d.rs`) and offscreen Direct2D -> `tiny_skia::Pixmap` PNG exports.
///
/// - `outline = Some((halo_color, radius))`: draws a crisp solid halo ring using
///   `D2D1_DRAW_TEXT_OPTIONS_NONE` (so color Emoji outlines are clean monochrome halos too).
///   `radius <= 1` uses an 8-neighborhood ring; `radius >= 2` uses a 12-point ring covering
///   cardinal `±2`, `45°` diagonals, and inner `±1` cardinal gap-fill.
/// - Otherwise if `light_shadow`: draws a subtle drop shadow at `(+1, +1)` in
///   `rgba(15, 23, 42, 185/255)` with `D2D1_DRAW_TEXT_OPTIONS_NONE`.
/// - Main glyphs draw last with `D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT` for crisp AA text
///   and native color Emoji.
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_text_layout_with_outline_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    layout: &IDWriteTextLayout,
    origin_x: f32,
    origin_y: f32,
    fg: D2D1_COLOR_F,
    outline: Option<(D2D1_COLOR_F, i32)>,
    light_shadow: bool,
) {
    const OFFSETS_R1: [(f32, f32); 8] = [
        (-1.0, 0.0),
        (1.0, 0.0),
        (0.0, -1.0),
        (0.0, 1.0),
        (-1.0, -1.0),
        (1.0, -1.0),
        (-1.0, 1.0),
        (1.0, 1.0),
    ];
    const OFFSETS_R2: [(f32, f32); 12] = [
        (-2.0, 0.0),
        (2.0, 0.0),
        (0.0, -2.0),
        (0.0, 2.0),
        (-1.4, -1.4),
        (1.4, -1.4),
        (-1.4, 1.4),
        (1.4, 1.4),
        (-1.0, 0.0),
        (1.0, 0.0),
        (0.0, -1.0),
        (0.0, 1.0),
    ];

    if let Some((halo_color, radius)) = outline {
        if halo_color.a > 0.0 {
            unsafe {
                brush.SetColor(&halo_color);
            }
            let offsets: &[(f32, f32)] = if radius >= 2 {
                &OFFSETS_R2
            } else {
                &OFFSETS_R1
            };
            for &(dx, dy) in offsets {
                draw_text_layout_raw(
                    dc,
                    origin_x + dx,
                    origin_y + dy,
                    layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
    } else if light_shadow {
        let shadow = D2D1_COLOR_F {
            r: 15.0 / 255.0,
            g: 23.0 / 255.0,
            b: 42.0 / 255.0,
            a: 185.0 / 255.0,
        };
        unsafe {
            brush.SetColor(&shadow);
        }
        draw_text_layout_raw(
            dc,
            origin_x + 1.0,
            origin_y + 1.0,
            layout,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
    }

    unsafe {
        brush.SetColor(&fg);
    }
    draw_text_layout_raw(
        dc,
        origin_x,
        origin_y,
        layout,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    );
}

#[inline]
fn text_color_to_d2d(c: TextColor) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: f32::from(c.a) / 255.0,
    }
}

fn rasterize_via_offscreen_d2d(
    key: &TextRasterCacheKey,
) -> Result<(i32, i32, i32, i32, Vec<u8>), String> {
    let clamped_px = key.font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    let uniform_lh = key
        .edit_control
        .then(|| dwrite_measure_font_line_height(clamped_px, key.bold, key.italic));
    let (pad_x, pad_y, buf_w, buf_h) = if let Some((cw, ch)) = key.centered_in {
        (0, 0, cw.max(4) as u32, ch.max(4) as u32)
    } else {
        let pad = key.outline.map_or(2, |(_, r)| r.clamp(1, 3).max(2));
        let (mw, mh) = dwrite_measure_text(
            &key.text,
            clamped_px,
            key.bold,
            key.italic,
            key.max_width,
            key.edit_control,
        );
        let right_pad = if key.italic {
            (clamped_px / 4).max(8)
        } else {
            6
        } + pad;
        let bottom_pad = 4 + pad;
        let bw = (pad + mw + right_pad).clamp(1, MAX_OFFSCREEN_DIM as i32) as u32;
        let bh = (pad + mh + bottom_pad).clamp(1, MAX_OFFSCREEN_DIM as i32) as u32;
        (pad, pad, bw, bh)
    };

    let layout = with_dwrite_factory(|factory| {
        create_dwrite_text_layout(
            factory,
            &key.text,
            clamped_px,
            key.bold,
            key.italic,
            key.max_width.map(|w| w as f32),
            key.centered_in.map(|(w, h)| (w as f32, h as f32)),
            uniform_lh,
        )
    })?;

    let fg = text_color_to_d2d(TextColor {
        r: key.color.0,
        g: key.color.1,
        b: key.color.2,
        a: key.color.3,
    });
    let outline_d2d = key
        .outline
        .map(|((r, g, b, a), rad)| (text_color_to_d2d(TextColor { r, g, b, a }), rad.clamp(1, 3)));

    let rgba = OFFSCREEN_RASTERIZER
        .try_with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                *slot = Some(OffscreenD2dTextRasterizer::new()?);
            }
            let first = slot
                .as_mut()
                .ok_or_else(|| "离屏渲染器初始化失败".to_string())?
                .rasterize_layout(
                    &layout,
                    buf_w,
                    buf_h,
                    pad_x as f32,
                    pad_y as f32,
                    fg,
                    outline_d2d,
                    key.light_shadow,
                );
            match first {
                Ok(buf) => Ok(buf),
                Err(err) if OffscreenD2dTextRasterizer::is_device_lost_err(&err) => {
                    tracing::warn!(%err, "Offscreen D2D text device lost; recreating once");
                    *slot = None;
                    *slot = Some(OffscreenD2dTextRasterizer::new()?);
                    slot.as_mut()
                        .ok_or_else(|| "离屏渲染器重建失败".to_string())?
                        .rasterize_layout(
                            &layout,
                            buf_w,
                            buf_h,
                            pad_x as f32,
                            pad_y as f32,
                            fg,
                            outline_d2d,
                            key.light_shadow,
                        )
                }
                Err(err) => Err(err),
            }
        })
        .map_err(|e| format!("访问离屏 Direct2D 渲染器失败：{e}"))??;

    Ok((buf_w as i32, buf_h as i32, pad_x, pad_y, rgba))
}

/// Renders text with the unified DirectWrite + Direct2D pipeline onto `pixmap` (with bounded
/// 16 MB premultiplied RGBA8 LRU caching — 0 GPU calls on cache hit).
#[allow(clippy::too_many_arguments)]
pub(crate) fn dwrite_draw_text_onto_pixmap_internal(
    pixmap: &mut Pixmap,
    text: &str,
    dst_x: i32,
    dst_y: i32,
    font_px: i32,
    bold: bool,
    italic: bool,
    color: TextColor,
    outline: Option<(TextColor, i32)>,
    light_shadow: bool,
    max_width: Option<i32>,
    centered_in: Option<(i32, i32)>,
    edit_control: bool,
) {
    if text.is_empty() || color.a == 0 {
        return;
    }

    let key = TextRasterCacheKey {
        text: text.to_string(),
        font_px: font_px.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX),
        bold,
        italic,
        color: (color.r, color.g, color.b, color.a),
        outline: outline.map(|(oc, r)| ((oc.r, oc.g, oc.b, oc.a), r.clamp(1, 3))),
        light_shadow: light_shadow && outline.is_none(),
        max_width: max_width.map(|w| w.max(1)),
        centered_in: centered_in.map(|(w, h)| (w.max(4), h.max(4))),
        edit_control,
    };

    let hit = TEXT_RASTER_CACHE.try_with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(entry) = cache.get(&key) {
            composite_premultiplied_rgba_onto_pixmap(
                pixmap,
                &entry.rgba,
                entry.width,
                entry.height,
                dst_x - entry.pad_x,
                dst_y - entry.pad_y,
            );
            return true;
        }
        false
    });
    if matches!(hit, Ok(true)) {
        return;
    }

    let (buf_w, buf_h, pad_x, pad_y, rgba) = match rasterize_via_offscreen_d2d(&key) {
        Ok(res) => res,
        Err(err) => {
            tracing::warn!(%err, "DirectWrite offscreen rasterization failed");
            return;
        }
    };

    composite_premultiplied_rgba_onto_pixmap(
        pixmap,
        &rgba,
        buf_w,
        buf_h,
        dst_x - pad_x,
        dst_y - pad_y,
    );

    if (buf_w as usize).saturating_mul(buf_h as usize) <= MAX_SINGLE_RASTER_PIXELS {
        let _ = TEXT_RASTER_CACHE.try_with(|cell| {
            cell.borrow_mut()
                .insert(key, buf_w, buf_h, pad_x, pad_y, rgba);
        });
    }
}

/// Scales a cached Direct2D premultiplied RGBA8 raster into `pixmap` using fixed-point bilinear
/// interpolation (used only for the CPU software `TextCorner` fallback; the live GPU overlay
/// performs pure vector GPU scaling via `dc.SetTransform`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn dwrite_draw_edit_text_scaled_preview_onto_pixmap(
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
        dwrite_draw_text_onto_pixmap_internal(
            pixmap,
            text,
            dst_x,
            dst_y,
            orig_px,
            bold,
            italic,
            color,
            outline,
            false,
            orig_max_width,
            None,
            true,
        );
        return;
    }

    let key = TextRasterCacheKey {
        text: text.to_string(),
        font_px: orig_px,
        bold,
        italic,
        color: (color.r, color.g, color.b, color.a),
        outline: outline.map(|(oc, r)| ((oc.r, oc.g, oc.b, oc.a), r.clamp(1, 3))),
        light_shadow: false,
        max_width: orig_max_width.map(|w| w.max(1)),
        centered_in: None,
        edit_control: true,
    };

    let scale = (target_px as f32) / (orig_px as f32);
    let hit = TEXT_RASTER_CACHE.try_with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(entry) = cache.get(&key) {
            let dw = ((entry.width as f32) * scale).round().max(1.0) as i32;
            let dh = ((entry.height as f32) * scale).round().max(1.0) as i32;
            let px_off = (entry.pad_x as f32 * scale).round() as i32;
            let py_off = (entry.pad_y as f32 * scale).round() as i32;
            composite_scaled_premultiplied_rgba_onto_pixmap(
                pixmap,
                &entry.rgba,
                entry.width,
                entry.height,
                dst_x - px_off,
                dst_y - py_off,
                dw,
                dh,
            );
            return true;
        }
        false
    });
    if matches!(hit, Ok(true)) {
        return;
    }

    let (buf_w, buf_h, pad_x, pad_y, rgba) = match rasterize_via_offscreen_d2d(&key) {
        Ok(res) => res,
        Err(err) => {
            tracing::warn!(%err, "DirectWrite offscreen scaled preview rasterization failed");
            return;
        }
    };
    let dw = ((buf_w as f32) * scale).round().max(1.0) as i32;
    let dh = ((buf_h as f32) * scale).round().max(1.0) as i32;
    let px_off = (pad_x as f32 * scale).round() as i32;
    let py_off = (pad_y as f32 * scale).round() as i32;
    composite_scaled_premultiplied_rgba_onto_pixmap(
        pixmap,
        &rgba,
        buf_w,
        buf_h,
        dst_x - px_off,
        dst_y - py_off,
        dw,
        dh,
    );

    if (buf_w as usize).saturating_mul(buf_h as usize) <= MAX_SINGLE_RASTER_PIXELS {
        let _ = TEXT_RASTER_CACHE.try_with(|cell| {
            cell.borrow_mut()
                .insert(key, buf_w, buf_h, pad_x, pad_y, rgba);
        });
    }
}

/// Porter-Duff SrcOver composite for premultiplied RGBA8 onto `tiny_skia::Pixmap`.
fn composite_premultiplied_rgba_onto_pixmap(
    pixmap: &mut Pixmap,
    src_rgba: &[u8],
    src_w: i32,
    src_h: i32,
    dst_x: i32,
    dst_y: i32,
) {
    if src_w <= 0 || src_h <= 0 {
        return;
    }
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let min_x = 0.max(-dst_x);
    let min_y = 0.max(-dst_y);
    let max_x = src_w.min(pw - dst_x);
    let max_y = src_h.min(ph - dst_y);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let dst = pixmap.data_mut();
    let sw_u = src_w as usize;
    let pw_u = pw as usize;
    for sy in min_y..max_y {
        let s_row = (sy as usize) * sw_u;
        let d_row = ((dst_y + sy) as usize) * pw_u;
        for sx in min_x..max_x {
            let si = (s_row + sx as usize) * 4;
            let sa = u32::from(src_rgba[si + 3]);
            if sa == 0 {
                continue;
            }
            let di = (d_row + (dst_x + sx) as usize) * 4;
            let sr = u32::from(src_rgba[si]);
            let sg = u32::from(src_rgba[si + 1]);
            let sb = u32::from(src_rgba[si + 2]);
            if sa == 255 {
                dst[di] = sr as u8;
                dst[di + 1] = sg as u8;
                dst[di + 2] = sb as u8;
                dst[di + 3] = 255;
            } else {
                let inv_a = 255 - sa;
                dst[di] = (sr + (u32::from(dst[di]) * inv_a + 127) / 255).min(255) as u8;
                dst[di + 1] = (sg + (u32::from(dst[di + 1]) * inv_a + 127) / 255).min(255) as u8;
                dst[di + 2] = (sb + (u32::from(dst[di + 2]) * inv_a + 127) / 255).min(255) as u8;
                dst[di + 3] = (sa + (u32::from(dst[di + 3]) * inv_a + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// Fixed-point bilinear scaler for already-premultiplied RGBA8 buffers (linear premultiplied space).
#[allow(clippy::too_many_arguments)]
fn composite_scaled_premultiplied_rgba_onto_pixmap(
    pixmap: &mut Pixmap,
    src_rgba: &[u8],
    src_w: i32,
    src_h: i32,
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
) {
    if src_w <= 0 || src_h <= 0 || dst_w <= 0 || dst_h <= 0 {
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
    let sw_u = src_w as usize;
    let pw_u = pw as usize;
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
        let d_row = ((dst_y + dy) as usize) * pw_u;

        for dx in min_x..max_x {
            let sx_fp = (dx as i64 * step_x_fp + (step_x_fp >> 1) - 128).max(0);
            let x0 = ((sx_fp >> 8) as i32).clamp(0, max_sx);
            let x1 = (x0 + 1).min(max_sx);
            let fx = (sx_fp & 0xFF) as u32;
            let inv_fx = 256 - fx;

            let i00 = (row0 + x0 as usize) * 4;
            let i10 = (row0 + x1 as usize) * 4;
            let i01 = (row1 + x0 as usize) * 4;
            let i11 = (row1 + x1 as usize) * 4;

            let sample_ch = |c: usize| -> u32 {
                let top = u32::from(src_rgba[i00 + c]) * inv_fx + u32::from(src_rgba[i10 + c]) * fx;
                let bot = u32::from(src_rgba[i01 + c]) * inv_fx + u32::from(src_rgba[i11 + c]) * fx;
                (top * inv_fy + bot * fy + 32_768) >> 16
            };

            let sa = sample_ch(3);
            if sa == 0 {
                continue;
            }
            let sr = sample_ch(0).min(sa);
            let sg = sample_ch(1).min(sa);
            let sb = sample_ch(2).min(sa);
            let inv_a = 255 - sa.min(255);
            let di = (d_row + (dst_x + dx) as usize) * 4;
            dst[di] = (sr + (u32::from(dst[di]) * inv_a + 127) / 255).min(255) as u8;
            dst[di + 1] = (sg + (u32::from(dst[di + 1]) * inv_a + 127) / 255).min(255) as u8;
            dst[di + 2] = (sb + (u32::from(dst[di + 2]) * inv_a + 127) / 255).min(255) as u8;
            dst[di + 3] = (sa + (u32::from(dst[di + 3]) * inv_a + 127) / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::gpu_d2d::ComApartmentGuard;

    #[test]
    fn dwrite_line_height_and_char_offsets_are_monotonic_with_cjk_and_emoji() {
        let lh = dwrite_measure_font_line_height(24, false, false);
        assert!(lh >= 24, "expected line height >= font_px, got {lh}");

        let sample = "Hi中文😀!";
        let offsets = dwrite_measure_line_char_offsets(sample, 24, false, false);
        assert_eq!(offsets.len(), sample.chars().count());
        let mut prev_b = 0;
        let mut prev_x = 0;
        for (end_b, x) in offsets {
            assert!(end_b > prev_b);
            assert!(sample.is_char_boundary(end_b));
            assert!(
                x >= prev_x,
                "offset must be non-decreasing: prev={prev_x}, x={x}"
            );
            prev_b = end_b;
            prev_x = x;
        }
        assert_eq!(prev_b, sample.len());
        assert!(prev_x > 0);
        assert!(dwrite_measure_line_char_offsets("", 24, false, false).is_empty());
    }

    #[test]
    fn dwrite_multiline_uniform_line_spacing_matches_wrapped_layout() {
        let lh = dwrite_measure_font_line_height(22, false, false);
        let text = "第一行 ABC\n第二行 😀 混排\n第三行 English";
        with_dwrite_factory(|factory| {
            let layout =
                create_dwrite_text_layout(factory, text, 22, false, false, None, None, Some(lh))?;
            let mut lines = [DWRITE_LINE_METRICS::default(); 8];
            let mut count = 0u32;
            unsafe {
                layout
                    .GetLineMetrics(Some(&mut lines), &mut count)
                    .map_err(|e| format!("GetLineMetrics failed: {e}"))?;
            }
            assert_eq!(count, 3, "expected 3 explicit lines, got {count}");
            for (i, line) in lines.iter().take(count as usize).enumerate() {
                assert!(
                    (line.height - lh as f32).abs() < 0.01,
                    "line {i} height {} drifted from uniform line_h {lh}",
                    line.height
                );
            }
            let mut tm = DWRITE_TEXT_METRICS::default();
            unsafe {
                layout
                    .GetMetrics(&mut tm)
                    .map_err(|e| format!("GetMetrics failed: {e}"))?;
            }
            assert!(
                (tm.height - (3 * lh) as f32).abs() < 0.01,
                "total layout height {} drifted from 3 * line_h = {}",
                tm.height,
                3 * lh
            );
            Ok(())
        })
        .expect("DirectWrite uniform line spacing check must succeed");
    }

    #[test]
    fn dwrite_offscreen_rasterizer_renders_colored_and_outlined_text_onto_pixmap() {
        let _com = ComApartmentGuard::init();
        let mut pixmap = Pixmap::new(320, 120).expect("pixmap");
        let fg = TextColor {
            r: 239,
            g: 68,
            b: 68,
            a: 255,
        };
        let outline = (
            TextColor {
                r: 255,
                g: 255,
                b: 255,
                a: 240,
            },
            2,
        );
        dwrite_draw_text_onto_pixmap_internal(
            &mut pixmap,
            "Limes 测试 😀",
            16,
            16,
            28,
            true,
            false,
            fg,
            Some(outline),
            false,
            None,
            None,
            true,
        );

        let mut red_pixels = 0usize;
        let mut white_halo_pixels = 0usize;
        for px in pixmap.data().as_chunks::<4>().0 {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            if a > 120 && r > 180 && g < 110 && b < 110 {
                red_pixels += 1;
            }
            if a > 120 && r > 200 && g > 200 && b > 200 {
                white_halo_pixels += 1;
            }
        }
        assert!(
            red_pixels > 20,
            "expected substantial red glyph pixels, got {red_pixels}"
        );
        assert!(
            white_halo_pixels > 20,
            "expected substantial white outline halo pixels, got {white_halo_pixels}"
        );
    }

    #[test]
    fn dwrite_lru_raster_cache_respects_byte_budget_and_evicts_cleanly() {
        let mut cache = TextRasterCache::new(3, 160);
        let mk = |t: &str| TextRasterCacheKey {
            text: t.to_string(),
            font_px: 16,
            bold: false,
            italic: false,
            color: (255, 0, 0, 255),
            outline: None,
            light_shadow: false,
            max_width: None,
            centered_in: None,
            edit_control: false,
        };

        // Each 4x4 RGBA entry is 64 bytes.
        cache.insert(mk("a"), 4, 4, 0, 0, vec![10; 64]);
        cache.insert(mk("b"), 4, 4, 0, 0, vec![20; 64]);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes, 128);

        // Touch "a" so "b" is LRU; inserting "c" (64B) must evict "b" to stay <= 160B.
        assert!(cache.get(&mk("a")).is_some());
        cache.insert(mk("c"), 4, 4, 0, 0, vec![30; 64]);
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes <= 160);
        assert!(cache.get(&mk("b")).is_none());
        assert!(cache.get(&mk("a")).is_some());
        assert!(cache.get(&mk("c")).is_some());

        // Oversized entry (> budget) is ignored without evicting valid entries.
        cache.insert(mk("huge"), 10, 10, 0, 0, vec![99; 400]);
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes <= 160);
        assert!(cache.get(&mk("a")).is_some());
        assert!(cache.get(&mk("c")).is_some());
    }
}
