//! Limes networking layer (`lm-net`, Session 3 — Part 1):
//! - Physical IPv4 NIC enumeration, virtual adapter filtering, and multi-subnet `is_bridge` sensing
//! - Multi-NIC UDP `DiscoveryBeacon` broadcaster/listener with first-packet Ed25519 verification
//!   and clock-skew-tolerant `(boot_id, seq)` replay protection
//! - Ed25519 self-signed X.509 mTLS certificate generation and strict SPKI peer verification
//! - Gigabit/2.5GbE LAN-tuned QUIC (`quinn`) endpoint (8 MiB UDP buffers, 16/64 MiB windows, PMTUD, BBR)
//! - Stream `0x01` Control & Chat mutual `DeviceCert` handshake and messaging
//! - Stream `0x02` resumable chunked large-file transfer integrated with `lm-storage` `.part`
//!   writers, SQLite `chunk_bitmap`, verified instant-match, and disk-free-space guard.
//!
//! Note: `BridgeGossip` (TTL=1) and Stream `0x03` zero-disk E2EE relay belong to Session 4.

pub mod discovery;
pub mod error;
pub mod framing;
pub mod nic;
pub mod node;
pub mod quic;
pub mod stream_control;
pub mod stream_file;
pub mod tls;

pub use discovery::{
    DEFAULT_BEACON_INTERVAL, DEFAULT_BURST_DELAYS, DEFAULT_PEER_OFFLINE_TIMEOUT, DatagramOutcome,
    DiscoveredPeer, DiscoveryConfig, DiscoveryEvent, DiscoveryService, DiscoveryState,
    default_multicast_ipv4,
};
pub use error::NetError;
pub use framing::{read_frame, read_stream_tag, write_frame, write_stream_tag};
pub use nic::{
    NicFilterConfig, NicSnapshot, PhysicalNic, RawIpv4Interface, enumerate_physical_nics,
    filter_interfaces, is_virtual_nic_name,
};
pub use node::{DirectNetNode, NetEvent, NetNodeConfig};
pub use quic::{
    QUIC_BBR_INITIAL_WINDOW_BYTES, QUIC_CONN_RECV_WINDOW_BYTES, QUIC_CONN_SEND_WINDOW_BYTES,
    QUIC_STREAM_RECV_WINDOW_BYTES, QUIC_UDP_SOCKET_BUFFER_BYTES, QuicTransport,
    bind_tuned_udp_socket, build_lan_transport_config,
};
pub use stream_control::{
    AllowAllPolicy, ControlHandshakeInfo, ControlStream, HandshakePolicy, LocalControlProfile,
    accept_control_stream, open_control_stream,
};
pub use stream_file::{
    DEFAULT_CHECKPOINT_INTERVAL_CHUNKS, FileReceiveConfig, FileReceiveResult, FileSendResult,
    MAX_FILE_FRAME_BYTES, SendFileRequest, TransferProgress, accept_file_transfer, send_file,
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
