//! Whether this browser is Windows' default one (docs/installer.md). The app only reads: the registration under
//! `HKCU` is written by the setup program and by nothing else, and the choice itself is the person's, in Windows'
//! own settings.

use crate::names;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Windows does not know this browser: no setup program ran.
    #[default]
    NotInstalled,
    /// Windows can offer it, and another browser is the default.
    Registered,
    Default,
}

/// Windows' own page for this browser's defaults (Windows 11, 2023 and later; an older one opens the list).
pub const SETTINGS_URI: &str = "ms-settings:defaultapps?registeredAppUser=Flare%20Browser";

/// `progid` is what Windows opens `https` links with.
pub fn status_from(registered: bool, progid: Option<&str>) -> Status {
    match (registered, progid) {
        (false, _) => Status::NotInstalled,
        // Windows' names ignore the case.
        (true, Some(p)) if p.eq_ignore_ascii_case(names::PROG_ID) => Status::Default,
        (true, _) => Status::Registered,
    }
}

/// Whether the setup program's entry is under `HKCU\<prefix>Software\RegisteredApplications` (a test's own prefix; ""
/// for the real one).
#[cfg(windows)]
pub fn registered_under(prefix: &str) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(&format!(r"{prefix}Software\RegisteredApplications"));
    let value = wide(names::PRODUCT_TITLE);
    // SAFETY: both strings are NUL-terminated and outlive the call; no data is asked for, only whether it is there.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    rc == 0
}

/// The state now. It asks the shell, so only on a worker thread of the caller's own (its COM apartment is set here).
#[cfg(windows)]
pub fn status() -> Status {
    if !registered_under("") {
        return Status::NotInstalled;
    }
    status_from(true, https_progid().as_deref())
}

/// The class Windows opens `https` links with. None: it did not say.
#[cfg(windows)]
fn https_progid() -> Option<String> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        AL_EFFECTIVE, AT_URLPROTOCOL, ApplicationAssociationRegistration,
        IApplicationAssociationRegistration,
    };
    use windows::core::w;
    // SAFETY: the thread is the caller's own worker, so its apartment is set here only; undone below.
    let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let ask = || {
        // SAFETY: a documented in-process class of the shell, on a thread with an apartment.
        let reg: IApplicationAssociationRegistration = unsafe {
            CoCreateInstance(
                &ApplicationAssociationRegistration,
                None,
                CLSCTX_INPROC_SERVER,
            )
        }?;
        // SAFETY: a constant string; the answer is a string of the caller's, let go of below.
        let answer = unsafe { reg.QueryCurrentDefault(w!("https"), AT_URLPROTOCOL, AL_EFFECTIVE) }?;
        // SAFETY: a NUL-terminated string the call made, read once and freed once.
        unsafe {
            let text = answer.to_string();
            CoTaskMemFree(Some(answer.0 as *const _));
            Ok::<_, windows::core::Error>(text.unwrap_or_default())
        }
    };
    let progid = ask();
    if ready {
        // SAFETY: balances the CoInitializeEx above on the same thread; nothing of COM is held any more.
        unsafe { CoUninitialize() };
    }
    progid
        .inspect_err(|e| log::warn!("the default browser: Windows did not say: {e}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_from_all_cases() {
        let ours = Some(names::PROG_ID);
        assert_eq!(status_from(false, None), Status::NotInstalled);
        assert_eq!(status_from(false, ours), Status::NotInstalled);
        assert_eq!(status_from(true, None), Status::Registered);
        assert_eq!(status_from(true, Some("OtherHTML")), Status::Registered);
        assert_eq!(status_from(true, ours), Status::Default);
        assert_eq!(status_from(true, Some("flarebrowserurl")), Status::Default);
    }

    #[test]
    fn the_settings_link_names_the_product() {
        let name = names::PRODUCT_TITLE.replace(' ', "%20");
        assert!(SETTINGS_URI.ends_with(&format!("registeredAppUser={name}")));
    }

    /// The real question, read only: nothing here makes this browser the default.
    #[test]
    fn windows_answers_for_https_on_a_worker() {
        let answer = std::thread::spawn(https_progid).join().unwrap();
        println!("https opens with {answer:?}");
        assert_eq!(status_from(false, answer.as_deref()), Status::NotInstalled);
    }

    /// Under the tests' own key only, removed at the end.
    #[test]
    fn registered_is_read_under_a_test_root() {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyW, RegDeleteTreeW, RegSetKeyValueW,
        };
        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain([0]).collect()
        }
        struct Gone(String);
        impl Drop for Gone {
            fn drop(&mut self) {
                let key = wide(&self.0);
                let tests = wide(names::E2E_REG_PREFIX.trim_end_matches('\\'));
                // SAFETY: NUL-terminated names of keys of the tests; the second call fails while another test has a
                // key in there.
                unsafe {
                    RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr());
                    RegDeleteKeyW(HKEY_CURRENT_USER, tests.as_ptr());
                }
            }
        }
        let root = format!("{}default-{}", names::E2E_REG_PREFIX, std::process::id());
        let _gone = Gone(root.clone());
        let prefix = format!(r"{root}\");
        assert!(!registered_under(&prefix));
        let key = wide(&format!(r"{prefix}Software\RegisteredApplications"));
        let (value, data) = (wide(names::PRODUCT_TITLE), wide("x"));
        // SAFETY: NUL-terminated strings and `data`'s own size in bytes; all outlive the call.
        let rc = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        assert_eq!(rc, 0);
        assert!(registered_under(&prefix));
    }

    /// The setup program and the app must agree on every name.
    #[test]
    fn the_setup_script_spells_our_names() {
        let script = include_str!("../../../installer/FlareBrowser.iss");
        for (define, name) in [
            ("AppName", names::PRODUCT_TITLE),
            ("ExeName", names::EXE_NAME),
            ("ProgId", names::PROG_ID),
            ("ClientKey", names::CLIENT_KEY),
            ("RunningMutex", names::RUNNING_MUTEX),
            ("Aumid", names::AUMID),
        ] {
            let line = format!("#define {define} \"{name}\"");
            assert!(script.lines().any(|l| l.trim() == line), "{line}");
        }
    }
}
