//! Chunked HTTP downloader with resume and hash verification.
//!
//! Downloads a file in 1 MiB chunks using HTTP `Range` requests.
//! Progress is tracked in the [`DownloadDb`] so that interrupted
//! downloads can resume from the last recorded offset.

use std::path::Path;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tracing::{debug, info, warn};
use vidsaver_core::AppError;

use crate::db::DownloadDb;

/// 1 MiB chunk size for range requests.
const CHUNK_SIZE: u64 = 1024 * 1024;

/// Result of a completed download.
#[derive(Debug)]
pub struct DownloadResult {
    /// Final file path on disk.
    pub file_path: String,
    /// SHA-256 hex digest of the downloaded file.
    #[allow(dead_code)]
    pub sha256_hex: String,
    /// Total bytes written.
    pub total_bytes: u64,
}

/// Downloads a file in chunks, tracking progress in the database.
///
/// # Behaviour
///
/// 1. Sends a `HEAD` request to determine `Content-Length`.
/// 2. Creates or resumes a `DownloadDb` record for the URL.
/// 3. Downloads in 1 MiB chunks via `Range` headers.
/// 4. On completion, computes the SHA-256 hash and compares it to
///    `expected_hash` (if provided, in `sha256:<hex>` format).
///
/// # Errors
///
/// Returns an error if the HTTP request fails, the file cannot be
/// written, or the hash does not match.
pub async fn download_chunked(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_hash: Option<&str>,
    db: &DownloadDb,
) -> vidsaver_core::Result<DownloadResult> {
    // 1. HEAD to get content-length.
    let total_bytes = head_content_length(client, url).await?;
    info!(url, total_bytes, "starting chunked download");

    // 2. Upsert DB record.
    let (row_id, resume_offset) = upsert_download(db, url, expected_hash, total_bytes, dest)?;

    // 3. Open file for writing (append if resuming).
    let dest_str = dest.to_string_lossy();
    let mut file = open_or_create(dest, resume_offset).await?;

    // 4. Download chunks.
    let mut offset = resume_offset;
    while offset < total_bytes {
        let end = (offset + CHUNK_SIZE).min(total_bytes) - 1;
        let range = format!("bytes={offset}-{end}");
        debug!(range, "fetching chunk");

        let bytes = fetch_range(client, url, &range).await?;
        let len = bytes.len() as u64;

        file.write_all(&bytes)
            .await
            .map_err(|e| AppError::Download(format!("write error: {e}")))?;

        offset += len;
        db.update_progress(row_id, offset.try_into().unwrap_or(i64::MAX))?;
    }

    file.flush()
        .await
        .map_err(|e| AppError::Download(format!("flush error: {e}")))?;
    drop(file);

    // 5. Verify hash.
    let sha256_hex = compute_sha256(dest).await?;
    verify_hash(expected_hash, &sha256_hex)?;

    // 6. Mark complete.
    db.mark_complete(row_id, &dest_str)?;
    info!(url, sha256 = %sha256_hex, "download complete");

    Ok(DownloadResult {
        file_path: dest_str.into_owned(),
        sha256_hex,
        total_bytes: offset,
    })
}

/// Sends a HEAD request and returns the `Content-Length`.
async fn head_content_length(client: &reqwest::Client, url: &str) -> vidsaver_core::Result<u64> {
    let resp = client
        .head(url)
        .send()
        .await
        .map_err(|e| AppError::Download(format!("HEAD failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Download(format!(
            "HEAD returned {}",
            resp.status(),
        )));
    }

    resp.content_length()
        .ok_or_else(|| AppError::Download("server did not return Content-Length".into()))
}

/// Fetches a byte range from the URL.
async fn fetch_range(
    client: &reqwest::Client,
    url: &str,
    range: &str,
) -> vidsaver_core::Result<Vec<u8>> {
    let resp = client
        .get(url)
        .header(reqwest::header::RANGE, range)
        .send()
        .await
        .map_err(|e| AppError::Download(format!("range request failed: {e}")))?;

    let status = resp.status();
    if status != reqwest::StatusCode::PARTIAL_CONTENT && status != reqwest::StatusCode::OK {
        return Err(AppError::Download(format!(
            "range request returned {status}",
        )));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| AppError::Download(format!("chunk read error: {e}")))?;
    Ok(bytes.to_vec())
}

/// Creates or resumes a download record, returning `(row_id, resume_offset)`.
fn upsert_download(
    db: &DownloadDb,
    url: &str,
    expected_hash: Option<&str>,
    total_bytes: u64,
    dest: &Path,
) -> vidsaver_core::Result<(i64, u64)> {
    let total_i64: i64 = total_bytes.try_into().unwrap_or(i64::MAX);
    let dest_str = dest.to_string_lossy();

    if let Some(row) = db.get_by_url(url)? {
        let resume = u64::try_from(row.downloaded_bytes).unwrap_or(0);
        info!(url, resume_offset = resume, "resuming download");
        Ok((row.id, resume))
    } else {
        let id = db.insert_download(url, expected_hash, Some(total_i64), Some(&dest_str))?;
        Ok((id, 0))
    }
}

/// Opens a file for writing; seeks to `offset` for resume.
async fn open_or_create(dest: &Path, offset: u64) -> vidsaver_core::Result<tokio::fs::File> {
    let file = tokio::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dest)
        .await
        .map_err(|e| AppError::Download(format!("open file: {e}")))?;

    let mut file = file;
    if offset > 0 {
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(|e| AppError::Download(format!("seek error: {e}")))?;
    }

    Ok(file)
}

/// Computes the SHA-256 hex digest of a file.
async fn compute_sha256(path: &Path) -> vidsaver_core::Result<String> {
    let data = tokio::fs::read(path)
        .await
        .map_err(|e| AppError::Download(format!("read for hash: {e}")))?;

    let hash = Sha256::digest(&data);
    Ok(format!("{hash:x}"))
}

/// Verifies the computed hash against the expected one.
///
/// The expected format is `sha256:<hex>`. If `expected_hash` is
/// `None`, verification is skipped.
fn verify_hash(expected: Option<&str>, computed: &str) -> vidsaver_core::Result<()> {
    let Some(expected) = expected else {
        return Ok(());
    };

    let expected_hex = expected.strip_prefix("sha256:").unwrap_or(expected);

    if !expected_hex.eq_ignore_ascii_case(computed) {
        warn!(expected = expected_hex, computed, "hash mismatch",);
        return Err(AppError::Download(format!(
            "hash mismatch: expected {expected_hex}, got {computed}",
        )));
    }

    debug!("hash verified: {computed}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Unit tests for pure helpers ─────────────────────────────────

    #[test]
    fn test_verify_hash_matches() {
        let hash = "abcdef1234567890";
        verify_hash(Some("sha256:abcdef1234567890"), hash).expect("should match");
    }

    #[test]
    fn test_verify_hash_case_insensitive() {
        verify_hash(Some("sha256:ABCDEF"), "abcdef").expect("case-insensitive match");
    }

    #[test]
    fn test_verify_hash_mismatch() {
        let result = verify_hash(Some("sha256:aaa"), "bbb");
        assert!(result.is_err());
        let msg = result.expect_err("should be mismatch").to_string();
        assert!(msg.contains("hash mismatch"), "got: {msg}");
    }

    #[test]
    fn test_verify_hash_none_skips() {
        verify_hash(None, "anything").expect("None should skip");
    }

    #[test]
    fn test_verify_hash_no_prefix() {
        verify_hash(Some("deadbeef"), "deadbeef").expect("bare hex should match");
    }

    #[test]
    fn test_chunk_size_is_one_mib() {
        assert_eq!(CHUNK_SIZE, 1024 * 1024);
    }

    // ── Integration-style tests using a mock HTTP server ────────────

    #[tokio::test]
    async fn test_compute_sha256_known() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("hello.bin");
        tokio::fs::write(&path, b"hello world")
            .await
            .expect("write");

        let hash = compute_sha256(&path).await.expect("hash");
        // SHA-256 of "hello world"
        assert_eq!(
            hash,
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9",
        );
    }

    #[tokio::test]
    async fn test_open_or_create_new_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("new.bin");

        let mut file = open_or_create(&path, 0).await.expect("open");
        file.write_all(b"data").await.expect("write");
        file.flush().await.expect("flush");
        drop(file);

        let contents = tokio::fs::read(&path).await.expect("read");
        assert_eq!(contents, b"data");
    }

    #[tokio::test]
    async fn test_open_or_create_resume_offset() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("resume.bin");

        // Write initial data.
        tokio::fs::write(&path, b"AAAA").await.expect("write");

        // Open at offset 4 and append.
        let mut file = open_or_create(&path, 4).await.expect("open");
        file.write_all(b"BBBB").await.expect("write");
        file.flush().await.expect("flush");
        drop(file);

        let contents = tokio::fs::read(&path).await.expect("read");
        assert_eq!(contents, b"AAAABBBB");
    }

    #[test]
    fn test_upsert_download_new_record() {
        use crate::db::DownloadDb;

        let db = DownloadDb::open_memory().expect("db");
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("file.mp4");

        let (id, offset) = upsert_download(
            &db,
            "https://example.com/file.mp4",
            Some("sha256:abc"),
            1000,
            &dest,
        )
        .expect("upsert");

        assert!(id > 0);
        assert_eq!(offset, 0);
    }

    #[test]
    fn test_upsert_download_resume_existing() {
        use crate::db::DownloadDb;

        let db = DownloadDb::open_memory().expect("db");
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("file.mp4");

        // Insert and simulate partial progress.
        let first_id = db
            .insert_download(
                "https://example.com/file.mp4",
                Some("sha256:abc"),
                Some(1000),
                Some(&dest.to_string_lossy()),
            )
            .expect("insert");
        db.update_progress(first_id, 500).expect("progress");

        let (id, offset) = upsert_download(
            &db,
            "https://example.com/file.mp4",
            Some("sha256:abc"),
            1000,
            &dest,
        )
        .expect("upsert");

        assert_eq!(id, first_id);
        assert_eq!(offset, 500);
    }

    // ── Full lifecycle: start → interrupt → resume → complete → hash ──

    /// Tests the full download lifecycle: upsert → chunked write →
    /// hash verification, exercising the same code paths as
    /// `download_chunked` without requiring a real HTTP server.
    #[tokio::test]
    async fn test_download_lifecycle_upsert_write_verify() {
        use crate::db::DownloadDb;
        use sha2::{Digest, Sha256};

        let test_data: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
        let expected_hash = format!("sha256:{:x}", Sha256::digest(&test_data));

        let db = DownloadDb::open_memory().expect("db");
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("lifecycle.bin");
        let url = "https://example.com/lifecycle.bin";

        // Step 1: upsert creates a new record at offset 0.
        let (row_id, resume_offset) =
            upsert_download(&db, url, Some(&expected_hash), 4096, &dest).expect("upsert");
        assert_eq!(resume_offset, 0, "fresh download starts at 0");

        // Step 2: open file and write data in two chunks (simulating
        // the chunked download loop).
        let mut file = open_or_create(&dest, 0).await.expect("open");
        tokio::io::AsyncWriteExt::write_all(&mut file, &test_data[..2048])
            .await
            .expect("write chunk 1");
        db.update_progress(row_id, 2048).expect("progress 1");

        tokio::io::AsyncWriteExt::write_all(&mut file, &test_data[2048..])
            .await
            .expect("write chunk 2");
        db.update_progress(row_id, 4096).expect("progress 2");

        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .expect("flush");
        drop(file);

        // Step 3: compute hash and verify.
        let sha256_hex = compute_sha256(&dest).await.expect("hash");
        verify_hash(Some(&expected_hash), &sha256_hex).expect("verify");

        // Step 4: mark complete.
        db.mark_complete(row_id, &dest.to_string_lossy())
            .expect("complete");

        // Step 5: verify the DB row reflects completion.
        let row = db.get_by_url(url).expect("get").expect("row");
        assert_eq!(row.status, crate::db::DownloadStatus::Complete);
        assert_eq!(row.downloaded_bytes, 4096);

        // Step 6: verify file on disk matches input.
        let on_disk = tokio::fs::read(&dest).await.expect("read");
        assert_eq!(on_disk, test_data);
    }

    /// Tests the resume path: partial write → upsert resumes from last offset.
    #[tokio::test]
    async fn test_resume_offset_via_upsert() {
        use crate::db::DownloadDb;

        let db = DownloadDb::open_memory().expect("db");
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("resume.bin");

        // Step 1: Insert and update progress to 512 bytes.
        let url = "https://cdn.example.com/big.mp4";
        let id = db
            .insert_download(
                url,
                Some("sha256:abc"),
                Some(4096),
                Some(&dest.to_string_lossy()),
            )
            .expect("insert");
        db.update_progress(id, 512).expect("progress");

        // Write partial data to simulate interrupted download.
        let partial: Vec<u8> = (0..=255u8).cycle().take(512).collect();
        tokio::fs::write(&dest, &partial).await.expect("write");

        // Step 2: upsert should return resume_offset = 512.
        let (resume_id, resume_offset) =
            upsert_download(&db, url, Some("sha256:abc"), 4096, &dest).expect("upsert");
        assert_eq!(resume_id, id, "should resume same download row");
        assert_eq!(resume_offset, 512, "should resume from byte 512");

        // Step 3: open_or_create with offset should seek correctly.
        let mut file = open_or_create(&dest, resume_offset).await.expect("open");
        tokio::io::AsyncWriteExt::write_all(&mut file, b"RESUMED_DATA")
            .await
            .expect("write");
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .expect("flush");
        drop(file);

        let contents = tokio::fs::read(&dest).await.expect("read");
        assert_eq!(contents.len(), 512 + 12);
        assert_eq!(&contents[512..], b"RESUMED_DATA");
    }

    /// Tests hash verification catches mismatches.
    #[test]
    fn test_verify_hash_mismatch_is_descriptive() {
        let result = verify_hash(Some("sha256:expected_abc123"), "actual_def456");
        let err = result.expect_err("should be mismatch");
        let msg = err.to_string();
        assert!(msg.contains("hash mismatch"), "error type: {msg}");
        assert!(msg.contains("expected_abc123"), "missing expected: {msg}");
        assert!(msg.contains("actual_def456"), "missing actual: {msg}");
    }
}
