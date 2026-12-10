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

/// Whether process `pid` has a child process that runs now. False when `pid` is 0 or the snapshot fails.
pub fn has_child(pid: u32) -> bool {
    !children(pid).is_empty()
}

/// The child processes of `pid` that run now (their parent id is `pid`, in a snapshot of the system's processes): each
/// one's id and image name (`node.exe`), at most 32. The quick message bar asks it of a terminal tab's shell once the
/// agent it started there (Codex, Antigravity, a custom command) is up, and then watches the one that is the agent
/// ([`ProcWatch`]). Empty when `pid` is 0 or the snapshot fails. A snapshot of every process: not on every frame.
pub fn children(pid: u32) -> Vec<(u32, String)> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    const KEPT: usize = 32;
    let mut found = Vec::new();
    if pid == 0 {
        return found;
    }
    // SAFETY: a snapshot handle checked for failure, walked with a sized entry, and closed once.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return found;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok && found.len() < KEPT {
            if e.th32ParentProcessID == pid && e.th32ProcessID != pid {
                let len = e
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(e.szExeFile.len());
                found.push((
                    e.th32ProcessID,
                    String::from_utf16_lossy(&e.szExeFile[..len]),
                ));
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
        found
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

    #[test]
    fn a_process_with_a_running_child_has_one() {
        // This test's own process has no child until it starts one.
        let me = std::process::id();
        assert!(!has_child(0));
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("ping starts");
        assert!(has_child(me));
        // Its image name with it, so the bar can tell the agent from a prompt helper.
        assert!(
            children(me)
                .iter()
                .any(|(pid, name)| *pid == child.id() && name.eq_ignore_ascii_case("ping.exe")),
            "{:?}",
            children(me)
        );
        child.kill().expect("ended");
        child.wait().expect("waited");
    }
}
