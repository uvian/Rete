//! Pure Win32 (`windows-sys`) + `tiny-skia` real-time scrolling screenshot capture & preview UI.
//!
//! Zero WebView2, zero `winit`/`tao` event loop conflict, Per-Monitor V2 DPI aware:
//! - Window A (`border_hwnd`): `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`
//!   crisp highlight border surrounding the selection outside its capture interior, excluded from DWM
//!   capture (`WDA_EXCLUDEFROMCAPTURE`) so all wheel/mouse events pass straight to the target app.
//! - Window B (`panel_hwnd`): `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE`
//!   compact office-grade control & live stitched thumbnail preview panel placed cleanly to the right
//!   of the selection (automatically flipping to the left near screen edges).

#![cfg(target_os = "windows")]

use std::sync::Once;
use std::time::{Duration, Instant};

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
    SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_LBUTTON, VK_NEXT, VK_PRIOR,
    VK_RBUTTON, VK_RETURN, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, HCURSOR, HWND_TOPMOST, IDC_ARROW, IDC_HAND, KillTimer,
    LoadCursorW, MA_NOACTIVATE, MSG, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetCursor, SetCursorPos, SetTimer,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WHEEL_DELTA, WM_DESTROY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SETCURSOR, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use super::capture_win::{
    RegionCapturer, copy_pixmap_rgba_to_bgra, enable_per_monitor_v2_for_thread,
};
use super::geometry::{MonitorInfo, ScreenRect};
use super::icons::{
    build_rounded_rect_path, draw_floating_shadow, fill_rounded_rect, stroke_rounded_rect,
};
use super::scrolling_stitch::{ScrollingStitcher, StitchStepOutcome};
use super::text_gdi::{TextColor, draw_text_onto_pixmap};

const BORDER_CLASS_NAME: &str = "LimesNativeScrollBorderV1";
const PANEL_CLASS_NAME: &str = "LimesNativeScrollPanelV1";
const TIMER_POLL: usize = 301;
const WM_MOUSELEAVE: u32 = 0x02A3;
const POLL_INTERVAL_MS: u32 = 40;
const AUTO_SCROLL_INTERVAL_MS: u64 = 150;
const MANUAL_SAMPLE_INTERVAL_MS: u64 = 110;
const INITIAL_SETTLE_MS: u64 = 150;
const MAX_AUTO_SCROLL_DURATION: Duration = Duration::from_secs(60);
const MAX_CONSECUTIVE_CAPTURE_ERRORS: u32 = 20;

static REGISTER_SCROLL_CLASSES: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollMode {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelButton {
    ModeAuto,
    ModeManual,
    Cancel,
    Finish,
}

/// Outcome returned when the native scrolling capture session ends.
#[derive(Debug)]
pub enum ScrollingOutcome {
    Cancelled,
    Completed {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        monitor: MonitorInfo,
        note: Option<String>,
    },
}

/// Pure-Rust DPI-scaled geometry of the floating side control & preview panel.
/// All button & preview rects are expressed in window-local coordinates (`0..win_w`, `0..win_h`).
#[derive(Debug, Clone)]
pub struct ScrollingPanelLayout {
    /// Physical screen rect of the layered panel window (including soft drop shadow padding).
    pub win_rect: ScreenRect,
    /// Card rect in window-local coordinates (inside shadow padding).
    pub card_rect: ScreenRect,
    /// Real-time long-screenshot thumbnail viewport rect in window-local coordinates.
    pub preview_rect: ScreenRect,
    /// Hint text band rect below preview.
    pub hint_rect: ScreenRect,
    /// Segmented mode container rect.
    pub mode_bar_rect: ScreenRect,
    pub btn_auto: ScreenRect,
    pub btn_manual: ScreenRect,
    pub btn_cancel: ScreenRect,
    pub btn_finish: ScreenRect,
    pub scale: f32,
    #[cfg(test)]
    pub placed_on_left: bool,
}

impl ScrollingPanelLayout {
    /// Places the compact preview/control panel neatly to the right of `selection`,
    /// automatically flipping to the left if near the monitor's right edge, and docking cleanly
    /// inside `monitor.work_area` as a last resort for fullscreen selections.
    pub fn compute(selection: ScreenRect, monitor: MonitorInfo) -> Self {
        let s = monitor.scale();
        let px = |v: f32| -> i32 { (v * s).round().max(1.0) as i32 };

        let shadow_pad = px(8.0);
        let card_w = px(188.0);
        let gap = px(12.0);
        let margin = px(8.0);
        let work = monitor.work_area;

        let max_card_h = (work.height() - margin * 2).max(px(320.0));
        let min_card_h = px(356.0).min(max_card_h);
        let desired_card_h = selection
            .height()
            .clamp(min_card_h, px(520.0))
            .min(max_card_h);

        // Horizontal placement: prefer right side, auto-flip left near screen edge.
        let right_x = selection.right + gap;
        let left_x = selection.left - gap - card_w;
        let (card_screen_x, _placed_on_left) = if right_x + card_w <= work.right - margin {
            (right_x, false)
        } else if left_x >= work.left + margin {
            (left_x, true)
        } else {
            let docked = (work.right - margin - card_w).max(work.left + margin);
            (docked, false)
        };

        let card_screen_y = selection.top.clamp(
            work.top + margin,
            (work.bottom - margin - desired_card_h).max(work.top + margin),
        );

        let win_w = card_w + shadow_pad * 2;
        let win_h = desired_card_h + shadow_pad * 2;
        let win_rect = ScreenRect::new(
            card_screen_x - shadow_pad,
            card_screen_y - shadow_pad,
            card_screen_x - shadow_pad + win_w,
            card_screen_y - shadow_pad + win_h,
        );

        let card_rect = ScreenRect::new(
            shadow_pad,
            shadow_pad,
            shadow_pad + card_w,
            shadow_pad + desired_card_h,
        );

        // Strict 4px / 8px internal layout grid.
        let pad = px(12.0);
        let inner_l = card_rect.left + pad;
        let inner_r = card_rect.right - pad;
        let inner_w = (inner_r - inner_l).max(px(80.0));

        let header_h = px(42.0);
        let action_h = px(36.0);
        let mode_h = px(32.0);
        let hint_h = px(18.0);
        let gap_sm = px(8.0);

        let action_bottom = card_rect.bottom - pad;
        let action_top = action_bottom - action_h;
        let cancel_w = ((inner_w - gap_sm) * 44) / 100;
        let btn_cancel = ScreenRect::new(inner_l, action_top, inner_l + cancel_w, action_bottom);
        let btn_finish = ScreenRect::new(
            btn_cancel.right + gap_sm,
            action_top,
            inner_r,
            action_bottom,
        );

        let mode_bottom = action_top - gap_sm;
        let mode_top = mode_bottom - mode_h;
        let mode_bar_rect = ScreenRect::new(inner_l, mode_top, inner_r, mode_bottom);
        let seg_pad = px(3.0);
        let seg_gap = px(4.0);
        let seg_w = ((inner_w - seg_pad * 2 - seg_gap) / 2).max(px(32.0));
        let btn_auto = ScreenRect::new(
            inner_l + seg_pad,
            mode_top + seg_pad,
            inner_l + seg_pad + seg_w,
            mode_bottom - seg_pad,
        );
        let btn_manual = ScreenRect::new(
            btn_auto.right + seg_gap,
            mode_top + seg_pad,
            inner_r - seg_pad,
            mode_bottom - seg_pad,
        );

        let hint_bottom = mode_top - px(6.0);
        let hint_top = hint_bottom - hint_h;
        let hint_rect = ScreenRect::new(inner_l, hint_top, inner_r, hint_bottom);

        let preview_top = card_rect.top + pad + header_h + gap_sm;
        let preview_bottom = (hint_top - px(6.0)).max(preview_top + px(60.0));
        let preview_rect = ScreenRect::new(inner_l, preview_top, inner_r, preview_bottom);

        Self {
            win_rect,
            card_rect,
            preview_rect,
            hint_rect,
            mode_bar_rect,
            btn_auto,
            btn_manual,
            btn_cancel,
            btn_finish,
            scale: s,
            #[cfg(test)]
            placed_on_left: _placed_on_left,
        }
    }

    fn hit_test(&self, local_x: i32, local_y: i32) -> Option<PanelButton> {
        if self.btn_finish.contains(local_x, local_y) {
            Some(PanelButton::Finish)
        } else if self.btn_cancel.contains(local_x, local_y) {
            Some(PanelButton::Cancel)
        } else if self.btn_auto.contains(local_x, local_y) {
            Some(PanelButton::ModeAuto)
        } else if self.btn_manual.contains(local_x, local_y) {
            Some(PanelButton::ModeManual)
        } else {
            None
        }
    }
}

struct KeyEdgeTracker {
    prev_esc: bool,
    prev_enter: bool,
    prev_space: bool,
    prev_nav: bool,
    prev_mouse_btn: bool,
}

impl KeyEdgeTracker {
    fn new() -> Self {
        let mut t = Self {
            prev_esc: false,
            prev_enter: false,
            prev_space: false,
            prev_nav: false,
            prev_mouse_btn: false,
        };
        // Snapshot current physical state so keys held when launching scroll mode don't false-trigger.
        t.snapshot();
        t
    }

    fn is_down(vk: i32) -> bool {
        // SAFETY: Standard Win32 asynchronous key state read.
        (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
    }

    fn snapshot(&mut self) {
        self.prev_esc = Self::is_down(VK_ESCAPE as i32);
        self.prev_enter = Self::is_down(VK_RETURN as i32);
        self.prev_space = Self::is_down(VK_SPACE as i32);
        self.prev_nav = Self::is_down(VK_UP as i32)
            || Self::is_down(VK_DOWN as i32)
            || Self::is_down(VK_PRIOR as i32)
            || Self::is_down(VK_NEXT as i32);
        self.prev_mouse_btn = Self::is_down(VK_LBUTTON as i32) || Self::is_down(VK_RBUTTON as i32);
    }

    fn poll(&mut self) -> (bool, bool, bool, bool, bool) {
        let esc = Self::is_down(VK_ESCAPE as i32);
        let enter = Self::is_down(VK_RETURN as i32);
        let space = Self::is_down(VK_SPACE as i32);
        let nav = Self::is_down(VK_UP as i32)
            || Self::is_down(VK_DOWN as i32)
            || Self::is_down(VK_PRIOR as i32)
            || Self::is_down(VK_NEXT as i32);
        let mouse_btn = Self::is_down(VK_LBUTTON as i32) || Self::is_down(VK_RBUTTON as i32);

        let ret = (
            esc && !self.prev_esc,
            enter && !self.prev_enter,
            space && !self.prev_space,
            nav && !self.prev_nav,
            mouse_btn && !self.prev_mouse_btn,
        );
        self.prev_esc = esc;
        self.prev_enter = enter;
        self.prev_space = space;
        self.prev_nav = nav;
        self.prev_mouse_btn = mouse_btn;
        ret
    }
}

struct ScrollingSessionState {
    selection: ScreenRect,
    monitor: MonitorInfo,
    layout: ScrollingPanelLayout,
    border_hwnd: HWND,
    panel_hwnd: HWND,
    capturer: RegionCapturer,
    frame_buf: Vec<u8>,
    stitcher: ScrollingStitcher,
    mode: ScrollMode,
    initialized: bool,
    started_at: Instant,
    last_step_at: Instant,
    auto_started_at: Instant,
    auto_anchor_cursor: (i32, i32),
    auto_sent_wheel: bool,
    consecutive_low_conf: u32,
    consecutive_capture_errors: u32,
    status_hint: String,
    hovered_btn: Option<PanelButton>,
    pressed_btn: Option<PanelButton>,
    tracking_mouse: bool,
    thumbnail: Option<(Vec<u8>, u32, u32)>,
    keys: KeyEdgeTracker,
    outcome: Option<ScrollingOutcome>,
    closing: bool,
}

impl Drop for ScrollingSessionState {
    fn drop(&mut self) {
        // Guarantee click-through topmost border window and control panel are always destroyed and
        // detached from GWLP_USERDATA even on `GetMessageW == -1`, early return, or panic unwind.
        unsafe {
            if !self.panel_hwnd.is_null() {
                KillTimer(self.panel_hwnd, TIMER_POLL);
                SetWindowLongPtrW(self.panel_hwnd, GWLP_USERDATA, 0);
            }
            if !self.border_hwnd.is_null() {
                DestroyWindow(self.border_hwnd);
                self.border_hwnd = std::ptr::null_mut();
            }
            if !self.panel_hwnd.is_null() {
                DestroyWindow(self.panel_hwnd);
                self.panel_hwnd = std::ptr::null_mut();
            }
        }
    }
}

impl ScrollingSessionState {
    fn new(selection: ScreenRect, monitor: MonitorInfo) -> Result<Self, String> {
        let capturer = RegionCapturer::new(selection)?;
        let layout = ScrollingPanelLayout::compute(selection, monitor);
        let now = Instant::now();
        let center = selection.center();
        Ok(Self {
            selection,
            monitor,
            layout,
            border_hwnd: std::ptr::null_mut(),
            panel_hwnd: std::ptr::null_mut(),
            capturer,
            frame_buf: Vec::new(),
            stitcher: ScrollingStitcher::with_default_config(),
            mode: ScrollMode::Auto,
            initialized: false,
            started_at: now,
            last_step_at: now,
            auto_started_at: now,
            auto_anchor_cursor: center,
            auto_sent_wheel: false,
            consecutive_low_conf: 0,
            consecutive_capture_errors: 0,
            status_hint: "移动鼠标或按键可随时暂停".to_string(),
            hovered_btn: None,
            pressed_btn: None,
            tracking_mouse: false,
            thumbnail: None,
            keys: KeyEdgeTracker::new(),
            outcome: None,
            closing: false,
        })
    }

    fn switch_to_manual(&mut self, hint: impl Into<String>) {
        if self.mode == ScrollMode::Manual {
            self.status_hint = hint.into();
            self.render_panel();
            return;
        }
        self.mode = ScrollMode::Manual;
        self.auto_sent_wheel = false;
        self.consecutive_low_conf = 0;
        self.status_hint = hint.into();
        self.stitcher.reset_unchanged_counter();
        self.render_border();
        self.render_panel();
    }

    fn switch_to_auto(&mut self) {
        self.mode = ScrollMode::Auto;
        self.auto_sent_wheel = false;
        self.consecutive_low_conf = 0;
        self.status_hint = "移动鼠标或按键可随时暂停".to_string();
        self.stitcher.reset_unchanged_counter();
        let (cx, cy) = self.selection.center();
        self.auto_anchor_cursor = (cx, cy);
        self.auto_started_at = Instant::now();
        self.last_step_at = Instant::now();
        // SAFETY: Places cursor cleanly inside selection center so simulated mouse wheel reaches target window.
        unsafe {
            SetCursorPos(cx, cy);
        }
        self.render_border();
        self.render_panel();
    }

    fn refresh_thumbnail(&mut self) {
        let pad = (6.0 * self.layout.scale).round() as i32;
        let max_w = (self.layout.preview_rect.width() - pad * 2).max(24) as u32;
        let max_h = (self.layout.preview_rect.height() - pad * 2).max(24) as u32;
        self.thumbnail = self.stitcher.build_thumbnail(max_w, max_h);
    }

    fn finish_completed(&mut self, note: Option<String>) {
        if self.closing {
            return;
        }
        // Ensure at least the current visible frame is captured if user hits Finish immediately.
        if !self.stitcher.is_initialized()
            && self.capturer.capture_into(&mut self.frame_buf).is_ok()
        {
            let _ = self.stitcher.push_frame(
                &self.frame_buf,
                self.capturer.width(),
                self.capturer.height(),
            );
        }

        let outcome = match self.stitcher.finalize() {
            Ok((rgba, width, height)) => ScrollingOutcome::Completed {
                rgba,
                width,
                height,
                monitor: self.monitor,
                note,
            },
            Err(_) => ScrollingOutcome::Cancelled,
        };
        self.close_with(outcome);
    }

    fn finish_cancelled(&mut self) {
        if self.closing {
            return;
        }
        self.close_with(ScrollingOutcome::Cancelled);
    }

    fn close_with(&mut self, outcome: ScrollingOutcome) {
        self.closing = true;
        self.outcome = Some(outcome);
        // SAFETY: Stops timer, detaches userdata, and destroys both native scrolling windows on this UI thread.
        unsafe {
            if !self.panel_hwnd.is_null() {
                KillTimer(self.panel_hwnd, TIMER_POLL);
                SetWindowLongPtrW(self.panel_hwnd, GWLP_USERDATA, 0);
            }
            if !self.border_hwnd.is_null() {
                DestroyWindow(self.border_hwnd);
                self.border_hwnd = std::ptr::null_mut();
            }
            if !self.panel_hwnd.is_null() {
                DestroyWindow(self.panel_hwnd);
                self.panel_hwnd = std::ptr::null_mut();
            }
            // Since userdata was cleared before DestroyWindow, ensure message loop always exits cleanly.
            PostQuitMessage(0);
        }
    }

    fn on_timer_tick(&mut self) {
        if self.closing {
            return;
        }

        let (esc, enter, space, nav, mouse_btn) = self.keys.poll();
        if esc {
            self.finish_cancelled();
            return;
        }
        if enter {
            self.finish_completed(None);
            return;
        }

        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: Queries physical cursor position.
        unsafe {
            GetCursorPos(&mut pt);
        }
        let cursor_over_panel = self.layout.win_rect.contains(pt.x, pt.y);

        // Space toggles between Auto and Manual cleanly.
        if space {
            match self.mode {
                ScrollMode::Auto => self.switch_to_manual("已暂停自动滚动，请手动滚轮"),
                ScrollMode::Manual => self.switch_to_auto(),
            }
            return;
        }

        // In Auto mode, gracefully pause & hand control to user if they move mouse, hover panel, or press keys.
        if self.mode == ScrollMode::Auto && self.initialized {
            let grace_elapsed = self.auto_started_at.elapsed() >= Duration::from_millis(200);
            let moved_far = (pt.x - self.auto_anchor_cursor.0).abs() > 22
                || (pt.y - self.auto_anchor_cursor.1).abs() > 22;
            if cursor_over_panel {
                self.switch_to_manual("已暂停自动滚动，可手动继续或完成");
                return;
            }
            if grace_elapsed && (moved_far || nav || mouse_btn) {
                self.switch_to_manual("检测到键鼠操作，已切换手动滚轮");
                return;
            }
            if self.auto_started_at.elapsed() >= MAX_AUTO_SCROLL_DURATION {
                self.finish_completed(Some("自动滚动已达时长上限，已保留当前长图".to_string()));
                return;
            }
        }

        // Wait briefly after closing overlay before capturing Frame 0 so DWM frame is clean.
        if !self.initialized {
            if self.started_at.elapsed() < Duration::from_millis(INITIAL_SETTLE_MS) {
                return;
            }
            if self.capturer.capture_into(&mut self.frame_buf).is_ok() {
                self.consecutive_capture_errors = 0;
                let _ = self.stitcher.push_frame(
                    &self.frame_buf,
                    self.capturer.width(),
                    self.capturer.height(),
                );
                self.initialized = true;
                self.refresh_thumbnail();
                if self.mode == ScrollMode::Auto {
                    let (cx, cy) = self.selection.center();
                    self.auto_anchor_cursor = (cx, cy);
                    self.auto_started_at = Instant::now();
                    unsafe {
                        SetCursorPos(cx, cy);
                    }
                    send_mouse_wheel_down(self.selection.height());
                    self.auto_sent_wheel = true;
                }
                self.last_step_at = Instant::now();
                self.render_panel();
            } else {
                self.consecutive_capture_errors = self.consecutive_capture_errors.saturating_add(1);
                if self.consecutive_capture_errors >= MAX_CONSECUTIVE_CAPTURE_ERRORS {
                    self.finish_cancelled();
                }
            }
            return;
        }

        let interval = match self.mode {
            ScrollMode::Auto => Duration::from_millis(AUTO_SCROLL_INTERVAL_MS),
            ScrollMode::Manual => Duration::from_millis(MANUAL_SAMPLE_INTERVAL_MS),
        };
        if self.last_step_at.elapsed() < interval {
            return;
        }
        self.last_step_at = Instant::now();

        if self.capturer.capture_into(&mut self.frame_buf).is_err() {
            self.consecutive_capture_errors = self.consecutive_capture_errors.saturating_add(1);
            if self.consecutive_capture_errors >= MAX_CONSECUTIVE_CAPTURE_ERRORS {
                self.finish_completed(Some("画面捕获连续中断，已保留当前长图".to_string()));
            }
            return;
        }
        let Ok(report) = self.stitcher.push_frame(
            &self.frame_buf,
            self.capturer.width(),
            self.capturer.height(),
        ) else {
            self.consecutive_capture_errors = self.consecutive_capture_errors.saturating_add(1);
            if self.consecutive_capture_errors >= MAX_CONSECUTIVE_CAPTURE_ERRORS {
                self.finish_completed(Some("长图拼接异常中断，已保留当前画面".to_string()));
            }
            return;
        };
        self.consecutive_capture_errors = 0;

        match report.outcome {
            StitchStepOutcome::InitialFrame => {
                self.refresh_thumbnail();
                self.render_panel();
            }
            StitchStepOutcome::Stitched { .. } => {
                self.consecutive_low_conf = 0;
                self.refresh_thumbnail();
                self.render_panel();
            }
            StitchStepOutcome::DuplicateIgnored { .. } => {}
            StitchStepOutcome::LowConfidence { .. } => {
                if self.mode == ScrollMode::Auto {
                    self.consecutive_low_conf += 1;
                    if self.consecutive_low_conf >= 4 {
                        self.switch_to_manual("画面变化过大，可手动慢滚或点完成");
                        return;
                    }
                }
            }
            StitchStepOutcome::ReachedEnd => {
                if self.mode == ScrollMode::Auto {
                    self.finish_completed(Some("已自动滚动至页面底部".to_string()));
                    return;
                }
            }
            StitchStepOutcome::MaxHeightReached { .. } => {
                self.refresh_thumbnail();
                self.render_panel();
                self.finish_completed(Some("已达到长图最大高度保护上限".to_string()));
                return;
            }
        }

        // Dispatch next downward wheel step in Auto mode.
        if self.mode == ScrollMode::Auto {
            send_mouse_wheel_down(self.selection.height());
            self.auto_sent_wheel = true;
        }
    }

    fn render_border(&self) {
        if self.border_hwnd.is_null() {
            return;
        }
        let s = self.layout.scale;
        let pad = (6.0 * s).round() as i32;
        let win_w = (self.selection.width() + pad * 2) as u32;
        let win_h = (self.selection.height() + pad * 2) as u32;
        let Some(mut pixmap) = Pixmap::new(win_w, win_h) else {
            return;
        };

        let accent = match self.mode {
            ScrollMode::Auto => Color::from_rgba8(51, 112, 255, 255),
            ScrollMode::Manual => Color::from_rgba8(16, 185, 129, 255),
        };
        let glow = match self.mode {
            ScrollMode::Auto => Color::from_rgba8(51, 112, 255, 64),
            ScrollMode::Manual => Color::from_rgba8(16, 185, 129, 64),
        };

        let bx = (pad as f32) - (1.5 * s);
        let by = (pad as f32) - (1.5 * s);
        let bw = self.selection.width() as f32 + (3.0 * s);
        let bh = self.selection.height() as f32 + (3.0 * s);

        // Subtle outer glow strictly outside the selection interior.
        stroke_rounded_rect(
            &mut pixmap,
            bx - s,
            by - s,
            bw + 2.0 * s,
            bh + 2.0 * s,
            3.0 * s,
            3.5 * s,
            glow,
        );
        // Crisp 1px white outer hairline for contrast on dark apps.
        stroke_rounded_rect(
            &mut pixmap,
            bx - 0.5 * s,
            by - 0.5 * s,
            bw + s,
            bh + s,
            2.5 * s,
            (1.0 * s).max(1.0),
            Color::from_rgba8(255, 255, 255, 210),
        );
        // Primary 2px crisp accent border right outside selection.
        stroke_rounded_rect(
            &mut pixmap,
            bx,
            by,
            bw,
            bh,
            2.0 * s,
            (2.0 * s).max(2.0),
            accent,
        );

        commit_layered_pixmap(
            self.border_hwnd,
            &pixmap,
            self.selection.left - pad,
            self.selection.top - pad,
        );
    }

    fn render_panel(&self) {
        if self.panel_hwnd.is_null() {
            return;
        }
        let display_w = self.stitcher.width().max(self.selection.width() as u32);
        let pixmap = render_panel_pixmap(
            &self.layout,
            self.mode,
            display_w,
            self.stitcher
                .total_height()
                .max(self.selection.height() as u32),
            self.stitcher.frames_stitched(),
            &self.status_hint,
            self.hovered_btn,
            self.thumbnail
                .as_ref()
                .map(|(d, w, h)| (d.as_slice(), *w, *h)),
        );
        if let Some(pm) = pixmap {
            commit_layered_pixmap(
                self.panel_hwnd,
                &pm,
                self.layout.win_rect.left,
                self.layout.win_rect.top,
            );
        }
    }
}

/// Renders the complete native control & live preview panel onto a `tiny_skia::Pixmap`.
/// Extracted as a pure helper so both live rendering and visual self-check tests exercise the exact same code.
#[allow(clippy::too_many_arguments)]
fn render_panel_pixmap(
    layout: &ScrollingPanelLayout,
    mode: ScrollMode,
    width_px: u32,
    total_height_px: u32,
    frames_stitched: u32,
    status_hint: &str,
    hovered_btn: Option<PanelButton>,
    thumbnail: Option<(&[u8], u32, u32)>,
) -> Option<Pixmap> {
    let s = layout.scale;
    let win_w = layout.win_rect.width() as u32;
    let win_h = layout.win_rect.height() as u32;
    let mut pixmap = Pixmap::new(win_w, win_h)?;

    let card = layout.card_rect;
    let cx = card.left as f32;
    let cy = card.top as f32;
    let cw = card.width() as f32;
    let ch = card.height() as f32;
    let card_r = 12.0 * s;

    // 1. Elevated crisp white office card.
    draw_floating_shadow(&mut pixmap, cx, cy, cw, ch, card_r, s);
    fill_rounded_rect(
        &mut pixmap,
        cx,
        cy,
        cw,
        ch,
        card_r,
        Color::from_rgba8(255, 255, 255, 250),
    );
    stroke_rounded_rect(
        &mut pixmap,
        cx + 0.5,
        cy + 0.5,
        cw - 1.0,
        ch - 1.0,
        card_r,
        (1.0 * s).max(1.0),
        Color::from_rgba8(203, 213, 225, 235),
    );

    // 2. Header: status dot + title + live dimensions pill.
    let pad = (12.0 * s).round() as i32;
    let dot_r = 4.0 * s;
    let dot_x = (card.left + pad) as f32 + dot_r;
    let dot_y = (card.top + pad) as f32 + 9.0 * s;
    let mut dot_pb = PathBuilder::new();
    dot_pb.push_circle(dot_x, dot_y, dot_r);
    if let Some(p) = dot_pb.finish() {
        let mut dp = Paint::default();
        dp.set_color(match mode {
            ScrollMode::Auto => Color::from_rgba8(51, 112, 255, 255),
            ScrollMode::Manual => Color::from_rgba8(16, 185, 129, 255),
        });
        dp.anti_alias = true;
        pixmap.fill_path(&p, &dp, FillRule::Winding, Transform::identity(), None);
    }

    draw_text_onto_pixmap(
        &mut pixmap,
        "滚动长截屏",
        card.left + pad + (14.0 * s).round() as i32,
        card.top + pad,
        (13.0 * s).round() as i32,
        true,
        TextColor {
            r: 15,
            g: 23,
            b: 42,
            a: 255,
        },
        None,
        None,
    );

    let dim_label = if frames_stitched > 1 {
        format!("{width_px} × {total_height_px} · {frames_stitched} 帧")
    } else {
        format!("{width_px} × {total_height_px} px")
    };
    draw_text_onto_pixmap(
        &mut pixmap,
        &dim_label,
        card.left + pad,
        card.top + pad + (22.0 * s).round() as i32,
        (11.0 * s).round() as i32,
        false,
        TextColor {
            r: 100,
            g: 116,
            b: 139,
            a: 255,
        },
        None,
        None,
    );

    // 3. Recessed real-time stitched thumbnail viewport.
    let pv = layout.preview_rect;
    fill_rounded_rect(
        &mut pixmap,
        pv.left as f32,
        pv.top as f32,
        pv.width() as f32,
        pv.height() as f32,
        8.0 * s,
        Color::from_rgba8(248, 250, 252, 255),
    );
    stroke_rounded_rect(
        &mut pixmap,
        pv.left as f32 + 0.5,
        pv.top as f32 + 0.5,
        pv.width() as f32 - 1.0,
        pv.height() as f32 - 1.0,
        8.0 * s,
        (1.0 * s).max(1.0),
        Color::from_rgba8(226, 232, 240, 255),
    );

    if let Some((thumb_rgba, tw, th)) = thumbnail {
        let tx = pv.left + (pv.width() - tw as i32) / 2;
        let ty = pv.top + (pv.height() - th as i32) / 2;
        blit_straight_rgba_onto_pixmap(&mut pixmap, thumb_rgba, tw, th, tx, ty);
        stroke_rounded_rect(
            &mut pixmap,
            tx as f32 - 0.5,
            ty as f32 - 0.5,
            tw as f32 + 1.0,
            th as f32 + 1.0,
            2.0 * s,
            (1.0 * s).max(1.0),
            Color::from_rgba8(148, 163, 184, 150),
        );
    } else {
        draw_text_onto_pixmap(
            &mut pixmap,
            "正在准备画面...",
            pv.left,
            pv.top,
            (11.0 * s).round() as i32,
            false,
            TextColor {
                r: 148,
                g: 163,
                b: 184,
                a: 255,
            },
            None,
            Some((pv.width(), pv.height())),
        );
    }

    // 4. Contextual plain-language status hint.
    let hr = layout.hint_rect;
    draw_text_onto_pixmap(
        &mut pixmap,
        status_hint,
        hr.left,
        hr.top,
        (10.5 * s).round() as i32,
        false,
        TextColor {
            r: 100,
            g: 116,
            b: 139,
            a: 255,
        },
        None,
        Some((hr.width(), hr.height())),
    );

    // 5. Dual-mode segmented switch: [自动] | [手动].
    let mb = layout.mode_bar_rect;
    fill_rounded_rect(
        &mut pixmap,
        mb.left as f32,
        mb.top as f32,
        mb.width() as f32,
        mb.height() as f32,
        8.0 * s,
        Color::from_rgba8(241, 245, 249, 255),
    );
    draw_mode_segment(
        &mut pixmap,
        layout.btn_auto,
        "自动",
        true,
        mode == ScrollMode::Auto,
        hovered_btn == Some(PanelButton::ModeAuto),
        s,
    );
    draw_mode_segment(
        &mut pixmap,
        layout.btn_manual,
        "手动",
        false,
        mode == ScrollMode::Manual,
        hovered_btn == Some(PanelButton::ModeManual),
        s,
    );

    // 6. Bottom actions: [取消] (secondary) + [完成] (Primary Indigo).
    let bc = layout.btn_cancel;
    let cancel_hovered = hovered_btn == Some(PanelButton::Cancel);
    fill_rounded_rect(
        &mut pixmap,
        bc.left as f32,
        bc.top as f32,
        bc.width() as f32,
        bc.height() as f32,
        8.0 * s,
        if cancel_hovered {
            Color::from_rgba8(254, 242, 242, 255)
        } else {
            Color::from_rgba8(248, 250, 252, 255)
        },
    );
    stroke_rounded_rect(
        &mut pixmap,
        bc.left as f32 + 0.5,
        bc.top as f32 + 0.5,
        bc.width() as f32 - 1.0,
        bc.height() as f32 - 1.0,
        8.0 * s,
        (1.0 * s).max(1.0),
        if cancel_hovered {
            Color::from_rgba8(252, 165, 165, 255)
        } else {
            Color::from_rgba8(226, 232, 240, 255)
        },
    );
    draw_text_onto_pixmap(
        &mut pixmap,
        "取消",
        bc.left,
        bc.top,
        (12.0 * s).round() as i32,
        false,
        if cancel_hovered {
            TextColor {
                r: 220,
                g: 38,
                b: 38,
                a: 255,
            }
        } else {
            TextColor {
                r: 71,
                g: 85,
                b: 105,
                a: 255,
            }
        },
        None,
        Some((bc.width(), bc.height())),
    );

    let bf = layout.btn_finish;
    let finish_hovered = hovered_btn == Some(PanelButton::Finish);
    fill_rounded_rect(
        &mut pixmap,
        bf.left as f32,
        bf.top as f32,
        bf.width() as f32,
        bf.height() as f32,
        8.0 * s,
        if finish_hovered {
            Color::from_rgba8(37, 99, 235, 255)
        } else {
            Color::from_rgba8(51, 112, 255, 255)
        },
    );
    // Crisp checkmark icon + "完成" mathematically centered together inside `bf`.
    let finish_font_px = (12.5 * s).round() as i32;
    let (ftw, _) = super::text_gdi::measure_text("完成", finish_font_px, true, None);
    let icon_sz = 13.0 * s;
    let icon_gap = 5.0 * s;
    let group_w = icon_sz + icon_gap + (ftw as f32);
    let group_x = bf.left as f32 + ((bf.width() as f32 - group_w) * 0.5).max(6.0 * s);
    let icon_y = bf.top as f32 + (bf.height() as f32 - icon_sz) * 0.5;
    draw_small_check_icon(&mut pixmap, group_x, icon_y, icon_sz, s, Color::WHITE);
    let text_left = (group_x + icon_sz + icon_gap).round() as i32;
    draw_text_onto_pixmap(
        &mut pixmap,
        "完成",
        text_left,
        bf.top,
        finish_font_px,
        true,
        TextColor::WHITE,
        None,
        Some((ftw + 4, bf.height())),
    );

    Some(pixmap)
}

fn draw_mode_segment(
    pixmap: &mut Pixmap,
    rect: ScreenRect,
    label: &str,
    is_auto: bool,
    active: bool,
    hovered: bool,
    scale: f32,
) {
    if active {
        fill_rounded_rect(
            pixmap,
            rect.left as f32,
            rect.top as f32,
            rect.width() as f32,
            rect.height() as f32,
            6.0 * scale,
            Color::WHITE,
        );
        stroke_rounded_rect(
            pixmap,
            rect.left as f32 + 0.5,
            rect.top as f32 + 0.5,
            rect.width() as f32 - 1.0,
            rect.height() as f32 - 1.0,
            6.0 * scale,
            (1.0 * scale).max(1.0),
            Color::from_rgba8(203, 213, 225, 200),
        );
    } else if hovered {
        fill_rounded_rect(
            pixmap,
            rect.left as f32,
            rect.top as f32,
            rect.width() as f32,
            rect.height() as f32,
            6.0 * scale,
            Color::from_rgba8(226, 232, 240, 150),
        );
    }

    let (icon_color, text_color) = if active {
        (
            Color::from_rgba8(51, 112, 255, 255),
            TextColor {
                r: 51,
                g: 112,
                b: 255,
                a: 255,
            },
        )
    } else {
        (
            Color::from_rgba8(100, 116, 139, 255),
            TextColor {
                r: 71,
                g: 85,
                b: 105,
                a: 255,
            },
        )
    };

    let seg_font_px = (11.5 * scale).round() as i32;
    let (ltw, _) = super::text_gdi::measure_text(label, seg_font_px, active, None);
    let icon_sz = 13.0 * scale;
    let icon_gap = 4.0 * scale;
    let group_w = icon_sz + icon_gap + (ltw as f32);
    let group_x = rect.left as f32 + ((rect.width() as f32 - group_w) * 0.5).max(4.0 * scale);
    let icon_y = rect.top as f32 + (rect.height() as f32 - icon_sz) * 0.5;
    if is_auto {
        draw_small_auto_scroll_icon(pixmap, group_x, icon_y, icon_sz, scale, icon_color);
    } else {
        draw_small_mouse_wheel_icon(pixmap, group_x, icon_y, icon_sz, scale, icon_color);
    }

    let text_x = (group_x + icon_sz + icon_gap).round() as i32;
    draw_text_onto_pixmap(
        pixmap,
        label,
        text_x,
        rect.top,
        seg_font_px,
        active,
        text_color,
        None,
        Some((ltw + 4, rect.height())),
    );
}

fn draw_vector_stroke(
    pixmap: &mut Pixmap,
    path: Option<Path>,
    x: f32,
    y: f32,
    size: f32,
    scale: f32,
    color: Color,
) {
    let Some(p) = path else {
        return;
    };
    let k = size / 24.0;
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: (1.75 * scale).max(1.2),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let t = Transform::from_scale(k, k).post_translate(x, y);
    pixmap.stroke_path(&p, &paint, &stroke, t, None);
}

fn draw_small_auto_scroll_icon(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    size: f32,
    scale: f32,
    color: Color,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(7.0, 6.0);
    pb.line_to(12.0, 11.0);
    pb.line_to(17.0, 6.0);
    pb.move_to(7.0, 13.0);
    pb.line_to(12.0, 18.0);
    pb.line_to(17.0, 13.0);
    draw_vector_stroke(pixmap, pb.finish(), x, y, size, scale, color);
}

fn draw_small_mouse_wheel_icon(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    size: f32,
    scale: f32,
    color: Color,
) {
    draw_vector_stroke(
        pixmap,
        build_rounded_rect_path(6.0, 3.0, 12.0, 18.0, 6.0),
        x,
        y,
        size,
        scale,
        color,
    );
    let mut pb = PathBuilder::new();
    pb.move_to(12.0, 7.0);
    pb.line_to(12.0, 11.0);
    draw_vector_stroke(pixmap, pb.finish(), x, y, size, scale, color);
}

fn draw_small_check_icon(pixmap: &mut Pixmap, x: f32, y: f32, size: f32, scale: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(4.5, 12.5);
    pb.line_to(9.8, 17.8);
    pb.line_to(19.5, 6.8);
    draw_vector_stroke(pixmap, pb.finish(), x, y, size, scale, color);
}

fn blit_straight_rgba_onto_pixmap(
    pixmap: &mut Pixmap,
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_x: i32,
    dst_y: i32,
) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let dst = pixmap.data_mut();
    let sw = src_w as i32;
    let sh = src_h as i32;

    let min_x = 0.max(-dst_x);
    let min_y = 0.max(-dst_y);
    let max_x = sw.min(pw - dst_x);
    let max_y = sh.min(ph - dst_y);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    for y in min_y..max_y {
        let s_row = (y as usize) * (src_w as usize);
        let d_row = ((dst_y + y) as usize) * (pw as usize);
        for x in min_x..max_x {
            let si = (s_row + x as usize) * 4;
            let di = (d_row + (dst_x + x) as usize) * 4;
            dst[di] = src_rgba[si];
            dst[di + 1] = src_rgba[si + 1];
            dst[di + 2] = src_rgba[si + 2];
            dst[di + 3] = 255;
        }
    }
}

/// Sends a smooth downward wheel step via Win32 `SendInput(MOUSEEVENTF_WHEEL)` scaled adaptively
/// to `selection_height` so consecutive frames always retain healthy overlap for NCC matching.
fn send_mouse_wheel_down(selection_height: i32) {
    let notches = if selection_height < 360 {
        1
    } else if selection_height < 700 {
        2
    } else {
        3
    };
    let delta = -(i32::from(WHEEL_DELTA as i16) * notches);
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // SAFETY: Standard Win32 mouse wheel synthetic input struct with exact size.
    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Commits a premultiplied-RGBA `tiny_skia::Pixmap` to a layered Win32 window via `UpdateLayeredWindow`
/// and immediately frees all temporary GDI handles.
fn commit_layered_pixmap(hwnd: HWND, pixmap: &Pixmap, screen_x: i32, screen_y: i32) {
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    if w <= 0 || h <= 0 || hwnd.is_null() {
        return;
    }

    // SAFETY: Standard Win32 layered surface commit; every GDI object is freed before returning.
    unsafe {
        let mem_dc = CreateCompatibleDC(std::ptr::null_mut());
        if mem_dc.is_null() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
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
            mem_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if !hbmp.is_null() && !bits.is_null() {
            if let Some(byte_len) = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
            {
                let old_bmp = SelectObject(mem_dc, hbmp as _);
                let dst = std::slice::from_raw_parts_mut(bits as *mut u8, byte_len);
                copy_pixmap_rgba_to_bgra(pixmap, dst);
                GdiFlush();

                let dst_pt = POINT {
                    x: screen_x,
                    y: screen_y,
                };
                let src_pt = POINT { x: 0, y: 0 };
                let size = SIZE { cx: w, cy: h };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };

                UpdateLayeredWindow(
                    hwnd,
                    std::ptr::null_mut(),
                    &dst_pt,
                    &size,
                    mem_dc,
                    &src_pt,
                    0,
                    &blend,
                    ULW_ALPHA,
                );

                if !old_bmp.is_null() && old_bmp as isize != -1 {
                    SelectObject(mem_dc, old_bmp);
                }
            }
            DeleteObject(hbmp as _);
        }
        DeleteDC(mem_dc);
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }));
    match res {
        Ok(ret) => ret,
        Err(payload) => {
            let reason = super::panic_payload_to_string(&*payload);
            tracing::error!(msg, %reason, "panic caught in scrolling border_wnd_proc");
            0
        }
    }
}

unsafe extern "system" fn panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        panel_wnd_proc_inner(hwnd, msg, wparam, lparam)
    }));
    match res {
        Ok(ret) => ret,
        Err(payload) => {
            let reason = super::panic_payload_to_string(&*payload);
            tracing::error!(msg, %reason, "panic caught in scrolling panel_wnd_proc");
            if msg != WM_DESTROY {
                unsafe {
                    KillTimer(hwnd, TIMER_POLL);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    DestroyWindow(hwnd);
                    PostQuitMessage(0);
                }
            }
            0
        }
    }
}

unsafe fn panel_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScrollingSessionState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR => {
            let cur = if state.hovered_btn.is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            unsafe {
                let hcur: HCURSOR = LoadCursorW(std::ptr::null_mut(), cur);
                if !hcur.is_null() {
                    SetCursor(hcur);
                }
            }
            1
        }
        WM_MOUSEMOVE => {
            if !state.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    TrackMouseEvent(&mut tme);
                }
                state.tracking_mouse = true;
            }
            let lx = (lparam & 0xFFFF) as i16 as i32;
            let ly = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let next_hover = state.layout.hit_test(lx, ly);
            if next_hover != state.hovered_btn {
                state.hovered_btn = next_hover;
                state.render_panel();
            }
            0
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse = false;
            state.pressed_btn = None;
            if state.hovered_btn.is_some() {
                state.hovered_btn = None;
                state.render_panel();
            }
            0
        }
        WM_LBUTTONDOWN => {
            let lx = (lparam & 0xFFFF) as i16 as i32;
            let ly = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            state.pressed_btn = state.layout.hit_test(lx, ly);
            0
        }
        WM_LBUTTONUP => {
            let lx = (lparam & 0xFFFF) as i16 as i32;
            let ly = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hit = state.layout.hit_test(lx, ly);
            let pressed = state.pressed_btn.take();
            if hit.is_some() && hit == pressed {
                match hit {
                    Some(PanelButton::Finish) => state.finish_completed(None),
                    Some(PanelButton::Cancel) => state.finish_cancelled(),
                    Some(PanelButton::ModeAuto) => state.switch_to_auto(),
                    Some(PanelButton::ModeManual) => {
                        state.switch_to_manual("请滚动鼠标滚轮向下采集");
                    }
                    None => {}
                }
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_POLL {
                state.on_timer_tick();
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_POLL);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            state.panel_hwnd = std::ptr::null_mut();
            if !state.border_hwnd.is_null() {
                let border = state.border_hwnd;
                state.border_hwnd = std::ptr::null_mut();
                unsafe {
                    DestroyWindow(border);
                }
            }
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Runs the blocking native Win32 real-time scrolling capture & preview session for `selection`
/// on the calling thread and returns [`ScrollingOutcome`].
pub fn run_scrolling_capture(
    selection: ScreenRect,
    monitor: MonitorInfo,
) -> Result<ScrollingOutcome, String> {
    enable_per_monitor_v2_for_thread();

    let border_class_w: Vec<u16> = BORDER_CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let panel_class_w: Vec<u16> = PANEL_CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };

    // SAFETY: Registers border & panel window classes once per process.
    REGISTER_SCROLL_CLASSES.call_once(|| unsafe {
        let wc_border = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(border_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: border_class_w.as_ptr(),
        };
        RegisterClassW(&wc_border);

        let wc_panel = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(panel_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: panel_class_w.as_ptr(),
        };
        RegisterClassW(&wc_panel);
    });

    let mut state = Box::new(ScrollingSessionState::new(selection, monitor)?);
    let state_ptr = (&mut *state) as *mut ScrollingSessionState;

    let pad = (6.0 * state.layout.scale).round() as i32;
    let border_title: Vec<u16> = "Limes Scroll Border\0".encode_utf16().collect();
    let panel_title: Vec<u16> = "Limes Scroll Control\0".encode_utf16().collect();

    // SAFETY: Creates the click-through highlight border window and compact side preview panel.
    let border_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            border_class_w.as_ptr(),
            border_title.as_ptr(),
            WS_POPUP,
            selection.left - pad,
            selection.top - pad,
            selection.width() + pad * 2,
            selection.height() + pad * 2,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if border_hwnd.is_null() {
        return Err("创建滚动长截屏高亮选区框失败".to_string());
    }

    let wr = state.layout.win_rect;
    let panel_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            panel_class_w.as_ptr(),
            panel_title.as_ptr(),
            WS_POPUP,
            wr.left,
            wr.top,
            wr.width(),
            wr.height(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if panel_hwnd.is_null() {
        unsafe {
            DestroyWindow(border_hwnd);
        }
        return Err("创建滚动长截屏预览控制条失败".to_string());
    }

    state.border_hwnd = border_hwnd;
    state.panel_hwnd = panel_hwnd;

    // SAFETY: Attaches state pointer, excludes helper windows from DWM capture, renders initial UI, and starts poll timer.
    unsafe {
        SetWindowLongPtrW(panel_hwnd, GWLP_USERDATA, state_ptr as isize);
        let _ = SetWindowDisplayAffinity(border_hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = SetWindowDisplayAffinity(panel_hwnd, WDA_EXCLUDEFROMCAPTURE);

        state.render_border();
        state.render_panel();

        ShowWindow(border_hwnd, SW_SHOWNOACTIVATE);
        ShowWindow(panel_hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            border_hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        SetWindowPos(
            panel_hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );

        let timer_id = SetTimer(panel_hwnd, TIMER_POLL, POLL_INTERVAL_MS, None);
        if timer_id == 0 {
            return Err("启动滚动长截屏采集定时器失败".to_string());
        }
    }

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

    Ok(state.outcome.take().unwrap_or(ScrollingOutcome::Cancelled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_layout_places_on_right_and_auto_flips_left_near_screen_edge() {
        let mon = MonitorInfo {
            bounds: ScreenRect::new(0, 0, 1920, 1080),
            work_area: ScreenRect::new(0, 0, 1920, 1040),
            dpi: 96,
        };

        // Normal middle selection -> sits cleanly on the RIGHT side.
        let sel_mid = ScreenRect::new(200, 150, 900, 680);
        let lay_mid = ScrollingPanelLayout::compute(sel_mid, mon);
        assert!(!lay_mid.placed_on_left);
        assert!(lay_mid.win_rect.left + 8 > sel_mid.right);
        assert!(lay_mid.win_rect.right - 8 <= mon.work_area.right);

        // Selection touching right edge -> automatically flips to the LEFT side.
        let sel_right = ScreenRect::new(1100, 150, 1900, 680);
        let lay_right = ScrollingPanelLayout::compute(sel_right, mon);
        assert!(lay_right.placed_on_left);
        assert!(lay_right.win_rect.right - 8 < sel_right.left);
        assert!(lay_right.win_rect.left + 8 >= mon.work_area.left);

        // Check button non-overlap at both 100% and 150% DPI.
        for dpi in [96u32, 144u32] {
            let m = MonitorInfo {
                bounds: ScreenRect::new(0, 0, 1920, 1080),
                work_area: ScreenRect::new(0, 0, 1920, 1040),
                dpi,
            };
            let lay = ScrollingPanelLayout::compute(sel_mid, m);
            assert!(lay.btn_auto.right < lay.btn_manual.left);
            assert!(lay.btn_cancel.right < lay.btn_finish.left);
            assert!(lay.preview_rect.bottom < lay.mode_bar_rect.top);
            assert!(lay.mode_bar_rect.bottom < lay.btn_cancel.top);

            // Exercise full native pixmap render path at this DPI.
            let sample_thumb = vec![235u8; 80 * 180 * 4];
            let pm = render_panel_pixmap(
                &lay,
                ScrollMode::Auto,
                700,
                2480,
                6,
                "移动鼠标或按键可随时暂停",
                Some(PanelButton::Finish),
                Some((&sample_thumb, 80, 180)),
            )
            .expect("render panel pixmap");
            assert_eq!(pm.width(), lay.win_rect.width() as u32);
            assert_eq!(pm.height(), lay.win_rect.height() as u32);

            if let Ok(dir) = std::env::var("LIMES_DUMP_VISUAL_CHECK_DIR") {
                let name = format!("visual_scroll_panel_{dpi}dpi.png");
                let out_path = std::path::PathBuf::from(dir).join(name);
                if let Some(parent) = out_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let png = crate::screenshot::clipboard_img::encode_rgba_to_png(
                    pm.data(),
                    pm.width(),
                    pm.height(),
                )
                .expect("encode panel png");
                std::fs::write(&out_path, png).expect("write scroll panel png");
            }
        }
    }
}
