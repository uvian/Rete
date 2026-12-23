//! Headless Limes CLI node (`cli-node`, upgraded to `lm-core` in Session 5).
//!
//! Exposes the full `LimesCore` engine over an interactive REPL and non-interactive oneshot flags:
//! multi-NIC discovery & TTL=1 `BridgeGossip` (`--simulate-subnet`), Stream `0x05` QR pairing,
//! same-account incremental sync, DM offline outbox & pre-synced offline notices, decentralized
//! group chat & pinned announcements, group-less broadcast, folder streaming send queue, read
//! receipts, 15s-rate-limited office Nudges, team passphrase isolation, local blocklist,
//! presence/status/auto-reply, and Argon2id App Lock with 24-character recovery codes.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use lm_core::{
    AutoReplyConfig, CoreConfig, CoreEvent, LimesCore, dm_conv_id, hex_to_id, id_to_hex,
    short_id_hex,
};
use lm_crypto::{
    OFFICIAL_RELEASE_PUBLISHER_PK, ReleasePublisherKeypair, ct_eq_hash, verify_release_package_file,
};
use lm_net::{
    DEFAULT_MAX_RELAY_MB_PER_SEC, DEFAULT_MAX_RELAY_STREAMS, NicFilterConfig, PeerRoute,
    RelayConfig, Route, SimulatedSubnet,
};
use lm_proto::{
    DEFAULT_CHUNK_SIZE, DEFAULT_DISCOVERY_PORT, DEFAULT_QUIC_PORT, DeviceId, DeviceType,
    PairingQrPayload, PresenceStatus, ReleaseManifest, ReleaseManifestJson, UserId,
    current_target_platform,
};
use lm_storage::{DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB, DEFAULT_DISK_FREE_RESERVE_MB};
use tokio::io::{AsyncBufReadExt, BufReader};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone)]
struct CliArgs {
    data_dir: PathBuf,
    display_name: String,
    department: String,
    device_name: String,
    device_type: DeviceType,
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
    auto_accept_max_mb: u64,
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
            department: String::new(),
            device_name: "CLI-Desktop".to_string(),
            device_type: DeviceType::Desktop,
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
            auto_accept_max_mb: DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB,
            chunk_size: DEFAULT_CHUNK_SIZE,
            oneshot_msg: None,
            oneshot_file: None,
        }
    }
}

enum ResolvedTarget {
    User {
        user_id: UserId,
        device_id: Option<DeviceId>,
        label: String,
    },
    DirectAddr(SocketAddr),
}

#[tokio::main]
async fn main() -> Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = raw_args.first().map(String::as_str) {
        if first == "sign-release" {
            return run_sign_release_subcommand(&raw_args[1..]);
        }
        if first == "keygen-release" {
            return run_keygen_release_subcommand(&raw_args[1..]);
        }
    }

    let args = match parse_args(raw_args.into_iter())? {
        Some(a) => a,
        None => return Ok(()),
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let mut simulated_subnets = Vec::new();
    for spec in &args.simulate_subnets {
        let mut sim = SimulatedSubnet::parse(spec, args.discovery_port)?;
        if !args.beacon_targets.is_empty() {
            sim.targets = args.beacon_targets.clone();
        }
        simulated_subnets.push(sim);
    }

    let mut core_cfg = match args.device_type {
        DeviceType::Desktop => CoreConfig::desktop(
            args.data_dir.clone(),
            args.display_name.clone(),
            args.device_name.clone(),
        ),
        DeviceType::Android => CoreConfig::android(
            args.data_dir.clone(),
            args.display_name.clone(),
            args.device_name.clone(),
        ),
    };
    core_cfg.department = args.department.clone();
    core_cfg.network_id = args.network_id.clone();
    core_cfg.bind_ip = Ipv4Addr::UNSPECIFIED;
    core_cfg.quic_port = args.quic_port;
    core_cfg.quic_auto_increment = true;
    core_cfg.discovery_port = args.discovery_port;
    core_cfg.nic_filter = NicFilterConfig {
        allow_nic_keywords: args.allow_nic_keywords.clone(),
        ignored_nic_keywords: args.ignored_nic_keywords.clone(),
        allow_loopback: args.allow_loopback,
    };
    core_cfg.extra_beacon_targets = args.beacon_targets.clone();
    core_cfg.static_peers = args.static_peers.clone();
    core_cfg.simulated_subnets = simulated_subnets;
    if args.allow_loopback && !core_cfg.simulated_subnets.is_empty() {
        core_cfg.simulated_bind_ip = Some(Ipv4Addr::LOCALHOST);
    }
    core_cfg.relay = RelayConfig {
        enabled: args.relay_enabled,
        max_relay_streams: args.max_relay_streams,
        max_relay_bytes_per_sec: args.max_relay_mb_per_sec.saturating_mul(1024 * 1024),
        ..RelayConfig::default()
    };
    core_cfg.file_policy.disk_free_reserve_mb = args.disk_reserve_mb;
    core_cfg.file_policy.desktop_auto_accept_max_mb = args.auto_accept_max_mb;
    core_cfg.file_policy.chunk_size = args.chunk_size;

    let core = Arc::new(LimesCore::start(core_cfg).await?);

    print_node_banner(&core, &args);

    // Optional non-interactive oneshot modes (for scripted E2E tests).
    if let Some((target_addr, text)) = &args.oneshot_msg {
        let ack = core
            .send_direct_message_to_addr(*target_addr, text.clone())
            .await?;
        println!(
            "[CHAT] >> delivered msg_id={} to {} (receiver_did={})",
            ack.msg_id,
            target_addr,
            short_id_hex(&ack.receiver_did)
        );
        if let Ok(owned) = Arc::try_unwrap(core) {
            owned.shutdown().await;
        }
        return Ok(());
    }

    if let Some((target_addr, path)) = &args.oneshot_file {
        let started = Instant::now();
        let res = core
            .send_file_now_to_addr(*target_addr, path.clone())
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
            id_to_hex(&res.blake3_file_hash)
        );
        if let Ok(owned) = Arc::try_unwrap(core) {
            owned.shutdown().await;
        }
        return Ok(());
    }

    // Unified CoreEvent printer task.
    let mut events_rx = core.subscribe();
    let event_task = tokio::spawn(async move {
        let last_pct = AtomicU64::new(0);
        let started = Instant::now();
        while let Ok(ev) = events_rx.recv().await {
            print_core_event(ev, &last_pct, started);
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
                        if let Err(err) = handle_repl_command(trimmed, &core, &args).await {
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
    if let Ok(owned) = Arc::try_unwrap(core) {
        owned.shutdown().await;
    }
    Ok(())
}

fn print_core_event(ev: CoreEvent, last_pct: &AtomicU64, started: Instant) {
    match ev {
        CoreEvent::PeerDiscovered {
            user_id,
            device_id,
            display_name,
            device_name,
            presence,
            route,
            ..
        } => {
            println!(
                "[PEER] + {display_name} ({device_name}) uid={} did={} presence={presence:?} route={}",
                short_id_hex(&user_id),
                short_id_hex(&device_id),
                format_route(&route)
            );
        }
        CoreEvent::PeerUpdated {
            user_id,
            device_id,
            display_name,
            presence,
            status_text,
            route,
        } => {
            println!(
                "[PEER] ~ {display_name} uid={} did={} presence={presence:?} status='{status_text}' route={}",
                short_id_hex(&user_id),
                short_id_hex(&device_id),
                format_route(&route)
            );
        }
        CoreEvent::PeerOffline {
            user_id,
            device_id,
            display_name,
        } => {
            println!(
                "[PEER] - offline {display_name} uid={} did={}",
                short_id_hex(&user_id),
                short_id_hex(&device_id)
            );
        }
        CoreEvent::ContactRemoved {
            user_id,
            deleted_chat_history,
        } => {
            println!(
                "[PEER] x removed uid={} deleted_chat_history={deleted_chat_history}",
                short_id_hex(&user_id)
            );
        }
        CoreEvent::PeerProfileUpdated {
            user_id,
            display_name,
            status_text,
            offline_notice,
            profile_version,
            ..
        } => {
            println!(
                "[PROFILE] ~ {display_name} uid={} v{profile_version} status='{status_text}' offline_notice='{offline_notice}'",
                short_id_hex(&user_id)
            );
        }
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            status_text,
            offline_notice,
            profile_version,
            ..
        } => {
            println!(
                "[SELF-PROFILE] ~ {display_name} ({department}) v{profile_version} status='{status_text}' offline_notice='{offline_notice}'"
            );
        }
        CoreEvent::PresenceChanged { presence } => {
            println!("[PRESENCE] local presence -> {presence:?}");
        }
        CoreEvent::MessageReceived {
            message,
            is_auto_reply,
        } => {
            let tag = if is_auto_reply { " [AUTO-REPLY]" } else { "" };
            println!(
                "[CHAT]{tag} << conv={} msg_id={} from={}: {}",
                message.conv_id,
                message.msg_id,
                &message.sender_uid[..message.sender_uid.len().min(12)],
                message.content
            );
        }
        CoreEvent::MessageStatusUpdated {
            msg_id,
            conv_id,
            status,
        } => {
            println!("[CHAT] status conv={conv_id} msg_id={msg_id} -> {status:?}");
        }
        CoreEvent::MessageRecalled {
            msg_id, conv_id, ..
        } => {
            println!("[CHAT] recalled conv={conv_id} msg_id={msg_id}");
        }
        CoreEvent::MessageReactionUpdated {
            msg_id,
            conv_id,
            user_id,
            emoji,
            removed,
            ..
        } => {
            let op = if removed { "-" } else { "+" };
            println!(
                "[REACTION] {op}{emoji} conv={conv_id} msg_id={msg_id} by={}",
                short_id_hex(&user_id)
            );
        }
        CoreEvent::CardUpdated {
            msg_id, conv_id, ..
        } => {
            println!("[CARD] updated conv={conv_id} msg_id={msg_id}");
        }
        CoreEvent::OfflineNoticeShown { user_id, notice } => {
            println!("[OFFLINE NOTICE] uid={}: {notice}", short_id_hex(&user_id));
        }
        CoreEvent::ReadReceiptReceived {
            conv_id,
            msg_ids,
            reader_uid,
            ..
        } => {
            println!(
                "[READ] conv={conv_id} reader={} count={}",
                short_id_hex(&reader_uid),
                msg_ids.len()
            );
        }
        CoreEvent::NudgeReceived {
            sender_uid,
            message,
            silenced,
            ..
        } => {
            let mode = if silenced { "SILENT" } else { "POPUP+VIBRATE" };
            println!(
                "[NUDGE:{mode}] << from uid={}: {message}",
                short_id_hex(&sender_uid)
            );
        }
        CoreEvent::NudgeAcked {
            target_uid,
            status,
            retry_after_secs,
            ..
        } => {
            println!(
                "[NUDGE] >> target={} status={status:?} retry_after={retry_after_secs}s",
                short_id_hex(&target_uid)
            );
        }
        CoreEvent::GroupUpdated { group, members } => {
            println!(
                "[GROUP] ~ id={} v{} members={} announcement='{}'",
                group.group_id,
                group.member_version,
                members.len(),
                group.announcement
            );
        }
        CoreEvent::GroupAnnouncementUpdated {
            group_id,
            msg_id,
            announcement,
            ..
        } => {
            println!("[GROUP-ANN] group={group_id} msg_id={msg_id}: {announcement}");
        }
        CoreEvent::DevicePaired {
            user_id,
            device_id,
            device_name,
            device_type,
        } => {
            println!(
                "[PAIR] + device='{device_name}' ({device_type:?}) uid={} did={}",
                short_id_hex(&user_id),
                short_id_hex(&device_id)
            );
        }
        CoreEvent::DeviceRevoked { user_id, device_id } => {
            println!(
                "[REVOKE] - uid={} did={}",
                short_id_hex(&user_id),
                short_id_hex(&device_id)
            );
        }
        CoreEvent::SyncCompleted {
            scope,
            peer_device_id,
            messages_inserted,
            receipts_recorded,
            recalls_applied,
        } => {
            println!(
                "[SYNC] scope={scope:?} peer={} +{messages_inserted} msgs, +{receipts_recorded} receipts, {recalls_applied} recalls",
                short_id_hex(&peer_device_id)
            );
        }
        CoreEvent::ClipboardReceived {
            sender_did,
            payload,
            ..
        } => {
            println!(
                "[CLIPBOARD] << own did={} payload={payload:?}",
                short_id_hex(&sender_did)
            );
        }
        CoreEvent::TypingReceived {
            conv_id,
            sender_uid,
            is_typing,
        } => {
            println!(
                "[TYPING] conv={conv_id} uid={} typing={is_typing}",
                short_id_hex(&sender_uid)
            );
        }
        CoreEvent::FileOfferPending {
            transfer_id,
            file_name,
            total_size,
            peer_device_id,
            ..
        } => {
            println!(
                "[FILE-PENDING] transfer_id={transfer_id} file='{file_name}' size={total_size}B from did={} -> run 'accept {transfer_id}' or 'reject {transfer_id}'",
                short_id_hex(&peer_device_id)
            );
        }
        CoreEvent::FileTransferProgress(prog) => {
            print_progress_throttled(&prog, last_pct, started);
        }
        CoreEvent::FileTransferCompleted {
            transfer_id,
            direction,
            file_name,
            total_size,
            local_path,
            instant_matched,
            ..
        } => {
            last_pct.store(0, Ordering::Relaxed);
            println!(
                "[FILE] {direction:?} DONE id={transfer_id} '{file_name}' size={total_size}B instant={instant_matched} path={}",
                local_path.display()
            );
        }
        CoreEvent::FileTransferRejected {
            file_name,
            reason,
            detail,
            ..
        } => {
            println!("[FILE] REJECTED '{file_name}' reason={reason:?}: {detail}");
        }
        CoreEvent::FileTransferFailed {
            peer_device_id,
            reason,
            ..
        } => {
            last_pct.store(0, Ordering::Relaxed);
            println!(
                "[FILE] FAILED did={}: {reason}",
                short_id_hex(&peer_device_id)
            );
        }
        CoreEvent::AppLockChanged { enabled, locked } => {
            println!("[LOCK] enabled={enabled} locked={locked}");
        }
        CoreEvent::NetworkHealed {
            is_bridge,
            nic_count,
        } => {
            println!("[HEAL] nics={nic_count} is_bridge={is_bridge}");
        }
        CoreEvent::UpdateAvailable {
            manifest,
            seeder_count,
        } => {
            println!(
                "[UPDATE] available v{} ({} B, seeders={seeder_count})",
                manifest.version, manifest.file_size
            );
        }
        CoreEvent::UpdateDownloadProgress {
            version,
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            println!("[UPDATE] downloading v{version}: {downloaded_bytes}/{total_bytes} B");
        }
        CoreEvent::UpdateReadyToInstall {
            manifest,
            package_path,
        } => {
            println!(
                "[UPDATE] verified & ready v{} at {}",
                manifest.version,
                package_path.display()
            );
        }
        CoreEvent::UpdateDownloadFailed { version, reason } => {
            println!("[UPDATE] failed v{version}: {reason}");
        }
        CoreEvent::FileOfferDismissed {
            transfer_id,
            claimed_by_device_id,
        } => {
            println!(
                "[FILE] offer dismissed id={transfer_id} claimed_by={}",
                id_to_hex(&claimed_by_device_id)
            );
        }
        CoreEvent::MultiDeviceFilePolicyUpdated {
            policy,
            effective_primary_device_id,
        } => {
            println!(
                "[POLICY] multi-device file mode={:?} primary={:?} updated_at={}",
                policy.mode,
                effective_primary_device_id.map(|d| id_to_hex(&d)),
                policy.updated_at_ms
            );
        }
        CoreEvent::BurnStateUpdated {
            conv_id, msg_id, ..
        } => {
            println!("[BURN] updated conv={conv_id} msg={msg_id}");
        }
        CoreEvent::MessageBurned {
            conv_id, msg_id, ..
        } => {
            println!("[BURN] destroyed conv={conv_id} msg={msg_id}");
        }
        CoreEvent::UpdateStatusChanged
        | CoreEvent::ShareCabinetsChanged
        | CoreEvent::RemoteShareCabinetsUpdated => {}
    }
}

async fn handle_repl_command(line: &str, core: &LimesCore, args: &CliArgs) -> Result<()> {
    let mut parts = line.splitn(3, ' ');
    let cmd = parts.next().unwrap_or("");
    match cmd {
        "help" => {
            println!("Commands:");
            println!(
                "  info                                    Show local identity, ports, NICs, lock & relay stats"
            );
            println!(
                "  peers / routes                          List reachable peers (direct & TTL=1 relayed)"
            );
            println!(
                "  relay                                   Show live Stream 0x03 bridge relay metrics"
            );
            println!(
                "  burst | gossip | heal                   Trigger discovery burst / gossip / network heal"
            );
            println!(
                "  msg <target> <text...>                  Send DM (with offline Outbox & notice support)"
            );
            println!(
                "  broadcast <t1,t2,...> <text...>         Group-less batch broadcast message"
            );
            println!("  send <target> <file_path>               Enqueue file transfer");
            println!(
                "  send-folder <target> <dir_path>         Enqueue recursive folder streaming transfer"
            );
            println!(
                "  accept <transfer_id> [save_as_path]     Accept pending large file transfer"
            );
            println!(
                "  reject <transfer_id>                    Decline pending large file transfer"
            );
            println!(
                "  nudge <target> [message...]             Send 15s-rate-limited office Nudge"
            );
            println!("  read <conv_id> <msg_id1,msg_id2,...>    Send DM/Group ReadReceipt");
            println!(
                "  read-status <group_id> <msg_id>         Show group message read/unread member counts"
            );
            println!("  group-create <name> <u1,u2,...>         Create decentralized group");
            println!("  group-msg <group_id> <text...>          Send group message");
            println!("  group-announce <group_id> <text...>     Publish pinned group announcement");
            println!("  group-sync [group_id]                   Catch up missed group messages");
            println!(
                "  pair-qr                                 Generate 120s one-time QR JSON (DeviceCert-only)"
            );
            println!(
                "  pair-join <qr_json>                     Pair this device via Stream 0x05 QR JSON"
            );
            println!(
                "  sync-self                               Run same-account incremental history sync"
            );
            println!("  presence <online|busy|away|dnd>         Switch presence status");
            println!(
                "  profile <status_text> | <offline_note>  Update status text & pre-synced offline notice"
            );
            println!(
                "  autoreply <on|off> [message...]         Configure away/busy auto-reply (600s cooldown)"
            );
            println!("  team <passphrase>                       Switch team isolation passphrase");
            println!("  block <target> | unblock <target>       Locally block/unblock a colleague");
            println!("  lock-setup <pw> | lock | unlock <pw>    Manage Argon2id App Lock");
            println!(
                "  lock-reset <24-char-code> [new_pw]      Reset App Lock with one-time recovery code"
            );
            println!(
                "  history <conv_id>                       Show recent messages in conversation"
            );
            println!("  quit / exit                             Graceful shutdown");
        }
        "info" => print_node_banner(core, args),
        "relay" => {
            let s = core.relay_stats()?;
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
            core.trigger_discovery_burst();
            println!("[DISCOVERY] triggered beacon burst");
        }
        "gossip" => {
            core.trigger_gossip();
            println!("[DISCOVERY] triggered BridgeGossip round");
        }
        "heal" => {
            core.notify_network_change();
            println!("[HEAL] triggered network topology self-healing");
        }
        "peers" | "routes" => {
            let mut routes = core.routes();
            routes.sort_by(|a, b| a.display_name.cmp(&b.display_name));
            if routes.is_empty() {
                println!("[PEERS] none discovered yet");
            } else {
                for (i, r) in routes.iter().enumerate() {
                    println!(
                        "  [{i}] {} | uid={} | did={} | presence={:?} | route={}",
                        r.display_name,
                        short_id_hex(&r.user_id),
                        short_id_hex(&r.device_id),
                        r.presence,
                        format_route(&r.route),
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
            match resolve_target(target, &core.routes())? {
                ResolvedTarget::User { user_id, label, .. } => {
                    let rep = core
                        .send_direct_message(user_id, text.to_string(), None)
                        .await?;
                    println!(
                        "[CHAT] >> to {label} msg_id={} delivered={} queued_offline={}",
                        rep.msg_id, rep.delivered_devices, rep.queued_offline
                    );
                }
                ResolvedTarget::DirectAddr(addr) => {
                    let ack = core
                        .send_direct_message_to_addr(addr, text.to_string())
                        .await?;
                    println!(
                        "[CHAT] >> ack msg_id={} from did={}",
                        ack.msg_id,
                        short_id_hex(&ack.receiver_did)
                    );
                }
            }
        }
        "broadcast" => {
            let targets_raw = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: broadcast <t1,t2,...> <text...>"))?;
            let text = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: broadcast <t1,t2,...> <text...>"))?;
            let routes = core.routes();
            let mut uids = Vec::new();
            for tok in targets_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let ResolvedTarget::User { user_id, .. } = resolve_target(tok, &routes)? {
                    uids.push(user_id);
                }
            }
            let report = core.broadcast_text_message(uids, text.to_string()).await?;
            println!("[BROADCAST] sent to {} recipients:", report.outcomes.len());
            for o in report.outcomes {
                println!("  uid={} -> {:?}", short_id_hex(&o.user_id), o.status);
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
            match resolve_target(target, &core.routes())? {
                ResolvedTarget::User {
                    user_id, device_id, ..
                } => {
                    let info = if let Some(did) = device_id {
                        core.enqueue_file_send_to_device(
                            did,
                            PathBuf::from(raw_path),
                            Some(dm_conv_id(&user_id)),
                        )
                        .await?
                    } else {
                        core.enqueue_file_send(user_id, PathBuf::from(raw_path))
                            .await?
                    };
                    println!(
                        "[FILE] queued transfer_id={} '{}' ({}B)",
                        info.transfer_id, info.file_name, info.total_size
                    );
                }
                ResolvedTarget::DirectAddr(addr) => {
                    let res = core
                        .send_file_now_to_addr(addr, PathBuf::from(raw_path))
                        .await?;
                    println!(
                        "[FILE] >> sent '{}' size={}B instant={}",
                        res.file_name, res.total_size, res.instant_matched
                    );
                }
            }
        }
        "send-folder" => {
            let target = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: send-folder <target> <dir_path>"))?;
            let raw_path = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: send-folder <target> <dir_path>"))?
                .trim_matches('"');
            let ResolvedTarget::User { user_id, .. } = resolve_target(target, &core.routes())?
            else {
                bail!("send-folder requires a discovered peer target");
            };
            let rep = core
                .enqueue_folder_send(user_id, PathBuf::from(raw_path))
                .await?;
            println!(
                "[FOLDER] queued '{}' files={} total={}B msg_id={}",
                rep.folder_name, rep.total_files, rep.total_bytes, rep.msg_id
            );
        }
        "accept" => {
            let tid = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: accept <transfer_id> [save_as_path]"))?;
            let custom = parts.next().map(|s| PathBuf::from(s.trim_matches('"')));
            core.accept_pending_transfer(tid.to_string(), custom)
                .await?;
            println!("[FILE] approved transfer_id={tid}");
        }
        "reject" => {
            let tid = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: reject <transfer_id>"))?;
            core.reject_pending_transfer(tid.to_string()).await?;
            println!("[FILE] declined transfer_id={tid}");
        }
        "nudge" => {
            let target = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: nudge <target> [message...]"))?;
            let msg = parts.next().unwrap_or("请查看消息").to_string();
            let ResolvedTarget::User { user_id, .. } = resolve_target(target, &core.routes())?
            else {
                bail!("nudge requires a discovered peer target");
            };
            let ack = core.send_nudge(user_id, None, msg).await?;
            println!(
                "[NUDGE] >> status={:?} retry_after={}s",
                ack.status, ack.retry_after_secs
            );
        }
        "read" => {
            let conv_id = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: read <conv_id> <msg_id1,msg_id2,...>"))?;
            let ids_raw = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: read <conv_id> <msg_id1,msg_id2,...>"))?;
            let ids: Vec<String> = ids_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            let n = core.mark_messages_read(conv_id.to_string(), ids).await?;
            println!("[READ] recorded {n} read receipts for {conv_id}");
        }
        "read-status" => {
            let group_id = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: read-status <group_id> <msg_id>"))?;
            let msg_id = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: read-status <group_id> <msg_id>"))?;
            let status = core
                .get_group_message_read_status(group_id.to_string(), msg_id.to_string())
                .await?;
            println!(
                "[READ-STATUS] group={group_id} msg={msg_id}: read={}/{} unread={}",
                status.read_count, status.total_target_count, status.unread_count
            );
        }
        "group-create" => {
            let name = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: group-create <name> <t1,t2,...>"))?;
            let members_raw = parts.next().unwrap_or("");
            let routes = core.routes();
            let mut uids = Vec::new();
            for tok in members_raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let ResolvedTarget::User { user_id, .. } = resolve_target(tok, &routes)? {
                    uids.push(user_id);
                }
            }
            let grp = core.create_group(name.to_string(), uids).await?;
            println!(
                "[GROUP] created group_id={} conv_id={}",
                grp.group_id, grp.conv_id
            );
        }
        "group-msg" => {
            let gid = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: group-msg <group_id> <text...>"))?;
            let text = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: group-msg <group_id> <text...>"))?;
            let rep = core
                .send_group_message(gid.to_string(), text.to_string(), None, Vec::new(), false)
                .await?;
            println!(
                "[GROUP] >> msg_id={} delivered_devices={}",
                rep.msg_id, rep.delivered_devices
            );
        }
        "group-announce" => {
            let gid = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: group-announce <group_id> <text...>"))?;
            let text = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: group-announce <group_id> <text...>"))?;
            let ann = core
                .publish_group_announcement(gid.to_string(), text.to_string())
                .await?;
            println!(
                "[GROUP-ANN] published group={} msg_id={}",
                ann.group_id, ann.msg_id
            );
        }
        "group-sync" => {
            let rep = if let Some(gid) = parts.next() {
                core.sync_group(gid.to_string()).await?
            } else {
                core.sync_all_groups().await?
            };
            println!(
                "[SYNC] group catch-up: +{} msgs, +{} receipts, {} recalls",
                rep.messages_inserted, rep.receipts_recorded, rep.recalls_applied
            );
        }
        "pair-qr" => {
            let qr = core.create_pairing_qr().await?;
            println!("[PAIR-QR] {}", serde_json::to_string(&qr)?);
        }
        "pair-join" => {
            let rest = line
                .strip_prefix("pair-join")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("usage: pair-join <qr_json>"))?;
            let qr: PairingQrPayload = serde_json::from_str(rest)?;
            let resp = core.pair_with_qr(&qr).await?;
            println!(
                "[PAIR] joined account '{}' uid={} (has_master_user_key={})",
                resp.display_name,
                short_id_hex(&core.user_id()),
                core.has_master_user_key()
            );
        }
        "sync-self" => {
            let rep = core.sync_same_account().await?;
            println!(
                "[SYNC] self-account: +{} msgs, +{} receipts, {} recalls",
                rep.messages_inserted, rep.receipts_recorded, rep.recalls_applied
            );
        }
        "presence" => {
            let mode = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: presence <online|busy|away|dnd>"))?;
            let p = match mode.to_ascii_lowercase().as_str() {
                "online" => PresenceStatus::Online,
                "busy" => PresenceStatus::Busy,
                "away" => PresenceStatus::Away,
                "dnd" => PresenceStatus::DoNotDisturb,
                "invisible" => PresenceStatus::Invisible,
                other => bail!("invalid presence '{other}'"),
            };
            core.set_presence(p).await?;
        }
        "profile" => {
            let rest = line.strip_prefix("profile").map(str::trim).unwrap_or("");
            let (status_text, offline_notice) = match rest.split_once('|') {
                Some((s, o)) => (Some(s.trim().to_string()), Some(o.trim().to_string())),
                None => (Some(rest.to_string()), None),
            };
            let synced = core
                .update_profile(None, None, status_text, offline_notice, None)
                .await?;
            println!(
                "[PROFILE] updated v{} status='{}' offline_notice='{}'",
                synced.profile_version, synced.status_text, synced.offline_notice
            );
        }
        "autoreply" => {
            let toggle = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: autoreply <on|off> [message...]"))?;
            let cfg = AutoReplyConfig {
                enabled: matches!(toggle, "on" | "true" | "1"),
                message: parts.next().map(ToString::to_string).unwrap_or_default(),
                ..AutoReplyConfig::default()
            };
            core.set_auto_reply(cfg.clone());
            println!(
                "[AUTO-REPLY] enabled={} cooldown={}s msg='{}'",
                cfg.enabled, cfg.cooldown_secs, cfg.message
            );
        }
        "team" => {
            let pass = line.strip_prefix("team").map(str::trim).unwrap_or("");
            core.set_network_id(pass.to_string());
            println!("[TEAM] network_id updated (empty={})", pass.is_empty());
        }
        "block" | "unblock" => {
            let target = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: {cmd} <target>"))?;
            let ResolvedTarget::User { user_id, label, .. } =
                resolve_target(target, &core.routes())?
            else {
                bail!("{cmd} requires a peer target or 64-hex uid");
            };
            let blocked = cmd == "block";
            core.set_peer_blocked(user_id, blocked).await?;
            println!("[BLOCK] {label} blocked={blocked}");
        }
        "lock-setup" => {
            let pw = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: lock-setup <password>"))?;
            let code = core.setup_app_lock(pw.to_string()).await?;
            println!("[LOCK] configured! Save this one-time 24-char recovery code offline:");
            println!("  {}", *code);
        }
        "lock" => {
            core.lock_app()?;
        }
        "unlock" => {
            let pw = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: unlock <password>"))?;
            let ok = core.unlock_app(pw.to_string()).await?;
            println!("[LOCK] unlock={ok}");
        }
        "lock-reset" => {
            let code = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: lock-reset <24-char-code> [new_pw]"))?;
            let new_pw = parts.next().map(ToString::to_string);
            let res = core
                .reset_app_lock_with_recovery_code(code.to_string(), new_pw)
                .await?;
            println!("[LOCK] reset valid={}", res.valid);
            if let Some(new_code) = res.new_recovery_code {
                println!("  new one-time recovery code: {}", *new_code);
            }
        }
        "history" => {
            let conv_id = parts
                .next()
                .ok_or_else(|| anyhow::anyhow!("usage: history <conv_id>"))?;
            let msgs = core
                .storage()
                .list_messages(conv_id.to_string(), None, 30)
                .await?;
            for m in msgs.into_iter().rev() {
                println!(
                    "  [{}] {:?} {}: {}",
                    m.msg_id,
                    m.status,
                    &m.sender_uid[..m.sender_uid.len().min(12)],
                    m.content
                );
            }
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
    if target.len() == 64
        && let Ok(uid) = hex_to_id(target)
    {
        return Ok(ResolvedTarget::User {
            user_id: uid,
            device_id: None,
            label: short_id_hex(&uid),
        });
    }

    let mut sorted = routes.to_vec();
    sorted.sort_by(|a, b| a.display_name.cmp(&b.display_name));

    if let Ok(idx) = target.parse::<usize>()
        && let Some(r) = sorted.get(idx)
    {
        return Ok(ResolvedTarget::User {
            user_id: r.user_id,
            device_id: Some(r.device_id),
            label: r.display_name.clone(),
        });
    }

    let target_lower = target.to_ascii_lowercase();
    for r in &sorted {
        let did_hex = id_to_hex(&r.device_id);
        let uid_hex = id_to_hex(&r.user_id);
        if did_hex.starts_with(&target_lower)
            || uid_hex.starts_with(&target_lower)
            || r.display_name.to_ascii_lowercase() == target_lower
        {
            return Ok(ResolvedTarget::User {
                user_id: r.user_id,
                device_id: Some(r.device_id),
                label: r.display_name.clone(),
            });
        }
    }

    bail!("peer '{target}' not found (use 'peers', 64-hex uid, or ip:port)")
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
            short_id_hex(bridge_id)
        ),
    }
}

fn print_node_banner(core: &LimesCore, args: &CliArgs) {
    let snap = core.nic_snapshot();
    let stats = core.relay_stats().ok();
    let lock = core.app_lock_status();
    println!(
        "=== Limes cli-node (lm-core, proto v{}) ===",
        lm_core::protocol_version()
    );
    println!(
        "  Name       : {} ({}, {:?})",
        args.display_name, args.device_name, args.device_type
    );
    println!(
        "  UserID     : {} (master_key={})",
        short_id_hex(&core.user_id()),
        core.has_master_user_key()
    );
    println!("  DeviceID   : {}", short_id_hex(&core.device_id()));
    println!("  QUIC Addr  : {}", core.quic_addr());
    println!("  UDP Disc   : {}", core.discovery_addr());
    println!("  DataDir    : {}", args.data_dir.display());
    println!("  Presence   : {:?}", core.presence());
    println!(
        "  AppLock    : enabled={} locked={}",
        lock.enabled, lock.locked
    );
    if let Some(s) = stats {
        println!(
            "  Bridge     : {} (relay_enabled={}, max_streams={}, cap={} MB/s)",
            snap.is_bridge, args.relay_enabled, s.max_relay_streams, args.max_relay_mb_per_sec
        );
    }
    for (name, (net, mask), bound) in core.simulated_subnet_addrs() {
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
            "[FILE] '{}' {pct}% ({}/{} B, resumed={} B, {:.1} MB/s)",
            prog.file_name, prog.transferred_bytes, prog.total_bytes, prog.resumed_bytes, mb_s
        );
    }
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
            "--department" => {
                args.department = next_val(&mut iter, "--department")?;
            }
            "--device-name" => {
                args.device_name = next_val(&mut iter, "--device-name")?;
            }
            "--device-type" => {
                let raw = next_val(&mut iter, "--device-type")?;
                args.device_type = match raw.to_ascii_lowercase().as_str() {
                    "desktop" => DeviceType::Desktop,
                    "android" => DeviceType::Android,
                    other => bail!("invalid --device-type '{other}' (expected desktop|android)"),
                };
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
            "--auto-accept-mb" => {
                args.auto_accept_max_mb = next_val(&mut iter, "--auto-accept-mb")?.parse()?;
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
    println!("Limes Headless CLI Node (Session 5 - lm-core)");
    println!("Usage: cli-node [OPTIONS]");
    println!("  --data-dir <PATH>              Data directory (default: D:\\LimesData\\cli-node)");
    println!("  --name <STRING>                Display name (default: LimesNode)");
    println!("  --department <STRING>          Department name (default: empty)");
    println!("  --device-name <STRING>         Device name (default: CLI-Desktop)");
    println!("  --device-type <desktop|android> Device class (default: desktop)");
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
    println!("  --auto-accept-mb <MB>          Desktop auto-accept file threshold (default: 200)");
    println!("  --chunk-size <BYTES>           File transfer chunk size (default: 1048576)");
    println!("  --oneshot-msg <IP:PORT> <TEXT> Send a single Stream 0x01 text message and exit");
    println!("  --oneshot-file <IP:PORT> <FILE> Send a single Stream 0x02 resumable file and exit");
    println!();
    println!("Subcommands (V1.1-A Signed Release Tooling):");
    println!("  cli-node keygen-release [--out <KEY_JSON_PATH>]");
    println!(
        "  cli-node sign-release --key <HEX_OR_FILE> --file <INSTALLER> --version <X.Y.Z> [--min-version <X.Y.Z>] [--platform <PLATFORM>] [--changelog <TEXT|@FILE>] [--require-official-key] [--out <MANIFEST.rete-release.json>]"
    );
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ReleaseKeyFile {
    publisher_pk_hex: String,
    publisher_sk_hex: String,
}

fn run_keygen_release_subcommand(args: &[String]) -> Result<()> {
    let mut out_path: Option<PathBuf> = None;
    let mut iter = args.iter().cloned();
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "-h" | "--help" => {
                println!("Usage: cli-node keygen-release [--out <KEY_JSON_PATH>]");
                return Ok(());
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_val(&mut iter, "--out")?));
            }
            other => bail!("unknown keygen-release argument: {other}"),
        }
    }

    let kp = ReleasePublisherKeypair::generate();
    let pk_hex = kp.public_key_hex();
    let sk_hex = kp.secret_hex();
    if let Some(path) = out_path {
        let model = ReleaseKeyFile {
            publisher_pk_hex: pk_hex.clone(),
            publisher_sk_hex: (*sk_hex).clone(),
        };
        let content = serde_json::to_string_pretty(&model)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
        println!("[RELEASE-KEY] saved keypair to {}", path.display());
        println!("[RELEASE-KEY] public_key  = {pk_hex}");
    } else {
        println!("publisher_pk_hex = {pk_hex}");
        println!("publisher_sk_hex = {}", *sk_hex);
    }
    Ok(())
}

fn load_publisher_keypair(key_arg: &str) -> Result<ReleasePublisherKeypair> {
    let trimmed = key_arg.trim_start_matches('\u{feff}').trim();
    if trimmed.len() == 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(ReleasePublisherKeypair::from_secret_hex(trimmed)?);
    }
    let path = Path::new(trimmed);
    if !path.is_file() {
        bail!("--key must be a 64-char hex Ed25519 secret seed or an existing key file path");
    }
    let raw = std::fs::read_to_string(path)?;
    let content = raw.trim_start_matches('\u{feff}').trim();
    if content.starts_with('{') {
        let parsed: ReleaseKeyFile = serde_json::from_str(content)?;
        return Ok(ReleasePublisherKeypair::from_secret_hex(
            &parsed.publisher_sk_hex,
        )?);
    }
    Ok(ReleasePublisherKeypair::from_secret_hex(content)?)
}

fn run_sign_release_subcommand(args: &[String]) -> Result<()> {
    let mut key_arg: Option<String> = None;
    let mut file_path: Option<PathBuf> = None;
    let mut version: Option<String> = None;
    let mut min_version = "0.1.0".to_string();
    let mut platform = current_target_platform().to_string();
    let mut changelog = String::new();
    let mut out_path: Option<PathBuf> = None;
    let mut require_official_key = false;

    let mut iter = args.iter().cloned();
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: cli-node sign-release --key <HEX_OR_FILE> --file <INSTALLER> --version <X.Y.Z> [--min-version <X.Y.Z>] [--platform <PLATFORM>] [--changelog <TEXT|@FILE>] [--require-official-key] [--out <MANIFEST.rete-release.json>]"
                );
                return Ok(());
            }
            "--key" => key_arg = Some(next_val(&mut iter, "--key")?),
            "--file" => file_path = Some(PathBuf::from(next_val(&mut iter, "--file")?)),
            "--version" => version = Some(next_val(&mut iter, "--version")?),
            "--min-version" => min_version = next_val(&mut iter, "--min-version")?,
            "--platform" => platform = next_val(&mut iter, "--platform")?,
            "--changelog" => {
                let raw = next_val(&mut iter, "--changelog")?;
                if let Some(p) = raw.strip_prefix('@') {
                    changelog = std::fs::read_to_string(p)?;
                } else {
                    changelog = raw;
                }
            }
            "--require-official-key" => require_official_key = true,
            "--out" => out_path = Some(PathBuf::from(next_val(&mut iter, "--out")?)),
            other => bail!("unknown sign-release argument: {other}"),
        }
    }

    let key_arg = key_arg.ok_or_else(|| anyhow::anyhow!("missing required --key"))?;
    let file_path = file_path.ok_or_else(|| anyhow::anyhow!("missing required --file"))?;
    let version = version.ok_or_else(|| anyhow::anyhow!("missing required --version"))?;
    if !file_path.is_file() {
        bail!("installer file does not exist: {}", file_path.display());
    }

    let kp = load_publisher_keypair(&key_arg)?;
    if require_official_key && !ct_eq_hash(&kp.public_key(), &OFFICIAL_RELEASE_PUBLISHER_PK) {
        bail!(
            "signing key public key ({}) does not match built-in OFFICIAL_RELEASE_PUBLISHER_PK ({})",
            id_to_hex(&kp.public_key()),
            id_to_hex(&OFFICIAL_RELEASE_PUBLISHER_PK),
        );
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let manifest = kp.sign_release_file(
        &file_path,
        version,
        min_version,
        platform,
        changelog,
        now_ms,
    )?;

    let target_out = out_path.unwrap_or_else(|| {
        let stem = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("release");
        file_path.with_file_name(format!("{stem}.rete-release.json"))
    });
    if let Some(parent) = target_out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let json_model = manifest.to_json_model();
    let json_text = serde_json::to_string_pretty(&json_model)?;
    std::fs::write(&target_out, &json_text)?;

    // Self-verify roundtrip immediately.
    let reparsed_model: ReleaseManifestJson = serde_json::from_str(&json_text)?;
    let reparsed = ReleaseManifest::from_json_model(reparsed_model)?;
    let verify_pk = if require_official_key {
        OFFICIAL_RELEASE_PUBLISHER_PK
    } else {
        kp.public_key()
    };
    verify_release_package_file(&reparsed, &file_path, &[verify_pk])?;

    println!("[SIGN-RELEASE] signed & verified successfully:");
    println!("  version      = {}", reparsed.version);
    println!("  platform     = {}", reparsed.target_platform);
    println!("  file_name    = {}", reparsed.file_name);
    println!("  file_size    = {} B", reparsed.file_size);
    println!("  blake3_hash  = {}", id_to_hex(&reparsed.blake3_hash));
    println!("  publisher_pk = {}", id_to_hex(&reparsed.publisher_pk));
    println!("  manifest_out = {}", target_out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simulate_subnet_and_relay_flags() {
        let raw_args = [
            "--name",
            "Bridge-B",
            "--device-type",
            "android",
            "--simulate-subnet",
            "192.168.1.0/24,10.10.0.0/24",
            "--max-relay-mb",
            "15",
            "--max-relay-streams",
            "32",
            "--auto-accept-mb",
            "50",
        ]
        .into_iter()
        .map(String::from);

        let parsed = parse_args(raw_args).unwrap().unwrap();
        assert_eq!(parsed.display_name, "Bridge-B");
        assert_eq!(parsed.device_type, DeviceType::Android);
        assert_eq!(
            parsed.simulate_subnets,
            vec!["192.168.1.0/24", "10.10.0.0/24"]
        );
        assert_eq!(parsed.max_relay_mb_per_sec, 15);
        assert_eq!(parsed.max_relay_streams, 32);
        assert_eq!(parsed.auto_accept_max_mb, 50);
        assert!(parsed.relay_enabled);
    }

    #[test]
    fn keygen_and_sign_release_subcommands_produce_verifiable_manifest() {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = base.join(format!("cli-sign-release-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let key_path = dir.join("publisher-key.json");
        let installer_path = dir.join("Rete_0.2.0_x64-setup.exe");
        let default_manifest_path = dir.join("Rete_0.2.0_x64-setup.rete-release.json");
        std::fs::write(&installer_path, b"FAKE-RETE-INSTALLER-PAYLOAD-V0.2.0").unwrap();

        run_keygen_release_subcommand(&[
            "--out".to_string(),
            key_path.to_string_lossy().into_owned(),
        ])
        .expect("keygen-release");
        assert!(key_path.is_file());

        // Default output path uses `.rete-release.json`.
        run_sign_release_subcommand(&[
            "--key".to_string(),
            key_path.to_string_lossy().into_owned(),
            "--file".to_string(),
            installer_path.to_string_lossy().into_owned(),
            "--version".to_string(),
            "0.2.0".to_string(),
            "--min-version".to_string(),
            "0.1.0".to_string(),
            "--platform".to_string(),
            "windows-x86_64".to_string(),
            "--changelog".to_string(),
            "新增局域网离线更新".to_string(),
        ])
        .expect("sign-release");
        assert!(default_manifest_path.is_file());

        // Random key must be rejected when `--require-official-key` is passed.
        assert!(
            run_sign_release_subcommand(&[
                "--key".to_string(),
                key_path.to_string_lossy().into_owned(),
                "--file".to_string(),
                installer_path.to_string_lossy().into_owned(),
                "--version".to_string(),
                "0.2.0".to_string(),
                "--require-official-key".to_string(),
            ])
            .is_err()
        );

        let kp = load_publisher_keypair(key_path.to_str().unwrap()).unwrap();
        let raw = std::fs::read_to_string(&default_manifest_path).unwrap();
        let model: ReleaseManifestJson = serde_json::from_str(&raw).unwrap();
        let manifest = ReleaseManifest::from_json_model(model).unwrap();
        verify_release_package_file(&manifest, &installer_path, &[kp.public_key()])
            .expect("verify generated manifest");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
