//! Multi-monitor Per-Monitor V2 DPI-aware virtual desktop capture, DWM extended frame bounds
//! window enumeration, and native Win32 Save-As PNG dialog helper.

#![cfg(target_os = "windows")]

use std::path::PathBuf;

use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, GetMonitorInfoW, HBITMAP,
    HDC, HMONITOR, MONITORINFO, ReleaseDC, SRCCOPY, SelectObject,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic,
    IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    WS_EX_TOOLWINDOW,
};

use super::geometry::{MonitorInfo, ScreenRect};

/// Complete frozen snapshot of the multi-monitor virtual desktop plus monitor & window geometry.
pub struct DesktopCapture {
    pub virtual_bounds: ScreenRect,
    /// Full-resolution virtual desktop captured as premultiplied RGBA (`tiny_skia::Pixmap`).
    pub base_pixmap: Pixmap,
    /// Pre-darkened copy (`48%` brightness) for O(1) backdrop blitting during interactive redraws.
    pub dimmed_pixmap: Pixmap,
    pub monitors: Vec<MonitorInfo>,
    /// Visible non-cloaked top-level window bounds in Z-order (front-to-back), shadow-free via DWM.
    pub window_rects: Vec<ScreenRect>,
}

/// Enables Per-Monitor V2 DPI awareness on the current native UI thread so all screen coordinates,
/// window rects, and BitBlt captures operate in exact physical pixels across mixed-DPI displays.
pub fn enable_per_monitor_v2_for_thread() {
    // SAFETY: `SetThreadDpiAwarenessContext` is safe to invoke on any dedicated Win32 UI thread.
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Captures the entire virtual desktop spanning all connected monitors, enumerates each monitor's
/// effective DPI, and collects shadow-free window rectangles via `DWMWA_EXTENDED_FRAME_BOUNDS`.
pub fn capture_virtual_desktop() -> Result<DesktopCapture, String> {
    enable_per_monitor_v2_for_thread();

    // SAFETY: `GetSystemMetrics` queries standard virtual screen geometry metrics.
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    if vw <= 0 || vh <= 0 {
        return Err("无法获取有效的虚拟桌面尺寸".to_string());
    }

    let virtual_bounds = ScreenRect::new(vx, vy, vx.saturating_add(vw), vy.saturating_add(vh));
    let monitors = enumerate_monitors();
    let window_rects = enumerate_snap_windows(virtual_bounds);

    let pixel_bytes = (vw as usize)
        .checked_mul(vh as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "虚拟桌面画布尺寸溢出".to_string())?;

    let mut base_pixmap =
        Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "分配虚拟桌面画布内存失败".to_string())?;

    // SAFETY: Standard Win32 screen DC -> memory DIB section BitBlt lifecycle; every handle freed.
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return Err("无法获取桌面设备上下文 (GetDC)".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err("创建兼容内存 DC 失败".to_string());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: vw,
                biHeight: -vh, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed(); 1],
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(
            screen_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if hbmp.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err("创建桌面抓帧 DIB 失败".to_string());
        }

        let old_bmp = SelectObject(mem_dc, hbmp as _);
        let ok = BitBlt(
            mem_dc,
            0,
            0,
            vw,
            vh,
            screen_dc,
            vx,
            vy,
            SRCCOPY | CAPTUREBLT,
        );

        if ok != 0 {
            let src = std::slice::from_raw_parts(bits as *const u8, pixel_bytes);
            let dst = base_pixmap.data_mut();
            // Convert BGRA (opaque desktop) -> premultiplied RGBA8 (alpha = 255).
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }

        if !old_bmp.is_null() && old_bmp as isize != -1 {
            SelectObject(mem_dc, old_bmp);
        }
        DeleteObject(hbmp as _);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);

        if ok == 0 {
            return Err("桌面图像捕获失败 (BitBlt)".to_string());
        }
    }

    // Build pre-darkened overlay backdrop once (`rgb * 0.46`) for ultra-fast interactive redraws.
    let mut dimmed_pixmap =
        Pixmap::new(vw as u32, vh as u32).ok_or_else(|| "分配遮罩画布内存失败".to_string())?;
    for (s, d) in base_pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dimmed_pixmap.data_mut().as_chunks_mut::<4>().0.iter_mut())
    {
        d[0] = ((u16::from(s[0]) * 118) >> 8) as u8;
        d[1] = ((u16::from(s[1]) * 118) >> 8) as u8;
        d[2] = ((u16::from(s[2]) * 118) >> 8) as u8;
        d[3] = 255;
    }

    Ok(DesktopCapture {
        virtual_bounds,
        base_pixmap,
        dimmed_pixmap,
        monitors,
        window_rects,
    })
}

fn enumerate_monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        // SAFETY: `lparam` points to the caller's `Vec<MonitorInfo>` for the duration of `EnumDisplayMonitors`.
        let list = unsafe { &mut *(lparam as *mut Vec<MonitorInfo>) };
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let _ = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            list.push(MonitorInfo {
                bounds: ScreenRect::new(
                    mi.rcMonitor.left,
                    mi.rcMonitor.top,
                    mi.rcMonitor.right,
                    mi.rcMonitor.bottom,
                ),
                work_area: ScreenRect::new(
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                ),
                dpi: dpi_x.max(96),
            });
        }
        1
    }

    let mut monitors = Vec::new();
    // SAFETY: Synchronous callback with valid pointer to stack-local `monitors`.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_proc),
            (&mut monitors as *mut Vec<MonitorInfo>) as LPARAM,
        );
    }
    monitors
}

fn enumerate_snap_windows(virtual_bounds: ScreenRect) -> Vec<ScreenRect> {
    struct Ctx {
        bounds: ScreenRect,
        rects: Vec<ScreenRect>,
    }

    unsafe extern "system" fn enum_win_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to the stack-local `Ctx` during synchronous `EnumWindows`.
        let ctx = unsafe { &mut *(lparam as *mut Ctx) };
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return 1;
        }

        // Skip cloaked UWP/modern shell windows (e.g., hidden Settings/Calculator suspended frames).
        let mut cloaked: u32 = 0;
        let hr_cloak = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if hr_cloak == 0 && cloaked != 0 {
            return 1;
        }

        // Skip tiny helper tool windows.
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }

        // Query shadow-free physical window bounds via DWMWA_EXTENDED_FRAME_BOUNDS.
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        let hr_bounds = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut rc as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        };
        if hr_bounds != 0 && unsafe { GetWindowRect(hwnd, &mut rc) } == 0 {
            return 1;
        }

        let r = ScreenRect::new(rc.left, rc.top, rc.right, rc.bottom).intersect(ctx.bounds);
        // Ignore tiny 1px sentinel windows and full-virtual-desktop shell wallpaper host.
        if r.width() >= 24 && r.height() >= 24 && r != ctx.bounds {
            ctx.rects.push(r);
        }
        1
    }

    let mut ctx = Ctx {
        bounds: virtual_bounds,
        rects: Vec::with_capacity(64),
    };
    // SAFETY: Synchronous callback with valid pointer to stack-local `ctx`.
    unsafe {
        EnumWindows(Some(enum_win_proc), (&mut ctx as *mut Ctx) as LPARAM);
    }
    ctx.rects
}

/// Copies a premultiplied-RGBA `tiny_skia::Pixmap` into a 32bpp BGRA DIB pixel buffer.
pub fn copy_pixmap_rgba_to_bgra(pixmap: &Pixmap, dst_bgra: &mut [u8]) {
    let src = pixmap.data();
    let len = src.len().min(dst_bgra.len());
    for (s, d) in src[..len]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst_bgra[..len].as_chunks_mut::<4>().0.iter_mut())
    {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

/// Copies a sub-rectangle (in pixmap-local pixel coordinates) of a premultiplied-RGBA
/// `tiny_skia::Pixmap` into the matching region of an identically sized 32bpp BGRA DIB buffer.
pub fn copy_pixmap_rgba_to_bgra_rect(pixmap: &Pixmap, dst_bgra: &mut [u8], rect: ScreenRect) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let clipped = rect.clamp_to(ScreenRect::new(0, 0, pw, ph));
    if clipped.is_empty() {
        return;
    }
    let src = pixmap.data();
    let Some(expected) = (pw as usize)
        .checked_mul(ph as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return;
    };
    if src.len() < expected || dst_bgra.len() < expected {
        return;
    }
    let stride = (pw as usize) * 4;
    let x0 = (clipped.left as usize) * 4;
    let x1 = (clipped.right as usize) * 4;
    for y in clipped.top..clipped.bottom {
        let row_off = (y as usize) * stride;
        let s_row = &src[row_off + x0..row_off + x1];
        let d_row = &mut dst_bgra[row_off + x0..row_off + x1];
        for (s, d) in s_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(d_row.as_chunks_mut::<4>().0.iter_mut())
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
    }
}

/// Reusable zero-leak GDI region capturer for high-frequency scrolling screenshot sampling.
///
/// Allocates a single memory DC + 32bpp top-down DIB section matching `rect` once, then performs
/// fast `BitBlt` snapshots into a caller-owned straight RGBA8 buffer without per-frame GDI churn.
pub struct RegionCapturer {
    rect: ScreenRect,
    mem_dc: HDC,
    hbmp: HBITMAP,
    old_bmp: *mut std::ffi::c_void,
    bits: *const u8,
    byte_len: usize,
}

impl RegionCapturer {
    pub fn new(rect: ScreenRect) -> Result<Self, String> {
        let w = rect.width();
        let h = rect.height();
        if w <= 0 || h <= 0 {
            return Err("选区尺寸无效，无法初始化滚动抓帧器".to_string());
        }

        // SAFETY: Standard Win32 compatible DC + 32bpp top-down DIB section allocation.
        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("获取屏幕设备上下文失败".to_string());
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err("创建兼容内存 DC 失败".to_string());
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [std::mem::zeroed(); 1],
            };

            let byte_len = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or_else(|| {
                    DeleteDC(mem_dc);
                    ReleaseDC(std::ptr::null_mut(), screen_dc);
                    "滚动抓帧尺寸溢出".to_string()
                })?;

            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(
                screen_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            ReleaseDC(std::ptr::null_mut(), screen_dc);

            if hbmp.is_null() || bits.is_null() {
                DeleteDC(mem_dc);
                return Err("创建滚动抓帧 DIB 失败".to_string());
            }

            let old_bmp = SelectObject(mem_dc, hbmp as _);
            Ok(Self {
                rect,
                mem_dc,
                hbmp,
                old_bmp,
                bits: bits as *const u8,
                byte_len,
            })
        }
    }

    pub fn width(&self) -> u32 {
        self.rect.width() as u32
    }

    pub fn height(&self) -> u32 {
        self.rect.height() as u32
    }

    /// Captures the current screen pixels inside `self.rect` into `dst_rgba` (straight RGBA8, opaque).
    pub fn capture_into(&self, dst_rgba: &mut Vec<u8>) -> Result<(), String> {
        dst_rgba.resize(self.byte_len, 255);
        // SAFETY: Acquires fresh screen DC, BitBlts into our owned DIB section, converts BGRA -> RGBA8.
        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("获取屏幕上下文失败".to_string());
            }
            let ok = BitBlt(
                self.mem_dc,
                0,
                0,
                self.rect.width(),
                self.rect.height(),
                screen_dc,
                self.rect.left,
                self.rect.top,
                SRCCOPY | CAPTUREBLT,
            );
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            if ok == 0 {
                return Err("滚动抓帧失败 (BitBlt)".to_string());
            }

            let src = std::slice::from_raw_parts(self.bits, self.byte_len);
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_rgba.as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }
        Ok(())
    }
}

impl Drop for RegionCapturer {
    fn drop(&mut self) {
        // SAFETY: Restores original bitmap and frees owned GDI handles cleanly.
        unsafe {
            if !self.old_bmp.is_null() && self.old_bmp as isize != -1 {
                SelectObject(self.mem_dc, self.old_bmp);
            }
            DeleteObject(self.hbmp as _);
            DeleteDC(self.mem_dc);
        }
    }
}

/// Opens the native Windows Save-As PNG file dialog (`GetSaveFileNameW`) with zero WebView involvement.
pub fn show_native_save_png_dialog(owner: HWND, default_file_name: &str) -> Option<PathBuf> {
    let mut file_buf = vec![0u16; 1024];
    let default_w: Vec<u16> = default_file_name.encode_utf16().collect();
    let copy_len = default_w.len().min(file_buf.len() - 1);
    file_buf[..copy_len].copy_from_slice(&default_w[..copy_len]);

    let filter: Vec<u16> = "PNG 图片 (*.png)\0*.png\0所有文件 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let def_ext: Vec<u16> = "png\0".encode_utf16().collect();
    let title: Vec<u16> = "保存截图\0".encode_utf16().collect();

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.lpstrDefExt = def_ext.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    // SAFETY: All pointers in `ofn` stay alive for the synchronous duration of `GetSaveFileNameW`.
    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if ok == 0 {
        return None;
    }

    let end = file_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(file_buf.len());
    let path_str = String::from_utf16_lossy(&file_buf[..end]);
    if path_str.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(path_str))
    }
}
