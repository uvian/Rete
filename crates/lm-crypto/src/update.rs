//! Ed25519 release manifest signing, trusted-publisher verification, and BLAKE3 installer integrity checks (V1.1-A).

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use lm_proto::{PublicKeyBytes, ReleaseManifest};
use rand::rngs::OsRng;
use tracing::warn;
use zeroize::Zeroizing;

use crate::{CryptoError, ct_eq_hash, hash_reader_whole, verify_ed25519};

/// Built-in official Limes release publisher Ed25519 public key (32 bytes).
///
/// Intranet deployments and tests may override the trusted key list via
/// `limes.toml` (`[update].trusted_publisher_pks`) or `CoreConfig.trusted_release_pks`.
pub const OFFICIAL_RELEASE_PUBLISHER_PK: PublicKeyBytes = [
    0x52, 0xe6, 0x47, 0x96, 0x76, 0x0b, 0x71, 0x17, 0xe2, 0x3d, 0xe3, 0x4f, 0x72, 0xa3, 0x72, 0xb5,
    0x0c, 0xe5, 0xa1, 0x6f, 0xb9, 0x15, 0xbe, 0x2c, 0xae, 0xaa, 0x1f, 0x15, 0x4d, 0x62, 0x9b, 0x3c,
];

/// Lowercase hex encoding of [`OFFICIAL_RELEASE_PUBLISHER_PK`].
pub const OFFICIAL_RELEASE_PUBLISHER_PK_HEX: &str =
    "52e64796760b7117e23de34f72a372b50ce5a16fb915be2caeaa1f154d629b3c";

/// Ed25519 keypair used offline by release publishers to sign `.limes-release.json` manifests.
pub struct ReleasePublisherKeypair {
    signing_key: SigningKey,
}

impl ReleasePublisherKeypair {
    /// Generates a fresh random Ed25519 publisher keypair using OS entropy.
    pub fn generate() -> Self {
        Self {
            signing_key: SigningKey::generate(&mut OsRng),
        }
    }

    /// Reconstructs a publisher keypair from a 32-byte Ed25519 secret seed.
    pub fn from_secret_bytes(secret: [u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&secret),
        }
    }

    /// Reconstructs a publisher keypair from a 64-char hexadecimal Ed25519 secret seed.
    pub fn from_secret_hex(hex: &str) -> Result<Self, CryptoError> {
        let secret = Zeroizing::new(parse_hex_32(hex)?);
        Ok(Self::from_secret_bytes(*secret))
    }

    /// Exports the 32-byte Ed25519 secret seed wrapped in `Zeroizing`.
    pub fn secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing_key.to_bytes())
    }

    /// Exports the 64-char lowercase hex secret seed wrapped in `Zeroizing`.
    pub fn secret_hex(&self) -> Zeroizing<String> {
        let raw = self.secret_bytes();
        Zeroizing::new(blake3::Hash::from(*raw).to_hex().to_string())
    }

    /// Returns the 32-byte Ed25519 publisher public key.
    pub fn public_key(&self) -> PublicKeyBytes {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Returns the 64-char lowercase hex publisher public key.
    pub fn public_key_hex(&self) -> String {
        blake3::Hash::from(self.public_key()).to_hex().to_string()
    }

    /// Populates `publisher_pk`, validates bounds, and signs `manifest` in place.
    pub fn sign_release_manifest(&self, manifest: &mut ReleaseManifest) -> Result<(), CryptoError> {
        manifest.publisher_pk = self.public_key();
        manifest.validate()?;
        let bytes = manifest.signing_bytes()?;
        manifest.signature = self.signing_key.sign(&bytes).to_bytes();
        Ok(())
    }

    /// Computes streaming BLAKE3 + size for `package_path` and builds a signed [`ReleaseManifest`].
    #[allow(clippy::too_many_arguments)]
    pub fn sign_release_file(
        &self,
        package_path: &Path,
        version: String,
        min_compatible_version: String,
        target_platform: String,
        changelog: String,
        published_at_ms: u64,
    ) -> Result<ReleaseManifest, CryptoError> {
        let file_name = package_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or(CryptoError::Proto(lm_proto::ProtoError::InvalidField {
                field: "file_name",
                reason: "package path must end with a valid UTF-8 filename",
            }))?
            .to_string();

        let file = File::open(package_path)?;
        let (file_size, blake3_hash) = hash_reader_whole(BufReader::new(file))?;

        let mut manifest = ReleaseManifest {
            version,
            min_compatible_version,
            target_platform,
            file_name,
            file_size,
            blake3_hash,
            changelog,
            published_at_ms,
            publisher_pk: self.public_key(),
            signature: [0u8; 64],
        };
        self.sign_release_manifest(&mut manifest)?;
        Ok(manifest)
    }
}

/// Returns the effective trusted publisher key set: `override_pks` when non-empty, otherwise
/// the built-in `[OFFICIAL_RELEASE_PUBLISHER_PK]`.
pub fn effective_trusted_publisher_pks(override_pks: &[PublicKeyBytes]) -> Vec<PublicKeyBytes> {
    if override_pks.is_empty() {
        vec![OFFICIAL_RELEASE_PUBLISHER_PK]
    } else {
        override_pks.to_vec()
    }
}

/// Parses a 64-char hexadecimal Ed25519 key (public or secret) into `[u8; 32]`.
pub fn parse_hex_32(hex: &str) -> Result<[u8; 32], CryptoError> {
    let trimmed = hex.trim();
    if trimmed.len() != 64 || !trimmed.is_ascii() {
        return Err(CryptoError::InvalidPublicKey);
    }
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        let pos = idx * 2;
        *slot = u8::from_str_radix(&trimmed[pos..pos + 2], 16)
            .map_err(|_| CryptoError::InvalidPublicKey)?;
    }
    Ok(out)
}

/// Strictly verifies a [`ReleaseManifest`]:
/// 1. Validates structural bounds, safe filename, and SemVer fields.
/// 2. Confirms `manifest.publisher_pk` matches a key in `trusted_publisher_pks` (constant-time).
/// 3. Strictly verifies the Ed25519 signature over `"limes-release-manifest-v1"` || canonical fields.
pub fn verify_release_manifest(
    manifest: &ReleaseManifest,
    trusted_publisher_pks: &[PublicKeyBytes],
) -> Result<(), CryptoError> {
    manifest.validate()?;
    let trusted = trusted_publisher_pks
        .iter()
        .any(|pk| ct_eq_hash(pk, &manifest.publisher_pk));
    if !trusted {
        warn!(
            version = %manifest.version,
            "rejected ReleaseManifest signed by untrusted publisher_pk"
        );
        return Err(CryptoError::UntrustedPublisher);
    }
    let bytes = manifest.signing_bytes()?;
    if let Err(err) = verify_ed25519(&manifest.publisher_pk, &bytes, &manifest.signature) {
        warn!(
            version = %manifest.version,
            "rejected ReleaseManifest with invalid Ed25519 signature"
        );
        return Err(err);
    }
    Ok(())
}

/// Performs dual verification on a release installer package on disk:
/// 1. Verifies the [`ReleaseManifest`] Ed25519 signature against `trusted_publisher_pks`.
/// 2. Streams the entire `package_path` through BLAKE3 and checks exact `file_size` & `blake3_hash`.
pub fn verify_release_package_file(
    manifest: &ReleaseManifest,
    package_path: &Path,
    trusted_publisher_pks: &[PublicKeyBytes],
) -> Result<(), CryptoError> {
    verify_release_manifest(manifest, trusted_publisher_pks)?;
    let file = File::open(package_path)?;
    let (actual_size, actual_hash) = hash_reader_whole(BufReader::new(file))?;
    if actual_size != manifest.file_size {
        warn!(
            version = %manifest.version,
            expected = manifest.file_size,
            actual = actual_size,
            "rejected release package with file size mismatch"
        );
        return Err(CryptoError::ReleaseIntegrityMismatch {
            reason: format!(
                "file size mismatch (expected {} bytes, got {} bytes)",
                manifest.file_size, actual_size
            ),
        });
    }
    if !ct_eq_hash(&actual_hash, &manifest.blake3_hash) {
        warn!(
            version = %manifest.version,
            "rejected release package with BLAKE3 integrity mismatch"
        );
        return Err(CryptoError::ReleaseIntegrityMismatch {
            reason: "BLAKE3 file digest mismatch".to_string(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_32_rejects_non_ascii_without_panic() {
        let non_ascii = format!("{}aa", "测".repeat(20) + "ab");
        assert_eq!(non_ascii.len(), 64);
        assert!(matches!(
            parse_hex_32(&non_ascii),
            Err(CryptoError::InvalidPublicKey)
        ));
    }
}
