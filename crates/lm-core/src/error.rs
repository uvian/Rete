//! Strongly-typed error definitions for `lm-core`.

use thiserror::Error;

/// Unified error type returned by `LimesCore` APIs.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("storage error: {0}")]
    Storage(#[from] lm_storage::StorageError),

    #[error("network error: {0}")]
    Net(#[from] lm_net::NetError),

    #[error("crypto error: {0}")]
    Crypto(#[from] lm_crypto::CryptoError),

    #[error("protocol error: {0}")]
    Proto(#[from] lm_proto::ProtoError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error(
        "operation requires primary account master key (not available on paired secondary devices)"
    )]
    NotPrimaryDevice,

    #[error("target peer is blocked locally")]
    PeerBlocked,

    #[error("target peer has no reachable online devices")]
    PeerOffline,

    #[error("nudge rate limited; retry after {retry_after_secs}s")]
    NudgeRateLimited { retry_after_secs: u16 },

    #[error("group not found: {0}")]
    GroupNotFound(String),

    #[error("operation requires group owner privilege")]
    NotGroupOwner,

    #[error("pending transfer not found or already resolved: {0}")]
    TransferNotFound(String),

    #[error("pairing QR code expired or already consumed")]
    PairingExpired,

    #[error("pairing rejected: {0}")]
    PairingRejected(String),

    #[error("app lock is not configured")]
    AppLockNotConfigured,

    #[error("unexpected protocol reply: expected {expected}, got {actual}")]
    UnexpectedReply {
        expected: &'static str,
        actual: String,
    },

    #[error("background task join error: {0}")]
    TaskJoin(String),

    #[error("core engine is shutting down")]
    ShuttingDown,
}
