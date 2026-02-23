//! Sidebar section implementations for the dev mode window.
//!
//! Each section is an `impl DevApp` method rendering into the right
//! sidebar panel: config inspector, install, quick actions, media
//! info, and log viewer.

use egui::{Color32, RichText, ScrollArea, Ui};
use tracing::info;

use vidsaver_core::config::Config;
use vidsaver_core::media::{ConfigSource, MediaSource};

use super::DevApp;

// ── Config Inspector ────────────────────────────────────────────

impl DevApp {
    /// Shows every Config field with value and color-coded source.
    pub(super) fn show_config_inspector(&mut self, ui: &mut Ui) {
        ui.heading("Config Inspector");
        ui.add_space(4.0);

        let color = source_color(self.config_source);
        ui.horizontal(|ui| {
            ui.label("Source:");
            ui.label(RichText::new(format!("{}", self.config_source)).color(color));
        });
        ui.add_space(4.0);

        egui::Grid::new("config_grid")
            .num_columns(2)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                config_row(
                    ui,
                    "media_source",
                    &media_source_summary(&self.config.media_source),
                    color,
                );
                config_row(
                    ui,
                    "multi_monitor",
                    &self.config.multi_monitor.to_string(),
                    color,
                );
                config_row(
                    ui,
                    "debug_overlay",
                    &self.config.debug_overlay.to_string(),
                    color,
                );
                config_row(ui, "log_level", &self.config.log_level, color);
                config_row(
                    ui,
                    "environment",
                    &self.config.environment.to_string(),
                    color,
                );
                config_row(
                    ui,
                    "remote_server_url",
                    &format_option_str(self.config.remote_server_url.as_deref()),
                    color,
                );
                config_row(
                    ui,
                    "poll_interval_secs",
                    &self.config.poll_interval_secs.to_string(),
                    color,
                );
            });

        ui.add_space(4.0);
        if ui.button("Reload Config").clicked() {
            self.reload_config();
        }
    }

    /// Re-loads config from disk and updates state.
    fn reload_config(&mut self) {
        match Config::load() {
            Ok((config, source)) => {
                info!(source = %source, "config reloaded");
                let path_changed = self.config.media_source.path() != config.media_source.path();
                self.config = config;
                self.config_source = source;
                if path_changed {
                    self.media_texture = None;
                    self.image_size = None;
                    self.needs_texture_load = true;
                }
            }
            Err(e) => {
                tracing::error!("failed to reload config: {e}");
            }
        }
    }
}

// ── Install ─────────────────────────────────────────────────────

impl DevApp {
    /// Install buttons and status label.
    pub(super) fn show_install_section(&mut self, ui: &mut Ui) {
        ui.heading("Install");
        ui.add_space(4.0);

        if ui.button("Install .scr (local)").clicked() {
            self.install_local();
        }
        if ui.button("Install .scr (permanent)").clicked() {
            self.install_permanent();
        }

        if let Some(status) = &self.install_status {
            ui.add_space(4.0);
            ui.label(RichText::new(status).small());
        }
    }

    /// Copies the current exe as a .scr alongside it.
    fn install_local(&mut self) {
        let result = (|| -> anyhow::Result<std::path::PathBuf> {
            let exe = std::env::current_exe()?;
            let scr = exe.with_extension("scr");
            std::fs::copy(&exe, &scr)?;
            Ok(scr)
        })();

        match result {
            Ok(scr) => {
                info!(path = %scr.display(), "installed .scr locally");
                self.install_status = Some(format!("Installed: {}", scr.display()));
            }
            Err(e) => {
                self.install_status = Some(format!("Failed: {e}"));
            }
        }
    }

    /// Launches the installer for System32 symlink (elevated).
    fn install_permanent(&mut self) {
        let installer = spawn_sibling("vidsaver-installer.exe", &["install"]);
        match installer {
            Ok(()) => {
                self.install_status = Some("Installer launched".to_owned());
            }
            Err(e) => {
                self.install_status = Some(format!("Failed: {e}"));
            }
        }
    }
}

// ── Quick Actions ───────────────────────────────────────────────

impl DevApp {
    /// Quick action buttons.
    pub(super) fn show_quick_actions(&mut self, ui: &mut Ui) {
        ui.heading("Quick Actions");
        ui.add_space(4.0);

        if ui.button("Open Config Dialog").clicked()
            && let Err(e) = spawn_sibling("vidsaver-config.exe", &[])
        {
            tracing::error!("failed to launch config dialog: {e}");
        }

        if ui.button("Toggle Debug Overlay").clicked() {
            self.config.debug_overlay = !self.config.debug_overlay;
            info!(overlay = self.config.debug_overlay, "toggled debug overlay");
        }

        if self.config.media_source.is_video()
            && ui.button("Toggle Mute").clicked()
            && let MediaSource::Video { ref mut mute, .. } = self.config.media_source
        {
            *mute = !*mute;
            info!(mute = *mute, "toggled mute");
        }
    }
}

// ── Media Info ──────────────────────────────────────────────────

impl DevApp {
    /// Shows media file information.
    pub(super) fn show_media_info(&self, ui: &mut Ui) {
        ui.heading("Media Info");
        ui.add_space(4.0);

        let path = self.config.media_source.path();
        ui.horizontal(|ui| {
            ui.label("Path:");
            ui.label(
                RichText::new(path.display().to_string())
                    .monospace()
                    .small(),
            );
        });

        if let Some(fmt) = vidsaver_common::MediaFormat::detect_from_extension(path) {
            ui.horizontal(|ui| {
                ui.label("Format:");
                let kind = if fmt.is_video() { "video" } else { "image" };
                ui.label(format!("{fmt} ({kind})"));
            });
        }

        if let Ok(meta) = std::fs::metadata(path) {
            ui.horizontal(|ui| {
                ui.label("File size:");
                ui.label(format_file_size(meta.len()));
            });
        } else {
            ui.label(RichText::new("File not found").color(Color32::from_rgb(200, 50, 50)));
        }

        if let Some((w, h)) = self.image_size {
            ui.horizontal(|ui| {
                ui.label("Resolution:");
                ui.label(format!("{w} x {h}"));
            });
        }

        match &self.config.media_source {
            MediaSource::Video {
                loop_mode, mute, ..
            } => {
                ui.horizontal(|ui| {
                    ui.label("Loop mode:");
                    ui.label(format!("{loop_mode:?}"));
                });
                ui.horizontal(|ui| {
                    ui.label("Mute:");
                    ui.label(if *mute { "yes" } else { "no" });
                });
                ui.label(
                    RichText::new("Video playback not available in dev mode")
                        .small()
                        .color(Color32::GRAY),
                );
            }
            MediaSource::Image { .. } => {
                ui.label("Type: Static image");
            }
        }
    }
}

// ── Log Viewer ──────────────────────────────────────────────────

impl DevApp {
    /// Scrollable log panel showing the last ~50 entries.
    pub(super) fn show_log_viewer(&self, ui: &mut Ui) {
        ui.heading("Log Viewer");
        ui.add_space(4.0);

        let entries: Vec<String> = self
            .log_buffer
            .lock()
            .map(|buf| buf.iter().cloned().collect())
            .unwrap_or_default();

        ScrollArea::vertical()
            .max_height(200.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if entries.is_empty() {
                    ui.label(RichText::new("No log entries yet").color(Color32::GRAY));
                } else {
                    for entry in &entries {
                        let color = log_entry_color(entry);
                        ui.label(RichText::new(entry).monospace().small().color(color));
                    }
                }
            });
    }
}

// ── helpers ─────────────────────────────────────────────────────

/// Returns a color for the given [`ConfigSource`].
fn source_color(source: ConfigSource) -> Color32 {
    match source {
        ConfigSource::Json => Color32::from_rgb(80, 200, 80),
        ConfigSource::Registry => Color32::from_rgb(80, 140, 220),
        ConfigSource::Default => Color32::GRAY,
    }
}

/// Renders one row in the config inspector grid.
fn config_row(ui: &mut Ui, name: &str, value: &str, color: Color32) {
    ui.label(RichText::new(name).monospace().small());
    ui.label(RichText::new(value).color(color).small());
    ui.end_row();
}

/// Summarizes a [`MediaSource`] as a short string.
fn media_source_summary(source: &MediaSource) -> String {
    match source {
        MediaSource::Video { path, .. } => format!("Video: {}", path.display()),
        MediaSource::Image { path } => format!("Image: {}", path.display()),
    }
}

/// Formats an `Option<&str>` for display.
fn format_option_str(opt: Option<&str>) -> String {
    opt.unwrap_or("(none)").to_owned()
}

/// Formats a byte count as a human-readable size string.
fn format_file_size(bytes: u64) -> String {
    let kib = bytes / 1024;
    if kib >= 1024 {
        #[allow(clippy::cast_precision_loss)] // Reason: display only.
        let mib = bytes as f64 / 1_048_576.0;
        format!("{mib:.1} MB")
    } else {
        format!("{kib} KB")
    }
}

/// Returns a color hint for a log entry based on its level prefix.
fn log_entry_color(entry: &str) -> Color32 {
    if entry.starts_with("[ERROR]") {
        Color32::from_rgb(220, 60, 60)
    } else if entry.starts_with("[WARN]") {
        Color32::from_rgb(220, 180, 50)
    } else if entry.starts_with("[DEBUG]") || entry.starts_with("[TRACE]") {
        Color32::from_rgb(140, 140, 140)
    } else {
        Color32::from_rgb(200, 200, 200)
    }
}

/// Spawns a sibling executable (next to the current exe).
fn spawn_sibling(name: &str, args: &[&str]) -> anyhow::Result<()> {
    let exe_dir = std::env::current_exe()?
        .parent()
        .ok_or_else(|| anyhow::anyhow!("cannot determine exe directory"))?
        .to_owned();
    let target = exe_dir.join(name);

    if !target.exists() {
        anyhow::bail!("{name} not found at {}", target.display());
    }

    std::process::Command::new(&target)
        .args(args)
        .spawn()
        .map_err(|e| anyhow::anyhow!("failed to spawn {name}: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_source_color_distinct() {
        let json = source_color(ConfigSource::Json);
        let reg = source_color(ConfigSource::Registry);
        let def = source_color(ConfigSource::Default);
        assert_ne!(json, reg);
        assert_ne!(json, def);
        assert_ne!(reg, def);
    }

    #[test]
    fn test_media_source_summary_video() {
        let source = MediaSource::Video {
            path: "C:\\test.mp4".into(),
            loop_mode: vidsaver_core::media::LoopMode::Infinite,
            mute: true,
        };
        let summary = media_source_summary(&source);
        assert!(summary.starts_with("Video:"));
        assert!(summary.contains("test.mp4"));
    }

    #[test]
    fn test_media_source_summary_image() {
        let source = MediaSource::Image {
            path: "wallpaper.png".into(),
        };
        let summary = media_source_summary(&source);
        assert!(summary.starts_with("Image:"));
        assert!(summary.contains("wallpaper.png"));
    }

    #[test]
    fn test_format_option_str() {
        assert_eq!(format_option_str(Some("url")), "url");
        assert_eq!(format_option_str(None), "(none)");
    }

    #[test]
    fn test_format_file_size_kb() {
        assert_eq!(format_file_size(512 * 1024), "512 KB");
    }

    #[test]
    fn test_format_file_size_mb() {
        let result = format_file_size(5 * 1024 * 1024);
        assert!(result.contains("5.0 MB"), "got: {result}");
    }

    #[test]
    fn test_log_entry_color_error() {
        let color = log_entry_color("[ERROR] test: something broke");
        assert_eq!(color, Color32::from_rgb(220, 60, 60));
    }

    #[test]
    fn test_log_entry_color_info() {
        let color = log_entry_color("[INFO] test: started");
        assert_eq!(color, Color32::from_rgb(200, 200, 200));
    }
}
