//! The person's Windows display languages (PR 14): an extension's `__MSG_` name is filled in from the first of its
//! `_locales` that matches one, as the engine does with the same languages.

/// The UI languages Windows has for the person, most wanted first (`en-US`, `nb-NO`). Empty when Windows does not
/// say.
#[cfg(windows)]
pub fn ui_languages() -> Vec<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: a size query (null buffer); both out values are valid.
    let ok = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    if ok == 0 || len == 0 || len > 4096 {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` UTF-16 units, as the size query asked for.
    let ok = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len)
    };
    if ok == 0 {
        return Vec::new();
    }
    split_multi(&buf)
}

#[cfg(not(windows))]
pub fn ui_languages() -> Vec<String> {
    Vec::new()
}

/// A double-NUL ended list of NUL-separated UTF-16 strings.
pub fn split_multi(buf: &[u16]) -> Vec<String> {
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_multi_string_splits_into_its_names() {
        let w: Vec<u16> = "en-US\0nb-NO\0\0".encode_utf16().collect();
        assert_eq!(split_multi(&w), ["en-US", "nb-NO"]);
        assert!(split_multi(&[0, 0]).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_names_at_least_one_language() {
        let l = ui_languages();
        assert!(!l.is_empty(), "no UI language");
        assert!(l.iter().all(|x| x.len() >= 2));
    }
}
