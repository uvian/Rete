//! QUIC mTLS endpoint and Gigabit / 2.5GbE LAN transport tuning.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 3.C:
//! - Requests 8 MiB OS UDP `SO_RCVBUF` and `SO_SNDBUF` (with graceful downgrade warning).
//! - Configures Quinn `TransportConfig` with 16 MiB `stream_receive_window`, 64 MiB
//!   `receive_window` & `send_window`, PMTUD enabled, and BBR congestion control with enlarged
//!   initial window to saturate Gigabit LAN links.
//! - Supports auto-incrementing the default QUIC port (`47682`) when `AddrInUse` occurs.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use lm_proto::PublicKeyBytes;
use quinn::congestion::BbrConfig;
use quinn::{Endpoint, EndpointConfig, IdleTimeout, MtuDiscoveryConfig, TransportConfig, VarInt};
use socket2::{Domain, Protocol, Socket, Type};
use tracing::{debug, info, warn};

use crate::NetError;
use crate::tls::{
    DeviceTlsIdentity, LIMES_TLS_SERVER_NAME, PeerCertIdentity, peer_identity_from_connection,
};

/// Requested OS UDP socket receive/send buffer size (8 MiB).
pub const QUIC_UDP_SOCKET_BUFFER_BYTES: usize = 8 * 1024 * 1024;

/// Per-stream QUIC receive window (16 MiB).
pub const QUIC_STREAM_RECV_WINDOW_BYTES: u32 = 16 * 1024 * 1024;

/// Connection-level QUIC receive window (64 MiB).
pub const QUIC_CONN_RECV_WINDOW_BYTES: u32 = 64 * 1024 * 1024;

/// Connection-level QUIC send window (64 MiB).
pub const QUIC_CONN_SEND_WINDOW_BYTES: u64 = 64 * 1024 * 1024;

/// Enlarged BBR initial congestion window (1 MiB) so 100MB-class LAN transfers ramp immediately.
pub const QUIC_BBR_INITIAL_WINDOW_BYTES: u64 = 1024 * 1024;

/// Maximum consecutive ports tried when `auto_increment` is enabled on port conflict.
const MAX_PORT_AUTO_INCREMENT_ATTEMPTS: u16 = 32;

/// Builds the Gigabit/2.5GbE LAN-tuned `quinn::TransportConfig`.
pub fn build_lan_transport_config() -> Result<Arc<TransportConfig>, NetError> {
    let mut transport = TransportConfig::default();

    transport.stream_receive_window(VarInt::from_u32(QUIC_STREAM_RECV_WINDOW_BYTES));
    transport.receive_window(VarInt::from_u32(QUIC_CONN_RECV_WINDOW_BYTES));
    transport.send_window(QUIC_CONN_SEND_WINDOW_BYTES);
    transport.mtu_discovery_config(Some(MtuDiscoveryConfig::default()));

    let mut bbr = BbrConfig::default();
    bbr.initial_window(QUIC_BBR_INITIAL_WINDOW_BYTES);
    transport.congestion_controller_factory(Arc::new(bbr));

    transport.keep_alive_interval(Some(Duration::from_secs(5)));
    let idle_timeout = IdleTimeout::try_from(Duration::from_secs(30))
        .map_err(|e| NetError::QuicConfig(e.to_string()))?;
    transport.max_idle_timeout(Some(idle_timeout));

    Ok(Arc::new(transport))
}

/// Creates and binds a LAN-tuned IPv4 UDP socket requesting 8 MiB OS buffers,
/// gracefully downgrading with a warning if the OS caps buffer sizes.
pub fn bind_tuned_udp_socket(
    bind_ip: Ipv4Addr,
    preferred_port: u16,
    auto_increment: bool,
) -> Result<std::net::UdpSocket, NetError> {
    let max_tries = if preferred_port == 0 || !auto_increment {
        1
    } else {
        MAX_PORT_AUTO_INCREMENT_ATTEMPTS
    };

    let mut last_err = None;
    for offset in 0..max_tries {
        let port = if preferred_port == 0 {
            0
        } else {
            preferred_port.saturating_add(offset)
        };

        let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        configure_udp_buffers(&sock);
        sock.set_nonblocking(true)?;

        let addr = SocketAddrV4::new(bind_ip, port);
        match sock.bind(&addr.into()) {
            Ok(()) => {
                if offset > 0 {
                    info!(
                        preferred_port,
                        bound_port = port,
                        "preferred QUIC port was busy; auto-incremented to free port"
                    );
                }
                return Ok(sock.into());
            }
            Err(err) if err.kind() == ErrorKind::AddrInUse && offset + 1 < max_tries => {
                debug!(port, "QUIC port already in use, trying next port");
                last_err = Some(err);
                continue;
            }
            Err(err) => return Err(NetError::Io(err)),
        }
    }

    Err(NetError::Io(last_err.unwrap_or_else(|| {
        std::io::Error::new(ErrorKind::AddrInUse, "no available QUIC port in range")
    })))
}

fn configure_udp_buffers(sock: &Socket) {
    if let Err(err) = sock.set_recv_buffer_size(QUIC_UDP_SOCKET_BUFFER_BYTES) {
        warn!(
            requested = QUIC_UDP_SOCKET_BUFFER_BYTES,
            %err,
            "failed to set OS UDP SO_RCVBUF to 8 MiB; continuing with OS default"
        );
    } else if let Ok(actual) = sock.recv_buffer_size()
        && actual < QUIC_UDP_SOCKET_BUFFER_BYTES
    {
        warn!(
            requested = QUIC_UDP_SOCKET_BUFFER_BYTES,
            actual, "OS capped UDP SO_RCVBUF below requested 8 MiB"
        );
    }

    if let Err(err) = sock.set_send_buffer_size(QUIC_UDP_SOCKET_BUFFER_BYTES) {
        warn!(
            requested = QUIC_UDP_SOCKET_BUFFER_BYTES,
            %err,
            "failed to set OS UDP SO_SNDBUF to 8 MiB; continuing with OS default"
        );
    } else if let Ok(actual) = sock.send_buffer_size()
        && actual < QUIC_UDP_SOCKET_BUFFER_BYTES
    {
        warn!(
            requested = QUIC_UDP_SOCKET_BUFFER_BYTES,
            actual, "OS capped UDP SO_SNDBUF below requested 8 MiB"
        );
    }
}

/// Dual-role (server + client) QUIC mTLS transport endpoint.
#[derive(Clone)]
pub struct QuicTransport {
    endpoint: Endpoint,
    tls_identity: Arc<DeviceTlsIdentity>,
    transport_config: Arc<TransportConfig>,
    local_addr: SocketAddr,
}

impl QuicTransport {
    /// Binds a QUIC mTLS endpoint on `bind_ip:preferred_port` with Gigabit LAN transport tuning.
    pub fn bind(
        tls_identity: Arc<DeviceTlsIdentity>,
        bind_ip: Ipv4Addr,
        preferred_port: u16,
        auto_increment: bool,
    ) -> Result<Self, NetError> {
        let transport_config = build_lan_transport_config()?;
        let server_config =
            tls_identity.build_quinn_server_config(Arc::clone(&transport_config))?;
        let std_socket = bind_tuned_udp_socket(bind_ip, preferred_port, auto_increment)?;
        let local_addr = std_socket.local_addr()?;

        let endpoint = Endpoint::new(
            EndpointConfig::default(),
            Some(server_config),
            std_socket,
            Arc::new(quinn::TokioRuntime),
        )?;

        info!(%local_addr, "bound Gigabit-tuned QUIC mTLS endpoint");

        Ok(Self {
            endpoint,
            tls_identity,
            transport_config,
            local_addr,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn tls_identity(&self) -> &Arc<DeviceTlsIdentity> {
        &self.tls_identity
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Initiates a 1-RTT QUIC mTLS connection to `addr`.
    ///
    /// When `expected_dev_pk` is `Some(pk)` (e.g., from a verified `DiscoveryBeacon`), the TLS
    /// handshake strictly rejects any server whose certificate SPKI does not equal `pk`.
    pub async fn connect(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
    ) -> Result<(quinn::Connection, PeerCertIdentity), NetError> {
        let client_config = self
            .tls_identity
            .build_quinn_client_config(expected_dev_pk, Arc::clone(&self.transport_config))?;
        let connecting = self
            .endpoint
            .connect_with(client_config, addr, LIMES_TLS_SERVER_NAME)?;
        let conn = connecting.await?;
        let peer_id = peer_identity_from_connection(&conn)?;

        if let Some(expected) = expected_dev_pk
            && peer_id.dev_pk != expected
        {
            conn.close(VarInt::from_u32(1), b"peer key mismatch");
            return Err(NetError::PeerIdentityMismatch(
                "mTLS peer Ed25519 key did not match expected_dev_pk",
            ));
        }
        Ok((conn, peer_id))
    }

    /// Accepts the next incoming QUIC connection (or returns `None` when endpoint is closed).
    pub async fn accept(&self) -> Option<quinn::Incoming> {
        self.endpoint.accept().await
    }

    /// Closes the QUIC endpoint gracefully.
    pub fn close(&self) {
        self.endpoint.close(VarInt::from_u32(0), b"shutdown");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nic::{NicFilterConfig, enumerate_physical_nics};
    use lm_crypto::DeviceKeypair;

    fn test_ipv4() -> Ipv4Addr {
        enumerate_physical_nics(&NicFilterConfig::default())
            .ok()
            .and_then(|snap| snap.nics.first().map(|n| n.ip))
            .unwrap_or(Ipv4Addr::LOCALHOST)
    }

    #[tokio::test]
    async fn quic_mtls_handshake_smoke() {
        let ip = test_ipv4();
        let kp_a = DeviceKeypair::generate();
        let kp_b = DeviceKeypair::generate();
        let id_a = Arc::new(DeviceTlsIdentity::from_keypair(&kp_a).unwrap());
        let id_b = Arc::new(DeviceTlsIdentity::from_keypair(&kp_b).unwrap());

        let ep_a = QuicTransport::bind(id_a, ip, 0, false).unwrap();
        let ep_b = QuicTransport::bind(id_b, ip, 0, false).unwrap();
        let target_b = ep_b.local_addr();

        let accept_task = tokio::spawn(async move {
            let inc = ep_b.accept().await.expect("incoming");
            let conn = inc.await.expect("server handshake");
            peer_identity_from_connection(&conn).unwrap()
        });

        let (conn_a, peer_b) = tokio::time::timeout(
            Duration::from_secs(5),
            ep_a.connect(target_b, Some(kp_b.public_key())),
        )
        .await
        .expect("connect timed out")
        .expect("client handshake");

        assert_eq!(peer_b.dev_pk, kp_b.public_key());
        assert_eq!(peer_b.device_id, kp_b.device_id());
        let peer_a = accept_task.await.unwrap();
        assert_eq!(peer_a.dev_pk, kp_a.public_key());
        assert_eq!(peer_a.device_id, kp_a.device_id());

        conn_a.close(VarInt::from_u32(0), b"done");
        ep_a.close();
    }
}
