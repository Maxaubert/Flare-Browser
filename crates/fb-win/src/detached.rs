//! Opening something for the person outside the app's job (audit 2026-12-06, 2).
//!
//! The app is in a kill-on-close job ([`crate::job::Job::kill_on_close_breakaway_ok`]) so the engine never outlives
//! it. `ShellExecuteW` starts the app Windows has for a file as a child of the caller, so that app joined the job: it
//! was ended when the browser quit, and the quit waited for it first. `ShellExecuteW` takes no creation flags, so the
//! app starts a copy of itself with `CREATE_BREAKAWAY_FROM_JOB` (outside the job) that makes the one call and ends:
//! what it opens is outside the job too. The copy checks the request again, as the app does ([`crate::shell_open`]).
//!
//! When the copy cannot leave the job (the start is refused), the call runs in the app as before: it still opens, and
//! ends with the app. A breakaway leaves only the jobs that allow it, from the app's own outwards: when the app's job
//! sits inside one that allows none (the e2e runner's), the copy leaves the app's job and stays in the outer one. The
//! copy calls `ShellExecuteExW` with `SEE_MASK_NOASYNC`, so the launch is done before it ends.

use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The flag that makes the app's exe the opener copy: `FlareBrowser.exe --open-detached <what> <path>`.
pub const OPEN_FLAG: &str = "--open-detached";

/// `CREATE_BREAKAWAY_FROM_JOB`: the child is not in the caller's job (the job must allow it).
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// What the copy is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// A downloaded file with the app Windows has for it.
    File,
    /// A downloaded file shown selected in its folder in Explorer.
    Folder,
}

impl Open {
    pub fn word(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Folder => "folder",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        match w {
            "file" => Some(Self::File),
            "folder" => Some(Self::Folder),
            _ => None,
        }
    }

    /// The call itself, in this process (the copy's, or the app's when the copy could not leave the job).
    fn run_here(self, path: &Path) -> Result<(), String> {
        match self {
            Self::File => crate::shell_open::open_file_on_worker(path),
            Self::Folder => crate::shell_open::show_in_folder_on_worker(path),
        }
    }
}

/// The copy's whole work, from its arguments after [`OPEN_FLAG`]: exactly a word and a path. Exit code 0 when it
/// opened, 1 when it was refused or failed, 2 for arguments that are not a request.
pub fn run_copy(args: &[String]) -> u8 {
    let [word, path] = args else {
        return 2;
    };
    let Some(what) = Open::from_word(word) else {
        return 2;
    };
    match what.run_here(Path::new(path)) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// How long the app waits for the copy's answer (the copy waits on the app it starts).
pub const ANSWER_WAIT: Duration = Duration::from_secs(30);

/// Opens `path` as `what` outside the app's job, through a copy of `exe` (the app's own exe). Call on a worker: it
/// waits up to `wait` for the copy's answer. A copy that cannot leave the job runs the call here instead.
pub fn open(exe: &Path, what: Open, path: &Path, wait: Duration) -> Result<(), String> {
    crate::shell_open::file_target(path)?;
    let args = [OPEN_FLAG, what.word(), &path.to_string_lossy()];
    let mut child = match spawn_outside_job(exe, &args) {
        Ok(c) => c,
        Err(e) => {
            log::info!("the opener could not leave the job ({e}): opened from the app");
            return what.run_here(path);
        }
    };
    // The copy has no window of its own: it may bring what it opens to the front, as the app could.
    // SAFETY: a plain call with a process id.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id());
    }
    match wait_exit(&mut child, wait) {
        Some(0) => Ok(()),
        Some(code) => Err(format!("the opener could not open it (code {code})")),
        // Still waiting on the app it starts: it goes on alone, and what it then finds is not heard (review of
        // PR 19, 10).
        None => {
            log::warn!(
                "the opener copy {} still runs after {} s: its answer is not waited for",
                child.id(),
                wait.as_secs()
            );
            Ok(())
        }
    }
}

/// Starts `exe` with `args` outside the caller's job (`CREATE_BREAKAWAY_FROM_JOB`), with no console and no handles
/// of ours. An error when the job does not allow it (access denied), or the start failed.
pub fn spawn_outside_job(exe: &Path, args: &[&str]) -> io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW)
        .spawn()
}

/// The child's exit code once it ends, or None after `wait`.
fn wait_exit(child: &mut Child, wait: Duration) -> Option<i32> {
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Some(s.code().unwrap_or(1)),
            Ok(None) if t0.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(20)); // sync-ok: on the opener's own worker thread
            }
            Ok(None) | Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::Job;

    #[test]
    fn the_copy_takes_exactly_a_known_word_and_a_path() {
        assert_eq!(run_copy(&[]), 2);
        assert_eq!(run_copy(&["file".into()]), 2);
        assert_eq!(run_copy(&["run".into(), "C:\\x.exe".into()]), 2);
        assert_eq!(
            run_copy(&["file".into(), "C:\\a".into(), "extra".into()]),
            2
        );
        // A path that is not a whole one is refused before Windows sees it.
        assert_eq!(run_copy(&["file".into(), "x.zip".into()]), 1);
        assert_eq!(run_copy(&["folder".into(), "dl\\x.zip".into()]), 1);
        for w in [Open::File, Open::Folder] {
            assert_eq!(Open::from_word(w.word()), Some(w));
        }
    }

    #[test]
    fn open_refuses_a_path_that_is_not_whole_before_starting_anything() {
        let exe = std::env::current_exe().unwrap();
        assert!(open(&exe, Open::File, Path::new("x.zip"), Duration::from_secs(1)).is_err());
    }

    fn alive(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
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
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, TerminateProcess,
        };
        // SAFETY: plain values; a null handle is checked; the handle is closed once.
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }

    /// The helper half: runs only when the parent test sets the variable. In the app's kind of job, it starts two
    /// waiting children, one outside the job and one in it, writes their pids and dies the way a crash does.
    #[test]
    fn breakaway_helper_starts_two_children_then_aborts() {
        let Ok(out) = std::env::var("FB_BREAKAWAY_HELPER_OUT") else {
            return;
        };
        let job = Job::kill_on_close_breakaway_ok().expect("a job");
        job.assign_self().expect("in the job");
        std::mem::forget(job);
        let ping = std::path::Path::new(&std::env::var("SystemRoot").unwrap())
            .join("System32")
            .join("PING.EXE");
        let args = ["-n", "120", "127.0.0.1"];
        let outside = spawn_outside_job(&ping, &args).expect("started outside the job");
        let inside = {
            use std::os::windows::process::CommandExt;
            Command::new(&ping)
                .args(args)
                .stdout(Stdio::null())
                .creation_flags(0x0800_0000)
                .spawn()
                .expect("started in the job")
        };
        std::fs::write(&out, format!("{} {}", outside.id(), inside.id())).unwrap();
        std::process::abort();
    }

    /// Audit 2026-12-06, 2: what the app opens outside its job outlives the app (here a crash; a quit closes the
    /// job the same way), and a child started the plain way still ends with it.
    #[test]
    fn a_child_started_outside_the_job_outlives_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("pids.txt");
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "detached::tests::breakaway_helper_starts_two_children_then_aborts",
                "--nocapture",
            ])
            .env("FB_BREAKAWAY_HELPER_OUT", &out)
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
        let (outside, inside) = (pids[0], pids[1]);
        let end = Instant::now() + Duration::from_secs(10);
        while alive(inside) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        let (outside_alive, inside_alive) = (alive(outside), alive(inside));
        end_pid(outside);
        end_pid(inside);
        assert!(!inside_alive, "a child in the job ends with the app");
        assert!(outside_alive, "the child outside the job outlives the app");
    }
}
