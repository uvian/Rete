use std::sync::Arc;

use lm_crypto::verify_group_meta_sync;
use lm_net::ControlHandshakeInfo;
use lm_storage::{
    ConversationRecord, ConversationType, GroupMemberRecord, GroupRecord, GroupRole, MessageRecord,
    MessageStatus, MessageType,
};
use tracing::{debug, warn};

use crate::events::CoreEvent;
use crate::identity::{group_conv_id, id_to_hex, now_unix_ms};
use crate::state::SharedCoreState;

pub(super) async fn handle_incoming_group_meta(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    meta: lm_proto::GroupMetaSync,
) {
    let owner_pk = if meta.owner_uid == peer.peer_user_id {
        Some(peer.peer_cert.user_pk)
    } else {
        state.user_pk_for(&meta.owner_uid)
    };

    let Some(owner_pk) = owner_pk else {
        warn!(group_id = %meta.group_id, "cannot verify GroupMetaSync: unknown owner user_pk");
        return;
    };
    if let Err(err) = verify_group_meta_sync(&meta, &owner_pk) {
        warn!(group_id = %meta.group_id, %err, "rejected GroupMetaSync with invalid owner signature");
        return;
    }

    let existing_group = state
        .storage
        .get_group(meta.group_id.clone())
        .await
        .ok()
        .flatten();
    if let Some(existing) = &existing_group {
        let incoming_owner_hex = id_to_hex(&meta.owner_uid);
        if incoming_owner_hex != existing.owner_uid {
            warn!(
                group_id = %meta.group_id,
                expected_owner = %existing.owner_uid,
                incoming_owner = %incoming_owner_hex,
                "rejected GroupMetaSync attempting to hijack group ownership"
            );
            return;
        }
        let incoming_ver = i64::try_from(meta.member_version).unwrap_or(i64::MAX);
        let incoming_updated = i64::try_from(meta.updated_at_ms).unwrap_or(i64::MAX);
        if incoming_ver < existing.member_version
            || (incoming_ver == existing.member_version && incoming_updated <= existing.updated_at)
        {
            debug!(
                group_id = %meta.group_id,
                incoming_ver,
                existing_ver = existing.member_version,
                "ignoring stale GroupMetaSync snapshot"
            );
            return;
        }
    }

    let incoming_ann_at = i64::try_from(meta.announcement_at_ms).unwrap_or(i64::MAX);
    let (merged_announcement, merged_announcement_at) = match &existing_group {
        Some(existing) if existing.announcement_at > incoming_ann_at => {
            (existing.announcement.clone(), existing.announcement_at)
        }
        _ => (meta.announcement.clone(), incoming_ann_at),
    };

    let conv_id = group_conv_id(&meta.group_id);
    let now_ms = now_unix_ms() as i64;
    let existing_conv = state
        .storage
        .get_conversation(conv_id.clone())
        .await
        .ok()
        .flatten();
    let _ = state
        .storage
        .upsert_conversation(ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: ConversationType::Group,
            title: meta.group_name.clone(),
            is_pinned: existing_conv.as_ref().is_some_and(|c| c.is_pinned),
            is_muted: existing_conv.as_ref().is_some_and(|c| c.is_muted),
            unread_count: existing_conv.as_ref().map_or(0, |c| c.unread_count),
            last_msg_id: existing_conv.as_ref().and_then(|c| c.last_msg_id.clone()),
            last_msg_at: existing_conv.as_ref().map_or(now_ms, |c| c.last_msg_at),
            is_hidden: existing_conv.as_ref().is_some_and(|c| c.is_hidden),
        })
        .await;

    let owner_hex = id_to_hex(&meta.owner_uid);
    let incoming_ver_i64 = i64::try_from(meta.member_version).unwrap_or(i64::MAX);
    let incoming_updated_i64 = i64::try_from(meta.updated_at_ms).unwrap_or(i64::MAX);
    let group_rec = GroupRecord {
        group_id: meta.group_id.clone(),
        conv_id,
        owner_uid: owner_hex.clone(),
        member_version: incoming_ver_i64,
        announcement: merged_announcement,
        announcement_at: merged_announcement_at,
        updated_at: incoming_updated_i64,
    };

    let member_records: Vec<GroupMemberRecord> = meta
        .members
        .iter()
        .map(|uid| {
            let uid_hex = id_to_hex(uid);
            GroupMemberRecord {
                group_id: meta.group_id.clone(),
                role: if uid_hex == owner_hex {
                    GroupRole::Owner
                } else {
                    GroupRole::Member
                },
                user_id: uid_hex,
                joined_at: incoming_updated_i64,
            }
        })
        .collect();

    if state
        .storage
        .upsert_group_with_members(group_rec.clone(), member_records)
        .await
        .is_ok()
    {
        if let Ok(mut cache) = state.group_meta_cache.write() {
            cache.insert(meta.group_id.clone(), meta.clone());
        }
        state.emit(CoreEvent::GroupUpdated {
            group: group_rec,
            members: meta.members,
        });
    }
}

pub(super) async fn handle_incoming_group_announcement(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    ann: lm_proto::GroupAnnouncement,
) {
    if ann.validate().is_err() || ann.publisher_uid != peer.peer_user_id {
        warn!("dropped invalid or spoofed GroupAnnouncement");
        return;
    }

    let Ok(Some(group)) = state.storage.get_group(ann.group_id.clone()).await else {
        debug!(group_id = %ann.group_id, "ignoring announcement for unknown group");
        return;
    };
    let members = state
        .storage
        .list_group_members(ann.group_id.clone())
        .await
        .unwrap_or_default();
    let pub_hex = id_to_hex(&ann.publisher_uid);
    if !members.iter().any(|m| m.user_id == pub_hex) {
        warn!(group_id = %ann.group_id, "rejected GroupAnnouncement from non-member");
        return;
    }

    let now_ms = now_unix_ms() as i64;
    let ann_at = ann.announcement_at_ms as i64;
    if ann_at >= group.announcement_at {
        let _ = state
            .storage
            .update_group_announcement(
                ann.group_id.clone(),
                ann.announcement.clone(),
                ann_at,
                now_ms,
            )
            .await;
    }

    // Persist linked announcement message so members can send ReadReceipts and track read/unread lists.
    let conv_id = group_conv_id(&ann.group_id);
    let _ = state.ensure_conversation_for_id(&conv_id, now_ms).await;
    let sort_ts = state.next_sort_ts(&conv_id, now_ms).await;
    let linked_msg = MessageRecord {
        msg_id: ann.msg_id.clone(),
        conv_id: conv_id.clone(),
        sender_uid: pub_hex,
        sender_did: id_to_hex(&peer.peer_device_id),
        msg_type: MessageType::System,
        content: format!("[群公告] {}", ann.announcement),
        reply_to_id: None,
        status: MessageStatus::Delivered,
        created_at: ann_at,
        sort_ts,
        extra_json: None,
    };
    let _ = state.storage.insert_message(linked_msg, None).await;

    state.emit(CoreEvent::GroupAnnouncementUpdated {
        group_id: ann.group_id,
        msg_id: ann.msg_id,
        publisher_uid: ann.publisher_uid,
        announcement: ann.announcement,
        announcement_at_ms: ann_at,
    });
}
