//! Multi-monitor enumeration via `EnumDisplayMonitors`.

use std::mem::size_of;

use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};

/// Win32 flag indicating the primary monitor.
const MONITORINFOF_PRIMARY: u32 = 1;

/// Screen rectangle of a display monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    /// Left edge in virtual-screen coordinates.
    pub left: i32,
    /// Top edge in virtual-screen coordinates.
    pub top: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Information about a connected display monitor.
#[derive(Debug, Clone)]
pub struct MonitorInfo {
    /// Screen rectangle in virtual-screen coordinates.
    pub rect: MonitorRect,
    /// Whether this is the primary monitor.
    pub is_primary: bool,
    /// Device name (e.g. `\\.\DISPLAY1`).
    pub name: String,
}

/// Enumerates all connected display monitors.
///
/// # Errors
///
/// Returns an error if `EnumDisplayMonitors` fails or no monitors
/// are found.
#[allow(unsafe_code)]
pub fn enumerate_monitors() -> anyhow::Result<Vec<MonitorInfo>> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();

    // SAFETY: `EnumDisplayMonitors` with null HDC and null clip rect
    // enumerates all display monitors. We pass a valid pointer to our
    // `Vec` as user data via LPARAM.
    let success = unsafe {
        EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(monitor_enum_callback),
            LPARAM(std::ptr::addr_of_mut!(monitors) as isize),
        )
    };

    anyhow::ensure!(success.as_bool(), "EnumDisplayMonitors failed");
    anyhow::ensure!(!monitors.is_empty(), "no monitors found");

    Ok(monitors)
}

/// Returns monitors based on the multi-monitor setting.
///
/// If `multi_monitor` is `true`, returns all monitors. Otherwise,
/// returns only the primary monitor.
///
/// # Errors
///
/// Returns an error if enumeration fails or no primary monitor
/// is found.
pub fn target_monitors(multi_monitor: bool) -> anyhow::Result<Vec<MonitorInfo>> {
    let all = enumerate_monitors()?;
    if multi_monitor {
        return Ok(all);
    }
    let primary: Vec<_> = all.into_iter().filter(|m| m.is_primary).collect();
    anyhow::ensure!(!primary.is_empty(), "no primary monitor found");
    Ok(primary)
}

/// Callback for [`EnumDisplayMonitors`].
///
/// # Safety
///
/// `data.0` must point to a valid `Vec<MonitorInfo>` that outlives
/// the `EnumDisplayMonitors` call.
#[allow(unsafe_code)]
unsafe extern "system" fn monitor_enum_callback(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: Caller guarantees `data` points to a valid Vec.
    let monitors = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };

    let mut info = MONITORINFOEXW::default();
    #[allow(clippy::cast_possible_truncation)]
    {
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    }

    // SAFETY: `info` has correct `cbSize`. The pointer cast is valid
    // because `MONITORINFOEXW` starts with `MONITORINFO`.
    let success = unsafe {
        let ptr = std::ptr::addr_of_mut!(info).cast::<MONITORINFO>();
        GetMonitorInfoW(hmonitor, ptr)
    };

    if success.as_bool() {
        let rect = info.monitorInfo.rcMonitor;
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;

        let name_len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..name_len]);

        monitors.push(MonitorInfo {
            rect: MonitorRect {
                left: rect.left,
                top: rect.top,
                width: (rect.right - rect.left).unsigned_abs(),
                height: (rect.bottom - rect.top).unsigned_abs(),
            },
            is_primary,
            name,
        });
    }

    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_monitor_rect_construction() {
        let rect = MonitorRect {
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(rect.width, 1920);
        assert_eq!(rect.height, 1080);
        assert_eq!(rect.left, 0);
        assert_eq!(rect.top, 0);
    }

    #[test]
    fn test_monitor_info_construction() {
        let info = MonitorInfo {
            rect: MonitorRect {
                left: -1920,
                top: 0,
                width: 1920,
                height: 1080,
            },
            is_primary: false,
            name: r"\\.\DISPLAY2".into(),
        };
        assert!(!info.is_primary);
        assert_eq!(info.rect.left, -1920);
        assert_eq!(info.name, r"\\.\DISPLAY2");
    }

    #[test]
    fn test_enumerate_monitors_returns_at_least_one() {
        let monitors = enumerate_monitors().expect("enumerate failed");
        assert!(!monitors.is_empty(), "should have at least one monitor");
        assert!(
            monitors.iter().any(|m| m.is_primary),
            "no primary monitor found",
        );
    }

    #[test]
    fn test_target_monitors_single_returns_primary_only() {
        let monitors = target_monitors(false).expect("target_monitors failed");
        assert!(
            monitors.iter().all(|m| m.is_primary),
            "non-primary in single-monitor mode",
        );
    }

    #[test]
    fn test_monitor_dimensions_are_positive() {
        let monitors = enumerate_monitors().expect("enumerate failed");
        for m in &monitors {
            assert!(m.rect.width > 0, "zero width for {}", m.name);
            assert!(m.rect.height > 0, "zero height for {}", m.name);
        }
    }
}
