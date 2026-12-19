//! Strongly-typed error definitions for `lm-net`.

use lm_proto::{FileRejectReason, HandshakeRejectReason, RelayRejectReason, StreamTag};
use thiserror::Error;

/// Unified error type returned by `lm-net` networking, discovery, and stream operations.
#[derive(Debug, Error)]
pub enum NetError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("protocol error: {0}")]
    Proto(#[from] lm_proto::ProtoError),

    #[error("crypto error: {0}")]
    Crypto(#[from] lm_crypto::CryptoError),

    #[error("storage error: {0}")]
    Storage(#[from] lm_storage::StorageError),

    #[error("TLS certificate generation error: {0}")]
    CertGen(String),

    #[error("TLS configuration error: {0}")]
    Tls(#[from] rustls::Error),

    #[error("QUIC configuration error: {0}")]
    QuicConfig(String),

    #[error("QUIC connect error: {0}")]
    QuicConnect(#[from] quinn::ConnectError),

    #[error("QUIC connection error: {0}")]
    QuicConnection(#[from] quinn::ConnectionError),

    #[error("QUIC stream write error: {0}")]
    QuicWrite(#[from] quinn::WriteError),

    #[error("QUIC stream read error: {0}")]
    QuicRead(#[from] quinn::ReadExactError),

    #[error("QUIC stream closed unexpectedly")]
    UnexpectedEof,

    #[error("invalid peer X.509 certificate: {0}")]
    InvalidPeerCert(&'static str),

    #[error("peer certificate identity mismatch: {0}")]
    PeerIdentityMismatch(&'static str),

    #[error("control handshake rejected: {0:?}")]
    HandshakeRejected(Option<HandshakeRejectReason>),

    #[error("unexpected protocol frame: expected {expected}, got {actual}")]
    UnexpectedFrame {
        expected: &'static str,
        actual: &'static str,
    },

    #[error("unsupported QUIC stream tag in direct transport: {0:?}")]
    UnsupportedStreamTag(StreamTag),

    #[error("relay tunnel rejected by bridge: {0:?}")]
    RelayRejected(RelayRejectReason),

    #[error("relay tunnel closed after idle timeout")]
    RelayIdleTimeout,

    #[error("no direct or relayed route available for peer {device_id}")]
    PeerUnreachable { device_id: String },

    #[error("file transfer rejected ({reason:?}): {detail}")]
    TransferRejected {
        reason: FileRejectReason,
        detail: String,
    },

    #[error("file transfer interrupted after {transferred}B: {reason}")]
    TransferInterrupted { transferred: u64, reason: String },

    #[error("file transfer paused after {transferred}B")]
    TransferPaused { transferred: u64 },

    #[error("file transfer canceled for file_id={file_id}")]
    TransferCanceled { file_id: String },

    #[error("pairing rejected: {0}")]
    PairingRejected(String),

    #[error("invalid network configuration: {0}")]
    InvalidConfig(&'static str),

    #[error("background task join error: {0}")]
    TaskJoin(String),

    #[error("internal channel closed")]
    ChannelClosed,
}
