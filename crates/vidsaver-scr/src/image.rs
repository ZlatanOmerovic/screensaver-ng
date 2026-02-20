//! Image renderer: load, scale, and display static images via GDI.
//!
//! Supports JPEG, PNG, GIF (first frame), BMP, and WebP via the
//! `image` crate. HEIF/HEIC support is planned via `libheif-rs`.

// ── scaling math ───────────────────────────────────────────────────

#[allow(dead_code)] // Reason: used by ImageRenderer added in subsequent step.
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

#[allow(dead_code)] // Reason: used by ImageRenderer added in subsequent step.
/// Computes the destination rectangle to fit `(src_w, src_h)` into
/// `(dst_w, dst_h)` while preserving aspect ratio and centering.
///
/// Returns `None` if any dimension is zero.
pub(crate) fn fit_to_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Option<ScaledRect> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }

    // Cross-multiply to compare aspect ratios without floating point:
    // src_w/src_h vs dst_w/dst_h  ⟹  src_w * dst_h vs src_h * dst_w
    let src_cross = u64::from(src_w) * u64::from(dst_h);
    let dst_cross = u64::from(src_h) * u64::from(dst_w);

    #[allow(clippy::cast_possible_truncation)] // Result is ≤ dst dimension, which is u32.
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
