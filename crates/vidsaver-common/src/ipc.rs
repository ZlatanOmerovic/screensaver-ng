use std::io;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, ReleaseMutex, SetEvent,
    WaitForSingleObject,
};
use windows::core::HSTRING;

/// Prefix for all `VidSaver` named kernel objects.
const OBJECT_PREFIX: &str = "Global\\VidSaver_";

/// Cross-process signal types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpcSignal {
    /// Request the screensaver to shut down.
    Shutdown,
    /// Request the screensaver to reload its configuration.
    ReloadConfig,
}

impl IpcSignal {
    /// Returns the named-event suffix for this signal.
    fn event_name(self) -> &'static str {
        match self {
            Self::Shutdown => "Event_Shutdown",
            Self::ReloadConfig => "Event_ReloadConfig",
        }
    }

    /// Returns the full kernel object name for this signal's event.
    ///
    /// Format: `Global\VidSaver_Event_{Shutdown|ReloadConfig}`.
    pub fn full_event_name(self) -> String {
        format!("{OBJECT_PREFIX}{}", self.event_name())
    }
}

/// An owned Windows mutex handle.
///
/// Releases and closes the mutex when dropped. Used for single-instance
/// enforcement — hold this value alive for the duration of the process.
pub struct OwnedMutex {
    handle: HANDLE,
}

impl std::fmt::Debug for OwnedMutex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnedMutex")
            .field("handle", &self.handle.0)
            .finish()
    }
}

impl OwnedMutex {
    /// Returns the raw Windows handle.
    ///
    /// # Safety
    ///
    /// The caller must not close or otherwise invalidate the handle.
    pub fn as_raw_handle(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for OwnedMutex {
    fn drop(&mut self) {
        // SAFETY: `self.handle` was obtained from `CreateMutexW` and is
        // valid for the lifetime of this struct. `ReleaseMutex` releases
        // ownership, `CloseHandle` closes the kernel object.
        #[allow(unsafe_code)]
        unsafe {
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// Tries to acquire a named mutex for single-instance enforcement.
///
/// Returns an [`OwnedMutex`] on success. If another process already
/// holds the mutex, returns an error with
/// [`ErrorKind::AlreadyExists`](io::ErrorKind::AlreadyExists).
///
/// Keep the returned value alive for the duration of the process.
///
/// # Errors
///
/// - [`io::ErrorKind::AlreadyExists`] if the mutex is already held.
/// - Other I/O errors if the Win32 call fails.
pub fn try_acquire_instance(name: &str) -> io::Result<OwnedMutex> {
    let full_name = format!("{OBJECT_PREFIX}{name}");
    let wide_name = HSTRING::from(&full_name);

    // SAFETY: `CreateMutexW` is called with a valid name string. The
    // `bInitialOwner` parameter is `true` so we own it immediately.
    #[allow(unsafe_code)]
    let handle = unsafe { CreateMutexW(None, true, &wide_name) }
        .map_err(|e| io::Error::other(format!("CreateMutexW failed for {full_name}: {e}")))?;

    // `CreateMutexW` succeeds even if the mutex already exists (returns
    // the existing handle). We detect this via `GetLastError` returning
    // `ERROR_ALREADY_EXISTS`. The `windows` crate sets the thread error
    // before returning, so we check it now.
    #[allow(unsafe_code)]
    let last_err = unsafe { windows::Win32::Foundation::GetLastError() };

    if last_err == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
        // We got a handle to the *existing* mutex but we don't own it.
        // Close and report.
        #[allow(unsafe_code)]
        unsafe {
            let _ = CloseHandle(handle);
        }
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("instance already running: {full_name}"),
        ));
    }

    Ok(OwnedMutex { handle })
}

/// Signals a named event so that any waiting process wakes up.
///
/// Creates the event if it doesn't exist, then sets it.
///
/// # Errors
///
/// Returns an I/O error if the Win32 call fails.
pub fn signal_event(signal: IpcSignal) -> io::Result<()> {
    let full_name = format!("{OBJECT_PREFIX}{}", signal.event_name());
    let wide_name = HSTRING::from(&full_name);

    // Try to open an existing event first (only needs SET permission).
    #[allow(unsafe_code)]
    let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &wide_name) };

    let handle = match handle {
        Ok(h) => h,
        Err(_) => {
            // Event doesn't exist yet — create it as auto-reset.
            // SAFETY: valid name string, no security attributes.
            #[allow(unsafe_code)]
            unsafe { CreateEventW(None, false, false, &wide_name) }.map_err(|e| {
                io::Error::other(format!("CreateEventW failed for {full_name}: {e}",))
            })?
        }
    };

    // SAFETY: handle is valid from `OpenEventW` or `CreateEventW`.
    #[allow(unsafe_code)]
    let result = unsafe { SetEvent(handle) };

    // SAFETY: closing a valid handle.
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }

    result.map_err(|e| io::Error::other(format!("SetEvent failed for {full_name}: {e}")))
}

/// Waits for a named event to be signaled.
///
/// Creates the event if it doesn't exist. Blocks for up to `timeout`,
/// or indefinitely if `None`.
///
/// Returns `true` if the event was signaled, `false` on timeout.
///
/// # Errors
///
/// Returns an I/O error if the Win32 call fails.
pub fn wait_for_event(signal: IpcSignal, timeout: Option<Duration>) -> io::Result<bool> {
    let full_name = format!("{OBJECT_PREFIX}{}", signal.event_name());
    let wide_name = HSTRING::from(&full_name);

    // Create or open the event (auto-reset, initially non-signaled).
    // SAFETY: valid name string, no security attributes.
    #[allow(unsafe_code)]
    let handle = unsafe { CreateEventW(None, false, false, &wide_name) }
        .map_err(|e| io::Error::other(format!("CreateEventW failed for {full_name}: {e}")))?;

    let millis = timeout.map_or(INFINITE, |d| {
        u32::try_from(d.as_millis()).unwrap_or(INFINITE)
    });

    // SAFETY: handle is valid from `CreateEventW`.
    #[allow(unsafe_code)]
    let result = unsafe { WaitForSingleObject(handle, millis) };

    // SAFETY: closing a valid handle.
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }

    Ok(result == WAIT_OBJECT_0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ipc_signal_event_names_are_distinct() {
        assert_ne!(
            IpcSignal::Shutdown.event_name(),
            IpcSignal::ReloadConfig.event_name(),
        );
    }

    #[test]
    fn test_acquire_instance_succeeds() {
        // Use a unique name to avoid collisions with other tests.
        let mutex = try_acquire_instance("test_acquire_ok");
        assert!(mutex.is_ok(), "should acquire fresh mutex");
        // Mutex is dropped here, releasing it.
    }

    #[test]
    fn test_acquire_instance_detects_duplicate() {
        let name = "test_acquire_dup";
        let first = try_acquire_instance(name).expect("first acquire");
        let second = try_acquire_instance(name);
        assert!(second.is_err(), "second acquire should fail");
        assert_eq!(
            second.as_ref().expect_err("expected error").kind(),
            io::ErrorKind::AlreadyExists,
        );
        drop(first);
    }

    #[test]
    fn test_signal_and_wait_roundtrip() {
        // Spawn a thread that waits for the event. Its CreateEventW call
        // keeps the kernel object alive so signal_event can open it.
        let waiter = std::thread::spawn(|| {
            wait_for_event(IpcSignal::ReloadConfig, Some(Duration::from_secs(5)))
                .expect("wait failed")
        });

        // Give the waiter time to create the event and enter the wait.
        std::thread::sleep(Duration::from_millis(50));

        signal_event(IpcSignal::ReloadConfig).expect("signal_event failed");
        let signaled = waiter.join().expect("waiter thread panicked");
        assert!(signaled, "event should have been signaled");
    }

    #[test]
    fn test_wait_timeout_when_not_signaled() {
        // Wait for an event that nobody signals — should time out.
        let signaled = wait_for_event(IpcSignal::Shutdown, Some(Duration::from_millis(10)))
            .expect("wait failed");
        assert!(!signaled, "should have timed out");
    }

    #[test]
    fn test_shutdown_signal_roundtrip() {
        let waiter = std::thread::spawn(|| {
            wait_for_event(IpcSignal::Shutdown, Some(Duration::from_secs(5))).expect("wait failed")
        });

        std::thread::sleep(Duration::from_millis(50));
        signal_event(IpcSignal::Shutdown).expect("signal failed");

        let signaled = waiter.join().expect("waiter panicked");
        assert!(signaled, "shutdown event should have been signaled");
    }

    #[test]
    fn test_full_event_name_format() {
        let shutdown_name = IpcSignal::Shutdown.full_event_name();
        let reload_name = IpcSignal::ReloadConfig.full_event_name();

        assert!(
            shutdown_name.starts_with("Global\\"),
            "should have Global prefix: {shutdown_name}",
        );
        assert!(
            shutdown_name.contains("Shutdown"),
            "should contain signal name: {shutdown_name}",
        );
        assert!(
            reload_name.contains("ReloadConfig"),
            "should contain signal name: {reload_name}",
        );
        assert_ne!(shutdown_name, reload_name, "event names must differ");
    }

    #[test]
    fn test_mutex_release_on_drop_allows_reacquire() {
        let name = "test_drop_reacquire";
        {
            let _first = try_acquire_instance(name).expect("first acquire");
            // _first is dropped here.
        }
        // After drop, we should be able to acquire again.
        let second = try_acquire_instance(name);
        assert!(second.is_ok(), "should reacquire after drop");
    }

    #[test]
    fn test_signal_without_waiter_does_not_panic() {
        // Signaling an event when nobody is waiting should succeed.
        signal_event(IpcSignal::ReloadConfig).expect("signal should succeed");
    }
}
