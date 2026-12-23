//! Pure Win32 `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED` Pin-to-Screen floating windows.
//!
//! Architecture highlights:
//! - Zero WebView2, zero `winit`/`tao` conflict.
//! - All pinned windows run on a SINGLE dedicated native Win32 message thread (`limes-pin-manager`).
//! - Temporary GDI layered surface handles are released immediately after `UpdateLayeredWindow`,
//!   keeping steady-state per-pin memory to just the cropped RGBA buffer (typically < 2 MB, well below 5 MB).
//! - Supports drag-to-move, smooth mouse-wheel zoom (10%–400%), `Ctrl+Wheel` opacity (20%–100%),
//!   double-click / Esc close, `Ctrl+C` dual-format copy, `Ctrl+S` save, and native right-click menu.

#![cfg(target_os = "windows")]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use image::{RgbaImage, imageops};
use tiny_skia::{Color, Pixmap};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_DBLCLKS, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, HWND_TOPMOST, IDC_SIZEALL, KillTimer, LoadCursorW, MF_SEPARATOR, MF_STRING, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassW, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOSIZE, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu, TranslateMessage,
    ULW_ALPHA, UpdateLayeredWindow, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_RBUTTONUP, WM_TIMER, WM_USER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::capture_win::{
    copy_pixmap_rgba_to_bgra, enable_per_monitor_v2_for_thread, show_native_save_png_dialog,
};
use super::clipboard_img::encode_rgba_to_png;
use super::icons::fill_rounded_rect;
use super::text_gdi::{TextColor, draw_text_onto_pixmap, measure_text};

const PIN_CLASS_NAME: &str = "LimesNativePinWindowV1";
const WM_SPAWN_PIN: u32 = WM_USER + 70;
const WM_CLOSE_ALL_PINS: u32 = WM_USER + 71;
const TIMER_HUD_CLEAR: usize = 201;

const SHADOW_PAD: i32 = 6;
const MK_CONTROL_BIT: u32 = 0x0008;
const MIN_SCALE: f32 = 0.10;
const MAX_SCALE: f32 = 4.00;
const MIN_OPACITY: f32 = 0.20;
const MAX_OPACITY: f32 = 1.00;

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

fn pending_queue() -> &'static Mutex<VecDeque<PinCreateRequest>> {
    PENDING_PINS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn live_hwnds() -> &'static Mutex<Vec<isize>> {
    LIVE_PIN_HWNDS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn active_pin_count() -> usize {
    ACTIVE_PIN_COUNT.load(Ordering::Acquire)
}

/// Spawns a new native always-on-top Win32 Pin-to-Screen window on the shared pin manager thread.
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

struct PinWindowState {
    hwnd: HWND,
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
    callback: PinActionCallback,
}

fn default_pin_file_name(ts: &str) -> String {
    format!("Rete_贴图_{ts}.png")
}

impl PinWindowState {
    fn scaled_image_dims(&self) -> (u32, u32) {
        let sw = ((self.orig_w as f32) * self.scale)
            .round()
            .clamp(24.0, 4096.0) as u32;
        let sh = ((self.orig_h as f32) * self.scale)
            .round()
            .clamp(24.0, 4096.0) as u32;
        (sw, sh)
    }

    fn window_dims(&self) -> (i32, i32) {
        let (sw, sh) = self.scaled_image_dims();
        (sw as i32 + SHADOW_PAD * 2, sh as i32 + SHADOW_PAD * 2)
    }

    fn show_hud(&mut self, text: String) {
        self.hud_label = Some(text);
        if !self.hwnd.is_null() {
            // SAFETY: Valid pin window timer.
            unsafe {
                SetTimer(self.hwnd, TIMER_HUD_CLEAR, 850, None);
            }
        }
    }

    /// Renders the layered RGBA surface with subtle 1px border + soft shadow + optional HUD pill
    /// and commits it to DWM via `UpdateLayeredWindow`, releasing all scratch GDI handles right away.
    fn update_layered_surface(&self) {
        if self.hwnd.is_null() {
            return;
        }
        let (img_w, img_h) = self.scaled_image_dims();
        let win_w = img_w + (SHADOW_PAD as u32) * 2;
        let win_h = img_h + (SHADOW_PAD as u32) * 2;

        let Some(mut pixmap) = Pixmap::new(win_w, win_h) else {
            return;
        };

        // 1. Soft drop shadow around the image frame so white screenshots stand out on white backgrounds.
        let shadow_layers = [(5.0f32, 2.0f32, 16u8), (3.0, 1.5, 28), (1.5, 0.8, 44)];
        for (sp, dy, alpha) in shadow_layers {
            fill_rounded_rect(
                &mut pixmap,
                SHADOW_PAD as f32 - sp,
                SHADOW_PAD as f32 - sp * 0.5 + dy,
                img_w as f32 + sp * 2.0,
                img_h as f32 + sp * 1.5,
                (sp + 2.0).min(8.0),
                Color::from_rgba8(15, 23, 42, alpha),
            );
        }

        // 2. Blit original or smoothly resized image into the center rect `(SHADOW_PAD, SHADOW_PAD)`.
        let scaled_rgba: Vec<u8> = if img_w == self.orig_w && img_h == self.orig_h {
            self.rgba.clone()
        } else if let Some(src_img) =
            RgbaImage::from_raw(self.orig_w, self.orig_h, self.rgba.clone())
        {
            imageops::resize(&src_img, img_w, img_h, imageops::FilterType::Triangle).into_raw()
        } else {
            return;
        };

        let dst = pixmap.data_mut();
        let pad = SHADOW_PAD as usize;
        let win_w_us = win_w as usize;
        for y in 0..img_h as usize {
            let s_row = y * (img_w as usize) * 4;
            let d_row = ((y + pad) * win_w_us + pad) * 4;
            for x in 0..img_w as usize {
                let si = s_row + x * 4;
                let di = d_row + x * 4;
                let a = u16::from(scaled_rgba[si + 3]);
                if a == 255 {
                    dst[di] = scaled_rgba[si];
                    dst[di + 1] = scaled_rgba[si + 1];
                    dst[di + 2] = scaled_rgba[si + 2];
                    dst[di + 3] = 255;
                } else {
                    dst[di] = ((u16::from(scaled_rgba[si]) * a) / 255) as u8;
                    dst[di + 1] = ((u16::from(scaled_rgba[si + 1]) * a) / 255) as u8;
                    dst[di + 2] = ((u16::from(scaled_rgba[si + 2]) * a) / 255) as u8;
                    dst[di + 3] = a as u8;
                }
            }
        }

        // 3. Crisp 1px outer frame (`slate-900 @ 30%`) + subtle inner 1px highlight so edges are always distinct.
        let fx = SHADOW_PAD as f32;
        let fy = SHADOW_PAD as f32;
        let fw = img_w as f32;
        let fh = img_h as f32;
        super::icons::stroke_rounded_rect(
            &mut pixmap,
            fx - 0.5,
            fy - 0.5,
            fw + 1.0,
            fh + 1.0,
            1.5,
            1.0,
            Color::from_rgba8(15, 23, 42, 85),
        );
        if img_w >= 8 && img_h >= 8 {
            super::icons::stroke_rounded_rect(
                &mut pixmap,
                fx + 0.5,
                fy + 0.5,
                fw - 1.0,
                fh - 1.0,
                1.0,
                1.0,
                Color::from_rgba8(255, 255, 255, 95),
            );
        }

        // 4. Optional transient zoom / opacity HUD pill.
        if let Some(label) = &self.hud_label
            && img_w >= 64
            && img_h >= 36
        {
            let font_px = 12;
            let (tw, th) = measure_text(label, font_px, false, None);
            let pill_w = (tw + 14).min(img_w as i32 - 8).max(24);
            let pill_h = th + 6;
            let px = SHADOW_PAD + img_w as i32 - pill_w - 6;
            let py = SHADOW_PAD + img_h as i32 - pill_h - 6;
            fill_rounded_rect(
                &mut pixmap,
                px as f32,
                py as f32,
                pill_w as f32,
                pill_h as f32,
                5.0,
                Color::from_rgba8(15, 23, 42, 218),
            );
            draw_text_onto_pixmap(
                &mut pixmap,
                label,
                px,
                py,
                font_px,
                false,
                TextColor::WHITE,
                None,
                Some((pill_w, pill_h)),
            );
        }

        // 5. Commit to DWM via `UpdateLayeredWindow` and immediately free scratch DIB/DC.
        // SAFETY: Standard Win32 `UpdateLayeredWindow` lifecycle; all GDI objects released before returning.
        unsafe {
            let mem_dc = CreateCompatibleDC(std::ptr::null_mut());
            if mem_dc.is_null() {
                return;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: win_w as i32,
                    biHeight: -(win_h as i32), // top-down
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
                if let Some(byte_len) = (win_w as usize)
                    .checked_mul(win_h as usize)
                    .and_then(|n| n.checked_mul(4))
                {
                    let old_bmp = SelectObject(mem_dc, hbmp as _);
                    let dst_slice = std::slice::from_raw_parts_mut(bits as *mut u8, byte_len);
                    copy_pixmap_rgba_to_bgra(&pixmap, dst_slice);
                    GdiFlush();

                    let dst_pt = POINT {
                        x: self.pos_x,
                        y: self.pos_y,
                    };
                    let src_pt = POINT { x: 0, y: 0 };
                    let size = SIZE {
                        cx: win_w as i32,
                        cy: win_h as i32,
                    };
                    let alpha_u8 =
                        (self.opacity.clamp(MIN_OPACITY, MAX_OPACITY) * 255.0).round() as u8;
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: alpha_u8,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };

                    UpdateLayeredWindow(
                        self.hwnd,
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
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                self.hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_NULL,
                0,
                0,
            );
            DestroyMenu(hmenu);
            chosen
        };

        match cmd {
            MENU_COPY => self.trigger_copy(),
            MENU_SEND_CHAT => self.trigger_send_to_chat(),
            MENU_OCR => self.trigger_ocr(),
            MENU_SAVE => self.trigger_save_as(),
            MENU_RESET => {
                self.scale = 1.0;
                self.opacity = 1.0;
                self.show_hud("100%".to_string());
                self.update_layered_surface();
            }
            MENU_CLOSE => unsafe {
                DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }
}

fn is_ctrl_down() -> bool {
    // SAFETY: Standard Win32 modifier key query.
    (unsafe { GetKeyState(VK_CONTROL as i32) } as u16 & 0x8000) != 0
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
                if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            0
        }
    }
}

unsafe fn pin_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
                let dx = pt.x - state.drag_start_cursor.x;
                let dy = pt.y - state.drag_start_cursor.y;
                state.pos_x = state.drag_start_pos.0 + dx;
                state.pos_y = state.drag_start_pos.1 + dy;
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        state.pos_x,
                        state.pos_y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if state.dragging {
                state.dragging = false;
                unsafe {
                    ReleaseCapture();
                }
            }
            0
        }
        0x0215 /* WM_CAPTURECHANGED */ => {
            if (lparam as HWND) != hwnd {
                state.dragging = false;
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_RBUTTONUP => {
            state.open_context_menu();
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as u16 as i16) as f32;
            let keys = (wparam & 0xFFFF) as u32;
            let step_sign = if delta > 0.0 { 1.0 } else { -1.0 };

            if (keys & MK_CONTROL_BIT) != 0 || is_ctrl_down() {
                state.opacity = (state.opacity + step_sign * 0.10).clamp(MIN_OPACITY, MAX_OPACITY);
                let pct = (state.opacity * 100.0).round() as i32;
                state.show_hud(format!("透明度 {pct}%"));
                state.update_layered_surface();
            } else {
                // Smooth multiplicative zoom anchored cleanly around the mouse cursor.
                let old_scale = state.scale;
                let factor = if delta > 0.0 { 1.10 } else { 1.0 / 1.10 };
                let new_scale = (old_scale * factor).clamp(MIN_SCALE, MAX_SCALE);
                if (new_scale - old_scale).abs() > 1e-4 {
                    let mut pt = POINT { x: 0, y: 0 };
                    unsafe {
                        GetCursorPos(&mut pt);
                    }
                    let rel_x = (pt.x - (state.pos_x + SHADOW_PAD)) as f32;
                    let rel_y = (pt.y - (state.pos_y + SHADOW_PAD)) as f32;
                    let ratio = new_scale / old_scale;
                    state.pos_x = (pt.x as f32 - rel_x * ratio - SHADOW_PAD as f32).round() as i32;
                    state.pos_y = (pt.y as f32 - rel_y * ratio - SHADOW_PAD as f32).round() as i32;
                    state.scale = new_scale;

                    let pct = (state.scale * 100.0).round() as i32;
                    state.show_hud(format!("{pct}%"));
                    state.update_layered_surface();
                }
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as i32;
            let ctrl = is_ctrl_down();
            if vk == VK_ESCAPE as i32 {
                unsafe {
                    DestroyWindow(hwnd);
                }
            } else if ctrl && vk == 'C' as i32 {
                state.trigger_copy();
            } else if ctrl && vk == 'S' as i32 {
                state.trigger_save_as();
            } else if vk == '0' as i32 {
                state.scale = 1.0;
                state.opacity = 1.0;
                state.show_hud("100%".to_string());
                state.update_layered_surface();
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_HUD_CLEAR {
                unsafe {
                    KillTimer(hwnd, TIMER_HUD_CLEAR);
                }
                state.hud_label = None;
                state.update_layered_surface();
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_HUD_CLEAR);
                if state.dragging {
                    state.dragging = false;
                    if windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                }
            }
            if let Ok(mut list) = live_hwnds().lock() {
                list.retain(|&h| h != hwnd as isize);
            }
            ACTIVE_PIN_COUNT.fetch_sub(1, Ordering::AcqRel);
            0
        }
        WM_NCDESTROY => {
            // Reclaim heap-allocated `PinWindowState` (including RGBA image buffer) cleanly on window teardown.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            0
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

fn create_pin_window_on_thread(req: PinCreateRequest) {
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
        callback: req.callback,
    });

    let (win_w, win_h) = boxed.window_dims();
    let pos_x = boxed.pos_x;
    let pos_y = boxed.pos_y;

    // SAFETY: Creates borderless always-on-top layered Win32 tool window.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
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
        return;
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
        let state_ref = &*raw_ptr;
        state_ref.update_layered_surface();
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
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn run_pin_manager_loop(ready_tx: std::sync::mpsc::SyncSender<Result<u32, String>>) {
    enable_per_monitor_v2_for_thread();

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
                        create_pin_window_on_thread(req);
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

    // Ensure no orphaned pin windows survive loop exit and allow clean restart if needed.
    // Destroy surviving windows on this thread before clearing `PIN_MANAGER_TID` so no new
    // manager thread starts racing with `live_hwnds`.
    let remaining: Vec<isize> = live_hwnds().lock().map(|g| g.clone()).unwrap_or_default();
    for h in remaining {
        // SAFETY: Destroys surviving pin windows owned by this exiting manager thread.
        unsafe {
            DestroyWindow(h as HWND);
        }
    }
    PIN_MANAGER_TID.store(0, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_pin_filename_uses_rete_prefix() {
        let name = default_pin_file_name("20261223170000");
        assert!(name.starts_with("Rete_贴图_"));
        assert!(name.ends_with(".png"));
        assert!(!name.contains("Limes"));
    }
}
