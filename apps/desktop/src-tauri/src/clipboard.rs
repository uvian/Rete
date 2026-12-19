//! Lightweight local Windows clipboard history watcher & native read/write helpers.
//!
//! - Uses `GetClipboardSequenceNumber()` (O(1) syscall) to detect clipboard changes with zero
//!   CPU/memory impact while idle.
//! - Honors Windows password-manager exclusion formats (`ExcludeClipboardContentFromMonitorProcessing`
//!   and `CanIncludeInClipboardHistory`) as well as App Lock state and optional heuristic secret filtering.
//! - Persists deduplicated text & PNG-compressed CAS images via `lm-storage` (`clipboard_history` +
//!   SQLite FTS5 `clipboard_history_fts`), capped at 100 non-pinned items.

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lm_storage::{ClipboardContentKind, ClipboardHistoryRecord, DEFAULT_CLIPBOARD_HISTORY_LIMIT};
use tauri::{AppHandle, Emitter, Manager};
use tracing::debug;

use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

const MAX_CLIPBOARD_TEXT_BYTES: usize = 256 * 1024;
const MAX_CLIPBOARD_IMAGE_DIM: u32 = 1920;

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Heuristic filter to avoid accidentally saving obvious private keys, API tokens, or
/// single-token password-manager strings when `ignore_sensitive` is enabled.
pub fn is_likely_sensitive_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains("-----BEGIN ") && trimmed.contains("PRIVATE KEY-----") {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("bearer ") && trimmed.len() >= 32 && !trimmed.contains('\n') {
        return true;
    }
    if !trimmed.contains(char::is_whitespace) {
        // Common secret prefixes (API tokens / JWTs / AWS keys).
        if (trimmed.starts_with("sk-")
            || trimmed.starts_with("ghp_")
            || trimmed.starts_with("gho_")
            || trimmed.starts_with("glpat-")
            || trimmed.starts_with("AKIA"))
            && trimmed.len() >= 20
        {
            return true;
        }
        // JWT-like 3-part base64url token (`eyJ...`).
        if trimmed.starts_with("eyJ") && trimmed.split('.').count() == 3 && trimmed.len() >= 60 {
            return true;
        }
        // High-entropy password heuristic: 12..=64 ASCII-only single token without path/URL markers
        // containing all 4 character classes (upper, lower, digit, symbol).
        if trimmed.len() >= 12
            && trimmed.len() <= 64
            && trimmed.is_ascii()
            && !trimmed.contains("://")
            && !trimmed.contains('\\')
            && !trimmed.contains('/')
        {
            let has_upper = trimmed.bytes().any(|b| b.is_ascii_uppercase());
            let has_lower = trimmed.bytes().any(|b| b.is_ascii_lowercase());
            let has_digit = trimmed.bytes().any(|b| b.is_ascii_digit());
            let has_symbol = trimmed
                .bytes()
                .any(|b| b.is_ascii_punctuation() && b != b'-' && b != b'_' && b != b'.');
            if has_upper && has_lower && has_digit && has_symbol {
                return true;
            }
        }
    }
    false
}

#[derive(Debug)]
enum CapturedClipboard {
    Text(String),
    ImagePng {
        png_bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
}

#[cfg(target_os = "windows")]
mod win_impl {
    use std::io::Cursor;

    use image::ImageEncoder;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};

    use super::{CapturedClipboard, MAX_CLIPBOARD_IMAGE_DIM, MAX_CLIPBOARD_TEXT_BYTES};

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn sequence_number() -> u32 {
        // SAFETY: `GetClipboardSequenceNumber` is thread-safe and has no preconditions.
        unsafe { GetClipboardSequenceNumber() }
    }

    struct ClipboardGuard;

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            // SAFETY: Only constructed after a successful `OpenClipboard`.
            unsafe {
                CloseClipboard();
            }
        }
    }

    fn open_clipboard_retry() -> Result<ClipboardGuard, String> {
        for _ in 0..5 {
            // SAFETY: Passing null associates the open clipboard with the current task.
            let ok = unsafe { OpenClipboard(std::ptr::null_mut()) };
            if ok != 0 {
                return Ok(ClipboardGuard);
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        Err("剪贴板当前正被其他程序占用，请稍后重试".to_string())
    }

    fn is_excluded_by_os_format() -> bool {
        let exclude_name = to_wide_null("ExcludeClipboardContentFromMonitorProcessing");
        let can_include_name = to_wide_null("CanIncludeInClipboardHistory");
        // SAFETY: Null-terminated UTF-16 format names passed to Win32 `RegisterClipboardFormatW`.
        let fmt_exclude = unsafe { RegisterClipboardFormatW(exclude_name.as_ptr()) };
        let fmt_can_include = unsafe { RegisterClipboardFormatW(can_include_name.as_ptr()) };

        if fmt_exclude != 0 {
            // SAFETY: Clipboard is currently open on this thread.
            if unsafe { IsClipboardFormatAvailable(fmt_exclude) } != 0 {
                return true;
            }
        }
        if fmt_can_include != 0 {
            // SAFETY: Clipboard is currently open on this thread.
            if unsafe { IsClipboardFormatAvailable(fmt_can_include) } != 0 {
                let handle = unsafe { GetClipboardData(fmt_can_include) };
                if !handle.is_null() {
                    let ptr = unsafe { GlobalLock(handle) };
                    if !ptr.is_null() {
                        let size = unsafe { GlobalSize(handle) };
                        let excluded = if size >= 4 {
                            // SAFETY: Verified `size >= 4` and locked pointer is valid.
                            let flag = unsafe { *(ptr as *const u32) };
                            flag == 0
                        } else {
                            false
                        };
                        unsafe {
                            GlobalUnlock(handle);
                        }
                        if excluded {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn dib_to_png(dib_bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
        if dib_bytes.len() < 40 {
            return None;
        }
        let header_size =
            u32::from_le_bytes([dib_bytes[0], dib_bytes[1], dib_bytes[2], dib_bytes[3]]);
        if header_size < 40 || (header_size as usize) > dib_bytes.len() {
            return None;
        }
        let bit_count = u16::from_le_bytes([dib_bytes[14], dib_bytes[15]]);
        let compression =
            u32::from_le_bytes([dib_bytes[16], dib_bytes[17], dib_bytes[18], dib_bytes[19]]);
        let clr_used =
            u32::from_le_bytes([dib_bytes[32], dib_bytes[33], dib_bytes[34], dib_bytes[35]]);
        let palette_bytes = if clr_used > 0 {
            clr_used.saturating_mul(4)
        } else if bit_count <= 8 {
            (1u32 << bit_count).saturating_mul(4)
        } else if header_size == 40 && compression == 3 {
            // BI_BITFIELDS adds 3 DWORD color masks right after BITMAPINFOHEADER.
            12
        } else {
            0
        };

        let pixel_offset = 14u32
            .saturating_add(header_size)
            .saturating_add(palette_bytes);
        let file_size = 14u32.saturating_add(u32::try_from(dib_bytes.len()).ok()?);
        let mut bmp = Vec::with_capacity(14 + dib_bytes.len());
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&file_size.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&pixel_offset.to_le_bytes());
        bmp.extend_from_slice(dib_bytes);

        let img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?;
        let resized =
            if img.width() > MAX_CLIPBOARD_IMAGE_DIM || img.height() > MAX_CLIPBOARD_IMAGE_DIM {
                img.resize(
                    MAX_CLIPBOARD_IMAGE_DIM,
                    MAX_CLIPBOARD_IMAGE_DIM,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                img
            };
        let rgba = resized.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let mut png_bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
        encoder
            .write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8)
            .ok()?;
        Some((png_bytes, w, h))
    }

    pub fn read_current_clipboard(ignore_sensitive: bool) -> Option<CapturedClipboard> {
        let _guard = open_clipboard_retry().ok()?;
        if ignore_sensitive && is_excluded_by_os_format() {
            return None;
        }

        // 1. Prefer Unicode Text (`CF_UNICODETEXT`) when available.
        // SAFETY: Clipboard is open on this thread.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT)) } != 0 {
            let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT)) };
            if !handle.is_null() {
                let ptr = unsafe { GlobalLock(handle) };
                if !ptr.is_null() {
                    let size = unsafe { GlobalSize(handle) };
                    let u16_len = (size / 2).min(MAX_CLIPBOARD_TEXT_BYTES);
                    // SAFETY: `ptr` is locked for at least `size` bytes (`u16_len * 2`).
                    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, u16_len) };
                    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                    let text = String::from_utf16_lossy(&slice[..end]);
                    unsafe {
                        GlobalUnlock(handle);
                    }
                    if !text.trim().is_empty() && text.len() <= MAX_CLIPBOARD_TEXT_BYTES {
                        return Some(CapturedClipboard::Text(text));
                    }
                }
            }
        }

        // 2. Fallback to Bitmap image (`CF_DIB`).
        // SAFETY: Clipboard is open on this thread.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_DIB)) } != 0 {
            let handle = unsafe { GetClipboardData(u32::from(CF_DIB)) };
            if !handle.is_null() {
                let ptr = unsafe { GlobalLock(handle) };
                if !ptr.is_null() {
                    let size = unsafe { GlobalSize(handle) };
                    let copied = if (40..=32 * 1024 * 1024).contains(&size) {
                        // SAFETY: `ptr` is locked for `size` bytes.
                        Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec())
                    } else {
                        None
                    };
                    unsafe {
                        GlobalUnlock(handle);
                    }
                    if let Some(dib) = copied
                        && let Some((png_bytes, width, height)) = dib_to_png(&dib)
                    {
                        return Some(CapturedClipboard::ImagePng {
                            png_bytes,
                            width,
                            height,
                        });
                    }
                }
            }
        }

        None
    }

    pub fn write_text(text: &str) -> Result<u32, String> {
        let _guard = open_clipboard_retry()?;
        let wide = to_wide_null(text);
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        // SAFETY: Standard Win32 `EmptyClipboard` + `GlobalAlloc` + `SetClipboardData` lifecycle.
        unsafe {
            if EmptyClipboard() == 0 {
                return Err("清空剪贴板失败".to_string());
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem.is_null() {
                return Err("分配剪贴板内存失败".to_string());
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                return Err("锁定剪贴板内存失败".to_string());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, byte_len);
            GlobalUnlock(hmem);
            if SetClipboardData(u32::from(CF_UNICODETEXT), hmem as HANDLE).is_null() {
                return Err("写入剪贴板文本失败".to_string());
            }
        }
        Ok(sequence_number())
    }

    pub fn write_png_as_dib(png_bytes: &[u8]) -> Result<u32, String> {
        let img = image::ImageReader::new(Cursor::new(png_bytes))
            .with_guessed_format()
            .map_err(|e| format!("解析图片失败: {e}"))?
            .decode()
            .map_err(|e| format!("解码图片失败: {e}"))?;
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let row_bytes = (w as usize) * 4;
        let pixel_bytes = row_bytes * (h as usize);
        let total_len = 40 + pixel_bytes;

        let mut dib = Vec::with_capacity(total_len);
        // BITMAPINFOHEADER (40 bytes), bottom-up 32bpp BGRA
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(w as i32).to_le_bytes());
        dib.extend_from_slice(&(h as i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes()); // planes
        dib.extend_from_slice(&32u16.to_le_bytes()); // bitCount
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
        dib.extend_from_slice(&0i32.to_le_bytes());
        dib.extend_from_slice(&0i32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());

        for y in (0..h).rev() {
            for x in 0..w {
                let px = rgba.get_pixel(x, y);
                // Convert RGBA -> BGRA (pre-blended over white if transparent for better paste compat)
                let a = u16::from(px[3]);
                let blend = |c: u8| -> u8 { ((u16::from(c) * a + 255 * (255 - a)) / 255) as u8 };
                dib.push(blend(px[2]));
                dib.push(blend(px[1]));
                dib.push(blend(px[0]));
                dib.push(255);
            }
        }

        let _guard = open_clipboard_retry()?;
        // SAFETY: Standard Win32 `EmptyClipboard` + `GlobalAlloc` + `SetClipboardData(CF_DIB)`.
        unsafe {
            if EmptyClipboard() == 0 {
                return Err("清空剪贴板失败".to_string());
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, dib.len());
            if hmem.is_null() {
                return Err("分配剪贴板图片内存失败".to_string());
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                return Err("锁定剪贴板图片内存失败".to_string());
            }
            std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr as *mut u8, dib.len());
            GlobalUnlock(hmem);
            if SetClipboardData(u32::from(CF_DIB), hmem as HANDLE).is_null() {
                return Err("写入剪贴板图片失败".to_string());
            }
        }
        Ok(sequence_number())
    }
}

#[cfg(not(target_os = "windows"))]
mod win_impl {
    use super::CapturedClipboard;
    pub fn sequence_number() -> u32 {
        0
    }
    pub fn read_current_clipboard(_ignore_sensitive: bool) -> Option<CapturedClipboard> {
        None
    }
    pub fn write_text(_text: &str) -> Result<u32, String> {
        Err("当前系统暂不支持本地剪贴板写入".to_string())
    }
    pub fn write_png_as_dib(_png_bytes: &[u8]) -> Result<u32, String> {
        Err("当前系统暂不支持本地剪贴板图片写入".to_string())
    }
}

pub fn write_text_to_system_clipboard(state: &DesktopAppState, text: &str) -> Result<(), String> {
    let seq = win_impl::write_text(text)?;
    state.clipboard_self_seq.store(seq, Ordering::Release);
    Ok(())
}

pub fn write_png_to_system_clipboard(
    state: &DesktopAppState,
    png_bytes: &[u8],
) -> Result<(), String> {
    let seq = win_impl::write_png_as_dib(png_bytes)?;
    state.clipboard_self_seq.store(seq, Ordering::Release);
    Ok(())
}

/// Spawns the lightweight background OS clipboard history watcher.
pub fn spawn_clipboard_monitor(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_seq = win_impl::sequence_number();
        let mut ticker = tokio::time::interval(Duration::from_millis(850));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            ticker.tick().await;
            let seq = win_impl::sequence_number();
            if seq == 0 || seq == last_seq {
                continue;
            }
            last_seq = seq;

            let state = app.state::<DesktopAppState>();
            if state.clipboard_self_seq.load(Ordering::Acquire) == seq {
                continue;
            }
            if state.clipboard_paused.load(Ordering::Acquire) {
                continue;
            }
            if state.core.app_lock_status().locked {
                continue;
            }

            let ignore_sensitive = state.clipboard_ignore_sensitive.load(Ordering::Acquire);
            let captured = tokio::task::spawn_blocking(move || {
                win_impl::read_current_clipboard(ignore_sensitive)
            })
            .await
            .ok()
            .flatten();

            let Some(item) = captured else {
                continue;
            };

            let now_ms = now_unix_ms();
            let stored = match item {
                CapturedClipboard::Text(text) => {
                    if ignore_sensitive && is_likely_sensitive_text(&text) {
                        debug!("skipped sensitive-looking clipboard text");
                        continue;
                    }
                    let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
                    let byte_size = text.len() as u64;
                    state
                        .core
                        .storage()
                        .upsert_clipboard_entry(
                            ClipboardHistoryRecord {
                                entry_id: ulid::Ulid::new().to_string(),
                                content_kind: ClipboardContentKind::Text,
                                text_content: text,
                                cas_hash: None,
                                content_hash: hash,
                                byte_size,
                                is_pinned: false,
                                created_at: now_ms,
                                updated_at: now_ms,
                            },
                            DEFAULT_CLIPBOARD_HISTORY_LIMIT,
                        )
                        .await
                        .is_ok()
                }
                CapturedClipboard::ImagePng {
                    png_bytes,
                    width,
                    height,
                } => {
                    let byte_size = png_bytes.len() as u64;
                    match state
                        .core
                        .storage()
                        .put_cas_object(png_bytes, "image/png".to_string(), false, now_ms)
                        .await
                    {
                        Ok((cas_rec, _)) => state
                            .core
                            .storage()
                            .upsert_clipboard_entry(
                                ClipboardHistoryRecord {
                                    entry_id: ulid::Ulid::new().to_string(),
                                    content_kind: ClipboardContentKind::Image,
                                    text_content: format!("图片 {width}×{height}"),
                                    cas_hash: Some(cas_rec.hash.clone()),
                                    content_hash: cas_rec.hash,
                                    byte_size,
                                    is_pinned: false,
                                    created_at: now_ms,
                                    updated_at: now_ms,
                                },
                                DEFAULT_CLIPBOARD_HISTORY_LIMIT,
                            )
                            .await
                            .is_ok(),
                        Err(_) => false,
                    }
                }
            };

            if stored {
                let _ = app.emit(CORE_EVENT_CHANNEL, UiCoreEvent::ClipboardHistoryUpdated);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_filter_skips_secrets_without_blocking_normal_office_text() {
        assert!(is_likely_sensitive_text(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----"
        ));
        assert!(is_likely_sensitive_text(
            "sk-proj-abc1234567890XYZ987654321"
        ));
        assert!(is_likely_sensitive_text("Tr0ub4dor&3!XyZ"));
        assert!(!is_likely_sensitive_text(
            "明天下午三点在三楼会议室开施工图评审会"
        ));
        assert!(!is_likely_sensitive_text(
            r"\\192.168.10.5\共享图纸\B2配筋_v3.dwg"
        ));
        assert!(!is_likely_sensitive_text(
            "https://intranet.local/docs/report_2026.pdf"
        ));
        assert!(!is_likely_sensitive_text("Hello team, please review v2.3"));
    }
}
