use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lm_ocr::{OcrEngine, OcrError, OcrStatus, OcrTextLine};
use serde::Serialize;
use tauri::{AppHandle, State};
use tracing::warn;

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
        super::reject_if_in_burn_media_dir(&state.data_dir, &p)?;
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

const MAX_OCR_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

/// Spawns a lightweight periodic reaper that unloads idle PP-OCRv4 ONNX sessions after the
/// configured timeout (default 10 minutes) without requiring any user interaction.
pub fn spawn_ocr_idle_reaper(engine: Arc<OcrEngine>) {
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(30));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let _ = engine.unload_if_idle();
        }
    });
}

// ---------------------------------------------------------------------------
// 1. Offline OCR Commands
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct OcrRecognizeResponseDto {
    /// `"ok" | "missing_models" | "disabled" | "error"`
    pub status: String,
    pub full_text: String,
    pub lines: Vec<OcrTextLine>,
    pub elapsed_ms: u64,
    pub image_width: u32,
    pub image_height: u32,
    pub model_dir: String,
    pub missing_files: Vec<String>,
    pub message: Option<String>,
}

#[tauri::command]
pub async fn get_ocr_status(state: State<'_, DesktopAppState>) -> Result<OcrStatus, String> {
    Ok(state.ocr_engine.status())
}

#[tauri::command]
pub async fn recognize_image_ocr(
    state: State<'_, DesktopAppState>,
    path: Option<String>,
    cas_hash: Option<String>,
) -> Result<OcrRecognizeResponseDto, String> {
    let image_bytes =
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
            if bytes.len() as u64 > MAX_OCR_IMAGE_BYTES {
                return Err("图片体积超过 25 MB，请压缩后再试".to_string());
            }
            bytes
        } else if let Some(p) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let path_buf = PathBuf::from(p);
            super::reject_if_in_burn_media_dir(&state.data_dir, &path_buf)?;
            read_bounded_image_bytes(path_buf).await?
        } else {
            return Err("请指定需要识别的本地图片".to_string());
        };

    let engine = Arc::clone(&state.ocr_engine);
    let result = tokio::task::spawn_blocking(move || engine.recognize_bytes(&image_bytes))
        .await
        .map_err(|e| format!("识别任务执行异常：{e}"))?;

    let status_snap = state.ocr_engine.status();
    match result {
        Ok(res) => Ok(OcrRecognizeResponseDto {
            status: "ok".to_string(),
            full_text: res.full_text,
            lines: res.lines,
            elapsed_ms: res.elapsed_ms,
            image_width: res.image_width,
            image_height: res.image_height,
            model_dir: status_snap.model_dir,
            missing_files: Vec::new(),
            message: None,
        }),
        Err(OcrError::MissingModels {
            model_dir,
            missing_files,
        }) => Ok(OcrRecognizeResponseDto {
            status: "missing_models".to_string(),
            full_text: String::new(),
            lines: Vec::new(),
            elapsed_ms: 0,
            image_width: 0,
            image_height: 0,
            model_dir: model_dir.to_string_lossy().into_owned(),
            missing_files,
            message: Some(
                "尚未放置本地文字识别模型文件，请先将模型文件放入指定目录后重试。".to_string(),
            ),
        }),
        Err(OcrError::Disabled) => Ok(OcrRecognizeResponseDto {
            status: "disabled".to_string(),
            full_text: String::new(),
            lines: Vec::new(),
            elapsed_ms: 0,
            image_width: 0,
            image_height: 0,
            model_dir: status_snap.model_dir,
            missing_files: status_snap.missing_files,
            message: Some("本地文字识别功能已在配置中关闭。".to_string()),
        }),
        Err(err) => {
            warn!(%err, "offline OCR failed");
            Ok(OcrRecognizeResponseDto {
                status: "error".to_string(),
                full_text: String::new(),
                lines: Vec::new(),
                elapsed_ms: 0,
                image_width: 0,
                image_height: 0,
                model_dir: status_snap.model_dir,
                missing_files: status_snap.missing_files,
                message: Some(format!("识别失败：{err}")),
            })
        }
    }
}

async fn read_bounded_image_bytes(path: PathBuf) -> Result<Vec<u8>, String> {
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| format!("图片文件不存在：{}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("目标不是有效图片文件：{}", path.display()));
    }
    if meta.len() > MAX_OCR_IMAGE_BYTES {
        return Err("图片体积超过 25 MB，请压缩后再试".to_string());
    }
    tokio::fs::read(&path)
        .await
        .map_err(|e| format!("读取图片失败：{e}"))
}

#[tauri::command]
pub async fn unload_ocr_now(state: State<'_, DesktopAppState>) -> Result<bool, String> {
    Ok(state.ocr_engine.unload_now())
}

#[tauri::command]
pub async fn open_ocr_model_dir(state: State<'_, DesktopAppState>) -> Result<String, String> {
    let dir = state.ocr_engine.config().model_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建模型目录：{e}"))?;
    let canonical = dir.canonicalize().unwrap_or(dir);
    let display_path =
        crate::commands::normalize_windows_shell_path_str(&canonical.to_string_lossy());

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&display_path)
            .spawn()
            .map_err(|e| format!("无法打开模型目录：{e}"))?;
    }

    Ok(display_path)
}
