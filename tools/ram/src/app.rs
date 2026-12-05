//! One run of the app for the RAM tool: a throwaway profile, the app started with `--e2e` (parked off-screen,
//! unfocusable) inside a Job Object of the tool's with kill-on-close, and the e2e hook (`<profile>\e2e\`) to drive it:
//! the app writes `state.json`, the tool writes `cmd.json` and `quit`. Processes are found and ended by job and PID
//! only, never by name.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use fb_win::job::Job;
use fb_win::mem::JobMem;
use fb_win::names::{E2E_CMD_FILE, E2E_FOLDER, E2E_QUIT_FILE, E2E_STATE_FILE};
use serde_json::{Value, json};

/// The largest state file read.
const STATE_MAX: u64 = 32 * 1024 * 1024;

pub struct App {
    profile: Option<tempfile::TempDir>,
    child: Child,
    job: Option<Job>,
    seq: u64,
}

impl App {
    /// Starts `exe` on a new throwaway profile (made ready by `prepare`) with `flags`, opening `url` (none: what the
    /// profile's session holds, or a blank tab).
    pub fn start(
        exe: &Path,
        url: Option<&str>,
        flags: &[OsString],
        prepare: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Self, String> {
        let profile = tempfile::Builder::new()
            .prefix("fb-ram-")
            .tempdir()
            .map_err(|e| format!("a profile folder: {e}"))?;
        prepare(profile.path()).map_err(|e| format!("the profile: {e}"))?;
        let job = Job::kill_on_close().map_err(|e| format!("the tool's job: {e}"))?;
        let mut command = Command::new(exe);
        command
            .arg("--e2e")
            .arg("--user-data-dir")
            .arg(profile.path())
            .args(flags);
        if let Some(u) = url {
            command.arg(u);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("the app did not start: {e}"))?;
        if let Err(e) = job.assign(child.id()) {
            // Outside the job nothing would end it: it is ended by its own handle (so by PID).
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the app could not join the tool's job: {e}"));
        }
        Ok(Self {
            profile: Some(profile),
            child,
            job: Some(job),
            seq: 0,
        })
    }

    fn hook(&self) -> PathBuf {
        self.profile
            .as_ref()
            .map_or_else(PathBuf::new, |p| p.path().join(E2E_FOLDER))
    }

    /// The app's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The app's last state (its size is looked at before it is read).
    pub fn state(&self) -> Option<Value> {
        let path = self.hook().join(E2E_STATE_FILE);
        if std::fs::metadata(&path).ok()?.len() > STATE_MAX {
            return None;
        }
        serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()
    }

    /// Waits until the state says `want`.
    pub fn wait_for(
        &mut self,
        what: &str,
        within: Duration,
        want: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let t0 = Instant::now();
        while t0.elapsed() < within {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("the app ended ({status}) while waiting for {what}"));
            }
            if let Some(s) = self.state()
                && want(&s)
            {
                return Ok(s);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!("no {what} within {within:?}"))
    }

    /// One thing the person would do (`{"do": ...}`), through the app's own handler; waits until it is done.
    pub fn cmd(&mut self, mut cmd: Value) -> Result<Value, String> {
        self.seq += 1;
        let id = self.seq;
        cmd["id"] = json!(id);
        let tmp = self.hook().join("cmd.json.tmp");
        std::fs::write(&tmp, cmd.to_string()).map_err(|e| format!("a command: {e}"))?;
        let target = self.hook().join(E2E_CMD_FILE);
        let t0 = Instant::now();
        while target.exists() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::rename(&tmp, &target).map_err(|e| format!("a command: {e}"))?;
        self.wait_for("a command done", Duration::from_secs(15), |s| {
            s["cmd_done"].as_u64().unwrap_or(0) >= id
        })
    }

    /// The memory of every process in the job now. A process that ended between the list and the look is looked
    /// at again with a new list.
    pub fn mem(&self) -> Result<JobMem, String> {
        let job = self.job.as_ref().ok_or("no job")?;
        for _ in 0..10 {
            let m = fb_win::mem::of_job(job).map_err(|e| format!("the job's memory: {e}"))?;
            if m.gone == 0 {
                return Ok(m);
            }
        }
        Err("the job's processes kept changing".into())
    }

    /// Asks the app to quit and waits for it to end.
    pub fn quit(&mut self) -> Result<(), String> {
        std::fs::write(self.hook().join(E2E_QUIT_FILE), b"").map_err(|e| format!("quit: {e}"))?;
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(20) {
            if let Ok(Some(_)) = self.child.try_wait() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("the app did not end within 20 s of the quit".into())
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Whatever is left in the job ends with it (kill-on-close: by job, never by name), before the profile goes.
        drop(self.job.take());
        let _ = self.child.wait();
        drop(self.profile.take());
    }
}
