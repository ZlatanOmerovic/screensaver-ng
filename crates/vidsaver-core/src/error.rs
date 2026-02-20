/// Unified error type for `VidSaver` operations.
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
    #[error("media not found: {path}")]
    MediaNotFound {
        /// The path that was searched.
        path: String,
    },

    /// Download operation failure.
    #[error("download failed: {0}")]
    Download(String),

    /// Standard I/O error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
