use std::sync::Arc;

use lm_net::{EphemeralFuture, EphemeralStreamHandler, PeerCertIdentity};
use lm_proto::EphemeralFrame;
use tracing::warn;

use crate::events::CoreEvent;
use crate::identity::{dm_conv_id, now_unix_ms};
use crate::state::SharedCoreState;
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
