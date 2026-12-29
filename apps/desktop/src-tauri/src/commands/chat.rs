use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use lm_core::{
    LimesCore, MAX_BURN_IMAGE_INPUT_BYTES, MAX_BURN_IMAGE_WIRE_BYTES, SELF_CONV_ID,
    SendMessageReport, detect_burn_image_mime, dm_conv_id, hex_to_id, id_to_hex,
    resolve_safe_burn_media_path,
};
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

    let group_records = core.storage().list_groups().await.map_err(err_str)?;
    let group_avatar_by_conv: HashMap<String, Option<String>> = group_records
        .iter()
        .map(|g| (g.conv_id.clone(), g.avatar_hash.clone()))
        .collect();

    let all_conv_records = core
        .storage()
        .list_all_conversations()
        .await
        .map_err(err_str)?;
    let mut visible_convs = Vec::with_capacity(all_conv_records.len());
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
        visible_convs.push(conv);
    }

    let last_msg_ids: Vec<String> = visible_convs
        .iter()
        .filter_map(|c| c.last_msg_id.clone())
        .collect();
    let last_msgs_by_id = core
        .storage()
        .get_messages_by_ids(last_msg_ids)
        .await
        .map_err(err_str)?;
    let mut drafts_by_conv: HashMap<String, DraftRecord> = core
        .storage()
        .list_all_drafts()
        .await
        .map_err(err_str)?
        .into_iter()
        .map(|d| (d.conv_id.clone(), d))
        .collect();

    let mut conversations = Vec::with_capacity(visible_convs.len());
    let mut drafts = Vec::new();
    for conv in visible_convs {
        let last_msg_preview = conv
            .last_msg_id
            .as_deref()
            .and_then(|mid| last_msgs_by_id.get(mid))
            .map(message_preview_text)
            .unwrap_or_default();

        let draft = drafts_by_conv.remove(&conv.conv_id);
        let draft_content = draft.as_ref().map(|d| d.content.clone());
        if let Some(d) = draft {
            drafts.push(DraftDto {
                conv_id: d.conv_id,
                content: d.content,
                reply_to_id: d.reply_to_id,
                updated_at: d.updated_at,
            });
        }

        let unread_mention_type =
            if conv.unread_count > 0 && conv.conv_type == ConversationType::Group {
                compute_unread_mention_type(core, &conv, &self_uid_hex).await
            } else {
                None
            };
        let avatar_hash = group_avatar_by_conv
            .get(&conv.conv_id)
            .cloned()
            .flatten();
        conversations.push(
            ConversationDto::from_record(conv, last_msg_preview, draft_content)
                .with_avatar_hash(avatar_hash)
                .with_unread_mention(unread_mention_type),
        );
    }

    let mut members_by_group: HashMap<String, Vec<lm_storage::GroupMemberRecord>> = HashMap::new();
    for m in core
        .storage()
        .list_all_group_members()
        .await
        .map_err(err_str)?
    {
        members_by_group
            .entry(m.group_id.clone())
            .or_default()
            .push(m);
    }

    let mut groups = Vec::with_capacity(group_records.len());
    for g in group_records {
        let members = members_by_group.remove(&g.group_id).unwrap_or_default();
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
    let group = core
        .storage()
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
            .with_avatar_hash(group.avatar_hash)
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

async fn retry_burn_message(
    core: &LimesCore,
    msg: lm_storage::MessageRecord,
    uid_hex: &str,
    uid: lm_proto::UserId,
    burn: lm_core::BurnExtra,
) -> Result<SendMessageReport, String> {
    let self_uid_hex = id_to_hex(&core.user_id());
    if !msg.sender_uid.eq_ignore_ascii_case(&self_uid_hex) {
        return Err("只能重发自己发送的阅后即焚消息".to_string());
    }
    if burn.burned {
        return Err("该阅后即焚消息已销毁，无法重发".to_string());
    }
    if burn.revealed_at_ms.is_some() {
        return Err("该阅后即焚消息已被查看拆封，无法重发".to_string());
    }
    if burn.is_expired_at(now_unix_ms()) {
        let _ = core.burn_message_now(msg.msg_id.clone()).await;
        return Err("该阅后即焚消息已过期销毁，无法重发".to_string());
    }

    let in_outbox_before = core
        .storage()
        .list_due_outbox(Some(uid_hex.to_string()), i64::MAX, 10_000)
        .await
        .map(|rows| rows.iter().any(|r| r.msg_id == msg.msg_id))
        .unwrap_or(false);

    let flushed = match core.flush_outbox_for_user(Some(uid)).await {
        Ok(n) => n,
        Err(err) => {
            warn!(%err, "flush_outbox_for_user failed during retry_message");
            0
        }
    };

    if in_outbox_before {
        let still_in_outbox = core
            .storage()
            .list_due_outbox(Some(uid_hex.to_string()), i64::MAX, 10_000)
            .await
            .map(|rows| rows.iter().any(|r| r.msg_id == msg.msg_id))
            .unwrap_or(false);
        return Ok(SendMessageReport {
            msg_id: msg.msg_id,
            conv_id: msg.conv_id,
            delivered_devices: if still_in_outbox { 0 } else { flushed.max(1) },
            queued_offline: still_in_outbox,
            offline_notice: None,
        });
    }

    // Old message is not in outbox: stage image bytes first (if any), delete old record + old
    // burn_media file, then send fresh so no duplicate msg_id or orphaned burn media remains.
    if msg.msg_type == MessageType::Image {
        let Some(media_file) = burn.media_file.as_deref() else {
            return Err("原阅后即焚图片已不存在，无法重发".to_string());
        };
        let burn_dir = core.storage().layout().burn_media_dir();
        let Some(orig_path) = resolve_safe_burn_media_path(&burn_dir, media_file) else {
            return Err("原阅后即焚图片路径无效".to_string());
        };
        if !orig_path.is_file() {
            return Err("原阅后即焚图片已不存在，无法重发".to_string());
        }
        let raw = tokio::fs::read(&orig_path).await.map_err(err_str)?;
        let (prepared, ext) =
            tokio::task::spawn_blocking(move || compress_burn_image_if_needed(raw))
                .await
                .map_err(err_str)??;
        tokio::fs::create_dir_all(&burn_dir)
            .await
            .map_err(err_str)?;
        let staging = burn_dir.join(format!("tmp_{}.{}", ulid::Ulid::new(), ext));
        tokio::fs::write(&staging, &prepared)
            .await
            .map_err(err_str)?;

        let _ = core.delete_message(msg.msg_id.clone()).await;
        let res = core
            .send_burn_image_to_user(uid, staging.clone(), burn.ttl_secs, msg.reply_to_id)
            .await
            .map_err(err_str);
        let _ = tokio::fs::remove_file(&staging).await;
        return res;
    }

    let _ = core.delete_message(msg.msg_id.clone()).await;
    core.send_burn_text_to_user(uid, msg.content, burn.ttl_secs, msg.reply_to_id)
        .await
        .map_err(err_str)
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
        if let Some(burn) = msg
            .extra_json
            .as_deref()
            .and_then(lm_core::BurnExtra::parse)
        {
            let uid_hex_owned = uid_hex.to_string();
            return retry_burn_message(core, msg, &uid_hex_owned, uid, burn).await;
        }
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
    state.core.delete_message(msg_id).await.map_err(err_str)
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
    if msg
        .extra_json
        .as_deref()
        .and_then(lm_core::BurnExtra::parse)
        .is_some()
    {
        return Err("阅后即焚消息不可转发".to_string());
    }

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

// ---------------------------------------------------------------------------
// 4. Single-Chat Burn-After-Reading Commands (Text + Image)
// ---------------------------------------------------------------------------

pub(crate) fn compress_burn_image_if_needed(
    raw: Vec<u8>,
) -> Result<(Vec<u8>, &'static str), String> {
    if raw.is_empty() {
        return Err("图片内容为空".to_string());
    }
    if raw.len() > MAX_BURN_IMAGE_INPUT_BYTES {
        return Err("阅后即焚图片不能超过 8 MB".to_string());
    }
    let Some((_mime, ext)) = detect_burn_image_mime(&raw) else {
        return Err("仅支持发送 PNG、JPG、WebP、GIF 或 BMP 格式图片".to_string());
    };
    if raw.len() <= MAX_BURN_IMAGE_WIRE_BYTES {
        return Ok((raw, ext));
    }

    let decoded = image::load_from_memory(&raw).map_err(|e| format!("解析图片失败: {e}"))?;
    let mut max_dim = 1920u32;
    for _ in 0..4 {
        let resized = if decoded.width() > max_dim || decoded.height() > max_dim {
            decoded.resize(max_dim, max_dim, image::imageops::FilterType::Triangle)
        } else {
            decoded.clone()
        };
        let rgb = resized.to_rgb8();
        for quality in [82u8, 70, 58] {
            let mut out = Vec::new();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("压缩阅后即焚图片失败: {e}"))?;
            if out.len() <= MAX_BURN_IMAGE_WIRE_BYTES {
                return Ok((out, "jpg"));
            }
        }
        max_dim = (max_dim * 3) / 4;
    }
    Err("阅后即焚图片压缩后仍超过传输上限（2.5 MB），请选择更小的图片".to_string())
}

#[tauri::command]
pub fn set_active_burn_mode(
    state: State<'_, DesktopAppState>,
    conv_id: Option<String>,
    ttl_secs: Option<u32>,
) {
    let next = match (
        conv_id.filter(|c| c.starts_with("dm:") && !c.trim().is_empty()),
        ttl_secs,
    ) {
        (Some(cid), Some(ttl)) if lm_core::validate_burn_ttl(ttl).is_ok() => Some((cid, ttl)),
        _ => None,
    };
    state.set_active_burn_mode(next);
}

#[tauri::command]
pub async fn send_burn_text_message(
    state: State<'_, DesktopAppState>,
    target_user_id: String,
    text: String,
    ttl_secs: u32,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let uid = parse_user_id(&target_user_id)?;
    state
        .core
        .send_burn_text_to_user(uid, text, ttl_secs, reply_to_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn send_burn_image_message(
    state: State<'_, DesktopAppState>,
    target_user_id: String,
    file_path: String,
    ttl_secs: u32,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let uid = parse_user_id(&target_user_id)?;
    let src = PathBuf::from(&file_path);
    let meta = tokio::fs::metadata(&src)
        .await
        .map_err(|_| "未找到指定的图片文件".to_string())?;
    if !meta.is_file() {
        return Err("阅后即焚仅支持发送单张图片文件".to_string());
    }
    if meta.len() as usize > MAX_BURN_IMAGE_INPUT_BYTES {
        return Err("阅后即焚图片不能超过 8 MB".to_string());
    }
    if meta.len() as usize <= MAX_BURN_IMAGE_WIRE_BYTES {
        return state
            .core
            .send_burn_image_to_user(uid, src, ttl_secs, reply_to_id)
            .await
            .map_err(err_str);
    }

    let raw = tokio::fs::read(&src).await.map_err(err_str)?;
    let (compressed, ext) = tokio::task::spawn_blocking(move || compress_burn_image_if_needed(raw))
        .await
        .map_err(err_str)??;
    let burn_dir = state.core.storage().layout().burn_media_dir();
    tokio::fs::create_dir_all(&burn_dir)
        .await
        .map_err(err_str)?;
    let staging = burn_dir.join(format!("tmp_{}.{}", ulid::Ulid::new(), ext));
    tokio::fs::write(&staging, &compressed)
        .await
        .map_err(err_str)?;
    let res = state
        .core
        .send_burn_image_to_user(uid, staging.clone(), ttl_secs, reply_to_id)
        .await
        .map_err(err_str);
    let _ = tokio::fs::remove_file(&staging).await;
    res
}

#[tauri::command]
pub async fn send_burn_pasted_image(
    state: State<'_, DesktopAppState>,
    target_user_id: String,
    _file_name: String,
    bytes: Vec<u8>,
    ttl_secs: u32,
) -> Result<SendMessageReport, String> {
    let uid = parse_user_id(&target_user_id)?;
    let (prepared, ext) = tokio::task::spawn_blocking(move || compress_burn_image_if_needed(bytes))
        .await
        .map_err(err_str)??;
    let burn_dir = state.core.storage().layout().burn_media_dir();
    tokio::fs::create_dir_all(&burn_dir)
        .await
        .map_err(err_str)?;
    let staging = burn_dir.join(format!("tmp_{}.{}", ulid::Ulid::new(), ext));
    tokio::fs::write(&staging, &prepared)
        .await
        .map_err(err_str)?;
    let res = state
        .core
        .send_burn_image_to_user(uid, staging.clone(), ttl_secs, None)
        .await
        .map_err(err_str);
    let _ = tokio::fs::remove_file(&staging).await;
    res
}

#[tauri::command]
pub async fn reveal_burn_message(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    let updated = state
        .core
        .reveal_burn_message(msg_id)
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(updated)
}

#[tauri::command]
pub async fn read_burn_image(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    let core = &state.core;
    let msg = core
        .storage()
        .get_message(msg_id.clone())
        .await
        .map_err(err_str)?
        .ok_or_else(|| "未找到该阅后即焚图片".to_string())?;
    let burn = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::BurnExtra::parse)
        .ok_or_else(|| "目标消息不是阅后即焚图片".to_string())?;
    if burn.burned {
        return Err("该阅后即焚图片已销毁".to_string());
    }
    let now = now_unix_ms();
    if burn.is_expired_at(now) {
        let _ = core.burn_message_now(msg_id).await;
        return Err("该阅后即焚图片已销毁".to_string());
    }
    let self_uid_hex = id_to_hex(&core.user_id());
    if !msg.sender_uid.eq_ignore_ascii_case(&self_uid_hex) && burn.revealed_at_ms.is_none() {
        return Err("请先点击查看后再加载阅后即焚图片".to_string());
    }
    let media_file = burn
        .media_file
        .as_deref()
        .ok_or_else(|| "阅后即焚图片文件已不存在".to_string())?;
    let burn_dir = core.storage().layout().burn_media_dir();
    let path = resolve_safe_burn_media_path(&burn_dir, media_file)
        .ok_or_else(|| "无效的阅后即焚图片路径".to_string())?;
    if !path.is_file() {
        return Err("阅后即焚图片已被销毁或删除".to_string());
    }
    let bytes = tokio::fs::read(&path).await.map_err(err_str)?;
    let mime = burn
        .media_mime
        .as_deref()
        .filter(|m| m.starts_with("image/"))
        .unwrap_or("image/png");
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:{mime};base64,{encoded}"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use lm_core::BurnExtra;
    use lm_storage::{DeliveryOutboxRecord, MessageRecord};

    #[tokio::test]
    async fn retry_burn_message_enforces_ownership_state_and_avoids_duplicates() {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-test-tmp")
        };
        let test_dir = base.join(format!("retry-burn-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&test_dir).expect("create test dir");

        let mut cfg = lm_core::CoreConfig::desktop(&test_dir, "Alice", "Alice-PC");
        cfg.bind_ip = std::net::Ipv4Addr::LOCALHOST;
        cfg.quic_port = 0;
        cfg.discovery_port = 0;
        let core = LimesCore::start(cfg).await.expect("start core");

        let peer_uid = [0x42u8; 32];
        let peer_hex = id_to_hex(&peer_uid);
        let conv_id = dm_conv_id(&peer_uid);
        let self_hex = id_to_hex(&core.user_id());
        let self_did_hex = id_to_hex(&core.device_id());

        core.storage()
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.clone(),
                conv_type: ConversationType::Dm,
                title: "Bob".to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_unix_ms(),
                is_hidden: false,
            })
            .await
            .expect("upsert dm conv");

        let mk_msg = |msg_id: &str, sender_uid: &str, burn: &BurnExtra| MessageRecord {
            msg_id: msg_id.to_string(),
            conv_id: conv_id.clone(),
            sender_uid: sender_uid.to_string(),
            sender_did: self_did_hex.clone(),
            msg_type: MessageType::Text,
            content: "机密内容".to_string(),
            reply_to_id: None,
            status: MessageStatus::Failed,
            created_at: now_unix_ms(),
            sort_ts: now_unix_ms(),
            extra_json: Some(burn.to_extra_json().expect("burn json")),
        };

        // 1. Reject retrying a message sent by someone else.
        let unrevealed = BurnExtra::new_unrevealed(30);
        let other_msg = mk_msg("m_other", &peer_hex, &unrevealed);
        core.storage()
            .insert_message(other_msg.clone(), None)
            .await
            .expect("insert other");
        assert!(
            retry_burn_message(&core, other_msg, &peer_hex, peer_uid, unrevealed.clone())
                .await
                .is_err()
        );

        // 2. Reject retrying a burned message.
        let mut burned = BurnExtra::new_unrevealed(30);
        burned.burned = true;
        let burned_msg = mk_msg("m_burned", &self_hex, &burned);
        assert!(
            retry_burn_message(&core, burned_msg, &peer_hex, peer_uid, burned)
                .await
                .is_err()
        );

        // 3. Reject retrying an already revealed message.
        let now = now_unix_ms();
        let revealed = BurnExtra {
            ttl_secs: 30,
            revealed_at_ms: Some(now - 2_000),
            expires_at_ms: Some(now + 28_000),
            burned: false,
            media_file: None,
            media_mime: None,
            media_size: None,
        };
        let revealed_msg = mk_msg("m_revealed", &self_hex, &revealed);
        assert!(
            retry_burn_message(&core, revealed_msg, &peer_hex, peer_uid, revealed)
                .await
                .is_err()
        );

        // 4. Outbox-resident unrevealed message must stay single (no duplicate msg_id created).
        let queued_msg = mk_msg("m_queued", &self_hex, &unrevealed);
        core.storage()
            .insert_message(queued_msg.clone(), None)
            .await
            .expect("insert queued");
        core.storage()
            .enqueue_outbox(DeliveryOutboxRecord {
                msg_id: "m_queued".to_string(),
                target_user_id: peer_hex.clone(),
                attempts: 0,
                next_retry_at: now + 60_000,
                created_at: now,
            })
            .await
            .expect("enqueue outbox");
        let rep = retry_burn_message(&core, queued_msg, &peer_hex, peer_uid, unrevealed.clone())
            .await
            .expect("retry queued keeps outbox entry");
        assert_eq!(rep.msg_id, "m_queued");
        assert!(rep.queued_offline);
        assert!(
            core.storage()
                .get_message("m_queued".to_string())
                .await
                .expect("get queued")
                .is_some()
        );

        // 5. Image burn message NOT in outbox deletes old record & old burn_media file before rebuilding.
        let burn_dir = core.storage().layout().burn_media_dir();
        std::fs::create_dir_all(&burn_dir).expect("create burn_media");
        let old_media_name = "m_old_img.png";
        let old_media_path = burn_dir.join(old_media_name);
        let png_1x1: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&old_media_path, &png_1x1).expect("write old burn img");
        let img_burn = BurnExtra::new_unrevealed_image(
            30,
            old_media_name.to_string(),
            "image/png".to_string(),
            png_1x1.len() as u64,
        );
        let old_img_msg = MessageRecord {
            msg_id: "m_old_img".to_string(),
            conv_id: conv_id.clone(),
            sender_uid: self_hex.clone(),
            sender_did: self_did_hex.clone(),
            msg_type: MessageType::Image,
            content: String::new(),
            reply_to_id: None,
            status: MessageStatus::Failed,
            created_at: now,
            sort_ts: now,
            extra_json: Some(img_burn.to_extra_json().expect("img burn json")),
        };
        core.storage()
            .insert_message(old_img_msg.clone(), None)
            .await
            .expect("insert old img");
        let rebuilt = retry_burn_message(&core, old_img_msg, &peer_hex, peer_uid, img_burn)
            .await
            .expect("rebuild offline image burn message");
        assert_ne!(rebuilt.msg_id, "m_old_img");
        assert!(
            core.storage()
                .get_message("m_old_img".to_string())
                .await
                .expect("old removed")
                .is_none()
        );
        assert!(
            !old_media_path.exists(),
            "old burn_media file must be removed"
        );
        assert!(
            core.storage()
                .get_message(rebuilt.msg_id)
                .await
                .expect("new exists")
                .is_some()
        );

        core.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
