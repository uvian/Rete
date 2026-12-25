//! Lightweight local Windows clipboard history watcher & native read/write helpers.
//!
//! - Uses `GetClipboardSequenceNumber()` (O(1) syscall) to detect clipboard changes with zero
//!   CPU/memory impact while idle.
//! - Honors Windows password-manager exclusion formats (`ExcludeClipboardContentFromMonitorProcessing`
//!   and `CanIncludeInClipboardHistory`) as well as App Lock state and optional heuristic secret filtering.
//! - Persists deduplicated text & PNG-compressed CAS images via `lm-storage` (`clipboard_history` +
//!   SQLite FTS5 `clipboard_history_fts`), capped at 100 non-pinned items.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lm_storage::{ClipboardContentKind, ClipboardHistoryRecord, DEFAULT_CLIPBOARD_HISTORY_LIMIT};
use tauri::{AppHandle, Emitter, Manager};
use tracing::{debug, warn};

use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

const MAX_CLIPBOARD_TEXT_BYTES: usize = 256 * 1024;
const MAX_CLIPBOARD_IMAGE_DIM: u32 = 1920;
const MAX_CLIPBOARD_DIB_BYTES: usize = 64 * 1024 * 1024;
const MAX_CLIPBOARD_DIB_PIXELS: u64 = 64_000_000;
pub const MAX_CLIPBOARD_FILE_PATHS: usize = 200;
pub const MAX_CLIPBOARD_SHARE_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const CLIPBOARD_SHARE_FILE_PREFIX: &str = "Rete_剪贴板_";
pub const CLIPBOARD_SHARE_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const CLIPBOARD_SHARE_REL_DIR: &str = "tmp/clipboard_share";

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
    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

    use super::{
        CapturedClipboard, MAX_CLIPBOARD_DIB_BYTES, MAX_CLIPBOARD_DIB_PIXELS,
        MAX_CLIPBOARD_FILE_PATHS, MAX_CLIPBOARD_IMAGE_DIM, MAX_CLIPBOARD_SHARE_IMAGE_BYTES,
        MAX_CLIPBOARD_TEXT_BYTES, filter_clipboard_file_paths,
    };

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
                            let flag = unsafe { std::ptr::read_unaligned(ptr as *const u32) };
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

    pub(super) fn dib_to_png(
        dib_bytes: &[u8],
        max_dim: Option<u32>,
    ) -> Option<(Vec<u8>, u32, u32)> {
        if dib_bytes.len() < 40 {
            return None;
        }
        let header_size =
            u32::from_le_bytes([dib_bytes[0], dib_bytes[1], dib_bytes[2], dib_bytes[3]]);
        if header_size < 40 || (header_size as usize) > dib_bytes.len() {
            return None;
        }
        let raw_w = i32::from_le_bytes([dib_bytes[4], dib_bytes[5], dib_bytes[6], dib_bytes[7]]);
        let raw_h = i32::from_le_bytes([dib_bytes[8], dib_bytes[9], dib_bytes[10], dib_bytes[11]]);
        let abs_w = raw_w.unsigned_abs();
        let abs_h = raw_h.unsigned_abs();
        let pixel_count = u64::from(abs_w).checked_mul(u64::from(abs_h))?;
        // Guard against malformed or RLE-compressed BMP decompression bombs.
        if abs_w == 0
            || abs_h == 0
            || abs_w > 16_384
            || abs_h > 16_384
            || pixel_count > MAX_CLIPBOARD_DIB_PIXELS
        {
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
        let resized = match max_dim {
            Some(limit) if img.width() > limit || img.height() > limit => {
                img.resize(limit, limit, image::imageops::FilterType::Triangle)
            }
            _ => img,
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
                    let copied = if (40..=MAX_CLIPBOARD_DIB_BYTES).contains(&size) {
                        // SAFETY: `ptr` is locked for `size` bytes.
                        Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec())
                    } else {
                        None
                    };
                    unsafe {
                        GlobalUnlock(handle);
                    }
                    if let Some(dib) = copied
                        && let Some((png_bytes, width, height)) =
                            dib_to_png(&dib, Some(MAX_CLIPBOARD_IMAGE_DIM))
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

    /// Reads plain UTF-16 text (`CF_UNICODETEXT`) directly from the Windows clipboard.
    /// Returns `Ok(None)` when the clipboard holds no text or only whitespace.
    pub fn read_plain_text() -> Result<Option<String>, String> {
        let _guard = open_clipboard_retry()?;
        // SAFETY: Clipboard is open on this thread.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT)) } == 0 {
            return Ok(None);
        }
        // SAFETY: Clipboard is open and `CF_UNICODETEXT` is available.
        let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT)) };
        if handle.is_null() {
            return Ok(None);
        }
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            return Ok(None);
        }
        let size = unsafe { GlobalSize(handle) };
        let u16_len = (size / 2).min(MAX_CLIPBOARD_TEXT_BYTES);
        // SAFETY: `ptr` is locked for at least `u16_len * 2` bytes.
        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, u16_len) };
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..end]);
        unsafe {
            GlobalUnlock(handle);
        }
        if text.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(text))
        }
    }

    /// Reads local file/folder paths from Windows clipboard `CF_HDROP`.
    /// Returns `Ok(vec![])` when the clipboard does not hold a file drop list.
    pub fn read_file_paths() -> Result<Vec<String>, String> {
        let _guard = open_clipboard_retry()?;
        // SAFETY: Clipboard is open on this thread.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP)) } == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: Clipboard is open and CF_HDROP is available; do NOT call `DragFinish` on
        // clipboard-owned handles.
        let handle = unsafe { GetClipboardData(u32::from(CF_HDROP)) };
        if handle.is_null() {
            return Ok(Vec::new());
        }
        let hdrop = handle as HDROP;
        // SAFETY: Querying count with `iFile = u32::MAX` and null buffer per Win32 spec.
        let total = unsafe { DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0) };
        if total == 0 {
            return Ok(Vec::new());
        }
        // Query a bounded margin above MAX_CLIPBOARD_FILE_PATHS in case leading entries no longer exist.
        let scan_limit = (total as usize).min(MAX_CLIPBOARD_FILE_PATHS.saturating_mul(2));
        let mut raw_paths = Vec::with_capacity(scan_limit.min(MAX_CLIPBOARD_FILE_PATHS));
        for idx in 0..scan_limit {
            let Ok(idx_u32) = u32::try_from(idx) else {
                break;
            };
            // SAFETY: Query required character count (excluding null terminator).
            let char_len = unsafe { DragQueryFileW(hdrop, idx_u32, std::ptr::null_mut(), 0) };
            if char_len == 0 || char_len > 32_768 {
                continue;
            }
            let buf_len = (char_len as usize).saturating_add(1);
            let mut buf = vec![0u16; buf_len];
            let Ok(buf_len_u32) = u32::try_from(buf_len) else {
                continue;
            };
            // SAFETY: `buf` is allocated with `char_len + 1` UTF-16 code units.
            let copied = unsafe { DragQueryFileW(hdrop, idx_u32, buf.as_mut_ptr(), buf_len_u32) };
            if copied == 0 {
                continue;
            }
            let valid_len = (copied as usize).min(buf.len());
            raw_paths.push(String::from_utf16_lossy(&buf[..valid_len]));
        }
        Ok(filter_clipboard_file_paths(
            raw_paths,
            MAX_CLIPBOARD_FILE_PATHS,
        ))
    }

    /// Reads an image from the Windows clipboard without downscaling (prefers registered `"PNG"`
    /// format for lossless alpha fidelity, falling back to `CF_DIB`).
    pub fn read_image_png_full() -> Result<Vec<u8>, String> {
        let _guard = open_clipboard_retry()?;

        // 1. Prefer registered lossless "PNG" format when available.
        let png_name = to_wide_null("PNG");
        // SAFETY: Null-terminated UTF-16 format name passed to Win32 `RegisterClipboardFormatW`.
        let fmt_png = unsafe { RegisterClipboardFormatW(png_name.as_ptr()) };
        if fmt_png != 0 && unsafe { IsClipboardFormatAvailable(fmt_png) } != 0 {
            let handle = unsafe { GetClipboardData(fmt_png) };
            if !handle.is_null() {
                let ptr = unsafe { GlobalLock(handle) };
                if !ptr.is_null() {
                    let size = unsafe { GlobalSize(handle) };
                    let copied = if (8..=MAX_CLIPBOARD_SHARE_IMAGE_BYTES).contains(&size) {
                        // SAFETY: `ptr` is locked for `size` bytes.
                        Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec())
                    } else {
                        None
                    };
                    unsafe {
                        GlobalUnlock(handle);
                    }
                    if let Some(png_bytes) = copied
                        && png_bytes.starts_with(&[0x89, b'P', b'N', b'G'])
                    {
                        return Ok(png_bytes);
                    }
                }
            }
        }

        // 2. Fallback to standard `CF_DIB` encoded to lossless PNG at full resolution.
        // SAFETY: Clipboard is open on this thread.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_DIB)) } != 0 {
            let handle = unsafe { GetClipboardData(u32::from(CF_DIB)) };
            if !handle.is_null() {
                let ptr = unsafe { GlobalLock(handle) };
                if !ptr.is_null() {
                    let size = unsafe { GlobalSize(handle) };
                    let copied = if (40..=MAX_CLIPBOARD_DIB_BYTES).contains(&size) {
                        // SAFETY: `ptr` is locked for `size` bytes.
                        Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec())
                    } else {
                        None
                    };
                    unsafe {
                        GlobalUnlock(handle);
                    }
                    if let Some(dib) = copied
                        && let Some((png_bytes, _, _)) = dib_to_png(&dib, None)
                    {
                        if png_bytes.len() > MAX_CLIPBOARD_SHARE_IMAGE_BYTES {
                            return Err(
                                "剪贴板图片超过 20 MB 限制，请保存为本地文件后发送".to_string()
                            );
                        }
                        return Ok(png_bytes);
                    }
                }
            }
        }

        Err("剪贴板中没有可用的图片内容".to_string())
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
                GlobalFree(hmem);
                return Err("锁定剪贴板内存失败".to_string());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, byte_len);
            GlobalUnlock(hmem);
            if SetClipboardData(u32::from(CF_UNICODETEXT), hmem as HANDLE).is_null() {
                GlobalFree(hmem);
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
        let dib = crate::screenshot::clipboard_img::encode_rgba_to_dib_v3(rgba.as_raw(), w, h)?;
        let png = crate::screenshot::clipboard_img::encode_rgba_to_png(rgba.as_raw(), w, h)?;
        crate::screenshot::clipboard_img::write_dual_format_image_to_clipboard(&dib, &png)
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
    pub fn read_plain_text() -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn read_file_paths() -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    pub fn read_image_png_full() -> Result<Vec<u8>, String> {
        Err("当前系统暂不支持读取系统剪贴板图片".to_string())
    }
    pub fn write_text(_text: &str) -> Result<u32, String> {
        Err("当前系统暂不支持本地剪贴板写入".to_string())
    }
    pub fn write_png_as_dib(_png_bytes: &[u8]) -> Result<u32, String> {
        Err("当前系统暂不支持本地剪贴板图片写入".to_string())
    }
}

pub fn write_text_to_system_clipboard(state: &DesktopAppState, text: &str) -> Result<(), String> {
    write_text_to_system_clipboard_with_seq(&state.clipboard_self_seq, text)
}

pub fn write_text_to_system_clipboard_with_seq(
    self_seq: &Arc<AtomicU32>,
    text: &str,
) -> Result<(), String> {
    let seq = win_impl::write_text(text)?;
    self_seq.store(seq, Ordering::Release);
    Ok(())
}

pub fn write_png_to_system_clipboard_with_seq(
    self_seq: &Arc<AtomicU32>,
    png_bytes: &[u8],
) -> Result<(), String> {
    let seq = win_impl::write_png_as_dib(png_bytes)?;
    self_seq.store(seq, Ordering::Release);
    Ok(())
}

/// Filters, deduplicates, validates existence, and bounds clipboard file drop paths.
pub fn filter_clipboard_file_paths(raw_paths: Vec<String>, max_count: usize) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in raw_paths {
        if out.len() >= max_count {
            break;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            continue;
        }
        if !Path::new(trimmed).exists() {
            continue;
        }
        let owned = trimmed.to_string();
        if seen.insert(owned.clone()) {
            out.push(owned);
        }
    }
    out
}

/// Reads plain text (`CF_UNICODETEXT`) directly from the OS clipboard.
/// Returns `Ok(None)` when the clipboard does not contain non-blank text.
pub fn read_clipboard_plain_text() -> Result<Option<String>, String> {
    win_impl::read_plain_text()
}

/// Reads local file/folder paths from Windows clipboard `CF_HDROP`.
/// Returns `Ok(vec![])` when the clipboard does not contain files.
pub fn read_clipboard_file_paths() -> Result<Vec<String>, String> {
    win_impl::read_file_paths()
}

/// Reads an image directly from the Windows clipboard (`PNG` or `CF_DIB`) at full resolution.
pub fn read_clipboard_image_png() -> Result<Vec<u8>, String> {
    win_impl::read_image_png_full()
}

fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || bytes.starts_with(&[0x89, b'P', b'N', b'G'])
    {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else {
        None
    }
}

fn resolve_clipboard_share_dir(data_dir: &Path) -> PathBuf {
    let mut dir = data_dir.to_path_buf();
    for segment in CLIPBOARD_SHARE_REL_DIR.split('/') {
        dir.push(segment);
    }
    dir
}

fn format_compact_timestamp(now: SystemTime, tz_offset_minutes: i32) -> String {
    let now_ms = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let formatted = lm_storage::format_timestamp_local(now_ms, tz_offset_minutes);
    // "YYYY-MM-DD HH:MM:SS" -> "YYYYMMDD_HHMMSS"
    let mut out = String::with_capacity(15);
    for ch in formatted.chars() {
        match ch {
            '-' | ':' => {}
            ' ' => out.push('_'),
            c => out.push(c),
        }
    }
    if out.is_empty() {
        "00000000_000000".to_string()
    } else {
        out
    }
}

/// Removes staged clipboard share files older than `max_age` from `dir`.
/// Only removes regular files created with [`CLIPBOARD_SHARE_FILE_PREFIX`].
pub fn cleanup_old_clipboard_share_files(dir: &Path, now: SystemTime, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with(CLIPBOARD_SHARE_FILE_PREFIX) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now.duration_since(modified).is_ok_and(|age| age > max_age)
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// Validates and persists clipboard image bytes under `<data_dir>/tmp/clipboard_share/` as
/// `Rete_剪贴板_{YYYYMMDD_HHMMSS}_{suffix}.{ext}`, cleaning up files older than 24 hours.
pub fn save_clipboard_image_bytes_to_dir(
    data_dir: &Path,
    bytes: &[u8],
    _file_name: Option<&str>,
    now: SystemTime,
    tz_offset_minutes: i32,
) -> Result<PathBuf, String> {
    if bytes.is_empty() {
        return Err("剪贴板图片内容为空".to_string());
    }
    if bytes.len() > MAX_CLIPBOARD_SHARE_IMAGE_BYTES {
        return Err("剪贴板图片超过 20 MB 限制，请保存为本地文件后发送".to_string());
    }
    let ext = detect_image_ext(bytes)
        .ok_or_else(|| "剪贴板内容不是受支持的图片格式（支持 PNG/JPG/WebP/GIF/BMP）".to_string())?;

    let share_dir = resolve_clipboard_share_dir(data_dir);
    std::fs::create_dir_all(&share_dir).map_err(|e| format!("创建剪贴板暂存目录失败：{e}"))?;

    let removed = cleanup_old_clipboard_share_files(&share_dir, now, CLIPBOARD_SHARE_MAX_AGE);
    if removed > 0 {
        debug!(removed, "cleaned expired clipboard share temp files");
    }

    let stamp = format_compact_timestamp(now, tz_offset_minutes);
    use std::io::Write;
    for _ in 0..16 {
        let ulid_str = ulid::Ulid::new().to_string().to_ascii_lowercase();
        let suffix_start = ulid_str.len().saturating_sub(6);
        let suffix = &ulid_str[suffix_start..];
        let file_name = format!("{CLIPBOARD_SHARE_FILE_PREFIX}{stamp}_{suffix}.{ext}");
        let target = share_dir.join(&file_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&target);
                    return Err(format!("写入剪贴板暂存图片失败：{err}"));
                }
                return Ok(target);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("创建剪贴板暂存图片失败：{err}")),
        }
    }

    Err("生成剪贴板暂存文件名失败，请稍后重试".to_string())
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
                    match state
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
                    {
                        Ok(_) => true,
                        Err(err) => {
                            warn!(%err, "failed persisting clipboard text history");
                            false
                        }
                    }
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
                        Ok((cas_rec, _)) => match state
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
                        {
                            Ok(_) => true,
                            Err(err) => {
                                warn!(%err, "failed persisting clipboard image history");
                                false
                            }
                        },
                        Err(err) => {
                            warn!(%err, "failed caching clipboard image in CAS");
                            false
                        }
                    }
                }
            };

            if stored
                && let Err(err) = app.emit(CORE_EVENT_CHANNEL, UiCoreEvent::ClipboardHistoryUpdated)
            {
                warn!(%err, "failed emitting ClipboardHistoryUpdated");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "limes_clipboard_test_{tag}_{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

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

    #[test]
    fn save_clipboard_image_temp_names_safely_and_cleans_expired_files() {
        let data_dir = make_temp_test_dir("save_and_clean");
        let share_dir = data_dir.join("tmp").join("clipboard_share");
        std::fs::create_dir_all(&share_dir).expect("create share dir");

        let now = SystemTime::now();
        // Minimal valid 1x1 PNG header payload for staging test.
        let png_bytes = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R',
        ];

        // Seed an expired staged file (> 24h) and an unrelated user file.
        let expired_path = share_dir.join("Rete_剪贴板_20260101_010101_old123.png");
        let unrelated_path = share_dir.join("keep_me.txt");
        std::fs::write(&expired_path, b"old").expect("write expired");
        std::fs::write(&unrelated_path, b"keep").expect("write unrelated");
        let old_time = now
            .checked_sub(Duration::from_secs(25 * 60 * 60))
            .expect("old time");
        std::fs::File::options()
            .write(true)
            .open(&expired_path)
            .expect("open expired")
            .set_modified(old_time)
            .expect("set old mtime");
        std::fs::File::options()
            .write(true)
            .open(&unrelated_path)
            .expect("open unrelated")
            .set_modified(old_time)
            .expect("set old mtime on unrelated");

        // Attempt path traversal via `file_name` — must be strictly ignored.
        let saved1 = save_clipboard_image_bytes_to_dir(
            &data_dir,
            &png_bytes,
            Some(r"..\..\evil.exe"),
            now,
            480,
        )
        .expect("save first image");
        let saved2 = save_clipboard_image_bytes_to_dir(
            &data_dir,
            &png_bytes,
            Some("screenshot.png"),
            now,
            480,
        )
        .expect("save second image");

        assert_ne!(saved1, saved2, "concurrent saves must not collide");
        for path in [&saved1, &saved2] {
            assert_eq!(path.parent(), Some(share_dir.as_path()));
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .expect("utf8 filename");
            assert!(name.starts_with(CLIPBOARD_SHARE_FILE_PREFIX));
            assert!(name.ends_with(".png"));
            assert!(!name.contains(".."));
            assert!(!name.contains("evil"));
            assert_eq!(std::fs::read(path).expect("read saved"), png_bytes);
        }

        // Expired staged image removed; unrelated file preserved.
        assert!(!expired_path.exists());
        assert!(unrelated_path.exists());

        // Rejects empty and non-image payloads.
        assert!(save_clipboard_image_bytes_to_dir(&data_dir, &[], None, now, 480).is_err());
        assert!(
            save_clipboard_image_bytes_to_dir(&data_dir, b"not-an-image", None, now, 480).is_err()
        );

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn filter_clipboard_file_paths_handles_empty_missing_dups_and_cap() {
        let dir = make_temp_test_dir("hdrop_filter");
        let file_a = dir.join("doc_a.txt");
        let sub_dir = dir.join("folder_b");
        std::fs::write(&file_a, b"a").expect("write file_a");
        std::fs::create_dir_all(&sub_dir).expect("create sub_dir");

        let a_str = file_a.to_string_lossy().into_owned();
        let b_str = sub_dir.to_string_lossy().into_owned();
        let missing_str = dir
            .join("does_not_exist.pdf")
            .to_string_lossy()
            .into_owned();

        // Empty list returns empty.
        assert!(filter_clipboard_file_paths(vec![], 200).is_empty());

        // Filters blanks, NULs, missing paths, deduplicates, and preserves folders.
        let filtered = filter_clipboard_file_paths(
            vec![
                "".to_string(),
                "   ".to_string(),
                format!("{a_str}\0bad"),
                missing_str,
                a_str.clone(),
                a_str.clone(),
                b_str.clone(),
            ],
            200,
        );
        assert_eq!(filtered, vec![a_str.clone(), b_str.clone()]);

        // Enforces upper bound cap.
        let mut many = Vec::new();
        for idx in 0..5 {
            let p = dir.join(format!("item_{idx}.txt"));
            std::fs::write(&p, b"x").expect("write item");
            many.push(p.to_string_lossy().into_owned());
        }
        let capped = filter_clipboard_file_paths(many, 3);
        assert_eq!(capped.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_image_ext_handles_supported_formats_and_rejects_noise() {
        assert_eq!(detect_image_ext(&[0x89, b'P', b'N', b'G']), Some("png"));
        assert_eq!(detect_image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(detect_image_ext(b"RIFF1234WEBPxxxx"), Some("webp"));
        assert_eq!(detect_image_ext(b"GIF89a..."), Some("gif"));
        assert_eq!(detect_image_ext(b"BM1234"), Some("bmp"));
        assert_eq!(detect_image_ext(b"MZ\x90\x00"), None);
        assert_eq!(detect_image_ext(b""), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn dib_to_png_rejects_pixel_count_bomb_and_allows_valid_dib() {
        // 10000 x 10000 = 100,000,000 pixels > 64,000,000 cap (each dim < 16,384).
        let mut bomb = vec![0u8; 44];
        bomb[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
        bomb[4..8].copy_from_slice(&10_000i32.to_le_bytes()); // biWidth
        bomb[8..12].copy_from_slice(&10_000i32.to_le_bytes()); // biHeight
        bomb[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
        bomb[14..16].copy_from_slice(&8u16.to_le_bytes()); // biBitCount
        bomb[16..20].copy_from_slice(&1u32.to_le_bytes()); // BI_RLE8
        assert!(win_impl::dib_to_png(&bomb, None).is_none());

        // Minimal valid 1x1 32bpp BI_RGB DIB must still decode cleanly.
        let mut valid = vec![0u8; 44];
        valid[0..4].copy_from_slice(&40u32.to_le_bytes());
        valid[4..8].copy_from_slice(&1i32.to_le_bytes());
        valid[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        valid[12..14].copy_from_slice(&1u16.to_le_bytes());
        valid[14..16].copy_from_slice(&32u16.to_le_bytes());
        valid[40..44].copy_from_slice(&[0x11, 0x22, 0x33, 0xFF]);
        let (png, w, h) = win_impl::dib_to_png(&valid, None).expect("valid 1x1 dib");
        assert_eq!((w, h), (1, 1));
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
    }
}
