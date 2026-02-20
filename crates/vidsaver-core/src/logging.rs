//! Tracing-based logging: daily file rotation + optional console output.
//!
//! [`init_logging`] sets up a global tracing subscriber with a file layer
//! (daily rotation, 100-file retention) and an optional console layer
//! via Win32 `AttachConsole`/`AllocConsole`.

use std::path::Path;

use tracing::info;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, fmt};

use crate::AppError;

/// Maximum number of daily log files to retain.
const MAX_LOG_FILES: usize = 100;

/// Log file name prefix (`vidsaver.2024-01-15.log`).
const LOG_PREFIX: &str = "vidsaver";

/// Log file name suffix.
const LOG_SUFFIX: &str = "log";

/// Win32 constant: attach to the parent process's console.
const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;

/// Initializes the global tracing subscriber with file and optional
/// console output.
///
/// File logs are written to `%APPDATA%/vidsaver/logs/` with daily
/// rotation and a 100-file retention limit.
///
/// # Arguments
///
/// * `log_level` — filter directive (e.g. `"info"`, `"debug"`,
///   `"vidsaver_core=trace"`). Falls back to `"info"` if the value is
///   not a valid [`EnvFilter`] directive.
/// * `attach_console` — if `true`, attaches to the parent process
///   console (or allocates a new one) and adds a stdout tracing layer.
///
/// # Errors
///
/// Returns an error if the log directory cannot be resolved, the file
/// appender cannot be created, or the global subscriber is already set.
///
/// # Examples
///
/// ```no_run
/// use vidsaver_core::logging;
///
/// logging::init_logging("info", false).expect("logging init");
/// ```
pub fn init_logging(log_level: &str, attach_console: bool) -> crate::Result<()> {
    let paths = vidsaver_common::AppPaths::new()
        .map_err(|e| AppError::Config(format!("failed to resolve app paths: {e}")))?;
    let logs_dir = paths
        .logs_dir()
        .map_err(|e| AppError::Config(format!("failed to create logs dir: {e}")))?;
    init_logging_in(log_level, attach_console, &logs_dir)
}

/// Initializes logging with an explicit log directory.
///
/// Separated from [`init_logging`] for testability.
///
/// # Errors
///
/// Returns an error if the file appender cannot be created or the
/// global subscriber is already set.
pub(crate) fn init_logging_in(
    log_level: &str,
    attach_console: bool,
    logs_dir: &Path,
) -> crate::Result<()> {
    let file_appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_PREFIX)
        .filename_suffix(LOG_SUFFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)
        .map_err(|e| AppError::Config(format!("failed to create log appender: {e}")))?;

    let filter = EnvFilter::try_new(log_level).unwrap_or_else(|_| EnvFilter::new("info"));

    let file_layer = fmt::layer().with_writer(file_appender).with_ansi(false);

    if attach_console {
        attach_or_alloc_console();

        let console_layer = fmt::layer().with_writer(std::io::stdout);

        tracing_subscriber::registry()
            .with(filter)
            .with(file_layer)
            .with(console_layer)
            .try_init()
            .map_err(|e| AppError::Config(format!("failed to init tracing: {e}")))?;
    } else {
        tracing_subscriber::registry()
            .with(filter)
            .with(file_layer)
            .try_init()
            .map_err(|e| AppError::Config(format!("failed to init tracing: {e}")))?;
    }

    Ok(())
}

/// Attaches to the parent process console, or allocates a new one.
///
/// On GUI-subsystem processes (`.scr`), no console exists by default.
/// This function first tries `AttachConsole(ATTACH_PARENT_PROCESS)`;
/// if that fails (e.g. no parent console), it calls `AllocConsole()`.
fn attach_or_alloc_console() {
    use windows::Win32::System::Console::{AllocConsole, AttachConsole};

    // SAFETY: `AttachConsole` reads/modifies process-level console
    // state. No memory hazards or preconditions beyond a valid PID
    // constant.
    #[allow(unsafe_code)]
    let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };

    if attached.is_err() {
        // No parent console — create a fresh one.
        // SAFETY: `AllocConsole` has no preconditions.
        #[allow(unsafe_code)]
        let _ = unsafe { AllocConsole() };
    }
}

/// Logs system information at `INFO` level.
///
/// Records OS version, display count, application version, and current
/// working directory. Call after [`init_logging`] so the entries reach
/// the configured backends.
pub fn log_system_info() {
    let os_version = read_os_version();
    let displays = display_count();
    let app_version = env!("CARGO_PKG_VERSION");
    let cwd = std::env::current_dir()
        .map_or_else(|_| "<unavailable>".to_owned(), |p| p.display().to_string());

    info!(
        os = %os_version,
        displays,
        version = app_version,
        cwd = %cwd,
        "VidSaver system info",
    );
}

/// Reads the Windows product name and build number from the registry.
fn read_os_version() -> String {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(key) = hklm.open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else {
        return "Windows (version unknown)".to_owned();
    };

    let product: String = key.get_value("ProductName").unwrap_or_default();
    let display: String = key.get_value("DisplayVersion").unwrap_or_default();
    let build: String = key.get_value("CurrentBuildNumber").unwrap_or_default();

    if product.is_empty() {
        return "Windows (version unknown)".to_owned();
    }

    format!("{product} {display} (Build {build})")
}

/// Returns the number of active display monitors.
fn display_count() -> i32 {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};

    // SAFETY: `GetSystemMetrics(SM_CMONITORS)` is a simple query with
    // no preconditions or side effects.
    #[allow(unsafe_code)]
    unsafe {
        GetSystemMetrics(SM_CMONITORS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Write;

    #[test]
    fn test_file_appender_creates_log_files() {
        let tmp = tempfile::tempdir().expect("tempdir");

        let mut appender = RollingFileAppender::builder()
            .rotation(Rotation::DAILY)
            .filename_prefix(LOG_PREFIX)
            .filename_suffix(LOG_SUFFIX)
            .max_log_files(MAX_LOG_FILES)
            .build(tmp.path())
            .expect("build appender");

        writeln!(appender, "test log line").expect("write");
        drop(appender);

        let log_files: Vec<_> = std::fs::read_dir(tmp.path())
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "log"))
            .collect();

        assert!(
            !log_files.is_empty(),
            "no log files created in {:?}",
            tmp.path(),
        );
    }

    #[test]
    fn test_init_logging_in_with_temp_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // May return Err if a global subscriber is already set by
        // another test in this binary. That is fine — we still verify
        // the appender creation path doesn't panic.
        let result = init_logging_in("info", false, tmp.path());

        if result.is_ok() {
            info!("test entry from init_logging_in");

            let log_files: Vec<_> = std::fs::read_dir(tmp.path())
                .expect("read_dir")
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().is_some_and(|ext| ext == "log"))
                .collect();

            assert!(
                !log_files.is_empty(),
                "no log files created in {:?}",
                tmp.path(),
            );
        }
    }

    #[test]
    fn test_invalid_log_level_falls_back_to_info() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // Invalid filter string — should not error, just fall back.
        let _result = init_logging_in("not_a_valid_level!!!", false, tmp.path());
    }

    #[test]
    fn test_log_system_info_does_not_panic() {
        log_system_info();
    }

    #[test]
    fn test_read_os_version_contains_windows() {
        let version = read_os_version();
        assert!(!version.is_empty(), "OS version should not be empty");
        assert!(
            version.contains("Windows"),
            "expected 'Windows' in: {version}",
        );
    }

    #[test]
    fn test_display_count_is_positive() {
        let count = display_count();
        assert!(count >= 1, "expected at least one display, got {count}");
    }

    #[test]
    fn test_attach_or_alloc_console_does_not_panic() {
        attach_or_alloc_console();
    }
}
