//! Encrypted `.limes-backup` export, full restore, idempotent cross-DB merge,
//! and human-readable Markdown / PlainText conversation archive export.
//!
//! Strictly implements `docs/03-storage-and-schema.md` Section 5.3:
//! - Online consistent SQLite snapshot via `VACUUM INTO`.
//! - Bundles `cas/` media objects and optional `identity.key` (mandatory passphrase encryption when included).
//! - Encrypted with `lm_crypto::encrypt_backup_blob` (`Argon2id + HKDF-SHA256 + ChaCha20-Poly1305`).
//! - Idempotent cross-database merge via `INSERT OR IGNORE` on ULID `msg_id`, merging peers/devices/
//!   conversations/groups/messages/transfers/cas/drafts/read_receipts + automatic `messages_fts` rebuild.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::StorageError;
use crate::calendar::format_timestamp_local;
use crate::cas::{cas_object_path, validate_blake3_hex, write_cas_blob_if_missing};
use crate::config::{DataDirLayout, atomic_write_bytes};
use crate::db::DbHandle;
use crate::migrations::now_unix_ms;
use crate::models::MessageType;
use crate::repo;

/// Inner backup payload magic (`LMBP` = Limes Backup Payload).
const PAYLOAD_MAGIC: [u8; 4] = *b"LMBP";
/// Unencrypted backup outer wrapper magic (`LMBU` = Limes Backup Unencrypted).
const UNENCRYPTED_MAGIC: [u8; 4] = *b"LMBU";
const PAYLOAD_VERSION: u32 = 1;

/// Options controlling `.limes-backup` creation.
#[derive(Debug, Clone)]
pub struct BackupExportOptions {
    /// Include `<DataDir>/identity.key` for full device migration.
    /// When `true`, `passphrase` MUST be `Some(non_empty)`.
    pub include_identity_key: bool,
    /// Optional passphrase to encrypt the `.limes-backup` container via Argon2id + ChaCha20-Poly1305.
    /// Mandatory when `include_identity_key == true`.
    pub passphrase: Option<String>,
}

/// Summary returned after exporting a `.limes-backup` container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupExportReport {
    pub output_path: PathBuf,
    pub db_bytes: usize,
    pub cas_file_count: usize,
    pub included_identity_key: bool,
    pub encrypted: bool,
    pub total_backup_bytes: usize,
}

/// Summary returned after restoring or merging a `.limes-backup` container.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupMergeReport {
    pub merged_peers: usize,
    pub merged_devices: usize,
    pub merged_conversations: usize,
    pub merged_groups: usize,
    pub merged_messages: usize,
    pub merged_file_transfers: usize,
    pub merged_cas_objects: usize,
    pub merged_read_receipts: usize,
    pub rebuilt_fts_entries: usize,
    pub restored_identity_key: bool,
}

/// Output format for human-readable conversation archive export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadableExportFormat {
    Markdown,
    PlainText,
}

struct BackupPayload {
    created_at_ms: i64,
    db_snapshot: Vec<u8>,
    identity_key: Option<Vec<u8>>,
    cas_entries: Vec<(String, Vec<u8>)>,
}

fn encode_payload(payload: &BackupPayload) -> Result<Vec<u8>, StorageError> {
    let mut out = Vec::new();
    out.extend_from_slice(&PAYLOAD_MAGIC);
    out.extend_from_slice(&PAYLOAD_VERSION.to_le_bytes());
    out.extend_from_slice(&payload.created_at_ms.to_le_bytes());

    let db_len = u64::try_from(payload.db_snapshot.len())
        .map_err(|_| StorageError::BackupFormat("db snapshot too large"))?;
    out.extend_from_slice(&db_len.to_le_bytes());
    out.extend_from_slice(&payload.db_snapshot);

    match &payload.identity_key {
        Some(key_bytes) => {
            out.push(1);
            let klen = u64::try_from(key_bytes.len())
                .map_err(|_| StorageError::BackupFormat("identity key too large"))?;
            out.extend_from_slice(&klen.to_le_bytes());
            out.extend_from_slice(key_bytes);
        }
        None => out.push(0),
    }

    let cas_count = u32::try_from(payload.cas_entries.len())
        .map_err(|_| StorageError::BackupFormat("too many cas entries"))?;
    out.extend_from_slice(&cas_count.to_le_bytes());

    for (hash, data) in &payload.cas_entries {
        validate_blake3_hex(hash)?;
        let hash_bytes = hash.as_bytes();
        let hlen = u16::try_from(hash_bytes.len())
            .map_err(|_| StorageError::BackupFormat("hash length overflow"))?;
        let dlen = u64::try_from(data.len())
            .map_err(|_| StorageError::BackupFormat("cas object too large"))?;
        out.extend_from_slice(&hlen.to_le_bytes());
        out.extend_from_slice(hash_bytes);
        out.extend_from_slice(&dlen.to_le_bytes());
        out.extend_from_slice(data);
    }

    Ok(out)
}

fn read_exact_slice<'a>(
    buf: &'a [u8],
    pos: &mut usize,
    len: usize,
) -> Result<&'a [u8], StorageError> {
    let end = pos
        .checked_add(len)
        .ok_or(StorageError::BackupFormat("offset overflow"))?;
    if end > buf.len() {
        return Err(StorageError::BackupFormat(
            "unexpected EOF in backup payload",
        ));
    }
    let slice = &buf[*pos..end];
    *pos = end;
    Ok(slice)
}

fn read_u16_le(buf: &[u8], pos: &mut usize) -> Result<u16, StorageError> {
    let b = read_exact_slice(buf, pos, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(buf: &[u8], pos: &mut usize) -> Result<u32, StorageError> {
    let b = read_exact_slice(buf, pos, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64_le(buf: &[u8], pos: &mut usize) -> Result<u64, StorageError> {
    let b = read_exact_slice(buf, pos, 8)?;
    Ok(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

fn read_i64_le(buf: &[u8], pos: &mut usize) -> Result<i64, StorageError> {
    let b = read_exact_slice(buf, pos, 8)?;
    Ok(i64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

fn decode_payload(buf: &[u8]) -> Result<BackupPayload, StorageError> {
    let mut pos = 0usize;
    let magic = read_exact_slice(buf, &mut pos, 4)?;
    if magic != PAYLOAD_MAGIC {
        return Err(StorageError::BackupFormat("invalid inner payload magic"));
    }
    let version = read_u32_le(buf, &mut pos)?;
    if version != PAYLOAD_VERSION {
        return Err(StorageError::BackupFormat(
            "unsupported backup payload version",
        ));
    }
    let created_at_ms = read_i64_le(buf, &mut pos)?;

    let db_len = usize::try_from(read_u64_le(buf, &mut pos)?)
        .map_err(|_| StorageError::BackupFormat("db length exceeds usize"))?;
    let db_snapshot = read_exact_slice(buf, &mut pos, db_len)?.to_vec();

    let has_identity = read_exact_slice(buf, &mut pos, 1)?[0];
    let identity_key = match has_identity {
        0 => None,
        1 => {
            let klen = usize::try_from(read_u64_le(buf, &mut pos)?)
                .map_err(|_| StorageError::BackupFormat("identity key length exceeds usize"))?;
            Some(read_exact_slice(buf, &mut pos, klen)?.to_vec())
        }
        _ => return Err(StorageError::BackupFormat("invalid identity flag byte")),
    };

    let cas_count = read_u32_le(buf, &mut pos)? as usize;
    let mut cas_entries = Vec::with_capacity(cas_count.min(4096));
    for _ in 0..cas_count {
        let hlen = read_u16_le(buf, &mut pos)? as usize;
        let hash_bytes = read_exact_slice(buf, &mut pos, hlen)?;
        let hash = std::str::from_utf8(hash_bytes)
            .map_err(|_| StorageError::BackupFormat("non-UTF8 cas hash"))?
            .to_string();
        validate_blake3_hex(&hash)?;

        let dlen = usize::try_from(read_u64_le(buf, &mut pos)?)
            .map_err(|_| StorageError::BackupFormat("cas object length exceeds usize"))?;
        let data = read_exact_slice(buf, &mut pos, dlen)?.to_vec();
        cas_entries.push((hash, data));
    }

    if pos != buf.len() {
        return Err(StorageError::BackupFormat(
            "trailing bytes in backup payload",
        ));
    }

    Ok(BackupPayload {
        created_at_ms,
        db_snapshot,
        identity_key,
        cas_entries,
    })
}

fn unpack_backup_file(
    backup_path: &Path,
    passphrase: Option<&str>,
) -> Result<BackupPayload, StorageError> {
    let raw = std::fs::read(backup_path)?;
    if raw.len() < 4 {
        return Err(StorageError::BackupFormat("backup file truncated"));
    }
    let inner = if raw[0..4] == lm_crypto::BACKUP_MAGIC {
        let pass = passphrase.ok_or(StorageError::InvalidArgument(
            "passphrase is required to decrypt encrypted .limes-backup",
        ))?;
        lm_crypto::decrypt_backup_blob(pass, &raw)?
    } else if raw[0..4] == UNENCRYPTED_MAGIC {
        raw[4..].to_vec()
    } else {
        return Err(StorageError::BackupFormat(
            "unrecognized .limes-backup header",
        ));
    };

    decode_payload(&inner)
}

fn collect_cas_entries(cas_dir: &Path) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
    let mut entries = Vec::new();
    if !cas_dir.is_dir() {
        return Ok(entries);
    }

    for bucket_entry in std::fs::read_dir(cas_dir)? {
        let bucket_entry = bucket_entry?;
        if !bucket_entry.file_type()?.is_dir() {
            continue;
        }
        for file_entry in std::fs::read_dir(bucket_entry.path())? {
            let file_entry = file_entry?;
            if !file_entry.file_type()?.is_file() {
                continue;
            }
            let path = file_entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("bin") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if validate_blake3_hex(stem).is_err() {
                continue;
            }
            let data = std::fs::read(&path)?;
            entries.push((stem.to_string(), data));
        }
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

fn is_safe_burn_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
        && !name.contains("..")
}

/// Scrubs all `limes_burn` rows inside a temporary SQLite backup snapshot so unburned plaintext
/// and `burn_media` filenames are never exported into `.limes-backup`.
fn sanitize_burn_messages_in_snapshot(snapshot_path: &Path) -> Result<(), StorageError> {
    let mut conn = rusqlite::Connection::open(snapshot_path)?;
    conn.execute_batch("PRAGMA secure_delete = ON;")?;
    let tx = conn.transaction()?;
    let mut updates: Vec<(String, String)> = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT msg_id, extra_json FROM messages WHERE extra_json LIKE '%\"limes_burn\"%'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let msg_id: String = row.get(0)?;
            let raw_extra: String = row.get(1)?;
            if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw_extra)
                && let Some(burn_obj) = val
                    .get_mut("limes_burn")
                    .and_then(serde_json::Value::as_object_mut)
            {
                burn_obj.insert("burned".to_string(), serde_json::Value::Bool(true));
                burn_obj.remove("media_file");
                burn_obj.remove("media_mime");
                burn_obj.remove("media_size");
                if let Ok(sanitized_json) = serde_json::to_string(&val) {
                    updates.push((msg_id, sanitized_json));
                }
            }
        }
    }
    let had_updates = !updates.is_empty();
    for (msg_id, sanitized_json) in updates {
        tx.execute(
            "UPDATE messages SET content = '', extra_json = ?2 WHERE msg_id = ?1",
            params![msg_id, sanitized_json],
        )?;
        tx.execute(
            "DELETE FROM messages_fts WHERE msg_id = ?1",
            params![msg_id],
        )?;
        tx.execute(
            "DELETE FROM delivery_outbox WHERE msg_id = ?1",
            params![msg_id],
        )?;
    }
    tx.commit()?;
    if had_updates {
        conn.execute_batch("VACUUM;")?;
    }
    drop(conn);
    Ok(())
}

/// Exports a consistent `.limes-backup` snapshot using SQLite `VACUUM INTO`, CAS media objects,
/// and optional `identity.key` (which strictly requires passphrase encryption).
pub fn export_backup_sync(
    layout: &DataDirLayout,
    db: &DbHandle,
    output_path: &Path,
    options: &BackupExportOptions,
) -> Result<BackupExportReport, StorageError> {
    if options.include_identity_key {
        let valid_pass = options.passphrase.as_deref().is_some_and(|p| !p.is_empty());
        if !valid_pass {
            return Err(StorageError::InvalidArgument(
                "passphrase is required when include_identity_key is true",
            ));
        }
    }

    let tmp_snap = layout
        .root()
        .join(format!("limes_snapshot_{}.db.tmp", ulid::Ulid::new()));
    db.vacuum_into(&tmp_snap)?;
    if let Err(err) = sanitize_burn_messages_in_snapshot(&tmp_snap) {
        let _ = std::fs::remove_file(&tmp_snap);
        return Err(err);
    }
    let db_snapshot = std::fs::read(&tmp_snap);
    let _ = std::fs::remove_file(&tmp_snap);
    let db_snapshot = db_snapshot?;

    let cas_entries = collect_cas_entries(&layout.cas_dir())?;
    let identity_key = if options.include_identity_key {
        let key_path = layout.identity_key_path();
        if !key_path.is_file() {
            return Err(StorageError::NotFound("identity.key"));
        }
        Some(std::fs::read(key_path)?)
    } else {
        None
    };

    let payload = BackupPayload {
        created_at_ms: now_unix_ms(),
        db_snapshot,
        identity_key,
        cas_entries,
    };

    let db_bytes = payload.db_snapshot.len();
    let cas_file_count = payload.cas_entries.len();
    let included_identity_key = payload.identity_key.is_some();
    let encoded = encode_payload(&payload)?;

    let (container, encrypted) = match options.passphrase.as_deref() {
        Some(pass) if !pass.is_empty() => (lm_crypto::encrypt_backup_blob(pass, &encoded)?, true),
        _ => {
            let mut plain = Vec::with_capacity(UNENCRYPTED_MAGIC.len() + encoded.len());
            plain.extend_from_slice(&UNENCRYPTED_MAGIC);
            plain.extend_from_slice(&encoded);
            (plain, false)
        }
    };

    atomic_write_bytes(output_path, &container)?;

    Ok(BackupExportReport {
        output_path: output_path.to_path_buf(),
        db_bytes,
        cas_file_count,
        included_identity_key,
        encrypted,
        total_backup_bytes: container.len(),
    })
}

/// Restores a `.limes-backup` container into a fresh/target `<DataDir>` (full machine migration).
pub fn restore_backup_full_sync(
    target_layout: &DataDirLayout,
    backup_path: &Path,
    passphrase: Option<&str>,
) -> Result<BackupMergeReport, StorageError> {
    let payload = unpack_backup_file(backup_path, passphrase)?;
    // Validate SQLite header and every CAS object digest BEFORE modifying target directory files.
    const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
    if payload.db_snapshot.len() < SQLITE_HEADER.len()
        || !payload.db_snapshot.starts_with(SQLITE_HEADER)
    {
        return Err(StorageError::BackupFormat(
            "invalid SQLite database snapshot header",
        ));
    }
    for (hash, data) in &payload.cas_entries {
        let actual_hash = blake3::hash(data).to_hex().to_string();
        if actual_hash != *hash {
            return Err(StorageError::BackupFormat("cas object digest mismatch"));
        }
    }

    target_layout.ensure_dirs()?;

    // Write database snapshot atomically, clearing stale WAL/SHM companions if any.
    let db_path = target_layout.db_path();
    let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
    let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
    atomic_write_bytes(&db_path, &payload.db_snapshot)?;

    // Restore CAS objects (already digest-verified above).
    let mut restored_cas = 0usize;
    for (hash, data) in &payload.cas_entries {
        let (_, written) = write_cas_blob_if_missing(&target_layout.cas_dir(), hash, data)?;
        if written {
            restored_cas += 1;
        }
    }

    // Restore identity.key if present.
    let restored_identity_key = if let Some(key_bytes) = &payload.identity_key {
        atomic_write_bytes(&target_layout.identity_key_path(), key_bytes)?;
        true
    } else {
        false
    };

    // Open restored DB, ensure migrations + rebuild FTS5 for guaranteed consistency.
    let db = DbHandle::open(&db_path, 2)?;
    let rebuilt_fts_entries = db.with_writer(|conn| {
        let count = repo::rebuild_fts_index(conn)?;
        let tx = conn.transaction()?;
        let _ = repo::rebuild_clipboard_fts_in_tx(&tx)?;
        tx.commit()?;
        Ok(count)
    })?;

    let (peers, devices, convs, groups, msgs, fts_count, receipts) = db.with_reader(|conn| {
        let count = |table: &str| -> Result<usize, StorageError> {
            let n: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
            Ok(usize::try_from(n).unwrap_or(0))
        };
        Ok((
            count("peers")?,
            count("devices")?,
            count("conversations")?,
            count("groups")?,
            count("messages")?,
            count("file_transfers")?,
            count("message_read_receipts")?,
        ))
    })?;

    Ok(BackupMergeReport {
        merged_peers: peers,
        merged_devices: devices,
        merged_conversations: convs,
        merged_groups: groups,
        merged_messages: msgs,
        merged_file_transfers: fts_count,
        merged_cas_objects: restored_cas,
        merged_read_receipts: receipts,
        rebuilt_fts_entries,
        restored_identity_key,
    })
}

/// Idempotently merges a `.limes-backup` container into an existing live `<DataDir>` database.
///
/// Uses `INSERT OR IGNORE` keyed on primary keys (including ULID `msg_id`), copies missing CAS
/// media blobs, updates conversation `last_msg_*`, and automatically rebuilds `messages_fts`.
pub fn merge_backup_sync(
    layout: &DataDirLayout,
    db: &DbHandle,
    backup_path: &Path,
    passphrase: Option<&str>,
) -> Result<BackupMergeReport, StorageError> {
    let payload = unpack_backup_file(backup_path, passphrase)?;
    layout.ensure_dirs()?;

    // 1. Verify and copy missing CAS blobs first.
    let mut merged_cas_files = 0usize;
    for (hash, data) in &payload.cas_entries {
        let actual_hash = blake3::hash(data).to_hex().to_string();
        if actual_hash != *hash {
            return Err(StorageError::BackupFormat("cas object digest mismatch"));
        }
        let target_cas = cas_object_path(&layout.cas_dir(), hash)?;
        if !target_cas.is_file() {
            let (_, written) = write_cas_blob_if_missing(&layout.cas_dir(), hash, data)?;
            if written {
                merged_cas_files += 1;
            }
        }
    }

    // 2. Materialize snapshot DB into a temporary file so SQLite can ATTACH it.
    let tmp_src = layout
        .root()
        .join(format!("limes_merge_src_{}.db.tmp", ulid::Ulid::new()));
    atomic_write_bytes(&tmp_src, &payload.db_snapshot)?;
    let tmp_src_str = tmp_src
        .to_str()
        .ok_or(StorageError::InvalidArgument("non-UTF8 temp merge path"))?
        .to_string();

    // Ensure snapshot schema is up to date before merging (cleaning up temp files on error).
    let migrate_res = (|| -> Result<(), StorageError> {
        let mut src_conn = rusqlite::Connection::open(&tmp_src)?;
        crate::migrations::run_migrations(&mut src_conn)?;
        Ok(())
    })();
    if let Err(err) = migrate_res {
        let _ = std::fs::remove_file(&tmp_src);
        let _ = std::fs::remove_file(tmp_src.with_extension("tmp-wal"));
        let _ = std::fs::remove_file(tmp_src.with_extension("tmp-shm"));
        return Err(err);
    }

    let mut burn_media_to_delete: Vec<String> = Vec::new();
    let merge_result = db.with_writer(|conn| {
        conn.execute("ATTACH DATABASE ?1 AS src", params![tmp_src_str])?;

        let tx_res = (|| -> Result<(BackupMergeReport, Vec<String>), StorageError> {
            let tx = conn.transaction()?;

            let merged_peers = tx.execute(
                "INSERT OR IGNORE INTO main.peers (
                    user_id, display_name, department, avatar_hash, remark,
                    status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
                 )
                 SELECT user_id, display_name, department, avatar_hash, remark,
                        status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
                 FROM src.peers",
                [],
            )?;

            let merged_devices = tx.execute(
                "INSERT OR IGNORE INTO main.devices (
                    device_id, user_id, device_name, device_type,
                    pub_key, dh_pub_key, cert_sig, issued_at, is_revoked, last_seen_at
                 )
                 SELECT device_id, user_id, device_name, device_type,
                        pub_key, dh_pub_key, cert_sig, issued_at, is_revoked, last_seen_at
                 FROM src.devices",
                [],
            )?;

            let merged_conversations = tx.execute(
                "INSERT OR IGNORE INTO main.conversations (
                    conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
                 )
                 SELECT conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
                 FROM src.conversations",
                [],
            )?;

            let merged_groups = tx.execute(
                "INSERT OR IGNORE INTO main.groups (
                    group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                    avatar_hash, description
                 )
                 SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                        avatar_hash, description
                 FROM src.groups",
                [],
            )?;

            tx.execute(
                "INSERT OR IGNORE INTO main.group_members (group_id, user_id, role, joined_at)
                 SELECT group_id, user_id, role, joined_at FROM src.group_members",
                [],
            )?;

            let merged_messages = tx.execute(
                "INSERT OR IGNORE INTO main.messages (
                    msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 )
                 SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json,
                        CASE WHEN sort_ts > 0 THEN sort_ts ELSE created_at END
                 FROM src.messages",
                [],
            )?;

            // Monotonically converge existing messages that are already recalled in `src`.
            let mut local_burn_files_to_remove: Vec<String> = Vec::new();
            {
                let mut recalled_media_stmt = tx.prepare(
                    "SELECT m.extra_json FROM main.messages m
                     WHERE m.status != 'recalled'
                       AND m.extra_json LIKE '%\"limes_burn\"%'
                       AND m.msg_id IN (SELECT msg_id FROM src.messages WHERE status = 'recalled')",
                )?;
                let mut rows = recalled_media_stmt.query([])?;
                while let Some(row) = rows.next()? {
                    if let Some(raw) = row.get::<_, Option<String>>(0)?
                        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                        && let Some(fname) = val
                            .get("limes_burn")
                            .and_then(|b| b.get("media_file"))
                            .and_then(serde_json::Value::as_str)
                        && is_safe_burn_file_name(fname)
                    {
                        local_burn_files_to_remove.push(fname.to_string());
                    }
                }
            }
            tx.execute(
                "DELETE FROM main.delivery_outbox
                 WHERE msg_id IN (SELECT msg_id FROM src.messages WHERE status = 'recalled')",
                [],
            )?;
            tx.execute(
                "UPDATE main.messages
                 SET status = 'recalled', content = '', extra_json = NULL
                 WHERE status != 'recalled'
                   AND msg_id IN (SELECT msg_id FROM src.messages WHERE status = 'recalled')",
                [],
            )?;

            // Monotonically converge existing burn messages that are already burned in `src`.
            let mut burn_updates: Vec<(String, String)> = Vec::new();
            {
                let mut burn_stmt = tx.prepare(
                    "SELECT m.msg_id, m.extra_json, s.extra_json
                     FROM main.messages m
                     INNER JOIN src.messages s ON s.msg_id = m.msg_id
                     WHERE m.extra_json LIKE '%\"limes_burn\"%'
                       AND s.extra_json LIKE '%\"limes_burn\"%'",
                )?;
                let mut rows = burn_stmt.query([])?;
                while let Some(row) = rows.next()? {
                    let msg_id: String = row.get(0)?;
                    let main_raw: String = row.get(1)?;
                    let src_raw: String = row.get(2)?;
                    let Ok(mut main_val) = serde_json::from_str::<serde_json::Value>(&main_raw)
                    else {
                        continue;
                    };
                    let Ok(src_val) = serde_json::from_str::<serde_json::Value>(&src_raw) else {
                        continue;
                    };
                    let Some(src_burn) = src_val
                        .get("limes_burn")
                        .and_then(serde_json::Value::as_object)
                    else {
                        continue;
                    };
                    if src_burn.get("burned").and_then(serde_json::Value::as_bool) != Some(true) {
                        continue;
                    }
                    let src_rev = src_burn
                        .get("revealed_at_ms")
                        .and_then(serde_json::Value::as_i64);
                    let src_exp = src_burn
                        .get("expires_at_ms")
                        .and_then(serde_json::Value::as_i64);
                    let Some(main_burn) = main_val
                        .get_mut("limes_burn")
                        .and_then(serde_json::Value::as_object_mut)
                    else {
                        continue;
                    };
                    if main_burn.get("burned").and_then(serde_json::Value::as_bool) == Some(true) {
                        continue;
                    }
                    if let Some(fname) = main_burn
                        .get("media_file")
                        .and_then(serde_json::Value::as_str)
                        && is_safe_burn_file_name(fname)
                    {
                        local_burn_files_to_remove.push(fname.to_string());
                    }
                    let merged_rev = match (
                        main_burn
                            .get("revealed_at_ms")
                            .and_then(serde_json::Value::as_i64),
                        src_rev,
                    ) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    let merged_exp = match (
                        main_burn
                            .get("expires_at_ms")
                            .and_then(serde_json::Value::as_i64),
                        src_exp,
                    ) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    main_burn.insert("burned".to_string(), serde_json::Value::Bool(true));
                    if let Some(r) = merged_rev {
                        main_burn.insert(
                            "revealed_at_ms".to_string(),
                            serde_json::Value::Number(r.into()),
                        );
                    }
                    if let Some(e) = merged_exp {
                        main_burn.insert(
                            "expires_at_ms".to_string(),
                            serde_json::Value::Number(e.into()),
                        );
                    }
                    main_burn.remove("media_file");
                    main_burn.remove("media_mime");
                    main_burn.remove("media_size");
                    if let Ok(json) = serde_json::to_string(&main_val) {
                        burn_updates.push((msg_id, json));
                    }
                }
            }
            for (msg_id, burned_json) in burn_updates {
                tx.execute(
                    "UPDATE main.messages SET content = '', extra_json = ?2 WHERE msg_id = ?1",
                    params![msg_id, burned_json],
                )?;
                tx.execute(
                    "DELETE FROM main.delivery_outbox WHERE msg_id = ?1",
                    params![msg_id],
                )?;
            }

            let merged_file_transfers = tx.execute(
                "INSERT OR IGNORE INTO main.file_transfers (
                    transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                    total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                    transferred, state, updated_at, has_remote_copy, hidden_in_center
                 )
                 SELECT transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                        total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                        transferred, state, updated_at, has_remote_copy, hidden_in_center
                 FROM src.file_transfers",
                [],
            )?;
            tx.execute(
                "UPDATE main.file_transfers
                 SET has_remote_copy = 1
                 WHERE has_remote_copy = 0
                   AND direction = 'send'
                   AND transfer_id IN (
                       SELECT transfer_id FROM src.file_transfers WHERE has_remote_copy != 0
                   )",
                [],
            )?;

            let merged_cas_rows = tx.execute(
                "INSERT OR IGNORE INTO main.cas_objects (
                    hash, size_bytes, mime_type, is_pinned, last_accessed_at, created_at
                 )
                 SELECT hash, size_bytes, mime_type, is_pinned, last_accessed_at, created_at
                 FROM src.cas_objects",
                [],
            )?;

            tx.execute(
                "INSERT OR IGNORE INTO main.sync_cursors (scope_id, last_msg_ts, updated_at)
                 SELECT scope_id, last_msg_ts, updated_at FROM src.sync_cursors",
                [],
            )?;

            tx.execute(
                "INSERT OR IGNORE INTO main.drafts (conv_id, content, reply_to_id, updated_at)
                 SELECT conv_id, content, reply_to_id, updated_at FROM src.drafts",
                [],
            )?;

            let merged_read_receipts = tx.execute(
                "INSERT OR IGNORE INTO main.message_read_receipts (msg_id, user_id, read_at)
                 SELECT msg_id, user_id, read_at FROM src.message_read_receipts",
                [],
            )?;

            tx.execute(
                "INSERT INTO main.message_reactions (msg_id, user_id, emoji, removed, updated_at)
                 SELECT msg_id, user_id, emoji, removed, updated_at FROM src.message_reactions
                 WHERE 1
                 ON CONFLICT(msg_id, user_id, emoji) DO UPDATE SET
                    removed = excluded.removed,
                    updated_at = excluded.updated_at
                 WHERE excluded.updated_at > main.message_reactions.updated_at",
                [],
            )?;

            tx.execute(
                "INSERT OR IGNORE INTO main.custom_stickers (
                    sticker_id, cas_hash, name, mime_type, width, height, sort_order, created_at
                 )
                 SELECT sticker_id, cas_hash, name, mime_type, width, height, sort_order, created_at
                 FROM src.custom_stickers",
                [],
            )?;

            tx.execute(
                "INSERT OR IGNORE INTO main.clipboard_history (
                    entry_id, content_kind, text_content, cas_hash, content_hash,
                    byte_size, is_pinned, created_at, updated_at
                 )
                 SELECT entry_id, content_kind, text_content, cas_hash, content_hash,
                        byte_size, is_pinned, created_at, updated_at
                 FROM src.clipboard_history",
                [],
            )?;

            tx.execute(
                "INSERT OR IGNORE INTO main.quick_phrases (
                    phrase_id, category, title, content, sort_order, use_count, created_at, updated_at
                 )
                 SELECT phrase_id, category, title, content, sort_order, use_count, created_at, updated_at
                 FROM src.quick_phrases",
                [],
            )?;

            // Recompute conversations.last_msg_id & last_msg_at from merged messages.
            tx.execute(
                "UPDATE main.conversations
                 SET last_msg_id = COALESCE(
                        (SELECT m.msg_id FROM main.messages m
                         WHERE m.conv_id = main.conversations.conv_id
                         ORDER BY m.sort_ts DESC, m.msg_id DESC LIMIT 1),
                        last_msg_id
                     ),
                     last_msg_at = COALESCE(
                        (SELECT m.sort_ts FROM main.messages m
                         WHERE m.conv_id = main.conversations.conv_id
                         ORDER BY m.sort_ts DESC, m.msg_id DESC LIMIT 1),
                        last_msg_at
                     )",
                [],
            )?;

            let rebuilt_fts_entries = repo::rebuild_fts_in_tx(&tx)?;
            let _ = repo::rebuild_clipboard_fts_in_tx(&tx)?;
            tx.commit()?;

            Ok((
                BackupMergeReport {
                    merged_peers,
                    merged_devices,
                    merged_conversations,
                    merged_groups,
                    merged_messages,
                    merged_file_transfers,
                    merged_cas_objects: merged_cas_rows.max(merged_cas_files),
                    merged_read_receipts,
                    rebuilt_fts_entries,
                    restored_identity_key: false,
                },
                local_burn_files_to_remove,
            ))
        })();

        let detach_res = conn.execute("DETACH DATABASE src", []);
        let (report, files_to_remove) = tx_res?;
        detach_res?;
        burn_media_to_delete = files_to_remove;
        Ok(report)
    });

    if merge_result.is_ok() {
        let burn_dir = layout.burn_media_dir();
        for fname in burn_media_to_delete {
            let candidate = burn_dir.join(&fname);
            if candidate.parent() == Some(&burn_dir) && candidate.is_file() {
                let _ = std::fs::remove_file(&candidate);
            }
        }
    }

    let _ = std::fs::remove_file(&tmp_src);
    let _ = std::fs::remove_file(tmp_src.with_extension("tmp-wal"));
    let _ = std::fs::remove_file(tmp_src.with_extension("tmp-shm"));
    merge_result
}

/// Exports a conversation's message history in `[start_ms, end_ms_exclusive)` as human-readable
/// Markdown or PlainText archive (`docs/03-storage-and-schema.md` Section 5.3).
pub fn export_conversation_readable_sync(
    db: &DbHandle,
    conv_id: &str,
    start_ms: i64,
    end_ms_exclusive: i64,
    tz_offset_minutes: i32,
    format: ReadableExportFormat,
    output_path: &Path,
) -> Result<usize, StorageError> {
    let (conv, messages, peer_names) = db.with_reader(|conn| {
        let conv =
            repo::get_conversation(conn, conv_id)?.ok_or(StorageError::NotFound("conversation"))?;
        let messages = repo::list_messages_in_range(conn, conv_id, start_ms, end_ms_exclusive)?;
        let peers = repo::list_peers(conn, true)?;
        let mut names = HashMap::with_capacity(peers.len());
        for p in peers {
            let label = if !p.remark.is_empty() {
                format!("{} ({})", p.remark, p.display_name)
            } else {
                p.display_name
            };
            names.insert(p.user_id, label);
        }
        Ok((conv, messages, names))
    })?;

    let mut out = String::new();
    match format {
        ReadableExportFormat::Markdown => {
            out.push_str(&format!("# {}\n\n", conv.title));
            out.push_str(&format!(
                "- 会话 ID: `{}`\n- 导出消息数: {}\n\n---\n\n",
                conv.conv_id,
                messages.len()
            ));
            for msg in &messages {
                let ts = format_timestamp_local(msg.effective_sort_ts(), tz_offset_minutes);
                let sender = peer_names
                    .get(&msg.sender_uid)
                    .map(String::as_str)
                    .unwrap_or(&msg.sender_uid);
                let body = format_message_body(
                    msg.msg_type,
                    &msg.content,
                    msg.status,
                    msg.extra_json.as_deref(),
                );
                out.push_str(&format!("### [{ts}] {sender}\n\n{body}\n\n"));
            }
        }
        ReadableExportFormat::PlainText => {
            out.push_str(&format!("=== {} ({}) ===\n", conv.title, conv.conv_id));
            out.push_str(&format!("Messages: {}\n\n", messages.len()));
            for msg in &messages {
                let ts = format_timestamp_local(msg.effective_sort_ts(), tz_offset_minutes);
                let sender = peer_names
                    .get(&msg.sender_uid)
                    .map(String::as_str)
                    .unwrap_or(&msg.sender_uid);
                let body = format_message_body(
                    msg.msg_type,
                    &msg.content,
                    msg.status,
                    msg.extra_json.as_deref(),
                );
                out.push_str(&format!("[{ts}] {sender}: {body}\n"));
            }
        }
    }

    atomic_write_bytes(output_path, out.as_bytes())?;
    Ok(messages.len())
}

fn format_message_body(
    msg_type: MessageType,
    content: &str,
    status: crate::models::MessageStatus,
    extra_json: Option<&str>,
) -> String {
    if status == crate::models::MessageStatus::Recalled {
        return "[消息已撤回]".to_string();
    }
    if let Some(raw) = extra_json
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
        && let Some(burn) = val.get("limes_burn").and_then(|v| v.as_object())
    {
        if burn.get("burned").and_then(|v| v.as_bool()) == Some(true) {
            return "[阅后即焚消息已销毁]".to_string();
        }
        return if msg_type == MessageType::Image {
            "[阅后即焚图片]".to_string()
        } else {
            "[阅后即焚消息]".to_string()
        };
    }
    match msg_type {
        MessageType::Text | MessageType::System => content.to_string(),
        MessageType::Image => format!("[图片] {content}"),
        MessageType::File => format!("[文件] {content}"),
        MessageType::Folder => format!("[文件夹] {content}"),
    }
}
