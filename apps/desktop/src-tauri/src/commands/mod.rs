//! Organized desktop Tauri IPC commands grouped by product domain.

pub mod chat;
pub mod files;
pub mod groups;
pub mod notify;
pub mod screenshot;
pub mod search;
pub mod settings;
pub mod share;
pub mod update;
pub mod workbench;

// Keep internal cross-module helper paths (`crate::commands::*`) stable for callers outside `commands/`.
pub(crate) use files::{
    load_image_thumbnail_data_url, normalize_windows_shell_path_str, reject_if_in_burn_media_dir,
    send_single_path_to_conv,
};
pub(crate) use screenshot::spawn_ocr_idle_reaper;
pub(crate) use settings::build_auto_reply_config;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use lm_core::{LimesCore, SELF_CONV_ID, hex_to_id, id_to_hex};
use lm_net::{PeerRoute, Route};
use lm_proto::UserId;
use lm_storage::{
    ConversationRecord, ConversationType, MessageRecord, MessageStatus, MessageType, PeerRecord,
    TransferDirection, TransferState,
};

use crate::dto::{
    AckMemberDto, AckNoticeCardDto, MessageDto, MessageReactionDto, NetworkStatusDto, PollCardDto,
    PollJielongEntryDto, PollOptionDto, RaffleBlindBoxDrawDto, RaffleCardDto, RaffleGroupTeamDto,
    RaffleParticipantDto, RaffleUnclaimedLotDto, ReplyPreviewDto, TransferDto, UiConnectionKind,
    is_image_file_name,
};

pub(super) const MAX_IMAGE_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
pub(super) const MAX_INSPECT_FILES: usize = 50_000;

pub(super) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn err_str(err: impl std::fmt::Display) -> String {
    crate::errors::humanize_error_msg(err)
}

pub(super) fn parse_user_id(hex: &str) -> Result<UserId, String> {
    hex_to_id(hex).map_err(|_| "无效的联系人标识".to_string())
}

pub(super) fn best_peer_display_name(peer: &PeerRecord) -> String {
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

pub(super) fn build_network_status_inner(core: &LimesCore) -> NetworkStatusDto {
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

pub(super) fn message_preview_text(msg: &MessageRecord) -> String {
    if msg.status == MessageStatus::Recalled {
        return "[消息已撤回]".to_string();
    }
    if let Some(burn_label) = lm_core::burn_preview_text(msg) {
        return burn_label.to_string();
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

pub(super) async fn ensure_self_conversation_exists(core: &LimesCore) -> Result<(), String> {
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
                is_hidden: false,
            })
            .await
            .map_err(err_str)?;
    }
    Ok(())
}

pub(super) async fn check_paths_exist_batch(paths: Vec<String>) -> Vec<bool> {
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

pub(super) async fn list_all_transfers_inner(core: &LimesCore) -> Result<Vec<TransferDto>, String> {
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
// 2. Conversations & Messages
// ---------------------------------------------------------------------------

pub(crate) fn format_reply_summary(msg: &MessageRecord) -> (String, Option<String>) {
    if msg.status == MessageStatus::Recalled {
        return ("原消息已撤回".to_string(), None);
    }
    if let Some(burn_label) = lm_core::burn_preview_text(msg) {
        return (burn_label.to_string(), None);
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

pub(super) async fn resolve_reply_preview(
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
    let is_burn = lm_core::burn_preview_text(quoted).is_some();
    if !is_recalled
        && !is_burn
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
            &self_uid_hex,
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
