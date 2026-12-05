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
