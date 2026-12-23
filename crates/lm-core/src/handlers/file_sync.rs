use std::path::{Path, PathBuf};
use std::sync::Arc;

use lm_net::{
    ControlHandshakeInfo, FileOfferDecision, FileOfferPolicy, FilePolicyFuture, SendFileRequest,
    TransferStopToken,
};
use lm_proto::{
    DEFAULT_CHUNK_SIZE, DeviceId, FileOffer, FilePullRequest, FilePullResponse, FileRejectReason,
    FileTransferClaimSync, FileTransferMetaSync, MAX_CHUNK_SIZE, MultiDeviceFileMode,
    MultiDeviceFilePolicySync, ShareErrorCode, ShareListRequest, ShareListResponse,
    ShareMetaRequest, ShareMetaResponse, SharePullRequest, SharePullResponse, ShareSearchRequest,
    ShareSearchResponse, UserId,
};
use lm_storage::{
    FileTransferRecord, MessageRecord, MessageStatus, MessageType, ShareCabinetConfig,
    ShareVisibility, TransferDirection, TransferState, sanitize_sender_name,
};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::events::CoreEvent;
use crate::identity::{SELF_CONV_ID, dm_conv_id, hex_to_id, id_to_hex, now_unix_ms};
use crate::share::{
    list_sandboxed_dir_sync, resolve_sandboxed_file_sync, search_sandboxed_dir_sync,
    verify_share_passcode,
};
use crate::state::{
    AuthorizedPullMatch, PendingTransferEntry, SharedCoreState, build_file_transfer_meta_item,
    is_device_auto_receive_enabled, is_system_transfer_msg_id, policy_tie_key,
    policy_wire_to_config, push_file_transfer_meta_to_own_devices,
    push_multi_device_file_policy_to_device,
};

pub(crate) async fn is_peer_allowed_for_cabinet(
    state: &Arc<SharedCoreState>,
    peer_user_id: UserId,
    cabinet: &ShareCabinetConfig,
) -> bool {
    if peer_user_id == state.local_user_id() {
        return true;
    }
    if state.is_user_blocked(&peer_user_id) {
        return false;
    }
    match cabinet.visibility {
        ShareVisibility::AllPeers => true,
        ShareVisibility::SelectedTargets => {
            let peer_uid_hex = id_to_hex(&peer_user_id);
            if cabinet
                .allowed_user_ids
                .iter()
                .any(|u| u.eq_ignore_ascii_case(&peer_uid_hex))
            {
                return true;
            }
            for gid in &cabinet.allowed_group_ids {
                if let Ok(members) = state.storage.list_group_members(gid.clone()).await
                    && members
                        .iter()
                        .any(|m| m.user_id.eq_ignore_ascii_case(&peer_uid_hex))
                {
                    return true;
                }
            }
            false
        }
    }
}

async fn authorize_share_cabinet_request(
    state: &Arc<SharedCoreState>,
    peer_user_id: UserId,
    share_id: &str,
    passcode: Option<&str>,
) -> Result<ShareCabinetConfig, ShareErrorCode> {
    let cabinet_cfg = {
        let mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let Some(rt) = mgr.find_local(share_id) else {
            return Err(ShareErrorCode::NotFound);
        };
        if !rt.config.enabled {
            return Err(ShareErrorCode::Paused);
        }
        rt.config.clone()
    };

    if !is_peer_allowed_for_cabinet(state, peer_user_id, &cabinet_cfg).await {
        return Err(ShareErrorCode::AccessDenied);
    }

    if let Some(stored_hash) = cabinet_cfg.passcode_hash.as_deref() {
        let now = std::time::Instant::now();
        // Hold the mutex across check -> constant-time verify -> record to prevent concurrent
        // streams from bypassing SHARE_PASSCODE_MAX_FAILURES via a TOCTOU race.
        let mut mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(retry_after_secs) = mgr.rate_limiter.check_locked(peer_user_id, share_id, now) {
            return Err(ShareErrorCode::RateLimited { retry_after_secs });
        }
        let Some(candidate) = passcode.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(ShareErrorCode::AuthRequired);
        };
        if !verify_share_passcode(candidate, stored_hash) {
            if let Some(retry_after_secs) =
                mgr.rate_limiter.record_failure(peer_user_id, share_id, now)
            {
                return Err(ShareErrorCode::RateLimited { retry_after_secs });
            }
            return Err(ShareErrorCode::InvalidPasscode);
        }
        mgr.rate_limiter.record_success(peer_user_id, share_id);
    }

    Ok(cabinet_cfg)
}

pub(super) async fn handle_incoming_share_meta_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: ShareMetaRequest,
) -> ShareMetaResponse {
    if req.validate().is_err() {
        return ShareMetaResponse {
            cabinets: Vec::new(),
        };
    }

    let snapshot = {
        let mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets.clone()
    };

    let mut visible = Vec::new();
    for rt in snapshot {
        if !rt.config.enabled || !rt.root_available || !rt.config.root_path.is_dir() {
            continue;
        }
        if let Some(filter_id) = req.share_id.as_deref()
            && rt.config.share_id != filter_id
        {
            continue;
        }
        if is_peer_allowed_for_cabinet(state, peer.peer_user_id, &rt.config).await {
            visible.push(rt.to_summary());
        }
    }

    ShareMetaResponse { cabinets: visible }
}

pub(super) fn handle_incoming_share_meta_push(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    resp: ShareMetaResponse,
) {
    if resp.validate().is_err() {
        warn!("dropped invalid pushed ShareMetaResponse");
        return;
    }
    let changed = {
        let mut mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.update_remote_cabinets(peer.peer_device_id, resp.cabinets)
    };
    if changed {
        state.emit(CoreEvent::RemoteShareCabinetsUpdated);
    }
}

pub(super) async fn handle_incoming_share_list_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: ShareListRequest,
) -> ShareListResponse {
    if req.validate().is_err() {
        return ShareListResponse {
            share_id: req.share_id,
            rel_path: String::new(),
            entries: Vec::new(),
            truncated: false,
            error: Some(ShareErrorCode::InvalidPath),
        };
    }

    let cabinet = match authorize_share_cabinet_request(
        state,
        peer.peer_user_id,
        &req.share_id,
        req.passcode.as_deref(),
    )
    .await
    {
        Ok(c) => c,
        Err(code) => {
            return ShareListResponse {
                share_id: req.share_id,
                rel_path: req.rel_path,
                entries: Vec::new(),
                truncated: false,
                error: Some(code),
            };
        }
    };

    let root = cabinet.root_path.clone();
    let rel = req.rel_path.clone();
    let list_res = tokio::task::spawn_blocking(move || list_sandboxed_dir_sync(&root, &rel)).await;
    match list_res {
        Ok(Ok((canonical_rel, entries, truncated))) => ShareListResponse {
            share_id: req.share_id,
            rel_path: canonical_rel,
            entries,
            truncated,
            error: None,
        },
        Ok(Err(code)) => ShareListResponse {
            share_id: req.share_id,
            rel_path: req.rel_path,
            entries: Vec::new(),
            truncated: false,
            error: Some(code),
        },
        Err(_) => ShareListResponse {
            share_id: req.share_id,
            rel_path: req.rel_path,
            entries: Vec::new(),
            truncated: false,
            error: Some(ShareErrorCode::InternalError),
        },
    }
}

pub(super) async fn handle_incoming_share_search_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: ShareSearchRequest,
) -> ShareSearchResponse {
    if req.validate().is_err() {
        return ShareSearchResponse {
            share_id: req.share_id,
            query: req.query,
            entries: Vec::new(),
            truncated: false,
            error: Some(ShareErrorCode::InvalidPath),
        };
    }

    let cabinet = match authorize_share_cabinet_request(
        state,
        peer.peer_user_id,
        &req.share_id,
        req.passcode.as_deref(),
    )
    .await
    {
        Ok(c) => c,
        Err(code) => {
            return ShareSearchResponse {
                share_id: req.share_id,
                query: req.query,
                entries: Vec::new(),
                truncated: false,
                error: Some(code),
            };
        }
    };

    let root = cabinet.root_path.clone();
    let base_rel = req.base_rel_path.clone();
    let query_bg = req.query.clone();
    let limit = req.limit.clamp(1, 200) as usize;
    let search_res = tokio::task::spawn_blocking(move || {
        search_sandboxed_dir_sync(&root, &base_rel, &query_bg, limit)
    })
    .await;

    match search_res {
        Ok(Ok((entries, truncated))) => ShareSearchResponse {
            share_id: req.share_id,
            query: req.query,
            entries,
            truncated,
            error: None,
        },
        Ok(Err(code)) => ShareSearchResponse {
            share_id: req.share_id,
            query: req.query,
            entries: Vec::new(),
            truncated: false,
            error: Some(code),
        },
        Err(_) => ShareSearchResponse {
            share_id: req.share_id,
            query: req.query,
            entries: Vec::new(),
            truncated: false,
            error: Some(ShareErrorCode::InternalError),
        },
    }
}

pub(super) async fn handle_incoming_share_pull_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: SharePullRequest,
) -> SharePullResponse {
    if req.validate().is_err() {
        return SharePullResponse {
            share_id: req.share_id,
            rel_path: req.rel_path,
            transfer_id: req.transfer_id,
            accepted: false,
            file_name: String::new(),
            file_size: 0,
            error: Some(ShareErrorCode::InvalidPath),
        };
    }

    let cabinet = match authorize_share_cabinet_request(
        state,
        peer.peer_user_id,
        &req.share_id,
        req.passcode.as_deref(),
    )
    .await
    {
        Ok(c) => c,
        Err(code) => {
            return SharePullResponse {
                share_id: req.share_id,
                rel_path: req.rel_path,
                transfer_id: req.transfer_id,
                accepted: false,
                file_name: String::new(),
                file_size: 0,
                error: Some(code),
            };
        }
    };

    let root = cabinet.root_path.clone();
    let rel = req.rel_path.clone();
    let resolved =
        tokio::task::spawn_blocking(move || resolve_sandboxed_file_sync(&root, &rel)).await;

    let (canon_file_path, file_name, canonical_rel, file_size) = match resolved {
        Ok(Ok(info)) => info,
        Ok(Err(code)) => {
            return SharePullResponse {
                share_id: req.share_id,
                rel_path: req.rel_path,
                transfer_id: req.transfer_id,
                accepted: false,
                file_name: String::new(),
                file_size: 0,
                error: Some(code),
            };
        }
        Err(_) => {
            return SharePullResponse {
                share_id: req.share_id,
                rel_path: req.rel_path,
                transfer_id: req.transfer_id,
                accepted: false,
                file_name: String::new(),
                file_size: 0,
                error: Some(ShareErrorCode::InternalError),
            };
        }
    };

    let Ok(net) = state.net() else {
        return SharePullResponse {
            share_id: req.share_id,
            rel_path: canonical_rel,
            transfer_id: req.transfer_id,
            accepted: false,
            file_name: String::new(),
            file_size: 0,
            error: Some(ShareErrorCode::InternalError),
        };
    };

    let safe_cabinet_folder = sanitize_sender_name(&cabinet.name);
    let wire_rel_path = format!("{safe_cabinet_folder}/{canonical_rel}");
    let target_did = peer.peer_device_id;
    let transfer_id_clone = req.transfer_id.clone();
    let file_name_clone = file_name.clone();

    let send_req = SendFileRequest {
        source_path: canon_file_path,
        transfer_id: transfer_id_clone.clone(),
        msg_id: format!("__limes_share__:{transfer_id_clone}"),
        file_id: transfer_id_clone.clone(),
        file_name: file_name_clone.clone(),
        rel_path: wire_rel_path,
        chunk_size: DEFAULT_CHUNK_SIZE,
        is_cas_media: false,
        mime_type: "application/octet-stream".to_string(),
    };

    tokio::spawn(async move {
        match net.send_file_to_peer(target_did, send_req, |_| {}).await {
            Ok(res) => {
                info!(
                    transfer_id = %res.transfer_id,
                    file = %res.file_name,
                    size = res.total_size,
                    sent = res.bytes_sent,
                    resumed = res.resumed_bytes,
                    "completed Shared Cabinet read-only file stream over Stream 0x02"
                );
            }
            Err(err) => {
                debug!(
                    transfer_id = %transfer_id_clone,
                    file = %file_name_clone,
                    %err,
                    "Shared Cabinet read-only file stream ended with error"
                );
            }
        }
    });

    SharePullResponse {
        share_id: req.share_id,
        rel_path: canonical_rel,
        transfer_id: req.transfer_id,
        accepted: true,
        file_name,
        file_size,
        error: None,
    }
}

/// Handles an incoming `ControlFrame::FileTransferMetaSync` (gated by `CAP_MULTI_DEVICE_FILE_PULL`).
///
/// Enforces strict same-account authentication (`peer_user_id == local_user_id` and
/// `peer_device_id != local_device_id`), validates every metadata item, ensures conversation and
/// parent message existence without overwriting local history, and inserts `PendingManual` receive
/// cards idempotently without disturbing active or completed transfers.
pub(super) async fn handle_incoming_file_transfer_meta_sync(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    sync: FileTransferMetaSync,
) {
    if peer.peer_user_id != state.local_user_id() || peer.peer_device_id == state.local_device_id()
    {
        warn!(
            peer_uid = %id_to_hex(&peer.peer_user_id),
            "rejected FileTransferMetaSync from cross-account or self device"
        );
        return;
    }

    if let Err(err) = sync.validate() {
        warn!(%err, "dropped invalid FileTransferMetaSync frame");
        return;
    }

    const RECENT_FILE_META_WINDOW_MS: i64 = 10 * 60_000;

    for item in sync.items {
        if is_system_transfer_msg_id(&item.msg_id) {
            continue;
        }
        let now_ms = now_unix_ms() as i64;
        let created_at = if item.created_at_ms > 0 {
            i64::try_from(item.created_at_ms).unwrap_or(i64::MAX)
        } else {
            now_ms
        };
        let is_historical_meta = item.created_at_ms > 0
            && now_ms.saturating_sub(created_at) > RECENT_FILE_META_WINDOW_MS;
        let ensure_ts = if is_historical_meta {
            created_at
        } else {
            now_ms
        };
        if let Err(err) = state
            .ensure_conversation_for_id(&item.conv_id, ensure_ts)
            .await
        {
            warn!(%err, conv_id = %item.conv_id, "failed ensuring conversation for FileTransferMetaSync");
            continue;
        }

        let existing_msg = match state.storage.get_message(item.msg_id.clone()).await {
            Ok(m) => m,
            Err(err) => {
                warn!(%err, msg_id = %item.msg_id, "failed querying message for FileTransferMetaSync");
                continue;
            }
        };
        let mut newly_inserted_msg: Option<MessageRecord> = None;
        let mut healed_msg: Option<MessageRecord> = None;
        let sender_uid_hex = id_to_hex(&item.sender_uid);
        match existing_msg {
            None => {
                let msg_type = if item.rel_path.is_empty() {
                    MessageType::File
                } else {
                    MessageType::Folder
                };
                let sort_ts = if is_historical_meta {
                    created_at
                } else {
                    state.next_sort_ts(&item.conv_id, now_ms).await
                };
                let msg_record = MessageRecord {
                    msg_id: item.msg_id.clone(),
                    conv_id: item.conv_id.clone(),
                    sender_uid: sender_uid_hex.clone(),
                    sender_did: id_to_hex(&item.sender_did),
                    msg_type,
                    content: item.file_name.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at,
                    sort_ts,
                    extra_json: None,
                };
                match state
                    .storage
                    .insert_message(msg_record.clone(), Some(item.file_name.clone()))
                    .await
                {
                    Ok(true) => {
                        if is_historical_meta {
                            state.observe_conv_sort_ts(&item.conv_id, sort_ts);
                        }
                        newly_inserted_msg = Some(msg_record);
                    }
                    Ok(false) => {
                        if let Ok(true) = state
                            .storage
                            .heal_placeholder_file_message(
                                item.msg_id.clone(),
                                item.conv_id.clone(),
                                sender_uid_hex,
                            )
                            .await
                        {
                            healed_msg = Some(msg_record);
                        }
                    }
                    Err(err) => {
                        warn!(%err, msg_id = %item.msg_id, "failed inserting message for FileTransferMetaSync");
                        continue;
                    }
                }
            }
            Some(mut msg) => {
                match state
                    .storage
                    .heal_placeholder_file_message(
                        item.msg_id.clone(),
                        item.conv_id.clone(),
                        sender_uid_hex.clone(),
                    )
                    .await
                {
                    Ok(true) => {
                        msg.conv_id = item.conv_id.clone();
                        msg.sender_uid = sender_uid_hex;
                        healed_msg = Some(msg);
                    }
                    Ok(false) => {}
                    Err(err) => {
                        warn!(%err, msg_id = %item.msg_id, "failed healing placeholder message for FileTransferMetaSync");
                    }
                }
            }
        }

        let mut emitted_file_offer_pending = false;
        match state
            .storage
            .get_file_transfer(item.transfer_id.clone())
            .await
        {
            Ok(Some(mut existing)) => {
                // Never disturb Done/Transferring/Queued/Paused/Send state or local_path.
                // Skip updating active Transferring/Queued rows to avoid racing chunk progress writes.
                let mut metadata_updated = false;
                let is_pending_manual = existing.direction == TransferDirection::Recv
                    && existing.state == TransferState::PendingManual;
                if !matches!(
                    existing.state,
                    TransferState::Transferring | TransferState::Queued
                ) {
                    if existing.blake3_hash.is_none()
                        && let Some(hash) = item.blake3_hash
                    {
                        existing.blake3_hash = Some(id_to_hex(&hash));
                        metadata_updated = true;
                    }
                    if existing.total_size == 0 && item.total_size > 0 {
                        existing.total_size = item.total_size;
                        metadata_updated = true;
                    }
                    if metadata_updated
                        && let Err(err) = state.storage.upsert_file_transfer(existing.clone()).await
                    {
                        warn!(%err, transfer_id = %item.transfer_id, "failed updating metadata on existing file transfer");
                    }
                }
                if is_pending_manual
                    && (metadata_updated || !state.is_transfer_active(&item.transfer_id))
                    && state.own_non_revoked_device_count().await >= 3
                {
                    let policy = state.get_multi_device_file_policy();
                    if policy.mode == MultiDeviceFileMode::PrimaryDevice {
                        let effective_primary = state.resolve_effective_primary_device().await;
                        let is_local_primary = effective_primary == Some(state.local_device_id());
                        let allow_auto_receive = is_device_auto_receive_enabled(
                            &policy,
                            &state.local_device_id(),
                            is_local_primary,
                        );
                        if allow_auto_receive
                            && existing.total_size <= state.auto_accept_threshold_bytes()
                        {
                            let st_pull = Arc::clone(state);
                            let tid = item.transfer_id.clone();
                            tokio::spawn(async move {
                                if let Err(err) =
                                    crate::engine::request_incoming_file_auto(&st_pull, tid.clone())
                                        .await
                                {
                                    debug!(
                                        transfer_id = %tid,
                                        %err,
                                        "fallback auto-pull from existing PendingManual FileTransferMetaSync failed"
                                    );
                                }
                            });
                        }
                    }
                }
            }
            Ok(None) => {
                let blake3_hex = item.blake3_hash.map(|h| id_to_hex(&h));
                let rec = FileTransferRecord {
                    transfer_id: item.transfer_id.clone(),
                    msg_id: item.msg_id.clone(),
                    direction: TransferDirection::Recv,
                    peer_did: id_to_hex(&item.origin_peer_did),
                    file_name: item.file_name.clone(),
                    rel_path: item.rel_path.clone(),
                    total_size: item.total_size,
                    chunk_size: item.chunk_size,
                    blake3_hash: blake3_hex.clone(),
                    local_path: String::new(),
                    chunk_bitmap: Vec::new(),
                    transferred: 0,
                    state: TransferState::PendingManual,
                    updated_at: created_at,
                    has_remote_copy: false,
                };
                if let Err(err) = state.storage.upsert_file_transfer(rec).await {
                    warn!(%err, transfer_id = %item.transfer_id, "failed inserting pending_manual card from FileTransferMetaSync");
                } else {
                    let device_count = state.own_non_revoked_device_count().await;
                    let emit_offer = |should_prompt: bool| {
                        state.emit(CoreEvent::FileOfferPending {
                            transfer_id: item.transfer_id.clone(),
                            msg_id: item.msg_id.clone(),
                            peer_user_id: Some(item.sender_uid),
                            peer_device_id: item.origin_peer_did,
                            file_name: item.file_name.clone(),
                            rel_path: item.rel_path.clone(),
                            total_size: item.total_size,
                            blake3_hash: blake3_hex.clone().unwrap_or_default(),
                            should_prompt,
                        });
                    };
                    if device_count >= 3 {
                        let policy = state.get_multi_device_file_policy();
                        let is_claimed = state.is_transfer_claimed(&item.transfer_id);
                        match policy.mode {
                            MultiDeviceFileMode::AskAll => {
                                if !is_claimed {
                                    emit_offer(true);
                                    emitted_file_offer_pending = true;
                                } else if newly_inserted_msg.is_none() && healed_msg.is_none() {
                                    emit_offer(false);
                                    emitted_file_offer_pending = true;
                                }
                            }
                            MultiDeviceFileMode::PrimaryDevice => {
                                let effective_primary =
                                    state.resolve_effective_primary_device().await;
                                let is_local_primary =
                                    effective_primary == Some(state.local_device_id());
                                let allow_auto_receive = is_device_auto_receive_enabled(
                                    &policy,
                                    &state.local_device_id(),
                                    is_local_primary,
                                );
                                if allow_auto_receive {
                                    if item.total_size <= state.auto_accept_threshold_bytes() {
                                        let st_pull = Arc::clone(state);
                                        let tid = item.transfer_id.clone();
                                        tokio::spawn(async move {
                                            if let Err(err) =
                                                crate::engine::request_incoming_file_auto(
                                                    &st_pull,
                                                    tid.clone(),
                                                )
                                                .await
                                            {
                                                debug!(
                                                    transfer_id = %tid,
                                                    %err,
                                                    "auto-pull from FileTransferMetaSync failed"
                                                );
                                            }
                                        });
                                        if newly_inserted_msg.is_none() && healed_msg.is_none() {
                                            emit_offer(false);
                                            emitted_file_offer_pending = true;
                                        }
                                    } else {
                                        emit_offer(true);
                                        emitted_file_offer_pending = true;
                                    }
                                } else if newly_inserted_msg.is_none() && healed_msg.is_none() {
                                    emit_offer(false);
                                    emitted_file_offer_pending = true;
                                }
                            }
                        }
                    } else {
                        // <= 2 devices: keep Step 1 silent card sync event without forcing popup.
                        emit_offer(false);
                        emitted_file_offer_pending = true;
                    }
                }
            }
            Err(err) => {
                warn!(%err, transfer_id = %item.transfer_id, "failed querying file transfer for FileTransferMetaSync");
            }
        }

        if !is_historical_meta
            && (newly_inserted_msg.is_some() || healed_msg.is_some())
            && item.sender_uid != state.local_user_id()
            && item.conv_id != lm_storage::SHARE_CABINET_CONV_ID
        {
            let _ = state
                .storage
                .increment_unread(item.conv_id.clone(), 1)
                .await;
        }

        // Avoid emitting both FileOfferPending and MessageReceived for the same item, since
        // desktop treats both as separate OS notifications for colleague files and both desktop
        // and Android already refresh conversations/messages on FileOfferPending.
        if !emitted_file_offer_pending && let Some(message) = newly_inserted_msg.or(healed_msg) {
            state.emit(CoreEvent::MessageReceived {
                message,
                is_auto_reply: false,
            });
        }
    }
}

/// Handles an incoming `ControlFrame::MultiDeviceFilePolicySync` (gated by
/// `CAP_MULTI_DEVICE_FILE_POLICY`) with strict same-account authentication and deterministic LWW
/// convergence.
pub(super) async fn handle_incoming_multi_device_file_policy_sync(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    sync: MultiDeviceFilePolicySync,
) {
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid || peer.peer_device_id == state.local_device_id() {
        warn!(
            peer_uid = %id_to_hex(&peer.peer_user_id),
            "rejected MultiDeviceFilePolicySync from cross-account or self device"
        );
        return;
    }
    if let Err(err) = sync.validate() {
        warn!(%err, "dropped invalid MultiDeviceFilePolicySync frame");
        return;
    }

    let incoming = policy_wire_to_config(&sync, &local_uid, |u, d| {
        state.is_device_revoked_for_user(u, d)
    });

    enum PolicySyncAction {
        Apply,
        PushBack,
        Equal,
    }

    let (action, applied_policy) = {
        let mut guard = match state.multi_device_file_policy.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let local_key = (guard.updated_at_ms, policy_tie_key(&guard));
        let incoming_key = (incoming.updated_at_ms, policy_tie_key(&incoming));
        if incoming_key > local_key {
            *guard = incoming.clone();
            (PolicySyncAction::Apply, Some(incoming))
        } else if incoming_key < local_key {
            (PolicySyncAction::PushBack, None)
        } else {
            (PolicySyncAction::Equal, None)
        }
    };

    if let Some(policy) = applied_policy {
        if let Ok(mut cfg) = state.storage.load_config() {
            cfg.multi_device_file = policy.clone();
            if let Err(err) = state.storage.save_config(&cfg) {
                warn!(%err, "failed persisting synced multi_device_file policy");
            }
        }
        let effective_primary_device_id = state.refresh_primary_device_flag().await;
        state.emit(CoreEvent::MultiDeviceFilePolicyUpdated {
            policy,
            effective_primary_device_id,
        });
    } else {
        // Refresh even on equal/older timestamps because handle_control_frame just persisted the
        // peer's verified DeviceCert (which may affect earliest-desktop primary election).
        let _ = state.refresh_primary_device_flag().await;
        if matches!(action, PolicySyncAction::PushBack) {
            let st_bg = Arc::clone(state);
            let peer_did = peer.peer_device_id;
            tokio::spawn(async move {
                push_multi_device_file_policy_to_device(st_bg, peer_did).await;
            });
        }
    }
    let _ = action;
}

/// Handles an incoming `ControlFrame::FileTransferClaimSync` (gated by
/// `CAP_MULTI_DEVICE_FILE_POLICY`) with strict same-account authentication.
pub(super) async fn handle_incoming_file_transfer_claim_sync(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    claim: FileTransferClaimSync,
) {
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid || peer.peer_device_id == state.local_device_id() {
        warn!(
            peer_uid = %id_to_hex(&peer.peer_user_id),
            "rejected FileTransferClaimSync from cross-account or self device"
        );
        return;
    }
    if let Err(err) = claim.validate() {
        warn!(%err, "dropped invalid FileTransferClaimSync frame");
        return;
    }
    if claim.claimed_by_device_id != peer.peer_device_id
        || state.is_device_revoked_for_user(&local_uid, &claim.claimed_by_device_id)
    {
        warn!(
            transfer_id = %claim.transfer_id,
            "rejected FileTransferClaimSync with mismatched or revoked claimed_by_device_id"
        );
        return;
    }

    let newly_claimed = state.record_transfer_claimed(
        &claim.transfer_id,
        claim.claimed_by_device_id,
        claim.completed,
        claim.updated_at_ms,
    );
    if claim.completed
        && let Err(err) = state
            .storage
            .mark_transfer_has_remote_copy(claim.transfer_id.clone(), now_unix_ms() as i64)
            .await
    {
        warn!(%err, transfer_id = %claim.transfer_id, "failed marking has_remote_copy from claim sync");
    }
    if newly_claimed {
        state.emit(CoreEvent::FileOfferDismissed {
            transfer_id: claim.transfer_id,
            claimed_by_device_id: claim.claimed_by_device_id,
        });
    }
}

/// Handles an incoming `ControlFrame::FilePullRequest` (gated by `CAP_ON_DEMAND_FILE_PULL`).
///
/// Allows two categories of non-system local records:
/// 1. Outbound `Send` records (non-canceled, strictly authorized requester).
/// 2. Same-account completed inbound `Recv` + `Done` records (`peer_user_id == local_user_id`
///    and `peer_device_id != local_device_id`), enabling own-device seeding even when the
///    original sender is offline.
///
/// Any `Recv` or already-`Done` record is served strictly read-only via
/// `net.send_file_to_peer_with_stop` under a per-`(transfer_id, target_did)` stop key so puller
/// disconnects, pauses, or cancellations never mutate this node's local transfer state machine.
pub(super) async fn handle_incoming_file_pull_request(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    req: FilePullRequest,
) -> FilePullResponse {
    if req.validate().is_err() || req.transfer_id != req.transfer_id.trim() {
        return FilePullResponse::Rejected {
            transfer_id: req.transfer_id,
            reason: "无效的文件拉取请求".to_string(),
        };
    }

    let rec_opt = match state
        .storage
        .get_file_transfer(req.transfer_id.clone())
        .await
    {
        Ok(r) => r,
        Err(err) => {
            warn!(%err, transfer_id = %req.transfer_id, "failed reading transfer record for FilePullRequest");
            return FilePullResponse::Rejected {
                transfer_id: req.transfer_id,
                reason: "发送端读取传输记录失败".to_string(),
            };
        }
    };

    let Some(rec) = rec_opt else {
        return FilePullResponse::Rejected {
            transfer_id: req.transfer_id,
            reason: "发送端未找到该文件传输记录".to_string(),
        };
    };

    if is_system_transfer_msg_id(&rec.msg_id) {
        return FilePullResponse::Rejected {
            transfer_id: req.transfer_id,
            reason: "该传输记录不支持按需拉取".to_string(),
        };
    }

    match rec.direction {
        TransferDirection::Send => {
            if rec.state == TransferState::Canceled {
                return FilePullResponse::Rejected {
                    transfer_id: req.transfer_id,
                    reason: "发送端已取消该文件传输".to_string(),
                };
            }
            if !is_requester_authorized_for_transfer(state, peer, &rec).await {
                warn!(
                    transfer_id = %req.transfer_id,
                    peer_uid = %id_to_hex(&peer.peer_user_id),
                    "rejected unauthorized FilePullRequest"
                );
                return FilePullResponse::Rejected {
                    transfer_id: req.transfer_id,
                    reason: "无权拉取该文件".to_string(),
                };
            }
        }
        TransferDirection::Recv => {
            if rec.state != TransferState::Done {
                return FilePullResponse::Rejected {
                    transfer_id: req.transfer_id,
                    reason: "该设备尚未接收完成该文件".to_string(),
                };
            }
            if peer.peer_user_id != state.local_user_id()
                || peer.peer_device_id == state.local_device_id()
            {
                warn!(
                    transfer_id = %req.transfer_id,
                    peer_uid = %id_to_hex(&peer.peer_user_id),
                    "rejected unauthorized cross-account or self FilePullRequest for Recv record"
                );
                return FilePullResponse::Rejected {
                    transfer_id: req.transfer_id,
                    reason: "无权拉取该文件".to_string(),
                };
            }
        }
    }

    let source_path = PathBuf::from(&rec.local_path);
    let file_len = match if rec.local_path.trim().is_empty() {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "empty local_path",
        ))
    } else {
        tokio::fs::metadata(&source_path).await
    } {
        Ok(meta) if meta.is_file() => meta.len(),
        _ => {
            let reason = if rec.direction == TransferDirection::Recv {
                "该设备上的本地文件已移动或删除"
            } else {
                "发送端原文件已移动或删除"
            };
            return FilePullResponse::Rejected {
                transfer_id: req.transfer_id,
                reason: reason.to_string(),
            };
        }
    };

    let peer_did_hex = id_to_hex(&peer.peer_device_id);
    let read_only_serve = rec.direction == TransferDirection::Recv
        || rec.state == TransferState::Done
        || (rec.direction == TransferDirection::Send
            && !rec.peer_did.eq_ignore_ascii_case(&peer_did_hex));
    let stop_key = if read_only_serve {
        format!(
            "serve:{}:{}",
            rec.transfer_id,
            id_to_hex(&peer.peer_device_id)
        )
    } else {
        rec.transfer_id.clone()
    };

    let Some(stop_token) = state.try_register_transfer_stop(stop_key.clone()) else {
        return FilePullResponse::Rejected {
            transfer_id: req.transfer_id,
            reason: "该文件正在传输中，请稍候".to_string(),
        };
    };
    let stop_guard =
        crate::engine::SendStopGuard::new(Arc::clone(state), stop_key, stop_token.clone());

    let Ok(net) = state.net() else {
        return FilePullResponse::Rejected {
            transfer_id: req.transfer_id,
            reason: "发送端网络引擎未就绪".to_string(),
        };
    };

    let transfer_id = rec.transfer_id.clone();
    let file_name = rec.file_name.clone();
    let chunk_size = rec.chunk_size.clamp(1, MAX_CHUNK_SIZE);
    let msg_id = rec.msg_id.clone();
    let rel_path = rec.rel_path.clone();
    let target_did = peer.peer_device_id;

    if read_only_serve {
        let is_send_record = rec.direction == TransferDirection::Send;
        let state_bg = Arc::clone(state);
        tokio::spawn(async move {
            let _guard = stop_guard;
            let send_req = SendFileRequest {
                source_path,
                transfer_id: transfer_id.clone(),
                msg_id,
                file_id: transfer_id.clone(),
                file_name,
                rel_path,
                chunk_size,
                is_cas_media: false,
                mime_type: "application/octet-stream".to_string(),
            };
            match net
                .send_file_to_peer_with_stop(target_did, send_req, Some(stop_token), |_| {})
                .await
            {
                Ok(_) => {
                    if is_send_record {
                        let _ = state_bg
                            .storage
                            .mark_transfer_has_remote_copy(transfer_id, now_unix_ms() as i64)
                            .await;
                    }
                }
                Err(err) => {
                    debug!(
                        transfer_id = %transfer_id,
                        target_did = %id_to_hex(&target_did),
                        %err,
                        "read-only FilePullRequest serving ended with error"
                    );
                }
            }
        });
    } else {
        let state_bg = Arc::clone(state);
        tokio::spawn(async move {
            let _guard = stop_guard;
            let job = crate::state::QueuedSendJob {
                transfer_id,
                msg_id,
                target_device_id: target_did,
                source_path,
                file_name,
                rel_path,
                total_size: file_len,
                chunk_size,
                mime_type: "application/octet-stream".to_string(),
                is_cas_media: false,
            };
            crate::engine::run_outbound_send_job_with_token(
                &state_bg,
                job,
                false,
                Some(stop_token),
            )
            .await;
        });
    }

    FilePullResponse::Accepted {
        transfer_id: rec.transfer_id,
        file_name: rec.file_name,
        total_size: file_len,
    }
}

async fn is_requester_authorized_for_transfer(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    rec: &FileTransferRecord,
) -> bool {
    if peer.peer_user_id == state.local_user_id() && peer.peer_device_id != state.local_device_id()
    {
        return true;
    }

    let peer_did_hex = id_to_hex(&peer.peer_device_id);
    if rec.peer_did.eq_ignore_ascii_case(&peer_did_hex) {
        return true;
    }

    let peer_uid_hex = id_to_hex(&peer.peer_user_id);
    if let Ok(Some(target_dev)) = state.storage.get_device(rec.peer_did.clone()).await
        && target_dev.user_id.eq_ignore_ascii_case(&peer_uid_hex)
    {
        return true;
    }

    if !rec.msg_id.trim().is_empty()
        && let Ok(Some(msg)) = state.storage.get_message(rec.msg_id.clone()).await
    {
        if msg.conv_id == SELF_CONV_ID {
            return peer.peer_user_id == state.local_user_id();
        }
        if let Some(target_uid_hex) = msg.conv_id.strip_prefix("dm:")
            && target_uid_hex.eq_ignore_ascii_case(&peer_uid_hex)
        {
            return true;
        }
        if let Some(group_id) = msg.conv_id.strip_prefix("grp:")
            && let Ok(members) = state.storage.list_group_members(group_id.to_string()).await
            && members
                .iter()
                .any(|m| m.user_id.eq_ignore_ascii_case(&peer_uid_hex))
        {
            return true;
        }
    }

    false
}

// ---------------------------------------------------------------------------
// 5. FileOfferPolicy (Stream 0x02 Blocklist + Threshold pending_manual)
// ---------------------------------------------------------------------------

pub struct CoreFileOfferPolicy {
    state: Arc<SharedCoreState>,
}

impl CoreFileOfferPolicy {
    pub fn new(state: Arc<SharedCoreState>) -> Self {
        Self { state }
    }
}

impl FileOfferPolicy for CoreFileOfferPolicy {
    fn check_peer_allowed(&self, peer_device_id: DeviceId) -> Result<(), FileRejectReason> {
        if self.state.is_device_revoked(&peer_device_id) {
            return Err(FileRejectReason::Blocked);
        }
        if let Some(uid) = self.state.user_for_device(&peer_device_id)
            && self.state.is_user_blocked(&uid)
        {
            return Err(FileRejectReason::Blocked);
        }
        Ok(())
    }

    fn decide_offer<'a>(
        &'a self,
        peer_device_id: DeviceId,
        offer: &'a FileOffer,
        default_final_path: &'a Path,
        is_resumed: bool,
    ) -> FilePolicyFuture<'a, FileOfferDecision> {
        let state = Arc::clone(&self.state);
        let offer = offer.clone();
        let default_path = default_final_path.to_path_buf();

        Box::pin(async move {
            if offer.msg_id.starts_with("__limes_update__:") {
                let mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                return mgr.decide_incoming_update_offer(peer_device_id, &offer);
            }

            if offer.msg_id.starts_with("__limes_share__:") {
                let mut mgr = match state.share_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                return mgr.decide_incoming_share_offer(peer_device_id, &offer);
            }

            let offer_hash_hex = id_to_hex(&offer.blake3_file_hash);
            match state.take_authorized_pull_for_offer(
                &offer.transfer_id,
                peer_device_id,
                offer.size,
                &offer_hash_hex,
            ) {
                AuthorizedPullMatch::Matched(custom_save_path) => {
                    return FileOfferDecision::Accept {
                        custom_final_path: if is_resumed { None } else { custom_save_path },
                    };
                }
                AuthorizedPullMatch::Mismatch => {
                    warn!(
                        transfer_id = %offer.transfer_id,
                        "rejected FileOffer whose size or BLAKE3 hash did not match authorized pull"
                    );
                    return FileOfferDecision::Reject {
                        reason: FileRejectReason::IoError,
                        detail: "offered file metadata did not match authorized pull request"
                            .to_string(),
                    };
                }
                AuthorizedPullMatch::NotAuthorized => {}
            }

            if is_resumed {
                return FileOfferDecision::Accept {
                    custom_final_path: None,
                };
            }

            let threshold = state.auto_accept_threshold_bytes();
            if offer.size <= threshold {
                return FileOfferDecision::Accept {
                    custom_final_path: None,
                };
            }

            // Exceeds desktop/Android auto-accept threshold: persist `pending_manual` metadata card
            // and notify UI/CLI.
            let now_ms = now_unix_ms() as i64;
            let peer_uid = match state.user_for_device(&peer_device_id) {
                Some(uid) => Some(uid),
                None => state
                    .storage
                    .get_device(id_to_hex(&peer_device_id))
                    .await
                    .ok()
                    .flatten()
                    .and_then(|d| hex_to_id(&d.user_id).ok()),
            };
            let peer_did_hex = id_to_hex(&peer_device_id);
            let blake3_hex = id_to_hex(&offer.blake3_file_hash);

            let local_uid = state.local_user_id();
            let conv_id = match peer_uid {
                Some(uid) if uid == local_uid => SELF_CONV_ID.to_string(),
                Some(uid) => dm_conv_id(&uid),
                None => format!("dm:{peer_did_hex}"),
            };
            let _ = state.ensure_conversation_for_id(&conv_id, now_ms).await;
            let sender_uid_hex = peer_uid
                .map(|u| id_to_hex(&u))
                .unwrap_or_else(|| peer_did_hex.clone());
            let mut inserted_or_healed = false;
            if state
                .storage
                .get_message(offer.msg_id.clone())
                .await
                .ok()
                .flatten()
                .is_none()
            {
                let sort_ts = state.next_sort_ts(&conv_id, now_ms).await;
                if let Ok(true) = state
                    .storage
                    .insert_message(
                        MessageRecord {
                            msg_id: offer.msg_id.clone(),
                            conv_id: conv_id.clone(),
                            sender_uid: sender_uid_hex,
                            sender_did: peer_did_hex.clone(),
                            msg_type: if offer.rel_path.is_empty() {
                                MessageType::File
                            } else {
                                MessageType::Folder
                            },
                            content: offer.file_name.clone(),
                            reply_to_id: None,
                            status: MessageStatus::Delivered,
                            created_at: now_ms,
                            sort_ts,
                            extra_json: None,
                        },
                        Some(offer.file_name.clone()),
                    )
                    .await
                {
                    inserted_or_healed = true;
                }
            } else if peer_uid.is_some()
                && let Ok(true) = state
                    .storage
                    .heal_placeholder_file_message(
                        offer.msg_id.clone(),
                        conv_id.clone(),
                        sender_uid_hex,
                    )
                    .await
            {
                inserted_or_healed = true;
            }
            if inserted_or_healed
                && peer_uid.is_some_and(|uid| uid != local_uid)
                && conv_id != lm_storage::SHARE_CABINET_CONV_ID
            {
                let _ = state.storage.increment_unread(conv_id, 1).await;
            }

            let pending_ft = FileTransferRecord {
                transfer_id: offer.transfer_id.clone(),
                msg_id: offer.msg_id.clone(),
                direction: TransferDirection::Recv,
                peer_did: peer_did_hex,
                file_name: offer.file_name.clone(),
                rel_path: offer.rel_path.clone(),
                total_size: offer.size,
                chunk_size: offer.chunk_size,
                blake3_hash: Some(blake3_hex.clone()),
                local_path: default_path.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::PendingManual,
                updated_at: now_ms,
                has_remote_copy: false,
            };
            let _ = state.storage.upsert_file_transfer(pending_ft.clone()).await;
            if !is_system_transfer_msg_id(&offer.msg_id) {
                let st_meta = Arc::clone(&state);
                tokio::spawn(async move {
                    let Ok(Some(msg)) =
                        st_meta.storage.get_message(pending_ft.msg_id.clone()).await
                    else {
                        return;
                    };
                    if let Some(item) = build_file_transfer_meta_item(
                        &st_meta,
                        &msg,
                        &pending_ft,
                        Some(peer_device_id),
                    )
                    .await
                    {
                        push_file_transfer_meta_to_own_devices(st_meta, vec![item]).await;
                    }
                });
            }

            let wait_timeout = state.config.file_policy.manual_confirm_wait_timeout;
            if wait_timeout.is_zero() {
                state.emit(CoreEvent::FileOfferPending {
                    transfer_id: offer.transfer_id.clone(),
                    msg_id: offer.msg_id.clone(),
                    peer_user_id: peer_uid,
                    peer_device_id,
                    file_name: offer.file_name.clone(),
                    rel_path: offer.rel_path.clone(),
                    total_size: offer.size,
                    blake3_hash: blake3_hex,
                    should_prompt: true,
                });
                return FileOfferDecision::Reject {
                    reason: FileRejectReason::TooLargeForAutoAccept,
                    detail: format!(
                        "file size {}B exceeds auto-accept threshold {}B; saved as pending_manual",
                        offer.size, threshold
                    ),
                };
            }

            let (tx, rx) = oneshot::channel();
            {
                let mut guard = match state.pending_transfers.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                guard.insert(
                    offer.transfer_id.clone(),
                    PendingTransferEntry {
                        decision_tx: tx,
                        transfer_id: offer.transfer_id.clone(),
                        msg_id: offer.msg_id.clone(),
                        file_name: offer.file_name.clone(),
                        total_size: offer.size,
                        default_final_path: default_path,
                    },
                );
            }

            state.emit(CoreEvent::FileOfferPending {
                transfer_id: offer.transfer_id.clone(),
                msg_id: offer.msg_id.clone(),
                peer_user_id: peer_uid,
                peer_device_id,
                file_name: offer.file_name.clone(),
                rel_path: offer.rel_path.clone(),
                total_size: offer.size,
                blake3_hash: blake3_hex,
                should_prompt: true,
            });

            match tokio::time::timeout(wait_timeout, rx).await {
                Ok(Ok(decision)) => decision,
                Err(_) | Ok(Err(_)) => {
                    let mut guard = match state.pending_transfers.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    guard.remove(&offer.transfer_id);
                    FileOfferDecision::Reject {
                        reason: FileRejectReason::TooLargeForAutoAccept,
                        detail: format!(
                            "manual confirmation timed out for '{}' ({}B); kept as pending_manual",
                            offer.file_name, offer.size
                        ),
                    }
                }
            }
        })
    }

    fn register_receive_stop_token(&self, transfer_id: &str) -> Option<TransferStopToken> {
        Some(self.state.register_transfer_stop(transfer_id.to_string()))
    }

    fn try_register_receive_stop_token(
        &self,
        transfer_id: &str,
    ) -> Result<Option<TransferStopToken>, FileRejectReason> {
        self.state
            .try_register_transfer_stop(transfer_id.to_string())
            .map(Some)
            .ok_or(FileRejectReason::IoError)
    }

    fn unregister_receive_stop_token(&self, transfer_id: &str, token: &TransferStopToken) {
        self.state.unregister_transfer_stop(transfer_id, token);
    }
}
