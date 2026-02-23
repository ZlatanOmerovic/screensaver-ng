//! `VidSaver` background download service.
//!
//! One-shot process designed to be launched by Task Scheduler. Fetches
//! remote configuration, downloads new media if the URL has changed,
//! and stores/executes remote commands.

mod chunked;
mod client;
// Reason: db exposes a full CRUD API; the binary only uses a subset.
#[allow(dead_code)]
mod db;

use std::path::PathBuf;

use clap::Parser;
use tracing::{error, info, warn};
use vidsaver_common::AppPaths;
use vidsaver_core::config::Config;

use client::{HttpMetadataClient, MetadataClient, RemoteCommand, RemoteConfig};
use db::DownloadDb;

/// Named mutex for single-instance enforcement.
const MUTEX_NAME: &str = "Downloader";

/// CLI for the download service.
#[derive(Parser, Debug)]
#[command(about = "VidSaver background download service")]
struct Cli {
    /// Skip poll interval; execute immediately (used by
    /// `vidsaver-remote-cmd` to trigger an on-demand poll).
    #[arg(long)]
    now: bool,
}

fn main() {
    let cli = Cli::parse();

    // 1. Load config.
    let (config, source) = Config::load().unwrap_or_else(|e| {
        eprintln!("failed to load config: {e}");
        std::process::exit(1);
    });

    // 2. Init logging (file only, no console).
    if let Err(e) = vidsaver_core::logging::init_logging(&config.log_level, false) {
        eprintln!("failed to init logging: {e}");
    }

    info!(
        config_source = %source,
        now = cli.now,
        "vidsaver-downloader starting",
    );

    // 3. Single-instance check.
    let _mutex = match vidsaver_common::ipc::try_acquire_instance(MUTEX_NAME) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            info!("another downloader instance is running, exiting");
            return;
        }
        Err(e) => {
            error!("failed to acquire mutex: {e}");
            return;
        }
    };

    // 4. Build a single-threaded tokio runtime.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    rt.block_on(run(&config));

    info!("vidsaver-downloader finished");
}

/// Top-level async entry point for production.
async fn run(config: &Config) {
    let Some(server_url) = &config.remote_server_url else {
        info!("no remote_server_url configured, nothing to do");
        return;
    };

    let http_client = HttpMetadataClient::new();

    let db = match DownloadDb::open_default() {
        Ok(db) => db,
        Err(e) => {
            error!("failed to open database: {e}");
            return;
        }
    };

    run_with_client(&http_client, &db, config, server_url).await;
}

/// Core logic, extracted for testability with a mock [`MetadataClient`].
async fn run_with_client(
    client: &impl MetadataClient,
    db: &DownloadDb,
    config: &Config,
    server_url: &str,
) {
    // 1. Fetch remote config.
    let remote = match client.fetch_remote_config(server_url).await {
        Ok(r) => {
            info!("fetched remote config from {server_url}");
            r
        }
        Err(e) => {
            warn!("failed to fetch remote config: {e}");
            return;
        }
    };

    // 2. Handle media download if the URL changed.
    if let Some(url) = &remote.media_url {
        handle_media(url, &remote, db, config).await;
    }

    // 3. Handle remote commands.
    handle_commands(&remote.commands, db, config);
}

/// Downloads new media if the URL differs from the current config.
async fn handle_media(url: &str, remote: &RemoteConfig, db: &DownloadDb, config: &Config) {
    let current_path = config.media_source.path().to_string_lossy();
    if let Some(row) = db.get_by_url(url).unwrap_or(None) {
        if row.status == db::DownloadStatus::Complete {
            info!(url, "media already downloaded, skipping");
            return;
        }
    } else if url == current_path.as_ref() {
        info!(url, "media URL matches current config, skipping");
        return;
    }

    let dest = match resolve_dest(url) {
        Ok(p) => p,
        Err(e) => {
            error!("failed to resolve download destination: {e}");
            return;
        }
    };

    let http_client = reqwest::Client::new();
    match chunked::download_chunked(&http_client, url, &dest, remote.media_hash.as_deref(), db)
        .await
    {
        Ok(result) => {
            info!(
                url,
                path = %result.file_path,
                bytes = result.total_bytes,
                "media download complete",
            );
        }
        Err(e) => {
            warn!(url, "media download failed: {e}");
        }
    }
}

/// Resolves the download destination path in the cache directory.
fn resolve_dest(url: &str) -> vidsaver_core::Result<PathBuf> {
    let paths = AppPaths::new()
        .map_err(|e| vidsaver_core::AppError::Download(format!("app paths: {e}")))?;
    let cache = paths
        .cache_dir()
        .map_err(|e| vidsaver_core::AppError::Download(format!("cache dir: {e}")))?;

    // Extract filename from URL, falling back to a hash-based name.
    let filename = url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty() && s.contains('.'))
        .unwrap_or("download.bin");

    Ok(cache.join(filename))
}

/// Processes remote commands: executes `UpdateConfig` directly, stores
/// others in the database for `vidsaver-remote-cmd` to handle.
fn handle_commands(commands: &[RemoteCommand], db: &DownloadDb, config: &Config) {
    for cmd in commands {
        match cmd {
            RemoteCommand::UpdateConfig(value) => {
                execute_update_config(value, config);
            }
            other => {
                store_command(other, db);
            }
        }
    }
}

/// Applies an `UpdateConfig` command by merging the JSON and saving.
fn execute_update_config(value: &serde_json::Value, config: &Config) {
    info!("executing UpdateConfig command");

    // Serialize the current config, merge the update, deserialize back.
    let mut base = match serde_json::to_value(config) {
        Ok(v) => v,
        Err(e) => {
            error!("failed to serialize current config: {e}");
            return;
        }
    };

    merge_json(&mut base, value);

    let updated: Config = match serde_json::from_value(base) {
        Ok(c) => c,
        Err(e) => {
            error!("UpdateConfig produced invalid config: {e}");
            return;
        }
    };

    if let Err(e) = updated.save() {
        error!("failed to save updated config: {e}");
    } else {
        info!("config updated and saved");
    }
}

/// Recursively merges `patch` into `base` (JSON Merge Patch style).
fn merge_json(base: &mut serde_json::Value, patch: &serde_json::Value) {
    if let (Some(base_obj), Some(patch_obj)) = (base.as_object_mut(), patch.as_object()) {
        for (key, value) in patch_obj {
            let entry = base_obj
                .entry(key.clone())
                .or_insert(serde_json::Value::Null);
            merge_json(entry, value);
        }
    } else {
        *base = patch.clone();
    }
}

/// Stores a non-`UpdateConfig` command in the database for later
/// processing by `vidsaver-remote-cmd`.
fn store_command(cmd: &RemoteCommand, db: &DownloadDb) {
    let (cmd_type, payload) = match cmd {
        RemoteCommand::KillScreensaver => ("KillScreensaver", None),
        RemoteCommand::Uninstall => ("Uninstall", None),
        RemoteCommand::ReloadConfig => ("ReloadConfig", None),
        RemoteCommand::UpdateConfig(_) => return,
    };

    info!(cmd_type, "storing remote command");
    match db.insert_command(cmd_type, payload) {
        Ok(id) => info!(cmd_type, id, "command stored"),
        Err(e) => error!(cmd_type, "failed to store command: {e}"),
    }
}

// ── Tests ────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use client::MockMetadataClient;
    use vidsaver_core::config::Config;
    use vidsaver_core::media::{LoopMode, MediaSource};

    fn test_config(server_url: &str) -> Config {
        Config {
            remote_server_url: Some(server_url.into()),
            media_source: MediaSource::Video {
                path: PathBuf::from(r"C:\media\old.mp4"),
                loop_mode: LoopMode::Infinite,
                mute: true,
            },
            ..Config::default()
        }
    }

    fn mock_returning(remote: RemoteConfig) -> MockMetadataClient {
        let mut mock = MockMetadataClient::new();
        mock.expect_fetch_remote_config().returning(move |_| {
            let r = remote.clone();
            Box::pin(async move { Ok(r) })
        });
        mock
    }

    fn mock_failing() -> MockMetadataClient {
        let mut mock = MockMetadataClient::new();
        mock.expect_fetch_remote_config().returning(|_| {
            Box::pin(async {
                Err(vidsaver_core::AppError::Download(
                    "connection refused".into(),
                ))
            })
        });
        mock
    }

    // ── CLI parsing ─────────────────────────────────────────────────

    #[test]
    fn test_cli_parse_default() {
        let cli = Cli::parse_from(["vidsaver-downloader"]);
        assert!(!cli.now);
    }

    #[test]
    fn test_cli_parse_now() {
        let cli = Cli::parse_from(["vidsaver-downloader", "--now"]);
        assert!(cli.now);
    }

    // ── merge_json ──────────────────────────────────────────────────

    #[test]
    fn test_merge_json_adds_key() {
        let mut base = serde_json::json!({"a": 1});
        merge_json(&mut base, &serde_json::json!({"b": 2}));
        assert_eq!(base, serde_json::json!({"a": 1, "b": 2}));
    }

    #[test]
    fn test_merge_json_overwrites_key() {
        let mut base = serde_json::json!({"a": 1});
        merge_json(&mut base, &serde_json::json!({"a": 99}));
        assert_eq!(base, serde_json::json!({"a": 99}));
    }

    #[test]
    fn test_merge_json_nested() {
        let mut base = serde_json::json!({"a": {"x": 1, "y": 2}});
        merge_json(&mut base, &serde_json::json!({"a": {"y": 99, "z": 3}}));
        assert_eq!(base, serde_json::json!({"a": {"x": 1, "y": 99, "z": 3}}));
    }

    #[test]
    fn test_merge_json_replaces_non_object() {
        let mut base = serde_json::json!(42);
        merge_json(&mut base, &serde_json::json!("hello"));
        assert_eq!(base, serde_json::json!("hello"));
    }

    // ── resolve_dest ────────────────────────────────────────────────

    #[test]
    fn test_resolve_dest_extracts_filename() {
        let dest = resolve_dest("https://cdn.example.com/media/video.mp4").expect("resolve");
        assert!(
            dest.file_name().is_some_and(|n| n == "video.mp4"),
            "got: {dest:?}",
        );
    }

    #[test]
    fn test_resolve_dest_fallback_for_bare_url() {
        let dest = resolve_dest("https://cdn.example.com/").expect("resolve");
        assert!(
            dest.file_name().is_some_and(|n| n == "download.bin"),
            "got: {dest:?}",
        );
    }

    // ── store_command ───────────────────────────────────────────────

    #[test]
    fn test_store_command_kill() {
        let db = DownloadDb::open_memory().expect("db");
        store_command(&RemoteCommand::KillScreensaver, &db);
        let cmds = db.get_pending_commands().expect("pending");
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].command_type, "KillScreensaver");
    }

    #[test]
    fn test_store_command_uninstall() {
        let db = DownloadDb::open_memory().expect("db");
        store_command(&RemoteCommand::Uninstall, &db);
        let cmds = db.get_pending_commands().expect("pending");
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].command_type, "Uninstall");
    }

    #[test]
    fn test_store_command_reload() {
        let db = DownloadDb::open_memory().expect("db");
        store_command(&RemoteCommand::ReloadConfig, &db);
        let cmds = db.get_pending_commands().expect("pending");
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].command_type, "ReloadConfig");
    }

    // ── handle_commands ─────────────────────────────────────────────

    #[test]
    fn test_handle_commands_stores_non_update() {
        let db = DownloadDb::open_memory().expect("db");
        let config = Config::default();
        let commands = vec![RemoteCommand::KillScreensaver, RemoteCommand::ReloadConfig];

        handle_commands(&commands, &db, &config);

        let cmds = db.get_pending_commands().expect("pending");
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].command_type, "KillScreensaver");
        assert_eq!(cmds[1].command_type, "ReloadConfig");
    }

    // ── run_with_client (full flow) ─────────────────────────────────

    #[tokio::test]
    async fn test_run_no_media_no_commands() {
        let remote = RemoteConfig {
            media_url: None,
            media_hash: None,
            media_size: None,
            commands: vec![],
        };
        let mock = mock_returning(remote);
        let db = DownloadDb::open_memory().expect("db");
        let config = test_config("https://server.test");

        run_with_client(&mock, &db, &config, "https://server.test").await;

        // DB should be empty — no downloads, no commands.
        assert!(db.get_pending().expect("pending downloads").is_empty());
        assert!(db.get_pending_commands().expect("pending cmds").is_empty());
    }

    #[tokio::test]
    async fn test_run_with_commands_stored_in_db() {
        let remote = RemoteConfig {
            media_url: None,
            media_hash: None,
            media_size: None,
            commands: vec![
                RemoteCommand::KillScreensaver,
                RemoteCommand::Uninstall,
                RemoteCommand::ReloadConfig,
            ],
        };
        let mock = mock_returning(remote);
        let db = DownloadDb::open_memory().expect("db");
        let config = test_config("https://server.test");

        run_with_client(&mock, &db, &config, "https://server.test").await;

        let cmds = db.get_pending_commands().expect("pending cmds");
        assert_eq!(cmds.len(), 3);
        assert_eq!(cmds[0].command_type, "KillScreensaver");
        assert_eq!(cmds[1].command_type, "Uninstall");
        assert_eq!(cmds[2].command_type, "ReloadConfig");
    }

    #[tokio::test]
    async fn test_run_network_error_is_non_fatal() {
        let mock = mock_failing();
        let db = DownloadDb::open_memory().expect("db");
        let config = test_config("https://server.test");

        // Should NOT panic — network errors are logged and exit cleanly.
        run_with_client(&mock, &db, &config, "https://server.test").await;

        assert!(db.get_pending().expect("pending").is_empty());
        assert!(db.get_pending_commands().expect("cmds").is_empty());
    }

    #[tokio::test]
    async fn test_run_media_url_same_as_config_skips() {
        let remote = RemoteConfig {
            media_url: Some(r"C:\media\old.mp4".into()),
            media_hash: None,
            media_size: None,
            commands: vec![],
        };
        let mock = mock_returning(remote);
        let db = DownloadDb::open_memory().expect("db");
        let config = test_config("https://server.test");

        run_with_client(&mock, &db, &config, "https://server.test").await;

        // No download started because URL matches current config path.
        assert!(db.get_pending().expect("pending").is_empty());
    }

    #[tokio::test]
    async fn test_run_already_complete_skips() {
        let url = "https://cdn.example.com/new.mp4";
        let remote = RemoteConfig {
            media_url: Some(url.into()),
            media_hash: None,
            media_size: None,
            commands: vec![],
        };
        let mock = mock_returning(remote);
        let db = DownloadDb::open_memory().expect("db");
        let config = test_config("https://server.test");

        // Pre-populate a completed download for this URL.
        let id = db
            .insert_download(url, None, Some(100), Some(r"C:\cache\new.mp4"))
            .expect("insert");
        db.mark_complete(id, r"C:\cache\new.mp4").expect("complete");

        run_with_client(&mock, &db, &config, "https://server.test").await;

        // Download was already complete — no new pending downloads.
        assert!(db.get_pending().expect("pending").is_empty());
    }
}
