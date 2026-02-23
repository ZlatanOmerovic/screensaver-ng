//! `VidSaver` screensaver entry point.
//!
//! Handles Windows screensaver flags (`/s`, `/c`, `/p`) and the
//! windowed dev harness when launched as `.exe` without flags.

mod image;
mod multimonitor;
mod overlay;
mod player;
mod preview;
mod renderer;
mod screensaver;

use anyhow::Context;
use clap::Parser;
use tracing::info;

/// Parsed command-line arguments.
///
/// Windows screensaver flags (`/s`, `/c`, `/p`) are pre-processed
/// from slash-prefixed form before clap sees them.
#[derive(Parser, Debug)]
#[command(about = "VidSaver screensaver")]
struct Cli {
    /// Run fullscreen screensaver (/s).
    #[arg(short = 's')]
    screensaver: bool,

    /// Open config dialog, optional parent HWND (/c or /c:HWND).
    #[arg(short = 'c', num_args = 0..=1, default_missing_value = "0")]
    config_hwnd: Option<isize>,

    /// Preview in parent window (/p HWND).
    #[arg(short = 'p')]
    preview_hwnd: Option<isize>,

    /// Attach to parent console for log output.
    #[arg(long)]
    attach_console: bool,
}

/// Run mode derived from CLI flags and executable extension.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RunMode {
    /// `/s` — fullscreen screensaver.
    Screensaver,
    /// `/c` — launch config dialog (optional parent HWND).
    Configure { parent_hwnd: Option<isize> },
    /// `/p HWND` — preview in parent window.
    Preview { parent_hwnd: isize },
    /// No flags on `.exe` — windowed dev harness.
    DevMode,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse_from(preprocess_args());
    let mode = resolve_mode(&cli);

    let (config, config_source) = vidsaver_core::config::Config::load()?;

    vidsaver_core::logging::init_logging(&config.log_level, cli.attach_console)?;
    vidsaver_core::logging::log_system_info();

    info!(mode = ?mode, source = %config_source, "starting VidSaver");

    match mode {
        RunMode::Screensaver => run_screensaver(&config, config_source),
        RunMode::Configure { parent_hwnd } => run_configure(parent_hwnd),
        RunMode::Preview { parent_hwnd } => run_preview(parent_hwnd, &config, config_source),
        RunMode::DevMode => run_dev_mode(),
    }
}

// ── mode resolution ─────────────────────────────────────────────

/// Pre-processes raw CLI args to convert Windows `/flag` style to
/// clap-compatible `-flag` style.
fn preprocess_args() -> Vec<String> {
    std::env::args()
        .flat_map(|arg| {
            let lower = arg.to_lowercase();
            if lower == "/s" {
                return vec!["-s".to_owned()];
            }
            if lower == "/c" {
                return vec!["-c".to_owned()];
            }
            if let Some(hwnd) = lower.strip_prefix("/c:") {
                return vec!["-c".to_owned(), hwnd.to_owned()];
            }
            if lower == "/p" {
                return vec!["-p".to_owned()];
            }
            vec![arg]
        })
        .collect()
}

/// Derives the run mode from parsed CLI flags and executable name.
fn resolve_mode(cli: &Cli) -> RunMode {
    if cli.screensaver {
        return RunMode::Screensaver;
    }
    if let Some(hwnd) = cli.preview_hwnd {
        return RunMode::Preview { parent_hwnd: hwnd };
    }
    if let Some(hwnd) = cli.config_hwnd {
        return RunMode::Configure {
            parent_hwnd: if hwnd == 0 { None } else { Some(hwnd) },
        };
    }

    // No flags: .scr defaults to screensaver, .exe defaults to dev mode.
    if is_scr_extension() {
        RunMode::Screensaver
    } else {
        RunMode::DevMode
    }
}

/// Returns `true` if the current executable has a `.scr` extension.
fn is_scr_extension() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.extension().map(|e| e.eq_ignore_ascii_case("scr")))
        .unwrap_or(false)
}

// ── mode implementations ────────────────────────────────────────

/// Runs the fullscreen screensaver.
fn run_screensaver(
    config: &vidsaver_core::config::Config,
    config_source: vidsaver_core::media::ConfigSource,
) -> anyhow::Result<()> {
    let monitors = multimonitor::target_monitors(config.multi_monitor)?;
    screensaver::run(&monitors, config, config_source)
}

/// Launches `vidsaver-config.exe` and waits for it to exit.
fn run_configure(_parent_hwnd: Option<isize>) -> anyhow::Result<()> {
    let config_exe = std::env::current_exe()?
        .parent()
        .ok_or_else(|| anyhow::anyhow!("cannot determine executable directory"))?
        .join("vidsaver-config.exe");

    info!(path = %config_exe.display(), "launching config dialog");

    std::process::Command::new(&config_exe)
        .spawn()
        .with_context(|| format!("failed to launch {}", config_exe.display()))?
        .wait()
        .with_context(|| "failed to wait for config dialog")?;

    Ok(())
}

/// Renders a preview into the parent HWND.
fn run_preview(
    parent_hwnd: isize,
    config: &vidsaver_core::config::Config,
    config_source: vidsaver_core::media::ConfigSource,
) -> anyhow::Result<()> {
    preview::run(parent_hwnd, config, config_source)
}

/// Runs the windowed dev harness with egui sidebar.
#[allow(clippy::unnecessary_wraps)] // Reason: will launch eframe which can fail.
fn run_dev_mode() -> anyhow::Result<()> {
    info!("dev mode not yet implemented");
    // TODO(@human): implement windowed mode with egui sidebar
    // (config inspector, install buttons, quick actions, media info,
    // log viewer).
    Ok(())
}
