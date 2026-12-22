use std::sync::atomic::Ordering;

use lm_core::{SELF_CONV_ID, id_to_hex};
use tauri::{AppHandle, State};
use tracing::warn;

use crate::notify::{
    DesktopNotificationDto, dismiss_notify_popup_if_matches, execute_notification_style,
    normalize_notify_style, open_conversation_from_notify, show_notify_popup_if_ready_inner,
};
use crate::nudge::{
    ActiveNudgeDto, dismiss_nudge_popup_inner, open_conversation_from_nudge, show_nudge_popup,
};
use crate::state::DesktopAppState;

// ---------------------------------------------------------------------------
// 2. Nudge Popup Actions & Pending Navigation
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_active_nudge(state: State<'_, DesktopAppState>) -> Option<ActiveNudgeDto> {
    state.get_active_nudge()
}

#[tauri::command]
pub async fn nudge_open_conversation(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<(), String> {
    state.set_pending_navigation(Some(conv_id.clone()));
    tauri::async_runtime::spawn(async move {
        if let Err(err) = open_conversation_from_nudge(&app, conv_id).await {
            warn!(%err, "failed opening conversation from nudge popup");
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn dismiss_nudge_popup(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(async move {
        dismiss_nudge_popup_inner(&app);
    });
    Ok(())
}

#[tauri::command]
pub fn take_pending_navigation(state: State<'_, DesktopAppState>) -> Option<String> {
    state.take_pending_navigation()
}

#[tauri::command]
pub fn set_active_conversation(state: State<'_, DesktopAppState>, conv_id: Option<String>) {
    state.set_active_conv_id(conv_id);
}

#[tauri::command]
pub fn get_active_notification(
    state: State<'_, DesktopAppState>,
) -> Option<DesktopNotificationDto> {
    state.get_active_notification()
}

#[tauri::command]
pub async fn notify_open_conversation(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    conv_id: String,
) -> Result<(), String> {
    state.set_pending_navigation(Some(conv_id.clone()));
    tauri::async_runtime::spawn(async move {
        if let Err(err) = open_conversation_from_notify(&app, conv_id).await {
            warn!(%err, "failed opening conversation from notify popup");
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn dismiss_notify_popup(
    app: AppHandle,
    expected_id: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn(async move {
        dismiss_notify_popup_if_matches(&app, expected_id.as_deref());
    });
    Ok(())
}

#[tauri::command]
pub async fn show_notify_popup_if_ready(app: AppHandle) -> Result<bool, String> {
    Ok(show_notify_popup_if_ready_inner(&app))
}

#[tauri::command]
pub fn set_notify_hover(state: State<'_, DesktopAppState>, hovered: bool) {
    state.notify_hovered.store(hovered, Ordering::Release);
}

#[tauri::command]
pub async fn preview_desktop_notification(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    style_override: Option<String>,
) -> Result<(), String> {
    let cfg = state.config_snapshot();
    let style = style_override
        .as_deref()
        .map(normalize_notify_style)
        .unwrap_or_else(|| {
            if !cfg.notifications.desktop_notify {
                "silent"
            } else {
                normalize_notify_style(&cfg.notifications.notify_style)
            }
        });

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let lock = state.core.app_lock_status();
    let masked = lock.locked || cfg.notifications.hide_preview;
    let preview = if masked {
        "发来一条新消息".to_string()
    } else {
        "地下室配筋校审意见已整理好，请查收。".to_string()
    };

    if cfg.notifications.notify_sound && style != "silent" {
        crate::system_win::play_message_sound();
    }

    execute_notification_style(
        &app,
        style,
        DesktopNotificationDto {
            id: format!("preview-{now_ms}"),
            conv_id: SELF_CONV_ID.to_string(),
            conv_type: "dm".to_string(),
            title: "张建国".to_string(),
            sender_name: "张建国".to_string(),
            avatar_hash: None,
            preview,
            masked,
            is_file_offer: false,
            merged_count: 1,
            timestamp_ms: now_ms,
            auto_dismiss_ms: 5_000,
            thumb_data_url: None,
        },
    );
    Ok(())
}

#[tauri::command]
pub async fn preview_nudge_popup(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    message: Option<String>,
) -> Result<(), String> {
    let cfg = state.config_snapshot();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let lock = state.core.app_lock_status();
    let masked = lock.locked || cfg.notifications.hide_preview;
    let body = if masked {
        "已开启防窥屏隐藏正文，点击立即查看".to_string()
    } else {
        message
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "紧急提醒预览：王工，规划图审批急需签字请看下电脑。".to_string())
    };
    show_nudge_popup(
        &app,
        ActiveNudgeDto {
            nudge_id: format!("preview-{now_ms}"),
            conv_id: SELF_CONV_ID.to_string(),
            sender_uid: id_to_hex(&state.core.user_id()),
            sender_name: "Rete 提醒预览".to_string(),
            message: body,
            masked,
            sent_at_ms: now_ms,
            shake: cfg.notifications.nudge_shake,
            sound: cfg.notifications.nudge_sound && cfg.notifications.notify_sound,
        },
    );
    Ok(())
}
