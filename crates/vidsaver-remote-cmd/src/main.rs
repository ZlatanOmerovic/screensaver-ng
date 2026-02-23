//! `VidSaver` remote command executor.
//!
//! CLI tool for controlling the running screensaver and related
//! services. Subcommands: `kill`, `uninstall`, `reload`, `poll-now`.

mod commands;

use clap::{Parser, Subcommand};
use tracing::error;

/// `VidSaver` remote command executor.
#[derive(Parser, Debug)]
#[command(about = "VidSaver remote command executor")]
struct Cli {
    /// Subcommand to execute.
    #[command(subcommand)]
    command: Command,
}

/// Available remote commands.
#[derive(Subcommand, Debug)]
enum Command {
    /// Kill the running screensaver process.
    Kill,
    /// Uninstall `VidSaver` (may trigger UAC elevation).
    Uninstall,
    /// Reload screensaver configuration.
    Reload,
    /// Trigger an immediate download poll.
    PollNow,
}

#[allow(clippy::print_stdout)]
fn main() {
    // Simple console-only tracing for a CLI tool.
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let cli = Cli::parse();

    let result = match cli.command {
        Command::Kill => commands::kill(),
        Command::Uninstall => commands::uninstall(),
        Command::Reload => commands::reload(),
        Command::PollNow => commands::poll_now(),
    };

    if let Err(e) = result {
        error!("{e:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_parse_kill() {
        let cli = Cli::parse_from(["vidsaver-remote-cmd", "kill"]);
        assert!(matches!(cli.command, Command::Kill));
    }

    #[test]
    fn test_cli_parse_uninstall() {
        let cli = Cli::parse_from(["vidsaver-remote-cmd", "uninstall"]);
        assert!(matches!(cli.command, Command::Uninstall));
    }

    #[test]
    fn test_cli_parse_reload() {
        let cli = Cli::parse_from(["vidsaver-remote-cmd", "reload"]);
        assert!(matches!(cli.command, Command::Reload));
    }

    #[test]
    fn test_cli_parse_poll_now() {
        let cli = Cli::parse_from(["vidsaver-remote-cmd", "poll-now"]);
        assert!(matches!(cli.command, Command::PollNow));
    }
}
