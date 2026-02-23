//! Config GUI application built with egui.
//!
//! [`ConfigApp`] decomposes [`MediaSource`] into flat fields for widget
//! binding, then reconstructs the full [`Config`] on save.

use std::path::PathBuf;
use std::time::Instant;

use egui::{ComboBox, DragValue, RichText, Ui};
use tracing::{error, info};

use vidsaver_core::config::{Config, Environment};
use vidsaver_core::media::{ConfigSource, LoopMode, MediaSource};

/// Log level options shown in the combo box.
const LOG_LEVELS: &[&str] = &["error", "warn", "info", "debug", "trace"];

/// How long a status message stays visible (seconds).
const STATUS_TIMEOUT_SECS: f64 = 5.0;

/// Media type selector for the radio buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaType {
    Video,
    Image,
}

/// Transient status message shown after save/error.
#[derive(Debug, Clone)]
struct StatusMessage {
    text: String,
    is_error: bool,
    created_at: Instant,
}

/// egui application for editing `VidSaver` configuration.
pub struct ConfigApp {
    // Decomposed media fields
    media_type: MediaType,
    media_path: String,
    loop_mode_index: usize,
    loop_count: u32,
    mute: bool,

    // Config fields
    multi_monitor: bool,
    debug_overlay: bool,
    log_level_index: usize,
    environment: Environment,
    remote_server_url: Option<String>,
    poll_interval_secs: u64,
    vlc_path: Option<String>,

    // UI state
    config_source: ConfigSource,
    status: Option<StatusMessage>,
}

impl ConfigApp {
    /// Creates a new config app from a loaded config and its source.
    pub fn new(config: Config, config_source: ConfigSource) -> Self {
        let (media_type, media_path, loop_mode_index, loop_count, mute) =
            decompose_media_source(&config.media_source);

        let log_level_index = LOG_LEVELS
            .iter()
            .position(|&l| l == config.log_level)
            .unwrap_or(2); // default to "info"

        Self {
            media_type,
            media_path,
            loop_mode_index,
            loop_count,
            mute,
            multi_monitor: config.multi_monitor,
            debug_overlay: config.debug_overlay,
            log_level_index,
            environment: config.environment,
            remote_server_url: config.remote_server_url,
            poll_interval_secs: config.poll_interval_secs,
            vlc_path: config.vlc_path,
            config_source,
            status: None,
        }
    }
}

/// Decomposes a [`MediaSource`] into flat widget-friendly fields.
///
/// Returns `(media_type, path_string, loop_mode_index, loop_count, mute)`.
/// Loop mode indices: 0 = Infinite, 1 = Once, 2 = Count.
fn decompose_media_source(source: &MediaSource) -> (MediaType, String, usize, u32, bool) {
    match source {
        MediaSource::Video {
            path,
            loop_mode,
            mute,
        } => {
            let (idx, count) = match loop_mode {
                LoopMode::Infinite => (0, 2),
                LoopMode::Once => (1, 1),
                LoopMode::Count(n) => (2, *n),
            };
            (
                MediaType::Video,
                path.display().to_string(),
                idx,
                count,
                *mute,
            )
        }
        MediaSource::Image { path } => (MediaType::Image, path.display().to_string(), 0, 2, true),
    }
}

/// Reconstructs a [`Config`] from the app's current widget state.
fn reconstruct_config(app: &ConfigApp) -> Config {
    let media_source = match app.media_type {
        MediaType::Video => {
            let loop_mode = match app.loop_mode_index {
                0 => LoopMode::Infinite,
                1 => LoopMode::Once,
                _ => LoopMode::Count(app.loop_count.max(1)),
            };
            MediaSource::Video {
                path: PathBuf::from(&app.media_path),
                loop_mode,
                mute: app.mute,
            }
        }
        MediaType::Image => MediaSource::Image {
            path: PathBuf::from(&app.media_path),
        },
    };

    Config {
        media_source,
        multi_monitor: app.multi_monitor,
        debug_overlay: app.debug_overlay,
        log_level: LOG_LEVELS[app.log_level_index].to_owned(),
        environment: app.environment,
        remote_server_url: app.remote_server_url.clone(),
        poll_interval_secs: app.poll_interval_secs,
        vlc_path: app.vlc_path.clone(),
    }
}

// ── UI sections ─────────────────────────────────────────────────

impl ConfigApp {
    /// Header: shows config source.
    fn show_header(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Config loaded from: {}", self.config_source))
                    .small()
                    .color(egui::Color32::GRAY),
            );
        });
        ui.separator();
    }

    /// Media section: type selector, path, browse, video options.
    fn show_media_section(&mut self, ui: &mut Ui) {
        ui.heading("Media");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.radio_value(&mut self.media_type, MediaType::Video, "Video");
            ui.radio_value(&mut self.media_type, MediaType::Image, "Image");
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Path:");
            ui.add(egui::TextEdit::singleline(&mut self.media_path).desired_width(300.0));
            if ui.button("Browse...").clicked() {
                self.open_file_dialog();
            }
        });

        self.show_file_info(ui);

        if self.media_type == MediaType::Video {
            self.show_video_options(ui);
        }

        ui.add_space(8.0);
    }

    /// File info text below the path input.
    fn show_file_info(&self, ui: &mut Ui) {
        let path = std::path::Path::new(&self.media_path);
        if self.media_path.is_empty() {
            return;
        }

        let mut parts = Vec::new();
        if let Some(name) = path.file_name() {
            parts.push(format!("File: {}", name.to_string_lossy()));
        }
        if let Some(fmt) = vidsaver_common::MediaFormat::detect_from_extension(path) {
            parts.push(format!("Format: {fmt}"));
        }
        if let Ok(meta) = std::fs::metadata(path) {
            parts.push(format_file_size(meta.len()));
        }

        if !parts.is_empty() {
            ui.label(
                RichText::new(parts.join("  |  "))
                    .small()
                    .color(egui::Color32::GRAY),
            );
        }
    }

    /// Video-specific options: loop mode, count, mute.
    fn show_video_options(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.label("Loop:");
            ComboBox::from_id_salt("loop_mode")
                .selected_text(loop_mode_label(self.loop_mode_index))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.loop_mode_index, 0, "Infinite");
                    ui.selectable_value(&mut self.loop_mode_index, 1, "Once");
                    ui.selectable_value(&mut self.loop_mode_index, 2, "Count");
                });
        });

        if self.loop_mode_index == 2 {
            ui.horizontal(|ui| {
                ui.label("Repeat count:");
                ui.add(DragValue::new(&mut self.loop_count).range(1..=9999));
            });
        }

        ui.checkbox(&mut self.mute, "Mute audio");
    }

    /// Display section.
    fn show_display_section(&mut self, ui: &mut Ui) {
        ui.heading("Display");
        ui.add_space(4.0);
        ui.checkbox(&mut self.multi_monitor, "Enable multi-monitor");
        ui.checkbox(&mut self.debug_overlay, "Show debug overlay");
        ui.add_space(8.0);
    }

    /// Logging section.
    fn show_logging_section(&mut self, ui: &mut Ui) {
        ui.heading("Logging");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.label("Log level:");
            ComboBox::from_id_salt("log_level")
                .selected_text(LOG_LEVELS[self.log_level_index])
                .show_ui(ui, |ui| {
                    for (i, level) in LOG_LEVELS.iter().enumerate() {
                        ui.selectable_value(&mut self.log_level_index, i, *level);
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.label("Environment:");
            ComboBox::from_id_salt("environment")
                .selected_text(format!("{}", self.environment))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.environment, Environment::Prod, "prod");
                    ui.selectable_value(&mut self.environment, Environment::Dev, "dev");
                });
        });

        ui.add_space(8.0);
    }

    /// Remote section (collapsible).
    fn show_remote_section(&mut self, ui: &mut Ui) {
        egui::CollapsingHeader::new("Remote Server")
            .default_open(self.remote_server_url.is_some())
            .show(ui, |ui| {
                if let Some(url) = &self.remote_server_url {
                    ui.horizontal(|ui| {
                        ui.label("URL:");
                        ui.label(RichText::new(url).monospace());
                    });
                } else {
                    ui.label(
                        RichText::new("No remote server configured")
                            .italics()
                            .color(egui::Color32::GRAY),
                    );
                }

                ui.horizontal(|ui| {
                    ui.label("Poll interval (s):");
                    ui.add(DragValue::new(&mut self.poll_interval_secs).range(60..=86400));
                });
            });
        ui.add_space(8.0);
    }

    /// Bottom buttons: Save, Cancel, Test.
    fn show_buttons(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.separator();
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                self.save_config();
            }
            if ui.button("Cancel").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Test Screensaver").clicked() {
                    self.test_screensaver();
                }
            });
        });
    }

    /// Status message with auto-dismiss.
    fn show_status(&mut self, ui: &mut Ui) {
        let Some(status) = &self.status else {
            return;
        };

        if status.created_at.elapsed().as_secs_f64() > STATUS_TIMEOUT_SECS {
            self.status = None;
            return;
        }

        ui.add_space(4.0);
        let color = if status.is_error {
            egui::Color32::from_rgb(220, 50, 50)
        } else {
            egui::Color32::from_rgb(50, 180, 50)
        };
        ui.label(RichText::new(&status.text).color(color));
    }
}

// ── actions ─────────────────────────────────────────────────────

impl ConfigApp {
    /// Opens a native file dialog filtered by current media type.
    fn open_file_dialog(&mut self) {
        let dialog = rfd::FileDialog::new();

        let dialog = match self.media_type {
            MediaType::Video => dialog.add_filter(
                "Video files",
                vidsaver_common::MediaFormat::video_extensions(),
            ),
            MediaType::Image => dialog.add_filter(
                "Image files",
                vidsaver_common::MediaFormat::image_extensions(),
            ),
        };

        if let Some(path) = dialog.pick_file() {
            self.media_path = path.display().to_string();
        }
    }

    /// Saves the reconstructed config to both backends.
    fn save_config(&mut self) {
        let config = reconstruct_config(self);
        match config.save() {
            Ok(()) => {
                info!("config saved successfully");
                self.status = Some(StatusMessage {
                    text: "Configuration saved.".to_owned(),
                    is_error: false,
                    created_at: Instant::now(),
                });
            }
            Err(e) => {
                error!("failed to save config: {e}");
                self.status = Some(StatusMessage {
                    text: format!("Save failed: {e}"),
                    is_error: true,
                    created_at: Instant::now(),
                });
            }
        }
    }

    /// Launches the screensaver in fullscreen mode for testing.
    fn test_screensaver(&mut self) {
        let exe = std::env::current_exe().ok().and_then(|p| {
            let dir = p.parent()?;
            let scr_path = dir.join("vidsaver.exe");
            if scr_path.exists() {
                return Some(scr_path);
            }
            let scr_path = dir.join("vidsaver.scr");
            if scr_path.exists() {
                return Some(scr_path);
            }
            None
        });

        let Some(exe) = exe else {
            self.status = Some(StatusMessage {
                text: "Cannot find vidsaver.exe or vidsaver.scr".to_owned(),
                is_error: true,
                created_at: Instant::now(),
            });
            return;
        };

        match std::process::Command::new(&exe).arg("/s").spawn() {
            Ok(_) => {
                info!("launched screensaver test: {}", exe.display());
            }
            Err(e) => {
                error!("failed to launch screensaver: {e}");
                self.status = Some(StatusMessage {
                    text: format!("Failed to launch: {e}"),
                    is_error: true,
                    created_at: Instant::now(),
                });
            }
        }
    }
}

// ── eframe::App ─────────────────────────────────────────────────

impl eframe::App for ConfigApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.show_header(ui);
                self.show_media_section(ui);
                self.show_display_section(ui);
                self.show_logging_section(ui);
                self.show_remote_section(ui);
                self.show_buttons(ui, ctx);
                self.show_status(ui);
            });
        });

        // Request repaint while a status message is visible (for auto-dismiss).
        if self.status.is_some() {
            ctx.request_repaint();
        }
    }
}

// ── helpers ─────────────────────────────────────────────────────

/// Formats a byte count as a human-readable size string.
fn format_file_size(bytes: u64) -> String {
    let kib = bytes / 1024;
    if kib >= 1024 {
        #[allow(clippy::cast_precision_loss)]
        // Reason: display only, sub-byte precision irrelevant.
        let mib = bytes as f64 / 1_048_576.0;
        format!("Size: {mib:.1} MB")
    } else {
        format!("Size: {kib} KB")
    }
}

/// Returns the display label for a loop mode index.
fn loop_mode_label(index: usize) -> &'static str {
    match index {
        0 => "Infinite",
        1 => "Once",
        _ => "Count",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decompose_video_infinite() {
        let source = MediaSource::Video {
            path: PathBuf::from(r"C:\test.mp4"),
            loop_mode: LoopMode::Infinite,
            mute: true,
        };
        let (media_type, path, loop_idx, _count, mute) = decompose_media_source(&source);
        assert_eq!(media_type, MediaType::Video);
        assert_eq!(path, r"C:\test.mp4");
        assert_eq!(loop_idx, 0);
        assert!(mute);
    }

    #[test]
    fn test_decompose_video_count() {
        let source = MediaSource::Video {
            path: PathBuf::from("video.mkv"),
            loop_mode: LoopMode::Count(5),
            mute: false,
        };
        let (media_type, _path, loop_idx, count, mute) = decompose_media_source(&source);
        assert_eq!(media_type, MediaType::Video);
        assert_eq!(loop_idx, 2);
        assert_eq!(count, 5);
        assert!(!mute);
    }

    #[test]
    fn test_decompose_video_once() {
        let source = MediaSource::Video {
            path: PathBuf::from("clip.avi"),
            loop_mode: LoopMode::Once,
            mute: true,
        };
        let (_media_type, _path, loop_idx, count, _mute) = decompose_media_source(&source);
        assert_eq!(loop_idx, 1);
        assert_eq!(count, 1);
    }

    #[test]
    fn test_decompose_image() {
        let source = MediaSource::Image {
            path: PathBuf::from("wallpaper.png"),
        };
        let (media_type, path, _loop_idx, _count, _mute) = decompose_media_source(&source);
        assert_eq!(media_type, MediaType::Image);
        assert_eq!(path, "wallpaper.png");
    }

    #[test]
    fn test_roundtrip_video_infinite() {
        let original = Config {
            media_source: MediaSource::Video {
                path: PathBuf::from(r"C:\vid.mp4"),
                loop_mode: LoopMode::Infinite,
                mute: true,
            },
            ..Config::default()
        };
        let config_source = ConfigSource::Default;
        let app = ConfigApp::new(original.clone(), config_source);
        let reconstructed = reconstruct_config(&app);
        assert_eq!(original, reconstructed);
    }

    #[test]
    fn test_roundtrip_video_count() {
        let original = Config {
            media_source: MediaSource::Video {
                path: PathBuf::from("test.mkv"),
                loop_mode: LoopMode::Count(3),
                mute: false,
            },
            ..Config::default()
        };
        let app = ConfigApp::new(original.clone(), ConfigSource::Json);
        let reconstructed = reconstruct_config(&app);
        assert_eq!(original, reconstructed);
    }

    #[test]
    fn test_roundtrip_image() {
        let original = Config {
            media_source: MediaSource::Image {
                path: PathBuf::from("photo.jpg"),
            },
            ..Config::default()
        };
        let app = ConfigApp::new(original.clone(), ConfigSource::Registry);
        let reconstructed = reconstruct_config(&app);
        assert_eq!(original, reconstructed);
    }

    #[test]
    fn test_log_level_index_fallback() {
        let config = Config {
            log_level: "not_a_level".to_owned(),
            ..Config::default()
        };
        let app = ConfigApp::new(config, ConfigSource::Default);
        // Should fall back to index 2 ("info")
        assert_eq!(app.log_level_index, 2);
        assert_eq!(LOG_LEVELS[app.log_level_index], "info");
    }

    #[test]
    fn test_status_message_construction() {
        let status = StatusMessage {
            text: "saved".to_owned(),
            is_error: false,
            created_at: Instant::now(),
        };
        assert!(!status.is_error);
        assert_eq!(status.text, "saved");
    }

    #[test]
    fn test_loop_mode_label() {
        assert_eq!(loop_mode_label(0), "Infinite");
        assert_eq!(loop_mode_label(1), "Once");
        assert_eq!(loop_mode_label(2), "Count");
        assert_eq!(loop_mode_label(99), "Count");
    }
}
