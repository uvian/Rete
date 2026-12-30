mod clipboard;
mod commands;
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
mod taskbar_sentinel;
mod tray;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lm_core::{CoreConfig, LimesCore};
use lm_storage::{
    BootstrapConfig, DataDirLayout, LimesConfig, cleanup_pending_old_data_dir,
    normalize_migration_path,
};
use tauri::{Manager, RunEvent};
use tracing::{error, info, warn};

use crate::commands::build_auto_reply_config;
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
            return normalize_migration_path(&bootstrap.data_dir);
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

    // Once the active `<DataDir>` has booted cleanly, asynchronously clean up any previous
    // `<DataDir>` scheduled for deferred deletion in `bootstrap.toml` (never blocks startup).
    let has_env_data_dir = std::env::var("LIMES_DATA_DIR")
        .ok()
        .is_some_and(|raw| !raw.trim().is_empty());
    if !has_env_data_dir && let Ok(boot_path) = commands::settings::bootstrap_toml_path() {
        let active_data_dir = data_dir.clone();
        tauri::async_runtime::spawn_blocking(move || {
            match cleanup_pending_old_data_dir(&boot_path, &active_data_dir) {
                Ok(Some(removed)) => {
                    info!(
                        removed_dir = %removed.display(),
                        "Cleaned up previous <DataDir> in background after restart"
                    );
                }
                Ok(None) => {}
                Err(err) => {
                    warn!(%err, "Deferred cleanup of previous <DataDir> failed");
                }
            }
        });
    }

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
            commands::chat::get_workbench_snapshot,
            commands::chat::get_network_status,
            commands::chat::list_messages,
            commands::chat::open_dm_conversation,
            commands::chat::open_group_conversation,
            commands::chat::send_dm_message,
            commands::chat::send_self_note,
            commands::chat::send_group_message,
            commands::chat::retry_message,
            commands::chat::recall_message,
            commands::chat::delete_message,
            commands::chat::forward_message,
            commands::chat::mark_conversation_read,
            commands::chat::get_group_message_read_status,
            commands::chat::set_conversation_pinned,
            commands::chat::set_conversation_muted,
            commands::chat::hide_conversation,
            commands::chat::clear_conversation_messages,
            commands::chat::delete_conversation,
            commands::chat::save_draft,
            commands::chat::delete_draft,
            commands::files::inspect_dropped_paths,
            commands::files::send_files_to_conversation,
            commands::files::send_pasted_image,
            commands::files::accept_pending_transfer,
            commands::files::reject_pending_transfer,
            commands::files::cancel_transfer,
            commands::files::list_all_transfers,
            commands::files::delete_transfer_record,
            commands::files::clear_transfer_records,
            commands::files::reveal_in_explorer,
            commands::files::open_local_file,
            commands::files::read_image_preview,
            commands::files::read_image_thumbnail,
            commands::files::read_avatar_by_hash,
            commands::files::save_image_copy,
            commands::groups::set_presence,
            commands::groups::update_profile,
            commands::groups::set_peer_remark,
            commands::groups::set_peer_blocked,
            commands::groups::remove_contact,
            commands::groups::create_group,
            commands::groups::update_group_members,
            commands::groups::update_group_profile,
            commands::groups::publish_group_announcement,
            commands::groups::sync_group,
            commands::groups::broadcast_text,
            commands::groups::broadcast_file,
            commands::groups::send_manual_ip_message,
            commands::groups::send_manual_ip_file,
            commands::groups::set_relay_enabled,
            commands::groups::trigger_discovery_burst,
            commands::groups::notify_network_change,
            commands::chat::send_nudge,
            commands::chat::send_typing,
            commands::chat::toggle_message_reaction,
            commands::chat::send_burn_text_message,
            commands::chat::send_burn_image_message,
            commands::chat::send_burn_pasted_image,
            commands::chat::reveal_burn_message,
            commands::chat::read_burn_image,
            commands::chat::set_active_burn_mode,
            commands::workbench::list_custom_stickers,
            commands::workbench::upload_custom_sticker,
            commands::workbench::save_message_image_as_sticker,
            commands::workbench::delete_custom_sticker,
            commands::workbench::reorder_custom_stickers,
            commands::workbench::send_custom_sticker,
            commands::workbench::read_cas_media_by_hash,
            // Session 6B commands
            commands::search::global_search,
            commands::search::query_media_wall,
            commands::search::list_conversation_media,
            commands::search::list_active_dates_in_month,
            commands::search::jump_to_date,
            commands::search::list_messages_around,
            commands::notify::get_active_nudge,
            commands::notify::nudge_open_conversation,
            commands::notify::dismiss_nudge_popup,
            commands::notify::take_pending_navigation,
            commands::notify::set_active_conversation,
            commands::notify::get_active_notification,
            commands::notify::notify_open_conversation,
            commands::notify::dismiss_notify_popup,
            commands::notify::show_notify_popup_if_ready,
            commands::notify::set_notify_hover,
            commands::notify::preview_desktop_notification,
            commands::notify::preview_nudge_popup,
            commands::settings::get_app_lock_status,
            commands::settings::setup_app_lock,
            commands::settings::change_app_lock_password,
            commands::settings::disable_app_lock,
            commands::settings::lock_app,
            commands::settings::unlock_app,
            commands::settings::reset_app_lock_with_recovery_code,
            commands::settings::create_pairing_qr,
            commands::settings::cancel_pairing_qr,
            commands::settings::parse_pairing_payload,
            commands::settings::pair_with_payload,
            commands::settings::list_my_devices,
            commands::settings::revoke_device,
            commands::settings::get_multi_device_file_policy,
            commands::settings::update_multi_device_file_policy,
            commands::settings::get_app_settings,
            commands::settings::update_app_settings,
            commands::settings::import_chat_wallpaper,
            commands::settings::read_chat_wallpaper,
            commands::settings::get_shortcut_status,
            commands::settings::set_hotkeys_suspended,
            commands::settings::get_storage_stats,
            commands::settings::cleanup_storage,
            commands::settings::change_recv_dir,
            commands::settings::migrate_data_dir,
            commands::settings::export_encrypted_backup,
            commands::settings::import_backup_merge,
            commands::settings::restore_backup_full,
            commands::settings::export_conversation_readable,
            commands::settings::restart_app,
            commands::settings::diagnose_windows_network_cmd,
            commands::settings::configure_windows_firewall_cmd,
            commands::settings::set_windows_network_profile_category_cmd,
            commands::settings::probe_lan_clocks_cmd,
            commands::settings::set_clock_manual_reference_cmd,
            commands::settings::apply_windows_clock_offset_cmd,
            commands::settings::export_diagnostic_logs,
            // Fix-5 commands (Workbench Clipboard, Quick Phrases, Collaborative Cards)
            commands::workbench::get_clipboard_monitor_status,
            commands::workbench::set_clipboard_monitor_config,
            commands::workbench::list_clipboard_history,
            commands::workbench::set_clipboard_entry_pinned,
            commands::workbench::delete_clipboard_entry,
            commands::workbench::clear_clipboard_history,
            commands::workbench::copy_clipboard_entry,
            commands::workbench::copy_plain_text,
            commands::workbench::read_clipboard_plain_text,
            commands::workbench::read_clipboard_file_paths,
            commands::workbench::save_clipboard_image_temp,
            commands::workbench::send_clipboard_image_to_conversation,
            commands::workbench::list_quick_phrases,
            commands::workbench::list_quick_phrase_categories,
            commands::workbench::upsert_quick_phrase,
            commands::workbench::use_quick_phrase,
            commands::workbench::delete_quick_phrase,
            commands::workbench::seed_default_quick_phrases,
            commands::workbench::send_ack_notice,
            commands::workbench::send_poll_card,
            commands::workbench::confirm_ack_notice,
            commands::workbench::vote_poll_card,
            commands::workbench::submit_jielong_entry,
            commands::workbench::close_poll_card,
            // Fix-5B commands (Live Interactive Group Raffle Cards)
            commands::workbench::send_signup_raffle_card,
            commands::workbench::send_blind_box_raffle_card,
            commands::workbench::join_signup_raffle,
            commands::workbench::finalize_signup_raffle,
            commands::workbench::draw_blind_box_lot,
            commands::workbench::reveal_blind_box_raffle,
            // Session 7A commands (Offline PP-OCRv4 & On-Demand LAN Web Share)
            commands::screenshot::get_ocr_status,
            commands::screenshot::recognize_image_ocr,
            commands::screenshot::unload_ocr_now,
            commands::screenshot::open_ocr_model_dir,
            commands::share::get_web_share_status,
            commands::share::start_web_share,
            commands::share::stop_web_share,
            commands::share::web_share_select_ip,
            commands::share::web_share_add_files,
            commands::share::web_share_remove_file,
            commands::share::web_share_add_text,
            commands::share::web_share_remove_text,
            // Session 7B commands (Native Win32 Screenshot, Pin-to-Screen, Dual-Format Copy & OCR Handoff)
            commands::screenshot::start_screenshot,
            commands::screenshot::pin_image_to_screen,
            commands::screenshot::copy_image_to_clipboard,
            commands::screenshot::take_pending_ocr_target,
            commands::screenshot::get_active_pin_count,
            // V1.1-A commands (LAN P2P Signed Auto-Update)
            commands::update::get_update_status,
            commands::update::check_lan_updates,
            commands::update::import_signed_release,
            commands::update::clear_shared_release,
            commands::update::download_available_update,
            commands::update::cancel_update_download,
            commands::update::apply_verified_update,
            // V1.1-B commands (LAN Read-Only Shared Cabinet)
            commands::share::list_local_share_cabinets,
            commands::share::upsert_local_share_cabinet,
            commands::share::set_local_share_cabinet_enabled,
            commands::share::remove_local_share_cabinet,
            commands::share::refresh_local_share_cabinet_stats,
            commands::share::list_remote_share_cabinets,
            commands::share::discover_remote_share_cabinets,
            commands::share::browse_remote_share_dir,
            commands::share::search_remote_share_files,
            commands::share::pull_remote_share_file,
            commands::share::pull_remote_share_files_batch,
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
            commands::spawn_ocr_idle_reaper(Arc::clone(&app.state::<DesktopAppState>().ocr_engine));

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

            // Reconcile tray unread badge/tooltip/blink if historical unread messages already exist.
            tray::spawn_sync_tray_unread_state(&app_handle);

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
            taskbar_sentinel::dismiss_taskbar_sentinel();
            app_handle
                .state::<DesktopAppState>()
                .shutdown_host_resources();
        }
        _ => {}
    });
}
