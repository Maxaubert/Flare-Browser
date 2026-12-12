//! Whether Windows' advanced colour (HDR, or a wide colour mode the system enforces) is on for the screen a window
//! is on. Then the desktop's compositor blends layered windows over what is under them in linear light, not in
//! sRGB, and a translucent pixel looks stronger over dark colours and weaker over light ones (found on Max's screen,
//! 2026-12-11: the quick bar's 20 % glow looked like 45 % over a dark page). The quick bar's glow
//! (`fb::quick_glow`) solves its pixels for that blend.

use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};

/// Advanced colour is on for the screen `hwnd` is on (the nearest one). None when Windows could not say.
pub fn on_for_window(hwnd: isize) -> Option<bool> {
    // SAFETY: plain queries; every buffer is sized as Windows asked and lives for the calls; each info packet's
    // header carries its own size.
    unsafe {
        let mon = MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return None;
        }
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = u32::try_from(std::mem::size_of::<MONITORINFOEXW>()).ok()?;
        if GetMonitorInfoW(mon, (&raw mut info).cast::<MONITORINFO>()) == 0 {
            return None;
        }
        let device = info.szDevice;
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &raw mut np, &raw mut nm)
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut np,
            paths.as_mut_ptr(),
            &raw mut nm,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        paths.truncate(np as usize);
        for p in &paths {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            name.header.size = u32::try_from(std::mem::size_of_val(&name)).ok()?;
            name.header.adapterId = p.sourceInfo.adapterId;
            name.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&raw mut name.header) != 0
                || !same_name(&name.viewGdiDeviceName, &device)
            {
                continue;
            }
            let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
            color.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
            color.header.size = u32::try_from(std::mem::size_of_val(&color)).ok()?;
            color.header.adapterId = p.targetInfo.adapterId;
            color.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&raw mut color.header) != 0 {
                return None;
            }
            return Some(composes_linear(color.Anonymous.value));
        }
        None
    }
}

/// The bits of `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`'s value: advanced colour enabled (bit 1) or wide colour
/// enforced (bit 2). Either way the compositor blends in linear light.
pub fn composes_linear(value: u32) -> bool {
    value & 0b110 != 0
}

/// Two NUL-terminated UTF-16 names are the same (up to their NUL).
fn same_name(a: &[u16], b: &[u16]) -> bool {
    let cut = |s: &[u16]| s.iter().position(|&c| c == 0).unwrap_or(s.len());
    a[..cut(a)] == b[..cut(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bits_that_mean_a_linear_blend() {
        // Supported only: still sRGB.
        assert!(!composes_linear(0b0001));
        // Enabled (Max's screen, 2026-12-11: value 3), or wide colour enforced.
        assert!(composes_linear(0b0011));
        assert!(composes_linear(0b0101));
        // Force disabled alone.
        assert!(!composes_linear(0b1000));
    }

    #[test]
    fn names_compare_up_to_their_end() {
        let n = |s: &str| {
            let mut v: Vec<u16> = s.encode_utf16().collect();
            v.resize(32, 0);
            v
        };
        assert!(same_name(&n(r"\\.\DISPLAY1"), &n(r"\\.\DISPLAY1")));
        assert!(!same_name(&n(r"\\.\DISPLAY1"), &n(r"\\.\DISPLAY12")));
    }

    #[test]
    fn a_window_that_is_gone_gives_an_answer_or_none_without_harm() {
        // The desktop's nearest monitor: any answer is fine, only no crash.
        let _ = on_for_window(0);
    }
}
