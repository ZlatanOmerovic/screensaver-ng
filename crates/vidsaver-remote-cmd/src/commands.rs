//! Command implementations for the remote control CLI.
//!
//! Each command corresponds to a CLI subcommand. Process discovery
//! uses `CreateToolhelp32Snapshot` and related Win32 APIs.

use std::path::PathBuf;
use std::time::Duration;

use tracing::{info, warn};
use vidsaver_common::ipc::{IpcSignal, signal_event};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    TerminateProcess, WaitForSingleObject,
};

/// Timeout before forcibly terminating the screensaver.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Names of screensaver executables to look for.
const SCR_NAMES: &[&str] = &["vidsaver.scr", "vidsaver.exe"];

// ── Public commands ─────────────────────────────────────────────

/// Sends a shutdown signal to the running screensaver.
///
/// If the process doesn't exit within 5 seconds, it is forcibly
/// terminated.
///
/// # Errors
///
/// Returns an error if the IPC signal fails or the process cannot
/// be terminated.
pub fn kill() -> anyhow::Result<()> {
    info!("sending shutdown signal");
    signal_event(IpcSignal::Shutdown)?;

    let Some(pid) = find_screensaver_pid() else {
        info!("no running screensaver process found");
        return Ok(());
    };

    info!(pid, "found screensaver process, waiting for exit");

    if wait_for_process_exit(pid, SHUTDOWN_TIMEOUT)? {
        info!(pid, "screensaver exited cleanly");
    } else {
        warn!(pid, "screensaver did not exit in time, terminating");
        terminate_process(pid)?;
        info!(pid, "process terminated");
    }

    Ok(())
}

/// Launches `vidsaver-installer.exe uninstall` and waits for it.
///
/// The installer may trigger UAC elevation on its own.
///
/// # Errors
///
/// Returns an error if the installer cannot be found or exits with
/// a non-zero status.
pub fn uninstall() -> anyhow::Result<()> {
    info!("launching installer for uninstall");
    let exe = sibling_exe("vidsaver-installer.exe")?;

    let status = std::process::Command::new(&exe).arg("uninstall").status()?;

    if status.success() {
        info!("uninstall completed successfully");
        Ok(())
    } else {
        anyhow::bail!("installer exited with {status}");
    }
}

/// Sends a `ReloadConfig` signal to the running screensaver.
///
/// # Errors
///
/// Returns an error if the IPC signal fails.
pub fn reload() -> anyhow::Result<()> {
    info!("sending reload-config signal");
    signal_event(IpcSignal::ReloadConfig)?;
    info!("reload signal sent");
    Ok(())
}

/// Launches `vidsaver-downloader.exe --now` and waits for it.
///
/// # Errors
///
/// Returns an error if the downloader cannot be found or exits with
/// a non-zero status.
pub fn poll_now() -> anyhow::Result<()> {
    info!("launching downloader with --now");
    let exe = sibling_exe("vidsaver-downloader.exe")?;

    let status = std::process::Command::new(&exe).arg("--now").status()?;

    if status.success() {
        info!("downloader completed successfully");
        Ok(())
    } else {
        anyhow::bail!("downloader exited with {status}");
    }
}

// ── Process discovery ───────────────────────────────────────────

/// Finds the PID of a running screensaver process.
///
/// Scans all processes for `vidsaver.scr` or `vidsaver.exe`.
#[allow(unsafe_code)]
fn find_screensaver_pid() -> Option<u32> {
    // SAFETY: `CreateToolhelp32Snapshot` with `TH32CS_SNAPPROCESS` is
    // always valid. Process ID 0 means snapshot all.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>()
            .try_into()
            .expect("PROCESSENTRY32W size fits u32"),
        ..Default::default()
    };

    // SAFETY: `entry` is initialized with correct `dwSize`.
    let ok = unsafe { Process32FirstW(snapshot, &raw mut entry) };
    if ok.is_err() {
        // SAFETY: closing a valid snapshot handle.
        unsafe {
            let _ = CloseHandle(snapshot);
        }
        return None;
    }

    let pid = scan_entries(snapshot, &mut entry);

    // SAFETY: closing a valid snapshot handle.
    unsafe {
        let _ = CloseHandle(snapshot);
    }

    pid
}

/// Iterates through process entries looking for a screensaver.
#[allow(unsafe_code)]
fn scan_entries(snapshot: HANDLE, entry: &mut PROCESSENTRY32W) -> Option<u32> {
    loop {
        let name = extract_exe_name(entry);
        if SCR_NAMES.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            return Some(entry.th32ProcessID);
        }
        // SAFETY: `entry` has correct `dwSize` and snapshot is valid.
        if unsafe { Process32NextW(snapshot, entry) }.is_err() {
            return None;
        }
    }
}

/// Extracts the executable name from a `PROCESSENTRY32W`.
fn extract_exe_name(entry: &PROCESSENTRY32W) -> String {
    let chars = &entry.szExeFile;
    let len = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..len])
}

/// Opens a process handle with the specified access and waits for
/// it to exit. Returns `true` if the process exited within the
/// timeout.
#[allow(unsafe_code)]
fn wait_for_process_exit(pid: u32, timeout: Duration) -> anyhow::Result<bool> {
    let millis: u32 = timeout.as_millis().try_into().unwrap_or(u32::MAX);

    // SAFETY: opens a process handle for synchronization.
    let handle =
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_INFORMATION, false, pid) }?;

    // SAFETY: handle is valid from `OpenProcess`.
    let result = unsafe { WaitForSingleObject(handle, millis) };

    // SAFETY: closing a valid process handle.
    unsafe {
        let _ = CloseHandle(handle);
    }

    match result {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        other => anyhow::bail!("WaitForSingleObject returned {other:?}"),
    }
}

/// Forcibly terminates a process.
#[allow(unsafe_code)]
fn terminate_process(pid: u32) -> anyhow::Result<()> {
    // SAFETY: opens a process handle for termination.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }?;

    // SAFETY: handle is valid from `OpenProcess`.
    let result = unsafe { TerminateProcess(handle, 1) };

    // SAFETY: closing a valid process handle.
    unsafe {
        let _ = CloseHandle(handle);
    }

    result?;
    Ok(())
}

// ── Helpers ─────────────────────────────────────────────────────

/// Returns the path to a sibling executable (same directory as the
/// current binary).
fn sibling_exe(name: &str) -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("current exe has no parent directory"))?;
    Ok(dir.join(name))
}

// ── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_exe_name_normal() {
        let mut entry = PROCESSENTRY32W::default();
        let name = "notepad.exe";
        for (i, c) in name.encode_utf16().enumerate() {
            entry.szExeFile[i] = c;
        }
        assert_eq!(extract_exe_name(&entry), "notepad.exe");
    }

    #[test]
    fn test_extract_exe_name_empty() {
        let entry = PROCESSENTRY32W::default();
        assert_eq!(extract_exe_name(&entry), "");
    }

    #[test]
    fn test_scr_names_match_case_insensitive() {
        let names = [
            "vidsaver.scr",
            "VIDSAVER.SCR",
            "VidSaver.exe",
            "VIDSAVER.EXE",
        ];
        for name in names {
            assert!(
                SCR_NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)),
                "should match: {name}",
            );
        }
    }

    #[test]
    fn test_scr_names_no_match_for_other() {
        let names = ["notepad.exe", "explorer.exe", "vidsaver-config.exe"];
        for name in names {
            assert!(
                !SCR_NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)),
                "should not match: {name}",
            );
        }
    }

    #[test]
    fn test_sibling_exe_path() {
        let path = sibling_exe("test.exe").expect("sibling");
        assert!(path.ends_with("test.exe"));
        // Parent should be the same directory as the current exe.
        let current_dir = std::env::current_exe()
            .expect("current_exe")
            .parent()
            .expect("parent")
            .to_path_buf();
        assert_eq!(path.parent().expect("parent"), current_dir);
    }

    #[test]
    fn test_find_screensaver_pid_smoke() {
        // Should not panic. May return None if screensaver isn't running.
        let _pid = find_screensaver_pid();
    }

    #[test]
    fn test_shutdown_timeout_is_five_seconds() {
        assert_eq!(SHUTDOWN_TIMEOUT, Duration::from_secs(5));
    }
}
