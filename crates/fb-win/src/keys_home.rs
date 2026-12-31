//! The keys go back where they were when the person comes back to the window. Windows itself gives them to the main
//! window, never to a child of it: a page that was typed or played in stood without keys until it was clicked (Max,
//! 2026-12-30: Space did nothing on a video after a switch to another window).
//!
//! The window procedure notes which child (a page's or the chat's window) has the keys when the window stops being
//! active, and gives them to that same child when it is active again. With no child noted (the address field, the
//! find bar or the terminal had the keys: the window draws these itself) nothing is moved. A small window of the app's own owned by this one
//! (the centered bar, the quick message bar) gives the keys back by rules of its own, so nothing is noted for it. The
//! engine's windows are owned by this one too, but give nothing back (its downloads window, 2026-12-31): they count as
//! any other window.
//!
//! That downloads window also takes the front from another program when Windows lets it, and once it is closed this
//! window would keep it: the front goes back to the program that had it ([`download_starts`], [`engine_window_closed`]).
//!
//! A window that is minimised loses the keys before it is told anything, so the child is also kept as it gets them
//! ([`seen`], from the engine's word that a view has the keys).

/// What was noted when the window stopped being active: nothing, or the child to give the keys to.
pub fn note(child_had_keys: Option<isize>, to_own_window: bool) -> Option<isize> {
    child_had_keys.filter(|_| !to_own_window)
}

#[cfg(windows)]
mod os {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GW_OWNER, GetAncestor, GetForegroundWindow, GetWindow, GetWindowThreadProcessId,
        IsChild, IsIconic, IsWindowVisible, PostMessageW, SIZE_MINIMIZED, SetForegroundWindow,
        WA_ACTIVE, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
        WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_POINTERDOWN, WM_RBUTTONDOWN, WM_SETFOCUS, WM_SIZE,
        WM_TOUCH, WM_XBUTTONDOWN,
    };

    const SUBCLASS_ID: usize = 0x4642_4B48;

    /// Posted to the window as it is activated: the keys go to the child once Windows is done. During the activation it
    /// moves them to the window again, more than once for a minimised one (traced 2026-12-30). A posted message
    /// still comes before the next key or click.
    const GIVE: u32 = WM_APP + 0x0B48;

    /// Posted to the window as it is activated because the engine's window over it closed.
    const GIVE_FRONT: u32 = WM_APP + 0x0B49;

    /// How long after the close an activation is still put down to it.
    const CLOSING: Duration = Duration::from_millis(500);

    thread_local! {
        /// Another program's window that was in front as the last download started.
        static FRONT: Cell<isize> = const { Cell::new(0) };
        /// When the engine's downloads window was last closed.
        static CLOSED: Cell<Option<Instant>> = const { Cell::new(None) };
        /// The child each main window gives the keys to when it next gets them.
        static NOTED: RefCell<BTreeMap<isize, isize>> = const { RefCell::new(BTreeMap::new()) };
        /// The child each main window last saw get the keys, until the main window itself has them.
        static HOLDER: RefCell<BTreeMap<isize, isize>> = const { RefCell::new(BTreeMap::new()) };
    }

    /// A child of one of the main windows got the keys just now.
    pub fn seen() {
        // SAFETY: plain queries.
        let (has, root) = unsafe {
            let has = GetFocus();
            (has, GetAncestor(has, GA_ROOT))
        };
        if !root.is_null() && root != has {
            HOLDER.with(|m| m.borrow_mut().insert(root as isize, has as isize));
        }
    }

    /// A download starts: which other program is in front, if one is.
    pub fn download_starts() {
        // SAFETY: plain queries.
        let front = unsafe { GetForegroundWindow() };
        // SAFETY: as above.
        let other = !front.is_null() && !unsafe { ours(front) };
        FRONT.set(if other { front as isize } else { 0 });
    }

    /// The app closed the engine's downloads window.
    pub fn engine_window_closed() {
        CLOSED.set(Some(Instant::now()));
    }

    /// Whether `w` is a window of this process.
    unsafe fn ours(w: HWND) -> bool {
        let mut pid = 0;
        // SAFETY: a plain query; `pid` is a valid out value.
        unsafe { GetWindowThreadProcessId(w, &raw mut pid) };
        pid == std::process::id()
    }

    /// Gives the keys to the child noted for the main window `h`, if the window itself has them. A window still minimised
    /// keeps what is noted for its next activation.
    fn give(h: HWND) {
        // SAFETY: plain window-manager calls on our own window; a window that is gone by now is no child of it.
        unsafe {
            if IsIconic(h) == 0
                && let Some(child) = NOTED.with(|n| n.borrow_mut().remove(&(h as isize)))
            {
                let c = child as HWND;
                if IsChild(h, c) != 0 && IsWindowVisible(c) != 0 && GetFocus() == h {
                    SetFocus(c);
                    seen();
                }
            }
        }
    }

    /// The app gives the keys to the main window `hwnd` itself (the address field, a bar): nothing noted before counts.
    pub fn take(hwnd: isize) {
        NOTED.with(|n| n.borrow_mut().remove(&hwnd));
        HOLDER.with(|m| m.borrow_mut().remove(&hwnd));
        // SAFETY: SetFocus on our own live window, from its own thread.
        unsafe { SetFocus(hwnd as HWND) };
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
                let child = if has.is_null() {
                    HOLDER.with(|m| m.borrow().get(&me).copied())
                } else {
                    (IsChild(h, has) != 0).then_some(has as isize)
                };
                let own = l != 0 && GetWindow(l as HWND, GW_OWNER) == h && ours(l as HWND);
                (child, own)
            };
            NOTED.with(|n| {
                let mut n = n.borrow_mut();
                match super::note(has, own) {
                    Some(c) => n.insert(me, c),
                    None => n.remove(&me),
                }
            });
        }
        if msg == WM_SIZE
            && w as u32 == SIZE_MINIMIZED
            && let Some(child) = HOLDER.with(|m| m.borrow().get(&me).copied())
        {
            NOTED.with(|n| n.borrow_mut().insert(me, child));
        }
        if msg == GIVE {
            give(h);
            return 0;
        }
        if msg == GIVE_FRONT {
            let front = FRONT.take() as HWND;
            // SAFETY: a window that is gone by now is refused.
            unsafe {
                if !front.is_null() && GetForegroundWindow() == h {
                    SetForegroundWindow(front);
                }
            }
            return 0;
        }
        // The click that brought the window to the front is handled before the posted message: the child has the keys
        // first, so what the click then picks (the address field) keeps them.
        if matches!(
            msg,
            WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_XBUTTONDOWN
                | WM_NCLBUTTONDOWN
                | WM_POINTERDOWN
                | WM_TOUCH
        ) {
            give(h);
        }
        if msg == WM_ACTIVATE && (w & 0xFFFF) as u32 != WA_INACTIVE {
            // Not by a click of the person's: the engine's window over this one closed.
            let by_close = (w & 0xFFFF) as u32 == WA_ACTIVE
                && CLOSED.take().is_some_and(|t| t.elapsed() < CLOSING);
            // SAFETY: plain queries and messages to our own window.
            unsafe {
                if by_close && FRONT.get() != 0 {
                    PostMessageW(h, GIVE_FRONT, 0, 0);
                }
                let has = GetFocus();
                if !has.is_null() && IsChild(h, has) != 0 {
                    NOTED.with(|n| n.borrow_mut().insert(me, has as isize));
                }
                if NOTED.with(|n| n.borrow().contains_key(&me)) {
                    PostMessageW(h, GIVE, 0, 0);
                }
            }
        }
        if msg == WM_SETFOCUS || msg == WM_NCDESTROY {
            HOLDER.with(|m| m.borrow_mut().remove(&me));
        }
        if msg == WM_NCDESTROY {
            NOTED.with(|n| n.borrow_mut().remove(&me));
        }
        // SAFETY: the next procedure in the chain, with the same arguments.
        let r = unsafe { DefSubclassProc(h, msg, w, l) };
        if msg == WM_KILLFOCUS {
            seen();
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
pub use os::{download_starts, engine_window_closed, install, seen, take};

#[cfg(not(windows))]
pub fn install(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn seen() {}

#[cfg(not(windows))]
pub fn download_starts() {}

#[cfg(not(windows))]
pub fn engine_window_closed() {}

#[cfg(not(windows))]
pub fn take(_hwnd: isize) {}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetActiveWindow, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PM_REMOVE, PeekMessageW, SW_MINIMIZE,
        SW_RESTORE, SendMessageW, ShowWindow, WM_LBUTTONDOWN, WS_CHILD, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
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

    /// The messages posted to this thread's windows.
    fn pump() {
        // SAFETY: an empty message is filled in by the call; only this thread's own messages.
        unsafe {
            let mut m = std::mem::zeroed();
            while PeekMessageW(&raw mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&raw const m);
            }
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
                pump();
                assert_eq!(GetFocus(), had, "who had the keys has them again");
            }
            // Minimised: Windows takes the keys first and says so later.
            for had in [chat, page] {
                SetFocus(had);
                super::seen();
                ShowWindow(main, SW_MINIMIZE);
                assert_ne!(GetFocus(), had);
                ShowWindow(main, SW_RESTORE);
                pump();
                SetFocus(main);
                assert_eq!(
                    GetFocus(),
                    main,
                    "asked for by the app: the window keeps them"
                );
                ShowWindow(main, SW_MINIMIZE);
                ShowWindow(main, SW_RESTORE);
                pump();
                assert_eq!(GetFocus(), main, "the window had them itself");
                SetFocus(had);
                super::seen();
                ShowWindow(main, SW_MINIMIZE);
                ShowWindow(main, SW_RESTORE);
                pump();
                assert_eq!(GetFocus(), had, "the view has them again");
            }
            // Back by a click on the address field: it is handled before the posted message, and the field keeps the keys.
            SetFocus(page);
            SetActiveWindow(other);
            SetActiveWindow(main);
            SendMessageW(main, WM_LBUTTONDOWN, 0, 0);
            assert_eq!(
                GetFocus(),
                page,
                "a click on anything else leaves the keys with the page"
            );
            super::take(main as isize);
            pump();
            assert_eq!(GetFocus(), main);
            // Back because the app asks for the address field.
            SetFocus(page);
            SetActiveWindow(other);
            SetActiveWindow(main);
            super::take(main as isize);
            pump();
            assert_eq!(GetFocus(), main);
            // The window's own bar: it gives the keys back by its own rules.
            SetFocus(page);
            SetActiveWindow(bar);
            SetActiveWindow(main);
            pump();
            assert_eq!(GetFocus(), main);
            // A page that is gone by now is left alone.
            SetFocus(page);
            SetActiveWindow(other);
            DestroyWindow(page);
            SetActiveWindow(main);
            pump();
            assert_eq!(GetFocus(), main);
            for w in [bar, other, main] {
                DestroyWindow(w);
            }
        }
    }
}
