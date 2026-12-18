//! Comprehensive Session 4 integration test suite for `lm-net`:
//! - Single-machine 3-node (A - B - C) simulated-subnet cross-segment discovery via TTL=1 `BridgeGossip`
//! - Concurrent E2EE chat (Stream `0x01`) + multi-MB file (Stream `0x02`) over independent Stream `0x03`
//!   logic streams (zero HoL blocking)
//! - Strict verification of ZERO disk writes on bridge node B
//! - Shared token-bucket `ThrottledStream` bandwidth capping on bridge node B
//! - Security & resource controls: mTLS `src_device_id` spoofing rejection, `max_relay_streams`
//!   enforcement, and idle timeout cleanup
//! - Multi-bridge smart load selection and seamless failover on active bridge failure
//! - Network-change and sleep/wake self-healing events.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use lm_crypto::{DeviceKeypair, UserKeypair, derive_network_hash, hash_reader_whole};
use lm_net::{
    DirectNetNode, DiscoveryConfig, DiscoveryEvent, FileReceiveConfig, LocalControlProfile,
    MAX_RELAY_HANDSHAKE_FRAME_BYTES, NetEvent, NetNodeConfig, NetworkHealReason, NicFilterConfig,
    NicSnapshot, PhysicalNic, RelayConfig, Route, RouteEvent, SendFileRequest, SimulatedSubnet,
    enumerate_physical_nics, read_frame, write_frame, write_stream_tag,
};
use lm_proto::{
    CAP_DEFAULT_DESKTOP, ChatMessage, DeviceCert, DeviceType, HashBytes, MessageKind,
    PresenceStatus, RelayAck, RelayHeader, RelayRejectReason, StreamTag,
};
use lm_storage::Storage;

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

fn test_bind_ip() -> Ipv4Addr {
    enumerate_physical_nics(&NicFilterConfig::default())
        .ok()
        .and_then(|snap| snap.nics.first().map(|n| n.ip))
        .unwrap_or(Ipv4Addr::LOCALHOST)
}

fn build_simulated_node_config(
    id: &TestIdentity,
    display_name: &str,
    network_hash: HashBytes,
    file_cfg: FileReceiveConfig,
    simulated_subnets: Vec<SimulatedSubnet>,
    relay_cfg: RelayConfig,
) -> NetNodeConfig {
    let bind_ip = test_bind_ip();
    let mut disc = DiscoveryConfig::new(
        id.user_kp.user_id(),
        display_name,
        &id.cert.device_name,
        0,
        network_hash,
    );
    disc.discovery_port = 0;
    disc.simulated_subnets = simulated_subnets;
    disc.simulated_bind_ip = Some(bind_ip);
    disc.beacon_interval = Duration::from_millis(120);
    disc.gossip_interval = Duration::from_millis(150);
    disc.burst_delays = vec![Duration::from_millis(40), Duration::from_millis(80)];
    disc.peer_offline_timeout = Duration::from_secs(10);
    disc.gossip_peer_timeout = Duration::from_secs(15);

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
    cfg.relay = relay_cfg;
    cfg
}

fn write_deterministic_file(path: &Path, size_bytes: usize) -> HashBytes {
    let mut file = File::create(path).expect("create test file");
    let mut remaining = size_bytes;
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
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

/// Recursively snapshots every file's `(len, mtime)` under `root` to prove ZERO disk writes.
fn snapshot_dir_tree(root: &Path) -> BTreeMap<PathBuf, (u64, Option<SystemTime>)> {
    let mut out = BTreeMap::new();
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(meta) = entry.metadata() {
                    let rel = p.strip_prefix(root).unwrap_or(&p).to_path_buf();
                    if meta.is_dir() {
                        walk(&p, root, out);
                    } else {
                        out.insert(rel, (meta.len(), meta.modified().ok()));
                    }
                }
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn make_chat(sender: &TestIdentity, content: &str) -> ChatMessage {
    ChatMessage {
        msg_id: ulid::Ulid::new().to_string(),
        conv_id: "dm:relay-test".to_string(),
        group_id: None,
        sender_uid: sender.user_kp.user_id(),
        sender_did: sender.dev_kp.device_id(),
        msg_type: MessageKind::Text,
        content: content.to_string(),
        reply_to_id: None,
        mentions: Vec::new(),
        mention_all: false,
        is_auto_reply: false,
        created_at_ms: 1_700_000_001_000,
    }
}

/// Wires an ephemeral UDP port pair so A<->B share simulated subnet 1 and B<->C share subnet 2
/// with ZERO direct packets between A and C.
fn allocate_ephemeral_udp_port(bind_ip: Ipv4Addr) -> (u16, SocketAddr) {
    let sock = std::net::UdpSocket::bind(SocketAddr::new(IpAddr::V4(bind_ip), 0))
        .expect("probe ephemeral udp port");
    let addr = sock.local_addr().expect("probe local addr");
    (addr.port(), addr)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_node_a_b_c_cross_subnet_discovery_e2ee_chat_large_file_zero_disk_and_throttle() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let dir_a = TestDir::new("abc-node-a");
    let dir_b = TestDir::new("abc-node-b");
    let dir_c = TestDir::new("abc-node-c");

    let id_a = TestIdentity::generate("Wired-Desk-A");
    let id_b = TestIdentity::generate("DualNic-Bridge-B");
    let id_c = TestIdentity::generate("Wifi-Phone-C");

    let net_hash = derive_network_hash("session4-abc-e2e");
    let bind_ip = test_bind_ip();

    let subnet1_net = Ipv4Addr::new(192, 168, 1, 0);
    let subnet2_net = Ipv4Addr::new(10, 10, 0, 0);
    let mask = Ipv4Addr::new(255, 255, 255, 0);

    // Reserve non-colliding UDP discovery ports for A (subnet 1), B (subnet 1 & 2), C (subnet 2).
    let (port_a_s1, addr_a_s1) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b_s1, addr_b_s1) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b_s2, addr_b_s2) = allocate_ephemeral_udp_port(bind_ip);
    let (port_c_s2, addr_c_s2) = allocate_ephemeral_udp_port(bind_ip);

    // Node B (Dual-Homed Bridge): subnet 1 <-> A, subnet 2 <-> C; rate limit = 2 MiB/s.
    let storage_b = Storage::open(dir_b.path()).expect("open B storage");
    let file_cfg_b =
        FileReceiveConfig::new(storage_b.layout().default_recv_files_dir()).with_storage(storage_b);
    let relay_cfg_b = RelayConfig {
        enabled: true,
        max_relay_streams: 64,
        max_relay_bytes_per_sec: 2 * 1024 * 1024, // 2 MiB/s shared token bucket
        idle_timeout: Duration::from_secs(30),
        load_override: None,
    };
    let node_b = DirectNetNode::start(
        Arc::clone(&id_b.dev_kp),
        build_simulated_node_config(
            &id_b,
            "Bridge-B",
            net_hash,
            file_cfg_b,
            vec![
                SimulatedSubnet::with_port("sim:wired", subnet1_net, mask, port_b_s1)
                    .with_targets(vec![addr_a_s1]),
                SimulatedSubnet::with_port("sim:wifi", subnet2_net, mask, port_b_s2)
                    .with_targets(vec![addr_c_s2]),
            ],
            relay_cfg_b,
        ),
    )
    .await
    .expect("start Bridge B");
    assert!(node_b.nic_snapshot().is_bridge);

    // Node A (Subnet 1 ONLY -> talks only to B's subnet-1 port).
    let node_a = DirectNetNode::start(
        Arc::clone(&id_a.dev_kp),
        build_simulated_node_config(
            &id_a,
            "Alice-Wired",
            net_hash,
            FileReceiveConfig::new(dir_a.path()),
            vec![
                SimulatedSubnet::with_port("sim:wired", subnet1_net, mask, port_a_s1)
                    .with_targets(vec![addr_b_s1]),
            ],
            RelayConfig::default(),
        ),
    )
    .await
    .expect("start Node A");
    assert!(!node_a.nic_snapshot().is_bridge);

    // Node C (Subnet 2 ONLY -> talks only to B's subnet-2 port).
    let storage_c = Storage::open(dir_c.path()).expect("open C storage");
    let file_cfg_c =
        FileReceiveConfig::new(storage_c.layout().default_recv_files_dir()).with_storage(storage_c);
    let node_c = DirectNetNode::start(
        Arc::clone(&id_c.dev_kp),
        build_simulated_node_config(
            &id_c,
            "Charlie-WiFi",
            net_hash,
            file_cfg_c,
            vec![
                SimulatedSubnet::with_port("sim:wifi", subnet2_net, mask, port_c_s2)
                    .with_targets(vec![addr_b_s2]),
            ],
            RelayConfig::default(),
        ),
    )
    .await
    .expect("start Node C");
    assert!(!node_c.nic_snapshot().is_bridge);

    let mut rx_a = node_a.subscribe();
    let mut rx_c = node_c.subscribe();

    let did_a = id_a.dev_kp.device_id();
    let did_b = id_b.dev_kp.device_id();
    let did_c = id_c.dev_kp.device_id();

    // 1. Wait for A to discover C via B's TTL=1 BridgeGossip (and C to discover A).
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(route_ac) = node_a.resolve_route(&did_c)
                && let Some(route_ca) = node_c.resolve_route(&did_a)
                && route_ac.route.is_relayed()
                && route_ca.route.is_relayed()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("timed out waiting for cross-subnet BridgeGossip discovery");

    // Confirm strict subnet isolation: A and C NEVER have direct peer entries for each other.
    assert!(node_a.get_peer(&did_c).is_none());
    assert!(node_c.get_peer(&did_a).is_none());
    assert!(matches!(
        node_a.resolve_route(&did_c).unwrap().route,
        Route::Relayed { bridge_id, .. } if bridge_id == did_b
    ));

    // Snapshot Bridge B's entire directory tree BEFORE relaying any chat or file!
    let b_disk_before = snapshot_dir_tree(dir_b.path());

    // 2. Send E2EE chat A -> B -> C and C -> B -> A.
    let chat_ac = make_chat(&id_a, "你好 Charlie！这是跨网段 E2EE 加密消息。");
    let ack_ac = node_a
        .send_chat_to_peer(did_c, chat_ac.clone())
        .await
        .expect("E2EE chat A->B->C should succeed");
    assert_eq!(ack_ac.msg_id, chat_ac.msg_id);
    assert_eq!(ack_ac.receiver_did, did_c);

    let got_c = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::ChatReceived {
                peer_device_id,
                message,
                ..
            }) = rx_c.recv().await
            {
                return (peer_device_id, message);
            }
        }
    })
    .await
    .expect("C timed out waiting for E2EE chat");
    assert_eq!(got_c.0, did_a);
    assert_eq!(got_c.1.content, chat_ac.content);

    let chat_ca = make_chat(&id_c, "收到 Alice！Wi-Fi 手机端已解密确认。");
    let ack_ca = node_c
        .send_chat_to_peer(did_a, chat_ca.clone())
        .await
        .expect("E2EE chat C->B->A should succeed");
    assert_eq!(ack_ca.receiver_did, did_a);

    let got_a = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::ChatReceived {
                peer_device_id,
                message,
                ..
            }) = rx_a.recv().await
            {
                return (peer_device_id, message);
            }
        }
    })
    .await
    .expect("A timed out waiting for E2EE reply");
    assert_eq!(got_a.0, did_c);
    assert_eq!(got_a.1.content, chat_ca.content);

    // 3. Send a 4 MiB file A -> B -> C under B's 2 MiB/s token bucket CONCURRENTLY with an
    //    independent E2EE chat message (proving no Head-of-Line blocking + rate limit works!).
    let src_file = dir_a.path().join("masterplan_v4.cad");
    let total_size = 4 * 1024 * 1024usize;
    let expected_hash = write_deterministic_file(&src_file, total_size);
    let mut req = SendFileRequest::from_path(&src_file).expect("file req");
    req.chunk_size = 256 * 1024;

    let node_a = Arc::new(node_a);
    let node_a_chat = Arc::clone(&node_a);
    let concurrent_chat = make_chat(&id_a, "大文件传输中并行发送的独立逻辑流聊天！");

    let started = Instant::now();
    let file_fut = node_a.send_file_to_peer(did_c, req, |_| {});
    let chat_fut = async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        node_a_chat.send_chat_to_peer(did_c, concurrent_chat).await
    };

    let (send_res, concurrent_ack) = tokio::join!(file_fut, chat_fut);
    let elapsed = started.elapsed();

    let send_res = send_res.expect("relayed E2EE file transfer should succeed");
    let concurrent_ack = concurrent_ack.expect("concurrent E2EE chat during file transfer failed");
    assert_eq!(concurrent_ack.receiver_did, did_c);
    assert_eq!(send_res.total_size, total_size as u64);
    assert_eq!(send_res.blake3_file_hash, expected_hash);

    // 4 MiB at 2 MiB/s (with 200 KiB burst) must take ~1.9s; verify >= 1.4s to prove throttling.
    assert!(
        elapsed >= Duration::from_millis(1400),
        "4 MiB relayed under 2 MiB/s cap completed too fast ({elapsed:?}) — ThrottledStream not active!"
    );

    // Wait for C's FileReceived event and independently verify whole-file BLAKE3 on disk.
    let recv_res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(NetEvent::FileReceived {
                peer_device_id,
                result,
            }) = rx_c.recv().await
            {
                assert_eq!(peer_device_id, did_a);
                return result;
            }
        }
    })
    .await
    .expect("C timed out waiting for FileReceived");

    assert_eq!(recv_res.total_size, total_size as u64);
    let f = File::open(&recv_res.final_path).expect("open received file on C");
    let (disk_len, disk_hash) = hash_reader_whole(BufReader::new(f)).expect("hash received file");
    assert_eq!(disk_len, total_size as u64);
    assert_eq!(disk_hash, expected_hash);

    // 4. Verify Bridge B wrote ZERO files/bytes to disk!
    // Give bridge tasks a moment to tear down cleanly.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let b_disk_after = snapshot_dir_tree(dir_b.path());
    assert_eq!(
        b_disk_before, b_disk_after,
        "Bridge B MUST NOT write any files or bytes to disk while relaying!"
    );

    let b_stats = node_b.relay_stats();
    assert_eq!(b_stats.active_streams, 0);
    assert!(b_stats.total_streams_served >= 4);
    assert!(b_stats.total_bytes_relayed >= total_size as u64);

    Arc::try_unwrap(node_a)
        .ok()
        .expect("unique A")
        .shutdown()
        .await;
    node_b.shutdown().await;
    node_c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relay_security_source_spoof_stream_limit_and_idle_timeout() {
    let dir_a = TestDir::new("sec-a");
    let dir_b = TestDir::new("sec-b");
    let dir_c = TestDir::new("sec-c");

    let id_a = TestIdentity::generate("Sec-A");
    let id_b = TestIdentity::generate("Sec-B");
    let id_c = TestIdentity::generate("Sec-C");
    let net_hash = derive_network_hash("sec-relay");
    let bind_ip = test_bind_ip();

    let subnet1 = Ipv4Addr::new(192, 168, 10, 0);
    let subnet2 = Ipv4Addr::new(10, 20, 0, 0);
    let mask = Ipv4Addr::new(255, 255, 255, 0);

    let (port_a, addr_a) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b1, addr_b1) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b2, addr_b2) = allocate_ephemeral_udp_port(bind_ip);
    let (port_c, addr_c) = allocate_ephemeral_udp_port(bind_ip);

    // Bridge B with max_relay_streams = 1 and short 250ms idle timeout.
    let node_b = DirectNetNode::start(
        Arc::clone(&id_b.dev_kp),
        build_simulated_node_config(
            &id_b,
            "Sec-Bridge",
            net_hash,
            FileReceiveConfig::new(dir_b.path()),
            vec![
                SimulatedSubnet::with_port("s1", subnet1, mask, port_b1).with_targets(vec![addr_a]),
                SimulatedSubnet::with_port("s2", subnet2, mask, port_b2).with_targets(vec![addr_c]),
            ],
            RelayConfig {
                enabled: true,
                max_relay_streams: 1,
                max_relay_bytes_per_sec: 0,
                idle_timeout: Duration::from_millis(250),
                load_override: None,
            },
        ),
    )
    .await
    .expect("start B");

    let node_a = DirectNetNode::start(
        Arc::clone(&id_a.dev_kp),
        build_simulated_node_config(
            &id_a,
            "Sec-A",
            net_hash,
            FileReceiveConfig::new(dir_a.path()),
            vec![
                SimulatedSubnet::with_port("s1", subnet1, mask, port_a).with_targets(vec![addr_b1]),
            ],
            RelayConfig::default(),
        ),
    )
    .await
    .expect("start A");

    let node_c = DirectNetNode::start(
        Arc::clone(&id_c.dev_kp),
        build_simulated_node_config(
            &id_c,
            "Sec-C",
            net_hash,
            FileReceiveConfig::new(dir_c.path()),
            vec![
                SimulatedSubnet::with_port("s2", subnet2, mask, port_c).with_targets(vec![addr_b2]),
            ],
            RelayConfig::default(),
        ),
    )
    .await
    .expect("start C");

    let did_c = id_c.dev_kp.device_id();

    // Wait until B discovers C directly.
    tokio::time::timeout(Duration::from_secs(4), async {
        while node_b.get_peer(&did_c).is_none() {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("B did not discover C");

    let (conn_ab, _) = node_a
        .connect_peer(node_b.quic_addr(), Some(id_b.dev_kp.public_key()))
        .await
        .expect("connect A->B");

    // 1. Spoofed src_device_id != mTLS peer identity MUST be rejected with SourceIdentityMismatch.
    {
        let (mut s, mut r) = conn_ab.open_bi().await.unwrap();
        write_stream_tag(&mut s, StreamTag::RelayTunnel)
            .await
            .unwrap();
        let spoofed = RelayHeader {
            target_device_id: did_c,
            src_device_id: [0xEE; 32],
        };
        write_frame(&mut s, &spoofed, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
            .await
            .unwrap();
        let ack: RelayAck = read_frame(&mut r, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ack,
            RelayAck::Rejected(RelayRejectReason::SourceIdentityMismatch)
        );
    }

    // 2. Open 1 valid Stream 0x03 (occupies the sole permit since max_relay_streams == 1),
    //    then immediately attempt a 2nd concurrent Stream 0x03 -> MUST get StreamLimitReached.
    let (_hold_s, mut hold_r) = conn_ab.open_bi().await.unwrap();
    {
        let mut hold_s = _hold_s;
        write_stream_tag(&mut hold_s, StreamTag::RelayTunnel)
            .await
            .unwrap();
        let valid_hdr = RelayHeader {
            target_device_id: did_c,
            src_device_id: id_a.dev_kp.device_id(),
        };
        write_frame(&mut hold_s, &valid_hdr, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
            .await
            .unwrap();
        let ack1: RelayAck = read_frame(&mut hold_r, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ack1, RelayAck::Accepted);

        // Attempt 2nd concurrent relay stream while 1st is held open.
        let (mut s2, mut r2) = conn_ab.open_bi().await.unwrap();
        write_stream_tag(&mut s2, StreamTag::RelayTunnel)
            .await
            .unwrap();
        write_frame(&mut s2, &valid_hdr, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
            .await
            .unwrap();
        let ack2: RelayAck = read_frame(&mut r2, MAX_RELAY_HANDSHAKE_FRAME_BYTES)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ack2,
            RelayAck::Rejected(RelayRejectReason::StreamLimitReached)
        );

        // 3. Leave 1st stream idle past 250ms -> bridge MUST terminate it on idle timeout and
        //    release the permit!
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if node_b.relay_stats().idle_timeouts >= 1
                    && node_b.relay_stats().active_streams == 0
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("timed out waiting for bridge idle timeout to release relay permit");
        drop(hold_s);
    }

    node_a.shutdown().await;
    node_b.shutdown().await;
    node_c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_bridge_smart_load_selection_and_seamless_failover() {
    let dir_a = TestDir::new("mb-a");
    let dir_b1 = TestDir::new("mb-b1");
    let dir_b2 = TestDir::new("mb-b2");
    let dir_c = TestDir::new("mb-c");

    let id_a = TestIdentity::generate("MB-A");
    let id_b1 = TestIdentity::generate("MB-B1-Busy");
    let id_b2 = TestIdentity::generate("MB-B2-Idle");
    let id_c = TestIdentity::generate("MB-C");

    let net_hash = derive_network_hash("multi-bridge");
    let bind_ip = test_bind_ip();

    let s1 = Ipv4Addr::new(192, 168, 50, 0);
    let s2 = Ipv4Addr::new(10, 50, 0, 0);
    let mask = Ipv4Addr::new(255, 255, 255, 0);

    let (port_a, addr_a) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b1_s1, addr_b1_s1) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b1_s2, addr_b1_s2) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b2_s1, addr_b2_s1) = allocate_ephemeral_udp_port(bind_ip);
    let (port_b2_s2, addr_b2_s2) = allocate_ephemeral_udp_port(bind_ip);
    let (port_c, addr_c) = allocate_ephemeral_udp_port(bind_ip);

    // Bridge B1: high load (80).
    let node_b1 = DirectNetNode::start(
        Arc::clone(&id_b1.dev_kp),
        build_simulated_node_config(
            &id_b1,
            "Bridge-B1-Busy",
            net_hash,
            FileReceiveConfig::new(dir_b1.path()),
            vec![
                SimulatedSubnet::with_port("s1", s1, mask, port_b1_s1).with_targets(vec![addr_a]),
                SimulatedSubnet::with_port("s2", s2, mask, port_b1_s2).with_targets(vec![addr_c]),
            ],
            RelayConfig {
                load_override: Some(80),
                ..RelayConfig::default()
            },
        ),
    )
    .await
    .expect("start B1");

    // Bridge B2: low load (5) -> MUST be preferred over B1!
    let node_b2 = DirectNetNode::start(
        Arc::clone(&id_b2.dev_kp),
        build_simulated_node_config(
            &id_b2,
            "Bridge-B2-Idle",
            net_hash,
            FileReceiveConfig::new(dir_b2.path()),
            vec![
                SimulatedSubnet::with_port("s1", s1, mask, port_b2_s1).with_targets(vec![addr_a]),
                SimulatedSubnet::with_port("s2", s2, mask, port_b2_s2).with_targets(vec![addr_c]),
            ],
            RelayConfig {
                load_override: Some(5),
                ..RelayConfig::default()
            },
        ),
    )
    .await
    .expect("start B2");

    let node_a = DirectNetNode::start(
        Arc::clone(&id_a.dev_kp),
        build_simulated_node_config(
            &id_a,
            "Node-A",
            net_hash,
            FileReceiveConfig::new(dir_a.path()),
            vec![
                SimulatedSubnet::with_port("s1", s1, mask, port_a)
                    .with_targets(vec![addr_b1_s1, addr_b2_s1]),
            ],
            RelayConfig::default(),
        ),
    )
    .await
    .expect("start A");

    let node_c = DirectNetNode::start(
        Arc::clone(&id_c.dev_kp),
        build_simulated_node_config(
            &id_c,
            "Node-C",
            net_hash,
            FileReceiveConfig::new(dir_c.path()),
            vec![
                SimulatedSubnet::with_port("s2", s2, mask, port_c)
                    .with_targets(vec![addr_b1_s2, addr_b2_s2]),
            ],
            RelayConfig::default(),
        ),
    )
    .await
    .expect("start C");

    let did_b1 = id_b1.dev_kp.device_id();
    let did_b2 = id_b2.dev_kp.device_id();
    let did_c = id_c.dev_kp.device_id();

    // Wait until A has BOTH B2 (primary) and B1 (backup) in its RouteTable for C.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(pr) = node_a.resolve_route(&did_c)
                && matches!(pr.route, Route::Relayed { bridge_id, .. } if bridge_id == did_b2)
                && pr.backup_bridges.iter().any(|b| b.bridge_id == did_b1)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("A did not converge on low-load B2 with B1 backup");

    // 1. First chat MUST route through idle bridge B2.
    let ack1 = node_a
        .send_chat_to_peer(did_c, make_chat(&id_a, "via-idle-b2"))
        .await
        .expect("chat via B2 should succeed");
    assert_eq!(ack1.receiver_did, did_c);
    assert_eq!(node_b2.relay_stats().total_streams_served, 1);
    assert_eq!(node_b1.relay_stats().total_streams_served, 0);

    // 2. Kill B2 immediately -> A must seamlessly fail over to backup bridge B1!
    node_b2.shutdown().await;

    let ack2 = node_a
        .send_chat_to_peer(did_c, make_chat(&id_a, "failover-via-b1"))
        .await
        .expect("seamless bridge failover to B1 should succeed");
    assert_eq!(ack2.receiver_did, did_c);
    assert_eq!(node_b1.relay_stats().total_streams_served, 1);
    assert!(matches!(
        node_a.resolve_route(&did_c).unwrap().route,
        Route::Relayed { bridge_id, .. } if bridge_id == did_b1
    ));

    node_a.shutdown().await;
    node_b1.shutdown().await;
    node_c.shutdown().await;
}

#[tokio::test]
async fn network_topology_change_and_sleep_wake_trigger_self_healing() {
    let dir = TestDir::new("heal-node");
    let id = TestIdentity::generate("Laptop-Heal");
    let net_hash = derive_network_hash("heal-test");
    let bind_ip = test_bind_ip();

    let single_nic = NicSnapshot {
        nics: vec![PhysicalNic {
            name: "Wi-Fi".to_string(),
            ip: bind_ip,
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            network: Ipv4Addr::new(10, 10, 0, 0),
            broadcast: Ipv4Addr::new(10, 10, 0, 255),
            prefix_len: 24,
        }],
        is_bridge: false,
    };

    let mut disc = DiscoveryConfig::new(
        id.user_kp.user_id(),
        "Laptop",
        &id.cert.device_name,
        0,
        net_hash,
    );
    disc.discovery_port = 0;
    disc.override_nic_snapshot = Some(single_nic);
    disc.beacon_interval = Duration::from_secs(30);

    let profile = LocalControlProfile {
        app_version: "0.1.0".to_string(),
        network_hash: net_hash,
        device_cert: id.cert.clone(),
        capability_flags: CAP_DEFAULT_DESKTOP,
        presence: PresenceStatus::Online,
        profile_version: 1,
    };
    let mut cfg = NetNodeConfig::new(disc, profile, FileReceiveConfig::new(dir.path()));
    cfg.bind_ip = bind_ip;
    cfg.quic_port = 0;
    cfg.quic_auto_increment = false;

    let node = DirectNetNode::start(Arc::clone(&id.dev_kp), cfg)
        .await
        .expect("start heal node");
    let mut rx = node.subscribe();
    assert!(!node.nic_snapshot().is_bridge);

    // 1. Simulate plugging in a second NIC (Ethernet + Wi-Fi) -> flips is_bridge to true.
    let dual_nic = NicSnapshot {
        nics: vec![
            PhysicalNic {
                name: "Wi-Fi".to_string(),
                ip: bind_ip,
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                network: Ipv4Addr::new(10, 10, 0, 0),
                broadcast: Ipv4Addr::new(10, 10, 0, 255),
                prefix_len: 24,
            },
            PhysicalNic {
                name: "Ethernet".to_string(),
                ip: Ipv4Addr::new(192, 168, 1, 55),
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                network: Ipv4Addr::new(192, 168, 1, 0),
                broadcast: Ipv4Addr::new(192, 168, 1, 255),
                prefix_len: 24,
            },
        ],
        is_bridge: true,
    };
    node.apply_nic_snapshot_for_heal(dual_nic, NetworkHealReason::InterfacesChanged);

    let heal_ev = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::Discovery(DiscoveryEvent::NetworkTopologyChanged {
                nic_snapshot,
                reason,
            })) = rx.recv().await
            {
                return (nic_snapshot, reason);
            }
        }
    })
    .await
    .expect("timed out waiting for InterfacesChanged heal event");
    assert_eq!(heal_ev.1, NetworkHealReason::InterfacesChanged);
    assert!(heal_ev.0.is_bridge);
    assert!(node.nic_snapshot().is_bridge);

    // 2. Simulate OS resume from sleep/hibernation -> emits SystemWake self-heal event.
    node.notify_system_wake();
    let wake_ev = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(NetEvent::Discovery(DiscoveryEvent::NetworkTopologyChanged {
                reason, ..
            })) = rx.recv().await
            {
                return reason;
            }
        }
    })
    .await
    .expect("timed out waiting for SystemWake heal event");
    assert_eq!(wake_ev, NetworkHealReason::SystemWake);

    // Sanity check unused import suppression & RouteEvent accessibility.
    let _: Option<RouteEvent> = None;

    node.shutdown().await;
}
