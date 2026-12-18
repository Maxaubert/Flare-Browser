//! Windows' time zone name (`W. Europe Standard Time`), used once to guess a place for "Switch with the sun".

/// The key name of Windows' time zone now, or `None` when Windows does not say.
#[cfg(windows)]
pub fn name() -> Option<String> {
    use windows_sys::Win32::System::Time::{
        DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation,
    };
    // SAFETY: a plain struct of integers; zero is a valid start and the call fills it.
    let mut info: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is valid for writes.
    let r = unsafe { GetDynamicTimeZoneInformation(&mut info) };
    if r == u32::MAX {
        return None;
    }
    let key = &info.TimeZoneKeyName;
    let len = key.iter().position(|&c| c == 0).unwrap_or(key.len());
    let s = String::from_utf16_lossy(&key[..len]);
    (!s.is_empty()).then_some(s)
}

#[cfg(not(windows))]
pub fn name() -> Option<String> {
    None
}
