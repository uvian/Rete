use lm_core::{CoreEvent, id_to_hex};
use lm_net::Route;
use lm_storage::{MessageRecord, MessageStatus, TransferDirection};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast;
use tracing::debug;

use crate::dto::{UiConnectionKind, UiDeviceType, UiPresence};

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
    PeerProfileUpdated {
        user_id: String,
        display_name: String,
        department: String,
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
        } => Some(UiCoreEvent::FileOfferPending {
            transfer_id,
            msg_id,
            peer_user_id: peer_user_id.map(|u| id_to_hex(&u)),
            peer_device_id: id_to_hex(&peer_device_id),
            file_name,
            rel_path,
            total_size,
            blake3_hash,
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
        CoreEvent::NudgeAcked { .. }
        | CoreEvent::DevicePaired { .. }
        | CoreEvent::DeviceRevoked { .. }
        | CoreEvent::ClipboardReceived { .. } => None,
    }
}

/// Bridges `LimesCore`'s broadcast event bus to active WebView windows (`limes://core-event`).
///
/// When the main window is destroyed to the system tray, `app.emit` safely becomes a lightweight
/// no-op while `LimesCore` keeps running uninterrupted in the background.
pub fn spawn_core_event_bridge(app: AppHandle, mut rx: broadcast::Receiver<CoreEvent>) {
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Some(dto) = map_core_event(ev) {
                        let _ = app.emit(CORE_EVENT_CHANNEL, dto);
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
