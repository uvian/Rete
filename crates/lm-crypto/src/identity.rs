//! Dual-tier Ed25519/X25519 cryptographic identity (`UserID` + `DeviceID`) and offline verification.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use lm_proto::{
    BridgeGossip, DeviceCert, DeviceId, DeviceRevocation, DeviceType, DiscoveryBeacon,
    GroupMetaSync, GroupMetaSyncV2, PublicKeyBytes, SignatureBytes, UserId,
};
use rand::rngs::OsRng;
use tracing::warn;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroizing;

use crate::{CryptoError, derive_device_id, derive_user_id};

/// Account-level master Ed25519 keypair (`UserID = BLAKE3(user_pk)`).
///
/// Kept on the primary device (e.g., desktop) to issue `DeviceCert`s and revocations;
/// never exported during standard QR pairing.
pub struct UserKeypair {
    signing_key: SigningKey,
}

impl UserKeypair {
    /// Generates a fresh random Ed25519 account master keypair using OS entropy.
    pub fn generate() -> Self {
        Self {
            signing_key: SigningKey::generate(&mut OsRng),
        }
    }

    /// Reconstructs a `UserKeypair` from a 32-byte Ed25519 secret seed.
    pub fn from_secret_bytes(secret: [u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&secret),
        }
    }

    /// Exports the raw 32-byte Ed25519 secret seed wrapped in `Zeroizing`.
    pub fn secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing_key.to_bytes())
    }

    /// Returns the 32-byte Ed25519 public key (`user_pk`).
    pub fn public_key(&self) -> PublicKeyBytes {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Returns the 32-byte `UserID = BLAKE3(user_pk)`.
    pub fn user_id(&self) -> UserId {
        derive_user_id(&self.public_key())
    }

    /// Signs an arbitrary domain-separated message with `user_sk`.
    pub fn sign(&self, message: &[u8]) -> SignatureBytes {
        self.signing_key.sign(message).to_bytes()
    }

    /// Issues a signed `DeviceCert` authorizing a device sub-identity under this account.
    pub fn issue_device_cert(
        &self,
        dev_pk: PublicKeyBytes,
        dev_dh_pk: PublicKeyBytes,
        device_name: String,
        device_type: DeviceType,
        issued_at: u64,
    ) -> Result<DeviceCert, CryptoError> {
        // Validate that dev_pk is a valid Ed25519 public key before certifying.
        VerifyingKey::from_bytes(&dev_pk).map_err(|_| CryptoError::InvalidPublicKey)?;

        let mut cert = DeviceCert {
            user_pk: self.public_key(),
            dev_pk,
            dev_dh_pk,
            device_name,
            device_type,
            issued_at,
            signature: [0u8; 64],
        };
        cert.validate()?;
        let signing_bytes = cert.signing_bytes()?;
        cert.signature = self.sign(&signing_bytes);
        Ok(cert)
    }

    /// Signs a `DeviceRevocation` notice to revoke a lost/compromised device.
    pub fn sign_device_revocation(
        &self,
        revoked_device_id: DeviceId,
        revoked_at_ms: u64,
    ) -> Result<DeviceRevocation, CryptoError> {
        let mut rev = DeviceRevocation {
            user_pk: self.public_key(),
            revoked_device_id,
            revoked_at_ms,
            signature: [0u8; 64],
        };
        let bytes = rev.signing_bytes()?;
        rev.signature = self.sign(&bytes);
        Ok(rev)
    }

    /// Signs a `GroupMetaSync` snapshot as the group owner.
    pub fn sign_group_meta(&self, meta: &mut GroupMetaSync) -> Result<(), CryptoError> {
        if meta.owner_uid != self.user_id() {
            return Err(CryptoError::IdentityMismatch { field: "owner_uid" });
        }
        let bytes = meta.signing_bytes()?;
        meta.owner_signature = self.sign(&bytes);
        Ok(())
    }
}

/// Device-level sub-identity holding an Ed25519 signing key and an X25519 static keypair.
pub struct DeviceKeypair {
    signing_key: SigningKey,
    dh_secret: X25519StaticSecret,
}

impl DeviceKeypair {
    /// Generates fresh random Ed25519 and X25519 device keys using OS entropy.
    pub fn generate() -> Self {
        Self {
            signing_key: SigningKey::generate(&mut OsRng),
            dh_secret: X25519StaticSecret::random_from_rng(OsRng),
        }
    }

    /// Reconstructs a `DeviceKeypair` from raw 32-byte Ed25519 and X25519 secrets.
    pub fn from_secret_bytes(sign_secret: [u8; 32], dh_secret: [u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&sign_secret),
            dh_secret: X25519StaticSecret::from(dh_secret),
        }
    }

    /// Exports the raw 32-byte Ed25519 device secret seed wrapped in `Zeroizing`.
    pub fn sign_secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing_key.to_bytes())
    }

    /// Exports the raw 32-byte X25519 device static secret wrapped in `Zeroizing`.
    pub fn dh_secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.dh_secret.to_bytes())
    }

    /// Returns the 32-byte Ed25519 device public key (`dev_pk`).
    pub fn public_key(&self) -> PublicKeyBytes {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Returns the 32-byte X25519 static public key (`dev_dh_pk`).
    pub fn dh_public_key(&self) -> PublicKeyBytes {
        X25519PublicKey::from(&self.dh_secret).to_bytes()
    }

    /// Returns the 32-byte `DeviceID = BLAKE3(dev_pk)`.
    pub fn device_id(&self) -> DeviceId {
        derive_device_id(&self.public_key())
    }

    /// Signs an arbitrary domain-separated message with `dev_sk`.
    pub fn sign(&self, message: &[u8]) -> SignatureBytes {
        self.signing_key.sign(message).to_bytes()
    }

    /// Signs a `DiscoveryBeacon` in-place after validating its identity fields and bounds.
    pub fn sign_beacon(&self, beacon: &mut DiscoveryBeacon) -> Result<(), CryptoError> {
        if beacon.dev_pk != self.public_key() {
            return Err(CryptoError::IdentityMismatch { field: "dev_pk" });
        }
        if beacon.device_id != self.device_id() {
            return Err(CryptoError::IdentityMismatch { field: "device_id" });
        }
        beacon.validate()?;
        let bytes = beacon.signing_bytes()?;
        beacon.signature = self.sign(&bytes);
        Ok(())
    }

    /// Signs a `BridgeGossip` in-place after validating its identity fields and TTL=1 invariants.
    pub fn sign_gossip(&self, gossip: &mut BridgeGossip) -> Result<(), CryptoError> {
        if gossip.bridge_dev_pk != self.public_key() {
            return Err(CryptoError::IdentityMismatch {
                field: "bridge_dev_pk",
            });
        }
        if gossip.bridge_device_id != self.device_id() {
            return Err(CryptoError::IdentityMismatch {
                field: "bridge_device_id",
            });
        }
        gossip.validate()?;
        let bytes = gossip.signing_bytes()?;
        gossip.signature = self.sign(&bytes);
        Ok(())
    }

    /// Signs a `GroupMetaSyncV2` snapshot with this device's Ed25519 key (`dev_sk`).
    ///
    /// Verifies that `meta.signer_cert` is valid, certifies this device key, and belongs to
    /// `meta.owner_uid` before producing `meta.signer_signature`.
    pub fn sign_group_meta_v2(&self, meta: &mut GroupMetaSyncV2) -> Result<(), CryptoError> {
        meta.validate()?;
        let (cert_uid, cert_did) = verify_device_cert(&meta.signer_cert)?;
        if meta.signer_cert.dev_pk != self.public_key() || cert_did != self.device_id() {
            return Err(CryptoError::IdentityMismatch { field: "dev_pk" });
        }
        if cert_uid != meta.owner_uid {
            return Err(CryptoError::IdentityMismatch { field: "owner_uid" });
        }
        let bytes = meta.signing_bytes()?;
        meta.signer_signature = self.sign(&bytes);
        Ok(())
    }
}

/// Strictly verifies an Ed25519 signature (rejects malleable signatures and small-order keys).
pub fn verify_ed25519(
    public_key: &PublicKeyBytes,
    message: &[u8],
    signature: &SignatureBytes,
) -> Result<(), CryptoError> {
    let verifying_key =
        VerifyingKey::from_bytes(public_key).map_err(|_| CryptoError::InvalidPublicKey)?;
    let sig = Signature::from_bytes(signature);
    verifying_key
        .verify_strict(message, &sig)
        .map_err(|_| CryptoError::InvalidSignature)
}

/// Offline verification of a `DeviceCert`.
///
/// Validates certificate structure, verifies `dev_pk` is a valid Ed25519 key, verifies the
/// `user_pk` signature, and returns `(user_id, device_id)`.
pub fn verify_device_cert(cert: &DeviceCert) -> Result<(UserId, DeviceId), CryptoError> {
    cert.validate()?;
    VerifyingKey::from_bytes(&cert.dev_pk).map_err(|_| CryptoError::InvalidPublicKey)?;
    let bytes = cert.signing_bytes()?;
    if let Err(err) = verify_ed25519(&cert.user_pk, &bytes, &cert.signature) {
        warn!("rejected DeviceCert with invalid user signature");
        return Err(err);
    }
    Ok((
        derive_user_id(&cert.user_pk),
        derive_device_id(&cert.dev_pk),
    ))
}

/// Verifies a `DeviceCert` and confirms it belongs to `expected_user_id`.
pub fn verify_device_cert_for_user(
    cert: &DeviceCert,
    expected_user_id: &UserId,
) -> Result<DeviceId, CryptoError> {
    let (user_id, device_id) = verify_device_cert(cert)?;
    if user_id != *expected_user_id {
        return Err(CryptoError::IdentityMismatch { field: "user_id" });
    }
    Ok(device_id)
}

/// Verifies two `DeviceCert`s and checks that both devices belong to the exact same `UserID`
/// (same `user_pk`), as required for same-account sync and Stream `0x04` clipboard trust.
pub fn verify_same_account(
    cert_a: &DeviceCert,
    cert_b: &DeviceCert,
) -> Result<UserId, CryptoError> {
    let (uid_a, _) = verify_device_cert(cert_a)?;
    let (uid_b, _) = verify_device_cert(cert_b)?;
    if cert_a.user_pk != cert_b.user_pk || uid_a != uid_b {
        return Err(CryptoError::IdentityMismatch { field: "user_pk" });
    }
    Ok(uid_a)
}

/// First-packet verification for `DiscoveryBeacon`: validates bounds, confirms
/// `BLAKE3(dev_pk) == device_id`, and verifies the Ed25519 signature.
pub fn verify_discovery_beacon(beacon: &DiscoveryBeacon) -> Result<(), CryptoError> {
    beacon.validate()?;
    if derive_device_id(&beacon.dev_pk) != beacon.device_id {
        warn!("rejected DiscoveryBeacon with mismatched BLAKE3(dev_pk) != device_id");
        return Err(CryptoError::IdentityMismatch { field: "device_id" });
    }
    let bytes = beacon.signing_bytes()?;
    if let Err(err) = verify_ed25519(&beacon.dev_pk, &bytes, &beacon.signature) {
        warn!("rejected DiscoveryBeacon with forged signature");
        return Err(err);
    }
    Ok(())
}

/// First-packet verification for `BridgeGossip`: validates TTL=1 & bounds, confirms
/// `BLAKE3(bridge_dev_pk) == bridge_device_id`, checks every peer summary's `dev_pk` binding,
/// and verifies the bridge Ed25519 signature.
pub fn verify_bridge_gossip(gossip: &BridgeGossip) -> Result<(), CryptoError> {
    gossip.validate()?;
    if derive_device_id(&gossip.bridge_dev_pk) != gossip.bridge_device_id {
        warn!("rejected BridgeGossip with mismatched bridge_device_id");
        return Err(CryptoError::IdentityMismatch {
            field: "bridge_device_id",
        });
    }
    for peer in &gossip.peers {
        if derive_device_id(&peer.dev_pk) != peer.device_id {
            warn!("rejected BridgeGossip containing peer summary with mismatched device_id");
            return Err(CryptoError::IdentityMismatch {
                field: "peer.device_id",
            });
        }
    }
    let bytes = gossip.signing_bytes()?;
    if let Err(err) = verify_ed25519(&gossip.bridge_dev_pk, &bytes, &gossip.signature) {
        warn!("rejected BridgeGossip with forged signature");
        return Err(err);
    }
    Ok(())
}

/// Verifies a signed `DeviceRevocation` and returns the issuing account's `UserID`.
pub fn verify_device_revocation(rev: &DeviceRevocation) -> Result<UserId, CryptoError> {
    let bytes = rev.signing_bytes()?;
    verify_ed25519(&rev.user_pk, &bytes, &rev.signature)?;
    Ok(derive_user_id(&rev.user_pk))
}

/// Verifies a `GroupMetaSync` snapshot against the group owner's known `user_pk`.
pub fn verify_group_meta_sync(
    meta: &GroupMetaSync,
    owner_user_pk: &PublicKeyBytes,
) -> Result<(), CryptoError> {
    if derive_user_id(owner_user_pk) != meta.owner_uid {
        return Err(CryptoError::IdentityMismatch { field: "owner_uid" });
    }
    let bytes = meta.signing_bytes()?;
    verify_ed25519(owner_user_pk, &bytes, &meta.owner_signature)
}

/// Verifies a `GroupMetaSyncV2` snapshot signed by an authorized device of `owner_uid`.
///
/// Validates wire bounds, verifies `meta.signer_cert` against `cert.user_pk`, confirms
/// `cert_uid == meta.owner_uid`, and verifies `meta.signer_signature` using `signer_cert.dev_pk`.
/// Returns `(owner_user_id, signer_device_id)`.
pub fn verify_group_meta_sync_v2(
    meta: &GroupMetaSyncV2,
) -> Result<(UserId, DeviceId), CryptoError> {
    meta.validate()?;
    let (cert_uid, cert_did) = verify_device_cert(&meta.signer_cert)?;
    if cert_uid != meta.owner_uid {
        return Err(CryptoError::IdentityMismatch { field: "owner_uid" });
    }
    let bytes = meta.signing_bytes()?;
    verify_ed25519(&meta.signer_cert.dev_pk, &bytes, &meta.signer_signature)?;
    Ok((cert_uid, cert_did))
}
