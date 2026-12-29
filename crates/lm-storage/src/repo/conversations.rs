use rusqlite::{Connection, params};

use super::{
    SHARE_CABINET_CONV_ID, collect_rows, map_conversation, map_draft, map_group, map_group_member,
};
use crate::StorageError;
use crate::models::{ConversationRecord, DraftRecord, GroupMemberRecord, GroupRecord};
// ---------------------------------------------------------------------------
// 3. Conversations
// ---------------------------------------------------------------------------

pub fn upsert_conversation(
    conn: &Connection,
    conv: &ConversationRecord,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO conversations (
            conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(conv_id) DO UPDATE SET
            conv_type = excluded.conv_type,
            title = excluded.title,
            is_pinned = excluded.is_pinned,
            is_muted = excluded.is_muted,
            unread_count = excluded.unread_count,
            last_msg_id = excluded.last_msg_id,
            last_msg_at = excluded.last_msg_at,
            is_hidden = excluded.is_hidden",
        params![
            conv.conv_id,
            conv.conv_type.as_str(),
            conv.title,
            i64::from(conv.is_pinned),
            i64::from(conv.is_muted),
            conv.unread_count,
            conv.last_msg_id,
            conv.last_msg_at,
            i64::from(conv.is_hidden),
        ],
    )?;
    Ok(())
}

pub fn get_conversation(
    conn: &Connection,
    conv_id: &str,
) -> Result<Option<ConversationRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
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
        "SELECT conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
         FROM conversations
         WHERE conv_id != ?1 AND is_hidden = 0
         ORDER BY is_pinned DESC, last_msg_at DESC",
    )?;
    collect_rows(stmt, params![SHARE_CABINET_CONV_ID], map_conversation)
}

pub fn list_all_conversations(conn: &Connection) -> Result<Vec<ConversationRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
         FROM conversations
         WHERE conv_id != ?1
         ORDER BY is_pinned DESC, last_msg_at DESC",
    )?;
    collect_rows(stmt, params![SHARE_CABINET_CONV_ID], map_conversation)
}

pub fn set_conversation_hidden(
    conn: &Connection,
    conv_id: &str,
    hidden: bool,
) -> Result<bool, StorageError> {
    let changed = if hidden {
        conn.execute(
            "UPDATE conversations SET is_hidden = 1, unread_count = 0 WHERE conv_id = ?1",
            params![conv_id],
        )?
    } else {
        conn.execute(
            "UPDATE conversations SET is_hidden = 0 WHERE conv_id = ?1",
            params![conv_id],
        )?
    };
    Ok(changed > 0)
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
    if conv_id.starts_with("grp:") {
        tx.execute(
            "DELETE FROM sync_cursors WHERE scope_id = ?1",
            params![conv_id],
        )?;
    }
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
            group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
            avatar_hash, description
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(group_id) DO UPDATE SET
            conv_id = excluded.conv_id,
            owner_uid = excluded.owner_uid,
            member_version = excluded.member_version,
            announcement = excluded.announcement,
            announcement_at = excluded.announcement_at,
            updated_at = excluded.updated_at,
            avatar_hash = excluded.avatar_hash,
            description = excluded.description",
        params![
            group.group_id,
            group.conv_id,
            group.owner_uid,
            group.member_version,
            group.announcement,
            group.announcement_at,
            group.updated_at,
            group.avatar_hash,
            group.description,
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

/// Atomically applies a group metadata snapshot inside a single serialized SQLite transaction,
/// enforcing ownership immutability, monotonic `(member_version, updated_at)` LWW, announcement
/// preservation, optional V2 profile field preservation (`preserve_v2_profile`), and optional
/// `conversations.title` update. Returns `Ok(Some(applied))` when applied, or `Ok(None)` when
/// skipped as stale/hijack.
#[allow(clippy::too_many_arguments)]
pub fn upsert_group_with_members_monotonic(
    conn: &mut Connection,
    group: &GroupRecord,
    members: &[GroupMemberRecord],
    conv_title: Option<&str>,
    preserve_v2_profile: bool,
    allow_equal_version_ts: bool,
) -> Result<Option<GroupRecord>, StorageError> {
    let tx = conn.transaction()?;
    let existing = {
        let mut stmt = tx.prepare(
            "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                    avatar_hash, description
             FROM groups WHERE group_id = ?1",
        )?;
        let mut rows = stmt.query(params![group.group_id])?;
        match rows.next()? {
            Some(row) => Some(map_group(row)?),
            None => None,
        }
    };

    let (merged_ann, merged_ann_at, merged_avatar, merged_desc) = if let Some(ex) = existing {
        if ex.owner_uid != group.owner_uid {
            return Ok(None);
        }
        let is_older = group.member_version < ex.member_version
            || (group.member_version == ex.member_version && group.updated_at < ex.updated_at);
        let is_equal =
            group.member_version == ex.member_version && group.updated_at == ex.updated_at;
        if is_older || (is_equal && !allow_equal_version_ts) {
            return Ok(None);
        }
        let (ann, ann_at) = if ex.announcement_at > group.announcement_at {
            (ex.announcement, ex.announcement_at)
        } else {
            (group.announcement.clone(), group.announcement_at)
        };
        let (avatar, desc) = if preserve_v2_profile {
            (ex.avatar_hash, ex.description)
        } else {
            (group.avatar_hash.clone(), group.description.clone())
        };
        (ann, ann_at, avatar, desc)
    } else {
        (
            group.announcement.clone(),
            group.announcement_at,
            group.avatar_hash.clone(),
            group.description.clone(),
        )
    };

    let applied = GroupRecord {
        group_id: group.group_id.clone(),
        conv_id: group.conv_id.clone(),
        owner_uid: group.owner_uid.clone(),
        member_version: group.member_version,
        announcement: merged_ann,
        announcement_at: merged_ann_at,
        updated_at: group.updated_at,
        avatar_hash: merged_avatar,
        description: merged_desc,
    };

    if let Some(title) = conv_title {
        tx.execute(
            "INSERT INTO conversations (
                conv_id, conv_type, title, is_pinned, is_muted, unread_count, last_msg_id, last_msg_at, is_hidden
            ) VALUES (?1, 'group', ?2, 0, 0, 0, NULL, ?3, 0)
            ON CONFLICT(conv_id) DO UPDATE SET
                title = excluded.title",
            params![applied.conv_id, title, applied.updated_at],
        )?;
    }

    tx.execute(
        "INSERT INTO groups (
            group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
            avatar_hash, description
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(group_id) DO UPDATE SET
            conv_id = excluded.conv_id,
            owner_uid = excluded.owner_uid,
            member_version = excluded.member_version,
            announcement = excluded.announcement,
            announcement_at = excluded.announcement_at,
            updated_at = excluded.updated_at,
            avatar_hash = excluded.avatar_hash,
            description = excluded.description",
        params![
            applied.group_id,
            applied.conv_id,
            applied.owner_uid,
            applied.member_version,
            applied.announcement,
            applied.announcement_at,
            applied.updated_at,
            applied.avatar_hash,
            applied.description,
        ],
    )?;

    tx.execute(
        "DELETE FROM group_members WHERE group_id = ?1",
        params![applied.group_id],
    )?;

    for member in members {
        tx.execute(
            "INSERT INTO group_members (group_id, user_id, role, joined_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                applied.group_id,
                member.user_id,
                member.role.as_str(),
                member.joined_at,
            ],
        )?;
    }

    tx.commit()?;
    Ok(Some(applied))
}

pub fn get_group(conn: &Connection, group_id: &str) -> Result<Option<GroupRecord>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                avatar_hash, description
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
        "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                avatar_hash, description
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
        "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                avatar_hash, description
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
                g.announcement_at, g.updated_at, g.avatar_hash, g.description, c.title
         FROM groups g
         INNER JOIN conversations c ON c.conv_id = g.conv_id
         WHERE c.title LIKE ?1 OR g.announcement LIKE ?1 OR g.description LIKE ?1
         ORDER BY c.last_msg_at DESC, g.updated_at DESC
         LIMIT ?2",
    )?;
    collect_rows(stmt, params![pattern, limit_i64], |row| {
        let group = map_group(row)?;
        let title: String = row.get(9)?;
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

pub fn list_all_group_members(conn: &Connection) -> Result<Vec<GroupMemberRecord>, StorageError> {
    let stmt = conn.prepare(
        "SELECT group_id, user_id, role, joined_at
         FROM group_members
         ORDER BY group_id ASC, CASE role WHEN 'owner' THEN 0 ELSE 1 END, joined_at ASC, user_id ASC",
    )?;
    collect_rows(stmt, [], map_group_member)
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

/// Atomically updates a group's conversation title and profile columns (`avatar_hash`,
/// `description`, `member_version`, `updated_at`) inside a single SQLite transaction.
#[allow(clippy::too_many_arguments)]
pub fn update_group_profile(
    conn: &mut Connection,
    group_id: &str,
    conv_id: &str,
    title: &str,
    description: &str,
    avatar_hash: Option<&str>,
    member_version: i64,
    updated_at: i64,
) -> Result<Option<GroupRecord>, StorageError> {
    let tx = conn.transaction()?;
    let changed = tx.execute(
        "UPDATE groups
         SET avatar_hash = ?1, description = ?2, member_version = ?3, updated_at = ?4
         WHERE group_id = ?5",
        params![
            avatar_hash,
            description,
            member_version,
            updated_at,
            group_id
        ],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    tx.execute(
        "UPDATE conversations SET title = ?1 WHERE conv_id = ?2",
        params![title, conv_id],
    )?;
    let rec = {
        let mut stmt = tx.prepare(
            "SELECT group_id, conv_id, owner_uid, member_version, announcement, announcement_at, updated_at,
                    avatar_hash, description
             FROM groups WHERE group_id = ?1",
        )?;
        let mut rows = stmt.query(params![group_id])?;
        match rows.next()? {
            Some(row) => Some(map_group(row)?),
            None => None,
        }
    };
    tx.commit()?;
    Ok(rec)
}

pub fn delete_group(conn: &Connection, group_id: &str) -> Result<bool, StorageError> {
    let changed = conn.execute("DELETE FROM groups WHERE group_id = ?1", params![group_id])?;
    Ok(changed > 0)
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
