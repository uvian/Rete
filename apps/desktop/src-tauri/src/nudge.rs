//! Lightweight always-on-top Nudge reminder popup window lifecycle.
//!
//! Even when the main WebView2 window has been destroyed to the system tray (`window.destroy()`),
//! receiving a non-silenced `CoreEvent::NudgeReceived` immediately spawns a compact top-most
//! bottom-right reminder card (`label = "nudge"`). Clicking 「立即查看」 destroys the card,
//! rebuilds/focuses `main`, and jumps straight to the target conversation.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tracing::{info, warn};

use crate::state::DesktopAppState;
use crate::tray::{
    apply_theme_to_window, apply_window_icon, ensure_main_window, resolve_tauri_theme,
};

pub const NUDGE_WINDOW_LABEL: &str = "nudge";
pub const NUDGE_UPDATED_EVENT: &str = "limes://nudge-updated";
pub const NAVIGATE_CONV_EVENT: &str = "limes://navigate-conv";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveNudgeDto {
    pub nudge_id: String,
    pub conv_id: String,
    pub sender_uid: String,
    pub sender_name: String,
    pub message: String,
    pub masked: bool,
    pub sent_at_ms: u64,
    pub shake: bool,
    pub sound: bool,
}

/// Enforces App Lock / anti-peep masking on a nudge payload as defense in depth.
pub fn mask_nudge_if_needed(payload: &mut ActiveNudgeDto, locked: bool, hide_preview: bool) {
    if locked || hide_preview {
        payload.masked = true;
        payload.message = if locked {
            "应用已锁定，点击立即查看并输入密码解锁".to_string()
        } else {
            "收到一条紧急提醒（已开启防窥屏隐藏正文）".to_string()
        };
    }
}

/// Shows or updates the always-on-top Nudge reminder popup window in the bottom-right corner
/// of the primary monitor work area.
pub fn show_nudge_popup(app: &AppHandle, mut payload: ActiveNudgeDto) {
    let state = app.state::<DesktopAppState>();
    let cfg = state.config_snapshot();
    let theme_mode = cfg.general.theme_mode;
    mask_nudge_if_needed(
        &mut payload,
        state.core.app_lock_status().locked,
        cfg.notifications.hide_preview,
    );
    state.set_active_nudge(Some(payload.clone()));

    if payload.sound {
        crate::system_win::play_nudge_sound();
    }

    if let Some(existing) = app.get_webview_window(NUDGE_WINDOW_LABEL) {
        apply_theme_to_window(&existing, &theme_mode);
        apply_window_icon(&existing);
        if let Err(err) = existing.emit(NUDGE_UPDATED_EVENT, payload) {
            warn!(%err, "failed emitting update to nudge popup");
        }
        if let Err(err) = existing.show() {
            warn!(%err, "failed showing existing nudge popup");
        }
        if let Err(err) = existing.set_focus() {
            warn!(%err, "failed focusing existing nudge popup");
        }
        return;
    }

    let width = 368.0;
    let height = 204.0;

    let mut builder = WebviewWindowBuilder::new(
        app,
        NUDGE_WINDOW_LABEL,
        WebviewUrl::App("index.html?view=nudge".into()),
    )
    .title("Rete 紧急提醒")
    .inner_size(width, height)
    .resizable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(true)
    .theme(resolve_tauri_theme(&theme_mode));

    // Position cleanly at the bottom-right corner of the primary monitor (respecting DPI scale).
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let scale = monitor.scale_factor();
        let phys_size = monitor.size();
        let phys_pos = monitor.position();
        let log_w = (phys_size.width as f64) / scale;
        let log_h = (phys_size.height as f64) / scale;
        let origin_x = (phys_pos.x as f64) / scale;
        let origin_y = (phys_pos.y as f64) / scale;
        let margin_x = 18.0;
        let margin_y = 58.0; // clear Windows taskbar cleanly
        let x = (origin_x + log_w - width - margin_x).max(origin_x + 12.0);
        let y = (origin_y + log_h - height - margin_y).max(origin_y + 12.0);
        builder = builder.position(x, y);
    }

    match builder.build() {
        Ok(win) => {
            apply_theme_to_window(&win, &theme_mode);
            apply_window_icon(&win);
            info!(conv_id = %payload.conv_id, "Spawned always-on-top Nudge popup window");
            if let Err(err) = win.show() {
                warn!(%err, "failed showing new Nudge popup window");
            }
        }
        Err(err) => {
            warn!(%err, "failed to build Nudge popup window");
        }
    }
}

/// Destroys the Nudge popup window immediately so no WebView2 RAM remains resident.
pub fn dismiss_nudge_popup_inner(app: &AppHandle) {
    let state = app.state::<DesktopAppState>();
    state.set_active_nudge(None);
    if let Some(win) = app.get_webview_window(NUDGE_WINDOW_LABEL)
        && let Err(err) = win.destroy()
    {
        warn!(%err, "failed destroying Nudge popup window");
    }
}

/// Restores/focuses the main workbench window, navigates directly to the conversation that sent
/// the nudge, briefly yields, and then destroys the Nudge popup window (avoiding WebView2 STA
/// self-destroy reentrancy deadlocks).
pub async fn open_conversation_from_nudge(app: &AppHandle, conv_id: String) -> Result<(), String> {
    let state = app.state::<DesktopAppState>();
    let expected_nudge_id = state.get_active_nudge().map(|n| n.nudge_id);
    state.set_pending_navigation(Some(conv_id.clone()));

    let main_already_open = app
        .get_webview_window(crate::tray::MAIN_WINDOW_LABEL)
        .is_some();
    let main_res = ensure_main_window(app);
    if let Ok(main_win) = &main_res
        && main_already_open
        && let Err(err) = main_win.emit(NAVIGATE_CONV_EVENT, conv_id)
    {
        warn!(%err, "failed emitting navigate-conv from nudge popup");
    }

    tokio::time::sleep(Duration::from_millis(40)).await;
    if state.get_active_nudge().map(|n| n.nudge_id) == expected_nudge_id {
        dismiss_nudge_popup_inner(app);
    }
    main_res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_nudge_hides_body_when_locked_or_anti_peep() {
        let mut nudge = ActiveNudgeDto {
            nudge_id: "n1".to_string(),
            conv_id: "dm:a".to_string(),
            sender_uid: "u1".to_string(),
            sender_name: "李四".to_string(),
            message: "快来看标底密码 123456".to_string(),
            masked: false,
            sent_at_ms: 1000,
            shake: true,
            sound: false,
        };
        mask_nudge_if_needed(&mut nudge, true, false);
        assert!(nudge.masked);
        assert!(!nudge.message.contains("123456"));
        assert!(nudge.message.contains("锁定"));

        let mut anti_peep = ActiveNudgeDto {
            message: "私人消息".to_string(),
            masked: false,
            ..nudge.clone()
        };
        mask_nudge_if_needed(&mut anti_peep, false, true);
        assert!(anti_peep.masked);
        assert!(!anti_peep.message.contains("私人消息"));
        assert!(anti_peep.message.contains("防窥屏"));
    }
}
