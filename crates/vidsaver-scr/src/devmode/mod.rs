//! Windowed dev harness with egui sidebar.
//!
//! When `vidsaver.exe` is launched without `/s`, `/c`, or `/p` flags,
//! opens a windowed mode with media preview on the left and a
//! diagnostic sidebar on the right.

mod log_layer;
mod sidebar;

use egui::{self, Color32, RichText};
use tracing::info;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, fmt};

use vidsaver_core::config::Config;
use vidsaver_core::media::ConfigSource;

use log_layer::{LogBuffer, RingBufferLayer, new_log_buffer};

// ── entry point ─────────────────────────────────────────────────

/// Launches the dev mode eframe window.
///
/// Sets up tracing with file, console, and ring buffer layers, then
/// creates the egui application with a media preview panel and a
/// diagnostic sidebar.
///
/// # Errors
///
/// Returns an error if logging init or eframe launch fails.
pub(crate) fn run(config: Config, config_source: ConfigSource) -> anyhow::Result<()> {
    let log_buffer = new_log_buffer();
    init_dev_logging(&config.log_level, log_buffer.clone())?;
    vidsaver_core::logging::log_system_info();
    info!(source = %config_source, "starting dev mode");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VidSaver \u{2014} Dev Mode")
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([800.0, 500.0]),
        ..eframe::NativeOptions::default()
    };

    eframe::run_native(
        "VidSaver Dev Mode",
        options,
        Box::new(move |_cc| Ok(Box::new(DevApp::new(config, config_source, log_buffer)))),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))
}

/// Sets up tracing with file rotation, console output, and ring buffer.
fn init_dev_logging(log_level: &str, buffer: LogBuffer) -> anyhow::Result<()> {
    let paths = vidsaver_common::AppPaths::new()
        .map_err(|e| anyhow::anyhow!("failed to resolve app paths: {e}"))?;
    let logs_dir = paths
        .logs_dir()
        .map_err(|e| anyhow::anyhow!("failed to create logs dir: {e}"))?;

    let file_appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("vidsaver")
        .filename_suffix("log")
        .max_log_files(100)
        .build(&logs_dir)
        .map_err(|e| anyhow::anyhow!("failed to create log appender: {e}"))?;

    let filter = EnvFilter::try_new(log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer = fmt::layer().with_writer(file_appender).with_ansi(false);
    let console_layer = fmt::layer().with_writer(std::io::stdout);
    let ring_layer = RingBufferLayer::new(buffer);

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console_layer)
        .with(ring_layer)
        .try_init()
        .map_err(|e| anyhow::anyhow!("failed to init tracing: {e}"))
}

// ── DevApp ──────────────────────────────────────────────────────

/// Main application state for the dev mode window.
pub(crate) struct DevApp {
    /// Current configuration.
    pub(crate) config: Config,
    /// Where the config was loaded from.
    pub(crate) config_source: ConfigSource,
    /// Ring buffer for the log viewer.
    pub(crate) log_buffer: LogBuffer,
    /// Loaded image texture for preview.
    pub(crate) media_texture: Option<egui::TextureHandle>,
    /// Native image dimensions (if image was loaded).
    pub(crate) image_size: Option<(u32, u32)>,
    /// Whether the texture needs to be (re)loaded.
    pub(crate) needs_texture_load: bool,
    /// Status message from install actions.
    pub(crate) install_status: Option<String>,
}

impl DevApp {
    fn new(config: Config, config_source: ConfigSource, log_buffer: LogBuffer) -> Self {
        Self {
            config,
            config_source,
            log_buffer,
            media_texture: None,
            image_size: None,
            needs_texture_load: true,
            install_status: None,
        }
    }

    /// Loads the configured image as an egui texture.
    fn load_media_texture(&mut self, ctx: &egui::Context) {
        self.needs_texture_load = false;
        if !self.config.media_source.is_image() {
            return;
        }

        let path = self.config.media_source.path();
        match image::open(path) {
            Ok(img) => {
                let rgba = img.into_rgba8();
                let w = rgba.width();
                let h = rgba.height();
                let size = [w as usize, h as usize];
                let pixels = rgba.into_raw();
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                self.media_texture = Some(ctx.load_texture(
                    "media_preview",
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
                self.image_size = Some((w, h));
                info!(width = w, height = h, "loaded image for dev preview");
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), "failed to load image: {e}");
                self.media_texture = None;
                self.image_size = None;
            }
        }
    }

    /// Renders the media preview in the central panel.
    fn show_media_preview(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.needs_texture_load {
            self.load_media_texture(ctx);
        }

        if let Some(texture) = &self.media_texture {
            let sized = egui::load::SizedTexture::new(texture.id(), texture.size_vec2());
            ui.add(egui::Image::from_texture(sized).shrink_to_fit());
        } else {
            let msg = if self.config.media_source.is_video() {
                "Video preview not available in dev mode"
            } else {
                "No media loaded"
            };
            ui.with_layout(
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    ui.heading(RichText::new(msg).color(Color32::GRAY));
                },
            );
        }
    }
}

// ── eframe::App ─────────────────────────────────────────────────

impl eframe::App for DevApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::SidePanel::right("dev_sidebar")
            .min_width(350.0)
            .default_width(380.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.show_config_inspector(ui);
                    ui.separator();
                    self.show_install_section(ui);
                    ui.separator();
                    self.show_quick_actions(ui);
                    ui.separator();
                    self.show_media_info(ui);
                    ui.separator();
                    self.show_log_viewer(ui);
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.show_media_preview(ui, ctx);
        });

        // Repaint periodically for live log updates.
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
}
