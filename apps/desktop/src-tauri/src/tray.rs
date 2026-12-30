use std::sync::atomic::Ordering;

use lm_storage::ConversationRecord;
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tracing::{info, warn};

use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const TRAY_ID: &str = "limes-tray";
pub const DEFAULT_TRAY_TOOLTIP: &str = "Rete — 局域网办公即时通讯";
const TRAY_BLINK_INTERVAL_MS: u64 = 600;
const TRAY_ICON_PNG_BYTES: &[u8] = include_bytes!("../icons/tray.png");
const APP_ICON_PNG_BYTES: &[u8] = include_bytes!("../icons/icon.png");

/// Returns `true` when the given window is visible, not minimized, and currently focused.
pub fn is_window_foreground(window: &WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false)
        && !window.is_minimized().unwrap_or(false)
        && window.is_focused().unwrap_or(false)
}

/// Sums unread counts across visible, unmuted conversations only.
pub fn compute_unmuted_unread_count(convs: &[ConversationRecord]) -> i64 {
    convs
        .iter()
        .filter(|c| !c.is_hidden && !c.is_muted && c.unread_count > 0)
        .map(|c| c.unread_count)
        .sum()
}

pub fn format_tray_tooltip(unmuted_unread: i64) -> String {
    if unmuted_unread > 0 {
        format!("Rete — {unmuted_unread} 条未读消息")
    } else {
        DEFAULT_TRAY_TOOLTIP.to_string()
    }
}

/// Determines whether the tray icon should actively blink for the current unread/policy state.
///
/// Only `"popup"` and `"tray_only"` blink the tray icon (`"taskbar_only"` uses the dedicated
/// taskbar button / sentinel instead, and `"silent"` suppresses all tray alerts).
pub fn should_blink_tray(
    unmuted_unread: i64,
    effective_style: &str,
    _main_exists: bool,
    main_focused: bool,
    mention_alert_pending: bool,
) -> bool {
    let has_alert_unread = unmuted_unread > 0 || mention_alert_pending;
    if !has_alert_unread || effective_style == "silent" || main_focused {
        return false;
    }
    matches!(effective_style, "popup" | "tray_only")
}

/// Pure reconciliation plan produced by `sync_tray_unread_state`.
///
/// Explicitly separates tray icon management from taskbar flashing:
/// `clear_taskbar_flash` is ALWAYS `false` so unread syncs never extinguish a main-window
/// taskbar flash triggered by `@me` mention overrides, file alerts, or Settings previews.
/// `dismiss_taskbar_sentinel` only fires when the main window is closed to tray and either
/// no alert remains (e.g., read on another device) or the policy no longer uses the taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraySyncPlan {
    pub active_unread: bool,
    pub start_blink: bool,
    pub stop_blink: bool,
    pub show_unread_badge: bool,
    pub clear_taskbar_flash: bool,
    pub dismiss_taskbar_sentinel: bool,
}

pub fn resolve_tray_sync_plan(
    unmuted_unread: i64,
    effective_style: &str,
    main_exists: bool,
    main_focused: bool,
    mention_alert_pending: bool,
) -> TraySyncPlan {
    let has_alert_unread = unmuted_unread > 0 || mention_alert_pending;
    let active_unread = has_alert_unread && effective_style != "silent";
    let dismiss_taskbar_sentinel =
        !main_exists && (!active_unread || matches!(effective_style, "tray_only" | "silent"));
    if should_blink_tray(
        unmuted_unread,
        effective_style,
        main_exists,
        main_focused,
        mention_alert_pending,
    ) {
        TraySyncPlan {
            active_unread,
            start_blink: true,
            stop_blink: false,
            show_unread_badge: true,
            clear_taskbar_flash: false,
            dismiss_taskbar_sentinel,
        }
    } else if active_unread {
        TraySyncPlan {
            active_unread: true,
            start_blink: false,
            stop_blink: false,
            show_unread_badge: true,
            clear_taskbar_flash: false,
            dismiss_taskbar_sentinel,
        }
    } else {
        TraySyncPlan {
            active_unread: false,
            start_blink: false,
            stop_blink: true,
            show_unread_badge: false,
            clear_taskbar_flash: false,
            dismiss_taskbar_sentinel,
        }
    }
}

/// Loads the embedded 3D folded ribbon "R" application window icon so the main window,
/// rebuilt tray window, taskbar, and popups always display the latest brand icon.
pub fn load_app_window_icon() -> Option<tauri::image::Image<'static>> {
    match tauri::image::Image::from_bytes(APP_ICON_PNG_BYTES) {
        Ok(img) => Some(img.to_owned()),
        Err(err) => {
            warn!(%err, "failed decoding embedded icon.png");
            None
        }
    }
}

/// Explicitly binds the latest embedded `icons/icon.png` onto a `WebviewWindow`.
pub fn apply_window_icon(window: &WebviewWindow) {
    if let Some(icon) = load_app_window_icon()
        && let Err(err) = window.set_icon(icon)
    {
        warn!(%err, label = %window.label(), "failed to apply embedded window icon");
    }
}

/// Loads the high-contrast transparent-background ribbon "R" icon optimized for small
/// system tray rendering on both light and dark taskbars, falling back to the window icon.
fn load_tray_icon(app: &AppHandle) -> Option<tauri::image::Image<'static>> {
    match tauri::image::Image::from_bytes(TRAY_ICON_PNG_BYTES) {
        Ok(img) => Some(img.to_owned()),
        Err(err) => {
            warn!(%err, "failed decoding embedded tray.png; falling back to default window icon");
            app.default_window_icon()
                .map(|i| tauri::image::Image::new_owned(i.rgba().to_vec(), i.width(), i.height()))
        }
    }
}

/// Builds the full-opacity tray icon overlaid with a crisp coral-red unread badge dot and
/// thin white outline ring in the top-right corner for high visibility on light & dark taskbars.
fn build_tray_unread_icon(base: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let width = base.width();
    let height = base.height();
    let mut rgba = base.rgba().to_vec();

    let w = width as f32;
    let h = height as f32;
    let min_dim = w.min(h);
    let r = (min_dim * 0.24).max(2.6);
    let ring_w = (min_dim * 0.045).max(1.0);
    let ring_r = r + ring_w;
    let cx = w - ring_r - 1.0;
    let cy = ring_r + 1.0;

    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > ring_r + 1.0 {
                continue;
            }
            let idx = ((y * width + x) * 4) as usize;
            if idx + 3 >= rgba.len() {
                continue;
            }
            // Anti-aliased source-over compositing for smooth edges at 16x16 and HiDPI sizes.
            let ring_cov = (ring_r + 0.5 - dist).clamp(0.0, 1.0);
            if ring_cov > 0.0 {
                blend_rgba_over(&mut rgba[idx..idx + 4], [255, 255, 255], ring_cov * 0.96);
            }
            let dot_cov = (r + 0.5 - dist).clamp(0.0, 1.0);
            if dot_cov > 0.0 {
                blend_rgba_over(&mut rgba[idx..idx + 4], [245, 74, 69], dot_cov);
            }
        }
    }

    tauri::image::Image::new_owned(rgba, width, height)
}

fn blend_rgba_over(dst: &mut [u8], src_rgb: [u8; 3], src_a: f32) {
    let sa = src_a.clamp(0.0, 1.0);
    let da = f32::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return;
    }
    for c in 0..3 {
        let sc = f32::from(src_rgb[c]) / 255.0;
        let dc = f32::from(dst[c]) / 255.0;
        let out_c = (sc * sa + dc * da * (1.0 - sa)) / out_a;
        dst[c] = (out_c * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn apply_idle_tray_icon(app: &AppHandle, show_unread_badge: bool) {
    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Some(normal_icon) = load_tray_icon(app)
    {
        let target = if show_unread_badge {
            build_tray_unread_icon(&normal_icon)
        } else {
            normal_icon
        };
        if let Err(err) = tray.set_icon(Some(target)) {
            warn!(%err, "failed updating idle tray icon");
        }
    }
}

fn apply_tray_tooltip(app: &AppHandle, tooltip: &str) {
    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Err(err) = tray.set_tooltip(Some(tooltip))
    {
        warn!(%err, "failed updating tray tooltip");
    }
}

pub fn format_tray_shortcut_label(base: &str, shortcut: &str) -> String {
    let trimmed = shortcut.trim();
    if trimmed.is_empty() {
        base.to_string()
    } else {
        format!("{base} ({trimmed})")
    }
}

/// Starts gentle alternating tray icon blinking (`red-badged icon ↔ normal icon` at 600ms)
/// until `stop_tray_blink` or `sync_tray_unread_state` stops it.
pub fn start_tray_blink(app: &AppHandle) {
    let state = app.state::<DesktopAppState>();
    state.tray_blinking.store(true, Ordering::Release);

    if state
        .tray_blink_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let app_handle = app.clone();
    let blinking = std::sync::Arc::clone(&state.tray_blinking);
    let running = std::sync::Arc::clone(&state.tray_blink_running);
    let has_unread = std::sync::Arc::clone(&state.tray_has_unread);

    tauri::async_runtime::spawn(async move {
        let normal_icon = load_tray_icon(&app_handle);
        let Some(normal_icon) = normal_icon else {
            warn!("tray icon unavailable; skipping tray blink animation");
            running.store(false, Ordering::Release);
            return;
        };
        let unread_icon = build_tray_unread_icon(&normal_icon);

        loop {
            let mut show_unread = true;
            let mut ticker =
                tokio::time::interval(std::time::Duration::from_millis(TRAY_BLINK_INTERVAL_MS));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            while blinking.load(Ordering::Acquire) {
                ticker.tick().await;
                if !blinking.load(Ordering::Acquire) {
                    break;
                }
                if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
                    let target = if show_unread {
                        unread_icon.clone()
                    } else {
                        normal_icon.clone()
                    };
                    if let Err(err) = tray.set_icon(Some(target)) {
                        warn!(%err, "failed updating blinking tray icon");
                    }
                }
                show_unread = !show_unread;
            }

            if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
                let restore = if has_unread.load(Ordering::Acquire) {
                    unread_icon.clone()
                } else {
                    normal_icon.clone()
                };
                if let Err(err) = tray.set_icon(Some(restore)) {
                    warn!(%err, "failed restoring idle tray icon");
                }
            }

            running.store(false, Ordering::Release);
            // Re-check after clearing `running` so a concurrent `start_tray_blink` never loses wakeup.
            if blinking.load(Ordering::Acquire)
                && running
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                continue;
            }
            break;
        }
    });
}

/// Stops tray icon blinking and restores the appropriate idle icon (static unread badge if
/// unmuted unread messages remain).
///
/// Intentionally does NOT clear taskbar flashing; callers handling explicit user focus or
/// window restoration must invoke `flash_window_taskbar(..., false)` directly.
pub fn stop_tray_blink(app: &AppHandle) {
    let state = app.state::<DesktopAppState>();
    state.tray_blinking.store(false, Ordering::Release);
    let show_badge = state.tray_has_unread.load(Ordering::Acquire);
    apply_idle_tray_icon(app, show_badge);
}

/// Reconciles tray tooltip, unread icon badge, and tray blinking against the persisted SQLite
/// unread totals, notification policy, presence status, and window focus state.
///
/// Never clears taskbar flashing (`resolve_tray_sync_plan(...).clear_taskbar_flash == false`).
pub async fn sync_tray_unread_state(app: AppHandle) {
    let state = app.state::<DesktopAppState>();
    let seq = state
        .tray_sync_seq
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1);

    let all_convs = match state.core.storage().list_all_conversations().await {
        Ok(list) => list,
        Err(err) => {
            warn!(%err, "failed querying conversations while syncing tray unread state");
            return;
        }
    };

    if state.tray_sync_seq.load(Ordering::Acquire) != seq {
        return;
    }

    let unmuted_unread = compute_unmuted_unread_count(&all_convs);
    let cfg = state.config_snapshot();
    let presence = state.core.presence();
    let (effective_style, _) = crate::notify::resolve_effective_notification_policy(
        cfg.notifications.desktop_notify,
        &cfg.notifications.notify_style,
        cfg.notifications.notify_sound,
        presence,
    );

    let main_win = app.get_webview_window(MAIN_WINDOW_LABEL);
    let main_exists = main_win.is_some();
    let main_focused = main_win.as_ref().is_some_and(is_window_foreground);
    let mention_alert_pending = state.mention_alert_pending.load(Ordering::Acquire);
    let plan = resolve_tray_sync_plan(
        unmuted_unread,
        effective_style,
        main_exists,
        main_focused,
        mention_alert_pending,
    );

    if plan.dismiss_taskbar_sentinel {
        crate::taskbar_sentinel::dismiss_taskbar_sentinel();
    }

    state
        .tray_has_unread
        .store(plan.active_unread, Ordering::Release);

    let tooltip = if plan.active_unread {
        format_tray_tooltip(unmuted_unread)
    } else {
        DEFAULT_TRAY_TOOLTIP.to_string()
    };
    apply_tray_tooltip(&app, &tooltip);

    if plan.start_blink {
        start_tray_blink(&app);
    } else if plan.stop_blink {
        stop_tray_blink(&app);
    } else {
        state.tray_blinking.store(false, Ordering::Release);
        apply_idle_tray_icon(&app, plan.show_unread_badge);
    }
}

/// Non-blocking fire-and-forget wrapper around `sync_tray_unread_state`.
pub fn spawn_sync_tray_unread_state(app: &AppHandle) {
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        sync_tray_unread_state(app_clone).await;
    });
}

/// Maps Limes `theme_mode` (`"light" | "dark" | "system"`) to Tauri's native window theme.
/// On Windows, `Some(Theme::Dark)` triggers `DWMWA_USE_IMMERSIVE_DARK_MODE` on the native titlebar,
/// and `None` delegates to the OS theme preference.
pub fn resolve_tauri_theme(mode: &str) -> Option<Theme> {
    match mode {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

/// Applies the configured native window theme to a single WebviewWindow.
pub fn apply_theme_to_window(window: &WebviewWindow, mode: &str) {
    if let Err(err) = window.set_theme(resolve_tauri_theme(mode)) {
        warn!(%err, label = %window.label(), mode, "failed to sync native window theme");
    }
}

/// Synchronizes native window theme across all currently open WebviewWindows.
pub fn sync_all_windows_theme(app: &AppHandle, mode: &str) {
    for win in app.webview_windows().values() {
        apply_theme_to_window(win, mode);
    }
}

const MENU_SHOW: &str = "tray_show";
const MENU_SCREENSHOT: &str = "tray_screenshot";
const MENU_HIDE_SCREENSHOT: &str = "tray_hide_screenshot";
const MENU_LOCK: &str = "tray_lock";
const MENU_TOGGLE_RELAY: &str = "tray_toggle_relay";
const MENU_REFRESH_NET: &str = "tray_refresh_net";
const MENU_QUIT: &str = "tray_quit";

/// Attaches the strict WebView2 teardown handler to the main window.
///
/// Per `AGENTS.md` Section 1.4 & `docs/04-ui-and-productivity-spec.md`:
/// closing the main window MUST call `window.destroy()` (NEVER `hide()`) so the WebView2
/// rendering processes (~150-250MB RAM) are completely freed while `LimesCore` stays alive
/// in the tray via `RunEvent::ExitRequested { api.prevent_exit() }`.
pub fn attach_close_to_tray_handler(window: &WebviewWindow) {
    let win_clone = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let state = win_clone.app_handle().state::<DesktopAppState>();
            state.set_active_conv_id(None);
            // Immediately discard stale pre-close OCR/navigation handoffs so reopening
            // the main window never revives an outdated modal or conversation jump.
            let (nav_seq, ocr_seq) = state.pending_handoff_seqs();
            state.clear_pending_handoffs_up_to(nav_seq, ocr_seq);
            info!("Main window close requested: destroying WebView2 to release RAM while keeping lm-core in tray");
            if let Err(err) = win_clone.destroy() {
                warn!(%err, "failed to destroy main WebView2 window on close");
            }
        }
        WindowEvent::Destroyed => {
            let app = win_clone.app_handle();
            if app.get_webview_window(MAIN_WINDOW_LABEL).is_none() {
                let state = app.state::<DesktopAppState>();
                state.set_active_conv_id(None);
                // Safety net: ensure hotkeys never stay suspended if main window closes mid-recording.
                state.set_hotkeys_suspended(false);
                spawn_sync_tray_unread_state(app);
            }
        }
        WindowEvent::Focused(true) => {
            let app = win_clone.app_handle();
            app.state::<DesktopAppState>()
                .mention_alert_pending
                .store(false, Ordering::Release);
            crate::taskbar_sentinel::dismiss_taskbar_sentinel();
            crate::system_win::flash_window_taskbar(&win_clone, false);
            stop_tray_blink(app);
            spawn_sync_tray_unread_state(app);
        }
        WindowEvent::Focused(false) => {
            spawn_sync_tray_unread_state(win_clone.app_handle());
        }
        _ => {}
    });
}

fn focus_existing_main_window(window: &WebviewWindow, theme_mode: &str) {
    apply_theme_to_window(window, theme_mode);
    apply_window_icon(window);
    if let Err(err) = window.unminimize() {
        warn!(%err, "failed to unminimize main window");
    }
    if let Err(err) = window.show() {
        warn!(%err, "failed to show main window");
    }
    if let Err(err) = window.set_focus() {
        warn!(%err, "failed to focus main window");
    }
}

/// Focuses the existing `main` window or rebuilds a fresh WebView2 window on demand.
///
/// Once rebuilt, the React frontend hydrates its complete workbench snapshot via
/// `get_workbench_snapshot` and resumes listening to `limes://core-event`.
pub fn ensure_main_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    let state = app.state::<DesktopAppState>();
    state.mention_alert_pending.store(false, Ordering::Release);
    crate::taskbar_sentinel::dismiss_taskbar_sentinel();
    stop_tray_blink(app);

    let theme_mode = state.config_snapshot().general.theme_mode;

    if let Some(existing) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        crate::system_win::flash_window_taskbar(&existing, false);
        focus_existing_main_window(&existing, &theme_mode);
        return Ok(existing);
    }

    info!("Rebuilding main WebView2 window from tray / single-instance activation");
    let build_res =
        WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
            .title("Rete")
            .inner_size(1200.0, 760.0)
            .min_inner_size(420.0, 540.0)
            .center()
            .resizable(true)
            .decorations(false)
            .shadow(true)
            .theme(resolve_tauri_theme(&theme_mode))
            .build();

    let window = match build_res {
        Ok(win) => win,
        Err(err) => {
            // Handle concurrent rebuild race (e.g. rapid tray click + hotkey + single-instance).
            if let Some(existing) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                crate::system_win::flash_window_taskbar(&existing, false);
                focus_existing_main_window(&existing, &theme_mode);
                return Ok(existing);
            }
            warn!(%err, "failed to rebuild main window");
            return Err("无法打开主窗口，请稍后重试".to_string());
        }
    };

    apply_theme_to_window(&window, &theme_mode);
    apply_window_icon(&window);
    attach_close_to_tray_handler(&window);
    if let Err(err) = window.show() {
        warn!(%err, "failed to show rebuilt main window");
    }
    if let Err(err) = window.set_focus() {
        warn!(%err, "failed to focus rebuilt main window");
    }
    Ok(window)
}

/// Builds the persistent system tray icon and native menu.
pub fn setup_tray(app: &AppHandle) -> Result<(), tauri::Error> {
    let state = app.state::<DesktopAppState>();
    let relay_label = if state.core.is_relay_enabled() {
        "暂停中继转发"
    } else {
        "恢复中继转发"
    };

    let shortcuts = state.config_snapshot().shortcuts;
    let screenshot_label = format_tray_shortcut_label("屏幕截图", &shortcuts.screenshot);
    let hide_screenshot_label =
        format_tray_shortcut_label("隐藏主窗截图", &shortcuts.hide_screenshot);

    let show_item = MenuItemBuilder::with_id(MENU_SHOW, "显示 Rete 主窗口").build(app)?;
    let screenshot_item = MenuItemBuilder::with_id(MENU_SCREENSHOT, screenshot_label).build(app)?;
    let hide_screenshot_item =
        MenuItemBuilder::with_id(MENU_HIDE_SCREENSHOT, hide_screenshot_label).build(app)?;
    let sep0 = PredefinedMenuItem::separator(app)?;
    let lock_item = MenuItemBuilder::with_id(MENU_LOCK, "立即锁屏").build(app)?;
    let relay_item = MenuItemBuilder::with_id(MENU_TOGGLE_RELAY, relay_label).build(app)?;
    let refresh_item =
        MenuItemBuilder::with_id(MENU_REFRESH_NET, "重新发现局域网节点").build(app)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItemBuilder::with_id(MENU_QUIT, "彻底退出 Rete").build(app)?;

    state.set_relay_menu_item(relay_item.clone());
    state.set_shortcut_menu_items(screenshot_item.clone(), hide_screenshot_item.clone());

    let menu = MenuBuilder::new(app)
        .items(&[
            &show_item,
            &screenshot_item,
            &hide_screenshot_item,
            &sep0,
            &lock_item,
            &relay_item,
            &refresh_item,
            &sep1,
            &quit_item,
        ])
        .build()?;

    let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(DEFAULT_TRAY_TOOLTIP)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let state = app.state::<DesktopAppState>();
            match event.id().as_ref() {
                MENU_SHOW => {
                    if let Err(err) = ensure_main_window(app) {
                        warn!(%err, "tray show main window failed");
                    }
                }
                MENU_SCREENSHOT => {
                    if let Err(err) =
                        crate::screenshot::start_screenshot_session(app.clone(), false)
                    {
                        warn!(%err, "tray screenshot failed");
                    }
                }
                MENU_HIDE_SCREENSHOT => {
                    if let Err(err) = crate::screenshot::start_screenshot_session(app.clone(), true)
                    {
                        warn!(%err, "tray hide screenshot failed");
                    }
                }
                MENU_LOCK => {
                    if let Err(err) = state.core.lock_app() {
                        info!(%err, "tray lock skipped (app lock not configured)");
                        let _ = app.emit(
                            CORE_EVENT_CHANNEL,
                            UiCoreEvent::SystemNotice {
                                message:
                                    "尚未设置访问密码，请先在「设置 → 账号与存储」中启用安全锁屏"
                                        .to_string(),
                                tone: "info".to_string(),
                            },
                        );
                    }
                }
                MENU_TOGGLE_RELAY => {
                    let next = !state.core.is_relay_enabled();
                    state.core.set_relay_enabled(next);
                    state.sync_relay_menu_label();
                    let _ = app.emit(
                        CORE_EVENT_CHANNEL,
                        UiCoreEvent::RelayToggled { enabled: next },
                    );
                }
                MENU_REFRESH_NET => {
                    state.core.trigger_discovery_burst();
                    state.core.trigger_gossip();
                }
                MENU_QUIT => {
                    if state
                        .exiting
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        return;
                    }
                    info!("Tray quit requested: shutting down Limes cleanly");
                    crate::taskbar_sentinel::dismiss_taskbar_sentinel();
                    state.shutdown_host_resources();
                    let app_clone = app.clone();
                    let core = std::sync::Arc::clone(&state.core);
                    let allow_exit = std::sync::Arc::clone(&state.allow_exit);
                    tauri::async_runtime::spawn(async move {
                        match tokio::time::timeout(
                            std::time::Duration::from_secs(2),
                            core.prepare_for_exit(),
                        )
                        .await
                        {
                            Ok(Ok(())) => info!("SQLite WAL checkpoint completed before tray exit"),
                            Ok(Err(err)) => {
                                warn!(%err, "failed checkpointing database before tray exit")
                            }
                            Err(_) => warn!("timed out waiting for prepare_for_exit on tray quit"),
                        }
                        allow_exit.store(true, Ordering::Release);
                        app_clone.exit(0);
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Err(err) = ensure_main_window(app) {
                    warn!(%err, "tray click restore failed");
                }
            }
        });

    if let Some(icon) = load_tray_icon(app) {
        tray_builder = tray_builder.icon(icon);
    }

    tray_builder.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_shortcut_label_omits_empty_parens() {
        assert_eq!(
            format_tray_shortcut_label("屏幕截图", "Ctrl+Alt+A"),
            "屏幕截图 (Ctrl+Alt+A)"
        );
        assert_eq!(format_tray_shortcut_label("屏幕截图", "   "), "屏幕截图");
        assert_eq!(resolve_tauri_theme("dark"), Some(Theme::Dark));
        assert_eq!(resolve_tauri_theme("light"), Some(Theme::Light));
        assert_eq!(resolve_tauri_theme("system"), None);
    }

    #[test]
    fn embedded_icons_decode_successfully() {
        let app_icon = load_app_window_icon().expect("embedded icon.png must decode");
        assert!(app_icon.width() >= 128 && app_icon.height() >= 128);
        let tray_icon =
            tauri::image::Image::from_bytes(TRAY_ICON_PNG_BYTES).expect("embedded tray.png");
        assert!(tray_icon.width() >= 16 && tray_icon.height() >= 16);
    }

    #[test]
    fn unread_tray_helpers_filter_muted_hidden_and_respect_policy() {
        use lm_storage::ConversationType;

        let convs = vec![
            ConversationRecord {
                conv_id: "dm:a".to_string(),
                conv_type: ConversationType::Dm,
                title: "A".to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 2,
                last_msg_id: None,
                last_msg_at: 0,
                is_hidden: false,
            },
            ConversationRecord {
                conv_id: "dm:muted".to_string(),
                conv_type: ConversationType::Dm,
                title: "Muted".to_string(),
                is_pinned: false,
                is_muted: true,
                unread_count: 5,
                last_msg_id: None,
                last_msg_at: 0,
                is_hidden: false,
            },
            ConversationRecord {
                conv_id: "dm:hidden".to_string(),
                conv_type: ConversationType::Dm,
                title: "Hidden".to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 3,
                last_msg_id: None,
                last_msg_at: 0,
                is_hidden: true,
            },
            ConversationRecord {
                conv_id: "grp:team".to_string(),
                conv_type: ConversationType::Group,
                title: "Team".to_string(),
                is_pinned: false,
                is_muted: false,
                unread_count: 4,
                last_msg_id: None,
                last_msg_at: 0,
                is_hidden: false,
            },
        ];

        assert_eq!(compute_unmuted_unread_count(&convs), 6);
        assert_eq!(format_tray_tooltip(0), DEFAULT_TRAY_TOOLTIP);
        assert_eq!(format_tray_tooltip(6), "Rete — 6 条未读消息");

        assert!(should_blink_tray(2, "popup", true, false, false));
        assert!(should_blink_tray(2, "popup", false, false, false));
        assert!(!should_blink_tray(2, "popup", true, true, false));

        assert!(!should_blink_tray(2, "taskbar_only", true, false, false));
        assert!(!should_blink_tray(2, "taskbar_only", false, false, false));
        assert!(!should_blink_tray(0, "taskbar_only", false, false, true));

        assert!(should_blink_tray(2, "tray_only", true, false, false));
        assert!(should_blink_tray(2, "tray_only", false, false, false));
        assert!(should_blink_tray(0, "tray_only", true, false, true));
        assert!(should_blink_tray(0, "tray_only", false, false, true));
        assert!(!should_blink_tray(2, "tray_only", true, true, true));

        assert!(!should_blink_tray(2, "silent", false, false, true));
        assert!(!should_blink_tray(0, "popup", false, false, false));
    }

    #[test]
    fn tray_blink_frames_are_visible_and_distinct() {
        let normal =
            tauri::image::Image::from_bytes(TRAY_ICON_PNG_BYTES).expect("embedded tray.png");
        let unread = build_tray_unread_icon(&normal);
        assert_eq!(unread.width(), normal.width());
        assert_eq!(unread.height(), normal.height());
        // Neither alternating frame may be an all-zero transparent buffer (avoids Windows black HICON mask bug).
        assert!(normal.rgba().iter().any(|&b| b != 0));
        assert!(unread.rgba().iter().any(|&b| b != 0));

        let w = normal.width() as usize;
        let h = normal.height() as usize;
        let mut top_right_diff_pixels = 0usize;
        let mut top_right_has_coral = false;
        for y in 0..(h / 2) {
            for x in (w / 2)..w {
                let idx = (y * w + x) * 4;
                let n = &normal.rgba()[idx..idx + 4];
                let u = &unread.rgba()[idx..idx + 4];
                if n != u {
                    top_right_diff_pixels += 1;
                }
                if u == [245, 74, 69, 255] {
                    top_right_has_coral = true;
                }
            }
        }
        assert!(
            top_right_has_coral,
            "unread frame must contain solid coral-red badge pixels in top-right corner"
        );
        assert!(
            top_right_diff_pixels >= 4,
            "top-right unread badge must differ visibly from normal icon (got {top_right_diff_pixels} pixels)"
        );
    }

    #[test]
    fn tray_sync_plan_never_clears_taskbar_flash_across_mode_matrix() {
        let styles = ["popup", "taskbar_only", "tray_only", "silent"];
        for style in styles {
            for unread in [0_i64, 1, 5] {
                for main_exists in [false, true] {
                    for main_focused in [false, true] {
                        for mention_pending in [false, true] {
                            let plan = resolve_tray_sync_plan(
                                unread,
                                style,
                                main_exists,
                                main_focused,
                                mention_pending,
                            );
                            assert!(
                                !plan.clear_taskbar_flash,
                                "sync plan must never clear taskbar flash for ({unread}, {style}, {main_exists}, {main_focused}, {mention_pending})"
                            );
                            if main_exists {
                                assert!(
                                    !plan.dismiss_taskbar_sentinel,
                                    "must not dismiss sentinel when main window exists for ({unread}, {style}, {main_focused}, {mention_pending})"
                                );
                            }
                        }
                    }
                }
            }
        }

        // Muted group @me in taskbar_only (unmuted_unread == 0, mention_alert_pending == true):
        // keeps alert active without blinking tray or dismissing sentinel.
        assert_eq!(
            resolve_tray_sync_plan(0, "taskbar_only", true, false, true),
            TraySyncPlan {
                active_unread: true,
                start_blink: false,
                stop_blink: false,
                show_unread_badge: true,
                clear_taskbar_flash: false,
                dismiss_taskbar_sentinel: false,
            }
        );
        assert_eq!(
            resolve_tray_sync_plan(0, "taskbar_only", false, false, true),
            TraySyncPlan {
                active_unread: true,
                start_blink: false,
                stop_blink: false,
                show_unread_badge: true,
                clear_taskbar_flash: false,
                dismiss_taskbar_sentinel: false,
            }
        );

        // Cross-device read in taskbar_only (no unmuted unread, no pending @mention):
        // tray stops and sentinel is automatically dismissed.
        assert_eq!(
            resolve_tray_sync_plan(0, "taskbar_only", false, false, false),
            TraySyncPlan {
                active_unread: false,
                start_blink: false,
                stop_blink: true,
                show_unread_badge: false,
                clear_taskbar_flash: false,
                dismiss_taskbar_sentinel: true,
            }
        );

        // Unmuted unread in taskbar_only (main open OR closed to tray): static badge, no tray blink, keep sentinel.
        for main_exists in [true, false] {
            assert_eq!(
                resolve_tray_sync_plan(2, "taskbar_only", main_exists, false, false),
                TraySyncPlan {
                    active_unread: true,
                    start_blink: false,
                    stop_blink: false,
                    show_unread_badge: true,
                    clear_taskbar_flash: false,
                    dismiss_taskbar_sentinel: false,
                }
            );
        }

        // tray_only + muted group @me MUST blink tray; when closed to tray, any stale sentinel is dismissed.
        assert_eq!(
            resolve_tray_sync_plan(0, "tray_only", true, false, true),
            TraySyncPlan {
                active_unread: true,
                start_blink: true,
                stop_blink: false,
                show_unread_badge: true,
                clear_taskbar_flash: false,
                dismiss_taskbar_sentinel: false,
            }
        );
        assert_eq!(
            resolve_tray_sync_plan(0, "tray_only", false, false, true),
            TraySyncPlan {
                active_unread: true,
                start_blink: true,
                stop_blink: false,
                show_unread_badge: true,
                clear_taskbar_flash: false,
                dismiss_taskbar_sentinel: true,
            }
        );

        // popup blinks when unfocused (open or closed to tray); silent suppresses everything and dismisses sentinel.
        assert!(resolve_tray_sync_plan(1, "popup", true, false, false).start_blink);
        assert!(resolve_tray_sync_plan(1, "popup", false, false, false).start_blink);
        assert!(!resolve_tray_sync_plan(1, "popup", false, false, false).dismiss_taskbar_sentinel);
        assert!(resolve_tray_sync_plan(0, "popup", false, false, false).dismiss_taskbar_sentinel);
        assert!(resolve_tray_sync_plan(1, "tray_only", true, false, false).start_blink);
        assert_eq!(
            resolve_tray_sync_plan(3, "silent", false, false, true),
            TraySyncPlan {
                active_unread: false,
                start_blink: false,
                stop_blink: true,
                show_unread_badge: false,
                clear_taskbar_flash: false,
                dismiss_taskbar_sentinel: true,
            }
        );
    }
}
