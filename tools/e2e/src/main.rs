//! fb-e2e: the headless end-to-end runner (the pattern of Flare's `tools/e2e`, written new).
//!
//! `fb-e2e --exe <path>\FlareBrowser.exe [--list] [--keep] [filter ...]`
//!
//! Each scenario starts the app with `--e2e` and a throwaway `--user-data-dir`, inside a Job Object of
//! the runner's with kill-on-close, and talks to it through the e2e hook folder (`<profile>\e2e\`: the
//! app writes `state.json`, the runner creates `quit`). Test pages come from a tiny HTTP server on
//! 127.0.0.1. The app's window is parked off-screen and unfocusable; a scenario fails if it is not.
//! Processes are found and ended by job and PID only, never by name (build rule 4).

mod server;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

use fb_win::job::Job;
use serde_json::Value;

use fb_win::names::{E2E_QUIT_FILE as QUIT_FILE, E2E_STATE_FILE as STATE_FILE};
/// The title of the boot page.
const BOOT_TITLE: &str = "fb-e2e boot";

struct Opts {
    exe: PathBuf,
    keep: bool,
    list: bool,
    filters: Vec<String>,
}

fn parse() -> Result<Opts, String> {
    let mut exe = None;
    let (mut keep, mut list, mut filters) = (false, false, Vec::new());
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--exe" => exe = it.next().map(PathBuf::from),
            "--keep" => keep = true,
            "--list" => list = true,
            f if f.starts_with('-') => return Err(format!("unknown flag {f}")),
            f => filters.push(f.to_string()),
        }
    }
    let exe = match (exe, list) {
        (Some(e), _) => e,
        (None, true) => PathBuf::new(),
        (None, false) => return Err("--exe <path to FlareBrowser.exe> is needed".into()),
    };
    Ok(Opts {
        exe,
        keep,
        list,
        filters,
    })
}

type Scenario = fn(&Ctx) -> Result<(), String>;

const SCENARIOS: &[(&str, Scenario)] = &[("boot", boot), ("reap", reap), ("fail-exit", fail_exit)];

/// What a scenario has: the exe, the test server and whether to keep the profile folders.
struct Ctx {
    exe: PathBuf,
    base: String,
    keep: bool,
}

fn main() -> ExitCode {
    let opts = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("fb-e2e: {e}");
            return ExitCode::from(2);
        }
    };
    let chosen: Vec<_> = SCENARIOS
        .iter()
        .filter(|(name, _)| {
            opts.filters.is_empty() || opts.filters.iter().any(|f| name.contains(f.as_str()))
        })
        .collect();
    if opts.list {
        for (name, _) in &chosen {
            println!("{name}");
        }
        return ExitCode::SUCCESS;
    }
    if !opts.exe.is_file() {
        eprintln!("fb-e2e: no exe at {}", opts.exe.display());
        return ExitCode::from(2);
    }
    let base = match server::start() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("fb-e2e: the test server: {e}");
            return ExitCode::from(2);
        }
    };
    let ctx = Ctx {
        exe: opts.exe,
        base,
        keep: opts.keep,
    };
    let mut failed = 0;
    for (name, run) in &chosen {
        let t0 = Instant::now();
        match run(&ctx) {
            Ok(()) => println!("PASS {name} ({} ms)", t0.elapsed().as_millis()),
            Err(e) => {
                failed += 1;
                println!("FAIL {name} ({} ms): {e}", t0.elapsed().as_millis());
            }
        }
    }
    println!(
        "{} scenarios run: {} passed, {failed} failed",
        chosen.len(),
        chosen.len() - failed
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// One run of the app: its throwaway profile, its process and the runner's job around it. Dropping it
/// ends whatever is left in the job (kill-on-close) and removes the profile unless `--keep`.
struct Run {
    profile: Option<tempfile::TempDir>,
    child: Child,
    job: Option<Job>,
    keep: bool,
}

impl Run {
    fn start(ctx: &Ctx, url: &str) -> Result<Self, String> {
        Self::start_in(ctx, url, |_| Ok(()))
    }

    /// As `start`, with `prepare` run on the empty profile folder before the app starts.
    fn start_in(
        ctx: &Ctx,
        url: &str,
        prepare: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Self, String> {
        let profile = tempfile::Builder::new()
            .prefix("fb-e2e-")
            .tempdir()
            .map_err(|e| format!("a profile folder: {e}"))?;
        prepare(profile.path()).map_err(|e| format!("the profile could not be prepared: {e}"))?;
        let job = Job::kill_on_close().map_err(|e| format!("the runner's job: {e}"))?;
        let mut child = Command::new(&ctx.exe)
            .arg("--e2e")
            .arg("--user-data-dir")
            .arg(profile.path())
            .arg(url)
            .spawn()
            .map_err(|e| format!("the app did not start: {e}"))?;
        // The app makes no child before its window and engine exist, so it is in the job before any.
        if let Err(e) = job.assign(child.id()) {
            // Outside the job nothing would end it: it is ended here, by its own handle (so by PID).
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the app could not join the runner's job: {e}"));
        }
        Ok(Self {
            profile: Some(profile),
            child,
            job: Some(job),
            keep: ctx.keep,
        })
    }

    fn profile(&self) -> &Path {
        self.profile.as_ref().map_or(Path::new(""), |p| p.path())
    }

    fn hook(&self) -> PathBuf {
        self.profile().join(fb_win::names::E2E_FOLDER)
    }

    /// The processes alive in the runner's job now.
    fn job_pids(&self) -> Result<Vec<u32>, String> {
        self.job
            .as_ref()
            .ok_or("no job")?
            .pids()
            .map_err(|e| format!("the job's processes: {e}"))
    }

    /// The app's last written state.
    fn state(&self) -> Option<Value> {
        let text = std::fs::read_to_string(self.hook().join(STATE_FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Waits until the state says `want`, or fails with the last state seen.
    fn wait_for(
        &mut self,
        what: &str,
        within: Duration,
        want: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let t0 = Instant::now();
        let mut last = None;
        while t0.elapsed() < within {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("the app ended ({status}) while waiting for {what}"));
            }
            if let Some(s) = self.state() {
                if want(&s) {
                    return Ok(s);
                }
                last = Some(s);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(format!("no {what} within {within:?}; last state: {last:?}"))
    }

    /// Asks the app to quit through the hook and waits for it to end with code 0.
    fn quit(&mut self) -> Result<(), String> {
        std::fs::write(self.hook().join(QUIT_FILE), b"")
            .map_err(|e| format!("the quit request: {e}"))?;
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(15) {
            if let Ok(Some(status)) = self.child.try_wait() {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("the app ended with {status}"))
                };
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("the app did not end within 15 s of the quit request".into())
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Anything still in the runner's job ends with it (kill-on-close: by job, never by name). The job
        // goes first, so the profile folder is no longer held when it is removed.
        drop(self.job.take());
        let _ = self.child.wait();
        if let Some(p) = self.profile.take()
            && self.keep
        {
            println!("  kept {}", p.keep().display());
        }
    }
}

/// The window is parked off-screen, unfocusable, off the taskbar and not in the foreground.
fn check_park(state: &Value) -> Result<(), String> {
    let problems = state["park"]["problems"]
        .as_array()
        .ok_or("the state has no park report")?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("the window is not headless: {problems:?}"))
    }
}

/// The profile folder holds only what the app may write there.
fn check_profile(profile: &Path) -> Result<(), String> {
    let mut names: Vec<String> = std::fs::read_dir(profile)
        .map_err(|e| format!("the profile folder: {e}"))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for need in [fb_win::names::WEBVIEW_FOLDER, fb_win::names::LOG_FOLDER] {
        if !names.iter().any(|n| n == need) {
            return Err(format!("the profile has no {need} folder: {names:?}"));
        }
    }
    let allowed = [
        fb_win::names::WEBVIEW_FOLDER,
        fb_win::names::LOG_FOLDER,
        fb_win::names::E2E_FOLDER,
    ];
    let extra: Vec<_> = names
        .iter()
        .filter(|n| !allowed.contains(&n.as_str()))
        .collect();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("the profile holds more than it should: {extra:?}"))
    }
}

/// The default profile folders (`%APPDATA%\FlareBrowser`, `%LOCALAPPDATA%\FlareBrowser`): a run with its
/// own profile must never make them.
fn default_folders() -> Vec<PathBuf> {
    ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|d| PathBuf::from(d).join(fb_win::names::PROFILE_FOLDER))
        .collect()
}

/// `boot`: start with a throwaway profile, load a local page, read its title through the e2e hook, quit.
fn boot(ctx: &Ctx) -> Result<(), String> {
    let defaults_before: Vec<bool> = default_folders().iter().map(|d| d.exists()).collect();
    let url = format!("{}/boot", ctx.base);
    let mut run = Run::start(ctx, &url)?;
    let first = run.wait_for("a first state", Duration::from_secs(20), |_| true)?;
    check_park(&first)?;
    let state = run.wait_for("the boot page's title", Duration::from_secs(45), |s| {
        s["title"] == BOOT_TITLE && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&state)?;
    if state["probe"]["title"] != BOOT_TITLE {
        return Err(format!(
            "the controller's own title differs: {}",
            state["probe"]
        ));
    }
    if !state["url"].as_str().is_some_and(|u| u.starts_with(&url)) {
        return Err(format!("the page is at {} not {url}", state["url"]));
    }
    if state["probe"]["visible"] != true {
        return Err("the page view is not visible in its (parked) window".into());
    }
    let b = &state["probe"]["bounds"];
    if b[2].as_i64().unwrap_or(0) <= 0 || b[3].as_i64().unwrap_or(0) <= 0 {
        return Err(format!("the page view has no size: {b}"));
    }
    run.quit()?;
    check_profile(run.profile())?;
    if !run.profile().join("logs").join("fb.log").is_file() {
        return Err("no log file in the profile".into());
    }
    for (dir, before) in default_folders().iter().zip(defaults_before) {
        if !before && dir.exists() {
            return Err(format!("the run made the default folder {}", dir.display()));
        }
    }
    Ok(())
}

/// `reap`: after a quit, no process from the job is alive.
fn reap(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/boot", ctx.base))?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    let pids = run.job_pids()?;
    // The app and at least the WebView2 browser process.
    if pids.len() < 2 {
        return Err(format!(
            "the job holds only {pids:?}: the browser is not in it"
        ));
    }
    run.quit()?;
    let t0 = Instant::now();
    loop {
        let left = run.job_pids()?;
        if left.is_empty() {
            break;
        }
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!(
                "{} processes outlived the app: {left:?}",
                left.len()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // A process leaves the job's list as it ends; its handle is signalled a moment later.
    let t0 = Instant::now();
    let mut alive: Vec<u32> = pids.iter().copied().filter(|p| pid_alive(*p)).collect();
    while !alive.is_empty() && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
        alive.retain(|p| pid_alive(*p));
    }
    if alive.is_empty() {
        println!("  {} processes were in the job, none is left", pids.len());
        Ok(())
    } else {
        Err(format!("still alive after the quit: {alive:?}"))
    }
}

/// `fail-exit`: a start that fails after the job is set up ends with a non-zero exit code. A file named
/// like the e2e hook's folder in the profile makes the hook's folder fail (exit code 1).
fn fail_exit(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/boot", ctx.base), |p| {
        std::fs::write(p.join(fb_win::names::E2E_FOLDER), b"")
    })?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(30) {
        if let Ok(Some(status)) = run.child.try_wait() {
            return match status.code() {
                Some(1) => Ok(()),
                _ => Err(format!("the app ended with {status}, not exit code 1")),
            };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("the app did not end within 30 s of a failed start".into())
}

/// Is the process `pid` still running? (By PID: open it and ask whether it has ended.)
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: a plain open by id; a null answer means no such process (or none we may see).
    let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if h.is_null() {
        return false;
    }
    // SAFETY: `h` is a live process handle, closed once below.
    let running = unsafe { WaitForSingleObject(h, 0) } == WAIT_TIMEOUT;
    // SAFETY: `h` came from OpenProcess above.
    unsafe { CloseHandle(h) };
    running
}
