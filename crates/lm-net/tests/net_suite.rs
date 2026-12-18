//! Comprehensive integration test suite for `lm-net` (Session 3 acceptance gates):
//! - Multi-NIC UDP `DiscoveryBeacon` discovery, first-packet verification, and offline timeout
//! - QUIC mTLS Ed25519 SPKI authentication and MITM key-pinning rejection
//! - Stream `0x01` Control & Chat mutual `DeviceCert` handshake, messaging, and `network_hash` isolation
//! - Stream `0x02` resumable `.part` transfer across mid-flight abort + storage/node restart,
//!   verified instant-match deduplication, `DiskFull` pre-check rejection, unsafe path rejection,
//!   and 0-byte empty file handling.

use std::fs::File;
use std::io::{BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use lm_crypto::{DeviceKeypair, UserKeypair, derive_network_hash, hash_reader_whole};
use lm_net::{
    DirectNetNode, DiscoveryConfig, DiscoveryEvent, FileReceiveConfig, LocalControlProfile,
    NetError, NetEvent, NetNodeConfig, NicFilterConfig, NicSnapshot, PhysicalNic, SendFileRequest,
    enumerate_physical_nics, write_stream_tag,
};
use lm_proto::{
    CAP_DEFAULT_DESKTOP, ChatMessage, DeviceCert, DeviceType, FileRejectReason,
    HandshakeRejectReason, HashBytes, MessageKind, PresenceStatus, StreamTag,
};
use lm_storage::{Storage, TransferState, part_path_for};
use tokio::sync::Notify;

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let base = if cfg!(windows) && Path::new("D:\\").exists() {
            PathBuf::from("D:\\LimesData\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-test-tmp")
        };
        let path = base.join(format!("{label}-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&path).expect("create test temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct TestIdentity {
    user_kp: UserKeypair,
    dev_kp: Arc<DeviceKeypair>,
    cert: DeviceCert,
}

impl TestIdentity {
    fn generate(device_name: &str) -> Self {
        let user_kp = UserKeypair::generate();
        let dev_kp = Arc::new(DeviceKeypair::generate());
        let cert = user_kp
            .issue_device_cert(
                dev_kp.public_key(),
                dev_kp.dh_public_key(),
                device_name.to_string(),
                DeviceType::Desktop,
                1_700_000_000_000,
            )
            .expect("issue cert");
        Self {
            user_kp,
            dev_kp,
            cert,
        }
    }
}

/// Selects a real local physical IPv4 interface when available (avoiding Windows TUN/proxy
/// drivers that intercept `127.0.0.1` UDP flows), falling back to `127.0.0.1` in isolated CI.
fn test_nic_and_ip() -> (Ipv4Addr, NicSnapshot) {
    if let Ok(snap) = enumerate_physical_nics(&NicFilterConfig::default())
        && let Some(first) = snap.nics.first().cloned()
    {
        let ip = first.ip;
        return (
            ip,
            NicSnapshot {
                nics: vec![first],
                is_bridge: false,
            },
        );
    }
    (
        Ipv4Addr::LOCALHOST,
        NicSnapshot {
            nics: vec![PhysicalNic {
                name: "Loopback-Test".to_string(),
                ip: Ipv4Addr::LOCALHOST,
                netmask: Ipv4Addr::new(255, 0, 0, 0),
                network: Ipv4Addr::new(127, 0, 0, 0),
                broadcast: Ipv4Addr::new(127, 255, 255, 255),
                prefix_len: 8,
            }],
            is_bridge: false,
        },
    )
}

fn build_node_config(
    id: &TestIdentity,
    display_name: &str,
    network_hash: HashBytes,
    file_cfg: FileReceiveConfig,
    extra_beacon_targets: Vec<SocketAddr>,
    beacon_interval: Duration,
    offline_timeout: Duration,
) -> NetNodeConfig {
    let (bind_ip, nic_snap) = test_nic_and_ip();
    let mut disc = DiscoveryConfig::new(
        id.user_kp.user_id(),
        display_name,
        &id.cert.device_name,
        0,
        network_hash,
    );
    disc.discovery_port = 0;
    disc.override_nic_snapshot = Some(nic_snap);
    disc.extra_beacon_targets = extra_beacon_targets;
    disc.beacon_interval = beacon_interval;
    disc.burst_delays = vec![Duration::from_millis(50), Duration::from_millis(100)];
    disc.peer_offline_timeout = offline_timeout;

    let profile = LocalControlProfile {
        app_version: "0.1.0".to_string(),
        network_hash,
        device_cert: id.cert.clone(),
        capability_flags: CAP_DEFAULT_DESKTOP,
        presence: PresenceStatus::Online,
        profile_version: 1,
    };

    let mut cfg = NetNodeConfig::new(disc, profile, file_cfg);
    cfg.bind_ip = bind_ip;
    cfg.quic_port = 0;
    cfg.quic_auto_increment = false;
    cfg
}

fn write_deterministic_file(path: &Path, size_bytes: usize) -> HashBytes {
    let mut file = File::create(path).expect("create test file");
    let mut remaining = size_bytes;
    let mut state: u64 = 0x517c_c1b7_2722_0a95;
    let mut buf = vec![0u8; 64 * 1024];

    while remaining > 0 {
        let chunk = remaining.min(buf.len());
        for slot in buf[..chunk].chunks_mut(8) {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let bytes = state.to_le_bytes();
            slot.copy_from_slice(&bytes[..slot.len()]);
        }
        file.write_all(&buf[..chunk]).expect("write test bytes");
        remaining -= chunk;
    }
    file.sync_all().expect("sync test file");
    drop(file);

    let f = File::open(path).expect("reopen test file");
    let (actual_len, hash) = hash_reader_whole(BufReader::new(f)).expect("hash test file");
    assert_eq!(actual_len, size_bytes as u64);
    hash
}

#[tokio::test]
async fn udp_discovery_end_to_end_and_offline_timeout() {
    let dir_a = TestDir::new("disc-a");
    let dir_b = TestDir::new("disc-b");
    let id_a = TestIdentity::generate("Desk-A");
    let id_b = TestIdentity::generate("Desk-B");
    let net_hash = derive_network_hash("disc-e2e");

    // Start Node A on an ephemeral UDP discovery port.
    let cfg_a = build_node_config(
        &id_a,
        "Alice",
        net_hash,
        FileReceiveConfig::new(dir_a.path()),
        Vec::new(),
        Duration::from_millis(120),
        Duration::from_millis(450),
    );
    let node_a = DirectNetNode::start(Arc::clone(&id_a.dev_kp), cfg_a)
        .await
        .expect("start node A");
    let mut rx_a = node_a.subscribe();
    let disc_addr_a = SocketAddr::new(
        IpAddr::V4(test_nic_and_ip().0),
        node_a.discovery_addr().port(),
    );

    // Start Node B targeting Node A's ephemeral discovery port.
    let cfg_b = build_node_config(
        &id_b,
        "Bob",
        net_hash,
        FileReceiveConfig::new(dir_b.path()),
        vec![disc_addr_a],
        Duration::from_millis(120),
        Duration::from_millis(450),
    );
    let node_b = DirectNetNode::start(Arc::clone(&id_b.dev_kp), cfg_b)
        .await
        .expect("start node B");
    let expected_b_quic_port = node_b.quic_addr().port();

    // Node A must discover Node B via verified UDP DiscoveryBeacon.
    let discovered = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::Discovery(DiscoveryEvent::PeerDiscovered(peer))) = rx_a.recv().await
            {
                return peer;
            }
        }
    })
    .await
    .expect("timed out waiting for PeerDiscovered");

    assert_eq!(discovered.display_name, "Bob");
    assert_eq!(discovered.device_id, id_b.dev_kp.device_id());
    assert_eq!(discovered.dev_pk, id_b.dev_kp.public_key());
    assert_eq!(discovered.quic_addr.port(), expected_b_quic_port);

    // Shut down Node B and confirm Node A expires it after peer_offline_timeout.
    node_b.shutdown().await;

    let offline_did = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::Discovery(DiscoveryEvent::PeerOffline { device_id, .. })) =
                rx_a.recv().await
            {
                return device_id;
            }
        }
    })
    .await
    .expect("timed out waiting for PeerOffline");

    assert_eq!(offline_did, id_b.dev_kp.device_id());
    assert!(node_a.peers().is_empty());

    node_a.shutdown().await;
}

#[tokio::test]
async fn quic_mtls_pins_ed25519_key_and_rejects_mitm() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let dir_a = TestDir::new("mtls-a");
    let dir_b = TestDir::new("mtls-b");
    let id_a = TestIdentity::generate("Client-A");
    let id_b = TestIdentity::generate("Server-B");
    let decoy_kp = DeviceKeypair::generate();
    let net_hash = derive_network_hash("");

    let node_a = DirectNetNode::start(
        Arc::clone(&id_a.dev_kp),
        build_node_config(
            &id_a,
            "Alice",
            net_hash,
            FileReceiveConfig::new(dir_a.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start A");

    let node_b = DirectNetNode::start(
        Arc::clone(&id_b.dev_kp),
        build_node_config(
            &id_b,
            "Bob",
            net_hash,
            FileReceiveConfig::new(dir_b.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start B");

    // 1. Pinned to the real Ed25519 key succeeds.
    let (_conn, peer_id) = node_a
        .connect_peer(node_b.quic_addr(), Some(id_b.dev_kp.public_key()))
        .await
        .expect("mTLS connect with matching key should succeed");
    assert_eq!(peer_id.dev_pk, id_b.dev_kp.public_key());
    assert_eq!(peer_id.device_id, id_b.dev_kp.device_id());

    // 2. Pinned to a different Ed25519 key must fail during TLS 1.3 handshake (MITM blocked).
    let mitm_err = node_a
        .connect_peer(node_b.quic_addr(), Some(decoy_kp.public_key()))
        .await
        .expect_err("mTLS connect with mismatched key must fail");
    assert!(
        matches!(mitm_err, NetError::QuicConnection(_)),
        "expected QUIC TLS rejection, got {mitm_err:?}"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
}

#[tokio::test]
async fn stream_0x01_chat_network_isolation_and_stream_0x03_rejected() {
    let dir_a = TestDir::new("chat-a");
    let dir_b = TestDir::new("chat-b");
    let dir_c = TestDir::new("chat-c");

    let id_a = TestIdentity::generate("Desk-A");
    let id_b = TestIdentity::generate("Desk-B");
    let id_c = TestIdentity::generate("Desk-C");

    let team_alpha = derive_network_hash("team-alpha");
    let team_beta = derive_network_hash("team-beta");

    let node_a = DirectNetNode::start(
        Arc::clone(&id_a.dev_kp),
        build_node_config(
            &id_a,
            "Alice",
            team_alpha,
            FileReceiveConfig::new(dir_a.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start A");

    let node_b = DirectNetNode::start(
        Arc::clone(&id_b.dev_kp),
        build_node_config(
            &id_b,
            "Bob",
            team_alpha,
            FileReceiveConfig::new(dir_b.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start B");
    let mut rx_b = node_b.subscribe();

    let node_c = DirectNetNode::start(
        Arc::clone(&id_c.dev_kp),
        build_node_config(
            &id_c,
            "Charlie",
            team_beta,
            FileReceiveConfig::new(dir_c.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start C");

    // 1. Same team_alpha sends Stream 0x01 ChatMessage and receives DeliveryAck.
    let msg = ChatMessage {
        msg_id: ulid::Ulid::new().to_string(),
        conv_id: "dm:bob".to_string(),
        group_id: None,
        sender_uid: id_a.user_kp.user_id(),
        sender_did: id_a.dev_kp.device_id(),
        msg_type: MessageKind::Text,
        content: "你好 Bob！控规总图 v3 已经准备好。".to_string(),
        reply_to_id: None,
        mentions: Vec::new(),
        mention_all: false,
        is_auto_reply: false,
        created_at_ms: 1_700_000_000_123,
    };

    let ack = node_a
        .send_chat_message(
            node_b.quic_addr(),
            Some(id_b.dev_kp.public_key()),
            msg.clone(),
        )
        .await
        .expect("send chat over Stream 0x01");
    assert_eq!(ack.msg_id, msg.msg_id);
    assert_eq!(ack.receiver_uid, id_b.user_kp.user_id());
    assert_eq!(ack.receiver_did, id_b.dev_kp.device_id());

    let received = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::ChatReceived {
                peer_user_id,
                peer_device_id,
                message,
            }) = rx_b.recv().await
            {
                return (peer_user_id, peer_device_id, message);
            }
        }
    })
    .await
    .expect("timed out waiting for ChatReceived");
    assert_eq!(received.0, id_a.user_kp.user_id());
    assert_eq!(received.1, id_a.dev_kp.device_id());
    assert_eq!(received.2.content, msg.content);

    // 2. Different team_beta is rejected on Stream 0x01 with NetworkMismatch.
    let err = node_c
        .send_chat_message(
            node_b.quic_addr(),
            Some(id_b.dev_kp.public_key()),
            msg.clone(),
        )
        .await
        .expect_err("cross-team control handshake must fail");
    assert!(
        matches!(
            err,
            NetError::HandshakeRejected(Some(HandshakeRejectReason::NetworkMismatch))
        ),
        "expected NetworkMismatch, got {err:?}"
    );

    // 3. Unsupported StreamTag (0x04 Ephemeral, Session 5) is cleanly rejected without panicking.
    let (conn, _) = node_a
        .connect_peer(node_b.quic_addr(), Some(id_b.dev_kp.public_key()))
        .await
        .expect("connect");
    let (mut send, mut recv) = conn.open_bi().await.expect("open bi");
    write_stream_tag(&mut send, StreamTag::Ephemeral)
        .await
        .expect("write 0x04 tag");
    let mut probe = [0u8; 4];
    assert!(
        recv.read(&mut probe).await.is_err() || matches!(recv.read(&mut probe).await, Ok(None)),
        "node must cleanly reject unsupported StreamTag 0x04"
    );

    node_a.shutdown().await;
    node_b.shutdown().await;
    node_c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_0x02_resumable_abort_restart_and_instant_match() {
    let dir_sender = TestDir::new("ft-sender");
    let dir_receiver = TestDir::new("ft-receiver");

    let id_sender = TestIdentity::generate("Sender-PC");
    let id_receiver = TestIdentity::generate("Receiver-PC");
    let net_hash = derive_network_hash("");

    // Create an 8 MiB deterministic file split into 256 KiB chunks (32 chunks).
    let src_file = dir_sender.path().join("architecture_blueprint.dwg");
    let total_size = 8 * 1024 * 1024usize;
    let chunk_size: u32 = 256 * 1024;
    let expected_hash = write_deterministic_file(&src_file, total_size);
    let expected_hash_hex = blake3::Hash::from(expected_hash).to_hex().to_string();

    // --- Phase 1: Start transfer and violently abort the sender at ~50% ---
    let storage_r1 = Storage::open(dir_receiver.path()).expect("open receiver storage #1");
    let mut file_cfg_r1 = FileReceiveConfig::new(storage_r1.layout().default_recv_files_dir())
        .with_storage(storage_r1.clone());
    file_cfg_r1.checkpoint_interval_chunks = 2;

    let receiver_1 = DirectNetNode::start(
        Arc::clone(&id_receiver.dev_kp),
        build_node_config(
            &id_receiver,
            "Receiver",
            net_hash,
            file_cfg_r1,
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start receiver #1");
    let mut rx_r1 = receiver_1.subscribe();

    let sender_1 = DirectNetNode::start(
        Arc::clone(&id_sender.dev_kp),
        build_node_config(
            &id_sender,
            "Sender",
            net_hash,
            FileReceiveConfig::new(dir_sender.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start sender #1");

    let half_reached = Arc::new(Notify::new());
    let half_notified = Arc::new(AtomicBool::new(false));
    let half_reached_recv = Arc::clone(&half_reached);
    let half_notified_recv = Arc::clone(&half_notified);

    // Watch receiver progress until >= 4 MiB has been verified, then wait for FileFailed after kill.
    let recv_watcher = tokio::spawn(async move {
        let mut saw_failed = false;
        while let Ok(ev) = rx_r1.recv().await {
            match ev {
                NetEvent::FileProgress(prog)
                    if prog.transferred_bytes >= (total_size as u64 / 4)
                        && !half_notified_recv.swap(true, Ordering::SeqCst) =>
                {
                    half_reached_recv.notify_one();
                }
                NetEvent::FileFailed { .. } => {
                    saw_failed = true;
                    break;
                }
                _ => {}
            }
        }
        saw_failed
    });

    let (conn_1, _) = sender_1
        .connect_peer(
            receiver_1.quic_addr(),
            Some(id_receiver.dev_kp.public_key()),
        )
        .await
        .expect("connect sender #1");

    let mut req_1 = SendFileRequest::from_path(&src_file).expect("req #1");
    req_1.chunk_size = chunk_size;

    let conn_1_killer = conn_1.clone();
    let half_bytes = (total_size as u64) / 2;
    let aborted_sender = Arc::new(AtomicBool::new(false));
    let aborted_sender_cb = Arc::clone(&aborted_sender);
    let half_reached_sender = Arc::clone(&half_reached);

    let send_task = tokio::spawn(async move {
        lm_net::send_file(&conn_1, req_1, move |prog| {
            // Once sender reaches 50%, block briefly until receiver has persisted >= 25%
            // (so `.part` + bitmap are guaranteed non-empty), then abruptly kill the connection.
            if prog.transferred_bytes >= half_bytes
                && !aborted_sender_cb.swap(true, Ordering::SeqCst)
            {
                let killer = conn_1_killer.clone();
                let wait_recv = Arc::clone(&half_reached_sender);
                tokio::spawn(async move {
                    let _ =
                        tokio::time::timeout(Duration::from_secs(5), wait_recv.notified()).await;
                    killer.close(quinn::VarInt::from_u32(99), b"simulated crash");
                });
                // Briefly stall the sender callback so chunks 50%..100% aren't flushed before kill.
                std::thread::sleep(Duration::from_millis(80));
            }
        })
        .await
    });

    let saw_failed = tokio::time::timeout(Duration::from_secs(10), recv_watcher)
        .await
        .expect("timed out waiting for receiver FileFailed")
        .expect("join recv_watcher");
    assert!(
        saw_failed,
        "receiver should emit FileFailed and persist Paused state"
    );
    let first_attempt = send_task.await.expect("join send task");
    assert!(
        first_attempt.is_err(),
        "aborted transfer must not report success"
    );

    sender_1.shutdown().await;
    receiver_1.shutdown().await;

    // Verify `.part` exists on disk, NO final file exists yet, and SQLite recorded resumable bitmap.
    let resumable = storage_r1
        .find_resumable_transfer(expected_hash_hex.clone(), total_size as u64, chunk_size)
        .await
        .expect("query resumable")
        .expect("expected resumable FileTransferRecord after 50% abort");
    assert_eq!(resumable.state, TransferState::Paused);
    assert!(resumable.transferred >= (total_size as u64 / 4));
    assert!(resumable.transferred < total_size as u64);
    let partial_final = PathBuf::from(&resumable.local_path);
    assert!(
        !partial_final.exists(),
        "incomplete file must never be finalized on disk"
    );
    assert!(
        part_path_for(&partial_final).is_file(),
        ".part file must exist for resumption"
    );
    drop(storage_r1);

    // --- Phase 2: Reopen storage & restart both nodes, resume transfer to completion ---
    let storage_r2 = Storage::open(dir_receiver.path()).expect("reopen receiver storage #2");
    let file_cfg_r2 = FileReceiveConfig::new(storage_r2.layout().default_recv_files_dir())
        .with_storage(storage_r2.clone());

    let receiver_2 = DirectNetNode::start(
        Arc::clone(&id_receiver.dev_kp),
        build_node_config(
            &id_receiver,
            "Receiver",
            net_hash,
            file_cfg_r2,
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start receiver #2");
    let mut rx_r2 = receiver_2.subscribe();

    let sender_2 = DirectNetNode::start(
        Arc::clone(&id_sender.dev_kp),
        build_node_config(
            &id_sender,
            "Sender",
            net_hash,
            FileReceiveConfig::new(dir_sender.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start sender #2");

    let mut req_2 = SendFileRequest::from_path(&src_file).expect("req #2");
    req_2.chunk_size = chunk_size;
    let progress_calls = Arc::new(AtomicU64::new(0));
    let progress_calls_cb = Arc::clone(&progress_calls);

    let send_res = sender_2
        .send_file(
            receiver_2.quic_addr(),
            Some(id_receiver.dev_kp.public_key()),
            req_2,
            move |_| {
                progress_calls_cb.fetch_add(1, Ordering::Relaxed);
            },
        )
        .await
        .expect("resumed send_file must succeed");

    assert!(!send_res.instant_matched);
    assert_eq!(send_res.total_size, total_size as u64);
    assert!(
        send_res.resumed_bytes >= (total_size as u64 / 4),
        "expected >= 25% resumed bytes, got {}",
        send_res.resumed_bytes
    );
    assert!(
        send_res.bytes_sent < total_size as u64,
        "resumed transfer must skip already-verified chunks (sent {} of {})",
        send_res.bytes_sent,
        total_size
    );
    assert_eq!(
        send_res.resumed_bytes + send_res.bytes_sent,
        total_size as u64
    );
    assert!(progress_calls.load(Ordering::Relaxed) > 0);

    let recv_res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(NetEvent::FileReceived { result, .. }) = rx_r2.recv().await {
                return result;
            }
        }
    })
    .await
    .expect("timed out waiting for FileReceived");

    assert_eq!(recv_res.final_path, partial_final);
    assert!(recv_res.final_path.is_file());
    assert!(
        !part_path_for(&recv_res.final_path).exists(),
        ".part file must be atomically renamed away after completion"
    );

    // Independently verify whole-file BLAKE3 of the received file on disk.
    let rf = File::open(&recv_res.final_path).expect("open finalized file");
    let (disk_len, disk_hash) = hash_reader_whole(BufReader::new(rf)).expect("hash finalized file");
    assert_eq!(disk_len, total_size as u64);
    assert_eq!(disk_hash, expected_hash);

    // --- Phase 3: Re-sending the exact same file triggers verified instant-match ---
    let mut req_3 = SendFileRequest::from_path(&src_file).expect("req #3");
    req_3.chunk_size = chunk_size;
    let instant_res = sender_2
        .send_file(
            receiver_2.quic_addr(),
            Some(id_receiver.dev_kp.public_key()),
            req_3,
            |_| {},
        )
        .await
        .expect("instant-match send should succeed");
    assert!(instant_res.instant_matched);
    assert_eq!(instant_res.bytes_sent, 0);
    assert_eq!(instant_res.resumed_bytes, total_size as u64);

    let instant_recv = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(NetEvent::FileReceived { result, .. }) = rx_r2.recv().await {
                return result;
            }
        }
    })
    .await
    .expect("timed out waiting for instant-match FileReceived");
    assert!(instant_recv.instant_matched);
    assert_ne!(
        instant_recv.final_path, recv_res.final_path,
        "duplicate filename must allocate unique ' (1)' path without overwriting"
    );
    let f2 = File::open(&instant_recv.final_path).expect("open instant copy");
    let (_, hash2) = hash_reader_whole(BufReader::new(f2)).expect("hash instant copy");
    assert_eq!(hash2, expected_hash);

    sender_2.shutdown().await;
    receiver_2.shutdown().await;
}

#[tokio::test]
async fn stream_0x02_rejects_disk_full_unsafe_path_and_handles_zero_byte_file() {
    let dir_sender = TestDir::new("ft-edge-s");
    let dir_receiver = TestDir::new("ft-edge-r");

    let id_sender = TestIdentity::generate("Edge-Sender");
    let id_receiver = TestIdentity::generate("Edge-Receiver");
    let net_hash = derive_network_hash("");

    // 1. Disk-full pre-check rejection (simulated 400 MiB available < 512 MiB reserve).
    let mut low_disk_cfg = FileReceiveConfig::new(dir_receiver.path());
    low_disk_cfg.override_available_disk_bytes = Some(400 * 1024 * 1024);

    let receiver_low = DirectNetNode::start(
        Arc::clone(&id_receiver.dev_kp),
        build_node_config(
            &id_receiver,
            "LowDisk",
            net_hash,
            low_disk_cfg,
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start low-disk receiver");

    let sender = DirectNetNode::start(
        Arc::clone(&id_sender.dev_kp),
        build_node_config(
            &id_sender,
            "Sender",
            net_hash,
            FileReceiveConfig::new(dir_sender.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start sender");

    let sample = dir_sender.path().join("sample.bin");
    write_deterministic_file(&sample, 1024 * 64);

    let req_disk = SendFileRequest::from_path(&sample).expect("req disk");
    let err = sender
        .send_file(
            receiver_low.quic_addr(),
            Some(id_receiver.dev_kp.public_key()),
            req_disk,
            |_| {},
        )
        .await
        .expect_err("receiver below 512 MiB reserve must reject with DiskFull");
    assert!(
        matches!(
            err,
            NetError::TransferRejected {
                reason: FileRejectReason::DiskFull,
                ..
            }
        ),
        "expected DiskFull rejection, got {err:?}"
    );
    receiver_low.shutdown().await;

    // 2. Unsafe traversal rel_path rejected with InvalidPath; 0-byte file succeeds cleanly.
    let receiver_ok = DirectNetNode::start(
        Arc::clone(&id_receiver.dev_kp),
        build_node_config(
            &id_receiver,
            "NormalReceiver",
            net_hash,
            FileReceiveConfig::new(dir_receiver.path()),
            Vec::new(),
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
    )
    .await
    .expect("start normal receiver");
    let mut rx_ok = receiver_ok.subscribe();

    let mut evil_req = SendFileRequest::from_path(&sample).expect("req evil");
    evil_req.rel_path = "../../Windows/System32/evil.dll".to_string();
    let path_err = sender
        .send_file(
            receiver_ok.quic_addr(),
            Some(id_receiver.dev_kp.public_key()),
            evil_req,
            |_| {},
        )
        .await
        .expect_err("traversal path must be rejected");
    assert!(
        matches!(
            path_err,
            NetError::TransferRejected {
                reason: FileRejectReason::InvalidPath,
                ..
            }
        ),
        "expected InvalidPath rejection, got {path_err:?}"
    );

    let empty_file = dir_sender.path().join("empty.txt");
    let empty_hash = write_deterministic_file(&empty_file, 0);
    let empty_req = SendFileRequest::from_path(&empty_file).expect("req empty");
    let empty_send = sender
        .send_file(
            receiver_ok.quic_addr(),
            Some(id_receiver.dev_kp.public_key()),
            empty_req,
            |_| {},
        )
        .await
        .expect("0-byte file transfer should succeed");
    assert_eq!(empty_send.total_size, 0);
    assert_eq!(empty_send.blake3_file_hash, empty_hash);

    let empty_recv = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(NetEvent::FileReceived { result, .. }) = rx_ok.recv().await {
                return result;
            }
        }
    })
    .await
    .expect("timed out waiting for empty FileReceived");
    assert_eq!(empty_recv.total_size, 0);
    assert_eq!(std::fs::metadata(&empty_recv.final_path).unwrap().len(), 0);

    sender.shutdown().await;
    receiver_ok.shutdown().await;
}
