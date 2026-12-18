//! Postcard binary codecs, length-prefixed stream framing, and UDP datagram encoding/decoding.

use serde::Serialize;
use serde::de::DeserializeOwned;
use tracing::warn;

use crate::{
    BridgeGossip, DiscoveryBeacon, MAX_UDP_DATAGRAM_BYTES, ProtoError, UDP_HEADER_LEN, UDP_MAGIC,
    UdpDatagram, UdpPacketType,
};

/// Serializes any Limes protocol type into compact Postcard bytes.
pub fn encode_postcard<T: Serialize>(value: &T) -> Result<Vec<u8>, ProtoError> {
    Ok(postcard::to_allocvec(value)?)
}

/// Deserializes any Limes protocol type from compact Postcard bytes.
pub fn decode_postcard<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ProtoError> {
    Ok(postcard::from_bytes(bytes)?)
}

/// Encodes `value` as `[u32 LE payload_len][postcard payload]`, enforcing `max_len`.
pub fn encode_length_prefixed<T: Serialize>(
    value: &T,
    max_len: usize,
) -> Result<Vec<u8>, ProtoError> {
    let payload = encode_postcard(value)?;
    if payload.len() > max_len {
        return Err(ProtoError::FrameTooLarge {
            size: payload.len(),
            max: max_len,
        });
    }
    let len_u32 = u32::try_from(payload.len()).map_err(|_| ProtoError::FrameTooLarge {
        size: payload.len(),
        max: max_len,
    })?;
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&len_u32.to_le_bytes());
    framed.extend_from_slice(&payload);
    Ok(framed)
}

/// Decodes a single `[u32 LE payload_len][postcard payload]` frame from `bytes`,
/// returning `(decoded_value, total_bytes_consumed)`.
pub fn decode_length_prefixed<T: DeserializeOwned>(
    bytes: &[u8],
    max_len: usize,
) -> Result<(T, usize), ProtoError> {
    if bytes.len() < 4 {
        return Err(ProtoError::TruncatedFrame {
            expected: 4,
            available: bytes.len(),
        });
    }
    let payload_len = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if payload_len > max_len {
        warn!(
            payload_len,
            max_len, "rejected length-prefixed frame exceeding maximum size"
        );
        return Err(ProtoError::FrameTooLarge {
            size: payload_len,
            max: max_len,
        });
    }
    let total_len = 4usize
        .checked_add(payload_len)
        .ok_or(ProtoError::FrameTooLarge {
            size: payload_len,
            max: max_len,
        })?;
    if bytes.len() < total_len {
        return Err(ProtoError::TruncatedFrame {
            expected: total_len,
            available: bytes.len(),
        });
    }
    let value = decode_postcard(&bytes[4..total_len])?;
    Ok((value, total_len))
}

/// Encodes a `UdpDatagram` as `[b'L', b'M', b'0', b'1', packet_type][postcard payload]`,
/// validating structural bounds and the strict `<= 1200` byte MTU ceiling.
pub fn encode_udp_datagram(datagram: &UdpDatagram) -> Result<Vec<u8>, ProtoError> {
    datagram.validate()?;
    let payload = match datagram {
        UdpDatagram::DiscoveryBeacon(beacon) => encode_postcard(beacon)?,
        UdpDatagram::BridgeGossip(gossip) => encode_postcard(gossip)?,
    };
    let total_len = UDP_HEADER_LEN + payload.len();
    if total_len > MAX_UDP_DATAGRAM_BYTES {
        return Err(ProtoError::DatagramTooLarge {
            size: total_len,
            max: MAX_UDP_DATAGRAM_BYTES,
        });
    }
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&UDP_MAGIC);
    out.push(datagram.packet_type().to_byte());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes and structurally validates a raw UDP discovery datagram (`<= 1200` bytes).
pub fn decode_udp_datagram(bytes: &[u8]) -> Result<UdpDatagram, ProtoError> {
    if bytes.len() < UDP_HEADER_LEN {
        warn!(actual = bytes.len(), "rejected truncated UDP datagram");
        return Err(ProtoError::TruncatedDatagram {
            actual: bytes.len(),
            min: UDP_HEADER_LEN,
        });
    }
    if bytes.len() > MAX_UDP_DATAGRAM_BYTES {
        warn!(
            size = bytes.len(),
            max = MAX_UDP_DATAGRAM_BYTES,
            "rejected oversized UDP datagram"
        );
        return Err(ProtoError::DatagramTooLarge {
            size: bytes.len(),
            max: MAX_UDP_DATAGRAM_BYTES,
        });
    }
    if bytes[..4] != UDP_MAGIC {
        warn!("rejected UDP datagram with invalid magic header");
        return Err(ProtoError::InvalidUdpMagic);
    }

    let packet_type = UdpPacketType::try_from(bytes[4])?;
    let body = &bytes[UDP_HEADER_LEN..];

    let datagram = match packet_type {
        UdpPacketType::DiscoveryBeacon => {
            let beacon: DiscoveryBeacon = decode_postcard(body)?;
            UdpDatagram::DiscoveryBeacon(beacon)
        }
        UdpPacketType::BridgeGossip => {
            let gossip: BridgeGossip = decode_postcard(body)?;
            UdpDatagram::BridgeGossip(gossip)
        }
    };

    datagram.validate()?;
    Ok(datagram)
}
