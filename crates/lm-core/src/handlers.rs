//! Implementations of `lm-net` stream and policy hooks wired to [`SharedCoreState`]:
//! - [`CoreHandshakePolicy`] (blocklist + device revocation enforcement on Stream `0x01`)
//! - [`CoreControlHandler`] (Stream `0x01` Control & Chat frames)
//! - [`CoreEphemeralHandler`] (Stream `0x04` same-account ClipboardSync, Typing, Ping/Pong)
//! - [`CorePairingHandler`] (Stream `0x05` one-time QR pairing issuing ONLY `DeviceCert`)
//! - [`CoreFileOfferPolicy`] (Stream `0x02` blocklist + desktop/Android threshold `pending_manual`)

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lm_crypto::{
    E2eeSession, PairingServerHandshake, verify_device_revocation, verify_group_meta_sync,
};
use lm_net::{
    ControlFuture, ControlHandshakeInfo, ControlStreamHandler, EphemeralFuture,
    EphemeralStreamHandler, FileOfferDecision, FileOfferPolicy, FilePolicyFuture, HandshakePolicy,
    PairingFuture, PairingHandler, PeerCertIdentity, SendFileRequest, TransferStopToken,
};
use lm_proto::{
    CAP_COLLAB_CARDS, CAP_INTERACTIVE_RAFFLE, CAP_MULTI_DEVICE_FILE_POLICY,
    CAP_MULTI_DEVICE_FILE_PULL, CAP_REACTIONS, CardAction, ChatMessage, ControlFrame,
    DEFAULT_CHUNK_SIZE, DeliveryAck, DeviceId, EphemeralFrame, FileOffer, FilePullRequest,
    FilePullResponse, FileRejectReason, FileTransferClaimSync, FileTransferMetaSync,
    HandshakeRejectReason, MAX_CHUNK_SIZE, MessageKind, MessageReaction, MessageRecall,
    MultiDeviceFileMode, MultiDeviceFilePolicySync, NudgeAck, NudgeAckStatus, PairingClientHello,
    PairingRequest, PairingResponse, PairingServerHello, PresenceStatus, RaffleAction,
    RaffleActionKind, ShareErrorCode, ShareListRequest, ShareListResponse, ShareMetaRequest,
    ShareMetaResponse, SharePullRequest, SharePullResponse, ShareSearchRequest,
    ShareSearchResponse, SyncBatch, SyncScope, UpdateAnnounce, UpdatePackageRequest, UpdateQuery,
    UserId, has_capability,
};
use lm_storage::{
    ConversationRecord, ConversationType, DeviceRecord, FileTransferRecord, GroupMemberRecord,
    GroupRecord, GroupRole, MessageReactionRecord, MessageRecord, MessageStatus, MessageType,
    ShareCabinetConfig, ShareVisibility, TransferDirection, TransferState, sanitize_sender_name,
};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::events::CoreEvent;
use crate::identity::{SELF_CONV_ID, dm_conv_id, group_conv_id, hex_to_id, id_to_hex, now_unix_ms};
use crate::raffle::{
    BlindBoxRevealMode, RaffleCardExtra, RaffleCardMode, compute_blind_box_deck,
    extract_raffle_actions_since, merge_raffle_action_into_extra, next_unclaimed_blind_box_slot,
};
use crate::share::{
    list_sandboxed_dir_sync, resolve_sandboxed_file_sync, search_sandboxed_dir_sync,
    verify_share_passcode,
};
use crate::state::{
    AuthorizedPullMatch, PendingTransferEntry, SharedCoreState, build_file_transfer_meta_item,
    device_type_to_kind, extract_card_actions_since, is_device_auto_receive_enabled,
    is_system_transfer_msg_id, merge_card_action_into_extra, policy_tie_key, policy_wire_to_config,
    push_file_transfer_meta_to_device, push_file_transfer_meta_to_own_devices,
    push_multi_device_file_policy_to_device,
};

// ---------------------------------------------------------------------------
// 1. HandshakePolicy (Stream 0x01 Blocklist + Device Revocation)
// ---------------------------------------------------------------------------

pub struct CoreHandshakePolicy {
    state: Arc<SharedCoreState>,
}

impl CoreHandshakePolicy {
    pub fn new(state: Arc<SharedCoreState>) -> Self {
        Self { state }
    }
}

impl HandshakePolicy for CoreHandshakePolicy {
    fn check_peer(
        &self,
        user_id: &UserId,
        device_id: &DeviceId,
    ) -> Result<(), HandshakeRejectReason> {
        if self.state.is_device_revoked_for_user(user_id, device_id) {
            return Err(HandshakeRejectReason::RevokedDevice);
        }
        if self.state.is_user_blocked(user_id) {
            return Err(HandshakeRejectReason::Blocked);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 2. ControlStreamHandler (Stream 0x01 Control & Chat)
// ---------------------------------------------------------------------------

pub struct CoreControlHandler {
    state: Arc<SharedCoreState>,
}

impl CoreControlHandler {
    pub fn new(state: Arc<SharedCoreState>) -> Self {
        Self { state }
    }
}

impl ControlStreamHandler for CoreControlHandler {
    fn handle_frame<'a>(
        &'a self,
        peer: &'a ControlHandshakeInfo,
        frame: ControlFrame,
    ) -> ControlFuture<'a, Option<ControlFrame>> {
        let state = Arc::clone(&self.state);
        Box::pin(async move { handle_control_frame(&state, peer, frame).await })
    }
}

async fn handle_control_frame(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    frame: ControlFrame,
) -> Option<ControlFrame> {
    let now_ms = now_unix_ms() as i64;
    if let Err(err) = state
        .record_verified_peer_cert(&peer.peer_cert, None, now_ms)
        .await
    {
        warn!(%err, "failed persisting verified peer DeviceCert");
    }

    if state.is_user_blocked(&peer.peer_user_id)
        || state.is_device_revoked_for_user(&peer.peer_user_id, &peer.peer_device_id)
    {
        return None;
    }

    match frame {
        ControlFrame::ChatMessage(msg) => handle_incoming_chat(state, peer, msg).await,
        ControlFrame::Nudge(nudge) => Some(ControlFrame::NudgeAck(
            handle_incoming_nudge(state, peer, nudge).await,
        )),
        ControlFrame::ReadReceipt(receipt) => {
            handle_incoming_read_receipt(state, peer, receipt).await;
            None
        }
        ControlFrame::MessageRecall(recall) => {
            handle_incoming_recall(state, peer, recall).await;
            None
        }
        ControlFrame::ProfileRequest(req) => {
            let sync = state.build_profile_sync(req.need_avatar).await;
            Some(ControlFrame::ProfileSync(sync))
        }
        ControlFrame::ProfileSync(profile) => {
            handle_incoming_profile_sync(state, peer, profile).await;
            None
        }
        ControlFrame::GroupMetaSync(meta) => {
            handle_incoming_group_meta(state, peer, meta).await;
            None
        }
        ControlFrame::GroupAnnouncement(ann) => {
            handle_incoming_group_announcement(state, peer, ann).await;
            None
        }
        ControlFrame::SyncRequest(req) => handle_incoming_sync_request(state, peer, req)
            .await
            .map(ControlFrame::SyncBatch),
        ControlFrame::DeviceRevocation(rev) => {
            handle_incoming_device_revocation(state, peer, rev).await;
            None
        }
        ControlFrame::MessageReaction(rxn) => {
            handle_incoming_reaction(state, peer, rxn).await;
            None
        }
        ControlFrame::CardAction(action) => {
            handle_incoming_card_action(state, peer, action).await;
            None
        }
        ControlFrame::RaffleAction(action) => {
            handle_incoming_raffle_action(state, peer, action).await
        }
        ControlFrame::UpdateAnnounce(ann) => {
            handle_incoming_update_announce(state, peer, ann);
            None
        }
        ControlFrame::UpdateQuery(query) => {
            handle_incoming_update_query(state, query).map(ControlFrame::UpdateAnnounce)
        }
        ControlFrame::UpdatePackageRequest(req) => {
            handle_incoming_update_package_request(state, peer, req).await;
            None
        }
        ControlFrame::ShareMetaRequest(req) => Some(ControlFrame::ShareMetaResponse(
            handle_incoming_share_meta_request(state, peer, req).await,
        )),
        ControlFrame::ShareMetaResponse(resp) => {
            handle_incoming_share_meta_push(state, peer, resp);
            None
        }
        ControlFrame::ShareListRequest(req) => Some(ControlFrame::ShareListResponse(
            handle_incoming_share_list_request(state, peer, req).await,
        )),
        ControlFrame::ShareSearchRequest(req) => Some(ControlFrame::ShareSearchResponse(
            handle_incoming_share_search_request(state, peer, req).await,
        )),
        ControlFrame::SharePullRequest(req) => Some(ControlFrame::SharePullResponse(
            handle_incoming_share_pull_request(state, peer, req).await,
        )),
        ControlFrame::FilePullRequest(req) => Some(ControlFrame::FilePullResponse(
            handle_incoming_file_pull_request(state, peer, req).await,
        )),
        ControlFrame::FileTransferMetaSync(sync) => {
            handle_incoming_file_transfer_meta_sync(state, peer, sync).await;
            None
        }
        ControlFrame::MultiDeviceFilePolicySync(sync) => {
            handle_incoming_multi_device_file_policy_sync(state, peer, sync).await;
            None
        }
        ControlFrame::FileTransferClaimSync(claim) => {
            handle_incoming_file_transfer_claim_sync(state, peer, claim).await;
            None
        }
        ControlFrame::Hello(_)
        | ControlFrame::HelloAck(_)
        | ControlFrame::DeliveryAck(_)
        | ControlFrame::NudgeAck(_)
        | ControlFrame::SyncBatch(_)
        | ControlFrame::ShareListResponse(_)
        | ControlFrame::ShareSearchResponse(_)
        | ControlFrame::SharePullResponse(_)
        | ControlFrame::FilePullResponse(_) => None,
    }
}

async fn handle_incoming_chat(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    msg: ChatMessage,
) -> Option<ControlFrame> {
    // Reject spoofed sender_uid when message is NOT coming from one of our own synced devices.
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && msg.sender_uid != peer.peer_user_id {
        warn!("rejected ChatMessage with spoofed sender_uid != authenticated peer_user_id");
        return None;
    }

    let conv_id = state.resolve_local_conv_id(&msg, peer.peer_user_id);
    let now_ms = now_unix_ms() as i64;
    if let Err(err) = state.ensure_conversation_for_id(&conv_id, now_ms).await {
        warn!(%err, %conv_id, "failed ensuring conversation for incoming ChatMessage");
        return None;
    }

    let record = state
        .hydrate_incoming_chat_record(
            &msg,
            conv_id.clone(),
            now_ms,
            state.next_sort_ts(&conv_id, now_ms).await,
        )
        .await;

    let inserted = match state.storage.insert_message(record.clone(), None).await {
        Ok(b) => b,
        Err(err) => {
            warn!(%err, msg_id = %msg.msg_id, "failed persisting incoming ChatMessage");
            return None;
        }
    };

    if inserted {
        if msg.sender_uid != local_uid {
            let _ = state.storage.increment_unread(conv_id.clone(), 1).await;
        }
        state.emit(CoreEvent::MessageReceived {
            message: record,
            is_auto_reply: msg.is_auto_reply,
        });

        // Away/Busy/DND auto-reply for normal colleague DMs ONLY (strict anti-loop & 600s cooldown).
        let is_colleague_dm =
            msg.group_id.is_none() && !conv_id.starts_with("grp:") && msg.sender_uid != local_uid;
        if is_colleague_dm
            && let Some(reply_text) =
                state.check_and_consume_auto_reply(msg.sender_uid, msg.is_auto_reply)
        {
            let state_bg = Arc::clone(state);
            let target_uid = msg.sender_uid;
            let target_did = peer.peer_device_id;
            tokio::spawn(async move {
                send_auto_reply_bg(state_bg, target_uid, target_did, reply_text).await;
            });
        }
    }

    Some(ControlFrame::DeliveryAck(DeliveryAck {
        msg_id: msg.msg_id,
        receiver_uid: local_uid,
        receiver_did: state.local_device_id(),
        delivered_at_ms: now_unix_ms(),
    }))
}

async fn send_auto_reply_bg(
    state: Arc<SharedCoreState>,
    target_uid: UserId,
    target_did: DeviceId,
    reply_text: String,
) {
    let now_ms = now_unix_ms();
    let local_uid = state.local_user_id();
    let local_did = state.local_device_id();
    let conv_id = match state
        .ensure_dm_conversation(&target_uid, None, now_ms as i64)
        .await
    {
        Ok(c) => c,
        Err(err) => {
            debug!(%err, "failed ensuring DM conv for auto-reply");
            return;
        }
    };

    let msg_id = ulid::Ulid::new().to_string();
    let wire_msg = ChatMessage {
        msg_id: msg_id.clone(),
        conv_id: conv_id.clone(),
        group_id: None,
        sender_uid: local_uid,
        sender_did: local_did,
        msg_type: MessageKind::Text,
        content: reply_text.clone(),
        reply_to_id: None,
        mentions: Vec::new(),
        mention_all: false,
        is_auto_reply: true,
        created_at_ms: now_ms,
    };

    let sort_ts = state.next_sort_ts(&conv_id, now_ms as i64).await;
    let rec = MessageRecord {
        msg_id: msg_id.clone(),
        conv_id: conv_id.clone(),
        sender_uid: id_to_hex(&local_uid),
        sender_did: id_to_hex(&local_did),
        msg_type: MessageType::Text,
        content: reply_text,
        reply_to_id: None,
        status: MessageStatus::Sent,
        created_at: now_ms as i64,
        sort_ts,
        extra_json: None,
    };
    let _ = state.storage.insert_message(rec, None).await;

    let Ok(net) = state.net() else {
        return;
    };
    match net.send_chat_to_peer(target_did, wire_msg).await {
        Ok(_) => {
            let _ = state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
            state.emit(CoreEvent::MessageStatusUpdated {
                msg_id,
                conv_id,
                status: MessageStatus::Delivered,
            });
        }
        Err(err) => {
            debug!(%err, "auto-reply delivery failed");
        }
    }
}

async fn handle_incoming_nudge(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    nudge: lm_proto::NudgeFrame,
) -> NudgeAck {
    let now_ms = now_unix_ms();
    if nudge.validate().is_err() || nudge.sender_uid != peer.peer_user_id {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::Blocked,
            retry_after_secs: 0,
            acked_at_ms: now_ms,
        };
    }

    if state.is_user_blocked(&peer.peer_user_id) {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::Blocked,
            retry_after_secs: 0,
            acked_at_ms: now_ms,
        };
    }

    if !state.allow_nudge.load(std::sync::atomic::Ordering::Acquire) {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::Disabled,
            retry_after_secs: 0,
            acked_at_ms: now_ms,
        };
    }

    if let Err(retry_after_secs) = state.nudge_check_and_record_recv(peer.peer_user_id) {
        return NudgeAck {
            nudge_id: nudge.nudge_id,
            status: NudgeAckStatus::RateLimited,
            retry_after_secs,
            acked_at_ms: now_ms,
        };
    }

    let presence = state.local_presence();
    let silenced = matches!(
        presence,
        PresenceStatus::Busy | PresenceStatus::DoNotDisturb
    );
    let status = if silenced {
        NudgeAckStatus::SilencedByPresence
    } else {
        NudgeAckStatus::Delivered
    };

    let conv_id = if nudge.conv_id.starts_with("grp:") {
        nudge.conv_id.clone()
    } else {
        dm_conv_id(&peer.peer_user_id)
    };

    state.emit(CoreEvent::NudgeReceived {
        nudge_id: nudge.nudge_id.clone(),
        conv_id,
        sender_uid: peer.peer_user_id,
        sender_did: peer.peer_device_id,
        message: nudge.message,
        silenced,
        sent_at_ms: nudge.sent_at_ms,
    });

    NudgeAck {
        nudge_id: nudge.nudge_id,
        status,
        retry_after_secs: 0,
        acked_at_ms: now_ms,
    }
}

async fn handle_incoming_read_receipt(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    receipt: lm_proto::ReadReceipt,
) {
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && receipt.reader_uid != peer.peer_user_id {
        warn!("dropped ReadReceipt with spoofed reader_uid");
        return;
    }

    let reader_hex = id_to_hex(&receipt.reader_uid);
    let read_at = receipt.read_at_ms as i64;
    let mut existing_ids = Vec::new();
    let mut local_conv_id =
        if receipt.conv_id.starts_with("grp:") || receipt.reader_uid == local_uid {
            receipt.conv_id.clone()
        } else {
            dm_conv_id(&receipt.reader_uid)
        };

    for mid in &receipt.msg_ids {
        if let Ok(Some(msg)) = state.storage.get_message(mid.clone()).await {
            local_conv_id = msg.conv_id.clone();
            existing_ids.push(mid.clone());
            // For DM messages sent by us, upgrade status to `Read`.
            if !msg.conv_id.starts_with("grp:")
                && msg.sender_uid == id_to_hex(&local_uid)
                && msg.status != MessageStatus::Recalled
            {
                let _ = state
                    .storage
                    .update_message_status(mid.clone(), MessageStatus::Read)
                    .await;
                state.emit(CoreEvent::MessageStatusUpdated {
                    msg_id: mid.clone(),
                    conv_id: msg.conv_id,
                    status: MessageStatus::Read,
                });
            }
        }
    }

    let is_own_other_device = peer.peer_user_id == local_uid && receipt.reader_uid == local_uid;
    let mut had_unread = false;
    if is_own_other_device {
        had_unread = state
            .storage
            .get_conversation(local_conv_id.clone())
            .await
            .ok()
            .flatten()
            .is_some_and(|c| c.unread_count > 0);
        if had_unread {
            let _ = state.storage.clear_unread(local_conv_id.clone()).await;
        }
    }

    if !existing_ids.is_empty() {
        let _ = state
            .storage
            .record_read_receipts(existing_ids.clone(), reader_hex, read_at)
            .await;
    }

    if !existing_ids.is_empty() || had_unread {
        state.emit(CoreEvent::ReadReceiptReceived {
            conv_id: local_conv_id,
            msg_ids: existing_ids,
            reader_uid: receipt.reader_uid,
            read_at_ms: read_at,
        });
    }
}

async fn handle_incoming_recall(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    recall: MessageRecall,
) {
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && recall.sender_uid != peer.peer_user_id {
        warn!("dropped MessageRecall with spoofed sender_uid");
        return;
    }

    if let Ok(Some(msg)) = state.storage.get_message(recall.msg_id.clone()).await {
        if msg.sender_uid != id_to_hex(&recall.sender_uid) {
            warn!("dropped MessageRecall from non-author");
            return;
        }
        if let Ok(true) = state.storage.recall_message(recall.msg_id.clone()).await {
            state.emit(CoreEvent::MessageRecalled {
                msg_id: recall.msg_id,
                conv_id: msg.conv_id,
                sender_uid: recall.sender_uid,
            });
        }
    }
}

async fn handle_incoming_profile_sync(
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

fn handle_incoming_update_announce(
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

fn handle_incoming_update_query(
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

async fn handle_incoming_update_package_request(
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

async fn handle_incoming_share_meta_request(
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

fn handle_incoming_share_meta_push(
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

async fn handle_incoming_share_list_request(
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

async fn handle_incoming_share_search_request(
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

async fn handle_incoming_share_pull_request(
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
async fn handle_incoming_file_transfer_meta_sync(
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
async fn handle_incoming_multi_device_file_policy_sync(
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
async fn handle_incoming_file_transfer_claim_sync(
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
async fn handle_incoming_file_pull_request(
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

async fn handle_incoming_group_meta(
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

async fn handle_incoming_group_announcement(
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

async fn handle_incoming_sync_request(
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
            for rec in &page {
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
            for rec in &page {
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

async fn handle_incoming_device_revocation(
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

async fn handle_incoming_reaction(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    rxn: MessageReaction,
) {
    if rxn.validate().is_err() {
        warn!("dropped invalid MessageReaction frame");
        return;
    }
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && rxn.user_id != peer.peer_user_id {
        warn!("dropped MessageReaction with spoofed user_id");
        return;
    }
    let Ok(Some(msg)) = state.storage.get_message(rxn.msg_id.clone()).await else {
        debug!(msg_id = %rxn.msg_id, "ignoring MessageReaction for unknown local message");
        return;
    };

    let updated_at = rxn.updated_at_ms as i64;
    if let Ok(true) = state
        .storage
        .upsert_message_reaction(MessageReactionRecord {
            msg_id: rxn.msg_id.clone(),
            user_id: id_to_hex(&rxn.user_id),
            emoji: rxn.emoji.clone(),
            removed: rxn.removed,
            updated_at,
        })
        .await
    {
        state.emit(CoreEvent::MessageReactionUpdated {
            msg_id: rxn.msg_id,
            conv_id: msg.conv_id,
            user_id: rxn.user_id,
            emoji: rxn.emoji,
            removed: rxn.removed,
            updated_at_ms: updated_at,
        });
    }
}

async fn handle_incoming_card_action(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    action: CardAction,
) {
    if action.validate().is_err() {
        warn!("dropped invalid CardAction frame");
        return;
    }
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && action.user_id != peer.peer_user_id {
        warn!("dropped CardAction with spoofed user_id");
        return;
    }
    let Ok(Some(msg)) = state.storage.get_message(action.msg_id.clone()).await else {
        debug!(msg_id = %action.msg_id, "ignoring CardAction for unknown local message");
        return;
    };
    let Some(local_extra) = msg.extra_json.as_deref() else {
        debug!(msg_id = %action.msg_id, "ignoring CardAction for non-card message");
        return;
    };
    let actor_hex = id_to_hex(&action.user_id);
    let updated_at = action.updated_at_ms as i64;
    match merge_card_action_into_extra(
        local_extra,
        &msg.sender_uid,
        &actor_hex,
        &action.action,
        updated_at,
    ) {
        Ok(Some(merged)) => {
            if let Ok(true) = state
                .storage
                .update_message_extra_json(msg.msg_id.clone(), Some(merged.clone()))
                .await
            {
                state.emit(CoreEvent::CardUpdated {
                    msg_id: msg.msg_id,
                    conv_id: msg.conv_id,
                    extra_json: merged,
                });
            }
        }
        Ok(None) => {}
        Err(err) => {
            debug!(%err, msg_id = %msg.msg_id, "ignored non-applicable incoming CardAction");
        }
    }
}

async fn broadcast_raffle_frames_bg(
    state: Arc<SharedCoreState>,
    conv_id: String,
    frames: Vec<RaffleAction>,
) {
    let local_uid = state.local_user_id();
    let mut target_users = Vec::new();
    if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
        if let Ok(uid) = hex_to_id(uid_hex)
            && uid != local_uid
        {
            target_users.push(uid);
        }
    } else if let Some(gid) = conv_id.strip_prefix("grp:")
        && let Ok(members) = state.storage.list_group_members(gid.to_string()).await
    {
        for m in members {
            if let Ok(uid) = hex_to_id(&m.user_id)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        }
    }

    let Ok(net) = state.net() else {
        return;
    };
    for frame in frames {
        for uid in &target_users {
            if state.is_user_blocked(uid) {
                continue;
            }
            for did in state.online_devices_for_user(uid) {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        did,
                        CAP_INTERACTIVE_RAFFLE,
                        ControlFrame::RaffleAction(frame.clone()),
                        false,
                    )
                    .await;
            }
        }
        for own_did in state.own_other_online_devices() {
            let _ = net
                .send_control_frame_to_peer_if_capable(
                    own_did,
                    CAP_INTERACTIVE_RAFFLE,
                    ControlFrame::RaffleAction(frame.clone()),
                    false,
                )
                .await;
        }
    }
}

async fn handle_incoming_raffle_action(
    state: &Arc<SharedCoreState>,
    peer: &ControlHandshakeInfo,
    action: RaffleAction,
) -> Option<ControlFrame> {
    if action.validate().is_err() {
        warn!("dropped invalid RaffleAction frame");
        return None;
    }
    let local_uid = state.local_user_id();
    if peer.peer_user_id != local_uid && action.user_id != peer.peer_user_id {
        warn!("dropped RaffleAction with spoofed user_id");
        return None;
    }

    let _guard = state.raffle_lock.lock().await;

    let Ok(Some(msg)) = state.storage.get_message(action.msg_id.clone()).await else {
        debug!(msg_id = %action.msg_id, "ignoring RaffleAction for unknown local message");
        return None;
    };
    let Some(local_extra) = msg.extra_json.as_deref() else {
        debug!(msg_id = %action.msg_id, "ignoring RaffleAction for non-card message");
        return None;
    };
    let current_raffle = RaffleCardExtra::parse(local_extra)?;

    let local_uid_hex = id_to_hex(&local_uid);
    let actor_hex = id_to_hex(&action.user_id);

    // Special Case: Blind Box draw request routed to the card host -> assign slot & reply in 1 RTT.
    if let RaffleActionKind::BlindBoxDrawRequest { .. } = &action.action {
        if current_raffle.mode != RaffleCardMode::BlindBox || msg.sender_uid != local_uid_hex {
            return None;
        }
        // Verify group membership if this is a group conversation.
        if let Some(gid) = msg.conv_id.strip_prefix("grp:")
            && let Ok(members) = state.storage.list_group_members(gid.to_string()).await
            && !members.iter().any(|m| m.user_id == actor_hex)
        {
            warn!(group_id = %gid, "rejected BlindBoxDrawRequest from non-member");
            return None;
        }

        // Idempotent retry: if requester already owns a slot, re-send their assignment immediately.
        if let Some(existing) = current_raffle.draws.get(&actor_hex) {
            let reply = RaffleAction {
                msg_id: msg.msg_id.clone(),
                conv_id: msg.conv_id.clone(),
                user_id: local_uid,
                action: RaffleActionKind::BlindBoxDrawAssign {
                    drawer_uid: action.user_id,
                    slot_index: existing.slot_index,
                    lot_text: existing.lot_text.clone(),
                    drawn_at_ms: existing.drawn_at.max(0) as u64,
                },
                updated_at_ms: existing.drawn_at.max(0) as u64,
            };
            return Some(ControlFrame::RaffleAction(reply));
        }

        // If box is already revealed/finalized or empty, send reveal frame if available so peer converges.
        if current_raffle.finalized || next_unclaimed_blind_box_slot(&current_raffle).is_none() {
            if let Some(seed_hex) = current_raffle.revealed_seed.as_deref()
                && let Ok(host_seed) = hex_to_id(seed_hex)
            {
                return Some(ControlFrame::RaffleAction(RaffleAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: RaffleActionKind::BlindBoxReveal { host_seed },
                    updated_at_ms: current_raffle.finalized_at.max(0) as u64,
                }));
            }
            return None;
        }

        let Some(seed_hex) = current_raffle.host_seed_local.as_deref() else {
            warn!(msg_id = %msg.msg_id, "host missing host_seed_local for BlindBox draw");
            return None;
        };
        let Ok(host_seed) = hex_to_id(seed_hex) else {
            return None;
        };
        let slot_index = next_unclaimed_blind_box_slot(&current_raffle)?;

        let deck = compute_blind_box_deck(&msg.msg_id, &host_seed, &current_raffle.pool);
        let lot_text = if current_raffle.reveal_mode == Some(BlindBoxRevealMode::Immediate) {
            deck.get(slot_index as usize).cloned()
        } else {
            None
        };
        let now_ms = now_unix_ms();

        let assign_action = RaffleActionKind::BlindBoxDrawAssign {
            drawer_uid: action.user_id,
            slot_index,
            lot_text,
            drawn_at_ms: now_ms,
        };
        let Ok(Some(after_assign_json)) = merge_raffle_action_into_extra(
            &msg.msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &assign_action,
            now_ms as i64,
        ) else {
            return None;
        };

        let assign_frame = RaffleAction {
            msg_id: msg.msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: assign_action,
            updated_at_ms: now_ms,
        };

        let mut latest_json = after_assign_json;
        let mut to_broadcast = vec![assign_frame.clone()];

        // Auto-reveal `host_seed` as soon as every slot in the Blind Box has been drawn!
        if let Some(parsed_after) = RaffleCardExtra::parse(&latest_json)
            && parsed_after.draws.len() >= parsed_after.pool.len()
            && parsed_after.revealed_seed.is_none()
        {
            let reveal_ms = now_unix_ms().max(now_ms + 1);
            let reveal_kind = RaffleActionKind::BlindBoxReveal { host_seed };
            if let Ok(Some(revealed_json)) = merge_raffle_action_into_extra(
                &msg.msg_id,
                &latest_json,
                &msg.sender_uid,
                &local_uid_hex,
                &reveal_kind,
                reveal_ms as i64,
            ) {
                latest_json = revealed_json;
                to_broadcast.push(RaffleAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: reveal_kind,
                    updated_at_ms: reveal_ms,
                });
            }
        }

        if let Ok(true) = state
            .storage
            .update_message_extra_json(msg.msg_id.clone(), Some(latest_json.clone()))
            .await
        {
            state.emit(CoreEvent::CardUpdated {
                msg_id: msg.msg_id.clone(),
                conv_id: msg.conv_id.clone(),
                extra_json: latest_json,
            });
        }

        let st_bg = Arc::clone(state);
        let conv_bg = msg.conv_id.clone();
        tokio::spawn(async move {
            broadcast_raffle_frames_bg(st_bg, conv_bg, to_broadcast).await;
        });

        return Some(ControlFrame::RaffleAction(assign_frame));
    }

    let was_finalized = current_raffle.finalized;
    let updated_at = action.updated_at_ms as i64;
    match merge_raffle_action_into_extra(
        &msg.msg_id,
        local_extra,
        &msg.sender_uid,
        &actor_hex,
        &action.action,
        updated_at,
    ) {
        Ok(Some(merged)) => {
            if let Ok(true) = state
                .storage
                .update_message_extra_json(msg.msg_id.clone(), Some(merged.clone()))
                .await
            {
                state.emit(CoreEvent::CardUpdated {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
            }

            // If we are the host of a Signup raffle and this join just filled `max_participants`,
            // broadcast an authoritative `SignupFinalize` frame so all peers lock the exact same set.
            if !was_finalized
                && msg.sender_uid == local_uid_hex
                && matches!(action.action, RaffleActionKind::SignupJoin { .. })
                && let Some(updated_raffle) = RaffleCardExtra::parse(&merged)
                && updated_raffle.finalized
            {
                let mut pairs = Vec::new();
                for uid_hex in &updated_raffle.finalized_participants {
                    if let Some(p) = updated_raffle.participants.get(uid_hex)
                        && let (Ok(uid), Ok(nonce)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex))
                    {
                        pairs.push((uid, nonce));
                    }
                }
                if !pairs.is_empty() {
                    let finalize_frame = RaffleAction {
                        msg_id: msg.msg_id.clone(),
                        conv_id: msg.conv_id.clone(),
                        user_id: local_uid,
                        action: RaffleActionKind::SignupFinalize {
                            participants: pairs,
                        },
                        updated_at_ms: now_unix_ms(),
                    };
                    let st_bg = Arc::clone(state);
                    let conv_bg = msg.conv_id.clone();
                    tokio::spawn(async move {
                        broadcast_raffle_frames_bg(st_bg, conv_bg, vec![finalize_frame]).await;
                    });
                }
            }
        }
        Ok(None) => {}
        Err(err) => {
            debug!(%err, msg_id = %msg.msg_id, "ignored non-applicable incoming RaffleAction");
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 3. EphemeralStreamHandler (Stream 0x04: Clipboard, Typing, Ping/Pong)
// ---------------------------------------------------------------------------

pub struct CoreEphemeralHandler {
    state: Arc<SharedCoreState>,
}

impl CoreEphemeralHandler {
    pub fn new(state: Arc<SharedCoreState>) -> Self {
        Self { state }
    }
}

impl EphemeralStreamHandler for CoreEphemeralHandler {
    fn handle_frame<'a>(
        &'a self,
        peer: PeerCertIdentity,
        frame: EphemeralFrame,
    ) -> EphemeralFuture<'a, Option<EphemeralFrame>> {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            if state.is_device_revoked(&peer.device_id) {
                return None;
            }
            if let Some(uid) = state.user_for_device(&peer.device_id)
                && state.is_user_blocked(&uid)
            {
                return None;
            }

            match frame {
                EphemeralFrame::ClipboardSync(clip) => {
                    // Hard security constraint: Stream 0x04 ClipboardSync is ONLY allowed between
                    // verified devices of the exact same `UserID`.
                    if clip.sender_did != peer.device_id
                        || !state
                            .is_verified_same_account_device(&peer.device_id, &clip.sender_uid)
                            .await
                    {
                        warn!("rejected Stream 0x04 ClipboardSync from non-same-account device");
                        return None;
                    }
                    state.emit(CoreEvent::ClipboardReceived {
                        sender_uid: clip.sender_uid,
                        sender_did: clip.sender_did,
                        payload: clip.payload,
                        sent_at_ms: clip.sent_at_ms,
                    });
                    None
                }
                EphemeralFrame::Typing(typing) => {
                    if let Some(uid) = state.user_for_device(&peer.device_id)
                        && uid != typing.sender_uid
                    {
                        return None;
                    }
                    let conv_id = if typing.conv_id.starts_with("dm:") {
                        dm_conv_id(&typing.sender_uid)
                    } else {
                        typing.conv_id
                    };
                    state.emit(CoreEvent::TypingReceived {
                        conv_id,
                        sender_uid: typing.sender_uid,
                        is_typing: typing.is_typing,
                    });
                    None
                }
                EphemeralFrame::Ping { nonce, .. } => Some(EphemeralFrame::Pong {
                    nonce,
                    timestamp_ms: now_unix_ms(),
                }),
                EphemeralFrame::Pong { .. } => None,
                EphemeralFrame::ClockProbeRequest {
                    nonce,
                    client_send_ms,
                } => {
                    let server_recv_ms = now_unix_ms();
                    let authority = state.local_clock_authority();
                    let server_send_ms = now_unix_ms();
                    Some(EphemeralFrame::ClockProbeResponse {
                        nonce,
                        client_send_ms,
                        server_recv_ms,
                        server_send_ms,
                        stratum: authority.stratum,
                        source_kind: authority.source_kind,
                    })
                }
                EphemeralFrame::ClockProbeResponse { .. } => None,
            }
        })
    }
}

// ---------------------------------------------------------------------------
// 4. PairingHandler (Stream 0x05: One-Time QR Pairing, DeviceCert-Only)
// ---------------------------------------------------------------------------

pub struct CorePairingHandler {
    state: Arc<SharedCoreState>,
}

impl CorePairingHandler {
    pub fn new(state: Arc<SharedCoreState>) -> Self {
        Self { state }
    }
}

impl PairingHandler for CorePairingHandler {
    fn accept_client_hello(
        &self,
        client_hello: &PairingClientHello,
    ) -> Result<(PairingServerHello, E2eeSession), String> {
        let mut guard = match self.state.active_pairing.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let Some(session) = guard.as_ref() else {
            return Err("no active pairing session".to_string());
        };
        let now_ms = now_unix_ms();
        if now_ms > session.expires_at_ms {
            *guard = None;
            return Err("pairing QR code expired".to_string());
        }

        let res = PairingServerHandshake::accept(&session.pairing_secret, client_hello)
            .map_err(|e| format!("pairing auth failed: {e}"))?;

        // One-time consumption: immediately invalidate pairing_secret once authenticated!
        *guard = None;
        Ok(res)
    }

    fn handle_pairing_request<'a>(
        &'a self,
        request: PairingRequest,
    ) -> PairingFuture<'a, Result<PairingResponse, String>> {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            let now_ms = now_unix_ms();
            let (device_cert, user_pk, user_id) = {
                let id_guard = state
                    .identity
                    .read()
                    .map_err(|_| "identity lock poisoned".to_string())?;
                let user_kp = id_guard
                    .user_keypair()
                    .map_err(|_| "pairing host does not hold master user key".to_string())?;
                // Least-privilege issuance: ONLY sign and issue `DeviceCert` — NEVER export `user_sk`.
                let cert = user_kp
                    .issue_device_cert(
                        request.dev_pk,
                        request.dev_dh_pk,
                        request.device_name.clone(),
                        request.device_type,
                        now_ms,
                    )
                    .map_err(|e| format!("failed issuing DeviceCert: {e}"))?;
                (cert, user_kp.public_key(), user_kp.user_id())
            };

            let new_device_id = lm_crypto::derive_device_id(&request.dev_pk);
            state.register_verified_device_user(new_device_id, user_id);

            let uid_hex = id_to_hex(&user_id);
            let did_hex = id_to_hex(&new_device_id);
            let _ = state
                .storage
                .upsert_device(DeviceRecord {
                    device_id: did_hex,
                    user_id: uid_hex,
                    device_name: request.device_name.clone(),
                    device_type: device_type_to_kind(request.device_type),
                    pub_key: request.dev_pk.to_vec(),
                    dh_pub_key: request.dev_dh_pk.to_vec(),
                    cert_sig: device_cert.signature.to_vec(),
                    issued_at: now_ms as i64,
                    is_revoked: false,
                    last_seen_at: now_ms as i64,
                })
                .await;
            let _ = state.refresh_primary_device_flag().await;

            let profile = state.local_profile_snapshot();
            info!(
                device_name = %request.device_name,
                device_type = ?request.device_type,
                "issued least-privilege DeviceCert via Stream 0x05 QR pairing"
            );
            state.emit(CoreEvent::DevicePaired {
                user_id,
                device_id: new_device_id,
                device_name: request.device_name,
                device_type: request.device_type,
            });

            Ok(PairingResponse {
                device_cert,
                user_pk,
                display_name: profile.display_name,
                department: profile.department,
                avatar_hash: profile.avatar_hash,
            })
        })
    }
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
            if state
                .storage
                .get_message(offer.msg_id.clone())
                .await
                .ok()
                .flatten()
                .is_none()
            {
                let sort_ts = state.next_sort_ts(&conv_id, now_ms).await;
                let _ = state
                    .storage
                    .insert_message(
                        MessageRecord {
                            msg_id: offer.msg_id.clone(),
                            conv_id,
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
                    .await;
            } else if peer_uid.is_some() {
                let _ = state
                    .storage
                    .heal_placeholder_file_message(offer.msg_id.clone(), conv_id, sender_uid_hex)
                    .await;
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

#[cfg(test)]
mod review1_tests {
    use super::*;
    use lm_proto::{
        DeviceType, GroupMetaSync, MessageReaction, MessageRecall, PresenceStatus, ProfileSync,
        ReadReceipt, SyncBatch, SyncScope,
    };
    use lm_storage::{MessageRecord, MessageStatus, MessageType};
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Mutex, RwLock};
    use tokio::sync::{broadcast, mpsc};

    use crate::config::CoreConfig;
    use crate::identity::{CoreIdentity, dm_conv_id, group_conv_id, hex_to_id};
    use crate::share::ShareManagerState;
    use crate::state::LocalProfileState;
    use crate::update::UpdateManagerState;

    struct TestDir(std::path::PathBuf);
    impl TestDir {
        fn new(label: &str) -> Self {
            let base = if Path::new("D:\\").exists() {
                std::path::PathBuf::from("D:\\Cache\\limes\\test-tmp")
            } else {
                std::env::temp_dir().join("limes-test-tmp")
            };
            let path = base.join(format!("{label}-{}", ulid::Ulid::new()));
            std::fs::create_dir_all(&path).expect("create test temp dir");
            Self(path)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_state(dir: &Path, name: &str) -> (Arc<SharedCoreState>, CoreIdentity) {
        let storage = lm_storage::Storage::open(dir).expect("open storage");
        let id = CoreIdentity::load_or_create(
            &storage.layout().identity_key_path(),
            name,
            "Dept",
            "PC",
            DeviceType::Desktop,
        )
        .expect("create identity");
        let cfg = CoreConfig::desktop(dir, name, "PC");
        let (events_tx, _) = broadcast::channel(64);
        let (outbox_wake_tx, _) = mpsc::channel(8);
        let (send_queue_tx, _) = mpsc::channel(8);
        let local_uid = id.user_id();
        let local_did = id.device_id();
        let profile = LocalProfileState {
            display_name: name.to_string(),
            department: "Dept".to_string(),
            avatar_hash: None,
            presence: PresenceStatus::Online,
            status_text: String::new(),
            offline_notice: String::new(),
            profile_version: 1,
            updated_at_ms: 1000,
        };
        let state = Arc::new(SharedCoreState {
            auto_reply_cfg: RwLock::new(cfg.auto_reply.clone()),
            file_policy: RwLock::new(cfg.file_policy.clone()),
            multi_device_file_policy: RwLock::new(
                lm_storage::MultiDeviceFileSettingsConfig::default(),
            ),
            effective_primary_device: RwLock::new(None),
            claimed_transfers: Mutex::new(HashMap::new()),
            max_sort_ts_by_conv: Mutex::new(HashMap::new()),
            allow_nudge: AtomicBool::new(cfg.allow_nudge),
            send_read_receipts: AtomicBool::new(cfg.send_read_receipts),
            config: cfg.clone(),
            storage,
            identity: RwLock::new(
                CoreIdentity::load_or_create(
                    &dir.join("identity.key"),
                    name,
                    "Dept",
                    "PC",
                    DeviceType::Desktop,
                )
                .expect("reload identity"),
            ),
            profile: RwLock::new(profile),
            network_id: RwLock::new(String::new()),
            network_hash: RwLock::new(lm_crypto::derive_network_hash("")),
            blocked_users: RwLock::new(HashSet::new()),
            revoked_devices: RwLock::new(HashSet::new()),
            pending_revocations: RwLock::new(HashSet::new()),
            device_to_user: RwLock::new(HashMap::new()),
            verified_device_to_user: RwLock::new(HashMap::new()),
            peer_user_pks: RwLock::new(HashMap::new()),
            group_meta_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            raffle_lock: tokio::sync::Mutex::new(()),
            update_manager: Mutex::new(UpdateManagerState::new(cfg.app_version.clone(), None, &[])),
            share_manager: Mutex::new(ShareManagerState::default()),
            clock_authority: RwLock::new(crate::clock::LocalClockAuthority::new_for_device(
                DeviceType::Desktop,
            )),
            app_locked: AtomicBool::new(false),
            events_tx,
            outbox_wake_tx,
            send_queue_tx,
            net: RwLock::new(None),
        });
        state.register_verified_device_user(local_did, local_uid);
        (state, id)
    }

    fn peer_info(id: &CoreIdentity) -> ControlHandshakeInfo {
        ControlHandshakeInfo {
            peer_user_id: id.user_id(),
            peer_device_id: id.device_id(),
            peer_cert: id.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: 0,
            presence: PresenceStatus::Online,
            profile_version: 1,
        }
    }

    #[tokio::test]
    async fn review1_panic_and_security_boundary_regressions() {
        // 1. Non-ASCII 64-byte UTF-8 hex string must not panic.
        let non_ascii = format!("{}aa", "测".repeat(20) + "ab");
        assert_eq!(non_ascii.len(), 64);
        assert!(hex_to_id(&non_ascii).is_err());

        let dir_a = TestDir::new("rev1-alice");
        let dir_b = TestDir::new("rev1-bob");
        let dir_e = TestDir::new("rev1-eve");
        let (state_a, alice) = make_state(&dir_a.0, "Alice");
        let (_state_b, bob) = make_state(&dir_b.0, "Bob");
        let (_state_e, eve) = make_state(&dir_e.0, "Eve");

        // 2. Multi-byte UTF-8 group_id prefix must not panic.
        state_a
            .ensure_conversation_for_id("grp:测试群聊名称超过八字节", 100)
            .await
            .expect("utf8 group conv");

        // 3. Cross-account clipboard spoofing via unverified UDP `device_to_user` hint is rejected.
        state_a.register_device_user(eve.device_id(), alice.user_id());
        assert!(
            !state_a
                .is_verified_same_account_device(&eve.device_id(), &alice.user_id())
                .await
        );

        // 4. Cross-account DeviceRevocation cannot revoke local or Bob's verified device;
        // unknown device revocations are scoped to `(issuer_uid, device_id)`.
        state_a
            .record_verified_peer_cert(&bob.device_cert(), Some("Bob"), 100)
            .await
            .expect("record bob cert");
        let eve_peer = peer_info(&eve);
        let eve_rev_alice = eve
            .user_keypair()
            .expect("eve master")
            .sign_device_revocation(alice.device_id(), 200)
            .expect("sign rev");
        handle_incoming_device_revocation(&state_a, &eve_peer, eve_rev_alice).await;
        assert!(!state_a.is_device_revoked_for_user(&alice.user_id(), &alice.device_id()));

        let eve_rev_bob = eve
            .user_keypair()
            .expect("eve master")
            .sign_device_revocation(bob.device_id(), 201)
            .expect("sign rev");
        handle_incoming_device_revocation(&state_a, &eve_peer, eve_rev_bob).await;
        assert!(!state_a.is_device_revoked_for_user(&bob.user_id(), &bob.device_id()));

        let unseen_did = [42u8; 32];
        let eve_rev_unseen = eve
            .user_keypair()
            .expect("eve master")
            .sign_device_revocation(unseen_did, 202)
            .expect("sign rev");
        handle_incoming_device_revocation(&state_a, &eve_peer, eve_rev_unseen).await;
        assert!(!state_a.is_device_revoked_for_user(&bob.user_id(), &unseen_did));
        assert!(state_a.is_device_revoked_for_user(&eve.user_id(), &unseen_did));

        // 5. GroupMetaSync ownership hijack with higher member_version is rejected.
        let mut alice_meta = GroupMetaSync {
            group_id: "g_owner_test".to_string(),
            group_name: "Core".to_string(),
            owner_uid: alice.user_id(),
            member_version: 1,
            members: vec![alice.user_id(), bob.user_id()],
            announcement: "hello".to_string(),
            announcement_at_ms: 100,
            updated_at_ms: 100,
            owner_signature: [0u8; 64],
        };
        alice
            .user_keypair()
            .expect("alice master")
            .sign_group_meta(&mut alice_meta)
            .expect("sign alice meta");
        handle_incoming_group_meta(&state_a, &peer_info(&alice), alice_meta).await;

        let mut eve_hijack = GroupMetaSync {
            group_id: "g_owner_test".to_string(),
            group_name: "Hijacked".to_string(),
            owner_uid: eve.user_id(),
            member_version: 99,
            members: vec![eve.user_id()],
            announcement: "owned".to_string(),
            announcement_at_ms: 500,
            updated_at_ms: 500,
            owner_signature: [0u8; 64],
        };
        eve.user_keypair()
            .expect("eve master")
            .sign_group_meta(&mut eve_hijack)
            .expect("sign eve meta");
        handle_incoming_group_meta(&state_a, &eve_peer, eve_hijack).await;
        let stored_group = state_a
            .storage
            .get_group("g_owner_test".to_string())
            .await
            .expect("get group")
            .expect("group exists");
        assert_eq!(stored_group.owner_uid, id_to_hex(&alice.user_id()));
        assert_eq!(stored_group.member_version, 1);

        // 6. ProfileSync with mismatched avatar_bytes must not pin garbage into CAS.
        let bad_bytes = b"\x89PNG\r\n\x1a\ngarbage".to_vec();
        let bad_hash = lm_crypto::blake3_hash(&bad_bytes);
        let claimed_hash = [0xABu8; 32];
        let profile_update = ProfileSync {
            user_id: bob.user_id(),
            profile_version: 2,
            display_name: "Bob".to_string(),
            department: "Dept".to_string(),
            avatar_hash: Some(claimed_hash),
            avatar_bytes: Some(bad_bytes),
            presence: PresenceStatus::Online,
            status_text: String::new(),
            offline_notice: String::new(),
            updated_at_ms: 2000,
        };
        let _ = state_a
            .apply_incoming_profile_sync(&profile_update)
            .await
            .expect("apply profile");
        assert!(
            state_a
                .storage
                .get_cas_object_meta(id_to_hex(&bad_hash))
                .await
                .expect("cas meta")
                .is_none()
        );

        // 7. SyncBatch(SyncScope::Group) cannot recall another user's message or touch a DM.
        let dm_conv = dm_conv_id(&bob.user_id());
        let grp_conv = group_conv_id("g_owner_test");
        state_a
            .ensure_conversation_for_id(&dm_conv, 100)
            .await
            .expect("dm conv");
        state_a
            .storage
            .insert_messages_batch(vec![
                MessageRecord {
                    msg_id: "dm_msg_1".to_string(),
                    conv_id: dm_conv.clone(),
                    sender_uid: id_to_hex(&bob.user_id()),
                    sender_did: id_to_hex(&bob.device_id()),
                    msg_type: MessageType::Text,
                    content: "secret dm".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 100,
                    sort_ts: 100,
                    extra_json: None,
                },
                MessageRecord {
                    msg_id: "grp_msg_1".to_string(),
                    conv_id: grp_conv.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "alice group msg".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 100,
                    sort_ts: 100,
                    extra_json: None,
                },
            ])
            .await
            .expect("insert messages");

        let hostile_batch = SyncBatch {
            scope: SyncScope::Group {
                group_id: "g_owner_test".to_string(),
            },
            messages: Vec::new(),
            read_receipts: vec![ReadReceipt {
                conv_id: dm_conv.clone(),
                msg_ids: vec!["dm_msg_1".to_string()],
                reader_uid: eve.user_id(),
                read_at_ms: 500,
            }],
            recalls: vec![
                MessageRecall {
                    msg_id: "dm_msg_1".to_string(),
                    conv_id: dm_conv.clone(),
                    sender_uid: bob.user_id(),
                    recalled_at_ms: 500,
                },
                MessageRecall {
                    msg_id: "grp_msg_1".to_string(),
                    conv_id: grp_conv.clone(),
                    sender_uid: eve.user_id(),
                    recalled_at_ms: 500,
                },
            ],
            has_more: false,
            next_since_ts_ms: 500,
            reactions: vec![MessageReaction {
                msg_id: "dm_msg_1".to_string(),
                conv_id: dm_conv.clone(),
                user_id: eve.user_id(),
                emoji: "👍".to_string(),
                removed: false,
                updated_at_ms: 500,
            }],
            card_actions: Vec::new(),
            raffle_actions: Vec::new(),
        };
        let (_, recalls_applied, receipts_recorded) = state_a
            .apply_sync_batch(hostile_batch, "grp:g_owner_test", eve.device_id())
            .await
            .expect("apply hostile batch");
        assert_eq!(recalls_applied, 0);
        assert_eq!(receipts_recorded, 0);
        assert_eq!(
            state_a
                .storage
                .get_message("dm_msg_1".to_string())
                .await
                .unwrap()
                .unwrap()
                .status,
            MessageStatus::Delivered
        );
        assert_eq!(
            state_a
                .storage
                .get_message("grp_msg_1".to_string())
                .await
                .unwrap()
                .unwrap()
                .status,
            MessageStatus::Delivered
        );
        assert!(
            state_a
                .storage
                .list_read_receipts("dm_msg_1".to_string())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            state_a
                .storage
                .list_reactions_for_messages(vec!["dm_msg_1".to_string()])
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn review_android_1_file_pull_and_stop_token_guards() {
        let dir_a = TestDir::new("android-rev1-sender");
        let dir_b = TestDir::new("android-rev1-recv");
        let (state_a, alice) = make_state(&dir_a.0, "Alice");
        let (_state_b, bob) = make_state(&dir_b.0, "Bob");
        state_a
            .record_verified_peer_cert(&bob.device_cert(), Some("Bob"), 100)
            .await
            .expect("record bob cert");

        let src_file = dir_a.0.join("report.pdf");
        std::fs::write(&src_file, b"hello pull bytes").expect("write source");
        let src_path = src_file.to_string_lossy().into_owned();
        let dm = dm_conv_id(&bob.user_id());
        state_a
            .ensure_conversation_for_id(&dm, 100)
            .await
            .expect("ensure dm");
        state_a
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_ok".to_string(),
                    conv_id: dm.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "report.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 100,
                    sort_ts: 100,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert msg");
        state_a
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "__limes_share__:t_sys".to_string(),
                    conv_id: dm,
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "report.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 101,
                    sort_ts: 101,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert sys msg");

        // 1. Canceled Send record must reject FilePullRequest.
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "t_canceled".to_string(),
                msg_id: "m_ok".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 16,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_path.clone(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Canceled,
                updated_at: 100,
                has_remote_copy: false,
            })
            .await
            .expect("upsert canceled");
        let bob_peer = peer_info(&bob);
        let canceled_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: "t_canceled".to_string(),
            },
        )
        .await;
        assert!(
            matches!(canceled_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("取消")),
            "expected canceled pull rejection, got {canceled_resp:?}"
        );

        // 2. System transfer (__limes_share__:) must reject FilePullRequest.
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "t_sys".to_string(),
                msg_id: "__limes_share__:t_sys".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 16,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_path.clone(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Done,
                updated_at: 101,
                has_remote_copy: false,
            })
            .await
            .expect("upsert sys");
        let sys_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: "t_sys".to_string(),
            },
        )
        .await;
        assert!(
            matches!(sys_resp, FilePullResponse::Rejected { .. }),
            "expected system transfer pull rejection, got {sys_resp:?}"
        );

        // 3. Untrimmed transfer_id must reject FilePullRequest.
        let untrimmed_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: " t_ok ".to_string(),
            },
        )
        .await;
        assert!(matches!(untrimmed_resp, FilePullResponse::Rejected { .. }));

        // 4. Duplicate concurrent FilePullRequest must not overwrite active stop token.
        state_a
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "t_active".to_string(),
                msg_id: "m_ok".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&bob.device_id()),
                file_name: "report.pdf".to_string(),
                rel_path: String::new(),
                total_size: 16,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_path,
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Transferring,
                updated_at: 102,
                has_remote_copy: false,
            })
            .await
            .expect("upsert active");
        let existing_tok = state_a.register_transfer_stop("t_active".to_string());
        let dup_resp = handle_incoming_file_pull_request(
            &state_a,
            &bob_peer,
            FilePullRequest {
                transfer_id: "t_active".to_string(),
            },
        )
        .await;
        assert!(
            matches!(dup_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("正在传输")),
            "expected duplicate pull rejection, got {dup_resp:?}"
        );
        // Existing token must stay intact until explicitly unregistered.
        assert!(state_a.is_transfer_active("t_active"));
        state_a.unregister_transfer_stop("t_active", &existing_tok);
        assert!(!state_a.is_transfer_active("t_active"));

        // 5. authorized_pulls bait-and-switch protection and capacity cap.
        let expected_hash = id_to_hex(&[0x11u8; 32]);
        let wrong_hash = id_to_hex(&[0x22u8; 32]);
        let stranger_did = [0x99u8; 32];
        state_a.register_authorized_pull_expected(
            "t_pin".to_string(),
            bob.device_id(),
            Some(dir_b.0.join("report.pdf")),
            Some(25 * 1024 * 1024),
            Some(expected_hash.clone()),
        );
        // Stranger cannot consume or match bob's authorization.
        assert_eq!(
            state_a.take_authorized_pull_for_offer(
                "t_pin",
                stranger_did,
                25 * 1024 * 1024,
                &expected_hash,
            ),
            AuthorizedPullMatch::NotAuthorized
        );
        // Compromised sender substituting a smaller file or wrong digest returns Mismatch and consumes entry.
        assert_eq!(
            state_a.take_authorized_pull_for_offer("t_pin", bob.device_id(), 1024, &wrong_hash,),
            AuthorizedPullMatch::Mismatch
        );
        assert_eq!(
            state_a.take_authorized_pull_for_offer(
                "t_pin",
                bob.device_id(),
                25 * 1024 * 1024,
                &expected_hash,
            ),
            AuthorizedPullMatch::NotAuthorized
        );

        // Matching identity + size + hash succeeds and consumes the one-shot authorization.
        state_a.register_authorized_pull_expected(
            "t_pin_ok".to_string(),
            bob.device_id(),
            Some(dir_b.0.join("report.pdf")),
            Some(25 * 1024 * 1024),
            Some(expected_hash.clone()),
        );
        assert_eq!(
            state_a.take_authorized_pull_for_offer(
                "t_pin_ok",
                bob.device_id(),
                25 * 1024 * 1024,
                &expected_hash,
            ),
            AuthorizedPullMatch::Matched(Some(dir_b.0.join("report.pdf")))
        );

        // Cap enforcement keeps authorized_pulls bounded.
        for i in 0..(crate::state::MAX_AUTHORIZED_PULLS + 20) {
            state_a.register_authorized_pull(format!("t_cap_{i}"), bob.device_id(), None);
        }
        let len = state_a.authorized_pulls.lock().unwrap().len();
        assert!(len <= crate::state::MAX_AUTHORIZED_PULLS);
        state_a.clear_transient_transfer_state();
        assert_eq!(state_a.authorized_pulls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn same_account_oversized_offer_and_meta_sync_heal_placeholder_into_self_conv() {
        use lm_proto::FileTransferMetaItem;
        use std::time::Duration;

        let dir_a = TestDir::new("self-offer-and-heal");
        let storage = lm_storage::Storage::open(&dir_a.0).expect("open storage");
        let alice = CoreIdentity::load_or_create(
            &storage.layout().identity_key_path(),
            "Alice",
            "Dept",
            "PC",
            DeviceType::Desktop,
        )
        .expect("create alice");
        let mut cfg = CoreConfig::desktop(&dir_a.0, "Alice", "PC");
        cfg.file_policy.auto_accept_max_bytes_override = Some(64);
        cfg.file_policy.manual_confirm_wait_timeout = Duration::ZERO;
        let (events_tx, mut events_rx) = broadcast::channel(64);
        let (outbox_wake_tx, _) = mpsc::channel(8);
        let (send_queue_tx, _) = mpsc::channel(8);
        let alice_uid = alice.user_id();
        let alice_did = alice.device_id();
        let alice_uid_hex = id_to_hex(&alice_uid);
        let own_phone_did: DeviceId = [0x42u8; 32];
        let own_phone_did_hex = id_to_hex(&own_phone_did);

        let state = Arc::new(SharedCoreState {
            auto_reply_cfg: RwLock::new(cfg.auto_reply.clone()),
            file_policy: RwLock::new(cfg.file_policy.clone()),
            multi_device_file_policy: RwLock::new(
                lm_storage::MultiDeviceFileSettingsConfig::default(),
            ),
            effective_primary_device: RwLock::new(None),
            claimed_transfers: Mutex::new(HashMap::new()),
            max_sort_ts_by_conv: Mutex::new(HashMap::new()),
            allow_nudge: AtomicBool::new(cfg.allow_nudge),
            send_read_receipts: AtomicBool::new(cfg.send_read_receipts),
            config: cfg.clone(),
            storage,
            identity: RwLock::new(
                CoreIdentity::load_or_create(
                    &dir_a.0.join("identity.key"),
                    "Alice",
                    "Dept",
                    "PC",
                    DeviceType::Desktop,
                )
                .expect("reload alice"),
            ),
            profile: RwLock::new(LocalProfileState {
                display_name: "Alice".to_string(),
                department: "Dept".to_string(),
                avatar_hash: None,
                presence: PresenceStatus::Online,
                status_text: String::new(),
                offline_notice: String::new(),
                profile_version: 1,
                updated_at_ms: 1000,
            }),
            network_id: RwLock::new(String::new()),
            network_hash: RwLock::new(lm_crypto::derive_network_hash("")),
            blocked_users: RwLock::new(HashSet::new()),
            revoked_devices: RwLock::new(HashSet::new()),
            pending_revocations: RwLock::new(HashSet::new()),
            device_to_user: RwLock::new(HashMap::new()),
            verified_device_to_user: RwLock::new(HashMap::new()),
            peer_user_pks: RwLock::new(HashMap::new()),
            group_meta_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            raffle_lock: tokio::sync::Mutex::new(()),
            update_manager: Mutex::new(UpdateManagerState::new(cfg.app_version.clone(), None, &[])),
            share_manager: Mutex::new(ShareManagerState::default()),
            clock_authority: RwLock::new(crate::clock::LocalClockAuthority::new_for_device(
                DeviceType::Desktop,
            )),
            app_locked: AtomicBool::new(false),
            events_tx,
            outbox_wake_tx,
            send_queue_tx,
            net: RwLock::new(None),
        });
        state.register_device_user(alice_did, alice_uid);
        state.register_device_user(own_phone_did, alice_uid);

        // 1. CoreFileOfferPolicy oversized offer from own other device must land in SELF_CONV_ID.
        let policy = CoreFileOfferPolicy::new(Arc::clone(&state));
        let offer = FileOffer {
            transfer_id: "tf_self_big".to_string(),
            msg_id: "msg_self_big".to_string(),
            file_id: "tf_self_big".to_string(),
            file_name: "big_video.mp4".to_string(),
            rel_path: String::new(),
            size: 1024,
            blake3_file_hash: [0xAB; 32],
            chunk_size: DEFAULT_CHUNK_SIZE,
            is_cas_media: false,
            mime_type: "video/mp4".to_string(),
        };
        let decision = policy
            .decide_offer(own_phone_did, &offer, &dir_a.0.join("big_video.mp4"), false)
            .await;
        assert!(matches!(
            decision,
            FileOfferDecision::Reject {
                reason: FileRejectReason::TooLargeForAutoAccept,
                ..
            }
        ));
        let big_msg = state
            .storage
            .get_message("msg_self_big".to_string())
            .await
            .expect("query big msg")
            .expect("big msg persisted");
        assert_eq!(big_msg.conv_id, SELF_CONV_ID);
        assert_eq!(big_msg.sender_uid, alice_uid_hex);
        assert!(
            state
                .storage
                .get_conversation(dm_conv_id(&alice_uid))
                .await
                .expect("query dm:<local_uid>")
                .is_none(),
            "must NOT create dm:<local_uid> for same-account oversized offer"
        );
        let big_ft = state
            .storage
            .get_file_transfer("tf_self_big".to_string())
            .await
            .expect("query big ft")
            .expect("big ft persisted");
        assert_eq!(big_ft.state, TransferState::PendingManual);

        // 2. Placeholder created by Stream 0x02 before FileTransferMetaSync heals into SELF_CONV_ID.
        let ghost_conv = format!("dm:{own_phone_did_hex}");
        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: ghost_conv.clone(),
                conv_type: ConversationType::Dm,
                title: own_phone_did_hex[..12].to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 2_000,
            })
            .await
            .expect("upsert ghost conv");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "msg_race".to_string(),
                    conv_id: ghost_conv.clone(),
                    sender_uid: own_phone_did_hex.clone(),
                    sender_did: own_phone_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "notes.txt".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 2_000,
                    sort_ts: 2_000,
                    extra_json: None,
                },
                Some("notes.txt".to_string()),
            )
            .await
            .expect("insert placeholder");
        state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_race".to_string(),
                msg_id: "msg_race".to_string(),
                direction: TransferDirection::Recv,
                peer_did: own_phone_did_hex.clone(),
                file_name: "notes.txt".to_string(),
                rel_path: String::new(),
                total_size: 42,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: Some(id_to_hex(&[0xCD; 32])),
                local_path: dir_a.0.join("notes.txt").to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 42,
                state: TransferState::Done,
                updated_at: 2_000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert race ft");

        // Drain earlier events before invoking meta sync.
        while events_rx.try_recv().is_ok() {}

        let own_peer_info = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: own_phone_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: lm_proto::CAP_MULTI_DEVICE_FILE_PULL,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        handle_incoming_file_transfer_meta_sync(
            &state,
            &own_peer_info,
            FileTransferMetaSync {
                items: vec![
                    FileTransferMetaItem {
                        transfer_id: "tf_race".to_string(),
                        msg_id: "msg_race".to_string(),
                        conv_id: SELF_CONV_ID.to_string(),
                        sender_uid: alice_uid,
                        sender_did: own_phone_did,
                        origin_peer_did: own_phone_did,
                        file_name: "notes.txt".to_string(),
                        rel_path: String::new(),
                        total_size: 42,
                        chunk_size: DEFAULT_CHUNK_SIZE,
                        blake3_hash: Some([0xCD; 32]),
                        created_at_ms: 2_000,
                    },
                    FileTransferMetaItem {
                        transfer_id: "tf_meta_new".to_string(),
                        msg_id: "msg_meta_new".to_string(),
                        conv_id: SELF_CONV_ID.to_string(),
                        sender_uid: alice_uid,
                        sender_did: own_phone_did,
                        origin_peer_did: own_phone_did,
                        file_name: "deck.pptx".to_string(),
                        rel_path: String::new(),
                        total_size: 8192,
                        chunk_size: DEFAULT_CHUNK_SIZE,
                        blake3_hash: Some([0xEF; 32]),
                        created_at_ms: 3_000,
                    },
                ],
            },
        )
        .await;

        let healed = state
            .storage
            .get_message("msg_race".to_string())
            .await
            .expect("query healed")
            .expect("healed msg exists");
        assert_eq!(healed.conv_id, SELF_CONV_ID);
        assert_eq!(healed.sender_uid, alice_uid_hex);
        assert!(
            state
                .storage
                .get_conversation(ghost_conv)
                .await
                .expect("query ghost")
                .is_none(),
            "ghost dm:<peer_did> conversation must be removed after healing"
        );

        let mut saw_msg_race = false;
        let mut saw_msg_new = false;
        let mut saw_pending_new = false;
        while let Ok(ev) = events_rx.try_recv() {
            match ev {
                CoreEvent::MessageReceived { message, .. } if message.msg_id == "msg_race" => {
                    assert_eq!(message.conv_id, SELF_CONV_ID);
                    saw_msg_race = true;
                }
                CoreEvent::MessageReceived { message, .. } if message.msg_id == "msg_meta_new" => {
                    saw_msg_new = true;
                }
                CoreEvent::FileOfferPending { transfer_id, .. } if transfer_id == "tf_meta_new" => {
                    saw_pending_new = true;
                }
                _ => {}
            }
        }
        assert!(saw_msg_race, "expected MessageReceived for healed msg_race");
        assert!(
            !saw_msg_new,
            "must NOT emit duplicate MessageReceived when FileOfferPending is already emitted"
        );
        assert!(
            saw_pending_new,
            "expected FileOfferPending for newly inserted tf_meta_new"
        );

        // 3. Also verify CoreFileOfferPolicy::decide_offer heals a pre-existing placeholder message.
        let ghost_conv_2 = format!("dm:{own_phone_did_hex}");
        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: ghost_conv_2.clone(),
                conv_type: ConversationType::Dm,
                title: own_phone_did_hex[..12].to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 4_000,
            })
            .await
            .expect("upsert ghost conv 2");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "msg_policy_heal".to_string(),
                    conv_id: ghost_conv_2.clone(),
                    sender_uid: own_phone_did_hex.clone(),
                    sender_did: own_phone_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "archive.zip".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 4_000,
                    sort_ts: 4_000,
                    extra_json: None,
                },
                Some("archive.zip".to_string()),
            )
            .await
            .expect("insert policy placeholder");
        let policy_offer = FileOffer {
            transfer_id: "tf_policy_heal".to_string(),
            msg_id: "msg_policy_heal".to_string(),
            file_id: "tf_policy_heal".to_string(),
            file_name: "archive.zip".to_string(),
            rel_path: String::new(),
            size: 2048,
            blake3_file_hash: [0x12; 32],
            chunk_size: DEFAULT_CHUNK_SIZE,
            is_cas_media: false,
            mime_type: "application/zip".to_string(),
        };
        let _ = policy
            .decide_offer(
                own_phone_did,
                &policy_offer,
                &dir_a.0.join("archive.zip"),
                false,
            )
            .await;
        let healed_by_policy = state
            .storage
            .get_message("msg_policy_heal".to_string())
            .await
            .expect("query policy healed")
            .expect("policy healed msg exists");
        assert_eq!(healed_by_policy.conv_id, SELF_CONV_ID);
        assert_eq!(healed_by_policy.sender_uid, alice_uid_hex);
        assert!(
            state
                .storage
                .get_conversation(ghost_conv_2)
                .await
                .expect("query ghost 2")
                .is_none(),
            "ghost dm:<peer_did> must be removed after decide_offer heals placeholder"
        );
    }

    #[tokio::test]
    async fn step3_cancel_during_local_only_hash_does_not_overwrite_done() {
        let dir = TestDir::new("step3-cancel-hash");
        let (state, alice) = make_state(&dir.0, "Alice");
        let alice_uid_hex = id_to_hex(&alice.user_id());
        let alice_did_hex = id_to_hex(&alice.device_id());

        state
            .ensure_conversation_for_id(SELF_CONV_ID, 1_000)
            .await
            .expect("ensure self conv");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_cancel_db".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice_uid_hex.clone(),
                    sender_did: alice_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "a.bin".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 1_000,
                    sort_ts: 1_000,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m_cancel_db");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_cancel_mem".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice_uid_hex,
                    sender_did: alice_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: "b.bin".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: 1_001,
                    sort_ts: 1_001,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m_cancel_mem");

        // Case 1: DB row was already transitioned to Canceled before hash finished.
        let ft_db = FileTransferRecord {
            transfer_id: "tf_cancel_db".to_string(),
            msg_id: "m_cancel_db".to_string(),
            direction: TransferDirection::Send,
            peer_did: alice_did_hex.clone(),
            file_name: "a.bin".to_string(),
            rel_path: String::new(),
            total_size: 128,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: None,
            local_path: dir.0.join("a.bin").to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 128,
            state: TransferState::Canceled,
            updated_at: 1_000,
            has_remote_copy: false,
        };
        state
            .storage
            .upsert_file_transfer(ft_db.clone())
            .await
            .expect("upsert ft_db");
        assert!(
            crate::engine::finalize_local_only_self_transfer(&state, ft_db, 128, [0xAA; 32], 2_000)
                .await
                .is_none(),
            "canceled DB record must not be finalized to Done"
        );
        let after_db = state
            .storage
            .get_file_transfer("tf_cancel_db".to_string())
            .await
            .expect("query after_db")
            .expect("after_db exists");
        assert_eq!(after_db.state, TransferState::Canceled);
        assert!(after_db.blake3_hash.is_none());

        // Case 2: Cancel recorded in-memory (`canceled_transfers`) before DB update landed.
        let ft_mem = FileTransferRecord {
            transfer_id: "tf_cancel_mem".to_string(),
            msg_id: "m_cancel_mem".to_string(),
            direction: TransferDirection::Send,
            peer_did: alice_did_hex,
            file_name: "b.bin".to_string(),
            rel_path: String::new(),
            total_size: 64,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: None,
            local_path: dir.0.join("b.bin").to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 64,
            state: TransferState::Queued,
            updated_at: 1_001,
            has_remote_copy: false,
        };
        state
            .storage
            .upsert_file_transfer(ft_mem.clone())
            .await
            .expect("upsert ft_mem");
        state
            .canceled_transfers
            .lock()
            .expect("lock canceled")
            .insert("tf_cancel_mem".to_string());
        assert!(
            crate::engine::finalize_local_only_self_transfer(&state, ft_mem, 64, [0xBB; 32], 2_001)
                .await
                .is_none(),
            "in-memory canceled record must not be finalized to Done"
        );
        let after_mem = state
            .storage
            .get_file_transfer("tf_cancel_mem".to_string())
            .await
            .expect("query after_mem")
            .expect("after_mem exists");
        assert_ne!(after_mem.state, TransferState::Done);
    }

    #[tokio::test]
    async fn step3_concurrent_sibling_pull_bypasses_primary_stop_key() {
        let dir = TestDir::new("step3-sibling-pull");
        let (state, alice) = make_state(&dir.0, "Alice");
        let alice_uid = alice.user_id();
        let primary_a_did: DeviceId = [0x11u8; 32];
        let secondary_b_did: DeviceId = [0x22u8; 32];

        let src_file = dir.0.join("concurrent.bin");
        std::fs::write(&src_file, b"concurrent read-only serve").expect("write src");

        state
            .ensure_conversation_for_id(SELF_CONV_ID, 1_000)
            .await
            .expect("ensure self conv");
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_conc".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: id_to_hex(&alice_uid),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::File,
                    content: "concurrent.bin".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sending,
                    created_at: 1_000,
                    sort_ts: 1_000,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m_conc");
        state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_conc".to_string(),
                msg_id: "m_conc".to_string(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&primary_a_did),
                file_name: "concurrent.bin".to_string(),
                rel_path: String::new(),
                total_size: 26,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: src_file.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Transferring,
                updated_at: 1_000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert tf_conc");

        // Primary A's active Stream 0x02 holds the main stop_key `tf_conc`.
        let main_tok = state.register_transfer_stop("tf_conc".to_string());

        // Original target A retrying while active still hits the main stop_key guard.
        let target_a_peer = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: primary_a_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let a_resp = handle_incoming_file_pull_request(
            &state,
            &target_a_peer,
            FilePullRequest {
                transfer_id: "tf_conc".to_string(),
            },
        )
        .await;
        assert!(
            matches!(a_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("正在传输")),
            "same target_did must remain blocked by main stop_key, got {a_resp:?}"
        );

        // Sibling own device B uses `serve:tf_conc:<b_did>` instead of conflicting with `tf_conc`.
        // Because `make_state` has no `net`, reaching `网络引擎未就绪` proves it passed the stop_key guard!
        let sibling_b_peer = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: secondary_b_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.0".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        let b_resp = handle_incoming_file_pull_request(
            &state,
            &sibling_b_peer,
            FilePullRequest {
                transfer_id: "tf_conc".to_string(),
            },
        )
        .await;
        assert!(
            matches!(b_resp, FilePullResponse::Rejected { ref reason, .. } if reason.contains("网络引擎未就绪")),
            "sibling device must use independent serve stop_key and not hit 正在传输, got {b_resp:?}"
        );
        assert!(
            state.is_transfer_active("tf_conc"),
            "primary stop_key must remain intact"
        );
        state.unregister_transfer_stop("tf_conc", &main_tok);
    }

    #[tokio::test]
    async fn clock_skew_5min_preserves_causal_order_and_clamps_future_sync() {
        let dir = TestDir::new("clock-skew-5min");
        let (state, alice) = make_state(&dir.0, "Alice");
        let bob_dir = TestDir::new("clock-skew-5min-bob");
        let (_, bob) = make_state(&bob_dir.0, "Bob");
        state
            .record_verified_peer_cert(&bob.device_cert(), Some("Bob"), 1_000)
            .await
            .expect("record bob cert");

        let now_ms = now_unix_ms();
        let now_i64 = now_ms as i64;
        let conv_id = state
            .ensure_dm_conversation(&bob.user_id(), Some("Bob"), now_i64)
            .await
            .expect("ensure dm");
        let bob_peer = ControlHandshakeInfo {
            peer_user_id: bob.user_id(),
            peer_device_id: bob.device_id(),
            peer_cert: bob.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };

        // M1: Alice sends at local T
        let m1_sort = state.next_sort_ts(&conv_id, now_i64).await;
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m1_alice".to_string(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "M1 from Alice".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_i64,
                    sort_ts: m1_sort,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m1");

        // M2: Bob replies while Bob's clock is 5 minutes (300_000 ms) behind Alice.
        let m2_origin = now_ms.saturating_sub(300_000);
        let _ = handle_incoming_chat(
            &state,
            &bob_peer,
            ChatMessage {
                msg_id: "m2_bob".to_string(),
                conv_id: conv_id.clone(),
                group_id: None,
                sender_uid: bob.user_id(),
                sender_did: bob.device_id(),
                msg_type: MessageKind::Text,
                content: "M2 from Bob (-5m)".to_string(),
                reply_to_id: None,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: m2_origin,
            },
        )
        .await;

        // M3: Alice sends again at T + 5ms.
        let m3_origin = now_i64 + 5;
        let m3_sort = state.next_sort_ts(&conv_id, m3_origin).await;
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m3_alice".to_string(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&alice.user_id()),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "M3 from Alice".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: m3_origin,
                    sort_ts: m3_sort,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert m3");

        // M4: Bob replies again at -5m + 10s (still far behind Alice's clock).
        let m4_origin = now_ms.saturating_sub(290_000);
        let _ = handle_incoming_chat(
            &state,
            &bob_peer,
            ChatMessage {
                msg_id: "m4_bob".to_string(),
                conv_id: conv_id.clone(),
                group_id: None,
                sender_uid: bob.user_id(),
                sender_did: bob.device_id(),
                msg_type: MessageKind::Text,
                content: "M4 from Bob (-4m50s)".to_string(),
                reply_to_id: None,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: m4_origin,
            },
        )
        .await;

        let mut msgs = state
            .storage
            .list_messages(conv_id.clone(), None, 20)
            .await
            .expect("list messages");
        msgs.reverse();
        assert_eq!(
            msgs.iter().map(|m| m.msg_id.as_str()).collect::<Vec<_>>(),
            vec!["m1_alice", "m2_bob", "m3_alice", "m4_bob"]
        );
        assert!(msgs[0].sort_ts < msgs[1].sort_ts);
        assert!(msgs[1].sort_ts < msgs[2].sort_ts);
        assert!(msgs[2].sort_ts < msgs[3].sort_ts);
        assert_eq!(msgs[1].created_at, m2_origin as i64);
        assert_eq!(msgs[3].created_at, m4_origin as i64);

        let conv = state
            .storage
            .get_conversation(conv_id.clone())
            .await
            .expect("get conv")
            .expect("conv exists");
        assert_eq!(conv.last_msg_id.as_deref(), Some("m4_bob"));
        assert_eq!(conv.last_msg_at, msgs[3].sort_ts);

        // Historical SyncBatch with a far-future clock (+1 hour) must clamp sort_ts to <= local now
        // while keeping raw `created_at` intact.
        let future_origin = now_unix_ms() + 3_600_000;
        let _ = state
            .apply_sync_batch(
                SyncBatch {
                    scope: SyncScope::SelfAccount,
                    messages: vec![ChatMessage {
                        msg_id: "m_future_sync".to_string(),
                        conv_id: conv_id.clone(),
                        group_id: None,
                        sender_uid: bob.user_id(),
                        sender_did: bob.device_id(),
                        msg_type: MessageKind::Text,
                        content: "future skewed sync msg".to_string(),
                        reply_to_id: None,
                        mentions: Vec::new(),
                        mention_all: false,
                        is_auto_reply: false,
                        created_at_ms: future_origin,
                    }],
                    read_receipts: Vec::new(),
                    recalls: Vec::new(),
                    has_more: false,
                    next_since_ts_ms: future_origin,
                    reactions: Vec::new(),
                    card_actions: Vec::new(),
                    raffle_actions: Vec::new(),
                },
                "self:bob",
                bob.device_id(),
            )
            .await
            .expect("apply future sync batch");
        let future_rec = state
            .storage
            .get_message("m_future_sync".to_string())
            .await
            .expect("get future rec")
            .expect("future rec exists");
        assert_eq!(future_rec.created_at, future_origin as i64);
        assert!(
            future_rec.sort_ts <= (now_unix_ms() as i64) + 5_000,
            "far-future SyncBatch message sort_ts must be clamped near local now"
        );
    }

    #[tokio::test]
    async fn historical_file_transfer_meta_sync_preserves_sort_ts_and_latest_conv_msg() {
        let dir = TestDir::new("hist-file-meta-sync");
        let (state, alice) = make_state(&dir.0, "Alice");
        let alice_uid = alice.user_id();
        let own_phone_did: DeviceId = [0x55u8; 32];

        let now_ms = now_unix_ms();
        let now_i64 = now_ms as i64;
        state
            .ensure_conversation_for_id(SELF_CONV_ID, now_i64)
            .await
            .expect("ensure self conv");

        // Today's latest message already sits at the bottom of `self`.
        let today_sort = state.next_sort_ts(SELF_CONV_ID, now_i64).await;
        state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: "m_today".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: id_to_hex(&alice_uid),
                    sender_did: id_to_hex(&alice.device_id()),
                    msg_type: MessageType::Text,
                    content: "今天最新消息".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_i64,
                    sort_ts: today_sort,
                    extra_json: None,
                },
                None,
            )
            .await
            .expect("insert today msg");

        // A historical 2-day-old file card arrives via FileTransferMetaSync before SyncBatch.
        let two_days_ago_ms = now_ms.saturating_sub(2 * 86_400_000);
        let own_peer = ControlHandshakeInfo {
            peer_user_id: alice_uid,
            peer_device_id: own_phone_did,
            peer_cert: alice.device_cert(),
            app_version: "0.1.1".to_string(),
            capability_flags: lm_proto::CAP_MULTI_DEVICE_FILE_PULL,
            presence: PresenceStatus::Online,
            profile_version: 1,
        };
        handle_incoming_file_transfer_meta_sync(
            &state,
            &own_peer,
            FileTransferMetaSync {
                items: vec![lm_proto::FileTransferMetaItem {
                    transfer_id: "tf_hist_2d".to_string(),
                    msg_id: "m_hist_2d".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: alice_uid,
                    sender_did: own_phone_did,
                    origin_peer_did: own_phone_did,
                    file_name: "两天前归档.pdf".to_string(),
                    rel_path: String::new(),
                    total_size: 4096,
                    chunk_size: DEFAULT_CHUNK_SIZE,
                    blake3_hash: Some([0xAB; 32]),
                    created_at_ms: two_days_ago_ms,
                }],
            },
        )
        .await;

        let hist_rec = state
            .storage
            .get_message("m_hist_2d".to_string())
            .await
            .expect("get hist rec")
            .expect("hist rec exists");
        assert_eq!(hist_rec.created_at, two_days_ago_ms as i64);
        assert_eq!(
            hist_rec.sort_ts, two_days_ago_ms as i64,
            "historical FileTransferMetaSync must preserve historical sort_ts"
        );

        let conv = state
            .storage
            .get_conversation(SELF_CONV_ID.to_string())
            .await
            .expect("get self conv")
            .expect("self conv exists");
        assert_eq!(conv.last_msg_id.as_deref(), Some("m_today"));
        assert_eq!(conv.last_msg_at, today_sort);

        let msgs = state
            .storage
            .list_messages(SELF_CONV_ID.to_string(), None, 10)
            .await
            .expect("list self msgs");
        assert_eq!(
            msgs.iter().map(|m| m.msg_id.as_str()).collect::<Vec<_>>(),
            vec!["m_today", "m_hist_2d"]
        );
    }

    #[tokio::test]
    async fn typing_indicator_normalizes_dm_conv_id_and_preserves_group_conv_id() {
        let dir_bob = TestDir::new("typing-bob");
        let dir_alice = TestDir::new("typing-alice");
        let (bob_state, bob) = make_state(&dir_bob.0, "Bob");
        let (_alice_state, alice) = make_state(&dir_alice.0, "Alice");

        let mut rx = bob_state.events_tx.subscribe();
        let handler = CoreEphemeralHandler::new(Arc::clone(&bob_state));
        let alice_peer = PeerCertIdentity {
            dev_pk: alice.device_keypair().public_key(),
            device_id: alice.device_id(),
        };

        // Alice sends a DM typing indicator addressed from her viewpoint: `dm:<Bob_uid>`.
        let _ = handler
            .handle_frame(
                alice_peer,
                EphemeralFrame::Typing(lm_proto::TypingIndicator {
                    conv_id: dm_conv_id(&bob.user_id()),
                    sender_uid: alice.user_id(),
                    is_typing: true,
                }),
            )
            .await;

        match rx.recv().await.expect("dm typing event emitted") {
            CoreEvent::TypingReceived {
                conv_id,
                sender_uid,
                is_typing,
            } => {
                assert_eq!(conv_id, dm_conv_id(&alice.user_id()));
                assert_eq!(sender_uid, alice.user_id());
                assert!(is_typing);
            }
            other => panic!("unexpected event for dm typing: {other:?}"),
        }

        // Group typing indicator keeps its shared `grp:*` conversation ID intact.
        let group_cid = group_conv_id("team_sync");
        let _ = handler
            .handle_frame(
                alice_peer,
                EphemeralFrame::Typing(lm_proto::TypingIndicator {
                    conv_id: group_cid.clone(),
                    sender_uid: alice.user_id(),
                    is_typing: false,
                }),
            )
            .await;

        match rx.recv().await.expect("group typing event emitted") {
            CoreEvent::TypingReceived {
                conv_id,
                sender_uid,
                is_typing,
            } => {
                assert_eq!(conv_id, group_cid);
                assert_eq!(sender_uid, alice.user_id());
                assert!(!is_typing);
            }
            other => panic!("unexpected event for group typing: {other:?}"),
        }
    }
}
