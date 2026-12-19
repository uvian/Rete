//! V1.1-B LAN read-only Shared Cabinet (`临时共享柜`) sandbox, passcode authentication with
//! constant-time verification & rate limiting, and runtime state management.
//!
//! Security invariants enforced here:
//! 1. **Strictly read-only**: No write, delete, rename, or chmod operations exist in the protocol or
//!    in this module.
//! 2. **Path escape & symlink/Junction defense**: Every untrusted relative path is rejected if it
//!    contains NUL, `:`, leading `/` or `\`, UNC prefixes, `..` segments, or forbidden characters,
//!    and is THEN resolved via `std::fs::canonicalize()` (following all symlinks and Windows
//!    Directory Junctions) and strictly verified with `canon_target.starts_with(&canon_root)`.
//!    Directory listings and recursive searches also filter out any child entry whose canonical
//!    target escapes `canon_root`.
//! 3. **Constant-time passcode verification + failure rate limiting**: Passcodes are persisted only
//!    as salted BLAKE3 digests (`v1:<salt_hex>:<hash_hex>`) in `limes.toml`, verified via
//!    [`lm_crypto::ct_eq_hash`], and protected by per-`(peer_user_id, share_id)` lockout after
//!    consecutive wrong attempts.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use lm_crypto::ct_eq_hash;
use lm_net::{FileOfferDecision, Route};
use lm_proto::{
    DeviceId, FileOffer, FileRejectReason, MAX_SHARE_CABINETS_PER_NODE, MAX_SHARE_LIST_ENTRIES,
    MAX_SHARE_NAME_BYTES, MAX_SHARE_PASSCODE_BYTES, MAX_SHARE_PATH_BYTES, MAX_SHARE_SEARCH_RESULTS,
    ShareCabinetSummary, ShareEntry, ShareErrorCode, UserId,
};
use lm_storage::{ShareCabinetConfig, ShareVisibility};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::CoreError;
use crate::identity::now_unix_ms;

const PASSCODE_DOMAIN_PREFIX: &[u8] = b"limes-share-passcode-v1:";
const PASSCODE_SALT_LEN: usize = 16;

/// Consecutive wrong passcode attempts before locking out a caller for a given cabinet.
pub const SHARE_PASSCODE_MAX_FAILURES: u32 = 5;
/// Sliding window for counting wrong passcode attempts.
pub const SHARE_PASSCODE_FAILURE_WINDOW: Duration = Duration::from_secs(300);
/// Cooldown duration enforced after reaching [`SHARE_PASSCODE_MAX_FAILURES`].
pub const SHARE_PASSCODE_LOCKOUT_DURATION: Duration = Duration::from_secs(60);

const MAX_SEARCH_SCAN_ENTRIES: usize = 50_000;
const MAX_SEARCH_DEPTH: usize = 32;
const MAX_STATS_SCAN_ENTRIES: usize = 100_000;
const MAX_STATS_DEPTH: usize = 32;
const REQUESTED_DOWNLOAD_TTL: Duration = Duration::from_secs(3600);

/// Input payload for creating or updating a local read-only Shared Cabinet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertShareCabinetInput {
    /// `None` creates a new cabinet; `Some(id)` updates an existing cabinet.
    pub share_id: Option<String>,
    pub name: String,
    pub root_path: PathBuf,
    pub enabled: bool,
    pub visibility: ShareVisibility,
    pub allowed_user_ids: Vec<String>,
    pub allowed_group_ids: Vec<String>,
    /// Passcode mutation behavior:
    /// - `PasscodeUpdate::Keep` (default when editing): retain existing passcode hash.
    /// - `PasscodeUpdate::Clear`: remove passcode requirement.
    /// - `PasscodeUpdate::Set(code)`: hash and store a new passcode.
    pub passcode: PasscodeUpdate,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "mode", content = "value", rename_all = "snake_case")]
pub enum PasscodeUpdate {
    #[default]
    Keep,
    Clear,
    Set(String),
}

/// Snapshot of a local Shared Cabinet exposed to Desktop/CLI UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalShareCabinetSnapshot {
    pub share_id: String,
    pub name: String,
    pub root_path: String,
    pub enabled: bool,
    pub root_available: bool,
    pub visibility: ShareVisibility,
    pub allowed_user_ids: Vec<String>,
    pub allowed_group_ids: Vec<String>,
    pub has_passcode: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// Discovered remote Shared Cabinet on an online LAN peer (direct or relayed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteShareCabinetInfo {
    pub peer_user_id: UserId,
    pub peer_device_id: DeviceId,
    pub peer_display_name: String,
    pub peer_device_name: String,
    pub route: Route,
    pub summary: ShareCabinetSummary,
}

/// Result returned immediately when initiating a Stream `0x02` file pull from a remote cabinet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePullStartResult {
    pub transfer_id: String,
    pub file_name: String,
    pub file_size: u64,
}

/// Per-item result returned when pulling multiple files in a batch from a remote cabinet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareBatchPullItemResult {
    pub rel_path: String,
    pub transfer_id: Option<String>,
    pub file_name: Option<String>,
    pub file_size: u64,
    pub error: Option<String>,
}

/// Internal runtime record for a local Shared Cabinet (config + cached stats).
#[derive(Debug, Clone)]
pub struct LocalShareCabinetRuntime {
    pub config: ShareCabinetConfig,
    pub file_count: u64,
    pub total_bytes: u64,
    pub root_available: bool,
}

impl LocalShareCabinetRuntime {
    pub fn from_config(config: ShareCabinetConfig) -> Self {
        let root_available = config.root_path.is_dir();
        Self {
            config,
            file_count: 0,
            total_bytes: 0,
            root_available,
        }
    }

    pub fn to_snapshot(&self) -> LocalShareCabinetSnapshot {
        LocalShareCabinetSnapshot {
            share_id: self.config.share_id.clone(),
            name: self.config.name.clone(),
            root_path: self.config.root_path.to_string_lossy().into_owned(),
            enabled: self.config.enabled,
            root_available: self.root_available,
            visibility: self.config.visibility,
            allowed_user_ids: self.config.allowed_user_ids.clone(),
            allowed_group_ids: self.config.allowed_group_ids.clone(),
            has_passcode: self.config.passcode_hash.is_some(),
            file_count: self.file_count,
            total_bytes: self.total_bytes,
            created_at_ms: self.config.created_at_ms,
            updated_at_ms: self.config.updated_at_ms,
        }
    }

    pub fn to_summary(&self) -> ShareCabinetSummary {
        ShareCabinetSummary {
            share_id: self.config.share_id.clone(),
            name: self.config.name.clone(),
            requires_passcode: self.config.passcode_hash.is_some(),
            file_count: self.file_count,
            total_bytes: self.total_bytes,
            updated_at_ms: self.config.updated_at_ms,
        }
    }
}

/// Pending pull request authorized by the local user, used to authenticate incoming Stream `0x02`
/// `FileOffer` frames tagged with `__limes_share__:`.
#[derive(Debug, Clone)]
pub struct RequestedShareDownload {
    pub peer_device_id: DeviceId,
    pub share_id: String,
    pub rel_path: String,
    pub created_at: Instant,
}

#[derive(Debug, Clone)]
struct AuthAttemptState {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

/// Per-`(caller_user_id, share_id)` passcode brute-force rate limiter.
const MAX_PASSCODE_LIMITER_ENTRIES: usize = 4096;

#[derive(Debug, Default)]
pub struct PasscodeRateLimiter {
    entries: HashMap<(UserId, String), AuthAttemptState>,
}

impl PasscodeRateLimiter {
    fn prune_expired(&mut self, now: Instant) {
        self.entries.retain(|_, entry| match entry.locked_until {
            Some(until) => now < until,
            None => {
                now.saturating_duration_since(entry.window_start) <= SHARE_PASSCODE_FAILURE_WINDOW
            }
        });
    }

    pub fn check_locked(&mut self, user_id: UserId, share_id: &str, now: Instant) -> Option<u16> {
        let key = (user_id, share_id.to_string());
        let entry = self.entries.get_mut(&key)?;
        if let Some(until) = entry.locked_until {
            if now < until {
                let rem = until.saturating_duration_since(now).as_secs().max(1);
                return Some(u16::try_from(rem).unwrap_or(u16::MAX));
            }
            // Lockout elapsed: clear state so caller gets a fresh window.
            self.entries.remove(&key);
        } else if now.saturating_duration_since(entry.window_start) > SHARE_PASSCODE_FAILURE_WINDOW
        {
            self.entries.remove(&key);
        }
        None
    }

    pub fn record_failure(&mut self, user_id: UserId, share_id: &str, now: Instant) -> Option<u16> {
        let key = (user_id, share_id.to_string());
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_PASSCODE_LIMITER_ENTRIES {
            self.prune_expired(now);
            if self.entries.len() >= MAX_PASSCODE_LIMITER_ENTRIES {
                let oldest = self
                    .entries
                    .iter()
                    .filter(|(_, st)| st.locked_until.is_none_or(|u| now >= u))
                    .min_by_key(|(_, st)| st.window_start)
                    .or_else(|| self.entries.iter().min_by_key(|(_, st)| st.window_start))
                    .map(|(k, _)| k.clone());
                if let Some(k) = oldest {
                    self.entries.remove(&k);
                }
            }
        }
        let entry = self.entries.entry(key).or_insert(AuthAttemptState {
            failures: 0,
            window_start: now,
            locked_until: None,
        });

        if now.saturating_duration_since(entry.window_start) > SHARE_PASSCODE_FAILURE_WINDOW {
            entry.failures = 0;
            entry.window_start = now;
            entry.locked_until = None;
        }

        entry.failures = entry.failures.saturating_add(1);
        if entry.failures >= SHARE_PASSCODE_MAX_FAILURES {
            let until = now + SHARE_PASSCODE_LOCKOUT_DURATION;
            entry.locked_until = Some(until);
            let secs = SHARE_PASSCODE_LOCKOUT_DURATION.as_secs().max(1);
            return Some(u16::try_from(secs).unwrap_or(u16::MAX));
        }
        None
    }

    pub fn record_success(&mut self, user_id: UserId, share_id: &str) {
        self.entries.remove(&(user_id, share_id.to_string()));
    }
}

/// Central in-memory Shared Cabinet runtime state owned by `SharedCoreState`.
#[derive(Debug, Default)]
pub struct ShareManagerState {
    pub local_cabinets: Vec<LocalShareCabinetRuntime>,
    pub remote_cabinets: HashMap<DeviceId, Vec<ShareCabinetSummary>>,
    pub requested_downloads: HashMap<String, RequestedShareDownload>,
    pub rate_limiter: PasscodeRateLimiter,
}

impl ShareManagerState {
    pub fn from_configs(configs: Vec<ShareCabinetConfig>) -> Self {
        let local_cabinets = configs
            .into_iter()
            .filter(|c| !c.share_id.trim().is_empty())
            .take(MAX_SHARE_CABINETS_PER_NODE)
            .map(LocalShareCabinetRuntime::from_config)
            .collect();
        Self {
            local_cabinets,
            remote_cabinets: HashMap::new(),
            requested_downloads: HashMap::new(),
            rate_limiter: PasscodeRateLimiter::default(),
        }
    }

    pub fn has_any_active_cabinet(&self) -> bool {
        self.local_cabinets
            .iter()
            .any(|c| c.config.enabled && c.root_available)
    }

    pub fn persisted_configs(&self) -> Vec<ShareCabinetConfig> {
        self.local_cabinets
            .iter()
            .map(|c| c.config.clone())
            .collect()
    }

    pub fn find_local(&self, share_id: &str) -> Option<&LocalShareCabinetRuntime> {
        self.local_cabinets
            .iter()
            .find(|c| c.config.share_id == share_id)
    }

    pub fn find_local_mut(&mut self, share_id: &str) -> Option<&mut LocalShareCabinetRuntime> {
        self.local_cabinets
            .iter_mut()
            .find(|c| c.config.share_id == share_id)
    }

    pub fn register_requested_download(
        &mut self,
        transfer_id: String,
        peer_device_id: DeviceId,
        share_id: String,
        rel_path: String,
    ) {
        let now = Instant::now();
        self.requested_downloads
            .retain(|_, v| now.saturating_duration_since(v.created_at) < REQUESTED_DOWNLOAD_TTL);
        self.requested_downloads.insert(
            transfer_id,
            RequestedShareDownload {
                peer_device_id,
                share_id,
                rel_path,
                created_at: now,
            },
        );
    }

    pub fn remove_requested_download(&mut self, transfer_id: &str) {
        self.requested_downloads.remove(transfer_id);
    }

    /// Validates an incoming Stream `0x02` `FileOffer` tagged with `__limes_share__:` against
    /// explicitly requested local downloads. Unsolicited offers are ALWAYS rejected.
    pub fn decide_incoming_share_offer(
        &mut self,
        peer_device_id: DeviceId,
        offer: &FileOffer,
    ) -> FileOfferDecision {
        let now = Instant::now();
        self.requested_downloads
            .retain(|_, v| now.saturating_duration_since(v.created_at) < REQUESTED_DOWNLOAD_TTL);

        let Some(req) = self.requested_downloads.get(&offer.transfer_id) else {
            warn!(
                transfer_id = %offer.transfer_id,
                "rejected unsolicited __limes_share__ FileOffer"
            );
            return FileOfferDecision::Reject {
                reason: FileRejectReason::UserDeclined,
                detail: "no matching shared cabinet download request".to_string(),
            };
        };
        if req.peer_device_id != peer_device_id {
            warn!(
                transfer_id = %offer.transfer_id,
                "rejected __limes_share__ FileOffer from unexpected peer device"
            );
            return FileOfferDecision::Reject {
                reason: FileRejectReason::UserDeclined,
                detail: "peer device mismatch for shared cabinet download".to_string(),
            };
        }
        let expected_msg_id = format!("__limes_share__:{}", offer.transfer_id);
        if offer.msg_id != expected_msg_id {
            warn!(
                transfer_id = %offer.transfer_id,
                msg_id = %offer.msg_id,
                "rejected __limes_share__ FileOffer with mismatched msg_id tag"
            );
            return FileOfferDecision::Reject {
                reason: FileRejectReason::UserDeclined,
                detail: "mismatched shared cabinet msg_id tag".to_string(),
            };
        }
        // Single-use consumption prevents replayed offers using the same transfer_id within TTL.
        self.requested_downloads.remove(&offer.transfer_id);
        // User explicitly clicked Download in the Shared Cabinet UI -> auto-accept (still enforces
        // strict path sanitization, 512 MiB disk free space precheck, .part resume, and BLAKE3).
        FileOfferDecision::Accept {
            custom_final_path: None,
        }
    }

    pub fn update_remote_cabinets(
        &mut self,
        device_id: DeviceId,
        cabinets: Vec<ShareCabinetSummary>,
    ) -> bool {
        if cabinets.is_empty() {
            return self.remote_cabinets.remove(&device_id).is_some();
        }
        let changed = self.remote_cabinets.get(&device_id) != Some(&cabinets);
        self.remote_cabinets.insert(device_id, cabinets);
        changed
    }

    pub fn remove_remote_device(&mut self, device_id: &DeviceId) -> bool {
        self.remote_cabinets.remove(device_id).is_some()
    }
}

// ---------------------------------------------------------------------------
// Passcode Hashing & Constant-Time Verification
// ---------------------------------------------------------------------------

/// Derives a salted BLAKE3 verification string (`v1:<salt_hex>:<hash_hex>`) for a cabinet passcode.
pub fn hash_share_passcode(passcode: &str) -> Result<String, CoreError> {
    let trimmed = passcode.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidArgument("访问口令不能为空".to_string()));
    }
    if trimmed.len() > MAX_SHARE_PASSCODE_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "访问口令长度不能超过 {MAX_SHARE_PASSCODE_BYTES} 字节"
        )));
    }
    let mut salt = [0u8; PASSCODE_SALT_LEN];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let digest = compute_passcode_digest(&salt, trimmed);
    Ok(format!("v1:{}:{}", encode_hex(&salt), encode_hex(&digest)))
}

/// Verifies `candidate_passcode` against `stored_hash` in constant time using [`ct_eq_hash`].
pub fn verify_share_passcode(candidate_passcode: &str, stored_hash: &str) -> bool {
    let mut parts = stored_hash.split(':');
    let Some(version) = parts.next() else {
        return false;
    };
    let Some(salt_hex) = parts.next() else {
        return false;
    };
    let Some(digest_hex) = parts.next() else {
        return false;
    };
    if version != "v1" || parts.next().is_some() {
        return false;
    }
    let Ok(salt) = decode_hex_fixed::<PASSCODE_SALT_LEN>(salt_hex) else {
        return false;
    };
    let Ok(expected) = decode_hex_fixed::<32>(digest_hex) else {
        return false;
    };
    let actual = compute_passcode_digest(&salt, candidate_passcode.trim());
    ct_eq_hash(&actual, &expected)
}

fn compute_passcode_digest(salt: &[u8; PASSCODE_SALT_LEN], passcode: &str) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(PASSCODE_DOMAIN_PREFIX);
    hasher.update(salt);
    hasher.update(passcode.as_bytes());
    hasher.finalize().into()
}

// ---------------------------------------------------------------------------
// Strict Read-Only Filesystem Sandbox (Anti-Traversal + Symlink/Junction Guard)
// ---------------------------------------------------------------------------

/// Validates and normalizes an untrusted relative path received from a remote peer.
///
/// Rejects NUL bytes, drive prefixes / NTFS ADS (`:`), absolute or UNC prefixes (`/` or `\`),
/// parent traversal segments (`..`), and control / illegal characters (`< > " | ? *`).
pub fn sanitize_share_rel_path(
    raw: &str,
    allow_empty: bool,
) -> Result<(PathBuf, String), ShareErrorCode> {
    if raw.len() > MAX_SHARE_PATH_BYTES {
        return Err(ShareErrorCode::InvalidPath);
    }
    if raw.is_empty() {
        return if allow_empty {
            Ok((PathBuf::new(), String::new()))
        } else {
            Err(ShareErrorCode::InvalidPath)
        };
    }
    if raw.contains('\0') || raw.contains(':') || raw.starts_with('/') || raw.starts_with('\\') {
        return Err(ShareErrorCode::InvalidPath);
    }

    let mut rel_buf = PathBuf::new();
    let mut segments: Vec<&str> = Vec::new();

    for seg in raw.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ShareErrorCode::InvalidPath);
        }
        if seg
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(ShareErrorCode::InvalidPath);
        }
        rel_buf.push(seg);
        segments.push(seg);
    }

    if segments.is_empty() && !allow_empty {
        return Err(ShareErrorCode::InvalidPath);
    }

    Ok((rel_buf, segments.join("/")))
}

/// Resolves an untrusted relative path against `root` and enforces strict physical containment via
/// `std::fs::canonicalize()` (penetrating symlinks and Windows Directory Junctions).
///
/// Returns `(canon_root, canon_target, canonical_rel_path)`.
pub fn resolve_sandboxed_path(
    root: &Path,
    raw_rel_path: &str,
    allow_root: bool,
) -> Result<(PathBuf, PathBuf, String), ShareErrorCode> {
    let (rel_buf, canonical_rel) = sanitize_share_rel_path(raw_rel_path, allow_root)?;

    let canon_root = std::fs::canonicalize(root).map_err(|_| ShareErrorCode::NotFound)?;
    if !canon_root.is_dir() {
        return Err(ShareErrorCode::NotFound);
    }

    let candidate = if rel_buf.as_os_str().is_empty() {
        canon_root.clone()
    } else {
        canon_root.join(&rel_buf)
    };

    let canon_target = std::fs::canonicalize(&candidate).map_err(|_| ShareErrorCode::NotFound)?;

    if !canon_target.starts_with(&canon_root) {
        warn!(
            raw = %raw_rel_path,
            root = %canon_root.display(),
            resolved = %canon_target.display(),
            "blocked shared cabinet path escape attempt via symlink/junction"
        );
        return Err(ShareErrorCode::InvalidPath);
    }

    if !allow_root && canon_target == canon_root {
        return Err(ShareErrorCode::InvalidPath);
    }

    Ok((canon_root, canon_target, canonical_rel))
}

/// Lists direct children of a sandboxed directory inside `root`, hiding any symlink/junction entry
/// whose canonicalized physical target escapes `canon_root`.
pub fn list_sandboxed_dir_sync(
    root: &Path,
    raw_rel_path: &str,
) -> Result<(String, Vec<ShareEntry>, bool), ShareErrorCode> {
    let (canon_root, canon_target, canonical_rel) =
        resolve_sandboxed_path(root, raw_rel_path, true)?;

    if !canon_target.is_dir() {
        return Err(ShareErrorCode::NotADirectory);
    }

    let read_dir = std::fs::read_dir(&canon_target).map_err(|_| ShareErrorCode::InternalError)?;
    let mut entries = Vec::new();

    for item in read_dir.flatten() {
        let path = item.path();
        let Ok(canon_child) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !canon_child.starts_with(&canon_root) || canon_child == canon_root {
            // Never reveal symlinks/junctions pointing outside the shared root.
            continue;
        }
        let Ok(meta) = std::fs::metadata(&canon_child) else {
            continue;
        };
        let is_dir = meta.is_dir();
        let is_file = meta.is_file();
        if !is_dir && !is_file {
            continue;
        }
        let Some(name) = item.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
            continue;
        }
        let child_rel = if canonical_rel.is_empty() {
            name.clone()
        } else {
            format!("{canonical_rel}/{name}")
        };
        if child_rel.len() > MAX_SHARE_PATH_BYTES {
            continue;
        }
        entries.push(ShareEntry {
            name,
            rel_path: child_rel,
            is_dir,
            size: if is_file { meta.len() } else { 0 },
            modified_at_ms: metadata_mtime_ms(&meta),
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    let truncated = entries.len() > MAX_SHARE_LIST_ENTRIES;
    if truncated {
        entries.truncate(MAX_SHARE_LIST_ENTRIES);
    }

    Ok((canonical_rel, entries, truncated))
}

/// Recursively searches for files/folders matching `query` (case-insensitive substring) within
/// `base_rel_path` inside `root`, strictly blocking symlink/junction escapes and loops.
pub fn search_sandboxed_dir_sync(
    root: &Path,
    base_rel_path: &str,
    query: &str,
    limit: usize,
) -> Result<(Vec<ShareEntry>, bool), ShareErrorCode> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Err(ShareErrorCode::InvalidPath);
    }
    let effective_limit = limit.clamp(1, MAX_SHARE_SEARCH_RESULTS);

    let (canon_root, canon_start, base_rel) = resolve_sandboxed_path(root, base_rel_path, true)?;
    if !canon_start.is_dir() {
        return Err(ShareErrorCode::NotADirectory);
    }

    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    visited_dirs.insert(canon_start.clone());

    let mut stack: Vec<(PathBuf, String, usize)> = vec![(canon_start, base_rel, 0)];
    let mut results: Vec<ShareEntry> = Vec::new();
    let mut scanned = 0usize;
    let mut truncated = false;

    while let Some((dir_path, dir_rel, depth)) = stack.pop() {
        if depth > MAX_SEARCH_DEPTH {
            continue;
        }
        let Ok(read_dir) = std::fs::read_dir(&dir_path) else {
            continue;
        };
        let mut children: Vec<std::fs::DirEntry> = read_dir.flatten().collect();
        children.sort_by_key(|e| e.file_name());

        for item in children {
            scanned += 1;
            if scanned > MAX_SEARCH_SCAN_ENTRIES {
                truncated = true;
                break;
            }
            let path = item.path();
            let Ok(canon_child) = std::fs::canonicalize(&path) else {
                continue;
            };
            if !canon_child.starts_with(&canon_root) || canon_child == canon_root {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&canon_child) else {
                continue;
            };
            let is_dir = meta.is_dir();
            let is_file = meta.is_file();
            if !is_dir && !is_file {
                continue;
            }
            let Some(name) = item.file_name().to_str().map(ToString::to_string) else {
                continue;
            };
            if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
                continue;
            }
            let child_rel = if dir_rel.is_empty() {
                name.clone()
            } else {
                format!("{dir_rel}/{name}")
            };
            if child_rel.len() > MAX_SHARE_PATH_BYTES {
                continue;
            }

            if name.to_lowercase().contains(&needle) {
                if results.len() >= effective_limit {
                    truncated = true;
                    break;
                }
                results.push(ShareEntry {
                    name,
                    rel_path: child_rel.clone(),
                    is_dir,
                    size: if is_file { meta.len() } else { 0 },
                    modified_at_ms: metadata_mtime_ms(&meta),
                });
            }

            if is_dir && visited_dirs.insert(canon_child.clone()) {
                stack.push((canon_child, child_rel, depth + 1));
            }
        }
        if truncated {
            break;
        }
    }

    results.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()))
    });

    Ok((results, truncated))
}

/// Resolves a single readable regular file strictly inside `root`.
///
/// Returns `(canon_file_path, file_name, canonical_rel_path, file_size)`.
pub fn resolve_sandboxed_file_sync(
    root: &Path,
    raw_rel_path: &str,
) -> Result<(PathBuf, String, String, u64), ShareErrorCode> {
    let (canon_root, canon_target, canonical_rel) =
        resolve_sandboxed_path(root, raw_rel_path, false)?;

    let meta = std::fs::metadata(&canon_target).map_err(|_| ShareErrorCode::NotFound)?;
    if meta.is_dir() {
        return Err(ShareErrorCode::NotAFile);
    }
    if !meta.is_file() {
        return Err(ShareErrorCode::NotAFile);
    }
    // Redundant belt-and-suspenders verification.
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err(ShareErrorCode::InvalidPath);
    }
    let file_name = canon_target
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .ok_or(ShareErrorCode::InvalidPath)?
        .to_string();

    Ok((canon_target, file_name, canonical_rel, meta.len()))
}

/// Computes `(file_count, total_bytes, root_available)` for a local Shared Cabinet root directory,
/// safely ignoring symlinks/junctions that point outside the cabinet root.
pub fn scan_cabinet_stats_sync(root: &Path) -> (u64, u64, bool) {
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return (0, 0, false);
    };
    if !canon_root.is_dir() {
        return (0, 0, false);
    }

    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    visited_dirs.insert(canon_root.clone());
    let mut stack: Vec<(PathBuf, usize)> = vec![(canon_root.clone(), 0)];
    let mut file_count: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut scanned: usize = 0;

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_STATS_DEPTH || scanned >= MAX_STATS_SCAN_ENTRIES {
            break;
        }
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            scanned += 1;
            if scanned > MAX_STATS_SCAN_ENTRIES {
                break;
            }
            let Ok(canon_child) = std::fs::canonicalize(item.path()) else {
                continue;
            };
            if !canon_child.starts_with(&canon_root) || canon_child == canon_root {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&canon_child) else {
                continue;
            };
            if meta.is_file() {
                file_count = file_count.saturating_add(1);
                total_bytes = total_bytes.saturating_add(meta.len());
            } else if meta.is_dir() && visited_dirs.insert(canon_child.clone()) {
                stack.push((canon_child, depth + 1));
            }
        }
    }

    (file_count, total_bytes, true)
}

/// Validates and normalizes cabinet display name & root directory before saving to `limes.toml`.
pub fn validate_cabinet_input(
    input: &UpsertShareCabinetInput,
) -> Result<(String, PathBuf), CoreError> {
    let raw_path = input.root_path.as_path();
    if raw_path.as_os_str().is_empty() {
        return Err(CoreError::InvalidArgument(
            "请选择需要共享的本地文件夹".to_string(),
        ));
    }
    let canon_root = std::fs::canonicalize(raw_path).map_err(|_| {
        CoreError::InvalidArgument(format!(
            "所选文件夹不存在或无法访问：{}",
            raw_path.display()
        ))
    })?;
    if !canon_root.is_dir() {
        return Err(CoreError::InvalidArgument(
            "所选路径不是有效文件夹".to_string(),
        ));
    }
    // Strip Windows verbatim `\\?\` prefix for clean display & storage while keeping real path.
    let display_root = strip_windows_verbatim_prefix(&canon_root);

    let trimmed_name = input.name.trim();
    let final_name = if trimmed_name.is_empty() {
        display_root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("共享文件夹")
            .to_string()
    } else {
        trimmed_name.to_string()
    };

    if final_name.len() > MAX_SHARE_NAME_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "共享柜名称过长（上限 {MAX_SHARE_NAME_BYTES} 字节）"
        )));
    }

    Ok((final_name, display_root))
}

fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

/// Maps a [`ShareErrorCode`] into natural, non-technical Chinese copy for desktop/CLI users.
pub fn humanize_share_error(code: ShareErrorCode) -> String {
    match code {
        ShareErrorCode::NotFound => "共享目录或文件不存在，可能已被移除".to_string(),
        ShareErrorCode::Paused => "对方已暂停该共享柜".to_string(),
        ShareErrorCode::AccessDenied => "您当前不在该共享柜的可见范围内".to_string(),
        ShareErrorCode::AuthRequired => "该共享柜需要输入访问口令".to_string(),
        ShareErrorCode::InvalidPasscode => "访问口令不正确，请重新输入".to_string(),
        ShareErrorCode::RateLimited { retry_after_secs } => {
            format!("口令错误次数过多，请 {retry_after_secs} 秒后再试")
        }
        ShareErrorCode::InvalidPath => "无效的目录或文件路径".to_string(),
        ShareErrorCode::NotAFile => "所选项目不是可下载的文件".to_string(),
        ShareErrorCode::NotADirectory => "所选路径不是文件夹".to_string(),
        ShareErrorCode::InternalError => "读取对方共享目录时发生错误，请稍后重试".to_string(),
    }
}

fn metadata_mtime_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_else(now_unix_ms)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_fixed<const N: usize>(hex: &str) -> Result<[u8; N], ()> {
    if hex.len() != N * 2 || !hex.is_ascii() {
        return Err(());
    }
    let mut out = [0u8; N];
    for (idx, slot) in out.iter_mut().enumerate() {
        let byte = u8::from_str_radix(&hex[idx * 2..idx * 2 + 2], 16).map_err(|_| ())?;
        *slot = byte;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(prefix: &str) -> PathBuf {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = base.join(format!("{prefix}-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).expect("create test temp dir");
        dir
    }

    #[test]
    fn passcode_hash_verify_and_rate_limiter_enforce_lockout() {
        let hash = hash_share_passcode("Team#2026").expect("hash passcode");
        assert!(hash.starts_with("v1:"));
        assert!(!hash.contains("Team#2026"));
        assert!(verify_share_passcode("Team#2026", &hash));
        assert!(verify_share_passcode("  Team#2026  ", &hash));
        assert!(!verify_share_passcode("wrong", &hash));
        assert!(!verify_share_passcode("", &hash));

        let mut limiter = PasscodeRateLimiter::default();
        let uid = [7u8; 32];
        let sid = "share-01";
        let t0 = Instant::now();

        for i in 1..SHARE_PASSCODE_MAX_FAILURES {
            assert_eq!(limiter.check_locked(uid, sid, t0), None);
            assert_eq!(limiter.record_failure(uid, sid, t0), None, "attempt {i}");
        }
        let locked = limiter.record_failure(uid, sid, t0);
        assert!(locked.is_some());
        assert!(
            limiter
                .check_locked(uid, sid, t0 + Duration::from_secs(10))
                .is_some()
        );
        // After lockout window expires, caller is unblocked.
        assert_eq!(
            limiter.check_locked(
                uid,
                sid,
                t0 + SHARE_PASSCODE_LOCKOUT_DURATION + Duration::from_secs(1)
            ),
            None
        );
    }

    #[test]
    fn sandbox_rejects_traversal_drive_unc_ads_and_illegal_chars() {
        let root = test_temp_dir("limes-share-sandbox");
        std::fs::write(root.join("ok.txt"), b"hello").unwrap();

        for bad in [
            "../secret.txt",
            "..\\secret.txt",
            "sub/../../secret.txt",
            "..",
            "/etc/passwd",
            "\\Windows\\System32",
            "\\\\server\\share\\file.txt",
            "C:\\Windows\\win.ini",
            "C:evil.txt",
            "ok.txt:Zone.Identifier",
            "bad\0name.txt",
            "dir/bad*glob.txt",
            "dir/bad?.txt",
        ] {
            assert_eq!(
                resolve_sandboxed_path(&root, bad, false).unwrap_err(),
                ShareErrorCode::InvalidPath,
                "expected InvalidPath for {bad:?}"
            );
            assert_eq!(
                resolve_sandboxed_file_sync(&root, bad).unwrap_err(),
                ShareErrorCode::InvalidPath,
                "expected InvalidPath on file pull for {bad:?}"
            );
        }

        // Valid relative file resolves cleanly.
        let (canon, name, rel, size) = resolve_sandboxed_file_sync(&root, "ok.txt").unwrap();
        assert_eq!(name, "ok.txt");
        assert_eq!(rel, "ok.txt");
        assert_eq!(size, 5);
        assert!(canon.is_file());

        // Root directory cannot be pulled as a file.
        assert_eq!(
            resolve_sandboxed_file_sync(&root, "").unwrap_err(),
            ShareErrorCode::InvalidPath
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sandbox_blocks_junction_and_symlink_escape_outside_root() {
        let parent = test_temp_dir("limes-share-escape");
        let root = parent.join("cabinet");
        let outside = parent.join("secret_outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("public.txt"), b"public").unwrap();
        std::fs::write(outside.join("secret.txt"), b"TOP_SECRET").unwrap();

        let escape_link = root.join("escape_dir");
        let created_link = {
            #[cfg(target_os = "windows")]
            {
                // Directory Junction works on Windows without administrator privileges!
                std::process::Command::new("cmd")
                    .args([
                        "/C",
                        "mklink",
                        "/J",
                        &escape_link.to_string_lossy(),
                        &outside.to_string_lossy(),
                    ])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&outside, &escape_link).is_ok()
            }
        };

        assert!(
            created_link,
            "failed to create directory junction/symlink for escape test"
        );

        // Direct path resolution through junction MUST be blocked with InvalidPath!
        assert_eq!(
            resolve_sandboxed_path(&root, "escape_dir", true).unwrap_err(),
            ShareErrorCode::InvalidPath
        );
        assert_eq!(
            resolve_sandboxed_file_sync(&root, "escape_dir/secret.txt").unwrap_err(),
            ShareErrorCode::InvalidPath
        );

        // Directory listing MUST hide the escaping junction!
        let (_, entries, _) = list_sandboxed_dir_sync(&root, "").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "public.txt");

        // Recursive search MUST NOT discover `secret.txt` inside the escaping junction!
        let (found, _) = search_sandboxed_dir_sync(&root, "", "secret", 50).unwrap();
        assert!(found.is_empty());

        // Stats scan MUST NOT count files outside root!
        let (file_count, total_bytes, available) = scan_cabinet_stats_sync(&root);
        assert!(available);
        assert_eq!(file_count, 1);
        assert_eq!(total_bytes, 6);

        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn non_ascii_passcode_hash_and_replayed_share_offer_are_rejected() {
        let salt_utf8 = format!("{}aa", "测".repeat(10));
        assert_eq!(salt_utf8.len(), 32);
        let digest_utf8 = format!("{}a", "测".repeat(21));
        assert_eq!(digest_utf8.len(), 64);
        let malformed = format!("v1:{salt_utf8}:{digest_utf8}");
        assert!(!verify_share_passcode("Office#2026", &malformed));

        let mut mgr = ShareManagerState::default();
        let peer_did = [9u8; 32];
        mgr.register_requested_download(
            "tr_1".to_string(),
            peer_did,
            "share_1".to_string(),
            "report.pdf".to_string(),
        );

        let bad_msg_offer = FileOffer {
            transfer_id: "tr_1".to_string(),
            msg_id: "__limes_share__:other".to_string(),
            file_id: "f_1".to_string(),
            file_name: "report.pdf".to_string(),
            rel_path: String::new(),
            size: 10,
            blake3_file_hash: [1u8; 32],
            chunk_size: 1024,
            is_cas_media: false,
            mime_type: "application/pdf".to_string(),
        };
        assert!(matches!(
            mgr.decide_incoming_share_offer(peer_did, &bad_msg_offer),
            FileOfferDecision::Reject { .. }
        ));

        let valid_offer = FileOffer {
            msg_id: "__limes_share__:tr_1".to_string(),
            ..bad_msg_offer
        };
        assert!(matches!(
            mgr.decide_incoming_share_offer(peer_did, &valid_offer),
            FileOfferDecision::Accept { .. }
        ));
        // Second offer replaying the same transfer_id must be rejected (single-use).
        assert!(matches!(
            mgr.decide_incoming_share_offer(peer_did, &valid_offer),
            FileOfferDecision::Reject { .. }
        ));
    }
}
