use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lm_core::{LimesCore, SELF_CONV_ID, SendMessageReport, dm_conv_id, hex_to_id, id_to_hex};
use lm_net::PeerRoute;
use lm_storage::{ConversationRecord, ConversationType, DraftRecord, MessageStatus, MessageType};
use tauri::{AppHandle, State};
use tracing::{debug, warn};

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
    // Note: `storage.list_messages` returns rows ordered newest-first (`ORDER BY sort_ts DESC, msg_id DESC`).
    let recent = core
        .storage()
        .list_messages(conv.conv_id.clone(), None, fetch_limit)
        .await
        .ok()?;
    let mut checked_incoming = 0usize;
    let mut saw_all = false;
    for msg in &recent {
        if msg.sender_uid == self_uid_hex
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

use super::{
    best_peer_display_name, build_network_status_inner, build_peer_name_map,
    ensure_self_conversation_exists, err_str, hydrate_messages, list_all_transfers_inner,
    message_preview_text, now_unix_ms, parse_user_id, send_single_path_to_conv,
};
use crate::dto::{
    AppLockStatusDto, ConversationDto, DraftDto, GroupDto, GroupReadStatusDto, MessageDto,
    NetworkStatusDto, PeerDto, SelfProfileDto, WorkbenchSnapshotDto,
};
use crate::state::DesktopAppState;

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

    let all_conv_records = core
        .storage()
        .list_all_conversations()
        .await
        .map_err(err_str)?;
    let mut conversations = Vec::with_capacity(all_conv_records.len());
    let mut drafts = Vec::new();
    let mut conv_titles: HashMap<String, String> = HashMap::new();

    for mut conv in all_conv_records {
        // Resolve human-friendly DM title from peer remark / display_name.
        if let Some(uid_hex) = conv.conv_id.strip_prefix("dm:")
            && let Some(name) = peer_names.get(uid_hex)
        {
            conv.title = name.clone();
        } else if conv.conv_id == SELF_CONV_ID {
            conv.title = "我的设备（文件传输助手）".to_string();
        }
        conv_titles.insert(conv.conv_id.clone(), conv.title.clone());

        if conv.is_hidden {
            continue;
        }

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

        let unread_mention_type = compute_unread_mention_type(core, &conv, &self_uid_hex).await;
        conversations.push(
            ConversationDto::from_record(conv, last_msg_preview, draft_content)
                .with_unread_mention(unread_mention_type),
        );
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
    match core
        .storage()
        .get_conversation(conv_id.clone())
        .await
        .map_err(err_str)?
    {
        None => {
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
                    is_hidden: false,
                })
                .await
                .map_err(err_str)?;
        }
        Some(existing) if existing.is_hidden => {
            core.storage()
                .set_conversation_hidden(conv_id.clone(), false)
                .await
                .map_err(err_str)?;
        }
        Some(_) => {}
    }
    Ok(conv_id)
}

#[tauri::command]
pub async fn open_group_conversation(
    state: State<'_, DesktopAppState>,
    group_id: String,
) -> Result<ConversationDto, String> {
    let core = &state.core;
    core.storage()
        .get_group(group_id.clone())
        .await
        .map_err(err_str)?
        .ok_or_else(|| "未找到该群聊，可能已被移除".to_string())?;

    let conv_id = format!("grp:{group_id}");
    let mut conv = core
        .storage()
        .get_conversation(conv_id.clone())
        .await
        .map_err(err_str)?
        .ok_or_else(|| "未找到对应的群会话".to_string())?;

    if conv.is_hidden {
        core.storage()
            .set_conversation_hidden(conv_id.clone(), false)
            .await
            .map_err(err_str)?;
        conv.is_hidden = false;
    }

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

    let draft_content = core
        .storage()
        .get_draft(conv.conv_id.clone())
        .await
        .ok()
        .flatten()
        .map(|d| d.content);

    let self_uid_hex = id_to_hex(&core.user_id());
    let unread_mention_type = compute_unread_mention_type(core, &conv, &self_uid_hex).await;
    Ok(
        ConversationDto::from_record(conv, last_msg_preview, draft_content)
            .with_unread_mention(unread_mention_type),
    )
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
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
    msg_ids: Vec<String>,
) -> Result<usize, String> {
    let count = state
        .core
        .mark_messages_read(conv_id, msg_ids)
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(count)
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
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
    muted: bool,
) -> Result<bool, String> {
    let ok = state
        .core
        .storage()
        .set_conversation_muted(conv_id, muted)
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(ok)
}

#[tauri::command]
pub async fn hide_conversation(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<bool, String> {
    if conv_id == SELF_CONV_ID {
        return Err("文件传输助手会话不可隐藏".to_string());
    }
    let ok = state
        .core
        .storage()
        .set_conversation_hidden(conv_id, true)
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(ok)
}

#[tauri::command]
pub async fn clear_conversation_messages(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<usize, String> {
    let removed = state
        .core
        .storage()
        .clear_conversation_messages(conv_id)
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(removed)
}

#[tauri::command]
pub async fn delete_conversation(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<bool, String> {
    if conv_id == SELF_CONV_ID {
        return Err("文件传输助手会话不可删除".to_string());
    }
    let ok = state
        .core
        .storage()
        .delete_conversation(conv_id)
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(ok)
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
