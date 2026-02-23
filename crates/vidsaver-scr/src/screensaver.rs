//! Fullscreen screensaver window with Win32 message loop.
//!
//! Creates borderless topmost windows on the specified monitors,
//! fills them with black, renders media via a [`Renderer`], and
//! exits on user input (mouse movement beyond a jitter threshold,
//! keyboard, or mouse buttons).

use std::mem::size_of;

use tracing::{error, info, warn};
use vidsaver_common::ipc::IpcSignal;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, EndPaint, FillRect, GetStockObject, HBRUSH, HDC, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DispatchMessageW,
    EnumThreadWindows, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, KillTimer, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, QS_ALLINPUT,
    RegisterClassExW, SW_SHOW, SetTimer, SetWindowLongPtrW, ShowCursor, ShowWindow,
    TranslateMessage, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_RBUTTONDOWN, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};

use crate::image::ImageRenderer;
use crate::multimonitor::MonitorInfo;
use crate::overlay::{self, OverlayState};
use crate::player::{self, VlcPlayer};
use crate::renderer::Renderer;
use vidsaver_core::config::Config;
use vidsaver_core::media::{ConfigSource, LoopMode, MediaSource, OverlayInfo};

/// Minimum mouse movement in pixels to trigger screensaver exit.
///
/// Small threshold to ignore jitter from high-DPI mice or
/// vibration on the desk.
const MOUSE_THRESHOLD: i32 = 5;

/// Timer ID for periodic mouse-position polling.
///
/// VLC creates a DirectX child window that intercepts `WM_MOUSEMOVE`,
/// so the screensaver's `wnd_proc` never sees mouse movement during
/// video playback. This timer polls `GetCursorPos` as a fallback.
const MOUSE_POLL_TIMER_ID: usize = 1;

/// Interval in milliseconds for the mouse-position polling timer.
const MOUSE_POLL_INTERVAL_MS: u32 = 200;

/// Custom message: IPC reload-config event was signaled.
///
/// Posted to the first screensaver window from the message loop
/// when the `ReloadConfig` named event fires.
const WM_IPC_RELOAD: u32 = windows::Win32::UI::WindowsAndMessaging::WM_USER + 101;

/// Per-window state stored via `GWLP_USERDATA`.
struct ScreensaverState {
    /// Cursor position at window creation (screen coordinates).
    initial_mouse: (i32, i32),
    /// Active media renderer (image or video), if available.
    renderer: Option<Box<dyn Renderer>>,
    /// Debug overlay state, when overlay is enabled.
    overlay: Option<OverlayState>,
    /// Whether the debug overlay is enabled.
    debug_overlay: bool,
    /// Current window dimensions `(width, height)`.
    window_size: (u32, u32),
    /// Current media source, used to detect changes on reload.
    media_source: MediaSource,
    /// Where the config was loaded from.
    config_source: ConfigSource,
}

/// Data passed to `WM_CREATE` via `lpCreateParams`.
///
/// Constructed on the stack in [`run`] and read during the
/// synchronous `WM_CREATE` dispatch inside `CreateWindowExW`.
struct CreateParams {
    config: Config,
    config_source: ConfigSource,
    monitor_name: String,
}

// ── public API ──────────────────────────────────────────────────

/// Runs the screensaver on the given monitors.
///
/// Creates one fullscreen borderless window per monitor, hides the
/// cursor, and runs the Win32 message loop until user input exits.
///
/// # Errors
///
/// Returns an error if window registration or creation fails.
#[allow(unsafe_code)]
pub fn run(
    monitors: &[MonitorInfo],
    config: &Config,
    config_source: ConfigSource,
) -> anyhow::Result<()> {
    anyhow::ensure!(!monitors.is_empty(), "no monitors to display on");

    // SAFETY: `GetModuleHandleW(None)` returns the current module.
    let module = unsafe { GetModuleHandleW(None) }?;

    register_class(module.into())?;

    // SAFETY: `ShowCursor(false)` hides the system cursor.
    unsafe {
        ShowCursor(false);
    }

    for monitor in monitors {
        info!(
            name = %monitor.name,
            width = monitor.rect.width,
            height = monitor.rect.height,
            "creating screensaver window",
        );

        let mut params = CreateParams {
            config: config.clone(),
            config_source,
            monitor_name: monitor.name.clone(),
        };

        create_fullscreen_window(module.into(), monitor, &mut params)?;
    }

    info!("entering message loop");
    run_message_loop();
    info!("message loop exited");

    // SAFETY: restore cursor.
    unsafe {
        ShowCursor(true);
    }

    Ok(())
}

// ── window class ────────────────────────────────────────────────

/// Registers the screensaver window class.
#[allow(unsafe_code)]
fn register_class(instance: windows::Win32::Foundation::HINSTANCE) -> anyhow::Result<()> {
    let class_name = windows::core::w!("VidSaverScreensaver");

    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>()
            .try_into()
            .expect("WNDCLASSEXW size fits u32"),
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        lpszClassName: class_name,
        ..Default::default()
    };

    // SAFETY: `wc` is fully initialized with valid fields.
    let atom = unsafe { RegisterClassExW(&raw const wc) };
    anyhow::ensure!(atom != 0, "RegisterClassExW failed");

    Ok(())
}

/// Creates a fullscreen borderless topmost window on the monitor.
#[allow(unsafe_code)]
fn create_fullscreen_window(
    instance: windows::Win32::Foundation::HINSTANCE,
    monitor: &MonitorInfo,
    params: &mut CreateParams,
) -> anyhow::Result<HWND> {
    let class_name = windows::core::w!("VidSaverScreensaver");
    let window_name = windows::core::w!("VidSaver");

    // SAFETY: class is registered, instance is valid. `params` pointer
    // is valid for the duration of `CreateWindowExW` because `WM_CREATE`
    // is dispatched synchronously.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            class_name,
            window_name,
            WS_POPUP | WS_VISIBLE,
            monitor.rect.left,
            monitor.rect.top,
            monitor.rect.width.try_into().unwrap_or(i32::MAX),
            monitor.rect.height.try_into().unwrap_or(i32::MAX),
            None,
            None,
            instance,
            Some(std::ptr::from_mut(params).cast()),
        )
    }?;

    // SAFETY: `hwnd` is valid from `CreateWindowExW`.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    Ok(hwnd)
}

// ── message loop ────────────────────────────────────────────────

/// Runs the Win32 message loop, watching for IPC events.
///
/// Uses `MsgWaitForMultipleObjects` to simultaneously wait for
/// window messages and IPC named events (Shutdown, `ReloadConfig`).
#[allow(unsafe_code)]
fn run_message_loop() {
    let ipc_handles = create_ipc_event_handles();
    let mut msg = MSG::default();

    loop {
        // SAFETY: valid event handles and `QS_ALLINPUT` mask.
        let result =
            unsafe { MsgWaitForMultipleObjects(Some(&ipc_handles), false, INFINITE, QS_ALLINPUT) };

        match result.0 {
            // Shutdown event signaled.
            0 => {
                info!("IPC shutdown signal received");
                // SAFETY: no preconditions.
                unsafe { PostQuitMessage(0) };
            }
            // ReloadConfig event signaled.
            1 => {
                info!("IPC reload-config signal received");
                dispatch_ipc_reload();
            }
            // Window messages available.
            2 => {
                if !drain_messages(&mut msg) {
                    break;
                }
            }
            other => {
                warn!(code = other, "MsgWaitForMultipleObjects unexpected");
                break;
            }
        }
    }

    close_ipc_handles(&ipc_handles);
}

/// Creates named event handles for IPC signals.
///
/// Returns `[shutdown_event, reload_event]`. Events are auto-reset
/// and initially non-signaled.
#[allow(unsafe_code)]
fn create_ipc_event_handles() -> [windows::Win32::Foundation::HANDLE; 2] {
    let shutdown_name = IpcSignal::Shutdown.full_event_name();
    let reload_name = IpcSignal::ReloadConfig.full_event_name();

    // SAFETY: valid name strings, no security attributes.
    let shutdown = unsafe {
        CreateEventW(
            None,
            false,
            false,
            &windows::core::HSTRING::from(&shutdown_name),
        )
    }
    .expect("CreateEventW for shutdown");

    let reload = unsafe {
        CreateEventW(
            None,
            false,
            false,
            &windows::core::HSTRING::from(&reload_name),
        )
    }
    .expect("CreateEventW for reload-config");

    [shutdown, reload]
}

/// Closes IPC event handles.
#[allow(unsafe_code)]
fn close_ipc_handles(handles: &[windows::Win32::Foundation::HANDLE]) {
    for &h in handles {
        // SAFETY: handles were obtained from `CreateEventW`.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
}

/// Dispatches `WM_IPC_RELOAD` to all screensaver windows.
///
/// Enumerates top-level windows of our class and posts the custom
/// message to each one.
#[allow(unsafe_code)]
fn dispatch_ipc_reload() {
    // SAFETY: `GetCurrentThreadId` has no preconditions.
    let thread_id = unsafe { GetCurrentThreadId() };

    // SAFETY: callback receives valid HWNDs belonging to our thread.
    unsafe {
        let _ = EnumThreadWindows(thread_id, Some(enum_post_reload), LPARAM(0));
    }
}

/// Callback for `EnumThreadWindows`: posts `WM_IPC_RELOAD` to each window.
///
/// # Safety
///
/// Called by `EnumThreadWindows`. `hwnd` is a valid window handle
/// owned by the current thread.
#[allow(unsafe_code)]
unsafe extern "system" fn enum_post_reload(
    hwnd: HWND,
    _lparam: LPARAM,
) -> windows::Win32::Foundation::BOOL {
    // SAFETY: posting to a valid HWND on our thread.
    unsafe {
        let _ = PostMessageW(hwnd, WM_IPC_RELOAD, WPARAM(0), LPARAM(0));
    }
    windows::Win32::Foundation::TRUE
}

/// Drains all pending window messages. Returns `false` on `WM_QUIT`.
#[allow(unsafe_code)]
fn drain_messages(msg: &mut MSG) -> bool {
    loop {
        // SAFETY: `PeekMessageW` with valid MSG pointer.
        let has_msg = unsafe { PeekMessageW(msg, None, 0, 0, PM_REMOVE) };
        if !has_msg.as_bool() {
            return true;
        }
        if msg.message == WM_QUIT {
            return false;
        }
        // SAFETY: `msg` is valid from `PeekMessageW`.
        unsafe {
            let _ = TranslateMessage(&raw const *msg);
            DispatchMessageW(&raw const *msg);
        }
    }
}

// ── window procedure ────────────────────────────────────────────

/// Window procedure for the screensaver.
///
/// # Safety
///
/// Called by the Win32 message dispatch system. `hwnd` must be a
/// valid window handle created by [`create_fullscreen_window`].
#[allow(unsafe_code)]
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => handle_create(hwnd, lparam),
        WM_DESTROY => handle_destroy(hwnd),
        WM_PAINT => handle_paint(hwnd),
        WM_SIZE => handle_size(hwnd, lparam),
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => handle_timer(hwnd),
        WM_IPC_RELOAD => handle_ipc_reload(hwnd),
        player::WM_VLC_END_REACHED => handle_vlc_end_reached(hwnd),
        WM_KEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            // SAFETY: `PostQuitMessage` has no preconditions.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_MOUSEMOVE => handle_mouse_move(hwnd),
        // SAFETY: default processing for unhandled messages.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ── message handlers ────────────────────────────────────────────

/// `WM_CREATE`: initialize renderer, overlay, and store state.
#[allow(unsafe_code)]
fn handle_create(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let mut point = POINT::default();
    // SAFETY: `GetCursorPos` writes to a valid POINT.
    unsafe {
        let _ = GetCursorPos(&raw mut point);
    }

    // Extract CreateParams from CREATESTRUCTW::lpCreateParams.
    // SAFETY: `lparam` points to a valid `CREATESTRUCTW` during `WM_CREATE`.
    let params = unsafe {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        &mut *(cs.lpCreateParams.cast::<CreateParams>())
    };

    // Build the renderer based on media source type.
    let (renderer, image_size) = build_renderer(hwnd, &params.config);

    // Build overlay if enabled.
    let overlay_state = if params.config.debug_overlay {
        build_overlay(params, image_size)
    } else {
        None
    };

    let client = crate::image::get_client_rect(hwnd);
    let w = (client.right - client.left).unsigned_abs();
    let h = (client.bottom - client.top).unsigned_abs();

    let state = Box::new(ScreensaverState {
        initial_mouse: (point.x, point.y),
        renderer,
        overlay: overlay_state,
        debug_overlay: params.config.debug_overlay,
        window_size: (w, h),
        media_source: params.config.media_source.clone(),
        config_source: params.config_source,
    });

    // SAFETY: storing a heap pointer in the window's user data.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    }

    // Start mouse-position polling timer. VLC's DirectX child window
    // intercepts WM_MOUSEMOVE, so we poll GetCursorPos as a fallback.
    // SAFETY: `SetTimer` on a valid HWND with no callback (fires WM_TIMER).
    unsafe {
        SetTimer(hwnd, MOUSE_POLL_TIMER_ID, MOUSE_POLL_INTERVAL_MS, None);
    }

    LRESULT(0)
}

/// `WM_DESTROY`: clean up renderer and free state.
#[allow(unsafe_code)]
fn handle_destroy(hwnd: HWND) -> LRESULT {
    // SAFETY: reading the user-data pointer set in `handle_create`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if !ptr.is_null() {
        // Stop the mouse-polling timer before cleanup.
        // SAFETY: `KillTimer` on a valid HWND with our timer ID.
        unsafe {
            let _ = KillTimer(hwnd, MOUSE_POLL_TIMER_ID);
        }

        // SAFETY: pointer was created by `Box::into_raw` in `handle_create`.
        let mut state = unsafe { Box::from_raw(ptr) };

        if let Some(renderer) = &mut state.renderer {
            renderer.cleanup();
        }

        // Drop state (including overlay, which frees its HFONT via Drop).
        drop(state);

        // SAFETY: clearing user data on a valid HWND.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
    }

    // SAFETY: `PostQuitMessage` has no preconditions.
    unsafe {
        PostQuitMessage(0);
    }

    LRESULT(0)
}

/// `WM_PAINT`: render media and overlay.
#[allow(unsafe_code)]
fn handle_paint(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if ptr.is_null() {
        return paint_black(hwnd);
    }

    // SAFETY: pointer was set in `handle_create` and is valid until `WM_DESTROY`.
    let state = unsafe { &*ptr };

    // If the renderer manages its own video surface (e.g. VLC via
    // DirectX), skip GDI painting to avoid overwriting its output.
    // We still call BeginPaint/EndPaint to validate the update region.
    let renderer_owns_surface = state
        .renderer
        .as_ref()
        .is_some_and(|r| r.owns_window_surface());

    let mut ps = PAINTSTRUCT::default();
    // SAFETY: `BeginPaint` on a valid HWND.
    let hdc = unsafe { BeginPaint(hwnd, &raw mut ps) };

    if !renderer_owns_surface {
        // Fill with black first (covers letterbox areas).
        fill_black(hdc, &ps.rcPaint);

        // Render media (GDI-based renderers like ImageRenderer).
        if let Some(renderer) = &state.renderer
            && let Err(e) = renderer.render(hdc, &ps.rcPaint)
        {
            error!("render error: {e}");
        }

        // Render overlay.
        if state.debug_overlay
            && let Some(overlay_state) = &state.overlay
        {
            #[allow(clippy::cast_possible_wrap)]
            let window_h = state.window_size.1 as i32;
            overlay::render_overlay(hdc, overlay_state, window_h);
        }
    }

    // SAFETY: `EndPaint` matches the `BeginPaint` above.
    unsafe {
        let _ = EndPaint(hwnd, &raw const ps);
    }

    LRESULT(0)
}

/// `WM_SIZE`: update window dimensions and notify renderer.
#[allow(unsafe_code)]
fn handle_size(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if !ptr.is_null() {
        // SAFETY: pointer was set in `handle_create`.
        let state = unsafe { &mut *ptr };

        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
        let w = (lparam.0 & 0xFFFF) as u32;
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
        let h = ((lparam.0 >> 16) & 0xFFFF) as u32;

        state.window_size = (w, h);

        if let Some(renderer) = &mut state.renderer
            && let Err(e) = renderer.on_resize(w, h)
        {
            error!("resize error: {e}");
        }
    }

    LRESULT(0)
}

/// `WM_MOUSEMOVE`: exit if the cursor moved beyond the jitter threshold.
#[allow(unsafe_code)]
fn handle_mouse_move(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if !ptr.is_null() {
        // SAFETY: pointer was set in `handle_create`.
        let state = unsafe { &*ptr };

        let mut point = POINT::default();
        // SAFETY: `GetCursorPos` writes to a valid POINT.
        unsafe {
            let _ = GetCursorPos(&raw mut point);
        }

        if mouse_moved_beyond_threshold(state.initial_mouse, (point.x, point.y)) {
            // SAFETY: `PostQuitMessage` has no preconditions.
            unsafe {
                PostQuitMessage(0);
            }
        }
    }

    LRESULT(0)
}

/// `WM_TIMER`: poll mouse position as a fallback for VLC mode.
///
/// VLC creates a DirectX child window that captures `WM_MOUSEMOVE`,
/// so the screensaver never sees mouse movement during video playback.
/// This timer-based approach polls `GetCursorPos` to detect movement.
#[allow(unsafe_code)]
fn handle_timer(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if !ptr.is_null() {
        // SAFETY: pointer was set in `handle_create`.
        let state = unsafe { &*ptr };

        let mut point = POINT::default();
        // SAFETY: `GetCursorPos` writes to a valid POINT.
        unsafe {
            let _ = GetCursorPos(&raw mut point);
        }

        if mouse_moved_beyond_threshold(state.initial_mouse, (point.x, point.y)) {
            // SAFETY: `PostQuitMessage` has no preconditions.
            unsafe {
                PostQuitMessage(0);
            }
        }
    }

    LRESULT(0)
}

/// `WM_VLC_END_REACHED`: forward to renderer for loop handling.
#[allow(unsafe_code)]
fn handle_vlc_end_reached(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if !ptr.is_null() {
        // SAFETY: pointer was set in `handle_create`.
        let state = unsafe { &mut *ptr };

        if let Some(renderer) = &mut state.renderer {
            renderer.on_playback_ended();
        }
    }

    LRESULT(0)
}

/// `WM_IPC_RELOAD`: reload config and reinitialize renderer if
/// the media source changed.
#[allow(unsafe_code)]
fn handle_ipc_reload(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if ptr.is_null() {
        return LRESULT(0);
    }

    // SAFETY: pointer was set in `handle_create`.
    let state = unsafe { &mut *ptr };

    let Ok((new_config, new_source)) = vidsaver_core::config::Config::load() else {
        warn!("failed to reload config, keeping current");
        return LRESULT(0);
    };

    info!(source = %new_source, "config reloaded");

    // Only reinitialize renderer if the media source changed.
    if new_config.media_source != state.media_source {
        info!("media source changed, reinitializing renderer");

        // Clean up old renderer.
        if let Some(renderer) = &mut state.renderer {
            renderer.cleanup();
        }

        let (renderer, image_size) = build_renderer(hwnd, &new_config);
        state.renderer = renderer;
        state.media_source = new_config.media_source.clone();

        // Rebuild overlay if enabled.
        if new_config.debug_overlay {
            let params = CreateParams {
                config: new_config.clone(),
                config_source: new_source,
                monitor_name: String::new(),
            };
            state.overlay = build_overlay(&params, image_size);
        }

        // Trigger a repaint.
        // SAFETY: hwnd is valid, None means entire client area.
        unsafe {
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    state.debug_overlay = new_config.debug_overlay;
    state.config_source = new_source;

    LRESULT(0)
}

// ── helpers ─────────────────────────────────────────────────────

/// Constructs the appropriate renderer and initializes it.
///
/// Returns `(Some(renderer), image_size)` on success, or
/// `(None, (0, 0))` if no renderer is available for the media type.
fn build_renderer(hwnd: HWND, config: &Config) -> (Option<Box<dyn Renderer>>, (u32, u32)) {
    if config.media_source.is_image() {
        let mut renderer = ImageRenderer::new();
        match renderer.init(hwnd, config) {
            Ok(()) => {
                let size = renderer.image_size();
                (Some(Box::new(renderer)), size)
            }
            Err(e) => {
                error!("failed to initialize image renderer: {e}");
                (None, (0, 0))
            }
        }
    } else {
        let mut renderer = VlcPlayer::new();
        match renderer.init(hwnd, config) {
            Ok(()) => (Some(Box::new(renderer)), (0, 0)),
            Err(e) => {
                error!("failed to initialize VLC player: {e}");
                (None, (0, 0))
            }
        }
    }
}

/// Builds the overlay state from config and media dimensions.
fn build_overlay(params: &CreateParams, image_size: (u32, u32)) -> Option<OverlayState> {
    let (playback_state, loop_count, mute) = match &params.config.media_source {
        MediaSource::Video {
            loop_mode, mute, ..
        } => {
            let state = match loop_mode {
                LoopMode::Infinite => "playing (loop)".to_owned(),
                LoopMode::Once => "playing (once)".to_owned(),
                LoopMode::Count(n) => format!("playing ({n}x)"),
            };
            (state, Some(0_u32), Some(*mute))
        }
        MediaSource::Image { .. } => ("static".to_owned(), None, None),
    };

    let info = OverlayInfo {
        media_path: params.config.media_source.path().clone(),
        resolution: image_size,
        fps: 0.0,
        playback_state,
        loop_count,
        mute,
        config_source: params.config_source,
        monitor_info: params.monitor_name.clone(),
    };

    match overlay::create_overlay(&info) {
        Ok(state) => Some(state),
        Err(e) => {
            error!("failed to create overlay: {e}");
            None
        }
    }
}

/// Fills a rectangle with black using a stock brush.
#[allow(unsafe_code)]
fn fill_black(hdc: HDC, rect: &RECT) {
    // SAFETY: using a stock black brush to fill a valid rectangle.
    unsafe {
        let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
        FillRect(hdc, &raw const *rect, brush);
    }
}

/// Fallback `WM_PAINT` handler: fills the entire window with black.
#[allow(unsafe_code)]
fn paint_black(hwnd: HWND) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: `BeginPaint`/`EndPaint` on a valid HWND.
    unsafe {
        let hdc = BeginPaint(hwnd, &raw mut ps);
        fill_black(hdc, &ps.rcPaint);
        let _ = EndPaint(hwnd, &raw const ps);
    }
    LRESULT(0)
}

/// Returns `true` if the cursor moved more than [`MOUSE_THRESHOLD`]
/// pixels from the initial position.
fn mouse_moved_beyond_threshold(initial: (i32, i32), current: (i32, i32)) -> bool {
    let dx = (current.0 - initial.0).abs();
    let dy = (current.1 - initial.1).abs();
    dx > MOUSE_THRESHOLD || dy > MOUSE_THRESHOLD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_threshold_no_movement() {
        assert!(!mouse_moved_beyond_threshold((100, 200), (100, 200)));
    }

    #[test]
    fn test_threshold_within_jitter() {
        assert!(!mouse_moved_beyond_threshold((100, 200), (103, 202)));
        assert!(!mouse_moved_beyond_threshold((100, 200), (105, 200)));
        assert!(!mouse_moved_beyond_threshold((100, 200), (100, 205)));
    }

    #[test]
    fn test_threshold_exceeds_horizontal() {
        assert!(mouse_moved_beyond_threshold((100, 200), (106, 200)));
    }

    #[test]
    fn test_threshold_exceeds_vertical() {
        assert!(mouse_moved_beyond_threshold((100, 200), (100, 206)));
    }

    #[test]
    fn test_threshold_exceeds_diagonal() {
        assert!(mouse_moved_beyond_threshold((100, 200), (106, 206)));
    }

    #[test]
    fn test_threshold_negative_movement() {
        assert!(mouse_moved_beyond_threshold((100, 200), (93, 200)));
        assert!(mouse_moved_beyond_threshold((100, 200), (100, 193)));
    }

    #[test]
    fn test_threshold_boundary_exact() {
        // Exactly at threshold — should NOT trigger (> not >=).
        assert!(!mouse_moved_beyond_threshold((0, 0), (5, 0)));
        assert!(!mouse_moved_beyond_threshold((0, 0), (0, 5)));
        // One pixel beyond — should trigger.
        assert!(mouse_moved_beyond_threshold((0, 0), (6, 0)));
        assert!(mouse_moved_beyond_threshold((0, 0), (0, 6)));
    }

    #[test]
    fn test_wm_ipc_reload_does_not_collide_with_vlc() {
        // WM_IPC_RELOAD and WM_VLC_END_REACHED must be distinct.
        assert_ne!(WM_IPC_RELOAD, player::WM_VLC_END_REACHED);
    }

    #[test]
    fn test_wm_ipc_reload_is_above_wm_user() {
        const {
            assert!(WM_IPC_RELOAD >= windows::Win32::UI::WindowsAndMessaging::WM_USER);
        }
    }

    #[test]
    fn test_create_ipc_event_handles_smoke() {
        // Should create two valid handles without panicking.
        let handles = create_ipc_event_handles();
        assert!(!handles[0].is_invalid());
        assert!(!handles[1].is_invalid());
        close_ipc_handles(&handles);
    }
}
