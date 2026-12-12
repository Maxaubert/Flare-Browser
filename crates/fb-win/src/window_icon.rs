//! The app icon on a window (copied from Flare's `ship_ctl::set_window_icon`, without its icon picker).
//!
//! The exe carries `build/icon.ico` as icon resource `ICON_ID` (`crates/fb/src/rc_text.rs`). Explorer reads that
//! resource itself, but winit's window class has no icon, so each window gets its big and small icons with
//! `WM_SETICON`, at its monitor's DPI: the title bar and Alt+Tab show them, and the taskbar button too while
//! the window's taskbar id has no shortcut. Call `set` once the window has its handle and again on every DPI
//! change (the sizes follow the monitor).

/// The icon's resource id in the exe (`fb::rc_text::ICON_ID` writes the same number).
pub const ICON_ID: u16 = 1;

/// Puts the exe's icon on `hwnd` (a window of this process). A null handle, or an exe with no icon resource
/// (a test binary), changes nothing. The handles are shared, system-cached icons (`LR_SHARED`): never destroyed.
#[cfg(windows)]
pub fn set(hwnd: isize) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED, LoadImageW, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW, WM_SETICON,
    };
    if hwnd == 0 {
        return;
    }
    // SAFETY: plain Win32 calls; `hwnd` is a window of this process, the module handle is this exe's,
    // and the icon id is passed as an integer resource (MAKEINTRESOURCE).
    unsafe {
        let dpi = match GetDpiForWindow(hwnd as _) {
            0 => 96,
            d => d,
        };
        let module = GetModuleHandleW(std::ptr::null());
        for (which, cx, cy) in [
            (ICON_BIG, SM_CXICON, SM_CYICON),
            (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
        ] {
            let icon = LoadImageW(
                module,
                usize::from(ICON_ID) as *const u16,
                IMAGE_ICON,
                GetSystemMetricsForDpi(cx, dpi),
                GetSystemMetricsForDpi(cy, dpi),
                LR_DEFAULTCOLOR | LR_SHARED,
            );
            if !icon.is_null() {
                SendMessageW(hwnd as _, WM_SETICON, which as usize, icon as isize);
            }
        }
    }
}

/// No exe icon resource off Windows: nothing to set.
#[cfg(not(windows))]
pub fn set(_hwnd: isize) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_window_is_ignored() {
        set(0);
    }
}
