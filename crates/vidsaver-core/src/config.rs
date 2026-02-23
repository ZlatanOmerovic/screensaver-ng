//! Dual-backend configuration: JSON file > Windows Registry > Defaults.
//!
//! [`Config::load`] tries each backend in order, returning the first
//! successful result along with a [`ConfigSource`] indicating which
//! backend supplied it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::AppError;
use crate::media::{ConfigSource, LoopMode, MediaSource};

/// Runtime environment for the application.
///
/// Controls default log level and diagnostic behavior.
///
/// # Examples
///
/// ```
/// use vidsaver_core::config::Environment;
///
/// assert_eq!(Environment::default(), Environment::Prod);
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    /// Development mode with extra diagnostics.
    Dev,
    /// Production mode (default).
    #[default]
    Prod,
}

impl std::fmt::Display for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dev => f.write_str("dev"),
            Self::Prod => f.write_str("prod"),
        }
    }
}

/// Application configuration for `VidSaver`.
///
/// Supports dual-backend loading: JSON file takes precedence over the
/// Windows Registry, which takes precedence over compiled defaults.
///
/// # Examples
///
/// ```
/// use vidsaver_core::config::Config;
///
/// let config = Config::default();
/// assert!(!config.multi_monitor);
/// assert!(!config.debug_overlay);
/// assert_eq!(config.log_level, "info");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Source media to display as the screensaver.
    pub media_source: MediaSource,
    /// Whether to display on all monitors.
    pub multi_monitor: bool,
    /// Whether to show the debug overlay.
    pub debug_overlay: bool,
    /// Tracing log level filter (e.g. `"info"`, `"debug"`, `"warn"`).
    pub log_level: String,
    /// Runtime environment.
    pub environment: Environment,
    /// Optional remote server URL for config/media updates.
    pub remote_server_url: Option<String>,
    /// Polling interval in seconds for the download service.
    pub poll_interval_secs: u64,
    /// Optional path to a directory containing `libvlc.dll`.
    ///
    /// When set, this directory is searched first when loading VLC.
    /// Typically points to `%APPDATA%/vidsaver/vlc/` for portable VLC.
    #[serde(default)]
    pub vlc_path: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            media_source: MediaSource::Video {
                path: PathBuf::from(r"C:\media\default.mp4"),
                loop_mode: LoopMode::Infinite,
                mute: true,
            },
            multi_monitor: false,
            debug_overlay: false,
            log_level: "info".to_owned(),
            environment: Environment::Prod,
            remote_server_url: None,
            poll_interval_secs: 3600,
            vlc_path: None,
        }
    }
}

impl Config {
    /// Loads config using the standard fallback chain:
    /// JSON > Registry > Default.
    ///
    /// Uses [`AppPaths`](vidsaver_common::AppPaths) to locate the JSON file
    /// and the default registry key for the registry backend.
    ///
    /// # Errors
    ///
    /// Returns an error only if `AppPaths` cannot be resolved (e.g.
    /// `APPDATA` is not set). Individual backend failures trigger
    /// fallback, not errors.
    pub fn load() -> crate::Result<(Self, ConfigSource)> {
        let paths = vidsaver_common::AppPaths::new()
            .map_err(|e| AppError::Config(format!("failed to resolve app paths: {e}")))?;
        let json_path = paths
            .config_json_path()
            .map_err(|e| AppError::Config(format!("failed to resolve config path: {e}")))?;
        Self::load_from(&json_path, crate::registry::DEFAULT_KEY_PATH)
    }

    /// Loads config from a specific JSON path and registry key.
    ///
    /// Tries JSON first, then registry, then compiled defaults.
    /// Returns the config and which backend supplied it.
    ///
    /// # Errors
    ///
    /// This method always falls back on individual backend failures
    /// and does not propagate them. Currently infallible once called.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::path::Path;
    /// use vidsaver_core::config::Config;
    /// use vidsaver_core::media::ConfigSource;
    ///
    /// // Both backends missing — returns defaults.
    /// let (config, source) = Config::load_from(
    ///     Path::new("nonexistent_doc_test.json"),
    ///     r"Software\VidSaver_DocTest_Nonexistent",
    /// ).expect("load failed");
    /// assert_eq!(source, ConfigSource::Default);
    /// ```
    pub fn load_from(json_path: &Path, registry_key: &str) -> crate::Result<(Self, ConfigSource)> {
        // Try JSON file first.
        match Self::load_json(json_path) {
            Ok(config) => {
                info!("loaded config from JSON: {}", json_path.display());
                return Ok((config, ConfigSource::Json));
            }
            Err(e) => {
                if json_path.exists() {
                    warn!(
                        "JSON config exists but failed to load: {e} ({})",
                        json_path.display(),
                    );
                } else {
                    debug!("JSON config not found: {}", json_path.display());
                }
            }
        }

        // Try Windows Registry.
        match crate::registry::read_config_from(registry_key) {
            Ok(config) => {
                info!("loaded config from registry: {registry_key}");
                return Ok((config, ConfigSource::Registry));
            }
            Err(e) => {
                debug!("registry config not available: {e}");
            }
        }

        // Fall back to compiled defaults.
        info!("using default config");
        Ok((Self::default(), ConfigSource::Default))
    }

    /// Loads config from a JSON file.
    fn load_json(path: &Path) -> crate::Result<Self> {
        let contents = std::fs::read_to_string(path)?;
        serde_json::from_str(&contents)
            .map_err(|e| AppError::Config(format!("JSON parse error: {e}")))
    }

    /// Saves config to the default JSON path.
    ///
    /// # Errors
    ///
    /// Returns an error if path resolution, serialization, or file I/O
    /// fails.
    pub fn save_json(&self) -> crate::Result<()> {
        let paths = vidsaver_common::AppPaths::new()
            .map_err(|e| AppError::Config(format!("failed to resolve app paths: {e}")))?;
        let json_path = paths
            .config_json_path()
            .map_err(|e| AppError::Config(format!("failed to resolve config path: {e}")))?;
        self.save_json_to(&json_path)
    }

    /// Saves config to a specific JSON file path.
    ///
    /// Creates parent directories if they don't exist.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization or file I/O fails.
    pub fn save_json_to(&self, path: &Path) -> crate::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::Config(format!("config serialize error: {e}")))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Saves config to the default registry location.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization or registry write fails.
    pub fn save_registry(&self) -> crate::Result<()> {
        crate::registry::write_config(self)
    }

    /// Saves config to a specific registry key path.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization or registry write fails.
    pub fn save_registry_to(&self, key_path: &str) -> crate::Result<()> {
        crate::registry::write_config_to(self, key_path)
    }

    /// Saves config to both the default JSON path and registry.
    ///
    /// JSON is written first; if it succeeds but registry fails, the
    /// JSON file persists.
    ///
    /// # Errors
    ///
    /// Returns an error if either save operation fails.
    pub fn save(&self) -> crate::Result<()> {
        self.save_json()?;
        self.save_registry()?;
        Ok(())
    }

    /// Saves config to both a specific JSON path and registry key.
    ///
    /// # Errors
    ///
    /// Returns an error if either save operation fails.
    pub fn save_to(&self, json_path: &Path, registry_key: &str) -> crate::Result<()> {
        self.save_json_to(json_path)?;
        self.save_registry_to(registry_key)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use crate::media::LoopMode;

    // --- helpers ---

    /// RAII guard that deletes a test registry key on drop.
    struct RegistryGuard(String);

    impl Drop for RegistryGuard {
        fn drop(&mut self) {
            crate::registry::delete_key(&self.0);
        }
    }

    fn test_registry_key(name: &str) -> (String, RegistryGuard) {
        let key = format!(r"Software\VidSaver_Test_cfg_{name}");
        crate::registry::delete_key(&key);
        (key.clone(), RegistryGuard(key))
    }

    fn sample_config() -> Config {
        Config {
            media_source: MediaSource::Video {
                path: PathBuf::from(r"C:\videos\sample.mkv"),
                loop_mode: LoopMode::Count(2),
                mute: false,
            },
            multi_monitor: true,
            debug_overlay: true,
            log_level: "debug".to_owned(),
            environment: Environment::Dev,
            remote_server_url: Some("https://example.com/api".to_owned()),
            poll_interval_secs: 600,
            vlc_path: Some(r"C:\vlc\portable".to_owned()),
        }
    }

    // --- Environment ---

    #[test]
    fn test_environment_default_is_prod() {
        assert_eq!(Environment::default(), Environment::Prod);
    }

    #[test]
    fn test_environment_display() {
        assert_eq!(Environment::Dev.to_string(), "dev");
        assert_eq!(Environment::Prod.to_string(), "prod");
    }

    #[test]
    fn test_environment_serde_roundtrip() {
        for env in [Environment::Dev, Environment::Prod] {
            let json = serde_json::to_string(&env).expect("serialize");
            let deser: Environment = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(env, deser);
        }
    }

    // --- Config defaults ---

    #[test]
    fn test_default_config_values() {
        let config = Config::default();
        assert!(!config.multi_monitor);
        assert!(!config.debug_overlay);
        assert_eq!(config.log_level, "info");
        assert_eq!(config.environment, Environment::Prod);
        assert!(config.remote_server_url.is_none());
        assert_eq!(config.poll_interval_secs, 3600);
        assert!(config.vlc_path.is_none());
        assert!(config.media_source.is_video());
    }

    // --- JSON roundtrip ---

    #[test]
    fn test_json_file_roundtrip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");

        let config = sample_config();
        config.save_json_to(&json_path).expect("save");

        let loaded = Config::load_json(&json_path).expect("load");
        assert_eq!(config, loaded);
    }

    #[test]
    fn test_json_serde_roundtrip() {
        let config = sample_config();
        let json = serde_json::to_string_pretty(&config).expect("serialize");
        let deser: Config = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(config, deser);
    }

    #[test]
    fn test_default_config_json_roundtrip() {
        let config = Config::default();
        let json = serde_json::to_string_pretty(&config).expect("serialize");
        let deser: Config = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(config, deser);
    }

    // --- Fallback chain ---

    #[test]
    fn test_load_prefers_json_over_registry() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("load_prefer_json");

        let json_config = Config {
            log_level: "trace".to_owned(),
            ..Config::default()
        };
        json_config.save_json_to(&json_path).expect("save json");

        let reg_config = Config {
            log_level: "error".to_owned(),
            ..Config::default()
        };
        reg_config
            .save_registry_to(&reg_key)
            .expect("save registry");

        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Json);
        assert_eq!(loaded.log_level, "trace");
    }

    #[test]
    fn test_load_falls_back_to_registry_when_json_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("nonexistent.json");
        let (reg_key, _guard) = test_registry_key("load_fallback_reg");

        let reg_config = Config {
            log_level: "warn".to_owned(),
            ..Config::default()
        };
        reg_config
            .save_registry_to(&reg_key)
            .expect("save registry");

        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Registry);
        assert_eq!(loaded.log_level, "warn");
    }

    #[test]
    fn test_load_falls_back_to_default_when_both_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("nonexistent.json");
        let (reg_key, _guard) = test_registry_key("load_fallback_default");

        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Default);
        assert_eq!(loaded, Config::default());
    }

    #[test]
    fn test_load_invalid_json_falls_back_to_registry() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("load_invalid_json");

        std::fs::write(&json_path, "{ invalid json !!!").expect("write bad json");

        let reg_config = Config {
            log_level: "error".to_owned(),
            ..Config::default()
        };
        reg_config
            .save_registry_to(&reg_key)
            .expect("save registry");

        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Registry);
        assert_eq!(loaded.log_level, "error");
    }

    #[test]
    fn test_load_invalid_json_falls_back_to_default() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("load_invalid_json_default");

        std::fs::write(&json_path, "not json").expect("write bad json");

        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Default);
        assert_eq!(loaded, Config::default());
    }

    // --- Save to both ---

    #[test]
    fn test_save_to_writes_both_backends() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("save_both");

        let config = sample_config();
        config.save_to(&json_path, &reg_key).expect("save_to");

        let from_json = Config::load_json(&json_path).expect("load json");
        assert_eq!(from_json, config);

        let from_reg = crate::registry::read_config_from(&reg_key).expect("read reg");
        assert_eq!(from_reg, config);
    }

    #[test]
    fn test_save_json_creates_parent_directories() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("nested").join("dir").join("config.json");

        let config = Config::default();
        config.save_json_to(&json_path).expect("save");

        assert!(json_path.exists());
    }

    // --- Full fallback chain (end-to-end) ---

    #[test]
    fn test_full_fallback_chain_json_then_registry_then_default() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("full_chain");

        let json_config = Config {
            log_level: "trace".to_owned(),
            poll_interval_secs: 111,
            ..Config::default()
        };
        let reg_config = Config {
            log_level: "error".to_owned(),
            poll_interval_secs: 222,
            ..Config::default()
        };

        // Both backends present → JSON wins.
        json_config.save_json_to(&json_path).expect("save json");
        reg_config.save_registry_to(&reg_key).expect("save reg");
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Json);
        assert_eq!(loaded.log_level, "trace");
        assert_eq!(loaded.poll_interval_secs, 111);

        // Remove JSON → registry wins.
        std::fs::remove_file(&json_path).expect("remove json");
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Registry);
        assert_eq!(loaded.log_level, "error");
        assert_eq!(loaded.poll_interval_secs, 222);

        // Remove registry → default wins.
        crate::registry::delete_key(&reg_key);
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Default);
        assert_eq!(loaded, Config::default());
    }

    #[test]
    fn test_save_to_then_load_from_roundtrip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("save_load_roundtrip");

        let config = sample_config();
        config.save_to(&json_path, &reg_key).expect("save_to");

        // Loading should pick JSON.
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Json);
        assert_eq!(loaded, config);

        // Remove JSON → registry has identical config.
        std::fs::remove_file(&json_path).expect("remove");
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Registry);
        assert_eq!(loaded, config);
    }

    #[test]
    fn test_corrupted_json_then_corrupted_registry_falls_back_to_default() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("both_corrupt");

        // Write garbage to JSON file.
        std::fs::write(&json_path, "{{{{not valid json").expect("write");

        // Don't write to registry → key doesn't exist → default.
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Default);
        assert_eq!(loaded, Config::default());
    }

    #[test]
    fn test_image_config_roundtrip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let json_path = tmp.path().join("config.json");
        let (reg_key, _guard) = test_registry_key("image_roundtrip");

        let config = Config {
            media_source: MediaSource::Image {
                path: PathBuf::from(r"C:\wallpapers\sunset.jpg"),
            },
            ..Config::default()
        };

        config.save_to(&json_path, &reg_key).expect("save");
        let (loaded, source) = Config::load_from(&json_path, &reg_key).expect("load");
        assert_eq!(source, ConfigSource::Json);
        assert_eq!(loaded.media_source, config.media_source);
        assert!(loaded.media_source.is_image());
    }
}
