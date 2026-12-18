//! Headless Limes CLI node (`cli-node`) for local and multi-machine LAN discovery,
//! dual-homed TTL=1 `BridgeGossip` (`--simulate-subnet`), QUIC mTLS chat (Stream `0x01`),
//! resumable large-file transfer (Stream `0x02`), and zero-disk E2EE relay (Stream `0x03`).

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use lm_crypto::{DeviceKeypair, UserKeypair, derive_network_hash};
use lm_net::{
    DEFAULT_MAX_RELAY_MB_PER_SEC, DEFAULT_MAX_RELAY_STREAMS, DirectNetNode, DiscoveryConfig,
    DiscoveryEvent, FileReceiveConfig, LocalControlProfile, NetEvent, NetNodeConfig,
    NicFilterConfig, PeerRoute, RelayConfig, Route, RouteEvent, SendFileRequest, SimulatedSubnet,
};
use lm_proto::{
    CAP_ALLOW_RELAY, CAP_DEFAULT_DESKTOP, ChatMessage, DEFAULT_CHUNK_SIZE, DEFAULT_DISCOVERY_PORT,
    DEFAULT_QUIC_PORT, DeviceCert, DeviceId, DeviceType, MessageKind, PresenceStatus,
    decode_postcard, encode_postcard,
};
use lm_storage::{DEFAULT_DISK_FREE_RESERVE_MB, Storage};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone)]
struct CliArgs {
    data_dir: PathBuf,
    display_name: String,
    device_name: String,
    quic_port: u16,
    discovery_port: u16,
    network_id: String,
    allow_loopback: bool,
    beacon_targets: Vec<SocketAddr>,
    static_peers: Vec<SocketAddr>,
    allow_nic_keywords: Vec<String>,
    ignored_nic_keywords: Vec<String>,
    simulate_subnets: Vec<String>,
    relay_enabled: bool,
    max_relay_mb_per_sec: u64,
    max_relay_streams: usize,
    disk_reserve_mb: u64,
    chunk_size: u32,
    oneshot_msg: Option<(SocketAddr, String)>,
    oneshot_file: Option<(SocketAddr, PathBuf)>,
}

impl Default for CliArgs {
    fn default() -> Self {
        let default_data_dir = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\LimesData\\cli-node")
        } else {
            PathBuf::from("./limes-cli-data")
        };
        Self {
            data_dir: default_data_dir,
            display_name: "LimesNode".to_string(),
            device_name: "CLI-Desktop".to_string(),
            quic_port: DEFAULT_QUIC_PORT,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            network_id: String::new(),
            allow_loopback: false,
            beacon_targets: Vec::new(),
            static_peers: Vec::new(),
            allow_nic_keywords: Vec::new(),
            ignored_nic_keywords: Vec::new(),
            simulate_subnets: Vec::new(),
            relay_enabled: true,
            max_relay_mb_per_sec: DEFAULT_MAX_RELAY_MB_PER_SEC,
            max_relay_streams: DEFAULT_MAX_RELAY_STREAMS,
            disk_reserve_mb: DEFAULT_DISK_FREE_RESERVE_MB,
            chunk_size: DEFAULT_CHUNK_SIZE,
            oneshot_msg: None,
            oneshot_file: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedIdentity {
    user_sk_hex: String,
    dev_sk_hex: String,
    dev_dh_sk_hex: String,
    device_cert_hex: String,
    display_name: String,
    device_name: String,
}

struct LoadedIdentity {
    user_kp: UserKeypair,
    dev_kp: Arc<DeviceKeypair>,
    device_cert: DeviceCert,
}

enum ResolvedTarget {
    Peer { device_id: DeviceId, label: String },
    DirectAddr(SocketAddr),
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = match parse_args(std::env::args().skip(1))? {
        Some(a) => a,
        None => return Ok(()),
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let storage = Storage::open(&args.data_dir)
        .with_context(|| format!("failed to open Limes Storage at {:?}", args.data_dir))?;
    let identity = load_or_create_identity(
        &storage.layout().identity_key_path(),
        &args.display_name,
        &args.device_name,
    )?;

    let network_hash = derive_network_hash(&args.network_id);

    let mut simulated_subnets = Vec::new();
    for spec in &args.simulate_subnets {
        let mut sim = SimulatedSubnet::parse(spec, args.discovery_port)?;
        if !args.beacon_targets.is_empty() {
            sim.targets = args.beacon_targets.clone();
        }
        simulated_subnets.push(sim);
    }

    let capability_flags = if args.relay_enabled {
        CAP_DEFAULT_DESKTOP
    } else {
        CAP_DEFAULT_DESKTOP & !CAP_ALLOW_RELAY
    };

    let mut discovery_cfg = DiscoveryConfig::new(
        identity.user_kp.user_id(),
        args.display_name.clone(),
        args.device_name.clone(),
        args.quic_port,
        network_hash,
    );
    discovery_cfg.discovery_port = args.discovery_port;
    discovery_cfg.capability_flags = capability_flags;
    discovery_cfg.nic_filter = NicFilterConfig {
        allow_nic_keywords: args.allow_nic_keywords.clone(),
        ignored_nic_keywords: args.ignored_nic_keywords.clone(),
        allow_loopback: args.allow_loopback,
    };
    discovery_cfg.extra_beacon_targets = args.beacon_targets.clone();
    discovery_cfg.static_peers = args.static_peers.clone();
    discovery_cfg.simulated_subnets = simulated_subnets;
    if args.allow_loopback && !discovery_cfg.simulated_subnets.is_empty() {
        discovery_cfg.simulated_bind_ip = Some(Ipv4Addr::LOCALHOST);
    }

    let local_profile = LocalControlProfile {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        network_hash,
        device_cert: identity.device_cert.clone(),
        capability_flags,
        presence: PresenceStatus::Online,
        profile_version: 1,
    };

    let mut file_receive_cfg =
        FileReceiveConfig::new(storage.layout().default_recv_files_dir()).with_storage(storage);
    file_receive_cfg.disk_free_reserve_mb = args.disk_reserve_mb;

    let mut node_cfg = NetNodeConfig::new(discovery_cfg, local_profile, file_receive_cfg);
    node_cfg.bind_ip = Ipv4Addr::UNSPECIFIED;
    node_cfg.quic_port = args.quic_port;
    node_cfg.quic_auto_increment = true;
    node_cfg.relay = RelayConfig {
        enabled: args.relay_enabled,
        max_relay_streams: args.max_relay_streams,
        max_relay_bytes_per_sec: args.max_relay_mb_per_sec.saturating_mul(1024 * 1024),
        ..RelayConfig::default()
    };

    let node = Arc::new(DirectNetNode::start(Arc::clone(&identity.dev_kp), node_cfg).await?);

    print_node_banner(&node, &args);

    // Optional non-interactive oneshot modes (useful for scripted / automated E2E tests).
    if let Some((target_addr, text)) = &args.oneshot_msg {
        let msg = build_text_message(
            node.local_user_id(),
            node.local_device_id(),
            text.clone(),
            &target_addr.to_string(),
        );
        let ack = node.send_chat_message(*target_addr, None, msg).await?;
        println!(
            "[CHAT] >> delivered msg_id={} to {} (receiver_did={})",
            ack.msg_id,
            target_addr,
            short_hex(&ack.receiver_did)
        );
        Arc::try_unwrap(node)
            .ok()
            .expect("unique node handle")
            .shutdown()
            .await;
        return Ok(());
    }

    if let Some((target_addr, path)) = &args.oneshot_file {
        let mut req = SendFileRequest::from_path(path)?;
        req.chunk_size = args.chunk_size;
        let started = Instant::now();
        let last_pct = Arc::new(AtomicU64::new(0));
        let last_pct_cb = Arc::clone(&last_pct);
        let res = node
            .send_file(*target_addr, None, req, move |prog| {
                print_progress_throttled(">>", &prog, &last_pct_cb, started);
            })
            .await?;
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        let mb_s = (res.bytes_sent as f64 / (1024.0 * 1024.0)) / elapsed;
        println!(
            "[FILE] >> completed '{}' size={}B sent={}B resumed={}B instant={} rate={:.2} MB/s blake3={}",
            res.file_name,
            res.total_size,
            res.bytes_sent,
            res.resumed_bytes,
            res.instant_matched,
            mb_s,
            blake3::Hash::from(res.blake3_file_hash).to_hex()
        );
        Arc::try_unwrap(node)
            .ok()
            .expect("unique node handle")
            .shutdown()
            .await;
        return Ok(());
    }

    // Background event printer task.
    let mut events_rx = node.subscribe();
    let event_task = tokio::spawn(async move {
        let last_recv_pct = AtomicU64::new(0);
        let started = Instant::now();
        while let Ok(ev) = events_rx.recv().await {
            match ev {
                NetEvent::Discovery(DiscoveryEvent::PeerDiscovered(peer)) => {
                    println!(
                        "[DISCOVERY] + direct {} (did={}) @ {} nic={} bridge={}",
                        peer.display_name,
                        short_hex(&peer.device_id),
                        peer.quic_addr,
                        peer.nic_name.as_deref().unwrap_or("-"),
                        peer.is_bridge
                    );
                }
                NetEvent::Discovery(DiscoveryEvent::PeerUpdated(peer)) => {
                    println!(
                        "[DISCOVERY] ~ direct {} (did={}) @ {} presence={:?} load={}",
                        peer.display_name,
                        short_hex(&peer.device_id),
                        peer.quic_addr,
                        peer.presence,
                        peer.bridge_load
                    );
                }
                NetEvent::Discovery(DiscoveryEvent::PeerOffline {
                    device_id,
                    display_name,
                    ..
                }) => {
                    println!(
                        "[DISCOVERY] - offline {} (did={})",
                        display_name,
                        short_hex(&device_id)
                    );
                }
                NetEvent::Discovery(DiscoveryEvent::RouteChanged(route_ev)) => match route_ev {
                    RouteEvent::PeerAvailable(pr) => {
                        println!(
                            "[ROUTE] + {} (did={}) via {}",
                            pr.display_name,
                            short_hex(&pr.device_id),
                            format_route(&pr.route)
                        );
                    }
                    RouteEvent::RouteUpdated(pr) => {
                        println!(
                            "[ROUTE] ~ {} (did={}) via {} (backups={})",
                            pr.display_name,
                            short_hex(&pr.device_id),
                            format_route(&pr.route),
                            pr.backup_bridges.len()
                        );
                    }
                    RouteEvent::PeerLost {
                        device_id,
                        display_name,
                        ..
                    } => {
                        println!(
                            "[ROUTE] - lost {} (did={})",
                            display_name,
                            short_hex(&device_id)
                        );
                    }
                },
                NetEvent::Discovery(DiscoveryEvent::NetworkTopologyChanged {
                    nic_snapshot,
                    reason,
                }) => {
                    println!(
                        "[HEAL] topology refreshed ({reason:?}): nics={} is_bridge={}",
                        nic_snapshot.nics.len(),
                        nic_snapshot.is_bridge
                    );
                }
                NetEvent::ChatReceived {
                    peer_device_id,
                    message,
                    ..
                } => {
                    println!(
                        "[CHAT] << did={} msg_id={}: {}",
                        short_hex(&peer_device_id),
                        message.msg_id,
                        message.content
                    );
                }
                NetEvent::ControlFrameReceived {
                    peer_device_id,
                    frame,
                    ..
                } => {
                    println!(
                        "[CTRL] << did={} frame={:?}",
                        short_hex(&peer_device_id),
                        frame
                    );
                }
                NetEvent::FileProgress(prog) => {
                    print_progress_throttled("<<", &prog, &last_recv_pct, started);
                }
                NetEvent::FileReceived {
                    peer_device_id,
                    result,
                } => {
                    last_recv_pct.store(0, Ordering::Relaxed);
                    println!(
                        "[FILE] << received '{}' from did={} size={}B resumed={}B instant={} path={} blake3={}",
                        result.file_name,
                        short_hex(&peer_device_id),
                        result.total_size,
                        result.resumed_bytes,
                        result.instant_matched,
                        result.final_path.display(),
                        blake3::Hash::from(result.blake3_file_hash).to_hex()
                    );
                }
                NetEvent::FileFailed {
                    peer_device_id,
                    reason,
                } => {
                    last_recv_pct.store(0, Ordering::Relaxed);
                    println!(
                        "[FILE] << failed from did={}: {}",
                        short_hex(&peer_device_id),
                        reason
                    );
                }
            }
        }
    });

    println!("Type 'help' for interactive commands, or Ctrl+C to exit.");

    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                println!("\n[SYS] Ctrl+C received, shutting down...");
                break;
            }
            line_res = lines.next_line() => {
                match line_res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if matches!(trimmed, "quit" | "exit") {
                            break;
                        }
                        if let Err(err) = handle_repl_command(trimmed, &node, &args).await {
                            println!("[ERR] {err}");
                        }
                    }
                    Ok(None) => {
                        let _ = (&mut ctrl_c).await;
                        break;
                    }
                    Err(err) => {
                        println!("[ERR] stdin error: {err}");
                        break;
                    }
                }
            }
        }
    }

    event_task.abort();
    if let Ok(owned) = Arc::try_unwrap(node) {
        owned.shutdown().await;
    }
    Ok(())
}

async fn handle_repl_command(line: &str, node: &DirectNetNode, args: &CliArgs) -> Result<()> {
    let mut parts = line.splitn(3, ' ');
    let cmd = parts.next().unwrap_or("");
    match cmd {
        "help" => {
            println!("Commands:");
            println!(
                "  info                         Show local identity, ports, NICs, and relay stats"
            );
            println!("  peers / routes               List direct and TTL=1 relayed peers");
            println!("  relay                        Show live Stream 0x03 bridge relay metrics");
            println!("  burst                        Trigger immediate discovery beacon burst");
            println!("  gossip                       Trigger immediate TTL=1 BridgeGossip round");
            println!("  heal                         Trigger network-change self-healing refresh");
            println!(
                "  msg <target> <text...>       Send text (direct or E2EE relay; target: index|did|name|ip:port)"
            );
            println!("  send <target> <file_path>    Send resumable file (direct or E2EE relay)");
            println!("  quit / exit                  Graceful shutdown");
        }
        "info" => {
            print_node_banner(node, args);
        }
        "relay" => {
            let s = node.relay_stats();
            println!(
                "[RELAY] active={}/{} served={} relayed_bytes={} rejected={} idle_timeouts={} load={}",
                s.active_streams,
                s.max_relay_streams,
                s.total_streams_served,
                s.total_bytes_relayed,
                s.rejected_streams,
                s.idle_timeouts,
                s.bridge_load
            );
        }
        "burst" => {
            node.trigger_discovery_burst();
            println!("[DISCOVERY] triggered beacon burst");
        }
        "gossip" => {
            node.trigger_gossip();
            println!("[DISCOVERY] triggered BridgeGossip round");
        }
        "heal" => {
            node.notify_network_change();
            println!("[HEAL] triggered network topology self-healing");
        }
        "peers" | "routes" => {
            let mut routes = node.routes();
            routes.sort_by(|a, b| a.display_name.cmp(&b.display_name));
            if routes.is_empty() {
                println!("[PEERS] none discovered yet");
            } else {
                for (i, r) in routes.iter().enumerate() {
                    println!(
                        "  [{i}] {} | did={} | route={} | backups={}",
                        r.display_name,
                        short_hex(&r.device_id),
                        format_route(&r.route),
                        r.backup_bridges.len()
                    );
                }
            }
        }
        "msg" => {
            let target = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: msg <target> <text...>"))?;
            let text = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: msg <target> <text...>"))?;
            match resolve_target(target, &node.routes())? {
                ResolvedTarget::Peer { device_id, label } => {
                    let msg = build_text_message(
                        node.local_user_id(),
                        node.local_device_id(),
                        text.to_string(),
                        &label,
                    );
                    let ack = node.send_chat_to_peer(device_id, msg).await?;
                    println!(
                        "[CHAT] >> ack msg_id={} from did={} ({})",
                        ack.msg_id,
                        short_hex(&ack.receiver_did),
                        label
                    );
                }
                ResolvedTarget::DirectAddr(addr) => {
                    let msg = build_text_message(
                        node.local_user_id(),
                        node.local_device_id(),
                        text.to_string(),
                        &addr.to_string(),
                    );
                    let ack = node.send_chat_message(addr, None, msg).await?;
                    println!(
                        "[CHAT] >> ack msg_id={} from did={}",
                        ack.msg_id,
                        short_hex(&ack.receiver_did)
                    );
                }
            }
        }
        "send" => {
            let target = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: send <target> <file_path>"))?;
            let raw_path = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: send <target> <file_path>"))?
                .trim_matches('"');
            let mut req = SendFileRequest::from_path(raw_path)?;
            req.chunk_size = args.chunk_size;
            let started = Instant::now();
            let last_pct = Arc::new(AtomicU64::new(0));
            let last_pct_cb = Arc::clone(&last_pct);

            let res = match resolve_target(target, &node.routes())? {
                ResolvedTarget::Peer { device_id, .. } => {
                    node.send_file_to_peer(device_id, req, move |prog| {
                        print_progress_throttled(">>", &prog, &last_pct_cb, started);
                    })
                    .await?
                }
                ResolvedTarget::DirectAddr(addr) => {
                    node.send_file(addr, None, req, move |prog| {
                        print_progress_throttled(">>", &prog, &last_pct_cb, started);
                    })
                    .await?
                }
            };

            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let mb_s = (res.bytes_sent as f64 / (1024.0 * 1024.0)) / elapsed;
            println!(
                "[FILE] >> sent '{}' size={}B sent={}B resumed={}B instant={} rate={:.2} MB/s blake3={}",
                res.file_name,
                res.total_size,
                res.bytes_sent,
                res.resumed_bytes,
                res.instant_matched,
                mb_s,
                blake3::Hash::from(res.blake3_file_hash).to_hex()
            );
        }
        other => {
            println!("Unknown command '{other}'. Type 'help'.");
        }
    }
    Ok(())
}

fn resolve_target(target: &str, routes: &[PeerRoute]) -> Result<ResolvedTarget> {
    if let Ok(addr) = target.parse::<SocketAddr>() {
        return Ok(ResolvedTarget::DirectAddr(addr));
    }

    let mut sorted = routes.to_vec();
    sorted.sort_by(|a, b| a.display_name.cmp(&b.display_name));

    if let Ok(idx) = target.parse::<usize>()
        && let Some(r) = sorted.get(idx)
    {
        return Ok(ResolvedTarget::Peer {
            device_id: r.device_id,
            label: r.display_name.clone(),
        });
    }

    let target_lower = target.to_ascii_lowercase();
    for r in &sorted {
        let did_hex = blake3::Hash::from(r.device_id).to_hex().to_string();
        if did_hex.starts_with(&target_lower) || r.display_name.to_ascii_lowercase() == target_lower
        {
            return Ok(ResolvedTarget::Peer {
                device_id: r.device_id,
                label: r.display_name.clone(),
            });
        }
    }

    bail!("peer '{target}' not found (use 'peers' or pass an explicit ip:port)")
}

fn format_route(route: &Route) -> String {
    match route {
        Route::Direct(addr) => format!("DIRECT({addr})"),
        Route::Relayed {
            bridge_id,
            bridge_addr,
            bridge_load,
            rtt_ms,
            ..
        } => format!(
            "RELAY(bridge={} @ {bridge_addr}, load={bridge_load}, rtt={rtt_ms}ms)",
            short_hex(bridge_id)
        ),
    }
}

fn build_text_message(
    sender_uid: [u8; 32],
    sender_did: [u8; 32],
    content: String,
    conv_target: &str,
) -> ChatMessage {
    ChatMessage {
        msg_id: ulid::Ulid::new().to_string(),
        conv_id: format!("dm:{conv_target}"),
        group_id: None,
        sender_uid,
        sender_did,
        msg_type: MessageKind::Text,
        content,
        reply_to_id: None,
        mentions: Vec::new(),
        mention_all: false,
        is_auto_reply: false,
        created_at_ms: now_unix_ms(),
    }
}

fn print_node_banner(node: &DirectNetNode, args: &CliArgs) {
    let snap = node.nic_snapshot();
    let stats = node.relay_stats();
    println!(
        "=== Limes cli-node (proto v{}) ===",
        lm_core::protocol_version()
    );
    println!(
        "  Name       : {} ({})",
        args.display_name, args.device_name
    );
    println!("  UserID     : {}", short_hex(&node.local_user_id()));
    println!("  DeviceID   : {}", short_hex(&node.local_device_id()));
    println!("  QUIC Addr  : {}", node.quic_addr());
    println!("  UDP Disc   : {}", node.discovery_addr());
    println!("  DataDir    : {}", args.data_dir.display());
    println!(
        "  Bridge     : {} (relay_enabled={}, max_streams={}, cap={} MB/s)",
        snap.is_bridge, args.relay_enabled, stats.max_relay_streams, args.max_relay_mb_per_sec
    );
    for (name, (net, mask), bound) in node.simulated_subnet_addrs() {
        println!("  SimSubnet  : {name} ({net}/{mask}) udp={bound}");
    }
    for nic in &snap.nics {
        println!(
            "  NIC        : {} ({}/{} bcast={})",
            nic.name, nic.ip, nic.prefix_len, nic.broadcast
        );
    }
}

fn print_progress_throttled(
    dir: &str,
    prog: &lm_net::TransferProgress,
    last_pct: &AtomicU64,
    started: Instant,
) {
    if prog.total_bytes == 0 {
        return;
    }
    let pct = (prog.transferred_bytes.saturating_mul(100)) / prog.total_bytes;
    let prev = last_pct.load(Ordering::Relaxed);
    if pct >= prev + 10 || pct == 100 {
        last_pct.store(pct, Ordering::Relaxed);
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        let delta_bytes = prog.transferred_bytes.saturating_sub(prog.resumed_bytes);
        let mb_s = (delta_bytes as f64 / (1024.0 * 1024.0)) / elapsed;
        println!(
            "[FILE] {dir} '{}' {pct}% ({}/{} B, resumed={} B, {:.1} MB/s)",
            prog.file_name, prog.transferred_bytes, prog.total_bytes, prog.resumed_bytes, mb_s
        );
    }
}

fn load_or_create_identity(
    path: &Path,
    display_name: &str,
    device_name: &str,
) -> Result<LoadedIdentity> {
    if path.is_file() {
        let raw = std::fs::read_to_string(path)?;
        let saved: PersistedIdentity = serde_json::from_str(&raw)?;
        let user_sk = decode_hex_32(&saved.user_sk_hex)?;
        let dev_sk = decode_hex_32(&saved.dev_sk_hex)?;
        let dev_dh_sk = decode_hex_32(&saved.dev_dh_sk_hex)?;
        let cert_bytes = decode_hex_vec(&saved.device_cert_hex)?;
        let device_cert: DeviceCert = decode_postcard(&cert_bytes)?;
        let user_kp = UserKeypair::from_secret_bytes(user_sk);
        let dev_kp = Arc::new(DeviceKeypair::from_secret_bytes(dev_sk, dev_dh_sk));
        return Ok(LoadedIdentity {
            user_kp,
            dev_kp,
            device_cert,
        });
    }

    let user_kp = UserKeypair::generate();
    let dev_kp = Arc::new(DeviceKeypair::generate());
    let device_cert = user_kp.issue_device_cert(
        dev_kp.public_key(),
        dev_kp.dh_public_key(),
        device_name.to_string(),
        DeviceType::Desktop,
        now_unix_ms(),
    )?;

    let cert_bytes = encode_postcard(&device_cert)?;
    let persisted = PersistedIdentity {
        user_sk_hex: encode_hex(&*user_kp.secret_bytes()),
        dev_sk_hex: encode_hex(&*dev_kp.sign_secret_bytes()),
        dev_dh_sk_hex: encode_hex(&*dev_kp.dh_secret_bytes()),
        device_cert_hex: encode_hex(&cert_bytes),
        display_name: display_name.to_string(),
        device_name: device_name.to_string(),
    };
    let json = serde_json::to_string_pretty(&persisted)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, json)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }

    Ok(LoadedIdentity {
        user_kp,
        dev_kp,
        device_cert,
    })
}

fn parse_args(mut iter: impl Iterator<Item = String>) -> Result<Option<CliArgs>> {
    let mut args = CliArgs::default();
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--data-dir" => {
                args.data_dir = PathBuf::from(next_val(&mut iter, "--data-dir")?);
            }
            "--name" => {
                args.display_name = next_val(&mut iter, "--name")?;
            }
            "--device-name" => {
                args.device_name = next_val(&mut iter, "--device-name")?;
            }
            "--quic-port" => {
                args.quic_port = next_val(&mut iter, "--quic-port")?.parse()?;
            }
            "--discovery-port" => {
                args.discovery_port = next_val(&mut iter, "--discovery-port")?.parse()?;
            }
            "--network-id" => {
                args.network_id = next_val(&mut iter, "--network-id")?;
            }
            "--loopback" => {
                args.allow_loopback = true;
            }
            "--simulate-subnet" => {
                let raw = next_val(&mut iter, "--simulate-subnet")?;
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    args.simulate_subnets.push(part.to_string());
                }
            }
            "--disable-relay" => {
                args.relay_enabled = false;
            }
            "--max-relay-mb" => {
                args.max_relay_mb_per_sec = next_val(&mut iter, "--max-relay-mb")?.parse()?;
            }
            "--max-relay-streams" => {
                args.max_relay_streams = next_val(&mut iter, "--max-relay-streams")?.parse()?;
            }
            "--beacon-target" => {
                let addr: SocketAddr = next_val(&mut iter, "--beacon-target")?.parse()?;
                args.beacon_targets.push(addr);
            }
            "--static-peer" => {
                let addr: SocketAddr = next_val(&mut iter, "--static-peer")?.parse()?;
                args.static_peers.push(addr);
            }
            "--allow-nic" => {
                args.allow_nic_keywords
                    .push(next_val(&mut iter, "--allow-nic")?);
            }
            "--ignore-nic" => {
                args.ignored_nic_keywords
                    .push(next_val(&mut iter, "--ignore-nic")?);
            }
            "--disk-reserve-mb" => {
                args.disk_reserve_mb = next_val(&mut iter, "--disk-reserve-mb")?.parse()?;
            }
            "--chunk-size" => {
                args.chunk_size = next_val(&mut iter, "--chunk-size")?.parse()?;
            }
            "--oneshot-msg" => {
                let addr: SocketAddr = next_val(&mut iter, "--oneshot-msg <addr>")?.parse()?;
                let text = next_val(&mut iter, "--oneshot-msg <text>")?;
                args.oneshot_msg = Some((addr, text));
            }
            "--oneshot-file" => {
                let addr: SocketAddr = next_val(&mut iter, "--oneshot-file <addr>")?.parse()?;
                let path = PathBuf::from(next_val(&mut iter, "--oneshot-file <path>")?);
                args.oneshot_file = Some((addr, path));
            }
            other => bail!("unknown argument: {other} (try --help)"),
        }
    }
    Ok(Some(args))
}

fn next_val(iter: &mut impl Iterator<Item = String>, flag: &str) -> Result<String> {
    iter.next()
        .ok_or_else(|| anyhow::anyhow!("missing value for {flag}"))
}

fn print_usage() {
    println!("Limes Headless CLI Node (Session 4)");
    println!("Usage: cli-node [OPTIONS]");
    println!("  --data-dir <PATH>              Data directory (default: D:\\LimesData\\cli-node)");
    println!("  --name <STRING>                Display name (default: LimesNode)");
    println!("  --device-name <STRING>         Device name (default: CLI-Desktop)");
    println!("  --quic-port <PORT>             QUIC listen port (default: 47682, auto-increments)");
    println!("  --discovery-port <PORT>        UDP discovery port (default: 47681)");
    println!("  --network-id <PASSPHRASE>      Team isolation passphrase (default: empty)");
    println!("  --loopback                     Include loopback interface in discovery");
    println!(
        "  --simulate-subnet <SPEC[,..]>  Simulate L2 subnet(s) e.g. 192.168.1.0/24,10.10.0.0/24"
    );
    println!("  --disable-relay                Disable Stream 0x03 bridge forwarding");
    println!("  --max-relay-mb <MB/s>          Shared relay token-bucket cap (default: 40)");
    println!("  --max-relay-streams <N>        Max concurrent relay streams (default: 64)");
    println!("  --beacon-target <IP:PORT>      Additional UDP beacon target (repeatable)");
    println!("  --static-peer <IP:PORT>        Manual fallback peer address (repeatable)");
    println!("  --allow-nic <KEYWORD>          Force-allow NIC matching keyword (repeatable)");
    println!("  --ignore-nic <KEYWORD>         Force-ignore NIC matching keyword (repeatable)");
    println!("  --disk-reserve-mb <MB>         Minimum target volume free reserve (default: 512)");
    println!("  --chunk-size <BYTES>           File transfer chunk size (default: 1048576)");
    println!("  --oneshot-msg <IP:PORT> <TEXT> Send a single Stream 0x01 text message and exit");
    println!("  --oneshot-file <IP:PORT> <FILE> Send a single Stream 0x02 resumable file and exit");
}

fn short_hex(bytes: &[u8; 32]) -> String {
    let full = blake3::Hash::from(*bytes).to_hex();
    full[..12].to_string()
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn decode_hex_vec(hex: &str) -> Result<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        bail!("odd hex string length");
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for chunk in pairs {
        let s = std::str::from_utf8(chunk)?;
        out.push(u8::from_str_radix(s, 16)?);
    }
    Ok(out)
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32]> {
    let vec = decode_hex_vec(hex)?;
    let arr: [u8; 32] = vec
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected 32 bytes"))?;
    Ok(arr)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simulate_subnet_and_relay_flags() {
        let raw_args = [
            "--name",
            "Bridge-B",
            "--simulate-subnet",
            "192.168.1.0/24,10.10.0.0/24",
            "--max-relay-mb",
            "15",
            "--max-relay-streams",
            "32",
        ]
        .into_iter()
        .map(String::from);

        let parsed = parse_args(raw_args).unwrap().unwrap();
        assert_eq!(parsed.display_name, "Bridge-B");
        assert_eq!(
            parsed.simulate_subnets,
            vec!["192.168.1.0/24", "10.10.0.0/24"]
        );
        assert_eq!(parsed.max_relay_mb_per_sec, 15);
        assert_eq!(parsed.max_relay_streams, 32);
        assert!(parsed.relay_enabled);
    }
}
