//! The Win32 system caret: where the typing point is, for Windows Magnifier, Narrator and the other tools that follow
//! it (copied from Flare's `flare-win/src/system_caret.rs`, its issue #70; the macOS and blink parts left out). The
//! terminal draws its own cursor, so the caret is made hidden; Windows still reports its place (`GetGUIThreadInfo`'s
//! `rcCaret`) and fires the `OBJID_CARET` location events itself (no `NotifyWinEvent` is needed, as in Flare).
//!
//! The rules live in [`CaretPlan`], which only says which calls to make, so they are tested without a window. The
//! calls run on the thread that owns the window (the UI thread): a caret belongs to a thread, and only one exists
//! for it at a time.

#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateCaret, DestroyCaret, HideCaret, SetCaretPos,
};

/// The caret's width in physical pixels. Thin on purpose: a tool may ignore a caret as wide as a whole cell or line.
pub const CARET_W: i32 = 2;

/// One call to make, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaretOp {
    /// `CreateCaret` with this height (and [`CARET_W`]), then `HideCaret`.
    Create { h: i32 },
    /// `SetCaretPos`, in the window's client area, physical pixels.
    Move { x: i32, y: i32 },
    /// `DestroyCaret`.
    Destroy,
}

/// What the caret is and where it is wanted. Calls are planned on a change only: a frame that leaves the cursor where
/// it was makes none.
#[derive(Debug, Default)]
pub struct CaretPlan {
    focused: bool,
    /// The cell's top-left and height, as last placed (kept while the window is away, for its return).
    want: Option<(i32, i32, i32)>,
    /// The height of the caret that exists now, if one does.
    made: Option<i32>,
    /// Where the existing caret was last moved.
    at: Option<(i32, i32)>,
}

impl CaretPlan {
    /// The window gained or lost the keyboard focus.
    pub fn focus(&mut self, on: bool) -> Vec<CaretOp> {
        self.focused = on;
        if on {
            return self.sync();
        }
        let mut ops = Vec::new();
        if self.made.take().is_some() {
            ops.push(CaretOp::Destroy);
        }
        self.at = None;
        ops
    }

    /// The cursor's cell is at (`x`, `y`), `h` tall, in the window's client area (physical pixels).
    pub fn place(&mut self, x: i32, y: i32, h: i32) -> Vec<CaretOp> {
        self.want = Some((x, y, h.max(1)));
        if !self.focused {
            return Vec::new();
        }
        self.sync()
    }

    /// A caret exists now.
    pub fn made(&self) -> bool {
        self.made.is_some()
    }

    /// A planned call failed (or Windows lost the caret: another window of the thread's input queue made its own):
    /// the plan forgets the caret, so the next sync makes it again and moves it.
    pub fn failed(&mut self) {
        self.made = None;
        self.at = None;
    }

    fn sync(&mut self) -> Vec<CaretOp> {
        let Some((x, y, h)) = self.want else {
            return Vec::new();
        };
        let mut ops = Vec::new();
        if self.made != Some(h) {
            if self.made.is_some() {
                ops.push(CaretOp::Destroy);
            }
            ops.push(CaretOp::Create { h });
            self.made = Some(h);
            self.at = None;
        }
        if self.at != Some((x, y)) {
            ops.push(CaretOp::Move { x, y });
            self.at = Some((x, y));
        }
        ops
    }
}

/// True when `hwnd` has the keyboard focus of the calling thread (the UI thread, for the app's windows).
#[cfg(windows)]
pub fn has_focus(hwnd: isize) -> bool {
    // SAFETY: a plain query of the calling thread's focus.
    unsafe { GetFocus() as isize == hwnd }
}

/// The thread that made `hwnd`, and the calling thread (a caret can be made only in a window of the caller's own
/// thread; logged with a failed call).
#[cfg(windows)]
pub fn threads_of(hwnd: isize) -> (u32, u32) {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    // SAFETY: plain queries; a stale handle gives 0.
    unsafe {
        (
            GetWindowThreadProcessId(hwnd as HWND, std::ptr::null_mut()),
            GetCurrentThreadId(),
        )
    }
}

/// A planned call that failed, and the last error Windows gave for it (at least 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretFail {
    pub op: CaretOp,
    pub code: u32,
}

/// Makes the planned calls for `hwnd`. Call on the thread that owns the window. Gives the first call that failed, if
/// one did (the rest still run). A `Destroy` never fails: no caret left to destroy is what it is for.
#[cfg(windows)]
pub fn apply(hwnd: isize, ops: &[CaretOp]) -> Option<CaretFail> {
    use windows_sys::Win32::Foundation::GetLastError;
    let mut failed = None;
    for &op in ops {
        // SAFETY: plain calls on the caller's own window and thread; a stale handle or a missing caret just fails.
        unsafe {
            let ok = match op {
                CaretOp::Create { h } => {
                    let ok = CreateCaret(hwnd as HWND, std::ptr::null_mut(), CARET_W, h) != 0;
                    if ok {
                        HideCaret(hwnd as HWND);
                    }
                    ok
                }
                CaretOp::Move { x, y } => SetCaretPos(x, y) != 0,
                CaretOp::Destroy => {
                    DestroyCaret();
                    true
                }
            };
            if !ok && failed.is_none() {
                failed = Some(CaretFail {
                    op,
                    code: GetLastError().max(1),
                });
            }
        }
    }
    failed
}

/// What this thread's caret is, as Windows has it (`GetGUIThreadInfo`, what a magnifier reads): its window and
/// rectangle (left, top, right, bottom, client px). None when the call fails.
#[cfg(windows)]
pub fn read_own() -> Option<(isize, [i32; 4])> {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
    // SAFETY: a zeroed GUITHREADINFO with its size set is what the call asks for.
    unsafe {
        let mut g: GUITHREADINFO = std::mem::zeroed();
        g.cbSize = u32::try_from(size_of::<GUITHREADINFO>()).unwrap_or(0);
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut g) == 0 {
            return None;
        }
        let r = g.rcCaret;
        Some((g.hwndCaret as isize, [r.left, r.top, r.right, r.bottom]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_made_before_the_window_has_the_focus() {
        let mut p = CaretPlan::default();
        assert!(p.place(10, 20, 18).is_empty());
        assert_eq!(
            p.focus(true),
            vec![CaretOp::Create { h: 18 }, CaretOp::Move { x: 10, y: 20 }]
        );
        assert!(p.made());
    }

    #[test]
    fn a_focus_with_no_place_yet_waits_for_the_first_frame() {
        let mut p = CaretPlan::default();
        assert!(p.focus(true).is_empty());
        assert_eq!(
            p.place(1, 2, 18),
            vec![CaretOp::Create { h: 18 }, CaretOp::Move { x: 1, y: 2 }]
        );
    }

    #[test]
    fn a_frame_that_leaves_the_cursor_makes_no_call() {
        let mut p = CaretPlan::default();
        p.focus(true);
        p.place(10, 20, 18);
        assert!(p.place(10, 20, 18).is_empty());
        assert_eq!(p.place(19, 20, 18), vec![CaretOp::Move { x: 19, y: 20 }]);
    }

    #[test]
    fn a_new_cell_height_makes_the_caret_again() {
        let mut p = CaretPlan::default();
        p.focus(true);
        p.place(10, 20, 18);
        assert_eq!(
            p.place(10, 20, 27),
            vec![
                CaretOp::Destroy,
                CaretOp::Create { h: 27 },
                CaretOp::Move { x: 10, y: 20 }
            ]
        );
    }

    #[test]
    fn losing_the_focus_destroys_it_and_coming_back_puts_it_where_the_cursor_went() {
        let mut p = CaretPlan::default();
        p.focus(true);
        p.place(10, 20, 18);
        assert_eq!(p.focus(false), vec![CaretOp::Destroy]);
        assert!(!p.made());
        assert!(p.place(30, 40, 18).is_empty(), "no caret while away");
        assert!(p.focus(false).is_empty(), "nothing left to destroy");
        assert_eq!(
            p.focus(true),
            vec![CaretOp::Create { h: 18 }, CaretOp::Move { x: 30, y: 40 }]
        );
    }

    #[test]
    fn telling_the_same_focus_again_makes_no_call() {
        let mut p = CaretPlan::default();
        p.focus(true);
        p.place(10, 20, 18);
        assert!(p.focus(true).is_empty());
        p.focus(false);
        assert!(p.focus(false).is_empty());
    }

    #[test]
    fn a_failed_call_is_made_again_at_the_next_sync() {
        let mut p = CaretPlan::default();
        p.focus(true);
        p.place(10, 20, 18);
        p.failed();
        assert!(!p.made());
        assert_eq!(
            p.place(10, 20, 18),
            vec![CaretOp::Create { h: 18 }, CaretOp::Move { x: 10, y: 20 }],
            "the same cell is planned again"
        );
        assert!(p.place(10, 20, 18).is_empty());
    }

    #[test]
    fn a_zero_height_is_one_pixel() {
        let mut p = CaretPlan::default();
        p.focus(true);
        assert_eq!(p.place(0, 0, 0)[0], CaretOp::Create { h: 1 });
    }

    /// What a magnifier reads of this thread: the caret's window and rectangle (`GetGUIThreadInfo`).
    #[cfg(windows)]
    fn read_caret() -> (isize, (i32, i32, i32, i32)) {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
        // SAFETY: a zeroed GUITHREADINFO with its size set is what the call asks for.
        unsafe {
            let mut g: GUITHREADINFO = std::mem::zeroed();
            g.cbSize = size_of::<GUITHREADINFO>() as u32;
            assert_ne!(GetGUIThreadInfo(GetCurrentThreadId(), &mut g), 0);
            let r = g.rcCaret;
            (g.hwndCaret as isize, (r.left, r.top, r.right, r.bottom))
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_calls_report_a_thin_hidden_caret_where_the_cell_is() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a hidden popup of a system class, owned by this test's thread and destroyed below.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                200,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "a test window");
        let hwnd = hwnd as isize;
        let mut p = CaretPlan::default();
        p.focus(true);
        assert_eq!(apply(hwnd, &p.place(5, 7, 18)), None);
        assert_eq!(read_caret(), (hwnd, (5, 7, 5 + CARET_W, 25)));
        assert_eq!(apply(hwnd, &p.place(22, 7, 18)), None);
        assert_eq!(
            read_caret().1,
            (22, 7, 22 + CARET_W, 25),
            "it follows the cursor"
        );
        // Windows loses the caret (another window of the queue destroys it): the plan, told, makes it again.
        // SAFETY: this thread's caret.
        unsafe {
            DestroyCaret();
        }
        assert_eq!(read_caret().0, 0);
        p.failed();
        assert_eq!(apply(hwnd, &p.place(22, 7, 18)), None);
        assert_eq!(read_caret(), (hwnd, (22, 7, 22 + CARET_W, 25)));
        assert_eq!(apply(hwnd, &p.focus(false)), None);
        assert_eq!(read_caret().0, 0, "no caret once the focus is gone");
        // SAFETY: the window made above, on this thread.
        unsafe {
            DestroyWindow(hwnd as HWND);
        }
    }
}
