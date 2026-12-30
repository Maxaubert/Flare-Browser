//! Parks the --e2e window off every monitor, without activating it, and makes it unfocusable
//! (build rule 3: no test shows a window on the person's screen, takes focus or flashes the taskbar).

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

/// Where a parked window sits: far outside every monitor's rectangle.
const PARK_AT: i32 = -32000;

/// The flags of the park call: keep the size and the z-order, and never activate.
pub const PARK_FLAGS: u32 = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;

/// The top-left corner of a parked window, in device pixels.
pub fn parked_origin() -> (i32, i32) {
    (PARK_AT, PARK_AT)
}

/// Moves the window to the parking spot. Never activates it, never resizes it.
pub fn park(hwnd: isize) {
    let (x, y) = parked_origin();
    // SAFETY: a plain window-manager call on a handle the caller owns; a stale handle just fails.
    unsafe {
        SetWindowPos(hwnd as HWND, std::ptr::null_mut(), x, y, 0, 0, PARK_FLAGS);
    }
}

/// The extended style of an unfocusable window: `WS_EX_NOACTIVATE` and `WS_EX_TOOLWINDOW` on, and
/// `WS_EX_APPWINDOW` off (no taskbar button).
pub fn unfocusable_style(current: u32) -> u32 {
    (current | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW
}

/// Makes the window unfocusable and keeps it off the taskbar (the `--e2e` window).
pub fn make_unfocusable(hwnd: isize) {
    let h = hwnd as HWND;
    // SAFETY: plain window-manager calls on a handle the caller owns; a stale handle just fails.
    unsafe {
        let current = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(h, GWL_EXSTYLE, unfocusable_style(current) as isize);
    }
}

/// The name of a desktop handle (`Default`, or the e2e's own), empty when it cannot be read.
fn desktop_name(desk: windows_sys::Win32::System::StationsAndDesktops::HDESK) -> String {
    use windows_sys::Win32::System::StationsAndDesktops::{GetUserObjectInformationW, UOI_NAME};
    let mut buf = [0u16; 256];
    let mut needed = 0u32;
    // SAFETY: `desk` is a desktop handle (or null, which fails); `buf` is a valid out buffer of its byte size.
    let ok = unsafe {
        GetUserObjectInformationW(
            desk,
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            u32::try_from(std::mem::size_of_val(&buf)).unwrap_or(0),
            &mut needed,
        )
    };
    if ok == 0 {
        return String::new();
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// The name of the desktop this thread's windows live on.
pub fn thread_desktop() -> String {
    use windows_sys::Win32::System::StationsAndDesktops::GetThreadDesktop;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    // SAFETY: plain reads; the thread's desktop handle is not owned (never closed).
    desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })
}

/// Whether this thread's windows are on the desktop that takes the person's input (the one on the screen). When
/// that cannot be told, it counts as the person's (so a test never takes the keys there).
pub fn on_input_desktop() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_READOBJECTS, OpenInputDesktop,
    };
    // SAFETY: the input desktop is opened for reading its name only, and closed once below.
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if input.is_null() {
        return true;
    }
    let name = desktop_name(input);
    // SAFETY: `input` came from OpenInputDesktop above.
    unsafe { CloseDesktop(input) };
    let mine = thread_desktop();
    name.is_empty() || mine.is_empty() || name.eq_ignore_ascii_case(&mine)
}

/// The start of the name of the e2e's hidden desktop (`tools/e2e/hidden.ps1` makes `fb-e2e-<pid>`).
pub const TEST_DESKTOP_PREFIX: &str = "fb-e2e-";

/// Pure: whether a desktop's name is one the e2e made. `Default`, `Winlogon` and an unknown name are not.
pub fn is_test_desktop_name(name: &str) -> bool {
    name.len() > TEST_DESKTOP_PREFIX.len()
        && name
            .get(..TEST_DESKTOP_PREFIX.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(TEST_DESKTOP_PREFIX))
}

/// Whether this thread's windows are on the e2e's own hidden desktop, told positively: the thread's desktop has the
/// e2e's name and is not the one that takes the input. A locked screen or a UAC prompt (input desktop `Winlogon`,
/// the thread's `Default`) is not a hidden desktop, so a test there never takes the keys.
pub fn on_test_desktop() -> bool {
    is_test_desktop_name(&thread_desktop()) && !on_input_desktop()
}

/// Makes the window the active one of its thread and gives it the keys (`--e2e-focus` on a hidden desktop only:
/// the caller checks [`on_test_desktop`] first).
pub fn activate(hwnd: isize) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetActiveWindow, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    // SAFETY: plain window-manager calls on a handle the caller owns, from its own thread.
    unsafe {
        SetForegroundWindow(hwnd as HWND);
        SetActiveWindow(hwnd as HWND);
        SetFocus(hwnd as HWND);
    }
}

/// Brings a small window of its own to the front (`on`), or `hwnd` again, with no word on who gets the keys: what the
/// person's Alt+Tab does (`--e2e-focus` on a hidden desktop only).
pub fn other_in_front(hwnd: isize, on: bool) {
    use std::cell::Cell;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SetForegroundWindow, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };
    thread_local!(static OTHER: Cell<isize> = const { Cell::new(0) });
    if !on_test_desktop() {
        return;
    }
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY: a window of a system class, made and destroyed on this thread, and one the caller owns.
    unsafe {
        if on && OTHER.get() == 0 {
            let other = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_VISIBLE,
                -32000,
                -32000,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            OTHER.set(other as isize);
            SetForegroundWindow(other);
        } else if !on {
            SetForegroundWindow(hwnd as HWND);
            DestroyWindow(OTHER.replace(0) as HWND);
        }
    }
}

/// What the harness checks of an `--e2e` window: where it is, how it is styled, whether it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParkReport {
    /// Left, top, right, bottom in device pixels.
    pub rect: (i32, i32, i32, i32),
    /// The extended window style.
    pub ex_style: u32,
    /// The virtual screen (all monitors): left, top, right, bottom.
    pub screen: (i32, i32, i32, i32),
    /// Whether this window is the foreground window.
    pub foreground: bool,
}

/// Pure: whether two rectangles (left, top, right, bottom) share any pixel.
pub fn rects_overlap(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

impl ParkReport {
    /// Whether any part of the window lies on any monitor.
    pub fn on_screen(&self) -> bool {
        rects_overlap(self.rect, self.screen)
    }

    /// Everything wrong with the window as an `--e2e` window; empty when it is safe.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.on_screen() {
            out.push(format!(
                "the window is on a monitor at {:?} (screen {:?}), it is not parked",
                self.rect, self.screen
            ));
        }
        if self.ex_style & WS_EX_NOACTIVATE == 0 {
            out.push("WS_EX_NOACTIVATE is not set".into());
        }
        if self.ex_style & WS_EX_TOOLWINDOW == 0 {
            out.push("WS_EX_TOOLWINDOW is not set".into());
        }
        if self.ex_style & WS_EX_APPWINDOW != 0 {
            out.push("WS_EX_APPWINDOW is set, the window would show on the taskbar".into());
        }
        if self.foreground {
            out.push("the window is the foreground window".into());
        }
        out
    }
}

/// Reads the report of a live window.
pub fn report(hwnd: isize) -> ParkReport {
    let h = hwnd as HWND;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: plain window-manager reads on a handle the caller owns; a stale handle just fails
    // and leaves the zeroed rectangle. `r` is a valid out pointer.
    let (ex_style, foreground, screen) = unsafe {
        GetWindowRect(h, &mut r);
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        (
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            GetForegroundWindow() == h,
            (
                x,
                y,
                x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            ),
        )
    };
    ParkReport {
        rect: (r.left, r.top, r.right, r.bottom),
        ex_style,
        screen,
        foreground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unfocusable_style_has_no_taskbar_button() {
        let s = unfocusable_style(WS_EX_APPWINDOW);
        assert_ne!(s & WS_EX_NOACTIVATE, 0);
        assert_ne!(s & WS_EX_TOOLWINDOW, 0);
        assert_eq!(s & WS_EX_APPWINDOW, 0);
    }

    const SCREEN: (i32, i32, i32, i32) = (0, 0, 1920, 1080);

    fn safe() -> ParkReport {
        ParkReport {
            rect: (-32000, -32000, -31000, -31500),
            ex_style: WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            screen: SCREEN,
            foreground: false,
        }
    }

    #[test]
    fn a_parked_styled_background_window_has_no_problems() {
        assert!(safe().problems().is_empty());
    }

    #[test]
    fn a_window_on_a_monitor_is_a_problem_even_if_only_partly() {
        let mut r = safe();
        r.rect = (1900, 100, 2900, 700);
        assert!(r.on_screen());
        assert!(r.problems().iter().any(|p| p.contains("not parked")));
        // Left of a second monitor at a negative origin counts too.
        r.screen = (-1920, 0, 1920, 1080);
        r.rect = (-1000, 0, -10, 500);
        assert!(r.on_screen());
    }

    #[test]
    fn the_style_must_be_no_activate_tool_window_and_not_app_window() {
        let mut r = safe();
        r.ex_style = 0;
        assert_eq!(r.problems().len(), 2);
        r.ex_style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_APPWINDOW;
        assert_eq!(r.problems().len(), 1);
    }

    #[test]
    fn the_foreground_window_is_a_problem() {
        let mut r = safe();
        r.foreground = true;
        assert_eq!(r.problems().len(), 1);
    }

    #[test]
    fn a_live_window_parked_reports_off_every_monitor() {
        let hwnd = hidden_popup();
        park(hwnd);
        let rep = report(hwnd);
        // SAFETY: the handle was just created here.
        unsafe { DestroyWindow(hwnd as HWND) };
        assert_eq!((rep.rect.0, rep.rect.1), (-32000, -32000));
        assert!(!rep.on_screen());
        assert!(rep.screen.2 > rep.screen.0);
    }

    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};

    fn hidden_popup() -> isize {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: the system STATIC class, a hidden popup of 100 by 100 at the origin.
        let h = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                100,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!h.is_null(), "the test window was not created");
        h as isize
    }

    #[test]
    fn park_moves_the_window_off_every_monitor() {
        let hwnd = hidden_popup();
        park(hwnd);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: the handle was just created, `r` is a valid out pointer.
        unsafe {
            GetWindowRect(hwnd as HWND, &mut r);
            DestroyWindow(hwnd as HWND);
        }
        assert_eq!((r.left, r.top), (-32000, -32000));
        assert_eq!(parked_origin(), (-32000, -32000));
        assert_eq!((r.right - r.left, r.bottom - r.top), (100, 100));
    }

    #[test]
    fn only_the_e2e_desktop_name_counts_as_hidden() {
        assert!(is_test_desktop_name("fb-e2e-1234"));
        assert!(is_test_desktop_name("FB-E2E-1"));
        assert!(!is_test_desktop_name("Default"));
        assert!(!is_test_desktop_name("default"));
        assert!(!is_test_desktop_name("Winlogon"));
        assert!(!is_test_desktop_name(""));
        assert!(!is_test_desktop_name("fb-e2e-"));
        assert!(!is_test_desktop_name("x-fb-e2e-1"));
    }

    #[test]
    fn a_test_run_here_is_not_on_a_hidden_desktop() {
        // The unit tests run on the person's (or CI's) own desktop, never one named by the e2e.
        assert!(!on_test_desktop());
    }

    #[test]
    fn parking_never_activates() {
        assert_ne!(PARK_FLAGS & SWP_NOACTIVATE, 0);
        assert_ne!(PARK_FLAGS & SWP_NOSIZE, 0);
        assert_ne!(PARK_FLAGS & SWP_NOZORDER, 0);
    }
}
