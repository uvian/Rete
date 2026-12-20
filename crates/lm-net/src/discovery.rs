//! Multi-NIC UDP `DiscoveryBeacon` + TTL=1 `BridgeGossip` broadcaster/listener with
//! first-packet Ed25519 verification, clock-skew-tolerant replay protection, `RouteTable`
//! integration, simulated-subnet support, and network-change / sleep-wake self-healing.
//!
//! Enforces `docs/02-protocol-and-relay-spec.md` Sections 2 & 3A–3B:
//! - Receiver binds `0.0.0.0:<port>` (`SO_REUSEADDR`) and joins `239.255.76.77` on every active
//!   physical IPv4 interface; incoming neighbor subnets are classified by `(ip, netmask)` matching.
//! - Sender creates one UDP socket per active physical IPv4 interface (`<iface_ip>:0`,
//!   `IP_MULTICAST_IF = iface_ip`), transmitting to both multicast and directed subnet broadcast.
//! - Every received `DiscoveryBeacon` and `BridgeGossip` undergoes immediate Ed25519 first-packet
//!   verification (`BLAKE3(dev_pk) == device_id` + signature) before touching neighbor/route state.
//! - Dual-homed bridges (`is_bridge == true && ALLOW_RELAY`) advertise direct neighbors from OTHER
//!   subnets every 10s with strict `TTL = 1` and automatic MTU `<= 1200B` chunking.
//! - Monitors NIC topology changes and system sleep/wake clock jumps to rebind sockets and emit
//!   `0s, 1s, 3s` burst beacons automatically.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lm_crypto::{DeviceKeypair, verify_bridge_gossip, verify_discovery_beacon};
use lm_proto::{
    BridgeGossip, CAP_ALLOW_RELAY, CAP_DEFAULT_DESKTOP, DEFAULT_DISCOVERY_PORT,
    DEFAULT_MULTICAST_ADDR, DeviceId, DeviceType, DiscoveryBeacon, GOSSIP_TTL, HashBytes,
    MAX_UDP_DATAGRAM_BYTES, PROTO_VERSION, PresenceStatus, PublicKeyBytes, RemotePeerSummary,
    UdpDatagram, UserId, decode_udp_datagram, encode_udp_datagram, has_capability,
};
use rand::RngCore;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{debug, info, warn};

use crate::NetError;
use crate::nic::{
    NicFilterConfig, NicSnapshot, PhysicalNic, RawIpv4Interface, enumerate_physical_nics,
    enumerate_physical_nics_with_fallback,
};
use crate::routing::{PeerRoute, Route, RouteEvent, RouteTable};

/// Default steady-state discovery beacon broadcast period (5 seconds).
pub const DEFAULT_BEACON_INTERVAL: Duration = Duration::from_secs(5);

/// Default steady-state TTL=1 `BridgeGossip` broadcast period (10 seconds).
pub const DEFAULT_GOSSIP_INTERVAL: Duration = Duration::from_secs(10);

/// Default peer offline expiration threshold (20 seconds without heartbeat).
pub const DEFAULT_PEER_OFFLINE_TIMEOUT: Duration = Duration::from_secs(20);

/// Default relayed peer expiration threshold when bridge gossip ceases (30 seconds).
pub const DEFAULT_GOSSIP_PEER_TIMEOUT: Duration = Duration::from_secs(30);

/// Default interval for polling NIC topology changes and wall-clock sleep/wake jumps (3 seconds).
pub const DEFAULT_MONITOR_INTERVAL: Duration = Duration::from_secs(3);

/// Default wall-clock / timer jump threshold treated as system sleep/wake (15 seconds).
pub const DEFAULT_SLEEP_JUMP_THRESHOLD: Duration = Duration::from_secs(15);

/// Startup/wake/reconnect burst delays following the initial `t = 0s` packet: `+1s` (t=1s), `+2s` (t=3s).
pub const DEFAULT_BURST_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

/// Parses the default IPv4 multicast address (`239.255.76.77`).
pub fn default_multicast_ipv4() -> Ipv4Addr {
    DEFAULT_MULTICAST_ADDR
        .parse()
        .unwrap_or(Ipv4Addr::new(239, 255, 76, 77))
}

/// Callback returning the current dynamic bridge load (`0..=100`).
pub type BridgeLoadProvider = Arc<dyn Fn() -> u8 + Send + Sync>;

/// Callback returning the best-known RTT in milliseconds to a directly connected neighbor.
pub type PeerRttLookup = Arc<dyn Fn(&DeviceId) -> u16 + Send + Sync>;

/// Reason a self-healing network refresh was triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkHealReason {
    /// Active physical NIC set or IPv4 subnets changed (e.g., Wi-Fi switched or Ethernet plugged in).
    InterfacesChanged,
    /// Wall-clock jump or OS wake notification indicated resume from sleep/hibernation.
    SystemWake,
    /// Caller or user explicitly requested a topology refresh.
    ManualRefresh,
}

/// Simulated L2 subnet attachment for single-host multi-subnet & 3-node (A-B-C) relay testing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedSubnet {
    pub name: String,
    pub network: Ipv4Addr,
    pub netmask: Ipv4Addr,
    /// UDP discovery port dedicated to this simulated L2 subnet (`0` = OS ephemeral port).
    pub discovery_port: u16,
    /// Optional explicit unicast targets belonging exclusively to this simulated subnet.
    pub targets: Vec<SocketAddr>,
}

impl SimulatedSubnet {
    /// Parses a simulated subnet specification such as `"192.168.1.0/24"`, `"10.10.0.0/24"`,
    /// or a symbolic label like `"wired"` / `"wifi"`, assigning a deterministic UDP port offset
    /// from `base_port` so separate `cli-node` processes on the same subnet share one simulated L2.
    pub fn parse(spec: &str, base_port: u16) -> Result<Self, NetError> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err(NetError::InvalidConfig(
                "simulated subnet specification must not be empty",
            ));
        }

        let (network, netmask, canonical) =
            if let Some((ip_part, prefix_part)) = trimmed.split_once('/') {
                let ip: Ipv4Addr = ip_part.parse().map_err(|_| {
                    NetError::InvalidConfig("invalid IPv4 address in simulated subnet")
                })?;
                let prefix_len: u8 = prefix_part.parse().map_err(|_| {
                    NetError::InvalidConfig("invalid CIDR prefix in simulated subnet")
                })?;
                if prefix_len == 0 || prefix_len > 30 {
                    return Err(NetError::InvalidConfig(
                        "simulated subnet CIDR prefix must be in 1..=30",
                    ));
                }
                let mask_bits: u32 = !0u32 << (32 - u32::from(prefix_len));
                let net_bits = u32::from(ip) & mask_bits;
                let network = Ipv4Addr::from(net_bits);
                let netmask = Ipv4Addr::from(mask_bits);
                (network, netmask, format!("{network}/{prefix_len}"))
            } else {
                let digest = blake3::hash(trimmed.as_bytes());
                let b = digest.as_bytes();
                let network = Ipv4Addr::new(10, b[0], b[1], 0);
                let netmask = Ipv4Addr::new(255, 255, 255, 0);
                (network, netmask, trimmed.to_ascii_lowercase())
            };

        let discovery_port = if base_port == 0 {
            0
        } else {
            let h = blake3::hash(canonical.as_bytes());
            let hb = h.as_bytes();
            let offset = (u16::from_le_bytes([hb[0], hb[1]]) % 1000).saturating_add(1);
            let base = if base_port > 64_000 {
                48_000
            } else {
                base_port
            };
            base.saturating_add(offset)
        };

        Ok(Self {
            name: format!("sim:{canonical}"),
            network,
            netmask,
            discovery_port,
            targets: Vec::new(),
        })
    }

    /// Creates a simulated subnet with explicit `(network, netmask)` and UDP port (`0` = ephemeral).
    pub fn with_port(
        name: impl Into<String>,
        network: Ipv4Addr,
        netmask: Ipv4Addr,
        discovery_port: u16,
    ) -> Self {
        Self {
            name: name.into(),
            network,
            netmask,
            discovery_port,
            targets: Vec::new(),
        }
    }

    pub fn with_targets(mut self, targets: Vec<SocketAddr>) -> Self {
        self.targets = targets;
        self
    }

    pub const fn subnet_key(&self) -> (Ipv4Addr, Ipv4Addr) {
        (self.network, self.netmask)
    }

    fn to_physical_nic(&self, bind_ip: Ipv4Addr) -> PhysicalNic {
        let mask_bits = u32::from(self.netmask);
        let net_bits = u32::from(self.network) & mask_bits;
        let broadcast = Ipv4Addr::from(net_bits | !mask_bits);
        PhysicalNic {
            name: self.name.clone(),
            ip: bind_ip,
            netmask: self.netmask,
            network: Ipv4Addr::from(net_bits),
            broadcast,
            prefix_len: mask_bits.count_ones() as u8,
        }
    }
}

/// Dynamic mutable subset of beacon/gossip metadata that can change at runtime
/// (e.g., presence status, status text, display name, profile version, team passphrase,
/// or adopted `UserID` after Stream `0x05` QR pairing).
#[derive(Debug, Clone)]
pub struct DynamicBeaconProfile {
    pub user_id: UserId,
    pub network_hash: HashBytes,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
    pub presence: PresenceStatus,
    pub status_text: String,
    pub profile_version: u64,
    pub capability_flags: u32,
}

impl DynamicBeaconProfile {
    fn from_config(config: &DiscoveryConfig) -> Self {
        Self {
            user_id: config.user_id,
            network_hash: config.network_hash,
            display_name: config.display_name.clone(),
            department: config.department.clone(),
            device_name: config.device_name.clone(),
            presence: config.presence,
            status_text: config.status_text.clone(),
            profile_version: config.profile_version,
            capability_flags: config.capability_flags,
        }
    }
}

/// Configuration for the multi-NIC UDP `DiscoveryBeacon` + `BridgeGossip` engine.
#[derive(Clone)]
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
    pub gossip_interval: Duration,
    pub burst_delays: Vec<Duration>,
    pub peer_offline_timeout: Duration,
    pub gossip_peer_timeout: Duration,
    pub monitor_interval: Duration,
    pub sleep_jump_threshold: Duration,
    /// Optional extra unicast targets (primarily for deterministic loopback/single-subnet tests).
    pub extra_beacon_targets: Vec<SocketAddr>,
    /// Optional static fallback peer addresses (`limes.toml` `static_peers`).
    pub static_peers: Vec<SocketAddr>,
    /// Optional pre-populated NIC snapshot override (useful in unit tests).
    pub override_nic_snapshot: Option<NicSnapshot>,
    /// Optional fallback interfaces injected by platforms where `getifaddrs()` may return empty
    /// or fail (e.g., Android 11+ OEM ROMs via `ConnectivityManager`).
    pub fallback_nics: Vec<RawIpv4Interface>,
    /// Optional simulated L2 subnets for single-host multi-subnet & 3-node (A-B-C) relay testing.
    pub simulated_subnets: Vec<SimulatedSubnet>,
    /// Bind IP used for simulated-subnet sender sockets (defaults to real physical IP or `127.0.0.1`).
    pub simulated_bind_ip: Option<Ipv4Addr>,
    /// Optional dynamic bridge load provider (overrides static `bridge_load` when set).
    pub bridge_load_provider: Option<BridgeLoadProvider>,
    /// Optional RTT lookup for directly connected peers advertised in `BridgeGossip`.
    pub peer_rtt_lookup: Option<PeerRttLookup>,
}

impl std::fmt::Debug for DiscoveryConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoveryConfig")
            .field("discovery_port", &self.discovery_port)
            .field("multicast_addr", &self.multicast_addr)
            .field("quic_port", &self.quic_port)
            .field("display_name", &self.display_name)
            .field("device_name", &self.device_name)
            .field("beacon_interval", &self.beacon_interval)
            .field("gossip_interval", &self.gossip_interval)
            .field("simulated_subnets", &self.simulated_subnets)
            .finish_non_exhaustive()
    }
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
            gossip_interval: DEFAULT_GOSSIP_INTERVAL,
            burst_delays: DEFAULT_BURST_DELAYS.to_vec(),
            peer_offline_timeout: DEFAULT_PEER_OFFLINE_TIMEOUT,
            gossip_peer_timeout: DEFAULT_GOSSIP_PEER_TIMEOUT,
            monitor_interval: DEFAULT_MONITOR_INTERVAL,
            sleep_jump_threshold: DEFAULT_SLEEP_JUMP_THRESHOLD,
            extra_beacon_targets: Vec::new(),
            static_peers: Vec::new(),
            override_nic_snapshot: None,
            fallback_nics: Vec::new(),
            simulated_subnets: Vec::new(),
            simulated_bind_ip: None,
            bridge_load_provider: None,
            peer_rtt_lookup: None,
        }
    }
}

/// Verified direct LAN neighbor tracked by the discovery engine.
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

/// Events emitted by the discovery engine when neighbors, routes, or NIC topology change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryEvent {
    PeerDiscovered(DiscoveredPeer),
    PeerUpdated(DiscoveredPeer),
    PeerOffline {
        device_id: DeviceId,
        user_id: UserId,
        display_name: String,
    },
    /// Unified route table update (covers both direct and TTL=1 relayed peers & bridge failover).
    RouteChanged(RouteEvent),
    /// Active physical NICs changed or system resumed from sleep/hibernation.
    NetworkTopologyChanged {
        nic_snapshot: NicSnapshot,
        reason: NetworkHealReason,
    },
}

/// Outcome of processing a single inbound UDP discovery/gossip datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatagramOutcome {
    Accepted(Option<Box<DiscoveryEvent>>),
    AcceptedGossip(Vec<RouteEvent>),
    IgnoredSelf,
    IgnoredNetworkMismatch,
    RejectedMalformed,
    RejectedInvalidSignature,
    RejectedReplay,
}

/// Retention TTL for anti-replay cache entries after a peer stops broadcasting (prevents 7×24 RAM leaks).
const REPLAY_WINDOW_TTL: Duration = Duration::from_secs(300);
/// Hard cap on tracked anti-replay entries to defend against throwaway-key memory exhaustion floods.
const MAX_REPLAY_ENTRIES: usize = 4096;

#[derive(Debug, Clone)]
struct GossipReplayState {
    boot_id: u64,
    epoch: u64,
    chunk_total: u8,
    received_chunks: HashSet<u8>,
    epoch_peers: HashSet<DeviceId>,
    last_seen: Instant,
}

/// Pure, clock-injectable discovery, `BridgeGossip` (TTL=1), and `RouteTable` state machine.
pub struct DiscoveryState {
    local_device_id: DeviceId,
    network_hash: HashBytes,
    nic_snapshot: NicSnapshot,
    replay_window: HashMap<DeviceId, (u64, u64, Instant)>,
    gossip_replay: HashMap<DeviceId, GossipReplayState>,
    peers: HashMap<DeviceId, DiscoveredPeer>,
    route_table: RouteTable,
    offline_timeout: Duration,
    gossip_peer_timeout: Duration,
}

impl DiscoveryState {
    pub fn new(
        local_device_id: DeviceId,
        network_hash: HashBytes,
        nic_snapshot: NicSnapshot,
        offline_timeout: Duration,
    ) -> Self {
        Self::with_gossip_timeout(
            local_device_id,
            network_hash,
            nic_snapshot,
            offline_timeout,
            DEFAULT_GOSSIP_PEER_TIMEOUT.max(offline_timeout),
        )
    }

    pub fn with_gossip_timeout(
        local_device_id: DeviceId,
        network_hash: HashBytes,
        nic_snapshot: NicSnapshot,
        offline_timeout: Duration,
        gossip_peer_timeout: Duration,
    ) -> Self {
        Self {
            local_device_id,
            network_hash,
            nic_snapshot,
            replay_window: HashMap::new(),
            gossip_replay: HashMap::new(),
            peers: HashMap::new(),
            route_table: RouteTable::new(),
            offline_timeout,
            gossip_peer_timeout,
        }
    }

    pub fn nic_snapshot(&self) -> &NicSnapshot {
        &self.nic_snapshot
    }

    pub fn update_nic_snapshot(&mut self, nic_snapshot: NicSnapshot) {
        self.nic_snapshot = nic_snapshot;
    }

    pub fn update_network_hash(&mut self, network_hash: HashBytes) {
        if self.network_hash != network_hash {
            self.network_hash = network_hash;
            self.peers.clear();
            self.route_table = RouteTable::new();
            self.replay_window.clear();
            self.gossip_replay.clear();
        }
    }

    pub fn peers(&self) -> Vec<DiscoveredPeer> {
        self.peers.values().cloned().collect()
    }

    pub fn get_peer(&self, device_id: &DeviceId) -> Option<DiscoveredPeer> {
        self.peers.get(device_id).cloned()
    }

    pub fn route_table(&self) -> &RouteTable {
        &self.route_table
    }

    pub fn route_table_mut(&mut self) -> &mut RouteTable {
        &mut self.route_table
    }

    pub fn resolve_route(&self, device_id: &DeviceId) -> Option<PeerRoute> {
        self.route_table.resolve(device_id)
    }

    pub fn candidate_routes(&self, device_id: &DeviceId) -> Vec<Route> {
        self.route_table.candidate_routes(device_id)
    }

    pub fn all_routes(&self) -> Vec<PeerRoute> {
        self.route_table.all_routes()
    }

    /// Directly registers or refreshes a verified peer (e.g., from manual IP:port addition),
    /// preserving richer metadata already learned via UDP discovery beacons.
    pub fn upsert_manual_peer(&mut self, mut peer: DiscoveredPeer) -> DiscoveryEvent {
        if let Some(existing) = self.peers.get(&peer.device_id) {
            if !existing.display_name.is_empty()
                && (peer.display_name.is_empty() || peer.display_name == peer.device_name)
            {
                peer.display_name = existing.display_name.clone();
            }
            if peer.department.is_empty() && !existing.department.is_empty() {
                peer.department = existing.department.clone();
            }
            if peer.status_text.is_empty() && !existing.status_text.is_empty() {
                peer.status_text = existing.status_text.clone();
            }
            if peer.nic_name.is_none() {
                peer.nic_name = existing.nic_name.clone();
            }
            if peer.subnet.is_none() {
                peer.subnet = existing.subnet;
            }
            if existing.is_bridge && !peer.is_bridge {
                peer.is_bridge = true;
                peer.bridge_load = existing.bridge_load;
            }
            if existing.profile_version > peer.profile_version {
                peer.profile_version = existing.profile_version;
            }
        }
        let _ = self.route_table.upsert_direct(peer.clone());
        match self.peers.insert(peer.device_id, peer.clone()) {
            None => DiscoveryEvent::PeerDiscovered(peer),
            Some(_) => DiscoveryEvent::PeerUpdated(peer),
        }
    }

    /// Removes a peer and any associated direct/relayed route entries (e.g. if removed/revoked locally).
    pub fn remove_peer(&mut self, device_id: &DeviceId) -> Option<DiscoveryEvent> {
        let direct_peer = self.peers.remove(device_id);
        let route_lost = self.route_table.remove_peer(device_id);
        if let Some(ref peer) = direct_peer
            && peer.is_bridge
        {
            let _ = self.route_table.invalidate_bridge(device_id);
        }
        if let Some(peer) = direct_peer {
            Some(DiscoveryEvent::PeerOffline {
                device_id: peer.device_id,
                user_id: peer.user_id,
                display_name: peer.display_name,
            })
        } else if let Some(RouteEvent::PeerLost {
            device_id,
            user_id,
            display_name,
        }) = route_lost
        {
            Some(DiscoveryEvent::PeerOffline {
                device_id,
                user_id,
                display_name,
            })
        } else {
            None
        }
    }

    /// Decodes, verifies, anti-replay checks, and records a raw UDP discovery/gossip datagram.
    pub fn process_raw_datagram(
        &mut self,
        raw: &[u8],
        src_addr: SocketAddr,
        now: Instant,
    ) -> DatagramOutcome {
        self.process_raw_datagram_on_subnet(raw, src_addr, None, now)
    }

    /// Same as [`process_raw_datagram`], with an optional forced `(nic_name, subnet)` tag used by
    /// simulated-subnet receivers when multiple logical subnets share one host IP.
    pub fn process_raw_datagram_on_subnet(
        &mut self,
        raw: &[u8],
        src_addr: SocketAddr,
        forced_subnet: Option<(String, (Ipv4Addr, Ipv4Addr))>,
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
            UdpDatagram::DiscoveryBeacon(beacon) => {
                self.process_beacon_on_subnet(beacon, src_addr, forced_subnet, now)
            }
            UdpDatagram::BridgeGossip(gossip) => self.process_gossip(gossip, src_addr, now),
        }
    }

    /// Verifies and applies a decoded `DiscoveryBeacon`.
    pub fn process_beacon(
        &mut self,
        beacon: DiscoveryBeacon,
        src_addr: SocketAddr,
        now: Instant,
    ) -> DatagramOutcome {
        self.process_beacon_on_subnet(beacon, src_addr, None, now)
    }

    fn process_beacon_on_subnet(
        &mut self,
        beacon: DiscoveryBeacon,
        src_addr: SocketAddr,
        forced_subnet: Option<(String, (Ipv4Addr, Ipv4Addr))>,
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
        if let Some(&(prev_boot_id, prev_seq, _)) = self.replay_window.get(&beacon.device_id)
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
        if !self.replay_window.contains_key(&beacon.device_id)
            && self.replay_window.len() >= MAX_REPLAY_ENTRIES
        {
            self.prune_replay_caches(now);
            if self.replay_window.len() >= MAX_REPLAY_ENTRIES {
                let evict_id = self
                    .replay_window
                    .iter()
                    .filter(|(id, _)| !self.peers.contains_key(*id))
                    .min_by_key(|(_, (_, _, ts))| *ts)
                    .or_else(|| self.replay_window.iter().min_by_key(|(_, (_, _, ts))| *ts))
                    .map(|(id, _)| *id);
                if let Some(id) = evict_id {
                    self.replay_window.remove(&id);
                }
            }
        }
        self.replay_window
            .insert(beacon.device_id, (beacon.boot_id, beacon.seq, now));

        let (nic_name, subnet) = match forced_subnet {
            Some((name, key)) => (Some(name), Some(key)),
            None => match src_addr.ip() {
                IpAddr::V4(v4) => match self.nic_snapshot.match_peer_nic(v4) {
                    Some(nic) => (Some(nic.name.clone()), Some(nic.subnet_key())),
                    None => (None, None),
                },
                IpAddr::V6(_) => (None, None),
            },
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

        let _ = self.route_table.upsert_direct(peer.clone());
        if peer.is_bridge {
            let _ = self
                .route_table
                .update_bridge_load(&peer.device_id, peer.bridge_load);
        }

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

    /// First-packet verifies, anti-replay checks, and applies a decoded TTL=1 `BridgeGossip` chunk.
    ///
    /// Strictly enforces `TTL = 1`: entries learned here are placed ONLY in `RouteTable` (never in
    /// `self.peers`), so a receiving node can never re-advertise gossiped peers to another subnet.
    pub fn process_gossip(
        &mut self,
        gossip: BridgeGossip,
        src_addr: SocketAddr,
        now: Instant,
    ) -> DatagramOutcome {
        if gossip.bridge_device_id == self.local_device_id {
            return DatagramOutcome::IgnoredSelf;
        }
        if gossip.network_hash != self.network_hash {
            debug!(%src_addr, "dropped BridgeGossip with different network_hash");
            return DatagramOutcome::IgnoredNetworkMismatch;
        }

        // First-packet cryptographic verification: TTL == 1, chunk bounds, BLAKE3(pk) == id
        // for bridge and every peer summary, and Ed25519 signature over "limes-gossip-v1".
        if let Err(err) = verify_bridge_gossip(&gossip) {
            warn!(%src_addr, %err, "rejected BridgeGossip failing first-packet verification");
            return DatagramOutcome::RejectedInvalidSignature;
        }

        let bridge_id = gossip.bridge_device_id;
        let epoch_complete = match self.gossip_replay.get_mut(&bridge_id) {
            Some(prev) if prev.boot_id == gossip.boot_id => {
                if gossip.epoch < prev.epoch {
                    debug!(%src_addr, epoch = gossip.epoch, prev_epoch = prev.epoch, "dropped stale BridgeGossip epoch");
                    return DatagramOutcome::RejectedReplay;
                }
                if gossip.epoch == prev.epoch {
                    if prev.chunk_total != gossip.chunk_total {
                        warn!(%src_addr, "dropped BridgeGossip with inconsistent chunk_total within epoch");
                        return DatagramOutcome::RejectedMalformed;
                    }
                    if !prev.received_chunks.insert(gossip.chunk_index) {
                        debug!(%src_addr, epoch = gossip.epoch, chunk = gossip.chunk_index, "dropped duplicate BridgeGossip chunk");
                        return DatagramOutcome::RejectedReplay;
                    }
                } else {
                    prev.epoch = gossip.epoch;
                    prev.chunk_total = gossip.chunk_total;
                    prev.received_chunks.clear();
                    prev.received_chunks.insert(gossip.chunk_index);
                    prev.epoch_peers.clear();
                }
                for peer in &gossip.peers {
                    if peer.device_id != self.local_device_id {
                        prev.epoch_peers.insert(peer.device_id);
                    }
                }
                prev.last_seen = now;
                prev.received_chunks.len() == usize::from(prev.chunk_total)
            }
            _ => {
                if !self.gossip_replay.contains_key(&bridge_id)
                    && self.gossip_replay.len() >= MAX_REPLAY_ENTRIES
                {
                    self.prune_replay_caches(now);
                    if self.gossip_replay.len() >= MAX_REPLAY_ENTRIES {
                        let evict_id = self
                            .gossip_replay
                            .iter()
                            .min_by_key(|(_, st)| st.last_seen)
                            .map(|(id, _)| *id);
                        if let Some(id) = evict_id {
                            self.gossip_replay.remove(&id);
                        }
                    }
                }
                let mut received_chunks = HashSet::new();
                received_chunks.insert(gossip.chunk_index);
                let mut epoch_peers = HashSet::new();
                for peer in &gossip.peers {
                    if peer.device_id != self.local_device_id {
                        epoch_peers.insert(peer.device_id);
                    }
                }
                let complete = received_chunks.len() == usize::from(gossip.chunk_total);
                self.gossip_replay.insert(
                    bridge_id,
                    GossipReplayState {
                        boot_id: gossip.boot_id,
                        epoch: gossip.epoch,
                        chunk_total: gossip.chunk_total,
                        received_chunks,
                        epoch_peers,
                        last_seen: now,
                    },
                );
                complete
            }
        };

        let bridge_addr = SocketAddr::new(src_addr.ip(), gossip.bridge_quic_port);
        let mut route_events = Vec::new();

        for summary in gossip.peers {
            if summary.device_id == self.local_device_id || summary.device_id == bridge_id {
                continue;
            }
            if let Some(ev) = self.route_table.upsert_relayed(
                bridge_id,
                gossip.bridge_dev_pk,
                bridge_addr,
                gossip.bridge_load,
                summary,
                now,
            ) {
                route_events.push(ev);
            }
        }

        if epoch_complete && let Some(replay) = self.gossip_replay.get(&bridge_id) {
            let withdrawn = self
                .route_table
                .retain_bridge_epoch_peers(&bridge_id, &replay.epoch_peers);
            route_events.extend(withdrawn);
        }

        DatagramOutcome::AcceptedGossip(route_events)
    }

    /// Collects strictly DIRECT online neighbors from OTHER subnets (never echoing back to
    /// `target_subnet` and never re-advertising gossiped peers, enforcing `TTL = 1`).
    pub fn remote_peers_for_subnet(
        &self,
        target_subnet: (Ipv4Addr, Ipv4Addr),
        rtt_lookup: Option<&PeerRttLookup>,
    ) -> Vec<RemotePeerSummary> {
        let mut summaries: Vec<RemotePeerSummary> = self
            .peers
            .values()
            .filter(|peer| match peer.subnet {
                Some(peer_subnet) => peer_subnet != target_subnet,
                None => false,
            })
            .map(|peer| {
                let rtt_ms = rtt_lookup.map(|f| f(&peer.device_id)).unwrap_or(1);
                RemotePeerSummary {
                    user_id: peer.user_id,
                    device_id: peer.device_id,
                    dev_pk: peer.dev_pk,
                    display_name: peer.display_name.clone(),
                    device_name: peer.device_name.clone(),
                    device_type: peer.device_type,
                    presence: peer.presence,
                    rtt_ms,
                }
            })
            .collect();
        // Deterministic ordering simplifies chunking and debugging.
        summaries.sort_by_key(|p| p.device_id);
        summaries
    }

    /// Expires stale direct neighbors and stale relayed routes, triggering immediate bridge
    /// failover whenever a direct bridge peer times out.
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
                if let Some(route_ev) = self.route_table.remove_direct(&id) {
                    events.push(DiscoveryEvent::RouteChanged(route_ev));
                }
                if peer.is_bridge {
                    for route_ev in self.route_table.invalidate_bridge(&id) {
                        events.push(DiscoveryEvent::RouteChanged(route_ev));
                    }
                }
                events.push(DiscoveryEvent::PeerOffline {
                    device_id: peer.device_id,
                    user_id: peer.user_id,
                    display_name: peer.display_name,
                });
            }
        }

        for route_ev in self
            .route_table
            .sweep_expired_relayed(now, self.gossip_peer_timeout)
        {
            events.push(DiscoveryEvent::RouteChanged(route_ev));
        }

        self.prune_replay_caches(now);
        events
    }

    fn prune_replay_caches(&mut self, now: Instant) {
        let beacon_ttl = REPLAY_WINDOW_TTL.max(self.offline_timeout.saturating_mul(6));
        let gossip_ttl = REPLAY_WINDOW_TTL.max(self.gossip_peer_timeout.saturating_mul(6));
        self.replay_window.retain(|id, (_, _, last_seen)| {
            self.peers.contains_key(id) || now.saturating_duration_since(*last_seen) < beacon_ttl
        });
        self.gossip_replay
            .retain(|_, st| now.saturating_duration_since(st.last_seen) < gossip_ttl);
    }

    #[cfg(test)]
    pub(crate) fn replay_cache_lens(&self) -> (usize, usize) {
        (self.replay_window.len(), self.gossip_replay.len())
    }
}

/// Encodes and signs a list of `RemotePeerSummary` entries into one or more TTL=1 `BridgeGossip`
/// UDP datagrams, automatically chunking (`chunk_index / chunk_total`) so EVERY datagram is
/// strictly `<= MAX_UDP_DATAGRAM_BYTES` (1200 bytes).
#[allow(clippy::too_many_arguments)]
pub fn build_signed_gossip_datagrams(
    device_keypair: &DeviceKeypair,
    network_hash: HashBytes,
    boot_id: u64,
    epoch: u64,
    bridge_quic_port: u16,
    bridge_load: u8,
    peers: &[RemotePeerSummary],
) -> Result<Vec<Vec<u8>>, NetError> {
    let timestamp_ms = now_unix_ms();
    let bridge_device_id = device_keypair.device_id();
    let bridge_dev_pk = device_keypair.public_key();

    // Partition peers into MTU-safe chunks (<= MAX_UDP_DATAGRAM_BYTES = 1200B).
    let mut chunks: Vec<Vec<RemotePeerSummary>> = Vec::new();
    if peers.is_empty() {
        chunks.push(Vec::new());
    } else {
        let mut current: Vec<RemotePeerSummary> = Vec::new();
        for peer in peers {
            let mut candidate = current.clone();
            candidate.push(peer.clone());
            let probe = BridgeGossip {
                proto_version: PROTO_VERSION,
                network_hash,
                boot_id,
                epoch,
                chunk_index: 0,
                chunk_total: 1,
                bridge_device_id,
                bridge_dev_pk,
                bridge_quic_port,
                bridge_load,
                ttl: GOSSIP_TTL,
                timestamp_ms,
                peers: candidate,
                signature: [0u8; 64],
            };
            let fits = encode_udp_datagram(&UdpDatagram::BridgeGossip(probe)).is_ok();
            if fits {
                current.push(peer.clone());
            } else if current.is_empty() {
                // Single peer summary itself cannot fit (impossible with valid protocol string caps).
                warn!("skipping oversized RemotePeerSummary that exceeds 1200B UDP MTU alone");
            } else {
                chunks.push(std::mem::take(&mut current));
                current.push(peer.clone());
            }
        }
        if !current.is_empty() {
            chunks.push(current);
        }
    }

    if chunks.len() > usize::from(u8::MAX) {
        chunks.truncate(usize::from(u8::MAX));
    }
    let chunk_total = chunks.len() as u8;
    let mut datagrams = Vec::with_capacity(chunks.len());

    for (idx, chunk_peers) in chunks.into_iter().enumerate() {
        let mut gossip = BridgeGossip {
            proto_version: PROTO_VERSION,
            network_hash,
            boot_id,
            epoch,
            chunk_index: idx as u8,
            chunk_total,
            bridge_device_id,
            bridge_dev_pk,
            bridge_quic_port,
            bridge_load,
            ttl: GOSSIP_TTL,
            timestamp_ms,
            peers: chunk_peers,
            signature: [0u8; 64],
        };
        device_keypair.sign_gossip(&mut gossip)?;
        let encoded = encode_udp_datagram(&UdpDatagram::BridgeGossip(gossip))?;
        datagrams.push(encoded);
    }

    Ok(datagrams)
}

struct NicSenderSocket {
    nic: PhysicalNic,
    socket: UdpSocket,
    /// Dedicated destination discovery port for this sender (per simulated subnet or global).
    dest_port: u16,
    /// Subnet-specific unicast targets (used in simulated-subnet mode).
    subnet_targets: Vec<SocketAddr>,
    /// Whether this sender is operating in simulated-subnet mode (suppresses global extra targets).
    is_simulated: bool,
}

enum HealCommand {
    Refresh(NetworkHealReason),
    ApplySnapshot(NicSnapshot, NetworkHealReason),
}

struct InboundDatagram {
    bytes: Vec<u8>,
    src_addr: SocketAddr,
    forced_subnet: Option<(String, (Ipv4Addr, Ipv4Addr))>,
}

/// Running multi-NIC UDP discovery, TTL=1 `BridgeGossip`, and self-healing monitor service.
pub struct DiscoveryService {
    state: Arc<RwLock<DiscoveryState>>,
    profile: Arc<RwLock<DynamicBeaconProfile>>,
    fallback_nics: Arc<RwLock<Vec<RawIpv4Interface>>>,
    local_addr: SocketAddr,
    simulated_addrs: Vec<(String, (Ipv4Addr, Ipv4Addr), SocketAddr)>,
    events_tx: broadcast::Sender<DiscoveryEvent>,
    burst_tx: mpsc::Sender<()>,
    gossip_tx: mpsc::Sender<()>,
    heal_tx: mpsc::Sender<HealCommand>,
    shutdown_tx: watch::Sender<bool>,
    task_handle: Option<tokio::task::JoinHandle<()>>,
}

impl DiscoveryService {
    /// Starts the multi-NIC UDP `DiscoveryBeacon`, TTL=1 `BridgeGossip`, and self-healing service.
    pub async fn start(
        device_keypair: Arc<DeviceKeypair>,
        config: DiscoveryConfig,
    ) -> Result<Self, NetError> {
        let is_simulated = !config.simulated_subnets.is_empty();
        let fallback_nics = Arc::new(RwLock::new(config.fallback_nics.clone()));
        let nic_snapshot = if is_simulated {
            let bind_ip = config.simulated_bind_ip.unwrap_or_else(default_sim_bind_ip);
            let nics: Vec<PhysicalNic> = config
                .simulated_subnets
                .iter()
                .map(|s| s.to_physical_nic(bind_ip))
                .collect();
            let unique_subnets: HashSet<(Ipv4Addr, Ipv4Addr)> =
                nics.iter().map(PhysicalNic::subnet_key).collect();
            NicSnapshot {
                is_bridge: unique_subnets.len() >= 2,
                nics,
            }
        } else {
            match &config.override_nic_snapshot {
                Some(snap) => snap.clone(),
                None => enumerate_physical_nics_with_fallback(
                    &config.nic_filter,
                    &config.fallback_nics,
                )?,
            }
        };

        let (inbound_tx, mut inbound_rx) = mpsc::channel::<InboundDatagram>(256);
        let mut recv_handles = Vec::new();
        let mut simulated_addrs = Vec::new();
        let mut senders = Vec::new();
        let local_addr: SocketAddr;
        let effective_port: u16;

        if is_simulated {
            let bind_ip = config.simulated_bind_ip.unwrap_or_else(default_sim_bind_ip);
            let mut first_addr = None;
            for (sim, nic) in config
                .simulated_subnets
                .iter()
                .zip(nic_snapshot.nics.iter())
            {
                let sock = bind_discovery_receiver(
                    sim.discovery_port,
                    config.multicast_addr,
                    std::slice::from_ref(nic),
                )?;
                let bound = sock.local_addr()?;
                if first_addr.is_none() {
                    first_addr = Some(bound);
                }
                simulated_addrs.push((sim.name.clone(), sim.subnet_key(), bound));
                recv_handles.push(spawn_recv_forwarder(
                    sock,
                    Some((sim.name.clone(), sim.subnet_key())),
                    inbound_tx.clone(),
                ));

                if let Ok(sender_sock) = bind_nic_sender(bind_ip) {
                    senders.push(NicSenderSocket {
                        nic: nic.clone(),
                        socket: sender_sock,
                        dest_port: bound.port(),
                        subnet_targets: sim.targets.clone(),
                        is_simulated: true,
                    });
                }
            }
            local_addr = first_addr.ok_or(NetError::InvalidConfig(
                "simulated_subnets produced no bound socket",
            ))?;
            effective_port = local_addr.port();
        } else {
            let recv_socket = bind_discovery_receiver(
                config.discovery_port,
                config.multicast_addr,
                &nic_snapshot.nics,
            )?;
            local_addr = recv_socket.local_addr()?;
            effective_port = local_addr.port();
            recv_handles.push(spawn_recv_forwarder(recv_socket, None, inbound_tx.clone()));
            senders = build_nic_senders(&nic_snapshot.nics, effective_port);
        }

        let fallback_sender = if senders.is_empty() && !config.extra_beacon_targets.is_empty() {
            Some(bind_fallback_sender()?)
        } else {
            None
        };

        info!(
            %local_addr,
            physical_nics = nic_snapshot.nics.len(),
            is_bridge = nic_snapshot.is_bridge,
            simulated = is_simulated,
            "started multi-NIC UDP discovery & TTL=1 BridgeGossip service"
        );

        let state = Arc::new(RwLock::new(DiscoveryState::with_gossip_timeout(
            device_keypair.device_id(),
            config.network_hash,
            nic_snapshot.clone(),
            config.peer_offline_timeout,
            config.gossip_peer_timeout,
        )));
        let profile = Arc::new(RwLock::new(DynamicBeaconProfile::from_config(&config)));

        let (events_tx, _) = broadcast::channel(256);
        let (burst_tx, mut burst_rx) = mpsc::channel::<()>(8);
        let (gossip_tx, mut gossip_rx) = mpsc::channel::<()>(8);
        let (heal_tx, mut heal_rx) = mpsc::channel::<HealCommand>(8);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let boot_id = random_boot_id();
        let seq = Arc::new(AtomicU64::new(0));
        let gossip_epoch = Arc::new(AtomicU64::new(0));
        let auto_poll_nics = !is_simulated && config.override_nic_snapshot.is_none();

        let state_bg = Arc::clone(&state);
        let profile_bg = Arc::clone(&profile);
        let fallback_bg = Arc::clone(&fallback_nics);
        let events_bg = events_tx.clone();
        let kp_bg = Arc::clone(&device_keypair);
        let gossip_tx_bg = gossip_tx.clone();

        let task_handle = tokio::spawn(async move {
            let mut current_snapshot = nic_snapshot;
            let mut senders = senders;
            let mut fallback_sender = fallback_sender;
            let mut recv_handles = recv_handles;
            let mut subnet_had_gossip: HashSet<(Ipv4Addr, Ipv4Addr)> = HashSet::new();

            let sweep_period = config
                .peer_offline_timeout
                .checked_div(4)
                .unwrap_or(Duration::from_secs(1))
                .clamp(Duration::from_millis(50), Duration::from_secs(1));
            let mut sweep_interval = tokio::time::interval(sweep_period);
            sweep_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            let gossip_period = config.gossip_interval.max(Duration::from_millis(50));
            let mut gossip_interval = tokio::time::interval(gossip_period);
            gossip_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            let monitor_period = config.monitor_interval.max(Duration::from_millis(50));
            let mut monitor_interval = tokio::time::interval(monitor_period);
            monitor_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_monitor_instant = Instant::now();
            let mut last_monitor_wall = SystemTime::now();

            // Schedule initial startup burst: t=0s immediately, then burst_delays, then steady beacon_interval.
            let mut pending_burst: VecDeque<Duration> =
                config.burst_delays.iter().copied().collect();
            let mut send_now = true;
            let next_send = tokio::time::sleep(Duration::ZERO);
            tokio::pin!(next_send);

            loop {
                if send_now {
                    send_now = false;
                    let next_seq = seq.fetch_add(1, Ordering::Relaxed) + 1;
                    let bridge_load = current_bridge_load(&config);
                    let dyn_profile = profile_bg
                        .read()
                        .map(|g| g.clone())
                        .unwrap_or_else(|_| DynamicBeaconProfile::from_config(&config));
                    match build_signed_beacon(
                        &kp_bg,
                        &config,
                        &dyn_profile,
                        boot_id,
                        next_seq,
                        current_snapshot.is_bridge,
                        bridge_load,
                    ) {
                        Ok(bytes) => {
                            broadcast_datagram_all(
                                &bytes,
                                &senders,
                                fallback_sender.as_ref(),
                                config.multicast_addr,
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
                    Some(heal_cmd) = heal_rx.recv() => {
                        let (new_snap, reason, rebind_sockets) = match heal_cmd {
                            HealCommand::Refresh(reason) => {
                                let snap = if auto_poll_nics {
                                    let fb = read_fallback_nics(&fallback_bg);
                                    enumerate_physical_nics_with_fallback(&config.nic_filter, &fb)
                                        .unwrap_or_else(|_| current_snapshot.clone())
                                } else {
                                    current_snapshot.clone()
                                };
                                (snap, reason, !is_simulated)
                            }
                            HealCommand::ApplySnapshot(snap, reason) => (snap, reason, false),
                        };

                        let mut rebind_ok = true;
                        if rebind_sockets {
                            match bind_discovery_receiver(
                                effective_port,
                                config.multicast_addr,
                                &new_snap.nics,
                            ) {
                                Ok(new_recv) => {
                                    for h in recv_handles.drain(..) {
                                        h.abort();
                                    }
                                    recv_handles.push(spawn_recv_forwarder(
                                        new_recv,
                                        None,
                                        inbound_tx.clone(),
                                    ));
                                    senders = build_nic_senders(&new_snap.nics, effective_port);
                                    if senders.is_empty() && !config.extra_beacon_targets.is_empty() && fallback_sender.is_none() {
                                        fallback_sender = bind_fallback_sender().ok();
                                    }
                                }
                                Err(err) => {
                                    rebind_ok = false;
                                    warn!(%err, "failed to rebind UDP discovery receiver during network heal; keeping existing socket and retrying on next poll");
                                }
                            }
                        }

                        if rebind_ok {
                            current_snapshot = new_snap.clone();
                            if let Ok(mut guard) = state_bg.write() {
                                guard.update_nic_snapshot(new_snap.clone());
                            }
                            let _ = events_bg.send(DiscoveryEvent::NetworkTopologyChanged {
                                nic_snapshot: new_snap,
                                reason,
                            });
                        }
                        // Trigger 0s, 1s, 3s burst + immediate gossip round.
                        pending_burst = config.burst_delays.iter().copied().collect();
                        send_now = true;
                        let _ = gossip_tx_bg.try_send(());
                    }
                    Some(()) = burst_rx.recv() => {
                        pending_burst = config.burst_delays.iter().copied().collect();
                        send_now = true;
                    }
                    () = &mut next_send => {
                        send_now = true;
                    }
                    Some(()) = gossip_rx.recv() => {
                        let dyn_profile = profile_bg
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_else(|_| DynamicBeaconProfile::from_config(&config));
                        send_bridge_gossip_round(
                            &kp_bg,
                            &config,
                            &dyn_profile,
                            &state_bg,
                            &senders,
                            current_snapshot.is_bridge,
                            boot_id,
                            &gossip_epoch,
                            &mut subnet_had_gossip,
                        )
                        .await;
                    }
                    _ = gossip_interval.tick() => {
                        let dyn_profile = profile_bg
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_else(|_| DynamicBeaconProfile::from_config(&config));
                        send_bridge_gossip_round(
                            &kp_bg,
                            &config,
                            &dyn_profile,
                            &state_bg,
                            &senders,
                            current_snapshot.is_bridge,
                            boot_id,
                            &gossip_epoch,
                            &mut subnet_had_gossip,
                        )
                        .await;
                    }
                    _ = monitor_interval.tick() => {
                        let now_inst = Instant::now();
                        let now_wall = SystemTime::now();
                        let mono_elapsed = now_inst.saturating_duration_since(last_monitor_instant);
                        let wall_jump = now_wall
                            .duration_since(last_monitor_wall)
                            .unwrap_or(Duration::ZERO);
                        last_monitor_instant = now_inst;
                        last_monitor_wall = now_wall;

                        let sleep_detected = detect_sleep_wake_jump(
                            mono_elapsed,
                            wall_jump,
                            monitor_period,
                            config.sleep_jump_threshold,
                        );

                        if sleep_detected {
                            info!(?mono_elapsed, ?wall_jump, "detected system sleep/wake jump; self-healing discovery");
                            let fb = read_fallback_nics(&fallback_bg);
                            let _ = heal_tx_try_rebind(
                                &mut recv_handles,
                                &mut senders,
                                &mut fallback_sender,
                                &mut current_snapshot,
                                &state_bg,
                                &events_bg,
                                &config,
                                &fb,
                                effective_port,
                                auto_poll_nics,
                                is_simulated,
                                &inbound_tx,
                                NetworkHealReason::SystemWake,
                            );
                            pending_burst = config.burst_delays.iter().copied().collect();
                            send_now = true;
                            let _ = gossip_tx_bg.try_send(());
                        } else if auto_poll_nics
                            && let Ok(fresh_snap) = enumerate_physical_nics_with_fallback(
                                &config.nic_filter,
                                &read_fallback_nics(&fallback_bg),
                            )
                            && nic_topology_changed(&current_snapshot, &fresh_snap)
                        {
                            info!(
                                old_nics = current_snapshot.nics.len(),
                                new_nics = fresh_snap.nics.len(),
                                new_is_bridge = fresh_snap.is_bridge,
                                "detected physical NIC topology change; self-healing discovery"
                            );
                            let _ = apply_live_nic_refresh(
                                fresh_snap,
                                &mut recv_handles,
                                &mut senders,
                                &mut fallback_sender,
                                &mut current_snapshot,
                                &state_bg,
                                &events_bg,
                                &config,
                                effective_port,
                                &inbound_tx,
                                NetworkHealReason::InterfacesChanged,
                            );
                            pending_burst = config.burst_delays.iter().copied().collect();
                            send_now = true;
                            let _ = gossip_tx_bg.try_send(());
                        }
                    }
                    _ = sweep_interval.tick() => {
                        let expired = match state_bg.write() {
                            Ok(mut guard) => guard.sweep_expired(Instant::now()),
                            Err(_) => Vec::new(),
                        };
                        let mut any_peer_offline = false;
                        for ev in expired {
                            if matches!(ev, DiscoveryEvent::PeerOffline { .. }) {
                                any_peer_offline = true;
                            }
                            let _ = events_bg.send(ev);
                        }
                        if any_peer_offline && current_snapshot.is_bridge {
                            let _ = gossip_tx_bg.try_send(());
                        }
                    }
                    Some(pkt) = inbound_rx.recv() => {
                        let outcome = match state_bg.write() {
                            Ok(mut guard) => guard.process_raw_datagram_on_subnet(
                                &pkt.bytes,
                                pkt.src_addr,
                                pkt.forced_subnet,
                                Instant::now(),
                            ),
                            Err(_) => DatagramOutcome::RejectedMalformed,
                        };
                        match outcome {
                            DatagramOutcome::Accepted(Some(ev)) => {
                                let should_gossip = current_snapshot.is_bridge
                                    && matches!(ev.as_ref(), DiscoveryEvent::PeerDiscovered(_));
                                let _ = events_bg.send(*ev);
                                if should_gossip {
                                    let _ = gossip_tx_bg.try_send(());
                                }
                            }
                            DatagramOutcome::AcceptedGossip(route_events) => {
                                for rev in route_events {
                                    let _ = events_bg.send(DiscoveryEvent::RouteChanged(rev));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            for h in recv_handles {
                h.abort();
            }
        });

        Ok(Self {
            state,
            profile,
            fallback_nics,
            local_addr,
            simulated_addrs,
            events_tx,
            burst_tx,
            gossip_tx,
            heal_tx,
            shutdown_tx,
            task_handle: Some(task_handle),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns `(subnet_name, (network, netmask), bound_udp_addr)` for each simulated subnet.
    pub fn simulated_subnet_addrs(&self) -> &[(String, (Ipv4Addr, Ipv4Addr), SocketAddr)] {
        &self.simulated_addrs
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DiscoveryEvent> {
        self.events_tx.subscribe()
    }

    /// Triggers an immediate `0s, 1s, 3s` burst broadcast (e.g., on wake or manual refresh).
    pub fn trigger_burst(&self) {
        let _ = self.burst_tx.try_send(());
    }

    /// Updates dynamic beacon metadata (presence, status text, display name, profile version,
    /// team `network_hash`, or adopted `UserID`) and immediately triggers a discovery burst.
    pub fn update_profile(&self, update: impl FnOnce(&mut DynamicBeaconProfile)) {
        // Maintain strict lock order (`profile` -> `state`) so concurrent `network_hash` updates
        // can never leave `profile.network_hash` and `state.network_hash` out of sync.
        let mut guard = match self.profile.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let old_hash = guard.network_hash;
        update(&mut guard);
        if guard.network_hash != old_hash {
            let mut st = match self.state.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            st.update_network_hash(guard.network_hash);
        }
        drop(guard);
        self.trigger_burst();
    }

    /// Triggers an immediate TTL=1 `BridgeGossip` round (no-op if not a bridge).
    pub fn trigger_gossip(&self) {
        let _ = self.gossip_tx.try_send(());
    }

    /// Replaces externally injected fallback interfaces (e.g., Android `ConnectivityManager`
    /// Wi-Fi IPv4 hints) and triggers a network heal to rebind sockets & burst beacons if needed.
    pub fn set_fallback_nics(&self, nics: Vec<RawIpv4Interface>) {
        if let Ok(mut guard) = self.fallback_nics.write() {
            *guard = nics;
        }
        self.trigger_network_heal(NetworkHealReason::InterfacesChanged);
    }

    /// Directly registers a verified peer (e.g., after manual IP:port QUIC mTLS handshake).
    pub fn register_manual_peer(&self, peer: DiscoveredPeer) {
        let ev = match self.state.write() {
            Ok(mut guard) => Some(guard.upsert_manual_peer(peer)),
            Err(_) => None,
        };
        if let Some(event) = ev {
            let _ = self.events_tx.send(event);
        }
    }

    /// Removes a peer from the discovery and direct routing tables.
    pub fn remove_peer(&self, device_id: &DeviceId) {
        let mut guard = match self.state.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let _ = guard.remove_peer(device_id);
    }

    /// Notifies the discovery engine of a network interface change or system wake event so it
    /// rebinds multicast/broadcast sockets and emits a `0s, 1s, 3s` burst immediately.
    pub fn trigger_network_heal(&self, reason: NetworkHealReason) {
        let _ = self.heal_tx.try_send(HealCommand::Refresh(reason));
    }

    /// Applies an explicit `NicSnapshot` through the self-healing pipeline (deterministic tests).
    pub fn apply_nic_snapshot_for_heal(&self, snapshot: NicSnapshot, reason: NetworkHealReason) {
        let _ = self
            .heal_tx
            .try_send(HealCommand::ApplySnapshot(snapshot, reason));
    }

    /// Returns a snapshot of currently active verified direct peers.
    pub fn peers(&self) -> Vec<DiscoveredPeer> {
        self.state
            .read()
            .map(|guard| guard.peers())
            .unwrap_or_default()
    }

    /// Looks up a currently active direct peer by `DeviceID`.
    pub fn get_peer(&self, device_id: &DeviceId) -> Option<DiscoveredPeer> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.get_peer(device_id))
    }

    /// Resolves the best current route (Direct-first, else lowest-load/RTT Bridge) for `device_id`.
    pub fn resolve_route(&self, device_id: &DeviceId) -> Option<PeerRoute> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.resolve_route(device_id))
    }

    /// Returns ordered candidate routes (`Direct` first, then bridges sorted by `(load, rtt)`).
    pub fn candidate_routes(&self, device_id: &DeviceId) -> Vec<Route> {
        self.state
            .read()
            .map(|guard| guard.candidate_routes(device_id))
            .unwrap_or_default()
    }

    /// Returns all currently reachable peers (both direct and relayed).
    pub fn all_routes(&self) -> Vec<PeerRoute> {
        self.state
            .read()
            .map(|guard| guard.all_routes())
            .unwrap_or_default()
    }

    /// Returns the known `dev_pk` for `device_id` (direct or relayed).
    pub fn peer_dev_pk(&self, device_id: &DeviceId) -> Option<PublicKeyBytes> {
        self.state
            .read()
            .ok()
            .and_then(|guard| guard.route_table().peer_dev_pk(device_id))
    }

    /// Invalidates a failing bridge across the `RouteTable` to trigger immediate failover.
    pub fn invalidate_bridge(&self, bridge_id: &DeviceId) {
        if let Ok(mut guard) = self.state.write() {
            let events = guard.route_table_mut().invalidate_bridge(bridge_id);
            for ev in events {
                let _ = self.events_tx.send(DiscoveryEvent::RouteChanged(ev));
            }
        }
    }

    /// Invalidates a bridge for a specific target peer (e.g., on `TargetUnreachable`).
    pub fn invalidate_bridge_for_peer(&self, bridge_id: &DeviceId, target_device_id: &DeviceId) {
        if let Ok(mut guard) = self.state.write()
            && let Some(ev) = guard
                .route_table_mut()
                .invalidate_bridge_for_peer(bridge_id, target_device_id)
        {
            let _ = self.events_tx.send(DiscoveryEvent::RouteChanged(ev));
        }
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

    /// Signals the discovery background task to stop immediately (non-consuming).
    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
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

#[allow(clippy::too_many_arguments)]
async fn send_bridge_gossip_round(
    device_keypair: &DeviceKeypair,
    config: &DiscoveryConfig,
    dyn_profile: &DynamicBeaconProfile,
    state: &Arc<RwLock<DiscoveryState>>,
    senders: &[NicSenderSocket],
    is_bridge: bool,
    boot_id: u64,
    gossip_epoch: &AtomicU64,
    subnet_had_gossip: &mut HashSet<(Ipv4Addr, Ipv4Addr)>,
) {
    if !is_bridge || !has_capability(dyn_profile.capability_flags, CAP_ALLOW_RELAY) {
        return;
    }

    let bridge_load = current_bridge_load(config);
    let mut seen_subnets: HashSet<(Ipv4Addr, Ipv4Addr)> = HashSet::new();

    for sender in senders {
        let subnet_key = sender.nic.subnet_key();
        // Avoid sending duplicate epochs on two NICs attached to the same subnet.
        if !seen_subnets.insert(subnet_key) {
            continue;
        }

        let remote_peers = match state.read() {
            Ok(guard) => guard.remote_peers_for_subnet(subnet_key, config.peer_rtt_lookup.as_ref()),
            Err(_) => Vec::new(),
        };

        if remote_peers.is_empty() && !subnet_had_gossip.contains(&subnet_key) {
            continue;
        }
        if remote_peers.is_empty() {
            subnet_had_gossip.remove(&subnet_key);
        } else {
            subnet_had_gossip.insert(subnet_key);
        }

        let epoch = gossip_epoch.fetch_add(1, Ordering::Relaxed) + 1;
        match build_signed_gossip_datagrams(
            device_keypair,
            dyn_profile.network_hash,
            boot_id,
            epoch,
            config.quic_port,
            bridge_load,
            &remote_peers,
        ) {
            Ok(datagrams) => {
                for bytes in &datagrams {
                    send_datagram_on_sender(
                        bytes,
                        sender,
                        config.multicast_addr,
                        &config.extra_beacon_targets,
                    )
                    .await;
                }
            }
            Err(err) => {
                warn!(%err, nic = %sender.nic.name, "failed to encode/sign outbound BridgeGossip");
            }
        }
    }
}

/// Pure helper detecting sleep/hibernation resume from monotonic overrun or wall-clock jump.
pub fn detect_sleep_wake_jump(
    monotonic_elapsed: Duration,
    wall_clock_elapsed: Duration,
    expected_interval: Duration,
    jump_threshold: Duration,
) -> bool {
    let mono_overrun = monotonic_elapsed.saturating_sub(expected_interval);
    let wall_drift = wall_clock_elapsed.saturating_sub(monotonic_elapsed);
    mono_overrun >= jump_threshold || wall_drift >= jump_threshold
}

/// Compares two `NicSnapshot`s to determine whether active interfaces or IPv4 subnets changed.
pub fn nic_topology_changed(old: &NicSnapshot, new: &NicSnapshot) -> bool {
    if old.is_bridge != new.is_bridge || old.nics.len() != new.nics.len() {
        return true;
    }
    let mut a: Vec<(&str, Ipv4Addr, Ipv4Addr)> = old
        .nics
        .iter()
        .map(|n| (n.name.as_str(), n.ip, n.netmask))
        .collect();
    let mut b: Vec<(&str, Ipv4Addr, Ipv4Addr)> = new
        .nics
        .iter()
        .map(|n| (n.name.as_str(), n.ip, n.netmask))
        .collect();
    a.sort();
    b.sort();
    a != b
}

fn read_fallback_nics(fallback_nics: &Arc<RwLock<Vec<RawIpv4Interface>>>) -> Vec<RawIpv4Interface> {
    fallback_nics
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn heal_tx_try_rebind(
    recv_handles: &mut Vec<tokio::task::JoinHandle<()>>,
    senders: &mut Vec<NicSenderSocket>,
    fallback_sender: &mut Option<UdpSocket>,
    current_snapshot: &mut NicSnapshot,
    state_bg: &Arc<RwLock<DiscoveryState>>,
    events_bg: &broadcast::Sender<DiscoveryEvent>,
    config: &DiscoveryConfig,
    fallback_nics: &[RawIpv4Interface],
    effective_port: u16,
    auto_poll_nics: bool,
    is_simulated: bool,
    inbound_tx: &mpsc::Sender<InboundDatagram>,
    reason: NetworkHealReason,
) -> Result<(), NetError> {
    let fresh_snap = if auto_poll_nics {
        enumerate_physical_nics_with_fallback(&config.nic_filter, fallback_nics)
            .unwrap_or_else(|_| current_snapshot.clone())
    } else {
        current_snapshot.clone()
    };
    if is_simulated {
        *current_snapshot = fresh_snap.clone();
        let _ = events_bg.send(DiscoveryEvent::NetworkTopologyChanged {
            nic_snapshot: fresh_snap,
            reason,
        });
        return Ok(());
    }
    apply_live_nic_refresh(
        fresh_snap,
        recv_handles,
        senders,
        fallback_sender,
        current_snapshot,
        state_bg,
        events_bg,
        config,
        effective_port,
        inbound_tx,
        reason,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_live_nic_refresh(
    fresh_snap: NicSnapshot,
    recv_handles: &mut Vec<tokio::task::JoinHandle<()>>,
    senders: &mut Vec<NicSenderSocket>,
    fallback_sender: &mut Option<UdpSocket>,
    current_snapshot: &mut NicSnapshot,
    state_bg: &Arc<RwLock<DiscoveryState>>,
    events_bg: &broadcast::Sender<DiscoveryEvent>,
    config: &DiscoveryConfig,
    effective_port: u16,
    inbound_tx: &mpsc::Sender<InboundDatagram>,
    reason: NetworkHealReason,
) -> Result<(), NetError> {
    match bind_discovery_receiver(effective_port, config.multicast_addr, &fresh_snap.nics) {
        Ok(new_recv) => {
            for h in recv_handles.drain(..) {
                h.abort();
            }
            recv_handles.push(spawn_recv_forwarder(new_recv, None, inbound_tx.clone()));
            *senders = build_nic_senders(&fresh_snap.nics, effective_port);
            if senders.is_empty()
                && !config.extra_beacon_targets.is_empty()
                && fallback_sender.is_none()
            {
                *fallback_sender = bind_fallback_sender().ok();
            }
            *current_snapshot = fresh_snap.clone();
            if let Ok(mut guard) = state_bg.write() {
                guard.update_nic_snapshot(fresh_snap.clone());
            }
            let _ = events_bg.send(DiscoveryEvent::NetworkTopologyChanged {
                nic_snapshot: fresh_snap,
                reason,
            });
            Ok(())
        }
        Err(err) => {
            // Keep `current_snapshot` unchanged so the monitor loop retries rebinding on the next tick.
            warn!(%err, "failed to rebind UDP discovery receiver during live NIC refresh; will retry");
            Err(err)
        }
    }
}

fn spawn_recv_forwarder(
    socket: UdpSocket,
    forced_subnet: Option<(String, (Ipv4Addr, Ipv4Addr))>,
    tx: mpsc::Sender<InboundDatagram>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; MAX_UDP_DATAGRAM_BYTES + 256];
        loop {
            match socket.recv_from(&mut buf).await {
                Ok((len, src_addr)) => {
                    if tx
                        .send(InboundDatagram {
                            bytes: buf[..len].to_vec(),
                            src_addr,
                            forced_subnet: forced_subnet.clone(),
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(err) => {
                    // On Windows, UDP sockets can transiently surface WSAECONNRESET (10054).
                    let is_transient = matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) || err.raw_os_error() == Some(10054);
                    debug!(%err, "UDP discovery recv_from error (continuing)");
                    if !is_transient {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
            }
        }
    })
}

fn current_bridge_load(config: &DiscoveryConfig) -> u8 {
    match &config.bridge_load_provider {
        Some(f) => f().min(100),
        None => config.bridge_load.min(100),
    }
}

fn default_sim_bind_ip() -> Ipv4Addr {
    enumerate_physical_nics(&NicFilterConfig::default())
        .ok()
        .and_then(|snap| snap.nics.first().map(|n| n.ip))
        .unwrap_or(Ipv4Addr::LOCALHOST)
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
    let mut joined_ips = HashSet::new();
    for nic in nics {
        if !joined_ips.insert(nic.ip) {
            continue;
        }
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

fn build_nic_senders(nics: &[PhysicalNic], dest_port: u16) -> Vec<NicSenderSocket> {
    let mut out = Vec::new();
    for nic in nics {
        match bind_nic_sender(nic.ip) {
            Ok(socket) => out.push(NicSenderSocket {
                nic: nic.clone(),
                socket,
                dest_port,
                subnet_targets: Vec::new(),
                is_simulated: false,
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

async fn send_datagram_on_sender(
    bytes: &[u8],
    sender: &NicSenderSocket,
    multicast_addr: Ipv4Addr,
    global_extra_targets: &[SocketAddr],
) {
    let mcast_target = SocketAddr::V4(SocketAddrV4::new(multicast_addr, sender.dest_port));
    if (!sender.is_simulated || sender.subnet_targets.is_empty())
        && let Err(err) = sender.socket.send_to(bytes, mcast_target).await
    {
        debug!(nic = %sender.nic.name, %mcast_target, %err, "multicast discovery send error");
    }

    if !sender.is_simulated && !sender.nic.ip.is_loopback() && sender.nic.prefix_len < 31 {
        let bcast_target =
            SocketAddr::V4(SocketAddrV4::new(sender.nic.broadcast, sender.dest_port));
        if let Err(err) = sender.socket.send_to(bytes, bcast_target).await {
            debug!(nic = %sender.nic.name, %bcast_target, %err, "subnet broadcast send error");
        }
    }

    for &target in &sender.subnet_targets {
        if let Err(err) = sender.socket.send_to(bytes, target).await {
            debug!(nic = %sender.nic.name, %target, %err, "simulated subnet target send error");
        }
    }

    if !sender.is_simulated {
        for &target in global_extra_targets {
            if let Err(err) = sender.socket.send_to(bytes, target).await {
                debug!(nic = %sender.nic.name, %target, %err, "extra beacon target send error");
            }
        }
    }
}

async fn broadcast_datagram_all(
    bytes: &[u8],
    senders: &[NicSenderSocket],
    fallback_sender: Option<&UdpSocket>,
    multicast_addr: Ipv4Addr,
    global_extra_targets: &[SocketAddr],
) {
    for sender in senders {
        send_datagram_on_sender(bytes, sender, multicast_addr, global_extra_targets).await;
    }

    if senders.is_empty()
        && let Some(sock) = fallback_sender
    {
        for &target in global_extra_targets {
            if let Err(err) = sock.send_to(bytes, target).await {
                debug!(%target, %err, "fallback beacon send error");
            }
        }
    }
}

fn build_signed_beacon(
    device_keypair: &DeviceKeypair,
    config: &DiscoveryConfig,
    dyn_profile: &DynamicBeaconProfile,
    boot_id: u64,
    seq: u64,
    is_bridge: bool,
    bridge_load: u8,
) -> Result<Vec<u8>, NetError> {
    let mut beacon = DiscoveryBeacon {
        proto_version: PROTO_VERSION,
        app_version: config.app_version.clone(),
        network_hash: dyn_profile.network_hash,
        boot_id,
        seq,
        user_id: dyn_profile.user_id,
        device_id: device_keypair.device_id(),
        dev_pk: device_keypair.public_key(),
        display_name: dyn_profile.display_name.clone(),
        department: dyn_profile.department.clone(),
        device_name: dyn_profile.device_name.clone(),
        device_type: config.device_type,
        presence: dyn_profile.presence,
        status_text: dyn_profile.status_text.clone(),
        profile_version: dyn_profile.profile_version,
        quic_port: config.quic_port,
        is_bridge,
        bridge_load,
        capability_flags: dyn_profile.capability_flags,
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

        // 6. Peer expires after 20s without heartbeat (emits RouteChanged(PeerLost) + PeerOffline).
        assert!(state.sweep_expired(t0 + Duration::from_secs(24)).is_empty());
        let expired = state.sweep_expired(t0 + Duration::from_secs(26));
        assert!(expired.iter().any(|ev| matches!(
            ev,
            DiscoveryEvent::PeerOffline { device_id, .. } if *device_id == peer_kp.device_id()
        )));
        assert!(state.peers().is_empty());
        assert!(state.all_routes().is_empty());
    }

    #[test]
    fn bridge_gossip_chunks_under_1200b_verifies_signatures_and_enforces_ttl_1() {
        let local_kp = DeviceKeypair::generate();
        let bridge_kp = DeviceKeypair::generate();
        let net_hash = derive_network_hash("office-net");

        // Build 25 remote peers -> must automatically split into multiple <= 1200B UDP datagrams.
        let mut remote_peers = Vec::new();
        for i in 0..25u8 {
            let ukp = UserKeypair::generate();
            let dkp = DeviceKeypair::generate();
            remote_peers.push(RemotePeerSummary {
                user_id: ukp.user_id(),
                device_id: dkp.device_id(),
                dev_pk: dkp.public_key(),
                display_name: format!("Colleague-{i:02}-Architect"),
                device_name: format!("Workstation-{i:02}"),
                device_type: DeviceType::Desktop,
                presence: PresenceStatus::Online,
                rtt_ms: 2 + u16::from(i),
            });
        }

        let datagrams =
            build_signed_gossip_datagrams(&bridge_kp, net_hash, 777, 1, 47682, 12, &remote_peers)
                .expect("build chunked gossip");

        assert!(
            datagrams.len() >= 3,
            "25 peers must split across multiple <=1200B chunks, got {}",
            datagrams.len()
        );
        for (idx, dg) in datagrams.iter().enumerate() {
            assert!(
                dg.len() <= MAX_UDP_DATAGRAM_BYTES,
                "chunk {idx} exceeded 1200B MTU: {} bytes",
                dg.len()
            );
        }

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
        let bridge_src = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), 47681);
        let t0 = Instant::now();

        for dg in &datagrams {
            let outcome = state.process_raw_datagram(dg, bridge_src, t0);
            assert!(
                matches!(outcome, DatagramOutcome::AcceptedGossip(ref evs) if !evs.is_empty()),
                "expected AcceptedGossip, got {outcome:?}"
            );
        }

        // All 25 remote peers must be reachable via Route::Relayed through bridge_kp.
        assert_eq!(state.all_routes().len(), 25);
        for p in &remote_peers {
            let route = state.resolve_route(&p.device_id).expect("relayed route");
            assert!(matches!(
                route.route,
                Route::Relayed { bridge_id, bridge_load, .. }
                if bridge_id == bridge_kp.device_id() && bridge_load == 12
            ));
        }

        // Strict TTL=1: gossiped peers must NEVER enter `self.peers` or be re-advertised.
        assert!(state.peers().is_empty());
        assert!(
            state
                .remote_peers_for_subnet(
                    (Ipv4Addr::new(10, 10, 0, 0), Ipv4Addr::new(255, 255, 255, 0)),
                    None
                )
                .is_empty()
        );

        // Replaying chunk 0 of the same epoch is rejected.
        assert_eq!(
            state.process_raw_datagram(&datagrams[0], bridge_src, t0 + Duration::from_secs(1)),
            DatagramOutcome::RejectedReplay
        );

        // Forging a signature bit is rejected immediately at first-packet verification.
        let mut tampered = datagrams[0].clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert_eq!(
            state.process_raw_datagram(&tampered, bridge_src, t0 + Duration::from_secs(2)),
            DatagramOutcome::RejectedInvalidSignature
        );
    }

    #[test]
    fn sleep_wake_detector_identifies_jumps_and_ignores_normal_ticks() {
        assert!(!detect_sleep_wake_jump(
            Duration::from_secs(3),
            Duration::from_secs(3),
            Duration::from_secs(3),
            Duration::from_secs(15),
        ));
        assert!(detect_sleep_wake_jump(
            Duration::from_secs(25),
            Duration::from_secs(25),
            Duration::from_secs(3),
            Duration::from_secs(15),
        ));
        assert!(detect_sleep_wake_jump(
            Duration::from_secs(3),
            Duration::from_secs(30),
            Duration::from_secs(3),
            Duration::from_secs(15),
        ));
    }

    #[test]
    fn sweep_expired_prunes_replay_and_gossip_caches_after_ttl() {
        let local_kp = DeviceKeypair::generate();
        let peer_kp = DeviceKeypair::generate();
        let bridge_kp = DeviceKeypair::generate();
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
        let t0 = Instant::now();
        let src = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 47681);
        let beacon = make_signed_beacon(&peer_kp, [2u8; 32], net_hash, 1, 1, "Peer");
        let raw_beacon = encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(beacon)).unwrap();
        assert!(matches!(
            state.process_raw_datagram(&raw_beacon, src, t0),
            DatagramOutcome::Accepted(_)
        ));

        let mut gossip = BridgeGossip {
            proto_version: PROTO_VERSION,
            network_hash: net_hash,
            bridge_device_id: bridge_kp.device_id(),
            bridge_dev_pk: bridge_kp.public_key(),
            bridge_quic_port: 47682,
            bridge_load: 5,
            ttl: 1,
            boot_id: 9,
            epoch: 1,
            chunk_index: 0,
            chunk_total: 1,
            peers: Vec::new(),
            timestamp_ms: 1_700_000_000_000,
            signature: [0u8; 64],
        };
        bridge_kp.sign_gossip(&mut gossip).unwrap();
        let raw_gossip = encode_udp_datagram(&UdpDatagram::BridgeGossip(gossip)).unwrap();
        assert!(matches!(
            state.process_raw_datagram(&raw_gossip, src, t0),
            DatagramOutcome::AcceptedGossip(_)
        ));

        assert_eq!(state.replay_cache_lens(), (1, 1));
        state.sweep_expired(t0 + REPLAY_WINDOW_TTL + Duration::from_secs(1));
        assert_eq!(state.replay_cache_lens(), (0, 0));
    }

    #[test]
    fn upsert_manual_peer_preserves_existing_richer_discovery_metadata() {
        let local_kp = DeviceKeypair::generate();
        let bridge_kp = DeviceKeypair::generate();
        let user_kp = UserKeypair::generate();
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
        let t0 = Instant::now();
        let mut beacon = make_signed_beacon(&bridge_kp, user_kp.user_id(), net_hash, 1, 1, "王工");
        beacon.is_bridge = true;
        beacon.bridge_load = 23;
        beacon.department = "结构所".to_string();
        beacon.status_text = "出图中".to_string();
        bridge_kp.sign_beacon(&mut beacon).unwrap();
        let raw = encode_udp_datagram(&UdpDatagram::DiscoveryBeacon(beacon)).unwrap();
        let src = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), 47681);
        assert!(matches!(
            state.process_raw_datagram(&raw, src, t0),
            DatagramOutcome::Accepted(_)
        ));

        let manual = DiscoveredPeer {
            user_id: user_kp.user_id(),
            device_id: bridge_kp.device_id(),
            dev_pk: bridge_kp.public_key(),
            display_name: "Workstation".to_string(),
            department: String::new(),
            device_name: "Workstation".to_string(),
            device_type: DeviceType::Desktop,
            presence: PresenceStatus::Online,
            status_text: String::new(),
            profile_version: 1,
            app_version: "0.1.0".to_string(),
            quic_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), 47682),
            nic_name: None,
            subnet: None,
            is_bridge: false,
            bridge_load: 0,
            capability_flags: CAP_DEFAULT_DESKTOP,
            last_seen: t0 + Duration::from_secs(1),
        };
        let _ = state.upsert_manual_peer(manual);

        let kept = state.get_peer(&bridge_kp.device_id()).expect("peer exists");
        assert_eq!(kept.display_name, "王工");
        assert_eq!(kept.department, "结构所");
        assert_eq!(kept.status_text, "出图中");
        assert_eq!(kept.nic_name.as_deref(), Some("Ethernet"));
        assert!(kept.subnet.is_some());
        assert!(kept.is_bridge);
        assert_eq!(kept.bridge_load, 23);
    }
}
