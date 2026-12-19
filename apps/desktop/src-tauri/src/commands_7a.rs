//! Session 7A Tauri IPC commands:
//! - Offline PP-OCRv4 text recognition (`lm-ocr`), model status inspection, and idle reaper
//! - On-demand LAN temporary HTTP web file share (`lm-core::web_share`) with QR code SVG

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lm_core::web_share::{
    DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES, DEFAULT_WEB_SHARE_TTL_SECS, ReceivedWebFile,
    SharedDownloadFile, WebShareLanIp, WebShareStartConfig, WebShareStatus, lan_ips_from_nics,
};
use lm_ocr::{OcrEngine, OcrError, OcrStatus, OcrTextLine};
use serde::Serialize;
use tauri::State;
use tracing::{info, warn};

use crate::qr::encode_qr_svg;
use crate::state::DesktopAppState;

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
            read_bounded_image_bytes(PathBuf::from(p)).await?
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
    let display_path = canonical
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&display_path)
            .spawn()
            .map_err(|e| format!("无法打开模型目录：{e}"))?;
    }

    Ok(display_path)
}

// ---------------------------------------------------------------------------
// 2. On-Demand LAN Temporary Web File Share Commands
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct WebShareStatusDto {
    pub active: bool,
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    pub selected_ip: Option<String>,
    pub available_ips: Vec<WebShareLanIp>,
    pub port: Option<u16>,
    pub expires_at_ms: Option<i64>,
    pub remaining_secs: u64,
    pub ttl_secs: u64,
    pub max_upload_bytes: u64,
    pub recv_dir: String,
    pub shared_files: Vec<SharedDownloadFile>,
    pub received_files: Vec<ReceivedWebFile>,
}

fn enrich_web_share_status(
    status: WebShareStatus,
    fallback_ips: Vec<WebShareLanIp>,
    recv_dir: String,
) -> WebShareStatusDto {
    let qr_svg = status.url.as_deref().and_then(|u| encode_qr_svg(u).ok());
    let available_ips = if status.available_ips.is_empty() {
        fallback_ips
    } else {
        status.available_ips
    };
    WebShareStatusDto {
        active: status.active,
        url: status.url,
        qr_svg,
        selected_ip: status.selected_ip,
        available_ips,
        port: status.port,
        expires_at_ms: status.expires_at_ms,
        remaining_secs: status.remaining_secs,
        ttl_secs: status.ttl_secs,
        max_upload_bytes: status.max_upload_bytes,
        recv_dir,
        shared_files: status.shared_files,
        received_files: status.received_files,
    }
}

fn resolve_effective_recv_dir(state: &DesktopAppState) -> PathBuf {
    let cfg = state.config_snapshot();
    state
        .core
        .storage()
        .layout()
        .recv_files_dir(cfg.storage.recv_dir.as_deref())
}

#[tauri::command]
pub async fn get_web_share_status(
    state: State<'_, DesktopAppState>,
) -> Result<WebShareStatusDto, String> {
    let nic_snap = state.core.nic_snapshot();
    let fallback_ips = lan_ips_from_nics(&nic_snap.nics);
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        state.web_share.status(),
        fallback_ips,
        recv_dir,
    ))
}

#[tauri::command]
pub async fn start_web_share(
    state: State<'_, DesktopAppState>,
    ttl_minutes: Option<u64>,
    max_upload_mb: Option<u64>,
    preferred_ip: Option<String>,
) -> Result<WebShareStatusDto, String> {
    let nic_snap = state.core.nic_snapshot();
    let available_ips = lan_ips_from_nics(&nic_snap.nics);
    if available_ips.is_empty() {
        return Err("未检测到可用的局域网物理网卡，请检查有线或无线网络连接后重试".to_string());
    }

    let cfg_snap = state.config_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state);
    let host_name = state.core.device_name().to_string();

    let mut start_cfg =
        WebShareStartConfig::new(host_name, recv_dir.clone(), available_ips.clone());
    start_cfg.preferred_ip = preferred_ip;
    start_cfg.ttl_secs = ttl_minutes
        .map(|m| m.clamp(1, 120).saturating_mul(60))
        .unwrap_or(DEFAULT_WEB_SHARE_TTL_SECS);
    start_cfg.max_upload_bytes = max_upload_mb
        .map(|mb| mb.clamp(10, 4096).saturating_mul(1024 * 1024))
        .unwrap_or(DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES);
    start_cfg.disk_free_reserve_mb = cfg_snap.storage.disk_free_reserve_mb;
    start_cfg.tz_offset_minutes = cfg_snap.general.tz_offset_minutes;

    let status = state
        .web_share
        .start(start_cfg)
        .await
        .map_err(|e| format!("启动扫码传文件失败：{e}"))?;

    info!(
        port = ?status.port,
        selected_ip = ?status.selected_ip,
        ttl_secs = status.ttl_secs,
        "Desktop started temporary LAN web share"
    );

    Ok(enrich_web_share_status(
        status,
        available_ips,
        recv_dir.to_string_lossy().into_owned(),
    ))
}

#[tauri::command]
pub async fn stop_web_share(
    state: State<'_, DesktopAppState>,
) -> Result<WebShareStatusDto, String> {
    let _ = state.web_share.stop();
    get_web_share_status(state).await
}

#[tauri::command]
pub async fn web_share_select_ip(
    state: State<'_, DesktopAppState>,
    ip: String,
) -> Result<WebShareStatusDto, String> {
    let status = state
        .web_share
        .select_ip(&ip)
        .map_err(|e| format!("切换局域网地址失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}

#[tauri::command]
pub async fn web_share_add_files(
    state: State<'_, DesktopAppState>,
    paths: Vec<String>,
) -> Result<WebShareStatusDto, String> {
    let file_paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let status = state
        .web_share
        .add_shared_files(file_paths)
        .map_err(|e| format!("添加分享文件失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}

#[tauri::command]
pub async fn web_share_remove_file(
    state: State<'_, DesktopAppState>,
    file_id: String,
) -> Result<WebShareStatusDto, String> {
    let status = state
        .web_share
        .remove_shared_file(&file_id)
        .map_err(|e| format!("移除分享文件失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}
