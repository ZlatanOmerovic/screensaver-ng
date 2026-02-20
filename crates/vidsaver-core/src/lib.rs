//! `VidSaver` core library: config, types, logging, and errors.

mod error;
pub mod media;

pub use error::AppError;

/// Convenience result type for `VidSaver` operations.
pub type Result<T> = std::result::Result<T, AppError>;
