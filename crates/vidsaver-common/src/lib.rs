//! `VidSaver` common library: paths, formats, and IPC.

pub mod formats;
pub mod ipc;
pub mod paths;

pub use formats::MediaFormat;
pub use ipc::IpcSignal;
pub use paths::AppPaths;
