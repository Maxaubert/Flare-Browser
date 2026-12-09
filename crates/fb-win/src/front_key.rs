//! One key the window takes from Windows itself while it is in front (docs/quick-message.md 2.1, Max 2026-12-09: "make
//! sure it works on every page overriding whatever keybind it has by default"): the quick message bar's key is
//! registered as a hot key (`RegisterHotKey`) only while the main window is the active window and nothing in it wants
//! the key as typing, and unregistered at once when the window stops being in front. Windows hands a hot key to its
//! window before any window, input method or page sees the key, so a page, a focused field, a frame or the engine's
//! own key handling cannot keep it. It is never a key for the whole desktop: another app in front gets it as usual.
//!
//! The rules live in [`Plan`], which only says which calls to make, so they are tested without a window. The window
//! procedure ([`install`]) passes on `WM_HOTKEY` and the window's activation through a function the app gives; it
//! unregisters the key itself as soon as the window's thread handles its deactivation (`WM_ACTIVATE`), before the app
//! hears of it. A UI thread that is busy then keeps the key until it pumps its messages again; a press that arrives
//! after another window came to the front is ignored by the app (it looks which window is in front).

/// A key as Windows registers it: its `MOD_*` flags (`MOD_NOREPEAT` included) and its virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub mods: u32,
    pub vk: u32,
}

/// `MOD_ALT`, `MOD_CONTROL`, `MOD_SHIFT` and `MOD_NOREPEAT`.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_NOREPEAT: u32 = 0x4000;

/// The hot key's id on the window (any value in 0x0000 to 0xBFFF).
pub const HOTKEY_ID: i32 = 0x0FB1;

impl Combo {
    /// The key with these modifiers; a held key does not repeat it.
    pub fn new(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Self {
        let mut mods = MOD_NOREPEAT;
        if ctrl {
            mods |= MOD_CONTROL;
        }
        if shift {
            mods |= MOD_SHIFT;
        }
        if alt {
            mods |= MOD_ALT;
        }
        Self { mods, vk }
    }
}

/// One call to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Register(Combo),
    Unregister,
}

/// What is registered and what failed. Calls are planned on a change only.
#[derive(Debug, Default)]
pub struct Plan {
    /// The key registered now.
    pub registered: Option<Combo>,
    /// A key Windows refused (another program holds it): not asked again until the window was away from the front.
    pub refused: Option<Combo>,
}

impl Plan {
    /// The calls that make `want` (None: no key) the registered one. `want` is the key while the window is in front
    /// and nothing in it wants the key as typing, else None.
    pub fn step(&mut self, want: Option<Combo>) -> Vec<Op> {
        if want.is_none() {
            // Away from the front (or blocked): a refused key may be free next time.
            self.refused = None;
        }
        if want == self.registered || (want.is_some() && want == self.refused) {
            return Vec::new();
        }
        let mut ops = Vec::new();
        if self.registered.take().is_some() {
            ops.push(Op::Unregister);
        }
        if let Some(c) = want {
            ops.push(Op::Register(c));
        }
        ops
    }

    /// The answer to a [`Op::Register`]: Windows took the key, or refused it.
    pub fn registered(&mut self, c: Combo, ok: bool) {
        if ok {
            self.registered = Some(c);
            self.refused = None;
        } else {
            self.registered = None;
            self.refused = Some(c);
        }
    }

    /// The window procedure unregistered the key itself (the window stopped being active).
    pub fn dropped(&mut self) {
        self.registered = None;
        self.refused = None;
    }
}

/// What the window procedure passes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The hot key was pressed.
    Pressed,
    /// The window became active (true) or stopped being active (false; the key is unregistered already).
    Active(bool),
}

#[cfg(windows)]
mod os {
    use super::{Combo, Event, HOTKEY_ID};
    use std::cell::Cell;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{WA_INACTIVE, WM_ACTIVATE, WM_HOTKEY};

    const SUBCLASS_ID: usize = 0x4642_484B;

    thread_local! {
        /// The app's function for the window procedure's events (one main window per process).
        static SINK: Cell<Option<fn(Event)>> = const { Cell::new(None) };
    }

    unsafe extern "system" fn proc_(
        h: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        let sink = SINK.with(Cell::get);
        if msg == WM_HOTKEY && w as i32 == HOTKEY_ID {
            if let Some(f) = sink {
                f(Event::Pressed);
            }
            return 0;
        }
        if msg == WM_ACTIVATE {
            let active = (w & 0xFFFF) as u32 != WA_INACTIVE;
            if !active {
                // At once, here: another app is in front now and must get the key.
                // SAFETY: our own window and id; unregistering a key that is not registered only fails.
                unsafe { UnregisterHotKey(h, HOTKEY_ID) };
            }
            if let Some(f) = sink {
                f(Event::Active(active));
            }
        }
        // SAFETY: the next procedure in the chain, with the same arguments.
        unsafe { DefSubclassProc(h, msg, w, l) }
    }

    /// Listens on the main window for the hot key and its activation, passing them to `sink` (from the window
    /// procedure: `sink` must not call back into the window synchronously).
    pub fn install(hwnd: isize, sink: fn(Event)) -> bool {
        SINK.with(|s| s.set(Some(sink)));
        // SAFETY: subclasses a window of this process from its own thread; the procedure is a plain function.
        unsafe { SetWindowSubclass(hwnd as HWND, Some(proc_), SUBCLASS_ID, 0) != 0 }
    }

    /// Registers the key on the window: false when Windows refused it (another program holds it).
    pub fn register(hwnd: isize, c: Combo) -> bool {
        // SAFETY: our own window, on its own thread.
        unsafe { RegisterHotKey(hwnd as HWND, HOTKEY_ID, c.mods, c.vk) != 0 }
    }

    pub fn unregister(hwnd: isize) {
        // SAFETY: as above.
        unsafe { UnregisterHotKey(hwnd as HWND, HOTKEY_ID) };
    }

    /// Posts a `WM_HOTKEY` for the key to the window, as Windows does when it is pressed (the e2e's way in: a real
    /// hot key cannot be pressed on its hidden desktop).
    pub fn post_pressed(hwnd: isize) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
        // SAFETY: a plain post to our own window.
        unsafe { PostMessageW(hwnd as HWND, WM_HOTKEY, HOTKEY_ID as usize, 0) != 0 }
    }

    /// The virtual-key code Windows has for the key with this scan code on the layout in use.
    pub fn vk_of_scan(scan: u32) -> u32 {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK_EX, MapVirtualKeyW};
        // SAFETY: plain values; reads the thread's keyboard layout.
        unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) }
    }
}

#[cfg(windows)]
pub use os::{install, post_pressed, register, unregister, vk_of_scan};

/// The calls against Windows itself, on a message-only window of the test's own thread. The key is one nobody else
/// uses (Ctrl+Alt+Shift+F24, every modifier flag), never Ctrl+Space: a hot key belongs to the whole session, and the
/// person's own browser may hold that one.
#[cfg(all(test, windows))]
mod os_tests {
    use super::*;
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::{GetLastError, HWND};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG,
        PM_REMOVE, PeekMessageW, RegisterClassW, SendMessageW, WA_ACTIVE, WA_INACTIVE, WM_ACTIVATE,
        WNDCLASSW,
    };

    /// `ERROR_HOTKEY_ALREADY_REGISTERED`: another program holds the key (the test then has nothing to check).
    const ALREADY_HELD: u32 = 1409;
    const F24: u32 = 0x87;

    thread_local! {
        static SEEN: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    }

    fn sink(e: Event) {
        SEEN.with(|s| s.borrow_mut().push(e));
    }

    fn message_window() -> HWND {
        let class: Vec<u16> = "FlareBrowser.FrontKeyTest\0".encode_utf16().collect();
        // SAFETY: registers a class of this process (a repeat registration fails harmlessly) and makes a message-only
        // window on this thread: never shown, never in front.
        unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(DefWindowProcW);
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        }
    }

    fn pump() {
        // SAFETY: plain message pumping on this thread's own queue.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
    }

    #[test]
    fn windows_takes_the_key_hands_it_on_and_drops_it_on_deactivation() {
        let h = message_window();
        assert!(!h.is_null(), "no test window");
        let hwnd = h as isize;
        assert!(install(hwnd, sink), "the window's listener");
        let combo = Combo::new(F24, true, true, true);
        assert_eq!(combo.mods, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT);
        if !register(hwnd, combo) {
            // SAFETY: reads this thread's last error.
            let e = unsafe { GetLastError() };
            // SAFETY: our own window.
            unsafe { DestroyWindow(h) };
            assert_eq!(e, ALREADY_HELD, "RegisterHotKey refused {combo:?}");
            eprintln!("skipped: another program holds Ctrl+Alt+Shift+F24");
            return;
        }
        // The key's message reaches the app's function.
        assert!(post_pressed(hwnd));
        pump();
        assert_eq!(SEEN.with(|s| s.borrow().clone()), vec![Event::Pressed]);
        // Active again: passed on, the key kept.
        // SAFETY: sends to our own window on its own thread.
        unsafe { SendMessageW(h, WM_ACTIVATE, WA_ACTIVE as usize, 0) };
        // Deactivated: the procedure drops the key before the app hears of it.
        // SAFETY: as above.
        unsafe { SendMessageW(h, WM_ACTIVATE, WA_INACTIVE as usize, 0) };
        // (Windows' own handling of the sent activation can pass on one more `Active(true)`.)
        let seen = SEEN.with(|s| s.borrow().clone());
        assert_eq!(seen.first(), Some(&Event::Pressed), "{seen:?}");
        assert!(seen.contains(&Event::Active(true)), "{seen:?}");
        assert_eq!(seen.last(), Some(&Event::Active(false)), "{seen:?}");
        // SAFETY: our own window and id.
        let was_there = unsafe { UnregisterHotKey(h, HOTKEY_ID) } != 0;
        assert!(
            !was_there,
            "the key was still registered after deactivation"
        );
        // Free again: it registers once more, and goes.
        assert!(register(hwnd, combo), "the key was not given back");
        unregister(hwnd);
        // SAFETY: as above.
        assert_eq!(unsafe { UnregisterHotKey(h, HOTKEY_ID) }, 0);
        // SAFETY: our own window.
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn the_key_left_of_one_has_a_code_on_the_layout_in_use() {
        // Scan code 0x29 (the key left of 1). Its code is the layout's (0xC0 on US, 0xDC on Norwegian): only
        // that it has one is checked.
        assert_ne!(vk_of_scan(0x29), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL_SPACE: Combo = Combo {
        mods: MOD_CONTROL | MOD_NOREPEAT,
        vk: 0x20,
    };

    #[test]
    fn a_combo_carries_its_modifiers_and_never_repeats() {
        assert_eq!(Combo::new(0x20, true, false, false), CTRL_SPACE);
        assert_eq!(
            Combo::new(0x71, false, true, true).mods,
            MOD_SHIFT | MOD_ALT | MOD_NOREPEAT
        );
    }

    #[test]
    fn the_key_is_registered_only_while_wanted() {
        let mut p = Plan::default();
        assert_eq!(p.step(None), vec![], "nothing to drop at first");
        assert_eq!(p.step(Some(CTRL_SPACE)), vec![Op::Register(CTRL_SPACE)]);
        p.registered(CTRL_SPACE, true);
        assert_eq!(
            p.step(Some(CTRL_SPACE)),
            vec![],
            "no call while nothing changes"
        );
        // Away from the front, the terminal has the keys, or a key is being recorded: dropped.
        assert_eq!(p.step(None), vec![Op::Unregister]);
        assert_eq!(p.step(None), vec![]);
        // Back in front.
        assert_eq!(p.step(Some(CTRL_SPACE)), vec![Op::Register(CTRL_SPACE)]);
        p.registered(CTRL_SPACE, true);
        // Another key set on the settings page: the old one goes first.
        let f2 = Combo::new(0x71, false, false, false);
        assert_eq!(p.step(Some(f2)), vec![Op::Unregister, Op::Register(f2)]);
    }

    #[test]
    fn a_refused_key_is_asked_again_only_after_the_window_was_away() {
        let mut p = Plan::default();
        assert_eq!(p.step(Some(CTRL_SPACE)), vec![Op::Register(CTRL_SPACE)]);
        p.registered(CTRL_SPACE, false);
        assert_eq!(p.registered, None);
        assert_eq!(p.step(Some(CTRL_SPACE)), vec![], "not asked on every sync");
        assert_eq!(p.step(None), vec![]);
        assert_eq!(p.step(Some(CTRL_SPACE)), vec![Op::Register(CTRL_SPACE)]);
    }

    #[test]
    fn the_window_procedure_drops_the_key_itself() {
        let mut p = Plan::default();
        p.step(Some(CTRL_SPACE));
        p.registered(CTRL_SPACE, true);
        p.dropped();
        assert_eq!(p.step(None), vec![], "already gone");
        assert_eq!(p.step(Some(CTRL_SPACE)), vec![Op::Register(CTRL_SPACE)]);
    }
}
