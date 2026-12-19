//! Strongly typed cryptographic errors for `lm-crypto`.

use thiserror::Error;

/// Errors returned by cryptographic operations in Limes.
#[derive(Debug, Error)]
pub enum CryptoError {
    /// Underlying wire protocol validation or serialization error.
    #[error("protocol error: {0}")]
    Proto(#[from] lm_proto::ProtoError),

    /// Public key bytes were malformed or did not decode to a valid curve point.
    #[error("invalid public key bytes")]
    InvalidPublicKey,

    /// Ed25519 signature verification failed.
    #[error("invalid cryptographic signature")]
    InvalidSignature,

    /// Release manifest was signed by a public key not in the trusted publisher list.
    #[error("untrusted release publisher key")]
    UntrustedPublisher,

    /// Release installer file failed size or whole-file BLAKE3 integrity check.
    #[error("release package integrity mismatch: {reason}")]
    ReleaseIntegrityMismatch { reason: String },

    /// Keyed authentication MAC verification failed (e.g., wrong pairing secret).
    #[error("invalid authentication MAC")]
    InvalidAuthMac,

    /// Derived identity hash or certificate binding did not match the expected value.
    #[error("identity mismatch on `{field}`")]
    IdentityMismatch { field: &'static str },

    /// X25519 shared secret was non-contributory (low-order point).
    #[error("non-contributory Diffie-Hellman key exchange")]
    NonContributoryDh,

    /// HKDF key expansion failed.
    #[error("key derivation failed")]
    KeyDerivationFailed,

    /// ChaCha20-Poly1305 encryption failed.
    #[error("AEAD encryption failed")]
    AeadEncryptionFailed,

    /// ChaCha20-Poly1305 decryption or authentication tag check failed.
    #[error("AEAD decryption failed")]
    AeadDecryptionFailed,

    /// Encrypted frame exceeded the 2 MiB E2EE ceiling.
    #[error("ciphertext frame too large: {size} bytes (maximum {max})")]
    CiphertextTooLarge { size: usize, max: usize },

    /// Encrypted frame was too short to contain the length header or Poly1305 tag.
    #[error("ciphertext frame too short: {size} bytes (minimum {min})")]
    CiphertextTooShort { size: usize, min: usize },

    /// Monotonic frame sequence counter reached its ceiling; stream must be rekeyed.
    #[error("frame nonce sequence exhausted; reconnect stream")]
    NonceExhausted,

    /// Argon2id password hashing or KDF error.
    #[error("Argon2id error: {0}")]
    PasswordHashFailed(String),

    /// Stored PHC password hash string could not be parsed.
    #[error("invalid stored password hash format")]
    InvalidPasswordHashFormat,

    /// Recovery code did not conform to the 24-character base32 format.
    #[error("invalid recovery code format")]
    InvalidRecoveryCodeFormat,

    /// Encrypted backup container header was invalid or unsupported.
    #[error("invalid encrypted backup format: {0}")]
    BackupFormatInvalid(&'static str),

    /// Invalid chunk size argument for streaming file hashing.
    #[error("invalid chunk size: {0}")]
    InvalidChunkSize(u32),

    /// I/O error encountered while streaming bytes for hashing.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
