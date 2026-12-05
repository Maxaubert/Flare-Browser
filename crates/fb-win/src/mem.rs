//! Memory of processes, as Task Manager's "Memory" column shows it: the private working set (spec section 10.3).
//! The RAM tool and the e2e read it for the processes of a Job Object, found by job and PID, never by name.

use std::io;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::job::Job;

/// One process's memory, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcMem {
    pub pid: u32,
    /// Private working set: the private pages in RAM now (Task Manager's "Memory").
    pub private_ws: u64,
    /// The whole working set (shared pages too).
    pub working_set: u64,
    /// Private bytes committed (in RAM or paged out).
    pub private_commit: u64,
}

/// The memory of the process `pid`. `Ok(None)`: the process has ended (a renderer may end between a job's list and
/// this look). Any other failure is an error, never a silent 0.
pub fn of_pid(pid: u32) -> io::Result<Option<ProcMem>> {
    // SAFETY: a plain open by id; a null answer is read below.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        let e = io::Error::last_os_error();
        // An id that names no process now.
        if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(None);
        }
        return Err(e);
    }
    let mut c = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: `h` is a live process handle; `c` is a writable record of the size passed (the EX2 layout starts
    // with the plain one, as the call expects).
    let ok = unsafe {
        GetProcessMemoryInfo(
            h,
            (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: `h` came from OpenProcess above and is closed once.
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return Err(err);
    }
    // A Windows older than 10 1809 fills only the first part: it says so by the size it leaves.
    if c.cb < size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32 {
        return Err(io::Error::other(
            "this Windows does not give the private working set",
        ));
    }
    Ok(Some(ProcMem {
        pid,
        private_ws: c.PrivateWorkingSetSize as u64,
        working_set: c.WorkingSetSize as u64,
        private_commit: c.PrivateUsage as u64,
    }))
}

/// The memory of every process in a job at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobMem {
    pub procs: Vec<ProcMem>,
    /// Processes listed by the job that ended before they could be read.
    pub gone: usize,
}

impl JobMem {
    /// The private working set of all the processes, in bytes.
    pub fn private_ws(&self) -> u64 {
        self.procs.iter().map(|p| p.private_ws).sum()
    }

    /// The private commit of all the processes, in bytes: memory they wrote to, whether Windows keeps it in RAM
    /// or has trimmed it to the page file.
    pub fn private_commit(&self) -> u64 {
        self.procs.iter().map(|p| p.private_commit).sum()
    }

    /// The private working set of the process `pid` alone (0 when it is not here).
    pub fn private_ws_of(&self, pid: u32) -> u64 {
        self.procs
            .iter()
            .filter(|p| p.pid == pid)
            .map(|p| p.private_ws)
            .sum()
    }
}

/// The memory of the processes alive in `job` now.
pub fn of_job(job: &Job) -> io::Result<JobMem> {
    of_pids(&job.pids()?)
}

/// The memory of the processes `pids`.
pub fn of_pids(pids: &[u32]) -> io::Result<JobMem> {
    let mut out = JobMem::default();
    for &pid in pids {
        match of_pid(pid)? {
            Some(m) => out.procs.push(m),
            None => out.gone += 1,
        }
    }
    Ok(out)
}

/// Bytes as MiB (2^20 bytes, the unit Task Manager calls MB), to one decimal.
pub fn mib(bytes: u64) -> f64 {
    (bytes as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_a_private_working_set() {
        let me = of_pid(std::process::id()).unwrap().unwrap();
        assert!(me.private_ws > 0);
        assert!(me.working_set >= me.private_ws);
        assert!(me.private_commit > 0);
    }

    #[test]
    fn the_sum_counts_each_process_and_an_ended_one_is_gone_not_zero() {
        let m = of_pids(&[std::process::id()]).unwrap();
        assert_eq!(m.procs.len(), 1);
        assert_eq!(m.private_ws(), m.private_ws_of(std::process::id()));
        assert_eq!(m.private_ws_of(1), 0);
        assert_eq!(m.private_commit(), m.procs[0].private_commit);
        // An id no process has (ids are multiples of 4; 3 is never one).
        let gone = of_pids(&[3]).unwrap();
        assert_eq!((gone.procs.len(), gone.gone), (0, 1));
    }

    #[test]
    fn bytes_read_as_mib() {
        assert_eq!(mib(0), 0.0);
        assert_eq!(mib(1024 * 1024), 1.0);
        assert_eq!(mib(1024 * 1024 * 3 / 2), 1.5);
    }
}
