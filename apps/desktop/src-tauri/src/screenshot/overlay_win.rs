//! Pure Win32 (`windows-sys`) + Direct2D 1.1 / DXGI Flip-Model interactive screenshot overlay window.
//!
//! Runs on its own dedicated OS thread with Per-Monitor V2 DPI awareness — zero WebView2,
//! zero `winit`/`tao` event loop conflict, GPU-composited tear-free rendering across
//! mixed-DPI / mixed-refresh multi-monitor desktops.

#![cfg(target_os = "windows")]

use std::path::PathBuf;
use std::sync::Once;
use std::time::{Duration, Instant};

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_RESULTSTR, HIMC, IACE_DEFAULT, ISC_SHOWUICOMPOSITIONWINDOW, ImmAssociateContextEx,
    ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCaretBlinkTime, GetCursorPos, GetMessageW, GetWindowLongPtrW, HCURSOR, HWND_NOTOPMOST,
    HWND_TOPMOST, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, KillTimer, LoadCursorW, MSG, PM_REMOVE, PeekMessageW,
    PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_IME_CHAR, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::annotation::{
    ANNOTATION_PALETTE, Annotation, AnnotationHandle, AnnotationHistory, AnnotationTool,
    EraserMode, FONT_SIZE_MIN_DP, HistoryMergeKind, MosaicMode, PenKind, RgbaColor, ShapeKind,
    ShapeStyle, SizePreset, TEXT_EDIT_EDGE_PAD_PX, TEXT_EDIT_MARGIN_X_PX, TEXT_EDIT_PAD_Y_PX,
    TEXT_FONT_SIZE_PRESETS, TEXT_MAX_WRAP_WIDTH_PX, TEXT_MIN_WRAP_WIDTH_PX, TextTransformHint,
    ToolSizeState, WheelAccumulator, apply_eraser_stroke_from_base, apply_mosaic_segment_from_source,
    find_palette_index, hit_test_annotation, hit_test_annotation_for_eraser,
    hit_test_annotation_handle_with_clip, mosaic_strength_pct, render_annotation,
    render_annotation_with_base, render_annotation_with_quality, render_final_cropped_rgba,
    resize_rect_annotation_with_handle, scale_text_annotation_with_corner, snap_arrow_angle_15,
    text_annotation_bounds, text_max_width_for_clip,
};
use super::capture_win::{
    DesktopCapture, enable_per_monitor_v2_for_thread, show_native_save_png_dialog,
};
use super::clipboard_img::{encode_rgba_to_png, read_text_from_clipboard, write_text_to_clipboard};
use super::geometry::{
    MonitorInfo, ResizeHandle, ScreenRect, SubBarItem, SubBarKind, SubBarLayout, ToolbarAction,
    ToolbarLayout, find_monitor_at, hit_test_resize_handle, pick_snap_rect,
    resize_rect_with_handle,
};
#[cfg(test)]
use super::geometry::compute_magnifier_rect;
use super::gpu_d2d::ComApartmentGuard;
use super::icons::{
    SubBarIcon, draw_floating_shadow, draw_subbar_icon, draw_subbar_pill_with_pointer,
    draw_toolbar_icon, fill_rounded_rect, stroke_rounded_rect,
};
#[cfg(test)]
use super::icons::{build_ellipse_path, build_rounded_rect_path};
use super::overlay_render_d2d::{OverlayGpuRenderer, OverlayRenderError};
use super::text_draft::{ImePreedit, TextDraft, WrappedTextLayout, utf16_index_to_utf8_byte};
#[cfg(test)]
use super::text_gdi::draw_edit_text_onto_pixmap_styled;
use super::text_gdi::{
    MAX_FONT_SIZE_PX, PaintQuality, TextColor, draw_text_onto_pixmap,
    measure_font_line_height_styled, measure_line_char_offsets_styled, measure_text,
};

const OVERLAY_CLASS_NAME: &str = "LimesNativeScreenshotOverlayV1";
const TIMER_TOAST_CLEAR: usize = 101;
const TIMER_SIZE_HUD_CLEAR: usize = 102;
const TIMER_CARET_BLINK: usize = 103;
const SIZE_HUD_DURATION_MS: u64 = 900;
const WM_CAPTURECHANGED_MSG: u32 = 0x0215;
const VK_F2_KEY: i32 = 0x71;
const VK_ADD_KEY: i32 = 0x6B;
const VK_SUBTRACT_KEY: i32 = 0x6D;
const VK_OEM_PLUS_KEY: i32 = 0xBB;
const VK_OEM_MINUS_KEY: i32 = 0xBD;
const VK_PROCESSKEY_CODE: i32 = 0xE5;

fn default_screenshot_file_name(ts: &str) -> String {
    format!("Rete_截图_{ts}.png")
}

/// Safe, non-panicking screen bounds computed for the native inline Win32 EDIT control card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InlineTextBounds {
    origin_x: i32,
    origin_y: i32,
    width: i32,
    height: i32,
}

/// Unbounded inner layout width for screenshot inline text editing so lines expand horizontally
/// without automatic wrapping and break only on explicit user `\n`.
fn compute_inline_text_wrap_width(
    _anchor_x: i32,
    _selection: Option<ScreenRect>,
    _max_wrap_cap: i32,
) -> i32 {
    crate::screenshot::annotation::TEXT_UNBOUNDED_WRAP_WIDTH_PX
}

/// Pure layout calculator for inline text editor card bounds.
/// Horizontal width grows freely to match the longest explicit line (even beyond `selection.right`)
/// with zero soft-wrapping; vertical height expands smoothly up to selection height.
#[allow(clippy::too_many_arguments)]
fn compute_inline_text_bounds(
    anchor_x: i32,
    anchor_y: i32,
    text_w: i32,
    text_h: i32,
    font_size: f32,
    line_height: i32,
    selection: Option<ScreenRect>,
    _max_wrap_cap: i32,
    dpi_scale: f32,
) -> InlineTextBounds {
    let safe_scale = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let safe_font = if font_size.is_finite() {
        font_size.max(FONT_SIZE_MIN_DP)
    } else {
        22.0
    };
    let safe_line_h = line_height.max((safe_font * 1.32).round() as i32).max(16);
    let pad_x = TEXT_EDIT_MARGIN_X_PX;
    let pad_y = TEXT_EDIT_PAD_Y_PX;
    let caret_pad = (safe_font * 0.45).round().clamp(12.0, 28.0) as i32;
    let edge_pad = TEXT_EDIT_EDGE_PAD_PX;

    let min_w = (crate::screenshot::annotation::TEXT_MIN_BOX_WIDTH_PX as f32 * safe_scale)
        .round() as i32;
    let min_h = safe_line_h
        .saturating_add(pad_y * 2)
        .saturating_add(2)
        .max(28);
    let max_h = if let Some(sel) = selection {
        sel.height().saturating_sub(edge_pad * 2).max(min_h)
    } else {
        600.max(min_h)
    };

    let width = text_w
        .max(0)
        .saturating_add(caret_pad)
        .saturating_add(pad_x * 2)
        .max(min_w);
    let height = text_h
        .saturating_add(pad_y * 2)
        .saturating_add(4)
        .clamp(min_h, max_h.max(min_h));

    let (origin_x, origin_y) = if let Some(sel) = selection {
        let min_x = sel.left.saturating_add(edge_pad);
        // Anchor left edge using `min_w` (not growing `width`) so typing past `sel.right`
        // extends freely to the right instead of shifting the textbox leftwards.
        let max_x = sel
            .right
            .saturating_sub(edge_pad)
            .saturating_sub(min_w)
            .max(min_x);
        let min_y = sel.top.saturating_add(edge_pad);
        let max_y = sel
            .bottom
            .saturating_sub(edge_pad)
            .saturating_sub(height)
            .max(min_y);
        (anchor_x.clamp(min_x, max_x), anchor_y.clamp(min_y, max_y))
    } else {
        (anchor_x, anchor_y)
    };

    InlineTextBounds {
        origin_x,
        origin_y,
        width,
        height,
    }
}

/// Cache key for the selection-scoped committed annotation offscreen surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SelectionCacheKey {
    selection: ScreenRect,
    history_rev: u64,
    excluded_index: Option<usize>,
    /// `None` in desktop mode; `Some((scroll_y_bits, view_scale_bits))` in stitched review mode.
    stitched_scroll_key: Option<(u32, u32)>,
}

impl SelectionCacheKey {
    fn is_compatible_with(&self, target: &SelectionCacheKey, history: &AnnotationHistory) -> bool {
        if self.selection != target.selection
            || self.excluded_index != target.excluded_index
            || self.stitched_scroll_key != target.stitched_scroll_key
        {
            return false;
        }
        if self.history_rev == target.history_rev {
            return true;
        }
        if let (Some(ex_idx), Some((mut_idx, base_rev))) =
            (target.excluded_index, history.single_edit_streak())
            && ex_idx == mut_idx
            && self.history_rev >= base_rev
        {
            return true;
        }
        false
    }
}

pub(super) struct CommittedSelectionCache {
    pub(super) key: SelectionCacheKey,
    pub(super) pixmap: Pixmap,
    pub(super) local_rect: ScreenRect,
    pub(super) rebuild_count: u64,
}

impl CommittedSelectionCache {
    fn is_reusable(&self, target: &SelectionCacheKey, history: &AnnotationHistory) -> bool {
        self.key.is_compatible_with(target, history)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DraftPixelKind {
    Mosaic { mode: MosaicMode, block_size: u32 },
    Eraser,
}

pub(super) struct DraftMosaicCache {
    pub(super) key: SelectionCacheKey,
    pub(super) kind: DraftPixelKind,
    pub(super) brush_radius: f32,
    pub(super) origin_x: i32,
    pub(super) origin_y: i32,
    stitched_source: Option<Pixmap>,
    pub(super) draft_pixmap: Pixmap,
    pub(super) processed_points: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DoubleClickAction {
    None,
    EditText(usize),
    CopyPrimary,
}

#[cfg(test)]
fn blit_pixmap_rect(
    src: &Pixmap,
    src_x0: i32,
    src_y0: i32,
    dst: &mut Pixmap,
    dirty_local: ScreenRect,
) {
    let src_bounds = ScreenRect::new(
        src_x0,
        src_y0,
        src_x0.saturating_add(src.width() as i32),
        src_y0.saturating_add(src.height() as i32),
    );
    let dst_bounds = ScreenRect::new(0, 0, dst.width() as i32, dst.height() as i32);
    let r = dirty_local.intersect(src_bounds).intersect(dst_bounds);
    if r.is_empty() {
        return;
    }
    let sw = src.width() as usize;
    let dw = dst.width() as usize;
    let sdata = src.data();
    let ddata = dst.data_mut();
    let row_bytes = (r.width() as usize) * 4;
    for y in r.top..r.bottom {
        let sy = (y - src_y0) as usize;
        let sx = (r.left - src_x0) as usize;
        let s_off = (sy * sw + sx) * 4;
        let d_off = (y as usize * dw + r.left as usize) * 4;
        ddata[d_off..d_off + row_bytes].copy_from_slice(&sdata[s_off..s_off + row_bytes]);
    }
}

#[cfg(test)]
fn alpha_blit_pixmap_rect(
    src: &Pixmap,
    src_x0: i32,
    src_y0: i32,
    dst: &mut Pixmap,
    clip_local: ScreenRect,
) {
    let src_bounds = ScreenRect::new(
        src_x0,
        src_y0,
        src_x0.saturating_add(src.width() as i32),
        src_y0.saturating_add(src.height() as i32),
    );
    let dst_bounds = ScreenRect::new(0, 0, dst.width() as i32, dst.height() as i32);
    let r = clip_local.intersect(src_bounds).intersect(dst_bounds);
    if r.is_empty() {
        return;
    }
    let sw = src.width() as usize;
    let dw = dst.width() as usize;
    let sdata = src.data();
    let ddata = dst.data_mut();
    for y in r.top..r.bottom {
        let sy = (y - src_y0) as usize;
        for x in r.left..r.right {
            let sx = (x - src_x0) as usize;
            let si = (sy * sw + sx) * 4;
            let sa = u32::from(sdata[si + 3]);
            if sa == 0 {
                continue;
            }
            let di = (y as usize * dw + x as usize) * 4;
            if sa == 255 {
                ddata[di..di + 4].copy_from_slice(&sdata[si..si + 4]);
            } else {
                let inv_a = 255 - sa;
                ddata[di] = (u32::from(sdata[si]) + (u32::from(ddata[di]) * inv_a + 127) / 255)
                    .min(255) as u8;
                ddata[di + 1] =
                    (u32::from(sdata[si + 1]) + (u32::from(ddata[di + 1]) * inv_a + 127) / 255)
                        .min(255) as u8;
                ddata[di + 2] =
                    (u32::from(sdata[si + 2]) + (u32::from(ddata[di + 2]) * inv_a + 127) / 255)
                        .min(255) as u8;
                ddata[di + 3] =
                    (sa + (u32::from(ddata[di + 3]) * inv_a + 127) / 255).min(255) as u8;
            }
        }
    }
}

pub(super) fn norm_f32_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

static REGISTER_OVERLAY_CLASS: Once = Once::new();

#[derive(Debug)]
pub enum OverlayOutcome {
    Cancelled,
    CopyColorHex(String),
    CopyImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    PinImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        screen_x: i32,
        screen_y: i32,
    },
    OcrImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    SendToChat {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    SavedFile {
        path: PathBuf,
    },
    StartScrollCapture {
        selection: ScreenRect,
        monitor: MonitorInfo,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum InteractionMode {
    Hover,
    DraggingSelection {
        start_x: i32,
        start_y: i32,
    },
    Ready,
    MovingSelection {
        last_x: i32,
        last_y: i32,
    },
    ResizingSelection {
        handle: ResizeHandle,
        orig_rect: ScreenRect,
    },
    DrawingAnnotation,
    DraggingAnnotation {
        index: usize,
        start_ann: (f32, f32),
        orig: Annotation,
        before_snapshot: Vec<Annotation>,
    },
    DraggingAnnotationHandle {
        index: usize,
        handle: AnnotationHandle,
        orig: Annotation,
        before_snapshot: Vec<Annotation>,
    },
    DraggingInlineText {
        offset_x: i32,
        offset_y: i32,
    },
    SelectingInlineText,
    ErasingObjects {
        before_snapshot: Vec<Annotation>,
    },
    DraggingMosaicSlider,
}

/// RAII guard guaranteeing every `ImmGetContext` is paired with `ImmReleaseContext`.
struct ImmContextGuard {
    hwnd: HWND,
    himc: HIMC,
}

impl ImmContextGuard {
    fn acquire(hwnd: HWND) -> Option<Self> {
        if hwnd.is_null() {
            return None;
        }
        // SAFETY: Valid live overlay window handle on this UI thread.
        let himc = unsafe { ImmGetContext(hwnd) };
        if himc.is_null() {
            None
        } else {
            Some(Self { hwnd, himc })
        }
    }

    fn handle(&self) -> HIMC {
        self.himc
    }
}

impl Drop for ImmContextGuard {
    fn drop(&mut self) {
        // SAFETY: Paired strictly with a preceding `ImmGetContext` on the same live HWND.
        unsafe {
            let _ = ImmReleaseContext(self.hwnd, self.himc);
        }
    }
}

fn read_imm_composition_utf16(himc: HIMC, index: u32) -> Option<String> {
    // SAFETY: Queries required byte size first, allocates aligned UTF-16 buffer, then copies data.
    unsafe {
        let byte_len = ImmGetCompositionStringW(himc, index, std::ptr::null_mut(), 0);
        if byte_len <= 0 {
            return None;
        }
        let u16_len = (byte_len as usize).div_ceil(std::mem::size_of::<u16>());
        let mut buf = vec![0u16; u16_len];
        let copied = ImmGetCompositionStringW(
            himc,
            index,
            buf.as_mut_ptr().cast(),
            (buf.len() * std::mem::size_of::<u16>()) as u32,
        );
        if copied <= 0 {
            return None;
        }
        let valid_u16 = ((copied as usize) / std::mem::size_of::<u16>()).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..valid_u16]))
    }
}

fn read_imm_cursor_pos(himc: HIMC) -> usize {
    // SAFETY: `GCS_CURSORPOS` returns the caret offset in UTF-16 code units (or negative on error).
    let pos = unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, std::ptr::null_mut(), 0) };
    pos.max(0) as usize
}

/// Pure-memory canvas-native inline text editor state (zero `HWND`, zero owned GDI handles).
pub(super) struct InlineTextEditor {
    pub(super) draft: TextDraft,
    pub(super) layout: WrappedTextLayout,
    pub(super) display_text: String,
    pub(super) wrapped_display: String,
    pub(super) preedit_range: Option<(usize, usize)>,
    pub(super) visual_caret: usize,
    pub(super) line_h: i32,
    pub(super) caret_visible: bool,
    pending_high_surrogate: Option<u16>,
    /// Index of the existing `Annotation::Text` being re-edited, or `None` when creating a new one.
    pub(super) editing_index: Option<usize>,
    /// Unclamped anchor coordinates (preserved during auto-grow so deleting lines restores position).
    anchor_x: i32,
    anchor_y: i32,
    /// Virtual desktop coordinates of the displayed text editor box on screen.
    pub(super) origin_x: i32,
    pub(super) origin_y: i32,
    /// Annotation-space coordinates (equals virtual coords in desktop mode, image coords in stitched review).
    ann_origin: (f32, f32),
    ann_font_size: f32,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) color: RgbaColor,
    font_size: f32,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) outline: bool,
}

impl InlineTextEditor {
    #[allow(clippy::too_many_arguments)]
    fn new(
        editing_index: Option<usize>,
        anchor_x: i32,
        anchor_y: i32,
        initial_text: &str,
        color: RgbaColor,
        font_size: f32,
        ann_font_size: f32,
        bold: bool,
        italic: bool,
        outline: bool,
        selection: Option<ScreenRect>,
        max_wrap_cap: i32,
        dpi_scale: f32,
    ) -> Self {
        let fpx = font_size
            .round()
            .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32) as i32;
        let line_h = measure_font_line_height_styled(fpx, bold, italic);
        let mut editor = Self {
            draft: TextDraft::new(initial_text),
            layout: WrappedTextLayout {
                lines: Vec::new(),
                line_h,
                max_wrap_w: max_wrap_cap.max(TEXT_MIN_WRAP_WIDTH_PX),
            },
            display_text: String::new(),
            wrapped_display: String::new(),
            preedit_range: None,
            visual_caret: 0,
            line_h,
            caret_visible: true,
            pending_high_surrogate: None,
            editing_index,
            anchor_x,
            anchor_y,
            origin_x: anchor_x,
            origin_y: anchor_y,
            ann_origin: (
                (anchor_x + TEXT_EDIT_MARGIN_X_PX) as f32,
                (anchor_y + TEXT_EDIT_PAD_Y_PX) as f32,
            ),
            ann_font_size,
            width: (52.0 * dpi_scale).round() as i32,
            height: line_h.saturating_add(TEXT_EDIT_PAD_Y_PX * 2).saturating_add(4),
            color,
            font_size,
            bold,
            italic,
            outline,
        };
        editor.relayout(selection, max_wrap_cap, dpi_scale);
        editor
    }

    pub(super) fn font_px(&self) -> i32 {
        self.font_size
            .round()
            .clamp(FONT_SIZE_MIN_DP, MAX_FONT_SIZE_PX as f32) as i32
    }

    fn read_text(&self) -> String {
        self.draft.text().trim_end_matches('\n').to_string()
    }

    /// Recomputes unbounded `WrappedTextLayout` (explicit `\n` only) and outer box bounds.
    fn relayout(&mut self, selection: Option<ScreenRect>, max_wrap_cap: i32, dpi_scale: f32) {
        let fpx = self.font_px();
        let line_h = measure_font_line_height_styled(fpx, self.bold, self.italic);
        let (display_text, preedit_range, visual_caret) = self.draft.display_text_with_preedit();
        let avail_inner_w =
            compute_inline_text_wrap_width(self.anchor_x, selection, max_wrap_cap);
        let layout = WrappedTextLayout::build(&display_text, avail_inner_w, line_h, |seg| {
            measure_line_char_offsets_styled(seg, fpx, self.bold, self.italic)
                .into_iter()
                .map(|(_, x)| x)
                .collect()
        });
        let (mut tw, th) = layout.content_size();
        if display_text.is_empty() {
            tw = 0;
        } else if self.italic {
            tw = tw.saturating_add((fpx / 5).max(3));
        }
        let bounds = compute_inline_text_bounds(
            self.anchor_x,
            self.anchor_y,
            tw,
            th,
            self.font_size,
            line_h,
            selection,
            max_wrap_cap,
            dpi_scale,
        );
        self.display_text = display_text.clone();
        self.wrapped_display = display_text;
        self.preedit_range = preedit_range;
        self.visual_caret = visual_caret;
        self.layout = layout;
        self.line_h = line_h;
        self.origin_x = bounds.origin_x;
        self.origin_y = bounds.origin_y;
        self.width = bounds.width;
        self.height = bounds.height;
    }

    pub(super) fn inner_viewport_height(&self) -> i32 {
        (self.height - TEXT_EDIT_PAD_Y_PX * 2).max(self.line_h)
    }

    /// Computes the minimal line-aligned vertical scroll offset so the caret line stays inside
    /// the inner viewport when multi-line text overflows a short selection.
    pub(super) fn vertical_scroll_y(&self) -> i32 {
        let inner_h = self.inner_viewport_height();
        let content_h = self.layout.content_size().1;
        if content_h <= inner_h {
            return 0;
        }
        let lh = self.line_h.max(1);
        let (_, caret_y) = self.layout.caret_point(self.visual_caret);
        let needed = caret_y.saturating_add(lh).saturating_sub(inner_h);
        if needed <= 0 {
            0
        } else {
            ((needed + lh - 1) / lh).saturating_mul(lh)
        }
    }

    fn caret_client_pos(&self, vleft: i32, vtop: i32) -> (i32, i32) {
        let (cx, cy) = self.layout.caret_point(self.visual_caret);
        let scroll_y = self.vertical_scroll_y();
        let inner_h = self.inner_viewport_height();
        let vis_cy = (cy - scroll_y).clamp(0, inner_h.saturating_sub(self.line_h).max(0));
        (
            self.origin_x + TEXT_EDIT_MARGIN_X_PX + cx - vleft,
            self.origin_y + TEXT_EDIT_PAD_Y_PX + vis_cy - vtop,
        )
    }

    fn hit_interior(&self, vx: i32, vy: i32) -> bool {
        ScreenRect::new(
            self.origin_x,
            self.origin_y,
            self.origin_x + self.width,
            self.origin_y + self.height,
        )
        .contains(vx, vy)
    }

    fn point_to_byte(&self, vx: i32, vy: i32) -> usize {
        let local_x = vx - (self.origin_x + TEXT_EDIT_MARGIN_X_PX);
        let local_y = vy - (self.origin_y + TEXT_EDIT_PAD_Y_PX) + self.vertical_scroll_y();
        self.layout.hit_test(local_x, local_y)
    }

    /// Returns true if virtual screen point `(vx, vy)` hits the symmetric 6px outer drag border
    /// around the inline text box so users can reposition effortlessly while typing.
    fn hit_drag_border(&self, vx: i32, vy: i32, scale: f32) -> bool {
        let pad = (6.0 * scale).round().max(6.0) as i32;
        let outer = ScreenRect::new(
            self.origin_x - pad,
            self.origin_y - pad,
            self.origin_x + self.width + pad,
            self.origin_y + self.height + pad,
        );
        let inner = ScreenRect::new(
            self.origin_x,
            self.origin_y,
            self.origin_x + self.width,
            self.origin_y + self.height,
        );
        outer.contains(vx, vy) && !inner.contains(vx, vy)
    }

}

/// Extracts the vertically visible text slice for `InlineTextEditor` so overflow inside short
/// selections never bleeds outside the editor viewport (shared by GPU & test software paths).
pub(super) fn inline_visible_text(
    ed: &InlineTextEditor,
    scroll_y: i32,
    inner_h: i32,
    overflows: bool,
) -> std::borrow::Cow<'_, str> {
    if overflows {
        let vis_end = scroll_y.saturating_add(inner_h);
        let mut buf = String::new();
        let mut first = true;
        for line in &ed.layout.lines {
            if line.y >= scroll_y && line.y.saturating_add(ed.line_h) <= vis_end {
                if !first {
                    buf.push('\n');
                }
                first = false;
                let s_b = line.byte_start.min(ed.display_text.len());
                let e_b = line.byte_end.min(ed.display_text.len()).max(s_b);
                if ed.display_text.is_char_boundary(s_b) && ed.display_text.is_char_boundary(e_b) {
                    buf.push_str(&ed.display_text[s_b..e_b]);
                }
            }
        }
        std::borrow::Cow::Owned(buf)
    } else {
        std::borrow::Cow::Borrowed(&ed.wrapped_display)
    }
}

pub(super) struct StitchedView {
    /// Full-resolution stitched image stored as premultiplied RGBA8.
    pub(super) pixmap: Pixmap,
    /// Display scale factor (`<= 1.0`, fitting cleanly inside monitor width).
    pub(super) view_scale: f32,
    /// Current vertical scroll offset in full-resolution image pixels.
    pub(super) scroll_y: f32,
    /// Maximum vertical scroll offset in full-resolution image pixels.
    pub(super) max_scroll_y: f32,
}

pub(super) struct OverlayState {
    hwnd: HWND,
    pub(super) capture: DesktopCapture,
    pub(super) stitched_view: Option<StitchedView>,
    #[cfg(test)]
    frame_pixmap: Pixmap,
    gpu_renderer: Option<OverlayGpuRenderer>,
    pub(super) mode: InteractionMode,
    pub(super) cursor_x: i32,
    pub(super) cursor_y: i32,
    pub(super) hover_snap_rect: ScreenRect,
    pub(super) selection: Option<ScreenRect>,
    pub(super) active_tool: Option<AnnotationTool>,
    pub(super) shape_kind: ShapeKind,
    pub(super) shape_style: ShapeStyle,
    pub(super) pen_kind: PenKind,
    pub(super) eraser_mode: EraserMode,
    pub(super) text_bold: bool,
    pub(super) text_italic: bool,
    pub(super) text_outline: bool,
    pub(super) color_idx: usize,
    pub(super) tool_sizes: ToolSizeState,
    wheel_accum: WheelAccumulator,
    pub(super) mosaic_mode: MosaicMode,
    pub(super) history: AnnotationHistory,
    pub(super) selected_index: Option<usize>,
    pub(super) active_draft: Option<Annotation>,
    pub(super) draft_rev: u64,
    rect_anchor_ann: (f32, f32),
    pub(super) inline_text: Option<InlineTextEditor>,
    pub(super) toolbar_layout: Option<ToolbarLayout>,
    pub(super) subbar_layout: Option<SubBarLayout>,
    pub(super) hovered_action: Option<ToolbarAction>,
    pub(super) hovered_subbar: Option<SubBarItem>,
    pub(super) hovered_slider: bool,
    pub(super) hovered_text_index: Option<usize>,
    pub(super) hovered_eraser_index: Option<usize>,
    pub(super) hovered_inline_border: bool,
    pub(super) hovered_font_trigger: bool,
    pub(super) font_dropdown_open: bool,
    pub(super) hovered_font_preset: Option<usize>,
    pub(super) magnifier_rgb_mode: bool,
    pub(super) size_hud: Option<(String, Instant)>,
    pub(super) toast_message: Option<(String, Instant)>,
    pub(super) committed_sel_cache: Option<CommittedSelectionCache>,
    pub(super) draft_mosaic_cache: Option<DraftMosaicCache>,
    /// Tracks a just-committed single-click `Number` badge or 1-point `Mosaic` / `Pen` dot
    /// `(history_index, vx, vy, timestamp)` so a follow-up double-click targeting an
    /// existing `Text` annotation rolls back the accidental stamp cleanly.
    last_single_click_stamp: Option<(usize, i32, i32, Instant)>,
    dirty: bool,
    pending_destroy: bool,
    outcome: Option<OverlayOutcome>,
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        // Guarantee GPU swap chain/caches, inline editor, and fullscreen topmost window are
        // detached from GWLP_USERDATA and destroyed even if `GetMessageW` fails or exits early.
        let _ = self.inline_text.take();
        self.release_gpu_resources();
        if !self.hwnd.is_null() {
            let hwnd = self.hwnd;
            self.hwnd = std::ptr::null_mut();
            // SAFETY: Clears dangling userdata pointer before destroying our owned overlay HWND.
            unsafe {
                KillTimer(hwnd, TIMER_TOAST_CLEAR);
                KillTimer(hwnd, TIMER_SIZE_HUD_CLEAR);
                KillTimer(hwnd, TIMER_CARET_BLINK);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DestroyWindow(hwnd);
            }
        }
    }
}

impl OverlayState {
    fn new(capture: DesktopCapture) -> Result<Self, String> {
        #[cfg(test)]
        let frame_pixmap = Pixmap::new(
            capture.virtual_bounds.width() as u32,
            capture.virtual_bounds.height() as u32,
        )
        .ok_or_else(|| "创建渲染帧缓冲失败".to_string())?;

        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: Standard Win32 cursor query.
        unsafe {
            GetCursorPos(&mut pt);
        }
        let hover_snap_rect = pick_snap_rect(
            &capture.window_rects,
            &capture.monitors,
            pt.x,
            pt.y,
            capture.virtual_bounds,
        );

        Ok(Self {
            hwnd: std::ptr::null_mut(),
            capture,
            stitched_view: None,
            #[cfg(test)]
            frame_pixmap,
            gpu_renderer: None,
            mode: InteractionMode::Hover,
            cursor_x: pt.x,
            cursor_y: pt.y,
            hover_snap_rect,
            selection: None,
            active_tool: None,
            shape_kind: ShapeKind::Rect,
            shape_style: ShapeStyle::Outline,
            pen_kind: PenKind::Normal,
            eraser_mode: EraserMode::Brush,
            text_bold: false,
            text_italic: false,
            text_outline: false,
            color_idx: 0,
            tool_sizes: ToolSizeState::default(),
            wheel_accum: WheelAccumulator::new(),
            mosaic_mode: MosaicMode::Pixelate,
            history: AnnotationHistory::new(),
            selected_index: None,
            active_draft: None,
            draft_rev: 0,
            rect_anchor_ann: (0.0, 0.0),
            inline_text: None,
            toolbar_layout: None,
            subbar_layout: None,
            hovered_action: None,
            hovered_subbar: None,
            hovered_slider: false,
            hovered_text_index: None,
            hovered_eraser_index: None,
            hovered_inline_border: false,
            hovered_font_trigger: false,
            font_dropdown_open: false,
            hovered_font_preset: None,
            magnifier_rgb_mode: false,
            size_hud: None,
            toast_message: None,
            committed_sel_cache: None,
            draft_mosaic_cache: None,
            last_single_click_stamp: None,
            dirty: true,
            pending_destroy: false,
            outcome: None,
        })
    }

    /// Initializes the overlay directly in scrollable Long-Image Review & Annotation mode for a
    /// finished scrolling screenshot, reusing the full 7B annotation/pin/copy/save/send/OCR suite.
    fn new_stitched_review(
        rgba: Vec<u8>,
        img_w: u32,
        img_h: u32,
        monitor: MonitorInfo,
        initial_toast: Option<String>,
    ) -> Result<Self, String> {
        if img_w == 0 || img_h == 0 {
            return Err("拼接成品尺寸无效".to_string());
        }
        let expected = (img_w as usize)
            .checked_mul(img_h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "拼接成品尺寸溢出".to_string())?;
        if rgba.len() != expected {
            return Err("拼接成品像素缓冲长度不匹配".to_string());
        }

        let mut stitched_pixmap =
            Pixmap::new(img_w, img_h).ok_or_else(|| "分配长图预览画布失败".to_string())?;
        // Input from ScrollingStitcher is opaque straight RGBA8 (alpha = 255 -> identical to premultiplied).
        stitched_pixmap.data_mut().copy_from_slice(&rgba);

        let bounds = monitor.bounds;
        let vw = bounds.width();
        let vh = bounds.height();
        if vw <= 0 || vh <= 0 {
            return Err("目标显示器尺寸无效".to_string());
        }
        #[cfg(test)]
        let mut dimmed_pixmap =
            Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "分配长图背景画布失败".to_string())?;
        #[cfg(test)]
        dimmed_pixmap.fill(Color::from_rgba8(18, 24, 38, 255));
        let base_pixmap = Pixmap::new(1, 1).ok_or_else(|| "分配占位画布失败".to_string())?;

        let capture = DesktopCapture {
            virtual_bounds: bounds,
            base_pixmap,
            #[cfg(test)]
            dimmed_pixmap,
            monitors: vec![monitor],
            window_rects: Vec::new(),
        };

        let s = monitor.scale();
        let top_reserve = (48.0 * s).round() as i32;
        let bottom_reserve = (116.0 * s).round() as i32;
        let side_reserve = (48.0 * s).round() as i32;
        let avail_w = (vw - side_reserve * 2).max(200);
        let avail_h = (vh - top_reserve - bottom_reserve).max(160);

        let scale_w = (avail_w as f32) / (img_w as f32);
        let scale_h = (avail_h as f32) / (img_h as f32);
        // Keep 1:1 readability on tall long screenshots (fit width only); shrink only when wider than screen.
        let view_scale = if (img_h as f32) <= (avail_h as f32) {
            scale_w.min(scale_h).min(1.0)
        } else {
            scale_w.min(1.0)
        };
        let disp_w = ((img_w as f32) * view_scale)
            .round()
            .clamp(40.0, avail_w as f32) as i32;
        let disp_h = (((img_h as f32) * view_scale).round() as i32)
            .min(avail_h)
            .max(40);

        let vp_left = bounds.left + (vw - disp_w) / 2;
        let vp_top = bounds.top + top_reserve + ((avail_h - disp_h) / 2).max(0);
        let viewport = ScreenRect::new(vp_left, vp_top, vp_left + disp_w, vp_top + disp_h);
        let visible_img_h = (disp_h as f32) / view_scale;
        let max_scroll_y = ((img_h as f32) - visible_img_h).max(0.0);

        #[cfg(test)]
        let frame_pixmap =
            Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "创建渲染帧缓冲失败".to_string())?;

        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut pt);
        }

        let mut state = Self {
            hwnd: std::ptr::null_mut(),
            capture,
            stitched_view: Some(StitchedView {
                pixmap: stitched_pixmap,
                view_scale,
                scroll_y: 0.0,
                max_scroll_y,
            }),
            #[cfg(test)]
            frame_pixmap,
            gpu_renderer: None,
            mode: InteractionMode::Ready,
            cursor_x: pt.x,
            cursor_y: pt.y,
            hover_snap_rect: viewport,
            selection: Some(viewport),
            active_tool: None,
            shape_kind: ShapeKind::Rect,
            shape_style: ShapeStyle::Outline,
            pen_kind: PenKind::Normal,
            eraser_mode: EraserMode::Brush,
            text_bold: false,
            text_italic: false,
            text_outline: false,
            color_idx: 0,
            tool_sizes: ToolSizeState::default(),
            wheel_accum: WheelAccumulator::new(),
            mosaic_mode: MosaicMode::Pixelate,
            history: AnnotationHistory::new(),
            selected_index: None,
            active_draft: None,
            draft_rev: 0,
            rect_anchor_ann: (0.0, 0.0),
            inline_text: None,
            toolbar_layout: None,
            subbar_layout: None,
            hovered_action: None,
            hovered_subbar: None,
            hovered_slider: false,
            hovered_text_index: None,
            hovered_eraser_index: None,
            hovered_inline_border: false,
            hovered_font_trigger: false,
            font_dropdown_open: false,
            hovered_font_preset: None,
            magnifier_rgb_mode: false,
            size_hud: None,
            toast_message: initial_toast.map(|m| (m, Instant::now() + Duration::from_millis(2600))),
            committed_sel_cache: None,
            draft_mosaic_cache: None,
            last_single_click_stamp: None,
            dirty: true,
            pending_destroy: false,
            outcome: None,
        };
        state.recompute_bars();
        Ok(state)
    }

    /// Explicitly drops all GPU swap chain, bitmap cache, brush, and DirectWrite resources.
    fn release_gpu_resources(&mut self) {
        self.gpu_renderer = None;
    }

    /// Renders a GPU frame if `self.dirty` is set, recovering automatically once on `DeviceLost`.
    fn render_gpu_if_needed(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Err(err) = self.render_gpu_with_recovery(1) {
            tracing::warn!(%err, "screenshot overlay GPU frame render failed");
        }
    }

    /// Renders a frame through `OverlayGpuRenderer` with automatic one-shot rebuild on device loss.
    fn render_gpu_with_recovery(&mut self, sync_interval: u32) -> Result<(), String> {
        if self.hwnd.is_null() {
            return Ok(());
        }
        if self.gpu_renderer.is_none() {
            self.gpu_renderer = Some(OverlayGpuRenderer::new(self.hwnd, &self.capture)?);
        }
        let mut attempt = 0u8;
        loop {
            let Some(mut renderer) = self.gpu_renderer.take() else {
                return Err("GPU 渲染器未就绪".to_string());
            };
            let res = renderer.render_frame(self, sync_interval);
            match res {
                Ok(()) => {
                    self.gpu_renderer = Some(renderer);
                    return Ok(());
                }
                Err(OverlayRenderError::DeviceLost(reason)) if attempt == 0 => {
                    attempt += 1;
                    tracing::warn!(%reason, "Overlay GPU device lost; rebuilding renderer and retrying once");
                    drop(renderer);
                    self.gpu_renderer = Some(OverlayGpuRenderer::new(self.hwnd, &self.capture)?);
                }
                Err(OverlayRenderError::DeviceLost(reason)) => {
                    drop(renderer);
                    return Err(format!("GPU 设备丢失且重建失败：{reason}"));
                }
                Err(OverlayRenderError::Other(msg)) => {
                    self.gpu_renderer = Some(renderer);
                    return Err(msg);
                }
            }
        }
    }

    pub(super) fn is_stitched_review(&self) -> bool {
        self.stitched_view.is_some()
    }

    /// Converts virtual desktop cursor coordinates `(vx, vy)` into annotation coordinate space
    /// (virtual desktop pixels in normal capture; full-resolution image pixels in stitched review).
    pub(super) fn screen_to_ann_point(&self, vx: i32, vy: i32) -> (f32, f32) {
        if let (Some(sv), Some(vp)) = (&self.stitched_view, self.selection) {
            (
                (vx - vp.left) as f32 / sv.view_scale,
                (vy - vp.top) as f32 / sv.view_scale + sv.scroll_y,
            )
        } else {
            (vx as f32, vy as f32)
        }
    }

    fn ann_scale_factor(&self) -> f32 {
        self.stitched_view
            .as_ref()
            .map_or(1.0, |sv| 1.0 / sv.view_scale.max(0.05))
    }

    fn ann_to_screen_point(&self, ax: f32, ay: f32) -> (i32, i32) {
        if let (Some(sv), Some(vp)) = (&self.stitched_view, self.selection) {
            (
                vp.left + (ax * sv.view_scale).round() as i32,
                vp.top + ((ay - sv.scroll_y) * sv.view_scale).round() as i32,
            )
        } else {
            (ax.round() as i32, ay.round() as i32)
        }
    }

    pub(super) fn ann_to_local_f32(&self, ax: f32, ay: f32) -> (f32, f32) {
        let ox = self.capture.virtual_bounds.left as f32;
        let oy = self.capture.virtual_bounds.top as f32;
        if let (Some(sv), Some(vp)) = (&self.stitched_view, self.selection) {
            (
                vp.left as f32 - ox + ax * sv.view_scale,
                vp.top as f32 - oy + (ay - sv.scroll_y) * sv.view_scale,
            )
        } else {
            (ax - ox, ay - oy)
        }
    }

    /// Clip rect in annotation coordinate space matching rendering bounds for text hit-testing & clamping.
    pub(super) fn annotation_clip_rect(&self) -> Option<ScreenRect> {
        if let Some(sv) = &self.stitched_view {
            Some(ScreenRect::new(
                0,
                0,
                sv.pixmap.width() as i32,
                sv.pixmap.height() as i32,
            ))
        } else {
            self.selection
        }
    }

    fn selected_annotation_tool(&self) -> Option<AnnotationTool> {
        self.selected_index
            .and_then(|i| self.history.items().get(i))
            .map(Annotation::tool)
    }

    pub(super) fn subbar_tool(&self) -> Option<AnnotationTool> {
        if self.inline_text.is_some() {
            return Some(AnnotationTool::Text);
        }
        self.active_tool.or_else(|| self.selected_annotation_tool())
    }

    pub(super) fn live_excluded_index(&self) -> Option<usize> {
        if let Some(idx) = self.inline_text.as_ref().and_then(|ed| ed.editing_index) {
            return Some(idx);
        }
        if let Some(idx) = self.selected_index
            && let Some(ann) = self.history.items().get(idx)
            && !matches!(ann, Annotation::Mosaic { .. } | Annotation::Eraser { .. })
        {
            // Keep partially erased annotations inside exact stack order so they never flash un-erased.
            let has_later_eraser = self
                .history
                .items()
                .get(idx.saturating_add(1)..)
                .is_some_and(|rest| rest.iter().any(|a| matches!(a, Annotation::Eraser { .. })));
            if !has_later_eraser {
                return Some(idx);
            }
        }
        None
    }

    fn anchor_action_for_tool(tool: AnnotationTool) -> ToolbarAction {
        match tool {
            AnnotationTool::Shape => ToolbarAction::ToolShape,
            AnnotationTool::Arrow => ToolbarAction::ToolArrow,
            AnnotationTool::Pen => ToolbarAction::ToolPen,
            AnnotationTool::Number => ToolbarAction::ToolNumber,
            AnnotationTool::Mosaic => ToolbarAction::ToolMosaic,
            AnnotationTool::Text => ToolbarAction::ToolText,
            AnnotationTool::Eraser => ToolbarAction::ToolEraser,
        }
    }

    fn subbar_kind_for_tool(&self, tool: AnnotationTool) -> SubBarKind {
        match tool {
            AnnotationTool::Shape => SubBarKind::Shape,
            AnnotationTool::Arrow => SubBarKind::Arrow,
            AnnotationTool::Pen => SubBarKind::Pen,
            AnnotationTool::Number => SubBarKind::Number,
            AnnotationTool::Mosaic => SubBarKind::Mosaic,
            AnnotationTool::Text => SubBarKind::Text,
            AnnotationTool::Eraser => SubBarKind::Eraser {
                brush_mode: self.eraser_mode == EraserMode::Brush,
            },
        }
    }

    pub(super) fn stitched_scroll_key(&self) -> Option<(u32, u32)> {
        self.stitched_view
            .as_ref()
            .map(|sv| (norm_f32_bits(sv.scroll_y), norm_f32_bits(sv.view_scale)))
    }

    fn current_selection_cache_key(&self, selection: ScreenRect) -> SelectionCacheKey {
        SelectionCacheKey {
            selection,
            history_rev: self.history.revision(),
            excluded_index: self.live_excluded_index(),
            stitched_scroll_key: self.stitched_scroll_key(),
        }
    }

    fn max_inline_text_wrap_cap(&self) -> i32 {
        if let Some(sv) = &self.stitched_view {
            ((TEXT_MAX_WRAP_WIDTH_PX as f32) * sv.view_scale)
                .round()
                .max(TEXT_MIN_WRAP_WIDTH_PX as f32) as i32
        } else {
            TEXT_MAX_WRAP_WIDTH_PX
        }
    }

    fn wheel_target_tool(&self) -> Option<AnnotationTool> {
        if self.inline_text.is_some() {
            return Some(AnnotationTool::Text);
        }
        if let Some(tool) = self.selected_annotation_tool()
            && !matches!(tool, AnnotationTool::Mosaic | AnnotationTool::Eraser)
        {
            return Some(tool);
        }
        match self.active_tool {
            Some(AnnotationTool::Eraser) if self.eraser_mode == EraserMode::Object => None,
            other => other,
        }
    }

    fn sync_style_from_annotation(&mut self, ann: &Annotation) {
        let mon = self.active_monitor_for_selection();
        let unit = (mon.scale() * self.ann_scale_factor()).max(0.25);
        if let Some(color) = ann.color()
            && let Some(idx) = find_palette_index(color)
        {
            self.color_idx = idx;
        }
        match ann {
            Annotation::Shape {
                kind,
                style,
                stroke_width,
                ..
            } => {
                self.shape_kind = *kind;
                self.shape_style = *style;
                self.tool_sizes.stroke_width_dp = (stroke_width / unit).clamp(
                    super::annotation::STROKE_WIDTH_MIN_DP,
                    super::annotation::STROKE_WIDTH_MAX_DP,
                );
            }
            Annotation::Arrow { stroke_width, .. } => {
                self.tool_sizes.stroke_width_dp = (stroke_width / unit).clamp(
                    super::annotation::STROKE_WIDTH_MIN_DP,
                    super::annotation::STROKE_WIDTH_MAX_DP,
                );
            }
            Annotation::Pen {
                kind, stroke_width, ..
            } => {
                self.pen_kind = *kind;
                match kind {
                    PenKind::Normal => {
                        self.tool_sizes.pen_width_dp = (stroke_width / unit).clamp(
                            super::annotation::PEN_WIDTH_MIN_DP,
                            super::annotation::PEN_WIDTH_MAX_DP,
                        );
                    }
                    PenKind::Highlighter => {
                        self.tool_sizes.highlighter_width_dp = (stroke_width / unit).clamp(
                            super::annotation::HIGHLIGHTER_WIDTH_MIN_DP,
                            super::annotation::HIGHLIGHTER_WIDTH_MAX_DP,
                        );
                    }
                }
            }
            Annotation::NumberBadge { radius, .. } => {
                self.tool_sizes.badge_radius_dp = (radius / unit).clamp(
                    super::annotation::BADGE_RADIUS_MIN_DP,
                    super::annotation::BADGE_RADIUS_MAX_DP,
                );
            }
            Annotation::Text {
                font_size,
                bold,
                italic,
                outline,
                ..
            } => {
                self.text_bold = *bold;
                self.text_italic = *italic;
                self.text_outline = *outline;
                self.tool_sizes.font_size_dp = (font_size / unit).clamp(
                    super::annotation::FONT_SIZE_MIN_DP,
                    super::annotation::FONT_SIZE_MAX_DP,
                );
            }
            Annotation::Mosaic { .. } | Annotation::Eraser { .. } => {}
        }
    }

    fn select_annotation(&mut self, index: usize) {
        let Some(ann) = self.history.items().get(index).cloned() else {
            return;
        };
        if self.selected_index != Some(index) {
            self.history.break_merge();
        }
        self.selected_index = Some(index);
        self.sync_style_from_annotation(&ann);
        self.recompute_bars();
    }

    fn clear_selection(&mut self) {
        if self.selected_index.take().is_some() {
            self.font_dropdown_open = false;
            self.hovered_font_preset = None;
            self.history.break_merge();
            self.recompute_bars();
        }
    }

    fn reconcile_selection_after_history_change(&mut self, prev_tool: Option<AnnotationTool>) {
        let Some(idx) = self.selected_index else {
            return;
        };
        match self.history.items().get(idx).cloned() {
            Some(ann) if prev_tool.is_none() || prev_tool == Some(ann.tool()) => {
                self.sync_style_from_annotation(&ann);
            }
            _ => {
                self.selected_index = None;
            }
        }
        self.recompute_bars();
    }

    fn apply_selected_annotation_size(&mut self, coalesced: bool) {
        let Some(idx) = self.selected_index else {
            return;
        };
        let Some(curr) = self.history.items().get(idx).cloned() else {
            self.selected_index = None;
            return;
        };
        let mon = self.active_monitor_for_selection();
        let s = mon.scale() * self.ann_scale_factor();
        let mut next = curr.clone();
        match &mut next {
            Annotation::Shape { stroke_width, .. } | Annotation::Arrow { stroke_width, .. } => {
                *stroke_width = self.tool_sizes.stroke_width(s);
            }
            Annotation::Pen {
                kind, stroke_width, ..
            } => {
                *stroke_width = self.tool_sizes.pen_width(*kind, s);
            }
            Annotation::NumberBadge { radius, .. } => {
                *radius = self.tool_sizes.badge_radius(s);
            }
            Annotation::Text { font_size, .. } => {
                *font_size = self.tool_sizes.font_size(s);
            }
            Annotation::Mosaic { .. } | Annotation::Eraser { .. } => return,
        }
        if coalesced {
            let _ = self
                .history
                .replace_at_coalesced(idx, next, HistoryMergeKind::StyleSize);
        } else {
            let _ = self.history.replace_at(idx, next);
        }
    }

    fn apply_selected_annotation_style(&mut self) {
        let Some(idx) = self.selected_index else {
            return;
        };
        let Some(curr) = self.history.items().get(idx).cloned() else {
            self.selected_index = None;
            return;
        };
        let mon = self.active_monitor_for_selection();
        let s = mon.scale() * self.ann_scale_factor();
        let mut next = curr.clone();
        match &mut next {
            Annotation::Shape { kind, style, .. } => {
                *kind = self.shape_kind;
                *style = self.shape_style;
            }
            Annotation::Pen {
                kind, stroke_width, ..
            } => {
                *kind = self.pen_kind;
                *stroke_width = self.tool_sizes.pen_width(self.pen_kind, s);
            }
            Annotation::Text {
                bold,
                italic,
                outline,
                font_size,
                ..
            } => {
                *bold = self.text_bold;
                *italic = self.text_italic;
                *outline = self.text_outline;
                *font_size = self.tool_sizes.font_size(s);
            }
            _ => return,
        }
        let _ = self.history.replace_at(idx, next);
    }

    fn apply_selected_annotation_color(&mut self, color: RgbaColor) {
        let Some(idx) = self.selected_index else {
            return;
        };
        let Some(curr) = self.history.items().get(idx).cloned() else {
            self.selected_index = None;
            return;
        };
        if matches!(curr.tool(), AnnotationTool::Mosaic | AnnotationTool::Eraser) {
            return;
        }
        let next = curr.with_color(color);
        let _ = self.history.replace_at(idx, next);
    }

    fn delete_selected_annotation(&mut self) -> bool {
        let Some(idx) = self.selected_index.take() else {
            return false;
        };
        if self.history.remove_at(idx).is_some() {
            self.recompute_bars();
            self.request_redraw();
            true
        } else {
            self.recompute_bars();
            false
        }
    }

    fn nudge_selected_annotation(&mut self, dx_screen: f32, dy_screen: f32) -> bool {
        let Some(idx) = self.selected_index else {
            return false;
        };
        let Some(mut next) = self.history.items().get(idx).cloned() else {
            self.selected_index = None;
            return false;
        };
        let scale = self.ann_scale_factor();
        let clip = self.annotation_clip_rect();
        next.translate_clamped(dx_screen * scale, dy_screen * scale, clip);
        if self
            .history
            .replace_at_coalesced(idx, next, HistoryMergeKind::Move)
        {
            self.request_redraw();
            true
        } else {
            false
        }
    }

    fn scroll_stitched_by(&mut self, delta_img_px: f32) {
        if self.stitched_view.is_none() {
            return;
        }
        self.commit_inline_text();
        if let Some(sv) = &mut self.stitched_view {
            let next = (sv.scroll_y + delta_img_px).clamp(0.0, sv.max_scroll_y);
            if (next - sv.scroll_y).abs() > 0.25 {
                sv.scroll_y = next;
                self.request_redraw();
            }
        }
    }

    pub(super) fn current_color(&self) -> RgbaColor {
        ANNOTATION_PALETTE[self.color_idx.min(ANNOTATION_PALETTE.len() - 1)]
    }

    pub(super) fn active_monitor_for_selection(&self) -> MonitorInfo {
        let (x, y) = if let Some(sel) = self.selection {
            sel.center()
        } else {
            (self.cursor_x, self.cursor_y)
        };
        find_monitor_at(&self.capture.monitors, x, y, self.capture.virtual_bounds)
    }

    fn recompute_bars(&mut self) {
        if let Some(sel) = self.selection
            && !matches!(
                self.mode,
                InteractionMode::DraggingSelection { .. } | InteractionMode::Hover
            )
        {
            let mon = self.active_monitor_for_selection();
            let tb = ToolbarLayout::compute(sel, mon);
            let sb = self.subbar_tool().map(|tool| {
                let kind = self.subbar_kind_for_tool(tool);
                let anchor = Self::anchor_action_for_tool(tool);
                SubBarLayout::compute(&tb, mon, kind, anchor, ANNOTATION_PALETTE.len())
            });
            self.toolbar_layout = Some(tb);
            self.subbar_layout = sb;
            if self.subbar_tool() != Some(AnnotationTool::Text) {
                self.font_dropdown_open = false;
                self.hovered_font_preset = None;
            }
        } else {
            self.toolbar_layout = None;
            self.subbar_layout = None;
            self.font_dropdown_open = false;
            self.hovered_font_preset = None;
        }
    }

    /// Computes the floating font-size preset dropdown layout anchored to `SubBarKind::Text`'s `value_rect`.
    pub(super) fn font_dropdown_layout(&self) -> Option<(ScreenRect, Vec<(f32, ScreenRect)>)> {
        if !self.font_dropdown_open || self.subbar_tool() != Some(AnnotationTool::Text) {
            return None;
        }
        let sb = self.subbar_layout.as_ref()?;
        let vr = sb.value_rect?;
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let px = |v: f32| -> i32 { (v * s).round().max(1.0) as i32 };
        let pad = px(4.0);
        let item_h = px(24.0);
        let item_gap = px(2.0);
        let menu_w = px(68.0).max(vr.width());
        let count = TEXT_FONT_SIZE_PRESETS.len() as i32;
        let menu_h = pad * 2 + count * item_h + (count - 1).max(0) * item_gap;
        let margin = px(6.0);
        let gap = px(6.0);

        let left = (vr.left + (vr.width() - menu_w) / 2).clamp(
            mon.bounds.left + margin,
            (mon.bounds.right - margin - menu_w).max(mon.bounds.left + margin),
        );
        let above_top = sb.bar_rect.top - gap - menu_h;
        let below_top = sb.bar_rect.bottom + gap;
        let top = if !sb.pointer_on_top {
            if above_top >= mon.bounds.top + margin {
                above_top
            } else {
                below_top.min((mon.bounds.bottom - margin - menu_h).max(mon.bounds.top + margin))
            }
        } else if below_top + menu_h <= mon.bounds.bottom - margin {
            below_top
        } else {
            above_top.max(mon.bounds.top + margin)
        };

        let menu_rect = ScreenRect::new(left, top, left + menu_w, top + menu_h);
        let mut items = Vec::with_capacity(TEXT_FONT_SIZE_PRESETS.len());
        let mut y = top + pad;
        for &sz in &TEXT_FONT_SIZE_PRESETS {
            items.push((
                sz,
                ScreenRect::new(left + pad, y, left + menu_w - pad, y + item_h),
            ));
            y += item_h + item_gap;
        }
        Some((menu_rect, items))
    }

    fn apply_text_font_size_dp(&mut self, next_dp: f32, coalesced: bool) {
        let clamped = next_dp
            .round()
            .clamp(FONT_SIZE_MIN_DP, super::annotation::FONT_SIZE_MAX_DP);
        self.tool_sizes.font_size_dp = clamped;
        self.wheel_accum.reset();
        if self.inline_text.is_some() {
            self.sync_inline_text_style();
        } else if self.selected_annotation_tool() == Some(AnnotationTool::Text) {
            self.apply_selected_annotation_size(coalesced);
        }
        self.show_size_hud(
            self.tool_sizes
                .hud_label(AnnotationTool::Text, self.pen_kind),
        );
        self.request_redraw();
    }

    fn adjust_text_font_size_by_step(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        let target_is_text = self.inline_text.is_some()
            || self.selected_annotation_tool() == Some(AnnotationTool::Text)
            || self.active_tool == Some(AnnotationTool::Text);
        if !target_is_text {
            return;
        }
        let _ = self
            .tool_sizes
            .step_by(AnnotationTool::Text, self.pen_kind, steps);
        if self.inline_text.is_some() {
            self.sync_inline_text_style();
        } else if self.selected_annotation_tool() == Some(AnnotationTool::Text) {
            self.apply_selected_annotation_size(true);
        }
        self.show_size_hud(
            self.tool_sizes
                .hud_label(AnnotationTool::Text, self.pen_kind),
        );
        self.request_redraw();
    }

    /// Handles UI chrome hit-tests at the top of `WM_LBUTTONDOWN` and strictly blocks
    /// blank-area click-through on floating toolbar, sub-bar, and font dropdown menus.
    /// Returns `true` when the click event has been fully consumed.
    fn handle_left_button_down_ui_hit(&mut self, vx: i32, vy: i32) -> bool {
        // 1. Open font-size dropdown menu takes highest priority.
        if let Some((menu_rect, items)) = self.font_dropdown_layout()
            && menu_rect.contains(vx, vy)
        {
            if let Some((preset, _)) = items.into_iter().find(|(_, r)| r.contains(vx, vy)) {
                self.font_dropdown_open = false;
                self.hovered_font_preset = None;
                self.apply_text_font_size_dp(preset, false);
            }
            return true;
        }

        // 2. Main floating toolbar buttons + blank padding/divider absorption.
        if let Some(tb) = &self.toolbar_layout {
            if let Some(act) = tb.hit_test(vx, vy) {
                self.font_dropdown_open = false;
                self.hovered_font_preset = None;
                self.execute_action(act);
                return true;
            }
            if tb.bar_rect.contains(vx, vy) {
                return true;
            }
        }

        // 3. Secondary contextual sub-bar: items, font-size dropdown trigger, mosaic slider, and blank area block.
        if let Some(sb) = self.subbar_layout.clone() {
            if let Some(sb_item) = sb.hit_test(vx, vy) {
                self.font_dropdown_open = false;
                self.hovered_font_preset = None;
                self.handle_subbar_click(sb_item);
                return true;
            }
            if self.subbar_tool() == Some(AnnotationTool::Text)
                && sb.value_rect.is_some_and(|vr| vr.contains(vx, vy))
            {
                self.font_dropdown_open = !self.font_dropdown_open;
                self.hovered_font_preset = None;
                self.request_redraw();
                return true;
            }
            if sb.hit_test_slider(vx, vy)
                && let Some(ratio) = sb.slider_ratio_for_x(vx)
            {
                self.font_dropdown_open = false;
                self.tool_sizes.set_mosaic_strength_from_ratio(ratio);
                self.mode = InteractionMode::DraggingMosaicSlider;
                if !self.hwnd.is_null() {
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                }
                self.request_redraw();
                return true;
            }
            if sb.bar_rect.contains(vx, vy) {
                return true;
            }
        }

        // 4. Clicking outside while font dropdown is open cleanly dismisses it without penetrating canvas.
        if self.font_dropdown_open {
            self.font_dropdown_open = false;
            self.hovered_font_preset = None;
            self.request_redraw();
            return true;
        }
        false
    }

    fn caret_blink_interval_ms() -> u32 {
        // SAFETY: Standard Win32 system caret blink time query (`u32::MAX` means blinking disabled).
        let ms = unsafe { GetCaretBlinkTime() };
        if ms == 0 || ms == u32::MAX {
            530
        } else {
            ms.clamp(300, 800)
        }
    }

    fn reset_caret_blink(&mut self) {
        if let Some(ed) = &mut self.inline_text {
            ed.caret_visible = true;
        }
        if !self.hwnd.is_null() && self.inline_text.is_some() {
            // SAFETY: Resets the caret blink timer on our live overlay window.
            unsafe {
                SetTimer(
                    self.hwnd,
                    TIMER_CARET_BLINK,
                    Self::caret_blink_interval_ms(),
                    None,
                );
            }
        }
    }

    fn stop_caret_blink(&self) {
        if !self.hwnd.is_null() {
            // SAFETY: Cleanly stops the caret blink timer if active.
            unsafe {
                KillTimer(self.hwnd, TIMER_CARET_BLINK);
            }
        }
    }

    fn set_ime_enabled(&self, enabled: bool) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: Detaches/re-attaches the default IME context for this overlay HWND only,
        // without mutating the user's global Chinese/English IME state.
        unsafe {
            let _ = ImmAssociateContextEx(
                self.hwnd,
                std::ptr::null_mut(),
                if enabled { IACE_DEFAULT } else { 0 },
            );
        }
    }

    fn sync_ime_candidate_pos(&self) {
        let Some(ed) = &self.inline_text else {
            return;
        };
        let Some(guard) = ImmContextGuard::acquire(self.hwnd) else {
            return;
        };
        let (cx, cy) = ed.caret_client_pos(
            self.capture.virtual_bounds.left,
            self.capture.virtual_bounds.top,
        );
        let lh = ed.line_h.max(16);
        let comp_form = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT { x: cx, y: cy },
            rcArea: RECT {
                left: cx,
                top: cy,
                right: cx + 2,
                bottom: cy + lh,
            },
        };
        let cand_form = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT { x: cx, y: cy + lh },
            rcArea: RECT {
                left: cx,
                top: cy,
                right: cx + 2,
                bottom: cy + lh,
            },
        };
        // SAFETY: `guard.handle()` is a live HIMC owned by `self.hwnd` for this call duration.
        unsafe {
            let _ = ImmSetCompositionWindow(guard.handle(), &comp_form);
            let _ = ImmSetCandidateWindow(guard.handle(), &cand_form);
        }
    }

    fn cancel_ime_composition(&self) {
        if let Some(guard) = ImmContextGuard::acquire(self.hwnd) {
            // SAFETY: Cancels any pending un-committed IME composition cleanly.
            unsafe {
                let _ = ImmNotifyIME(guard.handle(), NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            }
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_message = Some((msg.into(), Instant::now() + Duration::from_millis(2400)));
        if !self.hwnd.is_null() {
            // SAFETY: Valid overlay window timer.
            unsafe {
                SetTimer(self.hwnd, TIMER_TOAST_CLEAR, 2450, None);
            }
        }
        self.request_redraw();
    }

    fn show_size_hud(&mut self, label: String) {
        self.size_hud = Some((
            label,
            Instant::now() + Duration::from_millis(SIZE_HUD_DURATION_MS),
        ));
        if !self.hwnd.is_null() {
            // SAFETY: Resets or creates the lightweight HUD auto-dismiss timer on our overlay HWND.
            unsafe {
                SetTimer(
                    self.hwnd,
                    TIMER_SIZE_HUD_CLEAR,
                    (SIZE_HUD_DURATION_MS + 20) as u32,
                    None,
                );
            }
        }
    }

    pub(super) fn clear_size_hud(&mut self) {
        self.size_hud = None;
        if !self.hwnd.is_null() {
            // SAFETY: Cleanly destroys the HUD timer when no longer needed.
            unsafe {
                KillTimer(self.hwnd, TIMER_SIZE_HUD_CLEAR);
            }
        }
    }

    fn update_inline_editor_ann_origin(&mut self) {
        if let Some(ed) = &mut self.inline_text {
            let tx = ed.origin_x + TEXT_EDIT_MARGIN_X_PX;
            let ty = ed.origin_y + TEXT_EDIT_PAD_Y_PX;
            let ann_origin = if let (Some(sv), Some(vp)) = (&self.stitched_view, self.selection) {
                (
                    (tx - vp.left) as f32 / sv.view_scale,
                    (ty - vp.top) as f32 / sv.view_scale + sv.scroll_y,
                )
            } else {
                (tx as f32, ty as f32)
            };
            ed.ann_origin = ann_origin;
        }
    }

    /// Recomputes layout/bounds, resets caret blink, syncs IME position, and schedules a GPU redraw.
    fn refresh_inline_text_after_edit(&mut self, relayout: bool) {
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let selection = self.selection;
        let max_wrap_cap = self.max_inline_text_wrap_cap();
        if relayout {
            if let Some(ed) = &mut self.inline_text {
                ed.relayout(selection, max_wrap_cap, s);
            }
            self.update_inline_editor_ann_origin();
        }
        self.reset_caret_blink();
        self.sync_ime_candidate_pos();
        self.request_redraw();
    }

    /// Updates the active canvas-native inline text editor's style and layout live when the user
    /// scrolls the wheel or toggles Bold / Italic / Outline / Color / Font Size while typing.
    fn sync_inline_text_style(&mut self) {
        if self.inline_text.is_none() {
            return;
        }
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let next_font_size = self.tool_sizes.font_size(s);
        let next_ann_font_size = next_font_size * self.ann_scale_factor();
        let next_color = self.current_color();
        let selection = self.selection;
        let max_wrap_cap = self.max_inline_text_wrap_cap();

        if let Some(ed) = &mut self.inline_text {
            ed.font_size = next_font_size;
            ed.ann_font_size = next_ann_font_size;
            ed.color = next_color;
            ed.bold = self.text_bold;
            ed.italic = self.text_italic;
            ed.outline = self.text_outline;
            ed.relayout(selection, max_wrap_cap, s);
        }
        self.update_inline_editor_ann_origin();
        self.reset_caret_blink();
        self.sync_ime_candidate_pos();
        self.request_redraw();
    }

    fn handle_inline_text_keydown(&mut self, vk: i32, ctrl: bool, shift: bool) -> bool {
        if self.inline_text.is_none() {
            return false;
        }
        if vk == VK_PROCESSKEY_CODE {
            return true;
        }
        if vk == VK_ESCAPE as i32 {
            if self.font_dropdown_open {
                self.font_dropdown_open = false;
                self.hovered_font_preset = None;
                self.request_redraw();
            } else {
                self.cancel_inline_text();
            }
            return true;
        }
        if vk == VK_RETURN as i32 && ctrl {
            self.commit_inline_text();
            return true;
        }
        if ctrl && matches!(vk, VK_OEM_PLUS_KEY | VK_ADD_KEY) {
            self.adjust_text_font_size_by_step(1);
            return true;
        }
        if ctrl && matches!(vk, VK_OEM_MINUS_KEY | VK_SUBTRACT_KEY) {
            self.adjust_text_font_size_by_step(-1);
            return true;
        }

        let mut text_changed = false;
        let mut nav_or_sel_changed = false;

        if let Some(ed) = &mut self.inline_text {
            if ctrl {
                match vk {
                    x if x == 'A' as i32 => {
                        ed.draft.select_all();
                        nav_or_sel_changed = true;
                    }
                    x if x == 'C' as i32 => {
                        if let Some(sel_txt) = ed.draft.selected_text() {
                            let _ = write_text_to_clipboard(sel_txt);
                        }
                    }
                    x if x == 'X' as i32 => {
                        if let Some(sel_txt) = ed.draft.selected_text().map(str::to_string) {
                            let _ = write_text_to_clipboard(&sel_txt);
                            text_changed = ed.draft.delete_selection();
                        }
                    }
                    x if x == 'V' as i32 => {
                        if let Some(clip_txt) = read_text_from_clipboard() {
                            ed.draft.insert_text(&clip_txt);
                            text_changed = true;
                        }
                    }
                    x if x == 'Z' as i32 && shift => {
                        text_changed = ed.draft.redo();
                    }
                    x if x == 'Z' as i32 => {
                        text_changed = ed.draft.undo();
                    }
                    x if x == 'Y' as i32 => {
                        text_changed = ed.draft.redo();
                    }
                    x if x == VK_BACK as i32 => {
                        let prev_len = ed.draft.text().len();
                        let had_sel = ed.draft.has_selection();
                        ed.draft.backspace_word();
                        text_changed = had_sel || ed.draft.text().len() != prev_len;
                    }
                    x if x == VK_DELETE as i32 => {
                        let prev_len = ed.draft.text().len();
                        let had_sel = ed.draft.has_selection();
                        ed.draft.delete_word_forward();
                        text_changed = had_sel || ed.draft.text().len() != prev_len;
                    }
                    x if x == VK_LEFT as i32 => {
                        ed.draft.move_left(shift, true);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_RIGHT as i32 => {
                        ed.draft.move_right(shift, true);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_UP as i32 => {
                        ed.draft.move_up(&ed.layout, shift, true);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_DOWN as i32 => {
                        ed.draft.move_down(&ed.layout, shift, true);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_HOME as i32 => {
                        ed.draft.move_home(&ed.layout, shift, true);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_END as i32 => {
                        ed.draft.move_end(&ed.layout, shift, true);
                        nav_or_sel_changed = true;
                    }
                    _ => {}
                }
            } else {
                match vk {
                    x if x == VK_RETURN as i32 => {
                        ed.draft.insert_newline();
                        text_changed = true;
                    }
                    x if x == VK_BACK as i32 => {
                        let prev_len = ed.draft.text().len();
                        let had_sel = ed.draft.has_selection();
                        ed.draft.backspace();
                        text_changed = had_sel || ed.draft.text().len() != prev_len;
                    }
                    x if x == VK_DELETE as i32 => {
                        let prev_len = ed.draft.text().len();
                        let had_sel = ed.draft.has_selection();
                        ed.draft.delete_forward();
                        text_changed = had_sel || ed.draft.text().len() != prev_len;
                    }
                    x if x == VK_LEFT as i32 => {
                        ed.draft.move_left(shift, false);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_RIGHT as i32 => {
                        ed.draft.move_right(shift, false);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_UP as i32 => {
                        ed.draft.move_up(&ed.layout, shift, false);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_DOWN as i32 => {
                        ed.draft.move_down(&ed.layout, shift, false);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_HOME as i32 => {
                        ed.draft.move_home(&ed.layout, shift, false);
                        nav_or_sel_changed = true;
                    }
                    x if x == VK_END as i32 => {
                        ed.draft.move_end(&ed.layout, shift, false);
                        nav_or_sel_changed = true;
                    }
                    _ => {}
                }
            }
            if nav_or_sel_changed && !text_changed {
                ed.visual_caret = ed.draft.display_text_with_preedit().2;
            }
        }

        if text_changed || nav_or_sel_changed {
            self.refresh_inline_text_after_edit(text_changed);
        }
        true
    }

    fn handle_inline_text_char(&mut self, ch_u16: u16, ctrl_no_altgr: bool) -> bool {
        if self.inline_text.is_none() {
            return false;
        }
        if ctrl_no_altgr || ch_u16 < 0x20 || ch_u16 == 0x7F {
            return true;
        }

        let mut inserted = false;
        if let Some(ed) = &mut self.inline_text {
            if (0xD800..=0xDBFF).contains(&ch_u16) {
                ed.pending_high_surrogate = Some(ch_u16);
                return true;
            }
            let ch = if (0xDC00..=0xDFFF).contains(&ch_u16) {
                ed.pending_high_surrogate.take().and_then(|hi| {
                    char::decode_utf16([hi, ch_u16]).next().and_then(Result::ok)
                })
            } else {
                ed.pending_high_surrogate = None;
                char::from_u32(u32::from(ch_u16))
            };
            if let Some(c) = ch {
                let mut buf = [0u8; 4];
                ed.draft.insert_text(c.encode_utf8(&mut buf));
                inserted = true;
            }
        }
        if inserted {
            self.refresh_inline_text_after_edit(true);
        }
        true
    }

    fn handle_ime_composition(&mut self, flags: u32) {
        if self.inline_text.is_none() {
            return;
        }

        let mut result_str = None;
        let mut comp_update: Option<Option<ImePreedit>> = None;
        if let Some(guard) = ImmContextGuard::acquire(self.hwnd) {
            if (flags & GCS_RESULTSTR) != 0 {
                result_str = read_imm_composition_utf16(guard.handle(), GCS_RESULTSTR);
            }
            if (flags & GCS_COMPSTR) != 0 {
                let comp = read_imm_composition_utf16(guard.handle(), GCS_COMPSTR)
                    .unwrap_or_default();
                if comp.is_empty() {
                    comp_update = Some(None);
                } else {
                    let cursor_u16 = read_imm_cursor_pos(guard.handle());
                    let cursor_b = utf16_index_to_utf8_byte(&comp, cursor_u16);
                    comp_update = Some(Some(ImePreedit::new(comp, cursor_b)));
                }
            } else if flags == 0 {
                comp_update = Some(None);
            }
        }

        let mut changed = false;
        if let Some(ed) = &mut self.inline_text {
            if let Some(res) = result_str
                && !res.is_empty()
            {
                ed.draft.commit_ime_result(&res);
                changed = true;
            }
            if let Some(pre) = comp_update
                && ed.draft.ime_preedit() != pre.as_ref()
            {
                ed.draft.set_ime_preedit(pre);
                changed = true;
            }
        }
        if changed {
            self.refresh_inline_text_after_edit(true);
        } else {
            self.sync_ime_candidate_pos();
        }
    }

    fn adjust_active_tool_size_by_wheel(&mut self, delta: i16) {
        let Some(tool) = self.wheel_target_tool() else {
            return;
        };
        let steps = self.wheel_accum.push_delta(delta);
        if steps == 0 {
            return;
        }
        let _ = self.tool_sizes.step_by(tool, self.pen_kind, steps);
        if tool == AnnotationTool::Text && self.inline_text.is_some() {
            self.sync_inline_text_style();
            self.show_size_hud(self.tool_sizes.hud_label(tool, self.pen_kind));
            self.request_redraw();
        } else {
            if self.selected_annotation_tool() == Some(tool) {
                self.apply_selected_annotation_size(true);
            }
            self.show_size_hud(self.tool_sizes.hud_label(tool, self.pen_kind));
            self.request_redraw();
        }
    }

    /// Unified `WM_MOUSEWHEEL` dispatcher:
    /// - Normal capture: wheel adjusts the selected annotation or active tool's continuous size directly.
    /// - Stitched long-image review: plain wheel scrolls the long image; `Ctrl + wheel`,
    ///   hovering over the style sub-bar, or scrolling while editing inline text resizes the tool/selection.
    fn handle_mouse_wheel(&mut self, wx: i32, wy: i32, delta: i16, ctrl: bool) {
        self.cursor_x = wx;
        self.cursor_y = wy;
        let over_subbar = self
            .subbar_layout
            .as_ref()
            .is_some_and(|sb| sb.bar_rect.contains(wx, wy));

        if self.is_stitched_review() {
            if self.wheel_target_tool().is_some()
                && (ctrl || over_subbar || self.inline_text.is_some())
            {
                self.adjust_active_tool_size_by_wheel(delta);
            } else {
                let step = -(f32::from(delta) / 120.0) * 120.0;
                self.scroll_stitched_by(step);
            }
        } else if self.wheel_target_tool().is_some() {
            self.adjust_active_tool_size_by_wheel(delta);
        }
    }

    fn request_redraw(&mut self) {
        self.dirty = true;
        if !self.hwnd.is_null() {
            // SAFETY: Invalidates overlay client area without erasing background; GPU presents next frame.
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    #[cfg(test)]
    fn active_magnifier_dirty_local(&self) -> Option<ScreenRect> {
        if !matches!(
            self.mode,
            InteractionMode::Hover
                | InteractionMode::DraggingSelection { .. }
                | InteractionMode::ResizingSelection { .. }
        ) {
            return None;
        }
        let mon = find_monitor_at(
            &self.capture.monitors,
            self.cursor_x,
            self.cursor_y,
            self.capture.virtual_bounds,
        );
        let pad_x = (10.0 * mon.scale()).ceil() as i32;
        let pad_top = (3.0 * mon.scale()).ceil() as i32;
        let pad_bottom = (14.0 * mon.scale()).ceil() as i32;
        let base = compute_magnifier_rect(self.cursor_x, self.cursor_y, mon).offset_by(
            -self.capture.virtual_bounds.left,
            -self.capture.virtual_bounds.top,
        );
        Some(ScreenRect::new(
            base.left.saturating_sub(pad_x),
            base.top.saturating_sub(pad_top),
            base.right.saturating_add(pad_x),
            base.bottom.saturating_add(pad_bottom),
        ))
    }

    pub(super) fn compute_size_hud_rect(&self, label: &str) -> (MonitorInfo, ScreenRect) {
        let mon = find_monitor_at(
            &self.capture.monitors,
            self.cursor_x,
            self.cursor_y,
            self.capture.virtual_bounds,
        );
        let s = mon.scale();
        let font_px = (12.0 * s).round() as i32;
        let (tw, th) = measure_text(label, font_px, false, None);
        let pad_x = (10.0 * s).round() as i32;
        let pad_y = (5.0 * s).round() as i32;
        let w = tw + pad_x * 2;
        let h = th + pad_y * 2;
        let margin = (8.0 * s).round() as i32;

        let extra_clearance = match self.active_tool {
            Some(AnnotationTool::Mosaic) => (self.tool_sizes.mosaic_brush_radius(s) * 0.72)
                .round()
                .min(54.0 * s) as i32,
            Some(AnnotationTool::Eraser) if self.eraser_mode == EraserMode::Brush => {
                (self.tool_sizes.eraser_radius(s) * 0.72)
                    .round()
                    .min(54.0 * s) as i32
            }
            _ => 0,
        };
        let off_x = (14.0 * s).round() as i32 + extra_clearance;
        let off_y = (14.0 * s).round() as i32 + extra_clearance;

        let left = if self.cursor_x + off_x + w <= mon.bounds.right - margin {
            self.cursor_x + off_x
        } else {
            (self.cursor_x - off_x - w).clamp(
                mon.bounds.left + margin,
                (mon.bounds.right - margin - w).max(mon.bounds.left + margin),
            )
        };
        let top = if self.cursor_y - off_y - h >= mon.bounds.top + margin {
            self.cursor_y - off_y - h
        } else {
            (self.cursor_y + off_y).clamp(
                mon.bounds.top + margin,
                (mon.bounds.bottom - margin - h).max(mon.bounds.top + margin),
            )
        };
        let shadow_pad = (16.0 * s).round() as i32;
        let rect = ScreenRect::new(left, top, left + w, top + h).inflate(shadow_pad);
        (mon, rect)
    }

    fn commit_inline_text(&mut self) {
        if let Some(editor) = self.inline_text.take() {
            self.stop_caret_blink();
            self.cancel_ime_composition();
            self.set_ime_enabled(false);
            self.hovered_inline_border = false;
            self.font_dropdown_open = false;
            self.hovered_font_preset = None;
            let text = editor.read_text();
            let editing_index = editor.editing_index;
            let origin = editor.ann_origin;
            let color = editor.color;
            let font_size = editor.ann_font_size;
            let bold = editor.bold;
            let italic = editor.italic;
            let outline = editor.outline;
            drop(editor);

            match editing_index {
                Some(idx) => {
                    if text.trim().is_empty() {
                        // Clearing an existing text annotation removes it (undoable via Ctrl+Z).
                        let _ = self.history.remove_at(idx);
                        self.selected_index = None;
                    } else {
                        let _ = self.history.replace_at(
                            idx,
                            Annotation::Text {
                                origin,
                                content: text,
                                color,
                                font_size,
                                bold,
                                italic,
                                outline,
                            },
                        );
                        self.selected_index = Some(idx);
                    }
                }
                None => {
                    if !text.trim().is_empty() {
                        self.history.push(Annotation::Text {
                            origin,
                            content: text,
                            color,
                            font_size,
                            bold,
                            italic,
                            outline,
                        });
                        self.selected_index = self.history.items().len().checked_sub(1);
                    }
                }
            }
            self.recompute_bars();
            self.request_redraw();
        }
    }

    fn cancel_inline_text(&mut self) {
        if let Some(editor) = self.inline_text.take() {
            self.stop_caret_blink();
            self.cancel_ime_composition();
            self.set_ime_enabled(false);
            self.hovered_inline_border = false;
            self.font_dropdown_open = false;
            self.hovered_font_preset = None;
            let editing_index = editor.editing_index;
            drop(editor);
            if let Some(idx) = editing_index
                && idx < self.history.items().len()
            {
                self.selected_index = Some(idx);
                if let Some(ann) = self.history.items().get(idx).cloned() {
                    self.sync_style_from_annotation(&ann);
                }
            }
            self.recompute_bars();
            self.request_redraw();
        }
    }

    fn spawn_inline_text_at(&mut self, vx: i32, vy: i32) {
        self.commit_inline_text();
        let mon = self.active_monitor_for_selection();
        let font_size = self.tool_sizes.font_size(mon.scale());
        let color = self.current_color();
        self.spawn_inline_text_editor(
            None,
            vx - TEXT_EDIT_MARGIN_X_PX,
            vy - TEXT_EDIT_PAD_Y_PX,
            "",
            color,
            font_size,
            self.text_bold,
            self.text_italic,
            self.text_outline,
        );
    }

    /// Re-opens an existing `Annotation::Text` in place with its original content pre-filled,
    /// caret positioned at the end, and the static text hidden until commit or cancel.
    fn open_inline_text_for_existing(&mut self, index: usize) -> bool {
        self.commit_inline_text();
        let Some(Annotation::Text {
            origin,
            content,
            color,
            font_size,
            bold,
            italic,
            outline,
        }) = self.history.items().get(index).cloned()
        else {
            return false;
        };
        let Some(sel) = self.selection else {
            return false;
        };

        // Ensure the annotation is scrolled inside the viewport in stitched long-image review mode.
        if let Some(sv) = &mut self.stitched_view {
            let vis_h = sel.height() as f32 / sv.view_scale.max(0.05);
            if origin.1 < sv.scroll_y || origin.1 > sv.scroll_y + vis_h - 32.0 {
                sv.scroll_y = (origin.1 - 40.0).clamp(0.0, sv.max_scroll_y);
            }
        }

        let (vx, vy) = self.ann_to_screen_point(origin.0, origin.1);
        let screen_font_size = (font_size / self.ann_scale_factor()).max(FONT_SIZE_MIN_DP);
        self.select_annotation(index);
        self.hovered_text_index = None;
        self.spawn_inline_text_editor(
            Some(index),
            vx - TEXT_EDIT_MARGIN_X_PX,
            vy - TEXT_EDIT_PAD_Y_PX,
            &content,
            color,
            screen_font_size,
            bold,
            italic,
            outline,
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_inline_text_editor(
        &mut self,
        editing_index: Option<usize>,
        anchor_x: i32,
        anchor_y: i32,
        initial_text: &str,
        color: RgbaColor,
        font_size: f32,
        bold: bool,
        italic: bool,
        outline: bool,
    ) {
        if self.selection.is_none() {
            return;
        }
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let max_wrap_cap = self.max_inline_text_wrap_cap();
        let ann_font_size = font_size * self.ann_scale_factor();
        let mut editor = InlineTextEditor::new(
            editing_index,
            anchor_x,
            anchor_y,
            initial_text,
            color,
            font_size,
            ann_font_size,
            bold,
            italic,
            outline,
            self.selection,
            max_wrap_cap,
            s,
        );
        let tx = editor.origin_x + TEXT_EDIT_MARGIN_X_PX;
        let ty = editor.origin_y + TEXT_EDIT_PAD_Y_PX;
        editor.ann_origin = self.screen_to_ann_point(tx, ty);
        self.inline_text = Some(editor);
        self.hovered_inline_border = false;
        self.reset_caret_blink();
        self.set_ime_enabled(true);
        self.sync_ime_candidate_pos();
        self.recompute_bars();
        self.request_redraw();
    }

    /// Resolves a left double-click cleanly regardless of which annotation tool is active:
    /// double-clicking ANY existing `Annotation::Text` always re-opens inline text editing.
    fn resolve_double_click_action(&self, vx: i32, vy: i32) -> DoubleClickAction {
        if self
            .toolbar_layout
            .as_ref()
            .is_some_and(|tb| tb.bar_rect.contains(vx, vy))
            || self
                .subbar_layout
                .as_ref()
                .is_some_and(|sb| sb.bar_rect.contains(vx, vy))
            || self.inline_text.is_some()
            || self.active_tool == Some(AnnotationTool::Eraser)
        {
            return DoubleClickAction::None;
        }
        if !self.selection.is_some_and(|sel| sel.contains(vx, vy)) {
            return DoubleClickAction::None;
        }
        let mon = self.active_monitor_for_selection();
        let ann_tol = 6.5 * mon.scale() * self.ann_scale_factor();
        let (ax, ay) = self.screen_to_ann_point(vx, vy);
        if let Some(hit_idx) = hit_test_annotation(
            self.history.items(),
            ax,
            ay,
            ann_tol,
            Some(AnnotationTool::Text),
            self.annotation_clip_rect(),
        ) {
            return DoubleClickAction::EditText(hit_idx);
        }
        if self.active_tool.is_none()
            && hit_test_annotation(
                self.history.items(),
                ax,
                ay,
                ann_tol,
                None,
                self.annotation_clip_rect(),
            )
            .is_none()
        {
            DoubleClickAction::CopyPrimary
        } else {
            DoubleClickAction::None
        }
    }

    fn export_current_selection(&mut self) -> Option<(Vec<u8>, u32, u32, ScreenRect)> {
        self.commit_inline_text();
        let sel = self.selection?;
        if let Some(sv) = &self.stitched_view {
            let w = sv.pixmap.width();
            let h = sv.pixmap.height();
            let mut out = sv.pixmap.clone();
            let clean_base = Some((&sv.pixmap, 0, 0));
            for ann in self.history.items() {
                render_annotation_with_base(&mut out, clean_base, ann, 0, 0, None);
            }
            let src = out.data();
            let mut rgba = Vec::with_capacity(src.len());
            for px in src.as_chunks::<4>().0 {
                let a = px[3];
                if a == 255 {
                    rgba.extend_from_slice(px);
                } else if a == 0 {
                    rgba.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    let af = f32::from(a) / 255.0;
                    rgba.push(((f32::from(px[0]) / af).round().clamp(0.0, 255.0)) as u8);
                    rgba.push(((f32::from(px[1]) / af).round().clamp(0.0, 255.0)) as u8);
                    rgba.push(((f32::from(px[2]) / af).round().clamp(0.0, 255.0)) as u8);
                    rgba.push(a);
                }
            }
            return Some((rgba, w, h, sel));
        }
        match render_final_cropped_rgba(
            &self.capture.base_pixmap,
            self.capture.virtual_bounds.left,
            self.capture.virtual_bounds.top,
            sel,
            self.history.items(),
        ) {
            Ok((rgba, w, h)) => Some((rgba, w, h, sel)),
            Err(_) => None,
        }
    }

    fn finish_with(&mut self, outcome: OverlayOutcome) {
        if self.outcome.is_some() {
            return;
        }
        self.cancel_inline_text();
        self.outcome = Some(outcome);
        if !self.hwnd.is_null() {
            // SAFETY: Stops timers immediately so no further timer callbacks fire during teardown.
            unsafe {
                KillTimer(self.hwnd, TIMER_TOAST_CLEAR);
                KillTimer(self.hwnd, TIMER_SIZE_HUD_CLEAR);
                KillTimer(self.hwnd, TIMER_CARET_BLINK);
            }
            if OVERLAY_WND_PROC_ACTIVE.with(|active| active.get()) {
                // Defer `DestroyWindow` until `overlay_wnd_proc_inner` returns and drops `&mut OverlayState`
                // and `WndProcReentrancyGuard`, guaranteeing `WM_DESTROY` runs normally and posts `WM_QUIT`.
                self.pending_destroy = true;
            } else {
                // SAFETY: Not inside `overlay_wnd_proc_inner`, so destroying our overlay HWND now is non-reentrant.
                unsafe {
                    if GetCapture() == self.hwnd {
                        ReleaseCapture();
                    }
                    DestroyWindow(self.hwnd);
                }
            }
        }
    }

    fn execute_action(&mut self, action: ToolbarAction) {
        self.last_single_click_stamp = None;
        match action {
            ToolbarAction::ToolShape => self.toggle_tool(AnnotationTool::Shape),
            ToolbarAction::ToolArrow => self.toggle_tool(AnnotationTool::Arrow),
            ToolbarAction::ToolPen => self.toggle_tool(AnnotationTool::Pen),
            ToolbarAction::ToolNumber => self.toggle_tool(AnnotationTool::Number),
            ToolbarAction::ToolMosaic => self.toggle_tool(AnnotationTool::Mosaic),
            ToolbarAction::ToolText => self.toggle_tool(AnnotationTool::Text),
            ToolbarAction::ToolEraser => self.toggle_tool(AnnotationTool::Eraser),
            ToolbarAction::Undo => {
                self.commit_inline_text();
                let prev_tool = self.selected_annotation_tool();
                if self.history.undo().is_some() {
                    self.reconcile_selection_after_history_change(prev_tool);
                    self.request_redraw();
                }
            }
            ToolbarAction::Redo => {
                self.commit_inline_text();
                let prev_tool = self.selected_annotation_tool();
                if self.history.redo().is_some() {
                    self.reconcile_selection_after_history_change(prev_tool);
                    self.request_redraw();
                }
            }
            ToolbarAction::ScrollCapture => {
                if self.is_stitched_review() {
                    return;
                }
                if let Some(sel) = self.selection {
                    if sel.width() < 48 || sel.height() < 80 {
                        self.show_toast("请框选更大的区域以进行滚动长截屏");
                        return;
                    }
                    let monitor = self.active_monitor_for_selection();
                    self.finish_with(OverlayOutcome::StartScrollCapture {
                        selection: sel,
                        monitor,
                    });
                }
            }
            ToolbarAction::Ocr => {
                if let Some((rgba, width, height, _)) = self.export_current_selection() {
                    self.finish_with(OverlayOutcome::OcrImage {
                        rgba,
                        width,
                        height,
                    });
                }
            }
            ToolbarAction::Pin => {
                if let Some((rgba, width, height, sel)) = self.export_current_selection() {
                    self.finish_with(OverlayOutcome::PinImage {
                        rgba,
                        width,
                        height,
                        screen_x: sel.left,
                        screen_y: sel.top,
                    });
                }
            }
            ToolbarAction::SendToChat => {
                if let Some((rgba, width, height, _)) = self.export_current_selection() {
                    self.finish_with(OverlayOutcome::SendToChat {
                        rgba,
                        width,
                        height,
                    });
                }
            }
            ToolbarAction::Save => {
                self.handle_save_as();
            }
            ToolbarAction::Cancel => {
                self.finish_with(OverlayOutcome::Cancelled);
            }
            ToolbarAction::CopyPrimary => {
                if let Some((rgba, width, height, _)) = self.export_current_selection() {
                    self.finish_with(OverlayOutcome::CopyImage {
                        rgba,
                        width,
                        height,
                    });
                }
            }
        }
    }

    fn toggle_tool(&mut self, tool: AnnotationTool) {
        self.last_single_click_stamp = None;
        self.font_dropdown_open = false;
        self.hovered_font_preset = None;
        self.commit_inline_text();
        self.wheel_accum.reset();
        self.clear_size_hud();
        self.hovered_eraser_index = None;
        if self.active_tool == Some(tool) {
            self.active_tool = None;
        } else {
            self.active_tool = Some(tool);
            if tool == AnnotationTool::Eraser
                || self.selected_annotation_tool().is_some_and(|t| t != tool)
            {
                self.selected_index = None;
            }
        }
        self.recompute_bars();
        self.request_redraw();
    }

    fn handle_save_as(&mut self) {
        let Some((rgba, w, h, _)) = self.export_current_selection() else {
            return;
        };
        let Ok(png_bytes) = encode_rgba_to_png(&rgba, w, h) else {
            self.show_toast("图片编码失败，请重试");
            return;
        };

        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let ts = lm_storage::format_timestamp_local(now_ms, 480).replace(['-', ':', ' '], "");
        let default_name = default_screenshot_file_name(&ts);

        // Temporarily drop TOPMOST and hide overlay while the native Explorer Save dialog is open.
        // SAFETY: Valid overlay HWND owned by this thread.
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE,
            );
            ShowWindow(self.hwnd, SW_HIDE);
        }

        let picked = show_native_save_png_dialog(std::ptr::null_mut(), &default_name);
        if let Some(path) = picked {
            if let Err(err) = std::fs::write(&path, &png_bytes) {
                // Restore overlay and inform user.
                unsafe {
                    ShowWindow(self.hwnd, SW_SHOW);
                    SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                    SetForegroundWindow(self.hwnd);
                }
                self.show_toast(format!("保存失败：{err}"));
            } else {
                self.finish_with(OverlayOutcome::SavedFile { path });
            }
        } else {
            // User cancelled Save dialog -> restore overlay so annotations are preserved.
            unsafe {
                ShowWindow(self.hwnd, SW_SHOW);
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                SetForegroundWindow(self.hwnd);
            }
            self.request_redraw();
        }
    }

    fn handle_subbar_click(&mut self, item: SubBarItem) {
        self.last_single_click_stamp = None;
        let target_tool = self.subbar_tool();
        let mut recompute = false;
        match item {
            SubBarItem::ShapeRect => {
                self.shape_kind = ShapeKind::Rect;
                if self.selected_annotation_tool() == Some(AnnotationTool::Shape) {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::ShapeEllipse => {
                self.shape_kind = ShapeKind::Ellipse;
                if self.selected_annotation_tool() == Some(AnnotationTool::Shape) {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::ShapeOutline => {
                self.shape_style = ShapeStyle::Outline;
                if self.selected_annotation_tool() == Some(AnnotationTool::Shape) {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::ShapeFilled => {
                self.shape_style = ShapeStyle::Filled;
                if self.selected_annotation_tool() == Some(AnnotationTool::Shape) {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::PenNormal => {
                self.pen_kind = PenKind::Normal;
                if self.selected_annotation_tool() == Some(AnnotationTool::Pen) {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::PenHighlighter => {
                self.pen_kind = PenKind::Highlighter;
                if self.selected_annotation_tool() == Some(AnnotationTool::Pen) {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::EraserBrush => {
                if self.eraser_mode != EraserMode::Brush {
                    self.eraser_mode = EraserMode::Brush;
                    self.hovered_eraser_index = None;
                    recompute = true;
                }
            }
            SubBarItem::EraserObject => {
                if self.eraser_mode != EraserMode::Object {
                    self.eraser_mode = EraserMode::Object;
                    self.hovered_eraser_index = None;
                    recompute = true;
                }
            }
            SubBarItem::SizeSmall => {
                if let Some(tool) = target_tool {
                    self.tool_sizes
                        .apply_preset(tool, self.pen_kind, SizePreset::Small);
                    self.wheel_accum.reset();
                    if self.selected_annotation_tool() == Some(tool) && self.inline_text.is_none() {
                        self.apply_selected_annotation_size(false);
                    }
                }
            }
            SubBarItem::SizeMedium => {
                if let Some(tool) = target_tool {
                    self.tool_sizes
                        .apply_preset(tool, self.pen_kind, SizePreset::Medium);
                    self.wheel_accum.reset();
                    if self.selected_annotation_tool() == Some(tool) && self.inline_text.is_none() {
                        self.apply_selected_annotation_size(false);
                    }
                }
            }
            SubBarItem::SizeLarge => {
                if let Some(tool) = target_tool {
                    self.tool_sizes
                        .apply_preset(tool, self.pen_kind, SizePreset::Large);
                    self.wheel_accum.reset();
                    if self.selected_annotation_tool() == Some(tool) && self.inline_text.is_none() {
                        self.apply_selected_annotation_size(false);
                    }
                }
            }
            SubBarItem::MosaicPixelate => self.mosaic_mode = MosaicMode::Pixelate,
            SubBarItem::MosaicBlur => self.mosaic_mode = MosaicMode::Blur,
            SubBarItem::TextBold => {
                self.text_bold = !self.text_bold;
                if self.inline_text.is_none()
                    && self.selected_annotation_tool() == Some(AnnotationTool::Text)
                {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::TextItalic => {
                self.text_italic = !self.text_italic;
                if self.inline_text.is_none()
                    && self.selected_annotation_tool() == Some(AnnotationTool::Text)
                {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::TextOutline => {
                self.text_outline = !self.text_outline;
                if self.inline_text.is_none()
                    && self.selected_annotation_tool() == Some(AnnotationTool::Text)
                {
                    self.apply_selected_annotation_style();
                }
            }
            SubBarItem::FontSizeMinus => {
                let changed = self
                    .tool_sizes
                    .step_by(AnnotationTool::Text, self.pen_kind, -1);
                if changed
                    && self.inline_text.is_none()
                    && self.selected_annotation_tool() == Some(AnnotationTool::Text)
                {
                    self.apply_selected_annotation_size(false);
                }
                self.show_size_hud(
                    self.tool_sizes
                        .hud_label(AnnotationTool::Text, self.pen_kind),
                );
            }
            SubBarItem::FontSizePlus => {
                let changed = self
                    .tool_sizes
                    .step_by(AnnotationTool::Text, self.pen_kind, 1);
                if changed
                    && self.inline_text.is_none()
                    && self.selected_annotation_tool() == Some(AnnotationTool::Text)
                {
                    self.apply_selected_annotation_size(false);
                }
                self.show_size_hud(
                    self.tool_sizes
                        .hud_label(AnnotationTool::Text, self.pen_kind),
                );
            }
            SubBarItem::Color(idx) => {
                if idx < ANNOTATION_PALETTE.len() {
                    self.color_idx = idx;
                    if self.inline_text.is_none() {
                        self.apply_selected_annotation_color(ANNOTATION_PALETTE[idx]);
                    }
                }
            }
        }
        if recompute {
            self.recompute_bars();
        }
        self.sync_inline_text_style();
        self.request_redraw();
    }

    /// Reads the RGB color of the desktop capture at virtual desktop coordinate `(vx, vy)`.
    pub(super) fn sample_desktop_rgb(&self, vx: i32, vy: i32) -> (u8, u8, u8) {
        let lx = (vx - self.capture.virtual_bounds.left)
            .clamp(0, (self.capture.base_pixmap.width() as i32) - 1) as usize;
        let ly = (vy - self.capture.virtual_bounds.top)
            .clamp(0, (self.capture.base_pixmap.height() as i32) - 1) as usize;
        let idx = (ly * (self.capture.base_pixmap.width() as usize) + lx) * 4;
        let data = self.capture.base_pixmap.data();
        (data[idx], data[idx + 1], data[idx + 2])
    }

    pub(super) fn ensure_committed_selection_cache(&mut self, sel: ScreenRect) -> Option<usize> {
        let target_key = self.current_selection_cache_key(sel);
        self.ensure_committed_selection_cache_for_key(sel, target_key)
    }

    fn ensure_committed_selection_cache_for_key(
        &mut self,
        sel: ScreenRect,
        target_key: SelectionCacheKey,
    ) -> Option<usize> {
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let vw = self.capture.virtual_bounds.width();
        let vh = self.capture.virtual_bounds.height();
        let local = sel
            .offset_by(-ox, -oy)
            .clamp_to(ScreenRect::new(0, 0, vw, vh));
        if local.is_empty() {
            self.committed_sel_cache = None;
            return None;
        }
        if let Some(cache) = &mut self.committed_sel_cache
            && cache.is_reusable(&target_key, &self.history)
        {
            cache.key.history_rev = target_key.history_rev;
            return Some(0);
        }

        let prev_rebuilds = self
            .committed_sel_cache
            .as_ref()
            .map_or(0, |c| c.rebuild_count);
        let lw = local.width() as u32;
        let lh = local.height() as u32;
        let mut cache_pixmap = Pixmap::new(lw, lh)?;

        if let Some(sv) = &self.stitched_view {
            let img_w = sv.pixmap.width();
            let img_h = sv.pixmap.height() as i32;
            let vis_y0 = (sv.scroll_y.floor() as i32).clamp(0, (img_h - 1).max(0));
            let vis_h_f = (local.height() as f32 / sv.view_scale).ceil() as i32 + 1;
            let vis_y1 = (vis_y0 + vis_h_f).min(img_h);
            let vis_h = (vis_y1 - vis_y0).max(1) as u32;

            if let Some(mut slice) = Pixmap::new(img_w, vis_h) {
                let row_bytes = (img_w as usize) * 4;
                let src_off = (vis_y0 as usize) * row_bytes;
                let copy_bytes = (vis_h as usize) * row_bytes;
                slice
                    .data_mut()
                    .copy_from_slice(&sv.pixmap.data()[src_off..src_off + copy_bytes]);

                let clean_base = Some((&sv.pixmap, 0, 0));
                for (idx, ann) in self.history.items().iter().enumerate() {
                    if Some(idx) == target_key.excluded_index {
                        continue;
                    }
                    render_annotation_with_base(&mut slice, clean_base, ann, 0, vis_y0, None);
                }

                let dst_data = cache_pixmap.data_mut();
                let dst_w = lw as usize;
                let slice_data = slice.data();
                let sw = img_w as usize;
                let sh = vis_h as usize;
                let frac_y = sv.scroll_y - (vis_y0 as f32);

                if (sv.view_scale - 1.0).abs() < 1e-3 && frac_y.abs() < 0.5 {
                    let copy_w = (local.width() as usize).min(sw);
                    let copy_row = copy_w * 4;
                    let max_dy = (local.height() as usize).min(sh);
                    for dy in 0..max_dy {
                        let d_off = dy * dst_w * 4;
                        let s_off = dy * sw * 4;
                        dst_data[d_off..d_off + copy_row]
                            .copy_from_slice(&slice_data[s_off..s_off + copy_row]);
                    }
                } else {
                    let inv_s = 1.0 / sv.view_scale;
                    for dy in 0..local.height() {
                        let sy = (((dy as f32) * inv_s + frac_y).round() as isize)
                            .clamp(0, (sh - 1) as isize) as usize;
                        let s_row = sy * sw;
                        let d_row = dy as usize * dst_w;
                        for dx in 0..local.width() {
                            let sx = (((dx as f32) * inv_s).round() as isize)
                                .clamp(0, (sw - 1) as isize)
                                as usize;
                            let si = (s_row + sx) * 4;
                            let di = (d_row + dx as usize) * 4;
                            dst_data[di..di + 4].copy_from_slice(&slice_data[si..si + 4]);
                        }
                    }
                }
            }
        } else {
            // Copy crisp undimmed pixels for the selected region only (never full screen).
            let base_data = self.capture.base_pixmap.data();
            let dst_data = cache_pixmap.data_mut();
            let src_stride = (vw as usize) * 4;
            let row_len = (local.width() as usize) * 4;
            for dy in 0..local.height() {
                let sy = (local.top + dy) as usize;
                let s_off = sy * src_stride + (local.left as usize) * 4;
                let d_off = (dy as usize) * row_len;
                dst_data[d_off..d_off + row_len]
                    .copy_from_slice(&base_data[s_off..s_off + row_len]);
            }

            let sel_origin_x = ox + local.left;
            let sel_origin_y = oy + local.top;
            let clean_base = Some((&self.capture.base_pixmap, ox, oy));
            for (idx, ann) in self.history.items().iter().enumerate() {
                if Some(idx) == target_key.excluded_index {
                    continue;
                }
                render_annotation_with_base(
                    &mut cache_pixmap,
                    clean_base,
                    ann,
                    sel_origin_x,
                    sel_origin_y,
                    None,
                );
            }
        }

        self.committed_sel_cache = Some(CommittedSelectionCache {
            key: target_key,
            pixmap: cache_pixmap,
            local_rect: local,
            rebuild_count: prev_rebuilds.saturating_add(1),
        });
        Some(0)
    }

    /// Incrementally advances the in-progress `Annotation::Mosaic` or `Annotation::Eraser`
    /// draft canvas by only the newly appended stroke segment(s).
    /// Returns the frame-local dirty rectangle modified, if any.
    pub(super) fn advance_draft_mosaic_cache(&mut self, sel: ScreenRect) -> Option<ScreenRect> {
        let (kind, brush_radius, points) = match &self.active_draft {
            Some(Annotation::Mosaic {
                mode,
                brush_radius,
                block_size,
                points,
            }) => (
                DraftPixelKind::Mosaic {
                    mode: *mode,
                    block_size: *block_size,
                },
                *brush_radius,
                points.clone(),
            ),
            Some(Annotation::Eraser {
                brush_radius,
                points,
            }) => (DraftPixelKind::Eraser, *brush_radius, points.clone()),
            _ => {
                self.draft_mosaic_cache = None;
                return None;
            }
        };
        if points.is_empty() {
            return None;
        }
        let _ = self.ensure_committed_selection_cache(sel)?;
        let cache = self.committed_sel_cache.as_ref()?;
        let local = cache.local_rect;
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let target_key = cache.key;

        let needs_init = !self.draft_mosaic_cache.as_ref().is_some_and(|dc| {
            dc.key == target_key
                && dc.kind == kind
                && (dc.brush_radius - brush_radius).abs() < 1e-3
                && dc.processed_points <= points.len()
        });

        if needs_init {
            if let Some(sv) = &self.stitched_view {
                let img_w = sv.pixmap.width();
                let img_h = sv.pixmap.height() as i32;
                let vis_y0 = (sv.scroll_y.floor() as i32).clamp(0, (img_h - 1).max(0));
                let vis_h_f = (local.height() as f32 / sv.view_scale).ceil() as i32 + 1;
                let vis_y1 = (vis_y0 + vis_h_f).min(img_h);
                let vis_h = (vis_y1 - vis_y0).max(1) as u32;
                let mut slice = Pixmap::new(img_w, vis_h)?;
                let row_bytes = (img_w as usize) * 4;
                let src_off = (vis_y0 as usize) * row_bytes;
                let copy_bytes = (vis_h as usize) * row_bytes;
                slice
                    .data_mut()
                    .copy_from_slice(&sv.pixmap.data()[src_off..src_off + copy_bytes]);
                let clean_base = Some((&sv.pixmap, 0, 0));
                for (idx, ann) in self.history.items().iter().enumerate() {
                    if Some(idx) == target_key.excluded_index {
                        continue;
                    }
                    render_annotation_with_base(&mut slice, clean_base, ann, 0, vis_y0, None);
                }
                let draft_pixmap = slice.clone();
                self.draft_mosaic_cache = Some(DraftMosaicCache {
                    key: target_key,
                    kind,
                    brush_radius,
                    origin_x: 0,
                    origin_y: vis_y0,
                    stitched_source: Some(slice),
                    draft_pixmap,
                    processed_points: 0,
                });
            } else {
                let draft_pixmap = cache.pixmap.clone();
                self.draft_mosaic_cache = Some(DraftMosaicCache {
                    key: target_key,
                    kind,
                    brush_radius,
                    origin_x: ox + local.left,
                    origin_y: oy + local.top,
                    stitched_source: None,
                    draft_pixmap,
                    processed_points: 0,
                });
            }
        }

        let dc = self.draft_mosaic_cache.as_mut()?;
        if dc.processed_points >= points.len() {
            return None;
        }
        let dst_bounds = ScreenRect::new(
            0,
            0,
            dc.draft_pixmap.width() as i32,
            dc.draft_pixmap.height() as i32,
        );
        let mut modified = ScreenRect::default();

        let apply_seg = |dc: &mut DraftMosaicCache, seg: &[(f32, f32)]| -> Option<ScreenRect> {
            match dc.kind {
                DraftPixelKind::Mosaic { mode, block_size } => {
                    let source_ref = if let Some(src) = &dc.stitched_source {
                        src
                    } else {
                        &self.committed_sel_cache.as_ref()?.pixmap
                    };
                    apply_mosaic_segment_from_source(
                        source_ref,
                        &mut dc.draft_pixmap,
                        mode,
                        dc.brush_radius,
                        block_size,
                        seg,
                        dc.origin_x,
                        dc.origin_y,
                    )
                }
                DraftPixelKind::Eraser => {
                    let (clean_pm, base_ox, base_oy) = if let Some(sv) = &self.stitched_view {
                        (&sv.pixmap, 0, 0)
                    } else {
                        (&self.capture.base_pixmap, ox, oy)
                    };
                    apply_eraser_stroke_from_base(
                        clean_pm,
                        base_ox,
                        base_oy,
                        &mut dc.draft_pixmap,
                        dc.brush_radius,
                        seg,
                        dc.origin_x,
                        dc.origin_y,
                        dst_bounds,
                    )
                }
            }
        };

        if dc.processed_points == 0 {
            if let Some(r) = apply_seg(dc, &points[0..1]) {
                modified = modified.union(r);
            }
            dc.processed_points = 1;
        }
        while dc.processed_points < points.len() {
            let i = dc.processed_points;
            if let Some(r) = apply_seg(dc, &points[i - 1..=i]) {
                modified = modified.union(r);
            }
            dc.processed_points = i + 1;
        }

        if modified.is_empty() {
            return None;
        }
        if let Some(sv) = &self.stitched_view {
            let scale = sv.view_scale;
            let frac_y = sv.scroll_y - (dc.origin_y as f32);
            let lx0 = local.left + (modified.left as f32 * scale).floor() as i32 - 2;
            let ly0 = local.top + ((modified.top as f32 - frac_y) * scale).floor() as i32 - 2;
            let lx1 = local.left + (modified.right as f32 * scale).ceil() as i32 + 2;
            let ly1 = local.top + ((modified.bottom as f32 - frac_y) * scale).ceil() as i32 + 2;
            Some(ScreenRect::new(lx0, ly0, lx1, ly1).intersect(local))
        } else {
            Some(modified.offset_by(local.left, local.top).intersect(local))
        }
    }

    pub(super) fn annotation_dirty_rect_local(&self, ann: &Annotation) -> Option<ScreenRect> {
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let s = self.active_monitor_for_selection().scale();
        let pad = (16.0 * s).ceil() as i32;
        match ann {
            Annotation::Shape {
                rect, stroke_width, ..
            } => {
                let (x0, y0) = self.ann_to_local_f32(rect.left as f32, rect.top as f32);
                let (x1, y1) = self.ann_to_local_f32(rect.right as f32, rect.bottom as f32);
                let sp = (stroke_width * 0.5).ceil() as i32 + pad;
                Some(
                    ScreenRect::from_points(
                        x0.floor() as i32,
                        y0.floor() as i32,
                        x1.ceil() as i32,
                        y1.ceil() as i32,
                    )
                    .inflate(sp),
                )
            }
            Annotation::Arrow {
                start,
                end,
                stroke_width,
                ..
            } => {
                let (x0, y0) = self.ann_to_local_f32(start.0, start.1);
                let (x1, y1) = self.ann_to_local_f32(end.0, end.1);
                let sp = (stroke_width * 4.0).ceil().max(28.0) as i32 + pad;
                Some(
                    ScreenRect::from_points(
                        x0.floor() as i32,
                        y0.floor() as i32,
                        x1.ceil() as i32,
                        y1.ceil() as i32,
                    )
                    .inflate(sp),
                )
            }
            Annotation::Pen {
                stroke_width,
                points,
                ..
            } => {
                if points.is_empty() {
                    return None;
                }
                let mut acc = ScreenRect::default();
                let sp = (stroke_width
                    * 0.65
                    * if let Some(sv) = &self.stitched_view {
                        sv.view_scale
                    } else {
                        1.0
                    })
                .ceil() as i32
                    + pad;
                for &(ax, ay) in points {
                    let (lx, ly) = self.ann_to_local_f32(ax, ay);
                    acc = acc.union(ScreenRect::new(
                        lx.floor() as i32 - sp,
                        ly.floor() as i32 - sp,
                        lx.ceil() as i32 + sp,
                        ly.ceil() as i32 + sp,
                    ));
                }
                Some(acc)
            }
            Annotation::Text {
                origin,
                content,
                font_size,
                bold,
                italic,
                ..
            } => {
                let max_w = text_max_width_for_clip(*origin, self.annotation_clip_rect());
                let b = text_annotation_bounds(*origin, content, *font_size, *bold, *italic, max_w);
                let (x0, y0) = self.ann_to_local_f32(b.left as f32, b.top as f32);
                let (x1, y1) = self.ann_to_local_f32(b.right as f32, b.bottom as f32);
                Some(
                    ScreenRect::from_points(
                        x0.floor() as i32,
                        y0.floor() as i32,
                        x1.ceil() as i32,
                        y1.ceil() as i32,
                    )
                    .inflate(pad),
                )
            }
            Annotation::NumberBadge { center, radius, .. } => {
                let (cx, cy) = self.ann_to_local_f32(center.0, center.1);
                let vr = if let Some(sv) = &self.stitched_view {
                    radius * sv.view_scale
                } else {
                    *radius
                };
                let r = (vr + 8.0 * s).ceil() as i32 + pad;
                Some(ScreenRect::new(
                    cx.round() as i32 - r,
                    cy.round() as i32 - r,
                    cx.round() as i32 + r,
                    cy.round() as i32 + r,
                ))
            }
            Annotation::Mosaic {
                brush_radius,
                points,
                ..
            }
            | Annotation::Eraser {
                brush_radius,
                points,
            } => {
                if points.is_empty() {
                    return None;
                }
                let mut acc = ScreenRect::default();
                let r = (brush_radius
                    * if let Some(sv) = &self.stitched_view {
                        sv.view_scale
                    } else {
                        1.0
                    })
                .ceil() as i32
                    + 6;
                for &(ax, ay) in points {
                    let (lx, ly) = self.ann_to_local_f32(ax, ay);
                    acc = acc.union(ScreenRect::new(
                        lx.floor() as i32 - r,
                        ly.floor() as i32 - r,
                        lx.ceil() as i32 + r,
                        ly.ceil() as i32 + r,
                    ));
                }
                Some(acc)
            }
        }
        .map(|r| {
            r.clamp_to(ScreenRect::new(
                0,
                0,
                self.capture.virtual_bounds.width(),
                self.capture.virtual_bounds.height(),
            ))
        })
        .filter(|r| !r.is_empty() && (ox != i32::MIN || oy != i32::MIN))
    }

    pub(super) fn compute_size_badge_rect(&self, sel: ScreenRect, mon: MonitorInfo) -> (String, ScreenRect) {
        let s = mon.scale();
        let font_px = (12.0 * s).round() as i32;
        let label = if let Some(sv) = &self.stitched_view {
            if sv.max_scroll_y > 0.5 {
                format!(
                    "滚动长图  {} × {}  ·  滚轮上下浏览与标注",
                    sv.pixmap.width(),
                    sv.pixmap.height()
                )
            } else {
                format!("滚动长图  {} × {}", sv.pixmap.width(), sv.pixmap.height())
            }
        } else {
            format!("{} × {}", sel.width(), sel.height())
        };
        let (tw, th) = measure_text(&label, font_px, false, None);
        let pad_x = (8.0 * s).round() as i32;
        let pad_y = (3.0 * s).round() as i32;
        let badge_w = tw + pad_x * 2;
        let badge_h = th + pad_y * 2;
        let gap = (6.0 * s).round() as i32;

        let bx = sel.left.clamp(
            mon.bounds.left + gap,
            (mon.bounds.right - gap - badge_w).max(mon.bounds.left + gap),
        );
        let by = if sel.top - gap - badge_h >= mon.bounds.top + 4 {
            sel.top - gap - badge_h
        } else {
            sel.top + gap
        };
        (label, ScreenRect::new(bx, by, bx + badge_w, by + badge_h))
    }

    pub(super) fn compute_tooltip_rect(&self, text: &str, anchor: ScreenRect, scale: f32) -> ScreenRect {
        let mon = find_monitor_at(
            &self.capture.monitors,
            anchor.left,
            anchor.top,
            self.capture.virtual_bounds,
        );
        let font_px = (11.5 * scale).round() as i32;
        let (tw, th) = measure_text(text, font_px, false, None);
        let pad_x = (8.0 * scale).round() as i32;
        let pad_y = (4.0 * scale).round() as i32;
        let w = tw + pad_x * 2;
        let h = th + pad_y * 2;
        let gap = (8.0 * scale).round() as i32;

        let cx = anchor.left + anchor.width() / 2;
        let left = (cx - w / 2).clamp(
            mon.bounds.left + 6,
            (mon.bounds.right - 6 - w).max(mon.bounds.left + 6),
        );
        let above_top = anchor.top - gap - h;
        let below_top = anchor.bottom + gap;
        // Prefer opposite side of the active sub-bar so tooltip never obscures sub-bar controls.
        let prefer_below = self
            .subbar_layout
            .as_ref()
            .is_some_and(|sb| !sb.pointer_on_top);
        let top = if prefer_below {
            if below_top + h <= mon.bounds.bottom - 6 {
                below_top
            } else {
                above_top.max(mon.bounds.top + 6)
            }
        } else if above_top >= mon.bounds.top + 6 {
            above_top
        } else {
            below_top.min((mon.bounds.bottom - 6 - h).max(mon.bounds.top + 6))
        };
        ScreenRect::new(left, top, left + w, top + h)
    }

    pub(super) fn compute_toast_rect(&self, msg: &str) -> ScreenRect {
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let font_px = (12.5 * s).round() as i32;
        let (tw, th) = measure_text(msg, font_px, false, None);
        let pad_x = (14.0 * s).round() as i32;
        let pad_y = (8.0 * s).round() as i32;
        let w = tw + pad_x * 2;
        let h = th + pad_y * 2;
        let cx = if let Some(sel) = self.selection
            && self.is_stitched_review()
        {
            sel.left + sel.width() / 2
        } else {
            mon.bounds.left + mon.bounds.width() / 2
        };
        let left = cx - w / 2;
        let top = if let Some(sel) = self.selection
            && self.is_stitched_review()
        {
            sel.top + (14.0 * s).round() as i32
        } else {
            mon.bounds.top + (28.0 * s).round() as i32
        };
        ScreenRect::new(left, top, left + w, top + h)
    }

    /// Returns active `TextTransformHint` and unioned preview dirty bounds while dragging a
    /// `TextCorner` handle so rendering stays in zero-GDI `Transform` mode until mouse release.
    pub(super) fn active_text_transform_hint(
        &self,
        ann_idx: usize,
        ann: &Annotation,
    ) -> Option<(TextTransformHint, ScreenRect)> {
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
                    ..
                },
            ..
        } = &self.mode
        else {
            return None;
        };
        if *index != ann_idx {
            return None;
        }
        let Annotation::Text {
            origin: cur_origin,
            font_size: cur_fs,
            ..
        } = ann
        else {
            return None;
        };
        let orig_max_w = text_max_width_for_clip(*orig_origin, self.annotation_clip_rect());
        let orig_b = text_annotation_bounds(
            *orig_origin,
            orig_content,
            *orig_fs,
            *orig_bold,
            *orig_italic,
            orig_max_w,
        );
        let scale = (*cur_fs / (*orig_fs).max(1.0)).clamp(0.1, 16.0);
        let (lx0, ly0) = self.ann_to_local_f32(
            cur_origin.0 - TEXT_EDIT_MARGIN_X_PX as f32,
            cur_origin.1 - TEXT_EDIT_PAD_Y_PX as f32,
        );
        let view_s = self
            .stitched_view
            .as_ref()
            .map_or(1.0, |sv| sv.view_scale);
        let pw = ((orig_b.width() as f32) * scale * view_s).ceil() as i32;
        let ph = ((orig_b.height() as f32) * scale * view_s).ceil() as i32;
        let pad = (20.0 * self.active_monitor_for_selection().scale()).ceil() as i32;
        let preview_local = ScreenRect::new(
            lx0.floor() as i32,
            ly0.floor() as i32,
            lx0.ceil() as i32 + pw,
            ly0.ceil() as i32 + ph,
        )
        .inflate(pad);
        Some((
            TextTransformHint {
                orig_font_size: *orig_fs,
                orig_max_width: orig_max_w,
            },
            preview_local,
        ))
    }

    #[cfg(test)]
    fn render_frame(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;

        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let vw = self.capture.virtual_bounds.width();
        let vh = self.capture.virtual_bounds.height();
        let full_local = ScreenRect::new(0, 0, vw, vh);
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();

        let active_rect = match self.mode {
            InteractionMode::Hover => Some(self.hover_snap_rect),
            _ => self.selection,
        };
        let active_toast_msg = self
            .toast_message
            .as_ref()
            .and_then(|(msg, until)| (Instant::now() < *until).then(|| msg.clone()));
        if active_toast_msg.is_none() {
            self.toast_message = None;
        }

        // 1. Clean full-frame dimmed backdrop (matches GPU full-frame composition with zero ghosting).
        self.frame_pixmap
            .data_mut()
            .copy_from_slice(self.capture.dimmed_pixmap.data());

        // 2. Highlighted selection or hover window-snap rect.
        if let Some(sel) = active_rect {
            let local = sel.offset_by(-ox, -oy).clamp_to(full_local);
            if !local.is_empty() {
                if self.selection.is_some() && !matches!(self.mode, InteractionMode::Hover) {
                    let is_pixel_draft = matches!(
                        self.active_draft,
                        Some(Annotation::Mosaic { .. } | Annotation::Eraser { .. })
                    );
                    let can_direct_blit_base = !self.is_stitched_review()
                        && self.history.items().is_empty()
                        && self.active_draft.is_none()
                        && self.inline_text.is_none();

                    if can_direct_blit_base {
                        self.draft_mosaic_cache = None;
                        self.committed_sel_cache = None;
                        blit_pixmap_rect(
                            &self.capture.base_pixmap,
                            0,
                            0,
                            &mut self.frame_pixmap,
                            local,
                        );
                    } else if is_pixel_draft {
                        let _ = self.advance_draft_mosaic_cache(sel);
                        if let Some(dc) = &self.draft_mosaic_cache {
                            if let Some(sv) = &self.stitched_view {
                                let dst_data = self.frame_pixmap.data_mut();
                                let dst_w = vw as usize;
                                let slice_data = dc.draft_pixmap.data();
                                let sw = dc.draft_pixmap.width() as usize;
                                let sh = dc.draft_pixmap.height() as usize;
                                let frac_y = sv.scroll_y - (dc.origin_y as f32);
                                let inv_s = 1.0 / sv.view_scale;
                                for y in local.top..local.bottom {
                                    let dy = y - local.top;
                                    let sy = (((dy as f32) * inv_s + frac_y).round() as isize)
                                        .clamp(0, (sh - 1) as isize)
                                        as usize;
                                    let s_row = sy * sw;
                                    let d_row = y as usize * dst_w;
                                    for x in local.left..local.right {
                                        let dx = x - local.left;
                                        let sx = (((dx as f32) * inv_s).round() as isize)
                                            .clamp(0, (sw - 1) as isize)
                                            as usize;
                                        let si = (s_row + sx) * 4;
                                        let di = (d_row + x as usize) * 4;
                                        dst_data[di..di + 4]
                                            .copy_from_slice(&slice_data[si..si + 4]);
                                    }
                                }
                            } else {
                                blit_pixmap_rect(
                                    &dc.draft_pixmap,
                                    local.left,
                                    local.top,
                                    &mut self.frame_pixmap,
                                    local,
                                );
                            }
                        }
                    } else {
                        self.draft_mosaic_cache = None;
                        let _ = self.ensure_committed_selection_cache(sel);
                        if let Some(cache) = &self.committed_sel_cache {
                            blit_pixmap_rect(
                                &cache.pixmap,
                                cache.local_rect.left,
                                cache.local_rect.top,
                                &mut self.frame_pixmap,
                                local,
                            );
                        }
                    }

                    // Stitched review scrollbar thumb.
                    if let Some(sv) = &self.stitched_view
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
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            thumb_x,
                            thumb_y,
                            track_w,
                            thumb_h,
                            track_w * 0.5,
                            Color::from_rgba8(15, 23, 42, 130),
                        );
                    }

                    if let Some((dst_local, live_pm)) = self.render_live_ann_to_pixmap(sel) {
                        alpha_blit_pixmap_rect(
                            &live_pm,
                            dst_local.left,
                            dst_local.top,
                            &mut self.frame_pixmap,
                            local,
                        );
                    }

                    self.render_hovered_text_hint();
                    self.render_hovered_eraser_hint();
                    self.render_selected_annotation_overlay(sel);
                } else {
                    blit_pixmap_rect(
                        &self.capture.base_pixmap,
                        0,
                        0,
                        &mut self.frame_pixmap,
                        local,
                    );
                }

                // Crisp 1px thin black selection border (#000000).
                let border_w = (1.0 * s).max(1.0);
                let mut border_paint = Paint::default();
                border_paint.set_color(Color::from_rgba8(0, 0, 0, 255));
                border_paint.anti_alias = false;
                if let Some(rect) = tiny_skia::Rect::from_xywh(
                    local.left as f32 + 0.5,
                    local.top as f32 + 0.5,
                    (local.width() as f32 - 1.0).max(1.0),
                    (local.height() as f32 - 1.0).max(1.0),
                ) {
                    let path = PathBuilder::from_rect(rect);
                    let stroke = Stroke {
                        width: border_w,
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &path,
                        &border_paint,
                        &stroke,
                        Transform::identity(),
                        None,
                    );
                }

                // 8-direction white/black-bordered handles.
                if !self.is_stitched_review()
                    && self.selection.is_some()
                    && !matches!(
                        self.mode,
                        InteractionMode::Hover | InteractionMode::DraggingSelection { .. }
                    )
                {
                    let stroke_w = (1.25 * s).max(1.0);
                    let shadow_color = Color::from_rgba8(15, 23, 42, 42);
                    let border_color = Color::from_rgba8(0, 0, 0, 255);
                    for handle in ResizeHandle::ALL {
                        let (hx, hy) = handle.anchor_point(sel);
                        let lx = hx - ox;
                        let ly = hy - oy;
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
                        let hx0 = lx as f32 - hw * 0.5;
                        let hy0 = ly as f32 - hh * 0.5;
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            hx0 - 0.4 * s,
                            hy0 + 0.75 * s,
                            hw + 0.8 * s,
                            hh + 0.8 * s,
                            hr + 0.4 * s,
                            shadow_color,
                        );
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            hx0,
                            hy0,
                            hw,
                            hh,
                            hr,
                            Color::WHITE,
                        );
                        stroke_rounded_rect(
                            &mut self.frame_pixmap,
                            hx0,
                            hy0,
                            hw,
                            hh,
                            hr,
                            stroke_w,
                            border_color,
                        );
                    }
                }

                self.render_size_badge(sel, mon);
            }
        }

        self.render_inline_text_chrome(mon);
        self.render_cursor_tool_preview();
        self.render_toolbar();
        self.render_subbar();
        self.render_font_dropdown();
        if matches!(
            self.mode,
            InteractionMode::Hover
                | InteractionMode::DraggingSelection { .. }
                | InteractionMode::ResizingSelection { .. }
        ) {
            self.render_magnifier();
        }
        self.render_size_hud();
        if let Some(msg) = active_toast_msg {
            self.render_toast(msg);
        }
    }

    /// Renders only the live excluded annotation (being dragged/resized/scaled) and/or any active
    /// non-pixel draft (`Shape` / `Arrow` / `Pen`) into a tightly bounded transparent `Pixmap`.
    /// Shared directly by `OverlayGpuRenderer` and unit-test software rendering.
    pub(super) fn render_live_ann_to_pixmap(&self, sel: ScreenRect) -> Option<(ScreenRect, Pixmap)> {
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let vw = self.capture.virtual_bounds.width();
        let vh = self.capture.virtual_bounds.height();
        let local = sel
            .offset_by(-ox, -oy)
            .clamp_to(ScreenRect::new(0, 0, vw, vh));
        if local.is_empty() {
            return None;
        }

        let ex_opt = self
            .live_excluded_index()
            .filter(|&i| self.inline_text.as_ref().and_then(|ed| ed.editing_index) != Some(i))
            .and_then(|idx| self.history.items().get(idx).map(|ann| (idx, ann)));
        let draft_opt = self
            .active_draft
            .as_ref()
            .filter(|d| !matches!(d, Annotation::Mosaic { .. } | Annotation::Eraser { .. }));

        if ex_opt.is_none() && draft_opt.is_none() {
            return None;
        }

        let mut bbox = ScreenRect::default();
        if let Some((idx, ann)) = ex_opt {
            if let Some(d) = self.annotation_dirty_rect_local(ann) {
                bbox = bbox.union(d);
            }
            if let Some((_, pd)) = self.active_text_transform_hint(idx, ann) {
                bbox = bbox.union(pd);
            }
        }
        if let Some(draft) = draft_opt
            && let Some(d) = self.annotation_dirty_rect_local(draft)
        {
            bbox = bbox.union(d);
        }
        let dst_local = bbox.clamp_to(local);
        if dst_local.is_empty() {
            return None;
        }

        let mut out = Pixmap::new(dst_local.width() as u32, dst_local.height() as u32)?;
        if let Some(sv) = &self.stitched_view {
            let vis_y0 = (sv.scroll_y.floor() as i32)
                .clamp(0, (sv.pixmap.height() as i32 - 1).max(0));
            let img_w = sv.pixmap.width();
            let vis_h = (((local.height() as f32 / sv.view_scale).ceil() as i32 + 1)
                .min(sv.pixmap.height() as i32 - vis_y0))
            .max(1) as u32;
            let mut live_layer = Pixmap::new(img_w, vis_h)?;
            if let Some((idx, ann)) = ex_opt {
                let thint = self
                    .active_text_transform_hint(idx, ann)
                    .filter(|_| self.selected_index == Some(idx))
                    .map(|(h, _)| h);
                let tq = if thint.is_some() {
                    PaintQuality::Transform
                } else {
                    PaintQuality::Exact
                };
                render_annotation_with_quality(&mut live_layer, None, ann, 0, vis_y0, None, tq, thint);
            }
            if let Some(draft) = draft_opt {
                render_annotation(&mut live_layer, draft, 0, vis_y0, None);
            }
            let frac_y = sv.scroll_y - (vis_y0 as f32);
            let inv_s = 1.0 / sv.view_scale;
            let src = live_layer.data();
            let sw = img_w as usize;
            let sh = vis_h as usize;
            let dst = out.data_mut();
            let out_w = dst_local.width() as usize;
            for y in dst_local.top..dst_local.bottom {
                let dy = y - local.top;
                let sy = (((dy as f32) * inv_s + frac_y).round() as isize)
                    .clamp(0, (sh - 1) as isize) as usize;
                for x in dst_local.left..dst_local.right {
                    let dx = x - local.left;
                    let sx = (((dx as f32) * inv_s).round() as isize).clamp(0, (sw - 1) as isize)
                        as usize;
                    let si = (sy * sw + sx) * 4;
                    let di = ((y - dst_local.top) as usize * out_w + (x - dst_local.left) as usize)
                        * 4;
                    dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
        } else {
            let origin_x = ox + dst_local.left;
            let origin_y = oy + dst_local.top;
            if let Some((idx, ann)) = ex_opt {
                let thint = self
                    .active_text_transform_hint(idx, ann)
                    .filter(|_| self.selected_index == Some(idx))
                    .map(|(h, _)| h);
                let tq = if thint.is_some() {
                    PaintQuality::Transform
                } else {
                    PaintQuality::Exact
                };
                render_annotation_with_quality(
                    &mut out,
                    None,
                    ann,
                    origin_x,
                    origin_y,
                    Some(sel),
                    tq,
                    thint,
                );
            }
            if let Some(draft) = draft_opt {
                render_annotation(&mut out, draft, origin_x, origin_y, Some(sel));
            }
        }
        Some((dst_local, out))
    }

    /// Places a new auto-incrementing number badge and records a single-click stamp so a
    /// follow-up double-click on an underlying `Text` annotation can roll it back cleanly.
    fn push_number_badge_at_click(
        &mut self,
        vx: i32,
        vy: i32,
        ax: f32,
        ay: f32,
        color: RgbaColor,
        radius: f32,
    ) {
        let num = self.history.next_badge_number();
        self.history.push(Annotation::NumberBadge {
            center: (ax, ay),
            number: num,
            color,
            radius,
        });
        let pushed_idx = self.history.items().len().checked_sub(1);
        self.selected_index = pushed_idx;
        self.last_single_click_stamp = pushed_idx.map(|idx| (idx, vx, vy, Instant::now()));
        self.recompute_bars();
        self.request_redraw();
    }

    /// Rolls back an accidental single-click `Number` badge or 1-point `Mosaic` stamp when the
    /// second click of a double-click resolves to editing an existing `Annotation::Text`.
    fn rollback_recent_single_click_if_matching(
        &mut self,
        hit_idx: usize,
        vx: i32,
        vy: i32,
        now: Instant,
    ) -> bool {
        let Some((stamped_idx, sx, sy, stamped_at)) = self.last_single_click_stamp.take() else {
            return false;
        };
        let within_window = now.saturating_duration_since(stamped_at) <= Duration::from_millis(550);
        let within_dist = vx.saturating_sub(sx).abs().max(vy.saturating_sub(sy).abs()) <= 8;
        let is_latest = self.history.items().len().checked_sub(1) == Some(stamped_idx);
        if within_window && within_dist && is_latest && stamped_idx != hit_idx {
            let _ = self.history.undo();
            self.history.clear_redo();
            if self.selected_index == Some(stamped_idx) {
                self.selected_index = None;
            }
            self.draft_mosaic_cache = None;
            self.recompute_bars();
            self.request_redraw();
            return true;
        }
        false
    }

    /// Renders the canvas-native inline text editor in exact WYSIWYG order:
    /// 1) Selection highlight (`rgba(51,112,255,0.26)`),
    /// 2) Text glyphs with live bold/italic/color/outline halo (shared `TextAlphaMaskCache`),
    /// 3) Active IME preedit underline (`rgba(0,0,0,0.78)`),
    /// 4) `1.5px` crisp pure-black caret with subtle white halo (`rgba(255,255,255,0.55)`),
    /// 5) Crisp `1px` solid thin black border (`0.72` idle / `0.95` hover or drag, zero dashes).
    #[cfg(test)]
    fn render_inline_text_chrome(&mut self, mon: MonitorInfo) {
        let Some(ed) = &self.inline_text else {
            return;
        };
        let s = mon.scale();
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let lx = (ed.origin_x - ox) as f32;
        let ly = (ed.origin_y - oy) as f32;
        let w = ed.width as f32;
        let h = ed.height as f32;
        let tx_i = ed.origin_x + TEXT_EDIT_MARGIN_X_PX - ox;
        let ty_i = ed.origin_y + TEXT_EDIT_PAD_Y_PX - oy;
        let tx = tx_i as f32;
        let ty = ty_i as f32;
        let fpx = ed.font_px();
        let radius = 2.0 * s;
        let inner_h = ed.inner_viewport_height();
        let scroll_y = ed.vertical_scroll_y();
        let overflows = ed.layout.content_size().1 > inner_h;
        let clip_y_range = |ry: i32, rh: i32| -> Option<(i32, i32)> {
            let y0 = (ry - scroll_y).max(0);
            let y1 = (ry + rh - scroll_y).min(inner_h);
            (y1 > y0).then_some((y0, y1 - y0))
        };

        // 1. Selection highlight (hidden while IME preedit temporarily replaces selected text).
        if ed.preedit_range.is_none()
            && let Some((sel_lo, sel_hi)) = ed.draft.selection_range()
        {
            let mut sel_paint = Paint::default();
            sel_paint.set_color(Color::from_rgba8(15, 23, 42, 46));
            for (rx, ry, rw, rh) in ed.layout.selection_rects(sel_lo, sel_hi) {
                if let Some((cy, ch)) = clip_y_range(ry, rh)
                    && let Some(rect) = tiny_skia::Rect::from_xywh(
                        tx + rx as f32,
                        ty + cy as f32,
                        rw as f32,
                        ch as f32,
                    )
                {
                    self.frame_pixmap
                        .fill_rect(rect, &sel_paint, Transform::identity(), None);
                }
            }
        }

        // 2. Text body (exact parity with committed `Annotation::Text`, including real-time outline).
        let visible_text: std::borrow::Cow<'_, str> = if overflows {
            let vis_end = scroll_y.saturating_add(inner_h);
            let mut buf = String::new();
            let mut first = true;
            for line in &ed.layout.lines {
                if line.y >= scroll_y && line.y.saturating_add(ed.line_h) <= vis_end {
                    if !first {
                        buf.push('\n');
                    }
                    first = false;
                    let s_b = line.byte_start.min(ed.display_text.len());
                    let e_b = line.byte_end.min(ed.display_text.len()).max(s_b);
                    if ed.display_text.is_char_boundary(s_b)
                        && ed.display_text.is_char_boundary(e_b)
                    {
                        buf.push_str(&ed.display_text[s_b..e_b]);
                    }
                }
            }
            std::borrow::Cow::Owned(buf)
        } else {
            std::borrow::Cow::Borrowed(&ed.wrapped_display)
        };
        if !visible_text.is_empty() {
            let outline_opt = if ed.outline {
                let halo_r = if fpx >= 30 { 2 } else { 1 };
                let halo_color = if ed.color.is_very_light() {
                    TextColor {
                        r: 15,
                        g: 23,
                        b: 42,
                        a: 235,
                    }
                } else {
                    TextColor {
                        r: 255,
                        g: 255,
                        b: 255,
                        a: 240,
                    }
                };
                Some((halo_color, halo_r))
            } else if ed.color.is_very_light() {
                draw_edit_text_onto_pixmap_styled(
                    &mut self.frame_pixmap,
                    &visible_text,
                    tx_i + 1,
                    ty_i + 1,
                    fpx,
                    ed.bold,
                    ed.italic,
                    TextColor {
                        r: 15,
                        g: 23,
                        b: 42,
                        a: 185,
                    },
                    None,
                    None,
                );
                None
            } else {
                None
            };
            draw_edit_text_onto_pixmap_styled(
                &mut self.frame_pixmap,
                &visible_text,
                tx_i,
                ty_i,
                fpx,
                ed.bold,
                ed.italic,
                ed.color.to_text_color(),
                outline_opt,
                None,
            );
        }

        // 3. Active IME composition underline.
        if let Some((pre_lo, pre_hi)) = ed.preedit_range {
            let ul_h = (1.0 * s).max(1.0);
            let ul_hi_i = ul_h.ceil() as i32;
            let mut ul_paint = Paint::default();
            ul_paint.set_color(Color::from_rgba8(0, 0, 0, 199));
            for (rx, ry, rw, rh) in ed.layout.selection_rects(pre_lo, pre_hi) {
                let ul_y = ry + rh - 2 - scroll_y;
                if ul_y >= 0
                    && ul_y.saturating_add(ul_hi_i) <= inner_h
                    && let Some(rect) =
                        tiny_skia::Rect::from_xywh(tx + rx as f32, ty + ul_y as f32, rw as f32, ul_h)
                {
                    self.frame_pixmap
                        .fill_rect(rect, &ul_paint, Transform::identity(), None);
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
                let mut guard_paint = Paint::default();
                guard_paint.set_color(Color::from_rgba8(255, 255, 255, 140));
                if let Some(g_rect) = tiny_skia::Rect::from_xywh(
                    caret_x - 0.8,
                    caret_y - 0.4,
                    caret_w + 1.6,
                    caret_h + 0.8,
                ) {
                    self.frame_pixmap
                        .fill_rect(g_rect, &guard_paint, Transform::identity(), None);
                }
                let mut caret_paint = Paint {
                    anti_alias: true,
                    ..Paint::default()
                };
                caret_paint.set_color(Color::from_rgba8(0, 0, 0, 255));
                if let Some(c_rect) = tiny_skia::Rect::from_xywh(caret_x, caret_y, caret_w, caret_h)
                {
                    self.frame_pixmap
                        .fill_rect(c_rect, &caret_paint, Transform::identity(), None);
                }
            }
        }

        // 5. Crisp 1px thin black outer border matching the screenshot selection frame.
        let drag_active = self.hovered_inline_border
            || matches!(self.mode, InteractionMode::DraggingInlineText { .. });

        stroke_rounded_rect(
            &mut self.frame_pixmap,
            lx - 0.5,
            ly - 0.5,
            w + 1.0,
            h + 1.0,
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(0, 0, 0, if drag_active { 242 } else { 184 }),
        );
    }

    /// Renders an ultra-faint 1px hover border around an existing `Annotation::Text` so users
    /// immediately notice text blocks can be double-clicked to edit from any tool mode.
    #[cfg(test)]
    fn render_hovered_text_hint(&mut self) {
        let Some(idx) = self.hovered_text_index else {
            return;
        };
        if Some(idx) == self.selected_index
            || self.inline_text.as_ref().and_then(|ed| ed.editing_index) == Some(idx)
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
        }) = self.history.items().get(idx).cloned()
        else {
            return;
        };
        let s = self.active_monitor_for_selection().scale();
        let max_w = text_max_width_for_clip(origin, self.annotation_clip_rect());
        let bounds = text_annotation_bounds(origin, &content, font_size, bold, italic, max_w);
        let (lx0, ly0) = self.ann_to_local_f32(bounds.left as f32, bounds.top as f32);
        let (lx1, ly1) = self.ann_to_local_f32(bounds.right as f32, bounds.bottom as f32);
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            lx0 - 0.5,
            ly0 - 0.5,
            (lx1 - lx0).max(12.0) + 1.0,
            (ly1 - ly0).max(12.0) + 1.0,
            3.0 * s,
            (1.0 * s).max(1.0),
            Color::from_rgba8(0, 0, 0, 89),
        );
    }

    /// Highlights the target annotation under the cursor in `EraserMode::Object` with a restrained
    /// `1px` solid `#EF4444` outline and ultra-faint rose tint so users know unambiguously what clicking deletes.
    #[cfg(test)]
    fn render_hovered_eraser_hint(&mut self) {
        let Some(idx) = self.hovered_eraser_index else {
            return;
        };
        let Some(ann) = self.history.items().get(idx).cloned() else {
            return;
        };
        let s = self.active_monitor_for_selection().scale();
        let red_stroke = Color::from_rgba8(239, 68, 68, 200);
        let red_tint = Color::from_rgba8(239, 68, 68, 18);
        let stroke_w = (1.0 * s).max(1.0);

        match ann {
            Annotation::Shape {
                kind: ShapeKind::Ellipse,
                rect,
                ..
            } => {
                let (lx0, ly0) = self.ann_to_local_f32(rect.left as f32, rect.top as f32);
                let (lx1, ly1) = self.ann_to_local_f32(rect.right as f32, rect.bottom as f32);
                if let Some(path) = build_ellipse_path(
                    lx0 - 2.0,
                    ly0 - 2.0,
                    (lx1 - lx0).max(4.0) + 4.0,
                    (ly1 - ly0).max(4.0) + 4.0,
                ) {
                    let mut fp = Paint::default();
                    fp.set_color(red_tint);
                    fp.anti_alias = true;
                    self.frame_pixmap.fill_path(
                        &path,
                        &fp,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    let mut rp = Paint::default();
                    rp.set_color(red_stroke);
                    rp.anti_alias = true;
                    let st = Stroke {
                        width: stroke_w,
                        ..Stroke::default()
                    };
                    self.frame_pixmap
                        .stroke_path(&path, &rp, &st, Transform::identity(), None);
                }
            }
            Annotation::NumberBadge { center, radius, .. } => {
                let (cx, cy) = self.ann_to_local_f32(center.0, center.1);
                let vr = if let Some(sv) = &self.stitched_view {
                    radius * sv.view_scale
                } else {
                    radius
                };
                let mut pb = PathBuilder::new();
                pb.push_circle(cx, cy, vr + 4.0 * s);
                if let Some(p) = pb.finish() {
                    let mut fp = Paint::default();
                    fp.set_color(red_tint);
                    fp.anti_alias = true;
                    self.frame_pixmap.fill_path(
                        &p,
                        &fp,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    let mut rp = Paint::default();
                    rp.set_color(red_stroke);
                    rp.anti_alias = true;
                    let st = Stroke {
                        width: stroke_w,
                        ..Stroke::default()
                    };
                    self.frame_pixmap
                        .stroke_path(&p, &rp, &st, Transform::identity(), None);
                }
            }
            other => {
                if let Some(local_box) = self.annotation_dirty_rect_local(&other) {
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
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            r.left as f32,
                            r.top as f32,
                            r.width() as f32,
                            r.height() as f32,
                            3.0 * s,
                            red_tint,
                        );
                        stroke_rounded_rect(
                            &mut self.frame_pixmap,
                            r.left as f32,
                            r.top as f32,
                            r.width() as f32,
                            r.height() as f32,
                            3.0 * s,
                            stroke_w,
                            red_stroke,
                        );
                    }
                }
            }
        }
    }

    /// Draws crisp Figma-style selection border (`1px` solid `rgba(51,112,255,0.72)`) and compact
    /// control handles (`6×6px` micro-rounded squares on Shape/Text, `3.5px` dots on Arrow).
    /// Strictly overlay-only (never invoked during PNG/clipboard/OCR/Pin export).
    #[cfg(test)]
    fn render_selected_annotation_overlay(&mut self, sel: ScreenRect) {
        let Some(sel_idx) = self.selected_index else {
            return;
        };
        if self.inline_text.as_ref().and_then(|ed| ed.editing_index) == Some(sel_idx) {
            return;
        }
        let Some(ann) = self.history.items().get(sel_idx).cloned() else {
            return;
        };

        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let vp_local = ScreenRect::new(
            sel.left - ox - 14,
            sel.top - oy - 14,
            sel.right - ox + 14,
            sel.bottom - oy + 14,
        );
        let sel_border_color = Color::from_rgba8(51, 112, 255, 184);
        let sel_border_w = (1.0 * s).max(1.0);
        let handle_border = Color::from_rgba8(51, 112, 255, 255);
        let handle_stroke_w = (1.25 * s).max(1.0);
        let shadow_color = Color::from_rgba8(15, 23, 42, 42);

        let draw_square_handle = |pixmap: &mut Pixmap, lx: f32, ly: f32| {
            if !vp_local.contains(lx.round() as i32, ly.round() as i32) {
                return;
            }
            let sz = 6.0 * s;
            let hr = 1.5 * s;
            let hx0 = lx - sz * 0.5;
            let hy0 = ly - sz * 0.5;
            fill_rounded_rect(
                pixmap,
                hx0 - 0.4 * s,
                hy0 + 0.75 * s,
                sz + 0.8 * s,
                sz + 0.8 * s,
                hr + 0.4 * s,
                shadow_color,
            );
            fill_rounded_rect(pixmap, hx0, hy0, sz, sz, hr, Color::WHITE);
            stroke_rounded_rect(pixmap, hx0, hy0, sz, sz, hr, handle_stroke_w, handle_border);
        };

        let draw_dot_handle = |pixmap: &mut Pixmap, lx: f32, ly: f32, r: f32| {
            if !vp_local.contains(lx.round() as i32, ly.round() as i32) {
                return;
            }
            let mut sh_pb = PathBuilder::new();
            sh_pb.push_circle(lx, ly + 0.75 * s, r + 0.8 * s);
            if let Some(p) = sh_pb.finish() {
                let mut sp = Paint::default();
                sp.set_color(shadow_color);
                sp.anti_alias = true;
                pixmap.fill_path(&p, &sp, FillRule::Winding, Transform::identity(), None);
            }
            let mut pb = PathBuilder::new();
            pb.push_circle(lx, ly, r);
            if let Some(p) = pb.finish() {
                let mut fp = Paint::default();
                fp.set_color(Color::WHITE);
                fp.anti_alias = true;
                pixmap.fill_path(&p, &fp, FillRule::Winding, Transform::identity(), None);
                let mut rp = Paint::default();
                rp.set_color(handle_border);
                rp.anti_alias = true;
                let st = Stroke {
                    width: handle_stroke_w,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&p, &rp, &st, Transform::identity(), None);
            }
        };

        match ann {
            Annotation::Arrow { start, end, .. } => {
                let (sx, sy) = self.ann_to_local_f32(start.0, start.1);
                let (ex, ey) = self.ann_to_local_f32(end.0, end.1);
                let hr = (3.5 * s).max(3.2);
                draw_dot_handle(&mut self.frame_pixmap, sx, sy, hr);
                draw_dot_handle(&mut self.frame_pixmap, ex, ey, hr);
            }
            Annotation::Shape { rect, .. } => {
                let (lx0, ly0) = self.ann_to_local_f32(rect.left as f32, rect.top as f32);
                let (lx1, ly1) = self.ann_to_local_f32(rect.right as f32, rect.bottom as f32);
                let rw = (lx1 - lx0).max(1.0);
                let rh = (ly1 - ly0).max(1.0);
                stroke_rounded_rect(
                    &mut self.frame_pixmap,
                    lx0 - 0.5,
                    ly0 - 0.5,
                    rw + 1.0,
                    rh + 1.0,
                    2.0 * s,
                    sel_border_w,
                    sel_border_color,
                );
                for h in ResizeHandle::ALL {
                    let (ax, ay) = h.anchor_point(rect);
                    let (hx, hy) = self.ann_to_local_f32(ax as f32, ay as f32);
                    draw_square_handle(&mut self.frame_pixmap, hx, hy);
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
                    for &(px, py) in &points {
                        min_x = min_x.min(px);
                        max_x = max_x.max(px);
                        min_y = min_y.min(py);
                        max_y = max_y.max(py);
                    }
                    let pad = (stroke_width * 0.5).max(4.0);
                    let (lx0, ly0) = self.ann_to_local_f32(min_x - pad, min_y - pad);
                    let (lx1, ly1) = self.ann_to_local_f32(max_x + pad, max_y + pad);
                    stroke_rounded_rect(
                        &mut self.frame_pixmap,
                        lx0,
                        ly0,
                        (lx1 - lx0).max(8.0),
                        (ly1 - ly0).max(8.0),
                        2.5 * s,
                        sel_border_w,
                        sel_border_color,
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
                let max_w = text_max_width_for_clip(origin, self.annotation_clip_rect());
                let bounds =
                    text_annotation_bounds(origin, &content, font_size, bold, italic, max_w);
                let (lx0, ly0) = self.ann_to_local_f32(bounds.left as f32, bounds.top as f32);
                let (lx1, ly1) = self.ann_to_local_f32(bounds.right as f32, bounds.bottom as f32);
                let bw = (lx1 - lx0).max(12.0);
                let bh = (ly1 - ly0).max(12.0);
                let text_sel_border = Color::from_rgba8(0, 0, 0, 217);
                stroke_rounded_rect(
                    &mut self.frame_pixmap,
                    lx0 - 0.5,
                    ly0 - 0.5,
                    bw + 1.0,
                    bh + 1.0,
                    2.0 * s,
                    sel_border_w,
                    text_sel_border,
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
                    fill_rounded_rect(
                        &mut self.frame_pixmap,
                        hx0 - 0.4 * s,
                        hy0 + 0.75 * s,
                        sz + 0.8 * s,
                        sz + 0.8 * s,
                        hr + 0.4 * s,
                        shadow_color,
                    );
                    fill_rounded_rect(&mut self.frame_pixmap, hx0, hy0, sz, sz, hr, Color::WHITE);
                    stroke_rounded_rect(
                        &mut self.frame_pixmap,
                        hx0,
                        hy0,
                        sz,
                        sz,
                        hr,
                        handle_stroke_w,
                        text_sel_border,
                    );
                }
            }
            Annotation::NumberBadge { center, radius, .. } => {
                let (cx, cy) = self.ann_to_local_f32(center.0, center.1);
                let view_r = if let Some(sv) = &self.stitched_view {
                    radius * sv.view_scale
                } else {
                    radius
                };
                let ring_r = view_r.max(8.0) + 4.5 * s;
                if vp_local.contains(cx.round() as i32, cy.round() as i32) {
                    let mut halo_pb = PathBuilder::new();
                    halo_pb.push_circle(cx, cy, ring_r + 1.5 * s);
                    if let Some(p) = halo_pb.finish() {
                        let mut hp = Paint::default();
                        hp.set_color(Color::from_rgba8(51, 112, 255, 48));
                        hp.anti_alias = true;
                        self.frame_pixmap.fill_path(
                            &p,
                            &hp,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                    let mut pb = PathBuilder::new();
                    pb.push_circle(cx, cy, ring_r);
                    if let Some(p) = pb.finish() {
                        let mut rp = Paint::default();
                        rp.set_color(Color::from_rgba8(51, 112, 255, 235));
                        rp.anti_alias = true;
                        let st = Stroke {
                            width: (1.75 * s).max(1.5),
                            ..Stroke::default()
                        };
                        self.frame_pixmap
                            .stroke_path(&p, &rp, &st, Transform::identity(), None);
                    }
                }
            }
            Annotation::Mosaic { .. } | Annotation::Eraser { .. } => {}
        }
    }

    #[cfg(test)]
    fn render_size_badge(&mut self, sel: ScreenRect, mon: MonitorInfo) {
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let s = mon.scale();
        let font_px = (12.0 * s).round() as i32;
        let label = if let Some(sv) = &self.stitched_view {
            if sv.max_scroll_y > 0.5 {
                format!(
                    "滚动长图  {} × {}  ·  滚轮上下浏览与标注",
                    sv.pixmap.width(),
                    sv.pixmap.height()
                )
            } else {
                format!("滚动长图  {} × {}", sv.pixmap.width(), sv.pixmap.height())
            }
        } else {
            format!("{} × {}", sel.width(), sel.height())
        };
        let (tw, th) = measure_text(&label, font_px, false, None);
        let pad_x = (8.0 * s).round() as i32;
        let pad_y = (3.0 * s).round() as i32;
        let badge_w = tw + pad_x * 2;
        let badge_h = th + pad_y * 2;
        let gap = (6.0 * s).round() as i32;

        let bx = sel.left.clamp(
            mon.bounds.left + gap,
            (mon.bounds.right - gap - badge_w).max(mon.bounds.left + gap),
        );
        let by = if sel.top - gap - badge_h >= mon.bounds.top + 4 {
            sel.top - gap - badge_h
        } else {
            sel.top + gap
        };

        let lx = (bx - ox) as f32;
        let ly = (by - oy) as f32;
        let radius = 5.5 * s;
        draw_floating_shadow(
            &mut self.frame_pixmap,
            lx,
            ly,
            badge_w as f32,
            badge_h as f32,
            radius,
            s,
        );
        fill_rounded_rect(
            &mut self.frame_pixmap,
            lx,
            ly,
            badge_w as f32,
            badge_h as f32,
            radius,
            Color::from_rgba8(15, 23, 42, 224),
        );
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            lx + 0.5,
            ly + 0.5,
            (badge_w as f32 - 1.0).max(1.0),
            (badge_h as f32 - 1.0).max(1.0),
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(255, 255, 255, 36),
        );
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            &label,
            bx - ox,
            by - oy,
            font_px,
            false,
            TextColor::WHITE,
            None,
            Some((badge_w, badge_h)),
        );
    }

    /// Renders the 16-button Lucide toolbar into a compact local `Pixmap` with shadow margin
    /// (without the tooltip pill, which Direct2D draws directly on top for translation invariance).
    pub(super) fn render_toolbar_to_pixmap(&self) -> Option<(i32, Pixmap)> {
        let tb = self.toolbar_layout.as_ref()?;
        let s = tb.scale;
        let pad = (22.0 * s).ceil() as i32;
        let pm_w = (tb.bar_rect.width() + pad * 2).max(1) as u32;
        let pm_h = (tb.bar_rect.height() + pad * 2).max(1) as u32;
        let mut pixmap = Pixmap::new(pm_w, pm_h)?;
        let ox = tb.bar_rect.left - pad;
        let oy = tb.bar_rect.top - pad;
        let bx = (tb.bar_rect.left - ox) as f32;
        let by = (tb.bar_rect.top - oy) as f32;
        let bw = tb.bar_rect.width() as f32;
        let bh = tb.bar_rect.height() as f32;
        let radius = 10.0 * s;

        draw_floating_shadow(&mut pixmap, bx, by, bw, bh, radius, s);
        fill_rounded_rect(
            &mut pixmap,
            bx,
            by,
            bw,
            bh,
            radius,
            Color::from_rgba8(255, 255, 255, 247),
        );
        stroke_rounded_rect(
            &mut pixmap,
            bx + 0.5,
            by + 0.5,
            bw - 1.0,
            bh - 1.0,
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(226, 232, 240, 238),
        );

        let mut div_paint = Paint::default();
        div_paint.set_color(Color::from_rgba8(226, 232, 240, 255));
        for &(dx, dt, db) in &tb.dividers {
            if let Some(r) = tiny_skia::Rect::from_xywh(
                (dx - ox) as f32,
                (dt - oy) as f32,
                (1.0 * s).max(1.0),
                (db - dt).max(1) as f32,
            ) {
                pixmap.fill_rect(r, &div_paint, Transform::identity(), None);
            }
        }

        for btn in &tb.buttons {
            let is_hovered = self.hovered_action == Some(btn.action);
            let is_active = match btn.action {
                ToolbarAction::ToolShape => self.active_tool == Some(AnnotationTool::Shape),
                ToolbarAction::ToolArrow => self.active_tool == Some(AnnotationTool::Arrow),
                ToolbarAction::ToolPen => self.active_tool == Some(AnnotationTool::Pen),
                ToolbarAction::ToolNumber => self.active_tool == Some(AnnotationTool::Number),
                ToolbarAction::ToolMosaic => self.active_tool == Some(AnnotationTool::Mosaic),
                ToolbarAction::ToolText => self.active_tool == Some(AnnotationTool::Text),
                ToolbarAction::ToolEraser => self.active_tool == Some(AnnotationTool::Eraser),
                _ => false,
            };
            let is_disabled = match btn.action {
                ToolbarAction::Undo => !self.history.can_undo(),
                ToolbarAction::Redo => !self.history.can_redo(),
                ToolbarAction::ScrollCapture => self.is_stitched_review(),
                _ => false,
            };

            let rx = (btn.rect.left - ox) as f32;
            let ry = (btn.rect.top - oy) as f32;
            let rw = btn.rect.width() as f32;
            let rh = btn.rect.height() as f32;
            let btn_r = 6.0 * s;

            if btn.action.is_primary() {
                let bg = if is_hovered {
                    Color::from_rgba8(37, 99, 235, 255)
                } else {
                    Color::from_rgba8(51, 112, 255, 255)
                };
                fill_rounded_rect(&mut pixmap, rx, ry, rw, rh, btn_r, bg);
                draw_toolbar_icon(&mut pixmap, btn.action, btn.rect, ox, oy, s, Color::WHITE);
            } else {
                if is_active {
                    fill_rounded_rect(
                        &mut pixmap,
                        rx,
                        ry,
                        rw,
                        rh,
                        btn_r,
                        Color::from_rgba8(239, 244, 255, 255),
                    );
                } else if is_hovered && !is_disabled {
                    let hover_bg = if btn.action == ToolbarAction::Cancel {
                        Color::from_rgba8(254, 226, 226, 255)
                    } else {
                        Color::from_rgba8(241, 245, 249, 255)
                    };
                    fill_rounded_rect(&mut pixmap, rx, ry, rw, rh, btn_r, hover_bg);
                }

                let icon_color = if is_disabled {
                    Color::from_rgba8(148, 163, 184, 175)
                } else if is_active {
                    Color::from_rgba8(51, 112, 255, 255)
                } else if btn.action == ToolbarAction::Cancel && is_hovered {
                    Color::from_rgba8(220, 38, 38, 255)
                } else {
                    Color::from_rgba8(51, 65, 85, 255)
                };
                draw_toolbar_icon(&mut pixmap, btn.action, btn.rect, ox, oy, s, icon_color);
            }
        }
        Some((pad, pixmap))
    }

    #[cfg(test)]
    fn render_toolbar(&mut self) {
        let Some(tb) = self.toolbar_layout.clone() else {
            return;
        };
        let Some((pad, pm)) = self.render_toolbar_to_pixmap() else {
            return;
        };
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let clip = ScreenRect::new(
            0,
            0,
            self.frame_pixmap.width() as i32,
            self.frame_pixmap.height() as i32,
        );
        alpha_blit_pixmap_rect(
            &pm,
            tb.bar_rect.left - ox - pad,
            tb.bar_rect.top - oy - pad,
            &mut self.frame_pixmap,
            clip,
        );
        if let Some(act) = self.hovered_action {
            let is_disabled = match act {
                ToolbarAction::Undo => !self.history.can_undo(),
                ToolbarAction::Redo => !self.history.can_redo(),
                ToolbarAction::ScrollCapture => self.is_stitched_review(),
                _ => false,
            };
            if !is_disabled
                && let Some(btn) = tb.buttons.iter().find(|b| b.action == act)
            {
                self.render_tooltip(act.tooltip(), btn.rect, tb.scale);
            }
        }
    }

    /// Renders the contextual style sub-bar (pointer, icons, swatches, slider) into a compact
    /// local `Pixmap` with shadow margin for GPU texture caching.
    pub(super) fn render_subbar_to_pixmap(&self) -> Option<(i32, Pixmap)> {
        let sb = self.subbar_layout.as_ref()?;
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let pad = (30.0 * s).ceil() as i32;
        let pm_w = (sb.bar_rect.width() + pad * 2).max(1) as u32;
        let pm_h = (sb.bar_rect.height() + pad * 2).max(1) as u32;
        let mut frame_pixmap = Pixmap::new(pm_w, pm_h)?;
        let ox = sb.bar_rect.left - pad;
        let oy = sb.bar_rect.top - pad;
        let bx = (sb.bar_rect.left - ox) as f32;
        let by = (sb.bar_rect.top - oy) as f32;
        let bw = sb.bar_rect.width() as f32;
        let bh = sb.bar_rect.height() as f32;
        let radius = 10.0 * s;

        draw_subbar_pill_with_pointer(
            &mut frame_pixmap,
            bx,
            by,
            bw,
            bh,
            radius,
            (sb.pointer_x - ox) as f32,
            sb.pointer_on_top,
            s,
        );

        let mut div_paint = Paint::default();
        div_paint.set_color(Color::from_rgba8(226, 232, 240, 255));
        for &(dx, dt, db) in &sb.dividers {
            if let Some(r) = tiny_skia::Rect::from_xywh(
                (dx - ox) as f32,
                (dt - oy) as f32,
                (1.0 * s).max(1.0),
                (db - dt).max(1) as f32,
            ) {
                frame_pixmap.fill_rect(r, &div_paint, Transform::identity(), None);
            }
        }

        let active_bg = Color::from_rgba8(239, 244, 255, 255);
        let hover_bg = Color::from_rgba8(241, 245, 249, 255);
        let brand_blue = Color::from_rgba8(51, 112, 255, 255);
        let slate_icon = Color::from_rgba8(51, 65, 85, 255);
        let font_px = (11.5 * s).round() as i32;
        let draw_btn_bg =
            |pm: &mut Pixmap, rx: f32, ry: f32, rw: f32, rh: f32, active: bool, hovered: bool| {
                if active {
                    fill_rounded_rect(pm, rx, ry, rw, rh, 6.0 * s, active_bg);
                } else if hovered {
                    fill_rounded_rect(pm, rx, ry, rw, rh, 6.0 * s, hover_bg);
                }
            };

        for (item, rect) in &sb.items {
            let rx = (rect.left - ox) as f32;
            let ry = (rect.top - oy) as f32;
            let rw = rect.width() as f32;
            let rh = rect.height() as f32;
            let cx = rx + rw * 0.5;
            let cy = ry + rh * 0.5;
            let hovered = self.hovered_subbar == Some(*item);

            match *item {
                SubBarItem::ShapeRect
                | SubBarItem::ShapeEllipse
                | SubBarItem::ShapeOutline
                | SubBarItem::ShapeFilled
                | SubBarItem::PenNormal
                | SubBarItem::PenHighlighter
                | SubBarItem::MosaicPixelate
                | SubBarItem::MosaicBlur
                | SubBarItem::FontSizeMinus
                | SubBarItem::FontSizePlus => {
                    let (active, icon) = match *item {
                        SubBarItem::ShapeRect => {
                            (self.shape_kind == ShapeKind::Rect, SubBarIcon::RectOutline)
                        }
                        SubBarItem::ShapeEllipse => (
                            self.shape_kind == ShapeKind::Ellipse,
                            SubBarIcon::EllipseOutline,
                        ),
                        SubBarItem::ShapeOutline => (
                            self.shape_style == ShapeStyle::Outline,
                            SubBarIcon::StyleOutline,
                        ),
                        SubBarItem::ShapeFilled => (
                            self.shape_style == ShapeStyle::Filled,
                            SubBarIcon::StyleFilled,
                        ),
                        SubBarItem::PenNormal => {
                            (self.pen_kind == PenKind::Normal, SubBarIcon::PenBrush)
                        }
                        SubBarItem::PenHighlighter => (
                            self.pen_kind == PenKind::Highlighter,
                            SubBarIcon::Highlighter,
                        ),
                        SubBarItem::MosaicPixelate => (
                            self.mosaic_mode == MosaicMode::Pixelate,
                            SubBarIcon::MosaicPixelate,
                        ),
                        SubBarItem::MosaicBlur => {
                            (self.mosaic_mode == MosaicMode::Blur, SubBarIcon::MosaicBlur)
                        }
                        SubBarItem::FontSizeMinus => (false, SubBarIcon::StepMinus),
                        _ => (false, SubBarIcon::StepPlus),
                    };
                    draw_btn_bg(&mut frame_pixmap, rx, ry, rw, rh, active, hovered);
                    draw_subbar_icon(
                        &mut frame_pixmap,
                        icon,
                        *rect,
                        ox,
                        oy,
                        s,
                        if active { brand_blue } else { slate_icon },
                    );
                }
                SubBarItem::EraserBrush | SubBarItem::EraserObject => {
                    let is_brush = *item == SubBarItem::EraserBrush;
                    let active = (is_brush && self.eraser_mode == EraserMode::Brush)
                        || (!is_brush && self.eraser_mode == EraserMode::Object);
                    draw_btn_bg(&mut frame_pixmap, rx, ry, rw, rh, active, hovered);
                    let fg_skia = if active { brand_blue } else { slate_icon };
                    let fg_text = if active {
                        TextColor {
                            r: 51,
                            g: 112,
                            b: 255,
                            a: 255,
                        }
                    } else {
                        TextColor {
                            r: 51,
                            g: 65,
                            b: 85,
                            a: 255,
                        }
                    };
                    let icon = if is_brush {
                        SubBarIcon::EraserSmudge
                    } else {
                        SubBarIcon::EraserObject
                    };
                    let icon_rect = ScreenRect::new(
                        rect.left + (4.0 * s).round() as i32,
                        rect.top,
                        rect.left + (20.0 * s).round() as i32,
                        rect.bottom,
                    );
                    draw_subbar_icon(&mut frame_pixmap, icon, icon_rect, ox, oy, s * 0.9, fg_skia);
                    let label = if is_brush { "涂抹" } else { "整项" };
                    let text_left = rect.left + (20.0 * s).round() as i32 - ox;
                    let text_w = (rect.width() - (22.0 * s).round() as i32).max(16);
                    draw_text_onto_pixmap(
                        &mut frame_pixmap,
                        label,
                        text_left,
                        rect.top - oy,
                        font_px,
                        active,
                        fg_text,
                        None,
                        Some((text_w, rect.height())),
                    );
                }
                SubBarItem::TextBold | SubBarItem::TextItalic | SubBarItem::TextOutline => {
                    let (active, icon) = match *item {
                        SubBarItem::TextBold => (self.text_bold, SubBarIcon::TextBold),
                        SubBarItem::TextItalic => (self.text_italic, SubBarIcon::TextItalic),
                        _ => (self.text_outline, SubBarIcon::TextOutline),
                    };
                    draw_btn_bg(&mut frame_pixmap, rx, ry, rw, rh, active, hovered);
                    draw_subbar_icon(
                        &mut frame_pixmap,
                        icon,
                        *rect,
                        ox,
                        oy,
                        s,
                        if active { brand_blue } else { slate_icon },
                    );
                }
                SubBarItem::SizeSmall | SubBarItem::SizeMedium | SubBarItem::SizeLarge => {
                    let preset = match *item {
                        SubBarItem::SizeSmall => SizePreset::Small,
                        SubBarItem::SizeMedium => SizePreset::Medium,
                        _ => SizePreset::Large,
                    };
                    let active = self
                        .subbar_tool()
                        .map(|t| self.tool_sizes.nearest_preset(t, self.pen_kind))
                        == Some(preset);
                    draw_btn_bg(&mut frame_pixmap, rx, ry, rw, rh, active, hovered);
                    let dot_r = match preset {
                        SizePreset::Small => 2.5 * s,
                        SizePreset::Medium => 4.0 * s,
                        SizePreset::Large => 5.6 * s,
                    };
                    let mut pb = PathBuilder::new();
                    pb.push_circle(cx, cy, dot_r);
                    if let Some(p) = pb.finish() {
                        let mut paint = Paint::default();
                        paint.set_color(if active {
                            brand_blue
                        } else {
                            Color::from_rgba8(71, 85, 105, 255)
                        });
                        paint.anti_alias = true;
                        frame_pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                SubBarItem::Color(idx) => {
                    let c = ANNOTATION_PALETTE[idx];
                    let active = self.color_idx == idx;
                    let swatch_r = 6.8 * s;
                    if active {
                        let mut outer_pb = PathBuilder::new();
                        outer_pb.push_circle(cx, cy, swatch_r + 2.8 * s);
                        if let Some(p) = outer_pb.finish() {
                            let mut rp = Paint::default();
                            rp.set_color(brand_blue);
                            rp.anti_alias = true;
                            let st = Stroke {
                                width: (1.75 * s).max(1.4),
                                ..Stroke::default()
                            };
                            frame_pixmap.stroke_path(&p, &rp, &st, Transform::identity(), None);
                        }
                    } else if hovered {
                        let mut hover_pb = PathBuilder::new();
                        hover_pb.push_circle(cx, cy, swatch_r + 2.4 * s);
                        if let Some(p) = hover_pb.finish() {
                            let mut hp = Paint::default();
                            hp.set_color(Color::from_rgba8(203, 213, 225, 235));
                            hp.anti_alias = true;
                            let st = Stroke {
                                width: (1.25 * s).max(1.0),
                                ..Stroke::default()
                            };
                            frame_pixmap.stroke_path(&p, &hp, &st, Transform::identity(), None);
                        }
                    }
                    let mut pb = PathBuilder::new();
                    pb.push_circle(cx, cy, swatch_r);
                    if let Some(p) = pb.finish() {
                        let mut fp = Paint::default();
                        fp.set_color(c.to_skia());
                        fp.anti_alias = true;
                        frame_pixmap.fill_path(&p, &fp, FillRule::Winding, Transform::identity(), None);
                        if c.is_very_light() {
                            let mut bp = Paint::default();
                            bp.set_color(Color::from_rgba8(148, 163, 184, 230));
                            bp.anti_alias = true;
                            let st = Stroke {
                                width: (1.0 * s).max(1.0),
                                ..Stroke::default()
                            };
                            frame_pixmap.stroke_path(&p, &bp, &st, Transform::identity(), None);
                        }
                    }
                }
            }
        }

        if let (Some(tool), Some(vr)) = (self.subbar_tool(), sb.value_rect) {
            let is_font_trigger = tool == AnnotationTool::Text;
            let trigger_hovered = is_font_trigger && self.hovered_font_trigger;
            let vrx = (vr.left - ox) as f32;
            let vry = (vr.top - oy) as f32;
            let vrw = vr.width() as f32;
            let vrh = vr.height() as f32;
            let pill_bg = if is_font_trigger && self.font_dropdown_open {
                active_bg
            } else if trigger_hovered {
                Color::from_rgba8(226, 232, 240, 255)
            } else {
                Color::from_rgba8(241, 245, 249, 255)
            };
            fill_rounded_rect(
                &mut frame_pixmap,
                vrx,
                vry + 2.0 * s,
                vrw,
                (vrh - 4.0 * s).max(1.0),
                5.0 * s,
                pill_bg,
            );
            if is_font_trigger && (self.font_dropdown_open || trigger_hovered) {
                stroke_rounded_rect(
                    &mut frame_pixmap,
                    vrx + 0.5,
                    vry + 2.0 * s + 0.5,
                    (vrw - 1.0).max(1.0),
                    (vrh - 4.0 * s - 1.0).max(1.0),
                    5.0 * s,
                    (1.0 * s).max(1.0),
                    if self.font_dropdown_open {
                        brand_blue
                    } else {
                        Color::from_rgba8(148, 163, 184, 210)
                    },
                );
            }
            let label = self.tool_sizes.compact_value_label(tool, self.pen_kind);
            let text_w = if is_font_trigger {
                (vr.width() - (13.0 * s).round() as i32).max(20)
            } else {
                vr.width()
            };
            draw_text_onto_pixmap(
                &mut frame_pixmap,
                &label,
                vr.left - ox,
                vr.top - oy,
                (11.0 * s).round() as i32,
                is_font_trigger && self.font_dropdown_open,
                if is_font_trigger && self.font_dropdown_open {
                    TextColor {
                        r: 51,
                        g: 112,
                        b: 255,
                        a: 255,
                    }
                } else {
                    TextColor {
                        r: 51,
                        g: 65,
                        b: 85,
                        a: 255,
                    }
                },
                None,
                Some((text_w, vr.height())),
            );
            if is_font_trigger {
                let cx_tri = vrx + vrw - 8.5 * s;
                let cy_tri = vry + vrh * 0.5 + 0.5 * s;
                let hw = 3.2 * s;
                let hh = 2.0 * s;
                let mut tri = PathBuilder::new();
                tri.move_to(cx_tri - hw, cy_tri - hh * 0.6);
                tri.line_to(cx_tri + hw, cy_tri - hh * 0.6);
                tri.line_to(cx_tri, cy_tri + hh * 0.9);
                tri.close();
                if let Some(tp) = tri.finish() {
                    let mut p = Paint::default();
                    p.set_color(if self.font_dropdown_open {
                        brand_blue
                    } else {
                        slate_icon
                    });
                    p.anti_alias = true;
                    frame_pixmap.fill_path(&tp, &p, FillRule::Winding, Transform::identity(), None);
                }
            }
        }

        if let Some(sr) = sb.slider_rect {
            let ratio = self.tool_sizes.mosaic_strength_ratio();
            let pad_s = 7.0 * s;
            let track_x0 = (sr.left - ox) as f32 + pad_s;
            let track_x1 = ((sr.right - ox) as f32 - pad_s).max(track_x0 + 1.0);
            let track_cy = (sr.top - oy) as f32 + sr.height() as f32 * 0.5;
            let track_h = (4.0 * s).max(3.0);
            let thumb_x = sb
                .slider_thumb_x(ratio)
                .map(|vx| vx - ox as f32)
                .unwrap_or(track_x0 + ratio * (track_x1 - track_x0));

            fill_rounded_rect(
                &mut frame_pixmap,
                track_x0,
                track_cy - track_h * 0.5,
                track_x1 - track_x0,
                track_h,
                track_h * 0.5,
                Color::from_rgba8(226, 232, 240, 255),
            );
            fill_rounded_rect(
                &mut frame_pixmap,
                track_x0,
                track_cy - track_h * 0.5,
                (thumb_x - track_x0).max(track_h * 0.5),
                track_h,
                track_h * 0.5,
                brand_blue,
            );
            let is_active_thumb =
                self.hovered_slider || self.mode == InteractionMode::DraggingMosaicSlider;
            let thumb_r = if is_active_thumb { 6.8 * s } else { 5.8 * s };
            let mut sh_pb = PathBuilder::new();
            sh_pb.push_circle(thumb_x, track_cy + 1.0 * s, thumb_r + 1.2 * s);
            if let Some(p) = sh_pb.finish() {
                let mut sp = Paint::default();
                sp.set_color(Color::from_rgba8(15, 23, 42, 48));
                sp.anti_alias = true;
                frame_pixmap.fill_path(&p, &sp, FillRule::Winding, Transform::identity(), None);
            }
            let mut th_pb = PathBuilder::new();
            th_pb.push_circle(thumb_x, track_cy, thumb_r);
            if let Some(p) = th_pb.finish() {
                let mut fp = Paint::default();
                fp.set_color(Color::WHITE);
                fp.anti_alias = true;
                frame_pixmap.fill_path(&p, &fp, FillRule::Winding, Transform::identity(), None);
                let mut rp = Paint::default();
                rp.set_color(brand_blue);
                rp.anti_alias = true;
                let st = Stroke {
                    width: (2.0 * s).max(1.5),
                    ..Stroke::default()
                };
                frame_pixmap.stroke_path(&p, &rp, &st, Transform::identity(), None);
            }
        }
        if let Some(svr) = sb.secondary_value_rect {
            let pct = mosaic_strength_pct(self.tool_sizes.mosaic_strength);
            let label = format!("{pct}%");
            draw_text_onto_pixmap(
                &mut frame_pixmap,
                &label,
                svr.left - ox,
                svr.top - oy,
                (11.0 * s).round() as i32,
                false,
                TextColor {
                    r: 51,
                    g: 65,
                    b: 85,
                    a: 255,
                },
                None,
                Some((svr.width(), svr.height())),
            );
        }
        Some((pad, frame_pixmap))
    }

    #[cfg(test)]
    fn render_subbar(&mut self) {
        let Some(sb) = self.subbar_layout.clone() else {
            return;
        };
        let Some((pad, pm)) = self.render_subbar_to_pixmap() else {
            return;
        };
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let clip = ScreenRect::new(
            0,
            0,
            self.frame_pixmap.width() as i32,
            self.frame_pixmap.height() as i32,
        );
        alpha_blit_pixmap_rect(
            &pm,
            sb.bar_rect.left - ox - pad,
            sb.bar_rect.top - oy - pad,
            &mut self.frame_pixmap,
            clip,
        );
    }

    /// Renders the font-size preset dropdown into a compact local `Pixmap` with shadow margin.
    pub(super) fn render_font_dropdown_to_pixmap(&self) -> Option<(i32, Pixmap)> {
        let (menu_rect, items) = self.font_dropdown_layout()?;
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let pad = (18.0 * s).ceil() as i32;
        let pm_w = (menu_rect.width() + pad * 2).max(1) as u32;
        let pm_h = (menu_rect.height() + pad * 2).max(1) as u32;
        let mut frame_pixmap = Pixmap::new(pm_w, pm_h)?;
        let ox = menu_rect.left - pad;
        let oy = menu_rect.top - pad;
        let mx = (menu_rect.left - ox) as f32;
        let my = (menu_rect.top - oy) as f32;
        let mw = menu_rect.width() as f32;
        let mh = menu_rect.height() as f32;
        let radius = 8.0 * s;

        draw_floating_shadow(&mut frame_pixmap, mx, my, mw, mh, radius, s);
        fill_rounded_rect(
            &mut frame_pixmap,
            mx,
            my,
            mw,
            mh,
            radius,
            Color::from_rgba8(255, 255, 255, 250),
        );
        stroke_rounded_rect(
            &mut frame_pixmap,
            mx + 0.5,
            my + 0.5,
            (mw - 1.0).max(1.0),
            (mh - 1.0).max(1.0),
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(226, 232, 240, 238),
        );

        let cur_dp = self.tool_sizes.font_size_dp;
        let font_px = (11.5 * s).round() as i32;
        for (idx, (sz, rect)) in items.into_iter().enumerate() {
            let active = (cur_dp - sz).abs() < 0.5;
            let hovered = self.hovered_font_preset == Some(idx);
            let rx = (rect.left - ox) as f32;
            let ry = (rect.top - oy) as f32;
            let rw = rect.width() as f32;
            let rh = rect.height() as f32;
            if active {
                fill_rounded_rect(
                    &mut frame_pixmap,
                    rx,
                    ry,
                    rw,
                    rh,
                    5.0 * s,
                    Color::from_rgba8(239, 244, 255, 255),
                );
            } else if hovered {
                fill_rounded_rect(
                    &mut frame_pixmap,
                    rx,
                    ry,
                    rw,
                    rh,
                    5.0 * s,
                    Color::from_rgba8(241, 245, 249, 255),
                );
            }
            let label = format!("{}px", sz.round() as i32);
            draw_text_onto_pixmap(
                &mut frame_pixmap,
                &label,
                rect.left - ox,
                rect.top - oy,
                font_px,
                active,
                if active {
                    TextColor {
                        r: 51,
                        g: 112,
                        b: 255,
                        a: 255,
                    }
                } else {
                    TextColor {
                        r: 51,
                        g: 65,
                        b: 85,
                        a: 255,
                    }
                },
                None,
                Some((rect.width(), rect.height())),
            );
        }
        Some((pad, frame_pixmap))
    }

    #[cfg(test)]
    fn render_font_dropdown(&mut self) {
        let Some((menu_rect, _)) = self.font_dropdown_layout() else {
            return;
        };
        let Some((pad, pm)) = self.render_font_dropdown_to_pixmap() else {
            return;
        };
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let clip = ScreenRect::new(
            0,
            0,
            self.frame_pixmap.width() as i32,
            self.frame_pixmap.height() as i32,
        );
        alpha_blit_pixmap_rect(
            &pm,
            menu_rect.left - ox - pad,
            menu_rect.top - oy - pad,
            &mut self.frame_pixmap,
            clip,
        );
    }

    /// Renders Snipaste-style anti-aliased live cursor previews inside the active selection:
    /// - Mosaic: high-contrast dual-ring circle (semi-transparent dark outer + pure white inner)
    ///   matching the exact brush diameter.
    /// - Number badge: lightweight translucent placement circle matching the active badge diameter.
    #[cfg(test)]
    fn render_cursor_tool_preview(&mut self) {
        let Some(tool) = self.active_tool else {
            return;
        };
        let Some(sel) = self.selection else {
            return;
        };
        if !sel.contains(self.cursor_x, self.cursor_y) {
            return;
        }
        if self
            .toolbar_layout
            .as_ref()
            .is_some_and(|tb| tb.bar_rect.contains(self.cursor_x, self.cursor_y))
            || self
                .subbar_layout
                .as_ref()
                .is_some_and(|sb| sb.bar_rect.contains(self.cursor_x, self.cursor_y))
        {
            return;
        }

        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let cx = (self.cursor_x - ox) as f32;
        let cy = (self.cursor_y - oy) as f32;

        match tool {
            AnnotationTool::Mosaic
                if matches!(
                    self.mode,
                    InteractionMode::Ready | InteractionMode::DrawingAnnotation
                ) =>
            {
                let r = self.tool_sizes.mosaic_brush_radius(s).max(3.0);
                let mut pb = PathBuilder::new();
                pb.push_circle(cx, cy, r);
                if let Some(circle) = pb.finish() {
                    let mut outer_paint = Paint::default();
                    outer_paint.set_color(Color::from_rgba8(15, 23, 42, 200));
                    outer_paint.anti_alias = true;
                    let outer_stroke = Stroke {
                        width: (2.6 * s).max(2.2),
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &circle,
                        &outer_paint,
                        &outer_stroke,
                        Transform::identity(),
                        None,
                    );

                    let mut inner_paint = Paint::default();
                    inner_paint.set_color(Color::from_rgba8(255, 255, 255, 245));
                    inner_paint.anti_alias = true;
                    let inner_stroke = Stroke {
                        width: (1.25 * s).max(1.0),
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &circle,
                        &inner_paint,
                        &inner_stroke,
                        Transform::identity(),
                        None,
                    );
                }

                // Subtle center dot for precision when brush is wide.
                if r >= 12.0 * s {
                    let mut halo_pb = PathBuilder::new();
                    halo_pb.push_circle(cx, cy, (2.1 * s).max(2.0));
                    if let Some(p) = halo_pb.finish() {
                        let mut hp = Paint::default();
                        hp.set_color(Color::from_rgba8(15, 23, 42, 165));
                        hp.anti_alias = true;
                        self.frame_pixmap.fill_path(
                            &p,
                            &hp,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                    let mut dot_pb = PathBuilder::new();
                    dot_pb.push_circle(cx, cy, (1.15 * s).max(1.0));
                    if let Some(p) = dot_pb.finish() {
                        let mut dp = Paint::default();
                        dp.set_color(Color::from_rgba8(255, 255, 255, 235));
                        dp.anti_alias = true;
                        self.frame_pixmap.fill_path(
                            &p,
                            &dp,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
            AnnotationTool::Eraser
                if self.eraser_mode == EraserMode::Brush
                    && matches!(
                        self.mode,
                        InteractionMode::Ready | InteractionMode::DrawingAnnotation
                    ) =>
            {
                let r = self.tool_sizes.eraser_radius(s).max(3.0);
                let mut pb = PathBuilder::new();
                pb.push_circle(cx, cy, r);
                if let Some(circle) = pb.finish() {
                    let mut tint = Paint::default();
                    tint.set_color(Color::from_rgba8(255, 255, 255, 38));
                    tint.anti_alias = true;
                    self.frame_pixmap.fill_path(
                        &circle,
                        &tint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );

                    let mut outer_paint = Paint::default();
                    outer_paint.set_color(Color::from_rgba8(51, 65, 85, 200));
                    outer_paint.anti_alias = true;
                    let outer_stroke = Stroke {
                        width: (2.2 * s).max(1.8),
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &circle,
                        &outer_paint,
                        &outer_stroke,
                        Transform::identity(),
                        None,
                    );

                    let mut inner_paint = Paint::default();
                    inner_paint.set_color(Color::from_rgba8(255, 255, 255, 240));
                    inner_paint.anti_alias = true;
                    let inner_stroke = Stroke {
                        width: (1.15 * s).max(1.0),
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &circle,
                        &inner_paint,
                        &inner_stroke,
                        Transform::identity(),
                        None,
                    );
                }
            }
            AnnotationTool::Number
                if self.mode == InteractionMode::Ready && self.inline_text.is_none() =>
            {
                let (ax, ay) = self.screen_to_ann_point(self.cursor_x, self.cursor_y);
                if self.history.hit_test_badge(ax, ay).is_some() {
                    return;
                }
                let r = self.tool_sizes.badge_radius(s).max(6.0);
                let c = self.current_color();
                let mut pb = PathBuilder::new();
                pb.push_circle(cx, cy, r);
                if let Some(circle) = pb.finish() {
                    let mut fill_p = Paint::default();
                    fill_p.set_color(Color::from_rgba8(c.r, c.g, c.b, 56));
                    fill_p.anti_alias = true;
                    self.frame_pixmap.fill_path(
                        &circle,
                        &fill_p,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );

                    let mut outer_p = Paint::default();
                    outer_p.set_color(Color::from_rgba8(15, 23, 42, 165));
                    outer_p.anti_alias = true;
                    let outer_st = Stroke {
                        width: (2.2 * s).max(1.8),
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &circle,
                        &outer_p,
                        &outer_st,
                        Transform::identity(),
                        None,
                    );

                    let mut inner_p = Paint::default();
                    inner_p.set_color(Color::from_rgba8(255, 255, 255, 230));
                    inner_p.anti_alias = true;
                    let inner_st = Stroke {
                        width: (1.1 * s).max(1.0),
                        ..Stroke::default()
                    };
                    self.frame_pixmap.stroke_path(
                        &circle,
                        &inner_p,
                        &inner_st,
                        Transform::identity(),
                        None,
                    );
                }
            }
            _ => {}
        }
    }

    /// Renders the minimalist floating dark translucent numeric HUD capsule near the top-right
    /// of the cursor when adjusting tool size via mouse wheel, clamping inside active monitor bounds.
    #[cfg(test)]
    fn render_size_hud(&mut self) {
        let Some((label, until)) = self.size_hud.clone() else {
            return;
        };
        if Instant::now() >= until {
            self.clear_size_hud();
            return;
        }

        let mon = find_monitor_at(
            &self.capture.monitors,
            self.cursor_x,
            self.cursor_y,
            self.capture.virtual_bounds,
        );
        let s = mon.scale();
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let font_px = (12.0 * s).round() as i32;
        let (tw, th) = measure_text(&label, font_px, false, None);
        let pad_x = (10.0 * s).round() as i32;
        let pad_y = (5.0 * s).round() as i32;
        let w = tw + pad_x * 2;
        let h = th + pad_y * 2;
        let margin = (8.0 * s).round() as i32;

        // Avoid overlapping a large mosaic brush circle while staying close to the cursor.
        let extra_clearance = match self.active_tool {
            Some(AnnotationTool::Mosaic) => (self.tool_sizes.mosaic_brush_radius(s) * 0.72)
                .round()
                .min(54.0 * s) as i32,
            Some(AnnotationTool::Eraser) if self.eraser_mode == EraserMode::Brush => {
                (self.tool_sizes.eraser_radius(s) * 0.72)
                    .round()
                    .min(54.0 * s) as i32
            }
            _ => 0,
        };
        let off_x = (14.0 * s).round() as i32 + extra_clearance;
        let off_y = (14.0 * s).round() as i32 + extra_clearance;

        let left = if self.cursor_x + off_x + w <= mon.bounds.right - margin {
            self.cursor_x + off_x
        } else {
            (self.cursor_x - off_x - w).clamp(
                mon.bounds.left + margin,
                (mon.bounds.right - margin - w).max(mon.bounds.left + margin),
            )
        };
        let top = if self.cursor_y - off_y - h >= mon.bounds.top + margin {
            self.cursor_y - off_y - h
        } else {
            (self.cursor_y + off_y).clamp(
                mon.bounds.top + margin,
                (mon.bounds.bottom - margin - h).max(mon.bounds.top + margin),
            )
        };

        let lx = (left - ox) as f32;
        let ly = (top - oy) as f32;
        let radius = 6.0 * s;
        draw_floating_shadow(
            &mut self.frame_pixmap,
            lx,
            ly,
            w as f32,
            h as f32,
            radius,
            s,
        );
        fill_rounded_rect(
            &mut self.frame_pixmap,
            lx,
            ly,
            w as f32,
            h as f32,
            radius,
            Color::from_rgba8(15, 23, 42, 224),
        );
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            lx + 0.5,
            ly + 0.5,
            (w as f32 - 1.0).max(1.0),
            (h as f32 - 1.0).max(1.0),
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(255, 255, 255, 38),
        );
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            &label,
            left - ox,
            top - oy,
            font_px,
            false,
            TextColor::WHITE,
            None,
            Some((w, h)),
        );
    }

    #[cfg(test)]
    fn render_tooltip(&mut self, text: &str, anchor: ScreenRect, scale: f32) {
        let rect = self.compute_tooltip_rect(text, anchor, scale);
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let font_px = (11.5 * scale).round() as i32;
        let lx = (rect.left - ox) as f32;
        let ly = (rect.top - oy) as f32;
        let w = rect.width();
        let h = rect.height();
        let radius = 6.0 * scale;

        draw_floating_shadow(
            &mut self.frame_pixmap,
            lx,
            ly,
            w as f32,
            h as f32,
            radius,
            scale,
        );
        fill_rounded_rect(
            &mut self.frame_pixmap,
            lx,
            ly,
            w as f32,
            h as f32,
            radius,
            Color::from_rgba8(15, 23, 42, 232),
        );
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            lx + 0.5,
            ly + 0.5,
            (w as f32 - 1.0).max(1.0),
            (h as f32 - 1.0).max(1.0),
            radius,
            (1.0 * scale).max(1.0),
            Color::from_rgba8(255, 255, 255, 36),
        );
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            text,
            rect.left - ox,
            rect.top - oy,
            font_px,
            false,
            TextColor::WHITE,
            None,
            Some((w, h)),
        );
    }

    #[cfg(test)]
    fn render_magnifier(&mut self) {
        let mon = find_monitor_at(
            &self.capture.monitors,
            self.cursor_x,
            self.cursor_y,
            self.capture.virtual_bounds,
        );
        let s = mon.scale();
        let rect = compute_magnifier_rect(self.cursor_x, self.cursor_y, mon);
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let lx = (rect.left - ox) as f32;
        let ly = (rect.top - oy) as f32;
        let lw = rect.width() as f32;
        let lh = rect.height() as f32;
        let radius = 8.0 * s;

        draw_floating_shadow(&mut self.frame_pixmap, lx, ly, lw, lh, radius, s);
        fill_rounded_rect(
            &mut self.frame_pixmap,
            lx,
            ly,
            lw,
            lh,
            radius,
            Color::from_rgba8(15, 23, 42, 240),
        );

        // Zoomed 15 x 11 pixel grid
        let cols = 15i32;
        let rows = 11i32;
        let pad = (4.0 * s).round() as i32;
        let grid_w = (rect.width() - pad * 2).max(30);
        let grid_h = ((104.0 * s).round() as i32).min(rect.height() - pad * 2);
        let cell_w = grid_w as f32 / cols as f32;
        let cell_h = grid_h as f32 / rows as f32;
        let gx0 = (rect.left - ox + pad) as f32;
        let gy0 = (rect.top - oy + pad) as f32;

        let mut p = Paint {
            anti_alias: false,
            ..Paint::default()
        };
        for row in 0..rows {
            for col in 0..cols {
                let sx = self.cursor_x + (col - cols / 2);
                let sy = self.cursor_y + (row - rows / 2);
                let (r, g, b) = self.sample_desktop_rgb(sx, sy);
                p.set_color(Color::from_rgba8(r, g, b, 255));
                if let Some(cell) = tiny_skia::Rect::from_xywh(
                    gx0 + col as f32 * cell_w,
                    gy0 + row as f32 * cell_h,
                    cell_w + 0.5,
                    cell_h + 0.5,
                ) {
                    self.frame_pixmap
                        .fill_rect(cell, &p, Transform::identity(), None);
                }
            }
        }

        // Subtle 1px pixel gridlines + crisp inner grid frame
        let mut grid_line_p = Paint {
            anti_alias: false,
            ..Paint::default()
        };
        grid_line_p.set_color(Color::from_rgba8(15, 23, 42, 46));
        for col in 1..cols {
            let x_line = (gx0 + col as f32 * cell_w).round();
            if let Some(r) = tiny_skia::Rect::from_xywh(x_line, gy0, 1.0, grid_h as f32) {
                self.frame_pixmap
                    .fill_rect(r, &grid_line_p, Transform::identity(), None);
            }
        }
        for row in 1..rows {
            let y_line = (gy0 + row as f32 * cell_h).round();
            if let Some(r) = tiny_skia::Rect::from_xywh(gx0, y_line, grid_w as f32, 1.0) {
                self.frame_pixmap
                    .fill_rect(r, &grid_line_p, Transform::identity(), None);
            }
        }
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            gx0 + 0.5,
            gy0 + 0.5,
            (grid_w as f32 - 1.0).max(1.0),
            (grid_h as f32 - 1.0).max(1.0),
            2.0 * s,
            (1.0 * s).max(1.0),
            Color::from_rgba8(255, 255, 255, 52),
        );

        // Crosshair over center pixel
        let center_x = gx0 + (cols / 2) as f32 * cell_w;
        let center_y = gy0 + (rows / 2) as f32 * cell_h;
        let mut cross_p = Paint::default();
        cross_p.set_color(Color::from_rgba8(51, 112, 255, 220));
        if let Some(h_bar) =
            tiny_skia::Rect::from_xywh(gx0, center_y + cell_h * 0.5 - 0.5, grid_w as f32, 1.0)
        {
            self.frame_pixmap
                .fill_rect(h_bar, &cross_p, Transform::identity(), None);
        }
        if let Some(v_bar) =
            tiny_skia::Rect::from_xywh(center_x + cell_w * 0.5 - 0.5, gy0, 1.0, grid_h as f32)
        {
            self.frame_pixmap
                .fill_rect(v_bar, &cross_p, Transform::identity(), None);
        }
        if let Some(center_box) = build_rounded_rect_path(center_x, center_y, cell_w, cell_h, 0.0) {
            let mut cp = Paint::default();
            cp.set_color(Color::WHITE);
            let st = Stroke {
                width: (1.5 * s).max(1.2),
                ..Stroke::default()
            };
            self.frame_pixmap
                .stroke_path(&center_box, &cp, &st, Transform::identity(), None);
        }

        // Footer color value (HEX / RGB via Shift) + color swatch + shortcut hint
        let (cr, cg, cb) = self.sample_desktop_rgb(self.cursor_x, self.cursor_y);
        let color_str = if self.magnifier_rgb_mode {
            format!("rgb({cr}, {cg}, {cb})")
        } else {
            format!(
                "#{cr:02X}{cg:02X}{cb:02X}  ({}, {})",
                self.cursor_x, self.cursor_y
            )
        };
        let info_y = rect.top - oy + pad + grid_h + (5.0 * s).round() as i32;
        let font_px = (10.8 * s).round() as i32;

        // Color swatch square
        let sw_size = (10.0 * s).round();
        fill_rounded_rect(
            &mut self.frame_pixmap,
            (rect.left - ox + pad + 2) as f32,
            info_y as f32 + 2.0 * s,
            sw_size,
            sw_size,
            2.0 * s,
            Color::from_rgba8(cr, cg, cb, 255),
        );

        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            &color_str,
            rect.left - ox + pad + (16.0 * s).round() as i32,
            info_y,
            font_px,
            false,
            TextColor::WHITE,
            None,
            None,
        );
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            "Shift 切格式 · C 复制",
            rect.left - ox + pad + 2,
            info_y + (18.0 * s).round() as i32,
            (10.0 * s).round() as i32,
            false,
            TextColor {
                r: 148,
                g: 163,
                b: 184,
                a: 255,
            },
            None,
            None,
        );

        stroke_rounded_rect(
            &mut self.frame_pixmap,
            lx + 0.5,
            ly + 0.5,
            lw - 1.0,
            lh - 1.0,
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(71, 85, 105, 220),
        );
    }

    #[cfg(test)]
    fn render_toast(&mut self, msg: String) {
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let font_px = (12.5 * s).round() as i32;
        let (tw, th) = measure_text(&msg, font_px, false, None);
        let pad_x = (14.0 * s).round() as i32;
        let pad_y = (8.0 * s).round() as i32;
        let w = tw + pad_x * 2;
        let h = th + pad_y * 2;
        let cx = if let Some(sel) = self.selection
            && self.is_stitched_review()
        {
            sel.left + sel.width() / 2
        } else {
            mon.bounds.left + mon.bounds.width() / 2
        };
        let left = cx - w / 2;
        let top = if let Some(sel) = self.selection
            && self.is_stitched_review()
        {
            sel.top + (14.0 * s).round() as i32
        } else {
            mon.bounds.top + (28.0 * s).round() as i32
        };

        draw_floating_shadow(
            &mut self.frame_pixmap,
            (left - ox) as f32,
            (top - oy) as f32,
            w as f32,
            h as f32,
            8.0 * s,
            s,
        );
        fill_rounded_rect(
            &mut self.frame_pixmap,
            (left - ox) as f32,
            (top - oy) as f32,
            w as f32,
            h as f32,
            8.0 * s,
            Color::from_rgba8(15, 23, 42, 236),
        );
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            &msg,
            left - ox,
            top - oy,
            font_px,
            false,
            TextColor::WHITE,
            None,
            Some((w, h)),
        );
    }

    fn handle_left_button_up(&mut self, vx: i32, vy: i32) {
        self.cursor_x = vx;
        self.cursor_y = vy;
        match self.mode.clone() {
            InteractionMode::DraggingSelection { start_x, start_y } => {
                self.last_single_click_stamp = None;
                let dragged = ScreenRect::from_points(start_x, start_y, vx, vy)
                    .clamp_to(self.capture.virtual_bounds);
                // Small click (< 6px drag) locks the smart-snapped window rect!
                let final_sel = if dragged.width() < 6 && dragged.height() < 6 {
                    self.hover_snap_rect
                } else {
                    dragged
                };
                if final_sel.width() >= 4 && final_sel.height() >= 4 {
                    self.selection = Some(final_sel);
                    self.mode = InteractionMode::Ready;
                    self.recompute_bars();
                } else {
                    self.selection = None;
                    self.mode = InteractionMode::Hover;
                }
                self.request_redraw();
            }
            InteractionMode::MovingSelection { .. } | InteractionMode::ResizingSelection { .. } => {
                self.last_single_click_stamp = None;
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::DraggingAnnotation {
                before_snapshot, ..
            } => {
                self.last_single_click_stamp = None;
                let _ = self.history.commit_snapshot(before_snapshot);
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::DraggingAnnotationHandle {
                handle,
                before_snapshot,
                ..
            } => {
                self.last_single_click_stamp = None;
                let _ = self.history.commit_snapshot(before_snapshot);
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                let _ = handle;
                self.request_redraw();
            }
            InteractionMode::DraggingInlineText { .. } => {
                self.last_single_click_stamp = None;
                self.mode = InteractionMode::Ready;
                self.sync_ime_candidate_pos();
                self.request_redraw();
            }
            InteractionMode::SelectingInlineText => {
                self.last_single_click_stamp = None;
                self.mode = InteractionMode::Ready;
                self.sync_ime_candidate_pos();
            }
            InteractionMode::DraggingMosaicSlider => {
                self.last_single_click_stamp = None;
                self.mode = InteractionMode::Ready;
                self.request_redraw();
            }
            InteractionMode::ErasingObjects { before_snapshot } => {
                self.last_single_click_stamp = None;
                let _ = self.history.commit_snapshot(before_snapshot);
                self.hovered_eraser_index = None;
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::DrawingAnnotation => {
                if let Some(draft) = self.active_draft.take() {
                    self.draft_rev = self.draft_rev.wrapping_add(1);
                    let valid = match &draft {
                        Annotation::Shape { rect, .. } => rect.width() >= 4 && rect.height() >= 4,
                        Annotation::Arrow { start, end, .. } => {
                            let dx = end.0 - start.0;
                            let dy = end.1 - start.1;
                            dx * dx + dy * dy >= 36.0
                        }
                        Annotation::Pen { points, .. }
                        | Annotation::Mosaic { points, .. }
                        | Annotation::Eraser { points, .. } => !points.is_empty(),
                        _ => true,
                    };
                    if valid {
                        let is_vector =
                            !matches!(draft, Annotation::Mosaic { .. } | Annotation::Eraser { .. });
                        let is_single_click_stamp = matches!(
                            &draft,
                            Annotation::Mosaic { points, .. } | Annotation::Pen { points, .. }
                                if points.len() == 1
                        );
                        self.draft_mosaic_cache = None;
                        self.history.push(draft);
                        let pushed_idx = self.history.items().len().checked_sub(1);
                        if is_single_click_stamp {
                            self.last_single_click_stamp =
                                pushed_idx.map(|idx| (idx, vx, vy, Instant::now()));
                        } else {
                            self.last_single_click_stamp = None;
                        }
                        if is_vector {
                            self.selected_index = pushed_idx;
                            self.recompute_bars();
                        }
                    } else {
                        self.draft_mosaic_cache = None;
                        self.last_single_click_stamp = None;
                    }
                } else {
                    self.draft_mosaic_cache = None;
                    self.last_single_click_stamp = None;
                }
                self.mode = InteractionMode::Ready;
                self.request_redraw();
            }
            InteractionMode::Hover | InteractionMode::Ready => {}
        }
    }

    fn handle_capture_lost(&mut self) {
        self.last_single_click_stamp = None;
        match self.mode.clone() {
            InteractionMode::DraggingSelection { .. } => {
                if self
                    .selection
                    .is_some_and(|sel| sel.width() >= 4 && sel.height() >= 4)
                {
                    self.mode = InteractionMode::Ready;
                    self.recompute_bars();
                } else {
                    self.selection = None;
                    self.mode = InteractionMode::Hover;
                }
                self.request_redraw();
            }
            InteractionMode::DrawingAnnotation => {
                self.active_draft = None;
                self.draft_rev = self.draft_rev.wrapping_add(1);
                self.draft_mosaic_cache = None;
                self.mode = InteractionMode::Ready;
                self.request_redraw();
            }
            InteractionMode::MovingSelection { .. } | InteractionMode::ResizingSelection { .. } => {
                self.last_single_click_stamp = None;
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::DraggingAnnotation {
                before_snapshot, ..
            } => {
                self.last_single_click_stamp = None;
                let _ = self.history.commit_snapshot(before_snapshot);
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::DraggingAnnotationHandle {
                handle,
                before_snapshot,
                ..
            } => {
                self.last_single_click_stamp = None;
                let _ = self.history.commit_snapshot(before_snapshot);
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                let _ = handle;
                self.request_redraw();
            }
            InteractionMode::DraggingInlineText { .. }
            | InteractionMode::SelectingInlineText
            | InteractionMode::DraggingMosaicSlider => {
                self.last_single_click_stamp = None;
                self.mode = InteractionMode::Ready;
                self.request_redraw();
            }
            InteractionMode::ErasingObjects { before_snapshot } => {
                self.last_single_click_stamp = None;
                let _ = self.history.commit_snapshot(before_snapshot);
                self.hovered_eraser_index = None;
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::Hover | InteractionMode::Ready => {}
        }
    }

    fn update_cursor_shape(&self) {
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let cur_id = if let Some((menu_rect, items)) = self.font_dropdown_layout()
            && menu_rect.contains(self.cursor_x, self.cursor_y)
        {
            if items
                .iter()
                .any(|(_, r)| r.contains(self.cursor_x, self.cursor_y))
            {
                IDC_HAND
            } else {
                IDC_ARROW
            }
        } else if let Some(tb) = &self.toolbar_layout
            && tb.bar_rect.contains(self.cursor_x, self.cursor_y)
        {
            if tb.hit_test(self.cursor_x, self.cursor_y).is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            }
        } else if let Some(sb) = &self.subbar_layout
            && sb.bar_rect.contains(self.cursor_x, self.cursor_y)
        {
            if sb.hit_test(self.cursor_x, self.cursor_y).is_some()
                || sb.hit_test_slider(self.cursor_x, self.cursor_y)
                || (self.subbar_tool() == Some(AnnotationTool::Text)
                    && sb
                        .value_rect
                        .is_some_and(|vr| vr.contains(self.cursor_x, self.cursor_y)))
            {
                IDC_HAND
            } else {
                IDC_ARROW
            }
        } else if matches!(self.mode, InteractionMode::DraggingInlineText { .. })
            || self
                .inline_text
                .as_ref()
                .is_some_and(|ed| ed.hit_drag_border(self.cursor_x, self.cursor_y, s))
        {
            IDC_SIZEALL
        } else if matches!(self.mode, InteractionMode::SelectingInlineText)
            || self
                .inline_text
                .as_ref()
                .is_some_and(|ed| ed.hit_interior(self.cursor_x, self.cursor_y))
        {
            IDC_IBEAM
        } else if let Some(sel) = self.selection {
            let hit_r = (7.0 * s).round() as i32;
            let (ax, ay) = self.screen_to_ann_point(self.cursor_x, self.cursor_y);
            let ann_scale = self.ann_scale_factor();
            let handle_r = 7.5 * s * ann_scale;
            let ann_tol = 6.5 * s * ann_scale;
            let selected_handle = self
                .selected_index
                .and_then(|i| self.history.items().get(i))
                .filter(|ann| self.active_tool.is_none() || self.active_tool == Some(ann.tool()))
                .and_then(|ann| {
                    hit_test_annotation_handle_with_clip(
                        ann,
                        ax,
                        ay,
                        handle_r,
                        self.annotation_clip_rect(),
                    )
                });

            if let Some(h) = selected_handle {
                match h {
                    AnnotationHandle::ArrowStart | AnnotationHandle::ArrowEnd => IDC_HAND,
                    AnnotationHandle::Rect(rh) | AnnotationHandle::TextCorner(rh) => match rh {
                        ResizeHandle::NorthWest | ResizeHandle::SouthEast => IDC_SIZENWSE,
                        ResizeHandle::NorthEast | ResizeHandle::SouthWest => IDC_SIZENESW,
                        ResizeHandle::North | ResizeHandle::South => IDC_SIZENS,
                        ResizeHandle::East | ResizeHandle::West => IDC_SIZEWE,
                    },
                }
            } else if !self.is_stitched_review()
                && let Some(h) = hit_test_resize_handle(sel, self.cursor_x, self.cursor_y, hit_r)
            {
                match h {
                    ResizeHandle::NorthWest | ResizeHandle::SouthEast => IDC_SIZENWSE,
                    ResizeHandle::NorthEast | ResizeHandle::SouthWest => IDC_SIZENESW,
                    ResizeHandle::North | ResizeHandle::South => IDC_SIZENS,
                    ResizeHandle::East | ResizeHandle::West => IDC_SIZEWE,
                }
            } else if sel.contains(self.cursor_x, self.cursor_y) {
                let is_pixel_tool = matches!(
                    self.active_tool,
                    Some(AnnotationTool::Mosaic | AnnotationTool::Eraser)
                );
                let over_existing = !is_pixel_tool
                    && hit_test_annotation(
                        self.history.items(),
                        ax,
                        ay,
                        ann_tol,
                        self.active_tool,
                        self.annotation_clip_rect(),
                    )
                    .is_some();
                if over_existing {
                    IDC_SIZEALL
                } else {
                    match self.active_tool {
                        None => {
                            if self.is_stitched_review() {
                                IDC_ARROW
                            } else {
                                IDC_SIZEALL
                            }
                        }
                        Some(AnnotationTool::Text) => IDC_IBEAM,
                        Some(AnnotationTool::Eraser) if self.eraser_mode == EraserMode::Object => {
                            IDC_HAND
                        }
                        Some(_) => IDC_CROSS,
                    }
                }
            } else {
                IDC_ARROW
            }
        } else {
            IDC_CROSS
        };

        // SAFETY: Loads standard system cursor and applies it for the current hit location.
        unsafe {
            let hcur: HCURSOR = LoadCursorW(std::ptr::null_mut(), cur_id);
            if !hcur.is_null() {
                SetCursor(hcur);
            }
        }
    }
}

fn is_key_down(vk: i32) -> bool {
    // SAFETY: Queries current key state synchronously on the UI thread.
    (unsafe { GetKeyState(vk) } as u16 & 0x8000) != 0
}

fn client_to_virtual(state: &OverlayState, lparam: LPARAM) -> (i32, i32) {
    let lx = (lparam & 0xFFFF) as i16 as i32;
    let ly = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    (
        lx + state.capture.virtual_bounds.left,
        ly + state.capture.virtual_bounds.top,
    )
}

/// Absorbs any backlogged `WM_MOUSEMOVE` messages queued for `hwnd` and returns the latest
/// packed `(x, y)` `LPARAM` so high-polling mice never cause frame drops or input lag.
fn coalesce_wm_mousemove_lparam(hwnd: HWND, initial_lparam: LPARAM) -> LPARAM {
    let mut latest = initial_lparam;
    let mut queued: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: Removes only queued `WM_MOUSEMOVE` messages belonging to our overlay HWND on this thread.
    for _ in 0..128 {
        if unsafe { PeekMessageW(&mut queued, hwnd, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE) } != 0 {
            latest = queued.lParam;
        } else {
            break;
        }
    }
    latest
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        overlay_wnd_proc_inner(hwnd, msg, wparam, lparam)
    }));
    match res {
        Ok(ret) => {
            if msg != WM_DESTROY && !OVERLAY_WND_PROC_ACTIVE.with(|active| active.get()) {
                let should_destroy = {
                    let state_ptr =
                        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState };
                    if !state_ptr.is_null() {
                        // SAFETY: `_reentrancy_guard` has dropped and `OVERLAY_WND_PROC_ACTIVE` is false,
                        // so no `&mut OverlayState` borrow is live. Clear `pending_destroy` before calling
                        // `DestroyWindow` so nested teardown messages (`WM_WINDOWPOSCHANGING`, etc.) do
                        // not invoke `DestroyWindow` recursively.
                        unsafe {
                            let flag = (*state_ptr).pending_destroy;
                            (*state_ptr).pending_destroy = false;
                            flag
                        }
                    } else {
                        false
                    }
                };
                if should_destroy {
                    unsafe {
                        if GetCapture() == hwnd {
                            ReleaseCapture();
                        }
                        DestroyWindow(hwnd);
                    }
                }
            }
            ret
        }
        Err(payload) => {
            let reason = super::panic_payload_to_string(&*payload);
            tracing::error!(msg, %reason, "panic caught in screenshot overlay_wnd_proc");
            let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState };
            if !state_ptr.is_null() {
                // SAFETY: `overlay_wnd_proc_inner` unwound; `state_ptr` remains owned by `run_overlay_state_loop`.
                unsafe {
                    let state = &mut *state_ptr;
                    let _ = state.inline_text.take();
                    state.release_gpu_resources();
                    if state.outcome.is_none() {
                        state.outcome = Some(OverlayOutcome::Cancelled);
                    }
                    state.hwnd = std::ptr::null_mut();
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            if msg != WM_DESTROY {
                unsafe {
                    KillTimer(hwnd, TIMER_TOAST_CLEAR);
                    KillTimer(hwnd, TIMER_SIZE_HUD_CLEAR);
                    KillTimer(hwnd, TIMER_CARET_BLINK);
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    DestroyWindow(hwnd);
                    PostQuitMessage(0);
                }
            }
            0
        }
    }
}

thread_local! {
    static OVERLAY_WND_PROC_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct WndProcReentrancyGuard;

impl WndProcReentrancyGuard {
    fn enter() -> Option<Self> {
        OVERLAY_WND_PROC_ACTIVE.with(|active| {
            if active.get() {
                None
            } else {
                active.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for WndProcReentrancyGuard {
    fn drop(&mut self) {
        OVERLAY_WND_PROC_ACTIVE.with(|active| active.set(false));
    }
}

unsafe fn overlay_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Always suppress default system gray composition popup without touching `OverlayState`.
    if msg == WM_IME_SETCONTEXT {
        let masked = lparam & !(ISC_SHOWUICOMPOSITIONWINDOW as isize);
        return unsafe { DefWindowProcW(hwnd, msg, wparam, masked) };
    }
    // Guard against synchronous reentrancy from `ImmAssociateContextEx` / `ImmNotifyIME`
    // so we never construct an aliasing `&mut OverlayState`.
    let Some(_reentrancy_guard) = WndProcReentrancyGuard::enter() else {
        return if msg == WM_DESTROY {
            // SAFETY: External synchronous destroy during reentrancy; never alias `&mut OverlayState`,
            // while still clearing userdata and posting `WM_QUIT` so `GetMessageW` cannot hang.
            unsafe {
                KillTimer(hwnd, TIMER_TOAST_CLEAR);
                KillTimer(hwnd, TIMER_SIZE_HUD_CLEAR);
                KillTimer(hwnd, TIMER_CARET_BLINK);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            0
        } else if matches!(
            msg,
            WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION | WM_IME_CHAR
        ) {
            0
        } else {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        };
    };
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };
    if state.outcome.is_some() && msg != WM_DESTROY {
        return 0;
    }

    match msg {
        WM_CLOSE => {
            state.finish_with(OverlayOutcome::Cancelled);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            state.update_cursor_shape();
            1
        }
        WM_IME_STARTCOMPOSITION => {
            if state.inline_text.is_some() {
                state.sync_ime_candidate_pos();
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_IME_COMPOSITION => {
            if state.inline_text.is_some() {
                state.handle_ime_composition(lparam as u32);
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_IME_ENDCOMPOSITION => {
            if state.inline_text.is_some() {
                let had_preedit = state
                    .inline_text
                    .as_ref()
                    .is_some_and(|ed| ed.draft.ime_preedit().is_some());
                if let Some(ed) = &mut state.inline_text {
                    ed.draft.set_ime_preedit(None);
                }
                if had_preedit {
                    state.refresh_inline_text_after_edit(true);
                }
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_IME_CHAR => {
            if state.inline_text.is_some() {
                // Result text is already consumed via `WM_IME_COMPOSITION` (`GCS_RESULTSTR`).
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_CHAR => {
            if state.inline_text.is_some() {
                let ctrl_no_altgr =
                    is_key_down(VK_CONTROL as i32) && !is_key_down(VK_MENU as i32);
                let _ = state.handle_inline_text_char(wparam as u16, ctrl_no_altgr);
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_TIMER => {
            if wparam == TIMER_TOAST_CLEAR {
                unsafe {
                    KillTimer(hwnd, TIMER_TOAST_CLEAR);
                }
                state.toast_message = None;
                state.request_redraw();
            } else if wparam == TIMER_SIZE_HUD_CLEAR {
                state.clear_size_hud();
                state.request_redraw();
            } else if wparam == TIMER_CARET_BLINK {
                let toggled = if let Some(ed) = &mut state.inline_text {
                    ed.caret_visible = !ed.caret_visible;
                    true
                } else {
                    false
                };
                if toggled {
                    state.request_redraw();
                } else {
                    state.stop_caret_blink();
                }
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_null() {
                unsafe {
                    EndPaint(hwnd, &ps);
                }
            }
            state.dirty = true;
            state.render_gpu_if_needed();
            0
        }
        WM_MOUSEMOVE => {
            let recording_freehand = state.mode == InteractionMode::DrawingAnnotation
                && matches!(
                    state.active_draft,
                    Some(
                        Annotation::Pen { .. }
                            | Annotation::Mosaic { .. }
                            | Annotation::Eraser { .. }
                    )
                );
            let latest_lparam = if recording_freehand {
                lparam
            } else {
                coalesce_wm_mousemove_lparam(hwnd, lparam)
            };
            let (vx, vy) = client_to_virtual(state, latest_lparam);
            let moved = vx != state.cursor_x || vy != state.cursor_y;
            state.cursor_x = vx;
            state.cursor_y = vy;

            match state.mode.clone() {
                InteractionMode::Hover => {
                    let prev_snap = state.hover_snap_rect;
                    let snap = pick_snap_rect(
                        &state.capture.window_rects,
                        &state.capture.monitors,
                        vx,
                        vy,
                        state.capture.virtual_bounds,
                    );
                    state.hover_snap_rect = snap;
                    if moved || snap != prev_snap {
                        state.request_redraw();
                    }
                }
                InteractionMode::DraggingSelection { start_x, start_y } => {
                    let prev_sel = state.selection;
                    let r = ScreenRect::from_points(start_x, start_y, vx, vy)
                        .clamp_to(state.capture.virtual_bounds);
                    state.selection = Some(r);
                    if moved || state.selection != prev_sel {
                        state.request_redraw();
                    }
                }
                InteractionMode::MovingSelection { last_x, last_y } => {
                    if let Some(sel) = state.selection {
                        let moved_sel = sel.move_clamped(
                            vx - last_x,
                            vy - last_y,
                            state.capture.virtual_bounds,
                        );
                        state.selection = Some(moved_sel);
                        state.mode = InteractionMode::MovingSelection {
                            last_x: vx,
                            last_y: vy,
                        };
                        state.recompute_bars();
                        if moved_sel != sel || moved {
                            state.request_redraw();
                        }
                    }
                }
                InteractionMode::ResizingSelection { handle, orig_rect } => {
                    let prev_sel = state.selection;
                    let resized = resize_rect_with_handle(
                        orig_rect,
                        handle,
                        vx,
                        vy,
                        state.capture.virtual_bounds,
                        12,
                    );
                    state.selection = Some(resized);
                    state.recompute_bars();
                    if moved || state.selection != prev_sel {
                        state.request_redraw();
                    }
                }
                InteractionMode::DraggingMosaicSlider => {
                    if let Some(ratio) = state
                        .subbar_layout
                        .as_ref()
                        .and_then(|sb| sb.slider_ratio_for_x(vx))
                    {
                        state.tool_sizes.set_mosaic_strength_from_ratio(ratio);
                        state.request_redraw();
                    }
                }
                InteractionMode::ErasingObjects { .. } => {
                    let s = state.active_monitor_for_selection().scale();
                    let ann_tol = 7.0 * s * state.ann_scale_factor();
                    let (ax, ay) = state.screen_to_ann_point(vx, vy);
                    let clip = state.annotation_clip_rect();
                    if let Some(hit_idx) =
                        hit_test_annotation_for_eraser(state.history.items(), ax, ay, ann_tol, clip)
                        && state.history.remove_at_unrecorded(hit_idx).is_some()
                    {
                        state.hovered_eraser_index = None;
                        state.request_redraw();
                    }
                }
                InteractionMode::DrawingAnnotation => {
                    let (ax, ay) = state.screen_to_ann_point(vx, vy);
                    let anchor_x = state.rect_anchor_ann.0;
                    let anchor_y = state.rect_anchor_ann.1;
                    let shift = is_key_down(VK_SHIFT as i32);
                    let mut is_pixel_brush = false;
                    let mut pixel_pushed = false;
                    if let Some(draft) = &mut state.active_draft {
                        match draft {
                            Annotation::Shape { rect, .. } => {
                                let (mut ex, mut ey) = (ax, ay);
                                if shift {
                                    let dx = ex - anchor_x;
                                    let dy = ey - anchor_y;
                                    let side = dx.abs().max(dy.abs());
                                    ex = anchor_x + if dx >= 0.0 { side } else { -side };
                                    ey = anchor_y + if dy >= 0.0 { side } else { -side };
                                }
                                *rect = ScreenRect::from_points(
                                    anchor_x.round() as i32,
                                    anchor_y.round() as i32,
                                    ex.round() as i32,
                                    ey.round() as i32,
                                );
                            }
                            Annotation::Arrow { start, end, .. } => {
                                *end = if shift {
                                    snap_arrow_angle_15(*start, (ax, ay))
                                } else {
                                    (ax, ay)
                                };
                            }
                            Annotation::Pen { points, .. } => {
                                let should_push = points
                                    .last()
                                    .map(|&(px, py)| {
                                        let dx = ax - px;
                                        let dy = ay - py;
                                        dx * dx + dy * dy >= 4.0
                                    })
                                    .unwrap_or(true);
                                if should_push {
                                    points.push((ax, ay));
                                }
                            }
                            Annotation::Mosaic { points, .. }
                            | Annotation::Eraser { points, .. } => {
                                is_pixel_brush = true;
                                let should_push = points
                                    .last()
                                    .map(|&(px, py)| {
                                        let dx = ax - px;
                                        let dy = ay - py;
                                        dx * dx + dy * dy >= 6.25
                                    })
                                    .unwrap_or(true);
                                if should_push {
                                    points.push((ax, ay));
                                    pixel_pushed = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    if is_pixel_brush {
                        if pixel_pushed {
                            state.draft_rev = state.draft_rev.wrapping_add(1);
                            if let Some(sel) = state.selection {
                                let _ = state.advance_draft_mosaic_cache(sel);
                            }
                            state.request_redraw();
                        } else if moved {
                            state.request_redraw();
                        }
                    } else {
                        state.draft_rev = state.draft_rev.wrapping_add(1);
                        state.request_redraw();
                    }
                }
                InteractionMode::DraggingAnnotation {
                    index,
                    start_ann,
                    orig,
                    ..
                } => {
                    let (ax, ay) = state.screen_to_ann_point(vx, vy);
                    let clip = state.annotation_clip_rect();
                    let mut next = orig;
                    next.translate_clamped(ax - start_ann.0, ay - start_ann.1, clip);
                    if state.history.set_item_unrecorded(index, next) {
                        state.request_redraw();
                    }
                }
                InteractionMode::DraggingAnnotationHandle {
                    index,
                    handle,
                    orig,
                    ..
                } => {
                    let (ax, ay) = state.screen_to_ann_point(vx, vy);
                    let shift = is_key_down(VK_SHIFT as i32);
                    let clip = state
                        .annotation_clip_rect()
                        .unwrap_or(state.capture.virtual_bounds);
                    let mut next = orig;
                    let mut resized_text_hud = false;
                    match (&mut next, handle) {
                        (Annotation::Arrow { start, end, .. }, AnnotationHandle::ArrowStart) => {
                            let target = (
                                ax.clamp(clip.left as f32, clip.right.max(clip.left) as f32),
                                ay.clamp(clip.top as f32, clip.bottom.max(clip.top) as f32),
                            );
                            *start = if shift {
                                snap_arrow_angle_15(*end, target)
                            } else {
                                target
                            };
                        }
                        (Annotation::Arrow { start, end, .. }, AnnotationHandle::ArrowEnd) => {
                            let target = (
                                ax.clamp(clip.left as f32, clip.right.max(clip.left) as f32),
                                ay.clamp(clip.top as f32, clip.bottom.max(clip.top) as f32),
                            );
                            *end = if shift {
                                snap_arrow_angle_15(*start, target)
                            } else {
                                target
                            };
                        }
                        (Annotation::Shape { rect, .. }, AnnotationHandle::Rect(rh)) => {
                            *rect = resize_rect_annotation_with_handle(
                                *rect,
                                rh,
                                ax.round() as i32,
                                ay.round() as i32,
                                clip,
                                6,
                                shift,
                            );
                        }
                        (
                            Annotation::Text {
                                origin,
                                content,
                                font_size,
                                bold,
                                italic,
                                ..
                            },
                            AnnotationHandle::TextCorner(corner),
                        ) => {
                            let unit = (state.active_monitor_for_selection().scale()
                                * state.ann_scale_factor())
                            .max(0.25);
                            let (next_origin, next_fs, next_dp) = scale_text_annotation_with_corner(
                                *origin,
                                content,
                                *font_size,
                                *bold,
                                *italic,
                                corner,
                                (ax, ay),
                                unit,
                                Some(clip),
                            );
                            *origin = next_origin;
                            *font_size = next_fs;
                            state.tool_sizes.font_size_dp = next_dp;
                            state.show_size_hud(
                                state
                                    .tool_sizes
                                    .hud_label(AnnotationTool::Text, state.pen_kind),
                            );
                            resized_text_hud = true;
                        }
                        _ => {}
                    }
                    if state.history.set_item_unrecorded(index, next) {
                        let _ = resized_text_hud;
                        state.request_redraw();
                    }
                }
                InteractionMode::DraggingInlineText { offset_x, offset_y } => {
                    let mon = state.active_monitor_for_selection();
                    let s = mon.scale();
                    let sel = state.selection;
                    let max_wrap_cap = state.max_inline_text_wrap_cap();
                    if let Some(ed) = &mut state.inline_text {
                        ed.anchor_x = vx - offset_x;
                        ed.anchor_y = vy - offset_y;
                        ed.relayout(sel, max_wrap_cap, s);
                        ed.anchor_x = ed.origin_x;
                        ed.anchor_y = ed.origin_y;
                    }
                    state.update_inline_editor_ann_origin();
                    state.sync_ime_candidate_pos();
                    state.request_redraw();
                }
                InteractionMode::SelectingInlineText => {
                    if let Some(ed) = &mut state.inline_text {
                        let byte_idx = ed.point_to_byte(vx, vy);
                        ed.draft.set_caret(byte_idx, true);
                        ed.visual_caret = ed.draft.display_text_with_preedit().2;
                    }
                    state.refresh_inline_text_after_edit(false);
                }
                InteractionMode::Ready => {
                    let mon = state.active_monitor_for_selection();
                    let s = mon.scale();
                    let next_tb = state
                        .toolbar_layout
                        .as_ref()
                        .and_then(|tb| tb.hit_test(vx, vy));
                    let next_sb = state
                        .subbar_layout
                        .as_ref()
                        .and_then(|sb| sb.hit_test(vx, vy));
                    let next_slider = state
                        .subbar_layout
                        .as_ref()
                        .is_some_and(|sb| sb.hit_test_slider(vx, vy));
                    let next_font_trigger = state.subbar_tool() == Some(AnnotationTool::Text)
                        && state
                            .subbar_layout
                            .as_ref()
                            .and_then(|sb| sb.value_rect)
                            .is_some_and(|vr| vr.contains(vx, vy));
                    let next_font_preset = state.font_dropdown_layout().and_then(|(_, items)| {
                        items
                            .iter()
                            .enumerate()
                            .find(|(_, (_, r))| r.contains(vx, vy))
                            .map(|(idx, _)| idx)
                    });
                    let hover_changed = next_tb != state.hovered_action
                        || next_sb != state.hovered_subbar
                        || next_slider != state.hovered_slider
                        || next_font_trigger != state.hovered_font_trigger
                        || next_font_preset != state.hovered_font_preset;
                    if hover_changed {
                        state.hovered_action = next_tb;
                        state.hovered_subbar = next_sb;
                        state.hovered_slider = next_slider;
                        state.hovered_font_trigger = next_font_trigger;
                        state.hovered_font_preset = next_font_preset;
                    }

                    // Inline editor hover feedback (6px 4-side drag ring).
                    let next_border = state
                        .inline_text
                        .as_ref()
                        .is_some_and(|ed| ed.hit_drag_border(vx, vy, s));
                    let inline_hover_changed = next_border != state.hovered_inline_border;
                    if inline_hover_changed {
                        state.hovered_inline_border = next_border;
                    }

                    // Target highlight when hovering items with Object Eraser.
                    let next_hover_eraser = if state.active_tool == Some(AnnotationTool::Eraser)
                        && state.eraser_mode == EraserMode::Object
                        && next_tb.is_none()
                        && next_sb.is_none()
                        && !next_slider
                        && state.selection.is_some_and(|sel| sel.contains(vx, vy))
                    {
                        let ann_tol = 7.0 * s * state.ann_scale_factor();
                        let (ax, ay) = state.screen_to_ann_point(vx, vy);
                        hit_test_annotation_for_eraser(
                            state.history.items(),
                            ax,
                            ay,
                            ann_tol,
                            state.annotation_clip_rect(),
                        )
                    } else {
                        None
                    };
                    let eraser_hover_changed = next_hover_eraser != state.hovered_eraser_index;
                    if eraser_hover_changed {
                        state.hovered_eraser_index = next_hover_eraser;
                    }

                    // Faint hover border discovery hint on existing `Annotation::Text` in non-eraser modes.
                    let next_hover_text = if state.inline_text.is_none()
                        && state.active_tool != Some(AnnotationTool::Eraser)
                        && next_tb.is_none()
                        && next_sb.is_none()
                        && !next_slider
                        && state.selection.is_some_and(|sel| sel.contains(vx, vy))
                    {
                        let ann_tol = 6.5 * s * state.ann_scale_factor();
                        let (ax, ay) = state.screen_to_ann_point(vx, vy);
                        hit_test_annotation(
                            state.history.items(),
                            ax,
                            ay,
                            ann_tol,
                            Some(AnnotationTool::Text),
                            state.annotation_clip_rect(),
                        )
                    } else {
                        None
                    };
                    let text_hover_changed = next_hover_text != state.hovered_text_index;
                    if text_hover_changed {
                        state.hovered_text_index = next_hover_text;
                    }

                    let needs_cursor_preview = moved
                        && (matches!(
                            state.active_tool,
                            Some(AnnotationTool::Mosaic | AnnotationTool::Number)
                        ) || (state.active_tool == Some(AnnotationTool::Eraser)
                            && state.eraser_mode == EraserMode::Brush)
                            || state.size_hud.is_some());

                    if hover_changed
                        || inline_hover_changed
                        || text_hover_changed
                        || eraser_hover_changed
                        || needs_cursor_preview
                    {
                        state.request_redraw();
                    }
                }
            }
            state.update_cursor_shape();
            0
        }
        WM_LBUTTONDOWN => {
            let (vx, vy) = client_to_virtual(state, lparam);
            state.cursor_x = vx;
            state.cursor_y = vy;
            state.last_single_click_stamp = None;

            // Check font dropdown, floating toolbar, and sub-bar (including blank-area block).
            if state.handle_left_button_down_ui_hit(vx, vy) {
                return 0;
            }

            // While inline text is open: check symmetric 6px outer drag border first, then interior hit.
            if let Some(ed) = &state.inline_text {
                let mon = state.active_monitor_for_selection();
                let s = mon.scale();
                if ed.hit_drag_border(vx, vy, s) {
                    state.mode = InteractionMode::DraggingInlineText {
                        offset_x: vx - ed.origin_x,
                        offset_y: vy - ed.origin_y,
                    };
                    unsafe {
                        SetCapture(hwnd);
                    }
                    return 0;
                }
                if ed.hit_interior(vx, vy) {
                    let had_preedit = ed.draft.ime_preedit().is_some();
                    if had_preedit {
                        state.cancel_ime_composition();
                    }
                    let shift = is_key_down(VK_SHIFT as i32);
                    let max_wrap_cap = state.max_inline_text_wrap_cap();
                    let sel = state.selection;
                    if let Some(ed_mut) = &mut state.inline_text {
                        if had_preedit {
                            ed_mut.draft.set_ime_preedit(None);
                            ed_mut.relayout(sel, max_wrap_cap, s);
                        }
                        let byte_idx = ed_mut.point_to_byte(vx, vy);
                        ed_mut.draft.set_caret(byte_idx, shift);
                        ed_mut.visual_caret = ed_mut.draft.display_text_with_preedit().2;
                    }
                    state.mode = InteractionMode::SelectingInlineText;
                    state.refresh_inline_text_after_edit(false);
                    unsafe {
                        SetCapture(hwnd);
                    }
                    return 0;
                }
                state.commit_inline_text();
                if state.active_tool != Some(AnnotationTool::Text) {
                    return 0;
                }
            }

            match state.mode {
                InteractionMode::Hover => {
                    state.mode = InteractionMode::DraggingSelection {
                        start_x: vx,
                        start_y: vy,
                    };
                    state.selection = Some(ScreenRect::new(vx, vy, vx, vy));
                    unsafe {
                        SetCapture(hwnd);
                    }
                    state.request_redraw();
                }
                InteractionMode::Ready => {
                    if let Some(sel) = state.selection {
                        let mon = state.active_monitor_for_selection();
                        let s_mon = mon.scale();
                        let ann_scale = state.ann_scale_factor();
                        let (ax, ay) = state.screen_to_ann_point(vx, vy);
                        let handle_r = 7.5 * s_mon * ann_scale;
                        let ann_tol = 6.5 * s_mon * ann_scale;

                        // 1. Selected annotation handle takes highest priority (never spawns a duplicate).
                        if let Some(sel_idx) = state.selected_index
                            && let Some(orig) = state.history.items().get(sel_idx).cloned()
                            && (state.active_tool.is_none()
                                || state.active_tool == Some(orig.tool()))
                            && let Some(handle) = hit_test_annotation_handle_with_clip(
                                &orig,
                                ax,
                                ay,
                                handle_r,
                                state.annotation_clip_rect(),
                            )
                        {
                            state.mode = InteractionMode::DraggingAnnotationHandle {
                                index: sel_idx,
                                handle,
                                orig,
                                before_snapshot: state.history.snapshot(),
                            };
                            unsafe {
                                SetCapture(hwnd);
                            }
                            return 0;
                        }

                        // 2. Selection box 8-direction resize handles (desktop capture mode only).
                        let hit_r = (7.0 * s_mon).round() as i32;
                        if !state.is_stitched_review()
                            && let Some(handle) = hit_test_resize_handle(sel, vx, vy, hit_r)
                        {
                            state.mode = InteractionMode::ResizingSelection {
                                handle,
                                orig_rect: sel,
                            };
                            unsafe {
                                SetCapture(hwnd);
                            }
                            return 0;
                        }

                        if sel.contains(vx, vy) {
                            let is_pixel_tool = matches!(
                                state.active_tool,
                                Some(AnnotationTool::Mosaic | AnnotationTool::Eraser)
                            );
                            // 3. Existing annotation body hit (same tool when a vector tool is active, or any vector tool when idle).
                            if !is_pixel_tool
                                && let Some(hit_idx) = hit_test_annotation(
                                    state.history.items(),
                                    ax,
                                    ay,
                                    ann_tol,
                                    state.active_tool,
                                    state.annotation_clip_rect(),
                                )
                            {
                                state.select_annotation(hit_idx);
                                if let Some(orig) = state.history.items().get(hit_idx).cloned() {
                                    if let Some(handle) = hit_test_annotation_handle_with_clip(
                                        &orig,
                                        ax,
                                        ay,
                                        handle_r,
                                        state.annotation_clip_rect(),
                                    ) {
                                        state.mode = InteractionMode::DraggingAnnotationHandle {
                                            index: hit_idx,
                                            handle,
                                            orig,
                                            before_snapshot: state.history.snapshot(),
                                        };
                                    } else {
                                        state.mode = InteractionMode::DraggingAnnotation {
                                            index: hit_idx,
                                            start_ann: (ax, ay),
                                            orig,
                                            before_snapshot: state.history.snapshot(),
                                        };
                                    }
                                    unsafe {
                                        SetCapture(hwnd);
                                    }
                                }
                                state.request_redraw();
                                return 0;
                            }

                            // 4. Blank click inside selection: create new annotation, erase, or move selection.
                            if let Some(tool) = state.active_tool {
                                state.clear_selection();
                                let s = s_mon * ann_scale;
                                let color = state.current_color();
                                match tool {
                                    AnnotationTool::Shape => {
                                        state.rect_anchor_ann = (ax, ay);
                                        let ix = ax.round() as i32;
                                        let iy = ay.round() as i32;
                                        state.active_draft = Some(Annotation::Shape {
                                            kind: state.shape_kind,
                                            style: state.shape_style,
                                            rect: ScreenRect::new(ix, iy, ix, iy),
                                            color,
                                            stroke_width: state.tool_sizes.stroke_width(s),
                                        });
                                        state.draft_rev = state.draft_rev.wrapping_add(1);
                                        state.mode = InteractionMode::DrawingAnnotation;
                                        unsafe {
                                            SetCapture(hwnd);
                                        }
                                    }
                                    AnnotationTool::Arrow => {
                                        state.active_draft = Some(Annotation::Arrow {
                                            start: (ax, ay),
                                            end: (ax, ay),
                                            color,
                                            stroke_width: state.tool_sizes.stroke_width(s),
                                        });
                                        state.draft_rev = state.draft_rev.wrapping_add(1);
                                        state.mode = InteractionMode::DrawingAnnotation;
                                        unsafe {
                                            SetCapture(hwnd);
                                        }
                                    }
                                    AnnotationTool::Pen => {
                                        state.active_draft = Some(Annotation::Pen {
                                            kind: state.pen_kind,
                                            color,
                                            stroke_width: state
                                                .tool_sizes
                                                .pen_width(state.pen_kind, s),
                                            points: vec![(ax, ay)],
                                        });
                                        state.draft_rev = state.draft_rev.wrapping_add(1);
                                        state.mode = InteractionMode::DrawingAnnotation;
                                        unsafe {
                                            SetCapture(hwnd);
                                        }
                                        state.request_redraw();
                                    }
                                    AnnotationTool::Mosaic => {
                                        state.active_draft = Some(Annotation::Mosaic {
                                            mode: state.mosaic_mode,
                                            brush_radius: state.tool_sizes.mosaic_brush_radius(s),
                                            block_size: state.tool_sizes.mosaic_block_size(s),
                                            points: vec![(ax, ay)],
                                        });
                                        state.draft_rev = state.draft_rev.wrapping_add(1);
                                        state.mode = InteractionMode::DrawingAnnotation;
                                        unsafe {
                                            SetCapture(hwnd);
                                        }
                                        state.request_redraw();
                                    }
                                    AnnotationTool::Eraser => match state.eraser_mode {
                                        EraserMode::Brush => {
                                            state.active_draft = Some(Annotation::Eraser {
                                                brush_radius: state.tool_sizes.eraser_radius(s),
                                                points: vec![(ax, ay)],
                                            });
                                            state.draft_rev = state.draft_rev.wrapping_add(1);
                                            state.mode = InteractionMode::DrawingAnnotation;
                                            unsafe {
                                                SetCapture(hwnd);
                                            }
                                            state.request_redraw();
                                        }
                                        EraserMode::Object => {
                                            let before_snapshot = state.history.snapshot();
                                            let hit_opt = hit_test_annotation_for_eraser(
                                                state.history.items(),
                                                ax,
                                                ay,
                                                ann_tol,
                                                state.annotation_clip_rect(),
                                            );
                                            if let Some(hit_idx) = hit_opt {
                                                let _ = state.history.remove_at_unrecorded(hit_idx);
                                            }
                                            state.hovered_eraser_index = None;
                                            state.mode =
                                                InteractionMode::ErasingObjects { before_snapshot };
                                            unsafe {
                                                SetCapture(hwnd);
                                            }
                                            state.request_redraw();
                                        }
                                    },
                                    AnnotationTool::Number => {
                                        state.push_number_badge_at_click(
                                            vx,
                                            vy,
                                            ax,
                                            ay,
                                            color,
                                            state.tool_sizes.badge_radius(s),
                                        );
                                    }
                                    AnnotationTool::Text => {
                                        state.spawn_inline_text_at(vx, vy);
                                    }
                                }
                            } else {
                                state.clear_selection();
                                if !state.is_stitched_review() {
                                    state.mode = InteractionMode::MovingSelection {
                                        last_x: vx,
                                        last_y: vy,
                                    };
                                    unsafe {
                                        SetCapture(hwnd);
                                    }
                                } else {
                                    state.request_redraw();
                                }
                            }
                        } else if state.selected_index.is_some() {
                            state.clear_selection();
                            state.request_redraw();
                        }
                    }
                }
                _ => {}
            }
            0
        }
        WM_LBUTTONUP => {
            let (vx, vy) = client_to_virtual(state, lparam);
            // Commit interaction state BEFORE calling ReleaseCapture(), because Win32
            // synchronously dispatches WM_CAPTURECHANGED during ReleaseCapture().
            state.handle_left_button_up(vx, vy);
            unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let (vx, vy) = client_to_virtual(state, lparam);
            if state
                .inline_text
                .as_ref()
                .is_some_and(|ed| ed.hit_interior(vx, vy))
            {
                if let Some(ed) = &mut state.inline_text {
                    let byte_idx = ed.point_to_byte(vx, vy);
                    ed.draft.select_word_at(byte_idx);
                    ed.visual_caret = ed.draft.display_text_with_preedit().2;
                }
                state.refresh_inline_text_after_edit(false);
                return 0;
            }
            match state.resolve_double_click_action(vx, vy) {
                DoubleClickAction::EditText(hit_idx) => {
                    let _ = state.rollback_recent_single_click_if_matching(
                        hit_idx,
                        vx,
                        vy,
                        Instant::now(),
                    );
                    let _ = state.open_inline_text_for_existing(hit_idx);
                }
                DoubleClickAction::CopyPrimary => {
                    state.last_single_click_stamp = None;
                    state.execute_action(ToolbarAction::CopyPrimary);
                }
                DoubleClickAction::None => {
                    state.last_single_click_stamp = None;
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            let wx = (lparam & 0xFFFF) as i16 as i32;
            let wy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let delta = ((wparam >> 16) as u16) as i16;
            let ctrl = is_key_down(VK_CONTROL as i32) || ((wparam & 0x0008) != 0);
            state.handle_mouse_wheel(wx, wy, delta, ctrl);
            0
        }
        WM_RBUTTONUP => {
            if state.inline_text.is_some() {
                state.cancel_inline_text();
                return 0;
            }
            if state.is_stitched_review() {
                // In stitched long-image review, right-click safely deselects annotation or tool without discarding image.
                if state.selected_index.is_some() || state.active_tool.is_some() {
                    state.selected_index = None;
                    state.active_tool = None;
                    state.wheel_accum.reset();
                    state.clear_size_hud();
                    state.recompute_bars();
                    state.request_redraw();
                }
                return 0;
            }
            // Snipaste UX: first right-click clears active selection back to window-snap hover;
            // second right-click exits screenshot cleanly.
            if state.selection.is_some() {
                state.selection = None;
                state.active_tool = None;
                state.selected_index = None;
                state.hovered_text_index = None;
                state.hovered_eraser_index = None;
                state.hovered_slider = false;
                state.hovered_inline_border = false;
                state.hovered_font_trigger = false;
                state.font_dropdown_open = false;
                state.hovered_font_preset = None;
                state.last_single_click_stamp = None;
                state.wheel_accum.reset();
                state.clear_size_hud();
                state.history.clear();
                state.active_draft = None;
                state.draft_rev = state.draft_rev.wrapping_add(1);
                state.committed_sel_cache = None;
                state.draft_mosaic_cache = None;
                state.toolbar_layout = None;
                state.subbar_layout = None;
                state.mode = InteractionMode::Hover;
                state.hover_snap_rect = pick_snap_rect(
                    &state.capture.window_rects,
                    &state.capture.monitors,
                    state.cursor_x,
                    state.cursor_y,
                    state.capture.virtual_bounds,
                );
                state.request_redraw();
            } else {
                state.finish_with(OverlayOutcome::Cancelled);
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as i32;
            let ctrl = is_key_down(VK_CONTROL as i32);
            let shift = is_key_down(VK_SHIFT as i32);
            state.last_single_click_stamp = None;

            if state.handle_inline_text_keydown(vk, ctrl, shift) {
                return 0;
            }

            // Graded Escape: close font dropdown -> cancel inline text edit -> deselect annotation -> cancel screenshot.
            if vk == VK_ESCAPE as i32 {
                if state.font_dropdown_open {
                    state.font_dropdown_open = false;
                    state.hovered_font_preset = None;
                    state.request_redraw();
                } else if state.inline_text.is_some() {
                    state.cancel_inline_text();
                } else if state.selected_index.is_some() {
                    state.clear_selection();
                    state.request_redraw();
                } else {
                    state.finish_with(OverlayOutcome::Cancelled);
                }
                return 0;
            }

            if (vk == VK_RETURN as i32 || vk == VK_F2_KEY)
                && state.selection.is_some()
                && state.inline_text.is_none()
            {
                if let Some(idx) = state.selected_index
                    && matches!(
                        state.history.items().get(idx),
                        Some(Annotation::Text { .. })
                    )
                {
                    let _ = state.open_inline_text_for_existing(idx);
                    return 0;
                }
                if vk == VK_RETURN as i32 {
                    state.execute_action(ToolbarAction::CopyPrimary);
                    return 0;
                }
            }

            // Delete / Backspace deletes the selected annotation (undoable via Ctrl+Z).
            if matches!(vk, x if x == VK_DELETE as i32 || x == VK_BACK as i32)
                && state.inline_text.is_none()
                && state.selected_index.is_some()
            {
                state.delete_selected_annotation();
                return 0;
            }

            // Toggle magnifier HEX <-> RGB display format on Shift key tap in Hover mode.
            if vk == VK_SHIFT as i32
                && state.mode == InteractionMode::Hover
                && (lparam & (1 << 30)) == 0
            {
                state.magnifier_rgb_mode = !state.magnifier_rgb_mode;
                state.request_redraw();
                return 0;
            }

            // Copy pixel color (`C`) in Hover mode matching active HEX / RGB format.
            if vk == 'C' as i32 && !ctrl && state.mode == InteractionMode::Hover {
                let (r, g, b) = state.sample_desktop_rgb(state.cursor_x, state.cursor_y);
                let formatted = if state.magnifier_rgb_mode {
                    format!("rgb({r}, {g}, {b})")
                } else {
                    format!("#{r:02X}{g:02X}{b:02X}")
                };
                state.finish_with(OverlayOutcome::CopyColorHex(formatted));
                return 0;
            }

            if ctrl {
                match vk {
                    x if x == 'Z' as i32 && shift => state.execute_action(ToolbarAction::Redo),
                    x if x == 'Z' as i32 => state.execute_action(ToolbarAction::Undo),
                    x if x == 'Y' as i32 => state.execute_action(ToolbarAction::Redo),
                    VK_OEM_PLUS_KEY | VK_ADD_KEY => {
                        state.adjust_text_font_size_by_step(1);
                    }
                    VK_OEM_MINUS_KEY | VK_SUBTRACT_KEY => {
                        state.adjust_text_font_size_by_step(-1);
                    }
                    x if x == 'C' as i32 && state.selection.is_some() => {
                        state.execute_action(ToolbarAction::CopyPrimary)
                    }
                    x if x == 'S' as i32 && state.selection.is_some() => {
                        state.execute_action(ToolbarAction::Save)
                    }
                    x if x == 'T' as i32 && state.selection.is_some() => {
                        state.execute_action(ToolbarAction::Pin)
                    }
                    _ => {}
                }
                return 0;
            }

            // Single-key tool switching & pixel nudging (annotation first if selected, else selection / scroll).
            if state.selection.is_some() && state.inline_text.is_none() {
                let step = if shift { 10 } else { 1 };
                match vk {
                    x if x == 'R' as i32 => state.execute_action(ToolbarAction::ToolShape),
                    x if x == 'A' as i32 => state.execute_action(ToolbarAction::ToolArrow),
                    x if x == 'P' as i32 => state.execute_action(ToolbarAction::ToolPen),
                    x if x == 'N' as i32 => state.execute_action(ToolbarAction::ToolNumber),
                    x if x == 'M' as i32 => state.execute_action(ToolbarAction::ToolMosaic),
                    x if x == 'T' as i32 => state.execute_action(ToolbarAction::ToolText),
                    x if x == 'E' as i32 => state.execute_action(ToolbarAction::ToolEraser),
                    x if x == 'L' as i32 && !state.is_stitched_review() => {
                        state.execute_action(ToolbarAction::ScrollCapture)
                    }
                    x if x == VK_PRIOR as i32 && state.is_stitched_review() => {
                        state.scroll_stitched_by(-360.0);
                    }
                    x if x == VK_NEXT as i32 && state.is_stitched_review() => {
                        state.scroll_stitched_by(360.0);
                    }
                    x if x == VK_LEFT as i32 => {
                        if state.selected_index.is_some() {
                            state.nudge_selected_annotation(-(step as f32), 0.0);
                        } else if !state.is_stitched_review()
                            && let Some(sel) = state.selection
                        {
                            state.selection =
                                Some(sel.move_clamped(-step, 0, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    x if x == VK_RIGHT as i32 => {
                        if state.selected_index.is_some() {
                            state.nudge_selected_annotation(step as f32, 0.0);
                        } else if !state.is_stitched_review()
                            && let Some(sel) = state.selection
                        {
                            state.selection =
                                Some(sel.move_clamped(step, 0, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    x if x == VK_UP as i32 => {
                        if state.selected_index.is_some() {
                            state.nudge_selected_annotation(0.0, -(step as f32));
                        } else if state.is_stitched_review() {
                            state.scroll_stitched_by(-96.0);
                        } else if let Some(sel) = state.selection {
                            state.selection =
                                Some(sel.move_clamped(0, -step, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    x if x == VK_DOWN as i32 => {
                        if state.selected_index.is_some() {
                            state.nudge_selected_annotation(0.0, step as f32);
                        } else if state.is_stitched_review() {
                            state.scroll_stitched_by(96.0);
                        } else if let Some(sel) = state.selection {
                            state.selection =
                                Some(sel.move_clamped(0, step, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_CAPTURECHANGED_MSG => {
            if (lparam as HWND) != hwnd {
                state.handle_capture_lost();
            }
            0
        }
        WM_DESTROY => {
            let _ = state.inline_text.take();
            state.release_gpu_resources();
            state.hwnd = std::ptr::null_mut();
            unsafe {
                KillTimer(hwnd, TIMER_TOAST_CLEAR);
                KillTimer(hwnd, TIMER_SIZE_HUD_CLEAR);
                KillTimer(hwnd, TIMER_CARET_BLINK);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Runs the blocking native Win32 screenshot overlay session on the calling thread and returns
/// the user's chosen `OverlayOutcome`.
pub fn run_screenshot_overlay(capture: DesktopCapture) -> Result<OverlayOutcome, String> {
    enable_per_monitor_v2_for_thread();
    let vbounds = capture.virtual_bounds;
    let state = Box::new(OverlayState::new(capture)?);
    run_overlay_state_loop(state, vbounds, "Rete Screenshot\0")
}

/// Runs the blocking native Win32 scrollable Long-Image Review & Annotation overlay for a
/// completed scrolling screenshot, seamlessly reusing all 7B annotation, Pin, Copy, Save,
/// Send-to-Chat, and offline OCR workflows.
pub fn run_stitched_review_overlay(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    monitor: MonitorInfo,
    initial_toast: Option<String>,
) -> Result<OverlayOutcome, String> {
    enable_per_monitor_v2_for_thread();
    let bounds = monitor.bounds;
    let state = Box::new(OverlayState::new_stitched_review(
        rgba,
        width,
        height,
        monitor,
        initial_toast,
    )?);
    run_overlay_state_loop(state, bounds, "Rete Scrolling Screenshot\0")
}

fn run_overlay_state_loop(
    state: Box<OverlayState>,
    vbounds: ScreenRect,
    title: &str,
) -> Result<OverlayOutcome, String> {
    let _com = match ComApartmentGuard::init() {
        Ok(guard) => Some(guard),
        Err(err) => {
            tracing::warn!(%err, "COM STA init warning on screenshot overlay thread");
            None
        }
    };
    // Shadow `state` after `_com` so LIFO drop always releases `gpu_renderer` and `hwnd`
    // before `CoUninitialize()` runs on every early return or unwind path.
    let mut state = state;

    let class_w: Vec<u16> = OVERLAY_CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let title_w: Vec<u16> = title.encode_utf16().collect();

    // SAFETY: Registers the overlay window class once per process.
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
    REGISTER_OVERLAY_CLASS.call_once(|| unsafe {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_w.as_ptr(),
        };
        RegisterClassW(&wc);
    });

    let state_ptr = (&mut *state) as *mut OverlayState;

    // SAFETY: Creates borderless topmost native popup covering target bounds, initially hidden
    // until the first GPU frame is presented so hotkey activation has zero white/black flash.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            vbounds.left,
            vbounds.top,
            vbounds.width(),
            vbounds.height(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err("创建原生截图窗口失败".to_string());
    }

    state.hwnd = hwnd;
    // SAFETY: Stores raw pointer to `state` (which outlives `hwnd` in this function) in GWLP_USERDATA.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        if state.toast_message.is_some() {
            SetTimer(hwnd, TIMER_TOAST_CLEAR, 2650, None);
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            vbounds.left,
            vbounds.top,
            vbounds.width(),
            vbounds.height(),
            0,
        );
    }

    // Initialize DXGI Flip-Model GPU renderer and present the complete first frame before reveal.
    state.gpu_renderer = Some(OverlayGpuRenderer::new(hwnd, &state.capture)?);
    if let Err(err) = state.render_gpu_with_recovery(0) {
        state.release_gpu_resources();
        super::text_dwrite::release_thread_text_resources();
        return Err(err);
    }
    state.dirty = false;

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
    }
    state.set_ime_enabled(false);

    // Standard Win32 message loop isolated to this thread (zero conflict with Tauri `tao`).
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Release GPU swap chain & caches explicitly before `_com` drops; `state` Drop also guarantees
    // GWLP_USERDATA cleanup and window destruction on every exit path.
    state.release_gpu_resources();
    super::text_dwrite::release_thread_text_resources();
    Ok(state.outcome.take().unwrap_or(OverlayOutcome::Cancelled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::capture_win::capture_virtual_desktop;

    #[test]
    fn real_machine_capture_and_multidpi_toolbar_render_check() {
        // 1. Exercise real Windows Per-Monitor V2 capture & DWM window enumeration on this host.
        let live = capture_virtual_desktop().expect("live virtual desktop capture");
        assert!(live.virtual_bounds.width() > 0);
        assert!(live.virtual_bounds.height() > 0);
        assert!(!live.monitors.is_empty());

        // 2. Render actual `OverlayState::render_frame()` at both 100% (96 DPI) and 150% (144 DPI)
        //    with all 7 tools (Rect, Ellipse, Filled, Arrow, Pen, Highlighter, Number, Mosaic,
        //    Bold/Italic/Outlined Text, Eraser), 16-button toolbar, contextual sub-bar w/ pointer,
        //    tooltip, and size badge.
        for (dpi, filename) in [(96u32, "visual_100dpi.png"), (144u32, "visual_150dpi.png")] {
            let w = 1180u32;
            let h = 720u32;
            let mut base = Pixmap::new(w, h).expect("base");
            // Office document-like clean light backdrop with subtle grid lines so mosaic, eraser & white edges show clearly.
            for y in 0..h {
                for x in 0..w {
                    let idx = ((y * w + x) * 4) as usize;
                    let is_grid = x % 24 == 0 || y % 24 == 0;
                    let (r, g, b) = if y < 56 {
                        (241, 245, 249)
                    } else if is_grid {
                        (226, 232, 240)
                    } else {
                        (250, 251, 253)
                    };
                    base.data_mut()[idx..idx + 4].copy_from_slice(&[r, g, b, 255]);
                }
            }
            // Add a colorful gradient bar inside selection to make mosaic & blur clearly visible.
            for y in 260..340 {
                for x in 170..360 {
                    let idx = ((y * w + x) * 4) as usize;
                    let r = ((x - 170) * 255 / 190) as u8;
                    let g = ((y - 260) * 255 / 80) as u8;
                    base.data_mut()[idx..idx + 4].copy_from_slice(&[r, g, 180, 255]);
                }
            }
            let mut dimmed = Pixmap::new(w, h).expect("dimmed");
            for (s, d) in base
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dimmed.data_mut().as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = ((u16::from(s[0]) * 118) >> 8) as u8;
                d[1] = ((u16::from(s[1]) * 118) >> 8) as u8;
                d[2] = ((u16::from(s[2]) * 118) >> 8) as u8;
                d[3] = 255;
            }

            let vbounds = ScreenRect::new(0, 0, w as i32, h as i32);
            let mon = MonitorInfo {
                bounds: vbounds,
                work_area: vbounds,
                dpi,
            };
            let capture = DesktopCapture {
                virtual_bounds: vbounds,
                base_pixmap: base,
                dimmed_pixmap: dimmed,
                monitors: vec![mon],
                window_rects: vec![],
            };

            let mut state = OverlayState::new(capture).expect("overlay state");
            let sel = ScreenRect::new(96, 80, 1084, 520);
            state.selection = Some(sel);
            state.mode = InteractionMode::Ready;
            state.active_tool = Some(AnnotationTool::Shape);
            state.text_bold = true;
            state.text_outline = true;
            state.hovered_action = Some(ToolbarAction::CopyPrimary);
            state.recompute_bars();

            let s = mon.scale();
            let sizes = ToolSizeState::default();
            state.history.push(Annotation::Mosaic {
                mode: MosaicMode::Pixelate,
                brush_radius: 20.0 * s,
                block_size: (12.0 * s) as u32,
                points: vec![(190.0, 285.0), (265.0, 285.0)],
            });
            state.history.push(Annotation::Mosaic {
                mode: MosaicMode::Blur,
                brush_radius: 18.0 * s,
                block_size: (10.0 * s) as u32,
                points: vec![(275.0, 320.0), (345.0, 320.0)],
            });
            state.history.push(Annotation::Shape {
                kind: ShapeKind::Rect,
                style: ShapeStyle::Outline,
                rect: ScreenRect::new(150, 128, 360, 225),
                color: ANNOTATION_PALETTE[0],
                stroke_width: sizes.stroke_width(s),
            });
            state.history.push(Annotation::Shape {
                kind: ShapeKind::Ellipse,
                style: ShapeStyle::Outline,
                rect: ScreenRect::new(660, 120, 860, 235),
                color: ANNOTATION_PALETTE[6],
                stroke_width: sizes.stroke_width(s),
            });
            state.history.push(Annotation::Shape {
                kind: ShapeKind::Ellipse,
                style: ShapeStyle::Filled,
                rect: ScreenRect::new(895, 130, 965, 200),
                color: ANNOTATION_PALETTE[3],
                stroke_width: sizes.stroke_width(s),
            });
            // Erase a clean diagonal gap through the green filled ellipse to prove Eraser visually!
            state.history.push(Annotation::Eraser {
                brush_radius: 9.0 * s,
                points: vec![(905.0, 145.0), (955.0, 185.0)],
            });
            state.history.push(Annotation::Pen {
                kind: PenKind::Highlighter,
                color: ANNOTATION_PALETTE[2],
                stroke_width: 18.0 * s,
                points: vec![(435.0, 305.0), (680.0, 305.0)],
            });
            state.history.push(Annotation::Pen {
                kind: PenKind::Normal,
                color: ANNOTATION_PALETTE[4],
                stroke_width: 3.5 * s,
                points: vec![
                    (420.0, 390.0),
                    (470.0, 368.0),
                    (520.0, 405.0),
                    (575.0, 376.0),
                ],
            });
            state.history.push(Annotation::Arrow {
                start: (395.0, 255.0),
                end: (585.0, 160.0),
                color: ANNOTATION_PALETTE[5],
                stroke_width: sizes.stroke_width(s),
            });
            state.history.push(Annotation::NumberBadge {
                center: (150.0, 128.0),
                number: 1,
                color: ANNOTATION_PALETTE[0],
                radius: sizes.badge_radius(s),
            });
            state.history.push(Annotation::NumberBadge {
                center: (604.0, 152.0),
                number: 2,
                color: ANNOTATION_PALETTE[5],
                radius: sizes.badge_radius(s),
            });
            state.history.push(Annotation::Text {
                origin: (440.0, 290.0),
                content: "重点核对：施工图配筋 V2.3\n支持粗斜描边清晰渲染".to_string(),
                color: ANNOTATION_PALETTE[0],
                font_size: sizes.font_size(s),
                bold: true,
                italic: true,
                outline: true,
            });

            // Assert ALL 16 main buttons + ALL 7 contextual sub-bars stay strictly inside viewport without overlap.
            for tool in [
                AnnotationTool::Shape,
                AnnotationTool::Arrow,
                AnnotationTool::Pen,
                AnnotationTool::Number,
                AnnotationTool::Mosaic,
                AnnotationTool::Text,
                AnnotationTool::Eraser,
            ] {
                state.active_tool = Some(tool);
                state.recompute_bars();
                let tb = state.toolbar_layout.as_ref().expect("toolbar layout");
                let sb = state.subbar_layout.as_ref().expect("subbar layout");
                assert_eq!(tb.buttons.len(), 16);
                assert!(tb.bar_rect.left >= 0 && tb.bar_rect.right <= w as i32);
                assert!(tb.bar_rect.top >= 0 && tb.bar_rect.bottom <= h as i32);
                assert!(sb.bar_rect.left >= 0 && sb.bar_rect.right <= w as i32);
                assert!(sb.bar_rect.top >= 0 && sb.bar_rect.bottom <= h as i32);
                for i in 1..tb.buttons.len() {
                    assert!(tb.buttons[i - 1].rect.right < tb.buttons[i].rect.left);
                }
                for i in 1..sb.items.len() {
                    assert!(sb.items[i - 1].1.right < sb.items[i].1.left);
                }

                // Dump optional visual check PNGs for Pen, Mosaic, Text, and Eraser sub-bars at 100% DPI.
                if dpi == 96
                    && let Ok(dir) = std::env::var("LIMES_DUMP_VISUAL_CHECK_DIR")
                    && matches!(
                        tool,
                        AnnotationTool::Pen
                            | AnnotationTool::Mosaic
                            | AnnotationTool::Text
                            | AnnotationTool::Eraser
                    )
                {
                    state.hovered_action = None;
                    state.dirty = true;
                    state.render_frame();
                    let sub_name = match tool {
                        AnnotationTool::Pen => "visual_subbar_pen_100dpi.png",
                        AnnotationTool::Mosaic => "visual_subbar_mosaic_100dpi.png",
                        AnnotationTool::Text => "visual_subbar_text_100dpi.png",
                        AnnotationTool::Eraser => "visual_subbar_eraser_100dpi.png",
                        _ => unreachable!(),
                    };
                    let out_path = PathBuf::from(dir).join(sub_name);
                    if let Some(parent) = out_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let png = encode_rgba_to_png(state.frame_pixmap.data(), w, h).expect("png");
                    std::fs::write(&out_path, png).expect("write subbar visual png");
                }
            }

            // Final hero frame renders Shape sub-bar + Copy button hover tooltip.
            state.active_tool = Some(AnnotationTool::Shape);
            state.hovered_action = Some(ToolbarAction::CopyPrimary);
            state.recompute_bars();
            state.dirty = true;
            state.render_frame();

            if let Ok(dir) = std::env::var("LIMES_DUMP_VISUAL_CHECK_DIR") {
                let out_path = PathBuf::from(dir).join(filename);
                if let Some(parent) = out_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let png = encode_rgba_to_png(state.frame_pixmap.data(), w, h).expect("png");
                std::fs::write(&out_path, png).expect("write visual png");
            }
        }
    }

    #[test]
    fn stitched_review_renders_scrolls_annotates_and_exports_full_resolution() {
        let img_w = 560u32;
        let img_h = 1600u32;
        let mut rgba = vec![255u8; (img_w as usize) * (img_h as usize) * 4];
        for y in 0..img_h {
            let band = y / 60;
            for x in 0..img_w {
                let idx = ((y * img_w + x) * 4) as usize;
                let (r, g, b) = if y < 48 {
                    (30, 41, 59)
                } else if band % 2 == 0 {
                    (250, 251, 253)
                } else {
                    (241, 245, 249)
                };
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;
            }
        }

        let mon = MonitorInfo {
            bounds: ScreenRect::new(0, 0, 1280, 760),
            work_area: ScreenRect::new(0, 0, 1280, 720),
            dpi: 96,
        };
        let mut state = OverlayState::new_stitched_review(
            rgba,
            img_w,
            img_h,
            mon,
            Some("已自动滚动至页面底部".to_string()),
        )
        .expect("stitched review state");

        assert!(state.is_stitched_review());
        let vp = state.selection.expect("viewport");
        assert!(vp.width() > 0 && vp.height() > 0);
        assert!(state.stitched_view.as_ref().unwrap().max_scroll_y > 500.0);

        // Scroll down and place a badge + rect in image coordinates.
        state.scroll_stitched_by(420.0);
        let (ax, ay) = state.screen_to_ann_point(vp.left + 120, vp.top + 80);
        assert!(ay > 450.0);
        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(80, 480, 320, 580),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.6,
        });
        state.history.push(Annotation::NumberBadge {
            center: (ax, ay),
            number: 1,
            color: ANNOTATION_PALETTE[5],
            radius: 14.0,
        });

        state.dirty = true;
        state.render_frame();

        if let Ok(dir) = std::env::var("LIMES_DUMP_VISUAL_CHECK_DIR") {
            let out_path = PathBuf::from(dir).join("visual_stitched_review_100dpi.png");
            if let Some(parent) = out_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let png = encode_rgba_to_png(state.frame_pixmap.data(), 1280, 760).expect("png");
            std::fs::write(&out_path, png).expect("write stitched review png");
        }

        // Verify Eraser accurately restores full-resolution stitched base pixels on export!
        let mut state_with_erase = state;
        let orig_px = state_with_erase
            .stitched_view
            .as_ref()
            .expect("sv")
            .pixmap
            .data()[(580 * img_w as usize + 120) * 4..(580 * img_w as usize + 120) * 4 + 4]
            .to_vec();
        state_with_erase.history.push(Annotation::Eraser {
            brush_radius: 18.0,
            points: vec![(120.0, 580.0)],
        });
        let (exported, ew, eh, _) = state_with_erase
            .export_current_selection()
            .expect("export full stitched");
        assert_eq!((ew, eh), (img_w, img_h));
        assert_eq!(exported.len(), (img_w as usize) * (img_h as usize) * 4);
        let erased_idx = (580 * img_w as usize + 120) * 4;
        assert_eq!(&exported[erased_idx..erased_idx + 4], orig_px.as_slice());
    }

    fn make_synthetic_overlay(window_rects: Vec<ScreenRect>) -> OverlayState {
        let w = 800u32;
        let h = 600u32;
        let vbounds = ScreenRect::new(0, 0, w as i32, h as i32);
        let mon = MonitorInfo {
            bounds: vbounds,
            work_area: vbounds,
            dpi: 96,
        };
        let capture = DesktopCapture {
            virtual_bounds: vbounds,
            base_pixmap: Pixmap::new(w, h).expect("base pixmap"),
            dimmed_pixmap: Pixmap::new(w, h).expect("dimmed pixmap"),
            monitors: vec![mon],
            window_rects,
        };
        let mut state = OverlayState::new(capture).expect("synthetic overlay state");
        // Keep synthetic tests 100% deterministic regardless of host/CI physical cursor position.
        state.cursor_x = 0;
        state.cursor_y = 0;
        state.hover_snap_rect = pick_snap_rect(
            &state.capture.window_rects,
            &state.capture.monitors,
            0,
            0,
            state.capture.virtual_bounds,
        );
        state
    }

    #[test]
    fn hover_click_locks_snap_rect_even_with_sync_capture_changed() {
        let snap_win = ScreenRect::new(100, 80, 520, 380);
        let mut state = make_synthetic_overlay(vec![snap_win]);
        state.hover_snap_rect = snap_win;

        // Simulate WM_LBUTTONDOWN in Hover mode (initial 0x0 selection).
        state.mode = InteractionMode::DraggingSelection {
            start_x: 220,
            start_y: 160,
        };
        state.selection = Some(ScreenRect::new(220, 160, 220, 160));

        // Simulate fixed WM_LBUTTONUP order: commit first, then synchronous ReleaseCapture -> WM_CAPTURECHANGED.
        state.handle_left_button_up(223, 162); // < 6px drag -> click-to-snap
        assert_eq!(state.mode, InteractionMode::Ready);
        assert_eq!(state.selection, Some(snap_win));
        assert!(state.toolbar_layout.is_some());

        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert_eq!(state.selection, Some(snap_win));
        assert!(state.toolbar_layout.is_some());
    }

    #[test]
    fn drag_selection_and_annotations_commit_before_release_capture() {
        let mut state = make_synthetic_overlay(vec![ScreenRect::new(10, 10, 200, 200)]);
        // Drag >= 6px selects dragged rect instead of hover_snap_rect.
        state.mode = InteractionMode::DraggingSelection {
            start_x: 50,
            start_y: 60,
        };
        state.selection = Some(ScreenRect::new(50, 60, 300, 260));
        state.handle_left_button_up(300, 260);
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert_eq!(state.selection, Some(ScreenRect::new(50, 60, 300, 260)));
        assert!(state.toolbar_layout.is_some());

        // Drawing Shape commits cleanly before ReleaseCapture -> WM_CAPTURECHANGED.
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(80, 90, 180, 160),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.0,
        });
        state.handle_left_button_up(180, 160);
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert!(state.active_draft.is_none());
        assert_eq!(state.history.items().len(), 1);

        // Drawing Arrow commits cleanly.
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Arrow {
            start: (100.0, 100.0),
            end: (160.0, 140.0),
            color: ANNOTATION_PALETTE[1],
            stroke_width: 3.0,
        });
        state.handle_left_button_up(160, 140);
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert_eq!(state.history.items().len(), 2);

        // Drawing Mosaic commits cleanly.
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Mosaic {
            mode: MosaicMode::Pixelate,
            brush_radius: 16.0,
            block_size: 10,
            points: vec![(120.0, 120.0), (140.0, 125.0)],
        });
        state.handle_left_button_up(140, 125);
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert_eq!(state.history.items().len(), 3);
    }

    #[test]
    fn external_capture_loss_safely_rolls_back_in_progress_interactions() {
        let mut state = make_synthetic_overlay(vec![]);

        // External focus loss during 0x0 click-drag reverts cleanly to Hover.
        state.mode = InteractionMode::DraggingSelection {
            start_x: 100,
            start_y: 100,
        };
        state.selection = Some(ScreenRect::new(100, 100, 100, 100));
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Hover);
        assert!(state.selection.is_none());

        // External focus loss during valid drag (>= 4x4) preserves the selection in Ready mode.
        state.mode = InteractionMode::DraggingSelection {
            start_x: 100,
            start_y: 100,
        };
        state.selection = Some(ScreenRect::new(100, 100, 240, 220));
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert_eq!(state.selection, Some(ScreenRect::new(100, 100, 240, 220)));
        assert!(state.toolbar_layout.is_some());

        // External focus loss while drawing discards unfinished draft without polluting history.
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(120, 120, 200, 190),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.0,
        });
        state.handle_capture_lost();
        assert_eq!(state.mode, InteractionMode::Ready);
        assert!(state.active_draft.is_none());
        assert!(state.history.items().is_empty());
    }

    #[test]
    fn normal_mode_wheel_resizes_active_tool_and_renders_brush_ring_and_hud() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(80, 60, 640, 460);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Mosaic);
        state.recompute_bars();

        let initial_r = state.tool_sizes.mosaic_brush_radius_dp;
        // Fractional touchpad scroll accumulates smoothly before stepping.
        state.handle_mouse_wheel(260, 220, 60, false);
        assert!((state.tool_sizes.mosaic_brush_radius_dp - initial_r).abs() < 1e-4);
        assert!(state.size_hud.is_none());

        state.handle_mouse_wheel(260, 220, 60, false);
        assert!((state.tool_sizes.mosaic_brush_radius_dp - (initial_r + 3.0)).abs() < 1e-4);
        assert_eq!(
            state.size_hud.as_ref().map(|(s, _)| s.as_str()),
            Some("马赛克 21 px")
        );

        // Render frame with active Mosaic brush preview ring + floating HUD near cursor.
        state.dirty = true;
        state.render_frame();

        // Also test near screen top-right corner so HUD edge-clamping never panics.
        state.handle_mouse_wheel(795, 5, 120, false);
        assert!((state.tool_sizes.mosaic_brush_radius_dp - (initial_r + 6.0)).abs() < 1e-4);
        state.dirty = true;
        state.render_frame();
    }

    #[test]
    fn stitched_review_wheel_scrolls_by_default_and_resizes_with_ctrl_or_subbar() {
        let img_w = 480u32;
        let img_h = 1400u32;
        let rgba = vec![255u8; (img_w as usize) * (img_h as usize) * 4];
        let mon = MonitorInfo {
            bounds: ScreenRect::new(0, 0, 1280, 760),
            work_area: ScreenRect::new(0, 0, 1280, 720),
            dpi: 96,
        };
        let mut state = OverlayState::new_stitched_review(rgba, img_w, img_h, mon, None)
            .expect("stitched review state");
        state.active_tool = Some(AnnotationTool::Shape);
        state.recompute_bars();

        let vp = state.selection.expect("viewport");
        let initial_stroke = state.tool_sizes.stroke_width_dp;

        // 1. Plain wheel over image scrolls vertically without altering stroke width.
        state.handle_mouse_wheel(vp.left + 40, vp.top + 40, -120, false);
        assert!(state.stitched_view.as_ref().unwrap().scroll_y > 0.0);
        assert!((state.tool_sizes.stroke_width_dp - initial_stroke).abs() < 1e-4);

        let scroll_after_plain = state.stitched_view.as_ref().unwrap().scroll_y;

        // 2. Ctrl + wheel resizes active tool without changing scroll offset.
        state.handle_mouse_wheel(vp.left + 40, vp.top + 40, 120, true);
        assert!((state.stitched_view.as_ref().unwrap().scroll_y - scroll_after_plain).abs() < 1e-3);
        assert!((state.tool_sizes.stroke_width_dp - (initial_stroke + 0.5)).abs() < 1e-4);

        // 3. Wheel hovering over the style sub-bar also resizes active tool without scrolling.
        let sb_center = state
            .subbar_layout
            .as_ref()
            .expect("subbar")
            .bar_rect
            .center();
        state.handle_mouse_wheel(sb_center.0, sb_center.1, 120, false);
        assert!((state.stitched_view.as_ref().unwrap().scroll_y - scroll_after_plain).abs() < 1e-3);
        assert!((state.tool_sizes.stroke_width_dp - (initial_stroke + 1.0)).abs() < 1e-4);
    }

    #[test]
    fn inline_text_bounds_never_panic_across_dpis_and_bottom_edges() {
        let sel = ScreenRect::new(100, 80, 900, 560);
        for dpi in [96u32, 144, 192] {
            let scale = dpi as f32 / 96.0;
            for dp_font in [12.0_f32, 22.0, 32.0, 72.0] {
                let font_px = dp_font * scale;
                let line_h = measure_font_line_height_styled(font_px.round() as i32, false, false);
                for dist_from_bottom in 0..=60 {
                    for text_h in [0, 18, 48, 120, 420] {
                        let anchor_y = sel.bottom - dist_from_bottom;
                        let anchor_x = sel.right - 20;
                        let b = compute_inline_text_bounds(
                            anchor_x,
                            anchor_y,
                            240,
                            text_h,
                            font_px,
                            line_h,
                            Some(sel),
                            TEXT_MAX_WRAP_WIDTH_PX,
                            scale,
                        );
                        let min_w = (crate::screenshot::annotation::TEXT_MIN_BOX_WIDTH_PX as f32
                            * scale)
                            .round() as i32;
                        assert!(b.width >= min_w);
                        assert!(b.height >= line_h + TEXT_EDIT_PAD_Y_PX * 2 + 2);
                        assert!(b.origin_x >= sel.left + TEXT_EDIT_EDGE_PAD_PX);
                        assert!(b.origin_y >= sel.top + TEXT_EDIT_EDGE_PAD_PX);
                        assert!(b.origin_y + b.height <= sel.bottom - TEXT_EDIT_EDGE_PAD_PX);
                    }
                }
            }
        }

        // Tiny selection smaller than minimum width/height still computes cleanly with zero panic.
        let tiny_sel = ScreenRect::new(50, 50, 90, 70);
        let b = compute_inline_text_bounds(
            88,
            68,
            200,
            150,
            48.0,
            64,
            Some(tiny_sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        assert!(b.width >= 48);
        assert!(b.height >= 28);
    }

    #[test]
    fn inline_text_zoom_14_to_72_multiline_grows_monotonically_without_overflow() {
        let sel = ScreenRect::new(60, 40, 860, 760);
        let anchor_x = 180;
        let anchor_y = 220;
        let sample = "这是一段用于验证滚轮从14px连续放大至72px不自动折行的单行办公标注文本 123456";
        let avail_inner_w =
            compute_inline_text_wrap_width(anchor_x, Some(sel), TEXT_MAX_WRAP_WIDTH_PX);
        assert_eq!(
            avail_inner_w,
            crate::screenshot::annotation::TEXT_UNBOUNDED_WRAP_WIDTH_PX
        );

        // Verify exact unbounded parity with committed `Annotation::Text` rendering!
        let committed_origin = (
            (anchor_x + TEXT_EDIT_MARGIN_X_PX) as f32,
            (anchor_y + TEXT_EDIT_PAD_Y_PX) as f32,
        );
        assert_eq!(text_max_width_for_clip(committed_origin, Some(sel)), None);

        let mut prev_w = 0;
        let mut prev_h = 0;
        for fpx in (14..=72).step_by(2) {
            let line_h = measure_font_line_height_styled(fpx, false, false);
            let (out_text, tw, th) = crate::screenshot::annotation::wrap_text_for_annotation(
                sample,
                fpx,
                false,
                false,
                None,
            );
            assert_eq!(out_text, sample, "single-line text must never auto-wrap");
            let b = compute_inline_text_bounds(
                anchor_x,
                anchor_y,
                tw,
                th,
                fpx as f32,
                line_h,
                Some(sel),
                TEXT_MAX_WRAP_WIDTH_PX,
                1.0,
            );
            assert!(
                b.width >= prev_w,
                "editor width must grow monotonically without wrapping: fpx={fpx}, prev_w={prev_w}, w={}",
                b.width
            );
            assert!(
                b.height >= prev_h,
                "editor height must grow monotonically from 14px to 72px: fpx={fpx}, prev_h={prev_h}, h={}",
                b.height
            );
            assert_eq!(b.origin_x, anchor_x);
            assert!(b.origin_y >= sel.top + TEXT_EDIT_EDGE_PAD_PX);
            assert!(b.origin_y + b.height <= sel.bottom - TEXT_EDIT_EDGE_PAD_PX);
            prev_w = b.width;
            prev_h = b.height;
        }
    }

    #[test]
    fn inline_text_unbounded_width_extends_past_selection_and_uses_black_chrome_and_caret() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(60, 60, 500, 320);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.recompute_bars();

        let anchor_x = 120;
        let anchor_y = 120;
        let long_single_line = "超长单行文本测试-绝不触发480像素或选区右边界自动软换行-ABCDEFGHIJKLMNOPQRSTUVWXYZ-0123456789-超长单行文本继续延展";
        let ed = InlineTextEditor::new(
            None,
            anchor_x,
            anchor_y,
            long_single_line,
            ANNOTATION_PALETTE[0], // red text must still render black caret & thin black border
            22.0,
            22.0,
            false,
            false,
            false,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        assert_eq!(ed.layout.lines.len(), 1, "must stay strictly on 1 line");
        assert_eq!(ed.wrapped_display, long_single_line);
        assert_eq!(
            ed.origin_x, anchor_x,
            "left edge must remain anchored instead of shifting left when exceeding selection"
        );
        assert!(
            ed.width > 800,
            "expected >800px unbounded textbox width, got {}",
            ed.width
        );
        assert!(
            ed.origin_x + ed.width > sel.right,
            "textbox should freely extend past selection right edge"
        );

        // Manual Enter splits into 2 explicit lines with no extra soft wrapping.
        let manual_two_line = format!("{long_single_line}\n手动第二行");
        let ed2 = InlineTextEditor::new(
            None,
            anchor_x,
            anchor_y,
            &manual_two_line,
            ANNOTATION_PALETTE[0],
            22.0,
            22.0,
            false,
            false,
            false,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        assert_eq!(ed2.layout.lines.len(), 2, "only manual \\n may split lines");
        assert_eq!(ed2.wrapped_display, manual_two_line);

        // Render empty red-text editor with visible caret -> assert thin black border & black caret.
        let mut ed_caret = InlineTextEditor::new(
            None,
            anchor_x,
            anchor_y,
            "",
            ANNOTATION_PALETTE[0],
            22.0,
            22.0,
            false,
            false,
            false,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        ed_caret.caret_visible = true;
        let bx = ed_caret.origin_x;
        let by = ed_caret.origin_y;
        let bw = ed_caret.width;
        let (cx, cy) = ed_caret.layout.caret_point(ed_caret.visual_caret);
        let caret_px_x = bx + TEXT_EDIT_MARGIN_X_PX + cx;
        let caret_px_y = by + TEXT_EDIT_PAD_Y_PX + cy + ed_caret.line_h / 2;
        state.inline_text = Some(ed_caret);
        state.dirty = true;
        state.render_frame();
        let fw = state.frame_pixmap.width() as usize;
        let data = state.frame_pixmap.data();
        // Top border center pixel must be neutral dark (no high-saturation blue).
        let top_off = (by as usize * fw + (bx + bw / 2) as usize) * 4;
        assert!(
            data[top_off + 2] <= data[top_off].saturating_add(15),
            "inline textbox border must not be blue: rgba={:?}",
            &data[top_off..top_off + 4]
        );
        // Caret center pixel must be dark black (never red from ANNOTATION_PALETTE[0]).
        let caret_off = (caret_px_y as usize * fw + caret_px_x as usize) * 4;
        let cr = data[caret_off];
        let cg = data[caret_off + 1];
        let cb = data[caret_off + 2];
        assert!(
            cr < 40 && cg < 40 && cb < 40,
            "inline textbox caret must be black even for red text: rgb=({cr}, {cg}, {cb})"
        );
        state.inline_text = None;
    }

    #[test]
    fn committed_selection_cache_reuses_and_invalidates_on_key_changes() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(80, 60, 640, 460);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();
        state.history.push(Annotation::Mosaic {
            mode: MosaicMode::Blur,
            brush_radius: 16.0,
            block_size: 10,
            points: vec![(160.0, 160.0), (260.0, 220.0)],
        });
        state.history.push(Annotation::Text {
            origin: (200.0, 280.0),
            content: "缓存复用测试".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 22.0,
            bold: false,
            italic: false,
            outline: false,
        });

        // Initial render builds cache once.
        state.dirty = true;
        state.render_frame();
        assert_eq!(
            state.committed_sel_cache.as_ref().map(|c| c.rebuild_count),
            Some(1)
        );

        // Hover / cursor move / full-frame redraw reuses cache with ZERO rebuilds.
        state.cursor_x = 300;
        state.cursor_y = 200;
        state.request_redraw();
        state.render_frame();
        assert_eq!(
            state.committed_sel_cache.as_ref().map(|c| c.rebuild_count),
            Some(1)
        );

        // Selecting Text excludes it once (1 rebuild), then wheel-resizing / dragging it keeps 0 rebuilds!
        state.select_annotation(1);
        state.dirty = true;
        state.render_frame();
        let after_select = state
            .committed_sel_cache
            .as_ref()
            .expect("cache")
            .rebuild_count;
        assert_eq!(after_select, 2);

        for fs in [26.0, 32.0, 44.0, 56.0] {
            assert!(state.history.set_item_unrecorded(
                1,
                Annotation::Text {
                    origin: (210.0, 280.0),
                    content: "缓存复用测试".to_string(),
                    color: ANNOTATION_PALETTE[0],
                    font_size: fs,
                    bold: false,
                    italic: false,
                    outline: false,
                },
            ));
            state.dirty = true;
            state.render_frame();
            assert_eq!(
                state.committed_sel_cache.as_ref().map(|c| c.rebuild_count),
                Some(after_select),
                "resizing/moving excluded text must not rebuild committed mosaic cache"
            );
        }

        // Changing selection invalidates cache.
        state.selection = Some(ScreenRect::new(100, 70, 620, 450));
        state.dirty = true;
        state.render_frame();
        assert_eq!(
            state.committed_sel_cache.as_ref().map(|c| c.rebuild_count),
            Some(after_select + 1)
        );

        // Adding a new history item invalidates cache.
        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(150, 120, 260, 200),
            color: ANNOTATION_PALETTE[5],
            stroke_width: 3.0,
        });
        state.dirty = true;
        state.render_frame();
        assert_eq!(
            state.committed_sel_cache.as_ref().map(|c| c.rebuild_count),
            Some(after_select + 2)
        );
    }

    #[test]
    fn mousemove_coalescing_keeps_only_latest_position() {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

        let class_w: Vec<u16> = OVERLAY_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        REGISTER_OVERLAY_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(overlay_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_w.as_ptr(),
            };
            RegisterClassW(&wc);
        });
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                class_w.as_ptr(),
                WS_POPUP,
                0,
                0,
                160,
                120,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let pack_lp = |x: i16, y: i16| -> LPARAM {
            ((u16::from_ne_bytes(x.to_ne_bytes()) as usize)
                | ((u16::from_ne_bytes(y.to_ne_bytes()) as usize) << 16)) as LPARAM
        };
        unsafe {
            assert_ne!(PostMessageW(hwnd, WM_MOUSEMOVE, 0, pack_lp(20, 30)), 0);
            assert_ne!(PostMessageW(hwnd, WM_MOUSEMOVE, 0, pack_lp(55, 66)), 0);
            assert_ne!(PostMessageW(hwnd, WM_MOUSEMOVE, 0, pack_lp(123, 98)), 0);
        }
        let coalesced = coalesce_wm_mousemove_lparam(hwnd, pack_lp(1, 2));
        assert_eq!(coalesced, pack_lp(123, 98));
        unsafe {
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn double_click_text_opens_editor_regardless_of_active_tool() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(60, 50, 740, 520);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();
        state.history.push(Annotation::Text {
            origin: (180.0, 200.0),
            content: "随时双击改字".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 22.0,
            bold: false,
            italic: false,
            outline: false,
        });
        let max_w = text_max_width_for_clip((180.0, 200.0), Some(sel));
        let bounds =
            text_annotation_bounds((180.0, 200.0), "随时双击改字", 22.0, false, false, max_w);
        let (tcx, tcy) = bounds.center();

        for tool in [
            None,
            Some(AnnotationTool::Shape),
            Some(AnnotationTool::Arrow),
            Some(AnnotationTool::Pen),
            Some(AnnotationTool::Number),
            Some(AnnotationTool::Text),
            Some(AnnotationTool::Mosaic),
        ] {
            state.active_tool = tool;
            assert_eq!(
                state.resolve_double_click_action(tcx, tcy),
                DoubleClickAction::EditText(0),
                "double-click on text must open editor when active_tool={tool:?}"
            );
        }
        // In Eraser mode, double-click should not hijack erasing to edit text.
        state.active_tool = Some(AnnotationTool::Eraser);
        assert_eq!(
            state.resolve_double_click_action(tcx, tcy),
            DoubleClickAction::None
        );

        // Blank double-click copies only when no tool is active.
        state.active_tool = None;
        assert_eq!(
            state.resolve_double_click_action(500, 380),
            DoubleClickAction::CopyPrimary
        );
        state.active_tool = Some(AnnotationTool::Arrow);
        assert_eq!(
            state.resolve_double_click_action(500, 380),
            DoubleClickAction::None
        );
    }

    #[test]
    fn default_screenshot_filename_uses_rete_prefix() {
        let name = default_screenshot_file_name("20261223170000");
        assert!(name.starts_with("Rete_截图_"));
        assert!(name.ends_with(".png"));
        assert!(!name.contains("Limes"));
    }

    #[test]
    fn text_box_minimal_visual_states_render_cleanly() {
        let w = 800u32;
        let h = 420u32;
        let vbounds = ScreenRect::new(0, 0, w as i32, h as i32);
        let mon = MonitorInfo {
            bounds: vbounds,
            work_area: vbounds,
            dpi: 96,
        };
        let mut base = Pixmap::new(w, h).expect("base");
        base.fill(Color::from_rgba8(248, 250, 252, 255));
        let mut dimmed = Pixmap::new(w, h).expect("dimmed");
        dimmed.fill(Color::from_rgba8(110, 115, 125, 255));
        let capture = DesktopCapture {
            virtual_bounds: vbounds,
            base_pixmap: base,
            dimmed_pixmap: dimmed,
            monitors: vec![mon],
            window_rects: vec![],
        };
        let mut state = OverlayState::new(capture).expect("state");
        let sel = ScreenRect::new(40, 40, 760, 320);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();
        state.history.push(Annotation::Text {
            origin: (80.0, 90.0),
            content: "选中态极细实线边框".to_string(),
            color: ANNOTATION_PALETTE[8],
            font_size: 20.0,
            bold: false,
            italic: false,
            outline: false,
        });
        state.history.push(Annotation::Text {
            origin: (80.0, 160.0),
            content: "悬停态淡边框提示".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 20.0,
            bold: false,
            italic: false,
            outline: false,
        });
        state.select_annotation(0);
        state.hovered_text_index = Some(1);
        let mut ed = InlineTextEditor::new(
            None,
            380,
            90,
            "输入态实时描边 WYSIWYG",
            ANNOTATION_PALETTE[8],
            20.0,
            20.0,
            false,
            false,
            true,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        ed.caret_visible = true;
        state.inline_text = Some(ed);
        state.dirty = true;
        state.render_frame();
        if let Ok(dir) = std::env::var("LIMES_DUMP_VISUAL_CHECK_DIR") {
            let out_path = PathBuf::from(dir).join("visual_text_states_100dpi.png");
            if let Some(parent) = out_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let png = encode_rgba_to_png(state.frame_pixmap.data(), w, h).expect("png");
            std::fs::write(&out_path, png).expect("write text states png");
        }
        // Cleanly drop mock inline editor before OverlayState finishes.
        state.inline_text = None;
    }

    #[test]
    fn selected_annotation_overlay_subbar_sync_nudge_delete_and_clean_export() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(60, 50, 740, 520);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();

        // Add arrow, shape, text, and badge.
        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(100, 90, 260, 190),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.6,
        });
        state.history.push(Annotation::Arrow {
            start: (300.0, 140.0),
            end: (460.0, 210.0),
            color: ANNOTATION_PALETTE[5],
            stroke_width: 5.6,
        });
        state.history.push(Annotation::Text {
            origin: (120.0, 280.0),
            content: "二次编辑文本".to_string(),
            color: ANNOTATION_PALETTE[3],
            font_size: 22.0,
            bold: false,
            italic: false,
            outline: false,
        });
        state.history.push(Annotation::NumberBadge {
            center: (520.0, 180.0),
            number: 1,
            color: ANNOTATION_PALETTE[1],
            radius: 14.0,
        });

        // Selecting an annotation with no active tool opens & syncs the sub-bar automatically.
        state.select_annotation(1);
        assert_eq!(state.color_idx, 5);
        assert!(state.subbar_layout.is_some());

        // Render every selected vector annotation type cleanly (handles & dashed borders).
        for idx in 0..4 {
            state.select_annotation(idx);
            state.dirty = true;
            state.render_frame();
        }

        // Recolor via sub-bar updates both selected annotation and next default color, and is undoable.
        state.select_annotation(1);
        state.handle_subbar_click(SubBarItem::Color(6));
        assert_eq!(state.color_idx, 6);
        assert_eq!(
            state.history.items()[1].color(),
            Some(ANNOTATION_PALETTE[6])
        );

        // Nudge selected arrow right by 10px, then delete it, then undo both cleanly.
        assert!(state.nudge_selected_annotation(10.0, 0.0));
        assert_eq!(
            state.history.items()[1],
            Annotation::Arrow {
                start: (310.0, 140.0),
                end: (470.0, 210.0),
                color: ANNOTATION_PALETTE[6],
                stroke_width: 5.6,
            }
        );
        assert!(state.delete_selected_annotation());
        assert_eq!(state.history.items().len(), 3);
        assert!(state.selected_index.is_none());

        assert!(state.history.undo().is_some());
        assert_eq!(state.history.items().len(), 4);
        assert!(state.history.undo().is_some());
        assert_eq!(
            state.history.items()[1],
            Annotation::Arrow {
                start: (300.0, 140.0),
                end: (460.0, 210.0),
                color: ANNOTATION_PALETTE[6],
                stroke_width: 5.6,
            }
        );
        assert!(state.history.undo().is_some());
        assert_eq!(
            state.history.items()[1].color(),
            Some(ANNOTATION_PALETTE[5])
        );

        // Toggling B/I/A on selected Text updates annotation attributes cleanly & is undoable.
        state.select_annotation(2);
        state.handle_subbar_click(SubBarItem::TextBold);
        state.handle_subbar_click(SubBarItem::TextItalic);
        state.handle_subbar_click(SubBarItem::TextOutline);
        assert!(matches!(
            state.history.items()[2],
            Annotation::Text {
                bold: true,
                italic: true,
                outline: true,
                ..
            }
        ));
        assert!(state.history.undo().is_some());
        assert!(matches!(
            state.history.items()[2],
            Annotation::Text {
                bold: true,
                italic: true,
                outline: false,
                ..
            }
        ));

        // Exported image contains zero selection overlay/handles (matches raw render_final_cropped_rgba).
        state.select_annotation(0);
        let (exported, ew, eh, _) = state.export_current_selection().expect("export");
        let (raw, rw, rh) = render_final_cropped_rgba(
            &state.capture.base_pixmap,
            state.capture.virtual_bounds.left,
            state.capture.virtual_bounds.top,
            sel,
            state.history.items(),
        )
        .expect("raw crop");
        assert_eq!((ew, eh), (rw, rh));
        assert_eq!(exported, raw);
    }

    #[test]
    fn size_badge_and_toolbar_handle_ultra_narrow_and_tiny_monitors() {
        let tiny_mon = MonitorInfo {
            bounds: ScreenRect::new(0, 0, 120, 40),
            work_area: ScreenRect::new(0, 0, 120, 40),
            dpi: 192,
        };
        let sel = ScreenRect::new(10, 5, 110, 35);
        // Must not panic even when monitor is narrower/shorter than badge or toolbar.
        let _ = ToolbarLayout::compute(sel, tiny_mon);

        let mut state = make_synthetic_overlay(vec![]);
        state.render_size_badge(sel, tiny_mon);
    }

    #[test]
    fn double_click_text_rolls_back_accidental_number_and_mosaic_stamps() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(60, 50, 740, 520);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();

        let text_ann = Annotation::Text {
            origin: (180.0, 200.0),
            content: "双击不留垃圾标注".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 22.0,
            bold: false,
            italic: false,
            outline: false,
        };
        state.history.push(text_ann.clone());
        let max_w = text_max_width_for_clip((180.0, 200.0), Some(sel));
        let (tcx, tcy) = text_annotation_bounds(
            (180.0, 200.0),
            "双击不留垃圾标注",
            22.0,
            false,
            false,
            max_w,
        )
        .center();

        // Case 1: Holding Number tool — single-click pushes badge #1, follow-up double-click rolls it back cleanly.
        state.active_tool = Some(AnnotationTool::Number);
        state.push_number_badge_at_click(
            tcx,
            tcy,
            tcx as f32,
            tcy as f32,
            ANNOTATION_PALETTE[0],
            14.0,
        );
        assert_eq!(state.history.items().len(), 2);
        assert_eq!(
            state.resolve_double_click_action(tcx, tcy),
            DoubleClickAction::EditText(0)
        );
        assert!(state.rollback_recent_single_click_if_matching(
            0,
            tcx + 2,
            tcy - 2,
            Instant::now()
        ));
        assert_eq!(state.history.items(), std::slice::from_ref(&text_ann));
        assert!(
            !state.history.can_redo(),
            "redo stack must not retain accidental stamp"
        );
        assert!(state.last_single_click_stamp.is_none());

        // Case 2: Holding Mosaic tool — 1-point dot committed on mouse-up, follow-up double-click rolls it back cleanly.
        state.active_tool = Some(AnnotationTool::Mosaic);
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Mosaic {
            mode: MosaicMode::Pixelate,
            brush_radius: 18.0,
            block_size: 10,
            points: vec![(tcx as f32, tcy as f32)],
        });
        state.handle_left_button_up(tcx, tcy);
        assert_eq!(state.history.items().len(), 2);
        assert_eq!(
            state.resolve_double_click_action(tcx, tcy),
            DoubleClickAction::EditText(0)
        );
        assert!(state.rollback_recent_single_click_if_matching(0, tcx, tcy, Instant::now()));
        assert_eq!(state.history.items(), std::slice::from_ref(&text_ann));
        assert!(
            !state.history.can_redo(),
            "redo stack must not retain accidental mosaic dot"
        );
        assert!(state.last_single_click_stamp.is_none());

        // Case 3: Simulated double-click flow enters text edit selection state with no residual stamp.
        state.active_tool = Some(AnnotationTool::Number);
        state.push_number_badge_at_click(
            tcx,
            tcy,
            tcx as f32,
            tcy as f32,
            ANNOTATION_PALETTE[0],
            14.0,
        );
        let lparam = ((tcy as u16 as usize) << 16) | (tcx as u16 as usize);
        let (vx, vy) = client_to_virtual(&state, lparam as LPARAM);
        if let DoubleClickAction::EditText(hit_idx) = state.resolve_double_click_action(vx, vy) {
            assert!(state.rollback_recent_single_click_if_matching(
                hit_idx,
                vx,
                vy,
                Instant::now()
            ));
            let _ = state.open_inline_text_for_existing(hit_idx);
        } else {
            panic!("expected EditText(0)");
        }
        assert_eq!(state.history.items(), std::slice::from_ref(&text_ann));
        assert_eq!(state.selected_index, Some(0));
        assert!(!state.history.can_redo());
        assert!(state.inline_text.is_some());
        state.cancel_inline_text();

        // Case 4: Stamp outside distance (>8px) or expired (>550ms) is NOT rolled back.
        state.active_tool = Some(AnnotationTool::Number);
        state.push_number_badge_at_click(100, 100, 100.0, 100.0, ANNOTATION_PALETTE[0], 14.0);
        assert!(!state.rollback_recent_single_click_if_matching(0, tcx, tcy, Instant::now()));
        assert_eq!(state.history.items().len(), 2);
        let _ = state.history.undo();
        state.history.clear_redo();

        state.push_number_badge_at_click(
            tcx,
            tcy,
            tcx as f32,
            tcy as f32,
            ANNOTATION_PALETTE[0],
            14.0,
        );
        let later = Instant::now() + Duration::from_millis(600);
        assert!(!state.rollback_recent_single_click_if_matching(0, tcx, tcy, later));
        assert_eq!(state.history.items().len(), 2);
        let _ = state.history.undo();
        state.history.clear_redo();

        // Case 5: Holding Pen (or Highlighter) tool — 1-point dot committed on mouse-up, follow-up
        // double-click on existing text rolls it back cleanly with zero residual 1px dot.
        state.active_tool = Some(AnnotationTool::Pen);
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Pen {
            kind: PenKind::Normal,
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.5,
            points: vec![(tcx as f32, tcy as f32)],
        });
        state.handle_left_button_up(tcx, tcy);
        assert_eq!(state.history.items().len(), 2);
        assert_eq!(
            state.resolve_double_click_action(tcx, tcy),
            DoubleClickAction::EditText(0)
        );
        assert!(state.rollback_recent_single_click_if_matching(0, tcx, tcy, Instant::now()));
        assert_eq!(state.history.items(), std::slice::from_ref(&text_ann));
        assert!(!state.history.can_redo());
        assert!(state.last_single_click_stamp.is_none());
    }

    #[test]
    fn stitched_review_committed_cache_preserves_eraser_stroke() {
        let img_w = 400u32;
        let img_h = 300u32;
        let mut rgba = vec![0u8; (img_w as usize) * (img_h as usize) * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            // Distinct light-slate base color.
            px.copy_from_slice(&[240, 244, 248, 255]);
        }
        let mon = MonitorInfo {
            bounds: ScreenRect::new(0, 0, 800, 600),
            work_area: ScreenRect::new(0, 0, 800, 600),
            dpi: 96,
        };
        let mut state = OverlayState::new_stitched_review(rgba, img_w, img_h, mon, None)
            .expect("stitched review state");
        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Filled,
            rect: ScreenRect::new(100, 80, 260, 200),
            color: RgbaColor::rgb(229, 57, 53),
            stroke_width: 3.0,
        });
        state.history.push(Annotation::Eraser {
            brush_radius: 20.0,
            points: vec![(180.0, 140.0)],
        });
        state.dirty = true;
        state.render_frame();

        let cache = state
            .committed_sel_cache
            .as_ref()
            .expect("committed cache built");
        let idx = (140usize * (cache.pixmap.width() as usize) + 180usize) * 4;
        let erased_px = &cache.pixmap.data()[idx..idx + 4];
        assert_eq!(
            erased_px,
            &[240, 244, 248, 255],
            "stitched review committed cache must restore pristine base pixels under eraser stroke"
        );
    }

    #[test]
    fn selected_annotation_dirty_rect_persists_after_later_eraser_stroke() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(60, 50, 740, 500);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();

        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(120, 100, 320, 240),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.5,
        });
        state.history.push(Annotation::Eraser {
            brush_radius: 16.0,
            points: vec![(150.0, 100.0)],
        });
        state.select_annotation(0);
        assert_eq!(
            state.live_excluded_index(),
            None,
            "annotation followed by eraser stays inside stack cache"
        );

        state.dirty = true;
        state.render_frame();
        // Verify a crisp white/brand handle pixel is drawn at the top-left corner of the shape.
        let idx = (100usize * (state.frame_pixmap.width() as usize) + 120usize) * 4;
        let corner_px = &state.frame_pixmap.data()[idx..idx + 4];
        assert_eq!(
            corner_px,
            &[255, 255, 255, 255],
            "selection resize handle should still be visible at shape corner"
        );
    }

    #[test]
    fn object_eraser_hover_hint_shrinks_tightly_around_target() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(40, 40, 760, 520);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Eraser);
        state.eraser_mode = EraserMode::Object;
        state.recompute_bars();
        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(200, 180, 340, 280),
            color: ANNOTATION_PALETTE[5],
            stroke_width: 3.0,
        });
        state.hovered_eraser_index = Some(0);
        state.dirty = true;
        state.render_frame();

        // Outer padding corner (far from the shape edge) must remain clear of the red tint.
        let dirty_box = state
            .annotation_dirty_rect_local(&state.history.items()[0])
            .expect("dirty box");
        let far_x = (dirty_box.left + 2) as usize;
        let far_y = (dirty_box.top + 2) as usize;
        let far_px =
            &state.frame_pixmap.data()[(far_y * 800 + far_x) * 4..(far_y * 800 + far_x) * 4 + 4];
        assert_eq!(
            far_px[0], far_px[2],
            "shrunk object-eraser hint must not paint crimson tint into outer padding ({far_px:?})"
        );
    }

    #[test]
    fn selection_shrink_move_and_hover_transition_restore_dimmed_backdrop_without_ghosting() {
        let w = 1280u32;
        let h = 900u32;
        let vbounds = ScreenRect::new(0, 0, w as i32, h as i32);
        let mon = MonitorInfo {
            bounds: vbounds,
            work_area: vbounds,
            dpi: 96,
        };
        let mut base = Pixmap::new(w, h).expect("base");
        base.fill(Color::from_rgba8(245, 248, 252, 255));
        let mut dimmed = Pixmap::new(w, h).expect("dimmed");
        dimmed.fill(Color::from_rgba8(72, 80, 96, 255));
        let capture = DesktopCapture {
            virtual_bounds: vbounds,
            base_pixmap: base,
            dimmed_pixmap: dimmed,
            monitors: vec![mon],
            window_rects: vec![ScreenRect::new(120, 80, 920, 680)],
        };
        let mut state = OverlayState::new(capture).expect("state");

        // 1. Start with 800×600 selection and render initial full frame.
        let sel_large = ScreenRect::new(120, 80, 920, 680);
        state.selection = Some(sel_large);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();
        state.dirty = true;
        state.render_frame();

        // 2. Shrink selection to 400×300 and render cleanly.
        let sel_small = ScreenRect::new(120, 80, 520, 380);
        state.selection = Some(sel_small);
        state.recompute_bars();
        state.dirty = true;
        state.render_frame();

        let exclude_small = sel_small.inflate(22);
        let exclude_tb = state
            .toolbar_layout
            .as_ref()
            .expect("tb")
            .bar_rect
            .inflate(24);
        let exclude_badge = state.compute_size_badge_rect(sel_small, mon).1.inflate(14);
        let dimmed_data = state.capture.dimmed_pixmap.data().to_vec();
        let frame_data = state.frame_pixmap.data();
        for y in sel_large.top..sel_large.bottom {
            for x in sel_large.left..sel_large.right {
                if exclude_small.contains(x, y)
                    || exclude_tb.contains(x, y)
                    || exclude_badge.contains(x, y)
                {
                    continue;
                }
                let off = (y as usize * w as usize + x as usize) * 4;
                assert_eq!(
                    &frame_data[off..off + 4],
                    &dimmed_data[off..off + 4],
                    "ghosting pixel after shrink at ({x}, {y})"
                );
            }
        }

        // 3. Translate selection right & down by (180, 120), assert vacated strip is 100% dimmed.
        let sel_moved = sel_small.offset_by(180, 120);
        state.selection = Some(sel_moved);
        state.recompute_bars();
        state.dirty = true;
        state.render_frame();

        let ex_moved = sel_moved.inflate(22);
        let ex_tb2 = state
            .toolbar_layout
            .as_ref()
            .expect("tb2")
            .bar_rect
            .inflate(24);
        let ex_badge2 = state.compute_size_badge_rect(sel_moved, mon).1.inflate(14);
        let frame_moved = state.frame_pixmap.data();
        for y in sel_small.top..sel_small.bottom {
            for x in sel_small.left..sel_small.right {
                if ex_moved.contains(x, y) || ex_tb2.contains(x, y) || ex_badge2.contains(x, y) {
                    continue;
                }
                let off = (y as usize * w as usize + x as usize) * 4;
                assert_eq!(
                    &frame_moved[off..off + 4],
                    &dimmed_data[off..off + 4],
                    "ghosting pixel after move at ({x}, {y})"
                );
            }
        }

        // 4. Transition Hover (large snap rect) -> DraggingSelection (tiny 10×10 drag).
        state.selection = None;
        state.toolbar_layout = None;
        state.subbar_layout = None;
        state.mode = InteractionMode::Hover;
        state.hover_snap_rect = ScreenRect::new(120, 80, 920, 680);
        state.cursor_x = 300;
        state.cursor_y = 200;
        state.dirty = true;
        state.render_frame();

        state.mode = InteractionMode::DraggingSelection {
            start_x: 300,
            start_y: 200,
        };
        let drag_rect = ScreenRect::new(300, 200, 310, 210);
        state.selection = Some(drag_rect);
        state.dirty = true;
        state.render_frame();

        let ex_drag = drag_rect.inflate(24);
        let ex_mag = state.active_magnifier_dirty_local().unwrap_or_default();
        let ex_badge3 = state.compute_size_badge_rect(drag_rect, mon).1.inflate(14);
        let frame_drag = state.frame_pixmap.data();
        for y in 80..680 {
            for x in 120..920 {
                if ex_drag.contains(x, y) || ex_mag.contains(x, y) || ex_badge3.contains(x, y) {
                    continue;
                }
                let off = (y as usize * w as usize + x as usize) * 4;
                assert_eq!(
                    &frame_drag[off..off + 4],
                    &dimmed_data[off..off + 4],
                    "ghosting pixel after Hover -> DraggingSelection at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn transparent_inline_textbox_interior_matches_committed_cache_with_external_delete_button() {
        let w = 800u32;
        let h = 420u32;
        let vbounds = ScreenRect::new(0, 0, w as i32, h as i32);
        let mon = MonitorInfo {
            bounds: vbounds,
            work_area: vbounds,
            dpi: 96,
        };
        let mut base = Pixmap::new(w, h).expect("base");
        // Distinct non-white, non-slate gradient checkerboard so any solid fill fails immediately.
        for y in 0..h {
            for x in 0..w {
                let c = if ((x / 16) + (y / 16)) % 2 == 0 {
                    Color::from_rgba8(34, 139, 98, 255)
                } else {
                    Color::from_rgba8(217, 119, 6, 255)
                };
                let idx = (y as usize * w as usize + x as usize) * 4;
                let px = base.data_mut();
                px[idx] = (c.red() * 255.0).round() as u8;
                px[idx + 1] = (c.green() * 255.0).round() as u8;
                px[idx + 2] = (c.blue() * 255.0).round() as u8;
                px[idx + 3] = 255;
            }
        }
        let mut dimmed = Pixmap::new(w, h).expect("dimmed");
        dimmed.fill(Color::from_rgba8(40, 45, 55, 255));
        let capture = DesktopCapture {
            virtual_bounds: vbounds,
            base_pixmap: base,
            dimmed_pixmap: dimmed,
            monitors: vec![mon],
            window_rects: vec![],
        };
        let mut state = OverlayState::new(capture).expect("state");
        let sel = ScreenRect::new(40, 40, 760, 340);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.recompute_bars();

        let ed_x = 180;
        let ed_y = 120;
        let ed_w = 140;
        let ed_h = 44;
        let mut ed = InlineTextEditor::new(
            None,
            ed_x,
            ed_y,
            "",
            ANNOTATION_PALETTE[7],
            22.0,
            22.0,
            false,
            false,
            false,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        ed.origin_x = ed_x;
        ed.origin_y = ed_y;
        ed.width = ed_w;
        ed.height = ed_h;
        ed.caret_visible = false;
        state.inline_text = Some(ed);

        state.dirty = true;
        state.render_frame();

        let cache = state
            .committed_sel_cache
            .as_ref()
            .expect("committed_sel_cache populated");
        let frame_data = state.frame_pixmap.data();
        let cache_data = cache.pixmap.data();
        let cw = cache.pixmap.width() as usize;
        for y in (ed_y + 3)..(ed_y + ed_h - 3) {
            for x in (ed_x + 3)..(ed_x + ed_w - 3) {
                let fo = (y as usize * w as usize + x as usize) * 4;
                let co = ((y - cache.local_rect.top) as usize * cw
                    + (x - cache.local_rect.left) as usize)
                    * 4;
                assert_eq!(
                    &frame_data[fo..fo + 4],
                    &cache_data[co..co + 4],
                    "inline textbox interior pixel at ({x}, {y}) must match committed_sel_cache cleanly"
                );
            }
        }
        state.inline_text = None;
    }

    #[test]
    fn inline_text_live_pixels_match_committed_annotation_zero_shift() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(40, 40, 760, 480);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.recompute_bars();

        let content = "所见即所得 WYSIWYG 中英文混排与自动折行测试 1234567890";
        let anchor_x = 180;
        let anchor_y = 140;
        let mut ed = InlineTextEditor::new(
            None,
            anchor_x,
            anchor_y,
            content,
            ANNOTATION_PALETTE[0],
            22.0,
            22.0,
            true,
            true,
            true,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        let ed_origin_x = ed.origin_x;
        let ed_origin_y = ed.origin_y;
        let ed_w = ed.width;
        let ed_h = ed.height;
        ed.caret_visible = false;
        let ann_origin = (
            (ed_origin_x + TEXT_EDIT_MARGIN_X_PX) as f32,
            (ed_origin_y + TEXT_EDIT_PAD_Y_PX) as f32,
        );
        ed.ann_origin = ann_origin;

        // Verify live editor content dimensions match `text_annotation_bounds` exactly.
        let committed_max_w = text_max_width_for_clip(ann_origin, Some(sel));
        let committed_bounds =
            text_annotation_bounds(ann_origin, content, 22.0, true, true, committed_max_w);
        assert_eq!(committed_bounds.left, ed_origin_x);
        assert_eq!(committed_bounds.top, ed_origin_y);
        assert!(ed_w >= committed_bounds.width());
        assert!(ed_h >= committed_bounds.height());

        state.inline_text = Some(ed);
        state.dirty = true;
        state.render_frame();
        let live_frame = state.frame_pixmap.data().to_vec();

        // Commit and re-render with no selection chrome so only committed annotation text pixels remain.
        state.commit_inline_text();
        state.selected_index = None;
        state.hovered_text_index = None;
        state.dirty = true;
        state.render_frame();
        let committed_frame = state.frame_pixmap.data();

        // Strictly interior region inside the selection (excluding the 1px thin black textbox
        // border and the selection border where committed annotations are cropped to `sel`) must
        // be pixel-identical.
        let fw = state.frame_pixmap.width() as usize;
        let x_end = (ed_origin_x + ed_w - 2).min(sel.right - 2);
        let y_end = (ed_origin_y + ed_h - 2).min(sel.bottom - 2);
        for y in (ed_origin_y + 2)..y_end {
            for x in (ed_origin_x + 2)..x_end {
                let off = (y as usize * fw + x as usize) * 4;
                assert_eq!(
                    &live_frame[off..off + 4],
                    &committed_frame[off..off + 4],
                    "live vs committed pixel mismatch at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn inline_text_overflow_inside_short_selection_never_bleeds_outside_box() {
        let mut state = make_synthetic_overlay(vec![]);
        // Short 320×90 selection forces vertical overflow for 8 lines of text.
        let sel = ScreenRect::new(120, 80, 440, 170);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.recompute_bars();

        let lines = (1..=8)
            .map(|i| format!("第{i}行溢出裁剪测试"))
            .collect::<Vec<_>>()
            .join("\n");
        let ed = InlineTextEditor::new(
            None,
            sel.left + TEXT_EDIT_EDGE_PAD_PX,
            sel.top + TEXT_EDIT_EDGE_PAD_PX,
            &lines,
            ANNOTATION_PALETTE[0],
            20.0,
            20.0,
            false,
            false,
            true,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        assert!(ed.layout.content_size().1 > ed.inner_viewport_height());
        assert!(ed.vertical_scroll_y() > 0);
        let box_bottom = ed.origin_y + ed.height;
        let box_left = ed.origin_x;
        let box_right = ed.origin_x + ed.width;
        let tb_rect = state.toolbar_layout.as_ref().map(|t| t.bar_rect);
        let sb_rect = state.subbar_layout.as_ref().map(|s| s.bar_rect);
        state.inline_text = Some(ed);

        state.dirty = true;
        state.render_frame();

        let fw = state.frame_pixmap.width() as usize;
        let fh = state.frame_pixmap.height() as i32;
        let frame_data = state.frame_pixmap.data();
        let dimmed_data = state.capture.dimmed_pixmap.data();
        let probe_y_start = box_bottom + 6;
        let mut checked = 0usize;
        for y in probe_y_start..(probe_y_start + 120).min(fh) {
            for x in box_left..box_right {
                // Skip selection bottom resize handles (located around sel.bottom ± 6px) and floating bars.
                let near_bottom_handle = (y - sel.bottom).abs() <= 6
                    && ResizeHandle::ALL
                        .iter()
                        .any(|h| {
                            let (hx, hy) = h.anchor_point(sel);
                            (x - hx).abs() <= 6 && (y - hy).abs() <= 6
                        });
                if near_bottom_handle
                    || tb_rect.is_some_and(|r| r.inflate(24).contains(x, y))
                    || sb_rect.is_some_and(|r| r.inflate(24).contains(x, y))
                {
                    continue;
                }
                let off = (y as usize * fw + x as usize) * 4;
                assert_eq!(
                    &frame_data[off..off + 4],
                    &dimmed_data[off..off + 4],
                    "overflow bleed detected at ({x}, {y}) below editor bottom {box_bottom}"
                );
                checked += 1;
            }
        }
        assert!(
            checked > 0,
            "expected unobstructed dimmed pixels below editor box to verify zero bleed"
        );
    }

    #[test]
    fn text_corner_handle_drag_font_dropdown_and_toolbar_blank_click_absorption() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(40, 40, 760, 500);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.history.push(Annotation::Text {
            origin: (140.0, 120.0),
            content: "调号测试文本".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 20.0,
            bold: false,
            italic: false,
            outline: false,
        });
        state.select_annotation(0);

        // 1. All 4 corner handles of Annotation::Text hit accurately.
        let clip = state.annotation_clip_rect();
        let bounds = text_annotation_bounds(
            (140.0, 120.0),
            "调号测试文本",
            20.0,
            false,
            false,
            text_max_width_for_clip((140.0, 120.0), clip),
        );
        for corner in [
            ResizeHandle::NorthWest,
            ResizeHandle::NorthEast,
            ResizeHandle::SouthEast,
            ResizeHandle::SouthWest,
        ] {
            let (hx, hy) = corner.anchor_point(bounds);
            assert_eq!(
                hit_test_annotation_handle_with_clip(
                    &state.history.items()[0],
                    hx as f32,
                    hy as f32,
                    7.5,
                    clip,
                ),
                Some(AnnotationHandle::TextCorner(corner))
            );
        }

        // 2. Clicking sub-bar font size value pill opens dropdown menu.
        let sb = state.subbar_layout.clone().expect("subbar");
        let vr = sb.value_rect.expect("font size value_rect");
        let (vcx, vcy) = vr.center();
        assert!(state.handle_left_button_down_ui_hit(vcx, vcy));
        assert!(state.font_dropdown_open);

        // 3. Clicking preset 36px inside dropdown applies size immediately and closes menu.
        let (_, items) = state.font_dropdown_layout().expect("dropdown layout");
        let (_, rect_36) = items
            .into_iter()
            .find(|(sz, _)| (*sz - 36.0).abs() < 0.1)
            .expect("36px preset");
        let (p36x, p36y) = rect_36.center();
        assert!(state.handle_left_button_down_ui_hit(p36x, p36y));
        assert!(!state.font_dropdown_open);
        assert!((state.tool_sizes.font_size_dp - 36.0).abs() < 1e-4);
        match &state.history.items()[0] {
            Annotation::Text { font_size, .. } => assert!((*font_size - 36.0).abs() < 1e-4),
            other => panic!("expected Text annotation, got {other:?}"),
        }

        // 4. Blank padding / divider clicks inside toolbar & sub-bar are strictly absorbed.
        let tb = state.toolbar_layout.clone().expect("toolbar");
        let (tb_div_x, tb_div_y, _) = tb.dividers[0];
        assert!(state.handle_left_button_down_ui_hit(tb_div_x, tb_div_y));
        assert!(state.handle_left_button_down_ui_hit(tb.bar_rect.left + 2, tb.bar_rect.top + 2));
        assert_eq!(state.selected_index, Some(0));

        let (sb_div_x, sb_div_y, _) = sb.dividers[0];
        assert!(state.handle_left_button_down_ui_hit(sb_div_x, sb_div_y));
        assert!(state.handle_left_button_down_ui_hit(sb.bar_rect.left + 2, sb.bar_rect.top + 2));
        assert_eq!(state.selected_index, Some(0));
    }

    #[test]
    fn unannotated_selection_direct_blits_base_without_allocating_cache() {
        let mut state = make_synthetic_overlay(vec![]);
        let sel = ScreenRect::new(80, 60, 600, 420);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();
        state.dirty = true;
        state.render_frame();

        // With no annotations/draft/inline editor, committed_sel_cache must remain None (zero Pixmap alloc).
        assert!(state.committed_sel_cache.is_none());

        // Resize & move selection repeatedly — still zero cache allocation, pixels match base_pixmap.
        for next_sel in [
            ScreenRect::new(100, 80, 480, 340),
            ScreenRect::new(160, 120, 540, 380),
        ] {
            state.selection = Some(next_sel);
            state.recompute_bars();
            state.dirty = true;
            state.render_frame();
            assert!(state.committed_sel_cache.is_none());

            let (cx, cy) = next_sel.center();
            let off = (cy as usize * 800 + cx as usize) * 4;
            assert_eq!(
                &state.frame_pixmap.data()[off..off + 4],
                &state.capture.base_pixmap.data()[off..off + 4],
                "direct base blit must match base_pixmap at selection center ({cx}, {cy})"
            );
        }
    }

    #[test]
    fn tooltip_avoids_subbar_and_magnifier_shift_toggles_hex_rgb() {
        let mut state = make_synthetic_overlay(vec![]);
        // 1. Sub-bar below main toolbar (selection in upper half) -> tooltip placed ABOVE toolbar.
        state.selection = Some(ScreenRect::new(60, 80, 740, 260));
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.recompute_bars();
        let tb = state.toolbar_layout.clone().expect("tb");
        let sb = state.subbar_layout.clone().expect("sb");
        assert!(sb.pointer_on_top, "subbar should sit below toolbar");
        let btn = tb.button_rect(ToolbarAction::ToolText).expect("text btn");
        let tt_above = state.compute_tooltip_rect(ToolbarAction::ToolText.tooltip(), btn, tb.scale);
        assert!(
            tt_above.intersect(sb.bar_rect).is_empty(),
            "tooltip {tt_above:?} must not overlap subbar {sb:?}"
        );
        assert!(tt_above.bottom <= tb.bar_rect.top);

        // 2. Sub-bar above main toolbar (selection near bottom edge) -> tooltip placed BELOW toolbar.
        state.selection = Some(ScreenRect::new(60, 320, 740, 580));
        state.recompute_bars();
        let tb2 = state.toolbar_layout.clone().expect("tb2");
        let sb2 = state.subbar_layout.clone().expect("sb2");
        assert!(
            !sb2.pointer_on_top,
            "subbar should sit above toolbar near bottom edge"
        );
        let btn2 = tb2.button_rect(ToolbarAction::ToolText).expect("text btn2");
        let tt_below =
            state.compute_tooltip_rect(ToolbarAction::ToolText.tooltip(), btn2, tb2.scale);
        assert!(
            tt_below.intersect(sb2.bar_rect).is_empty(),
            "tooltip {tt_below:?} must not overlap upper subbar {sb2:?}"
        );

        // 3. Magnifier renders cleanly in both HEX and RGB modes.
        state.selection = None;
        state.toolbar_layout = None;
        state.subbar_layout = None;
        state.mode = InteractionMode::Hover;
        state.cursor_x = 240;
        state.cursor_y = 180;
        state.magnifier_rgb_mode = false;
        state.dirty = true;
        state.render_frame();
        state.magnifier_rgb_mode = true;
        state.dirty = true;
        state.render_frame();
    }

    #[test]
    fn gpu_overlay_renders_selection_resize_magnifier_and_black_border_without_panic() {
        let _com = ComApartmentGuard::init();
        let class_w: Vec<u16> = OVERLAY_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        REGISTER_OVERLAY_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(overlay_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_w.as_ptr(),
            };
            RegisterClassW(&wc);
        });

        let mut state = Box::new(make_synthetic_overlay(vec![ScreenRect::new(80, 60, 520, 420)]));
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                class_w.as_ptr(),
                WS_POPUP,
                0,
                0,
                800,
                600,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        state.hwnd = hwnd;
        let state_ptr = (&mut *state) as *mut OverlayState;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        // 1. Hover mode with magnifier (Hardware or WARP).
        state.gpu_renderer = Some(OverlayGpuRenderer::new(hwnd, &state.capture).expect("gpu init"));
        let backend = state.gpu_renderer.as_ref().unwrap().backend();
        assert!(matches!(
            backend,
            super::super::gpu_d2d::GpuBackendKind::Hardware
                | super::super::gpu_d2d::GpuBackendKind::Warp
        ));
        state.mode = InteractionMode::Hover;
        state.cursor_x = 120;
        state.cursor_y = 90;
        state.hover_snap_rect = ScreenRect::new(80, 60, 520, 420);
        state.render_gpu_with_recovery(0).expect("hover gpu frame");

        // 2. Drag/select + repeated resizes + magnifier + toolbar.
        let sel1 = ScreenRect::new(100, 80, 460, 340);
        state.selection = Some(sel1);
        state.mode = InteractionMode::ResizingSelection {
            handle: ResizeHandle::SouthEast,
            orig_rect: sel1,
        };
        for (rx, ry) in [(480, 360), (540, 410), (360, 290), (620, 440)] {
            state.selection = Some(ScreenRect::new(100, 80, rx, ry));
            state.cursor_x = rx;
            state.cursor_y = ry;
            state.recompute_bars();
            state
                .render_gpu_with_recovery(0)
                .expect("resize gpu frame");
        }

        // 3. Ready mode with toolbar, sub-bar, font dropdown, annotation, inline text, HUD, toast.
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.font_dropdown_open = true;
        state.hovered_action = Some(ToolbarAction::CopyPrimary);
        state.history.push(Annotation::Shape {
            kind: ShapeKind::Rect,
            style: ShapeStyle::Outline,
            rect: ScreenRect::new(140, 120, 300, 220),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.0,
        });
        state.select_annotation(0);
        state.show_size_hud("字号 20 px".to_string());
        state.toast_message = Some(("测试提示".to_string(), Instant::now() + Duration::from_secs(2)));
        state.recompute_bars();
        state
            .render_gpu_with_recovery(0)
            .expect("full toolbar+ann+hud gpu frame");

        // Also assert thin black border on the reference software render path.
        state.dirty = true;
        state.render_frame();
        let border_px = state.frame_pixmap.pixel(619, 200).expect("border pixel");
        assert_eq!(
            (border_px.red(), border_px.green(), border_px.blue()),
            (0, 0, 0),
            "selection border must remain crisp 1px black"
        );

        // 4. Clean teardown via Escape releases GPU renderer and posts WM_QUIT.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                WM_KEYDOWN,
                VK_ESCAPE as WPARAM,
                0,
            );
            // First Esc clears selected_index; second closes? Wait: font_dropdown -> deselect -> close.
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                WM_KEYDOWN,
                VK_ESCAPE as WPARAM,
                0,
            );
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                WM_KEYDOWN,
                VK_ESCAPE as WPARAM,
                0,
            );
        }
        assert!(state.gpu_renderer.is_none());
        assert!(state.hwnd.is_null());
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        unsafe {
            let _ = PeekMessageW(
                &mut msg,
                std::ptr::null_mut(),
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                PM_REMOVE,
            );
        }
    }

    #[test]
    fn hover_mode_draws_no_positioning_lines() {
        let w = 3840u32;
        let h = 2160u32;
        let vbounds = ScreenRect::new(0, 0, w as i32, h as i32);
        let mon = MonitorInfo {
            bounds: vbounds,
            work_area: vbounds,
            dpi: 144,
        };
        let mut base = Pixmap::new(w, h).expect("4k base");
        base.fill(Color::from_rgba8(240, 244, 248, 255));
        let mut dimmed = Pixmap::new(w, h).expect("4k dimmed");
        dimmed.fill(Color::from_rgba8(130, 134, 140, 255));
        let capture = DesktopCapture {
            virtual_bounds: vbounds,
            base_pixmap: base,
            dimmed_pixmap: dimmed,
            monitors: vec![mon],
            window_rects: vec![ScreenRect::new(200, 200, 2400, 1600)],
        };
        let mut state = OverlayState::new(capture).expect("4k state");
        state.mode = InteractionMode::Hover;
        state.cursor_x = 800;
        state.cursor_y = 600;
        state.hover_snap_rect = ScreenRect::new(200, 200, 2400, 1600);
        state.dirty = true;
        state.render_frame();

        // Confirm no full-screen positioning guide line is drawn far away from the cursor/magnifier.
        let far_guide_probe = state
            .frame_pixmap
            .pixel(3000, 600)
            .expect("far horizontal probe");
        assert_eq!(
            (
                far_guide_probe.red(),
                far_guide_probe.green(),
                far_guide_probe.blue()
            ),
            (130, 134, 140),
            "hover mode must not draw horizontal positioning guide lines"
        );
        let far_v_probe = state
            .frame_pixmap
            .pixel(800, 1900)
            .expect("far vertical probe");
        assert_eq!(
            (far_v_probe.red(), far_v_probe.green(), far_v_probe.blue()),
            (130, 134, 140),
            "hover mode must not draw vertical positioning guide lines"
        );
    }

    #[test]
    fn selection_border_is_thin_black_and_resize_or_drag_leaves_zero_trails() {
        let mut state = make_synthetic_overlay(vec![]);
        let base_rgb = (240u8, 244u8, 248u8);
        let dimmed_rgb = (130u8, 134u8, 140u8);
        state.capture.base_pixmap.fill(Color::from_rgba8(
            base_rgb.0,
            base_rgb.1,
            base_rgb.2,
            255,
        ));
        state.capture.dimmed_pixmap.fill(Color::from_rgba8(
            dimmed_rgb.0,
            dimmed_rgb.1,
            dimmed_rgb.2,
            255,
        ));

        let sel1 = ScreenRect::new(100, 80, 500, 380);
        state.selection = Some(sel1);
        state.mode = InteractionMode::Ready;
        state.cursor_x = 10;
        state.cursor_y = 10;
        state.recompute_bars();
        state.dirty = true;
        state.render_frame();

        // Confirm selection border is crisp thin black (not blue).
        let border_px = state.frame_pixmap.pixel(499, 200).expect("border pixel");
        assert_eq!(
            (border_px.red(), border_px.green(), border_px.blue()),
            (0, 0, 0),
            "selection border must be crisp black"
        );

        // Grow selection right & bottom across multiple steps — old inner edges must revert to base_rgb.
        for step in [516, 532, 560] {
            let next = ScreenRect::new(100, 80, step, 380 + (step - 500) / 2);
            state.selection = Some(next);
            state.mode = InteractionMode::ResizingSelection {
                handle: ResizeHandle::SouthEast,
                orig_rect: sel1,
            };
            state.cursor_x = 10;
            state.cursor_y = 10;
            state.recompute_bars();
            state.request_redraw();
            state.render_frame();
        }
        for old_x in [499u32, 515, 531] {
            let px = state.frame_pixmap.pixel(old_x, 200).expect("old edge");
            assert_eq!(
                (px.red(), px.green(), px.blue()),
                base_rgb,
                "stale border trail remained at x={old_x} after resizing right"
            );
        }
        for old_y in [379u32, 387, 395] {
            let px = state.frame_pixmap.pixel(250, old_y).expect("old edge y");
            assert_eq!(
                (px.red(), px.green(), px.blue()),
                base_rgb,
                "stale border trail remained at y={old_y} after resizing bottom"
            );
        }

        // Drag/translate selection down-right — old top/left edges (now outside) must be dimmed,
        // and old bottom/right edges (if inside) must be base_rgb.
        let before_drag = state.selection.expect("sel before drag");
        let after_drag = before_drag.offset_by(24, 18);
        state.selection = Some(after_drag);
        state.mode = InteractionMode::MovingSelection {
            last_x: 300,
            last_y: 250,
        };
        state.recompute_bars();
        state.request_redraw();
        state.render_frame();
        let old_left = state
            .frame_pixmap
            .pixel(before_drag.left as u32, 240)
            .expect("old left");
        assert_eq!(
            (old_left.red(), old_left.green(), old_left.blue()),
            dimmed_rgb,
            "old left border must restore to dimmed backdrop after moving right"
        );
        let old_top = state
            .frame_pixmap
            .pixel(300, before_drag.top as u32)
            .expect("old top");
        assert_eq!(
            (old_top.red(), old_top.green(), old_top.blue()),
            dimmed_rgb,
            "old top border must restore to dimmed backdrop after moving down"
        );

        // Drag/translate selection up-left so old right/bottom sit inside new selection.
        let before_drag2 = after_drag;
        let after_drag2 = before_drag2.offset_by(-20, -16);
        state.selection = Some(after_drag2);
        state.recompute_bars();
        state.request_redraw();
        state.render_frame();
        let old_right = state
            .frame_pixmap
            .pixel((before_drag2.right - 1) as u32, 240)
            .expect("old right");
        assert_eq!(
            (old_right.red(), old_right.green(), old_right.blue()),
            dimmed_rgb,
            "old right border must restore to dimmed backdrop after moving left"
        );

        // Confirm moving by +6px horizontally puts the old right edge inside the new selection
        // and still restores it to `base_rgb` instead of leaving a ghost trail.
        let before_drag3 = after_drag2;
        let after_drag3 = ScreenRect::new(
            before_drag3.left + 6,
            before_drag3.top,
            before_drag3.right + 12,
            before_drag3.bottom,
        );
        state.selection = Some(after_drag3);
        state.recompute_bars();
        state.request_redraw();
        state.render_frame();
        let inner_old_right = state
            .frame_pixmap
            .pixel((before_drag3.right - 1) as u32, 240)
            .expect("old inner right");
        assert_eq!(
            (inner_old_right.red(), inner_old_right.green(), inner_old_right.blue()),
            base_rgb,
            "old right edge inside new selection must restore cleanly to base pixels"
        );
        let new_left_inside_old = state
            .frame_pixmap
            .pixel(after_drag3.left as u32, 240)
            .expect("new inner left");
        assert_eq!(
            (
                new_left_inside_old.red(),
                new_left_inside_old.green(),
                new_left_inside_old.blue()
            ),
            (0, 0, 0),
            "new left border inside old selection must draw cleanly"
        );
    }

    #[test]
    fn overlay_finish_with_escape_exits_and_reopens_cleanly() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            PM_REMOVE, PeekMessageW, SendMessageW, WM_QUIT,
        };

        let _com = ComApartmentGuard::init();
        let class_w: Vec<u16> = OVERLAY_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let title_w: Vec<u16> = "Limes Test Overlay\0".encode_utf16().collect();
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        REGISTER_OVERLAY_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(overlay_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_w.as_ptr(),
            };
            RegisterClassW(&wc);
        });

        for session in 1..=3 {
            let mut state = Box::new(make_synthetic_overlay(vec![]));
            let state_ptr = (&mut *state) as *mut OverlayState;
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class_w.as_ptr(),
                    title_w.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    800,
                    600,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                )
            };
            assert!(
                !hwnd.is_null(),
                "session {session}: failed to create overlay hwnd"
            );
            state.hwnd = hwnd;
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
            }

            // Initialize real GPU renderer, render initial frame + selection resize frame.
            state.gpu_renderer =
                Some(OverlayGpuRenderer::new(hwnd, &state.capture).expect("gpu init"));
            state
                .render_gpu_with_recovery(0)
                .expect("initial GPU frame");
            let sel = ScreenRect::new(60, 50, 420, 320);
            state.selection = Some(sel);
            state.mode = InteractionMode::Ready;
            state.recompute_bars();
            state
                .render_gpu_with_recovery(0)
                .expect("selection GPU frame");

            // Sessions 1 & 2 cancel via Esc; session 3 commits normally via Enter (CopyImage).
            let key = if session < 3 { VK_ESCAPE } else { VK_RETURN };
            unsafe {
                SendMessageW(hwnd, WM_KEYDOWN, key as WPARAM, 0);
            }
            assert!(
                state.gpu_renderer.is_none(),
                "session {session}: WM_DESTROY must release GPU renderer before exit"
            );
            assert!(
                state.hwnd.is_null(),
                "session {session}: WM_DESTROY did not run and clear state.hwnd (outcome={:?}, pending_destroy={})",
                state.outcome,
                state.pending_destroy
            );
            if session < 3 {
                assert!(
                    matches!(state.outcome, Some(OverlayOutcome::Cancelled)),
                    "session {session}: expected Cancelled outcome"
                );
            } else {
                assert!(
                    matches!(state.outcome, Some(OverlayOutcome::CopyImage { .. })),
                    "session {session}: expected CopyImage outcome on Enter commit"
                );
            }
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            let got_quit =
                unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), WM_QUIT, WM_QUIT, PM_REMOVE) };
            assert_ne!(
                got_quit, 0,
                "session {session}: WM_QUIT must be posted so GetMessageW exits and releases CAPTURE_IN_PROGRESS"
            );
        }
    }

    #[test]
    fn text_corner_transform_preview_refines_to_exact_on_release() {
        let mut state = make_synthetic_overlay(vec![]);
        let orig_text = Annotation::Text {
            origin: (180.0, 140.0),
            content: "缩放预览测试".to_string(),
            color: ANNOTATION_PALETTE[0],
            font_size: 20.0,
            bold: false,
            italic: false,
            outline: true,
        };
        state.selection = Some(ScreenRect::new(40, 40, 760, 520));
        state.history.push(orig_text.clone());
        state.select_annotation(0);
        state.mode = InteractionMode::Ready;
        state.recompute_bars();
        state.dirty = true;
        state.render_frame();

        let before = state.history.snapshot();
        state.mode = InteractionMode::DraggingAnnotationHandle {
            index: 0,
            handle: AnnotationHandle::TextCorner(ResizeHandle::SouthEast),
            orig: orig_text,
            before_snapshot: before,
        };
        let _ = state.history.set_item_unrecorded(
            0,
            Annotation::Text {
                origin: (180.0, 140.0),
                content: "缩放预览测试".to_string(),
                color: ANNOTATION_PALETTE[0],
                font_size: 36.0,
                bold: false,
                italic: false,
                outline: true,
            },
        );
        state.dirty = true;
        state.render_frame();
        assert!(
            state
                .active_text_transform_hint(0, &state.history.items()[0])
                .is_some()
        );

        state.handle_left_button_up(400, 260);
        assert_eq!(state.mode, InteractionMode::Ready);
        assert!(
            state
                .active_text_transform_hint(0, &state.history.items()[0])
                .is_none()
        );
    }

    #[test]
    fn gpu_overlay_renders_inline_text_and_vector_scaled_text_corner_without_cpu_upload() {
        let _com = ComApartmentGuard::init();
        let class_w: Vec<u16> = OVERLAY_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        REGISTER_OVERLAY_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(overlay_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_w.as_ptr(),
            };
            RegisterClassW(&wc);
        });

        let mut state = Box::new(make_synthetic_overlay(vec![]));
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                class_w.as_ptr(),
                WS_POPUP,
                0,
                0,
                800,
                600,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        state.hwnd = hwnd;
        let state_ptr = (&mut *state) as *mut OverlayState;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        state.gpu_renderer = Some(OverlayGpuRenderer::new(hwnd, &state.capture).expect("gpu init"));
        let sel = ScreenRect::new(60, 60, 740, 500);
        state.selection = Some(sel);
        state.mode = InteractionMode::Ready;
        state.active_tool = Some(AnnotationTool::Text);
        state.recompute_bars();

        // 1. Live inline text editor draws directly via IDWriteTextLayout on GPU (zero Pixmap).
        let ed = InlineTextEditor::new(
            None,
            160,
            140,
            "GPU 矢量直绘 😀\n第二行测试",
            ANNOTATION_PALETTE[0],
            22.0,
            22.0,
            true,
            true,
            true,
            Some(sel),
            TEXT_MAX_WRAP_WIDTH_PX,
            1.0,
        );
        state.inline_text = Some(ed);
        state.render_gpu_with_recovery(0).expect("inline gpu frame");
        assert_eq!(
            state.gpu_renderer.as_ref().unwrap().text_cache_state(),
            (true, false, false)
        );

        // Moving the inline text box reuses the cached IDWriteTextLayout cleanly.
        if let Some(ed) = state.inline_text.as_mut() {
            ed.origin_x += 24;
            ed.origin_y += 18;
        }
        state
            .render_gpu_with_recovery(0)
            .expect("dragged inline gpu frame");
        assert_eq!(
            state.gpu_renderer.as_ref().unwrap().text_cache_state(),
            (true, false, false)
        );

        // 2. Commit text and drag a TextCorner handle -> pure GPU vector scaling (live_ann_cache stays None).
        state.commit_inline_text();
        assert_eq!(state.history.items().len(), 1);
        state.select_annotation(0);
        let orig_text = state.history.items()[0].clone();
        let before = state.history.snapshot();
        state.mode = InteractionMode::DraggingAnnotationHandle {
            index: 0,
            handle: AnnotationHandle::TextCorner(ResizeHandle::SouthEast),
            orig: orig_text.clone(),
            before_snapshot: before,
        };
        for target_fs in [30.0_f32, 44.0, 26.0] {
            if let Annotation::Text {
                origin,
                content,
                color,
                bold,
                italic,
                outline,
                ..
            } = orig_text.clone()
            {
                let _ = state.history.set_item_unrecorded(
                    0,
                    Annotation::Text {
                        origin,
                        content,
                        color,
                        font_size: target_fs,
                        bold,
                        italic,
                        outline,
                    },
                );
            }
            state
                .render_gpu_with_recovery(0)
                .expect("vector scaled text corner gpu frame");
            assert_eq!(
                state.gpu_renderer.as_ref().unwrap().text_cache_state(),
                (false, true, false)
            );
        }

        // Release returns to exact selected layout and clears the transient scaled layout cache.
        state.handle_left_button_up(400, 260);
        state
            .render_gpu_with_recovery(0)
            .expect("post-release exact gpu frame");
        assert_eq!(
            state.gpu_renderer.as_ref().unwrap().text_cache_state(),
            (false, false, true)
        );

        // First Escape deselects annotation -> live_ann_cache clears; second Escape exits cleanly.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                WM_KEYDOWN,
                VK_ESCAPE as WPARAM,
                0,
            );
        }
        state
            .render_gpu_with_recovery(0)
            .expect("post-deselect gpu frame");
        assert_eq!(
            state.gpu_renderer.as_ref().unwrap().text_cache_state(),
            (false, false, false)
        );
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                WM_KEYDOWN,
                VK_ESCAPE as WPARAM,
                0,
            );
        }
        assert!(state.gpu_renderer.is_none());
        assert!(state.hwnd.is_null());
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        unsafe {
            let _ = PeekMessageW(
                &mut msg,
                std::ptr::null_mut(),
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                PM_REMOVE,
            );
        }
    }
}
