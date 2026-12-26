//! A key sent the way Windows delivers a typed key to the window that has the keys (`--e2e-focus` on the e2e's hidden
//! desktop only): `WM_KEYDOWN` and `WM_KEYUP` posted to the focused window (the page engine's own child window when the
//! page has the keys), with the modifiers set in the key state the windows share. So the page engine's whole key path
//! runs (its accelerator check, the page's own handlers), not a call into the app's handler. Real input (`SendInput`)
//! cannot be used: it goes to the desktop the person sees.
//!
//! The modifiers stay set until [`release`], which posts the key's `WM_KEYUP` and puts the key state back.

/// What [`press`] did: the window it went to (0: none had the keys) and its class name, and the key state to put back.
#[derive(Clone, Debug, Default)]
pub struct Pressed {
    pub hwnd: isize,
    pub class: String,
    vk: u32,
    scan: u32,
    before: Vec<u8>,
}

/// Posts the key down to the window that has the keys, with Ctrl, Shift and Alt set as given.
#[cfg(windows)]
pub fn press(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Pressed {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetFocus, GetKeyboardState, MAPVK_VK_TO_VSC, MapVirtualKeyW, SetKeyboardState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_SYSKEYDOWN};
    let mut out = Pressed {
        vk,
        ..Pressed::default()
    };
    // SAFETY: GetFocus takes nothing; the key state buffer is the 256 bytes both calls read or write.
    unsafe {
        let hwnd = GetFocus();
        if hwnd.is_null() {
            return out;
        }
        out.hwnd = hwnd as isize;
        out.class = class_of(hwnd as isize);
        let mut state = [0u8; 256];
        if GetKeyboardState(state.as_mut_ptr()) != 0 {
            out.before = state.to_vec();
            for (on, keys) in [
                (ctrl, [0x11usize, 0xA2]),
                (shift, [0x10, 0xA0]),
                (alt, [0x12, 0xA4]),
            ] {
                for k in keys {
                    state[k] = if on { 0x80 } else { 0 };
                }
            }
            SetKeyboardState(state.as_ptr());
        }
        out.scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        let lparam = 1 | (out.scan << 16) | if alt { 1 << 29 } else { 0 };
        let msg = if alt && !ctrl {
            WM_SYSKEYDOWN
        } else {
            WM_KEYDOWN
        };
        PostMessageW(hwnd, msg, vk as usize, lparam as isize);
    }
    out
}

/// Posts the key's `WM_KEYUP` and puts the key state back as it was before [`press`].
#[cfg(windows)]
pub fn release(p: &Pressed) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYUP};
    if p.hwnd == 0 {
        return;
    }
    let lparam: u32 = 1 | (p.scan << 16) | (1 << 30) | (1 << 31);
    // SAFETY: the window may be gone (PostMessage then fails); `before` is 256 bytes when it is not empty.
    unsafe {
        PostMessageW(p.hwnd as _, WM_KEYUP, p.vk as usize, lparam as isize);
        if p.before.len() == 256 {
            SetKeyboardState(p.before.as_ptr());
        }
    }
}

/// One notch of the wheel over the middle of the window `p` went to, with Ctrl as [`press`] set it.
#[cfg(windows)]
pub fn wheel(p: &Pressed, up: bool) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW, WM_MOUSEWHEEL};
    const MK_CONTROL: u32 = 0x0008;
    if p.hwnd == 0 {
        return;
    }
    let delta: i16 = if up { 120 } else { -120 };
    let mut r = RECT::default();
    // SAFETY: the window may be gone (both calls then fail); `r` is a valid out value.
    unsafe {
        GetWindowRect(p.hwnd as _, &mut r);
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let wparam = (u32::from(delta as u16) << 16) | MK_CONTROL;
        let lparam = ((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF);
        PostMessageW(
            p.hwnd as _,
            WM_MOUSEWHEEL,
            wparam as usize,
            lparam as i32 as isize,
        );
    }
}

/// The class name of the window that has the keys in this thread's input (empty: none).
#[cfg(windows)]
pub fn focused_class() -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
    // SAFETY: GetFocus takes nothing.
    let hwnd = unsafe { GetFocus() };
    if hwnd.is_null() {
        return String::new();
    }
    class_of(hwnd as isize)
}

#[cfg(windows)]
fn class_of(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut name = [0u16; 128];
    // SAFETY: the buffer is as long as the length given; a stale handle gives 0.
    let n = unsafe { GetClassNameW(hwnd as _, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..usize::try_from(n).unwrap_or(0)])
}

#[cfg(not(windows))]
pub fn press(vk: u32, _ctrl: bool, _shift: bool, _alt: bool) -> Pressed {
    Pressed {
        vk,
        ..Pressed::default()
    }
}

#[cfg(not(windows))]
pub fn release(_p: &Pressed) {}

#[cfg(not(windows))]
pub fn wheel(_p: &Pressed, _up: bool) {}

#[cfg(not(windows))]
pub fn focused_class() -> String {
    String::new()
}
