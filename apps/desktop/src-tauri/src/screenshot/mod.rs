//! Session 7B: Native Windows Snipaste-class Super Screenshot, 5-Tool Annotations,
//! Pin-to-Screen, Dual-Format One-Click Copy (`CF_DIB` + `PNG`), and Offline `lm-ocr` Integration.
//!
//! Architecture strictly follows AGENTS.md:
//! - Pure Win32 API (`windows-sys`) + `tiny-skia` software rendering in isolated native OS threads.
//! - Zero WebView2 instances spawned for capture or pins; zero `winit`/`tao` event loop conflict.
//! - Per-Monitor V2 DPI aware across mixed-DPI & mixed-refresh multi-monitor setups.

pub mod annotation;
#[cfg(target_os = "windows")]
pub mod capture_win;
pub mod clipboard_img;
pub mod geometry;
#[cfg(target_os = "windows")]
pub mod gpu_d2d;
pub mod icons;
#[cfg(target_os = "windows")]
pub mod overlay_render_d2d;
#[cfg(target_os = "windows")]
pub mod overlay_win;
#[cfg(target_os = "windows")]
pub mod pin_win;
pub mod scrolling_stitch;
#[cfg(target_os = "windows")]
pub mod scrolling_win;
pub mod text_draft;
#[cfg(target_os = "windows")]
pub mod text_dwrite;
pub mod text_gdi;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lm_core::SELF_CONV_ID;
use tauri::{AppHandle, Emitter, Manager};
use tracing::{info, warn};

use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::{DesktopAppState, PendingOcrTargetDto};
use crate::tray::{MAIN_WINDOW_LABEL, ensure_main_window};

use self::clipboard_img::{encode_rgba_to_png, write_rgba_to_clipboard_dual};

/// Guards against launching overlapping fullscreen screenshot overlays simultaneously.
static CAPTURE_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

/// Extracts a readable message from a caught panic payload for structured `tracing::error!` logs.
#[cfg(target_os = "windows")]
pub(super) fn panic_payload_to_string(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

pub fn active_pin_count() -> usize {
    #[cfg(target_os = "windows")]
    {
        pin_win::active_pin_count()
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

pub fn close_all_pins() {
    #[cfg(target_os = "windows")]
    {
        pin_win::close_all_pin_windows();
    }
}

/// Starts a native Win32 screenshot capture session on a dedicated OS thread.
///
/// When `hide_main` is true (`Ctrl+Alt+Shift+A`), disables DWM transitions on the Limes main window,
/// hides it, polls until it is no longer visible, flushes DWM composition frames before capturing
/// so there is zero ghosting, then restores the main window and DWM transitions automatically when
/// the capture finishes or cancels.
pub fn start_screenshot_session(app: AppHandle, hide_main: bool) -> Result<(), String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, hide_main);
        return Err("原生截图与桌面贴图仅支持 Windows 桌面端".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::Graphics::Dwm::DwmFlush;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;

        if CAPTURE_IN_PROGRESS
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            info!("Screenshot overlay already active; ignoring duplicate trigger");
            return Ok(());
        }

        std::thread::Builder::new()
            .name("limes-screenshot-overlay".to_string())
            .spawn(move || {
                struct ActiveGuard<'a> {
                    app: &'a AppHandle,
                    restore_main: bool,
                    transitions_disabled: bool,
                }
                impl Drop for ActiveGuard<'_> {
                    fn drop(&mut self) {
                        if self.restore_main
                            && let Some(main_win) = self.app.get_webview_window(MAIN_WINDOW_LABEL)
                        {
                            let _ = main_win.show();
                        }
                        if self.transitions_disabled {
                            self.transitions_disabled = false;
                            if let Some(main_win) = self.app.get_webview_window(MAIN_WINDOW_LABEL)
                                && let Ok(hwnd) = main_win.hwnd()
                            {
                                set_dwm_transitions_disabled(hwnd.0 as HWND, false);
                            }
                        }
                        CAPTURE_IN_PROGRESS.store(false, Ordering::Release);
                    }
                }
                let mut guard = ActiveGuard {
                    app: &app,
                    restore_main: false,
                    transitions_disabled: false,
                };

                // Optionally disable DWM fade-out transitions, hide the main window, poll visibility,
                // and flush DWM composition so Limes leaves zero ghosting in the captured frame.
                if hide_main
                    && let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL)
                    && main_win.is_visible().unwrap_or(false)
                {
                    let hwnd = main_win.hwnd().ok().map(|h| h.0 as HWND);
                    if let Some(h) = hwnd {
                        set_dwm_transitions_disabled(h, true);
                        guard.transitions_disabled = true;
                    }
                    if main_win.hide().is_ok() {
                        guard.restore_main = true;
                        if let Some(h) = hwnd {
                            let deadline = std::time::Instant::now() + Duration::from_millis(250);
                            // SAFETY: `h` is the live main window handle obtained from `WebviewWindow::hwnd()`.
                            while unsafe { IsWindowVisible(h) } != 0
                                && std::time::Instant::now() < deadline
                            {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        }
                        for _ in 0..3 {
                            // SAFETY: `DwmFlush` synchronizes with DWM composition updates.
                            unsafe {
                                let _ = DwmFlush();
                            }
                        }
                        std::thread::sleep(Duration::from_millis(60));
                    } else if let Some(h) = hwnd {
                        guard.transitions_disabled = false;
                        set_dwm_transitions_disabled(h, false);
                    }
                }

                let capture = match capture_win::capture_virtual_desktop() {
                    Ok(c) => c,
                    Err(err) => {
                        warn!(%err, "failed to capture virtual desktop");
                        emit_notice(&app, format!("截图初始化失败：{err}"), "error");
                        return;
                    }
                };

                let mut outcome = match overlay_win::run_screenshot_overlay(capture) {
                    Ok(o) => o,
                    Err(err) => {
                        warn!(%err, "screenshot overlay loop failed");
                        emit_notice(&app, format!("截图界面异常：{err}"), "error");
                        overlay_win::OverlayOutcome::Cancelled
                    }
                };

                // Session 7C: Seamlessly transition into real-time scrolling capture & stitched review
                // whenever the user triggers "滚动长截屏" from the screenshot toolbar.
                if let overlay_win::OverlayOutcome::StartScrollCapture { selection, monitor } =
                    outcome
                {
                    outcome = match scrolling_win::run_scrolling_capture(selection, monitor) {
                        Ok(scrolling_win::ScrollingOutcome::Completed {
                            rgba,
                            width,
                            height,
                            monitor: rev_mon,
                            note,
                        }) => match overlay_win::run_stitched_review_overlay(
                            rgba, width, height, rev_mon, note,
                        ) {
                            Ok(o) => o,
                            Err(err) => {
                                warn!(%err, "stitched long-screenshot review overlay failed");
                                emit_notice(&app, format!("长图预览异常：{err}"), "error");
                                overlay_win::OverlayOutcome::Cancelled
                            }
                        },
                        Ok(scrolling_win::ScrollingOutcome::Cancelled) => {
                            overlay_win::OverlayOutcome::Cancelled
                        }
                        Err(err) => {
                            warn!(%err, "scrolling capture session failed");
                            emit_notice(&app, format!("滚动长截屏失败：{err}"), "error");
                            overlay_win::OverlayOutcome::Cancelled
                        }
                    };
                }

                // Restore main window if we temporarily hid it for capture (unless outcome opens it explicitly).
                let outcome_wants_main = matches!(
                    outcome,
                    overlay_win::OverlayOutcome::OcrImage { .. }
                        | overlay_win::OverlayOutcome::SendToChat { .. }
                );
                if guard.restore_main && !outcome_wants_main {
                    guard.restore_main = false;
                    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                        let _ = main_win.show();
                        if guard.transitions_disabled {
                            guard.transitions_disabled = false;
                            if let Ok(hwnd) = main_win.hwnd() {
                                set_dwm_transitions_disabled(hwnd.0 as HWND, false);
                            }
                        }
                    }
                } else if outcome_wants_main {
                    guard.restore_main = false;
                }

                handle_overlay_outcome(&app, outcome);
            })
            .map_err(|e| {
                CAPTURE_IN_PROGRESS.store(false, Ordering::Release);
                format!("启动截图线程失败：{e}")
            })?;

        Ok(())
    }
}

/// Pins an arbitrary straight RGBA8 image onto the Windows desktop as a topmost layered window.
pub fn pin_rgba_to_screen(
    app: &AppHandle,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    screen_x: Option<i32>,
    screen_y: Option<i32>,
) -> Result<(), String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, rgba, width, height, screen_x, screen_y);
        return Err("桌面贴图仅支持 Windows 桌面端".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let (x, y) = match (screen_x, screen_y) {
            (Some(px), Some(py)) => (px, py),
            _ => default_pin_position(width, height),
        };
        let app_cb = app.clone();
        let callback: pin_win::PinActionCallback = Arc::new(move |action| {
            handle_pin_callback(&app_cb, action);
        });
        pin_win::spawn_pin_window(pin_win::PinCreateRequest {
            rgba,
            width,
            height,
            screen_x: x,
            screen_y: y,
            callback,
        })
    }
}

#[cfg(target_os = "windows")]
fn set_dwm_transitions_disabled(hwnd: windows_sys::Win32::Foundation::HWND, disabled: bool) {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute,
    };
    let val: BOOL = if disabled { 1 } else { 0 };
    // SAFETY: `hwnd` is a live window handle obtained from `WebviewWindow::hwnd()` and `val`
    // outlives the synchronous `DwmSetWindowAttribute` call with exact byte size.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&val as *const BOOL).cast::<c_void>(),
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

#[cfg(target_os = "windows")]
fn default_pin_position(width: u32, height: u32) -> (i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: Standard primary monitor dimension query.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let cascade = (active_pin_count() as i32 % 6) * 28;
    let x = ((sw - width as i32) / 2 + cascade).max(40);
    let y = ((sh - height as i32) / 2 + cascade).max(40);
    (x, y)
}

#[cfg(target_os = "windows")]
fn handle_overlay_outcome(app: &AppHandle, outcome: overlay_win::OverlayOutcome) {
    match outcome {
        overlay_win::OverlayOutcome::Cancelled => {}
        overlay_win::OverlayOutcome::CopyColorHex(hex) => {
            let state = app.state::<DesktopAppState>();
            match crate::clipboard::write_text_to_system_clipboard(&state, &hex) {
                Ok(()) => emit_notice(app, format!("已复制像素色值 {hex}"), "info"),
                Err(err) => emit_notice(app, format!("复制色值失败：{err}"), "error"),
            }
        }
        overlay_win::OverlayOutcome::CopyImage {
            rgba,
            width,
            height,
        } => {
            copy_rgba_image_and_notify(app, &rgba, width, height);
        }
        overlay_win::OverlayOutcome::PinImage {
            rgba,
            width,
            height,
            screen_x,
            screen_y,
        } => {
            if let Err(err) =
                pin_rgba_to_screen(app, rgba, width, height, Some(screen_x), Some(screen_y))
            {
                emit_notice(app, format!("创建桌面贴图失败：{err}"), "error");
            }
        }
        overlay_win::OverlayOutcome::OcrImage {
            rgba,
            width,
            height,
        } => {
            dispatch_rgba_to_ocr(app, &rgba, width, height, "截图识别.png");
        }
        overlay_win::OverlayOutcome::SendToChat {
            rgba,
            width,
            height,
        } => {
            dispatch_rgba_to_active_chat(app, &rgba, width, height);
        }
        overlay_win::OverlayOutcome::SavedFile { path } => {
            emit_notice(app, format!("截图已保存至 {}", path.display()), "info");
        }
        overlay_win::OverlayOutcome::StartScrollCapture { .. } => {}
    }
}

#[cfg(target_os = "windows")]
fn handle_pin_callback(app: &AppHandle, action: pin_win::PinCallbackAction) {
    match action {
        pin_win::PinCallbackAction::CopyImage {
            rgba,
            width,
            height,
        } => copy_rgba_image_and_notify(app, &rgba, width, height),
        pin_win::PinCallbackAction::SendToChat {
            rgba,
            width,
            height,
        } => dispatch_rgba_to_active_chat(app, &rgba, width, height),
        pin_win::PinCallbackAction::OcrImage {
            rgba,
            width,
            height,
        } => dispatch_rgba_to_ocr(app, &rgba, width, height, "贴图文字识别.png"),
        pin_win::PinCallbackAction::SavedFile { path } => {
            emit_notice(app, format!("贴图已保存至 {path}"), "info");
        }
        pin_win::PinCallbackAction::Error(err) => emit_notice(app, err, "error"),
    }
}

fn copy_rgba_image_and_notify(app: &AppHandle, rgba: &[u8], width: u32, height: u32) {
    match write_rgba_to_clipboard_dual(rgba, width, height) {
        Ok(_seq) => {
            info!(
                width,
                height, "Screenshot copied to clipboard (CF_DIB + PNG)"
            );
            emit_notice(
                app,
                format!("截图已复制到剪贴板（{width}×{height}，支持直接 Ctrl+V 粘贴）"),
                "info",
            );
        }
        Err(err) => {
            warn!(%err, "failed to copy screenshot to clipboard");
            emit_notice(app, format!("复制截图失败：{err}"), "error");
        }
    }
}

/// Encodes straight RGBA8 to PNG in `<data_dir>/TempOcr/`, brings up the main window if needed,
/// and triggers `OcrResultModal` backed by Session 7A's offline `lm-ocr` engine.
fn dispatch_rgba_to_ocr(app: &AppHandle, rgba: &[u8], width: u32, height: u32, display_name: &str) {
    let png_bytes = match encode_rgba_to_png(rgba, width, height) {
        Ok(b) => b,
        Err(err) => {
            emit_notice(app, format!("准备识别图片失败：{err}"), "error");
            return;
        }
    };

    let state = app.state::<DesktopAppState>();
    let ocr_dir = state.data_dir.join("TempOcr");
    if let Err(err) = std::fs::create_dir_all(&ocr_dir) {
        emit_notice(app, format!("创建临时目录失败：{err}"), "error");
        return;
    }

    // Best-effort housekeeping: keep TempOcr clean (prune older temp PNGs > 20).
    prune_temp_ocr_dir(&ocr_dir, 20);

    let file_path = ocr_dir.join(format!("ocr_{}.png", ulid::Ulid::new()));
    if let Err(err) = std::fs::write(&file_path, &png_bytes) {
        emit_notice(app, format!("写入临时识别图片失败：{err}"), "error");
        return;
    }

    let local_path = file_path.to_string_lossy().into_owned();
    let payload = PendingOcrTargetDto {
        file_name: display_name.to_string(),
        local_path: local_path.clone(),
    };

    // Store in pending slot so if main WebView2 was destroyed to tray, it opens immediately on mount.
    let main_already_open = app.get_webview_window(MAIN_WINDOW_LABEL).is_some();
    state.set_pending_ocr_target(Some(payload));
    let main_res = ensure_main_window(app);
    if let Err(err) = &main_res {
        warn!(%err, "failed to bring up main window for screenshot OCR");
    }

    if let Ok(main_win) = &main_res
        && main_already_open
        && let Err(err) = main_win.emit(
            CORE_EVENT_CHANNEL,
            UiCoreEvent::OpenOcrResult {
                file_name: display_name.to_string(),
                local_path,
            },
        )
    {
        warn!(%err, "failed emitting OpenOcrResult to main window");
    }
}

fn prune_temp_ocr_dir(dir: &PathBuf, keep_latest: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("png") {
                let mtime = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((mtime, p))
            } else {
                None
            }
        })
        .collect();
    if files.len() <= keep_latest {
        return;
    }
    files.sort_by_key(|(t, _)| *t);
    for (_, path) in files.iter().take(files.len().saturating_sub(keep_latest)) {
        let _ = std::fs::remove_file(path);
    }
}

/// Encodes straight RGBA8 to PNG and sends it directly into the currently active chat conversation
/// (falling back to "文件传输助手" `self` if no conversation is open).
fn dispatch_rgba_to_active_chat(app: &AppHandle, rgba: &[u8], width: u32, height: u32) {
    let png_bytes = match encode_rgba_to_png(rgba, width, height) {
        Ok(b) => b,
        Err(err) => {
            emit_notice(app, format!("编码截图失败：{err}"), "error");
            return;
        }
    };

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app_handle.state::<DesktopAppState>();
        let conv_id = state
            .get_active_conv_id()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| SELF_CONV_ID.to_string());

        if let Some(uid_hex) = conv_id.strip_prefix("dm:")
            && let Some((burn_conv_id, ttl_secs)) = state.get_active_burn_mode()
            && burn_conv_id == conv_id
        {
            let Ok(uid) = lm_core::hex_to_id(uid_hex) else {
                emit_notice(&app_handle, "无效的阅后即焚会话标识".to_string(), "error");
                return;
            };
            let (prepared, ext) = match tokio::task::spawn_blocking(move || {
                crate::commands::chat::compress_burn_image_if_needed(png_bytes)
            })
            .await
            {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => {
                    emit_notice(&app_handle, format!("处理阅后即焚截图失败：{err}"), "error");
                    return;
                }
                Err(err) => {
                    emit_notice(&app_handle, format!("处理阅后即焚截图失败：{err}"), "error");
                    return;
                }
            };
            let burn_dir = state.core.storage().layout().burn_media_dir();
            if let Err(err) = tokio::fs::create_dir_all(&burn_dir).await {
                emit_notice(
                    &app_handle,
                    format!("创建阅后即焚临时目录失败：{err}"),
                    "error",
                );
                return;
            }
            let staging = burn_dir.join(format!("tmp_{}.{}", ulid::Ulid::new(), ext));
            if let Err(err) = tokio::fs::write(&staging, &prepared).await {
                emit_notice(
                    &app_handle,
                    format!("保存阅后即焚截图临时文件失败：{err}"),
                    "error",
                );
                return;
            }
            let res = state
                .core
                .send_burn_image_to_user(uid, staging.clone(), ttl_secs, None)
                .await;
            let _ = tokio::fs::remove_file(&staging).await;
            match res {
                Ok(report) => {
                    if report.queued_offline {
                        let _ = app_handle.emit(
                            CORE_EVENT_CHANNEL,
                            UiCoreEvent::MessageStatusUpdated {
                                msg_id: report.msg_id,
                                conv_id: report.conv_id,
                                status: lm_storage::MessageStatus::Sent,
                            },
                        );
                    }
                    let _ = ensure_main_window(&app_handle);
                    emit_notice(
                        &app_handle,
                        format!("阅后即焚截图已发送（{width}×{height}，查看后 {ttl_secs} 秒销毁）"),
                        "info",
                    );
                }
                Err(err) => {
                    warn!(%err, %conv_id, "failed sending burn screenshot to conversation");
                    emit_notice(&app_handle, format!("发送阅后即焚截图失败：{err}"), "error");
                }
            }
            return;
        }

        let staging_dir = state.data_dir.join("PastedMedia");
        if let Err(err) = tokio::fs::create_dir_all(&staging_dir).await {
            emit_notice(&app_handle, format!("创建图片暂存目录失败：{err}"), "error");
            return;
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let ts = lm_storage::format_timestamp_local(now_ms, 480).replace(['-', ':', ' '], "");
        let target = staging_dir.join(format!("{}_screenshot_{ts}.png", ulid::Ulid::new()));
        if let Err(err) = tokio::fs::write(&target, &png_bytes).await {
            emit_notice(&app_handle, format!("保存截图临时文件失败：{err}"), "error");
            return;
        }

        match crate::commands::send_single_path_to_conv(&state.core, &conv_id, target).await {
            Ok(()) => {
                let _ = ensure_main_window(&app_handle);
                emit_notice(
                    &app_handle,
                    format!("截图已发送至当前会话（{width}×{height}）"),
                    "info",
                );
            }
            Err(err) => {
                warn!(%err, %conv_id, "failed sending screenshot to conversation");
                emit_notice(&app_handle, format!("发送截图失败：{err}"), "error");
            }
        }
    });
}

fn emit_notice(app: &AppHandle, message: String, tone: &str) {
    let _ = app.emit(
        CORE_EVENT_CHANNEL,
        UiCoreEvent::SystemNotice {
            message,
            tone: tone.to_string(),
        },
    );
}
