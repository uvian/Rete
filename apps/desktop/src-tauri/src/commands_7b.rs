//! Session 7B Tauri IPC commands:
//! - Native Win32 screenshot trigger (normal & hide-main-window modes)
//! - Native Win32 Pin-to-Screen from local image path or CAS hash
//! - Lossless dual-format (`CF_DIB` + `PNG`) image clipboard copy
//! - Pending screenshot/pin OCR result handoff when waking main WebView2 from tray

use std::io::Cursor;
use std::path::PathBuf;

use tauri::{AppHandle, State};

use crate::screenshot::{active_pin_count, pin_rgba_to_screen, start_screenshot_session};
use crate::state::{DesktopAppState, PendingOcrTargetDto};

const MAX_PIN_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_PIN_INIT_DIM: u32 = 1600;

#[tauri::command]
pub async fn start_screenshot(app: AppHandle, hide_main: Option<bool>) -> Result<(), String> {
    start_screenshot_session(app, hide_main.unwrap_or(false))
}

#[tauri::command]
pub fn get_active_pin_count() -> usize {
    active_pin_count()
}

#[tauri::command]
pub fn take_pending_ocr_target(state: State<'_, DesktopAppState>) -> Option<PendingOcrTargetDto> {
    state.take_pending_ocr_target()
}

/// Pins a local image file or CAS cached image onto the desktop as an always-on-top native Win32
/// layered floating window (zero WebView2, `< 5 MB` steady-state RAM).
#[tauri::command]
pub async fn pin_image_to_screen(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    path: Option<String>,
    cas_hash: Option<String>,
) -> Result<(), String> {
    let bytes = load_bounded_image_bytes(&state, path, cas_hash).await?;

    let (rgba, width, height) = tokio::task::spawn_blocking(move || decode_for_pin(&bytes))
        .await
        .map_err(|e| format!("图片解码任务异常：{e}"))??;

    pin_rgba_to_screen(&app, rgba, width, height, None, None)
}

/// Copies a local image file or CAS image to the Windows clipboard in dual format (`CF_DIB` + `PNG`)
/// for lossless pasting into WeChat, WPS, Word, browsers, and Limes itself.
#[tauri::command]
pub async fn copy_image_to_clipboard(
    state: State<'_, DesktopAppState>,
    path: Option<String>,
    cas_hash: Option<String>,
) -> Result<(), String> {
    let bytes = load_bounded_image_bytes(&state, path, cas_hash).await?;
    let (rgba, width, height) = tokio::task::spawn_blocking(move || {
        let img = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| format!("识别图片格式失败：{e}"))?
            .decode()
            .map_err(|e| format!("解码图片失败：{e}"))?;
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        Ok::<_, String>((rgba.into_raw(), w, h))
    })
    .await
    .map_err(|e| format!("图片解码任务异常：{e}"))??;

    let seq = tokio::task::spawn_blocking(move || {
        crate::screenshot::clipboard_img::write_rgba_to_clipboard_dual(&rgba, width, height)
    })
    .await
    .map_err(|e| format!("写入剪贴板任务异常：{e}"))??;

    state
        .clipboard_self_seq
        .store(seq, std::sync::atomic::Ordering::Release);
    Ok(())
}

async fn load_bounded_image_bytes(
    state: &DesktopAppState,
    path: Option<String>,
    cas_hash: Option<String>,
) -> Result<Vec<u8>, String> {
    if let Some(hash) = cas_hash.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let (_, bytes) = state
            .core
            .storage()
            .get_cas_object(hash.to_string(), now_ms)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "未找到对应的本地图片缓存".to_string())?;
        if bytes.len() as u64 > MAX_PIN_IMAGE_BYTES {
            return Err("图片体积超过 25 MB，请压缩后再试".to_string());
        }
        return Ok(bytes);
    }

    if let Some(raw_path) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw_path);
        let meta = tokio::fs::metadata(&p)
            .await
            .map_err(|_| format!("图片文件不存在：{}", p.display()))?;
        if !meta.is_file() {
            return Err("目标路径不是有效的图片文件".to_string());
        }
        if meta.len() > MAX_PIN_IMAGE_BYTES {
            return Err("图片体积超过 25 MB，请压缩后再试".to_string());
        }
        return tokio::fs::read(&p)
            .await
            .map_err(|e| format!("读取图片文件失败：{e}"));
    }

    Err("请提供需要操作的本地图片路径或缓存哈希".to_string())
}

fn decode_for_pin(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("无法识别图片格式：{e}"))?
        .decode()
        .map_err(|e| format!("解码图片失败：{e}"))?;

    // Cap initial pinned dimensions so even a huge 4K photo stays well below 5 MB RGBA RAM.
    let bounded = if img.width() > MAX_PIN_INIT_DIM || img.height() > MAX_PIN_INIT_DIM {
        img.resize(
            MAX_PIN_INIT_DIM,
            MAX_PIN_INIT_DIM,
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    };
    let rgba = bounded.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Ok((rgba.into_raw(), w, h))
}
