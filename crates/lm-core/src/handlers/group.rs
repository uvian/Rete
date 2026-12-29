use std::sync::Arc;
use std::time::Duration;

use lm_crypto::{blake3_hash, ct_eq_hash, verify_group_meta_sync, verify_group_meta_sync_v2};
use lm_net::ControlHandshakeInfo;
use lm_proto::{CAP_GROUP_PROFILE, ControlFrame, GroupAvatarRequest, MAX_GROUP_AVATAR_BYTES};
use lm_storage::{
    GroupMemberRecord, GroupRecord, GroupRole, MessageRecord, MessageStatus, MessageType,
    cas_object_path,
};
use tracing::{debug, warn};

use crate::events::CoreEvent;
use crate::identity::{group_conv_id, hex_to_id, id_to_hex, now_unix_ms};
use crate::state::{SharedCoreState, detect_strict_image_mime};

fn is_cas_file_present(state: &SharedCoreState, hash_hex: &str) -> bool {
    cas_object_path(&state.storage.layout().cas_dir(), hash_hex)
        .map(|p| p.is_file())
        .unwrap_or(false)
}

async fn validate_and_store_group_avatar(
    state: &SharedCoreState,
    expected_hash: &[u8; 32],
    bytes: &[u8],
    now_ms: i64,
) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_GROUP_AVATAR_BYTES {
        warn!("rejected GroupMetaSyncV2 avatar_bytes with invalid length");
        return None;
    }
    let actual = blake3_hash(bytes);
    if !ct_eq_hash(&actual, expected_hash) {
        warn!("rejected GroupMetaSyncV2 avatar_bytes with mismatched BLAKE3 digest");
        return None;
    }
    let Some(mime) = detect_strict_image_mime(bytes) else {
        warn!("rejected GroupMetaSyncV2 avatar_bytes with unsupported image magic");
        return None;
    };
    state
        .storage
        .put_cas_object(bytes.to_vec(), mime.to_string(), true, now_ms)
        .await
        .ok()
        .map(|(rec, _)| rec.hash)
}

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
    // Preserve V2 profile fields (`avatar_hash`, `description`) when merging a legacy V1 frame.
    let preserved_avatar_hash = existing_group.as_ref().and_then(|g| g.avatar_hash.clone());
    let preserved_description = existing_group
        .as_ref()
        .map(|g| g.description.clone())
        .unwrap_or_default();

    let conv_id = group_conv_id(&meta.group_id);
    let owner_hex = id_to_hex(&meta.owner_uid);
    let incoming_ver_i64 = i64::try_from(meta.member_version).unwrap_or(i64::MAX);
    let incoming_updated_i64 = i64::try_from(meta.updated_at_ms).unwrap_or(i64::MAX);
    let group_rec = GroupRecord {
        group_id: meta.group_id.clone(),
        conv_id,
        owner_uid: owner_hex.clone(),
        member_version: incoming_ver_i64,
        announcement: meta.announcement.clone(),
        announcement_at: incoming_ann_at,
        updated_at: incoming_updated_i64,
        avatar_hash: preserved_avatar_hash,
        description: preserved_description,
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

    if let Ok(Some(applied)) = state
        .storage
        .upsert_group_with_members_monotonic(
            group_rec,
            member_records,
            Some(meta.group_name.clone()),
            true,
            false,
        )
        .await
    {
        if let Ok(mut cache) = state.group_meta_cache.write() {
            cache.insert(meta.group_id.clone(), meta.clone());
        }
        state.emit(CoreEvent::GroupUpdated {
            group: applied,
            members: meta.members,
        });
    }
}

async fn apply_fetched_group_avatar_reply(
    state: &Arc<SharedCoreState>,
    group_id: &str,
    expected_hash: &[u8; 32],
    reply: lm_proto::GroupMetaSyncV2,
) {
    if reply.group_id != group_id || reply.avatar_hash.as_ref() != Some(expected_hash) {
        warn!(group_id, "dropped mismatched GroupAvatarRequest reply");
        return;
    }
    let Ok((owner_uid, signer_did)) = verify_group_meta_sync_v2(&reply) else {
        warn!(
            group_id,
            "rejected GroupAvatarRequest reply with invalid signature"
        );
        return;
    };
    if state.is_device_revoked_for_user(&owner_uid, &signer_did) {
        warn!(
            group_id,
            "rejected GroupAvatarRequest reply signed by revoked device"
        );
        return;
    }
    if let Some(known_pk) = state.user_pk_for(&owner_uid)
        && known_pk != reply.signer_cert.user_pk
    {
        warn!(
            group_id,
            "rejected GroupAvatarRequest reply with mismatched owner key"
        );
        return;
    }
    let Some(existing) = state
        .storage
        .get_group(group_id.to_string())
        .await
        .ok()
        .flatten()
    else {
        return;
    };
    if existing.owner_uid != id_to_hex(&owner_uid) {
        warn!(
            group_id,
            "rejected GroupAvatarRequest reply attempting ownership hijack"
        );
        return;
    }
    let expected_hex = id_to_hex(expected_hash);
    if existing.avatar_hash.as_deref() != Some(expected_hex.as_str()) {
        return;
    }
    let Some(bytes) = reply.avatar_bytes.as_deref() else {
        return;
    };
    let now_ms = now_unix_ms() as i64;
    if validate_and_store_group_avatar(state, expected_hash, bytes, now_ms)
        .await
        .is_some()
    {
        let members = state
            .storage
            .list_group_members(group_id.to_string())
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|m| hex_to_id(&m.user_id).ok())
            .collect();
        state.emit(CoreEvent::GroupUpdated {
            group: existing,
            members,
        });
    }
}

fn spawn_fetch_group_avatar(
    state: &Arc<SharedCoreState>,
    peer_device_id: [u8; 32],
    group_id: String,
    expected_hash: [u8; 32],
) {
    let Ok(net) = state.net() else {
        return;
    };
    let st_fetch = Arc::clone(state);
    tokio::spawn(async move {
        let req = GroupAvatarRequest {
            group_id: group_id.clone(),
            expected_hash,
        };
        if let Some(ControlFrame::GroupMetaSyncV2(reply)) = tokio::time::timeout(
            Duration::from_millis(5000),
            net.send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_GROUP_PROFILE,
                ControlFrame::GroupAvatarRequest(req),
                true,
            ),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
        {
            apply_fetched_group_avatar_reply(&st_fetch, &group_id, &expected_hash, *reply).await;
        }
    });
}

pub(super) async fn handle_incoming_group_meta_v2(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    meta: lm_proto::GroupMetaSyncV2,
) {
    let (owner_uid, signer_did) = match verify_group_meta_sync_v2(&meta) {
        Ok(ids) => ids,
        Err(err) => {
            warn!(group_id = %meta.group_id, %err, "rejected invalid GroupMetaSyncV2");
            return;
        }
    };

    if state.is_device_revoked_for_user(&owner_uid, &signer_did) {
        warn!(group_id = %meta.group_id, "rejected GroupMetaSyncV2 signed by revoked device");
        return;
    }

    if let Some(known_pk) = state.user_pk_for(&owner_uid)
        && known_pk != meta.signer_cert.user_pk
    {
        warn!(
            group_id = %meta.group_id,
            "rejected GroupMetaSyncV2 whose signer_cert user_pk mismatches known owner key"
        );
        return;
    }

    let now_ms = now_unix_ms() as i64;
    let _ = state
        .record_verified_peer_cert(&meta.signer_cert, None, now_ms)
        .await;

    let existing_group = state
        .storage
        .get_group(meta.group_id.clone())
        .await
        .ok()
        .flatten();
    let incoming_owner_hex = id_to_hex(&owner_uid);
    let incoming_ver_i64 = i64::try_from(meta.member_version).unwrap_or(i64::MAX);
    let incoming_updated_i64 = i64::try_from(meta.updated_at_ms).unwrap_or(i64::MAX);
    let avatar_hash_hex = meta.avatar_hash.map(|h| id_to_hex(&h));

    if let Some(existing) = &existing_group {
        if incoming_owner_hex != existing.owner_uid {
            warn!(
                group_id = %meta.group_id,
                expected_owner = %existing.owner_uid,
                incoming_owner = %incoming_owner_hex,
                "rejected GroupMetaSyncV2 attempting to hijack group ownership"
            );
            return;
        }

        if incoming_ver_i64 < existing.member_version
            || (incoming_ver_i64 == existing.member_version
                && incoming_updated_i64 < existing.updated_at)
        {
            debug!(
                group_id = %meta.group_id,
                incoming_ver = incoming_ver_i64,
                existing_ver = existing.member_version,
                "ignoring stale GroupMetaSyncV2 snapshot"
            );
            return;
        }

        if incoming_ver_i64 == existing.member_version
            && incoming_updated_i64 == existing.updated_at
        {
            // Fill missing avatar bytes for the current version (response to `GroupAvatarRequest`).
            if let (Some(expected_hash), Some(hash_hex), Some(bytes)) = (
                meta.avatar_hash.as_ref(),
                avatar_hash_hex.as_deref(),
                meta.avatar_bytes.as_deref(),
            ) && existing.avatar_hash.as_deref() == Some(hash_hex)
                && !is_cas_file_present(state, hash_hex)
                && validate_and_store_group_avatar(state, expected_hash, bytes, now_ms)
                    .await
                    .is_some()
            {
                let members = state
                    .storage
                    .list_group_members(meta.group_id.clone())
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|m| hex_to_id(&m.user_id).ok())
                    .collect();
                state.emit(CoreEvent::GroupUpdated {
                    group: existing.clone(),
                    members,
                });
                return;
            }

            let cache_matches_current = state
                .group_meta_v2_cache
                .read()
                .ok()
                .and_then(|c| c.get(&meta.group_id).cloned())
                .is_some_and(|cached| {
                    cached.member_version == meta.member_version
                        && cached.updated_at_ms == meta.updated_at_ms
                });
            if cache_matches_current {
                if let (Some(expected_hash), Some(hash_hex)) =
                    (meta.avatar_hash, avatar_hash_hex.as_deref())
                    && !is_cas_file_present(state, hash_hex)
                {
                    spawn_fetch_group_avatar(
                        state,
                        peer.peer_device_id,
                        meta.group_id.clone(),
                        expected_hash,
                    );
                }
                debug!(
                    group_id = %meta.group_id,
                    incoming_ver = incoming_ver_i64,
                    "ignoring duplicate GroupMetaSyncV2 snapshot"
                );
                return;
            }
        }
    }

    let mut stored_avatar_now = false;
    if let (Some(expected_hash), Some(bytes)) =
        (meta.avatar_hash.as_ref(), meta.avatar_bytes.as_deref())
    {
        stored_avatar_now = validate_and_store_group_avatar(state, expected_hash, bytes, now_ms)
            .await
            .is_some();
    }

    let incoming_ann_at = i64::try_from(meta.announcement_at_ms).unwrap_or(i64::MAX);
    let allow_equal_v2_upgrade = existing_group.as_ref().is_some_and(|existing| {
        incoming_ver_i64 == existing.member_version && incoming_updated_i64 == existing.updated_at
    });
    let conv_id = group_conv_id(&meta.group_id);
    let group_rec = GroupRecord {
        group_id: meta.group_id.clone(),
        conv_id,
        owner_uid: incoming_owner_hex.clone(),
        member_version: incoming_ver_i64,
        announcement: meta.announcement.clone(),
        announcement_at: incoming_ann_at,
        updated_at: incoming_updated_i64,
        avatar_hash: avatar_hash_hex.clone(),
        description: meta.description.clone(),
    };

    let member_records: Vec<GroupMemberRecord> = meta
        .members
        .iter()
        .map(|uid| {
            let uid_hex = id_to_hex(uid);
            GroupMemberRecord {
                group_id: meta.group_id.clone(),
                role: if uid_hex == incoming_owner_hex {
                    GroupRole::Owner
                } else {
                    GroupRole::Member
                },
                user_id: uid_hex,
                joined_at: incoming_updated_i64,
            }
        })
        .collect();

    if let Ok(Some(applied)) = state
        .storage
        .upsert_group_with_members_monotonic(
            group_rec,
            member_records,
            Some(meta.group_name.clone()),
            false,
            allow_equal_v2_upgrade,
        )
        .await
    {
        if let Ok(mut cache) = state.group_meta_v2_cache.write() {
            cache.insert(meta.group_id.clone(), meta.without_avatar_bytes());
        }
        state.emit(CoreEvent::GroupUpdated {
            group: applied,
            members: meta.members.clone(),
        });

        if !stored_avatar_now
            && let (Some(expected_hash), Some(hash_hex)) =
                (meta.avatar_hash, avatar_hash_hex.as_deref())
            && !is_cas_file_present(state, hash_hex)
        {
            spawn_fetch_group_avatar(state, peer.peer_device_id, meta.group_id, expected_hash);
        }
    }
}

pub(super) async fn handle_incoming_group_avatar_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: GroupAvatarRequest,
) -> Option<lm_proto::GroupMetaSyncV2> {
    if req.validate().is_err() {
        warn!("dropped invalid GroupAvatarRequest");
        return None;
    }

    let group = state
        .storage
        .get_group(req.group_id.clone())
        .await
        .ok()
        .flatten()?;

    let peer_uid_hex = id_to_hex(&peer.peer_user_id);
    let is_same_account = peer.peer_user_id == state.local_user_id();
    if !is_same_account {
        let members = state
            .storage
            .list_group_members(req.group_id.clone())
            .await
            .ok()?;
        if !members.iter().any(|m| m.user_id == peer_uid_hex) {
            warn!(group_id = %req.group_id, "rejected GroupAvatarRequest from non-member");
            return None;
        }
    }

    let expected_hex = id_to_hex(&req.expected_hash);
    if group.avatar_hash.as_deref() != Some(expected_hex.as_str()) {
        return None;
    }

    let now_ms = now_unix_ms() as i64;
    let (_, bytes) = state
        .storage
        .get_cas_object(expected_hex, now_ms)
        .await
        .ok()
        .flatten()?;
    if bytes.is_empty() || bytes.len() > MAX_GROUP_AVATAR_BYTES {
        return None;
    }
    if !ct_eq_hash(&blake3_hash(&bytes), &req.expected_hash) {
        return None;
    }

    let cached = state
        .group_meta_v2_cache
        .read()
        .ok()
        .and_then(|c| c.get(&req.group_id).cloned());
    let mut meta = match cached {
        Some(m) if m.avatar_hash == Some(req.expected_hash) => m,
        _ if group.owner_uid == id_to_hex(&state.local_user_id()) => {
            crate::engine::build_signed_group_meta_v2_from_storage(state, &req.group_id, false)
                .await?
        }
        _ => return None,
    };

    if meta.avatar_hash != Some(req.expected_hash) {
        return None;
    }
    meta.avatar_bytes = Some(bytes);
    Some(meta)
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
