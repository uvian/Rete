//! Pure Win32 (`windows-sys`) + `tiny-skia` interactive screenshot overlay window.
//!
//! Runs on its own dedicated OS thread with Per-Monitor V2 DPI awareness — zero WebView2,
//! zero `winit`/`tao` event loop conflict, flicker-free double-buffered rendering across
//! mixed-DPI / mixed-refresh multi-monitor desktops.

#![cfg(target_os = "windows")]

use std::path::PathBuf;
use std::sync::Once;
use std::time::{Duration, Instant};

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, GdiFlush,
    HBITMAP, HBRUSH, HDC, HFONT, InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN, GWLP_USERDATA, GWLP_WNDPROC, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HCURSOR, HWND_NOTOPMOST,
    HWND_TOPMOST, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, KillTimer, LoadCursorW, MSG, MoveWindow, PostQuitMessage,
    RegisterClassW, SW_HIDE, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE, SendMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    WM_CHAR, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP,
    WM_SETCURSOR, WM_SETFONT, WM_TIMER, WNDCLASSW, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};

use super::annotation::{
    ANNOTATION_PALETTE, Annotation, AnnotationHistory, AnnotationTool, MosaicMode, RgbaColor,
    SizePreset, ToolSizeState, WheelAccumulator, render_annotation, render_final_cropped_rgba,
};
use super::capture_win::{
    DesktopCapture, copy_pixmap_rgba_to_bgra, enable_per_monitor_v2_for_thread,
    show_native_save_png_dialog,
};
use super::clipboard_img::encode_rgba_to_png;
use super::geometry::{
    MonitorInfo, ResizeHandle, ScreenRect, SubBarItem, SubBarLayout, ToolbarAction, ToolbarLayout,
    compute_magnifier_rect, find_monitor_at, hit_test_resize_handle, pick_snap_rect,
    resize_rect_with_handle,
};
use super::icons::{
    build_rounded_rect_path, draw_floating_shadow, draw_toolbar_icon, fill_rounded_rect,
    stroke_rounded_rect,
};
use super::text_gdi::{TextColor, draw_text_onto_pixmap, measure_text};

const OVERLAY_CLASS_NAME: &str = "LimesNativeScreenshotOverlayV1";
const TIMER_TOAST_CLEAR: usize = 101;
const TIMER_SIZE_HUD_CLEAR: usize = 102;
const SIZE_HUD_DURATION_MS: u64 = 900;
const WM_COMMIT_INLINE_TEXT: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_USER + 11;
const WM_CANCEL_INLINE_TEXT: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_USER + 12;
const WM_CAPTURECHANGED_MSG: u32 = 0x0215;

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

#[derive(Debug, Clone, Copy, PartialEq)]
enum InteractionMode {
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
    DraggingBadge {
        index: usize,
        offset_x: f32,
        offset_y: f32,
    },
}

struct InlineTextEditor {
    hwnd: HWND,
    hfont: HFONT,
    hbrush: HBRUSH,
    /// Virtual desktop coordinates of the text editor box on screen.
    origin_x: i32,
    origin_y: i32,
    /// Annotation-space coordinates (equals virtual coords in desktop mode, image coords in stitched review).
    ann_origin: (f32, f32),
    ann_font_size: f32,
    width: i32,
    height: i32,
    color: RgbaColor,
    font_size: f32,
}

impl Drop for InlineTextEditor {
    fn drop(&mut self) {
        // SAFETY: Destroys child EDIT control and frees owned GDI font/brush handles exactly once.
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
                self.hwnd = std::ptr::null_mut();
            }
            if !self.hfont.is_null() {
                DeleteObject(self.hfont as _);
                self.hfont = std::ptr::null_mut();
            }
            if !self.hbrush.is_null() {
                DeleteObject(self.hbrush as _);
                self.hbrush = std::ptr::null_mut();
            }
        }
    }
}

impl InlineTextEditor {
    fn read_text(&self) -> String {
        // SAFETY: Queries UTF-16 length and text from our live child EDIT control.
        unsafe {
            let len = GetWindowTextLengthW(self.hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(self.hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if copied <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..copied as usize])
                .replace("\r\n", "\n")
                .trim_end_matches('\n')
                .to_string()
        }
    }
}

struct BackBuffer {
    mem_dc: HDC,
    hbmp: HBITMAP,
    old_bmp: *mut std::ffi::c_void,
    bits: *mut u8,
    byte_len: usize,
    width: i32,
    height: i32,
}

impl BackBuffer {
    fn new(width: i32, height: i32) -> Result<Self, String> {
        if width <= 0 || height <= 0 {
            return Err("双缓冲尺寸无效".to_string());
        }
        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "双缓冲尺寸溢出".to_string())?;
        // SAFETY: Allocates memory DC + 32bpp top-down DIB section for double-buffered painting.
        unsafe {
            let mem_dc = CreateCompatibleDC(std::ptr::null_mut());
            if mem_dc.is_null() {
                return Err("创建双缓冲 DC 失败".to_string());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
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
            let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(
                mem_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                std::ptr::null_mut(),
                0,
            );
            if hbmp.is_null() || bits_ptr.is_null() {
                DeleteDC(mem_dc);
                return Err("创建双缓冲 DIB 失败".to_string());
            }
            let old_bmp = SelectObject(mem_dc, hbmp as _);
            Ok(Self {
                mem_dc,
                hbmp,
                old_bmp,
                bits: bits_ptr as *mut u8,
                byte_len,
                width,
                height,
            })
        }
    }

    fn as_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `bits` is valid for `byte_len` bytes until `hbmp` is deleted in `Drop`.
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.byte_len) }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        // SAFETY: Restores original bitmap and deletes GDI resources cleanly.
        unsafe {
            if !self.old_bmp.is_null() && self.old_bmp as isize != -1 {
                SelectObject(self.mem_dc, self.old_bmp);
            }
            DeleteObject(self.hbmp as _);
            DeleteDC(self.mem_dc);
        }
    }
}

struct StitchedView {
    /// Full-resolution stitched image stored as premultiplied RGBA8.
    pixmap: Pixmap,
    /// Display scale factor (`<= 1.0`, fitting cleanly inside monitor width).
    view_scale: f32,
    /// Current vertical scroll offset in full-resolution image pixels.
    scroll_y: f32,
    /// Maximum vertical scroll offset in full-resolution image pixels.
    max_scroll_y: f32,
}

struct OverlayState {
    hwnd: HWND,
    capture: DesktopCapture,
    stitched_view: Option<StitchedView>,
    frame_pixmap: Pixmap,
    backbuffer: BackBuffer,
    mode: InteractionMode,
    cursor_x: i32,
    cursor_y: i32,
    hover_snap_rect: ScreenRect,
    selection: Option<ScreenRect>,
    active_tool: Option<AnnotationTool>,
    color_idx: usize,
    tool_sizes: ToolSizeState,
    wheel_accum: WheelAccumulator,
    mosaic_mode: MosaicMode,
    history: AnnotationHistory,
    active_draft: Option<Annotation>,
    rect_anchor_ann: (f32, f32),
    inline_text: Option<InlineTextEditor>,
    toolbar_layout: Option<ToolbarLayout>,
    subbar_layout: Option<SubBarLayout>,
    hovered_action: Option<ToolbarAction>,
    hovered_subbar: Option<SubBarItem>,
    size_hud: Option<(String, Instant)>,
    toast_message: Option<(String, Instant)>,
    dirty: bool,
    outcome: Option<OverlayOutcome>,
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        // Guarantee inline EDIT + GDI handles are freed and the fullscreen topmost window is
        // detached from GWLP_USERDATA and destroyed even if `GetMessageW` fails or exits early.
        let _ = self.inline_text.take();
        if !self.hwnd.is_null() {
            let hwnd = self.hwnd;
            self.hwnd = std::ptr::null_mut();
            // SAFETY: Clears dangling userdata pointer before destroying our owned overlay HWND.
            unsafe {
                KillTimer(hwnd, TIMER_TOAST_CLEAR);
                KillTimer(hwnd, TIMER_SIZE_HUD_CLEAR);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DestroyWindow(hwnd);
            }
        }
    }
}

impl OverlayState {
    fn new(capture: DesktopCapture) -> Result<Self, String> {
        let vw = capture.virtual_bounds.width();
        let vh = capture.virtual_bounds.height();
        let frame_pixmap =
            Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "创建渲染帧缓冲失败".to_string())?;
        let backbuffer = BackBuffer::new(vw, vh)?;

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
            frame_pixmap,
            backbuffer,
            mode: InteractionMode::Hover,
            cursor_x: pt.x,
            cursor_y: pt.y,
            hover_snap_rect,
            selection: None,
            active_tool: None,
            color_idx: 0,
            tool_sizes: ToolSizeState::default(),
            wheel_accum: WheelAccumulator::new(),
            mosaic_mode: MosaicMode::Pixelate,
            history: AnnotationHistory::new(),
            active_draft: None,
            rect_anchor_ann: (0.0, 0.0),
            inline_text: None,
            toolbar_layout: None,
            subbar_layout: None,
            hovered_action: None,
            hovered_subbar: None,
            size_hud: None,
            toast_message: None,
            dirty: true,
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
        let mut dimmed_pixmap =
            Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "分配长图背景画布失败".to_string())?;
        dimmed_pixmap.fill(Color::from_rgba8(18, 24, 38, 255));
        let base_pixmap = Pixmap::new(1, 1).ok_or_else(|| "分配占位画布失败".to_string())?;

        let capture = DesktopCapture {
            virtual_bounds: bounds,
            base_pixmap,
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

        let frame_pixmap =
            Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "创建渲染帧缓冲失败".to_string())?;
        let backbuffer = BackBuffer::new(vw, vh)?;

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
            frame_pixmap,
            backbuffer,
            mode: InteractionMode::Ready,
            cursor_x: pt.x,
            cursor_y: pt.y,
            hover_snap_rect: viewport,
            selection: Some(viewport),
            active_tool: None,
            color_idx: 0,
            tool_sizes: ToolSizeState::default(),
            wheel_accum: WheelAccumulator::new(),
            mosaic_mode: MosaicMode::Pixelate,
            history: AnnotationHistory::new(),
            active_draft: None,
            rect_anchor_ann: (0.0, 0.0),
            inline_text: None,
            toolbar_layout: None,
            subbar_layout: None,
            hovered_action: None,
            hovered_subbar: None,
            size_hud: None,
            toast_message: initial_toast.map(|m| (m, Instant::now() + Duration::from_millis(2600))),
            dirty: true,
            outcome: None,
        };
        state.recompute_bars();
        Ok(state)
    }

    fn is_stitched_review(&self) -> bool {
        self.stitched_view.is_some()
    }

    /// Converts virtual desktop cursor coordinates `(vx, vy)` into annotation coordinate space
    /// (virtual desktop pixels in normal capture; full-resolution image pixels in stitched review).
    fn screen_to_ann_point(&self, vx: i32, vy: i32) -> (f32, f32) {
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

    fn current_color(&self) -> RgbaColor {
        ANNOTATION_PALETTE[self.color_idx.min(ANNOTATION_PALETTE.len() - 1)]
    }

    fn active_monitor_for_selection(&self) -> MonitorInfo {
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
            let sb = self.active_tool.map(|tool| {
                SubBarLayout::compute(
                    &tb,
                    mon,
                    tool == AnnotationTool::Mosaic,
                    ANNOTATION_PALETTE.len(),
                )
            });
            self.toolbar_layout = Some(tb);
            self.subbar_layout = sb;
        } else {
            self.toolbar_layout = None;
            self.subbar_layout = None;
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

    fn clear_size_hud(&mut self) {
        self.size_hud = None;
        if !self.hwnd.is_null() {
            // SAFETY: Cleanly destroys the HUD timer when no longer needed.
            unsafe {
                KillTimer(self.hwnd, TIMER_SIZE_HUD_CLEAR);
            }
        }
    }

    /// Rebuilds the active inline Win32 EDIT control's GDI `HFONT` / `HBRUSH` and box bounds live
    /// when the user scrolls the wheel or switches size/color while typing.
    fn sync_inline_text_style(&mut self) {
        if self.inline_text.is_none() {
            return;
        }
        let mon = self.active_monitor_for_selection();
        let next_font_size = self.tool_sizes.font_size(mon.scale());
        let next_ann_font_size = next_font_size * self.ann_scale_factor();
        let next_color = self.current_color();
        let vbounds_left = self.capture.virtual_bounds.left;
        let vbounds_top = self.capture.virtual_bounds.top;
        let selection = self.selection;

        if let Some(ed) = &mut self.inline_text {
            let font_changed = (ed.font_size - next_font_size).abs() > 0.05;
            let prev_very_light = ed.color.is_very_light();
            let color_changed = ed.color != next_color;
            ed.font_size = next_font_size;
            ed.ann_font_size = next_ann_font_size;
            ed.color = next_color;

            if !ed.hwnd.is_null() {
                if font_changed {
                    let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
                    // SAFETY: Creates replacement GDI HFONT, assigns it to our child EDIT, then deletes the previous handle.
                    unsafe {
                        let new_hfont = CreateFontW(
                            -(next_font_size.round() as i32),
                            0,
                            0,
                            0,
                            400,
                            0,
                            0,
                            0,
                            1, // DEFAULT_CHARSET
                            0,
                            0,
                            4, // ANTIALIASED_QUALITY
                            0,
                            face.as_ptr(),
                        );
                        if !new_hfont.is_null() {
                            let old_hfont = ed.hfont;
                            ed.hfont = new_hfont;
                            SendMessageW(ed.hwnd, WM_SETFONT, new_hfont as WPARAM, 1);
                            if !old_hfont.is_null() {
                                DeleteObject(old_hfont as _);
                            }
                        }
                    }
                }

                if color_changed && prev_very_light != next_color.is_very_light() {
                    let bg_ref: COLORREF = if next_color.is_very_light() {
                        0x0024_1B14
                    } else {
                        0x00FF_FFFF
                    };
                    // SAFETY: Replaces owned GDI background brush cleanly without leaking the previous handle.
                    unsafe {
                        let new_brush = CreateSolidBrush(bg_ref);
                        if !new_brush.is_null() {
                            let old_brush = ed.hbrush;
                            ed.hbrush = new_brush;
                            if !old_brush.is_null() {
                                DeleteObject(old_brush as _);
                            }
                        }
                    }
                }

                // Auto-fit the live EDIT control to the updated font metrics.
                let text = ed.read_text();
                let (tw, th) = measure_text(&text, next_font_size.round() as i32, false, Some(480));
                let sel_max_w = selection
                    .map(|s| (s.right - ed.origin_x - 4).clamp(120, 480))
                    .unwrap_or(480);
                let sel_max_h = selection
                    .map(|s| (s.bottom - ed.origin_y - 4).clamp(32, 360))
                    .unwrap_or(320);
                let min_h = ((next_font_size * 1.55) as i32).max(28);
                let next_w = (tw + 28).clamp(120, sel_max_w);
                let next_h = (th + 14).clamp(min_h, sel_max_h.max(min_h));
                ed.width = next_w;
                ed.height = next_h;
                let cx = ed.origin_x - vbounds_left;
                let cy = ed.origin_y - vbounds_top;
                // SAFETY: Repositions and repaints our live child EDIT control cleanly.
                unsafe {
                    MoveWindow(ed.hwnd, cx, cy, next_w, next_h, 1);
                    InvalidateRect(ed.hwnd, std::ptr::null(), 1);
                }
            }
        }
        self.request_redraw();
    }

    fn adjust_active_tool_size_by_wheel(&mut self, delta: i16) {
        let Some(tool) = self.active_tool else {
            return;
        };
        let steps = self.wheel_accum.push_delta(delta);
        if steps == 0 {
            return;
        }
        let _ = self.tool_sizes.step_by(tool, steps);
        if tool == AnnotationTool::Text && self.inline_text.is_some() {
            self.sync_inline_text_style();
        }
        self.show_size_hud(self.tool_sizes.hud_label(tool));
        self.request_redraw();
    }

    /// Unified `WM_MOUSEWHEEL` dispatcher:
    /// - Normal capture: wheel adjusts the active tool's continuous size directly.
    /// - Stitched long-image review: plain wheel scrolls the long image; `Ctrl + wheel`,
    ///   hovering over the style sub-bar, or scrolling while editing inline text resizes the tool.
    fn handle_mouse_wheel(&mut self, wx: i32, wy: i32, delta: i16, ctrl: bool) {
        self.cursor_x = wx;
        self.cursor_y = wy;
        let over_subbar = self
            .subbar_layout
            .as_ref()
            .is_some_and(|sb| sb.bar_rect.contains(wx, wy));

        if self.is_stitched_review() {
            if self.active_tool.is_some() && (ctrl || over_subbar || self.inline_text.is_some()) {
                self.adjust_active_tool_size_by_wheel(delta);
            } else {
                let step = -(f32::from(delta) / 120.0) * 120.0;
                self.scroll_stitched_by(step);
            }
        } else if self.active_tool.is_some() {
            self.adjust_active_tool_size_by_wheel(delta);
        }
    }

    fn request_redraw(&mut self) {
        self.dirty = true;
        if !self.hwnd.is_null() {
            // SAFETY: Invalidates entire overlay client rect without background erase.
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    fn commit_inline_text(&mut self) {
        if let Some(editor) = self.inline_text.take() {
            let text = editor.read_text();
            let origin = editor.ann_origin;
            let color = editor.color;
            let font_size = editor.ann_font_size;
            drop(editor);
            if !text.trim().is_empty() {
                self.history.push(Annotation::Text {
                    origin,
                    content: text,
                    color,
                    font_size,
                });
            }
            if !self.hwnd.is_null() {
                // SAFETY: Returns keyboard focus to the overlay window so shortcuts keep working.
                unsafe {
                    SetFocus(self.hwnd);
                }
            }
            self.request_redraw();
        }
    }

    fn cancel_inline_text(&mut self) {
        if let Some(editor) = self.inline_text.take() {
            drop(editor);
            if !self.hwnd.is_null() {
                // SAFETY: Returns keyboard focus to the overlay window.
                unsafe {
                    SetFocus(self.hwnd);
                }
            }
            self.request_redraw();
        }
    }

    fn spawn_inline_text_at(&mut self, vx: i32, vy: i32) {
        self.commit_inline_text();
        let Some(sel) = self.selection else {
            return;
        };
        let mon = self.active_monitor_for_selection();
        let font_size = self.tool_sizes.font_size(mon.scale());
        let color = self.current_color();

        let client_x = vx - self.capture.virtual_bounds.left;
        let client_y = vy - self.capture.virtual_bounds.top;
        let max_w = (sel.right - vx - 4).clamp(120, 480);
        let init_w = max_w.min((180.0 * mon.scale()) as i32).max(120);
        let init_h = ((font_size * 1.55) as i32).max(28);

        let class_edit: Vec<u16> = "EDIT\0".encode_utf16().collect();
        let face: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();

        // SAFETY: Creates a child Win32 EDIT control owned by our overlay window for full native IME input.
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(std::ptr::null());
            let edit_hwnd = CreateWindowExW(
                0,
                class_edit.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                client_x,
                client_y,
                init_w,
                init_h,
                self.hwnd,
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if edit_hwnd.is_null() {
                return;
            }

            let hfont = CreateFontW(
                -(font_size.round() as i32),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1, // DEFAULT_CHARSET
                0,
                0,
                4, // ANTIALIASED_QUALITY
                0,
                face.as_ptr(),
            );
            if !hfont.is_null() {
                SendMessageW(edit_hwnd, WM_SETFONT, hfont as WPARAM, 1);
            }

            let bg_ref: COLORREF = if color.is_very_light() {
                0x0024_1B14 // Dark slate backdrop so white text is visible while typing
            } else {
                0x00FF_FFFF // Crisp white backdrop
            };
            let hbrush = CreateSolidBrush(bg_ref);

            // Subclass the EDIT control to intercept Esc & Ctrl+Enter cleanly without breaking IME.
            let prev_proc = SetWindowLongPtrW(
                edit_hwnd,
                GWLP_WNDPROC,
                inline_edit_subclass_proc as *const () as usize as isize,
            );
            SetWindowLongPtrW(edit_hwnd, GWLP_USERDATA, prev_proc);
            SetFocus(edit_hwnd);

            let ann_origin = self.screen_to_ann_point(vx, vy);
            let ann_font_size = font_size * self.ann_scale_factor();

            self.inline_text = Some(InlineTextEditor {
                hwnd: edit_hwnd,
                hfont,
                hbrush,
                origin_x: vx,
                origin_y: vy,
                ann_origin,
                ann_font_size,
                width: init_w,
                height: init_h,
                color,
                font_size,
            });
        }
        self.request_redraw();
    }

    fn export_current_selection(&mut self) -> Option<(Vec<u8>, u32, u32, ScreenRect)> {
        self.commit_inline_text();
        let sel = self.selection?;
        if let Some(sv) = &self.stitched_view {
            let w = sv.pixmap.width();
            let h = sv.pixmap.height();
            let mut out = sv.pixmap.clone();
            for ann in self.history.items() {
                render_annotation(&mut out, ann, 0, 0, None);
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
        self.cancel_inline_text();
        self.outcome = Some(outcome);
        if !self.hwnd.is_null() {
            // SAFETY: Closes our overlay window and exits the thread message loop.
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }

    fn execute_action(&mut self, action: ToolbarAction) {
        match action {
            ToolbarAction::ToolRect => self.toggle_tool(AnnotationTool::Rect),
            ToolbarAction::ToolArrow => self.toggle_tool(AnnotationTool::Arrow),
            ToolbarAction::ToolNumber => self.toggle_tool(AnnotationTool::Number),
            ToolbarAction::ToolText => self.toggle_tool(AnnotationTool::Text),
            ToolbarAction::ToolMosaic => self.toggle_tool(AnnotationTool::Mosaic),
            ToolbarAction::Undo => {
                self.commit_inline_text();
                if self.history.undo().is_some() {
                    self.request_redraw();
                }
            }
            ToolbarAction::Redo => {
                self.commit_inline_text();
                if self.history.redo().is_some() {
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
        self.commit_inline_text();
        self.wheel_accum.reset();
        self.clear_size_hud();
        if self.active_tool == Some(tool) {
            self.active_tool = None;
        } else {
            self.active_tool = Some(tool);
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
        let default_name = format!("Limes_截图_{ts}.png");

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
        match item {
            SubBarItem::SizeSmall => {
                if let Some(tool) = self.active_tool {
                    self.tool_sizes.apply_preset(tool, SizePreset::Small);
                    self.wheel_accum.reset();
                }
            }
            SubBarItem::SizeMedium => {
                if let Some(tool) = self.active_tool {
                    self.tool_sizes.apply_preset(tool, SizePreset::Medium);
                    self.wheel_accum.reset();
                }
            }
            SubBarItem::SizeLarge => {
                if let Some(tool) = self.active_tool {
                    self.tool_sizes.apply_preset(tool, SizePreset::Large);
                    self.wheel_accum.reset();
                }
            }
            SubBarItem::MosaicPixelate => self.mosaic_mode = MosaicMode::Pixelate,
            SubBarItem::MosaicBlur => self.mosaic_mode = MosaicMode::Blur,
            SubBarItem::Color(idx) => {
                if idx < ANNOTATION_PALETTE.len() {
                    self.color_idx = idx;
                }
            }
        }
        self.sync_inline_text_style();
        self.request_redraw();
    }

    /// Reads the RGB color of the desktop capture at virtual desktop coordinate `(vx, vy)`.
    fn sample_desktop_rgb(&self, vx: i32, vy: i32) -> (u8, u8, u8) {
        let lx = (vx - self.capture.virtual_bounds.left)
            .clamp(0, (self.capture.base_pixmap.width() as i32) - 1) as usize;
        let ly = (vy - self.capture.virtual_bounds.top)
            .clamp(0, (self.capture.base_pixmap.height() as i32) - 1) as usize;
        let idx = (ly * (self.capture.base_pixmap.width() as usize) + lx) * 4;
        let data = self.capture.base_pixmap.data();
        (data[idx], data[idx + 1], data[idx + 2])
    }

    fn render_frame(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;

        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let vw = self.capture.virtual_bounds.width();
        let vh = self.capture.virtual_bounds.height();

        // 1. Copy pre-dimmed desktop backdrop.
        self.frame_pixmap
            .data_mut()
            .copy_from_slice(self.capture.dimmed_pixmap.data());

        // 2. Highlighted selection or smart-snapped window rect.
        let active_rect = match self.mode {
            InteractionMode::Hover => Some(self.hover_snap_rect),
            _ => self.selection,
        };

        if let Some(sel) = active_rect {
            let local = sel
                .offset_by(-ox, -oy)
                .clamp_to(ScreenRect::new(0, 0, vw, vh));
            if !local.is_empty() {
                if let Some(sv) = &self.stitched_view {
                    // Render the currently visible vertical slice of the stitched long image + annotations.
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

                        for ann in self.history.items() {
                            render_annotation(&mut slice, ann, 0, vis_y0, None);
                        }
                        if let Some(draft) = &self.active_draft {
                            render_annotation(&mut slice, draft, 0, vis_y0, None);
                        }

                        // Blit visible slice into `frame_pixmap` inside `local`.
                        let dst_data = self.frame_pixmap.data_mut();
                        let dst_w = vw as usize;
                        let slice_data = slice.data();
                        let sw = img_w as usize;
                        let sh = vis_h as usize;
                        let frac_y = sv.scroll_y - (vis_y0 as f32);

                        if (sv.view_scale - 1.0).abs() < 1e-3 && frac_y.abs() < 0.5 {
                            let copy_w = (local.width() as usize).min(sw);
                            let copy_row = copy_w * 4;
                            let max_dy = (local.height() as usize).min(sh);
                            for dy in 0..max_dy {
                                let d_off =
                                    ((local.top as usize + dy) * dst_w + (local.left as usize)) * 4;
                                let s_off = dy * sw * 4;
                                dst_data[d_off..d_off + copy_row]
                                    .copy_from_slice(&slice_data[s_off..s_off + copy_row]);
                            }
                        } else {
                            let inv_s = 1.0 / sv.view_scale;
                            for dy in 0..local.height() {
                                let sy = (((dy as f32) * inv_s + frac_y).round() as isize)
                                    .clamp(0, (sh - 1) as isize)
                                    as usize;
                                let s_row = sy * sw;
                                let d_row = (local.top + dy) as usize * dst_w + local.left as usize;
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

                    // Sleek vertical scrollbar thumb when stitched image is taller than viewport.
                    if sv.max_scroll_y > 0.5 {
                        let s = self.active_monitor_for_selection().scale();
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
                } else {
                    // Copy crisp undimmed pixels for the selected region.
                    let base_data = self.capture.base_pixmap.data();
                    let dst_data = self.frame_pixmap.data_mut();
                    let stride = (vw as usize) * 4;
                    let row_len = (local.width() as usize) * 4;
                    for y in local.top..local.bottom {
                        let off = (y as usize) * stride + (local.left as usize) * 4;
                        dst_data[off..off + row_len]
                            .copy_from_slice(&base_data[off..off + row_len]);
                    }

                    // 3. Render committed + in-progress annotations clipped cleanly to selection.
                    if self.selection.is_some() {
                        for ann in self.history.items() {
                            render_annotation(&mut self.frame_pixmap, ann, ox, oy, Some(sel));
                        }
                        if let Some(draft) = &self.active_draft {
                            render_annotation(&mut self.frame_pixmap, draft, ox, oy, Some(sel));
                        }
                    }
                }

                // 4. Crisp Limes Indigo selection border.
                let mon = self.active_monitor_for_selection();
                let s = mon.scale();
                let border_w = if self.mode == InteractionMode::Hover {
                    (2.5 * s).max(2.0)
                } else {
                    (1.5 * s).max(1.5)
                };
                let mut border_paint = Paint::default();
                border_paint.set_color(Color::from_rgba8(51, 112, 255, 255));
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

                // 5. 8-direction resize handles when selection is committed (desktop capture mode only).
                if !self.is_stitched_review()
                    && self.selection.is_some()
                    && !matches!(
                        self.mode,
                        InteractionMode::Hover | InteractionMode::DraggingSelection { .. }
                    )
                {
                    let hr = (3.5 * s).round();
                    let mut fill_p = Paint::default();
                    fill_p.set_color(Color::WHITE);
                    fill_p.anti_alias = true;
                    let mut stroke_p = Paint::default();
                    stroke_p.set_color(Color::from_rgba8(51, 112, 255, 255));
                    stroke_p.anti_alias = true;
                    let hstroke = Stroke {
                        width: (1.5 * s).max(1.2),
                        ..Stroke::default()
                    };
                    for handle in ResizeHandle::ALL {
                        let (hx, hy) = handle.anchor_point(sel);
                        let lx = (hx - ox) as f32;
                        let ly = (hy - oy) as f32;
                        let mut pb = PathBuilder::new();
                        pb.push_circle(lx, ly, hr);
                        if let Some(p) = pb.finish() {
                            self.frame_pixmap.fill_path(
                                &p,
                                &fill_p,
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                            self.frame_pixmap.stroke_path(
                                &p,
                                &stroke_p,
                                &hstroke,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }

                // 6. Selection dimensions badge (`W × H`) above top-left.
                self.render_size_badge(sel, mon);
            }
        }

        // 7. Inline text edit border guide.
        if let Some(ed) = &self.inline_text {
            let lx = (ed.origin_x - ox) as f32;
            let ly = (ed.origin_y - oy) as f32;
            stroke_rounded_rect(
                &mut self.frame_pixmap,
                lx - 2.0,
                ly - 2.0,
                ed.width as f32 + 4.0,
                ed.height as f32 + 4.0,
                4.0,
                1.5,
                Color::from_rgba8(51, 112, 255, 235),
            );
        }

        // 7b. Live Snipaste-style brush / badge cursor preview inside selection (below toolbars).
        self.render_cursor_tool_preview();

        // 8. Floating toolbar & style sub-bar.
        self.render_toolbar();
        self.render_subbar();

        // 9. Pixel-level magnifier during Hover, Drag-Selecting, or Handle-Resizing.
        if matches!(
            self.mode,
            InteractionMode::Hover
                | InteractionMode::DraggingSelection { .. }
                | InteractionMode::ResizingSelection { .. }
        ) {
            self.render_magnifier();
        }

        // 9b. Transient wheel-sizing numeric HUD capsule near cursor.
        self.render_size_hud();

        // 10. Optional transient toast inside overlay (e.g. Session 7C scroll placeholder).
        if let Some((msg, until)) = &self.toast_message {
            if Instant::now() < *until {
                self.render_toast(msg.clone());
            } else {
                self.toast_message = None;
            }
        }

        // Flush RGBA -> Win32 BGRA backbuffer.
        copy_pixmap_rgba_to_bgra(&self.frame_pixmap, self.backbuffer.as_bytes_mut());
    }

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
            (mon.bounds.right - gap - badge_w).max(mon.bounds.left),
        );
        let by = if sel.top - gap - badge_h >= mon.bounds.top + 4 {
            sel.top - gap - badge_h
        } else {
            sel.top + gap
        };

        fill_rounded_rect(
            &mut self.frame_pixmap,
            (bx - ox) as f32,
            (by - oy) as f32,
            badge_w as f32,
            badge_h as f32,
            5.0 * s,
            Color::from_rgba8(15, 23, 42, 224),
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

    fn render_toolbar(&mut self) {
        let Some(tb) = self.toolbar_layout.clone() else {
            return;
        };
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let s = tb.scale;
        let bx = (tb.bar_rect.left - ox) as f32;
        let by = (tb.bar_rect.top - oy) as f32;
        let bw = tb.bar_rect.width() as f32;
        let bh = tb.bar_rect.height() as f32;
        let radius = 10.0 * s;

        draw_floating_shadow(&mut self.frame_pixmap, bx, by, bw, bh, radius, s);
        fill_rounded_rect(
            &mut self.frame_pixmap,
            bx,
            by,
            bw,
            bh,
            radius,
            Color::from_rgba8(255, 255, 255, 248),
        );
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            bx + 0.5,
            by + 0.5,
            bw - 1.0,
            bh - 1.0,
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(203, 213, 225, 230),
        );

        // 1px vertical group dividers.
        let mut div_paint = Paint::default();
        div_paint.set_color(Color::from_rgba8(226, 232, 240, 255));
        for &(dx, dt, db) in &tb.dividers {
            if let Some(r) = tiny_skia::Rect::from_xywh(
                (dx - ox) as f32,
                (dt - oy) as f32,
                (1.0 * s).max(1.0),
                (db - dt).max(1) as f32,
            ) {
                self.frame_pixmap
                    .fill_rect(r, &div_paint, Transform::identity(), None);
            }
        }

        // Render each button with crisp active / hover / disabled / primary state.
        let mut hovered_btn_rect: Option<(ToolbarAction, ScreenRect)> = None;
        for btn in &tb.buttons {
            let is_hovered = self.hovered_action == Some(btn.action);
            let is_active = match btn.action {
                ToolbarAction::ToolRect => self.active_tool == Some(AnnotationTool::Rect),
                ToolbarAction::ToolArrow => self.active_tool == Some(AnnotationTool::Arrow),
                ToolbarAction::ToolNumber => self.active_tool == Some(AnnotationTool::Number),
                ToolbarAction::ToolText => self.active_tool == Some(AnnotationTool::Text),
                ToolbarAction::ToolMosaic => self.active_tool == Some(AnnotationTool::Mosaic),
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
                fill_rounded_rect(&mut self.frame_pixmap, rx, ry, rw, rh, btn_r, bg);
                draw_toolbar_icon(
                    &mut self.frame_pixmap,
                    btn.action,
                    btn.rect,
                    ox,
                    oy,
                    s,
                    Color::WHITE,
                );
            } else {
                if is_active {
                    fill_rounded_rect(
                        &mut self.frame_pixmap,
                        rx,
                        ry,
                        rw,
                        rh,
                        btn_r,
                        Color::from_rgba8(235, 241, 255, 255),
                    );
                } else if is_hovered && !is_disabled {
                    let hover_bg = if btn.action == ToolbarAction::Cancel {
                        Color::from_rgba8(254, 226, 226, 255)
                    } else {
                        Color::from_rgba8(241, 245, 249, 255)
                    };
                    fill_rounded_rect(&mut self.frame_pixmap, rx, ry, rw, rh, btn_r, hover_bg);
                }

                let icon_color = if is_disabled {
                    Color::from_rgba8(148, 163, 184, 115)
                } else if is_active {
                    Color::from_rgba8(51, 112, 255, 255)
                } else if btn.action == ToolbarAction::Cancel && is_hovered {
                    Color::from_rgba8(220, 38, 38, 255)
                } else {
                    Color::from_rgba8(51, 65, 85, 255)
                };
                draw_toolbar_icon(
                    &mut self.frame_pixmap,
                    btn.action,
                    btn.rect,
                    ox,
                    oy,
                    s,
                    icon_color,
                );
            }

            if is_hovered {
                hovered_btn_rect = Some((btn.action, btn.rect));
            }
        }

        // Render crisp tooltip bubble for hovered toolbar button.
        if let Some((act, rect)) = hovered_btn_rect {
            self.render_tooltip(act.tooltip(), rect, s);
        }
    }

    fn render_subbar(&mut self) {
        let Some(sb) = self.subbar_layout.clone() else {
            return;
        };
        let mon = self.active_monitor_for_selection();
        let s = mon.scale();
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
        let bx = (sb.bar_rect.left - ox) as f32;
        let by = (sb.bar_rect.top - oy) as f32;
        let bw = sb.bar_rect.width() as f32;
        let bh = sb.bar_rect.height() as f32;
        let radius = 8.0 * s;

        draw_floating_shadow(&mut self.frame_pixmap, bx, by, bw, bh, radius, s);
        fill_rounded_rect(
            &mut self.frame_pixmap,
            bx,
            by,
            bw,
            bh,
            radius,
            Color::from_rgba8(255, 255, 255, 248),
        );
        stroke_rounded_rect(
            &mut self.frame_pixmap,
            bx + 0.5,
            by + 0.5,
            bw - 1.0,
            bh - 1.0,
            radius,
            (1.0 * s).max(1.0),
            Color::from_rgba8(203, 213, 225, 230),
        );

        if let Some((dx, dt, db)) = sb.divider {
            let mut div_paint = Paint::default();
            div_paint.set_color(Color::from_rgba8(226, 232, 240, 255));
            if let Some(r) = tiny_skia::Rect::from_xywh(
                (dx - ox) as f32,
                (dt - oy) as f32,
                (1.0 * s).max(1.0),
                (db - dt).max(1) as f32,
            ) {
                self.frame_pixmap
                    .fill_rect(r, &div_paint, Transform::identity(), None);
            }
        }

        let font_px = (11.5 * s).round() as i32;
        for (item, rect) in &sb.items {
            let rx = (rect.left - ox) as f32;
            let ry = (rect.top - oy) as f32;
            let rw = rect.width() as f32;
            let rh = rect.height() as f32;
            let cx = rx + rw * 0.5;
            let cy = ry + rh * 0.5;
            let hovered = self.hovered_subbar == Some(*item);

            match *item {
                SubBarItem::SizeSmall | SubBarItem::SizeMedium | SubBarItem::SizeLarge => {
                    let preset = match *item {
                        SubBarItem::SizeSmall => SizePreset::Small,
                        SubBarItem::SizeMedium => SizePreset::Medium,
                        _ => SizePreset::Large,
                    };
                    let active =
                        self.active_tool.map(|t| self.tool_sizes.nearest_preset(t)) == Some(preset);
                    if active {
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            rx,
                            ry,
                            rw,
                            rh,
                            5.0 * s,
                            Color::from_rgba8(235, 241, 255, 255),
                        );
                    } else if hovered {
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            rx,
                            ry,
                            rw,
                            rh,
                            5.0 * s,
                            Color::from_rgba8(241, 245, 249, 255),
                        );
                    }
                    let dot_r = match preset {
                        SizePreset::Small => 2.6 * s,
                        SizePreset::Medium => 4.2 * s,
                        SizePreset::Large => 6.0 * s,
                    };
                    let mut pb = PathBuilder::new();
                    pb.push_circle(cx, cy, dot_r);
                    if let Some(p) = pb.finish() {
                        let mut paint = Paint::default();
                        paint.set_color(if active {
                            Color::from_rgba8(51, 112, 255, 255)
                        } else {
                            Color::from_rgba8(71, 85, 105, 255)
                        });
                        paint.anti_alias = true;
                        self.frame_pixmap.fill_path(
                            &p,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                SubBarItem::MosaicPixelate | SubBarItem::MosaicBlur => {
                    let is_pix = *item == SubBarItem::MosaicPixelate;
                    let active = (is_pix && self.mosaic_mode == MosaicMode::Pixelate)
                        || (!is_pix && self.mosaic_mode == MosaicMode::Blur);
                    if active {
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            rx,
                            ry,
                            rw,
                            rh,
                            5.0 * s,
                            Color::from_rgba8(235, 241, 255, 255),
                        );
                    } else if hovered {
                        fill_rounded_rect(
                            &mut self.frame_pixmap,
                            rx,
                            ry,
                            rw,
                            rh,
                            5.0 * s,
                            Color::from_rgba8(241, 245, 249, 255),
                        );
                    }
                    let label = if is_pix { "像素" } else { "模糊" };
                    let tc = if active {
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
                    draw_text_onto_pixmap(
                        &mut self.frame_pixmap,
                        label,
                        rect.left - ox,
                        rect.top - oy,
                        font_px,
                        active,
                        tc,
                        None,
                        Some((rect.width(), rect.height())),
                    );
                }
                SubBarItem::Color(idx) => {
                    let c = ANNOTATION_PALETTE[idx];
                    let active = self.color_idx == idx;
                    let swatch_r = 7.2 * s;
                    if active {
                        let mut ring_pb = PathBuilder::new();
                        ring_pb.push_circle(cx, cy, swatch_r + 2.6 * s);
                        if let Some(p) = ring_pb.finish() {
                            let mut rp = Paint::default();
                            rp.set_color(Color::from_rgba8(51, 112, 255, 255));
                            rp.anti_alias = true;
                            let st = Stroke {
                                width: 1.75 * s,
                                ..Stroke::default()
                            };
                            self.frame_pixmap.stroke_path(
                                &p,
                                &rp,
                                &st,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                    let mut pb = PathBuilder::new();
                    pb.push_circle(cx, cy, swatch_r);
                    if let Some(p) = pb.finish() {
                        let mut fp = Paint::default();
                        fp.set_color(c.to_skia());
                        fp.anti_alias = true;
                        self.frame_pixmap.fill_path(
                            &p,
                            &fp,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                        if c.is_very_light() {
                            let mut bp = Paint::default();
                            bp.set_color(Color::from_rgba8(148, 163, 184, 230));
                            bp.anti_alias = true;
                            let st = Stroke {
                                width: 1.0 * s,
                                ..Stroke::default()
                            };
                            self.frame_pixmap.stroke_path(
                                &p,
                                &bp,
                                &st,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
            }
        }

        // Compact numeric value readout pill next to the S/M/L quick dots.
        if let Some(tool) = self.active_tool {
            let vr = sb.value_rect;
            let vrx = (vr.left - ox) as f32;
            let vry = (vr.top - oy) as f32;
            let vrw = vr.width() as f32;
            let vrh = vr.height() as f32;
            fill_rounded_rect(
                &mut self.frame_pixmap,
                vrx,
                vry + 2.0 * s,
                vrw,
                (vrh - 4.0 * s).max(1.0),
                5.0 * s,
                Color::from_rgba8(241, 245, 249, 255),
            );
            let label = self.tool_sizes.compact_value_label(tool);
            draw_text_onto_pixmap(
                &mut self.frame_pixmap,
                &label,
                vr.left - ox,
                vr.top - oy,
                (11.0 * s).round() as i32,
                false,
                TextColor {
                    r: 51,
                    g: 65,
                    b: 85,
                    a: 255,
                },
                None,
                Some((vr.width(), vr.height())),
            );
        }
    }

    /// Renders Snipaste-style anti-aliased live cursor previews inside the active selection:
    /// - Mosaic: high-contrast dual-ring circle (semi-transparent dark outer + pure white inner)
    ///   matching the exact brush diameter.
    /// - Number badge: lightweight translucent placement circle matching the active badge diameter.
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
        let extra_clearance = if self.active_tool == Some(AnnotationTool::Mosaic) {
            (self.tool_sizes.mosaic_brush_radius(s) * 0.72)
                .round()
                .min(54.0 * s) as i32
        } else {
            0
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

    fn render_tooltip(&mut self, text: &str, anchor: ScreenRect, scale: f32) {
        let mon = find_monitor_at(
            &self.capture.monitors,
            anchor.left,
            anchor.top,
            self.capture.virtual_bounds,
        );
        let ox = self.capture.virtual_bounds.left;
        let oy = self.capture.virtual_bounds.top;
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
        let top = if anchor.top - gap - h >= mon.bounds.top + 6 {
            anchor.top - gap - h
        } else {
            anchor.bottom + gap
        };

        fill_rounded_rect(
            &mut self.frame_pixmap,
            (left - ox) as f32,
            (top - oy) as f32,
            w as f32,
            h as f32,
            6.0 * scale,
            Color::from_rgba8(15, 23, 42, 238),
        );
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            text,
            left - ox,
            top - oy,
            font_px,
            false,
            TextColor::WHITE,
            None,
            Some((w, h)),
        );
    }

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

        // Footer coordinates + hex color swatch + shortcut hint
        let (cr, cg, cb) = self.sample_desktop_rgb(self.cursor_x, self.cursor_y);
        let hex = format!("#{cr:02X}{cg:02X}{cb:02X}");
        let info_y = rect.top - oy + pad + grid_h + (5.0 * s).round() as i32;
        let font_px = (11.0 * s).round() as i32;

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

        let line1 = format!("{hex}  ({}, {})", self.cursor_x, self.cursor_y);
        draw_text_onto_pixmap(
            &mut self.frame_pixmap,
            &line1,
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
            "按 C 复制色值 · Esc 退出",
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
        match self.mode {
            InteractionMode::DraggingSelection { start_x, start_y } => {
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
            InteractionMode::MovingSelection { .. }
            | InteractionMode::ResizingSelection { .. }
            | InteractionMode::DraggingBadge { .. } => {
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::DrawingAnnotation => {
                if let Some(draft) = self.active_draft.take() {
                    let valid = match &draft {
                        Annotation::Rect { rect, .. } => rect.width() >= 4 && rect.height() >= 4,
                        Annotation::Arrow { start, end, .. } => {
                            let dx = end.0 - start.0;
                            let dy = end.1 - start.1;
                            dx * dx + dy * dy >= 36.0
                        }
                        Annotation::Mosaic { points, .. } => !points.is_empty(),
                        _ => true,
                    };
                    if valid {
                        self.history.push(draft);
                    }
                }
                self.mode = InteractionMode::Ready;
                self.request_redraw();
            }
            InteractionMode::Hover | InteractionMode::Ready => {}
        }
    }

    fn handle_capture_lost(&mut self) {
        match self.mode {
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
                self.mode = InteractionMode::Ready;
                self.request_redraw();
            }
            InteractionMode::MovingSelection { .. }
            | InteractionMode::ResizingSelection { .. }
            | InteractionMode::DraggingBadge { .. } => {
                self.mode = InteractionMode::Ready;
                self.recompute_bars();
                self.request_redraw();
            }
            InteractionMode::Hover | InteractionMode::Ready => {}
        }
    }

    fn update_cursor_shape(&self) {
        let cur_id = if let Some(tb) = &self.toolbar_layout
            && tb.hit_test(self.cursor_x, self.cursor_y).is_some()
        {
            IDC_HAND
        } else if let Some(sb) = &self.subbar_layout
            && sb.hit_test(self.cursor_x, self.cursor_y).is_some()
        {
            IDC_HAND
        } else if let Some(sel) = self.selection {
            let mon = self.active_monitor_for_selection();
            let hit_r = (7.0 * mon.scale()).round() as i32;
            if !self.is_stitched_review()
                && let Some(h) = hit_test_resize_handle(sel, self.cursor_x, self.cursor_y, hit_r)
            {
                match h {
                    ResizeHandle::NorthWest | ResizeHandle::SouthEast => IDC_SIZENWSE,
                    ResizeHandle::NorthEast | ResizeHandle::SouthWest => IDC_SIZENESW,
                    ResizeHandle::North | ResizeHandle::South => IDC_SIZENS,
                    ResizeHandle::East | ResizeHandle::West => IDC_SIZEWE,
                }
            } else if sel.contains(self.cursor_x, self.cursor_y) {
                match self.active_tool {
                    None => {
                        if self.is_stitched_review() {
                            IDC_ARROW
                        } else {
                            IDC_SIZEALL
                        }
                    }
                    Some(AnnotationTool::Text) => IDC_IBEAM,
                    Some(_) => IDC_CROSS,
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

unsafe extern "system" fn inline_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let prev = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let parent = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetParent(hwnd) };
    match msg {
        WM_KEYDOWN => {
            let vk = wparam as i32;
            if vk == VK_ESCAPE as i32 {
                if !parent.is_null() {
                    unsafe {
                        SendMessageW(parent, WM_CANCEL_INLINE_TEXT, 0, 0);
                    }
                }
                return 0;
            }
            if vk == VK_RETURN as i32 && is_key_down(VK_CONTROL as i32) {
                if !parent.is_null() {
                    unsafe {
                        SendMessageW(parent, WM_COMMIT_INLINE_TEXT, 0, 0);
                    }
                }
                return 0;
            }
        }
        WM_CHAR => {
            // Suppress beep on Ctrl+Enter (LF = 0x0A) or Escape (0x1B).
            if wparam == 0x1B || (wparam == 0x0A && is_key_down(VK_CONTROL as i32)) {
                return 0;
            }
        }
        WM_MOUSEWHEEL => {
            // Forward mouse wheel while editing text to the overlay so font size updates live.
            if !parent.is_null() {
                unsafe {
                    SendMessageW(parent, WM_MOUSEWHEEL, wparam, lparam);
                }
                return 0;
            }
        }
        _ => {}
    }

    type WndProcFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
    let prev_fn: Option<WndProcFn> = if prev != 0 {
        Some(unsafe { std::mem::transmute::<isize, WndProcFn>(prev) })
    } else {
        None
    };
    let ret = unsafe { CallWindowProcW(prev_fn, hwnd, msg, wparam, lparam) };

    // Auto-grow the inline EDIT control neatly after text input.
    if matches!(msg, WM_CHAR | WM_KEYDOWN) && !parent.is_null() {
        let state_ptr = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut OverlayState };
        if !state_ptr.is_null() {
            let state = unsafe { &mut *state_ptr };
            if let Some(ed) = &mut state.inline_text {
                let text = ed.read_text();
                let (tw, th) = measure_text(&text, ed.font_size.round() as i32, false, Some(480));
                let sel_max_w = state
                    .selection
                    .map(|s| (s.right - ed.origin_x - 4).clamp(120, 480))
                    .unwrap_or(480);
                let sel_max_h = state
                    .selection
                    .map(|s| (s.bottom - ed.origin_y - 4).clamp(32, 320))
                    .unwrap_or(280);
                let next_w = (tw + 28).clamp(120, sel_max_w);
                let next_h = (th + 14).clamp((ed.font_size * 1.55) as i32, sel_max_h);
                if next_w != ed.width || next_h != ed.height {
                    ed.width = next_w;
                    ed.height = next_h;
                    let cx = ed.origin_x - state.capture.virtual_bounds.left;
                    let cy = ed.origin_y - state.capture.virtual_bounds.top;
                    unsafe {
                        MoveWindow(ed.hwnd, cx, cy, next_w, next_h, 1);
                    }
                    state.request_redraw();
                }
            }
        }
    }

    ret
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            state.update_cursor_shape();
            1
        }
        WM_CTLCOLOREDIT => {
            if let Some(ed) = &state.inline_text {
                let hdc = wparam as HDC;
                unsafe {
                    SetTextColor(hdc, ed.color.to_win32_colorref());
                    let bg = if ed.color.is_very_light() {
                        0x0024_1B14
                    } else {
                        0x00FF_FFFF
                    };
                    SetBkColor(hdc, bg);
                    SetBkMode(hdc, TRANSPARENT as i32);
                }
                return ed.hbrush as LRESULT;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_COMMIT_INLINE_TEXT => {
            state.commit_inline_text();
            0
        }
        WM_CANCEL_INLINE_TEXT => {
            state.cancel_inline_text();
            0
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
            }
            0
        }
        WM_PAINT => {
            state.render_frame();
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_null() {
                unsafe {
                    GdiFlush();
                    BitBlt(
                        hdc,
                        0,
                        0,
                        state.backbuffer.width,
                        state.backbuffer.height,
                        state.backbuffer.mem_dc,
                        0,
                        0,
                        SRCCOPY,
                    );
                    EndPaint(hwnd, &ps);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let (vx, vy) = client_to_virtual(state, lparam);
            state.cursor_x = vx;
            state.cursor_y = vy;

            match state.mode {
                InteractionMode::Hover => {
                    let snap = pick_snap_rect(
                        &state.capture.window_rects,
                        &state.capture.monitors,
                        vx,
                        vy,
                        state.capture.virtual_bounds,
                    );
                    state.hover_snap_rect = snap;
                    state.request_redraw();
                }
                InteractionMode::DraggingSelection { start_x, start_y } => {
                    let r = ScreenRect::from_points(start_x, start_y, vx, vy)
                        .clamp_to(state.capture.virtual_bounds);
                    state.selection = Some(r);
                    state.request_redraw();
                }
                InteractionMode::MovingSelection { last_x, last_y } => {
                    if let Some(sel) = state.selection {
                        let moved = sel.move_clamped(
                            vx - last_x,
                            vy - last_y,
                            state.capture.virtual_bounds,
                        );
                        state.selection = Some(moved);
                        state.mode = InteractionMode::MovingSelection {
                            last_x: vx,
                            last_y: vy,
                        };
                        state.recompute_bars();
                        state.request_redraw();
                    }
                }
                InteractionMode::ResizingSelection { handle, orig_rect } => {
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
                    state.request_redraw();
                }
                InteractionMode::DrawingAnnotation => {
                    let (ax, ay) = state.screen_to_ann_point(vx, vy);
                    let anchor_x = state.rect_anchor_ann.0;
                    let anchor_y = state.rect_anchor_ann.1;
                    if let Some(draft) = &mut state.active_draft {
                        match draft {
                            Annotation::Rect { rect, .. } => {
                                let (mut ex, mut ey) = (ax, ay);
                                if is_key_down(VK_SHIFT as i32) {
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
                            Annotation::Arrow { end, .. } => {
                                *end = (ax, ay);
                            }
                            Annotation::Mosaic { points, .. } => {
                                let should_push = points
                                    .last()
                                    .map(|&(px, py)| {
                                        let dx = ax - px;
                                        let dy = ay - py;
                                        dx * dx + dy * dy >= 9.0
                                    })
                                    .unwrap_or(true);
                                if should_push {
                                    points.push((ax, ay));
                                }
                            }
                            _ => {}
                        }
                    }
                    state.request_redraw();
                }
                InteractionMode::DraggingBadge {
                    index,
                    offset_x,
                    offset_y,
                } => {
                    let (ax, ay) = state.screen_to_ann_point(vx, vy);
                    if let Some(Annotation::NumberBadge { center, .. }) =
                        state.history.items_mut().get_mut(index)
                    {
                        *center = (ax - offset_x, ay - offset_y);
                        state.request_redraw();
                    }
                }
                InteractionMode::Ready => {
                    let next_tb = state
                        .toolbar_layout
                        .as_ref()
                        .and_then(|tb| tb.hit_test(vx, vy));
                    let next_sb = state
                        .subbar_layout
                        .as_ref()
                        .and_then(|sb| sb.hit_test(vx, vy));
                    let hover_changed =
                        next_tb != state.hovered_action || next_sb != state.hovered_subbar;
                    if hover_changed {
                        state.hovered_action = next_tb;
                        state.hovered_subbar = next_sb;
                    }
                    let needs_cursor_preview = matches!(
                        state.active_tool,
                        Some(AnnotationTool::Mosaic | AnnotationTool::Number)
                    ) || state.size_hud.is_some();
                    if hover_changed || needs_cursor_preview {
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

            // Check floating toolbar & sub-bar hits first.
            if let Some(act) = state
                .toolbar_layout
                .as_ref()
                .and_then(|tb| tb.hit_test(vx, vy))
            {
                state.execute_action(act);
                return 0;
            }
            if let Some(sb_item) = state
                .subbar_layout
                .as_ref()
                .and_then(|sb| sb.hit_test(vx, vy))
            {
                state.handle_subbar_click(sb_item);
                return 0;
            }

            // Clicking anywhere else commits an open inline text editor first.
            if state.inline_text.is_some() {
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
                        let hit_r = (7.0 * mon.scale()).round() as i32;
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
                            if let Some(tool) = state.active_tool {
                                let s = mon.scale() * state.ann_scale_factor();
                                let color = state.current_color();
                                let (ax, ay) = state.screen_to_ann_point(vx, vy);
                                match tool {
                                    AnnotationTool::Rect => {
                                        state.rect_anchor_ann = (ax, ay);
                                        let ix = ax.round() as i32;
                                        let iy = ay.round() as i32;
                                        state.active_draft = Some(Annotation::Rect {
                                            rect: ScreenRect::new(ix, iy, ix, iy),
                                            color,
                                            stroke_width: state.tool_sizes.stroke_width(s),
                                        });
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
                                        state.mode = InteractionMode::DrawingAnnotation;
                                        unsafe {
                                            SetCapture(hwnd);
                                        }
                                    }
                                    AnnotationTool::Mosaic => {
                                        state.active_draft = Some(Annotation::Mosaic {
                                            mode: state.mosaic_mode,
                                            brush_radius: state.tool_sizes.mosaic_brush_radius(s),
                                            block_size: state.tool_sizes.mosaic_block_size(s),
                                            points: vec![(ax, ay)],
                                        });
                                        state.mode = InteractionMode::DrawingAnnotation;
                                        unsafe {
                                            SetCapture(hwnd);
                                        }
                                    }
                                    AnnotationTool::Number => {
                                        if let Some(idx) = state.history.hit_test_badge(ax, ay) {
                                            if let Some(Annotation::NumberBadge {
                                                center, ..
                                            }) = state.history.items().get(idx)
                                            {
                                                state.mode = InteractionMode::DraggingBadge {
                                                    index: idx,
                                                    offset_x: ax - center.0,
                                                    offset_y: ay - center.1,
                                                };
                                                unsafe {
                                                    SetCapture(hwnd);
                                                }
                                            }
                                        } else {
                                            let num = state.history.next_badge_number();
                                            state.history.push(Annotation::NumberBadge {
                                                center: (ax, ay),
                                                number: num,
                                                color,
                                                radius: state.tool_sizes.badge_radius(s),
                                            });
                                            state.request_redraw();
                                        }
                                    }
                                    AnnotationTool::Text => {
                                        state.spawn_inline_text_at(vx, vy);
                                    }
                                }
                            } else if !state.is_stitched_review() {
                                state.mode = InteractionMode::MovingSelection {
                                    last_x: vx,
                                    last_y: vy,
                                };
                                unsafe {
                                    SetCapture(hwnd);
                                }
                            }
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
            // Ignore double-clicks on toolbar/sub-bar or while typing text.
            if state
                .toolbar_layout
                .as_ref()
                .is_some_and(|tb| tb.bar_rect.contains(vx, vy))
                || state
                    .subbar_layout
                    .as_ref()
                    .is_some_and(|sb| sb.bar_rect.contains(vx, vy))
            {
                return 0;
            }
            if state.active_tool.is_none()
                && state.inline_text.is_none()
                && state.selection.is_some_and(|sel| sel.contains(vx, vy))
            {
                state.execute_action(ToolbarAction::CopyPrimary);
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
                // In stitched long-image review, right-click safely deactivates the active tool without discarding the stitched image.
                if state.active_tool.is_some() {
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
                state.wheel_accum.reset();
                state.clear_size_hud();
                state.history.clear();
                state.active_draft = None;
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

            if vk == VK_ESCAPE as i32 {
                if state.inline_text.is_some() {
                    state.cancel_inline_text();
                } else {
                    state.finish_with(OverlayOutcome::Cancelled);
                }
                return 0;
            }

            if vk == VK_RETURN as i32 && state.selection.is_some() && state.inline_text.is_none() {
                state.execute_action(ToolbarAction::CopyPrimary);
                return 0;
            }

            // Copy pixel hex color (`C`) in Hover mode.
            if vk == 'C' as i32 && !ctrl && state.mode == InteractionMode::Hover {
                let (r, g, b) = state.sample_desktop_rgb(state.cursor_x, state.cursor_y);
                state.finish_with(OverlayOutcome::CopyColorHex(format!(
                    "#{r:02X}{g:02X}{b:02X}"
                )));
                return 0;
            }

            if ctrl {
                match vk {
                    x if x == 'Z' as i32 && shift => state.execute_action(ToolbarAction::Redo),
                    x if x == 'Z' as i32 => state.execute_action(ToolbarAction::Undo),
                    x if x == 'Y' as i32 => state.execute_action(ToolbarAction::Redo),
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

            // Single-key tool switching & pixel nudging (or vertical scrolling in stitched review).
            if state.selection.is_some() && state.inline_text.is_none() {
                let step = if shift { 10 } else { 1 };
                match vk {
                    x if x == 'R' as i32 => state.execute_action(ToolbarAction::ToolRect),
                    x if x == 'A' as i32 => state.execute_action(ToolbarAction::ToolArrow),
                    x if x == 'N' as i32 => state.execute_action(ToolbarAction::ToolNumber),
                    x if x == 'T' as i32 => state.execute_action(ToolbarAction::ToolText),
                    x if x == 'M' as i32 => state.execute_action(ToolbarAction::ToolMosaic),
                    x if x == 'L' as i32 && !state.is_stitched_review() => {
                        state.execute_action(ToolbarAction::ScrollCapture)
                    }
                    x if x == VK_PRIOR as i32 && state.is_stitched_review() => {
                        state.scroll_stitched_by(-360.0);
                    }
                    x if x == VK_NEXT as i32 && state.is_stitched_review() => {
                        state.scroll_stitched_by(360.0);
                    }
                    x if x == VK_LEFT as i32 && !state.is_stitched_review() => {
                        if let Some(sel) = state.selection {
                            state.selection =
                                Some(sel.move_clamped(-step, 0, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    x if x == VK_RIGHT as i32 && !state.is_stitched_review() => {
                        if let Some(sel) = state.selection {
                            state.selection =
                                Some(sel.move_clamped(step, 0, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    x if x == VK_UP as i32 => {
                        if state.is_stitched_review() {
                            state.scroll_stitched_by(-96.0);
                        } else if let Some(sel) = state.selection {
                            state.selection =
                                Some(sel.move_clamped(0, -step, state.capture.virtual_bounds));
                            state.recompute_bars();
                            state.request_redraw();
                        }
                    }
                    x if x == VK_DOWN as i32 => {
                        if state.is_stitched_review() {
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
            state.hwnd = std::ptr::null_mut();
            unsafe {
                KillTimer(hwnd, TIMER_TOAST_CLEAR);
                KillTimer(hwnd, TIMER_SIZE_HUD_CLEAR);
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
    run_overlay_state_loop(state, vbounds, "Limes Screenshot\0")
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
    run_overlay_state_loop(state, bounds, "Limes Scrolling Screenshot\0")
}

fn run_overlay_state_loop(
    mut state: Box<OverlayState>,
    vbounds: ScreenRect,
    title: &str,
) -> Result<OverlayOutcome, String> {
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

    // SAFETY: Creates borderless topmost native popup covering the target screen bounds.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP | WS_VISIBLE,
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
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }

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

    // Extract outcome; `state` Drop guarantees GWLP_USERDATA is cleared and any surviving HWND
    // or inline editor GDI handles are released on every exit path.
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
        //    with all 5 annotations, active toolbar, style sub-bar, tooltip, and size badge.
        for (dpi, filename) in [(96u32, "visual_100dpi.png"), (144u32, "visual_150dpi.png")] {
            let w = 1120u32;
            let h = 680u32;
            let mut base = Pixmap::new(w, h).expect("base");
            // Office document-like clean light backdrop with subtle grid lines so mosaic & white edges show clearly.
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
            // Add a colorful bar inside selection to make mosaic pixelation & blur clearly visible.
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
            let sel = ScreenRect::new(110, 88, 920, 490);
            state.selection = Some(sel);
            state.mode = InteractionMode::Ready;
            state.active_tool = Some(AnnotationTool::Arrow);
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
            state.history.push(Annotation::Rect {
                rect: ScreenRect::new(150, 128, 390, 230),
                color: ANNOTATION_PALETTE[0],
                stroke_width: sizes.stroke_width(s),
            });
            state.history.push(Annotation::Arrow {
                start: (420.0, 260.0),
                end: (590.0, 165.0),
                color: ANNOTATION_PALETTE[3],
                stroke_width: sizes.stroke_width(s),
            });
            state.history.push(Annotation::NumberBadge {
                center: (150.0, 128.0),
                number: 1,
                color: ANNOTATION_PALETTE[0],
                radius: sizes.badge_radius(s),
            });
            state.history.push(Annotation::NumberBadge {
                center: (608.0, 156.0),
                number: 2,
                color: ANNOTATION_PALETTE[3],
                radius: sizes.badge_radius(s),
            });
            state.history.push(Annotation::Text {
                origin: (440.0, 295.0),
                content: "重点核对：施工图配筋 V2.3\n支持中文清晰渲染".to_string(),
                color: ANNOTATION_PALETTE[0],
                font_size: sizes.font_size(s),
            });

            state.dirty = true;
            state.render_frame();

            // Verify toolbar & sub-bar stayed cleanly inside viewport without clipping.
            let tb = state.toolbar_layout.as_ref().expect("toolbar layout");
            let sb = state.subbar_layout.as_ref().expect("subbar layout");
            assert!(tb.bar_rect.left >= 0 && tb.bar_rect.right <= w as i32);
            assert!(tb.bar_rect.top >= 0 && tb.bar_rect.bottom <= h as i32);
            assert!(sb.bar_rect.left >= 0 && sb.bar_rect.right <= w as i32);
            assert!(sb.bar_rect.top >= 0 && sb.bar_rect.bottom <= h as i32);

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
        state.history.push(Annotation::Rect {
            rect: ScreenRect::new(80, 480, 320, 580),
            color: ANNOTATION_PALETTE[0],
            stroke_width: 3.6,
        });
        state.history.push(Annotation::NumberBadge {
            center: (ax, ay),
            number: 1,
            color: ANNOTATION_PALETTE[3],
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

        let (exported, ew, eh, _) = state
            .export_current_selection()
            .expect("export full stitched");
        assert_eq!((ew, eh), (img_w, img_h));
        assert_eq!(exported.len(), (img_w as usize) * (img_h as usize) * 4);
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
        OverlayState::new(capture).expect("synthetic overlay state")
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

        // Drawing Rect commits cleanly before ReleaseCapture -> WM_CAPTURECHANGED.
        state.mode = InteractionMode::DrawingAnnotation;
        state.active_draft = Some(Annotation::Rect {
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
        state.active_draft = Some(Annotation::Rect {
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
        state.active_tool = Some(AnnotationTool::Rect);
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
}
