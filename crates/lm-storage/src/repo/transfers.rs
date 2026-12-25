use std::path::Path;

use rusqlite::{Connection, params, types::Value as SqlValue};

use super::{
    SHARE_CABINET_CONV_ID, collect_rows, map_cas_object, map_file_transfer, map_outbox,
    map_sync_cursor,
};
use crate::StorageError;
use crate::models::{
    CasObjectRecord, DeliveryOutboxRecord, FileTransferRecord, MediaKindFilter, MediaQuery,
    MediaTransferRow, SyncCursorRecord, TransferState,
};
use crate::part_transfer::part_path_for;
// ---------------------------------------------------------------------------
// 7. File Transfers
// ---------------------------------------------------------------------------

pub fn upsert_file_transfer(
    conn: &Connection,
    ft: &FileTransferRecord,
) -> Result<(), StorageError> {
    let total_size_i64 = i64::try_from(ft.total_size)
        .map_err(|_| StorageError::InvalidArgument("total_size overflows i64"))?;
    let transferred_i64 = i64::try_from(ft.transferred)
        .map_err(|_| StorageError::InvalidArgument("transferred overflows i64"))?;

    conn.execute(
        "INSERT INTO file_transfers (
            transfer_id, msg_id, direction, peer_did, file_name, rel_path,
            total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
            transferred, state, updated_at, has_remote_copy
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ON CONFLICT(transfer_id) DO UPDATE SET
            msg_id = excluded.msg_id,
            direction = excluded.direction,
            peer_did = excluded.peer_did,
            file_name = excluded.file_name,
            rel_path = excluded.rel_path,
            total_size = excluded.total_size,
            chunk_size = excluded.chunk_size,
            blake3_hash = excluded.blake3_hash,
            local_path = excluded.local_path,
            chunk_bitmap = excluded.chunk_bitmap,
            transferred = excluded.transferred,
            state = excluded.state,
            updated_at = excluded.updated_at,
            has_remote_copy = MAX(file_transfers.has_remote_copy, excluded.has_remote_copy),
            hidden_in_center = CASE WHEN excluded.state IN ('done', 'failed', 'canceled') THEN file_transfers.hidden_in_center ELSE 0 END",
        params![
            ft.transfer_id,
            ft.msg_id,
            ft.direction.as_str(),
            ft.peer_did,
            ft.file_name,
            ft.rel_path,
            total_size_i64,
            i64::from(ft.chunk_size),
            ft.blake3_hash,
            ft.local_path,
            ft.chunk_bitmap,
            transferred_i64,
            ft.state.as_str(),
            ft.updated_at,
            i64::from(ft.has_remote_copy),
        ],
    )?;
    Ok(())
}

/// Inserts a `FileTransferRecord` only if no row with the same `transfer_id` already exists
/// (`INSERT OR IGNORE`), preventing metadata-card hydration from clobbering active or completed
/// Stream `0x02` transfers under concurrent arrival.
pub fn insert_file_transfer_if_absent(
    conn: &Connection,
    ft: &FileTransferRecord,
) -> Result<bool, StorageError> {
    let total_size_i64 = i64::try_from(ft.total_size)
        .map_err(|_| StorageError::InvalidArgument("total_size overflows i64"))?;
    let transferred_i64 = i64::try_from(ft.transferred)
        .map_err(|_| StorageError::InvalidArgument("transferred overflows i64"))?;

    let inserted = conn.execute(
        "INSERT OR IGNORE INTO file_transfers (
            transfer_id, msg_id, direction, peer_did, file_name, rel_path,
            total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
            transferred, state, updated_at, has_remote_copy
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            ft.transfer_id,
            ft.msg_id,
            ft.direction.as_str(),
            ft.peer_did,
            ft.file_name,
            ft.rel_path,
            total_size_i64,
            i64::from(ft.chunk_size),
            ft.blake3_hash,
            ft.local_path,
            ft.chunk_bitmap,
            transferred_i64,
            ft.state.as_str(),
            ft.updated_at,
            i64::from(ft.has_remote_copy),
        ],
    )?;
    Ok(inserted > 0)
}

pub fn get_file_transfer(
    conn: &Connection,
    transfer_id: &str,
) -> Result<Option<FileTransferRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                transferred, state, updated_at, has_remote_copy
         FROM file_transfers WHERE transfer_id = ?1",
    )?;
    let mut rows = stmt.query(params![transfer_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_file_transfer(row)?)),
        None => Ok(None),
    }
}

pub fn list_file_transfers_for_message(
    conn: &Connection,
    msg_id: &str,
) -> Result<Vec<FileTransferRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                transferred, state, updated_at, has_remote_copy
         FROM file_transfers WHERE msg_id = ?1 ORDER BY rel_path ASC, file_name ASC",
    )?;
    collect_rows(stmt, params![msg_id], map_file_transfer)
}

/// Lists every file transfer row owned by any message in `conv_id` (including recalled messages).
pub fn list_file_transfers_for_conversation(
    conn: &Connection,
    conv_id: &str,
) -> Result<Vec<FileTransferRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy
         FROM file_transfers ft
         INNER JOIN messages m ON m.msg_id = ft.msg_id
         WHERE m.conv_id = ?1",
    )?;
    collect_rows(stmt, params![conv_id], map_file_transfer)
}

/// Lists distinct outgoing `local_path` entries that must be protected from cache eviction
/// regardless of `hidden_in_center`: active/paused sends, completed sends without a verified
/// remote copy whose `updated_at >= cutoff_ms`, and failed sends whose `updated_at >= cutoff_ms`
/// (allowing retries within the retention window without pinning stale failures forever).
pub fn list_protected_outgoing_paths(
    conn: &Connection,
    cutoff_ms: i64,
) -> Result<Vec<String>, StorageError> {
    let stmt = conn.prepare(
        "SELECT DISTINCT local_path
         FROM file_transfers
         WHERE direction = 'send'
           AND local_path != ''
           AND (
               state IN ('pending_manual', 'queued', 'transferring', 'paused')
               OR (state = 'done' AND has_remote_copy = 0 AND updated_at >= ?1)
               OR (state = 'failed' AND updated_at >= ?1)
           )",
    )?;
    collect_rows(stmt, params![cutoff_ms], |row| Ok(row.get(0)?))
}

pub fn list_file_transfers_by_state(
    conn: &Connection,
    states: &[TransferState],
) -> Result<Vec<FileTransferRecord>, StorageError> {
    if states.is_empty() {
        return Ok(Vec::new());
    }
    let stmt = conn.prepare(
        "SELECT transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                transferred, state, updated_at, has_remote_copy
         FROM file_transfers ORDER BY updated_at DESC",
    )?;
    let all = collect_rows(stmt, [], map_file_transfer)?;
    Ok(all
        .into_iter()
        .filter(|ft| states.contains(&ft.state))
        .collect())
}

/// Lists all file transfers visible in Transfer Center joined with their owning message's
/// `conv_id` (newest first). Soft-hidden rows (`hidden_in_center = 1`) are excluded.
pub fn list_all_file_transfers_with_conv(
    conn: &Connection,
) -> Result<Vec<(FileTransferRecord, Option<String>)>, StorageError> {
    let stmt = conn.prepare(
        "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy, m.conv_id
         FROM file_transfers ft
         LEFT JOIN messages m ON m.msg_id = ft.msg_id
         WHERE ft.hidden_in_center = 0
         ORDER BY ft.updated_at DESC",
    )?;
    collect_rows(stmt, [], |row| {
        let ft = map_file_transfer(row)?;
        let conv_id: Option<String> = row.get(15)?;
        Ok((ft, conv_id))
    })
}

/// Soft-hides a single ended (`done`, `failed`, or `canceled`) file transfer row from Transfer Center.
///
/// Never deletes the row, never touches any file on disk, and keeps chat images, file cards,
/// conversation media libraries, global search, and multi-device on-demand pulls fully intact.
pub fn delete_ended_file_transfer(
    conn: &Connection,
    transfer_id: &str,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE file_transfers
         SET hidden_in_center = 1
         WHERE transfer_id = ?1
           AND state IN ('done', 'failed', 'canceled')
           AND hidden_in_center = 0",
        params![transfer_id],
    )?;
    Ok(changed > 0)
}

/// Bulk soft-hides ended file transfer rows matching `states` from Transfer Center.
///
/// In-progress states (`pending_manual`, `queued`, `transferring`, `paused`) are always filtered
/// out so active transfers can never be hidden. Never deletes rows or files on disk, keeping chat
/// image bubbles and file cards intact.
pub fn clear_ended_file_transfers(
    conn: &Connection,
    states: &[TransferState],
) -> Result<usize, StorageError> {
    let mut allowed: Vec<&'static str> = Vec::new();
    for state in states {
        if state.is_ended() {
            let s = state.as_str();
            if !allowed.contains(&s) {
                allowed.push(s);
            }
        }
    }
    if allowed.is_empty() {
        return Ok(0);
    }

    let placeholders = (1..=allowed.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "UPDATE file_transfers SET hidden_in_center = 1 WHERE state IN ({placeholders}) AND hidden_in_center = 0"
    );
    let changed = conn.execute(&sql, rusqlite::params_from_iter(allowed))?;
    Ok(changed)
}

/// Lists all non-recalled file/image transfers belonging to `conv_id`, newest first,
/// returning `(transfer, message_created_at, sender_uid)`.
pub fn list_conversation_transfers(
    conn: &Connection,
    conv_id: &str,
    limit: usize,
) -> Result<Vec<(FileTransferRecord, i64, String)>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let stmt = conn.prepare(
        "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy, m.sort_ts, m.sender_uid
         FROM file_transfers ft
         INNER JOIN messages m ON m.msg_id = ft.msg_id
         WHERE m.conv_id = ?1 AND m.status != 'recalled'
         ORDER BY m.sort_ts DESC, ft.updated_at DESC
         LIMIT ?2",
    )?;
    collect_rows(stmt, params![conv_id, limit_i64], |row| {
        let ft = map_file_transfer(row)?;
        let created_at: i64 = row.get(15)?;
        let sender_uid: String = row.get(16)?;
        Ok((ft, created_at, sender_uid))
    })
}

/// Searches file transfers by filename or relative path across all conversations or within `conv_id`,
/// returning `(transfer, conv_id, message_created_at)`.
pub fn search_file_transfers(
    conn: &Connection,
    query: &str,
    conv_id: Option<&str>,
    limit: usize,
) -> Result<Vec<(FileTransferRecord, String, i64)>, StorageError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = format!("%{trimmed}%");
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    match conv_id {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                        ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                        ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy, m.conv_id, m.sort_ts
                 FROM file_transfers ft
                 INNER JOIN messages m ON m.msg_id = ft.msg_id
                 WHERE m.conv_id = ?1 AND m.status != 'recalled'
                   AND (ft.file_name LIKE ?2 OR ft.rel_path LIKE ?2)
                 ORDER BY m.sort_ts DESC, ft.updated_at DESC
                 LIMIT ?3",
            )?;
            collect_rows(stmt, params![cid, pattern, limit_i64], |row| {
                let ft = map_file_transfer(row)?;
                let cid: String = row.get(15)?;
                let created_at: i64 = row.get(16)?;
                Ok((ft, cid, created_at))
            })
        }
        None => {
            let stmt = conn.prepare(
                "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                        ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                        ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy, m.conv_id, m.sort_ts
                 FROM file_transfers ft
                 INNER JOIN messages m ON m.msg_id = ft.msg_id
                 WHERE m.status != 'recalled'
                   AND m.conv_id != ?3
                   AND (ft.file_name LIKE ?1 OR ft.rel_path LIKE ?1)
                 ORDER BY m.sort_ts DESC, ft.updated_at DESC
                 LIMIT ?2",
            )?;
            collect_rows(
                stmt,
                params![pattern, limit_i64, SHARE_CABINET_CONV_ID],
                |row| {
                    let ft = map_file_transfer(row)?;
                    let cid: String = row.get(15)?;
                    let created_at: i64 = row.get(16)?;
                    Ok((ft, cid, created_at))
                },
            )
        }
    }
}

/// SQL predicate matching common image extensions or explicit `image` message type.
const IMAGE_TRANSFER_SQL_PREDICATE: &str = "(
    m.msg_type = 'image'
    OR LOWER(ft.file_name) LIKE '%.png'
    OR LOWER(ft.file_name) LIKE '%.jpg'
    OR LOWER(ft.file_name) LIKE '%.jpeg'
    OR LOWER(ft.file_name) LIKE '%.webp'
    OR LOWER(ft.file_name) LIKE '%.gif'
    OR LOWER(ft.file_name) LIKE '%.bmp'
)";

/// Queries non-recalled file/image transfers filtered by optional conversation, media kind
/// (`All` / `Images` / `Files`), filename keyword, sender UID, and UTC millisecond date range.
pub fn query_media_transfers(
    conn: &Connection,
    filter: &MediaQuery,
) -> Result<Vec<MediaTransferRow>, StorageError> {
    let limit_i64 = i64::try_from(filter.limit.max(1)).unwrap_or(i64::MAX);
    let offset_i64 = i64::try_from(filter.offset).unwrap_or(0);

    let mut values: Vec<SqlValue> = Vec::new();
    let mut conditions: Vec<String> = vec!["m.status != 'recalled'".to_string()];

    if let Some(cid) = filter.conv_id.as_deref().filter(|s| !s.is_empty()) {
        values.push(SqlValue::Text(cid.to_string()));
        conditions.push(format!("m.conv_id = ?{}", values.len()));
    } else {
        values.push(SqlValue::Text(SHARE_CABINET_CONV_ID.to_string()));
        conditions.push(format!("m.conv_id != ?{}", values.len()));
    }

    match filter.media_kind {
        MediaKindFilter::All => {}
        MediaKindFilter::Images => {
            conditions.push(IMAGE_TRANSFER_SQL_PREDICATE.to_string());
        }
        MediaKindFilter::Files => {
            conditions.push(format!("NOT {IMAGE_TRANSFER_SQL_PREDICATE}"));
        }
    }

    if let Some(q) = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        values.push(SqlValue::Text(format!("%{q}%")));
        let idx = values.len();
        conditions.push(format!(
            "(ft.file_name LIKE ?{idx} OR ft.rel_path LIKE ?{idx})"
        ));
    }

    if let Some(uid) = filter.sender_uid.as_deref().filter(|s| !s.is_empty()) {
        values.push(SqlValue::Text(uid.to_string()));
        conditions.push(format!("m.sender_uid = ?{}", values.len()));
    }

    if let Some(start) = filter.start_ts_ms {
        values.push(SqlValue::Integer(start));
        conditions.push(format!("m.sort_ts >= ?{}", values.len()));
    }

    if let Some(end) = filter.end_ts_ms_exclusive {
        values.push(SqlValue::Integer(end));
        conditions.push(format!("m.sort_ts < ?{}", values.len()));
    }

    values.push(SqlValue::Integer(limit_i64));
    let limit_idx = values.len();
    values.push(SqlValue::Integer(offset_i64));
    let offset_idx = values.len();

    let sql = format!(
        "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy, m.conv_id, m.sort_ts, m.sender_uid
         FROM file_transfers ft
         INNER JOIN messages m ON m.msg_id = ft.msg_id
         WHERE {}
         ORDER BY m.sort_ts DESC, ft.updated_at DESC
         LIMIT ?{limit_idx} OFFSET ?{offset_idx}",
        conditions.join(" AND ")
    );

    let stmt = conn.prepare(&sql)?;
    collect_rows(stmt, rusqlite::params_from_iter(values), |row| {
        let transfer = map_file_transfer(row)?;
        let conv_id: String = row.get(15)?;
        let created_at: i64 = row.get(16)?;
        let sender_uid: String = row.get(17)?;
        Ok(MediaTransferRow {
            transfer,
            conv_id,
            created_at,
            sender_uid,
        })
    })
}

/// Lists distinct `sender_uid`s that have sent file/image transfers in `conv_id` (or globally
/// when `conv_id` is `None`), ordered by most recent transfer first.
pub fn list_media_senders(
    conn: &Connection,
    conv_id: Option<&str>,
) -> Result<Vec<String>, StorageError> {
    match conv_id.filter(|s| !s.is_empty()) {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT m.sender_uid
                 FROM file_transfers ft
                 INNER JOIN messages m ON m.msg_id = ft.msg_id
                 WHERE m.conv_id = ?1 AND m.status != 'recalled'
                 GROUP BY m.sender_uid
                 ORDER BY MAX(m.sort_ts) DESC",
            )?;
            collect_rows(stmt, params![cid], |row| Ok(row.get(0)?))
        }
        None => {
            let stmt = conn.prepare(
                "SELECT m.sender_uid
                 FROM file_transfers ft
                 INNER JOIN messages m ON m.msg_id = ft.msg_id
                 WHERE m.status != 'recalled' AND m.conv_id != ?1
                 GROUP BY m.sender_uid
                 ORDER BY MAX(m.sort_ts) DESC",
            )?;
            collect_rows(stmt, params![SHARE_CABINET_CONV_ID], |row| Ok(row.get(0)?))
        }
    }
}

pub fn update_transfer_progress(
    conn: &Connection,
    transfer_id: &str,
    chunk_bitmap: &[u8],
    transferred: u64,
    state: TransferState,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let transferred_i64 = i64::try_from(transferred)
        .map_err(|_| StorageError::InvalidArgument("transferred overflows i64"))?;
    let reset_hidden = i64::from(!state.is_ended());
    let changed = conn.execute(
        "UPDATE file_transfers
         SET chunk_bitmap = ?1,
             transferred = ?2,
             state = ?3,
             updated_at = ?4,
             hidden_in_center = CASE WHEN ?6 != 0 THEN 0 ELSE hidden_in_center END
         WHERE transfer_id = ?5",
        params![
            chunk_bitmap,
            transferred_i64,
            state.as_str(),
            updated_at,
            transfer_id,
            reset_hidden,
        ],
    )?;
    Ok(changed > 0)
}

pub fn update_transfer_state(
    conn: &Connection,
    transfer_id: &str,
    state: TransferState,
    local_path: Option<&str>,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let reset_hidden = i64::from(!state.is_ended());
    let changed = match local_path {
        Some(path) => conn.execute(
            "UPDATE file_transfers
             SET state = ?1,
                 local_path = ?2,
                 updated_at = ?3,
                 hidden_in_center = CASE WHEN ?5 != 0 THEN 0 ELSE hidden_in_center END
             WHERE transfer_id = ?4",
            params![state.as_str(), path, updated_at, transfer_id, reset_hidden],
        )?,
        None => conn.execute(
            "UPDATE file_transfers
             SET state = ?1,
                 updated_at = ?2,
                 hidden_in_center = CASE WHEN ?4 != 0 THEN 0 ELSE hidden_in_center END
             WHERE transfer_id = ?3",
            params![state.as_str(), updated_at, transfer_id, reset_hidden],
        )?,
    };
    Ok(changed > 0)
}

/// Monotonically marks a `send` transfer as having at least one verified remote copy
/// (`has_remote_copy = 1`). Returns `Ok(true)` only on the `0 -> 1` transition for a `send` row;
/// returns `Ok(false)` if not found, already marked, or `direction != 'send'`.
pub fn mark_transfer_has_remote_copy(
    conn: &Connection,
    transfer_id: &str,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE file_transfers
         SET has_remote_copy = 1, updated_at = MAX(updated_at, ?2)
         WHERE transfer_id = ?1 AND direction = 'send' AND has_remote_copy = 0",
        params![transfer_id, updated_at],
    )?;
    Ok(changed > 0)
}

/// Searches `file_transfers` for a completed record with matching `blake3_hash` AND verifies
/// on disk that `local_path` still exists as a file with exact byte length `expected_size`.
///
/// Implements the instant-match safety contract in `docs/03-storage-and-schema.md` Section 2.3.
pub fn find_verified_instant_match(
    conn: &Connection,
    blake3_hash: &str,
    expected_size: u64,
) -> Result<Option<FileTransferRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                transferred, state, updated_at, has_remote_copy
         FROM file_transfers
         WHERE blake3_hash = ?1 AND state = 'done'
         ORDER BY updated_at DESC",
    )?;
    let candidates = collect_rows(stmt, params![blake3_hash], map_file_transfer)?;
    for candidate in candidates {
        if candidate.total_size != expected_size {
            continue;
        }
        let path = Path::new(&candidate.local_path);
        if let Ok(meta) = std::fs::metadata(path)
            && meta.is_file()
            && meta.len() == expected_size
        {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Searches `file_transfers` for an incomplete receive task with matching `blake3_hash`,
/// `total_size`, and `chunk_size` whose `<local_path>.part` file still exists on disk.
pub fn find_resumable_transfer(
    conn: &Connection,
    blake3_hash: &str,
    total_size: u64,
    chunk_size: u32,
) -> Result<Option<FileTransferRecord>, StorageError> {
    let total_size_i64 = i64::try_from(total_size)
        .map_err(|_| StorageError::InvalidArgument("total_size overflows i64"))?;
    let stmt = conn.prepare(
        "SELECT transfer_id, msg_id, direction, peer_did, file_name, rel_path,
                total_size, chunk_size, blake3_hash, local_path, chunk_bitmap,
                transferred, state, updated_at, has_remote_copy
         FROM file_transfers
         WHERE direction = 'recv'
           AND blake3_hash = ?1
           AND total_size = ?2
           AND chunk_size = ?3
           AND state IN ('queued', 'transferring', 'paused', 'failed')
         ORDER BY updated_at DESC",
    )?;
    let candidates = collect_rows(
        stmt,
        params![blake3_hash, total_size_i64, i64::from(chunk_size)],
        map_file_transfer,
    )?;
    for candidate in candidates {
        let part_path = part_path_for(Path::new(&candidate.local_path));
        if part_path.is_file() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// 8. Delivery Outbox
// ---------------------------------------------------------------------------

pub fn enqueue_outbox(conn: &Connection, entry: &DeliveryOutboxRecord) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO delivery_outbox (msg_id, target_user_id, attempts, next_retry_at, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(msg_id, target_user_id) DO UPDATE SET
            next_retry_at = MIN(delivery_outbox.next_retry_at, excluded.next_retry_at)",
        params![
            entry.msg_id,
            entry.target_user_id,
            entry.attempts,
            entry.next_retry_at,
            entry.created_at,
        ],
    )?;
    Ok(())
}

pub fn list_due_outbox(
    conn: &Connection,
    target_user_id: Option<&str>,
    now_ms: i64,
    limit: usize,
) -> Result<Vec<DeliveryOutboxRecord>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    match target_user_id {
        Some(uid) => {
            let stmt = conn.prepare(
                "SELECT msg_id, target_user_id, attempts, next_retry_at, created_at
                 FROM delivery_outbox
                 WHERE target_user_id = ?1 AND next_retry_at <= ?2
                 ORDER BY next_retry_at ASC, created_at ASC
                 LIMIT ?3",
            )?;
            collect_rows(stmt, params![uid, now_ms, limit_i64], map_outbox)
        }
        None => {
            let stmt = conn.prepare(
                "SELECT msg_id, target_user_id, attempts, next_retry_at, created_at
                 FROM delivery_outbox
                 WHERE next_retry_at <= ?1
                 ORDER BY next_retry_at ASC, created_at ASC
                 LIMIT ?2",
            )?;
            collect_rows(stmt, params![now_ms, limit_i64], map_outbox)
        }
    }
}

pub fn mark_outbox_attempt(
    conn: &Connection,
    msg_id: &str,
    target_user_id: &str,
    next_retry_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE delivery_outbox
         SET attempts = attempts + 1, next_retry_at = ?1
         WHERE msg_id = ?2 AND target_user_id = ?3",
        params![next_retry_at, msg_id, target_user_id],
    )?;
    Ok(changed > 0)
}

pub fn remove_outbox_entry(
    conn: &Connection,
    msg_id: &str,
    target_user_id: &str,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "DELETE FROM delivery_outbox WHERE msg_id = ?1 AND target_user_id = ?2",
        params![msg_id, target_user_id],
    )?;
    Ok(changed > 0)
}

pub fn remove_outbox_for_message(conn: &Connection, msg_id: &str) -> Result<usize, StorageError> {
    let changed = conn.execute(
        "DELETE FROM delivery_outbox WHERE msg_id = ?1",
        params![msg_id],
    )?;
    Ok(changed)
}

// ---------------------------------------------------------------------------
// 9. CAS Objects metadata
// ---------------------------------------------------------------------------

pub fn upsert_cas_object(conn: &Connection, obj: &CasObjectRecord) -> Result<(), StorageError> {
    let size_i64 = i64::try_from(obj.size_bytes)
        .map_err(|_| StorageError::InvalidArgument("cas size_bytes overflows i64"))?;
    conn.execute(
        "INSERT INTO cas_objects (hash, size_bytes, mime_type, is_pinned, last_accessed_at, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(hash) DO UPDATE SET
            is_pinned = MAX(cas_objects.is_pinned, excluded.is_pinned),
            last_accessed_at = MAX(cas_objects.last_accessed_at, excluded.last_accessed_at)",
        params![
            obj.hash,
            size_i64,
            obj.mime_type,
            i64::from(obj.is_pinned),
            obj.last_accessed_at,
            obj.created_at,
        ],
    )?;
    Ok(())
}

pub fn get_cas_object_meta(
    conn: &Connection,
    hash: &str,
) -> Result<Option<CasObjectRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT hash, size_bytes, mime_type, is_pinned, last_accessed_at, created_at
         FROM cas_objects WHERE hash = ?1",
    )?;
    let mut rows = stmt.query(params![hash])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_cas_object(row)?)),
        None => Ok(None),
    }
}

pub fn touch_cas_object(
    conn: &Connection,
    hash: &str,
    last_accessed_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE cas_objects SET last_accessed_at = ?1 WHERE hash = ?2",
        params![last_accessed_at, hash],
    )?;
    Ok(changed > 0)
}

pub fn set_cas_object_pinned(
    conn: &Connection,
    hash: &str,
    pinned: bool,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE cas_objects SET is_pinned = ?1 WHERE hash = ?2",
        params![i64::from(pinned), hash],
    )?;
    Ok(changed > 0)
}

pub fn list_unpinned_cas_lru(conn: &Connection) -> Result<Vec<CasObjectRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT hash, size_bytes, mime_type, is_pinned, last_accessed_at, created_at
         FROM cas_objects
         WHERE is_pinned = 0
         ORDER BY last_accessed_at ASC, hash ASC",
    )?;
    collect_rows(stmt, [], map_cas_object)
}

pub fn total_cas_bytes(conn: &Connection) -> Result<u64, StorageError> {
    let sum: i64 = conn.query_row(
        "SELECT COALESCE(SUM(size_bytes), 0) FROM cas_objects",
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(sum).unwrap_or(0))
}

pub fn delete_cas_object_meta(conn: &Connection, hash: &str) -> Result<bool, StorageError> {
    let changed = conn.execute("DELETE FROM cas_objects WHERE hash = ?1", params![hash])?;
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// 10. Sync Cursors
// ---------------------------------------------------------------------------

pub fn get_sync_cursor(
    conn: &Connection,
    scope_id: &str,
) -> Result<Option<SyncCursorRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT scope_id, last_msg_ts, updated_at FROM sync_cursors WHERE scope_id = ?1",
    )?;
    let mut rows = stmt.query(params![scope_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_sync_cursor(row)?)),
        None => Ok(None),
    }
}

pub fn upsert_sync_cursor(
    conn: &Connection,
    cursor: &SyncCursorRecord,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO sync_cursors (scope_id, last_msg_ts, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(scope_id) DO UPDATE SET
            last_msg_ts = MAX(sync_cursors.last_msg_ts, excluded.last_msg_ts),
            updated_at = excluded.updated_at",
        params![cursor.scope_id, cursor.last_msg_ts, cursor.updated_at],
    )?;
    Ok(())
}
