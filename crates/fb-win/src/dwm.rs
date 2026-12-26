//! DwmSetWindowAttribute wrappers (Task 18).
//!
//! Port of Prism Terminal's `dwmHelper.ts`, now in process (no PowerShell child). Every wrapper
//! answers `true` when the HRESULT is a success and never panics: the calls are cosmetic
//! (rule 74), a failure leaves the window as it was.

/// A native window handle as an integer; converted to `HWND` at the call.
pub type Hwnd = isize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Border {
    None,
    Default,
    /// `#rrggbb`
    Colour(String),
}

/// `0x00BBGGRR`; a leading `#` is optional. Junk reads as black.
pub fn colorref_of(hex: &str) -> u32 {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0) & 0x00ff_ffff;
    let (r, g, b) = ((n >> 16) & 255, (n >> 8) & 255, n & 255);
    (b << 16) | (g << 8) | r
}

#[cfg(windows)]
mod native {
    use super::Hwnd;
    use core::ffi::c_void;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
    };

    pub fn set_attr<T>(hwnd: Hwnd, attr: i32, value: &T) -> bool {
        // sync-ok: DWM call, returns in microseconds
        // SAFETY: `value` points at a live T of the size DWM expects for this attribute; a bad
        // handle makes the call fail with an HRESULT, not crash.
        let hr = unsafe {
            DwmSetWindowAttribute(
                hwnd as HWND,
                attr as u32,
                value as *const T as *const c_void,
                size_of::<T>() as u32,
            )
        };
        hr >= 0
    }

    pub fn blur_behind_off(hwnd: Hwnd) -> bool {
        let off = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE,
            fEnable: 0,
            hRgnBlur: std::ptr::null_mut(),
            fTransitionOnMaximized: 0,
        };
        // sync-ok: DWM call, returns in microseconds
        // SAFETY: `off` lives for the call; a bad handle fails with an HRESULT.
        unsafe { DwmEnableBlurBehindWindow(hwnd as HWND, &raw const off) >= 0 }
    }
}

/// Makes the window opaque to DWM. winit makes every frameless window see-through where its pixels were never
/// painted (`DwmEnableBlurBehindWindow` with an empty region), and the main window never paints under a page's view
/// (WS_CLIPCHILDREN): between the old tab's view hiding and the new one showing, the window underneath flashed
/// through (2026-12-20).
pub fn set_opaque(hwnd: Hwnd) -> bool {
    native::blur_behind_off(hwnd)
}

const DWMWA_USE_IMMERSIVE_DARK_MODE: i32 = 20;
const DWMWA_BORDER_COLOR: i32 = 34;
const DWMWA_COLOR_NONE: u32 = 4294967294;
const DWMWA_COLOR_DEFAULT: u32 = 4294967295;

pub fn set_border(hwnd: Hwnd, b: &Border) -> bool {
    let c: u32 = match b {
        Border::None => DWMWA_COLOR_NONE,
        Border::Default => DWMWA_COLOR_DEFAULT,
        Border::Colour(hex) => colorref_of(hex),
    };
    native::set_attr(hwnd, DWMWA_BORDER_COLOR, &c)
}

const DWMWA_CLOAK: i32 = 13;

/// A cloaked window counts as shown and draws, but the person does not see it.
pub fn cloak(hwnd: Hwnd, on: bool) -> bool {
    native::set_attr(hwnd, DWMWA_CLOAK, &i32::from(on))
}

const DWMWA_WINDOW_CORNER_PREFERENCE: i32 = 33;
/// `DWMWCP_ROUND`: the system's round corners (8 px at 100 % scale, Windows 11).
const DWMWCP_ROUND: i32 = 2;

/// Asks Windows 11 for round corners on the window (a borderless pop-up has square ones by default). False on an
/// older Windows, which keeps them square.
pub fn set_round_corners(hwnd: Hwnd) -> bool {
    native::set_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND)
}

/// The radius of [`set_round_corners`]' corners, in logical pixels.
pub const ROUND_RADIUS: f32 = 8.0;

const DWMWA_SYSTEMBACKDROP_TYPE: i32 = 38;
/// `DWMSBT_AUTO` (Windows decides: none for a plain window) and `DWMSBT_MAINWINDOW` (Mica).
const DWMSBT_AUTO: i32 = 0;
const DWMSBT_MAINWINDOW: i32 = 2;

/// Asks Windows 11 (build 22621 or later) to put Mica behind the window (`mica`), or hands the window back to the
/// system's default. It shows only where the window draws see-through pixels; a window that draws every pixel opaque
/// shows nothing of it. False on an older Windows.
pub fn set_mica(hwnd: Hwnd, mica: bool) -> bool {
    let kind = if mica { DWMSBT_MAINWINDOW } else { DWMSBT_AUTO };
    native::set_attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind)
}

/// The window's dark or light frame, following the theme's ground.
pub fn set_immersive_dark(hwnd: Hwnd, dark: bool) -> bool {
    native::set_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &i32::from(dark))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorref_has_red_in_the_low_byte() {
        assert_eq!(colorref_of("#ff0000"), 0x0000ff);
        assert_eq!(colorref_of("#0000ff"), 0xff0000);
        assert_eq!(colorref_of("#34373d"), 0x3d3734);
        assert_eq!(colorref_of("c9ccd3"), 0xd3ccc9);
    }

    #[test]
    fn the_dwm_wrappers_do_not_panic_on_a_bad_handle() {
        assert!(!set_border(0, &Border::Colour("#112233".into())));
        assert!(!set_border(0, &Border::None));
        assert!(!set_immersive_dark(0, true));
        assert!(!set_round_corners(0));
        assert!(!set_opaque(0));
        assert!(!set_mica(0, true));
    }
}
