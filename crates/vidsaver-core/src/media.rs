use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Source media for the screensaver to display.
///
/// # Examples
///
/// ```
/// use std::path::PathBuf;
/// use vidsaver_core::media::{LoopMode, MediaSource};
///
/// let video = MediaSource::Video {
///     path: PathBuf::from("C:\\media\\demo.mp4"),
///     loop_mode: LoopMode::Infinite,
///     mute: true,
/// };
/// assert!(video.is_video());
/// assert!(!video.is_image());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MediaSource {
    /// Video file played via `LibVLC`.
    Video {
        /// Path to the video file.
        path: PathBuf,
        /// How the video should loop.
        loop_mode: LoopMode,
        /// Whether audio is muted.
        mute: bool,
    },
    /// Static image rendered via GDI.
    Image {
        /// Path to the image file.
        path: PathBuf,
    },
}

impl MediaSource {
    /// Returns `true` if this is a video source.
    pub fn is_video(&self) -> bool {
        matches!(self, Self::Video { .. })
    }

    /// Returns `true` if this is an image source.
    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image { .. })
    }

    /// Returns the media file path regardless of variant.
    pub fn path(&self) -> &PathBuf {
        match self {
            Self::Video { path, .. } | Self::Image { path } => path,
        }
    }
}

/// Video loop behavior.
///
/// `Count(0)` is normalized to behave identically to [`Once`](Self::Once)
/// via [`effective_count`](Self::effective_count).
///
/// # Examples
///
/// ```
/// use vidsaver_core::media::LoopMode;
///
/// assert_eq!(LoopMode::Count(0).effective_count(), Some(1));
/// assert_eq!(LoopMode::Once.effective_count(), Some(1));
/// assert_eq!(LoopMode::Count(3).effective_count(), Some(3));
/// assert_eq!(LoopMode::Infinite.effective_count(), None);
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    /// Loop forever.
    #[default]
    Infinite,
    /// Play exactly once, then stop.
    Once,
    /// Play a fixed number of times. `Count(0)` behaves like [`Once`](Self::Once).
    Count(u32),
}

impl LoopMode {
    /// Returns the effective number of plays, or `None` for infinite.
    ///
    /// `Count(0)` is normalized to `Some(1)` (same as `Once`).
    pub fn effective_count(self) -> Option<u32> {
        match self {
            Self::Infinite => None,
            Self::Once | Self::Count(0) => Some(1),
            Self::Count(n) => Some(n),
        }
    }

    /// Returns `true` if playback repeats indefinitely.
    pub fn is_infinite(self) -> bool {
        self == Self::Infinite
    }
}

/// Where the active configuration was loaded from.
///
/// Displayed in the debug overlay and dev sidebar so the user can see
/// which backend is in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    /// Loaded from `%APPDATA%/vidsaver/config/config.json`.
    Json,
    /// Loaded from `HKCU\Software\VidSaver`.
    Registry,
    /// Using hardcoded defaults (neither JSON nor registry found).
    Default,
}

impl std::fmt::Display for ConfigSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json => f.write_str("JSON"),
            Self::Registry => f.write_str("Registry"),
            Self::Default => f.write_str("Default"),
        }
    }
}

/// Debug overlay information rendered on the screensaver window.
///
/// Collected at runtime and displayed in the bottom-left corner when
/// the overlay is enabled in config.
#[derive(Debug, Clone)]
pub struct OverlayInfo {
    /// Path to the currently playing/displayed media file.
    pub media_path: PathBuf,
    /// Media resolution as `(width, height)`.
    pub resolution: (u32, u32),
    /// Current frames per second.
    pub fps: f64,
    /// Human-readable playback state (e.g. "playing", "paused", "static").
    pub playback_state: String,
    /// Current loop iteration (1-based), `None` for images.
    pub loop_count: Option<u32>,
    /// Whether audio is muted, `None` for images.
    pub mute: Option<bool>,
    /// Which config backend is active.
    pub config_source: ConfigSource,
    /// Monitor identifier (e.g. `\\.\DISPLAY1`).
    pub monitor_info: String,
}

impl std::fmt::Display for OverlayInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Media: {}", self.media_path.display())?;
        writeln!(f, "Resolution: {}x{}", self.resolution.0, self.resolution.1,)?;
        writeln!(f, "FPS: {:.1}", self.fps)?;
        writeln!(f, "State: {}", self.playback_state)?;
        if let Some(count) = self.loop_count {
            writeln!(f, "Loop: #{count}")?;
        }
        if let Some(muted) = self.mute {
            writeln!(f, "Audio: {}", if muted { "muted" } else { "unmuted" },)?;
        }
        writeln!(f, "Config: {}", self.config_source)?;
        write!(f, "Monitor: {}", self.monitor_info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- MediaSource ---

    #[test]
    fn test_media_source_video_is_video() {
        let src = MediaSource::Video {
            path: PathBuf::from("test.mp4"),
            loop_mode: LoopMode::Infinite,
            mute: false,
        };
        assert!(src.is_video());
        assert!(!src.is_image());
    }

    #[test]
    fn test_media_source_image_is_image() {
        let src = MediaSource::Image {
            path: PathBuf::from("test.png"),
        };
        assert!(src.is_image());
        assert!(!src.is_video());
    }

    #[test]
    fn test_media_source_path_accessor() {
        let video = MediaSource::Video {
            path: PathBuf::from("video.mkv"),
            loop_mode: LoopMode::Once,
            mute: true,
        };
        assert_eq!(video.path(), &PathBuf::from("video.mkv"));

        let image = MediaSource::Image {
            path: PathBuf::from("image.jpg"),
        };
        assert_eq!(image.path(), &PathBuf::from("image.jpg"));
    }

    #[test]
    fn test_media_source_video_serde_roundtrip() {
        let src = MediaSource::Video {
            path: PathBuf::from("C:\\media\\demo.mp4"),
            loop_mode: LoopMode::Count(3),
            mute: true,
        };
        let json = serde_json::to_string(&src).expect("serialize");
        let deser: MediaSource = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(src, deser);
    }

    #[test]
    fn test_media_source_image_serde_roundtrip() {
        let src = MediaSource::Image {
            path: PathBuf::from("wallpaper.png"),
        };
        let json = serde_json::to_string(&src).expect("serialize");
        let deser: MediaSource = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(src, deser);
    }

    #[test]
    fn test_media_source_serde_tagged_format() {
        let src = MediaSource::Video {
            path: PathBuf::from("test.mp4"),
            loop_mode: LoopMode::Infinite,
            mute: false,
        };
        let json = serde_json::to_string(&src).expect("serialize");
        // Internally tagged: the JSON should contain "type":"video"
        assert!(
            json.contains(r#""type":"video""#),
            "unexpected JSON: {json}"
        );
    }

    // --- LoopMode ---

    #[test]
    fn test_loop_mode_effective_count_infinite() {
        assert_eq!(LoopMode::Infinite.effective_count(), None);
    }

    #[test]
    fn test_loop_mode_effective_count_once() {
        assert_eq!(LoopMode::Once.effective_count(), Some(1));
    }

    #[test]
    fn test_loop_mode_effective_count_zero_is_once() {
        assert_eq!(LoopMode::Count(0).effective_count(), Some(1));
    }

    #[test]
    fn test_loop_mode_effective_count_positive() {
        assert_eq!(LoopMode::Count(5).effective_count(), Some(5));
    }

    #[test]
    fn test_loop_mode_effective_count_one() {
        assert_eq!(LoopMode::Count(1).effective_count(), Some(1));
    }

    #[test]
    fn test_loop_mode_is_infinite() {
        assert!(LoopMode::Infinite.is_infinite());
        assert!(!LoopMode::Once.is_infinite());
        assert!(!LoopMode::Count(3).is_infinite());
    }

    #[test]
    fn test_loop_mode_default_is_infinite() {
        assert_eq!(LoopMode::default(), LoopMode::Infinite);
    }

    #[test]
    fn test_loop_mode_serde_roundtrip() {
        let modes = [
            LoopMode::Infinite,
            LoopMode::Once,
            LoopMode::Count(0),
            LoopMode::Count(1),
            LoopMode::Count(42),
        ];
        for mode in &modes {
            let json = serde_json::to_string(mode).expect("serialize");
            let deser: LoopMode = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(*mode, deser, "roundtrip failed for {mode:?}");
        }
    }

    // --- ConfigSource ---

    #[test]
    fn test_config_source_display() {
        assert_eq!(ConfigSource::Json.to_string(), "JSON");
        assert_eq!(ConfigSource::Registry.to_string(), "Registry");
        assert_eq!(ConfigSource::Default.to_string(), "Default");
    }

    #[test]
    fn test_config_source_serde_roundtrip() {
        for src in [
            ConfigSource::Json,
            ConfigSource::Registry,
            ConfigSource::Default,
        ] {
            let json = serde_json::to_string(&src).expect("serialize");
            let deser: ConfigSource = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(src, deser);
        }
    }

    // --- OverlayInfo ---

    #[test]
    fn test_overlay_info_display_video() {
        let info = OverlayInfo {
            media_path: PathBuf::from("C:\\media\\clip.mp4"),
            resolution: (1920, 1080),
            fps: 59.94,
            playback_state: "playing".into(),
            loop_count: Some(2),
            mute: Some(true),
            config_source: ConfigSource::Json,
            monitor_info: r"\\.\DISPLAY1".into(),
        };
        let text = info.to_string();
        assert!(text.contains("clip.mp4"), "missing media path");
        assert!(text.contains("1920x1080"), "missing resolution");
        assert!(text.contains("59.9"), "missing fps");
        assert!(text.contains("playing"), "missing state");
        assert!(text.contains("#2"), "missing loop count");
        assert!(text.contains("muted"), "missing mute");
        assert!(text.contains("JSON"), "missing config source");
        assert!(text.contains("DISPLAY1"), "missing monitor");
    }

    #[test]
    fn test_overlay_info_display_image() {
        let info = OverlayInfo {
            media_path: PathBuf::from("wallpaper.png"),
            resolution: (3840, 2160),
            fps: 0.0,
            playback_state: "static".into(),
            loop_count: None,
            mute: None,
            config_source: ConfigSource::Default,
            monitor_info: r"\\.\DISPLAY2".into(),
        };
        let text = info.to_string();
        assert!(!text.contains("Loop:"), "image should not show loop");
        assert!(!text.contains("Audio:"), "image should not show audio");
        assert!(text.contains("static"), "missing state");
    }
}
