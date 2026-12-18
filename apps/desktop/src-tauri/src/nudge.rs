//! Lightweight always-on-top Nudge reminder popup window lifecycle.
//!
//! Even when the main WebView2 window has been destroyed to the system tray (`window.destroy()`),
//! receiving a non-silenced `CoreEvent::NudgeReceived` immediately spawns a compact top-most
//! bottom-right reminder card (`label = "nudge"`). Clicking 「立即查看」 destroys the card,
//! rebuilds/focuses `main`, and jumps straight to the target conversation.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tracing::{info, warn};

use crate::state::DesktopAppState;
use crate::tray::{apply_theme_to_window, ensure_main_window, resolve_tauri_theme};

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

/// Shows or updates the always-on-top Nudge reminder popup window in the bottom-right corner
/// of the primary monitor work area.
pub fn show_nudge_popup(app: &AppHandle, payload: ActiveNudgeDto) {
    let state = app.state::<DesktopAppState>();
    let theme_mode = state.config_snapshot().general.theme_mode;
    state.set_active_nudge(Some(payload.clone()));

    if payload.sound {
        crate::system_win::play_nudge_sound();
    }

    if let Some(existing) = app.get_webview_window(NUDGE_WINDOW_LABEL) {
        apply_theme_to_window(&existing, &theme_mode);
        let _ = existing.emit(NUDGE_UPDATED_EVENT, payload);
        let _ = existing.show();
        let _ = existing.set_focus();
        return;
    }

    let width = 368.0;
    let height = 204.0;

    let mut builder = WebviewWindowBuilder::new(
        app,
        NUDGE_WINDOW_LABEL,
        WebviewUrl::App("index.html?view=nudge".into()),
    )
    .title("Limes 紧急提醒")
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
            info!(conv_id = %payload.conv_id, "Spawned always-on-top Nudge popup window");
            let _ = win.show();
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
    if let Some(win) = app.get_webview_window(NUDGE_WINDOW_LABEL) {
        let _ = win.destroy();
    }
}

/// Dismisses the Nudge popup, rebuilds/focuses the main workbench window, and navigates directly
/// to the conversation that sent the nudge.
pub fn open_conversation_from_nudge(app: &AppHandle, conv_id: String) -> Result<(), String> {
    dismiss_nudge_popup_inner(app);
    let state = app.state::<DesktopAppState>();
    state.set_pending_navigation(Some(conv_id.clone()));

    let main_already_open = app
        .get_webview_window(crate::tray::MAIN_WINDOW_LABEL)
        .is_some();
    let main_win = ensure_main_window(app)?;
    if main_already_open {
        let _ = main_win.emit(NAVIGATE_CONV_EVENT, conv_id);
    }
    Ok(())
}
