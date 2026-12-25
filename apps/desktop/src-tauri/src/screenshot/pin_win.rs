//! Pure Win32 `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP` Pin-to-Screen
//! floating windows rendered end-to-end with Direct2D 1.1 + DirectComposition + DirectWrite.
//!
//! Architecture highlights:
//! - Zero WebView2, zero `winit`/`tao` conflict, zero `WS_EX_LAYERED` mixing, zero CPU resize/blitting.
//! - All pinned windows share ONE dedicated Win32 message thread (`limes-pin-manager`) and ONE
//!   shared [`GpuContext`] (`Hardware` with seamless `WARP` fallback).
//! - Each image is uploaded to GPU VRAM once as an `ID2D1Bitmap1`; drag moves use `SWP_NOREDRAW`,
//!   rapid wheel zoom coalesces queued `WM_MOUSEWHEEL` deltas before one GPU `ResizeBuffers` +
//!   `DrawBitmap(..., HIGH_QUALITY_CUBIC)`, and `Ctrl+Wheel` opacity skips `ResizeBuffers` entirely.
//! - Automatic device-lost recovery rebuilds the GPU context, recreates the window's DirectComposition
//!   surface, and re-uploads the original RGBA texture if the driver resets.

#![cfg(target_os = "windows")]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT, ID2D1Bitmap1,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_METRICS, IDWriteTextFormat,
};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_DBLCLKS, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, HWND_TOPMOST, IDC_SIZEALL, KillTimer, LoadCursorW, MF_SEPARATOR, MF_STRING, MSG,
    PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostMessageW, PostThreadMessageW, RegisterClassW,
    SW_SHOW, SWP_NOACTIVATE, SWP_NOREDRAW, SWP_NOSIZE, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TPM_TOPALIGN, TrackPopupMenu, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_NULL, WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::capture_win::{enable_per_monitor_v2_for_thread, show_native_save_png_dialog};
use super::clipboard_img::encode_rgba_to_png;
use super::gpu_d2d::{ComApartmentGuard, DCompSurface, GpuBackendKind, GpuContext};

const PIN_CLASS_NAME: &str = "LimesNativePinWindowGpuV2";
const WS_EX_NOREDIRECTIONBITMAP_FLAG: u32 = 0x0020_0000;
const WM_SPAWN_PIN: u32 = WM_USER + 70;
const WM_CLOSE_ALL_PINS: u32 = WM_USER + 71;
const WM_CAPTURECHANGED_MSG: u32 = 0x0215;
const TIMER_HUD_CLEAR: usize = 201;

const SHADOW_PAD: i32 = 6;
const MK_CONTROL_BIT: u32 = 0x0008;
const WHEEL_DELTA_F32: f32 = 120.0;
const MIN_SCALE: f32 = 0.10;
const MAX_SCALE: f32 = 4.00;
const MIN_OPACITY: f32 = 0.20;
const MAX_OPACITY: f32 = 1.00;
const HUD_FONT_FAMILY: &str = "Microsoft YaHei UI";
const HUD_FONT_SIZE_PX: f32 = 12.0;

const MENU_COPY: u32 = 1001;
const MENU_SEND_CHAT: u32 = 1002;
const MENU_OCR: u32 = 1003;
const MENU_SAVE: u32 = 1004;
const MENU_RESET: u32 = 1005;
const MENU_CLOSE: u32 = 1006;

#[derive(Debug, Clone)]
pub enum PinCallbackAction {
    CopyImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    SendToChat {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    OcrImage {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    SavedFile {
        path: String,
    },
    Error(String),
}

pub type PinActionCallback = std::sync::Arc<dyn Fn(PinCallbackAction) + Send + Sync + 'static>;

pub struct PinCreateRequest {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub screen_x: i32,
    pub screen_y: i32,
    pub callback: PinActionCallback,
}

static REGISTER_PIN_CLASS: Once = Once::new();
static PIN_START_LOCK: Mutex<()> = Mutex::new(());
static PIN_MANAGER_TID: AtomicU32 = AtomicU32::new(0);
static ACTIVE_PIN_COUNT: AtomicUsize = AtomicUsize::new(0);
static PENDING_PINS: OnceLock<Mutex<VecDeque<PinCreateRequest>>> = OnceLock::new();
static LIVE_PIN_HWNDS: OnceLock<Mutex<Vec<isize>>> = OnceLock::new();

thread_local! {
    /// Shared GPU context owned by the single `limes-pin-manager` thread (or test thread).
    static THREAD_GPU_CTX: RefCell<Option<GpuContext>> = const { RefCell::new(None) };
}

fn ensure_thread_gpu_context() -> Result<GpuContext, String> {
    if let Some(existing) = THREAD_GPU_CTX.with(|cell| cell.borrow().clone()) {
        return Ok(existing);
    }
    let created = GpuContext::new()?;
    THREAD_GPU_CTX.with(|cell| {
        *cell.borrow_mut() = Some(created.clone());
    });
    Ok(created)
}

fn rebuild_thread_gpu_context() -> Result<GpuContext, String> {
    THREAD_GPU_CTX.with(|cell| {
        *cell.borrow_mut() = None;
    });
    let created = GpuContext::new()?;
    THREAD_GPU_CTX.with(|cell| {
        *cell.borrow_mut() = Some(created.clone());
    });
    Ok(created)
}

fn drop_thread_gpu_context() {
    THREAD_GPU_CTX.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

fn pending_queue() -> &'static Mutex<VecDeque<PinCreateRequest>> {
    PENDING_PINS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn live_hwnds() -> &'static Mutex<Vec<isize>> {
    LIVE_PIN_HWNDS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn active_pin_count() -> usize {
    ACTIVE_PIN_COUNT.load(Ordering::Acquire)
}

/// Spawns a new native always-on-top Win32 GPU Pin-to-Screen window on the shared pin manager thread.
pub fn spawn_pin_window(req: PinCreateRequest) -> Result<(), String> {
    if req.width == 0 || req.height == 0 {
        return Err("无法贴图：图片尺寸无效".to_string());
    }
    let expected = (req.width as usize)
        .checked_mul(req.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "无法贴图：图片尺寸溢出".to_string())?;
    if req.rgba.len() != expected {
        return Err(format!(
            "无法贴图：RGBA 字节长度不匹配（期望 {expected}，实际 {}）",
            req.rgba.len()
        ));
    }
    ensure_pin_thread_started()?;

    if let Ok(mut q) = pending_queue().lock() {
        q.push_back(req);
    } else {
        return Err("贴图任务队列不可用".to_string());
    }

    let tid = PIN_MANAGER_TID.load(Ordering::Acquire);
    if tid == 0 {
        if let Ok(mut q) = pending_queue().lock() {
            q.pop_back();
        }
        return Err("贴图管理线程未运行".to_string());
    }
    // SAFETY: Posts custom spawn notification to our own live Win32 pin manager thread.
    let posted = unsafe { PostThreadMessageW(tid, WM_SPAWN_PIN, 0, 0) };
    if posted == 0 {
        if let Ok(mut q) = pending_queue().lock() {
            q.pop_back();
        }
        return Err("投递贴图创建消息失败".to_string());
    }
    Ok(())
}

/// Closes all active pinned windows cleanly (called when Limes exits completely).
pub fn close_all_pin_windows() {
    let tid = PIN_MANAGER_TID.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: Posts close-all message to our pin manager thread.
        unsafe {
            PostThreadMessageW(tid, WM_CLOSE_ALL_PINS, 0, 0);
        }
    }
}

fn ensure_pin_thread_started() -> Result<(), String> {
    if PIN_MANAGER_TID.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    let _start_guard = PIN_START_LOCK
        .lock()
        .map_err(|_| "贴图线程启动锁异常".to_string())?;
    if PIN_MANAGER_TID.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<u32, String>>(1);
    std::thread::Builder::new()
        .name("limes-pin-manager".to_string())
        .spawn(move || run_pin_manager_loop(tx))
        .map_err(|e| format!("启动贴图窗口线程失败：{e}"))?;

    match rx.recv_timeout(std::time::Duration::from_secs(2)) {
        Ok(Ok(tid)) => {
            PIN_MANAGER_TID.store(tid, Ordering::Release);
            Ok(())
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err("等待贴图管理线程就绪超时".to_string()),
    }
}

enum RenderFailure {
    DeviceLost(String),
    Other(String),
}

struct PinWindowState {
    hwnd: HWND,
    /// Original straight RGBA8 buffer kept strictly for Copy / SendToChat / OCR / SaveAs / DeviceLost recovery.
    rgba: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    pos_x: i32,
    pos_y: i32,
    scale: f32,
    opacity: f32,
    dragging: bool,
    drag_start_cursor: POINT,
    drag_start_pos: (i32, i32),
    hud_label: Option<String>,
    surface: Option<DCompSurface>,
    gpu_bitmap: Option<ID2D1Bitmap1>,
    hud_text_format: Option<IDWriteTextFormat>,
    gpu_generation: u64,
    max_bitmap_dim: u32,
    needs_dcomp_commit: bool,
    callback: PinActionCallback,
}

fn default_pin_file_name(ts: &str) -> String {
    format!("Rete_贴图_{ts}.png")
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

impl PinWindowState {
    fn scaled_image_dims(&self) -> (u32, u32) {
        let max_img_dim = self
            .max_bitmap_dim
            .max(2048)
            .saturating_sub((SHADOW_PAD as u32) * 2)
            .clamp(24, 4096) as f32;
        let sw = ((self.orig_w as f32) * self.scale)
            .round()
            .clamp(24.0, max_img_dim) as u32;
        let sh = ((self.orig_h as f32) * self.scale)
            .round()
            .clamp(24.0, max_img_dim) as u32;
        (sw, sh)
    }

    fn window_dims(&self) -> (i32, i32) {
        let (sw, sh) = self.scaled_image_dims();
        (sw as i32 + SHADOW_PAD * 2, sh as i32 + SHADOW_PAD * 2)
    }

    fn show_hud(&mut self, text: String) {
        self.hud_label = Some(text);
        if !self.hwnd.is_null() {
            // SAFETY: Valid pin window timer handle.
            unsafe {
                SetTimer(self.hwnd, TIMER_HUD_CLEAR, 850, None);
            }
        }
    }

    /// Explicitly drops all GPU / DirectComposition COM resources owned by this window.
    fn release_gpu_resources(&mut self) {
        self.gpu_bitmap = None;
        self.hud_text_format = None;
        self.surface = None;
        self.gpu_generation = 0;
    }

    fn ensure_gpu_resources(
        &mut self,
        gpu: &GpuContext,
        win_w: u32,
        win_h: u32,
    ) -> Result<(), String> {
        if self.surface.is_none() {
            let surface = DCompSurface::create_for_hwnd(gpu, WinHwnd(self.hwnd), win_w, win_h)?;
            // SAFETY: Queries the device context's maximum supported bitmap dimension.
            self.max_bitmap_dim = unsafe { surface.d2d_context.GetMaximumBitmapSize() }.max(2048);
            self.surface = Some(surface);
            self.gpu_bitmap = None;
            self.gpu_generation = gpu.generation;
            self.needs_dcomp_commit = true;
        }
        if self.gpu_bitmap.is_none()
            && let Some(surface) = &self.surface
        {
            let bitmap = gpu.upload_rgba8_to_d2d_bitmap(
                &surface.d2d_context,
                &self.rgba,
                self.orig_w,
                self.orig_h,
            )?;
            self.gpu_bitmap = Some(bitmap);
        }
        if self.hud_text_format.is_none() {
            match gpu.create_hud_text_format(HUD_FONT_FAMILY, HUD_FONT_SIZE_PX) {
                Ok(fmt) => self.hud_text_format = Some(fmt),
                Err(err) => tracing::warn!(%err, "failed to create DirectWrite HUD text format"),
            }
        }
        Ok(())
    }

    /// Renders the pin window purely on GPU via Direct2D + DirectComposition.
    ///
    /// Automatically attempts one full device-lost recovery (`GpuContext` rebuild + surface
    /// recreation + RGBA texture re-upload) if DXGI signals `DEVICE_REMOVED` or `DEVICE_RESET`.
    fn render_gpu(&mut self, resize_needed: bool) -> Result<(), String> {
        if self.hwnd.is_null() {
            return Ok(());
        }
        let mut last_err = String::new();
        for attempt in 0..2 {
            let gpu = if attempt == 0 {
                match ensure_thread_gpu_context() {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!(%e, "GPU context initialization failed for pin window");
                        return Err(e);
                    }
                }
            } else {
                self.release_gpu_resources();
                match rebuild_thread_gpu_context() {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!(%e, "GPU context rebuild failed after device lost");
                        return Err(e);
                    }
                }
            };

            match self.render_gpu_once(&gpu, resize_needed) {
                Ok(()) => return Ok(()),
                Err(RenderFailure::DeviceLost(err)) if attempt == 0 => {
                    tracing::warn!(%err, "DXGI device lost in pin window; rebuilding GPU context and retrying");
                    last_err = err;
                }
                Err(RenderFailure::DeviceLost(err)) | Err(RenderFailure::Other(err)) => {
                    tracing::warn!(%err, attempt, "GPU pin window render failed");
                    return Err(err);
                }
            }
        }
        Err(last_err)
    }

    fn render_gpu_once(
        &mut self,
        gpu: &GpuContext,
        resize_needed: bool,
    ) -> Result<(), RenderFailure> {
        // If a sibling pin window already triggered a `GpuContext` rebuild after device loss,
        // drop this window's stale COM objects and recreate them against the new generation.
        if self.surface.is_some() && self.gpu_generation != gpu.generation {
            tracing::info!(
                old_gen = self.gpu_generation,
                new_gen = gpu.generation,
                "GPU context generation changed; recreating pin window surface and bitmap"
            );
            self.release_gpu_resources();
        }

        let (img_w, img_h) = self.scaled_image_dims();
        let win_w = img_w + (SHADOW_PAD as u32) * 2;
        let win_h = img_h + (SHADOW_PAD as u32) * 2;

        // If the window size changed and we already have a live surface, sync window bounds and
        // resize the swap chain backbuffers safely (releasing D2D target ref first inside `resize_raw`).
        let mut surface_just_created = self.surface.is_none();
        if resize_needed && !surface_just_created {
            // SAFETY: Moves & resizes the live pin HWND without redrawing or stealing focus.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    self.pos_x,
                    self.pos_y,
                    win_w as i32,
                    win_h as i32,
                    SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            }
            if let Some(surface) = &mut self.surface
                && let Err(e) = surface.resize_raw(win_w, win_h)
            {
                let msg = format!("调整贴图 SwapChain 尺寸失败：{e}");
                return if GpuContext::is_device_lost(&e) {
                    Err(RenderFailure::DeviceLost(msg))
                } else {
                    Err(RenderFailure::Other(msg))
                };
            }
            self.needs_dcomp_commit = true;
        }

        if let Err(e) = self.ensure_gpu_resources(gpu, win_w, win_h) {
            return Err(RenderFailure::Other(e));
        }
        if surface_just_created {
            // Ensure HWND bounds match initial surface dimensions cleanly.
            // SAFETY: Standard window positioning with `SWP_NOREDRAW` (DComp handles presentation).
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    self.pos_x,
                    self.pos_y,
                    win_w as i32,
                    win_h as i32,
                    SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            }
        }
        // In case an earlier surface failed mid-way and was recreated in `ensure_gpu_resources`.
        surface_just_created |= self.needs_dcomp_commit;

        let Some(surface) = &self.surface else {
            return Err(RenderFailure::Other("贴图 DCompSurface 缺失".to_string()));
        };
        let Some(gpu_bitmap) = &self.gpu_bitmap else {
            return Err(RenderFailure::Other("贴图 GPU 位图缺失".to_string()));
        };
        let dc = &surface.d2d_context;
        let opacity = self.opacity.clamp(MIN_OPACITY, MAX_OPACITY);

        // SAFETY: Valid Direct2D draw bracket strictly paired with `EndDraw()`.
        let draw_result: windows::core::Result<()> = unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let brush =
                dc.CreateSolidColorBrush(&rgba8_f(15, 23, 42, (16.0 / 255.0) * opacity), None);
            if let Ok(brush) = brush {
                // 1. Soft multi-layer drop shadow (`slate-900`, zero blue).
                let shadow_layers = [
                    (5.0f32, 2.0f32, 16.0f32 / 255.0),
                    (3.0, 1.5, 28.0 / 255.0),
                    (1.5, 0.8, 44.0 / 255.0),
                ];
                let fx = SHADOW_PAD as f32;
                let fy = SHADOW_PAD as f32;
                let fw = img_w as f32;
                let fh = img_h as f32;
                for (sp, dy, alpha) in shadow_layers {
                    brush.SetColor(&rgba8_f(15, 23, 42, alpha * opacity));
                    let left = fx - sp;
                    let top = fy - sp * 0.5 + dy;
                    let radius = (sp + 2.0).min(8.0);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left,
                            top,
                            right: left + fw + sp * 2.0,
                            bottom: top + fh + sp * 1.5,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    };
                    dc.FillRoundedRectangle(&rr, &brush);
                }

                // 2. Adaptive GPU bitmap draw (cubic on hardware GPUs, linear on WARP software GPU).
                let dst_rect = D2D_RECT_F {
                    left: fx,
                    top: fy,
                    right: fx + fw,
                    bottom: fy + fh,
                };
                let interp_mode = match gpu.backend {
                    GpuBackendKind::Hardware => D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    GpuBackendKind::Warp => D2D1_INTERPOLATION_MODE_LINEAR,
                };
                dc.DrawBitmap(
                    gpu_bitmap,
                    Some(&dst_rect),
                    opacity,
                    interp_mode,
                    None,
                    None,
                );

                // 3. Crisp 1px thin dark-gray outer border + faint 1px inner highlight (no blue, no dashes).
                brush.SetColor(&rgba8_f(15, 23, 42, 0.35 * opacity));
                let outer_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: fx - 0.5,
                        top: fy - 0.5,
                        right: fx + fw + 0.5,
                        bottom: fy + fh + 0.5,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                dc.DrawRoundedRectangle(&outer_rr, &brush, 1.0, None);

                if img_w >= 8 && img_h >= 8 {
                    brush.SetColor(&rgba8_f(255, 255, 255, 0.35 * opacity));
                    let inner_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: fx + 0.5,
                            top: fy + 0.5,
                            right: fx + fw - 0.5,
                            bottom: fy + fh - 0.5,
                        },
                        radiusX: 1.0,
                        radiusY: 1.0,
                    };
                    dc.DrawRoundedRectangle(&inner_rr, &brush, 1.0, None);
                }

                // 4. Optional transient zoom / opacity HUD pill rendered via DirectWrite.
                if let Some(label) = &self.hud_label
                    && let Some(text_fmt) = &self.hud_text_format
                    && img_w >= 64
                    && img_h >= 36
                {
                    let label_w: Vec<u16> = label.encode_utf16().collect();
                    let (tw, th) = measure_dwrite_text(gpu, &label_w, text_fmt, fw - 12.0);
                    let pill_w = (tw + 16.0).clamp(32.0, (fw - 8.0).max(32.0));
                    let pill_h = (th + 8.0).clamp(20.0, (fh - 8.0).max(20.0));
                    let px = fx + fw - pill_w - 6.0;
                    let py = fy + fh - pill_h - 6.0;
                    let pill_rect = D2D_RECT_F {
                        left: px,
                        top: py,
                        right: px + pill_w,
                        bottom: py + pill_h,
                    };
                    brush.SetColor(&rgba8_f(15, 23, 42, 218.0 / 255.0));
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: pill_rect,
                            radiusX: 5.0,
                            radiusY: 5.0,
                        },
                        &brush,
                    );
                    brush.SetColor(&D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    });
                    dc.DrawText(
                        &label_w,
                        text_fmt,
                        &pill_rect,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            dc.EndDraw(None, None)
        };

        if let Err(e) = draw_result {
            let msg = format!("Direct2D EndDraw 失败：{e}");
            return if GpuContext::is_device_lost(&e) {
                Err(RenderFailure::DeviceLost(msg))
            } else {
                Err(RenderFailure::Other(msg))
            };
        }

        // Synchronize coalesced resize frames to VSync (1), while opacity/HUD/initial updates present immediately (0).
        let sync_interval = u32::from(resize_needed);
        if let Err(e) = surface.present(sync_interval) {
            let msg = format!("DXGI Present 失败：{e}");
            return if GpuContext::is_device_lost(&e) {
                Err(RenderFailure::DeviceLost(msg))
            } else {
                Err(RenderFailure::Other(msg))
            };
        }

        if surface_just_created || resize_needed {
            if let Err(e) = gpu.commit() {
                let msg = format!("DirectComposition Commit 失败：{e}");
                return if GpuContext::is_device_lost(&e) {
                    Err(RenderFailure::DeviceLost(msg))
                } else {
                    Err(RenderFailure::Other(msg))
                };
            }
            self.needs_dcomp_commit = false;
        }
        Ok(())
    }

    fn apply_reset(&mut self) {
        let old_dims = self.window_dims();
        self.scale = 1.0;
        self.opacity = 1.0;
        let resize_needed = self.window_dims() != old_dims;
        self.show_hud("100%".to_string());
        let _ = self.render_gpu(resize_needed);
    }

    fn trigger_copy(&self) {
        (self.callback)(PinCallbackAction::CopyImage {
            rgba: self.rgba.clone(),
            width: self.orig_w,
            height: self.orig_h,
        });
    }

    fn trigger_send_to_chat(&self) {
        (self.callback)(PinCallbackAction::SendToChat {
            rgba: self.rgba.clone(),
            width: self.orig_w,
            height: self.orig_h,
        });
    }

    fn trigger_ocr(&self) {
        (self.callback)(PinCallbackAction::OcrImage {
            rgba: self.rgba.clone(),
            width: self.orig_w,
            height: self.orig_h,
        });
    }

    fn trigger_save_as(&self) {
        let Ok(png_bytes) = encode_rgba_to_png(&self.rgba, self.orig_w, self.orig_h) else {
            (self.callback)(PinCallbackAction::Error("贴图编码失败".to_string()));
            return;
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let ts = lm_storage::format_timestamp_local(now_ms, 480).replace(['-', ':', ' '], "");
        let default_name = default_pin_file_name(&ts);
        if let Some(path) = show_native_save_png_dialog(self.hwnd, &default_name) {
            match std::fs::write(&path, &png_bytes) {
                Ok(()) => (self.callback)(PinCallbackAction::SavedFile {
                    path: path.to_string_lossy().into_owned(),
                }),
                Err(e) => (self.callback)(PinCallbackAction::Error(format!("保存贴图失败：{e}"))),
            }
        }
    }

    fn open_context_menu(&mut self) {
        let to_w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: Builds native Win32 popup menu and handles the synchronously returned command ID.
        let cmd = unsafe {
            GetCursorPos(&mut pt);
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return;
            }
            AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_COPY as usize,
                to_w("一键复制\tCtrl+C").as_ptr(),
            );
            AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_SEND_CHAT as usize,
                to_w("发送到当前聊天").as_ptr(),
            );
            AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_OCR as usize,
                to_w("识别文字 (OCR)").as_ptr(),
            );
            AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_SAVE as usize,
                to_w("另存为...\tCtrl+S").as_ptr(),
            );
            AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_RESET as usize,
                to_w("还原 100% 大小与透明度").as_ptr(),
            );
            AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_CLOSE as usize,
                to_w("关闭贴图\tEsc").as_ptr(),
            );

            SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                std::ptr::null(),
            ) as u32;
            // Per Win32 contract, post WM_NULL after TrackPopupMenu so menu dismissal completes cleanly.
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(hmenu);
            chosen
        };

        match cmd {
            MENU_COPY => self.trigger_copy(),
            MENU_SEND_CHAT => self.trigger_send_to_chat(),
            MENU_OCR => self.trigger_ocr(),
            MENU_SAVE => self.trigger_save_as(),
            MENU_RESET => self.apply_reset(),
            MENU_CLOSE => {
                // SAFETY: Posts `WM_CLOSE` asynchronously so `DestroyWindow` runs outside `&mut PinWindowState`.
                unsafe {
                    PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                }
            }
            _ => {}
        }
    }
}

fn measure_dwrite_text(
    gpu: &GpuContext,
    text_utf16: &[u16],
    text_fmt: &IDWriteTextFormat,
    max_width: f32,
) -> (f32, f32) {
    let mw = max_width.max(32.0);
    // SAFETY: Valid DirectWrite factory and format created on the same UI thread.
    let layout_res = unsafe {
        gpu.dwrite_factory
            .CreateTextLayout(text_utf16, text_fmt, mw, 48.0)
    };
    let Ok(layout) = layout_res else {
        return ((text_utf16.len() as f32) * 8.0, 16.0);
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    // SAFETY: Writes layout metrics into stack struct.
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        (
            metrics.widthIncludingTrailingWhitespace.ceil(),
            metrics.height.ceil(),
        )
    } else {
        ((text_utf16.len() as f32) * 8.0, 16.0)
    }
}

fn is_ctrl_down() -> bool {
    // SAFETY: Standard Win32 modifier key query.
    (unsafe { GetKeyState(VK_CONTROL as i32) } as u16 & 0x8000) != 0
}

/// Coalesces consecutive queued `WM_MOUSEWHEEL` messages for `hwnd` that share the same `Ctrl`
/// modifier state, leaving any message with a different modifier untouched in the queue.
fn coalesce_wheel_delta(hwnd: HWND, initial_wparam: WPARAM) -> (i32, bool) {
    let mut total_delta: i32 = i32::from(((initial_wparam >> 16) as u16) as i16);
    let initial_ctrl_flag = ((initial_wparam & 0xFFFF) as u32 & MK_CONTROL_BIT) != 0;
    let is_ctrl = initial_ctrl_flag || is_ctrl_down();

    let mut next_msg: MSG = unsafe { std::mem::zeroed() };
    for _ in 0..64 {
        // SAFETY: Inspects next queued wheel message for this window without removing it yet.
        let has_next = unsafe {
            PeekMessageW(
                &mut next_msg,
                hwnd,
                WM_MOUSEWHEEL,
                WM_MOUSEWHEEL,
                PM_NOREMOVE,
            )
        };
        if has_next == 0 {
            break;
        }
        let next_ctrl_flag = ((next_msg.wParam & 0xFFFF) as u32 & MK_CONTROL_BIT) != 0;
        if next_ctrl_flag != initial_ctrl_flag {
            break;
        }
        // SAFETY: Matches modifier state; remove and fold into `total_delta`.
        let removed =
            unsafe { PeekMessageW(&mut next_msg, hwnd, WM_MOUSEWHEEL, WM_MOUSEWHEEL, PM_REMOVE) };
        if removed == 0 {
            break;
        }
        total_delta =
            total_delta.saturating_add(i32::from(((next_msg.wParam >> 16) as u16) as i16));
    }
    (total_delta, is_ctrl)
}

unsafe extern "system" fn pin_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        pin_wnd_proc_inner(hwnd, msg, wparam, lparam)
    }));
    match res {
        Ok(ret) => ret,
        Err(payload) => {
            let reason = super::panic_payload_to_string(&*payload);
            tracing::error!(msg, %reason, "panic caught in screenshot pin_wnd_proc");
            unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            0
        }
    }
}

unsafe fn pin_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Handle `WM_CLOSE` before borrowing `GWLP_USERDATA` as `&mut PinWindowState` so synchronous
    // `DestroyWindow` -> `WM_DESTROY` -> `WM_NCDESTROY` teardown cannot alias or UAF `state`.
    if msg == WM_CLOSE {
        unsafe {
            DestroyWindow(hwnd);
        }
        return 0;
    }

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PinWindowState };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_LBUTTONDOWN => {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                SetCapture(hwnd);
            }
            state.dragging = true;
            state.drag_start_cursor = pt;
            state.drag_start_pos = (state.pos_x, state.pos_y);
            0
        }
        WM_MOUSEMOVE => {
            if state.dragging {
                let mut pt = POINT { x: 0, y: 0 };
                unsafe {
                    GetCursorPos(&mut pt);
                }
                let new_x = state.drag_start_pos.0 + (pt.x - state.drag_start_cursor.x);
                let new_y = state.drag_start_pos.1 + (pt.y - state.drag_start_cursor.y);
                if new_x != state.pos_x || new_y != state.pos_y {
                    state.pos_x = new_x;
                    state.pos_y = new_y;
                    // Pure window move: 0 redraw, 0 ResizeBuffers, 0 CPU pixel copy.
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            state.pos_x,
                            state.pos_y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                        );
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if state.dragging {
                state.dragging = false;
                unsafe {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                }
            }
            0
        }
        WM_CAPTURECHANGED_MSG => {
            if (lparam as HWND) != hwnd {
                state.dragging = false;
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            0
        }
        WM_RBUTTONUP => {
            state.open_context_menu();
            0
        }
        WM_MOUSEWHEEL => {
            let (total_delta, is_ctrl) = coalesce_wheel_delta(hwnd, wparam);
            if total_delta == 0 {
                return 0;
            }
            let steps = total_delta as f32 / WHEEL_DELTA_F32;

            if is_ctrl {
                // Opacity adjustment NEVER calls `ResizeBuffers`.
                let new_opacity = (state.opacity + steps * 0.10).clamp(MIN_OPACITY, MAX_OPACITY);
                if (new_opacity - state.opacity).abs() > 1e-4 {
                    state.opacity = new_opacity;
                }
                let pct = (state.opacity * 100.0).round() as i32;
                state.show_hud(format!("透明度 {pct}%"));
                let _ = state.render_gpu(false);
            } else {
                // Coalesced multiplicative zoom anchored cleanly around the mouse cursor.
                let old_scale = state.scale;
                let (old_w, old_h) = state.scaled_image_dims();
                let new_scale = (old_scale * 1.10_f32.powf(steps)).clamp(MIN_SCALE, MAX_SCALE);
                if (new_scale - old_scale).abs() > 1e-4 {
                    let mut pt = POINT { x: 0, y: 0 };
                    unsafe {
                        GetCursorPos(&mut pt);
                    }
                    let rel_x = (pt.x - (state.pos_x + SHADOW_PAD)) as f32;
                    let rel_y = (pt.y - (state.pos_y + SHADOW_PAD)) as f32;
                    state.scale = new_scale;
                    let (new_w, new_h) = state.scaled_image_dims();
                    let rx = new_w as f32 / old_w.max(1) as f32;
                    let ry = new_h as f32 / old_h.max(1) as f32;
                    state.pos_x = (pt.x as f32 - rel_x * rx - SHADOW_PAD as f32).round() as i32;
                    state.pos_y = (pt.y as f32 - rel_y * ry - SHADOW_PAD as f32).round() as i32;

                    let pct = (state.scale * 100.0).round() as i32;
                    state.show_hud(format!("{pct}%"));
                    let resize_needed = new_w != old_w || new_h != old_h;
                    let _ = state.render_gpu(resize_needed);
                }
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as i32;
            let ctrl = is_ctrl_down();
            if vk == VK_ESCAPE as i32 {
                unsafe {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            } else if ctrl && vk == 'C' as i32 {
                state.trigger_copy();
            } else if ctrl && vk == 'S' as i32 {
                state.trigger_save_as();
            } else if vk == '0' as i32 {
                state.apply_reset();
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_HUD_CLEAR {
                unsafe {
                    KillTimer(hwnd, TIMER_HUD_CLEAR);
                }
                state.hud_label = None;
                let _ = state.render_gpu(false);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_HUD_CLEAR);
                state.dragging = false;
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            // Release all COM/GPU/DirectComposition objects bound to this HWND before teardown completes.
            state.release_gpu_resources();
            if let Ok(mut list) = live_hwnds().lock() {
                list.retain(|&h| h != hwnd as isize);
            }
            ACTIVE_PIN_COUNT.fetch_sub(1, Ordering::AcqRel);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCDESTROY => {
            // Reclaim heap-allocated `PinWindowState` (including RGBA buffer) cleanly on teardown.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Computes a comfortable initial display scale and clamped screen origin for a new pin window,
/// ensuring very tall scrolling screenshots fit neatly inside the active monitor work area.
fn compute_initial_pin_placement(
    orig_w: u32,
    orig_h: u32,
    screen_x: i32,
    screen_y: i32,
) -> (f32, i32, i32) {
    // SAFETY: Standard Win32 monitor work-area query for `(screen_x, screen_y)`.
    let (wl, wt, wr, wb) = unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: screen_x,
                y: screen_y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
            (
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            )
        } else {
            (0, 0, 1920, 1040)
        }
    };

    let max_w = ((wr - wl) as f32 * 0.85).max(120.0);
    let max_h = ((wb - wt) as f32 * 0.85).max(120.0);
    let scale = if (orig_w as f32) > max_w || (orig_h as f32) > max_h {
        (max_w / (orig_w.max(1) as f32))
            .min(max_h / (orig_h.max(1) as f32))
            .clamp(MIN_SCALE, 1.0)
    } else {
        1.0
    };

    let disp_w = ((orig_w as f32) * scale).round() as i32;
    let disp_h = ((orig_h as f32) * scale).round() as i32;
    let clamped_x = screen_x.clamp(wl + 16, (wr - 16 - disp_w).max(wl + 16));
    let clamped_y = screen_y.clamp(wt + 16, (wb - 16 - disp_h).max(wt + 16));
    (scale, clamped_x, clamped_y)
}

fn create_pin_window_on_thread(req: PinCreateRequest) -> Option<HWND> {
    if let Err(err) = ensure_thread_gpu_context() {
        tracing::warn!(%err, "failed to initialize GPU context before creating pin window");
        (req.callback)(PinCallbackAction::Error(format!(
            "初始化贴图 GPU 渲染引擎失败：{err}"
        )));
        return None;
    }

    let class_w: Vec<u16> = PIN_CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let title_w: Vec<u16> = "Rete Pin\0".encode_utf16().collect();

    // SAFETY: Registers pin window class once per process.
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
    REGISTER_PIN_CLASS.call_once(|| unsafe {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(pin_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_SIZEALL),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_w.as_ptr(),
        };
        RegisterClassW(&wc);
    });

    let (init_scale, init_x, init_y) =
        compute_initial_pin_placement(req.width, req.height, req.screen_x, req.screen_y);

    let callback = req.callback.clone();
    let mut boxed = Box::new(PinWindowState {
        hwnd: std::ptr::null_mut(),
        rgba: req.rgba,
        orig_w: req.width,
        orig_h: req.height,
        pos_x: init_x - SHADOW_PAD,
        pos_y: init_y - SHADOW_PAD,
        scale: init_scale,
        opacity: 1.0,
        dragging: false,
        drag_start_cursor: POINT { x: 0, y: 0 },
        drag_start_pos: (0, 0),
        hud_label: if init_scale < 0.99 {
            Some(format!("{}%", (init_scale * 100.0).round() as i32))
        } else {
            None
        },
        surface: None,
        gpu_bitmap: None,
        hud_text_format: None,
        gpu_generation: 0,
        max_bitmap_dim: 4096,
        needs_dcomp_commit: true,
        callback: req.callback,
    });

    let (win_w, win_h) = boxed.window_dims();
    let pos_x = boxed.pos_x;
    let pos_y = boxed.pos_y;

    // SAFETY: Creates borderless always-on-top DirectComposition tool window (NO `WS_EX_LAYERED`).
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP_FLAG,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            pos_x,
            pos_y,
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        (callback)(PinCallbackAction::Error("创建贴图原生窗口失败".to_string()));
        return None;
    }

    boxed.hwnd = hwnd;
    let raw_ptr = Box::into_raw(boxed);
    // Track lifecycle before ShowWindow/SetWindowPos so a synchronous WM_DESTROY cannot underflow count.
    ACTIVE_PIN_COUNT.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut list) = live_hwnds().lock() {
        list.push(hwnd as isize);
    }
    // SAFETY: Transfers ownership of `raw_ptr` to the Win32 window until `WM_NCDESTROY` drops it.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        let render_res = {
            let state_ref = &mut *raw_ptr;
            state_ref.render_gpu(false)
        };
        if let Err(err) = render_res {
            tracing::warn!(%err, "initial GPU render failed for pin window; destroying cleanly");
            (callback)(PinCallbackAction::Error(format!("渲染贴图失败：{err}")));
            DestroyWindow(hwnd);
            return None;
        }
        ShowWindow(hwnd, SW_SHOW);
        // Ensure Z-order stays topmost without stealing focus unexpectedly.
        let mut rc = std::mem::zeroed();
        GetWindowRect(hwnd, &mut rc);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            pos_x,
            pos_y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
        );
    }
    Some(hwnd)
}

fn run_pin_manager_loop(ready_tx: std::sync::mpsc::SyncSender<Result<u32, String>>) {
    enable_per_monitor_v2_for_thread();
    let _com = match ComApartmentGuard::init() {
        Ok(guard) => Some(guard),
        Err(err) => {
            tracing::warn!(%err, "COM STA initialization returned error on pin manager thread");
            None
        }
    };

    // Ensure a Win32 message queue exists before publishing the thread ID.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: Standard Win32 pattern to force thread message queue creation.
    unsafe {
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        );
    }

    let tid = unsafe { GetCurrentThreadId() };
    let _ = ready_tx.send(Ok(tid));

    loop {
        let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        if msg.hwnd.is_null() {
            match msg.message {
                WM_SPAWN_PIN => {
                    while let Some(req) =
                        pending_queue().lock().ok().and_then(|mut q| q.pop_front())
                    {
                        let _ = create_pin_window_on_thread(req);
                    }
                    continue;
                }
                WM_CLOSE_ALL_PINS => {
                    let handles: Vec<isize> =
                        live_hwnds().lock().map(|g| g.clone()).unwrap_or_default();
                    for h in handles {
                        unsafe {
                            DestroyWindow(h as HWND);
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Destroy all surviving pin windows BEFORE releasing the shared GPU context and clearing `PIN_MANAGER_TID`.
    let remaining: Vec<isize> = live_hwnds().lock().map(|g| g.clone()).unwrap_or_default();
    for h in remaining {
        // SAFETY: Destroys surviving pin windows owned by this exiting manager thread.
        unsafe {
            DestroyWindow(h as HWND);
        }
    }
    drop_thread_gpu_context();
    PIN_MANAGER_TID.store(0, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, SendMessageW, WS_EX_LAYERED,
    };

    #[test]
    fn default_pin_filename_uses_rete_prefix() {
        let name = default_pin_file_name("20261223170000");
        assert!(name.starts_with("Rete_贴图_"));
        assert!(name.ends_with(".png"));
        assert!(!name.contains("Limes"));
    }

    #[test]
    fn gpu_pin_window_creates_resizes_adjusts_opacity_and_reopens_cleanly() {
        enable_per_monitor_v2_for_thread();
        let _com = ComApartmentGuard::init();

        let gpu = ensure_thread_gpu_context().expect("GPU context must initialize");
        let backend = gpu.backend;
        assert!(matches!(
            backend,
            super::super::gpu_d2d::GpuBackendKind::Hardware
                | super::super::gpu_d2d::GpuBackendKind::Warp
        ));

        let width = 120u32;
        let height = 80u32;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[((x * 2) % 256) as u8, ((y * 3) % 256) as u8, 180, 255]);
            }
        }
        let callback: PinActionCallback = std::sync::Arc::new(|_| {});

        let wheel_wparam = |delta: i16, ctrl: bool| -> WPARAM {
            let low = if ctrl { MK_CONTROL_BIT as usize } else { 0 };
            (((delta as u16) as usize) << 16) | low
        };

        for round in 0..3 {
            let req = PinCreateRequest {
                rgba: rgba.clone(),
                width,
                height,
                screen_x: 120 + round * 20,
                screen_y: 120 + round * 20,
                callback: callback.clone(),
            };
            let hwnd = create_pin_window_on_thread(req)
                .expect("GPU pin window must create cleanly on every round");
            assert_eq!(
                active_pin_count(),
                1,
                "round {round} should have 1 active pin"
            );

            // SAFETY: Inspects window extended styles to enforce no `WS_EX_LAYERED` mixing.
            let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
            assert_ne!(
                ex_style & WS_EX_NOREDIRECTIONBITMAP_FLAG,
                0,
                "GPU pin window must enable WS_EX_NOREDIRECTIONBITMAP"
            );
            assert_eq!(
                ex_style & WS_EX_LAYERED,
                0,
                "GPU pin window must NOT mix WS_EX_LAYERED with DXGI SwapChain"
            );

            // Zoom to ~200% via coalesced mouse wheel messages (+840 ~= 7 notches -> 1.1^7 = 1.9487).
            unsafe {
                PostMessageW(hwnd, WM_MOUSEWHEEL, wheel_wparam(360, false), 0);
                PostMessageW(hwnd, WM_MOUSEWHEEL, wheel_wparam(480, false), 0);
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let (scale_up, surface_w_up) = unsafe {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PinWindowState;
                assert!(!ptr.is_null());
                let s = &*ptr;
                (s.scale, s.surface.as_ref().map(|sf| sf.width).unwrap_or(0))
            };
            assert!(
                scale_up > 1.8 && scale_up < 2.1,
                "unexpected scale_up={scale_up}"
            );
            assert!(surface_w_up > width + (SHADOW_PAD as u32) * 2);

            // Zoom down to ~50% via mouse wheel (-1680 = -14 notches -> 1.9487 * 1.1^-14 ~= 0.513).
            unsafe {
                SendMessageW(hwnd, WM_MOUSEWHEEL, wheel_wparam(-1680, false), 0);
            }
            let (scale_down, surface_w_down) = unsafe {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PinWindowState;
                assert!(!ptr.is_null());
                let s = &*ptr;
                (s.scale, s.surface.as_ref().map(|sf| sf.width).unwrap_or(0))
            };
            assert!(
                scale_down > 0.45 && scale_down < 0.60,
                "unexpected scale_down={scale_down}"
            );
            assert!(surface_w_down < width);

            // Reset to 100% via '0' key.
            unsafe {
                SendMessageW(hwnd, WM_KEYDOWN, '0' as usize, 0);
            }
            let (scale_reset, surface_w_reset) = unsafe {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PinWindowState;
                assert!(!ptr.is_null());
                let s = &*ptr;
                (s.scale, s.surface.as_ref().map(|sf| sf.width).unwrap_or(0))
            };
            assert!((scale_reset - 1.0).abs() < 1e-4);
            assert_eq!(surface_w_reset, width + (SHADOW_PAD as u32) * 2);

            // Adjust opacity to 50% via Ctrl+Wheel (-600 = -5 notches -> 1.0 - 0.5 = 0.5).
            unsafe {
                SendMessageW(hwnd, WM_MOUSEWHEEL, wheel_wparam(-600, true), 0);
            }
            let (opacity, surface_w_after_opacity) = unsafe {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PinWindowState;
                assert!(!ptr.is_null());
                let s = &*ptr;
                (
                    s.opacity,
                    s.surface.as_ref().map(|sf| sf.width).unwrap_or(0),
                )
            };
            assert!((opacity - 0.5).abs() < 1e-4, "unexpected opacity={opacity}");
            assert_eq!(surface_w_after_opacity, surface_w_reset);

            // Close via Esc -> asynchronous `WM_CLOSE` -> `DestroyWindow` -> `WM_DESTROY` -> `WM_NCDESTROY`
            // to ensure zero aliasing UAF or teardown hang across repeated open/close rounds.
            unsafe {
                SendMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 0);
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            assert_eq!(
                active_pin_count(),
                0,
                "round {round} must decrement active_pin_count to 0"
            );
            let live_empty = live_hwnds().lock().map(|g| g.is_empty()).unwrap_or(false);
            assert!(live_empty, "round {round} must clear live_hwnds");
        }

        drop_thread_gpu_context();
    }
}
