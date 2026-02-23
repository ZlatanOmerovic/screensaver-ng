//! Task Scheduler management for the `VidSaver` download service.
//!
//! Creates a daily scheduled task that runs `vidsaver-downloader.exe`
//! at a configurable polling interval. Uses the Windows COM Task
//! Scheduler 2.0 API via the `windows` crate.

use std::path::Path;

use anyhow::{Context, Result};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::TaskScheduler::{
    IActionCollection, IDailyTrigger, IExecAction, ITaskFolder, ITaskService,
    TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
    TASK_RUNLEVEL_LUA, TASK_TRIGGER_DAILY, TaskScheduler,
};
use windows::core::{BSTR, Interface, VARIANT};

/// Task name registered in the Windows Task Scheduler root folder.
const TASK_NAME: &str = "VidSaver Media Downloader";

/// Folder path in the Task Scheduler namespace (root).
const TASK_FOLDER: &str = "\\";

/// Fixed start boundary for the daily trigger (midnight Jan 1 2025).
const START_BOUNDARY: &str = "2025-01-01T00:00:00";

/// RAII guard for COM initialization/teardown.
///
/// Calls `CoInitializeEx` on creation and `CoUninitialize` on drop.
struct ComGuard;

impl ComGuard {
    fn new() -> Result<Self> {
        // SAFETY: `CoInitializeEx` initializes COM on the current thread.
        // We pass `None` for the reserved parameter.
        #[allow(unsafe_code)]
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .context("CoInitializeEx failed")?;
        }
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: Balanced with `CoInitializeEx` in `new`.
        #[allow(unsafe_code)]
        unsafe {
            CoUninitialize();
        }
    }
}

/// Connects to the local Task Scheduler service and returns the root
/// folder.
///
/// # Safety Contract
///
/// COM must be initialized before calling this function.
fn connect_task_service() -> Result<(ITaskService, ITaskFolder)> {
    // SAFETY: COM is initialized by the caller. `TaskScheduler` is the
    // standard CLSID for the Task Scheduler 2.0 service.
    #[allow(unsafe_code)]
    let service: ITaskService = unsafe {
        CoCreateInstance(&TaskScheduler, None, CLSCTX_ALL)
            .context("CoCreateInstance(TaskScheduler) failed")?
    };

    // SAFETY: Connecting to the local machine with default credentials.
    #[allow(unsafe_code)]
    unsafe {
        service
            .Connect(
                &VARIANT::default(),
                &VARIANT::default(),
                &VARIANT::default(),
                &VARIANT::default(),
            )
            .context("ITaskService::Connect failed")?;
    }

    // SAFETY: Retrieving the root task folder.
    #[allow(unsafe_code)]
    let folder: ITaskFolder = unsafe {
        service
            .GetFolder(&BSTR::from(TASK_FOLDER))
            .context("ITaskService::GetFolder failed")?
    };

    Ok((service, folder))
}

/// Creates (or updates) the scheduled task for `vidsaver-downloader`.
///
/// The task runs daily with a repetition interval derived from
/// `poll_interval_secs`. For example, 3600 seconds produces a
/// repetition interval of `PT1H` repeating over `P1D`.
///
/// # Errors
///
/// Returns an error if COM initialization fails, the Task Scheduler
/// service is unavailable, or task registration fails.
pub fn create_task(downloader_path: &Path, poll_interval_secs: u64) -> Result<()> {
    let _com = ComGuard::new()?;
    let (service, folder) = connect_task_service()?;

    let interval_iso = format_iso8601_duration(poll_interval_secs);
    let exe_path = downloader_path
        .to_str()
        .context("downloader path is not valid UTF-8")?;

    // SAFETY: All COM calls below operate on interfaces obtained from
    // the connected task service. Each call is individually safe given
    // COM is initialized and the service is connected.
    #[allow(unsafe_code)]
    unsafe {
        let task_def = service.NewTask(0).context("NewTask failed")?;

        // Registration info.
        let reg_info = task_def
            .RegistrationInfo()
            .context("RegistrationInfo failed")?;
        reg_info
            .SetDescription(&BSTR::from(
                "Polls remote server for VidSaver media updates",
            ))
            .context("SetDescription failed")?;
        reg_info
            .SetAuthor(&BSTR::from("VidSaver"))
            .context("SetAuthor failed")?;

        // Principal: run as current user, standard (non-elevated).
        let principal = task_def.Principal().context("Principal failed")?;
        principal
            .SetRunLevel(TASK_RUNLEVEL_LUA)
            .context("SetRunLevel failed")?;
        principal
            .SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)
            .context("SetLogonType failed")?;

        // Settings.
        let settings = task_def.Settings().context("Settings failed")?;
        settings
            .SetDisallowStartIfOnBatteries(VARIANT_BOOL::from(false))
            .context("SetDisallowStartIfOnBatteries failed")?;
        settings
            .SetStopIfGoingOnBatteries(VARIANT_BOOL::from(false))
            .context("SetStopIfGoingOnBatteries failed")?;
        settings
            .SetStartWhenAvailable(VARIANT_BOOL::from(true))
            .context("SetStartWhenAvailable failed")?;
        settings
            .SetExecutionTimeLimit(&BSTR::from("PT0S"))
            .context("SetExecutionTimeLimit failed")?;
        settings
            .SetAllowHardTerminate(VARIANT_BOOL::from(true))
            .context("SetAllowHardTerminate failed")?;

        // Daily trigger with repetition pattern.
        let triggers = task_def.Triggers().context("Triggers failed")?;
        let trigger = triggers
            .Create(TASK_TRIGGER_DAILY)
            .context("Create trigger failed")?;
        let daily: IDailyTrigger = trigger.cast().context("cast to IDailyTrigger")?;
        daily
            .SetDaysInterval(1)
            .context("SetDaysInterval failed")?;
        daily
            .SetStartBoundary(&BSTR::from(START_BOUNDARY))
            .context("SetStartBoundary failed")?;
        daily
            .SetEnabled(VARIANT_BOOL::from(true))
            .context("SetEnabled failed")?;

        let repetition = daily.Repetition().context("Repetition failed")?;
        repetition
            .SetInterval(&BSTR::from(interval_iso.as_str()))
            .context("SetInterval failed")?;
        repetition
            .SetDuration(&BSTR::from("P1D"))
            .context("SetDuration failed")?;
        repetition
            .SetStopAtDurationEnd(VARIANT_BOOL::from(false))
            .context("SetStopAtDurationEnd failed")?;

        // Exec action.
        let actions: IActionCollection =
            task_def.Actions().context("Actions failed")?;
        let action = actions
            .Create(TASK_ACTION_EXEC)
            .context("Create action failed")?;
        let exec: IExecAction = action.cast().context("cast to IExecAction")?;
        exec.SetPath(&BSTR::from(exe_path))
            .context("SetPath failed")?;

        // Register.
        folder
            .RegisterTaskDefinition(
                &BSTR::from(TASK_NAME),
                &task_def,
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::default(),
                &VARIANT::default(),
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::default(),
            )
            .context("RegisterTaskDefinition failed")?;
    }

    Ok(())
}

/// Deletes the scheduled task if it exists.
///
/// Silently succeeds if the task is not found (HRESULT `0x80070002`).
///
/// # Errors
///
/// Returns an error if COM initialization fails or deletion fails for
/// a reason other than "not found".
pub fn delete_task() -> Result<()> {
    let _com = ComGuard::new()?;
    let (_service, folder) = connect_task_service()?;

    // SAFETY: Deleting a task by name from the root folder.
    #[allow(unsafe_code)]
    match unsafe { folder.DeleteTask(&BSTR::from(TASK_NAME), 0) } {
        Ok(()) => Ok(()),
        Err(e) => {
            // 0x80070002 = ERROR_FILE_NOT_FOUND — task doesn't exist.
            let not_found: i32 = 0x8007_0002u32 as i32;
            if e.code().0 == not_found {
                Ok(())
            } else {
                Err(e).context("DeleteTask failed")
            }
        }
    }
}

/// Returns `true` if the scheduled task exists in the root folder.
pub fn is_task_installed() -> bool {
    let Ok(_com) = ComGuard::new() else {
        return false;
    };
    let Ok((_service, folder)) = connect_task_service() else {
        return false;
    };

    // SAFETY: Reading a task by name. No mutation.
    #[allow(unsafe_code)]
    unsafe { folder.GetTask(&BSTR::from(TASK_NAME)) }.is_ok()
}

/// Formats a duration in seconds as an ISO 8601 duration string.
///
/// Produces the most natural unit: hours if evenly divisible, then
/// minutes, otherwise seconds.
///
/// # Examples
///
/// ```ignore
/// assert_eq!(format_iso8601_duration(3600), "PT1H");
/// assert_eq!(format_iso8601_duration(1800), "PT30M");
/// assert_eq!(format_iso8601_duration(90), "PT90S");
/// ```
pub fn format_iso8601_duration(secs: u64) -> String {
    if secs == 0 {
        return "PT0S".to_owned();
    }
    if secs % 3600 == 0 {
        return format!("PT{}H", secs / 3600);
    }
    if secs % 60 == 0 {
        return format!("PT{}M", secs / 60);
    }
    format!("PT{secs}S")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_iso8601_duration_zero() {
        assert_eq!(format_iso8601_duration(0), "PT0S");
    }

    #[test]
    fn test_format_iso8601_duration_seconds() {
        assert_eq!(format_iso8601_duration(45), "PT45S");
        assert_eq!(format_iso8601_duration(90), "PT90S");
    }

    #[test]
    fn test_format_iso8601_duration_minutes() {
        assert_eq!(format_iso8601_duration(60), "PT1M");
        assert_eq!(format_iso8601_duration(1800), "PT30M");
        assert_eq!(format_iso8601_duration(300), "PT5M");
    }

    #[test]
    fn test_format_iso8601_duration_hours() {
        assert_eq!(format_iso8601_duration(3600), "PT1H");
        assert_eq!(format_iso8601_duration(7200), "PT2H");
        assert_eq!(format_iso8601_duration(86400), "PT24H");
    }

    #[test]
    fn test_format_iso8601_duration_large() {
        assert_eq!(format_iso8601_duration(100_000), "PT100000S");
    }

    #[test]
    fn test_task_name_constant() {
        assert_eq!(TASK_NAME, "VidSaver Media Downloader");
    }
}
