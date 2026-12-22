use rusqlite::{Connection, OptionalExtension, Row, params, types::Value as SqlValue};

use super::collect_rows;
use crate::StorageError;
use crate::fts::{build_fts_query, prepare_fts_text};
use crate::models::{
    ClipboardContentKind, ClipboardHistoryRecord, CustomStickerRecord, QuickPhraseRecord,
};
// ---------------------------------------------------------------------------
// 14. Custom Stickers (Schema v2)
// ---------------------------------------------------------------------------

fn map_custom_sticker(row: &Row<'_>) -> Result<CustomStickerRecord, StorageError> {
    let w: i64 = row.get(4)?;
    let h: i64 = row.get(5)?;
    Ok(CustomStickerRecord {
        sticker_id: row.get(0)?,
        cas_hash: row.get(1)?,
        name: row.get(2)?,
        mime_type: row.get(3)?,
        width: u32::try_from(w).unwrap_or(0),
        height: u32::try_from(h).unwrap_or(0),
        sort_order: row.get(6)?,
        created_at: row.get(7)?,
    })
}

/// Inserts a custom sticker (deduplicated by `cas_hash`), returning the persisted record.
pub fn upsert_custom_sticker(
    conn: &Connection,
    sticker: &CustomStickerRecord,
) -> Result<CustomStickerRecord, StorageError> {
    if let Some(existing) = get_custom_sticker_by_hash(conn, &sticker.cas_hash)? {
        if !sticker.name.trim().is_empty() && existing.name.is_empty() {
            conn.execute(
                "UPDATE custom_stickers SET name = ?1 WHERE sticker_id = ?2",
                params![sticker.name, existing.sticker_id],
            )?;
            if let Some(updated) = get_custom_sticker_by_hash(conn, &sticker.cas_hash)? {
                return Ok(updated);
            }
        }
        return Ok(existing);
    }

    let next_order = if sticker.sort_order > 0 {
        sticker.sort_order
    } else {
        let max_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order), 0) FROM custom_stickers",
            [],
            |r| r.get(0),
        )?;
        max_order.saturating_add(1)
    };

    conn.execute(
        "INSERT INTO custom_stickers (
            sticker_id, cas_hash, name, mime_type, width, height, sort_order, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            sticker.sticker_id,
            sticker.cas_hash,
            sticker.name,
            sticker.mime_type,
            i64::from(sticker.width),
            i64::from(sticker.height),
            next_order,
            sticker.created_at,
        ],
    )?;

    Ok(CustomStickerRecord {
        sort_order: next_order,
        ..sticker.clone()
    })
}

pub fn get_custom_sticker_by_hash(
    conn: &Connection,
    cas_hash: &str,
) -> Result<Option<CustomStickerRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT sticker_id, cas_hash, name, mime_type, width, height, sort_order, created_at
         FROM custom_stickers WHERE cas_hash = ?1",
    )?;
    let mut rows = stmt.query(params![cas_hash])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_custom_sticker(row)?)),
        None => Ok(None),
    }
}

pub fn get_custom_sticker(
    conn: &Connection,
    sticker_id: &str,
) -> Result<Option<CustomStickerRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT sticker_id, cas_hash, name, mime_type, width, height, sort_order, created_at
         FROM custom_stickers WHERE sticker_id = ?1",
    )?;
    let mut rows = stmt.query(params![sticker_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_custom_sticker(row)?)),
        None => Ok(None),
    }
}

pub fn list_custom_stickers(conn: &Connection) -> Result<Vec<CustomStickerRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT sticker_id, cas_hash, name, mime_type, width, height, sort_order, created_at
         FROM custom_stickers
         ORDER BY sort_order ASC, created_at DESC",
    )?;
    collect_rows(stmt, [], map_custom_sticker)
}

pub fn delete_custom_sticker(conn: &Connection, sticker_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "DELETE FROM custom_stickers WHERE sticker_id = ?1",
        params![sticker_id],
    )?;
    Ok(changed > 0)
}

pub fn reorder_custom_stickers(
    conn: &mut Connection,
    ordered_ids: &[String],
) -> Result<(), StorageError> {
    let tx = conn.transaction()?;
    for (idx, sticker_id) in ordered_ids.iter().enumerate() {
        let sort_order = i64::try_from(idx + 1).unwrap_or(i64::MAX);
        tx.execute(
            "UPDATE custom_stickers SET sort_order = ?1 WHERE sticker_id = ?2",
            params![sort_order, sticker_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 15. Workbench Clipboard History (FTS5 CJK + English Search, Schema v2)
// ---------------------------------------------------------------------------

/// Default capacity of non-pinned local clipboard history records.
pub const DEFAULT_CLIPBOARD_HISTORY_LIMIT: usize = 100;

/// Ensures the local `clipboard_history_fts` virtual table exists and is synchronized with
/// `clipboard_history` without bumping the SQLite schema version.
pub fn ensure_workbench_fts(conn: &mut Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS clipboard_history_fts USING fts5(
            entry_id UNINDEXED,
            searchable_text,
            tokenize = 'unicode61',
            prefix = '2 3'
        );",
    )?;
    let row_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM clipboard_history", [], |r| r.get(0))?;
    let fts_count: i64 = conn.query_row("SELECT COUNT(*) FROM clipboard_history_fts", [], |r| {
        r.get(0)
    })?;
    if row_count > 0 && fts_count != row_count {
        let tx = conn.transaction()?;
        let _ = rebuild_clipboard_fts_in_tx(&tx)?;
        tx.commit()?;
    }
    Ok(())
}

/// Rebuilds `clipboard_history_fts` from `clipboard_history` inside an active transaction.
pub fn rebuild_clipboard_fts_in_tx(tx: &rusqlite::Transaction<'_>) -> Result<usize, StorageError> {
    tx.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS clipboard_history_fts USING fts5(
            entry_id UNINDEXED,
            searchable_text,
            tokenize = 'unicode61',
            prefix = '2 3'
        );",
    )?;
    tx.execute("DELETE FROM clipboard_history_fts", [])?;
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare("SELECT entry_id, text_content FROM clipboard_history")?;
        let mapped = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut items = Vec::new();
        for item in mapped {
            items.push(item?);
        }
        items
    };
    let mut insert_stmt = tx.prepare_cached(
        "INSERT INTO clipboard_history_fts (entry_id, searchable_text) VALUES (?1, ?2)",
    )?;
    let mut count = 0usize;
    for (entry_id, text_content) in rows {
        let fts_text = prepare_fts_text(&text_content);
        if !fts_text.is_empty() {
            insert_stmt.execute(params![entry_id, fts_text])?;
            count += 1;
        }
    }
    Ok(count)
}

fn map_clipboard_entry(row: &Row<'_>) -> Result<ClipboardHistoryRecord, StorageError> {
    let kind_raw: String = row.get(1)?;
    let byte_size_i64: i64 = row.get(5)?;
    Ok(ClipboardHistoryRecord {
        entry_id: row.get(0)?,
        content_kind: ClipboardContentKind::from_db(&kind_raw)?,
        text_content: row.get(2)?,
        cas_hash: row.get(3)?,
        content_hash: row.get(4)?,
        byte_size: u64::try_from(byte_size_i64).unwrap_or(0),
        is_pinned: row.get::<_, i64>(6)? != 0,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

/// Inserts or deduplicates (by `content_hash`) a local clipboard history item, updates
/// `clipboard_history_fts`, and trims non-pinned items beyond `max_entries` (default 100).
pub fn upsert_clipboard_entry(
    conn: &mut Connection,
    rec: &ClipboardHistoryRecord,
    max_entries: usize,
) -> Result<ClipboardHistoryRecord, StorageError> {
    let cap = max_entries.clamp(1, 500);
    let byte_size_i64 = i64::try_from(rec.byte_size).unwrap_or(i64::MAX);
    let tx = conn.transaction()?;

    let existing: Option<(String, bool, i64)> = tx
        .query_row(
            "SELECT entry_id, is_pinned, created_at FROM clipboard_history WHERE content_hash = ?1 LIMIT 1",
            params![rec.content_hash],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0, row.get(2)?)),
        )
        .optional()?;

    let saved = if let Some((existing_id, existing_pinned, existing_created)) = existing {
        tx.execute(
            "UPDATE clipboard_history
             SET text_content = ?1, cas_hash = ?2, byte_size = ?3, updated_at = ?4
             WHERE entry_id = ?5",
            params![
                rec.text_content,
                rec.cas_hash,
                byte_size_i64,
                rec.updated_at,
                existing_id,
            ],
        )?;
        tx.execute(
            "DELETE FROM clipboard_history_fts WHERE entry_id = ?1",
            params![existing_id],
        )?;
        let fts_text = prepare_fts_text(&rec.text_content);
        if !fts_text.is_empty() {
            tx.execute(
                "INSERT INTO clipboard_history_fts (entry_id, searchable_text) VALUES (?1, ?2)",
                params![existing_id, fts_text],
            )?;
        }
        ClipboardHistoryRecord {
            entry_id: existing_id,
            content_kind: rec.content_kind,
            text_content: rec.text_content.clone(),
            cas_hash: rec.cas_hash.clone(),
            content_hash: rec.content_hash.clone(),
            byte_size: rec.byte_size,
            is_pinned: existing_pinned,
            created_at: existing_created,
            updated_at: rec.updated_at,
        }
    } else {
        tx.execute(
            "INSERT INTO clipboard_history (
                entry_id, content_kind, text_content, cas_hash, content_hash,
                byte_size, is_pinned, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                rec.entry_id,
                rec.content_kind.as_str(),
                rec.text_content,
                rec.cas_hash,
                rec.content_hash,
                byte_size_i64,
                i64::from(rec.is_pinned),
                rec.created_at,
                rec.updated_at,
            ],
        )?;
        let fts_text = prepare_fts_text(&rec.text_content);
        if !fts_text.is_empty() {
            tx.execute(
                "INSERT INTO clipboard_history_fts (entry_id, searchable_text) VALUES (?1, ?2)",
                params![rec.entry_id, fts_text],
            )?;
        }
        rec.clone()
    };

    // Trim oldest non-pinned entries beyond `cap`.
    let overflow_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT entry_id FROM clipboard_history
             WHERE is_pinned = 0
             ORDER BY updated_at DESC, entry_id DESC
             LIMIT -1 OFFSET ?1",
        )?;
        let mapped = stmt.query_map(params![cap as i64], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for id in mapped {
            ids.push(id?);
        }
        ids
    };
    for id in overflow_ids {
        tx.execute(
            "DELETE FROM clipboard_history_fts WHERE entry_id = ?1",
            params![id],
        )?;
        tx.execute(
            "DELETE FROM clipboard_history WHERE entry_id = ?1",
            params![id],
        )?;
    }

    tx.commit()?;
    Ok(saved)
}

pub fn get_clipboard_entry(
    conn: &Connection,
    entry_id: &str,
) -> Result<Option<ClipboardHistoryRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT entry_id, content_kind, text_content, cas_hash, content_hash,
                byte_size, is_pinned, created_at, updated_at
         FROM clipboard_history WHERE entry_id = ?1",
    )?;
    let mut rows = stmt.query(params![entry_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_clipboard_entry(row)?)),
        None => Ok(None),
    }
}

/// Lists or searches local clipboard history entries using `clipboard_history_fts` (CJK + English)
/// ordered by `is_pinned DESC, updated_at DESC`.
pub fn list_clipboard_history(
    conn: &Connection,
    query: Option<&str>,
    kind: Option<ClipboardContentKind>,
    limit: usize,
) -> Result<Vec<ClipboardHistoryRecord>, StorageError> {
    let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
    let trimmed_query = query.map(str::trim).filter(|s| !s.is_empty());

    let mut values: Vec<SqlValue> = Vec::new();
    let mut conditions: Vec<String> = Vec::new();
    let mut join_fts = false;

    if let Some(q) = trimmed_query {
        if let Some(fts_q) = build_fts_query(q) {
            join_fts = true;
            values.push(SqlValue::Text(fts_q));
            conditions.push(format!("clipboard_history_fts MATCH ?{}", values.len()));
        } else {
            values.push(SqlValue::Text(format!("%{q}%")));
            conditions.push(format!("c.text_content LIKE ?{}", values.len()));
        }
    }

    if let Some(k) = kind {
        values.push(SqlValue::Text(k.as_str().to_string()));
        conditions.push(format!("c.content_kind = ?{}", values.len()));
    }

    let mut sql = String::from(
        "SELECT c.entry_id, c.content_kind, c.text_content, c.cas_hash, c.content_hash,
                c.byte_size, c.is_pinned, c.created_at, c.updated_at
         FROM clipboard_history c",
    );
    if join_fts {
        sql.push_str(
            " INNER JOIN clipboard_history_fts ON clipboard_history_fts.entry_id = c.entry_id",
        );
    }
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    values.push(SqlValue::Integer(limit_i64));
    sql.push_str(&format!(
        " ORDER BY c.is_pinned DESC, c.updated_at DESC, c.entry_id DESC LIMIT ?{}",
        values.len()
    ));

    let stmt = conn.prepare(&sql)?;
    collect_rows(
        stmt,
        rusqlite::params_from_iter(values),
        map_clipboard_entry,
    )
}

pub fn set_clipboard_pinned(
    conn: &Connection,
    entry_id: &str,
    pinned: bool,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE clipboard_history SET is_pinned = ?1 WHERE entry_id = ?2",
        params![i64::from(pinned), entry_id],
    )?;
    Ok(changed > 0)
}

pub fn delete_clipboard_entry(conn: &mut Connection, entry_id: &str) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM clipboard_history_fts WHERE entry_id = ?1",
        params![entry_id],
    )?;
    let changed = tx.execute(
        "DELETE FROM clipboard_history WHERE entry_id = ?1",
        params![entry_id],
    )?;
    tx.commit()?;
    Ok(changed > 0)
}

pub fn clear_clipboard_history(
    conn: &mut Connection,
    keep_pinned: bool,
) -> Result<usize, StorageError> {
    let tx = conn.transaction()?;
    let deleted = if keep_pinned {
        tx.execute(
            "DELETE FROM clipboard_history_fts
             WHERE entry_id IN (SELECT entry_id FROM clipboard_history WHERE is_pinned = 0)",
            [],
        )?;
        tx.execute("DELETE FROM clipboard_history WHERE is_pinned = 0", [])?
    } else {
        tx.execute("DELETE FROM clipboard_history_fts", [])?;
        tx.execute("DELETE FROM clipboard_history", [])?
    };
    tx.commit()?;
    Ok(deleted)
}

// ---------------------------------------------------------------------------
// 16. Workbench Quick Phrases Library (Schema v2)
// ---------------------------------------------------------------------------

fn map_quick_phrase(row: &Row<'_>) -> Result<QuickPhraseRecord, StorageError> {
    Ok(QuickPhraseRecord {
        phrase_id: row.get(0)?,
        category: row.get(1)?,
        title: row.get(2)?,
        content: row.get(3)?,
        sort_order: row.get(4)?,
        use_count: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

pub fn upsert_quick_phrase(
    conn: &Connection,
    rec: &QuickPhraseRecord,
) -> Result<QuickPhraseRecord, StorageError> {
    let category = if rec.category.trim().is_empty() {
        "常用".to_string()
    } else {
        rec.category.trim().to_string()
    };
    conn.execute(
        "INSERT INTO quick_phrases (
            phrase_id, category, title, content, sort_order, use_count, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(phrase_id) DO UPDATE SET
            category = excluded.category,
            title = excluded.title,
            content = excluded.content,
            sort_order = excluded.sort_order,
            updated_at = excluded.updated_at",
        params![
            rec.phrase_id,
            category,
            rec.title.trim(),
            rec.content,
            rec.sort_order,
            rec.use_count,
            rec.created_at,
            rec.updated_at,
        ],
    )?;
    get_quick_phrase(conn, &rec.phrase_id)?.ok_or(StorageError::NotFound("quick_phrase"))
}

pub fn get_quick_phrase(
    conn: &Connection,
    phrase_id: &str,
) -> Result<Option<QuickPhraseRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT phrase_id, category, title, content, sort_order, use_count, created_at, updated_at
         FROM quick_phrases WHERE phrase_id = ?1",
    )?;
    let mut rows = stmt.query(params![phrase_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_quick_phrase(row)?)),
        None => Ok(None),
    }
}

pub fn list_quick_phrases(
    conn: &Connection,
    category: Option<&str>,
    query: Option<&str>,
) -> Result<Vec<QuickPhraseRecord>, StorageError> {
    let mut values: Vec<SqlValue> = Vec::new();
    let mut conditions: Vec<String> = Vec::new();

    if let Some(cat) = category.map(str::trim).filter(|s| !s.is_empty()) {
        values.push(SqlValue::Text(cat.to_string()));
        conditions.push(format!("category = ?{}", values.len()));
    }

    if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        values.push(SqlValue::Text(format!("%{q}%")));
        let idx = values.len();
        conditions.push(format!(
            "(title LIKE ?{idx} OR content LIKE ?{idx} OR category LIKE ?{idx})"
        ));
    }

    let mut sql = String::from(
        "SELECT phrase_id, category, title, content, sort_order, use_count, created_at, updated_at
         FROM quick_phrases",
    );
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY sort_order ASC, use_count DESC, updated_at DESC");

    let stmt = conn.prepare(&sql)?;
    collect_rows(stmt, rusqlite::params_from_iter(values), map_quick_phrase)
}

pub fn list_quick_phrase_categories(conn: &Connection) -> Result<Vec<String>, StorageError> {
    let stmt = conn.prepare("SELECT DISTINCT category FROM quick_phrases ORDER BY category ASC")?;
    collect_rows(stmt, [], |row| Ok(row.get(0)?))
}

pub fn increment_quick_phrase_use(
    conn: &Connection,
    phrase_id: &str,
    now_ms: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE quick_phrases SET use_count = use_count + 1, updated_at = ?1 WHERE phrase_id = ?2",
        params![now_ms, phrase_id],
    )?;
    Ok(changed > 0)
}

pub fn delete_quick_phrase(conn: &Connection, phrase_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "DELETE FROM quick_phrases WHERE phrase_id = ?1",
        params![phrase_id],
    )?;
    Ok(changed > 0)
}
