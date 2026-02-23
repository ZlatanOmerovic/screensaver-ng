//! Symlink management for installing/uninstalling `vidsaver.scr` in
//! `System32`.
//!
//! The screensaver must live in `%SystemRoot%\System32\` for Windows to
//! list it in the screensaver settings dialog. We create a symlink
//! rather than copying the file so that updates to the build output are
//! reflected without re-installing.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// File name of the screensaver in `System32`.
const SCR_FILE_NAME: &str = "vidsaver.scr";

/// Returns the target path for the `.scr` symlink in `System32`.
///
/// # Errors
///
/// Returns an error if `%SystemRoot%` is not set.
pub fn system32_scr_path() -> Result<PathBuf> {
    let system_root = std::env::var("SystemRoot")
        .context("%SystemRoot% environment variable not set")?;
    Ok(Path::new(&system_root)
        .join("System32")
        .join(SCR_FILE_NAME))
}

/// Creates a symlink in `System32` pointing to `source`.
///
/// Removes any existing file or symlink at the target path first.
/// Verifies the symlink was created correctly by reading it back.
///
/// # Errors
///
/// Returns an error if `source` doesn't exist, the symlink cannot be
/// created (usually means no admin rights), or verification fails.
pub fn create_scr_symlink(source: &Path) -> Result<()> {
    let source = source
        .canonicalize()
        .with_context(|| format!("source path does not exist: {}", source.display()))?;
    let target = system32_scr_path()?;

    // Remove existing file/symlink if present.
    if target.exists() || target.symlink_metadata().is_ok() {
        fs::remove_file(&target)
            .with_context(|| format!("failed to remove existing {}", target.display()))?;
    }

    std::os::windows::fs::symlink_file(&source, &target).with_context(|| {
        format!(
            "failed to create symlink {} -> {}",
            target.display(),
            source.display(),
        )
    })?;

    // Verify the symlink points where we expect.
    let link_target = fs::read_link(&target)
        .with_context(|| format!("failed to verify symlink at {}", target.display()))?;
    if link_target != source {
        bail!(
            "symlink verification failed: expected {}, got {}",
            source.display(),
            link_target.display(),
        );
    }

    Ok(())
}

/// Removes the `.scr` symlink from `System32` if it exists.
///
/// Does nothing if the file doesn't exist. Only removes symlinks,
/// not regular files, to avoid accidentally deleting a manually
/// placed screensaver.
///
/// # Errors
///
/// Returns an error if the file exists but cannot be removed.
pub fn remove_scr_symlink() -> Result<()> {
    let target = system32_scr_path()?;

    match target.symlink_metadata() {
        Ok(meta) => {
            if !meta.is_symlink() {
                bail!(
                    "{} exists but is not a symlink — refusing to remove",
                    target.display(),
                );
            }
            fs::remove_file(&target)
                .with_context(|| format!("failed to remove {}", target.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Nothing to remove.
        }
        Err(e) => {
            return Err(e)
                .with_context(|| format!("failed to check {}", target.display()));
        }
    }

    Ok(())
}

/// Returns `true` if the `.scr` symlink exists in `System32`.
pub fn is_symlink_installed() -> bool {
    system32_scr_path()
        .ok()
        .and_then(|p| p.symlink_metadata().ok())
        .is_some_and(|m| m.is_symlink())
}

/// Returns the path the current symlink points to, if installed.
///
/// # Errors
///
/// Returns an error if the path cannot be resolved.
pub fn symlink_target() -> Result<Option<PathBuf>> {
    let target = system32_scr_path()?;
    match fs::read_link(&target) {
        Ok(path) => Ok(Some(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| {
            format!("failed to read symlink at {}", target.display())
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system32_scr_path_contains_system32() {
        let path = system32_scr_path().expect("SystemRoot should be set");
        let path_str = path.to_string_lossy().to_lowercase();
        assert!(
            path_str.contains("system32"),
            "expected System32 in path: {path_str}",
        );
        assert!(
            path_str.ends_with("vidsaver.scr"),
            "expected vidsaver.scr suffix: {path_str}",
        );
    }

    #[test]
    fn test_scr_file_name_constant() {
        assert_eq!(SCR_FILE_NAME, "vidsaver.scr");
    }
}
