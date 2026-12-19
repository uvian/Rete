//! Limes networking layer (`lm-net`, Sessions 3 & 4):
//! - Physical IPv4 NIC enumeration, virtual adapter filtering, and multi-subnet `is_bridge` sensing
//! - Multi-NIC UDP `DiscoveryBeacon` & TTL=1 `BridgeGossip` (`<= 1200B` chunked) with first-packet
//!   Ed25519 verification, clock-skew-tolerant replay protection, and network/sleep self-healing
//! - Smart `RouteTable` (direct-first, lowest-load/RTT bridge selection, automatic failover)
//! - Ed25519 self-signed X.509 mTLS certificate generation and strict SPKI peer verification
//! - Gigabit/2.5GbE LAN-tuned QUIC (`quinn`) endpoint (8 MiB UDP buffers, 16/64 MiB windows, PMTUD, BBR)
//! - Stream `0x01` Control & Chat mutual `DeviceCert` handshake and messaging
//! - Stream `0x02` resumable chunked large-file transfer integrated with `lm-storage`
//! - Stream `0x03` independent logic-stream zero-disk `copy_bidirectional` relay with mTLS source
//!   ID verification, `max_relay_streams`, idle timeout, shared token-bucket `ThrottledStream`,
//!   and 1-RTT ephemeral X25519 + Ed25519 + ChaCha20-Poly1305 E2EE framing.

pub mod discovery;
pub mod error;
pub mod framing;
pub mod nic;
pub mod node;
pub mod quic;
pub mod relay;
pub mod routing;
pub mod stream_control;
pub mod stream_ephemeral;
pub mod stream_file;
pub mod stream_pairing;
pub mod tls;

pub use discovery::{
    BridgeLoadProvider, DEFAULT_BEACON_INTERVAL, DEFAULT_BURST_DELAYS, DEFAULT_GOSSIP_INTERVAL,
    DEFAULT_GOSSIP_PEER_TIMEOUT, DEFAULT_MONITOR_INTERVAL, DEFAULT_PEER_OFFLINE_TIMEOUT,
    DEFAULT_SLEEP_JUMP_THRESHOLD, DatagramOutcome, DiscoveredPeer, DiscoveryConfig, DiscoveryEvent,
    DiscoveryService, DiscoveryState, DynamicBeaconProfile, NetworkHealReason, PeerRttLookup,
    SimulatedSubnet, build_signed_gossip_datagrams, default_multicast_ipv4, detect_sleep_wake_jump,
    nic_topology_changed,
};
pub use error::NetError;
pub use framing::{read_frame, read_stream_tag, write_frame, write_stream_tag};
pub use nic::{
    NicFilterConfig, NicSnapshot, PhysicalNic, RawIpv4Interface, enumerate_physical_nics,
    enumerate_physical_nics_with_fallback, filter_interfaces, is_virtual_nic_name,
    resolve_nic_snapshot_with_fallback,
};
pub use node::{DirectNetNode, NetEvent, NetNode, NetNodeConfig};
pub use quic::{
    QUIC_BBR_INITIAL_WINDOW_BYTES, QUIC_CONN_RECV_WINDOW_BYTES, QUIC_CONN_SEND_WINDOW_BYTES,
    QUIC_STREAM_RECV_WINDOW_BYTES, QUIC_UDP_SOCKET_BUFFER_BYTES, QuicTransport,
    bind_tuned_udp_socket, build_lan_transport_config,
};
pub use relay::{
    DEFAULT_MAX_RELAY_BYTES_PER_SEC, DEFAULT_MAX_RELAY_MB_PER_SEC, DEFAULT_MAX_RELAY_STREAMS,
    DEFAULT_RELAY_IDLE_TIMEOUT, E2eeRecvHalf, E2eeSendHalf, MAX_E2EE_PLAINTEXT_CHUNK_BYTES,
    MAX_RELAY_HANDSHAKE_FRAME_BYTES, QuicBiStream, RelayActivity, RelayConfig, RelayRuntime,
    RelayStats, RelayStreamPermit, SharedTokenBucket, ThrottledStream, accept_e2ee_responder,
    open_e2ee_initiator, open_relayed_e2ee_stream, pipe_zero_disk_streams,
};
pub use routing::{BridgeCandidate, PeerRoute, Route, RouteEvent, RouteTable};
pub use stream_control::{
    AllowAllPolicy, ControlFuture, ControlHandshakeInfo, ControlStream, ControlStreamHandler,
    HandshakePolicy, LocalControlProfile, accept_control_stream, open_control_stream,
    open_control_stream_on,
};
pub use stream_ephemeral::{
    EphemeralFuture, EphemeralStreamHandler, accept_ephemeral_stream, send_ephemeral_on,
};
pub use stream_file::{
    DEFAULT_CHECKPOINT_INTERVAL_CHUNKS, FileOfferDecision, FileOfferPolicy, FilePolicyFuture,
    FileReceiveConfig, FileReceiveResult, FileSendResult, MAX_FILE_FRAME_BYTES, SendFileRequest,
    TransferAbortKind, TransferProgress, TransferStopToken, accept_file_transfer,
    accept_file_transfer_for_peer, send_file, send_file_on, send_file_on_with_stop,
    send_file_with_stop,
};
pub use stream_pairing::{
    PairingFuture, PairingHandler, accept_pairing_stream, run_pairing_stream_on,
};
pub use tls::{
    ALPN_LIMES_V1, DeviceTlsIdentity, LIMES_TLS_SERVER_NAME, PeerCertIdentity,
    extract_ed25519_pubkey_from_cert, peer_identity_from_connection,
};

/// Returns the crate identifier for smoke verification.
pub fn crate_name() -> &'static str {
    "lm-net"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(crate_name(), "lm-net");
    }
}
