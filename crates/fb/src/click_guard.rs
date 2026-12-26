//! The page area's click guard (PR 23 review): while a still is on its way, the page's view stays shown and live
//! above the overlay that asked for it (a menu, the centered bar, a dialog). That wait is longer since PR 23 (0.3 to
//! 0.6 s on a busy 4K page, up to the 1.5 s time-out on a hung one), and a click meant for a menu row the person does
//! not see yet went to the page under it (a link).
//!
//! The guard is a window of its own over the page area for that wait: a layered pop-up owned by the main window (so
//! always just above it and the page's view), almost fully see-through (alpha 1 of 255, so the eye sees the page but
//! the system still sends it the pointer), that never takes the focus (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`), off the
//! taskbar. A click on it is dropped. It exists only while the shell's phase is `Capturing` or `Covering`, or while the
//! page scrolls as an element of it is picked ([`wanted`]), and goes with its value (`Drop`). For a pick its click and
//! its wheel count (`quick_attach.rs`): the page is live for the scroll only, and must not get either.

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GW_OWNER, GetAncestor, GetWindow,
    GetWindowRect, HWND_TOP, IDC_ARROW, IsWindowVisible, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE,
    PostMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL,
    WM_MOUSEWHEEL, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    WindowFromPoint,
};

use fb_web::url::Phase;

/// The guard is wanted in this phase: the page's view is shown while the window waits for its still, or while it scrolls
/// for a pick (`scrolls`).
pub fn wanted(phase: Phase, scrolls: bool) -> bool {
    match phase {
        Phase::Capturing(_) | Phase::Covering(_) => true,
        Phase::Live => scrolls,
        Phase::Still | Phase::Hidden => false,
    }
}

/// What the pointer did on the guard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Did {
    Click,
    /// The wheel turned, in Slint's px (up and left are more than 0).
    Wheel(f32, f32),
}

/// The low and high words of a message's number, as signed ones.
fn words(v: isize) -> (i32, i32) {
    (
        i32::from(v as u16 as i16),
        i32::from((v >> 16) as u16 as i16),
    )
}

/// What the message says, or None. Slint takes a notch (120) as 60 px, and the other way round to the side.
fn did(msg: u32, w: WPARAM) -> Option<Did> {
    let turn = words(w as isize).1 as f32 / 120.0 * 60.0;
    match msg {
        WM_LBUTTONDOWN => Some(Did::Click),
        WM_MOUSEWHEEL => Some(Did::Wheel(0.0, turn)),
        WM_MOUSEHWHEEL => Some(Did::Wheel(-turn, 0.0)),
        _ => None,
    }
}

/// Hands what the pointer did on the guard `hwnd` to its window's pick, with its place as shares of the page area.
fn tell(hwnd: HWND, msg: u32, l: LPARAM, what: Did) {
    // SAFETY: plain queries on our own window.
    let (r, owner) = unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &raw mut r);
        (r, GetWindow(hwnd, GW_OWNER) as isize)
    };
    // A click's place is the guard's own, a wheel's the screen's.
    let (x, y) = match (msg, words(l)) {
        (WM_LBUTTONDOWN, at) => at,
        (_, (x, y)) => (x - r.left, y - r.top),
    };
    let share = |v: i32, span: i32| v as f32 / span.max(1) as f32;
    let at = (share(x, r.right - r.left), share(y, r.bottom - r.top));
    let _ = slint::invoke_from_event_loop(move || {
        crate::with_hwnd(owner, move |c| c.pick_guarded(at, what));
    });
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

/// A click on the guard never makes it (or the app) the active window; everything else is the default (a click
/// is dropped), but a pick hears of it.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    if let Some(what) = did(msg, w) {
        tell(hwnd, msg, l, what);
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
}

fn origin_of(owner: isize) -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: a plain query on our own window.
    (unsafe { ClientToScreen(owner as HWND, &raw mut p) } != 0).then_some((p.x, p.y))
}

impl ClickGuard {
    /// Its window (the e2e's look at the order of the windows over the page).
    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }

    /// Shows a guard over `area` (client px of `owner`), now, without the focus. Err with a reason when no window
    /// could be shown, or the area is empty.
    pub fn show(owner: isize, area: (i32, i32, i32, i32)) -> Result<ClickGuard, &'static str> {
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
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(ClickGuard { hwnd, area, origin })
        }
    }

    /// Still over `area` of `owner`: moved there when the area or the owner moved. False when it could not be.
    pub fn follow(&mut self, owner: isize, area: (i32, i32, i32, i32)) -> bool {
        let Some(origin) = origin_of(owner) else {
            return false;
        };
        if (area, origin) == (self.area, self.origin) {
            return true;
        }
        // SAFETY: our own window.
        let ok = unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOP,
                origin.0 + area.0,
                origin.1 + area.1,
                area.2,
                area.3,
                SWP_NOACTIVATE,
            )
        } != 0;
        if ok {
            (self.area, self.origin) = (area, origin);
        }
        ok
    }

    /// A click at the shares `x`, `y` of it, as Windows delivers one (e2e).
    pub fn click_e2e(&self, x: f32, y: f32) {
        let px = |share: f32, span: i32| ((share * span as f32) as i32 & 0xFFFF) as isize;
        let l = px(x, self.area.2) | (px(y, self.area.3) << 16);
        // SAFETY: a posted message to our own window.
        unsafe {
            PostMessageW(self.hwnd, WM_LBUTTONDOWN, 1, l);
            PostMessageW(self.hwnd, WM_LBUTTONUP, 0, l);
        }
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
        assert!(wanted(Phase::Capturing(3), false));
        assert!(wanted(Phase::Covering(3), false));
        assert!(!wanted(Phase::Live, false));
        assert!(!wanted(Phase::Still, false));
        assert!(!wanted(Phase::Hidden, false));
        // Live for a pick's scroll: the page must not get the click. The still has the pick's own layer.
        assert!(wanted(Phase::Live, true));
        assert!(!wanted(Phase::Still, true));
    }

    #[test]
    fn the_wheel_on_the_guard_is_slint_s() {
        let turn = |d: i16| (d as u16 as usize) << 16;
        assert_eq!(did(WM_MOUSEWHEEL, turn(-120)), Some(Did::Wheel(0.0, -60.0)));
        assert_eq!(did(WM_MOUSEHWHEEL, turn(120)), Some(Did::Wheel(-60.0, 0.0)));
        assert_eq!(did(WM_LBUTTONDOWN, 1), Some(Did::Click));
        assert_eq!(did(WM_MOUSEACTIVATE, 0), None);
        assert_eq!(words(0xFFFE_0005_u32 as i32 as isize), (5, -2));
    }
}
