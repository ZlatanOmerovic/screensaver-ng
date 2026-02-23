//! `SQLite` database for download state and remote command tracking.
//!
//! Uses `pragma user_version` for schema migrations. The database file
//! lives at [`AppPaths::db_path()`](vidsaver_common::AppPaths::db_path).

use std::fmt;
use std::path::Path;

use rusqlite::{Connection, params};
use vidsaver_core::AppError;

/// Current schema version stored in `pragma user_version`.
const SCHEMA_VERSION: u32 = 1;

// ── Types ────────────────────────────────────────────────────────────

/// Download record status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadStatus {
    Pending,
    Downloading,
    Complete,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Downloading => "downloading",
            Self::Complete => "complete",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn from_str(s: &str) -> vidsaver_core::Result<Self> {
        match s {
            "pending" => Ok(Self::Pending),
            "downloading" => Ok(Self::Downloading),
            "complete" => Ok(Self::Complete),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(AppError::Download(format!(
                "unknown download status: {other}"
            ))),
        }
    }
}

impl fmt::Display for DownloadStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Remote command status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandStatus {
    Pending,
    Executed,
    Failed,
}

impl CommandStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Executed => "executed",
            Self::Failed => "failed",
        }
    }

    fn from_str(s: &str) -> vidsaver_core::Result<Self> {
        match s {
            "pending" => Ok(Self::Pending),
            "executed" => Ok(Self::Executed),
            "failed" => Ok(Self::Failed),
            other => Err(AppError::Download(format!(
                "unknown command status: {other}"
            ))),
        }
    }
}

impl fmt::Display for CommandStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A row from the `downloads` table.
#[derive(Debug, Clone)]
pub struct DownloadRow {
    pub id: i64,
    pub url: String,
    pub expected_hash: Option<String>,
    pub total_bytes: Option<i64>,
    pub downloaded_bytes: i64,
    pub status: DownloadStatus,
    pub file_path: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// A row from the `remote_commands` table.
#[derive(Debug, Clone)]
pub struct CommandRow {
    pub id: i64,
    pub command_type: String,
    pub payload_json: Option<String>,
    pub received_at: String,
    pub executed_at: Option<String>,
    pub status: CommandStatus,
}

// ── Database ─────────────────────────────────────────────────────────

/// Download database backed by `SQLite`.
///
/// Wraps a [`rusqlite::Connection`] with typed CRUD operations for
/// download tracking and remote command storage.
pub struct DownloadDb {
    conn: Connection,
}

impl DownloadDb {
    /// Opens (or creates) the database at the given path and runs
    /// migrations.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be opened or the schema
    /// migration fails.
    pub fn open(path: &Path) -> vidsaver_core::Result<Self> {
        let conn = Connection::open(path).map_err(map_sqlite)?;
        let db = Self { conn };
        db.configure_pragmas()?;
        db.migrate()?;
        Ok(db)
    }

    /// Opens the database at the default [`AppPaths::db_path()`](vidsaver_common::AppPaths::db_path)
    /// location.
    ///
    /// # Errors
    ///
    /// Returns an error if `%APPDATA%` is unset, the directory cannot
    /// be created, or the database cannot be opened.
    pub fn open_default() -> vidsaver_core::Result<Self> {
        let paths = vidsaver_common::AppPaths::new()?;
        let db_path = paths.db_path()?;
        Self::open(&db_path)
    }

    /// Opens an in-memory database (for testing).
    #[cfg(test)]
    pub(crate) fn open_memory() -> vidsaver_core::Result<Self> {
        let conn = Connection::open_in_memory().map_err(map_sqlite)?;
        let db = Self { conn };
        db.configure_pragmas()?;
        db.migrate()?;
        Ok(db)
    }

    fn configure_pragmas(&self) -> vidsaver_core::Result<()> {
        self.conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;\
                 PRAGMA busy_timeout = 5000;\
                 PRAGMA foreign_keys = ON;",
            )
            .map_err(map_sqlite)
    }

    fn migrate(&self) -> vidsaver_core::Result<()> {
        let version: u32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(map_sqlite)?;

        if version < 1 {
            self.conn
                .execute_batch(include_str!("schema_v1.sql"))
                .map_err(map_sqlite)?;
            self.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(map_sqlite)?;
        }

        Ok(())
    }

    // ── Download CRUD ────────────────────────────────────────────────

    /// Inserts a new download record. Returns the row id.
    ///
    /// # Errors
    ///
    /// Returns an error if the URL already exists or the insert fails.
    pub fn insert_download(
        &self,
        url: &str,
        expected_hash: Option<&str>,
        total_bytes: Option<i64>,
        file_path: Option<&str>,
    ) -> vidsaver_core::Result<i64> {
        let now = now_iso8601();
        self.conn
            .execute(
                "INSERT INTO downloads \
                 (url, expected_hash, total_bytes, file_path, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![url, expected_hash, total_bytes, file_path, now, now],
            )
            .map_err(map_sqlite)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Updates the byte progress of a download.
    ///
    /// # Errors
    ///
    /// Returns an error if the update fails.
    pub fn update_progress(&self, id: i64, downloaded_bytes: i64) -> vidsaver_core::Result<()> {
        self.conn
            .execute(
                "UPDATE downloads \
                 SET downloaded_bytes = ?1, status = 'downloading', updated_at = ?2 \
                 WHERE id = ?3",
                params![downloaded_bytes, now_iso8601(), id],
            )
            .map_err(map_sqlite)?;
        Ok(())
    }

    /// Returns all downloads with `pending` or `downloading` status.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub fn get_pending(&self) -> vidsaver_core::Result<Vec<DownloadRow>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, url, expected_hash, total_bytes, downloaded_bytes, \
                 status, file_path, error_message, created_at, updated_at \
                 FROM downloads WHERE status IN ('pending', 'downloading') \
                 ORDER BY id",
            )
            .map_err(map_sqlite)?;

        let rows = stmt
            .query_map([], row_to_download)
            .map_err(map_sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite)?;

        Ok(rows)
    }

    /// Looks up a download by URL.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails. Returns `Ok(None)` if not
    /// found.
    pub fn get_by_url(&self, url: &str) -> vidsaver_core::Result<Option<DownloadRow>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, url, expected_hash, total_bytes, downloaded_bytes, \
                 status, file_path, error_message, created_at, updated_at \
                 FROM downloads WHERE url = ?1",
            )
            .map_err(map_sqlite)?;

        let mut rows = stmt
            .query_map(params![url], row_to_download)
            .map_err(map_sqlite)?;

        match rows.next() {
            Some(row) => Ok(Some(row.map_err(map_sqlite)?)),
            None => Ok(None),
        }
    }

    /// Marks a download as complete, recording the final file path.
    ///
    /// # Errors
    ///
    /// Returns an error if the update fails.
    pub fn mark_complete(&self, id: i64, file_path: &str) -> vidsaver_core::Result<()> {
        self.conn
            .execute(
                "UPDATE downloads \
                 SET status = 'complete', file_path = ?1, updated_at = ?2 \
                 WHERE id = ?3",
                params![file_path, now_iso8601(), id],
            )
            .map_err(map_sqlite)?;
        Ok(())
    }

    /// Marks a download as failed with an error message.
    ///
    /// # Errors
    ///
    /// Returns an error if the update fails.
    pub fn mark_failed(&self, id: i64, error_message: &str) -> vidsaver_core::Result<()> {
        self.conn
            .execute(
                "UPDATE downloads \
                 SET status = 'failed', error_message = ?1, updated_at = ?2 \
                 WHERE id = ?3",
                params![error_message, now_iso8601(), id],
            )
            .map_err(map_sqlite)?;
        Ok(())
    }

    /// Deletes a download record by id.
    ///
    /// # Errors
    ///
    /// Returns an error if the delete fails.
    pub fn delete_download(&self, id: i64) -> vidsaver_core::Result<()> {
        self.conn
            .execute("DELETE FROM downloads WHERE id = ?1", params![id])
            .map_err(map_sqlite)?;
        Ok(())
    }

    // ── Remote Command CRUD ──────────────────────────────────────────

    /// Inserts a new remote command. Returns the row id.
    ///
    /// # Errors
    ///
    /// Returns an error if the insert fails.
    pub fn insert_command(
        &self,
        command_type: &str,
        payload_json: Option<&str>,
    ) -> vidsaver_core::Result<i64> {
        self.conn
            .execute(
                "INSERT INTO remote_commands \
                 (command_type, payload_json, received_at) \
                 VALUES (?1, ?2, ?3)",
                params![command_type, payload_json, now_iso8601()],
            )
            .map_err(map_sqlite)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Returns all commands with `pending` status.
    ///
    /// # Errors
    ///
    /// Returns an error if the query fails.
    pub fn get_pending_commands(&self) -> vidsaver_core::Result<Vec<CommandRow>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, command_type, payload_json, received_at, \
                 executed_at, status \
                 FROM remote_commands WHERE status = 'pending' \
                 ORDER BY id",
            )
            .map_err(map_sqlite)?;

        let rows = stmt
            .query_map([], row_to_command)
            .map_err(map_sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite)?;

        Ok(rows)
    }

    /// Marks a command as executed or failed.
    ///
    /// # Errors
    ///
    /// Returns an error if the update fails.
    pub fn mark_executed(&self, id: i64, status: CommandStatus) -> vidsaver_core::Result<()> {
        self.conn
            .execute(
                "UPDATE remote_commands \
                 SET status = ?1, executed_at = ?2 \
                 WHERE id = ?3",
                params![status.as_str(), now_iso8601(), id],
            )
            .map_err(map_sqlite)?;
        Ok(())
    }

    /// Returns the schema version stored in `pragma user_version`.
    ///
    /// # Errors
    ///
    /// Returns an error if the pragma query fails.
    pub fn schema_version(&self) -> vidsaver_core::Result<u32> {
        self.conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(map_sqlite)
    }
}

// ── Helpers ──────────────────────────────────────────────────────────

/// Maps a `rusqlite::Error` to `AppError::Download`.
// Reason: used as `.map_err(map_sqlite)` which requires `FnOnce(E) -> F`.
#[allow(clippy::needless_pass_by_value)]
fn map_sqlite(e: rusqlite::Error) -> AppError {
    AppError::Download(format!("sqlite: {e}"))
}

/// Returns the current UTC time as an ISO 8601 string.
///
/// Uses `SystemTime` to avoid adding a `chrono` dependency.
fn now_iso8601() -> String {
    use std::time::SystemTime;

    let duration = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = duration.as_secs();

    // Manual UTC breakdown — no leap seconds, no TZ.
    let days = secs / 86400;
    let time_of_day = secs % 86400;
    let hours = time_of_day / 3600;
    let minutes = (time_of_day % 3600) / 60;
    let seconds = time_of_day % 60;

    // Days since epoch → year/month/day (Gregorian).
    let (year, month, day) = days_to_ymd(days);

    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}Z")
}

/// Converts days since Unix epoch to (year, month, day).
fn days_to_ymd(days: u64) -> (u64, u64, u64) {
    // Algorithm from <https://howardhinnant.github.io/date_algorithms.html>
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// Maps a `rusqlite::Row` to a `DownloadRow`.
///
/// Column order must match the SELECT in queries.
fn row_to_download(row: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadRow> {
    let status_str: String = row.get(5)?;
    let status = DownloadStatus::from_str(&status_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(DownloadRow {
        id: row.get(0)?,
        url: row.get(1)?,
        expected_hash: row.get(2)?,
        total_bytes: row.get(3)?,
        downloaded_bytes: row.get(4)?,
        status,
        file_path: row.get(6)?,
        error_message: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

/// Maps a `rusqlite::Row` to a `CommandRow`.
fn row_to_command(row: &rusqlite::Row<'_>) -> rusqlite::Result<CommandRow> {
    let status_str: String = row.get(5)?;
    let status = CommandStatus::from_str(&status_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(CommandRow {
        id: row.get(0)?,
        command_type: row.get(1)?,
        payload_json: row.get(2)?,
        received_at: row.get(3)?,
        executed_at: row.get(4)?,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::thread;

    fn test_db() -> DownloadDb {
        DownloadDb::open_memory().expect("open_memory failed")
    }

    // ── Schema ───────────────────────────────────────────────────────

    #[test]
    fn test_schema_version_is_set() {
        let db = test_db();
        assert_eq!(db.schema_version().expect("version"), SCHEMA_VERSION);
    }

    #[test]
    fn test_migrate_is_idempotent() {
        let db = test_db();
        db.migrate().expect("second migrate should succeed");
        assert_eq!(db.schema_version().expect("version"), SCHEMA_VERSION);
    }

    // ── Download CRUD ────────────────────────────────────────────────

    #[test]
    fn test_insert_download_returns_id() {
        let db = test_db();
        let id = db
            .insert_download("https://example.com/a.mp4", None, Some(1000), None)
            .expect("insert");
        assert!(id > 0);
    }

    #[test]
    fn test_insert_download_duplicate_url_fails() {
        let db = test_db();
        db.insert_download("https://example.com/dup.mp4", None, None, None)
            .expect("first insert");
        let result = db.insert_download("https://example.com/dup.mp4", None, None, None);
        assert!(result.is_err(), "duplicate URL should fail");
    }

    #[test]
    fn test_get_by_url_found() {
        let db = test_db();
        db.insert_download(
            "https://example.com/find.mp4",
            Some("abc123"),
            Some(500),
            None,
        )
        .expect("insert");
        let row = db
            .get_by_url("https://example.com/find.mp4")
            .expect("query")
            .expect("should be found");
        assert_eq!(row.url, "https://example.com/find.mp4");
        assert_eq!(row.expected_hash.as_deref(), Some("abc123"));
        assert_eq!(row.total_bytes, Some(500));
        assert_eq!(row.downloaded_bytes, 0);
        assert_eq!(row.status, DownloadStatus::Pending);
    }

    #[test]
    fn test_get_by_url_not_found() {
        let db = test_db();
        let row = db
            .get_by_url("https://example.com/missing.mp4")
            .expect("query");
        assert!(row.is_none());
    }

    #[test]
    fn test_get_pending_returns_pending_and_downloading() {
        let db = test_db();
        let id1 = db
            .insert_download("https://example.com/p1.mp4", None, Some(100), None)
            .expect("insert p1");
        let _id2 = db
            .insert_download("https://example.com/p2.mp4", None, Some(200), None)
            .expect("insert p2");

        // Move first to downloading.
        db.update_progress(id1, 50).expect("update_progress");

        let pending = db.get_pending().expect("get_pending");
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].status, DownloadStatus::Downloading);
        assert_eq!(pending[1].status, DownloadStatus::Pending);
    }

    #[test]
    fn test_get_pending_excludes_complete_and_failed() {
        let db = test_db();
        let id1 = db
            .insert_download("https://example.com/c.mp4", None, None, None)
            .expect("insert");
        let id2 = db
            .insert_download("https://example.com/f.mp4", None, None, None)
            .expect("insert");
        let _id3 = db
            .insert_download("https://example.com/p.mp4", None, None, None)
            .expect("insert");

        db.mark_complete(id1, r"C:\cache\c.mp4").expect("complete");
        db.mark_failed(id2, "network error").expect("failed");

        let pending = db.get_pending().expect("get_pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].url, "https://example.com/p.mp4");
    }

    #[test]
    fn test_update_progress() {
        let db = test_db();
        let id = db
            .insert_download("https://example.com/prog.mp4", None, Some(1000), None)
            .expect("insert");

        db.update_progress(id, 500).expect("update 500");
        let row = db
            .get_by_url("https://example.com/prog.mp4")
            .expect("query")
            .expect("found");
        assert_eq!(row.downloaded_bytes, 500);
        assert_eq!(row.status, DownloadStatus::Downloading);

        db.update_progress(id, 1000).expect("update 1000");
        let row = db
            .get_by_url("https://example.com/prog.mp4")
            .expect("query")
            .expect("found");
        assert_eq!(row.downloaded_bytes, 1000);
    }

    #[test]
    fn test_mark_complete() {
        let db = test_db();
        let id = db
            .insert_download("https://example.com/mc.mp4", None, Some(100), None)
            .expect("insert");

        db.mark_complete(id, r"C:\cache\mc.mp4").expect("complete");
        let row = db
            .get_by_url("https://example.com/mc.mp4")
            .expect("query")
            .expect("found");
        assert_eq!(row.status, DownloadStatus::Complete);
        assert_eq!(row.file_path.as_deref(), Some(r"C:\cache\mc.mp4"));
    }

    #[test]
    fn test_mark_failed() {
        let db = test_db();
        let id = db
            .insert_download("https://example.com/mf.mp4", None, None, None)
            .expect("insert");

        db.mark_failed(id, "timeout").expect("failed");
        let row = db
            .get_by_url("https://example.com/mf.mp4")
            .expect("query")
            .expect("found");
        assert_eq!(row.status, DownloadStatus::Failed);
        assert_eq!(row.error_message.as_deref(), Some("timeout"));
    }

    #[test]
    fn test_delete_download() {
        let db = test_db();
        let id = db
            .insert_download("https://example.com/del.mp4", None, None, None)
            .expect("insert");

        db.delete_download(id).expect("delete");
        let row = db.get_by_url("https://example.com/del.mp4").expect("query");
        assert!(row.is_none(), "should be deleted");
    }

    #[test]
    fn test_delete_nonexistent_is_ok() {
        let db = test_db();
        db.delete_download(999)
            .expect("delete nonexistent should not error");
    }

    // ── Resume scenario ──────────────────────────────────────────────

    #[test]
    fn test_resume_interrupted_download() {
        let db = test_db();
        let id = db
            .insert_download(
                "https://example.com/resume.mp4",
                Some("sha256:abc"),
                Some(10_000),
                Some(r"C:\cache\resume.mp4"),
            )
            .expect("insert");

        // Simulate partial download.
        db.update_progress(id, 4000).expect("progress 4000");

        // "Process restarts" — query pending downloads.
        let pending = db.get_pending().expect("pending");
        assert_eq!(pending.len(), 1);
        let row = &pending[0];
        assert_eq!(row.downloaded_bytes, 4000);
        assert_eq!(row.total_bytes, Some(10_000));
        assert_eq!(row.status, DownloadStatus::Downloading);

        // Resume from 4000.
        db.update_progress(id, 8000).expect("progress 8000");
        db.update_progress(id, 10_000).expect("progress 10000");
        db.mark_complete(id, r"C:\cache\resume.mp4")
            .expect("complete");

        let row = db
            .get_by_url("https://example.com/resume.mp4")
            .expect("query")
            .expect("found");
        assert_eq!(row.status, DownloadStatus::Complete);
        assert_eq!(row.downloaded_bytes, 10_000);
    }

    // ── Integrity / constraints ──────────────────────────────────────

    #[test]
    fn test_status_check_constraint_via_raw_sql() {
        let db = test_db();
        let result = db.conn.execute(
            "INSERT INTO downloads \
             (url, status, created_at, updated_at) \
             VALUES ('http://x', 'bogus', '2025-01-01', '2025-01-01')",
            [],
        );
        assert!(result.is_err(), "bogus status should violate CHECK");
    }

    #[test]
    fn test_command_status_check_constraint_via_raw_sql() {
        let db = test_db();
        let result = db.conn.execute(
            "INSERT INTO remote_commands \
             (command_type, status, received_at) \
             VALUES ('kill', 'bogus', '2025-01-01')",
            [],
        );
        assert!(result.is_err(), "bogus status should violate CHECK");
    }

    #[test]
    fn test_timestamps_are_populated() {
        let db = test_db();
        let id = db
            .insert_download("https://example.com/ts.mp4", None, None, None)
            .expect("insert");
        let row = db
            .get_by_url("https://example.com/ts.mp4")
            .expect("query")
            .expect("found");

        assert!(!row.created_at.is_empty(), "created_at should be set");
        assert!(!row.updated_at.is_empty(), "updated_at should be set");
        assert!(
            row.created_at.contains('T'),
            "should be ISO 8601: {}",
            row.created_at,
        );

        // After update, updated_at should change (or at least be set).
        db.update_progress(id, 1).expect("progress");
        let row2 = db
            .get_by_url("https://example.com/ts.mp4")
            .expect("query")
            .expect("found");
        assert!(!row2.updated_at.is_empty());
    }

    // ── Remote Command CRUD ──────────────────────────────────────────

    #[test]
    fn test_insert_command() {
        let db = test_db();
        let id = db
            .insert_command("kill_screensaver", None)
            .expect("insert cmd");
        assert!(id > 0);
    }

    #[test]
    fn test_insert_command_with_payload() {
        let db = test_db();
        let payload = r#"{"url":"https://example.com/new.mp4"}"#;
        let id = db
            .insert_command("update_media", Some(payload))
            .expect("insert");
        assert!(id > 0);

        let cmds = db.get_pending_commands().expect("pending");
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].payload_json.as_deref(), Some(payload));
    }

    #[test]
    fn test_get_pending_commands() {
        let db = test_db();
        db.insert_command("reload_config", None).expect("insert 1");
        db.insert_command("poll_now", None).expect("insert 2");

        let cmds = db.get_pending_commands().expect("pending");
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].command_type, "reload_config");
        assert_eq!(cmds[1].command_type, "poll_now");
        assert_eq!(cmds[0].status, CommandStatus::Pending);
    }

    #[test]
    fn test_mark_executed() {
        let db = test_db();
        let id = db.insert_command("kill", None).expect("insert");

        db.mark_executed(id, CommandStatus::Executed)
            .expect("mark executed");

        let cmds = db.get_pending_commands().expect("pending");
        assert!(cmds.is_empty(), "executed command should not be pending");
    }

    #[test]
    fn test_mark_command_failed() {
        let db = test_db();
        let id = db.insert_command("uninstall", None).expect("insert");

        db.mark_executed(id, CommandStatus::Failed)
            .expect("mark failed");

        let cmds = db.get_pending_commands().expect("pending");
        assert!(cmds.is_empty(), "failed command should not be pending");
    }

    #[test]
    fn test_command_lifecycle() {
        let db = test_db();

        // Insert three commands.
        let id1 = db.insert_command("reload_config", None).expect("c1");
        let id2 = db.insert_command("poll_now", None).expect("c2");
        let id3 = db
            .insert_command("update_media", Some(r#"{"path":"x"}"#))
            .expect("c3");

        // All pending.
        assert_eq!(db.get_pending_commands().expect("p").len(), 3);

        // Execute first, fail second.
        db.mark_executed(id1, CommandStatus::Executed).expect("e1");
        db.mark_executed(id2, CommandStatus::Failed).expect("e2");

        // Only third remains pending.
        let pending = db.get_pending_commands().expect("p");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, id3);

        // Execute third.
        db.mark_executed(id3, CommandStatus::Executed).expect("e3");
        assert!(db.get_pending_commands().expect("p").is_empty());
    }

    // ── Concurrent access ────────────────────────────────────────────

    #[test]
    fn test_concurrent_file_access() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("concurrent.db");

        // Create the DB and insert a record.
        let db1 = DownloadDb::open(&db_path).expect("open db1");
        let id = db1
            .insert_download("https://example.com/conc.mp4", None, Some(1000), None)
            .expect("insert");

        // Open a second connection to the same file.
        let db2 = DownloadDb::open(&db_path).expect("open db2");

        // db2 can see the row.
        let row = db2
            .get_by_url("https://example.com/conc.mp4")
            .expect("query db2")
            .expect("found in db2");
        assert_eq!(row.id, id);

        // db2 updates progress.
        db2.update_progress(id, 500).expect("db2 update");

        // db1 can see the updated progress.
        let row = db1
            .get_by_url("https://example.com/conc.mp4")
            .expect("query db1")
            .expect("found in db1");
        assert_eq!(row.downloaded_bytes, 500);
    }

    #[test]
    fn test_concurrent_writes_from_threads() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("threads.db");

        // Initialize schema, then close.
        {
            let _db = DownloadDb::open(&db_path).expect("init");
        }

        let path1 = db_path.clone();
        let path2 = db_path.clone();

        let t1 = thread::spawn(move || {
            let db = DownloadDb::open(&path1).expect("t1 open");
            for i in 0..10 {
                let url = format!("https://t1.example.com/{i}.mp4");
                db.insert_download(&url, None, None, None)
                    .expect("t1 insert");
            }
        });

        let t2 = thread::spawn(move || {
            let db = DownloadDb::open(&path2).expect("t2 open");
            for i in 0..10 {
                let url = format!("https://t2.example.com/{i}.mp4");
                db.insert_download(&url, None, None, None)
                    .expect("t2 insert");
            }
        });

        t1.join().expect("t1 join");
        t2.join().expect("t2 join");

        // Verify all 20 rows exist.
        let db = DownloadDb::open(&db_path).expect("verify open");
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM downloads", [], |row| row.get(0))
            .expect("count");
        assert_eq!(count, 20);
    }

    // ── File-based open ──────────────────────────────────────────────

    #[test]
    fn test_open_creates_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("new.db");
        assert!(!db_path.exists());

        let _db = DownloadDb::open(&db_path).expect("open");
        assert!(db_path.exists());
    }

    #[test]
    fn test_open_existing_preserves_data() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db_path = tmp.path().join("persist.db");

        {
            let db = DownloadDb::open(&db_path).expect("open 1");
            db.insert_download("https://example.com/persist.mp4", None, None, None)
                .expect("insert");
        }

        {
            let db = DownloadDb::open(&db_path).expect("open 2");
            let row = db
                .get_by_url("https://example.com/persist.mp4")
                .expect("query")
                .expect("should persist");
            assert_eq!(row.url, "https://example.com/persist.mp4");
        }
    }

    // ── Status enum helpers ──────────────────────────────────────────

    #[test]
    fn test_download_status_roundtrip() {
        let statuses = [
            DownloadStatus::Pending,
            DownloadStatus::Downloading,
            DownloadStatus::Complete,
            DownloadStatus::Failed,
            DownloadStatus::Cancelled,
        ];
        for s in statuses {
            let parsed = DownloadStatus::from_str(s.as_str()).expect("parse");
            assert_eq!(parsed, s);
        }
    }

    #[test]
    fn test_command_status_roundtrip() {
        let statuses = [
            CommandStatus::Pending,
            CommandStatus::Executed,
            CommandStatus::Failed,
        ];
        for s in statuses {
            let parsed = CommandStatus::from_str(s.as_str()).expect("parse");
            assert_eq!(parsed, s);
        }
    }

    #[test]
    fn test_download_status_display() {
        assert_eq!(DownloadStatus::Pending.to_string(), "pending");
        assert_eq!(DownloadStatus::Downloading.to_string(), "downloading");
        assert_eq!(DownloadStatus::Complete.to_string(), "complete");
        assert_eq!(DownloadStatus::Failed.to_string(), "failed");
        assert_eq!(DownloadStatus::Cancelled.to_string(), "cancelled");
    }

    #[test]
    fn test_command_status_display() {
        assert_eq!(CommandStatus::Pending.to_string(), "pending");
        assert_eq!(CommandStatus::Executed.to_string(), "executed");
        assert_eq!(CommandStatus::Failed.to_string(), "failed");
    }

    #[test]
    fn test_download_status_invalid() {
        assert!(DownloadStatus::from_str("bogus").is_err());
    }

    #[test]
    fn test_command_status_invalid() {
        assert!(CommandStatus::from_str("bogus").is_err());
    }

    // ── Timestamp helper ─────────────────────────────────────────────

    #[test]
    fn test_now_iso8601_format() {
        let ts = now_iso8601();
        assert!(ts.contains('T'), "missing T separator: {ts}");
        assert!(ts.ends_with('Z'), "missing Z suffix: {ts}");
        assert_eq!(ts.len(), 20, "unexpected length: {ts}");
    }

    #[test]
    fn test_days_to_ymd_epoch() {
        let (y, m, d) = days_to_ymd(0);
        assert_eq!((y, m, d), (1970, 1, 1));
    }

    #[test]
    fn test_days_to_ymd_known_date() {
        // 2025-01-01 is day 20089 since epoch.
        let (y, m, d) = days_to_ymd(20089);
        assert_eq!((y, m, d), (2025, 1, 1));
    }
}
