//! SQLite CRUD repositories, FTS5 search, calendar date jump, and group read receipts.

mod conversations;
mod messages;
mod peers;
mod transfers;
mod workbench;

pub use conversations::*;
pub(crate) use messages::rebuild_fts_in_tx;
pub use messages::*;
pub use peers::*;
pub use transfers::*;
pub use workbench::*;

use rusqlite::Row;

use crate::StorageError;
use crate::models::{
    CasObjectRecord, ConversationRecord, ConversationType, DeliveryOutboxRecord, DeviceKind,
    DeviceRecord, DraftRecord, FileTransferRecord, GroupMemberRecord, GroupRecord, MessageRecord,
    MessageStatus, MessageType, PeerRecord, ReadReceiptRecord, SyncCursorRecord, TransferDirection,
    TransferState,
};

/// Hidden system conversation ID used solely as the foreign-key anchor for Shared Cabinet
/// (`V1.1-B`) `file_transfers` records so they integrate cleanly into Transfer Center without
/// requiring a schema migration or polluting chat conversations/search/sync.
pub const SHARE_CABINET_CONV_ID: &str = "__share_cabinet__";

// ---------------------------------------------------------------------------
// Row mappers
// ---------------------------------------------------------------------------

pub(super) fn map_peer(row: &Row<'_>) -> Result<PeerRecord, StorageError> {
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

pub(super) fn map_device(row: &Row<'_>) -> Result<DeviceRecord, StorageError> {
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

pub(super) fn map_conversation(row: &Row<'_>) -> Result<ConversationRecord, StorageError> {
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
        is_hidden: row.get::<_, i64>(8)? != 0,
    })
}

pub(super) fn map_group(row: &Row<'_>) -> Result<GroupRecord, StorageError> {
    Ok(GroupRecord {
        group_id: row.get(0)?,
        conv_id: row.get(1)?,
        owner_uid: row.get(2)?,
        member_version: row.get(3)?,
        announcement: row.get(4)?,
        announcement_at: row.get(5)?,
        updated_at: row.get(6)?,
        avatar_hash: row.get(7)?,
        description: row.get(8)?,
    })
}

pub(super) fn map_group_member(row: &Row<'_>) -> Result<GroupMemberRecord, StorageError> {
    let role_raw: String = row.get(2)?;
    Ok(GroupMemberRecord {
        group_id: row.get(0)?,
        user_id: row.get(1)?,
        role: crate::models::GroupRole::from_db(&role_raw)?,
        joined_at: row.get(3)?,
    })
}

pub(super) fn map_message(row: &Row<'_>) -> Result<MessageRecord, StorageError> {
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

pub(super) fn map_file_transfer(row: &Row<'_>) -> Result<FileTransferRecord, StorageError> {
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

pub(super) fn map_outbox(row: &Row<'_>) -> Result<DeliveryOutboxRecord, StorageError> {
    Ok(DeliveryOutboxRecord {
        msg_id: row.get(0)?,
        target_user_id: row.get(1)?,
        attempts: row.get(2)?,
        next_retry_at: row.get(3)?,
        created_at: row.get(4)?,
    })
}

pub(super) fn map_cas_object(row: &Row<'_>) -> Result<CasObjectRecord, StorageError> {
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

pub(super) fn map_sync_cursor(row: &Row<'_>) -> Result<SyncCursorRecord, StorageError> {
    Ok(SyncCursorRecord {
        scope_id: row.get(0)?,
        last_msg_ts: row.get(1)?,
        updated_at: row.get(2)?,
    })
}

pub(super) fn map_draft(row: &Row<'_>) -> Result<DraftRecord, StorageError> {
    Ok(DraftRecord {
        conv_id: row.get(0)?,
        content: row.get(1)?,
        reply_to_id: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

pub(super) fn map_read_receipt(row: &Row<'_>) -> Result<ReadReceiptRecord, StorageError> {
    Ok(ReadReceiptRecord {
        msg_id: row.get(0)?,
        user_id: row.get(1)?,
        read_at: row.get(2)?,
    })
}

pub(super) fn collect_rows<T>(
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
