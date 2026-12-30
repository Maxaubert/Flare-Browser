//! The keys go back where they were when the person comes back to the window. Windows itself gives them to the main
//! window, never to a child of it: a page that was typed or played in stood without keys until it was clicked (Max,
//! 2026-12-30: Space did nothing on a video after a switch to another window).
//!
//! The window procedure notes which child (a page's or the chat's window) has the keys when the window stops being
//! active, and gives them to that same child when the window next gets them. With no child noted (the address field, the
//! find bar or the terminal had the keys: the window draws these itself) nothing is moved. A small window owned by this one (the
//! centered bar, the quick message bar) gives the keys back by rules of its own, so nothing is noted for it.

/// What was noted when the window stopped being active: nothing, or the child to give the keys to.
pub fn note(child_had_keys: Option<isize>, to_own_window: bool) -> Option<isize> {
    child_had_keys.filter(|_| !to_own_window)
}

#[cfg(windows)]
mod os {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GetWindow, IsChild, IsWindowVisible, WA_INACTIVE, WM_ACTIVATE, WM_NCDESTROY,
        WM_SETFOCUS,
    };

    const SUBCLASS_ID: usize = 0x4642_4B48;

    thread_local! {
        /// The child each main window gives the keys to when it next gets them.
        static NOTED: RefCell<BTreeMap<isize, isize>> = const { RefCell::new(BTreeMap::new()) };
    }

    unsafe extern "system" fn proc_(
        h: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        let me = h as isize;
        if msg == WM_ACTIVATE && (w & 0xFFFF) as u32 == WA_INACTIVE {
            // SAFETY: plain queries; `l` is the window that comes, or null.
            let (has, own) = unsafe {
                let has = GetFocus();
                let child = !has.is_null() && IsChild(h, has) != 0;
                let own = l != 0 && GetWindow(l as HWND, GW_OWNER) == h;
                (child.then_some(has as isize), own)
            };
            NOTED.with(|n| {
                let mut n = n.borrow_mut();
                match super::note(has, own) {
                    Some(c) => n.insert(me, c),
                    None => n.remove(&me),
                }
            });
        }
        if msg == WM_NCDESTROY {
            NOTED.with(|n| n.borrow_mut().remove(&me));
        }
        // SAFETY: the next procedure in the chain, with the same arguments.
        let r = unsafe { DefSubclassProc(h, msg, w, l) };
        // After the window's own handling, which counts who has the keys.
        if msg == WM_SETFOCUS
            && let Some(child) = NOTED.with(|n| n.borrow_mut().remove(&me))
        {
            // SAFETY: plain window-manager calls; a window that is gone by now is no child of ours.
            unsafe {
                let c = child as HWND;
                if IsChild(h, c) != 0 && IsWindowVisible(c) != 0 && GetFocus() == h {
                    SetFocus(c);
                }
            }
        }
        r
    }

    /// Gives the keys back to the child that had them, each time the main window `hwnd` comes back to the front.
    pub fn install(hwnd: isize) -> bool {
        // SAFETY: subclasses a window of this process from its own thread; the procedure is a plain function.
        unsafe { SetWindowSubclass(hwnd as HWND, Some(proc_), SUBCLASS_ID, 0) != 0 }
    }
}

#[cfg(windows)]
pub use os::install;

#[cfg(not(windows))]
pub fn install(_hwnd: isize) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetActiveWindow, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        WS_VISIBLE,
    };

    /// A small window off the screen: `parent` is its parent (a child) or its owner (a pop-up).
    fn window(style: u32, parent: HWND) -> HWND {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a system class, on this thread; destroyed by the test.
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                style | WS_VISIBLE,
                -32000,
                -32000,
                10,
                10,
                parent,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        }
    }

    #[test]
    fn the_child_that_had_the_keys_gets_them_again() {
        let null = std::ptr::null_mut();
        let main = window(WS_POPUP, null);
        let page = window(WS_CHILD, main);
        let chat = window(WS_CHILD, main);
        let other = window(WS_POPUP, null);
        let bar = window(WS_POPUP, main);
        assert!(super::install(main as isize));
        // SAFETY: this thread's own windows.
        unsafe {
            for had in [page, chat, main] {
                SetActiveWindow(main);
                SetFocus(had);
                SetActiveWindow(other);
                assert_ne!(GetFocus(), had);
                SetActiveWindow(main);
                assert_eq!(GetFocus(), had, "who had the keys has them again");
            }
            // The window's own bar: it gives the keys back by its own rules.
            SetFocus(page);
            SetActiveWindow(bar);
            SetActiveWindow(main);
            assert_eq!(GetFocus(), main);
            // A page that is gone by now is left alone.
            SetFocus(page);
            SetActiveWindow(other);
            DestroyWindow(page);
            SetActiveWindow(main);
            assert_eq!(GetFocus(), main);
            for w in [bar, other, main] {
                DestroyWindow(w);
            }
        }
    }
}
