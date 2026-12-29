//! Limes UniFFI bindings layer exposing `lm-core` to native Android Kotlin (`com.limes.android`).
//!
//! Architecture rule (`AGENTS.md`):
//! Kotlin UI contains zero sockets, crypto, or direct SQLite access; every operation crosses
//! [`ReteMobileEngine`] with strongly typed UniFFI records and [`CoreEventListener`] callbacks.

pub mod error;
pub mod types;

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle as ThreadJoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lm_core::{
    BURN_DESTROYED_PLACEHOLDER, BURN_TEXT_PLACEHOLDER, BurnExtra, CoreConfig, CoreEvent, LimesCore,
    MAX_BURN_IMAGE_WIRE_BYTES, SELF_CONV_ID, burn_preview_text, hex_to_id, humanize_share_error,
    id_to_hex, resolve_safe_burn_media_path,
};
use lm_net::RawIpv4Interface;
use lm_proto::{CardActionKind, ClipboardPayload, NudgeAckStatus, PROTO_VERSION, PairingQrPayload};
use lm_storage::{
    ConversationRecord, ConversationType, DraftRecord, MediaQuery, MessageRecord, MessageStatus,
    MessageType, cas_object_path,
};
use serde::Deserialize;
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tracing::warn;

pub use error::FfiError;
pub use types::*;

uniffi::setup_scaffolding!();

/// Compact JSON format produced by Desktop `create_pairing_qr` (`PairingQrCompactPayload`).
#[derive(Debug, Deserialize)]
struct PairingQrCompactPayload {
    v: u16,
    u: String,
    d: String,
    pk: String,
    s: String,
    exp: u64,
    #[serde(default)]
    dir: Vec<String>,
    #[serde(default)]
    br: Vec<String>,
}

/// Returns the wire protocol version exposed across the FFI boundary.
#[uniffi::export]
pub fn ffi_protocol_version() -> u16 {
    lm_core::protocol_version()
}

/// Starts a fresh [`ReteMobileEngine`] backed by a dedicated multi-threaded Tokio runtime and
/// Android-safe defaults (`relay_enabled = false`, `android_auto_accept_max_mb = 20`).
#[uniffi::export]
pub fn start_engine(
    data_dir: String,
    device_name: String,
) -> Result<Arc<ReteMobileEngine>, FfiError> {
    let trimmed_dir = data_dir.trim();
    if trimmed_dir.is_empty() {
        return Err(FfiError::InvalidArgument {
            msg: "data_dir must not be empty".to_string(),
        });
    }
    let clean_name = if device_name.trim().is_empty() {
        "Android".to_string()
    } else {
        device_name.trim().to_string()
    };

    let cfg = CoreConfig::android(PathBuf::from(trimmed_dir), clean_name.clone(), clean_name);
    start_engine_with_config(cfg)
}

fn start_engine_with_config(cfg: CoreConfig) -> Result<Arc<ReteMobileEngine>, FfiError> {
    let runtime = RuntimeBuilder::new_multi_thread()
        .worker_threads(2)
        .thread_name("rete-core")
        .enable_all()
        .build()
        .map_err(|e| FfiError::Internal {
            msg: format!("failed to build tokio runtime: {e}"),
        })?;

    let auto_accept_mb = cfg.file_policy.android_auto_accept_max_mb;
    let core = Arc::new(runtime.block_on(LimesCore::start(cfg))?);

    let listener: Arc<RwLock<Option<Arc<dyn CoreEventListener>>>> = Arc::new(RwLock::new(None));
    let event_pump = Arc::new(EventPump::new(PROGRESS_THROTTLE));
    let dispatch_thread =
        match spawn_event_dispatcher(Arc::clone(&event_pump), Arc::clone(&listener)) {
            Ok(h) => h,
            Err(e) => {
                event_pump.close();
                if let Ok(owned) = Arc::try_unwrap(core) {
                    runtime.block_on(owned.shutdown());
                }
                runtime.shutdown_timeout(Duration::from_secs(1));
                return Err(FfiError::Internal {
                    msg: format!("failed to spawn event dispatcher thread: {e}"),
                });
            }
        };
    let event_task = spawn_event_bridge(&runtime, Arc::clone(&core), Arc::clone(&event_pump));

    Ok(Arc::new(ReteMobileEngine {
        runtime: RwLock::new(Some(runtime)),
        core: RwLock::new(Some(core)),
        listener,
        event_pump,
        dispatch_thread: Mutex::new(Some(dispatch_thread)),
        event_task: Mutex::new(Some(event_task)),
        android_auto_accept_max_mb: auto_accept_mb,
    }))
}

/// Cross-thread-safe mobile engine facade hosting an isolated Tokio runtime and `Arc<LimesCore>`.
#[derive(uniffi::Object)]
pub struct ReteMobileEngine {
    runtime: RwLock<Option<Runtime>>,
    core: RwLock<Option<Arc<LimesCore>>>,
    listener: Arc<RwLock<Option<Arc<dyn CoreEventListener>>>>,
    event_pump: Arc<EventPump>,
    dispatch_thread: Mutex<Option<ThreadJoinHandle<()>>>,
    event_task: Mutex<Option<JoinHandle<()>>>,
    android_auto_accept_max_mb: u64,
}

impl ReteMobileEngine {
    fn core_handle(&self) -> Result<Arc<LimesCore>, FfiError> {
        self.core
            .read()
            .map_err(|_| FfiError::Internal {
                msg: "engine state lock poisoned".to_string(),
            })?
            .clone()
            .ok_or(FfiError::NotRunning)
    }

    fn block_on<F, T>(&self, fut: F) -> Result<T, FfiError>
    where
        F: std::future::Future<Output = Result<T, FfiError>>,
    {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(FfiError::Internal {
                msg: "cannot call blocking FFI method from async runtime thread".to_string(),
            });
        }
        let rt_guard = self.runtime.read().map_err(|_| FfiError::Internal {
            msg: "runtime lock poisoned".to_string(),
        })?;
        let rt = rt_guard.as_ref().ok_or(FfiError::NotRunning)?;
        rt.block_on(fut)
    }
}

#[uniffi::export]
impl ReteMobileEngine {
    // -----------------------------------------------------------------------
    // Event Subscription & Lifecycle
    // -----------------------------------------------------------------------

    /// Registers or replaces the real-time event listener pushed from `lm-core`.
    pub fn set_event_listener(&self, listener: Box<dyn CoreEventListener>) {
        let mut guard = match self.listener.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(Arc::from(listener));
    }

    /// Clears the registered event listener (e.g., when tearing down callbacks).
    pub fn clear_event_listener(&self) {
        let mut guard = match self.listener.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = None;
    }

    /// Returns whether the core engine is currently running.
    pub fn is_running(&self) -> bool {
        self.core.read().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Gracefully stops the event bridge, flushes SQLite WAL, shuts down QUIC/UDP, and drops the runtime.
    pub fn shutdown(&self) {
        {
            let mut l = match self.listener.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *l = None;
        }
        self.event_pump.close();

        let dispatch_opt = {
            let mut guard = match self.dispatch_thread.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.take()
        };
        if let Some(handle) = dispatch_opt
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }

        let event_task_opt = {
            let mut task_guard = match self.event_task.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            task_guard.take()
        };

        let core_opt = {
            let mut guard = match self.core.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.take()
        };

        // Close QUIC/discovery sockets before waiting for `runtime.write()` so any in-flight
        // network FFI call unwinds promptly instead of delaying shutdown until idle timeout.
        if let Some(ref core_arc) = core_opt
            && let Ok(net) = core_arc.net()
        {
            net.stop();
        }

        let rt_opt = {
            let mut guard = match self.runtime.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.take()
        };

        if core_opt.is_none() && rt_opt.is_none() && event_task_opt.is_none() {
            return;
        }

        let finish_shutdown = move || match (core_opt, rt_opt) {
            (Some(core_arc), Some(rt)) => {
                if let Some(handle) = event_task_opt {
                    handle.abort();
                    let _ = rt.block_on(handle);
                }
                let db = core_arc.storage().db().clone();
                match Arc::try_unwrap(core_arc) {
                    Ok(core) => {
                        rt.block_on(core.shutdown());
                        let _ =
                            rt.block_on(rt.spawn_blocking(move || db.checkpoint_wal_truncate()));
                    }
                    Err(shared) => {
                        let _ = rt.block_on(shared.prepare_for_exit());
                        drop(shared);
                    }
                }
                rt.shutdown_timeout(Duration::from_secs(2));
            }
            (None, Some(rt)) => {
                if let Some(handle) = event_task_opt {
                    handle.abort();
                    let _ = rt.block_on(handle);
                }
                rt.shutdown_timeout(Duration::from_secs(1));
            }
            (Some(core_arc), None) => {
                if let Some(handle) = event_task_opt {
                    handle.abort();
                }
                drop(core_arc);
            }
            (None, None) => {
                if let Some(handle) = event_task_opt {
                    handle.abort();
                }
            }
        };

        if tokio::runtime::Handle::try_current().is_ok() {
            if let Ok(joiner) = std::thread::Builder::new()
                .name("rete-shutdown".to_string())
                .spawn(finish_shutdown)
            {
                let _ = joiner.join();
            }
        } else {
            finish_shutdown();
        }
    }

    // -----------------------------------------------------------------------
    // Network & Android Wi-Fi Fallback
    // -----------------------------------------------------------------------

    /// Injects an active Android Wi-Fi IPv4 interface hint used only when OS `getifaddrs()`
    /// returns empty or is blocked by OEM SELinux rules. Passing empty `ip` clears the hint.
    pub fn update_android_wifi_hint(
        &self,
        name: String,
        ip: String,
        netmask: String,
    ) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        let trimmed_ip = ip.trim();
        if trimmed_ip.is_empty() {
            core.set_fallback_nics(Vec::new());
            return Ok(());
        }
        let parsed_ip: Ipv4Addr = trimmed_ip.parse().map_err(|_| FfiError::InvalidArgument {
            msg: format!("invalid IPv4 address: {trimmed_ip}"),
        })?;
        let parsed_mask: Ipv4Addr = if netmask.trim().is_empty() {
            Ipv4Addr::new(255, 255, 255, 0)
        } else {
            netmask
                .trim()
                .parse()
                .map_err(|_| FfiError::InvalidArgument {
                    msg: format!("invalid IPv4 netmask: {netmask}"),
                })?
        };
        let iface_name = if name.trim().is_empty() {
            "wlan0".to_string()
        } else {
            name.trim().to_string()
        };
        core.set_fallback_nics(vec![RawIpv4Interface {
            name: iface_name,
            ip: parsed_ip,
            netmask: parsed_mask,
            broadcast: None,
        }]);
        Ok(())
    }

    /// Triggers immediate discovery rebind, beacon burst (`0s, 1s, 3s`), and route refresh.
    pub fn notify_network_changed(&self) {
        if let Ok(core) = self.core_handle() {
            core.notify_network_change();
        }
    }

    /// Returns a snapshot of bound ports, physical/injected NICs, relay state, and online counts.
    pub fn get_network_status(&self) -> Result<FfiNetworkStatus, FfiError> {
        let core = self.core_handle()?;
        let nic_snap = core.nic_snapshot();
        let routes = core.routes();
        let self_uid = core.user_id();
        let mut online_users = HashSet::new();
        for r in &routes {
            if r.user_id != self_uid {
                online_users.insert(r.user_id);
            }
        }
        let nics = nic_snap
            .nics
            .into_iter()
            .map(|n| FfiNicInfo {
                name: n.name,
                ip: n.ip.to_string(),
                netmask: n.netmask.to_string(),
                prefix_len: n.prefix_len,
            })
            .collect();

        Ok(FfiNetworkStatus {
            quic_port: core.quic_addr().port(),
            discovery_port: core.discovery_addr().port(),
            is_bridge: nic_snap.is_bridge,
            relay_enabled: core.is_relay_enabled(),
            relay_bytes_per_sec: core.relay_bytes_per_sec(),
            network_id: core.network_id(),
            nics,
            online_peer_count: sat_u32(online_users.len()),
            online_device_count: sat_u32(routes.len()),
            android_auto_accept_max_mb: self.android_auto_accept_max_mb,
        })
    }

    /// Directly connects to a peer by IP + QUIC port (L3 VLAN / disabled-broadcast fallback).
    pub fn add_manual_peer(&self, ip: String, port: u16) -> Result<FfiPeerRoute, FfiError> {
        let parsed_ip: IpAddr = ip.trim().parse().map_err(|_| FfiError::InvalidArgument {
            msg: format!("invalid IP address: {ip}"),
        })?;
        if port == 0 {
            return Err(FfiError::InvalidArgument {
                msg: "port must be in 1..=65535".to_string(),
            });
        }
        let addr = SocketAddr::new(parsed_ip, port);
        let core = self.core_handle()?;
        let route = self.block_on(async move { Ok(core.add_manual_peer(addr).await?) })?;
        let (route_kind, route_label) = classify_route(&route.route);
        Ok(FfiPeerRoute {
            user_id: id_to_hex(&route.user_id),
            device_id: id_to_hex(&route.device_id),
            display_name: route.display_name,
            device_name: route.device_name,
            device_type: route.device_type.into(),
            presence: route.presence.into(),
            route_kind,
            route_label,
        })
    }

    /// Sets the team isolation passphrase (`""` = zero-config open LAN).
    pub fn set_network_id(&self, network_id: String) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        core.set_network_id(network_id);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Identity, Presence & Contacts
    // -----------------------------------------------------------------------

    pub fn get_self_profile(&self) -> Result<FfiSelfProfile, FfiError> {
        let core = self.core_handle()?;
        let (display_name, department, status_text, offline_notice, presence) =
            core.local_profile();
        Ok(FfiSelfProfile {
            user_id: id_to_hex(&core.user_id()),
            device_id: id_to_hex(&core.device_id()),
            user_pk_hex: id_to_hex(&core.user_pk()),
            display_name,
            department,
            device_name: core.device_name(),
            device_type: FfiDeviceType::Android,
            presence: presence.into(),
            status_text,
            offline_notice,
            avatar_hash: core.local_avatar_hash(),
            has_master_user_key: core.has_master_user_key(),
            network_id: core.network_id(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            relay_enabled: core.is_relay_enabled(),
            android_auto_accept_max_mb: self.android_auto_accept_max_mb,
        })
    }

    pub fn update_profile(
        &self,
        display_name: Option<String>,
        department: Option<String>,
        status_text: Option<String>,
        offline_notice: Option<String>,
        avatar_bytes: Option<Vec<u8>>,
    ) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            core.update_profile(
                display_name,
                department,
                status_text,
                offline_notice,
                avatar_bytes,
            )
            .await?;
            Ok(())
        })
    }

    pub fn update_avatar(&self, avatar_bytes: Vec<u8>) -> Result<(), FfiError> {
        if avatar_bytes.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "avatar bytes must not be empty; use clear_avatar() to reset".to_string(),
            });
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            core.update_profile(None, None, None, None, Some(avatar_bytes))
                .await?;
            Ok(())
        })
    }

    pub fn clear_avatar(&self) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            core.update_profile(None, None, None, None, Some(Vec::new()))
                .await?;
            Ok(())
        })
    }

    pub fn set_presence(&self, presence: FfiPresenceStatus) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            core.set_presence(presence.into()).await?;
            Ok(())
        })
    }

    pub fn list_peers(&self, include_blocked: bool) -> Result<Vec<FfiPeerInfo>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let records = core.storage().list_peers(include_blocked).await?;
            let routes = core.routes();
            let mut routes_by_uid: HashMap<String, Vec<&lm_net::PeerRoute>> = HashMap::new();
            for r in &routes {
                routes_by_uid
                    .entry(id_to_hex(&r.user_id))
                    .or_default()
                    .push(r);
            }

            let out = records
                .into_iter()
                .map(|p| {
                    let user_routes = routes_by_uid.get(&p.user_id);
                    let device_count = sat_u32(user_routes.map(|v| v.len()).unwrap_or(0));
                    let best = user_routes.and_then(|v| {
                        v.iter()
                            .find(|r| matches!(r.route, lm_net::Route::Direct(_)))
                            .or_else(|| v.first())
                            .copied()
                    });
                    let (is_online, presence, route_kind, route_label) = match best {
                        Some(r) => {
                            let (kind, label) = classify_route(&r.route);
                            (true, r.presence.into(), kind, label)
                        }
                        None => (
                            false,
                            FfiPresenceStatus::Away,
                            FfiRouteKind::Offline,
                            "离线".to_string(),
                        ),
                    };
                    FfiPeerInfo {
                        user_id: p.user_id,
                        display_name: p.display_name,
                        department: p.department,
                        remark: p.remark,
                        status_text: p.status_text,
                        offline_notice: p.offline_notice,
                        avatar_hash: p.avatar_hash,
                        is_blocked: p.is_blocked,
                        is_self: p.is_self,
                        is_online,
                        presence,
                        route_kind,
                        route_label,
                        online_device_count: device_count,
                        updated_at_ms: p.updated_at,
                    }
                })
                .collect();
            Ok(out)
        })
    }

    pub fn set_peer_remark(&self, user_id: String, remark: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        let now_ms = now_unix_ms() as i64;
        self.block_on(async move {
            Ok(core
                .storage()
                .set_peer_remark(user_id, remark, now_ms)
                .await?)
        })
    }

    pub fn set_peer_blocked(&self, user_id: String, blocked: bool) -> Result<(), FfiError> {
        let uid = parse_hex_id(&user_id, "user_id")?;
        let core = self.core_handle()?;
        self.block_on(async move {
            core.set_peer_blocked(uid, blocked).await?;
            Ok(())
        })
    }

    pub fn remove_contact(
        &self,
        user_id: String,
        delete_chat_history: bool,
    ) -> Result<bool, FfiError> {
        let uid = parse_hex_id(&user_id, "user_id")?;
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.remove_contact(uid, delete_chat_history).await?) })
    }

    // -----------------------------------------------------------------------
    // Conversations, Messages, Read Receipts, Reactions & Search
    // -----------------------------------------------------------------------

    pub fn list_peer_routes(&self) -> Result<Vec<FfiPeerRoute>, FfiError> {
        let core = self.core_handle()?;
        let self_did = core.device_id();
        Ok(core
            .routes()
            .into_iter()
            .filter(|r| r.device_id != self_did)
            .map(|route| {
                let (route_kind, route_label) = classify_route(&route.route);
                FfiPeerRoute {
                    user_id: id_to_hex(&route.user_id),
                    device_id: id_to_hex(&route.device_id),
                    display_name: route.display_name,
                    device_name: route.device_name,
                    device_type: route.device_type.into(),
                    presence: route.presence.into(),
                    route_kind,
                    route_label,
                }
            })
            .collect())
    }

    pub fn list_conversations(&self) -> Result<Vec<FfiConversation>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let self_uid_hex = id_to_hex(&core.user_id());
            let list = core.storage().list_conversations().await?;
            let group_avatar_by_conv: HashMap<String, Option<String>> = core
                .storage()
                .list_groups()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|g| (g.conv_id, g.avatar_hash))
                .collect();
            let last_msg_ids: Vec<String> = list
                .iter()
                .filter_map(|conv| conv.last_msg_id.clone())
                .filter(|id| !id.is_empty())
                .collect();
            let last_msgs_by_id = core.storage().get_messages_by_ids(last_msg_ids).await?;
            let mut out = Vec::with_capacity(list.len());
            for conv in list {
                let preview = conv
                    .last_msg_id
                    .as_deref()
                    .and_then(|mid| last_msgs_by_id.get(mid))
                    .map(summarize_message_preview);
                let unread_mention_type =
                    compute_unread_mention_type(&core, &conv, &self_uid_hex).await;
                let avatar_hash = group_avatar_by_conv.get(&conv.conv_id).cloned().flatten();
                let mut item: FfiConversation = conv.into();
                item.avatar_hash = avatar_hash;
                item.last_msg_preview = preview;
                item.unread_mention_type = unread_mention_type;
                out.push(item);
            }
            Ok(out)
        })
    }

    // -----------------------------------------------------------------------
    // Drafts, Conversation Governance & Groups
    // -----------------------------------------------------------------------

    pub fn list_drafts(&self) -> Result<Vec<FfiDraft>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let rows = core.storage().list_all_drafts().await?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
    }

    pub fn get_draft(&self, conv_id: String) -> Result<Option<FfiDraft>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.storage().get_draft(conv_id).await?.map(Into::into)) })
    }

    pub fn save_draft(
        &self,
        conv_id: String,
        content: String,
        reply_to_id: Option<String>,
    ) -> Result<(), FfiError> {
        let clean_conv = conv_id.trim().to_string();
        if clean_conv.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "conv_id must not be empty".to_string(),
            });
        }
        let clean_reply = reply_to_id
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        let core = self.core_handle()?;
        self.block_on(async move {
            if content.trim().is_empty() && clean_reply.is_none() {
                let _ = core.storage().delete_draft(clean_conv).await?;
                return Ok(());
            }
            let now_ms = now_unix_ms() as i64;
            if core
                .storage()
                .get_conversation(clean_conv.clone())
                .await?
                .is_none()
            {
                if clean_conv == SELF_CONV_ID {
                    core.storage()
                        .upsert_conversation(ConversationRecord {
                            conv_id: SELF_CONV_ID.to_string(),
                            conv_type: ConversationType::SelfChat,
                            title: "我的设备（文件传输助手）".to_string(),
                            is_pinned: true,
                            is_muted: false,
                            unread_count: 0,
                            last_msg_id: None,
                            last_msg_at: 0,
                            is_hidden: false,
                        })
                        .await?;
                } else if let Some(uid_hex) = clean_conv.strip_prefix("dm:") {
                    let title = core
                        .storage()
                        .get_peer(uid_hex.to_string())
                        .await?
                        .map(|p| {
                            if !p.remark.trim().is_empty() {
                                p.remark
                            } else if !p.display_name.trim().is_empty() {
                                p.display_name
                            } else {
                                "同事".to_string()
                            }
                        })
                        .unwrap_or_else(|| "同事".to_string());
                    core.storage()
                        .upsert_conversation(ConversationRecord {
                            conv_id: clean_conv.clone(),
                            conv_type: ConversationType::Dm,
                            title,
                            is_pinned: false,
                            is_muted: false,
                            unread_count: 0,
                            last_msg_id: None,
                            last_msg_at: now_ms,
                            is_hidden: false,
                        })
                        .await?;
                } else {
                    return Err(FfiError::InvalidArgument {
                        msg: format!("conversation not found: {clean_conv}"),
                    });
                }
            }
            core.storage()
                .save_draft(DraftRecord {
                    conv_id: clean_conv,
                    content,
                    reply_to_id: clean_reply,
                    updated_at: now_ms,
                })
                .await?;
            Ok(())
        })
    }

    pub fn delete_draft(&self, conv_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.storage().delete_draft(conv_id).await?) })
    }

    pub fn set_conversation_pinned(&self, conv_id: String, pinned: bool) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .storage()
                .set_conversation_pinned(conv_id, pinned)
                .await?)
        })
    }

    pub fn set_conversation_muted(&self, conv_id: String, muted: bool) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            if conv_id == SELF_CONV_ID
                && muted
                && core
                    .storage()
                    .get_conversation(SELF_CONV_ID.to_string())
                    .await?
                    .is_none()
            {
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: SELF_CONV_ID.to_string(),
                        conv_type: ConversationType::SelfChat,
                        title: "我的设备（文件传输助手）".to_string(),
                        is_pinned: true,
                        is_muted: true,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: 0,
                        is_hidden: false,
                    })
                    .await?;
                return Ok(true);
            }
            Ok(core
                .storage()
                .set_conversation_muted(conv_id, muted)
                .await?)
        })
    }

    pub fn hide_conversation(&self, conv_id: String) -> Result<bool, FfiError> {
        if conv_id == SELF_CONV_ID {
            return Err(FfiError::InvalidArgument {
                msg: "文件传输助手会话不可隐藏".to_string(),
            });
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .storage()
                .set_conversation_hidden(conv_id, true)
                .await?)
        })
    }

    pub fn clear_conversation_messages(&self, conv_id: String) -> Result<u32, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let removed = core.clear_conversation_messages(conv_id).await?;
            Ok(sat_u32(removed))
        })
    }

    pub fn delete_conversation(&self, conv_id: String) -> Result<bool, FfiError> {
        if conv_id == SELF_CONV_ID {
            return Err(FfiError::InvalidArgument {
                msg: "文件传输助手会话不可删除".to_string(),
            });
        }
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.delete_conversation(conv_id).await?) })
    }

    pub fn get_group_detail(&self, group_id: String) -> Result<Option<FfiGroupDetail>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { load_group_detail(&core, &group_id).await })
    }

    pub fn create_group(
        &self,
        name: String,
        member_user_ids: Vec<String>,
    ) -> Result<FfiGroupDetail, FfiError> {
        let clean_name = name.trim().to_string();
        if clean_name.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "群名称不能为空".to_string(),
            });
        }
        let mut uids = Vec::with_capacity(member_user_ids.len());
        for raw in member_user_ids {
            uids.push(parse_hex_id(&raw, "member_user_ids[]")?);
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            let created = core.create_group(clean_name, uids).await?;
            load_group_detail(&core, &created.group_id)
                .await?
                .ok_or_else(|| FfiError::Internal {
                    msg: "group created but failed to reload detail".to_string(),
                })
        })
    }

    pub fn update_group_members(
        &self,
        group_id: String,
        add_user_ids: Vec<String>,
        remove_user_ids: Vec<String>,
        new_name: Option<String>,
    ) -> Result<FfiGroupDetail, FfiError> {
        let clean_gid = group_id.trim().to_string();
        if clean_gid.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "group_id must not be empty".to_string(),
            });
        }
        let mut to_add = Vec::with_capacity(add_user_ids.len());
        for raw in add_user_ids {
            to_add.push(parse_hex_id(&raw, "add_user_ids[]")?);
        }
        let mut to_remove = HashSet::with_capacity(remove_user_ids.len());
        for raw in remove_user_ids {
            to_remove.insert(parse_hex_id(&raw, "remove_user_ids[]")?);
        }
        let trimmed_name = new_name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());

        let core = self.core_handle()?;
        self.block_on(async move {
            let Some(existing) = core.storage().get_group(clean_gid.clone()).await? else {
                return Err(FfiError::InvalidArgument {
                    msg: "群聊不存在".to_string(),
                });
            };
            let local_uid = core.user_id();
            if existing.owner_uid != id_to_hex(&local_uid) {
                return Err(FfiError::InvalidArgument {
                    msg: "仅群主可修改群名称或群成员".to_string(),
                });
            }

            let existing_members = core.storage().list_group_members(clean_gid.clone()).await?;
            let mut next_members: Vec<[u8; 32]> = Vec::new();
            let mut seen: HashSet<[u8; 32]> = HashSet::new();
            for m in existing_members {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && (uid == local_uid || !to_remove.contains(&uid))
                    && seen.insert(uid)
                {
                    next_members.push(uid);
                }
            }
            for uid in to_add {
                if seen.insert(uid) {
                    next_members.push(uid);
                }
            }
            if seen.insert(local_uid) {
                next_members.push(local_uid);
            }

            let mut original_conv: Option<ConversationRecord> = None;
            if let Some(ref updated_title) = trimmed_name
                && let Some(mut conv) = core
                    .storage()
                    .get_conversation(existing.conv_id.clone())
                    .await?
                && conv.title != *updated_title
            {
                original_conv = Some(conv.clone());
                conv.title = updated_title.clone();
                core.storage().upsert_conversation(conv).await?;
            }

            if let Err(err) = core
                .update_group_members(clean_gid.clone(), next_members)
                .await
            {
                if let Some(prev) = original_conv {
                    let _ = core.storage().upsert_conversation(prev).await;
                }
                return Err(err.into());
            }

            load_group_detail(&core, &clean_gid)
                .await?
                .ok_or_else(|| FfiError::Internal {
                    msg: "group updated but failed to reload detail".to_string(),
                })
        })
    }

    pub fn update_group_profile(
        &self,
        group_id: String,
        name: Option<String>,
        description: Option<String>,
        avatar_bytes: Option<Vec<u8>>,
        clear_avatar: bool,
    ) -> Result<FfiGroupDetail, FfiError> {
        let clean_gid = group_id.trim().to_string();
        if clean_gid.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "group_id must not be empty".to_string(),
            });
        }
        let avatar_payload = if clear_avatar {
            Some(Vec::new())
        } else if let Some(bytes) = avatar_bytes {
            if bytes.is_empty() {
                Some(Vec::new())
            } else {
                if bytes.len() > 512 * 1024 {
                    return Err(FfiError::InvalidArgument {
                        msg: "群头像图片超过 512 KB 限制，请重新裁剪".to_string(),
                    });
                }
                Some(bytes)
            }
        } else {
            None
        };
        let core = self.core_handle()?;
        self.block_on(async move {
            let _ = core
                .update_group_profile(clean_gid.clone(), name, description, avatar_payload)
                .await?;
            load_group_detail(&core, &clean_gid)
                .await?
                .ok_or_else(|| FfiError::Internal {
                    msg: "group profile updated but failed to reload detail".to_string(),
                })
        })
    }

    pub fn publish_group_announcement(
        &self,
        group_id: String,
        announcement: String,
    ) -> Result<FfiGroupDetail, FfiError> {
        let clean_gid = group_id.trim().to_string();
        if clean_gid.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "group_id must not be empty".to_string(),
            });
        }
        let clean_announcement = announcement.trim().to_string();
        let core = self.core_handle()?;
        self.block_on(async move {
            let _ = core
                .publish_group_announcement(clean_gid.clone(), clean_announcement)
                .await?;
            load_group_detail(&core, &clean_gid)
                .await?
                .ok_or_else(|| FfiError::InvalidArgument {
                    msg: "群聊不存在".to_string(),
                })
        })
    }

    pub fn get_group_message_read_status(
        &self,
        group_id: String,
        msg_id: String,
    ) -> Result<FfiGroupReadStatus, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let st = core.get_group_message_read_status(group_id, msg_id).await?;
            Ok(FfiGroupReadStatus {
                group_id: st.group_id,
                msg_id: st.msg_id,
                read_members: st
                    .read_members
                    .into_iter()
                    .map(|m| FfiGroupReadMember {
                        user_id: m.user_id,
                        read_at_ms: m.read_at,
                    })
                    .collect(),
                unread_user_ids: st.unread_members,
                read_count: sat_u32(st.read_count),
                unread_count: sat_u32(st.unread_count),
                total_target_count: sat_u32(st.total_target_count),
            })
        })
    }

    /// Batch-counts distinct group members (excluding self) who have read receipts for `msg_ids`.
    pub fn list_group_read_counts(
        &self,
        group_id: String,
        msg_ids: Vec<String>,
    ) -> Result<Vec<FfiGroupReadCount>, FfiError> {
        if msg_ids.is_empty() {
            return Ok(Vec::new());
        }
        let clean_gid = group_id.trim().to_string();
        if clean_gid.is_empty() {
            return Ok(Vec::new());
        }
        let core = self.core_handle()?;
        let self_uid_hex = id_to_hex(&core.user_id());
        self.block_on(async move {
            let counts = core
                .storage()
                .count_group_read_receipts_for_messages(clean_gid, msg_ids, self_uid_hex)
                .await?;
            let mut out: Vec<FfiGroupReadCount> = counts
                .into_iter()
                .map(|(msg_id, read_count)| FfiGroupReadCount { msg_id, read_count })
                .collect();
            out.sort_by(|a, b| a.msg_id.cmp(&b.msg_id));
            Ok(out)
        })
    }

    pub fn list_message_reactions(
        &self,
        msg_ids: Vec<String>,
    ) -> Result<Vec<FfiMessageReaction>, FfiError> {
        if msg_ids.is_empty() {
            return Ok(Vec::new());
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            let rows = core.storage().list_reactions_for_messages(msg_ids).await?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
    }

    pub fn submit_card_ack(&self, msg_id: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .submit_card_action(msg_id, CardActionKind::AckConfirm)
                .await?)
        })
    }

    pub fn submit_card_vote(
        &self,
        msg_id: String,
        option_ids: Vec<String>,
    ) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .submit_card_action(msg_id, CardActionKind::PollVote { option_ids })
                .await?)
        })
    }

    pub fn submit_card_jielong(&self, msg_id: String, text: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .submit_card_action(msg_id, CardActionKind::JielongSubmit { text })
                .await?)
        })
    }

    pub fn close_poll_card(&self, msg_id: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .submit_card_action(msg_id, CardActionKind::PollClose)
                .await?)
        })
    }

    pub fn send_ack_notice(
        &self,
        conv_id: String,
        title: String,
        body: String,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core
                .send_ack_notice(conv_id, title, body, reply_to_id)
                .await?;
            Ok(map_send_report(report))
        })
    }

    pub fn send_poll_card(
        &self,
        conv_id: String,
        mode: FfiPollMode,
        title: String,
        description: String,
        options: Vec<String>,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core
                .send_poll_card(
                    conv_id,
                    mode.into(),
                    title,
                    description,
                    options,
                    reply_to_id,
                )
                .await?;
            Ok(map_send_report(report))
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_signup_raffle_card(
        &self,
        conv_id: String,
        title: String,
        description: String,
        sub_mode: FfiRaffleSubMode,
        draw_count: u16,
        group_count: u16,
        max_participants: Option<u16>,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core
                .send_signup_raffle_card(
                    conv_id,
                    title,
                    description,
                    sub_mode.into(),
                    draw_count,
                    group_count,
                    max_participants,
                    reply_to_id,
                )
                .await?;
            Ok(map_send_report(report))
        })
    }

    pub fn send_blind_box_raffle_card(
        &self,
        conv_id: String,
        title: String,
        description: String,
        pool: Vec<String>,
        reveal_mode: FfiBlindBoxRevealMode,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core
                .send_blind_box_raffle_card(
                    conv_id,
                    title,
                    description,
                    pool,
                    reveal_mode.into(),
                    reply_to_id,
                )
                .await?;
            Ok(map_send_report(report))
        })
    }

    pub fn finalize_signup_raffle(&self, msg_id: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let json = core.finalize_signup_raffle(msg_id.clone()).await?;
            Ok(enrich_raffle_extra_json_for_ffi(&msg_id, json))
        })
    }

    pub fn reveal_blind_box_raffle(&self, msg_id: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.reveal_blind_box_raffle(msg_id).await?) })
    }

    pub fn join_signup_raffle(&self, msg_id: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let json = core.join_signup_raffle(msg_id.clone()).await?;
            Ok(enrich_raffle_extra_json_for_ffi(&msg_id, json))
        })
    }

    pub fn draw_blind_box_lot(&self, msg_id: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.draw_blind_box_lot(msg_id).await?) })
    }

    pub fn resolve_cas_file_path(&self, hash_hex: String) -> Result<Option<String>, FfiError> {
        let core = self.core_handle()?;
        let cas_dir = core.storage().layout().cas_dir();
        let Ok(path) = cas_object_path(&cas_dir, hash_hex.trim()) else {
            return Ok(None);
        };
        if path.is_file() {
            Ok(Some(path.to_string_lossy().into_owned()))
        } else {
            Ok(None)
        }
    }

    /// Lists messages in `conv_id` ordered oldest-to-newest. `before_seq` maps to the
    /// millisecond timestamp cursor (`created_at_ms`) for pagination.
    pub fn get_messages(
        &self,
        conv_id: String,
        limit: u32,
        before_seq: Option<i64>,
    ) -> Result<Vec<FfiMessage>, FfiError> {
        let core = self.core_handle()?;
        let capped = (limit as usize).clamp(1, 500);
        self.block_on(async move {
            let self_uid_hex = id_to_hex(&core.user_id());
            let mut list = core
                .storage()
                .list_messages(conv_id, before_seq, capped)
                .await?;
            list.sort_by(|a, b| {
                a.effective_sort_ts()
                    .cmp(&b.effective_sort_ts())
                    .then_with(|| a.msg_id.cmp(&b.msg_id))
            });
            Ok(list
                .into_iter()
                .map(|m| enrich_message_for_ffi(m, &self_uid_hex).into())
                .collect())
        })
    }

    /// Sends a text message to `self`, `dm:<user_id_hex>`, or `grp:<group_id>`.
    pub fn send_text(
        &self,
        conv_id: String,
        text: String,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = if conv_id == SELF_CONV_ID {
                core.send_self_note(text, reply_to_id).await?
            } else if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
                let uid = parse_hex_id(uid_hex, "dm peer user_id")?;
                core.send_direct_message(uid, text, reply_to_id).await?
            } else if let Some(gid) = conv_id.strip_prefix("grp:") {
                core.send_group_message(gid.to_string(), text, reply_to_id, Vec::new(), false)
                    .await?
            } else {
                return Err(FfiError::InvalidArgument {
                    msg: format!("unsupported conversation id: {conv_id}"),
                });
            };
            Ok(map_send_report(report))
        })
    }

    /// Sends a group text message with optional `@` mentions and `@所有人` metadata.
    pub fn send_group_text(
        &self,
        group_id: String,
        text: String,
        reply_to_id: Option<String>,
        mentions: Vec<String>,
        mention_all: bool,
    ) -> Result<FfiSendResult, FfiError> {
        let clean_gid = group_id.trim().to_string();
        if clean_gid.is_empty() {
            return Err(FfiError::InvalidArgument {
                msg: "group_id must not be empty".to_string(),
            });
        }
        let mut mention_uids = Vec::with_capacity(mentions.len());
        for raw in mentions {
            mention_uids.push(parse_hex_id(&raw, "mentions[]")?);
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core
                .send_group_message(clean_gid, text, reply_to_id, mention_uids, mention_all)
                .await?;
            Ok(map_send_report(report))
        })
    }

    /// Sends a burn-after-reading text message strictly to a non-self DM peer.
    pub fn send_burn_text_message(
        &self,
        target_user_id: String,
        text: String,
        ttl_secs: u32,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let uid = parse_hex_id(&target_user_id, "target_user_id")?;
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core
                .send_burn_text_to_user(uid, text, ttl_secs, reply_to_id)
                .await?;
            Ok(map_send_report(report))
        })
    }

    /// Sends a burn-after-reading image message from a pre-compressed staging file (`<= 2.5 MiB`).
    pub fn send_burn_image_message(
        &self,
        target_user_id: String,
        file_path: String,
        ttl_secs: u32,
        reply_to_id: Option<String>,
    ) -> Result<FfiSendResult, FfiError> {
        let uid = parse_hex_id(&target_user_id, "target_user_id")?;
        let src = PathBuf::from(file_path.trim());
        let core = self.core_handle()?;
        self.block_on(async move {
            let meta = tokio::fs::metadata(&src)
                .await
                .map_err(|_| FfiError::InvalidArgument {
                    msg: "未找到指定的图片文件".to_string(),
                })?;
            if !meta.is_file() {
                return Err(FfiError::InvalidArgument {
                    msg: "阅后即焚仅支持发送单张图片文件".to_string(),
                });
            }
            if meta.len() == 0 {
                return Err(FfiError::InvalidArgument {
                    msg: "图片文件内容为空".to_string(),
                });
            }
            if meta.len() as usize > MAX_BURN_IMAGE_WIRE_BYTES {
                return Err(FfiError::InvalidArgument {
                    msg: "阅后即焚图片压缩后仍超过传输上限（2.5 MB），请选择更小的图片".to_string(),
                });
            }
            let report = core
                .send_burn_image_to_user(uid, src, ttl_secs, reply_to_id)
                .await?;
            Ok(map_send_report(report))
        })
    }

    /// Reveals a received burn-after-reading message and atomically returns its sanitized
    /// `content` and `extra_json` (preventing placeholder flicker and supporting history browse).
    pub fn reveal_burn_message(&self, msg_id: String) -> Result<FfiRevealBurnResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let extra_json = core.reveal_burn_message(msg_id.clone()).await?;
            let self_uid_hex = id_to_hex(&core.user_id());
            if let Some(msg) = core.storage().get_message(msg_id).await? {
                let sanitized = sanitize_burn_message_for_ffi(msg, &self_uid_hex);
                let safe_extra = sanitized
                    .extra_json
                    .unwrap_or_else(|| sanitize_burn_extra_json_for_ffi(&extra_json, false));
                Ok(FfiRevealBurnResult {
                    content: sanitized.content,
                    extra_json: safe_extra,
                })
            } else {
                Ok(FfiRevealBurnResult {
                    content: BURN_DESTROYED_PLACEHOLDER.to_string(),
                    extra_json: sanitize_burn_extra_json_for_ffi(&extra_json, true),
                })
            }
        })
    }

    /// Immediately destroys a burn-after-reading message (local wipe + `burn_media/` deletion).
    pub fn burn_message_now(&self, msg_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.burn_message_now(msg_id).await?) })
    }

    /// Reads raw burn image bytes into memory without writing any shared cache or `FileProvider` path.
    pub fn read_burn_image(&self, msg_id: String) -> Result<FfiBurnImageData, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let msg = core
                .storage()
                .get_message(msg_id.clone())
                .await?
                .ok_or_else(|| FfiError::InvalidArgument {
                    msg: "未找到该阅后即焚图片".to_string(),
                })?;
            let burn = msg
                .extra_json
                .as_deref()
                .and_then(BurnExtra::parse)
                .ok_or_else(|| FfiError::InvalidArgument {
                    msg: "目标消息不是阅后即焚图片".to_string(),
                })?;
            if burn.burned {
                return Err(FfiError::InvalidArgument {
                    msg: "该阅后即焚图片已销毁".to_string(),
                });
            }
            let now_ms = now_unix_ms() as i64;
            if burn.is_expired_at(now_ms) {
                let _ = core.burn_message_now(msg_id).await;
                return Err(FfiError::InvalidArgument {
                    msg: "该阅后即焚图片已销毁".to_string(),
                });
            }
            let self_uid_hex = id_to_hex(&core.user_id());
            if !msg.sender_uid.eq_ignore_ascii_case(&self_uid_hex) && burn.revealed_at_ms.is_none()
            {
                return Err(FfiError::InvalidArgument {
                    msg: "请先点击查看后再加载阅后即焚图片".to_string(),
                });
            }
            let media_file =
                burn.media_file
                    .as_deref()
                    .ok_or_else(|| FfiError::InvalidArgument {
                        msg: "阅后即焚图片文件已不存在".to_string(),
                    })?;
            let burn_dir = core.storage().layout().burn_media_dir();
            let path = resolve_safe_burn_media_path(&burn_dir, media_file).ok_or_else(|| {
                FfiError::InvalidArgument {
                    msg: "无效的阅后即焚图片路径".to_string(),
                }
            })?;
            if !path.is_file() {
                return Err(FfiError::InvalidArgument {
                    msg: "阅后即焚图片已被销毁或删除".to_string(),
                });
            }
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(|e| FfiError::Storage {
                    msg: format!("读取阅后即焚图片失败: {e}"),
                })?;
            let mime = burn
                .media_mime
                .as_deref()
                .filter(|m| m.starts_with("image/"))
                .unwrap_or("image/png")
                .to_string();
            Ok(FfiBurnImageData { mime, bytes })
        })
    }

    /// Group-less batch broadcast of a text message to multiple colleagues' DM conversations.
    pub fn broadcast_text_message(
        &self,
        target_user_ids: Vec<String>,
        text: String,
    ) -> Result<FfiBroadcastReport, FfiError> {
        let mut parsed = Vec::with_capacity(target_user_ids.len());
        for raw in target_user_ids {
            parsed.push(parse_hex_id(&raw, "target_user_ids[]")?);
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core.broadcast_text_message(parsed, text).await?;
            Ok(map_broadcast_report(report))
        })
    }

    /// Group-less batch broadcast of a local file to multiple colleagues' DM conversations.
    pub fn broadcast_file(
        &self,
        target_user_ids: Vec<String>,
        file_path: String,
    ) -> Result<FfiBroadcastReport, FfiError> {
        let mut parsed = Vec::with_capacity(target_user_ids.len());
        for raw in target_user_ids {
            parsed.push(parse_hex_id(&raw, "target_user_ids[]")?);
        }
        let path = PathBuf::from(file_path.trim());
        let core = self.core_handle()?;
        self.block_on(async move {
            let report = core.broadcast_file(parsed, path).await?;
            Ok(map_broadcast_report(report))
        })
    }

    pub fn send_nudge(
        &self,
        target_user_id: String,
        conv_id: Option<String>,
        message: String,
    ) -> Result<FfiNudgeAck, FfiError> {
        let uid = parse_hex_id(&target_user_id, "target_user_id")?;
        let core = self.core_handle()?;
        self.block_on(async move {
            let ack = core.send_nudge(uid, conv_id, message).await?;
            let status = match ack.status {
                NudgeAckStatus::Delivered => "delivered",
                NudgeAckStatus::SilencedByPresence => "silenced_by_presence",
                NudgeAckStatus::RateLimited => "rate_limited",
                NudgeAckStatus::Disabled => "disabled",
                NudgeAckStatus::Blocked => "blocked",
            }
            .to_string();
            Ok(FfiNudgeAck {
                nudge_id: ack.nudge_id,
                status,
                retry_after_secs: ack.retry_after_secs,
                acked_at_ms: ack.acked_at_ms,
            })
        })
    }

    /// Clears conversation unread count and sends read receipts for recent peer messages.
    pub fn mark_conversation_read(&self, conv_id: String) -> Result<u32, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let self_uid_hex = id_to_hex(&core.user_id());
            let msgs = core
                .storage()
                .list_messages(conv_id.clone(), None, 100)
                .await?;
            let unread_msg_ids: Vec<String> = msgs
                .into_iter()
                .filter(|m| m.sender_uid != self_uid_hex && m.status != MessageStatus::Read)
                .map(|m| m.msg_id)
                .collect();
            let count = core.mark_messages_read(conv_id, unread_msg_ids).await?;
            Ok(sat_u32(count))
        })
    }

    pub fn get_message_read_receipts(
        &self,
        msg_id: String,
    ) -> Result<Vec<FfiReadReceipt>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let rows = core.get_message_read_receipts(msg_id).await?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
    }

    pub fn recall_message(&self, msg_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.recall_message(msg_id).await?) })
    }

    pub fn delete_message(&self, msg_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.delete_message(msg_id).await?) })
    }

    pub fn toggle_reaction(
        &self,
        msg_id: String,
        emoji: String,
    ) -> Result<FfiMessageReaction, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let rec = core.toggle_message_reaction(msg_id, emoji).await?;
            Ok(rec.into())
        })
    }

    pub fn search_messages(
        &self,
        query: String,
        conv_id: Option<String>,
        limit: u32,
    ) -> Result<Vec<FfiMessage>, FfiError> {
        let core = self.core_handle()?;
        let capped = (limit as usize).clamp(1, 200);
        self.block_on(async move {
            let self_uid_hex = id_to_hex(&core.user_id());
            let hits = core
                .storage()
                .search_messages(query, conv_id, capped, 0)
                .await?;
            Ok(hits
                .into_iter()
                .map(|h| enrich_message_for_ffi(h.message, &self_uid_hex).into())
                .collect())
        })
    }

    // -----------------------------------------------------------------------
    // File Transfers & On-Demand Pull (>20MB protection)
    // -----------------------------------------------------------------------

    /// Enqueues a file located at a real filesystem path (copied from Android `ContentResolver`
    /// into app cache dir by Kotlin) to `self`, `dm:<user_id_hex>`, or `grp:<group_id>`.
    /// When `self` has no online peer devices, falls back to local-only self file recording.
    pub fn send_file(
        &self,
        conv_id: String,
        file_path: String,
    ) -> Result<FfiQueuedTransfer, FfiError> {
        enum SendFileTarget {
            SelfChat,
            Dm([u8; 32]),
            Group(String),
        }

        let core = self.core_handle()?;
        let target = if conv_id == SELF_CONV_ID {
            SendFileTarget::SelfChat
        } else if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            SendFileTarget::Dm(parse_hex_id(uid_hex, "dm peer user_id")?)
        } else if let Some(gid) = conv_id.strip_prefix("grp:") {
            if gid.trim().is_empty() {
                return Err(FfiError::InvalidArgument {
                    msg: "group id must not be empty".to_string(),
                });
            }
            SendFileTarget::Group(gid.to_string())
        } else {
            return Err(FfiError::InvalidArgument {
                msg: format!("unsupported file target conversation: {conv_id}"),
            });
        };
        let path = PathBuf::from(file_path.trim());
        self.block_on(async move {
            let q = match target {
                SendFileTarget::SelfChat => {
                    match core.enqueue_file_send(core.user_id(), path.clone()).await {
                        Ok(info) => info,
                        Err(lm_core::CoreError::PeerOffline) => {
                            core.enqueue_local_only_self_file(path).await?
                        }
                        Err(err) => return Err(err.into()),
                    }
                }
                SendFileTarget::Dm(target_uid) => core.enqueue_file_send(target_uid, path).await?,
                SendFileTarget::Group(group_id) => {
                    core.enqueue_group_file_send(group_id, path).await?
                }
            };
            Ok(FfiQueuedTransfer {
                transfer_id: q.transfer_id,
                msg_id: q.msg_id,
                file_name: q.file_name,
                rel_path: q.rel_path,
                total_size: q.total_size,
            })
        })
    }

    pub fn list_transfers(&self) -> Result<Vec<FfiTransfer>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let rows = core.storage().list_all_file_transfers_with_conv().await?;
            Ok(rows
                .into_iter()
                .map(|(rec, conv_id)| FfiTransfer::from_record(rec, conv_id))
                .collect())
        })
    }

    /// Lists every file transfer row belonging to `conv_id`, ignoring `hidden_in_center`, so chat
    /// image/file bubbles stay functional after Transfer Center history is cleared.
    pub fn list_transfers_for_conversation(
        &self,
        conv_id: String,
    ) -> Result<Vec<FfiTransfer>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let rows = core
                .storage()
                .list_file_transfers_for_conversation(conv_id.clone())
                .await?;
            Ok(rows
                .into_iter()
                .map(|rec| FfiTransfer::from_record(rec, Some(conv_id.clone())))
                .collect())
        })
    }

    /// Lists distinct outgoing `local_path` entries protected from cache eviction (ignoring
    /// `hidden_in_center`) within `retention_days` (clamped to at least 1 day).
    pub fn list_protected_outgoing_paths(
        &self,
        retention_days: u32,
    ) -> Result<Vec<String>, FfiError> {
        let core = self.core_handle()?;
        let days = i64::from(retention_days.max(1));
        let now_ms = i64::try_from(now_unix_ms()).unwrap_or(i64::MAX);
        let cutoff_ms = now_ms.saturating_sub(days.saturating_mul(86_400_000));
        self.block_on(async move {
            Ok(core
                .storage()
                .list_protected_outgoing_paths(cutoff_ms)
                .await?)
        })
    }

    /// Approves an incoming file transfer (`pending_manual`, e.g., >20MB card) or resumes a
    /// `Paused`/`Failed` incoming transfer. If the initial Stream `0x02` is still open, accepts
    /// inline; otherwise authorizes `<save_dir>/<sanitized_file_name>` and sends
    /// `ControlFrame::FilePullRequest` to the original sender to re-stream (with `.part` resume).
    pub fn accept_incoming_file(
        &self,
        transfer_id: String,
        save_dir: Option<String>,
    ) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        let save_dir_path = save_dir
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .map(PathBuf::from);
        self.block_on(async move {
            core.request_incoming_file(transfer_id, save_dir_path)
                .await?;
            Ok(())
        })
    }

    pub fn reject_incoming_file(&self, transfer_id: String) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            match core.reject_pending_transfer(transfer_id.clone()).await {
                Ok(()) => Ok(()),
                Err(lm_core::CoreError::TransferNotFound(_)) => {
                    if let Some(rec) = core
                        .storage()
                        .get_file_transfer(transfer_id.clone())
                        .await?
                        && !rec.state.is_ended()
                    {
                        let _ = core.cancel_transfer(transfer_id).await?;
                    }
                    Ok(())
                }
                Err(err) => Err(err.into()),
            }
        })
    }

    /// Cooperatively pauses an active/queued transfer, preserving `.part` and `chunk_bitmap`.
    pub fn pause_transfer(&self, transfer_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.pause_transfer(transfer_id).await?) })
    }

    /// Resumes a paused/failed transfer (re-enqueuing sends or sending `FilePullRequest` for receives).
    pub fn resume_transfer(&self, transfer_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.resume_transfer(transfer_id).await?) })
    }

    pub fn cancel_transfer(&self, transfer_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.cancel_transfer(transfer_id).await?) })
    }

    pub fn delete_transfer_record(&self, transfer_id: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.delete_transfer_record(transfer_id).await?) })
    }

    pub fn clear_transfer_records(&self, scope: FfiTransferCleanupScope) -> Result<u32, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let removed = core.clear_transfer_records(scope.into()).await?;
            Ok(sat_u32(removed))
        })
    }

    // -----------------------------------------------------------------------
    // Single-Conversation Media Wall & Calendar Jump
    // -----------------------------------------------------------------------

    pub fn query_conversation_media(
        &self,
        conv_id: String,
        kind_filter: FfiMediaKindFilter,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<FfiMediaItem>, FfiError> {
        let core = self.core_handle()?;
        let capped_limit = (limit as usize).clamp(1, 200);
        let safe_offset = offset as usize;
        self.block_on(async move {
            let rows = core
                .storage()
                .query_media_transfers(MediaQuery {
                    conv_id: Some(conv_id),
                    media_kind: kind_filter.into(),
                    query: None,
                    sender_uid: None,
                    start_ts_ms: None,
                    end_ts_ms_exclusive: None,
                    limit: capped_limit,
                    offset: safe_offset,
                })
                .await?;
            Ok(rows.into_iter().map(Into::into).collect())
        })
    }

    pub fn list_active_dates_in_month(
        &self,
        conv_id: String,
        year: i32,
        month: u32,
        tz_offset_minutes: i32,
    ) -> Result<Vec<u32>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            Ok(core
                .storage()
                .list_active_dates_in_month(conv_id, year, month, tz_offset_minutes)
                .await?)
        })
    }

    pub fn get_messages_around(
        &self,
        conv_id: String,
        anchor_ts_ms: i64,
        before_limit: u32,
        after_limit: u32,
    ) -> Result<Vec<FfiMessage>, FfiError> {
        let core = self.core_handle()?;
        let before_capped = (before_limit as usize).clamp(0, 200);
        let after_capped = (after_limit as usize).clamp(0, 200);
        self.block_on(async move {
            let self_uid_hex = id_to_hex(&core.user_id());
            let rows = core
                .storage()
                .list_messages_around(conv_id, anchor_ts_ms, before_capped, after_capped)
                .await?;
            Ok(rows
                .into_iter()
                .map(|m| enrich_message_for_ffi(m, &self_uid_hex).into())
                .collect())
        })
    }

    // -----------------------------------------------------------------------
    // Same-Account QR Pairing, Own Devices & Clipboard
    // -----------------------------------------------------------------------

    pub fn parse_pairing_qr(&self, payload: String) -> Result<FfiPairingQrInfo, FfiError> {
        let qr = decode_pairing_qr(&payload)?;
        let now_ms = now_unix_ms();
        Ok(FfiPairingQrInfo {
            proto_version: qr.proto_version,
            user_id: id_to_hex(&qr.user_id),
            device_id: id_to_hex(&qr.device_id),
            direct_addrs: qr.direct_addrs,
            bridge_addrs: qr.bridge_addrs,
            expires_at_ms: qr.expires_at_ms,
            is_expired: now_ms > qr.expires_at_ms,
        })
    }

    pub fn confirm_pairing(&self, payload: String) -> Result<FfiPairingResult, FfiError> {
        let qr = decode_pairing_qr(&payload)?;
        let core = self.core_handle()?;
        self.block_on(async move {
            let resp = tokio::time::timeout(Duration::from_secs(20), core.pair_with_qr(&qr))
                .await
                .map_err(|_| FfiError::Pairing {
                    msg: "pairing request timed out".to_string(),
                })??;
            Ok(FfiPairingResult {
                user_id: id_to_hex(&qr.user_id),
                display_name: resp.display_name,
                department: resp.department,
                device_name: resp.device_cert.device_name,
            })
        })
    }

    pub fn list_own_devices(&self) -> Result<Vec<FfiOwnDevice>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let uid_hex = id_to_hex(&core.user_id());
            let self_did_hex = id_to_hex(&core.device_id());
            let records = core.storage().list_devices_for_user(uid_hex).await?;
            let route_by_did: HashMap<String, String> = core
                .routes()
                .into_iter()
                .map(|r| (id_to_hex(&r.device_id), classify_route(&r.route).1))
                .collect();

            Ok(records
                .into_iter()
                .map(|d| {
                    let is_current = d.device_id == self_did_hex;
                    let route_label = if is_current {
                        "本机".to_string()
                    } else {
                        route_by_did
                            .get(&d.device_id)
                            .cloned()
                            .unwrap_or_else(|| "离线".to_string())
                    };
                    let is_online = is_current || route_by_did.contains_key(&d.device_id);
                    FfiOwnDevice::from_record(d, is_current, is_online, route_label)
                })
                .collect())
        })
    }

    pub fn revoke_device(&self, device_id: String) -> Result<bool, FfiError> {
        let did = parse_hex_id(&device_id, "device_id")?;
        let core = self.core_handle()?;
        self.block_on(async move {
            core.revoke_device(did).await?;
            Ok(true)
        })
    }

    pub fn get_multi_device_file_policy(&self) -> Result<FfiMultiDeviceFilePolicy, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let policy = core.get_multi_device_file_policy();
            let effective_primary = core.effective_primary_device_id().await;
            Ok(build_ffi_multi_device_policy(&policy, effective_primary))
        })
    }

    pub fn update_multi_device_file_policy(
        &self,
        mode: FfiMultiDeviceFileMode,
        primary_device_id: Option<String>,
        per_device_auto_receive: Vec<FfiDeviceAutoReceiveRule>,
    ) -> Result<FfiMultiDeviceFilePolicy, FfiError> {
        let primary_did = match primary_device_id {
            Some(ref raw) if !raw.trim().is_empty() => {
                Some(parse_hex_id(raw.trim(), "primary_device_id")?)
            }
            _ => None,
        };
        let mut overrides = std::collections::BTreeMap::new();
        for rule in per_device_auto_receive {
            let did = parse_hex_id(rule.device_id.trim(), "per_device_auto_receive.device_id")?;
            overrides.insert(did, rule.enabled);
        }
        let core = self.core_handle()?;
        self.block_on(async move {
            let updated = core
                .update_multi_device_file_policy(mode.into(), primary_did, overrides)
                .await?;
            let effective_primary = core.effective_primary_device_id().await;
            Ok(build_ffi_multi_device_policy(&updated, effective_primary))
        })
    }

    pub fn push_clipboard_text(&self, text: String) -> Result<u32, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let sent = core.sync_clipboard(ClipboardPayload::Text(text)).await?;
            Ok(sat_u32(sent))
        })
    }

    // -----------------------------------------------------------------------
    // App Lock (Offline Argon2id PIN + 24-Char Recovery Code)
    // -----------------------------------------------------------------------

    pub fn get_app_lock_status(&self) -> Result<FfiAppLockStatus, FfiError> {
        let core = self.core_handle()?;
        let st = core.app_lock_status();
        Ok(FfiAppLockStatus {
            enabled: st.enabled,
            locked: st.locked,
        })
    }

    pub fn set_app_lock_pin(&self, pin: String) -> Result<String, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let recovery = core.setup_app_lock(pin).await?;
            Ok(recovery.to_string())
        })
    }

    pub fn verify_app_lock_pin(&self, pin: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.unlock_app(pin).await?) })
    }

    pub fn lock_app(&self) -> Result<(), FfiError> {
        let core = self.core_handle()?;
        core.lock_app()?;
        Ok(())
    }

    pub fn disable_app_lock_pin(&self, pin: String) -> Result<bool, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move { Ok(core.disable_app_lock(pin).await?) })
    }

    pub fn reset_app_lock_with_recovery(
        &self,
        recovery_code: String,
        new_pin: Option<String>,
    ) -> Result<FfiAppLockResetResult, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let res = core
                .reset_app_lock_with_recovery_code(recovery_code, new_pin)
                .await?;
            Ok(FfiAppLockResetResult {
                valid: res.valid,
                new_recovery_code: res.new_recovery_code.map(|c| c.to_string()),
            })
        })
    }

    // -----------------------------------------------------------------------
    // Read-Only Shared Cabinets (Remote Browse & Pull)
    // -----------------------------------------------------------------------

    pub fn list_remote_share_cabinets(&self) -> Result<Vec<FfiRemoteShareCabinet>, FfiError> {
        let core = self.core_handle()?;
        Ok(core
            .list_remote_share_cabinets()
            .into_iter()
            .map(map_remote_cabinet)
            .collect())
    }

    pub fn discover_remote_share_cabinets(&self) -> Result<Vec<FfiRemoteShareCabinet>, FfiError> {
        let core = self.core_handle()?;
        self.block_on(async move {
            let list = core.discover_remote_share_cabinets().await?;
            Ok(list.into_iter().map(map_remote_cabinet).collect())
        })
    }

    pub fn browse_remote_share(
        &self,
        peer_device_id: String,
        share_id: String,
        rel_path: String,
        passcode: Option<String>,
    ) -> Result<FfiShareListResponse, FfiError> {
        let did = parse_hex_id(&peer_device_id, "peer_device_id")?;
        let core = self.core_handle()?;
        self.block_on(async move {
            let resp = core
                .browse_remote_share_dir(did, share_id, rel_path, passcode)
                .await?;
            Ok(FfiShareListResponse {
                share_id: resp.share_id,
                rel_path: resp.rel_path,
                entries: resp
                    .entries
                    .into_iter()
                    .map(|e| FfiShareEntry {
                        name: e.name,
                        rel_path: e.rel_path,
                        is_dir: e.is_dir,
                        size: e.size,
                        modified_at_ms: e.modified_at_ms,
                    })
                    .collect(),
                truncated: resp.truncated,
                error: resp
                    .error
                    .map(|code| humanize_share_error(code).to_string()),
            })
        })
    }

    pub fn pull_from_remote_share(
        &self,
        peer_device_id: String,
        share_id: String,
        rel_path: String,
        passcode: Option<String>,
    ) -> Result<FfiSharePullStart, FfiError> {
        let did = parse_hex_id(&peer_device_id, "peer_device_id")?;
        let core = self.core_handle()?;
        self.block_on(async move {
            let res = core
                .pull_remote_share_file(did, share_id, rel_path, passcode)
                .await?;
            Ok(FfiSharePullStart {
                transfer_id: res.transfer_id,
                file_name: res.file_name,
                file_size: res.file_size,
            })
        })
    }
}

impl Drop for ReteMobileEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Minimum interval between consecutive non-terminal `FileTransferProgress` callbacks per
/// `transfer_id` pushed across JNI to Kotlin.
const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);

/// Hard upper bound on queued discrete events awaiting delivery to Kotlin to prevent unbounded
/// memory growth during event storms; overflow is folded into a single `EventsLagged` event.
const MAX_DISCRETE_EVENTS: usize = 1024;

struct EventPumpState {
    closed: bool,
    discrete: VecDeque<FfiCoreEvent>,
    pending_progress: HashMap<String, FfiCoreEvent>,
    progress_order: VecDeque<String>,
    last_progress_sent: HashMap<String, Instant>,
}

struct EventPump {
    throttle: Duration,
    state: Mutex<EventPumpState>,
    cv: Condvar,
}

impl EventPump {
    fn new(throttle: Duration) -> Self {
        Self {
            throttle,
            state: Mutex::new(EventPumpState {
                closed: false,
                discrete: VecDeque::new(),
                pending_progress: HashMap::new(),
                progress_order: VecDeque::new(),
                last_progress_sent: HashMap::new(),
            }),
            cv: Condvar::new(),
        }
    }

    fn record_lagged_locked(st: &mut EventPumpState, skipped: u64) {
        if skipped == 0 {
            return;
        }
        if let Some(FfiCoreEvent::EventsLagged { skipped: acc }) = st
            .discrete
            .iter_mut()
            .find(|e| matches!(e, FfiCoreEvent::EventsLagged { .. }))
        {
            *acc = acc.saturating_add(skipped);
            return;
        }
        let mut total_skipped = skipped;
        if st.discrete.len() >= MAX_DISCRETE_EVENTS
            && let Some(idx) = st
                .discrete
                .iter()
                .position(|e| !matches!(e, FfiCoreEvent::EventsLagged { .. }))
        {
            let _ = st.discrete.remove(idx);
            total_skipped = total_skipped.saturating_add(1);
        }
        st.discrete.push_back(FfiCoreEvent::EventsLagged {
            skipped: total_skipped,
        });
    }

    fn push_discrete_locked(st: &mut EventPumpState, ev: FfiCoreEvent) {
        if let FfiCoreEvent::EventsLagged { skipped } = ev {
            Self::record_lagged_locked(st, skipped);
            return;
        }
        if st.discrete.len() >= MAX_DISCRETE_EVENTS {
            let has_lagged = st
                .discrete
                .iter()
                .any(|e| matches!(e, FfiCoreEvent::EventsLagged { .. }));
            let drop_target = if has_lagged { 1u64 } else { 2u64 };
            let mut dropped = 0u64;
            while dropped < drop_target {
                if let Some(idx) = st
                    .discrete
                    .iter()
                    .position(|e| !matches!(e, FfiCoreEvent::EventsLagged { .. }))
                {
                    let _ = st.discrete.remove(idx);
                    dropped = dropped.saturating_add(1);
                } else {
                    break;
                }
            }
            if dropped > 0 {
                Self::record_lagged_locked(st, dropped);
            }
        }
        if st.discrete.len() < MAX_DISCRETE_EVENTS {
            st.discrete.push_back(ev);
        } else {
            Self::record_lagged_locked(st, 1);
        }
    }

    fn push(&self, ev: FfiCoreEvent) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if st.closed {
            return;
        }
        match &ev {
            FfiCoreEvent::FileTransferProgress { transfer_id, .. } => {
                let tid = transfer_id.clone();
                if !st.pending_progress.contains_key(&tid) {
                    st.progress_order.push_back(tid.clone());
                }
                st.pending_progress.insert(tid, ev);
            }
            FfiCoreEvent::FileTransferCompleted { transfer_id, .. } => {
                if let Some(last_prog) = st.pending_progress.remove(transfer_id) {
                    st.progress_order.retain(|id| id != transfer_id);
                    Self::push_discrete_locked(&mut st, last_prog);
                }
                st.last_progress_sent.remove(transfer_id);
                Self::push_discrete_locked(&mut st, ev);
            }
            FfiCoreEvent::FileTransferFailed {
                transfer_id: Some(tid),
                ..
            }
            | FfiCoreEvent::FileTransferRejected {
                transfer_id: Some(tid),
                ..
            } => {
                if let Some(last_prog) = st.pending_progress.remove(tid) {
                    st.progress_order.retain(|id| id != tid);
                    Self::push_discrete_locked(&mut st, last_prog);
                }
                st.last_progress_sent.remove(tid);
                Self::push_discrete_locked(&mut st, ev);
            }
            _ => {
                Self::push_discrete_locked(&mut st, ev);
            }
        }
        self.cv.notify_one();
    }

    fn close(&self) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        st.closed = true;
        st.discrete.clear();
        st.pending_progress.clear();
        st.progress_order.clear();
        st.last_progress_sent.clear();
        self.cv.notify_all();
    }

    fn next_batch(&self) -> Option<Vec<FfiCoreEvent>> {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        loop {
            if st.closed {
                return None;
            }
            let mut batch: Vec<FfiCoreEvent> = st.discrete.drain(..).collect();

            let now = Instant::now();
            let mut deferred = VecDeque::new();
            let mut min_wait: Option<Duration> = None;

            while let Some(tid) = st.progress_order.pop_front() {
                let Some(ev) = st.pending_progress.get(&tid) else {
                    continue;
                };
                let is_terminal = matches!(
                    ev,
                    FfiCoreEvent::FileTransferProgress {
                        transferred_bytes,
                        total_bytes,
                        ..
                    } if *total_bytes == 0 || *transferred_bytes >= *total_bytes
                );
                let eligible = if is_terminal {
                    true
                } else {
                    match st.last_progress_sent.get(&tid) {
                        None => true,
                        Some(last) => {
                            let elapsed = now.saturating_duration_since(*last);
                            if elapsed >= self.throttle {
                                true
                            } else {
                                let rem = self.throttle.saturating_sub(elapsed);
                                min_wait = Some(min_wait.map_or(rem, |m| m.min(rem)));
                                false
                            }
                        }
                    }
                };
                if eligible {
                    if let Some(ready) = st.pending_progress.remove(&tid) {
                        if is_terminal {
                            st.last_progress_sent.remove(&tid);
                        } else {
                            st.last_progress_sent.insert(tid, now);
                        }
                        batch.push(ready);
                    }
                } else {
                    deferred.push_back(tid);
                }
            }
            st.progress_order = deferred;

            if !batch.is_empty() {
                return Some(batch);
            }
            st = match min_wait {
                Some(wait_dur) => match self.cv.wait_timeout(st, wait_dur) {
                    Ok((g, _)) => g,
                    Err(p) => p.into_inner().0,
                },
                None => match self.cv.wait(st) {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                },
            };
        }
    }
}

fn spawn_event_dispatcher(
    pump: Arc<EventPump>,
    listener: Arc<RwLock<Option<Arc<dyn CoreEventListener>>>>,
) -> std::io::Result<ThreadJoinHandle<()>> {
    std::thread::Builder::new()
        .name("rete-event-dispatch".to_string())
        .spawn(move || {
            while let Some(batch) = pump.next_batch() {
                for ffi_ev in batch {
                    let cb = match listener.read() {
                        Ok(g) => g.clone(),
                        Err(p) => p.into_inner().clone(),
                    };
                    if let Some(target) = cb {
                        target.on_event(ffi_ev);
                    }
                }
            }
        })
}

fn spawn_event_bridge(
    runtime: &Runtime,
    core: Arc<LimesCore>,
    pump: Arc<EventPump>,
) -> JoinHandle<()> {
    let mut rx = core.subscribe();
    let self_uid_hex = id_to_hex(&core.user_id());
    runtime.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let Some(ffi_ev) = map_core_event(ev, &self_uid_hex) else {
                        continue;
                    };
                    pump.push(ffi_ev);
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(
                        skipped,
                        "lm-ffi CoreEvent listener lagged; some events were dropped"
                    );
                    pump.push(FfiCoreEvent::EventsLagged { skipped });
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

async fn load_group_detail(
    core: &Arc<LimesCore>,
    group_id: &str,
) -> Result<Option<FfiGroupDetail>, FfiError> {
    let Some(group) = core.storage().get_group(group_id.to_string()).await? else {
        return Ok(None);
    };
    let title = core
        .storage()
        .get_conversation(group.conv_id.clone())
        .await?
        .map(|c| c.title)
        .unwrap_or_else(|| "群聊".to_string());
    let members = core
        .storage()
        .list_group_members(group_id.to_string())
        .await?
        .into_iter()
        .map(|m| m.user_id)
        .collect();
    Ok(Some(FfiGroupDetail {
        group_id: group.group_id,
        conv_id: group.conv_id,
        title,
        description: group.description,
        avatar_hash: group.avatar_hash,
        owner_uid: group.owner_uid,
        member_user_ids: members,
        announcement: group.announcement,
        announcement_at_ms: group.announcement_at,
    }))
}

fn sat_u32(val: usize) -> u32 {
    u32::try_from(val).unwrap_or(u32::MAX)
}

fn map_send_report(report: lm_core::SendMessageReport) -> FfiSendResult {
    FfiSendResult {
        msg_id: report.msg_id,
        conv_id: report.conv_id,
        delivered_devices: sat_u32(report.delivered_devices),
        queued_offline: report.queued_offline,
        offline_notice: report.offline_notice,
    }
}

fn map_broadcast_report(report: lm_core::BroadcastReport) -> FfiBroadcastReport {
    let outcomes = report
        .outcomes
        .into_iter()
        .map(|o| FfiBroadcastRecipientOutcome {
            user_id: id_to_hex(&o.user_id),
            msg_id: o.msg_id,
            status: match o.status {
                lm_core::BroadcastStatus::Delivered { delivered_devices } => {
                    FfiBroadcastStatus::Delivered {
                        delivered_devices: sat_u32(delivered_devices),
                    }
                }
                lm_core::BroadcastStatus::QueuedOffline { offline_notice } => {
                    FfiBroadcastStatus::QueuedOffline { offline_notice }
                }
                lm_core::BroadcastStatus::QueuedTransfer { transfer_id } => {
                    FfiBroadcastStatus::QueuedTransfer { transfer_id }
                }
                lm_core::BroadcastStatus::Failed(reason) => FfiBroadcastStatus::Failed { reason },
            },
        })
        .collect();
    FfiBroadcastReport { outcomes }
}

fn map_core_event(ev: CoreEvent, self_uid_hex: &str) -> Option<FfiCoreEvent> {
    match ev {
        CoreEvent::PeerDiscovered {
            user_id,
            device_id,
            display_name,
            presence,
            route,
            ..
        }
        | CoreEvent::PeerUpdated {
            user_id,
            device_id,
            display_name,
            presence,
            route,
            ..
        } => {
            let (route_kind, route_label) = classify_route(&route);
            Some(FfiCoreEvent::PeerChanged {
                user_id: id_to_hex(&user_id),
                device_id: id_to_hex(&device_id),
                display_name,
                presence: presence.into(),
                is_online: true,
                route_kind,
                route_label,
            })
        }
        CoreEvent::PeerOffline {
            user_id,
            device_id,
            display_name,
        } => Some(FfiCoreEvent::PeerChanged {
            user_id: id_to_hex(&user_id),
            device_id: id_to_hex(&device_id),
            display_name,
            presence: FfiPresenceStatus::Away,
            is_online: false,
            route_kind: FfiRouteKind::Offline,
            route_label: "离线".to_string(),
        }),
        CoreEvent::ContactRemoved { user_id, .. } => Some(FfiCoreEvent::PeerChanged {
            user_id: id_to_hex(&user_id),
            device_id: String::new(),
            display_name: String::new(),
            presence: FfiPresenceStatus::Away,
            is_online: false,
            route_kind: FfiRouteKind::Offline,
            route_label: "已移除".to_string(),
        }),
        CoreEvent::PeerProfileUpdated {
            user_id,
            display_name,
            department,
            status_text,
            offline_notice,
            ..
        } => Some(FfiCoreEvent::PeerProfileUpdated {
            user_id: id_to_hex(&user_id),
            display_name,
            department,
            status_text,
            offline_notice,
        }),
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            ..
        } => Some(FfiCoreEvent::SelfProfileUpdated {
            display_name,
            department,
            status_text,
            offline_notice,
            avatar_hash,
        }),
        CoreEvent::PresenceChanged { presence } => Some(FfiCoreEvent::PresenceChanged {
            presence: presence.into(),
        }),
        CoreEvent::MessageReceived {
            message,
            is_auto_reply,
        } => Some(FfiCoreEvent::MessageReceived {
            message: enrich_message_for_ffi(message, self_uid_hex).into(),
            is_auto_reply,
        }),
        CoreEvent::MessageStatusUpdated {
            msg_id,
            conv_id,
            status,
        } => Some(FfiCoreEvent::MessageStatusUpdated {
            msg_id,
            conv_id,
            status: status.into(),
        }),
        CoreEvent::MessageRecalled {
            msg_id,
            conv_id,
            sender_uid,
        } => Some(FfiCoreEvent::MessageRecalled {
            msg_id,
            conv_id,
            sender_uid: id_to_hex(&sender_uid),
        }),
        CoreEvent::MessageReactionUpdated {
            msg_id,
            conv_id,
            user_id,
            emoji,
            removed,
            updated_at_ms,
        } => Some(FfiCoreEvent::MessageReactionUpdated {
            msg_id,
            conv_id,
            user_id: id_to_hex(&user_id),
            emoji,
            removed,
            updated_at_ms,
        }),
        CoreEvent::CardUpdated {
            msg_id,
            conv_id,
            extra_json,
        } => {
            let enriched = enrich_raffle_extra_json_for_ffi(&msg_id, extra_json);
            Some(FfiCoreEvent::CardUpdated {
                msg_id,
                conv_id,
                extra_json: enriched,
            })
        }
        CoreEvent::BurnStateUpdated {
            msg_id,
            conv_id,
            extra_json,
        } => Some(FfiCoreEvent::BurnStateUpdated {
            msg_id,
            conv_id,
            extra_json: sanitize_burn_extra_json_for_ffi(&extra_json, false),
        }),
        CoreEvent::MessageBurned {
            msg_id,
            conv_id,
            extra_json,
        } => Some(FfiCoreEvent::MessageBurned {
            msg_id,
            conv_id,
            extra_json: sanitize_burn_extra_json_for_ffi(&extra_json, true),
        }),
        CoreEvent::GroupUpdated { group, .. } => Some(FfiCoreEvent::GroupUpdated {
            group_id: group.group_id,
        }),
        CoreEvent::GroupAnnouncementUpdated {
            group_id,
            announcement,
            ..
        } => Some(FfiCoreEvent::GroupAnnouncementUpdated {
            group_id,
            announcement,
        }),
        CoreEvent::ReadReceiptReceived {
            conv_id,
            msg_ids,
            reader_uid,
            read_at_ms,
        } => Some(FfiCoreEvent::ReadReceiptReceived {
            conv_id,
            msg_ids,
            reader_uid: id_to_hex(&reader_uid),
            read_at_ms,
        }),
        CoreEvent::NudgeReceived {
            nudge_id,
            conv_id,
            sender_uid,
            sender_did,
            message,
            silenced,
            sent_at_ms,
        } => Some(FfiCoreEvent::NudgeReceived {
            nudge_id,
            conv_id,
            sender_uid: id_to_hex(&sender_uid),
            sender_did: id_to_hex(&sender_did),
            message,
            silenced,
            sent_at_ms,
        }),
        CoreEvent::FileOfferPending {
            transfer_id,
            msg_id,
            peer_user_id,
            peer_device_id,
            file_name,
            rel_path,
            total_size,
            blake3_hash,
            should_prompt,
        } => Some(FfiCoreEvent::FileOfferPending {
            transfer_id,
            msg_id,
            peer_user_id: peer_user_id.map(|u| id_to_hex(&u)),
            peer_device_id: id_to_hex(&peer_device_id),
            file_name,
            rel_path,
            total_size,
            blake3_hash,
            should_prompt,
        }),
        CoreEvent::FileOfferDismissed {
            transfer_id,
            claimed_by_device_id,
        } => Some(FfiCoreEvent::FileOfferDismissed {
            transfer_id,
            claimed_by_device_id: id_to_hex(&claimed_by_device_id),
        }),
        CoreEvent::MultiDeviceFilePolicyUpdated {
            policy,
            effective_primary_device_id,
        } => Some(FfiCoreEvent::MultiDeviceFilePolicyUpdated {
            policy: build_ffi_multi_device_policy(&policy, effective_primary_device_id),
        }),
        CoreEvent::FileTransferProgress(prog) => Some(FfiCoreEvent::FileTransferProgress {
            transfer_id: prog.transfer_id,
            file_name: prog.file_name,
            transferred_bytes: prog.transferred_bytes,
            total_bytes: prog.total_bytes,
            resumed_bytes: prog.resumed_bytes,
        }),
        CoreEvent::FileTransferCompleted {
            transfer_id,
            direction,
            file_name,
            total_size,
            local_path,
            instant_matched,
            ..
        } => Some(FfiCoreEvent::FileTransferCompleted {
            transfer_id,
            direction: direction.into(),
            file_name,
            total_size,
            local_path: local_path.to_string_lossy().into_owned(),
            instant_matched,
        }),
        CoreEvent::FileTransferFailed {
            transfer_id,
            peer_device_id,
            reason,
        } => Some(FfiCoreEvent::FileTransferFailed {
            transfer_id,
            peer_device_id: id_to_hex(&peer_device_id),
            reason,
        }),
        CoreEvent::FileTransferRejected {
            transfer_id,
            peer_device_id,
            file_name,
            reason,
            detail,
        } => Some(FfiCoreEvent::FileTransferRejected {
            transfer_id,
            peer_device_id: id_to_hex(&peer_device_id),
            file_name,
            reason: format!("{reason:?}"),
            detail,
        }),
        CoreEvent::DevicePaired {
            user_id,
            device_id,
            device_name,
            device_type,
        } => Some(FfiCoreEvent::DevicePaired {
            user_id: id_to_hex(&user_id),
            device_id: id_to_hex(&device_id),
            device_name,
            device_type: device_type.into(),
        }),
        CoreEvent::DeviceRevoked { user_id, device_id } => Some(FfiCoreEvent::DeviceRevoked {
            user_id: id_to_hex(&user_id),
            device_id: id_to_hex(&device_id),
        }),
        CoreEvent::SyncCompleted {
            peer_device_id,
            messages_inserted,
            receipts_recorded,
            recalls_applied,
            ..
        } => Some(FfiCoreEvent::SyncCompleted {
            peer_device_id: id_to_hex(&peer_device_id),
            messages_inserted: sat_u32(messages_inserted),
            receipts_recorded: sat_u32(receipts_recorded),
            recalls_applied: sat_u32(recalls_applied),
        }),
        CoreEvent::ClipboardReceived {
            sender_uid,
            sender_did,
            payload: ClipboardPayload::Text(text),
            sent_at_ms,
        } => Some(FfiCoreEvent::ClipboardTextReceived {
            sender_uid: id_to_hex(&sender_uid),
            sender_did: id_to_hex(&sender_did),
            text,
            sent_at_ms,
        }),
        CoreEvent::AppLockChanged { enabled, locked } => {
            Some(FfiCoreEvent::AppLockChanged { enabled, locked })
        }
        CoreEvent::NetworkHealed {
            is_bridge,
            nic_count,
        } => Some(FfiCoreEvent::NetworkHealed {
            is_bridge,
            nic_count: sat_u32(nic_count),
        }),
        CoreEvent::ShareCabinetsChanged | CoreEvent::RemoteShareCabinetsUpdated => {
            Some(FfiCoreEvent::ShareCabinetsUpdated)
        }
        _ => None,
    }
}

fn map_remote_cabinet(info: lm_core::RemoteShareCabinetInfo) -> FfiRemoteShareCabinet {
    let (route_kind, route_label) = classify_route(&info.route);
    FfiRemoteShareCabinet {
        peer_user_id: id_to_hex(&info.peer_user_id),
        peer_device_id: id_to_hex(&info.peer_device_id),
        peer_display_name: info.peer_display_name,
        peer_device_name: info.peer_device_name,
        route_kind,
        route_label,
        share_id: info.summary.share_id,
        name: info.summary.name,
        requires_passcode: info.summary.requires_passcode,
        file_count: info.summary.file_count,
        total_bytes: info.summary.total_bytes,
        updated_at_ms: info.summary.updated_at_ms,
    }
}

fn decode_pairing_qr(raw: &str) -> Result<PairingQrPayload, FfiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FfiError::Pairing {
            msg: "pairing QR payload is empty".to_string(),
        });
    }
    let compact: PairingQrCompactPayload = serde_json::from_str(trimmed).map_err(|e| {
        warn!(%e, "failed to parse pairing QR JSON");
        FfiError::Pairing {
            msg: format!("invalid pairing QR format: {e}"),
        }
    })?;
    if compact.v != PROTO_VERSION {
        return Err(FfiError::Pairing {
            msg: format!(
                "incompatible pairing protocol version: got {}, expected {}",
                compact.v, PROTO_VERSION
            ),
        });
    }
    Ok(PairingQrPayload {
        proto_version: compact.v,
        user_id: parse_hex_id(&compact.u, "qr.u")?,
        device_id: parse_hex_id(&compact.d, "qr.d")?,
        dev_pk: parse_hex_id(&compact.pk, "qr.pk")?,
        pairing_secret: parse_hex_id(&compact.s, "qr.s")?,
        expires_at_ms: compact.exp,
        direct_addrs: compact.dir,
        bridge_addrs: compact.br,
    })
}

fn enrich_raffle_extra_json_for_ffi(msg_id: &str, raw: String) -> String {
    let Some(raffle) = lm_core::RaffleCardExtra::parse(&raw) else {
        return raw;
    };
    if raffle.mode != lm_core::RaffleCardMode::Signup || !raffle.finalized {
        return raw;
    }
    let Some(outcome) = lm_core::compute_signup_outcome(msg_id, &raffle) else {
        return raw;
    };
    let combined_seed_short: String = outcome.combined_seed_hex.chars().take(12).collect();
    let computed_outcome = serde_json::json!({
        "winners": outcome.winners,
        "shuffled_uids": outcome.shuffled_uids,
        "groups": outcome.groups,
        "verified": outcome.verified,
        "combined_seed_short": combined_seed_short,
    });
    if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str::<serde_json::Value>(&raw)
    {
        map.insert("computed_outcome".to_string(), computed_outcome);
        if let Ok(enriched) = serde_json::to_string(&serde_json::Value::Object(map)) {
            return enriched;
        }
    }
    raw
}

/// Read-only FFI exit enrichment for collaborative card payloads (never written back to SQLite).
fn enrich_message_extra_for_ffi(msg_id: &str, extra_json: Option<String>) -> Option<String> {
    extra_json.map(|raw| enrich_raffle_extra_json_for_ffi(msg_id, raw))
}

fn enrich_message_for_ffi(mut msg: MessageRecord, self_uid_hex: &str) -> MessageRecord {
    msg = sanitize_burn_message_for_ffi(msg, self_uid_hex);
    msg.extra_json = enrich_message_extra_for_ffi(&msg.msg_id, msg.extra_json);
    msg
}

fn sanitize_burn_message_for_ffi(mut msg: MessageRecord, self_uid_hex: &str) -> MessageRecord {
    if let Some(mut burn) = msg.extra_json.as_deref().and_then(BurnExtra::parse) {
        let now_ms = now_unix_ms() as i64;
        let is_expired = burn.is_expired_at(now_ms);
        let is_burned = burn.burned || is_expired;
        let is_unrevealed = burn.revealed_at_ms.is_none();
        let is_sender = msg.sender_uid.eq_ignore_ascii_case(self_uid_hex);
        if is_burned {
            msg.content = BURN_DESTROYED_PLACEHOLDER.to_string();
            burn.burned = true;
            burn.media_file = None;
            burn.media_mime = None;
            burn.media_size = None;
            msg.extra_json = burn.to_extra_json().ok();
        } else if is_unrevealed {
            if !is_sender {
                let label = burn_preview_text(&msg).unwrap_or(BURN_TEXT_PLACEHOLDER);
                msg.content = label.to_string();
            }
            burn.media_file = None;
            msg.extra_json = burn.to_extra_json().ok();
        } else {
            // Even after reveal, never expose internal `burn_media/` filenames over FFI.
            burn.media_file = None;
            msg.extra_json = burn.to_extra_json().ok();
        }
    }
    msg
}

fn sanitize_burn_extra_json_for_ffi(extra_json: &str, force_burned: bool) -> String {
    if let Some(mut burn) = BurnExtra::parse(extra_json) {
        let is_expired = burn.is_expired_at(now_unix_ms() as i64);
        if force_burned || burn.burned || is_expired {
            burn.burned = true;
            burn.media_file = None;
            burn.media_mime = None;
            burn.media_size = None;
        } else {
            burn.media_file = None;
        }
        if let Ok(json) = burn.to_extra_json() {
            return json;
        }
    }
    if force_burned {
        r#"{"limes_burn":{"ttl_secs":5,"revealed_at_ms":null,"expires_at_ms":null,"burned":true}}"#
            .to_string()
    } else {
        extra_json.to_string()
    }
}

async fn compute_unread_mention_type(
    core: &LimesCore,
    conv: &ConversationRecord,
    self_uid_hex: &str,
) -> Option<String> {
    if conv.unread_count <= 0 || conv.conv_type != ConversationType::Group {
        return None;
    }
    let target_count = conv.unread_count as usize;
    let fetch_limit = target_count.saturating_add(20).clamp(20, 200);
    // `storage.list_messages` returns rows ordered newest-first (`ORDER BY sort_ts DESC, msg_id DESC`).
    let recent = core
        .storage()
        .list_messages(conv.conv_id.clone(), None, fetch_limit)
        .await
        .ok()?;
    let mut checked_incoming = 0usize;
    let mut saw_all = false;
    for msg in &recent {
        if msg.sender_uid.eq_ignore_ascii_case(self_uid_hex)
            || msg.status == MessageStatus::Recalled
            || msg.msg_type == MessageType::System
        {
            continue;
        }
        if let Some(kind) = lm_core::MentionsExtra::mention_kind_for(
            msg.extra_json.as_deref(),
            self_uid_hex,
            &msg.sender_uid,
        ) {
            if kind == "me" {
                return Some("me".to_string());
            }
            if kind == "all" {
                saw_all = true;
            }
        }
        checked_incoming += 1;
        if checked_incoming >= target_count {
            break;
        }
    }
    if saw_all {
        Some("all".to_string())
    } else {
        None
    }
}

fn summarize_message_preview(msg: &MessageRecord) -> String {
    if msg.status == MessageStatus::Recalled {
        return "消息已撤回".to_string();
    }
    if let Some(burn) = msg.extra_json.as_deref().and_then(BurnExtra::parse) {
        if burn.burned || burn.is_expired_at(now_unix_ms() as i64) {
            return BURN_DESTROYED_PLACEHOLDER.to_string();
        }
        if let Some(preview) = burn_preview_text(msg) {
            return preview.to_string();
        }
    }
    match msg.msg_type {
        MessageType::Image => "[图片]".to_string(),
        MessageType::File => format!("[文件] {}", msg.content),
        MessageType::Folder => format!("[文件夹] {}", msg.content),
        MessageType::System => msg.content.clone(),
        MessageType::Text => {
            if let Some(extra) = msg.extra_json.as_deref()
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(extra)
                && let Some(kind) = val.get("kind").and_then(|v| v.as_str())
            {
                let title = val.get("title").and_then(|v| v.as_str()).unwrap_or("");
                return match kind {
                    "ack_notice" => {
                        if title.is_empty() {
                            "[确认通知]".to_string()
                        } else {
                            format!("[确认通知] {title}")
                        }
                    }
                    "poll" => {
                        let mode = val.get("mode").and_then(|v| v.as_str()).unwrap_or("");
                        let tag = if mode == "jielong" {
                            "接龙"
                        } else {
                            "投票"
                        };
                        format!("[{tag}] {title}")
                    }
                    "raffle" => format!("[抽签] {title}"),
                    "sticker" => "[表情]".to_string(),
                    _ => msg.content.clone(),
                };
            }
            msg.content.clone()
        }
    }
}

fn build_ffi_multi_device_policy(
    policy: &lm_storage::MultiDeviceFileSettingsConfig,
    effective_primary_device_id: Option<lm_proto::DeviceId>,
) -> FfiMultiDeviceFilePolicy {
    FfiMultiDeviceFilePolicy {
        mode: policy.mode.into(),
        primary_device_id: policy.primary_device_id.clone(),
        effective_primary_device_id: effective_primary_device_id.map(|d| id_to_hex(&d)),
        per_device_auto_receive: policy
            .per_device_auto_receive
            .iter()
            .map(|(k, v)| FfiDeviceAutoReceiveRule {
                device_id: k.clone(),
                enabled: *v,
            })
            .collect(),
        updated_at_ms: policy.updated_at_ms,
    }
}

fn parse_hex_id(hex: &str, field: &str) -> Result<[u8; 32], FfiError> {
    hex_to_id(hex.trim()).map_err(|_| FfiError::InvalidArgument {
        msg: format!("invalid 32-byte hex string for {field}"),
    })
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
    use lm_storage::TransferState;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingListener(Arc<AtomicUsize>);

    impl CoreEventListener for CountingListener {
        fn on_event(&self, _event: FfiCoreEvent) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn temp_data_dir(prefix: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "{prefix}_{}_{}_{}",
            std::process::id(),
            now_unix_ms(),
            n
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn smoke_protocol_version() {
        assert_eq!(ffi_protocol_version(), 1);
    }

    fn start_isolated_test_engine(
        data_dir: &std::path::Path,
        device_name: &str,
    ) -> Result<Arc<ReteMobileEngine>, FfiError> {
        static TEST_NET_SEQ: AtomicUsize = AtomicUsize::new(0);
        let seq = TEST_NET_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut cfg = CoreConfig::android(data_dir, device_name, device_name);
        cfg.bind_ip = Ipv4Addr::LOCALHOST;
        cfg.quic_port = 0;
        cfg.quic_auto_increment = false;
        cfg.discovery_port = 0;
        cfg.network_id = format!("lm-ffi-test-{}-{seq}", std::process::id());
        cfg.simulated_bind_ip = Some(Ipv4Addr::LOCALHOST);
        cfg.simulated_subnets = vec![lm_net::SimulatedSubnet::with_port(
            "sim:ffi-test",
            Ipv4Addr::new(127, 0, 0, 0),
            Ipv4Addr::new(255, 0, 0, 0),
            0,
        )];
        start_engine_with_config(cfg)
    }

    #[test]
    fn start_engine_rejects_empty_data_dir() {
        let err = start_engine("   ".into(), "Empty-Dir-Test".into())
            .err()
            .expect("empty data_dir must fail");
        assert!(matches!(err, FfiError::InvalidArgument { .. }));
    }

    #[test]
    fn engine_starts_with_mobile_defaults_and_shuts_down_cleanly() {
        let dir = temp_data_dir("rete_ffi_defaults");
        let engine = start_isolated_test_engine(&dir, "Pixel-Test").expect("engine should start");

        assert!(engine.is_running());

        let count = Arc::new(AtomicUsize::new(0));
        engine.set_event_listener(Box::new(CountingListener(Arc::clone(&count))));

        let profile = engine.get_self_profile().expect("profile");
        assert_eq!(profile.device_name, "Pixel-Test");
        assert_eq!(profile.device_type, FfiDeviceType::Android);
        assert!(!profile.relay_enabled, "mobile relay must default to false");
        assert_eq!(
            profile.android_auto_accept_max_mb, 20,
            "mobile auto-accept threshold must default to 20MB"
        );
        assert_eq!(profile.user_id.len(), 64);
        assert_eq!(profile.device_id.len(), 64);

        let net = engine.get_network_status().expect("network status");
        assert!(net.quic_port > 0);
        assert!(net.discovery_port > 0);
        assert_ne!(
            net.discovery_port,
            lm_proto::DEFAULT_DISCOVERY_PORT,
            "unit tests must never bind or broadcast on default LAN discovery port 47681"
        );
        assert!(
            net.network_id.starts_with("lm-ffi-test-"),
            "unit tests must run inside an isolated network_id"
        );
        assert!(!net.relay_enabled);
        assert_eq!(net.android_auto_accept_max_mb, 20);

        engine
            .update_android_wifi_hint(
                "wlan0".into(),
                "192.168.10.22".into(),
                "255.255.255.0".into(),
            )
            .expect("wifi hint");
        engine.notify_network_changed();

        let lock = engine.get_app_lock_status().expect("app lock status");
        assert!(!lock.enabled);
        assert!(!lock.locked);

        let convs = engine.list_conversations().expect("conversations");
        assert!(convs.is_empty());

        let msg = engine
            .send_text(SELF_CONV_ID.to_string(), "hello mobile".into(), None)
            .expect("self note");
        assert!(!msg.msg_id.is_empty());

        let convs_after = engine.list_conversations().expect("conversations after");
        assert_eq!(convs_after.len(), 1);
        assert_eq!(
            convs_after[0].last_msg_preview.as_deref(),
            Some("hello mobile")
        );

        let routes = engine.list_peer_routes().expect("peer routes");
        assert!(routes.is_empty());

        assert!(
            engine
                .accept_incoming_file("nonexistent".into(), None)
                .is_err()
        );
        assert!(!engine.pause_transfer("nonexistent".into()).expect("pause"));
        assert!(
            !engine
                .resume_transfer("nonexistent".into())
                .expect("resume")
        );

        let history = engine
            .get_messages(SELF_CONV_ID.to_string(), 20, None)
            .expect("messages");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].content, "hello mobile");

        // Graceful shutdown makes subsequent calls return NotRunning.
        engine.shutdown();
        assert!(!engine.is_running());
        assert!(matches!(
            engine.get_network_status(),
            Err(FfiError::NotRunning)
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_pairing_qr_validates_compact_payload() {
        let dir = temp_data_dir("rete_ffi_qr");
        let engine = start_isolated_test_engine(&dir, "QR-Test").expect("engine should start");

        let uid = id_to_hex(&[1u8; 32]);
        let did = id_to_hex(&[2u8; 32]);
        let pk = id_to_hex(&[3u8; 32]);
        let sec = id_to_hex(&[4u8; 32]);
        let future_exp = now_unix_ms() + 120_000;
        let payload = serde_json::json!({
            "v": PROTO_VERSION,
            "u": uid,
            "d": did,
            "pk": pk,
            "s": sec,
            "exp": future_exp,
            "dir": ["192.168.1.50:47682"],
            "br": ["10.10.0.10:47682"]
        })
        .to_string();

        let info = engine.parse_pairing_qr(payload).expect("valid qr");
        assert_eq!(info.proto_version, PROTO_VERSION);
        assert_eq!(info.user_id, uid);
        assert_eq!(info.device_id, did);
        assert_eq!(info.direct_addrs, vec!["192.168.1.50:47682"]);
        assert_eq!(info.bridge_addrs, vec!["10.10.0.10:47682"]);
        assert!(!info.is_expired);

        assert!(engine.parse_pairing_qr("{bad".into()).is_err());

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_app_lock_pin_and_recovery_roundtrip() {
        let dir = temp_data_dir("rete_ffi_lock");
        let engine = start_isolated_test_engine(&dir, "Lock-Test").expect("engine should start");

        let recovery = engine.set_app_lock_pin("123456".into()).expect("set pin");
        assert!(recovery.len() >= 24);

        engine.lock_app().expect("lock");
        assert!(engine.get_app_lock_status().expect("status").locked);
        assert!(!engine.verify_app_lock_pin("000000".into()).expect("wrong"));
        assert!(engine.verify_app_lock_pin("123456".into()).expect("right"));
        assert!(!engine.get_app_lock_status().expect("status").locked);

        engine.lock_app().expect("lock again");
        let reset = engine
            .reset_app_lock_with_recovery(recovery, Some("654321".into()))
            .expect("reset");
        assert!(reset.valid);
        assert!(reset.new_recovery_code.is_some());
        assert!(
            engine
                .verify_app_lock_pin("654321".into())
                .expect("new pin")
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reentrant_event_listener_does_not_panic_or_deadlock() {
        struct ReentrantListener {
            engine: Arc<ReteMobileEngine>,
            called: Arc<AtomicUsize>,
            saw_ok: Arc<AtomicUsize>,
        }

        impl CoreEventListener for ReentrantListener {
            fn on_event(&self, event: FfiCoreEvent) {
                self.called.fetch_add(1, Ordering::Relaxed);
                if matches!(event, FfiCoreEvent::PresenceChanged { .. })
                    && self.engine.list_conversations().is_ok()
                    && self
                        .engine
                        .get_messages(SELF_CONV_ID.to_string(), 10, None)
                        .is_ok()
                {
                    self.saw_ok.fetch_add(1, Ordering::Relaxed);
                }
            }
        }

        let dir = temp_data_dir("rete_ffi_reentrant");
        let engine = start_isolated_test_engine(&dir, "Reent-Test").expect("engine should start");

        let called = Arc::new(AtomicUsize::new(0));
        let saw_ok = Arc::new(AtomicUsize::new(0));
        engine.set_event_listener(Box::new(ReentrantListener {
            engine: Arc::clone(&engine),
            called: Arc::clone(&called),
            saw_ok: Arc::clone(&saw_ok),
        }));

        engine
            .set_presence(FfiPresenceStatus::Busy)
            .expect("set presence");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while saw_ok.load(Ordering::Relaxed) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(
            saw_ok.load(Ordering::Relaxed) >= 1,
            "re-entrant listener calls must succeed without panic/deadlock (called={})",
            called.load(Ordering::Relaxed)
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reject_incoming_file_does_not_overwrite_done_transfer() {
        let dir = temp_data_dir("rete_ffi_reject_done");
        let engine = start_isolated_test_engine(&dir, "Reject-Test").expect("engine should start");

        let core = engine.core_handle().expect("core handle");
        let did_hex = id_to_hex(&core.device_id());
        let uid_hex = id_to_hex(&core.user_id());
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(lm_storage::ConversationRecord {
                        conv_id: SELF_CONV_ID.to_string(),
                        conv_type: lm_storage::ConversationType::SelfChat,
                        title: "self".to_string(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: 1000,
                        is_hidden: false,
                    })
                    .await?;
                core.storage()
                    .insert_message(
                        MessageRecord {
                            msg_id: "m_done".to_string(),
                            conv_id: SELF_CONV_ID.to_string(),
                            sender_uid: uid_hex,
                            sender_did: did_hex.clone(),
                            msg_type: MessageType::File,
                            content: "done.bin".to_string(),
                            reply_to_id: None,
                            status: MessageStatus::Delivered,
                            created_at: 1000,
                            sort_ts: 1000,
                            extra_json: None,
                        },
                        None,
                    )
                    .await?;
                core.storage()
                    .upsert_file_transfer(lm_storage::FileTransferRecord {
                        transfer_id: "t_done".to_string(),
                        msg_id: "m_done".to_string(),
                        direction: lm_storage::TransferDirection::Recv,
                        peer_did: did_hex,
                        file_name: "done.bin".to_string(),
                        rel_path: String::new(),
                        total_size: 12,
                        chunk_size: 1024,
                        blake3_hash: None,
                        local_path: String::new(),
                        chunk_bitmap: Vec::new(),
                        transferred: 12,
                        state: TransferState::Done,
                        updated_at: 1000,
                        has_remote_copy: false,
                    })
                    .await?;
                Ok(())
            })
            .expect("seed done transfer");

        engine
            .reject_incoming_file("t_done".to_string())
            .expect("reject done should be no-op");
        let transfers = engine.list_transfers().expect("list transfers");
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].state, FfiTransferState::Done);

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reentrant_shutdown_from_listener_does_not_deadlock() {
        struct ShutdownListener {
            engine: Arc<ReteMobileEngine>,
            triggered: Arc<AtomicUsize>,
            completed: Arc<AtomicUsize>,
        }

        impl CoreEventListener for ShutdownListener {
            fn on_event(&self, event: FfiCoreEvent) {
                if matches!(event, FfiCoreEvent::PresenceChanged { .. })
                    && self.triggered.fetch_add(1, Ordering::Relaxed) == 0
                {
                    self.engine.shutdown();
                    self.completed.fetch_add(1, Ordering::Relaxed);
                }
            }
        }

        let dir = temp_data_dir("rete_ffi_reent_shutdown");
        let engine = start_isolated_test_engine(&dir, "Reent-Shut").expect("engine should start");
        let triggered = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        engine.set_event_listener(Box::new(ShutdownListener {
            engine: Arc::clone(&engine),
            triggered: Arc::clone(&triggered),
            completed: Arc::clone(&completed),
        }));

        engine
            .set_presence(FfiPresenceStatus::Away)
            .expect("set presence");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while completed.load(Ordering::Relaxed) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert_eq!(triggered.load(Ordering::Relaxed), 1);
        assert_eq!(
            completed.load(Ordering::Relaxed),
            1,
            "re-entrant shutdown inside on_event must return cleanly without panic/deadlock"
        );
        assert!(!engine.is_running());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_releases_listener_strong_reference() {
        struct DropCanary(Arc<AtomicUsize>);
        impl Drop for DropCanary {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        impl CoreEventListener for DropCanary {
            fn on_event(&self, _event: FfiCoreEvent) {}
        }

        let dir = temp_data_dir("rete_ffi_drop_listener");
        let engine = start_isolated_test_engine(&dir, "Drop-Test").expect("engine should start");
        let dropped = Arc::new(AtomicUsize::new(0));
        engine.set_event_listener(Box::new(DropCanary(Arc::clone(&dropped))));

        engine.shutdown();
        assert_eq!(
            dropped.load(Ordering::Relaxed),
            1,
            "listener strong reference must be dropped on shutdown"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn event_pump_throttles_and_coalesces_progress_without_dropping_discrete() {
        let pump = EventPump::new(Duration::from_secs(10));
        let total = 1000u64;
        for i in 1..=500u64 {
            pump.push(FfiCoreEvent::FileTransferProgress {
                transfer_id: "t1".to_string(),
                file_name: "big.bin".to_string(),
                transferred_bytes: i,
                total_bytes: total,
                resumed_bytes: 0,
            });
        }
        pump.push(FfiCoreEvent::PresenceChanged {
            presence: FfiPresenceStatus::Online,
        });
        let first_batch = pump.next_batch().expect("first batch");
        assert!(matches!(
            first_batch.first(),
            Some(FfiCoreEvent::PresenceChanged { .. })
        ));
        assert!(matches!(
            first_batch.last(),
            Some(FfiCoreEvent::FileTransferProgress {
                transferred_bytes: 500,
                ..
            })
        ));
        assert_eq!(first_batch.len(), 2);

        // Second burst within throttle window is held back until completion flushes it.
        pump.push(FfiCoreEvent::FileTransferProgress {
            transfer_id: "t1".to_string(),
            file_name: "big.bin".to_string(),
            transferred_bytes: 800,
            total_bytes: total,
            resumed_bytes: 0,
        });
        pump.push(FfiCoreEvent::FileTransferProgress {
            transfer_id: "t1".to_string(),
            file_name: "big.bin".to_string(),
            transferred_bytes: 1000,
            total_bytes: total,
            resumed_bytes: 0,
        });
        pump.push(FfiCoreEvent::FileTransferCompleted {
            transfer_id: "t1".to_string(),
            direction: FfiTransferDirection::Recv,
            file_name: "big.bin".to_string(),
            total_size: total,
            local_path: "/tmp/big.bin".to_string(),
            instant_matched: false,
        });
        let second_batch = pump.next_batch().expect("second batch");
        assert_eq!(second_batch.len(), 2);
        assert!(matches!(
            &second_batch[0],
            FfiCoreEvent::FileTransferProgress {
                transferred_bytes: 1000,
                ..
            }
        ));
        assert!(matches!(
            &second_batch[1],
            FfiCoreEvent::FileTransferCompleted { .. }
        ));
        pump.close();
        assert!(pump.next_batch().is_none());
    }

    #[test]
    fn remove_contact_forbids_self_and_respects_chat_history_flag() {
        let dir = temp_data_dir("rete_ffi_remove_contact");
        let engine = start_isolated_test_engine(&dir, "Remove-Test").expect("engine should start");

        let self_profile = engine.get_self_profile().expect("self profile");
        assert!(
            matches!(
                engine.remove_contact(self_profile.user_id.clone(), false),
                Err(FfiError::InvalidArgument { .. })
            ),
            "removing local self account must be rejected"
        );

        let peer_a = id_to_hex(&[0xAAu8; 32]);
        let dev_a = id_to_hex(&[0xA1u8; 32]);
        let peer_b = id_to_hex(&[0xBBu8; 32]);
        let dev_b = id_to_hex(&[0xB1u8; 32]);
        let seed_peers = [
            (peer_a.clone(), dev_a, "Colleague A"),
            (peer_b.clone(), dev_b, "Colleague B"),
        ];

        let core = engine.core_handle().expect("core handle");
        engine
            .block_on(async move {
                for (uid, did, name) in seed_peers {
                    core.storage()
                        .upsert_peer(lm_storage::PeerRecord {
                            user_id: uid.clone(),
                            display_name: name.to_string(),
                            department: "QA".to_string(),
                            avatar_hash: None,
                            remark: String::new(),
                            status_text: String::new(),
                            offline_notice: String::new(),
                            profile_version: 1,
                            is_blocked: false,
                            is_self: false,
                            updated_at: 1000,
                        })
                        .await?;
                    core.storage()
                        .upsert_device(lm_storage::DeviceRecord {
                            device_id: did.clone(),
                            user_id: uid.clone(),
                            device_name: "PC".to_string(),
                            device_type: lm_storage::DeviceKind::Desktop,
                            pub_key: vec![1u8; 32],
                            dh_pub_key: vec![2u8; 32],
                            cert_sig: vec![3u8; 64],
                            issued_at: 1000,
                            is_revoked: false,
                            last_seen_at: 1000,
                        })
                        .await?;
                    let conv_id = format!("dm:{uid}");
                    core.storage()
                        .upsert_conversation(lm_storage::ConversationRecord {
                            conv_id: conv_id.clone(),
                            conv_type: lm_storage::ConversationType::Dm,
                            title: name.to_string(),
                            is_pinned: false,
                            is_muted: false,
                            unread_count: 0,
                            last_msg_id: None,
                            last_msg_at: 1000,
                            is_hidden: false,
                        })
                        .await?;
                    core.storage()
                        .insert_message(
                            MessageRecord {
                                msg_id: format!("m_{uid}"),
                                conv_id,
                                sender_uid: uid,
                                sender_did: did,
                                msg_type: MessageType::Text,
                                content: format!("hello from {name}"),
                                reply_to_id: None,
                                status: MessageStatus::Delivered,
                                created_at: 1000,
                                sort_ts: 1000,
                                extra_json: None,
                            },
                            None,
                        )
                        .await?;
                }
                Ok(())
            })
            .expect("seed contacts");

        // 1. Remove peer A while keeping chat history.
        assert!(
            engine
                .remove_contact(peer_a.clone(), false)
                .expect("remove A")
        );
        let peers_after_a = engine.list_peers(true).expect("list peers");
        assert!(!peers_after_a.iter().any(|p| p.user_id == peer_a));
        assert!(peers_after_a.iter().any(|p| p.user_id == peer_b));
        assert_eq!(
            engine
                .get_messages(format!("dm:{peer_a}"), 20, None)
                .expect("msgs A")
                .len(),
            1,
            "chat history must be preserved when delete_chat_history = false"
        );

        // 2. Remove peer B AND delete its chat history.
        assert!(
            engine
                .remove_contact(peer_b.clone(), true)
                .expect("remove B")
        );
        let peers_after_b = engine.list_peers(true).expect("list peers");
        assert!(!peers_after_b.iter().any(|p| p.user_id == peer_b));
        assert!(
            engine
                .get_messages(format!("dm:{peer_b}"), 20, None)
                .expect("msgs B")
                .is_empty(),
            "chat history must be deleted when delete_chat_history = true"
        );
        let convs = engine.list_conversations().expect("convs");
        assert!(convs.iter().any(|c| c.conv_id == format!("dm:{peer_a}")));
        assert!(!convs.iter().any(|c| c.conv_id == format!("dm:{peer_b}")));

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn avatar_cards_raffles_and_broadcast_exports_work() {
        let dir = temp_data_dir("rete_ffi_s8d_exports");
        let engine = start_isolated_test_engine(&dir, "S8D-Test").expect("engine should start");

        // 1. Avatar update & clear.
        assert!(matches!(
            engine.update_avatar(Vec::new()),
            Err(FfiError::InvalidArgument { .. })
        ));
        let png = b"\x89PNG\r\n\x1a\nfake-avatar-bytes".to_vec();
        engine.update_avatar(png.clone()).expect("update avatar");
        let p_with_avatar = engine.get_self_profile().expect("profile after avatar");
        let avatar_hash = p_with_avatar
            .avatar_hash
            .as_deref()
            .expect("avatar_hash must be populated");
        assert_eq!(avatar_hash.len(), 64);
        let cas_path = engine
            .resolve_cas_file_path(avatar_hash.to_string())
            .expect("resolve avatar")
            .expect("cas file exists");
        assert_eq!(std::fs::read(&cas_path).expect("read cas avatar"), png);
        engine.clear_avatar().expect("clear avatar");
        assert!(
            engine
                .get_self_profile()
                .expect("profile cleared")
                .avatar_hash
                .is_none()
        );

        // 2. Collaborative cards (ack notice, poll, signup & blind-box raffles) in self chat.
        let ack = engine
            .send_ack_notice(
                SELF_CONV_ID.to_string(),
                "通知".into(),
                "请确认".into(),
                None,
            )
            .expect("send ack");
        assert!(!ack.msg_id.is_empty());

        let poll = engine
            .send_poll_card(
                SELF_CONV_ID.to_string(),
                FfiPollMode::Single,
                "选择时间".into(),
                "".into(),
                vec!["上午".into(), "下午".into()],
                None,
            )
            .expect("send poll");
        assert!(!poll.msg_id.is_empty());

        let signup = engine
            .send_signup_raffle_card(
                SELF_CONV_ID.to_string(),
                "报名抽签".into(),
                "".into(),
                FfiRaffleSubMode::Draw,
                1,
                2,
                None,
                None,
            )
            .expect("send signup raffle");
        engine
            .join_signup_raffle(signup.msg_id.clone())
            .expect("join signup");
        let finalized_json = engine
            .finalize_signup_raffle(signup.msg_id)
            .expect("finalize signup");
        assert!(finalized_json.contains("\"finalized\":true"));

        let blind = engine
            .send_blind_box_raffle_card(
                SELF_CONV_ID.to_string(),
                "盲盒".into(),
                "".into(),
                vec!["一等奖".into(), "谢谢参与".into()],
                FfiBlindBoxRevealMode::AfterAllDrawn,
                None,
            )
            .expect("send blind box");
        let revealed_json = engine
            .reveal_blind_box_raffle(blind.msg_id)
            .expect("reveal blind box");
        assert!(revealed_json.contains("\"revealed_seed\":\""));

        // 3. Broadcast text message queues offline for unknown colleague IDs.
        let col_a = id_to_hex(&[0x11u8; 32]);
        let col_b = id_to_hex(&[0x22u8; 32]);
        let report = engine
            .broadcast_text_message(vec![col_a, col_b], "群发通知".into())
            .expect("broadcast text");
        assert_eq!(report.outcomes.len(), 2);
        assert!(report.outcomes.iter().all(|o| matches!(
            o.status,
            FfiBroadcastStatus::QueuedOffline { .. } | FfiBroadcastStatus::Delivered { .. }
        )));

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_8e_drafts_governance_groups_transfers_media_calendar() {
        let dir = temp_data_dir("rete_ffi_session_8e");
        let engine = start_isolated_test_engine(&dir, "Session8E-Test").expect("start");

        // 1. Draft persistence on a fresh `self` conversation (auto-creates row safely).
        engine
            .save_draft(SELF_CONV_ID.to_string(), "下午三点开会".into(), None)
            .expect("save self draft");
        let drafts = engine.list_drafts().expect("list drafts");
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].content, "下午三点开会");
        assert_eq!(
            engine
                .get_draft(SELF_CONV_ID.to_string())
                .expect("get draft")
                .expect("present")
                .content,
            "下午三点开会"
        );
        // Blank draft without reply clears the stored row.
        engine
            .save_draft(SELF_CONV_ID.to_string(), "   ".into(), None)
            .expect("clear draft via blank save");
        assert!(engine.list_drafts().expect("list empty drafts").is_empty());

        // 2. Pin / mute governance.
        assert!(
            engine
                .set_conversation_muted(SELF_CONV_ID.to_string(), true)
                .expect("mute self")
        );
        assert!(
            engine
                .set_conversation_pinned(SELF_CONV_ID.to_string(), false)
                .expect("unpin self")
        );
        let conv = engine
            .list_conversations()
            .expect("convs")
            .into_iter()
            .find(|c| c.conv_id == SELF_CONV_ID)
            .expect("self conv");
        assert!(conv.is_muted);
        assert!(!conv.is_pinned);

        // 3. Group create, rename, add/remove members, publish announcement.
        let col_a = id_to_hex(&[0x31u8; 32]);
        let col_b = id_to_hex(&[0x32u8; 32]);
        let group = engine
            .create_group("项目讨论组".into(), vec![col_a.clone()])
            .expect("create group");
        assert_eq!(group.title, "项目讨论组");
        assert_eq!(group.member_user_ids.len(), 2);

        let updated = engine
            .update_group_members(
                group.group_id.clone(),
                vec![col_b.clone()],
                vec![col_a.clone()],
                Some("核心推进组".into()),
            )
            .expect("update group");
        assert_eq!(updated.title, "核心推进组");
        assert_eq!(updated.member_user_ids.len(), 2);
        assert!(updated.member_user_ids.contains(&col_b));
        assert!(!updated.member_user_ids.contains(&col_a));

        let with_ann = engine
            .publish_group_announcement(group.group_id.clone(), "周五前提交评审稿".into())
            .expect("publish announcement");
        assert_eq!(with_ann.announcement, "周五前提交评审稿");

        // 4. Transfer record delete/clear skips in-progress tasks + media wall + calendar jump.
        let core = engine.core_handle().expect("core");
        let uid_hex = id_to_hex(&core.user_id());
        let did_hex = id_to_hex(&core.device_id());
        let conv_id = group.conv_id.clone();
        let day1_ts = lm_storage::day_range_utc_ms(2026, 5, 10, 480)
            .expect("day1")
            .0
            + 3_600_000;
        let day2_ts = lm_storage::day_range_utc_ms(2026, 5, 12, 480)
            .expect("day2")
            .0
            + 7_200_000;

        engine
            .block_on(async move {
                core.storage()
                    .insert_message(
                        MessageRecord {
                            msg_id: "m_img_1".into(),
                            conv_id: conv_id.clone(),
                            sender_uid: uid_hex.clone(),
                            sender_did: did_hex.clone(),
                            msg_type: MessageType::Image,
                            content: "photo.png".into(),
                            reply_to_id: None,
                            status: MessageStatus::Sent,
                            created_at: day1_ts,
                            sort_ts: day1_ts,
                            extra_json: None,
                        },
                        None,
                    )
                    .await?;
                core.storage()
                    .insert_message(
                        MessageRecord {
                            msg_id: "m_file_1".into(),
                            conv_id: conv_id.clone(),
                            sender_uid: uid_hex.clone(),
                            sender_did: did_hex.clone(),
                            msg_type: MessageType::File,
                            content: "spec.pdf".into(),
                            reply_to_id: None,
                            status: MessageStatus::Sent,
                            created_at: day2_ts,
                            sort_ts: day2_ts,
                            extra_json: None,
                        },
                        None,
                    )
                    .await?;
                core.storage()
                    .insert_message(
                        MessageRecord {
                            msg_id: "m_active_1".into(),
                            conv_id: conv_id.clone(),
                            sender_uid: uid_hex,
                            sender_did: did_hex.clone(),
                            msg_type: MessageType::File,
                            content: "uploading.zip".into(),
                            reply_to_id: None,
                            status: MessageStatus::Sending,
                            created_at: day2_ts + 5_000,
                            sort_ts: day2_ts + 5_000,
                            extra_json: None,
                        },
                        None,
                    )
                    .await?;
                for (tid, mid, fname, state, ts) in [
                    (
                        "t_img_done",
                        "m_img_1",
                        "photo.png",
                        TransferState::Done,
                        day1_ts,
                    ),
                    (
                        "t_file_fail",
                        "m_file_1",
                        "spec.pdf",
                        TransferState::Failed,
                        day2_ts,
                    ),
                    (
                        "t_active",
                        "m_active_1",
                        "uploading.zip",
                        TransferState::Transferring,
                        day2_ts + 5_000,
                    ),
                ] {
                    core.storage()
                        .upsert_file_transfer(lm_storage::FileTransferRecord {
                            transfer_id: tid.into(),
                            msg_id: mid.into(),
                            direction: lm_storage::TransferDirection::Recv,
                            peer_did: did_hex.clone(),
                            file_name: fname.into(),
                            rel_path: String::new(),
                            total_size: 100,
                            chunk_size: 1024,
                            blake3_hash: None,
                            local_path: String::new(),
                            chunk_bitmap: Vec::new(),
                            transferred: 50,
                            state,
                            updated_at: ts,
                            has_remote_copy: false,
                        })
                        .await?;
                }
                Ok(())
            })
            .expect("seed media & transfers");

        let images = engine
            .query_conversation_media(group.conv_id.clone(), FfiMediaKindFilter::Images, 20, 0)
            .expect("query images");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].transfer.file_name, "photo.png");

        let files = engine
            .query_conversation_media(group.conv_id.clone(), FfiMediaKindFilter::Files, 20, 0)
            .expect("query files");
        assert_eq!(files.len(), 2);

        let active_days = engine
            .list_active_dates_in_month(group.conv_id.clone(), 2026, 5, 480)
            .expect("active days");
        assert!(active_days.contains(&10));
        assert!(active_days.contains(&12));

        let around = engine
            .get_messages_around(group.conv_id.clone(), day1_ts, 0, 1)
            .expect("messages around");
        assert_eq!(around.len(), 1);
        assert_eq!(around[0].msg_id, "m_file_1");

        // Deleting active transfer must fail cleanly; clearing ended preserves active task.
        assert!(engine.delete_transfer_record("t_active".into()).is_err());
        assert_eq!(
            engine
                .clear_transfer_records(FfiTransferCleanupScope::FailedAndCanceled)
                .expect("clear failed"),
            1
        );
        assert!(
            engine
                .delete_transfer_record("t_img_done".into())
                .expect("del done")
        );
        let left = engine.list_transfers().expect("remaining transfers");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].transfer_id, "t_active");

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn get_messages_returns_oldest_to_newest() {
        let dir = temp_data_dir("rete_ffi_msg_order");
        let engine = start_isolated_test_engine(&dir, "Order-Test").expect("engine should start");

        let core = engine.core_handle().expect("core handle");
        let uid_hex = id_to_hex(&core.user_id());
        let did_hex = id_to_hex(&core.device_id());
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(lm_storage::ConversationRecord {
                        conv_id: SELF_CONV_ID.to_string(),
                        conv_type: lm_storage::ConversationType::SelfChat,
                        title: "self".to_string(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: 3000,
                        is_hidden: false,
                    })
                    .await?;
                // Insert out of chronological order, including tied timestamps for msg_id tie-break.
                for (id, ts, text) in [
                    ("m_003", 3000, "third"),
                    ("m_001", 1000, "first"),
                    ("m_002b", 2000, "second-b"),
                    ("m_002a", 2000, "second-a"),
                ] {
                    core.storage()
                        .insert_message(
                            MessageRecord {
                                msg_id: id.to_string(),
                                conv_id: SELF_CONV_ID.to_string(),
                                sender_uid: uid_hex.clone(),
                                sender_did: did_hex.clone(),
                                msg_type: MessageType::Text,
                                content: text.to_string(),
                                reply_to_id: None,
                                status: MessageStatus::Sent,
                                created_at: ts,
                                sort_ts: ts,
                                extra_json: None,
                            },
                            None,
                        )
                        .await?;
                }
                Ok(())
            })
            .expect("seed messages");

        let all = engine
            .get_messages(SELF_CONV_ID.to_string(), 20, None)
            .expect("get_messages");
        let ids: Vec<&str> = all.iter().map(|m| m.msg_id.as_str()).collect();
        assert_eq!(ids, vec!["m_001", "m_002a", "m_002b", "m_003"]);

        let page = engine
            .get_messages(SELF_CONV_ID.to_string(), 2, None)
            .expect("latest page");
        let page_ids: Vec<&str> = page.iter().map(|m| m.msg_id.as_str()).collect();
        assert_eq!(page_ids, vec!["m_002b", "m_003"]);

        let older = engine
            .get_messages(SELF_CONV_ID.to_string(), 20, Some(3000))
            .expect("older page");
        let older_ids: Vec<&str> = older.iter().map(|m| m.msg_id.as_str()).collect();
        assert_eq!(older_ids, vec!["m_001", "m_002a", "m_002b"]);

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session12_ffi_delete_cleans_burn_media_and_masks_burn_messages_and_events() {
        let dir = temp_data_dir("rete_ffi_s12_burn");
        let engine = start_isolated_test_engine(&dir, "S12-Burn-FFI").expect("start");
        let core = engine.core_handle().expect("core");
        let burn_dir = core.storage().layout().burn_media_dir();
        let peer_hex = "ab".repeat(32);
        let conv_id = format!("dm:{peer_hex}");
        let now_ms = now_unix_ms() as i64;
        let media_path = burn_dir.join("m_ffi_burn_img.png");
        std::fs::write(&media_path, b"fake-png").expect("write burn png");

        let unrevealed_txt_extra = BurnExtra::new_unrevealed(30).to_extra_json().unwrap();
        let unrevealed_img_extra =
            BurnExtra::new_unrevealed_image(30, "m_ffi_burn_img.png".into(), "image/png".into(), 8)
                .to_extra_json()
                .unwrap();
        let expired_txt_extra = BurnExtra {
            ttl_secs: 10,
            revealed_at_ms: Some(now_ms - 20_000),
            expires_at_ms: Some(now_ms - 10_000),
            burned: false,
            media_file: None,
            media_mime: None,
            media_size: None,
        }
        .to_extra_json()
        .unwrap();

        let conv_clone = conv_id.clone();
        let peer_clone = peer_hex.clone();
        let u_txt = unrevealed_txt_extra.clone();
        let u_img = unrevealed_img_extra.clone();
        let e_txt = expired_txt_extra;
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: conv_clone.clone(),
                        conv_type: ConversationType::Dm,
                        title: "BurnPeer".into(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: now_ms,
                        is_hidden: false,
                    })
                    .await?;
                for (id, mt, content, extra, ts) in [
                    (
                        "m_ffi_burn_txt",
                        MessageType::Text,
                        "TOP_SECRET_TEXT",
                        u_txt,
                        now_ms - 2,
                    ),
                    (
                        "m_ffi_burn_img",
                        MessageType::Image,
                        "SECRET_IMG",
                        u_img,
                        now_ms - 1,
                    ),
                    (
                        "m_ffi_burn_exp",
                        MessageType::Text,
                        "EXPIRED_SECRET",
                        e_txt,
                        now_ms,
                    ),
                ] {
                    core.storage()
                        .insert_message(
                            MessageRecord {
                                msg_id: id.into(),
                                conv_id: conv_clone.clone(),
                                sender_uid: peer_clone.clone(),
                                sender_did: "cd".repeat(32),
                                msg_type: mt,
                                content: content.into(),
                                reply_to_id: None,
                                status: MessageStatus::Delivered,
                                created_at: ts,
                                sort_ts: ts,
                                extra_json: Some(extra),
                            },
                            None,
                        )
                        .await?;
                }
                Ok(())
            })
            .expect("seed burn messages");

        // 1. Conversation preview is masked.
        let conv = engine
            .list_conversations()
            .expect("list convs")
            .into_iter()
            .find(|c| c.conv_id == conv_id)
            .expect("conv exists");
        assert_eq!(
            conv.last_msg_preview.as_deref(),
            Some(BURN_DESTROYED_PLACEHOLDER)
        );

        // 2. get_messages masks unrevealed and expired burn messages and strips media_file.
        let msgs = engine
            .get_messages(conv_id.clone(), 20, None)
            .expect("msgs");
        let txt_msg = msgs.iter().find(|m| m.msg_id == "m_ffi_burn_txt").unwrap();
        assert_eq!(txt_msg.content, BURN_TEXT_PLACEHOLDER);
        let img_msg = msgs.iter().find(|m| m.msg_id == "m_ffi_burn_img").unwrap();
        assert_eq!(img_msg.content, lm_core::BURN_IMAGE_PLACEHOLDER);
        assert!(
            !img_msg
                .extra_json
                .as_deref()
                .unwrap_or("")
                .contains("media_file")
        );
        let exp_msg = msgs.iter().find(|m| m.msg_id == "m_ffi_burn_exp").unwrap();
        assert_eq!(exp_msg.content, BURN_DESTROYED_PLACEHOLDER);

        // 3. map_core_event masks MessageReceived and maps BurnStateUpdated / MessageBurned.
        let self_uid_hex = id_to_hex(&engine.core_handle().expect("core").user_id());
        let ev_recv = map_core_event(
            CoreEvent::MessageReceived {
                message: MessageRecord {
                    msg_id: "m_ev_burn".into(),
                    conv_id: conv_id.clone(),
                    sender_uid: peer_hex,
                    sender_did: "cd".repeat(32),
                    msg_type: MessageType::Text,
                    content: "LEAK_ME_NOT".into(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: Some(unrevealed_txt_extra),
                },
                is_auto_reply: false,
            },
            &self_uid_hex,
        );
        assert!(matches!(
            ev_recv,
            Some(FfiCoreEvent::MessageReceived { message, .. })
                if message.content == BURN_TEXT_PLACEHOLDER
        ));

        let ev_state = map_core_event(
            CoreEvent::BurnStateUpdated {
                conv_id: conv_id.clone(),
                msg_id: "m_ffi_burn_img".into(),
                extra_json: unrevealed_img_extra.clone(),
            },
            &self_uid_hex,
        );
        assert!(matches!(
            ev_state,
            Some(FfiCoreEvent::BurnStateUpdated { extra_json, .. })
                if !extra_json.contains("media_file")
        ));

        let ev_burned = map_core_event(
            CoreEvent::MessageBurned {
                conv_id,
                msg_id: "m_ffi_burn_img".into(),
                extra_json: unrevealed_img_extra,
            },
            &self_uid_hex,
        );
        assert!(matches!(
            ev_burned,
            Some(FfiCoreEvent::MessageBurned { extra_json, .. })
                if extra_json.contains("\"burned\":true") && !extra_json.contains("media_file")
        ));

        // 4. delete_message delegates to core.delete_message and removes burn_media file.
        assert!(
            engine
                .delete_message("m_ffi_burn_img".into())
                .expect("delete")
        );
        assert!(
            !media_path.exists(),
            "FFI delete_message must remove burn_media file"
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session16_event_pump_caps_discrete_queue_and_folds_lagged() {
        let pump = EventPump::new(Duration::from_millis(50));
        let overflow = 50usize;
        for i in 0..(MAX_DISCRETE_EVENTS + overflow) {
            pump.push(FfiCoreEvent::GroupUpdated {
                group_id: format!("g_{i}"),
            });
        }

        // Direct EventsLagged folds into the single existing marker without exceeding cap.
        pump.push(FfiCoreEvent::EventsLagged { skipped: 10 });

        let batch = pump.next_batch().expect("batch");
        assert_eq!(batch.len(), MAX_DISCRETE_EVENTS);
        let lagged: Vec<u64> = batch
            .iter()
            .filter_map(|e| match e {
                FfiCoreEvent::EventsLagged { skipped } => Some(*skipped),
                _ => None,
            })
            .collect();
        // First overflow drops 2 oldest items to insert marker; remaining 49 drop 1 each -> 51 + 10 = 61.
        assert_eq!(lagged, vec![61]);

        let last_non_lagged = batch.iter().rev().find_map(|e| match e {
            FfiCoreEvent::GroupUpdated { group_id } => Some(group_id.as_str()),
            _ => None,
        });
        assert_eq!(
            last_non_lagged,
            Some(format!("g_{}", MAX_DISCRETE_EVENTS + overflow - 1).as_str())
        );

        // Refill completely without an existing marker and push EventsLagged directly.
        for i in 0..MAX_DISCRETE_EVENTS {
            pump.push(FfiCoreEvent::GroupUpdated {
                group_id: format!("h_{i}"),
            });
        }
        pump.push(FfiCoreEvent::EventsLagged { skipped: 5 });
        let batch2 = pump.next_batch().expect("batch2");
        assert_eq!(batch2.len(), MAX_DISCRETE_EVENTS);
        let lagged2: Vec<u64> = batch2
            .iter()
            .filter_map(|e| match e {
                FfiCoreEvent::EventsLagged { skipped } => Some(*skipped),
                _ => None,
            })
            .collect();
        assert_eq!(lagged2, vec![6]);
        pump.close();
    }

    #[test]
    fn session16_send_file_group_and_offline_self_fallback_and_hidden_decouple() {
        let dir = temp_data_dir("rete_ffi_s16_send_file");
        let engine = start_isolated_test_engine(&dir, "S16-Send").expect("start");

        let sample_file = dir.join("sample_s16.txt");
        std::fs::write(&sample_file, b"hello session 16").expect("write sample");
        let sample_path = sample_file.to_string_lossy().into_owned();

        // Invalid targets fail cleanly.
        assert!(matches!(
            engine.send_file("grp:   ".into(), sample_path.clone()),
            Err(FfiError::InvalidArgument { .. })
        ));
        assert!(matches!(
            engine.send_file("unknown:123".into(), sample_path.clone()),
            Err(FfiError::InvalidArgument { .. })
        ));

        // 1. Offline `self` file send falls back to enqueue_local_only_self_file.
        let self_queued = engine
            .send_file(SELF_CONV_ID.to_string(), sample_path.clone())
            .expect("self offline file fallback");
        assert_eq!(self_queued.file_name, "sample_s16.txt");

        // Wait briefly for background BLAKE3 hashing / Send/Done finalization.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let rows = engine
                .list_transfers_for_conversation(SELF_CONV_ID.to_string())
                .expect("self transfers");
            if rows.iter().any(|r| {
                r.transfer_id == self_queued.transfer_id && r.state == FfiTransferState::Done
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "local-only self file did not finalize to Done"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        // 2. Group file send works with `grp:<group_id>` even when no members are online.
        let col_a = id_to_hex(&[0x44u8; 32]);
        let group = engine
            .create_group("S16文件群".into(), vec![col_a])
            .expect("create group");
        let grp_queued = engine
            .send_file(group.conv_id.clone(), sample_path.clone())
            .expect("group file send");
        assert_eq!(grp_queued.file_name, "sample_s16.txt");

        // 3. Clearing Transfer Center hides ended rows from `list_transfers()` only;
        //    conversation transfers and 7-day protected outgoing paths keep them.
        assert!(
            engine
                .clear_transfer_records(FfiTransferCleanupScope::AllEnded)
                .expect("clear all ended")
                >= 2
        );
        assert!(engine.list_transfers().expect("list_transfers").is_empty());

        let grp_conv_transfers = engine
            .list_transfers_for_conversation(group.conv_id.clone())
            .expect("conv transfers");
        assert_eq!(grp_conv_transfers.len(), 1);
        assert_eq!(
            grp_conv_transfers[0].conv_id.as_deref(),
            Some(group.conv_id.as_str())
        );
        assert_eq!(grp_conv_transfers[0].transfer_id, grp_queued.transfer_id);

        let protected = engine
            .list_protected_outgoing_paths(7)
            .expect("protected outgoing paths");
        assert!(
            protected.iter().any(|p| p == &sample_path),
            "unclaimed 7-day send cache must stay protected after clearing Transfer Center"
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session16_conversation_governance_and_close_poll_card() {
        let dir = temp_data_dir("rete_ffi_s16_gov");
        let engine = start_isolated_test_engine(&dir, "S16-Gov").expect("start");

        // `self` cannot be hidden or deleted.
        assert!(matches!(
            engine.hide_conversation(SELF_CONV_ID.to_string()),
            Err(FfiError::InvalidArgument { .. })
        ));
        assert!(matches!(
            engine.delete_conversation(SELF_CONV_ID.to_string()),
            Err(FfiError::InvalidArgument { .. })
        ));

        // Seed a DM conversation with 1 message.
        let peer_hex = id_to_hex(&[0x77u8; 32]);
        let dm_conv = format!("dm:{peer_hex}");
        let core = engine.core_handle().expect("core");
        let dm_seed = dm_conv.clone();
        let peer_seed = peer_hex.clone();
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: dm_seed.clone(),
                        conv_type: ConversationType::Dm,
                        title: "GovPeer".into(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 1,
                        last_msg_id: None,
                        last_msg_at: 1_000,
                        is_hidden: false,
                    })
                    .await?;
                core.storage()
                    .insert_message(
                        MessageRecord {
                            msg_id: "m_gov_1".into(),
                            conv_id: dm_seed,
                            sender_uid: peer_seed,
                            sender_did: id_to_hex(&[0x78u8; 32]),
                            msg_type: MessageType::Text,
                            content: "hello gov".into(),
                            reply_to_id: None,
                            status: MessageStatus::Delivered,
                            created_at: 1_000,
                            sort_ts: 1_000,
                            extra_json: None,
                        },
                        None,
                    )
                    .await?;
                Ok(())
            })
            .expect("seed dm");

        assert!(engine.hide_conversation(dm_conv.clone()).expect("hide dm"));
        assert!(
            !engine
                .list_conversations()
                .expect("convs after hide")
                .iter()
                .any(|c| c.conv_id == dm_conv)
        );
        assert_eq!(
            engine
                .clear_conversation_messages(dm_conv.clone())
                .expect("clear dm"),
            1
        );
        assert!(
            engine
                .get_messages(dm_conv.clone(), 20, None)
                .expect("empty after clear")
                .is_empty()
        );
        assert!(
            engine
                .delete_conversation(dm_conv.clone())
                .expect("delete dm")
        );
        assert!(
            !engine
                .list_conversations()
                .expect("convs after delete")
                .iter()
                .any(|c| c.conv_id == dm_conv)
        );

        // Close poll card.
        let poll = engine
            .send_poll_card(
                SELF_CONV_ID.to_string(),
                FfiPollMode::Single,
                "会议时间".into(),
                "".into(),
                vec!["周二".into(), "周三".into()],
                None,
            )
            .expect("send poll");
        let closed_json = engine
            .close_poll_card(poll.msg_id.clone())
            .expect("close poll");
        assert!(closed_json.contains("\"closed\":true"));
        let stored_poll = engine
            .get_messages(SELF_CONV_ID.to_string(), 20, None)
            .expect("msgs")
            .into_iter()
            .find(|m| m.msg_id == poll.msg_id)
            .expect("poll msg");
        assert!(
            stored_poll
                .extra_json
                .as_deref()
                .unwrap_or("")
                .contains("\"closed\":true")
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session16_enrich_message_extra_for_ffi_adds_signup_computed_outcome() {
        assert_eq!(enrich_message_extra_for_ffi("m1", None), None);
        let non_raffle = r#"{"kind":"poll","title":"t"}"#.to_string();
        assert_eq!(
            enrich_message_extra_for_ffi("m1", Some(non_raffle.clone())),
            Some(non_raffle)
        );

        let uid_a = id_to_hex(&[0x01u8; 32]);
        let uid_b = id_to_hex(&[0x02u8; 32]);
        let uid_c = id_to_hex(&[0x03u8; 32]);
        let mut participants = std::collections::BTreeMap::new();
        participants.insert(
            uid_a.clone(),
            lm_core::RaffleSignupParticipant {
                nonce_hex: id_to_hex(&[0x11u8; 32]),
                joined_at: 100,
            },
        );
        participants.insert(
            uid_b.clone(),
            lm_core::RaffleSignupParticipant {
                nonce_hex: id_to_hex(&[0x22u8; 32]),
                joined_at: 101,
            },
        );
        participants.insert(
            uid_c.clone(),
            lm_core::RaffleSignupParticipant {
                nonce_hex: id_to_hex(&[0x33u8; 32]),
                joined_at: 102,
            },
        );

        for sub_mode in [
            lm_core::RaffleSubMode::Draw,
            lm_core::RaffleSubMode::Order,
            lm_core::RaffleSubMode::Group,
        ] {
            let raffle = lm_core::RaffleCardExtra {
                kind: "raffle".to_string(),
                mode: lm_core::RaffleCardMode::Signup,
                title: "测试抽签".to_string(),
                description: String::new(),
                sub_mode: Some(sub_mode),
                draw_count: 1,
                group_count: 2,
                max_participants: None,
                participants: participants.clone(),
                finalized_participants: vec![uid_a.clone(), uid_b.clone(), uid_c.clone()],
                reveal_mode: None,
                pool: Vec::new(),
                seed_commit: String::new(),
                host_seed_local: None,
                revealed_seed: None,
                draws: std::collections::BTreeMap::new(),
                finalized: true,
                finalized_at: 200,
            };
            let raw = serde_json::to_string(&raffle).expect("serialize raffle");
            let expected = lm_core::compute_signup_outcome("msg_s16_raffle", &raffle)
                .expect("expected outcome");

            let enriched =
                enrich_message_extra_for_ffi("msg_s16_raffle", Some(raw)).expect("enriched extra");
            let val: serde_json::Value = serde_json::from_str(&enriched).expect("parse enriched");
            let co = val
                .get("computed_outcome")
                .expect("computed_outcome must exist");
            assert_eq!(co.get("verified").and_then(|v| v.as_bool()), Some(true));
            let expected_short: String = expected.combined_seed_hex.chars().take(12).collect();
            assert_eq!(
                co.get("combined_seed_short").and_then(|v| v.as_str()),
                Some(expected_short.as_str())
            );
            assert_eq!(
                co.get("winners"),
                Some(&serde_json::to_value(&expected.winners).expect("winners"))
            );
            assert_eq!(
                co.get("shuffled_uids"),
                Some(&serde_json::to_value(&expected.shuffled_uids).expect("shuffled"))
            );
            assert_eq!(
                co.get("groups"),
                Some(&serde_json::to_value(&expected.groups).expect("groups"))
            );

            // CardUpdated event mapping must also carry computed_outcome.
            let raw_ev = serde_json::to_string(&raffle).expect("serialize raffle ev");
            let ev = map_core_event(
                CoreEvent::CardUpdated {
                    msg_id: "msg_s16_raffle".into(),
                    conv_id: "grp:g1".into(),
                    extra_json: raw_ev,
                },
                &uid_a,
            );
            assert!(matches!(
                ev,
                Some(FfiCoreEvent::CardUpdated { extra_json, .. })
                    if extra_json.contains("\"computed_outcome\"")
            ));
        }

        // Verify SQLite never stores computed_outcome after finalize_signup_raffle while FFI returns it.
        let dir = temp_data_dir("rete_ffi_s16_raffle_db");
        let engine = start_isolated_test_engine(&dir, "S16-Raffle").expect("start");
        let signup = engine
            .send_signup_raffle_card(
                SELF_CONV_ID.to_string(),
                "DB只读富化测试".into(),
                "".into(),
                FfiRaffleSubMode::Draw,
                1,
                2,
                None,
                None,
            )
            .expect("send signup");
        engine
            .join_signup_raffle(signup.msg_id.clone())
            .expect("join signup");
        let finalized_json = engine
            .finalize_signup_raffle(signup.msg_id.clone())
            .expect("finalize signup");
        assert!(finalized_json.contains("\"computed_outcome\""));

        let fetched = engine
            .get_messages(SELF_CONV_ID.to_string(), 20, None)
            .expect("get_messages")
            .into_iter()
            .find(|m| m.msg_id == signup.msg_id)
            .expect("raffle msg");
        assert!(
            fetched
                .extra_json
                .as_deref()
                .unwrap_or("")
                .contains("\"computed_outcome\"")
        );

        let core = engine.core_handle().expect("core");
        let mid = signup.msg_id;
        let db_row = engine
            .block_on(async move { Ok(core.storage().get_message(mid).await?) })
            .expect("db get_message")
            .expect("row exists");
        assert!(
            !db_row
                .extra_json
                .as_deref()
                .unwrap_or("")
                .contains("\"computed_outcome\""),
            "computed_outcome must remain strictly read-only at FFI exit and never persist to SQLite"
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session17_burn_ffi_apis_sanitization_and_capability_bit() {
        assert!(lm_proto::has_capability(
            lm_proto::CAP_DEFAULT_ANDROID,
            lm_proto::CAP_BURN_MESSAGE
        ));

        let dir = temp_data_dir("rete_ffi_s17_burn");
        let engine = start_isolated_test_engine(&dir, "S17-Burn-FFI").expect("start");
        let core = engine.core_handle().expect("core");
        let self_uid_hex = id_to_hex(&core.user_id());
        let self_did_hex = id_to_hex(&core.device_id());
        let peer_hex = "55".repeat(32);
        let conv_id = format!("dm:{peer_hex}");
        let burn_dir = core.storage().layout().burn_media_dir();
        std::fs::create_dir_all(&burn_dir).expect("create burn_media");

        let png_1x1: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        // 1. send_burn_text_message & send_burn_image_message reject invalid targets / oversize files.
        let oversize = dir.join("too_big.png");
        std::fs::write(&oversize, vec![0u8; MAX_BURN_IMAGE_WIRE_BYTES + 1])
            .expect("write oversize");
        assert!(matches!(
            engine.send_burn_image_message(
                peer_hex.clone(),
                oversize.to_string_lossy().into_owned(),
                30,
                None,
            ),
            Err(FfiError::InvalidArgument { .. })
        ));
        assert!(matches!(
            engine.send_burn_image_message(
                peer_hex.clone(),
                dir.to_string_lossy().into_owned(),
                30,
                None,
            ),
            Err(FfiError::InvalidArgument { .. })
        ));
        assert!(
            engine
                .send_burn_text_message(self_uid_hex.clone(), "hi".into(), 30, None)
                .is_err()
        );

        // Offline peer queues burn text & image in outbox cleanly (queued_offline = true).
        let small_png = dir.join("small.png");
        std::fs::write(&small_png, &png_1x1).expect("write small png");
        let queued_txt = engine
            .send_burn_text_message(peer_hex.clone(), "secret".into(), 30, None)
            .expect("offline burn text queues");
        assert!(queued_txt.queued_offline);
        let queued_img = engine
            .send_burn_image_message(
                peer_hex.clone(),
                small_png.to_string_lossy().into_owned(),
                30,
                None,
            )
            .expect("offline burn image queues");
        assert!(queued_img.queued_offline);
        let sent_queued_bytes = engine
            .read_burn_image(queued_img.msg_id.clone())
            .expect("sender can read newly queued burn image");
        assert_eq!(sent_queued_bytes.mime, "image/png");
        assert_eq!(sent_queued_bytes.bytes, png_1x1);
        assert!(
            engine
                .burn_message_now(queued_img.msg_id)
                .expect("burn queued img")
        );
        assert!(
            engine
                .burn_message_now(queued_txt.msg_id)
                .expect("burn queued txt")
        );

        // 2. Seed sender/receiver unrevealed, expired, and burned records.
        let now_ms = now_unix_ms() as i64;
        std::fs::write(burn_dir.join("m_sent_img.png"), &png_1x1).expect("write sent img");
        std::fs::write(burn_dir.join("m_recv_img.png"), &png_1x1).expect("write recv img");
        std::fs::write(burn_dir.join("m_exp_img.png"), &png_1x1).expect("write exp img");

        let sent_txt_extra = BurnExtra::new_unrevealed(30).to_extra_json().unwrap();
        let sent_img_extra = BurnExtra::new_unrevealed_image(
            30,
            "m_sent_img.png".into(),
            "image/png".into(),
            png_1x1.len() as u64,
        )
        .to_extra_json()
        .unwrap();
        let recv_txt_extra = BurnExtra::new_unrevealed(30).to_extra_json().unwrap();
        let recv_img_extra = BurnExtra::new_unrevealed_image(
            30,
            "m_recv_img.png".into(),
            "image/png".into(),
            png_1x1.len() as u64,
        )
        .to_extra_json()
        .unwrap();
        let exp_img_extra = BurnExtra {
            ttl_secs: 10,
            revealed_at_ms: Some(now_ms - 15_000),
            expires_at_ms: Some(now_ms - 5_000),
            burned: false,
            media_file: Some("m_exp_img.png".into()),
            media_mime: Some("image/png".into()),
            media_size: Some(png_1x1.len() as u64),
        }
        .to_extra_json()
        .unwrap();
        let burned_extra = BurnExtra {
            ttl_secs: 30,
            revealed_at_ms: Some(now_ms - 40_000),
            expires_at_ms: Some(now_ms - 10_000),
            burned: true,
            media_file: None,
            media_mime: None,
            media_size: None,
        }
        .to_extra_json()
        .unwrap();

        let conv_seed = conv_id.clone();
        let self_uid_seed = self_uid_hex.clone();
        let self_did_seed = self_did_hex.clone();
        let peer_seed = peer_hex.clone();
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: conv_seed.clone(),
                        conv_type: ConversationType::Dm,
                        title: "BurnS17".into(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: now_ms,
                        is_hidden: false,
                    })
                    .await?;
                for (id, sender, mt, content, extra, ts) in [
                    (
                        "m_sent_txt",
                        self_uid_seed.as_str(),
                        MessageType::Text,
                        "SENDER_CAN_SEE_OWN",
                        sent_txt_extra,
                        now_ms - 6,
                    ),
                    (
                        "m_sent_img",
                        self_uid_seed.as_str(),
                        MessageType::Image,
                        lm_core::BURN_IMAGE_PLACEHOLDER,
                        sent_img_extra,
                        now_ms - 5,
                    ),
                    (
                        "m_recv_txt",
                        peer_seed.as_str(),
                        MessageType::Text,
                        "RECEIVER_SECRET_TEXT",
                        recv_txt_extra,
                        now_ms - 4,
                    ),
                    (
                        "m_recv_img",
                        peer_seed.as_str(),
                        MessageType::Image,
                        lm_core::BURN_IMAGE_PLACEHOLDER,
                        recv_img_extra,
                        now_ms - 3,
                    ),
                    (
                        "m_exp_img",
                        peer_seed.as_str(),
                        MessageType::Image,
                        lm_core::BURN_IMAGE_PLACEHOLDER,
                        exp_img_extra,
                        now_ms - 2,
                    ),
                    (
                        "m_burned_sent",
                        self_uid_seed.as_str(),
                        MessageType::Text,
                        "STALE_SENDER_TEXT",
                        burned_extra,
                        now_ms - 1,
                    ),
                ] {
                    core.storage()
                        .insert_message(
                            MessageRecord {
                                msg_id: id.into(),
                                conv_id: conv_seed.clone(),
                                sender_uid: sender.into(),
                                sender_did: self_did_seed.clone(),
                                msg_type: mt,
                                content: content.into(),
                                reply_to_id: None,
                                status: MessageStatus::Delivered,
                                created_at: ts,
                                sort_ts: ts,
                                extra_json: Some(extra),
                            },
                            None,
                        )
                        .await?;
                }
                Ok(())
            })
            .expect("seed s17 burn messages");

        // 3. Sender keeps own unrevealed text content (minus media_file), receiver is masked, burned is masked for both.
        let msgs = engine
            .get_messages(conv_id.clone(), 20, None)
            .expect("get_messages");
        let sent_txt = msgs.iter().find(|m| m.msg_id == "m_sent_txt").unwrap();
        assert_eq!(sent_txt.content, "SENDER_CAN_SEE_OWN");
        let sent_img = msgs.iter().find(|m| m.msg_id == "m_sent_img").unwrap();
        assert!(
            !sent_img
                .extra_json
                .as_deref()
                .unwrap_or("")
                .contains("media_file")
        );
        let recv_txt = msgs.iter().find(|m| m.msg_id == "m_recv_txt").unwrap();
        assert_eq!(recv_txt.content, BURN_TEXT_PLACEHOLDER);
        let burned_sent = msgs.iter().find(|m| m.msg_id == "m_burned_sent").unwrap();
        assert_eq!(burned_sent.content, BURN_DESTROYED_PLACEHOLDER);

        // 4. Sender CAN preview own unrevealed burn image bytes in memory.
        let sent_data = engine
            .read_burn_image("m_sent_img".into())
            .expect("sender can preview own burn image");
        assert_eq!(sent_data.mime, "image/png");
        assert_eq!(sent_data.bytes, png_1x1);

        // 5. Receiver CANNOT read unrevealed burn image.
        assert!(engine.read_burn_image("m_recv_img".into()).is_err());

        // 6. Receiver reveals burn text & image -> atomic sanitized content + extra_json without media_file.
        let rev_txt = engine
            .reveal_burn_message("m_recv_txt".into())
            .expect("reveal text");
        assert_eq!(rev_txt.content, "RECEIVER_SECRET_TEXT");
        assert!(rev_txt.extra_json.contains("\"revealed_at_ms\":"));
        let rev_img = engine
            .reveal_burn_message("m_recv_img".into())
            .expect("reveal image");
        assert!(!rev_img.extra_json.contains("media_file"));

        let msgs_after_rev = engine
            .get_messages(conv_id, 20, None)
            .expect("get_messages after reveal");
        let recv_txt_after = msgs_after_rev
            .iter()
            .find(|m| m.msg_id == "m_recv_txt")
            .unwrap();
        assert_eq!(recv_txt_after.content, "RECEIVER_SECRET_TEXT");
        let recv_img_after = msgs_after_rev
            .iter()
            .find(|m| m.msg_id == "m_recv_img")
            .unwrap();
        assert!(
            !recv_img_after
                .extra_json
                .as_deref()
                .unwrap_or("")
                .contains("media_file")
        );

        let recv_data = engine
            .read_burn_image("m_recv_img".into())
            .expect("receiver can read revealed burn image");
        assert_eq!(recv_data.mime, "image/png");
        assert_eq!(recv_data.bytes, png_1x1);

        // 7. Expired image triggers automatic burn_message_now and rejects read + deletes file.
        assert!(engine.read_burn_image("m_exp_img".into()).is_err());
        assert!(!burn_dir.join("m_exp_img.png").exists());

        // 8. burn_message_now destroys message and subsequent read fails.
        assert!(
            engine
                .burn_message_now("m_recv_img".into())
                .expect("burn now")
        );
        assert!(engine.read_burn_image("m_recv_img".into()).is_err());
        assert!(!burn_dir.join("m_recv_img.png").exists());

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session18_send_group_text_and_unread_mention_type() {
        let dir = temp_data_dir("rete_ffi_s18_mentions");
        let engine = start_isolated_test_engine(&dir, "S18-Mentions").expect("start");
        let core = engine.core_handle().expect("core");
        let self_uid = core.user_id();
        let self_uid_hex = id_to_hex(&self_uid);
        let peer_a = [0xA1u8; 32];
        let peer_a_hex = id_to_hex(&peer_a);
        let peer_b = [0xB2u8; 32];
        let peer_b_hex = id_to_hex(&peer_b);

        // Validation errors on blank group_id and invalid hex mention entry.
        assert!(matches!(
            engine.send_group_text("   ".into(), "hi".into(), None, vec![], false),
            Err(FfiError::InvalidArgument { .. })
        ));
        assert!(matches!(
            engine.send_group_text(
                "grp1".into(),
                "hi".into(),
                None,
                vec!["bad-hex".into()],
                false
            ),
            Err(FfiError::InvalidArgument { .. })
        ));

        let group = engine
            .create_group(
                "S18提及测试群".into(),
                vec![peer_a_hex.clone(), peer_b_hex.clone()],
            )
            .expect("create group");

        // send_group_text persists structured limes_mentions with peer UIDs and all=true, excluding self.
        let sent = engine
            .send_group_text(
                group.group_id.clone(),
                "@所有人 @同事A 请核对".into(),
                None,
                vec![self_uid_hex.clone(), peer_a_hex.clone(), peer_a_hex.clone()],
                true,
            )
            .expect("send_group_text");
        let stored_sent = engine
            .get_messages(group.conv_id.clone(), 20, None)
            .expect("get_messages")
            .into_iter()
            .find(|m| m.msg_id == sent.msg_id)
            .expect("sent msg");
        let parsed =
            lm_core::MentionsExtra::parse(stored_sent.extra_json.as_deref().expect("extra_json"))
                .expect("parse mentions");
        assert!(parsed.all);
        assert_eq!(parsed.user_ids, vec![peer_a_hex.clone()]);

        // Direct mention-only send (mention_all = false).
        let sent_direct = engine
            .send_group_text(
                group.group_id.clone(),
                "@同事B 看一下".into(),
                Some(sent.msg_id),
                vec![peer_b_hex.clone()],
                false,
            )
            .expect("send_group_text direct");
        let stored_direct = engine
            .get_messages(group.conv_id.clone(), 20, None)
            .expect("get_messages")
            .into_iter()
            .find(|m| m.msg_id == sent_direct.msg_id)
            .expect("direct msg");
        let parsed_direct =
            lm_core::MentionsExtra::parse(stored_direct.extra_json.as_deref().expect("extra_json"))
                .expect("parse direct mentions");
        assert!(!parsed_direct.all);
        assert_eq!(parsed_direct.user_ids, vec![peer_b_hex.clone()]);

        let conv_id = group.conv_id.clone();
        let peer_did = id_to_hex(&[0xC3u8; 32]);
        let base_ts = now_unix_ms() as i64 + 10_000;
        let mention_me_extra =
            lm_core::MentionsExtra::merge_into_extra_json(None, &[self_uid], false, &peer_a)
                .expect("me extra");
        let mention_all_extra =
            lm_core::MentionsExtra::merge_into_extra_json(None, &[], true, &peer_a)
                .expect("all extra");
        let self_mention_extra =
            serde_json::json!({"limes_mentions":{"user_ids":[self_uid_hex],"all":true}})
                .to_string();

        // Helper closure to set unread count and read back group unread_mention_type.
        let check_badge = |unread: i64| -> Option<String> {
            let core_c = engine.core_handle().expect("core");
            let cid = conv_id.clone();
            let gtitle = group.title.clone();
            engine
                .block_on(async move {
                    let mut conv = core_c
                        .storage()
                        .get_conversation(cid.clone())
                        .await?
                        .unwrap_or(ConversationRecord {
                            conv_id: cid,
                            conv_type: ConversationType::Group,
                            title: gtitle,
                            is_pinned: false,
                            is_muted: false,
                            unread_count: unread,
                            last_msg_id: None,
                            last_msg_at: base_ts,
                            is_hidden: false,
                        });
                    conv.unread_count = unread;
                    core_c.storage().upsert_conversation(conv).await?;
                    Ok(())
                })
                .expect("update unread");
            engine
                .list_conversations()
                .expect("list_conversations")
                .into_iter()
                .find(|c| c.conv_id == conv_id)
                .expect("group conv")
                .unread_mention_type
        };

        // Insert messages chronologically:
        // 1. @me (older)
        // 2. @all (newer)
        // 3. normal incoming (newest valid)
        // 4. self-sent @me+@all (must be skipped)
        // 5. recalled @me (must be skipped)
        // 6. system @me (must be skipped)
        let conv_seed = conv_id.clone();
        let peer_a_seed = peer_a_hex.clone();
        let peer_b_seed = peer_b_hex.clone();
        let self_seed = self_uid_hex.clone();
        let did_seed = peer_did.clone();
        engine
            .block_on(async move {
                for (id, sender, mt, status, content, extra, ts) in [
                    (
                        "m_s18_me",
                        peer_a_seed.as_str(),
                        MessageType::Text,
                        MessageStatus::Delivered,
                        "@我 旧",
                        Some(mention_me_extra.clone()),
                        base_ts + 1,
                    ),
                    (
                        "m_s18_all",
                        peer_b_seed.as_str(),
                        MessageType::Text,
                        MessageStatus::Delivered,
                        "@所有人",
                        Some(mention_all_extra),
                        base_ts + 2,
                    ),
                    (
                        "m_s18_plain",
                        peer_a_seed.as_str(),
                        MessageType::Text,
                        MessageStatus::Delivered,
                        "普通消息",
                        None,
                        base_ts + 3,
                    ),
                    (
                        "m_s18_self",
                        self_seed.as_str(),
                        MessageType::Text,
                        MessageStatus::Sent,
                        "我自己发的@我",
                        Some(self_mention_extra),
                        base_ts + 4,
                    ),
                    (
                        "m_s18_recalled",
                        peer_a_seed.as_str(),
                        MessageType::Text,
                        MessageStatus::Recalled,
                        "已撤回",
                        Some(mention_me_extra.clone()),
                        base_ts + 5,
                    ),
                    (
                        "m_s18_sys",
                        peer_b_seed.as_str(),
                        MessageType::System,
                        MessageStatus::Delivered,
                        "系统通知",
                        Some(mention_me_extra),
                        base_ts + 6,
                    ),
                ] {
                    core.storage()
                        .insert_message(
                            MessageRecord {
                                msg_id: id.into(),
                                conv_id: conv_seed.clone(),
                                sender_uid: sender.into(),
                                sender_did: did_seed.clone(),
                                msg_type: mt,
                                content: content.into(),
                                reply_to_id: None,
                                status,
                                created_at: ts,
                                sort_ts: ts,
                                extra_json: extra,
                            },
                            None,
                        )
                        .await?;
                }
                Ok(())
            })
            .expect("seed s18 messages");

        // unread_count = 0 -> None.
        assert_eq!(check_badge(0), None);
        // unread_count = 1 -> skips sys/recalled/self, inspects only m_s18_plain -> None.
        assert_eq!(check_badge(1), None);
        // unread_count = 2 -> inspects m_s18_plain + m_s18_all -> "all".
        assert_eq!(check_badge(2).as_deref(), Some("all"));
        // unread_count = 3 -> inspects m_s18_plain + m_s18_all + m_s18_me -> "me" takes precedence over "all".
        assert_eq!(check_badge(3).as_deref(), Some("me"));

        // mark_conversation_read clears unread count and badge.
        engine
            .mark_conversation_read(conv_id.clone())
            .expect("mark read");
        let after_read = engine
            .list_conversations()
            .expect("list_conversations")
            .into_iter()
            .find(|c| c.conv_id == conv_id)
            .expect("group conv");
        assert_eq!(after_read.unread_count, 0);
        assert_eq!(after_read.unread_mention_type, None);

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session19_list_group_read_counts_and_batched_conversation_previews() {
        let dir = temp_data_dir("rete_ffi_s19_batch");
        let engine = start_isolated_test_engine(&dir, "S19-Batch").expect("start engine");
        let core = engine.core_handle().expect("core");
        let self_uid_hex = id_to_hex(&core.user_id());
        let peer_a = id_to_hex(&[0x31u8; 32]);
        let peer_b = id_to_hex(&[0x32u8; 32]);
        let outsider = id_to_hex(&[0x39u8; 32]);
        let peer_did = id_to_hex(&[0x41u8; 32]);
        let gid = "grp_s19_reads".to_string();
        let grp_conv = format!("grp:{gid}");
        let dm_conv = format!("dm:{peer_a}");
        let base_ts = 1_750_000_000_000i64;

        // Empty inputs return immediately without error.
        assert!(
            engine
                .list_group_read_counts(gid.clone(), Vec::new())
                .expect("empty ids")
                .is_empty()
        );
        assert!(
            engine
                .list_group_read_counts("   ".to_string(), vec!["m1".into()])
                .expect("empty gid")
                .is_empty()
        );

        let gid_s = gid.clone();
        let grp_conv_s = grp_conv.clone();
        let dm_conv_s = dm_conv.clone();
        let self_s = self_uid_hex.clone();
        let pa_s = peer_a.clone();
        let pb_s = peer_b.clone();
        let out_s = outsider.clone();
        let did_s = peer_did.clone();
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: grp_conv_s.clone(),
                        conv_type: ConversationType::Group,
                        title: "S19 群聊".into(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: base_ts,
                        is_hidden: false,
                    })
                    .await?;
                core.storage()
                    .upsert_group_with_members(
                        lm_storage::GroupRecord {
                            group_id: gid_s.clone(),
                            conv_id: grp_conv_s.clone(),
                            owner_uid: self_s.clone(),
                            member_version: 1,
                            announcement: String::new(),
                            announcement_at: 0,
                            updated_at: base_ts,
                            avatar_hash: None,
                            description: String::new(),
                        },
                        vec![
                            lm_storage::GroupMemberRecord {
                                group_id: gid_s.clone(),
                                user_id: self_s.clone(),
                                role: lm_storage::GroupRole::Owner,
                                joined_at: base_ts,
                            },
                            lm_storage::GroupMemberRecord {
                                group_id: gid_s.clone(),
                                user_id: pa_s.clone(),
                                role: lm_storage::GroupRole::Member,
                                joined_at: base_ts,
                            },
                            lm_storage::GroupMemberRecord {
                                group_id: gid_s.clone(),
                                user_id: pb_s.clone(),
                                role: lm_storage::GroupRole::Member,
                                joined_at: base_ts,
                            },
                        ],
                    )
                    .await?;
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: dm_conv_s.clone(),
                        conv_type: ConversationType::Dm,
                        title: "同事 A".into(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: base_ts + 1,
                        is_hidden: false,
                    })
                    .await?;

                for (id, cid, content, ts) in [
                    ("m_s19_1", grp_conv_s.as_str(), "群消息一", base_ts + 10),
                    ("m_s19_2", grp_conv_s.as_str(), "群消息二", base_ts + 20),
                    ("m_s19_3", grp_conv_s.as_str(), "群消息三", base_ts + 30),
                    ("m_s19_dm", dm_conv_s.as_str(), "单聊预览文本", base_ts + 40),
                ] {
                    core.storage()
                        .insert_message(
                            MessageRecord {
                                msg_id: id.into(),
                                conv_id: cid.into(),
                                sender_uid: self_s.clone(),
                                sender_did: did_s.clone(),
                                msg_type: MessageType::Text,
                                content: content.into(),
                                reply_to_id: None,
                                status: MessageStatus::Sent,
                                created_at: ts,
                                sort_ts: ts,
                                extra_json: None,
                            },
                            None,
                        )
                        .await?;
                }

                // m_s19_1: read by self (excluded), peer_a, peer_b, outsider (excluded) => 2.
                // m_s19_2: read by peer_a twice (dedup) and outsider (excluded) => 1.
                // m_s19_3: no reads => omitted.
                core.storage()
                    .record_read_receipts(vec!["m_s19_1".into()], self_s, base_ts + 50)
                    .await?;
                core.storage()
                    .record_read_receipts(
                        vec!["m_s19_1".into(), "m_s19_2".into()],
                        pa_s.clone(),
                        base_ts + 51,
                    )
                    .await?;
                core.storage()
                    .record_read_receipts(vec!["m_s19_2".into()], pa_s, base_ts + 52)
                    .await?;
                core.storage()
                    .record_read_receipts(vec!["m_s19_1".into()], pb_s, base_ts + 53)
                    .await?;
                core.storage()
                    .record_read_receipts(
                        vec!["m_s19_1".into(), "m_s19_2".into()],
                        out_s,
                        base_ts + 54,
                    )
                    .await?;
                Ok(())
            })
            .expect("seed s19 data");

        let counts = engine
            .list_group_read_counts(
                gid,
                vec!["m_s19_1".into(), "m_s19_2".into(), "m_s19_3".into()],
            )
            .expect("list_group_read_counts");
        assert_eq!(
            counts,
            vec![
                FfiGroupReadCount {
                    msg_id: "m_s19_1".into(),
                    read_count: 2,
                },
                FfiGroupReadCount {
                    msg_id: "m_s19_2".into(),
                    read_count: 1,
                },
            ]
        );

        let convs = engine.list_conversations().expect("list_conversations");
        let grp_item = convs
            .iter()
            .find(|c| c.conv_id == grp_conv)
            .expect("group conv");
        assert_eq!(grp_item.last_msg_preview.as_deref(), Some("群消息三"));
        let dm_item = convs
            .iter()
            .find(|c| c.conv_id == dm_conv)
            .expect("dm conv");
        assert_eq!(dm_item.last_msg_preview.as_deref(), Some("单聊预览文本"));

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_23_group_profile_update_and_conversation_avatar() {
        let dir = temp_data_dir("rete_ffi_session_23");
        let engine = start_isolated_test_engine(&dir, "Session23-Test").expect("start");

        let created = engine
            .create_group("初始群名".into(), vec![])
            .expect("create group");
        assert_eq!(created.title, "初始群名");
        assert_eq!(created.description, "");
        assert_eq!(created.avatar_hash, None);

        let png_bytes = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 5, 6, 7, 8,
        ];
        let updated = engine
            .update_group_profile(
                created.group_id.clone(),
                Some("新群名".into()),
                Some("群职责简介".into()),
                Some(png_bytes.clone()),
                false,
            )
            .expect("update_group_profile");
        assert_eq!(updated.title, "新群名");
        assert_eq!(updated.description, "群职责简介");
        let expected_hash = updated
            .avatar_hash
            .clone()
            .expect("avatar_hash must be set after upload");
        assert_eq!(expected_hash.len(), 64);
        let core_cas = engine.core_handle().expect("core");
        let hash_for_cas = expected_hash.clone();
        let stored = engine
            .block_on(async move {
                Ok(core_cas
                    .storage()
                    .get_cas_object(hash_for_cas, 1)
                    .await?
                    .map(|(_, b)| b))
            })
            .expect("read cas");
        assert_eq!(stored, Some(png_bytes));

        let convs = engine.list_conversations().expect("list_conversations");
        let grp_conv = convs
            .iter()
            .find(|c| c.conv_id == created.conv_id)
            .expect("group conv present");
        assert_eq!(grp_conv.title, "新群名");
        assert_eq!(
            grp_conv.avatar_hash.as_deref(),
            Some(expected_hash.as_str())
        );

        let cleared = engine
            .update_group_profile(created.group_id.clone(), None, None, None, true)
            .expect("clear avatar");
        assert_eq!(cleared.avatar_hash, None);
        assert_eq!(cleared.description, "群职责简介");
        let conv_after_clear = engine
            .list_conversations()
            .expect("list_conversations after clear")
            .into_iter()
            .find(|c| c.conv_id == created.conv_id)
            .expect("group conv after clear");
        assert_eq!(conv_after_clear.avatar_hash, None);

        // Non-owner group update must fail with NotGroupOwner wording.
        let core = engine.core_handle().expect("core");
        engine
            .block_on(async move {
                core.storage()
                    .upsert_conversation(ConversationRecord {
                        conv_id: "grp:foreign_s23".into(),
                        conv_type: ConversationType::Group,
                        title: "外部群".into(),
                        is_pinned: false,
                        is_muted: false,
                        unread_count: 0,
                        last_msg_id: None,
                        last_msg_at: 1000,
                        is_hidden: false,
                    })
                    .await?;
                core.storage()
                    .upsert_group_with_members(
                        lm_storage::GroupRecord {
                            group_id: "foreign_s23".into(),
                            conv_id: "grp:foreign_s23".into(),
                            owner_uid: "f".repeat(64),
                            member_version: 1,
                            announcement: String::new(),
                            announcement_at: 0,
                            updated_at: 1000,
                            avatar_hash: None,
                            description: String::new(),
                        },
                        vec![],
                    )
                    .await?;
                Ok(())
            })
            .expect("seed foreign group");

        let err = engine
            .update_group_profile("foreign_s23".into(), Some("越权".into()), None, None, false)
            .expect_err("non-owner must fail");
        assert!(format!("{err}").contains("仅群主") || format!("{err}").contains("owner"));

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
