//! `VidSaver` common library: paths, formats, and IPC.

pub mod formats;
pub mod ipc;
pub mod paths;

/// Media format detection (extension + magic bytes).
pub use formats::MediaFormat;
/// Cross-process signal types for IPC.
pub use ipc::IpcSignal;
/// Well-known filesystem paths for `VidSaver` data.
pub use paths::AppPaths;
