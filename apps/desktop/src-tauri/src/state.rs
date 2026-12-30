use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use lm_core::LimesCore;
use lm_core::web_share::WebShareManager;
use lm_ocr::{OcrConfig, OcrEngine, resolve_model_dir};
use lm_storage::LimesConfig;
use serde::Serialize;
use tauri::Wry;
use tauri::menu::MenuItem;

use crate::notify::DesktopNotificationDto;
use crate::nudge::ActiveNudgeDto;
use crate::system_win::GlobalHotkeyManager;

pub const PENDING_HANDOFF_TTL: Duration = Duration::from_secs(30);

/// Timestamped, sequence-tagged handoff entry preventing stale popup/OCR revival
/// after long idle gaps or main window close/reopen cycles.
#[derive(Debug, Clone)]
pub struct PendingHandoff<T> {
    pub seq: u64,
    pub created_at: Instant,
    pub payload: T,
}

impl<T> PendingHandoff<T> {
    pub fn is_expired(&self, now: Instant, ttl: Duration) -> bool {
        now.saturating_duration_since(self.created_at) > ttl
    }
}

/// Single-slot pending handoff buffer with monotonic sequencing and TTL expiry.
#[derive(Debug)]
pub struct PendingSlot<T> {
    next_seq: u64,
    entry: Option<PendingHandoff<T>>,
}

impl<T> Default for PendingSlot<T> {
    fn default() -> Self {
        Self {
            next_seq: 0,
            entry: None,
        }
    }
}

impl<T> PendingSlot<T> {
    pub fn set(&mut self, value: Option<T>, now: Instant) -> Option<u64> {
        match value {
            Some(payload) => {
                self.next_seq = self.next_seq.saturating_add(1);
                let seq = self.next_seq;
                self.entry = Some(PendingHandoff {
                    seq,
                    created_at: now,
                    payload,
                });
                Some(seq)
            }
            None => {
                self.entry = None;
                None
            }
        }
    }

    pub fn take(&mut self, now: Instant, ttl: Duration) -> Option<T> {
        let handoff = self.entry.take()?;
        if handoff.is_expired(now, ttl) {
            None
        } else {
            Some(handoff.payload)
        }
    }

    pub fn current_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn clear_up_to(&mut self, max_seq: u64) {
        if self.entry.as_ref().is_some_and(|h| h.seq <= max_seq) {
            self.entry = None;
        }
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.entry = None;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingOcrTargetDto {
    pub file_name: String,
    pub local_path: String,
}

/// Managed Tauri state encapsulating the headless `LimesCore` engine, persisted `LimesConfig`,
/// tray lifecycle flags, active nudge/notification popup state, and Win32 global hotkey manager.
///
/// The frontend WebView never touches sockets, crypto keys, or SQLite directly — all interactions
/// flow exclusively through thin Tauri IPC commands and `limes://core-event` notifications.
pub struct DesktopAppState {
    pub core: Arc<LimesCore>,
    pub data_dir: PathBuf,
    pub config: RwLock<LimesConfig>,
    /// Serializes async read-modify-save-replace cycles in `update_app_settings` to prevent
    /// lost updates and concurrent atomic `limes.toml` rename collisions on Windows.
    pub settings_write_lock: tokio::sync::Mutex<()>,
    pub allow_exit: Arc<AtomicBool>,
    pub exiting: Arc<AtomicBool>,
    pub relay_menu_item: Mutex<Option<MenuItem<Wry>>>,
    pub screenshot_menu_item: Mutex<Option<MenuItem<Wry>>>,
    pub hide_screenshot_menu_item: Mutex<Option<MenuItem<Wry>>>,
    pub active_nudge: Mutex<Option<ActiveNudgeDto>>,
    pub active_notification: Mutex<Option<DesktopNotificationDto>>,
    pub notify_generation: Arc<AtomicU64>,
    pub notify_hovered: Arc<AtomicBool>,
    pub recent_notified_transfers: Mutex<RecentTransferDeduper>,
    pub active_conv_id: Mutex<Option<String>>,
    pub active_burn_mode: Mutex<Option<(String, u32)>>,
    pub tray_blinking: Arc<AtomicBool>,
    pub tray_blink_running: Arc<AtomicBool>,
    pub tray_has_unread: Arc<AtomicBool>,
    pub mention_alert_pending: AtomicBool,
    pub tray_sync_seq: Arc<AtomicU64>,
    pub pending_nav_conv: Mutex<PendingSlot<String>>,
    pub pending_ocr_target: Mutex<PendingSlot<PendingOcrTargetDto>>,
    pub hotkeys: Mutex<Option<GlobalHotkeyManager>>,
    pub thumb_cache: Mutex<BoundedThumbCache>,
    pub clipboard_paused: Arc<AtomicBool>,
    pub clipboard_ignore_sensitive: Arc<AtomicBool>,
    pub clipboard_self_seq: Arc<AtomicU32>,
    pub ocr_engine: Arc<OcrEngine>,
    pub web_share: Arc<WebShareManager>,
}

const MAX_MEMORY_THUMB_ENTRIES: usize = 256;
const MAX_RECENT_NOTIFIED_TRANSFERS: usize = 256;
const RECENT_NOTIFIED_TRANSFER_TTL_MS: i64 = 10 * 60 * 1000;

/// Bounded TTL deduplicator preventing duplicate desktop notifications when both
/// `FileOfferPending` and `FileTransferCompleted` (or duplicate events) arrive for
/// the same `transfer_id`.
#[derive(Default)]
pub struct RecentTransferDeduper {
    entries: HashMap<String, i64>,
    order: VecDeque<String>,
}

impl RecentTransferDeduper {
    /// Marks `transfer_id` as notified at `now_ms`.
    /// Returns `true` if newly recorded (caller should notify), or `false` if duplicate/empty.
    pub fn mark_if_new(&mut self, transfer_id: &str, now_ms: i64) -> bool {
        let key = transfer_id.trim();
        if key.is_empty() {
            return false;
        }
        self.prune_expired(now_ms);
        if let Some(&seen_at) = self.entries.get(key)
            && now_ms.saturating_sub(seen_at) <= RECENT_NOTIFIED_TRANSFER_TTL_MS
        {
            return false;
        }
        while self.order.len() >= MAX_RECENT_NOTIFIED_TRANSFERS {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        self.order.push_back(key.to_string());
        self.entries.insert(key.to_string(), now_ms);
        true
    }

    fn prune_expired(&mut self, now_ms: i64) {
        while let Some(front) = self.order.front() {
            let expired = self
                .entries
                .get(front)
                .is_none_or(|&ts| now_ms.saturating_sub(ts) > RECENT_NOTIFIED_TRANSFER_TTL_MS);
            if !expired {
                break;
            }
            if let Some(removed) = self.order.pop_front() {
                self.entries.remove(&removed);
            }
        }
    }
}

#[derive(Default)]
pub struct BoundedThumbCache {
    map: HashMap<String, String>,
    order: VecDeque<String>,
}

impl BoundedThumbCache {
    pub fn get(&self, key: &str) -> Option<String> {
        self.map.get(key).cloned()
    }

    pub fn insert(&mut self, key: String, data_url: String) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = data_url;
            return;
        }
        while self.order.len() >= MAX_MEMORY_THUMB_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, data_url);
    }
}

impl DesktopAppState {
    pub fn new(core: Arc<LimesCore>, data_dir: PathBuf, config: LimesConfig) -> Self {
        let resolved_model_dir = resolve_model_dir(
            std::path::Path::new(&config.ocr.model_dir),
            std::slice::from_ref(&data_dir),
        );
        let ocr_cfg = OcrConfig {
            enabled: config.ocr.enabled,
            model_dir: resolved_model_dir,
            det_model: config.ocr.det_model.clone(),
            cls_model: config.ocr.cls_model.clone(),
            rec_model: config.ocr.rec_model.clone(),
            dict_file: config.ocr.dict_file.clone(),
            max_threads: config.ocr.max_threads,
            idle_unload_secs: config.ocr.idle_unload_secs,
            ..OcrConfig::default()
        };
        let ocr_engine = Arc::new(OcrEngine::new(ocr_cfg));
        let web_share = Arc::new(WebShareManager::new());

        Self {
            core,
            data_dir,
            config: RwLock::new(config),
            settings_write_lock: tokio::sync::Mutex::new(()),
            allow_exit: Arc::new(AtomicBool::new(false)),
            exiting: Arc::new(AtomicBool::new(false)),
            relay_menu_item: Mutex::new(None),
            screenshot_menu_item: Mutex::new(None),
            hide_screenshot_menu_item: Mutex::new(None),
            active_nudge: Mutex::new(None),
            active_notification: Mutex::new(None),
            notify_generation: Arc::new(AtomicU64::new(0)),
            notify_hovered: Arc::new(AtomicBool::new(false)),
            recent_notified_transfers: Mutex::new(RecentTransferDeduper::default()),
            active_conv_id: Mutex::new(None),
            active_burn_mode: Mutex::new(None),
            tray_blinking: Arc::new(AtomicBool::new(false)),
            tray_blink_running: Arc::new(AtomicBool::new(false)),
            tray_has_unread: Arc::new(AtomicBool::new(false)),
            mention_alert_pending: AtomicBool::new(false),
            tray_sync_seq: Arc::new(AtomicU64::new(0)),
            pending_nav_conv: Mutex::new(PendingSlot::default()),
            pending_ocr_target: Mutex::new(PendingSlot::default()),
            hotkeys: Mutex::new(None),
            thumb_cache: Mutex::new(BoundedThumbCache::default()),
            clipboard_paused: Arc::new(AtomicBool::new(false)),
            clipboard_ignore_sensitive: Arc::new(AtomicBool::new(true)),
            clipboard_self_seq: Arc::new(AtomicU32::new(0)),
            ocr_engine,
            web_share,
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

    pub fn set_shortcut_menu_items(
        &self,
        screenshot: MenuItem<Wry>,
        hide_screenshot: MenuItem<Wry>,
    ) {
        if let Ok(mut guard) = self.screenshot_menu_item.lock() {
            *guard = Some(screenshot);
        }
        if let Ok(mut guard) = self.hide_screenshot_menu_item.lock() {
            *guard = Some(hide_screenshot);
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
            && let Err(err) = item.set_text(label)
        {
            tracing::warn!(%err, "failed updating tray relay menu label");
        }
    }

    pub fn sync_shortcut_menu_labels(&self) {
        let shortcuts = self.config_snapshot().shortcuts;
        let shot_label = crate::tray::format_tray_shortcut_label("屏幕截图", &shortcuts.screenshot);
        let hide_label =
            crate::tray::format_tray_shortcut_label("隐藏主窗截图", &shortcuts.hide_screenshot);
        if let Ok(guard) = self.screenshot_menu_item.lock()
            && let Some(item) = guard.as_ref()
            && let Err(err) = item.set_text(&shot_label)
        {
            tracing::warn!(%err, "failed updating tray screenshot menu label");
        }
        if let Ok(guard) = self.hide_screenshot_menu_item.lock()
            && let Some(item) = guard.as_ref()
            && let Err(err) = item.set_text(&hide_label)
        {
            tracing::warn!(%err, "failed updating tray hide-screenshot menu label");
        }
    }

    /// Idempotently releases non-core native host resources (pin windows, taskbar sentinel,
    /// web-share HTTP listener, lazy OCR sessions, and global Win32 hotkey thread). Non-blocking
    /// and safe to invoke from tray quit, updater handoff, restart, or `RunEvent::Exit`.
    pub fn shutdown_host_resources(&self) {
        crate::taskbar_sentinel::dismiss_taskbar_sentinel();
        crate::screenshot::close_all_pins();
        let _ = self.web_share.stop();
        let _ = self.ocr_engine.unload_now();
        self.shutdown_hotkeys();
    }

    pub fn shutdown_hotkeys(&self) {
        if let Ok(guard) = self.hotkeys.lock()
            && let Some(mgr) = guard.as_ref()
        {
            mgr.shutdown();
        }
    }

    pub fn set_hotkeys_suspended(&self, suspended: bool) {
        if let Ok(guard) = self.hotkeys.lock()
            && let Some(mgr) = guard.as_ref()
        {
            mgr.set_suspended(suspended);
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

    pub fn set_active_notification(&self, item: Option<DesktopNotificationDto>) {
        if let Ok(mut guard) = self.active_notification.lock() {
            *guard = item;
        }
    }

    pub fn get_active_notification(&self) -> Option<DesktopNotificationDto> {
        self.active_notification.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_active_conv_id(&self, conv_id: Option<String>) {
        if let Ok(mut guard) = self.active_burn_mode.lock()
            && guard
                .as_ref()
                .is_some_and(|(cid, _)| conv_id.as_deref() != Some(cid.as_str()))
        {
            *guard = None;
        }
        if let Ok(mut guard) = self.active_conv_id.lock() {
            *guard = conv_id;
        }
    }

    pub fn get_active_conv_id(&self) -> Option<String> {
        self.active_conv_id.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_active_burn_mode(&self, mode: Option<(String, u32)>) {
        if let Ok(mut guard) = self.active_burn_mode.lock() {
            *guard = mode;
        }
    }

    pub fn get_active_burn_mode(&self) -> Option<(String, u32)> {
        self.active_burn_mode.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_pending_navigation(&self, conv_id: Option<String>) {
        if let Ok(mut guard) = self.pending_nav_conv.lock() {
            guard.set(conv_id, Instant::now());
        }
    }

    pub fn take_pending_navigation(&self) -> Option<String> {
        self.pending_nav_conv
            .lock()
            .ok()
            .and_then(|mut g| g.take(Instant::now(), PENDING_HANDOFF_TTL))
    }

    pub fn set_pending_ocr_target(&self, target: Option<PendingOcrTargetDto>) {
        if let Ok(mut guard) = self.pending_ocr_target.lock() {
            guard.set(target, Instant::now());
        }
    }

    pub fn take_pending_ocr_target(&self) -> Option<PendingOcrTargetDto> {
        self.pending_ocr_target
            .lock()
            .ok()
            .and_then(|mut g| g.take(Instant::now(), PENDING_HANDOFF_TTL))
    }

    /// Returns current monotonic `(nav_seq, ocr_seq)` snapshots for race-free clearing.
    pub fn pending_handoff_seqs(&self) -> (u64, u64) {
        let nav_seq = self
            .pending_nav_conv
            .lock()
            .map(|g| g.current_seq())
            .unwrap_or(0);
        let ocr_seq = self
            .pending_ocr_target
            .lock()
            .map(|g| g.current_seq())
            .unwrap_or(0);
        (nav_seq, ocr_seq)
    }

    /// Clears lingering pre-close navigation and OCR handoffs whose sequence is `<=` the
    /// supplied snapshot, guaranteeing fresh post-close handoffs are never discarded.
    pub fn clear_pending_handoffs_up_to(&self, nav_max_seq: u64, ocr_max_seq: u64) {
        if let Ok(mut guard) = self.pending_nav_conv.lock() {
            guard.clear_up_to(nav_max_seq);
        }
        if let Ok(mut guard) = self.pending_ocr_target.lock() {
            guard.clear_up_to(ocr_max_seq);
        }
    }

    pub fn set_hotkey_manager(&self, manager: GlobalHotkeyManager) {
        if let Ok(mut guard) = self.hotkeys.lock() {
            *guard = Some(manager);
        }
    }

    pub fn get_cached_thumbnail(&self, key: &str) -> Option<String> {
        self.thumb_cache.lock().ok().and_then(|c| c.get(key))
    }

    pub fn put_cached_thumbnail(&self, key: String, data_url: String) {
        if let Ok(mut c) = self.thumb_cache.lock() {
            c.insert(key, data_url);
        }
    }

    pub fn mark_transfer_notified(&self, transfer_id: &str, now_ms: i64) -> bool {
        self.recent_notified_transfers
            .lock()
            .map(|mut d| d.mark_if_new(transfer_id, now_ms))
            .unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_slot_expires_after_ttl_and_clears_on_take() {
        let mut slot = PendingSlot::default();
        let t0 = Instant::now();

        let seq1 = slot.set(Some("dm:alice".to_string()), t0);
        assert_eq!(seq1, Some(1));
        assert_eq!(slot.current_seq(), 1);

        // Exactly at the TTL boundary it is still valid.
        assert_eq!(
            slot.take(t0 + PENDING_HANDOFF_TTL, PENDING_HANDOFF_TTL),
            Some("dm:alice".to_string())
        );
        // Consumed once: subsequent take returns None.
        assert_eq!(
            slot.take(t0 + Duration::from_secs(1), PENDING_HANDOFF_TTL),
            None
        );

        let seq2 = slot.set(Some("grp:old".to_string()), t0);
        assert_eq!(seq2, Some(2));
        // Strictly past TTL (> 30s): expired and discarded.
        assert_eq!(
            slot.take(
                t0 + PENDING_HANDOFF_TTL + Duration::from_millis(1),
                PENDING_HANDOFF_TTL
            ),
            None
        );
        assert_eq!(slot.take(t0, PENDING_HANDOFF_TTL), None);
    }

    #[test]
    fn pending_slot_clear_preserves_newer_post_close_handoff() {
        let mut slot = PendingSlot::default();
        let t0 = Instant::now();

        let pre_close_seq = slot.set(Some("old-ocr.png".to_string()), t0).unwrap();
        assert_eq!(pre_close_seq, 1);

        // CloseRequested clears whatever was queued before the close.
        slot.clear();
        assert_eq!(
            slot.take(t0 + Duration::from_secs(1), PENDING_HANDOFF_TTL),
            None
        );

        // A new screenshot/notify trigger after closing writes a fresh entry with higher seq.
        let post_close_seq = slot
            .set(Some("new-ocr.png".to_string()), t0 + Duration::from_secs(5))
            .unwrap();
        assert!(post_close_seq > pre_close_seq);

        // Even a stale clear targeting pre_close_seq must not wipe out the newer entry.
        slot.clear_up_to(pre_close_seq);
        assert_eq!(
            slot.take(t0 + Duration::from_secs(6), PENDING_HANDOFF_TTL),
            Some("new-ocr.png".to_string())
        );
    }
}
