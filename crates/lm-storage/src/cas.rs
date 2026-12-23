//! Content-Addressed Storage (CAS) for small media with BLAKE3 deduplication and LRU eviction.
//!
//! Layout (`docs/03-storage-and-schema.md` Section 1 & 2.1):
//! `<DataDir>/cas/<hash[0..2]>/<hash>.bin`
//! Metadata is tracked in SQLite `cas_objects` (never relying on NTFS `atime`).

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::StorageError;
use crate::db::DbHandle;
use crate::models::CasObjectRecord;
use crate::repo;

const MS_PER_DAY: i64 = 86_400_000;

/// Summary returned by CAS LRU eviction or unpinned cleanup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasEvictionReport {
    pub removed_count: usize,
    pub freed_bytes: u64,
}

/// Validates that `hash` is a canonical 64-character lowercase hexadecimal BLAKE3 digest.
pub fn validate_blake3_hex(hash: &str) -> Result<(), StorageError> {
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(StorageError::InvalidHash(hash.to_string()));
    }
    Ok(())
}

/// Returns the on-disk CAS path `<cas_root>/<h[0..2]>/<h>.bin` after validating `hash`.
pub fn cas_object_path(cas_root: &Path, hash: &str) -> Result<PathBuf, StorageError> {
    validate_blake3_hex(hash)?;
    let bucket = &hash[0..2];
    Ok(cas_root.join(bucket).join(format!("{hash}.bin")))
}

/// Atomically writes `data` into `<cas_root>/<h[0..2]>/<h>.bin` if not already present on disk.
pub fn write_cas_blob_if_missing(
    cas_root: &Path,
    hash: &str,
    data: &[u8],
) -> Result<(PathBuf, bool), StorageError> {
    let target = cas_object_path(cas_root, hash)?;
    if target.is_file() {
        return Ok((target, false));
    }

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let tmp_name = format!("{hash}.{}.tmp", ulid::Ulid::new());
    let tmp_path = target.with_file_name(tmp_name);

    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
    }

    match std::fs::rename(&tmp_path, &target) {
        Ok(()) => Ok((target, true)),
        Err(err) => {
            let _ = std::fs::remove_file(&tmp_path);
            if target.is_file() {
                // Another writer raced and materialized the identical content-addressed file.
                Ok((target, false))
            } else {
                Err(StorageError::Io(err))
            }
        }
    }
}

/// Stores small media bytes into CAS with automatic BLAKE3 deduplication and SQLite metadata tracking.
pub fn put_cas_object_sync(
    db: &DbHandle,
    cas_root: &Path,
    data: &[u8],
    mime_type: &str,
    is_pinned: bool,
    now_ms: i64,
) -> Result<(CasObjectRecord, PathBuf), StorageError> {
    let hash = blake3::hash(data).to_hex().to_string();
    let (path, _written) = write_cas_blob_if_missing(cas_root, &hash, data)?;

    let record = CasObjectRecord {
        hash: hash.clone(),
        size_bytes: data.len() as u64,
        mime_type: if mime_type.is_empty() {
            "application/octet-stream".to_string()
        } else {
            mime_type.to_string()
        },
        is_pinned,
        last_accessed_at: now_ms,
        created_at: now_ms,
    };

    db.with_writer(|conn| {
        repo::upsert_cas_object(conn, &record)?;
        Ok(())
    })?;

    let saved = db.with_reader(|conn| repo::get_cas_object_meta(conn, &hash))?;
    Ok((saved.unwrap_or(record), path))
}

/// Reads a CAS object by its BLAKE3 hex hash and refreshes `last_accessed_at` for LRU accuracy.
pub fn get_cas_object_sync(
    db: &DbHandle,
    cas_root: &Path,
    hash: &str,
    now_ms: i64,
) -> Result<Option<(PathBuf, Vec<u8>)>, StorageError> {
    let path = cas_object_path(cas_root, hash)?;
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path)?;
    db.with_writer(|conn| {
        let _ = repo::touch_cas_object(conn, hash, now_ms)?;
        Ok(())
    })?;
    Ok(Some((path, bytes)))
}

/// Lists unpinned CAS objects eligible for LRU eviction or manual cache cleanup, excluding any
/// object still referenced by `custom_stickers` or a pinned `clipboard_history` image entry.
fn list_evictable_unpinned_cas(
    conn: &rusqlite::Connection,
) -> Result<Vec<CasObjectRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT hash, size_bytes, mime_type, is_pinned, last_accessed_at, created_at
         FROM cas_objects
         WHERE is_pinned = 0
           AND NOT EXISTS (
               SELECT 1 FROM custom_stickers cs WHERE cs.cas_hash = cas_objects.hash
           )
           AND NOT EXISTS (
               SELECT 1 FROM clipboard_history ch
               WHERE ch.is_pinned = 1 AND ch.cas_hash = cas_objects.hash
           )
         ORDER BY last_accessed_at ASC, hash ASC",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let size_raw: i64 = row.get(1)?;
        out.push(CasObjectRecord {
            hash: row.get(0)?,
            size_bytes: u64::try_from(size_raw).unwrap_or(0),
            mime_type: row.get(2)?,
            is_pinned: row.get::<_, i64>(3)? != 0,
            last_accessed_at: row.get(4)?,
            created_at: row.get(5)?,
        });
    }
    Ok(out)
}

/// Evicts unpinned CAS objects exceeding `retention_days` or pushing total cache over `max_bytes`
/// in strict LRU (`last_accessed_at ASC`) order. Pinned objects, custom stickers, and pinned
/// clipboard images are never removed.
pub fn evict_cas_lru_sync(
    db: &DbHandle,
    cas_root: &Path,
    max_bytes: u64,
    retention_days: u32,
    now_ms: i64,
) -> Result<CasEvictionReport, StorageError> {
    let cutoff_ms = now_ms.saturating_sub(i64::from(retention_days).saturating_mul(MS_PER_DAY));

    let (mut total_bytes, candidates) = db.with_reader(|conn| {
        let total = repo::total_cas_bytes(conn)?;
        let list = list_evictable_unpinned_cas(conn)?;
        Ok((total, list))
    })?;

    let mut to_remove: Vec<CasObjectRecord> = Vec::new();
    for obj in candidates {
        let expired = retention_days > 0 && obj.last_accessed_at < cutoff_ms;
        let over_budget = total_bytes > max_bytes;
        if expired || over_budget {
            total_bytes = total_bytes.saturating_sub(obj.size_bytes);
            to_remove.push(obj);
        }
    }

    remove_cas_records_sync(db, cas_root, &to_remove)
}

/// Deletes every evictable unpinned CAS object immediately (used by Storage Cleanup UI),
/// skipping custom stickers and pinned clipboard images.
pub fn clear_unpinned_cas_sync(
    db: &DbHandle,
    cas_root: &Path,
) -> Result<CasEvictionReport, StorageError> {
    let candidates = db.with_reader(list_evictable_unpinned_cas)?;
    remove_cas_records_sync(db, cas_root, &candidates)
}

fn remove_cas_records_sync(
    db: &DbHandle,
    cas_root: &Path,
    records: &[CasObjectRecord],
) -> Result<CasEvictionReport, StorageError> {
    if records.is_empty() {
        return Ok(CasEvictionReport::default());
    }

    let mut report = CasEvictionReport::default();
    db.with_writer(|conn| {
        let tx = conn.transaction()?;
        for obj in records {
            if let Ok(path) = cas_object_path(cas_root, &obj.hash) {
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(StorageError::Io(err)),
                }
            }
            tx.execute(
                "DELETE FROM cas_objects WHERE hash = ?1",
                rusqlite::params![obj.hash],
            )?;
            report.removed_count += 1;
            report.freed_bytes = report.freed_bytes.saturating_add(obj.size_bytes);
        }
        tx.commit()?;
        Ok(())
    })?;

    Ok(report)
}
