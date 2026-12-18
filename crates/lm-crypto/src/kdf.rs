//! Argon2id App Lock password/PIN hashing, 24-character recovery codes, and encrypted backup KDF.

use argon2::password_hash::SaltString;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use hkdf::Hkdf;
use lm_proto::HKDF_INFO_BACKUP_V1;
use rand::RngCore;
use rand::rngs::OsRng;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::CryptoError;
use crate::e2ee::{AEAD_TAG_LEN, NONCE_LEN};

/// Magic header for encrypted `.limes-backup` binary containers.
pub const BACKUP_MAGIC: [u8; 4] = *b"LMBK";
/// Current encrypted backup container format version.
pub const BACKUP_FORMAT_VERSION: u8 = 1;
/// Salt length for Argon2id backup KDF (128 bits).
pub const BACKUP_SALT_LEN: usize = 16;
/// Header length: 4B magic + 1B version + 16B salt + 12B nonce = 33 bytes.
const BACKUP_HEADER_LEN: usize = 4 + 1 + BACKUP_SALT_LEN + NONCE_LEN;

/// Significant character count for the one-time App Lock recovery code (120 bits entropy).
pub const RECOVERY_CODE_CHARS: usize = 24;

/// Unambiguous 32-character alphabet (`A-Z` excluding `I, O` + `2-9`) giving 5 bits per char.
const RECOVERY_BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn default_argon2() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default())
}

/// Hashes an App Lock password/PIN using Argon2id with a random 16-byte salt,
/// returning a standard PHC string (`$argon2id$v=19$...`).
pub fn hash_secret_argon2id(secret: &str) -> Result<String, CryptoError> {
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = default_argon2();
    let hash = argon2
        .hash_password(secret.as_bytes(), &salt)
        .map_err(|e| CryptoError::PasswordHashFailed(e.to_string()))?;
    Ok(hash.to_string())
}

/// Verifies a plaintext password/PIN against a stored Argon2id PHC string in constant time.
///
/// Returns `Ok(true)` on match, `Ok(false)` on wrong secret, and `Err` if `phc_hash` is corrupted.
pub fn verify_secret_argon2id(secret: &str, phc_hash: &str) -> Result<bool, CryptoError> {
    let parsed = PasswordHash::new(phc_hash).map_err(|_| CryptoError::InvalidPasswordHashFormat)?;
    if parsed.algorithm != Algorithm::Argon2id.ident() {
        return Err(CryptoError::InvalidPasswordHashFormat);
    }
    match Argon2::default().verify_password(secret.as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(err) => Err(CryptoError::PasswordHashFailed(err.to_string())),
    }
}

/// Generates a one-time 24-character recovery code formatted as 6 groups of 4 characters
/// (`XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`) with 120 bits of OS cryptographic entropy.
///
/// Uses an unambiguous 32-character alphabet (`A-Z` excluding `I, O` + `2-9`).
pub fn generate_recovery_code() -> Zeroizing<String> {
    let mut raw = Zeroizing::new([0u8; RECOVERY_CODE_CHARS]);
    OsRng.fill_bytes(&mut *raw);

    let mut formatted = String::with_capacity(RECOVERY_CODE_CHARS + 5);
    for (idx, byte) in raw.iter().enumerate() {
        if idx > 0 && idx % 4 == 0 {
            formatted.push('-');
        }
        let ch = RECOVERY_BASE32_ALPHABET[(byte & 0x1F) as usize] as char;
        formatted.push(ch);
    }
    Zeroizing::new(formatted)
}

/// Normalizes a user-entered recovery code by stripping spaces/hyphens, uppercasing,
/// and validating exact length (24 chars) and alphabet membership.
pub fn normalize_recovery_code(input: &str) -> Result<Zeroizing<String>, CryptoError> {
    let mut normalized = String::with_capacity(RECOVERY_CODE_CHARS);
    for ch in input.chars() {
        if ch == '-' || ch.is_whitespace() {
            continue;
        }
        let upper = ch.to_ascii_uppercase();
        if !upper.is_ascii() || !RECOVERY_BASE32_ALPHABET.contains(&(upper as u8)) {
            return Err(CryptoError::InvalidRecoveryCodeFormat);
        }
        normalized.push(upper);
    }
    if normalized.len() != RECOVERY_CODE_CHARS {
        return Err(CryptoError::InvalidRecoveryCodeFormat);
    }
    Ok(Zeroizing::new(normalized))
}

/// Normalizes and hashes a 24-character recovery code with Argon2id for offline storage.
pub fn hash_recovery_code(code: &str) -> Result<String, CryptoError> {
    let normalized = normalize_recovery_code(code)?;
    hash_secret_argon2id(&normalized)
}

/// Verifies a user-entered recovery code (tolerant of hyphens/spaces/case) against its
/// stored Argon2id PHC hash. Returns `Ok(false)` if the input format is invalid or mismatched.
pub fn verify_recovery_code(input: &str, phc_hash: &str) -> Result<bool, CryptoError> {
    let normalized = match normalize_recovery_code(input) {
        Ok(code) => code,
        Err(CryptoError::InvalidRecoveryCodeFormat) => return Ok(false),
        Err(err) => return Err(err),
    };
    verify_secret_argon2id(&normalized, phc_hash)
}

/// Derives a 32-byte backup encryption key from a user passphrase and 16-byte salt
/// via `Argon2id -> HKDF-SHA256(info = "limes-backup-v1")`.
pub fn derive_backup_key(
    passphrase: &str,
    salt: &[u8; BACKUP_SALT_LEN],
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let mut master = Zeroizing::new([0u8; 32]);
    default_argon2()
        .hash_password_into(passphrase.as_bytes(), salt, &mut *master)
        .map_err(|e| CryptoError::PasswordHashFailed(e.to_string()))?;

    let hk = Hkdf::<Sha256>::new(Some(salt), &*master);
    let mut derived = Zeroizing::new([0u8; 32]);
    hk.expand(HKDF_INFO_BACKUP_V1, &mut *derived)
        .map_err(|_| CryptoError::KeyDerivationFailed)?;
    Ok(derived)
}

/// Encrypts a `.limes-backup` payload using `Argon2id + HKDF-SHA256 + ChaCha20-Poly1305`.
///
/// Binary layout: `[b"LMBK" (4B)][version=1 (1B)][salt (16B)][nonce (12B)][ciphertext + 16B tag]`.
/// The 33-byte header is bound as AAD so any metadata tampering fails authentication.
pub fn encrypt_backup_blob(passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let mut salt = [0u8; BACKUP_SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);

    let key = derive_backup_key(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(key.as_ref().into());

    let mut header = [0u8; BACKUP_HEADER_LEN];
    header[0..4].copy_from_slice(&BACKUP_MAGIC);
    header[4] = BACKUP_FORMAT_VERSION;
    header[5..5 + BACKUP_SALT_LEN].copy_from_slice(&salt);
    header[5 + BACKUP_SALT_LEN..BACKUP_HEADER_LEN].copy_from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|_| CryptoError::AeadEncryptionFailed)?;

    let mut out = Vec::with_capacity(BACKUP_HEADER_LEN + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts and authenticates a `.limes-backup` payload encrypted with [`encrypt_backup_blob`].
pub fn decrypt_backup_blob(passphrase: &str, blob: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if blob.len() < BACKUP_HEADER_LEN + AEAD_TAG_LEN {
        return Err(CryptoError::BackupFormatInvalid("blob truncated"));
    }
    if blob[0..4] != BACKUP_MAGIC {
        return Err(CryptoError::BackupFormatInvalid("invalid magic header"));
    }
    if blob[4] != BACKUP_FORMAT_VERSION {
        return Err(CryptoError::BackupFormatInvalid(
            "unsupported backup version",
        ));
    }

    let mut salt = [0u8; BACKUP_SALT_LEN];
    salt.copy_from_slice(&blob[5..5 + BACKUP_SALT_LEN]);
    let nonce_bytes = &blob[5 + BACKUP_SALT_LEN..BACKUP_HEADER_LEN];
    let header = &blob[..BACKUP_HEADER_LEN];
    let ciphertext = &blob[BACKUP_HEADER_LEN..];

    let key = derive_backup_key(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(key.as_ref().into());

    cipher
        .decrypt(
            Nonce::from_slice(nonce_bytes),
            Payload {
                msg: ciphertext,
                aad: header,
            },
        )
        .map_err(|_| CryptoError::AeadDecryptionFailed)
}
