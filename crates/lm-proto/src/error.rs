//! Strongly typed wire protocol and validation errors.

use thiserror::Error;

/// Errors produced during Limes protocol validation or Postcard wire serialization.
#[derive(Debug, Error)]
pub enum ProtoError {
    /// Postcard binary encoding or decoding failed.
    #[error("postcard codec error: {0}")]
    Codec(#[from] postcard::Error),

    /// UDP datagram header did not start with the `LM01` magic bytes.
    #[error("invalid UDP magic header")]
    InvalidUdpMagic,

    /// UDP datagram was shorter than the mandatory 5-byte header.
    #[error("truncated UDP datagram: {actual} bytes (minimum {min})")]
    TruncatedDatagram { actual: usize, min: usize },

    /// UDP datagram exceeded the 1200-byte MTU safety ceiling.
    #[error("UDP datagram too large: {size} bytes (maximum {max})")]
    DatagramTooLarge { size: usize, max: usize },

    /// Unrecognized UDP packet type byte.
    #[error("unknown UDP packet type: 0x{0:02x}")]
    UnknownUdpPacketType(u8),

    /// Unrecognized QUIC stream tag byte.
    #[error("unknown QUIC stream tag: 0x{0:02x}")]
    UnknownStreamTag(u8),

    /// Frame length exceeded the configured safety bound.
    #[error("frame too large: {size} bytes (maximum {max})")]
    FrameTooLarge { size: usize, max: usize },

    /// Length-prefixed buffer was incomplete.
    #[error("truncated frame: expected {expected} bytes, available {available}")]
    TruncatedFrame { expected: usize, available: usize },

    /// Invalid protocol version (e.g., 0 or unsupported).
    #[error("unsupported protocol version: {0}")]
    InvalidProtoVersion(u16),

    /// String or binary field exceeded its specification byte/char limit.
    #[error("field `{field}` too long: {actual} (maximum {max})")]
    FieldTooLong {
        field: &'static str,
        actual: usize,
        max: usize,
    },

    /// `BridgeGossip` violated the mandatory `TTL == 1` anti-loop rule.
    #[error("invalid bridge gossip TTL: {0} (must be 1)")]
    InvalidGossipTtl(u8),

    /// `BridgeGossip` chunk metadata was malformed.
    #[error("invalid gossip chunk header: index {index}, total {total}")]
    InvalidChunkHeader { index: u8, total: u8 },

    /// Generic field invariant violation.
    #[error("invalid field `{field}`: {reason}")]
    InvalidField {
        field: &'static str,
        reason: &'static str,
    },
}
