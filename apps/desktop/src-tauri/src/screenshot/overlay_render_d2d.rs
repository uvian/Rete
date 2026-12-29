//! Direct2D 1.1 + DXGI Flip-Model GPU renderer for the fullscreen native screenshot overlay.
//!
//! Eliminates `DirtyRegion` / `BackBuffer` / GDI `BitBlt` completely:
//! - Uploads the captured virtual desktop texture (`base_pixmap`) to VRAM once at startup.
//! - Redraws the full screen every frame on the GPU (< 1ms): base texture → 4 disjoint dim strips
//!   carving out `active_rect` → cached annotation/chrome textures → crisp `1px` black frame &
//!   8 handles → inline text chrome → cursor previews → GPU nearest-neighbor magnifier → HUD/toast.
//! - Caches tiny `tiny-skia` rasterizations for the 16-button Lucide toolbar, contextual sub-bar,
//!   font-size dropdown, and inline text body so UI aesthetics stay 100% identical with zero
//!   CPU pixel work during hover, selection drag, selection resize, or caret blink.
//! - Automatically recovers from `DXGI_ERROR_DEVICE_REMOVED` / `DEVICE_RESET` /
//!   `D2DERR_RECREATE_TARGET` by rebuilding the GPU renderer once.

#![cfg(target_os = "windows")]

use std::time::Instant;

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_INTERPOLATION_MODE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_ROUNDED_RECT,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteTextFormat, IDWriteTextLayout,
};
use windows_sys::Win32::Foundation::HWND;

use super::annotation::{
    Annotation, AnnotationHandle, AnnotationTool, EraserMode, FONT_SIZE_MIN_DP, MosaicMode,
    PenKind, ShapeKind, ShapeStyle, SizePreset, TEXT_EDIT_MARGIN_X_PX, TEXT_EDIT_PAD_Y_PX,
    text_annotation_bounds, text_max_width_for_clip, wrap_text_for_annotation,
};
use super::capture_win::DesktopCapture;
use super::geometry::{
    ResizeHandle, ScreenRect, SubBarItem, ToolbarAction, compute_magnifier_rect, find_monitor_at,
};
use super::gpu_d2d::{GpuBackendKind, GpuContext, HwndSwapChainSurface};
use super::overlay_win::{
    DraftPixelKind, InlineTextEditor, InteractionMode, OverlayState, SelectionCacheKey,
    inline_visible_text, norm_f32_bits,
};
use super::text_dwrite::{
    create_dwrite_text_layout, draw_text_layout_with_outline_d2d, dwrite_measure_font_line_height,
    reset_dc_transform, set_dc_scale_around,
};
use super::text_gdi::MAX_FONT_SIZE_PX;

const HUD_FONT_FAMILY: &str = "Microsoft YaHei UI";

/// GPU render failure distinguishing recoverable driver resets from fatal errors.
pub(super) enum OverlayRenderError {
    DeviceLost(String),
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ToolbarCacheKey {
    width: i32,
    height: i32,
    scale_bits: u32,
    active_tool: Option<AnnotationTool>,
    hovered_action: Option<ToolbarAction>,
    can_undo: bool,
    can_redo: bool,
    is_stitched_review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SubBarCacheKey {
    width: i32,
    height: i32,
    pointer_offset_x: i32,
    pointer_on_top: bool,
    scale_bits: u32,
    subbar_tool: Option<AnnotationTool>,
    shape_kind: ShapeKind,
    shape_style: ShapeStyle,
    pen_kind: PenKind,
    eraser_mode: EraserMode,
    mosaic_mode: MosaicMode,
    text_bold: bool,
    text_italic: bool,
    text_outline: bool,
    color_idx: usize,
    value_label: String,
    preset: Option<SizePreset>,
    slider_ratio_bits: u32,
    hovered_subbar: Option<SubBarItem>,
    hovered_slider: bool,
    dragging_slider: bool,
    hovered_font_trigger: bool,
    font_dropdown_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FontDropdownCacheKey {
    width: i32,
    height: i32,
    scale_bits: u32,
    font_size_dp_bits: u32,
    hovered_font_preset: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineTextLayoutKey {
    visible_text: String,
    font_px: i32,
    bold: bool,
    italic: bool,
    width: i32,
    line_h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScaledTextLayoutKey {
    content: String,
    orig_fpx: i32,
    bold: bool,
    italic: bool,
    orig_max_width: Option<i32>,
    line_h: i32,
}

struct GpuScaledTextParams {
    lx: f32,
    ly: f32,
    total_scale: f32,
    fg: D2D1_COLOR_F,
    outline: Option<(D2D1_COLOR_F, i32)>,
    light_shadow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommittedSelGpuKey {
    key: SelectionCacheKey,
    rebuild_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftMosaicGpuKey {
    key: SelectionCacheKey,
    kind: DraftPixelKind,
    brush_radius_bits: u32,
    origin_x: i32,
    origin_y: i32,
    processed_points: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveAnnGpuKey {
    selection: ScreenRect,
    history_rev: u64,
    excluded_index: Option<usize>,
    has_non_pixel_draft: bool,
    draft_rev: u64,
    stitched_scroll_key: Option<(u32, u32)>,
}

struct CachedBitmap<K> {
    key: K,
    /// Offset relative to anchor origin (for translation-invariant caches like toolbar/subbar/dropdown)
    /// or frame-local rect (for selection/annotation/text caches).
    width: i32,
    height: i32,
    pad: i32,
    bitmap: ID2D1Bitmap1,
}

/// Owns the Direct3D 11 / Direct2D 1.1 / DXGI Flip-Model resources for a single fullscreen overlay.
///
/// Field drop order ensures every GPU bitmap, brush, and text format is released before the
/// swap chain surface and shared `GpuContext`.
pub(super) struct OverlayGpuRenderer {
    selection_ann_cache: Option<(CommittedSelGpuKey, ScreenRect, ID2D1Bitmap1)>,
    draft_mosaic_cache: Option<(DraftMosaicGpuKey, ID2D1Bitmap1)>,
    live_ann_cache: Option<(LiveAnnGpuKey, ScreenRect, ID2D1Bitmap1)>,
    toolbar_cache: Option<CachedBitmap<ToolbarCacheKey>>,
    subbar_cache: Option<CachedBitmap<SubBarCacheKey>>,
    font_dropdown_cache: Option<CachedBitmap<FontDropdownCacheKey>>,
    inline_text_layout_cache: Option<(InlineTextLayoutKey, IDWriteTextLayout)>,
    scaled_text_layout_cache: Option<(ScaledTextLayoutKey, IDWriteTextLayout)>,
    text_formats: Vec<((u32, bool), IDWriteTextFormat)>,
    brush: ID2D1SolidColorBrush,
    base_bitmap: ID2D1Bitmap1,
    base_scale_x: f32,
    base_scale_y: f32,
    surface: HwndSwapChainSurface,
    gpu: GpuContext,
}

#[inline]
fn rgba8_f(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

#[inline]
fn d2d_rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

#[inline]
fn d2d_rrect(left: f32, top: f32, width: f32, height: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(left, top, left + width, top + height),
        radiusX: radius,
        radiusY: radius,
    }
}

#[inline]
fn d2d_ellipse(cx: f32, cy: f32, radius_x: f32, radius_y: f32) -> D2D1_ELLIPSE {
    let mut el = D2D1_ELLIPSE::default();
    el.point.X = cx;
    el.point.Y = cy;
    el.radiusX = radius_x;
    el.radiusY = radius_y;
    el
}

impl OverlayGpuRenderer {
    /// Initializes DXGI Flip-Model surface for `hwnd` and uploads `capture.base_pixmap` once.
    pub(super) fn new(hwnd: HWND, capture: &DesktopCapture) -> Result<Self, String> {
        let gpu = GpuContext::new()?;
        let vw = capture.virtual_bounds.width().max(1) as u32;
        let vh = capture.virtual_bounds.height().max(1) as u32;
        let surface = HwndSwapChainSurface::create_for_hwnd(&gpu, WinHwnd(hwnd), vw, vh)?;

        // SAFETY: Creates a single reusable solid color brush for all vector primitives & text.
        let brush = unsafe {
            surface
                .d2d_context
                .CreateSolidColorBrush(&rgba8_f(0, 0, 0, 1.0), None)
        }
        .map_err(|e| format!("创建 Direct2D SolidColorBrush 失败：{e}"))?;

        let base_bitmap = gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
            &surface.d2d_context,
            capture.base_pixmap.data(),
            capture.base_pixmap.width(),
            capture.base_pixmap.height(),
        )?;
        // SAFETY: Queries uploaded pixel size to support automatic downsampling on legacy FL 9_x GPUs.
        let base_px = unsafe { base_bitmap.GetPixelSize() };
        let base_scale_x = base_px.width as f32 / capture.base_pixmap.width().max(1) as f32;
        let base_scale_y = base_px.height as f32 / capture.base_pixmap.height().max(1) as f32;

        Ok(Self {
            selection_ann_cache: None,
            draft_mosaic_cache: None,
            live_ann_cache: None,
            toolbar_cache: None,
            subbar_cache: None,
            font_dropdown_cache: None,
            inline_text_layout_cache: None,
            scaled_text_layout_cache: None,
            text_formats: Vec::with_capacity(8),
            brush,
            base_bitmap,
            base_scale_x,
            base_scale_y,
            surface,
            gpu,
        })
    }

    #[cfg(test)]
    pub(super) fn backend(&self) -> GpuBackendKind {
        self.gpu.backend
    }

    #[cfg(test)]
    pub(super) fn text_cache_state(&self) -> (bool, bool, bool) {
        (
            self.inline_text_layout_cache.is_some(),
            self.scaled_text_layout_cache.is_some(),
            self.live_ann_cache.is_some(),
        )
    }

    #[inline]
    fn resample_interpolation(&self) -> D2D1_INTERPOLATION_MODE {
        match self.gpu.backend {
            GpuBackendKind::Hardware => D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            GpuBackendKind::Warp => D2D1_INTERPOLATION_MODE_LINEAR,
        }
    }

    fn text_format(
        &mut self,
        font_size_px: f32,
        centered: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let size_key = font_size_px.max(6.0).round();
        let key = (size_key.to_bits(), centered);
        if let Some((_, fmt)) = self.text_formats.iter().find(|(k, _)| *k == key) {
            return Ok(fmt.clone());
        }
        let family_w: Vec<u16> = HUD_FONT_FAMILY
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let locale_w: Vec<u16> = "zh-CN\0".encode_utf16().collect();
        // SAFETY: Both wide strings are null-terminated and outlive the synchronous call.
        let fmt = unsafe {
            self.gpu.dwrite_factory.CreateTextFormat(
                windows::core::PCWSTR(family_w.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_key,
                windows::core::PCWSTR(locale_w.as_ptr()),
            )
        }
        .map_err(|e| format!("创建 DirectWrite 文本格式失败：{e}"))?;
        // SAFETY: Configures alignment and single-line clipping on our owned text format.
        unsafe {
            let _ = fmt.SetTextAlignment(if centered {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        if self.text_formats.len() >= 16 {
            self.text_formats.clear();
        }
        self.text_formats.push((key, fmt.clone()));
        Ok(fmt)
    }

    /// Ensures CPU-side dynamic caches needed for the current frame are populated and uploads
    /// only changed micro-textures to GPU memory before `BeginDraw()`.
    ///
    /// Returns optional pure-GPU vector text scaling parameters when dragging a `TextCorner` handle.
    fn sync_dynamic_caches(
        &mut self,
        state: &mut OverlayState,
    ) -> Result<Option<GpuScaledTextParams>, String> {
        let vw = state.capture.virtual_bounds.width();
        let vh = state.capture.virtual_bounds.height();
        let active_sel =
            if state.selection.is_some() && !matches!(state.mode, InteractionMode::Hover) {
                state.selection
            } else {
                None
            };
        let mut gpu_scaled_text: Option<GpuScaledTextParams> = None;

        // 1. Selection-scoped committed annotations / stitched viewport / incremental pixel draft.
        let has_sel_layer = active_sel.is_some()
            && (state.is_stitched_review()
                || !state.history.items().is_empty()
                || state.active_draft.is_some());
        if has_sel_layer && let Some(sel) = active_sel {
            let is_pixel_draft = matches!(
                state.active_draft,
                Some(Annotation::Mosaic { .. } | Annotation::Eraser { .. })
            );
            if is_pixel_draft {
                let _ = state.advance_draft_mosaic_cache(sel);
                if let Some(dc) = &state.draft_mosaic_cache {
                    let key = DraftMosaicGpuKey {
                        key: dc.key,
                        kind: dc.kind,
                        brush_radius_bits: norm_f32_bits(dc.brush_radius),
                        origin_x: dc.origin_x,
                        origin_y: dc.origin_y,
                        processed_points: dc.processed_points,
                    };
                    let needs_upload = !self
                        .draft_mosaic_cache
                        .as_ref()
                        .is_some_and(|(k, _)| *k == key);
                    if needs_upload {
                        let bmp = self.gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
                            &self.surface.d2d_context,
                            dc.draft_pixmap.data(),
                            dc.draft_pixmap.width(),
                            dc.draft_pixmap.height(),
                        )?;
                        self.draft_mosaic_cache = Some((key, bmp));
                    }
                } else {
                    self.draft_mosaic_cache = None;
                }
            } else {
                self.draft_mosaic_cache = None;
                let _ = state.ensure_committed_selection_cache(sel);
                if let Some(cache) = &state.committed_sel_cache {
                    let key = CommittedSelGpuKey {
                        key: cache.key,
                        rebuild_count: cache.rebuild_count,
                    };
                    let needs_upload = !self
                        .selection_ann_cache
                        .as_ref()
                        .is_some_and(|(k, r, _)| *k == key && *r == cache.local_rect);
                    if needs_upload {
                        let bmp = self.gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
                            &self.surface.d2d_context,
                            cache.pixmap.data(),
                            cache.pixmap.width(),
                            cache.pixmap.height(),
                        )?;
                        self.selection_ann_cache = Some((key, cache.local_rect, bmp));
                    }
                } else {
                    self.selection_ann_cache = None;
                }
            }

            // 1b. Pure-GPU vector scaling during interactive `TextCorner` dragging (zero CPU raster).
            if let Some((layout_key, wrapped_orig, params)) = extract_gpu_scaled_text_drag(state) {
                let needs_layout = !self
                    .scaled_text_layout_cache
                    .as_ref()
                    .is_some_and(|(k, _)| *k == layout_key);
                if needs_layout {
                    let layout = create_dwrite_text_layout(
                        &self.gpu.dwrite_factory,
                        &wrapped_orig,
                        layout_key.orig_fpx,
                        layout_key.bold,
                        layout_key.italic,
                        None,
                        None,
                        Some(layout_key.line_h),
                    )?;
                    self.scaled_text_layout_cache = Some((layout_key, layout));
                }
                gpu_scaled_text = Some(params);
            } else {
                self.scaled_text_layout_cache = None;
            }

            // 1c. Live excluded annotation (dragging/resizing) or non-pixel active draft.
            let ex_idx = state
                .live_excluded_index()
                .filter(|&i| state.inline_text.as_ref().and_then(|ed| ed.editing_index) != Some(i));
            let has_non_pixel_draft = !is_pixel_draft && state.active_draft.is_some();
            if (ex_idx.is_some() && gpu_scaled_text.is_none()) || has_non_pixel_draft {
                let live_key = LiveAnnGpuKey {
                    selection: sel,
                    history_rev: state.history.revision(),
                    excluded_index: ex_idx.filter(|_| gpu_scaled_text.is_none()),
                    has_non_pixel_draft,
                    draft_rev: state.draft_rev,
                    stitched_scroll_key: state.stitched_scroll_key(),
                };
                let needs_upload = !self
                    .live_ann_cache
                    .as_ref()
                    .is_some_and(|(k, _, _)| *k == live_key);
                if needs_upload {
                    if let Some((dst_local, pixmap)) = state.render_live_ann_to_pixmap(sel) {
                        let bmp = self.gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
                            &self.surface.d2d_context,
                            pixmap.data(),
                            pixmap.width(),
                            pixmap.height(),
                        )?;
                        self.live_ann_cache = Some((live_key, dst_local, bmp));
                    } else {
                        self.live_ann_cache = None;
                    }
                }
            } else {
                self.live_ann_cache = None;
            }
        } else {
            self.selection_ann_cache = None;
            self.draft_mosaic_cache = None;
            self.live_ann_cache = None;
            self.scaled_text_layout_cache = None;
        }

        // 2. Inline text body `IDWriteTextLayout` cache (pure GPU vector draw, zero Pixmap upload).
        if let Some(ed) = &state.inline_text {
            let inner_h = ed.inner_viewport_height();
            let scroll_y = ed.vertical_scroll_y();
            let overflows = ed.layout.content_size().1 > inner_h;
            let visible_text = inline_visible_text(ed, scroll_y, inner_h, overflows).into_owned();
            if visible_text.is_empty() {
                self.inline_text_layout_cache = None;
            } else {
                let key = InlineTextLayoutKey {
                    visible_text,
                    font_px: ed.font_px(),
                    bold: ed.bold,
                    italic: ed.italic,
                    width: ed.width,
                    line_h: ed.line_h,
                };
                let needs_layout = !self
                    .inline_text_layout_cache
                    .as_ref()
                    .is_some_and(|(k, _)| *k == key);
                if needs_layout {
                    let layout = create_dwrite_text_layout(
                        &self.gpu.dwrite_factory,
                        &key.visible_text,
                        key.font_px,
                        key.bold,
                        key.italic,
                        None,
                        None,
                        Some(key.line_h),
                    )?;
                    self.inline_text_layout_cache = Some((key, layout));
                }
            }
        } else {
            self.inline_text_layout_cache = None;
        }

        // 3. Toolbar micro-texture cache (translation-invariant across selection moves).
        if let Some(tb) = &state.toolbar_layout {
            let key = ToolbarCacheKey {
                width: tb.bar_rect.width(),
                height: tb.bar_rect.height(),
                scale_bits: norm_f32_bits(tb.scale),
                active_tool: state.active_tool,
                hovered_action: state.hovered_action,
                can_undo: state.history.can_undo(),
                can_redo: state.history.can_redo(),
                is_stitched_review: state.is_stitched_review(),
            };
            let needs_upload = !self.toolbar_cache.as_ref().is_some_and(|c| c.key == key);
            if needs_upload {
                if let Some((pad, pixmap)) = state.render_toolbar_to_pixmap() {
                    let bmp = self.gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
                        &self.surface.d2d_context,
                        pixmap.data(),
                        pixmap.width(),
                        pixmap.height(),
                    )?;
                    self.toolbar_cache = Some(CachedBitmap {
                        key,
                        width: pixmap.width() as i32,
                        height: pixmap.height() as i32,
                        pad,
                        bitmap: bmp,
                    });
                } else {
                    self.toolbar_cache = None;
                }
            }
        } else {
            self.toolbar_cache = None;
        }

        // 4. Contextual style sub-bar micro-texture cache.
        if let Some(sb) = &state.subbar_layout {
            let mon = state.active_monitor_for_selection();
            let subbar_tool = state.subbar_tool();
            let value_label = subbar_tool
                .map(|t| state.tool_sizes.compact_value_label(t, state.pen_kind))
                .unwrap_or_default();
            let preset = subbar_tool.map(|t| state.tool_sizes.nearest_preset(t, state.pen_kind));
            let key = SubBarCacheKey {
                width: sb.bar_rect.width(),
                height: sb.bar_rect.height(),
                pointer_offset_x: sb.pointer_x - sb.bar_rect.left,
                pointer_on_top: sb.pointer_on_top,
                scale_bits: norm_f32_bits(mon.scale()),
                subbar_tool,
                shape_kind: state.shape_kind,
                shape_style: state.shape_style,
                pen_kind: state.pen_kind,
                eraser_mode: state.eraser_mode,
                mosaic_mode: state.mosaic_mode,
                text_bold: state.text_bold,
                text_italic: state.text_italic,
                text_outline: state.text_outline,
                color_idx: state.color_idx,
                value_label,
                preset,
                slider_ratio_bits: norm_f32_bits(state.tool_sizes.mosaic_strength_ratio()),
                hovered_subbar: state.hovered_subbar,
                hovered_slider: state.hovered_slider,
                dragging_slider: state.mode == InteractionMode::DraggingMosaicSlider,
                hovered_font_trigger: state.hovered_font_trigger,
                font_dropdown_open: state.font_dropdown_open,
            };
            let needs_upload = !self.subbar_cache.as_ref().is_some_and(|c| c.key == key);
            if needs_upload {
                if let Some((pad, pixmap)) = state.render_subbar_to_pixmap() {
                    let bmp = self.gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
                        &self.surface.d2d_context,
                        pixmap.data(),
                        pixmap.width(),
                        pixmap.height(),
                    )?;
                    self.subbar_cache = Some(CachedBitmap {
                        key,
                        width: pixmap.width() as i32,
                        height: pixmap.height() as i32,
                        pad,
                        bitmap: bmp,
                    });
                } else {
                    self.subbar_cache = None;
                }
            }
        } else {
            self.subbar_cache = None;
        }

        // 5. Font-size preset dropdown micro-texture cache.
        if let Some((menu_rect, _)) = state.font_dropdown_layout() {
            let mon = state.active_monitor_for_selection();
            let key = FontDropdownCacheKey {
                width: menu_rect.width(),
                height: menu_rect.height(),
                scale_bits: norm_f32_bits(mon.scale()),
                font_size_dp_bits: norm_f32_bits(state.tool_sizes.font_size_dp),
                hovered_font_preset: state.hovered_font_preset,
            };
            let needs_upload = !self
                .font_dropdown_cache
                .as_ref()
                .is_some_and(|c| c.key == key);
            if needs_upload {
                if let Some((pad, pixmap)) = state.render_font_dropdown_to_pixmap() {
                    let bmp = self.gpu.upload_premultiplied_rgba8_to_d2d_bitmap(
                        &self.surface.d2d_context,
                        pixmap.data(),
                        pixmap.width(),
                        pixmap.height(),
                    )?;
                    self.font_dropdown_cache = Some(CachedBitmap {
                        key,
                        width: pixmap.width() as i32,
                        height: pixmap.height() as i32,
                        pad,
                        bitmap: bmp,
                    });
                } else {
                    self.font_dropdown_cache = None;
                }
            }
        } else {
            self.font_dropdown_cache = None;
        }

        let _ = (vw, vh);
        Ok(gpu_scaled_text)
    }

    /// Renders a complete clean frame on the GPU and presents via DXGI Flip-Model.
    pub(super) fn render_frame(
        &mut self,
        state: &mut OverlayState,
        sync_interval: u32,
    ) -> Result<(), OverlayRenderError> {
        let gpu_scaled_text = self
            .sync_dynamic_caches(state)
            .map_err(OverlayRenderError::Other)?;

        let ox = state.capture.virtual_bounds.left;
        let oy = state.capture.virtual_bounds.top;
        let vw = state.capture.virtual_bounds.width();
        let vh = state.capture.virtual_bounds.height();
        let vwf = vw as f32;
        let vhf = vh as f32;
        let mon = state.active_monitor_for_selection();
        let s = mon.scale();
        let interp = self.resample_interpolation();
        let is_stitched = state.is_stitched_review();

        let active_rect = match state.mode {
            InteractionMode::Hover => Some(state.hover_snap_rect),
            _ => state.selection,
        };
        let active_local = active_rect
            .map(|r| {
                r.offset_by(-ox, -oy)
                    .clamp_to(ScreenRect::new(0, 0, vw, vh))
            })
            .filter(|r| !r.is_empty());

        let active_toast_msg = state
            .toast_message
            .as_ref()
            .and_then(|(msg, until)| (Instant::now() < *until).then(|| msg.clone()));
        if active_toast_msg.is_none() {
            state.toast_message = None;
        }
        let active_size_hud = state
            .size_hud
            .as_ref()
            .and_then(|(label, until)| (Instant::now() < *until).then(|| label.clone()));
        if active_size_hud.is_none() && state.size_hud.is_some() {
            state.clear_size_hud();
        }

        // Pre-resolve DirectWrite text formats before BeginDraw so no fallible work runs mid-draw.
        let badge_fmt = self
            .text_format(12.0 * s, true)
            .map_err(OverlayRenderError::Other)?;
        let tooltip_fmt = self
            .text_format(11.5 * s, true)
            .map_err(OverlayRenderError::Other)?;
        let toast_fmt = self
            .text_format(12.5 * s, true)
            .map_err(OverlayRenderError::Other)?;
        let mag_val_fmt = self
            .text_format(10.8 * s, false)
            .map_err(OverlayRenderError::Other)?;
        let mag_hint_fmt = self
            .text_format(10.0 * s, false)
            .map_err(OverlayRenderError::Other)?;

        let dc = self.surface.d2d_context.clone();
        let brush = self.brush.clone();

        // SAFETY: All Direct2D drawing commands execute strictly between `BeginDraw` and `EndDraw`
        // on the UI thread owning `self.surface`.
        unsafe {
            dc.BeginDraw();
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            // 1. Base virtual desktop texture (or slate backdrop in stitched review mode).
            if is_stitched {
                dc.Clear(Some(&rgba8_f(18, 24, 38, 1.0)));
            } else {
                let dst = d2d_rect(0.0, 0.0, vwf, vhf);
                let src = d2d_rect(0.0, 0.0, vwf * self.base_scale_x, vhf * self.base_scale_y);
                let bg_interp = if (self.base_scale_x - 1.0).abs() < 1e-4
                    && (self.base_scale_y - 1.0).abs() < 1e-4
                {
                    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
                } else {
                    interp
                };
                dc.DrawBitmap(
                    &self.base_bitmap,
                    Some(&dst),
                    1.0,
                    bg_interp,
                    Some(&src),
                    None,
                );

                // 2. Four strictly disjoint GPU dim strips carving out `active_local` (0 ghosting).
                brush.SetColor(&rgba8_f(15, 23, 42, 0.46));
                if let Some(local) = active_local {
                    let lt = local.top as f32;
                    let lb = local.bottom as f32;
                    let ll = local.left as f32;
                    let lr = local.right as f32;
                    if local.top > 0 {
                        dc.FillRectangle(&d2d_rect(0.0, 0.0, vwf, lt), &brush);
                    }
                    if local.bottom < vh {
                        dc.FillRectangle(&d2d_rect(0.0, lb, vwf, vhf), &brush);
                    }
                    if local.left > 0 {
                        dc.FillRectangle(&d2d_rect(0.0, lt, ll, lb), &brush);
                    }
                    if local.right < vw {
                        dc.FillRectangle(&d2d_rect(lr, lt, vwf, lb), &brush);
                    }
                } else {
                    dc.FillRectangle(&d2d_rect(0.0, 0.0, vwf, vhf), &brush);
                }
            }

            // 3. Selection content: cached annotations, incremental mosaic/eraser draft, live draft,
            //    stitched scrollbar thumb, hover hints, and selected annotation Figma handles.
            if let Some(sel) = active_rect
                && let Some(local) = active_local
            {
                if state.selection.is_some() && !matches!(state.mode, InteractionMode::Hover) {
                    if let Some((key, bmp)) = &self.draft_mosaic_cache {
                        let dst = d2d_rect(
                            local.left as f32,
                            local.top as f32,
                            local.right as f32,
                            local.bottom as f32,
                        );
                        if let Some(sv) = &state.stitched_view {
                            let bmp_px = bmp.GetPixelSize();
                            let frac_y = (sv.scroll_y - key.origin_y as f32).max(0.0);
                            let src_w = (local.width() as f32 / sv.view_scale)
                                .min(bmp_px.width as f32)
                                .max(1.0);
                            let src_h = (local.height() as f32 / sv.view_scale)
                                .min((bmp_px.height as f32 - frac_y).max(1.0))
                                .max(1.0);
                            let src = d2d_rect(0.0, frac_y, src_w, frac_y + src_h);
                            dc.DrawBitmap(bmp, Some(&dst), 1.0, interp, Some(&src), None);
                        } else {
                            dc.DrawBitmap(bmp, Some(&dst), 1.0, interp, None, None);
                        }
                    } else if let Some((_, cache_rect, bmp)) = &self.selection_ann_cache {
                        let dst = d2d_rect(
                            cache_rect.left as f32,
                            cache_rect.top as f32,
                            cache_rect.right as f32,
                            cache_rect.bottom as f32,
                        );
                        dc.DrawBitmap(bmp, Some(&dst), 1.0, interp, None, None);
                    }

                    if let Some((_, live_rect, live_bmp)) = &self.live_ann_cache {
                        let clip = d2d_rect(
                            local.left as f32,
                            local.top as f32,
                            local.right as f32,
                            local.bottom as f32,
                        );
                        dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                        let dst = d2d_rect(
                            live_rect.left as f32,
                            live_rect.top as f32,
                            live_rect.right as f32,
                            live_rect.bottom as f32,
                        );
                        dc.DrawBitmap(live_bmp, Some(&dst), 1.0, interp, None, None);
                        dc.PopAxisAlignedClip();
                    }

                    if let (Some(st), Some((_, layout))) =
                        (&gpu_scaled_text, &self.scaled_text_layout_cache)
                    {
                        let clip = d2d_rect(
                            local.left as f32,
                            local.top as f32,
                            local.right as f32,
                            local.bottom as f32,
                        );
                        dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                        set_dc_scale_around(&dc, st.lx, st.ly, st.total_scale);
                        draw_text_layout_with_outline_d2d(
                            &dc,
                            &brush,
                            layout,
                            st.lx,
                            st.ly,
                            st.fg,
                            st.outline,
                            st.light_shadow,
                        );
                        reset_dc_transform(&dc);
                        dc.PopAxisAlignedClip();
                    }

                    // Stitched review scrollbar thumb.
                    if let Some(sv) = &state.stitched_view
                        && sv.max_scroll_y > 0.5
                    {
                        let track_w = (6.0 * s).round().max(4.0);
                        let track_pad = (4.0 * s).round();
                        let track_h = (local.height() as f32 - track_pad * 2.0).max(24.0);
                        let visible_frac = ((local.height() as f32 / sv.view_scale)
                            / (sv.pixmap.height() as f32))
                            .clamp(0.08, 1.0);
                        let thumb_h = (track_h * visible_frac).max(28.0 * s).min(track_h);
                        let progress = (sv.scroll_y / sv.max_scroll_y).clamp(0.0, 1.0);
                        let thumb_y = local.top as f32 + track_pad + (track_h - thumb_h) * progress;
                        let thumb_x = local.right as f32 - track_pad - track_w;
                        brush.SetColor(&rgba8_f(15, 23, 42, 130.0 / 255.0));
                        dc.FillRoundedRectangle(
                            &d2d_rrect(thumb_x, thumb_y, track_w, thumb_h, track_w * 0.5),
                            &brush,
                        );
                    }

                    draw_hovered_text_hint_d2d(&dc, &brush, state, s);
                    draw_hovered_eraser_hint_d2d(&dc, &brush, state, s);
                    draw_selected_annotation_overlay_d2d(&dc, &brush, state, sel, s);
                }

                // 4. Crisp 1px thin black selection border (#000000) — NO outer white halo, NO blue frame.
                let border_w = (1.0 * s).max(1.0);
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                brush.SetColor(&rgba8_f(0, 0, 0, 1.0));
                dc.DrawRectangle(
                    &d2d_rect(
                        local.left as f32 + 0.5,
                        local.top as f32 + 0.5,
                        (local.right as f32 - 0.5).max(local.left as f32 + 1.5),
                        (local.bottom as f32 - 0.5).max(local.top as f32 + 1.5),
                    ),
                    &brush,
                    border_w,
                    None,
                );
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

                // 5. Refined 8-direction white/black-bordered handles (desktop capture mode only).
                if !is_stitched
                    && state.selection.is_some()
                    && !matches!(
                        state.mode,
                        InteractionMode::Hover | InteractionMode::DraggingSelection { .. }
                    )
                {
                    let stroke_w = (1.25 * s).max(1.0);
                    for handle in ResizeHandle::ALL {
                        let (hx, hy) = handle.anchor_point(sel);
                        let lx = (hx - ox) as f32;
                        let ly = (hy - oy) as f32;
                        let (hw, hh, hr) = match handle {
                            ResizeHandle::North | ResizeHandle::South => {
                                (10.0 * s, 3.0 * s, 1.5 * s)
                            }
                            ResizeHandle::East | ResizeHandle::West => (3.0 * s, 10.0 * s, 1.5 * s),
                            ResizeHandle::NorthWest
                            | ResizeHandle::NorthEast
                            | ResizeHandle::SouthEast
                            | ResizeHandle::SouthWest => (6.0 * s, 6.0 * s, 1.5 * s),
                        };
                        let hx0 = lx - hw * 0.5;
                        let hy0 = ly - hh * 0.5;
                        brush.SetColor(&rgba8_f(15, 23, 42, 42.0 / 255.0));
                        dc.FillRoundedRectangle(
                            &d2d_rrect(
                                hx0 - 0.4 * s,
                                hy0 + 0.75 * s,
                                hw + 0.8 * s,
                                hh + 0.8 * s,
                                hr + 0.4 * s,
                            ),
                            &brush,
                        );
                        brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
                        dc.FillRoundedRectangle(&d2d_rrect(hx0, hy0, hw, hh, hr), &brush);
                        brush.SetColor(&rgba8_f(0, 0, 0, 1.0));
                        dc.DrawRoundedRectangle(
                            &d2d_rrect(hx0, hy0, hw, hh, hr),
                            &brush,
                            stroke_w,
                            None,
                        );
                    }
                }
            }

            // 6. Canvas-native inline text editor (pure GPU DirectWrite vector draw + D2D chrome).
            if let Some(ed) = &state.inline_text {
                draw_inline_text_d2d(
                    &dc,
                    &brush,
                    ed,
                    state.hovered_inline_border
                        || matches!(state.mode, InteractionMode::DraggingInlineText { .. }),
                    self.inline_text_layout_cache.as_ref().map(|(_, l)| l),
                    ox,
                    oy,
                    s,
                );
            }

            // 7. Live brush / eraser / number badge cursor preview ring.
            draw_cursor_tool_preview_d2d(&dc, &brush, state, ox, oy, s);

            // 8. Selection dimensions badge (`W × H`).
            if let Some(sel) = active_rect {
                let (label, rect) = state.compute_size_badge_rect(sel, mon);
                draw_pill_with_text_d2d(
                    &dc,
                    &brush,
                    &badge_fmt,
                    &label,
                    rect.offset_by(-ox, -oy),
                    5.5 * s,
                    rgba8_f(15, 23, 42, 224.0 / 255.0),
                    Some(rgba8_f(255, 255, 255, 36.0 / 255.0)),
                    s,
                );
            }

            // 9. Cached floating toolbar, style sub-bar, font-size dropdown & tooltip.
            if let (Some(tb), Some(cache)) = (&state.toolbar_layout, &self.toolbar_cache) {
                let dst_left = (tb.bar_rect.left - ox - cache.pad) as f32;
                let dst_top = (tb.bar_rect.top - oy - cache.pad) as f32;
                let dst = d2d_rect(
                    dst_left,
                    dst_top,
                    dst_left + cache.width as f32,
                    dst_top + cache.height as f32,
                );
                dc.DrawBitmap(&cache.bitmap, Some(&dst), 1.0, interp, None, None);

                if let Some(act) = state.hovered_action {
                    let is_disabled = match act {
                        ToolbarAction::Undo => !state.history.can_undo(),
                        ToolbarAction::Redo => !state.history.can_redo(),
                        ToolbarAction::ScrollCapture => is_stitched,
                        _ => false,
                    };
                    if !is_disabled && let Some(btn) = tb.buttons.iter().find(|b| b.action == act) {
                        let tip_rect = state
                            .compute_tooltip_rect(act.tooltip(), btn.rect, tb.scale)
                            .offset_by(-ox, -oy);
                        draw_pill_with_text_d2d(
                            &dc,
                            &brush,
                            &tooltip_fmt,
                            act.tooltip(),
                            tip_rect,
                            6.0 * tb.scale,
                            rgba8_f(15, 23, 42, 232.0 / 255.0),
                            Some(rgba8_f(255, 255, 255, 36.0 / 255.0)),
                            tb.scale,
                        );
                    }
                }
            }
            if let (Some(sb), Some(cache)) = (&state.subbar_layout, &self.subbar_cache) {
                let dst_left = (sb.bar_rect.left - ox - cache.pad) as f32;
                let dst_top = (sb.bar_rect.top - oy - cache.pad) as f32;
                let dst = d2d_rect(
                    dst_left,
                    dst_top,
                    dst_left + cache.width as f32,
                    dst_top + cache.height as f32,
                );
                dc.DrawBitmap(&cache.bitmap, Some(&dst), 1.0, interp, None, None);
            }
            if let (Some((menu_rect, _)), Some(cache)) =
                (state.font_dropdown_layout(), &self.font_dropdown_cache)
            {
                let dst_left = (menu_rect.left - ox - cache.pad) as f32;
                let dst_top = (menu_rect.top - oy - cache.pad) as f32;
                let dst = d2d_rect(
                    dst_left,
                    dst_top,
                    dst_left + cache.width as f32,
                    dst_top + cache.height as f32,
                );
                dc.DrawBitmap(&cache.bitmap, Some(&dst), 1.0, interp, None, None);
            }

            // 10. GPU hardware nearest-neighbor magnifier (zero CPU pixel loop).
            if matches!(
                state.mode,
                InteractionMode::Hover
                    | InteractionMode::DraggingSelection { .. }
                    | InteractionMode::ResizingSelection { .. }
            ) {
                draw_magnifier_d2d(
                    &dc,
                    &brush,
                    &self.base_bitmap,
                    self.base_scale_x,
                    self.base_scale_y,
                    &mag_val_fmt,
                    &mag_hint_fmt,
                    state,
                );
            }

            // 11. Wheel-sizing HUD capsule & transient toast.
            if let Some(label) = active_size_hud {
                let (hud_mon, hud_rect) = state.compute_size_hud_rect(&label);
                draw_pill_with_text_d2d(
                    &dc,
                    &brush,
                    &badge_fmt,
                    &label,
                    hud_rect.offset_by(-ox, -oy),
                    6.0 * hud_mon.scale(),
                    rgba8_f(15, 23, 42, 224.0 / 255.0),
                    Some(rgba8_f(255, 255, 255, 38.0 / 255.0)),
                    hud_mon.scale(),
                );
            }
            if let Some(msg) = active_toast_msg {
                let rect = state.compute_toast_rect(&msg).offset_by(-ox, -oy);
                draw_pill_with_text_d2d(
                    &dc,
                    &brush,
                    &toast_fmt,
                    &msg,
                    rect,
                    8.0 * s,
                    rgba8_f(15, 23, 42, 236.0 / 255.0),
                    None,
                    s,
                );
            }

            // 12. Commit frame and present via DXGI Flip-Model.
            if let Err(err) = dc.EndDraw(None, None) {
                if GpuContext::is_device_lost_or_recreate(&err) {
                    return Err(OverlayRenderError::DeviceLost(err.to_string()));
                }
                return Err(OverlayRenderError::Other(format!(
                    "Direct2D EndDraw 失败：{err}"
                )));
            }
        }

        if let Err(err) = self.surface.present(sync_interval) {
            if GpuContext::is_device_lost_or_recreate(&err) {
                return Err(OverlayRenderError::DeviceLost(err.to_string()));
            }
            return Err(OverlayRenderError::Other(format!(
                "DXGI Present 失败：{err}"
            )));
        }
        Ok(())
    }
}

impl Drop for OverlayGpuRenderer {
    fn drop(&mut self) {
        self.selection_ann_cache = None;
        self.draft_mosaic_cache = None;
        self.live_ann_cache = None;
        self.toolbar_cache = None;
        self.subbar_cache = None;
        self.font_dropdown_cache = None;
        self.inline_text_layout_cache = None;
        self.scaled_text_layout_cache = None;
        self.text_formats.clear();
    }
}

unsafe fn draw_soft_shadow_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rect: D2D_RECT_F,
    radius: f32,
    scale: f32,
) {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    unsafe {
        brush.SetColor(&rgba8_f(15, 23, 42, 0.06));
        dc.FillRoundedRectangle(
            &d2d_rrect(
                rect.left - 4.0 * scale,
                rect.top + 4.0 * scale,
                width + 8.0 * scale,
                height + 8.0 * scale,
                radius + 3.0 * scale,
            ),
            brush,
        );
        brush.SetColor(&rgba8_f(15, 23, 42, 0.10));
        dc.FillRoundedRectangle(
            &d2d_rrect(
                rect.left - 1.5 * scale,
                rect.top + 2.0 * scale,
                width + 3.0 * scale,
                height + 3.0 * scale,
                radius + 1.5 * scale,
            ),
            brush,
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_pill_with_text_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
    text: &str,
    rect_local: ScreenRect,
    radius: f32,
    bg: D2D1_COLOR_F,
    border: Option<D2D1_COLOR_F>,
    scale: f32,
) {
    let lx = rect_local.left as f32;
    let ly = rect_local.top as f32;
    let w = rect_local.width() as f32;
    let h = rect_local.height() as f32;
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    unsafe {
        draw_soft_shadow_d2d(dc, brush, d2d_rect(lx, ly, lx + w, ly + h), radius, scale);
        brush.SetColor(&bg);
        dc.FillRoundedRectangle(&d2d_rrect(lx, ly, w, h, radius), brush);
        if let Some(bc) = border {
            brush.SetColor(&bc);
            dc.DrawRoundedRectangle(
                &d2d_rrect(
                    lx + 0.5,
                    ly + 0.5,
                    (w - 1.0).max(1.0),
                    (h - 1.0).max(1.0),
                    radius,
                ),
                brush,
                (1.0 * scale).max(1.0),
                None,
            );
        }
        let text_w: Vec<u16> = text.encode_utf16().collect();
        brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
        dc.DrawText(
            &text_w,
            fmt,
            &d2d_rect(lx, ly, lx + w, ly + h),
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn extract_gpu_scaled_text_drag(
    state: &OverlayState,
) -> Option<(ScaledTextLayoutKey, String, GpuScaledTextParams)> {
    let InteractionMode::DraggingAnnotationHandle {
        index,
        handle: AnnotationHandle::TextCorner(_),
        orig:
            Annotation::Text {
                origin: orig_origin,
                content: orig_content,
                font_size: orig_fs,
                bold: orig_bold,
                italic: orig_italic,
                color: orig_color,
                outline: orig_outline,
            },
        ..
    } = &state.mode
    else {
        return None;
    };
    if state.selected_index != Some(*index)
        || state.inline_text.as_ref().and_then(|ed| ed.editing_index) == Some(*index)
        || orig_content.trim().is_empty()
    {
        return None;
    }
    let Some(Annotation::Text {
        origin: cur_origin,
        font_size: cur_fs,
        ..
    }) = state.history.items().get(*index)
    else {
        return None;
    };
    let orig_fpx = orig_fs
        .round()
        .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32) as i32;
    let orig_max_w = text_max_width_for_clip(*orig_origin, state.annotation_clip_rect());
    let line_h = dwrite_measure_font_line_height(orig_fpx, *orig_bold, *orig_italic);
    let (wrapped_orig, _, _) =
        wrap_text_for_annotation(orig_content, orig_fpx, *orig_bold, *orig_italic, orig_max_w);
    let view_scale = state.stitched_view.as_ref().map_or(1.0, |sv| sv.view_scale);
    let total_scale = (*cur_fs / orig_fs.max(1.0)).clamp(0.1, 16.0) * view_scale;
    let (lx, ly) = state.ann_to_local_f32(cur_origin.0, cur_origin.1);
    let fg = rgba8_f(
        orig_color.r,
        orig_color.g,
        orig_color.b,
        f32::from(orig_color.a) / 255.0,
    );
    let outline = if *orig_outline {
        let halo_r = if orig_fpx >= 30 { 2 } else { 1 };
        let halo_color = if orig_color.is_very_light() {
            rgba8_f(15, 23, 42, 235.0 / 255.0)
        } else {
            rgba8_f(255, 255, 255, 240.0 / 255.0)
        };
        Some((halo_color, halo_r))
    } else {
        None
    };
    let light_shadow = !*orig_outline && orig_color.is_very_light();

    Some((
        ScaledTextLayoutKey {
            content: orig_content.clone(),
            orig_fpx,
            bold: *orig_bold,
            italic: *orig_italic,
            orig_max_width: orig_max_w,
            line_h,
        },
        wrapped_orig,
        GpuScaledTextParams {
            lx,
            ly,
            total_scale,
            fg,
            outline,
            light_shadow,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_inline_text_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    ed: &InlineTextEditor,
    drag_active: bool,
    text_layout: Option<&IDWriteTextLayout>,
    ox: i32,
    oy: i32,
    s: f32,
) {
    let lx = (ed.origin_x - ox) as f32;
    let ly = (ed.origin_y - oy) as f32;
    let w = ed.width as f32;
    let h = ed.height as f32;
    let tx = (ed.origin_x + TEXT_EDIT_MARGIN_X_PX - ox) as f32;
    let ty = (ed.origin_y + TEXT_EDIT_PAD_Y_PX - oy) as f32;
    let radius = 2.0 * s;
    let inner_h = ed.inner_viewport_height();
    let scroll_y = ed.vertical_scroll_y();
    let clip_y_range = |ry: i32, rh: i32| -> Option<(i32, i32)> {
        let y0 = (ry - scroll_y).max(0);
        let y1 = (ry + rh - scroll_y).min(inner_h);
        (y1 > y0).then_some((y0, y1 - y0))
    };

    unsafe {
        let inner_clip = d2d_rect(lx, ly, lx + w, ly + h);
        dc.PushAxisAlignedClip(&inner_clip, D2D1_ANTIALIAS_MODE_ALIASED);

        // 1. Neutral slate selection highlight (zero high-saturation blue).
        if ed.preedit_range.is_none()
            && let Some((sel_lo, sel_hi)) = ed.draft.selection_range()
        {
            brush.SetColor(&rgba8_f(15, 23, 42, 0.18));
            for (rx, ry, rw, rh) in ed.layout.selection_rects(sel_lo, sel_hi) {
                if let Some((cy, ch)) = clip_y_range(ry, rh) {
                    dc.FillRectangle(
                        &d2d_rect(
                            tx + rx as f32,
                            ty + cy as f32,
                            tx + rx as f32 + rw as f32,
                            ty + cy as f32 + ch as f32,
                        ),
                        brush,
                    );
                }
            }
        }

        // 2. Pure GPU DirectWrite vector text body (shares `draw_text_layout_with_outline_d2d`
        //    with offscreen PNG exports — supports color Emoji + live outline with 0 uploads).
        if let Some(layout) = text_layout {
            let fpx = ed.font_px();
            let fg = rgba8_f(
                ed.color.r,
                ed.color.g,
                ed.color.b,
                f32::from(ed.color.a) / 255.0,
            );
            let outline = if ed.outline {
                let halo_r = if fpx >= 30 { 2 } else { 1 };
                let halo_color = if ed.color.is_very_light() {
                    rgba8_f(15, 23, 42, 235.0 / 255.0)
                } else {
                    rgba8_f(255, 255, 255, 240.0 / 255.0)
                };
                Some((halo_color, halo_r))
            } else {
                None
            };
            let light_shadow = !ed.outline && ed.color.is_very_light();
            draw_text_layout_with_outline_d2d(dc, brush, layout, tx, ty, fg, outline, light_shadow);
        }

        // 3. Active IME composition underline (neutral thin dark stroke).
        if let Some((pre_lo, pre_hi)) = ed.preedit_range {
            let ul_h = (1.0 * s).max(1.0);
            let ul_hi_i = ul_h.ceil() as i32;
            brush.SetColor(&rgba8_f(0, 0, 0, 0.78));
            for (rx, ry, rw, rh) in ed.layout.selection_rects(pre_lo, pre_hi) {
                let ul_y = ry + rh - 2 - scroll_y;
                if ul_y >= 0 && ul_y.saturating_add(ul_hi_i) <= inner_h {
                    dc.FillRectangle(
                        &d2d_rect(
                            tx + rx as f32,
                            ty + ul_y as f32,
                            tx + rx as f32 + rw as f32,
                            ty + ul_y as f32 + ul_h,
                        ),
                        brush,
                    );
                }
            }
        }

        // 4. Crisp 1.5px pure-black caret with subtle 0.8px white halo for dark-background legibility.
        if ed.caret_visible {
            let (cx, cy) = ed.layout.caret_point(ed.visual_caret);
            let raw_h = (ed.line_h - 2).max(12);
            if let Some((vis_y, vis_h)) = clip_y_range(cy + 1, raw_h) {
                let caret_w = 1.5_f32;
                let caret_x = tx + cx as f32 - 0.75;
                let caret_y = ty + vis_y as f32;
                let caret_h = vis_h as f32;
                brush.SetColor(&rgba8_f(255, 255, 255, 0.55));
                dc.FillRectangle(
                    &d2d_rect(
                        caret_x - 0.8,
                        caret_y - 0.4,
                        caret_x + caret_w + 0.8,
                        caret_y + caret_h + 0.4,
                    ),
                    brush,
                );
                brush.SetColor(&rgba8_f(0, 0, 0, 1.0));
                dc.FillRectangle(
                    &d2d_rect(caret_x, caret_y, caret_x + caret_w, caret_y + caret_h),
                    brush,
                );
            }
        }

        dc.PopAxisAlignedClip();

        // 5. Crisp 1px thin black outer border matching the screenshot selection frame.
        brush.SetColor(&rgba8_f(0, 0, 0, if drag_active { 0.95 } else { 0.72 }));
        dc.DrawRoundedRectangle(
            &d2d_rrect(lx - 0.5, ly - 0.5, w + 1.0, h + 1.0, radius),
            brush,
            (1.0 * s).max(1.0),
            None,
        );
    }
}

unsafe fn draw_hovered_text_hint_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    state: &OverlayState,
    s: f32,
) {
    let Some(idx) = state.hovered_text_index else {
        return;
    };
    if Some(idx) == state.selected_index
        || state.inline_text.as_ref().and_then(|ed| ed.editing_index) == Some(idx)
    {
        return;
    }
    let Some(Annotation::Text {
        origin,
        content,
        font_size,
        bold,
        italic,
        ..
    }) = state.history.items().get(idx)
    else {
        return;
    };
    let max_w = text_max_width_for_clip(*origin, state.annotation_clip_rect());
    let bounds = text_annotation_bounds(*origin, content, *font_size, *bold, *italic, max_w);
    let (lx0, ly0) = state.ann_to_local_f32(bounds.left as f32, bounds.top as f32);
    let (lx1, ly1) = state.ann_to_local_f32(bounds.right as f32, bounds.bottom as f32);
    unsafe {
        brush.SetColor(&rgba8_f(0, 0, 0, 0.35));
        dc.DrawRoundedRectangle(
            &d2d_rrect(
                lx0 - 0.5,
                ly0 - 0.5,
                (lx1 - lx0).max(12.0) + 1.0,
                (ly1 - ly0).max(12.0) + 1.0,
                3.0 * s,
            ),
            brush,
            (1.0 * s).max(1.0),
            None,
        );
    }
}

unsafe fn draw_hovered_eraser_hint_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    state: &OverlayState,
    s: f32,
) {
    if state.active_tool != Some(AnnotationTool::Eraser) || state.eraser_mode != EraserMode::Object
    {
        return;
    }
    let Some(idx) = state.hovered_eraser_index else {
        return;
    };
    let Some(ann) = state.history.items().get(idx) else {
        return;
    };
    let red_stroke = rgba8_f(239, 68, 68, 200.0 / 255.0);
    let red_tint = rgba8_f(239, 68, 68, 18.0 / 255.0);
    let stroke_w = (1.0 * s).max(1.0);
    unsafe {
        match ann {
            Annotation::Shape {
                kind: ShapeKind::Ellipse,
                rect,
                ..
            } => {
                let (lx0, ly0) = state.ann_to_local_f32(rect.left as f32, rect.top as f32);
                let (lx1, ly1) = state.ann_to_local_f32(rect.right as f32, rect.bottom as f32);
                let rx = ((lx1 - lx0).max(4.0) + 4.0) * 0.5;
                let ry = ((ly1 - ly0).max(4.0) + 4.0) * 0.5;
                let el = d2d_ellipse(lx0 - 2.0 + rx, ly0 - 2.0 + ry, rx, ry);
                brush.SetColor(&red_tint);
                dc.FillEllipse(&el, brush);
                brush.SetColor(&red_stroke);
                dc.DrawEllipse(&el, brush, stroke_w, None);
            }
            Annotation::NumberBadge { center, radius, .. } => {
                let (cx, cy) = state.ann_to_local_f32(center.0, center.1);
                let vr = if let Some(sv) = &state.stitched_view {
                    radius * sv.view_scale
                } else {
                    *radius
                };
                let el = d2d_ellipse(cx, cy, vr + 4.0 * s, vr + 4.0 * s);
                brush.SetColor(&red_tint);
                dc.FillEllipse(&el, brush);
                brush.SetColor(&red_stroke);
                dc.DrawEllipse(&el, brush, stroke_w, None);
            }
            other => {
                if let Some(local_box) = state.annotation_dirty_rect_local(other) {
                    let inset = (12.0 * s).round() as i32;
                    let ix = inset.min(local_box.width() / 4);
                    let iy = inset.min(local_box.height() / 4);
                    let r = ScreenRect::new(
                        local_box.left + ix,
                        local_box.top + iy,
                        local_box.right - ix,
                        local_box.bottom - iy,
                    );
                    if r.width() >= 4 && r.height() >= 4 {
                        let rr = d2d_rrect(
                            r.left as f32,
                            r.top as f32,
                            r.width() as f32,
                            r.height() as f32,
                            3.0 * s,
                        );
                        brush.SetColor(&red_tint);
                        dc.FillRoundedRectangle(&rr, brush);
                        brush.SetColor(&red_stroke);
                        dc.DrawRoundedRectangle(&rr, brush, stroke_w, None);
                    }
                }
            }
        }
    }
}

unsafe fn draw_selected_annotation_overlay_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    state: &OverlayState,
    sel: ScreenRect,
    s: f32,
) {
    let Some(sel_idx) = state.selected_index else {
        return;
    };
    if state.inline_text.as_ref().and_then(|ed| ed.editing_index) == Some(sel_idx) {
        return;
    }
    let Some(ann) = state.history.items().get(sel_idx) else {
        return;
    };
    let ox = state.capture.virtual_bounds.left;
    let oy = state.capture.virtual_bounds.top;
    let vp_local = ScreenRect::new(
        sel.left - ox - 14,
        sel.top - oy - 14,
        sel.right - ox + 14,
        sel.bottom - oy + 14,
    );
    let sel_border = rgba8_f(51, 112, 255, 184.0 / 255.0);
    let handle_border = rgba8_f(51, 112, 255, 1.0);
    let shadow = rgba8_f(15, 23, 42, 42.0 / 255.0);
    let sel_border_w = (1.0 * s).max(1.0);
    let handle_stroke_w = (1.25 * s).max(1.0);

    let draw_square = |lx: f32, ly: f32| {
        if !vp_local.contains(lx.round() as i32, ly.round() as i32) {
            return;
        }
        let sz = 6.0 * s;
        let hr = 1.5 * s;
        let hx0 = lx - sz * 0.5;
        let hy0 = ly - sz * 0.5;
        unsafe {
            brush.SetColor(&shadow);
            dc.FillRoundedRectangle(
                &d2d_rrect(
                    hx0 - 0.4 * s,
                    hy0 + 0.75 * s,
                    sz + 0.8 * s,
                    sz + 0.8 * s,
                    hr + 0.4 * s,
                ),
                brush,
            );
            brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
            dc.FillRoundedRectangle(&d2d_rrect(hx0, hy0, sz, sz, hr), brush);
            brush.SetColor(&handle_border);
            dc.DrawRoundedRectangle(
                &d2d_rrect(hx0, hy0, sz, sz, hr),
                brush,
                handle_stroke_w,
                None,
            );
        }
    };

    let draw_dot = |lx: f32, ly: f32, r: f32| {
        if !vp_local.contains(lx.round() as i32, ly.round() as i32) {
            return;
        }
        unsafe {
            brush.SetColor(&shadow);
            dc.FillEllipse(
                &d2d_ellipse(lx, ly + 0.75 * s, r + 0.8 * s, r + 0.8 * s),
                brush,
            );
            let el = d2d_ellipse(lx, ly, r, r);
            brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
            dc.FillEllipse(&el, brush);
            brush.SetColor(&handle_border);
            dc.DrawEllipse(&el, brush, handle_stroke_w, None);
        }
    };

    unsafe {
        match ann {
            Annotation::Arrow { start, end, .. } => {
                let (sx, sy) = state.ann_to_local_f32(start.0, start.1);
                let (ex, ey) = state.ann_to_local_f32(end.0, end.1);
                let hr = (3.5 * s).max(3.2);
                draw_dot(sx, sy, hr);
                draw_dot(ex, ey, hr);
            }
            Annotation::Shape { rect, .. } => {
                let (lx0, ly0) = state.ann_to_local_f32(rect.left as f32, rect.top as f32);
                let (lx1, ly1) = state.ann_to_local_f32(rect.right as f32, rect.bottom as f32);
                brush.SetColor(&sel_border);
                dc.DrawRoundedRectangle(
                    &d2d_rrect(
                        lx0 - 0.5,
                        ly0 - 0.5,
                        (lx1 - lx0).max(1.0) + 1.0,
                        (ly1 - ly0).max(1.0) + 1.0,
                        2.0 * s,
                    ),
                    brush,
                    sel_border_w,
                    None,
                );
                for h in ResizeHandle::ALL {
                    let (ax, ay) = h.anchor_point(*rect);
                    let (hx, hy) = state.ann_to_local_f32(ax as f32, ay as f32);
                    draw_square(hx, hy);
                }
            }
            Annotation::Pen {
                points,
                stroke_width,
                ..
            } => {
                if !points.is_empty() {
                    let mut min_x = points[0].0;
                    let mut max_x = points[0].0;
                    let mut min_y = points[0].1;
                    let mut max_y = points[0].1;
                    for &(px, py) in points {
                        min_x = min_x.min(px);
                        max_x = max_x.max(px);
                        min_y = min_y.min(py);
                        max_y = max_y.max(py);
                    }
                    let pad = (stroke_width * 0.5).max(4.0);
                    let (lx0, ly0) = state.ann_to_local_f32(min_x - pad, min_y - pad);
                    let (lx1, ly1) = state.ann_to_local_f32(max_x + pad, max_y + pad);
                    brush.SetColor(&sel_border);
                    dc.DrawRoundedRectangle(
                        &d2d_rrect(
                            lx0,
                            ly0,
                            (lx1 - lx0).max(8.0),
                            (ly1 - ly0).max(8.0),
                            2.5 * s,
                        ),
                        brush,
                        sel_border_w,
                        None,
                    );
                }
            }
            Annotation::Text {
                origin,
                content,
                font_size,
                bold,
                italic,
                ..
            } => {
                let max_w = text_max_width_for_clip(*origin, state.annotation_clip_rect());
                let bounds =
                    text_annotation_bounds(*origin, content, *font_size, *bold, *italic, max_w);
                let (lx0, ly0) = state.ann_to_local_f32(bounds.left as f32, bounds.top as f32);
                let (lx1, ly1) = state.ann_to_local_f32(bounds.right as f32, bounds.bottom as f32);
                let bw = (lx1 - lx0).max(12.0);
                let bh = (ly1 - ly0).max(12.0);
                let text_sel_border = rgba8_f(0, 0, 0, 0.85);
                brush.SetColor(&text_sel_border);
                dc.DrawRoundedRectangle(
                    &d2d_rrect(lx0 - 0.5, ly0 - 0.5, bw + 1.0, bh + 1.0, 2.0 * s),
                    brush,
                    sel_border_w,
                    None,
                );
                let sz = 6.0 * s;
                let hr = 1.5 * s;
                for (dx, dy) in [
                    (lx0, ly0),
                    (lx0 + bw, ly0),
                    (lx0 + bw, ly0 + bh),
                    (lx0, ly0 + bh),
                ] {
                    if !vp_local.contains(dx.round() as i32, dy.round() as i32) {
                        continue;
                    }
                    let hx0 = dx - sz * 0.5;
                    let hy0 = dy - sz * 0.5;
                    brush.SetColor(&shadow);
                    dc.FillRoundedRectangle(
                        &d2d_rrect(
                            hx0 - 0.4 * s,
                            hy0 + 0.75 * s,
                            sz + 0.8 * s,
                            sz + 0.8 * s,
                            hr + 0.4 * s,
                        ),
                        brush,
                    );
                    brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
                    dc.FillRoundedRectangle(&d2d_rrect(hx0, hy0, sz, sz, hr), brush);
                    brush.SetColor(&text_sel_border);
                    dc.DrawRoundedRectangle(
                        &d2d_rrect(hx0, hy0, sz, sz, hr),
                        brush,
                        handle_stroke_w,
                        None,
                    );
                }
            }
            Annotation::NumberBadge { center, radius, .. } => {
                let (cx, cy) = state.ann_to_local_f32(center.0, center.1);
                let vr = if let Some(sv) = &state.stitched_view {
                    radius * sv.view_scale
                } else {
                    *radius
                };
                let ring_r = vr.max(8.0) + 4.5 * s;
                if vp_local.contains(cx.round() as i32, cy.round() as i32) {
                    brush.SetColor(&rgba8_f(51, 112, 255, 48.0 / 255.0));
                    dc.FillEllipse(
                        &d2d_ellipse(cx, cy, ring_r + 1.5 * s, ring_r + 1.5 * s),
                        brush,
                    );
                    brush.SetColor(&rgba8_f(51, 112, 255, 235.0 / 255.0));
                    dc.DrawEllipse(
                        &d2d_ellipse(cx, cy, ring_r, ring_r),
                        brush,
                        (1.75 * s).max(1.5),
                        None,
                    );
                }
            }
            Annotation::Mosaic { .. } | Annotation::Eraser { .. } => {}
        }
    }
}

unsafe fn draw_cursor_tool_preview_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    state: &OverlayState,
    ox: i32,
    oy: i32,
    s: f32,
) {
    let Some(tool) = state.active_tool else {
        return;
    };
    let Some(sel) = state.selection else {
        return;
    };
    if !sel.contains(state.cursor_x, state.cursor_y) {
        return;
    }
    if state
        .toolbar_layout
        .as_ref()
        .is_some_and(|tb| tb.bar_rect.contains(state.cursor_x, state.cursor_y))
        || state
            .subbar_layout
            .as_ref()
            .is_some_and(|sb| sb.bar_rect.contains(state.cursor_x, state.cursor_y))
    {
        return;
    }

    let cx = (state.cursor_x - ox) as f32;
    let cy = (state.cursor_y - oy) as f32;

    unsafe {
        match tool {
            AnnotationTool::Mosaic
                if matches!(
                    state.mode,
                    InteractionMode::Ready | InteractionMode::DrawingAnnotation
                ) =>
            {
                let r = state.tool_sizes.mosaic_brush_radius(s).max(3.0);
                let el = d2d_ellipse(cx, cy, r, r);
                brush.SetColor(&rgba8_f(15, 23, 42, 200.0 / 255.0));
                dc.DrawEllipse(&el, brush, (2.6 * s).max(2.2), None);
                brush.SetColor(&rgba8_f(255, 255, 255, 245.0 / 255.0));
                dc.DrawEllipse(&el, brush, (1.25 * s).max(1.0), None);
                if r >= 12.0 * s {
                    brush.SetColor(&rgba8_f(15, 23, 42, 165.0 / 255.0));
                    dc.FillEllipse(
                        &d2d_ellipse(cx, cy, (2.1 * s).max(2.0), (2.1 * s).max(2.0)),
                        brush,
                    );
                    brush.SetColor(&rgba8_f(255, 255, 255, 235.0 / 255.0));
                    dc.FillEllipse(
                        &d2d_ellipse(cx, cy, (1.15 * s).max(1.0), (1.15 * s).max(1.0)),
                        brush,
                    );
                }
            }
            AnnotationTool::Eraser
                if state.eraser_mode == EraserMode::Brush
                    && matches!(
                        state.mode,
                        InteractionMode::Ready | InteractionMode::DrawingAnnotation
                    ) =>
            {
                let r = state.tool_sizes.eraser_radius(s).max(3.0);
                let el = d2d_ellipse(cx, cy, r, r);
                brush.SetColor(&rgba8_f(255, 255, 255, 38.0 / 255.0));
                dc.FillEllipse(&el, brush);
                brush.SetColor(&rgba8_f(51, 65, 85, 200.0 / 255.0));
                dc.DrawEllipse(&el, brush, (2.2 * s).max(1.8), None);
                brush.SetColor(&rgba8_f(255, 255, 255, 240.0 / 255.0));
                dc.DrawEllipse(&el, brush, (1.15 * s).max(1.0), None);
            }
            AnnotationTool::Number
                if state.mode == InteractionMode::Ready && state.inline_text.is_none() =>
            {
                let (ax, ay) = state.screen_to_ann_point(state.cursor_x, state.cursor_y);
                if state.history.hit_test_badge(ax, ay).is_some() {
                    return;
                }
                let r = state.tool_sizes.badge_radius(s).max(6.0);
                let c = state.current_color();
                let el = d2d_ellipse(cx, cy, r, r);
                brush.SetColor(&rgba8_f(c.r, c.g, c.b, 56.0 / 255.0));
                dc.FillEllipse(&el, brush);
                brush.SetColor(&rgba8_f(15, 23, 42, 165.0 / 255.0));
                dc.DrawEllipse(&el, brush, (2.2 * s).max(1.8), None);
                brush.SetColor(&rgba8_f(255, 255, 255, 230.0 / 255.0));
                dc.DrawEllipse(&el, brush, (1.1 * s).max(1.0), None);
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_magnifier_d2d(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    base_bitmap: &ID2D1Bitmap1,
    base_scale_x: f32,
    base_scale_y: f32,
    val_fmt: &IDWriteTextFormat,
    hint_fmt: &IDWriteTextFormat,
    state: &OverlayState,
) {
    let mon = find_monitor_at(
        &state.capture.monitors,
        state.cursor_x,
        state.cursor_y,
        state.capture.virtual_bounds,
    );
    let s = mon.scale();
    let rect = compute_magnifier_rect(state.cursor_x, state.cursor_y, mon);
    let ox = state.capture.virtual_bounds.left;
    let oy = state.capture.virtual_bounds.top;
    let vw = state.capture.virtual_bounds.width();
    let vh = state.capture.virtual_bounds.height();
    let lx = (rect.left - ox) as f32;
    let ly = (rect.top - oy) as f32;
    let lw = rect.width() as f32;
    let lh = rect.height() as f32;
    let radius = 8.0 * s;

    let cols = 15i32;
    let rows = 11i32;
    let pad = (4.0 * s).round() as i32;
    let grid_w = (rect.width() - pad * 2).max(30);
    let grid_h = ((104.0 * s).round() as i32).min(rect.height() - pad * 2);
    let cell_w = grid_w as f32 / cols as f32;
    let cell_h = grid_h as f32 / rows as f32;
    let gx0 = (rect.left - ox + pad) as f32;
    let gy0 = (rect.top - oy + pad) as f32;

    unsafe {
        draw_soft_shadow_d2d(dc, brush, d2d_rect(lx, ly, lx + lw, ly + lh), radius, s);
        brush.SetColor(&rgba8_f(15, 23, 42, 240.0 / 255.0));
        dc.FillRoundedRectangle(&d2d_rrect(lx, ly, lw, lh, radius), brush);

        // Dark backdrop inside grid area handles cursor positioned right at virtual screen edges.
        dc.FillRectangle(
            &d2d_rect(gx0, gy0, gx0 + grid_w as f32, gy0 + grid_h as f32),
            brush,
        );

        // Hardware GPU nearest-neighbor zoom (0 CPU pixel sampling loops!).
        let src_lx0 = state.cursor_x - cols / 2 - ox;
        let src_ly0 = state.cursor_y - rows / 2 - oy;
        let src_lx1 = src_lx0 + cols;
        let src_ly1 = src_ly0 + rows;
        let clx0 = src_lx0.max(0);
        let cly0 = src_ly0.max(0);
        let clx1 = src_lx1.min(vw);
        let cly1 = src_ly1.min(vh);
        if clx1 > clx0 && cly1 > cly0 {
            let mag_src = d2d_rect(
                clx0 as f32 * base_scale_x,
                cly0 as f32 * base_scale_y,
                clx1 as f32 * base_scale_x,
                cly1 as f32 * base_scale_y,
            );
            let mag_dst = d2d_rect(
                gx0 + (clx0 - src_lx0) as f32 * cell_w,
                gy0 + (cly0 - src_ly0) as f32 * cell_h,
                gx0 + (clx1 - src_lx0) as f32 * cell_w,
                gy0 + (cly1 - src_ly0) as f32 * cell_h,
            );
            dc.DrawBitmap(
                base_bitmap,
                Some(&mag_dst),
                1.0,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                Some(&mag_src),
                None,
            );
        }

        // Subtle 1px pixel gridlines.
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        brush.SetColor(&rgba8_f(15, 23, 42, 46.0 / 255.0));
        for col in 1..cols {
            let x_line = (gx0 + col as f32 * cell_w).round();
            dc.FillRectangle(
                &d2d_rect(x_line, gy0, x_line + 1.0, gy0 + grid_h as f32),
                brush,
            );
        }
        for row in 1..rows {
            let y_line = (gy0 + row as f32 * cell_h).round();
            dc.FillRectangle(
                &d2d_rect(gx0, y_line, gx0 + grid_w as f32, y_line + 1.0),
                brush,
            );
        }

        // Center pixel crosshair & crisp white box.
        let center_x = gx0 + (cols / 2) as f32 * cell_w;
        let center_y = gy0 + (rows / 2) as f32 * cell_h;
        brush.SetColor(&rgba8_f(51, 112, 255, 220.0 / 255.0));
        dc.FillRectangle(
            &d2d_rect(
                gx0,
                center_y + cell_h * 0.5 - 0.5,
                gx0 + grid_w as f32,
                center_y + cell_h * 0.5 + 0.5,
            ),
            brush,
        );
        dc.FillRectangle(
            &d2d_rect(
                center_x + cell_w * 0.5 - 0.5,
                gy0,
                center_x + cell_w * 0.5 + 0.5,
                gy0 + grid_h as f32,
            ),
            brush,
        );
        brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
        dc.DrawRectangle(
            &d2d_rect(center_x, center_y, center_x + cell_w, center_y + cell_h),
            brush,
            (1.5 * s).max(1.2),
            None,
        );
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        brush.SetColor(&rgba8_f(255, 255, 255, 52.0 / 255.0));
        dc.DrawRoundedRectangle(
            &d2d_rrect(
                gx0 + 0.5,
                gy0 + 0.5,
                (grid_w as f32 - 1.0).max(1.0),
                (grid_h as f32 - 1.0).max(1.0),
                2.0 * s,
            ),
            brush,
            (1.0 * s).max(1.0),
            None,
        );

        // Footer swatch + HEX/RGB & coords + shortcut hint.
        let (cr, cg, cb) = state.sample_desktop_rgb(state.cursor_x, state.cursor_y);
        let color_str = if state.magnifier_rgb_mode {
            format!("rgb({cr}, {cg}, {cb})")
        } else {
            format!(
                "#{cr:02X}{cg:02X}{cb:02X}  ({}, {})",
                state.cursor_x, state.cursor_y
            )
        };
        let info_y = (rect.top - oy + pad + grid_h) as f32 + 5.0 * s;
        let sw_size = (10.0 * s).round();
        let sw_x = (rect.left - ox + pad + 2) as f32;
        brush.SetColor(&rgba8_f(cr, cg, cb, 1.0));
        dc.FillRoundedRectangle(
            &d2d_rrect(sw_x, info_y + 2.0 * s, sw_size, sw_size, 2.0 * s),
            brush,
        );

        let val_w: Vec<u16> = color_str.encode_utf16().collect();
        brush.SetColor(&rgba8_f(255, 255, 255, 1.0));
        dc.DrawText(
            &val_w,
            val_fmt,
            &d2d_rect(
                (rect.left - ox + pad) as f32 + 16.0 * s,
                info_y - 1.0 * s,
                lx + lw - pad as f32,
                info_y + 16.0 * s,
            ),
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );

        let hint_w: Vec<u16> = "Shift 切格式 · C 复制".encode_utf16().collect();
        brush.SetColor(&rgba8_f(148, 163, 184, 1.0));
        dc.DrawText(
            &hint_w,
            hint_fmt,
            &d2d_rect(
                (rect.left - ox + pad + 2) as f32,
                info_y + 17.0 * s,
                lx + lw - pad as f32,
                info_y + 33.0 * s,
            ),
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );

        brush.SetColor(&rgba8_f(71, 85, 105, 220.0 / 255.0));
        dc.DrawRoundedRectangle(
            &d2d_rrect(lx + 0.5, ly + 0.5, lw - 1.0, lh - 1.0, radius),
            brush,
            (1.0 * s).max(1.0),
            None,
        );
    }
}
