//! VLC detection, download, and extraction.
//!
//! Detects whether `libvlc.dll` is available and, if not, downloads a
//! portable VLC zip from `VideoLAN` and extracts the required files to
//! `%APPDATA%/vidsaver/vlc/`.

use std::io::{self, Read, Seek};
use std::path::Path;

use anyhow::{Context, Result};
use tracing::info;

/// VLC version to download when not detected locally.
const VLC_VERSION: &str = "3.0.21";

/// URL for the VLC portable 64-bit zip archive.
const VLC_ZIP_URL: &str = "https://get.videolan.org/vlc/3.0.21/win64/vlc-3.0.21-win64.zip";

/// Name of the primary VLC shared library.
const VLC_DLL_NAME: &str = "libvlc.dll";

/// Name of the VLC core shared library.
const VLC_CORE_DLL_NAME: &str = "libvlccore.dll";

/// Top-level directory inside the VLC zip archive.
const VLC_ZIP_PREFIX: &str = "vlc-3.0.21/";

/// Checks whether `libvlc.dll` is reachable.
///
/// Search order:
/// 1. Config `vlc_path` (if provided and directory has the DLL).
/// 2. Standard VLC install in `Program Files\VideoLAN\VLC`.
pub fn detect_vlc(config_vlc_path: Option<&str>) -> bool {
    if let Some(dir) = config_vlc_path {
        let p = Path::new(dir).join(VLC_DLL_NAME);
        if p.exists() {
            info!(dir, "VLC detected via config vlc_path");
            return true;
        }
    }

    for dir in program_files_vlc_dirs() {
        if Path::new(&dir).join(VLC_DLL_NAME).exists() {
            info!(dir, "VLC detected in Program Files");
            return true;
        }
    }

    false
}

/// Returns `true` if a directory contains both required VLC libraries.
pub fn vlc_dir_has_required_files(dir: &Path) -> bool {
    dir.join(VLC_DLL_NAME).exists() && dir.join(VLC_CORE_DLL_NAME).exists()
}

/// Downloads the VLC portable zip and extracts required files.
///
/// Extracts `libvlc.dll`, `libvlccore.dll`, and the `plugins/`
/// directory to `dest_dir`. The zip's top-level `vlc-{version}/`
/// prefix is stripped during extraction.
///
/// # Errors
///
/// Returns an error if the download, temp file, or extraction fails.
#[allow(clippy::print_stdout)]
pub fn download_and_extract_vlc(dest_dir: &Path) -> Result<()> {
    println!("Downloading VLC {VLC_VERSION} portable...");
    println!("  URL: {VLC_ZIP_URL}");

    let response = reqwest::blocking::get(VLC_ZIP_URL).context("failed to download VLC zip")?;

    let status = response.status();
    if !status.is_success() {
        anyhow::bail!("VLC download failed with HTTP {status}");
    }

    let bytes = response.bytes().context("failed to read VLC zip body")?;
    println!("  Downloaded {} bytes", bytes.len());

    // Write to a temporary file so `zip::ZipArchive` can seek.
    let mut tmp = tempfile::tempfile().context("failed to create temp file")?;
    io::copy(&mut bytes.as_ref(), &mut tmp)?;
    tmp.seek(io::SeekFrom::Start(0))?;

    extract_vlc_files(&mut tmp, dest_dir)?;

    println!("VLC extracted to {}", dest_dir.display());
    Ok(())
}

/// Extracts VLC files from a zip archive into `dest_dir`.
///
/// Only extracts files we need: `libvlc.dll`, `libvlccore.dll`, and
/// everything under `plugins/`. Strips the archive's top-level
/// `vlc-{version}/` prefix.
fn extract_vlc_files<R: Read + Seek>(reader: R, dest_dir: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(reader).context("failed to open VLC zip archive")?;

    let mut extracted = 0_u32;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).context("failed to read zip entry")?;

        let full_name = entry.name().to_owned();

        // Strip the top-level vlc-{version}/ prefix.
        let Some(relative) = full_name.strip_prefix(VLC_ZIP_PREFIX) else {
            continue;
        };

        // Only extract what we need.
        if !should_extract(relative) {
            continue;
        }

        let dest_path = dest_dir.join(relative);

        if entry.is_dir() {
            std::fs::create_dir_all(&dest_path)
                .with_context(|| format!("mkdir {}", dest_path.display()))?;
        } else {
            if let Some(parent) = dest_path.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("mkdir {}", parent.display()))?;
            }
            let mut out = std::fs::File::create(&dest_path)
                .with_context(|| format!("create {}", dest_path.display()))?;
            io::copy(&mut entry, &mut out)
                .with_context(|| format!("extract {}", dest_path.display()))?;
            extracted += 1;
        }
    }

    info!(extracted, "VLC files extracted");
    Ok(())
}

/// Returns `true` if a relative path should be extracted.
///
/// We only need `libvlc.dll`, `libvlccore.dll`, and `plugins/**`.
fn should_extract(relative: &str) -> bool {
    if relative.is_empty() {
        return false;
    }
    matches!(relative, "libvlc.dll" | "libvlccore.dll")
        || relative.starts_with("plugins/")
        || relative.starts_with("plugins\\")
}

/// Returns standard VLC installation directories.
fn program_files_vlc_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        dirs.push(format!("{pf}\\VideoLAN\\VLC"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles(x86)") {
        dirs.push(format!("{pf}\\VideoLAN\\VLC"));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vlc_dir_check_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert!(!vlc_dir_has_required_files(tmp.path()));
    }

    #[test]
    fn test_vlc_dir_check_partial() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join("libvlc.dll"), b"fake").expect("write");
        // Missing libvlccore.dll
        assert!(!vlc_dir_has_required_files(tmp.path()));
    }

    #[test]
    fn test_vlc_dir_check_complete() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join("libvlc.dll"), b"fake").expect("write");
        std::fs::write(tmp.path().join("libvlccore.dll"), b"fake").expect("write");
        assert!(vlc_dir_has_required_files(tmp.path()));
    }

    #[test]
    fn test_detect_vlc_with_none_does_not_panic() {
        // With None config path, detection depends on Program Files.
        // We can't control that, but it should not panic.
        let _result = detect_vlc(None);
    }

    #[test]
    fn test_detect_vlc_with_valid_config_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().to_str().expect("utf8");
        // Create fake DLL — detect_vlc checks config path first.
        std::fs::write(tmp.path().join("libvlc.dll"), b"fake").expect("write");
        assert!(detect_vlc(Some(dir)));
    }

    #[test]
    fn test_detect_vlc_config_path_without_dll() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().to_str().expect("utf8");
        // Empty dir — config path check should fail (may still find
        // system VLC in Program Files, so we only assert no panic).
        let _result = detect_vlc(Some(dir));
    }

    #[test]
    fn test_should_extract_dll() {
        assert!(should_extract("libvlc.dll"));
        assert!(should_extract("libvlccore.dll"));
    }

    #[test]
    fn test_should_extract_plugins() {
        assert!(should_extract("plugins/"));
        assert!(should_extract("plugins/codec/libavcodec_plugin.dll"));
    }

    #[test]
    fn test_should_not_extract_other() {
        assert!(!should_extract("vlc.exe"));
        assert!(!should_extract("README.txt"));
        assert!(!should_extract("lua/"));
        assert!(!should_extract(""));
    }

    #[test]
    fn test_vlc_zip_prefix_matches_version() {
        assert_eq!(VLC_ZIP_PREFIX, format!("vlc-{VLC_VERSION}/"));
    }

    #[test]
    fn test_vlc_zip_url_contains_version() {
        assert!(VLC_ZIP_URL.contains(VLC_VERSION));
    }

    #[test]
    fn test_extract_vlc_from_synthetic_zip() {
        use std::io::Write;

        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("vlc_out");
        std::fs::create_dir_all(&dest).expect("mkdir");

        // Build a synthetic zip with the expected prefix.
        let mut buf = io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let options = zip::write::SimpleFileOptions::default();

            zip.start_file(format!("{VLC_ZIP_PREFIX}libvlc.dll"), options)
                .expect("start_file");
            zip.write_all(b"fake vlc dll").expect("write");

            zip.start_file(format!("{VLC_ZIP_PREFIX}libvlccore.dll"), options)
                .expect("start_file");
            zip.write_all(b"fake core dll").expect("write");

            zip.start_file(format!("{VLC_ZIP_PREFIX}plugins/codec/test.dll"), options)
                .expect("start_file");
            zip.write_all(b"fake plugin").expect("write");

            // This should NOT be extracted.
            zip.start_file(format!("{VLC_ZIP_PREFIX}vlc.exe"), options)
                .expect("start_file");
            zip.write_all(b"should be skipped").expect("write");

            zip.finish().expect("finish zip");
        }

        buf.set_position(0);
        extract_vlc_files(buf, &dest).expect("extract");

        assert!(dest.join("libvlc.dll").exists());
        assert!(dest.join("libvlccore.dll").exists());
        assert!(dest.join("plugins/codec/test.dll").exists());
        assert!(!dest.join("vlc.exe").exists());
    }
}
