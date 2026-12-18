//! Async QUIC stream tag and `[u32 LE len][postcard payload]` framing helpers.

use lm_proto::{ProtoError, StreamTag, decode_postcard, encode_length_prefixed};
use quinn::{RecvStream, SendStream};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tracing::warn;

use crate::NetError;

/// Writes the leading 1-byte `StreamTag` discriminator on a freshly opened QUIC stream.
pub async fn write_stream_tag(send: &mut SendStream, tag: StreamTag) -> Result<(), NetError> {
    send.write_all(&[tag.to_byte()]).await?;
    Ok(())
}

/// Reads and validates the leading 1-byte `StreamTag` discriminator from an accepted QUIC stream.
pub async fn read_stream_tag(recv: &mut RecvStream) -> Result<StreamTag, NetError> {
    let mut byte = [0u8; 1];
    recv.read_exact(&mut byte).await.map_err(|err| match err {
        quinn::ReadExactError::FinishedEarly(_) => NetError::UnexpectedEof,
        other => NetError::QuicRead(other),
    })?;
    Ok(StreamTag::try_from(byte[0])?)
}

/// Serializes `frame` as `[u32 LE payload_len][postcard payload]` (bounded by `max_len`) and
/// writes it to `send`.
pub async fn write_frame<T: Serialize>(
    send: &mut SendStream,
    frame: &T,
    max_len: usize,
) -> Result<(), NetError> {
    let encoded = encode_length_prefixed(frame, max_len)?;
    send.write_all(&encoded).await?;
    Ok(())
}

/// Reads a single `[u32 LE payload_len][postcard payload]` frame from `recv`.
///
/// - Returns `Ok(None)` on clean EOF at a frame boundary.
/// - Rejects any `payload_len > max_len` BEFORE allocating memory to prevent OOM DoS.
pub async fn read_frame<T: DeserializeOwned>(
    recv: &mut RecvStream,
    max_len: usize,
) -> Result<Option<T>, NetError> {
    let mut len_buf = [0u8; 4];
    let mut read_so_far = 0usize;
    while read_so_far < 4 {
        match recv.read(&mut len_buf[read_so_far..]).await {
            Ok(Some(0)) => continue,
            Ok(Some(n)) => read_so_far += n,
            Ok(None) => {
                if read_so_far == 0 {
                    return Ok(None);
                }
                return Err(NetError::UnexpectedEof);
            }
            Err(err) => return Err(NetError::QuicRead(quinn::ReadExactError::ReadError(err))),
        }
    }

    let payload_len = u32::from_le_bytes(len_buf) as usize;
    if payload_len > max_len {
        warn!(
            payload_len,
            max_len, "rejected QUIC stream frame exceeding maximum payload size"
        );
        return Err(NetError::Proto(ProtoError::FrameTooLarge {
            size: payload_len,
            max: max_len,
        }));
    }

    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        recv.read_exact(&mut payload)
            .await
            .map_err(|err| match err {
                quinn::ReadExactError::FinishedEarly(_) => NetError::UnexpectedEof,
                other => NetError::QuicRead(other),
            })?;
    }

    let decoded = decode_postcard(&payload)?;
    Ok(Some(decoded))
}
