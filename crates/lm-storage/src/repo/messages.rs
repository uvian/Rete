use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Row, params, types::Value as SqlValue};

use super::{
    SHARE_CABINET_CONV_ID, collect_rows, conversations::list_group_members, map_message,
    map_read_receipt,
};
use crate::StorageError;
use crate::calendar::{day_of_month_local, month_range_utc_ms};
use crate::fts::{build_fts_query, extract_searchable_source, prepare_fts_text};
use crate::models::{
    GroupReadMember, GroupReadStatus, MessageReactionRecord, MessageRecord, MessageSearchFilter,
    MessageStatus, ReadReceiptRecord, SearchHit,
};
// ---------------------------------------------------------------------------
// 5 & 6. Messages & FTS5 Search
// ---------------------------------------------------------------------------

/// Returns `true` when `extra_json` identifies a burn-after-reading message (`{"limes_burn": ...}`).
/// Burn messages are strictly excluded from `messages_fts` so plaintext can never leak via search.
pub(crate) fn is_burn_extra_json(extra_json: Option<&str>) -> bool {
    let Some(raw) = extra_json else {
        return false;
    };
    if !raw.contains("limes_burn") {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .is_some_and(|v| {
            v.get("limes_burn")
                .is_some_and(serde_json::Value::is_object)
        })
}

/// Returns the current highest `sort_ts` stored in `messages` for `conv_id`, if any.
pub fn get_conversation_max_sort_ts(
    conn: &Connection,
    conv_id: &str,
) -> Result<Option<i64>, StorageError> {
    let max_ts: Option<i64> = conn
        .query_row(
            "SELECT MAX(sort_ts) FROM messages WHERE conv_id = ?1",
            params![conv_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(max_ts)
}

/// Inserts a message idempotently (`INSERT OR IGNORE`), updates conversation `last_msg_*`,
/// and indexes its CJK-tokenized text into `messages_fts`.
///
/// Returns `Ok(true)` if the message was newly inserted, or `Ok(false)` if `msg_id` already existed.
pub fn insert_message(
    conn: &mut Connection,
    msg: &MessageRecord,
    searchable_override: Option<&str>,
) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    let effective_sort_ts = msg.effective_sort_ts();
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO messages (
            msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            msg.msg_id,
            msg.conv_id,
            msg.sender_uid,
            msg.sender_did,
            msg.msg_type.as_str(),
            msg.content,
            msg.reply_to_id,
            msg.status.as_str(),
            msg.created_at,
            msg.extra_json,
            effective_sort_ts,
        ],
    )?;

    if inserted > 0 {
        tx.execute(
            "UPDATE conversations
             SET last_msg_id = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?1 ELSE last_msg_id END,
                 last_msg_at = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?2 ELSE last_msg_at END,
                 is_hidden = 0
             WHERE conv_id = ?3",
            params![msg.msg_id, effective_sort_ts, msg.conv_id],
        )?;

        if msg.status != MessageStatus::Recalled
            && msg.conv_id != SHARE_CABINET_CONV_ID
            && !is_burn_extra_json(msg.extra_json.as_deref())
        {
            let source = match searchable_override {
                Some(s) => s.to_string(),
                None => extract_searchable_source(msg.msg_type.as_str(), &msg.content),
            };
            let indexed = prepare_fts_text(&source);
            if !indexed.is_empty() {
                tx.execute(
                    "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
                     VALUES (?1, ?2, ?3)",
                    params![msg.msg_id, msg.conv_id, indexed],
                )?;
            }
        }
    }

    tx.commit()?;
    Ok(inserted > 0)
}

/// Atomically assigns `sort_ts = max(msg.effective_sort_ts(), db_max_sort_ts + 1)` inside the
/// SQLite write transaction and inserts the message idempotently.
///
/// Returns `Ok(Some(assigned_sort_ts))` if newly inserted, or `Ok(None)` if `msg_id` existed.
pub fn insert_message_monotonic(
    conn: &mut Connection,
    msg: &MessageRecord,
    searchable_override: Option<&str>,
) -> Result<Option<i64>, StorageError> {
    let tx = conn.transaction()?;
    let prev_max: Option<i64> = tx
        .query_row(
            "SELECT MAX(sort_ts) FROM messages WHERE conv_id = ?1",
            params![msg.conv_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let base_ts = msg.effective_sort_ts();
    let sort_ts = match prev_max {
        Some(prev) => base_ts.max(prev.saturating_add(1)),
        None => base_ts,
    };

    let inserted = tx.execute(
        "INSERT OR IGNORE INTO messages (
            msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            msg.msg_id,
            msg.conv_id,
            msg.sender_uid,
            msg.sender_did,
            msg.msg_type.as_str(),
            msg.content,
            msg.reply_to_id,
            msg.status.as_str(),
            msg.created_at,
            msg.extra_json,
            sort_ts,
        ],
    )?;

    if inserted > 0 {
        tx.execute(
            "UPDATE conversations
             SET last_msg_id = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?1 ELSE last_msg_id END,
                 last_msg_at = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?2 ELSE last_msg_at END,
                 is_hidden = 0
             WHERE conv_id = ?3",
            params![msg.msg_id, sort_ts, msg.conv_id],
        )?;

        if msg.status != MessageStatus::Recalled
            && msg.conv_id != SHARE_CABINET_CONV_ID
            && !is_burn_extra_json(msg.extra_json.as_deref())
        {
            let source = match searchable_override {
                Some(s) => s.to_string(),
                None => extract_searchable_source(msg.msg_type.as_str(), &msg.content),
            };
            let indexed = prepare_fts_text(&source);
            if !indexed.is_empty() {
                tx.execute(
                    "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
                     VALUES (?1, ?2, ?3)",
                    params![msg.msg_id, msg.conv_id, indexed],
                )?;
            }
        }
        tx.commit()?;
        Ok(Some(sort_ts))
    } else {
        tx.commit()?;
        Ok(None)
    }
}

/// Inserts a batch of messages inside a single SQLite transaction (high throughput for sync/bulk tests).
pub fn insert_messages_batch(
    conn: &mut Connection,
    messages: &[MessageRecord],
) -> Result<usize, StorageError> {
    let tx = conn.transaction()?;
    let mut inserted_count = 0usize;

    {
        let mut insert_msg_stmt = tx.prepare_cached(
            "INSERT OR IGNORE INTO messages (
                msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        let mut update_conv_stmt = tx.prepare_cached(
            "UPDATE conversations
             SET last_msg_id = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?1 ELSE last_msg_id END,
                 last_msg_at = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?2 ELSE last_msg_at END,
                 is_hidden = 0
             WHERE conv_id = ?3",
        )?;
        let mut insert_fts_stmt = tx.prepare_cached(
            "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
             VALUES (?1, ?2, ?3)",
        )?;

        for msg in messages {
            let effective_sort_ts = msg.effective_sort_ts();
            let inserted = insert_msg_stmt.execute(params![
                msg.msg_id,
                msg.conv_id,
                msg.sender_uid,
                msg.sender_did,
                msg.msg_type.as_str(),
                msg.content,
                msg.reply_to_id,
                msg.status.as_str(),
                msg.created_at,
                msg.extra_json,
                effective_sort_ts,
            ])?;
            if inserted > 0 {
                inserted_count += 1;
                update_conv_stmt.execute(params![msg.msg_id, effective_sort_ts, msg.conv_id])?;
                if msg.status != MessageStatus::Recalled
                    && msg.conv_id != SHARE_CABINET_CONV_ID
                    && !is_burn_extra_json(msg.extra_json.as_deref())
                {
                    let source = extract_searchable_source(msg.msg_type.as_str(), &msg.content);
                    let indexed = prepare_fts_text(&source);
                    if !indexed.is_empty() {
                        insert_fts_stmt.execute(params![msg.msg_id, msg.conv_id, indexed])?;
                    }
                }
            }
        }
    }

    tx.commit()?;
    Ok(inserted_count)
}

const SQL_IN_BATCH_SIZE: usize = 200;

pub fn get_message(conn: &Connection, msg_id: &str) -> Result<Option<MessageRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages WHERE msg_id = ?1",
    )?;
    let mut rows = stmt.query(params![msg_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_message(row)?)),
        None => Ok(None),
    }
}

/// Fetches messages for multiple `msg_id`s in batches of 200 to avoid SQLite bind-parameter limits.
pub fn get_messages_by_ids(
    conn: &Connection,
    msg_ids: &[String],
) -> Result<HashMap<String, MessageRecord>, StorageError> {
    if msg_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut seen = HashSet::with_capacity(msg_ids.len());
    let unique_ids: Vec<&str> = msg_ids
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .collect();
    if unique_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut out = HashMap::with_capacity(unique_ids.len());
    for chunk in unique_ids.chunks(SQL_IN_BATCH_SIZE) {
        let placeholders: Vec<String> = (1..=chunk.len()).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
             FROM messages WHERE msg_id IN ({})",
            placeholders.join(", ")
        );
        let values: Vec<SqlValue> = chunk
            .iter()
            .map(|s| SqlValue::Text((*s).to_string()))
            .collect();
        let stmt = conn.prepare(&sql)?;
        let rows = collect_rows(stmt, rusqlite::params_from_iter(values), map_message)?;
        for msg in rows {
            out.insert(msg.msg_id.clone(), msg);
        }
    }
    Ok(out)
}

pub fn list_messages(
    conn: &Connection,
    conv_id: &str,
    before_ts: Option<i64>,
    limit: usize,
) -> Result<Vec<MessageRecord>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    match before_ts {
        Some(ts) => {
            let stmt = conn.prepare(
                "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 FROM messages
                 WHERE conv_id = ?1 AND sort_ts < ?2
                 ORDER BY sort_ts DESC, msg_id DESC
                 LIMIT ?3",
            )?;
            collect_rows(stmt, params![conv_id, ts, limit_i64], map_message)
        }
        None => {
            let stmt = conn.prepare(
                "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 FROM messages
                 WHERE conv_id = ?1
                 ORDER BY sort_ts DESC, msg_id DESC
                 LIMIT ?2",
            )?;
            collect_rows(stmt, params![conv_id, limit_i64], map_message)
        }
    }
}

pub fn list_messages_since(
    conn: &Connection,
    conv_id: &str,
    since_ts: i64,
    limit: usize,
) -> Result<Vec<MessageRecord>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages
         WHERE conv_id = ?1 AND created_at >= ?2
         ORDER BY created_at ASC, msg_id ASC
         LIMIT ?3",
    )?;
    collect_rows(stmt, params![conv_id, since_ts, limit_i64], map_message)
}

pub fn list_all_messages_since(
    conn: &Connection,
    since_ts: i64,
    limit: usize,
) -> Result<Vec<MessageRecord>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages
         WHERE created_at >= ?1 AND conv_id != ?2
         ORDER BY created_at ASC, msg_id ASC
         LIMIT ?3",
    )?;
    collect_rows(
        stmt,
        params![since_ts, SHARE_CABINET_CONV_ID, limit_i64],
        map_message,
    )
}

pub fn list_messages_in_range(
    conn: &Connection,
    conv_id: &str,
    start_ts_ms: i64,
    end_ts_ms_exclusive: i64,
) -> Result<Vec<MessageRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages
         WHERE conv_id = ?1 AND sort_ts >= ?2 AND sort_ts < ?3
         ORDER BY sort_ts ASC, msg_id ASC",
    )?;
    collect_rows(
        stmt,
        params![conv_id, start_ts_ms, end_ts_ms_exclusive],
        map_message,
    )
}

/// Loads messages surrounding `anchor_ts_ms` (`before_limit` messages `<= anchor_ts_ms` and
/// `after_limit` messages `> anchor_ts_ms`), returned in ascending chronological display order.
pub fn list_messages_around(
    conn: &Connection,
    conv_id: &str,
    anchor_ts_ms: i64,
    before_limit: usize,
    after_limit: usize,
) -> Result<Vec<MessageRecord>, StorageError> {
    let before_i64 = i64::try_from(before_limit).unwrap_or(i64::MAX);
    let after_i64 = i64::try_from(after_limit).unwrap_or(i64::MAX);

    let before_stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages
         WHERE conv_id = ?1 AND sort_ts <= ?2
         ORDER BY sort_ts DESC, msg_id DESC
         LIMIT ?3",
    )?;
    let mut before = collect_rows(
        before_stmt,
        params![conv_id, anchor_ts_ms, before_i64],
        map_message,
    )?;

    let after_stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages
         WHERE conv_id = ?1 AND sort_ts > ?2
         ORDER BY sort_ts ASC, msg_id ASC
         LIMIT ?3",
    )?;
    let after = collect_rows(
        after_stmt,
        params![conv_id, anchor_ts_ms, after_i64],
        map_message,
    )?;

    before.reverse();
    let mut seen = std::collections::HashSet::with_capacity(before.len() + after.len());
    let mut combined = Vec::with_capacity(before.len() + after.len());
    for m in before.into_iter().chain(after) {
        if seen.insert(m.msg_id.clone()) {
            combined.push(m);
        }
    }
    combined.sort_by(|a, b| {
        a.effective_sort_ts()
            .cmp(&b.effective_sort_ts())
            .then_with(|| a.msg_id.cmp(&b.msg_id))
    });
    Ok(combined)
}

pub fn update_message_status(
    conn: &Connection,
    msg_id: &str,
    status: MessageStatus,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE messages SET status = ?1 WHERE msg_id = ?2",
        params![status.as_str(), msg_id],
    )?;
    Ok(changed > 0)
}

/// Updates the nullable JSON metadata column (`extra_json`) of a message (used for collaborative
/// ack/poll/jielong card state merges).
pub fn update_message_extra_json(
    conn: &Connection,
    msg_id: &str,
    extra_json: Option<&str>,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE messages SET extra_json = ?1 WHERE msg_id = ?2",
        params![extra_json, msg_id],
    )?;
    Ok(changed > 0)
}

/// Lists non-recalled messages that carry structured `extra_json` metadata within an optional
/// conversation scope (used to build incremental `SyncBatch` collaborative card action catch-up).
pub fn list_messages_with_extra_json(
    conn: &Connection,
    conv_id: Option<&str>,
    limit: usize,
) -> Result<Vec<MessageRecord>, StorageError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
    match conv_id {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 FROM messages
                 WHERE conv_id = ?1 AND extra_json IS NOT NULL AND status != 'recalled'
                 ORDER BY sort_ts DESC, msg_id DESC
                 LIMIT ?2",
            )?;
            collect_rows(stmt, params![cid, limit_i64], map_message)
        }
        None => {
            let stmt = conn.prepare(
                "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 FROM messages
                 WHERE extra_json IS NOT NULL AND status != 'recalled'
                 ORDER BY sort_ts DESC, msg_id DESC
                 LIMIT ?1",
            )?;
            collect_rows(stmt, params![limit_i64], map_message)
        }
    }
}

pub fn recall_message(conn: &mut Connection, msg_id: &str) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    let changed = tx.execute(
        "UPDATE messages SET status = 'recalled', content = '', extra_json = NULL WHERE msg_id = ?1",
        params![msg_id],
    )?;
    tx.execute(
        "DELETE FROM messages_fts WHERE msg_id = ?1",
        params![msg_id],
    )?;
    tx.commit()?;
    Ok(changed > 0)
}

/// Atomically destroys a burn-after-reading message in SQLite: wipes `content` to `""`,
/// replaces `extra_json` with the burned metadata marker, deletes any residual `messages_fts`
/// entry, and clears any pending `delivery_outbox` rows for this message.
pub fn burn_message_atomic(
    conn: &mut Connection,
    msg_id: &str,
    burned_extra_json: &str,
) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    let changed = tx.execute(
        "UPDATE messages SET content = '', extra_json = ?2 WHERE msg_id = ?1",
        params![msg_id, burned_extra_json],
    )?;
    tx.execute(
        "DELETE FROM messages_fts WHERE msg_id = ?1",
        params![msg_id],
    )?;
    tx.execute(
        "DELETE FROM delivery_outbox WHERE msg_id = ?1",
        params![msg_id],
    )?;
    tx.commit()?;
    Ok(changed > 0)
}

/// Lists messages carrying `limes_burn` metadata (optionally scoped to `conv_id`).
pub fn list_burn_messages(
    conn: &Connection,
    conv_id: Option<&str>,
) -> Result<Vec<MessageRecord>, StorageError> {
    match conv_id {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 FROM messages
                 WHERE conv_id = ?1 AND extra_json LIKE '%\"limes_burn\"%'
                 ORDER BY sort_ts DESC, msg_id DESC",
            )?;
            collect_rows(stmt, params![cid], map_message)
        }
        None => {
            let stmt = conn.prepare(
                "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
                 FROM messages
                 WHERE extra_json LIKE '%\"limes_burn\"%'
                 ORDER BY sort_ts DESC, msg_id DESC",
            )?;
            collect_rows(stmt, [], map_message)
        }
    }
}

pub fn delete_message(conn: &mut Connection, msg_id: &str) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    let conv_id: Option<String> = tx
        .query_row(
            "SELECT conv_id FROM messages WHERE msg_id = ?1",
            params![msg_id],
            |row| row.get(0),
        )
        .optional()?;
    tx.execute(
        "DELETE FROM messages_fts WHERE msg_id = ?1",
        params![msg_id],
    )?;
    let changed = tx.execute("DELETE FROM messages WHERE msg_id = ?1", params![msg_id])?;
    if changed > 0
        && let Some(conv_id) = conv_id
    {
        let latest: Option<(String, i64)> = tx
            .query_row(
                "SELECT msg_id, sort_ts FROM messages
                 WHERE conv_id = ?1
                 ORDER BY sort_ts DESC, msg_id DESC
                 LIMIT 1",
                params![conv_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match latest {
            Some((latest_id, latest_at)) => {
                tx.execute(
                    "UPDATE conversations
                     SET last_msg_id = ?1, last_msg_at = ?2
                     WHERE conv_id = ?3 AND last_msg_id = ?4",
                    params![latest_id, latest_at, conv_id, msg_id],
                )?;
            }
            None => {
                tx.execute(
                    "UPDATE conversations
                     SET last_msg_id = NULL, last_msg_at = 0
                     WHERE conv_id = ?1 AND last_msg_id = ?2",
                    params![conv_id, msg_id],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(changed > 0)
}

/// Repairs a Stream `0x02` placeholder file message that was originally anchored under
/// `dm:<sender_did>` (or with `sender_uid == sender_did`) once the real conversation ID and
/// sender `user_id` are known.
///
/// Inside a single transaction:
/// - Updates `messages.conv_id` and `messages.sender_uid`.
/// - Moves the `messages_fts` entry to `target_conv_id` (preserving any existing tokenized text).
/// - Updates `target_conv_id.last_msg_id` / `last_msg_at` when empty or older than this message.
/// - Deletes the old `dm:<sender_did>` placeholder conversation when it becomes empty (and is not
///   referenced by `groups`), or recomputes its `last_msg_id` / `last_msg_at` if messages remain.
///
/// Returns `Ok(true)` if the message was healed, or `Ok(false)` if missing or not a placeholder.
pub fn heal_placeholder_file_message(
    conn: &mut Connection,
    msg_id: &str,
    target_conv_id: &str,
    sender_uid: &str,
) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    let existing: Option<(String, String, String, String, String, String, i64)> = tx
        .query_row(
            "SELECT conv_id, sender_uid, sender_did, msg_type, content, status, sort_ts
             FROM messages WHERE msg_id = ?1",
            params![msg_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .optional()?;
    let Some((
        current_conv_id,
        current_sender_uid,
        current_sender_did,
        msg_type,
        content,
        status,
        sort_ts,
    )) = existing
    else {
        return Ok(false);
    };

    let placeholder_conv = format!("dm:{current_sender_did}");
    let in_placeholder_conv =
        !current_sender_did.is_empty() && current_conv_id.eq_ignore_ascii_case(&placeholder_conv);
    let has_placeholder_sender = !current_sender_did.is_empty()
        && current_sender_uid.eq_ignore_ascii_case(&current_sender_did);
    if !in_placeholder_conv && !has_placeholder_sender {
        return Ok(false);
    }
    if current_conv_id == target_conv_id && current_sender_uid == sender_uid {
        return Ok(false);
    }

    tx.execute(
        "UPDATE messages SET conv_id = ?1, sender_uid = ?2 WHERE msg_id = ?3",
        params![target_conv_id, sender_uid, msg_id],
    )?;

    if current_conv_id != target_conv_id {
        let existing_fts: Option<String> = tx
            .query_row(
                "SELECT searchable_text FROM messages_fts WHERE msg_id = ?1",
                params![msg_id],
                |row| row.get(0),
            )
            .optional()?;
        tx.execute(
            "DELETE FROM messages_fts WHERE msg_id = ?1",
            params![msg_id],
        )?;
        if status != MessageStatus::Recalled.as_str() && target_conv_id != SHARE_CABINET_CONV_ID {
            let indexed = match existing_fts {
                Some(text) if !text.is_empty() => text,
                _ => {
                    let source = extract_searchable_source(&msg_type, &content);
                    prepare_fts_text(&source)
                }
            };
            if !indexed.is_empty() {
                tx.execute(
                    "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
                     VALUES (?1, ?2, ?3)",
                    params![msg_id, target_conv_id, indexed],
                )?;
            }
        }
    }

    tx.execute(
        "UPDATE conversations
         SET last_msg_id = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?1 ELSE last_msg_id END,
             last_msg_at = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?2 ELSE last_msg_at END,
             is_hidden = 0
         WHERE conv_id = ?3",
        params![msg_id, sort_ts, target_conv_id],
    )?;

    if current_conv_id != target_conv_id {
        let remaining: i64 = tx.query_row(
            "SELECT COUNT(*) FROM messages WHERE conv_id = ?1",
            params![current_conv_id],
            |row| row.get(0),
        )?;
        if remaining == 0 && in_placeholder_conv && current_conv_id != "self" {
            tx.execute(
                "DELETE FROM conversations
                 WHERE conv_id = ?1
                   AND NOT EXISTS (SELECT 1 FROM groups WHERE conv_id = ?1)",
                params![current_conv_id],
            )?;
        } else if remaining > 0 {
            let latest: Option<(String, i64)> = tx
                .query_row(
                    "SELECT msg_id, sort_ts FROM messages
                     WHERE conv_id = ?1
                     ORDER BY sort_ts DESC, msg_id DESC
                     LIMIT 1",
                    params![current_conv_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((latest_id, latest_at)) = latest {
                tx.execute(
                    "UPDATE conversations
                     SET last_msg_id = ?1, last_msg_at = ?2
                     WHERE conv_id = ?3 AND last_msg_id = ?4",
                    params![latest_id, latest_at, current_conv_id, msg_id],
                )?;
            }
        }
    }

    tx.commit()?;
    Ok(true)
}

/// Migrates a Stream `0x02` placeholder or misclassified DM file/image/folder message into the
/// authoritative group conversation `target_conv_id` (`grp:<gid>`) once the corresponding
/// `ChatMessage(group_id = Some(gid))` arrives (Scenario B out-of-order race).
///
/// Inside a single transaction:
/// - Strictly verifies the existing row is a file/image/folder message from the same `sender_did`
///   anchored in either `dm:<sender_did>` (placeholder) or `dm:<sender_uid>` (misclassified DM).
/// - Updates `conv_id`, `sender_uid`, `msg_type`, `content`, and `extra_json`.
/// - Re-indexes `messages_fts` under `target_conv_id`.
/// - Restores `target_conv_id.last_msg_id` / `last_msg_at` / `is_hidden = 0`.
/// - Removes the vacated unpinned DM conversation when empty, or recomputes its `last_msg_id` /
///   `last_msg_at` and decrements its `unread_count` (floor 0) when it was misclassified as DM.
///
/// Returns `Ok(true)` only when the message was actually migrated from a non-group conversation.
#[allow(clippy::too_many_arguments)]
pub fn heal_file_message_to_group(
    conn: &mut Connection,
    msg_id: &str,
    target_conv_id: &str,
    sender_uid: &str,
    sender_did: &str,
    msg_type: crate::models::MessageType,
    content: &str,
    extra_json: Option<&str>,
) -> Result<bool, StorageError> {
    if !target_conv_id.starts_with("grp:") || sender_did.is_empty() || sender_uid.is_empty() {
        return Ok(false);
    }

    struct ExistingMsgRow {
        conv_id: String,
        sender_uid: String,
        sender_did: String,
        msg_type: String,
        status: String,
        sort_ts: i64,
        extra_json: Option<String>,
    }

    let tx = conn.transaction()?;
    let existing: Option<ExistingMsgRow> = tx
        .query_row(
            "SELECT conv_id, sender_uid, sender_did, msg_type, status, sort_ts, extra_json
             FROM messages WHERE msg_id = ?1",
            params![msg_id],
            |row| {
                Ok(ExistingMsgRow {
                    conv_id: row.get(0)?,
                    sender_uid: row.get(1)?,
                    sender_did: row.get(2)?,
                    msg_type: row.get(3)?,
                    status: row.get(4)?,
                    sort_ts: row.get(5)?,
                    extra_json: row.get(6)?,
                })
            },
        )
        .optional()?;
    let Some(ExistingMsgRow {
        conv_id: current_conv_id,
        sender_uid: current_sender_uid,
        sender_did: current_sender_did,
        msg_type: current_msg_type,
        status,
        sort_ts,
        extra_json: current_extra_json,
    }) = existing
    else {
        return Ok(false);
    };

    if !matches!(current_msg_type.as_str(), "image" | "file" | "folder") {
        return Ok(false);
    }
    if !current_sender_did.eq_ignore_ascii_case(sender_did) {
        return Ok(false);
    }
    if current_conv_id == target_conv_id {
        // Already anchored in the target group; enrich missing metadata without altering unread.
        if current_extra_json.is_none() && extra_json.is_some() {
            tx.execute(
                "UPDATE messages SET msg_type = ?1, content = ?2, extra_json = ?3 WHERE msg_id = ?4",
                params![msg_type.as_str(), content, extra_json, msg_id],
            )?;
            tx.execute(
                "DELETE FROM messages_fts WHERE msg_id = ?1",
                params![msg_id],
            )?;
            if status != MessageStatus::Recalled.as_str() && target_conv_id != SHARE_CABINET_CONV_ID
            {
                let source = extract_searchable_source(msg_type.as_str(), content);
                let indexed = prepare_fts_text(&source);
                if !indexed.is_empty() {
                    tx.execute(
                        "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
                         VALUES (?1, ?2, ?3)",
                        params![msg_id, target_conv_id, indexed],
                    )?;
                }
            }
            tx.commit()?;
        }
        return Ok(false);
    }

    let placeholder_conv = format!("dm:{current_sender_did}");
    let misclassified_dm_conv = format!("dm:{sender_uid}");
    let in_placeholder_conv = current_conv_id.eq_ignore_ascii_case(&placeholder_conv);
    let in_misclassified_dm = current_conv_id.eq_ignore_ascii_case(&misclassified_dm_conv);
    if !in_placeholder_conv && !in_misclassified_dm {
        return Ok(false);
    }
    if !current_sender_uid.eq_ignore_ascii_case(&current_sender_did)
        && !current_sender_uid.eq_ignore_ascii_case(sender_uid)
    {
        return Ok(false);
    }

    tx.execute(
        "UPDATE messages
         SET conv_id = ?1, sender_uid = ?2, msg_type = ?3, content = ?4, extra_json = ?5
         WHERE msg_id = ?6",
        params![
            target_conv_id,
            sender_uid,
            msg_type.as_str(),
            content,
            extra_json,
            msg_id
        ],
    )?;

    tx.execute(
        "DELETE FROM messages_fts WHERE msg_id = ?1",
        params![msg_id],
    )?;
    if status != MessageStatus::Recalled.as_str() && target_conv_id != SHARE_CABINET_CONV_ID {
        let source = extract_searchable_source(msg_type.as_str(), content);
        let indexed = prepare_fts_text(&source);
        if !indexed.is_empty() {
            tx.execute(
                "INSERT INTO messages_fts (msg_id, conv_id, searchable_text)
                 VALUES (?1, ?2, ?3)",
                params![msg_id, target_conv_id, indexed],
            )?;
        }
    }

    tx.execute(
        "UPDATE conversations
         SET last_msg_id = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?1 ELSE last_msg_id END,
             last_msg_at = CASE WHEN last_msg_id IS NULL OR last_msg_at <= ?2 THEN ?2 ELSE last_msg_at END,
             is_hidden = 0
         WHERE conv_id = ?3",
        params![msg_id, sort_ts, target_conv_id],
    )?;

    let remaining: i64 = tx.query_row(
        "SELECT COUNT(*) FROM messages WHERE conv_id = ?1",
        params![current_conv_id],
        |row| row.get(0),
    )?;
    if remaining == 0 && current_conv_id != "self" {
        let deleted = tx.execute(
            "DELETE FROM conversations
             WHERE conv_id = ?1
               AND is_pinned = 0
               AND NOT EXISTS (SELECT 1 FROM groups WHERE conv_id = ?1)",
            params![current_conv_id],
        )?;
        if deleted == 0 {
            tx.execute(
                "UPDATE conversations
                 SET last_msg_id = NULL,
                     unread_count = CASE WHEN ?2 THEN MAX(0, unread_count - 1) ELSE unread_count END
                 WHERE conv_id = ?1",
                params![current_conv_id, in_misclassified_dm],
            )?;
        }
    } else if remaining > 0 {
        let latest: Option<(String, i64)> = tx
            .query_row(
                "SELECT msg_id, sort_ts FROM messages
                 WHERE conv_id = ?1
                 ORDER BY sort_ts DESC, msg_id DESC
                 LIMIT 1",
                params![current_conv_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((latest_id, latest_at)) = latest {
            tx.execute(
                "UPDATE conversations
                 SET last_msg_id = CASE WHEN last_msg_id = ?4 THEN ?1 ELSE last_msg_id END,
                     last_msg_at = CASE WHEN last_msg_id = ?4 THEN ?2 ELSE last_msg_at END,
                     unread_count = CASE WHEN ?5 THEN MAX(0, unread_count - 1) ELSE unread_count END
                 WHERE conv_id = ?3",
                params![
                    latest_id,
                    latest_at,
                    current_conv_id,
                    msg_id,
                    in_misclassified_dm
                ],
            )?;
        }
    }

    tx.commit()?;
    Ok(true)
}

pub fn clear_conversation_messages(
    conn: &mut Connection,
    conv_id: &str,
) -> Result<usize, StorageError> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM messages_fts WHERE conv_id = ?1",
        params![conv_id],
    )?;
    let deleted = tx.execute("DELETE FROM messages WHERE conv_id = ?1", params![conv_id])?;
    tx.execute("DELETE FROM drafts WHERE conv_id = ?1", params![conv_id])?;
    tx.execute(
        "UPDATE conversations SET last_msg_id = NULL, last_msg_at = 0, unread_count = 0 WHERE conv_id = ?1",
        params![conv_id],
    )?;
    tx.commit()?;
    Ok(deleted)
}

/// Rebuilds the entire `messages_fts` index from non-recalled rows in `messages`.
pub fn rebuild_fts_index(conn: &mut Connection) -> Result<usize, StorageError> {
    let tx = conn.transaction()?;
    let count = rebuild_fts_in_tx(&tx)?;
    tx.commit()?;
    Ok(count)
}

pub(crate) fn rebuild_fts_in_tx(tx: &rusqlite::Transaction<'_>) -> Result<usize, StorageError> {
    tx.execute("DELETE FROM messages_fts", [])?;
    let mut select_stmt = tx.prepare(
        "SELECT msg_id, conv_id, msg_type, content, extra_json FROM messages WHERE status != 'recalled'",
    )?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO messages_fts (msg_id, conv_id, searchable_text) VALUES (?1, ?2, ?3)",
    )?;
    let mut rows = select_stmt.query([])?;
    let mut indexed_count = 0usize;
    while let Some(row) = rows.next()? {
        let msg_id: String = row.get(0)?;
        let conv_id: String = row.get(1)?;
        let msg_type: String = row.get(2)?;
        let content: String = row.get(3)?;
        let extra_json: Option<String> = row.get(4)?;
        if conv_id == SHARE_CABINET_CONV_ID || is_burn_extra_json(extra_json.as_deref()) {
            continue;
        }
        let source = extract_searchable_source(&msg_type, &content);
        let tokens = prepare_fts_text(&source);
        if !tokens.is_empty() {
            insert_stmt.execute(params![msg_id, conv_id, tokens])?;
            indexed_count += 1;
        }
    }
    Ok(indexed_count)
}

/// Executes a CJK-aware FTS5 full-text search across all conversations or within a single `conv_id`.
pub fn search_messages(
    conn: &Connection,
    raw_query: &str,
    conv_id: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<Vec<SearchHit>, StorageError> {
    let Some(fts_query) = build_fts_query(raw_query) else {
        return Ok(Vec::new());
    };
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let offset_i64 = i64::try_from(offset).unwrap_or(0);

    let messages = match conv_id {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT m.msg_id, m.conv_id, m.sender_uid, m.sender_did,
                        m.msg_type, m.content, m.reply_to_id, m.status, m.created_at, m.extra_json, m.sort_ts
                 FROM messages_fts f
                 INNER JOIN messages m ON m.msg_id = f.msg_id
                 WHERE messages_fts MATCH ?1 AND f.conv_id = ?2
                 ORDER BY m.sort_ts DESC, m.msg_id DESC
                 LIMIT ?3 OFFSET ?4",
            )?;
            collect_rows(
                stmt,
                params![fts_query, cid, limit_i64, offset_i64],
                map_message,
            )?
        }
        None => {
            let stmt = conn.prepare(
                "SELECT m.msg_id, m.conv_id, m.sender_uid, m.sender_did,
                        m.msg_type, m.content, m.reply_to_id, m.status, m.created_at, m.extra_json, m.sort_ts
                 FROM messages_fts f
                 INNER JOIN messages m ON m.msg_id = f.msg_id
                 WHERE messages_fts MATCH ?1
                 ORDER BY m.sort_ts DESC, m.msg_id DESC
                 LIMIT ?2 OFFSET ?3",
            )?;
            collect_rows(stmt, params![fts_query, limit_i64, offset_i64], map_message)?
        }
    };

    Ok(messages
        .into_iter()
        .map(|message| SearchHit { message })
        .collect())
}

/// Executes a filtered message search supporting optional CJK FTS5 keyword, conversation scope,
/// sender filter, and `[start_ts_ms, end_ts_ms_exclusive)` date range.
pub fn search_messages_filtered(
    conn: &Connection,
    filter: &MessageSearchFilter,
) -> Result<Vec<SearchHit>, StorageError> {
    let limit_i64 = i64::try_from(filter.limit.max(1)).unwrap_or(i64::MAX);
    let offset_i64 = i64::try_from(filter.offset).unwrap_or(0);

    let trimmed_query = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let fts_query = match trimmed_query {
        Some(raw) => match build_fts_query(raw) {
            Some(q) => Some(q),
            None => return Ok(Vec::new()),
        },
        None => None,
    };

    let mut sql = String::new();
    let mut values: Vec<SqlValue> = Vec::new();
    let mut conditions: Vec<String> = Vec::new();

    if let Some(q) = fts_query {
        sql.push_str(
            "SELECT m.msg_id, m.conv_id, m.sender_uid, m.sender_did,
                    m.msg_type, m.content, m.reply_to_id, m.status, m.created_at, m.extra_json, m.sort_ts
             FROM messages_fts f
             INNER JOIN messages m ON m.msg_id = f.msg_id",
        );
        values.push(SqlValue::Text(q));
        conditions.push(format!("messages_fts MATCH ?{}", values.len()));
        conditions.push("m.status != 'recalled'".to_string());
        if let Some(cid) = filter.conv_id.as_deref().filter(|s| !s.is_empty()) {
            values.push(SqlValue::Text(cid.to_string()));
            conditions.push(format!("f.conv_id = ?{}", values.len()));
        }
    } else {
        sql.push_str(
            "SELECT m.msg_id, m.conv_id, m.sender_uid, m.sender_did,
                    m.msg_type, m.content, m.reply_to_id, m.status, m.created_at, m.extra_json, m.sort_ts
             FROM messages m",
        );
        conditions.push("m.status != 'recalled'".to_string());
        if let Some(cid) = filter.conv_id.as_deref().filter(|s| !s.is_empty()) {
            values.push(SqlValue::Text(cid.to_string()));
            conditions.push(format!("m.conv_id = ?{}", values.len()));
        }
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

    sql.push_str(" WHERE ");
    sql.push_str(&conditions.join(" AND "));
    values.push(SqlValue::Integer(limit_i64));
    let limit_idx = values.len();
    values.push(SqlValue::Integer(offset_i64));
    let offset_idx = values.len();
    sql.push_str(&format!(
        " ORDER BY m.sort_ts DESC, m.msg_id DESC LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
    ));

    let stmt = conn.prepare(&sql)?;
    let messages = collect_rows(stmt, rusqlite::params_from_iter(values), map_message)?;
    Ok(messages
        .into_iter()
        .map(|message| SearchHit { message })
        .collect())
}

// ---------------------------------------------------------------------------
// Calendar date query & jump (leveraging idx_msg_conv_time)
// ---------------------------------------------------------------------------

/// Returns the sorted unique local calendar day numbers (`1..=31`) that contain at least one
/// message in `conv_id` during `(year, month)` for timezone `tz_offset_minutes`.
pub fn list_active_dates_in_month(
    conn: &Connection,
    conv_id: &str,
    year: i32,
    month: u32,
    tz_offset_minutes: i32,
) -> Result<Vec<u32>, StorageError> {
    list_active_dates_in_month_scope(conn, Some(conv_id), year, month, tz_offset_minutes)
}

/// Returns the sorted unique local calendar day numbers (`1..=31`) that contain at least one
/// non-recalled message in `conv_id` (or across all conversations when `conv_id` is `None`)
/// during `(year, month)` for timezone `tz_offset_minutes`.
pub fn list_active_dates_in_month_scope(
    conn: &Connection,
    conv_id: Option<&str>,
    year: i32,
    month: u32,
    tz_offset_minutes: i32,
) -> Result<Vec<u32>, StorageError> {
    let (start_ms, end_ms) = month_range_utc_ms(year, month, tz_offset_minutes)?;
    let mut days = BTreeSet::new();
    match conv_id.filter(|s| !s.is_empty()) {
        Some(cid) => {
            let mut stmt = conn.prepare(
                "SELECT sort_ts FROM messages
                 WHERE conv_id = ?1 AND sort_ts >= ?2 AND sort_ts < ?3
                 ORDER BY sort_ts ASC",
            )?;
            let mut rows = stmt.query(params![cid, start_ms, end_ms])?;
            while let Some(row) = rows.next()? {
                let ts: i64 = row.get(0)?;
                days.insert(day_of_month_local(ts, tz_offset_minutes));
            }
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT sort_ts FROM messages
                 WHERE sort_ts >= ?1 AND sort_ts < ?2 AND conv_id != ?3
                 ORDER BY sort_ts ASC",
            )?;
            let mut rows = stmt.query(params![start_ms, end_ms, SHARE_CABINET_CONV_ID])?;
            while let Some(row) = rows.next()? {
                let ts: i64 = row.get(0)?;
                days.insert(day_of_month_local(ts, tz_offset_minutes));
            }
        }
    }
    Ok(days.into_iter().collect())
}

/// Returns the earliest message in `conv_id` within `[day_start_ms, day_end_ms_exclusive)`
/// for direct calendar-date jump positioning.
pub fn find_first_message_in_range(
    conn: &Connection,
    conv_id: &str,
    day_start_ms: i64,
    day_end_ms_exclusive: i64,
) -> Result<Option<MessageRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT msg_id, conv_id, sender_uid, sender_did, msg_type, content, reply_to_id, status, created_at, extra_json, sort_ts
         FROM messages
         WHERE conv_id = ?1 AND sort_ts >= ?2 AND sort_ts < ?3
         ORDER BY sort_ts ASC, msg_id ASC
         LIMIT 1",
    )?;
    let mut rows = stmt.query(params![conv_id, day_start_ms, day_end_ms_exclusive])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_message(row)?)),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// 12. Message Read Receipts & Group Read/Unread Member Queries
// ---------------------------------------------------------------------------

/// Records read receipts idempotently (`INSERT OR IGNORE`) for one or more messages in a transaction.
pub fn record_read_receipts(
    conn: &mut Connection,
    msg_ids: &[String],
    reader_uid: &str,
    read_at: i64,
) -> Result<usize, StorageError> {
    if msg_ids.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let mut inserted = 0usize;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR IGNORE INTO message_read_receipts (msg_id, user_id, read_at)
             VALUES (?1, ?2, ?3)",
        )?;
        for msg_id in msg_ids {
            inserted += stmt.execute(params![msg_id, reader_uid, read_at])?;
        }
    }
    tx.commit()?;
    Ok(inserted)
}

pub fn list_read_receipts(
    conn: &Connection,
    msg_id: &str,
) -> Result<Vec<ReadReceiptRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT msg_id, user_id, read_at
         FROM message_read_receipts
         WHERE msg_id = ?1
         ORDER BY read_at ASC, user_id ASC",
    )?;
    collect_rows(stmt, params![msg_id], map_read_receipt)
}

pub fn list_read_receipts_since(
    conn: &Connection,
    conv_id: Option<&str>,
    since_ts: i64,
    limit: usize,
) -> Result<Vec<(String, ReadReceiptRecord)>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    match conv_id {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT m.conv_id, r.msg_id, r.user_id, r.read_at
                 FROM message_read_receipts r
                 INNER JOIN messages m ON m.msg_id = r.msg_id
                 WHERE m.conv_id = ?1 AND r.read_at >= ?2
                 ORDER BY r.read_at ASC, r.msg_id ASC
                 LIMIT ?3",
            )?;
            collect_rows(stmt, params![cid, since_ts, limit_i64], |row| {
                Ok((
                    row.get(0)?,
                    ReadReceiptRecord {
                        msg_id: row.get(1)?,
                        user_id: row.get(2)?,
                        read_at: row.get(3)?,
                    },
                ))
            })
        }
        None => {
            let stmt = conn.prepare(
                "SELECT m.conv_id, r.msg_id, r.user_id, r.read_at
                 FROM message_read_receipts r
                 INNER JOIN messages m ON m.msg_id = r.msg_id
                 WHERE r.read_at >= ?1
                 ORDER BY r.read_at ASC, r.msg_id ASC
                 LIMIT ?2",
            )?;
            collect_rows(stmt, params![since_ts, limit_i64], |row| {
                Ok((
                    row.get(0)?,
                    ReadReceiptRecord {
                        msg_id: row.get(1)?,
                        user_id: row.get(2)?,
                        read_at: row.get(3)?,
                    },
                ))
            })
        }
    }
}

/// Computes the exact read and unread member lists for a group message.
///
/// If `exclude_sender_uid` is `None`, automatically excludes the message's `sender_uid`
/// from the target member count (standard group chat semantics: sender is not counted as unread).
pub fn get_group_message_read_status(
    conn: &Connection,
    group_id: &str,
    msg_id: &str,
    exclude_sender_uid: Option<&str>,
) -> Result<GroupReadStatus, StorageError> {
    let inferred_sender: Option<String> = match exclude_sender_uid {
        Some(uid) => Some(uid.to_string()),
        None => conn
            .query_row(
                "SELECT sender_uid FROM messages WHERE msg_id = ?1",
                params![msg_id],
                |row| row.get(0),
            )
            .optional()?,
    };

    let members = list_group_members(conn, group_id)?;
    let receipts = list_read_receipts(conn, msg_id)?;
    let receipt_map: HashMap<String, i64> = receipts
        .into_iter()
        .map(|r| (r.user_id, r.read_at))
        .collect();

    let mut read_members = Vec::new();
    let mut unread_members = Vec::new();

    for member in members {
        if inferred_sender.as_deref() == Some(member.user_id.as_str()) {
            continue;
        }
        if let Some(&read_at) = receipt_map.get(&member.user_id) {
            read_members.push(GroupReadMember {
                user_id: member.user_id,
                read_at,
            });
        } else {
            unread_members.push(member.user_id);
        }
    }

    read_members.sort_by(|a, b| {
        a.read_at
            .cmp(&b.read_at)
            .then_with(|| a.user_id.cmp(&b.user_id))
    });

    let read_count = read_members.len();
    let unread_count = unread_members.len();
    Ok(GroupReadStatus {
        group_id: group_id.to_string(),
        msg_id: msg_id.to_string(),
        read_members,
        unread_members,
        read_count,
        unread_count,
        total_target_count: read_count + unread_count,
    })
}

/// Counts distinct group members (excluding `exclude_uid`) who have read receipts for each
/// requested `msg_id`, batched in chunks of 200 to stay below SQLite bind-parameter limits.
pub fn count_group_read_receipts_for_messages(
    conn: &Connection,
    group_id: &str,
    msg_ids: &[String],
    exclude_uid: &str,
) -> Result<HashMap<String, u32>, StorageError> {
    if group_id.is_empty() || msg_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut seen = HashSet::with_capacity(msg_ids.len());
    let unique_ids: Vec<&str> = msg_ids
        .iter()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .collect();
    if unique_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut out = HashMap::with_capacity(unique_ids.len());
    for chunk in unique_ids.chunks(SQL_IN_BATCH_SIZE) {
        let placeholders: Vec<String> = (3..=(chunk.len() + 2)).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "SELECT msg_id, COUNT(DISTINCT user_id)
             FROM message_read_receipts
             WHERE user_id != ?1
               AND user_id IN (SELECT user_id FROM group_members WHERE group_id = ?2)
               AND msg_id IN ({})
             GROUP BY msg_id",
            placeholders.join(", ")
        );
        let mut values = Vec::with_capacity(chunk.len() + 2);
        values.push(SqlValue::Text(exclude_uid.to_string()));
        values.push(SqlValue::Text(group_id.to_string()));
        for id in chunk {
            values.push(SqlValue::Text((*id).to_string()));
        }
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(values))?;
        while let Some(row) = rows.next()? {
            let msg_id: String = row.get(0)?;
            let count_i64: i64 = row.get(1)?;
            let count = u32::try_from(count_i64).unwrap_or(u32::MAX);
            out.insert(msg_id, count);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 13. Message Reactions (Schema v2)
// ---------------------------------------------------------------------------

fn map_message_reaction(row: &Row<'_>) -> Result<MessageReactionRecord, StorageError> {
    Ok(MessageReactionRecord {
        msg_id: row.get(0)?,
        user_id: row.get(1)?,
        emoji: row.get(2)?,
        removed: row.get::<_, i64>(3)? != 0,
        updated_at: row.get(4)?,
    })
}

/// Inserts or updates a message reaction using last-write-wins (`updated_at`) semantics.
///
/// Returns `Ok(true)` if the row was inserted or mutated, or `Ok(false)` if an equal or newer
/// state already existed.
pub fn upsert_message_reaction(
    conn: &Connection,
    rec: &MessageReactionRecord,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "INSERT INTO message_reactions (msg_id, user_id, emoji, removed, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(msg_id, user_id, emoji) DO UPDATE SET
            removed = excluded.removed,
            updated_at = excluded.updated_at
         WHERE excluded.updated_at > message_reactions.updated_at
            OR (excluded.updated_at = message_reactions.updated_at
                AND excluded.removed != message_reactions.removed)",
        params![
            rec.msg_id,
            rec.user_id,
            rec.emoji,
            i64::from(rec.removed),
            rec.updated_at,
        ],
    )?;
    Ok(changed > 0)
}

/// Returns whether `(msg_id, user_id, emoji)` is currently active (`removed = 0`).
pub fn has_active_reaction(
    conn: &Connection,
    msg_id: &str,
    user_id: &str,
    emoji: &str,
) -> Result<bool, StorageError> {
    let existing: Option<i64> = conn
        .query_row(
            "SELECT removed FROM message_reactions WHERE msg_id = ?1 AND user_id = ?2 AND emoji = ?3",
            params![msg_id, user_id, emoji],
            |r| r.get(0),
        )
        .optional()?;
    Ok(existing == Some(0))
}

/// Lists active (`removed = 0`) reactions for a batch of `msg_ids`, ordered by `updated_at ASC`.
pub fn list_reactions_for_messages(
    conn: &Connection,
    msg_ids: &[String],
) -> Result<Vec<MessageReactionRecord>, StorageError> {
    if msg_ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders: Vec<String> = (1..=msg_ids.len()).map(|i| format!("?{i}")).collect();
    let sql = format!(
        "SELECT msg_id, user_id, emoji, removed, updated_at
         FROM message_reactions
         WHERE removed = 0 AND msg_id IN ({})
         ORDER BY updated_at ASC, user_id ASC",
        placeholders.join(", ")
    );
    let values: Vec<SqlValue> = msg_ids.iter().map(|s| SqlValue::Text(s.clone())).collect();
    let stmt = conn.prepare(&sql)?;
    collect_rows(
        stmt,
        rusqlite::params_from_iter(values),
        map_message_reaction,
    )
}

/// Lists reactions (including tombstones `removed = 1`) updated at or after `since_ts` for
/// incremental `SyncBatch` synchronization.
pub fn list_reactions_since(
    conn: &Connection,
    conv_id: Option<&str>,
    since_ts: i64,
    limit: usize,
) -> Result<Vec<(String, MessageReactionRecord)>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    match conv_id {
        Some(cid) => {
            let stmt = conn.prepare(
                "SELECT m.conv_id, r.msg_id, r.user_id, r.emoji, r.removed, r.updated_at
                 FROM message_reactions r
                 INNER JOIN messages m ON m.msg_id = r.msg_id
                 WHERE m.conv_id = ?1 AND r.updated_at >= ?2
                 ORDER BY r.updated_at ASC
                 LIMIT ?3",
            )?;
            collect_rows(stmt, params![cid, since_ts, limit_i64], |row| {
                let cid: String = row.get(0)?;
                Ok((
                    cid,
                    MessageReactionRecord {
                        msg_id: row.get(1)?,
                        user_id: row.get(2)?,
                        emoji: row.get(3)?,
                        removed: row.get::<_, i64>(4)? != 0,
                        updated_at: row.get(5)?,
                    },
                ))
            })
        }
        None => {
            let stmt = conn.prepare(
                "SELECT m.conv_id, r.msg_id, r.user_id, r.emoji, r.removed, r.updated_at
                 FROM message_reactions r
                 INNER JOIN messages m ON m.msg_id = r.msg_id
                 WHERE r.updated_at >= ?1
                 ORDER BY r.updated_at ASC
                 LIMIT ?2",
            )?;
            collect_rows(stmt, params![since_ts, limit_i64], |row| {
                let cid: String = row.get(0)?;
                Ok((
                    cid,
                    MessageReactionRecord {
                        msg_id: row.get(1)?,
                        user_id: row.get(2)?,
                        emoji: row.get(3)?,
                        removed: row.get::<_, i64>(4)? != 0,
                        updated_at: row.get(5)?,
                    },
                ))
            })
        }
    }
}
