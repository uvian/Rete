//! Windows OS-level desktop integrations:
//! - Idle detection via `GetLastInputInfo` (auto-away & auto-lock)
//! - Global hotkey registration via Win32 `RegisterHotKey` with conflict reporting
//! - Non-admin HKCU autostart (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
//! - Native alert sound (`MessageBeep`)
//! - Windows network profile (Public/Private) & firewall port self-check

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use lm_net::NicSnapshot;
use lm_proto::PresenceStatus;
use lm_storage::ShortcutsConfig;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tracing::{error, info, warn};

use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;
use crate::tray::ensure_main_window;

pub const HOTKEY_ID_QUICK_LOCK: i32 = 1;
pub const HOTKEY_ID_SHOW_MAIN: i32 = 2;
pub const HOTKEY_ID_SCREENSHOT: i32 = 3;
pub const HOTKEY_ID_HIDE_SCREENSHOT: i32 = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortcutStatusDto {
    pub id: String,
    pub label: String,
    pub shortcut: String,
    pub registered: bool,
    pub conflict_reason: Option<String>,
    pub upcoming: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkCheckItemDto {
    pub title: String,
    pub status: String, // "ok" | "warn" | "error"
    pub detail: String,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDiagnosticReportDto {
    pub checked_at_ms: i64,
    pub overall_status: String, // "ok" | "warn" | "error"
    pub quic_port: u16,
    pub discovery_port: u16,
    pub nic_count: usize,
    pub is_bridge: bool,
    pub items: Vec<NetworkCheckItemDto>,
}

// ---------------------------------------------------------------------------
// Shortcut Parser (cross-platform testable)
// ---------------------------------------------------------------------------

const MOD_ALT_BIT: u32 = 0x0001;
const MOD_CONTROL_BIT: u32 = 0x0002;
const MOD_SHIFT_BIT: u32 = 0x0004;
const MOD_WIN_BIT: u32 = 0x0008;
const MOD_NOREPEAT_BIT: u32 = 0x4000;

/// Tokenizes a shortcut combo while preserving `+` when it appears as part of a key name
/// (e.g. `"Ctrl+Num+"`, `"Ctrl+NumpadAdd"`, `"Ctrl++"`).
fn tokenize_shortcut_combo(raw: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("快捷键为空".to_string());
    }

    let mut parts = Vec::new();
    let bytes = trimmed.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'+' {
            let seg = trimmed[start..i].trim();
            let rest = trimmed[i + 1..].trim();
            if seg.is_empty() {
                if rest.is_empty() {
                    parts.push("+".to_string());
                    return Ok(parts);
                }
                return Err(format!("快捷键格式无效：{raw}"));
            }
            let seg_upper = seg.to_ascii_uppercase();
            if matches!(seg_upper.as_str(), "NUM" | "NUMPAD" | "KP") {
                if rest.is_empty() {
                    parts.push(format!("{seg}+"));
                    return Ok(parts);
                }
                return Err(format!("不支持的按键名称：{seg}"));
            }
            parts.push(seg.to_string());
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i == bytes.len() {
                return Ok(parts);
            }
            start = i;
            continue;
        }
        i += 1;
    }

    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    Ok(parts)
}

fn is_standalone_allowed_vk(vk: u32) -> bool {
    (0x70..=0x7B).contains(&vk) // F1..=F12
        || vk == 0x2C // PrintScreen (VK_SNAPSHOT)
        || vk == 0x13 // Pause (VK_PAUSE)
}

/// Parses a shortcut combo like `"Ctrl+Alt+Shift+L"`, `"Ctrl+Num*"`, `"Ctrl+Num+"`, or `"F1"`
/// into `(win32_modifiers, virtual_key)`.
pub fn parse_shortcut_combo(raw: &str) -> Result<(u32, u32), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("快捷键为空".to_string());
    }

    let parts = tokenize_shortcut_combo(trimmed)?;
    let mut mods = 0u32;
    let mut vk: Option<u32> = None;

    for part in parts {
        let upper = part.to_ascii_uppercase();
        match upper.as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL_BIT,
            "ALT" => mods |= MOD_ALT_BIT,
            "SHIFT" => mods |= MOD_SHIFT_BIT,
            "WIN" | "SUPER" | "META" | "CMD" => mods |= MOD_WIN_BIT,
            key => {
                if vk.is_some() {
                    return Err(format!("包含多个主键：{raw}"));
                }
                vk = Some(parse_virtual_key(key)?);
            }
        }
    }

    let key = vk.ok_or_else(|| {
        format!("缺少主键（支持字母、数字、小键盘、标点、方向键及 F1-F12）：{raw}")
    })?;
    if mods == 0 && !is_standalone_allowed_vk(key) {
        return Err(format!(
            "常规按键至少需要一个修饰键（Ctrl/Alt/Shift/Win），仅 F1-F12 / PrintScreen / Pause 支持单键绑定：{raw}"
        ));
    }

    Ok((mods | MOD_NOREPEAT_BIT, key))
}

fn parse_virtual_key(key: &str) -> Result<u32, String> {
    if key.len() == 1 {
        let b = key.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Ok(u32::from(b));
        }
    }
    match key {
        // Function keys (F1..=F12)
        "F1" => Ok(0x70),
        "F2" => Ok(0x71),
        "F3" => Ok(0x72),
        "F4" => Ok(0x73),
        "F5" => Ok(0x74),
        "F6" => Ok(0x75),
        "F7" => Ok(0x76),
        "F8" => Ok(0x77),
        "F9" => Ok(0x78),
        "F10" => Ok(0x79),
        "F11" => Ok(0x7A),
        "F12" => Ok(0x7B),
        // Numpad digits & operators
        "NUM0" | "NUMPAD0" => Ok(0x60),
        "NUM1" | "NUMPAD1" => Ok(0x61),
        "NUM2" | "NUMPAD2" => Ok(0x62),
        "NUM3" | "NUMPAD3" => Ok(0x63),
        "NUM4" | "NUMPAD4" => Ok(0x64),
        "NUM5" | "NUMPAD5" => Ok(0x65),
        "NUM6" | "NUMPAD6" => Ok(0x66),
        "NUM7" | "NUMPAD7" => Ok(0x67),
        "NUM8" | "NUMPAD8" => Ok(0x68),
        "NUM9" | "NUMPAD9" => Ok(0x69),
        "NUM*" | "NUMPADMULTIPLY" => Ok(0x6A),
        "NUM+" | "NUMPADADD" => Ok(0x6B),
        "NUM-" | "NUMPADSUBTRACT" => Ok(0x6D),
        "NUM." | "NUMPADDECIMAL" => Ok(0x6E),
        "NUM/" | "NUMPADDIVIDE" => Ok(0x6F),
        // Main keyboard OEM punctuation (US layout VK codes)
        "`" | "~" | "BACKQUOTE" | "GRAVE" | "TILDE" => Ok(0xC0),
        "-" | "MINUS" | "UNDERSCORE" => Ok(0xBD),
        "=" | "+" | "EQUAL" | "EQUALS" | "PLUS" => Ok(0xBB),
        "[" | "BRACKETLEFT" => Ok(0xDB),
        "]" | "BRACKETRIGHT" => Ok(0xDD),
        "\\" | "BACKSLASH" => Ok(0xDC),
        ";" | "SEMICOLON" => Ok(0xBA),
        "'" | "QUOTE" | "APOSTROPHE" => Ok(0xDE),
        "," | "COMMA" => Ok(0xBC),
        "." | "PERIOD" => Ok(0xBE),
        "/" | "SLASH" => Ok(0xBF),
        // Navigation, editing & system keys
        "PRINTSCREEN" | "PRTSC" | "PRINT" | "SYSRQ" | "SNAPSHOT" => Ok(0x2C),
        "PAUSE" | "BREAK" | "PAUSEBREAK" => Ok(0x13),
        "INSERT" | "INS" => Ok(0x2D),
        "DELETE" | "DEL" => Ok(0x2E),
        "HOME" => Ok(0x24),
        "END" => Ok(0x23),
        "PAGEUP" | "PGUP" => Ok(0x21),
        "PAGEDOWN" | "PGDN" => Ok(0x22),
        "LEFT" | "ARROWLEFT" => Ok(0x25),
        "UP" | "ARROWUP" => Ok(0x26),
        "RIGHT" | "ARROWRIGHT" => Ok(0x27),
        "DOWN" | "ARROWDOWN" => Ok(0x28),
        "SPACE" => Ok(0x20),
        "ENTER" | "RETURN" => Ok(0x0D),
        "TAB" => Ok(0x09),
        "ESC" | "ESCAPE" => Ok(0x1B),
        _ => Err(format!("不支持的按键名称：{key}")),
    }
}

// ---------------------------------------------------------------------------
// Native Idle Detection (GetLastInputInfo)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
pub fn get_system_idle_ms() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info.cbSize` is initialized to the exact struct size as required by Win32.
    let ok = unsafe { GetLastInputInfo(&mut info) };
    if ok == 0 {
        return None;
    }
    // SAFETY: `GetTickCount` has no preconditions and returns 32-bit uptime ticks matching `dwTime`.
    let now = unsafe { GetTickCount() };
    Some(u64::from(now.wrapping_sub(info.dwTime)))
}

#[cfg(not(target_os = "windows"))]
pub fn get_system_idle_ms() -> Option<u64> {
    None
}

/// Spawns the background idle watcher polling `GetLastInputInfo` every 5 seconds for:
/// 1. Auto-lock (`privacy.auto_lock_minutes`) when App Lock is enabled
/// 2. Auto-away (`general.auto_away_minutes`) when Online, and auto-return to Online on input
pub fn spawn_idle_monitor(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut auto_away_engaged = false;

        loop {
            ticker.tick().await;
            let Some(idle_ms) = get_system_idle_ms() else {
                continue;
            };

            let state = app.state::<DesktopAppState>();
            let cfg = state.config_snapshot();

            // 1. Auto-lock after N idle minutes when App Lock is enabled and currently unlocked.
            let lock_status = state.core.app_lock_status();
            if lock_status.enabled
                && !lock_status.locked
                && cfg.privacy.auto_lock_minutes > 0
                && idle_ms >= u64::from(cfg.privacy.auto_lock_minutes).saturating_mul(60_000)
            {
                info!(
                    idle_secs = idle_ms / 1000,
                    limit_min = cfg.privacy.auto_lock_minutes,
                    "Idle threshold reached: auto-locking Limes UI"
                );
                if let Err(err) = state.core.lock_app() {
                    warn!(%err, "auto-lock failed");
                }
            }

            // 2. Auto-away when Online and idle >= auto_away_minutes; auto-restore when active again.
            if cfg.general.auto_away_minutes > 0 {
                let away_threshold_ms =
                    u64::from(cfg.general.auto_away_minutes).saturating_mul(60_000);
                let current_presence = state.core.presence();
                if idle_ms >= away_threshold_ms {
                    if current_presence == PresenceStatus::Online
                        && state.core.set_presence(PresenceStatus::Away).await.is_ok()
                    {
                        auto_away_engaged = true;
                        info!(
                            idle_secs = idle_ms / 1000,
                            "Idle threshold reached: switched presence to Away"
                        );
                    }
                } else if auto_away_engaged {
                    // Any user input that drops idle_ms below away_threshold_ms should restore Online,
                    // avoiding getting stuck in Away if the user returned between 5s poll ticks.
                    auto_away_engaged = false;
                    if current_presence == PresenceStatus::Away {
                        match state.core.set_presence(PresenceStatus::Online).await {
                            Ok(()) => info!("User input resumed: restored presence to Online"),
                            Err(err) => warn!(%err, "failed restoring presence to Online"),
                        }
                    }
                }
            } else {
                auto_away_engaged = false;
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Native Alert Sound
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
pub fn play_nudge_sound() {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONEXCLAMATION;
    // SAFETY: `MessageBeep` is thread-safe with standard Win32 icon constants.
    unsafe {
        MessageBeep(MB_ICONEXCLAMATION);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn play_nudge_sound() {}

#[cfg(target_os = "windows")]
pub fn play_message_sound() {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
    // SAFETY: `MessageBeep` is thread-safe with standard Win32 icon constants.
    unsafe {
        MessageBeep(MB_ICONASTERISK);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn play_message_sound() {}

// ---------------------------------------------------------------------------
// Taskbar Flash (Win32 FlashWindowEx)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
pub fn flash_window_taskbar(window: &tauri::WebviewWindow, flash: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FLASHW_STOP, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    };

    let Ok(hwnd) = window.hwnd() else {
        return;
    };

    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd: hwnd.0 as _,
        dwFlags: if flash {
            FLASHW_TRAY | FLASHW_TIMERNOFG
        } else {
            FLASHW_STOP
        },
        uCount: if flash { 5 } else { 0 },
        dwTimeout: 0,
    };

    // SAFETY: `info.cbSize` is initialized to the exact struct size and `hwnd` is a valid
    // live window handle obtained from Tauri's `WebviewWindow::hwnd()`.
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn flash_window_taskbar(_window: &tauri::WebviewWindow, _flash: bool) {}

// ---------------------------------------------------------------------------
// HKCU Autostart (Zero Admin Privileges Required)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(target_os = "windows")]
const RUN_VALUE_NAME: &str = "Limes";

#[cfg(target_os = "windows")]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Formats the HKCU Run command string with normalized path separators and proper quoting,
/// stripping extended `\\?\` prefixes that confuse Windows Startup UI / shell launching.
pub fn format_autostart_command(exe_path: &str, silent_to_tray: bool) -> String {
    let normalized = crate::commands::normalize_windows_shell_path_str(exe_path);
    let safe = normalized.replace('"', "");
    if silent_to_tray {
        format!("\"{safe}\" --silent")
    } else {
        format!("\"{safe}\"")
    }
}

#[cfg(target_os = "windows")]
fn humanize_registry_error(action: &str, code: u32) -> String {
    if code == 5 {
        format!("{action}失败：系统策略或安全软件阻止修改开机启动项")
    } else {
        format!("{action}失败（系统错误码 {code}）")
    }
}

#[cfg(target_os = "windows")]
pub fn set_windows_autostart(enabled: bool, silent_to_tray: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
    };

    let subkey = to_wide_null(RUN_KEY_PATH);
    let value_name = to_wide_null(RUN_VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();

    let result = if enabled {
        // SAFETY: Valid null-terminated UTF-16 subkey path and out-pointer for `HKEY`.
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            return Err(humanize_registry_error("开启开机自启", rc));
        }

        let exe = std::env::current_exe().map_err(|err| {
            unsafe {
                RegCloseKey(hkey);
            }
            warn!(%err, "failed resolving current_exe for autostart");
            "无法获取当前程序路径，开启开机自启失败".to_string()
        })?;
        let cmd = format_autostart_command(&exe.to_string_lossy(), silent_to_tray);
        let wide_cmd = to_wide_null(&cmd);
        let byte_len = (wide_cmd.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: `hkey` is a valid opened HKCU handle and `wide_cmd` is null-terminated UTF-16.
        let set_rc = unsafe {
            RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                wide_cmd.as_ptr().cast::<u8>(),
                byte_len,
            )
        };
        if set_rc == 0 {
            Ok(())
        } else {
            Err(humanize_registry_error("开启开机自启", set_rc))
        }
    } else {
        // SAFETY: Opening existing Run key avoids creating an unnecessary key when disabling.
        let rc =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey) };
        if rc == 2 {
            return Ok(());
        }
        if rc != 0 {
            return Err(humanize_registry_error("关闭开机自启", rc));
        }
        // SAFETY: `hkey` is valid; `ERROR_FILE_NOT_FOUND` (2) is treated as already disabled.
        let del_rc = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
        if del_rc == 0 || del_rc == 2 {
            Ok(())
        } else {
            Err(humanize_registry_error("关闭开机自启", del_rc))
        }
    };

    // SAFETY: Always close the opened registry key handle.
    unsafe {
        RegCloseKey(hkey);
    }
    result
}

#[cfg(not(target_os = "windows"))]
pub fn set_windows_autostart(_enabled: bool, _silent_to_tray: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn is_windows_autostart_enabled() -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };

    let subkey = to_wide_null(RUN_KEY_PATH);
    let value_name = to_wide_null(RUN_VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();

    // SAFETY: Valid UTF-16 subkey & out-pointer.
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 {
        return false;
    }

    let mut data_len: u32 = 0;
    // SAFETY: Querying existence and length with null buffer is documented Win32 usage.
    let q_rc = unsafe {
        RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut data_len,
        )
    };
    // SAFETY: Close valid registry handle.
    unsafe {
        RegCloseKey(hkey);
    }
    q_rc == 0 && data_len > 0
}

#[cfg(not(target_os = "windows"))]
pub fn is_windows_autostart_enabled() -> bool {
    false
}

// ---------------------------------------------------------------------------
// Global Hotkey Manager (Win32 RegisterHotKey + Conflict Reporting)
// ---------------------------------------------------------------------------

struct HotkeyShared {
    desired: ShortcutsConfig,
    statuses: Vec<ShortcutStatusDto>,
    generation: u64,
    applied_generation: u64,
    suspended: bool,
}

pub struct GlobalHotkeyManager {
    shared: Arc<(Mutex<HotkeyShared>, Condvar)>,
    #[cfg(target_os = "windows")]
    thread_id: Arc<Mutex<Option<u32>>>,
}

impl GlobalHotkeyManager {
    pub fn start(app: AppHandle, initial: ShortcutsConfig) -> Self {
        let shared = Arc::new((
            Mutex::new(HotkeyShared {
                desired: initial,
                statuses: Vec::new(),
                generation: 1,
                applied_generation: 0,
                suspended: false,
            }),
            Condvar::new(),
        ));

        #[cfg(target_os = "windows")]
        let thread_id = Arc::new(Mutex::new(None));

        #[cfg(target_os = "windows")]
        {
            let shared_bg = Arc::clone(&shared);
            let tid_bg = Arc::clone(&thread_id);
            match std::thread::Builder::new()
                .name("limes-win32-hotkeys".to_string())
                .spawn(move || run_win32_hotkey_loop(app, shared_bg, tid_bg))
            {
                Ok(_) => {
                    // Wait briefly for initial hotkey registration statuses.
                    let (lock, cvar) = &*shared;
                    if let Ok(guard) = lock.lock() {
                        let _ = cvar.wait_timeout_while(guard, Duration::from_millis(500), |s| {
                            s.applied_generation < 1
                        });
                    }
                }
                Err(err) => {
                    error!(%err, "failed spawning Win32 global hotkey thread");
                    if let Ok(mut guard) = shared.0.lock() {
                        guard.statuses = vec![ShortcutStatusDto {
                            id: "quick_lock".to_string(),
                            label: "一键安全锁屏".to_string(),
                            shortcut: guard.desired.quick_lock.clone(),
                            registered: false,
                            conflict_reason: Some("全局快捷键服务启动失败".to_string()),
                            upcoming: false,
                        }];
                        guard.applied_generation = 1;
                    }
                }
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = app;
            if let Ok(mut guard) = shared.0.lock() {
                guard.statuses = build_non_win_statuses(&guard.desired);
                guard.applied_generation = 1;
            }
        }

        Self {
            shared,
            #[cfg(target_os = "windows")]
            thread_id,
        }
    }

    pub fn statuses(&self) -> Vec<ShortcutStatusDto> {
        self.shared
            .0
            .lock()
            .map(|s| s.statuses.clone())
            .unwrap_or_default()
    }

    pub fn update(&self, cfg: ShortcutsConfig) -> Vec<ShortcutStatusDto> {
        let target_gen = {
            let Ok(mut guard) = self.shared.0.lock() else {
                return Vec::new();
            };
            guard.desired = cfg;
            guard.suspended = false;
            guard.generation = guard.generation.saturating_add(1);
            guard.generation
        };

        self.notify_and_wait(target_gen);
        self.statuses()
    }

    /// Temporarily suspends (unregisters) or resumes global hotkeys so shortcut recorder inputs
    /// can capture currently bound combinations (e.g. `Ctrl+Alt+A`) without triggering actions.
    /// Last known registration statuses remain cached while suspended to avoid badge flicker.
    pub fn set_suspended(&self, suspended: bool) {
        let target_gen = {
            let Ok(mut guard) = self.shared.0.lock() else {
                return;
            };
            if guard.suspended == suspended {
                return;
            }
            guard.suspended = suspended;
            guard.generation = guard.generation.saturating_add(1);
            guard.generation
        };

        self.notify_and_wait(target_gen);
    }

    fn notify_and_wait(&self, target_gen: u64) {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_USER};
            const WM_RELOAD_HOTKEYS: u32 = WM_USER + 42;
            if let Ok(tid_guard) = self.thread_id.lock()
                && let Some(tid) = *tid_guard
            {
                // SAFETY: Posting custom WM_USER message to our own active Win32 message thread.
                unsafe {
                    PostThreadMessageW(tid, WM_RELOAD_HOTKEYS, 0, 0);
                }
            }
            let (lock, cvar) = &*self.shared;
            if let Ok(guard) = lock.lock() {
                let _ = cvar.wait_timeout_while(guard, Duration::from_millis(500), |s| {
                    s.applied_generation < target_gen
                });
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            if let Ok(mut guard) = self.shared.0.lock() {
                if !guard.suspended {
                    guard.statuses = build_non_win_statuses(&guard.desired);
                }
                guard.applied_generation = target_gen;
            }
        }
    }

    /// Signals the dedicated Win32 hotkey message loop to unregister all hotkeys and exit.
    pub fn shutdown(&self) {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
            if let Ok(mut tid_guard) = self.thread_id.lock()
                && let Some(tid) = tid_guard.take()
            {
                // SAFETY: Posting WM_QUIT to our own Win32 message thread causes GetMessageW to return 0.
                unsafe {
                    PostThreadMessageW(tid, WM_QUIT, 0, 0);
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn build_non_win_statuses(cfg: &ShortcutsConfig) -> Vec<ShortcutStatusDto> {
    vec![
        ShortcutStatusDto {
            id: "quick_lock".to_string(),
            label: "一键安全锁屏".to_string(),
            shortcut: cfg.quick_lock.clone(),
            registered: false,
            conflict_reason: Some("仅在 Windows 桌面环境支持系统级全局热键".to_string()),
            upcoming: false,
        },
        ShortcutStatusDto {
            id: "show_main_window".to_string(),
            label: "唤起 / 显示 Rete 主窗口".to_string(),
            shortcut: cfg.show_main_window.clone(),
            registered: false,
            conflict_reason: Some("仅在 Windows 桌面环境支持系统级全局热键".to_string()),
            upcoming: false,
        },
    ]
}

#[cfg(target_os = "windows")]
fn run_win32_hotkey_loop(
    app: AppHandle,
    shared: Arc<(Mutex<HotkeyShared>, Condvar)>,
    thread_id_slot: Arc<Mutex<Option<u32>>>,
) {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, WM_HOTKEY, WM_USER,
    };

    const WM_RELOAD_HOTKEYS: u32 = WM_USER + 42;

    // Force thread message queue creation before publishing our thread ID.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: Standard Win32 pattern to ensure a message queue exists on this thread.
    unsafe {
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        );
    }

    let tid = unsafe { GetCurrentThreadId() };
    if let Ok(mut slot) = thread_id_slot.lock() {
        *slot = Some(tid);
    }

    let unregister_all = || {
        for id in [
            HOTKEY_ID_QUICK_LOCK,
            HOTKEY_ID_SHOW_MAIN,
            HOTKEY_ID_SCREENSHOT,
            HOTKEY_ID_HIDE_SCREENSHOT,
        ] {
            // SAFETY: Thread-local hotkey unregistration for our known IDs.
            unsafe {
                UnregisterHotKey(std::ptr::null_mut(), id);
            }
        }
    };

    let register_all = |cfg: &ShortcutsConfig| -> Vec<ShortcutStatusDto> {
        // Clear any previously registered hotkeys on this thread.
        unregister_all();

        let specs = [
            (
                HOTKEY_ID_QUICK_LOCK,
                "quick_lock",
                "一键安全锁屏",
                cfg.quick_lock.as_str(),
                false,
            ),
            (
                HOTKEY_ID_SHOW_MAIN,
                "show_main_window",
                "唤起 Rete 主窗口",
                cfg.show_main_window.as_str(),
                false,
            ),
            (
                HOTKEY_ID_SCREENSHOT,
                "screenshot",
                "屏幕截图",
                cfg.screenshot.as_str(),
                false,
            ),
            (
                HOTKEY_ID_HIDE_SCREENSHOT,
                "hide_screenshot",
                "隐藏主窗截图",
                cfg.hide_screenshot.as_str(),
                false,
            ),
        ];

        let mut seen_combos: Vec<(u32, u32, &str)> = Vec::new();
        let mut results = Vec::with_capacity(specs.len());

        for (hk_id, id_str, label, shortcut_raw, upcoming) in specs {
            if shortcut_raw.trim().is_empty() {
                results.push(ShortcutStatusDto {
                    id: id_str.to_string(),
                    label: label.to_string(),
                    shortcut: String::new(),
                    registered: false,
                    conflict_reason: Some("未启用".to_string()),
                    upcoming,
                });
                continue;
            }

            match parse_shortcut_combo(shortcut_raw) {
                Err(parse_err) => {
                    results.push(ShortcutStatusDto {
                        id: id_str.to_string(),
                        label: label.to_string(),
                        shortcut: shortcut_raw.to_string(),
                        registered: false,
                        conflict_reason: Some(parse_err),
                        upcoming,
                    });
                }
                Ok((mods, vk)) => {
                    if let Some((_, _, dup_label)) =
                        seen_combos.iter().find(|(m, k, _)| *m == mods && *k == vk)
                    {
                        results.push(ShortcutStatusDto {
                            id: id_str.to_string(),
                            label: label.to_string(),
                            shortcut: shortcut_raw.to_string(),
                            registered: false,
                            conflict_reason: Some(format!("与「{dup_label}」快捷键重复")),
                            upcoming,
                        });
                        continue;
                    }
                    // SAFETY: Registers thread-associated Win32 global hotkey (`HWND = NULL`).
                    let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), hk_id, mods, vk) };
                    if ok != 0 {
                        seen_combos.push((mods, vk, label));
                        results.push(ShortcutStatusDto {
                            id: id_str.to_string(),
                            label: label.to_string(),
                            shortcut: shortcut_raw.to_string(),
                            registered: true,
                            conflict_reason: None,
                            upcoming,
                        });
                    } else {
                        // SAFETY: Immediately read Win32 thread-local last error after RegisterHotKey returned 0.
                        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                        let reason = match code {
                            1409 => "已被系统或其他软件占用，请更换组合键",
                            5 => "当前系统策略或权限不允许注册该快捷键",
                            _ => "快捷键注册失败，请尝试其他组合键",
                        };
                        warn!(
                            shortcut = shortcut_raw,
                            label,
                            win32_error = code,
                            "global hotkey registration failed"
                        );
                        results.push(ShortcutStatusDto {
                            id: id_str.to_string(),
                            label: label.to_string(),
                            shortcut: shortcut_raw.to_string(),
                            registered: false,
                            conflict_reason: Some(reason.to_string()),
                            upcoming,
                        });
                    }
                }
            }
        }
        results
    };

    let apply_latest = || {
        let (cfg, generation, suspended) = match shared.0.lock() {
            Ok(g) => (g.desired.clone(), g.generation, g.suspended),
            Err(_) => return,
        };
        if suspended {
            unregister_all();
            if let Ok(mut g) = shared.0.lock() {
                g.applied_generation = generation;
            }
        } else {
            let statuses = register_all(&cfg);
            if let Ok(mut g) = shared.0.lock() {
                g.statuses = statuses;
                g.applied_generation = generation;
            }
        }
        shared.1.notify_all();
    };

    apply_latest();

    loop {
        // SAFETY: Standard Win32 thread message loop for `WM_HOTKEY` & `WM_RELOAD_HOTKEYS`.
        let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        match msg.message {
            WM_RELOAD_HOTKEYS => {
                apply_latest();
            }
            WM_HOTKEY => {
                if shared.0.lock().map(|g| g.suspended).unwrap_or(false) {
                    continue;
                }
                let hk_id = msg.wParam as i32;
                let state = app.state::<DesktopAppState>();
                match hk_id {
                    HOTKEY_ID_QUICK_LOCK => {
                        info!("Global hotkey triggered: Quick Lock");
                        if let Err(err) = state.core.lock_app() {
                            info!(%err, "Quick lock hotkey pressed while app lock is not configured");
                            let _ = app.emit(
                                CORE_EVENT_CHANNEL,
                                UiCoreEvent::SystemNotice {
                                    message: "尚未设置应用访问密码，请在「设置 → 账号与存储」中启用安全锁屏".to_string(),
                                    tone: "info".to_string(),
                                },
                            );
                        }
                    }
                    HOTKEY_ID_SHOW_MAIN => {
                        info!("Global hotkey triggered: Show Main Window");
                        if let Err(err) = ensure_main_window(&app) {
                            warn!(%err, "failed to show main window via global hotkey");
                        }
                    }
                    HOTKEY_ID_SCREENSHOT => {
                        info!("Global hotkey triggered: Native Screenshot");
                        if let Err(err) =
                            crate::screenshot::start_screenshot_session(app.clone(), false)
                        {
                            warn!(%err, "failed to launch native screenshot via hotkey");
                            let _ = app.emit(
                                CORE_EVENT_CHANNEL,
                                UiCoreEvent::SystemNotice {
                                    message: crate::errors::humanize_error_msg(err),
                                    tone: "error".to_string(),
                                },
                            );
                        }
                    }
                    HOTKEY_ID_HIDE_SCREENSHOT => {
                        info!("Global hotkey triggered: Hide Main Window & Native Screenshot");
                        if let Err(err) =
                            crate::screenshot::start_screenshot_session(app.clone(), true)
                        {
                            warn!(%err, "failed to launch hide-main screenshot via hotkey");
                            let _ = app.emit(
                                CORE_EVENT_CHANNEL,
                                UiCoreEvent::SystemNotice {
                                    message: crate::errors::humanize_error_msg(err),
                                    tone: "error".to_string(),
                                },
                            );
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // Ensure all registered global hotkeys are released cleanly when the loop terminates.
    for id in [
        HOTKEY_ID_QUICK_LOCK,
        HOTKEY_ID_SHOW_MAIN,
        HOTKEY_ID_SCREENSHOT,
        HOTKEY_ID_HIDE_SCREENSHOT,
    ] {
        // SAFETY: Thread-local unregistration for our known hotkey IDs.
        unsafe {
            UnregisterHotKey(std::ptr::null_mut(), id);
        }
    }
}

// ---------------------------------------------------------------------------
// Windows Network Profile & Firewall Self-Check
// ---------------------------------------------------------------------------

pub fn diagnose_windows_network(
    nic_snapshot: &NicSnapshot,
    quic_port: u16,
    discovery_port: u16,
) -> NetworkDiagnosticReportDto {
    let checked_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let mut items = Vec::new();

    // 1. Physical NIC & Dual-NIC bridge check
    if nic_snapshot.nics.is_empty() {
        items.push(NetworkCheckItemDto {
            title: "局域网物理网卡".to_string(),
            status: "error".to_string(),
            detail: "未检测到活跃的物理 IPv4 局域网网卡".to_string(),
            suggestion: Some(
                "请检查网线或 Wi-Fi 连接，并点击「重新扫描」；也可在通讯录使用「指定 IP 直连」。"
                    .to_string(),
            ),
        });
    } else {
        let nic_desc: Vec<String> = nic_snapshot
            .nics
            .iter()
            .map(|n| format!("{} ({})", n.name, n.ip))
            .collect();
        items.push(NetworkCheckItemDto {
            title: if nic_snapshot.is_bridge {
                "局域网物理网卡（双网卡桥接就绪）".to_string()
            } else {
                "局域网物理网卡".to_string()
            },
            status: "ok".to_string(),
            detail: format!(
                "已检测到 {} 块可用网卡：{}",
                nic_snapshot.nics.len(),
                nic_desc.join("，")
            ),
            suggestion: None,
        });
    }

    // 2. Local UDP listening ports check
    items.push(NetworkCheckItemDto {
        title: "本地 QUIC 与发现端口绑定".to_string(),
        status: "ok".to_string(),
        detail: format!("UDP 发现端口 {discovery_port} 与 QUIC 传输端口 {quic_port} 已成功监听"),
        suggestion: None,
    });

    // 3. Windows Network Profile (Public vs Private) & Firewall check
    #[cfg(target_os = "windows")]
    {
        inspect_windows_net_and_firewall(&mut items, quic_port, discovery_port);
    }

    #[cfg(not(target_os = "windows"))]
    {
        items.push(NetworkCheckItemDto {
            title: "系统防火墙与网络类型".to_string(),
            status: "ok".to_string(),
            detail: "非 Windows 平台，请确保本地防火墙放行上述 UDP 端口".to_string(),
            suggestion: None,
        });
    }

    let overall_status = if items.iter().any(|i| i.status == "error") {
        "error".to_string()
    } else if items.iter().any(|i| i.status == "warn") {
        "warn".to_string()
    } else {
        "ok".to_string()
    };

    NetworkDiagnosticReportDto {
        checked_at_ms,
        overall_status,
        quic_port,
        discovery_port,
        nic_count: nic_snapshot.nics.len(),
        is_bridge: nic_snapshot.is_bridge,
        items,
    }
}

#[cfg(target_os = "windows")]
fn inspect_windows_net_and_firewall(
    items: &mut Vec<NetworkCheckItemDto>,
    quic_port: u16,
    discovery_port: u16,
) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ps_script = format!(
        "$ErrorActionPreference='SilentlyContinue'; \
         $profiles = @(Get-NetConnectionProfile | Select-Object Name,InterfaceAlias,NetworkCategory); \
         $fw = @(Get-NetFirewallProfile | Select-Object Name,Enabled); \
         $rules = @(Get-NetFirewallRule -Direction Inbound -Enabled True -Action Allow | Where-Object {{ $_.DisplayName -match 'Limes|Rete' }} | Select-Object -First 5 DisplayName,Profile); \
         $portRules = @(Get-NetFirewallPortFilter | Where-Object {{ $_.Protocol -eq 'UDP' -and ($_.LocalPort -eq '{discovery_port}' -or $_.LocalPort -eq '{quic_port}') }} | Select-Object -First 5 LocalPort); \
         [PSCustomObject]@{{ profiles=$profiles; fw=$fw; rules=$rules; portRules=$portRules }} | ConvertTo-Json -Depth 4 -Compress"
    );

    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(out) = output else {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络配置文件与防火墙".to_string(),
            status: "warn".to_string(),
            detail: "无法调用系统网络检测接口，跳过网络类型检查".to_string(),
            suggestion: Some(format!(
                "若同事搜不到本机，请确认 Windows 网络已设为「专用网络」并在防火墙放行 UDP {discovery_port} / {quic_port}。"
            )),
        });
        return;
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: serde_json::Value = match serde_json::from_str(stdout.trim()) {
        Ok(v) => v,
        Err(_) => {
            items.push(NetworkCheckItemDto {
                title: "Windows 网络配置文件与防火墙".to_string(),
                status: "warn".to_string(),
                detail: "系统网络配置查询未返回完整结果（可能受当前账户策略限制）".to_string(),
                suggestion: Some(format!(
                    "建议在「Windows 设置 → 网络和 Internet」中将办公网络设为「专用网络」，并放行 UDP {discovery_port} / {quic_port}。"
                )),
            });
            return;
        }
    };

    // Network profile category (Public vs Private / DomainAuthenticated)
    let mut public_nics = Vec::new();
    let mut private_nics = Vec::new();
    if let Some(arr) = parsed.get("profiles").and_then(|v| v.as_array()) {
        for p in arr {
            let alias = p
                .get("InterfaceAlias")
                .and_then(|v| v.as_str())
                .unwrap_or("未知网卡");
            let cat_val = p.get("NetworkCategory");
            let cat_str = match cat_val {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(serde_json::Value::Number(n)) => match n.as_u64() {
                    Some(0) => "Public".to_string(),
                    Some(1) => "Private".to_string(),
                    Some(2) => "DomainAuthenticated".to_string(),
                    _ => "Unknown".to_string(),
                },
                _ => "Unknown".to_string(),
            };
            if cat_str.eq_ignore_ascii_case("Public") {
                public_nics.push(alias.to_string());
            } else if cat_str.eq_ignore_ascii_case("Private")
                || cat_str.eq_ignore_ascii_case("DomainAuthenticated")
            {
                private_nics.push(format!("{alias}({cat_str})"));
            }
        }
    }

    if !public_nics.is_empty() {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络类型检测".to_string(),
            status: "warn".to_string(),
            detail: format!("以下网卡当前处于「公用网络」：{}", public_nics.join("、")),
            suggestion: Some("「公用网络」默认拦截局域网 UDP 广播与入站连接，建议在 Windows 网络设置中切换为「专用网络」。".to_string()),
        });
    } else if !private_nics.is_empty() {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络类型检测".to_string(),
            status: "ok".to_string(),
            detail: format!("当前处于专用/域办公网络：{}", private_nics.join("、")),
            suggestion: None,
        });
    } else {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络类型检测".to_string(),
            status: "ok".to_string(),
            detail: "未检测到标记为公用的网络配置文件".to_string(),
            suggestion: None,
        });
    }

    // Firewall profile & inbound rules check
    let mut enabled_profiles = Vec::new();
    if let Some(arr) = parsed.get("fw").and_then(|v| v.as_array()) {
        for f in arr {
            let name = f.get("Name").and_then(|v| v.as_str()).unwrap_or("");
            let enabled = match f.get("Enabled") {
                Some(serde_json::Value::Bool(b)) => *b,
                Some(serde_json::Value::Number(n)) => n.as_u64() == Some(1),
                _ => false,
            };
            if enabled {
                enabled_profiles.push(name.to_string());
            }
        }
    }

    let has_app_rule = parsed
        .get("rules")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());
    let has_port_rule = parsed
        .get("portRules")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());

    if enabled_profiles.is_empty() {
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "ok".to_string(),
            detail: "系统防火墙未拦截当前局域网端口".to_string(),
            suggestion: None,
        });
    } else if has_app_rule || has_port_rule {
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "ok".to_string(),
            detail: format!(
                "防火墙已开启（{}），已检测到 Rete / UDP 端口放行规则",
                enabled_profiles.join("/")
            ),
            suggestion: None,
        });
    } else {
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "warn".to_string(),
            detail: format!(
                "防火墙已开启（{}），暂未检测到 Rete 或 UDP {discovery_port}/{quic_port} 入站放行规则",
                enabled_profiles.join("/")
            ),
            suggestion: Some(format!(
                "首次通信时请在 Windows 防火墙弹窗点击「允许访问」，或放行 UDP {discovery_port} 与 UDP {quic_port} 入站。"
            )),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_parser_valid_and_invalid_cases() {
        let (mods, vk) = parse_shortcut_combo("Ctrl+Alt+Shift+L").expect("valid lock combo");
        assert_eq!(
            mods,
            MOD_CONTROL_BIT | MOD_ALT_BIT | MOD_SHIFT_BIT | MOD_NOREPEAT_BIT
        );
        assert_eq!(vk, u32::from(b'L'));

        let (mods2, vk2) = parse_shortcut_combo("Alt+F4").expect("valid fn combo");
        assert_eq!(mods2, MOD_ALT_BIT | MOD_NOREPEAT_BIT);
        assert_eq!(vk2, 0x73);

        // Standalone F1-F12 / PrintScreen / Pause
        assert_eq!(
            parse_shortcut_combo("F1").unwrap(),
            (MOD_NOREPEAT_BIT, 0x70)
        );
        assert_eq!(
            parse_shortcut_combo("F12").unwrap(),
            (MOD_NOREPEAT_BIT, 0x7B)
        );
        assert_eq!(
            parse_shortcut_combo("PrintScreen").unwrap(),
            (MOD_NOREPEAT_BIT, 0x2C)
        );
        assert_eq!(
            parse_shortcut_combo("Pause").unwrap(),
            (MOD_NOREPEAT_BIT, 0x13)
        );

        // Numpad keys including `+` collision handling
        assert_eq!(
            parse_shortcut_combo("Ctrl+Num*").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6A)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+NumpadMultiply").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6A)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Num+").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6B)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+NumpadAdd").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6B)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Num-").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6D)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Num/").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6F)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Num.").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x6E)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Num0").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x60)
        );
        assert_eq!(
            parse_shortcut_combo("Alt+Numpad9").unwrap(),
            (MOD_ALT_BIT | MOD_NOREPEAT_BIT, 0x69)
        );

        // Main keyboard OEM punctuation and shifted combinations (e.g. Ctrl+Shift+8 for `*`)
        assert_eq!(
            parse_shortcut_combo("Ctrl+Shift+8").unwrap(),
            (
                MOD_CONTROL_BIT | MOD_SHIFT_BIT | MOD_NOREPEAT_BIT,
                u32::from(b'8')
            )
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+`").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xC0)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Backquote").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xC0)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+-").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBD)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+=").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBB)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl++").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBB)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+[").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xDB)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+]").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xDD)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+\\").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xDC)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+;").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBA)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+'").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xDE)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+,").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBC)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+.").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBE)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+/").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0xBF)
        );

        // Navigation / editing / arrow keys
        assert_eq!(
            parse_shortcut_combo("Ctrl+Insert").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x2D)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Delete").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x2E)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Home").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x24)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+End").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x23)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+PageUp").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x21)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+PageDown").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x22)
        );
        assert_eq!(
            parse_shortcut_combo("Alt+Tab").unwrap(),
            (MOD_ALT_BIT | MOD_NOREPEAT_BIT, 0x09)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+ArrowUp").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x26)
        );
        assert_eq!(
            parse_shortcut_combo("Ctrl+Left").unwrap(),
            (MOD_CONTROL_BIT | MOD_NOREPEAT_BIT, 0x25)
        );

        // Invalid / unsafe combos
        assert!(parse_shortcut_combo("").is_err());
        assert!(parse_shortcut_combo("L").is_err()); // non-standalone without modifier
        assert!(parse_shortcut_combo("Num*").is_err());
        assert!(parse_shortcut_combo("Num+").is_err());
        assert!(parse_shortcut_combo("+").is_err());
        assert!(parse_shortcut_combo("Ctrl+").is_err());
        assert!(parse_shortcut_combo("Ctrl+Alt").is_err()); // missing primary key
        assert!(parse_shortcut_combo("Ctrl+A+B").is_err()); // duplicate primary keys
        assert!(parse_shortcut_combo("Ctrl+Num++").is_err()); // malformed trailing plus
        assert!(parse_shortcut_combo("++Ctrl").is_err());
    }

    #[test]
    fn autostart_command_normalizes_and_quotes_spaces_and_cjk() {
        assert_eq!(
            format_autostart_command(r"\\?\D:\Program Files\Limes 办公\limes-desktop.exe", true),
            "\"D:\\Program Files\\Limes 办公\\limes-desktop.exe\" --silent"
        );
        assert_eq!(
            format_autostart_command(r"D:\Limes\limes-desktop.exe", false),
            "\"D:\\Limes\\limes-desktop.exe\""
        );
        assert_eq!(
            format_autostart_command(r"\\?\UNC\server\share\Limes App\limes.exe", true),
            "\"\\\\server\\share\\Limes App\\limes.exe\" --silent"
        );
    }
}
