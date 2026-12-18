//! Windows' app mode (Settings > Personalisation > Colours > "Choose your default app mode"): the `System` choice of
//! the theme follows it (look plan P2).

/// True when apps are in dark mode, false when light, None when Windows does not say (an older one, or no value).
#[cfg(windows)]
pub fn apps_use_dark() -> Option<bool> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut len: u32 = size_of::<u32>() as u32;
    // sync-ok: one registry read, at the start and at a theme change
    // SAFETY: both names are NUL-terminated and outlive the call; `data` and `len` are one DWORD and its size.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut len,
        )
    };
    (rc == 0).then_some(data == 0)
}

#[cfg(not(windows))]
pub fn apps_use_dark() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    /// The read does not panic; on a PC with the value it answers.
    #[test]
    fn the_read_answers_without_panicking() {
        let _ = super::apps_use_dark();
    }
}
