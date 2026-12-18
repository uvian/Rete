//! LAN UDP discovery beacons and TTL=1 dual-homed bridge gossip wire frames.

use serde::{Deserialize, Serialize};

use crate::{
    DOMAIN_BEACON_V1, DOMAIN_GOSSIP_V1, DeviceId, DeviceType, GOSSIP_TTL, HashBytes,
    MAX_APP_VERSION_BYTES, MAX_DEPARTMENT_BYTES, MAX_DEVICE_NAME_BYTES, MAX_DISPLAY_NAME_BYTES,
    MAX_STATUS_TEXT_BYTES, PresenceStatus, ProtoError, PublicKeyBytes, SignatureBytes, UserId,
};

/// Discriminator byte immediately following the 4-byte `LM01` UDP magic header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum UdpPacketType {
    DiscoveryBeacon = 0x01,
    BridgeGossip = 0x02,
}

impl UdpPacketType {
    pub const fn to_byte(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for UdpPacketType {
    type Error = ProtoError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::DiscoveryBeacon),
            0x02 => Ok(Self::BridgeGossip),
            other => Err(ProtoError::UnknownUdpPacketType(other)),
        }
    }
}

/// Top-level decoded UDP discovery datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UdpDatagram {
    DiscoveryBeacon(DiscoveryBeacon),
    BridgeGossip(BridgeGossip),
}

impl UdpDatagram {
    pub const fn packet_type(&self) -> UdpPacketType {
        match self {
            Self::DiscoveryBeacon(_) => UdpPacketType::DiscoveryBeacon,
            Self::BridgeGossip(_) => UdpPacketType::BridgeGossip,
        }
    }

    pub fn validate(&self) -> Result<(), ProtoError> {
        match self {
            Self::DiscoveryBeacon(beacon) => beacon.validate(),
            Self::BridgeGossip(gossip) => gossip.validate(),
        }
    }
}

/// Periodic LAN discovery heartbeat broadcast over UDP multicast and directed broadcast.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryBeacon {
    pub proto_version: u16,
    pub app_version: String,
    pub network_hash: HashBytes,
    pub boot_id: u64,
    pub seq: u64,
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub dev_pk: PublicKeyBytes,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub presence: PresenceStatus,
    pub status_text: String,
    pub profile_version: u64,
    pub quic_port: u16,
    pub is_bridge: bool,
    pub bridge_load: u8,
    pub capability_flags: u32,
    pub timestamp_ms: u64,
    #[serde(with = "crate::bytes64")]
    pub signature: SignatureBytes,
}

#[derive(Serialize)]
struct DiscoveryBeaconSigningPayload<'a> {
    proto_version: u16,
    app_version: &'a str,
    network_hash: &'a HashBytes,
    boot_id: u64,
    seq: u64,
    user_id: &'a UserId,
    device_id: &'a DeviceId,
    dev_pk: &'a PublicKeyBytes,
    display_name: &'a str,
    department: &'a str,
    device_name: &'a str,
    device_type: DeviceType,
    presence: PresenceStatus,
    status_text: &'a str,
    profile_version: u64,
    quic_port: u16,
    is_bridge: bool,
    bridge_load: u8,
    capability_flags: u32,
    timestamp_ms: u64,
}

impl DiscoveryBeacon {
    /// Validates structural bounds and protocol invariants (excluding cryptographic signature).
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.proto_version == 0 {
            return Err(ProtoError::InvalidProtoVersion(self.proto_version));
        }
        check_max_bytes("app_version", &self.app_version, MAX_APP_VERSION_BYTES)?;
        check_max_bytes("display_name", &self.display_name, MAX_DISPLAY_NAME_BYTES)?;
        check_max_bytes("department", &self.department, MAX_DEPARTMENT_BYTES)?;
        check_max_bytes("device_name", &self.device_name, MAX_DEVICE_NAME_BYTES)?;
        check_max_bytes("status_text", &self.status_text, MAX_STATUS_TEXT_BYTES)?;
        if self.quic_port == 0 {
            return Err(ProtoError::InvalidField {
                field: "quic_port",
                reason: "must be non-zero",
            });
        }
        if self.bridge_load > 100 {
            return Err(ProtoError::InvalidField {
                field: "bridge_load",
                reason: "must be in 0..=100",
            });
        }
        Ok(())
    }

    /// Returns the domain-separated canonical bytes covered by `signature` (`"limes-beacon-v1"`).
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = DiscoveryBeaconSigningPayload {
            proto_version: self.proto_version,
            app_version: &self.app_version,
            network_hash: &self.network_hash,
            boot_id: self.boot_id,
            seq: self.seq,
            user_id: &self.user_id,
            device_id: &self.device_id,
            dev_pk: &self.dev_pk,
            display_name: &self.display_name,
            department: &self.department,
            device_name: &self.device_name,
            device_type: self.device_type,
            presence: self.presence,
            status_text: &self.status_text,
            profile_version: self.profile_version,
            quic_port: self.quic_port,
            is_bridge: self.is_bridge,
            bridge_load: self.bridge_load,
            capability_flags: self.capability_flags,
            timestamp_ms: self.timestamp_ms,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_BEACON_V1.len() + encoded.len());
        out.extend_from_slice(DOMAIN_BEACON_V1);
        out.extend_from_slice(&encoded);
        Ok(out)
    }
}

/// Summary of a remote peer reachable through a dual-homed bridge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePeerSummary {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub dev_pk: PublicKeyBytes,
    pub display_name: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub presence: PresenceStatus,
    pub rtt_ms: u16,
}

impl RemotePeerSummary {
    pub fn validate(&self) -> Result<(), ProtoError> {
        check_max_bytes("display_name", &self.display_name, MAX_DISPLAY_NAME_BYTES)?;
        check_max_bytes("device_name", &self.device_name, MAX_DEVICE_NAME_BYTES)?;
        Ok(())
    }
}

/// TTL=1 neighbor routing digest advertised by dual-homed bridge nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeGossip {
    pub proto_version: u16,
    pub network_hash: HashBytes,
    pub boot_id: u64,
    pub epoch: u64,
    pub chunk_index: u8,
    pub chunk_total: u8,
    pub bridge_device_id: DeviceId,
    pub bridge_dev_pk: PublicKeyBytes,
    pub bridge_quic_port: u16,
    pub bridge_load: u8,
    pub ttl: u8,
    pub timestamp_ms: u64,
    pub peers: Vec<RemotePeerSummary>,
    #[serde(with = "crate::bytes64")]
    pub signature: SignatureBytes,
}

#[derive(Serialize)]
struct BridgeGossipSigningPayload<'a> {
    proto_version: u16,
    network_hash: &'a HashBytes,
    boot_id: u64,
    epoch: u64,
    chunk_index: u8,
    chunk_total: u8,
    bridge_device_id: &'a DeviceId,
    bridge_dev_pk: &'a PublicKeyBytes,
    bridge_quic_port: u16,
    bridge_load: u8,
    ttl: u8,
    timestamp_ms: u64,
    peers: &'a [RemotePeerSummary],
}

impl BridgeGossip {
    /// Validates structural bounds and the strict `TTL == 1` anti-loop requirement.
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.proto_version == 0 {
            return Err(ProtoError::InvalidProtoVersion(self.proto_version));
        }
        if self.ttl != GOSSIP_TTL {
            return Err(ProtoError::InvalidGossipTtl(self.ttl));
        }
        if self.chunk_total == 0 || self.chunk_index >= self.chunk_total {
            return Err(ProtoError::InvalidChunkHeader {
                index: self.chunk_index,
                total: self.chunk_total,
            });
        }
        if self.bridge_quic_port == 0 {
            return Err(ProtoError::InvalidField {
                field: "bridge_quic_port",
                reason: "must be non-zero",
            });
        }
        if self.bridge_load > 100 {
            return Err(ProtoError::InvalidField {
                field: "bridge_load",
                reason: "must be in 0..=100",
            });
        }
        for peer in &self.peers {
            peer.validate()?;
        }
        Ok(())
    }

    /// Returns the domain-separated canonical bytes covered by `signature` (`"limes-gossip-v1"`).
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = BridgeGossipSigningPayload {
            proto_version: self.proto_version,
            network_hash: &self.network_hash,
            boot_id: self.boot_id,
            epoch: self.epoch,
            chunk_index: self.chunk_index,
            chunk_total: self.chunk_total,
            bridge_device_id: &self.bridge_device_id,
            bridge_dev_pk: &self.bridge_dev_pk,
            bridge_quic_port: self.bridge_quic_port,
            bridge_load: self.bridge_load,
            ttl: self.ttl,
            timestamp_ms: self.timestamp_ms,
            peers: &self.peers,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_GOSSIP_V1.len() + encoded.len());
        out.extend_from_slice(DOMAIN_GOSSIP_V1);
        out.extend_from_slice(&encoded);
        Ok(out)
    }
}

fn check_max_bytes(field: &'static str, value: &str, max: usize) -> Result<(), ProtoError> {
    if value.len() > max {
        return Err(ProtoError::FieldTooLong {
            field,
            actual: value.len(),
            max,
        });
    }
    Ok(())
}
