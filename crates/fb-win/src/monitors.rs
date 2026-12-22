//! work_areas() with scales (Task 14).
//!
//! The monitors as Windows has them now: each work area in device pixels (the window's usable rectangle,
//! without the taskbar), and the scale a monitor shows at, so a window that moves between monitors of
//! different scales keeps its size in logical pixels.

#[cfg(windows)]
use std::mem::size_of;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{LPARAM, RECT, TRUE};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
#[cfg(windows)]
use windows_sys::core::BOOL;

use crate::window_state::Area;

/// Every monitor's work area, in device pixels. Empty when the enumeration fails.
#[cfg(windows)]
pub fn work_areas() -> Vec<Area> {
    let mut areas: Vec<Area> = Vec::new();
    // SAFETY: EnumDisplayMonitors calls `monitor_proc` synchronously on this thread before it returns,
    // and `areas` outlives that call; the callback is the only thing that touches it through the pointer.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(monitor_proc),
            &mut areas as *mut Vec<Area> as LPARAM,
        );
    }
    areas
}

/// The work area's corner of the screen at the point `at` (screen px), when that is another screen than the one
/// the window `hwnd` is on.
#[cfg(windows)]
pub fn other_screen(hwnd: isize, at: (i32, i32)) -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    };

    // SAFETY: plain monitor queries; `info` is sized as the call asks.
    unsafe {
        let there = MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST);
        if there == MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..std::mem::zeroed()
        };
        (GetMonitorInfoW(there, &raw mut info) != 0).then_some((info.rcWork.left, info.rcWork.top))
    }
}

/// Called once per monitor by EnumDisplayMonitors; `data` is the `&mut Vec<Area>` from `work_areas`.
#[cfg(windows)]
unsafe extern "system" fn monitor_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dwFlags: 0,
    };
    // SAFETY: `info` is a MONITORINFO with cbSize set, as GetMonitorInfoW requires, and `hmon` is the
    // handle the enumeration just gave us.
    let ok = unsafe { GetMonitorInfoW(hmon, &mut info) };
    if ok != 0 {
        // SAFETY: `data` is the pointer `work_areas` passed in: alive until EnumDisplayMonitors returns,
        // and no other reference to the Vec exists while the callback runs.
        let areas = unsafe { &mut *(data as *mut Vec<Area>) };
        let r = info.rcWork;
        areas.push(Area {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        });
    }
    TRUE
}

/// The work areas in the space a window of scale `scale` reports its position in. Windows has one
/// device-pixel space for every monitor, so `scale` changes nothing there.
pub fn work_areas_at(scale: f64) -> Vec<Area> {
    let _ = scale;
    work_areas()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_areas_have_positive_sizes() {
        for a in work_areas() {
            assert!(a.width > 0 && a.height > 0, "{a:?}");
        }
    }
}
