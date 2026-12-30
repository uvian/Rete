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
use tracing::{debug, error, info, warn};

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkProfileDto {
    pub interface_index: u32,
    pub interface_alias: String,
    pub profile_name: String,
    /// `"Public"` | `"Private"` | `"DomainAuthenticated"`
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDiagnosticReportDto {
    pub checked_at_ms: i64,
    pub overall_status: String, // "ok" | "warn" | "error"
    pub quic_port: u16,
    pub discovery_port: u16,
    pub nic_count: usize,
    pub is_bridge: bool,
    pub network_profiles: Vec<NetworkProfileDto>,
    pub items: Vec<NetworkCheckItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElevatedActionResultDto {
    pub ok: bool,
    /// `"ok"` | `"cancelled"` | `"gpo_blocked"` | `"domain_readonly"` | `"unsupported"` | `"error"`
    pub code: String,
    pub message: String,
    pub method: Option<String>,
}

/// Hard safety bound for user-confirmed OS clock adjustments (±10 years in milliseconds).
pub const MAX_CLOCK_OFFSET_ABS_MS: i64 = 10 * 365 * 86_400_000i64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowsClockStatusDto {
    pub os_source_kind: lm_proto::ClockSourceKind,
    pub is_domain_joined: bool,
    pub source_label: String,
    pub raw_summary: String,
    pub checked_at_ms: i64,
}

/// Cross-platform UTC calendar parts matching Win32 `SYSTEMTIME` field layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtcSystemTimeParts {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

/// Converts a Unix epoch timestamp in milliseconds to UTC calendar fields compatible with Win32
/// `SetSystemTime`, strictly restricting years to `2020..=2100`.
pub fn unix_ms_to_systemtime(unix_ms: i64) -> Result<UtcSystemTimeParts, String> {
    if unix_ms < 0 {
        return Err("目标时间早于 Unix 纪元，已拒绝校时。".to_string());
    }
    let ms_i128 = i128::from(unix_ms);
    let days = ms_i128.div_euclid(86_400_000);
    let ms_of_day = ms_i128.rem_euclid(86_400_000);

    let hour = (ms_of_day / 3_600_000) as u16;
    let minute = ((ms_of_day % 3_600_000) / 60_000) as u16;
    let second = ((ms_of_day % 60_000) / 1_000) as u16;
    let milliseconds = (ms_of_day % 1_000) as u16;
    // 1970-01-01 was Thursday (4), matching Win32 wDayOfWeek (Sunday=0 .. Saturday=6).
    let day_of_week = (days + 4).rem_euclid(7) as u16;

    // Howard Hinnant's civil_from_days algorithm (exact proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i128 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u16;
    let year = if month <= 2 { y + 1 } else { y };

    if !(2020..=2100).contains(&year) {
        return Err(format!(
            "计算出的目标年份 {year} 超出安全范围（2020–2100），已拒绝修改系统时间。"
        ));
    }

    Ok(UtcSystemTimeParts {
        year: year as u16,
        month,
        day_of_week,
        day,
        hour,
        minute,
        second,
        milliseconds,
    })
}

/// Parses localized English or Simplified Chinese `w32tm /query /status` output into
/// `(os_source_kind, is_domain_joined, summary)`. Pure offline parsing with no network access.
pub fn parse_w32tm_status_output(output: &str) -> (lm_proto::ClockSourceKind, bool, String) {
    let mut source_value: Option<String> = None;
    let mut leap_unsynced = false;
    let mut stratum_zero = false;
    let mut is_domain_joined = false;

    for raw_line in output.lines() {
        let line = raw_line.trim().trim_start_matches('\u{FEFF}');
        if line.is_empty() {
            continue;
        }
        let lower_line = line.to_ascii_lowercase();
        if lower_line.contains("nt5ds")
            || lower_line.contains("domain hierarchy")
            || line.contains("域层次结构")
            || line.contains("域层级")
        {
            is_domain_joined = true;
        }

        let Some((key_raw, val_raw)) = line.split_once(':').or_else(|| line.split_once('：'))
        else {
            continue;
        };
        let key = key_raw.trim();
        let key_lower = key.to_ascii_lowercase();
        let val = val_raw.trim();
        let val_lower = val.to_ascii_lowercase();

        if matches!(key_lower.as_str(), "source" | "源" | "来源" | "时间源") {
            source_value = Some(val.to_string());
        } else if key_lower.contains("leap")
            || key.contains("跃点指示")
            || key.contains("闰指示")
            || key.contains("跳跃指示")
        {
            if val_lower.starts_with('3')
                || val_lower.contains("not synchronized")
                || val_lower.contains("unsynchronized")
                || val.contains("未同步")
            {
                leap_unsynced = true;
            }
        } else if key_lower == "stratum" || key == "层次" || key == "层级" || key == "层" {
            let first_token = val
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap_or("");
            if first_token == "0" || val_lower.contains("unspecified") || val.contains("未指定")
            {
                stratum_zero = true;
            }
        }
    }

    let Some(src) = source_value else {
        let fallback = if output.trim().is_empty() {
            "未获取到 w32tm 状态输出，按本地 CMOS 时钟处理".to_string()
        } else {
            "未识别到时间源字段，按本地 CMOS 时钟处理".to_string()
        };
        return (
            lm_proto::ClockSourceKind::LocalCmos,
            is_domain_joined,
            fallback,
        );
    };

    let src_lower = src.to_ascii_lowercase();
    if src_lower.contains("nt5ds") || src_lower.contains("domain") || src.contains("域控") {
        is_domain_joined = true;
    }

    let is_local_cmos_name = src.trim().is_empty()
        || src_lower.contains("local cmos")
        || src_lower.contains("cmos clock")
        || src_lower.contains("free-running")
        || src_lower.contains("free running")
        || src.contains("本地 CMOS")
        || src.contains("本地 cmos")
        || src.contains("自由运行");

    if is_local_cmos_name {
        return (
            lm_proto::ClockSourceKind::LocalCmos,
            is_domain_joined,
            format!("时间源：{src}"),
        );
    }

    if leap_unsynced || stratum_zero {
        return (
            lm_proto::ClockSourceKind::LocalCmos,
            is_domain_joined,
            format!("时间源：{src}（当前未同步）"),
        );
    }

    let kind = lm_proto::ClockSourceKind::ExternalNtp;
    let summary = if is_domain_joined {
        format!("时间源：{src}（AD 域 NT5DS 同步）")
    } else {
        format!("时间源：{src}")
    };
    (kind, is_domain_joined, summary)
}

#[cfg(target_os = "windows")]
fn system_w32tm_exe() -> std::path::PathBuf {
    let root =
        std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    let full = std::path::PathBuf::from(root)
        .join("System32")
        .join("w32tm.exe");
    if full.is_file() {
        full
    } else {
        std::path::PathBuf::from("w32tm.exe")
    }
}

#[cfg(target_os = "windows")]
fn is_env_domain_joined() -> bool {
    std::env::var("USERDNSDOMAIN")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Non-admin, strictly offline local Windows time service inspection via `w32tm /query /status`.
#[cfg(target_os = "windows")]
pub fn inspect_windows_clock_status() -> WindowsClockStatusDto {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let checked_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let env_domain = is_env_domain_joined();

    let raw_out = std::process::Command::new(system_w32tm_exe())
        .args(["/query", "/status"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let (ok, text) = match raw_out {
        Ok(out) => {
            let stdout_utf8 = std::str::from_utf8(&out.stdout).ok();
            let stderr_utf8 = std::str::from_utf8(&out.stderr).ok();
            if let (Some(so), Some(se)) = (stdout_utf8, stderr_utf8) {
                (out.status.success(), format!("{so}\n{se}"))
            } else {
                // Non-UTF-8 console output (e.g. Simplified Chinese CP936): re-query via UTF-8
                // PowerShell pipe without spawning any visible window or external request.
                let ps_out = std::process::Command::new(system_powershell_exe())
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; & (Join-Path $env:SystemRoot 'System32\\w32tm.exe') /query /status",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
                match ps_out {
                    Ok(p) => (
                        p.status.success(),
                        format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&p.stdout),
                            String::from_utf8_lossy(&p.stderr)
                        ),
                    ),
                    Err(_) => (
                        out.status.success(),
                        format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&out.stdout),
                            String::from_utf8_lossy(&out.stderr)
                        ),
                    ),
                }
            }
        }
        Err(_) => {
            return WindowsClockStatusDto {
                os_source_kind: lm_proto::ClockSourceKind::LocalCmos,
                is_domain_joined: env_domain,
                source_label: "本地 CMOS 时钟".to_string(),
                raw_summary: "无法调用系统 w32tm.exe，按本地 CMOS 时钟处理".to_string(),
                checked_at_ms,
            };
        }
    };

    if !ok {
        let lower = text.to_ascii_lowercase();
        let summary = if lower.contains("0x80070426")
            || lower.contains("has not been started")
            || text.contains("尚未启动")
        {
            "Windows 时间服务（W32Time）未运行，当前按本地 CMOS 时钟处理".to_string()
        } else {
            "Windows 时间服务暂不可用，当前按本地 CMOS 时钟处理".to_string()
        };
        return WindowsClockStatusDto {
            os_source_kind: lm_proto::ClockSourceKind::LocalCmos,
            is_domain_joined: env_domain,
            source_label: "本地 CMOS 时钟".to_string(),
            raw_summary: summary,
            checked_at_ms,
        };
    }

    let (os_source_kind, w32tm_domain, raw_summary) = parse_w32tm_status_output(&text);
    let is_domain_joined = w32tm_domain || env_domain;
    let source_label = match os_source_kind {
        lm_proto::ClockSourceKind::ExternalNtp if is_domain_joined => {
            "AD 域控 / NTP 同步".to_string()
        }
        lm_proto::ClockSourceKind::ExternalNtp => "系统 NTP 同步".to_string(),
        _ => "本地 CMOS 时钟".to_string(),
    };

    WindowsClockStatusDto {
        os_source_kind,
        is_domain_joined,
        source_label,
        raw_summary,
        checked_at_ms,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn inspect_windows_clock_status() -> WindowsClockStatusDto {
    let checked_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    WindowsClockStatusDto {
        os_source_kind: lm_proto::ClockSourceKind::LocalCmos,
        is_domain_joined: false,
        source_label: "本地 CMOS 时钟".to_string(),
        raw_summary: "当前非 Windows 系统，默认按本地时钟处理".to_string(),
        checked_at_ms,
    }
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

/// Computes Win32 `FlashWindowEx` `(dwFlags, uCount)` parameters from intent and real-time
/// foreground state. `flash = Some(false)` stops flashing, `flash = Some(true)` flashes
/// 5 times (`FLASHW_ALL`) so Windows holds the orange taskbar highlight steady when
/// backgrounded/minimized or briefly pulses when already foregrounded, and `flash = None`
/// runs a short non-sticky preview flash.
#[cfg(any(target_os = "windows", test))]
fn resolve_flash_window_params(
    flash: Option<bool>,
    is_foreground: bool,
    flag_stop: u32,
    flag_all: u32,
    _flag_timernofg: u32,
) -> (u32, u32) {
    match flash {
        Some(false) => (flag_stop, 0),
        Some(true) if !is_foreground => (flag_all, 5),
        Some(true) | None => (flag_all, 3),
    }
}

#[cfg(target_os = "windows")]
fn dispatch_flash_window_ex(
    window: &tauri::WebviewWindow,
    action: &'static str,
    flash: Option<bool>,
) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FLASHW_ALL, FLASHW_STOP, FLASHW_TIMERNOFG, FLASHWINFO, FlashWindowEx, GetForegroundWindow,
        IsIconic, IsWindowVisible,
    };

    let win = window.clone();
    if let Err(err) = window.run_on_main_thread(move || {
        let Ok(hwnd) = win.hwnd() else {
            return;
        };
        let hwnd_raw: HWND = hwnd.0 as _;
        // SAFETY: `hwnd_raw` is queried from the live `WebviewWindow` on its owning UI thread,
        // and these Win32 calls inspect window state without writing to any caller buffers.
        let is_foreground = unsafe {
            IsWindowVisible(hwnd_raw) != 0
                && IsIconic(hwnd_raw) == 0
                && GetForegroundWindow() == hwnd_raw
        };
        let (flags, count) = resolve_flash_window_params(
            flash,
            is_foreground,
            FLASHW_STOP,
            FLASHW_ALL,
            FLASHW_TIMERNOFG,
        );

        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: hwnd_raw,
            dwFlags: flags,
            uCount: count,
            dwTimeout: 0,
        };

        // SAFETY: `info.cbSize` is initialized to the exact struct size and `hwnd_raw` is a valid
        // live window handle accessed on its owning UI thread.
        let prev_state = unsafe { FlashWindowEx(&info) } != 0;
        debug!(
            action,
            flags, count, is_foreground, prev_state, "FlashWindowEx executed on main thread"
        );
    }) {
        warn!(%err, action, "failed dispatching FlashWindowEx onto main thread");
    }
}

#[cfg(target_os = "windows")]
pub fn flash_window_taskbar(window: &tauri::WebviewWindow, flash: bool) {
    let action = if flash { "start" } else { "stop" };
    dispatch_flash_window_ex(window, action, Some(flash));
}

/// Triggers a short non-sticky taskbar flash so clicking "测试提醒" in Settings visibly
/// flashes orange even when the main window is currently focused.
#[cfg(target_os = "windows")]
pub fn flash_window_taskbar_preview(window: &tauri::WebviewWindow) {
    dispatch_flash_window_ex(window, "preview", None);
}

#[cfg(not(target_os = "windows"))]
pub fn flash_window_taskbar(_window: &tauri::WebviewWindow, _flash: bool) {}

#[cfg(not(target_os = "windows"))]
pub fn flash_window_taskbar_preview(_window: &tauri::WebviewWindow) {}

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
// Windows Network Profile & Firewall Self-Check / One-Click UAC Configuration
// ---------------------------------------------------------------------------

pub const FW_PROFILE_DOMAIN: u32 = 1;
pub const FW_PROFILE_PRIVATE: u32 = 2;
pub const FW_PROFILE_PUBLIC: u32 = 4;
pub const FW_PROFILE_ALL: u32 = FW_PROFILE_DOMAIN | FW_PROFILE_PRIVATE | FW_PROFILE_PUBLIC;

pub const FW_RULE_NAME_APP: &str = "Limes LAN App (Inbound)";
pub const FW_RULE_NAME_DISCOVERY: &str = "Limes LAN Discovery (UDP)";
pub const FW_RULE_NAME_QUIC: &str = "Limes LAN QUIC (UDP)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallRuleSnapshot {
    pub name: String,
    pub enabled: bool,
    pub is_inbound: bool,
    pub is_allow: bool,
    pub is_block: bool,
    pub profiles_mask: u32,
    pub is_udp_or_any: bool,
    pub local_ports: String,
    pub application_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallCoverageReport {
    pub active_enabled_profiles: Vec<u32>,
    pub covered_profiles: Vec<u32>,
    pub uncovered_profiles: Vec<u32>,
    pub blocked_profiles: Vec<u32>,
    pub stale_exe_rule_count: usize,
}

fn normalize_exe_for_compare(raw: &str) -> String {
    crate::commands::normalize_windows_shell_path_str(raw).to_ascii_lowercase()
}

pub fn category_label_zh(category: &str) -> &'static str {
    match category {
        "Public" => "公用网络",
        "Private" => "专用网络",
        "DomainAuthenticated" => "域网络",
        _ => "未知网络",
    }
}

pub fn profile_bit_label_zh(bit: u32) -> &'static str {
    match bit {
        FW_PROFILE_DOMAIN => "域网络",
        FW_PROFILE_PRIVATE => "专用网络",
        FW_PROFILE_PUBLIC => "公用网络",
        _ => "未知配置文件",
    }
}

pub fn category_to_fw_profile_bit(category: &str) -> Option<u32> {
    match category {
        "DomainAuthenticated" => Some(FW_PROFILE_DOMAIN),
        "Private" => Some(FW_PROFILE_PRIVATE),
        "Public" => Some(FW_PROFILE_PUBLIC),
        _ => None,
    }
}

pub fn parse_network_category(val: &serde_json::Value) -> Option<&'static str> {
    match val {
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "public" | "0" => Some("Public"),
            "private" | "1" => Some("Private"),
            "domainauthenticated" | "domain" | "2" => Some("DomainAuthenticated"),
            _ => None,
        },
        serde_json::Value::Number(n) => match n.as_u64() {
            Some(0) => Some("Public"),
            Some(1) => Some("Private"),
            Some(2) => Some("DomainAuthenticated"),
            _ => None,
        },
        _ => None,
    }
}

fn parse_u32_field(val: Option<&serde_json::Value>) -> Option<u32> {
    match val? {
        serde_json::Value::Number(n) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        serde_json::Value::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

fn parse_bool_field(val: Option<&serde_json::Value>) -> bool {
    match val {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Number(n)) => n.as_i64() == Some(1),
        Some(serde_json::Value::String(s)) => {
            matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        }
        _ => false,
    }
}

/// Parses `Get-NetConnectionProfile` JSON (array or single object) into deduplicated DTOs.
pub fn parse_network_profiles(val: &serde_json::Value) -> Vec<NetworkProfileDto> {
    let items: Vec<&serde_json::Value> = match val {
        serde_json::Value::Array(arr) => arr.iter().collect(),
        serde_json::Value::Object(_) => vec![val],
        _ => return Vec::new(),
    };

    let mut out: Vec<NetworkProfileDto> = Vec::new();
    for p in items {
        let Some(interface_index) = parse_u32_field(p.get("InterfaceIndex")) else {
            continue;
        };
        if interface_index == 0 {
            continue;
        }
        let Some(category) = p.get("NetworkCategory").and_then(parse_network_category) else {
            continue;
        };
        let interface_alias = p
            .get("InterfaceAlias")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未知网卡")
            .to_string();
        let profile_name = p
            .get("Name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&interface_alias)
            .to_string();

        if let Some(existing) = out
            .iter_mut()
            .find(|item| item.interface_index == interface_index)
        {
            // Keep DomainAuthenticated if any duplicate entry reports it (fail-closed).
            if category == "DomainAuthenticated" {
                existing.category = category.to_string();
            }
            continue;
        }
        out.push(NetworkProfileDto {
            interface_index,
            interface_alias,
            profile_name,
            category: category.to_string(),
        });
    }
    out
}

/// Parses `HNetCfg.FwPolicy2` `NET_FW_PROFILE2_*` bitmask (`0x7FFF_FFFF` = All) or string names.
pub fn parse_fw_rule_profiles_mask(val: &serde_json::Value) -> u32 {
    match val {
        serde_json::Value::Number(n) => {
            let raw = n
                .as_i64()
                .map(|v| v as u32)
                .or_else(|| n.as_u64().map(|v| v as u32))
                .unwrap_or(0);
            if raw == 0x7FFF_FFFF {
                FW_PROFILE_ALL
            } else {
                raw & FW_PROFILE_ALL
            }
        }
        serde_json::Value::String(s) => {
            let mut mask = 0u32;
            for token in s.split(|c: char| c == ',' || c == ';' || c.is_ascii_whitespace()) {
                match token.trim().to_ascii_lowercase().as_str() {
                    "" => {}
                    "any" | "all" => return FW_PROFILE_ALL,
                    "domain" | "domainauthenticated" => mask |= FW_PROFILE_DOMAIN,
                    "private" => mask |= FW_PROFILE_PRIVATE,
                    "public" => mask |= FW_PROFILE_PUBLIC,
                    _ => {}
                }
            }
            mask
        }
        _ => 0,
    }
}

/// Parses `HNetCfg.FwPolicy2` `Direction` (`1` = Inbound, `2` = Outbound) or string form.
pub fn parse_fw_direction_is_inbound(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Number(n) => n.as_i64() == Some(1),
        serde_json::Value::String(s) => {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "1" | "in" | "inbound"
            )
        }
        _ => false,
    }
}

/// Parses `HNetCfg.FwPolicy2` `Action` (`1` = Allow, `0` = Block) or string form.
/// Returns `(is_allow, is_block)`.
pub fn parse_fw_action(val: &serde_json::Value) -> (bool, bool) {
    match val {
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(1) => (true, false),
            Some(0) => (false, true),
            _ => (false, false),
        },
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "allow" | "1" => (true, false),
            "block" | "0" => (false, true),
            _ => (false, false),
        },
        _ => (false, false),
    }
}

/// Parses `HNetCfg.FwPolicy2` `Protocol` (`17` = UDP, `256` = ANY) or string form.
pub fn parse_fw_protocol_allows_udp(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Number(n) => matches!(n.as_i64(), Some(17) | Some(256)),
        serde_json::Value::String(s) => {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "udp" | "any" | "17" | "256"
            )
        }
        _ => false,
    }
}

/// Checks whether a firewall rule's `LocalPorts` specification covers `target_port`.
/// Set `allow_wildcard` to `false` for rules without an `ApplicationName` so UWP/AppContainer
/// rules (which expose empty `ApplicationName` and empty `LocalPorts`) never trigger false positives.
pub fn local_ports_covers(local_ports: &str, target_port: u16, allow_wildcard: bool) -> bool {
    let trimmed = local_ports.trim();
    if trimmed.is_empty() || trimmed == "*" || trimmed.eq_ignore_ascii_case("any") {
        return allow_wildcard;
    }

    for token in trimmed.split(',') {
        let part = token.trim();
        if part.is_empty() {
            continue;
        }
        if part == "*" || part.eq_ignore_ascii_case("any") {
            if allow_wildcard {
                return true;
            }
            continue;
        }
        if let Some((start_s, end_s)) = part.split_once('-') {
            if let (Ok(start), Ok(end)) =
                (start_s.trim().parse::<u16>(), end_s.trim().parse::<u16>())
                && start <= target_port
                && target_port <= end
            {
                return true;
            }
        } else if let Ok(p) = part.parse::<u16>()
            && p == target_port
        {
            return true;
        }
    }
    false
}

pub fn parse_firewall_rules(val: &serde_json::Value) -> Vec<FirewallRuleSnapshot> {
    let items: Vec<&serde_json::Value> = match val {
        serde_json::Value::Array(arr) => arr.iter().collect(),
        serde_json::Value::Object(_) => vec![val],
        _ => return Vec::new(),
    };

    items
        .into_iter()
        .map(|r| {
            let name = r
                .get("Name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let enabled = parse_bool_field(r.get("Enabled"));
            let is_inbound = r
                .get("Direction")
                .is_some_and(parse_fw_direction_is_inbound);
            let (is_allow, is_block) = r
                .get("Action")
                .map(parse_fw_action)
                .unwrap_or((false, false));
            let profiles_mask = r
                .get("Profiles")
                .map(parse_fw_rule_profiles_mask)
                .unwrap_or(0);
            let is_udp_or_any = r.get("Protocol").is_some_and(parse_fw_protocol_allows_udp);
            let local_ports = r
                .get("LocalPorts")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let application_name = r
                .get("ApplicationName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            FirewallRuleSnapshot {
                name,
                enabled,
                is_inbound,
                is_allow,
                is_block,
                profiles_mask,
                is_udp_or_any,
                local_ports,
                application_name,
            }
        })
        .collect()
}

fn rule_applies_to_port(
    rule: &FirewallRuleSnapshot,
    profile_bit: u32,
    exe_norm: &str,
    port: u16,
) -> bool {
    if !rule.enabled || !rule.is_inbound || (rule.profiles_mask & profile_bit) == 0 {
        return false;
    }
    if !rule.is_udp_or_any {
        return false;
    }
    let app_norm = rule
        .application_name
        .as_deref()
        .map(normalize_exe_for_compare)
        .filter(|s| !s.is_empty() && s != "*" && s != "any");
    if let Some(app) = app_norm {
        return !exe_norm.is_empty()
            && app == exe_norm
            && local_ports_covers(&rule.local_ports, port, true);
    }
    // Port-only rule (no ApplicationName): require explicit port/range match so UWP/AppContainer
    // rules (empty ApplicationName, Protocol=ANY, empty LocalPorts) never count as covering Limes.
    local_ports_covers(&rule.local_ports, port, false)
}

/// Evaluates whether active, firewall-enabled profiles are actually covered by valid
/// `Enabled=True`, `Direction=Inbound`, `Action=Allow` rules matching `current_exe` or UDP ports.
pub fn evaluate_firewall_coverage(
    active_mask: u32,
    fw_enabled_mask: u32,
    rules: &[FirewallRuleSnapshot],
    current_exe: &str,
    discovery_port: u16,
    quic_port: u16,
) -> FirewallCoverageReport {
    let exe_norm = normalize_exe_for_compare(current_exe);
    let mut active_enabled_profiles = Vec::new();
    let mut covered_profiles = Vec::new();
    let mut uncovered_profiles = Vec::new();
    let mut blocked_profiles = Vec::new();

    for bit in [FW_PROFILE_DOMAIN, FW_PROFILE_PRIVATE, FW_PROFILE_PUBLIC] {
        if (active_mask & bit) == 0 || (fw_enabled_mask & bit) == 0 {
            continue;
        }
        active_enabled_profiles.push(bit);

        let blocked = rules.iter().any(|r| {
            r.is_block
                && (rule_applies_to_port(r, bit, &exe_norm, discovery_port)
                    || rule_applies_to_port(r, bit, &exe_norm, quic_port))
        });
        if blocked {
            blocked_profiles.push(bit);
            uncovered_profiles.push(bit);
            continue;
        }

        let disc_allowed = rules
            .iter()
            .any(|r| r.is_allow && rule_applies_to_port(r, bit, &exe_norm, discovery_port));
        let quic_allowed = rules
            .iter()
            .any(|r| r.is_allow && rule_applies_to_port(r, bit, &exe_norm, quic_port));

        if disc_allowed && quic_allowed {
            covered_profiles.push(bit);
        } else {
            uncovered_profiles.push(bit);
        }
    }

    let stale_exe_rule_count = rules
        .iter()
        .filter(|r| {
            if !r.enabled || !r.is_inbound || !r.is_allow {
                return false;
            }
            let lower_name = r.name.to_ascii_lowercase();
            if !lower_name.contains("limes") && !lower_name.contains("rete") {
                return false;
            }
            let Some(app) = r.application_name.as_deref() else {
                return false;
            };
            let app_norm = normalize_exe_for_compare(app);
            !app_norm.is_empty() && app_norm != "*" && app_norm != "any" && app_norm != exe_norm
        })
        .count();

    FirewallCoverageReport {
        active_enabled_profiles,
        covered_profiles,
        uncovered_profiles,
        blocked_profiles,
        stale_exe_rule_count,
    }
}

pub fn firewall_profile_arg(include_public: bool) -> &'static str {
    if include_public {
        "any"
    } else {
        "private,domain"
    }
}

pub struct NetshFirewallPlan {
    pub delete_cmds: Vec<Vec<String>>,
    pub add_cmds: Vec<Vec<String>>,
}

/// Builds idempotent `netsh.exe` argument lists (`delete_cmds` then `add_cmds`).
/// Fixed ASCII rule names guarantee zero code-page corruption and zero rule accumulation.
pub fn build_netsh_firewall_commands(
    exe_path: &str,
    discovery_port: u16,
    quic_port: u16,
    include_public: bool,
) -> Result<NetshFirewallPlan, String> {
    let normalized_exe =
        crate::commands::normalize_windows_shell_path_str(exe_path).replace('"', "");
    if normalized_exe.is_empty() {
        return Err("无法获取当前程序路径，已取消配置防火墙规则".to_string());
    }
    if discovery_port == 0 || quic_port == 0 {
        return Err("当前监听端口未就绪，请先重新检测网络后再试".to_string());
    }
    let profile = firewall_profile_arg(include_public);

    let delete_cmds = [FW_RULE_NAME_APP, FW_RULE_NAME_DISCOVERY, FW_RULE_NAME_QUIC]
        .into_iter()
        .map(|name| {
            vec![
                "advfirewall".to_string(),
                "firewall".to_string(),
                "delete".to_string(),
                "rule".to_string(),
                format!("name={name}"),
            ]
        })
        .collect();

    let mut add_cmds = vec![
        vec![
            "advfirewall".to_string(),
            "firewall".to_string(),
            "add".to_string(),
            "rule".to_string(),
            format!("name={FW_RULE_NAME_APP}"),
            "dir=in".to_string(),
            "action=allow".to_string(),
            format!("program={normalized_exe}"),
            format!("profile={profile}"),
            "enable=yes".to_string(),
        ],
        vec![
            "advfirewall".to_string(),
            "firewall".to_string(),
            "add".to_string(),
            "rule".to_string(),
            format!("name={FW_RULE_NAME_DISCOVERY}"),
            "dir=in".to_string(),
            "action=allow".to_string(),
            "protocol=UDP".to_string(),
            format!("localport={discovery_port}"),
            format!("profile={profile}"),
            "enable=yes".to_string(),
        ],
    ];

    if quic_port != discovery_port {
        add_cmds.push(vec![
            "advfirewall".to_string(),
            "firewall".to_string(),
            "add".to_string(),
            "rule".to_string(),
            format!("name={FW_RULE_NAME_QUIC}"),
            "dir=in".to_string(),
            "action=allow".to_string(),
            "protocol=UDP".to_string(),
            format!("localport={quic_port}"),
            format!("profile={profile}"),
            "enable=yes".to_string(),
        ]);
    }

    Ok(NetshFirewallPlan {
        delete_cmds,
        add_cmds,
    })
}

pub fn validate_switch_target_category(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "private" => Ok("Private"),
        "public" => Ok("Public"),
        "domainauthenticated" | "domain" => {
            Err("域网络（DomainAuthenticated）由企业域控统一管理，禁止修改".to_string())
        }
        _ => Err("仅支持将网卡网络级别切换为「专用」或「公用」".to_string()),
    }
}

pub fn build_set_net_profile_ps_command(
    interface_index: u32,
    target_category: &str,
) -> Result<String, String> {
    if interface_index == 0 {
        return Err("无效的网卡索引，请重新检测网络后再试".to_string());
    }
    let validated = validate_switch_target_category(target_category)?;
    Ok(format!(
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Set-NetConnectionProfile -InterfaceIndex {interface_index} -NetworkCategory {validated} -ErrorAction Stop"
    ))
}

pub fn classify_network_error_message(raw: &str, exit_code: Option<i32>) -> (&'static str, String) {
    let lower = raw.to_ascii_lowercase();
    if exit_code == Some(5)
        || lower.contains("access is denied")
        || lower.contains("permissiondenied")
        || lower.contains("0x80070005")
        || raw.contains("拒绝访问")
    {
        return (
            "gpo_blocked",
            "权限被系统拒绝，可能受企业组策略、域控策略或第三方安全软件拦截，请联系管理员处理。"
                .to_string(),
        );
    }
    if lower.contains("group policy") || lower.contains("policy override") || raw.contains("组策略")
    {
        return (
            "gpo_blocked",
            "检测到企业组策略正在托管当前网络或防火墙设置，本地修改无法生效，请联系 IT 管理员放行。"
                .to_string(),
        );
    }
    if lower.contains("mpssvc")
        || lower.contains("service is not running")
        || raw.contains("未运行")
    {
        return (
            "error",
            "Windows Defender 防火墙服务（MpsSvc）未运行，请确认系统防火墙或第三方防火墙状态。"
                .to_string(),
        );
    }
    let code_suffix = exit_code
        .map(|c| format!("（退出码 {c}）"))
        .unwrap_or_default();
    (
        "error",
        format!("系统网络配置未成功完成{code_suffix}，请确认未被企业组策略或第三方防火墙拦截。"),
    )
}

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

    // 3. Windows Network Profile (Public vs Private / DomainAuthenticated) & Firewall check
    #[cfg(target_os = "windows")]
    let network_profiles = inspect_windows_net_and_firewall(&mut items, quic_port, discovery_port);

    #[cfg(not(target_os = "windows"))]
    let network_profiles = {
        items.push(NetworkCheckItemDto {
            title: "系统防火墙与网络类型".to_string(),
            status: "ok".to_string(),
            detail: "非 Windows 平台，请确保本地防火墙放行上述 UDP 端口".to_string(),
            suggestion: None,
        });
        Vec::new()
    };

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
        network_profiles,
        items,
    }
}

#[cfg(target_os = "windows")]
fn system_powershell_exe() -> std::path::PathBuf {
    let root =
        std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    let full = std::path::PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if full.is_file() {
        full
    } else {
        std::path::PathBuf::from("powershell.exe")
    }
}

#[cfg(target_os = "windows")]
fn system_netsh_exe() -> std::path::PathBuf {
    let root =
        std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    let full = std::path::PathBuf::from(root)
        .join("System32")
        .join("netsh.exe");
    if full.is_file() {
        full
    } else {
        std::path::PathBuf::from("netsh.exe")
    }
}

#[cfg(target_os = "windows")]
fn inspect_windows_net_and_firewall(
    items: &mut Vec<NetworkCheckItemDto>,
    quic_port: u16,
    discovery_port: u16,
) -> Vec<NetworkProfileDto> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let current_exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let exe_norm = normalize_exe_for_compare(&current_exe);

    // Note: `Get-NetFirewallRule` fails with Access Denied on standard non-admin accounts,
    // whereas `HNetCfg.FwPolicy2` works non-admin across Windows 7/8/10/11 and returns typed fields.
    let ps_script = format!(
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
         $ErrorActionPreference='SilentlyContinue'; \
         $profiles=@(); \
         if (Get-Command Get-NetConnectionProfile -ErrorAction SilentlyContinue) {{ \
           $profiles=@(Get-NetConnectionProfile | ForEach-Object {{ \
             [PSCustomObject]@{{ Name=[string]$_.Name; InterfaceAlias=[string]$_.InterfaceAlias; InterfaceIndex=[int]$_.InterfaceIndex; NetworkCategory=[string]$_.NetworkCategory }} \
           }}); \
         }} \
         $fwPolicy=New-Object -ComObject HNetCfg.FwPolicy2; \
         $activeMask=0; $modifyState=0; $fwProfiles=@(); $rules=@(); \
         if ($null -ne $fwPolicy) {{ \
           $activeMask=[int]$fwPolicy.CurrentProfileTypes; \
           try {{ $modifyState=[int]$fwPolicy.LocalPolicyModifyState }} catch {{ $modifyState=0 }} \
           $fwProfiles=@( \
             [PSCustomObject]@{{ Name='Domain'; Bit=1; Enabled=[bool]$fwPolicy.FirewallEnabled(1) }}, \
             [PSCustomObject]@{{ Name='Private'; Bit=2; Enabled=[bool]$fwPolicy.FirewallEnabled(2) }}, \
             [PSCustomObject]@{{ Name='Public'; Bit=4; Enabled=[bool]$fwPolicy.FirewallEnabled(4) }} \
           ); \
           $exeNorm=[string]$env:LIMES_DIAG_EXE; \
           $discPat='\\b{discovery_port}\\b'; $quicPat='\\b{quic_port}\\b'; \
           $rules=@($fwPolicy.Rules | Where-Object {{ \
             if (-not $_.Enabled -or $_.Direction -ne 1) {{ return $false }} \
             if ($_.Protocol -ne 17 -and $_.Protocol -ne 256) {{ return $false }} \
             $app=if ($null -ne $_.ApplicationName) {{ ([string]$_.ApplicationName).Trim().ToLowerInvariant() }} else {{ '' }}; \
             $name=if ($null -ne $_.Name) {{ [string]$_.Name }} else {{ '' }}; \
             if ($app -ne '' -and $app -eq $exeNorm) {{ return $true }} \
             if ($name -match 'Limes|Rete') {{ return $true }} \
             if ($app -eq '' -or $app -eq '*') {{ \
               $lp=if ($null -ne $_.LocalPorts) {{ [string]$_.LocalPorts }} else {{ '' }}; \
               if ($lp -ne '' -and ($lp -match $discPat -or $lp -match $quicPat -or $lp -match '-')) {{ return $true }} \
             }} \
             return $false \
           }} | ForEach-Object {{ \
             [PSCustomObject]@{{ Name=[string]$_.Name; Enabled=[bool]$_.Enabled; Direction=[int]$_.Direction; Action=[int]$_.Action; Profiles=[int]$_.Profiles; Protocol=[int]$_.Protocol; LocalPorts=[string]$_.LocalPorts; ApplicationName=if ($null -ne $_.ApplicationName) {{ [string]$_.ApplicationName }} else {{ '' }} }} \
           }}); \
         }} \
         $thirdParty=@(); \
         try {{ \
           $thirdParty=@(Get-WmiObject -Namespace root\\SecurityCenter2 -Class FirewallProduct -ErrorAction Stop | \
             Where-Object {{ ($_.productState -band 0x1000) -ne 0 -and $_.displayName -notmatch 'Windows Defender|Microsoft Defender' }} | \
             ForEach-Object {{ [string]$_.displayName }}) \
         }} catch {{}} \
         [PSCustomObject]@{{ profiles=$profiles; activeMask=$activeMask; modifyState=$modifyState; fw=$fwProfiles; rules=$rules; thirdParty=$thirdParty }} | ConvertTo-Json -Depth 4 -Compress"
    );

    let output = std::process::Command::new(system_powershell_exe())
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
        .env("LIMES_DIAG_EXE", &exe_norm)
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(out) = output else {
        let com_profiles = query_network_profiles_com();
        push_network_profile_check_item(items, &com_profiles);
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "warn".to_string(),
            detail: "无法调用系统网络检测接口，跳过防火墙规则检查".to_string(),
            suggestion: Some(format!(
                "可点击「一键放行防火墙」配置规则，或手动放行 UDP {discovery_port} / {quic_port}。"
            )),
        });
        return com_profiles;
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    let cleaned = stdout.trim().trim_start_matches('\u{FEFF}');
    let parsed: serde_json::Value = match serde_json::from_str(cleaned) {
        Ok(v) => v,
        Err(_) => {
            let com_profiles = query_network_profiles_com();
            push_network_profile_check_item(items, &com_profiles);
            items.push(NetworkCheckItemDto {
                title: "Windows Defender 防火墙".to_string(),
                status: "warn".to_string(),
                detail: "系统网络配置查询未返回完整结果（可能为精简版系统或受当前策略限制）"
                    .to_string(),
                suggestion: Some(format!(
                    "建议将办公网络设为「专用网络」，并点击「一键放行防火墙」放行 UDP {discovery_port} / {quic_port}。"
                )),
            });
            return com_profiles;
        }
    };

    let mut profiles = parsed
        .get("profiles")
        .map(parse_network_profiles)
        .unwrap_or_default();
    if profiles.is_empty() {
        profiles = query_network_profiles_com();
    }
    push_network_profile_check_item(items, &profiles);

    // Build active mask & firewall enabled mask
    let mut active_mask = parse_u32_field(parsed.get("activeMask")).unwrap_or(0) & FW_PROFILE_ALL;
    if active_mask == 0 {
        for p in &profiles {
            if let Some(bit) = category_to_fw_profile_bit(&p.category) {
                active_mask |= bit;
            }
        }
    }

    let mut fw_enabled_mask = 0u32;
    if let Some(arr) = parsed.get("fw").and_then(|v| v.as_array()) {
        for f in arr {
            if !parse_bool_field(f.get("Enabled")) {
                continue;
            }
            if let Some(bit) = parse_u32_field(f.get("Bit")) {
                fw_enabled_mask |= bit & FW_PROFILE_ALL;
            } else if let Some(name) = f.get("Name").and_then(|v| v.as_str()) {
                match name.to_ascii_lowercase().as_str() {
                    "domain" => fw_enabled_mask |= FW_PROFILE_DOMAIN,
                    "private" => fw_enabled_mask |= FW_PROFILE_PRIVATE,
                    "public" => fw_enabled_mask |= FW_PROFILE_PUBLIC,
                    _ => {}
                }
            }
        }
    }

    let modify_state = parsed
        .get("modifyState")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let third_party: Vec<String> = parsed
        .get("thirdParty")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let rules = parsed
        .get("rules")
        .map(parse_firewall_rules)
        .unwrap_or_default();

    let coverage = evaluate_firewall_coverage(
        active_mask,
        fw_enabled_mask,
        &rules,
        &current_exe,
        discovery_port,
        quic_port,
    );

    let tp_note = if third_party.is_empty() {
        String::new()
    } else {
        format!("；检测到第三方防火墙：{}", third_party.join("、"))
    };
    let stale_note = if coverage.stale_exe_rule_count > 0 {
        format!(
            "（另有 {} 条旧路径 Limes/Rete 规则未匹配当前程序）",
            coverage.stale_exe_rule_count
        )
    } else {
        String::new()
    };

    if modify_state == 1 {
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "warn".to_string(),
            detail: format!("企业组策略正在托管 Windows 防火墙{tp_note}"),
            suggestion: Some(format!(
                "本地放行规则可能无法覆盖组策略，请联系 IT 管理员放行本程序及 UDP {discovery_port} / {quic_port}。"
            )),
        });
    } else if modify_state == 2 {
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "warn".to_string(),
            detail: format!("系统防火墙已开启「阻止所有传入连接」{tp_note}"),
            suggestion: Some(
                "该设置会拦截所有入站允许规则，请在 Windows Defender 防火墙设置中关闭「阻止所有传入连接」。"
                    .to_string(),
            ),
        });
    } else if coverage.active_enabled_profiles.is_empty() {
        if !third_party.is_empty() {
            items.push(NetworkCheckItemDto {
                title: "系统与第三方防火墙".to_string(),
                status: "warn".to_string(),
                detail: format!(
                    "Windows 防火墙未对当前活动网络启用，但检测到第三方防火墙：{}",
                    third_party.join("、")
                ),
                suggestion: Some(format!(
                    "若同事无法发现本机，请在第三方防火墙中放行当前程序及 UDP {discovery_port} / {quic_port}。"
                )),
            });
        } else {
            items.push(NetworkCheckItemDto {
                title: "Windows Defender 防火墙".to_string(),
                status: "ok".to_string(),
                detail: "当前活跃网络的 Windows 防火墙未开启，未拦截局域网端口".to_string(),
                suggestion: None,
            });
        }
    } else if !coverage.blocked_profiles.is_empty() {
        let blocked_names: Vec<&str> = coverage
            .blocked_profiles
            .iter()
            .map(|&b| profile_bit_label_zh(b))
            .collect();
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "error".to_string(),
            detail: format!(
                "在「{}」检测到针对当前程序或 UDP 端口的显式入站阻止规则{tp_note}",
                blocked_names.join("、")
            ),
            suggestion: Some(
                "Windows 防火墙中阻止规则优先级高于允许规则，请在高级防火墙设置中删除对应阻止规则后重试。".to_string(),
            ),
        });
    } else if coverage.uncovered_profiles.is_empty() {
        let covered_names: Vec<&str> = coverage
            .covered_profiles
            .iter()
            .map(|&b| profile_bit_label_zh(b))
            .collect();
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: if third_party.is_empty() {
                "ok".to_string()
            } else {
                "warn".to_string()
            },
            detail: format!(
                "已验证「{}」存在有效的入站允许规则，覆盖当前程序及 UDP {discovery_port} / {quic_port}{tp_note}",
                covered_names.join("、")
            ),
            suggestion: if third_party.is_empty() {
                None
            } else {
                Some("如仍无法互通，请同时检查第三方防火墙是否拦截局域网入站流量。".to_string())
            },
        });
    } else {
        let uncovered_names: Vec<&str> = coverage
            .uncovered_profiles
            .iter()
            .map(|&b| profile_bit_label_zh(b))
            .collect();
        let covered_part = if coverage.covered_profiles.is_empty() {
            String::new()
        } else {
            let names: Vec<&str> = coverage
                .covered_profiles
                .iter()
                .map(|&b| profile_bit_label_zh(b))
                .collect();
            format!("（当前仅覆盖：{}）", names.join("、"))
        };
        let includes_public = coverage.uncovered_profiles.contains(&FW_PROFILE_PUBLIC);
        let suggestion = if includes_public {
            format!(
                "可将对应办公网卡设为「专用网络」，或勾选「同时允许公用网络」后点击「一键放行防火墙」放行 UDP {discovery_port} / {quic_port}。"
            )
        } else {
            format!(
                "请点击下方「一键放行防火墙」（需要管理员 UAC 授权）放行当前程序及 UDP {discovery_port} / {quic_port}。"
            )
        };
        items.push(NetworkCheckItemDto {
            title: "Windows Defender 防火墙".to_string(),
            status: "warn".to_string(),
            detail: format!(
                "防火墙已开启，当前活跃的「{}」尚未被有效入站允许规则覆盖{covered_part}{stale_note}{tp_note}",
                uncovered_names.join("、")
            ),
            suggestion: Some(suggestion),
        });
    }

    profiles
}

#[cfg(target_os = "windows")]
fn push_network_profile_check_item(
    items: &mut Vec<NetworkCheckItemDto>,
    profiles: &[NetworkProfileDto],
) {
    let public_nics: Vec<&str> = profiles
        .iter()
        .filter(|p| p.category == "Public")
        .map(|p| p.interface_alias.as_str())
        .collect();
    let trusted_nics: Vec<String> = profiles
        .iter()
        .filter(|p| p.category == "Private" || p.category == "DomainAuthenticated")
        .map(|p| {
            format!(
                "{}（{}）",
                p.interface_alias,
                category_label_zh(&p.category)
            )
        })
        .collect();

    if !public_nics.is_empty() {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络类型检测".to_string(),
            status: "warn".to_string(),
            detail: format!("以下网卡当前处于「公用网络」：{}", public_nics.join("、")),
            suggestion: Some(
                "「公用网络」默认拦截局域网 UDP 广播与入站连接；可在下方将对应办公网卡「设为专用」。"
                    .to_string(),
            ),
        });
    } else if !trusted_nics.is_empty() {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络类型检测".to_string(),
            status: "ok".to_string(),
            detail: format!("当前处于专用/域办公网络：{}", trusted_nics.join("、")),
            suggestion: None,
        });
    } else {
        items.push(NetworkCheckItemDto {
            title: "Windows 网络类型检测".to_string(),
            status: "ok".to_string(),
            detail: "未检测到标记为公用的活动网络配置文件".to_string(),
            suggestion: None,
        });
    }
}

// ---------------------------------------------------------------------------
// UAC Elevation (`ShellExecuteExW` + `runas`) & `INetworkListManager` COM
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
struct ComGuard {
    should_uninit: bool,
}

#[cfg(target_os = "windows")]
impl ComGuard {
    fn init_apartment() -> Self {
        use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
        use windows_sys::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
        };
        // SAFETY: Initializes COM for the current worker thread; RPC_E_CHANGED_MODE leaves
        // existing initialization untouched and does not call CoUninitialize on drop.
        let hr = unsafe {
            CoInitializeEx(
                std::ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Paired strictly with S_OK / S_FALSE from CoInitializeEx on this thread.
            unsafe {
                windows_sys::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct HandleGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Owned Win32 process handle returned by ShellExecuteExW.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct TempFileGuard(std::path::PathBuf);

#[cfg(target_os = "windows")]
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(target_os = "windows")]
struct ComRawPtr(*mut core::ffi::c_void);

#[cfg(target_os = "windows")]
impl ComRawPtr {
    fn vtbl_slot(&self, index: usize) -> *const core::ffi::c_void {
        // SAFETY: Valid COM interface pointer whose first field is the vtable pointer.
        unsafe {
            let vtbl = *(self.0 as *const *const *const core::ffi::c_void);
            *vtbl.add(index)
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComRawPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            type ReleaseFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
            // SAFETY: Slot 2 is IUnknown::Release for every COM interface.
            unsafe {
                let release: ReleaseFn = std::mem::transmute(self.vtbl_slot(2));
                release(self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
const CLSID_NETWORK_LIST_MANAGER: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0xDCB0_0C01,
    data2: 0x570F,
    data3: 0x4A9B,
    data4: [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B],
};

#[cfg(target_os = "windows")]
const IID_INETWORK_LIST_MANAGER: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0xDCB0_0000,
    data2: 0x570F,
    data3: 0x4A9B,
    data4: [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B],
};

#[cfg(target_os = "windows")]
const NLM_CAT_PUBLIC: i32 = 0;
#[cfg(target_os = "windows")]
const NLM_CAT_PRIVATE: i32 = 1;
#[cfg(target_os = "windows")]
const NLM_CAT_DOMAIN_AUTHENTICATED: i32 = 2;

#[cfg(target_os = "windows")]
#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn ConvertInterfaceIndexToLuid(interface_index: u32, interface_luid: *mut u64) -> u32;
    fn ConvertInterfaceLuidToGuid(
        interface_luid: *const u64,
        interface_guid: *mut windows_sys::core::GUID,
    ) -> u32;
    fn ConvertInterfaceGuidToLuid(
        interface_guid: *const windows_sys::core::GUID,
        interface_luid: *mut u64,
    ) -> u32;
    fn ConvertInterfaceLuidToIndex(interface_luid: *const u64, interface_index: *mut u32) -> u32;
    fn ConvertInterfaceLuidToAlias(
        interface_luid: *const u64,
        interface_alias: *mut u16,
        length: usize,
    ) -> u32;
}

#[cfg(target_os = "windows")]
#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysStringLen(bstr: windows_sys::core::BSTR) -> u32;
}

#[cfg(target_os = "windows")]
fn guid_eq(a: &windows_sys::core::GUID, b: &windows_sys::core::GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

#[cfg(target_os = "windows")]
fn bstr_to_string_and_free(bstr: windows_sys::core::BSTR) -> String {
    if bstr.is_null() {
        return String::new();
    }
    // SAFETY: `bstr` was returned by a COM method returning a newly allocated BSTR.
    unsafe {
        let len = SysStringLen(bstr) as usize;
        let slice = std::slice::from_raw_parts(bstr, len);
        let out = String::from_utf16_lossy(slice);
        windows_sys::Win32::Foundation::SysFreeString(bstr);
        out
    }
}

/// Enumerates connected network profiles via `INetworkListManager` (Win7/8/10/11 compatible).
#[cfg(target_os = "windows")]
fn query_network_profiles_com() -> Vec<NetworkProfileDto> {
    use windows_sys::Win32::Foundation::S_OK;
    use windows_sys::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    type GetNetworkConnectionsFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> i32;
    type EnumNextFn = unsafe extern "system" fn(
        *mut core::ffi::c_void,
        u32,
        *mut *mut core::ffi::c_void,
        *mut u32,
    ) -> i32;
    type GetNetworkFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> i32;
    type GetAdapterIdFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut windows_sys::core::GUID) -> i32;
    type GetNameFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut windows_sys::core::BSTR) -> i32;
    type GetCategoryFn = unsafe extern "system" fn(*mut core::ffi::c_void, *mut i32) -> i32;

    let _com = ComGuard::init_apartment();
    let mut nlm_raw: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: Creating standard Windows INetworkListManager COM object.
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_NETWORK_LIST_MANAGER,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_INETWORK_LIST_MANAGER,
            &mut nlm_raw,
        )
    };
    if hr < 0 || nlm_raw.is_null() {
        return Vec::new();
    }
    let nlm = ComRawPtr(nlm_raw);

    let mut enum_raw: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: Verified vtable slot 9 (`GetNetworkConnections`) from Windows SDK `netlistmgr.h`.
    let hr = unsafe {
        let f: GetNetworkConnectionsFn = std::mem::transmute(nlm.vtbl_slot(9));
        f(nlm.0, &mut enum_raw)
    };
    if hr < 0 || enum_raw.is_null() {
        return Vec::new();
    }
    let enum_conns = ComRawPtr(enum_raw);

    let mut out: Vec<NetworkProfileDto> = Vec::new();
    loop {
        let mut conn_raw: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut fetched: u32 = 0;
        // SAFETY: Verified vtable slot 8 (`IEnumNetworkConnections::Next`) from `netlistmgr.h`.
        let hr = unsafe {
            let f: EnumNextFn = std::mem::transmute(enum_conns.vtbl_slot(8));
            f(enum_conns.0, 1, &mut conn_raw, &mut fetched)
        };
        if hr != S_OK || fetched == 0 || conn_raw.is_null() {
            break;
        }
        let conn = ComRawPtr(conn_raw);

        let mut adapter_guid = windows_sys::core::GUID {
            data1: 0,
            data2: 0,
            data3: 0,
            data4: [0; 8],
        };
        // SAFETY: Verified vtable slot 12 (`INetworkConnection::GetAdapterId`) from `netlistmgr.h`.
        let hr_guid = unsafe {
            let f: GetAdapterIdFn = std::mem::transmute(conn.vtbl_slot(12));
            f(conn.0, &mut adapter_guid)
        };
        if hr_guid < 0 {
            continue;
        }

        let mut luid: u64 = 0;
        let mut if_index: u32 = 0;
        let mut alias_buf = [0u16; 257];
        // SAFETY: `adapter_guid` is initialized; `alias_buf` length matches `IF_MAX_STRING_SIZE + 1`.
        let alias = unsafe {
            if ConvertInterfaceGuidToLuid(&adapter_guid, &mut luid) != 0 {
                continue;
            }
            if ConvertInterfaceLuidToIndex(&luid, &mut if_index) != 0 || if_index == 0 {
                continue;
            }
            if ConvertInterfaceLuidToAlias(&luid, alias_buf.as_mut_ptr(), alias_buf.len()) == 0 {
                let len = alias_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(alias_buf.len());
                String::from_utf16_lossy(&alias_buf[..len])
            } else {
                format!("网卡 #{if_index}")
            }
        };

        let mut net_raw: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: Verified vtable slot 7 (`INetworkConnection::GetNetwork`) from `netlistmgr.h`.
        let hr_net = unsafe {
            let f: GetNetworkFn = std::mem::transmute(conn.vtbl_slot(7));
            f(conn.0, &mut net_raw)
        };
        if hr_net < 0 || net_raw.is_null() {
            continue;
        }
        let net = ComRawPtr(net_raw);

        let mut cat: i32 = -1;
        // SAFETY: Verified vtable slot 18 (`INetwork::GetCategory`) from `netlistmgr.h`.
        let hr_cat = unsafe {
            let f: GetCategoryFn = std::mem::transmute(net.vtbl_slot(18));
            f(net.0, &mut cat)
        };
        if hr_cat < 0 {
            continue;
        }
        let category = match cat {
            NLM_CAT_PUBLIC => "Public",
            NLM_CAT_PRIVATE => "Private",
            NLM_CAT_DOMAIN_AUTHENTICATED => "DomainAuthenticated",
            _ => continue,
        };

        let mut name_bstr: windows_sys::core::BSTR = std::ptr::null();
        // SAFETY: Verified vtable slot 7 (`INetwork::GetName`) from `netlistmgr.h`.
        let profile_name = unsafe {
            let f: GetNameFn = std::mem::transmute(net.vtbl_slot(7));
            if f(net.0, &mut name_bstr) >= 0 {
                let s = bstr_to_string_and_free(name_bstr);
                if s.trim().is_empty() {
                    alias.clone()
                } else {
                    s
                }
            } else {
                alias.clone()
            }
        };

        if let Some(existing) = out.iter_mut().find(|item| item.interface_index == if_index) {
            if category == "DomainAuthenticated" {
                existing.category = category.to_string();
            }
            continue;
        }
        out.push(NetworkProfileDto {
            interface_index: if_index,
            interface_alias: alias,
            profile_name,
            category: category.to_string(),
        });
    }
    out
}

/// Switches the network category of `interface_index` via `INetworkListManager` COM
/// (fallback for Windows 7 / stripped editions where `Set-NetConnectionProfile` is absent or fails).
#[cfg(target_os = "windows")]
fn set_network_category_via_com(
    interface_index: u32,
    target_category: &str,
) -> Result<ElevatedActionResultDto, String> {
    use windows_sys::Win32::Foundation::{E_ACCESSDENIED, S_OK};
    use windows_sys::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    let target_cat = match validate_switch_target_category(target_category)? {
        "Private" => NLM_CAT_PRIVATE,
        "Public" => NLM_CAT_PUBLIC,
        _ => return Err("无效的目标网络级别".to_string()),
    };

    let mut luid: u64 = 0;
    let mut target_guid = windows_sys::core::GUID {
        data1: 0,
        data2: 0,
        data3: 0,
        data4: [0; 8],
    };
    // SAFETY: Standard iphlpapi conversions available on Windows Vista/7/8/10/11.
    let rc_luid = unsafe { ConvertInterfaceIndexToLuid(interface_index, &mut luid) };
    if rc_luid != 0 {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: format!("未找到索引为 {interface_index} 的网络适配器（错误码 {rc_luid}）。"),
            method: Some("INetworkListManager".to_string()),
        });
    }
    let rc_guid = unsafe { ConvertInterfaceLuidToGuid(&luid, &mut target_guid) };
    if rc_guid != 0 {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: format!("无法解析网卡唯一标识（错误码 {rc_guid}）。"),
            method: Some("INetworkListManager".to_string()),
        });
    }

    type GetNetworkConnectionsFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> i32;
    type EnumNextFn = unsafe extern "system" fn(
        *mut core::ffi::c_void,
        u32,
        *mut *mut core::ffi::c_void,
        *mut u32,
    ) -> i32;
    type GetNetworkFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> i32;
    type GetAdapterIdFn =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut windows_sys::core::GUID) -> i32;
    type GetCategoryFn = unsafe extern "system" fn(*mut core::ffi::c_void, *mut i32) -> i32;
    type SetCategoryFn = unsafe extern "system" fn(*mut core::ffi::c_void, i32) -> i32;

    let _com = ComGuard::init_apartment();
    let mut nlm_raw: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: Instantiating INetworkListManager COM coclass.
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_NETWORK_LIST_MANAGER,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_INETWORK_LIST_MANAGER,
            &mut nlm_raw,
        )
    };
    if hr < 0 || nlm_raw.is_null() {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: format!(
                "无法访问系统网络列表管理器接口（HRESULT 0x{:08X}）。",
                hr as u32
            ),
            method: Some("INetworkListManager".to_string()),
        });
    }
    let nlm = ComRawPtr(nlm_raw);

    let mut enum_raw: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: Verified vtable slot 9 (`GetNetworkConnections`) from `netlistmgr.h`.
    let hr = unsafe {
        let f: GetNetworkConnectionsFn = std::mem::transmute(nlm.vtbl_slot(9));
        f(nlm.0, &mut enum_raw)
    };
    if hr < 0 || enum_raw.is_null() {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: format!("无法枚举系统网络连接（HRESULT 0x{:08X}）。", hr as u32),
            method: Some("INetworkListManager".to_string()),
        });
    }
    let enum_conns = ComRawPtr(enum_raw);

    let mut matched = false;
    loop {
        let mut conn_raw: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut fetched: u32 = 0;
        // SAFETY: Verified vtable slot 8 (`IEnumNetworkConnections::Next`) from `netlistmgr.h`.
        let hr = unsafe {
            let f: EnumNextFn = std::mem::transmute(enum_conns.vtbl_slot(8));
            f(enum_conns.0, 1, &mut conn_raw, &mut fetched)
        };
        if hr != S_OK || fetched == 0 || conn_raw.is_null() {
            break;
        }
        let conn = ComRawPtr(conn_raw);

        let mut adapter_guid = windows_sys::core::GUID {
            data1: 0,
            data2: 0,
            data3: 0,
            data4: [0; 8],
        };
        // SAFETY: Verified vtable slot 12 (`INetworkConnection::GetAdapterId`) from `netlistmgr.h`.
        let hr_guid = unsafe {
            let f: GetAdapterIdFn = std::mem::transmute(conn.vtbl_slot(12));
            f(conn.0, &mut adapter_guid)
        };
        if hr_guid < 0 || !guid_eq(&adapter_guid, &target_guid) {
            continue;
        }
        matched = true;

        let mut net_raw: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: Verified vtable slot 7 (`INetworkConnection::GetNetwork`) from `netlistmgr.h`.
        let hr_net = unsafe {
            let f: GetNetworkFn = std::mem::transmute(conn.vtbl_slot(7));
            f(conn.0, &mut net_raw)
        };
        if hr_net < 0 || net_raw.is_null() {
            return Ok(ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: format!(
                    "无法读取该网卡关联的网络配置文件（HRESULT 0x{:08X}）。",
                    hr_net as u32
                ),
                method: Some("INetworkListManager".to_string()),
            });
        }
        let net = ComRawPtr(net_raw);

        let mut current_cat: i32 = -1;
        // SAFETY: Verified vtable slot 18 (`INetwork::GetCategory`) from `netlistmgr.h`.
        let hr_cat = unsafe {
            let f: GetCategoryFn = std::mem::transmute(net.vtbl_slot(18));
            f(net.0, &mut current_cat)
        };
        if hr_cat >= 0 && current_cat == NLM_CAT_DOMAIN_AUTHENTICATED {
            return Ok(ElevatedActionResultDto {
                ok: false,
                code: "domain_readonly".to_string(),
                message: "域网络（DomainAuthenticated）由企业域控统一管理，不允许切换级别。"
                    .to_string(),
                method: Some("INetworkListManager".to_string()),
            });
        }
        if hr_cat >= 0 && current_cat == target_cat {
            continue;
        }

        // SAFETY: Verified vtable slot 19 (`INetwork::SetCategory`) from `netlistmgr.h`.
        let hr_set = unsafe {
            let f: SetCategoryFn = std::mem::transmute(net.vtbl_slot(19));
            f(net.0, target_cat)
        };
        if hr_set < 0 {
            if hr_set == E_ACCESSDENIED {
                return Ok(ElevatedActionResultDto {
                    ok: false,
                    code: "gpo_blocked".to_string(),
                    message: "系统策略或安全软件拒绝修改网络级别，可能受企业组策略锁定。"
                        .to_string(),
                    method: Some("INetworkListManager".to_string()),
                });
            }
            return Ok(ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: format!(
                    "切换网络级别失败（COM 错误 0x{:08X}），可能受企业组策略或第三方安全软件限制。",
                    hr_set as u32
                ),
                method: Some("INetworkListManager".to_string()),
            });
        }
    }

    if !matched {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: "未在系统网络连接列表中找到该网卡，可能已断开或已变更。".to_string(),
            method: Some("INetworkListManager".to_string()),
        });
    }

    let label = category_label_zh(if target_cat == NLM_CAT_PRIVATE {
        "Private"
    } else {
        "Public"
    });
    Ok(ElevatedActionResultDto {
        ok: true,
        code: "ok".to_string(),
        message: format!("已通过兼容接口将网卡切换为「{label}」。"),
        method: Some("INetworkListManager".to_string()),
    })
}

#[cfg(target_os = "windows")]
fn query_fw_local_policy_modify_state() -> Option<i32> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(system_powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$ErrorActionPreference='SilentlyContinue'; $fw=New-Object -ComObject HNetCfg.FwPolicy2; if ($null -ne $fw) { [int]$fw.LocalPolicyModifyState }",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<i32>()
        .ok()
}

#[cfg(target_os = "windows")]
fn query_network_profiles_non_admin() -> Vec<NetworkProfileDto> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(system_powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $ErrorActionPreference='SilentlyContinue'; if (Get-Command Get-NetConnectionProfile -ErrorAction SilentlyContinue) { @(Get-NetConnectionProfile | ForEach-Object { [PSCustomObject]@{ Name=[string]$_.Name; InterfaceAlias=[string]$_.InterfaceAlias; InterfaceIndex=[int]$_.InterfaceIndex; NetworkCategory=[string]$_.NetworkCategory } }) | ConvertTo-Json -Compress }",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        let cleaned = s.trim().trim_start_matches('\u{FEFF}');
        if !cleaned.is_empty()
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(cleaned)
        {
            let parsed = parse_network_profiles(&val);
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    query_network_profiles_com()
}

#[cfg(target_os = "windows")]
fn is_valid_uac_result_file(path: &std::path::Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.starts_with("limes-uac-") || !name.ends_with(".json") {
        return false;
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) => !meta.file_type().is_symlink() && meta.is_file(),
        Err(_) => false,
    }
}

#[cfg(target_os = "windows")]
fn write_uac_result_file(path: &std::path::Path, result: &ElevatedActionResultDto) {
    if !is_valid_uac_result_file(path) {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(result) else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
    {
        use std::io::Write;
        let _ = file.write_all(&bytes);
    }
}

#[cfg(target_os = "windows")]
fn execute_elevated_firewall_helper(
    discovery_port: u16,
    quic_port: u16,
    include_public: bool,
) -> ElevatedActionResultDto {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let exe_path = match std::env::current_exe() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => {
            return ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: "无法获取当前程序路径，防火墙配置未执行。".to_string(),
                method: Some("netsh".to_string()),
            };
        }
    };

    let plan =
        match build_netsh_firewall_commands(&exe_path, discovery_port, quic_port, include_public) {
            Ok(plan) => plan,
            Err(msg) => {
                return ElevatedActionResultDto {
                    ok: false,
                    code: "error".to_string(),
                    message: msg,
                    method: Some("netsh".to_string()),
                };
            }
        };

    let netsh = system_netsh_exe();
    // Delete previous fixed-name rules first (exit code 1 simply means no rule existed yet).
    for args in &plan.delete_cmds {
        let _ = std::process::Command::new(&netsh)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }

    for args in &plan.add_cmds {
        match std::process::Command::new(&netsh)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                if let Some(1) = query_fw_local_policy_modify_state() {
                    return ElevatedActionResultDto {
                        ok: false,
                        code: "gpo_blocked".to_string(),
                        message: "企业组策略正在托管 Windows 防火墙，本地放行规则无法写入或生效，请联系 IT 管理员放行。".to_string(),
                        method: Some("netsh".to_string()),
                    };
                }
                if let Some(2) = query_fw_local_policy_modify_state() {
                    return ElevatedActionResultDto {
                        ok: false,
                        code: "gpo_blocked".to_string(),
                        message:
                            "Windows 防火墙已开启「阻止所有传入连接」，新增的放行规则无法生效。"
                                .to_string(),
                        method: Some("netsh".to_string()),
                    };
                }
                let combined = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let (code, message) = classify_network_error_message(&combined, out.status.code());
                return ElevatedActionResultDto {
                    ok: false,
                    code: code.to_string(),
                    message,
                    method: Some("netsh".to_string()),
                };
            }
            Err(_) => {
                return ElevatedActionResultDto {
                    ok: false,
                    code: "error".to_string(),
                    message: "无法启动系统 netsh.exe 工具，请确认系统组件完整。".to_string(),
                    method: Some("netsh".to_string()),
                };
            }
        }
    }

    match query_fw_local_policy_modify_state() {
        Some(1) => ElevatedActionResultDto {
            ok: false,
            code: "gpo_blocked".to_string(),
            message: "规则已提交，但企业组策略正在托管 Windows 防火墙，本地规则无法生效，请联系 IT 管理员放行。".to_string(),
            method: Some("netsh".to_string()),
        },
        Some(2) => ElevatedActionResultDto {
            ok: false,
            code: "gpo_blocked".to_string(),
            message: "规则已添加，但 Windows 防火墙开启了「阻止所有传入连接」，放行规则不会生效。".to_string(),
            method: Some("netsh".to_string()),
        },
        _ => {
            let scope = if include_public {
                "专用、域及公用网络"
            } else {
                "专用及域网络"
            };
            ElevatedActionResultDto {
                ok: true,
                code: "ok".to_string(),
                message: format!(
                    "已重建入站放行规则（覆盖{scope}）：当前程序及 UDP {discovery_port} / {quic_port}。"
                ),
                method: Some("netsh".to_string()),
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn execute_elevated_set_profile_helper(
    interface_index: u32,
    raw_category: &str,
) -> ElevatedActionResultDto {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let target_category = match validate_switch_target_category(raw_category) {
        Ok(c) => c,
        Err(msg) => {
            return ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: msg,
                method: None,
            };
        }
    };

    // Re-check inside the elevated helper so DomainAuthenticated is never modified.
    let profiles = query_network_profiles_non_admin();
    if profiles
        .iter()
        .any(|p| p.interface_index == interface_index && p.category == "DomainAuthenticated")
    {
        return ElevatedActionResultDto {
            ok: false,
            code: "domain_readonly".to_string(),
            message: "域网络（DomainAuthenticated）由企业域控统一管理，不允许切换级别。"
                .to_string(),
            method: None,
        };
    }

    // 1. Prefer PowerShell Set-NetConnectionProfile (Win8/10/11).
    let mut ps_err_text = String::new();
    let mut ps_exit_code = None;
    if let Ok(ps_cmd) = build_set_net_profile_ps_command(interface_index, target_category) {
        match std::process::Command::new(system_powershell_exe())
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(out) if out.status.success() => {
                let label = category_label_zh(target_category);
                return ElevatedActionResultDto {
                    ok: true,
                    code: "ok".to_string(),
                    message: format!("已将网卡网络级别切换为「{label}」。"),
                    method: Some("Set-NetConnectionProfile".to_string()),
                };
            }
            Ok(out) => {
                ps_exit_code = out.status.code();
                ps_err_text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            Err(_) => {}
        }
    }

    // 2. Fall back to cross-generation COM `INetworkListManager` (Win7 / stripped Windows).
    match set_network_category_via_com(interface_index, target_category) {
        Ok(res) if res.ok || res.code == "domain_readonly" || res.code == "gpo_blocked" => res,
        Ok(com_res) => {
            if !ps_err_text.trim().is_empty() {
                let (code, msg) = classify_network_error_message(&ps_err_text, ps_exit_code);
                ElevatedActionResultDto {
                    ok: false,
                    code: code.to_string(),
                    message: msg,
                    method: Some("Set-NetConnectionProfile+INetworkListManager".to_string()),
                }
            } else {
                com_res
            }
        }
        Err(msg) => ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: msg,
            method: Some("INetworkListManager".to_string()),
        },
    }
}

#[cfg(target_os = "windows")]
fn execute_elevated_set_time_helper(raw_offset_ms: &str) -> ElevatedActionResultDto {
    use windows_sys::Win32::Foundation::{GetLastError, SYSTEMTIME};
    use windows_sys::Win32::System::SystemInformation::SetSystemTime;

    let offset_ms = match raw_offset_ms.trim().parse::<i64>() {
        Ok(v) => v,
        Err(_) => {
            return ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: "无效的时间偏差参数。".to_string(),
                method: None,
            };
        }
    };

    if offset_ms.unsigned_abs() > MAX_CLOCK_OFFSET_ABS_MS as u64 {
        return ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: "时间偏差超出 ±10 年安全限制，已拒绝修改系统时间。".to_string(),
            method: None,
        };
    }

    // Re-read current UTC epoch immediately inside the elevated helper to eliminate UAC prompt delay.
    let now_ms = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => match i64::try_from(d.as_millis()) {
            Ok(v) => v,
            Err(_) => {
                return ElevatedActionResultDto {
                    ok: false,
                    code: "error".to_string(),
                    message: "当前系统时间超出可表示范围，无法校准。".to_string(),
                    method: None,
                };
            }
        },
        Err(_) => {
            return ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: "当前系统时间早于 Unix 纪元，无法计算相对偏移。".to_string(),
                method: None,
            };
        }
    };

    let Some(target_ms) = now_ms.checked_add(offset_ms) else {
        return ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: "计算目标时间时发生溢出，已拒绝校时。".to_string(),
            method: None,
        };
    };

    let parts = match unix_ms_to_systemtime(target_ms) {
        Ok(p) => p,
        Err(msg) => {
            return ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: msg,
                method: None,
            };
        }
    };

    let st = SYSTEMTIME {
        wYear: parts.year,
        wMonth: parts.month,
        wDayOfWeek: parts.day_of_week,
        wDay: parts.day,
        wHour: parts.hour,
        wMinute: parts.minute,
        wSecond: parts.second,
        wMilliseconds: parts.milliseconds,
    };

    // SAFETY: `st` is a fully initialized UTC `SYSTEMTIME` struct with validated year 2020..=2100.
    let ok = unsafe { SetSystemTime(&st) };
    if ok == 0 {
        // SAFETY: Read thread-local Win32 error immediately after SetSystemTime returned FALSE.
        let code = unsafe { GetLastError() };
        let (err_code, message) = if code == 5 || code == 1314 {
            (
                "gpo_blocked",
                format!("系统策略或权限限制阻止修改系统时间（错误码 {code}）。"),
            )
        } else {
            ("error", format!("修改系统时间失败（错误码 {code}）。"))
        };
        return ElevatedActionResultDto {
            ok: false,
            code: err_code.to_string(),
            message,
            method: Some("SetSystemTime".to_string()),
        };
    }

    ElevatedActionResultDto {
        ok: true,
        code: "ok".to_string(),
        message: "已完成系统时间校准。".to_string(),
        method: Some("SetSystemTime".to_string()),
    }
}

/// Entry point for the short-lived elevated child process spawned via `ShellExecuteExW("runas")`.
/// Runs before tracing/Tokio/SQLite/single-instance initialization and returns `Some(exit_code)`
/// strictly when invoked with `--limes-admin-helper`.
#[cfg(target_os = "windows")]
pub fn maybe_run_elevated_helper(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some("--limes-admin-helper") {
        return None;
    }

    let action = args.get(2).map(String::as_str).unwrap_or("");
    let (result, result_path) = match action {
        "firewall" => {
            let discovery_port = args.get(3).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
            let quic_port = args.get(4).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
            let include_public = args.get(5).map(String::as_str) == Some("1");
            let path = args.get(6).map(std::path::PathBuf::from);
            (
                execute_elevated_firewall_helper(discovery_port, quic_port, include_public),
                path,
            )
        }
        "set-profile" => {
            let if_index = args.get(3).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            let category = args.get(4).map(String::as_str).unwrap_or("");
            let path = args.get(5).map(std::path::PathBuf::from);
            (
                execute_elevated_set_profile_helper(if_index, category),
                path,
            )
        }
        "set-time" => {
            let raw_offset = args.get(3).map(String::as_str).unwrap_or("");
            let path = args.get(4).map(std::path::PathBuf::from);
            (execute_elevated_set_time_helper(raw_offset), path)
        }
        _ => (
            ElevatedActionResultDto {
                ok: false,
                code: "error".to_string(),
                message: "无效的管理员辅助命令参数。".to_string(),
                method: None,
            },
            None,
        ),
    };

    if let Some(ref p) = result_path {
        write_uac_result_file(p, &result);
    }
    Some(if result.ok { 0 } else { 1 })
}

#[cfg(target_os = "windows")]
fn run_elevated_self_helper(sub_args: &[String]) -> Result<ElevatedActionResultDto, String> {
    use windows_sys::Win32::Foundation::{
        ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let exe = std::env::current_exe().map_err(|_| "无法定位当前程序路径".to_string())?;
    let exe_clean = crate::commands::normalize_windows_shell_path_str(&exe.to_string_lossy());

    let result_path = std::env::temp_dir().join(format!("limes-uac-{}.json", ulid::Ulid::new()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&result_path)
        .map_err(|_| "无法创建临时状态文件，请检查系统临时目录权限".to_string())?;
    let _temp_guard = TempFileGuard(result_path.clone());

    let mut params = String::from("--limes-admin-helper");
    for arg in sub_args {
        params.push(' ');
        params.push_str(arg);
    }
    let result_path_clean =
        crate::commands::normalize_windows_shell_path_str(&result_path.to_string_lossy())
            .replace('"', "");
    params.push_str(&format!(" \"{result_path_clean}\""));

    let wide_verb = to_wide_null("runas");
    let wide_file = to_wide_null(&exe_clean);
    let wide_params = to_wide_null(&params);

    let _com = ComGuard::init_apartment();
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    sei.lpVerb = wide_verb.as_ptr();
    sei.lpFile = wide_file.as_ptr();
    sei.lpParameters = wide_params.as_ptr();
    sei.nShow = SW_HIDE;

    // SAFETY: All UTF-16 buffers outlive ShellExecuteExW and `cbSize` matches the struct size.
    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok == 0 {
        // SAFETY: Read thread-local error immediately after ShellExecuteExW returned FALSE.
        let code = unsafe { GetLastError() };
        if code == ERROR_CANCELLED {
            return Ok(ElevatedActionResultDto {
                ok: false,
                code: "cancelled".to_string(),
                message: "已取消管理员授权".to_string(),
                method: None,
            });
        }
        warn!(win32_error = code, "ShellExecuteExW(runas) failed");
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: if code == 5 { "gpo_blocked" } else { "error" }.to_string(),
            message: if code == 5 {
                "系统策略或安全软件阻止发起管理员授权，请联系管理员处理。".to_string()
            } else {
                format!("无法发起管理员授权（系统错误码 {code}）。")
            },
            method: None,
        });
    }

    if sei.hProcess.is_null() {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: "已发起授权，但无法等待执行结果，请点击「开始检测」确认实际状态。".to_string(),
            method: None,
        });
    }
    let handle = HandleGuard(sei.hProcess);

    // SAFETY: `handle.0` is a valid process handle returned by ShellExecuteExW.
    let wait_rc = unsafe { WaitForSingleObject(handle.0, 60_000) };
    if wait_rc == WAIT_TIMEOUT {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: "等待系统网络配置完成超时，请稍后点击「开始检测」核实状态。".to_string(),
            method: None,
        });
    }
    if wait_rc != WAIT_OBJECT_0 {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: "等待管理员操作结果时发生异常，请重新检测确认状态。".to_string(),
            method: None,
        });
    }

    let mut exit_code: u32 = 1;
    // SAFETY: Valid process handle after wait completed.
    unsafe {
        GetExitCodeProcess(handle.0, &mut exit_code);
    }

    if let Ok(raw) = std::fs::read_to_string(&result_path) {
        let cleaned = raw.trim().trim_start_matches('\u{FEFF}');
        if !cleaned.is_empty()
            && let Ok(dto) = serde_json::from_str::<ElevatedActionResultDto>(cleaned)
        {
            return Ok(dto);
        }
    }

    if exit_code == 0 {
        Ok(ElevatedActionResultDto {
            ok: true,
            code: "ok".to_string(),
            message: "已完成系统配置，正在刷新检测结果。".to_string(),
            method: None,
        })
    } else {
        Ok(ElevatedActionResultDto {
            ok: false,
            code: "error".to_string(),
            message: format!(
                "管理员辅助操作未完成（退出码 {exit_code}），可能被企业组策略或安全软件拦截。"
            ),
            method: None,
        })
    }
}

#[cfg(target_os = "windows")]
pub fn configure_windows_firewall(
    discovery_port: u16,
    quic_port: u16,
    include_public: bool,
) -> Result<ElevatedActionResultDto, String> {
    if discovery_port == 0 || quic_port == 0 {
        return Err("当前监听端口未就绪，请先重新检测网络后再试".to_string());
    }
    let args = vec![
        "firewall".to_string(),
        discovery_port.to_string(),
        quic_port.to_string(),
        if include_public { "1" } else { "0" }.to_string(),
    ];
    run_elevated_self_helper(&args)
}

#[cfg(not(target_os = "windows"))]
pub fn configure_windows_firewall(
    _discovery_port: u16,
    _quic_port: u16,
    _include_public: bool,
) -> Result<ElevatedActionResultDto, String> {
    Ok(ElevatedActionResultDto {
        ok: false,
        code: "unsupported".to_string(),
        message: "当前系统非 Windows，无需配置 Windows 防火墙规则。".to_string(),
        method: None,
    })
}

#[cfg(target_os = "windows")]
pub fn set_windows_network_profile_category(
    interface_index: u32,
    category: &str,
) -> Result<ElevatedActionResultDto, String> {
    if interface_index == 0 {
        return Err("无效的网卡索引，请先重新检测网络后再试".to_string());
    }
    let target = validate_switch_target_category(category)?;

    // Pre-check non-admin so DomainAuthenticated never triggers a UAC prompt.
    let profiles = query_network_profiles_non_admin();
    if profiles
        .iter()
        .any(|p| p.interface_index == interface_index && p.category == "DomainAuthenticated")
    {
        return Ok(ElevatedActionResultDto {
            ok: false,
            code: "domain_readonly".to_string(),
            message: "域网络（DomainAuthenticated）由企业域控统一管理，不支持切换级别。"
                .to_string(),
            method: None,
        });
    }

    let args = vec![
        "set-profile".to_string(),
        interface_index.to_string(),
        target.to_string(),
    ];
    run_elevated_self_helper(&args)
}

#[cfg(not(target_os = "windows"))]
pub fn set_windows_network_profile_category(
    _interface_index: u32,
    _category: &str,
) -> Result<ElevatedActionResultDto, String> {
    Ok(ElevatedActionResultDto {
        ok: false,
        code: "unsupported".to_string(),
        message: "当前系统非 Windows，不支持切换 Windows 网络级别。".to_string(),
        method: None,
    })
}

#[cfg(target_os = "windows")]
pub fn apply_windows_clock_offset(offset_ms: i64) -> Result<ElevatedActionResultDto, String> {
    if offset_ms.unsigned_abs() > MAX_CLOCK_OFFSET_ABS_MS as u64 {
        return Err("时间偏差超出 ±10 年安全限制，已拒绝校准".to_string());
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "当前系统时间早于 Unix 纪元，无法计算目标时间".to_string())?
        .as_millis();
    let now_i64 = i64::try_from(now_ms).map_err(|_| "当前系统时间超出范围".to_string())?;
    let target_ms = now_i64
        .checked_add(offset_ms)
        .ok_or_else(|| "计算目标时间溢出".to_string())?;
    let _ = unix_ms_to_systemtime(target_ms)?;

    let args = vec!["set-time".to_string(), offset_ms.to_string()];
    run_elevated_self_helper(&args)
}

#[cfg(not(target_os = "windows"))]
pub fn apply_windows_clock_offset(_offset_ms: i64) -> Result<ElevatedActionResultDto, String> {
    Ok(ElevatedActionResultDto {
        ok: false,
        code: "unsupported".to_string(),
        message: "当前系统非 Windows，不支持自动校准系统时间。".to_string(),
        method: None,
    })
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

    #[test]
    fn netsh_firewall_commands_are_idempotent_and_respect_profile_scope() {
        let plan = build_netsh_firewall_commands(
            r"\\?\D:\Program Files\Limes 办公\limes-desktop.exe",
            47681,
            47682,
            false,
        )
        .expect("build private,domain netsh cmds");
        assert_eq!(plan.delete_cmds.len(), 3);
        assert!(plan.delete_cmds[0].contains(&format!("name={FW_RULE_NAME_APP}")));
        assert!(plan.delete_cmds[1].contains(&format!("name={FW_RULE_NAME_DISCOVERY}")));
        assert!(plan.delete_cmds[2].contains(&format!("name={FW_RULE_NAME_QUIC}")));

        assert_eq!(plan.add_cmds.len(), 3);
        assert!(plan.add_cmds[0].contains(&"profile=private,domain".to_string()));
        assert!(
            plan.add_cmds[0]
                .contains(&r"program=D:\Program Files\Limes 办公\limes-desktop.exe".to_string())
        );
        assert!(plan.add_cmds[0].contains(&"dir=in".to_string()));
        assert!(plan.add_cmds[0].contains(&"action=allow".to_string()));
        assert!(plan.add_cmds[1].contains(&"protocol=UDP".to_string()));
        assert!(plan.add_cmds[1].contains(&"localport=47681".to_string()));
        assert!(plan.add_cmds[2].contains(&"localport=47682".to_string()));
        assert!(plan.add_cmds[2].contains(&"profile=private,domain".to_string()));

        let plan_any = build_netsh_firewall_commands(r"D:\Limes\limes.exe", 47681, 47682, true)
            .expect("build any profile netsh cmds");
        for cmd in &plan_any.add_cmds {
            assert!(cmd.contains(&"profile=any".to_string()));
        }

        // Deduplicates port rule when discovery and QUIC share the same port.
        let plan_same = build_netsh_firewall_commands(r"D:\Limes\limes.exe", 47681, 47681, false)
            .expect("dedup identical ports");
        assert_eq!(plan_same.add_cmds.len(), 2);

        assert!(build_netsh_firewall_commands("", 47681, 47682, false).is_err());
        assert!(build_netsh_firewall_commands(r"D:\Limes\limes.exe", 0, 47682, false).is_err());
        assert!(build_netsh_firewall_commands(r"D:\Limes\limes.exe", 47681, 0, false).is_err());
    }

    #[test]
    fn network_category_and_profile_parsing_handles_all_formats() {
        assert_eq!(
            parse_network_category(&serde_json::json!(0)),
            Some("Public")
        );
        assert_eq!(
            parse_network_category(&serde_json::json!(1)),
            Some("Private")
        );
        assert_eq!(
            parse_network_category(&serde_json::json!(2)),
            Some("DomainAuthenticated")
        );
        assert_eq!(
            parse_network_category(&serde_json::json!("public")),
            Some("Public")
        );
        assert_eq!(
            parse_network_category(&serde_json::json!("Private")),
            Some("Private")
        );
        assert_eq!(
            parse_network_category(&serde_json::json!("domainauthenticated")),
            Some("DomainAuthenticated")
        );
        assert_eq!(
            parse_network_category(&serde_json::json!("Domain")),
            Some("DomainAuthenticated")
        );
        assert_eq!(parse_network_category(&serde_json::json!(99)), None);
        assert_eq!(parse_network_category(&serde_json::json!("Unknown")), None);

        // Single JSON object (PS ConvertTo-Json quirk) and deduplication preserving domain fail-closed.
        let single = serde_json::json!({
            "InterfaceIndex": 22,
            "InterfaceAlias": "WLAN",
            "Name": "OfficeWiFi",
            "NetworkCategory": 1
        });
        let parsed_single = parse_network_profiles(&single);
        assert_eq!(parsed_single.len(), 1);
        assert_eq!(parsed_single[0].interface_index, 22);
        assert_eq!(parsed_single[0].category, "Private");

        let dup = serde_json::json!([
            { "InterfaceIndex": 16, "InterfaceAlias": "以太网", "Name": "Corp", "NetworkCategory": "Public" },
            { "InterfaceIndex": 16, "InterfaceAlias": "以太网", "Name": "Corp", "NetworkCategory": 2 },
            { "InterfaceIndex": 0, "InterfaceAlias": "Bad", "Name": "Bad", "NetworkCategory": 0 }
        ]);
        let parsed_dup = parse_network_profiles(&dup);
        assert_eq!(parsed_dup.len(), 1);
        assert_eq!(parsed_dup[0].category, "DomainAuthenticated");

        assert_eq!(
            validate_switch_target_category("private").unwrap(),
            "Private"
        );
        assert_eq!(validate_switch_target_category("PUBLIC").unwrap(), "Public");
        assert!(validate_switch_target_category("DomainAuthenticated").is_err());
        assert!(validate_switch_target_category("domain").is_err());
        assert!(build_set_net_profile_ps_command(0, "Private").is_err());
        assert_eq!(
            build_set_net_profile_ps_command(16, "Private").unwrap(),
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Set-NetConnectionProfile -InterfaceIndex 16 -NetworkCategory Private -ErrorAction Stop"
        );
    }

    #[test]
    fn firewall_coverage_detects_profile_mismatch_and_ignores_invalid_rules() {
        let exe = r"D:\Limes\limes-desktop.exe";

        // 1. Public active with Private-only rule MUST NOT report green!
        let priv_only = parse_firewall_rules(&serde_json::json!([
            {
                "Name": FW_RULE_NAME_APP,
                "Enabled": true,
                "Direction": 1,
                "Action": 1,
                "Profiles": FW_PROFILE_PRIVATE,
                "Protocol": 17,
                "LocalPorts": "*",
                "ApplicationName": r"d:\limes\limes-desktop.exe"
            }
        ]));
        let cov_pub = evaluate_firewall_coverage(
            FW_PROFILE_PUBLIC,
            FW_PROFILE_ALL,
            &priv_only,
            exe,
            47681,
            47682,
        );
        assert!(cov_pub.covered_profiles.is_empty());
        assert_eq!(cov_pub.uncovered_profiles, vec![FW_PROFILE_PUBLIC]);

        // 2. Dual-NIC (Private + Public) with Private-only rule reports Public uncovered.
        let cov_dual = evaluate_firewall_coverage(
            FW_PROFILE_PRIVATE | FW_PROFILE_PUBLIC,
            FW_PROFILE_ALL,
            &priv_only,
            exe,
            47681,
            47682,
        );
        assert_eq!(cov_dual.covered_profiles, vec![FW_PROFILE_PRIVATE]);
        assert_eq!(cov_dual.uncovered_profiles, vec![FW_PROFILE_PUBLIC]);

        // 3. `profile=any` (0x7FFF_FFFF) covers all active profiles.
        let any_rule = parse_firewall_rules(&serde_json::json!([
            {
                "Name": FW_RULE_NAME_APP,
                "Enabled": true,
                "Direction": "Inbound",
                "Action": "Allow",
                "Profiles": 0x7FFF_FFFF,
                "Protocol": 256,
                "LocalPorts": "",
                "ApplicationName": r"\\?\D:\Limes\limes-desktop.exe"
            }
        ]));
        let cov_all = evaluate_firewall_coverage(
            FW_PROFILE_PRIVATE | FW_PROFILE_PUBLIC | FW_PROFILE_DOMAIN,
            FW_PROFILE_ALL,
            &any_rule,
            exe,
            47681,
            47682,
        );
        assert!(cov_all.uncovered_profiles.is_empty());
        assert_eq!(cov_all.covered_profiles.len(), 3);

        // 4. Disabled, Outbound, TCP-only, UWP AppContainer (empty app + empty ports), and wrong-exe rules ignored.
        let noise_rules = parse_firewall_rules(&serde_json::json!([
            { "Name": "Limes Disabled", "Enabled": false, "Direction": 1, "Action": 1, "Profiles": 7, "Protocol": 17, "LocalPorts": "*", "ApplicationName": exe },
            { "Name": "Limes Outbound", "Enabled": true, "Direction": 2, "Action": 1, "Profiles": 7, "Protocol": 17, "LocalPorts": "*", "ApplicationName": exe },
            { "Name": "Limes TCP Only", "Enabled": true, "Direction": 1, "Action": 1, "Profiles": 7, "Protocol": 6, "LocalPorts": "*", "ApplicationName": exe },
            { "Name": "Microsoft Store", "Enabled": true, "Direction": 1, "Action": 1, "Profiles": 7, "Protocol": 256, "LocalPorts": "", "ApplicationName": "" },
            { "Name": "Limes Old Path", "Enabled": true, "Direction": 1, "Action": 1, "Profiles": 7, "Protocol": 17, "LocalPorts": "*", "ApplicationName": r"D:\Old\limes-desktop.exe" }
        ]));
        let cov_noise = evaluate_firewall_coverage(
            FW_PROFILE_PRIVATE,
            FW_PROFILE_PRIVATE,
            &noise_rules,
            exe,
            47681,
            47682,
        );
        assert_eq!(cov_noise.uncovered_profiles, vec![FW_PROFILE_PRIVATE]);
        assert_eq!(cov_noise.stale_exe_rule_count, 1);

        // 5. Explicit port-only rules covering both ports (including range) satisfy coverage.
        let port_rules = parse_firewall_rules(&serde_json::json!([
            { "Name": FW_RULE_NAME_DISCOVERY, "Enabled": true, "Direction": 1, "Action": 1, "Profiles": "Private,Public", "Protocol": "UDP", "LocalPorts": "47680-47681", "ApplicationName": "" },
            { "Name": FW_RULE_NAME_QUIC, "Enabled": true, "Direction": 1, "Action": 1, "Profiles": "Private,Public", "Protocol": 17, "LocalPorts": "47682,50000", "ApplicationName": "" }
        ]));
        let cov_ports = evaluate_firewall_coverage(
            FW_PROFILE_PRIVATE | FW_PROFILE_PUBLIC,
            FW_PROFILE_ALL,
            &port_rules,
            exe,
            47681,
            47682,
        );
        assert!(cov_ports.uncovered_profiles.is_empty());

        // 6. Explicit inbound Block rule overrides Allow on that profile.
        let mut with_block = any_rule;
        with_block.extend(parse_firewall_rules(&serde_json::json!([
            { "Name": "Block Limes", "Enabled": true, "Direction": 1, "Action": 0, "Profiles": FW_PROFILE_PUBLIC, "Protocol": 17, "LocalPorts": "*", "ApplicationName": exe }
        ])));
        let cov_block = evaluate_firewall_coverage(
            FW_PROFILE_PRIVATE | FW_PROFILE_PUBLIC,
            FW_PROFILE_ALL,
            &with_block,
            exe,
            47681,
            47682,
        );
        assert_eq!(cov_block.covered_profiles, vec![FW_PROFILE_PRIVATE]);
        assert_eq!(cov_block.blocked_profiles, vec![FW_PROFILE_PUBLIC]);
        assert_eq!(cov_block.uncovered_profiles, vec![FW_PROFILE_PUBLIC]);

        // 7. Error classification for GPO / access denied.
        let (code_gpo, _) = classify_network_error_message("Access is denied.", Some(5));
        assert_eq!(code_gpo, "gpo_blocked");
        let (code_pol, _) = classify_network_error_message("无法修改，受组策略管理", Some(1));
        assert_eq!(code_pol, "gpo_blocked");
    }

    #[test]
    fn unix_ms_to_systemtime_handles_leap_years_and_bounds() {
        // Lower bound: 2020-01-01T00:00:00.000Z (Wednesday = 3)
        let d2020 = unix_ms_to_systemtime(1_577_836_800_000).expect("2020-01-01");
        assert_eq!(
            d2020,
            UtcSystemTimeParts {
                year: 2020,
                month: 1,
                day_of_week: 3,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
                milliseconds: 0,
            }
        );

        // Leap day: 2024-02-29T23:59:59.987Z (Thursday = 4)
        let leap = unix_ms_to_systemtime(1_709_251_199_987).expect("2024-02-29");
        assert_eq!(leap.year, 2024);
        assert_eq!(leap.month, 2);
        assert_eq!(leap.day, 29);
        assert_eq!(leap.day_of_week, 4);
        assert_eq!(leap.hour, 23);
        assert_eq!(leap.minute, 59);
        assert_eq!(leap.second, 59);
        assert_eq!(leap.milliseconds, 987);

        // Day after leap day: 2024-03-01T00:00:00.000Z (Friday = 5)
        let mar1 = unix_ms_to_systemtime(1_709_251_200_000).expect("2024-03-01");
        assert_eq!(
            (mar1.year, mar1.month, mar1.day, mar1.day_of_week),
            (2024, 3, 1, 5)
        );

        // 2100 is NOT a leap year: 2100-02-28T00:00:00Z + 1 day -> 2100-03-01.
        let feb28_2100 = unix_ms_to_systemtime(4_107_456_000_000).expect("2100-02-28");
        assert_eq!(
            (feb28_2100.year, feb28_2100.month, feb28_2100.day),
            (2100, 2, 28)
        );
        let mar1_2100 = unix_ms_to_systemtime(4_107_456_000_000 + 86_400_000).expect("2100-03-01");
        assert_eq!(
            (mar1_2100.year, mar1_2100.month, mar1_2100.day),
            (2100, 3, 1)
        );

        // Upper bound: 2100-12-31T23:59:59.999Z
        let max_ok = unix_ms_to_systemtime(4_133_980_799_999).expect("2100-12-31");
        assert_eq!(
            (max_ok.year, max_ok.month, max_ok.day, max_ok.milliseconds),
            (2100, 12, 31, 999)
        );

        // Out of range rejected.
        assert!(unix_ms_to_systemtime(-1).is_err());
        assert!(unix_ms_to_systemtime(1_577_836_799_999).is_err()); // 2019-12-31
        assert!(unix_ms_to_systemtime(4_133_980_800_000).is_err()); // 2101-01-01
    }

    #[test]
    fn parse_w32tm_status_supports_english_chinese_and_domain() {
        let en_ntp = "\
Leap Indicator: 0(no warning)\n\
Stratum: 4 (secondary reference - syncd by (S)NTP)\n\
Source: time.windows.com,0x9\n";
        let (k, d, _) = parse_w32tm_status_output(en_ntp);
        assert_eq!(k, lm_proto::ClockSourceKind::ExternalNtp);
        assert!(!d);

        let en_cmos = "\
Leap Indicator: 3(not synchronized)\n\
Stratum: 0 (unspecified)\n\
Source: Local CMOS Clock\n";
        let (k2, d2, _) = parse_w32tm_status_output(en_cmos);
        assert_eq!(k2, lm_proto::ClockSourceKind::LocalCmos);
        assert!(!d2);

        let en_unsync_ntp = "\
Leap Indicator: 3(not synchronized)\n\
Stratum: 3 (secondary reference)\n\
Source: ntp.aliyun.com,0x8\n";
        let (k3, _, _) = parse_w32tm_status_output(en_unsync_ntp);
        assert_eq!(k3, lm_proto::ClockSourceKind::LocalCmos);

        let zh_ntp = "\
跃点指示符: 0(无警告)\n\
层次: 4 (次引用 - 与(S)NTP 同步)\n\
源: time.windows.com,0x9\n";
        let (k4, d4, _) = parse_w32tm_status_output(zh_ntp);
        assert_eq!(k4, lm_proto::ClockSourceKind::ExternalNtp);
        assert!(!d4);

        let zh_cmos = "\
跃点指示符：3(未同步)\n\
层次：0 (未指定)\n\
源：本地 CMOS 时钟\n";
        let (k5, d5, _) = parse_w32tm_status_output(zh_cmos);
        assert_eq!(k5, lm_proto::ClockSourceKind::LocalCmos);
        assert!(!d5);

        let domain = "\
Leap Indicator: 0(no warning)\n\
Stratum: 2 (secondary reference)\n\
Type: NT5DS\n\
Source: dc01.corp.local\n";
        let (k6, d6, _) = parse_w32tm_status_output(domain);
        assert_eq!(k6, lm_proto::ClockSourceKind::ExternalNtp);
        assert!(d6);

        let (k7, _, _) = parse_w32tm_status_output("");
        assert_eq!(k7, lm_proto::ClockSourceKind::LocalCmos);
    }

    #[test]
    fn flash_window_params_match_stop_background_foreground_and_preview() {
        const STOP: u32 = 0;
        const ALL: u32 = 3;
        const TIMERNOFG: u32 = 12;

        // Explicit stop always uses FLASHW_STOP with count 0 regardless of foreground state.
        assert_eq!(
            resolve_flash_window_params(Some(false), true, STOP, ALL, TIMERNOFG),
            (STOP, 0)
        );
        assert_eq!(
            resolve_flash_window_params(Some(false), false, STOP, ALL, TIMERNOFG),
            (STOP, 0)
        );
        // Background/minimized start flashes 5 times with FLASHW_ALL (no TIMER/TIMERNOFG)
        // so Windows keeps the taskbar icon steadily highlighted orange until focused/stopped.
        assert_eq!(
            resolve_flash_window_params(Some(true), false, STOP, ALL, TIMERNOFG),
            (ALL, 5)
        );
        // Foreground start and Settings preview use non-sticky 3-pulse FLASHW_ALL.
        assert_eq!(
            resolve_flash_window_params(Some(true), true, STOP, ALL, TIMERNOFG),
            (ALL, 3)
        );
        assert_eq!(
            resolve_flash_window_params(None, false, STOP, ALL, TIMERNOFG),
            (ALL, 3)
        );
        assert_eq!(
            resolve_flash_window_params(None, true, STOP, ALL, TIMERNOFG),
            (ALL, 3)
        );
    }
}
