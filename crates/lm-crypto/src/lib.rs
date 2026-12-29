//! Limes cryptographic primitives:
//! - Dual-tier Ed25519/X25519 identity (`UserID`, `DeviceID`, `DeviceCert`)
//! - First-packet beacon/gossip signature verification
//! - 1-RTT authenticated X25519 + HKDF-SHA256 + ChaCha20-Poly1305 E2EE tunnel engine
//! - One-time QR pairing channel key agreement (`Stream 0x05`)
//! - Argon2id App Lock password, 24-character recovery code, and encrypted `.limes-backup` KDF
//! - Streaming single-pass BLAKE3 file & chunk hashing

pub mod e2ee;
pub mod error;
pub mod hash;
pub mod identity;
pub mod kdf;
pub mod pairing;
pub mod update;

pub use e2ee::{
    AEAD_TAG_LEN, E2eeInitiator, E2eeReceiver, E2eeResponder, E2eeSender, E2eeSession, NONCE_LEN,
    VerifiedPeer,
};
pub use error::CryptoError;
pub use hash::{
    ChunkHashInfo, ChunkedFileHash, blake3_hash, ct_eq_hash, derive_device_id, derive_network_hash,
    derive_user_id, hash_reader_chunked, hash_reader_whole, verify_chunk,
};
pub use identity::{
    DeviceKeypair, UserKeypair, verify_bridge_gossip, verify_device_cert,
    verify_device_cert_for_user, verify_device_revocation, verify_discovery_beacon, verify_ed25519,
    verify_group_meta_sync, verify_group_meta_sync_v2, verify_same_account,
};
pub use kdf::{
    BACKUP_FORMAT_VERSION, BACKUP_MAGIC, BACKUP_SALT_LEN, RECOVERY_CODE_CHARS, decrypt_backup_blob,
    derive_backup_key, encrypt_backup_blob, generate_recovery_code, hash_recovery_code,
    hash_secret_argon2id, normalize_recovery_code, verify_recovery_code, verify_secret_argon2id,
};
pub use pairing::{PairingClientHandshake, PairingServerHandshake, generate_pairing_secret};
pub use update::{
    OFFICIAL_RELEASE_PUBLISHER_PK, OFFICIAL_RELEASE_PUBLISHER_PK_HEX, ReleasePublisherKeypair,
    effective_trusted_publisher_pks, parse_hex_32, verify_release_manifest,
    verify_release_package_file,
};
