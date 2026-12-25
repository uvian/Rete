//! On-demand LAN temporary HTTP web file share server (`axum`) for mobile / iOS browsers.
//!
//! Enforces `AGENTS.md` and `docs/04-ui-and-productivity-spec.md`:
//! - Started strictly on demand and stopped manually or automatically after TTL (default 15 min).
//! - Requires a cryptographically random 128-bit one-time session token in every route; rejects
//!   missing, invalid, or expired tokens.
//! - Exposes only physical LAN IPv4 addresses (filtered by `lm-net`) for QR code generation.
//! - Uploads enforce strict path sanitization (`lm-storage::sanitize_file_name` +
//!   `ensure_strictly_within_root`), disk-space reserve guard, configurable per-file size limit,
//!   streaming `.part` write + BLAKE3 verification + atomic rename into `RecvFiles`.
//! - Serves a clean, zero-CDN mobile-responsive web page for iOS Safari / Android / WeChat browsers.

use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, Multipart, Path as AxumPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use lm_storage::{
    allocate_unique_path, check_disk_space_for_receive, ensure_strictly_within_root,
    format_year_month_local, part_path_for, sanitize_file_name,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::{Notify, oneshot};
use tokio_util::io::ReaderStream;
use tracing::{info, warn};

/// Default session lifetime (15 minutes).
pub const DEFAULT_WEB_SHARE_TTL_SECS: u64 = 15 * 60;
/// Default maximum single uploaded file size (512 MiB).
pub const DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// Default disk free space reserve (512 MiB).
pub const DEFAULT_WEB_SHARE_DISK_RESERVE_MB: u64 = 512;
/// Maximum UTF-8 byte length of a single shared web text item (64 KiB).
pub const MAX_WEB_SHARE_TEXT_BYTES: usize = 64 * 1024;
/// Maximum number of shared text items retained in memory per session.
pub const MAX_WEB_SHARE_TEXT_ITEMS: usize = 50;
const WEB_SHARE_TEXT_BODY_LIMIT: usize = 96 * 1024;
const WEB_SHARE_SUBDIR_NAME: &str = "扫码互传";
const MAX_FILES_PER_UPLOAD: usize = 100;
const MAX_NON_FILE_FIELD_BYTES: u64 = 64 * 1024;
const MAX_TOTAL_UPLOAD_MULTIPLIER: u64 = 16;

/// Errors returned by [`WebShareManager`].
#[derive(Debug, Error)]
pub enum WebShareError {
    #[error("failed to bind temporary web share socket: {0}")]
    Bind(#[from] std::io::Error),

    #[error("no active LAN network interface available")]
    NoLanInterface,

    #[error("temporary web share session is not running")]
    NotRunning,

    #[error("selected IP address `{0}` is not in the active physical LAN interface list")]
    InvalidLanIp(String),

    #[error("file `{0}` does not exist or is not a regular file")]
    InvalidSharedFile(String),

    #[error("{0}")]
    InvalidText(String),
}

/// A selectable physical LAN IPv4 address exposed to the UI for QR generation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebShareLanIp {
    pub nic_name: String,
    pub ip: String,
    pub subnet: String,
}

/// Configuration for starting an on-demand temporary web share session.
#[derive(Debug, Clone)]
pub struct WebShareStartConfig {
    /// Device display label shown on the mobile browser page.
    pub host_name: String,
    /// Target `RecvFiles` root directory where uploaded files will be atomically saved.
    pub recv_dir: PathBuf,
    /// Active physical LAN IPv4 addresses (filtered by `lm-net`).
    pub available_ips: Vec<WebShareLanIp>,
    /// Optional preferred LAN IP to pre-select for the QR URL.
    pub preferred_ip: Option<String>,
    /// Bind address (default `0.0.0.0:0` for ephemeral OS-assigned port).
    pub bind_addr: SocketAddr,
    /// Session lifetime in seconds (default 900 = 15 minutes).
    pub ttl_secs: u64,
    /// Maximum allowed bytes per uploaded file (default 512 MiB).
    pub max_upload_bytes: u64,
    /// Minimum free disk space to reserve on target volume in MiB (default 512 MiB).
    pub disk_free_reserve_mb: u64,
    /// Local timezone offset in minutes for `<YYYY-MM>` archiving (default 480 = UTC+8).
    pub tz_offset_minutes: i32,
}

impl WebShareStartConfig {
    pub fn new(host_name: String, recv_dir: PathBuf, available_ips: Vec<WebShareLanIp>) -> Self {
        Self {
            host_name,
            recv_dir,
            available_ips,
            preferred_ip: None,
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            ttl_secs: DEFAULT_WEB_SHARE_TTL_SECS,
            max_upload_bytes: DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES,
            disk_free_reserve_mb: DEFAULT_WEB_SHARE_DISK_RESERVE_MB,
            tz_offset_minutes: 480,
        }
    }
}

/// Metadata for a desktop file shared for mobile download.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedDownloadFile {
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    #[serde(skip_serializing)]
    pub local_path: PathBuf,
    pub added_at_ms: i64,
}

/// Metadata for a file uploaded from a mobile browser and atomically committed to `RecvFiles`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceivedWebFile {
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub blake3_hex: String,
    pub saved_path: String,
    pub received_at_ms: i64,
}

/// Direction of an ephemeral shared text item in a temporary web share session.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WebShareTextDirection {
    DesktopToPhone,
    PhoneToDesktop,
}

/// Pure-memory bidirectional text item exchanged during a temporary web share session.
/// Never persisted to disk; automatically cleared when the session stops or expires.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SharedWebText {
    pub text_id: String,
    pub content: String,
    pub direction: WebShareTextDirection,
    pub created_at_ms: i64,
}

/// Public snapshot of the temporary web share session returned to desktop IPC / callers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebShareStatus {
    pub active: bool,
    pub url: Option<String>,
    pub selected_ip: Option<String>,
    pub available_ips: Vec<WebShareLanIp>,
    pub port: Option<u16>,
    pub expires_at_ms: Option<i64>,
    pub remaining_secs: u64,
    pub ttl_secs: u64,
    pub max_upload_bytes: u64,
    pub shared_files: Vec<SharedDownloadFile>,
    pub received_files: Vec<ReceivedWebFile>,
    pub shared_texts: Vec<SharedWebText>,
}

struct ActiveSession {
    token: String,
    host_name: String,
    recv_dir: PathBuf,
    port: u16,
    available_ips: Vec<WebShareLanIp>,
    selected_ip: RwLock<String>,
    expires_at_ms: i64,
    ttl_secs: u64,
    max_upload_bytes: u64,
    disk_free_reserve_mb: u64,
    tz_offset_minutes: i32,
    shared_files: RwLock<Vec<SharedDownloadFile>>,
    received_files: RwLock<Vec<ReceivedWebFile>>,
    shared_texts: RwLock<Vec<SharedWebText>>,
    commit_lock: Mutex<()>,
    closed: AtomicBool,
    shutdown_notify: Notify,
    shutdown_tx: RwLock<Option<oneshot::Sender<()>>>,
}

impl ActiveSession {
    fn is_expired(&self) -> bool {
        now_unix_ms() >= self.expires_at_ms
    }

    fn is_closed_or_expired(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.is_expired()
    }

    fn verify_token(&self, candidate: &str) -> bool {
        ct_eq_bytes(self.token.as_bytes(), candidate.as_bytes())
    }

    fn trigger_shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        self.shutdown_notify.notify_waiters();
        if let Ok(mut guard) = self.shutdown_tx.write()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(());
        }
    }

    fn current_url(&self) -> String {
        let ip = self
            .selected_ip
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "127.0.0.1".to_string());
        format!("http://{ip}:{}/s/{}", self.port, self.token)
    }

    fn push_shared_text(&self, content: String, direction: WebShareTextDirection) -> SharedWebText {
        let item = SharedWebText {
            text_id: ulid::Ulid::new().to_string(),
            content,
            direction,
            created_at_ms: now_unix_ms(),
        };
        if let Ok(mut guard) = self.shared_texts.write() {
            guard.insert(0, item.clone());
            if guard.len() > MAX_WEB_SHARE_TEXT_ITEMS {
                guard.truncate(MAX_WEB_SHARE_TEXT_ITEMS);
            }
        }
        item
    }

    fn to_status(&self) -> WebShareStatus {
        let now = now_unix_ms();
        let remaining_ms = self.expires_at_ms.saturating_sub(now).max(0) as u64;
        let remaining_secs = remaining_ms.div_ceil(1000);
        let selected_ip = self.selected_ip.read().map(|g| g.clone()).ok();
        let shared_files = self
            .shared_files
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let received_files = self
            .received_files
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let shared_texts = self
            .shared_texts
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        WebShareStatus {
            active: !self.is_expired(),
            url: Some(self.current_url()),
            selected_ip,
            available_ips: self.available_ips.clone(),
            port: Some(self.port),
            expires_at_ms: Some(self.expires_at_ms),
            remaining_secs,
            ttl_secs: self.ttl_secs,
            max_upload_bytes: self.max_upload_bytes,
            shared_files,
            received_files,
            shared_texts,
        }
    }
}

/// Manages an on-demand temporary LAN web file share server lifecycle.
#[derive(Default)]
pub struct WebShareManager {
    session: RwLock<Option<Arc<ActiveSession>>>,
}

impl WebShareManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a new temporary HTTP web share session on demand.
    /// Any previously running session is cleanly stopped first.
    pub async fn start(
        self: &Arc<Self>,
        cfg: WebShareStartConfig,
    ) -> Result<WebShareStatus, WebShareError> {
        let _ = self.stop();

        if cfg.available_ips.is_empty() {
            return Err(WebShareError::NoLanInterface);
        }

        let selected_ip = match cfg.preferred_ip {
            Some(ref pref) if cfg.available_ips.iter().any(|x| &x.ip == pref) => pref.clone(),
            _ => cfg.available_ips[0].ip.clone(),
        };

        std::fs::create_dir_all(&cfg.recv_dir)?;

        let listener = TcpListener::bind(cfg.bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let port = local_addr.port();

        let token = generate_token_128bit();
        let ttl_secs = cfg.ttl_secs.max(1);
        let now = now_unix_ms();
        let ttl_ms = i64::try_from(ttl_secs.saturating_mul(1000)).unwrap_or(i64::MAX);
        let expires_at_ms = now.saturating_add(ttl_ms);

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let session = Arc::new(ActiveSession {
            token,
            host_name: cfg.host_name,
            recv_dir: cfg.recv_dir,
            port,
            available_ips: cfg.available_ips,
            selected_ip: RwLock::new(selected_ip),
            expires_at_ms,
            ttl_secs,
            max_upload_bytes: cfg.max_upload_bytes.max(1024),
            disk_free_reserve_mb: cfg.disk_free_reserve_mb,
            tz_offset_minutes: cfg.tz_offset_minutes,
            shared_files: RwLock::new(Vec::new()),
            received_files: RwLock::new(Vec::new()),
            shared_texts: RwLock::new(Vec::new()),
            commit_lock: Mutex::new(()),
            closed: AtomicBool::new(false),
            shutdown_notify: Notify::new(),
            shutdown_tx: RwLock::new(Some(shutdown_tx)),
        });

        let previous = self
            .session
            .write()
            .ok()
            .and_then(|mut guard| guard.replace(Arc::clone(&session)));
        if let Some(old) = previous {
            old.trigger_shutdown();
        }

        let router = build_router(Arc::clone(&session));
        let server_session = Arc::clone(&session);
        let manager_weak = Arc::downgrade(self);

        tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            });
            if let Err(err) = server.await {
                warn!(%err, "LAN web share server exited with error");
            }
            // Clear session pointer if it still refers to this instance.
            if let Some(mgr) = manager_weak.upgrade()
                && let Ok(mut guard) = mgr.session.write()
                && guard
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(s, &server_session))
            {
                *guard = None;
            }
            info!(port = server_session.port, "LAN web share server stopped");
        });

        // Spawn auto-expiration watchdog (exits promptly if stopped manually).
        let expiry_session = Arc::clone(&session);
        let expiry_manager = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(ttl_secs)) => {
                    expiry_session.trigger_shutdown();
                    if let Some(mgr) = expiry_manager.upgrade()
                        && let Ok(mut guard) = mgr.session.write()
                        && guard
                            .as_ref()
                            .is_some_and(|s| Arc::ptr_eq(s, &expiry_session))
                    {
                        *guard = None;
                    }
                    info!(
                        port = expiry_session.port,
                        ttl_secs, "LAN web share session expired and closed automatically"
                    );
                }
                () = expiry_session.shutdown_notify.notified() => {}
            }
        });

        info!(port, ttl_secs, "LAN temporary web share started");
        Ok(session.to_status())
    }

    /// Stops the active temporary web share session immediately.
    pub fn stop(&self) -> bool {
        let taken = self.session.write().ok().and_then(|mut g| g.take());
        if let Some(session) = taken {
            session.trigger_shutdown();
            true
        } else {
            false
        }
    }

    /// Returns the current session status (automatically clears expired sessions).
    pub fn status(&self) -> WebShareStatus {
        let current = self.session.read().ok().and_then(|g| g.clone());
        if let Some(session) = current {
            if session.is_expired() {
                let _ = self.stop();
            } else {
                return session.to_status();
            }
        }
        WebShareStatus {
            active: false,
            url: None,
            selected_ip: None,
            available_ips: Vec::new(),
            port: None,
            expires_at_ms: None,
            remaining_secs: 0,
            ttl_secs: DEFAULT_WEB_SHARE_TTL_SECS,
            max_upload_bytes: DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES,
            shared_files: Vec::new(),
            received_files: Vec::new(),
            shared_texts: Vec::new(),
        }
    }

    /// Switches which physical LAN IP address is encoded in the QR URL without restarting the server.
    pub fn select_ip(&self, ip: &str) -> Result<WebShareStatus, WebShareError> {
        let session = self.active_session()?;
        if !session.available_ips.iter().any(|item| item.ip == ip) {
            return Err(WebShareError::InvalidLanIp(ip.to_string()));
        }
        if let Ok(mut guard) = session.selected_ip.write() {
            *guard = ip.to_string();
        }
        Ok(session.to_status())
    }

    /// Adds local files to the download shelf for mobile browsers.
    pub fn add_shared_files(&self, paths: Vec<PathBuf>) -> Result<WebShareStatus, WebShareError> {
        let session = self.active_session()?;
        let now = now_unix_ms();

        let mut added = Vec::new();
        for path in paths {
            let meta = std::fs::metadata(&path)
                .map_err(|_| WebShareError::InvalidSharedFile(path.display().to_string()))?;
            if !meta.is_file() {
                return Err(WebShareError::InvalidSharedFile(path.display().to_string()));
            }
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .ok_or_else(|| WebShareError::InvalidSharedFile(path.display().to_string()))?;

            added.push(SharedDownloadFile {
                file_id: ulid::Ulid::new().to_string(),
                file_name,
                size_bytes: meta.len(),
                local_path: path,
                added_at_ms: now,
            });
        }

        if let Ok(mut guard) = session.shared_files.write() {
            // Avoid duplicate entries pointing to the exact same canonical path.
            for item in added {
                if !guard
                    .iter()
                    .any(|existing| existing.local_path == item.local_path)
                {
                    guard.push(item);
                }
            }
        }

        Ok(session.to_status())
    }

    /// Removes a file from the mobile download shelf.
    pub fn remove_shared_file(&self, file_id: &str) -> Result<WebShareStatus, WebShareError> {
        let session = self.active_session()?;
        if let Ok(mut guard) = session.shared_files.write() {
            guard.retain(|f| f.file_id != file_id);
        }
        Ok(session.to_status())
    }

    /// Adds a pure-memory text item from desktop to phone.
    pub fn add_shared_text(&self, content: String) -> Result<WebShareStatus, WebShareError> {
        let session = self.active_session()?;
        if content.trim().is_empty() {
            return Err(WebShareError::InvalidText("文字内容不能为空".to_string()));
        }
        if content.len() > MAX_WEB_SHARE_TEXT_BYTES {
            return Err(WebShareError::InvalidText(format!(
                "文字内容超过单条上限（{} KB）",
                MAX_WEB_SHARE_TEXT_BYTES / 1024
            )));
        }
        let _ = session.push_shared_text(content, WebShareTextDirection::DesktopToPhone);
        Ok(session.to_status())
    }

    /// Removes a pure-memory shared text item by `text_id`.
    pub fn remove_shared_text(&self, text_id: &str) -> Result<WebShareStatus, WebShareError> {
        let session = self.active_session()?;
        if let Ok(mut guard) = session.shared_texts.write() {
            guard.retain(|t| t.text_id != text_id);
        }
        Ok(session.to_status())
    }

    fn active_session(&self) -> Result<Arc<ActiveSession>, WebShareError> {
        let current = self.session.read().ok().and_then(|g| g.clone());
        match current {
            Some(s) if !s.is_expired() => Ok(s),
            Some(_) => {
                let _ = self.stop();
                Err(WebShareError::NotRunning)
            }
            None => Err(WebShareError::NotRunning),
        }
    }
}

impl Drop for WebShareManager {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn build_router(session: Arc<ActiveSession>) -> Router {
    Router::new()
        .route("/", get(reject_unauthorized))
        .route("/s/{token}", get(serve_mobile_page))
        .route("/s/{token}/", get(serve_mobile_page))
        .route("/s/{token}/api/state", get(api_state))
        .route(
            "/s/{token}/api/texts",
            post(api_add_text).layer(DefaultBodyLimit::max(WEB_SHARE_TEXT_BODY_LIMIT)),
        )
        .route(
            "/s/{token}/api/upload",
            post(api_upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/s/{token}/api/files/{file_id}", get(api_download_file))
        .fallback(reject_unauthorized)
        .with_state(session)
}

fn validate_access(session: &ActiveSession, token: &str) -> Result<(), Response> {
    if !session.verify_token(token) {
        return Err((
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            "访问凭证无效，请重新扫码",
        )
            .into_response());
    }
    if session.is_expired() {
        session.trigger_shutdown();
        return Err((
            StatusCode::GONE,
            [(header::CACHE_CONTROL, "no-store")],
            "临时互传链接已过期，请在电脑端重新开启",
        )
            .into_response());
    }
    Ok(())
}

async fn reject_unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::CACHE_CONTROL, "no-store")],
        "请使用电脑端生成的二维码访问",
    )
        .into_response()
}

async fn serve_mobile_page(
    State(session): State<Arc<ActiveSession>>,
    AxumPath(token): AxumPath<String>,
) -> Response {
    if let Err(resp) = validate_access(&session, &token) {
        return resp;
    }

    let html = MOBILE_WEB_HTML
        .replace("__TOKEN__", &escape_html(&token))
        .replace("__HOST_NAME__", &escape_html(&session.host_name));

    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    (headers, Html(html)).into_response()
}

#[derive(Serialize)]
struct MobileStateResponse {
    host_name: String,
    remaining_secs: u64,
    max_upload_bytes: u64,
    shared_files: Vec<SharedDownloadFile>,
    received_files: Vec<ReceivedWebFile>,
    shared_texts: Vec<SharedWebText>,
}

async fn api_state(
    State(session): State<Arc<ActiveSession>>,
    AxumPath(token): AxumPath<String>,
) -> Response {
    if let Err(resp) = validate_access(&session, &token) {
        return resp;
    }

    let status = session.to_status();
    let payload = MobileStateResponse {
        host_name: session.host_name.clone(),
        remaining_secs: status.remaining_secs,
        max_upload_bytes: session.max_upload_bytes,
        shared_files: status.shared_files,
        received_files: status.received_files,
        shared_texts: status.shared_texts,
    };

    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    (headers, Json(payload)).into_response()
}

#[derive(Deserialize)]
struct AddTextRequest {
    content: String,
}

#[derive(Serialize)]
struct AddTextResponse {
    item: SharedWebText,
}

async fn api_add_text(
    State(session): State<Arc<ActiveSession>>,
    AxumPath(token): AxumPath<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = validate_access(&session, &token) {
        return resp;
    }

    let raw = match body {
        Ok(bytes) => bytes,
        Err(err) => {
            let (status, msg) = if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
                (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!(
                        "文字内容超过单条上限（{} KB）",
                        MAX_WEB_SHARE_TEXT_BYTES / 1024
                    ),
                )
            } else {
                (StatusCode::BAD_REQUEST, "请求内容格式异常".to_string())
            };
            return (status, [(header::CACHE_CONTROL, "no-store")], msg).into_response();
        }
    };

    let req: AddTextRequest = match serde_json::from_slice(&raw) {
        Ok(parsed) => parsed,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                [(header::CACHE_CONTROL, "no-store")],
                "请求数据格式无效",
            )
                .into_response();
        }
    };

    if req.content.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            [(header::CACHE_CONTROL, "no-store")],
            "文字内容不能为空",
        )
            .into_response();
    }

    if req.content.len() > MAX_WEB_SHARE_TEXT_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            [(header::CACHE_CONTROL, "no-store")],
            format!(
                "文字内容超过单条上限（{} KB）",
                MAX_WEB_SHARE_TEXT_BYTES / 1024
            ),
        )
            .into_response();
    }

    let item = session.push_shared_text(req.content, WebShareTextDirection::PhoneToDesktop);
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    (StatusCode::OK, headers, Json(AddTextResponse { item })).into_response()
}

async fn api_download_file(
    State(session): State<Arc<ActiveSession>>,
    AxumPath((token, file_id)): AxumPath<(String, String)>,
) -> Response {
    if let Err(resp) = validate_access(&session, &token) {
        return resp;
    }

    let shared = session
        .shared_files
        .read()
        .ok()
        .and_then(|list| list.iter().find(|f| f.file_id == file_id).cloned());

    let Some(shared) = shared else {
        return (StatusCode::NOT_FOUND, "文件不存在或已移除").into_response();
    };

    let file = match tokio::fs::File::open(&shared.local_path).await {
        Ok(f) => f,
        Err(_) => return (StatusCode::NOT_FOUND, "无法读取该文件").into_response(),
    };
    let size = file
        .metadata()
        .await
        .map(|m| m.len())
        .unwrap_or(shared.size_bytes);

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let ascii_fallback = ascii_filename_fallback(&shared.file_name);
    let encoded_utf8 = percent_encode_rfc5987(&shared.file_name);
    let disposition =
        format!("attachment; filename=\"{ascii_fallback}\"; filename*=UTF-8''{encoded_utf8}");

    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(val) = HeaderValue::from_str(&size.to_string()) {
        headers.insert(header::CONTENT_LENGTH, val);
    }
    if let Ok(val) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, val);
    }

    (headers, body).into_response()
}

#[derive(Serialize)]
struct UploadResponse {
    uploaded: Vec<ReceivedWebFile>,
}

struct PartFileCleanupGuard {
    path: Option<PathBuf>,
}

impl PartFileCleanupGuard {
    fn disarmed() -> Self {
        Self { path: None }
    }

    fn arm(&mut self, path: PathBuf) {
        self.path = Some(path);
    }

    fn disarm(&mut self) {
        self.path = None;
    }

    fn cleanup_now(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for PartFileCleanupGuard {
    fn drop(&mut self) {
        self.cleanup_now();
    }
}

async fn api_upload(
    State(session): State<Arc<ActiveSession>>,
    AxumPath(token): AxumPath<String>,
    mut multipart: Multipart,
) -> Response {
    if let Err(resp) = validate_access(&session, &token) {
        return resp;
    }

    let max_total_bytes = session
        .max_upload_bytes
        .saturating_mul(MAX_TOTAL_UPLOAD_MULTIPLIER);
    let mut total_uploaded_bytes: u64 = 0;
    let mut total_non_file_bytes: u64 = 0;
    let mut uploaded = Vec::new();

    loop {
        if session.is_closed_or_expired() {
            return (
                StatusCode::GONE,
                [(header::CACHE_CONTROL, "no-store")],
                "临时互传链接已过期或关闭，请在电脑端重新开启",
            )
                .into_response();
        }

        let next_field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(err) => {
                warn!(%err, "multipart upload stream failed");
                return (StatusCode::BAD_REQUEST, format!("上传数据格式异常：{err}"))
                    .into_response();
            }
        };

        let Some(raw_file_name) = next_field.file_name().map(str::to_string) else {
            // Drain non-file form fields with a strict size cap since DefaultBodyLimit is disabled.
            let mut field = next_field;
            loop {
                match field.chunk().await {
                    Ok(Some(chunk)) => {
                        total_non_file_bytes =
                            total_non_file_bytes.saturating_add(chunk.len() as u64);
                        if total_non_file_bytes > MAX_NON_FILE_FIELD_BYTES {
                            return (StatusCode::PAYLOAD_TOO_LARGE, "表单字段体积超过限制")
                                .into_response();
                        }
                    }
                    Ok(None) => break,
                    Err(_) => {
                        return (StatusCode::BAD_REQUEST, "上传表单数据异常").into_response();
                    }
                }
            }
            continue;
        };

        if uploaded.len() >= MAX_FILES_PER_UPLOAD {
            return (
                StatusCode::BAD_REQUEST,
                format!("单次最多上传 {MAX_FILES_PER_UPLOAD} 个文件"),
            )
                .into_response();
        }

        let safe_name = match sanitize_upload_filename(&raw_file_name) {
            Ok(name) => name,
            Err(msg) => {
                return (StatusCode::BAD_REQUEST, msg).into_response();
            }
        };

        let now = now_unix_ms();
        let month_dir = format_year_month_local(now, session.tz_offset_minutes);
        let dest_dir = session.recv_dir.join(month_dir).join(WEB_SHARE_SUBDIR_NAME);

        if let Err(err) = std::fs::create_dir_all(&dest_dir) {
            warn!(%err, "failed creating web share receive directory");
            return (StatusCode::INTERNAL_SERVER_ERROR, "无法创建接收目录").into_response();
        }

        if let Err(err) = check_disk_space_for_receive(&dest_dir, 0, session.disk_free_reserve_mb) {
            warn!(%err, "insufficient disk space for web share upload");
            return (
                StatusCode::INSUFFICIENT_STORAGE,
                "电脑接收目录剩余磁盘空间不足",
            )
                .into_response();
        }

        let candidate = dest_dir.join(&safe_name);
        let verified = match ensure_strictly_within_root(&session.recv_dir, &candidate) {
            Ok(p) => p,
            Err(_) => {
                return (StatusCode::BAD_REQUEST, "非法文件路径，已拒绝写入").into_response();
            }
        };

        // Use a globally unique `.part` staging filename so concurrent same-name uploads never
        // collide on `create_new(true)`.
        let staging_name = format!("{safe_name}.{}", ulid::Ulid::new());
        let part_path = part_path_for(&dest_dir.join(staging_name));

        // Declare RAII cleanup guard BEFORE `part_file` so on future cancellation / drop / panic,
        // `part_file` closes its OS handle FIRST (required on Windows) and then `part_guard`
        // removes the temporary `.part` file.
        let mut part_guard = PartFileCleanupGuard::disarmed();
        let mut part_file = match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
            .await
        {
            Ok(f) => {
                part_guard.arm(part_path.clone());
                f
            }
            Err(err) => {
                warn!(%err, path = %part_path.display(), "failed to open .part file");
                return (StatusCode::INTERNAL_SERVER_ERROR, "无法创建临时写入文件").into_response();
            }
        };

        let mut field = next_field;
        let mut hasher = blake3::Hasher::new();
        let mut written_bytes: u64 = 0;

        loop {
            if session.is_closed_or_expired() {
                drop(part_file);
                part_guard.cleanup_now();
                return (
                    StatusCode::GONE,
                    [(header::CACHE_CONTROL, "no-store")],
                    "临时互传链接已过期或关闭，临时文件已清理",
                )
                    .into_response();
            }
            match field.chunk().await {
                Ok(Some(chunk)) => {
                    written_bytes = written_bytes.saturating_add(chunk.len() as u64);
                    total_uploaded_bytes = total_uploaded_bytes.saturating_add(chunk.len() as u64);
                    if written_bytes > session.max_upload_bytes {
                        drop(part_file);
                        part_guard.cleanup_now();
                        return (
                            StatusCode::PAYLOAD_TOO_LARGE,
                            format!(
                                "文件超过单文件大小上限（{} MB）",
                                session.max_upload_bytes / (1024 * 1024)
                            ),
                        )
                            .into_response();
                    }
                    if total_uploaded_bytes > max_total_bytes {
                        drop(part_file);
                        part_guard.cleanup_now();
                        return (StatusCode::PAYLOAD_TOO_LARGE, "单次批量上传总体积超过上限")
                            .into_response();
                    }
                    hasher.update(&chunk);
                    if let Err(err) = part_file.write_all(&chunk).await {
                        drop(part_file);
                        part_guard.cleanup_now();
                        warn!(%err, "failed writing web share .part chunk");
                        return (StatusCode::INTERNAL_SERVER_ERROR, "写入文件失败").into_response();
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    drop(part_file);
                    part_guard.cleanup_now();
                    warn!(%err, "upload chunk interrupted");
                    return (StatusCode::BAD_REQUEST, "上传中断，临时文件已清理").into_response();
                }
            }
        }

        if let Err(err) = part_file.flush().await {
            drop(part_file);
            part_guard.cleanup_now();
            warn!(%err, "failed flushing .part file");
            return (StatusCode::INTERNAL_SERVER_ERROR, "文件落盘同步失败").into_response();
        }
        if let Err(err) = part_file.sync_all().await {
            drop(part_file);
            part_guard.cleanup_now();
            warn!(%err, "failed syncing .part file");
            return (StatusCode::INTERNAL_SERVER_ERROR, "文件落盘同步失败").into_response();
        }
        drop(part_file);

        let expected_hash = hasher.finalize();
        let part_for_verify = part_path.clone();
        let verify_res = tokio::task::spawn_blocking(move || verify_part_file(&part_for_verify))
            .await
            .map_err(|_| std::io::Error::other("verify task panicked"))
            .and_then(|r| r);

        match verify_res {
            Ok((disk_size, disk_hash))
                if disk_size == written_bytes && disk_hash == *expected_hash.as_bytes() => {}
            Ok(_) | Err(_) => {
                part_guard.cleanup_now();
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "文件完整性校验未通过，已丢弃临时文件",
                )
                    .into_response();
            }
        }

        // Serialize final unique-name allocation + atomic rename to eliminate TOCTOU overwrites
        // across concurrent uploads sharing the same sanitized filename.
        let final_path = {
            let Ok(_commit_guard) = session.commit_lock.lock() else {
                part_guard.cleanup_now();
                return (StatusCode::INTERNAL_SERVER_ERROR, "文件归档锁异常").into_response();
            };
            let target_path = allocate_unique_path(&verified);
            if let Err(err) = std::fs::rename(&part_path, &target_path) {
                part_guard.cleanup_now();
                warn!(%err, "failed atomic rename of .part file");
                return (StatusCode::INTERNAL_SERVER_ERROR, "文件归档重命名失败").into_response();
            }
            part_guard.disarm();
            target_path
        };

        let final_name = final_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(safe_name);

        let record = ReceivedWebFile {
            file_id: ulid::Ulid::new().to_string(),
            file_name: final_name,
            size_bytes: written_bytes,
            blake3_hex: expected_hash.to_hex().to_string(),
            saved_path: final_path.to_string_lossy().into_owned(),
            received_at_ms: now_unix_ms(),
        };

        if let Ok(mut guard) = session.received_files.write() {
            guard.insert(0, record.clone());
        }
        uploaded.push(record);
    }

    if uploaded.is_empty() {
        return (StatusCode::BAD_REQUEST, "未接收到有效文件").into_response();
    }

    (StatusCode::OK, Json(UploadResponse { uploaded })).into_response()
}

/// Strictly validates and sanitizes an untrusted upload filename from HTTP multipart headers.
pub fn sanitize_upload_filename(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("文件名为空");
    }
    // Explicitly reject dot traversal segments, path separators, drive/ADS colons, and NUL bytes.
    if trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err("文件名包含非法路径字符，已拒绝上传");
    }
    sanitize_file_name(trimmed).map_err(|_| "文件名不合法，已拒绝上传")
}

fn verify_part_file(path: &Path) -> std::io::Result<(u64, [u8; 32])> {
    let file = std::fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((total, *hasher.finalize().as_bytes()))
}

fn generate_token_128bit() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let mut hex = String::with_capacity(32);
    for b in bytes {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn ascii_filename_fallback(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "file.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn percent_encode_rfc5987(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Converts a slice of `lm_net::PhysicalNic` into selectable [`WebShareLanIp`] items.
pub fn lan_ips_from_nics(nics: &[lm_net::PhysicalNic]) -> Vec<WebShareLanIp> {
    let mut seen = HashMap::new();
    let mut out = Vec::with_capacity(nics.len());
    for nic in nics {
        let ip = nic.ip.to_string();
        if seen.insert(ip.clone(), ()).is_none() {
            out.push(WebShareLanIp {
                nic_name: nic.name.clone(),
                ip,
                subnet: format!("{}/{}", nic.network, nic.prefix_len),
            });
        }
    }
    out
}

const MOBILE_WEB_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>Rete 扫码互传</title>
<style>
:root{color-scheme:light dark;--bg:#f6f7f9;--card:#ffffff;--subtle:#f9fafb;--border:#e5e7eb;--text:#111827;--muted:#6b7280;--brand:#d94826;--brand-hover:#bb3e21;--brand-fg:#ffffff;--brand-text:#bd4226;--brand-soft:rgba(217,72,38,.09);--ok:#16a34a;--ok-soft:rgba(22,163,74,.10);--err:#dc2626}
@media(prefers-color-scheme:dark){:root{--bg:#121316;--card:#1b1d22;--subtle:#16181d;--border:#2b2f38;--text:#f3f4f6;--muted:#9ca3af;--brand:#df6549;--brand-hover:#e27257;--brand-fg:#1f2329;--brand-text:#e07359;--brand-soft:rgba(223,101,73,.16);--ok:#4ade80;--ok-soft:rgba(74,222,128,.14)}}
*{box-sizing:border-box;-webkit-tap-highlight-color:transparent}
body{margin:0;background:var(--bg);color:var(--text);font-family:-apple-system,BlinkMacSystemFont,"SF Pro Text","PingFang SC","Microsoft YaHei",sans-serif;line-height:1.45;padding:12px 14px calc(20px + env(safe-area-inset-bottom))}
.wrap{max-width:540px;margin:0 auto;display:flex;flex-direction:column;gap:10px}
.hdr{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:2px 2px}
.brand{display:flex;flex-direction:column;min-width:0}
.brand h1{margin:0;font-size:17px;font-weight:600;letter-spacing:-.01em}
.brand p{margin:1px 0 0;font-size:12px;color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pill{flex-shrink:0;font-size:12px;font-weight:500;padding:4px 10px;border-radius:999px;background:var(--brand-soft);color:var(--brand-text);font-variant-numeric:tabular-nums}
.card{background:var(--card);border:1px solid var(--border);border-radius:12px;padding:12px 14px;display:flex;flex-direction:column;gap:8px}
.card-h{display:flex;align-items:center;justify-content:space-between;gap:8px}
.card-h h2{margin:0;font-size:14px;font-weight:600}
.card-h span{font-size:12px;color:var(--muted);font-variant-numeric:tabular-nums}
.txt-input{width:100%;min-height:62px;max-height:160px;resize:vertical;border:1px solid var(--border);border-radius:10px;background:var(--subtle);color:var(--text);padding:8px 10px;font-family:inherit;font-size:16px;line-height:1.45;outline:none}
.txt-input:focus{border-color:var(--brand)}
.txt-input:disabled{opacity:.55}
.txt-bar{display:flex;align-items:center;justify-content:space-between;gap:8px}
.send-btn{flex-shrink:0;display:inline-flex;align-items:center;justify-content:center;min-height:36px;padding:0 16px;border:0;border-radius:9px;background:var(--brand);color:var(--brand-fg);font-size:14px;font-weight:500;cursor:pointer}
.send-btn:active{background:var(--brand-hover)}
.send-btn:disabled{opacity:.55}
.pick-btn{display:flex;align-items:center;justify-content:center;gap:8px;width:100%;min-height:42px;border:1px solid var(--brand);border-radius:10px;background:var(--brand-soft);color:var(--brand-text);font-size:14px;font-weight:600;cursor:pointer;padding:8px 14px}
.pick-btn:active{opacity:.85}
.pick-btn:disabled{opacity:.55}
.prog{display:none;flex-direction:column;gap:5px}
.prog.show{display:flex}
.bar-bg{height:6px;border-radius:999px;background:var(--border);overflow:hidden}
.bar-fg{height:100%;width:0;background:var(--brand);transition:width .12s linear}
.msg{font-size:12px;color:var(--muted);min-height:16px;line-height:1.4}
.msg.ok{color:var(--ok)}
.msg.err{color:var(--err)}
.list{display:flex;flex-direction:column;gap:8px}
.list:empty{display:none}
.item{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:9px 11px;border:1px solid var(--border);border-radius:10px;background:var(--subtle)}
.txt-item{display:flex;flex-direction:column;gap:6px;padding:9px 11px;border:1px solid var(--border);border-radius:10px;background:var(--subtle)}
.txt-head{display:flex;align-items:center;justify-content:space-between;gap:8px}
.txt-meta{display:flex;align-items:center;gap:6px;min-width:0}
.dir-tag{font-size:11px;font-weight:500;padding:2px 7px;border-radius:999px;white-space:nowrap}
.dir-d2p{background:var(--brand-soft);color:var(--brand-text)}
.dir-p2d{background:var(--ok-soft);color:var(--ok)}
.txt-time{font-size:11px;color:var(--muted);font-variant-numeric:tabular-nums}
.txt-acts{display:flex;align-items:center;gap:6px;flex-shrink:0}
.act-btn{text-decoration:none;display:inline-flex;align-items:center;justify-content:center;min-height:28px;padding:0 10px;border:1px solid var(--border);border-radius:7px;background:var(--card);color:var(--text);font-size:12px;font-weight:500;cursor:pointer}
.act-btn:active{opacity:.8}
.act-btn.copied{border-color:var(--ok);color:var(--ok)}
.act-btn.link-btn{border-color:transparent;background:var(--brand-soft);color:var(--brand-text)}
.txt-body{font-size:14px;line-height:1.5;white-space:pre-wrap;overflow-wrap:anywhere;word-break:break-word;max-height:168px;overflow-y:auto;-webkit-user-select:text;user-select:text}
.meta{min-width:0;flex:1}
.name{font-size:14px;font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.sub{font-size:12px;color:var(--muted);font-variant-numeric:tabular-nums}
.dl-btn{flex-shrink:0;text-decoration:none;display:inline-flex;align-items:center;justify-content:center;min-height:32px;padding:0 12px;border-radius:8px;background:var(--brand-soft);color:var(--brand-text);font-size:13px;font-weight:500}
.empty-inline{font-size:12px;color:var(--muted);padding:2px 0;text-align:left}
.banner{display:none;padding:10px 12px;border-radius:10px;border:1px solid var(--err);color:var(--err);font-size:13px;background:var(--card)}
.banner.show{display:block}
</style>
</head>
<body>
<div class="wrap">
  <header class="hdr">
    <div class="brand">
      <h1>Rete 扫码互传</h1>
      <p>已连接到 __HOST_NAME__</p>
    </div>
    <div id="ttl" class="pill">--:--</div>
  </header>

  <div id="expired" class="banner">当前临时连接已结束或过期，请在电脑端重新开启扫码互传。</div>

  <section class="card">
    <div class="card-h">
      <h2>文字互传</h2>
      <span id="textCount">仅内存暂存</span>
    </div>
    <textarea id="textInput" class="txt-input" rows="2" placeholder="输入或粘贴文字发送到电脑..." autocomplete="off"></textarea>
    <div class="txt-bar">
      <div id="textStatus" class="msg">关闭会话后自动清空，不落盘</div>
      <button id="sendTextBtn" class="send-btn" type="button">发送文字</button>
    </div>
    <div id="textList" class="list">
      <div class="empty-inline">暂无文字记录，电脑或手机发送后将即时显示</div>
    </div>
  </section>

  <section class="card">
    <div class="card-h">
      <h2>发送文件到电脑</h2>
      <span id="limitHint">单文件上限 --</span>
    </div>
    <input id="fileInput" type="file" multiple hidden>
    <button id="pickBtn" class="pick-btn" type="button">选择照片或文件上传</button>
    <div id="progWrap" class="prog">
      <div class="bar-bg"><div id="barFg" class="bar-fg"></div></div>
      <div id="progText" class="sub">准备上传...</div>
    </div>
    <div id="statusMsg" class="msg">文件将直接保存至电脑接收目录</div>
    <div id="uploadedList" class="list"></div>
  </section>

  <section class="card">
    <div class="card-h">
      <h2>从电脑下载文件</h2>
      <span id="sharedCount">0 个文件</span>
    </div>
    <div id="sharedList" class="list">
      <div class="empty-inline">电脑端暂未添加待下载文件</div>
    </div>
  </section>
</div>
<script>
(function(){
  const TOKEN="__TOKEN__";
  const MAX_TEXT_BYTES=65536;
  const base="/s/"+encodeURIComponent(TOKEN);
  const ttlEl=document.getElementById("ttl");
  const limitEl=document.getElementById("limitHint");
  const textInput=document.getElementById("textInput");
  const sendTextBtn=document.getElementById("sendTextBtn");
  const textStatus=document.getElementById("textStatus");
  const textCount=document.getElementById("textCount");
  const textList=document.getElementById("textList");
  const pickBtn=document.getElementById("pickBtn");
  const fileInput=document.getElementById("fileInput");
  const progWrap=document.getElementById("progWrap");
  const barFg=document.getElementById("barFg");
  const progText=document.getElementById("progText");
  const statusMsg=document.getElementById("statusMsg");
  const sharedList=document.getElementById("sharedList");
  const sharedCount=document.getElementById("sharedCount");
  const uploadedList=document.getElementById("uploadedList");
  const expiredEl=document.getElementById("expired");
  let remaining=0;
  let maxBytes=0;
  let closed=false;
  let sendingText=false;
  let failCount=0;
  let lastTextSig="";
  let lastSharedSig="";
  let lastUploadedSig="";
  const textMap=new Map();

  function fmtBytes(n){
    if(n<1024)return n+" B";
    if(n<1048576)return (n/1024).toFixed(1)+" KB";
    if(n<1073741824)return (n/1048576).toFixed(1)+" MB";
    return (n/1073741824).toFixed(2)+" GB";
  }
  function fmtTtl(s){
    const m=Math.floor(s/60),r=s%60;
    return String(m).padStart(2,"0")+":"+String(r).padStart(2,"0");
  }
  function fmtTime(ms){
    const d=new Date(ms||0);
    return String(d.getHours()).padStart(2,"0")+":"+String(d.getMinutes()).padStart(2,"0")+":"+String(d.getSeconds()).padStart(2,"0");
  }
  function utf8Len(s){
    if(typeof TextEncoder==="function")return new TextEncoder().encode(s).length;
    return unescape(encodeURIComponent(s)).length;
  }
  function esc(s){
    return String(s).replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
  }
  function extractSingleHttpUrl(raw){
    const trimmed=String(raw||"").trim();
    if(!trimmed||/\s/.test(trimmed))return null;
    try{
      const u=new URL(trimmed);
      if(u.protocol==="http:"||u.protocol==="https:")return u.href;
    }catch(_){}
    return null;
  }
  async function copyTextSafe(text,btnEl){
    let ok=false;
    if(navigator.clipboard&&typeof navigator.clipboard.writeText==="function"){
      try{
        await navigator.clipboard.writeText(text);
        ok=true;
      }catch(_){}
    }
    if(!ok){
      const ta=document.createElement("textarea");
      ta.value=text;
      ta.readOnly=true;
      ta.contentEditable="true";
      ta.style.position="fixed";
      ta.style.top="-9999px";
      ta.style.left="-9999px";
      ta.style.opacity="0";
      ta.style.fontSize="16px";
      document.body.appendChild(ta);
      try{
        const range=document.createRange();
        range.selectNodeContents(ta);
        const sel=window.getSelection();
        if(sel){sel.removeAllRanges();sel.addRange(range);}
        ta.focus({preventScroll:true});
        ta.setSelectionRange(0,999999);
        ok=document.execCommand("copy");
      }catch(_){
        ok=false;
      }finally{
        document.body.removeChild(ta);
      }
    }
    if(ok){
      if(btnEl){
        btnEl.textContent="已复制";
        btnEl.classList.add("copied");
        setTimeout(()=>{
          btnEl.textContent="复制";
          btnEl.classList.remove("copied");
        },1600);
      }
      textStatus.className="msg ok";
      textStatus.textContent="已复制到剪贴板";
    }else{
      textStatus.className="msg err";
      textStatus.textContent="当前浏览器限制自动复制，请长按文字选择复制";
    }
  }
  function markClosed(){
    closed=true;
    expiredEl.classList.add("show");
    pickBtn.disabled=true;
    textInput.disabled=true;
    sendTextBtn.disabled=true;
    ttlEl.textContent="已结束";
  }
  function renderTexts(items){
    textCount.textContent=items.length?items.length+" 条":"仅内存暂存";
    const sig=items.map(t=>t.text_id).join(",");
    if(sig===lastTextSig)return;
    lastTextSig=sig;
    textMap.clear();
    if(!items.length){
      textList.innerHTML='<div class="empty-inline">暂无文字记录，电脑或手机发送后将即时显示</div>';
      return;
    }
    textList.innerHTML=items.map(t=>{
      textMap.set(t.text_id,t.content);
      const fromDesk=t.direction==="desktop_to_phone";
      const dirCls=fromDesk?"dir-d2p":"dir-p2d";
      const dirLbl=fromDesk?"电脑发来":"手机发出";
      const url=extractSingleHttpUrl(t.content);
      const openHtml=url?'<a class="act-btn link-btn" href="'+esc(url)+'" target="_blank" rel="noopener noreferrer">打开</a>':"";
      return '<div class="txt-item"><div class="txt-head"><div class="txt-meta"><span class="dir-tag '+dirCls+'">'+dirLbl+'</span><span class="txt-time">'+fmtTime(t.created_at_ms)+'</span></div><div class="txt-acts">'+openHtml+'<button class="act-btn copy-btn" type="button" data-tid="'+esc(t.text_id)+'">复制</button></div></div><div class="txt-body">'+esc(t.content)+'</div></div>';
    }).join("");
  }
  async function refresh(){
    if(closed)return;
    try{
      const r=await fetch(base+"/api/state",{cache:"no-store"});
      if(!r.ok){markClosed();return;}
      failCount=0;
      const d=await r.json();
      remaining=d.remaining_secs||0;
      maxBytes=d.max_upload_bytes||0;
      ttlEl.textContent="剩余 "+fmtTtl(remaining);
      limitEl.textContent="单文件上限 "+fmtBytes(maxBytes);
      renderTexts(d.shared_texts||[]);
      const files=d.shared_files||[];
      sharedCount.textContent=files.length+" 个文件";
      const sharedSig=files.map(f=>f.file_id).join(",");
      if(sharedSig!==lastSharedSig){
        lastSharedSig=sharedSig;
        if(!files.length){
          sharedList.innerHTML='<div class="empty-inline">电脑端暂未添加待下载文件</div>';
        }else{
          sharedList.innerHTML=files.map(f=>'<div class="item"><div class="meta"><div class="name">'+esc(f.file_name)+'</div><div class="sub">'+fmtBytes(f.size_bytes)+'</div></div><a class="dl-btn" href="'+base+'/api/files/'+encodeURIComponent(f.file_id)+'">下载</a></div>').join("");
        }
      }
      const recvd=(d.received_files||[]).slice(0,8);
      const upSig=recvd.map(f=>f.file_id).join(",");
      if(upSig!==lastUploadedSig){
        lastUploadedSig=upSig;
        uploadedList.innerHTML=recvd.map(f=>'<div class="item"><div class="meta"><div class="name">'+esc(f.file_name)+'</div><div class="sub">已保存到电脑 · '+fmtBytes(f.size_bytes)+'</div></div></div>').join("");
      }
    }catch(_){
      failCount++;
      if(failCount>=2){markClosed();}
      else{setTimeout(()=>{if(!closed)refresh();},600);}
    }
  }
  async function sendText(){
    if(closed||sendingText)return;
    const raw=textInput.value;
    if(!raw.trim()){
      textStatus.className="msg err";
      textStatus.textContent="请输入要发送的文字";
      return;
    }
    if(utf8Len(raw)>MAX_TEXT_BYTES){
      textStatus.className="msg err";
      textStatus.textContent="文字内容超过单条上限（64 KB）";
      return;
    }
    sendingText=true;
    sendTextBtn.disabled=true;
    textStatus.className="msg";
    textStatus.textContent="正在发送...";
    try{
      const r=await fetch(base+"/api/texts",{
        method:"POST",
        headers:{"Content-Type":"application/json"},
        body:JSON.stringify({content:raw}),
        cache:"no-store"
      });
      if(r.ok){
        textInput.value="";
        textStatus.className="msg ok";
        textStatus.textContent="已发送到电脑";
        await refresh();
      }else{
        const errText=await r.text();
        textStatus.className="msg err";
        textStatus.textContent=errText||"发送失败，请重试";
        if(r.status===403||r.status===410)markClosed();
      }
    }catch(_){
      textStatus.className="msg err";
      textStatus.textContent="网络连接中断，请确认与电脑在同一局域网";
    }finally{
      sendingText=false;
      if(!closed)sendTextBtn.disabled=false;
    }
  }
  sendTextBtn.addEventListener("click",sendText);
  textInput.addEventListener("keydown",e=>{
    if((e.ctrlKey||e.metaKey)&&e.key==="Enter"){
      e.preventDefault();
      sendText();
    }
  });
  textList.addEventListener("click",e=>{
    const btn=e.target&&e.target.closest?e.target.closest(".copy-btn"):null;
    if(!btn)return;
    const tid=btn.getAttribute("data-tid");
    if(!tid||!textMap.has(tid))return;
    copyTextSafe(textMap.get(tid),btn);
  });
  pickBtn.addEventListener("click",()=>{if(!closed)fileInput.click();});
  fileInput.addEventListener("change",()=>{
    const files=Array.from(fileInput.files||[]);
    fileInput.value="";
    if(!files.length||closed)return;
    for(const f of files){
      if(maxBytes>0&&f.size>maxBytes){
        statusMsg.className="msg err";
        statusMsg.textContent="「"+f.name+"」超过单文件上限（"+fmtBytes(maxBytes)+"）";
        return;
      }
    }
    const fd=new FormData();
    files.forEach(f=>fd.append("file",f,f.name));
    pickBtn.disabled=true;
    progWrap.classList.add("show");
    barFg.style.width="0%";
    progText.textContent="正在上传 "+files.length+" 个文件...";
    statusMsg.className="msg";
    statusMsg.textContent="";
    const xhr=new XMLHttpRequest();
    xhr.open("POST",base+"/api/upload",true);
    xhr.upload.onprogress=e=>{
      if(e.lengthComputable&&e.total>0){
        const pct=Math.min(100,Math.round(e.loaded*100/e.total));
        barFg.style.width=pct+"%";
        progText.textContent="已上传 "+pct+"% ("+fmtBytes(e.loaded)+" / "+fmtBytes(e.total)+")";
      }
    };
    xhr.onload=()=>{
      pickBtn.disabled=closed;
      progWrap.classList.remove("show");
      if(xhr.status>=200&&xhr.status<300){
        statusMsg.className="msg ok";
        statusMsg.textContent="上传成功，已安全保存到电脑";
        refresh();
      }else{
        statusMsg.className="msg err";
        statusMsg.textContent=xhr.responseText||"上传失败，请重试";
        if(xhr.status===403||xhr.status===410)markClosed();
      }
    };
    xhr.onerror=()=>{
      pickBtn.disabled=closed;
      progWrap.classList.remove("show");
      statusMsg.className="msg err";
      statusMsg.textContent="网络连接中断，请确认与电脑在同一局域网";
    };
    xhr.send(fd);
  });
  document.addEventListener("visibilitychange",()=>{
    if(document.visibilityState==="visible")refresh();
  });
  window.addEventListener("pageshow",()=>{refresh();});
  setInterval(()=>{
    if(closed)return;
    if(remaining>0){remaining--;ttlEl.textContent="剩余 "+fmtTtl(remaining);}
    else{refresh();}
  },1000);
  setInterval(refresh,3000);
  refresh();
})();
</script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    /// Serializes localhost `axum::serve` tests to avoid Windows loopback `WSAECONNRESET`
    /// contention across concurrent `#[tokio::test]` current-thread runtimes.
    static WEB_SHARE_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn parse_chunked_body(raw: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut pos = 0usize;
        loop {
            let rel_end = raw[pos..].windows(2).position(|w| w == b"\r\n")?;
            let size_line = std::str::from_utf8(&raw[pos..pos + rel_end]).ok()?;
            let size_hex = size_line.split(';').next()?.trim();
            let chunk_len = usize::from_str_radix(size_hex, 16).ok()?;
            pos += rel_end + 2;
            if chunk_len == 0 {
                // Wait for terminating empty line (or trailers ending in `\r\n\r\n`).
                if raw[pos..].starts_with(b"\r\n")
                    || raw[pos..].windows(4).any(|w| w == b"\r\n\r\n")
                {
                    return Some(out);
                }
                return None;
            }
            if raw.len() < pos + chunk_len + 2 {
                return None;
            }
            out.extend_from_slice(&raw[pos..pos + chunk_len]);
            pos += chunk_len + 2;
        }
    }

    async fn raw_http_request(port: u16, req: &[u8]) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect test http server");
        // Server may respond early (e.g. 413 Payload Too Large) and close the socket before
        // draining the entire request body, so ignore write errors if response bytes arrive.
        let wres = stream.write_all(req).await;
        let fres = stream.flush().await;

        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let mut parsed_header: Option<(usize, String, Option<usize>, bool)> = None;
        let mut rres: std::io::Result<usize> = Ok(0);

        loop {
            match stream.read(&mut tmp).await {
                Ok(0) => {
                    rres = Ok(0);
                    break;
                }
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if parsed_header.is_none()
                        && let Some(sep) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&buf[..sep]).to_string();
                        let mut content_len = None;
                        let mut is_chunked = false;
                        for line in head.lines().skip(1) {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse::<usize>().ok();
                                } else if k.eq_ignore_ascii_case("transfer-encoding")
                                    && v.to_ascii_lowercase().contains("chunked")
                                {
                                    is_chunked = true;
                                }
                            }
                        }
                        parsed_header = Some((sep, head, content_len, is_chunked));
                    }
                    if let Some((sep, _, content_len, is_chunked)) = &parsed_header {
                        let body_start = sep + 4;
                        if let Some(len) = content_len {
                            if buf.len() >= body_start + len {
                                break;
                            }
                        } else if *is_chunked && parse_chunked_body(&buf[body_start..]).is_some() {
                            break;
                        }
                    }
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                    ) && parsed_header.is_some() =>
                {
                    rres = Err(err);
                    break;
                }
                Err(err) => {
                    rres = Err(err);
                    break;
                }
            }
        }

        let (sep, head, content_len, is_chunked) = parsed_header.unwrap_or_else(|| {
            panic!(
                "expected HTTP header separator, got {} bytes (write={wres:?}, flush={fres:?}, read={rres:?}): {:?}",
                buf.len(),
                String::from_utf8_lossy(&buf)
            )
        });
        let raw_body = &buf[sep + 4..];
        let body = if is_chunked {
            parse_chunked_body(raw_body).unwrap_or_else(|| raw_body.to_vec())
        } else if let Some(len) = content_len {
            raw_body[..raw_body.len().min(len)].to_vec()
        } else {
            raw_body.to_vec()
        };
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .expect("http status code");
        (status, head, body)
    }

    fn build_multipart_upload(token: &str, filename: &str, payload: &[u8]) -> Vec<u8> {
        let boundary = "----LimesTestBoundary987654321";
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(payload);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let mut req = format!(
            "POST /s/{token}/api/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        req.extend_from_slice(&body);
        req
    }

    #[test]
    fn sanitize_upload_filename_blocks_traversal_and_neutralizes_reserved() {
        assert!(sanitize_upload_filename("").is_err());
        assert!(sanitize_upload_filename("../evil.txt").is_err());
        assert!(sanitize_upload_filename("..\\evil.txt").is_err());
        assert!(sanitize_upload_filename("/etc/passwd").is_err());
        assert!(sanitize_upload_filename("C:\\Windows\\a.dll").is_err());
        assert!(sanitize_upload_filename("report.txt:ads").is_err());
        assert!(sanitize_upload_filename("sub/file.pdf").is_err());

        assert_eq!(sanitize_upload_filename("CON.txt").unwrap(), "_CON.txt");
        assert_eq!(
            sanitize_upload_filename("施工图_v2.pdf... ").unwrap(),
            "施工图_v2.pdf"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn web_share_enforces_auth_sanitization_size_limit_and_bidirectional_transfer() {
        let _guard = WEB_SHARE_TEST_LOCK.lock().await;
        let tmp_root =
            std::env::temp_dir().join(format!("limes-webshare-test-{}", ulid::Ulid::new()));
        let recv_dir = tmp_root.join("RecvFiles");
        let send_file = tmp_root.join("预算表_2026.txt");
        std::fs::create_dir_all(&recv_dir).expect("mkdir recv");
        std::fs::write(&send_file, b"Hello from Limes Desktop!").expect("write send file");

        let mgr = Arc::new(WebShareManager::new());
        let mut cfg = WebShareStartConfig::new(
            "WORKSTATION-01".to_string(),
            recv_dir.clone(),
            vec![WebShareLanIp {
                nic_name: "Ethernet".to_string(),
                ip: "127.0.0.1".to_string(),
                subnet: "127.0.0.0/8".to_string(),
            }],
        );
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.max_upload_bytes = 64 * 1024; // 64 KiB cap for test
        cfg.disk_free_reserve_mb = 1;

        let status = mgr.start(cfg).await.expect("start web share");
        assert!(status.active);
        let port = status.port.expect("port");
        let url = status.url.expect("url");
        let token = url.rsplit("/s/").next().expect("token in url").to_string();
        assert_eq!(token.len(), 32, "128-bit hex token must be 32 chars");

        // 1) Reject access without token and with wrong token.
        let (st_root, _, _) = raw_http_request(
            port,
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;
        assert_eq!(st_root, 401);

        let (st_bad, _, _) = raw_http_request(
            port,
            b"GET /s/00000000000000000000000000000000/api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n",
        )
        .await;
        assert_eq!(st_bad, 403);

        // 2) Valid token serves mobile HTML page & state JSON.
        let (st_html, _, html_body) = raw_http_request(
            port,
            format!("GET /s/{token} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n")
                .as_bytes(),
        )
        .await;
        assert_eq!(st_html, 200);
        let html_str = String::from_utf8_lossy(&html_body);
        assert!(html_str.contains("扫码互传"));
        assert!(html_str.contains("visibilitychange"));
        assert!(html_str.contains("extractSingleHttpUrl"));

        // 3) Desktop -> Phone download.
        let updated = mgr
            .add_shared_files(vec![send_file.clone()])
            .expect("add shared file");
        assert_eq!(updated.shared_files.len(), 1);
        let file_id = updated.shared_files[0].file_id.clone();

        let (st_dl, dl_head, dl_body) = raw_http_request(
            port,
            format!(
                "GET /s/{token}/api/files/{file_id} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .await;
        assert_eq!(st_dl, 200);
        assert!(
            dl_head
                .to_lowercase()
                .contains("content-disposition: attachment")
        );
        assert_eq!(dl_body, b"Hello from Limes Desktop!");

        // 4) Reject path traversal upload filename.
        let evil_req = build_multipart_upload(&token, "../../evil.exe", b"bad");
        let (st_evil, _, _) = raw_http_request(port, &evil_req).await;
        assert_eq!(st_evil, 400);

        // 5) Reject oversized upload and ensure no `.part` file remains.
        let big_payload = vec![0xABu8; 80 * 1024];
        let big_req = build_multipart_upload(&token, "too_big.bin", &big_payload);
        let (st_big, _, _) = raw_http_request(port, &big_req).await;
        assert_eq!(st_big, 413);

        // 6) Valid Phone -> Desktop upload writes `.part`, verifies BLAKE3, and atomically commits to RecvFiles.
        let good_payload = b"iPhone photo bytes 1234567890";
        let good_req = build_multipart_upload(&token, "现场照片_01.jpg", good_payload);
        let (st_up, _, _) = raw_http_request(port, &good_req).await;
        assert_eq!(st_up, 200);

        let after_up = mgr.status();
        assert_eq!(after_up.received_files.len(), 1);
        let saved = PathBuf::from(&after_up.received_files[0].saved_path);
        assert!(saved.is_file());
        assert!(saved.starts_with(&recv_dir));
        assert!(
            !part_path_for(&saved).exists(),
            ".part file must not remain after atomic rename"
        );
        assert_eq!(std::fs::read(&saved).expect("read saved"), good_payload);
        assert_eq!(
            after_up.received_files[0].blake3_hex,
            blake3::hash(good_payload).to_hex().to_string()
        );

        // 7) Manual stop shuts down server immediately.
        assert!(mgr.stop());
        assert!(!mgr.status().active);

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test]
    async fn web_share_auto_expires_and_rejects_expired_token() {
        let _guard = WEB_SHARE_TEST_LOCK.lock().await;
        let tmp_root =
            std::env::temp_dir().join(format!("limes-webshare-exp-{}", ulid::Ulid::new()));
        let recv_dir = tmp_root.join("RecvFiles");
        std::fs::create_dir_all(&recv_dir).expect("mkdir");

        let mgr = Arc::new(WebShareManager::new());
        let mut cfg = WebShareStartConfig::new(
            "TEST-HOST".to_string(),
            recv_dir.clone(),
            vec![WebShareLanIp {
                nic_name: "Ethernet".to_string(),
                ip: "127.0.0.1".to_string(),
                subnet: "127.0.0.0/8".to_string(),
            }],
        );
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.ttl_secs = 1; // 1 second TTL for fast expiration verification

        let st = mgr.start(cfg).await.expect("start");
        assert!(st.active);
        let port = st.port.expect("port");
        let token = st
            .url
            .as_deref()
            .and_then(|u| u.rsplit("/s/").next())
            .expect("token")
            .to_string();

        tokio::time::sleep(Duration::from_millis(1250)).await;
        assert!(!mgr.status().active, "session must auto-expire after TTL");

        // After auto-expiry, the TCP listener is closed so connecting fails (or rejects access).
        let connect_after = TcpStream::connect(("127.0.0.1", port)).await;
        if let Ok(mut stream) = connect_after {
            let req = format!(
                "GET /s/{token}/api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(req.as_bytes()).await;
            let mut resp = Vec::new();
            let _ = stream.read_to_end(&mut resp).await;
            let head = String::from_utf8_lossy(&resp);
            assert!(
                head.is_empty()
                    || head.starts_with("HTTP/1.1 410")
                    || head.starts_with("HTTP/1.1 403"),
                "expired session must not serve data, got: {head}"
            );
        }

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn expired_session_handler_returns_410_gone() {
        let _guard = WEB_SHARE_TEST_LOCK.lock().await;
        let tmp_root =
            std::env::temp_dir().join(format!("limes-webshare-410-{}", ulid::Ulid::new()));
        let recv_dir = tmp_root.join("RecvFiles");
        std::fs::create_dir_all(&recv_dir).expect("mkdir");

        let token = generate_token_128bit();
        let (tx, _rx) = oneshot::channel();
        let session = Arc::new(ActiveSession {
            token: token.clone(),
            host_name: "TEST".to_string(),
            recv_dir,
            port: 0,
            available_ips: Vec::new(),
            selected_ip: RwLock::new("127.0.0.1".to_string()),
            expires_at_ms: now_unix_ms() - 10_000,
            ttl_secs: 900,
            max_upload_bytes: 1024 * 1024,
            disk_free_reserve_mb: 1,
            tz_offset_minutes: 480,
            shared_files: RwLock::new(Vec::new()),
            received_files: RwLock::new(Vec::new()),
            shared_texts: RwLock::new(Vec::new()),
            commit_lock: Mutex::new(()),
            closed: AtomicBool::new(false),
            shutdown_notify: Notify::new(),
            shutdown_tx: RwLock::new(Some(tx)),
        });

        assert_eq!(
            session.to_status().remaining_secs,
            0,
            "expired session remaining_secs must be clamped to 0 without u64 wraparound"
        );

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let router = build_router(session);
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let (status, _, _) = raw_http_request(
            port,
            format!(
                "GET /s/{token}/api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .await;
        assert_eq!(status, 410);

        server_task.abort();
        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    fn count_part_files(root: &Path) -> usize {
        let mut count = 0usize;
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    count += count_part_files(&p);
                } else if p.extension().and_then(|e| e.to_str()) == Some("part") {
                    count += 1;
                }
            }
        }
        count
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_same_name_uploads_and_aborted_upload_leave_zero_part_files() {
        let _guard = WEB_SHARE_TEST_LOCK.lock().await;
        let tmp_root =
            std::env::temp_dir().join(format!("limes-webshare-conc-{}", ulid::Ulid::new()));
        let recv_dir = tmp_root.join("RecvFiles");
        std::fs::create_dir_all(&recv_dir).expect("mkdir recv");

        let mgr = Arc::new(WebShareManager::new());
        let mut cfg = WebShareStartConfig::new(
            "TEST-CONC".to_string(),
            recv_dir.clone(),
            vec![WebShareLanIp {
                nic_name: "Ethernet".to_string(),
                ip: "127.0.0.1".to_string(),
                subnet: "127.0.0.0/8".to_string(),
            }],
        );
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.max_upload_bytes = 256 * 1024;
        cfg.disk_free_reserve_mb = 1;

        let status = mgr.start(cfg).await.expect("start");
        let port = status.port.expect("port");
        let token = status
            .url
            .as_deref()
            .and_then(|u| u.rsplit("/s/").next())
            .expect("token")
            .to_string();

        // 1) Fire 4 concurrent uploads with the exact same filename and distinct contents.
        // Use HTTP/1.1 keep-alive so Windows loopback `Connection: close` socket teardown cannot
        // race ahead of client reads and mask valid 200 OK responses with WSAECONNRESET (10054).
        let mut tasks = Vec::new();
        for i in 0u8..4 {
            let tok = token.clone();
            let payload = vec![b'A' + i; 4096];
            tasks.push(tokio::spawn(async move {
                let req = String::from_utf8_lossy(&build_multipart_upload(
                    &tok,
                    "same_photo.jpg",
                    &payload,
                ))
                .replace("Connection: close", "Connection: keep-alive")
                .into_bytes();
                let mut stream = TcpStream::connect(("127.0.0.1", port))
                    .await
                    .expect("connect");
                stream.write_all(&req).await.expect("write");
                stream.flush().await.expect("flush");
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut expected_total: Option<usize> = None;
                loop {
                    let n = stream.read(&mut tmp).await.expect("read http response");
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if expected_total.is_none()
                        && let Some(sep) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&buf[..sep]);
                        let content_len = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        expected_total = Some(sep + 4 + content_len);
                    }
                    if let Some(total) = expected_total
                        && buf.len() >= total
                    {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf);
                assert!(
                    head.starts_with("HTTP/1.1 200"),
                    "task {i} expected 200, got {} bytes: {head:?}",
                    buf.len()
                );
                200u16
            }));
        }
        for (idx, t) in tasks.into_iter().enumerate() {
            let st = t
                .await
                .unwrap_or_else(|e| panic!("task {idx} join failed: {e}"));
            assert_eq!(st, 200, "concurrent same-name upload {idx} must succeed");
        }

        let after_conc = mgr.status();
        assert_eq!(after_conc.received_files.len(), 4);
        let mut unique_paths = std::collections::HashSet::new();
        for rec in &after_conc.received_files {
            assert!(PathBuf::from(&rec.saved_path).is_file());
            assert!(unique_paths.insert(rec.saved_path.clone()));
        }
        assert_eq!(count_part_files(&recv_dir), 0);

        // 2) Truncated / abruptly disconnected multipart upload must clean up `.part`.
        let boundary = "----LimesTruncatedBoundary";
        let header = format!(
            "POST /s/{token}/api/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: 10000\r\n\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"interrupted.bin\"\r\nContent-Type: application/octet-stream\r\n\r\npartial_bytes_"
        );
        {
            let mut stream = TcpStream::connect(("127.0.0.1", port))
                .await
                .expect("connect");
            stream.write_all(header.as_bytes()).await.expect("write");
            stream.flush().await.expect("flush");
            // Drop socket abruptly without sending closing boundary or remaining body.
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(
            count_part_files(&recv_dir),
            0,
            "aborted upload must never leave .part files behind"
        );

        // 3) Oversized non-file form field is rejected cleanly.
        let junk = "x".repeat((MAX_NON_FILE_FIELD_BYTES as usize) + 1024);
        let mut field_body = Vec::new();
        field_body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\n{junk}\r\n--{boundary}--\r\n"
            )
            .as_bytes(),
        );
        let mut junk_req = format!(
            "POST /s/{token}/api/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n",
            field_body.len()
        )
        .into_bytes();
        junk_req.extend_from_slice(&field_body);
        let (st_junk, _, _) = raw_http_request(port, &junk_req).await;
        assert_eq!(st_junk, 413);
        assert_eq!(count_part_files(&recv_dir), 0);

        let _ = mgr.stop();
        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    fn build_text_post_request(token: &str, json_body: &str) -> Vec<u8> {
        let mut req = format!(
            "POST /s/{token}/api/texts HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            json_body.len()
        )
        .into_bytes();
        req.extend_from_slice(json_body.as_bytes());
        req
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn web_share_bidirectional_text_security_limits_and_ephemeral_cleanup() {
        let _guard = WEB_SHARE_TEST_LOCK.lock().await;
        let tmp_root =
            std::env::temp_dir().join(format!("limes-webshare-text-{}", ulid::Ulid::new()));
        let recv_dir = tmp_root.join("RecvFiles");
        std::fs::create_dir_all(&recv_dir).expect("mkdir recv");

        let mgr = Arc::new(WebShareManager::new());
        // Not running returns empty texts and rejects text mutations.
        assert!(mgr.status().shared_texts.is_empty());
        assert!(matches!(
            mgr.add_shared_text("hello".to_string()),
            Err(WebShareError::NotRunning)
        ));

        let mut cfg = WebShareStartConfig::new(
            "TEXT-HOST".to_string(),
            recv_dir.clone(),
            vec![WebShareLanIp {
                nic_name: "Ethernet".to_string(),
                ip: "127.0.0.1".to_string(),
                subnet: "127.0.0.0/8".to_string(),
            }],
        );
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.disk_free_reserve_mb = 1;

        let status = mgr.start(cfg).await.expect("start web share");
        let port = status.port.expect("port");
        let token = status
            .url
            .as_deref()
            .and_then(|u| u.rsplit("/s/").next())
            .expect("token")
            .to_string();

        // 1) HTML check: 扫码互传 + visibilitychange + extractSingleHttpUrl.
        let (st_html, _, html_body) = raw_http_request(
            port,
            format!("GET /s/{token} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n")
                .as_bytes(),
        )
        .await;
        assert_eq!(st_html, 200);
        let html_str = String::from_utf8_lossy(&html_body);
        assert!(html_str.contains("扫码互传"));
        assert!(html_str.contains("visibilitychange"));
        assert!(html_str.contains("extractSingleHttpUrl"));

        // 2) Desktop -> Phone validation & add_shared_text / remove_shared_text.
        assert!(matches!(
            mgr.add_shared_text("   \n\t ".to_string()),
            Err(WebShareError::InvalidText(_))
        ));
        assert!(matches!(
            mgr.add_shared_text("a".repeat(MAX_WEB_SHARE_TEXT_BYTES + 1)),
            Err(WebShareError::InvalidText(_))
        ));

        let st_after_desk = mgr
            .add_shared_text("https://internal.example.local/report".to_string())
            .expect("desktop add text");
        assert_eq!(st_after_desk.shared_texts.len(), 1);
        assert_eq!(
            st_after_desk.shared_texts[0].direction,
            WebShareTextDirection::DesktopToPhone
        );
        let desk_text_id = st_after_desk.shared_texts[0].text_id.clone();

        // 3) Invalid token on POST /api/texts -> 403 + Cache-Control: no-store.
        let bad_req = build_text_post_request(
            "00000000000000000000000000000000",
            r#"{"content":"from bad token"}"#,
        );
        let (st_bad, bad_head, _) = raw_http_request(port, &bad_req).await;
        assert_eq!(st_bad, 403);
        assert!(bad_head.to_lowercase().contains("cache-control: no-store"));

        // 4) Empty / whitespace text on POST /api/texts -> 400 + no-store.
        let blank_req = build_text_post_request(&token, r#"{"content":"   \r\n\t  "}"#);
        let (st_blank, blank_head, _) = raw_http_request(port, &blank_req).await;
        assert_eq!(st_blank, 400);
        assert!(
            blank_head
                .to_lowercase()
                .contains("cache-control: no-store")
        );

        // 5) Over 64 KiB text (both 65 KiB JSON and >96 KiB body limit) -> 413 + no-store.
        let over_64k_json = serde_json::json!({
            "content": "x".repeat(MAX_WEB_SHARE_TEXT_BYTES + 1)
        })
        .to_string();
        let (st_over64, over64_head, _) =
            raw_http_request(port, &build_text_post_request(&token, &over_64k_json)).await;
        assert_eq!(st_over64, 413);
        assert!(
            over64_head
                .to_lowercase()
                .contains("cache-control: no-store")
        );

        let over_body_json = serde_json::json!({
            "content": "y".repeat(100 * 1024)
        })
        .to_string();
        let (st_over_body, over_body_head, _) =
            raw_http_request(port, &build_text_post_request(&token, &over_body_json)).await;
        assert_eq!(st_over_body, 413);
        assert!(
            over_body_head
                .to_lowercase()
                .contains("cache-control: no-store")
        );

        // 6) Valid Phone -> Desktop POST /api/texts returns 200 + { "item": SharedWebText }.
        let phone_json = serde_json::json!({
            "content": "手机发来的会议纪要\n第二行"
        })
        .to_string();
        let (st_phone, phone_head, phone_body) =
            raw_http_request(port, &build_text_post_request(&token, &phone_json)).await;
        assert_eq!(st_phone, 200);
        assert!(
            phone_head
                .to_lowercase()
                .contains("cache-control: no-store")
        );
        let parsed_post: serde_json::Value =
            serde_json::from_slice(&phone_body).expect("parse post text json");
        assert_eq!(parsed_post["item"]["direction"], "phone_to_desktop");
        assert_eq!(parsed_post["item"]["content"], "手机发来的会议纪要\n第二行");

        // 7) GET /api/state returns both directions (newest first).
        let (st_state, state_head, state_body) = raw_http_request(
            port,
            format!(
                "GET /s/{token}/api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .await;
        assert_eq!(st_state, 200);
        assert!(
            state_head
                .to_lowercase()
                .contains("cache-control: no-store")
        );
        let state_json: serde_json::Value =
            serde_json::from_slice(&state_body).expect("parse state json");
        let texts = state_json["shared_texts"]
            .as_array()
            .expect("shared_texts array");
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0]["direction"], "phone_to_desktop");
        assert_eq!(texts[1]["direction"], "desktop_to_phone");
        assert_eq!(texts[1]["text_id"], desk_text_id);

        // 8) remove_shared_text removes target item.
        let after_rm = mgr.remove_shared_text(&desk_text_id).expect("remove text");
        assert_eq!(after_rm.shared_texts.len(), 1);
        assert_eq!(
            after_rm.shared_texts[0].direction,
            WebShareTextDirection::PhoneToDesktop
        );

        // 9) Eviction beyond MAX_WEB_SHARE_TEXT_ITEMS (50) keeps newest 50 and drops oldest.
        for i in 1..=MAX_WEB_SHARE_TEXT_ITEMS {
            mgr.add_shared_text(format!("msg-{i:03}"))
                .expect("add text for eviction");
        }
        let st_capped = mgr.status();
        assert_eq!(st_capped.shared_texts.len(), MAX_WEB_SHARE_TEXT_ITEMS);
        assert_eq!(st_capped.shared_texts[0].content, "msg-050");
        assert_eq!(
            st_capped.shared_texts[MAX_WEB_SHARE_TEXT_ITEMS - 1].content,
            "msg-001"
        );

        // 10) Stop clears all texts from memory and writes nothing to disk.
        assert!(mgr.stop());
        assert!(mgr.status().shared_texts.is_empty());
        let entries_on_disk = std::fs::read_dir(&recv_dir).expect("read recv_dir").count();
        assert_eq!(
            entries_on_disk, 0,
            "shared texts must never be written to disk"
        );

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn expired_session_post_texts_returns_410_gone() {
        let _guard = WEB_SHARE_TEST_LOCK.lock().await;
        let tmp_root =
            std::env::temp_dir().join(format!("limes-webshare-text410-{}", ulid::Ulid::new()));
        let recv_dir = tmp_root.join("RecvFiles");
        std::fs::create_dir_all(&recv_dir).expect("mkdir");

        let token = generate_token_128bit();
        let (tx, _rx) = oneshot::channel();
        let session = Arc::new(ActiveSession {
            token: token.clone(),
            host_name: "TEST".to_string(),
            recv_dir,
            port: 0,
            available_ips: Vec::new(),
            selected_ip: RwLock::new("127.0.0.1".to_string()),
            expires_at_ms: now_unix_ms() - 10_000,
            ttl_secs: 900,
            max_upload_bytes: 1024 * 1024,
            disk_free_reserve_mb: 1,
            tz_offset_minutes: 480,
            shared_files: RwLock::new(Vec::new()),
            received_files: RwLock::new(Vec::new()),
            shared_texts: RwLock::new(Vec::new()),
            commit_lock: Mutex::new(()),
            closed: AtomicBool::new(false),
            shutdown_notify: Notify::new(),
            shutdown_tx: RwLock::new(Some(tx)),
        });

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let router = build_router(session);
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let req = build_text_post_request(&token, r#"{"content":"expired send"}"#);
        let (status, head, _) = raw_http_request(port, &req).await;
        assert_eq!(status, 410);
        assert!(head.to_lowercase().contains("cache-control: no-store"));

        server_task.abort();
        let _ = std::fs::remove_dir_all(&tmp_root);
    }
}
