//! Preview renderer for the Windows "Change screensaver" dialog (`/p`).
//!
//! Creates a `WS_CHILD` window inside the parent HWND supplied by
//! Windows, renders the configured media scaled to fit, and runs
//! until the parent destroys the child window.
//!
//! **Video behavior**: Video previews are always muted and loop
//! infinitely, regardless of the user's screensaver config. `LibVLC`
//! handles scaling to the small preview window internally.
//!
//! # Manual test procedure
//!
//! 1. Build the `.scr` in release mode:
//!    ```text
//!    cargo build -p vidsaver-scr --release
//!    copy target\release\vidsaver.exe target\release\vidsaver.scr
//!    ```
//! 2. Right-click `vidsaver.scr` → "Install".
//!    Or: `rundll32 desk.cpl,InstallScreenSaver %CD%\target\release\vidsaver.scr`
//! 3. Open **Settings → Personalization → Lock screen → Screen saver settings**.
//! 4. Select "vidsaver" from the drop-down. The small preview area on
//!    the monitor thumbnail should display the configured media.
//! 5. For video: verify it plays muted and loops in the preview area.
//! 6. Resize the dialog (if possible) or switch to another screensaver
//!    and back to verify `WM_SIZE` and re-creation.
//! 7. Click "Preview" (full screen) then move the mouse to exit —
//!    verify preview resumes in the dialog.

use std::mem::size_of;

use tracing::{error, info};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, EndPaint, FillRect, GetStockObject, HBRUSH, HDC, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DispatchMessageW,
    GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, MSG, RegisterClassExW, SW_SHOW,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, WM_CREATE, WM_DESTROY, WM_ERASEBKGND,
    WM_PAINT, WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_EX_LEFT, WS_VISIBLE,
};

use crate::image::ImageRenderer;
use crate::overlay::{self, OverlayState};
use crate::player::{self, VlcPlayer};
use crate::renderer::Renderer;
use vidsaver_core::config::Config;
use vidsaver_core::media::{ConfigSource, LoopMode, MediaSource, OverlayInfo};

// ── per-window state ─────────────────────────────────────────────

/// Per-window state stored via `GWLP_USERDATA`.
struct PreviewState {
    /// Active media renderer (image or video), if available.
    renderer: Option<Box<dyn Renderer>>,
    /// Debug overlay state, when overlay is enabled.
    overlay: Option<OverlayState>,
    /// Whether the debug overlay is enabled.
    debug_overlay: bool,
    /// Current window dimensions `(width, height)`.
    window_size: (u32, u32),
}

/// Data passed to `WM_CREATE` via `lpCreateParams`.
struct PreviewCreateParams {
    config: Config,
    config_source: ConfigSource,
}

// ── public API ───────────────────────────────────────────────────

/// Runs the preview inside the given parent window.
///
/// Creates a `WS_CHILD` window filling the parent's client area,
/// initializes the renderer, and runs the message loop until the
/// parent destroys the child.
///
/// # Errors
///
/// Returns an error if window registration or creation fails.
#[allow(unsafe_code)]
pub fn run(parent_hwnd: isize, config: &Config, config_source: ConfigSource) -> anyhow::Result<()> {
    let parent = HWND(parent_hwnd as *mut _);

    // SAFETY: `GetModuleHandleW(None)` returns the current module.
    let module = unsafe { GetModuleHandleW(None) }?;

    register_class(module.into())?;

    let mut client = RECT::default();
    // SAFETY: `GetClientRect` on a valid parent HWND.
    unsafe {
        let _ = GetClientRect(parent, &raw mut client);
    }

    let width = client.right - client.left;
    let height = client.bottom - client.top;

    let mut params = PreviewCreateParams {
        config: config.clone(),
        config_source,
    };

    info!(
        parent = parent_hwnd,
        width, height, "creating preview child window",
    );

    create_child_window(module.into(), parent, width, height, &mut params)?;

    info!("entering preview message loop");
    run_message_loop();
    info!("preview message loop exited");

    Ok(())
}

// ── window class ─────────────────────────────────────────────────

/// Window class name for the preview child window.
const CLASS_NAME: windows::core::PCWSTR = windows::core::w!("VidSaverPreview");

/// Registers the preview window class.
#[allow(unsafe_code)]
fn register_class(instance: windows::Win32::Foundation::HINSTANCE) -> anyhow::Result<()> {
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>()
            .try_into()
            .expect("WNDCLASSEXW size fits u32"),
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };

    // SAFETY: `wc` is fully initialized with valid fields.
    let atom = unsafe { RegisterClassExW(&raw const wc) };
    anyhow::ensure!(atom != 0, "RegisterClassExW failed for preview");

    Ok(())
}

/// Creates a child window filling the parent's client area.
#[allow(unsafe_code)]
fn create_child_window(
    instance: windows::Win32::Foundation::HINSTANCE,
    parent: HWND,
    width: i32,
    height: i32,
    params: &mut PreviewCreateParams,
) -> anyhow::Result<HWND> {
    // SAFETY: class is registered, instance and parent are valid.
    // `params` pointer is valid for the synchronous `WM_CREATE`.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LEFT,
            CLASS_NAME,
            windows::core::w!("VidSaverPreview"),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            width,
            height,
            parent,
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

// ── message loop ─────────────────────────────────────────────────

/// Runs the Win32 message loop until `WM_QUIT`.
#[allow(unsafe_code)]
fn run_message_loop() {
    let mut msg = MSG::default();

    loop {
        // SAFETY: `GetMessageW` with valid MSG pointer.
        let ret = unsafe { GetMessageW(&raw mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        // SAFETY: `msg` is valid from `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
}

// ── window procedure ─────────────────────────────────────────────

/// Window procedure for the preview child window.
///
/// # Safety
///
/// Called by the Win32 message dispatch system. `hwnd` must be a
/// valid window handle created by [`create_child_window`].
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
        player::WM_VLC_END_REACHED => handle_vlc_end_reached(hwnd),
        // No mouse/keyboard exit — parent window controls lifetime.
        // SAFETY: default processing for unhandled messages.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ── message handlers ─────────────────────────────────────────────

/// `WM_CREATE`: initialize renderer, overlay, and store state.
#[allow(unsafe_code)]
fn handle_create(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    // Extract PreviewCreateParams from CREATESTRUCTW::lpCreateParams.
    // SAFETY: `lparam` points to a valid `CREATESTRUCTW` during `WM_CREATE`.
    let params = unsafe {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        &mut *(cs.lpCreateParams.cast::<PreviewCreateParams>())
    };

    // Build renderer.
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

    let state = Box::new(PreviewState {
        renderer,
        overlay: overlay_state,
        debug_overlay: params.config.debug_overlay,
        window_size: (w, h),
    });

    // SAFETY: storing a heap pointer in the window's user data.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    }

    LRESULT(0)
}

/// `WM_DESTROY`: clean up renderer and free state.
#[allow(unsafe_code)]
fn handle_destroy(hwnd: HWND) -> LRESULT {
    // SAFETY: reading the user-data pointer set in `handle_create`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PreviewState;

    if !ptr.is_null() {
        // SAFETY: pointer was created by `Box::into_raw` in `handle_create`.
        let mut state = unsafe { Box::from_raw(ptr) };

        if let Some(renderer) = &mut state.renderer {
            renderer.cleanup();
        }

        drop(state);

        // SAFETY: clearing user data on a valid HWND.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
    }

    LRESULT(0)
}

/// `WM_PAINT`: render media and overlay.
#[allow(unsafe_code)]
fn handle_paint(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PreviewState;

    if ptr.is_null() {
        return paint_black(hwnd);
    }

    // SAFETY: pointer was set in `handle_create` and is valid until `WM_DESTROY`.
    let state = unsafe { &*ptr };

    let mut ps = PAINTSTRUCT::default();
    // SAFETY: `BeginPaint` on a valid HWND.
    let hdc = unsafe { BeginPaint(hwnd, &raw mut ps) };

    fill_black(hdc, &ps.rcPaint);

    // Render media.
    if let Some(renderer) = &state.renderer
        && let Err(e) = renderer.render(hdc, &ps.rcPaint)
    {
        error!("preview render error: {e}");
    }

    // Render overlay.
    if state.debug_overlay
        && let Some(overlay_state) = &state.overlay
    {
        #[allow(clippy::cast_possible_wrap)]
        let window_h = state.window_size.1 as i32;
        overlay::render_overlay(hdc, overlay_state, window_h);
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
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PreviewState;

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
            error!("preview resize error: {e}");
        }
    }

    LRESULT(0)
}

/// `WM_VLC_END_REACHED`: forward to renderer for loop handling.
#[allow(unsafe_code)]
fn handle_vlc_end_reached(hwnd: HWND) -> LRESULT {
    // SAFETY: reading user-data pointer.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PreviewState;

    if !ptr.is_null() {
        // SAFETY: pointer was set in `handle_create`.
        let state = unsafe { &mut *ptr };

        if let Some(renderer) = &mut state.renderer {
            renderer.on_playback_ended();
        }
    }

    LRESULT(0)
}

// ── helpers ──────────────────────────────────────────────────────

/// Constructs the appropriate renderer and initializes it.
///
/// For video sources, the config is overridden to always mute and
/// loop infinitely — preview is a silent ambient loop regardless
/// of what the user configured for the full screensaver.
fn build_renderer(hwnd: HWND, config: &Config) -> (Option<Box<dyn Renderer>>, (u32, u32)) {
    if config.media_source.is_image() {
        let mut renderer = ImageRenderer::new();
        match renderer.init(hwnd, config) {
            Ok(()) => {
                let size = renderer.image_size();
                (Some(Box::new(renderer)), size)
            }
            Err(e) => {
                error!("failed to initialize preview image renderer: {e}");
                (None, (0, 0))
            }
        }
    } else {
        // Force muted + infinite loop for preview, ignoring config.
        let preview_config = preview_video_config(config);
        let mut renderer = VlcPlayer::new();
        match renderer.init(hwnd, &preview_config) {
            Ok(()) => (Some(Box::new(renderer)), (0, 0)),
            Err(e) => {
                error!("failed to initialize preview VLC player: {e}");
                (None, (0, 0))
            }
        }
    }
}

/// Creates a config clone with video forced to mute + infinite loop.
///
/// Preview always plays silently on loop regardless of the user's
/// screensaver config.
fn preview_video_config(config: &Config) -> Config {
    let mut preview = config.clone();
    if let MediaSource::Video { ref path, .. } = config.media_source {
        preview.media_source = MediaSource::Video {
            path: path.clone(),
            loop_mode: LoopMode::Infinite,
            mute: true,
        };
    }
    preview
}

/// Builds the overlay state from config and media dimensions.
///
/// Video overlay always shows "preview (loop)" with mute=true,
/// matching the forced preview behavior.
fn build_overlay(params: &PreviewCreateParams, image_size: (u32, u32)) -> Option<OverlayState> {
    let (playback_state, loop_count, mute) = match &params.config.media_source {
        MediaSource::Video { .. } => {
            // Matches forced preview behavior: always muted, always looping.
            ("preview (loop)".to_owned(), Some(0_u32), Some(true))
        }
        MediaSource::Image { .. } => ("preview".to_owned(), None, None),
    };

    let info = OverlayInfo {
        media_path: params.config.media_source.path().clone(),
        resolution: image_size,
        fps: 0.0,
        playback_state,
        loop_count,
        mute,
        config_source: params.config_source,
        monitor_info: "preview".into(),
    };

    match overlay::create_overlay(&info) {
        Ok(state) => Some(state),
        Err(e) => {
            error!("failed to create preview overlay: {e}");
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
