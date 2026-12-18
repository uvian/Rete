//! Dual-tier identity wire types: device type, presence status, `DeviceCert`, and revocation.

use serde::{Deserialize, Serialize};

use crate::{
    DOMAIN_DEVICE_CERT_V1, DOMAIN_DEVICE_REVOCATION_V1, DeviceId, MAX_DEVICE_NAME_BYTES,
    ProtoError, PublicKeyBytes, SignatureBytes,
};

/// Hardware / platform class of a Limes device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum DeviceType {
    Desktop = 0,
    Android = 1,
}

/// Real-time user presence state broadcast in beacons and profile sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum PresenceStatus {
    /// Available and active.
    #[default]
    Online = 0,
    /// Busy (may downgrade nudge popups to silent notifications).
    Busy = 1,
    /// Away (supports automatic idle transition and auto-reply).
    Away = 2,
    /// Do Not Disturb / in a meeting (silences sounds and nudge popups).
    DoNotDisturb = 3,
    /// Invisible / appear offline (gray avatar; still receives messages seamlessly).
    Invisible = 4,
}

/// Certificate authorizing a device sub-identity under a user's Ed25519 master identity.
///
/// Signed offline by `user_sk` over `(user_pk, dev_pk, dev_dh_pk, device_name, device_type, issued_at)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCert {
    pub user_pk: PublicKeyBytes,
    pub dev_pk: PublicKeyBytes,
    pub dev_dh_pk: PublicKeyBytes,
    pub device_name: String,
    pub device_type: DeviceType,
    pub issued_at: u64,
    #[serde(with = "crate::bytes64")]
    pub signature: SignatureBytes,
}

#[derive(Serialize)]
struct DeviceCertSigningPayload<'a> {
    user_pk: &'a PublicKeyBytes,
    dev_pk: &'a PublicKeyBytes,
    dev_dh_pk: &'a PublicKeyBytes,
    device_name: &'a str,
    device_type: DeviceType,
    issued_at: u64,
}

impl DeviceCert {
    /// Validates structural bounds of the device certificate.
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.device_name.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "device_name",
                reason: "must not be empty",
            });
        }
        if self.device_name.len() > MAX_DEVICE_NAME_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "device_name",
                actual: self.device_name.len(),
                max: MAX_DEVICE_NAME_BYTES,
            });
        }
        Ok(())
    }

    /// Returns the domain-separated canonical bytes covered by `signature`.
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = DeviceCertSigningPayload {
            user_pk: &self.user_pk,
            dev_pk: &self.dev_pk,
            dev_dh_pk: &self.dev_dh_pk,
            device_name: &self.device_name,
            device_type: self.device_type,
            issued_at: self.issued_at,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_DEVICE_CERT_V1.len() + encoded.len());
        out.extend_from_slice(DOMAIN_DEVICE_CERT_V1);
        out.extend_from_slice(&encoded);
        Ok(out)
    }
}

/// Signed revocation notice issued by a user's master key to invalidate a lost device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRevocation {
    pub user_pk: PublicKeyBytes,
    pub revoked_device_id: DeviceId,
    pub revoked_at_ms: u64,
    #[serde(with = "crate::bytes64")]
    pub signature: SignatureBytes,
}

#[derive(Serialize)]
struct DeviceRevocationSigningPayload<'a> {
    user_pk: &'a PublicKeyBytes,
    revoked_device_id: &'a DeviceId,
    revoked_at_ms: u64,
}

impl DeviceRevocation {
    /// Returns the domain-separated canonical bytes covered by `signature`.
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = DeviceRevocationSigningPayload {
            user_pk: &self.user_pk,
            revoked_device_id: &self.revoked_device_id,
            revoked_at_ms: self.revoked_at_ms,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_DEVICE_REVOCATION_V1.len() + encoded.len());
        out.extend_from_slice(DOMAIN_DEVICE_REVOCATION_V1);
        out.extend_from_slice(&encoded);
        Ok(out)
    }
}
