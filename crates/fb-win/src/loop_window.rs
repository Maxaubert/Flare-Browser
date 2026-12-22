//! winit's own hidden window, the one every wake-up of the event loop is posted to (`slint::quit_event_loop`,
//! `invoke_from_event_loop`). Its window procedure leaves `WM_CLOSE` to Windows, which destroys it: a close
//! sent to all of the app's windows then loses every later wake-up without an error, and the quit with them
//! (the process stays, idle and hidden). The window is shown as far as Windows knows, so such a close finds it.

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, TerminateProcess,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, EnumThreadWindows, GetClassNameW, IsWindowVisible, PostMessageW, WM_CLOSE,
};

/// The class winit 0.30 gives that window.
const WINIT_CLASS: &str = "Winit Thread Event Target";
const SUBCLASS_ID: usize = 0x4642; // "FB"

unsafe extern "system" fn keep(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_CLOSE {
        return 0;
    }
    // SAFETY: the arguments Windows gave this subclass, passed on unchanged.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> i32 {
    // SAFETY: `list` is the address of the Vec in `thread_windows`, alive for the whole enumeration.
    let list = unsafe { &mut *(list as *mut Vec<HWND>) };
    list.push(hwnd);
    1
}

/// The calling thread's top-level windows.
fn thread_windows() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    // SAFETY: the callback only uses `list` during the call.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect),
            (&raw mut list) as LPARAM,
        )
    };
    list
}

fn class_of(hwnd: HWND) -> String {
    let mut name = [0u16; 128];
    // SAFETY: a writable buffer with its length.
    let n = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..usize::try_from(n).unwrap_or(0)])
}

fn of_class(class: &str) -> impl Iterator<Item = HWND> {
    thread_windows()
        .into_iter()
        .filter(move |w| class_of(*w) == class)
}

fn guard_class(class: &str) -> bool {
    let mut found = false;
    for hwnd in of_class(class) {
        // SAFETY: a window of this thread; `keep` is a static function and takes no data.
        found |= unsafe { SetWindowSubclass(hwnd, Some(keep), SUBCLASS_ID, 0) } != 0;
    }
    found
}

/// Makes winit's window of this thread ignore `WM_CLOSE`. Call on the event loop's thread. False: not found.
pub fn guard() -> bool {
    guard_class(WINIT_CLASS)
}

/// Posts `WM_CLOSE` to one window (the e2e's close, as the title bar's X or Alt+F4 send it).
pub fn post_close(hwnd: isize) {
    // SAFETY: posting to a window that may be gone is only refused.
    unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
}

/// Posts `WM_CLOSE` to every shown top-level window of this thread (the e2e's "close all of the app's
/// windows"), winit's own first.
pub fn post_close_to_all() {
    let mut all = thread_windows();
    all.sort_by_key(|w| class_of(*w) != WINIT_CLASS);
    for hwnd in all {
        // SAFETY: a plain query.
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            post_close(hwnd as isize);
        }
    }
}

/// Destroys winit's window of this thread, so that no wake-up arrives any more (the e2e's way to prove the
/// quit ends without one).
pub fn destroy() {
    for hwnd in of_class(WINIT_CLASS) {
        // SAFETY: a window of this thread.
        unsafe { DestroyWindow(hwnd) };
    }
}

/// The exit code of a process ended by [`end_process`]: not 0, so that the e2e sees it in any scenario's quit.
const ENDED_CODE: u32 = 3;

/// Ends this process at once, with [`ENDED_CODE`]. For a quit that did not end by itself, after its files are written:
/// no other thread runs on, and no DLL's unload code can hold the end up.
pub fn end_process() {
    // SAFETY: the current process's own pseudo handle.
    unsafe { TerminateProcess(GetCurrentProcess(), ENDED_CODE) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, IsWindow, RegisterClassW, SendMessageW, WNDCLASSW,
        WS_POPUP,
    };

    fn window(class: &str) -> HWND {
        let name: Vec<u16> = class.encode_utf16().chain([0]).collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: name.as_ptr(),
            // SAFETY: a zeroed WNDCLASSW is valid for the fields not set.
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: `wc` and `name` live through both calls; the window is never shown.
        unsafe {
            RegisterClassW(&wc);
            CreateWindowExW(
                0,
                name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        }
    }

    fn close(hwnd: HWND) -> bool {
        // SAFETY: a window of this thread.
        unsafe {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
            IsWindow(hwnd) != 0
        }
    }

    #[test]
    fn a_guarded_window_lives_through_wm_close() {
        let plain = window("FlareBrowser.LoopWindowTest.Plain");
        let kept = window("FlareBrowser.LoopWindowTest.Kept");
        assert!(guard_class("FlareBrowser.LoopWindowTest.Kept"));
        assert!(!close(plain), "Windows destroys a window on WM_CLOSE");
        assert!(close(kept));
        // SAFETY: this test's own window.
        unsafe { DestroyWindow(kept) };
        assert!(!guard_class("FlareBrowser.LoopWindowTest.Kept"));
    }
}
