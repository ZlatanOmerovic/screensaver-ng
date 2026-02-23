use std::path::PathBuf;

/// Unified error type for `VidSaver` operations.
///
/// Wraps Win32 HRESULT codes, `LibVLC` errors, config issues, and I/O
/// failures into a single enum for ergonomic `?` propagation.
///
/// # Examples
///
/// ```
/// use vidsaver_core::AppError;
///
/// let err = AppError::Config("missing field 'media_path'".into());
/// assert!(err.to_string().contains("missing field"));
/// ```
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// Win32 API error with HRESULT code.
    #[error("Win32 error: {context} (HRESULT: 0x{hresult:08X})")]
    Win32 {
        /// Description of the operation that failed.
        context: String,
        /// The HRESULT error code.
        hresult: u32,
    },

    /// `LibVLC` playback error.
    #[error("LibVLC error: {0}")]
    Vlc(String),

    /// Configuration loading or parsing error.
    #[error("config error: {0}")]
    Config(String),

    /// Media file not found at expected path.
    #[error("media not found: {}", path.display())]
    MediaNotFound {
        /// The path that was searched.
        path: PathBuf,
    },

    /// Download operation failure.
    #[error("download failed: {0}")]
    Download(String),

    /// Standard I/O error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl AppError {
    /// Creates a [`Win32`](Self::Win32) error by capturing the current
    /// thread's last Win32 error code via `GetLastError`.
    ///
    /// Call this immediately after a failed Win32 API call, before any
    /// other Win32 call overwrites the thread-local error.
    ///
    /// # Examples
    ///
    /// ```
    /// use vidsaver_core::AppError;
    ///
    /// let err = AppError::win32("CreateWindowExW");
    /// // The HRESULT comes from the current thread's GetLastError().
    /// assert!(err.to_string().contains("CreateWindowExW"));
    /// ```
    #[allow(unsafe_code)]
    pub fn win32(context: impl Into<String>) -> Self {
        // SAFETY: `GetLastError` reads thread-local state. No
        // preconditions or memory hazards.
        let code = unsafe { windows::Win32::Foundation::GetLastError() };
        Self::Win32 {
            context: context.into(),
            hresult: code.0,
        }
    }

    /// Creates a [`Win32`](Self::Win32) error from an explicit HRESULT.
    pub fn win32_hresult(context: impl Into<String>, hresult: u32) -> Self {
        Self::Win32 {
            context: context.into(),
            hresult,
        }
    }
}

impl From<windows::core::Error> for AppError {
    fn from(err: windows::core::Error) -> Self {
        Self::Win32 {
            context: err.message(),
            hresult: err.code().0.cast_unsigned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_win32_display_contains_context_and_hex() {
        let err = AppError::Win32 {
            context: "CreateWindowExW".into(),
            hresult: 0x8007_0005,
        };
        let msg = err.to_string();
        assert!(msg.contains("CreateWindowExW"), "missing context: {msg}");
        assert!(msg.contains("80070005"), "missing hex HRESULT: {msg}");
    }

    #[test]
    fn test_vlc_display() {
        let err = AppError::Vlc("codec not found".into());
        assert_eq!(err.to_string(), "LibVLC error: codec not found");
    }

    #[test]
    fn test_config_display() {
        let err = AppError::Config("missing field 'media_path'".into());
        assert_eq!(err.to_string(), "config error: missing field 'media_path'");
    }

    #[test]
    fn test_media_not_found_display() {
        let err = AppError::MediaNotFound {
            path: PathBuf::from("C:\\videos\\missing.mp4"),
        };
        let msg = err.to_string();
        assert!(msg.contains("missing.mp4"), "missing filename: {msg}");
    }

    #[test]
    fn test_download_display() {
        let err = AppError::Download("connection reset".into());
        assert_eq!(err.to_string(), "download failed: connection reset");
    }

    #[test]
    fn test_io_error_transparent() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        let err: AppError = io_err.into();
        assert!(err.to_string().contains("gone"), "missing io msg: {err}");
    }

    #[test]
    fn test_win32_helper_captures_error() {
        let err = AppError::win32("test call");
        let msg = err.to_string();
        assert!(msg.contains("test call"), "missing context: {msg}");
        // The HRESULT comes from GetLastError — value depends on prior
        // Win32 calls, so just verify the hex format is present.
        assert!(msg.contains("HRESULT: 0x"), "missing HRESULT format: {msg}");
    }

    #[test]
    fn test_win32_hresult_explicit() {
        let err = AppError::win32_hresult("RegOpenKeyExW", 0x8007_0002);
        let msg = err.to_string();
        assert!(msg.contains("RegOpenKeyExW"));
        assert!(msg.contains("80070002"));
    }

    #[test]
    fn test_from_windows_error() {
        let win_err = windows::core::Error::from_hresult(windows::core::HRESULT(
            0x8000_0001u32.cast_signed(),
        ));
        let err: AppError = win_err.into();
        match &err {
            AppError::Win32 { hresult, .. } => {
                assert_eq!(*hresult, 0x8000_0001);
            }
            other => panic!("expected Win32 variant, got: {other:?}"),
        }
    }

    // --- Error chain informativeness ---

    #[test]
    fn test_error_messages_are_informative_and_distinct() {
        let errors: Vec<AppError> = vec![
            AppError::Win32 {
                context: "CreateWindowExW".into(),
                hresult: 0x8007_0005,
            },
            AppError::Vlc("failed to initialize libvlc".into()),
            AppError::Config("missing field 'media_source'".into()),
            AppError::MediaNotFound {
                path: PathBuf::from(r"C:\videos\missing.mp4"),
            },
            AppError::Download("connection reset by peer".into()),
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied").into(),
        ];

        // Every error should produce a non-empty, unique message.
        let messages: Vec<String> = errors.iter().map(ToString::to_string).collect();
        for msg in &messages {
            assert!(!msg.is_empty(), "error message should not be empty");
            assert!(msg.len() > 5, "error message too terse: {msg}");
        }

        // All messages should be distinct.
        let mut unique = messages.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            messages.len(),
            "error messages should be distinct",
        );
    }

    #[test]
    fn test_win32_error_includes_operation_context() {
        let err = AppError::win32_hresult("RegisterClassExW", 0x8007_0057);
        let msg = err.to_string();
        assert!(
            msg.contains("RegisterClassExW"),
            "should name the failed operation: {msg}",
        );
        assert!(msg.contains("HRESULT"), "should mention HRESULT: {msg}",);
        assert!(msg.contains("80070057"), "should show hex code: {msg}",);
    }

    #[test]
    fn test_media_not_found_shows_full_path() {
        let path = PathBuf::from(r"C:\Users\test\Videos\holiday\clip.mp4");
        let err = AppError::MediaNotFound { path };
        let msg = err.to_string();
        assert!(msg.contains("clip.mp4"), "should contain filename: {msg}");
        assert!(
            msg.contains("Videos"),
            "should contain path components: {msg}",
        );
    }

    #[test]
    fn test_io_error_preserves_original_message() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "config.json not found");
        let app_err: AppError = io_err.into();
        let msg = app_err.to_string();
        assert!(
            msg.contains("config.json not found"),
            "should preserve original message: {msg}",
        );
    }

    #[test]
    fn test_download_error_includes_reason() {
        let err = AppError::Download("HTTP 503: service unavailable".into());
        let msg = err.to_string();
        assert!(msg.contains("503"), "should include status code: {msg}",);
        assert!(
            msg.contains("download"),
            "should mention download context: {msg}",
        );
    }
}
