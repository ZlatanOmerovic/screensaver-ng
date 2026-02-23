//! Metadata client for polling the remote `VidSaver` management server.
//!
//! Defines the [`MetadataClient`] trait and an HTTP implementation that
//! fetches [`RemoteConfig`] (media info + pending commands) from a
//! remote server via `reqwest`.

use serde::{Deserialize, Serialize};
use vidsaver_core::AppError;

// ── Types ────────────────────────────────────────────────────────────

/// Remote configuration payload returned by the management server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConfig {
    /// URL of the media file to download.
    pub media_url: Option<String>,
    /// Expected SHA-256 hash of the media file (`sha256:<hex>`).
    pub media_hash: Option<String>,
    /// Expected size in bytes of the media file.
    pub media_size: Option<u64>,
    /// Pending commands from the server.
    #[serde(default)]
    pub commands: Vec<RemoteCommand>,
}

/// A command issued by the remote management server.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum RemoteCommand {
    /// Replace the current config with the given JSON.
    UpdateConfig(serde_json::Value),
    /// Kill the running screensaver process.
    KillScreensaver,
    /// Uninstall `VidSaver`.
    Uninstall,
    /// Reload config from disk.
    ReloadConfig,
}

// ── Trait ─────────────────────────────────────────────────────────────

/// Abstraction for fetching remote configuration.
///
/// Implemented by [`HttpMetadataClient`] for production use and
/// mockable for testing via `mockall`.
#[cfg_attr(test, mockall::automock)]
pub trait MetadataClient: Send + Sync {
    /// Fetches the current remote configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the response
    /// cannot be deserialized.
    fn fetch_remote_config(
        &self,
        server_url: &str,
    ) -> impl std::future::Future<Output = vidsaver_core::Result<RemoteConfig>> + Send;
}

// ── HTTP implementation ──────────────────────────────────────────────

/// [`MetadataClient`] backed by `reqwest`.
pub struct HttpMetadataClient {
    client: reqwest::Client,
}

impl HttpMetadataClient {
    /// Creates a new HTTP metadata client.
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

impl MetadataClient for HttpMetadataClient {
    async fn fetch_remote_config(&self, server_url: &str) -> vidsaver_core::Result<RemoteConfig> {
        let url = format!("{server_url}/api/config");
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| AppError::Download(format!("metadata request failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(AppError::Download(format!(
                "metadata server returned {}",
                resp.status(),
            )));
        }

        resp.json::<RemoteConfig>()
            .await
            .map_err(|e| AppError::Download(format!("metadata parse error: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remote_config_deserialize_full() {
        let json = r#"{
            "media_url": "https://example.com/video.mp4",
            "media_hash": "sha256:abc123",
            "media_size": 1048576,
            "commands": [
                {"type": "KillScreensaver"},
                {"type": "ReloadConfig"},
                {"type": "Uninstall"},
                {"type": "UpdateConfig", "payload": {"key": "value"}}
            ]
        }"#;
        let config: RemoteConfig = serde_json::from_str(json).expect("parse");
        assert_eq!(
            config.media_url.as_deref(),
            Some("https://example.com/video.mp4")
        );
        assert_eq!(config.media_hash.as_deref(), Some("sha256:abc123"));
        assert_eq!(config.media_size, Some(1_048_576));
        assert_eq!(config.commands.len(), 4);
    }

    #[test]
    fn test_remote_config_deserialize_minimal() {
        let json = r"{}";
        let config: RemoteConfig = serde_json::from_str(json).expect("parse");
        assert!(config.media_url.is_none());
        assert!(config.media_hash.is_none());
        assert!(config.media_size.is_none());
        assert!(config.commands.is_empty());
    }

    #[test]
    fn test_remote_command_roundtrip() {
        let cmds = vec![
            RemoteCommand::KillScreensaver,
            RemoteCommand::ReloadConfig,
            RemoteCommand::Uninstall,
            RemoteCommand::UpdateConfig(serde_json::json!({"log_level": "debug"})),
        ];
        for cmd in &cmds {
            let json = serde_json::to_string(cmd).expect("serialize");
            let deser: RemoteCommand = serde_json::from_str(&json).expect("deserialize");
            // Verify basic structure matches.
            match (cmd, &deser) {
                (RemoteCommand::KillScreensaver, RemoteCommand::KillScreensaver)
                | (RemoteCommand::ReloadConfig, RemoteCommand::ReloadConfig)
                | (RemoteCommand::Uninstall, RemoteCommand::Uninstall)
                | (RemoteCommand::UpdateConfig(_), RemoteCommand::UpdateConfig(_)) => {}
                _ => panic!("mismatch: {cmd:?} vs {deser:?}"),
            }
        }
    }

    #[test]
    fn test_remote_config_serialize_roundtrip() {
        let config = RemoteConfig {
            media_url: Some("https://example.com/v.mp4".into()),
            media_hash: Some("sha256:deadbeef".into()),
            media_size: Some(42),
            commands: vec![RemoteCommand::ReloadConfig],
        };
        let json = serde_json::to_string(&config).expect("serialize");
        let deser: RemoteConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deser.media_url, config.media_url);
        assert_eq!(deser.media_hash, config.media_hash);
        assert_eq!(deser.media_size, config.media_size);
        assert_eq!(deser.commands.len(), 1);
    }

    #[test]
    fn test_http_metadata_client_new() {
        let _client = HttpMetadataClient::new();
    }

    #[tokio::test]
    async fn test_mock_metadata_client() {
        let mut mock = MockMetadataClient::new();
        mock.expect_fetch_remote_config().returning(|_url| {
            Box::pin(async {
                Ok(RemoteConfig {
                    media_url: Some("https://mock.example.com/v.mp4".into()),
                    media_hash: None,
                    media_size: Some(100),
                    commands: vec![],
                })
            })
        });

        let config = mock
            .fetch_remote_config("https://server.example.com")
            .await
            .expect("mock fetch");
        assert_eq!(
            config.media_url.as_deref(),
            Some("https://mock.example.com/v.mp4"),
        );
    }
}
