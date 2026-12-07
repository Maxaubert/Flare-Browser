//! The page area's click guard (PR 23 review): while a still is on its way, the page's view stays shown and live
//! above the overlay that asked for it (a menu, the centered bar, a dialog). That wait is longer since PR 23 (0.3 to
//! 0.6 s on a busy 4K page, up to the 1.5 s time-out on a hung one), and a click meant for a menu row the person does
//! not see yet went to the page under it (a link).
//!
//! The guard is a window of its own over the page area for that wait: a layered pop-up owned by the main window (so
//! always just above it and the page's view), almost fully see-through (alpha 1 of 255, so the eye sees the page but
//! the system still sends it the pointer), that never takes the focus (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`), off the
//! taskbar. A click on it is dropped. It exists only while the shell's phase is `Capturing` or `Covering`
//! ([`wanted`]), and goes with its value (`Drop`).

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GW_OWNER, GetAncestor, GetWindow,
    GetWindowRect, HWND_TOP, IDC_ARROW, IsWindowVisible, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE,
    RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WM_MOUSEACTIVATE, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WindowFromPoint,
};

use fb_web::url::Phase;

/// The guard is wanted in this phase: the page's view is shown while the window waits for its still.
pub fn wanted(phase: Phase) -> bool {
    matches!(phase, Phase::Capturing(_) | Phase::Covering(_))
}

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'G' as u16,
    b'u' as u16,
    b'a' as u16,
    b'r' as u16,
    b'd' as u16,
    0,
];

/// Puts our own owned window `hwnd` just under `under` (the floating terminal's window, PR 26 review) in the
/// z-order, without moving, sizing or activating it. A window that covers the page area (the guard, the still's
/// cover) goes there, so the floating terminal stays above it: seen and taking its clicks. Nothing with `None`.
pub(crate) fn place_under(hwnd: HWND, under: Option<isize>) {
    let Some(under) = under else {
        return;
    };
    // SAFETY: a z-order change of our own window; a stale `under` just fails.
    unsafe {
        SetWindowPos(
            hwnd,
            under as HWND,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// A click on the guard never makes it (or the app) the active window; everything else is the default (a click
/// is dropped).
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    // SAFETY: the default handling of our own window's message.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A shown guard.
pub struct ClickGuard {
    hwnd: HWND,
    /// The page area it covers, client px of the owner, and the owner's client origin on the screen.
    area: (i32, i32, i32, i32),
    origin: (i32, i32),
    /// The window it sits just under (the floating terminal's), if any.
    under: Option<isize>,
}

fn origin_of(owner: isize) -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: a plain query on our own window.
    (unsafe { ClientToScreen(owner as HWND, &raw mut p) } != 0).then_some((p.x, p.y))
}

impl ClickGuard {
    /// Shows a guard over `area` (client px of `owner`), now, without the focus, just under `under` (the floating
    /// terminal's window) when one shows. Err with a reason when no window could be shown, or the area is empty.
    pub fn show(
        owner: isize,
        area: (i32, i32, i32, i32),
        under: Option<isize>,
    ) -> Result<ClickGuard, &'static str> {
        if area.2 <= 0 || area.3 <= 0 {
            return Err("no-area");
        }
        let origin = origin_of(owner).ok_or("no-place")?;
        // SAFETY: a plain window made here and owned by our own live window.
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                lpszClassName: CLASS.as_ptr(),
                ..std::mem::zeroed()
            };
            // A second register fails harmlessly (the class exists).
            RegisterClassW(&raw const class);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                origin.0 + area.0,
                origin.1 + area.1,
                area.2,
                area.3,
                owner as HWND,
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("no-window");
            }
            // Alpha 1, not 0: a layered window's fully clear pixels let the pointer through.
            if SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) == 0 {
                DestroyWindow(hwnd);
                return Err("no-alpha");
            }
            place_under(hwnd, under);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(ClickGuard {
                hwnd,
                area,
                origin,
                under,
            })
        }
    }

    /// Still over `area` of `owner`, and just under `under` (the floating terminal's window) when one shows: moved
    /// there when the area, the owner or that window changed. False when it could not be.
    pub fn follow(
        &mut self,
        owner: isize,
        area: (i32, i32, i32, i32),
        under: Option<isize>,
    ) -> bool {
        let Some(origin) = origin_of(owner) else {
            return false;
        };
        if (area, origin, under) == (self.area, self.origin, self.under) {
            return true;
        }
        let after = under.map_or(HWND_TOP, |u| u as HWND);
        // SAFETY: our own window.
        let ok = unsafe {
            SetWindowPos(
                self.hwnd,
                after,
                origin.0 + area.0,
                origin.1 + area.1,
                area.2,
                area.3,
                SWP_NOACTIVATE,
            )
        } != 0;
        if ok {
            (self.area, self.origin, self.under) = (area, origin, under);
        }
        ok
    }

    /// The guard's window (for the e2e's z-order check).
    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }

    /// What the e2e reads: the area (client px), the window's box, its owner, whether it shows, and whether the
    /// pointer at its middle would reach it (`hit`: the system's own hit test, so an alpha that lets clicks through
    /// would show here).
    pub fn facts(&self, owner: isize) -> serde_json::Value {
        // SAFETY: plain queries on our own window.
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(self.hwnd, &raw mut r);
            let mid = POINT {
                x: r.left + (r.right - r.left) / 2,
                y: r.top + (r.bottom - r.top) / 2,
            };
            let at = WindowFromPoint(mid);
            let hit = !at.is_null() && GetAncestor(at, GA_ROOT) == self.hwnd;
            serde_json::json!({
                "area": [self.area.0, self.area.1, self.area.2, self.area.3],
                "screen_box": [r.left, r.top, r.right - r.left, r.bottom - r.top],
                "owned": GetWindow(self.hwnd, GW_OWNER) as isize == owner,
                "visible": IsWindowVisible(self.hwnd) != 0,
                "hit": hit,
            })
        }
    }
}

impl Drop for ClickGuard {
    fn drop(&mut self) {
        // SAFETY: our own window, made in `show`; only here is it destroyed.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_is_up_only_while_the_view_waits_for_its_still() {
        assert!(wanted(Phase::Capturing(3)));
        assert!(wanted(Phase::Covering(3)));
        assert!(!wanted(Phase::Live));
        assert!(!wanted(Phase::Still));
        assert!(!wanted(Phase::Hidden));
    }
}
