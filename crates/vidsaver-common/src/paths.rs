use std::io;
use std::path::{Path, PathBuf};

/// Well-known application directory name under `%APPDATA%`.
const APP_DIR_NAME: &str = "vidsaver";

/// Config file name within the config directory.
const CONFIG_FILE_NAME: &str = "config.json";

/// Database file name within the data directory.
const DB_FILE_NAME: &str = "vidsaver.db";

/// Well-known paths for `VidSaver` application data.
///
/// All paths live under `%APPDATA%/vidsaver/`. Directories are created
/// on first access via [`create_dir_all`](std::fs::create_dir_all).
///
/// # Examples
///
/// ```no_run
/// use vidsaver_common::AppPaths;
///
/// let paths = AppPaths::new().expect("APPDATA not set");
/// let logs = paths.logs_dir().expect("failed to create logs dir");
/// ```
#[derive(Debug, Clone)]
pub struct AppPaths {
    root: PathBuf,
}

impl AppPaths {
    /// Creates a new `AppPaths` rooted at `%APPDATA%/vidsaver/`.
    ///
    /// # Errors
    ///
    /// Returns an error if the `APPDATA` environment variable is not set.
    pub fn new() -> io::Result<Self> {
        let appdata = std::env::var("APPDATA").map_err(|_| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "APPDATA environment variable not set",
            )
        })?;
        Ok(Self {
            root: Path::new(&appdata).join(APP_DIR_NAME),
        })
    }

    /// Creates a new `AppPaths` rooted at a custom directory.
    ///
    /// Useful for testing without touching the real `%APPDATA%`.
    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    /// Returns the root application directory (`%APPDATA%/vidsaver/`).
    pub fn root_dir(&self) -> &Path {
        &self.root
    }

    /// Returns the config directory, creating it if necessary.
    ///
    /// # Errors
    ///
    /// Returns an error if directory creation fails.
    pub fn config_dir(&self) -> io::Result<PathBuf> {
        let dir = self.root.join("config");
        ensure_dir(&dir)?;
        Ok(dir)
    }

    /// Returns the path to `config.json`.
    ///
    /// # Errors
    ///
    /// Returns an error if the config directory cannot be created.
    pub fn config_json_path(&self) -> io::Result<PathBuf> {
        Ok(self.config_dir()?.join(CONFIG_FILE_NAME))
    }

    /// Returns the cache directory, creating it if necessary.
    ///
    /// # Errors
    ///
    /// Returns an error if directory creation fails.
    pub fn cache_dir(&self) -> io::Result<PathBuf> {
        let dir = self.root.join("cache");
        ensure_dir(&dir)?;
        Ok(dir)
    }

    /// Returns the logs directory, creating it if necessary.
    ///
    /// # Errors
    ///
    /// Returns an error if directory creation fails.
    pub fn logs_dir(&self) -> io::Result<PathBuf> {
        let dir = self.root.join("logs");
        ensure_dir(&dir)?;
        Ok(dir)
    }

    /// Returns the VLC portable directory, creating it if necessary.
    ///
    /// Used to store a portable VLC installation (`libvlc.dll`,
    /// `libvlccore.dll`, `plugins/`).
    ///
    /// # Errors
    ///
    /// Returns an error if directory creation fails.
    pub fn vlc_dir(&self) -> io::Result<PathBuf> {
        let dir = self.root.join("vlc");
        ensure_dir(&dir)?;
        Ok(dir)
    }

    /// Returns the path to the `SQLite` database file.
    ///
    /// The parent directory is created if necessary.
    ///
    /// # Errors
    ///
    /// Returns an error if directory creation fails.
    pub fn db_path(&self) -> io::Result<PathBuf> {
        let dir = self.root.join("data");
        ensure_dir(&dir)?;
        Ok(dir.join(DB_FILE_NAME))
    }
}

/// Creates a directory and all parents if they don't exist.
fn ensure_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;

    fn temp_paths() -> (tempfile::TempDir, AppPaths) {
        let tmp = tempfile::tempdir().expect("failed to create temp dir");
        let paths = AppPaths::with_root(tmp.path().join(APP_DIR_NAME));
        (tmp, paths)
    }

    #[test]
    fn test_root_dir_contains_app_name() {
        let (_tmp, paths) = temp_paths();
        let root = paths.root_dir();
        assert!(root.ends_with(APP_DIR_NAME));
    }

    #[test]
    fn test_config_dir_created_on_access() {
        let (_tmp, paths) = temp_paths();
        let dir = paths.config_dir().expect("config_dir failed");
        assert!(dir.is_dir());
        assert!(dir.ends_with("config"));
    }

    #[test]
    fn test_config_json_path() {
        let (_tmp, paths) = temp_paths();
        let path = paths.config_json_path().expect("config_json_path failed");
        assert!(path.ends_with("config.json"));
        // Parent directory should exist
        assert!(path.parent().expect("no parent").is_dir());
    }

    #[test]
    fn test_cache_dir_created_on_access() {
        let (_tmp, paths) = temp_paths();
        let dir = paths.cache_dir().expect("cache_dir failed");
        assert!(dir.is_dir());
        assert!(dir.ends_with("cache"));
    }

    #[test]
    fn test_logs_dir_created_on_access() {
        let (_tmp, paths) = temp_paths();
        let dir = paths.logs_dir().expect("logs_dir failed");
        assert!(dir.is_dir());
        assert!(dir.ends_with("logs"));
    }

    #[test]
    fn test_db_path_parent_created() {
        let (_tmp, paths) = temp_paths();
        let path = paths.db_path().expect("db_path failed");
        assert!(path.ends_with("vidsaver.db"));
        assert!(path.parent().expect("no parent").is_dir());
    }

    #[test]
    fn test_idempotent_dir_creation() {
        let (_tmp, paths) = temp_paths();
        // Call twice — second call should not fail.
        let dir1 = paths.logs_dir().expect("first call");
        let dir2 = paths.logs_dir().expect("second call");
        assert_eq!(dir1, dir2);
    }

    #[test]
    fn test_vlc_dir_created_on_access() {
        let (_tmp, paths) = temp_paths();
        let dir = paths.vlc_dir().expect("vlc_dir failed");
        assert!(dir.is_dir());
        assert!(dir.ends_with("vlc"));
    }

    #[test]
    fn test_all_dirs_are_under_root() {
        let (_tmp, paths) = temp_paths();
        let root = paths.root_dir().to_path_buf();

        let dirs = [
            paths.config_dir().expect("config"),
            paths.cache_dir().expect("cache"),
            paths.logs_dir().expect("logs"),
            paths.vlc_dir().expect("vlc"),
        ];
        for dir in &dirs {
            assert!(dir.starts_with(&root), "{dir:?} not under {root:?}");
        }

        let db = paths.db_path().expect("db");
        assert!(db.starts_with(&root), "{db:?} not under {root:?}");
    }

    #[test]
    fn test_with_root_uses_custom_directory() {
        let tmp = tempfile::tempdir().expect("failed to create temp dir");
        let custom = tmp.path().join("custom_root");
        let paths = AppPaths::with_root(custom.clone());
        assert_eq!(paths.root_dir(), custom);
    }

    #[test]
    fn test_new_reads_appdata() {
        // Only assert that new() succeeds when APPDATA is set (which it
        // always is on Windows). On CI/other platforms this may fail, so
        // we just check the root contains the app dir name.
        if std::env::var("APPDATA").is_ok() {
            let paths = AppPaths::new().expect("new failed with APPDATA set");
            assert!(paths.root_dir().ends_with(APP_DIR_NAME));
        }
    }

    #[test]
    fn test_ensure_dir_handles_already_existing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("existing");
        fs::create_dir_all(&dir).expect("pre-create");
        // Should not error when dir already exists.
        ensure_dir(&dir).expect("ensure_dir on existing dir");
    }
}
