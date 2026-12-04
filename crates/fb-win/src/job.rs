//! A Windows Job Object with kill-on-close (spec section 4.2).
//!
//! The app puts itself in one at start, before any child exists, so every child it starts (the
//! WebView2 browser, GPU and renderer processes, later the terminal's ConPTY and shell) is in the
//! job too. When the app's last handle to the job closes (the app ends, or is killed), Windows ends
//! every process left in it. The e2e runner uses the same type for the app it starts, and reads the
//! job's process ids to check that nothing outlives a quit. Processes are found by job and PID only,
//! never by name.

use std::io;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};

/// The most process ids one query reads back.
const MAX_IDS: usize = 1024;

/// An unnamed job whose processes all end when its last handle closes.
pub struct Job {
    handle: HANDLE,
}

impl Job {
    /// Makes a new unnamed job with kill-on-close.
    pub fn kill_on_close() -> io::Result<Self> {
        // SAFETY: null attributes and a null name make an unnamed job with the default security.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self { handle };
        // SAFETY: a zeroed limit record is valid (every limit off); only the one flag is set.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a live record of the size passed, for the class named.
        let ok = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Puts the calling process in the job. Its children started from now on are in it too.
    pub fn assign_self(&self) -> io::Result<()> {
        // SAFETY: the pseudo handle of the current process needs no closing.
        let ok = unsafe { AssignProcessToJobObject(self.handle, GetCurrentProcess()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Puts the process `pid` in the job.
    pub fn assign(&self, pid: u32) -> io::Result<()> {
        // SAFETY: a plain open of a process by id; a null answer is an error.
        let p = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
        if p.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both handles are live; `p` is closed once, below.
        let ok = unsafe { AssignProcessToJobObject(self.handle, p) };
        let err = io::Error::last_os_error();
        // SAFETY: `p` came from OpenProcess above and is closed exactly once.
        unsafe { CloseHandle(p) };
        if ok == 0 {
            return Err(err);
        }
        Ok(())
    }

    /// The ids of the processes alive in the job now (at most 1024).
    pub fn pids(&self) -> io::Result<Vec<u32>> {
        #[repr(C)]
        struct List {
            head: JOBOBJECT_BASIC_PROCESS_ID_LIST,
            rest: [usize; MAX_IDS],
        }
        // SAFETY: a zeroed list is valid; the buffer is as large as the size passed.
        let mut list: List = unsafe { std::mem::zeroed() };
        // SAFETY: `list` is a live, writable buffer of the size passed, for the class named.
        let ok = unsafe {
            QueryInformationJobObject(
                self.handle,
                JobObjectBasicProcessIdList,
                (&raw mut list).cast(),
                size_of::<List>() as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let n = (list.head.NumberOfProcessIdsInList as usize).min(MAX_IDS + 1);
        let base = (&raw const list.head.ProcessIdList).cast::<usize>();
        // SAFETY: the ids are laid out one after another from `ProcessIdList`, inside `list`, and `n` is held to
        // the room the buffer has (1 in the head plus MAX_IDS after it).
        let ids = (0..n).map(|i| unsafe { *base.add(i) } as u32).collect();
        Ok(ids)
    }

    /// The raw handle (for a caller that waits on it).
    pub fn raw(&self) -> isize {
        self.handle as isize
    }

    /// Keeps the handle open until the process ends, and never closes it here. For the app's own job:
    /// were the app to close its last handle before it returns, kill-on-close would end the app itself
    /// with exit code 0 and hide its real one. Windows closes the handle as the process exits, after
    /// the exit code is set, and every child still in the job ends then.
    pub fn leak(self) {
        std::mem::forget(self);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateJobObjectW and is closed exactly once, here. With
        // kill-on-close this ends every process still in the job.
        unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    /// A child that waits about a minute, started hidden (no console window flashes).
    fn sleeper() -> std::process::Child {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("ping starts")
    }

    #[test]
    fn a_process_in_the_job_is_listed_and_ends_when_the_job_closes() {
        let job = Job::kill_on_close().expect("a job");
        let mut child = sleeper();
        let pid = child.id();
        job.assign(pid).expect("assigned");
        assert!(job.pids().expect("the list").contains(&pid));
        let t0 = std::time::Instant::now();
        drop(job);
        // Kill-on-close ended it (with exit code 0, as Windows does): the wait returns at once, long
        // before the minute it would run.
        child.wait().expect("waited");
        assert!(t0.elapsed().as_secs() < 20, "it ran on: {:?}", t0.elapsed());
    }

    #[test]
    fn an_empty_job_lists_nothing() {
        let job = Job::kill_on_close().expect("a job");
        assert!(job.pids().expect("the list").is_empty());
        assert!(job.raw() != 0);
    }
}
