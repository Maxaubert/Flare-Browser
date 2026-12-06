//! A Windows Job Object with kill-on-close (spec section 4.2).
//!
//! The app puts itself in one at start, before any child exists, so every child it starts (the
//! WebView2 browser, GPU and renderer processes, later the terminal's ConPTY and shell) is in the
//! job too. When the app's last handle to the job closes (the app ends, or is killed), Windows ends
//! every process left in it. The e2e runner uses the same type for the app it starts, and reads the
//! job's process ids to check that nothing outlives a quit. Processes are found by job and PID only,
//! never by name.

use std::io;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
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
    /// Makes a new unnamed job with kill-on-close. No process may leave it (the e2e runner's job).
    pub fn kill_on_close() -> io::Result<Self> {
        Self::with_limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
    }

    /// The app's own job: kill-on-close, and a child started with `CREATE_BREAKAWAY_FROM_JOB` is not in it (audit
    /// 2026-12-06, 2). Only the app asks for that, for what it opens for the person (a downloaded file, a link in
    /// the default browser, an app link: see [`crate::detached`]), and a terminal's shell job lets a window app the
    /// person starts from a shell leave too (`fb_term::pty`). The engine's processes are started without the flag
    /// and stay in the job: they end with the app.
    pub fn kill_on_close_breakaway_ok() -> io::Result<Self> {
        Self::with_limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK)
    }

    fn with_limits(flags: u32) -> io::Result<Self> {
        // SAFETY: null attributes and a null name make an unnamed job with the default security.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self { handle };
        // SAFETY: a zeroed limit record is valid (every limit off); only the flags given are set.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = flags;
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
        pids_of(self.handle as isize)
    }

    /// Waits up to `limit` for every process in the job but the caller to end, looking every 20 ms and
    /// calling `between` before each look (the app pumps its window messages there). Gives how many were
    /// still alive at the end: 0 when all ended in time.
    ///
    /// The app calls it at the quit, after it let the engine go: the WebView2 browser then shuts down on its
    /// own and writes what it holds in memory (the cookie store, `Local State`). Were the app to return at
    /// once, kill-on-close would end those processes mid-write and a login made just before the quit would
    /// be lost.
    pub fn wait_for_others(&self, limit: Duration, mut between: impl FnMut()) -> io::Result<usize> {
        let me = std::process::id();
        let t0 = Instant::now();
        loop {
            between();
            let left = self.pids()?.into_iter().filter(|&p| p != me).count();
            if left == 0 || t0.elapsed() >= limit {
                return Ok(left);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The raw handle (for a caller that waits on it).
    pub fn raw(&self) -> isize {
        self.handle as isize
    }
}

/// Resumes the threads of process `pid`, one started with `CREATE_SUSPENDED`: the e2e runner puts the app in its job
/// before the app runs a line (review of PR 19, 6), so the app's own job is always the inner one. Gives how many
/// threads were resumed.
pub fn resume_threads(pid: u32) -> io::Result<usize> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
    // SAFETY: a plain call; an invalid handle is checked.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a zeroed entry is valid once its size is set.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    let mut resumed = 0;
    let mut err = None;
    // SAFETY: `snap` is live and `entry` is a writable record of the size given.
    let mut more = unsafe { Thread32First(snap, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: a plain open by id; a null handle is checked; the handle is closed once.
            unsafe {
                let t = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if t.is_null() {
                    err = Some(io::Error::last_os_error());
                } else {
                    if ResumeThread(t) == u32::MAX {
                        err = Some(io::Error::last_os_error());
                    } else {
                        resumed += 1;
                    }
                    CloseHandle(t);
                }
            }
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snap, &mut entry) } != 0;
    }
    // SAFETY: the snapshot handle is closed exactly once.
    unsafe { CloseHandle(snap) };
    match (resumed, err) {
        (0, Some(e)) => Err(e),
        (0, None) => Err(io::Error::other(format!("no thread of process {pid}"))),
        (n, _) => Ok(n),
    }
}

/// The ids of the processes alive in the job `raw` now (at most 1024): the e2e reads the app's own job (audit
/// 2026-12-06, 2: what the app opens and its terminals' shells are not in it, the engine is).
pub fn pids_of(raw: isize) -> io::Result<Vec<u32>> {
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
            raw as HANDLE,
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

/// What the engine's start and a shell's start ([`with_silent_breakaway`]) share: never both at once (review of PR
/// 19, 1). While the breakaway window is open, every process any member of the app's job starts leaves the job; the
/// engine's browser process must not be one of them, or it would outlive an app that crashed.
#[derive(Default)]
struct Gate {
    /// Engine starts under way ([`EngineStart`] guards alive).
    engine_starts: u32,
    /// A breakaway window is open.
    window_open: bool,
}

static GATE: std::sync::Mutex<Gate> = std::sync::Mutex::new(Gate {
    engine_starts: 0,
    window_open: false,
});
static GATE_CHANGED: std::sync::Condvar = std::sync::Condvar::new();

/// How long an engine start waits for a shell's start to end (it runs on the window's thread).
const ENGINE_WAITS: Duration = Duration::from_secs(2);
/// How long a shell's start waits for the engine's start to end before it starts in the app's job after all.
const SHELL_WAITS: Duration = Duration::from_secs(10);

fn gate() -> std::sync::MutexGuard<'static, Gate> {
    GATE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Waits on the gate while `busy` holds, up to `limit`. Gives the gate and whether it is free.
fn wait_gate(
    limit: Duration,
    busy: impl Fn(&Gate) -> bool,
) -> (std::sync::MutexGuard<'static, Gate>, bool) {
    let t0 = Instant::now();
    let mut g = gate();
    while busy(&g) {
        let Some(left) = limit.checked_sub(t0.elapsed()).filter(|d| !d.is_zero()) else {
            return (g, false);
        };
        g = GATE_CHANGED
            .wait_timeout(g, left)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0;
    }
    (g, true)
}

/// An engine start under way: no shell's breakaway window opens while it lives. Made by [`engine_starting`], held
/// until the engine's browser process is in its own job ([`keep_engine_in_job`]) or the start failed.
pub struct EngineStart(());

impl Drop for EngineStart {
    fn drop(&mut self) {
        let mut g = gate();
        g.engine_starts = g.engine_starts.saturating_sub(1);
        drop(g);
        GATE_CHANGED.notify_all();
    }
}

/// The engine is about to start its browser process: waits (up to 2 s) for a shell's start that is under way, then
/// holds off new ones until the guard is dropped.
pub fn engine_starting() -> EngineStart {
    let (mut g, free) = wait_gate(ENGINE_WAITS, |g| g.window_open);
    if !free {
        log::warn!("a shell's start took long: the engine starts anyway");
    }
    g.engine_starts += 1;
    EngineStart(())
}

/// The engine's own job, inside the app's, with no breakaway at all (review of PR 19, 1): a process the browser
/// starts stays in it, also while a shell's breakaway window is open on the app's job (a breakaway is decided by the
/// immediate job first, and this one allows none). Kill-on-close, its handle (0: none) kept open for the life of the
/// app: Windows closes it at the exit, which ends what is left in it.
static ENGINE_JOB: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

/// The log line of a browser process that joined the engine's job (the e2e `term-job` looks for it).
pub const ENGINE_JOINED: &str = "the engine's browser process is in the engine's job";

/// Puts the engine's browser process `pid` in the engine's own job (see [`ENGINE_JOB`]). A pid already there is
/// skipped. Errors are logged: the browser then stays as it was, in the app's job.
pub fn keep_engine_in_job(pid: u32) {
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if pid == 0 || LAST.swap(pid, std::sync::atomic::Ordering::Relaxed) == pid {
        return;
    }
    let raw = *ENGINE_JOB.get_or_init(|| match Job::kill_on_close() {
        Ok(j) => {
            let raw = j.raw();
            std::mem::forget(j);
            raw
        }
        Err(e) => {
            log::warn!("the engine's job could not be made: {e}");
            0
        }
    });
    if raw == 0 {
        return;
    }
    let job = std::mem::ManuallyDrop::new(Job {
        handle: raw as HANDLE,
    });
    match job.assign(pid) {
        Ok(()) => log::info!("{ENGINE_JOINED} (pid {pid})"),
        Err(e) => {
            log::warn!("the engine's browser process {pid} could not join the engine's job: {e}");
        }
    }
}

/// Sets the job's limits back when dropped: also when the start unwinds (review of PR 19, 5), so a panic in it never
/// leaves the app's job open for the rest of the run. Closes the breakaway window on the gate too.
struct Restore {
    handle: HANDLE,
    before: Option<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>,
}

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(before) = &self.before
            && let Err(e) = set_limits(self.handle, before)
        {
            log::error!("the job's limits could not be set back: {e}");
        }
        gate().window_open = false;
        GATE_CHANGED.notify_all();
    }
}

/// Runs `start` with every process started meanwhile let out of the job `raw` ([`Job::raw`] of a job that stays
/// open), then the job as it was. The app starts a terminal's shell this way (`fb_term::pty::set_around_spawn`): the
/// shell's own job lets a window app the person starts from it leave, but a silent breakaway stops at a job that
/// allows one only on request, as the app's does, so the shell itself must not be in the app's job. The shell still
/// ends with the app: its own job is kill-on-close too.
///
/// Calls are one at a time, and never while the engine starts ([`engine_starting`]): the window waits up to 10 s for
/// that, then `start` runs with the job as it is (the shell then ends with the app, and so does what it starts). The
/// browser's own processes stay in the engine's job ([`keep_engine_in_job`]), which allows no breakaway.
pub fn with_silent_breakaway(raw: isize, start: &mut dyn FnMut()) {
    let (mut g, free) = wait_gate(SHELL_WAITS, |g| g.window_open || g.engine_starts > 0);
    if !free {
        drop(g);
        log::warn!("the engine's start took long: the shell starts in the app's job");
        start();
        return;
    }
    g.window_open = true;
    drop(g);
    let handle = raw as HANDLE;
    let mut restore = Restore {
        handle,
        before: None,
    };
    match limits(handle) {
        Ok(before) => {
            let mut open = before;
            open.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
            match set_limits(handle, &open) {
                Ok(()) => restore.before = Some(before),
                Err(e) => log::warn!("the job's breakaway could not be opened: {e}"),
            }
        }
        Err(e) => log::warn!("the job's limits could not be read: {e}"),
    }
    start();
    drop(restore);
}

fn limits(handle: HANDLE) -> io::Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION> {
    // SAFETY: a zeroed record is valid; it is filled by the call, which is given its size.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a live, writable record of the size passed, for the class named.
    let ok = unsafe {
        QueryInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

fn set_limits(handle: HANDLE, info: &JOBOBJECT_EXTENDED_LIMIT_INFORMATION) -> io::Result<()> {
    // SAFETY: `info` is a live record of the size passed, for the class named.
    let ok = unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const *info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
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
    fn the_wait_ends_when_the_others_have_ended_and_gives_up_at_its_limit() {
        let job = Job::kill_on_close().expect("a job");
        // No process in it: nothing to wait for.
        assert_eq!(
            job.wait_for_others(Duration::from_secs(5), || {})
                .expect("waited"),
            0
        );
        let mut child = sleeper();
        job.assign(child.id()).expect("assigned");
        // A child that runs on: the wait gives up at its limit and says it is left.
        let t0 = Instant::now();
        let mut looks = 0;
        let left = job
            .wait_for_others(Duration::from_millis(200), || looks += 1)
            .expect("waited");
        // `ping` and its console host (Windows starts one for a console program even with no window).
        assert!(left >= 1, "left: {left}");
        assert!(t0.elapsed() >= Duration::from_millis(200));
        assert!(looks >= 2, "`between` runs before each look: {looks}");
        // Once it has ended, the wait returns at once.
        child.kill().expect("killed by its own handle");
        child.wait().expect("ended");
        assert_eq!(
            job.wait_for_others(Duration::from_secs(5), || {})
                .expect("waited"),
            0
        );
    }

    fn alive(pid: u32) -> bool {
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: plain values; a null handle is checked; the handle is closed once.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code);
            CloseHandle(h);
            ok != 0 && code == 259
        }
    }

    fn end_pid(pid: u32) {
        use windows_sys::Win32::System::Threading::TerminateProcess;
        // SAFETY: plain values; a null handle is checked; the handle is closed once.
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }

    fn wait_file(path: &std::path::Path, limit: Duration) -> Option<String> {
        let t0 = Instant::now();
        while t0.elapsed() < limit {
            if let Ok(s) = std::fs::read_to_string(path)
                && !s.is_empty()
            {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// The engine's stand-in: runs only when the helper sets the variable. Once told to, it starts a waiting child
    /// (as the browser starts a renderer), writes its pid and waits.
    #[test]
    fn engine_stand_in_starts_a_child_when_told() {
        let Ok(dir) = std::env::var("FB_ENGINE_STANDIN_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        wait_file(&dir.join("go"), Duration::from_secs(30)).expect("told to start");
        let child = sleeper();
        std::fs::write(dir.join("child.txt"), child.id().to_string()).unwrap();
        std::mem::forget(child);
        std::thread::sleep(Duration::from_secs(60));
    }

    /// The helper half: in the app's kind of job, starts the engine's stand-in, puts it in the engine's job when
    /// `FB_ENGINE_JOB_ARM` is `inner`, has it start a child inside a shell's breakaway window, writes both pids and
    /// dies the way a crash does.
    #[test]
    fn engine_job_helper_starts_a_child_in_the_window_then_aborts() {
        let (Ok(out), Ok(arm)) = (
            std::env::var("FB_ENGINE_JOB_HELPER_OUT"),
            std::env::var("FB_ENGINE_JOB_ARM"),
        ) else {
            return;
        };
        let dir = std::path::Path::new(&out).parent().unwrap().to_path_buf();
        let app = Job::kill_on_close_breakaway_ok().expect("a job");
        app.assign_self().expect("in the job");
        let raw = app.raw();
        std::mem::forget(app);
        let stand_in = {
            use std::os::windows::process::CommandExt;
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "job::tests::engine_stand_in_starts_a_child_when_told",
                    "--nocapture",
                ])
                .env("FB_ENGINE_STANDIN_DIR", &dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000)
                .spawn()
                .expect("the stand-in starts")
        };
        if arm == "inner" {
            keep_engine_in_job(stand_in.id());
        }
        let mut child = None;
        with_silent_breakaway(raw, &mut || {
            std::fs::write(dir.join("go"), "go").unwrap();
            child = wait_file(&dir.join("child.txt"), Duration::from_secs(30));
        });
        let child = child.expect("the stand-in started its child");
        std::fs::write(&out, format!("{} {}", stand_in.id(), child.trim())).unwrap();
        std::process::abort();
    }

    /// Whether the stand-in's child, started inside a shell's breakaway window, outlived a crash of the app.
    fn child_outlives_a_crash(arm: &str) -> bool {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("pids.txt");
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "job::tests::engine_job_helper_starts_a_child_in_the_window_then_aborts",
                "--nocapture",
            ])
            .env("FB_ENGINE_JOB_HELPER_OUT", &out)
            .env("FB_ENGINE_JOB_ARM", arm)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success(), "the helper aborts");
        let pids: Vec<u32> = std::fs::read_to_string(&out)
            .expect("the helper wrote its pids")
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect();
        let (stand_in, child) = (pids[0], pids[1]);
        let end = Instant::now() + Duration::from_secs(10);
        while (alive(stand_in) || alive(child)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        let child_alive = alive(child);
        let stand_in_alive = alive(stand_in);
        end_pid(child);
        end_pid(stand_in);
        assert!(!stand_in_alive, "the engine's stand-in ends with the app");
        child_alive
    }

    /// Review of PR 19, 1: a process the engine's browser starts while a shell's breakaway window is open on the
    /// app's job still ends with the app, once the browser is in the engine's own job. Without that job it leaves.
    #[test]
    fn an_engine_child_started_in_a_shells_window_ends_with_the_app() {
        assert!(
            !child_outlives_a_crash("inner"),
            "in the engine's job, the child ends with the app"
        );
        assert!(
            child_outlives_a_crash("none"),
            "without it, the child left the app's job"
        );
    }

    /// Review of PR 19, 5: a start that panics still sets the job's limits back.
    #[test]
    fn a_start_that_panics_sets_the_limits_back() {
        let job = Job::kill_on_close_breakaway_ok().expect("a job");
        let raw = job.raw();
        let r = std::panic::catch_unwind(|| {
            with_silent_breakaway(raw, &mut || panic!("the start failed"));
        });
        assert!(r.is_err());
        let flags = limits(raw as HANDLE)
            .expect("the limits")
            .BasicLimitInformation
            .LimitFlags;
        assert_eq!(flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, 0);
        assert!(!gate().window_open, "the window is closed on the gate");
    }

    /// Review of PR 19, 1: no breakaway window opens while the engine starts; one waits for the engine's start.
    #[test]
    fn a_shells_window_waits_for_the_engines_start() {
        let job = Job::kill_on_close_breakaway_ok().expect("a job");
        let raw = job.raw();
        let engine = engine_starting();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            with_silent_breakaway(raw, &mut || {
                let flags = limits(raw as HANDLE)
                    .unwrap()
                    .BasicLimitInformation
                    .LimitFlags;
                tx.send(flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK != 0)
                    .unwrap();
            });
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "the window waited"
        );
        drop(engine);
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).expect("it ran"),
            "then it opened"
        );
        t.join().unwrap();
    }

    #[test]
    fn an_empty_job_lists_nothing() {
        let job = Job::kill_on_close().expect("a job");
        assert!(job.pids().expect("the list").is_empty());
        assert!(job.raw() != 0);
    }
}
