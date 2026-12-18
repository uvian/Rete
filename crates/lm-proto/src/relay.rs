//! QUIC stream tags, Stream `0x03` relay routing header, and 1-RTT E2EE handshake frames.

use serde::{Deserialize, Serialize};

use crate::{DOMAIN_E2EE_V1, DeviceCert, DeviceId, ProtoError, PublicKeyBytes, SignatureBytes};

/// Leading discriminator byte on every QUIC bidirectional stream (direct or inside E2EE tunnel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StreamTag {
    /// Stream `0x01`: Control, handshake, profile sync, chat, read receipts, nudges, sync.
    ControlChat = 0x01,
    /// Stream `0x02`: Resumable chunked file and folder transfer.
    FileTransfer = 0x02,
    /// Stream `0x03`: Zero-disk bridge relay tunnel carrying an E2EE inner stream.
    RelayTunnel = 0x03,
    /// Stream `0x04`: Non-persisted ephemeral traffic (same-account clipboard, typing, ping).
    Ephemeral = 0x04,
    /// Stream `0x05`: One-time QR pairing channel.
    Pairing = 0x05,
}

impl StreamTag {
    pub const fn to_byte(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for StreamTag {
    type Error = ProtoError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::ControlChat),
            0x02 => Ok(Self::FileTransfer),
            0x03 => Ok(Self::RelayTunnel),
            0x04 => Ok(Self::Ephemeral),
            0x05 => Ok(Self::Pairing),
            other => Err(ProtoError::UnknownStreamTag(other)),
        }
    }
}

/// Plaintext routing header sent as the first frame on Stream `0x03` to bridge node B.
///
/// Bridge B must verify `src_device_id` matches the mTLS-authenticated peer identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayHeader {
    pub target_device_id: DeviceId,
    pub src_device_id: DeviceId,
}

/// Reasons a bridge node may reject a relay setup request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RelayRejectReason {
    RelayDisabled,
    TargetUnreachable,
    StreamLimitReached,
    SourceIdentityMismatch,
}

/// Bridge response indicating whether the relay pipe to target C was established.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelayAck {
    Accepted,
    Rejected(RelayRejectReason),
}

/// Initiator (A -> C) message of the 1-RTT authenticated E2EE handshake inside Stream `0x03`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eeHello {
    pub eph_pk_a: PublicKeyBytes,
    pub dev_pk_a: PublicKeyBytes,
    pub device_cert_a: DeviceCert,
    #[serde(with = "crate::bytes64")]
    pub sig_a: SignatureBytes,
}

/// Responder (C -> A) message of the 1-RTT authenticated E2EE handshake inside Stream `0x03`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eeHelloAck {
    pub eph_pk_c: PublicKeyBytes,
    pub dev_pk_c: PublicKeyBytes,
    pub device_cert_c: DeviceCert,
    #[serde(with = "crate::bytes64")]
    pub sig_c: SignatureBytes,
}

/// Canonical transcript signed by initiator A:
/// `"limes-e2ee-v1" || eph_pk_a || device_id_a || device_id_c`.
pub fn e2ee_hello_signing_bytes(
    eph_pk_a: &PublicKeyBytes,
    device_id_a: &DeviceId,
    device_id_c: &DeviceId,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(DOMAIN_E2EE_V1.len() + 32 * 3);
    out.extend_from_slice(DOMAIN_E2EE_V1);
    out.extend_from_slice(eph_pk_a);
    out.extend_from_slice(device_id_a);
    out.extend_from_slice(device_id_c);
    out
}

/// Canonical transcript signed by responder C:
/// `"limes-e2ee-v1" || eph_pk_a || eph_pk_c || device_id_a || device_id_c`.
pub fn e2ee_hello_ack_signing_bytes(
    eph_pk_a: &PublicKeyBytes,
    eph_pk_c: &PublicKeyBytes,
    device_id_a: &DeviceId,
    device_id_c: &DeviceId,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(DOMAIN_E2EE_V1.len() + 32 * 4);
    out.extend_from_slice(DOMAIN_E2EE_V1);
    out.extend_from_slice(eph_pk_a);
    out.extend_from_slice(eph_pk_c);
    out.extend_from_slice(device_id_a);
    out.extend_from_slice(device_id_c);
    out
}
