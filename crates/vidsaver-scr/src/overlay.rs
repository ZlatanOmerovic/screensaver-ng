//! Debug overlay rendered in the bottom-left corner of the screensaver.
//!
//! When [`Config::debug_overlay`](vidsaver_core::config::Config::debug_overlay) is `true`, displays diagnostic
//! information (media path, format, dimensions, config source) over
//! a dark background rectangle with white monospace text.

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_QUALITY, DT_CALCRECT, DT_LEFT,
    DT_NOPREFIX, DeleteObject, DrawTextW, FF_MODERN, FIXED_PITCH, FillRect, HDC, HFONT,
    OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};

use vidsaver_core::media::OverlayInfo;

/// Overlay font height in logical pixels.
const FONT_HEIGHT: i32 = 16;

/// Padding around overlay text in pixels.
const PADDING: i32 = 8;

/// Background color: dark gray (RGB 32, 32, 32).
const BG_COLOR: COLORREF = COLORREF(0x0020_2020);

/// Text color: white.
const TEXT_COLOR: COLORREF = COLORREF(0x00FF_FFFF);

// ── overlay state ──────────────────────────────────────────────────

/// Cached GDI resources and formatted text for the debug overlay.
///
/// Created once during window initialization when the overlay is
/// enabled. The font handle is released on drop.
pub(crate) struct OverlayState {
    /// Monospace font for overlay text.
    font: HFONT,
    /// Pre-formatted overlay text (multi-line).
    text: String,
}

#[allow(unsafe_code)]
impl Drop for OverlayState {
    fn drop(&mut self) {
        // SAFETY: `self.font` was created by `CreateFontW` in `create_overlay`.
        unsafe {
            let _ = DeleteObject(self.font);
        }
    }
}

// ── public API ─────────────────────────────────────────────────────

/// Creates the overlay state with a monospace font and formatted text.
///
/// # Errors
///
/// Returns an error if font creation fails.
#[allow(unsafe_code)]
pub(crate) fn create_overlay(info: &OverlayInfo) -> anyhow::Result<OverlayState> {
    let font_name: Vec<u16> = "Consolas\0".encode_utf16().collect();

    // SAFETY: `CreateFontW` with valid parameters creates a logical font.
    let font = unsafe {
        CreateFontW(
            FONT_HEIGHT,
            0,   // width (0 = auto)
            0,   // escapement
            0,   // orientation
            400, // weight (FW_NORMAL)
            0,   // italic
            0,   // underline
            0,   // strikeout
            0,   // charset (DEFAULT_CHARSET)
            OUT_DEFAULT_PRECIS.0.into(),
            CLIP_DEFAULT_PRECIS.0.into(),
            DEFAULT_QUALITY.0.into(),
            u32::from(FIXED_PITCH.0 | FF_MODERN.0),
            windows::core::PCWSTR(font_name.as_ptr()),
        )
    };

    anyhow::ensure!(!font.is_invalid(), "CreateFontW failed");

    let text = info.to_string();

    Ok(OverlayState { font, text })
}

/// Updates the overlay text without recreating the font.
#[allow(dead_code)] // Reason: called when playback state changes (video renderer).
pub(crate) fn update_overlay_text(state: &mut OverlayState, info: &OverlayInfo) {
    state.text = info.to_string();
}

/// Renders the debug overlay onto the given device context.
///
/// Draws in the bottom-left corner: a dark background rectangle
/// with white monospace text showing diagnostic information.
#[allow(unsafe_code)]
pub(crate) fn render_overlay(hdc: HDC, state: &OverlayState, window_height: i32) {
    if state.text.is_empty() {
        return;
    }

    let mut wide: Vec<u16> = state.text.encode_utf16().collect();

    // SAFETY: selecting the cached font into the paint DC.
    let old_font = unsafe { SelectObject(hdc, state.font) };

    // Measure text extents with DT_CALCRECT (does not draw).
    let mut measure_rect = RECT::default();
    // SAFETY: `DrawTextW` with DT_CALCRECT only measures, does not draw.
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            &raw mut measure_rect,
            DT_LEFT | DT_NOPREFIX | DT_CALCRECT,
        );
    }

    let text_w = measure_rect.right - measure_rect.left;
    let text_h = measure_rect.bottom - measure_rect.top;

    // Position: bottom-left with padding.
    let bg_rect = RECT {
        left: 0,
        top: window_height - text_h - PADDING * 2,
        right: text_w + PADDING * 2,
        bottom: window_height,
    };

    // Draw dark background.
    // SAFETY: `CreateSolidBrush` with a valid COLORREF.
    let brush = unsafe { CreateSolidBrush(BG_COLOR) };
    // SAFETY: filling a valid rectangle with a valid brush.
    unsafe {
        FillRect(hdc, &raw const bg_rect, brush);
    }
    // SAFETY: releasing the temporary brush.
    unsafe {
        let _ = DeleteObject(brush);
    }

    // Configure text rendering.
    // SAFETY: setting text color and background mode on a valid HDC.
    unsafe {
        SetTextColor(hdc, TEXT_COLOR);
        SetBkMode(hdc, TRANSPARENT);
    }

    // Draw text inside the padded area.
    let mut text_rect = RECT {
        left: bg_rect.left + PADDING,
        top: bg_rect.top + PADDING,
        right: bg_rect.right - PADDING,
        bottom: bg_rect.bottom - PADDING,
    };

    // SAFETY: drawing text into the measured rectangle.
    unsafe {
        DrawTextW(hdc, &mut wide, &raw mut text_rect, DT_LEFT | DT_NOPREFIX);
    }

    // Restore previous font.
    // SAFETY: restoring the font that was selected before.
    unsafe {
        SelectObject(hdc, old_font);
    }
}

// ── tests ──────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use vidsaver_core::media::ConfigSource;

    fn sample_overlay_info() -> OverlayInfo {
        OverlayInfo {
            media_path: PathBuf::from("C:\\media\\wallpaper.png"),
            resolution: (3840, 2160),
            fps: 0.0,
            playback_state: "static".into(),
            loop_count: None,
            mute: None,
            config_source: ConfigSource::Json,
            monitor_info: r"\\.\DISPLAY1".into(),
        }
    }

    #[test]
    fn test_create_overlay_produces_valid_state() {
        let info = sample_overlay_info();
        let state = create_overlay(&info).expect("create_overlay failed");
        assert!(!state.text.is_empty());
        assert!(state.text.contains("wallpaper.png"));
        assert!(state.text.contains("3840x2160"));
        assert!(state.text.contains("JSON"));
    }

    #[test]
    fn test_update_overlay_text_changes_content() {
        let info = sample_overlay_info();
        let mut state = create_overlay(&info).expect("create_overlay failed");
        assert!(state.text.contains("wallpaper.png"));

        let mut updated_info = sample_overlay_info();
        updated_info.media_path = PathBuf::from("new_image.jpg");
        update_overlay_text(&mut state, &updated_info);
        assert!(state.text.contains("new_image.jpg"));
        assert!(!state.text.contains("wallpaper.png"));
    }
}
