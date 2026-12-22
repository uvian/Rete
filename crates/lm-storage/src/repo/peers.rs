use rusqlite::{Connection, OptionalExtension, params};

use super::{collect_rows, map_device, map_peer};
use crate::StorageError;
use crate::models::{DeviceRecord, PeerRecord};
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
