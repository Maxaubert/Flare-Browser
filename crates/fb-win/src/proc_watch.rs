//! A process watched by its handle: opened once, so the answer "still running" is about that process and never about
//! a later one that got its PID. The quick message bar uses it for the helper's MCP server, which lives exactly as
//! long as the Claude Code session that started it (docs/quick-message.md 2.1).

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// An open handle to one process, closed on drop.
#[derive(Debug)]
pub struct ProcWatch {
    handle: HANDLE,
    pid: u32,
}

// SAFETY: a process handle is a kernel object id, usable from any thread; this type only queries and closes it.
unsafe impl Send for ProcWatch {}

impl ProcWatch {
    /// Opens process `pid` for queries. None when it is gone or not ours to query.
    pub fn open(pid: u32) -> Option<Self> {
        if pid == 0 {
            return None;
        }
        // SAFETY: OpenProcess takes plain values; a null handle is checked.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let w = Self { handle, pid };
        w.alive().then_some(w)
    }

    /// The process's id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// True while the process runs (its exit code is still `STILL_ACTIVE`).
    pub fn alive(&self) -> bool {
        let mut code = 0u32;
        // SAFETY: `handle` is open until drop; `code` is a valid out-pointer.
        let ok = unsafe { GetExitCodeProcess(self.handle, &mut code) };
        ok != 0 && code == STILL_ACTIVE as u32
    }
}

impl Drop for ProcWatch {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt as _;

    #[test]
    fn a_watched_child_is_alive_until_it_ends() {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("ping starts");
        let w = ProcWatch::open(child.id()).expect("opened");
        assert_eq!(w.pid(), child.id());
        assert!(w.alive());
        // Ended by its handle (its PID), never by name.
        child.kill().expect("ended");
        child.wait().expect("waited");
        assert!(!w.alive());
        assert!(ProcWatch::open(0).is_none());
    }
}
