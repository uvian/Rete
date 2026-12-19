use std::sync::atomic::Ordering;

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

/// Builds a subtle blinking variant of the default tray icon (dimmed base + crisp unread dot
/// in the upper-right corner) purely in memory with zero external asset files.
fn build_tray_blink_icon(base: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let width = base.width();
    let height = base.height();
    let mut rgba = base.rgba().to_vec();

    // Gently reduce base opacity so the icon visibly pulses without looking harsh.
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = ((u16::from(px[3]) * 115) / 255) as u8;
    }

    // Paint a crisp anti-aliased coral-red unread badge dot in the top-right corner.
    let w = width as f32;
    let h = height as f32;
    let r = (w.min(h) * 0.22).max(2.5);
    let cx = w - r - 1.0;
    let cy = r + 1.0;
    let ring_r = r + 1.1;

    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= ring_r {
                let idx = ((y * width + x) * 4) as usize;
                if idx + 3 < rgba.len() {
                    if dist <= r {
                        rgba[idx] = 245;
                        rgba[idx + 1] = 74;
                        rgba[idx + 2] = 69;
                        rgba[idx + 3] = 255;
                    } else {
                        rgba[idx] = 255;
                        rgba[idx + 1] = 255;
                        rgba[idx + 2] = 255;
                        rgba[idx + 3] = 235;
                    }
                }
            }
        }
    }

    tauri::image::Image::new_owned(rgba, width, height)
}

/// Starts periodic gentle system tray icon blinking until `stop_tray_blink` is called
/// (when the user clicks the tray icon or opens/focuses the main window).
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

    tauri::async_runtime::spawn(async move {
        let normal_icon = app_handle.default_window_icon().map(|i| i.to_owned());
        let alt_icon = normal_icon.as_ref().map(build_tray_blink_icon);

        let mut show_alt = true;
        let mut ticker = tokio::time::interval(std::time::Duration::from_millis(650));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        while blinking.load(Ordering::Acquire) {
            ticker.tick().await;
            if !blinking.load(Ordering::Acquire) {
                break;
            }
            if let Some(tray) = app_handle.tray_by_id(TRAY_ID) {
                let target = if show_alt {
                    alt_icon.clone()
                } else {
                    normal_icon.clone()
                };
                let _ = tray.set_icon(target);
            }
            show_alt = !show_alt;
        }

        if let Some(tray) = app_handle.tray_by_id(TRAY_ID)
            && let Some(icon) = normal_icon
        {
            let _ = tray.set_icon(Some(icon));
        }
        running.store(false, Ordering::Release);
    });
}

/// Stops tray icon blinking and restores the normal icon + clears any taskbar flash.
pub fn stop_tray_blink(app: &AppHandle) {
    let state = app.state::<DesktopAppState>();
    state.tray_blinking.store(false, Ordering::Release);

    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Some(icon) = app.default_window_icon().cloned()
    {
        let _ = tray.set_icon(Some(icon));
    }

    if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        crate::system_win::flash_window_taskbar(&main_win, false);
    }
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
            info!("Main window close requested: destroying WebView2 to release RAM while keeping lm-core in tray");
            if let Err(err) = win_clone.destroy() {
                warn!(%err, "failed to destroy main WebView2 window on close");
            }
        }
        WindowEvent::Focused(true) => {
            crate::system_win::flash_window_taskbar(&win_clone, false);
            stop_tray_blink(win_clone.app_handle());
        }
        _ => {}
    });
}

/// Focuses the existing `main` window or rebuilds a fresh WebView2 window on demand.
///
/// Once rebuilt, the React frontend hydrates its complete workbench snapshot via
/// `get_workbench_snapshot` and resumes listening to `limes://core-event`.
pub fn ensure_main_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    stop_tray_blink(app);

    let theme_mode = app
        .state::<DesktopAppState>()
        .config_snapshot()
        .general
        .theme_mode;

    if let Some(existing) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        apply_theme_to_window(&existing, &theme_mode);
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(existing);
    }

    info!("Rebuilding main WebView2 window from tray / single-instance activation");
    let window =
        WebviewWindowBuilder::new(app, MAIN_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
            .title("Limes")
            .inner_size(1200.0, 760.0)
            .min_inner_size(420.0, 540.0)
            .center()
            .resizable(true)
            .theme(resolve_tauri_theme(&theme_mode))
            .build()
            .map_err(|err| format!("failed to rebuild main window: {err}"))?;

    apply_theme_to_window(&window, &theme_mode);
    attach_close_to_tray_handler(&window);
    let _ = window.show();
    let _ = window.set_focus();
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

    let show_item = MenuItemBuilder::with_id(MENU_SHOW, "显示 Limes 主窗口").build(app)?;
    let screenshot_item =
        MenuItemBuilder::with_id(MENU_SCREENSHOT, "屏幕截图 (Ctrl+Alt+A)").build(app)?;
    let hide_screenshot_item =
        MenuItemBuilder::with_id(MENU_HIDE_SCREENSHOT, "隐藏主窗截图 (Ctrl+Alt+Shift+A)")
            .build(app)?;
    let sep0 = PredefinedMenuItem::separator(app)?;
    let lock_item = MenuItemBuilder::with_id(MENU_LOCK, "立即锁屏").build(app)?;
    let relay_item = MenuItemBuilder::with_id(MENU_TOGGLE_RELAY, relay_label).build(app)?;
    let refresh_item =
        MenuItemBuilder::with_id(MENU_REFRESH_NET, "重新发现局域网节点").build(app)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItemBuilder::with_id(MENU_QUIT, "彻底退出 Limes").build(app)?;

    state.set_relay_menu_item(relay_item.clone());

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
        .tooltip("Limes — 局域网办公即时通讯")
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
                    info!("Tray quit requested: shutting down Limes cleanly");
                    crate::screenshot::close_all_pins();
                    let _ = state.web_share.stop();
                    let _ = state.ocr_engine.unload_now();
                    state.allow_exit.store(true, Ordering::Release);
                    app.exit(0);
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

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }

    tray_builder.build(app)?;
    Ok(())
}
