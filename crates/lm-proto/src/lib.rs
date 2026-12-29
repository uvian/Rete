//! Limes wire protocol definitions, version constants, capability flags, and Postcard binary codecs.

pub mod bytes64;
pub mod codec;
pub mod control;
pub mod discovery;
pub mod ephemeral;
pub mod error;
pub mod file;
pub mod identity;
pub mod pairing;
pub mod relay;
pub mod share;
pub mod update;

pub use codec::{
    decode_length_prefixed, decode_postcard, decode_udp_datagram, encode_length_prefixed,
    encode_postcard, encode_udp_datagram,
};
pub use control::{
    BurnRevealSync, CardAction, CardActionKind, ChatMessage, ControlFrame, ControlHello,
    ControlHelloAck, DeliveryAck, FilePullRequest, FilePullResponse, FileTransferClaimSync,
    FileTransferMetaItem, FileTransferMetaSync, GroupAnnouncement, GroupAvatarRequest,
    GroupMetaSync, GroupMetaSyncV2, HandshakeRejectReason, MessageKind, MessageReaction,
    MessageRecall, MultiDeviceFileMode, MultiDeviceFilePolicySync, NudgeAck, NudgeAckStatus,
    NudgeFrame, ProfileRequest, ProfileSync, RaffleAction, RaffleActionKind, ReadReceipt,
    SyncBatch, SyncRequest, SyncScope,
};
pub use discovery::{BridgeGossip, DiscoveryBeacon, RemotePeerSummary, UdpDatagram, UdpPacketType};
pub use ephemeral::{
    ClipboardPayload, ClipboardSync, ClockSourceKind, EphemeralFrame, TypingIndicator,
};
pub use error::ProtoError;
pub use file::{
    FileAccept, FileChunk, FileComplete, FileOffer, FileReject, FileRejectReason,
    FileTransferFrame, bitmap_all_received, bitmap_byte_len, bitmap_has_chunk, bitmap_set_chunk,
    chunk_count,
};
pub use identity::{DeviceCert, DeviceRevocation, DeviceType, PresenceStatus};
pub use pairing::{
    PairingClientHello, PairingFrame, PairingQrPayload, PairingReject, PairingRequest,
    PairingResponse, PairingServerHello,
};
pub use relay::{
    E2eeHello, E2eeHelloAck, RelayAck, RelayHeader, RelayRejectReason, StreamTag,
    e2ee_hello_ack_signing_bytes, e2ee_hello_signing_bytes,
};
pub use share::{
    ShareCabinetSummary, ShareEntry, ShareErrorCode, ShareListRequest, ShareListResponse,
    ShareMetaRequest, ShareMetaResponse, SharePullRequest, SharePullResponse, ShareSearchRequest,
    ShareSearchResponse, validate_share_rel_path,
};
pub use update::{
    ReleaseManifest, ReleaseManifestJson, SemVer, UpdateAnnounce, UpdatePackageRequest,
    UpdateQuery, compare_versions, current_target_platform, is_version_compatible,
    is_version_newer, parse_semver, platform_matches,
};

/// 32-byte account master identity (`BLAKE3(user_pk)`).
pub type UserId = [u8; 32];
/// 32-byte device sub-identity (`BLAKE3(dev_pk)`).
pub type DeviceId = [u8; 32];
/// 32-byte public key (Ed25519 or X25519).
pub type PublicKeyBytes = [u8; 32];
/// 32-byte BLAKE3 digest.
pub type HashBytes = [u8; 32];
/// 64-byte Ed25519 signature.
pub type SignatureBytes = [u8; 64];

/// Current Limes wire protocol version.
pub const PROTO_VERSION: u16 = 1;

/// Magic header prefix for Limes UDP discovery datagrams.
pub const UDP_MAGIC: [u8; 4] = *b"LM01";

/// Size of the UDP discovery datagram header (`LM01` + 1-byte packet type).
pub const UDP_HEADER_LEN: usize = 5;

/// Strict MTU safety limit for every UDP discovery / gossip datagram.
pub const MAX_UDP_DATAGRAM_BYTES: usize = 1200;

/// Default UDP discovery port.
pub const DEFAULT_DISCOVERY_PORT: u16 = 47681;

/// Default IPv4 multicast group for LAN discovery.
pub const DEFAULT_MULTICAST_ADDR: &str = "239.255.76.77";

/// Default QUIC transport port.
pub const DEFAULT_QUIC_PORT: u16 = 47682;

/// Strict TTL for dual-homed `BridgeGossip` (never re-forwarded).
pub const GOSSIP_TTL: u8 = 1;

/// Maximum E2EE ciphertext frame payload length (2 MiB, including 16-byte Poly1305 tag).
pub const MAX_E2EE_CIPHERTEXT_FRAME_BYTES: usize = 2 * 1024 * 1024;

/// Default maximum serialized size for Stream `0x01` / `0x04` / `0x05` Postcard frames (4 MiB).
pub const MAX_CONTROL_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Default file transfer chunk size (1 MiB).
pub const DEFAULT_CHUNK_SIZE: u32 = 1_048_576;

/// Upper bound on negotiated file transfer chunk size (4 MiB).
pub const MAX_CHUNK_SIZE: u32 = 4 * 1024 * 1024;

/// String field byte/char length limits from the frozen protocol spec.
pub const MAX_APP_VERSION_BYTES: usize = 16;
pub const MAX_DISPLAY_NAME_BYTES: usize = 64;
pub const MAX_DEPARTMENT_BYTES: usize = 64;
pub const MAX_DEVICE_NAME_BYTES: usize = 64;
pub const MAX_GROUP_NAME_BYTES: usize = 64;
pub const MAX_GROUP_DESCRIPTION_BYTES: usize = 512;
pub const MAX_GROUP_AVATAR_BYTES: usize = 512 * 1024;
pub const MAX_STATUS_TEXT_BYTES: usize = 128;
pub const MAX_OFFLINE_NOTICE_BYTES: usize = 512;
pub const MAX_NUDGE_MESSAGE_CHARS: usize = 200;
pub const MAX_ANNOUNCEMENT_BYTES: usize = 4096;
pub const MAX_REACTION_EMOJI_BYTES: usize = 32;
pub const MAX_CARD_TEXT_CHARS: usize = 200;
pub const MAX_POLL_OPTIONS: usize = 20;
pub const MAX_RAFFLE_POOL_ITEMS: usize = 64;
pub const MAX_RAFFLE_PARTICIPANTS: usize = 256;
pub const MAX_RAFFLE_ITEM_CHARS: usize = 80;
pub const MAX_RELEASE_VERSION_BYTES: usize = 32;
pub const MAX_RELEASE_PLATFORM_BYTES: usize = 64;
pub const MAX_RELEASE_FILE_NAME_BYTES: usize = 255;
pub const MAX_RELEASE_CHANGELOG_BYTES: usize = 16 * 1024;
pub const MAX_RELEASE_PACKAGE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_SHARE_ID_BYTES: usize = 64;
pub const MAX_SHARE_NAME_BYTES: usize = 96;
pub const MAX_SHARE_PATH_BYTES: usize = 1024;
pub const MAX_SHARE_QUERY_BYTES: usize = 128;
pub const MAX_SHARE_PASSCODE_BYTES: usize = 64;
pub const MAX_SHARE_LIST_ENTRIES: usize = 1000;
pub const MAX_SHARE_SEARCH_RESULTS: usize = 200;
pub const MAX_SHARE_CABINETS_PER_NODE: usize = 16;
pub const MAX_FILE_TRANSFER_META_ITEMS: usize = 500;
pub const MAX_MULTI_DEVICE_POLICY_ENTRIES: usize = 64;

/// Protocol timing defaults from the frozen specification.
pub const NUDGE_COOLDOWN_SECS: u64 = 15;
pub const AUTO_REPLY_COOLDOWN_SECS: u64 = 600;
pub const SYNC_OVERLAP_WINDOW_MS: u64 = 600_000;
pub const PAIRING_TTL_SECS: u64 = 120;

/// Capability flag bits for `DiscoveryBeacon.capability_flags` & `ControlHello.capability_flags`.
pub const CAP_ALLOW_RELAY: u32 = 1 << 0;
pub const CAP_FOLDER_STREAM: u32 = 1 << 1;
pub const CAP_CLIPBOARD: u32 = 1 << 2;
pub const CAP_NUDGE: u32 = 1 << 3;
pub const CAP_REACTIONS: u32 = 1 << 4;
pub const CAP_COLLAB_CARDS: u32 = 1 << 5;
pub const CAP_INTERACTIVE_RAFFLE: u32 = 1 << 6;
pub const CAP_SIGNED_UPDATE: u32 = 1 << 7;
/// Dynamic capability bit advertised when this node holds a verified, shareable update package.
pub const CAP_UPDATE_SEEDER: u32 = 1 << 8;
/// Protocol capability bit indicating support for V1.1-B read-only Shared Cabinet control frames.
pub const CAP_SHARE_CABINET: u32 = 1 << 9;
/// Dynamic capability bit advertised when this node currently has at least one active Shared Cabinet.
pub const CAP_SHARE_ACTIVE: u32 = 1 << 10;
/// Protocol capability bit indicating support for on-demand file pull (`FilePullRequest`/`FilePullResponse`)
/// for deferred `pending_manual` (>20MB) cards and resumable paused transfers.
pub const CAP_ON_DEMAND_FILE_PULL: u32 = 1 << 11;
/// Protocol capability bit indicating support for same-account multi-device file metadata sync
/// (`FileTransferMetaSync`) and pulling received files from own online devices with fallback to
/// the original sender.
pub const CAP_MULTI_DEVICE_FILE_PULL: u32 = 1 << 12;
/// Dynamic capability bit advertised when this device is the active primary device for its account
/// (set dynamically at runtime; MUST NOT be included in `CAP_DEFAULT_*`).
pub const CAP_PRIMARY_DEVICE: u32 = 1 << 13;
/// Protocol capability bit indicating support for same-account multi-device file routing policy
/// synchronization (`MultiDeviceFilePolicySync`) and transfer claim notifications (`FileTransferClaimSync`).
pub const CAP_MULTI_DEVICE_FILE_POLICY: u32 = 1 << 14;
/// Protocol capability bit indicating support for DM burn-after-reading countdown sync (`BurnRevealSync`).
pub const CAP_BURN_MESSAGE: u32 = 1 << 15;
/// Protocol capability bit indicating support for device-cert-signed group metadata V2
/// (`GroupMetaSyncV2`, including group name/avatar/description) and `GroupAvatarRequest`.
pub const CAP_GROUP_PROFILE: u32 = 1 << 16;

/// Default capability set for desktop clients.
pub const CAP_DEFAULT_DESKTOP: u32 = CAP_ALLOW_RELAY
    | CAP_FOLDER_STREAM
    | CAP_CLIPBOARD
    | CAP_NUDGE
    | CAP_REACTIONS
    | CAP_COLLAB_CARDS
    | CAP_INTERACTIVE_RAFFLE
    | CAP_SIGNED_UPDATE
    | CAP_SHARE_CABINET
    | CAP_ON_DEMAND_FILE_PULL
    | CAP_MULTI_DEVICE_FILE_PULL
    | CAP_MULTI_DEVICE_FILE_POLICY
    | CAP_BURN_MESSAGE
    | CAP_GROUP_PROFILE;
/// Default capability set for Android clients.
pub const CAP_DEFAULT_ANDROID: u32 = CAP_FOLDER_STREAM
    | CAP_CLIPBOARD
    | CAP_NUDGE
    | CAP_REACTIONS
    | CAP_COLLAB_CARDS
    | CAP_INTERACTIVE_RAFFLE
    | CAP_SIGNED_UPDATE
    | CAP_SHARE_CABINET
    | CAP_ON_DEMAND_FILE_PULL
    | CAP_MULTI_DEVICE_FILE_PULL
    | CAP_MULTI_DEVICE_FILE_POLICY
    | CAP_BURN_MESSAGE
    | CAP_GROUP_PROFILE;

/// Checks whether all bits in `flag` are set in `capability_flags`.
pub const fn has_capability(capability_flags: u32, flag: u32) -> bool {
    (capability_flags & flag) == flag
}

/// Domain separation prefixes for signing, hashing, and HKDF derivation.
pub const DOMAIN_NETWORK_HASH: &[u8] = b"limes-net:";
pub const DOMAIN_DEVICE_CERT_V1: &[u8] = b"limes-device-cert-v1";
pub const DOMAIN_DEVICE_REVOCATION_V1: &[u8] = b"limes-device-revocation-v1";
pub const DOMAIN_BEACON_V1: &[u8] = b"limes-beacon-v1";
pub const DOMAIN_GOSSIP_V1: &[u8] = b"limes-gossip-v1";
pub const DOMAIN_E2EE_V1: &[u8] = b"limes-e2ee-v1";
pub const DOMAIN_GROUP_MEMBERS_V1: &[u8] = b"limes-group-members-v1";
pub const DOMAIN_GROUP_META_V2: &[u8] = b"limes-group-meta-v2";
pub const DOMAIN_PAIRING_CLIENT_MAC_V1: &[u8] = b"limes-pairing-client-v1";
pub const DOMAIN_PAIRING_SERVER_MAC_V1: &[u8] = b"limes-pairing-server-v1";
pub const DOMAIN_RELEASE_MANIFEST_V1: &[u8] = b"limes-release-manifest-v1";

pub const HKDF_INFO_A2C: &[u8] = b"limes-a2c";
pub const HKDF_INFO_C2A: &[u8] = b"limes-c2a";
pub const HKDF_INFO_PAIRING_C2S: &[u8] = b"limes-pairing-c2s";
pub const HKDF_INFO_PAIRING_S2C: &[u8] = b"limes-pairing-s2c";
pub const HKDF_INFO_BACKUP_V1: &[u8] = b"limes-backup-v1";
