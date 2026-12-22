use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use lm_core::{
    BroadcastStatus, LimesCore, SELF_CONV_ID, SendMessageReport, TransferCleanupScope, dm_conv_id,
    hex_to_id, id_to_hex,
};
use lm_net::{PeerRoute, Route};
use lm_proto::UserId;
use lm_storage::{
    ConversationRecord, ConversationType, CustomStickerRecord, DraftRecord, FileTransferRecord,
    MessageRecord, MessageStatus, MessageType, PeerRecord, TransferDirection, TransferState,
    sanitize_file_name,
};
use tauri::{AppHandle, Emitter, State};
use tracing::{debug, info, warn};

use crate::dto::{
    AckMemberDto, AckNoticeCardDto, AppLockStatusDto, BroadcastOutcomeDto, BroadcastResultDto,
    ConversationDto, CustomStickerDto, DraftDto, DroppedItemInfoDto, GroupDto, GroupReadStatusDto,
    MessageDto, MessageReactionDto, NetworkStatusDto, PeerDto, PollCardDto, PollJielongEntryDto,
    PollOptionDto, RaffleBlindBoxDrawDto, RaffleCardDto, RaffleGroupTeamDto, RaffleParticipantDto,
    RaffleUnclaimedLotDto, ReplyPreviewDto, RevealFileResultDto, SelfProfileDto, TransferDto,
    UiConnectionKind, UiPresence, WorkbenchSnapshotDto, is_image_file_name, mime_for_image_name,
};
use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

const MAX_IMAGE_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
const MAX_INSPECT_FILES: usize = 50_000;

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn err_str(err: impl std::fmt::Display) -> String {
    crate::errors::humanize_error_msg(err)
}

fn parse_user_id(hex: &str) -> Result<UserId, String> {
    hex_to_id(hex).map_err(|_| "无效的联系人标识".to_string())
}

fn best_peer_display_name(peer: &PeerRecord) -> String {
    if !peer.remark.trim().is_empty() {
        peer.remark.clone()
    } else if !peer.display_name.trim().is_empty() {
        peer.display_name.clone()
    } else {
        peer.user_id.chars().take(10).collect()
    }
}

pub(crate) async fn build_peer_name_map(core: &LimesCore) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(peers) = core.storage().list_peers(true).await {
        for p in peers {
            map.insert(p.user_id.clone(), best_peer_display_name(&p));
        }
    }
    let self_uid = id_to_hex(&core.user_id());
    let (dn, _, _, _, _) = core.local_profile();
    map.entry(self_uid).or_insert(dn);
    map
}

pub(crate) fn build_device_route_maps(
    routes: &[PeerRoute],
) -> (HashMap<String, UiConnectionKind>, HashMap<String, String>) {
    let mut conn_map = HashMap::new();
    let mut name_map = HashMap::new();
    for r in routes {
        let did_hex = id_to_hex(&r.device_id);
        let kind = match r.route {
            Route::Direct(_) => UiConnectionKind::Direct,
            Route::Relayed { .. } => UiConnectionKind::Relayed,
        };
        conn_map.insert(did_hex.clone(), kind);
        name_map.insert(did_hex, r.display_name.clone());
    }
    (conn_map, name_map)
}

fn build_network_status_inner(core: &LimesCore) -> NetworkStatusDto {
    let routes = core.routes();
    let local_did = core.device_id();
    let mut online_users = HashSet::new();
    let mut online_devices = 0usize;
    for r in &routes {
        if r.device_id != local_did {
            online_devices += 1;
            online_users.insert(r.user_id);
        }
    }
    let relay_stats = core.relay_stats().unwrap_or(lm_net::RelayStats {
        active_streams: 0,
        max_relay_streams: 64,
        total_streams_served: 0,
        total_bytes_relayed: 0,
        rejected_streams: 0,
        idle_timeouts: 0,
        bridge_load: 0,
    });
    NetworkStatusDto::build(
        online_users.len(),
        online_devices,
        core.nic_snapshot(),
        core.is_relay_enabled(),
        core.relay_bytes_per_sec(),
        relay_stats,
        core.quic_addr().to_string(),
        core.discovery_addr().to_string(),
    )
}

fn message_preview_text(msg: &MessageRecord) -> String {
    if msg.status == MessageStatus::Recalled {
        return "[消息已撤回]".to_string();
    }
    if let Some(extra) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::StickerExtra::parse)
    {
        if extra.name.trim().is_empty() {
            return "[表情]".to_string();
        }
        return format!("[表情] {}", extra.name.trim());
    }
    if let Some(ack) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::AckNoticeExtra::parse)
    {
        if ack.title.trim().is_empty() {
            return format!("[确认通知] {}", msg.content);
        }
        return format!("[确认通知] {}", ack.title.trim());
    }
    if let Some(poll) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::PollCardExtra::parse)
    {
        let tag = if poll.mode == lm_core::PollMode::Jielong {
            "[接龙]"
        } else {
            "[投票]"
        };
        return format!("{tag} {}", poll.title.trim());
    }
    if let Some(raffle) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::RaffleCardExtra::parse)
    {
        let tag = if raffle.mode == lm_core::RaffleCardMode::BlindBox {
            "[盲盒抽签]"
        } else {
            "[互动抓阄]"
        };
        return format!("{tag} {}", raffle.title.trim());
    }
    match msg.msg_type {
        MessageType::Text | MessageType::System => msg.content.clone(),
        MessageType::Image => format!("[图片] {}", msg.content),
        MessageType::File => {
            if is_image_file_name(&msg.content) {
                format!("[图片] {}", msg.content)
            } else {
                format!("[文件] {}", msg.content)
            }
        }
        MessageType::Folder => {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&msg.content)
                && let Some(name) = val.get("folder_name").and_then(|v| v.as_str())
            {
                let count = val.get("total_files").and_then(|v| v.as_u64()).unwrap_or(0);
                return format!("[文件夹] {name} ({count} 项)");
            }
            format!("[文件夹] {}", msg.content)
        }
    }
}

async fn ensure_self_conversation_exists(core: &LimesCore) -> Result<(), String> {
    if core
        .storage()
        .get_conversation(SELF_CONV_ID.to_string())
        .await
        .map_err(err_str)?
        .is_none()
    {
        core.storage()
            .upsert_conversation(ConversationRecord {
                conv_id: SELF_CONV_ID.to_string(),
                conv_type: ConversationType::SelfChat,
                title: "我的设备（文件传输助手）".to_string(),
                is_pinned: true,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_unix_ms(),
            })
            .await
            .map_err(err_str)?;
    }
    Ok(())
}

async fn check_paths_exist_batch(paths: Vec<String>) -> Vec<bool> {
    if paths.is_empty() {
        return Vec::new();
    }
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|p| {
                let trimmed = p.trim();
                !trimmed.is_empty() && Path::new(trimmed).exists()
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

async fn list_all_transfers_inner(core: &LimesCore) -> Result<Vec<TransferDto>, String> {
    let records = core
        .storage()
        .list_all_file_transfers_with_conv()
        .await
        .map_err(err_str)?;
    let routes = core.routes();
    let (conn_map, dev_name_map) = build_device_route_maps(&routes);
    let peer_names = build_peer_name_map(core).await;
    let self_did_hex = id_to_hex(&core.device_id());

    let exist_flags = check_paths_exist_batch(
        records
            .iter()
            .map(|(rec, _)| rec.local_path.clone())
            .collect(),
    )
    .await;

    let mut out = Vec::with_capacity(records.len());
    for (idx, (rec, conv_id)) in records.into_iter().enumerate() {
        let conn_kind = conn_map
            .get(&rec.peer_did)
            .cloned()
            .unwrap_or(UiConnectionKind::Offline);
        let peer_name = if rec.peer_did == self_did_hex {
            "本机设备".to_string()
        } else if let Some(n) = dev_name_map.get(&rec.peer_did) {
            n.clone()
        } else if let Ok(Some(dev)) = core.storage().get_device(rec.peer_did.clone()).await {
            peer_names
                .get(&dev.user_id)
                .cloned()
                .unwrap_or(dev.device_name)
        } else {
            rec.peer_did.chars().take(10).collect()
        };
        let local_exists = exist_flags.get(idx).copied().unwrap_or(false);
        let visible_conv_id = conv_id.filter(|cid| cid != lm_storage::SHARE_CABINET_CONV_ID);
        out.push(TransferDto::from_record(
            rec,
            visible_conv_id,
            peer_name,
            conn_kind,
            local_exists,
        ));
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    Ok(out)
}

// ---------------------------------------------------------------------------
// 1. Snapshot & Network Status
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_workbench_snapshot(
    state: State<'_, DesktopAppState>,
) -> Result<WorkbenchSnapshotDto, String> {
    let core = &state.core;
    ensure_self_conversation_exists(core).await?;

    let (display_name, department, status_text, offline_notice, presence) = core.local_profile();
    let self_uid_hex = id_to_hex(&core.user_id());
    let self_did_hex = id_to_hex(&core.device_id());

    let self_profile = SelfProfileDto {
        user_id: self_uid_hex.clone(),
        device_id: self_did_hex,
        device_name: core.device_name(),
        display_name,
        department,
        avatar_hash: core.local_avatar_hash(),
        status_text,
        offline_notice,
        presence: presence.into(),
        has_master_user_key: core.has_master_user_key(),
        data_dir: state.data_dir.to_string_lossy().into_owned(),
    };

    let routes = core.routes();
    let mut routes_by_user: HashMap<String, Vec<PeerRoute>> = HashMap::new();
    for r in &routes {
        if r.device_id != core.device_id() {
            routes_by_user
                .entry(id_to_hex(&r.user_id))
                .or_default()
                .push(r.clone());
        }
    }

    let peer_records = core.storage().list_peers(true).await.map_err(err_str)?;
    let mut peer_names = HashMap::new();
    let mut peers = Vec::with_capacity(peer_records.len());
    for rec in &peer_records {
        peer_names.insert(rec.user_id.clone(), best_peer_display_name(rec));
        let user_routes = routes_by_user
            .get(&rec.user_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        peers.push(PeerDto::from_record_and_routes(rec, user_routes));
    }

    let conv_records = core.storage().list_conversations().await.map_err(err_str)?;
    let mut conversations = Vec::with_capacity(conv_records.len());
    let mut drafts = Vec::new();
    let mut conv_titles: HashMap<String, String> = HashMap::new();

    for mut conv in conv_records {
        // Resolve human-friendly DM title from peer remark / display_name.
        if let Some(uid_hex) = conv.conv_id.strip_prefix("dm:")
            && let Some(name) = peer_names.get(uid_hex)
        {
            conv.title = name.clone();
        } else if conv.conv_id == SELF_CONV_ID {
            conv.title = "我的设备（文件传输助手）".to_string();
        }
        conv_titles.insert(conv.conv_id.clone(), conv.title.clone());

        let last_msg_preview = if let Some(mid) = &conv.last_msg_id {
            core.storage()
                .get_message(mid.clone())
                .await
                .ok()
                .flatten()
                .map(|m| message_preview_text(&m))
                .unwrap_or_default()
        } else {
            String::new()
        };

        let draft = core
            .storage()
            .get_draft(conv.conv_id.clone())
            .await
            .ok()
            .flatten();
        let draft_content = draft.as_ref().map(|d| d.content.clone());
        if let Some(d) = draft {
            drafts.push(DraftDto {
                conv_id: d.conv_id,
                content: d.content,
                reply_to_id: d.reply_to_id,
                updated_at: d.updated_at,
            });
        }

        conversations.push(ConversationDto::from_record(
            conv,
            last_msg_preview,
            draft_content,
        ));
    }

    let group_records = core.storage().list_groups().await.map_err(err_str)?;
    let mut groups = Vec::with_capacity(group_records.len());
    for g in group_records {
        let members = core
            .storage()
            .list_group_members(g.group_id.clone())
            .await
            .map_err(err_str)?;
        let named_members = members
            .into_iter()
            .map(|m| {
                let name = peer_names
                    .get(&m.user_id)
                    .cloned()
                    .unwrap_or_else(|| m.user_id.chars().take(10).collect());
                (m, name)
            })
            .collect();
        let g_name = conv_titles
            .get(&g.conv_id)
            .cloned()
            .unwrap_or_else(|| format!("群聊 {}", &g.group_id[..g.group_id.len().min(8)]));
        groups.push(GroupDto::from_records(g, g_name, named_members));
    }

    let transfers = list_all_transfers_inner(core).await?;
    let network_status = build_network_status_inner(core);
    let lock = core.app_lock_status();

    Ok(WorkbenchSnapshotDto {
        self_profile,
        conversations,
        peers,
        groups,
        drafts,
        transfers,
        network_status,
        app_lock: AppLockStatusDto {
            enabled: lock.enabled,
            locked: lock.locked,
        },
    })
}

#[tauri::command]
pub async fn get_network_status(
    state: State<'_, DesktopAppState>,
) -> Result<NetworkStatusDto, String> {
    Ok(build_network_status_inner(&state.core))
}

// ---------------------------------------------------------------------------
// 2. Conversations & Messages
// ---------------------------------------------------------------------------

pub(crate) fn format_reply_summary(msg: &MessageRecord) -> (String, Option<String>) {
    if msg.status == MessageStatus::Recalled {
        return ("原消息已撤回".to_string(), None);
    }
    if let Some(extra) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::StickerExtra::parse)
    {
        let label = if extra.name.trim().is_empty() {
            "[表情]".to_string()
        } else {
            format!("[表情] {}", extra.name.trim())
        };
        return (label, None);
    }
    if let Some(ack) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::AckNoticeExtra::parse)
    {
        let label = if ack.title.trim().is_empty() {
            format!("[确认通知] {}", msg.content.trim())
        } else {
            format!("[确认通知] {}", ack.title.trim())
        };
        return (label, None);
    }
    if let Some(poll) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::PollCardExtra::parse)
    {
        let tag = if poll.mode == lm_core::PollMode::Jielong {
            "[接龙]"
        } else {
            "[投票]"
        };
        return (format!("{tag} {}", poll.title.trim()), None);
    }
    if let Some(raffle) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::RaffleCardExtra::parse)
    {
        let tag = if raffle.mode == lm_core::RaffleCardMode::BlindBox {
            "[盲盒抽签]"
        } else {
            "[互动抓阄]"
        };
        return (format!("{tag} {}", raffle.title.trim()), None);
    }
    match msg.msg_type {
        MessageType::Text | MessageType::System => {
            let collapsed = msg.content.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut chars = collapsed.chars();
            let head: String = chars.by_ref().take(120).collect();
            let summary = if chars.next().is_some() {
                format!("{head}…")
            } else {
                head
            };
            (summary, None)
        }
        MessageType::Image => {
            let name = msg.content.trim().to_string();
            let label = if name.is_empty() {
                "[图片]".to_string()
            } else {
                format!("[图片] {name}")
            };
            (label, if name.is_empty() { None } else { Some(name) })
        }
        MessageType::File => {
            let name = msg.content.trim().to_string();
            if is_image_file_name(&name) {
                (format!("[图片] {name}"), Some(name))
            } else {
                (format!("[文件] {name}"), Some(name))
            }
        }
        MessageType::Folder => {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&msg.content)
                && let Some(name) = val.get("folder_name").and_then(|v| v.as_str())
            {
                let count = val.get("total_files").and_then(|v| v.as_u64()).unwrap_or(0);
                let summary = if count > 0 {
                    format!("[文件夹] {name} ({count} 项)")
                } else {
                    format!("[文件夹] {name}")
                };
                return (summary, Some(name.to_string()));
            }
            let name = msg.content.trim().to_string();
            (format!("[文件夹] {name}"), Some(name))
        }
    }
}

async fn resolve_reply_preview(
    core: &LimesCore,
    reply_id: &str,
    batch_map: &HashMap<String, &MessageRecord>,
    peer_names: &HashMap<String, String>,
) -> ReplyPreviewDto {
    let owned_record;
    let quoted_opt: Option<&MessageRecord> = if let Some(rec) = batch_map.get(reply_id) {
        Some(*rec)
    } else {
        owned_record = core
            .storage()
            .get_message(reply_id.to_string())
            .await
            .ok()
            .flatten();
        owned_record.as_ref()
    };

    let Some(quoted) = quoted_opt else {
        return ReplyPreviewDto {
            msg_id: reply_id.to_string(),
            sender_uid: String::new(),
            sender_name: "原消息".to_string(),
            msg_type: MessageType::Text,
            summary: "该消息已被删除".to_string(),
            image_path: None,
            file_name: None,
            is_recalled: false,
            is_deleted: true,
        };
    };

    let sender_name = peer_names
        .get(&quoted.sender_uid)
        .cloned()
        .unwrap_or_else(|| quoted.sender_uid.chars().take(10).collect());
    let is_recalled = quoted.status == MessageStatus::Recalled;
    let (summary, mut file_name) = format_reply_summary(quoted);

    let mut image_path = None;
    let mut resolved_msg_type = quoted.msg_type;
    if !is_recalled
        && matches!(
            quoted.msg_type,
            MessageType::Image | MessageType::File | MessageType::Folder
        )
    {
        let transfers = core
            .storage()
            .list_file_transfers_for_message(quoted.msg_id.clone())
            .await
            .unwrap_or_default();
        if let Some(first_img) = transfers.iter().find(|ft| {
            !ft.local_path.is_empty()
                && (quoted.msg_type == MessageType::Image || is_image_file_name(&ft.file_name))
                && (ft.state == TransferState::Done || ft.direction == TransferDirection::Send)
        }) {
            image_path = Some(first_img.local_path.clone());
            resolved_msg_type = MessageType::Image;
            if file_name.is_none() {
                file_name = Some(first_img.file_name.clone());
            }
        } else if file_name.is_none()
            && let Some(first_ft) = transfers.first()
        {
            file_name = Some(first_ft.file_name.clone());
        }
    }

    ReplyPreviewDto {
        msg_id: quoted.msg_id.clone(),
        sender_uid: quoted.sender_uid.clone(),
        sender_name,
        msg_type: resolved_msg_type,
        summary,
        image_path,
        file_name,
        is_recalled,
        is_deleted: false,
    }
}

pub(crate) async fn hydrate_messages(
    core: &LimesCore,
    mut records: Vec<MessageRecord>,
) -> Vec<MessageDto> {
    records.sort_by(|a, b| {
        a.effective_sort_ts()
            .cmp(&b.effective_sort_ts())
            .then_with(|| a.msg_id.cmp(&b.msg_id))
    });

    let peer_names = build_peer_name_map(core).await;
    let self_uid_hex = id_to_hex(&core.user_id());
    let routes = core.routes();
    let (conn_map, dev_name_map) = build_device_route_maps(&routes);

    // Batch-load all active reactions for this page in one SQLite query.
    let page_msg_ids: Vec<String> = records.iter().map(|r| r.msg_id.clone()).collect();
    let raw_reactions = core
        .storage()
        .list_reactions_for_messages(page_msg_ids)
        .await
        .unwrap_or_default();
    let mut reactions_by_msg: HashMap<String, Vec<MessageReactionDto>> = HashMap::new();
    for rxn in raw_reactions {
        let entry = reactions_by_msg.entry(rxn.msg_id).or_default();
        let reactor_name = if rxn.user_id == self_uid_hex {
            "我".to_string()
        } else {
            peer_names
                .get(&rxn.user_id)
                .cloned()
                .unwrap_or_else(|| rxn.user_id.chars().take(10).collect())
        };
        if let Some(existing) = entry.iter_mut().find(|item| item.emoji == rxn.emoji) {
            if !existing.reactor_uids.contains(&rxn.user_id) {
                existing.count += 1;
                if rxn.user_id == self_uid_hex {
                    existing.reacted_by_me = true;
                }
                existing.reactor_uids.push(rxn.user_id);
                existing.reactor_names.push(reactor_name);
            }
        } else {
            entry.push(MessageReactionDto {
                emoji: rxn.emoji,
                count: 1,
                reacted_by_me: rxn.user_id == self_uid_hex,
                reactor_names: vec![reactor_name],
                reactor_uids: vec![rxn.user_id],
            });
        }
    }

    // Pre-resolve every referenced `reply_to_id` once per batch (directly from SQLite when
    // the original message lies outside the current page window).
    let batch_map: HashMap<String, &MessageRecord> =
        records.iter().map(|r| (r.msg_id.clone(), r)).collect();
    let mut reply_cache: HashMap<String, ReplyPreviewDto> = HashMap::new();
    for rec in &records {
        if let Some(ref rid) = rec.reply_to_id
            && !reply_cache.contains_key(rid)
        {
            let preview = resolve_reply_preview(core, rid, &batch_map, &peer_names).await;
            reply_cache.insert(rid.clone(), preview);
        }
    }

    // Preload group member lists for any group conversations appearing in this page (for Ack targets).
    let mut group_members_cache: HashMap<String, Vec<String>> = HashMap::new();
    for rec in &records {
        if let Some(gid) = rec.conv_id.strip_prefix("grp:")
            && !group_members_cache.contains_key(gid)
            && rec.extra_json.is_some()
        {
            let members = core
                .storage()
                .list_group_members(gid.to_string())
                .await
                .unwrap_or_default();
            group_members_cache.insert(
                gid.to_string(),
                members.into_iter().map(|m| m.user_id).collect(),
            );
        }
    }

    let resolve_user_name = |uid: &str| -> String {
        if uid == self_uid_hex {
            "我".to_string()
        } else {
            peer_names
                .get(uid)
                .cloned()
                .unwrap_or_else(|| uid.chars().take(10).collect())
        }
    };

    let cas_dir = core.storage().layout().cas_dir();
    let mut out = Vec::with_capacity(records.len());
    for rec in records {
        let sender_name = peer_names
            .get(&rec.sender_uid)
            .cloned()
            .unwrap_or_else(|| rec.sender_uid.chars().take(10).collect());

        let receipts = core
            .get_message_read_receipts(rec.msg_id.clone())
            .await
            .unwrap_or_default();
        let read_count = receipts
            .iter()
            .filter(|r| r.user_id != rec.sender_uid)
            .count();

        let transfers_raw = core
            .storage()
            .list_file_transfers_for_message(rec.msg_id.clone())
            .await
            .unwrap_or_default();
        let exist_flags = check_paths_exist_batch(
            transfers_raw
                .iter()
                .map(|ft| ft.local_path.clone())
                .collect(),
        )
        .await;
        let msg_conv_id = rec.conv_id.clone();
        let transfers = transfers_raw
            .into_iter()
            .enumerate()
            .map(|(idx, ft)| {
                let conn_kind = conn_map
                    .get(&ft.peer_did)
                    .cloned()
                    .unwrap_or(UiConnectionKind::Offline);
                let p_name = dev_name_map
                    .get(&ft.peer_did)
                    .cloned()
                    .unwrap_or_else(|| sender_name.clone());
                let local_exists = exist_flags.get(idx).copied().unwrap_or(false);
                TransferDto::from_record(
                    ft,
                    Some(msg_conv_id.clone()),
                    p_name,
                    conn_kind,
                    local_exists,
                )
            })
            .collect();

        let reply_preview = rec
            .reply_to_id
            .as_ref()
            .and_then(|rid| reply_cache.get(rid).cloned());
        let reactions = reactions_by_msg.remove(&rec.msg_id).unwrap_or_default();

        let ack_card = if rec.status != MessageStatus::Recalled {
            rec.extra_json
                .as_deref()
                .and_then(lm_core::AckNoticeExtra::parse)
                .map(|ack| {
                    let mut target_uids: Vec<String> =
                        if let Some(gid) = rec.conv_id.strip_prefix("grp:") {
                            group_members_cache
                                .get(gid)
                                .cloned()
                                .unwrap_or_default()
                                .into_iter()
                                .filter(|u| u != &rec.sender_uid)
                                .collect()
                        } else if let Some(peer_uid) = rec.conv_id.strip_prefix("dm:") {
                            if rec.sender_uid == self_uid_hex {
                                vec![peer_uid.to_string()]
                            } else {
                                vec![self_uid_hex.clone()]
                            }
                        } else {
                            Vec::new()
                        };
                    // Include any ackers who may have confirmed even if membership changed.
                    for uid in ack.acks.keys() {
                        if uid != &rec.sender_uid && !target_uids.contains(uid) {
                            target_uids.push(uid.clone());
                        }
                    }

                    let mut confirmed_members = Vec::new();
                    let mut unconfirmed_members = Vec::new();
                    for uid in &target_uids {
                        if let Some(entry) = ack.acks.get(uid) {
                            confirmed_members.push(AckMemberDto {
                                display_name: resolve_user_name(uid),
                                user_id: uid.clone(),
                                acked_at: Some(entry.acked_at),
                            });
                        } else {
                            unconfirmed_members.push(AckMemberDto {
                                display_name: resolve_user_name(uid),
                                user_id: uid.clone(),
                                acked_at: None,
                            });
                        }
                    }
                    confirmed_members.sort_by_key(|m| m.acked_at.unwrap_or(i64::MAX));
                    let my_acked = ack.acks.contains_key(&self_uid_hex);
                    let confirmed_count = confirmed_members.len();
                    let total_target_count = target_uids.len();

                    AckNoticeCardDto {
                        title: ack.title,
                        my_acked,
                        confirmed_count,
                        total_target_count,
                        confirmed_members,
                        unconfirmed_members,
                    }
                })
        } else {
            None
        };

        let poll_card = if rec.status != MessageStatus::Recalled {
            rec.extra_json
                .as_deref()
                .and_then(lm_core::PollCardExtra::parse)
                .map(|poll| {
                    let my_vote_option_ids = poll
                        .votes
                        .get(&self_uid_hex)
                        .map(|v| v.option_ids.clone())
                        .unwrap_or_default();

                    let options = poll
                        .options
                        .iter()
                        .map(|opt| {
                            let mut voters: Vec<(i64, String)> = poll
                                .votes
                                .iter()
                                .filter(|(_, v)| v.option_ids.iter().any(|id| id == &opt.id))
                                .map(|(uid, v)| (v.updated_at, resolve_user_name(uid)))
                                .collect();
                            voters.sort_by_key(|(ts, _)| *ts);
                            let voted_by_me = my_vote_option_ids.iter().any(|id| id == &opt.id);
                            PollOptionDto {
                                id: opt.id.clone(),
                                label: opt.label.clone(),
                                vote_count: voters.len(),
                                voted_by_me,
                                voter_names: voters.into_iter().map(|(_, n)| n).collect(),
                            }
                        })
                        .collect();

                    let mut jielong_entries: Vec<PollJielongEntryDto> = poll
                        .entries
                        .iter()
                        .filter(|(_, e)| !e.text.trim().is_empty())
                        .map(|(uid, e)| PollJielongEntryDto {
                            user_id: uid.clone(),
                            display_name: resolve_user_name(uid),
                            text: e.text.clone(),
                            updated_at: e.updated_at,
                            is_mine: uid == &self_uid_hex,
                        })
                        .collect();
                    jielong_entries.sort_by_key(|e| e.updated_at);

                    let my_jielong_text = poll
                        .entries
                        .get(&self_uid_hex)
                        .map(|e| e.text.clone())
                        .unwrap_or_default();

                    let total_participants = if poll.mode == lm_core::PollMode::Jielong {
                        jielong_entries.len()
                    } else {
                        poll.votes
                            .values()
                            .filter(|v| !v.option_ids.is_empty())
                            .count()
                    };

                    PollCardDto {
                        mode: poll.mode,
                        title: poll.title,
                        description: poll.description,
                        closed: poll.closed,
                        can_close: rec.sender_uid == self_uid_hex && !poll.closed,
                        total_participants,
                        options,
                        my_vote_option_ids,
                        jielong_entries,
                        my_jielong_text,
                    }
                })
        } else {
            None
        };

        let raffle_card = if rec.status != MessageStatus::Recalled {
            rec.extra_json
                .as_deref()
                .and_then(lm_core::RaffleCardExtra::parse)
                .map(|raffle| {
                    let is_host = rec.sender_uid == self_uid_hex;
                    let short_hex = |s: &str| -> String { s.chars().take(12).collect() };

                    match raffle.mode {
                        lm_core::RaffleCardMode::Signup => {
                            let joined_by_me = raffle.participants.contains_key(&self_uid_hex);
                            let mut participants: Vec<RaffleParticipantDto> = raffle
                                .participants
                                .iter()
                                .map(|(uid, p)| RaffleParticipantDto {
                                    user_id: uid.clone(),
                                    display_name: resolve_user_name(uid),
                                    nonce_short: short_hex(&p.nonce_hex),
                                    joined_at: p.joined_at,
                                    is_mine: uid == &self_uid_hex,
                                })
                                .collect();
                            participants.sort_by(|a, b| {
                                a.joined_at
                                    .cmp(&b.joined_at)
                                    .then_with(|| a.user_id.cmp(&b.user_id))
                            });

                            let outcome = lm_core::compute_signup_outcome(&rec.msg_id, &raffle);
                            let (
                                winners,
                                ordered_names,
                                teams,
                                combined_seed_short,
                                signup_verified,
                            ) = match outcome {
                                Some(o) => {
                                    let w =
                                        o.winners.iter().map(|u| resolve_user_name(u)).collect();
                                    let ord = o
                                        .shuffled_uids
                                        .iter()
                                        .map(|u| resolve_user_name(u))
                                        .collect();
                                    let t = o
                                        .groups
                                        .iter()
                                        .enumerate()
                                        .map(|(i, g)| RaffleGroupTeamDto {
                                            index: i + 1,
                                            members: g
                                                .iter()
                                                .map(|u| resolve_user_name(u))
                                                .collect(),
                                        })
                                        .collect();
                                    (w, ord, t, Some(short_hex(&o.combined_seed_hex)), o.verified)
                                }
                                None => (Vec::new(), Vec::new(), Vec::new(), None, false),
                            };

                            let min_needed =
                                if raffle.sub_mode == Some(lm_core::RaffleSubMode::Group) {
                                    2
                                } else {
                                    1
                                };
                            let can_finalize =
                                is_host && !raffle.finalized && participants.len() >= min_needed;

                            RaffleCardDto {
                                mode: raffle.mode,
                                title: raffle.title,
                                description: raffle.description,
                                finalized: raffle.finalized,
                                finalized_at: raffle.finalized_at,
                                is_host,
                                can_finalize,
                                sub_mode: raffle.sub_mode,
                                draw_count: raffle.draw_count,
                                group_count: raffle.group_count,
                                max_participants: raffle.max_participants,
                                joined_by_me,
                                participants,
                                winners,
                                ordered_names,
                                teams,
                                combined_seed_short,
                                signup_verified,
                                reveal_mode: None,
                                pool_total: 0,
                                remaining_count: 0,
                                drawn_by_me: false,
                                my_lot_text: None,
                                my_slot_index: None,
                                seed_commit_short: None,
                                revealed_seed_short: None,
                                blind_box_verified: false,
                                can_reveal_early: false,
                                draws: Vec::new(),
                                unclaimed_lots: Vec::new(),
                            }
                        }
                        lm_core::RaffleCardMode::BlindBox => {
                            let pool_total = raffle.pool.len();
                            let remaining_count = pool_total.saturating_sub(raffle.draws.len());
                            let my_draw = raffle.draws.get(&self_uid_hex);
                            let drawn_by_me = my_draw.is_some();
                            let my_lot_text = my_draw.and_then(|d| d.lot_text.clone());
                            let my_slot_index = my_draw.map(|d| d.slot_index);

                            let mut draws: Vec<RaffleBlindBoxDrawDto> = raffle
                                .draws
                                .values()
                                .map(|d| RaffleBlindBoxDrawDto {
                                    drawer_uid: d.drawer_uid.clone(),
                                    display_name: resolve_user_name(&d.drawer_uid),
                                    slot_index: d.slot_index,
                                    lot_text: d.lot_text.clone(),
                                    drawn_at: d.drawn_at,
                                    is_mine: d.drawer_uid == self_uid_hex,
                                })
                                .collect();
                            draws.sort_by(|a, b| {
                                a.drawn_at
                                    .cmp(&b.drawn_at)
                                    .then_with(|| a.slot_index.cmp(&b.slot_index))
                            });

                            let verification = lm_core::verify_blind_box(&rec.msg_id, &raffle);
                            let unclaimed_lots = verification
                                .unclaimed_lots
                                .into_iter()
                                .map(|(slot_index, lot_text)| RaffleUnclaimedLotDto {
                                    slot_index,
                                    lot_text,
                                })
                                .collect();
                            let can_reveal_early =
                                is_host && !raffle.finalized && raffle.host_seed_local.is_some();

                            RaffleCardDto {
                                mode: raffle.mode,
                                title: raffle.title,
                                description: raffle.description,
                                finalized: raffle.finalized,
                                finalized_at: raffle.finalized_at,
                                is_host,
                                can_finalize: false,
                                sub_mode: None,
                                draw_count: 0,
                                group_count: 0,
                                max_participants: None,
                                joined_by_me: false,
                                participants: Vec::new(),
                                winners: Vec::new(),
                                ordered_names: Vec::new(),
                                teams: Vec::new(),
                                combined_seed_short: None,
                                signup_verified: false,
                                reveal_mode: raffle.reveal_mode,
                                pool_total,
                                remaining_count,
                                drawn_by_me,
                                my_lot_text,
                                my_slot_index,
                                seed_commit_short: if raffle.seed_commit.is_empty() {
                                    None
                                } else {
                                    Some(short_hex(&raffle.seed_commit))
                                },
                                revealed_seed_short: raffle.revealed_seed.as_deref().map(short_hex),
                                blind_box_verified: verification.verified,
                                can_reveal_early,
                                draws,
                                unclaimed_lots,
                            }
                        }
                    }
                })
        } else {
            None
        };

        out.push(MessageDto::from_record(
            rec,
            sender_name,
            read_count,
            transfers,
            reply_preview,
            reactions,
            ack_card,
            poll_card,
            raffle_card,
            &cas_dir,
        ));
    }

    out
}

#[tauri::command]
pub async fn list_messages(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    before_ts: Option<i64>,
    limit: Option<usize>,
) -> Result<Vec<MessageDto>, String> {
    let core = &state.core;
    let limit = limit.unwrap_or(200).clamp(1, 500);
    let records = core
        .storage()
        .list_messages(conv_id, before_ts, limit)
        .await
        .map_err(err_str)?;
    Ok(hydrate_messages(core, records).await)
}

#[tauri::command]
pub async fn open_dm_conversation(
    state: State<'_, DesktopAppState>,
    user_id: String,
) -> Result<String, String> {
    let core = &state.core;
    let uid = parse_user_id(&user_id)?;
    if uid == core.user_id() {
        ensure_self_conversation_exists(core).await?;
        return Ok(SELF_CONV_ID.to_string());
    }
    let conv_id = dm_conv_id(&uid);
    if core
        .storage()
        .get_conversation(conv_id.clone())
        .await
        .map_err(err_str)?
        .is_none()
    {
        let title = core
            .storage()
            .get_peer(user_id.clone())
            .await
            .ok()
            .flatten()
            .map(|p| best_peer_display_name(&p))
            .unwrap_or_else(|| user_id.chars().take(10).collect());

        core.storage()
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.clone(),
                conv_type: ConversationType::Dm,
                title,
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_unix_ms(),
            })
            .await
            .map_err(err_str)?;
    }
    Ok(conv_id)
}

#[tauri::command]
pub async fn send_dm_message(
    state: State<'_, DesktopAppState>,
    target_user_id: String,
    text: String,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let uid = parse_user_id(&target_user_id)?;
    let report = state
        .core
        .send_direct_message(uid, text, reply_to_id)
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(report.conv_id.clone())
        .await
    {
        debug!(%err, "failed clearing draft after send_dm_message");
    }
    Ok(report)
}

#[tauri::command]
pub async fn send_self_note(
    state: State<'_, DesktopAppState>,
    text: String,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let report = state
        .core
        .send_self_note(text, reply_to_id)
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(SELF_CONV_ID.to_string())
        .await
    {
        debug!(%err, "failed clearing draft after send_self_note");
    }
    Ok(report)
}

#[tauri::command]
pub async fn send_group_message(
    state: State<'_, DesktopAppState>,
    group_id: String,
    text: String,
    reply_to_id: Option<String>,
    mentions: Vec<String>,
    mention_all: bool,
) -> Result<SendMessageReport, String> {
    let mut mention_uids = Vec::with_capacity(mentions.len());
    for m in mentions {
        if let Ok(uid) = parse_user_id(&m) {
            mention_uids.push(uid);
        }
    }
    let report = state
        .core
        .send_group_message(group_id, text, reply_to_id, mention_uids, mention_all)
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(report.conv_id.clone())
        .await
    {
        debug!(%err, "failed clearing draft after send_group_message");
    }
    Ok(report)
}

#[tauri::command]
pub async fn retry_message(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<SendMessageReport, String> {
    let core = &state.core;
    let msg = core
        .storage()
        .get_message(msg_id.clone())
        .await
        .map_err(err_str)?
        .ok_or_else(|| "未找到原消息，可能已被删除".to_string())?;

    if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
        let uid = parse_user_id(uid_hex)?;
        let flushed = match core.flush_outbox_for_user(Some(uid)).await {
            Ok(n) => n,
            Err(err) => {
                warn!(%err, "flush_outbox_for_user failed during retry_message");
                0
            }
        };
        if flushed > 0 {
            return Ok(SendMessageReport {
                msg_id,
                conv_id: msg.conv_id,
                delivered_devices: flushed,
                queued_offline: false,
                offline_notice: None,
            });
        }
        return core
            .send_direct_message(uid, msg.content, msg.reply_to_id)
            .await
            .map_err(err_str);
    }

    if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
        return core
            .send_group_message(
                gid.to_string(),
                msg.content,
                msg.reply_to_id,
                Vec::new(),
                false,
            )
            .await
            .map_err(err_str);
    }

    core.send_self_note(msg.content, msg.reply_to_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn recall_message(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<bool, String> {
    state.core.recall_message(msg_id).await.map_err(err_str)
}

#[tauri::command]
pub async fn delete_message(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .delete_message(msg_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn forward_message(
    state: State<'_, DesktopAppState>,
    msg_id: String,
    target_conv_ids: Vec<String>,
) -> Result<usize, String> {
    if target_conv_ids.is_empty() {
        return Err("请至少选择一个转发会话".to_string());
    }
    let core = &state.core;
    let msg = core
        .storage()
        .get_message(msg_id.clone())
        .await
        .map_err(err_str)?
        .ok_or_else(|| "未找到原消息，可能已被删除".to_string())?;

    let transfers = core
        .storage()
        .list_file_transfers_for_message(msg_id)
        .await
        .unwrap_or_default();
    let local_file = transfers
        .into_iter()
        .find(|t| !t.local_path.is_empty() && Path::new(&t.local_path).is_file())
        .map(|t| PathBuf::from(t.local_path));

    let sticker_extra = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::StickerExtra::parse);

    let mut sent = 0usize;
    let mut failed = 0usize;
    let mut last_err: Option<String> = None;

    for target in target_conv_ids {
        let res: Result<(), String> = if let Some(ref st) = sticker_extra {
            core.send_sticker_message(
                target.clone(),
                st.cas_hash.clone(),
                st.name.clone(),
                st.mime_type.clone(),
                st.width,
                st.height,
                None,
            )
            .await
            .map(|_| ())
            .map_err(err_str)
        } else if let Some(ref file_path) = local_file {
            send_single_path_to_conv(core, &target, file_path.clone()).await
        } else if target == SELF_CONV_ID {
            core.send_self_note(msg.content.clone(), None)
                .await
                .map(|_| ())
                .map_err(err_str)
        } else if let Some(uid_hex) = target.strip_prefix("dm:") {
            match parse_user_id(uid_hex) {
                Ok(uid) => core
                    .send_direct_message(uid, msg.content.clone(), None)
                    .await
                    .map(|_| ())
                    .map_err(err_str),
                Err(e) => Err(e),
            }
        } else if let Some(gid) = target.strip_prefix("grp:") {
            core.send_group_message(
                gid.to_string(),
                msg.content.clone(),
                None,
                Vec::new(),
                false,
            )
            .await
            .map(|_| ())
            .map_err(err_str)
        } else {
            Err("目标会话无效".to_string())
        };

        match res {
            Ok(()) => sent += 1,
            Err(err) => {
                failed += 1;
                warn!(conv_id = %target, %err, "forward_message target failed");
                last_err = Some(err);
            }
        }
    }

    if sent == 0 {
        return Err(format!(
            "转发失败：{}",
            last_err.unwrap_or_else(|| "无法发送到所选会话".to_string())
        ));
    }
    if failed > 0 {
        warn!(sent, failed, "forward_message succeeded partially");
    }
    Ok(sent)
}

#[tauri::command]
pub async fn mark_conversation_read(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    msg_ids: Vec<String>,
) -> Result<usize, String> {
    state
        .core
        .mark_messages_read(conv_id, msg_ids)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn get_group_message_read_status(
    state: State<'_, DesktopAppState>,
    group_id: String,
    msg_id: String,
) -> Result<GroupReadStatusDto, String> {
    let status = state
        .core
        .get_group_message_read_status(group_id, msg_id)
        .await
        .map_err(err_str)?;
    let peer_names = build_peer_name_map(&state.core).await;
    Ok(GroupReadStatusDto::from_status(status, |uid| {
        peer_names
            .get(uid)
            .cloned()
            .unwrap_or_else(|| uid.chars().take(10).collect())
    }))
}

#[tauri::command]
pub async fn set_conversation_pinned(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    pinned: bool,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .set_conversation_pinned(conv_id, pinned)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn set_conversation_muted(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    muted: bool,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .set_conversation_muted(conv_id, muted)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn delete_conversation(
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<bool, String> {
    if conv_id == SELF_CONV_ID {
        return Err("文件传输助手会话不可删除".to_string());
    }
    state
        .core
        .storage()
        .delete_conversation(conv_id)
        .await
        .map_err(err_str)
}

// ---------------------------------------------------------------------------
// 3. Drafts
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn save_draft(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    content: String,
    reply_to_id: Option<String>,
) -> Result<(), String> {
    if content.trim().is_empty() && reply_to_id.is_none() {
        let _ = state.core.storage().delete_draft(conv_id).await;
        return Ok(());
    }
    state
        .core
        .storage()
        .save_draft(DraftRecord {
            conv_id,
            content,
            reply_to_id,
            updated_at: now_unix_ms(),
        })
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn delete_draft(
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .delete_draft(conv_id)
        .await
        .map_err(err_str)
}

// ---------------------------------------------------------------------------
// 4. Files, Folders, Images & OS Shell Helpers
// ---------------------------------------------------------------------------

fn inspect_path_blocking(path: &Path) -> Result<DroppedItemInfoDto, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("无法读取路径 {}: {e}", path.display()))?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名")
        .to_string();

    if meta.is_file() {
        return Ok(DroppedItemInfoDto {
            path: path.to_string_lossy().into_owned(),
            is_image: is_image_file_name(&name),
            name,
            is_dir: false,
            file_count: 1,
            total_bytes: meta.len(),
        });
    }

    if meta.is_dir() {
        let mut stack = vec![path.to_path_buf()];
        let mut file_count = 0usize;
        let mut total_bytes = 0u64;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    stack.push(entry.path());
                } else if ft.is_file() {
                    file_count += 1;
                    if let Ok(m) = entry.metadata() {
                        total_bytes = total_bytes.saturating_add(m.len());
                    }
                    if file_count >= MAX_INSPECT_FILES {
                        break;
                    }
                }
            }
            if file_count >= MAX_INSPECT_FILES {
                break;
            }
        }
        return Ok(DroppedItemInfoDto {
            path: path.to_string_lossy().into_owned(),
            name,
            is_dir: true,
            file_count,
            total_bytes,
            is_image: false,
        });
    }

    Err(format!("不支持的文件系统类型: {}", path.display()))
}

#[tauri::command]
pub async fn inspect_dropped_paths(paths: Vec<String>) -> Result<Vec<DroppedItemInfoDto>, String> {
    tokio::task::spawn_blocking(move || {
        let mut items = Vec::with_capacity(paths.len());
        for raw in paths {
            let p = PathBuf::from(&raw);
            if p.exists() {
                items.push(inspect_path_blocking(&p)?);
            }
        }
        Ok(items)
    })
    .await
    .map_err(err_str)?
}

async fn record_local_self_file(core: &LimesCore, path: &Path) -> Result<(), String> {
    let meta = tokio::fs::metadata(path).await.map_err(err_str)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let now_ms = now_unix_ms();
    let msg_id = ulid::Ulid::new().to_string();
    let transfer_id = ulid::Ulid::new().to_string();
    let self_uid = id_to_hex(&core.user_id());
    let self_did = id_to_hex(&core.device_id());
    let msg_type = if meta.is_dir() {
        MessageType::Folder
    } else if is_image_file_name(&name) {
        MessageType::Image
    } else {
        MessageType::File
    };

    let content = if meta.is_dir() {
        let dir_path = path.to_path_buf();
        let inspected = tokio::task::spawn_blocking(move || inspect_path_blocking(&dir_path))
            .await
            .map_err(err_str)??;
        serde_json::json!({
            "folder_name": inspected.name,
            "total_files": inspected.file_count,
            "total_bytes": inspected.total_bytes,
            "local_path": inspected.path,
        })
        .to_string()
    } else {
        name.clone()
    };

    ensure_self_conversation_exists(core).await?;
    core.storage()
        .insert_message_monotonic(
            MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: SELF_CONV_ID.to_string(),
                sender_uid: self_uid,
                sender_did: self_did.clone(),
                msg_type,
                content,
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: None,
            },
            Some(name.clone()),
        )
        .await
        .map_err(err_str)?;

    if meta.is_file() {
        core.storage()
            .upsert_file_transfer(FileTransferRecord {
                transfer_id,
                msg_id,
                direction: TransferDirection::Send,
                peer_did: self_did,
                file_name: name,
                rel_path: String::new(),
                total_size: meta.len(),
                chunk_size: lm_proto::DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: path.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: meta.len(),
                state: TransferState::Done,
                updated_at: now_ms,
                has_remote_copy: false,
            })
            .await
            .map_err(err_str)?;
    }
    Ok(())
}

pub(crate) async fn send_single_path_to_conv(
    core: &LimesCore,
    conv_id: &str,
    path: PathBuf,
) -> Result<(), String> {
    let meta = tokio::fs::metadata(&path).await.map_err(err_str)?;
    let is_dir = meta.is_dir();

    if conv_id == SELF_CONV_ID {
        let own_uid = core.user_id();
        let res = if is_dir {
            core.enqueue_folder_send(own_uid, path.clone())
                .await
                .map(|_| ())
        } else {
            core.enqueue_file_send(own_uid, path.clone())
                .await
                .map(|_| ())
        };
        return match res {
            Ok(()) => Ok(()),
            Err(lm_core::CoreError::PeerOffline) => record_local_self_file(core, &path).await,
            Err(err) => Err(err_str(err)),
        };
    }

    if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
        let uid = parse_user_id(uid_hex)?;
        if is_dir {
            core.enqueue_folder_send(uid, path).await.map_err(err_str)?;
        } else {
            core.enqueue_file_send(uid, path).await.map_err(err_str)?;
        }
        return Ok(());
    }

    if let Some(gid) = conv_id.strip_prefix("grp:") {
        let members = core
            .storage()
            .list_group_members(gid.to_string())
            .await
            .map_err(err_str)?;
        let local_uid_hex = id_to_hex(&core.user_id());
        let mut dispatched = 0usize;
        let mut online_attempted = 0usize;
        let mut last_err: Option<String> = None;
        for m in members {
            if m.user_id == local_uid_hex {
                continue;
            }
            if let Ok(uid) = parse_user_id(&m.user_id) {
                let devices = core.online_devices_for_user(uid);
                if let Some(&did) = devices.first() {
                    online_attempted += 1;
                    let res = if is_dir {
                        core.enqueue_folder_send_to_device(
                            did,
                            path.clone(),
                            Some(conv_id.to_string()),
                        )
                        .await
                        .map(|_| ())
                    } else {
                        core.enqueue_file_send_to_device(
                            did,
                            path.clone(),
                            Some(conv_id.to_string()),
                        )
                        .await
                        .map(|_| ())
                    };
                    match res {
                        Ok(()) => dispatched += 1,
                        Err(err) => {
                            warn!(%err, peer = %m.user_id, "group file send enqueue failed");
                            last_err = Some(err_str(err));
                        }
                    }
                }
            }
        }
        if dispatched == 0 {
            if online_attempted > 0 {
                return Err(
                    last_err.unwrap_or_else(|| "向群成员发送文件失败，请稍后重试".to_string())
                );
            }
            return Err("当前群聊中没有在线成员可接收文件".to_string());
        }
        return Ok(());
    }

    Err(format!("未知会话标识: {conv_id}"))
}

#[tauri::command]
pub async fn send_files_to_conversation(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    paths: Vec<String>,
) -> Result<usize, String> {
    let mut count = 0usize;
    for raw in paths {
        send_single_path_to_conv(&state.core, &conv_id, PathBuf::from(raw)).await?;
        count += 1;
    }
    Ok(count)
}

#[tauri::command]
pub async fn send_pasted_image(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("粘贴的图片内容为空".to_string());
    }
    if bytes.len() as u64 > MAX_IMAGE_PREVIEW_BYTES {
        return Err("粘贴图片超过 20 MB 限制，请改用文件发送".to_string());
    }

    let safe_name = sanitize_file_name(&file_name).unwrap_or_else(|_| "clipboard.png".to_string());
    let staging_dir = state.data_dir.join("PastedMedia");
    tokio::fs::create_dir_all(&staging_dir)
        .await
        .map_err(err_str)?;
    let target = staging_dir.join(format!("{}_{}", ulid::Ulid::new(), safe_name));
    tokio::fs::write(&target, &bytes).await.map_err(err_str)?;

    send_single_path_to_conv(&state.core, &conv_id, target.clone()).await?;
    Ok(target.to_string_lossy().into_owned())
}

pub(crate) async fn accept_pending_transfer_inner(
    core: &LimesCore,
    transfer_id: String,
    custom_save_path: Option<String>,
) -> Result<(), String> {
    let custom = custom_save_path
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    core.accept_or_pull_incoming_file(transfer_id, custom)
        .await
        .map_err(err_str)
}

pub(crate) async fn reject_pending_transfer_inner(
    core: &LimesCore,
    transfer_id: String,
) -> Result<(), String> {
    match core.reject_pending_transfer(transfer_id.clone()).await {
        Ok(()) => Ok(()),
        Err(lm_core::CoreError::TransferNotFound(_)) => {
            if let Some(rec) = core
                .storage()
                .get_file_transfer(transfer_id.clone())
                .await
                .map_err(err_str)?
                && !rec.state.is_ended()
            {
                let _ = core.cancel_transfer(transfer_id).await.map_err(err_str)?;
            }
            Ok(())
        }
        Err(err) => Err(err_str(err)),
    }
}

#[tauri::command]
pub async fn accept_pending_transfer(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
    custom_save_path: Option<String>,
) -> Result<(), String> {
    accept_pending_transfer_inner(&state.core, transfer_id, custom_save_path).await
}

#[tauri::command]
pub async fn reject_pending_transfer(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
) -> Result<(), String> {
    reject_pending_transfer_inner(&state.core, transfer_id).await
}

#[tauri::command]
pub async fn cancel_transfer(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
) -> Result<bool, String> {
    state
        .core
        .cancel_transfer(transfer_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn list_all_transfers(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<TransferDto>, String> {
    list_all_transfers_inner(&state.core).await
}

#[tauri::command]
pub async fn delete_transfer_record(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
) -> Result<bool, String> {
    state
        .core
        .delete_transfer_record(transfer_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn clear_transfer_records(
    state: State<'_, DesktopAppState>,
    scope: TransferCleanupScope,
) -> Result<usize, String> {
    state
        .core
        .clear_transfer_records(scope)
        .await
        .map_err(err_str)
}

pub(crate) fn normalize_windows_shell_path_str(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let without_prefix = if let Some(unc) = trimmed.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = trimmed.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        trimmed.to_string()
    };

    let mut normalized = without_prefix.replace('/', r"\");
    // Collapse redundant inner backslashes while preserving leading UNC `\\`.
    if let Some(rest) = normalized.strip_prefix(r"\\") {
        let mut collapsed = String::from(r"\\");
        let mut prev_slash = false;
        for ch in rest.chars() {
            if ch == '\\' {
                if !prev_slash {
                    collapsed.push(ch);
                }
                prev_slash = true;
            } else {
                collapsed.push(ch);
                prev_slash = false;
            }
        }
        normalized = collapsed;
    } else {
        let mut collapsed = String::with_capacity(normalized.len());
        let mut prev_slash = false;
        for ch in normalized.chars() {
            if ch == '\\' {
                if !prev_slash {
                    collapsed.push(ch);
                }
                prev_slash = true;
            } else {
                collapsed.push(ch);
                prev_slash = false;
            }
        }
        normalized = collapsed;
    }

    // Preserve drive root `D:\`, strip trailing `\` elsewhere.
    while normalized.ends_with('\\') {
        let bytes = normalized.as_bytes();
        if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            break;
        }
        normalized.pop();
    }
    normalized
}

pub(crate) fn is_windows_drive_root(path_str: &str) -> bool {
    let bytes = path_str.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

fn to_extended_long_path_candidate(normalized: &str) -> Option<String> {
    if normalized.starts_with(r"\\?\") || normalized.encode_utf16().count() < 248 {
        return None;
    }
    if let Some(unc_rest) = normalized.strip_prefix(r"\\") {
        Some(format!(r"\\?\UNC\{unc_rest}"))
    } else if normalized.len() >= 3
        && normalized.as_bytes()[0].is_ascii_alphabetic()
        && normalized.as_bytes()[1] == b':'
    {
        Some(format!(r"\\?\{normalized}"))
    } else {
        None
    }
}

fn resolve_input_path(raw: &str) -> PathBuf {
    let cleaned = normalize_windows_shell_path_str(raw);
    let base = PathBuf::from(&cleaned);
    if base.exists() {
        return base;
    }
    if let Some(extended) = to_extended_long_path_candidate(&cleaned) {
        let ext_path = PathBuf::from(extended);
        if ext_path.exists() {
            return ext_path;
        }
    }
    base
}

fn normalize_existing_path(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    normalize_windows_shell_path_str(&resolved.to_string_lossy())
}

fn find_existing_parent_dir(path: &Path) -> Option<PathBuf> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if !dir.as_os_str().is_empty() && dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

#[cfg(target_os = "windows")]
fn reveal_path_windows_blocking(display_path: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

    // Drive roots (e.g. `D:\`) have no parent folder to select inside; open directly instead.
    if is_windows_drive_root(display_path) {
        return open_path_windows_blocking(display_path);
    }

    let wide: Vec<u16> = display_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // Primary: Win32 native `SHOpenFolderAndSelectItems` (exact selection regardless of spaces,
    // CJK characters, commas, or parentheses, and reuses existing Explorer windows cleanly).
    let (native_ok, fail_reason) = unsafe {
        let hr_init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let need_uninit = hr_init == 0 || hr_init == 1;
        let pidl = ILCreateFromPathW(wide.as_ptr());
        let outcome = if !pidl.is_null() {
            let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
            ILFree(pidl);
            if hr >= 0 {
                (true, None)
            } else {
                (
                    false,
                    Some(format!("SHOpenFolderAndSelectItems hr=0x{:08X}", hr as u32)),
                )
            }
        } else {
            (
                false,
                Some(format!(
                    "ILCreateFromPathW returned null (coinit=0x{:08X})",
                    hr_init as u32
                )),
            )
        };
        if need_uninit {
            CoUninitialize();
        }
        outcome
    };

    if native_ok {
        return Ok(());
    }

    if let Some(reason) = fail_reason {
        warn!(
            path_utf16_len = wide.len().saturating_sub(1),
            %reason,
            "native shell reveal failed; falling back to explorer.exe /select"
        );
    }

    // Fallback: `explorer.exe /select,"<path>"` passed with `raw_arg` so `/select,` is never
    // wrapped inside quotes by Rust's default Windows argument quoting.
    let safe_path = display_path.replace('"', "");
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{safe_path}\""))
        .spawn()
        .map_err(|err| {
            warn!(%err, "explorer.exe /select fallback failed");
            "无法启动资源管理器定位文件，请稍后重试".to_string()
        })?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_path_windows_blocking(display_path: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = display_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: Null-terminated UTF-16 strings passed to Win32 `ShellExecuteW`.
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret as isize) > 32 {
        return Ok(());
    }

    warn!(
        code = ret as isize,
        "ShellExecuteW failed; falling back to explorer.exe"
    );
    std::process::Command::new("explorer.exe")
        .arg(display_path)
        .spawn()
        .map_err(|err| {
            warn!(%err, "explorer.exe open fallback failed");
            "无法打开目标文件或目录，请检查系统默认打开方式".to_string()
        })?;
    Ok(())
}

#[tauri::command]
pub async fn reveal_in_explorer(
    path: String,
    open_parent_if_missing: Option<bool>,
) -> Result<RevealFileResultDto, String> {
    let trimmed = path.trim().to_string();
    if trimmed.is_empty() {
        return Err("文件路径为空".to_string());
    }
    let open_parent = open_parent_if_missing.unwrap_or(false);

    tokio::task::spawn_blocking(move || -> Result<RevealFileResultDto, String> {
        let target = resolve_input_path(&trimmed);
        let file_label = target
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&trimmed)
            .to_string();

        if target.exists() {
            let display_path = normalize_existing_path(&target);
            #[cfg(target_os = "windows")]
            {
                reveal_path_windows_blocking(&display_path)?;
                return Ok(RevealFileResultDto {
                    status: "revealed".to_string(),
                    message: None,
                    parent_path: None,
                });
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = display_path;
                return Err("当前系统暂不支持在文件夹中定位文件".to_string());
            }
        }

        if let Some(parent_dir) = find_existing_parent_dir(&target) {
            let parent_display = normalize_existing_path(&parent_dir);
            if open_parent {
                #[cfg(target_os = "windows")]
                {
                    open_path_windows_blocking(&parent_display)?;
                    return Ok(RevealFileResultDto {
                        status: "parent_opened".to_string(),
                        message: Some(format!(
                            "原文件「{file_label}」已被移动或删除，已打开所在目录"
                        )),
                        parent_path: Some(parent_display),
                    });
                }
                #[cfg(not(target_os = "windows"))]
                {
                    return Err("当前系统暂不支持打开所在目录".to_string());
                }
            }
            return Ok(RevealFileResultDto {
                status: "missing_with_parent".to_string(),
                message: Some(format!("原文件「{file_label}」已被移动或删除")),
                parent_path: Some(parent_display),
            });
        }

        Ok(RevealFileResultDto {
            status: "not_found".to_string(),
            message: Some(format!("原文件「{file_label}」及所在目录均已不存在")),
            parent_path: None,
        })
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
pub async fn open_local_file(path: String) -> Result<(), String> {
    let trimmed = path.trim().to_string();
    if trimmed.is_empty() {
        return Err("文件路径为空".to_string());
    }

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let target = resolve_input_path(&trimmed);
        if !target.exists() {
            let label = target
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&trimmed);
            return Err(format!("文件「{label}」不存在，可能已被移动或删除"));
        }
        let display_path = normalize_existing_path(&target);

        #[cfg(target_os = "windows")]
        {
            open_path_windows_blocking(&display_path)
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = display_path;
            Err("当前系统暂不支持打开本地文件".to_string())
        }
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
pub async fn read_image_preview(path: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        if !p.is_file() {
            return Err(format!("图片文件不存在: {path}"));
        }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        if !is_image_file_name(name) {
            return Err("仅支持常见图片格式预览".to_string());
        }
        let meta = std::fs::metadata(&p).map_err(err_str)?;
        if meta.len() > MAX_IMAGE_PREVIEW_BYTES {
            return Err("图片体积超过 20 MB，请使用系统图片查看器打开".to_string());
        }
        let bytes = std::fs::read(&p).map_err(err_str)?;
        let mime = mime_for_image_name(name);
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(format!("data:{mime};base64,{encoded}"))
    })
    .await
    .map_err(err_str)?
}

pub(crate) async fn load_image_thumbnail_data_url(
    state: &DesktopAppState,
    p: PathBuf,
    max_dim: u32,
) -> Result<String, String> {
    let dim = max_dim.clamp(64, 1024);
    let path_display = p.to_string_lossy().into_owned();
    let meta = tokio::fs::metadata(&p)
        .await
        .map_err(|_| format!("图片文件不存在: {path_display}"))?;
    if !meta.is_file() {
        return Err(format!("图片文件不存在: {path_display}"));
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    if !is_image_file_name(&name) {
        return Err("仅支持常见图片格式预览".to_string());
    }
    if meta.len() > MAX_IMAGE_PREVIEW_BYTES {
        return Err("图片体积超过 20 MB".to_string());
    }

    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let key_material = format!("{path_display}|{mtime_ms}|{}|{dim}", meta.len());
    let key_hash = blake3::hash(key_material.as_bytes()).to_hex().to_string();

    if let Some(cached) = state.get_cached_thumbnail(&key_hash) {
        return Ok(cached);
    }

    let thumb_dir = state.data_dir.join("thumbnails");
    let key_for_worker = key_hash.clone();
    let data_url = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let jpg_cache = thumb_dir.join(format!("{key_for_worker}.jpg"));
        if jpg_cache.is_file()
            && let Ok(bytes) = std::fs::read(&jpg_cache)
        {
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            return Ok(format!("data:image/jpeg;base64,{encoded}"));
        }
        let png_cache = thumb_dir.join(format!("{key_for_worker}.png"));
        if png_cache.is_file()
            && let Ok(bytes) = std::fs::read(&png_cache)
        {
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            return Ok(format!("data:image/png;base64,{encoded}"));
        }

        let decoded = image::ImageReader::open(&p)
            .map_err(err_str)?
            .with_guessed_format()
            .map_err(err_str)?
            .decode();

        let img = match decoded {
            Ok(img) => img,
            Err(err) => {
                if meta.len() <= 1024 * 1024
                    && let Ok(raw) = std::fs::read(&p)
                {
                    let mime = mime_for_image_name(&name);
                    let encoded = base64::engine::general_purpose::STANDARD.encode(raw);
                    return Ok(format!("data:{mime};base64,{encoded}"));
                }
                return Err(format!("解析图片缩略图失败: {err}"));
            }
        };

        let resized = if img.width() > dim || img.height() > dim {
            img.resize(dim, dim, image::imageops::FilterType::Triangle)
        } else {
            img
        };

        let (buf, mime, cache_path) = if resized.color().has_alpha() {
            let mut out = Vec::new();
            let encoder = image::codecs::png::PngEncoder::new(&mut out);
            let rgba = resized.to_rgba8();
            image::ImageEncoder::write_image(
                encoder,
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(err_str)?;
            (out, "image/png", png_cache)
        } else {
            let mut out = Vec::new();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
            let rgb = resized.to_rgb8();
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(err_str)?;
            (out, "image/jpeg", jpg_cache)
        };

        if std::fs::create_dir_all(&thumb_dir).is_ok() {
            let tmp =
                cache_path.with_file_name(format!("{key_for_worker}.{}.tmp", ulid::Ulid::new()));
            if std::fs::write(&tmp, &buf).is_ok() && std::fs::rename(&tmp, &cache_path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }

        let encoded = base64::engine::general_purpose::STANDARD.encode(buf);
        Ok(format!("data:{mime};base64,{encoded}"))
    })
    .await
    .map_err(err_str)??;

    state.put_cached_thumbnail(key_hash, data_url.clone());
    Ok(data_url)
}

#[tauri::command]
pub async fn read_image_thumbnail(
    state: State<'_, DesktopAppState>,
    path: String,
    max_dim: Option<u32>,
) -> Result<String, String> {
    load_image_thumbnail_data_url(&state, PathBuf::from(&path), max_dim.unwrap_or(360)).await
}

#[tauri::command]
pub async fn read_avatar_by_hash(
    state: State<'_, DesktopAppState>,
    hash: String,
) -> Result<Option<String>, String> {
    let trimmed = hash.trim().to_string();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if lm_storage::validate_blake3_hex(&trimmed).is_err() {
        return Ok(None);
    }

    let found = state
        .core
        .storage()
        .get_cas_object(trimmed.clone(), now_unix_ms())
        .await
        .map_err(err_str)?;
    let Some((_, bytes)) = found else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }

    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        "image/png"
    };

    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(Some(format!("data:{mime};base64,{encoded}")))
}

#[tauri::command]
pub async fn save_image_copy(source_path: String, dest_path: String) -> Result<(), String> {
    let dest_trimmed = dest_path.trim().to_string();
    if dest_trimmed.is_empty() {
        return Err("请选择保存位置".to_string());
    }
    let src = resolve_input_path(&source_path);
    if !src.is_file() {
        return Err("原图片文件不存在，可能已被移动或删除".to_string());
    }
    let dest = PathBuf::from(&dest_trimmed);
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent).await.map_err(err_str)?;
    }
    tokio::fs::copy(&src, &dest)
        .await
        .map(|_| ())
        .map_err(err_str)
}

// ---------------------------------------------------------------------------
// 5. Presence, Contacts, Groups, Broadcast & Manual IP Fallback
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn set_presence(
    state: State<'_, DesktopAppState>,
    presence: UiPresence,
) -> Result<(), String> {
    state
        .core
        .set_presence(presence.into())
        .await
        .map_err(err_str)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn update_profile(
    state: State<'_, DesktopAppState>,
    display_name: Option<String>,
    department: Option<String>,
    status_text: Option<String>,
    offline_notice: Option<String>,
    avatar_bytes: Option<Vec<u8>>,
    clear_avatar: Option<bool>,
) -> Result<(), String> {
    let avatar_payload = if clear_avatar == Some(true) {
        Some(Vec::new())
    } else if let Some(bytes) = avatar_bytes {
        if bytes.is_empty() {
            Some(Vec::new())
        } else {
            if bytes.len() > 512 * 1024 {
                return Err("头像图片体积超过 512 KB 限制，请重新裁剪".to_string());
            }
            Some(bytes)
        }
    } else {
        None
    };
    state
        .core
        .update_profile(
            display_name,
            department,
            status_text,
            offline_notice,
            avatar_payload,
        )
        .await
        .map(|_| ())
        .map_err(err_str)
}

#[tauri::command]
pub async fn set_peer_remark(
    state: State<'_, DesktopAppState>,
    user_id: String,
    remark: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .set_peer_remark(user_id, remark, now_unix_ms())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn set_peer_blocked(
    state: State<'_, DesktopAppState>,
    user_id: String,
    blocked: bool,
) -> Result<(), String> {
    let uid = parse_user_id(&user_id)?;
    state
        .core
        .set_peer_blocked(uid, blocked)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn remove_contact(
    state: State<'_, DesktopAppState>,
    user_id: String,
    delete_chat_history: bool,
) -> Result<bool, String> {
    let uid = parse_user_id(&user_id)?;
    state
        .core
        .remove_contact(uid, delete_chat_history)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn create_group(
    state: State<'_, DesktopAppState>,
    name: String,
    member_user_ids: Vec<String>,
) -> Result<GroupDto, String> {
    let mut uids = Vec::with_capacity(member_user_ids.len());
    for raw in member_user_ids {
        uids.push(parse_user_id(&raw)?);
    }
    let rec = state
        .core
        .create_group(name.clone(), uids)
        .await
        .map_err(err_str)?;
    let peer_names = build_peer_name_map(&state.core).await;
    let members = state
        .core
        .storage()
        .list_group_members(rec.group_id.clone())
        .await
        .map_err(err_str)?
        .into_iter()
        .map(|m| {
            let dn = peer_names
                .get(&m.user_id)
                .cloned()
                .unwrap_or_else(|| m.user_id.chars().take(10).collect());
            (m, dn)
        })
        .collect();
    Ok(GroupDto::from_records(rec, name, members))
}

#[tauri::command]
pub async fn update_group_members(
    state: State<'_, DesktopAppState>,
    group_id: String,
    member_user_ids: Vec<String>,
) -> Result<GroupDto, String> {
    let mut uids = Vec::with_capacity(member_user_ids.len());
    for raw in member_user_ids {
        uids.push(parse_user_id(&raw)?);
    }
    let rec = state
        .core
        .update_group_members(group_id.clone(), uids)
        .await
        .map_err(err_str)?;
    let conv_name = state
        .core
        .storage()
        .get_conversation(rec.conv_id.clone())
        .await
        .ok()
        .flatten()
        .map(|c| c.title)
        .unwrap_or_else(|| format!("群聊 {}", &group_id[..group_id.len().min(8)]));
    let peer_names = build_peer_name_map(&state.core).await;
    let members = state
        .core
        .storage()
        .list_group_members(group_id)
        .await
        .map_err(err_str)?
        .into_iter()
        .map(|m| {
            let dn = peer_names
                .get(&m.user_id)
                .cloned()
                .unwrap_or_else(|| m.user_id.chars().take(10).collect());
            (m, dn)
        })
        .collect();
    Ok(GroupDto::from_records(rec, conv_name, members))
}

#[tauri::command]
pub async fn publish_group_announcement(
    state: State<'_, DesktopAppState>,
    group_id: String,
    announcement: String,
) -> Result<String, String> {
    let ann = state
        .core
        .publish_group_announcement(group_id, announcement)
        .await
        .map_err(err_str)?;
    Ok(ann.msg_id)
}

#[tauri::command]
pub async fn sync_group(
    state: State<'_, DesktopAppState>,
    group_id: String,
) -> Result<usize, String> {
    let rep = state.core.sync_group(group_id).await.map_err(err_str)?;
    Ok(rep.messages_inserted)
}

#[tauri::command]
pub async fn broadcast_text(
    state: State<'_, DesktopAppState>,
    target_user_ids: Vec<String>,
    text: String,
) -> Result<BroadcastResultDto, String> {
    if target_user_ids.is_empty() {
        return Err("请至少选择一名接收同事".to_string());
    }
    let mut uids = Vec::with_capacity(target_user_ids.len());
    for raw in target_user_ids {
        uids.push(parse_user_id(&raw)?);
    }
    let report = state
        .core
        .broadcast_text_message(uids, text)
        .await
        .map_err(err_str)?;
    let peer_names = build_peer_name_map(&state.core).await;
    Ok(map_broadcast_result(report, &peer_names))
}

#[tauri::command]
pub async fn broadcast_file(
    state: State<'_, DesktopAppState>,
    target_user_ids: Vec<String>,
    file_path: String,
) -> Result<BroadcastResultDto, String> {
    if target_user_ids.is_empty() {
        return Err("请至少选择一名接收同事".to_string());
    }
    let mut uids = Vec::with_capacity(target_user_ids.len());
    for raw in target_user_ids {
        uids.push(parse_user_id(&raw)?);
    }
    let report = state
        .core
        .broadcast_file(uids, PathBuf::from(file_path))
        .await
        .map_err(err_str)?;
    let peer_names = build_peer_name_map(&state.core).await;
    Ok(map_broadcast_result(report, &peer_names))
}

fn map_broadcast_result(
    report: lm_core::BroadcastReport,
    peer_names: &HashMap<String, String>,
) -> BroadcastResultDto {
    let outcomes = report
        .outcomes
        .into_iter()
        .map(|o| {
            let uid_hex = id_to_hex(&o.user_id);
            let display_name = peer_names
                .get(&uid_hex)
                .cloned()
                .unwrap_or_else(|| uid_hex.chars().take(10).collect());
            let (status, detail) = match o.status {
                BroadcastStatus::Delivered { delivered_devices } => (
                    "delivered".to_string(),
                    Some(format!("已送达 {delivered_devices} 台设备")),
                ),
                BroadcastStatus::QueuedOffline { offline_notice } => (
                    "queued_offline".to_string(),
                    offline_notice.or_else(|| Some("对方离线，已加入自动补发队列".to_string())),
                ),
                BroadcastStatus::QueuedTransfer { transfer_id } => (
                    "queued_transfer".to_string(),
                    Some(format!(
                        "已加入文件队列 ({})",
                        &transfer_id[..transfer_id.len().min(8)]
                    )),
                ),
                BroadcastStatus::Failed(reason) => ("failed".to_string(), Some(reason)),
            };
            BroadcastOutcomeDto {
                user_id: uid_hex,
                display_name,
                msg_id: o.msg_id,
                status,
                detail,
            }
        })
        .collect();
    BroadcastResultDto { outcomes }
}

fn parse_manual_socket_addr(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入对端 IP 地址".to_string());
    }
    if let Ok(addr) = trimmed.parse::<SocketAddr>() {
        return Ok(addr);
    }
    format!("{trimmed}:{}", lm_proto::DEFAULT_QUIC_PORT)
        .parse::<SocketAddr>()
        .map_err(|_| {
            format!("无效的 IP 或端口格式: {trimmed}（示例: 192.168.1.50 或 192.168.1.50:47682）")
        })
}

#[tauri::command]
pub async fn send_manual_ip_message(
    state: State<'_, DesktopAppState>,
    addr: String,
    text: String,
) -> Result<String, String> {
    let sock = parse_manual_socket_addr(&addr)?;
    let ack = state
        .core
        .send_direct_message_to_addr(sock, text)
        .await
        .map_err(err_str)?;
    info!(%sock, msg_id = %ack.msg_id, "manual IP message delivered");
    Ok(ack.msg_id)
}

#[tauri::command]
pub async fn send_manual_ip_file(
    state: State<'_, DesktopAppState>,
    addr: String,
    file_path: String,
) -> Result<String, String> {
    let sock = parse_manual_socket_addr(&addr)?;
    let res = state
        .core
        .send_file_now_to_addr(sock, PathBuf::from(file_path))
        .await
        .map_err(err_str)?;
    info!(%sock, transfer_id = %res.transfer_id, "manual IP file delivered");
    Ok(res.transfer_id)
}

// ---------------------------------------------------------------------------
// 6. Network & Relay Controls + Nudge Hook
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn set_relay_enabled(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    enabled: bool,
) -> Result<NetworkStatusDto, String> {
    state.core.set_relay_enabled(enabled);
    state.sync_relay_menu_label();
    let _ = app.emit(CORE_EVENT_CHANNEL, UiCoreEvent::RelayToggled { enabled });
    Ok(build_network_status_inner(&state.core))
}

#[tauri::command]
pub async fn trigger_discovery_burst(state: State<'_, DesktopAppState>) -> Result<(), String> {
    state.core.trigger_discovery_burst();
    state.core.trigger_gossip();
    Ok(())
}

#[tauri::command]
pub async fn notify_network_change(state: State<'_, DesktopAppState>) -> Result<(), String> {
    state.core.notify_network_change();
    Ok(())
}

#[tauri::command]
pub async fn send_nudge(
    state: State<'_, DesktopAppState>,
    target_user_id: String,
    conv_id: Option<String>,
    message: String,
) -> Result<String, String> {
    let uid = parse_user_id(&target_user_id)?;
    let ack = state
        .core
        .send_nudge(uid, conv_id, message)
        .await
        .map_err(|err| {
            warn!(%err, "send_nudge failed");
            crate::errors::humanize_core_error(&err)
        })?;
    Ok(format!("{:?}", ack.status))
}

#[tauri::command]
pub async fn send_typing(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    is_typing: bool,
) -> Result<(), String> {
    let (_, _, _, _, presence) = state.core.local_profile();
    if presence == lm_proto::PresenceStatus::Invisible {
        return Ok(());
    }

    if let Some(peer_hex) = conv_id.strip_prefix("dm:") {
        let uid = parse_user_id(peer_hex)?;
        if uid == state.core.user_id() {
            return Ok(());
        }
        let core = std::sync::Arc::clone(&state.core);
        tokio::spawn(async move {
            if let Err(err) = core.send_typing(conv_id, uid, is_typing).await {
                debug!(%err, "send_typing dm skipped");
            }
        });
        return Ok(());
    }

    if let Some(gid) = conv_id.strip_prefix("grp:") {
        const MAX_GROUP_TYPING_MEMBERS: usize = 30;
        let core = std::sync::Arc::clone(&state.core);
        let group_id = gid.to_string();
        tokio::spawn(async move {
            let members = match core.storage().list_group_members(group_id.clone()).await {
                Ok(list) => list,
                Err(err) => {
                    debug!(%err, group_id = %group_id, "send_typing group lookup failed");
                    return;
                }
            };
            if members.len() > MAX_GROUP_TYPING_MEMBERS {
                return;
            }
            let self_uid = core.user_id();
            for member in members {
                let Ok(uid) = hex_to_id(&member.user_id) else {
                    continue;
                };
                if uid == self_uid {
                    continue;
                }
                if let Err(err) = core.send_typing(conv_id.clone(), uid, is_typing).await {
                    debug!(%err, group_id = %group_id, "send_typing group member skipped");
                }
            }
        });
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// 6. Fix-4: Telegram-Style Reactions & Offline Custom Sticker Library
// ---------------------------------------------------------------------------

fn detect_sticker_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

fn sticker_record_to_dto(rec: CustomStickerRecord) -> CustomStickerDto {
    CustomStickerDto {
        sticker_id: rec.sticker_id,
        cas_hash: rec.cas_hash,
        name: rec.name,
        mime_type: rec.mime_type,
        width: rec.width,
        height: rec.height,
        sort_order: rec.sort_order,
        created_at: rec.created_at,
    }
}

async fn store_sticker_bytes_inner(
    core: &LimesCore,
    mut raw_bytes: Vec<u8>,
    name: String,
) -> Result<CustomStickerDto, String> {
    if raw_bytes.is_empty() {
        return Err("表情图片内容为空".to_string());
    }
    let Some(mut mime) = detect_sticker_mime(&raw_bytes) else {
        return Err("仅支持 PNG、JPG、WebP 或 GIF 格式的图片".to_string());
    };

    // If a regular static image exceeds the 2 MiB sticker cap (e.g., saving a large chat photo
    // to the sticker library), automatically downscale it to <= 320px PNG.
    if raw_bytes.len() > lm_core::MAX_STICKER_BYTES {
        if mime == "image/gif" {
            return Err("动图表情体积不能超过 2 MB".to_string());
        }
        let converted = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
            let img =
                image::load_from_memory(&raw_bytes).map_err(|e| format!("解析图片失败: {e}"))?;
            let resized = img.resize(320, 320, image::imageops::FilterType::Triangle);
            let mut out = Vec::new();
            let encoder = image::codecs::png::PngEncoder::new(&mut out);
            let rgba = resized.to_rgba8();
            image::ImageEncoder::write_image(
                encoder,
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("压缩表情失败: {e}"))?;
            Ok(out)
        })
        .await
        .map_err(err_str)??;
        raw_bytes = converted;
        mime = "image/png";
    }

    if raw_bytes.len() > lm_core::MAX_STICKER_BYTES {
        return Err("表情图片超过 2 MB 限制".to_string());
    }

    let bytes_for_dim = raw_bytes.clone();
    let (width, height) = tokio::task::spawn_blocking(move || {
        image::ImageReader::new(std::io::Cursor::new(&bytes_for_dim))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok())
            .unwrap_or((128, 128))
    })
    .await
    .unwrap_or((128, 128));

    let now_ms = now_unix_ms();
    let (cas_rec, _) = core
        .storage()
        .put_cas_object(raw_bytes, mime.to_string(), true, now_ms)
        .await
        .map_err(err_str)?;

    let clean_name: String = name.trim().chars().take(24).collect();
    let saved = core
        .storage()
        .upsert_custom_sticker(CustomStickerRecord {
            sticker_id: ulid::Ulid::new().to_string(),
            cas_hash: cas_rec.hash,
            name: clean_name,
            mime_type: mime.to_string(),
            width,
            height,
            sort_order: 0,
            created_at: now_ms,
        })
        .await
        .map_err(err_str)?;

    Ok(sticker_record_to_dto(saved))
}

#[tauri::command]
pub async fn toggle_message_reaction(
    state: State<'_, DesktopAppState>,
    msg_id: String,
    emoji: String,
) -> Result<bool, String> {
    let rec = state
        .core
        .toggle_message_reaction(msg_id, emoji)
        .await
        .map_err(err_str)?;
    Ok(!rec.removed)
}

#[tauri::command]
pub async fn list_custom_stickers(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<CustomStickerDto>, String> {
    let rows = state
        .core
        .storage()
        .list_custom_stickers()
        .await
        .map_err(err_str)?;
    Ok(rows.into_iter().map(sticker_record_to_dto).collect())
}

#[tauri::command]
pub async fn upload_custom_sticker(
    state: State<'_, DesktopAppState>,
    path: Option<String>,
    bytes: Option<Vec<u8>>,
    name: Option<String>,
) -> Result<CustomStickerDto, String> {
    let (raw_bytes, inferred_name) = if let Some(b) = bytes {
        (b, name.unwrap_or_default())
    } else if let Some(p_str) = path {
        let p = PathBuf::from(&p_str);
        if !p.is_file() {
            return Err(format!("表情文件不存在: {p_str}"));
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let data = tokio::fs::read(&p).await.map_err(err_str)?;
        (data, name.unwrap_or(stem))
    } else {
        return Err("请提供本地表情图片".to_string());
    };

    store_sticker_bytes_inner(&state.core, raw_bytes, inferred_name).await
}

#[tauri::command]
pub async fn save_message_image_as_sticker(
    state: State<'_, DesktopAppState>,
    cas_hash: Option<String>,
    local_path: Option<String>,
    name: Option<String>,
) -> Result<CustomStickerDto, String> {
    let core = &state.core;
    if let Some(hash) = cas_hash.filter(|h| !h.trim().is_empty()) {
        let trimmed = hash.trim().to_string();
        let found = core
            .storage()
            .get_cas_object(trimmed, now_unix_ms())
            .await
            .map_err(err_str)?;
        if let Some((_, bytes)) = found {
            return store_sticker_bytes_inner(core, bytes, name.unwrap_or_default()).await;
        }
    }

    if let Some(p_str) = local_path.filter(|p| !p.trim().is_empty()) {
        let p = PathBuf::from(&p_str);
        if !p.is_file() {
            return Err("原图片文件已不存在，无法保存到表情库".to_string());
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let data = tokio::fs::read(&p).await.map_err(err_str)?;
        return store_sticker_bytes_inner(core, data, name.unwrap_or(stem)).await;
    }

    Err("未找到可保存的图片内容".to_string())
}

#[tauri::command]
pub async fn delete_custom_sticker(
    state: State<'_, DesktopAppState>,
    sticker_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .delete_custom_sticker(sticker_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn reorder_custom_stickers(
    state: State<'_, DesktopAppState>,
    ordered_ids: Vec<String>,
) -> Result<(), String> {
    state
        .core
        .storage()
        .reorder_custom_stickers(ordered_ids)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn send_custom_sticker(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    sticker_id: String,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let core = &state.core;
    let Some(sticker) = core
        .storage()
        .get_custom_sticker(sticker_id.clone())
        .await
        .map_err(err_str)?
    else {
        return Err("所选表情不存在或已被删除".to_string());
    };
    let report = core
        .send_sticker_message(
            conv_id,
            sticker.cas_hash,
            sticker.name,
            sticker.mime_type,
            sticker.width,
            sticker.height,
            reply_to_id,
        )
        .await
        .map_err(err_str)?;
    if let Err(err) = core.storage().delete_draft(report.conv_id.clone()).await {
        debug!(%err, "failed clearing draft after send_custom_sticker");
    }
    Ok(report)
}

#[tauri::command]
pub async fn read_cas_media_by_hash(
    state: State<'_, DesktopAppState>,
    hash: String,
) -> Result<Option<String>, String> {
    read_avatar_by_hash(state, hash).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_msg(msg_type: MessageType, content: &str, status: MessageStatus) -> MessageRecord {
        MessageRecord {
            msg_id: "m1".to_string(),
            conv_id: "self".to_string(),
            sender_uid: "u1".to_string(),
            sender_did: "d1".to_string(),
            msg_type,
            content: content.to_string(),
            reply_to_id: None,
            status,
            created_at: 1000,
            sort_ts: 1000,
            extra_json: None,
        }
    }

    #[test]
    fn reply_summary_formats_folder_json_cleanly() {
        let msg = sample_msg(
            MessageType::Folder,
            r#"{"folder_name":"结构终版图纸","total_files":14,"total_bytes":42000}"#,
            MessageStatus::Delivered,
        );
        let (summary, file_name) = format_reply_summary(&msg);
        assert_eq!(summary, "[文件夹] 结构终版图纸 (14 项)");
        assert_eq!(file_name.as_deref(), Some("结构终版图纸"));
    }

    #[test]
    fn reply_summary_handles_recalled_and_image_files() {
        let recalled = sample_msg(MessageType::Text, "秘密文本", MessageStatus::Recalled);
        assert_eq!(format_reply_summary(&recalled).0, "原消息已撤回");

        let img_file = sample_msg(MessageType::File, "screenshot_01.png", MessageStatus::Sent);
        assert_eq!(
            format_reply_summary(&img_file).0,
            "[图片] screenshot_01.png"
        );

        let pdf_file = sample_msg(MessageType::File, "会审纪要.pdf", MessageStatus::Sent);
        assert_eq!(format_reply_summary(&pdf_file).0, "[文件] 会审纪要.pdf");
    }

    #[test]
    fn windows_shell_path_normalization_handles_spaces_cjk_unc_and_drive_roots() {
        assert_eq!(
            normalize_windows_shell_path_str(r"\\?\D:\Limes Data\2026-12\图纸 终版.pdf"),
            r"D:\Limes Data\2026-12\图纸 终版.pdf"
        );
        assert_eq!(
            normalize_windows_shell_path_str(r"\\?\UNC\fileserver\share\设计 图纸\a.dwg"),
            r"\\fileserver\share\设计 图纸\a.dwg"
        );
        assert_eq!(
            normalize_windows_shell_path_str("D:/RecvFiles//2026-12/报告.docx/"),
            r"D:\RecvFiles\2026-12\报告.docx"
        );
        assert_eq!(normalize_windows_shell_path_str(r"\\?\D:\"), r"D:\");
        assert!(is_windows_drive_root(r"D:\"));
        assert!(!is_windows_drive_root(r"D:\RecvFiles"));
    }

    #[test]
    fn extended_long_path_candidate_adds_prefix_for_long_paths_only() {
        assert!(to_extended_long_path_candidate(r"D:\short\a.pdf").is_none());
        let long_local = format!(r"D:\{}", "中文目录\\".repeat(60));
        assert!(
            to_extended_long_path_candidate(&long_local)
                .as_deref()
                .is_some_and(|p| p.starts_with(r"\\?\D:\"))
        );
        let long_unc = format!(r"\\server\share\{}", "dir\\".repeat(70));
        assert!(
            to_extended_long_path_candidate(&long_unc)
                .as_deref()
                .is_some_and(|p| p.starts_with(r"\\?\UNC\server\share\"))
        );
    }

    #[tokio::test]
    async fn pending_transfer_commands_handle_db_only_synced_cards_without_not_found() {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-test-tmp")
        };
        let test_dir = base.join(format!("desktop-pending-cmd-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&test_dir).expect("create test dir");

        let mut cfg = lm_core::CoreConfig::desktop(&test_dir, "Alice", "Alice-PC");
        cfg.bind_ip = std::net::Ipv4Addr::LOCALHOST;
        cfg.quic_port = 0;
        cfg.discovery_port = 0;
        let core = LimesCore::start(cfg).await.expect("start desktop core");

        core.storage()
            .upsert_conversation(ConversationRecord {
                conv_id: SELF_CONV_ID.to_string(),
                conv_type: ConversationType::SelfChat,
                title: "我的设备（文件传输助手）".to_string(),
                is_pinned: true,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 1000,
            })
            .await
            .expect("upsert self conv");
        core.storage()
            .insert_message(
                MessageRecord {
                    msg_id: "msg_sync_cmd".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: id_to_hex(&core.user_id()),
                    sender_did: "aa".repeat(32),
                    msg_type: MessageType::File,
                    content: "spec.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 1000,
                    sort_ts: 1000,
                    extra_json: None,
                },
                Some("spec.pdf".to_string()),
            )
            .await
            .expect("insert msg");
        core.storage()
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_sync_cmd".to_string(),
                msg_id: "msg_sync_cmd".to_string(),
                direction: TransferDirection::Recv,
                peer_did: "aa".repeat(32),
                file_name: "spec.pdf".to_string(),
                rel_path: String::new(),
                total_size: 4096,
                chunk_size: 65536,
                blake3_hash: Some("bb".repeat(32)),
                local_path: String::new(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::PendingManual,
                updated_at: 1000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert synced card");

        // Accepting a DB-only synced card with Save-As path must route to pull logic rather than
        // failing with TransferNotFound when no in-memory stream is parked.
        let accept_err = accept_pending_transfer_inner(
            &core,
            "tf_sync_cmd".to_string(),
            Some(
                test_dir
                    .join("custom_spec.pdf")
                    .to_string_lossy()
                    .into_owned(),
            ),
        )
        .await
        .expect_err("offline source should fail with source-offline message");
        assert!(
            !accept_err.contains("不存在"),
            "unexpected TransferNotFound error: {accept_err}"
        );
        assert!(
            accept_err.contains("不在线"),
            "expected offline source error, got: {accept_err}"
        );

        // Declining a DB-only synced card must cancel the DB row cleanly with no TransferNotFound.
        reject_pending_transfer_inner(&core, "tf_sync_cmd".to_string())
            .await
            .expect("reject DB-only synced card");
        let after = core
            .storage()
            .get_file_transfer("tf_sync_cmd".to_string())
            .await
            .expect("get ft")
            .expect("ft present");
        assert_eq!(after.state, TransferState::Canceled);

        // Repeating reject on already-canceled or missing IDs stays idempotent.
        reject_pending_transfer_inner(&core, "tf_sync_cmd".to_string())
            .await
            .expect("re-reject canceled card");
        reject_pending_transfer_inner(&core, "tf_missing".to_string())
            .await
            .expect("reject missing card");

        core.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
