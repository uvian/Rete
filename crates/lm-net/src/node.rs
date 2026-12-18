//! High-level direct-LAN `DirectNetNode` combining multi-NIC UDP discovery, QUIC mTLS
//! endpoint, and incoming Stream `0x01` (Control/Chat) + Stream `0x02` (Resumable File) dispatch.
//!
//! Intentionally scoped to Session 3 (single-segment direct transport). `BridgeGossip` and
//! Stream `0x03` zero-disk E2EE relay are deferred to Session 4.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use lm_crypto::DeviceKeypair;
use lm_proto::{
    ChatMessage, ControlFrame, DEFAULT_QUIC_PORT, DeliveryAck, DeviceId, PublicKeyBytes, StreamTag,
    UserId,
};
use quinn::Connection;
use tokio::sync::{broadcast, watch};
use tracing::{debug, info, warn};

use crate::NetError;
use crate::discovery::{
    DiscoveredPeer, DiscoveryConfig, DiscoveryEvent, DiscoveryService, now_unix_ms,
};
use crate::framing::read_stream_tag;
use crate::nic::NicSnapshot;
use crate::quic::QuicTransport;
use crate::stream_control::{
    AllowAllPolicy, HandshakePolicy, LocalControlProfile, accept_control_stream,
    open_control_stream,
};
use crate::stream_file::{
    FileReceiveConfig, FileReceiveResult, FileSendResult, SendFileRequest, TransferProgress,
    accept_file_transfer, send_file,
};
use crate::tls::{DeviceTlsIdentity, PeerCertIdentity, peer_identity_from_connection};

/// Configuration for spinning up a Session 3 [`DirectNetNode`].
pub struct NetNodeConfig {
    pub bind_ip: Ipv4Addr,
    pub quic_port: u16,
    pub quic_auto_increment: bool,
    pub discovery: DiscoveryConfig,
    pub local_profile: LocalControlProfile,
    pub file_receive: FileReceiveConfig,
    pub handshake_policy: Arc<dyn HandshakePolicy>,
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
        }
    }
}

/// High-level events surfaced by [`DirectNetNode`] to `cli-node` (Session 3) and `lm-core` (Session 5).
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

/// Running direct-LAN networking node (Discovery + QUIC mTLS + Streams `0x01` & `0x02`).
pub struct DirectNetNode {
    discovery: Arc<DiscoveryService>,
    quic: QuicTransport,
    local_profile: Arc<LocalControlProfile>,
    local_user_id: UserId,
    local_device_id: DeviceId,
    events_tx: broadcast::Sender<NetEvent>,
    shutdown_tx: watch::Sender<bool>,
    accept_task: Option<tokio::task::JoinHandle<()>>,
    discovery_bridge_task: Option<tokio::task::JoinHandle<()>>,
}

impl DirectNetNode {
    /// Starts the QUIC mTLS endpoint and multi-NIC UDP discovery service.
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
        let local_user_id = config.discovery.user_id;
        let local_device_id = device_keypair.device_id();

        let discovery = Arc::new(DiscoveryService::start(device_keypair, config.discovery).await?);
        let local_profile = Arc::new(config.local_profile);
        let file_receive = Arc::new(config.file_receive);
        let handshake_policy = config.handshake_policy;

        let (events_tx, _) = broadcast::channel(256);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        // Forward discovery events onto the unified NetEvent stream.
        let mut disc_rx = discovery.subscribe();
        let events_for_disc = events_tx.clone();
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

        // Incoming QUIC connection accept & Stream 0x01 / 0x02 dispatch loop.
        let quic_accept = quic.clone();
        let discovery_accept = Arc::clone(&discovery);
        let profile_accept = Arc::clone(&local_profile);
        let file_cfg_accept = Arc::clone(&file_receive);
        let policy_accept = Arc::clone(&handshake_policy);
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
                        let discovery_conn = Arc::clone(&discovery_accept);
                        let profile_conn = Arc::clone(&profile_accept);
                        let file_cfg_conn = Arc::clone(&file_cfg_accept);
                        let policy_conn = Arc::clone(&policy_accept);
                        let events_conn = events_accept.clone();
                        tokio::spawn(async move {
                            handle_incoming_connection(
                                incoming,
                                local_user_id,
                                local_device_id,
                                discovery_conn,
                                profile_conn,
                                file_cfg_conn,
                                policy_conn,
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
            "DirectNetNode started"
        );

        Ok(Self {
            discovery,
            quic,
            local_profile,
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

    pub fn local_user_id(&self) -> UserId {
        self.local_user_id
    }

    pub fn local_device_id(&self) -> DeviceId {
        self.local_device_id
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

    pub fn trigger_discovery_burst(&self) {
        self.discovery.trigger_burst();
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

    /// Sends a single text/chat message over Stream `0x01` and awaits its `DeliveryAck`.
    pub async fn send_chat_message(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        msg: ChatMessage,
    ) -> Result<DeliveryAck, NetError> {
        let (conn, peer_mtls) = self.connect_peer(addr, expected_dev_pk).await?;
        let mut ctrl = open_control_stream(&conn, peer_mtls, &self.local_profile).await?;
        let ack = ctrl.send_chat_and_wait_ack(msg).await?;
        let _ = ctrl.finish();
        Ok(ack)
    }

    /// Sends a file over Stream `0x02` with full resumable `.part` and instant-match support.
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
        send_file(&conn, req, on_progress).await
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

#[allow(clippy::too_many_arguments)]
async fn handle_incoming_connection(
    incoming: quinn::Incoming,
    local_user_id: UserId,
    local_device_id: DeviceId,
    discovery: Arc<DiscoveryService>,
    local_profile: Arc<LocalControlProfile>,
    file_cfg: Arc<FileReceiveConfig>,
    policy: Arc<dyn HandshakePolicy>,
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

        let discovery_stream = Arc::clone(&discovery);
        let profile_stream = Arc::clone(&local_profile);
        let file_cfg_stream = Arc::clone(&file_cfg);
        let policy_stream = Arc::clone(&policy);
        let events_stream = events_tx.clone();
        let peer_did_hex_stream = peer_did_hex.clone();

        tokio::spawn(async move {
            let tag = match read_stream_tag(&mut recv).await {
                Ok(t) => t,
                Err(err) => {
                    debug!(%err, "failed to read StreamTag from incoming QUIC stream");
                    return;
                }
            };

            match tag {
                StreamTag::ControlChat => {
                    let mut ctrl = match accept_control_stream(
                        send,
                        recv,
                        peer_mtls,
                        &profile_stream,
                        policy_stream.as_ref(),
                    )
                    .await
                    {
                        Ok(c) => c,
                        Err(err) => {
                            warn!(%err, "Stream 0x01 control handshake rejected or failed");
                            return;
                        }
                    };
                    let peer_user_id = ctrl.peer().peer_user_id;
                    let peer_device_id = ctrl.peer().peer_device_id;

                    while let Ok(Some(frame)) = ctrl.recv_frame().await {
                        match frame {
                            ControlFrame::ChatMessage(msg) => {
                                let ack = DeliveryAck {
                                    msg_id: msg.msg_id.clone(),
                                    receiver_uid: local_user_id,
                                    receiver_did: local_device_id,
                                    delivered_at_ms: now_unix_ms(),
                                };
                                if let Err(err) =
                                    ctrl.send_frame(&ControlFrame::DeliveryAck(ack)).await
                                {
                                    debug!(%err, "failed sending DeliveryAck on Stream 0x01");
                                    break;
                                }
                                let _ = events_stream.send(NetEvent::ChatReceived {
                                    peer_user_id,
                                    peer_device_id,
                                    message: msg,
                                });
                            }
                            other => {
                                let _ = events_stream.send(NetEvent::ControlFrameReceived {
                                    peer_user_id,
                                    peer_device_id,
                                    frame: other,
                                });
                            }
                        }
                    }
                }
                StreamTag::FileTransfer => {
                    let sender_name = discovery_stream
                        .get_peer(&peer_mtls.device_id)
                        .map(|p| p.display_name)
                        .unwrap_or_else(|| peer_did_hex_stream.chars().take(12).collect());
                    let events_prog = events_stream.clone();
                    match accept_file_transfer(
                        send,
                        recv,
                        &sender_name,
                        &peer_did_hex_stream,
                        &file_cfg_stream,
                        move |progress| {
                            let _ = events_prog.send(NetEvent::FileProgress(progress));
                        },
                    )
                    .await
                    {
                        Ok(result) => {
                            let _ = events_stream.send(NetEvent::FileReceived {
                                peer_device_id: peer_mtls.device_id,
                                result,
                            });
                        }
                        Err(err) => {
                            warn!(%err, "Stream 0x02 incoming file transfer ended with error");
                            let _ = events_stream.send(NetEvent::FileFailed {
                                peer_device_id: peer_mtls.device_id,
                                reason: err.to_string(),
                            });
                        }
                    }
                }
                other => {
                    // Stream 0x03 (RelayTunnel) is deferred to Session 4; 0x04/0x05 to Session 5.
                    warn!(
                        ?other,
                        "rejecting unsupported StreamTag on direct transport"
                    );
                    let _ = send.reset(quinn::VarInt::from_u32(404));
                    let _ = recv.stop(quinn::VarInt::from_u32(404));
                }
            }
        });
    }
}
