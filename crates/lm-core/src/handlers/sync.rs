use std::sync::Arc;

use lm_crypto::verify_device_revocation;
use lm_net::{ControlHandshakeInfo, SendFileRequest};
use lm_proto::{
    CAP_BURN_MESSAGE, CAP_COLLAB_CARDS, CAP_INTERACTIVE_RAFFLE, CAP_MULTI_DEVICE_FILE_POLICY,
    CAP_MULTI_DEVICE_FILE_PULL, CAP_REACTIONS, DEFAULT_CHUNK_SIZE, MessageRecall, SyncBatch,
    SyncScope, UpdateAnnounce, UpdatePackageRequest, UpdateQuery, has_capability,
};
use lm_storage::{MessageRecord, MessageStatus, MessageType, TransferState};
use tracing::{debug, info, warn};

use crate::events::CoreEvent;
use crate::identity::{group_conv_id, id_to_hex};
use crate::raffle::extract_raffle_actions_since;
use crate::state::{
    SharedCoreState, build_file_transfer_meta_item, extract_card_actions_since,
    is_system_transfer_msg_id, push_file_transfer_meta_to_device,
    push_multi_device_file_policy_to_device,
};

pub(super) async fn handle_incoming_profile_sync(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    profile: lm_proto::ProfileSync,
) {
    if profile.validate().is_err() || profile.user_id != peer.peer_user_id {
        warn!("dropped invalid or mismatched ProfileSync");
        return;
    }

    match state.apply_incoming_profile_sync(&profile).await {
        Ok(outcome) => {
            if outcome.should_fetch_avatar {
                let st = Arc::clone(state);
                let peer_did = peer.peer_device_id;
                tokio::spawn(async move {
                    let _ = crate::engine::pull_peer_profile_inner(&st, peer_did, true).await;
                });
            }
        }
        Err(err) => {
            warn!(%err, "failed applying incoming ProfileSync");
        }
    }
}

pub(super) fn handle_incoming_update_announce(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    ann: UpdateAnnounce,
) {
    let Some(manifest) = ann.manifest else {
        return;
    };
    let result = {
        let mut mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.record_discovered_manifest(manifest, peer.peer_device_id)
    };
    match result {
        Ok(Some((verified_manifest, seeder_count))) => {
            info!(
                version = %verified_manifest.version,
                seeder_count,
                "discovered verified higher-version LAN release"
            );
            state.emit(CoreEvent::UpdateAvailable {
                manifest: verified_manifest,
                seeder_count,
            });
        }
        Ok(None) => {}
        Err(err) => {
            warn!(%err, "rejected untrusted or invalid LAN UpdateAnnounce");
        }
    }
}

pub(super) fn handle_incoming_update_query(
    state: &Arc<SharedCoreState>,
    query: UpdateQuery,
) -> Option<UpdateAnnounce> {
    if query.validate().is_err() {
        return None;
    }
    let manifest = {
        let mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.manifest_for_query(&query.target_platform, &query.current_version)
    };
    Some(UpdateAnnounce { manifest })
}

pub(super) async fn handle_incoming_update_package_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: UpdatePackageRequest,
) {
    if req.validate().is_err() {
        warn!("dropped invalid UpdatePackageRequest");
        return;
    }
    let shareable = {
        let mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.find_shareable_package(&req.version, &req.blake3_hash)
            .cloned()
    };
    let Some(release) = shareable else {
        debug!(version = %req.version, "no matching verified release package to seed");
        return;
    };

    let Ok(net) = state.net() else {
        return;
    };
    let target_did = peer.peer_device_id;
    let send_req = SendFileRequest {
        source_path: release.package_path,
        transfer_id: req.transfer_id.clone(),
        msg_id: format!("__limes_update__:{}", release.manifest.version),
        file_id: req.transfer_id,
        file_name: release.manifest.file_name,
        rel_path: String::new(),
        chunk_size: DEFAULT_CHUNK_SIZE,
        is_cas_media: false,
        mime_type: "application/x-limes-update".to_string(),
    };
    let version_log = release.manifest.version.clone();
    tokio::spawn(async move {
        match net.send_file_to_peer(target_did, send_req, |_| {}).await {
            Ok(res) => {
                info!(
                    version = %version_log,
                    size = res.total_size,
                    sent = res.bytes_sent,
                    resumed = res.resumed_bytes,
                    "completed P2P LAN update package seeding over Stream 0x02"
                );
            }
            Err(err) => {
                debug!(version = %version_log, %err, "P2P LAN update package seeding ended with error");
            }
        }
    });
}

// ---------------------------------------------------------------------------
// V1.1-B Shared Cabinet Read-Only Request Handlers
// ---------------------------------------------------------------------------

pub(super) async fn handle_incoming_sync_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: lm_proto::SyncRequest,
) -> Option<SyncBatch> {
    let limit = req.limit.clamp(1, 500) as usize;
    let since_ts = req.since_ts_ms as i64;
    let local_uid = state.local_user_id();

    match &req.scope {
        SyncScope::SelfAccount => {
            // Strict same-account verification: reject cross-user SyncScope::SelfAccount requests.
            if peer.peer_user_id != local_uid {
                warn!("rejected SyncRequest(SelfAccount) from different UserID");
                return None;
            }
            let rows = state
                .storage
                .list_all_messages_since(since_ts, limit + 1)
                .await
                .ok()?;
            let has_more = rows.len() > limit;
            let page: Vec<MessageRecord> = rows.into_iter().take(limit).collect();
            let next_since = page
                .last()
                .map(|m| m.created_at.max(0) as u64)
                .unwrap_or(req.since_ts_ms);

            let mut messages = Vec::with_capacity(page.len());
            let mut recalls = Vec::new();
            let can_burn = has_capability(peer.capability_flags, CAP_BURN_MESSAGE);
            for rec in &page {
                if !can_burn
                    && rec
                        .extra_json
                        .as_deref()
                        .and_then(crate::burn::BurnExtra::parse)
                        .is_some()
                {
                    continue;
                }
                if rec.status == MessageStatus::Recalled
                    && let Ok(sender_uid) = crate::identity::hex_to_id(&rec.sender_uid)
                {
                    recalls.push(MessageRecall {
                        msg_id: rec.msg_id.clone(),
                        conv_id: rec.conv_id.clone(),
                        sender_uid,
                        recalled_at_ms: rec.created_at.max(0) as u64,
                    });
                }
                if let Some(wire) = state.record_to_wire_message_with_cas(rec).await {
                    messages.push(wire);
                }
            }

            let receipt_rows = state
                .storage
                .list_read_receipts_since(None, since_ts, 500)
                .await
                .unwrap_or_default();
            let read_receipts = SharedCoreState::group_receipts_for_wire(receipt_rows);

            let reactions = if has_capability(peer.capability_flags, CAP_REACTIONS) {
                let reaction_rows = state
                    .storage
                    .list_reactions_since(None, since_ts, 500)
                    .await
                    .unwrap_or_default();
                SharedCoreState::reactions_for_wire(reaction_rows)
            } else {
                Vec::new()
            };

            let card_actions = if has_capability(peer.capability_flags, CAP_COLLAB_CARDS) {
                let card_rows = state
                    .storage
                    .list_messages_with_extra_json(None, 200)
                    .await
                    .unwrap_or_default();
                card_rows
                    .iter()
                    .flat_map(|m| extract_card_actions_since(m, since_ts))
                    .collect()
            } else {
                Vec::new()
            };

            let raffle_actions = if has_capability(peer.capability_flags, CAP_INTERACTIVE_RAFFLE) {
                let card_rows = state
                    .storage
                    .list_messages_with_extra_json(None, 200)
                    .await
                    .unwrap_or_default();
                card_rows
                    .iter()
                    .flat_map(|m| extract_raffle_actions_since(m, since_ts))
                    .collect()
            } else {
                Vec::new()
            };

            if has_capability(peer.capability_flags, CAP_MULTI_DEVICE_FILE_PULL)
                && peer.peer_device_id != state.local_device_id()
            {
                let mut file_meta_items = Vec::new();
                for rec in &page {
                    if !matches!(
                        rec.msg_type,
                        MessageType::File | MessageType::Image | MessageType::Folder
                    ) || is_system_transfer_msg_id(&rec.msg_id)
                    {
                        continue;
                    }
                    if let Ok(transfers) = state
                        .storage
                        .list_file_transfers_for_message(rec.msg_id.clone())
                        .await
                    {
                        for ft in transfers {
                            if ft.state == TransferState::Canceled
                                || is_system_transfer_msg_id(&ft.msg_id)
                            {
                                continue;
                            }
                            if let Some(item) =
                                build_file_transfer_meta_item(state, rec, &ft, None).await
                            {
                                file_meta_items.push(item);
                            }
                        }
                    }
                }
                if !file_meta_items.is_empty() {
                    let st_bg = Arc::clone(state);
                    let peer_did = peer.peer_device_id;
                    tokio::spawn(async move {
                        push_file_transfer_meta_to_device(st_bg, peer_did, file_meta_items).await;
                    });
                }
            }

            if has_capability(peer.capability_flags, CAP_MULTI_DEVICE_FILE_POLICY)
                && peer.peer_device_id != state.local_device_id()
            {
                let st_pol = Arc::clone(state);
                let peer_did = peer.peer_device_id;
                tokio::spawn(async move {
                    push_multi_device_file_policy_to_device(st_pol, peer_did).await;
                });
            }

            Some(SyncBatch {
                scope: req.scope,
                messages,
                read_receipts,
                recalls,
                has_more,
                next_since_ts_ms: next_since,
                reactions,
                card_actions,
                raffle_actions,
            })
        }
        SyncScope::Group { group_id } => {
            let members = state
                .storage
                .list_group_members(group_id.clone())
                .await
                .ok()?;
            let peer_uid_hex = id_to_hex(&peer.peer_user_id);
            if !members.iter().any(|m| m.user_id == peer_uid_hex) {
                warn!(%group_id, "rejected SyncRequest(Group) from non-member");
                return None;
            }
            let conv_id = group_conv_id(group_id);
            let rows = state
                .storage
                .list_messages_since(conv_id.clone(), since_ts, limit + 1)
                .await
                .ok()?;
            let has_more = rows.len() > limit;
            let page: Vec<MessageRecord> = rows.into_iter().take(limit).collect();
            let next_since = page
                .last()
                .map(|m| m.created_at.max(0) as u64)
                .unwrap_or(req.since_ts_ms);

            let mut messages = Vec::with_capacity(page.len());
            let mut recalls = Vec::new();
            let can_burn = has_capability(peer.capability_flags, CAP_BURN_MESSAGE);
            for rec in &page {
                if !can_burn
                    && rec
                        .extra_json
                        .as_deref()
                        .and_then(crate::burn::BurnExtra::parse)
                        .is_some()
                {
                    continue;
                }
                if rec.status == MessageStatus::Recalled
                    && let Ok(sender_uid) = crate::identity::hex_to_id(&rec.sender_uid)
                {
                    recalls.push(MessageRecall {
                        msg_id: rec.msg_id.clone(),
                        conv_id: rec.conv_id.clone(),
                        sender_uid,
                        recalled_at_ms: rec.created_at.max(0) as u64,
                    });
                }
                if let Some(wire) = state.record_to_wire_message_with_cas(rec).await {
                    messages.push(wire);
                }
            }

            let receipt_rows = state
                .storage
                .list_read_receipts_since(Some(conv_id.clone()), since_ts, 500)
                .await
                .unwrap_or_default();
            let read_receipts = SharedCoreState::group_receipts_for_wire(receipt_rows);

            let reactions = if has_capability(peer.capability_flags, CAP_REACTIONS) {
                let reaction_rows = state
                    .storage
                    .list_reactions_since(Some(conv_id.clone()), since_ts, 500)
                    .await
                    .unwrap_or_default();
                SharedCoreState::reactions_for_wire(reaction_rows)
            } else {
                Vec::new()
            };

            let card_actions = if has_capability(peer.capability_flags, CAP_COLLAB_CARDS) {
                let card_rows = state
                    .storage
                    .list_messages_with_extra_json(Some(conv_id.clone()), 200)
                    .await
                    .unwrap_or_default();
                card_rows
                    .iter()
                    .flat_map(|m| extract_card_actions_since(m, since_ts))
                    .collect()
            } else {
                Vec::new()
            };

            let raffle_actions = if has_capability(peer.capability_flags, CAP_INTERACTIVE_RAFFLE) {
                let card_rows = state
                    .storage
                    .list_messages_with_extra_json(Some(conv_id), 200)
                    .await
                    .unwrap_or_default();
                card_rows
                    .iter()
                    .flat_map(|m| extract_raffle_actions_since(m, since_ts))
                    .collect()
            } else {
                Vec::new()
            };

            Some(SyncBatch {
                scope: req.scope,
                messages,
                read_receipts,
                recalls,
                has_more,
                next_since_ts_ms: next_since,
                reactions,
                card_actions,
                raffle_actions,
            })
        }
    }
}

pub(super) async fn handle_incoming_device_revocation(
    state: &Arc<SharedCoreState>,
    _peer: &ControlHandshakeInfo,
    rev: lm_proto::DeviceRevocation,
) {
    let Ok(rev_uid) = verify_device_revocation(&rev) else {
        warn!("rejected DeviceRevocation with invalid user master signature");
        return;
    };

    // Strict ownership enforcement: an account master key may ONLY revoke its own devices.
    if rev.revoked_device_id == state.local_device_id() && rev_uid != state.local_user_id() {
        warn!("rejected cross-account DeviceRevocation targeting local device");
        return;
    }

    let revoked_did_hex = id_to_hex(&rev.revoked_device_id);
    let rev_uid_hex = id_to_hex(&rev_uid);
    let known_db_owner = state
        .storage
        .get_device(revoked_did_hex.clone())
        .await
        .ok()
        .flatten()
        .map(|d| d.user_id);
    let known_mem_owner = state.verified_user_for_device(&rev.revoked_device_id);

    if let Some(ref db_owner) = known_db_owner
        && *db_owner != rev_uid_hex
    {
        warn!(
            revoked_did = %revoked_did_hex,
            "rejected cross-account DeviceRevocation: issuer does not own device (db)"
        );
        return;
    }
    if let Some(mem_owner) = known_mem_owner
        && mem_owner != rev_uid
    {
        warn!(
            revoked_did = %revoked_did_hex,
            "rejected cross-account DeviceRevocation: issuer does not own device (verified map)"
        );
        return;
    }

    if known_db_owner.is_none() && known_mem_owner.is_none() {
        // Scope unknown-device revocations to `(rev_uid, revoked_device_id)` so an attacker
        // cannot pre-revoke another account's unseen device ID.
        state.record_pending_revocation(rev_uid, rev.revoked_device_id);
        return;
    }

    if let Ok(mut set) = state.revoked_devices.write() {
        set.insert(rev.revoked_device_id);
    }
    let _ = state.storage.revoke_device(revoked_did_hex).await;
    if rev_uid == state.local_user_id() {
        let _ = state.refresh_primary_device_flag().await;
    }
    state.emit(CoreEvent::DeviceRevoked {
        user_id: rev_uid,
        device_id: rev.revoked_device_id,
    });
}
