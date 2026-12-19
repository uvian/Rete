//! Strongly-typed error surface exported across UniFFI to Kotlin.

use lm_core::CoreError;
use lm_proto::ProtoError;
use lm_storage::StorageError;

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum FfiError {
    #[error("engine not started or already shut down")]
    NotRunning,
    #[error("invalid argument: {msg}")]
    InvalidArgument { msg: String },
    #[error("storage error: {msg}")]
    Storage { msg: String },
    #[error("network error: {msg}")]
    Network { msg: String },
    #[error("pairing error: {msg}")]
    Pairing { msg: String },
    #[error("transfer error: {msg}")]
    Transfer { msg: String },
    #[error("peer offline or blocked: {msg}")]
    PeerUnavailable { msg: String },
    #[error("rate limited: {msg}")]
    RateLimited { msg: String },
    #[error("app lock error: {msg}")]
    AppLock { msg: String },
    #[error("internal error: {msg}")]
    Internal { msg: String },
}

impl From<CoreError> for FfiError {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::InvalidArgument(msg) => Self::InvalidArgument { msg },
            CoreError::Storage(e) => Self::Storage { msg: e.to_string() },
            CoreError::Net(e) => Self::Network { msg: e.to_string() },
            CoreError::PairingExpired => Self::Pairing {
                msg: "pairing QR code expired or already consumed".to_string(),
            },
            CoreError::PairingRejected(msg) => Self::Pairing { msg },
            CoreError::TransferNotFound(id) => Self::Transfer {
                msg: format!("pending transfer not found or offer stream closed: {id}"),
            },
            CoreError::PeerBlocked => Self::PeerUnavailable {
                msg: "target peer is blocked locally".to_string(),
            },
            CoreError::PeerOffline => Self::PeerUnavailable {
                msg: "target peer has no reachable online devices".to_string(),
            },
            CoreError::NudgeRateLimited { retry_after_secs } => Self::RateLimited {
                msg: format!("nudge rate limited; retry after {retry_after_secs}s"),
            },
            CoreError::AppLockNotConfigured => Self::AppLock {
                msg: "app lock is not configured".to_string(),
            },
            CoreError::ShuttingDown => Self::NotRunning,
            other => Self::Internal {
                msg: other.to_string(),
            },
        }
    }
}

impl From<StorageError> for FfiError {
    fn from(err: StorageError) -> Self {
        Self::Storage {
            msg: err.to_string(),
        }
    }
}

impl From<ProtoError> for FfiError {
    fn from(err: ProtoError) -> Self {
        Self::InvalidArgument {
            msg: err.to_string(),
        }
    }
}
