//! `VidSaver` installer: install/uninstall the screensaver and download
//! service with elevation support.

mod scheduler;
mod symlink;
mod vlc;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use tracing::{error, info, warn};
use windows::Win32::Foundation::BOOL;
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

/// `VidSaver` screensaver installer.
///
/// Manages installation (System32 symlink + Task Scheduler) and
/// uninstallation of the `VidSaver` screensaver system.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Available subcommands.
#[derive(Subcommand)]
enum Command {
    /// Install the screensaver and download service.
    Install {
        /// Path to the `.scr` file to install.
        #[arg(long)]
        scr_path: PathBuf,
    },
    /// Uninstall the screensaver and download service.
    Uninstall {
        /// Also remove `%APPDATA%/vidsaver/` (config, cache, logs, db).
        #[arg(long, default_value_t = false)]
        clean: bool,
    },
    /// Show installation status (no elevation required).
    Status,
}

fn main() {
    let cli = Cli::parse();
    init_console_tracing();

    let result = match cli.command {
        Command::Install { scr_path } => run_install(&scr_path),
        Command::Uninstall { clean } => run_uninstall(clean),
        Command::Status => {
            run_status();
            Ok(())
        }
    };

    if let Err(e) = result {
        error!("{e:#}");
        std::process::exit(1);
    }
}

/// Initializes console-only tracing at INFO level.
fn init_console_tracing() {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

/// Returns `true` if the current process has admin privileges.
fn is_admin() -> bool {
    // SAFETY: `IsUserAnAdmin` reads the current process token. No
    // preconditions or side effects.
    #[allow(unsafe_code)]
    let result: BOOL = unsafe { IsUserAnAdmin() };
    result.as_bool()
}

/// Re-launches the current executable with UAC elevation ("runas").
///
/// On success, this function calls `process::exit(0)` because the
/// elevated child process takes over. On failure, returns an error.
fn relaunch_elevated() -> Result<()> {
    let exe = std::env::current_exe().context("cannot determine current exe")?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args_joined = args.join(" ");

    let exe_wide: Vec<u16> = exe
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let args_wide: Vec<u16> = args_joined
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: `ShellExecuteW` launches a process. We pass "runas" to
    // trigger UAC. The return value HINSTANCE > 32 means success.
    #[allow(unsafe_code)]
    let result = unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("runas"),
            PCWSTR(exe_wide.as_ptr()),
            PCWSTR(args_wide.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    // HINSTANCE is a handle; values > 32 indicate success.
    if result.0 as usize > 32 {
        std::process::exit(0);
    }

    bail!(
        "UAC elevation failed (ShellExecuteW returned {})",
        result.0 as usize,
    );
}

/// Installs the screensaver: creates System32 symlink and optionally
/// registers the download service in Task Scheduler.
fn run_install(scr_path: &Path) -> Result<()> {
    if !scr_path.exists() {
        bail!("scr file not found: {}", scr_path.display());
    }

    if !is_admin() {
        info!("not running as admin — requesting elevation");
        return relaunch_elevated();
    }

    info!("creating System32 symlink");
    symlink::create_scr_symlink(scr_path).context("failed to create System32 symlink")?;
    info!("symlink created successfully");

    // Attempt to register the download service task.
    let downloader_path = scr_path
        .parent()
        .context("scr_path has no parent directory")?
        .join("vidsaver-downloader.exe");

    if downloader_path.exists() {
        let poll_interval = load_poll_interval();
        info!(
            "registering Task Scheduler entry (interval: {}s)",
            poll_interval,
        );
        scheduler::create_task(&downloader_path, poll_interval)
            .context("failed to create scheduled task")?;
        info!("scheduled task created successfully");
    } else {
        warn!(
            "downloader not found at {} — skipping Task Scheduler registration",
            downloader_path.display(),
        );
    }

    // Check for VLC and download if needed.
    ensure_vlc_available()?;

    info!("installation complete");
    Ok(())
}

/// Ensures VLC is available, downloading portable VLC if needed.
///
/// Checks the current config's `vlc_path` and standard install dirs.
/// If VLC isn't found, downloads and extracts to `%APPDATA%/vidsaver/vlc/`
/// and updates the config.
fn ensure_vlc_available() -> Result<()> {
    let (config, _source) = vidsaver_core::config::Config::load().unwrap_or_else(|_| {
        (
            vidsaver_core::config::Config::default(),
            vidsaver_core::media::ConfigSource::Default,
        )
    });

    if vlc::detect_vlc(config.vlc_path.as_deref()) {
        info!("VLC detected — skipping download");
        return Ok(());
    }

    info!("VLC not detected — downloading portable VLC");

    let paths = vidsaver_common::AppPaths::new().context("failed to resolve app paths")?;
    let vlc_dir = paths.vlc_dir().context("failed to create VLC directory")?;

    vlc::download_and_extract_vlc(&vlc_dir).context("failed to download VLC")?;

    if !vlc::vlc_dir_has_required_files(&vlc_dir) {
        warn!("VLC extraction succeeded but required files are missing");
        return Ok(());
    }

    // Update config with the new vlc_path.
    let mut updated_config = config;
    updated_config.vlc_path = Some(
        vlc_dir
            .to_str()
            .context("VLC path is not valid UTF-8")?
            .to_owned(),
    );

    if let Err(e) = updated_config.save_json() {
        warn!("failed to save vlc_path to config: {e}");
    } else {
        info!(path = %vlc_dir.display(), "saved vlc_path to config");
    }

    Ok(())
}

/// Loads `poll_interval_secs` from config, falling back to the default.
fn load_poll_interval() -> u64 {
    match vidsaver_core::config::Config::load() {
        Ok((cfg, _source)) => cfg.poll_interval_secs,
        Err(e) => {
            warn!("failed to load config, using default poll interval: {e}");
            vidsaver_core::config::Config::default().poll_interval_secs
        }
    }
}

/// Uninstalls the screensaver: removes System32 symlink, deletes the
/// scheduled task, and optionally cleans up registry and app data.
fn run_uninstall(clean: bool) -> Result<()> {
    if !is_admin() {
        info!("not running as admin — requesting elevation");
        return relaunch_elevated();
    }

    info!("removing System32 symlink");
    symlink::remove_scr_symlink().context("failed to remove System32 symlink")?;

    info!("removing scheduled task");
    scheduler::delete_task().context("failed to delete scheduled task")?;

    info!("removing registry key");
    vidsaver_core::registry::delete_key(vidsaver_core::registry::DEFAULT_KEY_PATH);

    if clean {
        info!("cleaning up app data directory");
        if let Ok(paths) = vidsaver_common::AppPaths::new() {
            let root = paths.root_dir();
            if root.exists() {
                std::fs::remove_dir_all(root)
                    .with_context(|| format!("failed to remove {}", root.display()))?;
                info!("removed {}", root.display());
            }
        }
    }

    info!("uninstallation complete");
    Ok(())
}

/// Reports installation status without requiring elevation.
#[allow(clippy::print_stdout)]
fn run_status() {
    let symlink_installed = symlink::is_symlink_installed();
    let task_installed = scheduler::is_task_installed();

    let (config, source) = vidsaver_core::config::Config::load().unwrap_or_else(|_| {
        (
            vidsaver_core::config::Config::default(),
            vidsaver_core::media::ConfigSource::Default,
        )
    });

    println!("VidSaver installation status:");
    println!(
        "  Screensaver symlink: {}",
        if symlink_installed {
            "installed"
        } else {
            "not installed"
        }
    );

    if symlink_installed && let Ok(Some(target)) = symlink::symlink_target() {
        println!("  Symlink target:      {}", target.display());
    }

    println!(
        "  Scheduled task:      {}",
        if task_installed {
            "registered"
        } else {
            "not registered"
        }
    );
    println!("  Config source:       {source}");
    println!("  Poll interval:       {}s", config.poll_interval_secs);
    println!(
        "  Admin privileges:    {}",
        if is_admin() { "yes" } else { "no" }
    );

    let vlc_detected = vlc::detect_vlc(config.vlc_path.as_deref());
    println!(
        "  VLC detected:        {}",
        if vlc_detected { "yes" } else { "no" }
    );
    if let Some(ref path) = config.vlc_path {
        println!("  VLC path (config):   {path}");
    }

    if let Ok(paths) = vidsaver_common::AppPaths::new() {
        let root = paths.root_dir();
        println!("  App data directory:  {}", root.display());
        println!("  App data exists:     {}", root.exists());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_parse_install() {
        let cli = Cli::parse_from(["installer", "install", "--scr-path", r"C:\test.scr"]);
        match cli.command {
            Command::Install { scr_path } => {
                assert_eq!(scr_path, PathBuf::from(r"C:\test.scr"));
            }
            _ => panic!("expected Install command"),
        }
    }

    #[test]
    fn test_cli_parse_uninstall() {
        let cli = Cli::parse_from(["installer", "uninstall"]);
        match cli.command {
            Command::Uninstall { clean } => assert!(!clean),
            _ => panic!("expected Uninstall command"),
        }
    }

    #[test]
    fn test_cli_parse_uninstall_clean() {
        let cli = Cli::parse_from(["installer", "uninstall", "--clean"]);
        match cli.command {
            Command::Uninstall { clean } => assert!(clean),
            _ => panic!("expected Uninstall command with --clean"),
        }
    }

    #[test]
    fn test_cli_parse_status() {
        let cli = Cli::parse_from(["installer", "status"]);
        assert!(matches!(cli.command, Command::Status));
    }

    #[test]
    fn test_is_admin_returns_bool() {
        // Smoke test — just verifies it doesn't panic.
        let _result = is_admin();
    }
}
