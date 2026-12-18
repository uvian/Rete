use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use lm_core::LimesCore;
use tauri::Wry;
use tauri::menu::MenuItem;

/// Managed Tauri state encapsulating the headless `LimesCore` engine and tray lifecycle flags.
///
/// The frontend WebView never touches sockets, crypto keys, or SQLite directly — all interactions
/// flow exclusively through thin Tauri IPC commands and `limes://core-event` notifications.
pub struct DesktopAppState {
    pub core: Arc<LimesCore>,
    pub data_dir: PathBuf,
    pub allow_exit: Arc<AtomicBool>,
    pub relay_menu_item: Mutex<Option<MenuItem<Wry>>>,
}

impl DesktopAppState {
    pub fn new(core: Arc<LimesCore>, data_dir: PathBuf) -> Self {
        Self {
            core,
            data_dir,
            allow_exit: Arc::new(AtomicBool::new(false)),
            relay_menu_item: Mutex::new(None),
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
}
