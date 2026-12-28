//! The keyboard's physical keys, whatever the layout calls them.

/// Whether the key with this scan code is held now, as the calling thread's messages saw it (`GetKeyState` on the
/// layout's virtual-key code for it). For a key event whose source gives no scan code (Slint's text events).
#[cfg(windows)]
pub fn scan_down(scan: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, MAPVK_VSC_TO_VK, MapVirtualKeyW,
    };
    // SAFETY: both calls take plain values and read the calling thread's layout and key state.
    unsafe {
        let vk = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK);
        vk != 0 && GetKeyState(vk as i32) < 0
    }
}

#[cfg(not(windows))]
pub fn scan_down(_scan: u32) -> bool {
    false
}

/// How long ago the person last used the mouse or a key, in any app (an agent's DevTools input does not count). Zero when
/// Windows does not say.
#[cfg(windows)]
pub fn since_input() -> std::time::Duration {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut i = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `i` is a valid LASTINPUTINFO with its size set.
    if unsafe { GetLastInputInfo(&mut i) } == 0 {
        return std::time::Duration::ZERO;
    }
    // SAFETY: no arguments.
    let now = unsafe { GetTickCount() };
    std::time::Duration::from_millis(now.wrapping_sub(i.dwTime).into())
}

#[cfg(not(windows))]
pub fn since_input() -> std::time::Duration {
    std::time::Duration::ZERO
}
