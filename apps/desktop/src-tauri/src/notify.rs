//! Privacy-tiered desktop message notification dispatcher and coordinated compact popup window.
//!
//! Supports four user-configurable styles (`limes.toml` `[notifications].notify_style`):
//! - `popup` (default): Compact bottom-right theme-synced card (`label = "notify"`), never steals
//!   keyboard focus, coalesces burst messages, respects anti-peep/AppLock masking, and calls
//!   `window.destroy()` on dismiss so zero WebView2 RAM remains resident.
//! - `taskbar_only`: Win32 `FlashWindowEx` taskbar highlight on the main window, or an on-demand
//!   pure-Win32 zero-WebView2 taskbar sentinel window when the main window is closed to tray.
//! - `tray_only`: Periodic gentle system tray icon blink until restored.
//! - `silent`: In-app unread badges only.

use std::sync::atomic::Ordering;
use std::time::Duration;

use lm_proto::PresenceStatus;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tracing::{debug, warn};

use crate::nudge::{NAVIGATE_CONV_EVENT, NUDGE_WINDOW_LABEL};
use crate::state::DesktopAppState;
use crate::tray::{
    MAIN_WINDOW_LABEL, apply_theme_to_window, apply_window_icon, ensure_main_window,
    resolve_tauri_theme, spawn_sync_tray_unread_state, start_tray_blink, stop_tray_blink,
    sync_tray_unread_state,
};

pub const NOTIFY_WINDOW_LABEL: &str = "notify";
pub const NOTIFY_UPDATED_EVENT: &str = "limes://notify-updated";
pub const SETTINGS_UPDATED_EVENT: &str = "limes://settings-updated";

const COALESCE_WINDOW_MS: i64 = 6_000;
const DEFAULT_AUTO_DISMISS_MS: u64 = 5_000;
const SAFETY_WATCHDOG_MS: u64 = 25_000;
const TRAY_PREVIEW_BLINK_MS: u64 = 3_500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopNotificationDto {
    pub id: String,
    pub conv_id: String,
    pub conv_type: String,
    pub title: String,
    pub sender_name: String,
    pub avatar_hash: Option<String>,
    pub preview: String,
    pub masked: bool,
    pub is_file_offer: bool,
    pub merged_count: usize,
    pub timestamp_ms: i64,
    pub auto_dismiss_ms: u64,
    #[serde(default)]
    pub thumb_data_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NotificationDispatchInput {
    pub id: String,
    pub conv_id: String,
    pub conv_type: String,
    pub title: String,
    pub sender_name: String,
    pub avatar_hash: Option<String>,
    pub preview: String,
    pub is_file_offer: bool,
    pub is_muted: bool,
    pub is_mention_override: bool,
    pub timestamp_ms: i64,
    pub thumb_data_url: Option<String>,
}

/// Normalizes a configured `notify_style` string to one of the four canonical modes.
pub fn normalize_notify_style(raw: &str) -> &'static str {
    match raw.trim() {
        "popup" => "popup",
        "taskbar_only" => "taskbar_only",
        "tray_only" => "tray_only",
        "silent" => "silent",
        _ => "popup",
    }
}

/// Resolves effective `(visual_style, play_sound)` taking `desktop_notify`, `notify_style`,
/// `notify_sound`, and current `PresenceStatus` (Busy / DoNotDisturb) into account.
pub fn resolve_effective_notification_policy(
    desktop_notify: bool,
    notify_style: &str,
    notify_sound: bool,
    presence: PresenceStatus,
) -> (&'static str, bool) {
    let base_style = if !desktop_notify {
        "silent"
    } else {
        normalize_notify_style(notify_style)
    };

    match presence {
        PresenceStatus::DoNotDisturb => ("silent", false),
        PresenceStatus::Busy => {
            let downgraded = match base_style {
                "popup" => "taskbar_only",
                other => other,
            };
            (downgraded, false)
        }
        PresenceStatus::Online | PresenceStatus::Away | PresenceStatus::Invisible => {
            (base_style, notify_sound)
        }
    }
}

/// Returns `true` when the main window is currently visible, focused, unlocked, and displaying
/// the exact target conversation — so we avoid redundant interruption.
pub fn is_actively_viewing_conversation(app: &AppHandle, conv_id: &str) -> bool {
    let state = app.state::<DesktopAppState>();
    if state.core.app_lock_status().locked {
        return false;
    }
    let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        return false;
    };
    let visible = main_win.is_visible().unwrap_or(false);
    let minimized = main_win.is_minimized().unwrap_or(false);
    let focused = main_win.is_focused().unwrap_or(false);
    if !visible || minimized || !focused {
        return false;
    }
    state.get_active_conv_id().as_deref() == Some(conv_id)
}

/// Enforces anti-peep / App Lock masking on a notification payload so plaintext message body
/// or file names are never sent to the popup WebView while locked or with `hide_preview` enabled.
pub fn mask_notification_if_needed(
    dto: &mut DesktopNotificationDto,
    locked: bool,
    hide_preview: bool,
) {
    if locked || hide_preview {
        dto.masked = true;
        dto.thumb_data_url = None;
        dto.preview = if dto.is_file_offer {
            "发来一个文件传输请求".to_string()
        } else {
            "发来一条新消息".to_string()
        };
    }
}

/// Evaluates whether an incoming notification should dispatch past per-conversation mute state.
///
/// Group `@me` / `@all` mentions may pierce `conv.is_muted`, while global `DoNotDisturb`
/// presence, `silent` mode, and anti-peep/AppLock masking remain strictly respected.
pub fn evaluate_notification_dispatch(
    is_muted: bool,
    is_mention_override: bool,
    desktop_notify: bool,
    notify_style: &str,
    notify_sound: bool,
    presence: PresenceStatus,
) -> Option<(&'static str, bool)> {
    if is_muted && !is_mention_override {
        return None;
    }
    Some(resolve_effective_notification_policy(
        desktop_notify,
        notify_style,
        notify_sound,
        presence,
    ))
}

/// Routes an incoming message or file offer through foreground suppression, mute checks
/// (allowing group `@me` / `@all` mentions to bypass per-conversation mute), busy/DND downgrade,
/// sound playback, and the active visual notification mode.
pub fn dispatch_desktop_notification(app: &AppHandle, input: NotificationDispatchInput) {
    if input.is_muted && !input.is_mention_override {
        return;
    }
    if is_actively_viewing_conversation(app, &input.conv_id) {
        return;
    }

    let state = app.state::<DesktopAppState>();
    let cfg = state.config_snapshot();
    let presence = state.core.presence();

    let Some((effective_style, should_play_sound)) = evaluate_notification_dispatch(
        input.is_muted,
        input.is_mention_override,
        cfg.notifications.desktop_notify,
        &cfg.notifications.notify_style,
        cfg.notifications.notify_sound,
        presence,
    ) else {
        return;
    };

    if input.is_mention_override && effective_style != "silent" {
        state.mention_alert_pending.store(true, Ordering::Release);
    }

    if should_play_sound {
        crate::system_win::play_message_sound();
    }

    let lock_status = state.core.app_lock_status();
    let mut dto = DesktopNotificationDto {
        id: input.id,
        conv_id: input.conv_id,
        conv_type: input.conv_type,
        title: input.title,
        sender_name: input.sender_name,
        avatar_hash: input.avatar_hash,
        preview: input.preview,
        masked: false,
        is_file_offer: input.is_file_offer,
        merged_count: 1,
        timestamp_ms: input.timestamp_ms,
        auto_dismiss_ms: DEFAULT_AUTO_DISMISS_MS,
        thumb_data_url: input.thumb_data_url,
    };
    mask_notification_if_needed(&mut dto, lock_status.locked, cfg.notifications.hide_preview);

    execute_notification_style(app, effective_style, dto);
}

/// Pure visual-action plan derived from the effective notification style and main window state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationVisualPlan {
    pub show_popup: bool,
    pub flash_taskbar: bool,
    pub use_taskbar_sentinel: bool,
    pub sync_tray: bool,
}

/// Resolves the concrete visual side effects for a notification style without touching Tauri
/// or Win32 APIs, enabling deterministic matrix regression testing.
pub fn resolve_notification_visual_plan(style: &str, main_exists: bool) -> NotificationVisualPlan {
    match normalize_notify_style(style) {
        "popup" => NotificationVisualPlan {
            show_popup: true,
            flash_taskbar: main_exists,
            use_taskbar_sentinel: !main_exists,
            sync_tray: true,
        },
        "taskbar_only" => NotificationVisualPlan {
            show_popup: false,
            flash_taskbar: main_exists,
            use_taskbar_sentinel: !main_exists,
            sync_tray: true,
        },
        "tray_only" | "silent" => NotificationVisualPlan {
            show_popup: false,
            flash_taskbar: false,
            use_taskbar_sentinel: false,
            sync_tray: true,
        },
        _ => NotificationVisualPlan {
            show_popup: false,
            flash_taskbar: false,
            use_taskbar_sentinel: false,
            sync_tray: true,
        },
    }
}

/// Executes a specific visual notification style (`popup` / `taskbar_only` / `tray_only` / `silent`).
pub fn execute_notification_style(app: &AppHandle, style: &str, payload: DesktopNotificationDto) {
    let main_win = app.get_webview_window(MAIN_WINDOW_LABEL);
    let plan = resolve_notification_visual_plan(style, main_win.is_some());
    let conv_id = payload.conv_id.clone();
    if plan.show_popup {
        show_desktop_notification_popup(app, payload);
    }
    if plan.flash_taskbar
        && let Some(ref win) = main_win
    {
        crate::system_win::flash_window_taskbar(win, true);
    }
    if plan.use_taskbar_sentinel {
        crate::taskbar_sentinel::trigger_taskbar_sentinel(app, Some(conv_id));
    }
    if plan.sync_tray {
        spawn_sync_tray_unread_state(app);
    }
}

fn preview_tray_blink_temporarily(app: &AppHandle) {
    start_tray_blink(app);
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(TRAY_PREVIEW_BLINK_MS)).await;
        sync_tray_unread_state(app_clone).await;
    });
}

/// Runs a non-sticky preview of the selected notification style from Settings so clicking
/// "测试提醒" in the foreground visibly flashes the taskbar or blinks the tray icon.
pub fn execute_notification_preview(app: &AppHandle, style: &str, payload: DesktopNotificationDto) {
    match normalize_notify_style(style) {
        "popup" => {
            show_desktop_notification_popup(app, payload);
            if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                crate::system_win::flash_window_taskbar_preview(&main_win);
            }
        }
        "taskbar_only" => {
            if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                crate::system_win::flash_window_taskbar_preview(&main_win);
            } else {
                preview_tray_blink_temporarily(app);
            }
        }
        "tray_only" => {
            preview_tray_blink_temporarily(app);
        }
        "silent" => {}
        _ => {}
    }
}

/// Spawns or coalesces the compact bottom-right notification popup (`label = "notify"`).
///
/// The window never steals keyboard focus (`focused(false)`), syncs theme immediately, and
/// destroys its WebView2 completely on dismiss.
pub fn show_desktop_notification_popup(app: &AppHandle, mut payload: DesktopNotificationDto) {
    let state = app.state::<DesktopAppState>();
    let cfg = state.config_snapshot();
    let theme_mode = cfg.general.theme_mode;
    // Defense-in-depth: guarantee masking even if called from a preview or future code path.
    mask_notification_if_needed(
        &mut payload,
        state.core.app_lock_status().locked,
        cfg.notifications.hide_preview,
    );
    let existing_window = app.get_webview_window(NOTIFY_WINDOW_LABEL);
    let is_new_window = existing_window.is_none();

    // Coalesce rapid-fire messages into one calm card instead of stacking popups.
    if existing_window.is_some()
        && let Some(prev) = state.get_active_notification()
        && prev.masked == payload.masked
        && payload.timestamp_ms.saturating_sub(prev.timestamp_ms) <= COALESCE_WINDOW_MS
    {
        payload.merged_count = prev.merged_count.saturating_add(1);
    }

    state.set_active_notification(Some(payload.clone()));
    // Preserve hover state when coalescing into an open popup so hovering past 25s is never
    // killed by the orphan safety watchdog.
    if is_new_window {
        state.notify_hovered.store(false, Ordering::Release);
    }
    let generation = state
        .notify_generation
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);

    if let Some(existing) = existing_window {
        apply_theme_to_window(&existing, &theme_mode);
        apply_window_icon(&existing);
        if let Err(err) = existing.emit(NOTIFY_UPDATED_EVENT, payload) {
            warn!(%err, "failed emitting update to notify popup");
        }
    } else {
        let width = 340.0;
        let height = 92.0;

        let mut builder = WebviewWindowBuilder::new(
            app,
            NOTIFY_WINDOW_LABEL,
            WebviewUrl::App("index.html?view=notify".into()),
        )
        .title("Rete 新消息")
        .inner_size(width, height)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .theme(resolve_tauri_theme(&theme_mode));

        if let Ok(Some(monitor)) = app.primary_monitor() {
            let scale = monitor.scale_factor();
            let phys_size = monitor.size();
            let phys_pos = monitor.position();
            let log_w = (phys_size.width as f64) / scale;
            let log_h = (phys_size.height as f64) / scale;
            let origin_x = (phys_pos.x as f64) / scale;
            let origin_y = (phys_pos.y as f64) / scale;
            let margin_x = 18.0;
            // Clear taskbar; if urgent nudge card is open, stack cleanly above it.
            let nudge_offset = if app.get_webview_window(NUDGE_WINDOW_LABEL).is_some() {
                216.0
            } else {
                0.0
            };
            let margin_y = 58.0 + nudge_offset;
            let x = (origin_x + log_w - width - margin_x).max(origin_x + 12.0);
            let y = (origin_y + log_h - height - margin_y).max(origin_y + 12.0);
            builder = builder.position(x, y);
        }

        match builder.build() {
            Ok(win) => {
                apply_theme_to_window(&win, &theme_mode);
                apply_window_icon(&win);
                debug!(conv_id = %payload.conv_id, "Spawned hidden desktop notification popup awaiting first render");
            }
            Err(err) => {
                warn!(%err, "failed to build desktop notification popup window");
            }
        }
    }

    // Orphan safety watchdog: guarantees the WebView2 is torn down even if the frontend
    // timer fails to fire, while respecting user hover.
    let app_clone = app.clone();
    let gen_ref = std::sync::Arc::clone(&state.notify_generation);
    let hover_ref = std::sync::Arc::clone(&state.notify_hovered);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(SAFETY_WATCHDOG_MS)).await;
        if gen_ref.load(Ordering::Acquire) == generation && !hover_ref.load(Ordering::Acquire) {
            dismiss_notify_popup_inner(&app_clone);
        }
    });
}

/// Reveals the hidden notification popup window once the frontend has rendered a valid item.
pub fn show_notify_popup_if_ready_inner(app: &AppHandle) -> bool {
    let state = app.state::<DesktopAppState>();
    if state.get_active_notification().is_none() {
        return false;
    }
    if let Some(win) = app.get_webview_window(NOTIFY_WINDOW_LABEL) {
        if let Err(err) = win.show() {
            warn!(%err, "failed showing ready desktop notification popup");
            return false;
        }
        return true;
    }
    false
}

/// Returns `true` when dismissing with `expected_id` should tear down the current popup.
/// `expected_id == None` forces dismissal (e.g., empty-state watchdog).
pub fn should_dismiss_notify_popup(current_id: Option<&str>, expected_id: Option<&str>) -> bool {
    match expected_id {
        None => true,
        Some(expected) => current_id == Some(expected),
    }
}

/// Destroys the notification popup window completely so zero WebView2 RAM remains resident.
pub fn dismiss_notify_popup_inner(app: &AppHandle) {
    let state = app.state::<DesktopAppState>();
    // Invalidate any pending watchdog task from the previous popup generation.
    state.notify_generation.fetch_add(1, Ordering::AcqRel);
    state.set_active_notification(None);
    state.notify_hovered.store(false, Ordering::Release);
    if let Some(win) = app.get_webview_window(NOTIFY_WINDOW_LABEL)
        && let Err(err) = win.destroy()
    {
        warn!(%err, "failed destroying desktop notification popup window");
    }
}

/// Atomically verifies `expected_id` against the active notification before destroying the popup,
/// preventing a delayed fade-out dismiss from closing a newer coalesced/incoming message.
pub fn dismiss_notify_popup_if_matches(app: &AppHandle, expected_id: Option<&str>) -> bool {
    let state = app.state::<DesktopAppState>();
    let should_destroy = match state.active_notification.lock() {
        Ok(mut guard) => {
            let current_id = guard.as_ref().map(|n| n.id.as_str());
            if should_dismiss_notify_popup(current_id, expected_id) {
                *guard = None;
                true
            } else {
                debug!(
                    ?expected_id,
                    ?current_id,
                    "Skipping stale dismiss_notify_popup for superseded notification"
                );
                false
            }
        }
        Err(_) => false,
    };
    if !should_destroy {
        return false;
    }
    state.notify_generation.fetch_add(1, Ordering::AcqRel);
    state.notify_hovered.store(false, Ordering::Release);
    if let Some(win) = app.get_webview_window(NOTIFY_WINDOW_LABEL)
        && let Err(err) = win.destroy()
    {
        warn!(%err, "failed destroying desktop notification popup window");
    }
    true
}

/// Restores/focuses `main`, jumps straight to `conv_id`, briefly yields, and then destroys the
/// notification popup window (avoiding WebView2 STA self-destroy reentrancy deadlocks).
pub async fn open_conversation_from_notify(app: &AppHandle, conv_id: String) -> Result<(), String> {
    let state = app.state::<DesktopAppState>();
    let expected_gen = state.notify_generation.load(Ordering::Acquire);
    state.set_pending_navigation(Some(conv_id.clone()));
    stop_tray_blink(app);

    let main_already_open = app.get_webview_window(MAIN_WINDOW_LABEL).is_some();
    let main_res = ensure_main_window(app);
    if let Ok(main_win) = &main_res
        && main_already_open
        && let Err(err) = main_win.emit(NAVIGATE_CONV_EVENT, conv_id)
    {
        warn!(%err, "failed emitting navigate-conv from notify popup");
    }

    tokio::time::sleep(Duration::from_millis(40)).await;
    if state.notify_generation.load(Ordering::Acquire) == expected_gen {
        dismiss_notify_popup_inner(app);
    }
    main_res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_respects_busy_and_dnd_downgrade() {
        assert_eq!(
            resolve_effective_notification_policy(true, "popup", true, PresenceStatus::Online),
            ("popup", true)
        );
        assert_eq!(
            resolve_effective_notification_policy(true, "popup", true, PresenceStatus::Busy),
            ("taskbar_only", false)
        );
        assert_eq!(
            resolve_effective_notification_policy(true, "tray_only", true, PresenceStatus::Busy),
            ("tray_only", false)
        );
        assert_eq!(
            resolve_effective_notification_policy(
                true,
                "popup",
                true,
                PresenceStatus::DoNotDisturb
            ),
            ("silent", false)
        );
        assert_eq!(
            resolve_effective_notification_policy(false, "popup", true, PresenceStatus::Online),
            ("silent", true)
        );
    }

    #[test]
    fn unknown_notify_style_normalizes_to_popup() {
        assert_eq!(normalize_notify_style("unknown"), "popup");
        assert_eq!(normalize_notify_style("taskbar_only"), "taskbar_only");
        assert_eq!(normalize_notify_style("tray_only"), "tray_only");
        assert_eq!(normalize_notify_style("silent"), "silent");
    }

    #[test]
    fn dismiss_notify_popup_respects_expected_id_guard() {
        // Unconditional dismiss (empty-state watchdog / lock screen / legacy caller)
        assert!(should_dismiss_notify_popup(Some("n1"), None));
        assert!(should_dismiss_notify_popup(None, None));
        // Matching expected_id dismisses normally
        assert!(should_dismiss_notify_popup(Some("n1"), Some("n1")));
        // Superseded notification must NOT be dismissed by stale fade-out timer
        assert!(!should_dismiss_notify_popup(Some("n2"), Some("n1")));
        // Already-cleared notification skips redundant destroy
        assert!(!should_dismiss_notify_popup(None, Some("n1")));
    }

    #[test]
    fn mask_notification_hides_body_file_name_and_thumbnail_when_locked_or_anti_peep() {
        let mut msg = DesktopNotificationDto {
            id: "m1".to_string(),
            conv_id: "dm:a".to_string(),
            conv_type: "dm".to_string(),
            title: "张三".to_string(),
            sender_name: "张三".to_string(),
            avatar_hash: None,
            preview: "机密报价 380 万".to_string(),
            masked: false,
            is_file_offer: false,
            merged_count: 1,
            timestamp_ms: 1000,
            auto_dismiss_ms: 5000,
            thumb_data_url: Some("data:image/jpeg;base64,AAAA".to_string()),
        };
        mask_notification_if_needed(&mut msg, false, false);
        assert!(!msg.masked);
        assert_eq!(
            msg.thumb_data_url.as_deref(),
            Some("data:image/jpeg;base64,AAAA")
        );

        mask_notification_if_needed(&mut msg, true, false);
        assert!(msg.masked);
        assert!(!msg.preview.contains("380"));
        assert_eq!(msg.preview, "发来一条新消息");
        assert!(msg.thumb_data_url.is_none());

        let mut img_anti_peep = DesktopNotificationDto {
            preview: "[图片] 机密图纸.png".to_string(),
            masked: false,
            thumb_data_url: Some("data:image/png;base64,BBBB".to_string()),
            ..msg.clone()
        };
        mask_notification_if_needed(&mut img_anti_peep, false, true);
        assert!(img_anti_peep.masked);
        assert!(!img_anti_peep.preview.contains("机密图纸"));
        assert_eq!(img_anti_peep.preview, "发来一条新消息");
        assert!(img_anti_peep.thumb_data_url.is_none());

        let mut file_offer = DesktopNotificationDto {
            preview: "[文件] 标书底价.pdf（待确认接收）".to_string(),
            masked: false,
            is_file_offer: true,
            thumb_data_url: Some("data:image/jpeg;base64,CCCC".to_string()),
            ..msg.clone()
        };
        mask_notification_if_needed(&mut file_offer, false, true);
        assert!(file_offer.masked);
        assert!(!file_offer.preview.contains("标书底价"));
        assert_eq!(file_offer.preview, "发来一个文件传输请求");
        assert!(file_offer.thumb_data_url.is_none());
    }

    #[test]
    fn muted_group_mention_bypasses_mute_but_respects_dnd_and_masking() {
        // Normal message in muted group stays completely suppressed.
        assert_eq!(
            evaluate_notification_dispatch(
                true,
                false,
                true,
                "popup",
                true,
                PresenceStatus::Online
            ),
            None
        );

        // @me / @all in muted group bypasses conversation mute when Online.
        assert_eq!(
            evaluate_notification_dispatch(true, true, true, "popup", true, PresenceStatus::Online),
            Some(("popup", true))
        );

        // Even with @me / @all, global DoNotDisturb presence keeps notification silent.
        assert_eq!(
            evaluate_notification_dispatch(
                true,
                true,
                true,
                "popup",
                true,
                PresenceStatus::DoNotDisturb
            ),
            Some(("silent", false))
        );

        // Anti-peep masking still hides mention prefix & content when locked or hide_preview is on.
        let mut mention_dto = DesktopNotificationDto {
            id: "m-mention".to_string(),
            conv_id: "grp:team".to_string(),
            conv_type: "group".to_string(),
            title: "项目群".to_string(),
            sender_name: "李四".to_string(),
            avatar_hash: None,
            preview: "[有人@你] 李四: @我 报价已更新".to_string(),
            masked: false,
            is_file_offer: false,
            merged_count: 1,
            timestamp_ms: 2000,
            auto_dismiss_ms: 5000,
            thumb_data_url: None,
        };
        mask_notification_if_needed(&mut mention_dto, false, true);
        assert!(mention_dto.masked);
        assert_eq!(mention_dto.preview, "发来一条新消息");
    }

    #[test]
    fn taskbar_only_and_all_modes_visual_plan_matrix() {
        use crate::tray::resolve_tray_sync_plan;

        // taskbar_only + main window exists (background/minimized) -> taskbar flash only, no sentinel or tray blink.
        assert_eq!(
            resolve_notification_visual_plan("taskbar_only", true),
            NotificationVisualPlan {
                show_popup: false,
                flash_taskbar: true,
                use_taskbar_sentinel: false,
                sync_tray: true,
            }
        );

        // taskbar_only + main window destroyed to tray -> pure-Win32 sentinel, no tray blink.
        assert_eq!(
            resolve_notification_visual_plan("taskbar_only", false),
            NotificationVisualPlan {
                show_popup: false,
                flash_taskbar: false,
                use_taskbar_sentinel: true,
                sync_tray: true,
            }
        );
        assert!(!resolve_tray_sync_plan(2, "taskbar_only", true, false, false).start_blink);
        assert!(!resolve_tray_sync_plan(2, "taskbar_only", false, false, false).start_blink);

        // taskbar_only + muted group @me override followed immediately by sync_tray_unread_state
        // (unmuted_unread == 0, mention_alert_pending == true): never clears flash and never dismisses sentinel.
        let (effective, play_sound) = evaluate_notification_dispatch(
            true,
            true,
            true,
            "taskbar_only",
            true,
            PresenceStatus::Online,
        )
        .expect("muted group @me override must pierce mute");
        assert_eq!(effective, "taskbar_only");
        assert!(play_sound);
        let visual_main = resolve_notification_visual_plan(effective, true);
        assert!(visual_main.flash_taskbar);
        assert!(!visual_main.show_popup);
        assert!(!visual_main.use_taskbar_sentinel);
        let tray_sync_main = resolve_tray_sync_plan(0, effective, true, false, true);
        assert!(tray_sync_main.active_unread);
        assert!(!tray_sync_main.start_blink);
        assert!(!tray_sync_main.clear_taskbar_flash);
        assert!(!tray_sync_main.dismiss_taskbar_sentinel);

        let visual_tray = resolve_notification_visual_plan(effective, false);
        assert!(!visual_tray.flash_taskbar);
        assert!(visual_tray.use_taskbar_sentinel);
        let tray_sync_tray = resolve_tray_sync_plan(0, effective, false, false, true);
        assert!(tray_sync_tray.active_unread);
        assert!(!tray_sync_tray.start_blink);
        assert!(!tray_sync_tray.clear_taskbar_flash);
        assert!(!tray_sync_tray.dismiss_taskbar_sentinel);

        // taskbar_only + read on another device (no unmuted unread and no pending @mention): sentinel dismissed.
        let tray_sync_cleared = resolve_tray_sync_plan(0, "taskbar_only", false, false, false);
        assert!(!tray_sync_cleared.active_unread);
        assert!(tray_sync_cleared.dismiss_taskbar_sentinel);

        // popup mode keeps popup + taskbar flash (when main exists) or sentinel (when closed to tray).
        assert_eq!(
            resolve_notification_visual_plan("popup", true),
            NotificationVisualPlan {
                show_popup: true,
                flash_taskbar: true,
                use_taskbar_sentinel: false,
                sync_tray: true,
            }
        );
        assert_eq!(
            resolve_notification_visual_plan("popup", false),
            NotificationVisualPlan {
                show_popup: true,
                flash_taskbar: false,
                use_taskbar_sentinel: true,
                sync_tray: true,
            }
        );

        // tray_only never pops up, flashes taskbar, or launches sentinel; muted @me blinks tray.
        for main_exists in [true, false] {
            assert_eq!(
                resolve_notification_visual_plan("tray_only", main_exists),
                NotificationVisualPlan {
                    show_popup: false,
                    flash_taskbar: false,
                    use_taskbar_sentinel: false,
                    sync_tray: true,
                }
            );
        }
        let tray_only_sync = resolve_tray_sync_plan(2, "tray_only", true, false, false);
        assert!(tray_only_sync.start_blink);
        assert!(!tray_only_sync.clear_taskbar_flash);
        let tray_only_mention_sync = resolve_tray_sync_plan(0, "tray_only", false, false, true);
        assert!(tray_only_mention_sync.start_blink);
        assert!(tray_only_mention_sync.active_unread);
        assert!(tray_only_mention_sync.dismiss_taskbar_sentinel);

        // silent never pops up, flashes taskbar, launches sentinel, or blinks tray.
        for main_exists in [true, false] {
            assert_eq!(
                resolve_notification_visual_plan("silent", main_exists),
                NotificationVisualPlan {
                    show_popup: false,
                    flash_taskbar: false,
                    use_taskbar_sentinel: false,
                    sync_tray: true,
                }
            );
        }
        let silent_sync = resolve_tray_sync_plan(5, "silent", false, false, true);
        assert!(!silent_sync.start_blink);
        assert!(!silent_sync.active_unread);
        assert!(!silent_sync.clear_taskbar_flash);
        assert!(silent_sync.dismiss_taskbar_sentinel);

        // Busy downgrades popup -> taskbar_only (muted sound); DoNotDisturb forces silent (muted).
        let (busy_style, busy_sound) =
            resolve_effective_notification_policy(true, "popup", true, PresenceStatus::Busy);
        assert_eq!((busy_style, busy_sound), ("taskbar_only", false));
        assert_eq!(
            resolve_notification_visual_plan(busy_style, true),
            NotificationVisualPlan {
                show_popup: false,
                flash_taskbar: true,
                use_taskbar_sentinel: false,
                sync_tray: true,
            }
        );
        assert_eq!(
            resolve_notification_visual_plan(busy_style, false),
            NotificationVisualPlan {
                show_popup: false,
                flash_taskbar: false,
                use_taskbar_sentinel: true,
                sync_tray: true,
            }
        );

        let (dnd_style, dnd_sound) = resolve_effective_notification_policy(
            true,
            "popup",
            true,
            PresenceStatus::DoNotDisturb,
        );
        assert_eq!((dnd_style, dnd_sound), ("silent", false));
        assert_eq!(
            resolve_notification_visual_plan(dnd_style, true),
            NotificationVisualPlan {
                show_popup: false,
                flash_taskbar: false,
                use_taskbar_sentinel: false,
                sync_tray: true,
            }
        );
        assert_eq!(
            resolve_notification_visual_plan(dnd_style, false),
            NotificationVisualPlan {
                show_popup: false,
                flash_taskbar: false,
                use_taskbar_sentinel: false,
                sync_tray: true,
            }
        );
    }
}
