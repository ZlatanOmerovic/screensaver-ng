//! Safe wrappers for reading and writing `VidSaver` configuration in the
//! Windows registry (`HKCU\Software\VidSaver`).
//!
//! The entire [`Config`] is stored as a JSON string under a single registry
//! value. This keeps the registry layout simple and the serialization
//! format consistent with the JSON file backend.

use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::AppError;
use crate::config::Config;

/// Default registry key path under `HKCU` for `VidSaver` configuration.
pub const DEFAULT_KEY_PATH: &str = r"Software\VidSaver";

/// Registry value name that stores the JSON-serialized config.
const CONFIG_VALUE_NAME: &str = "ConfigJson";

/// Reads config from the default registry location.
///
/// # Errors
///
/// Returns an error if the registry key or value doesn't exist, or if
/// the stored JSON is malformed.
///
/// # Examples
///
/// ```no_run
/// use vidsaver_core::registry;
///
/// let config = registry::read_config().expect("read failed");
/// ```
pub fn read_config() -> crate::Result<Config> {
    read_config_from(DEFAULT_KEY_PATH)
}

/// Writes config to the default registry location.
///
/// Creates the registry key if it doesn't exist.
///
/// # Errors
///
/// Returns an error if the registry write fails or serialization fails.
///
/// # Examples
///
/// ```no_run
/// use vidsaver_core::config::Config;
/// use vidsaver_core::registry;
///
/// registry::write_config(&Config::default()).expect("write failed");
/// ```
pub fn write_config(config: &Config) -> crate::Result<()> {
    write_config_to(config, DEFAULT_KEY_PATH)
}

/// Reads config from a specific registry key path under `HKCU`.
///
/// # Errors
///
/// Returns an error if the key/value doesn't exist or JSON parsing fails.
pub fn read_config_from(key_path: &str) -> crate::Result<Config> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey(key_path)?;
    let json: String = key.get_value(CONFIG_VALUE_NAME)?;
    serde_json::from_str(&json)
        .map_err(|e| AppError::Config(format!("registry JSON parse error: {e}")))
}

/// Writes config to a specific registry key path under `HKCU`.
///
/// Creates the key if it doesn't exist.
///
/// # Errors
///
/// Returns an error if serialization or the registry write fails.
pub fn write_config_to(config: &Config, key_path: &str) -> crate::Result<()> {
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| AppError::Config(format!("config serialize error: {e}")))?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _disp) = hkcu.create_subkey(key_path)?;
    key.set_value(CONFIG_VALUE_NAME, &json)?;
    Ok(())
}

/// Deletes a registry key and all its values under `HKCU`.
///
/// Ignores errors if the key doesn't exist. Used during uninstall
/// and test cleanup.
pub fn delete_key(key_path: &str) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hkcu.delete_subkey_all(key_path);
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use crate::media::{LoopMode, MediaSource};

    /// RAII guard that deletes a test registry key on drop.
    struct TestKeyGuard(String);

    impl Drop for TestKeyGuard {
        fn drop(&mut self) {
            delete_key(&self.0);
        }
    }

    fn test_key(name: &str) -> (String, TestKeyGuard) {
        let key_path = format!(r"Software\VidSaver_Test_{name}");
        delete_key(&key_path);
        let guard = TestKeyGuard(key_path.clone());
        (key_path, guard)
    }

    fn sample_config() -> Config {
        Config {
            media_source: MediaSource::Video {
                path: PathBuf::from(r"C:\media\test.mp4"),
                loop_mode: LoopMode::Count(3),
                mute: false,
            },
            multi_monitor: true,
            debug_overlay: true,
            log_level: "debug".to_owned(),
            environment: crate::config::Environment::Dev,
            remote_server_url: Some("https://example.com".to_owned()),
            poll_interval_secs: 1800,
            vlc_path: Some(r"C:\VLC\portable".to_owned()),
        }
    }

    #[test]
    fn test_registry_roundtrip() {
        let (key_path, _guard) = test_key("roundtrip");
        let config = sample_config();

        write_config_to(&config, &key_path).expect("write failed");
        let loaded = read_config_from(&key_path).expect("read failed");

        assert_eq!(config, loaded);
    }

    #[test]
    fn test_registry_read_missing_key_returns_error() {
        let key_path = r"Software\VidSaver_Test_missing_key_nonexistent";
        delete_key(key_path);

        let result = read_config_from(key_path);
        assert!(result.is_err(), "should fail for missing key");
    }

    #[test]
    fn test_registry_overwrite_preserves_latest() {
        let (key_path, _guard) = test_key("overwrite");

        let config1 = Config::default();
        write_config_to(&config1, &key_path).expect("first write");

        let config2 = sample_config();
        write_config_to(&config2, &key_path).expect("second write");

        let loaded = read_config_from(&key_path).expect("read");
        assert_eq!(loaded, config2, "should read the latest config");
    }

    #[test]
    fn test_registry_default_config_roundtrip() {
        let (key_path, _guard) = test_key("default_roundtrip");
        let config = Config::default();

        write_config_to(&config, &key_path).expect("write");
        let loaded = read_config_from(&key_path).expect("read");

        assert_eq!(config, loaded);
    }

    #[test]
    fn test_delete_key_is_idempotent() {
        let key_path = r"Software\VidSaver_Test_delete_idempotent";
        delete_key(key_path);
        delete_key(key_path);
    }
}
