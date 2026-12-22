//! Is a camera or a microphone in use right now (look G4: the chip's "in use" sign)?
//!
//! WebView2 has no capture-state API (checked in webview2-com 0.39.1: only `ScreenCaptureStarting`, which is screen
//! share, and `IsDocumentPlayingAudio`, which is sound out). The one real signal is Windows' own consent store,
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{webcam,microphone}\NonPackaged`:
//! each desktop program that used the device has a subkey (its path with `\` written as `#`) with the values
//! `LastUsedTimeStart` and `LastUsedTimeStop` (FILETIME as QWORD). Start set and Stop 0 means in use now.
//!
//! HONEST LIMIT: this is per PROCESS PATH, not per tab and not per browser. Every tab of the WebView2 runtime
//! (`msedgewebview2.exe`) shares one entry, and so does every other program that uses that same runtime. So the sign
//! means "something that uses the WebView2 runtime, or this app, has the device open", and the chip shows it only
//! while one of our tabs holds a grant. It can show "in use" for another program's call, and it cannot tell which of
//! two tabs holding a grant is the one capturing. Read only: nothing is written, logged or sent.

/// Which device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Camera,
    Microphone,
}

/// Where "in use" comes from. The real one reads the registry; tests use a fake.
pub trait CaptureSource {
    /// True while the device is open by one of our processes (see the limit above).
    fn in_use(&self, device: Device) -> bool;
}

/// A source that never says in use (the default, and under `--e2e`).
pub struct NoCapture;

impl CaptureSource for NoCapture {
    fn in_use(&self, _: Device) -> bool {
        false
    }
}

/// `LastUsedTimeStart` set and `LastUsedTimeStop` 0: open now.
pub fn is_open(start: u64, stop: u64) -> bool {
    start != 0 && stop == 0
}

/// Does a `NonPackaged` subkey name belong to us: the WebView2 runtime's process or this app's exe? The name is a
/// path with `#` for `\`, so the file name is what follows the last `#`.
pub fn is_ours(subkey: &str, exe_name: &str) -> bool {
    let file = subkey
        .rsplit('#')
        .next()
        .unwrap_or(subkey)
        .to_ascii_lowercase();
    file == "msedgewebview2.exe" || file == exe_name.to_ascii_lowercase()
}

/// The consent store, read live.
#[cfg(windows)]
pub struct RegistryCapture;

#[cfg(windows)]
impl CaptureSource for RegistryCapture {
    fn in_use(&self, device: Device) -> bool {
        let leaf = match device {
            Device::Camera => "webcam",
            Device::Microphone => "microphone",
        };
        read_in_use(leaf)
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn qword(key: windows_sys::Win32::System::Registry::HKEY, sub: &[u16], value: &str) -> Option<u64> {
    use windows_sys::Win32::System::Registry::{RRF_RT_REG_QWORD, RegGetValueW};
    let value = wide(value);
    let mut data: u64 = 0;
    let mut len: u32 = size_of::<u64>() as u32;
    // sync-ok: one registry read
    // SAFETY: the names are NUL-terminated and outlive the call; `data` and `len` are one QWORD and its size.
    let rc = unsafe {
        RegGetValueW(
            key,
            sub.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_QWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut len,
        )
    };
    (rc == 0).then_some(data)
}

#[cfg(windows)]
fn read_in_use(leaf: &str) -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_ENUMERATE_SUB_KEYS, KEY_READ, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW,
    };
    let path = wide(&format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\{leaf}\\NonPackaged"
    ));
    let mut key: HKEY = std::ptr::null_mut();
    // sync-ok: one registry read
    // SAFETY: `path` is NUL-terminated; `key` receives the handle, closed below.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            KEY_READ | KEY_ENUMERATE_SUB_KEYS,
            &raw mut key,
        )
    };
    if rc != 0 {
        return false;
    }
    let mut found = false;
    let mut index = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` units; the other outputs are null (not wanted).
        let rc = unsafe {
            RegEnumKeyExW(
                key,
                index,
                buf.as_mut_ptr(),
                &raw mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        index += 1;
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        if !is_ours(&name, crate::names::EXE_NAME) {
            continue;
        }
        let sub = wide(&name);
        let start = qword(key, &sub, "LastUsedTimeStart").unwrap_or(0);
        let stop = qword(key, &sub, "LastUsedTimeStop").unwrap_or(0);
        if is_open(start, stop) {
            found = true;
            break;
        }
    }
    // SAFETY: `key` was opened above and is closed once.
    unsafe { RegCloseKey(key) };
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_means_started_and_not_stopped() {
        assert!(is_open(5, 0));
        assert!(!is_open(5, 9));
        assert!(!is_open(0, 0));
    }

    #[test]
    fn only_the_runtime_and_our_exe_are_ours() {
        let exe = "FlareBrowser.exe";
        assert!(is_ours(
            "C:#Program Files (x86)#Microsoft#EdgeWebView#Application#1#msedgewebview2.exe",
            exe
        ));
        assert!(is_ours("C:#Apps#flarebrowser.exe", exe));
        assert!(!is_ours("C:#Apps#zoom.exe", exe));
        assert!(!is_ours("C:#Apps#notmsedgewebview2.exe.bak", exe));
    }

    #[cfg(windows)]
    #[test]
    fn the_real_read_does_not_panic() {
        let _ = RegistryCapture.in_use(Device::Camera);
        let _ = RegistryCapture.in_use(Device::Microphone);
    }
}
