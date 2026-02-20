//! Fullscreen screensaver window with Win32 message loop.
//!
//! Creates borderless topmost windows on the specified monitors,
//! fills them with black, and exits on user input (mouse movement
//! beyond a jitter threshold, keyboard, or mouse buttons).

use std::mem::size_of;

use tracing::info;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, EndPaint, FillRect, GetStockObject, HBRUSH, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, MSG, PostQuitMessage, RegisterClassExW, SW_SHOW,
    SetWindowLongPtrW, ShowCursor, ShowWindow, TranslateMessage, WM_CREATE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WM_TIMER,
    WNDCLASSEXW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::multimonitor::MonitorInfo;

/// Minimum mouse movement in pixels to trigger screensaver exit.
///
/// Small threshold to ignore jitter from high-DPI mice or
/// vibration on the desk.
const MOUSE_THRESHOLD: i32 = 5;

/// Per-window state stored via `GWLP_USERDATA`.
struct ScreensaverState {
    /// Cursor position at window creation (screen coordinates).
    initial_mouse: (i32, i32),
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
pub fn run(monitors: &[MonitorInfo]) -> anyhow::Result<()> {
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
        create_fullscreen_window(module.into(), monitor)?;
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
) -> anyhow::Result<HWND> {
    let class_name = windows::core::w!("VidSaverScreensaver");
    let window_name = windows::core::w!("VidSaver");

    // SAFETY: class is registered, instance is valid.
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
            None,
        )
    }?;

    // SAFETY: `hwnd` is valid from `CreateWindowExW`.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    Ok(hwnd)
}

// ── message loop ────────────────────────────────────────────────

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
        WM_CREATE => handle_create(hwnd),
        WM_DESTROY => handle_destroy(hwnd),
        WM_PAINT => handle_paint(hwnd),
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => LRESULT(0),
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

/// `WM_CREATE`: store the initial cursor position for jitter detection.
#[allow(unsafe_code)]
fn handle_create(hwnd: HWND) -> LRESULT {
    let mut point = POINT::default();
    // SAFETY: `GetCursorPos` writes to a valid POINT.
    unsafe {
        let _ = GetCursorPos(&raw mut point);
    }

    let state = Box::new(ScreensaverState {
        initial_mouse: (point.x, point.y),
    });

    // SAFETY: storing a heap pointer in the window's user data.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    }

    LRESULT(0)
}

/// `WM_DESTROY`: free state and post quit.
#[allow(unsafe_code)]
fn handle_destroy(hwnd: HWND) -> LRESULT {
    // SAFETY: reading the user-data pointer set in `handle_create`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ScreensaverState;

    if !ptr.is_null() {
        // SAFETY: pointer was created by `Box::into_raw` in `handle_create`.
        unsafe {
            drop(Box::from_raw(ptr));
        }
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

/// `WM_PAINT`: fill the window with black.
#[allow(unsafe_code)]
fn handle_paint(hwnd: HWND) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();

    // SAFETY: `BeginPaint`/`EndPaint` on a valid HWND.
    unsafe {
        let hdc = BeginPaint(hwnd, &raw mut ps);
        let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
        FillRect(hdc, &raw const ps.rcPaint, brush);
        let _ = EndPaint(hwnd, &raw const ps);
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

// ── helpers ─────────────────────────────────────────────────────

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
}
