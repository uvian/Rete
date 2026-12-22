//! SQLite CRUD repositories, FTS5 search, calendar date jump, and group read receipts.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, params, types::Value as SqlValue};

use crate::StorageError;
use crate::calendar::{day_of_month_local, month_range_utc_ms};
use crate::fts::{build_fts_query, extract_searchable_source, prepare_fts_text};
use crate::models::{
    CasObjectRecord, ClipboardContentKind, ClipboardHistoryRecord, ConversationRecord,
    ConversationType, CustomStickerRecord, DeliveryOutboxRecord, DeviceKind, DeviceRecord,
    DraftRecord, FileTransferRecord, GroupMemberRecord, GroupReadMember, GroupReadStatus,
    GroupRecord, MediaKindFilter, MediaQuery, MediaTransferRow, MessageReactionRecord,
    MessageRecord, MessageSearchFilter, MessageStatus, MessageType, PeerRecord, QuickPhraseRecord,
    ReadReceiptRecord, SearchHit, SyncCursorRecord, TransferDirection, TransferState,
};
use crate::part_transfer::part_path_for;

/// Hidden system conversation ID used solely as the foreign-key anchor for Shared Cabinet
/// (`V1.1-B`) `file_transfers` records so they integrate cleanly into Transfer Center without
/// requiring a schema migration or polluting chat conversations/search/sync.
pub const SHARE_CABINET_CONV_ID: &str = "__share_cabinet__";

// ---------------------------------------------------------------------------
// Row mappers
// ---------------------------------------------------------------------------

fn map_peer(row: &Row<'_>) -> Result<PeerRecord, StorageError> {
    Ok(PeerRecord {
        user_id: row.get(0)?,
        display_name: row.get(1)?,
        department: row.get(2)?,
        avatar_hash: row.get(3)?,
        remark: row.get(4)?,
        status_text: row.get(5)?,
        offline_notice: row.get(6)?,
        profile_version: row.get(7)?,
        is_blocked: row.get::<_, i64>(8)? != 0,
        is_self: row.get::<_, i64>(9)? != 0,
        updated_at: row.get(10)?,
    })
}

fn map_device(row: &Row<'_>) -> Result<DeviceRecord, StorageError> {
    let device_type_raw: String = row.get(3)?;
    Ok(DeviceRecord {
        device_id: row.get(0)?,
        user_id: row.get(1)?,
        device_name: row.get(2)?,
        device_type: DeviceKind::from_db(&device_type_raw)?,
        pub_key: row.get(4)?,
        dh_pub_key: row.get(5)?,
        cert_sig: row.get(6)?,
        issued_at: row.get(7)?,
        is_revoked: row.get::<_, i64>(8)? != 0,
        last_seen_at: row.get(9)?,
    })
}

fn map_conversation(row: &Row<'_>) -> Result<ConversationRecord, StorageError> {
    let conv_type_raw: String = row.get(1)?;
    Ok(ConversationRecord {
        conv_id: row.get(0)?,
        conv_type: ConversationType::from_db(&conv_type_raw)?,
        title: row.get(2)?,
        is_pinned: row.get::<_, i64>(3)? != 0,
        is_muted: row.get::<_, i64>(4)? != 0,
        unread_count: row.get(5)?,
        last_msg_id: row.get(6)?,
        last_msg_at: row.get(7)?,
    })
}

fn map_group(row: &Row<'_>) -> Result<GroupRecord, StorageError> {
    Ok(GroupRecord {
        group_id: row.get(0)?,
        conv_id: row.get(1)?,
        owner_uid: row.get(2)?,
        member_version: row.get(3)?,
        announcement: row.get(4)?,
        announcement_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn map_group_member(row: &Row<'_>) -> Result<GroupMemberRecord, StorageError> {
    let role_raw: String = row.get(2)?;
    Ok(GroupMemberRecord {
        group_id: row.get(0)?,
        user_id: row.get(1)?,
        role: crate::models::GroupRole::from_db(&role_raw)?,
        joined_at: row.get(3)?,
    })
}

fn map_message(row: &Row<'_>) -> Result<MessageRecord, StorageError> {
    let msg_type_raw: String = row.get(4)?;
    let status_raw: String = row.get(7)?;
    let created_at: i64 = row.get(8)?;
    let extra_json: Option<String> = row.get(9)?;
    let raw_sort_ts: i64 = row.get(10)?;
    Ok(MessageRecord {
        msg_id: row.get(0)?,
        conv_id: row.get(1)?,
        sender_uid: row.get(2)?,
        sender_did: row.get(3)?,
        msg_type: MessageType::from_db(&msg_type_raw)?,
        content: row.get(5)?,
        reply_to_id: row.get(6)?,
        status: MessageStatus::from_db(&status_raw)?,
        created_at,
        sort_ts: if raw_sort_ts > 0 {
            raw_sort_ts
        } else {
            created_at
        },
        extra_json,
    })
}

fn map_file_transfer(row: &Row<'_>) -> Result<FileTransferRecord, StorageError> {
    let dir_raw: String = row.get(2)?;
    let state_raw: String = row.get(12)?;
    let total_size_i64: i64 = row.get(6)?;
    let chunk_size_i64: i64 = row.get(7)?;
    let transferred_i64: i64 = row.get(11)?;
    let bitmap_opt: Option<Vec<u8>> = row.get(10)?;

    Ok(FileTransferRecord {
        transfer_id: row.get(0)?,
        msg_id: row.get(1)?,
        direction: TransferDirection::from_db(&dir_raw)?,
        peer_did: row.get(3)?,
        file_name: row.get(4)?,
        rel_path: row.get(5)?,
        total_size: u64::try_from(total_size_i64).unwrap_or(0),
        chunk_size: u32::try_from(chunk_size_i64).unwrap_or(0),
        blake3_hash: row.get(8)?,
        local_path: row.get(9)?,
        chunk_bitmap: bitmap_opt.unwrap_or_default(),
        transferred: u64::try_from(transferred_i64).unwrap_or(0),
        state: TransferState::from_db(&state_raw)?,
        updated_at: row.get(13)?,
        has_remote_copy: row.get::<_, i64>(14)? != 0,
    })
}

fn map_outbox(row: &Row<'_>) -> Result<DeliveryOutboxRecord, StorageError> {
    Ok(DeliveryOutboxRecord {
        msg_id: row.get(0)?,
        target_user_id: row.get(1)?,
        attempts: row.get(2)?,
        next_retry_at: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn map_cas_object(row: &Row<'_>) -> Result<CasObjectRecord, StorageError> {
    let size_i64: i64 = row.get(1)?;
    Ok(CasObjectRecord {
        hash: row.get(0)?,
        size_bytes: u64::try_from(size_i64).unwrap_or(0),
        mime_type: row.get(2)?,
        is_pinned: row.get::<_, i64>(3)? != 0,
        last_accessed_at: row.get(4)?,
        created_at: row.get(5)?,
    })
}

fn map_sync_cursor(row: &Row<'_>) -> Result<SyncCursorRecord, StorageError> {
    Ok(SyncCursorRecord {
        scope_id: row.get(0)?,
        last_msg_ts: row.get(1)?,
        updated_at: row.get(2)?,
    })
}

fn map_draft(row: &Row<'_>) -> Result<DraftRecord, StorageError> {
    Ok(DraftRecord {
        conv_id: row.get(0)?,
        content: row.get(1)?,
        reply_to_id: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

fn map_read_receipt(row: &Row<'_>) -> Result<ReadReceiptRecord, StorageError> {
    Ok(ReadReceiptRecord {
        msg_id: row.get(0)?,
        user_id: row.get(1)?,
        read_at: row.get(2)?,
    })
}

fn collect_rows<T>(
    mut stmt: rusqlite::Statement<'_>,
    params: impl rusqlite::Params,
    mapper: impl Fn(&Row<'_>) -> Result<T, StorageError>,
) -> Result<Vec<T>, StorageError> {
    let mut rows = stmt.query(params)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(mapper(row)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 1. Peers
// ---------------------------------------------------------------------------

pub fn upsert_peer(conn: &Connection, peer: &PeerRecord) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO peers (
            user_id, display_name, department, avatar_hash, remark,
            status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ON CONFLICT(user_id) DO UPDATE SET
            display_name = excluded.display_name,
            department = excluded.department,
            avatar_hash = excluded.avatar_hash,
            remark = excluded.remark,
            status_text = excluded.status_text,
            offline_notice = excluded.offline_notice,
            profile_version = excluded.profile_version,
            is_blocked = excluded.is_blocked,
            is_self = excluded.is_self,
            updated_at = excluded.updated_at",
        params![
            peer.user_id,
            peer.display_name,
            peer.department,
            peer.avatar_hash,
            peer.remark,
            peer.status_text,
            peer.offline_notice,
            peer.profile_version,
            i64::from(peer.is_blocked),
            i64::from(peer.is_self),
            peer.updated_at,
        ],
    )?;
    Ok(())
}

pub fn get_peer(conn: &Connection, user_id: &str) -> Result<Option<PeerRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT user_id, display_name, department, avatar_hash, remark,
                status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
         FROM peers WHERE user_id = ?1",
    )?;
    let mut rows = stmt.query(params![user_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_peer(row)?)),
        None => Ok(None),
    }
}

pub fn list_peers(
    conn: &Connection,
    include_blocked: bool,
) -> Result<Vec<PeerRecord>, StorageError> {
    let sql = if include_blocked {
        "SELECT user_id, display_name, department, avatar_hash, remark,
                status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
         FROM peers ORDER BY is_self DESC, display_name COLLATE NOCASE ASC"
    } else {
        "SELECT user_id, display_name, department, avatar_hash, remark,
                status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
         FROM peers WHERE is_blocked = 0 ORDER BY is_self DESC, display_name COLLATE NOCASE ASC"
    };
    let stmt = conn.prepare(sql)?;
    collect_rows(stmt, [], map_peer)
}

pub fn set_peer_blocked(
    conn: &Connection,
    user_id: &str,
    blocked: bool,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE peers SET is_blocked = ?1, updated_at = ?2 WHERE user_id = ?3",
        params![i64::from(blocked), updated_at, user_id],
    )?;
    Ok(changed > 0)
}

pub fn set_peer_remark(
    conn: &Connection,
    user_id: &str,
    remark: &str,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE peers SET remark = ?1, updated_at = ?2 WHERE user_id = ?3",
        params![remark, updated_at, user_id],
    )?;
    Ok(changed > 0)
}

#[allow(clippy::too_many_arguments)]
pub fn update_peer_profile(
    conn: &Connection,
    user_id: &str,
    display_name: &str,
    department: &str,
    avatar_hash: Option<&str>,
    status_text: &str,
    offline_notice: &str,
    profile_version: i64,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE peers SET
            display_name = ?1,
            department = ?2,
            avatar_hash = ?3,
            status_text = ?4,
            offline_notice = ?5,
            profile_version = ?6,
            updated_at = ?7
         WHERE user_id = ?8 AND (profile_version < ?6 OR (profile_version = ?6 AND updated_at <= ?7))",
        params![
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            profile_version,
            updated_at,
            user_id,
        ],
    )?;
    Ok(changed > 0)
}

pub fn search_peers(conn: &Connection, query: &str) -> Result<Vec<PeerRecord>, StorageError> {
    let pattern = format!("%{}%", query.trim());
    let stmt = conn.prepare(
        "SELECT user_id, display_name, department, avatar_hash, remark,
                status_text, offline_notice, profile_version, is_blocked, is_self, updated_at
         FROM peers
         WHERE display_name LIKE ?1 OR remark LIKE ?1 OR department LIKE ?1
         ORDER BY is_self DESC, display_name COLLATE NOCASE ASC",
    )?;
    collect_rows(stmt, params![pattern], map_peer)
}

pub fn list_blocked_peer_ids(conn: &Connection) -> Result<Vec<String>, StorageError> {
    let stmt = conn.prepare("SELECT user_id FROM peers WHERE is_blocked = 1")?;
    collect_rows(stmt, [], |row| Ok(row.get(0)?))
}

/// Removes a non-self contact from `peers` and `devices`, optionally also deleting its `dm:<uid>`
/// conversation (including messages, FTS5 entries, drafts, and cascaded child records).
pub fn remove_contact(
    conn: &mut Connection,
    user_id: &str,
    delete_chat_history: bool,
) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    let is_self: Option<i64> = tx
        .query_row(
            "SELECT is_self FROM peers WHERE user_id = ?1",
            params![user_id],
            |row| row.get(0),
        )
        .optional()?;
    if is_self == Some(1) {
        return Err(StorageError::InvalidArgument(
            "cannot remove local self contact",
        ));
    }

    tx.execute("DELETE FROM devices WHERE user_id = ?1", params![user_id])?;
    let changed = tx.execute(
        "DELETE FROM peers WHERE user_id = ?1 AND is_self = 0",
        params![user_id],
    )?;

    if delete_chat_history {
        let dm_conv_id = format!("dm:{user_id}");
        tx.execute(
            "DELETE FROM messages_fts WHERE conv_id = ?1",
            params![&dm_conv_id],
        )?;
        tx.execute(
            "DELETE FROM conversations WHERE conv_id = ?1",
            params![&dm_conv_id],
        )?;
    }

    tx.commit()?;
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// 2. Devices
// ---------------------------------------------------------------------------

pub fn upsert_device(conn: &Connection, dev: &DeviceRecord) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO devices (
            device_id, user_id, device_name, device_type,
            pub_key, dh_pub_key, cert_sig, issued_at, is_revoked, last_seen_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        ON CONFLICT(device_id) DO UPDATE SET
            user_id = excluded.user_id,
            device_name = excluded.device_name,
            device_type = excluded.device_type,
            pub_key = excluded.pub_key,
            dh_pub_key = excluded.dh_pub_key,
            cert_sig = excluded.cert_sig,
            issued_at = excluded.issued_at,
            is_revoked = MAX(devices.is_revoked, excluded.is_revoked),
            last_seen_at = excluded.last_seen_at",
        params![
            dev.device_id,
            dev.user_id,
            dev.device_name,
            dev.device_type.as_str(),
            dev.pub_key,
            dev.dh_pub_key,
            dev.cert_sig,
            dev.issued_at,
            i64::from(dev.is_revoked),
            dev.last_seen_at,
        ],
    )?;
    Ok(())
}

pub fn get_device(
    conn: &Connection,
    device_id: &str,
) -> Result<Option<DeviceRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT device_id, user_id, device_name, device_type,
                pub_key, dh_pub_key, cert_sig, issued_at, is_revoked, last_seen_at
         FROM devices WHERE device_id = ?1",
    )?;
    let mut rows = stmt.query(params![device_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_device(row)?)),
        None => Ok(None),
    }
}

pub fn list_devices_for_user(
    conn: &Connection,
    user_id: &str,
) -> Result<Vec<DeviceRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT device_id, user_id, device_name, device_type,
                pub_key, dh_pub_key, cert_sig, issued_at, is_revoked, last_seen_at
         FROM devices WHERE user_id = ?1 ORDER BY last_seen_at DESC",
    )?;
    collect_rows(stmt, params![user_id], map_device)
}

pub fn revoke_device(conn: &Connection, device_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE devices SET is_revoked = 1 WHERE device_id = ?1",
        params![device_id],
    )?;
    Ok(changed > 0)
}

pub fn list_revoked_device_ids(conn: &Connection) -> Result<Vec<String>, StorageError> {
    let stmt = conn.prepare("SELECT device_id FROM devices WHERE is_revoked = 1")?;
    collect_rows(stmt, [], |row| Ok(row.get(0)?))
}

pub fn touch_device_last_seen(
    conn: &Connection,
    device_id: &str,
    last_seen_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE devices SET last_seen_at = ?1 WHERE device_id = ?2",
        params![last_seen_at, device_id],
    )?;
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// 3. Conversations
// ---------------------------------------------------------------------------

pub fn upsert_conversation(
    conn: &Connection,
    conv: &ConversationRecord,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO conversations (
            conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        ON CONFLICT(conv_id) DO UPDATE SET
            conv_type = excluded.conv_type,
            title = excluded.title,
            is_pinned = excluded.is_pinned,
            is_muted = excluded.is_muted,
            unread_count = excluded.unread_count,
            last_msg_id = excluded.last_msg_id,
            last_msg_at = excluded.last_msg_at",
        params![
            conv.conv_id,
            conv.conv_type.as_str(),
            conv.title,
            i64::from(conv.is_pinned),
            i64::from(conv.is_muted),
            conv.unread_count,
            conv.last_msg_id,
            conv.last_msg_at,
        ],
    )?;
    Ok(())
}

pub fn get_conversation(
    conn: &Connection,
    conv_id: &str,
) -> Result<Option<ConversationRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at
         FROM conversations WHERE conv_id = ?1",
    )?;
    let mut rows = stmt.query(params![conv_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_conversation(row)?)),
        None => Ok(None),
    }
}

pub fn list_conversations(conn: &Connection) -> Result<Vec<ConversationRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at
         FROM conversations
         WHERE conv_id != ?1
         ORDER BY is_pinned DESC, last_msg_at DESC",
    )?;
    collect_rows(stmt, params![SHARE_CABINET_CONV_ID], map_conversation)
}

pub fn set_conversation_pinned(
    conn: &Connection,
    conv_id: &str,
    pinned: bool,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE conversations SET is_pinned = ?1 WHERE conv_id = ?2",
        params![i64::from(pinned), conv_id],
    )?;
    Ok(changed > 0)
}

pub fn set_conversation_muted(
    conn: &Connection,
    conv_id: &str,
    muted: bool,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE conversations SET is_muted = ?1 WHERE conv_id = ?2",
        params![i64::from(muted), conv_id],
    )?;
    Ok(changed > 0)
}

pub fn increment_unread(
    conn: &Connection,
    conv_id: &str,
    delta: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE conversations SET unread_count = MAX(0, unread_count + ?1) WHERE conv_id = ?2",
        params![delta, conv_id],
    )?;
    Ok(changed > 0)
}

pub fn clear_unread(conn: &Connection, conv_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE conversations SET unread_count = 0 WHERE conv_id = ?1",
        params![conv_id],
    )?;
    Ok(changed > 0)
}

pub fn delete_conversation(conn: &mut Connection, conv_id: &str) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM messages_fts WHERE conv_id = ?1",
        params![conv_id],
    )?;
    let changed = tx.execute(
        "DELETE FROM conversations WHERE conv_id = ?1",
        params![conv_id],
    )?;
    tx.commit()?;
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// 4. Groups & Group Members
// ---------------------------------------------------------------------------

pub fn upsert_group_with_members(
    conn: &mut Connection,
    group: &GroupRecord,
    members: &[GroupMemberRecord],
) -> Result<(), StorageError> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO groups (
            group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(group_id) DO UPDATE SET
            conv_id = excluded.conv_id,
            owner_uid = excluded.owner_uid,
            member_version = excluded.member_version,
            announcement = excluded.announcement,
            announcement_at = excluded.announcement_at,
            updated_at = excluded.updated_at",
        params![
            group.group_id,
            group.conv_id,
            group.owner_uid,
            group.member_version,
            group.announcement,
            group.announcement_at,
            group.updated_at,
        ],
    )?;

    tx.execute(
        "DELETE FROM group_members WHERE group_id = ?1",
        params![group.group_id],
    )?;

    for member in members {
        tx.execute(
            "INSERT INTO group_members (group_id, user_id, role, joined_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                group.group_id,
                member.user_id,
                member.role.as_str(),
                member.joined_at,
            ],
        )?;
    }

    tx.commit()?;
    Ok(())
}

pub fn get_group(conn: &Connection, group_id: &str) -> Result<Option<GroupRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at
         FROM groups WHERE group_id = ?1",
    )?;
    let mut rows = stmt.query(params![group_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_group(row)?)),
        None => Ok(None),
    }
}

pub fn get_group_by_conv(
    conn: &Connection,
    conv_id: &str,
) -> Result<Option<GroupRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at
         FROM groups WHERE conv_id = ?1",
    )?;
    let mut rows = stmt.query(params![conv_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_group(row)?)),
        None => Ok(None),
    }
}

pub fn list_groups(conn: &Connection) -> Result<Vec<GroupRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at
         FROM groups ORDER BY updated_at DESC",
    )?;
    collect_rows(stmt, [], map_group)
}

pub fn search_groups(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<(GroupRecord, String)>, StorageError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = format!("%{trimmed}%");
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let stmt = conn.prepare(
        "SELECT g.group_id, g.conv_id, g.owner_uid, g.member_version, g.announcement,
                g.announcement_at, g.updated_at, c.title
         FROM groups g
         INNER JOIN conversations c ON c.conv_id = g.conv_id
         WHERE c.title LIKE ?1 OR g.announcement LIKE ?1
         ORDER BY c.last_msg_at DESC, g.updated_at DESC
         LIMIT ?2",
    )?;
    collect_rows(stmt, params![pattern, limit_i64], |row| {
        let group = map_group(row)?;
        let title: String = row.get(7)?;
        Ok((group, title))
    })
}

pub fn list_group_members(
    conn: &Connection,
    group_id: &str,
) -> Result<Vec<GroupMemberRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT group_id, user_id, role, joined_at
         FROM group_members WHERE group_id = ?1
         ORDER BY CASE role WHEN 'owner' THEN 0 ELSE 1 END, joined_at ASC, user_id ASC",
    )?;
    collect_rows(stmt, params![group_id], map_group_member)
}

pub fn add_group_member(conn: &Connection, member: &GroupMemberRecord) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO group_members (group_id, user_id, role, joined_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(group_id, user_id) DO UPDATE SET
            role = excluded.role,
            joined_at = excluded.joined_at",
        params![
            member.group_id,
            member.user_id,
            member.role.as_str(),
            member.joined_at,
        ],
    )?;
    Ok(())
}

pub fn remove_group_member(
    conn: &Connection,
    group_id: &str,
    user_id: &str,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, user_id],
    )?;
    Ok(changed > 0)
}

pub fn update_group_announcement(
    conn: &Connection,
    group_id: &str,
    announcement: &str,
    announcement_at: i64,
    updated_at: i64,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "UPDATE groups
         SET announcement = ?1, announcement_at = ?2, updated_at = ?3
         WHERE group_id = ?4",
        params![announcement, announcement_at, updated_at, group_id],
    )?;
    Ok(changed > 0)
}

pub fn delete_group(conn: &Connection, group_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute("DELETE FROM groups WHERE group_id = ?1", params![group_id])?;
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// 5 & 6. Messages & FTS5 Search
// ---------------------------------------------------------------------------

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
             SET last_msg_id = ?1, last_msg_at = ?2
             WHERE conv_id = ?3 AND (last_msg_id IS NULL OR last_msg_at <= ?2)",
            params![msg.msg_id, effective_sort_ts, msg.conv_id],
        )?;

        if msg.status != MessageStatus::Recalled && msg.conv_id != SHARE_CABINET_CONV_ID {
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
             SET last_msg_id = ?1, last_msg_at = ?2
             WHERE conv_id = ?3 AND (last_msg_id IS NULL OR last_msg_at <= ?2)",
            params![msg.msg_id, sort_ts, msg.conv_id],
        )?;

        if msg.status != MessageStatus::Recalled && msg.conv_id != SHARE_CABINET_CONV_ID {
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
             SET last_msg_id = ?1, last_msg_at = ?2
             WHERE conv_id = ?3 AND (last_msg_id IS NULL OR last_msg_at <= ?2)",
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
                if msg.status != MessageStatus::Recalled {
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

pub fn delete_message(conn: &mut Connection, msg_id: &str) -> Result<bool, StorageError> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM messages_fts WHERE msg_id = ?1",
        params![msg_id],
    )?;
    let changed = tx.execute("DELETE FROM messages WHERE msg_id = ?1", params![msg_id])?;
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
         SET last_msg_id = ?1, last_msg_at = ?2
         WHERE conv_id = ?3 AND (last_msg_id IS NULL OR last_msg_at <= ?2)",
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
        "SELECT msg_id, conv_id, msg_type, content FROM messages WHERE status != 'recalled'",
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
            has_remote_copy = MAX(file_transfers.has_remote_copy, excluded.has_remote_copy)",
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

/// Lists all file transfers joined with their owning message's `conv_id` (newest first).
pub fn list_all_file_transfers_with_conv(
    conn: &Connection,
) -> Result<Vec<(FileTransferRecord, Option<String>)>, StorageError> {
    let stmt = conn.prepare(
        "SELECT ft.transfer_id, ft.msg_id, ft.direction, ft.peer_did, ft.file_name, ft.rel_path,
                ft.total_size, ft.chunk_size, ft.blake3_hash, ft.local_path, ft.chunk_bitmap,
                ft.transferred, ft.state, ft.updated_at, ft.has_remote_copy, m.conv_id
         FROM file_transfers ft
         LEFT JOIN messages m ON m.msg_id = ft.msg_id
         ORDER BY ft.updated_at DESC",
    )?;
    collect_rows(stmt, [], |row| {
        let ft = map_file_transfer(row)?;
        let conv_id: Option<String> = row.get(15)?;
        Ok((ft, conv_id))
    })
}

/// Deletes a single ended (`done`, `failed`, or `canceled`) file transfer history row.
///
/// Only removes the database record; never touches any file on disk or the parent message row.
pub fn delete_ended_file_transfer(
    conn: &Connection,
    transfer_id: &str,
) -> Result<bool, StorageError> {
    let changed = conn.execute(
        "DELETE FROM file_transfers
         WHERE transfer_id = ?1
           AND state IN ('done', 'failed', 'canceled')",
        params![transfer_id],
    )?;
    Ok(changed > 0)
}

/// Bulk-deletes ended file transfer history rows matching `states`.
///
/// In-progress states (`pending_manual`, `queued`, `transferring`, `paused`) are always filtered
/// out so active transfers can never be removed. Only removes database records; never deletes
/// files on disk.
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
    let sql = format!("DELETE FROM file_transfers WHERE state IN ({placeholders})");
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
    let changed = conn.execute(
        "UPDATE file_transfers
         SET chunk_bitmap = ?1, transferred = ?2, state = ?3, updated_at = ?4
         WHERE transfer_id = ?5",
        params![
            chunk_bitmap,
            transferred_i64,
            state.as_str(),
            updated_at,
            transfer_id,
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
    let changed = match local_path {
        Some(path) => conn.execute(
            "UPDATE file_transfers SET state = ?1, local_path = ?2, updated_at = ?3 WHERE transfer_id = ?4",
            params![state.as_str(), path, updated_at, transfer_id],
        )?,
        None => conn.execute(
            "UPDATE file_transfers SET state = ?1, updated_at = ?2 WHERE transfer_id = ?3",
            params![state.as_str(), updated_at, transfer_id],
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

// ---------------------------------------------------------------------------
// 11. Drafts
// ---------------------------------------------------------------------------

pub fn save_draft(conn: &Connection, draft: &DraftRecord) -> Result<(), StorageError> {
    if draft.content.is_empty() && draft.reply_to_id.is_none() {
        conn.execute(
            "DELETE FROM drafts WHERE conv_id = ?1",
            params![draft.conv_id],
        )?;
        return Ok(());
    }
    conn.execute(
        "INSERT INTO drafts (conv_id, content, reply_to_id, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(conv_id) DO UPDATE SET
            content = excluded.content,
            reply_to_id = excluded.reply_to_id,
            updated_at = excluded.updated_at",
        params![
            draft.conv_id,
            draft.content,
            draft.reply_to_id,
            draft.updated_at
        ],
    )?;
    Ok(())
}

pub fn get_draft(conn: &Connection, conv_id: &str) -> Result<Option<DraftRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT conv_id, content, reply_to_id, updated_at FROM drafts WHERE conv_id = ?1",
    )?;
    let mut rows = stmt.query(params![conv_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_draft(row)?)),
        None => Ok(None),
    }
}

pub fn list_all_drafts(conn: &Connection) -> Result<Vec<DraftRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT conv_id, content, reply_to_id, updated_at
         FROM drafts
         WHERE content != '' OR reply_to_id IS NOT NULL
         ORDER BY updated_at DESC",
    )?;
    collect_rows(stmt, [], map_draft)
}

pub fn delete_draft(conn: &Connection, conv_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute("DELETE FROM drafts WHERE conv_id = ?1", params![conv_id])?;
    Ok(changed > 0)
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
