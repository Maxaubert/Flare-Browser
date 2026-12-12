//! A window's direct child windows from the top of the z-order down (PR 16): which view is drawn over which. The
//! toolbar popup's view must be above the page's view; the app logs this list after a popup opens, and the e2e
//! prints it when the popup's box shows the page.

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_CHILD, GW_HWNDNEXT, GetClassNameW, GetWindow, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible,
};

/// One child window: its handle, class, screen box (x, y, w, h), whether it is visible, and its process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub hwnd: isize,
    pub class: String,
    pub rect: (i32, i32, i32, i32),
    pub visible: bool,
    pub pid: u32,
}

/// The direct children of `parent`, topmost first. At most 64 (a loop guard).
pub fn children(parent: isize) -> Vec<Child> {
    let mut out = Vec::new();
    // SAFETY: GetWindow, GetClassNameW, GetWindowRect, IsWindowVisible and GetWindowThreadProcessId only read
    // window data; a handle that went away in between gives zeros, which is harmless here.
    unsafe {
        let mut h: HWND = GetWindow(parent as HWND, GW_CHILD);
        while !h.is_null() && out.len() < 64 {
            let mut buf = [0u16; 128];
            let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
            let class = String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)]);
            let mut r = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetWindowRect(h, &mut r);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            out.push(Child {
                hwnd: h as isize,
                class,
                rect: (r.left, r.top, r.right - r.left, r.bottom - r.top),
                visible: IsWindowVisible(h) != 0,
                pid,
            });
            h = GetWindow(h, GW_HWNDNEXT);
        }
    }
    out
}

/// The list in one line for a log: `class x,y wxh shown|hidden` per child, topmost first.
pub fn describe(children: &[Child]) -> String {
    children
        .iter()
        .map(|c| {
            format!(
                "{} {},{} {}x{} {}",
                c.class,
                c.rect.0,
                c.rect.1,
                c.rect.2,
                c.rect.3,
                if c.visible { "shown" } else { "hidden" }
            )
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_window_has_no_children() {
        assert!(children(0).is_empty());
        assert_eq!(describe(&[]), "");
    }

    #[test]
    fn the_line_names_each_child_topmost_first() {
        let c = |class: &str, visible| Child {
            hwnd: 1,
            class: class.into(),
            rect: (1, 2, 3, 4),
            visible,
            pid: 5,
        };
        assert_eq!(
            describe(&[c("Popup", true), c("Page", false)]),
            "Popup 1,2 3x4 shown > Page 1,2 3x4 hidden"
        );
    }
}
