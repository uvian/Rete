use std::path::Path;

use lm_core::{CoreEvent, SELF_CONV_ID, id_to_hex};
use lm_net::Route;
use lm_proto::MultiDeviceFileMode;
use lm_storage::{
    ConversationType, DataDirLayout, MessageRecord, MessageStatus, MessageType, ProfileConfig,
    SHARE_CABINET_CONV_ID, TransferDirection,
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
    BurnStateUpdated {
        conv_id: String,
        msg_id: String,
        extra_json: String,
    },
    MessageBurned {
        conv_id: String,
        msg_id: String,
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
        conv_id: Option<String>,
        msg_id: Option<String>,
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

fn current_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn sanitize_burn_extra_json(extra_json: &str, now_ms: i64) -> (String, Option<lm_core::BurnExtra>) {
    let Some(mut burn) = lm_core::BurnExtra::parse(extra_json) else {
        return (extra_json.to_string(), None);
    };
    if burn.burned || burn.is_expired_at(now_ms) {
        burn.burned = true;
        burn.media_mime = None;
        burn.media_size = None;
    }
    // Never leak internal `burn_media/` filenames over IPC.
    burn.media_file = None;
    let sanitized = burn.to_extra_json().unwrap_or_else(|_| "{}".to_string());
    (sanitized, Some(burn))
}

fn map_core_event(ev: CoreEvent, local_uid_hex: &str) -> Option<UiCoreEvent> {
    map_core_event_at(ev, local_uid_hex, current_unix_ms())
}

fn map_core_event_at(ev: CoreEvent, local_uid_hex: &str, now_ms: i64) -> Option<UiCoreEvent> {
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
            mut message,
            is_auto_reply,
        } => {
            if let Some(raw_extra) = message.extra_json.as_deref() {
                let (sanitized, burn_opt) = sanitize_burn_extra_json(raw_extra, now_ms);
                if let Some(burn) = burn_opt {
                    let is_self = message.sender_uid.eq_ignore_ascii_case(local_uid_hex);
                    if burn.burned || (!is_self && burn.revealed_at_ms.is_none()) {
                        message.content.clear();
                    }
                    message.extra_json = Some(sanitized);
                }
            }
            Some(UiCoreEvent::MessageReceived {
                message,
                is_auto_reply,
            })
        }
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
        CoreEvent::BurnStateUpdated {
            conv_id,
            msg_id,
            extra_json,
        } => {
            let (extra_json, _) = sanitize_burn_extra_json(&extra_json, now_ms);
            Some(UiCoreEvent::BurnStateUpdated {
                conv_id,
                msg_id,
                extra_json,
            })
        }
        CoreEvent::MessageBurned {
            conv_id,
            msg_id,
            extra_json,
        } => Some(UiCoreEvent::MessageBurned {
            conv_id,
            msg_id,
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
            conv_id,
            msg_id,
            direction,
            file_name,
            rel_path,
            total_size,
            local_path,
            instant_matched,
        } => Some(UiCoreEvent::FileTransferCompleted {
            transfer_id,
            conv_id,
            msg_id,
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
                    let local_uid_hex = id_to_hex(&app.state::<DesktopAppState>().core.user_id());
                    if let Some(dto) = map_core_event(ev, &local_uid_hex)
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

            let (preview, is_mention_override) = format_group_message_notification_preview(
                message,
                &conv_type,
                &sender_name,
                &local_uid_hex,
            );

            if matches!(message.msg_type, MessageType::Image | MessageType::File) {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                // Guard against duplicate popup when FileTransferCompleted follows MessageReceived
                // (e.g. secondary devices auto-receiving synced media/files).
                state.mark_transfer_notified(&format!("msg:{}", message.msg_id), now_ms);
                if let Ok(transfers) = state
                    .core
                    .storage()
                    .list_file_transfers_for_message(message.msg_id.clone())
                    .await
                {
                    for ft in transfers {
                        state.mark_transfer_notified(&ft.transfer_id, now_ms);
                    }
                }
            }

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
                    is_mention_override,
                    timestamp_ms: message.effective_sort_ts(),
                    thumb_data_url: None,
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
            // Record transfer_id so the subsequent FileTransferCompleted after manual accept
            // does not emit a duplicate desktop popup.
            state.mark_transfer_notified(transfer_id, now_ms);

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
                    is_mention_override: false,
                    timestamp_ms: now_ms,
                    thumb_data_url: None,
                },
            );
        }
        CoreEvent::FileTransferCompleted {
            transfer_id,
            direction: TransferDirection::Recv,
            file_name,
            local_path,
            ..
        } => {
            // Offload DB lookup, thumbnail decoding, and popup dispatch so large images never
            // stall `spawn_core_event_bridge` forwarding `UiCoreEvent` to the main window.
            let app_clone = app.clone();
            let transfer_id = transfer_id.clone();
            let file_name = file_name.clone();
            let local_path = local_path.clone();
            tauri::async_runtime::spawn(async move {
                handle_received_file_completed_notification(
                    &app_clone,
                    transfer_id,
                    file_name,
                    local_path,
                )
                .await;
            });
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
        CoreEvent::ReadReceiptReceived { .. }
        | CoreEvent::SyncCompleted { .. }
        | CoreEvent::PresenceChanged { .. } => {
            crate::tray::spawn_sync_tray_unread_state(app);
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

const MAX_FILE_NOTIFY_AGE_MS: i64 = 60_000;

async fn handle_received_file_completed_notification(
    app: &AppHandle,
    transfer_id: String,
    file_name: String,
    local_path: std::path::PathBuf,
) {
    let state = app.state::<DesktopAppState>();
    let cfg = state.config_snapshot();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let updates_dir = DataDirLayout::new(&state.data_dir).updates_dir();

    let Some(ft) = state
        .core
        .storage()
        .get_file_transfer(transfer_id.clone())
        .await
        .ok()
        .flatten()
    else {
        return;
    };

    let local_uid_hex = id_to_hex(&state.core.user_id());
    let local_did_hex = id_to_hex(&state.core.device_id());
    if ft.peer_did == local_did_hex {
        return;
    }

    let linked_msg = state
        .core
        .storage()
        .get_message(ft.msg_id.clone())
        .await
        .ok()
        .flatten();

    if is_excluded_transfer_notification(
        &ft.msg_id,
        linked_msg.as_ref().map(|m| m.conv_id.as_str()),
        &local_path,
        &updates_dir,
    ) {
        return;
    }

    // Pulling an older historical file must not trigger a fresh "new message" desktop popup.
    if linked_msg
        .as_ref()
        .is_some_and(|m| is_stale_message_for_file_notification(now_ms, m.effective_sort_ts()))
    {
        return;
    }

    let sender_uid_hex = match linked_msg.as_ref().map(|m| m.sender_uid.clone()) {
        Some(uid) if !uid.is_empty() => uid,
        _ => state
            .core
            .storage()
            .get_device(ft.peer_did.clone())
            .await
            .ok()
            .flatten()
            .map(|d| d.user_id)
            .unwrap_or_default(),
    };

    let conv_id = if let Some(msg) = linked_msg.as_ref() {
        msg.conv_id.clone()
    } else if sender_uid_hex == local_uid_hex {
        SELF_CONV_ID.to_string()
    } else if !sender_uid_hex.is_empty() {
        format!("dm:{sender_uid_hex}")
    } else {
        return;
    };

    if is_self_non_self_chat_echo(&sender_uid_hex, &local_uid_hex, &conv_id) {
        return;
    }

    if !state.mark_transfer_notified(&transfer_id, now_ms) {
        return;
    }
    if !ft.msg_id.trim().is_empty()
        && !state.mark_transfer_notified(&format!("msg:{}", ft.msg_id), now_ms)
    {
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

    let is_image = is_image_file_name(&file_name);
    let base_preview = format_received_file_notification_preview(&file_name, is_image);
    let preview = if conv_type == "group" {
        format!("{sender_name}: {base_preview}")
    } else {
        base_preview
    };

    let lock_status = state.core.app_lock_status();
    let thumb_data_url = if is_image
        && !is_muted
        && !lock_status.locked
        && !cfg.notifications.hide_preview
        && !crate::notify::is_actively_viewing_conversation(app, &conv_id)
    {
        crate::commands::load_image_thumbnail_data_url(&state, local_path, 96)
            .await
            .ok()
    } else {
        None
    };

    dispatch_desktop_notification(
        app,
        NotificationDispatchInput {
            id: transfer_id,
            conv_id,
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
            is_mention_override: false,
            timestamp_ms: now_ms,
            thumb_data_url,
        },
    );
}

fn is_stale_message_for_file_notification(now_ms: i64, msg_created_at_ms: i64) -> bool {
    msg_created_at_ms > 0 && now_ms.saturating_sub(msg_created_at_ms) > MAX_FILE_NOTIFY_AGE_MS
}

fn is_excluded_transfer_notification(
    msg_id: &str,
    conv_id: Option<&str>,
    local_path: &Path,
    updates_dir: &Path,
) -> bool {
    let trimmed = msg_id.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("__limes_update__:")
        || trimmed.starts_with("__limes_share__:")
    {
        return true;
    }
    if conv_id == Some(SHARE_CABINET_CONV_ID) {
        return true;
    }
    local_path.starts_with(updates_dir)
}

fn is_self_non_self_chat_echo(sender_uid_hex: &str, local_uid_hex: &str, conv_id: &str) -> bool {
    sender_uid_hex == local_uid_hex && conv_id != SELF_CONV_ID
}

fn format_received_file_notification_preview(file_name: &str, is_image: bool) -> String {
    let short_name = truncate_single_line(file_name, 36);
    if is_image {
        format!("[图片] {short_name}")
    } else {
        format!("[文件] {short_name}")
    }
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

fn format_group_message_notification_preview(
    message: &MessageRecord,
    conv_type: &str,
    sender_name: &str,
    local_uid_hex: &str,
) -> (String, bool) {
    let raw_preview = format_notification_message_preview(message);
    if conv_type != "group" {
        return (raw_preview, false);
    }
    let mention_kind = lm_core::MentionsExtra::mention_kind_for(
        message.extra_json.as_deref(),
        local_uid_hex,
        &message.sender_uid,
    );
    let prefix = match mention_kind {
        Some("me") => "[有人@你] ",
        Some("all") => "[@所有人] ",
        _ => "",
    };
    (
        format!("{prefix}{sender_name}: {raw_preview}"),
        mention_kind.is_some(),
    )
}

fn format_notification_message_preview(msg: &MessageRecord) -> String {
    if msg.status == MessageStatus::Recalled {
        return "[消息已撤回]".to_string();
    }
    if let Some(burn_label) = lm_core::burn_preview_text(msg) {
        return burn_label.to_string();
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::state::RecentTransferDeduper;

    #[test]
    fn recent_transfer_deduper_suppresses_duplicates_and_expires() {
        let mut deduper = RecentTransferDeduper::default();
        assert!(deduper.mark_if_new("tf-1", 1_000));
        // Simulates FileOfferPending followed by FileTransferCompleted for the same transfer_id.
        assert!(!deduper.mark_if_new("tf-1", 5_000));
        // Empty IDs are rejected safely.
        assert!(!deduper.mark_if_new("   ", 6_000));
        // Distinct transfer notifies normally.
        assert!(deduper.mark_if_new("tf-2", 6_000));
        // After TTL (> 10 min), transfer_id may be recorded again.
        assert!(deduper.mark_if_new("tf-1", 1_000 + 10 * 60 * 1000 + 1));
    }

    #[test]
    fn recent_transfer_deduper_evicts_oldest_when_bounded() {
        let mut deduper = RecentTransferDeduper::default();
        let base_ts = 10_000;
        for idx in 0..256 {
            assert!(deduper.mark_if_new(&format!("tf-{idx}"), base_ts + idx));
        }
        // Still within capacity window: tf-0 is suppressed.
        assert!(!deduper.mark_if_new("tf-0", base_ts + 300));
        // Inserting tf-256 evicts tf-0, so tf-0 becomes accepted again.
        assert!(deduper.mark_if_new("tf-256", base_ts + 301));
        assert!(deduper.mark_if_new("tf-0", base_ts + 302));
    }

    #[test]
    fn excluded_transfer_filters_share_cabinet_updates_and_echo() {
        let updates_dir = PathBuf::from(r"D:\LimesData\updates");
        assert!(is_excluded_transfer_notification(
            "",
            Some("dm:abc"),
            Path::new(r"D:\LimesData\recv\photo.png"),
            &updates_dir
        ));
        assert!(is_excluded_transfer_notification(
            "__limes_update__:1.2.0",
            Some("dm:abc"),
            Path::new(r"D:\LimesData\recv\setup.exe"),
            &updates_dir
        ));
        assert!(is_excluded_transfer_notification(
            "__limes_share__:cab1",
            Some("dm:abc"),
            Path::new(r"D:\LimesData\recv\doc.pdf"),
            &updates_dir
        ));
        assert!(is_excluded_transfer_notification(
            "msg-1",
            Some(SHARE_CABINET_CONV_ID),
            Path::new(r"D:\LimesData\recv\doc.pdf"),
            &updates_dir
        ));
        assert!(is_excluded_transfer_notification(
            "msg-1",
            Some("dm:abc"),
            Path::new(r"D:\LimesData\updates\downloads\1.2.0\rete.exe"),
            &updates_dir
        ));
        assert!(!is_excluded_transfer_notification(
            "msg-1",
            Some("dm:abc"),
            Path::new(r"D:\LimesData\recv\image.png"),
            &updates_dir
        ));

        assert!(is_self_non_self_chat_echo("me", "me", "dm:peer"));
        assert!(is_self_non_self_chat_echo("me", "me", "grp:team"));
        assert!(!is_self_non_self_chat_echo("me", "me", SELF_CONV_ID));
        assert!(!is_self_non_self_chat_echo("peer", "me", "dm:peer"));
    }

    #[test]
    fn received_file_preview_formats_image_and_regular_file() {
        assert_eq!(
            format_received_file_notification_preview("screenshot.png", true),
            "[图片] screenshot.png"
        );
        assert_eq!(
            format_received_file_notification_preview("report.pdf", false),
            "[文件] report.pdf"
        );
    }

    #[test]
    fn stale_message_file_pull_is_suppressed_and_msg_key_dedupes() {
        let now_ms = 200_000;
        assert!(!is_stale_message_for_file_notification(
            now_ms,
            now_ms - 5_000
        ));
        assert!(!is_stale_message_for_file_notification(
            now_ms,
            now_ms - 60_000
        ));
        assert!(is_stale_message_for_file_notification(
            now_ms,
            now_ms - 60_001
        ));
        assert!(!is_stale_message_for_file_notification(now_ms, 0));

        // Simulates MessageReceived marking msg:<id>, followed by FileTransferCompleted.
        let mut deduper = RecentTransferDeduper::default();
        assert!(deduper.mark_if_new("msg:m-image-1", now_ms));
        assert!(deduper.mark_if_new("tf-image-1", now_ms + 50));
        assert!(!deduper.mark_if_new("msg:m-image-1", now_ms + 50));
    }

    #[test]
    fn group_mention_notification_preview_prefixes_and_priority() {
        let local_uid = [0x11u8; 32];
        let local_hex = id_to_hex(&local_uid);
        let sender_uid = [0x22u8; 32];
        let sender_hex = id_to_hex(&sender_uid);
        let other_uid = [0x33u8; 32];

        let make_msg = |sender: &str, extra: Option<String>| MessageRecord {
            msg_id: "m1".to_string(),
            conv_id: "grp:g1".to_string(),
            sender_uid: sender.to_string(),
            sender_did: sender.to_string(),
            msg_type: MessageType::Text,
            content: "请核对今日图纸".to_string(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: 1000,
            sort_ts: 1000,
            extra_json: extra,
        };

        // Normal group message: no override, no prefix.
        let (preview, override_mute) =
            format_group_message_notification_preview(&make_msg(&sender_hex, None), "group", "张三", &local_hex);
        assert_eq!(preview, "张三: 请核对今日图纸");
        assert!(!override_mute);

        // @所有人 only: [@所有人] prefix + mute override.
        let all_extra =
            lm_core::MentionsExtra::merge_into_extra_json(None, &[other_uid], true, &sender_uid);
        let (preview, override_mute) = format_group_message_notification_preview(
            &make_msg(&sender_hex, all_extra),
            "group",
            "张三",
            &local_hex,
        );
        assert_eq!(preview, "[@所有人] 张三: 请核对今日图纸");
        assert!(override_mute);

        // Both @me and @所有人: [有人@你] takes precedence.
        let both_extra =
            lm_core::MentionsExtra::merge_into_extra_json(None, &[local_uid], true, &sender_uid);
        let (preview, override_mute) = format_group_message_notification_preview(
            &make_msg(&sender_hex, both_extra.clone()),
            "group",
            "张三",
            &local_hex,
        );
        assert_eq!(preview, "[有人@你] 张三: 请核对今日图纸");
        assert!(override_mute);

        // Self-sent @所有人 never triggers override or prefix for the sender.
        let self_all =
            lm_core::MentionsExtra::merge_into_extra_json(None, &[], true, &local_uid);
        let (preview, override_mute) = format_group_message_notification_preview(
            &make_msg(&local_hex, self_all),
            "group",
            "我",
            &local_hex,
        );
        assert_eq!(preview, "我: 请核对今日图纸");
        assert!(!override_mute);
    }

    #[test]
    fn map_core_event_strips_burn_media_file_and_shields_plaintext() {
        let local_hex = id_to_hex(&[0x11u8; 32]);
        let peer_hex = id_to_hex(&[0x22u8; 32]);
        let now_ms = 100_000;

        let make_burn_extra = |revealed: Option<i64>, expires: Option<i64>, burned: bool| {
            lm_core::BurnExtra {
                ttl_secs: 30,
                revealed_at_ms: revealed,
                expires_at_ms: expires,
                burned,
                media_file: Some("secret_internal.png".to_string()),
                media_mime: Some("image/png".to_string()),
                media_size: Some(4096),
            }
            .to_extra_json()
            .expect("serialize burn extra")
        };

        let make_msg = |sender: &str, content: &str, extra: String| MessageRecord {
            msg_id: "m_burn".to_string(),
            conv_id: format!("dm:{peer_hex}"),
            sender_uid: sender.to_string(),
            sender_did: sender.to_string(),
            msg_type: MessageType::Image,
            content: content.to_string(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: now_ms,
            sort_ts: now_ms,
            extra_json: Some(extra),
        };

        // Incoming unrevealed: strips media_file and clears content.
        let ev = CoreEvent::MessageReceived {
            message: make_msg(&peer_hex, "secret text", make_burn_extra(None, None, false)),
            is_auto_reply: false,
        };
        let Some(UiCoreEvent::MessageReceived { message, .. }) =
            map_core_event_at(ev, &local_hex, now_ms)
        else {
            panic!("expected MessageReceived");
        };
        assert!(message.content.is_empty());
        let parsed = lm_core::BurnExtra::parse(message.extra_json.as_deref().expect("extra"))
            .expect("parse burn");
        assert!(parsed.media_file.is_none());
        assert!(!parsed.burned);

        // Self-sent unrevealed & unexpired: keeps content, still strips media_file.
        let ev = CoreEvent::MessageReceived {
            message: make_msg(&local_hex, "my note", make_burn_extra(None, None, false)),
            is_auto_reply: false,
        };
        let Some(UiCoreEvent::MessageReceived { message, .. }) =
            map_core_event_at(ev, &local_hex, now_ms)
        else {
            panic!("expected MessageReceived");
        };
        assert_eq!(message.content, "my note");
        let parsed = lm_core::BurnExtra::parse(message.extra_json.as_deref().expect("extra"))
            .expect("parse burn");
        assert!(parsed.media_file.is_none());

        // Self-sent but expired: clears content, marks burned, strips media_file/mime/size.
        let ev = CoreEvent::MessageReceived {
            message: make_msg(
                &local_hex,
                "expired note",
                make_burn_extra(Some(now_ms - 40_000), Some(now_ms - 1), false),
            ),
            is_auto_reply: false,
        };
        let Some(UiCoreEvent::MessageReceived { message, .. }) =
            map_core_event_at(ev, &local_hex, now_ms)
        else {
            panic!("expected MessageReceived");
        };
        assert!(message.content.is_empty());
        let parsed = lm_core::BurnExtra::parse(message.extra_json.as_deref().expect("extra"))
            .expect("parse burn");
        assert!(parsed.burned);
        assert!(parsed.media_file.is_none());
        assert!(parsed.media_mime.is_none());
        assert!(parsed.media_size.is_none());

        // BurnStateUpdated expired: strips media_file, marks burned, clears mime/size.
        let ev = CoreEvent::BurnStateUpdated {
            conv_id: format!("dm:{peer_hex}"),
            msg_id: "m_burn".to_string(),
            extra_json: make_burn_extra(Some(now_ms - 31_000), Some(now_ms - 10), false),
        };
        let Some(UiCoreEvent::BurnStateUpdated { extra_json, .. }) =
            map_core_event_at(ev, &local_hex, now_ms)
        else {
            panic!("expected BurnStateUpdated");
        };
        let parsed = lm_core::BurnExtra::parse(&extra_json).expect("parse burn");
        assert!(parsed.burned);
        assert!(parsed.media_file.is_none());
        assert!(parsed.media_mime.is_none());
        assert!(parsed.media_size.is_none());
    }
}
