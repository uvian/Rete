//! Stream `0x01` Control & Chat handshake (`DeviceCert` + `network_hash`) and frame I/O.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 4 (`0x01`):
//! - Exchanges `ControlHello` / `ControlHelloAck` immediately after opening Stream `0x01`.
//! - Verifies protocol version, team `network_hash` isolation, `DeviceCert` cryptographic
//!   signature, and exact binding between `DeviceCert.dev_pk` and the QUIC mTLS certificate key.
//! - Provides typed `ControlFrame` send/receive operations for `ChatMessage` and `DeliveryAck`.

use std::future::Future;
use std::pin::Pin;

use lm_crypto::verify_device_cert;
use lm_proto::{
    ChatMessage, ControlFrame, ControlHello, ControlHelloAck, DeliveryAck, DeviceCert, DeviceId,
    HandshakeRejectReason, HashBytes, MAX_CONTROL_FRAME_BYTES, PROTO_VERSION, PresenceStatus,
    StreamTag, UserId,
};
use quinn::{Connection, RecvStream, SendStream};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tracing::warn;

use crate::NetError;
use crate::framing::{read_frame, write_frame, write_stream_tag};
use crate::tls::PeerCertIdentity;

/// Local node profile advertised during Stream `0x01` `ControlHello` / `ControlHelloAck`.
#[derive(Debug, Clone)]
pub struct LocalControlProfile {
    pub app_version: String,
    pub network_hash: HashBytes,
    pub device_cert: DeviceCert,
    pub capability_flags: u32,
    pub presence: PresenceStatus,
    pub profile_version: u64,
}

/// Optional policy hook checked during incoming Stream `0x01` handshakes (blocked/revoked checks).
pub trait HandshakePolicy: Send + Sync {
    fn check_peer(
        &self,
        _user_id: &UserId,
        _device_id: &DeviceId,
    ) -> Result<(), HandshakeRejectReason> {
        Ok(())
    }
}

/// Default handshake policy accepting all cryptographically valid peers in the same network.
#[derive(Debug, Default, Clone, Copy)]
pub struct AllowAllPolicy;

impl HandshakePolicy for AllowAllPolicy {}

/// Boxed `Send` future alias used by `ControlStreamHandler`.
pub type ControlFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Optional application-level dispatcher for verified Stream `0x01` frames.
///
/// When installed on `NetNodeConfig`, every incoming `ControlFrame` after `ControlHello`
/// handshake is routed here; returning `Some(reply)` writes the reply frame immediately on the
/// same bidirectional stream (enabling `ChatMessage -> DeliveryAck`, `Nudge -> NudgeAck`,
/// `SyncRequest -> SyncBatch`, and `ProfileRequest -> ProfileSync`).
pub trait ControlStreamHandler: Send + Sync {
    fn handle_frame<'a>(
        &'a self,
        peer: &'a ControlHandshakeInfo,
        frame: ControlFrame,
    ) -> ControlFuture<'a, Option<ControlFrame>>;
}

/// Verified peer metadata negotiated during the Stream `0x01` handshake.
#[derive(Debug, Clone)]
pub struct ControlHandshakeInfo {
    pub peer_user_id: UserId,
    pub peer_device_id: DeviceId,
    pub peer_cert: DeviceCert,
    pub app_version: String,
    pub capability_flags: u32,
    pub presence: PresenceStatus,
    pub profile_version: u64,
}

/// Authenticated bidirectional Stream `0x01` (Control & Chat), supporting both direct QUIC
/// streams (`SendStream`/`RecvStream`) and in-relay E2EE streams (`E2eeSendHalf`/`E2eeRecvHalf`).
pub struct ControlStream<S = SendStream, R = RecvStream> {
    send: S,
    recv: R,
    peer: ControlHandshakeInfo,
}

impl<S, R> ControlStream<S, R>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    pub fn peer(&self) -> &ControlHandshakeInfo {
        &self.peer
    }

    pub fn into_parts(self) -> (S, R, ControlHandshakeInfo) {
        (self.send, self.recv, self.peer)
    }

    /// Sends a single `ControlFrame` over Stream `0x01`.
    pub async fn send_frame(&mut self, frame: &ControlFrame) -> Result<(), NetError> {
        write_frame(&mut self.send, frame, MAX_CONTROL_FRAME_BYTES).await
    }

    /// Receives the next `ControlFrame` from Stream `0x01` (`Ok(None)` on clean EOF).
    pub async fn recv_frame(&mut self) -> Result<Option<ControlFrame>, NetError> {
        read_frame(&mut self.recv, MAX_CONTROL_FRAME_BYTES).await
    }

    /// Sends a `ChatMessage` and waits for the matching `DeliveryAck` on this stream.
    pub async fn send_chat_and_wait_ack(
        &mut self,
        msg: ChatMessage,
    ) -> Result<DeliveryAck, NetError> {
        let expected_id = msg.msg_id.clone();
        self.send_frame(&ControlFrame::ChatMessage(msg)).await?;

        match self.recv_frame().await? {
            Some(ControlFrame::DeliveryAck(ack)) if ack.msg_id == expected_id => Ok(ack),
            Some(other) => Err(NetError::UnexpectedFrame {
                expected: "DeliveryAck",
                actual: frame_variant_name(&other),
            }),
            None => Err(NetError::UnexpectedEof),
        }
    }

    /// Gracefully flushes and closes the outbound half of this control stream.
    pub async fn shutdown(&mut self) -> Result<(), NetError> {
        let _ = self.send.shutdown().await;
        Ok(())
    }
}

impl ControlStream<SendStream, RecvStream> {
    /// Gracefully closes the outbound half of this direct QUIC control stream.
    pub fn finish(&mut self) -> Result<(), NetError> {
        let _ = self.send.finish();
        Ok(())
    }
}

/// Opens a new direct Stream `0x01` on `conn`, writes the stream tag, and completes `ControlHello`
/// / `ControlHelloAck` mutual `DeviceCert` authentication.
pub async fn open_control_stream(
    conn: &Connection,
    peer_mtls: PeerCertIdentity,
    local: &LocalControlProfile,
) -> Result<ControlStream<SendStream, RecvStream>, NetError> {
    let (send, recv) = conn.open_bi().await?;
    open_control_stream_on(send, recv, peer_mtls, local).await
}

/// Runs the initiator side of Stream `0x01` over any bidirectional stream (`SendStream`/`RecvStream`
/// or an E2EE relayed stream), writing the `0x01` stream tag and completing `ControlHello`/`Ack`.
pub async fn open_control_stream_on<S, R>(
    mut send: S,
    mut recv: R,
    peer_identity: PeerCertIdentity,
    local: &LocalControlProfile,
) -> Result<ControlStream<S, R>, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    write_stream_tag(&mut send, StreamTag::ControlChat).await?;

    let hello = ControlHello {
        proto_version: PROTO_VERSION,
        app_version: local.app_version.clone(),
        network_hash: local.network_hash,
        device_cert: local.device_cert.clone(),
        capability_flags: local.capability_flags,
        presence: local.presence,
        profile_version: local.profile_version,
    };
    write_frame(
        &mut send,
        &ControlFrame::Hello(hello),
        MAX_CONTROL_FRAME_BYTES,
    )
    .await?;

    let ack = match read_frame::<_, ControlFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await? {
        Some(ControlFrame::HelloAck(ack)) => ack,
        Some(other) => {
            return Err(NetError::UnexpectedFrame {
                expected: "ControlHelloAck",
                actual: frame_variant_name(&other),
            });
        }
        None => return Err(NetError::UnexpectedEof),
    };

    if !ack.accepted {
        return Err(NetError::HandshakeRejected(ack.reject_reason));
    }

    let peer_cert = ack
        .device_cert
        .ok_or(NetError::PeerIdentityMismatch("missing peer DeviceCert"))?;
    let (peer_user_id, peer_device_id) = verify_device_cert(&peer_cert)?;
    if peer_cert.dev_pk != peer_identity.dev_pk || peer_device_id != peer_identity.device_id {
        warn!("rejected ControlHelloAck whose DeviceCert does not match authenticated peer key");
        return Err(NetError::PeerIdentityMismatch(
            "DeviceCert dev_pk does not match authenticated peer identity",
        ));
    }

    Ok(ControlStream {
        send,
        recv,
        peer: ControlHandshakeInfo {
            peer_user_id,
            peer_device_id,
            peer_cert,
            app_version: ack.app_version,
            capability_flags: ack.capability_flags,
            presence: ack.presence,
            profile_version: ack.profile_version,
        },
    })
}

/// Completes the responder side of a Stream `0x01` handshake (after `StreamTag::ControlChat`
/// has already been read from `recv`). Works for both direct QUIC and E2EE relayed streams.
pub async fn accept_control_stream<S, R>(
    mut send: S,
    mut recv: R,
    peer_identity: PeerCertIdentity,
    local: &LocalControlProfile,
    policy: &dyn HandshakePolicy,
) -> Result<ControlStream<S, R>, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    let hello = match read_frame::<_, ControlFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await? {
        Some(ControlFrame::Hello(hello)) => hello,
        Some(other) => {
            return Err(NetError::UnexpectedFrame {
                expected: "ControlHello",
                actual: frame_variant_name(&other),
            });
        }
        None => return Err(NetError::UnexpectedEof),
    };

    if let Err(reason) = validate_incoming_hello(&hello, peer_identity, local, policy) {
        let reject_ack = ControlHelloAck {
            accepted: false,
            reject_reason: Some(reason),
            proto_version: PROTO_VERSION,
            app_version: local.app_version.clone(),
            device_cert: None,
            capability_flags: local.capability_flags,
            presence: local.presence,
            profile_version: local.profile_version,
        };
        let _ = write_frame(
            &mut send,
            &ControlFrame::HelloAck(reject_ack),
            MAX_CONTROL_FRAME_BYTES,
        )
        .await;
        let _ = send.shutdown().await;
        return Err(NetError::HandshakeRejected(Some(reason)));
    }

    let (peer_user_id, peer_device_id) = verify_device_cert(&hello.device_cert)?;

    let ok_ack = ControlHelloAck {
        accepted: true,
        reject_reason: None,
        proto_version: PROTO_VERSION,
        app_version: local.app_version.clone(),
        device_cert: Some(local.device_cert.clone()),
        capability_flags: local.capability_flags,
        presence: local.presence,
        profile_version: local.profile_version,
    };
    write_frame(
        &mut send,
        &ControlFrame::HelloAck(ok_ack),
        MAX_CONTROL_FRAME_BYTES,
    )
    .await?;

    Ok(ControlStream {
        send,
        recv,
        peer: ControlHandshakeInfo {
            peer_user_id,
            peer_device_id,
            peer_cert: hello.device_cert,
            app_version: hello.app_version,
            capability_flags: hello.capability_flags,
            presence: hello.presence,
            profile_version: hello.profile_version,
        },
    })
}

fn validate_incoming_hello(
    hello: &ControlHello,
    peer_mtls: PeerCertIdentity,
    local: &LocalControlProfile,
    policy: &dyn HandshakePolicy,
) -> Result<(), HandshakeRejectReason> {
    if hello.proto_version != PROTO_VERSION {
        return Err(HandshakeRejectReason::UnsupportedVersion);
    }
    if hello.validate().is_err() {
        return Err(HandshakeRejectReason::InvalidCert);
    }
    if hello.network_hash != local.network_hash {
        warn!("rejected ControlHello due to network_hash mismatch");
        return Err(HandshakeRejectReason::NetworkMismatch);
    }
    let (user_id, device_id) =
        verify_device_cert(&hello.device_cert).map_err(|_| HandshakeRejectReason::InvalidCert)?;
    if hello.device_cert.dev_pk != peer_mtls.dev_pk || device_id != peer_mtls.device_id {
        warn!("rejected ControlHello whose DeviceCert dev_pk mismatched mTLS identity");
        return Err(HandshakeRejectReason::InvalidCert);
    }
    policy.check_peer(&user_id, &device_id)?;
    Ok(())
}

fn frame_variant_name(frame: &ControlFrame) -> &'static str {
    match frame {
        ControlFrame::Hello(_) => "Hello",
        ControlFrame::HelloAck(_) => "HelloAck",
        ControlFrame::ProfileRequest(_) => "ProfileRequest",
        ControlFrame::ProfileSync(_) => "ProfileSync",
        ControlFrame::ChatMessage(_) => "ChatMessage",
        ControlFrame::DeliveryAck(_) => "DeliveryAck",
        ControlFrame::ReadReceipt(_) => "ReadReceipt",
        ControlFrame::MessageRecall(_) => "MessageRecall",
        ControlFrame::Nudge(_) => "Nudge",
        ControlFrame::NudgeAck(_) => "NudgeAck",
        ControlFrame::GroupAnnouncement(_) => "GroupAnnouncement",
        ControlFrame::GroupMetaSync(_) => "GroupMetaSync",
        ControlFrame::SyncRequest(_) => "SyncRequest",
        ControlFrame::SyncBatch(_) => "SyncBatch",
        ControlFrame::DeviceRevocation(_) => "DeviceRevocation",
        ControlFrame::MessageReaction(_) => "MessageReaction",
        ControlFrame::CardAction(_) => "CardAction",
        ControlFrame::RaffleAction(_) => "RaffleAction",
        ControlFrame::UpdateAnnounce(_) => "UpdateAnnounce",
        ControlFrame::UpdateQuery(_) => "UpdateQuery",
        ControlFrame::UpdatePackageRequest(_) => "UpdatePackageRequest",
        ControlFrame::ShareMetaRequest(_) => "ShareMetaRequest",
        ControlFrame::ShareMetaResponse(_) => "ShareMetaResponse",
        ControlFrame::ShareListRequest(_) => "ShareListRequest",
        ControlFrame::ShareListResponse(_) => "ShareListResponse",
        ControlFrame::ShareSearchRequest(_) => "ShareSearchRequest",
        ControlFrame::ShareSearchResponse(_) => "ShareSearchResponse",
        ControlFrame::SharePullRequest(_) => "SharePullRequest",
        ControlFrame::SharePullResponse(_) => "SharePullResponse",
        ControlFrame::FilePullRequest(_) => "FilePullRequest",
        ControlFrame::FilePullResponse(_) => "FilePullResponse",
        ControlFrame::FileTransferMetaSync(_) => "FileTransferMetaSync",
        ControlFrame::MultiDeviceFilePolicySync(_) => "MultiDeviceFilePolicySync",
        ControlFrame::FileTransferClaimSync(_) => "FileTransferClaimSync",
        ControlFrame::BurnRevealSync(_) => "BurnRevealSync",
        ControlFrame::GroupMetaSyncV2(_) => "GroupMetaSyncV2",
        ControlFrame::GroupAvatarRequest(_) => "GroupAvatarRequest",
    }
}
