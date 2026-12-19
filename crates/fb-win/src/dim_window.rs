//! The quick message bar's dim (docs/quick-message.md 2.2): a black layered window over the page area at a set
//! alpha, owned by the app's main window, so the live page shows through it dimmed with no still of the page. It takes
//! clicks (a click on the dimmed page closes the bar and does not reach the page under it) but never the keys or the
//! front (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`), and stays off the taskbar. A click is told to the function given at
//! [`create`] (from the window procedure: it must not call back into the window synchronously).

use std::cell::Cell;

use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GW_OWNER, GetWindow, LWA_ALPHA, MA_NOACTIVATE, RegisterClassW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_RBUTTONDOWN,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// The dim window's extended styles: layered (its alpha), never activated, off the taskbar. Not click-through.
pub const DIM_EX_STYLE: u32 = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;

/// The alpha of the bar's dim at its full (the omni's black at 0.32).
pub const DIM_ALPHA: u8 = 82;

thread_local! {
    /// What a click on the dim calls (one dim window per process).
    static ON_CLICK: Cell<Option<fn(isize)>> = const { Cell::new(None) };
}

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'Q' as u16,
    b'u' as u16,
    b'i' as u16,
    b'c' as u16,
    b'k' as u16,
    b'D' as u16,
    b'i' as u16,
    b'm' as u16,
    0,
];

/// Whether a window message is a press of a mouse button (the left, the right or the middle one).
pub fn is_press(msg: u32) -> bool {
    matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        // A click never activates it: the bar's window keeps the keys until the click is heard.
        return MA_NOACTIVATE as LRESULT;
    }
    if is_press(msg) {
        if let Some(f) = ON_CLICK.with(Cell::get) {
            // SAFETY: a plain query of the window's owner, the main window it was made for.
            f(unsafe { GetWindow(h, GW_OWNER) } as isize);
        }
        return 0;
    }
    // SAFETY: the default procedure, with the same arguments.
    unsafe { DefWindowProcW(h, msg, w, l) }
}

/// Makes the hidden dim window, owned by `owner`, at `(x, y, w, h)` (screen px), at alpha 0; a click on it calls
/// `on_click`. None when it could not be made.
pub fn create(
    owner: isize,
    (x, y, w, h): (i32, i32, i32, i32),
    on_click: fn(isize),
) -> Option<isize> {
    ON_CLICK.with(|c| c.set(Some(on_click)));
    // SAFETY: the class name is NUL-terminated and static; the procedure is a plain function; the window is made by and
    // for this process, owned by the caller's window. The stock brush is never deleted.
    let hwnd = unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: inst,
            lpszClassName: CLASS.as_ptr(),
            hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
            ..std::mem::zeroed()
        };
        if RegisterClassW(&raw const wc) == 0 {
            let err = GetLastError();
            if err != ERROR_CLASS_ALREADY_EXISTS {
                log::warn!("could not register the dim window's class (error {err})");
            }
        }
        CreateWindowExW(
            DIM_EX_STYLE,
            CLASS.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            owner as HWND,
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return None;
    }
    set_alpha(hwnd as isize, 0);
    Some(hwnd as isize)
}

/// The dim's alpha (0: none, [`DIM_ALPHA`]: full).
pub fn set_alpha(hwnd: isize, alpha: u8) {
    // SAFETY: a plain window-manager call on the caller's layered window; a stale handle just fails.
    unsafe { SetLayeredWindowAttributes(hwnd as HWND, 0, alpha, LWA_ALPHA) };
}

/// Puts it over `(x, y, w, h)` (screen px), just under `above` (the bar's window, so the bar stays over the dim) and
/// shows it without activation; or hides it.
pub fn show(hwnd: isize, rect: Option<((i32, i32, i32, i32), isize)>) {
    // SAFETY: plain window-manager calls on the caller's windows; stale handles just fail.
    unsafe {
        match rect {
            Some(((x, y, w, h), above)) => {
                SetWindowPos(
                    hwnd as HWND,
                    above as HWND,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
                ShowWindow(hwnd as HWND, SW_SHOWNOACTIVATE);
            }
            None => {
                ShowWindow(hwnd as HWND, SW_HIDE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
        SendMessageW, WM_LBUTTONUP, WM_MOUSEMOVE,
    };

    thread_local! {
        static CLICKS: Cell<u32> = const { Cell::new(0) };
    }

    fn clicked(_owner: isize) {
        CLICKS.with(|c| c.set(c.get() + 1));
    }

    #[test]
    fn only_a_button_press_is_a_click() {
        assert!(is_press(WM_LBUTTONDOWN) && is_press(WM_RBUTTONDOWN) && is_press(WM_MBUTTONDOWN));
        assert!(!is_press(WM_LBUTTONUP) && !is_press(WM_MOUSEMOVE));
    }

    /// The dim is made hidden, never activated, taking clicks (not click-through), and tells each press; a click
    /// never activates it.
    #[test]
    fn the_dim_takes_clicks_but_never_the_front() {
        let h = create(0, (-32000, -32000, 6, 4), clicked).expect("a window");
        // SAFETY: plain queries and sends on the window made here, destroyed below.
        unsafe {
            let ex = GetWindowLongPtrW(h as HWND, GWL_EXSTYLE) as u32;
            assert_eq!(ex & DIM_EX_STYLE, DIM_EX_STYLE);
            assert_eq!(
                ex & windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT,
                0
            );
            assert_eq!(IsWindowVisible(h as HWND), 0);
            let mut r = std::mem::zeroed();
            GetWindowRect(h as HWND, &raw mut r);
            assert_eq!((r.right - r.left, r.bottom - r.top), (6, 4));
            assert_eq!(
                SendMessageW(h as HWND, WM_MOUSEACTIVATE, 0, 0),
                MA_NOACTIVATE as LRESULT
            );
            SendMessageW(h as HWND, WM_MOUSEMOVE, 0, 0);
            SendMessageW(h as HWND, WM_LBUTTONUP, 0, 0);
            assert_eq!(CLICKS.with(Cell::get), 0);
            SendMessageW(h as HWND, WM_LBUTTONDOWN, 0, 0);
            SendMessageW(h as HWND, WM_RBUTTONDOWN, 0, 0);
            assert_eq!(CLICKS.with(Cell::get), 2);
            DestroyWindow(h as HWND);
        }
    }
}
