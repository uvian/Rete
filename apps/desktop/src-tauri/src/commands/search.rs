use std::collections::HashMap;

use lm_core::{LimesCore, SELF_CONV_ID, id_to_hex};
use lm_proto::PresenceStatus;
use lm_storage::{MediaKindFilter, MediaQuery, MessageSearchFilter, day_range_utc_ms};
use tauri::State;

use super::{build_peer_name_map, err_str, hydrate_messages};
use crate::dto::{
    ConversationMediaItemDto, DateJumpResultDto, GlobalSearchResultDto, MediaSenderOptionDto,
    MediaWallItemDto, MediaWallResultDto, SearchFileHitDto, SearchGroupHitDto,
    SearchMessageHitDto, SearchPeerHitDto, UiPresence, is_image_file_name,
};
use crate::state::DesktopAppState;

async fn build_conv_title_map(
    core: &LimesCore,
    peer_names: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    titles.insert(
        SELF_CONV_ID.to_string(),
        "我的设备（文件传输助手）".to_string(),
    );
    if let Ok(convs) = core.storage().list_all_conversations().await {
        for c in convs {
            let resolved = if let Some(uid_hex) = c.conv_id.strip_prefix("dm:") {
                peer_names.get(uid_hex).cloned().unwrap_or(c.title)
            } else if c.conv_id == SELF_CONV_ID {
                "我的设备（文件传输助手）".to_string()
            } else {
                c.title
            };
            titles.insert(c.conv_id, resolved);
        }
    }
    titles
}

// ---------------------------------------------------------------------------
// 1. Global Search, Conversation Media & Calendar Date Jump
// ---------------------------------------------------------------------------

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn global_search(
    state: State<'_, DesktopAppState>,
    query: String,
    conv_id: Option<String>,
    sender_uid: Option<String>,
    start_ts_ms: Option<i64>,
    end_ts_ms_exclusive: Option<i64>,
    limit: Option<usize>,
) -> Result<GlobalSearchResultDto, String> {
    let trimmed = query.trim().to_string();
    let has_time_or_sender = start_ts_ms.is_some()
        || end_ts_ms_exclusive.is_some()
        || sender_uid.as_deref().is_some_and(|s| !s.is_empty());
    if trimmed.is_empty() && !has_time_or_sender {
        return Ok(GlobalSearchResultDto {
            query: String::new(),
            peers: Vec::new(),
            groups: Vec::new(),
            messages: Vec::new(),
            files: Vec::new(),
        });
    }

    let core = &state.core;
    let max_items = limit.unwrap_or(50).clamp(1, 200);
    let peer_names = build_peer_name_map(core).await;
    let conv_titles = build_conv_title_map(core, &peer_names).await;

    let routes = core.routes();
    let mut online_presence: HashMap<String, UiPresence> = HashMap::new();
    for r in &routes {
        if r.device_id != core.device_id() && r.presence != PresenceStatus::Invisible {
            online_presence
                .entry(id_to_hex(&r.user_id))
                .or_insert_with(|| r.presence.into());
        }
    }

    // 1) Contacts (peers) - only when searching globally with a non-empty keyword
    let peers = if conv_id.is_none() && !trimmed.is_empty() {
        let matched = core
            .storage()
            .search_peers(trimmed.clone())
            .await
            .map_err(err_str)?;
        matched
            .into_iter()
            .filter(|p| !p.is_self && !p.is_blocked)
            .take(max_items)
            .map(|p| {
                let presence = online_presence.get(&p.user_id).cloned();
                SearchPeerHitDto {
                    conv_id: format!("dm:{}", p.user_id),
                    is_online: presence.is_some(),
                    presence: presence.unwrap_or(UiPresence::Online),
                    user_id: p.user_id,
                    display_name: p.display_name,
                    remark: p.remark,
                    department: p.department,
                    avatar_hash: p.avatar_hash,
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    // 2) Groups - only when searching globally with a non-empty keyword
    let groups = if conv_id.is_none() && !trimmed.is_empty() {
        core.storage()
            .search_groups(trimmed.clone(), max_items)
            .await
            .map_err(err_str)?
            .into_iter()
            .map(|(g, title)| SearchGroupHitDto {
                group_id: g.group_id,
                conv_id: g.conv_id,
                title,
                description: g.description,
                avatar_hash: g.avatar_hash,
                announcement: g.announcement,
            })
            .collect()
    } else {
        Vec::new()
    };

    // 3) Messages via CJK-aware FTS5 + optional date/sender filters
    let msg_hits = core
        .storage()
        .search_messages_filtered(MessageSearchFilter {
            query: if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.clone())
            },
            conv_id: conv_id.clone(),
            sender_uid: sender_uid.clone(),
            start_ts_ms,
            end_ts_ms_exclusive,
            limit: max_items,
            offset: 0,
        })
        .await
        .map_err(err_str)?;
    let messages = msg_hits
        .into_iter()
        .map(|h| {
            let m = h.message;
            let conv_title = conv_titles
                .get(&m.conv_id)
                .cloned()
                .unwrap_or_else(|| m.conv_id.clone());
            let sender_name = peer_names
                .get(&m.sender_uid)
                .cloned()
                .unwrap_or_else(|| m.sender_uid.chars().take(10).collect());
            let created_at = m.effective_sort_ts();
            let safe_content = lm_core::burn_preview_text(&m)
                .map(ToString::to_string)
                .unwrap_or(m.content);
            SearchMessageHitDto {
                msg_id: m.msg_id,
                conv_id: m.conv_id,
                conv_title,
                sender_uid: m.sender_uid,
                sender_name,
                msg_type: m.msg_type,
                content: safe_content,
                created_at,
            }
        })
        .collect();

    // 4) File & image transfers matching keyword / sender / date range
    let file_rows = core
        .storage()
        .query_media_transfers(MediaQuery {
            conv_id,
            media_kind: MediaKindFilter::All,
            query: if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.clone())
            },
            sender_uid,
            start_ts_ms,
            end_ts_ms_exclusive,
            limit: max_items,
            offset: 0,
        })
        .await
        .map_err(err_str)?;
    let files = file_rows
        .into_iter()
        .map(|row| {
            let ft = row.transfer;
            let conv_title = conv_titles
                .get(&row.conv_id)
                .cloned()
                .unwrap_or_else(|| row.conv_id.clone());
            let sender_name = peer_names
                .get(&row.sender_uid)
                .cloned()
                .unwrap_or_else(|| row.sender_uid.chars().take(10).collect());
            let is_image = is_image_file_name(&ft.file_name);
            SearchFileHitDto {
                transfer_id: ft.transfer_id,
                msg_id: ft.msg_id,
                conv_id: row.conv_id,
                conv_title,
                sender_uid: row.sender_uid,
                sender_name,
                direction: ft.direction,
                state: ft.state,
                file_name: ft.file_name,
                rel_path: ft.rel_path,
                total_size: ft.total_size,
                local_path: ft.local_path,
                is_image,
                created_at: row.created_at,
            }
        })
        .collect();

    Ok(GlobalSearchResultDto {
        query: trimmed,
        peers,
        groups,
        messages,
        files,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn query_media_wall(
    state: State<'_, DesktopAppState>,
    conv_id: Option<String>,
    media_kind: Option<String>,
    query: Option<String>,
    sender_uid: Option<String>,
    start_ts_ms: Option<i64>,
    end_ts_ms_exclusive: Option<i64>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<MediaWallResultDto, String> {
    let core = &state.core;
    let page_size = limit.unwrap_or(80).clamp(1, 300);
    let page_offset = offset.unwrap_or(0);
    let kind = match media_kind.as_deref() {
        Some("images") => MediaKindFilter::Images,
        Some("files") => MediaKindFilter::Files,
        _ => MediaKindFilter::All,
    };

    let peer_names = build_peer_name_map(core).await;
    let conv_titles = build_conv_title_map(core, &peer_names).await;

    let mut rows = core
        .storage()
        .query_media_transfers(MediaQuery {
            conv_id: conv_id.clone(),
            media_kind: kind,
            query,
            sender_uid,
            start_ts_ms,
            end_ts_ms_exclusive,
            limit: page_size + 1,
            offset: page_offset,
        })
        .await
        .map_err(err_str)?;

    let has_more = rows.len() > page_size;
    if has_more {
        rows.truncate(page_size);
    }

    let sender_uids = core
        .storage()
        .list_media_senders(conv_id)
        .await
        .unwrap_or_default();
    let senders = sender_uids
        .into_iter()
        .map(|uid| {
            let display_name = peer_names
                .get(&uid)
                .cloned()
                .unwrap_or_else(|| uid.chars().take(10).collect());
            MediaSenderOptionDto {
                user_id: uid,
                display_name,
            }
        })
        .collect();

    let items = rows
        .into_iter()
        .map(|row| {
            let ft = row.transfer;
            let conv_title = conv_titles
                .get(&row.conv_id)
                .cloned()
                .unwrap_or_else(|| row.conv_id.clone());
            let sender_name = peer_names
                .get(&row.sender_uid)
                .cloned()
                .unwrap_or_else(|| row.sender_uid.chars().take(10).collect());
            let is_image = is_image_file_name(&ft.file_name);
            MediaWallItemDto {
                transfer_id: ft.transfer_id,
                msg_id: ft.msg_id,
                conv_id: row.conv_id,
                conv_title,
                direction: ft.direction,
                sender_uid: row.sender_uid,
                sender_name,
                file_name: ft.file_name,
                rel_path: ft.rel_path,
                total_size: ft.total_size,
                local_path: ft.local_path,
                state: ft.state,
                is_image,
                created_at: row.created_at,
            }
        })
        .collect();

    Ok(MediaWallResultDto {
        items,
        senders,
        has_more,
    })
}

#[tauri::command]
pub async fn list_conversation_media(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    limit: Option<usize>,
) -> Result<Vec<ConversationMediaItemDto>, String> {
    let core = &state.core;
    let max_items = limit.unwrap_or(200).clamp(1, 500);
    let rows = core
        .storage()
        .list_conversation_transfers(conv_id, max_items)
        .await
        .map_err(err_str)?;
    let peer_names = build_peer_name_map(core).await;

    Ok(rows
        .into_iter()
        .map(|(ft, created_at, sender_uid)| {
            let sender_name = peer_names
                .get(&sender_uid)
                .cloned()
                .unwrap_or_else(|| sender_uid.chars().take(10).collect());
            let is_image = is_image_file_name(&ft.file_name);
            ConversationMediaItemDto {
                transfer_id: ft.transfer_id,
                msg_id: ft.msg_id,
                direction: ft.direction,
                sender_name,
                file_name: ft.file_name,
                rel_path: ft.rel_path,
                total_size: ft.total_size,
                local_path: ft.local_path,
                state: ft.state,
                is_image,
                created_at,
            }
        })
        .collect())
}

#[tauri::command]
pub async fn list_active_dates_in_month(
    state: State<'_, DesktopAppState>,
    conv_id: Option<String>,
    year: i32,
    month: u32,
) -> Result<Vec<u32>, String> {
    let tz = state.config_snapshot().general.tz_offset_minutes;
    state
        .core
        .storage()
        .list_active_dates_in_month_scope(conv_id, year, month, tz)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn jump_to_date(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    year: i32,
    month: u32,
    day: u32,
) -> Result<DateJumpResultDto, String> {
    let tz = state.config_snapshot().general.tz_offset_minutes;
    let (start_ms, end_ms) = day_range_utc_ms(year, month, day, tz).map_err(err_str)?;
    let first = state
        .core
        .storage()
        .find_first_message_in_range(conv_id.clone(), start_ms, end_ms)
        .await
        .map_err(err_str)?;

    let Some(target) = first else {
        return Ok(DateJumpResultDto {
            target_msg_id: None,
            messages: Vec::new(),
        });
    };

    let surrounding = state
        .core
        .storage()
        .list_messages_around(conv_id, target.effective_sort_ts(), 60, 140)
        .await
        .map_err(err_str)?;
    let messages = hydrate_messages(&state.core, surrounding).await;
    Ok(DateJumpResultDto {
        target_msg_id: Some(target.msg_id),
        messages,
    })
}

#[tauri::command]
pub async fn list_messages_around(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    msg_id: String,
) -> Result<DateJumpResultDto, String> {
    let Some(target) = state
        .core
        .storage()
        .get_message(msg_id.clone())
        .await
        .map_err(err_str)?
    else {
        return Err("未找到该消息，可能已被删除".to_string());
    };

    let surrounding = state
        .core
        .storage()
        .list_messages_around(conv_id, target.effective_sort_ts(), 80, 120)
        .await
        .map_err(err_str)?;
    let messages = hydrate_messages(&state.core, surrounding).await;
    Ok(DateJumpResultDto {
        target_msg_id: Some(target.msg_id),
        messages,
    })
}
