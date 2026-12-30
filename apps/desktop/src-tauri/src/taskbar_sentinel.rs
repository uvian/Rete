//! Lightweight pure-Win32 zero-WebView2 taskbar sentinel window.
//!
//! When the main Rete WebView2 window has been closed to the system tray (destroyed to free RAM per
//! `AGENTS.md` §1.4), Windows has no taskbar button left to flash. Rather than recreating WebView2
//! just to blink the taskbar, this module spawns an on-demand Win32 message-loop thread hosting a
//! minimized 1x1 `WS_EX_APPWINDOW | WS_EX_NOACTIVATE` sentinel window titled `"Rete"` with the
//! embedded `icons/icon.png` icon:
//! - Shows without stealing focus (`SW_SHOWMINNOACTIVE`) and flashes 5 times (`FLASHW_ALL`),
//!   holding the steady orange taskbar highlight until clicked or dismissed.
//! - Reuses a single sentinel instance across bursts of incoming messages (`WM_APP_REFLASH`).
//! - Intercepts `WM_QUERYOPEN`, `WM_SYSCOMMAND` (`SC_RESTORE` / `SC_MAXIMIZE`), and `WM_ACTIVATE`
//!   to immediately destroy itself and launch the real Rete main window with zero blank-frame flash.
//! - Exits its thread immediately upon destruction (0 threads, 0 handles, 0 extra RAM when idle).

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    use tauri::{AppHandle, Emitter, Manager};
    use tracing::{debug, warn};
    use windows_sys::Win32::Foundation::{
        ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CREATESTRUCTW, CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW, DestroyIcon,
        DestroyWindow, DispatchMessageW, FLASHW_ALL, FLASHWINFO, FlashWindowEx, GWLP_USERDATA,
        GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON, ICON_BIG, ICON_SMALL,
        IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, MSG, PostMessageW,
        PostQuitMessage, RegisterClassExW, SC_CLOSE, SC_MAXIMIZE, SC_RESTORE, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_SHOWMINNOACTIVE, SendMessageW, SetWindowLongPtrW,
        ShowWindow, TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_DESTROY,
        WM_NCCREATE, WM_NCDESTROY, WM_QUERYOPEN, WM_SETICON, WM_SYSCOMMAND, WNDCLASSEXW,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_MINIMIZE, WS_OVERLAPPEDWINDOW,
    };

    use crate::nudge::NAVIGATE_CONV_EVENT;
    use crate::state::DesktopAppState;
    use crate::tray::MAIN_WINDOW_LABEL;

    const APP_ICON_PNG_BYTES: &[u8] = include_bytes!("../icons/icon.png");
    const SENTINEL_CLASS_NAME: &str = "ReteTaskbarSentinelClass";
    const SENTINEL_TITLE: &str = "Rete";
    const TASKBAR_FLASH_COUNT: u32 = 5;
    const WM_APP_REFLASH: u32 = WM_APP + 0x201;
    const WM_APP_CLOSE: u32 = WM_APP + 0x202;

    struct SentinelState {
        generation: u64,
        hwnd: isize,
        launching: bool,
        dismiss_requested: bool,
        pending_conv_id: Option<String>,
        app_handle: Option<AppHandle>,
    }

    static SENTINEL_STATE: Mutex<SentinelState> = Mutex::new(SentinelState {
        generation: 0,
        hwnd: 0,
        launching: false,
        dismiss_requested: false,
        pending_conv_id: None,
        app_handle: None,
    });

    static CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

    struct OwnedIcon {
        handle: HICON,
        owned: bool,
    }

    impl Drop for OwnedIcon {
        fn drop(&mut self) {
            if self.owned && !self.handle.is_null() {
                // SAFETY: `handle` was uniquely created without `LR_SHARED` and is destroyed once.
                unsafe {
                    DestroyIcon(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }

    struct SentinelWindowContext {
        generation: u64,
        armed: AtomicBool,
        handled: AtomicBool,
        _big_icon: OwnedIcon,
        _small_icon: OwnedIcon,
    }

    #[repr(C)]
    struct CreateParams {
        ctx: *mut SentinelWindowContext,
        adopted: AtomicBool,
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn ensure_window_class(hinstance: HINSTANCE) -> bool {
        *CLASS_REGISTERED.get_or_init(|| {
            let class_name = to_wide_null(SENTINEL_CLASS_NAME);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(sentinel_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            // SAFETY: `wc` is fully initialized with valid `'static` wndproc and null-terminated
            // `class_name` outliving the call.
            let atom = unsafe { RegisterClassExW(&wc) };
            if atom != 0 {
                return true;
            }
            // SAFETY: `GetLastError` has no preconditions.
            let err = unsafe { GetLastError() };
            if err == ERROR_CLASS_ALREADY_EXISTS {
                return true;
            }
            warn!(
                error = err,
                "failed registering ReteTaskbarSentinelClass window class"
            );
            false
        })
    }

    pub(crate) fn create_sentinel_icon(hinstance: HINSTANCE, cx: i32, cy: i32) -> (HICON, bool) {
        if let Ok(len) = u32::try_from(APP_ICON_PNG_BYTES.len()) {
            // SAFETY: `APP_ICON_PNG_BYTES` is embedded static PNG data; `dwVer = 0x0003_0000`
            // enables Vista+ PNG decoding in `CreateIconFromResourceEx`.
            let hicon = unsafe {
                CreateIconFromResourceEx(
                    APP_ICON_PNG_BYTES.as_ptr(),
                    len,
                    1,
                    0x0003_0000,
                    cx,
                    cy,
                    LR_DEFAULTCOLOR,
                )
            };
            if !hicon.is_null() {
                return (hicon, true);
            }
            debug!(
                cx,
                cy,
                "CreateIconFromResourceEx failed for embedded icon.png; falling back to exe icon"
            );
        }

        // Fallback 1: exe embedded resource ID 32512 (tauri-winres default IDI_APPLICATION slot).
        // SAFETY: `hinstance` is the current module handle; without `LR_SHARED` the returned icon
        // is uniquely owned and destroyed on drop.
        let hicon = unsafe {
            LoadImageW(
                hinstance,
                IDI_APPLICATION,
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
        } as HICON;
        if !hicon.is_null() {
            return (hicon, true);
        }

        // Fallback 2: exe embedded resource ID 1 (`MAKEINTRESOURCEW(1)`).
        let hicon = unsafe {
            LoadImageW(
                hinstance,
                std::ptr::without_provenance::<u16>(1),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
        } as HICON;
        if !hicon.is_null() {
            return (hicon, true);
        }

        // Final fallback: system shared application icon (must not be destroyed).
        let hicon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
        (hicon, false)
    }

    fn load_icon_pair(hinstance: HINSTANCE) -> (OwnedIcon, OwnedIcon) {
        // SAFETY: `GetSystemMetrics` has no preconditions.
        let big_w = unsafe { GetSystemMetrics(SM_CXICON) }.max(32);
        let big_h = unsafe { GetSystemMetrics(SM_CYICON) }.max(32);
        let small_w = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let small_h = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);

        let (big_hicon, big_owned) = create_sentinel_icon(hinstance, big_w, big_h);
        let (small_hicon, small_owned) = create_sentinel_icon(hinstance, small_w, small_h);
        (
            OwnedIcon {
                handle: big_hicon,
                owned: big_owned,
            },
            OwnedIcon {
                handle: small_hicon,
                owned: small_owned,
            },
        )
    }

    fn cleanup_sentinel_state(generation: u64) {
        if let Ok(mut state) = SENTINEL_STATE.lock()
            && state.generation == generation
        {
            state.hwnd = 0;
            state.launching = false;
            state.dismiss_requested = false;
            state.pending_conv_id = None;
            state.app_handle = None;
        }
    }

    fn flash_sentinel(hwnd: HWND) {
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_ALL,
            uCount: TASKBAR_FLASH_COUNT,
            dwTimeout: 0,
        };
        // SAFETY: `info.cbSize` matches `FLASHWINFO` size and `hwnd` is a live sentinel window
        // accessed on its owning message-loop thread.
        let prev_state = unsafe { FlashWindowEx(&info) } != 0;
        debug!(
            hwnd = hwnd as isize,
            count = TASKBAR_FLASH_COUNT,
            prev_state,
            "Taskbar sentinel FlashWindowEx executed"
        );
    }

    fn with_ctx<R>(hwnd: HWND, f: impl FnOnce(&SentinelWindowContext) -> R) -> Option<R> {
        // SAFETY: `GWLP_USERDATA` is set exclusively in `WM_NCCREATE` to a valid heap-allocated
        // `SentinelWindowContext` and cleared in `WM_NCDESTROY` on the same owning thread.
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        if ptr == 0 {
            return None;
        }
        let ctx = unsafe { &*(ptr as *const SentinelWindowContext) };
        Some(f(ctx))
    }

    fn handle_sentinel_activate(hwnd: HWND, trigger: &'static str) {
        let Some((generation, already_handled)) = with_ctx(hwnd, |ctx| {
            (ctx.generation, ctx.handled.swap(true, Ordering::AcqRel))
        }) else {
            return;
        };
        if already_handled {
            return;
        }

        let (app_handle, conv_id) = match SENTINEL_STATE.lock() {
            Ok(mut state) if state.generation == generation => {
                state.hwnd = 0;
                state.launching = false;
                state.dismiss_requested = false;
                (state.app_handle.take(), state.pending_conv_id.take())
            }
            _ => (None, None),
        };

        debug!(
            hwnd = hwnd as isize,
            trigger,
            has_conv_id = conv_id.is_some(),
            "Taskbar sentinel clicked: destroying sentinel and restoring main window"
        );

        // Destroy synchronously before returning so no blank Win32 window can ever paint.
        // SAFETY: `hwnd` is a valid window owned by the current sentinel thread.
        unsafe {
            DestroyWindow(hwnd);
        }

        if let Some(app) = app_handle {
            let nav_conv_id = conv_id.filter(|s| !s.trim().is_empty());
            if let Some(ref cid) = nav_conv_id {
                app.state::<DesktopAppState>()
                    .set_pending_navigation(Some(cid.clone()));
            }
            tauri::async_runtime::spawn(async move {
                let main_already_open = app.get_webview_window(MAIN_WINDOW_LABEL).is_some();
                match crate::tray::ensure_main_window(&app) {
                    Ok(win) => {
                        if main_already_open
                            && let Some(cid) = nav_conv_id
                            && let Err(err) = win.emit(NAVIGATE_CONV_EVENT, cid)
                        {
                            warn!(%err, "failed emitting navigate-conv from taskbar sentinel");
                        }
                    }
                    Err(err) => {
                        warn!(%err, "failed opening main window from taskbar sentinel click");
                    }
                }
            });
        }
    }

    fn destroy_sentinel_silently(hwnd: HWND, reason: &'static str) {
        let Some((generation, already_handled)) = with_ctx(hwnd, |ctx| {
            (ctx.generation, ctx.handled.swap(true, Ordering::AcqRel))
        }) else {
            return;
        };
        if already_handled {
            return;
        }
        cleanup_sentinel_state(generation);
        debug!(hwnd = hwnd as isize, reason, "Taskbar sentinel destroyed");
        // SAFETY: `hwnd` is a valid window owned by the current sentinel thread.
        unsafe {
            DestroyWindow(hwnd);
        }
    }

    unsafe extern "system" fn sentinel_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_NCCREATE => {
                let cs = lparam as *const CREATESTRUCTW;
                if !cs.is_null() {
                    // SAFETY: `cs` points to a Win32-owned `CREATESTRUCTW` whose `lpCreateParams`
                    // points to our stack-pinned `CreateParams` in `run_sentinel_thread`.
                    let params_ptr = unsafe { (*cs).lpCreateParams as *const CreateParams };
                    if !params_ptr.is_null() {
                        let params = unsafe { &*params_ptr };
                        if !params.adopted.swap(true, Ordering::AcqRel) {
                            unsafe {
                                SetWindowLongPtrW(hwnd, GWLP_USERDATA, params.ctx as isize);
                            }
                        }
                    }
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_QUERYOPEN => {
                let armed =
                    with_ctx(hwnd, |ctx| ctx.armed.load(Ordering::Acquire)).unwrap_or(false);
                if armed {
                    handle_sentinel_activate(hwnd, "WM_QUERYOPEN");
                }
                // Always return 0 to forbid Windows from expanding a blank Win32 frame.
                0
            }
            WM_SYSCOMMAND => {
                let cmd = wparam & 0xFFF0;
                if cmd == SC_RESTORE as usize || cmd == SC_MAXIMIZE as usize {
                    let armed =
                        with_ctx(hwnd, |ctx| ctx.armed.load(Ordering::Acquire)).unwrap_or(false);
                    if armed {
                        handle_sentinel_activate(hwnd, "WM_SYSCOMMAND");
                    }
                    return 0;
                }
                if cmd == SC_CLOSE as usize {
                    destroy_sentinel_silently(hwnd, "SC_CLOSE");
                    return 0;
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_ACTIVATE => {
                let active_state = wparam & 0xFFFF;
                if active_state != WA_INACTIVE as usize {
                    let armed =
                        with_ctx(hwnd, |ctx| ctx.armed.load(Ordering::Acquire)).unwrap_or(false);
                    if armed {
                        handle_sentinel_activate(hwnd, "WM_ACTIVATE");
                        return 0;
                    }
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_CLOSE => {
                destroy_sentinel_silently(hwnd, "WM_CLOSE");
                0
            }
            WM_APP_REFLASH => {
                let should_reflash = SENTINEL_STATE
                    .lock()
                    .map(|s| !s.dismiss_requested && s.hwnd == hwnd as isize)
                    .unwrap_or(false);
                if should_reflash {
                    debug!(
                        hwnd = hwnd as isize,
                        "Taskbar sentinel re-flashing for incoming message"
                    );
                    flash_sentinel(hwnd);
                }
                0
            }
            WM_APP_CLOSE => {
                let should_close = SENTINEL_STATE
                    .lock()
                    .map(|s| s.dismiss_requested && s.hwnd == hwnd as isize)
                    .unwrap_or(true);
                if should_close {
                    destroy_sentinel_silently(hwnd, "WM_APP_CLOSE");
                }
                0
            }
            WM_DESTROY => {
                if let Some(generation) = with_ctx(hwnd, |ctx| ctx.generation) {
                    cleanup_sentinel_state(generation);
                }
                // SAFETY: terminates this sentinel thread's `GetMessageW` loop cleanly.
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            WM_NCDESTROY => {
                // SAFETY: clears `GWLP_USERDATA` before dropping so reclamation happens once.
                let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                if ptr != 0 {
                    unsafe {
                        drop(Box::from_raw(ptr as *mut SentinelWindowContext));
                    }
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn run_sentinel_thread(generation: u64) {
        // SAFETY: passing null retrieves the current executable module handle.
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if !ensure_window_class(hinstance) {
            cleanup_sentinel_state(generation);
            return;
        }

        let (big_icon, small_icon) = load_icon_pair(hinstance);
        let big_hicon = big_icon.handle;
        let small_hicon = small_icon.handle;

        let ctx = Box::new(SentinelWindowContext {
            generation,
            armed: AtomicBool::new(false),
            handled: AtomicBool::new(false),
            _big_icon: big_icon,
            _small_icon: small_icon,
        });
        let ctx_ptr = Box::into_raw(ctx);
        let params = CreateParams {
            ctx: ctx_ptr,
            adopted: AtomicBool::new(false),
        };

        let class_name = to_wide_null(SENTINEL_CLASS_NAME);
        let title = to_wide_null(SENTINEL_TITLE);
        let ex_style = WS_EX_APPWINDOW | WS_EX_NOACTIVATE;
        let style = WS_OVERLAPPEDWINDOW | WS_MINIMIZE;

        // SAFETY: strings are null-terminated UTF-16 buffers outliving the call, and `params`
        // stays pinned on this stack frame until `CreateWindowExW` returns.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                title.as_ptr(),
                style,
                -32_000,
                -32_000,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                (&params as *const CreateParams).cast::<c_void>(),
            )
        };

        if hwnd.is_null() {
            if !params.adopted.load(Ordering::Acquire) {
                // SAFETY: `WM_NCCREATE` never ran so `ctx_ptr` is still owned by this frame.
                unsafe {
                    drop(Box::from_raw(ctx_ptr));
                }
            }
            // SAFETY: `GetLastError` has no preconditions.
            let err = unsafe { GetLastError() };
            warn!(error = err, "failed creating taskbar sentinel window");
            cleanup_sentinel_state(generation);
            return;
        }

        // Bind embedded Rete icons before showing so the taskbar button renders crisply immediately.
        if !big_hicon.is_null() {
            // SAFETY: `hwnd` is a live sentinel window and `big_hicon` remains owned in `ctx`.
            unsafe {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, big_hicon as LPARAM);
            }
        }
        if !small_hicon.is_null() {
            // SAFETY: `hwnd` is a live sentinel window and `small_hicon` remains owned in `ctx`.
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    ICON_SMALL as WPARAM,
                    small_hicon as LPARAM,
                );
            }
        }

        let dismissed_early = match SENTINEL_STATE.lock() {
            Ok(mut state) if state.generation == generation => {
                if state.dismiss_requested {
                    state.hwnd = 0;
                    state.launching = false;
                    state.dismiss_requested = false;
                    state.pending_conv_id = None;
                    state.app_handle = None;
                    true
                } else {
                    state.hwnd = hwnd as isize;
                    state.launching = false;
                    false
                }
            }
            _ => true,
        };

        if dismissed_early {
            debug!(
                hwnd = hwnd as isize,
                "Taskbar sentinel dismissed before show; destroying immediately"
            );
            // SAFETY: `hwnd` is a valid window owned by the current thread.
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }

        debug!(
            hwnd = hwnd as isize,
            generation, "Taskbar sentinel created (minimized, no-activate)"
        );

        // SAFETY: shows the minimized taskbar placeholder without activating or stealing focus.
        unsafe {
            ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }
        with_ctx(hwnd, |c| c.armed.store(true, Ordering::Release));
        flash_sentinel(hwnd);

        // SAFETY: `MSG` is a plain Win32 C struct filled by `GetMessageW` before being read.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        cleanup_sentinel_state(generation);
        debug!(generation, "Taskbar sentinel thread exited cleanly");
    }

    /// Shows or re-flashes the lightweight Win32 taskbar sentinel window when the main WebView2
    /// window has been closed to the system tray.
    pub fn trigger_taskbar_sentinel(app: &AppHandle, conv_id: Option<String>) {
        let spawn_gen = {
            let Ok(mut state) = SENTINEL_STATE.lock() else {
                return;
            };
            state.dismiss_requested = false;
            state.app_handle = Some(app.clone());
            if conv_id.is_some() {
                state.pending_conv_id = conv_id;
            }
            if state.hwnd != 0 {
                let hwnd = state.hwnd as HWND;
                // SAFETY: `SENTINEL_STATE` is held and `hwnd` is cleared before `DestroyWindow`,
                // so `hwnd` is valid; `PostMessageW` is asynchronous and cannot deadlock.
                let ok = unsafe { PostMessageW(hwnd, WM_APP_REFLASH, 0, 0) } != 0;
                if ok {
                    debug!(
                        hwnd = state.hwnd,
                        "Posted WM_APP_REFLASH to taskbar sentinel"
                    );
                } else {
                    warn!(
                        hwnd = state.hwnd,
                        "failed posting WM_APP_REFLASH to taskbar sentinel"
                    );
                }
                None
            } else if !state.launching {
                state.generation = state.generation.wrapping_add(1);
                state.launching = true;
                Some(state.generation)
            } else {
                // Creation is already in flight; the spawning thread will pick up the updated state.
                None
            }
        };

        if let Some(generation) = spawn_gen {
            let res = std::thread::Builder::new()
                .name("limes-taskbar-sentinel".to_string())
                .spawn(move || run_sentinel_thread(generation));
            if let Err(err) = res {
                warn!(%err, "failed spawning taskbar sentinel thread");
                cleanup_sentinel_state(generation);
            }
        }
    }

    /// Requests destruction of the active taskbar sentinel window (if any) and exits its thread.
    pub fn dismiss_taskbar_sentinel() {
        let Ok(mut state) = SENTINEL_STATE.lock() else {
            return;
        };
        state.pending_conv_id = None;
        if state.hwnd != 0 {
            state.dismiss_requested = true;
            let hwnd = state.hwnd as HWND;
            // SAFETY: `SENTINEL_STATE` is held and `hwnd` is cleared before `DestroyWindow`,
            // so `hwnd` is valid; `PostMessageW` is asynchronous and cannot deadlock.
            let ok = unsafe { PostMessageW(hwnd, WM_APP_CLOSE, 0, 0) } != 0;
            if ok {
                debug!(hwnd = state.hwnd, "Posted WM_APP_CLOSE to taskbar sentinel");
            } else {
                warn!(
                    hwnd = state.hwnd,
                    "failed posting WM_APP_CLOSE to taskbar sentinel"
                );
            }
        } else if state.launching {
            state.dismiss_requested = true;
            debug!("Marked in-flight taskbar sentinel for immediate dismissal");
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn embedded_png_decodes_via_create_icon_from_resource_ex() {
            // SAFETY: null retrieves the test executable module handle.
            let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
            let (big_icon, big_owned) = create_sentinel_icon(hinstance, 32, 32);
            let (small_icon, small_owned) = create_sentinel_icon(hinstance, 16, 16);
            assert!(!big_icon.is_null(), "big sentinel icon must not be null");
            assert!(
                !small_icon.is_null(),
                "small sentinel icon must not be null"
            );
            // Verify the PNG path specifically succeeded (not merely falling back to shared icon).
            let png_len = u32::try_from(APP_ICON_PNG_BYTES.len()).unwrap();
            let direct_png = unsafe {
                CreateIconFromResourceEx(
                    APP_ICON_PNG_BYTES.as_ptr(),
                    png_len,
                    1,
                    0x0003_0000,
                    32,
                    32,
                    LR_DEFAULTCOLOR,
                )
            };
            if big_owned {
                unsafe { DestroyIcon(big_icon) };
            }
            if small_owned {
                unsafe { DestroyIcon(small_icon) };
            }
            assert!(
                !direct_png.is_null(),
                "CreateIconFromResourceEx should decode embedded icons/icon.png"
            );
            unsafe { DestroyIcon(direct_png) };
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{dismiss_taskbar_sentinel, trigger_taskbar_sentinel};

#[cfg(not(target_os = "windows"))]
pub fn trigger_taskbar_sentinel(_app: &tauri::AppHandle, _conv_id: Option<String>) {}

#[cfg(not(target_os = "windows"))]
pub fn dismiss_taskbar_sentinel() {}
