//! Shared Windows native GPU rendering infrastructure based on Direct3D 11, DXGI Flip-Model,
//! Direct2D 1.1, DirectComposition, and DirectWrite.
//!
//! Designed for reuse across native screenshot surfaces (`pin_win.rs` in Session 15A, and overlay
//! surfaces in Session 15B/15C):
//! - Zero external network dependency, zero WebView2, zero `WS_EX_LAYERED` mixing.
//! - Hardware-first initialization with seamless `D3D_DRIVER_TYPE_WARP` software GPU fallback so
//!   headless CI runners and driverless VMs still run the exact same Direct2D/DComp pipeline.
//! - Safe COM reference-release ordering around `ResizeBuffers` and `Drop`.

#![cfg(target_os = "windows")]

use std::borrow::Cow;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{HWND, S_FALSE, S_OK};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_9_1, D3D_FEATURE_LEVEL_9_3,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::core::{Error, HRESULT, Interface, PCWSTR};

/// RAII guard for single-threaded COM apartment initialization (`COINIT_APARTMENTTHREADED`).
///
/// Only calls `CoUninitialize()` on `Drop` when this guard itself returned `S_OK` or `S_FALSE`.
pub struct ComApartmentGuard {
    should_uninit: bool,
    _not_send_sync: PhantomData<*const ()>,
}

impl ComApartmentGuard {
    pub fn init() -> Result<Self, String> {
        // SAFETY: Initializes STA COM apartment on the calling UI thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                should_uninit: true,
                _not_send_sync: PhantomData,
            })
        } else {
            // `RPC_E_CHANGED_MODE` (0x80010106) indicates COM is already initialized on this thread
            // in MTA mode; callers must not call `CoUninitialize()` in that case.
            Err(format!(
                "初始化 COM 套间失败 (HRESULT=0x{:08X})",
                hr.0 as u32
            ))
        }
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Paired strictly with a successful `CoInitializeEx` on this exact thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Active Direct3D 11 driver backend selected during [`GpuContext::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuBackendKind {
    Hardware,
    Warp,
}

/// Direct2D error indicating the underlying render target must be recreated (e.g. driver reset).
const D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899_000C_u32 as i32);

/// Monotonically increasing generation counter assigned to every newly created [`GpuContext`]
/// so sibling windows detect device-lost rebuilds without cascading redundant resets.
static NEXT_GPU_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Single-threaded shared GPU context reused across all native windows on the same UI thread.
///
/// Cloning is cheap (COM `AddRef` only) so callers never need to hold a `RefCell` borrow across
/// Win32 message dispatch or re-entrant window calls.
#[derive(Clone)]
pub struct GpuContext {
    #[allow(dead_code)]
    pub d3d_device: ID3D11Device,
    pub dxgi_device: IDXGIDevice,
    pub dxgi_factory: IDXGIFactory2,
    #[allow(dead_code)]
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub dcomp_device: IDCompositionDevice,
    pub dwrite_factory: IDWriteFactory,
    pub backend: GpuBackendKind,
    pub generation: u64,
}

impl GpuContext {
    /// Creates a shared D3D11 + Direct2D 1.1 + DirectComposition + DirectWrite GPU context.
    ///
    /// Attempts `D3D_DRIVER_TYPE_HARDWARE` first and seamlessly falls back to `D3D_DRIVER_TYPE_WARP`
    /// (Windows built-in SIMD software GPU) if hardware device creation fails.
    pub fn new() -> Result<Self, String> {
        let (d3d_device, backend) = create_d3d11_device_with_fallback()?;
        let dxgi_device: IDXGIDevice = d3d_device
            .cast()
            .map_err(|e| format!("查询 IDXGIDevice 失败：{e}"))?;
        // SAFETY: `dxgi_device` is a valid device created on this thread.
        let dxgi_adapter: IDXGIAdapter = unsafe {
            dxgi_device
                .GetAdapter()
                .map_err(|e| format!("获取 IDXGIAdapter 失败：{e}"))?
        };
        // SAFETY: Queries the parent `IDXGIFactory2` associated with this adapter.
        let dxgi_factory: IDXGIFactory2 = unsafe {
            dxgi_adapter
                .GetParent()
                .map_err(|e| format!("获取 IDXGIFactory2 失败：{e}"))?
        };
        // SAFETY: Single-threaded D2D1 factory matching our STA Win32 window thread.
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|e| format!("创建 ID2D1Factory1 失败：{e}"))?;
        // SAFETY: Binds the D2D1 device to the underlying DXGI device.
        let d2d_device: ID2D1Device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }
            .map_err(|e| format!("创建 ID2D1Device 失败：{e}"))?;
        // SAFETY: Creates DirectComposition device bound to the same DXGI device.
        let dcomp_device: IDCompositionDevice =
            unsafe { DCompositionCreateDevice(&dxgi_device) }
                .map_err(|e| format!("创建 IDCompositionDevice 失败：{e}"))?;
        // SAFETY: Creates shared DirectWrite factory for crisp anti-aliased HUD text.
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|e| format!("创建 IDWriteFactory 失败：{e}"))?;

        let generation = NEXT_GPU_GENERATION.fetch_add(1, Ordering::Relaxed);
        tracing::info!(
            ?backend,
            generation,
            "Initialized shared native GPU Direct2D/DComp context"
        );

        Ok(Self {
            d3d_device,
            dxgi_device,
            dxgi_factory,
            d2d_factory,
            d2d_device,
            dcomp_device,
            dwrite_factory,
            backend,
            generation,
        })
    }

    /// Returns `true` when `err` signals a GPU driver reset or adapter removal.
    pub fn is_device_lost(err: &Error) -> bool {
        Self::is_device_lost_hr(err.code())
    }

    /// Returns `true` when `err` signals a GPU driver reset, adapter removal, or lost D2D target.
    pub fn is_device_lost_or_recreate(err: &Error) -> bool {
        Self::is_device_lost_hr(err.code()) || err.code() == D2DERR_RECREATE_TARGET
    }

    /// Returns `true` when `hr` equals `DXGI_ERROR_DEVICE_REMOVED` or `DXGI_ERROR_DEVICE_RESET`.
    pub fn is_device_lost_hr(hr: HRESULT) -> bool {
        hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET
    }

    /// Converts straight RGBA8 pixels to premultiplied BGRA8 once and uploads them into GPU memory
    /// as an `ID2D1Bitmap1` (`96 DPI`, 1 DIP == 1 physical pixel).
    pub fn upload_rgba8_to_d2d_bitmap(
        &self,
        dc: &ID2D1DeviceContext,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<ID2D1Bitmap1, String> {
        if width == 0 || height == 0 {
            return Err("无法上传 GPU 纹理：图片尺寸无效".to_string());
        }
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "无法上传 GPU 纹理：图片尺寸溢出".to_string())?;
        if rgba.len() != expected_len {
            return Err(format!(
                "无法上传 GPU 纹理：RGBA 字节长度不匹配（期望 {expected_len}，实际 {}）",
                rgba.len()
            ));
        }
        // Clamp oversized images (e.g., long scrolling screenshots on legacy GPUs) to the device limit
        // using a lightweight straight-alpha-safe box filter without mutating the caller's buffer.
        // SAFETY: Queries the maximum 2D bitmap dimension supported by this D2D device context.
        let max_dim = unsafe { dc.GetMaximumBitmapSize() }.max(2048);
        let (upload_rgba, upload_w, upload_h): (Cow<'_, [u8]>, u32, u32) =
            if width > max_dim || height > max_dim {
                let scale = (f64::from(max_dim) / f64::from(width))
                    .min(f64::from(max_dim) / f64::from(height));
                let dst_w = ((f64::from(width) * scale).floor() as u32).clamp(1, max_dim);
                let dst_h = ((f64::from(height) * scale).floor() as u32).clamp(1, max_dim);
                tracing::info!(
                    src_w = width,
                    src_h = height,
                    dst_w,
                    dst_h,
                    max_dim,
                    "Downsampling oversized image to fit GPU maximum bitmap size"
                );
                (
                    Cow::Owned(downsample_rgba8_box(rgba, width, height, dst_w, dst_h)),
                    dst_w,
                    dst_h,
                )
            } else {
                (Cow::Borrowed(rgba), width, height)
            };

        let pitch = upload_w
            .checked_mul(4)
            .ok_or_else(|| "无法上传 GPU 纹理：行字节步长溢出".to_string())?;

        let bgra = rgba_to_premultiplied_bgra(&upload_rgba)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
            width: upload_w,
            height: upload_h,
        };

        // SAFETY: `bgra` has exact length `pitch * upload_h` and lives for the synchronous copy.
        unsafe { dc.CreateBitmap(size, Some(bgra.as_ptr().cast()), pitch, &props) }
            .map_err(|e| format!("上传 RGBA 纹理至 GPU 失败：{e}"))
    }

    /// Uploads **already-premultiplied** RGBA8 pixels (e.g. `tiny_skia::Pixmap`) into GPU memory
    /// as an `ID2D1Bitmap1` (`96 DPI`, 1 DIP == 1 physical pixel) with a pure `R <-> B` channel swap
    /// and zero double-premultiplication.
    pub fn upload_premultiplied_rgba8_to_d2d_bitmap(
        &self,
        dc: &ID2D1DeviceContext,
        premul_rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<ID2D1Bitmap1, String> {
        if width == 0 || height == 0 {
            return Err("无法上传 GPU 纹理：图片尺寸无效".to_string());
        }
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "无法上传 GPU 纹理：图片尺寸溢出".to_string())?;
        if premul_rgba.len() != expected_len {
            return Err(format!(
                "无法上传 GPU 纹理：预乘 RGBA 字节长度不匹配（期望 {expected_len}，实际 {}）",
                premul_rgba.len()
            ));
        }

        // SAFETY: Queries the maximum 2D bitmap dimension supported by this D2D device context.
        let max_dim = unsafe { dc.GetMaximumBitmapSize() }.max(2048);
        let (upload_rgba, upload_w, upload_h): (Cow<'_, [u8]>, u32, u32) =
            if width > max_dim || height > max_dim {
                let scale = (f64::from(max_dim) / f64::from(width))
                    .min(f64::from(max_dim) / f64::from(height));
                let dst_w = ((f64::from(width) * scale).floor() as u32).clamp(1, max_dim);
                let dst_h = ((f64::from(height) * scale).floor() as u32).clamp(1, max_dim);
                tracing::info!(
                    src_w = width,
                    src_h = height,
                    dst_w,
                    dst_h,
                    max_dim,
                    "Downsampling oversized premultiplied image to fit GPU maximum bitmap size"
                );
                (
                    Cow::Owned(downsample_premultiplied_rgba8_box(
                        premul_rgba,
                        width,
                        height,
                        dst_w,
                        dst_h,
                    )),
                    dst_w,
                    dst_h,
                )
            } else {
                (Cow::Borrowed(premul_rgba), width, height)
            };

        let pitch = upload_w
            .checked_mul(4)
            .ok_or_else(|| "无法上传 GPU 纹理：行字节步长溢出".to_string())?;

        let bgra = premultiplied_rgba_to_bgra(&upload_rgba)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
            width: upload_w,
            height: upload_h,
        };

        // SAFETY: `bgra` has exact length `pitch * upload_h` and lives for the synchronous copy.
        unsafe { dc.CreateBitmap(size, Some(bgra.as_ptr().cast()), pitch, &props) }
            .map_err(|e| format!("上传预乘 RGBA 纹理至 GPU 失败：{e}"))
    }

    /// Commits pending DirectComposition visual tree changes to DWM.
    pub fn commit(&self) -> windows::core::Result<()> {
        // SAFETY: `dcomp_device` is valid and used exclusively on its owning UI thread.
        unsafe { self.dcomp_device.Commit() }
    }

    /// Creates a centered, single-line DirectWrite text format sized in physical pixels (at 96 DPI).
    pub fn create_hud_text_format(
        &self,
        font_family: &str,
        font_size_px: f32,
    ) -> Result<IDWriteTextFormat, String> {
        let family_w: Vec<u16> = font_family
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let locale_w: Vec<u16> = "zh-CN\0".encode_utf16().collect();
        // SAFETY: Both wide strings are null-terminated and outlive the synchronous call.
        let fmt = unsafe {
            self.dwrite_factory.CreateTextFormat(
                PCWSTR(family_w.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size_px,
                PCWSTR(locale_w.as_ptr()),
            )
        }
        .map_err(|e| format!("创建 DirectWrite 文本格式失败：{e}"))?;
        // SAFETY: Configures layout alignment and clipping behavior on our freshly created format.
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        Ok(fmt)
    }
}

/// Converts straight RGBA8 pixel data into premultiplied BGRA8 bytes suitable for
/// `DXGI_FORMAT_B8G8R8A8_UNORM` + `D2D1_ALPHA_MODE_PREMULTIPLIED` textures.
pub fn rgba_to_premultiplied_bgra(rgba: &[u8]) -> Result<Vec<u8>, String> {
    if !rgba.len().is_multiple_of(4) {
        return Err(format!("RGBA 字节长度不是 4 的倍数：{}", rgba.len()));
    }
    let mut out = vec![0u8; rgba.len()];
    let (src_chunks, _) = rgba.as_chunks::<4>();
    let (dst_chunks, _) = out.as_chunks_mut::<4>();
    for (src, dst) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let r = src[0];
        let g = src[1];
        let b = src[2];
        let a = src[3];
        if a == 255 {
            dst[0] = b;
            dst[1] = g;
            dst[2] = r;
            dst[3] = 255;
        } else if a == 0 {
            dst[0] = 0;
            dst[1] = 0;
            dst[2] = 0;
            dst[3] = 0;
        } else {
            let a16 = u16::from(a);
            dst[0] = ((u16::from(b) * a16 + 127) / 255) as u8;
            dst[1] = ((u16::from(g) * a16 + 127) / 255) as u8;
            dst[2] = ((u16::from(r) * a16 + 127) / 255) as u8;
            dst[3] = a;
        }
    }
    Ok(out)
}

/// Swaps channels of **already-premultiplied** RGBA8 pixels (`tiny_skia::Pixmap`) into
/// premultiplied BGRA8 bytes with zero multiplication or division (never double-premultiplies).
pub fn premultiplied_rgba_to_bgra(premul_rgba: &[u8]) -> Result<Vec<u8>, String> {
    if !premul_rgba.len().is_multiple_of(4) {
        return Err(format!("RGBA 字节长度不是 4 的倍数：{}", premul_rgba.len()));
    }
    let mut out = vec![0u8; premul_rgba.len()];
    let (src_chunks, _) = premul_rgba.as_chunks::<4>();
    let (dst_chunks, _) = out.as_chunks_mut::<4>();
    for (src, dst) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    Ok(out)
}

/// Linear box downsampler for already-premultiplied RGBA8 buffers (premultiplied space is linear).
fn downsample_premultiplied_rgba8_box(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let mut out = vec![0u8; dw * dh * 4];

    for dy in 0..dh {
        let sy0 = (dy * sh) / dh;
        let sy1 = (((dy + 1) * sh) / dh).max(sy0 + 1).min(sh);
        for dx in 0..dw {
            let sx0 = (dx * sw) / dw;
            let sx1 = (((dx + 1) * sw) / dw).max(sx0 + 1).min(sw);
            let mut sum_r: u64 = 0;
            let mut sum_g: u64 = 0;
            let mut sum_b: u64 = 0;
            let mut sum_a: u64 = 0;
            let mut count: u64 = 0;
            for sy in sy0..sy1 {
                let row_off = sy * sw * 4;
                for sx in sx0..sx1 {
                    let i = row_off + sx * 4;
                    sum_r += u64::from(src[i]);
                    sum_g += u64::from(src[i + 1]);
                    sum_b += u64::from(src[i + 2]);
                    sum_a += u64::from(src[i + 3]);
                    count += 1;
                }
            }
            let denom = count.max(1);
            let di = (dy * dw + dx) * 4;
            out[di] = ((sum_r + denom / 2) / denom).min(255) as u8;
            out[di + 1] = ((sum_g + denom / 2) / denom).min(255) as u8;
            out[di + 2] = ((sum_b + denom / 2) / denom).min(255) as u8;
            out[di + 3] = ((sum_a + denom / 2) / denom).min(255) as u8;
        }
    }
    out
}

/// Alpha-weighted box downsampler returning a fresh straight RGBA8 buffer within `dst_w x dst_h`.
/// Never mutates `src`.
fn downsample_rgba8_box(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let mut out = vec![0u8; dw * dh * 4];

    for dy in 0..dh {
        let sy0 = (dy * sh) / dh;
        let sy1 = (((dy + 1) * sh) / dh).max(sy0 + 1).min(sh);
        for dx in 0..dw {
            let sx0 = (dx * sw) / dw;
            let sx1 = (((dx + 1) * sw) / dw).max(sx0 + 1).min(sw);
            let mut sum_ra: u64 = 0;
            let mut sum_ga: u64 = 0;
            let mut sum_ba: u64 = 0;
            let mut sum_a: u64 = 0;
            let mut count: u64 = 0;
            for sy in sy0..sy1 {
                let row_off = sy * sw * 4;
                for sx in sx0..sx1 {
                    let i = row_off + sx * 4;
                    let a = u64::from(src[i + 3]);
                    sum_ra += u64::from(src[i]) * a;
                    sum_ga += u64::from(src[i + 1]) * a;
                    sum_ba += u64::from(src[i + 2]) * a;
                    sum_a += a;
                    count += 1;
                }
            }
            let di = (dy * dw + dx) * 4;
            if count > 0 && sum_a > 0 {
                out[di] = ((sum_ra + sum_a / 2) / sum_a).min(255) as u8;
                out[di + 1] = ((sum_ga + sum_a / 2) / sum_a).min(255) as u8;
                out[di + 2] = ((sum_ba + sum_a / 2) / sum_a).min(255) as u8;
                out[di + 3] = ((sum_a + count / 2) / count).min(255) as u8;
            }
        }
    }
    out
}

fn create_d3d11_device_with_fallback() -> Result<(ID3D11Device, GpuBackendKind), String> {
    let feature_levels = [
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
        D3D_FEATURE_LEVEL_9_3,
        D3D_FEATURE_LEVEL_9_1,
    ];
    let try_driver = |driver_type| -> windows::core::Result<ID3D11Device> {
        let mut device: Option<ID3D11Device> = None;
        // SAFETY: Standard D3D11 device creation with `BGRA_SUPPORT` required by Direct2D.
        unsafe {
            D3D11CreateDevice(
                None,
                driver_type,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        device.ok_or_else(|| Error::from(windows::Win32::Foundation::E_FAIL))
    };

    match try_driver(D3D_DRIVER_TYPE_HARDWARE) {
        Ok(dev) => Ok((dev, GpuBackendKind::Hardware)),
        Err(hw_err) => {
            tracing::warn!(%hw_err, "Hardware D3D11 device unavailable; falling back to WARP");
            match try_driver(D3D_DRIVER_TYPE_WARP) {
                Ok(dev) => Ok((dev, GpuBackendKind::Warp)),
                Err(warp_err) => Err(format!(
                    "创建 D3D11 设备失败（Hardware: {hw_err}; WARP: {warp_err}）"
                )),
            }
        }
    }
}

/// DirectComposition + DXGI Flip-Model rendering surface bound to a single `WS_EX_NOREDIRECTIONBITMAP`
/// native window.
///
/// Field drop order ensures the DirectComposition visual tree is detached and the backbuffer
/// target bitmap is cleared before releasing the swap chain.
pub struct DCompSurface {
    pub d2d_context: ID2D1DeviceContext,
    pub target_bitmap: Option<ID2D1Bitmap1>,
    pub dcomp_target: IDCompositionTarget,
    pub dcomp_visual: IDCompositionVisual,
    pub swap_chain: IDXGISwapChain1,
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
}

impl DCompSurface {
    /// Creates and binds a premultiplied BGRA Flip-Model swap chain to `hwnd` via DirectComposition.
    pub fn create_for_hwnd(
        gpu: &GpuContext,
        hwnd: HWND,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);

        // SAFETY: Creates a per-window Direct2D device context sharing the thread's GPU device.
        let d2d_context: ID2D1DeviceContext = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
        }
        .map_err(|e| format!("创建 ID2D1DeviceContext 失败：{e}"))?;
        // SAFETY: Per-Monitor V2 UI threads work in exact physical pixels (`96 DPI` == `1:1`).
        // Grayscale text AA renders cleanly on transparent premultiplied surfaces.
        unsafe {
            d2d_context.SetDpi(96.0, 96.0);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        // SAFETY: Creates a composition swap chain owned by `gpu.dxgi_device`.
        let swap_chain: IDXGISwapChain1 = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.dxgi_device, &sc_desc, None)
        }
        .map_err(|e| format!("创建 DXGI SwapChain 失败：{e}"))?;

        // SAFETY: Attaches the swap chain visual as root of the target HWND's DirectComposition tree.
        let dcomp_target: IDCompositionTarget =
            unsafe { gpu.dcomp_device.CreateTargetForHwnd(hwnd, true) }
                .map_err(|e| format!("创建 DirectComposition Target 失败：{e}"))?;
        let dcomp_visual: IDCompositionVisual = unsafe { gpu.dcomp_device.CreateVisual() }
            .map_err(|e| format!("创建 DirectComposition Visual 失败：{e}"))?;
        unsafe {
            dcomp_visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("绑定 SwapChain 至 Visual 失败：{e}"))?;
            dcomp_target
                .SetRoot(&dcomp_visual)
                .map_err(|e| format!("设置 DirectComposition Root 失败：{e}"))?;
            gpu.dcomp_device
                .Commit()
                .map_err(|e| format!("提交 DirectComposition 失败：{e}"))?;
        }

        let mut surface = Self {
            d2d_context,
            target_bitmap: None,
            dcomp_target,
            dcomp_visual,
            swap_chain,
            width: w,
            height: h,
        };
        surface
            .bind_backbuffer()
            .map_err(|e| format!("绑定 DXGI Backbuffer 至 Direct2D 失败：{e}"))?;
        Ok(surface)
    }

    /// Resizes the swap chain backbuffers safely, releasing all D2D target COM references first.
    #[allow(dead_code)]
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        self.resize_raw(width, height)
            .map_err(|e| format!("调整 DXGI SwapChain 尺寸失败：{e}"))
    }

    /// Lossless `windows::core::Result` variant of [`Self::resize`] for device-lost detection.
    pub fn resize_raw(&mut self, width: u32, height: u32) -> windows::core::Result<()> {
        let w = width.max(1);
        let h = height.max(1);
        // Critical: release EVERY Direct2D reference to the swap chain backbuffer before ResizeBuffers.
        // SAFETY: Detaches current render target from `d2d_context`.
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        self.target_bitmap = None;

        // SAFETY: All outstanding references to buffer 0 are released above.
        unsafe {
            self.swap_chain.ResizeBuffers(
                2,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.width = w;
        self.height = h;
        self.bind_backbuffer()
    }

    /// Presents the current swap chain frame (`sync_interval = 1` for VSync, `0` for immediate).
    pub fn present(&self, sync_interval: u32) -> windows::core::Result<()> {
        // SAFETY: Standard DXGI swap chain present on its owning thread.
        unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)).ok() }
    }

    fn bind_backbuffer(&mut self) -> windows::core::Result<()> {
        // SAFETY: Retrieves buffer 0 as `IDXGISurface` and binds it as the D2D render target.
        let dxgi_surface: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0)? };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        let target: ID2D1Bitmap1 = unsafe {
            self.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props))?
        };
        unsafe {
            self.d2d_context.SetTarget(&target);
        }
        self.target_bitmap = Some(target);
        Ok(())
    }
}

impl Drop for DCompSurface {
    fn drop(&mut self) {
        // SAFETY: Detaches D2D target bitmap and DComp visual content before COM interfaces drop.
        unsafe {
            self.d2d_context.SetTarget(None);
            self.target_bitmap = None;
            let _ = self.dcomp_visual.SetContent(None);
            let _ = self.dcomp_target.SetRoot(None);
        }
    }
}

/// Lightweight opaque HWND DXGI Flip-Model rendering surface for the fullscreen screenshot overlay.
///
/// Uses `DXGI_SWAP_EFFECT_FLIP_DISCARD` (automatically falling back to `FLIP_SEQUENTIAL` on older
/// Windows versions) with `DXGI_ALPHA_MODE_IGNORE` — zero DirectComposition transparency overhead
/// and maximum compatibility with legacy GPUs and WARP.
pub struct HwndSwapChainSurface {
    pub d2d_context: ID2D1DeviceContext,
    pub target_bitmap: Option<ID2D1Bitmap1>,
    pub swap_chain: IDXGISwapChain1,
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
}

impl HwndSwapChainSurface {
    /// Creates an opaque double-buffered DXGI Flip-Model swap chain bound directly to `hwnd`.
    pub fn create_for_hwnd(
        gpu: &GpuContext,
        hwnd: HWND,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);

        // SAFETY: Creates a per-window Direct2D device context sharing the thread's GPU device.
        let d2d_context: ID2D1DeviceContext = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
        }
        .map_err(|e| format!("创建 ID2D1DeviceContext 失败：{e}"))?;
        // SAFETY: Per-Monitor V2 UI threads operate in exact physical pixels (`96 DPI` == `1:1`).
        unsafe {
            d2d_context.SetDpi(96.0, 96.0);
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let make_desc = |swap_effect| DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: swap_effect,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };

        // Prefer FLIP_DISCARD; fall back to FLIP_SEQUENTIAL on older Windows builds.
        // SAFETY: `gpu.d3d_device` and `hwnd` are valid on the owning UI thread.
        let swap_chain: IDXGISwapChain1 = unsafe {
            gpu.dxgi_factory.CreateSwapChainForHwnd(
                &gpu.d3d_device,
                hwnd,
                &make_desc(DXGI_SWAP_EFFECT_FLIP_DISCARD),
                None,
                None,
            )
        }
        .or_else(|discard_err| {
            tracing::warn!(
                %discard_err,
                "DXGI_SWAP_EFFECT_FLIP_DISCARD unavailable; falling back to FLIP_SEQUENTIAL"
            );
            unsafe {
                gpu.dxgi_factory.CreateSwapChainForHwnd(
                    &gpu.d3d_device,
                    hwnd,
                    &make_desc(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL),
                    None,
                    None,
                )
            }
        })
        .map_err(|e| format!("创建 HWND DXGI Flip SwapChain 失败：{e}"))?;

        let mut surface = Self {
            d2d_context,
            target_bitmap: None,
            swap_chain,
            width: w,
            height: h,
        };
        surface
            .bind_backbuffer()
            .map_err(|e| format!("绑定 HWND SwapChain Backbuffer 至 Direct2D 失败：{e}"))?;
        Ok(surface)
    }

    /// Presents the current swap chain frame (`sync_interval = 1` for VSync, `0` for immediate).
    pub fn present(&self, sync_interval: u32) -> windows::core::Result<()> {
        // SAFETY: Standard DXGI swap chain present on its owning thread.
        unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)).ok() }
    }

    fn bind_backbuffer(&mut self) -> windows::core::Result<()> {
        // SAFETY: Retrieves buffer 0 as `IDXGISurface` and binds it as an opaque D2D render target.
        let dxgi_surface: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0)? };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        let target: ID2D1Bitmap1 = unsafe {
            self.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&props))?
        };
        unsafe {
            self.d2d_context.SetTarget(&target);
        }
        self.target_bitmap = Some(target);
        Ok(())
    }
}

impl Drop for HwndSwapChainSurface {
    fn drop(&mut self) {
        // SAFETY: Detaches D2D target bitmap and clears `target_bitmap` before `swap_chain` drops.
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        self.target_bitmap = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_to_premultiplied_bgra_handles_opaque_semi_and_transparent_pixels() {
        let rgba = vec![
            255, 10, 20, 255, // opaque
            100, 150, 200, 0, // fully transparent
            200, 100, 50, 128, // semi-transparent
            255, 0, 255, 1, // near-zero alpha without overflow
        ];
        let bgra = rgba_to_premultiplied_bgra(&rgba).expect("valid RGBA length");
        assert_eq!(bgra.len(), rgba.len());
        // Opaque pixel swaps R and B.
        assert_eq!(&bgra[0..4], &[20, 10, 255, 255]);
        // Transparent pixel zeroes RGB and keeps alpha 0.
        assert_eq!(&bgra[4..8], &[0, 0, 0, 0]);
        // Semi-transparent pixel uses rounded premultiplication `(c * a + 127) / 255`.
        let pb = ((50u16 * 128 + 127) / 255) as u8;
        let pg = ((100u16 * 128 + 127) / 255) as u8;
        let pr = ((200u16 * 128 + 127) / 255) as u8;
        assert_eq!(&bgra[8..12], &[pb, pg, pr, 128]);
        // Alpha=1 rounds cleanly without overflow.
        assert_eq!(&bgra[12..16], &[1, 0, 1, 1]);

        assert!(rgba_to_premultiplied_bgra(&[1, 2, 3]).is_err());
    }

    #[test]
    fn gpu_context_initializes_hardware_or_warp_and_uploads_bitmap() {
        let _com = ComApartmentGuard::init();
        let gpu = GpuContext::new().expect("Hardware or WARP GPU context must initialize");
        assert!(matches!(
            gpu.backend,
            GpuBackendKind::Hardware | GpuBackendKind::Warp
        ));

        // SAFETY: Creates a device context on the initialized D2D device for texture upload test.
        let dc = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
        }
        .expect("CreateDeviceContext must succeed");

        let width = 8u32;
        let height = 4u32;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for i in 0..(width * height) {
            let a = if i % 3 == 0 { 255 } else { 128 };
            rgba.extend_from_slice(&[240, 120, 60, a]);
        }

        let bitmap = gpu
            .upload_rgba8_to_d2d_bitmap(&dc, &rgba, width, height)
            .expect("upload_rgba8_to_d2d_bitmap must succeed");
        // SAFETY: Queries uploaded bitmap pixel size.
        let px_size = unsafe { bitmap.GetPixelSize() };
        assert_eq!(px_size.width, width);
        assert_eq!(px_size.height, height);

        assert!(
            gpu.upload_rgba8_to_d2d_bitmap(&dc, &rgba[..4], width, height)
                .is_err()
        );
        assert!(gpu.upload_rgba8_to_d2d_bitmap(&dc, &[], 0, 4).is_err());
    }

    #[test]
    fn downsample_rgba8_box_preserves_alpha_weighted_color_and_bounds() {
        // 4x2 source: left 2x2 is opaque red, right 2x2 is fully transparent green.
        let src = vec![
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 0, 0, 255, 0, 0, // row 0
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 0, 0, 255, 0, 0, // row 1
        ];
        let dst = downsample_rgba8_box(&src, 4, 2, 1, 1);
        // Alpha-weighted straight RGB must stay pure red (no dark/green halo from alpha=0 pixels).
        assert_eq!(dst, vec![255, 0, 0, 128]);
    }

    #[test]
    fn premultiplied_rgba_to_bgra_swaps_channels_without_double_premultiplying() {
        // Already-premultiplied semi-transparent pixel: straight (200, 100, 50, 128) -> premul (100, 50, 25, 128).
        let premul = vec![
            100, 50, 25, 128, // semi-transparent premultiplied
            255, 10, 20, 255, // opaque
            0, 0, 0, 0, // transparent
        ];
        let bgra = premultiplied_rgba_to_bgra(&premul).expect("valid premul RGBA");
        // Must swap R <-> B verbatim without multiplying by alpha/255 again!
        assert_eq!(&bgra[0..4], &[25, 50, 100, 128]);
        assert_eq!(&bgra[4..8], &[20, 10, 255, 255]);
        assert_eq!(&bgra[8..12], &[0, 0, 0, 0]);
        assert!(premultiplied_rgba_to_bgra(&[1, 2, 3]).is_err());

        let _com = ComApartmentGuard::init();
        let gpu = GpuContext::new().expect("Hardware or WARP GPU context");
        let dc = unsafe {
            gpu.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
        }
        .expect("CreateDeviceContext");
        let bmp = gpu
            .upload_premultiplied_rgba8_to_d2d_bitmap(&dc, &premul, 3, 1)
            .expect("upload premultiplied bitmap");
        let px = unsafe { bmp.GetPixelSize() };
        assert_eq!((px.width, px.height), (3, 1));
    }

    #[test]
    fn hwnd_swap_chain_surface_creates_presents_and_drops_cleanly() {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WNDCLASSW,
            WS_EX_TOOLWINDOW, WS_POPUP,
        };

        let _com = ComApartmentGuard::init();
        let gpu = GpuContext::new().expect("Hardware or WARP GPU context");

        let class_w: Vec<u16> = "LimesGpuHwndSurfaceTest\0".encode_utf16().collect();
        let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
        unsafe {
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(DefWindowProcW),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_w.as_ptr(),
            };
            let _ = RegisterClassW(&wc);
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_w.as_ptr(),
                class_w.as_ptr(),
                WS_POPUP,
                0,
                0,
                160,
                120,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "hidden test HWND creation must succeed");

        let surface = HwndSwapChainSurface::create_for_hwnd(&gpu, HWND(hwnd), 160, 120)
            .expect("HwndSwapChainSurface must initialize");
        unsafe {
            surface.d2d_context.BeginDraw();
            surface
                .d2d_context
                .Clear(Some(&windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                    r: 0.06,
                    g: 0.09,
                    b: 0.16,
                    a: 1.0,
                }));
            surface
                .d2d_context
                .EndDraw(None, None)
                .expect("EndDraw must succeed");
        }
        surface.present(0).expect("Present must succeed");
        drop(surface);
        drop(gpu);
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
