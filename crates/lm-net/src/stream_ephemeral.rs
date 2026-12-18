//! Stream `0x04` non-persisted ephemeral frames (same-account clipboard sync, typing, ping/pong).
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 4 (`0x04`):
//! - Works identically over direct QUIC streams and inside Stream `0x03` E2EE relay tunnels.
//! - Passes the authenticated `PeerCertIdentity` to the application handler so `lm-core` can
//!   strictly enforce same-`UserID` verified-device trust on `ClipboardSync`.

use std::future::Future;
use std::pin::Pin;

use lm_proto::{EphemeralFrame, MAX_CONTROL_FRAME_BYTES, StreamTag};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

use crate::NetError;
use crate::framing::{read_frame, write_frame, write_stream_tag};
use crate::tls::PeerCertIdentity;

/// Boxed `Send` future alias used by `EphemeralStreamHandler`.
pub type EphemeralFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Application handler for incoming Stream `0x04` ephemeral frames.
pub trait EphemeralStreamHandler: Send + Sync {
    /// Handles a decoded `EphemeralFrame` from an authenticated peer device.
    /// Returns an optional reply frame (e.g., `EphemeralFrame::Pong`) to send back immediately.
    fn handle_frame<'a>(
        &'a self,
        peer: PeerCertIdentity,
        frame: EphemeralFrame,
    ) -> EphemeralFuture<'a, Option<EphemeralFrame>>;
}

/// Sends a single `EphemeralFrame` over any bidirectional stream (`StreamTag::Ephemeral`)
/// and optionally awaits a single reply frame.
pub async fn send_ephemeral_on<S, R>(
    mut send: S,
    mut recv: R,
    frame: EphemeralFrame,
    expect_reply: bool,
) -> Result<Option<EphemeralFrame>, NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    write_stream_tag(&mut send, StreamTag::Ephemeral).await?;
    write_frame(&mut send, &frame, MAX_CONTROL_FRAME_BYTES).await?;
    let _ = send.shutdown().await;

    if expect_reply {
        let reply = read_frame::<_, EphemeralFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await?;
        Ok(reply)
    } else {
        Ok(None)
    }
}

/// Handles incoming Stream `0x04` frames after `StreamTag::Ephemeral` has already been read.
pub async fn accept_ephemeral_stream<S, R>(
    mut send: S,
    mut recv: R,
    peer: PeerCertIdentity,
    handler: &dyn EphemeralStreamHandler,
) -> Result<(), NetError>
where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    while let Some(frame) =
        read_frame::<_, EphemeralFrame>(&mut recv, MAX_CONTROL_FRAME_BYTES).await?
    {
        if let Some(reply) = handler.handle_frame(peer, frame).await {
            write_frame(&mut send, &reply, MAX_CONTROL_FRAME_BYTES).await?;
        }
    }
    let _ = send.shutdown().await;
    Ok(())
}
