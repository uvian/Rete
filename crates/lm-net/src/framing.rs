//! Async stream tag and `[u32 LE len][postcard payload]` framing helpers.
//!
//! Generic over `tokio::io::AsyncRead` / `AsyncWrite` so direct QUIC streams (`quinn::SendStream` /
//! `RecvStream`) and in-relay E2EE streams (`E2eeSendHalf` / `E2eeRecvHalf`) share identical framing.

use std::io::ErrorKind;

use lm_proto::{ProtoError, StreamTag, decode_postcard, encode_length_prefixed};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tracing::warn;

use crate::NetError;

/// Writes the leading 1-byte `StreamTag` discriminator on a freshly opened stream.
pub async fn write_stream_tag<W>(send: &mut W, tag: StreamTag) -> Result<(), NetError>
where
    W: AsyncWrite + Unpin,
{
    send.write_all(&[tag.to_byte()]).await?;
    send.flush().await?;
    Ok(())
}

/// Reads and validates the leading 1-byte `StreamTag` discriminator from an accepted stream.
pub async fn read_stream_tag<R>(recv: &mut R) -> Result<StreamTag, NetError>
where
    R: AsyncRead + Unpin,
{
    let mut byte = [0u8; 1];
    recv.read_exact(&mut byte).await.map_err(|err| {
        if err.kind() == ErrorKind::UnexpectedEof {
            NetError::UnexpectedEof
        } else {
            NetError::Io(err)
        }
    })?;
    Ok(StreamTag::try_from(byte[0])?)
}

/// Serializes `frame` as `[u32 LE payload_len][postcard payload]` (bounded by `max_len`) and
/// writes it to `send`.
pub async fn write_frame<W, T>(send: &mut W, frame: &T, max_len: usize) -> Result<(), NetError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let encoded = encode_length_prefixed(frame, max_len)?;
    send.write_all(&encoded).await?;
    send.flush().await?;
    Ok(())
}

/// Reads a single `[u32 LE payload_len][postcard payload]` frame from `recv`.
///
/// - Returns `Ok(None)` on clean EOF at a frame boundary.
/// - Rejects any `payload_len > max_len` BEFORE allocating memory to prevent OOM DoS.
pub async fn read_frame<R, T>(recv: &mut R, max_len: usize) -> Result<Option<T>, NetError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        match recv.read(&mut len_buf[read_so_far..]).await {
            Ok(0) => {
                if read_so_far == 0 {
                    return Ok(None);
                }
                return Err(NetError::UnexpectedEof);
            }
            Ok(n) => read_so_far += n,
            Err(err) => return Err(NetError::Io(err)),
        }
    }

    let payload_len = u32::from_le_bytes(len_buf) as usize;
    if payload_len > max_len {
        warn!(
            payload_len,
            max_len, "rejected stream frame exceeding maximum payload size"
        );
        return Err(NetError::Proto(ProtoError::FrameTooLarge {
            size: payload_len,
            max: max_len,
        }));
    }

    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        recv.read_exact(&mut payload).await.map_err(|err| {
            if err.kind() == ErrorKind::UnexpectedEof {
                NetError::UnexpectedEof
            } else {
                NetError::Io(err)
            }
        })?;
    }

    let decoded = decode_postcard(&payload)?;
    Ok(Some(decoded))
}
