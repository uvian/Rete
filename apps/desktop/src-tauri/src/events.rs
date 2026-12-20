use lm_core::{CoreEvent, SELF_CONV_ID, id_to_hex};
use lm_net::Route;
use lm_proto::MultiDeviceFileMode;
use lm_storage::{
    ConversationType, DataDirLayout, MessageRecord, MessageStatus, MessageType, ProfileConfig,
    TransferDirection,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast;
use tracing::{debug, warn};

use crate::dto::{UiConnectionKind, UiDeviceType, UiPresence, is_image_file_name};
use crate::notify::{NotificationDispatchInput, dispatch_desktop_notification};
use crate::nudge::{ActiveNudgeDto, show_nudge_popup};
use crate::state::DesktopAppState;

pub const CORE_EVENT_CHANNEL: &str = "limes://core-event";

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCoreEvent {
    PeerDiscovered {
        user_id: String,
        device_id: String,
        display_name: String,
        device_name: String,
        device_type: UiDeviceType,
        presence: UiPresence,
        connection_kind: UiConnectionKind,
        address: String,
    },
    PeerUpdated {
        user_id: String,
        device_id: String,
        display_name: String,
        presence: UiPresence,
        status_text: String,
        connection_kind: UiConnectionKind,
        address: String,
    },
    PeerOffline {
        user_id: String,
        device_id: String,
        display_name: String,
    },
    ContactRemoved {
        user_id: String,
        deleted_chat_history: bool,
    },
    PeerProfileUpdated {
        user_id: String,
        display_name: String,
        department: String,
        status_text: String,
        offline_notice: String,
        profile_version: u64,
    },
    SelfProfileUpdated {
        display_name: String,
        department: String,
        avatar_hash: Option<String>,
        status_text: String,
        offline_notice: String,
        profile_version: u64,
    },
    PresenceChanged {
        presence: UiPresence,
    },
    MessageReceived {
        message: MessageRecord,
        is_auto_reply: bool,
    },
    MessageStatusUpdated {
        msg_id: String,
        conv_id: String,
        status: MessageStatus,
    },
    MessageRecalled {
        msg_id: String,
        conv_id: String,
        sender_uid: String,
    },
    MessageReactionUpdated {
        msg_id: String,
        conv_id: String,
        user_id: String,
        emoji: String,
        removed: bool,
        updated_at_ms: i64,
    },
    CardUpdated {
        msg_id: String,
        conv_id: String,
        extra_json: String,
    },
    ClipboardHistoryUpdated,
    OfflineNoticeShown {
        user_id: String,
        notice: String,
    },
    ReadReceiptReceived {
        conv_id: String,
        msg_ids: Vec<String>,
        reader_uid: String,
        read_at_ms: i64,
    },
    NudgeReceived {
        nudge_id: String,
        conv_id: String,
        sender_uid: String,
        sender_did: String,
        message: String,
        silenced: bool,
        sent_at_ms: u64,
    },
    GroupUpdated {
        group_id: String,
        conv_id: String,
    },
    GroupAnnouncementUpdated {
        group_id: String,
        msg_id: String,
        publisher_uid: String,
        announcement: String,
        announcement_at_ms: i64,
    },
    SyncCompleted {
        messages_inserted: usize,
        receipts_recorded: usize,
        recalls_applied: usize,
    },
    TypingReceived {
        conv_id: String,
        sender_uid: String,
        is_typing: bool,
    },
    FileOfferPending {
        transfer_id: String,
        msg_id: String,
        peer_user_id: Option<String>,
        peer_device_id: String,
        file_name: String,
        rel_path: String,
        total_size: u64,
        blake3_hash: String,
        should_prompt: bool,
    },
    FileOfferDismissed {
        transfer_id: String,
        claimed_by_device_id: String,
    },
    MultiDeviceFilePolicyUpdated {
        mode: MultiDeviceFileMode,
        primary_device_id: Option<String>,
        effective_primary_device_id: Option<String>,
        per_device_auto_receive: std::collections::BTreeMap<String, bool>,
        updated_at_ms: u64,
    },
    FileTransferProgress {
        transfer_id: String,
        file_id: String,
        file_name: String,
        transferred_bytes: u64,
        total_bytes: u64,
        resumed_bytes: u64,
        chunk_index: u32,
        total_chunks: u32,
    },
    FileTransferCompleted {
        transfer_id: String,
        direction: TransferDirection,
        file_name: String,
        rel_path: String,
        total_size: u64,
        local_path: String,
        instant_matched: bool,
    },
    FileTransferRejected {
        transfer_id: Option<String>,
        peer_device_id: String,
        file_name: String,
        reason: String,
        detail: String,
    },
    FileTransferFailed {
        transfer_id: Option<String>,
        peer_device_id: String,
        reason: String,
    },
    AppLockChanged {
        enabled: bool,
        locked: bool,
    },
    NetworkHealed {
        is_bridge: bool,
        nic_count: usize,
    },
    RelayToggled {
        enabled: bool,
    },
    DevicePaired {
        user_id: String,
        device_id: String,
        device_name: String,
        device_type: UiDeviceType,
    },
    DeviceRevoked {
        user_id: String,
        device_id: String,
    },
    SystemNotice {
        message: String,
        tone: String,
    },
    OpenOcrResult {
        file_name: String,
        local_path: String,
    },
    UpdateAvailable {
        version: String,
        file_name: String,
        file_size: u64,
        changelog: String,
        published_at_ms: u64,
        seeder_count: usize,
    },
    UpdateDownloadProgress {
        version: String,
        downloaded_bytes: u64,
        total_bytes: u64,
        resumed_bytes: u64,
    },
    UpdateReadyToInstall {
        version: String,
        file_name: String,
        file_size: u64,
        changelog: String,
        package_path: String,
    },
    UpdateDownloadFailed {
        version: String,
        reason: String,
    },
    UpdateStatusChanged,
    ShareCabinetsChanged,
    RemoteShareCabinetsUpdated,
}

fn route_summary(route: &Route) -> (UiConnectionKind, String) {
    match route {
        Route::Direct(addr) => (UiConnectionKind::Direct, addr.to_string()),
        Route::Relayed { bridge_addr, .. } => (UiConnectionKind::Relayed, bridge_addr.to_string()),
    }
}

fn map_core_event(ev: CoreEvent) -> Option<UiCoreEvent> {
    match ev {
        CoreEvent::PeerDiscovered {
            user_id,
            device_id,
            display_name,
            device_name,
            device_type,
            presence,
            route,
        } => {
            let (connection_kind, address) = route_summary(&route);
            Some(UiCoreEvent::PeerDiscovered {
                user_id: id_to_hex(&user_id),
                device_id: id_to_hex(&device_id),
                display_name,
                device_name,
                device_type: device_type.into(),
                presence: presence.into(),
                connection_kind,
                address,
            })
        }
        CoreEvent::PeerUpdated {
            user_id,
            device_id,
            display_name,
            presence,
            status_text,
            route,
        } => {
            let (connection_kind, address) = route_summary(&route);
            Some(UiCoreEvent::PeerUpdated {
                user_id: id_to_hex(&user_id),
                device_id: id_to_hex(&device_id),
                display_name,
                presence: presence.into(),
                status_text,
                connection_kind,
                address,
            })
        }
        CoreEvent::PeerOffline {
            user_id,
            device_id,
            display_name,
        } => Some(UiCoreEvent::PeerOffline {
            user_id: id_to_hex(&user_id),
            device_id: id_to_hex(&device_id),
            display_name,
        }),
        CoreEvent::ContactRemoved {
            user_id,
            deleted_chat_history,
        } => Some(UiCoreEvent::ContactRemoved {
            user_id: id_to_hex(&user_id),
            deleted_chat_history,
        }),
        CoreEvent::PeerProfileUpdated {
            user_id,
            display_name,
            department,
            status_text,
            offline_notice,
            profile_version,
        } => Some(UiCoreEvent::PeerProfileUpdated {
            user_id: id_to_hex(&user_id),
            display_name,
            department,
            status_text,
            offline_notice,
            profile_version,
        }),
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            profile_version,
            ..
        } => Some(UiCoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            profile_version,
        }),
        CoreEvent::PresenceChanged { presence } => Some(UiCoreEvent::PresenceChanged {
            presence: presence.into(),
        }),
        CoreEvent::MessageReceived {
            message,
            is_auto_reply,
        } => Some(UiCoreEvent::MessageReceived {
            message,
            is_auto_reply,
        }),
        CoreEvent::MessageStatusUpdated {
            msg_id,
            conv_id,
            status,
        } => Some(UiCoreEvent::MessageStatusUpdated {
            msg_id,
            conv_id,
            status,
        }),
        CoreEvent::MessageRecalled {
            msg_id,
            conv_id,
            sender_uid,
        } => Some(UiCoreEvent::MessageRecalled {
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
        } => Some(UiCoreEvent::MessageReactionUpdated {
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
        } => Some(UiCoreEvent::CardUpdated {
            msg_id,
            conv_id,
            extra_json,
        }),
        CoreEvent::OfflineNoticeShown { user_id, notice } => {
            Some(UiCoreEvent::OfflineNoticeShown {
                user_id: id_to_hex(&user_id),
                notice,
            })
        }
        CoreEvent::ReadReceiptReceived {
            conv_id,
            msg_ids,
            reader_uid,
            read_at_ms,
        } => Some(UiCoreEvent::ReadReceiptReceived {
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
        } => Some(UiCoreEvent::NudgeReceived {
            nudge_id,
            conv_id,
            sender_uid: id_to_hex(&sender_uid),
            sender_did: id_to_hex(&sender_did),
            message,
            silenced,
            sent_at_ms,
        }),
        CoreEvent::GroupUpdated { group, .. } => Some(UiCoreEvent::GroupUpdated {
            group_id: group.group_id,
            conv_id: group.conv_id,
        }),
        CoreEvent::GroupAnnouncementUpdated {
            group_id,
            msg_id,
            publisher_uid,
            announcement,
            announcement_at_ms,
        } => Some(UiCoreEvent::GroupAnnouncementUpdated {
            group_id,
            msg_id,
            publisher_uid: id_to_hex(&publisher_uid),
            announcement,
            announcement_at_ms,
        }),
        CoreEvent::SyncCompleted {
            messages_inserted,
            receipts_recorded,
            recalls_applied,
            ..
        } => Some(UiCoreEvent::SyncCompleted {
            messages_inserted,
            receipts_recorded,
            recalls_applied,
        }),
        CoreEvent::TypingReceived {
            conv_id,
            sender_uid,
            is_typing,
        } => Some(UiCoreEvent::TypingReceived {
            conv_id,
            sender_uid: id_to_hex(&sender_uid),
            is_typing,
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
        } => Some(UiCoreEvent::FileOfferPending {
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
        } => Some(UiCoreEvent::FileOfferDismissed {
            transfer_id,
            claimed_by_device_id: id_to_hex(&claimed_by_device_id),
        }),
        CoreEvent::MultiDeviceFilePolicyUpdated {
            policy,
            effective_primary_device_id,
        } => Some(UiCoreEvent::MultiDeviceFilePolicyUpdated {
            mode: policy.mode,
            primary_device_id: policy.primary_device_id,
            effective_primary_device_id: effective_primary_device_id.map(|d| id_to_hex(&d)),
            per_device_auto_receive: policy.per_device_auto_receive,
            updated_at_ms: policy.updated_at_ms,
        }),
        CoreEvent::FileTransferProgress(prog) => Some(UiCoreEvent::FileTransferProgress {
            transfer_id: prog.transfer_id,
            file_id: prog.file_id,
            file_name: prog.file_name,
            transferred_bytes: prog.transferred_bytes,
            total_bytes: prog.total_bytes,
            resumed_bytes: prog.resumed_bytes,
            chunk_index: prog.chunk_index,
            total_chunks: prog.total_chunks,
        }),
        CoreEvent::FileTransferCompleted {
            transfer_id,
            direction,
            file_name,
            rel_path,
            total_size,
            local_path,
            instant_matched,
        } => Some(UiCoreEvent::FileTransferCompleted {
            transfer_id,
            direction,
            file_name,
            rel_path,
            total_size,
            local_path: local_path.to_string_lossy().into_owned(),
            instant_matched,
        }),
        CoreEvent::FileTransferRejected {
            transfer_id,
            peer_device_id,
            file_name,
            reason,
            detail,
        } => Some(UiCoreEvent::FileTransferRejected {
            transfer_id,
            peer_device_id: id_to_hex(&peer_device_id),
            file_name,
            reason: format!("{reason:?}"),
            detail,
        }),
        CoreEvent::FileTransferFailed {
            transfer_id,
            peer_device_id,
            reason,
        } => Some(UiCoreEvent::FileTransferFailed {
            transfer_id,
            peer_device_id: id_to_hex(&peer_device_id),
            reason,
        }),
        CoreEvent::AppLockChanged { enabled, locked } => {
            Some(UiCoreEvent::AppLockChanged { enabled, locked })
        }
        CoreEvent::NetworkHealed {
            is_bridge,
            nic_count,
        } => Some(UiCoreEvent::NetworkHealed {
            is_bridge,
            nic_count,
        }),
        CoreEvent::DevicePaired {
            user_id,
            device_id,
            device_name,
            device_type,
        } => Some(UiCoreEvent::DevicePaired {
            user_id: id_to_hex(&user_id),
            device_id: id_to_hex(&device_id),
            device_name,
            device_type: device_type.into(),
        }),
        CoreEvent::DeviceRevoked { user_id, device_id } => Some(UiCoreEvent::DeviceRevoked {
            user_id: id_to_hex(&user_id),
            device_id: id_to_hex(&device_id),
        }),
        CoreEvent::UpdateAvailable {
            manifest,
            seeder_count,
        } => Some(UiCoreEvent::UpdateAvailable {
            version: manifest.version,
            file_name: manifest.file_name,
            file_size: manifest.file_size,
            changelog: manifest.changelog,
            published_at_ms: manifest.published_at_ms,
            seeder_count,
        }),
        CoreEvent::UpdateDownloadProgress {
            version,
            downloaded_bytes,
            total_bytes,
            resumed_bytes,
        } => Some(UiCoreEvent::UpdateDownloadProgress {
            version,
            downloaded_bytes,
            total_bytes,
            resumed_bytes,
        }),
        CoreEvent::UpdateReadyToInstall {
            manifest,
            package_path,
        } => Some(UiCoreEvent::UpdateReadyToInstall {
            version: manifest.version,
            file_name: manifest.file_name,
            file_size: manifest.file_size,
            changelog: manifest.changelog,
            package_path: package_path.to_string_lossy().into_owned(),
        }),
        CoreEvent::UpdateDownloadFailed { version, reason } => {
            Some(UiCoreEvent::UpdateDownloadFailed { version, reason })
        }
        CoreEvent::UpdateStatusChanged => Some(UiCoreEvent::UpdateStatusChanged),
        CoreEvent::ShareCabinetsChanged => Some(UiCoreEvent::ShareCabinetsChanged),
        CoreEvent::RemoteShareCabinetsUpdated => Some(UiCoreEvent::RemoteShareCabinetsUpdated),
        CoreEvent::NudgeAcked { .. } | CoreEvent::ClipboardReceived { .. } => None,
    }
}

/// Bridges `LimesCore`'s broadcast event bus to active WebView windows (`limes://core-event`),
/// and handles background OS-level reactions such as the always-on-top Nudge popup (which works
/// even when the main WebView2 window has been destroyed to the tray) and alert sound playback.
pub fn spawn_core_event_bridge(app: AppHandle, mut rx: broadcast::Receiver<CoreEvent>) {
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    handle_background_side_effects(&app, &ev).await;
                    if let Some(dto) = map_core_event(ev)
                        && let Err(err) = app.emit(CORE_EVENT_CHANNEL, dto)
                    {
                        warn!(%err, "failed emitting core event to frontend");
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    debug!(skipped, "desktop core event bridge lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

async fn handle_background_side_effects(app: &AppHandle, ev: &CoreEvent) {
    let state = app.state::<DesktopAppState>();
    let cfg = state.config_snapshot();

    match ev {
        CoreEvent::SelfProfileUpdated {
            display_name,
            department,
            avatar_hash,
            status_text,
            offline_notice,
            profile_version,
            updated_at_ms,
        } => {
            let mut next_cfg = cfg;
            next_cfg.profile = ProfileConfig {
                display_name: display_name.clone(),
                department: department.clone(),
                avatar_hash: avatar_hash.clone(),
                status_text: status_text.clone(),
                offline_notice: offline_notice.clone(),
                profile_version: *profile_version,
                updated_at_ms: *updated_at_ms,
            };
            state.replace_config(next_cfg.clone());
            let config_path = DataDirLayout::new(&state.data_dir).config_path();
            if let Err(err) = next_cfg.save_atomic(&config_path) {
                debug!(%err, "failed persisting synced [profile] to limes.toml");
            }
        }
        CoreEvent::AppLockChanged { locked: true, .. } => {
            // Immediately destroy any visible notification/nudge popup and clear cached DTOs
            // so plaintext previews can never linger on screen after locking.
            crate::notify::dismiss_notify_popup_inner(app);
            crate::nudge::dismiss_nudge_popup_inner(app);
        }
        CoreEvent::ShareCabinetsChanged => match state.core.storage().load_config() {
            Ok(reloaded) => state.replace_config(reloaded),
            Err(err) => warn!(%err, "failed reloading limes.toml after ShareCabinetsChanged"),
        },
        CoreEvent::NudgeReceived {
            nudge_id,
            conv_id,
            sender_uid,
            message,
            silenced,
            sent_at_ms,
            ..
        } => {
            if !cfg.notifications.allow_nudge {
                return;
            }
            if *silenced && cfg.notifications.nudge_silence_when_busy {
                // Respect busy/DND silent downgrade: no popup, no sound, no shake.
                return;
            }

            let sender_uid_hex = id_to_hex(sender_uid);
            let sender_name = state
                .core
                .storage()
                .get_peer(sender_uid_hex.clone())
                .await
                .ok()
                .flatten()
                .map(|p| {
                    if !p.remark.trim().is_empty() {
                        p.remark
                    } else if !p.display_name.trim().is_empty() {
                        p.display_name
                    } else {
                        sender_uid_hex.chars().take(10).collect()
                    }
                })
                .unwrap_or_else(|| sender_uid_hex.chars().take(10).collect());

            let lock_status = state.core.app_lock_status();
            let masked = lock_status.locked || cfg.notifications.hide_preview;
            let display_message = if masked {
                if lock_status.locked {
                    "应用已锁定，点击立即查看并输入密码解锁".to_string()
                } else {
                    "收到一条紧急提醒（已开启防窥屏隐藏正文）".to_string()
                }
            } else if message.trim().is_empty() {
                "提醒您查看当前消息".to_string()
            } else {
                message.clone()
            };

            show_nudge_popup(
                app,
                ActiveNudgeDto {
                    nudge_id: nudge_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: sender_uid_hex,
                    sender_name,
                    message: display_message,
                    masked,
                    sent_at_ms: *sent_at_ms,
                    shake: cfg.notifications.nudge_shake,
                    sound: cfg.notifications.nudge_sound && cfg.notifications.notify_sound,
                },
            );
        }
        CoreEvent::MessageReceived { message, .. } => {
            let local_uid_hex = id_to_hex(&state.core.user_id());
            if message.sender_uid == local_uid_hex {
                return;
            }

            let conv = state
                .core
                .storage()
                .get_conversation(message.conv_id.clone())
                .await
                .ok()
                .flatten();
            let is_muted = conv.as_ref().is_some_and(|c| c.is_muted);
            let conv_type = conv
                .as_ref()
                .map(|c| match c.conv_type {
                    ConversationType::SelfChat => "self_chat",
                    ConversationType::Dm => "dm",
                    ConversationType::Group => "group",
                })
                .unwrap_or_else(|| {
                    if message.conv_id.starts_with("grp:") {
                        "group"
                    } else if message.conv_id == SELF_CONV_ID {
                        "self_chat"
                    } else {
                        "dm"
                    }
                })
                .to_string();

            let (sender_name, sender_avatar) =
                resolve_peer_name_and_avatar(&state, &message.sender_uid).await;
            let title = if conv_type == "group" {
                conv.as_ref()
                    .map(|c| c.title.clone())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| sender_name.clone())
            } else {
                sender_name.clone()
            };

            let raw_preview = format_notification_message_preview(message);
            let preview = if conv_type == "group" {
                format!("{sender_name}: {raw_preview}")
            } else {
                raw_preview
            };

            dispatch_desktop_notification(
                app,
                NotificationDispatchInput {
                    id: message.msg_id.clone(),
                    conv_id: message.conv_id.clone(),
                    conv_type: conv_type.clone(),
                    title,
                    sender_name,
                    avatar_hash: if conv_type == "group" {
                        None
                    } else {
                        sender_avatar
                    },
                    preview,
                    is_file_offer: false,
                    is_muted,
                    timestamp_ms: message.created_at,
                },
            );
        }
        CoreEvent::FileOfferPending {
            transfer_id,
            msg_id,
            peer_user_id,
            peer_device_id,
            file_name,
            should_prompt,
            ..
        } => {
            if !should_prompt {
                return;
            }
            let local_uid_hex = id_to_hex(&state.core.user_id());
            let local_did_hex = id_to_hex(&state.core.device_id());
            if id_to_hex(peer_device_id) == local_did_hex {
                return;
            }
            let linked_msg = state
                .core
                .storage()
                .get_message(msg_id.clone())
                .await
                .ok()
                .flatten();

            let sender_uid_hex = linked_msg
                .as_ref()
                .map(|m| m.sender_uid.clone())
                .or_else(|| peer_user_id.map(|u| id_to_hex(&u)))
                .unwrap_or_default();

            let conv_id = linked_msg
                .as_ref()
                .map(|m| m.conv_id.clone())
                .unwrap_or_else(|| {
                    if sender_uid_hex == local_uid_hex {
                        SELF_CONV_ID.to_string()
                    } else if !sender_uid_hex.is_empty() {
                        format!("dm:{sender_uid_hex}")
                    } else {
                        SELF_CONV_ID.to_string()
                    }
                });
            if sender_uid_hex == local_uid_hex && conv_id != SELF_CONV_ID {
                return;
            }

            let conv = state
                .core
                .storage()
                .get_conversation(conv_id.clone())
                .await
                .ok()
                .flatten();
            let is_muted = conv.as_ref().is_some_and(|c| c.is_muted);
            let conv_type = if conv_id.starts_with("grp:") {
                "group".to_string()
            } else if conv_id == SELF_CONV_ID {
                "self_chat".to_string()
            } else {
                "dm".to_string()
            };

            let (sender_name, sender_avatar) = if conv_type == "self_chat" {
                ("文件传输助手".to_string(), None)
            } else if sender_uid_hex.is_empty() {
                ("同事".to_string(), None)
            } else {
                resolve_peer_name_and_avatar(&state, &sender_uid_hex).await
            };
            let title = if conv_type == "group" {
                conv.as_ref()
                    .map(|c| c.title.clone())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| sender_name.clone())
            } else {
                sender_name.clone()
            };

            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);

            dispatch_desktop_notification(
                app,
                NotificationDispatchInput {
                    id: transfer_id.clone(),
                    conv_id,
                    conv_type: conv_type.clone(),
                    title,
                    sender_name,
                    avatar_hash: if conv_type == "group" {
                        None
                    } else {
                        sender_avatar
                    },
                    preview: format!("[文件] {file_name}（待确认接收）"),
                    is_file_offer: true,
                    is_muted,
                    timestamp_ms: now_ms,
                },
            );
        }
        CoreEvent::FileOfferDismissed { transfer_id, .. } => {
            if state
                .get_active_notification()
                .is_some_and(|n| n.id == *transfer_id && n.is_file_offer)
            {
                crate::notify::dismiss_notify_popup_inner(app);
            }
        }
        CoreEvent::MultiDeviceFilePolicyUpdated { policy, .. } => {
            let mut next_cfg = state.config_snapshot();
            next_cfg.multi_device_file = policy.clone();
            state.replace_config(next_cfg);
        }
        _ => {}
    }
}

async fn resolve_peer_name_and_avatar(
    state: &DesktopAppState,
    user_id_hex: &str,
) -> (String, Option<String>) {
    if let Ok(Some(p)) = state.core.storage().get_peer(user_id_hex.to_string()).await {
        let name = if !p.remark.trim().is_empty() {
            p.remark
        } else if !p.display_name.trim().is_empty() {
            p.display_name
        } else {
            user_id_hex.chars().take(10).collect()
        };
        return (name, p.avatar_hash);
    }
    (user_id_hex.chars().take(10).collect(), None)
}

fn truncate_single_line(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn format_notification_message_preview(msg: &MessageRecord) -> String {
    if msg.status == MessageStatus::Recalled {
        return "[消息已撤回]".to_string();
    }
    if msg
        .extra_json
        .as_deref()
        .and_then(lm_core::StickerExtra::parse)
        .is_some()
    {
        return "[表情]".to_string();
    }
    if let Some(ack) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::AckNoticeExtra::parse)
    {
        let label = if ack.title.trim().is_empty() {
            truncate_single_line(&msg.content, 36)
        } else {
            truncate_single_line(&ack.title, 36)
        };
        return format!("[确认通知] {label}");
    }
    if let Some(poll) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::PollCardExtra::parse)
    {
        let prefix = if poll.mode == lm_core::PollMode::Jielong {
            "[接龙]"
        } else {
            "[投票]"
        };
        return format!("{prefix} {}", truncate_single_line(&poll.title, 36));
    }
    if let Some(raffle) = msg
        .extra_json
        .as_deref()
        .and_then(lm_core::RaffleCardExtra::parse)
    {
        let prefix = if raffle.mode == lm_core::RaffleCardMode::BlindBox {
            "[盲盒抽签]"
        } else {
            "[互动抓阄]"
        };
        return format!("{prefix} {}", truncate_single_line(&raffle.title, 36));
    }
    match msg.msg_type {
        MessageType::Text | MessageType::System => truncate_single_line(&msg.content, 44),
        MessageType::Image => "[图片]".to_string(),
        MessageType::File => {
            if is_image_file_name(&msg.content) {
                "[图片]".to_string()
            } else {
                format!("[文件] {}", truncate_single_line(&msg.content, 36))
            }
        }
        MessageType::Folder => {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&msg.content)
                && let Some(name) = val.get("folder_name").and_then(|v| v.as_str())
            {
                return format!("[文件夹] {}", truncate_single_line(name, 34));
            }
            format!("[文件夹] {}", truncate_single_line(&msg.content, 34))
        }
    }
}
