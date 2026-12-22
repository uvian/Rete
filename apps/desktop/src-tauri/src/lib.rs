mod clipboard;
mod commands;
mod commands_6b;
mod commands_7a;
mod commands_7b;
mod commands_fix5;
mod commands_share;
mod commands_update;
mod diag_zip;
mod dto;
mod errors;
mod events;
mod notify;
mod nudge;
mod qr;
mod screenshot;
mod state;
mod system_win;
mod tray;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lm_core::{CoreConfig, LimesCore};
use lm_storage::{BootstrapConfig, DataDirLayout, LimesConfig};
use tauri::{Manager, RunEvent};
use tracing::{error, info, warn};

use crate::commands_6b::build_auto_reply_config;
use crate::state::DesktopAppState;
use crate::system_win::{GlobalHotkeyManager, spawn_idle_monitor};
use crate::tray::{
    MAIN_WINDOW_LABEL, apply_theme_to_window, apply_window_icon, attach_close_to_tray_handler,
    ensure_main_window, setup_tray,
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

fn append_startup_log_entry(data_dir: &std::path::Path, silent_start: bool) {
    let layout = DataDirLayout::new(data_dir);
    let _ = layout.ensure_dirs();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let ts = lm_storage::format_timestamp_local(now_ms, 480);
    let day = ts.get(0..10).unwrap_or("current");
    let log_file = layout.logs_dir().join(format!("limes-{day}.log"));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
    {
        use std::io::Write;
        let _ = writeln!(
            f,
            "[{ts}] INFO limes-desktop v{} started (silent_start={silent_start})",
            env!("CARGO_PKG_VERSION")
        );
    }
}

pub fn run() {
    #[cfg(target_os = "windows")]
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(exit_code) = system_win::maybe_run_elevated_helper(&args) {
            std::process::exit(exit_code);
        }
    }

    init_tracing();

    let silent_start = std::env::args().any(|a| a == "--silent" || a == "--minimized");
    let data_dir = resolve_data_dir();
    let display_name = default_display_name();
    let device_name = default_device_name();
    info!(
        data_dir = %data_dir.display(),
        %display_name,
        %device_name,
        silent_start,
        "Bootstrapping Limes Desktop shell"
    );
    append_startup_log_entry(&data_dir, silent_start);

    // Load persisted `<DataDir>/limes.toml` before engine startup so all settings apply immediately.
    let layout = DataDirLayout::new(&data_dir);
    let persisted_cfg = LimesConfig::load_or_default(&layout.config_path()).unwrap_or_else(|err| {
        warn!(%err, "failed loading limes.toml, falling back to defaults");
        LimesConfig::default()
    });

    let display_name = if !persisted_cfg.profile.display_name.trim().is_empty() {
        persisted_cfg.profile.display_name.clone()
    } else {
        display_name
    };
    let mut cfg = CoreConfig::desktop(data_dir.clone(), display_name, device_name);
    cfg.department = persisted_cfg.profile.department.clone();
    cfg.network_id = persisted_cfg.network.network_id.clone();
    cfg.relay.enabled = persisted_cfg.network.relay_enabled;
    cfg.allow_nudge = persisted_cfg.notifications.allow_nudge;
    cfg.send_read_receipts = persisted_cfg.privacy.send_read_receipts;
    cfg.lock_on_startup = persisted_cfg.privacy.lock_on_startup;
    cfg.auto_reply = build_auto_reply_config(&persisted_cfg);
    cfg.file_policy.disk_free_reserve_mb = persisted_cfg.storage.disk_free_reserve_mb;
    cfg.file_policy.desktop_auto_accept_max_mb = persisted_cfg.storage.desktop_auto_accept_max_mb;
    cfg.file_policy.desktop_auto_accept_all = persisted_cfg.storage.desktop_auto_accept_all;
    cfg.tz_offset_minutes = persisted_cfg.general.tz_offset_minutes;
    cfg.trusted_release_pks = persisted_cfg
        .update
        .trusted_publisher_pks
        .iter()
        .filter_map(|hex| lm_core::hex_to_id(hex).ok())
        .collect();

    let core = match tauri::async_runtime::block_on(LimesCore::start(cfg)) {
        Ok(core) => Arc::new(core),
        Err(err) => {
            error!(%err, "Failed to start LimesCore headless engine");
            return;
        }
    };

    let initial_shortcuts = persisted_cfg.shortcuts.clone();
    let app_state = DesktopAppState::new(Arc::clone(&core), data_dir, persisted_cfg);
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
            // Session 6A commands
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
            commands::delete_transfer_record,
            commands::clear_transfer_records,
            commands::reveal_in_explorer,
            commands::open_local_file,
            commands::read_image_preview,
            commands::read_image_thumbnail,
            commands::read_avatar_by_hash,
            commands::save_image_copy,
            commands::set_presence,
            commands::update_profile,
            commands::set_peer_remark,
            commands::set_peer_blocked,
            commands::remove_contact,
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
            commands::send_typing,
            commands::toggle_message_reaction,
            commands::list_custom_stickers,
            commands::upload_custom_sticker,
            commands::save_message_image_as_sticker,
            commands::delete_custom_sticker,
            commands::reorder_custom_stickers,
            commands::send_custom_sticker,
            commands::read_cas_media_by_hash,
            // Session 6B commands
            commands_6b::global_search,
            commands_6b::query_media_wall,
            commands_6b::list_conversation_media,
            commands_6b::list_active_dates_in_month,
            commands_6b::jump_to_date,
            commands_6b::list_messages_around,
            commands_6b::get_active_nudge,
            commands_6b::nudge_open_conversation,
            commands_6b::dismiss_nudge_popup,
            commands_6b::take_pending_navigation,
            commands_6b::set_active_conversation,
            commands_6b::get_active_notification,
            commands_6b::notify_open_conversation,
            commands_6b::dismiss_notify_popup,
            commands_6b::show_notify_popup_if_ready,
            commands_6b::set_notify_hover,
            commands_6b::preview_desktop_notification,
            commands_6b::preview_nudge_popup,
            commands_6b::get_app_lock_status,
            commands_6b::setup_app_lock,
            commands_6b::change_app_lock_password,
            commands_6b::disable_app_lock,
            commands_6b::lock_app,
            commands_6b::unlock_app,
            commands_6b::reset_app_lock_with_recovery_code,
            commands_6b::create_pairing_qr,
            commands_6b::cancel_pairing_qr,
            commands_6b::parse_pairing_payload,
            commands_6b::pair_with_payload,
            commands_6b::list_my_devices,
            commands_6b::revoke_device,
            commands_6b::get_multi_device_file_policy,
            commands_6b::update_multi_device_file_policy,
            commands_6b::get_app_settings,
            commands_6b::update_app_settings,
            commands_6b::import_chat_wallpaper,
            commands_6b::read_chat_wallpaper,
            commands_6b::get_shortcut_status,
            commands_6b::set_hotkeys_suspended,
            commands_6b::get_storage_stats,
            commands_6b::cleanup_storage,
            commands_6b::change_recv_dir,
            commands_6b::migrate_data_dir,
            commands_6b::export_encrypted_backup,
            commands_6b::import_backup_merge,
            commands_6b::restore_backup_full,
            commands_6b::export_conversation_readable,
            commands_6b::restart_app,
            commands_6b::diagnose_windows_network_cmd,
            commands_6b::configure_windows_firewall_cmd,
            commands_6b::set_windows_network_profile_category_cmd,
            commands_6b::probe_lan_clocks_cmd,
            commands_6b::set_clock_manual_reference_cmd,
            commands_6b::apply_windows_clock_offset_cmd,
            commands_6b::export_diagnostic_logs,
            // Fix-5 commands (Workbench Clipboard, Quick Phrases, Collaborative Cards)
            commands_fix5::get_clipboard_monitor_status,
            commands_fix5::set_clipboard_monitor_config,
            commands_fix5::list_clipboard_history,
            commands_fix5::set_clipboard_entry_pinned,
            commands_fix5::delete_clipboard_entry,
            commands_fix5::clear_clipboard_history,
            commands_fix5::copy_clipboard_entry,
            commands_fix5::copy_plain_text,
            commands_fix5::send_clipboard_image_to_conversation,
            commands_fix5::list_quick_phrases,
            commands_fix5::list_quick_phrase_categories,
            commands_fix5::upsert_quick_phrase,
            commands_fix5::use_quick_phrase,
            commands_fix5::delete_quick_phrase,
            commands_fix5::seed_default_quick_phrases,
            commands_fix5::send_ack_notice,
            commands_fix5::send_poll_card,
            commands_fix5::confirm_ack_notice,
            commands_fix5::vote_poll_card,
            commands_fix5::submit_jielong_entry,
            commands_fix5::close_poll_card,
            // Fix-5B commands (Live Interactive Group Raffle Cards)
            commands_fix5::send_signup_raffle_card,
            commands_fix5::send_blind_box_raffle_card,
            commands_fix5::join_signup_raffle,
            commands_fix5::finalize_signup_raffle,
            commands_fix5::draw_blind_box_lot,
            commands_fix5::reveal_blind_box_raffle,
            // Session 7A commands (Offline PP-OCRv4 & On-Demand LAN Web Share)
            commands_7a::get_ocr_status,
            commands_7a::recognize_image_ocr,
            commands_7a::unload_ocr_now,
            commands_7a::open_ocr_model_dir,
            commands_7a::get_web_share_status,
            commands_7a::start_web_share,
            commands_7a::stop_web_share,
            commands_7a::web_share_select_ip,
            commands_7a::web_share_add_files,
            commands_7a::web_share_remove_file,
            // Session 7B commands (Native Win32 Screenshot, Pin-to-Screen, Dual-Format Copy & OCR Handoff)
            commands_7b::start_screenshot,
            commands_7b::pin_image_to_screen,
            commands_7b::copy_image_to_clipboard,
            commands_7b::take_pending_ocr_target,
            commands_7b::get_active_pin_count,
            // V1.1-A commands (LAN P2P Signed Auto-Update)
            commands_update::get_update_status,
            commands_update::check_lan_updates,
            commands_update::import_signed_release,
            commands_update::clear_shared_release,
            commands_update::download_available_update,
            commands_update::cancel_update_download,
            commands_update::apply_verified_update,
            // V1.1-B commands (LAN Read-Only Shared Cabinet)
            commands_share::list_local_share_cabinets,
            commands_share::upsert_local_share_cabinet,
            commands_share::set_local_share_cabinet_enabled,
            commands_share::remove_local_share_cabinet,
            commands_share::refresh_local_share_cabinet_stats,
            commands_share::list_remote_share_cabinets,
            commands_share::discover_remote_share_cabinets,
            commands_share::browse_remote_share_dir,
            commands_share::search_remote_share_files,
            commands_share::pull_remote_share_file,
            commands_share::pull_remote_share_files_batch,
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();

            // Bridge CoreEvent broadcast bus to WebView windows & handle background Nudge popups.
            let rx = app.state::<DesktopAppState>().core.subscribe();
            events::spawn_core_event_bridge(app_handle.clone(), rx);

            // Register Win32 global hotkeys (Quick Lock, Show Main Window, etc.) with conflict detection.
            let hotkey_mgr = GlobalHotkeyManager::start(app_handle.clone(), initial_shortcuts);
            app.state::<DesktopAppState>()
                .set_hotkey_manager(hotkey_mgr);

            // Start Windows `GetLastInputInfo` idle watcher for auto-lock & auto-away.
            spawn_idle_monitor(app_handle.clone());

            // Start lightweight native local clipboard history watcher (O(1) sequence polling).
            clipboard::spawn_clipboard_monitor(app_handle.clone());

            // Start periodic idle reaper for lazy-loaded PP-OCRv4 ONNX sessions (10 min default).
            commands_7a::spawn_ocr_idle_reaper(Arc::clone(
                &app.state::<DesktopAppState>().ocr_engine,
            ));

            // Set up persistent system tray menu & click-to-rebuild behavior.
            setup_tray(&app_handle)?;

            // Attach WebView2 destroy-on-close handler to the initial main window, or destroy
            // immediately if launched silently via HKCU autostart (`--silent`).
            if let Some(main_win) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                if silent_start {
                    info!("Silent startup to tray: tearing down initial main WebView2 immediately");
                    app.state::<DesktopAppState>().set_active_conv_id(None);
                    if let Err(err) = main_win.destroy() {
                        warn!(%err, "failed destroying initial main window on silent start");
                    }
                } else {
                    let theme_mode = app
                        .state::<DesktopAppState>()
                        .config_snapshot()
                        .general
                        .theme_mode;
                    apply_theme_to_window(&main_win, &theme_mode);
                    apply_window_icon(&main_win);
                    attach_close_to_tray_handler(&main_win);
                }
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

    app.run(move |app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            if !allow_exit.load(Ordering::Acquire) {
                // Keep Rust `lm-core` and tray alive after `main` WebView2 is destroyed.
                api.prevent_exit();
            } else {
                info!("Exit permitted: tearing down Limes desktop process");
            }
        }
        RunEvent::Exit => {
            app_handle
                .state::<DesktopAppState>()
                .shutdown_host_resources();
        }
        _ => {}
    });
}
