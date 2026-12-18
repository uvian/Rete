//! Stream `0x05` one-time QR pairing wire types (desktop -> Android same-account binding).

use serde::{Deserialize, Serialize};

use crate::{
    DeviceCert, DeviceId, DeviceType, HashBytes, MAX_DEVICE_NAME_BYTES, ProtoError, PublicKeyBytes,
    UserId,
};

/// Short-lived payload encoded into the desktop QR code for Android scanning (120s TTL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingQrPayload {
    pub proto_version: u16,
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub dev_pk: PublicKeyBytes,
    pub direct_addrs: Vec<String>,
    pub bridge_addrs: Vec<String>,
    pub pairing_secret: [u8; 32],
    pub expires_at_ms: u64,
}

/// Top-level frames exchanged over Stream `0x05` (Pairing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairingFrame {
    ClientHello(PairingClientHello),
    ServerHello(PairingServerHello),
    /// AEAD-encrypted `PairingRequest` or `PairingResponse` frame.
    EncryptedPayload(Vec<u8>),
    Reject(PairingReject),
}

/// Android -> Desktop ephemeral key exchange hello authenticated by `pairing_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingClientHello {
    pub eph_pk: PublicKeyBytes,
    pub auth_mac: HashBytes,
}

/// Desktop -> Android ephemeral key exchange response authenticated by `pairing_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingServerHello {
    pub eph_pk: PublicKeyBytes,
    pub auth_mac: HashBytes,
}

/// Encrypted device registration request submitted by the joining device (Android).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequest {
    pub dev_pk: PublicKeyBytes,
    pub dev_dh_pk: PublicKeyBytes,
    pub device_name: String,
    pub device_type: DeviceType,
}

impl PairingRequest {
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
}

/// Encrypted least-privilege pairing response issued by desktop.
///
/// Intentionally issues ONLY a signed `DeviceCert` and basic profile metadata—never `user_sk`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingResponse {
    pub device_cert: DeviceCert,
    pub user_pk: PublicKeyBytes,
    pub display_name: String,
    pub department: String,
    pub avatar_hash: Option<HashBytes>,
}

/// Explicit rejection sent over Stream `0x05` before closing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingReject {
    pub reason: String,
}
