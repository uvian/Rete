//! Dual-format (`CF_DIB` + `PNG`) lossless Windows clipboard image encoder & writer.
//!
//! Writing BOTH `CF_DIB` (standard 40-byte `BITMAPINFOHEADER`, bottom-up 32bpp BGRA) AND the
//! registered `"PNG"` clipboard format in a single clipboard transaction guarantees seamless
//! lossless `Ctrl+V` pasting into WeChat, QQ, WPS, Microsoft Word, browsers, and Limes itself.

use image::ImageEncoder;

/// Encodes straight RGBA8 pixels (`width * height * 4`) into a Windows `CF_DIB` payload
/// (`BITMAPINFOHEADER` 40 bytes + bottom-up 32bpp BGRA pixel rows, composited over white for
/// maximum compatibility with Win32 apps that ignore the 4th channel).
pub fn encode_rgba_to_dib_v3(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("图片尺寸无效（宽或高为 0）".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "图片尺寸溢出".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA 字节长度不匹配：期望 {expected}，实际 {}",
            rgba.len()
        ));
    }

    let pixel_bytes = u32::try_from(expected).map_err(|_| "图片体积超过 DIB 限制".to_string())?;
    let mut dib = Vec::with_capacity(40 + expected);

    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight > 0 => bottom-up
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount (32bpp)
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&pixel_bytes.to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    let stride = (width as usize) * 4;
    for y in (0..height as usize).rev() {
        let row = &rgba[y * stride..(y + 1) * stride];
        for px in row.as_chunks::<4>().0 {
            let a = u16::from(px[3]);
            if a == 255 {
                dib.push(px[2]);
                dib.push(px[1]);
                dib.push(px[0]);
                dib.push(255);
            } else {
                let blend = |c: u8| -> u8 { ((u16::from(c) * a + 255 * (255 - a)) / 255) as u8 };
                dib.push(blend(px[2]));
                dib.push(blend(px[1]));
                dib.push(blend(px[0]));
                dib.push(255);
            }
        }
    }

    Ok(dib)
}

/// Encodes straight RGBA8 pixels (`width * height * 4`) into lossless PNG bytes.
pub fn encode_rgba_to_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("图片尺寸无效（宽或高为 0）".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "图片尺寸溢出".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA 字节长度不匹配：期望 {expected}，实际 {}",
            rgba.len()
        ));
    }

    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    encoder
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG 编码失败：{e}"))?;
    Ok(png)
}

#[cfg(target_os = "windows")]
struct ClipboardGuard;

#[cfg(target_os = "windows")]
impl ClipboardGuard {
    fn open() -> Result<Self, String> {
        use windows_sys::Win32::System::DataExchange::OpenClipboard;

        for _ in 0..8 {
            // SAFETY: Opening clipboard with null HWND associates it with the current task.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        Err("剪贴板当前正被其他程序占用，请稍后重试".to_string())
    }
}

#[cfg(target_os = "windows")]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::DataExchange::CloseClipboard;

        // SAFETY: Constructed only after a successful `OpenClipboard`.
        unsafe {
            CloseClipboard();
        }
    }
}

/// Writes BOTH `CF_DIB` and `"PNG"` formats into the Windows clipboard atomically and returns
/// the new clipboard sequence number.
#[cfg(target_os = "windows")]
pub fn write_dual_format_image_to_clipboard(
    dib_bytes: &[u8],
    png_bytes: &[u8],
) -> Result<u32, String> {
    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
    use windows_sys::Win32::System::DataExchange::{
        EmptyClipboard, GetClipboardSequenceNumber, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::CF_DIB;

    if dib_bytes.is_empty() || png_bytes.is_empty() {
        return Err("剪贴板图片数据为空".to_string());
    }

    let _guard = ClipboardGuard::open()?;

    let set_format_bytes = |format: u32, bytes: &[u8]| -> Result<(), String> {
        // SAFETY: Allocates moveable global memory, copies payload, unlocks, and transfers ownership
        // to the Windows clipboard on `SetClipboardData` success (or frees it on failure).
        unsafe {
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if hmem.is_null() {
                return Err("分配剪贴板内存失败".to_string());
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                GlobalFree(hmem);
                return Err("锁定剪贴板内存失败".to_string());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
            GlobalUnlock(hmem);
            if SetClipboardData(format, hmem as HANDLE).is_null() {
                GlobalFree(hmem);
                return Err(format!("写入剪贴板格式 {format} 失败"));
            }
        }
        Ok(())
    };

    // SAFETY: Clipboard is open on this thread.
    if unsafe { EmptyClipboard() } == 0 {
        return Err("清空剪贴板失败".to_string());
    }

    // 1) Write standard CF_DIB (WeChat, QQ, WPS, Word, Paint).
    set_format_bytes(u32::from(CF_DIB), dib_bytes)?;

    // 2) Write registered "PNG" format (Chromium/WebView2, browsers, Limes composer, modern apps).
    let png_name: Vec<u16> = "PNG\0".encode_utf16().collect();
    // SAFETY: Null-terminated UTF-16 clipboard format name.
    let png_fmt = unsafe { RegisterClipboardFormatW(png_name.as_ptr()) };
    if png_fmt != 0 {
        set_format_bytes(png_fmt, png_bytes)?;
    }

    // SAFETY: Thread-safe sequence counter read.
    Ok(unsafe { GetClipboardSequenceNumber() })
}

#[cfg(not(target_os = "windows"))]
pub fn write_dual_format_image_to_clipboard(
    _dib_bytes: &[u8],
    _png_bytes: &[u8],
) -> Result<u32, String> {
    Err("当前平台不支持原生 Windows 双格式剪贴板写入".to_string())
}

/// Writes plain UTF-16 text (`CF_UNICODETEXT`, normalized to CRLF + NUL) to the Windows clipboard.
#[cfg(target_os = "windows")]
pub fn write_text_to_clipboard(text: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    let normalized = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    let wide: Vec<u16> = normalized.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide
        .len()
        .checked_mul(std::mem::size_of::<u16>())
        .ok_or_else(|| "剪贴板文本过长".to_string())?;

    let _guard = ClipboardGuard::open()?;
    // SAFETY: Clipboard is open on this thread; allocates moveable global memory, writes UTF-16
    // NUL-terminated buffer, and transfers ownership to Windows on `SetClipboardData` success.
    unsafe {
        if EmptyClipboard() == 0 {
            return Err("清空剪贴板失败".to_string());
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            return Err("分配剪贴板文本内存失败".to_string());
        }
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            GlobalFree(hmem);
            return Err("锁定剪贴板文本内存失败".to_string());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
        GlobalUnlock(hmem);
        if SetClipboardData(u32::from(CF_UNICODETEXT), hmem as HANDLE).is_null() {
            GlobalFree(hmem);
            return Err("写入剪贴板文本失败".to_string());
        }
    }
    Ok(())
}

/// Reads plain UTF-16 text (`CF_UNICODETEXT`) from the Windows clipboard, normalizing line
/// endings to `\n` and stripping non-newline control characters.
#[cfg(target_os = "windows")]
pub fn read_text_from_clipboard() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::GetClipboardData;
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    let _guard = ClipboardGuard::open().ok()?;
    // SAFETY: Clipboard is open on this thread; handle returned by `GetClipboardData` is owned by
    // the system and must only be locked/read/unlocked (never freed).
    unsafe {
        let hmem = GetClipboardData(u32::from(CF_UNICODETEXT));
        if hmem.is_null() {
            return None;
        }
        let size_bytes = GlobalSize(hmem);
        let u16_cap = size_bytes / std::mem::size_of::<u16>();
        if u16_cap == 0 {
            return None;
        }
        let ptr = GlobalLock(hmem).cast::<u16>();
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr, u16_cap);
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let raw = String::from_utf16_lossy(&slice[..end]);
        GlobalUnlock(hmem);
        let normalized = sanitize_clipboard_text(&raw);
        (!normalized.is_empty()).then_some(normalized)
    }
}

#[cfg(not(target_os = "windows"))]
pub fn write_text_to_clipboard(_text: &str) -> Result<(), String> {
    Err("当前平台不支持原生 Windows 剪贴板文本写入".to_string())
}

#[cfg(not(target_os = "windows"))]
pub fn read_text_from_clipboard() -> Option<String> {
    None
}

fn sanitize_clipboard_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect()
}

/// Convenience helper: encodes straight RGBA8 into both `CF_DIB` and `PNG` and writes them
/// atomically to the Windows clipboard.
pub fn write_rgba_to_clipboard_dual(rgba: &[u8], width: u32, height: u32) -> Result<u32, String> {
    let dib = encode_rgba_to_dib_v3(rgba, width, height)?;
    let png = encode_rgba_to_png(rgba, width, height)?;
    write_dual_format_image_to_clipboard(&dib, &png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_v3_encoding_produces_valid_bottom_up_bgra_bitmap_header() {
        // 2x2 image:
        // Row 0 (top):    Red (255,0,0,255), Green (0,255,0,255)
        // Row 1 (bottom): Blue (0,0,255,255), Semi-transparent Black (0,0,0,128)
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, // top row
            0, 0, 255, 255, 0, 0, 0, 128, // bottom row
        ];
        let dib = encode_rgba_to_dib_v3(&rgba, 2, 2).expect("encode dib");
        assert_eq!(dib.len(), 40 + 16);

        // Verify BITMAPINFOHEADER fields.
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[12..14].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        assert_eq!(u32::from_le_bytes(dib[16..20].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(dib[20..24].try_into().unwrap()), 16);

        // Bottom-up row 0 in DIB corresponds to source row 1: Blue (BGRA: 255,0,0,255)
        assert_eq!(&dib[40..44], &[255, 0, 0, 255]);
        // Semi-transparent black blended over white => ~127 gray.
        assert!((126..=128).contains(&dib[44]));
        assert_eq!(dib[47], 255);

        // Bottom-up row 1 in DIB corresponds to source row 0: Red (BGRA: 0,0,255,255), Green (0,255,0,255)
        assert_eq!(&dib[48..52], &[0, 0, 255, 255]);
        assert_eq!(&dib[52..56], &[0, 255, 0, 255]);
    }

    #[test]
    fn png_encoding_roundtrips_losslessly() {
        let rgba = vec![
            10, 20, 30, 255, 40, 50, 60, 200, 70, 80, 90, 255, 100, 110, 120, 255,
        ];
        let png = encode_rgba_to_png(&rgba, 2, 2).expect("encode png");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));

        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .expect("decode png")
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (2, 2));
        assert_eq!(decoded.as_raw(), &rgba);
    }

    #[test]
    fn rejects_invalid_dimensions_and_buffer_lengths() {
        assert!(encode_rgba_to_dib_v3(&[], 0, 10).is_err());
        assert!(encode_rgba_to_png(&[0; 8], 2, 2).is_err());
        assert!(write_dual_format_image_to_clipboard(&[], b"png").is_err());
        assert!(write_dual_format_image_to_clipboard(b"dib", &[]).is_err());
    }

    #[test]
    fn sanitize_clipboard_text_normalizes_newlines_and_strips_control_chars() {
        let input = "第一行\r\n第二行\r第三行\t制表\x00\x07\x1B\n末行";
        assert_eq!(
            sanitize_clipboard_text(input),
            "第一行\n第二行\n第三行制表\n末行"
        );
    }
}
