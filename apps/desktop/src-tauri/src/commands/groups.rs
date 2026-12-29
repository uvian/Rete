use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;

use lm_core::{BroadcastStatus, id_to_hex};
use tauri::{AppHandle, Emitter, State};
use tracing::info;

use super::{
    build_network_status_inner, build_peer_name_map, err_str, now_unix_ms, parse_user_id,
};
use crate::dto::{BroadcastOutcomeDto, BroadcastResultDto, GroupDto, NetworkStatusDto, UiPresence};
use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

// ---------------------------------------------------------------------------
// 5. Presence, Contacts, Groups, Broadcast & Manual IP Fallback
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn set_presence(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    presence: UiPresence,
) -> Result<(), String> {
    state
        .core
        .set_presence(presence.into())
        .await
        .map_err(err_str)?;
    crate::tray::spawn_sync_tray_unread_state(&app);
    Ok(())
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
pub async fn update_group_profile(
    state: State<'_, DesktopAppState>,
    group_id: String,
    name: Option<String>,
    description: Option<String>,
    avatar_bytes: Option<Vec<u8>>,
    clear_avatar: Option<bool>,
) -> Result<GroupDto, String> {
    let avatar_payload = if clear_avatar == Some(true) {
        Some(Vec::new())
    } else if let Some(bytes) = avatar_bytes {
        if bytes.is_empty() {
            Some(Vec::new())
        } else {
            if bytes.len() > 512 * 1024 {
                return Err("群头像图片超过 512 KB 限制，请重新裁剪".to_string());
            }
            Some(bytes)
        }
    } else {
        None
    };

    let rec = state
        .core
        .update_group_profile(group_id.clone(), name, description, avatar_payload)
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
