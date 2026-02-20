//! Image renderer: load, scale, and display static images via GDI.
//!
//! Supports JPEG, PNG, GIF (first frame), BMP, and WebP via the
//! `image` crate. HEIF/HEIC support is planned via `libheif-rs`.

// Items in this module are used once the screensaver wires in ImageRenderer.
#![allow(dead_code)] // Reason: wired into screensaver in a subsequent step.

use std::path::{Path, PathBuf};

use anyhow::Context;
use tracing::info;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, STRETCH_HALFTONE,
    SelectObject, SetStretchBltMode, StretchBlt,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::renderer::Renderer;
use vidsaver_core::config::Config;

// ── scaling math ───────────────────────────────────────────────────

/// Destination rectangle for aspect-ratio-preserving rendering.
///
/// Describes where the scaled image should be placed within the
/// window, with `(x, y)` offset for centering (letterbox/pillarbox).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScaledRect {
    /// Horizontal offset from the left edge of the window.
    pub x: i32,
    /// Vertical offset from the top edge of the window.
    pub y: i32,
    /// Scaled image width in pixels.
    pub width: u32,
    /// Scaled image height in pixels.
    pub height: u32,
}

/// Computes the destination rectangle to fit `(src_w, src_h)` into
/// `(dst_w, dst_h)` while preserving aspect ratio and centering.
///
/// Returns `None` if any dimension is zero.
pub(crate) fn fit_to_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Option<ScaledRect> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }

    // Cross-multiply to compare aspect ratios without floating point:
    // src_w/src_h vs dst_w/dst_h  =>  src_w * dst_h vs src_h * dst_w
    let src_cross = u64::from(src_w) * u64::from(dst_h);
    let dst_cross = u64::from(src_h) * u64::from(dst_w);

    #[allow(clippy::cast_possible_truncation)] // Result is <= dst dimension, which is u32.
    let (scaled_w, scaled_h) = if src_cross > dst_cross {
        // Image is wider than window — fit to width, letterbox top/bottom.
        let w = dst_w;
        let h = (u64::from(src_h) * u64::from(dst_w) / u64::from(src_w)) as u32;
        (w, h)
    } else {
        // Image is taller (or equal) — fit to height, pillarbox left/right.
        let h = dst_h;
        let w = (u64::from(src_w) * u64::from(dst_h) / u64::from(src_h)) as u32;
        (w, h)
    };

    #[allow(clippy::cast_possible_wrap)]
    let x = (dst_w.saturating_sub(scaled_w) / 2) as i32;
    #[allow(clippy::cast_possible_wrap)]
    let y = (dst_h.saturating_sub(scaled_h) / 2) as i32;

    Some(ScaledRect {
        x,
        y,
        width: scaled_w,
        height: scaled_h,
    })
}

// ── GDI bitmap wrapper ─────────────────────────────────────────────

/// RAII wrapper for a GDI memory DC holding a DIB section bitmap.
///
/// Created once from decoded pixel data during [`ImageRenderer::init`].
/// Dropped when the renderer is cleaned up or the window is destroyed.
struct GdiBitmap {
    /// Memory device context with the bitmap selected.
    mem_dc: HDC,
    /// DIB section bitmap handle.
    hbitmap: HBITMAP,
    /// Original bitmap that was in the DC (restored on drop).
    old_bitmap: HGDIOBJ,
    /// Image width in pixels.
    width: u32,
    /// Image height in pixels.
    height: u32,
}

impl GdiBitmap {
    /// Creates a GDI DIB section from BGRA pixel data.
    ///
    /// `pixels` must be `width * height * 4` bytes in top-down BGRA order.
    ///
    /// # Errors
    ///
    /// Returns an error if GDI resource creation fails.
    #[allow(unsafe_code)]
    fn from_bgra(screen_dc: HDC, width: u32, height: u32, pixels: &[u8]) -> anyhow::Result<Self> {
        let expected_len = (width as usize) * (height as usize) * 4;
        anyhow::ensure!(
            pixels.len() == expected_len,
            "pixel buffer length mismatch: expected {expected_len}, got {}",
            pixels.len(),
        );

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>())
                    .expect("BITMAPINFOHEADER size fits u32"),
                biWidth: i32::try_from(width).context("image width exceeds i32")?,
                // Negative height = top-down DIB (matches image crate row order).
                biHeight: -i32::try_from(height).context("image height exceeds i32")?,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        // SAFETY: `CreateCompatibleDC` with a valid screen DC.
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        anyhow::ensure!(!mem_dc.is_invalid(), "CreateCompatibleDC failed");

        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();

        // SAFETY: `bmi` is valid, `bits_ptr` receives the pixel buffer pointer.
        let hbitmap = unsafe {
            CreateDIBSection(
                screen_dc,
                &raw const bmi,
                DIB_RGB_COLORS,
                &raw mut bits_ptr,
                None,
                0,
            )
        }
        .context("CreateDIBSection failed")?;

        anyhow::ensure!(!bits_ptr.is_null(), "CreateDIBSection returned null bits");

        // SAFETY: `bits_ptr` points to `width * height * 4` writable bytes
        // owned by the DIB section (valid while `hbitmap` is alive).
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits_ptr.cast::<u8>(), pixels.len());
        }

        // SAFETY: selecting the bitmap into the compatible DC.
        let old_bitmap = unsafe { SelectObject(mem_dc, hbitmap) };

        Ok(Self {
            mem_dc,
            hbitmap,
            old_bitmap,
            width,
            height,
        })
    }
}

#[allow(unsafe_code)]
impl Drop for GdiBitmap {
    fn drop(&mut self) {
        // SAFETY: restoring the original bitmap and releasing GDI resources
        // that were created in `from_bgra`.
        unsafe {
            SelectObject(self.mem_dc, self.old_bitmap);
            let _ = DeleteObject(self.hbitmap);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

// ── image loading ──────────────────────────────────────────────────

/// Loads an image from disk and converts to BGRA pixel buffer.
///
/// Supports JPEG, PNG, GIF (first frame), BMP, WebP via the `image`
/// crate. Returns `(pixels_bgra, width, height)`.
fn load_image_bgra(path: &Path) -> anyhow::Result<(Vec<u8>, u32, u32)> {
    // TODO(@human): add libheif-rs for HEIF/HEIC support.
    let img =
        image::open(path).with_context(|| format!("failed to open image: {}", path.display()))?;

    let rgba = img.into_rgba8();
    let (w, h) = (rgba.width(), rgba.height());

    // Swizzle RGBA → BGRA in-place (GDI expects BGRA).
    let mut pixels = rgba.into_raw();
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.swap(0, 2); // R <-> B
    }

    Ok((pixels, w, h))
}

// ── ImageRenderer ──────────────────────────────────────────────────

/// Renders a static image onto the screensaver window via GDI.
///
/// The image is decoded and uploaded to a GDI DIB section once during
/// [`init`](Renderer::init). Each [`render`](Renderer::render) call
/// uses `StretchBlt` to scale it into the paint DC with HALFTONE
/// interpolation, preserving aspect ratio and letterboxing with black.
pub struct ImageRenderer {
    /// Decoded GDI bitmap, created during `init`.
    bitmap: Option<GdiBitmap>,
    /// Path to the image file (from config).
    image_path: PathBuf,
    /// Native image dimensions `(width, height)`.
    image_size: (u32, u32),
}

impl ImageRenderer {
    /// Creates an uninitialized `ImageRenderer`.
    pub fn new() -> Self {
        Self {
            bitmap: None,
            image_path: PathBuf::new(),
            image_size: (0, 0),
        }
    }
}

#[allow(unsafe_code)]
impl Renderer for ImageRenderer {
    fn init(&mut self, hwnd: HWND, config: &Config) -> anyhow::Result<()> {
        let path = config.media_source.path();
        self.image_path.clone_from(path);

        info!(path = %path.display(), "loading image");

        let (pixels, w, h) = load_image_bgra(path)?;
        self.image_size = (w, h);

        info!(width = w, height = h, "image decoded");

        // SAFETY: `GetDC(hwnd)` returns the screen DC for the window.
        let screen_dc = unsafe { GetDC(hwnd) };
        let bitmap = GdiBitmap::from_bgra(screen_dc, w, h, &pixels);

        // SAFETY: `ReleaseDC` returns the borrowed DC.
        unsafe {
            ReleaseDC(hwnd, screen_dc);
        }

        self.bitmap = Some(bitmap?);
        Ok(())
    }

    fn render(&self, hdc: HDC, rect: &RECT) -> anyhow::Result<()> {
        let Some(bitmap) = &self.bitmap else {
            return Ok(());
        };

        let dst_w = (rect.right - rect.left).unsigned_abs();
        let dst_h = (rect.bottom - rect.top).unsigned_abs();

        let Some(scaled) = fit_to_rect(bitmap.width, bitmap.height, dst_w, dst_h) else {
            return Ok(());
        };

        // SAFETY: `SetStretchBltMode` with HALFTONE for quality scaling.
        unsafe {
            SetStretchBltMode(hdc, STRETCH_HALFTONE);
        }

        #[allow(clippy::cast_possible_wrap)]
        let (src_w, src_h) = (bitmap.width as i32, bitmap.height as i32);
        #[allow(clippy::cast_possible_wrap)]
        let scaled_w = scaled.width as i32;
        #[allow(clippy::cast_possible_wrap)]
        let scaled_h = scaled.height as i32;

        // SAFETY: both DCs are valid — `hdc` from `BeginPaint`, `bitmap.mem_dc`
        // from `CreateCompatibleDC`. Source and destination rects are within bounds.
        let ok = unsafe {
            StretchBlt(
                hdc,
                scaled.x,
                scaled.y,
                scaled_w,
                scaled_h,
                bitmap.mem_dc,
                0,
                0,
                src_w,
                src_h,
                SRCCOPY,
            )
        };

        anyhow::ensure!(ok.as_bool(), "StretchBlt failed");

        Ok(())
    }

    fn on_resize(&mut self, _width: u32, _height: u32) -> anyhow::Result<()> {
        // StretchBlt scales dynamically — no re-creation needed.
        Ok(())
    }

    fn cleanup(&mut self) {
        self.bitmap = None;
    }
}

// ── helpers ────────────────────────────────────────────────────────

/// Returns the client rectangle of a window.
#[allow(unsafe_code)]
pub(crate) fn get_client_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: `hwnd` is a valid window handle.
    unsafe {
        let _ = GetClientRect(hwnd, &raw mut rect);
    }
    rect
}

// ── tests ──────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── scaling math ───────────────────────────────────────────────

    #[test]
    fn test_fit_exact_match() {
        let r = fit_to_rect(1920, 1080, 1920, 1080).expect("non-zero dimensions");
        assert_eq!(r.x, 0);
        assert_eq!(r.y, 0);
        assert_eq!(r.width, 1920);
        assert_eq!(r.height, 1080);
    }

    #[test]
    fn test_fit_wider_image() {
        // 1920x1080 image into 1000x1000 window — fit to width.
        let r = fit_to_rect(1920, 1080, 1000, 1000).expect("non-zero dimensions");
        assert_eq!(r.width, 1000);
        // 1080 * 1000 / 1920 = 562
        assert_eq!(r.height, 562);
        assert_eq!(r.x, 0);
        // (1000 - 562) / 2 = 219
        assert_eq!(r.y, 219);
    }

    #[test]
    fn test_fit_taller_image() {
        // 1080x1920 image into 1000x1000 window — fit to height.
        let r = fit_to_rect(1080, 1920, 1000, 1000).expect("non-zero dimensions");
        assert_eq!(r.height, 1000);
        // 1080 * 1000 / 1920 = 562
        assert_eq!(r.width, 562);
        // (1000 - 562) / 2 = 219
        assert_eq!(r.x, 219);
        assert_eq!(r.y, 0);
    }

    #[test]
    fn test_fit_zero_dimension_returns_none() {
        assert!(fit_to_rect(0, 100, 200, 200).is_none());
        assert!(fit_to_rect(100, 0, 200, 200).is_none());
        assert!(fit_to_rect(100, 100, 0, 200).is_none());
        assert!(fit_to_rect(100, 100, 200, 0).is_none());
    }

    #[test]
    fn test_fit_small_into_large() {
        // 100x50 into 1000x1000 — upscale, fit to width.
        let r = fit_to_rect(100, 50, 1000, 1000).expect("non-zero dimensions");
        assert_eq!(r.width, 1000);
        // 50 * 1000 / 100 = 500
        assert_eq!(r.height, 500);
        assert_eq!(r.x, 0);
        assert_eq!(r.y, 250);
    }

    #[test]
    fn test_fit_large_into_small() {
        // 4000x3000 into 800x600 — downscale, exact fit (same ratio).
        let r = fit_to_rect(4000, 3000, 800, 600).expect("non-zero dimensions");
        assert_eq!(r.width, 800);
        assert_eq!(r.height, 600);
        assert_eq!(r.x, 0);
        assert_eq!(r.y, 0);
    }

    #[test]
    fn test_fit_square_into_landscape() {
        // 500x500 into 1920x1080 — fit to height, pillarbox.
        let r = fit_to_rect(500, 500, 1920, 1080).expect("non-zero dimensions");
        assert_eq!(r.height, 1080);
        assert_eq!(r.width, 1080);
        // (1920 - 1080) / 2 = 420
        assert_eq!(r.x, 420);
        assert_eq!(r.y, 0);
    }

    #[test]
    fn test_fit_square_into_portrait() {
        // 500x500 into 1080x1920 — fit to width, letterbox.
        let r = fit_to_rect(500, 500, 1080, 1920).expect("non-zero dimensions");
        assert_eq!(r.width, 1080);
        assert_eq!(r.height, 1080);
        assert_eq!(r.x, 0);
        // (1920 - 1080) / 2 = 420
        assert_eq!(r.y, 420);
    }

    // ── load_image_bgra ────────────────────────────────────────────

    #[test]
    fn test_load_missing_file_returns_error() {
        let result = load_image_bgra(Path::new("nonexistent_test_image.png"));
        assert!(result.is_err());
    }

    // ── ImageRenderer ──────────────────────────────────────────────

    #[test]
    fn test_image_renderer_new_is_uninitialized() {
        let renderer = ImageRenderer::new();
        assert!(renderer.bitmap.is_none());
        assert_eq!(renderer.image_size, (0, 0));
    }
}
