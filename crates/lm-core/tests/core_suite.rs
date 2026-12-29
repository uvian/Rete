//! End-to-end Session 5 integration test suite for `lm-core`.
//!
//! Covers all frozen requirements from `docs/02-protocol-and-relay-spec.md`,
//! `docs/03-storage-and-schema.md`, and `docs/05-roadmap-and-milestones.md`:
//! 1. Stream `0x05` one-time QR pairing (`DeviceCert`-only, no `user_sk` export), replay rejection,
//!    same-account incremental sync, and strict same-account Stream `0x04` clipboard isolation.
//! 2. Cross-subnet QR pairing through a dual-homed Stream `0x03` E2EE relay bridge.
//! 3. DM offline Outbox automatic redelivery + pre-synced `offline_notice` banner.
//! 4. Decentralized group chat, offline member catch-up, pinned group announcement & read receipts.
//! 5. Group-less batch broadcast of messages and files.
//! 6. Folder streaming send queue, 512 MiB disk-free-space guard (`DiskFull`), and desktop
//!    large-file manual confirmation threshold (`pending_manual` -> Accept / Save As / Decline).
//! 7. Single-chat & group-chat `ReadReceipt`, 15s Nudge sender & receiver rate-limiting, and
//!    `DoNotDisturb` presence silencing.
//! 8. Team passphrase (`network_hash`) isolation, local blocklist (`is_blocked`), and device revocation.
//! 9. Away/Busy automatic reply with 600s cooldown and strict anti-loop (`is_auto_reply`).
//! 10. Client App Lock Argon2id password, background continuity while locked, and 24-char one-time
//!     recovery code reset & rotation without touching chat history.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use lm_core::{
    AutoReplyConfig, BroadcastStatus, CoreConfig, CoreError, CoreEvent, LimesCore, SELF_CONV_ID,
    dm_conv_id, group_conv_id, id_to_hex,
};
use lm_crypto::blake3_hash;
use lm_net::{NetError, NicFilterConfig, SimulatedSubnet, enumerate_physical_nics};
use lm_proto::{
    ClipboardPayload, ClipboardSync, ControlFrame, DeviceId, DeviceType, EphemeralFrame,
    FileRejectReason, HandshakeRejectReason, NudgeAckStatus, NudgeFrame, PresenceStatus, UserId,
};
use lm_storage::{MessageStatus, TransferState};
use tokio::sync::broadcast;
use tokio::time::{Instant, sleep};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-core-tests")
        };
        let path = base.join(format!("{label}-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Selects a real local physical IPv4 interface when available (avoiding Windows TUN/proxy
/// drivers that intercept `127.0.0.1` UDP flows), falling back to `127.0.0.1` in isolated CI.
fn test_bind_ip() -> Ipv4Addr {
    enumerate_physical_nics(&NicFilterConfig::default())
        .ok()
        .and_then(|snap| snap.nics.first().map(|n| n.ip))
        .unwrap_or(Ipv4Addr::LOCALHOST)
}

fn fast_loopback_config(
    data_dir: &Path,
    name: &str,
    device_name: &str,
    device_type: DeviceType,
    subnet: SimulatedSubnet,
) -> CoreConfig {
    let bind_ip = test_bind_ip();
    let mut cfg = match device_type {
        DeviceType::Desktop => CoreConfig::desktop(data_dir, name, device_name),
        DeviceType::Android => CoreConfig::android(data_dir, name, device_name),
    };
    cfg.bind_ip = bind_ip;
    cfg.quic_port = 0;
    cfg.quic_auto_increment = false;
    cfg.discovery_port = 0;
    cfg.simulated_subnets = vec![subnet];
    cfg.simulated_bind_ip = Some(bind_ip);
    cfg.beacon_interval = Duration::from_millis(120);
    cfg.gossip_interval = Duration::from_millis(150);
    cfg.burst_delays = vec![Duration::from_millis(30), Duration::from_millis(60)];
    cfg.peer_offline_timeout = Duration::from_secs(5);
    cfg.gossip_peer_timeout = Duration::from_secs(6);
    cfg.outbox_sweep_interval = Duration::from_millis(150);
    cfg.file_policy.chunk_size = 64 * 1024;
    cfg
}

async fn wait_until<F>(timeout: Duration, mut pred: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        sleep(Duration::from_millis(25)).await;
    }
    pred()
}

async fn wait_for_peer(node: &LimesCore, target_did: DeviceId, timeout: Duration) {
    let ok = wait_until(timeout, || {
        node.routes().iter().any(|r| r.device_id == target_did)
    })
    .await;
    assert!(ok, "timed out waiting for peer route");
}

async fn wait_for_user_online(node: &LimesCore, target_uid: UserId, timeout: Duration) {
    let ok = wait_until(timeout, || {
        !node.online_devices_for_user(target_uid).is_empty()
    })
    .await;
    assert!(ok, "timed out waiting for user to come online");
}

async fn wait_event<F, T>(rx: &mut broadcast::Receiver<CoreEvent>, timeout: Duration, mut f: F) -> T
where
    F: FnMut(CoreEvent) -> Option<T>,
{
    let deadline = Instant::now() + timeout;
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            panic!("timed out waiting for expected CoreEvent");
        }
        match tokio::time::timeout(rem, rx.recv()).await {
            Ok(Ok(ev)) => {
                if let Some(val) = f(ev) {
                    return val;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Err(broadcast::error::RecvError::Closed)) => {
                panic!("event channel closed unexpectedly")
            }
            Err(_) => panic!("timed out waiting for expected CoreEvent"),
        }
    }
}

fn reserve_free_udp_ports(count: usize) -> Vec<u16> {
    let bind_ip = test_bind_ip();
    let mut sockets = Vec::with_capacity(count);
    let mut ports = Vec::with_capacity(count);
    for _ in 0..count {
        let s = std::net::UdpSocket::bind((bind_ip, 0)).expect("bind ephemeral udp");
        ports.push(s.local_addr().expect("local_addr").port());
        sockets.push(s);
    }
    // Drop sockets so DiscoveryService can bind those exact ports immediately.
    drop(sockets);
    ports
}

type ClusterNodeSpec<'a> = (
    &'a Path,
    &'a str,
    &'a str,
    DeviceType,
    Box<dyn FnOnce(&mut CoreConfig)>,
);

async fn start_lan_cluster(specs: Vec<ClusterNodeSpec<'_>>) -> Vec<LimesCore> {
    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(specs.len());
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let mut nodes = Vec::with_capacity(specs.len());
    for (idx, (dir, name, dev_name, dev_type, custom)) in specs.into_iter().enumerate() {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "lan1",
            Ipv4Addr::new(192, 168, 20, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg = fast_loopback_config(dir, name, dev_name, dev_type, sub);
        custom(&mut cfg);
        let node = LimesCore::start(cfg).await.expect("start cluster node");
        nodes.push(node);
    }
    nodes
}

// ===========================================================================
// Test 1: QR Pairing (Stream 0x05, DeviceCert-only) + Same-Account Sync + Clipboard Isolation
// ===========================================================================

#[tokio::test]
async fn qr_pairing_same_account_sync_and_clipboard_security() {
    let dir_pc = TempDir::new("pair-pc");
    let dir_phone = TempDir::new("pair-phone");
    let dir_colleague = TempDir::new("pair-colleague");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_pc.path(),
            "ZhangSan",
            "Workstation",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_phone.path(),
            "UnpairedPhone",
            "Pixel-8",
            DeviceType::Android,
            Box::new(|_| {}),
        ),
        (
            dir_colleague.path(),
            "ColleagueLi",
            "Li-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;

    let colleague = nodes.pop().unwrap();
    let phone = nodes.pop().unwrap();
    let pc = nodes.pop().unwrap();

    wait_for_peer(&pc, colleague.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&colleague, pc.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc, phone.device_id(), Duration::from_secs(5)).await;

    // 1. Desktop PC creates historical notes & DM messages BEFORE pairing the phone.
    let note1 = pc
        .send_self_note("历史备忘录：明天上午提交总图".into(), None)
        .await
        .expect("self note 1");
    let note1_reply = pc
        .send_self_note(
            "补充：附带结构专业校审意见".into(),
            Some(note1.msg_id.clone()),
        )
        .await
        .expect("self note 1 reply");
    let stored_reply = pc
        .storage()
        .get_message(note1_reply.msg_id.clone())
        .await
        .expect("get self note reply")
        .expect("self note reply exists");
    assert_eq!(
        stored_reply.reply_to_id.as_deref(),
        Some(note1.msg_id.as_str())
    );
    let dm1 = pc
        .send_direct_message(colleague.user_id(), "你好李工，历史单聊消息".into(), None)
        .await
        .expect("dm 1");
    assert_eq!(dm1.delivered_devices, 1);
    assert!(pc.has_master_user_key());

    // 2. Desktop PC creates one-time QR payload (120s TTL) and Android phone scans it.
    let qr = pc.create_pairing_qr().await.expect("create qr");
    let pair_resp = phone.pair_with_qr(&qr).await.expect("phone pair_with_qr");
    assert_eq!(pair_resp.display_name, "ZhangSan");

    // Verify least-privilege rule: phone adopted ZhangSan's UserID, holds ONLY DeviceCert, NEVER user_sk!
    assert_eq!(phone.user_id(), pc.user_id());
    assert!(
        !phone.has_master_user_key(),
        "paired secondary device MUST NOT receive master user_sk"
    );
    assert!(matches!(
        phone.create_pairing_qr().await,
        Err(CoreError::NotPrimaryDevice)
    ));

    // Verify one-time secret invalidation: replaying the exact same QR fails immediately!
    let replay_err = colleague
        .pair_with_qr(&qr)
        .await
        .expect_err("replayed pairing QR must be rejected");
    assert!(matches!(replay_err, CoreError::PairingRejected(_)));

    // 3. Verify phone synced Desktop PC's historical self-notes and DM messages!
    let synced_ok = wait_until(Duration::from_secs(5), || {
        // Trigger check async below
        true
    })
    .await;
    assert!(synced_ok);

    // Explicitly run sync_same_account to ensure completion & test idempotency.
    let _ = phone.sync_with_own_device(pc.device_id()).await;
    let self_msgs = phone
        .storage()
        .list_messages(SELF_CONV_ID.to_string(), None, 20)
        .await
        .unwrap();
    assert!(
        self_msgs.iter().any(|m| m.msg_id == note1.msg_id),
        "phone should have synced PC's self note"
    );
    assert!(
        self_msgs.iter().any(|m| m.msg_id == note1_reply.msg_id
            && m.reply_to_id.as_deref() == Some(note1.msg_id.as_str())),
        "phone should have synced PC's self note reply_to_id"
    );

    let dm_msgs = phone
        .storage()
        .list_messages(dm_conv_id(&colleague.user_id()), None, 20)
        .await
        .unwrap();
    assert!(
        dm_msgs.iter().any(|m| m.msg_id == dm1.msg_id),
        "phone should have synced PC's DM history"
    );

    // Second sync must be 100% idempotent (0 duplicate inserts).
    let second_sync = phone
        .sync_with_own_device(pc.device_id())
        .await
        .expect("idempotent sync");
    assert_eq!(second_sync.messages_inserted, 0);

    // 4. Stream 0x04 ClipboardSync: allowed between verified own devices (PC -> Phone)...
    let mut phone_ev = phone.subscribe();
    let sent_own = pc
        .sync_clipboard(ClipboardPayload::Text("机密设计参数-42".into()))
        .await
        .expect("sync clipboard");
    assert!(sent_own >= 1);

    let clip_text = wait_event(&mut phone_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::ClipboardReceived {
            payload: ClipboardPayload::Text(t),
            ..
        } => Some(t),
        _ => None,
    })
    .await;
    assert_eq!(clip_text, "机密设计参数-42");

    // ...and STRICTLY REJECTED when sent by a different colleague account (Colleague -> PC)!
    let mut pc_ev = pc.subscribe();
    let forged = EphemeralFrame::ClipboardSync(ClipboardSync {
        sender_uid: pc.user_id(), // forged claim!
        sender_did: colleague.device_id(),
        payload: ClipboardPayload::Text("伪造剪贴板注入".into()),
        sent_at_ms: 1_700_000_000_000,
    });
    let _ = colleague
        .net()
        .unwrap()
        .send_ephemeral_to_peer(pc.device_id(), forged, false)
        .await;

    let unexpected = tokio::time::timeout(Duration::from_millis(400), async {
        loop {
            if let Ok(CoreEvent::ClipboardReceived { .. }) = pc_ev.recv().await {
                return true;
            }
        }
    })
    .await;
    assert!(
        unexpected.is_err(),
        "ClipboardSync from another UserID MUST be dropped"
    );

    pc.shutdown().await;
    phone.shutdown().await;
    colleague.shutdown().await;
}

// ===========================================================================
// Test 2: Cross-Subnet QR Pairing via Dual-Homed Bridge (Stream 0x03 E2EE + 0x05)
// ===========================================================================

#[tokio::test]
async fn cross_subnet_qr_pairing_via_relay_bridge() {
    let dir_a = TempDir::new("xpair-desktop");
    let dir_b = TempDir::new("xpair-bridge");
    let dir_c = TempDir::new("xpair-android");

    let ports = reserve_free_udp_ports(4);
    // Subnet 1 (Wired): A <-> B_nic1
    let p_a = ports[0];
    let p_b1 = ports[1];
    // Subnet 2 (Wi-Fi): B_nic2 <-> C
    let p_b2 = ports[2];
    let p_c = ports[3];

    let bind_ip = test_bind_ip();
    let addr_a = SocketAddr::new(IpAddr::V4(bind_ip), p_a);
    let addr_b1 = SocketAddr::new(IpAddr::V4(bind_ip), p_b1);
    let addr_b2 = SocketAddr::new(IpAddr::V4(bind_ip), p_b2);
    let addr_c = SocketAddr::new(IpAddr::V4(bind_ip), p_c);

    let sub_a = SimulatedSubnet::with_port(
        "wired",
        Ipv4Addr::new(192, 168, 1, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_a,
    )
    .with_targets(vec![addr_b1]);
    let sub_b1 = SimulatedSubnet::with_port(
        "wired",
        Ipv4Addr::new(192, 168, 1, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_b1,
    )
    .with_targets(vec![addr_a]);
    let sub_b2 = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 10, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_b2,
    )
    .with_targets(vec![addr_c]);
    let sub_c = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 10, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_c,
    )
    .with_targets(vec![addr_b2]);

    let cfg_a = fast_loopback_config(dir_a.path(), "WiredPC", "PC-A", DeviceType::Desktop, sub_a);
    let mut cfg_b = fast_loopback_config(
        dir_b.path(),
        "BridgeB",
        "Bridge-Laptop",
        DeviceType::Desktop,
        sub_b1,
    );
    cfg_b.simulated_subnets.push(sub_b2);
    let cfg_c = fast_loopback_config(
        dir_c.path(),
        "WifiPhone",
        "Android-C",
        DeviceType::Android,
        sub_c,
    );

    let desktop_a = LimesCore::start(cfg_a).await.expect("start desktop A");
    let bridge_b = LimesCore::start(cfg_b).await.expect("start bridge B");
    let phone_c = LimesCore::start(cfg_c).await.expect("start phone C");

    // Wait for TTL=1 BridgeGossip so Phone C sees a Relayed route to Desktop A via Bridge B.
    let ok = wait_until(Duration::from_secs(6), || {
        phone_c
            .routes()
            .iter()
            .any(|r| r.device_id == desktop_a.device_id() && r.route.is_relayed())
    })
    .await;
    assert!(
        ok,
        "phone C should learn relayed route to desktop A via bridge B"
    );

    let note = desktop_a
        .send_self_note("跨网段同步测试记录".into(), None)
        .await
        .unwrap();

    // Generate QR on A and clear direct_addrs to prove pairing traverses Bridge B (Stream 0x03 -> 0x05)!
    let mut qr = desktop_a.create_pairing_qr().await.unwrap();
    qr.direct_addrs.clear();

    let resp = phone_c
        .pair_with_qr(&qr)
        .await
        .expect("cross-subnet relayed QR pairing should succeed");
    assert_eq!(resp.display_name, "WiredPC");
    assert_eq!(phone_c.user_id(), desktop_a.user_id());
    assert!(!phone_c.has_master_user_key());

    let stats = bridge_b.relay_stats().unwrap();
    assert!(
        stats.total_streams_served >= 1 && stats.total_bytes_relayed > 0,
        "bridge B must have relayed the encrypted Stream 0x05 pairing tunnel"
    );

    // Post-pairing history sync runs asynchronously in the background after `pair_with_qr` returns.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut synced_ok = false;
    while tokio::time::Instant::now() < deadline {
        let synced = phone_c
            .storage()
            .list_messages(SELF_CONV_ID.to_string(), None, 10)
            .await
            .unwrap();
        if synced.iter().any(|m| m.msg_id == note.msg_id) {
            synced_ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        synced_ok,
        "phone C should sync desktop A's note through the relay bridge"
    );

    desktop_a.shutdown().await;
    bridge_b.shutdown().await;
    phone_c.shutdown().await;
}

// ===========================================================================
// Test 3: DM Offline Outbox Auto-Redelivery & Pre-Synced Offline Notice
// ===========================================================================

#[tokio::test]
async fn dm_offline_outbox_redelivery_and_presynced_offline_notice() {
    let dir_a = TempDir::new("outbox-alice");
    let dir_b = TempDir::new("outbox-bob");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(2);
    let addr_a = SocketAddr::new(IpAddr::V4(bind_ip), ports[0]);
    let addr_b = SocketAddr::new(IpAddr::V4(bind_ip), ports[1]);

    let make_a = |dir: &Path| {
        let mut cfg = fast_loopback_config(
            dir,
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            SimulatedSubnet::with_port(
                "lan",
                Ipv4Addr::new(192, 168, 30, 0),
                Ipv4Addr::new(255, 255, 255, 0),
                ports[0],
            )
            .with_targets(vec![addr_b]),
        );
        cfg.peer_offline_timeout = Duration::from_millis(600);
        cfg.gossip_peer_timeout = Duration::from_millis(700);
        cfg
    };

    let make_b = |dir: &Path| {
        let mut cfg = fast_loopback_config(
            dir,
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            SimulatedSubnet::with_port(
                "lan",
                Ipv4Addr::new(192, 168, 30, 0),
                Ipv4Addr::new(255, 255, 255, 0),
                ports[1],
            )
            .with_targets(vec![addr_a]),
        );
        cfg.peer_offline_timeout = Duration::from_millis(600);
        cfg.gossip_peer_timeout = Duration::from_millis(700);
        cfg
    };

    let alice = LimesCore::start(make_a(dir_a.path())).await.unwrap();
    let bob = LimesCore::start(make_b(dir_b.path())).await.unwrap();
    let bob_uid = bob.user_id();
    let bob_did = bob.device_id();

    wait_for_peer(&alice, bob_did, Duration::from_secs(5)).await;
    wait_for_peer(&bob, alice.device_id(), Duration::from_secs(5)).await;

    // 1. Bob sets a custom status text & offline notice while online -> pre-synced to Alice!
    let mut alice_ev = alice.subscribe();
    bob.update_profile(
        None,
        Some("规划一所".into()),
        Some("外出踏勘".into()),
        Some("出差至周五，急事电联 138-0000-1111".into()),
        None,
    )
    .await
    .expect("bob update_profile");

    let synced_notice = wait_event(&mut alice_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::PeerProfileUpdated {
            user_id,
            offline_notice,
            ..
        } if user_id == bob_uid && !offline_notice.is_empty() => Some(offline_notice),
        _ => None,
    })
    .await;
    assert_eq!(synced_notice, "出差至周五，急事电联 138-0000-1111");

    // 2. Bob shuts down completely (power off). Wait for Alice to mark Bob offline.
    bob.shutdown().await;
    let offline_ok = wait_until(Duration::from_secs(4), || {
        alice.online_devices_for_user(bob_uid).is_empty()
    })
    .await;
    assert!(offline_ok, "Alice should detect Bob offline");

    // 3. Alice sends a DM to offline Bob -> queued in Outbox + immediate pre-synced offline notice!
    let rep = alice
        .send_direct_message(bob_uid, "等你上线请审阅这份红线图".into(), None)
        .await
        .expect("send offline DM");
    assert!(rep.queued_offline);
    assert_eq!(rep.delivered_devices, 0);
    assert_eq!(
        rep.offline_notice.as_deref(),
        Some("出差至周五，急事电联 138-0000-1111")
    );

    let due = alice
        .storage()
        .list_due_outbox(Some(id_to_hex(&bob_uid)), i64::MAX, 10)
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].msg_id, rep.msg_id);

    // 4. Bob powers back on using the SAME data_dir -> Alice automatically flushes Outbox!
    let bob_restarted = LimesCore::start(make_b(dir_b.path())).await.unwrap();
    assert_eq!(bob_restarted.user_id(), bob_uid);

    let mut bob_ev = bob_restarted.subscribe();
    let delivered_text = wait_event(&mut bob_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == rep.msg_id => {
            Some(message.content)
        }
        _ => None,
    })
    .await;
    assert_eq!(delivered_text, "等你上线请审阅这份红线图");

    // Verify Alice's outbox is drained and message status upgraded to Delivered.
    let drained = wait_until(Duration::from_secs(3), || true).await;
    assert!(drained);
    sleep(Duration::from_millis(150)).await;
    let remaining = alice
        .storage()
        .list_due_outbox(Some(id_to_hex(&bob_uid)), i64::MAX, 10)
        .await
        .unwrap();
    assert!(
        remaining.is_empty(),
        "outbox must be cleared after delivery"
    );
    let alice_msg = alice
        .storage()
        .get_message(rep.msg_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alice_msg.status, MessageStatus::Delivered);

    alice.shutdown().await;
    bob_restarted.shutdown().await;
}

// ===========================================================================
// Test 4: Decentralized Group Chat, Offline Catch-Up, Pinned Announcement & Read Receipts
// ===========================================================================

#[tokio::test]
async fn decentralized_group_offline_catchup_and_pinned_announcement_read_receipts() {
    let dir_a = TempDir::new("grp-alice");
    let dir_b = TempDir::new("grp-bob");
    let dir_c = TempDir::new("grp-charlie");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(3);
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let make_node = |idx: usize, dir: &Path, name: &str| {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "lan",
            Ipv4Addr::new(192, 168, 40, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg =
            fast_loopback_config(dir, name, &format!("{name}-PC"), DeviceType::Desktop, sub);
        cfg.peer_offline_timeout = Duration::from_millis(700);
        cfg.gossip_peer_timeout = Duration::from_millis(800);
        cfg
    };

    let alice = LimesCore::start(make_node(0, dir_a.path(), "Alice"))
        .await
        .unwrap();
    let bob = LimesCore::start(make_node(1, dir_b.path(), "Bob"))
        .await
        .unwrap();
    let charlie = LimesCore::start(make_node(2, dir_c.path(), "Charlie"))
        .await
        .unwrap();

    let bob_uid = bob.user_id();
    let charlie_uid = charlie.user_id();

    wait_for_user_online(&alice, bob_uid, Duration::from_secs(5)).await;
    wait_for_user_online(&alice, charlie_uid, Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&charlie, alice.user_id(), Duration::from_secs(5)).await;

    // 1. Alice creates a decentralized group with [Alice, Bob, Charlie].
    let mut bob_ev = bob.subscribe();
    let mut charlie_ev = charlie.subscribe();
    let group = alice
        .create_group("控规评审组".into(), vec![bob_uid, charlie_uid])
        .await
        .expect("create group");
    let gid = group.group_id.clone();

    wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::GroupUpdated { group, .. } if group.group_id == gid => Some(()),
        _ => None,
    })
    .await;
    wait_event(&mut charlie_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::GroupUpdated { group, .. } if group.group_id == gid => Some(()),
        _ => None,
    })
    .await;

    // 2. Charlie goes offline!
    charlie.shutdown().await;
    let offline = wait_until(Duration::from_secs(4), || {
        alice.online_devices_for_user(charlie_uid).is_empty()
    })
    .await;
    assert!(offline);

    // 3. While Charlie is offline, Alice & Bob exchange messages and Alice publishes a pinned announcement.
    let m1 = alice
        .send_group_message(
            gid.clone(),
            "第一条离线期间消息".into(),
            None,
            vec![],
            false,
        )
        .await
        .unwrap();
    let m2 = bob
        .send_group_message(
            gid.clone(),
            "第二条来自Bob的讨论".into(),
            None,
            vec![],
            false,
        )
        .await
        .unwrap();
    let ann = alice
        .publish_group_announcement(gid.clone(), "周五15:00在302会议室评审".into())
        .await
        .expect("publish announcement");

    wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::GroupAnnouncementUpdated { group_id, .. } if group_id == gid => Some(()),
        _ => None,
    })
    .await;

    // Bob reads the announcement -> Alice should see read_count=1 (Bob), unread_count=1 (Charlie).
    let mut alice_ev = alice.subscribe();
    bob.mark_messages_read(group_conv_id(&gid), vec![ann.msg_id.clone()])
        .await
        .unwrap();

    wait_event(&mut alice_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::ReadReceiptReceived { reader_uid, .. } if reader_uid == bob_uid => Some(()),
        _ => None,
    })
    .await;

    let status_before = alice
        .get_group_message_read_status(gid.clone(), ann.msg_id.clone())
        .await
        .unwrap();
    assert_eq!(status_before.read_count, 1);
    assert_eq!(status_before.unread_count, 1);
    assert_eq!(status_before.unread_members, vec![id_to_hex(&charlie_uid)]);

    // 4. Charlie reconnects -> automatically catches up M1, M2, and pinned announcement!
    let charlie_back = LimesCore::start(make_node(2, dir_c.path(), "Charlie"))
        .await
        .unwrap();
    let mut charlie_back_ev = charlie_back.subscribe();
    wait_for_user_online(&charlie_back, alice.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&alice, charlie_uid, Duration::from_secs(5)).await;

    // Wait for Alice's updated GroupMetaSync (carrying the pinned announcement) to arrive.
    if charlie_back
        .storage()
        .get_group(gid.clone())
        .await
        .unwrap()
        .is_none_or(|g| g.announcement != "周五15:00在302会议室评审")
    {
        wait_event(
            &mut charlie_back_ev,
            Duration::from_secs(5),
            |ev| match ev {
                CoreEvent::GroupUpdated { group, .. }
                    if group.group_id == gid
                        && group.announcement == "周五15:00在302会议室评审" =>
                {
                    Some(())
                }
                _ => None,
            },
        )
        .await;
    }
    let _ = charlie_back.sync_group(gid.clone()).await;

    let c_msgs = charlie_back
        .storage()
        .list_messages(group_conv_id(&gid), None, 20)
        .await
        .unwrap();
    assert!(
        c_msgs.iter().any(|m| m.msg_id == m1.msg_id),
        "Charlie must catch up Alice's missed group message"
    );
    assert!(
        c_msgs.iter().any(|m| m.msg_id == m2.msg_id),
        "Charlie must catch up Bob's missed group message"
    );
    assert!(
        c_msgs.iter().any(|m| m.msg_id == ann.msg_id),
        "Charlie must catch up linked announcement message"
    );
    let c_grp = charlie_back
        .storage()
        .get_group(gid.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(c_grp.announcement, "周五15:00在302会议室评审");

    // 5. Charlie marks the announcement read -> Alice sees read_count=2, unread_count=0!
    charlie_back
        .mark_messages_read(group_conv_id(&gid), vec![ann.msg_id.clone()])
        .await
        .unwrap();
    wait_event(&mut alice_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::ReadReceiptReceived { reader_uid, .. } if reader_uid == charlie_uid => Some(()),
        _ => None,
    })
    .await;

    let status_after = alice
        .get_group_message_read_status(gid, ann.msg_id)
        .await
        .unwrap();
    assert_eq!(status_after.read_count, 2);
    assert_eq!(status_after.unread_count, 0);

    alice.shutdown().await;
    bob.shutdown().await;
    charlie_back.shutdown().await;
}

// ===========================================================================
// Test 5: Group-less Batch Broadcast (Text & File)
// ===========================================================================

#[tokio::test]
async fn groupless_broadcast_text_and_file() {
    let dir_a = TempDir::new("bcast-alice");
    let dir_b = TempDir::new("bcast-bob");
    let dir_c = TempDir::new("bcast-charlie");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "A-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "B-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_c.path(),
            "Charlie",
            "C-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let charlie = nodes.pop().unwrap();
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&alice, charlie.user_id(), Duration::from_secs(5)).await;

    let mut bob_ev = bob.subscribe();
    let mut charlie_ev = charlie.subscribe();

    // 1. Broadcast text without creating any group.
    let rep = alice
        .broadcast_text_message(
            vec![bob.user_id(), charlie.user_id()],
            "全体通知：今天17:00提交周报".into(),
        )
        .await
        .expect("broadcast text");
    assert_eq!(rep.outcomes.len(), 2);
    assert!(rep.outcomes.iter().all(|o| matches!(
        o.status,
        BroadcastStatus::Delivered {
            delivered_devices: 1
        }
    )));
    assert!(
        alice.storage().list_groups().await.unwrap().is_empty(),
        "broadcast MUST NOT create any group"
    );

    let b_txt = wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } => Some(message.content),
        _ => None,
    })
    .await;
    let c_txt = wait_event(&mut charlie_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } => Some(message.content),
        _ => None,
    })
    .await;
    assert_eq!(b_txt, "全体通知：今天17:00提交周报");
    assert_eq!(c_txt, "全体通知：今天17:00提交周报");

    // 2. Broadcast file without creating any group.
    let src_file = dir_a.path().join("weekly_template.txt");
    let file_bytes = b"Limes weekly report template payload 2026".to_vec();
    std::fs::write(&src_file, &file_bytes).unwrap();
    let expected_hash = blake3_hash(&file_bytes);

    let file_rep = alice
        .broadcast_file(vec![bob.user_id(), charlie.user_id()], src_file)
        .await
        .expect("broadcast file");
    assert_eq!(file_rep.outcomes.len(), 2);

    let b_path = wait_event(&mut bob_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileTransferCompleted { local_path, .. } => Some(local_path),
        _ => None,
    })
    .await;
    let c_path = wait_event(&mut charlie_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileTransferCompleted { local_path, .. } => Some(local_path),
        _ => None,
    })
    .await;

    assert_eq!(blake3_hash(&std::fs::read(&b_path).unwrap()), expected_hash);
    assert_eq!(blake3_hash(&std::fs::read(&c_path).unwrap()), expected_hash);
    assert!(alice.storage().list_groups().await.unwrap().is_empty());

    alice.shutdown().await;
    bob.shutdown().await;
    charlie.shutdown().await;
}

// ===========================================================================
// Test 6: Folder Streaming Send Queue + 512MB Disk Guard + Desktop Threshold Confirm
// ===========================================================================

#[tokio::test]
async fn folder_streaming_queue_disk_guard_and_desktop_threshold() {
    let dir_a = TempDir::new("ft-alice");
    let dir_b = TempDir::new("ft-bob-threshold");
    let dir_c = TempDir::new("ft-charlie-diskfull");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "A-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "B-PC",
            DeviceType::Desktop,
            Box::new(|cfg| {
                // Desktop threshold set to 4 KiB for deterministic testing (default in prod is 200 MiB).
                cfg.file_policy.auto_accept_max_bytes_override = Some(4096);
                cfg.file_policy.manual_confirm_wait_timeout = Duration::from_secs(10);
            }),
        ),
        (
            dir_c.path(),
            "Charlie",
            "C-PC",
            DeviceType::Desktop,
            Box::new(|cfg| {
                // Synthetic free disk space == exactly 512 MiB reserve -> 0 bytes headroom!
                cfg.file_policy.disk_free_reserve_mb = 512;
                cfg.file_policy.override_available_disk_bytes = Some(512 * 1024 * 1024);
            }),
        ),
    ])
    .await;

    let charlie = nodes.pop().unwrap();
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&alice, charlie.user_id(), Duration::from_secs(5)).await;

    // A. Folder streaming send queue (3 files across nested directories, each <= 4 KiB -> auto-accept on Bob).
    let folder_root = dir_a.path().join("DesignPack");
    std::fs::create_dir_all(folder_root.join("sub/nested")).unwrap();
    std::fs::write(folder_root.join("plan.txt"), b"plan-content-v1").unwrap();
    std::fs::write(folder_root.join("sub/spec.bin"), vec![0xABu8; 1024]).unwrap();
    std::fs::write(folder_root.join("sub/nested/notes.md"), b"# Notes").unwrap();

    let mut bob_ev = bob.subscribe();
    let folder_rep = alice
        .enqueue_folder_send(bob.user_id(), folder_root)
        .await
        .expect("enqueue_folder_send");
    assert_eq!(folder_rep.total_files, 3);

    let mut received_paths = Vec::new();
    for _ in 0..3 {
        let p = wait_event(&mut bob_ev, Duration::from_secs(6), |ev| match ev {
            CoreEvent::FileTransferCompleted { local_path, .. } => Some(local_path),
            _ => None,
        })
        .await;
        received_paths.push(p);
    }
    assert_eq!(received_paths.len(), 3);
    assert!(
        received_paths
            .iter()
            .any(|p| p.to_string_lossy().contains("nested") && p.ends_with("notes.md")),
        "relative folder hierarchy must be preserved on disk"
    );

    // B. 512 MiB Disk-free-space guard on Charlie -> immediate DiskFull rejection!
    let disk_test_file = dir_a.path().join("too_full.bin");
    std::fs::write(&disk_test_file, vec![0x55u8; 8192]).unwrap();
    let mut alice_ev = alice.subscribe();
    alice
        .enqueue_file_send(charlie.user_id(), disk_test_file.clone())
        .await
        .unwrap();

    let rej_reason = wait_event(&mut alice_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileTransferRejected { reason, .. } => Some(reason),
        _ => None,
    })
    .await;
    assert_eq!(rej_reason, FileRejectReason::DiskFull);

    // C. Desktop large-file confirmation threshold on Bob (> 4 KiB -> pending_manual -> Save As / Decline).
    let big_file = dir_a.path().join("big_cad.dwg");
    let big_payload = vec![0x77u8; 16 * 1024];
    std::fs::write(&big_file, &big_payload).unwrap();
    let big_hash = blake3_hash(&big_payload);

    alice
        .enqueue_file_send(bob.user_id(), big_file.clone())
        .await
        .unwrap();

    let pending_tid = wait_event(&mut bob_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileOfferPending {
            transfer_id,
            total_size,
            ..
        } if total_size == 16 * 1024 => Some(transfer_id),
        _ => None,
    })
    .await;

    let ft_rec = bob
        .storage()
        .get_file_transfer(pending_tid.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ft_rec.state, TransferState::PendingManual);

    // User clicks "Save As..." with a custom path.
    let custom_save_path = dir_b.path().join("custom_saved_cad.dwg");
    bob.accept_pending_transfer(pending_tid, Some(custom_save_path.clone()))
        .await
        .expect("accept_pending_transfer");

    let saved_path = wait_event(&mut bob_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileTransferCompleted { local_path, .. } => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(saved_path, custom_save_path);
    assert_eq!(blake3_hash(&std::fs::read(&saved_path).unwrap()), big_hash);

    // Decline path: send another > 4 KiB file (different hash so no instant-match) and decline it.
    let big_file2 = dir_a.path().join("declined.bin");
    std::fs::write(&big_file2, vec![0x99u8; 16 * 1024]).unwrap();
    alice
        .enqueue_file_send(bob.user_id(), big_file2)
        .await
        .unwrap();

    let pending_tid2 = wait_event(&mut bob_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileOfferPending { transfer_id, .. } => Some(transfer_id),
        _ => None,
    })
    .await;
    bob.reject_pending_transfer(pending_tid2)
        .await
        .expect("reject_pending_transfer");

    let declined_reason = wait_event(&mut alice_ev, Duration::from_secs(5), |ev| match ev {
        CoreEvent::FileTransferRejected { reason, .. } => Some(reason),
        _ => None,
    })
    .await;
    assert_eq!(declined_reason, FileRejectReason::UserDeclined);

    alice.shutdown().await;
    bob.shutdown().await;
    charlie.shutdown().await;
}

// ===========================================================================
// Test 7: DM Read Receipts, Nudge 15s Sender & Receiver Cooldown & DND Silencing
// ===========================================================================

#[tokio::test]
async fn dm_read_receipts_nudge_cooldown_and_dnd_silencing() {
    let dir_a = TempDir::new("nudge-alice");
    let dir_b = TempDir::new("nudge-bob");
    let dir_c = TempDir::new("nudge-charlie");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "A-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "B-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_c.path(),
            "Charlie",
            "C-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let charlie = nodes.pop().unwrap();
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&charlie, bob.user_id(), Duration::from_secs(5)).await;

    // 1. DM Read Receipt: Alice -> Bob, Bob marks read -> Alice's message becomes `MessageStatus::Read`.
    let mut alice_ev = alice.subscribe();
    let mut bob_ev = bob.subscribe();
    let dm = alice
        .send_direct_message(bob.user_id(), "请确认收到图纸".into(), None)
        .await
        .unwrap();

    wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == dm.msg_id => Some(()),
        _ => None,
    })
    .await;

    bob.mark_messages_read(dm_conv_id(&alice.user_id()), vec![dm.msg_id.clone()])
        .await
        .unwrap();

    wait_event(&mut alice_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::MessageStatusUpdated { msg_id, status, .. }
            if msg_id == dm.msg_id && status == MessageStatus::Read =>
        {
            Some(())
        }
        _ => None,
    })
    .await;

    let alice_msg = alice
        .storage()
        .get_message(dm.msg_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alice_msg.status, MessageStatus::Read);

    // 2. Office Nudge: Online Bob receives non-silenced popup nudge with custom message.
    let ack = alice
        .send_nudge(bob.user_id(), None, "急！3号图需要签字".into())
        .await
        .expect("send first nudge");
    assert_eq!(ack.status, NudgeAckStatus::Delivered);

    let (nudge_msg, silenced) = wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::NudgeReceived {
            message, silenced, ..
        } => Some((message, silenced)),
        _ => None,
    })
    .await;
    assert_eq!(nudge_msg, "急！3号图需要签字");
    assert!(!silenced);

    // 3. Sender-side 15s cooldown enforcement.
    let rate_err = alice
        .send_nudge(bob.user_id(), None, "再抖一下".into())
        .await
        .expect_err("second nudge within 15s must be rate-limited on sender");
    assert!(matches!(
        rate_err,
        CoreError::NudgeRateLimited {
            retry_after_secs
        } if retry_after_secs >= 1
    ));

    // 4. Receiver-side 15s cooldown enforcement (even if a modified client bypasses sender check).
    let raw_nudge = ControlFrame::Nudge(NudgeFrame {
        nudge_id: ulid::Ulid::new().to_string(),
        conv_id: dm_conv_id(&bob.user_id()),
        sender_uid: alice.user_id(),
        sender_did: alice.device_id(),
        message: "绕过发送端冷却".into(),
        sent_at_ms: 1_700_000_000_000,
    });
    let reply = alice
        .net()
        .unwrap()
        .send_control_frame_to_peer(bob.device_id(), raw_nudge, true)
        .await
        .unwrap();
    assert!(matches!(
        reply,
        Some(ControlFrame::NudgeAck(a)) if a.status == NudgeAckStatus::RateLimited && a.retry_after_secs >= 1
    ));

    // 5. DoNotDisturb presence silences incoming Nudge (from Charlie, who hasn't nudged Bob yet).
    bob.set_presence(PresenceStatus::DoNotDisturb)
        .await
        .unwrap();
    let dnd_ack = charlie
        .send_nudge(bob.user_id(), None, "会议中勿扰测试".into())
        .await
        .expect("charlie nudge while bob DND");
    assert_eq!(dnd_ack.status, NudgeAckStatus::SilencedByPresence);

    let silenced_flag = wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::NudgeReceived {
            sender_uid,
            silenced,
            ..
        } if sender_uid == charlie.user_id() => Some(silenced),
        _ => None,
    })
    .await;
    assert!(silenced_flag, "DND presence must silence incoming nudge");

    alice.shutdown().await;
    bob.shutdown().await;
    charlie.shutdown().await;
}

// ===========================================================================
// Test 8: Team Passphrase Isolation, Local Blocklist & Device Revocation
// ===========================================================================

#[tokio::test]
async fn team_isolation_blocklist_and_device_revocation() {
    let dir_a = TempDir::new("sec-alice");
    let dir_b = TempDir::new("sec-bob");
    let dir_eve = TempDir::new("sec-eve");
    let dir_a2 = TempDir::new("sec-alice-phone");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "A-PC",
            DeviceType::Desktop,
            Box::new(|cfg| cfg.network_id = "design-team-alpha".to_string()),
        ),
        (
            dir_b.path(),
            "Bob",
            "B-PC",
            DeviceType::Desktop,
            Box::new(|cfg| cfg.network_id = "design-team-alpha".to_string()),
        ),
        (
            dir_eve.path(),
            "Eve",
            "Eve-PC",
            DeviceType::Desktop,
            Box::new(|cfg| cfg.network_id = "other-team-beta".to_string()),
        ),
        (
            dir_a2.path(),
            "AlicePhone",
            "A-Phone",
            DeviceType::Android,
            Box::new(|cfg| cfg.network_id = "design-team-alpha".to_string()),
        ),
    ])
    .await;

    let alice_phone = nodes.pop().unwrap();
    let eve = nodes.pop().unwrap();
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;

    // 1. Team passphrase isolation: Eve on different network_id NEVER discovers Alice,
    //    and manual QUIC dialing is rejected with `HandshakeRejectReason::NetworkMismatch`.
    assert!(
        eve.routes().is_empty(),
        "different network_id must be isolated from discovery"
    );
    let eve_err = eve
        .send_direct_message_to_addr(alice.quic_addr(), "跨暗号渗透消息".into())
        .await
        .expect_err("different network_hash must be rejected on Stream 0x01");
    assert!(matches!(
        eve_err,
        CoreError::Net(NetError::HandshakeRejected(Some(
            HandshakeRejectReason::NetworkMismatch
        )))
    ));

    // 2. Local blocklist: Alice blocks Bob -> Bob's chat, nudge, and file transfers are ALL rejected!
    alice.set_peer_blocked(bob.user_id(), true).await.unwrap();
    assert!(alice.is_peer_blocked(bob.user_id()));

    let blocked_nudge = bob
        .send_nudge(alice.user_id(), None, "拉黑测试".into())
        .await
        .expect_err("nudge to blocking peer must fail");
    assert!(matches!(
        blocked_nudge,
        CoreError::Net(NetError::HandshakeRejected(Some(
            HandshakeRejectReason::Blocked
        )))
    ));

    let blocked_file_path = dir_b.path().join("spam.bin");
    std::fs::write(&blocked_file_path, b"blocked payload").unwrap();
    let blocked_file = bob
        .send_file_now_to_device(alice.device_id(), blocked_file_path)
        .await
        .expect_err("file to blocking peer must be rejected");
    assert!(matches!(
        blocked_file,
        CoreError::Net(NetError::TransferRejected {
            reason: FileRejectReason::Blocked,
            ..
        })
    ));

    // Unblock Bob -> normal messaging resumes immediately!
    alice.set_peer_blocked(bob.user_id(), false).await.unwrap();
    let ok_dm = bob
        .send_direct_message(alice.user_id(), "解除拉黑后恢复通信".into(), None)
        .await
        .unwrap();
    assert_eq!(ok_dm.delivered_devices, 1);

    // 3. Device Revocation: pair AlicePhone, then revoke it -> Stream 0x01 rejects with RevokedDevice!
    let qr = alice.create_pairing_qr().await.unwrap();
    alice_phone.pair_with_qr(&qr).await.unwrap();
    alice
        .revoke_device(alice_phone.device_id())
        .await
        .expect("revoke_device");

    let rev_err = alice_phone
        .sync_with_own_device_at(alice.quic_addr(), None, alice.device_id())
        .await
        .expect_err("revoked device must be rejected on Stream 0x01");
    assert!(matches!(
        rev_err,
        CoreError::Net(NetError::HandshakeRejected(Some(
            HandshakeRejectReason::RevokedDevice
        )))
    ));

    alice.shutdown().await;
    bob.shutdown().await;
    eve.shutdown().await;
    alice_phone.shutdown().await;
}

// ===========================================================================
// Test 9: Away/Busy Automatic Reply with 600s Cooldown & Strict Anti-Loop
// ===========================================================================

#[tokio::test]
async fn away_auto_reply_cooldown_and_strict_anti_loop() {
    let dir_a = TempDir::new("ar-alice");
    let dir_b = TempDir::new("ar-bob");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "A-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "B-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;

    // BOTH Alice and Bob are Away with auto-reply enabled (classic infinite-loop trap if unchecked!).
    alice.set_presence(PresenceStatus::Away).await.unwrap();
    bob.set_presence(PresenceStatus::Away).await.unwrap();

    alice.set_auto_reply(AutoReplyConfig {
        enabled: true,
        message: "[自动回复] Alice 暂时离开".into(),
        trigger_presences: vec![PresenceStatus::Away, PresenceStatus::Busy],
        cooldown_secs: 600,
    });
    bob.set_auto_reply(AutoReplyConfig {
        enabled: true,
        message: "[自动回复] Bob 正在开会，稍后联系".into(),
        trigger_presences: vec![PresenceStatus::Away, PresenceStatus::Busy],
        cooldown_secs: 600,
    });

    let mut alice_ev = alice.subscribe();
    alice
        .send_direct_message(bob.user_id(), "在吗？请看一下图纸".into(), None)
        .await
        .unwrap();

    // 1. Bob auto-replies once with `is_auto_reply == true`.
    let (ar_content, ar_flag) = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReceived {
            message,
            is_auto_reply,
        } => Some((message.content, is_auto_reply)),
        _ => None,
    })
    .await;
    assert_eq!(ar_content, "[自动回复] Bob 正在开会，稍后联系");
    assert!(ar_flag, "auto-reply must carry is_auto_reply == true");

    // 2. Wait briefly and confirm ZERO ping-pong loop (Alice must NOT auto-reply back to Bob!).
    sleep(Duration::from_millis(350)).await;
    let bob_msgs_after_1 = bob
        .storage()
        .list_messages(dm_conv_id(&alice.user_id()), None, 20)
        .await
        .unwrap();
    assert_eq!(
        bob_msgs_after_1.len(),
        2,
        "anti-loop must prevent Alice from replying to Bob's auto-reply (expected exactly 2 msgs)"
    );

    // 3. Alice sends a second normal DM within 600s -> Bob MUST NOT send a second auto-reply!
    alice
        .send_direct_message(bob.user_id(), "补充说明：看第2页".into(), None)
        .await
        .unwrap();
    sleep(Duration::from_millis(350)).await;

    let alice_msgs_after_2 = alice
        .storage()
        .list_messages(dm_conv_id(&bob.user_id()), None, 20)
        .await
        .unwrap();
    let auto_reply_count = alice_msgs_after_2
        .iter()
        .filter(|m| m.content.contains("[自动回复]"))
        .count();
    assert_eq!(
        auto_reply_count, 1,
        "600s cooldown must limit auto-replies to at most 1 per colleague"
    );

    alice.shutdown().await;
    bob.shutdown().await;
}

// ===========================================================================
// Test 10: App Lock Password, Background Continuity While Locked & 24-Char Recovery Code
// ===========================================================================

#[tokio::test]
async fn app_lock_password_background_continuity_and_24_char_recovery_code() {
    let dir_a = TempDir::new("lock-alice");
    let dir_b = TempDir::new("lock-bob");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "A-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "B-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;

    assert!(!alice.app_lock_status().enabled);
    assert!(!alice.app_lock_status().locked);

    // 1. Setup Argon2id App Lock -> returns 24-char formatted recovery code (XXXX-XXXX-...).
    let recovery_code = alice
        .setup_app_lock("Office#2026".into())
        .await
        .expect("setup_app_lock");
    let stripped_len = recovery_code.chars().filter(|&c| c != '-').count();
    assert_eq!(stripped_len, 24);
    assert!(alice.app_lock_status().enabled);
    assert!(!alice.app_lock_status().locked);

    // 2. Lock the app -> background message reception MUST keep running uninterrupted!
    alice.lock_app().expect("lock_app");
    assert!(alice.app_lock_status().locked);

    let mut alice_ev = alice.subscribe();
    let dm = bob
        .send_direct_message(alice.user_id(), "锁屏期间后台照常接收消息".into(), None)
        .await
        .expect("send while recipient locked");
    assert_eq!(dm.delivered_devices, 1);

    let recv_text = wait_event(&mut alice_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == dm.msg_id => {
            Some(message.content)
        }
        _ => None,
    })
    .await;
    assert_eq!(recv_text, "锁屏期间后台照常接收消息");

    // 3. Wrong password rejected; correct password unlocks.
    assert!(!alice.unlock_app("WrongPass".into()).await.unwrap());
    assert!(alice.app_lock_status().locked);
    assert!(alice.unlock_app("Office#2026".into()).await.unwrap());
    assert!(!alice.app_lock_status().locked);

    // 4. Forgotten-password offline reset via 24-char one-time recovery code (case & hyphen tolerant).
    alice.lock_app().unwrap();
    let messy_input = recovery_code.replace('-', " ").to_ascii_lowercase();
    let reset = alice
        .reset_app_lock_with_recovery_code(messy_input, Some("NewSecret#99".into()))
        .await
        .expect("reset with recovery code");
    assert!(reset.valid);
    let rotated_code = reset
        .new_recovery_code
        .expect("setting new password must rotate recovery code");
    assert_ne!(&*rotated_code, &*recovery_code);
    assert!(!alice.app_lock_status().locked);

    // Old recovery code is permanently invalidated (strictly one-time use).
    let replay_reset = alice
        .reset_app_lock_with_recovery_code(recovery_code.to_string(), None)
        .await
        .unwrap();
    assert!(!replay_reset.valid);

    // Old password fails; new password unlocks; chat history is completely intact!
    alice.lock_app().unwrap();
    assert!(!alice.unlock_app("Office#2026".into()).await.unwrap());
    assert!(alice.unlock_app("NewSecret#99".into()).await.unwrap());

    let preserved = alice
        .storage()
        .get_message(dm.msg_id)
        .await
        .unwrap()
        .expect("chat history must survive app lock recovery");
    assert_eq!(preserved.content, "锁屏期间后台照常接收消息");

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn fix3_custom_avatar_sync_pinned_cas_and_clear() {
    let dir_a = TempDir::new("fix3-avatar-a");
    let dir_b = TempDir::new("fix3-avatar-b");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "PC-A",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "PC-B",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    let bob_uid = bob.user_id();
    let bob_did = bob.device_id();
    let bob_uid_hex = id_to_hex(&bob_uid);

    wait_for_peer(&alice, bob_did, Duration::from_secs(5)).await;
    wait_for_peer(&bob, alice.device_id(), Duration::from_secs(5)).await;

    // 1. Bob uploads a custom WebP/PNG avatar -> stored pinned in local CAS & pushed to Alice.
    let fake_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
    let mut alice_ev = alice.subscribe();
    let set_sync = bob
        .update_profile(None, None, None, None, Some(fake_png.clone()))
        .await
        .expect("bob set avatar");

    let expected_hash = bob.local_avatar_hash().expect("bob local avatar hash");
    let _ = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::PeerProfileUpdated {
            user_id,
            profile_version,
            ..
        } if user_id == bob_uid && profile_version >= set_sync.profile_version => Some(()),
        _ => None,
    })
    .await;

    // Alice should have Bob's avatar_hash persisted and the CAS blob pinned so cleanup never deletes it!
    let bob_rec = alice
        .storage()
        .get_peer(bob_uid_hex.clone())
        .await
        .unwrap()
        .expect("alice has bob peer record");
    assert_eq!(bob_rec.avatar_hash.as_deref(), Some(expected_hash.as_str()));

    let cas_meta = alice
        .storage()
        .get_cas_object_meta(expected_hash.clone())
        .await
        .unwrap()
        .expect("alice has bob avatar cas meta");
    assert!(cas_meta.is_pinned, "received peer avatar MUST be pinned");

    let eviction = alice.storage().clear_unpinned_cas().await.unwrap();
    assert_eq!(eviction.removed_count, 0);
    let (_, stored_bytes) = alice
        .storage()
        .get_cas_object(expected_hash.clone(), 1_766_000_000_000)
        .await
        .unwrap()
        .expect("pinned peer avatar survives unpinned cleanup");
    assert_eq!(stored_bytes, fake_png);

    // 2. Bob clears avatar back to default -> synced to Alice as None.
    let clear_sync = bob
        .update_profile(None, None, None, None, Some(Vec::new()))
        .await
        .expect("bob clear avatar");
    assert!(bob.local_avatar_hash().is_none());

    let _ = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::PeerProfileUpdated {
            user_id,
            profile_version,
            ..
        } if user_id == bob_uid && profile_version >= clear_sync.profile_version => Some(()),
        _ => None,
    })
    .await;

    let cleared_rec = alice
        .storage()
        .get_peer(bob_uid_hex)
        .await
        .unwrap()
        .expect("bob peer record");
    assert!(cleared_rec.avatar_hash.is_none());

    alice.shutdown().await;
    bob.shutdown().await;
}

// ===========================================================================
// Test 11: Fix-4 Custom CAS Stickers, Telegram Reactions & Invisible Presence
// ===========================================================================

#[tokio::test]
async fn fix4_custom_stickers_telegram_reactions_and_invisible_presence() {
    let dir_a = TempDir::new("fix4-alice");
    let dir_b = TempDir::new("fix4-bob");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    let alice_uid = alice.user_id();
    let bob_uid = bob.user_id();
    wait_for_user_online(&alice, bob_uid, Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice_uid, Duration::from_secs(5)).await;

    let mut alice_ev = alice.subscribe();
    let mut bob_ev = bob.subscribe();

    // 1. Alice stores a custom GIF sticker in pinned CAS and sends it to Bob.
    let fake_gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;".to_vec();
    let (cas_rec, _) = alice
        .storage()
        .put_cas_object(
            fake_gif.clone(),
            "image/gif".into(),
            true,
            1_766_000_000_000,
        )
        .await
        .expect("put sticker cas");

    let conv_id = dm_conv_id(&bob_uid);
    let sent = alice
        .send_sticker_message(
            conv_id,
            cas_rec.hash.clone(),
            "鼓掌".into(),
            "image/gif".into(),
            128,
            128,
            None,
        )
        .await
        .expect("send sticker");
    assert_eq!(sent.delivered_devices, 1);

    let bob_msg = wait_event(&mut bob_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == sent.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;
    let extra = bob_msg
        .extra_json
        .as_deref()
        .and_then(lm_core::StickerExtra::parse)
        .expect("bob received StickerExtra");
    assert_eq!(extra.cas_hash, cas_rec.hash);
    assert_eq!(extra.mime_type, "image/gif");
    assert_eq!(extra.name, "鼓掌");

    let (_, bob_bytes) = bob
        .storage()
        .get_cas_object(cas_rec.hash.clone(), 1_766_000_001_000)
        .await
        .unwrap()
        .expect("bob cached sticker bytes in CAS");
    assert_eq!(bob_bytes, fake_gif);

    // 2. Bob reacts with 👍 -> Alice receives real-time reaction update; then Bob toggles 👍 off.
    let add_rec = bob
        .toggle_message_reaction(sent.msg_id.clone(), "👍".into())
        .await
        .expect("bob toggle add");
    assert!(!add_rec.removed);

    let rxn_added = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReactionUpdated {
            msg_id,
            user_id,
            emoji,
            removed,
            ..
        } if msg_id == sent.msg_id && user_id == bob_uid && emoji == "👍" && !removed => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(rxn_added, ());

    let alice_rxns = alice
        .storage()
        .list_reactions_for_messages(vec![sent.msg_id.clone()])
        .await
        .unwrap();
    assert_eq!(alice_rxns.len(), 1);
    assert_eq!(alice_rxns[0].emoji, "👍");

    let remove_rec = bob
        .toggle_message_reaction(sent.msg_id.clone(), "👍".into())
        .await
        .expect("bob toggle remove");
    assert!(remove_rec.removed);

    let _ = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReactionUpdated {
            msg_id,
            user_id,
            emoji,
            removed,
            ..
        } if msg_id == sent.msg_id && user_id == bob_uid && emoji == "👍" && removed => Some(()),
        _ => None,
    })
    .await;

    let alice_rxns_after = alice
        .storage()
        .list_reactions_for_messages(vec![sent.msg_id.clone()])
        .await
        .unwrap();
    assert!(alice_rxns_after.is_empty());

    // 3. Invisible presence switches cleanly and stays deliverable.
    bob.set_presence(PresenceStatus::Invisible)
        .await
        .expect("bob invisible");
    assert_eq!(bob.presence(), PresenceStatus::Invisible);

    let dm_while_inv = alice
        .send_direct_message(bob_uid, "隐身时也能收到消息".into(), None)
        .await
        .expect("dm to invisible peer");
    assert_eq!(dm_while_inv.delivered_devices, 1);

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn fix5_group_strong_ack_poll_jielong_realtime_and_sync_catchup() {
    let dir_a = TempDir::new("fix5-card-a");
    let dir_b = TempDir::new("fix5-card-b");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "PC-A",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "PC-B",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    let alice_uid = alice.user_id();
    let bob_uid = bob.user_id();
    let bob_uid_hex = id_to_hex(&bob_uid);

    wait_for_user_online(&alice, bob_uid, Duration::from_secs(6)).await;
    wait_for_user_online(&bob, alice_uid, Duration::from_secs(6)).await;

    let mut alice_ev = alice.subscribe();
    let mut bob_ev = bob.subscribe();

    // 1. Alice creates a group with Bob.
    let group = alice
        .create_group("项目协调群".into(), vec![bob_uid])
        .await
        .expect("create group");
    let _ = wait_event(&mut bob_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::GroupUpdated { group: g, .. } if g.group_id == group.group_id => Some(()),
        _ => None,
    })
    .await;

    // 2. Alice sends a strong-ack notice card; Bob receives it and clicks "已收到".
    let ack_report = alice
        .send_ack_notice(
            group.conv_id.clone(),
            "图纸提交节点".into(),
            "请于今天 17:00 前提交终版施工图".into(),
            None,
        )
        .await
        .expect("send ack notice");
    let bob_ack_msg = wait_event(&mut bob_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == ack_report.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;
    let parsed_ack = lm_core::AckNoticeExtra::parse(
        bob_ack_msg
            .extra_json
            .as_deref()
            .expect("bob received ack extra_json"),
    )
    .expect("valid ack extra");
    assert_eq!(parsed_ack.title, "图纸提交节点");
    assert_eq!(bob_ack_msg.content, "请于今天 17:00 前提交终版施工图");

    bob.submit_card_action(
        ack_report.msg_id.clone(),
        lm_proto::CardActionKind::AckConfirm,
    )
    .await
    .expect("bob confirms ack");

    let alice_ack_extra = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == ack_report.msg_id => Some(extra_json),
        _ => None,
    })
    .await;
    let alice_ack_parsed =
        lm_core::AckNoticeExtra::parse(&alice_ack_extra).expect("alice ack extra");
    assert!(alice_ack_parsed.acks.contains_key(&bob_uid_hex));

    // 3. Alice sends a multi-choice Poll card; Bob votes; Alice closes it; Bob's subsequent vote is rejected.
    let poll_report = alice
        .send_poll_card(
            group.conv_id.clone(),
            lm_core::PollMode::Multi,
            "本周例会时间".into(),
            "请选择方便参加的时段".into(),
            vec!["周四下午 14:00".into(), "周五上午 10:00".into()],
            None,
        )
        .await
        .expect("send poll");
    let _ = wait_event(&mut bob_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == poll_report.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;

    bob.submit_card_action(
        poll_report.msg_id.clone(),
        lm_proto::CardActionKind::PollVote {
            option_ids: vec!["opt_1".into(), "opt_2".into()],
        },
    )
    .await
    .expect("bob votes");

    let alice_poll_extra = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == poll_report.msg_id => Some(extra_json),
        _ => None,
    })
    .await;
    let parsed_poll = lm_core::PollCardExtra::parse(&alice_poll_extra).expect("poll extra");
    assert_eq!(
        parsed_poll
            .votes
            .get(&bob_uid_hex)
            .map(|v| v.option_ids.clone()),
        Some(vec!["opt_1".to_string(), "opt_2".to_string()])
    );

    // Non-author (Bob) cannot close the poll.
    assert!(
        bob.submit_card_action(
            poll_report.msg_id.clone(),
            lm_proto::CardActionKind::PollClose,
        )
        .await
        .is_err()
    );

    // Author (Alice) closes the poll; Bob receives closed state and cannot vote again.
    alice
        .submit_card_action(
            poll_report.msg_id.clone(),
            lm_proto::CardActionKind::PollClose,
        )
        .await
        .expect("alice closes poll");
    let _ = wait_event(&mut bob_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == poll_report.msg_id
            && lm_core::PollCardExtra::parse(&extra_json).is_some_and(|p| p.closed) =>
        {
            Some(())
        }
        _ => None,
    })
    .await;
    assert!(
        bob.submit_card_action(
            poll_report.msg_id.clone(),
            lm_proto::CardActionKind::PollVote {
                option_ids: vec!["opt_1".into()],
            },
        )
        .await
        .is_err()
    );

    // 4. Alice sends a Jielong card; Bob submits his entry; Alice receives it live.
    let jielong_report = alice
        .send_poll_card(
            group.conv_id.clone(),
            lm_core::PollMode::Jielong,
            "周五加班晚餐接龙".into(),
            "请填姓名和餐品".into(),
            Vec::new(),
            None,
        )
        .await
        .expect("send jielong");
    let _ = wait_event(&mut bob_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == jielong_report.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;

    bob.submit_card_action(
        jielong_report.msg_id.clone(),
        lm_proto::CardActionKind::JielongSubmit {
            text: "Bob - 红烧牛肉面".into(),
        },
    )
    .await
    .expect("bob submits jielong");
    let alice_jl_extra = wait_event(&mut alice_ev, Duration::from_secs(4), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == jielong_report.msg_id => Some(extra_json),
        _ => None,
    })
    .await;
    let parsed_jl = lm_core::PollCardExtra::parse(&alice_jl_extra).expect("jielong extra");
    assert_eq!(
        parsed_jl.entries.get(&bob_uid_hex).map(|e| e.text.as_str()),
        Some("Bob - 红烧牛肉面")
    );

    alice.shutdown().await;
    bob.shutdown().await;
}

// ===========================================================================
// 13. Live Interactive Group Raffle Cards (Fix-5B): Determinism, Fairness,
//     Blind Box Commitment Verification & Offline SyncBatch Compensation
// ===========================================================================

#[test]
fn raffle_signup_seed_and_blindbox_verification_determinism_and_fairness() {
    use std::collections::{BTreeMap, HashSet};

    // 1. Signup seed is strictly order-independent wrt arrival order (sorted by user_id).
    let p1 = ([0x11; 32], [0xA1; 32]);
    let p2 = ([0x22; 32], [0xB2; 32]);
    let p3 = ([0x33; 32], [0xC3; 32]);
    let seed_abc = lm_core::compute_signup_seed("msg-raffle-01", &[p1, p2, p3]);
    let seed_cba = lm_core::compute_signup_seed("msg-raffle-01", &[p3, p1, p2]);
    assert_eq!(seed_abc, seed_cba);

    // Changing any single participant's nonce MUST alter the combined seed (anti-bias).
    let p2_tweaked = ([0x22; 32], [0xB3; 32]);
    let seed_tweaked = lm_core::compute_signup_seed("msg-raffle-01", &[p1, p2_tweaked, p3]);
    assert_ne!(seed_abc, seed_tweaked);

    // 2. Balanced group partitioning produces groups differing in size by at most 1 and covers all members.
    let mut participants = BTreeMap::new();
    for (idx, (uid, nonce)) in [
        ([0x01; 32], [0x10; 32]),
        ([0x02; 32], [0x20; 32]),
        ([0x03; 32], [0x30; 32]),
        ([0x04; 32], [0x40; 32]),
        ([0x05; 32], [0x50; 32]),
    ]
    .into_iter()
    .enumerate()
    {
        participants.insert(
            id_to_hex(&uid),
            lm_core::RaffleSignupParticipant {
                nonce_hex: id_to_hex(&nonce),
                joined_at: 1000 + idx as i64,
            },
        );
    }
    let finalized_uids: Vec<String> = participants.keys().cloned().collect();
    let extra = lm_core::RaffleCardExtra {
        kind: "raffle".into(),
        mode: lm_core::RaffleCardMode::Signup,
        title: "平均分组测试".into(),
        description: String::new(),
        sub_mode: Some(lm_core::RaffleSubMode::Group),
        draw_count: 0,
        group_count: 2,
        max_participants: Some(5),
        participants,
        finalized_participants: finalized_uids.clone(),
        reveal_mode: None,
        pool: Vec::new(),
        seed_commit: String::new(),
        host_seed_local: None,
        revealed_seed: None,
        draws: BTreeMap::new(),
        finalized: true,
        finalized_at: 2000,
    };
    let out1 = lm_core::compute_signup_outcome("msg-grp-1", &extra).expect("group outcome");
    let out2 = lm_core::compute_signup_outcome("msg-grp-1", &extra).expect("group outcome 2");
    assert_eq!(out1, out2);
    assert!(out1.verified);
    assert_eq!(out1.groups.len(), 2);
    assert_eq!(out1.groups[0].len(), 3);
    assert_eq!(out1.groups[1].len(), 2);
    let union: HashSet<String> = out1.groups.into_iter().flatten().collect();
    let expected: HashSet<String> = finalized_uids.into_iter().collect();
    assert_eq!(union, expected);

    // 3. Blind box deck commitment verification catches tampered host_seed or mismatched lot_text.
    let host_seed = [0x7Au8; 32];
    let commit = lm_core::compute_blind_box_commit(&host_seed);
    let pool = vec!["一等奖".into(), "二等奖".into(), "三等奖".into()];
    let deck = lm_core::compute_blind_box_deck("msg-bb-1", &host_seed, &pool);
    assert_eq!(deck.len(), 3);
    let mut draws = BTreeMap::new();
    draws.insert(
        id_to_hex(&[0x01; 32]),
        lm_core::BlindBoxDrawEntry {
            drawer_uid: id_to_hex(&[0x01; 32]),
            slot_index: 0,
            lot_text: Some(deck[0].clone()),
            drawn_at: 100,
        },
    );
    let valid_bb = lm_core::RaffleCardExtra {
        kind: "raffle".into(),
        mode: lm_core::RaffleCardMode::BlindBox,
        title: "盲盒校验".into(),
        description: String::new(),
        sub_mode: None,
        draw_count: 0,
        group_count: 0,
        max_participants: None,
        participants: BTreeMap::new(),
        finalized_participants: Vec::new(),
        reveal_mode: Some(lm_core::BlindBoxRevealMode::Immediate),
        pool: pool.clone(),
        seed_commit: commit.clone(),
        host_seed_local: None,
        revealed_seed: Some(id_to_hex(&host_seed)),
        draws: draws.clone(),
        finalized: true,
        finalized_at: 200,
    };
    let ver_ok = lm_core::verify_blind_box("msg-bb-1", &valid_bb);
    assert!(ver_ok.verified);
    assert!(ver_ok.commit_matched);
    assert_eq!(ver_ok.unclaimed_lots.len(), 2);

    // Tampering with revealed_seed must fail verification.
    let mut bad_seed_bb = valid_bb.clone();
    bad_seed_bb.revealed_seed = Some(id_to_hex(&[0x7Bu8; 32]));
    let ver_bad_seed = lm_core::verify_blind_box("msg-bb-1", &bad_seed_bb);
    assert!(!ver_bad_seed.verified);
    assert!(!ver_bad_seed.commit_matched);

    // Tampering with a disclosed lot_text must also fail verification.
    let mut bad_lot_bb = valid_bb;
    bad_lot_bb.draws.values_mut().next().unwrap().lot_text = Some("伪造特等奖".into());
    let ver_bad_lot = lm_core::verify_blind_box("msg-bb-1", &bad_lot_bb);
    assert!(!ver_bad_lot.verified);
    assert!(!ver_bad_lot.all_lots_matched);
}

#[tokio::test]
async fn live_group_raffle_signup_blindbox_and_offline_sync() {
    let dir_a = TempDir::new("raffle-a");
    let dir_b = TempDir::new("raffle-b");
    let dir_c = TempDir::new("raffle-c");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(3);
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let make_node = |idx: usize, dir: &Path, name: &str| {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "lan-raffle",
            Ipv4Addr::new(192, 168, 95, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg =
            fast_loopback_config(dir, name, &format!("{name}-PC"), DeviceType::Desktop, sub);
        cfg.peer_offline_timeout = Duration::from_millis(700);
        cfg.gossip_peer_timeout = Duration::from_millis(800);
        cfg
    };

    let alice = LimesCore::start(make_node(0, dir_a.path(), "Alice"))
        .await
        .expect("start alice");
    let bob = LimesCore::start(make_node(1, dir_b.path(), "Bob"))
        .await
        .expect("start bob");
    let charlie = LimesCore::start(make_node(2, dir_c.path(), "Charlie"))
        .await
        .expect("start charlie");

    let alice_uid = alice.user_id();
    let bob_uid = bob.user_id();
    let charlie_uid = charlie.user_id();

    for (node, others) in [
        (&alice, vec![bob_uid, charlie_uid]),
        (&bob, vec![alice_uid, charlie_uid]),
        (&charlie, vec![alice_uid, bob_uid]),
    ] {
        for other in others {
            wait_for_user_online(node, other, Duration::from_secs(6)).await;
        }
    }

    let mut alice_ev = alice.subscribe();
    let mut bob_ev = bob.subscribe();
    let mut charlie_ev = charlie.subscribe();

    // 1. Alice creates a 3-person group with Bob and Charlie.
    let group = alice
        .create_group("抽签测试群".into(), vec![bob_uid, charlie_uid])
        .await
        .expect("create group");
    for ev in [&mut bob_ev, &mut charlie_ev] {
        let _ = wait_event(ev, Duration::from_secs(4), |e| match e {
            CoreEvent::GroupUpdated { group: g, .. } if g.group_id == group.group_id => Some(()),
            _ => None,
        })
        .await;
    }

    // 2. Mode 1 (Signup Joint Draw, max_participants = 3, Order): Alice, Bob, Charlie join live.
    //    Once 3rd member joins, all 3 nodes auto-finalize & compute the exact same deterministic order!
    let signup_rep = alice
        .send_signup_raffle_card(
            group.conv_id.clone(),
            "周会汇报顺序".into(),
            "满 3 人自动开奖".into(),
            lm_core::RaffleSubMode::Order,
            0,
            0,
            Some(3),
            None,
        )
        .await
        .expect("send signup raffle");
    for ev in [&mut bob_ev, &mut charlie_ev] {
        let _ = wait_event(ev, Duration::from_secs(4), |e| match e {
            CoreEvent::MessageReceived { message, .. } if message.msg_id == signup_rep.msg_id => {
                Some(())
            }
            _ => None,
        })
        .await;
    }

    alice
        .join_signup_raffle(signup_rep.msg_id.clone())
        .await
        .expect("alice joins");
    bob.join_signup_raffle(signup_rep.msg_id.clone())
        .await
        .expect("bob joins");
    tokio::time::sleep(Duration::from_millis(120)).await;
    charlie
        .join_signup_raffle(signup_rep.msg_id.clone())
        .await
        .expect("charlie joins");

    // Wait until all 3 nodes have the finalized state in SQLite.
    let mut outcomes = Vec::new();
    for node in [&alice, &bob, &charlie] {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let outcome = loop {
            if let Ok(Some(msg)) = node.storage().get_message(signup_rep.msg_id.clone()).await
                && let Some(extra) = msg
                    .extra_json
                    .as_deref()
                    .and_then(lm_core::RaffleCardExtra::parse)
                && extra.finalized
                && extra.participants.len() == 3
                && let Some(out) = lm_core::compute_signup_outcome(&signup_rep.msg_id, &extra)
            {
                break out;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for signup raffle finalization convergence"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(outcome.verified);
        assert_eq!(outcome.shuffled_uids.len(), 3);
        outcomes.push(outcome);
    }
    assert_eq!(outcomes[0], outcomes[1]);
    assert_eq!(outcomes[1], outcomes[2]);

    // 3. Mode 2 (Blind Box, AfterAllDrawn, 2 lots) + Offline SyncBatch Compensation:
    //    Charlie goes offline before the Blind Box is published; Alice & Bob draw all 2 lots,
    //    auto-revealing `host_seed`. Then Charlie comes back online and syncs via `sync_group`,
    //    receiving the Blind Box + all draw assignments + `host_seed` and verifying commitment!
    charlie.shutdown().await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    let bb_rep = alice
        .send_blind_box_raffle_card(
            group.conv_id.clone(),
            "双人值班盲盒".into(),
            "抽完统一揭晓".into(),
            vec!["周六值班".into(), "周日值班".into()],
            lm_core::BlindBoxRevealMode::AfterAllDrawn,
            None,
        )
        .await
        .expect("send blind box");

    // Verify Bob receives `seed_commit` WITHOUT `host_seed_local` or `revealed_seed` before reveal!
    let bob_bb_msg = wait_event(&mut bob_ev, Duration::from_secs(4), |e| match e {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == bb_rep.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;
    let bob_bb_initial =
        lm_core::RaffleCardExtra::parse(bob_bb_msg.extra_json.as_deref().expect("bob bb extra"))
            .expect("parsed bob bb");
    assert!(!bob_bb_initial.seed_commit.is_empty());
    assert!(bob_bb_initial.host_seed_local.is_none());
    assert!(bob_bb_initial.revealed_seed.is_none());

    // Bob draws 1st lot -> AfterAllDrawn keeps lot_text hidden until all slots are drawn.
    let bob_after_draw_json = bob
        .draw_blind_box_lot(bb_rep.msg_id.clone())
        .await
        .expect("bob draws blind box lot");
    let bob_after_draw = lm_core::RaffleCardExtra::parse(&bob_after_draw_json).unwrap();
    assert_eq!(bob_after_draw.draws.len(), 1);
    assert!(
        bob_after_draw
            .draws
            .values()
            .next()
            .unwrap()
            .lot_text
            .is_none()
    );
    assert!(bob_after_draw.revealed_seed.is_none());

    // Alice (host) draws 2nd (final) lot -> automatically reveals `host_seed` to the whole group!
    let alice_final_json = alice
        .draw_blind_box_lot(bb_rep.msg_id.clone())
        .await
        .expect("alice draws final lot");
    let alice_final = lm_core::RaffleCardExtra::parse(&alice_final_json).unwrap();
    assert!(alice_final.finalized);
    assert!(alice_final.revealed_seed.is_some());
    assert!(lm_core::verify_blind_box(&bb_rep.msg_id, &alice_final).verified);

    // Wait for Bob to receive the auto-reveal and verify exact match with Alice!
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let bob_final = loop {
        if let Ok(Some(m)) = bob.storage().get_message(bb_rep.msg_id.clone()).await
            && let Some(e) = m
                .extra_json
                .as_deref()
                .and_then(lm_core::RaffleCardExtra::parse)
            && e.finalized
            && e.revealed_seed.is_some()
        {
            break e;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for blind box auto-reveal on Bob"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(lm_core::verify_blind_box(&bb_rep.msg_id, &bob_final).verified);
    assert_eq!(bob_final.draws, alice_final.draws);
    // Strict no-replacement: the 2 drawers MUST hold distinct slot indices (0 and 1).
    let slot_set: std::collections::HashSet<u16> =
        bob_final.draws.values().map(|d| d.slot_index).collect();
    assert_eq!(slot_set.len(), 2);

    // Charlie restarts on the SAME data_dir and syncs the group -> receives Blind Box + draws + reveal via SyncBatch!
    let charlie_back = LimesCore::start(make_node(2, dir_c.path(), "Charlie"))
        .await
        .expect("restart charlie");
    wait_for_user_online(&charlie_back, alice_uid, Duration::from_secs(6)).await;
    wait_for_user_online(&alice, charlie_uid, Duration::from_secs(6)).await;

    let _ = charlie_back
        .sync_group(group.group_id.clone())
        .await
        .expect("charlie sync_group");

    let charlie_bb_msg = charlie_back
        .storage()
        .get_message(bb_rep.msg_id.clone())
        .await
        .unwrap()
        .expect("charlie synced blind box message");
    let charlie_bb = lm_core::RaffleCardExtra::parse(
        charlie_bb_msg
            .extra_json
            .as_deref()
            .expect("charlie bb extra"),
    )
    .expect("parsed charlie bb");
    assert!(charlie_bb.finalized);
    assert_eq!(charlie_bb.revealed_seed, alice_final.revealed_seed);
    assert_eq!(charlie_bb.draws, alice_final.draws);
    assert!(lm_core::verify_blind_box(&bb_rep.msg_id, &charlie_bb).verified);

    alice.shutdown().await;
    bob.shutdown().await;
    charlie_back.shutdown().await;
    let _ = alice_ev.try_recv();
}

#[tokio::test]
async fn fix6_core_transfer_record_delete_and_clear_scopes() {
    let dir = TempDir::new("fix6-core-transfer-cleanup");
    let port = reserve_free_udp_ports(1)[0];
    let sub = SimulatedSubnet::with_port(
        "lan-fix6",
        Ipv4Addr::new(192, 168, 96, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        port,
    );
    let cfg = fast_loopback_config(dir.path(), "Fix6User", "Fix6-PC", DeviceType::Desktop, sub);
    let core = LimesCore::start(cfg).await.expect("start core");

    let conv_id = "self".to_string();
    core.storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: lm_storage::ConversationType::SelfChat,
            title: "我的设备".to_string(),
            is_pinned: true,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        })
        .await
        .expect("conv");
    core.storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: "m_fix6_1".to_string(),
                conv_id: conv_id.clone(),
                sender_uid: id_to_hex(&core.user_id()),
                sender_did: id_to_hex(&core.device_id()),
                msg_type: lm_storage::MessageType::File,
                content: "方案.pdf".to_string(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Delivered,
                created_at: 1000,
                sort_ts: 1000,
                extra_json: None,
            },
            None,
        )
        .await
        .expect("msg");

    let real_file = dir.path().join("方案.pdf");
    std::fs::write(&real_file, b"PDF-CONTENT").expect("write file");
    let real_path = real_file.to_string_lossy().into_owned();

    for (tid, st) in [
        ("t_done", lm_storage::TransferState::Done),
        ("t_fail", lm_storage::TransferState::Failed),
        ("t_cancel", lm_storage::TransferState::Canceled),
        ("t_running", lm_storage::TransferState::Transferring),
    ] {
        core.storage()
            .upsert_file_transfer(lm_storage::FileTransferRecord {
                transfer_id: tid.to_string(),
                msg_id: "m_fix6_1".to_string(),
                direction: lm_storage::TransferDirection::Send,
                peer_did: id_to_hex(&core.device_id()),
                file_name: "方案.pdf".to_string(),
                rel_path: String::new(),
                total_size: 11,
                chunk_size: 1024,
                blake3_hash: None,
                local_path: real_path.clone(),
                chunk_bitmap: vec![],
                transferred: 11,
                state: st,
                updated_at: 1000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert ft");
    }

    // Active transfer cannot be deleted directly.
    assert!(
        core.delete_transfer_record("t_running".to_string())
            .await
            .is_err()
    );

    // Ended transfer can be deleted without touching disk file.
    assert!(
        core.delete_transfer_record("t_done".to_string())
            .await
            .expect("delete done")
    );
    assert!(real_file.is_file());

    // Bulk clear failed & canceled leaves active transfer intact.
    let cleared = core
        .clear_transfer_records(lm_core::TransferCleanupScope::FailedAndCanceled)
        .await
        .expect("clear failed/canceled");
    assert_eq!(cleared, 2);
    assert!(real_file.is_file());

    let remaining = core
        .storage()
        .list_all_file_transfers_with_conv()
        .await
        .expect("list");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].0.transfer_id, "t_running");

    // Soft-hide guarantee: chat message bubbles, conversation media library, global search &
    // direct lookup must STILL return every cleared transfer record with intact `local_path`!
    let msg_transfers = core
        .storage()
        .list_file_transfers_for_message("m_fix6_1".to_string())
        .await
        .expect("list for message");
    assert_eq!(msg_transfers.len(), 4);
    for tid in ["t_done", "t_fail", "t_cancel", "t_running"] {
        let hit = msg_transfers
            .iter()
            .find(|ft| ft.transfer_id == tid)
            .expect("cleared transfer must still be linked to chat message");
        assert_eq!(hit.local_path, real_path);
        assert_eq!(hit.file_name, "方案.pdf");
    }
    let conv_media = core
        .storage()
        .list_conversation_transfers(conv_id.clone(), 20)
        .await
        .expect("conv media");
    assert_eq!(conv_media.len(), 4);
    let search_hits = core
        .storage()
        .search_file_transfers("方案".to_string(), None, 20)
        .await
        .expect("search transfers");
    assert_eq!(search_hits.len(), 4);
    assert!(
        core.storage()
            .get_file_transfer("t_done".to_string())
            .await
            .expect("get transfer")
            .is_some()
    );

    core.shutdown().await;
}

// ===========================================================================
// Task 1: Same-Account Multi-Device Live Bidirectional Profile Sync + LWW
// ===========================================================================

#[tokio::test]
async fn same_account_profile_live_bidirectional_sync_and_lww() {
    let dir_pc = TempDir::new("prof-sync-pc");
    let dir_phone = TempDir::new("prof-sync-phone");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_pc.path(),
            "林工",
            "Office-PC",
            DeviceType::Desktop,
            Box::new(|cfg| {
                cfg.department = "规划一所".to_string();
            }),
        ),
        (
            dir_phone.path(),
            "未配对手机",
            "Android-Phone",
            DeviceType::Android,
            Box::new(|_| {}),
        ),
    ])
    .await;

    let phone = nodes.pop().unwrap();
    let pc = nodes.pop().unwrap();

    wait_for_peer(&pc, phone.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&phone, pc.device_id(), Duration::from_secs(6)).await;

    // Pair phone to PC's account.
    let qr = pc.create_pairing_qr().await.expect("create qr");
    phone.pair_with_qr(&qr).await.expect("pair phone");
    assert_eq!(phone.user_id(), pc.user_id());

    // Wait for discovery routes under the new shared user_id to converge.
    let ok_pc = wait_until(Duration::from_secs(6), || {
        pc.online_devices_for_user(pc.user_id())
            .contains(&phone.device_id())
    })
    .await;
    assert!(ok_pc, "pc should see paired phone under same user_id");
    let ok_phone = wait_until(Duration::from_secs(6), || {
        phone
            .online_devices_for_user(phone.user_id())
            .contains(&pc.device_id())
    })
    .await;
    assert!(ok_phone, "phone should see pc under same user_id");

    let mut pc_ev = pc.subscribe();
    let mut phone_ev = phone.subscribe();

    // 1. Desktop PC updates display_name, department, status_text, offline_notice, and custom avatar.
    let avatar_v1 = b"\x89PNG\r\n\x1a\navatar-desktop-v1-bytes".to_vec();
    let avatar_v1_hash_hex = id_to_hex(&blake3_hash(&avatar_v1));
    pc.update_profile(
        Some("林工（总图）".to_string()),
        Some("总图设计院".to_string()),
        Some("正在出图审校".to_string()),
        Some("下午两点评审，急事留言".to_string()),
        Some(avatar_v1.clone()),
    )
    .await
    .expect("pc update_profile");

    // Phone must receive live `SelfProfileUpdated` and hot-update memory, CAS, SQLite & identity.key!
    let phone_synced = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            profile_version,
            ..
        } if display_name == "林工（总图）" => Some((
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            profile_version,
        )),
        _ => None,
    })
    .await;
    assert_eq!(phone_synced.1, "总图设计院");
    assert_eq!(phone_synced.2.as_deref(), Some(avatar_v1_hash_hex.as_str()));
    assert_eq!(phone_synced.3, "正在出图审校");
    assert_eq!(phone_synced.4, "下午两点评审，急事留言");

    let (p_name, p_dept, p_status, p_offline, _) = phone.local_profile();
    assert_eq!(p_name, "林工（总图）");
    assert_eq!(p_dept, "总图设计院");
    assert_eq!(p_status, "正在出图审校");
    assert_eq!(p_offline, "下午两点评审，急事留言");
    assert_eq!(
        phone.local_avatar_hash().as_deref(),
        Some(avatar_v1_hash_hex.as_str())
    );
    assert!(
        lm_storage::cas_object_path(&dir_phone.path().join("cas"), &avatar_v1_hash_hex)
            .unwrap()
            .is_file()
    );

    // Verify phone's SQLite peers table & identity.key were updated too.
    let phone_self_peer = phone
        .storage()
        .get_peer(id_to_hex(&phone.user_id()))
        .await
        .unwrap()
        .expect("phone self peer row");
    assert_eq!(phone_self_peer.display_name, "林工（总图）");
    assert_eq!(phone_self_peer.department, "总图设计院");
    assert_eq!(phone_self_peer.offline_notice, "下午两点评审，急事留言");

    let phone_id_reloaded = lm_core::CoreIdentity::load_or_create(
        &dir_phone.path().join("identity.key"),
        "",
        "",
        "",
        DeviceType::Android,
    )
    .expect("reload phone identity.key");
    assert_eq!(phone_id_reloaded.display_name(), "林工（总图）");
    assert_eq!(phone_id_reloaded.department(), "总图设计院");

    // 2. Reverse direction: Phone modifies nickname, status_text, offline_notice & a new avatar ->
    //    Desktop PC must receive `SelfProfileUpdated` and hot-update immediately!
    let avatar_v2 = b"\x89PNG\r\n\x1a\navatar-phone-v2-bytes-updated".to_vec();
    let avatar_v2_hash_hex = id_to_hex(&blake3_hash(&avatar_v2));
    phone
        .update_profile(
            Some("林工（外业）".to_string()),
            Some("市政交通所".to_string()),
            Some("现场踏勘中".to_string()),
            Some("外业中，回院后处理".to_string()),
            Some(avatar_v2.clone()),
        )
        .await
        .expect("phone update_profile");

    let pc_synced = wait_event(&mut pc_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            ..
        } if display_name == "林工（外业）" => Some((
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
        )),
        _ => None,
    })
    .await;
    assert_eq!(pc_synced.1, "市政交通所");
    assert_eq!(pc_synced.2.as_deref(), Some(avatar_v2_hash_hex.as_str()));
    assert_eq!(pc_synced.3, "现场踏勘中");
    assert_eq!(pc_synced.4, "外业中，回院后处理");

    let (c_name, c_dept, c_status, c_offline, _) = pc.local_profile();
    assert_eq!(c_name, "林工（外业）");
    assert_eq!(c_dept, "市政交通所");
    assert_eq!(c_status, "现场踏勘中");
    assert_eq!(c_offline, "外业中，回院后处理");
    assert_eq!(
        pc.local_avatar_hash().as_deref(),
        Some(avatar_v2_hash_hex.as_str())
    );
    assert!(
        lm_storage::cas_object_path(&dir_pc.path().join("cas"), &avatar_v2_hash_hex)
            .unwrap()
            .is_file()
    );

    let pc_id_reloaded = lm_core::CoreIdentity::load_or_create(
        &dir_pc.path().join("identity.key"),
        "",
        "",
        "",
        DeviceType::Desktop,
    )
    .expect("reload pc identity.key");
    assert_eq!(pc_id_reloaded.display_name(), "林工（外业）");
    assert_eq!(pc_id_reloaded.department(), "市政交通所");

    // 3. Verify offline same-version LWW conflict resolution:
    //    Shutdown phone, let PC stay at current version, restart phone on same data_dir,
    //    both bump profile_version by +1 while disconnected (same version, different updated_at_ms);
    //    when reconnected, the later updated_at_ms wins deterministically on BOTH devices!
    let phone_quic_dir = dir_phone.path().to_path_buf();
    phone.shutdown().await;
    sleep(Duration::from_millis(80)).await;

    // PC updates first (smaller updated_at_ms).
    let pc_offline_sync = pc
        .update_profile(
            Some("林工-早改版本".to_string()),
            None,
            Some("早改状态".to_string()),
            None,
            None,
        )
        .await
        .expect("pc offline edit");
    let target_ver = pc_offline_sync.profile_version;

    // Wait a tiny bit so phone's later edit strictly gets a higher `updated_at_ms`.
    sleep(Duration::from_millis(40)).await;

    // Start phone back on a different isolated UDP port first so it edits offline at the SAME profile_version.
    let isolated_port = reserve_free_udp_ports(1)[0];
    let iso_sub = SimulatedSubnet::with_port(
        "lan-iso",
        Ipv4Addr::new(192, 168, 99, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        isolated_port,
    );
    let phone_iso_cfg = fast_loopback_config(
        &phone_quic_dir,
        "ignored",
        "Android-Phone",
        DeviceType::Android,
        iso_sub,
    );
    let phone_iso = LimesCore::start(phone_iso_cfg)
        .await
        .expect("start isolated phone");
    let phone_offline_sync = phone_iso
        .update_profile(
            Some("林工-晚改胜出".to_string()),
            None,
            Some("晚改状态胜出".to_string()),
            None,
            None,
        )
        .await
        .expect("phone offline edit");
    assert_eq!(phone_offline_sync.profile_version, target_ver);
    assert!(phone_offline_sync.updated_at_ms > pc_offline_sync.updated_at_ms);

    // Re-connect phone directly to PC's simulated subnet UDP address so PC receives its updated beacon.
    let pc_sim_udp_addr = SocketAddr::new(
        IpAddr::V4(test_bind_ip()),
        pc.simulated_subnet_addrs()[0].2.port(),
    );
    phone_iso.shutdown().await;
    let reconn_port = reserve_free_udp_ports(1)[0];
    let reconn_sub = SimulatedSubnet::with_port(
        "lan1",
        Ipv4Addr::new(192, 168, 20, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        reconn_port,
    )
    .with_targets(vec![pc_sim_udp_addr]);
    let mut phone_reconn_cfg = fast_loopback_config(
        &phone_quic_dir,
        "ignored",
        "Android-Phone",
        DeviceType::Android,
        reconn_sub,
    );
    phone_reconn_cfg.static_peers = vec![pc.quic_addr()];
    let phone_reconn = LimesCore::start(phone_reconn_cfg)
        .await
        .expect("restart phone reconnected");

    // PC must adopt "林工-晚改胜出" via LWW tie-breaking even though profile_version is identical!
    let pc_lww_ok = wait_until(Duration::from_secs(6), || {
        pc.local_profile().0 == "林工-晚改胜出"
    })
    .await;
    assert!(
        pc_lww_ok,
        "PC should adopt same-version ProfileSync with higher updated_at_ms (got '{}')",
        pc.local_profile().0
    );
    assert_eq!(phone_reconn.local_profile().0, "林工-晚改胜出");

    pc.shutdown().await;
    phone_reconn.shutdown().await;
}

// ===========================================================================
// Task 2: V1.1-A LAN P2P Ed25519 Signed Auto-Update E2E & Security Guards
// ===========================================================================

#[tokio::test]
async fn v11a_signed_lan_p2p_auto_update_e2e_and_security_guards() {
    use lm_crypto::ReleasePublisherKeypair;
    use lm_proto::{ReleaseManifest, current_target_platform};

    let publisher = ReleasePublisherKeypair::generate();
    let forged_publisher = ReleasePublisherKeypair::generate();
    let trusted_pks = vec![publisher.public_key()];
    let platform = current_target_platform().to_string();

    let dir_seeder = TempDir::new("upd-seeder");
    let dir_client = TempDir::new("upd-client");
    let dir_newer = TempDir::new("upd-newer");
    let dir_staging = TempDir::new("upd-staging");

    let trusted_a = trusted_pks.clone();
    let trusted_b = trusted_pks.clone();
    let trusted_c = trusted_pks.clone();
    let plat_a = platform.clone();
    let plat_b = platform.clone();
    let plat_c = platform.clone();

    let mut nodes = start_lan_cluster(vec![
        (
            dir_seeder.path(),
            "发布者节点",
            "Publisher-PC",
            DeviceType::Desktop,
            Box::new(move |cfg| {
                cfg.app_version = "0.2.0".to_string();
                cfg.trusted_release_pks = trusted_a;
                cfg.update_target_platform = Some(plat_a);
            }),
        ),
        (
            dir_client.path(),
            "旧版本同事",
            "Colleague-PC",
            DeviceType::Desktop,
            Box::new(move |cfg| {
                cfg.app_version = "0.1.0".to_string();
                cfg.trusted_release_pks = trusted_b;
                cfg.update_target_platform = Some(plat_b);
            }),
        ),
        (
            dir_newer.path(),
            "高版本同事",
            "Newer-PC",
            DeviceType::Desktop,
            Box::new(move |cfg| {
                cfg.app_version = "0.3.0".to_string();
                cfg.trusted_release_pks = trusted_c;
                cfg.update_target_platform = Some(plat_c);
            }),
        ),
    ])
    .await;

    let newer = nodes.pop().unwrap();
    let client = nodes.pop().unwrap();
    let seeder = nodes.pop().unwrap();

    wait_for_peer(&seeder, client.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&client, seeder.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&newer, seeder.device_id(), Duration::from_secs(6)).await;

    // Build a multi-chunk (~200 KiB with 64 KiB chunks) dummy installer.
    let installer_bytes: Vec<u8> = (0..204_800u32).map(|i| ((i * 31) % 251) as u8).collect();
    let valid_installer = dir_staging.path().join("Limes_0.2.0_x64-setup.exe");
    std::fs::write(&valid_installer, &installer_bytes).unwrap();

    let valid_manifest: ReleaseManifest = publisher
        .sign_release_file(
            &valid_installer,
            "0.2.0".to_string(),
            "0.1.0".to_string(),
            platform.clone(),
            "1. 支持局域网安全自动更新\n2. 多端资料实时双向同步".to_string(),
            1_766_000_000_000,
        )
        .expect("sign valid installer");
    let valid_manifest_path = dir_staging.path().join("Rete_0.2.0.rete-release.json");
    std::fs::write(
        &valid_manifest_path,
        serde_json::to_string_pretty(&valid_manifest.to_json_model()).unwrap(),
    )
    .unwrap();

    // Guard 1: Tampered installer must be rejected by import_signed_release and never shared.
    let mut tampered_bytes = installer_bytes.clone();
    tampered_bytes[12_345] ^= 0xAA;
    let tampered_installer = dir_staging.path().join("Limes_0.2.0_tampered.exe");
    std::fs::write(&tampered_installer, &tampered_bytes).unwrap();
    assert!(
        seeder
            .import_signed_release(tampered_installer, valid_manifest_path.clone())
            .await
            .is_err(),
        "tampered installer MUST be rejected before sharing"
    );
    assert!(seeder.update_status().shared_release.is_none());

    // Guard 2: Forged publisher keypair must be rejected by import_signed_release.
    let forged_manifest = forged_publisher
        .sign_release_file(
            &valid_installer,
            "0.2.0".to_string(),
            "0.1.0".to_string(),
            platform.clone(),
            "forged".to_string(),
            1_766_000_000_000,
        )
        .expect("sign with forged key");
    let forged_manifest_path = dir_staging.path().join("forged.rete-release.json");
    std::fs::write(
        &forged_manifest_path,
        serde_json::to_string_pretty(&forged_manifest.to_json_model()).unwrap(),
    )
    .unwrap();
    assert!(
        seeder
            .import_signed_release(valid_installer.clone(), forged_manifest_path)
            .await
            .is_err(),
        "forged publisher key MUST be rejected before sharing"
    );
    assert!(seeder.update_status().shared_release.is_none());

    // Subscribe to client events before importing the genuine signed release.
    let mut client_ev = client.subscribe();

    // Step 3: Import genuine signed release on Publisher Node -> broadcasts UpdateAnnounce.
    let imported = seeder
        .import_signed_release(valid_installer, valid_manifest_path)
        .await
        .expect("import genuine signed release");
    assert_eq!(imported.version, "0.2.0");
    assert!(seeder.update_status().shared_release.is_some());

    // Step 4: Colleague Node (v0.1.0) discovers v0.2.0 via LAN UpdateAnnounce.
    let announced = wait_event(&mut client_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::UpdateAvailable { manifest, .. } if manifest.version == "0.2.0" => {
            Some(manifest)
        }
        _ => None,
    })
    .await;
    assert_eq!(announced.blake3_hash, valid_manifest.blake3_hash);

    // Step 5: Colleague Node pulls installer over QUIC Stream 0x02 (.part -> atomic rename -> dual verify).
    client
        .download_available_update()
        .await
        .expect("start P2P update download");

    let (ready_manifest, pkg_path) =
        wait_event(&mut client_ev, Duration::from_secs(10), |ev| match ev {
            CoreEvent::UpdateReadyToInstall {
                manifest,
                package_path,
            } => Some((manifest, package_path)),
            CoreEvent::UpdateDownloadFailed { reason, .. } => {
                panic!("update download failed unexpectedly: {reason}")
            }
            _ => None,
        })
        .await;
    assert_eq!(ready_manifest.version, "0.2.0");
    assert!(pkg_path.is_file());
    assert_eq!(std::fs::read(&pkg_path).unwrap(), installer_bytes);

    // Final pre-install verification passes.
    let (verified_m, verified_path) = client
        .verify_ready_update_package()
        .await
        .expect("final verify_ready_update_package");
    assert_eq!(verified_m.version, "0.2.0");
    assert_eq!(verified_path, pkg_path);
    assert_eq!(
        client.update_status().download_phase,
        lm_core::UpdateDownloadPhase::ReadyToInstall
    );

    // Verify P2P update download did NOT pollute chat messages or file_transfers DB tables!
    let client_transfers = client
        .storage()
        .list_all_file_transfers_with_conv()
        .await
        .expect("list transfers");
    assert!(
        client_transfers.is_empty(),
        "update package transfer must not create chat file_transfers rows"
    );

    // Step 6: Downgrade protection — Newer Node (v0.3.0) MUST ignore v0.2.0 even after explicit check.
    let _ = newer.check_lan_updates().await;
    sleep(Duration::from_millis(350)).await;
    assert!(
        newer.update_status().available_update.is_none(),
        "v0.3.0 node must reject downgrade to v0.2.0"
    );

    // Step 7: Safe exit handoff executes SQLite WAL checkpoint cleanly.
    client
        .prepare_for_exit()
        .await
        .expect("prepare_for_exit WAL checkpoint");

    seeder.shutdown().await;
    newer.shutdown().await;
}

// ===========================================================================
// Test 15: V1.1-B Shared Cabinet (ACL, Passcode Rate-Limit, Sandbox, Stream 0x02 Pull)
// ===========================================================================

#[tokio::test]
async fn v1_1_b_shared_cabinet_acl_passcode_sandbox_and_stream02_pull() {
    use lm_core::{PasscodeUpdate, UpsertShareCabinetInput};
    use lm_proto::ShareErrorCode;
    use lm_storage::{ShareVisibility, TransferState};

    let dir_a = TempDir::new("v11b-alice");
    let dir_b = TempDir::new("v11b-bob");
    let dir_c = TempDir::new("v11b-charlie");
    let dir_share_parent = TempDir::new("v11b-share-fs");

    let shared_root = dir_share_parent.path().join("project_docs");
    let nested_dir = shared_root.join("图纸");
    let outside_secret = dir_share_parent.path().join("outside_secret");
    std::fs::create_dir_all(&nested_dir).unwrap();
    std::fs::create_dir_all(&outside_secret).unwrap();

    let payload_bytes: Vec<u8> = (0..(1536 * 1024))
        .map(|i| ((i * 73 + 19) % 251) as u8)
        .collect();
    std::fs::write(nested_dir.join("控规总图_v3.bin"), &payload_bytes).unwrap();
    std::fs::write(shared_root.join("说明.txt"), b"readonly cabinet readme").unwrap();
    std::fs::write(outside_secret.join("机密工资表.txt"), b"DO_NOT_LEAK").unwrap();

    // Plant an escaping Windows Junction / Unix symlink inside the shared directory.
    let escape_link = shared_root.join("escape_link");
    let created_link = {
        #[cfg(target_os = "windows")]
        {
            std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &escape_link.to_string_lossy(),
                    &outside_secret.to_string_lossy(),
                ])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside_secret, &escape_link).is_ok()
        }
    };
    assert!(
        created_link,
        "failed to create test escape junction/symlink"
    );

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_c.path(),
            "Charlie",
            "Charlie-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let charlie = nodes.pop().unwrap();
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    let alice_uid = alice.user_id();
    let alice_did = alice.device_id();
    let bob_uid = bob.user_id();
    let charlie_uid = charlie.user_id();

    wait_for_user_online(&alice, bob_uid, Duration::from_secs(6)).await;
    wait_for_user_online(&alice, charlie_uid, Duration::from_secs(6)).await;
    wait_for_user_online(&bob, alice_uid, Duration::from_secs(6)).await;
    wait_for_user_online(&charlie, alice_uid, Duration::from_secs(6)).await;

    // 1. Alice configures a password-protected cabinet visible ONLY to Bob.
    let cab = alice
        .upsert_local_share_cabinet(UpsertShareCabinetInput {
            share_id: None,
            name: "规划图纸柜".to_string(),
            root_path: shared_root.clone(),
            enabled: true,
            visibility: ShareVisibility::SelectedTargets,
            allowed_user_ids: vec![lm_core::id_to_hex(&bob_uid)],
            allowed_group_ids: Vec::new(),
            passcode: PasscodeUpdate::Set("Office#2026".to_string()),
        })
        .await
        .expect("alice create cabinet");
    assert!(cab.enabled);
    assert!(cab.has_passcode);
    assert_eq!(
        cab.file_count, 2,
        "must not count files inside escaping junction"
    );

    // Verify limes.toml persisted cabinet WITHOUT plaintext passcode!
    let raw_toml =
        std::fs::read_to_string(alice.storage().layout().config_path()).expect("read limes.toml");
    assert!(raw_toml.contains("规划图纸柜"));
    assert!(!raw_toml.contains("Office#2026"));

    // 2. Discovery respects access visibility: Bob sees it; Charlie does NOT.
    let bob_cabs = bob
        .discover_remote_share_cabinets()
        .await
        .expect("bob discover");
    assert_eq!(bob_cabs.len(), 1);
    assert_eq!(bob_cabs[0].summary.share_id, cab.share_id);
    assert!(bob_cabs[0].summary.requires_passcode);

    let charlie_cabs = charlie
        .discover_remote_share_cabinets()
        .await
        .expect("charlie discover");
    assert!(
        charlie_cabs.is_empty(),
        "unauthorized Charlie must not see Bob-only cabinet"
    );
    let charlie_probe = charlie
        .browse_remote_share_dir(
            alice_did,
            cab.share_id.clone(),
            String::new(),
            Some("Office#2026".to_string()),
        )
        .await
        .expect("charlie probe reply");
    assert_eq!(charlie_probe.error, Some(ShareErrorCode::AccessDenied));

    // 3. Passcode auth & constant-time verification + failure rate-limiting.
    let no_code = bob
        .browse_remote_share_dir(alice_did, cab.share_id.clone(), String::new(), None)
        .await
        .expect("no code reply");
    assert_eq!(no_code.error, Some(ShareErrorCode::AuthRequired));

    // Create a second cabinet to test 5-failure lockout independently so Bob can still browse `cab`.
    let lock_cab = alice
        .upsert_local_share_cabinet(UpsertShareCabinetInput {
            share_id: None,
            name: "限频测试柜".to_string(),
            root_path: shared_root.clone(),
            enabled: true,
            visibility: ShareVisibility::AllPeers,
            allowed_user_ids: Vec::new(),
            allowed_group_ids: Vec::new(),
            passcode: PasscodeUpdate::Set("RightPass".to_string()),
        })
        .await
        .expect("create lock_cab");

    for _ in 0..4 {
        let bad = bob
            .browse_remote_share_dir(
                alice_did,
                lock_cab.share_id.clone(),
                String::new(),
                Some("WrongPass".to_string()),
            )
            .await
            .expect("wrong pass reply");
        assert_eq!(bad.error, Some(ShareErrorCode::InvalidPasscode));
    }
    let locked = bob
        .browse_remote_share_dir(
            alice_did,
            lock_cab.share_id.clone(),
            String::new(),
            Some("WrongPass".to_string()),
        )
        .await
        .expect("5th failure locks out");
    assert!(matches!(
        locked.error,
        Some(ShareErrorCode::RateLimited {
            retry_after_secs
        }) if retry_after_secs > 0
    ));
    // Even the RIGHT password is blocked while locked out!
    let still_locked = bob
        .browse_remote_share_dir(
            alice_did,
            lock_cab.share_id.clone(),
            String::new(),
            Some("RightPass".to_string()),
        )
        .await
        .expect("locked out reply");
    assert!(matches!(
        still_locked.error,
        Some(ShareErrorCode::RateLimited { .. })
    ));

    // 4. Bob browses & searches `cab` with correct passcode; escaping junction MUST be invisible & blocked.
    let list_root = bob
        .browse_remote_share_dir(
            alice_did,
            cab.share_id.clone(),
            String::new(),
            Some("Office#2026".to_string()),
        )
        .await
        .expect("bob list root");
    assert_eq!(list_root.error, None);
    let names: Vec<&str> = list_root.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["图纸", "说明.txt"]);

    // Direct escape via junction MUST fail with InvalidPath!
    let escape_browse = bob
        .browse_remote_share_dir(
            alice_did,
            cab.share_id.clone(),
            "escape_link".to_string(),
            Some("Office#2026".to_string()),
        )
        .await
        .expect("escape browse reply");
    assert_eq!(escape_browse.error, Some(ShareErrorCode::InvalidPath));

    let escape_pull = bob
        .pull_remote_share_file(
            alice_did,
            cab.share_id.clone(),
            "escape_link/机密工资表.txt".to_string(),
            Some("Office#2026".to_string()),
        )
        .await;
    assert!(
        escape_pull.is_err(),
        "pulling through escaping junction MUST be rejected"
    );

    // Search finds nested Chinese file and never leaks outside secrets.
    let search_hit = bob
        .search_remote_share_files(
            alice_did,
            cab.share_id.clone(),
            "总图".to_string(),
            String::new(),
            Some("Office#2026".to_string()),
            20,
        )
        .await
        .expect("bob search");
    assert_eq!(search_hit.error, None);
    assert_eq!(search_hit.entries.len(), 1);
    assert_eq!(search_hit.entries[0].rel_path, "图纸/控规总图_v3.bin");

    let search_secret = bob
        .search_remote_share_files(
            alice_did,
            cab.share_id.clone(),
            "工资".to_string(),
            String::new(),
            Some("Office#2026".to_string()),
            20,
        )
        .await
        .expect("bob search secret");
    assert!(search_secret.entries.is_empty());

    // 5. Bob pulls 1.5 MiB nested file over QUIC Stream 0x02 -> verified atomic rename + Transfer Center record.
    let mut bob_ev = bob.subscribe();
    let started = bob
        .pull_remote_share_file(
            alice_did,
            cab.share_id.clone(),
            "图纸/控规总图_v3.bin".to_string(),
            Some("Office#2026".to_string()),
        )
        .await
        .expect("bob pull file");
    assert_eq!(started.file_name, "控规总图_v3.bin");
    assert_eq!(started.file_size, payload_bytes.len() as u64);

    let saved_path = wait_event(&mut bob_ev, Duration::from_secs(10), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == started.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert!(saved_path.is_file());
    assert_eq!(std::fs::read(&saved_path).unwrap(), payload_bytes);

    // Unified into Transfer Center (`file_transfers` table) WITHOUT polluting chat conversations!
    let bob_transfers = bob
        .storage()
        .list_all_file_transfers_with_conv()
        .await
        .unwrap();
    let matched_ft = bob_transfers
        .iter()
        .find(|(ft, _)| ft.transfer_id == started.transfer_id)
        .expect("shared cabinet pull must appear in Transfer Center");
    assert_eq!(matched_ft.0.state, TransferState::Done);

    let bob_convs = bob.storage().list_conversations().await.unwrap();
    assert!(
        bob_convs
            .iter()
            .all(|c| c.conv_id != lm_storage::SHARE_CABINET_CONV_ID),
        "hidden share anchor conversation must never appear in chat sidebar"
    );

    // 6. Pausing cabinet blocks further access; removing cleans config while keeping disk intact.
    alice
        .set_local_share_cabinet_enabled(&cab.share_id, false)
        .await
        .expect("pause cabinet");
    let paused_resp = bob
        .browse_remote_share_dir(
            alice_did,
            cab.share_id.clone(),
            String::new(),
            Some("Office#2026".to_string()),
        )
        .await
        .expect("paused reply");
    assert_eq!(paused_resp.error, Some(ShareErrorCode::Paused));

    assert!(
        alice
            .remove_local_share_cabinet(&cab.share_id)
            .await
            .expect("remove cabinet")
    );
    assert!(shared_root.join("说明.txt").is_file());

    alice.shutdown().await;
    bob.shutdown().await;
    charlie.shutdown().await;
}

// ===========================================================================
// Test 16: V1.1-B Cross-Subnet Relayed Shared Cabinet Browse & Stream 0x02 Pull
// ===========================================================================

#[tokio::test]
async fn v1_1_b_shared_cabinet_cross_subnet_relayed_browse_and_pull() {
    use lm_core::{PasscodeUpdate, UpsertShareCabinetInput};
    use lm_storage::ShareVisibility;

    let dir_a = TempDir::new("xshare-host");
    let dir_b = TempDir::new("xshare-bridge");
    let dir_c = TempDir::new("xshare-client");
    let dir_docs = TempDir::new("xshare-docs");

    let file_bytes: Vec<u8> = (0..(256 * 1024))
        .map(|i| ((i * 29 + 7) % 251) as u8)
        .collect();
    std::fs::write(dir_docs.path().join("跨网段方案.pdf"), &file_bytes).unwrap();

    let ports = reserve_free_udp_ports(4);
    let (p_a, p_b1, p_b2, p_c) = (ports[0], ports[1], ports[2], ports[3]);
    let bind_ip = test_bind_ip();
    let addr_a = SocketAddr::new(IpAddr::V4(bind_ip), p_a);
    let addr_b1 = SocketAddr::new(IpAddr::V4(bind_ip), p_b1);
    let addr_b2 = SocketAddr::new(IpAddr::V4(bind_ip), p_b2);
    let addr_c = SocketAddr::new(IpAddr::V4(bind_ip), p_c);

    let sub_a = SimulatedSubnet::with_port(
        "wired",
        Ipv4Addr::new(192, 168, 10, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_a,
    )
    .with_targets(vec![addr_b1]);
    let sub_b1 = SimulatedSubnet::with_port(
        "wired",
        Ipv4Addr::new(192, 168, 10, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_b1,
    )
    .with_targets(vec![addr_a]);
    let sub_b2 = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 20, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_b2,
    )
    .with_targets(vec![addr_c]);
    let sub_c = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 20, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_c,
    )
    .with_targets(vec![addr_b2]);

    let cfg_a = fast_loopback_config(
        dir_a.path(),
        "WiredHost",
        "PC-A",
        DeviceType::Desktop,
        sub_a,
    );
    let mut cfg_b = fast_loopback_config(
        dir_b.path(),
        "Bridge",
        "Bridge-PC",
        DeviceType::Desktop,
        sub_b1,
    );
    cfg_b.simulated_subnets.push(sub_b2);
    let cfg_c = fast_loopback_config(
        dir_c.path(),
        "WifiColleague",
        "PC-C",
        DeviceType::Desktop,
        sub_c,
    );

    let node_a = LimesCore::start(cfg_a).await.expect("start host A");
    let node_b = LimesCore::start(cfg_b).await.expect("start bridge B");
    let node_c = LimesCore::start(cfg_c).await.expect("start client C");

    let uid_a = node_a.user_id();
    let did_a = node_a.device_id();
    let uid_c = node_c.user_id();

    // Wait for Bridge Gossip to make A reachable from C via Route::Relayed!
    wait_for_user_online(&node_c, uid_a, Duration::from_secs(8)).await;
    wait_for_user_online(&node_a, uid_c, Duration::from_secs(8)).await;

    let route_to_a = node_c
        .routes()
        .into_iter()
        .find(|r| r.device_id == did_a)
        .expect("C has route to A");
    assert!(
        route_to_a.route.is_relayed(),
        "C must reach A via dual-NIC bridge relay"
    );

    let cab = node_a
        .upsert_local_share_cabinet(UpsertShareCabinetInput {
            share_id: None,
            name: "跨网段共享资料".to_string(),
            root_path: dir_docs.path().to_path_buf(),
            enabled: true,
            visibility: ShareVisibility::AllPeers,
            allowed_user_ids: Vec::new(),
            allowed_group_ids: Vec::new(),
            passcode: PasscodeUpdate::Clear,
        })
        .await
        .expect("A opens shared cabinet");

    let discovered = node_c
        .discover_remote_share_cabinets()
        .await
        .expect("C discovers relayed cabinet");
    assert_eq!(discovered.len(), 1);
    assert!(discovered[0].route.is_relayed());
    assert_eq!(discovered[0].summary.share_id, cab.share_id);

    let listing = node_c
        .browse_remote_share_dir(did_a, cab.share_id.clone(), String::new(), None)
        .await
        .expect("C browses relayed cabinet");
    assert_eq!(listing.error, None);
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].name, "跨网段方案.pdf");

    let mut c_ev = node_c.subscribe();
    let started = node_c
        .pull_remote_share_file(
            did_a,
            cab.share_id.clone(),
            "跨网段方案.pdf".to_string(),
            None,
        )
        .await
        .expect("C pulls relayed file");

    let saved = wait_event(&mut c_ev, Duration::from_secs(10), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == started.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(std::fs::read(&saved).unwrap(), file_bytes);

    // Bridge relayed bytes without writing anything to Bridge's RecvFiles!
    let bridge_stats = node_b.relay_stats().expect("bridge relay stats");
    assert!(bridge_stats.total_bytes_relayed >= file_bytes.len() as u64);

    node_a.shutdown().await;
    node_b.shutdown().await;
    node_c.shutdown().await;
}

// ===========================================================================
// Test 17: Session 8B On-Demand File Pull (Android >20MB Deferred Card),
//          Missing Source Graceful Error, Unauthorized Rejection, and Pause/Resume
// ===========================================================================

#[tokio::test]
async fn session_8b_android_deferred_card_on_demand_pull_missing_source_and_auth() {
    use lm_proto::{CAP_ON_DEMAND_FILE_PULL, FilePullRequest, FilePullResponse};

    let dir_desktop = TempDir::new("s8b-desktop");
    let dir_android = TempDir::new("s8b-android");
    let dir_stranger = TempDir::new("s8b-stranger");
    let dir_src = TempDir::new("s8b-src");
    let dir_custom_save = TempDir::new("s8b-save");

    // 1. Create a 256 KiB payload and configure Android auto-accept override to 64 KiB
    //    (with manual_confirm_wait_timeout = Duration::ZERO, matching real Android >20MB cards).
    let file_ok_bytes: Vec<u8> = (0..(256 * 1024))
        .map(|i| ((i * 37 + 13) % 251) as u8)
        .collect();
    let file_ok_path = dir_src.path().join("设计终版图纸.pdf");
    std::fs::write(&file_ok_path, &file_ok_bytes).unwrap();

    let file_missing_bytes: Vec<u8> = (0..(192 * 1024))
        .map(|i| ((i * 19 + 5) % 251) as u8)
        .collect();
    let file_missing_path = dir_src.path().join("已移动附件.zip");
    std::fs::write(&file_missing_path, &file_missing_bytes).unwrap();

    let ports = reserve_free_udp_ports(3);
    let (p_d, p_a, p_s) = (ports[0], ports[1], ports[2]);
    let bind_ip = test_bind_ip();
    let addr_d = SocketAddr::new(IpAddr::V4(bind_ip), p_d);
    let addr_a = SocketAddr::new(IpAddr::V4(bind_ip), p_a);
    let addr_s = SocketAddr::new(IpAddr::V4(bind_ip), p_s);

    let sub_d = SimulatedSubnet::with_port(
        "lan",
        Ipv4Addr::new(192, 168, 50, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_d,
    )
    .with_targets(vec![addr_a, addr_s]);
    let sub_a = SimulatedSubnet::with_port(
        "lan",
        Ipv4Addr::new(192, 168, 50, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_a,
    )
    .with_targets(vec![addr_d, addr_s]);
    let sub_s = SimulatedSubnet::with_port(
        "lan",
        Ipv4Addr::new(192, 168, 50, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_s,
    )
    .with_targets(vec![addr_d, addr_a]);

    let cfg_d = fast_loopback_config(
        dir_desktop.path(),
        "Desktop",
        "Workstation",
        DeviceType::Desktop,
        sub_d,
    );
    let mut cfg_a = fast_loopback_config(
        dir_android.path(),
        "Android",
        "Pixel-9",
        DeviceType::Android,
        sub_a,
    );
    cfg_a.file_policy.auto_accept_max_bytes_override = Some(64 * 1024);
    cfg_a.file_policy.manual_confirm_wait_timeout = Duration::ZERO;
    let cfg_s = fast_loopback_config(
        dir_stranger.path(),
        "Stranger",
        "Other-PC",
        DeviceType::Desktop,
        sub_s,
    );

    let desktop = LimesCore::start(cfg_d).await.expect("start desktop");
    let android = LimesCore::start(cfg_a).await.expect("start android");
    let stranger = LimesCore::start(cfg_s).await.expect("start stranger");

    wait_for_peer(&desktop, android.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&android, desktop.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&stranger, desktop.device_id(), Duration::from_secs(6)).await;

    // 2. Desktop sends oversized file #1 -> Android saves PendingManual metadata card & closes stream.
    let mut a_ev = android.subscribe();
    let queued_ok = desktop
        .enqueue_file_send(android.user_id(), file_ok_path.clone())
        .await
        .expect("enqueue ok file");

    let pending_tid_ok = wait_event(&mut a_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::FileOfferPending { transfer_id, .. } if transfer_id == queued_ok.transfer_id => {
            Some(transfer_id)
        }
        _ => None,
    })
    .await;
    assert_eq!(pending_tid_ok, queued_ok.transfer_id);

    // 3. Unauthorized third party attempts to pull Desktop -> Android's transfer.
    let unauth_reply = stranger
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            desktop.device_id(),
            CAP_ON_DEMAND_FILE_PULL,
            ControlFrame::FilePullRequest(FilePullRequest {
                transfer_id: pending_tid_ok.clone(),
            }),
            true,
        )
        .await
        .expect("send unauthorized pull");
    match unauth_reply {
        Some(ControlFrame::FilePullResponse(FilePullResponse::Rejected { reason, .. })) => {
            assert!(
                reason.contains("无权"),
                "expected unauthorized error, got: {reason}"
            );
        }
        other => panic!("expected Rejected response for stranger, got: {other:?}"),
    }

    // 4. Android taps "Download" on deferred >20MB card with custom save dir -> pulls via FilePullRequest!
    android
        .request_incoming_file(
            pending_tid_ok.clone(),
            Some(dir_custom_save.path().to_path_buf()),
        )
        .await
        .expect("on-demand pull accepted");

    let saved_path = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == pending_tid_ok => Some(local_path),
        _ => None,
    })
    .await;

    assert_eq!(
        saved_path,
        dir_custom_save.path().join("设计终版图纸.pdf"),
        "file must land inside requested custom save_dir"
    );
    assert_eq!(std::fs::read(&saved_path).unwrap(), file_ok_bytes);
    let rec_done = android
        .storage()
        .get_file_transfer(pending_tid_ok.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rec_done.state, TransferState::Done);

    // 5. Deferred card #2: delete source file on Desktop, verify graceful readable error & rollback.
    let queued_missing = desktop
        .enqueue_file_send(android.user_id(), file_missing_path.clone())
        .await
        .expect("enqueue missing file");
    let pending_tid_missing = wait_event(&mut a_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::FileOfferPending { transfer_id, .. }
            if transfer_id == queued_missing.transfer_id =>
        {
            Some(transfer_id)
        }
        _ => None,
    })
    .await;

    std::fs::remove_file(&file_missing_path).unwrap();
    let err = android
        .request_incoming_file(pending_tid_missing.clone(), None)
        .await
        .expect_err("deleted source must return error");
    assert!(
        err.to_string().contains("发送端原文件已移动或删除"),
        "unexpected missing-source error: {err}"
    );
    let rec_rollback = android
        .storage()
        .get_file_transfer(pending_tid_missing)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        rec_rollback.state,
        TransferState::PendingManual,
        "failed pull must roll transfer state back to PendingManual"
    );

    desktop.shutdown().await;
    android.shutdown().await;
    stranger.shutdown().await;
}

#[tokio::test]
async fn session_8b_pause_and_resume_with_part_checkpoint_and_file_pull() {
    use lm_proto::bitmap_set_chunk;
    use lm_storage::{
        FileTransferRecord, MessageRecord, MessageType, TransferDirection, part_path_for,
    };

    let dir_desktop = TempDir::new("s8b-pr-desktop");
    let dir_android = TempDir::new("s8b-pr-android");
    let dir_src = TempDir::new("s8b-pr-src");

    // Build a 1 MiB file across 16 x 64 KiB chunks.
    let chunk_size: u32 = 64 * 1024;
    let total_size = 16usize * (chunk_size as usize);
    let full_bytes: Vec<u8> = (0..total_size)
        .map(|i| ((i * 31 + 17) % 251) as u8)
        .collect();
    let file_hash = blake3_hash(&full_bytes);
    let file_hash_hex = id_to_hex(&file_hash);
    let src_path = dir_src.path().join("续传工程包.bin");
    std::fs::write(&src_path, &full_bytes).unwrap();

    let ports = reserve_free_udp_ports(2);
    let (p_d, p_a) = (ports[0], ports[1]);
    let bind_ip = test_bind_ip();
    let addr_d = SocketAddr::new(IpAddr::V4(bind_ip), p_d);
    let addr_a = SocketAddr::new(IpAddr::V4(bind_ip), p_a);

    let sub_d = SimulatedSubnet::with_port(
        "lan",
        Ipv4Addr::new(192, 168, 60, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_d,
    )
    .with_targets(vec![addr_a]);
    let sub_a = SimulatedSubnet::with_port(
        "lan",
        Ipv4Addr::new(192, 168, 60, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_a,
    )
    .with_targets(vec![addr_d]);

    let cfg_d = fast_loopback_config(
        dir_desktop.path(),
        "Desktop",
        "Sender-PC",
        DeviceType::Desktop,
        sub_d,
    );
    let cfg_a = fast_loopback_config(
        dir_android.path(),
        "Android",
        "Receiver-Phone",
        DeviceType::Android,
        sub_a,
    );

    let desktop = LimesCore::start(cfg_d).await.expect("start desktop");
    let android = LimesCore::start(cfg_a).await.expect("start android");
    wait_for_peer(&desktop, android.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&android, desktop.device_id(), Duration::from_secs(6)).await;

    // 1. Seed a paused outbound record on Desktop & a matching 6-chunk `.part` checkpoint on Android
    //    (deterministic verification independent of loopback transfer speed).
    let transfer_id = ulid::Ulid::new().to_string();
    let msg_id = ulid::Ulid::new().to_string();
    let now_ms = 1_765_000_000_000i64;
    let d_did_hex = id_to_hex(&desktop.device_id());
    let a_did_hex = id_to_hex(&android.device_id());
    let d_uid_hex = id_to_hex(&desktop.user_id());
    let a_uid_hex = id_to_hex(&android.user_id());

    desktop
        .storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: dm_conv_id(&android.user_id()),
            conv_type: lm_storage::ConversationType::Dm,
            title: "Android".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: now_ms,
            is_hidden: false,
        })
        .await
        .unwrap();
    desktop
        .storage()
        .insert_message(
            MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: dm_conv_id(&android.user_id()),
                sender_uid: d_uid_hex.clone(),
                sender_did: d_did_hex.clone(),
                msg_type: MessageType::File,
                content: "续传工程包.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Sending,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();
    desktop
        .storage()
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Send,
            peer_did: a_did_hex,
            file_name: "续传工程包.bin".to_string(),
            rel_path: String::new(),
            total_size: total_size as u64,
            chunk_size,
            blake3_hash: Some(file_hash_hex.clone()),
            local_path: src_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::Paused,
            updated_at: now_ms,
            has_remote_copy: false,
        })
        .await
        .unwrap();

    // Prepare Android partial `.part` file with first 6 chunks (384 KiB) verified.
    let recv_target = dir_android.path().join("续传工程包.bin");
    let part_file = part_path_for(&recv_target);
    let mut partial = vec![0u8; total_size];
    let resumed_expected = 6usize * (chunk_size as usize);
    partial[..resumed_expected].copy_from_slice(&full_bytes[..resumed_expected]);
    std::fs::write(&part_file, &partial).unwrap();

    let mut bitmap = Vec::new();
    for idx in 0..6u32 {
        bitmap_set_chunk(&mut bitmap, idx);
    }

    android
        .storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: dm_conv_id(&desktop.user_id()),
            conv_type: lm_storage::ConversationType::Dm,
            title: "Desktop".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: now_ms,
            is_hidden: false,
        })
        .await
        .unwrap();
    android
        .storage()
        .insert_message(
            MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: dm_conv_id(&desktop.user_id()),
                sender_uid: d_uid_hex,
                sender_did: d_did_hex.clone(),
                msg_type: MessageType::File,
                content: "续传工程包.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();
    android
        .storage()
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Recv,
            peer_did: d_did_hex,
            file_name: "续传工程包.bin".to_string(),
            rel_path: String::new(),
            total_size: total_size as u64,
            chunk_size,
            blake3_hash: Some(file_hash_hex),
            local_path: recv_target.to_string_lossy().into_owned(),
            chunk_bitmap: bitmap,
            transferred: resumed_expected as u64,
            state: TransferState::Paused,
            updated_at: now_ms,
            has_remote_copy: false,
        })
        .await
        .unwrap();
    let _ = a_uid_hex;

    // 2. Receiver invokes `resume_transfer` -> sends FilePullRequest -> skips first 6 chunks -> Done!
    let mut a_ev = android.subscribe();
    let resumed = android
        .resume_transfer(transfer_id.clone())
        .await
        .expect("resume_transfer succeeds");
    assert!(resumed);

    let mut observed_resumed_bytes = 0u64;
    let done_path = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferProgress(p) if p.transfer_id == transfer_id => {
            observed_resumed_bytes = observed_resumed_bytes.max(p.resumed_bytes);
            None
        }
        CoreEvent::FileTransferCompleted {
            transfer_id: tid,
            local_path,
            ..
        } if tid == transfer_id => Some(local_path),
        _ => None,
    })
    .await;

    assert_eq!(observed_resumed_bytes, resumed_expected as u64);
    assert_eq!(done_path, recv_target);
    assert_eq!(std::fs::read(&done_path).unwrap(), full_bytes);
    assert!(!part_file.exists(), ".part file must be atomically renamed");

    // 3. Also verify cooperative live `pause_transfer` -> `resume_transfer` on sender side.
    let queued_tid = ulid::Ulid::new().to_string();
    let queued_msg_id = ulid::Ulid::new().to_string();
    desktop
        .storage()
        .insert_message(
            MessageRecord {
                msg_id: queued_msg_id.clone(),
                conv_id: dm_conv_id(&android.user_id()),
                sender_uid: id_to_hex(&desktop.user_id()),
                sender_did: id_to_hex(&desktop.device_id()),
                msg_type: MessageType::File,
                content: "续传工程包.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Sending,
                created_at: now_ms + 1,
                sort_ts: now_ms + 1,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();
    desktop
        .storage()
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: queued_tid.clone(),
            msg_id: queued_msg_id,
            direction: TransferDirection::Send,
            peer_did: id_to_hex(&android.device_id()),
            file_name: "续传工程包.bin".to_string(),
            rel_path: String::new(),
            total_size: total_size as u64,
            chunk_size,
            blake3_hash: None,
            local_path: src_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::Transferring,
            updated_at: now_ms + 1,
            has_remote_copy: false,
        })
        .await
        .unwrap();
    assert!(desktop.pause_transfer(queued_tid.clone()).await.unwrap());
    let paused_rec = desktop
        .storage()
        .get_file_transfer(queued_tid.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused_rec.state, TransferState::Paused);

    assert!(desktop.resume_transfer(queued_tid.clone()).await.unwrap());
    let mut d_ev = desktop.subscribe();
    let sent_ok = wait_event(&mut d_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id: tid, ..
        } if tid == queued_tid => Some(true),
        _ => None,
    })
    .await;
    assert!(sent_ok);

    desktop.shutdown().await;
    android.shutdown().await;
}

#[tokio::test]
async fn session_8b_live_cooperative_stop_token_pauses_stream_and_preserves_part() {
    use lm_crypto::blake3_hash;
    use lm_net::{
        FileOfferPolicy, FileReceiveConfig, SendFileRequest, TransferStopToken,
        accept_file_transfer_for_peer, send_file_on_with_stop,
    };
    use lm_proto::DeviceId;
    use lm_storage::{Storage, part_path_for};
    use std::sync::Arc;

    struct PauseAfterChunksPolicy(TransferStopToken);
    impl FileOfferPolicy for PauseAfterChunksPolicy {
        fn register_receive_stop_token(&self, _transfer_id: &str) -> Option<TransferStopToken> {
            Some(self.0.clone())
        }
    }

    let dir_src = TempDir::new("s8b-tok-src");
    let dir_recv = TempDir::new("s8b-tok-recv");
    let dir_db = TempDir::new("s8b-tok-db");

    let chunk_size: u32 = 16 * 1024;
    let total_size = 24usize * (chunk_size as usize);
    let data: Vec<u8> = (0..total_size)
        .map(|i| ((i * 13 + 7) % 251) as u8)
        .collect();
    let expected_hash = blake3_hash(&data);
    let src_path = dir_src.path().join("live_pause.bin");
    std::fs::write(&src_path, &data).unwrap();

    let storage = Storage::open(dir_db.path()).expect("open storage");
    let recv_stop = TransferStopToken::new();
    let cfg = FileReceiveConfig {
        recv_root: dir_recv.path().to_path_buf(),
        disk_free_reserve_mb: 0,
        tz_offset_minutes: 0,
        storage: Some(storage.clone()),
        checkpoint_interval_chunks: 1,
        override_available_disk_bytes: Some(1024 * 1024 * 1024),
        offer_policy: Some(Arc::new(PauseAfterChunksPolicy(recv_stop.clone()))),
    };

    let (client_io, server_io) = tokio::io::duplex(32 * 1024);
    let (client_r, client_w) = tokio::io::split(client_io);
    let (server_r, server_w) = tokio::io::split(server_io);

    let mut req = SendFileRequest::from_path(&src_path).unwrap();
    req.chunk_size = chunk_size;
    let transfer_id = req.transfer_id.clone();
    let peer_did: DeviceId = [0x42; 32];
    let peer_did_hex = id_to_hex(&peer_did);

    // Pause receiver right after first verified chunk arrives!
    let recv_stop_cb = recv_stop.clone();
    let recv_task = tokio::spawn(async move {
        // Consume 1-byte stream tag written by send_file_on_with_stop.
        let mut sr = server_r;
        let _tag = lm_net::read_stream_tag(&mut sr).await.unwrap();
        accept_file_transfer_for_peer(
            server_w,
            sr,
            Some(peer_did),
            "Sender",
            &peer_did_hex,
            &cfg,
            move |_prog| {
                recv_stop_cb.request_pause();
            },
        )
        .await
    });

    let send_res = send_file_on_with_stop(client_w, client_r, req.clone(), None, |_| {}).await;
    assert!(send_res.is_err(), "sender must abort after receiver pauses");

    let recv_res = recv_task.await.unwrap();
    assert!(
        matches!(recv_res, Err(NetError::TransferPaused { .. })),
        "expected TransferPaused, got: {recv_res:?}"
    );

    let rec = storage
        .get_file_transfer(transfer_id.clone())
        .await
        .unwrap()
        .expect("transfer record persisted");
    assert_eq!(rec.state, TransferState::Paused);
    assert!(rec.transferred > 0 && rec.transferred < total_size as u64);
    assert!(!rec.chunk_bitmap.is_empty());
    let part = part_path_for(Path::new(&rec.local_path));
    assert!(part.is_file(), ".part file must remain on disk after pause");

    // Resume on a fresh duplex stream reusing exact same `req` (transfer_id) and finish cleanly!
    let (client_io2, server_io2) = tokio::io::duplex(64 * 1024);
    let (client_r2, client_w2) = tokio::io::split(client_io2);
    let (server_r2, server_w2) = tokio::io::split(server_io2);

    let cfg2 = FileReceiveConfig {
        recv_root: dir_recv.path().to_path_buf(),
        disk_free_reserve_mb: 0,
        tz_offset_minutes: 0,
        storage: Some(storage.clone()),
        checkpoint_interval_chunks: 4,
        override_available_disk_bytes: Some(1024 * 1024 * 1024),
        offer_policy: None,
    };
    let peer_did_hex2 = id_to_hex(&peer_did);
    let recv_task2 = tokio::spawn(async move {
        let mut sr = server_r2;
        let _tag = lm_net::read_stream_tag(&mut sr).await.unwrap();
        accept_file_transfer_for_peer(
            server_w2,
            sr,
            Some(peer_did),
            "Sender",
            &peer_did_hex2,
            &cfg2,
            |_| {},
        )
        .await
    });

    let send_done = send_file_on_with_stop(client_w2, client_r2, req, None, |_| {})
        .await
        .expect("resumed send completes");
    let recv_done = recv_task2.await.unwrap().expect("resumed recv completes");

    assert_eq!(send_done.resumed_bytes, rec.transferred);
    assert_eq!(recv_done.resumed_bytes, rec.transferred);
    assert_eq!(recv_done.blake3_file_hash, expected_hash);
    assert_eq!(std::fs::read(&recv_done.final_path).unwrap(), data);
    assert!(!part.exists());
}

#[tokio::test]
async fn review_android_1_self_manual_peer_and_recv_cancel_cleanup() {
    use lm_storage::{FileTransferRecord, MessageRecord, MessageType, TransferDirection};

    let dir = TempDir::new("android-rev1-core");
    let port = reserve_free_udp_ports(1)[0];
    let sub = SimulatedSubnet::with_port(
        "lan-rev1-core",
        Ipv4Addr::new(192, 168, 77, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        port,
    );
    let cfg = fast_loopback_config(
        dir.path(),
        "SelfUser",
        "Self-Phone",
        DeviceType::Android,
        sub,
    );
    let core = LimesCore::start(cfg).await.expect("start core");

    // 1. Mobile defaults verified: relay disabled & 20MB auto-accept threshold.
    assert!(!core.is_relay_enabled());
    let local_addr = SocketAddr::new(IpAddr::V4(test_bind_ip()), core.quic_addr().port());
    assert!(
        core.add_manual_peer(local_addr).await.is_err(),
        "add_manual_peer must reject local device self-probe"
    );
    assert!(core.routes().is_empty());

    // 2. Duplicate concurrent receive is rejected without overwriting the active stop token.
    let recv_tid = ulid::Ulid::new().to_string();
    let msg_id = ulid::Ulid::new().to_string();
    core.storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: "self".to_string(),
            conv_type: lm_storage::ConversationType::SelfChat,
            title: "self".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        })
        .await
        .unwrap();
    core.storage()
        .insert_message(
            MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: "self".to_string(),
                sender_uid: id_to_hex(&core.user_id()),
                sender_did: id_to_hex(&core.device_id()),
                msg_type: MessageType::File,
                content: "recv.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 1000,
                sort_ts: 1000,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();
    core.storage()
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: recv_tid.clone(),
            msg_id,
            direction: TransferDirection::Recv,
            peer_did: id_to_hex(&core.device_id()),
            file_name: "recv.bin".to_string(),
            rel_path: String::new(),
            total_size: 1024,
            chunk_size: 1024,
            blake3_hash: None,
            local_path: dir.path().join("recv.bin").to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::PendingManual,
            updated_at: 1000,
            has_remote_copy: false,
        })
        .await
        .unwrap();

    // Canceling a Recv transfer must succeed cleanly.
    assert!(core.cancel_transfer(recv_tid).await.unwrap());

    core.shutdown().await;
}

#[tokio::test]
async fn review_android_1_duplicate_receive_rejected_without_clobbering_stop_token() {
    use lm_net::{
        FileOfferPolicy, FileReceiveConfig, SendFileRequest, TransferStopToken,
        accept_file_transfer_for_peer, send_file_on_with_stop,
    };
    use lm_proto::{DeviceId, FileRejectReason};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RejectSecondPolicy {
        active: std::sync::Mutex<Option<TransferStopToken>>,
        unregistered: AtomicUsize,
    }
    impl FileOfferPolicy for RejectSecondPolicy {
        fn try_register_receive_stop_token(
            &self,
            _transfer_id: &str,
        ) -> Result<Option<TransferStopToken>, FileRejectReason> {
            let mut g = self.active.lock().unwrap();
            if g.is_some() {
                return Err(FileRejectReason::IoError);
            }
            let tok = TransferStopToken::new();
            *g = Some(tok.clone());
            Ok(Some(tok))
        }
        fn unregister_receive_stop_token(&self, _transfer_id: &str, token: &TransferStopToken) {
            let mut g = self.active.lock().unwrap();
            if g.as_ref().is_some_and(|t| t.same_instance(token)) {
                *g = None;
                self.unregistered.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    let dir_src = TempDir::new("android-rev1-dup-src");
    let dir_recv = TempDir::new("android-rev1-dup-recv");
    let src_path = dir_src.path().join("dup.bin");
    std::fs::write(&src_path, vec![0x5Au8; 64 * 1024]).unwrap();

    let policy = Arc::new(RejectSecondPolicy {
        active: std::sync::Mutex::new(None),
        unregistered: AtomicUsize::new(0),
    });
    let cfg = FileReceiveConfig {
        recv_root: dir_recv.path().to_path_buf(),
        disk_free_reserve_mb: 0,
        tz_offset_minutes: 0,
        storage: None,
        checkpoint_interval_chunks: 1,
        override_available_disk_bytes: Some(1024 * 1024 * 1024),
        offer_policy: Some(policy.clone()),
    };

    let mut req = SendFileRequest::from_path(&src_path).unwrap();
    req.chunk_size = 16 * 1024;
    let peer_did: DeviceId = [0x77; 32];
    let peer_did_hex = id_to_hex(&peer_did);

    // Pre-occupy active slot to simulate an in-progress stream for the exact same transfer_id.
    let existing = policy
        .try_register_receive_stop_token(&req.transfer_id)
        .unwrap()
        .unwrap();

    let (client_io, server_io) = tokio::io::duplex(32 * 1024);
    let (client_r, client_w) = tokio::io::split(client_io);
    let (server_r, server_w) = tokio::io::split(server_io);
    let cfg_clone = cfg.clone();
    let hex_clone = peer_did_hex.clone();
    let recv_task = tokio::spawn(async move {
        let mut sr = server_r;
        let _tag = lm_net::read_stream_tag(&mut sr).await.unwrap();
        accept_file_transfer_for_peer(
            server_w,
            sr,
            Some(peer_did),
            "Sender",
            &hex_clone,
            &cfg_clone,
            |_| {},
        )
        .await
    });

    let send_res = send_file_on_with_stop(client_w, client_r, req.clone(), None, |_| {}).await;
    assert!(
        matches!(
            send_res,
            Err(NetError::TransferRejected {
                reason: FileRejectReason::IoError,
                ref detail
            }) if detail.contains("already in progress")
        ),
        "expected duplicate receive rejection, got: {send_res:?}"
    );
    let _ = recv_task.await.unwrap();
    // Active stop token must NOT have been unregistered or overwritten by the rejected duplicate.
    assert!(policy.active.lock().unwrap().is_some());
    assert_eq!(policy.unregistered.load(Ordering::Relaxed), 0);

    // Release active token -> subsequent receive succeeds and unregisters cleanly.
    policy.unregister_receive_stop_token(&req.transfer_id, &existing);
    assert_eq!(policy.unregistered.load(Ordering::Relaxed), 1);

    let (client_io2, server_io2) = tokio::io::duplex(32 * 1024);
    let (client_r2, client_w2) = tokio::io::split(client_io2);
    let (server_r2, server_w2) = tokio::io::split(server_io2);
    let recv_task2 = tokio::spawn(async move {
        let mut sr = server_r2;
        let _tag = lm_net::read_stream_tag(&mut sr).await.unwrap();
        accept_file_transfer_for_peer(
            server_w2,
            sr,
            Some(peer_did),
            "Sender",
            &peer_did_hex,
            &cfg,
            |_| {},
        )
        .await
    });
    send_file_on_with_stop(client_w2, client_r2, req, None, |_| {})
        .await
        .expect("subsequent receive succeeds");
    recv_task2.await.unwrap().expect("recv done");
    assert!(policy.active.lock().unwrap().is_none());
    assert_eq!(policy.unregistered.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn remove_contact_evicts_route_cleans_storage_and_emits_event() {
    let dir_a = TempDir::new("remove-contact-a");
    let dir_b = TempDir::new("remove-contact-b");

    let sub_a = SimulatedSubnet::with_port(
        "sim:rm-a",
        Ipv4Addr::new(10, 99, 1, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        0,
    );
    let sub_b = SimulatedSubnet::with_port(
        "sim:rm-b",
        Ipv4Addr::new(10, 99, 2, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        0,
    );
    let alice = LimesCore::start(fast_loopback_config(
        dir_a.path(),
        "Alice",
        "Alice-PC",
        DeviceType::Desktop,
        sub_a,
    ))
    .await
    .expect("start alice");
    let bob = LimesCore::start(fast_loopback_config(
        dir_b.path(),
        "Bob",
        "Bob-PC",
        DeviceType::Desktop,
        sub_b,
    ))
    .await
    .expect("start bob");

    // Connect Alice -> Bob manually so Bob appears in Alice's routes, peers, and devices without
    // automatic periodic rediscovery racing the assertion.
    let bob_uid = bob.user_id();
    let bob_uid_hex = id_to_hex(&bob_uid);
    let bob_did = bob.device_id();
    alice
        .add_manual_peer(bob.quic_addr())
        .await
        .expect("manual connect bob");
    alice
        .send_direct_message(bob_uid, "before removal".to_string(), None)
        .await
        .expect("send dm");

    assert!(
        alice.routes().iter().any(|r| r.device_id == bob_did),
        "bob must be in alice's live route table"
    );
    assert!(
        alice
            .storage()
            .get_peer(bob_uid_hex.clone())
            .await
            .unwrap()
            .is_some()
    );

    // Self-removal must be rejected.
    let self_err = alice.remove_contact(alice.user_id(), true).await;
    assert!(
        matches!(self_err, Err(CoreError::InvalidArgument(_))),
        "removing local self contact must fail"
    );

    // Shut down Bob so no further packets arrive, then remove contact with delete_chat_history = true.
    bob.shutdown().await;
    let mut rx = alice.subscribe();
    let removed = alice
        .remove_contact(bob_uid, true)
        .await
        .expect("remove contact");
    assert!(removed);

    assert!(
        !alice.routes().iter().any(|r| r.device_id == bob_did),
        "bob must be evicted from in-memory routes immediately"
    );
    assert!(
        alice
            .storage()
            .get_peer(bob_uid_hex.clone())
            .await
            .unwrap()
            .is_none(),
        "bob peer row must be deleted"
    );
    assert!(
        alice
            .storage()
            .list_devices_for_user(bob_uid_hex.clone())
            .await
            .unwrap()
            .is_empty(),
        "bob device rows must be deleted"
    );
    assert!(
        alice
            .storage()
            .get_conversation(dm_conv_id(&bob_uid))
            .await
            .unwrap()
            .is_none(),
        "dm conversation must be deleted when delete_chat_history = true"
    );

    let mut saw_removed_event = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(
            ev,
            CoreEvent::ContactRemoved {
                user_id,
                deleted_chat_history: true,
            } if user_id == bob_uid
        ) {
            saw_removed_event = true;
            break;
        }
    }
    assert!(
        saw_removed_event,
        "must broadcast CoreEvent::ContactRemoved"
    );

    alice.shutdown().await;
}

#[tokio::test]
async fn same_account_dual_device_realtime_collab_read_presence_and_profile() {
    let dir_pc = TempDir::new("s8d-pc");
    let dir_phone = TempDir::new("s8d-phone");
    let dir_bob = TempDir::new("s8d-bob");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_pc.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_phone.path(),
            "Unpaired-Phone",
            "Alice-Phone",
            DeviceType::Android,
            Box::new(|_| {}),
        ),
        (
            dir_bob.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;

    let bob = nodes.pop().unwrap();
    let phone = nodes.pop().unwrap();
    let pc = nodes.pop().unwrap();

    wait_for_peer(&pc, phone.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&pc, bob.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&phone, bob.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&bob, pc.device_id(), Duration::from_secs(6)).await;

    let qr = pc.create_pairing_qr().await.expect("create pairing qr");
    phone.pair_with_qr(&qr).await.expect("pair phone");
    assert_eq!(phone.user_id(), pc.user_id());

    let paired_seen = wait_until(Duration::from_secs(6), || {
        pc.online_devices_for_user(pc.user_id())
            .contains(&phone.device_id())
            && phone
                .online_devices_for_user(phone.user_id())
                .contains(&pc.device_id())
            && bob
                .online_devices_for_user(pc.user_id())
                .contains(&phone.device_id())
    })
    .await;
    assert!(paired_seen, "all three nodes must observe paired routes");

    let mut pc_ev = pc.subscribe();
    let mut phone_ev = phone.subscribe();
    let mut bob_ev = bob.subscribe();

    let dm_bob = dm_conv_id(&bob.user_id());

    // 1. Direct message from PC to Bob mirrors live to Phone (without incrementing unread).
    let sent = pc
        .send_direct_message(bob.user_id(), "hi bob from pc".to_string(), None)
        .await
        .expect("pc send dm");
    // Note: right after pairing, phone's background post-pairing SyncRequest may occasionally
    // persist this DM via INSERT OR IGNORE before the live mirror stream arrives (suppressing
    // MessageReceived), so accept either the live event or persisted row while still asserting
    // exact metadata and unread_count == 0 below (and Step 2 asserts live MessageReceived).
    let phone_mirrored = {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            if let Ok(Some(msg)) = phone.storage().get_message(sent.msg_id.clone()).await {
                break msg;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for phone to mirror DM");
            if let Ok(Ok(CoreEvent::MessageReceived { message, .. })) =
                tokio::time::timeout(rem.min(Duration::from_millis(50)), phone_ev.recv()).await
                && message.msg_id == sent.msg_id
            {
                break message;
            }
        }
    };
    assert_eq!(phone_mirrored.conv_id, dm_bob);
    assert_eq!(phone_mirrored.content, "hi bob from pc");
    assert_eq!(
        phone
            .storage()
            .get_conversation(dm_bob.clone())
            .await
            .unwrap()
            .expect("phone dm_bob")
            .unread_count,
        0
    );

    // 2. Bob replies -> both PC & Phone increment unread to 1; PC marks read -> Phone clears unread to 0!
    let reply = bob
        .send_direct_message(pc.user_id(), "reply from bob".to_string(), None)
        .await
        .expect("bob reply");
    let phone_got_reply = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == reply.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;
    assert_eq!(phone_got_reply.content, "reply from bob");
    let pc_got_reply = wait_event(&mut pc_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == reply.msg_id => {
            Some(message)
        }
        _ => None,
    })
    .await;
    assert_eq!(pc_got_reply.content, "reply from bob");
    let unread_deadline = Instant::now() + Duration::from_secs(4);
    let mut phone_unread = 0i64;
    while Instant::now() < unread_deadline {
        phone_unread = phone
            .storage()
            .get_conversation(dm_bob.clone())
            .await
            .unwrap()
            .map(|c| c.unread_count)
            .unwrap_or(0);
        if phone_unread == 1 {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(phone_unread, 1);

    pc.mark_messages_read(dm_bob.clone(), vec![reply.msg_id.clone()])
        .await
        .expect("pc mark read");
    let phone_read_ev = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::ReadReceiptReceived {
            conv_id,
            reader_uid,
            ..
        } if conv_id == dm_bob && reader_uid == pc.user_id() => Some(conv_id),
        _ => None,
    })
    .await;
    assert_eq!(phone_read_ev, dm_bob);
    let cleared_deadline = Instant::now() + Duration::from_secs(4);
    let mut phone_unread_after = 1i64;
    while Instant::now() < cleared_deadline {
        phone_unread_after = phone
            .storage()
            .get_conversation(dm_bob.clone())
            .await
            .unwrap()
            .map(|c| c.unread_count)
            .unwrap_or(-1);
        if phone_unread_after == 0 {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        phone_unread_after, 0,
        "reading on PC must immediately clear unread badge on Phone"
    );

    // 3. Poll card created on PC -> synced to Phone & Bob; PC votes & Phone re-votes -> live CardUpdated!
    let poll_report = pc
        .send_poll_card(
            dm_bob.clone(),
            lm_core::PollMode::Single,
            "午餐吃什么".to_string(),
            String::new(),
            vec!["面条".to_string(), "米饭".to_string()],
            None,
        )
        .await
        .expect("pc send poll");
    let _ = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == poll_report.msg_id => {
            Some(())
        }
        _ => None,
    })
    .await;
    let _ = wait_event(&mut bob_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == poll_report.msg_id => {
            Some(())
        }
        _ => None,
    })
    .await;

    pc.submit_card_action(
        poll_report.msg_id.clone(),
        lm_proto::CardActionKind::PollVote {
            option_ids: vec!["opt_1".to_string()],
        },
    )
    .await
    .expect("pc vote");
    let phone_vote_json = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == poll_report.msg_id && extra_json.contains("opt_1") => Some(extra_json),
        _ => None,
    })
    .await;
    assert!(phone_vote_json.contains(&id_to_hex(&pc.user_id())));

    phone
        .submit_card_action(
            poll_report.msg_id.clone(),
            lm_proto::CardActionKind::PollVote {
                option_ids: vec!["opt_2".to_string()],
            },
        )
        .await
        .expect("phone revote");
    let pc_revote_json = wait_event(&mut pc_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == poll_report.msg_id && extra_json.contains("opt_2") => Some(extra_json),
        _ => None,
    })
    .await;
    assert!(pc_revote_json.contains("opt_2"));

    // 4. Signup raffle created on PC -> Bob joins -> PC finalizes -> Phone receives live CardUpdated!
    let raffle_report = pc
        .send_signup_raffle_card(
            dm_bob.clone(),
            "值班抽签".to_string(),
            String::new(),
            lm_core::RaffleSubMode::Draw,
            1,
            2,
            None,
            None,
        )
        .await
        .expect("pc send raffle");
    let _ = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == raffle_report.msg_id => {
            Some(())
        }
        _ => None,
    })
    .await;
    let _ = wait_event(&mut bob_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::MessageReceived { message, .. } if message.msg_id == raffle_report.msg_id => {
            Some(())
        }
        _ => None,
    })
    .await;

    bob.join_signup_raffle(raffle_report.msg_id.clone())
        .await
        .expect("bob join raffle");
    let _ = wait_event(&mut pc_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == raffle_report.msg_id && extra_json.contains(&id_to_hex(&bob.user_id())) => {
            Some(())
        }
        _ => None,
    })
    .await;
    let _ = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == raffle_report.msg_id && extra_json.contains(&id_to_hex(&bob.user_id())) => {
            Some(())
        }
        _ => None,
    })
    .await;

    pc.finalize_signup_raffle(raffle_report.msg_id.clone())
        .await
        .expect("pc finalize raffle");
    let phone_finalized = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::CardUpdated {
            msg_id, extra_json, ..
        } if msg_id == raffle_report.msg_id && extra_json.contains("\"finalized\":true") => {
            Some(extra_json)
        }
        _ => None,
    })
    .await;
    assert!(phone_finalized.contains("\"finalized\":true"));

    // 5. Presence & Profile sync bidirectionally without broadcast loops.
    pc.set_presence(PresenceStatus::DoNotDisturb)
        .await
        .expect("pc set DND");
    let phone_presence = wait_event(&mut phone_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::PresenceChanged { presence } if presence == PresenceStatus::DoNotDisturb => {
            Some(presence)
        }
        _ => None,
    })
    .await;
    assert_eq!(phone_presence, PresenceStatus::DoNotDisturb);
    assert_eq!(phone.presence(), PresenceStatus::DoNotDisturb);

    // Ensure no ping-pong broadcast loop emits duplicate PresenceChanged events.
    sleep(Duration::from_millis(200)).await;
    let mut looped_presence = 0usize;
    while let Ok(ev) = pc_ev.try_recv() {
        if matches!(ev, CoreEvent::PresenceChanged { .. }) {
            looped_presence += 1;
        }
    }
    assert_eq!(
        looped_presence, 1,
        "PC should only see its own single PresenceChanged"
    );
    while let Ok(ev) = phone_ev.try_recv() {
        assert!(
            !matches!(ev, CoreEvent::PresenceChanged { .. }),
            "Phone must not receive duplicate PresenceChanged from broadcast loop"
        );
    }

    let new_avatar = b"\x89PNG\r\n\x1a\ns8d-avatar-phone-bytes".to_vec();
    let expected_hash = id_to_hex(&blake3_hash(&new_avatar));
    phone
        .update_profile(
            Some("Alice-Mobile".to_string()),
            Some("Design".to_string()),
            Some("On the go".to_string()),
            None,
            Some(new_avatar),
        )
        .await
        .expect("phone update profile");
    let pc_profile_ev = wait_event(&mut pc_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            ..
        } if display_name == "Alice-Mobile" => {
            Some((display_name, department, avatar_hash, status_text))
        }
        _ => None,
    })
    .await;
    assert_eq!(pc_profile_ev.1, "Design");
    assert_eq!(pc_profile_ev.2.as_deref(), Some(expected_hash.as_str()));
    assert_eq!(pc_profile_ev.3, "On the go");
    assert_eq!(pc.presence(), PresenceStatus::DoNotDisturb);

    pc.shutdown().await;
    phone.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn desktop_to_desktop_pairing_cleans_stale_self_peer_and_enforces_safeguards() {
    let dir_a = TempDir::new("d2d-a");
    let dir_b = TempDir::new("d2d-b");
    let dir_c = TempDir::new("d2d-c");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "DesktopA",
            "OFFICE-PC-A",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "DesktopB",
            "OFFICE-PC-B",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_c.path(),
            "DesktopC",
            "OFFICE-PC-C",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let desktop_c = nodes.pop().expect("desktop_c");
    let desktop_b = nodes.pop().expect("desktop_b");
    let desktop_a = nodes.pop().expect("desktop_a");

    wait_for_peer(&desktop_a, desktop_b.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&desktop_b, desktop_a.device_id(), Duration::from_secs(5)).await;

    let old_b_uid = desktop_b.user_id();
    let old_b_did = desktop_b.device_id();
    let old_b_uid_hex = id_to_hex(&old_b_uid);
    let a_uid_hex = id_to_hex(&desktop_a.user_id());
    assert_ne!(old_b_uid, desktop_a.user_id());
    assert!(desktop_b.has_master_user_key());

    // Record a local self note on B before pairing to confirm history is preserved non-destructively.
    let pre_note = desktop_b
        .send_self_note("副电脑换绑前本地备忘".into(), None)
        .await
        .expect("pre-pair self note on B");

    // 1. Self-binding own QR must be rejected before hitting the network.
    let qr_self = desktop_a.create_pairing_qr().await.expect("create self qr");
    match desktop_a.pair_with_qr(&qr_self).await {
        Err(CoreError::PairingRejected(msg)) => {
            assert!(
                msg.contains("不能绑定本机生成的配对码"),
                "unexpected: {msg}"
            );
        }
        other => panic!("expected self-device PairingRejected, got {other:?}"),
    }

    // 2. Desktop B joins Desktop A's account via Stream 0x05.
    let resp = desktop_b
        .pair_with_qr(&qr_self)
        .await
        .expect("desktop_b pair_with_qr");
    assert_eq!(resp.display_name, "DesktopA");
    assert_eq!(desktop_b.user_id(), desktop_a.user_id());
    assert_eq!(desktop_b.device_id(), old_b_did);
    assert_ne!(desktop_b.device_id(), desktop_a.device_id());
    assert!(
        !desktop_b.has_master_user_key(),
        "secondary desktop B must drop master user_sk after pairing"
    );

    // 3. Stale old_b_uid peer must be cleaned up, leaving exactly one is_self peer (Desktop A's uid).
    assert!(
        desktop_b
            .storage()
            .get_peer(old_b_uid_hex.clone())
            .await
            .expect("query old_b_uid peer")
            .is_none(),
        "stale old self peer should be removed after pairing"
    );
    let b_peers = desktop_b
        .storage()
        .list_peers(true)
        .await
        .expect("list desktop_b peers");
    let self_peers: Vec<_> = b_peers.iter().filter(|p| p.is_self).collect();
    assert_eq!(self_peers.len(), 1, "must keep exactly one is_self peer");
    assert_eq!(self_peers[0].user_id, a_uid_hex);

    // Desktop B's own device record must remain under the new account, and pre-existing history stays intact.
    let b_devices = desktop_b
        .storage()
        .list_devices_for_user(a_uid_hex.clone())
        .await
        .expect("list devices for new account on B");
    assert!(
        b_devices
            .iter()
            .any(|d| d.device_id == id_to_hex(&old_b_did) && !d.is_revoked),
        "secondary desktop's device row must stay attached to the new account"
    );
    let preserved_note = desktop_b
        .storage()
        .get_message(pre_note.msg_id)
        .await
        .expect("query preserved note");
    assert!(
        preserved_note.is_some(),
        "non-destructive cleanup must preserve historical messages"
    );

    // 4. Re-binding to the same account must be rejected locally.
    let qr_a2 = desktop_a
        .create_pairing_qr()
        .await
        .expect("create second qr");
    match desktop_b.pair_with_qr(&qr_a2).await {
        Err(CoreError::PairingRejected(msg)) => {
            assert!(msg.contains("本机已属于该账号"), "unexpected: {msg}");
        }
        other => panic!("expected same-account PairingRejected, got {other:?}"),
    }

    // 5. Primary Desktop A already has active bound Desktop B, so joining Desktop C must be rejected.
    let qr_c = desktop_c.create_pairing_qr().await.expect("create qr on C");
    match desktop_a.pair_with_qr(&qr_c).await {
        Err(CoreError::PairingRejected(msg)) => {
            assert!(msg.contains("已绑定其他设备"), "unexpected: {msg}");
        }
        other => panic!("expected bound-devices PairingRejected, got {other:?}"),
    }
    assert!(desktop_a.has_master_user_key());
    assert_eq!(desktop_a.user_id(), desktop_b.user_id());

    desktop_a.shutdown().await;
    desktop_b.shutdown().await;
    desktop_c.shutdown().await;
}

// ===========================================================================
// Multi-Device File Metadata Sync, Desktop-First Routing & Own-Device Pull
// ===========================================================================

#[tokio::test]
async fn online_devices_for_user_prefers_desktop_over_android_and_direct_over_relayed() {
    let dir_alice_pc = TempDir::new("prio-alice-pc");
    let dir_bridge = TempDir::new("prio-bridge");
    let dir_alice_phone = TempDir::new("prio-alice-phone");
    let dir_bob = TempDir::new("prio-bob");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(5);
    let (p_pc, p_b1, p_b2, p_phone, p_bob) = (ports[0], ports[1], ports[2], ports[3], ports[4]);
    let addr = |p: u16| SocketAddr::new(IpAddr::V4(bind_ip), p);

    // Subnet 1 (wired): Alice PC <-> Bridge NIC1
    let sub_pc = SimulatedSubnet::with_port(
        "wired",
        Ipv4Addr::new(192, 168, 70, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_pc,
    )
    .with_targets(vec![addr(p_b1)]);
    let sub_b1 = SimulatedSubnet::with_port(
        "wired",
        Ipv4Addr::new(192, 168, 70, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_b1,
    )
    .with_targets(vec![addr(p_pc)]);

    // Subnet 2 (wifi): Bridge NIC2 <-> Alice Phone <-> Bob
    let sub_b2 = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 70, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_b2,
    )
    .with_targets(vec![addr(p_phone), addr(p_bob)]);
    let sub_phone = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 70, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_phone,
    )
    .with_targets(vec![addr(p_b2), addr(p_bob)]);
    let sub_bob = SimulatedSubnet::with_port(
        "wifi",
        Ipv4Addr::new(10, 70, 0, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        p_bob,
    )
    .with_targets(vec![addr(p_b2), addr(p_phone)]);

    let cfg_pc = fast_loopback_config(
        dir_alice_pc.path(),
        "Alice",
        "Alice-Workstation",
        DeviceType::Desktop,
        sub_pc,
    );
    let mut cfg_bridge = fast_loopback_config(
        dir_bridge.path(),
        "Bridge",
        "Bridge-PC",
        DeviceType::Desktop,
        sub_b1,
    );
    cfg_bridge.simulated_subnets.push(sub_b2);
    let cfg_phone = fast_loopback_config(
        dir_alice_phone.path(),
        "AlicePhoneInit",
        "Alice-Phone",
        DeviceType::Android,
        sub_phone,
    );
    let cfg_bob = fast_loopback_config(
        dir_bob.path(),
        "Bob",
        "Bob-PC",
        DeviceType::Desktop,
        sub_bob,
    );

    let alice_pc = LimesCore::start(cfg_pc).await.expect("start alice_pc");
    let bridge = LimesCore::start(cfg_bridge).await.expect("start bridge");
    let alice_phone = LimesCore::start(cfg_phone)
        .await
        .expect("start alice_phone");
    let bob = LimesCore::start(cfg_bob).await.expect("start bob");

    // Wait until Alice's phone learns a relayed route to Alice's PC via Bridge, then pair them.
    let phone_sees_pc = wait_until(Duration::from_secs(6), || {
        alice_phone
            .routes()
            .iter()
            .any(|r| r.device_id == alice_pc.device_id() && r.route.is_relayed())
    })
    .await;
    assert!(phone_sees_pc, "phone should see relayed route to alice_pc");

    let mut qr = alice_pc.create_pairing_qr().await.expect("create qr");
    qr.direct_addrs.clear();
    let mut paired = false;
    let mut last_pair_err = None;
    for _ in 0..3 {
        if alice_phone.user_id() == alice_pc.user_id() {
            paired = true;
            break;
        }
        match alice_phone.pair_with_qr(&qr).await {
            Ok(_) => {
                paired = true;
                break;
            }
            Err(err) => {
                last_pair_err = Some(err);
                qr = alice_pc.create_pairing_qr().await.expect("recreate qr");
                qr.direct_addrs.clear();
                sleep(Duration::from_millis(100)).await;
            }
        }
    }
    assert!(
        paired,
        "pair phone via bridge failed after retries: {last_pair_err:?}"
    );
    assert_eq!(alice_phone.user_id(), alice_pc.user_id());

    // Wait for Bob to see BOTH Alice's relayed Desktop AND Alice's direct Android,
    // and for Alice's phone to propagate its cleared CAP_PRIMARY_DEVICE flag after pairing.
    let bob_sees_both = wait_until(Duration::from_secs(6), || {
        let routes = bob.routes();
        let has_relayed_pc = routes.iter().any(|r| {
            r.user_id == alice_pc.user_id()
                && r.device_id == alice_pc.device_id()
                && r.route.is_relayed()
        });
        let has_direct_phone = routes.iter().any(|r| {
            r.user_id == alice_pc.user_id()
                && r.device_id == alice_phone.device_id()
                && r.route.is_direct()
        });
        let phone_demoted = bob.net().ok().is_some_and(|net| {
            net.peers().iter().any(|p| {
                p.device_id == alice_phone.device_id()
                    && !lm_proto::has_capability(p.capability_flags, lm_proto::CAP_PRIMARY_DEVICE)
            })
        });
        has_relayed_pc && has_direct_phone && phone_demoted
    })
    .await;
    assert!(
        bob_sees_both,
        "bob must see both relayed PC and direct Phone with phone demoted from primary"
    );

    let ranked = bob.online_devices_for_user(alice_pc.user_id());
    assert_eq!(
        ranked,
        vec![alice_pc.device_id(), alice_phone.device_id()],
        "Desktop (even relayed) must outrank direct Android"
    );

    alice_pc.shutdown().await;
    alice_phone.shutdown().await;
    bridge.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn multi_device_desktop_first_own_seed_fallback_and_isolation() {
    use lm_proto::{
        CAP_MULTI_DEVICE_FILE_PULL, FilePullRequest, FilePullResponse, FileTransferMetaItem,
        FileTransferMetaSync,
    };
    use lm_storage::TransferDirection;

    let dir_pc_a = TempDir::new("md-pc-a");
    let dir_pc_b = TempDir::new("md-pc-b");
    let dir_phone_c = TempDir::new("md-phone-c");
    let dir_bob = TempDir::new("md-bob");
    let dir_eve = TempDir::new("md-eve");
    let dir_src = TempDir::new("md-src");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(5);
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let make_cfg = |idx: usize, dir: &Path, name: &str, dev_name: &str, dt: DeviceType| {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "mdlan",
            Ipv4Addr::new(192, 168, 80, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg = fast_loopback_config(dir, name, dev_name, dt, sub);
        cfg.peer_offline_timeout = Duration::from_millis(700);
        cfg.gossip_peer_timeout = Duration::from_millis(800);
        cfg
    };

    let pc_a = LimesCore::start(make_cfg(
        0,
        dir_pc_a.path(),
        "Alice",
        "Alice-Main-PC",
        DeviceType::Desktop,
    ))
    .await
    .expect("start pc_a");
    let pc_b = LimesCore::start(make_cfg(
        1,
        dir_pc_b.path(),
        "AliceSubInit",
        "Alice-Sub-PC",
        DeviceType::Desktop,
    ))
    .await
    .expect("start pc_b");
    let phone_c = LimesCore::start(make_cfg(
        2,
        dir_phone_c.path(),
        "AlicePhoneInit",
        "Alice-Phone",
        DeviceType::Android,
    ))
    .await
    .expect("start phone_c");
    let bob = LimesCore::start(make_cfg(
        3,
        dir_bob.path(),
        "Bob",
        "Bob-PC",
        DeviceType::Desktop,
    ))
    .await
    .expect("start bob");
    let eve = LimesCore::start(make_cfg(
        4,
        dir_eve.path(),
        "Eve",
        "Eve-PC",
        DeviceType::Desktop,
    ))
    .await
    .expect("start eve");

    wait_for_peer(&pc_a, phone_c.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_a, pc_b.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_a, bob.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_a, eve.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&phone_c, pc_a.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_b, pc_a.device_id(), Duration::from_secs(5)).await;

    // Pair Phone C and Secondary PC B onto Alice's account (retry transient 4s handshake timeouts
    // caused by heavy parallel multi-node test bursts on low-core CI runners).
    for joiner in [&phone_c, &pc_b] {
        let mut paired = false;
        let mut last_err = None;
        for attempt in 0..5u64 {
            if joiner.user_id() == pc_a.user_id() {
                paired = true;
                break;
            }
            let qr = pc_a.create_pairing_qr().await.expect("create pairing qr");
            match joiner.pair_with_qr(&qr).await {
                Ok(_) => {
                    paired = true;
                    break;
                }
                Err(err) => {
                    last_err = Some(err);
                    sleep(Duration::from_millis(250 * (attempt + 1))).await;
                }
            }
        }
        assert!(paired, "pair joiner failed after retries: {last_err:?}");
    }
    let alice_uid = pc_a.user_id();
    assert_eq!(phone_c.user_id(), alice_uid);
    assert_eq!(pc_b.user_id(), alice_uid);

    // Wait for full mesh route and primary election convergence before Bob sends file1.
    let ready = wait_until(Duration::from_secs(8), || {
        let bob_devs = bob.online_devices_for_user(alice_uid);
        bob_devs.len() == 3
            && pc_a.online_devices_for_user(alice_uid).len() == 2
            && pc_b.online_devices_for_user(alice_uid).len() == 2
            && phone_c.online_devices_for_user(alice_uid).len() == 2
            && bob.online_devices_for_user(bob.user_id()).is_empty()
            && eve.routes().iter().any(|r| r.device_id == pc_a.device_id())
    })
    .await;
    assert!(ready, "cluster routes did not converge in time");

    let primary_deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let pa = pc_a.effective_primary_device_id().await;
        let pb = pc_b.effective_primary_device_id().await;
        let pc = phone_c.effective_primary_device_id().await;
        let converged = if let Some(target) = pa
            && pb == Some(target)
            && pc == Some(target)
        {
            bob.net().ok().is_some_and(|net| {
                let peers = net.peers();
                [pc_a.device_id(), pc_b.device_id(), phone_c.device_id()]
                    .into_iter()
                    .all(|did| {
                        peers.iter().any(|p| {
                            p.device_id == did
                                && lm_proto::has_capability(
                                    p.capability_flags,
                                    lm_proto::CAP_PRIMARY_DEVICE,
                                ) == (did == target)
                        })
                    })
            })
        } else {
            false
        };
        if converged {
            break;
        }
        assert!(
            Instant::now() < primary_deadline,
            "alice devices and bob must converge on a single primary CAP_PRIMARY_DEVICE"
        );
        sleep(Duration::from_millis(30)).await;
    }

    // -----------------------------------------------------------------------
    // Scenario 1: Desktop-first delivery (PC A + Phone C both online)
    // -----------------------------------------------------------------------
    // Confirm desktop devices strictly outrank Android phone in Bob's route list.
    let ranked_alice = bob.online_devices_for_user(alice_uid);
    assert_eq!(ranked_alice.last().copied(), Some(phone_c.device_id()));
    let top_desktop_did = ranked_alice[0];
    let top_desktop = if top_desktop_did == pc_a.device_id() {
        &pc_a
    } else {
        &pc_b
    };
    let other_desktop = if top_desktop_did == pc_a.device_id() {
        &pc_b
    } else {
        &pc_a
    };

    let payload1: Vec<u8> = (0..(180 * 1024)).map(|i| ((i * 31) % 251) as u8).collect();
    let hash1 = blake3_hash(&payload1);
    let file1_path = dir_src.path().join("控规总图_v1.bin");
    std::fs::write(&file1_path, &payload1).expect("write file1");

    let send1 = bob
        .enqueue_file_send(alice_uid, file1_path.clone())
        .await
        .expect("bob send file1");
    let bob_ft1 = bob
        .storage()
        .get_file_transfer(send1.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        bob_ft1.peer_did,
        id_to_hex(&top_desktop_did),
        "Bob must deliver directly to a desktop, never to Android phone when desktop is online"
    );
    assert_ne!(bob_ft1.peer_did, id_to_hex(&phone_c.device_id()));

    // Wait for top_desktop to receive file1 completely (Done).
    let deadline = Instant::now() + Duration::from_secs(8);
    let primary_ft1 = loop {
        if let Ok(Some(ft)) = top_desktop
            .storage()
            .get_file_transfer(send1.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "primary desktop did not finish receiving file1"
        );
        sleep(Duration::from_millis(30)).await;
    };
    let primary_ft1_path = primary_ft1.local_path.clone();
    assert_eq!(primary_ft1.direction, TransferDirection::Recv);
    assert_eq!(primary_ft1.peer_did, id_to_hex(&bob.device_id()));
    assert_eq!(
        std::fs::read(&primary_ft1_path).expect("read primary file1"),
        payload1
    );

    // Wait for other_desktop AND phone_c to automatically receive PendingManual metadata cards.
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let sub_card = other_desktop
            .storage()
            .get_file_transfer(send1.transfer_id.clone())
            .await
            .ok()
            .flatten();
        let phone_card = phone_c
            .storage()
            .get_file_transfer(send1.transfer_id.clone())
            .await
            .ok()
            .flatten();
        if let (Some(sc), Some(pc)) = (sub_card, phone_card)
            && sc.state == TransferState::PendingManual
            && sc.local_path.is_empty()
            && sc.blake3_hash.as_deref() == Some(id_to_hex(&hash1).as_str())
            && pc.state == TransferState::PendingManual
            && pc.local_path.is_empty()
            && pc.blake3_hash.as_deref() == Some(id_to_hex(&hash1).as_str())
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "other desktop and phone should automatically receive PendingManual cards with hash"
        );
        sleep(Duration::from_millis(30)).await;
    }

    // -----------------------------------------------------------------------
    // Scenario 5: Cross-account security isolation (Eve)
    // -----------------------------------------------------------------------
    let eve_forged_tid = "forged-transfer-eve-001".to_string();
    let eve_forged_mid = "forged-msg-eve-001".to_string();
    let forged_sync = ControlFrame::FileTransferMetaSync(FileTransferMetaSync {
        items: vec![FileTransferMetaItem {
            transfer_id: eve_forged_tid.clone(),
            msg_id: eve_forged_mid.clone(),
            conv_id: dm_conv_id(&eve.user_id()),
            sender_uid: eve.user_id(),
            sender_did: eve.device_id(),
            origin_peer_did: eve.device_id(),
            file_name: "evil.exe".to_string(),
            rel_path: String::new(),
            total_size: 1024,
            chunk_size: 64 * 1024,
            blake3_hash: Some([0xEE; 32]),
            created_at_ms: 1_766_000_000_000,
        }],
    });
    let _ = eve
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            top_desktop_did,
            CAP_MULTI_DEVICE_FILE_PULL,
            forged_sync,
            false,
        )
        .await;
    sleep(Duration::from_millis(250)).await;
    assert!(
        top_desktop
            .storage()
            .get_file_transfer(eve_forged_tid)
            .await
            .unwrap()
            .is_none(),
        "forged FileTransferMetaSync from Eve MUST be rejected"
    );
    assert!(
        top_desktop
            .storage()
            .get_message(eve_forged_mid)
            .await
            .unwrap()
            .is_none(),
        "forged message from Eve's FileTransferMetaSync MUST NOT be persisted"
    );

    let eve_pull_reply = eve
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            top_desktop_did,
            lm_proto::CAP_ON_DEMAND_FILE_PULL,
            ControlFrame::FilePullRequest(FilePullRequest {
                transfer_id: send1.transfer_id.clone(),
            }),
            true,
        )
        .await
        .expect("eve pull roundtrip");
    match eve_pull_reply {
        Some(ControlFrame::FilePullResponse(FilePullResponse::Rejected { reason, .. })) => {
            assert!(
                reason.contains("无权"),
                "expected unauthorized rejection reason, got: {reason}"
            );
        }
        other => panic!("expected Eve FilePullRequest on Recv/Done to be Rejected, got {other:?}"),
    }

    // -----------------------------------------------------------------------
    // Scenario 2: Original sender Bob shuts down -> pull from own desktop A
    // with ZERO state pollution on desktop A
    // -----------------------------------------------------------------------
    let bob_uid = bob.user_id();
    let bob_did = bob.device_id();
    bob.shutdown().await;
    let bob_gone = wait_until(Duration::from_secs(4), || {
        other_desktop.online_devices_for_user(bob_uid).is_empty()
            && phone_c.online_devices_for_user(bob_uid).is_empty()
    })
    .await;
    assert!(bob_gone, "devices should observe Bob going offline");

    // Both other_desktop AND phone_c pull file1 from top_desktop concurrently while Bob is offline!
    other_desktop
        .request_incoming_file(send1.transfer_id.clone(), None)
        .await
        .expect("other_desktop pull from own desktop while Bob offline");
    phone_c
        .request_incoming_file(send1.transfer_id.clone(), None)
        .await
        .expect("phone_c pull from own desktop while Bob offline");

    let deadline = Instant::now() + Duration::from_secs(8);
    let (sub_done, phone_done) = loop {
        let s = other_desktop
            .storage()
            .get_file_transfer(send1.transfer_id.clone())
            .await
            .ok()
            .flatten();
        let p = phone_c
            .storage()
            .get_file_transfer(send1.transfer_id.clone())
            .await
            .ok()
            .flatten();
        if let (Some(sf), Some(pf)) = (s, p)
            && sf.state == TransferState::Done
            && pf.state == TransferState::Done
        {
            break (sf, pf);
        }
        assert!(
            Instant::now() < deadline,
            "pulling from own desktop timed out"
        );
        sleep(Duration::from_millis(30)).await;
    };
    assert_eq!(
        blake3_hash(&std::fs::read(&sub_done.local_path).unwrap()),
        hash1
    );
    assert_eq!(
        blake3_hash(&std::fs::read(&phone_done.local_path).unwrap()),
        hash1
    );

    // Zero state-machine pollution assertion on top_desktop!
    let primary_ft1_after = top_desktop
        .storage()
        .get_file_transfer(send1.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(primary_ft1_after.direction, TransferDirection::Recv);
    assert_eq!(primary_ft1_after.state, TransferState::Done);
    assert_eq!(primary_ft1_after.local_path, primary_ft1_path);
    assert_eq!(primary_ft1_after.peer_did, id_to_hex(&bob_did));

    // -----------------------------------------------------------------------
    // Scenario 3: Both Bob and primary desktop online; delete primary desktop's
    // local copy -> secondary desktop auto-falls back to Bob (even with Tier 3
    // sender_did backup when file_transfers.peer_did was overwritten)
    // -----------------------------------------------------------------------
    let bob2 = LimesCore::start(make_cfg(
        3,
        dir_bob.path(),
        "Bob",
        "Bob-PC",
        DeviceType::Desktop,
    ))
    .await
    .expect("restart bob");
    assert_eq!(bob2.device_id(), bob_did);
    let bob_back = wait_until(Duration::from_secs(6), || {
        bob2.online_devices_for_user(alice_uid).len() == 3
            && top_desktop
                .online_devices_for_user(bob_uid)
                .contains(&bob_did)
            && other_desktop
                .online_devices_for_user(bob_uid)
                .contains(&bob_did)
    })
    .await;
    assert!(bob_back, "restarted bob should reconnect with cluster");

    // Shut down phone_c so other_desktop probes ONLY top_desktop (missing file) then Bob.
    phone_c.shutdown().await;
    let phone_gone = wait_until(Duration::from_secs(4), || {
        other_desktop.online_devices_for_user(alice_uid).len() == 1
    })
    .await;
    assert!(phone_gone);

    let payload2: Vec<u8> = (0..(150 * 1024))
        .map(|i| ((i * 17 + 7) % 253) as u8)
        .collect();
    let hash2 = blake3_hash(&payload2);
    let file2_path = dir_src.path().join("施工图_回退测试.bin");
    std::fs::write(&file2_path, &payload2).expect("write file2");

    // Send directly to top_desktop so only top_desktop (Recv) and Bob (Send) have it initially.
    let send2 = bob2
        .enqueue_file_send_to_device(top_desktop_did, file2_path, Some(dm_conv_id(&alice_uid)))
        .await
        .expect("bob send file2 to top_desktop");

    let deadline = Instant::now() + Duration::from_secs(8);
    let primary_ft2 = loop {
        if let Ok(Some(ft)) = top_desktop
            .storage()
            .get_file_transfer(send2.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "top_desktop did not finish receiving file2"
        );
        sleep(Duration::from_millis(30)).await;
    };

    // Wait for other_desktop to receive the PendingManual card for file2.
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut sub_card2 = loop {
        if let Ok(Some(ft)) = other_desktop
            .storage()
            .get_file_transfer(send2.transfer_id.clone())
            .await
            && ft.state == TransferState::PendingManual
            && ft.blake3_hash.as_deref() == Some(id_to_hex(&hash2).as_str())
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "other_desktop did not get PendingManual card for file2"
        );
        sleep(Duration::from_millis(30)).await;
    };

    // Delete top_desktop's local file copy!
    std::fs::remove_file(&primary_ft2.local_path).expect("delete primary file2 copy");

    // Also rewrite other_desktop's `peer_did` to a non-existent offline device to prove Tier 3
    // (`messages.sender_did` = Bob) fallback still succeeds after probing top_desktop.
    sub_card2.peer_did = id_to_hex(&[0xFA; 32]);
    other_desktop
        .storage()
        .upsert_file_transfer(sub_card2)
        .await
        .expect("rewrite peer_did for tier3 fallback test");

    other_desktop
        .request_incoming_file(send2.transfer_id.clone(), None)
        .await
        .expect("other_desktop should reject on deleted PC A and auto-fallback to Bob");

    let deadline = Instant::now() + Duration::from_secs(8);
    let sub_done2 = loop {
        if let Ok(Some(ft)) = other_desktop
            .storage()
            .get_file_transfer(send2.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "fallback pull from Bob did not complete"
        );
        sleep(Duration::from_millis(30)).await;
    };
    assert_eq!(
        blake3_hash(&std::fs::read(&sub_done2.local_path).unwrap()),
        hash2
    );

    // Bob's Send/Done record must stay untouched after read-only serving.
    let bob_ft2_after = bob2
        .storage()
        .get_file_transfer(send2.transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bob_ft2_after.direction, TransferDirection::Send);
    assert_eq!(bob_ft2_after.state, TransferState::Done);

    pc_a.shutdown().await;
    pc_b.shutdown().await;
    bob2.shutdown().await;
    eve.shutdown().await;
}

#[tokio::test]
async fn multi_device_offline_catchup_file_meta_sync_and_pull() {
    use lm_storage::TransferDirection;

    let dir_pc_a = TempDir::new("md-off-a");
    let dir_pc_b = TempDir::new("md-off-b");
    let dir_bob = TempDir::new("md-off-bob");
    let dir_src = TempDir::new("md-off-src");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(3);
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let make_cfg = |idx: usize, dir: &Path, name: &str, dev_name: &str| {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "mdoff",
            Ipv4Addr::new(192, 168, 82, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg = fast_loopback_config(dir, name, dev_name, DeviceType::Desktop, sub);
        cfg.peer_offline_timeout = Duration::from_millis(700);
        cfg.gossip_peer_timeout = Duration::from_millis(800);
        cfg
    };

    let pc_a = LimesCore::start(make_cfg(0, dir_pc_a.path(), "Alice", "Alice-Main-PC"))
        .await
        .expect("start pc_a");
    let pc_b = LimesCore::start(make_cfg(1, dir_pc_b.path(), "AliceSubInit", "Alice-Sub-PC"))
        .await
        .expect("start pc_b");
    let bob = LimesCore::start(make_cfg(2, dir_bob.path(), "Bob", "Bob-PC"))
        .await
        .expect("start bob");

    wait_for_peer(&pc_a, pc_b.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_a, bob.device_id(), Duration::from_secs(5)).await;

    let qr = pc_a.create_pairing_qr().await.expect("create qr");
    pc_b.pair_with_qr(&qr).await.expect("pair pc_b");
    let alice_uid = pc_a.user_id();
    let pc_a_did = pc_a.device_id();
    let pc_b_did = pc_b.device_id();

    let synced = wait_until(Duration::from_secs(5), || {
        pc_a.online_devices_for_user(alice_uid).contains(&pc_b_did)
            && pc_b.online_devices_for_user(alice_uid).contains(&pc_a_did)
    })
    .await;
    assert!(synced);

    // 1. Secondary PC B goes offline completely; wait for both PC A and Bob to observe it.
    pc_b.shutdown().await;
    let b_offline = wait_until(Duration::from_secs(4), || {
        pc_a.online_devices_for_user(alice_uid).is_empty()
            && bob.online_devices_for_user(alice_uid) == vec![pc_a_did]
    })
    .await;
    assert!(b_offline, "pc_a and bob should detect pc_b offline");

    // 2. While PC B is offline, Bob sends a file to PC A and PC A finishes receiving it.
    let payload: Vec<u8> = (0..(160 * 1024))
        .map(|i| ((i * 13 + 3) % 241) as u8)
        .collect();
    let expected_hash = blake3_hash(&payload);
    let src_path = dir_src.path().join("离线补拉图纸.bin");
    std::fs::write(&src_path, &payload).expect("write src");

    let send_info = bob
        .enqueue_file_send(alice_uid, src_path)
        .await
        .expect("bob send while pc_b offline");
    let deadline = Instant::now() + Duration::from_secs(8);
    let primary_ft = loop {
        if let Ok(Some(ft)) = pc_a
            .storage()
            .get_file_transfer(send_info.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "pc_a did not receive file while pc_b offline"
        );
        sleep(Duration::from_millis(30)).await;
    };

    // Shut down Bob too so PC B MUST catch up metadata via Trigger C AND pull bytes from PC A!
    bob.shutdown().await;

    // 3. Restart PC B from the same data_dir -> automatic Trigger C sync delivers PendingManual card!
    let pc_b2 = LimesCore::start(make_cfg(1, dir_pc_b.path(), "AliceSubInit", "Alice-Sub-PC"))
        .await
        .expect("restart pc_b");
    assert_eq!(pc_b2.user_id(), alice_uid);

    let deadline = Instant::now() + Duration::from_secs(8);
    let card = loop {
        if let Ok(Some(ft)) = pc_b2
            .storage()
            .get_file_transfer(send_info.transfer_id.clone())
            .await
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "restarted pc_b should auto-sync PendingManual card via SelfAccount SyncRequest"
        );
        sleep(Duration::from_millis(40)).await;
    };
    assert_eq!(card.direction, TransferDirection::Recv);
    assert_eq!(card.state, TransferState::PendingManual);
    assert!(card.local_path.is_empty());
    assert_eq!(
        card.blake3_hash.as_deref(),
        Some(id_to_hex(&expected_hash).as_str())
    );

    // 4. PC B pulls the file from PC A (Bob is offline) and verifies full integrity + zero pollution.
    pc_b2
        .request_incoming_file(send_info.transfer_id.clone(), None)
        .await
        .expect("pc_b2 pull from pc_a");

    let deadline = Instant::now() + Duration::from_secs(8);
    let b_done = loop {
        if let Ok(Some(ft)) = pc_b2
            .storage()
            .get_file_transfer(send_info.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "pc_b2 did not finish pulling from pc_a"
        );
        sleep(Duration::from_millis(30)).await;
    };
    assert_eq!(
        blake3_hash(&std::fs::read(&b_done.local_path).unwrap()),
        expected_hash
    );

    let primary_ft_after = pc_a
        .storage()
        .get_file_transfer(send_info.transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(primary_ft_after.direction, TransferDirection::Recv);
    assert_eq!(primary_ft_after.state, TransferState::Done);
    assert_eq!(primary_ft_after.local_path, primary_ft.local_path);

    pc_a.shutdown().await;
    pc_b2.shutdown().await;
}

#[tokio::test]
async fn same_account_custom_path_pull_and_stream02_first_self_conv_healing() {
    use lm_net::SendFileRequest;
    use lm_proto::{
        CAP_MULTI_DEVICE_FILE_PULL, DEFAULT_CHUNK_SIZE, FileTransferMetaItem, FileTransferMetaSync,
    };
    use lm_storage::TransferDirection;

    let dir_a = TempDir::new("self-fix-pc-a");
    let dir_b = TempDir::new("self-fix-pc-b");
    let dir_src = TempDir::new("self-fix-src");
    let dir_save_as = TempDir::new("self-fix-save-as");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(2);
    let addr_a = SocketAddr::new(IpAddr::V4(bind_ip), ports[0]);
    let addr_b = SocketAddr::new(IpAddr::V4(bind_ip), ports[1]);

    let cfg_a = fast_loopback_config(
        dir_a.path(),
        "Alice",
        "Alice-PC-A",
        DeviceType::Desktop,
        SimulatedSubnet::with_port(
            "selffix",
            Ipv4Addr::new(192, 168, 82, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[0],
        )
        .with_targets(vec![addr_b]),
    );
    let cfg_b = fast_loopback_config(
        dir_b.path(),
        "AliceInit",
        "Alice-PC-B",
        DeviceType::Desktop,
        SimulatedSubnet::with_port(
            "selffix",
            Ipv4Addr::new(192, 168, 82, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[1],
        )
        .with_targets(vec![addr_a]),
    );

    let pc_a = LimesCore::start(cfg_a).await.expect("start pc_a");
    let pc_b = LimesCore::start(cfg_b).await.expect("start pc_b");

    wait_for_peer(&pc_a, pc_b.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_b, pc_a.device_id(), Duration::from_secs(5)).await;
    let qr = pc_a.create_pairing_qr().await.expect("create qr");
    pc_b.pair_with_qr(&qr).await.expect("pair pc_b");
    assert_eq!(pc_a.user_id(), pc_b.user_id());
    wait_for_peer(&pc_a, pc_b.device_id(), Duration::from_secs(5)).await;
    wait_for_peer(&pc_b, pc_a.device_id(), Duration::from_secs(5)).await;

    // 1. Stream 0x02 arrives directly on pc_b BEFORE any ChatMessage or FileTransferMetaSync.
    let direct_bytes = b"direct stream 0x02 payload before meta sync".repeat(128);
    let direct_hash = blake3_hash(&direct_bytes);
    let direct_src = dir_src.path().join("early_stream.bin");
    std::fs::write(&direct_src, &direct_bytes).expect("write direct src");
    let direct_req = SendFileRequest::from_path(&direct_src).expect("build direct req");
    let direct_msg_id = direct_req.msg_id.clone();
    let direct_tid = direct_req.transfer_id.clone();

    pc_a.net()
        .unwrap()
        .send_file_to_peer(pc_b.device_id(), direct_req, |_| {})
        .await
        .expect("send raw stream 0x02");

    let ghost_conv = format!("dm:{}", id_to_hex(&pc_a.device_id()));
    let own_uid_hex = id_to_hex(&pc_b.user_id());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let msg = pc_b
            .storage()
            .get_message(direct_msg_id.clone())
            .await
            .ok()
            .flatten();
        let ghost_row = pc_b
            .storage()
            .get_conversation(ghost_conv.clone())
            .await
            .ok()
            .flatten();
        if msg.is_some_and(|m| m.conv_id == SELF_CONV_ID && m.sender_uid == own_uid_hex)
            && ghost_row.is_none()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Stream 0x02 arriving before meta sync must heal message into SELF_CONV_ID without leaving dm:<peer_did>"
        );
        sleep(Duration::from_millis(30)).await;
    }
    let healed_ft = pc_b
        .storage()
        .get_file_transfer(direct_tid)
        .await
        .expect("get healed ft")
        .expect("healed ft exists");
    assert_eq!(healed_ft.state, TransferState::Done);
    assert_eq!(
        blake3_hash(&std::fs::read(&healed_ft.local_path).unwrap()),
        direct_hash
    );

    // 2. FileTransferMetaSync PendingManual card accepted via accept_or_pull_incoming_file with exact Save-As path.
    let synced_bytes = b"synced pending_manual payload for desktop save-as".repeat(64);
    let synced_hash = blake3_hash(&synced_bytes);
    let synced_src = dir_src.path().join("budget.xlsx");
    std::fs::write(&synced_src, &synced_bytes).expect("write synced src");
    let synced_msg_id = ulid::Ulid::new().to_string();
    let synced_tid = ulid::Ulid::new().to_string();

    pc_a.storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: SELF_CONV_ID.to_string(),
            conv_type: lm_storage::ConversationType::SelfChat,
            title: "文件传输助手".to_string(),
            is_pinned: true,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 10_000,
            is_hidden: false,
        })
        .await
        .expect("upsert pc_a self conv");
    pc_a.storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: synced_msg_id.clone(),
                conv_id: SELF_CONV_ID.to_string(),
                sender_uid: id_to_hex(&pc_a.user_id()),
                sender_did: id_to_hex(&pc_a.device_id()),
                msg_type: lm_storage::MessageType::File,
                content: "budget.xlsx".to_string(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Sent,
                created_at: 10_000,
                sort_ts: 10_000,
                extra_json: None,
            },
            Some("budget.xlsx".to_string()),
        )
        .await
        .expect("insert pc_a send msg");
    pc_a.storage()
        .upsert_file_transfer(lm_storage::FileTransferRecord {
            transfer_id: synced_tid.clone(),
            msg_id: synced_msg_id.clone(),
            direction: TransferDirection::Send,
            peer_did: id_to_hex(&pc_b.device_id()),
            file_name: "budget.xlsx".to_string(),
            rel_path: String::new(),
            total_size: synced_bytes.len() as u64,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: Some(id_to_hex(&synced_hash)),
            local_path: synced_src.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: synced_bytes.len() as u64,
            state: TransferState::Done,
            updated_at: 10_000,
            has_remote_copy: false,
        })
        .await
        .expect("upsert pc_a send ft");

    pc_a.net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            pc_b.device_id(),
            CAP_MULTI_DEVICE_FILE_PULL,
            lm_proto::ControlFrame::FileTransferMetaSync(FileTransferMetaSync {
                items: vec![FileTransferMetaItem {
                    transfer_id: synced_tid.clone(),
                    msg_id: synced_msg_id.clone(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: pc_a.user_id(),
                    sender_did: pc_a.device_id(),
                    origin_peer_did: pc_a.device_id(),
                    file_name: "budget.xlsx".to_string(),
                    rel_path: String::new(),
                    total_size: synced_bytes.len() as u64,
                    chunk_size: DEFAULT_CHUNK_SIZE,
                    blake3_hash: Some(synced_hash),
                    created_at_ms: 10_000,
                }],
            }),
            false,
        )
        .await
        .expect("send meta sync");

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Some(ft)) = pc_b.storage().get_file_transfer(synced_tid.clone()).await
            && ft.state == TransferState::PendingManual
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "pc_b did not receive PendingManual card"
        );
        sleep(Duration::from_millis(30)).await;
    }

    let custom_save_path = dir_save_as.path().join("renamed_budget_final.xlsx");
    pc_b.accept_or_pull_incoming_file(synced_tid.clone(), Some(custom_save_path.clone()))
        .await
        .expect("accept_or_pull_incoming_file must handle DB-only PendingManual card with exact Save-As path");

    let deadline = Instant::now() + Duration::from_secs(6);
    let saved_ft = loop {
        if let Ok(Some(ft)) = pc_b.storage().get_file_transfer(synced_tid.clone()).await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(Instant::now() < deadline, "pc_b pull did not complete");
        sleep(Duration::from_millis(30)).await;
    };
    assert_eq!(PathBuf::from(&saved_ft.local_path), custom_save_path);
    assert_eq!(
        blake3_hash(&std::fs::read(&custom_save_path).unwrap()),
        synced_hash
    );

    pc_a.shutdown().await;
    pc_b.shutdown().await;
}

// ---------------------------------------------------------------------------
// Step 3: 3-Device Multi-Device File Routing Policy Integration Tests
// ---------------------------------------------------------------------------

async fn start_three_device_cluster(
    label: &str,
    with_colleague: bool,
) -> (
    Vec<TempDir>,
    LimesCore,
    LimesCore,
    LimesCore,
    Option<LimesCore>,
) {
    let count = if with_colleague { 4 } else { 3 };
    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(count);
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let make_cfg = |idx: usize, dir: &Path, name: &str, dev_name: &str, dt: DeviceType| {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "step3lan",
            Ipv4Addr::new(192, 168, 92, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg = fast_loopback_config(dir, name, dev_name, dt, sub);
        cfg.peer_offline_timeout = Duration::from_millis(900);
        cfg.gossip_peer_timeout = Duration::from_millis(1000);
        cfg
    };

    let mut dirs = Vec::new();
    dirs.push(TempDir::new(&format!("{label}-a")));
    // Slight spacing ensures strictly ordered `issued_at` timestamps (A < B < C).
    let pc_a = LimesCore::start(make_cfg(
        0,
        dirs[0].path(),
        "Alice",
        "Alice-Desktop-A",
        DeviceType::Desktop,
    ))
    .await
    .expect("start pc_a");

    sleep(Duration::from_millis(15)).await;
    dirs.push(TempDir::new(&format!("{label}-b")));
    let pc_b = LimesCore::start(make_cfg(
        1,
        dirs[1].path(),
        "AliceBInit",
        "Alice-Desktop-B",
        DeviceType::Desktop,
    ))
    .await
    .expect("start pc_b");

    sleep(Duration::from_millis(15)).await;
    dirs.push(TempDir::new(&format!("{label}-c")));
    let phone_c = LimesCore::start(make_cfg(
        2,
        dirs[2].path(),
        "AliceCInit",
        "Alice-Android-C",
        DeviceType::Android,
    ))
    .await
    .expect("start phone_c");

    let colleague = if with_colleague {
        dirs.push(TempDir::new(&format!("{label}-bob")));
        Some(
            LimesCore::start(make_cfg(
                3,
                dirs[3].path(),
                "Bob",
                "Bob-PC",
                DeviceType::Desktop,
            ))
            .await
            .expect("start bob"),
        )
    } else {
        None
    };

    wait_for_peer(&pc_a, pc_b.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&pc_a, phone_c.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&pc_b, pc_a.device_id(), Duration::from_secs(6)).await;
    wait_for_peer(&phone_c, pc_a.device_id(), Duration::from_secs(6)).await;

    // Pair Desktop B first, then Android C, so issued_at(A) < issued_at(B) < issued_at(C).
    for joiner in [&pc_b, &phone_c] {
        sleep(Duration::from_millis(20)).await;
        let mut paired = false;
        let mut last_err = None;
        for _ in 0..3 {
            if joiner.user_id() == pc_a.user_id() {
                paired = true;
                break;
            }
            let qr = pc_a.create_pairing_qr().await.expect("create qr");
            match joiner.pair_with_qr(&qr).await {
                Ok(_) => {
                    paired = true;
                    break;
                }
                Err(err) => {
                    last_err = Some(err);
                    sleep(Duration::from_millis(120)).await;
                }
            }
        }
        assert!(paired, "pairing failed: {last_err:?}");
    }

    let uid = pc_a.user_id();
    let synced = wait_until(Duration::from_secs(8), || {
        pc_a.own_other_online_devices_count() == 2
            && pc_b.own_other_online_devices_count() == 2
            && phone_c.own_other_online_devices_count() == 2
    })
    .await;
    assert!(
        synced,
        "all three same-account devices must discover each other"
    );

    // Ensure all three devices persisted each other's verified DeviceCerts & elected A as primary.
    let mut certs_ok = false;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        let a_n = pc_a
            .storage()
            .list_devices_for_user(id_to_hex(&uid))
            .await
            .unwrap_or_default()
            .len();
        let b_n = pc_b
            .storage()
            .list_devices_for_user(id_to_hex(&uid))
            .await
            .unwrap_or_default()
            .len();
        let c_n = phone_c
            .storage()
            .list_devices_for_user(id_to_hex(&uid))
            .await
            .unwrap_or_default()
            .len();
        if a_n >= 3 && b_n >= 3 && c_n >= 3 {
            certs_ok = true;
            break;
        }
        sleep(Duration::from_millis(40)).await;
    }
    assert!(
        certs_ok,
        "all three devices must persist sibling DeviceCerts"
    );

    if let Some(ref bob) = colleague {
        let bob_ready = wait_until(Duration::from_secs(6), || {
            let ranked = bob.online_devices_for_user(uid);
            ranked.contains(&pc_a.device_id())
                && ranked.contains(&pc_b.device_id())
                && ranked.contains(&phone_c.device_id())
        })
        .await;
        assert!(bob_ready, "colleague bob must discover all 3 Alice devices");
    }

    (dirs, pc_a, pc_b, phone_c, colleague)
}

#[tokio::test]
async fn step3_default_primary_election_and_colleague_routing_priority() {
    use lm_proto::{CAP_PRIMARY_DEVICE, MultiDeviceFileMode, has_capability};
    use std::collections::BTreeMap;

    let (dirs, pc_a, pc_b, phone_c, bob_opt) = start_three_device_cluster("s3-prio", true).await;
    let bob = bob_opt.expect("bob node");
    let uid = pc_a.user_id();

    // 1. Default earliest desktop (pc_a) is elected primary on all three devices.
    assert_eq!(
        pc_a.effective_primary_device_id().await,
        Some(pc_a.device_id())
    );
    assert_eq!(
        pc_b.effective_primary_device_id().await,
        Some(pc_a.device_id())
    );
    assert_eq!(
        phone_c.effective_primary_device_id().await,
        Some(pc_a.device_id())
    );

    let a_primary_flag = wait_until(Duration::from_secs(5), || {
        let peers = bob.net().unwrap().peers();
        let a_ok = peers.iter().any(|p| {
            p.device_id == pc_a.device_id()
                && has_capability(p.capability_flags, CAP_PRIMARY_DEVICE)
        });
        let b_ok = peers.iter().any(|p| {
            p.device_id == pc_b.device_id()
                && !has_capability(p.capability_flags, CAP_PRIMARY_DEVICE)
        });
        a_ok && b_ok
    })
    .await;
    assert!(
        a_primary_flag,
        "bob must see CAP_PRIMARY_DEVICE on pc_a only"
    );
    assert_eq!(
        bob.online_devices_for_user(uid).first().copied(),
        Some(pc_a.device_id()),
        "colleague must rank default primary pc_a first"
    );

    // 2. Designate pc_b as explicit primary -> flag swaps and colleague routes file to pc_b.
    pc_a.update_multi_device_file_policy(
        MultiDeviceFileMode::PrimaryDevice,
        Some(pc_b.device_id()),
        BTreeMap::new(),
    )
    .await
    .expect("set pc_b as primary");

    let swapped = wait_until(Duration::from_secs(6), || {
        let peers = bob.net().unwrap().peers();
        let b_on = peers.iter().any(|p| {
            p.device_id == pc_b.device_id()
                && has_capability(p.capability_flags, CAP_PRIMARY_DEVICE)
        });
        let a_off = peers.iter().any(|p| {
            p.device_id == pc_a.device_id()
                && !has_capability(p.capability_flags, CAP_PRIMARY_DEVICE)
        });
        b_on && a_off
    })
    .await;
    assert!(swapped, "CAP_PRIMARY_DEVICE must swap from pc_a to pc_b");
    assert_eq!(
        bob.online_devices_for_user(uid).first().copied(),
        Some(pc_b.device_id()),
        "colleague must now rank designated primary pc_b first"
    );

    let payload = b"routed-to-designated-primary-b".repeat(64);
    let expected_hash = blake3_hash(&payload);
    let src_file = dirs[0].path().join("to_alice_primary.bin");
    std::fs::write(&src_file, &payload).expect("write src");

    let mut b_ev = pc_b.subscribe();
    let info = bob
        .enqueue_file_send(uid, src_file)
        .await
        .expect("bob send to alice");
    let b_local_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == info.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(
        blake3_hash(&std::fs::read(&b_local_path).unwrap()),
        expected_hash
    );

    pc_a.shutdown().await;
    pc_b.shutdown().await;
    phone_c.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn step3_primary_device_mode_android_to_self_pushes_primary_and_b_pulls_after_c_offline() {
    let (dirs, pc_a, pc_b, phone_c, _) = start_three_device_cluster("s3-pd-c", false).await;
    let uid = pc_a.user_id();
    assert_eq!(
        pc_a.effective_primary_device_id().await,
        Some(pc_a.device_id())
    );
    assert_eq!(
        phone_c.effective_primary_device_id().await,
        Some(pc_a.device_id())
    );

    let bytes: Vec<u8> = (0..12_000).map(|i| ((i * 13 + 7) % 251) as u8).collect();
    let expected_hash = blake3_hash(&bytes);
    let src = dirs[2].path().join("phone_capture.dat");
    std::fs::write(&src, &bytes).expect("write capture");

    let mut a_ev = pc_a.subscribe();
    let mut b_ev = pc_b.subscribe();

    let queued = phone_c
        .enqueue_file_send(uid, src)
        .await
        .expect("phone_c send to self");

    // Primary A automatically receives the file via Stream 0x02.
    let a_path = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == queued.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(blake3_hash(&std::fs::read(&a_path).unwrap()), expected_hash);

    // Secondary B silently stores PendingManual card without prompting.
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if let Ok(Some(ft)) = pc_b
            .storage()
            .get_file_transfer(queued.transfer_id.clone())
            .await
            && ft.state == TransferState::PendingManual
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "pc_b must receive PendingManual card"
        );
        sleep(Duration::from_millis(30)).await;
    }
    let mut b_saw_prompt = false;
    while let Ok(ev) = b_ev.try_recv() {
        if let CoreEvent::FileOfferPending {
            transfer_id,
            should_prompt,
            ..
        } = ev
            && transfer_id == queued.transfer_id
            && should_prompt
        {
            b_saw_prompt = true;
        }
    }
    assert!(
        !b_saw_prompt,
        "secondary pc_b must NOT pop up prompt in PrimaryDevice mode"
    );

    // Take sender phone_c offline.
    let c_did = phone_c.device_id();
    phone_c.shutdown().await;
    let c_offline = wait_until(Duration::from_secs(5), || {
        !pc_b.routes().iter().any(|r| r.device_id == c_did)
    })
    .await;
    assert!(c_offline, "phone_c must appear offline to pc_b");

    // B clicks download -> pulls seamlessly from primary A!
    pc_b.request_incoming_file(queued.transfer_id.clone(), None)
        .await
        .expect("pc_b pull from pc_a");
    let b_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == queued.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(blake3_hash(&std::fs::read(&b_path).unwrap()), expected_hash);

    // Bonus check (Requirement 7.3): delete local file on B and re-download from A!
    std::fs::remove_file(&b_path).expect("delete b local copy");
    let alt_dir = TempDir::new("s3-redl");
    pc_b.request_incoming_file(
        queued.transfer_id.clone(),
        Some(alt_dir.path().to_path_buf()),
    )
    .await
    .expect("re-download deleted Done file from pc_a");
    let b_redl_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == queued.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(b_redl_path, alt_dir.path().join("phone_capture.dat"));
    assert_eq!(
        blake3_hash(&std::fs::read(&b_redl_path).unwrap()),
        expected_hash
    );

    pc_a.shutdown().await;
    pc_b.shutdown().await;
}

#[tokio::test]
async fn step3_primary_device_mode_primary_self_send_and_per_device_auto_receive() {
    use lm_proto::MultiDeviceFileMode;
    use std::collections::BTreeMap;

    let (dirs, pc_a, pc_b, phone_c, _) = start_three_device_cluster("s3-pd-a", false).await;
    let uid = pc_a.user_id();

    // Limit pc_b auto-accept threshold to 64 KiB for deterministic small vs large check.
    let small_bytes_1 = b"primary-self-small-1".repeat(256);
    let small_path_1 = dirs[0].path().join("small_1.bin");
    std::fs::write(&small_path_1, &small_bytes_1).expect("write small_1");

    let mut b_ev = pc_b.subscribe();
    let mut c_ev = phone_c.subscribe();

    // 1. Primary A sends to Transfer Assistant with default policy (B/C auto-receive off).
    let q1 = pc_a
        .enqueue_file_send(uid, small_path_1)
        .await
        .expect("pc_a self send 1");

    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if let Ok(Some(ft)) = pc_a
            .storage()
            .get_file_transfer(q1.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
            && ft.blake3_hash.is_some()
        {
            assert!(
                !ft.has_remote_copy,
                "local-only self send must keep has_remote_copy == false until pulled"
            );
            break;
        }
        assert!(Instant::now() < deadline, "pc_a must hash & mark q1 Done");
        sleep(Duration::from_millis(25)).await;
    }

    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let b_ok = pc_b
            .storage()
            .get_file_transfer(q1.transfer_id.clone())
            .await
            .ok()
            .flatten()
            .is_some_and(|ft| ft.state == TransferState::PendingManual);
        let c_ok = phone_c
            .storage()
            .get_file_transfer(q1.transfer_id.clone())
            .await
            .ok()
            .flatten()
            .is_some_and(|ft| ft.state == TransferState::PendingManual);
        if b_ok && c_ok {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "both B and C must store silent card"
        );
        sleep(Duration::from_millis(30)).await;
    }
    while let Ok(ev) = b_ev.try_recv() {
        assert!(
            !matches!(ev, CoreEvent::FileOfferPending { ref transfer_id, should_prompt: true, .. } if transfer_id == &q1.transfer_id),
            "B must not prompt for q1"
        );
    }
    while let Ok(ev) = c_ev.try_recv() {
        assert!(
            !matches!(ev, CoreEvent::FileOfferPending { ref transfer_id, should_prompt: true, .. } if transfer_id == &q1.transfer_id),
            "C must not prompt for q1"
        );
    }

    // 2. Restart-free threshold override on B? Wait: B's CoreConfig was copied at start, so
    // use a real 3rd test node or check desktop default (200 MiB) vs Android (20 MiB)?
    // Even simpler: test small file auto-pull on B directly, and on C (or restart B with 64KiB
    // override) test large file prompt!
    let mut overrides = BTreeMap::new();
    overrides.insert(pc_b.device_id(), true);
    let updated = pc_a
        .update_multi_device_file_policy(MultiDeviceFileMode::PrimaryDevice, None, overrides)
        .await
        .expect("enable auto-receive on B");
    let converged = wait_until(Duration::from_secs(6), || {
        pc_b.get_multi_device_file_policy().updated_at_ms == updated.updated_at_ms
            && phone_c.get_multi_device_file_policy().updated_at_ms == updated.updated_at_ms
    })
    .await;
    assert!(converged, "policy override must converge to B and C");

    let small_bytes_2 = b"primary-self-auto-pull-b".repeat(256);
    let small_hash_2 = blake3_hash(&small_bytes_2);
    let small_path_2 = dirs[0].path().join("small_2.bin");
    std::fs::write(&small_path_2, &small_bytes_2).expect("write small_2");

    let q2 = pc_a
        .enqueue_file_send(uid, small_path_2)
        .await
        .expect("pc_a self send 2");

    let b_q2_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == q2.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(
        blake3_hash(&std::fs::read(&b_q2_path).unwrap()),
        small_hash_2
    );
    let c_q2_ft = phone_c
        .storage()
        .get_file_transfer(q2.transfer_id.clone())
        .await
        .unwrap();
    if let Some(ft) = c_q2_ft {
        assert_eq!(ft.state, TransferState::PendingManual);
    }

    // 3. Configure B with 1 MiB desktop_auto_accept_max_mb (live via set_desktop_file_policy)
    // and send a 1.5 MiB file -> B must prompt (should_prompt: true) instead of auto-pulling!
    pc_b.set_desktop_file_policy(1, false);
    let large_bytes = vec![0x5Au8; 1_572_864]; // 1.5 MiB > 1 MiB threshold
    let large_path = dirs[0].path().join("large_1500k.bin");
    std::fs::write(&large_path, &large_bytes).expect("write large file");

    let q3 = pc_a
        .enqueue_file_send(uid, large_path)
        .await
        .expect("pc_a self send large");

    let prompted_q3 = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileOfferPending {
            transfer_id,
            should_prompt,
            ..
        } if transfer_id == q3.transfer_id && should_prompt => Some(transfer_id),
        _ => None,
    })
    .await;
    assert_eq!(prompted_q3, q3.transfer_id);

    let b_q3_ft = pc_b
        .storage()
        .get_file_transfer(q3.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        b_q3_ft.state,
        TransferState::PendingManual,
        "oversized file must stay PendingManual awaiting user confirmation"
    );

    pc_a.shutdown().await;
    pc_b.shutdown().await;
    phone_c.shutdown().await;
}

#[tokio::test]
async fn step3_ask_all_mode_claim_dismiss_pull_from_b_and_remote_copy() {
    use lm_proto::MultiDeviceFileMode;
    use std::collections::BTreeMap;

    let (dirs, pc_a, pc_b, phone_c, _) = start_three_device_cluster("s3-ask", false).await;
    let uid = pc_a.user_id();

    let updated = pc_a
        .update_multi_device_file_policy(MultiDeviceFileMode::AskAll, None, BTreeMap::new())
        .await
        .expect("switch to AskAll");
    let converged = wait_until(Duration::from_secs(6), || {
        pc_b.get_multi_device_file_policy().updated_at_ms == updated.updated_at_ms
            && phone_c.get_multi_device_file_policy().updated_at_ms == updated.updated_at_ms
    })
    .await;
    assert!(
        converged,
        "AskAll policy must converge to all three devices"
    );

    let payload = b"ask-all-shared-deck-bytes".repeat(256);
    let expected_hash = blake3_hash(&payload);
    let src = dirs[2].path().join("deck_ask_all.pptx");
    std::fs::write(&src, &payload).expect("write deck");

    let mut a_ev = pc_a.subscribe();
    let mut b_ev = pc_b.subscribe();

    let q = phone_c
        .enqueue_file_send(uid, src)
        .await
        .expect("phone_c send in AskAll mode");

    // Verify both A and B receive prompt (`should_prompt: true`), and C starts with has_remote_copy == false.
    let a_prompt = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileOfferPending {
            transfer_id,
            should_prompt,
            ..
        } if transfer_id == q.transfer_id && should_prompt => Some(transfer_id),
        _ => None,
    })
    .await;
    let b_prompt = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileOfferPending {
            transfer_id,
            should_prompt,
            ..
        } if transfer_id == q.transfer_id && should_prompt => Some(transfer_id),
        _ => None,
    })
    .await;
    assert_eq!(a_prompt, q.transfer_id);
    assert_eq!(b_prompt, q.transfer_id);

    let deadline = Instant::now() + Duration::from_secs(6);
    let c_before = loop {
        if let Ok(Some(ft)) = phone_c
            .storage()
            .get_file_transfer(q.transfer_id.clone())
            .await
            && ft.state == TransferState::Done
        {
            break ft;
        }
        assert!(
            Instant::now() < deadline,
            "C must mark local Send record Done"
        );
        sleep(Duration::from_millis(25)).await;
    };
    assert!(!c_before.has_remote_copy);

    // Ensure no duplicate MessageReceived accompanied FileOfferPending on A.
    while let Ok(ev) = a_ev.try_recv() {
        assert!(
            !matches!(ev, CoreEvent::MessageReceived { ref message, .. } if message.msg_id == q.msg_id),
            "AskAll FileOfferPending must NOT emit duplicate MessageReceived"
        );
    }

    // B accepts/pulls -> A receives FileOfferDismissed while keeping PendingManual card.
    pc_b.request_incoming_file(q.transfer_id.clone(), None)
        .await
        .expect("pc_b accept/pull");

    let dismissed_by = wait_event(&mut a_ev, Duration::from_secs(6), |ev| match ev {
        CoreEvent::FileOfferDismissed {
            transfer_id,
            claimed_by_device_id,
        } if transfer_id == q.transfer_id => Some(claimed_by_device_id),
        _ => None,
    })
    .await;
    assert_eq!(dismissed_by, pc_b.device_id());

    let a_card_kept = pc_a
        .storage()
        .get_file_transfer(q.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        a_card_kept.state,
        TransferState::PendingManual,
        "A must retain PendingManual card after FileOfferDismissed"
    );

    let b_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == q.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(blake3_hash(&std::fs::read(&b_path).unwrap()), expected_hash);

    // Sender C must flip has_remote_copy to true.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if pc_a.routes().len() >= 2
            && phone_c
                .storage()
                .get_file_transfer(q.transfer_id.clone())
                .await
                .ok()
                .flatten()
                .is_some_and(|ft| ft.has_remote_copy)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "C must mark has_remote_copy = true"
        );
        sleep(Duration::from_millis(30)).await;
    }

    // Take C offline -> A pulls the file directly from B!
    let c_did = phone_c.device_id();
    phone_c.shutdown().await;
    let c_offline = wait_until(Duration::from_secs(5), || {
        !pc_a.routes().iter().any(|r| r.device_id == c_did)
    })
    .await;
    assert!(c_offline, "phone_c must go offline");

    pc_a.request_incoming_file(q.transfer_id.clone(), None)
        .await
        .expect("pc_a pull from pc_b");
    let a_path = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == q.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(blake3_hash(&std::fs::read(&a_path).unwrap()), expected_hash);

    pc_a.shutdown().await;
    pc_b.shutdown().await;
}

#[tokio::test]
async fn step3_policy_lww_sync_converges_across_three_devices_and_rejects_stale() {
    use lm_proto::{CAP_MULTI_DEVICE_FILE_POLICY, MultiDeviceFileMode, MultiDeviceFilePolicySync};
    use std::collections::BTreeMap;

    let (_dirs, pc_a, pc_b, phone_c, _) = start_three_device_cluster("s3-lww", false).await;

    // 1. A switches to AskAll -> B and C converge.
    let p1 = pc_a
        .update_multi_device_file_policy(MultiDeviceFileMode::AskAll, None, BTreeMap::new())
        .await
        .expect("p1");
    let ok1 = wait_until(Duration::from_secs(6), || {
        pc_b.get_multi_device_file_policy() == p1 && phone_c.get_multi_device_file_policy() == p1
    })
    .await;
    assert!(ok1, "all devices must converge to p1");

    // 2. B updates to PrimaryDevice with primary=B and auto-receive override on C -> A and C converge.
    let mut rules = BTreeMap::new();
    rules.insert(phone_c.device_id(), true);
    let p2 = pc_b
        .update_multi_device_file_policy(
            MultiDeviceFileMode::PrimaryDevice,
            Some(pc_b.device_id()),
            rules,
        )
        .await
        .expect("p2");
    assert!(p2.updated_at_ms > p1.updated_at_ms);

    let ok2 = wait_until(Duration::from_secs(6), || {
        pc_a.get_multi_device_file_policy() == p2 && phone_c.get_multi_device_file_policy() == p2
    })
    .await;
    assert!(ok2, "all devices must converge to newer p2");
    assert_eq!(
        pc_a.effective_primary_device_id().await,
        Some(pc_b.device_id())
    );
    assert_eq!(
        phone_c.effective_primary_device_id().await,
        Some(pc_b.device_id())
    );

    // 3. Send a stale AskAll frame (updated_at_ms = p1.updated_at_ms) to A -> A MUST reject it.
    phone_c
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            pc_a.device_id(),
            CAP_MULTI_DEVICE_FILE_POLICY,
            ControlFrame::MultiDeviceFilePolicySync(MultiDeviceFilePolicySync {
                mode: MultiDeviceFileMode::AskAll,
                primary_device_id: None,
                per_device_auto_receive: Vec::new(),
                updated_at_ms: p1.updated_at_ms,
            }),
            false,
        )
        .await
        .expect("send stale policy frame");

    sleep(Duration::from_millis(250)).await;
    assert_eq!(
        pc_a.get_multi_device_file_policy(),
        p2,
        "stale policy frame must never overwrite newer LWW policy"
    );

    pc_a.shutdown().await;
    pc_b.shutdown().await;
    phone_c.shutdown().await;
}

#[tokio::test]
async fn step3_concurrent_sibling_pull_while_send_transferring_succeeds_read_only() {
    use lm_proto::{
        CAP_ON_DEMAND_FILE_PULL, DEFAULT_CHUNK_SIZE, FilePullRequest, FilePullResponse,
    };
    use lm_storage::{FileTransferRecord, MessageRecord, MessageType, TransferDirection};

    let (dirs, pc_a, pc_b, phone_c, _) = start_three_device_cluster("s3-conc-pull", false).await;
    let uid = pc_a.user_id();

    let payload = b"concurrent-sibling-read-only-serve-bytes".repeat(128);
    let expected_hash = blake3_hash(&payload);
    let src_path = dirs[2].path().join("concurrent_pull.bin");
    std::fs::write(&src_path, &payload).expect("write source");

    let msg_id = ulid::Ulid::new().to_string();
    let transfer_id = ulid::Ulid::new().to_string();

    phone_c
        .storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: SELF_CONV_ID.to_string(),
            conv_type: lm_storage::ConversationType::SelfChat,
            title: "文件传输助手".to_string(),
            is_pinned: true,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 10_000,
            is_hidden: false,
        })
        .await
        .expect("ensure c self conv");
    phone_c
        .storage()
        .insert_message(
            MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: SELF_CONV_ID.to_string(),
                sender_uid: id_to_hex(&uid),
                sender_did: id_to_hex(&phone_c.device_id()),
                msg_type: MessageType::File,
                content: "concurrent_pull.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Sending,
                created_at: 10_000,
                sort_ts: 10_000,
                extra_json: None,
            },
            Some("concurrent_pull.bin".to_string()),
        )
        .await
        .expect("insert c msg");
    phone_c
        .storage()
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Send,
            peer_did: id_to_hex(&pc_a.device_id()),
            file_name: "concurrent_pull.bin".to_string(),
            rel_path: String::new(),
            total_size: payload.len() as u64,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: Some(id_to_hex(&expected_hash)),
            local_path: src_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::Transferring,
            updated_at: 10_000,
            has_remote_copy: false,
        })
        .await
        .expect("insert c transferring ft");

    // Simulate active primary Stream 0x02 push holding main stop_key `transfer_id` on phone_c.
    // Call `pc_a` sending FilePullRequest while `transfer_id` is active on `phone_c` via another
    // real transfer or direct `send_control_frame_to_peer_if_capable` after triggering a paused/active
    // card on `pc_b`.
    pc_b.storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: SELF_CONV_ID.to_string(),
            conv_type: lm_storage::ConversationType::SelfChat,
            title: "文件传输助手".to_string(),
            is_pinned: true,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 10_000,
            is_hidden: false,
        })
        .await
        .expect("ensure b self conv");
    pc_b.storage()
        .insert_message(
            MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: SELF_CONV_ID.to_string(),
                sender_uid: id_to_hex(&uid),
                sender_did: id_to_hex(&phone_c.device_id()),
                msg_type: MessageType::File,
                content: "concurrent_pull.bin".to_string(),
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: 10_000,
                sort_ts: 10_000,
                extra_json: None,
            },
            Some("concurrent_pull.bin".to_string()),
        )
        .await
        .expect("insert b msg");
    pc_b.storage()
        .upsert_file_transfer(FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Recv,
            peer_did: id_to_hex(&phone_c.device_id()),
            file_name: "concurrent_pull.bin".to_string(),
            rel_path: String::new(),
            total_size: payload.len() as u64,
            chunk_size: DEFAULT_CHUNK_SIZE,
            blake3_hash: Some(id_to_hex(&expected_hash)),
            local_path: String::new(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: TransferState::PendingManual,
            updated_at: 10_000,
            has_remote_copy: false,
        })
        .await
        .expect("insert b pending card");

    // Sibling B sends FilePullRequest directly to C (while C's record is Send + Transferring for A)
    // and receives Accepted + complete file over read-only serve!
    let mut b_ev = pc_b.subscribe();
    let reply = pc_b
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            phone_c.device_id(),
            CAP_ON_DEMAND_FILE_PULL,
            ControlFrame::FilePullRequest(FilePullRequest {
                transfer_id: transfer_id.clone(),
            }),
            true,
        )
        .await
        .expect("send pull req");
    assert!(
        matches!(
            reply,
            Some(ControlFrame::FilePullResponse(
                FilePullResponse::Accepted { .. }
            ))
        ),
        "sibling B pull must be Accepted while Send record is Transferring to A, got {reply:?}"
    );
    let b_local_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id: tid,
            local_path,
            ..
        } if tid == transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(
        blake3_hash(&std::fs::read(&b_local_path).unwrap()),
        expected_hash
    );

    // C's Transferring Send record must remain untouched (read-only serve), with has_remote_copy flipped to true.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Some(ft)) = phone_c
            .storage()
            .get_file_transfer(transfer_id.clone())
            .await
            && ft.has_remote_copy
        {
            assert_eq!(ft.state, TransferState::Transferring);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "C must mark has_remote_copy = true while keeping Send record Transferring"
        );
        sleep(Duration::from_millis(25)).await;
    }

    pc_a.shutdown().await;
    pc_b.shutdown().await;
    phone_c.shutdown().await;
}

#[tokio::test]
async fn session1_sibling_pulls_sent_dm_file_from_sender_and_eve_rejected() {
    use lm_proto::{CAP_ON_DEMAND_FILE_PULL, FilePullRequest, FilePullResponse};

    let (dirs, pc_a, pc_b, phone_c, bob_opt) = start_three_device_cluster("s1-dm-pull", true).await;
    let bob = bob_opt.expect("bob colleague node");

    // Start a separate cross-account node Eve on the same simulated LAN segment.
    let eve_dir = TempDir::new("s1-dm-pull-eve");
    let eve_port = reserve_free_udp_ports(1)[0];
    let eve_sub = SimulatedSubnet::with_port(
        "step3lan",
        Ipv4Addr::new(192, 168, 92, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        eve_port,
    )
    .with_targets(vec![pc_a.discovery_addr()]);
    let eve_cfg = fast_loopback_config(
        eve_dir.path(),
        "Eve",
        "Eve-PC",
        DeviceType::Desktop,
        eve_sub,
    );
    let eve = LimesCore::start(eve_cfg).await.expect("start eve");
    eve.add_manual_peer(pc_a.quic_addr())
        .await
        .expect("eve connects directly to pc_a");
    assert!(
        wait_until(Duration::from_secs(6), || {
            !eve.online_devices_for_user(pc_a.user_id()).is_empty()
        })
        .await,
        "eve should see pc_a online"
    );

    let payload = b"alice-sent-to-bob-shared-with-siblings".repeat(64);
    let expected_hash = blake3_hash(&payload);
    let src_file = dirs[0].path().join("dm_to_bob.pdf");
    std::fs::write(&src_file, &payload).expect("write source");

    let mut a_ev = pc_a.subscribe();
    let mut b_ev = pc_b.subscribe();
    let mut c_ev = phone_c.subscribe();
    let mut bob_ev = bob.subscribe();

    let queued = pc_a
        .enqueue_file_send(bob.user_id(), src_file)
        .await
        .expect("pc_a send file to bob");

    // Wait for both Bob (recipient) and PC A (sender) to finish sending.
    let bob_path = wait_event(&mut bob_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == queued.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(
        blake3_hash(&std::fs::read(&bob_path).unwrap()),
        expected_hash
    );
    let _ = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted { transfer_id, .. }
            if transfer_id == queued.transfer_id =>
        {
            Some(())
        }
        _ => None,
    })
    .await;

    // Wait for both sibling devices (PC B & Phone C) to receive PendingManual metadata cards.
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let b_has = pc_b
            .storage()
            .get_file_transfer(queued.transfer_id.clone())
            .await
            .ok()
            .flatten()
            .is_some_and(|r| r.state == TransferState::PendingManual);
        let c_has = phone_c
            .storage()
            .get_file_transfer(queued.transfer_id.clone())
            .await
            .ok()
            .flatten()
            .is_some_and(|r| r.state == TransferState::PendingManual);
        if b_has && c_has {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "siblings must receive PendingManual cards (b={b_has}, c={c_has})"
        );
        sleep(Duration::from_millis(25)).await;
    }

    // 1. Cross-account Eve must be rejected when requesting pc_a's dm:<bob> file.
    let eve_reply = eve
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            pc_a.device_id(),
            CAP_ON_DEMAND_FILE_PULL,
            ControlFrame::FilePullRequest(FilePullRequest {
                transfer_id: queued.transfer_id.clone(),
            }),
            true,
        )
        .await
        .expect("eve send pull request");
    assert!(
        matches!(
            eve_reply,
            Some(ControlFrame::FilePullResponse(FilePullResponse::Rejected { ref reason, .. }))
                if reason == "无权拉取该文件"
        ),
        "Eve must be rejected from pulling dm:<bob>, got {eve_reply:?}"
    );

    // 2. Sibling Phone C requests on-demand download while sibling PC B is still PendingManual:
    //    must prioritize original sender PC A and succeed.
    phone_c
        .request_incoming_file(queued.transfer_id.clone(), None)
        .await
        .expect("phone_c on-demand pull must prioritize pc_a and succeed");
    let c_path = wait_event(&mut c_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == queued.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(blake3_hash(&std::fs::read(&c_path).unwrap()), expected_hash);

    // 3. Direct FilePullRequest from sibling PC B to PC A must be Accepted and deliver the file.
    let b_reply = pc_b
        .net()
        .unwrap()
        .send_control_frame_to_peer_if_capable(
            pc_a.device_id(),
            CAP_ON_DEMAND_FILE_PULL,
            ControlFrame::FilePullRequest(FilePullRequest {
                transfer_id: queued.transfer_id.clone(),
            }),
            true,
        )
        .await
        .expect("pc_b send pull request");
    assert!(
        matches!(
            b_reply,
            Some(ControlFrame::FilePullResponse(
                FilePullResponse::Accepted { .. }
            ))
        ),
        "same-account sibling pc_b must be Accepted by pc_a, got {b_reply:?}"
    );
    let b_path = wait_event(&mut b_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            local_path,
            ..
        } if transfer_id == queued.transfer_id => Some(local_path),
        _ => None,
    })
    .await;
    assert_eq!(blake3_hash(&std::fs::read(&b_path).unwrap()), expected_hash);

    eve.shutdown().await;
    bob.shutdown().await;
    pc_a.shutdown().await;
    pc_b.shutdown().await;
    phone_c.shutdown().await;
}

#[tokio::test]
async fn session1_receive_colleague_image_unhides_conv_increments_unread_and_sends_read_receipt() {
    use lm_core::dm_conv_id;
    use lm_storage::{ConversationRecord, ConversationType, MessageStatus, TransferDirection};

    let (dirs, pc_a, pc_b, phone_c, bob_opt) =
        start_three_device_cluster("s1-img-read", true).await;
    let bob = bob_opt.expect("bob colleague node");
    let bob_uid = bob.user_id();
    let bob_conv_on_a = dm_conv_id(&bob_uid);

    // Pre-create a hidden conversation on PC A simulating a user who hid Bob's chat earlier.
    pc_a.storage()
        .upsert_conversation(ConversationRecord {
            conv_id: bob_conv_on_a.clone(),
            conv_type: ConversationType::Dm,
            title: "Bob".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1_000,
            is_hidden: true,
        })
        .await
        .expect("seed hidden dm conv on pc_a");

    let img_bytes = b"\x89PNG\r\n\x1a\nfake-png-content-for-read-receipt";
    let img_path = dirs[3].path().join("snapshot.png");
    std::fs::write(&img_path, img_bytes).expect("write image file");

    let mut a_ev = pc_a.subscribe();
    let mut bob_ev = bob.subscribe();

    let queued = bob
        .enqueue_file_send_to_device(
            pc_a.device_id(),
            img_path,
            Some(dm_conv_id(&pc_a.user_id())),
        )
        .await
        .expect("bob send image to pc_a");

    let (ev_conv_id, ev_msg_id) = wait_event(&mut a_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::FileTransferCompleted {
            transfer_id,
            conv_id,
            msg_id,
            direction: TransferDirection::Recv,
            ..
        } if transfer_id == queued.transfer_id => Some((conv_id, msg_id)),
        _ => None,
    })
    .await;
    assert_eq!(ev_conv_id.as_deref(), Some(bob_conv_on_a.as_str()));
    assert_eq!(ev_msg_id.as_deref(), Some(queued.msg_id.as_str()));

    let conv_after_recv = pc_a
        .storage()
        .get_conversation(bob_conv_on_a.clone())
        .await
        .expect("get conv on pc_a")
        .expect("conv exists on pc_a");
    assert_eq!(
        conv_after_recv.unread_count, 1,
        "receiving colleague image over Stream 0x02 must increment unread_count to 1"
    );
    assert!(
        !conv_after_recv.is_hidden,
        "receiving colleague image over Stream 0x02 must unhide hidden conversation"
    );

    pc_a.mark_messages_read(bob_conv_on_a.clone(), vec![queued.msg_id.clone()])
        .await
        .expect("mark image read on pc_a");
    let conv_after_read = pc_a
        .storage()
        .get_conversation(bob_conv_on_a)
        .await
        .expect("get conv after read")
        .expect("conv exists");
    assert_eq!(conv_after_read.unread_count, 0);

    let got_receipt = wait_event(&mut bob_ev, Duration::from_secs(8), |ev| match ev {
        CoreEvent::ReadReceiptReceived { msg_ids, .. }
            if msg_ids.iter().any(|id| id == &queued.msg_id) =>
        {
            Some(())
        }
        _ => None,
    })
    .await;
    assert_eq!(got_receipt, ());

    let bob_msg = bob
        .storage()
        .get_message(queued.msg_id)
        .await
        .expect("get bob msg")
        .expect("bob msg exists");
    assert_eq!(
        bob_msg.status,
        MessageStatus::Read,
        "sender's image message status must upgrade to MessageStatus::Read"
    );

    bob.shutdown().await;
    pc_a.shutdown().await;
    pc_b.shutdown().await;
    phone_c.shutdown().await;
}

trait TestOwnDeviceCountExt {
    fn own_other_online_devices_count(&self) -> usize;
}

impl TestOwnDeviceCountExt for LimesCore {
    fn own_other_online_devices_count(&self) -> usize {
        self.online_devices_for_user(self.user_id()).len()
    }
}

// ===========================================================================
// Test: Group @Mentions Persistence, Offline SyncScope::Group Catch-up & Card Coexistence
// ===========================================================================

#[tokio::test]
async fn group_mentions_persist_sync_and_coexist_with_cards() {
    let dir_a = TempDir::new("mention-alice");
    let dir_b = TempDir::new("mention-bob");
    let dir_c = TempDir::new("mention-charlie");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(3);
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|&p| SocketAddr::new(IpAddr::V4(bind_ip), p))
        .collect();

    let make_node = |idx: usize, dir: &Path, name: &str| {
        let targets: Vec<SocketAddr> = addrs
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != idx)
            .map(|(_, &a)| a)
            .collect();
        let sub = SimulatedSubnet::with_port(
            "lan",
            Ipv4Addr::new(192, 168, 44, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[idx],
        )
        .with_targets(targets);
        let mut cfg =
            fast_loopback_config(dir, name, &format!("{name}-PC"), DeviceType::Desktop, sub);
        cfg.peer_offline_timeout = Duration::from_millis(700);
        cfg.gossip_peer_timeout = Duration::from_millis(800);
        cfg
    };

    let alice = LimesCore::start(make_node(0, dir_a.path(), "Alice"))
        .await
        .expect("start alice");
    let bob = LimesCore::start(make_node(1, dir_b.path(), "Bob"))
        .await
        .expect("start bob");
    let charlie = LimesCore::start(make_node(2, dir_c.path(), "Charlie"))
        .await
        .expect("start charlie");

    let alice_uid = alice.user_id();
    let bob_uid = bob.user_id();
    let charlie_uid = charlie.user_id();

    wait_for_user_online(&alice, bob_uid, Duration::from_secs(5)).await;
    wait_for_user_online(&alice, charlie_uid, Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice_uid, Duration::from_secs(5)).await;
    wait_for_user_online(&charlie, alice_uid, Duration::from_secs(5)).await;

    let mut bob_ev = bob.subscribe();
    let mut charlie_ev = charlie.subscribe();
    let group = alice
        .create_group("结构会审群".into(), vec![bob_uid, charlie_uid])
        .await
        .expect("create group");
    let gid = group.group_id.clone();
    let gconv = group_conv_id(&gid);

    wait_event(&mut bob_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::GroupUpdated { group, .. } if group.group_id == gid => Some(()),
        _ => None,
    })
    .await;
    wait_event(&mut charlie_ev, Duration::from_secs(3), |ev| match ev {
        CoreEvent::GroupUpdated { group, .. } if group.group_id == gid => Some(()),
        _ => None,
    })
    .await;

    // Charlie goes offline before Alice sends mention message + cards.
    charlie.shutdown().await;
    let charlie_offline = wait_until(Duration::from_secs(4), || {
        alice.online_devices_for_user(charlie_uid).is_empty()
    })
    .await;
    assert!(charlie_offline);

    // Send group message with duplicate mentions, self UID, zero UID, and mention_all = true.
    let m_mention = alice
        .send_group_message(
            gid.clone(),
            "@所有人 @Bob @Charlie 请今天下班前确认图纸".into(),
            None,
            vec![alice_uid, [0u8; 32], bob_uid, bob_uid, charlie_uid],
            true,
        )
        .await
        .expect("send mention group msg");

    // Also send Poll, AckNotice, and Sticker in the same group to confirm zero interference.
    let m_poll = alice
        .send_poll_card(
            gconv.clone(),
            lm_core::PollMode::Single,
            "评审时间".into(),
            "请选择合适时间".into(),
            vec!["14:00".into(), "16:00".into()],
            None,
        )
        .await
        .expect("send poll card");
    let m_ack = alice
        .send_ack_notice(
            gconv.clone(),
            "图纸冻结通知".into(),
            "请确认已收到终版图纸".into(),
            None,
        )
        .await
        .expect("send ack notice");
    let sticker_png: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let (sticker_cas, _) = alice
        .storage()
        .put_cas_object(sticker_png, "image/png".to_string(), true, 1000)
        .await
        .expect("put sticker cas");
    let m_sticker = alice
        .send_sticker_message(
            gconv.clone(),
            sticker_cas.hash.clone(),
            "收到".into(),
            "image/png".into(),
            1,
            1,
            None,
        )
        .await
        .expect("send sticker msg");

    // Verify Alice (sender) persisted sanitized mentions into extra_json.
    let alice_rec = alice
        .storage()
        .get_message(m_mention.msg_id.clone())
        .await
        .unwrap()
        .expect("alice mention msg");
    let alice_mentions = alice_rec
        .extra_json
        .as_deref()
        .and_then(lm_core::MentionsExtra::parse)
        .expect("alice mentions parsed");
    assert!(alice_mentions.all);
    assert_eq!(
        alice_mentions.user_ids,
        vec![id_to_hex(&bob_uid), id_to_hex(&charlie_uid)]
    );

    // Wait for Bob (online receiver) to persist all 4 messages.
    for expected_id in [
        &m_mention.msg_id,
        &m_poll.msg_id,
        &m_ack.msg_id,
        &m_sticker.msg_id,
    ] {
        let mut received = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if bob
                .storage()
                .get_message(expected_id.clone())
                .await
                .unwrap()
                .is_some()
            {
                received = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        assert!(received, "bob timed out receiving message {expected_id}");
    }

    let bob_rec = bob
        .storage()
        .get_message(m_mention.msg_id.clone())
        .await
        .unwrap()
        .expect("bob mention msg");
    let bob_mentions = bob_rec
        .extra_json
        .as_deref()
        .and_then(lm_core::MentionsExtra::parse)
        .expect("bob mentions parsed");
    assert!(bob_mentions.all);
    assert_eq!(
        bob_mentions.user_ids,
        vec![id_to_hex(&bob_uid), id_to_hex(&charlie_uid)]
    );
    assert_eq!(
        lm_core::MentionsExtra::mention_kind_for(
            bob_rec.extra_json.as_deref(),
            &id_to_hex(&bob_uid),
            &bob_rec.sender_uid
        ),
        Some("me")
    );

    // Charlie restarts and catches up missed messages via SyncScope::Group.
    let charlie_reborn = LimesCore::start(make_node(2, dir_c.path(), "Charlie"))
        .await
        .expect("restart charlie");
    wait_for_user_online(&charlie_reborn, alice_uid, Duration::from_secs(5)).await;

    // Background auto-sync may race with this explicit sync call, so ignore the returned delta
    // and assert all 4 missed records are persisted intact in Charlie's SQLite.
    let _ = charlie_reborn
        .sync_group(gid.clone())
        .await
        .expect("sync_group for charlie");
    for expected_id in [
        &m_mention.msg_id,
        &m_poll.msg_id,
        &m_ack.msg_id,
        &m_sticker.msg_id,
    ] {
        let mut present = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if charlie_reborn
                .storage()
                .get_message(expected_id.clone())
                .await
                .unwrap()
                .is_some()
            {
                present = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        assert!(present, "charlie missing synced message {expected_id}");
    }

    // Mentions & mention_all MUST survive SyncScope::Group round-trip.
    let charlie_mention_rec = charlie_reborn
        .storage()
        .get_message(m_mention.msg_id.clone())
        .await
        .unwrap()
        .expect("charlie synced mention msg");
    let charlie_mentions = charlie_mention_rec
        .extra_json
        .as_deref()
        .and_then(lm_core::MentionsExtra::parse)
        .expect("charlie mentions preserved after SyncScope::Group");
    assert!(charlie_mentions.all);
    assert_eq!(
        charlie_mentions.user_ids,
        vec![id_to_hex(&bob_uid), id_to_hex(&charlie_uid)]
    );

    // Sibling poll / ack / sticker cards MUST still parse cleanly on Charlie.
    let charlie_poll = charlie_reborn
        .storage()
        .get_message(m_poll.msg_id.clone())
        .await
        .unwrap()
        .expect("charlie poll");
    assert!(
        charlie_poll
            .extra_json
            .as_deref()
            .and_then(lm_core::PollCardExtra::parse)
            .is_some()
    );

    let charlie_ack = charlie_reborn
        .storage()
        .get_message(m_ack.msg_id.clone())
        .await
        .unwrap()
        .expect("charlie ack");
    assert!(
        charlie_ack
            .extra_json
            .as_deref()
            .and_then(lm_core::AckNoticeExtra::parse)
            .is_some()
    );

    let charlie_sticker = charlie_reborn
        .storage()
        .get_message(m_sticker.msg_id.clone())
        .await
        .unwrap()
        .expect("charlie sticker");
    assert!(
        charlie_sticker
            .extra_json
            .as_deref()
            .and_then(lm_core::StickerExtra::parse)
            .is_some()
    );

    alice.shutdown().await;
    bob.shutdown().await;
    charlie_reborn.shutdown().await;
}

// ===========================================================================
// Session 4: Single-Bubble Group File / Image / Folder Fan-Out & Healing
// ===========================================================================

#[tokio::test]
async fn group_single_bubble_file_fanout_and_read_receipts() {
    let dir_alice = TempDir::new("grp-file-alice");
    let dir_bob = TempDir::new("grp-file-bob");
    let dir_charlie = TempDir::new("grp-file-charlie");
    let dir_src = TempDir::new("grp-file-src");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_alice.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_bob.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_charlie.path(),
            "Charlie",
            "Charlie-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let charlie = nodes.pop().unwrap();
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&alice, charlie.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&charlie, alice.user_id(), Duration::from_secs(5)).await;

    let group = alice
        .create_group("图纸评审组".into(), vec![bob.user_id(), charlie.user_id()])
        .await
        .expect("create group");
    let gid = group.group_id.clone();
    let gconv = group_conv_id(&gid);
    let alice_dm_conv = dm_conv_id(&alice.user_id());
    let alice_did_hex = id_to_hex(&alice.device_id());

    let synced_meta = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if bob
                .storage()
                .get_group(gid.clone())
                .await
                .unwrap()
                .is_some()
                && charlie
                    .storage()
                    .get_group(gid.clone())
                    .await
                    .unwrap()
                    .is_some()
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(synced_meta, "bob and charlie should receive GroupMetaSync");

    let img_path = dir_src.path().join("现场总图_v1.png");
    let payload: Vec<u8> = (0..(180 * 1024))
        .map(|i| ((i * 31 + 17) % 251) as u8)
        .collect();
    std::fs::write(&img_path, &payload).expect("write image payload");
    let expected_hash = id_to_hex(&blake3_hash(&payload));

    let info = alice
        .enqueue_group_file_send(gid.clone(), img_path)
        .await
        .expect("enqueue_group_file_send");

    // Alice MUST have strictly 1 message and 1 canonical Send FileTransferRecord.
    let alice_msgs = alice
        .storage()
        .list_messages(gconv.clone(), None, 20)
        .await
        .expect("alice group messages");
    assert_eq!(alice_msgs.len(), 1, "alice must see only 1 group bubble");
    assert_eq!(alice_msgs[0].msg_id, info.msg_id);
    assert_eq!(alice_msgs[0].msg_type, lm_storage::MessageType::Image);
    let alice_extra = alice_msgs[0]
        .extra_json
        .as_deref()
        .and_then(lm_core::GroupFileExtra::parse)
        .expect("alice message must carry limes_group_file metadata");
    assert_eq!(alice_extra.transfer_id, info.transfer_id);
    assert_eq!(
        alice_extra.blake3_hash.as_deref(),
        Some(expected_hash.as_str())
    );

    let alice_fts = alice
        .storage()
        .list_file_transfers_for_message(info.msg_id.clone())
        .await
        .expect("alice transfers");
    assert_eq!(alice_fts.len(), 1, "alice must have 1 canonical transfer");
    assert_eq!(alice_fts[0].transfer_id, info.transfer_id);
    assert_eq!(alice_fts[0].peer_did, alice_did_hex);
    assert_eq!(alice_fts[0].direction, lm_storage::TransferDirection::Send);

    // Wait for Alice's fan-out to finish and both Bob & Charlie to receive complete files.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut all_done = false;
    while Instant::now() < deadline {
        let a = alice
            .storage()
            .get_file_transfer(info.transfer_id.clone())
            .await
            .unwrap();
        let b = bob
            .storage()
            .get_file_transfer(info.transfer_id.clone())
            .await
            .unwrap();
        let c = charlie
            .storage()
            .get_file_transfer(info.transfer_id.clone())
            .await
            .unwrap();
        if a.as_ref().is_some_and(|r| r.state == TransferState::Done)
            && b.as_ref().is_some_and(|r| r.state == TransferState::Done)
            && c.as_ref().is_some_and(|r| r.state == TransferState::Done)
        {
            all_done = true;
            break;
        }
        sleep(Duration::from_millis(40)).await;
    }
    assert!(
        all_done,
        "alice, bob, and charlie transfers must reach Done"
    );

    let alice_ft_done = alice
        .storage()
        .get_file_transfer(info.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(alice_ft_done.has_remote_copy);
    let alice_msg_done = alice
        .storage()
        .get_message(info.msg_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alice_msg_done.status, MessageStatus::Delivered);

    for (label, peer) in [("bob", &bob), ("charlie", &charlie)] {
        let grp_msgs = peer
            .storage()
            .list_messages(gconv.clone(), None, 20)
            .await
            .unwrap();
        assert_eq!(grp_msgs.len(), 1, "{label} must see 1 msg in grp:<gid>");
        assert_eq!(grp_msgs[0].msg_id, info.msg_id, "{label} shares msg_id");
        assert_eq!(grp_msgs[0].msg_type, lm_storage::MessageType::Image);

        let dm_msgs = peer
            .storage()
            .list_messages(alice_dm_conv.clone(), None, 20)
            .await
            .unwrap();
        assert!(dm_msgs.is_empty(), "{label} must NOT receive file in dm:");
        assert!(
            peer.storage()
                .get_conversation(format!("dm:{alice_did_hex}"))
                .await
                .unwrap()
                .is_none(),
            "{label} must NOT have placeholder dm:<alice_did> conversation"
        );

        let ft = peer
            .storage()
            .get_file_transfer(info.transfer_id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ft.msg_id, info.msg_id);
        let recv_bytes = std::fs::read(&ft.local_path).expect("read received group image");
        assert_eq!(recv_bytes, payload, "{label} received bytes must match");
    }

    // Bob marks the group image read -> Alice sees read_count = 1, unread_count = 1.
    bob.mark_messages_read(gconv.clone(), vec![info.msg_id.clone()])
        .await
        .expect("bob mark read");
    let read_ok = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            let st = alice
                .get_group_message_read_status(gid.clone(), info.msg_id.clone())
                .await
                .unwrap();
            if st.read_count == 1 && st.unread_count == 1 {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(
        read_ok,
        "alice must see read_count=1, unread_count=1 after bob reads group image"
    );
    let final_status = alice
        .get_group_message_read_status(gid, info.msg_id)
        .await
        .unwrap();
    assert_eq!(
        final_status.read_members[0].user_id,
        id_to_hex(&bob.user_id())
    );
    assert_eq!(
        final_status.unread_members[0],
        id_to_hex(&charlie.user_id())
    );

    alice.shutdown().await;
    bob.shutdown().await;
    charlie.shutdown().await;
}

#[tokio::test]
async fn group_file_out_of_order_offer_heals_into_group_without_dm_residue() {
    let dir_alice = TempDir::new("grp-race-alice");
    let dir_bob = TempDir::new("grp-race-bob");
    let dir_src = TempDir::new("grp-race-src");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_alice.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_bob.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(5)).await;

    let group = alice
        .create_group("乱序修复群".into(), vec![bob.user_id()])
        .await
        .expect("create group");
    let gid = group.group_id.clone();
    let gconv = group_conv_id(&gid);
    let alice_uid = alice.user_id();
    let alice_did = alice.device_id();
    let alice_dm_conv = dm_conv_id(&alice_uid);
    let alice_did_hex = id_to_hex(&alice_did);

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if bob
            .storage()
            .get_group(gid.clone())
            .await
            .unwrap()
            .is_some()
        {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }
    assert!(
        bob.storage()
            .get_group(gid.clone())
            .await
            .unwrap()
            .is_some()
    );

    // Pre-existing real DM text message that Bob already read (unread = 0).
    let prior_dm = alice
        .send_direct_message(bob.user_id(), "早安，这是一条普通私聊".into(), None)
        .await
        .expect("send prior dm");
    let dm_arrived = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if bob
                .storage()
                .get_message(prior_dm.msg_id.clone())
                .await
                .unwrap()
                .is_some()
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(dm_arrived);
    bob.mark_messages_read(alice_dm_conv.clone(), vec![prior_dm.msg_id.clone()])
        .await
        .expect("bob reads prior dm");

    // Step 1: Stream 0x02 FileOffer arrives BEFORE Stream 0x01 ChatMessage(group_id)!
    let file_path = dir_src.path().join("竞态测试图纸.pdf");
    let payload = b"out-of-order group file payload".repeat(256);
    std::fs::write(&file_path, &payload).expect("write pdf");
    let hash_hex = id_to_hex(&blake3_hash(&payload));
    let race_msg_id = ulid::Ulid::new().to_string();
    let race_tid = ulid::Ulid::new().to_string();

    let send_req = lm_net::SendFileRequest {
        source_path: file_path.clone(),
        transfer_id: race_tid.clone(),
        msg_id: race_msg_id.clone(),
        file_id: race_tid.clone(),
        file_name: "竞态测试图纸.pdf".to_string(),
        rel_path: String::new(),
        chunk_size: 64 * 1024,
        is_cas_media: false,
        mime_type: "application/pdf".to_string(),
    };
    alice
        .net()
        .expect("alice net")
        .send_file_to_peer(bob.device_id(), send_req, |_| {})
        .await
        .expect("send early Stream 0x02 offer");

    // Wait for Bob's NetEvent::FileReceived to mis-heal placeholder into dm:<alice_uid>.
    let misclassified = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if let Some(m) = bob
                .storage()
                .get_message(race_msg_id.clone())
                .await
                .unwrap()
                && m.conv_id == alice_dm_conv
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(
        misclassified,
        "early FileOffer should initially land in dm:<alice_uid>"
    );

    // Step 2: Delayed Stream 0x01 ChatMessage(group_id) arrives carrying GroupFileExtra.
    let extra = lm_core::GroupFileExtra {
        transfer_id: race_tid.clone(),
        file_name: "竞态测试图纸.pdf".to_string(),
        rel_path: String::new(),
        total_size: payload.len() as u64,
        chunk_size: 64 * 1024,
        blake3_hash: Some(hash_hex.clone()),
        entries: Vec::new(),
    };
    let wire_content = serde_json::json!({
        "limes_kind": "group_file",
        "content": "竞态测试图纸.pdf",
        "limes_group_file": extra,
    })
    .to_string();
    let wire_msg = lm_proto::ChatMessage {
        msg_id: race_msg_id.clone(),
        conv_id: gconv.clone(),
        group_id: Some(gid.clone()),
        sender_uid: alice_uid,
        sender_did: alice_did,
        msg_type: lm_proto::MessageKind::File,
        content: wire_content,
        reply_to_id: None,
        mentions: Vec::new(),
        mention_all: false,
        is_auto_reply: false,
        created_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
    };
    alice
        .net()
        .expect("alice net")
        .send_chat_to_peer(bob.device_id(), wire_msg)
        .await
        .expect("send delayed group ChatMessage");

    // Verify message & file are healed into grp:<gid>, prior DM stays intact with unread = 0!
    let healed = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if let Some(m) = bob
                .storage()
                .get_message(race_msg_id.clone())
                .await
                .unwrap()
                && m.conv_id == gconv
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(
        healed,
        "delayed group ChatMessage must heal file into grp:<gid>"
    );

    let bob_msg = bob
        .storage()
        .get_message(race_msg_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bob_msg.conv_id, gconv);
    assert_eq!(bob_msg.content, "竞态测试图纸.pdf");
    assert!(
        bob_msg
            .extra_json
            .as_deref()
            .and_then(lm_core::GroupFileExtra::parse)
            .is_some()
    );

    let dm_msgs = bob
        .storage()
        .list_messages(alice_dm_conv.clone(), None, 20)
        .await
        .unwrap();
    assert_eq!(dm_msgs.len(), 1, "only prior text DM should remain in dm:");
    assert_eq!(dm_msgs[0].msg_id, prior_dm.msg_id);
    let dm_conv = bob
        .storage()
        .get_conversation(alice_dm_conv)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        dm_conv.last_msg_id.as_deref(),
        Some(prior_dm.msg_id.as_str())
    );
    assert_eq!(dm_conv.unread_count, 0, "DM unread must be restored to 0");

    let grp_conv = bob
        .storage()
        .get_conversation(gconv.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grp_conv.last_msg_id.as_deref(), Some(race_msg_id.as_str()));
    assert_eq!(grp_conv.unread_count, 1, "group unread must be 1");

    let bob_ft = bob
        .storage()
        .get_file_transfer(race_tid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bob_ft.state, TransferState::Done);
    assert_eq!(std::fs::read(&bob_ft.local_path).unwrap(), payload);

    assert!(
        bob.storage()
            .get_conversation(format!("dm:{alice_did_hex}"))
            .await
            .unwrap()
            .is_none()
    );

    // FTS5 search must resolve the healed message under grp:<gid>.
    let hits = bob
        .storage()
        .search_messages("竞态测试图纸".to_string(), Some(gconv.clone()), 20, 0)
        .await
        .expect("fts search in group");
    assert!(hits.iter().any(|h| h.message.msg_id == race_msg_id));

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn group_file_offline_member_syncs_and_pulls_on_demand() {
    let dir_alice = TempDir::new("grp-pull-alice");
    let dir_dave = TempDir::new("grp-pull-dave");
    let dir_src = TempDir::new("grp-pull-src");

    let bind_ip = test_bind_ip();
    let ports = reserve_free_udp_ports(2);
    let alice_udp = SocketAddr::new(IpAddr::V4(bind_ip), ports[0]);
    let dave_udp = SocketAddr::new(IpAddr::V4(bind_ip), ports[1]);

    let make_alice_cfg = || {
        let sub = SimulatedSubnet::with_port(
            "lan1",
            Ipv4Addr::new(192, 168, 20, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[0],
        )
        .with_targets(vec![dave_udp]);
        fast_loopback_config(
            dir_alice.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            sub,
        )
    };
    let make_dave_cfg = || {
        let sub = SimulatedSubnet::with_port(
            "lan1",
            Ipv4Addr::new(192, 168, 20, 0),
            Ipv4Addr::new(255, 255, 255, 0),
            ports[1],
        )
        .with_targets(vec![alice_udp]);
        fast_loopback_config(dir_dave.path(), "Dave", "Dave-PC", DeviceType::Desktop, sub)
    };

    let alice = LimesCore::start(make_alice_cfg())
        .await
        .expect("start alice");
    let dave = LimesCore::start(make_dave_cfg()).await.expect("start dave");

    wait_for_user_online(&alice, dave.user_id(), Duration::from_secs(5)).await;
    wait_for_user_online(&dave, alice.user_id(), Duration::from_secs(5)).await;

    let group = alice
        .create_group("离线同步群".into(), vec![dave.user_id()])
        .await
        .expect("create group");
    let gid = group.group_id.clone();
    let gconv = group_conv_id(&gid);
    let alice_did_hex = id_to_hex(&alice.device_id());
    let dave_uid = dave.user_id();

    let dave_has_group = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if dave
                .storage()
                .get_group(gid.clone())
                .await
                .unwrap()
                .is_some()
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(dave_has_group);

    // Dave goes completely offline BEFORE Alice sends the group file.
    dave.shutdown().await;
    let dave_offline = wait_until(Duration::from_secs(8), || {
        alice.online_devices_for_user(dave_uid).is_empty()
    })
    .await;
    assert!(dave_offline, "alice should observe dave offline");

    let file_path = dir_src.path().join("规范说明书_v2.bin");
    let payload: Vec<u8> = (0..(150 * 1024))
        .map(|i| ((i * 19 + 7) % 253) as u8)
        .collect();
    std::fs::write(&file_path, &payload).expect("write offline payload");
    let expected_hash = id_to_hex(&blake3_hash(&payload));

    // Even with zero other members online, enqueue_group_file_send succeeds and persists 1 card.
    let info = alice
        .enqueue_group_file_send(gid.clone(), file_path)
        .await
        .expect("offline group file send must succeed");

    let alice_ft = alice
        .storage()
        .get_file_transfer(info.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alice_ft.state, TransferState::Done);
    assert_eq!(alice_ft.peer_did, alice_did_hex);
    assert_eq!(
        alice_ft.blake3_hash.as_deref(),
        Some(expected_hash.as_str())
    );

    // Dave comes back online and catches up via SyncScope::Group.
    let dave_reborn = LimesCore::start(make_dave_cfg())
        .await
        .expect("restart dave");
    wait_for_user_online(&dave_reborn, alice.user_id(), Duration::from_secs(6)).await;
    wait_for_user_online(&alice, dave_reborn.user_id(), Duration::from_secs(6)).await;
    let _ = dave_reborn
        .sync_group(gid.clone())
        .await
        .expect("dave sync_group");

    let dave_card_ready = {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            if let Some(ft) = dave_reborn
                .storage()
                .get_file_transfer(info.transfer_id.clone())
                .await
                .unwrap()
                && ft.state == TransferState::PendingManual
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        ok
    };
    assert!(
        dave_card_ready,
        "dave must materialize PendingManual card after SyncScope::Group"
    );

    let dave_msg = dave_reborn
        .storage()
        .get_message(info.msg_id.clone())
        .await
        .unwrap()
        .expect("dave synced group file msg");
    assert_eq!(dave_msg.conv_id, gconv);
    let dave_ft_pending = dave_reborn
        .storage()
        .get_file_transfer(info.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(dave_ft_pending.peer_did, alice_did_hex);
    assert_eq!(
        dave_ft_pending.blake3_hash.as_deref(),
        Some(expected_hash.as_str())
    );

    // Dave pulls the complete file on demand from Alice via FilePullRequest.
    dave_reborn
        .request_incoming_file(info.transfer_id.clone(), None)
        .await
        .expect("dave request_incoming_file");

    let pulled = {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut ok = false;
        while Instant::now() < deadline {
            if let Some(ft) = dave_reborn
                .storage()
                .get_file_transfer(info.transfer_id.clone())
                .await
                .unwrap()
                && ft.state == TransferState::Done
            {
                ok = true;
                break;
            }
            sleep(Duration::from_millis(40)).await;
        }
        ok
    };
    assert!(pulled, "dave on-demand pull must complete");

    let dave_ft_done = dave_reborn
        .storage()
        .get_file_transfer(info.transfer_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(&dave_ft_done.local_path).unwrap(), payload);
    assert!(
        dave_reborn
            .storage()
            .list_messages(dm_conv_id(&alice.user_id()), None, 10)
            .await
            .unwrap()
            .is_empty(),
        "dave must have zero dm: residue"
    );

    // Alice's canonical Send/Done record stays intact after serving Dave read-only.
    let alice_ft_after = alice
        .storage()
        .get_file_transfer(info.transfer_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alice_ft_after.state, TransferState::Done);
    assert_eq!(
        alice_ft_after.direction,
        lm_storage::TransferDirection::Send
    );

    alice.shutdown().await;
    dave_reborn.shutdown().await;
}

// ===========================================================================
// Session 11: Single-Chat Burn-After-Reading E2E + Restart Reaper
// ===========================================================================

#[tokio::test]
async fn session11_dm_burn_text_and_image_end_to_end_and_restart_reap() {
    let dir_a = TempDir::new("s11-burn-alice");
    let dir_b = TempDir::new("s11-burn-bob");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(10)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(10)).await;

    // 1. Validation: reject self (file helper) and out-of-range TTLs.
    assert!(
        alice
            .send_burn_text_to_user(alice.user_id(), "self secret".to_string(), 10, None)
            .await
            .is_err()
    );
    assert!(
        alice
            .send_burn_text_to_user(bob.user_id(), "bad ttl".to_string(), 2, None)
            .await
            .is_err()
    );
    assert!(
        alice
            .send_burn_text_to_user(bob.user_id(), "bad ttl".to_string(), 3601, None)
            .await
            .is_err()
    );

    let mut alice_rx = alice.subscribe();
    let mut bob_rx = bob.subscribe();

    // Minimal valid 1x1 PNG bytes.
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let src_png = dir_a.path().join("original_source_keep.png");
    std::fs::write(&src_png, TINY_PNG).expect("write source png");

    // 2. Alice sends burn text (ttl=5s) and burn image (ttl=5s) to Bob.
    let text_rep = alice
        .send_burn_text_to_user(bob.user_id(), "机密会议口令BURNXYZ".to_string(), 5, None)
        .await
        .expect("send burn text");
    let img_rep = alice
        .send_burn_image_to_user(bob.user_id(), src_png.clone(), 5, None)
        .await
        .expect("send burn image");

    // Wait for Bob to persist both messages.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        let got_t = bob
            .storage()
            .get_message(text_rep.msg_id.clone())
            .await
            .unwrap()
            .is_some();
        let got_i = bob
            .storage()
            .get_message(img_rep.msg_id.clone())
            .await
            .unwrap()
            .is_some();
        if got_t && got_i {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "bob did not receive both burn messages"
        );
        sleep(Duration::from_millis(40)).await;
    }

    // 3. Before reveal: preview is masked, FTS5 has zero entries, burn_media holds image (not CAS).
    let bob_text_msg = bob
        .storage()
        .get_message(text_rep.msg_id.clone())
        .await
        .unwrap()
        .unwrap();
    let bob_img_msg = bob
        .storage()
        .get_message(img_rep.msg_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        lm_core::burn_preview_text(&bob_text_msg),
        Some("[阅后即焚消息]")
    );
    assert_eq!(
        lm_core::burn_preview_text(&bob_img_msg),
        Some("[阅后即焚图片]")
    );
    assert!(
        alice
            .storage()
            .search_messages("BURNXYZ".to_string(), None, 10, 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        bob.storage()
            .search_messages("BURNXYZ".to_string(), None, 10, 0)
            .await
            .unwrap()
            .is_empty()
    );

    let alice_burn_file = alice.storage().layout().burn_media_dir().join(
        lm_core::BurnExtra::parse(
            alice
                .storage()
                .get_message(img_rep.msg_id.clone())
                .await
                .unwrap()
                .unwrap()
                .extra_json
                .as_deref()
                .unwrap(),
        )
        .unwrap()
        .media_file
        .expect("alice media_file"),
    );
    let bob_burn_file = bob.storage().layout().burn_media_dir().join(
        lm_core::BurnExtra::parse(bob_img_msg.extra_json.as_deref().unwrap())
            .unwrap()
            .media_file
            .expect("bob media_file"),
    );
    assert!(alice_burn_file.is_file());
    assert!(bob_burn_file.is_file());

    // Sender cannot unilaterally start countdown via reveal_burn_message.
    assert!(
        alice
            .reveal_burn_message(text_rep.msg_id.clone())
            .await
            .is_err()
    );

    // 4. Bob reveals BOTH messages -> Alice synchronizes exact same `expires_at_ms`.
    let bob_rev_text_json = bob
        .reveal_burn_message(text_rep.msg_id.clone())
        .await
        .expect("bob reveal text");
    let bob_rev_img_json = bob
        .reveal_burn_message(img_rep.msg_id.clone())
        .await
        .expect("bob reveal img");
    let bob_text_exp = lm_core::BurnExtra::parse(&bob_rev_text_json)
        .unwrap()
        .expires_at_ms
        .expect("bob text expires");
    let bob_img_exp = lm_core::BurnExtra::parse(&bob_rev_img_json)
        .unwrap()
        .expires_at_ms
        .expect("bob img expires");

    let mut alice_synced_text = false;
    let mut alice_synced_img = false;
    let sync_deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while (!alice_synced_text || !alice_synced_img) && tokio::time::Instant::now() < sync_deadline {
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), alice_rx.recv()).await
            && let CoreEvent::BurnStateUpdated {
                msg_id, extra_json, ..
            } = ev
        {
            let exp = lm_core::BurnExtra::parse(&extra_json).and_then(|b| b.expires_at_ms);
            if msg_id == text_rep.msg_id {
                assert_eq!(exp, Some(bob_text_exp));
                alice_synced_text = true;
            } else if msg_id == img_rep.msg_id {
                assert_eq!(exp, Some(bob_img_exp));
                alice_synced_img = true;
            }
        }
    }
    assert!(alice_synced_text, "alice must sync text reveal countdown");
    assert!(alice_synced_img, "alice must sync image reveal countdown");

    // 5. Wait for expiration -> BOTH sides wipe plaintext, erase burn_media files, emit MessageBurned.
    let mut alice_burned = std::collections::HashSet::new();
    let mut bob_burned = std::collections::HashSet::new();
    let burn_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while (alice_burned.len() < 2 || bob_burned.len() < 2)
        && tokio::time::Instant::now() < burn_deadline
    {
        tokio::select! {
            res = tokio::time::timeout(Duration::from_millis(200), alice_rx.recv()) => {
                if let Ok(Ok(CoreEvent::MessageBurned { msg_id, .. })) = res {
                    alice_burned.insert(msg_id);
                }
            }
            res = tokio::time::timeout(Duration::from_millis(200), bob_rx.recv()) => {
                if let Ok(Ok(CoreEvent::MessageBurned { msg_id, .. })) = res {
                    bob_burned.insert(msg_id);
                }
            }
        }
    }
    assert!(alice_burned.contains(&text_rep.msg_id));
    assert!(alice_burned.contains(&img_rep.msg_id));
    assert!(bob_burned.contains(&text_rep.msg_id));
    assert!(bob_burned.contains(&img_rep.msg_id));

    for (label, node) in [("alice", &alice), ("bob", &bob)] {
        let t_after = node
            .storage()
            .get_message(text_rep.msg_id.clone())
            .await
            .unwrap()
            .unwrap();
        let i_after = node
            .storage()
            .get_message(img_rep.msg_id.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(t_after.content, "", "{label} text plaintext must be wiped");
        assert_eq!(
            i_after.content, "",
            "{label} image placeholder must be wiped"
        );
        assert_eq!(
            lm_core::burn_preview_text(&t_after),
            Some("[阅后即焚消息已销毁]")
        );
        assert_eq!(
            lm_core::burn_preview_text(&i_after),
            Some("[阅后即焚消息已销毁]")
        );
    }
    assert!(
        !alice_burn_file.exists(),
        "alice burn_media file must be deleted"
    );
    assert!(
        !bob_burn_file.exists(),
        "bob burn_media file must be deleted"
    );
    assert!(
        src_png.is_file(),
        "sender original source file must remain untouched"
    );

    // 6. Restart reaper test: insert an already-expired unburned message + image file, restart Core.
    let dir_restart = TempDir::new("s11-burn-restart");
    let restart_port = reserve_free_udp_ports(1)[0];
    let restart_sub = SimulatedSubnet::with_port(
        "lan-s11-restart",
        Ipv4Addr::new(192, 168, 97, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        restart_port,
    );
    let r_cfg1 = fast_loopback_config(
        dir_restart.path(),
        "RestartUser",
        "Restart-PC",
        DeviceType::Desktop,
        restart_sub.clone(),
    );
    let r_core1 = LimesCore::start(r_cfg1).await.expect("start r_core1");
    let peer_hex = "cc".repeat(32);
    let dm_conv = format!("dm:{peer_hex}");
    r_core1
        .storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: dm_conv.clone(),
            conv_type: lm_storage::ConversationType::Dm,
            title: "OfflinePeer".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        })
        .await
        .unwrap();
    let stale_file = r_core1
        .storage()
        .layout()
        .burn_media_dir()
        .join("m_stale_burn.png");
    std::fs::write(&stale_file, TINY_PNG).expect("write stale burn png");
    let past_ms = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64)
        - 5_000;
    let stale_extra = lm_core::BurnExtra {
        ttl_secs: 10,
        revealed_at_ms: Some(past_ms - 10_000),
        expires_at_ms: Some(past_ms),
        burned: false,
        media_file: Some("m_stale_burn.png".to_string()),
        media_mime: Some("image/png".to_string()),
        media_size: Some(TINY_PNG.len() as u64),
    }
    .to_extra_json()
    .unwrap();
    r_core1
        .storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: "m_stale_burn".to_string(),
                conv_id: dm_conv,
                sender_uid: peer_hex,
                sender_did: "dd".repeat(32),
                msg_type: lm_storage::MessageType::Image,
                content: "stale secret".to_string(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Delivered,
                created_at: past_ms - 10_000,
                sort_ts: past_ms - 10_000,
                extra_json: Some(stale_extra),
            },
            None,
        )
        .await
        .unwrap();
    r_core1.shutdown().await;

    let r_cfg2 = fast_loopback_config(
        dir_restart.path(),
        "RestartUser",
        "Restart-PC",
        DeviceType::Desktop,
        restart_sub,
    );
    let r_core2 = LimesCore::start(r_cfg2).await.expect("restart r_core2");
    let reaped = r_core2
        .storage()
        .get_message("m_stale_burn".to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reaped.content, "",
        "expired message must be wiped on startup"
    );
    assert!(
        lm_core::BurnExtra::parse(reaped.extra_json.as_deref().unwrap())
            .unwrap()
            .burned,
        "expired message must be marked burned on startup"
    );
    assert!(
        !stale_file.exists(),
        "expired burn_media file must be deleted on startup"
    );

    r_core2.shutdown().await;
    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn session11_core_delete_and_clear_erase_burn_media() {
    let dir = TempDir::new("s11-burn-del-clear");
    let sub_port = reserve_free_udp_ports(1)[0];
    let sub = SimulatedSubnet::with_port(
        "lan-s11-del-clear",
        Ipv4Addr::new(192, 168, 98, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        sub_port,
    );
    let cfg = fast_loopback_config(
        dir.path(),
        "Cleaner",
        "Cleaner-PC",
        DeviceType::Desktop,
        sub,
    );
    let core = LimesCore::start(cfg).await.expect("start cleaner core");
    let burn_dir = core.storage().layout().burn_media_dir();
    let peer_hex = "cc".repeat(32);
    let conv_id = format!("dm:{peer_hex}");
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;

    core.storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: lm_storage::ConversationType::Dm,
            title: "Peer".to_string(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: now_ms,
            is_hidden: false,
        })
        .await
        .unwrap();

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    for msg_id in ["m_del_one", "m_clear_two"] {
        let file_name = format!("{msg_id}.png");
        std::fs::write(burn_dir.join(&file_name), TINY_PNG).expect("write burn png");
        let extra = lm_core::BurnExtra::new_unrevealed_image(
            60,
            file_name,
            "image/png".to_string(),
            TINY_PNG.len() as u64,
        )
        .to_extra_json()
        .unwrap();
        core.storage()
            .insert_message(
                lm_storage::MessageRecord {
                    msg_id: msg_id.to_string(),
                    conv_id: conv_id.clone(),
                    sender_uid: peer_hex.clone(),
                    sender_did: "dd".repeat(32),
                    msg_type: lm_storage::MessageType::Image,
                    content: lm_core::BURN_IMAGE_PLACEHOLDER.to_string(),
                    reply_to_id: None,
                    status: lm_storage::MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: Some(extra),
                },
                None,
            )
            .await
            .unwrap();
    }

    assert!(core.delete_message("m_del_one".to_string()).await.unwrap());
    assert!(
        !burn_dir.join("m_del_one.png").exists(),
        "delete_message must erase burn_media file"
    );
    assert!(burn_dir.join("m_clear_two.png").exists());

    assert_eq!(
        core.clear_conversation_messages(conv_id.clone())
            .await
            .unwrap(),
        1
    );
    assert!(
        !burn_dir.join("m_clear_two.png").exists(),
        "clear_conversation_messages must erase burn_media files"
    );

    // Also verify `delete_conversation` erases remaining burn_media files.
    std::fs::write(burn_dir.join("m_del_conv.png"), TINY_PNG).expect("write del conv png");
    let extra_conv = lm_core::BurnExtra::new_unrevealed_image(
        60,
        "m_del_conv.png".to_string(),
        "image/png".to_string(),
        TINY_PNG.len() as u64,
    )
    .to_extra_json()
    .unwrap();
    core.storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: "m_del_conv".to_string(),
                conv_id: conv_id.clone(),
                sender_uid: peer_hex,
                sender_did: "dd".repeat(32),
                msg_type: lm_storage::MessageType::Image,
                content: lm_core::BURN_IMAGE_PLACEHOLDER.to_string(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Delivered,
                created_at: now_ms + 1,
                sort_ts: now_ms + 1,
                extra_json: Some(extra_conv),
            },
            None,
        )
        .await
        .unwrap();
    assert!(core.delete_conversation(conv_id).await.unwrap());
    assert!(
        !burn_dir.join("m_del_conv.png").exists(),
        "delete_conversation must erase burn_media files"
    );

    core.shutdown().await;
}

#[tokio::test]
async fn session12_burn_capability_gating_blocks_android_and_outbox() {
    let dir_a = TempDir::new("s12-cap-alice");
    let dir_b = TempDir::new("s12-cap-android");
    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "AliceDesktop",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "BobAndroid",
            "Bob-Phone",
            DeviceType::Android,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(10)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(10)).await;

    // Since Session 17, default Android clients advertise CAP_BURN_MESSAGE.
    assert!(lm_proto::has_capability(
        lm_proto::CAP_DEFAULT_ANDROID,
        lm_proto::CAP_BURN_MESSAGE
    ));

    // Simulate a legacy client without CAP_BURN_MESSAGE to verify capability gating still blocks
    // direct sends, burn_media writes, and outbox flushes.
    let bob_net = bob.net().unwrap();
    bob_net.update_local_profile(|p| p.capability_flags &= !lm_proto::CAP_BURN_MESSAGE);
    bob_net.update_discovery_profile(|p| p.capability_flags &= !lm_proto::CAP_BURN_MESSAGE);
    bob.notify_network_change();
    let cap_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let saw_legacy = alice.net().unwrap().peers().iter().any(|p| {
            p.device_id == bob.device_id()
                && !lm_proto::has_capability(p.capability_flags, lm_proto::CAP_BURN_MESSAGE)
        });
        if saw_legacy {
            break;
        }
        assert!(
            Instant::now() < cap_deadline,
            "timed out waiting for Alice to observe Bob without CAP_BURN_MESSAGE"
        );
        sleep(Duration::from_millis(50)).await;
    }

    // 1. Direct send of burn text to online peer without CAP_BURN_MESSAGE must fail immediately
    //    without writing DB, burn_media, or delivery_outbox.
    let err_txt = alice
        .send_burn_text_to_user(bob.user_id(), "blocked secret".into(), 15, None)
        .await
        .expect_err("burn text to peer without CAP_BURN_MESSAGE must fail");
    assert!(
        err_txt.to_string().contains("暂不支持阅后即焚"),
        "unexpected error: {err_txt}"
    );
    assert!(
        alice
            .storage()
            .list_burn_messages(None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        alice
            .storage()
            .list_due_outbox(None, i64::MAX, 20)
            .await
            .unwrap()
            .is_empty()
    );

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let src_png = dir_a.path().join("blocked_burn.png");
    std::fs::write(&src_png, TINY_PNG).unwrap();
    let err_img = alice
        .send_burn_image_to_user(bob.user_id(), src_png, 15, None)
        .await
        .expect_err("burn image to Android without CAP_BURN_MESSAGE must fail");
    assert!(err_img.to_string().contains("暂不支持阅后即焚"));
    assert!(
        std::fs::read_dir(alice.storage().layout().burn_media_dir())
            .unwrap()
            .next()
            .is_none(),
        "blocked burn image must not leave files in burn_media"
    );

    // 2. Pre-queued outbox burn message must NOT be flushed to an online Android device lacking CAP_BURN_MESSAGE.
    let conv_id = format!("dm:{}", lm_core::id_to_hex(&bob.user_id()));
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    alice
        .storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: conv_id.clone(),
            conv_type: lm_storage::ConversationType::Dm,
            title: "BobAndroid".into(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: now_ms,
            is_hidden: false,
        })
        .await
        .unwrap();
    alice
        .storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: "m_outbox_burn_gated".into(),
                conv_id: conv_id.clone(),
                sender_uid: lm_core::id_to_hex(&alice.user_id()),
                sender_did: lm_core::id_to_hex(&alice.device_id()),
                msg_type: lm_storage::MessageType::Text,
                content: "queued burn secret".into(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Sent,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: Some(
                    lm_core::BurnExtra::new_unrevealed(30)
                        .to_extra_json()
                        .unwrap(),
                ),
            },
            None,
        )
        .await
        .unwrap();
    alice
        .storage()
        .enqueue_outbox(lm_storage::DeliveryOutboxRecord {
            msg_id: "m_outbox_burn_gated".into(),
            target_user_id: lm_core::id_to_hex(&bob.user_id()),
            attempts: 0,
            next_retry_at: now_ms,
            created_at: now_ms,
        })
        .await
        .unwrap();

    // Reaction on burn message must be rejected locally too.
    assert!(
        alice
            .toggle_message_reaction("m_outbox_burn_gated".into(), "👍".into())
            .await
            .is_err()
    );

    let flushed = alice
        .flush_outbox_for_user(Some(bob.user_id()))
        .await
        .unwrap();
    assert_eq!(flushed, 0, "burn outbox entry must not deliver to Android");
    sleep(Duration::from_millis(150)).await;
    assert!(
        bob.storage()
            .get_message("m_outbox_burn_gated".into())
            .await
            .unwrap()
            .is_none(),
        "Android peer must never receive raw burn JSON envelope"
    );

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn session12_rescan_sweeps_burn_media_and_deletes_cleanup_part_files() {
    let dir = TempDir::new("s12-sweep-and-part");
    let sub_port = reserve_free_udp_ports(1)[0];
    let sub = SimulatedSubnet::with_port(
        "lan-s12-sweep",
        Ipv4Addr::new(192, 168, 99, 0),
        Ipv4Addr::new(255, 255, 255, 0),
        sub_port,
    );
    let cfg = fast_loopback_config(
        dir.path(),
        "Sweep",
        "Sweep-PC",
        DeviceType::Desktop,
        sub.clone(),
    );
    let core = LimesCore::start(cfg).await.expect("start core");
    let burn_dir = core.storage().layout().burn_media_dir();
    let peer_hex = "ee".repeat(32);
    let conv_id = format!("dm:{peer_hex}");
    let grp_conv = "grp:g_s12_cleanup".to_string();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;

    for (cid, ctype) in [
        (conv_id.clone(), lm_storage::ConversationType::Dm),
        (grp_conv.clone(), lm_storage::ConversationType::Group),
    ] {
        core.storage()
            .upsert_conversation(lm_storage::ConversationRecord {
                conv_id: cid,
                conv_type: ctype,
                title: "Test".into(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms,
                is_hidden: false,
            })
            .await
            .unwrap();
    }

    // 1. Seed one active unburned image + tmp_* + *.tmp + orphan files.
    let active_file = burn_dir.join("m_keep_active.png");
    let tmp_prefix = burn_dir.join("tmp_abandoned.bin");
    let tmp_suffix = burn_dir.join("partial.png.tmp");
    let orphan_file = burn_dir.join("orphan_dead.png");
    std::fs::write(&active_file, b"keep").unwrap();
    std::fs::write(&tmp_prefix, b"tmp1").unwrap();
    std::fs::write(&tmp_suffix, b"tmp2").unwrap();
    std::fs::write(&orphan_file, b"orphan").unwrap();
    core.storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: "m_keep_active".into(),
                conv_id: conv_id.clone(),
                sender_uid: peer_hex.clone(),
                sender_did: "ff".repeat(32),
                msg_type: lm_storage::MessageType::Image,
                content: lm_core::BURN_IMAGE_PLACEHOLDER.into(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Delivered,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: Some(
                    lm_core::BurnExtra::new_unrevealed_image(
                        60,
                        "m_keep_active.png".into(),
                        "image/png".into(),
                        4,
                    )
                    .to_extra_json()
                    .unwrap(),
                ),
            },
            None,
        )
        .await
        .unwrap();

    core.rescan_pending_burns().await;
    assert!(active_file.is_file(), "active burn image must be preserved");
    assert!(!tmp_prefix.exists(), "tmp_* must be swept");
    assert!(!tmp_suffix.exists(), "*.tmp must be swept");
    assert!(!orphan_file.exists(), "orphan file must be swept");

    // 2. Startup scan also sweeps newly placed orphan files.
    std::fs::write(&orphan_file, b"orphan-restart").unwrap();
    core.shutdown().await;
    let cfg2 = fast_loopback_config(dir.path(), "Sweep", "Sweep-PC", DeviceType::Desktop, sub);
    let core2 = LimesCore::start(cfg2).await.expect("restart core");
    assert!(!orphan_file.exists(), "startup must sweep orphan burn file");
    assert!(active_file.is_file(), "startup must keep active burn file");

    // 3. Cascading `.part` cleanup on delete_message / clear_conversation_messages / delete_conversation / remove_contact(true).
    let recv_dir = core2.storage().layout().recv_files_dir(None);
    std::fs::create_dir_all(&recv_dir).unwrap();
    let seed_active_part = |name: &str| {
        let final_path = recv_dir.join(name);
        let part_path = lm_storage::part_path_for(&final_path);
        std::fs::write(&part_path, b"partial-bytes").unwrap();
        (final_path, part_path)
    };

    let (f1, p1) = seed_active_part("del_msg.bin");
    let (f2, p2) = seed_active_part("clr_conv.bin");
    let (f3, p3) = seed_active_part("del_conv.bin");
    for (mid, cid, tid, fpath) in [
        ("m_part_1", conv_id.clone(), "t_part_1", f1),
        ("m_part_2", conv_id.clone(), "t_part_2", f2),
        ("m_part_3", grp_conv.clone(), "t_part_3", f3),
    ] {
        core2
            .storage()
            .insert_message(
                lm_storage::MessageRecord {
                    msg_id: mid.into(),
                    conv_id: cid,
                    sender_uid: peer_hex.clone(),
                    sender_did: "ff".repeat(32),
                    msg_type: lm_storage::MessageType::File,
                    content: "file.bin".into(),
                    reply_to_id: None,
                    status: lm_storage::MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: None,
                },
                None,
            )
            .await
            .unwrap();
        core2
            .storage()
            .upsert_file_transfer(lm_storage::FileTransferRecord {
                transfer_id: tid.into(),
                msg_id: mid.into(),
                direction: lm_storage::TransferDirection::Recv,
                peer_did: "ff".repeat(32),
                file_name: "file.bin".into(),
                rel_path: String::new(),
                total_size: 100,
                chunk_size: 1024,
                blake3_hash: None,
                local_path: fpath.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 13,
                state: lm_storage::TransferState::Paused,
                updated_at: now_ms,
                has_remote_copy: false,
            })
            .await
            .unwrap();
    }
    core2
        .storage()
        .upsert_sync_cursor(lm_storage::SyncCursorRecord {
            scope_id: grp_conv.clone(),
            last_msg_ts: now_ms,
            updated_at: now_ms,
        })
        .await
        .unwrap();

    assert!(core2.delete_message("m_part_1".into()).await.unwrap());
    assert!(!p1.exists(), "delete_message must clean .part file");
    assert!(p2.exists());

    assert!(core2.clear_conversation_messages(conv_id).await.unwrap() >= 1);
    assert!(
        !p2.exists(),
        "clear_conversation_messages must clean .part file"
    );

    assert!(core2.delete_conversation(grp_conv.clone()).await.unwrap());
    assert!(!p3.exists(), "delete_conversation must clean .part file");
    assert!(
        core2
            .storage()
            .get_sync_cursor(grp_conv)
            .await
            .unwrap()
            .is_none(),
        "delete_conversation must remove group sync_cursor"
    );

    // remove_contact(delete_chat_history = true) cleans .part too.
    let rm_uid: lm_proto::UserId = [0xAB; 32];
    let rm_hex = lm_core::id_to_hex(&rm_uid);
    let rm_conv = format!("dm:{rm_hex}");
    core2
        .storage()
        .upsert_peer(lm_storage::PeerRecord {
            user_id: rm_hex.clone(),
            display_name: "RmPeer".into(),
            department: String::new(),
            avatar_hash: None,
            remark: String::new(),
            status_text: String::new(),
            offline_notice: String::new(),
            profile_version: 1,
            is_blocked: false,
            is_self: false,
            updated_at: now_ms,
        })
        .await
        .unwrap();
    core2
        .storage()
        .upsert_conversation(lm_storage::ConversationRecord {
            conv_id: rm_conv.clone(),
            conv_type: lm_storage::ConversationType::Dm,
            title: "RmPeer".into(),
            is_pinned: false,
            is_muted: false,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: now_ms,
            is_hidden: false,
        })
        .await
        .unwrap();
    let (f4, p4) = seed_active_part("rm_contact.bin");
    core2
        .storage()
        .insert_message(
            lm_storage::MessageRecord {
                msg_id: "m_part_4".into(),
                conv_id: rm_conv,
                sender_uid: rm_hex,
                sender_did: "fe".repeat(32),
                msg_type: lm_storage::MessageType::File,
                content: "rm_contact.bin".into(),
                reply_to_id: None,
                status: lm_storage::MessageStatus::Delivered,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: None,
            },
            None,
        )
        .await
        .unwrap();
    core2
        .storage()
        .upsert_file_transfer(lm_storage::FileTransferRecord {
            transfer_id: "t_part_4".into(),
            msg_id: "m_part_4".into(),
            direction: lm_storage::TransferDirection::Recv,
            peer_did: "fe".repeat(32),
            file_name: "rm_contact.bin".into(),
            rel_path: String::new(),
            total_size: 100,
            chunk_size: 1024,
            blake3_hash: None,
            local_path: f4.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: 13,
            state: lm_storage::TransferState::Transferring,
            updated_at: now_ms,
            has_remote_copy: false,
        })
        .await
        .unwrap();
    core2.remove_contact(rm_uid, true).await.unwrap();
    assert!(!p4.exists(), "remove_contact(true) must clean .part file");

    core2.shutdown().await;
}

#[tokio::test]
async fn session22_update_profile_concurrent_push_bypasses_unreachable_route() {
    let dir_a = TempDir::new("s22-prof-alice");
    let dir_b = TempDir::new("s22-prof-bob");

    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "AliceOld",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            dir_b.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(10)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(10)).await;

    // Inject two unreachable TEST-NET routes simulating sleeping/firewall-blocked colleagues.
    // A serial push would block behind both timeouts; concurrent push with a 2.5s cap must still
    // deliver the new name and avatar to Bob immediately and finish promptly.
    let alice_net = alice.net().unwrap();
    for (idx, ip) in [
        (1u8, Ipv4Addr::new(192, 0, 2, 1)),
        (2u8, Ipv4Addr::new(198, 51, 100, 1)),
    ] {
        alice_net.register_manual_peer(lm_net::DiscoveredPeer {
            user_id: [0xD0 + idx; 32],
            device_id: [0xE0 + idx; 32],
            dev_pk: [0xF0 + idx; 32],
            display_name: format!("DeadPeer{idx}"),
            department: String::new(),
            device_name: format!("Dead-PC-{idx}"),
            device_type: DeviceType::Desktop,
            presence: PresenceStatus::Online,
            status_text: String::new(),
            profile_version: 1,
            app_version: "0.1.11".to_string(),
            quic_addr: SocketAddr::new(IpAddr::V4(ip), 49999),
            nic_name: None,
            subnet: None,
            is_bridge: false,
            bridge_load: 0,
            capability_flags: lm_proto::CAP_DEFAULT_DESKTOP,
            last_seen: std::time::Instant::now(),
        });
    }

    let avatar = b"\x89PNG\r\n\x1a\nsession22-avatar-bytes".to_vec();
    let avatar_hash_hex = id_to_hex(&blake3_hash(&avatar));

    let bob_clone_uid = alice.user_id();
    let start = Instant::now();
    let update_task = {
        let avatar_clone = avatar.clone();
        async move {
            alice
                .update_profile(
                    Some("AliceNew".to_string()),
                    None,
                    None,
                    None,
                    Some(avatar_clone),
                )
                .await
                .expect("alice update_profile");
            alice
        }
    };

    let bob_wait = async {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(Some(rec)) = bob.storage().get_peer(id_to_hex(&bob_clone_uid)).await
                && rec.display_name == "AliceNew"
                && rec.avatar_hash.as_deref() == Some(avatar_hash_hex.as_str())
            {
                return start.elapsed();
            }
            assert!(
                Instant::now() < deadline,
                "bob did not receive updated profile and avatar within 2s despite unreachable peers"
            );
            sleep(Duration::from_millis(25)).await;
        }
    };

    let (alice, bob_elapsed) = tokio::join!(update_task, bob_wait);
    let total_elapsed = start.elapsed();
    assert!(
        bob_elapsed < Duration::from_secs(2),
        "bob should sync in <2s, took {bob_elapsed:?}"
    );
    assert!(
        total_elapsed < Duration::from_millis(3200),
        "update_profile should complete near the 2.5s timeout cap even with 2 dead routes, took {total_elapsed:?}"
    );
    assert!(
        lm_storage::cas_object_path(&dir_b.path().join("cas"), &avatar_hash_hex)
            .unwrap()
            .is_file(),
        "bob must cache Alice's new avatar bytes in CAS"
    );

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn session22_burn_ttl_3s_custom_compat_and_reveal_clears_unread() {
    let dir_a = TempDir::new("s22-burn-alice");
    let dir_b = TempDir::new("s22-burn-bob");

    // Use long beacon interval so test-injected app_version overrides are not raced by beacons.
    let mut nodes = start_lan_cluster(vec![
        (
            dir_a.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|cfg| {
                cfg.beacon_interval = Duration::from_secs(30);
                cfg.peer_offline_timeout = Duration::from_secs(60);
                cfg.gossip_peer_timeout = Duration::from_secs(60);
            }),
        ),
        (
            dir_b.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|cfg| {
                cfg.beacon_interval = Duration::from_secs(30);
                cfg.peer_offline_timeout = Duration::from_secs(60);
                cfg.gossip_peer_timeout = Duration::from_secs(60);
            }),
        ),
    ])
    .await;
    let bob = nodes.pop().unwrap();
    let alice = nodes.pop().unwrap();

    wait_for_user_online(&alice, bob.user_id(), Duration::from_secs(10)).await;
    wait_for_user_online(&bob, alice.user_id(), Duration::from_secs(10)).await;

    // 1. Range validation: reject 2s and 3601s.
    let err_low = alice
        .send_burn_text_to_user(bob.user_id(), "too short".to_string(), 2, None)
        .await
        .expect_err("2s burn ttl must be rejected");
    assert!(err_low.to_string().contains("3 秒至 3600 秒"));
    assert!(
        alice
            .send_burn_text_to_user(bob.user_id(), "too long".to_string(), 3601, None)
            .await
            .is_err()
    );

    // 2. Legacy compatibility guard: online peer advertising < 0.1.11 rejects < 5s burn sends.
    let mut bob_peer = alice
        .net()
        .unwrap()
        .get_peer(&bob.device_id())
        .expect("bob peer on alice");
    bob_peer.app_version = "0.1.10".to_string();
    bob_peer.capability_flags |= lm_proto::CAP_BURN_MESSAGE;
    alice.net().unwrap().register_manual_peer(bob_peer.clone());

    let err_legacy = alice
        .send_burn_text_to_user(bob.user_id(), "sub5 legacy".to_string(), 3, None)
        .await
        .expect_err("3s burn send to 0.1.10 peer must be rejected");
    assert!(
        err_legacy
            .to_string()
            .contains("对方客户端版本较旧，暂仅支持 5 秒及以上阅后即焚"),
        "unexpected legacy error: {err_legacy}"
    );
    assert!(
        alice
            .send_burn_text_to_user(bob.user_id(), "sub5 legacy 4".to_string(), 4, None)
            .await
            .is_err()
    );

    // 3. Peer upgraded to 0.1.11 accepts both 3s and custom 45s burn messages.
    bob_peer.app_version = "0.1.11".to_string();
    alice.net().unwrap().register_manual_peer(bob_peer);

    let rep_3s = alice
        .send_burn_text_to_user(bob.user_id(), "SECRET_3S".to_string(), 3, None)
        .await
        .expect("send 3s burn text");
    let rep_45s = alice
        .send_burn_text_to_user(bob.user_id(), "SECRET_45S".to_string(), 45, None)
        .await
        .expect("send 45s custom burn text");

    let dm_on_bob = dm_conv_id(&alice.user_id());
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let m1 = bob
            .storage()
            .get_message(rep_3s.msg_id.clone())
            .await
            .unwrap()
            .is_some();
        let m2 = bob
            .storage()
            .get_message(rep_45s.msg_id.clone())
            .await
            .unwrap()
            .is_some();
        if m1 && m2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "bob did not receive both 3s and 45s burn messages"
        );
        sleep(Duration::from_millis(30)).await;
    }

    let conv_before = bob
        .storage()
        .get_conversation(dm_on_bob.clone())
        .await
        .unwrap()
        .expect("bob dm conv");
    assert_eq!(
        conv_before.unread_count, 2,
        "expected 2 unread burn messages before reveal"
    );

    // 4. Revealing the 3s burn message must clear conversation unread_count immediately and
    //    record a read receipt ONLY for rep_3s (not the unrevealed rep_45s).
    let revealed_json = bob
        .reveal_burn_message(rep_3s.msg_id.clone())
        .await
        .expect("reveal 3s burn msg");
    let revealed_extra = lm_core::BurnExtra::parse(&revealed_json).expect("parse revealed extra");
    assert_eq!(revealed_extra.ttl_secs, 3);
    assert!(revealed_extra.revealed_at_ms.is_some());

    let conv_after = bob
        .storage()
        .get_conversation(dm_on_bob)
        .await
        .unwrap()
        .expect("bob dm conv after reveal");
    assert_eq!(
        conv_after.unread_count, 0,
        "reveal_burn_message must immediately clear unread_count"
    );

    let rcpt_3s = bob
        .storage()
        .list_read_receipts(rep_3s.msg_id.clone())
        .await
        .unwrap();
    let rcpt_45s = bob
        .storage()
        .list_read_receipts(rep_45s.msg_id.clone())
        .await
        .unwrap();
    assert!(
        !rcpt_3s.is_empty(),
        "revealed 3s message must have a read receipt"
    );
    assert!(
        rcpt_45s.is_empty(),
        "unrevealed 45s message must not receive a read receipt yet"
    );

    // 5. Verify 3s message actually burns automatically after expiry while 45s remains unrevealed.
    let burn_deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let m = bob
            .storage()
            .get_message(rep_3s.msg_id.clone())
            .await
            .unwrap()
            .expect("3s msg row");
        if m.extra_json
            .as_deref()
            .and_then(lm_core::BurnExtra::parse)
            .is_some_and(|b| b.burned)
        {
            assert!(m.content.is_empty(), "burned message content must be wiped");
            break;
        }
        assert!(
            Instant::now() < burn_deadline,
            "3s burn message did not auto-burn within 6s"
        );
        sleep(Duration::from_millis(80)).await;
    }

    let m_45s = bob
        .storage()
        .get_message(rep_45s.msg_id)
        .await
        .unwrap()
        .expect("45s msg row");
    let extra_45s = m_45s
        .extra_json
        .as_deref()
        .and_then(lm_core::BurnExtra::parse)
        .expect("45s extra");
    assert!(!extra_45s.burned && extra_45s.revealed_at_ms.is_none());

    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test]
async fn paired_secondary_device_group_creation_and_owner_only_profile_sync() {
    let tmp_pc = TempDir::new("s23-pc");
    let tmp_phone = TempDir::new("s23-phone");
    let tmp_col = TempDir::new("s23-col");

    let mut nodes = start_lan_cluster(vec![
        (
            tmp_pc.path(),
            "Alice",
            "Alice-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
        (
            tmp_phone.path(),
            "TempPhone",
            "Alice-Phone",
            DeviceType::Android,
            Box::new(|_| {}),
        ),
        (
            tmp_col.path(),
            "Bob",
            "Bob-PC",
            DeviceType::Desktop,
            Box::new(|_| {}),
        ),
    ])
    .await;

    let colleague = nodes.pop().expect("colleague");
    let phone = nodes.pop().expect("phone");
    let pc = nodes.pop().expect("pc");

    let qr = pc.create_pairing_qr().await.expect("create qr");
    phone.pair_with_qr(&qr).await.expect("pair phone");
    assert_eq!(phone.user_id(), pc.user_id());
    assert!(
        !phone.has_master_user_key(),
        "paired secondary device must NOT hold user_sk"
    );

    // Wait for mutual discovery with the phone's updated paired UserID.
    let disc_deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < disc_deadline {
        let phone_sees_col = !phone
            .online_devices_for_user(colleague.user_id())
            .is_empty();
        let col_sees_phone = !colleague
            .online_devices_for_user(phone.user_id())
            .is_empty();
        let pc_sees_col = !pc.online_devices_for_user(colleague.user_id()).is_empty();
        if phone_sees_col && col_sees_phone && pc_sees_col {
            break;
        }
        sleep(Duration::from_millis(120)).await;
    }

    // 1. Paired secondary device (NO user_sk!) creates a group and colleague receives it.
    let created = phone
        .create_group("移动端建群测试".into(), vec![colleague.user_id()])
        .await
        .expect("secondary device must be able to create group");
    let gid = created.group_id.clone();

    let wait_group = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(g) = colleague
            .storage()
            .get_group(gid.clone())
            .await
            .expect("get group")
            && g.member_version == 1
        {
            assert_eq!(g.owner_uid, id_to_hex(&phone.user_id()));
            break;
        }
        assert!(
            Instant::now() < wait_group,
            "colleague did not receive GroupMetaSyncV2 from paired device"
        );
        sleep(Duration::from_millis(80)).await;
    }

    // 2. Paired secondary device updates group members without user_sk.
    let mem_updated = phone
        .update_group_members(gid.clone(), vec![phone.user_id(), colleague.user_id()])
        .await
        .expect("secondary device must be able to update members");
    assert_eq!(mem_updated.member_version, 2);

    // 3. Non-owner colleague calling update_group_profile is rejected with NotGroupOwner.
    let non_owner_err = colleague
        .update_group_profile(gid.clone(), Some("篡改群名".into()), None, None)
        .await
        .expect_err("non-owner must be rejected");
    assert!(matches!(non_owner_err, CoreError::NotGroupOwner));

    // 4. Invalid image magic bytes are rejected.
    let bad_img_err = phone
        .update_group_profile(gid.clone(), None, None, Some(b"not-an-image".to_vec()))
        .await
        .expect_err("invalid image bytes must be rejected");
    assert!(matches!(bad_img_err, CoreError::InvalidArgument(_)));

    // 5. Owner (paired secondary device) updates name, description, and avatar PNG bytes.
    let png_bytes = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    let expected_avatar_hash = blake3_hash(&png_bytes);
    let expected_avatar_hex = id_to_hex(&expected_avatar_hash);
    let prof_updated = phone
        .update_group_profile(
            gid.clone(),
            Some("结构协同组 V2".into()),
            Some("用于结构施工图与模型审查".into()),
            Some(png_bytes.clone()),
        )
        .await
        .expect("owner update_group_profile");
    assert_eq!(
        prof_updated.avatar_hash.as_deref(),
        Some(expected_avatar_hex.as_str())
    );
    assert_eq!(prof_updated.description, "用于结构施工图与模型审查");

    // Verify colleague receives new name, description, avatar_hash, AND pinned CAS bytes.
    let wait_prof = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(g) = colleague
            .storage()
            .get_group(gid.clone())
            .await
            .expect("get col group")
            && g.member_version >= prof_updated.member_version
            && g.avatar_hash.as_deref() == Some(expected_avatar_hex.as_str())
            && g.description == "用于结构施工图与模型审查"
        {
            let conv = colleague
                .storage()
                .get_conversation(group_conv_id(&gid))
                .await
                .expect("get col conv")
                .expect("conv exists");
            assert_eq!(conv.title, "结构协同组 V2");
            let cas = colleague
                .storage()
                .get_cas_object(expected_avatar_hex.clone(), 1)
                .await
                .expect("get cas");
            if let Some((_, got_bytes)) = cas {
                assert_eq!(got_bytes, png_bytes);
                break;
            }
        }
        assert!(
            Instant::now() < wait_prof,
            "colleague did not receive updated group profile & avatar bytes"
        );
        sleep(Duration::from_millis(80)).await;
    }

    // 6. On-demand GroupAvatarRequest pull (both direct RPC and automatic fetch on missing CAS).
    let col_cas_path = lm_storage::cas_object_path(
        &colleague.storage().layout().cas_dir(),
        &expected_avatar_hex,
    )
    .expect("cas path");
    assert!(col_cas_path.is_file());
    let _ = std::fs::remove_file(&col_cas_path);
    assert!(!col_cas_path.is_file());

    // Push updated GroupMetaSyncV2 WITHOUT avatar_bytes -> colleague automatically pulls via GroupAvatarRequest.
    let desc_updated = phone
        .update_group_profile(
            gid.clone(),
            None,
            Some("用于结构施工图、模型与审校".into()),
            None,
        )
        .await
        .expect("update description without resending avatar");
    assert_eq!(
        desc_updated.avatar_hash.as_deref(),
        Some(expected_avatar_hex.as_str())
    );
    let wait_pull = Instant::now() + Duration::from_secs(8);
    loop {
        if col_cas_path.is_file() {
            assert_eq!(
                std::fs::read(&col_cas_path).expect("read pulled cas"),
                png_bytes
            );
            break;
        }
        assert!(
            Instant::now() < wait_pull,
            "colleague did not auto-pull missing group avatar via GroupAvatarRequest"
        );
        sleep(Duration::from_millis(80)).await;
    }

    // Also verify direct GroupAvatarRequest RPC reply signature.
    let req = lm_proto::GroupAvatarRequest {
        group_id: gid.clone(),
        expected_hash: expected_avatar_hash,
    };
    let reply = colleague
        .net()
        .expect("col net")
        .send_control_frame_to_peer_if_capable(
            phone.device_id(),
            lm_proto::CAP_GROUP_PROFILE,
            ControlFrame::GroupAvatarRequest(req),
            true,
        )
        .await
        .expect("GroupAvatarRequest RPC")
        .expect("reply frame");
    match reply {
        ControlFrame::GroupMetaSyncV2(v2) => {
            assert_eq!(v2.avatar_bytes.as_deref(), Some(png_bytes.as_slice()));
            lm_crypto::verify_group_meta_sync_v2(&v2).expect("verify reply signature");
        }
        other => panic!("expected GroupMetaSyncV2 reply, got {other:?}"),
    }

    // 7. Clearing group avatar propagates avatar_hash = None.
    let cleared = phone
        .update_group_profile(gid.clone(), None, None, Some(Vec::new()))
        .await
        .expect("clear group avatar");
    assert_eq!(cleared.avatar_hash, None);
    let wait_clear = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(g) = colleague
            .storage()
            .get_group(gid.clone())
            .await
            .expect("get col group")
            && g.member_version >= cleared.member_version
        {
            assert_eq!(g.avatar_hash, None);
            assert_eq!(g.description, "用于结构施工图、模型与审校");
            break;
        }
        assert!(
            Instant::now() < wait_clear,
            "colleague did not receive cleared group avatar"
        );
        sleep(Duration::from_millis(80)).await;
    }

    phone.shutdown().await;
    pc.shutdown().await;
    colleague.shutdown().await;
}
