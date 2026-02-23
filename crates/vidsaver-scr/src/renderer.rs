//! Trait for pluggable media renderers (video, image).
//!
//! Implementations handle initialization, per-frame rendering,
//! resize, and cleanup. The screensaver owns one [`Renderer`] per
//! window and calls these methods from the Win32 message loop.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::HDC;

use vidsaver_core::config::Config;

/// Pluggable media renderer for the screensaver window.
///
/// # Lifecycle
///
/// 1. [`init`](Self::init) — called once after the window is created.
/// 2. [`render`](Self::render) — called on each `WM_PAINT` or timer tick.
/// 3. [`on_resize`](Self::on_resize) — called when the window size changes.
/// 4. [`cleanup`](Self::cleanup) — called before the window is destroyed.
pub trait Renderer {
    /// Initializes the renderer for the given window and configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if initialization fails (e.g. media file
    /// not found, codec unavailable).
    fn init(&mut self, hwnd: HWND, config: &Config) -> anyhow::Result<()>;

    /// Renders one frame into the given device context.
    ///
    /// The screensaver calls `BeginPaint`/`EndPaint` and passes the
    /// resulting HDC and paint rectangle. Implementations must not
    /// call `BeginPaint` or `EndPaint` themselves.
    ///
    /// # Errors
    ///
    /// Returns an error if rendering fails.
    fn render(&self, hdc: HDC, rect: &RECT) -> anyhow::Result<()>;

    /// Handles a window resize.
    ///
    /// # Errors
    ///
    /// Returns an error if the resize cannot be handled.
    fn on_resize(&mut self, width: u32, height: u32) -> anyhow::Result<()>;

    /// Cleans up renderer resources before window destruction.
    fn cleanup(&mut self);

    /// Called when playback reaches the end (video only).
    ///
    /// The screensaver posts this from its message loop in response
    /// to `WM_VLC_END_REACHED`. Default: no-op for image renderers.
    fn on_playback_ended(&mut self) {}

    /// Returns `true` if the renderer manages its own painting.
    ///
    /// When `true`, the screensaver skips `fill_black` and GDI
    /// rendering in `WM_PAINT`, only calling `BeginPaint`/`EndPaint`
    /// to validate the update region. VLC uses this because it renders
    /// directly to the HWND via DirectX.
    fn owns_window_surface(&self) -> bool {
        false
    }
}
