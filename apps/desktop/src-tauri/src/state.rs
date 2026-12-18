use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

use lm_core::LimesCore;
use lm_storage::LimesConfig;
use tauri::Wry;
use tauri::menu::MenuItem;

use crate::nudge::ActiveNudgeDto;
use crate::system_win::GlobalHotkeyManager;

/// Managed Tauri state encapsulating the headless `LimesCore` engine, persisted `LimesConfig`,
/// tray lifecycle flags, active nudge popup state, and Win32 global hotkey manager.
///
/// The frontend WebView never touches sockets, crypto keys, or SQLite directly — all interactions
/// flow exclusively through thin Tauri IPC commands and `limes://core-event` notifications.
pub struct DesktopAppState {
    pub core: Arc<LimesCore>,
    pub data_dir: PathBuf,
    pub config: RwLock<LimesConfig>,
    pub allow_exit: Arc<AtomicBool>,
    pub relay_menu_item: Mutex<Option<MenuItem<Wry>>>,
    pub active_nudge: Mutex<Option<ActiveNudgeDto>>,
    pub pending_nav_conv: Mutex<Option<String>>,
    pub hotkeys: Mutex<Option<GlobalHotkeyManager>>,
}

impl DesktopAppState {
    pub fn new(core: Arc<LimesCore>, data_dir: PathBuf, config: LimesConfig) -> Self {
        Self {
            core,
            data_dir,
            config: RwLock::new(config),
            allow_exit: Arc::new(AtomicBool::new(false)),
            relay_menu_item: Mutex::new(None),
            active_nudge: Mutex::new(None),
            pending_nav_conv: Mutex::new(None),
            hotkeys: Mutex::new(None),
        }
    }

    pub fn config_snapshot(&self) -> LimesConfig {
        self.config.read().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn replace_config(&self, next: LimesConfig) {
        if let Ok(mut g) = self.config.write() {
            *g = next;
        }
    }

    pub fn set_relay_menu_item(&self, item: MenuItem<Wry>) {
        if let Ok(mut guard) = self.relay_menu_item.lock() {
            *guard = Some(item);
        }
    }

    pub fn sync_relay_menu_label(&self) {
        let enabled = self.core.is_relay_enabled();
        let label = if enabled {
            "暂停中继转发"
        } else {
            "恢复中继转发"
        };
        if let Ok(guard) = self.relay_menu_item.lock()
            && let Some(item) = guard.as_ref()
        {
            let _ = item.set_text(label);
        }
    }

    pub fn set_active_nudge(&self, nudge: Option<ActiveNudgeDto>) {
        if let Ok(mut guard) = self.active_nudge.lock() {
            *guard = nudge;
        }
    }

    pub fn get_active_nudge(&self) -> Option<ActiveNudgeDto> {
        self.active_nudge.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_pending_navigation(&self, conv_id: Option<String>) {
        if let Ok(mut guard) = self.pending_nav_conv.lock() {
            *guard = conv_id;
        }
    }

    pub fn take_pending_navigation(&self) -> Option<String> {
        self.pending_nav_conv.lock().ok().and_then(|mut g| g.take())
    }

    pub fn set_hotkey_manager(&self, manager: GlobalHotkeyManager) {
        if let Ok(mut guard) = self.hotkeys.lock() {
            *guard = Some(manager);
        }
    }
}
