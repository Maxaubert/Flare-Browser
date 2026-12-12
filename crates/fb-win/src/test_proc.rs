//! Process helpers for tests: is a process still running, and end one by its PID (never by name: Flare and its
//! browser processes run on the same PC). One copy for fb-win's tests, fb-term's tests and the e2e runner, which
//! turn on the `test-util` feature (audit 2026-12-07, finding 31: the same unsafe code was pasted in three places).

use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    TerminateProcess,
};

/// True while process `pid` runs (its exit code is still `STILL_ACTIVE`). A process that cannot be opened (gone, or
/// not ours to query) is not alive.
pub fn alive(pid: u32) -> bool {
    // SAFETY: OpenProcess takes no pointers; a null handle is checked; `code` is a valid out-pointer; the handle is
    // closed once.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE as u32
    }
}

/// Ends process `pid` (exit code 1), by its PID only. A process that is gone or cannot be opened is left alone.
pub fn end_pid(pid: u32) {
    // SAFETY: a plain open by id; a null handle is checked; the handle is closed once.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt as _;
    use std::time::{Duration, Instant};

    /// A child started here is alive until `end_pid` ends it by its PID; then it is not, and its exit code is 1.
    #[test]
    fn a_child_is_alive_until_it_is_ended_by_its_pid() {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("ping starts");
        let pid = child.id();
        assert!(alive(pid));
        end_pid(pid);
        let status = child.wait().expect("ended");
        assert_eq!(status.code(), Some(1));
        let t0 = Instant::now();
        while alive(pid) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(pid));
        // No such process: not alive, and ending it does nothing.
        assert!(!alive(0));
        end_pid(0);
    }
}
