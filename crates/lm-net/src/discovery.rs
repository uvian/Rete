//! Multi-NIC UDP `DiscoveryBeacon` broadcaster/listener with first-packet Ed25519 verification
//! and clock-skew-tolerant `(boot_id, seq)` replay protection.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Section 2:
//! - Receiver binds `0.0.0.0:<port>` (`SO_REUSEADDR`) and joins `239.255.76.77` on every active
//!   physical IPv4 interface; incoming neighbor subnets are classified by `(ip, netmask)` matching.
//! - Sender creates one UDP socket per active physical IPv4 interface (`<iface_ip>:0`,
//!   `IP_MULTICAST_IF = iface_ip`), transmitting to both multicast and directed subnet broadcast.
//! - Every received beacon undergoes immediate `BLAKE3(dev_pk) == device_id` + Ed25519 signature
//!   verification before entering the neighbor table.
//! - `BridgeGossip` (`0x02`) is intentionally NOT handled in Session 3 (reserved for Session 4).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lm_crypto::{DeviceKeypair, verify_discovery_beacon};
use lm_proto::{
    CAP_DEFAULT_DESKTOP, DEFAULT_DISCOVERY_PORT, DEFAULT_MULTICAST_ADDR, DeviceId, DeviceType,
    DiscoveryBeacon, HashBytes, MAX_UDP_DATAGRAM_BYTES, PROTO_VERSION, PresenceStatus,
    PublicKeyBytes, UdpDatagram, UserId, decode_udp_datagram, encode_udp_datagram,
};
use rand::RngCore;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{debug, info, warn};

use crate::NetError;
use crate::nic::{NicFilterConfig, NicSnapshot, PhysicalNic, enumerate_physical_nics};

/// Default steady-state discovery beacon broadcast period (5 seconds).
pub const DEFAULT_BEACON_INTERVAL: Duration = Duration::from_secs(5);

/// Default peer offline expiration threshold (20 seconds without heartbeat).
pub const DEFAULT_PEER_OFFLINE_TIMEOUT: Duration = Duration::from_secs(20);

/// Startup/wake burst delays following the initial `t = 0s` packet: `+1s` (t=1s), `+2s` (t=3s).
pub const DEFAULT_BURST_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

/// Parses the default IPv4 multicast address (`239.255.76.77`).
pub fn default_multicast_ipv4() -> Ipv4Addr {
    DEFAULT_MULTICAST_ADDR
        .parse()
        .unwrap_or(Ipv4Addr::new(239, 255, 76, 77))
}

/// Configuration for the multi-NIC UDP `DiscoveryBeacon` engine.
#[derive(Debug, Clone)]
pub struct DiscoveryConfig {
    pub discovery_port: u16,
    pub multicast_addr: Ipv4Addr,
    pub quic_port: u16,
    pub network_hash: HashBytes,
    pub user_id: UserId,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub app_version: String,
    pub presence: PresenceStatus,
    pub status_text: String,
    pub profile_version: u64,
    pub capability_flags: u32,
    pub bridge_load: u8,
    pub nic_filter: NicFilterConfig,
    pub beacon_interval: Duration,
    pub burst_delays: Vec<Duration>,
    pub peer_offline_timeout: Duration,
    /// Optional extra unicast targets (primarily for deterministic loopback tests).
    pub extra_beacon_targets: Vec<SocketAddr>,
    /// Optional static fallback peer addresses (`limes.toml` `static_peers`).
    pub static_peers: Vec<SocketAddr>,
    /// Optional pre-populated NIC snapshot override (useful in unit tests).
    pub override_nic_snapshot: Option<NicSnapshot>,
}

impl DiscoveryConfig {
    /// Creates a sensible production configuration for a desktop node on the default LAN ports.
    pub fn new(
        user_id: UserId,
        display_name: impl Into<String>,
        device_name: impl Into<String>,
        quic_port: u16,
        network_hash: HashBytes,
    ) -> Self {
        Self {
            discovery_port: DEFAULT_DISCOVERY_PORT,
            multicast_addr: default_multicast_ipv4(),
            quic_port,
            network_hash,
            user_id,
            display_name: display_name.into(),
            department: String::new(),
            device_name: device_name.into(),
            device_type: DeviceType::Desktop,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            presence: PresenceStatus::Online,
            status_text: String::new(),
            profile_version: 1,
            capability_flags: CAP_DEFAULT_DESKTOP,
            bridge_load: 0,
            nic_filter: NicFilterConfig::default(),
            beacon_interval: DEFAULT_BEACON_INTERVAL,
            burst_delays: DEFAULT_BURST_DELAYS.to_vec(),
            peer_offline_timeout: DEFAULT_PEER_OFFLINE_TIMEOUT,
            extra_beacon_targets: Vec::new(),
            static_peers: Vec::new(),
            override_nic_snapshot: None,
        }
    }
}

/// Verified LAN neighbor tracked by the discovery engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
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
    pub app_version: String,
    pub quic_addr: SocketAddr,
    pub nic_name: Option<String>,
    pub subnet: Option<(Ipv4Addr, Ipv4Addr)>,
    pub is_bridge: bool,
    pub bridge_load: u8,
    pub capability_flags: u32,
    pub last_seen: Instant,
}

impl DiscoveredPeer {
    /// Returns `true` when any externally meaningful metadata or endpoint changed.
    fn metadata_differs(&self, other: &Self) -> bool {
        self.user_id != other.user_id
            || self.dev_pk != other.dev_pk
            || self.display_name != other.display_name
            || self.department != other.department
            || self.device_name != other.device_name
            || self.device_type != other.device_type
            || self.presence != other.presence
            || self.status_text != other.status_text
            || self.profile_version != other.profile_version
            || self.app_version != other.app_version
            || self.quic_addr != other.quic_addr
            || self.nic_name != other.nic_name
            || self.subnet != other.subnet
            || self.is_bridge != other.is_bridge
            || self.bridge_load != other.bridge_load
            || self.capability_flags != other.capability_flags
    }
}

/// Events emitted by the discovery engine when neighbors join, update, or time out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryEvent {
    PeerDiscovered(DiscoveredPeer),
    PeerUpdated(DiscoveredPeer),
    PeerOffline {
        device_id: DeviceId,
        user_id: UserId,
        display_name: String,
    },
}

/// Outcome of processing a single inbound UDP discovery datagram (useful for diagnostics & tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatagramOutcome {
    Accepted(Option<Box<DiscoveryEvent>>),
    IgnoredSelf,
    IgnoredNetworkMismatch,
    IgnoredBridgeGossip,
    RejectedMalformed,
    RejectedInvalidSignature,
    RejectedReplay,
}

/// Pure, clock-injectable discovery verification and neighbor table state machine.
pub struct DiscoveryState {
    local_device_id: DeviceId,
    network_hash: HashBytes,
    nic_snapshot: NicSnapshot,
    replay_window: HashMap<DeviceId, (u64, u64)>,
    peers: HashMap<DeviceId, DiscoveredPeer>,
    offline_timeout: Duration,
}

impl DiscoveryState {
    pub fn new(
        local_device_id: DeviceId,
        network_hash: HashBytes,
        nic_snapshot: NicSnapshot,
        offline_timeout: Duration,
    ) -> Self {
        Self {
            local_device_id,
            network_hash,
            nic_snapshot,
            replay_window: HashMap::new(),
            peers: HashMap::new(),
            offline_timeout,
        }
    }

    pub fn nic_snapshot(&self) -> &NicSnapshot {
        &self.nic_snapshot
    }

    pub fn peers(&self) -> Vec<DiscoveredPeer> {
        self.peers.values().cloned().collect()
    }

    pub fn get_peer(&self, device_id: &DeviceId) -> Option<DiscoveredPeer> {
        self.peers.get(device_id).cloned()
    }

    /// Decodes, verifies, anti-replay checks, and records a raw UDP discovery datagram.
    pub fn process_raw_datagram(
        &mut self,
        raw: &[u8],
        src_addr: SocketAddr,
        now: Instant,
    ) -> DatagramOutcome {
        let datagram = match decode_udp_datagram(raw) {
            Ok(d) => d,
            Err(err) => {
                debug!(%src_addr, %err, "dropped malformed UDP discovery datagram");
                return DatagramOutcome::RejectedMalformed;
            }
        };

        match datagram {
            UdpDatagram::BridgeGossip(_) => {
                // BridgeGossip handling is explicitly deferred to Session 4.
                debug!(%src_addr, "ignoring BridgeGossip datagram in Session 3 direct discovery");
                DatagramOutcome::IgnoredBridgeGossip
            }
            UdpDatagram::DiscoveryBeacon(beacon) => self.process_beacon(beacon, src_addr, now),
        }
    }

    /// Verifies and applies a decoded `DiscoveryBeacon`.
    pub fn process_beacon(
        &mut self,
        beacon: DiscoveryBeacon,
        src_addr: SocketAddr,
        now: Instant,
    ) -> DatagramOutcome {
        if beacon.device_id == self.local_device_id {
            return DatagramOutcome::IgnoredSelf;
        }
        if beacon.network_hash != self.network_hash {
            debug!(%src_addr, "dropped DiscoveryBeacon with different network_hash");
            return DatagramOutcome::IgnoredNetworkMismatch;
        }

        // First-packet cryptographic verification: BLAKE3(dev_pk) == device_id and Ed25519 signature.
        if let Err(err) = verify_discovery_beacon(&beacon) {
            warn!(%src_addr, %err, "rejected DiscoveryBeacon failing first-packet verification");
            return DatagramOutcome::RejectedInvalidSignature;
        }

        // Clock-skew-tolerant anti-replay: reject seq <= last_seq for the same boot_id,
        // while permitting a reset whenever the sender restarts with a new random boot_id.
        if let Some(&(prev_boot_id, prev_seq)) = self.replay_window.get(&beacon.device_id)
            && prev_boot_id == beacon.boot_id
            && beacon.seq <= prev_seq
        {
            debug!(
                %src_addr,
                boot_id = beacon.boot_id,
                seq = beacon.seq,
                prev_seq,
                "dropped replayed or out-of-order DiscoveryBeacon"
            );
            return DatagramOutcome::RejectedReplay;
        }
        self.replay_window
            .insert(beacon.device_id, (beacon.boot_id, beacon.seq));

        let (nic_name, subnet) = match src_addr.ip() {
            IpAddr::V4(v4) => match self.nic_snapshot.match_peer_nic(v4) {
                Some(nic) => (Some(nic.name.clone()), Some(nic.subnet_key())),
                None => (None, None),
            },
            IpAddr::V6(_) => (None, None),
        };

        let peer = DiscoveredPeer {
            user_id: beacon.user_id,
            device_id: beacon.device_id,
            dev_pk: beacon.dev_pk,
            display_name: beacon.display_name,
            department: beacon.department,
            device_name: beacon.device_name,
            device_type: beacon.device_type,
            presence: beacon.presence,
            status_text: beacon.status_text,
            profile_version: beacon.profile_version,
            app_version: beacon.app_version,
            quic_addr: SocketAddr::new(src_addr.ip(), beacon.quic_port),
            nic_name,
            subnet,
            is_bridge: beacon.is_bridge,
            bridge_load: beacon.bridge_load,
            capability_flags: beacon.capability_flags,
            last_seen: now,
        };

        let event = match self.peers.get(&peer.device_id) {
            None => {
                self.peers.insert(peer.device_id, peer.clone());
                Some(Box::new(DiscoveryEvent::PeerDiscovered(peer)))
            }
            Some(existing) => {
                let changed = existing.metadata_differs(&peer);
                self.peers.insert(peer.device_id, peer.clone());
                if changed {
                    Some(Box::new(DiscoveryEvent::PeerUpdated(peer)))
                } else {
                    None
                }
            }
        };

        DatagramOutcome::Accepted(event)
    }

    /// Expires neighbors that have not sent a valid heartbeat within `offline_timeout`.
    pub fn sweep_expired(&mut self, now: Instant) -> Vec<DiscoveryEvent> {
        let timeout = self.offline_timeout;
        let expired_ids: Vec<DeviceId> = self
            .peers
            .iter()
            .filter(|(_, peer)| now.saturating_duration_since(peer.last_seen) >= timeout)
            .map(|(id, _)| *id)
            .collect();

        let mut events = Vec::with_capacity(expired_ids.len());
        for id in expired_ids {
            if let Some(peer) = self.peers.remove(&id) {
                events.push(DiscoveryEvent::PeerOffline {
                    device_id: peer.device_id,
                    user_id: peer.user_id,
                    display_name: peer.display_name,
                });
            }
        }
        events
    }
}

struct NicSenderSocket {
    nic: PhysicalNic,
    socket: UdpSocket,
}

/// Running multi-NIC UDP discovery service.
pub struct DiscoveryService {
    state: Arc<RwLock<DiscoveryState>>,
    local_addr: SocketAddr,
    events_tx: broadcast::Sender<DiscoveryEvent>,
    burst_tx: mpsc::Sender<()>,
    shutdown_tx: watch::Sender<bool>,
    task_handle: Option<tokio::task::JoinHandle<()>>,
}

impl DiscoveryService {
    /// Starts the multi-NIC UDP `DiscoveryBeacon` broadcaster and listener.
    pub async fn start(
        device_keypair: Arc<DeviceKeypair>,
        config: DiscoveryConfig,
    ) -> Result<Self, NetError> {
        let nic_snapshot = match &config.override_nic_snapshot {
            Some(snap) => snap.clone(),
            None => enumerate_physical_nics(&config.nic_filter)?,
        };

        let recv_socket = bind_discovery_receiver(
            config.discovery_port,
            config.multicast_addr,
            &nic_snapshot.nics,
        )?;
        let local_addr = recv_socket.local_addr()?;
        let effective_port = local_addr.port();

        let senders = build_nic_senders(&nic_snapshot.nics);
        let fallback_sender = if senders.is_empty() && !config.extra_beacon_targets.is_empty() {
            Some(bind_fallback_sender()?)
        } else {
            None
        };

        info!(
            %local_addr,
            physical_nics = nic_snapshot.nics.len(),
            is_bridge = nic_snapshot.is_bridge,
            "started multi-NIC UDP discovery service"
        );

        let state = Arc::new(RwLock::new(DiscoveryState::new(
            device_keypair.device_id(),
            config.network_hash,
            nic_snapshot.clone(),
            config.peer_offline_timeout,
        )));

        let (events_tx, _) = broadcast::channel(128);
        let (burst_tx, mut burst_rx) = mpsc::channel::<()>(8);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let boot_id = random_boot_id();
        let seq = Arc::new(AtomicU64::new(0));
        let is_bridge = nic_snapshot.is_bridge;

        let state_bg = Arc::clone(&state);
        let events_bg = events_tx.clone();
        let kp_bg = Arc::clone(&device_keypair);

        let task_handle = tokio::spawn(async move {
            let mut recv_buf = [0u8; MAX_UDP_DATAGRAM_BYTES + 256];
            let sweep_period = config
                .peer_offline_timeout
                .checked_div(4)
                .unwrap_or(Duration::from_secs(1))
                .clamp(Duration::from_millis(50), Duration::from_secs(1));
            let mut sweep_interval = tokio::time::interval(sweep_period);
            sweep_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            // Schedule initial startup burst: t=0s immediately, then burst_delays, then steady beacon_interval.
            let mut pending_burst: std::collections::VecDeque<Duration> =
                config.burst_delays.iter().copied().collect();
            let mut send_now = true;
            let next_send = tokio::time::sleep(Duration::ZERO);
            tokio::pin!(next_send);

            loop {
                if send_now {
                    send_now = false;
                    let next_seq = seq.fetch_add(1, Ordering::Relaxed) + 1;
                    match build_signed_beacon(&kp_bg, &config, boot_id, next_seq, is_bridge) {
                        Ok(bytes) => {
                            broadcast_beacon_bytes(
                                &bytes,
                                &senders,
                                fallback_sender.as_ref(),
                                config.multicast_addr,
                                effective_port,
                                &config.extra_beacon_targets,
                            )
                            .await;
                        }
                        Err(err) => {
                            warn!(%err, "failed to encode/sign outbound DiscoveryBeacon");
                        }
                    }

                    let delay = pending_burst.pop_front().unwrap_or(config.beacon_interval);
                    next_send
                        .as_mut()
                        .reset(tokio::time::Instant::now() + delay);
                }

                tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            debug!("discovery service shutting down");
                            break;
                        }
                    }
                    Some(()) = burst_rx.recv() => {
                        pending_burst = config.burst_delays.iter().copied().collect();
                        send_now = true;
                    }
                    () = &mut next_send => {
                        send_now = true;
                    }
                    _ = sweep_interval.tick() => {
                        let expired = match state_bg.write() {
                            Ok(mut guard) => guard.sweep_expired(Instant::now()),
                            Err(_) => Vec::new(),
                        };
                        for ev in expired {
                            let _ = events_bg.send(ev);
                        }
                    }
                    res = recv_socket.recv_from(&mut recv_buf) => {
                        match res {
                            Ok((len, src_addr)) => {
                                let outcome = match state_bg.write() {
                                    Ok(mut guard) => {
                                        guard.process_raw_datagram(&recv_buf[..len], src_addr, Instant::now())
                                    }
                                    Err(_) => DatagramOutcome::RejectedMalformed,
                                };
                                if let DatagramOutcome::Accepted(Some(ev)) = outcome {
                                    let _ = events_bg.send(*ev);
                                }
                            }
                            Err(err) => {
                                // On Windows, UDP sockets can transiently surface WSAECONNRESET
                                // (10054) when an earlier destination returned ICMP port unreachable.
                                debug!(%err, "UDP discovery recv_from error (continuing)");
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            state,
            local_addr,
            events_tx,
            burst_tx,
            shutdown_tx,
            task_handle: Some(task_handle),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DiscoveryEvent> {
        self.events_tx.subscribe()
    }

    /// Triggers an immediate `0s, 1s, 3s` burst broadcast (e.g., on wake or manual refresh).
    pub fn trigger_burst(&self) {
        let _ = self.burst_tx.try_send(());
    }

    /// Returns a snapshot of currently active verified peers.
    pub fn peers(&self) -> Vec<DiscoveredPeer> {
        self.state
            .read()
            .map(|guard| guard.peers())
            .unwrap_or_default()
    }

    /// Looks up a currently active peer by `DeviceID`.
    pub fn get_peer(&self, device_id: &DeviceId) -> Option<DiscoveredPeer> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.get_peer(device_id))
    }

    /// Returns the active physical NIC snapshot used by this discovery service.
    pub fn nic_snapshot(&self) -> NicSnapshot {
        self.state
            .read()
            .map(|guard| guard.nic_snapshot().clone())
            .unwrap_or(NicSnapshot {
                nics: Vec::new(),
                is_bridge: false,
            })
    }

    /// Gracefully stops the discovery background task.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.task_handle.take() {
            let _ = handle.await;
        }
    }
}

impl Drop for DiscoveryService {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

fn bind_discovery_receiver(
    port: u16,
    multicast_addr: Ipv4Addr,
    nics: &[PhysicalNic],
) -> Result<UdpSocket, NetError> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
    {
        let _ = sock.set_reuse_port(true);
    }
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;

    let bind_addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
    sock.bind(&bind_addr.into())?;

    let mut joined_any = false;
    for nic in nics {
        match sock.join_multicast_v4(&multicast_addr, &nic.ip) {
            Ok(()) => {
                joined_any = true;
                debug!(nic = %nic.name, ip = %nic.ip, %multicast_addr, "joined multicast group");
            }
            Err(err) => {
                warn!(nic = %nic.name, ip = %nic.ip, %multicast_addr, %err, "failed to join multicast on NIC");
            }
        }
    }
    if !joined_any && nics.is_empty() {
        let _ = sock.join_multicast_v4(&multicast_addr, &Ipv4Addr::UNSPECIFIED);
    }

    let std_sock: std::net::UdpSocket = sock.into();
    Ok(UdpSocket::from_std(std_sock)?)
}

fn build_nic_senders(nics: &[PhysicalNic]) -> Vec<NicSenderSocket> {
    let mut out = Vec::new();
    for nic in nics {
        match bind_nic_sender(nic.ip) {
            Ok(socket) => out.push(NicSenderSocket {
                nic: nic.clone(),
                socket,
            }),
            Err(err) => {
                warn!(nic = %nic.name, ip = %nic.ip, %err, "failed to bind per-NIC discovery sender socket");
            }
        }
    }
    out
}

fn bind_nic_sender(iface_ip: Ipv4Addr) -> Result<UdpSocket, NetError> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_broadcast(true)?;
    sock.set_multicast_if_v4(&iface_ip)?;
    sock.set_multicast_ttl_v4(1)?;
    sock.set_multicast_loop_v4(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&SocketAddrV4::new(iface_ip, 0).into())?;

    let std_sock: std::net::UdpSocket = sock.into();
    Ok(UdpSocket::from_std(std_sock)?)
}

fn bind_fallback_sender() -> Result<UdpSocket, NetError> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0).into())?;
    let std_sock: std::net::UdpSocket = sock.into();
    Ok(UdpSocket::from_std(std_sock)?)
}

async fn broadcast_beacon_bytes(
    bytes: &[u8],
    senders: &[NicSenderSocket],
    fallback_sender: Option<&UdpSocket>,
    multicast_addr: Ipv4Addr,
    discovery_port: u16,
    extra_targets: &[SocketAddr],
) {
    let mcast_target = SocketAddr::V4(SocketAddrV4::new(multicast_addr, discovery_port));

    for sender in senders {
        if let Err(err) = sender.socket.send_to(bytes, mcast_target).await {
            debug!(nic = %sender.nic.name, %mcast_target, %err, "multicast beacon send error");
        }
        // Directed subnet broadcast dual-insurance for cheap switches that drop multicast.
        if !sender.nic.ip.is_loopback() && sender.nic.prefix_len < 31 {
            let bcast_target =
                SocketAddr::V4(SocketAddrV4::new(sender.nic.broadcast, discovery_port));
            if let Err(err) = sender.socket.send_to(bytes, bcast_target).await {
                debug!(nic = %sender.nic.name, %bcast_target, %err, "subnet broadcast beacon send error");
            }
        }
        for &target in extra_targets {
            if let Err(err) = sender.socket.send_to(bytes, target).await {
                debug!(nic = %sender.nic.name, %target, %err, "extra beacon target send error");
            }
        }
    }

    if senders.is_empty()
        && let Some(sock) = fallback_sender
    {
        for &target in extra_targets {
            if let Err(err) = sock.send_to(bytes, target).await {
                debug!(%target, %err, "fallback beacon send error");
            }
        }
    }
}

fn build_signed_beacon(
    device_keypair: &DeviceKeypair,
    config: &DiscoveryConfig,
    boot_id: u64,
    seq: u64,
    is_bridge: bool,
) -> Result<Vec<u8>, NetError> {
    let mut beacon = DiscoveryBeacon {
        proto_version: PROTO_VERSION,
        app_version: config.app_version.clone(),
        network_hash: config.network_hash,
        boot_id,
        seq,
        user_id: config.user_id,
        device_id: device_keypair.device_id(),
        dev_pk: device_keypair.public_key(),
        display_name: config.display_name.clone(),
        department: config.department.clone(),
        device_name: config.device_name.clone(),
        device_type: config.device_type,
        presence: config.presence,
        status_text: config.status_text.clone(),
        profile_version: config.profile_version,
        quic_port: config.quic_port,
        is_bridge,
        bridge_load: config.bridge_load,
        capability_flags: config.capability_flags,
        timestamp_ms: now_unix_ms(),
        signature: [0u8; 64],
    };
    device_keypair.sign_beacon(&mut beacon)?;
    Ok(encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(beacon))?)
}

fn random_boot_id() -> u64 {
    let mut rng = rand::rngs::OsRng;
    let mut val = rng.next_u64();
    if val == 0 {
        val = 1;
    }
    val
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lm_crypto::{UserKeypair, derive_network_hash};

    fn make_signed_beacon(
        dev_kp: &DeviceKeypair,
        user_id: UserId,
        net_hash: HashBytes,
        boot_id: u64,
        seq: u64,
        display_name: &str,
    ) -> DiscoveryBeacon {
        let mut beacon = DiscoveryBeacon {
            proto_version: PROTO_VERSION,
            app_version: "0.1.0".to_string(),
            network_hash: net_hash,
            boot_id,
            seq,
            user_id,
            device_id: dev_kp.device_id(),
            dev_pk: dev_kp.public_key(),
            display_name: display_name.to_string(),
            department: "Design".to_string(),
            device_name: "Workstation".to_string(),
            device_type: DeviceType::Desktop,
            presence: PresenceStatus::Online,
            status_text: "Ready".to_string(),
            profile_version: 1,
            quic_port: 47682,
            is_bridge: false,
            bridge_load: 0,
            capability_flags: CAP_DEFAULT_DESKTOP,
            timestamp_ms: 1_700_000_000_000,
            signature: [0u8; 64],
        };
        dev_kp.sign_beacon(&mut beacon).unwrap();
        beacon
    }

    #[test]
    fn verifies_signature_rejects_forged_and_replayed_and_expires_peers() {
        let local_kp = DeviceKeypair::generate();
        let peer_user = UserKeypair::generate();
        let peer_kp = DeviceKeypair::generate();
        let net_hash = derive_network_hash("");

        let nic_snap = NicSnapshot {
            nics: vec![PhysicalNic {
                name: "Ethernet".to_string(),
                ip: Ipv4Addr::new(192, 168, 1, 10),
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                network: Ipv4Addr::new(192, 168, 1, 0),
                broadcast: Ipv4Addr::new(192, 168, 1, 255),
                prefix_len: 24,
            }],
            is_bridge: false,
        };

        let mut state = DiscoveryState::new(
            local_kp.device_id(),
            net_hash,
            nic_snap,
            Duration::from_secs(20),
        );
        let src = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 88)), 51000);
        let t0 = Instant::now();

        // 1. Valid beacon discovered and matched to Ethernet subnet.
        let b1 = make_signed_beacon(&peer_kp, peer_user.user_id(), net_hash, 100, 1, "Alice");
        let raw1 = encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(b1.clone())).unwrap();
        let out1 = state.process_raw_datagram(&raw1, src, t0);
        assert!(matches!(
            out1,
            DatagramOutcome::Accepted(Some(ref ev))
            if matches!(
                ev.as_ref(),
                DiscoveryEvent::PeerDiscovered(p)
                if p.display_name == "Alice"
                    && p.nic_name.as_deref() == Some("Ethernet")
                    && p.quic_addr == SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 88)), 47682)
            )
        ));

        // 2. Replayed seq <= last_seq with same boot_id is rejected.
        assert_eq!(
            state.process_raw_datagram(&raw1, src, t0 + Duration::from_secs(1)),
            DatagramOutcome::RejectedReplay
        );

        // 3. Forged signature is rejected before updating table.
        let mut forged = make_signed_beacon(&peer_kp, peer_user.user_id(), net_hash, 100, 2, "Eve");
        forged.signature[0] ^= 0x55;
        let raw_forged = encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(forged)).unwrap();
        assert_eq!(
            state.process_raw_datagram(&raw_forged, src, t0 + Duration::from_secs(2)),
            DatagramOutcome::RejectedInvalidSignature
        );
        assert_eq!(
            state.get_peer(&peer_kp.device_id()).unwrap().display_name,
            "Alice"
        );

        // 4. Different team network_hash is isolated.
        let wrong_net = derive_network_hash("secret-team");
        let b_wrong_net =
            make_signed_beacon(&peer_kp, peer_user.user_id(), wrong_net, 100, 3, "Alice");
        let raw_wrong = encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(b_wrong_net)).unwrap();
        assert_eq!(
            state.process_raw_datagram(&raw_wrong, src, t0 + Duration::from_secs(3)),
            DatagramOutcome::IgnoredNetworkMismatch
        );

        // 5. New boot_id allows seq reset (e.g. peer restarted) and emits update on name change.
        let b_restart =
            make_signed_beacon(&peer_kp, peer_user.user_id(), net_hash, 200, 1, "Alice-New");
        let raw_restart = encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(b_restart)).unwrap();
        let out_restart =
            state.process_raw_datagram(&raw_restart, src, t0 + Duration::from_secs(5));
        assert!(matches!(
            out_restart,
            DatagramOutcome::Accepted(Some(ref ev))
            if matches!(
                ev.as_ref(),
                DiscoveryEvent::PeerUpdated(p) if p.display_name == "Alice-New"
            )
        ));

        // 6. Peer expires after 20s without heartbeat.
        assert!(state.sweep_expired(t0 + Duration::from_secs(24)).is_empty());
        let expired = state.sweep_expired(t0 + Duration::from_secs(26));
        assert_eq!(expired.len(), 1);
        assert!(matches!(
            &expired[0],
            DiscoveryEvent::PeerOffline { device_id, .. } if *device_id == peer_kp.device_id()
        ));
        assert!(state.peers().is_empty());
    }
}
