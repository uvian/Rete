//! Implementations of `lm-net` stream and policy hooks wired to [`SharedCoreState`]:
//! - [`CoreHandshakePolicy`] (blocklist + device revocation enforcement on Stream `0x01`)
//! - [`CoreControlHandler`] (Stream `0x01` Control & Chat frames)
//! - [`CoreEphemeralHandler`] (Stream `0x04` same-account ClipboardSync, Typing, Ping/Pong)
//! - [`CorePairingHandler`] (Stream `0x05` one-time QR pairing issuing ONLY `DeviceCert`)
//! - [`CoreFileOfferPolicy`] (Stream `0x02` blocklist + desktop/Android threshold `pending_manual`)

mod chat;
mod ephemeral;
mod file_sync;
mod group;
mod sync;
#[cfg(test)]
mod tests;

pub use ephemeral::CoreEphemeralHandler;
pub use file_sync::CoreFileOfferPolicy;
pub(crate) use file_sync::is_peer_allowed_for_cabinet;

use std::sync::Arc;

use lm_crypto::PairingServerHandshake;
use lm_net::{
    ControlFuture, ControlHandshakeInfo, ControlStreamHandler, HandshakePolicy, PairingFuture,
    PairingHandler,
};
use lm_proto::{
    ControlFrame, DeviceId, HandshakeRejectReason, PairingClientHello, PairingRequest,
    PairingResponse, PairingServerHello, UserId,
};
use lm_storage::DeviceRecord;
use tracing::{info, warn};

use self::chat::{
    handle_incoming_burn_reveal_sync, handle_incoming_card_action, handle_incoming_chat,
    handle_incoming_nudge, handle_incoming_raffle_action, handle_incoming_reaction,
    handle_incoming_read_receipt, handle_incoming_recall,
};
use self::file_sync::{
    handle_incoming_file_pull_request, handle_incoming_file_transfer_claim_sync,
    handle_incoming_file_transfer_meta_sync, handle_incoming_multi_device_file_policy_sync,
    handle_incoming_share_list_request, handle_incoming_share_meta_push,
    handle_incoming_share_meta_request, handle_incoming_share_pull_request,
    handle_incoming_share_search_request,
};
use self::group::{
    handle_incoming_group_announcement, handle_incoming_group_avatar_request,
    handle_incoming_group_meta, handle_incoming_group_meta_v2,
};
use self::sync::{
    handle_incoming_device_revocation, handle_incoming_profile_sync, handle_incoming_sync_request,
    handle_incoming_update_announce, handle_incoming_update_package_request,
    handle_incoming_update_query,
};
use crate::events::CoreEvent;
use crate::identity::{id_to_hex, now_unix_ms};
use crate::state::{SharedCoreState, device_type_to_kind};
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

pub(super) async fn handle_control_frame(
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
        ControlFrame::GroupMetaSyncV2(meta) => {
            handle_incoming_group_meta_v2(state, peer, *meta).await;
            None
        }
        ControlFrame::GroupAvatarRequest(req) => {
            handle_incoming_group_avatar_request(state, peer, req)
                .await
                .map(|m| ControlFrame::GroupMetaSyncV2(Box::new(m)))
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
        ControlFrame::BurnRevealSync(sync) => {
            handle_incoming_burn_reveal_sync(state, peer, sync).await;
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
    ) -> Result<(PairingServerHello, lm_crypto::E2eeSession), String> {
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
