//! Single-chat (`dm:*`) burn-after-reading data contracts, isolated `burn_media/` storage,
//! bidirectional countdown sync, and background expiration reaper.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lm_proto::{BurnRevealSync, CAP_BURN_MESSAGE, ControlFrame, DeviceId, UserId};
use lm_storage::{MessageRecord, MessageType, TransferDirection};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tracing::{debug, warn};

use crate::error::CoreError;
use crate::events::CoreEvent;
use crate::identity::{SELF_CONV_ID, hex_to_id, id_to_hex, now_unix_ms};
use crate::state::SharedCoreState;

/// JSON key inside `messages.extra_json` storing burn-after-reading state.
pub const BURN_EXTRA_KEY: &str = "limes_burn";

/// Minimum permitted countdown duration after reveal (seconds).
pub const BURN_TTL_MIN_SECS: u32 = 3;

/// Maximum permitted countdown duration after reveal (seconds).
pub const BURN_TTL_MAX_SECS: u32 = 3600;

/// Maximum accepted raw input image size for burn-after-reading (8 MiB).
pub const MAX_BURN_IMAGE_INPUT_BYTES: usize = 8 * 1024 * 1024;

/// Maximum raw image payload size embedded in the Stream `0x01` `BurnImageWireEnvelope` (2.5 MiB),
/// staying comfortably below `MAX_CONTROL_FRAME_BYTES` (4 MiB) after Base64 + JSON encoding.
pub const MAX_BURN_IMAGE_WIRE_BYTES: usize = 2 * 1024 * 1024 + 512 * 1024;

pub const BURN_TEXT_PLACEHOLDER: &str = "[阅后即焚消息]";
pub const BURN_IMAGE_PLACEHOLDER: &str = "[阅后即焚图片]";
pub const BURN_DESTROYED_PLACEHOLDER: &str = "[阅后即焚消息已销毁]";
pub const BURN_PEER_UNSUPPORTED_ERR: &str =
    "对方当前在线设备暂不支持阅后即焚，请升级至最新版客户端后重试";

/// Structured metadata persisted under `{"limes_burn": ...}` in `messages.extra_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnExtra {
    pub ttl_secs: u32,
    #[serde(default)]
    pub revealed_at_ms: Option<i64>,
    #[serde(default)]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub burned: bool,
    /// Single-segment filename strictly relative to `<DataDir>/burn_media/`.
    /// Never serialized onto the wire; cleared upon destruction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_file: Option<String>,
    /// MIME type for burn images (e.g. `image/png`, `image/jpeg`, `image/webp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_mime: Option<String>,
    /// Byte length of the stored burn image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BurnExtraEnvelope {
    limes_burn: BurnExtra,
}

impl BurnExtra {
    pub fn new_unrevealed(ttl_secs: u32) -> Self {
        Self {
            ttl_secs,
            revealed_at_ms: None,
            expires_at_ms: None,
            burned: false,
            media_file: None,
            media_mime: None,
            media_size: None,
        }
    }

    pub fn new_unrevealed_image(
        ttl_secs: u32,
        media_file: String,
        media_mime: String,
        media_size: u64,
    ) -> Self {
        Self {
            ttl_secs,
            revealed_at_ms: None,
            expires_at_ms: None,
            burned: false,
            media_file: Some(media_file),
            media_mime: Some(media_mime),
            media_size: Some(media_size),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        if !raw.contains(BURN_EXTRA_KEY) {
            return None;
        }
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let nested = value.get(BURN_EXTRA_KEY)?;
        let parsed: Self = serde_json::from_value(nested.clone()).ok()?;
        if !(BURN_TTL_MIN_SECS..=BURN_TTL_MAX_SECS).contains(&parsed.ttl_secs) {
            return None;
        }
        Some(parsed)
    }

    pub fn to_extra_json(&self) -> Result<String, CoreError> {
        serde_json::to_string(&BurnExtraEnvelope {
            limes_burn: self.clone(),
        })
        .map_err(|e| CoreError::InvalidArgument(format!("序列化阅后即焚状态失败: {e}")))
    }

    pub fn preview_label(&self, is_image: bool) -> &'static str {
        if self.burned {
            BURN_DESTROYED_PLACEHOLDER
        } else if is_image {
            BURN_IMAGE_PLACEHOLDER
        } else {
            BURN_TEXT_PLACEHOLDER
        }
    }

    pub fn is_expired_at(&self, now_ms: i64) -> bool {
        !self.burned && self.expires_at_ms.is_some_and(|exp| now_ms >= exp)
    }
}

/// Wire JSON envelope carried inside `ChatMessage.content` (`MessageKind::Text`) for burn text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnTextWireEnvelope {
    pub limes_kind: String,
    pub ttl_secs: u32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub revealed_at_ms: Option<i64>,
    #[serde(default)]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub burned: bool,
}

/// Wire JSON envelope carried inside `ChatMessage.content` (`MessageKind::Image`) for burn images.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnImageWireEnvelope {
    pub limes_kind: String,
    pub ttl_secs: u32,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub data_b64: String,
    #[serde(default)]
    pub revealed_at_ms: Option<i64>,
    #[serde(default)]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub burned: bool,
}

/// Validates that `ttl_secs` is within `3..=3600` seconds.
pub fn validate_burn_ttl(ttl_secs: u32) -> Result<u32, CoreError> {
    if !(BURN_TTL_MIN_SECS..=BURN_TTL_MAX_SECS).contains(&ttl_secs) {
        return Err(CoreError::InvalidArgument(format!(
            "阅后即焚销毁时长需在 {BURN_TTL_MIN_SECS} 秒至 {BURN_TTL_MAX_SECS} 秒之间"
        )));
    }
    Ok(ttl_secs)
}

/// Validates that `conv_id` is a non-self direct message conversation (`dm:<hex>`).
pub fn is_burn_eligible_conv_id(conv_id: &str) -> bool {
    conv_id != SELF_CONV_ID
        && conv_id
            .strip_prefix("dm:")
            .is_some_and(|uid_hex| hex_to_id(uid_hex).is_ok())
}

/// Detects supported image MIME type and canonical file extension strictly from magic bytes.
pub fn detect_burn_image_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(("image/png", "png"))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else if bytes.starts_with(b"BM") && bytes.len() >= 26 {
        Some(("image/bmp", "bmp"))
    } else {
        None
    }
}

/// Ensures `media_file` is a safe single-segment filename without separators or traversal.
pub fn is_safe_burn_media_file_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 || name.starts_with('.') {
        return false;
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') || name.contains("..") {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

/// Resolves a burn media file strictly under `burn_media_dir`.
pub fn resolve_safe_burn_media_path(burn_media_dir: &Path, media_file: &str) -> Option<PathBuf> {
    if !is_safe_burn_media_file_name(media_file) {
        return None;
    }
    let candidate = burn_media_dir.join(media_file);
    if candidate.parent() != Some(burn_media_dir) {
        return None;
    }
    Some(candidate)
}

/// Atomically writes burn image bytes to `<burn_media_dir>/<msg_id>.<ext>`.
pub(crate) fn write_burn_media_atomic(
    burn_media_dir: &Path,
    msg_id: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<String, CoreError> {
    let safe_id: String = msg_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let safe_ext: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if safe_id.is_empty() || safe_ext.is_empty() {
        return Err(CoreError::InvalidArgument("无效的阅后即焚图片标识".into()));
    }
    let file_name = format!("{safe_id}.{safe_ext}");
    if !is_safe_burn_media_file_name(&file_name) {
        return Err(CoreError::InvalidArgument(
            "无效的阅后即焚图片文件名".into(),
        ));
    }
    std::fs::create_dir_all(burn_media_dir)?;
    let final_path = burn_media_dir.join(&file_name);
    let tmp_path = burn_media_dir.join(format!("{file_name}.{}.tmp", ulid::Ulid::new()));
    if let Err(err) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CoreError::Io(err));
    }
    if let Err(err) = std::fs::rename(&tmp_path, &final_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CoreError::Io(err));
    }
    Ok(file_name)
}

/// Deletes a burn media file strictly under `burn_media_dir` (never traverses outside).
pub(crate) fn remove_burn_media_if_safe(burn_media_dir: &Path, media_file: &str) {
    let Some(path) = resolve_safe_burn_media_path(burn_media_dir, media_file) else {
        return;
    };
    if !path.exists() {
        return;
    }
    if let (Ok(root_canon), Ok(target_canon)) = (burn_media_dir.canonicalize(), path.canonicalize())
        && !target_canon.starts_with(&root_canon)
    {
        warn!(?path, "blocked out-of-root burn media deletion");
        return;
    }
    if let Err(err) = std::fs::remove_file(&path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        warn!(%err, ?path, "failed removing burned media file from disk");
    }
}

/// Removes any `burn_media/` file linked to `msg_id` and clears its in-memory burn deadline.
pub(crate) async fn cleanup_burn_media_for_message(state: &SharedCoreState, msg_id: &str) {
    {
        let mut guard = match state.burn_deadlines.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(msg_id);
    }
    let Ok(Some(msg)) = state.storage.get_message(msg_id.to_string()).await else {
        return;
    };
    if let Some(burn) = msg.extra_json.as_deref().and_then(BurnExtra::parse)
        && let Some(media_file) = burn.media_file.as_deref()
    {
        remove_burn_media_if_safe(&state.storage.layout().burn_media_dir(), media_file);
    }
}

/// Removes all `burn_media/` files and in-memory deadlines belonging to `conv_id`.
pub(crate) async fn cleanup_burn_media_for_conv(state: &SharedCoreState, conv_id: &str) {
    let Ok(rows) = state
        .storage
        .list_burn_messages(Some(conv_id.to_string()))
        .await
    else {
        return;
    };
    if rows.is_empty() {
        return;
    }
    let burn_dir = state.storage.layout().burn_media_dir();
    let mut guard_ids = Vec::with_capacity(rows.len());
    for msg in rows {
        guard_ids.push(msg.msg_id);
        if let Some(burn) = msg.extra_json.as_deref().and_then(BurnExtra::parse)
            && let Some(media_file) = burn.media_file.as_deref()
        {
            remove_burn_media_if_safe(&burn_dir, media_file);
        }
    }
    let mut guard = match state.burn_deadlines.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    for id in guard_ids {
        guard.remove(&id);
    }
}

/// Monotonically merges a reveal timestamp pair into `local`.
/// Never un-burns, never extends an existing expiration, and strictly clamps `expires_at_ms`
/// to `min(clamped_rev + ttl_secs * 1000, local_now_ms + ttl_secs * 1000)` to defend against
/// cross-device clock skew or malicious future timestamps.
pub(crate) fn merge_burn_reveal_into_extra(
    local: &BurnExtra,
    revealed_at_ms: i64,
    expires_at_ms: i64,
    local_now_ms: i64,
) -> Option<BurnExtra> {
    if local.burned || revealed_at_ms <= 0 {
        return None;
    }
    let clamped_rev = revealed_at_ms.min(local_now_ms);
    let max_ttl_ms = i64::from(local.ttl_secs).saturating_mul(1000);
    let local_max_exp = local_now_ms.saturating_add(max_ttl_ms);
    let clamped_exp = expires_at_ms
        .max(clamped_rev)
        .min(clamped_rev.saturating_add(max_ttl_ms))
        .min(local_max_exp);

    match (local.revealed_at_ms, local.expires_at_ms) {
        (Some(cur_rev), Some(cur_exp)) => {
            let next_rev = cur_rev.min(clamped_rev);
            let next_exp = cur_exp.min(clamped_exp);
            if next_rev == cur_rev && next_exp == cur_exp {
                return None;
            }
            let mut next = local.clone();
            next.revealed_at_ms = Some(next_rev);
            next.expires_at_ms = Some(next_exp);
            Some(next)
        }
        _ => {
            let mut next = local.clone();
            next.revealed_at_ms = Some(clamped_rev);
            next.expires_at_ms = Some(clamped_exp);
            Some(next)
        }
    }
}

/// Merges a remote `BurnExtra` snapshot (e.g. from `SyncBatch`) into local `extra_json`.
/// Returns `Some((merged_json, merged_extra, should_burn_now))` when state advanced.
pub(crate) fn merge_burn_extra_states(
    local_raw: &str,
    remote_raw: &str,
    now_ms: i64,
) -> Option<(String, BurnExtra, bool)> {
    let local = BurnExtra::parse(local_raw)?;
    let remote = BurnExtra::parse(remote_raw)?;
    if local.burned {
        return None;
    }
    if remote.burned {
        let mut next = local.clone();
        if let (Some(r), Some(e)) = (remote.revealed_at_ms, remote.expires_at_ms)
            && let Some(m) = merge_burn_reveal_into_extra(&next, r, e, now_ms)
        {
            next = m;
        }
        next.burned = true;
        let json = next.to_extra_json().ok()?;
        return Some((json, next, true));
    }
    if let (Some(rev), Some(exp)) = (remote.revealed_at_ms, remote.expires_at_ms)
        && let Some(merged) = merge_burn_reveal_into_extra(&local, rev, exp, now_ms)
    {
        let should_burn = merged.is_expired_at(now_ms);
        let json = merged.to_extra_json().ok()?;
        return Some((json, merged, should_burn));
    }
    None
}

/// Registers a burn deadline in memory (keeping the earliest deadline if already present).
pub(crate) fn schedule_burn_deadline(state: &SharedCoreState, msg_id: String, expires_at_ms: i64) {
    let mut guard = match state.burn_deadlines.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    guard
        .entry(msg_id)
        .and_modify(|cur| {
            if expires_at_ms < *cur {
                *cur = expires_at_ms;
            }
        })
        .or_insert(expires_at_ms);
}

/// Atomically destroys a burn-after-reading message:
/// 1. Removes in-memory deadline;
/// 2. Wipes SQLite `content = ""`, removes residual `messages_fts` & `delivery_outbox`, marks `burned = true`;
/// 3. Physically deletes any associated file in `burn_media/` (and any received copy inside `recv_files_dir`);
/// 4. Emits `CoreEvent::MessageBurned`.
pub(crate) async fn burn_message_now(
    state: &SharedCoreState,
    msg_id: &str,
) -> Result<Option<String>, CoreError> {
    burn_message_now_with_timestamps(state, msg_id, None, None).await
}

/// Same as [`burn_message_now`], preserving optional remote/merged reveal timestamps so
/// `sync_pending_burn_states_to_peer` can relay destruction to a third offline device.
pub(crate) async fn burn_message_now_with_timestamps(
    state: &SharedCoreState,
    msg_id: &str,
    override_revealed_at_ms: Option<i64>,
    override_expires_at_ms: Option<i64>,
) -> Result<Option<String>, CoreError> {
    {
        let mut guard = match state.burn_deadlines.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(msg_id);
    }

    let Some(msg) = state.storage.get_message(msg_id.to_string()).await? else {
        return Ok(None);
    };
    let Some(extra_raw) = msg.extra_json.as_deref() else {
        return Ok(None);
    };
    let Some(burn) = BurnExtra::parse(extra_raw) else {
        return Ok(None);
    };
    if burn.burned {
        return Ok(None);
    }

    let revealed_at_ms = match (burn.revealed_at_ms, override_revealed_at_ms) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let expires_at_ms = match (burn.expires_at_ms, override_expires_at_ms) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };

    let burned_extra = BurnExtra {
        ttl_secs: burn.ttl_secs,
        revealed_at_ms,
        expires_at_ms,
        burned: true,
        media_file: None,
        media_mime: None,
        media_size: None,
    };
    let burned_json = burned_extra.to_extra_json()?;

    state
        .storage
        .burn_message_atomic(msg.msg_id.clone(), burned_json.clone())
        .await?;

    // Physically erase any burn_media file.
    let burn_dir = state.storage.layout().burn_media_dir();
    if let Some(media_file) = burn.media_file.as_deref() {
        remove_burn_media_if_safe(&burn_dir, media_file);
    }

    // Defense-in-depth: also remove any received transfer file linked to this msg_id
    // strictly if located within `burn_media_dir` or configured `recv_files_dir`.
    if let Ok(transfers) = state
        .storage
        .list_file_transfers_for_message(msg.msg_id.clone())
        .await
    {
        let cfg_recv = state
            .storage
            .load_config()
            .ok()
            .and_then(|c| c.storage.recv_dir);
        let recv_root = state.storage.layout().recv_files_dir(cfg_recv.as_deref());
        let burn_canon = burn_dir.canonicalize().ok();
        let recv_canon = recv_root.canonicalize().ok();
        for ft in transfers {
            if ft.direction != TransferDirection::Recv || ft.local_path.trim().is_empty() {
                continue;
            }
            let p = Path::new(&ft.local_path);
            if let Ok(p_canon) = p.canonicalize() {
                let in_burn = burn_canon.as_ref().is_some_and(|r| p_canon.starts_with(r));
                let in_recv = recv_canon.as_ref().is_some_and(|r| p_canon.starts_with(r));
                if in_burn || in_recv {
                    let _ = std::fs::remove_file(&p_canon);
                }
            }
        }
    }

    state.emit(CoreEvent::MessageBurned {
        conv_id: msg.conv_id,
        msg_id: msg.msg_id,
        extra_json: burned_json.clone(),
    });
    Ok(Some(burned_json))
}

/// Deletes temporary (`tmp_*`, `*.tmp`) and orphaned regular files inside `burn_media_dir`
/// that are not referenced by any unburned `BurnExtra.media_file`. Never follows symlinks.
pub(crate) fn sweep_orphan_burn_media_files(
    burn_media_dir: &Path,
    active_media_files: &HashSet<String>,
) -> usize {
    let Ok(entries) = std::fs::read_dir(burn_media_dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        let is_temp = name.starts_with("tmp_") || name.ends_with(".tmp");
        let is_orphan = !active_media_files.contains(name.as_ref());
        if is_temp || is_orphan {
            let path = entry.path();
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    warn!(%err, ?path, "failed removing orphan/temp burn media file");
                }
                Err(_) => {}
            }
        }
    }
    removed
}

/// Scans SQLite for all unburned burn messages, destroying expired ones, scheduling active
/// countdowns into `burn_deadlines`, and sweeping temp/orphan regular files in `burn_media/`.
pub(crate) async fn scan_and_schedule_pending_burns(state: &SharedCoreState) {
    let rows = match state.storage.list_burn_messages(None).await {
        Ok(r) => r,
        Err(err) => {
            warn!(%err, "failed scanning pending burn messages at startup");
            return;
        }
    };
    let now_ms = now_unix_ms() as i64;
    let mut active_media_files: HashSet<String> = HashSet::new();
    for msg in rows {
        let Some(raw) = msg.extra_json.as_deref() else {
            continue;
        };
        let Some(burn) = BurnExtra::parse(raw) else {
            continue;
        };
        if burn.burned {
            continue;
        }
        if let Some(exp) = burn.expires_at_ms {
            if now_ms >= exp {
                match burn_message_now(state, &msg.msg_id).await {
                    Ok(_) => continue,
                    Err(err) => {
                        warn!(%err, msg_id = %msg.msg_id, "failed burning expired message on startup");
                    }
                }
            } else {
                schedule_burn_deadline(state, msg.msg_id, exp);
            }
        }
        if let Some(media_file) = burn.media_file
            && is_safe_burn_media_file_name(&media_file)
        {
            active_media_files.insert(media_file);
        }
    }

    let burn_dir = state.storage.layout().burn_media_dir();
    let swept = sweep_orphan_burn_media_files(&burn_dir, &active_media_files);
    if swept > 0 {
        debug!(swept, "swept temp/orphan files from burn_media directory");
    }
}

/// Background task polling in-memory burn deadlines every 500ms and destroying expired messages.
pub(crate) fn spawn_burn_reaper_task(
    state: Arc<SharedCoreState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(500));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    let now_ms = now_unix_ms() as i64;
                    let due: Vec<String> = {
                        let guard = match state.burn_deadlines.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        guard
                            .iter()
                            .filter(|(_, exp)| now_ms >= **exp)
                            .map(|(mid, _)| mid.clone())
                            .collect()
                    };
                    for msg_id in due {
                        if let Err(err) = burn_message_now(&state, &msg_id).await {
                            warn!(%err, %msg_id, "failed burning expired message in reaper task");
                        }
                    }
                }
            }
        }
    })
}

/// Broadcasts `ControlFrame::BurnRevealSync` to the DM peer's online devices and our own other
/// online devices (strictly gated by `CAP_BURN_MESSAGE`).
pub(crate) async fn broadcast_burn_reveal_sync(state: &Arc<SharedCoreState>, sync: BurnRevealSync) {
    if sync.validate().is_err() {
        return;
    }
    let Ok(net) = state.net() else {
        return;
    };
    let local_uid = state.local_user_id();
    let mut target_dids: Vec<DeviceId> = Vec::new();
    if let Some(peer_uid_hex) = sync.conv_id.strip_prefix("dm:")
        && let Ok(peer_uid) = hex_to_id(peer_uid_hex)
        && peer_uid != local_uid
        && !state.is_user_blocked(&peer_uid)
    {
        target_dids.extend(state.online_devices_for_user(&peer_uid));
    }
    target_dids.extend(state.own_other_online_devices());

    for did in target_dids {
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                did,
                CAP_BURN_MESSAGE,
                ControlFrame::BurnRevealSync(sync.clone()),
                false,
            )
            .await
        {
            debug!(%err, "failed sending BurnRevealSync to peer device");
        }
    }
}

/// Pushes revealed/burned DM burn message states when a colleague or own sibling device comes
/// back online, guaranteeing offline countdown/destruction convergence without any extra DB table.
pub(crate) async fn sync_pending_burn_states_to_peer(
    state: Arc<SharedCoreState>,
    peer_uid: UserId,
    peer_did: DeviceId,
) {
    let local_uid = state.local_user_id();
    if peer_did == state.local_device_id() || state.is_user_blocked(&peer_uid) {
        return;
    }
    let conv_filter = if peer_uid == local_uid {
        None
    } else {
        Some(format!("dm:{}", id_to_hex(&peer_uid)))
    };
    let Ok(rows) = state.storage.list_burn_messages(conv_filter).await else {
        return;
    };
    let Ok(net) = state.net() else {
        return;
    };
    for msg in rows {
        if !is_burn_eligible_conv_id(&msg.conv_id) {
            continue;
        }
        let Some(burn) = msg.extra_json.as_deref().and_then(BurnExtra::parse) else {
            continue;
        };
        let (Some(rev), Some(exp)) = (burn.revealed_at_ms, burn.expires_at_ms) else {
            continue;
        };
        let reader_uid = if msg.sender_uid.eq_ignore_ascii_case(&id_to_hex(&local_uid)) {
            msg.conv_id
                .strip_prefix("dm:")
                .and_then(|h| hex_to_id(h).ok())
                .unwrap_or(local_uid)
        } else {
            local_uid
        };
        let sync = BurnRevealSync {
            msg_id: msg.msg_id,
            conv_id: msg.conv_id,
            reader_uid,
            revealed_at_ms: rev,
            expires_at_ms: exp,
        };
        if sync.validate().is_err() {
            continue;
        }
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                peer_did,
                CAP_BURN_MESSAGE,
                ControlFrame::BurnRevealSync(sync),
                false,
            )
            .await
        {
            debug!(%err, "failed syncing pending burn state to reconnected peer");
        }
    }
}

/// Checks whether a stored message is a burn message and returns a masked preview string.
pub fn burn_preview_text(msg: &MessageRecord) -> Option<&'static str> {
    let burn = msg.extra_json.as_deref().and_then(BurnExtra::parse)?;
    Some(burn.preview_label(msg.msg_type == MessageType::Image))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burn_extra_json_matches_contract_and_validates_ttl() {
        assert!(validate_burn_ttl(2).is_err());
        assert!(validate_burn_ttl(3601).is_err());
        assert_eq!(validate_burn_ttl(3).ok(), Some(3));
        assert_eq!(validate_burn_ttl(5).ok(), Some(5));
        assert_eq!(validate_burn_ttl(45).ok(), Some(45));
        assert_eq!(validate_burn_ttl(30).ok(), Some(30));
        assert_eq!(validate_burn_ttl(3600).ok(), Some(3600));

        let extra = BurnExtra::new_unrevealed(30);
        let json = extra.to_extra_json().ok().unwrap_or_default();
        let val: serde_json::Value = serde_json::from_str(&json).unwrap_or(serde_json::Value::Null);
        assert_eq!(val["limes_burn"]["ttl_secs"], 30);
        assert!(val["limes_burn"]["revealed_at_ms"].is_null());
        assert!(val["limes_burn"]["expires_at_ms"].is_null());
        assert_eq!(val["limes_burn"]["burned"], false);

        let parsed = BurnExtra::parse(&json);
        assert_eq!(parsed, Some(extra));
    }

    #[test]
    fn burn_merge_is_monotonic_and_clamps_ttl() {
        let base = BurnExtra::new_unrevealed(30);
        let m1 = merge_burn_reveal_into_extra(&base, 1_000, 999_999, 1_000);
        assert_eq!(
            m1.as_ref().and_then(|b| b.expires_at_ms),
            Some(31_000),
            "must clamp expiry to revealed_at_ms + ttl_secs * 1000"
        );
        if let Some(revealed) = m1 {
            assert!(
                merge_burn_reveal_into_extra(&revealed, 5_000, 35_000, 5_000).is_none(),
                "must never extend an existing countdown"
            );
            let mut burned = revealed.clone();
            burned.burned = true;
            assert!(
                merge_burn_reveal_into_extra(&burned, 100, 200, 1_000).is_none(),
                "must never un-burn"
            );
        }

        // Future-skewed peer clock (10 min ahead) must be clamped to local_now_ms + ttl_secs.
        let local_now = 1_000_000;
        let skewed = merge_burn_reveal_into_extra(
            &base,
            local_now + 600_000,
            local_now + 630_000,
            local_now,
        );
        assert_eq!(
            skewed.as_ref().and_then(|b| b.expires_at_ms),
            Some(local_now + 30_000),
            "must clamp expiry to local_now_ms + ttl_secs * 1000 even when remote clock is ahead"
        );
        assert_eq!(
            skewed.as_ref().and_then(|b| b.revealed_at_ms),
            Some(local_now)
        );
    }

    #[test]
    fn burn_media_filename_guard_rejects_traversal() {
        assert!(is_safe_burn_media_file_name("01JABC.png"));
        assert!(!is_safe_burn_media_file_name("../secret.png"));
        assert!(!is_safe_burn_media_file_name("sub/a.png"));
        assert!(!is_safe_burn_media_file_name("sub\\a.png"));
        assert!(!is_safe_burn_media_file_name(".hidden"));
        assert!(!is_safe_burn_media_file_name(""));
    }
}
