//! High-level networking node (`DirectNetNode`) combining multi-NIC UDP discovery, TTL=1
//! `BridgeGossip`, smart `RouteTable` selection & bridge failover, QUIC mTLS transport,
//! Stream `0x01` (Control/Chat), Stream `0x02` (Resumable File), Stream `0x03` zero-disk E2EE
//! relay, and network-change / sleep-wake self-healing.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use lm_crypto::DeviceKeypair;
use lm_proto::{
    CAP_ALLOW_RELAY, ChatMessage, ControlFrame, DEFAULT_QUIC_PORT, DeliveryAck, DeviceCert,
    DeviceId, EphemeralFrame, HashBytes, PairingRequest, PairingResponse, PublicKeyBytes, RelayAck,
    RelayHeader, RelayRejectReason, StreamTag, UserId, has_capability,
};
use quinn::Connection;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Mutex, broadcast, watch};
use tracing::{debug, info, warn};

use crate::NetError;
use crate::discovery::{
    DiscoveredPeer, DiscoveryConfig, DiscoveryEvent, DiscoveryService, DynamicBeaconProfile,
    NetworkHealReason, now_unix_ms,
};
use crate::framing::{read_frame, read_stream_tag, write_frame, write_stream_tag};
use crate::nic::{NicSnapshot, RawIpv4Interface};
use crate::quic::QuicTransport;
use crate::relay::{
    MAX_RELAY_HANDSHAKE_FRAME_BYTES, QuicBiStream, RelayConfig, RelayRuntime, RelayStats,
    accept_e2ee_responder, open_relayed_e2ee_stream, pipe_zero_disk_streams,
};
use crate::routing::{PeerRoute, Route};
use crate::stream_control::{
    AllowAllPolicy, ControlHandshakeInfo, ControlStreamHandler, HandshakePolicy,
    LocalControlProfile, accept_control_stream, open_control_stream, open_control_stream_on,
};
use crate::stream_ephemeral::{EphemeralStreamHandler, accept_ephemeral_stream, send_ephemeral_on};
use crate::stream_file::{
    FileReceiveConfig, FileReceiveResult, FileSendResult, SendFileRequest, TransferProgress,
    TransferStopToken, accept_file_transfer_for_peer, send_file_on_with_stop, send_file_with_stop,
};
use crate::stream_pairing::{PairingHandler, accept_pairing_stream, run_pairing_stream_on};
use crate::tls::{DeviceTlsIdentity, PeerCertIdentity, peer_identity_from_connection};

#[derive(Default)]
struct PooledConnMap {
    conns: HashMap<DeviceId, Connection>,
    generation: u64,
}

type ConnPool = Arc<Mutex<PooledConnMap>>;
type RttCache = Arc<RwLock<HashMap<DeviceId, u16>>>;

/// Bounded timeout for Stream `0x03` relay header, target dial, and E2EE handshake steps so
/// stalled peers can never pin `RelayStreamPermit` slots or spawn unbounded hung tasks.
const RELAY_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Bounded timeout for manual IP:port peer probes so unreachable LAN addresses fail promptly.
const MANUAL_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Configuration for spinning up a [`DirectNetNode`].
pub struct NetNodeConfig {
    pub bind_ip: Ipv4Addr,
    pub quic_port: u16,
    pub quic_auto_increment: bool,
    pub discovery: DiscoveryConfig,
    pub local_profile: LocalControlProfile,
    pub file_receive: FileReceiveConfig,
    pub handshake_policy: Arc<dyn HandshakePolicy>,
    pub control_handler: Option<Arc<dyn ControlStreamHandler>>,
    pub ephemeral_handler: Option<Arc<dyn EphemeralStreamHandler>>,
    pub pairing_handler: Option<Arc<dyn PairingHandler>>,
    pub relay: RelayConfig,
}

impl NetNodeConfig {
    pub fn new(
        discovery: DiscoveryConfig,
        local_profile: LocalControlProfile,
        file_receive: FileReceiveConfig,
    ) -> Self {
        Self {
            bind_ip: Ipv4Addr::UNSPECIFIED,
            quic_port: DEFAULT_QUIC_PORT,
            quic_auto_increment: true,
            discovery,
            local_profile,
            file_receive,
            handshake_policy: Arc::new(AllowAllPolicy),
            control_handler: None,
            ephemeral_handler: None,
            pairing_handler: None,
            relay: RelayConfig::default(),
        }
    }
}

/// High-level events surfaced by [`DirectNetNode`] to `cli-node` and `lm-core`.
#[derive(Debug, Clone)]
pub enum NetEvent {
    Discovery(DiscoveryEvent),
    ChatReceived {
        peer_user_id: UserId,
        peer_device_id: DeviceId,
        message: ChatMessage,
    },
    ControlFrameReceived {
        peer_user_id: UserId,
        peer_device_id: DeviceId,
        frame: ControlFrame,
    },
    FileProgress(TransferProgress),
    FileReceived {
        peer_device_id: DeviceId,
        result: FileReceiveResult,
    },
    FileFailed {
        peer_device_id: DeviceId,
        reason: String,
    },
}

/// Running Limes networking node (Discovery + TTL=1 BridgeGossip + Smart Routing + QUIC mTLS
/// + Streams `0x01`, `0x02`, `0x03` Zero-Disk E2EE Relay, `0x04` Ephemeral, and `0x05` Pairing).
pub struct DirectNetNode {
    device_keypair: Arc<DeviceKeypair>,
    discovery: Arc<DiscoveryService>,
    quic: QuicTransport,
    relay_runtime: Arc<RelayRuntime>,
    conn_pool: ConnPool,
    rtt_cache: RttCache,
    local_profile: Arc<RwLock<LocalControlProfile>>,
    file_receive: Arc<RwLock<FileReceiveConfig>>,
    local_user_id: Arc<RwLock<UserId>>,
    local_device_id: DeviceId,
    events_tx: broadcast::Sender<NetEvent>,
    shutdown_tx: watch::Sender<bool>,
    accept_task: Option<tokio::task::JoinHandle<()>>,
    discovery_bridge_task: Option<tokio::task::JoinHandle<()>>,
}

/// Convenience alias for callers referencing the full Session 4 networking node.
pub type NetNode = DirectNetNode;

impl DirectNetNode {
    /// Starts the QUIC mTLS endpoint, multi-NIC UDP discovery & TTL=1 `BridgeGossip` service,
    /// and Stream `0x01`/`0x02`/`0x03` dispatcher.
    pub async fn start(
        device_keypair: Arc<DeviceKeypair>,
        mut config: NetNodeConfig,
    ) -> Result<Self, NetError> {
        let tls_identity = Arc::new(DeviceTlsIdentity::from_keypair(&device_keypair)?);
        let quic = QuicTransport::bind(
            tls_identity,
            config.bind_ip,
            config.quic_port,
            config.quic_auto_increment,
        )?;
        let bound_quic_port = quic.local_addr().port();

        // Advertise the exact bound QUIC port (including any auto-incremented fallback port).
        config.discovery.quic_port = bound_quic_port;
        if !config.relay.enabled {
            config.discovery.capability_flags &= !CAP_ALLOW_RELAY;
            config.local_profile.capability_flags &= !CAP_ALLOW_RELAY;
        }

        let local_user_id = Arc::new(RwLock::new(config.discovery.user_id));
        let local_device_id = device_keypair.device_id();
        let relay_runtime = Arc::new(RelayRuntime::new(config.relay.clone()));
        let conn_pool: ConnPool = Arc::new(Mutex::new(PooledConnMap::default()));
        let rtt_cache: RttCache = Arc::new(RwLock::new(HashMap::new()));

        if config.discovery.bridge_load_provider.is_none() {
            let rt_for_load = Arc::clone(&relay_runtime);
            config.discovery.bridge_load_provider =
                Some(Arc::new(move || rt_for_load.bridge_load()));
        }
        if config.discovery.peer_rtt_lookup.is_none() {
            let rtt_for_lookup = Arc::clone(&rtt_cache);
            config.discovery.peer_rtt_lookup = Some(Arc::new(move |did: &DeviceId| {
                rtt_for_lookup
                    .read()
                    .ok()
                    .and_then(|map| map.get(did).copied())
                    .unwrap_or(1)
            }));
        }

        let discovery =
            Arc::new(DiscoveryService::start(Arc::clone(&device_keypair), config.discovery).await?);
        let local_profile = Arc::new(RwLock::new(config.local_profile));
        let file_receive = Arc::new(RwLock::new(config.file_receive));
        let handshake_policy = config.handshake_policy;
        let control_handler = config.control_handler;
        let ephemeral_handler = config.ephemeral_handler;
        let pairing_handler = config.pairing_handler;

        let (events_tx, _) = broadcast::channel(256);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        // Forward discovery events onto the unified NetEvent stream and prune stale QUIC
        // connections whenever the NIC topology changes or the host wakes from sleep.
        let mut disc_rx = discovery.subscribe();
        let events_for_disc = events_tx.clone();
        let pool_for_disc = Arc::clone(&conn_pool);
        let mut shutdown_disc = shutdown_tx.subscribe();
        let discovery_bridge_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown_disc.changed() => {
                        if *shutdown_disc.borrow() {
                            break;
                        }
                    }
                    res = disc_rx.recv() => {
                        match res {
                            Ok(ev) => {
                                if matches!(
                                    ev,
                                    DiscoveryEvent::NetworkTopologyChanged {
                                        reason: NetworkHealReason::InterfacesChanged | NetworkHealReason::SystemWake,
                                        ..
                                    }
                                ) {
                                    prune_stale_connections(&pool_for_disc).await;
                                }
                                let _ = events_for_disc.send(NetEvent::Discovery(ev));
                            }
                            Err(broadcast::error::RecvError::Lagged(n)) => {
                                debug!(skipped = n, "discovery event bridge lagged");
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });

        // Incoming QUIC connection accept & Stream 0x01 / 0x02 / 0x03 / 0x04 / 0x05 dispatch loop.
        let quic_accept = quic.clone();
        let kp_accept = Arc::clone(&device_keypair);
        let uid_accept = Arc::clone(&local_user_id);
        let discovery_accept = Arc::clone(&discovery);
        let relay_accept = Arc::clone(&relay_runtime);
        let pool_accept = Arc::clone(&conn_pool);
        let rtt_accept = Arc::clone(&rtt_cache);
        let profile_accept = Arc::clone(&local_profile);
        let file_cfg_accept = Arc::clone(&file_receive);
        let policy_accept = Arc::clone(&handshake_policy);
        let ctrl_handler_accept = control_handler.clone();
        let eph_handler_accept = ephemeral_handler.clone();
        let pair_handler_accept = pairing_handler.clone();
        let events_accept = events_tx.clone();

        let accept_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    incoming = quic_accept.accept() => {
                        let Some(incoming) = incoming else {
                            break;
                        };
                        let quic_conn = quic_accept.clone();
                        let kp_conn = Arc::clone(&kp_accept);
                        let uid_conn = Arc::clone(&uid_accept);
                        let discovery_conn = Arc::clone(&discovery_accept);
                        let relay_conn = Arc::clone(&relay_accept);
                        let pool_conn = Arc::clone(&pool_accept);
                        let rtt_conn = Arc::clone(&rtt_accept);
                        let profile_conn = Arc::clone(&profile_accept);
                        let file_cfg_conn = Arc::clone(&file_cfg_accept);
                        let policy_conn = Arc::clone(&policy_accept);
                        let ctrl_handler_conn = ctrl_handler_accept.clone();
                        let eph_handler_conn = eph_handler_accept.clone();
                        let pair_handler_conn = pair_handler_accept.clone();
                        let events_conn = events_accept.clone();
                        tokio::spawn(async move {
                            handle_incoming_connection(
                                incoming,
                                quic_conn,
                                kp_conn,
                                uid_conn,
                                local_device_id,
                                discovery_conn,
                                relay_conn,
                                pool_conn,
                                rtt_conn,
                                profile_conn,
                                file_cfg_conn,
                                policy_conn,
                                ctrl_handler_conn,
                                eph_handler_conn,
                                pair_handler_conn,
                                events_conn,
                            )
                            .await;
                        });
                    }
                }
            }
        });

        info!(
            quic = %quic.local_addr(),
            discovery = %discovery.local_addr(),
            is_bridge = discovery.nic_snapshot().is_bridge,
            relay_enabled = relay_runtime.config().enabled,
            max_relay_streams = relay_runtime.config().max_relay_streams,
            "DirectNetNode started"
        );

        Ok(Self {
            device_keypair,
            discovery,
            quic,
            relay_runtime,
            conn_pool,
            rtt_cache,
            local_profile,
            file_receive,
            local_user_id,
            local_device_id,
            events_tx,
            shutdown_tx,
            accept_task: Some(accept_task),
            discovery_bridge_task: Some(discovery_bridge_task),
        })
    }

    pub fn quic_addr(&self) -> SocketAddr {
        self.quic.local_addr()
    }

    pub fn discovery_addr(&self) -> SocketAddr {
        self.discovery.local_addr()
    }

    pub fn simulated_subnet_addrs(&self) -> &[(String, (Ipv4Addr, Ipv4Addr), SocketAddr)] {
        self.discovery.simulated_subnet_addrs()
    }

    pub fn local_user_id(&self) -> UserId {
        self.local_user_id.read().map(|g| *g).unwrap_or([0u8; 32])
    }

    pub fn local_device_id(&self) -> DeviceId {
        self.local_device_id
    }

    pub fn local_profile(&self) -> LocalControlProfile {
        snapshot_local_profile(&self.local_profile)
    }

    /// Updates the mutable `LocalControlProfile` used for Stream `0x01` handshakes and E2EE relay.
    pub fn update_local_profile(&self, update: impl FnOnce(&mut LocalControlProfile)) {
        if let Ok(mut guard) = self.local_profile.write() {
            update(&mut guard);
        }
    }

    /// Updates dynamic UDP discovery/gossip profile metadata and triggers an immediate burst.
    pub fn update_discovery_profile(&self, update: impl FnOnce(&mut DynamicBeaconProfile)) {
        self.discovery.update_profile(update);
    }

    /// Updates team passphrase `network_hash` across both UDP discovery and QUIC Stream `0x01`.
    pub fn update_network_hash(&self, network_hash: HashBytes) {
        self.update_local_profile(|p| p.network_hash = network_hash);
        self.discovery
            .update_profile(|p| p.network_hash = network_hash);
    }

    /// Dynamically updates the receive root directory for subsequent incoming Stream `0x02` transfers.
    pub fn set_recv_root(&self, new_root: std::path::PathBuf) {
        if let Ok(mut guard) = self.file_receive.write() {
            guard.recv_root = new_root;
        }
    }

    /// Adopts a newly paired account `user_id` + `DeviceCert` + profile metadata (after Stream `0x05`
    /// QR pairing) without needing to recreate the underlying QUIC/UDP sockets.
    pub fn adopt_paired_identity(
        &self,
        user_id: UserId,
        device_cert: DeviceCert,
        display_name: String,
        department: String,
    ) {
        if let Ok(mut uid) = self.local_user_id.write() {
            *uid = user_id;
        }
        self.update_local_profile(|p| {
            p.device_cert = device_cert;
        });
        self.discovery.update_profile(|p| {
            p.user_id = user_id;
            p.display_name = display_name;
            p.department = department;
        });
    }

    pub fn nic_snapshot(&self) -> NicSnapshot {
        self.discovery.nic_snapshot()
    }

    pub fn peers(&self) -> Vec<DiscoveredPeer> {
        self.discovery.peers()
    }

    pub fn get_peer(&self, device_id: &DeviceId) -> Option<DiscoveredPeer> {
        self.discovery.get_peer(device_id)
    }

    /// Returns all currently reachable peers (both direct and TTL=1 relayed via bridges).
    pub fn routes(&self) -> Vec<PeerRoute> {
        self.discovery.all_routes()
    }

    /// Resolves the best active route (`Direct` first, else lowest-load/RTT `Relayed`) for `device_id`.
    pub fn resolve_route(&self, device_id: &DeviceId) -> Option<PeerRoute> {
        self.discovery.resolve_route(device_id)
    }

    /// Returns live Stream `0x03` relay statistics for this node.
    pub fn relay_stats(&self) -> RelayStats {
        self.relay_runtime.stats()
    }

    /// Returns whether Stream `0x03` bridge relay forwarding is currently enabled.
    pub fn is_relay_enabled(&self) -> bool {
        self.relay_runtime.is_enabled()
    }

    /// Dynamically pauses or resumes Stream `0x03` bridge relay forwarding and refreshes capability flags.
    pub fn set_relay_enabled(&self, enabled: bool) {
        self.relay_runtime.set_enabled(enabled);
        self.update_local_profile(|p| {
            if enabled {
                p.capability_flags |= CAP_ALLOW_RELAY;
            } else {
                p.capability_flags &= !CAP_ALLOW_RELAY;
            }
        });
        self.discovery.update_profile(|p| {
            if enabled {
                p.capability_flags |= CAP_ALLOW_RELAY;
            } else {
                p.capability_flags &= !CAP_ALLOW_RELAY;
            }
        });
    }

    /// Returns the recent aggregate relay throughput in bytes/sec.
    pub fn relay_bytes_per_sec(&self) -> u64 {
        self.relay_runtime.recent_bytes_per_sec()
    }

    pub fn trigger_discovery_burst(&self) {
        self.discovery.trigger_burst();
    }

    pub fn trigger_gossip(&self) {
        self.discovery.trigger_gossip();
    }

    /// Replaces externally injected fallback interfaces (used on Android when `getifaddrs()` is
    /// restricted or empty) and triggers a network heal refresh.
    pub fn set_fallback_nics(&self, nics: Vec<RawIpv4Interface>) {
        self.discovery.set_fallback_nics(nics);
    }

    /// Probes `addr` over QUIC mTLS + Stream `0x01` ControlHello handshake and registers the
    /// verified peer as a `Direct(addr)` route so subsequent chats/files work without broadcast.
    pub async fn probe_and_register_peer(
        &self,
        addr: SocketAddr,
    ) -> Result<ControlHandshakeInfo, NetError> {
        let start_gen = self.conn_pool.lock().await.generation;
        let profile = self.local_profile();
        let (conn, peer_info) = tokio::time::timeout(MANUAL_PROBE_TIMEOUT, async {
            let (conn, peer_mtls) = self.connect_peer(addr, None).await?;
            let mut ctrl = open_control_stream(&conn, peer_mtls, &profile).await?;
            let peer_info = ctrl.peer().clone();
            let _ = ctrl.finish();
            Ok::<_, NetError>((conn, peer_info))
        })
        .await
        .map_err(|_| {
            NetError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "manual peer probe timed out",
            ))
        })??;

        if peer_info.peer_device_id == self.local_device_id {
            conn.close(quinn::VarInt::from_u32(0), b"self probe");
            return Err(NetError::InvalidConfig(
                "cannot register local device as manual peer",
            ));
        }

        record_rtt(&self.rtt_cache, peer_info.peer_device_id, &conn);
        {
            let mut pool = self.conn_pool.lock().await;
            if pool.generation == start_gen {
                pool.conns.insert(peer_info.peer_device_id, conn);
            }
        }
        let discovered = DiscoveredPeer {
            user_id: peer_info.peer_user_id,
            device_id: peer_info.peer_device_id,
            dev_pk: peer_info.peer_cert.dev_pk,
            display_name: peer_info.peer_cert.device_name.clone(),
            department: String::new(),
            device_name: peer_info.peer_cert.device_name.clone(),
            device_type: peer_info.peer_cert.device_type,
            presence: peer_info.presence,
            status_text: String::new(),
            profile_version: peer_info.profile_version,
            app_version: peer_info.app_version.clone(),
            quic_addr: addr,
            nic_name: None,
            subnet: None,
            is_bridge: false,
            bridge_load: 0,
            capability_flags: peer_info.capability_flags,
            last_seen: std::time::Instant::now(),
        };
        self.discovery.register_manual_peer(discovered);
        Ok(peer_info)
    }

    /// Removes a peer from discovery routes and evicts any pooled QUIC connection.
    pub async fn evict_peer(&self, device_id: &DeviceId) {
        self.discovery.remove_peer(device_id);
        evict_pooled_connection(&self.conn_pool, device_id).await;
    }

    /// Triggers immediate network-interface self-healing (rebind sockets + burst beacons + prune pool).
    pub fn notify_network_change(&self) {
        self.discovery
            .trigger_network_heal(NetworkHealReason::InterfacesChanged);
    }

    /// Triggers immediate system sleep/wake self-healing (rebind multicast + burst + prune pool).
    pub fn notify_system_wake(&self) {
        self.discovery
            .trigger_network_heal(NetworkHealReason::SystemWake);
    }

    /// Applies an explicit NIC snapshot through the self-healing pipeline (for deterministic tests).
    pub fn apply_nic_snapshot_for_heal(&self, snapshot: NicSnapshot, reason: NetworkHealReason) {
        self.discovery.apply_nic_snapshot_for_heal(snapshot, reason);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NetEvent> {
        self.events_tx.subscribe()
    }

    /// Establishes a direct 1-RTT QUIC mTLS connection to `addr`.
    pub async fn connect_peer(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
    ) -> Result<(Connection, PeerCertIdentity), NetError> {
        self.quic.connect(addr, expected_dev_pk).await
    }

    /// Sends a single text/chat message directly to `addr` over Stream `0x01` and awaits its `DeliveryAck`.
    pub async fn send_chat_message(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        msg: ChatMessage,
    ) -> Result<DeliveryAck, NetError> {
        let (conn, peer_mtls) = self.connect_peer(addr, expected_dev_pk).await?;
        let profile = self.local_profile();
        let mut ctrl = open_control_stream(&conn, peer_mtls, &profile).await?;
        let ack = ctrl.send_chat_and_wait_ack(msg).await?;
        let _ = ctrl.finish();
        Ok(ack)
    }

    /// Sends an arbitrary `ControlFrame` directly to `addr` over Stream `0x01` and optionally awaits
    /// a single reply `ControlFrame` on the same stream.
    pub async fn send_control_frame_to_addr(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        frame: ControlFrame,
        expect_reply: bool,
    ) -> Result<Option<ControlFrame>, NetError> {
        let (conn, peer_mtls) = self.connect_peer(addr, expected_dev_pk).await?;
        let profile = self.local_profile();
        let mut ctrl = open_control_stream(&conn, peer_mtls, &profile).await?;
        ctrl.send_frame(&frame).await?;
        let _ = ctrl.finish();
        if expect_reply {
            ctrl.recv_frame().await
        } else {
            Ok(None)
        }
    }

    /// Smart-routed delivery of any `ControlFrame` to `target_device_id` (Direct first, else
    /// Stream `0x03` E2EE relay with bridge failover), optionally awaiting one reply frame.
    pub async fn send_control_frame_to_peer(
        &self,
        target_device_id: DeviceId,
        frame: ControlFrame,
        expect_reply: bool,
    ) -> Result<Option<ControlFrame>, NetError> {
        self.send_control_frame_to_peer_if_capable(target_device_id, 0, frame, expect_reply)
            .await
    }

    /// Smart-routed delivery of any `ControlFrame` gated by `required_capability` negotiated in
    /// the peer's `ControlHelloAck.capability_flags`. If `required_capability != 0` and the peer
    /// does not advertise that bit, the stream is closed cleanly without writing `frame` and
    /// `Ok(None)` is returned (preventing unknown frames from reaching legacy nodes).
    pub async fn send_control_frame_to_peer_if_capable(
        &self,
        target_device_id: DeviceId,
        required_capability: u32,
        frame: ControlFrame,
        expect_reply: bool,
    ) -> Result<Option<ControlFrame>, NetError> {
        if required_capability != 0
            && let Some(dp) = self
                .discovery
                .peers()
                .into_iter()
                .find(|p| p.device_id == target_device_id)
            && !has_capability(dp.capability_flags, required_capability)
        {
            debug!(
                required_capability,
                peer_caps = dp.capability_flags,
                "skipping gated ControlFrame for peer lacking required capability"
            );
            return Ok(None);
        }

        let candidates = self.discovery.candidate_routes(&target_device_id);
        if candidates.is_empty() {
            return Err(NetError::PeerUnreachable {
                device_id: short_did_hex(&target_device_id),
            });
        }

        let target_dev_pk = self.discovery.peer_dev_pk(&target_device_id);
        let mut last_err: Option<NetError> = None;

        for route in candidates {
            match route {
                Route::Direct(addr) => {
                    match self
                        .send_control_via_direct(
                            target_device_id,
                            addr,
                            target_dev_pk,
                            required_capability,
                            frame.clone(),
                            expect_reply,
                        )
                        .await
                    {
                        Ok(reply) => return Ok(reply),
                        Err(err) => {
                            if is_terminal_app_error(&err) {
                                return Err(err);
                            }
                            debug!(%addr, %err, "direct control attempt failed; trying fallback route");
                            last_err = Some(err);
                        }
                    }
                }
                Route::Relayed {
                    bridge_id,
                    bridge_dev_pk,
                    bridge_addr,
                    ..
                } => {
                    match self
                        .send_control_via_bridge(
                            bridge_id,
                            bridge_dev_pk,
                            bridge_addr,
                            target_device_id,
                            required_capability,
                            frame.clone(),
                            expect_reply,
                        )
                        .await
                    {
                        Ok(reply) => return Ok(reply),
                        Err(err) => {
                            if is_terminal_app_error(&err) {
                                return Err(err);
                            }
                            self.handle_bridge_attempt_error(&bridge_id, &target_device_id, &err);
                            last_err = Some(err);
                        }
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| NetError::PeerUnreachable {
            device_id: short_did_hex(&target_device_id),
        }))
    }

    /// Smart-routed delivery of a Stream `0x04` `EphemeralFrame` to `target_device_id`.
    pub async fn send_ephemeral_to_peer(
        &self,
        target_device_id: DeviceId,
        frame: EphemeralFrame,
        expect_reply: bool,
    ) -> Result<Option<EphemeralFrame>, NetError> {
        let candidates = self.discovery.candidate_routes(&target_device_id);
        if candidates.is_empty() {
            return Err(NetError::PeerUnreachable {
                device_id: short_did_hex(&target_device_id),
            });
        }

        let target_dev_pk = self.discovery.peer_dev_pk(&target_device_id);
        let mut last_err: Option<NetError> = None;

        for route in candidates {
            match route {
                Route::Direct(addr) => {
                    let res = async {
                        let (conn, _) = get_or_connect_pooled(
                            &self.quic,
                            &self.conn_pool,
                            &self.rtt_cache,
                            target_device_id,
                            addr,
                            target_dev_pk,
                        )
                        .await?;
                        let (send, recv) = conn.open_bi().await?;
                        send_ephemeral_on(send, recv, frame.clone(), expect_reply).await
                    }
                    .await;
                    match res {
                        Ok(reply) => return Ok(reply),
                        Err(err) => {
                            evict_pooled_connection(&self.conn_pool, &target_device_id).await;
                            last_err = Some(err);
                        }
                    }
                }
                Route::Relayed {
                    bridge_id,
                    bridge_dev_pk,
                    bridge_addr,
                    ..
                } => {
                    let profile = self.local_profile();
                    let res = async {
                        let (bridge_conn, _) = get_or_connect_pooled(
                            &self.quic,
                            &self.conn_pool,
                            &self.rtt_cache,
                            bridge_id,
                            bridge_addr,
                            Some(bridge_dev_pk),
                        )
                        .await?;
                        let (e2ee_send, e2ee_recv, _) = open_relayed_e2ee_stream(
                            &bridge_conn,
                            &self.device_keypair,
                            profile.device_cert,
                            target_device_id,
                        )
                        .await?;
                        send_ephemeral_on(e2ee_send, e2ee_recv, frame.clone(), expect_reply).await
                    }
                    .await;
                    match res {
                        Ok(reply) => return Ok(reply),
                        Err(err) => {
                            self.handle_bridge_attempt_error(&bridge_id, &target_device_id, &err);
                            last_err = Some(err);
                        }
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| NetError::PeerUnreachable {
            device_id: short_did_hex(&target_device_id),
        }))
    }

    /// Runs Stream `0x05` one-time QR pairing directly against `addr`.
    pub async fn run_pairing_direct(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        pairing_secret: [u8; 32],
        request: PairingRequest,
    ) -> Result<PairingResponse, NetError> {
        let (conn, _) = self.connect_peer(addr, expected_dev_pk).await?;
        let (send, recv) = conn.open_bi().await?;
        run_pairing_stream_on(send, recv, pairing_secret, request).await
    }

    /// Runs Stream `0x05` one-time QR pairing targeting `target_device_id`: tries `direct_addrs`
    /// first, then local `RouteTable` routes (including `BridgeGossip` bridges via Stream `0x03`),
    /// then explicit `bridge_addrs` embedded in the QR payload.
    pub async fn run_pairing_to_peer(
        &self,
        target_device_id: DeviceId,
        target_dev_pk: PublicKeyBytes,
        direct_addrs: &[SocketAddr],
        bridge_addrs: &[SocketAddr],
        pairing_secret: [u8; 32],
        request: PairingRequest,
    ) -> Result<PairingResponse, NetError> {
        let mut last_err: Option<NetError> = None;

        // 1. Try direct addresses advertised in the QR payload.
        for &addr in direct_addrs {
            match self
                .run_pairing_direct(addr, Some(target_dev_pk), pairing_secret, request.clone())
                .await
            {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    if matches!(err, NetError::PairingRejected(_)) {
                        return Err(err);
                    }
                    debug!(%addr, %err, "direct pairing attempt failed; trying next candidate");
                    last_err = Some(err);
                }
            }
        }

        // 2. Try local RouteTable candidates (Direct or TTL=1 BridgeGossip bridges).
        let profile = self.local_profile();
        for route in self.discovery.candidate_routes(&target_device_id) {
            match route {
                Route::Direct(addr) => {
                    match self
                        .run_pairing_direct(
                            addr,
                            Some(target_dev_pk),
                            pairing_secret,
                            request.clone(),
                        )
                        .await
                    {
                        Ok(resp) => return Ok(resp),
                        Err(err) => {
                            if matches!(err, NetError::PairingRejected(_)) {
                                return Err(err);
                            }
                            last_err = Some(err);
                        }
                    }
                }
                Route::Relayed {
                    bridge_id,
                    bridge_dev_pk,
                    bridge_addr,
                    ..
                } => {
                    let res = async {
                        let (bridge_conn, _) = get_or_connect_pooled(
                            &self.quic,
                            &self.conn_pool,
                            &self.rtt_cache,
                            bridge_id,
                            bridge_addr,
                            Some(bridge_dev_pk),
                        )
                        .await?;
                        let (e2ee_send, e2ee_recv, _) = open_relayed_e2ee_stream(
                            &bridge_conn,
                            &self.device_keypair,
                            profile.device_cert.clone(),
                            target_device_id,
                        )
                        .await?;
                        run_pairing_stream_on(e2ee_send, e2ee_recv, pairing_secret, request.clone())
                            .await
                    }
                    .await;
                    match res {
                        Ok(resp) => return Ok(resp),
                        Err(err) => {
                            if matches!(err, NetError::PairingRejected(_)) {
                                return Err(err);
                            }
                            self.handle_bridge_attempt_error(&bridge_id, &target_device_id, &err);
                            last_err = Some(err);
                        }
                    }
                }
            }
        }

        // 3. Try explicit bridge addresses embedded in the QR payload (via Stream 0x03 E2EE).
        for &bridge_addr in bridge_addrs {
            let res = async {
                let (bridge_conn, _) = self.connect_peer(bridge_addr, None).await?;
                let (e2ee_send, e2ee_recv, _) = open_relayed_e2ee_stream(
                    &bridge_conn,
                    &self.device_keypair,
                    profile.device_cert.clone(),
                    target_device_id,
                )
                .await?;
                run_pairing_stream_on(e2ee_send, e2ee_recv, pairing_secret, request.clone()).await
            }
            .await;
            match res {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    if matches!(err, NetError::PairingRejected(_)) {
                        return Err(err);
                    }
                    debug!(%bridge_addr, %err, "QR bridge pairing attempt failed");
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| NetError::PeerUnreachable {
            device_id: short_did_hex(&target_device_id),
        }))
    }

    /// Sends a file directly to `addr` over Stream `0x02` with full resumable `.part` and instant-match support.
    pub async fn send_file<F>(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        req: SendFileRequest,
        on_progress: F,
    ) -> Result<FileSendResult, NetError>
    where
        F: Fn(TransferProgress) + Send + Sync + 'static,
    {
        let (conn, _peer_mtls) = self.connect_peer(addr, expected_dev_pk).await?;
        send_file_with_stop(&conn, req, None, on_progress).await
    }

    /// Smart-routed chat delivery to `target_device_id`: prefers `Route::Direct`, and otherwise
    /// opens an independent Stream `0x03` + 1-RTT E2EE tunnel through the optimal bridge with
    /// automatic failover across backup bridges.
    pub async fn send_chat_to_peer(
        &self,
        target_device_id: DeviceId,
        msg: ChatMessage,
    ) -> Result<DeliveryAck, NetError> {
        let candidates = self.discovery.candidate_routes(&target_device_id);
        if candidates.is_empty() {
            return Err(NetError::PeerUnreachable {
                device_id: short_did_hex(&target_device_id),
            });
        }

        let target_dev_pk = self.discovery.peer_dev_pk(&target_device_id);
        let mut last_err: Option<NetError> = None;

        for route in candidates {
            match route {
                Route::Direct(addr) => {
                    match self
                        .send_chat_via_direct(target_device_id, addr, target_dev_pk, msg.clone())
                        .await
                    {
                        Ok(ack) => return Ok(ack),
                        Err(err) => {
                            if is_terminal_app_error(&err) {
                                return Err(err);
                            }
                            debug!(%addr, %err, "direct chat attempt failed; trying fallback route");
                            last_err = Some(err);
                        }
                    }
                }
                Route::Relayed {
                    bridge_id,
                    bridge_dev_pk,
                    bridge_addr,
                    ..
                } => {
                    match self
                        .send_chat_via_bridge(
                            bridge_id,
                            bridge_dev_pk,
                            bridge_addr,
                            target_device_id,
                            msg.clone(),
                        )
                        .await
                    {
                        Ok(ack) => return Ok(ack),
                        Err(err) => {
                            if is_terminal_app_error(&err) {
                                return Err(err);
                            }
                            self.handle_bridge_attempt_error(&bridge_id, &target_device_id, &err);
                            last_err = Some(err);
                        }
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| NetError::PeerUnreachable {
            device_id: short_did_hex(&target_device_id),
        }))
    }

    /// Smart-routed resumable file delivery to `target_device_id`: prefers `Route::Direct`, and
    /// otherwise opens an independent Stream `0x03` + 1-RTT E2EE tunnel through the optimal bridge
    /// with automatic failover across backup bridges.
    pub async fn send_file_to_peer<F>(
        &self,
        target_device_id: DeviceId,
        req: SendFileRequest,
        on_progress: F,
    ) -> Result<FileSendResult, NetError>
    where
        F: Fn(TransferProgress) + Send + Sync + 'static,
    {
        self.send_file_to_peer_with_stop(target_device_id, req, None, on_progress)
            .await
    }

    /// Same as [`Self::send_file_to_peer`] with an optional cooperative [`TransferStopToken`]
    /// enabling live pause/resume and cancellation.
    pub async fn send_file_to_peer_with_stop<F>(
        &self,
        target_device_id: DeviceId,
        req: SendFileRequest,
        stop_token: Option<TransferStopToken>,
        on_progress: F,
    ) -> Result<FileSendResult, NetError>
    where
        F: Fn(TransferProgress) + Send + Sync + 'static,
    {
        let candidates = self.discovery.candidate_routes(&target_device_id);
        if candidates.is_empty() {
            return Err(NetError::PeerUnreachable {
                device_id: short_did_hex(&target_device_id),
            });
        }

        let target_dev_pk = self.discovery.peer_dev_pk(&target_device_id);
        let progress = Arc::new(on_progress);
        let mut last_err: Option<NetError> = None;

        for route in candidates {
            let cb = Arc::clone(&progress);
            match route {
                Route::Direct(addr) => {
                    match self
                        .send_file_via_direct(
                            target_device_id,
                            addr,
                            target_dev_pk,
                            req.clone(),
                            stop_token.clone(),
                            move |p| cb(p),
                        )
                        .await
                    {
                        Ok(res) => return Ok(res),
                        Err(err) => {
                            if is_terminal_app_error(&err) {
                                return Err(err);
                            }
                            debug!(%addr, %err, "direct file attempt failed; trying fallback route");
                            last_err = Some(err);
                        }
                    }
                }
                Route::Relayed {
                    bridge_id,
                    bridge_dev_pk,
                    bridge_addr,
                    ..
                } => {
                    match self
                        .send_file_via_bridge(
                            bridge_id,
                            bridge_dev_pk,
                            bridge_addr,
                            target_device_id,
                            req.clone(),
                            stop_token.clone(),
                            move |p| cb(p),
                        )
                        .await
                    {
                        Ok(res) => return Ok(res),
                        Err(err) => {
                            if is_terminal_app_error(&err) {
                                return Err(err);
                            }
                            self.handle_bridge_attempt_error(&bridge_id, &target_device_id, &err);
                            last_err = Some(err);
                        }
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| NetError::PeerUnreachable {
            device_id: short_did_hex(&target_device_id),
        }))
    }

    async fn send_control_via_direct(
        &self,
        target_device_id: DeviceId,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        required_capability: u32,
        frame: ControlFrame,
        expect_reply: bool,
    ) -> Result<Option<ControlFrame>, NetError> {
        let (conn, peer_mtls) = get_or_connect_pooled(
            &self.quic,
            &self.conn_pool,
            &self.rtt_cache,
            target_device_id,
            addr,
            expected_dev_pk,
        )
        .await?;
        let profile = self.local_profile();
        match open_control_stream(&conn, peer_mtls, &profile).await {
            Ok(mut ctrl) => {
                if required_capability != 0
                    && !has_capability(ctrl.peer().capability_flags, required_capability)
                {
                    let _ = ctrl.finish();
                    return Ok(None);
                }
                ctrl.send_frame(&frame).await?;
                let _ = ctrl.finish();
                if expect_reply {
                    ctrl.recv_frame().await
                } else {
                    Ok(None)
                }
            }
            Err(err) => {
                if !is_terminal_app_error(&err) {
                    evict_pooled_connection(&self.conn_pool, &target_device_id).await;
                }
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_control_via_bridge(
        &self,
        bridge_id: DeviceId,
        bridge_dev_pk: PublicKeyBytes,
        bridge_addr: SocketAddr,
        target_device_id: DeviceId,
        required_capability: u32,
        frame: ControlFrame,
        expect_reply: bool,
    ) -> Result<Option<ControlFrame>, NetError> {
        let (bridge_conn, _) = get_or_connect_pooled(
            &self.quic,
            &self.conn_pool,
            &self.rtt_cache,
            bridge_id,
            bridge_addr,
            Some(bridge_dev_pk),
        )
        .await?;

        let profile = self.local_profile();
        let (e2ee_send, e2ee_recv, verified_c) = match open_relayed_e2ee_stream(
            &bridge_conn,
            &self.device_keypair,
            profile.device_cert.clone(),
            target_device_id,
        )
        .await
        {
            Ok(tuple) => tuple,
            Err(err) => {
                if !matches!(err, NetError::RelayRejected(_)) {
                    evict_pooled_connection(&self.conn_pool, &bridge_id).await;
                }
                return Err(err);
            }
        };

        let peer_id = PeerCertIdentity {
            dev_pk: verified_c.dev_pk,
            device_id: verified_c.device_id,
        };
        let mut ctrl = open_control_stream_on(e2ee_send, e2ee_recv, peer_id, &profile).await?;
        if required_capability != 0
            && !has_capability(ctrl.peer().capability_flags, required_capability)
        {
            let _ = ctrl.shutdown().await;
            return Ok(None);
        }
        ctrl.send_frame(&frame).await?;
        let _ = ctrl.shutdown().await;
        if expect_reply {
            ctrl.recv_frame().await
        } else {
            Ok(None)
        }
    }

    async fn send_chat_via_direct(
        &self,
        target_device_id: DeviceId,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        msg: ChatMessage,
    ) -> Result<DeliveryAck, NetError> {
        let (conn, peer_mtls) = get_or_connect_pooled(
            &self.quic,
            &self.conn_pool,
            &self.rtt_cache,
            target_device_id,
            addr,
            expected_dev_pk,
        )
        .await?;
        let profile = self.local_profile();
        match open_control_stream(&conn, peer_mtls, &profile).await {
            Ok(mut ctrl) => {
                let ack = ctrl.send_chat_and_wait_ack(msg).await?;
                let _ = ctrl.finish();
                Ok(ack)
            }
            Err(err) => {
                if !is_terminal_app_error(&err) {
                    evict_pooled_connection(&self.conn_pool, &target_device_id).await;
                }
                Err(err)
            }
        }
    }

    async fn send_chat_via_bridge(
        &self,
        bridge_id: DeviceId,
        bridge_dev_pk: PublicKeyBytes,
        bridge_addr: SocketAddr,
        target_device_id: DeviceId,
        msg: ChatMessage,
    ) -> Result<DeliveryAck, NetError> {
        let (bridge_conn, _) = get_or_connect_pooled(
            &self.quic,
            &self.conn_pool,
            &self.rtt_cache,
            bridge_id,
            bridge_addr,
            Some(bridge_dev_pk),
        )
        .await?;

        let profile = self.local_profile();
        let (e2ee_send, e2ee_recv, verified_c) = match open_relayed_e2ee_stream(
            &bridge_conn,
            &self.device_keypair,
            profile.device_cert.clone(),
            target_device_id,
        )
        .await
        {
            Ok(tuple) => tuple,
            Err(err) => {
                if !matches!(err, NetError::RelayRejected(_)) {
                    evict_pooled_connection(&self.conn_pool, &bridge_id).await;
                }
                return Err(err);
            }
        };

        let peer_id = PeerCertIdentity {
            dev_pk: verified_c.dev_pk,
            device_id: verified_c.device_id,
        };
        let mut ctrl = open_control_stream_on(e2ee_send, e2ee_recv, peer_id, &profile).await?;
        let ack = ctrl.send_chat_and_wait_ack(msg).await?;
        let _ = ctrl.shutdown().await;
        Ok(ack)
    }

    async fn send_file_via_direct<F>(
        &self,
        target_device_id: DeviceId,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        req: SendFileRequest,
        stop_token: Option<TransferStopToken>,
        on_progress: F,
    ) -> Result<FileSendResult, NetError>
    where
        F: Fn(TransferProgress) + Send + Sync + 'static,
    {
        let (conn, _) = get_or_connect_pooled(
            &self.quic,
            &self.conn_pool,
            &self.rtt_cache,
            target_device_id,
            addr,
            expected_dev_pk,
        )
        .await?;
        match send_file_with_stop(&conn, req, stop_token, on_progress).await {
            Ok(res) => Ok(res),
            Err(err) => {
                if !is_terminal_app_error(&err) {
                    evict_pooled_connection(&self.conn_pool, &target_device_id).await;
                }
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_file_via_bridge<F>(
        &self,
        bridge_id: DeviceId,
        bridge_dev_pk: PublicKeyBytes,
        bridge_addr: SocketAddr,
        target_device_id: DeviceId,
        req: SendFileRequest,
        stop_token: Option<TransferStopToken>,
        on_progress: F,
    ) -> Result<FileSendResult, NetError>
    where
        F: Fn(TransferProgress) + Send + Sync + 'static,
    {
        let (bridge_conn, _) = get_or_connect_pooled(
            &self.quic,
            &self.conn_pool,
            &self.rtt_cache,
            bridge_id,
            bridge_addr,
            Some(bridge_dev_pk),
        )
        .await?;

        let profile = self.local_profile();
        let (e2ee_send, e2ee_recv, _verified_c) = match open_relayed_e2ee_stream(
            &bridge_conn,
            &self.device_keypair,
            profile.device_cert,
            target_device_id,
        )
        .await
        {
            Ok(tuple) => tuple,
            Err(err) => {
                if !matches!(err, NetError::RelayRejected(_)) {
                    evict_pooled_connection(&self.conn_pool, &bridge_id).await;
                }
                return Err(err);
            }
        };

        send_file_on_with_stop(e2ee_send, e2ee_recv, req, stop_token, on_progress).await
    }

    fn handle_bridge_attempt_error(
        &self,
        bridge_id: &DeviceId,
        target_device_id: &DeviceId,
        err: &NetError,
    ) {
        match err {
            NetError::RelayRejected(RelayRejectReason::TargetUnreachable) => {
                warn!(
                    bridge = %short_did_hex(bridge_id),
                    target = %short_did_hex(target_device_id),
                    "bridge reported TargetUnreachable; failing over to backup bridge"
                );
                self.discovery
                    .invalidate_bridge_for_peer(bridge_id, target_device_id);
            }
            NetError::RelayRejected(RelayRejectReason::StreamLimitReached) => {
                warn!(
                    bridge = %short_did_hex(bridge_id),
                    "bridge reached max_relay_streams; trying backup bridge"
                );
            }
            NetError::RelayRejected(RelayRejectReason::RelayDisabled)
            | NetError::QuicConnect(_)
            | NetError::QuicConnection(_)
            | NetError::QuicWrite(_)
            | NetError::QuicRead(_)
            | NetError::Io(_)
            | NetError::RelayIdleTimeout
            | NetError::UnexpectedEof => {
                warn!(
                    bridge = %short_did_hex(bridge_id),
                    %err,
                    "bridge unreachable or relay disabled; invalidating bridge for failover"
                );
                self.discovery.invalidate_bridge(bridge_id);
            }
            _ => {
                warn!(
                    bridge = %short_did_hex(bridge_id),
                    %err,
                    "relayed attempt failed"
                );
            }
        }
    }

    /// Non-consuming stop signal closing the QUIC endpoint and terminating background accept/discovery loops.
    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
        self.quic.close();
        self.discovery.stop();
    }

    /// Gracefully stops discovery and closes the QUIC endpoint.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        self.quic.close();
        if let Some(h) = self.accept_task.take() {
            let _ = h.await;
        }
        if let Some(h) = self.discovery_bridge_task.take() {
            let _ = h.await;
        }
        if let Ok(discovery) = Arc::try_unwrap(self.discovery) {
            discovery.shutdown().await;
        }
    }
}

async fn get_or_connect_pooled(
    quic: &QuicTransport,
    pool: &ConnPool,
    rtt_cache: &RttCache,
    peer_device_id: DeviceId,
    addr: SocketAddr,
    expected_dev_pk: Option<PublicKeyBytes>,
) -> Result<(Connection, PeerCertIdentity), NetError> {
    let start_gen = {
        let mut guard = pool.lock().await;
        if let Some(existing) = guard.conns.get(&peer_device_id) {
            if existing.close_reason().is_none() && existing.remote_address() == addr {
                if let Ok(id) = peer_identity_from_connection(existing) {
                    record_rtt(rtt_cache, peer_device_id, existing);
                    return Ok((existing.clone(), id));
                }
            } else {
                guard.conns.remove(&peer_device_id);
            }
        }
        guard.generation
    };

    let (conn, peer_id) = quic.connect(addr, expected_dev_pk).await?;
    record_rtt(rtt_cache, peer_device_id, &conn);
    let mut guard = pool.lock().await;
    // Do not repopulate the pool with a connection initiated before a topology-change prune.
    if guard.generation == start_gen {
        guard.conns.insert(peer_device_id, conn.clone());
    }
    Ok((conn, peer_id))
}

async fn evict_pooled_connection(pool: &ConnPool, peer_device_id: &DeviceId) {
    let mut guard = pool.lock().await;
    guard.conns.remove(peer_device_id);
}

async fn prune_stale_connections(pool: &ConnPool) {
    let mut guard = pool.lock().await;
    guard.generation = guard.generation.wrapping_add(1);
    for (_, conn) in guard.conns.drain() {
        conn.close(quinn::VarInt::from_u32(0), b"network topology changed");
    }
}

fn record_rtt(rtt_cache: &RttCache, peer_device_id: DeviceId, conn: &Connection) {
    let rtt_ms = conn.rtt().as_millis().clamp(1, u128::from(u16::MAX)) as u16;
    if let Ok(mut guard) = rtt_cache.write() {
        guard.insert(peer_device_id, rtt_ms);
    }
}

fn snapshot_local_profile(lock: &RwLock<LocalControlProfile>) -> LocalControlProfile {
    match lock.read() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

fn snapshot_user_id(lock: &RwLock<UserId>) -> UserId {
    match lock.read() {
        Ok(guard) => *guard,
        Err(poisoned) => *poisoned.into_inner(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_incoming_connection(
    incoming: quinn::Incoming,
    quic: QuicTransport,
    device_keypair: Arc<DeviceKeypair>,
    local_user_id: Arc<RwLock<UserId>>,
    local_device_id: DeviceId,
    discovery: Arc<DiscoveryService>,
    relay_runtime: Arc<RelayRuntime>,
    conn_pool: ConnPool,
    rtt_cache: RttCache,
    local_profile: Arc<RwLock<LocalControlProfile>>,
    file_cfg: Arc<RwLock<FileReceiveConfig>>,
    policy: Arc<dyn HandshakePolicy>,
    control_handler: Option<Arc<dyn ControlStreamHandler>>,
    ephemeral_handler: Option<Arc<dyn EphemeralStreamHandler>>,
    pairing_handler: Option<Arc<dyn PairingHandler>>,
    events_tx: broadcast::Sender<NetEvent>,
) {
    let conn = match incoming.await {
        Ok(c) => c,
        Err(err) => {
            debug!(%err, "incoming QUIC mTLS handshake failed");
            return;
        }
    };

    let peer_mtls = match peer_identity_from_connection(&conn) {
        Ok(id) => id,
        Err(err) => {
            warn!(%err, "closing QUIC connection with invalid mTLS peer identity");
            conn.close(quinn::VarInt::from_u32(1), b"invalid peer cert");
            return;
        }
    };

    record_rtt(&rtt_cache, peer_mtls.device_id, &conn);
    let remote_addr = conn.remote_address();
    let peer_did_hex = blake3::Hash::from(peer_mtls.device_id).to_hex().to_string();
    debug!(%remote_addr, peer_did = %&peer_did_hex[..12], "accepted mTLS QUIC connection");

    loop {
        let (mut send, mut recv) = match conn.accept_bi().await {
            Ok(pair) => pair,
            Err(err) => {
                debug!(%remote_addr, %err, "QUIC connection stream accept loop ended");
                break;
            }
        };

        let quic_stream = quic.clone();
        let kp_stream = Arc::clone(&device_keypair);
        let uid_stream = Arc::clone(&local_user_id);
        let discovery_stream = Arc::clone(&discovery);
        let relay_stream = Arc::clone(&relay_runtime);
        let pool_stream = Arc::clone(&conn_pool);
        let rtt_stream = Arc::clone(&rtt_cache);
        let profile_stream = Arc::clone(&local_profile);
        let file_cfg_stream = Arc::clone(&file_cfg);
        let policy_stream = Arc::clone(&policy);
        let ctrl_handler_stream = control_handler.clone();
        let eph_handler_stream = ephemeral_handler.clone();
        let pair_handler_stream = pairing_handler.clone();
        let events_stream = events_tx.clone();

        tokio::spawn(async move {
            let tag = match read_stream_tag(&mut recv).await {
                Ok(t) => t,
                Err(err) => {
                    debug!(%err, "failed to read StreamTag from incoming QUIC stream");
                    return;
                }
            };

            let profile_snap = snapshot_local_profile(&profile_stream);
            let uid_snap = snapshot_user_id(&uid_stream);

            match tag {
                StreamTag::ControlChat => {
                    dispatch_control_stream(
                        send,
                        recv,
                        peer_mtls,
                        uid_snap,
                        local_device_id,
                        &profile_snap,
                        policy_stream.as_ref(),
                        ctrl_handler_stream.as_deref(),
                        &events_stream,
                    )
                    .await;
                }
                StreamTag::FileTransfer => {
                    let file_cfg_snap = file_cfg_stream
                        .read()
                        .map(|g| g.clone())
                        .unwrap_or_else(|e| e.into_inner().clone());
                    dispatch_file_stream(
                        send,
                        recv,
                        peer_mtls.device_id,
                        &discovery_stream,
                        &file_cfg_snap,
                        &events_stream,
                    )
                    .await;
                }
                StreamTag::RelayTunnel => {
                    handle_relay_tunnel_stream(
                        send,
                        recv,
                        peer_mtls,
                        quic_stream,
                        kp_stream,
                        uid_stream,
                        local_device_id,
                        discovery_stream,
                        relay_stream,
                        pool_stream,
                        rtt_stream,
                        profile_stream,
                        file_cfg_stream,
                        policy_stream,
                        ctrl_handler_stream,
                        eph_handler_stream,
                        pair_handler_stream,
                        events_stream,
                    )
                    .await;
                }
                StreamTag::Ephemeral => {
                    if let Some(handler) = eph_handler_stream.as_deref() {
                        if let Err(err) =
                            accept_ephemeral_stream(send, recv, peer_mtls, handler).await
                        {
                            debug!(%err, "Stream 0x04 ephemeral stream ended with error");
                        }
                    } else {
                        warn!("rejecting Stream 0x04 Ephemeral: no handler configured");
                        let _ = send.reset(quinn::VarInt::from_u32(404));
                        let _ = recv.stop(quinn::VarInt::from_u32(404));
                    }
                }
                StreamTag::Pairing => {
                    if let Some(handler) = pair_handler_stream.as_deref() {
                        if let Err(err) = accept_pairing_stream(send, recv, handler).await {
                            debug!(%err, "Stream 0x05 pairing stream ended with error");
                        }
                    } else {
                        warn!("rejecting Stream 0x05 Pairing: no handler configured");
                        let _ = send.reset(quinn::VarInt::from_u32(404));
                        let _ = recv.stop(quinn::VarInt::from_u32(404));
                    }
                }
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_control_stream<S, R>(
    send: S,
    recv: R,
    peer_identity: PeerCertIdentity,
    local_user_id: UserId,
    local_device_id: DeviceId,
    local_profile: &LocalControlProfile,
    policy: &dyn HandshakePolicy,
    handler: Option<&dyn ControlStreamHandler>,
    events_tx: &broadcast::Sender<NetEvent>,
) where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    let mut ctrl =
        match accept_control_stream(send, recv, peer_identity, local_profile, policy).await {
            Ok(c) => c,
            Err(err) => {
                warn!(%err, "Stream 0x01 control handshake rejected or failed");
                return;
            }
        };
    let peer_info = ctrl.peer().clone();
    let peer_user_id = peer_info.peer_user_id;
    let peer_device_id = peer_info.peer_device_id;

    while let Ok(Some(frame)) = ctrl.recv_frame().await {
        if let Some(app_handler) = handler {
            if let Some(reply) = app_handler.handle_frame(&peer_info, frame).await
                && let Err(err) = ctrl.send_frame(&reply).await
            {
                debug!(%err, "failed sending ControlFrame reply on Stream 0x01");
                break;
            }
            continue;
        }

        match frame {
            ControlFrame::ChatMessage(msg) => {
                let ack = DeliveryAck {
                    msg_id: msg.msg_id.clone(),
                    receiver_uid: local_user_id,
                    receiver_did: local_device_id,
                    delivered_at_ms: now_unix_ms(),
                };
                if let Err(err) = ctrl.send_frame(&ControlFrame::DeliveryAck(ack)).await {
                    debug!(%err, "failed sending DeliveryAck on Stream 0x01");
                    break;
                }
                let _ = events_tx.send(NetEvent::ChatReceived {
                    peer_user_id,
                    peer_device_id,
                    message: msg,
                });
            }
            other => {
                let _ = events_tx.send(NetEvent::ControlFrameReceived {
                    peer_user_id,
                    peer_device_id,
                    frame: other,
                });
            }
        }
    }
    let _ = ctrl.shutdown().await;
}

async fn dispatch_file_stream<S, R>(
    send: S,
    recv: R,
    peer_device_id: DeviceId,
    discovery: &DiscoveryService,
    file_cfg: &FileReceiveConfig,
    events_tx: &broadcast::Sender<NetEvent>,
) where
    S: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
{
    let peer_did_hex = blake3::Hash::from(peer_device_id).to_hex().to_string();
    let sender_name = discovery
        .resolve_route(&peer_device_id)
        .map(|r| r.display_name)
        .or_else(|| discovery.get_peer(&peer_device_id).map(|p| p.display_name))
        .unwrap_or_else(|| peer_did_hex.chars().take(12).collect());
    let events_prog = events_tx.clone();
    match accept_file_transfer_for_peer(
        send,
        recv,
        Some(peer_device_id),
        &sender_name,
        &peer_did_hex,
        file_cfg,
        move |progress| {
            let _ = events_prog.send(NetEvent::FileProgress(progress));
        },
    )
    .await
    {
        Ok(result) => {
            let _ = events_tx.send(NetEvent::FileReceived {
                peer_device_id,
                result,
            });
        }
        Err(err @ (NetError::TransferPaused { .. } | NetError::TransferCanceled { .. })) => {
            info!(%err, "Stream 0x02 incoming file transfer stopped by user");
        }
        Err(err) => {
            warn!(%err, "Stream 0x02 incoming file transfer ended with error");
            let _ = events_tx.send(NetEvent::FileFailed {
                peer_device_id,
                reason: err.to_string(),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_relay_tunnel_stream(
    mut a_send: quinn::SendStream,
    mut a_recv: quinn::RecvStream,
    peer_mtls: PeerCertIdentity,
    quic: QuicTransport,
    device_keypair: Arc<DeviceKeypair>,
    local_user_id: Arc<RwLock<UserId>>,
    local_device_id: DeviceId,
    discovery: Arc<DiscoveryService>,
    relay_runtime: Arc<RelayRuntime>,
    conn_pool: ConnPool,
    rtt_cache: RttCache,
    local_profile: Arc<RwLock<LocalControlProfile>>,
    file_cfg: Arc<RwLock<FileReceiveConfig>>,
    policy: Arc<dyn HandshakePolicy>,
    control_handler: Option<Arc<dyn ControlStreamHandler>>,
    ephemeral_handler: Option<Arc<dyn EphemeralStreamHandler>>,
    pairing_handler: Option<Arc<dyn PairingHandler>>,
    events_tx: broadcast::Sender<NetEvent>,
) {
    let header: RelayHeader = match tokio::time::timeout(
        RELAY_HANDSHAKE_TIMEOUT,
        read_frame(&mut a_recv, MAX_RELAY_HANDSHAKE_FRAME_BYTES),
    )
    .await
    {
        Ok(Ok(Some(h))) => h,
        Ok(Ok(None)) => return,
        Ok(Err(err)) => {
            debug!(%err, "failed to read RelayHeader on Stream 0x03");
            return;
        }
        Err(_) => {
            debug!("timed out waiting for RelayHeader on Stream 0x03");
            return;
        }
    };

    let profile_snap = snapshot_local_profile(&local_profile);

    // Case 1: We are the final target node C! Complete 1-RTT E2EE handshake with A and dispatch inner stream.
    if header.target_device_id == local_device_id {
        if header.src_device_id == local_device_id {
            let _ = send_relay_reject(&mut a_send, RelayRejectReason::SourceIdentityMismatch).await;
            return;
        }
        match tokio::time::timeout(
            RELAY_HANDSHAKE_TIMEOUT,
            write_frame(
                &mut a_send,
                &RelayAck::Accepted,
                MAX_RELAY_HANDSHAKE_FRAME_BYTES,
            ),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                debug!(%err, "failed to send RelayAck::Accepted to bridge");
                return;
            }
            Err(_) => {
                debug!("timed out sending RelayAck::Accepted to bridge");
                return;
            }
        }

        let (e2ee_send, mut e2ee_recv, verified_a) = match tokio::time::timeout(
            RELAY_HANDSHAKE_TIMEOUT,
            accept_e2ee_responder(
                a_send,
                a_recv,
                &device_keypair,
                profile_snap.device_cert.clone(),
                Some(header.src_device_id),
            ),
        )
        .await
        {
            Ok(Ok(tuple)) => tuple,
            Ok(Err(err)) => {
                warn!(%err, "Stream 0x03 E2EE responder handshake failed");
                return;
            }
            Err(_) => {
                debug!("timed out during Stream 0x03 E2EE responder handshake");
                return;
            }
        };

        let inner_tag =
            match tokio::time::timeout(RELAY_HANDSHAKE_TIMEOUT, read_stream_tag(&mut e2ee_recv))
                .await
            {
                Ok(Ok(t)) => t,
                Ok(Err(err)) => {
                    debug!(%err, "failed to read inner StreamTag inside E2EE relay stream");
                    return;
                }
                Err(_) => {
                    debug!("timed out reading inner StreamTag inside E2EE relay stream");
                    return;
                }
            };

        let peer_a = PeerCertIdentity {
            dev_pk: verified_a.dev_pk,
            device_id: verified_a.device_id,
        };
        let uid_snap = snapshot_user_id(&local_user_id);

        match inner_tag {
            StreamTag::ControlChat => {
                dispatch_control_stream(
                    e2ee_send,
                    e2ee_recv,
                    peer_a,
                    uid_snap,
                    local_device_id,
                    &profile_snap,
                    policy.as_ref(),
                    control_handler.as_deref(),
                    &events_tx,
                )
                .await;
            }
            StreamTag::FileTransfer => {
                let file_cfg_snap = file_cfg
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_else(|e| e.into_inner().clone());
                dispatch_file_stream(
                    e2ee_send,
                    e2ee_recv,
                    peer_a.device_id,
                    &discovery,
                    &file_cfg_snap,
                    &events_tx,
                )
                .await;
            }
            StreamTag::Ephemeral => {
                if let Some(handler) = ephemeral_handler.as_deref()
                    && let Err(err) =
                        accept_ephemeral_stream(e2ee_send, e2ee_recv, peer_a, handler).await
                {
                    debug!(%err, "relayed Stream 0x04 ephemeral stream ended with error");
                }
            }
            StreamTag::Pairing => {
                if let Some(handler) = pairing_handler.as_deref()
                    && let Err(err) = accept_pairing_stream(e2ee_send, e2ee_recv, handler).await
                {
                    debug!(%err, "relayed Stream 0x05 pairing stream ended with error");
                }
            }
            StreamTag::RelayTunnel => {
                warn!("rejected nested StreamTag::RelayTunnel inside E2EE relay stream (TTL=1)");
            }
        }
        return;
    }

    // Case 2: We are Bridge B! Validate policy, mTLS src_device_id, concurrency, and direct target C.
    if !relay_runtime.is_enabled()
        || !has_capability(profile_snap.capability_flags, CAP_ALLOW_RELAY)
    {
        relay_runtime.record_rejection();
        let _ = send_relay_reject(&mut a_send, RelayRejectReason::RelayDisabled).await;
        return;
    }

    if header.src_device_id != peer_mtls.device_id {
        relay_runtime.record_rejection();
        warn!(
            claimed = %short_did_hex(&header.src_device_id),
            mtls = %short_did_hex(&peer_mtls.device_id),
            "rejected Stream 0x03 RelayHeader with forged src_device_id != mTLS identity"
        );
        let _ = send_relay_reject(&mut a_send, RelayRejectReason::SourceIdentityMismatch).await;
        return;
    }

    let Some(_permit) = relay_runtime.try_acquire_permit() else {
        relay_runtime.record_rejection();
        warn!(
            max = relay_runtime.config().max_relay_streams,
            "rejected Stream 0x03 relay request: max_relay_streams limit reached"
        );
        let _ = send_relay_reject(&mut a_send, RelayRejectReason::StreamLimitReached).await;
        return;
    };

    // Strict TTL=1 forwarding: only relay to directly discovered neighbors (never chain bridges).
    let Some(target_peer) = discovery.get_peer(&header.target_device_id) else {
        relay_runtime.record_rejection();
        let _ = send_relay_reject(&mut a_send, RelayRejectReason::TargetUnreachable).await;
        return;
    };

    let (c_conn, _) = match tokio::time::timeout(
        RELAY_HANDSHAKE_TIMEOUT,
        get_or_connect_pooled(
            &quic,
            &conn_pool,
            &rtt_cache,
            target_peer.device_id,
            target_peer.quic_addr,
            Some(target_peer.dev_pk),
        ),
    )
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => {
            warn!(target = %short_did_hex(&target_peer.device_id), %err, "bridge failed dialing target C");
            relay_runtime.record_rejection();
            let _ = send_relay_reject(&mut a_send, RelayRejectReason::TargetUnreachable).await;
            return;
        }
        Err(_) => {
            warn!(target = %short_did_hex(&target_peer.device_id), "bridge timed out dialing target C");
            relay_runtime.record_rejection();
            let _ = send_relay_reject(&mut a_send, RelayRejectReason::TargetUnreachable).await;
            return;
        }
    };

    let (mut c_send, mut c_recv) =
        match tokio::time::timeout(RELAY_HANDSHAKE_TIMEOUT, c_conn.open_bi()).await {
            Ok(Ok(pair)) => pair,
            Err(_) | Ok(Err(_)) => {
                evict_pooled_connection(&conn_pool, &target_peer.device_id).await;
                // Retry once with a fresh connection in case the pooled connection had just closed.
                match tokio::time::timeout(
                    RELAY_HANDSHAKE_TIMEOUT,
                    get_or_connect_pooled(
                        &quic,
                        &conn_pool,
                        &rtt_cache,
                        target_peer.device_id,
                        target_peer.quic_addr,
                        Some(target_peer.dev_pk),
                    ),
                )
                .await
                {
                    Ok(Ok((fresh_conn, _))) => {
                        match tokio::time::timeout(RELAY_HANDSHAKE_TIMEOUT, fresh_conn.open_bi())
                            .await
                        {
                            Ok(Ok(pair)) => pair,
                            _ => {
                                relay_runtime.record_rejection();
                                let _ = send_relay_reject(
                                    &mut a_send,
                                    RelayRejectReason::TargetUnreachable,
                                )
                                .await;
                                return;
                            }
                        }
                    }
                    _ => {
                        debug!("bridge failed re-dialing target C after stale pooled stream");
                        relay_runtime.record_rejection();
                        let _ =
                            send_relay_reject(&mut a_send, RelayRejectReason::TargetUnreachable)
                                .await;
                        return;
                    }
                }
            }
        };

    let fwd_ok = tokio::time::timeout(RELAY_HANDSHAKE_TIMEOUT, async {
        write_stream_tag(&mut c_send, StreamTag::RelayTunnel).await?;
        write_frame(&mut c_send, &header, MAX_RELAY_HANDSHAKE_FRAME_BYTES).await
    })
    .await;
    if !matches!(fwd_ok, Ok(Ok(()))) {
        evict_pooled_connection(&conn_pool, &target_peer.device_id).await;
        relay_runtime.record_rejection();
        let _ = send_relay_reject(&mut a_send, RelayRejectReason::TargetUnreachable).await;
        return;
    }

    match tokio::time::timeout(
        RELAY_HANDSHAKE_TIMEOUT,
        read_frame::<_, RelayAck>(&mut c_recv, MAX_RELAY_HANDSHAKE_FRAME_BYTES),
    )
    .await
    {
        Ok(Ok(Some(RelayAck::Accepted))) => {}
        Ok(Ok(Some(RelayAck::Rejected(reason)))) => {
            relay_runtime.record_rejection();
            let _ = send_relay_reject(&mut a_send, reason).await;
            return;
        }
        _ => {
            evict_pooled_connection(&conn_pool, &target_peer.device_id).await;
            relay_runtime.record_rejection();
            let _ = send_relay_reject(&mut a_send, RelayRejectReason::TargetUnreachable).await;
            return;
        }
    }

    match tokio::time::timeout(
        RELAY_HANDSHAKE_TIMEOUT,
        write_frame(
            &mut a_send,
            &RelayAck::Accepted,
            MAX_RELAY_HANDSHAKE_FRAME_BYTES,
        ),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            debug!(%err, "bridge failed sending RelayAck::Accepted to initiator A");
            let _ = c_send.reset(quinn::VarInt::from_u32(1));
            return;
        }
        Err(_) => {
            debug!("bridge timed out sending RelayAck::Accepted to initiator A");
            let _ = c_send.reset(quinn::VarInt::from_u32(1));
            return;
        }
    }

    // Zero-disk memory-only throttled bidirectional pipe with idle timeout.
    let res = pipe_zero_disk_streams(
        QuicBiStream::new(a_send, a_recv),
        QuicBiStream::new(c_send, c_recv),
        &relay_runtime,
    )
    .await;

    match res {
        Ok((a_to_c, c_to_a)) => {
            debug!(
                src = %short_did_hex(&header.src_device_id),
                dst = %short_did_hex(&header.target_device_id),
                a_to_c,
                c_to_a,
                "completed zero-disk Stream 0x03 relay tunnel"
            );
        }
        Err(NetError::RelayIdleTimeout) => {
            debug!(
                src = %short_did_hex(&header.src_device_id),
                dst = %short_did_hex(&header.target_device_id),
                "terminated idle Stream 0x03 relay tunnel"
            );
        }
        Err(err) => {
            debug!(%err, "Stream 0x03 relay tunnel ended");
        }
    }
}

async fn send_relay_reject(
    send: &mut quinn::SendStream,
    reason: RelayRejectReason,
) -> Result<(), NetError> {
    let _ = write_frame(
        send,
        &RelayAck::Rejected(reason),
        MAX_RELAY_HANDSHAKE_FRAME_BYTES,
    )
    .await;
    let _ = send.finish();
    Ok(())
}

fn is_terminal_app_error(err: &NetError) -> bool {
    matches!(
        err,
        NetError::HandshakeRejected(_)
            | NetError::TransferRejected { .. }
            | NetError::TransferPaused { .. }
            | NetError::TransferCanceled { .. }
    )
}

fn short_did_hex(did: &DeviceId) -> String {
    let hex = blake3::Hash::from(*did).to_hex();
    hex[..12].to_string()
}
