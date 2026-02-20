//! `VidSaver` core library: config, types, logging, and errors.

pub mod config;
mod error;
pub mod logging;
pub mod media;
pub mod registry;

pub use error::AppError;

/// Convenience result type for `VidSaver` operations.
pub type Result<T> = std::result::Result<T, AppError>;
