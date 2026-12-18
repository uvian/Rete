//! Stream `0x05` one-time QR pairing transport (Desktop <-> Android/Secondary device).
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 1 & Section 4 (`0x05`):
//! - Works identically over direct QUIC streams and inside Stream `0x03` E2EE relay tunnels.
//! - Authenticates both sides via one-time 32-byte `pairing_secret` + ephemeral X25519 + HKDF-SHA256
//!   + ChaCha20-Poly1305 (`PairingClientHandshake` / `PairingServerHandshake`).
//! - Desktop issues ONLY a signed `DeviceCert` and profile metadata (never `user_sk`).

use std::future::Future;
use std::pin::Pin;

use lm_crypto::{E2eeSession, PairingClientHandshake};
use lm_proto::{
    MAX_CONTROL_FRAME_BYTES, PairingClientHello, PairingFrame, PairingReject, PairingRequest,
    PairingResponse, PairingServerHello, StreamTag, decode_postcard, encode_postcard,
};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tracing::warn;

use crate::NetError;
use crate::framing::{read_frame, write_frame, write_stream_tag};

/// Boxed `Send` future alias used by `lm-net` async stream handlers.
pub type PairingFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Server-side handler implemented by `lm-core` for incoming Stream `0x05` QR pairing requests.
pub trait PairingHandler: Send + Sync {
    /// Verifies `client_hello` against the currently active, unexpired one-time `pairing_secret`
    /// and returns `(PairingServerHello, E2eeSession)` on success.
    ///
    /// Implementations MUST ensure a valid pairing secret is consumed/invalidated for single use.
    fn accept_client_hello(
        &self,
        client_hello: &PairingClientHello,
    ) -> Result<(PairingServerHello, E2eeSession), String>;

    /// Issues a least-privilege `DeviceCert` + profile response (NEVER exporting `user_sk`)
    /// for the decrypted `PairingRequest`.
    fn handle_pairing_request<'a>(
        &'a self,
        request: PairingRequest,
    ) -> PairingFuture<'a, Result<PairingResponse, String>>;
}

/// Runs the initiator (joining device) side of Stream `0x05` over any bidirectional stream
/// (`SendStream`/`RecvStream` or an E2EE relayed stream).
pub async fn run_pairing_stream_on<S, R>(
    mut send: S,
    mut recv: R,
    pairing_secret: [u8; 32],
    request: PairingRequest,
) -> Result<PairingResponse, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    request.validate()?;
    write_stream_tag(&mut send, StreamTag::Pairing).await?;

    let (client_state, client_hello) = PairingClientHandshake::start(pairing_secret);
    write_frame(
        &mut send,
        &PairingFrame::ClientHello(client_hello),
        MAX_CONTROL_FRAME_BYTES,
    )
    .await?;

    let server_hello =
        match read_frame::<_, PairingFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await? {
            Some(PairingFrame::ServerHello(sh)) => sh,
            Some(PairingFrame::Reject(rej)) => return Err(NetError::PairingRejected(rej.reason)),
            Some(other) => {
                return Err(NetError::UnexpectedFrame {
                    expected: "PairingServerHello",
                    actual: pairing_frame_name(&other),
                });
            }
            None => return Err(NetError::UnexpectedEof),
        };

    let mut session = client_state.finish(&server_hello)?;
    let req_bytes = encode_postcard(&request)?;
    let ct_req = session.encrypt_payload(&req_bytes)?;
    write_frame(
        &mut send,
        &PairingFrame::EncryptedPayload(ct_req),
        MAX_CONTROL_FRAME_BYTES,
    )
    .await?;
    let _ = send.shutdown().await;

    let ct_resp = match read_frame::<_, PairingFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await? {
        Some(PairingFrame::EncryptedPayload(ct)) => ct,
        Some(PairingFrame::Reject(rej)) => return Err(NetError::PairingRejected(rej.reason)),
        Some(other) => {
            return Err(NetError::UnexpectedFrame {
                expected: "PairingEncryptedPayload",
                actual: pairing_frame_name(&other),
            });
        }
        None => return Err(NetError::UnexpectedEof),
    };

    let resp_bytes = session.decrypt_payload(&ct_resp)?;
    let response: PairingResponse = decode_postcard(&resp_bytes)?;
    Ok(response)
}

/// Runs the responder (desktop primary device) side of Stream `0x05` after `StreamTag::Pairing`
/// has already been read from `recv`.
pub async fn accept_pairing_stream<S, R>(
    mut send: S,
    mut recv: R,
    handler: &dyn PairingHandler,
) -> Result<(), NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    let client_hello =
        match read_frame::<_, PairingFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await? {
            Some(PairingFrame::ClientHello(ch)) => ch,
            Some(other) => {
                return Err(NetError::UnexpectedFrame {
                    expected: "PairingClientHello",
                    actual: pairing_frame_name(&other),
                });
            }
            None => return Err(NetError::UnexpectedEof),
        };

    let (server_hello, mut session) = match handler.accept_client_hello(&client_hello) {
        Ok(pair) => pair,
        Err(reason) => {
            warn!(%reason, "rejected incoming Stream 0x05 PairingClientHello");
            send_pairing_reject(&mut send, reason).await;
            return Ok(());
        }
    };

    write_frame(
        &mut send,
        &PairingFrame::ServerHello(server_hello),
        MAX_CONTROL_FRAME_BYTES,
    )
    .await?;

    let ct_req = match read_frame::<_, PairingFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await? {
        Some(PairingFrame::EncryptedPayload(ct)) => ct,
        Some(PairingFrame::Reject(rej)) => return Err(NetError::PairingRejected(rej.reason)),
        Some(other) => {
            return Err(NetError::UnexpectedFrame {
                expected: "PairingEncryptedPayload",
                actual: pairing_frame_name(&other),
            });
        }
        None => return Err(NetError::UnexpectedEof),
    };

    let req_bytes = match session.decrypt_payload(&ct_req) {
        Ok(pt) => pt,
        Err(err) => {
            send_pairing_reject(&mut send, format!("decrypt failed: {err}")).await;
            return Err(NetError::Crypto(err));
        }
    };
    let request: PairingRequest = match decode_postcard(&req_bytes) {
        Ok(req) => req,
        Err(err) => {
            send_pairing_reject(&mut send, format!("invalid request: {err}")).await;
            return Err(NetError::Proto(err));
        }
    };
    if let Err(err) = request.validate() {
        send_pairing_reject(&mut send, err.to_string()).await;
        return Err(NetError::Proto(err));
    }

    match handler.handle_pairing_request(request).await {
        Ok(response) => {
            let resp_bytes = encode_postcard(&response)?;
            let ct_resp = session.encrypt_payload(&resp_bytes)?;
            write_frame(
                &mut send,
                &PairingFrame::EncryptedPayload(ct_resp),
                MAX_CONTROL_FRAME_BYTES,
            )
            .await?;
            let _ = send.shutdown().await;
            Ok(())
        }
        Err(reason) => {
            warn!(%reason, "rejected incoming Stream 0x05 PairingRequest");
            send_pairing_reject(&mut send, reason).await;
            Ok(())
        }
    }
}

async fn send_pairing_reject<S: AsyncWrite + Unpin>(send: &mut S, reason: String) {
    let _ = write_frame(
        send,
        &PairingFrame::Reject(PairingReject { reason }),
        MAX_CONTROL_FRAME_BYTES,
    )
    .await;
    let _ = send.shutdown().await;
}

fn pairing_frame_name(frame: &PairingFrame) -> &'static str {
    match frame {
        PairingFrame::ClientHello(_) => "ClientHello",
        PairingFrame::ServerHello(_) => "ServerHello",
        PairingFrame::EncryptedPayload(_) => "EncryptedPayload",
        PairingFrame::Reject(_) => "Reject",
    }
}
