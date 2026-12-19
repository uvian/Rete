//! V1.1-B LAN read-only Shared Cabinet (`临时共享柜`) control frames and validation rules.
//!
//! All frames are strictly read-only (metadata query, directory listing, filename search, and
//! Stream `0x02` pull initiation) and are appended at the end of [`crate::ControlFrame`],
//! gated by [`crate::CAP_SHARE_CABINET`] so legacy nodes remain 100% unaffected.

use serde::{Deserialize, Serialize};

use crate::{
    MAX_SHARE_ID_BYTES, MAX_SHARE_LIST_ENTRIES, MAX_SHARE_NAME_BYTES, MAX_SHARE_PASSCODE_BYTES,
    MAX_SHARE_PATH_BYTES, MAX_SHARE_QUERY_BYTES, MAX_SHARE_SEARCH_RESULTS, ProtoError,
};

/// Typed error code returned by a Shared Cabinet host for read-only operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShareErrorCode {
    NotFound,
    Paused,
    AccessDenied,
    AuthRequired,
    InvalidPasscode,
    RateLimited { retry_after_secs: u16 },
    InvalidPath,
    NotAFile,
    NotADirectory,
    InternalError,
}

/// Public summary of a single active, caller-visible Shared Cabinet advertised by a peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareCabinetSummary {
    pub share_id: String,
    pub name: String,
    pub requires_passcode: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub updated_at_ms: u64,
}

impl ShareCabinetSummary {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        if self.name.trim().is_empty() || self.name.len() > MAX_SHARE_NAME_BYTES {
            return Err(ProtoError::InvalidField {
                field: "name",
                reason: "must be non-empty and within MAX_SHARE_NAME_BYTES",
            });
        }
        Ok(())
    }
}

/// Single file or directory item inside a Shared Cabinet listing or search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareEntry {
    pub name: String,
    /// Canonical `/`-separated relative path from the cabinet root (no leading slash, no `..`).
    pub rel_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at_ms: u64,
}

impl ShareEntry {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.name.is_empty() || self.name.len() > 255 {
            return Err(ProtoError::InvalidField {
                field: "name",
                reason: "must be 1..=255 bytes",
            });
        }
        if self.name.contains('/') || self.name.contains('\\') || self.name.contains('\0') {
            return Err(ProtoError::InvalidField {
                field: "name",
                reason: "must not contain path separators or NUL",
            });
        }
        validate_share_rel_path(&self.rel_path, false)?;
        Ok(())
    }
}

/// Requests the list of active Shared Cabinets visible to the authenticated caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareMetaRequest {
    /// Optional specific cabinet ID filter (`None` returns all visible active cabinets).
    pub share_id: Option<String>,
}

impl ShareMetaRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if let Some(id) = &self.share_id {
            validate_share_id(id)?;
        }
        Ok(())
    }
}

/// Response (or proactive push) carrying all active Shared Cabinets visible to the recipient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareMetaResponse {
    pub cabinets: Vec<ShareCabinetSummary>,
}

impl ShareMetaResponse {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.cabinets.len() > crate::MAX_SHARE_CABINETS_PER_NODE {
            return Err(ProtoError::FieldTooLong {
                field: "cabinets",
                actual: self.cabinets.len(),
                max: crate::MAX_SHARE_CABINETS_PER_NODE,
            });
        }
        for cab in &self.cabinets {
            cab.validate()?;
        }
        Ok(())
    }
}

/// Requests a read-only directory listing inside a Shared Cabinet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareListRequest {
    pub share_id: String,
    /// Relative directory path (`""` for cabinet root).
    pub rel_path: String,
    pub passcode: Option<String>,
}

impl ShareListRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        validate_share_rel_path(&self.rel_path, true)?;
        validate_optional_passcode(self.passcode.as_deref())?;
        Ok(())
    }
}

/// Response carrying directory entries for a [`ShareListRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareListResponse {
    pub share_id: String,
    pub rel_path: String,
    pub entries: Vec<ShareEntry>,
    pub truncated: bool,
    pub error: Option<ShareErrorCode>,
}

impl ShareListResponse {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        validate_share_rel_path(&self.rel_path, true)?;
        if self.entries.len() > MAX_SHARE_LIST_ENTRIES {
            return Err(ProtoError::FieldTooLong {
                field: "entries",
                actual: self.entries.len(),
                max: MAX_SHARE_LIST_ENTRIES,
            });
        }
        for entry in &self.entries {
            entry.validate()?;
        }
        Ok(())
    }
}

/// Requests a read-only recursive filename keyword search inside a Shared Cabinet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareSearchRequest {
    pub share_id: String,
    pub query: String,
    /// Optional relative directory subtree to search within (`""` searches entire cabinet).
    pub base_rel_path: String,
    pub passcode: Option<String>,
    pub limit: u32,
}

impl ShareSearchRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        if self.query.trim().is_empty() || self.query.len() > MAX_SHARE_QUERY_BYTES {
            return Err(ProtoError::InvalidField {
                field: "query",
                reason: "must be non-empty and within MAX_SHARE_QUERY_BYTES",
            });
        }
        validate_share_rel_path(&self.base_rel_path, true)?;
        validate_optional_passcode(self.passcode.as_deref())?;
        Ok(())
    }
}

/// Response carrying matched files/folders for a [`ShareSearchRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareSearchResponse {
    pub share_id: String,
    pub query: String,
    pub entries: Vec<ShareEntry>,
    pub truncated: bool,
    pub error: Option<ShareErrorCode>,
}

impl ShareSearchResponse {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        if self.query.len() > MAX_SHARE_QUERY_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "query",
                actual: self.query.len(),
                max: MAX_SHARE_QUERY_BYTES,
            });
        }
        if self.entries.len() > MAX_SHARE_SEARCH_RESULTS {
            return Err(ProtoError::FieldTooLong {
                field: "entries",
                actual: self.entries.len(),
                max: MAX_SHARE_SEARCH_RESULTS,
            });
        }
        for entry in &self.entries {
            entry.validate()?;
        }
        Ok(())
    }
}

/// Requests the host to stream a specific read-only file from a Shared Cabinet back over QUIC
/// Stream `0x02` (automatically reusing chunked `.part` resume, 512 MiB disk guard, BLAKE3
/// integrity verification, and Stream `0x03` dual-NIC E2EE relay).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePullRequest {
    pub share_id: String,
    pub rel_path: String,
    pub transfer_id: String,
    pub passcode: Option<String>,
}

impl SharePullRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        validate_share_rel_path(&self.rel_path, false)?;
        if self.transfer_id.is_empty() || self.transfer_id.len() > 64 {
            return Err(ProtoError::InvalidField {
                field: "transfer_id",
                reason: "must be 1..=64 bytes",
            });
        }
        validate_optional_passcode(self.passcode.as_deref())?;
        Ok(())
    }
}

/// Immediate 1-RTT response confirming whether the host accepted the pull and started streaming
/// over Stream `0x02`, or rejected it with a typed [`ShareErrorCode`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePullResponse {
    pub share_id: String,
    pub rel_path: String,
    pub transfer_id: String,
    pub accepted: bool,
    pub file_name: String,
    pub file_size: u64,
    pub error: Option<ShareErrorCode>,
}

impl SharePullResponse {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_share_id(&self.share_id)?;
        if self.transfer_id.is_empty() || self.transfer_id.len() > 64 {
            return Err(ProtoError::InvalidField {
                field: "transfer_id",
                reason: "must be 1..=64 bytes",
            });
        }
        if self.accepted && self.file_name.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "file_name",
                reason: "must be non-empty when pull is accepted",
            });
        }
        Ok(())
    }
}

fn validate_share_id(share_id: &str) -> Result<(), ProtoError> {
    if share_id.is_empty() || share_id.len() > MAX_SHARE_ID_BYTES {
        return Err(ProtoError::InvalidField {
            field: "share_id",
            reason: "must be 1..=MAX_SHARE_ID_BYTES",
        });
    }
    if share_id.contains('/') || share_id.contains('\\') || share_id.contains('\0') {
        return Err(ProtoError::InvalidField {
            field: "share_id",
            reason: "contains forbidden characters",
        });
    }
    Ok(())
}

fn validate_optional_passcode(passcode: Option<&str>) -> Result<(), ProtoError> {
    if let Some(code) = passcode
        && code.len() > MAX_SHARE_PASSCODE_BYTES
    {
        return Err(ProtoError::FieldTooLong {
            field: "passcode",
            actual: code.len(),
            max: MAX_SHARE_PASSCODE_BYTES,
        });
    }
    Ok(())
}

/// Wire-level sanity validation for relative paths in Shared Cabinet frames.
///
/// The host MUST additionally sanitize and `canonicalize()` every resolved path against the
/// canonicalized cabinet root to defeat symlinks and Windows Junctions.
pub fn validate_share_rel_path(rel_path: &str, allow_empty: bool) -> Result<(), ProtoError> {
    if rel_path.is_empty() {
        return if allow_empty {
            Ok(())
        } else {
            Err(ProtoError::InvalidField {
                field: "rel_path",
                reason: "must not be empty",
            })
        };
    }
    if rel_path.len() > MAX_SHARE_PATH_BYTES {
        return Err(ProtoError::FieldTooLong {
            field: "rel_path",
            actual: rel_path.len(),
            max: MAX_SHARE_PATH_BYTES,
        });
    }
    if rel_path.contains('\0')
        || rel_path.contains(':')
        || rel_path.starts_with('/')
        || rel_path.starts_with('\\')
    {
        return Err(ProtoError::InvalidField {
            field: "rel_path",
            reason: "must be a relative path without drive prefix, colon, or NUL",
        });
    }
    for seg in rel_path.split(['/', '\\']) {
        if seg == ".." {
            return Err(ProtoError::InvalidField {
                field: "rel_path",
                reason: "parent directory traversal '..' is forbidden",
            });
        }
        if seg
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(ProtoError::InvalidField {
                field: "rel_path",
                reason: "contains forbidden path characters",
            });
        }
    }
    Ok(())
}
