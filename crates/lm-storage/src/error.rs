//! Strongly-typed error definitions for `lm-storage`.

use std::path::PathBuf;

use thiserror::Error;

/// Unified error type returned by all `lm-storage` APIs.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("SQLite connection pool error: {0}")]
    Pool(#[from] r2d2::Error),

    #[error("crypto error: {0}")]
    Crypto(#[from] lm_crypto::CryptoError),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML deserialization error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("TOML serialization error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("blocking task join error: {0}")]
    TaskJoin(String),

    #[error("internal writer lock poisoned")]
    LockPoisoned,

    #[error("unsafe path rejected ({reason}): {input}")]
    UnsafePath { input: String, reason: &'static str },

    #[error(
        "insufficient disk space at {path:?}: available={available_bytes}B, required={required_bytes}B"
    )]
    InsufficientDiskSpace {
        path: PathBuf,
        available_bytes: u64,
        required_bytes: u64,
    },

    #[error("invalid chunk index {chunk_index} for transfer with {total_chunks} chunks")]
    InvalidChunkIndex { chunk_index: u32, total_chunks: u32 },

    #[error("invalid chunk size for chunk {chunk_index}: expected {expected}B, got {actual}B")]
    InvalidChunkSize {
        chunk_index: u32,
        expected: usize,
        actual: usize,
    },

    #[error("chunk {chunk_index} BLAKE3 digest mismatch")]
    ChunkHashMismatch { chunk_index: u32 },

    #[error("whole-file BLAKE3 digest mismatch: expected {expected}, got {actual}")]
    FileHashMismatch { expected: String, actual: String },

    #[error("whole-file size mismatch: expected {expected}B, got {actual}B")]
    FileSizeMismatch { expected: u64, actual: u64 },

    #[error("transfer incomplete: {missing_chunks} chunk(s) still missing")]
    TransferIncomplete { missing_chunks: u32 },

    #[error("invalid BLAKE3 hex hash: {0}")]
    InvalidHash(String),

    #[error("record not found: {0}")]
    NotFound(&'static str),

    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),

    #[error("invalid database enum value '{value}' for column '{column}'")]
    InvalidDbEnum { column: &'static str, value: String },

    #[error("migration v{version} failed: {reason}")]
    MigrationFailed { version: i64, reason: String },

    #[error("invalid backup container: {0}")]
    BackupFormat(&'static str),

    #[error("data directory migration aborted: {0}")]
    MigrationAborted(String),

    #[error("app lock is not configured")]
    AppLockNotConfigured,
}
