//! `VidSaver` configuration dialog.
//!
//! Launches an egui window for editing all [`Config`](vidsaver_core::config::Config) fields.
//! Saves to both JSON and Registry backends on confirmation.

#![windows_subsystem = "windows"]

mod app;

use tracing::info;

fn main() -> anyhow::Result<()> {
    let (config, config_source) = vidsaver_core::config::Config::load()?;

    // Console logging only — the GUI doesn't need file rotation.
    let _guard = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_new(&config.log_level)
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    info!(source = %config_source, "launching config dialog");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VidSaver Configuration")
            .with_inner_size([500.0, 600.0])
            .with_min_inner_size([400.0, 450.0]),
        ..eframe::NativeOptions::default()
    };

    eframe::run_native(
        "VidSaver Configuration",
        options,
        Box::new(move |_cc| Ok(Box::new(app::ConfigApp::new(config, config_source)))),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))
}
