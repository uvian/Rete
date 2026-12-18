mod commands;
mod dto;
mod events;
mod state;
mod tray;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lm_core::{CoreConfig, LimesCore};
use lm_storage::BootstrapConfig;
use tauri::{Manager, RunEvent};
use tracing::{error, info, warn};

use crate::state::DesktopAppState;
use crate::tray::{
    MAIN_WINDOW_LABEL, attach_close_to_tray_handler, ensure_main_window, setup_tray,
};

fn resolve_data_dir() -> PathBuf {
    if let Ok(raw) = std::env::var("LIMES_DATA_DIR")
        && !raw.trim().is_empty()
    {
        return PathBuf::from(raw);
    }

    if let Ok(appdata) = std::env::var("APPDATA") {
        let bootstrap_path = PathBuf::from(appdata).join("Limes").join("bootstrap.toml");
        if let Ok(Some(bootstrap)) = BootstrapConfig::load(&bootstrap_path) {
            return bootstrap.data_dir;
        }
    }

    // Respect AGENTS.md Section 4 dev/disk discipline on Windows: prefer D:\LimesData when D:\ exists.
    if PathBuf::from(r"D:\").exists() {
        return PathBuf::from(r"D:\LimesData");
    }

    if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_appdata).join("Limes").join("Data");
    }

    PathBuf::from("LimesData")
}

fn default_display_name() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "办公终端".to_string())
}

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Windows-PC".to_string())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,limes_desktop_lib=debug"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

pub fn run() {
    init_tracing();

    let data_dir = resolve_data_dir();
    let display_name = default_display_name();
    let device_name = default_device_name();
    info!(
        data_dir = %data_dir.display(),
        %display_name,
        %device_name,
        "Bootstrapping Limes Desktop shell"
    );

    let mut cfg = CoreConfig::desktop(data_dir.clone(), display_name, device_name);
    // Use local machine timezone offset if available (defaults to UTC+8 on standard CN workstations,
    // or 0 if unavailable; can be customized in Session 6B settings).
    cfg.tz_offset_minutes = 480;

    let core = match tauri::async_runtime::block_on(LimesCore::start(cfg)) {
        Ok(core) => Arc::new(core),
        Err(err) => {
            error!(%err, "Failed to start LimesCore headless engine");
            return;
        }
    };

    let app_state = DesktopAppState::new(Arc::clone(&core), data_dir);
    let allow_exit = Arc::clone(&app_state.allow_exit);

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            info!("Secondary Limes instance detected; activating existing main window");
            if let Err(err) = ensure_main_window(app) {
                warn!(%err, "failed to activate main window on single-instance trigger");
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            commands::get_workbench_snapshot,
            commands::get_network_status,
            commands::list_messages,
            commands::open_dm_conversation,
            commands::send_dm_message,
            commands::send_self_note,
            commands::send_group_message,
            commands::retry_message,
            commands::recall_message,
            commands::delete_message,
            commands::forward_message,
            commands::mark_conversation_read,
            commands::get_group_message_read_status,
            commands::set_conversation_pinned,
            commands::set_conversation_muted,
            commands::delete_conversation,
            commands::save_draft,
            commands::delete_draft,
            commands::inspect_dropped_paths,
            commands::send_files_to_conversation,
            commands::send_pasted_image,
            commands::accept_pending_transfer,
            commands::reject_pending_transfer,
            commands::cancel_transfer,
            commands::list_all_transfers,
            commands::reveal_in_explorer,
            commands::open_local_file,
            commands::read_image_preview,
            commands::save_image_copy,
            commands::set_presence,
            commands::update_profile,
            commands::set_peer_remark,
            commands::set_peer_blocked,
            commands::create_group,
            commands::update_group_members,
            commands::publish_group_announcement,
            commands::sync_group,
            commands::broadcast_text,
            commands::broadcast_file,
            commands::send_manual_ip_message,
            commands::send_manual_ip_file,
            commands::set_relay_enabled,
            commands::trigger_discovery_burst,
            commands::notify_network_change,
            commands::send_nudge,
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();

            // Bridge CoreEvent broadcast bus to any open WebView windows.
            let rx = app.state::<DesktopAppState>().core.subscribe();
            events::spawn_core_event_bridge(app_handle.clone(), rx);

            // Set up persistent system tray menu & click-to-rebuild behavior.
            setup_tray(&app_handle)?;

            // Attach WebView2 destroy-on-close handler to the initial main window.
            if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                attach_close_to_tray_handler(&main_win);
            }

            Ok(())
        });

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(err) => {
            error!(%err, "Failed to build Tauri desktop application");
            return;
        }
    };

    app.run(move |_app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if !allow_exit.load(Ordering::Acquire) {
                // Keep Rust `lm-core` and tray alive after `main` WebView2 is destroyed.
                api.prevent_exit();
            } else {
                info!("Exit permitted: tearing down Limes desktop process");
            }
        }
    });
}
