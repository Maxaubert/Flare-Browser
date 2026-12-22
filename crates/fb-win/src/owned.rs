//! The windows a window owns (its popups, cards, dims). Hiding the owner does not hide them.

/// Hides every window of this thread that `owner` owns, straight or through another owned window.
#[cfg(windows)]
pub fn hide_owned(owner: isize) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GW_OWNER, GetWindow, SW_HIDE, ShowWindow,
    };

    unsafe extern "system" fn each(h: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the vector below, alive for the whole enumeration on this thread.
        unsafe { (*(list as *mut Vec<HWND>)).push(h) };
        1
    }

    if owner == 0 {
        return;
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only fills the vector; the calls after it read and hide windows of this thread.
    unsafe {
        EnumThreadWindows(GetCurrentThreadId(), Some(each), &raw mut all as LPARAM);
        for h in all {
            let mut up = GetWindow(h, GW_OWNER);
            // A few owners at most; a bound, so that a loop of owners cannot hang.
            for _ in 0..8 {
                if up.is_null() {
                    break;
                }
                if up as isize == owner {
                    ShowWindow(h, SW_HIDE);
                    break;
                }
                up = GetWindow(up, GW_OWNER);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_POPUP, WS_VISIBLE,
    };

    /// A window far off every screen that never takes the focus.
    fn window(owner: HWND) -> HWND {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a system class and plain values; the window is destroyed by the test.
        let h = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_VISIBLE,
                -32000,
                -32000,
                1,
                1,
                owner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!h.is_null(), "no test window");
        h
    }

    #[test]
    fn what_a_window_owns_hides_and_nothing_else() {
        let main = window(std::ptr::null_mut());
        let other = window(std::ptr::null_mut());
        let card = window(main);
        let on_card = window(card);
        let others_card = window(other);
        hide_owned(main as isize);
        // SAFETY: our own windows.
        unsafe {
            assert_eq!(IsWindowVisible(card), 0);
            assert_eq!(IsWindowVisible(on_card), 0);
            assert_ne!(IsWindowVisible(main), 0, "the owner is the caller's");
            assert_ne!(IsWindowVisible(others_card), 0);
            DestroyWindow(main);
            DestroyWindow(other);
        }
    }
}
