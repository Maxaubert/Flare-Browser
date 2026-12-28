//! The terminal panel scenarios (PR 8). The panel is opened with Ctrl+` through the app's own key handler, and
//! typing goes through the window as real Slint key events into the panel's body (never system input: the window
//! stays parked and unfocused). The shell under `--e2e` starts with `-NoProfile`.
//!
//! - `term-lazy`: with the panel never opened, nothing of it exists: no panel, no ConPTY loaded, no
//!   `OpenConsole.exe` or shell in the job.
//! - `term-echo`: Ctrl+` opens the panel with a shell; `echo fb-ok` typed into it prints a row that is exactly
//!   `fb-ok` (not the typed line); the ConPTY in use is the bundled one beside the exe, and its `OpenConsole.exe`
//!   is in the job.
//! - `term-dock`: the dock moves right, bottom and left: each time the panel is on that side of the page, the page
//!   rectangle (as Slint lays it out, and the web view's own bounds) and the panel rectangle do not overlap.
//! - `term-detach`: the panel detaches into its own window (parked off-screen and unfocusable too) and docks
//!   again; the shell is the same PID before and after, and it still answers. The detached window's own close
//!   docks the panel again, hidden.
//! - `term-quit`: a quit with a running shell leaves nothing from the job: no `OpenConsole.exe`, no shell.
//! - `term-features`: the bar's terminal button opens the panel; a row is selected by a pointer drag and Ctrl+C
//!   copies it (to the e2e's own clipboard), Ctrl+V pastes it back into the shell; find counts a word; a
//!   Ctrl+click on a web address opens it as a browser tab; a second terminal tab starts its own shell and closes.
//! - `term-settings`: the dock's side is written to `settings.json` and a restart on the same profile opens the
//!   panel there.
//! - `term-sidebar-slide` (PR 11): docked at the bottom, the grid keeps its columns while the sidebar's slide is
//!   held mid-way, and fits once to the wider area at the slide's end.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{Ctx, Run, check_park, pid_alive};

/// The first prompt can take a while on a cold CI machine (PowerShell 7's first start).
const SHELL_WAIT: Duration = Duration::from_secs(90);
const WAIT: Duration = Duration::from_secs(30);
/// What `echo` prints.
const MARK: &str = "fb-ok";

pub(crate) fn term(s: &Value) -> &Value {
    &s["term"]
}

fn panel(s: &Value) -> &Value {
    &s["term"]["panel"]
}

/// The shell's PID of the tab in front (0 while it starts).
fn shell_pid(s: &Value) -> u64 {
    let p = panel(s);
    let i = p["active"].as_u64().unwrap_or(0) as usize;
    p["tabs"][i]["pid"].as_u64().unwrap_or(0)
}

/// The screen's rows of the tab in front.
pub(crate) fn screen(s: &Value) -> Vec<String> {
    panel(s)["screen"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| r.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// A row of the screen reads exactly `text` (trimmed).
pub(crate) fn has_row(s: &Value, text: &str) -> bool {
    screen(s).iter().any(|r| r.trim() == text)
}

/// The panel has a tab whose shell started and drew something.
pub(crate) fn shell_ready(s: &Value) -> bool {
    shell_pid(s) > 0 && screen(s).iter().any(|r| !r.trim().is_empty())
}

/// The full image path of a process, by its PID (read only; never used to end anything).
fn image_of(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    // SAFETY: a plain open by id; a null answer means no such process (or none we may see).
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    // SAFETY: `h` is live; `buf` holds `size` units and `size` is a valid in/out pointer.
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) };
    // SAFETY: `h` came from OpenProcess above.
    unsafe { CloseHandle(h) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..size as usize]))
}

/// The file name of a process's image, lowercased.
fn image_name(pid: u32) -> Option<String> {
    image_of(pid).map(|p| {
        p.rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    })
}

/// The job's processes with the given image name.
fn job_named(run: &Run, name: &str) -> Result<Vec<u32>, String> {
    Ok(run
        .job_pids()?
        .into_iter()
        .filter(|p| image_name(*p).is_some_and(|n| n == name))
        .collect())
}

/// Starts a run on the boot page and waits for it.
pub(crate) fn start(ctx: &Ctx) -> Result<Run, String> {
    let mut run = Run::start(ctx, &format!("{}/boot", ctx.base))?;
    let s = run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    Ok(run)
}

/// Ctrl+` through the app's key handler, then the first prompt.
pub(crate) fn open(run: &mut Run) -> Result<Value, String> {
    run.key("ctrl+`")?;
    let s = run.wait_for("the terminal's first prompt", SHELL_WAIT, shell_ready)?;
    if term(&s)["open"] != true {
        return Err(format!("the panel is not open: {}", term(&s)));
    }
    Ok(s)
}

/// Types `line` and Enter into the window that holds the keys (real Slint key events), and waits for a row that
/// reads exactly `want`.
pub(crate) fn run_line(run: &mut Run, line: &str, want: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "type-here", "text": line}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for(&format!("a row reading {want}"), WAIT, |s| has_row(s, want))
        .map_err(|e| {
            let last = run.state().map(|s| screen(&s)).unwrap_or_default();
            format!("{e}\n  screen: {last:#?}")
        })
}

/// A rectangle [x, y, w, h] from the state.
fn rect(v: &Value) -> Result<(i64, i64, i64, i64), String> {
    let n = |i: usize| v[i].as_i64().ok_or_else(|| format!("not a rectangle: {v}"));
    Ok((n(0)?, n(1)?, n(2)?, n(3)?))
}

fn overlaps(a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// `term-lazy`: the panel never opened, so nothing terminal-related exists.
pub fn lazy(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let s = run.wait_for("a state", WAIT, |_| true)?;
    if term(&s)["made"] != false || !panel(&s).is_null() {
        return Err(format!("the panel exists before Ctrl+`: {}", term(&s)));
    }
    if !term(&s)["conpty"].is_null() {
        return Err(format!("ConPTY is loaded already: {}", term(&s)["conpty"]));
    }
    for name in [
        "openconsole.exe",
        "pwsh.exe",
        "powershell.exe",
        "conhost.exe",
    ] {
        let found = job_named(&run, name)?;
        if !found.is_empty() {
            return Err(format!("{name} runs before the panel opened: {found:?}"));
        }
    }
    run.quit()
}

/// `term-echo`: a shell answers `echo fb-ok`, through the bundled ConPTY.
pub fn echo(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let s = open(&mut run)?;
    check_park(&s)?;
    run_line(&mut run, &format!("echo {MARK}"), MARK)?;
    let s = run.wait_for("a state", WAIT, |_| true)?;
    // The ConPTY in use is the one fetched and copied beside the exe.
    let conpty = term(&s)["conpty"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let exe_dir = ctx
        .exe
        .canonicalize()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let exe_dir = exe_dir.trim_start_matches(r"\\?\").to_string();
    if !conpty.ends_with("\\conpty.dll") || !conpty.starts_with(&exe_dir) {
        return Err(format!(
            "the ConPTY in use is {conpty}, not the bundled one in {exe_dir}"
        ));
    }
    let consoles = job_named(&run, "openconsole.exe")?;
    let bundled = consoles
        .iter()
        .any(|p| image_of(*p).is_some_and(|i| i.to_lowercase().starts_with(&exe_dir)));
    if !bundled {
        return Err(format!(
            "no OpenConsole.exe from {exe_dir} in the job: {consoles:?}"
        ));
    }
    println!(
        "  shell pid {}, OpenConsole {consoles:?}, {} frames",
        shell_pid(&s),
        panel(&s)["frames"]
    );
    run.quit()
}

/// `term-dock`: right, bottom, left; the page and the panel never overlap.
pub fn dock(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    for place in ["right", "bottom", "left"] {
        run.cmd(json!({"do": "term-dock", "place": place}))?;
        let s = run.wait_for(&format!("the panel docked {place}"), WAIT, |s| {
            let t = term(s);
            t["place"] == place
                && t["docked"] == true
                && t["panel_rect"][2].as_i64().unwrap_or(0) > 0
                && t["panel_rect"][3].as_i64().unwrap_or(0) > 0
                && rect(&s["ui"]["page_rect"])
                    .ok()
                    .zip(rect(&s["bounds"]).ok())
                    .is_some_and(|(a, b)| a == b)
        })?;
        check_park(&s)?;
        let page = rect(&s["ui"]["page_rect"])?;
        let panel = rect(&term(&s)["panel_rect"])?;
        let bounds = rect(&s["bounds"])?;
        if page.2 <= 0 || page.3 <= 0 {
            return Err(format!("{place}: the page has no area: {page:?}"));
        }
        if overlaps(page, panel) || overlaps(bounds, panel) {
            return Err(format!(
                "{place}: the page {page:?} (view {bounds:?}) and the panel {panel:?} overlap"
            ));
        }
        let on_side = match place {
            "right" => panel.0 >= page.0 + page.2,
            "bottom" => panel.1 >= page.1 + page.3,
            _ => panel.0 + panel.2 <= page.0,
        };
        if !on_side {
            return Err(format!(
                "{place}: the panel {panel:?} is not on that side of the page {page:?}"
            ));
        }
        println!("  {place}: page {page:?}, panel {panel:?}");
    }
    // Hidden again, the page has the whole area back.
    run.key("ctrl+`")?;
    let s = run.wait_for("the panel hidden", WAIT, |s| {
        term(s)["open"] == false && term(s)["docked"] == false
    })?;
    let page = rect(&s["ui"]["page_rect"])?;
    if term(&s)["panel_rect"][2].as_i64().unwrap_or(-1) != 0 {
        return Err(format!("a hidden panel has a box: {}", term(&s)));
    }
    println!("  hidden: page {page:?}");
    // Hidden, the timer slows down; opened again, a quiet shell is looked at seldom (audit 2026-12-13, 15) and its
    // output still shows.
    run.wait_for("the hidden panel's slow timer", WAIT, |s| {
        term(s)["tick_ms"] == 500
    })?;
    std::thread::sleep(Duration::from_millis(1200));
    run.key("ctrl+`")?;
    run.wait_for("the panel open again, quiet", WAIT, |s| {
        term(s)["open"] == true && term(s)["tick_ms"] == 100
    })?;
    run_line(&mut run, "echo fb-again", "fb-again")?;
    run.quit()
}

/// The grid's columns of the tab in front (0 when there is none).
fn cols(s: &Value) -> u64 {
    panel(s)["cols"].as_u64().unwrap_or(0)
}

/// `term-sidebar-slide` (PR 11): a terminal docked at the bottom keeps its grid while the sidebar slides (Flare's
/// fit hold), and fits once to the last width when the slide ends.
pub fn sidebar_slide(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    run.cmd(json!({"do": "term-dock", "place": "bottom"}))?;
    run.wait_for("the panel docked at the bottom", WAIT, |s| {
        term(s)["place"] == "bottom"
            && term(s)["docked"] == true
            && cols(s) > 0
            && s["sidebar"]["sliding"] == false
    })?;
    // The grid settles to the dock's width (a few ticks).
    std::thread::sleep(Duration::from_millis(600));
    let s = run.wait_for("a state", WAIT, |_| true)?;
    let before = cols(&s);
    // A collapse held 60 ms into its time: the sidebar is mid-way, the page area wider, the grid as it was.
    run.cmd(json!({"do": "sidebar-at", "ms": 60}))?;
    run.wait_for("the sidebar mid-slide", WAIT, |s| {
        s["sidebar"]["mode"] == "collapsed" && s["sidebar"]["sliding"] == true
    })?;
    // Many of the terminal's 16 ms ticks go by while it is held.
    std::thread::sleep(Duration::from_millis(500));
    let s = run.wait_for("a state", WAIT, |_| true)?;
    if s["sidebar"]["sliding"] != true || cols(&s) != before {
        return Err(format!(
            "the grid did not hold while the sidebar slid: {before} columns before, {} during (sliding {})",
            cols(&s),
            s["sidebar"]["sliding"]
        ));
    }
    // Let go: at the end the grid fits once to the wider area.
    run.cmd(json!({"do": "sidebar-hold", "ms": null}))?;
    let s = run
        .wait_for("the grid fitted after the slide", WAIT, |s| {
            s["sidebar"]["sliding"] == false && cols(s) > before
        })
        .map_err(|e| {
            let s = run.state().unwrap_or_default();
            format!("{e}: {before} columns before, {} after", cols(&s))
        })?;
    check_park(&s)?;
    println!(
        "  {before} columns before and during the slide, {} after it",
        cols(&s)
    );
    run_line(&mut run, "echo fb-fit", "fb-fit")?;
    run.quit()
}

/// The detached window is owned by the main window (spec section 11).
fn check_owner(s: &Value) -> Result<(), String> {
    let owner = term(s)["window"]["owner"].as_i64().unwrap_or(0);
    let main = s["hwnd"].as_i64().unwrap_or(-1);
    if owner != main {
        return Err(format!(
            "the detached window's owner is {owner}, not the main window {main}"
        ));
    }
    Ok(())
}

/// `term-detach`: out into its own window and back, the same shell all along.
pub fn detach(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let s = open(&mut run)?;
    let pid = shell_pid(&s);
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    let s = run.wait_for("the detached window", WAIT, |s| {
        let w = &term(s)["window"];
        term(s)["place"] == "detached"
            && w["styled"] == true
            && w["hwnd"].as_i64().unwrap_or(0) != 0
            && w["body"][0].as_i64().unwrap_or(0) > 0
    })?;
    check_park(&s)?;
    check_owner(&s)?;
    let w = &term(&s)["window"];
    let problems = w["problems"].as_array().cloned().unwrap_or_default();
    if !problems.is_empty() {
        return Err(format!("the detached window is not headless: {problems:?}"));
    }
    if term(&s)["docked"] != false {
        return Err("a detached panel still takes space in the window".into());
    }
    if shell_pid(&s) != pid {
        return Err(format!("the shell changed: {pid} -> {}", shell_pid(&s)));
    }
    // It still answers, typed into the detached window.
    run_line(&mut run, "echo fb-out", "fb-out")?;
    // The Dock button.
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    let s = run.wait_for("the panel docked again", WAIT, |s| {
        term(s)["docked"] == true && term(s)["window"].is_null()
    })?;
    if shell_pid(&s) != pid {
        return Err(format!("the shell changed: {pid} -> {}", shell_pid(&s)));
    }
    run_line(&mut run, "echo fb-back", "fb-back")?;
    // Out again, then the window's own close: docked again, hidden.
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    let s = run.wait_for("the detached window again", WAIT, |s| {
        let w = &term(s)["window"];
        w["styled"] == true && w["hwnd"].as_i64().unwrap_or(0) != 0
    })?;
    check_park(&s)?;
    check_owner(&s)?;
    let problems = term(&s)["window"]["problems"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !problems.is_empty() {
        return Err(format!(
            "the second detached window is not headless: {problems:?}"
        ));
    }
    run.cmd(json!({"do": "term-close-window"}))?;
    let s = run.wait_for("the window closed and the panel hidden", WAIT, |s| {
        term(s)["window"].is_null() && term(s)["open"] == false && term(s)["place"] != "detached"
    })?;
    if shell_pid(&s) != pid {
        return Err(format!("the shell changed: {pid} -> {}", shell_pid(&s)));
    }
    println!("  shell pid {pid} kept through detach, dock and the window's close");
    run.quit()
}

/// `term-quit`: nothing from the job outlives a quit with a running shell.
pub fn quit(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let s = open(&mut run)?;
    let shell = u32::try_from(shell_pid(&s)).unwrap_or(0);
    let consoles = job_named(&run, "openconsole.exe")?;
    if consoles.is_empty() {
        return Err("no OpenConsole.exe in the job while the shell runs".into());
    }
    let mut watched: HashSet<u32> = consoles.iter().copied().collect();
    watched.insert(shell);
    run.quit()?;
    let t0 = Instant::now();
    loop {
        let left = run.job_pids()?;
        if left.is_empty() {
            break;
        }
        if t0.elapsed() > Duration::from_secs(10) {
            let named: Vec<_> = left.iter().map(|p| (*p, image_name(*p))).collect();
            return Err(format!("left in the job after the quit: {named:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let t0 = Instant::now();
    let mut alive: Vec<u32> = watched.iter().copied().filter(|p| pid_alive(*p)).collect();
    while !alive.is_empty() && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
        alive.retain(|p| pid_alive(*p));
    }
    if !alive.is_empty() {
        return Err(format!("still alive after the quit: {alive:?}"));
    }
    println!("  shell {shell} and OpenConsole {consoles:?} ended with the app");
    Ok(())
}

/// A copy of `PING.EXE` marked as a window app (subsystem 2): it shows nothing, and the shell does not wait for it.
fn gui_probe(dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let src = std::path::Path::new(&std::env::var("SystemRoot").map_err(|e| e.to_string())?)
        .join("System32")
        .join("PING.EXE");
    let mut bytes = std::fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    let pe = u32::from_le_bytes(
        bytes
            .get(0x3C..0x40)
            .and_then(|b| b.try_into().ok())
            .ok_or("ping has no PE header")?,
    ) as usize;
    let at = pe + 24 + 68;
    if bytes.get(at..at + 2) != Some(&[3, 0]) {
        return Err("ping is not a console image".into());
    }
    bytes[at] = 2;
    let probe = dir.join("fb-gui-probe.exe");
    std::fs::write(&probe, bytes).map_err(|e| format!("{}: {e}", probe.display()))?;
    Ok(probe)
}

// Ends a process the scenario started, by its PID (never by name): fb-win's one copy (audit 2026-12-07, finding 31).
use fb_win::test_proc::end_pid;

/// `term-job` (audit 2026-12-06, 2): the app's own job holds the engine, but neither the terminal's shell and console
/// host nor a window app started from the shell. That app outlives the app's quit (here it stays in the runner's own
/// job, which allows no breakaway, and is ended by its PID), and the quit did not wait for it.
pub fn job(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let s = open(&mut run)?;
    let shell = shell_pid(&s);
    let probe = gui_probe(run.profile())?;
    run_line(
        &mut run,
        &format!(
            "& '{}' -n 120 127.0.0.1; echo fb-gui-started",
            probe.display()
        ),
        "fb-gui-started",
    )?;
    let t0 = Instant::now();
    let gui = loop {
        if let Some(p) = job_named(&run, "fb-gui-probe.exe")?.first() {
            break *p;
        }
        if t0.elapsed() > WAIT {
            return Err("the window app started from the shell never ran".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let s = run.state().ok_or("no state")?;
    let app_job: Vec<u64> = s["ui"]["app_job"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    let consoles = job_named(&run, "openconsole.exe")?;
    let result = (|| {
        // Review of PR 19, 7: the console host must be seen, or the check below proves nothing of it; and the engine
        // is a `msedgewebview2.exe` in the app's job, not just any second process.
        if consoles.is_empty() {
            return Err("no OpenConsole.exe in the runner's job while the shell runs".into());
        }
        let engine_in_job = app_job.iter().any(|p| {
            image_name(u32::try_from(*p).unwrap_or(0))
                .is_some_and(|n| n.eq_ignore_ascii_case("msedgewebview2.exe"))
        });
        if !engine_in_job {
            let named: Vec<_> = app_job
                .iter()
                .map(|p| (*p, image_name(u32::try_from(*p).unwrap_or(0))))
                .collect();
            return Err(format!(
                "the app's job holds {named:?}: the engine is not in it"
            ));
        }
        let outside = [shell, u64::from(gui)]
            .into_iter()
            .chain(consoles.iter().map(|c| u64::from(*c)));
        for p in outside {
            if app_job.contains(&p) {
                return Err(format!(
                    "{p} ({:?}) is in the app's job {app_job:?}",
                    image_name(u32::try_from(p).unwrap_or(0))
                ));
            }
        }
        run.quit()?;
        let log = std::fs::read_to_string(fb_win::paths::log_dir(run.profile()).join("fb.log"))
            .unwrap_or_default();
        if log.contains("engine processes still ran after") {
            return Err("the quit waited for processes left in the app's job".into());
        }
        // Review of PR 19, 1: the real browser process joined the engine's own job, which lets nothing it starts out.
        if !log.contains(fb_win::job::ENGINE_JOINED)
            || log.contains("could not join the engine's job")
        {
            return Err("the engine's browser process is not in the engine's job".into());
        }
        if !pid_alive(gui) {
            return Err("the window app started from the shell ended with the app".into());
        }
        Ok(())
    })();
    end_pid(gui);
    result?;
    println!(
        "  the app's job held {} processes; shell {shell}, console hosts {consoles:?} and window app {gui} were outside it and the app outlived the quit",
        app_job.len()
    );
    Ok(())
}

/// `term-settings`: the side is remembered across a restart.
pub fn settings(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    run.cmd(json!({"do": "term-dock", "place": "left"}))?;
    run.wait_for("the panel docked left", WAIT, |s| {
        term(s)["place"] == "left"
    })?;
    run.quit()?;
    let file = run.profile().join(fb_win::names::SETTINGS_FILE);
    let len = std::fs::metadata(&file)
        .map_err(|e| format!("no {}: {e}", file.display()))?
        .len();
    if len > 64 * 1024 {
        return Err(format!("settings.json is {len} bytes"));
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("settings.json: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("settings.json: {e}"))?;
    if v["terminal"]["place"] != "left" {
        return Err(format!("settings.json says {}", v["terminal"]));
    }
    let profile = run.take_profile()?;
    let mut again = Run::start_on(ctx, &format!("{}/boot", ctx.base), &[], profile)?;
    again.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    let s = again.wait_for("a state", WAIT, |_| true)?;
    if term(&s)["made"] != false {
        return Err("the restart made the panel before Ctrl+`".into());
    }
    let s = open(&mut again)?;
    if term(&s)["place"] != "left" || term(&s)["docked"] != true {
        return Err(format!("after the restart the panel is {}", term(&s)));
    }
    again.quit()
}

/// The screen row (index into the view) whose trimmed text is `text`, the last one.
fn view_row(s: &Value, text: &str) -> Option<usize> {
    let rows = panel(s)["rows"].as_u64()? as usize;
    let screen = screen(s);
    let from = rows.checked_sub(screen.len())?;
    screen
        .iter()
        .rposition(|r| r.trim() == text)
        .map(|i| from + i)
}

/// The rows of the screen that read exactly `text`.
fn count_rows(s: &Value, text: &str) -> usize {
    screen(s).iter().filter(|r| r.trim() == text).count()
}

/// The middle of the cell (row, col), in the body's device pixels.
fn cell_point(s: &Value, row: usize, col: usize) -> Result<(i64, i64), String> {
    let c = &panel(s)["cell"];
    let n = |i: usize| c[i].as_i64().ok_or_else(|| format!("no cell size: {c}"));
    let (w, h, pad) = (n(0)?, n(1)?, n(2)?);
    Ok((pad + col as i64 * w + w / 2, pad + row as i64 * h + h / 2))
}

fn pointer(run: &mut Run, kind: i32, at: (i64, i64), ctrl: bool) -> Result<(), String> {
    run.cmd(json!({"do": "term-pointer", "kind": kind, "x": at.0, "y": at.1, "ctrl": ctrl}))
        .map(|_| ())
}

fn ctrl_key(run: &mut Run, key: &str, shift: bool) -> Result<(), String> {
    run.cmd(json!({"do": "term-key", "key": key, "ctrl": true, "shift": shift}))
        .map(|_| ())
}

/// `term-features`: the button, selection and copy, paste, find, links and terminal tabs, in the running app.
pub fn features(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    // The bar's button opens it (the same callback a click calls).
    run.cmd(json!({"do": "term-button"}))?;
    let s = run.wait_for("the terminal's first prompt", SHELL_WAIT, shell_ready)?;
    if term(&s)["open"] != true {
        return Err(format!("the button did not open the panel: {}", term(&s)));
    }
    let shell = shell_pid(&s);

    // Selection and copy: a drag over the row that reads fb-sel, then Ctrl+C.
    let s = run_line(&mut run, "echo fb-sel", "fb-sel")?;
    let row = view_row(&s, "fb-sel").ok_or("no fb-sel row in the view")?;
    pointer(&mut run, 0, cell_point(&s, row, 0)?, false)?;
    pointer(&mut run, 1, cell_point(&s, row, 5)?, false)?;
    pointer(&mut run, 2, cell_point(&s, row, 5)?, false)?;
    ctrl_key(&mut run, "c", false)?;
    run.wait_for("the selection copied", WAIT, |s| {
        panel(s)["clip"] == "fb-sel"
    })?;

    // Paste: `echo ` then Ctrl+V then Enter prints the copied text again.
    run.cmd(json!({"do": "type-here", "text": "echo "}))?;
    ctrl_key(&mut run, "v", false)?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the pasted line's output", WAIT, |s| {
        count_rows(s, "fb-sel") >= 2
    })
    .map_err(|e| {
        format!(
            "{e}\n  screen: {:#?}",
            run.state().map(|s| screen(&s)).unwrap_or_default()
        )
    })?;

    // Find: four rows hold fb-sel now (two command lines and their two outputs).
    run.cmd(json!({"do": "term-find", "text": "fb-sel"}))?;
    let s = run
        .wait_for("the find count", WAIT, |s| {
            panel(s)["find_open"] == true
                && panel(s)["find_readout"]
                    .as_str()
                    .is_some_and(|r| r.ends_with(" of 4"))
        })
        .map_err(|e| {
            format!(
                "{e}\n  readout: {}",
                run.state()
                    .map(|s| panel(&s)["find_readout"].clone())
                    .unwrap_or_default()
            )
        })?;
    println!("  find fb-sel: {}", panel(&s)["find_readout"]);
    // New output counts again while the row stays open: one more line and its output make six.
    run_line(&mut run, "echo fb-sel", "fb-sel")?;
    run.wait_for("the find count after new output", WAIT, |s| {
        panel(s)["find_readout"]
            .as_str()
            .is_some_and(|r| r.ends_with(" of 6"))
    })
    .map_err(|e| {
        format!(
            "{e}\n  readout: {}",
            run.state()
                .map(|s| panel(&s)["find_readout"].clone())
                .unwrap_or_default()
        )
    })?;

    // Scrollback: 200 lines, then Shift+PageUp and Shift+PageDown, and the wheel up and down.
    run_line(
        &mut run,
        "cmd /c \"for /L %i in (1,1,200) do @echo fb-line-%i\"",
        "fb-line-200",
    )?;
    run.wait_for("the scrollback filled", WAIT, |s| {
        panel(s)["history"].as_u64().unwrap_or(0) >= 100
    })?;
    run.cmd(json!({"do": "term-key", "key": "\u{F72C}", "shift": true}))?;
    run.wait_for("Shift+PageUp scrolled up", WAIT, |s| {
        panel(s)["scrolled"].as_u64().unwrap_or(0) > 0
    })?;
    run.cmd(json!({"do": "term-key", "key": "\u{F72D}", "shift": true}))?;
    run.wait_for("Shift+PageDown back at the bottom", WAIT, |s| {
        panel(s)["scrolled"] == 0
    })?;
    run.cmd(json!({"do": "term-wheel", "dy": 120}))?;
    run.wait_for("the wheel scrolled up", WAIT, |s| {
        panel(s)["scrolled"].as_u64().unwrap_or(0) > 0
    })?;
    run.cmd(json!({"do": "term-wheel", "dy": -1200}))?;
    run.wait_for("the wheel back at the bottom", WAIT, |s| {
        panel(s)["scrolled"] == 0
    })?;

    // A link: Ctrl+click on a printed web address opens it as a browser tab.
    let url = format!("{}/boot?from=term", ctx.base);
    let s = run_line(&mut run, &format!("echo {url}"), &url)?;
    let tabs_before = s["tabs"].as_array().map_or(0, Vec::len);
    let row = view_row(&s, &url).ok_or("no link row in the view")?;
    let at = cell_point(&s, row, 8)?;
    pointer(&mut run, 0, at, true)?;
    pointer(&mut run, 2, at, true)?;
    run.wait_for("the link opened as a browser tab", WAIT, |s| {
        s["tabs"].as_array().map_or(0, Vec::len) == tabs_before + 1
            && s["tabs"]
                .as_array()
                .is_some_and(|t| t.iter().any(|t| t["url"] == url.as_str()))
    })?;

    // Terminal tabs: a second one with its own shell, then closed; the first shell is still there.
    run.cmd(json!({"do": "term-new-tab"}))?;
    let s = run.wait_for("a second terminal tab", SHELL_WAIT, |s| {
        panel(s)["tabs"].as_array().map_or(0, Vec::len) == 2
            && panel(s)["active"] == 1
            && shell_ready(s)
    })?;
    let second = shell_pid(&s);
    if second == shell {
        return Err("the second tab has the first tab's shell".into());
    }
    // Audit 2026-12-07, finding 11: find stays open across tabs and counts in the tab in front.
    run_line(&mut run, "echo fb-sel", "fb-sel")?;
    find_reads(&mut run, "the second tab's find count", " of 2", true)?;
    run.cmd(json!({"do": "term-pick-tab", "index": 0}))?;
    find_reads(&mut run, "the first tab's find count again", " of 6", false)?;
    run.cmd(json!({"do": "term-pick-tab", "index": 1}))?;
    find_reads(&mut run, "the second tab's find count again", " of 2", true)?;
    run.cmd(json!({"do": "term-close-tab", "index": 1}))?;
    let s = run.wait_for("the second tab closed", WAIT, |s| {
        panel(s)["tabs"].as_array().map_or(0, Vec::len) == 1
    })?;
    if shell_pid(&s) != shell {
        return Err(format!(
            "the first shell changed: {shell} -> {}",
            shell_pid(&s)
        ));
    }
    let t0 = Instant::now();
    while pid_alive(u32::try_from(second).unwrap_or(0)) {
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!("the closed tab's shell {second} still runs"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    find_reads(
        &mut run,
        "the first tab's find count after the close",
        " of 6",
        false,
    )?;

    // Audit 2026-12-07, finding 1: `exit` typed in a tab closes that tab; the other shell stays.
    run.cmd(json!({"do": "term-new-tab"}))?;
    let s = run.wait_for("a third terminal tab", SHELL_WAIT, |s| {
        panel(s)["tabs"].as_array().map_or(0, Vec::len) == 2
            && panel(s)["active"] == 1
            && shell_ready(s)
    })?;
    let third = shell_pid(&s);
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "type-here", "text": "exit"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run
        .wait_for("the exited tab closed on its own", WAIT, |s| {
            panel(s)["tabs"].as_array().map_or(0, Vec::len) == 1
        })
        .map_err(|e| {
            format!(
                "{e}\n  tabs: {}",
                run.state()
                    .map(|s| panel(&s)["tabs"].clone())
                    .unwrap_or_default()
            )
        })?;
    if shell_pid(&s) != shell {
        return Err(format!(
            "after the exit the shell in front is {}, not {shell}",
            shell_pid(&s)
        ));
    }
    let t0 = Instant::now();
    while pid_alive(u32::try_from(third).unwrap_or(0)) {
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!("the exited tab's shell {third} still runs"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run.quit()
}

/// Waits until the terminal's find readout counts `tail` (" of 6"): "3 of 6". With `bare_ok`, "6" alone passes too:
/// a tab brought to the front while find is open is counted, and has no current match until Enter.
fn find_reads(run: &mut Run, what: &str, tail: &str, bare_ok: bool) -> Result<Value, String> {
    let total = tail.trim_start_matches(" of ").to_string();
    run.wait_for(what, WAIT, |s| {
        panel(s)["find_open"] == true
            && panel(s)["find_readout"]
                .as_str()
                .is_some_and(|r| r.ends_with(tail) || (bare_ok && r == total))
    })
    .map_err(|e| {
        format!(
            "{e}\n  readout: {}",
            run.state()
                .map(|s| panel(&s)["find_readout"].clone())
                .unwrap_or_default()
        )
    })
}

// ---- PR 18: xterm mouse reporting and the panel's close button ----

/// The mouse reports written to the shell so far (ESC as `\e`).
fn mouse_log(s: &Value) -> Vec<String> {
    panel(s)["mouse"]["log"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| r.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// A pointer event with its button and modifiers (`button` 0 left, 1 middle, 2 right, -1 none).
fn press(run: &mut Run, kind: i32, button: i32, at: (i64, i64), shift: bool) -> Result<(), String> {
    run.cmd(json!({
        "do": "term-pointer", "kind": kind, "button": button, "x": at.0, "y": at.1, "shift": shift
    }))
    .map(|_| ())
}

/// Pointer events on the body through the window, as the person's pointer (the body's Slint wiring runs).
fn body(run: &mut Run, events: Value) -> Result<(), String> {
    run.cmd(json!({"do": "term-body", "events": events}))
        .map(|_| ())
}

/// Waits until the log holds `want` after its first `from` entries; gives the state.
fn wait_report(run: &mut Run, from: usize, want: &[&str]) -> Result<Value, String> {
    let want: Vec<String> = want.iter().map(|w| (*w).to_string()).collect();
    run.wait_for(&format!("the reports {want:?}"), WAIT, |s| {
        let log = mouse_log(s);
        log.len() >= from + want.len() && log[from..from + want.len()] == want[..]
    })
    .map_err(|e| {
        let log = run.state().map(|s| mouse_log(&s)).unwrap_or_default();
        format!("{e}\n  log: {log:?}")
    })
}

/// Escape clears what the reports may have left on the prompt line, then a line runs.
fn clean_line(run: &mut Run, line: &str, want: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run_line(run, line, want)
}

/// `term-mouse` (PR 18): a program that asks for the mouse (DECSET 1000/1002/1003 with 1006) gets SGR reports
/// of clicks, drags, hover moves and the wheel at the right cells; Shift gives the selection back; once the program
/// lets the mouse go, a drag selects and the wheel scrolls again.
pub fn mouse(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    let s = clean_line(
        &mut run,
        "[Console]::Write(\"$([char]27)[?1000h$([char]27)[?1006h\"); echo fb-mouse-on",
        "fb-mouse-on",
    )?;
    let s = if panel(&s)["mouse"]["tracking"] == "click" && panel(&s)["mouse"]["sgr"] == true {
        s
    } else {
        run.wait_for("mouse mode 1000 with SGR", WAIT, |s| {
            panel(s)["mouse"]["tracking"] == "click" && panel(s)["mouse"]["sgr"] == true
        })?
    };
    let row = view_row(&s, "fb-mouse-on").ok_or("no fb-mouse-on row")?;
    // A left click at (row, 4): a press and a release at that cell, 1-based in SGR.
    let at = cell_point(&s, row, 4)?;
    let from = mouse_log(&s).len();
    press(&mut run, 0, 0, at, false)?;
    press(&mut run, 2, 0, at, false)?;
    let r = row + 1;
    let s = wait_report(
        &mut run,
        from,
        &[&format!("\\e[<0;5;{r}M"), &format!("\\e[<0;5;{r}m")],
    )?;
    println!("  click at row {row}, col 4: {:?}", &mouse_log(&s)[from..]);
    // The right button, and the wheel up and down at another cell.
    let at2 = cell_point(&s, row, 9)?;
    let from = mouse_log(&s).len();
    press(&mut run, 0, 2, at2, false)?;
    press(&mut run, 2, 2, at2, false)?;
    run.cmd(json!({"do": "term-wheel", "dy": 60, "x": at2.0, "y": at2.1}))?;
    run.cmd(json!({"do": "term-wheel", "dy": -60, "x": at2.0, "y": at2.1}))?;
    let s = wait_report(
        &mut run,
        from,
        &[
            &format!("\\e[<2;10;{r}M"),
            &format!("\\e[<2;10;{r}m"),
            &format!("\\e[<64;10;{r}M"),
            &format!("\\e[<65;10;{r}M"),
        ],
    )?;
    if panel(&s)["scrolled"] != 0 {
        return Err("the wheel scrolled the view while the program owns the mouse".into());
    }
    // The same through the window, as the person's pointer: the body's TouchArea maps the kind, the button and the
    // wheel (term.slint), a left click, a right click and a wheel turn.
    let from = mouse_log(&s).len();
    let (a, b) = (at, at2);
    body(
        &mut run,
        json!([
            {"ev": "move", "x": a.0, "y": a.1},
            {"ev": "press", "x": a.0, "y": a.1, "button": 0},
            {"ev": "release", "x": a.0, "y": a.1, "button": 0},
            {"ev": "move", "x": b.0, "y": b.1},
            {"ev": "press", "x": b.0, "y": b.1, "button": 2},
            {"ev": "release", "x": b.0, "y": b.1, "button": 2},
            {"ev": "wheel", "x": b.0, "y": b.1, "dy": 60},
            {"ev": "exit"}
        ]),
    )?;
    let s = wait_report(
        &mut run,
        from,
        &[
            &format!("\\e[<0;5;{r}M"),
            &format!("\\e[<0;5;{r}m"),
            &format!("\\e[<2;10;{r}M"),
            &format!("\\e[<2;10;{r}m"),
            &format!("\\e[<64;10;{r}M"),
        ],
    )?;
    println!("  through the window: {:?}", &mouse_log(&s)[from..]);
    // Shift: a drag selects and nothing is reported; Ctrl+Shift+C copies the selection.
    let from = mouse_log(&s).len();
    press(&mut run, 0, 0, cell_point(&s, row, 0)?, true)?;
    press(&mut run, 1, 0, cell_point(&s, row, 5)?, true)?;
    press(&mut run, 2, 0, cell_point(&s, row, 5)?, true)?;
    run.cmd(json!({"do": "term-key", "key": "C", "ctrl": true, "shift": true}))?;
    let s = run.wait_for("the Shift selection copied", WAIT, |s| {
        panel(s)["clip"] == "fb-mou"
    })?;
    if mouse_log(&s).len() != from {
        return Err(format!(
            "a Shift drag was reported: {:?}",
            &mouse_log(&s)[from..]
        ));
    }
    // 1002: a drag reports each new cell with the button held (32 + 0).
    let s = clean_line(
        &mut run,
        "[Console]::Write(\"$([char]27)[?1002h\"); echo fb-drag-on",
        "fb-drag-on",
    )?;
    let s = if panel(&s)["mouse"]["tracking"] == "drag" {
        s
    } else {
        run.wait_for("mouse mode 1002", WAIT, |s| {
            panel(s)["mouse"]["tracking"] == "drag"
        })?
    };
    let row = view_row(&s, "fb-drag-on").ok_or("no fb-drag-on row")?;
    let r = row + 1;
    let from = mouse_log(&s).len();
    press(&mut run, 0, 0, cell_point(&s, row, 1)?, false)?;
    press(&mut run, 1, -1, cell_point(&s, row, 2)?, false)?;
    press(&mut run, 1, -1, cell_point(&s, row, 2)?, false)?;
    press(&mut run, 1, -1, cell_point(&s, row, 3)?, false)?;
    press(&mut run, 2, 0, cell_point(&s, row, 3)?, false)?;
    let s = wait_report(
        &mut run,
        from,
        &[
            &format!("\\e[<0;2;{r}M"),
            &format!("\\e[<32;3;{r}M"),
            &format!("\\e[<32;4;{r}M"),
            &format!("\\e[<0;4;{r}m"),
        ],
    )?;
    // A drag that loses the window (Slint's cancel): the program gets the release at the last cell, and moves after
    // it are no drag (PR 18 review).
    let (c1, c2, c4) = (
        cell_point(&s, row, 1)?,
        cell_point(&s, row, 2)?,
        cell_point(&s, row, 4)?,
    );
    let from = mouse_log(&s).len();
    body(
        &mut run,
        json!([
            {"ev": "move", "x": c1.0, "y": c1.1},
            {"ev": "press", "x": c1.0, "y": c1.1, "button": 0},
            {"ev": "move", "x": c2.0, "y": c2.1},
            {"ev": "exit"}
        ]),
    )?;
    // The release comes with the exit itself, before the pointer is back.
    let s = wait_report(
        &mut run,
        from,
        &[
            &format!("\\e[<0;2;{r}M"),
            &format!("\\e[<32;3;{r}M"),
            &format!("\\e[<0;3;{r}m"),
        ],
    )?;
    body(
        &mut run,
        json!([{"ev": "move", "x": c4.0, "y": c4.1}, {"ev": "exit"}]),
    )?;
    std::thread::sleep(Duration::from_millis(300));
    let s = run.state().unwrap_or(s);
    if mouse_log(&s).len() != from + 3 || panel(&s)["mouse"]["reporting"] == true {
        return Err(format!(
            "after the cancel: {:?}, reporting {}",
            &mouse_log(&s)[from..],
            panel(&s)["mouse"]["reporting"]
        ));
    }
    // The grab lost the other way: a right release during a left drag ends Slint's grab, the left release comes
    // outside the body (over the header), and the pointer comes back: the left press ends there.
    let from = mouse_log(&s).len();
    let above = (c1.0, -6);
    body(
        &mut run,
        json!([
            {"ev": "move", "x": c1.0, "y": c1.1},
            {"ev": "press", "x": c1.0, "y": c1.1, "button": 0},
            {"ev": "press", "x": c1.0, "y": c1.1, "button": 2},
            {"ev": "release", "x": c1.0, "y": c1.1, "button": 2},
            {"ev": "move", "x": above.0, "y": above.1},
            {"ev": "release", "x": above.0, "y": above.1, "button": 0},
            {"ev": "move", "x": c4.0, "y": c4.1},
            {"ev": "exit"}
        ]),
    )?;
    let s = wait_report(
        &mut run,
        from,
        &[
            &format!("\\e[<0;2;{r}M"),
            &format!("\\e[<2;2;{r}M"),
            &format!("\\e[<2;2;{r}m"),
            &format!("\\e[<0;2;{r}m"),
        ],
    )?;
    std::thread::sleep(Duration::from_millis(300));
    let s = run.state().unwrap_or(s);
    if mouse_log(&s).len() != from + 4 || panel(&s)["mouse"]["reporting"] == true {
        return Err(format!(
            "after the lost grab: {:?}, reporting {}",
            &mouse_log(&s)[from..],
            panel(&s)["mouse"]["reporting"]
        ));
    }
    // 1003: a move with no button is reported (3 + 32).
    clean_line(
        &mut run,
        "[Console]::Write(\"$([char]27)[?1003h\"); echo fb-any-on",
        "fb-any-on",
    )?;
    let s = run.wait_for("mouse mode 1003", WAIT, |s| {
        panel(s)["mouse"]["tracking"] == "any"
    })?;
    let row = view_row(&s, "fb-any-on").ok_or("no fb-any-on row")?;
    let from = mouse_log(&s).len();
    press(&mut run, 1, -1, cell_point(&s, row, 6)?, false)?;
    let s = wait_report(&mut run, from, &[&format!("\\e[<35;7;{}M", row + 1)])?;
    // A hover move through the window too.
    let h = cell_point(&s, row, 9)?;
    let from = mouse_log(&s).len();
    body(
        &mut run,
        json!([{"ev": "move", "x": h.0, "y": h.1}, {"ev": "exit"}]),
    )?;
    wait_report(&mut run, from, &[&format!("\\e[<35;10;{}M", row + 1)])?;
    // The program lets the mouse go: a drag selects again, the wheel scrolls the view, nothing is reported.
    let s = clean_line(
        &mut run,
        "[Console]::Write(\"$([char]27)[?1003l$([char]27)[?1002l$([char]27)[?1000l$([char]27)[?1006l\"); echo fb-mouse-off",
        "fb-mouse-off",
    )?;
    let s = if panel(&s)["mouse"]["tracking"] == "none" {
        s
    } else {
        run.wait_for("no mouse mode", WAIT, |s| {
            panel(s)["mouse"]["tracking"] == "none"
        })?
    };
    let from = mouse_log(&s).len();
    let row = view_row(&s, "fb-mouse-off").ok_or("no fb-mouse-off row")?;
    press(&mut run, 0, 0, cell_point(&s, row, 0)?, false)?;
    press(&mut run, 1, 0, cell_point(&s, row, 8)?, false)?;
    press(&mut run, 2, 0, cell_point(&s, row, 8)?, false)?;
    run.cmd(json!({"do": "term-key", "key": "C", "ctrl": true, "shift": true}))?;
    let s = run.wait_for("a plain drag copied", WAIT, |s| {
        panel(s)["clip"] == "fb-mouse-"
    })?;
    if mouse_log(&s).len() != from {
        return Err(format!(
            "a drag was reported after the mode was off: {:?}",
            &mouse_log(&s)[from..]
        ));
    }
    println!(
        "  modes 1000, 1002, 1003 with 1006 reported; Shift and mode off select: {:?}",
        panel(&s)["clip"]
    );
    run.quit()
}

/// The close button's box [x, y, w, h] and the header's right end, in logical pixels of the window it is in.
fn close_box(s: &Value) -> Result<(f64, f64, f64, f64, f64), String> {
    let c = &term(s)["close"];
    let n = |v: &Value| v.as_f64().ok_or_else(|| format!("no close box: {c}"));
    Ok((
        n(&c["box"][0])?,
        n(&c["box"][1])?,
        n(&c["box"][2])?,
        n(&c["box"][3])?,
        n(&c["header_right"])?,
    ))
}

/// The tabs' shells: their PIDs in order.
fn shell_pids(s: &Value) -> Vec<u64> {
    panel(s)["tabs"]
        .as_array()
        .map(|t| t.iter().map(|t| t["pid"].as_u64().unwrap_or(0)).collect())
        .unwrap_or_default()
}

/// The close button sits at the header's right end, shows its tooltip, and a real click on it hides the panel
/// with every tab and shell kept.
fn close_round(run: &mut Run, where_: &str, pids: &[u64], keep_row: &str) -> Result<(), String> {
    let s = run.state().ok_or("no state")?;
    let (x, _, w, h, right) = close_box(&s)?;
    if w < 20.0 || h < 20.0 || (x + w) > right + 0.5 || (x + w) < right - 8.0 {
        return Err(format!(
            "{where_}: the close button is not at the header's right end: x {x} w {w} h {h}, header ends at {right}"
        ));
    }
    run.cmd(json!({"do": "term-close-hover"}))?;
    run.wait_for(
        &format!("{where_}: the close button's tooltip"),
        WAIT,
        |s| term(s)["close"]["tip"] == "Close panel",
    )?;
    // Docked, the pointer leaves the button first (the main window goes on getting the person's moves). Detached,
    // it stays on the button through the click, as a person's does: the window hides under it.
    let detached = where_ == "detached";
    if !detached {
        run.cmd(json!({"do": "term-close-hover", "off": true}))?;
    }
    run.cmd(json!({"do": "term-close-click", "stay": detached}))?;
    let s = run.wait_for(&format!("{where_}: the panel hidden"), WAIT, |s| {
        term(s)["open"] == false
    })?;
    if term(&s)["made"] != true || shell_pids(&s) != pids {
        return Err(format!(
            "{where_}: the close button changed the tabs: {:?} -> {:?}",
            pids,
            shell_pids(&s)
        ));
    }
    for p in pids {
        if !pid_alive(u32::try_from(*p).unwrap_or(0)) {
            return Err(format!("{where_}: the shell {p} ended"));
        }
    }
    // Reopened, it is as it was: the same tabs, shells and screen.
    run.cmd(json!({"do": "term-button"}))?;
    let s = run.wait_for(&format!("{where_}: the panel open again"), WAIT, |s| {
        term(s)["open"] == true && has_row(s, keep_row)
    })?;
    if shell_pids(&s) != pids {
        return Err(format!(
            "{where_}: reopened with other shells: {:?} -> {:?}",
            pids,
            shell_pids(&s)
        ));
    }
    // The close button's tooltip went with the panel: it is not on at the reopen.
    std::thread::sleep(Duration::from_millis(300));
    let s = run.state().ok_or("no state")?;
    if term(&s)["close"]["tip"] != "" {
        return Err(format!(
            "{where_}: the close button's tooltip shows at the reopen: {}",
            term(&s)["close"]
        ));
    }
    Ok(())
}

/// `term-close` (PR 18): the header's close (X) button only hides the panel, docked and detached; its tooltip says
/// so; the terminal tabs and their shells stay and come back as they were.
pub fn close(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    run.cmd(json!({"do": "term-new-tab"}))?;
    run.wait_for("a second terminal tab", SHELL_WAIT, |s| {
        panel(s)["tabs"].as_array().map_or(0, Vec::len) == 2 && shell_ready(s)
    })?;
    let s = run_line(&mut run, "echo fb-keep", "fb-keep")?;
    let pids = shell_pids(&s);
    if pids.len() != 2 || pids.contains(&0) {
        return Err(format!("the shells: {pids:?}"));
    }
    for side in ["right", "bottom", "left"] {
        run.cmd(json!({"do": "term-dock", "place": side}))?;
        run.wait_for(&format!("docked {side}"), WAIT, |s| {
            term(s)["place"] == side && term(s)["docked"] == true
        })?;
        close_round(&mut run, side, &pids, "fb-keep")?;
    }
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the detached window", WAIT, |s| {
        let w = &term(s)["window"];
        w["styled"] == true && w["hwnd"].as_i64().unwrap_or(0) != 0
    })?;
    close_round(&mut run, "detached", &pids, "fb-keep")?;
    let s = run.state().ok_or("no state")?;
    if term(&s)["place"] != "detached" || term(&s)["window"].is_null() {
        return Err(format!("reopened, the panel is not detached: {}", term(&s)));
    }
    println!("  the X hid the panel docked right, bottom, left and detached; shells {pids:?} kept");
    run.quit()
}

/// Writes `text` to `dir\name`.
fn put(dir: &std::path::Path, name: &str, text: &str) -> Result<std::path::PathBuf, String> {
    let f = dir.join(name);
    std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(f)
}

/// Reads `dir\name` (empty when it is missing).
fn got(dir: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

/// The helper's MCP server's answers, by id.
fn mcp_answers(out: &str) -> std::collections::HashMap<i64, Value> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Some((v["id"].as_i64()?, v)))
        .collect()
}

/// Runs `all.cmd` in the panel's shell (so it has the shell's environment) and waits for it to end.
fn run_batch(run: &mut Run, cmd: &std::path::Path) -> Result<(), String> {
    let line = format!("& '{}'; echo ('fb-hel' + 'per-done')", cmd.display());
    clean_line(run, &line, "fb-helper-done").map(|_| ())
}

/// The batch that drives the helper from the shell: the hook (good, a wrong token, a wrong pid), the MCP server
/// with the lines of `mcp.in`, the `claude` shim against a fake `claude`, and the token for the leak check.
fn helper_batch(dir: &std::path::Path, exe: &str) -> String {
    let d = dir.display();
    format!(
        "@echo off\r\n\
setlocal\r\n\
echo %FB_HELPER_TOKEN%> \"{d}\\token.out\"\r\n\
for %%P in (claude) do set \"FB_SHIM_SH=%%~dp$PATH:P\"\r\n\
set \"FB_SHIM_SH=%FB_SHIM_SH%claude\"\r\n\
\"{exe}\" --helper-hook < nul > \"{d}\\hook.out\"\r\n\
\"{exe}\" --helper-mcp < \"{d}\\mcp.in\" > \"{d}\\mcp.out\"\r\n\
set \"FB_HELPER_CLAUDE={d}\\fake\\claude.cmd\"\r\n\
call claude hello world > \"{d}\\shim.out\"\r\n\
call claude mcp list > \"{d}\\plain.out\"\r\n\
if exist \"{sh}\" \"{sh}\" \"%FB_SHIM_SH%\" hello \"two words\" > \"{d}\\sh-shim.out\"\r\n\
if exist \"{sh}\" \"{sh}\" \"%FB_SHIM_SH%\" mcp list > \"{d}\\sh-plain.out\"\r\n\
set \"FB_HELPER_TOKEN=00{token_pad}\"\r\n\
\"{exe}\" --helper-hook < nul > \"{d}\\bad-token.out\"\r\n\
endlocal\r\n\
setlocal\r\n\
set \"FB_HELPER_PID=4\"\r\n\
\"{exe}\" --helper-hook < nul > \"{d}\\bad-pid.out\"\r\n\
endlocal\r\n",
        token_pad = "0".repeat(62),
        sh = GIT_SH,
    )
}

/// Git's `sh`, which runs the `claude` shim for Git Bash (the e2e runs it when it is there).
const GIT_SH: &str = r"C:\Program Files\Git\bin\sh.exe";

/// `term-helper` (PR 18): the browsing helper. Every shell gets the pipe, the pid and the token; the hook tells the
/// front tab's title and address; the MCP server reads the page's text, the tabs and a picture; a wrong token or
/// pid gets nothing; the `claude` shim adds the helper's flags and passes management commands through; the token
/// is in no file. Actions are on by default (PR 24: 12 tools, a `file:` address refused); with
/// `"allow_actions": false` in settings.json only the 4 read tools are listed and actions are refused.
pub fn helper(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    let s = run.wait_for("the helper running", WAIT, |s| {
        term(s)["helper"]["running"] == true
    })?;
    let pipe = term(&s)["helper"]["pipe"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if !pipe.starts_with(r"\\.\pipe\FlareBrowser.Helper.") {
        return Err(format!("the helper's pipe: {pipe}"));
    }
    if term(&s)["helper"]["actions"] != true {
        return Err("actions are off by default".to_string());
    }
    // The files Claude Code is pointed at.
    let hdir = run.profile().join("helper");
    let mcp: Value =
        serde_json::from_str(&got(&hdir, "mcp.json")).map_err(|e| format!("mcp.json: {e}"))?;
    let exe = mcp["mcpServers"]["flare-browser"]["command"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if !exe.to_lowercase().ends_with("flarebrowser.exe")
        || mcp["mcpServers"]["flare-browser"]["args"][0] != "--helper-mcp"
    {
        return Err(format!("mcp.json: {mcp}"));
    }
    let settings: Value = serde_json::from_str(&got(&hdir, "settings.json"))
        .map_err(|e| format!("settings.json: {e}"))?;
    if settings["hooks"]["UserPromptSubmit"][0]["hooks"][0]["args"][0] != "--helper-hook" {
        return Err(format!("settings.json: {settings}"));
    }
    let prompt = got(&hdir, "system-prompt.md");
    if !prompt.contains("browsing assistant") || !prompt.contains("Ask the person first") {
        return Err(format!("system-prompt.md: {prompt:?}"));
    }
    for shim in ["claude.exe", "claude"] {
        if !hdir.join("bin").join(shim).is_file() {
            return Err(format!("no shim {shim}"));
        }
    }
    // The panel's own shell finds the shim first.
    clean_line(
        &mut run,
        r"echo ('fb-shim-' + ((Get-Command claude).Source -like '*\helper\bin\claude.exe'))",
        "fb-shim-True",
    )?;
    // The driver.
    let dir = run.profile().join("e2e-helper");
    std::fs::create_dir_all(dir.join("fake")).map_err(|e| e.to_string())?;
    put(&dir.join("fake"), "claude.cmd", "@echo ARGS: %*\r\n")?;
    let lines = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fb-e2e", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "current_page", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "list_tabs", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "screenshot", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "navigate", "arguments": {"url": "file:///C:/Windows/win.ini"}}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "open_tab", "arguments": {"url": "file:///C:/Windows/win.ini"}}}),
        json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "open_tab", "arguments": {"url": "javascript:alert(1)"}}}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    put(&dir, "mcp.in", &text)?;
    let batch = put(&dir, "all.cmd", &helper_batch(&dir, &exe))?;
    run_batch(&mut run, &batch)?;

    // The hook: the front tab, fenced.
    let hook = got(&dir, "hook.out");
    let v: Value = serde_json::from_str(hook.trim())
        .map_err(|e| format!("the hook's output {hook:?}: {e}"))?;
    let note = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default();
    let want_addr = format!("Address: \"{}/boot\"", ctx.base);
    if v["hookSpecificOutput"]["hookEventName"] != "UserPromptSubmit"
        || !note.contains("Title: \"fb-e2e boot\"")
        || !note.contains(&want_addr)
        || !note.contains("BEGIN PAGE CONTENT")
    {
        return Err(format!("the hook's note: {note:?}"));
    }
    for bad in ["bad-token.out", "bad-pid.out"] {
        let out = got(&dir, bad);
        if !out.trim().is_empty() {
            return Err(format!("{bad} got an answer: {out:?}"));
        }
    }
    // The MCP server.
    let a = mcp_answers(&got(&dir, "mcp.out"));
    if a.get(&1).map(|v| &v["result"]["serverInfo"]["name"]) != Some(&json!("flare-browser")) {
        return Err(format!("initialize: {:?}", a.get(&1)));
    }
    let tools = a
        .get(&2)
        .and_then(|v| v["result"]["tools"].as_array().cloned())
        .unwrap_or_default();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    if names.len() != 14
        || names[..5]
            != [
                "current_page",
                "list_tabs",
                "screenshot",
                "snapshot",
                "show_card",
            ]
        || ![
            "navigate",
            "open_tab",
            "switch_tab",
            "close_tab",
            "click",
            "type",
            "press",
            "scroll",
            "wait",
        ]
        .iter()
        .all(|t| names.contains(t))
    {
        return Err(format!("tools/list: {names:?}"));
    }
    let text_of = |id: i64| {
        a.get(&id)
            .and_then(|v| v["result"]["content"][0]["text"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let page = text_of(3);
    // The address and title come from the browser's tab state (PR 18 review), and they are the boot page's.
    if !page.contains("Flare Browser e2e boot page.")
        || !page.contains(&want_addr)
        || !page.contains("Title: \"fb-e2e boot\"")
        || !page.starts_with("BEGIN PAGE CONTENT")
        || !page.ends_with("END PAGE CONTENT")
    {
        return Err(format!("current_page: {page:?}"));
    }
    let tabs = text_of(4);
    if !tabs.contains("(the person's front tab) \"fb-e2e boot\"") {
        return Err(format!("list_tabs: {tabs:?}"));
    }
    let shot = a
        .get(&5)
        .map(|v| v["result"]["content"][0].clone())
        .unwrap_or_default();
    if shot["type"] != "image"
        || !shot["data"]
            .as_str()
            .unwrap_or_default()
            .starts_with("iVBORw0KGgo")
    {
        return Err(format!(
            "screenshot: {}",
            shot.to_string().chars().take(200).collect::<String>()
        ));
    }
    let nav = a.get(&6).cloned().unwrap_or_default();
    if nav["result"]["isError"] != true || !text_of(6).contains("only http and https") {
        return Err(format!("navigate to a file: address: {nav}"));
    }
    for id in [7, 8] {
        let v = a.get(&id).cloned().unwrap_or_default();
        if v["result"]["isError"] != true || !text_of(id).contains("only http and https") {
            return Err(format!("open_tab to a file: or javascript: address: {v}"));
        }
    }
    // The shim.
    let shim = got(&dir, "shim.out");
    let want_cfg = hdir.join("mcp.json").display().to_string();
    if !shim.starts_with("ARGS: --mcp-config ")
        || !shim.contains(&want_cfg)
        || !shim.contains("--append-system-prompt-file")
        || !shim.trim_end().ends_with("hello world")
    {
        return Err(format!("the shim: {shim:?} (want {want_cfg})"));
    }
    let plain = got(&dir, "plain.out");
    if plain.trim() != "ARGS: mcp list" {
        return Err(format!("the shim passed `mcp list` as {plain:?}"));
    }
    // The sh shim (Git Bash), run with Git's sh against the same fake claude: cygpath, then exec of a .cmd.
    if std::path::Path::new(GIT_SH).is_file() {
        let sh = got(&dir, "sh-shim.out");
        // MSYS quotes an argument for cmd only when it holds a space.
        let cfg = hdir
            .join("mcp.json")
            .display()
            .to_string()
            .replace('\\', "/");
        let want = format!("--mcp-config {cfg}");
        let want_q = format!("--mcp-config \"{cfg}\"");
        if !sh.starts_with("ARGS: ")
            || !(sh.contains(&want) || sh.contains(&want_q))
            || !sh.contains("--append-system-prompt-file")
            || !sh.trim_end().ends_with("hello \"two words\"")
        {
            return Err(format!("the sh shim: {sh:?} (want {want})"));
        }
        let plain = got(&dir, "sh-plain.out");
        if plain.trim() != "ARGS: mcp list" {
            return Err(format!("the sh shim passed `mcp list` as {plain:?}"));
        }
        println!("  the sh shim runs under Git's sh");
    } else {
        println!("  no Git sh at {GIT_SH}: the sh shim not run");
    }
    // The token is in no file of the profile but the test's own.
    let token = got(&dir, "token.out").trim().to_string();
    if token.len() != 64 {
        return Err(format!("the shell's token: {token:?}"));
    }
    let mut leaks = Vec::new();
    for f in walk(run.profile()) {
        if f.starts_with(&dir) || std::fs::metadata(&f).map_or(true, |m| m.len() > 32 * 1024 * 1024)
        {
            continue;
        }
        if std::fs::read(&f).is_ok_and(|b| b.windows(token.len()).any(|w| w == token.as_bytes())) {
            leaks.push(f.display().to_string());
        }
    }
    if !leaks.is_empty() {
        return Err(format!("the token is written in {leaks:?}"));
    }
    println!("  hook, MCP (page text, tabs, picture), shim and refusals work; token in no file");
    if let Some(claude) = std::env::var_os("FB_E2E_LIVE_CLAUDE") {
        live_claude(&mut run, &dir, std::path::Path::new(&claude))?;
    }
    run.quit()?;

    // Actions turned off in settings.json.
    let mut run = Run::start_in(ctx, &format!("{}/boot", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            r#"{"helper": {"allow_actions": false}}"#,
        )
    })?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    open(&mut run)?;
    run.wait_for("the helper with actions off", WAIT, |s| {
        term(s)["helper"]["running"] == true && term(s)["helper"]["actions"] == false
    })?;
    if !got(&run.profile().join("helper"), "system-prompt.md").contains("turned off actions") {
        return Err("the system prompt with actions off".to_string());
    }
    let dir = run.profile().join("e2e-helper");
    std::fs::create_dir_all(dir.join("fake")).map_err(|e| e.to_string())?;
    put(&dir.join("fake"), "claude.cmd", "@echo ARGS: %*\r\n")?;
    let lines = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "navigate", "arguments": {"url": format!("{}/ext-page", ctx.base)}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "click", "arguments": {"x": 10, "y": 10}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "snapshot", "arguments": {}}}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    put(&dir, "mcp.in", &text)?;
    let batch = put(&dir, "all.cmd", &helper_batch(&dir, &exe_of(&run)?))?;
    run_batch(&mut run, &batch)?;
    let a = mcp_answers(&got(&dir, "mcp.out"));
    let names: Vec<String> = a
        .get(&2)
        .and_then(|v| v["result"]["tools"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    if names
        != [
            "current_page",
            "list_tabs",
            "screenshot",
            "snapshot",
            "show_card",
        ]
    {
        return Err(format!("tools/list with actions off: {names:?}"));
    }
    for id in [3, 4] {
        let v = a.get(&id).cloned().unwrap_or_default();
        let text = v["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        if v["result"]["isError"] != true || !text.contains("actions are off") {
            return Err(format!("an action with actions off ({id}): {v}"));
        }
    }
    let snap = a.get(&5).cloned().unwrap_or_default();
    let snap_text = snap["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    if snap["result"]["isError"] != false || !snap_text.contains("Title: \"fb-e2e boot\"") {
        return Err(format!("snapshot with actions off: {snap}"));
    }
    let s = run.state().ok_or("no state")?;
    if s["tabs"].as_array().map(Vec::len) != Some(1) || s["url"] != format!("{}/boot", ctx.base) {
        return Err(format!("a refused action moved the browser: {}", s["url"]));
    }
    println!(
        "  actions: on by default (14 tools; file: and javascript: refused); off in settings.json: 5 tools, actions refused"
    );
    run.quit()
}

/// Runs `all.cmd` in the panel's shell and waits up to `wait` for it to end (the action scenario's batch is long).
fn run_batch_for(run: &mut Run, cmd: &std::path::Path, wait: Duration) -> Result<(), String> {
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    // A mark of its own per batch: the screen still shows the last batch's.
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let line = format!("& '{}'; echo ('fb-act' + 's-{n}-done')", cmd.display());
    run.cmd(json!({"do": "type-here", "text": line}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let mark = format!("fb-acts-{n}-done");
    run.wait_for("the batch", wait, |s| has_row(s, &mark))
        .map(|_| ())
}

/// The batch that runs only the MCP server with the lines of `mcp.in`.
fn mcp_batch(dir: &std::path::Path, exe: &str) -> String {
    let d = dir.display();
    format!("@echo off\r\n\"{exe}\" --helper-mcp < \"{d}\\mcp.in\" > \"{d}\\mcp.out\"\r\n")
}

/// Writes the MCP lines (an initialize first; each call's id is its place in `calls`, from 2), runs them, and gives
/// the answers by id.
fn mcp_run(
    run: &mut Run,
    dir: &std::path::Path,
    calls: &[(&str, Value)],
) -> Result<std::collections::HashMap<i64, Value>, String> {
    let mut text = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})
    );
    for (i, (name, args)) in calls.iter().enumerate() {
        let id = i as i64 + 2;
        let line = if *name == "tools/list" {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"})
        } else {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
        };
        text.push_str(&format!("{line}\n"));
    }
    put(dir, "mcp.in", &text)?;
    let _ = std::fs::remove_file(dir.join("mcp.out"));
    let batch = put(dir, "mcp.cmd", &mcp_batch(dir, &exe_of(run)?))?;
    run_batch_for(run, &batch, Duration::from_secs(240))?;
    Ok(mcp_answers(&got(dir, "mcp.out")))
}

/// One tool answer: its first text, and whether it is an error.
fn answer(a: &std::collections::HashMap<i64, Value>, id: i64) -> (String, Option<bool>) {
    let v = a.get(&id).cloned().unwrap_or_default();
    (
        v["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        v["result"]["isError"].as_bool(),
    )
}

/// The calls' answers must not be errors (by id), else the first one that is, with its text.
fn all_ok(
    a: &std::collections::HashMap<i64, Value>,
    ids: &[i64],
    names: &[&str],
) -> Result<(), String> {
    for &id in ids {
        let (text, err) = answer(a, id);
        if err != Some(false) {
            let name = names.get(id as usize - 2).copied().unwrap_or("?");
            return Err(format!("call {id} ({name}) failed: {text:?}"));
        }
    }
    Ok(())
}

/// `term-acts` (PR 24): the helper's MCP server, as Claude Code would drive it over stdio, browses the local test
/// shop with real input: a snapshot, a click by text into the search box, typing and Enter, a click on a result,
/// the result page read; Back, a new tab, a switch of tabs. A click on a covered button is refused (what covers it
/// is fenced), a wait for text that never comes runs out (the page's lying `indexOf` does not fool it: the checks
/// run in a world of their own), a type by ref with clear and submit searches again. Then the settings page's
/// switch turns actions off: settings.json says so and an action is refused.
pub fn acts(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    open(&mut run)?;
    run.wait_for("the helper running", WAIT, |s| {
        term(s)["helper"]["running"] == true && term(s)["helper"]["actions"] == true
    })?;
    let dir = run.profile().join("e2e-acts");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let shop = format!("{}/shop", ctx.base);
    let calls: Vec<(&str, Value)> = vec![
        ("navigate", json!({"url": shop})),                           // 2
        ("wait", json!({"text": "Welcome to the test shop"})),        // 3
        ("snapshot", json!({})),                                      // 4
        ("click", json!({"text": "Search products"})),                // 5
        ("type", json!({"text": "charger"})),                         // 6
        ("press", json!({"key": "Enter"})),                           // 7
        ("wait", json!({"text": "Results for charger"})),             // 8
        ("click", json!({"text": "USB-C charger 65 W"})),             // 9
        ("wait", json!({"text": "In stock"})),                        // 10
        ("current_page", json!({})),                                  // 11
        ("navigate", json!({"action": "back"})),                      // 12
        ("wait", json!({"text": "Results for charger"})),             // 13
        ("open_tab", json!({"url": format!("{}/page-a", ctx.base)})), // 14
        ("wait", json!({"text": "Page A."})),                         // 15
        ("list_tabs", json!({})),                                     // 16
        ("switch_tab", json!({"number": 1})),                         // 17
        ("navigate", json!({"url": shop})),                           // 18
        ("wait", json!({"text": "Welcome to the test shop"})),        // 19
        ("click", json!({"text": "Hidden deal"})),                    // 20
        ("wait", json!({"text": "never-on-page", "timeout_ms": 1500})), // 21
        ("scroll", json!({"dy": 200})),                               // 22
        ("snapshot", json!({})),                                      // 23
    ];
    let names: Vec<&str> = calls.iter().map(|(n, _)| *n).collect();
    let a = mcp_run(&mut run, &dir, &calls)?;
    all_ok(
        &a,
        &[
            2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 22, 23,
        ],
        &names,
    )?;
    let (snap, _) = answer(&a, 4);
    if !snap.contains("Title: \"fb-e2e shop\"")
        || !snap.contains("searchbox \"Search products\"")
        || !snap.contains("button \"Hidden deal\"")
        || !snap.contains("BEGIN PAGE CONTENT")
        || !snap.trim_end().ends_with("END PAGE CONTENT")
    {
        return Err(format!("the shop's snapshot: {snap:?}"));
    }
    // The password field is listed, its value never (review of PR 24, 7).
    let pw = snap
        .lines()
        .find(|l| l.contains("\"Password\""))
        .ok_or_else(|| format!("no password field in the snapshot: {snap:?}"))?;
    if snap.contains(crate::server::SHOP_SECRET) || pw.contains("value=") {
        return Err(format!("the password's value left the page: {pw:?}"));
    }
    let (typed, _) = answer(&a, 6);
    if !typed.contains("typed 7 characters") {
        return Err(format!("type: {typed:?}"));
    }
    let (page, _) = answer(&a, 11);
    if !page.contains("Price: 499 kr") || !page.contains("/shop/item/1") {
        return Err(format!("the item page: {page:?}"));
    }
    let (tabs, _) = answer(&a, 16);
    if !tabs.contains("(your tab) \"fb-e2e page a\"")
        || !tabs.contains("fb-e2e shop results charger")
    {
        return Err(format!("list_tabs: {tabs:?}"));
    }
    let (covered, err) = answer(&a, 20);
    if err != Some(true)
        || !covered.contains("nothing was clicked")
        || !covered.contains("END PAGE CONTENT")
        || !covered.contains("\nOn top: \"div: Cookie notice\"")
    {
        return Err(format!("the covered click: {covered:?}"));
    }
    let (late, _) = answer(&a, 21);
    if !late.contains("did not come") {
        return Err(format!("the wait for text that never comes: {late:?}"));
    }
    // The search box's ref from the last snapshot, then a type by ref that clears the box and submits.
    let (snap2, _) = answer(&a, 23);
    // The covered button was not pressed: its click would have changed the title.
    if !snap2.contains("Title: \"fb-e2e shop\"\n") {
        return Err(format!("the covered button was pressed: {snap2:?}"));
    }
    let r = snap2
        .lines()
        .find(|l| l.contains("searchbox \"Search products\""))
        .and_then(|l| l.strip_prefix('['))
        .and_then(|l| l.split(']').next())
        .ok_or_else(|| format!("no search box in the snapshot: {snap2:?}"))?
        .to_string();
    let calls2: Vec<(&str, Value)> = vec![
        (
            "type",
            json!({"ref": r, "text": "cable", "clear": true, "submit": true}),
        ), // 2
        ("wait", json!({"text": "Results for cable"})), // 3
        ("tools/list", json!({})),                      // 4
    ];
    let names2: Vec<&str> = calls2.iter().map(|(n, _)| *n).collect();
    let b = mcp_run(&mut run, &dir, &calls2)?;
    all_ok(&b, &[2, 3], &names2)?;
    let (typed, _) = answer(&b, 2);
    if !typed.contains("(the old text replaced), then pressed Enter") {
        return Err(format!("type by ref: {typed:?}"));
    }
    let s = run.wait_for("two tabs, the shop's results in front", WAIT, |s| {
        s["tabs"].as_array().map(Vec::len) == Some(2)
            && s["url"]
                .as_str()
                .is_some_and(|u| u.contains("/shop/search?q=cable"))
    })?;
    if s["term"]["helper"]["acted"].as_u64().unwrap_or(0) < 10 {
        return Err(format!("acted: {}", s["term"]["helper"]));
    }
    println!(
        "  snapshot, click by text, type, Enter, a result clicked and read, Back, open_tab, switch_tab; covered click refused, wait ran out, type by ref"
    );

    // Review of PR 24: switch_tab goes to the tab it names; a load wait waits for the new page, not the one being
    // left (the slow page answers late); a page load ends the refs; a scroll moves the page; the terminal keeps the
    // keys through all of it.
    let base = &ctx.base;
    let calls4: Vec<(&str, Value)> = vec![
        ("switch_tab", json!({"number": 2})),                      // 2
        ("list_tabs", json!({})),                                  // 3
        ("navigate", json!({"url": format!("{base}/shop/slow")})), // 4
        ("wait", json!({"load": true})),                           // 5
        ("snapshot", json!({})),                                   // 6
        ("navigate", json!({"url": format!("{base}/shop/tall")})), // 7
        ("wait", json!({"load": true})),                           // 8
        ("click", json!({"ref": "e1"})),                           // 9
        ("snapshot", json!({})),                                   // 10
        ("scroll", json!({"dy": 600})),                            // 11
        ("wait", json!({"ms": 800})),                              // 12
        ("snapshot", json!({})),                                   // 13
        ("switch_tab", json!({"number": 1})),                      // 14
        ("list_tabs", json!({})),                                  // 15
    ];
    let names4: Vec<&str> = calls4.iter().map(|(n, _)| *n).collect();
    let d = mcp_run(&mut run, &dir, &calls4)?;
    all_ok(&d, &[2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15], &names4)?;
    let (tabs, _) = answer(&d, 3);
    if !tabs.contains("2. (your tab) \"fb-e2e page a\"") {
        return Err(format!("list_tabs after switch_tab 2: {tabs:?}"));
    }
    let (came, _) = answer(&d, 5);
    if !came.contains("it came") {
        return Err(format!("wait load: {came:?}"));
    }
    let (slow, _) = answer(&d, 6);
    if !slow.contains("Title: \"fb-e2e shop slow\"") || !slow.contains("The slow page") {
        return Err(format!("the snapshot after wait load: {slow:?}"));
    }
    let (stale, err) = answer(&d, 9);
    if err != Some(true) || !stale.contains("there is no element") {
        return Err(format!("a ref from before the page load: {stale:?}"));
    }
    let top = |t: &str| {
        t.lines()
            .find(|l| l.contains("Top of the tall page"))
            .map(str::to_string)
    };
    let (before, _) = answer(&d, 10);
    let (after, _) = answer(&d, 13);
    match (top(&before), top(&after)) {
        (Some(b), Some(a)) if !b.contains("off screen") && a.contains("off screen") => {}
        _ => return Err(format!("the scroll: before {before:?}, after {after:?}")),
    }
    let (tabs, _) = answer(&d, 15);
    if !tabs.contains("1. (your tab) (the person's front tab) \"fb-e2e shop results cable\"") {
        return Err(format!("list_tabs after switch_tab 1: {tabs:?}"));
    }

    // close_tab (2026-12-08): a number that is not there closes nothing; tab 2 closes and tab 1 stays in front.
    let calls5: Vec<(&str, Value)> = vec![
        ("close_tab", json!({"numbers": [2, 9]})), // 2
        ("close_tab", json!({"numbers": [2]})),    // 3
        ("list_tabs", json!({})),                  // 4
    ];
    let names5: Vec<&str> = calls5.iter().map(|(n, _)| *n).collect();
    let d = mcp_run(&mut run, &dir, &calls5)?;
    all_ok(&d, &[3, 4], &names5)?;
    let (none, err) = answer(&d, 2);
    if err != Some(true) || !none.contains("nothing was closed") {
        return Err(format!("close_tab with a missing number: {none:?}"));
    }
    let (closed, _) = answer(&d, 3);
    if !closed.contains("closed 1 tab(s); 1 open now") {
        return Err(format!("close_tab 2: {closed:?}"));
    }
    let (tabs, _) = answer(&d, 4);
    if !tabs.contains("1. (your tab) (the person's front tab) \"fb-e2e shop results cable\"")
        || tabs.contains("2. ")
    {
        return Err(format!("list_tabs after close_tab 2: {tabs:?}"));
    }
    let s = run.state().ok_or("no state")?;
    if term(&s)["focused"] != true {
        return Err(format!(
            "the terminal lost the keys to a page: {}",
            term(&s)
        ));
    }
    println!(
        "  switch_tab goes to its tab, wait load waits for the slow page, a load ends the refs, scroll moves the page, the terminal keeps the keys"
    );

    // The settings page: Ctrl+, from the terminal opens its tab, and again keeps it (2026-12-12: pages are tabs);
    // its close closes the tab. Ctrl+, from the page opens it, it holds the keys, and Escape closes it.
    run.cmd(json!({"do": "term-key", "key": ",", "ctrl": true}))?;
    run.wait_for("the settings page from the terminal", WAIT, |s| {
        s["settings"]["open"] == true && s["settings"]["shown"] == true
    })?;
    run.cmd(json!({"do": "term-key", "key": ",", "ctrl": true}))?;
    let s = run.wait_for("Ctrl+, again keeps the settings tab", WAIT, |s| {
        s["settings"]["open"] == true
    })?;
    if s["tabs"].as_array().map_or(0, |t| {
        t.iter().filter(|t| t["app_page"] == "Settings").count()
    }) != 1
    {
        return Err(format!("one settings tab: {}", s["tabs"]));
    }
    run.cmd(json!({"do": "settings-close"}))?;
    run.wait_for("the settings page closed", WAIT, |s| {
        s["settings"]["open"] == false
    })?;
    run.cmd(json!({"do": "key", "key": "ctrl+comma"}))?;
    run.wait_for("the settings page by Ctrl+,", WAIT, |s| {
        s["settings"]["open"] == true
            && s["settings"]["shown"] == true
            && s["settings"]["focused"] == true
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("Escape closed the settings page", WAIT, |s| {
        s["settings"]["open"] == false && s["settings"]["shown"] == false
    })?;
    // Its switch.
    run.cmd(json!({"do": "settings"}))?;
    run.wait_for("the settings page", WAIT, |s| {
        s["settings"]["open"] == true && s["settings"]["shown"] == true
    })?;
    run.cmd(json!({"do": "settings-actions"}))?;
    run.wait_for("actions off", WAIT, |s| {
        term(s)["helper"]["actions"] == false
    })?;
    let saved: Value = serde_json::from_str(&got(run.profile(), "settings.json"))
        .map_err(|e| format!("settings.json: {e}"))?;
    if saved["helper"]["allow_actions"] != false {
        return Err(format!("settings.json: {saved}"));
    }
    if !got(&run.profile().join("helper"), "system-prompt.md").contains("turned off actions") {
        return Err("the system prompt was not written again".to_string());
    }
    run.cmd(json!({"do": "settings-close"}))?;
    run.wait_for("the settings page closed", WAIT, |s| {
        s["settings"]["open"] == false
    })?;
    let calls3: Vec<(&str, Value)> = vec![
        ("click", json!({"text": "Search products"})), // 2
        ("tools/list", json!({})),                     // 3
    ];
    let c = mcp_run(&mut run, &dir, &calls3)?;
    let (off, err) = answer(&c, 2);
    if err != Some(true) || !off.contains("actions are off") {
        return Err(format!("a click with actions off: {off:?}"));
    }
    let n = c
        .get(&3)
        .and_then(|v| v["result"]["tools"].as_array().map(Vec::len))
        .unwrap_or(0);
    if n != 5 {
        return Err(format!("tools/list after the switch: {n} tools"));
    }
    println!(
        "  the settings page's switch: saved, the prompt written again, actions refused, 5 tools"
    );
    run.quit()
}

/// Starts the MCP server with `calls` (as [`mcp_run`]) without waiting for it: gives the mark its end prints.
fn mcp_begin(
    run: &mut Run,
    dir: &std::path::Path,
    calls: &[(&str, Value)],
) -> Result<String, String> {
    let mut text = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})
    );
    for (i, (name, args)) in calls.iter().enumerate() {
        let id = i as i64 + 2;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}});
        text.push_str(&format!("{line}\n"));
    }
    put(dir, "mcp.in", &text)?;
    let _ = std::fs::remove_file(dir.join("mcp.out"));
    let batch = put(dir, "mcp.cmd", &mcp_batch(dir, &exe_of(run)?))?;
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    run.cmd(json!({"do": "type-here", "text": format!("& '{}'; echo ('fb-gl' + 'ow-{n}-done')", batch.display())}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    Ok(format!("fb-glow-{n}-done"))
}

/// Runs one hook (`kind`: none for the prompt's, `stop`) in the panel's shell, its output to `out`.
fn hook_run(run: &mut Run, dir: &std::path::Path, kind: &str, out: &str) -> Result<String, String> {
    let exe = exe_of(run)?;
    let d = dir.display();
    let cmd = put(
        dir,
        "hook.cmd",
        &format!("@echo off\r\n\"{exe}\" --helper-hook {kind} < nul > \"{d}\\{out}\"\r\n"),
    )?;
    run_batch_for(run, &cmd, WAIT)?;
    Ok(got(dir, out))
}

/// The glow's state.
fn glow(s: &Value) -> &Value {
    &s["glow"]
}

/// How deep the glow's windows are at `scale` (the app's `glow::band`: the wide haze's width grown and three of its
/// blur's standard deviations, at the app's sizes, 70 logical px since 2026-12-08), cut to half the area.
fn glow_band(scale: f64, w: i64, h: i64) -> i64 {
    let s = if scale.is_finite() && scale > 0.0 {
        (scale as f32).min(4.0)
    } else {
        1.0
    };
    let b = ((16.0f32 * 1.0 + 12.0 * 0.5 + 3.0 * 16.0 * 1.0) * s).ceil() as i64;
    b.min(w / 2).min(h / 2).max(0)
}

/// The glow's four edge windows show, each owned by the window, layered, click-through, never activated, never the
/// foreground window, off the taskbar; each in its place along the page area's edges (top and bottom the whole
/// width, left and right between them, each as deep as the band). With `lit`, the outer middle pixel of each
/// window's DIB (the buffer last handed to the system, not a grab of the screen) is lit.
fn glow_windows_ok(s: &Value, lit: bool) -> Result<(), String> {
    let g = glow(s);
    let edges = g["windows"]["edges"]
        .as_array()
        .ok_or_else(|| format!("no glow windows: {g}"))?;
    if edges.len() != 4 {
        return Err(format!("{} glow windows: {g}", edges.len()));
    }
    for e in edges {
        for k in [
            "owned",
            "visible",
            "layered",
            "click_through",
            "no_activate",
            "tool",
        ] {
            if e[k] != true {
                return Err(format!("a glow window is not {k}: {e}"));
            }
        }
        if e["foreground"] != false {
            return Err(format!("a glow window is the foreground window: {e}"));
        }
    }
    let n = |v: &Value| v.as_i64().unwrap_or(i64::MIN);
    let r = &s["ui"]["page_rect"];
    let (pw, ph) = (n(&r[2]), n(&r[3]));
    let b = glow_band(s["ui"]["scale"].as_f64().unwrap_or(1.0), pw, ph);
    let (ox, oy) = (n(&edges[0]["screen_box"][0]), n(&edges[0]["screen_box"][1]));
    let want = [
        [ox, oy, pw, b],
        [ox, oy + ph - b, pw, b],
        [ox, oy + b, b, ph - 2 * b],
        [ox + pw - b, oy + b, b, ph - 2 * b],
    ];
    for (i, (e, w)) in edges.iter().zip(want).enumerate() {
        let got: Vec<i64> = (0..4).map(|k| n(&e["screen_box"][k])).collect();
        if got != w {
            return Err(format!(
                "glow window {i} is at {got:?}, not {w:?} (page area {r}, band {b})"
            ));
        }
    }
    // Off the screen with the parked window: never on the person's screen.
    if ox > -10000 {
        return Err(format!("a glow window on the screen: {}", edges[0]));
    }
    if lit {
        // PR 27 and 29: lit as Max's CSS is (about 0.6 at rest, 0.75 grown), never a solid bar (under 0.85), and
        // from its brightest point a few px in it only fades inward. The floor is above PR 27's weak edge (0.43, 110),
        // so the old pale tint fails here: PR 29's edge is 0.62 at rest (158) and 0.75 grown (191). Checked only once
        // the mask is open and the fade in is over (`opened`), at full opacity.
        let alpha = &g["windows"]["edge_alpha"];
        if (0..4).any(|i| {
            !(GLOW_MIN_EDGE_ALPHA..=GLOW_MAX_ALPHA).contains(&alpha[i].as_u64().unwrap_or(0))
        }) {
            return Err(format!(
                "the glow windows' outer edges are not a lit see-through haze ({GLOW_MIN_EDGE_ALPHA} to \
                 {GLOW_MAX_ALPHA}): {alpha}"
            ));
        }
        let fade: Vec<u64> = g["windows"]["fade"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_u64().unwrap_or(u64::MAX)).collect())
            .unwrap_or_default();
        let scale = s["ui"]["scale"].as_f64().unwrap_or(1.0);
        let top = fade.iter().copied().max().unwrap_or(0);
        let k = fade.iter().position(|&a| a == top).unwrap_or(0);
        let falls = fade[k..].windows(2).all(|p| p[1] <= p[0]);
        if fade.is_empty()
            || !falls
            || (k as f64) >= 24.0 * scale
            || top > GLOW_MAX_ALPHA
            || fade.last() != Some(&0)
        {
            return Err(format!(
                "the top glow window's middle column is not a fade inward: {fade:?}"
            ));
        }
    }
    Ok(())
}

/// The most any glow pixel may cover (the app's `glow::PEAK`, 0.85, as a byte).
const GLOW_MAX_ALPHA: u64 = 217;
/// The least the outer edge pixel of each glow window covers with the glow fully shown (0.55; the unit test
/// `the_glow_is_a_fade_with_no_bar` holds the same floor).
const GLOW_MIN_EDGE_ALPHA: u64 = 140;

/// The search box's box on the shop page (CSS px of the page, scrolled to the top).
const SEARCH_BOX_JS: &str = "(() => { const r = document.querySelector('input[aria-label=\"Search products\"]').getBoundingClientRect(); \
return [r.left + scrollX, r.top + scrollY, r.width, r.height]; })()";

/// What a script in the page sees of the glow: nothing. No element, shadow root or style of ours, no word "Claude".
const PAGE_LOOKS_JS: &str = "(() => { const all = [...document.querySelectorAll('*')]; \
return { n: all.length, shadows: all.filter(e => e.shadowRoot).length, \
ours: all.filter(e => /glow|fb-|claude/i.test((e.id || '') + ' ' + (e.className && e.className.baseVal === undefined ? e.className : ''))).length, \
conic: all.filter(e => /conic/.test(e.getAttribute('style') || '')).length, \
claude: document.documentElement.outerHTML.includes('Claude'), \
top: (document.elementFromPoint(innerWidth / 2, 1) || {}).tagName || '' }; })()";

/// `term-glow` (PR 25): the glow while Claude works. The prompt hook starts a turn and the glow shows in four windows
/// of the app over the page area's edges (owned, click-through, never activated); a running action grows it (the
/// level near 1), and between actions it rests (target 0, level back down) but still shows; Claude's pointer went to
/// the click and the scroll; a page script finds nothing of it; the stop hook ends it. Pictures of the glow at rest
/// and grown, with the pointer, go to the shots folder. The settings page's switch turns it off.
pub fn glow_turn(ctx: &Ctx) -> Result<(), String> {
    let shop = format!("{}/shop", ctx.base);
    let mut run = Run::start(ctx, &shop)?;
    run.wait_for("the shop", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1 && s["extensions"]["settle"] == "done"
    })?;
    // The probe extension, for its toolbar popup later (installed before the turn: a turn ends after 60 s with no
    // request).
    let ext = crate::ext::fixture()?;
    crate::ext_install::install(&mut run, &ext.path().to_string_lossy())?;
    run.wait_for("the shop again", WAIT, |s| {
        s["extensions"]["open"] != true && s["title"] == "fb-e2e shop"
    })?;
    open(&mut run)?;
    let s = run.wait_for("the helper running", WAIT, |s| {
        term(s)["helper"]["running"] == true
    })?;
    if glow(&s)["visible"] != false || glow(&s)["switch"] != true {
        return Err(format!("a glow before any turn: {}", glow(&s)));
    }
    let before = run.script(false, PAGE_LOOKS_JS)?;
    // Where the search box is before anything scrolls (the batch scrolls after its click).
    let search = run.script(false, SEARCH_BOX_JS)?;
    let dir = run.profile().join("e2e-glow");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    // The prompt hook: the turn starts dark (PR 37, Max 2026-12-09): no glow until the turn's first browser action.
    let out = hook_run(&mut run, &dir, "", "hook.out")?;
    let v: Value =
        serde_json::from_str(out.trim()).map_err(|e| format!("the hook's output {out:?}: {e}"))?;
    let note = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default();
    if !note.contains("Title: \"fb-e2e shop\"")
        || !note.contains("Reminder: do browsing requests now")
    {
        return Err(format!("the hook's note: {note:?}"));
    }
    glow_stays_dark(&mut run, "after the prompt, before any action", 0)?;
    println!("  the prompt hook starts the turn dark: no glow before a browser action");

    // The turn's first browser action brings the glow in: a pause of 1.5 s (a running action) then a click and a
    // scroll; the rings grow while it runs.
    let mark = mcp_begin(
        &mut run,
        &dir,
        &[
            ("wait", json!({"ms": 1500})),
            ("click", json!({"text": "Search products"})),
            ("scroll", json!({"dy": 120})),
        ],
    )?;
    let s = run.wait_for("the glow grown during the action", WAIT, |s| {
        let g = glow(s);
        g["busy"] == true
            && g["turns"] == 1
            && g["target"] == 1.0
            && g["level"].as_f64().unwrap_or(0.0) > 0.8
            && g["opened"] == true
    })?;
    glow_windows_ok(&s, true)?;
    let grown_ms = glow(&s)["windows"]["frame_ms"].as_f64().unwrap_or(f64::MAX);
    run.wait_for("the actions", Duration::from_secs(60), |s| {
        has_row(s, &mark)
    })?;
    let a = mcp_answers(&got(&dir, "mcp.out"));
    all_ok(&a, &[2, 3, 4], &["wait", "click", "scroll"])?;
    // Between actions: the rings shrink back, the glow stays.
    let s = run.wait_for("the glow at rest between actions", WAIT, |s| {
        let g = glow(s);
        g["on"] == true
            && g["shown"] == true
            && g["busy"] == false
            && g["target"] == 0.0
            && g["level"].as_f64().unwrap_or(1.0) < 0.2
            && g["opened"] == true
    })?;
    glow_windows_ok(&s, true)?;
    let g = glow(&s);
    if g["peak"].as_f64().unwrap_or(0.0) < 0.9 {
        return Err(format!("the glow never grew: {g}"));
    }
    let p = &g["pointer"];
    if p["shown"] != true
        || p["presses"].as_u64().unwrap_or(0) < 1
        || p["moves"].as_u64().unwrap_or(0) < 2
        || g["windows"]["pointer"]["visible"] != true
        || g["windows"]["pointer"]["click_through"] != true
    {
        return Err(format!("Claude's pointer: {g}"));
    }
    // PR 27: three times the old pointer (its arrow and ripple drawn at three times the scale). PR 30: the label is
    // the tooltip's size again (Max: "the label on the claude cursor is too big the cursor size is fine though").
    let psize = &g["windows"]["pointer_size"];
    let scale0 = s["ui"]["scale"].as_f64().unwrap_or(1.0);
    if psize[0].as_f64().unwrap_or(0.0) < 80.0 * scale0
        || psize[1].as_f64().unwrap_or(0.0) < 80.0 * scale0
    {
        return Err(format!(
            "Claude's pointer is small: {psize} at scale {scale0}"
        ));
    }
    let lsize = &g["windows"]["label_box"];
    let label_h = lsize[1].as_f64().unwrap_or(0.0);
    // The bubble without its shadow's margin: the tooltip's height (about 22 logical px); PR 27's 3x label was 66.
    if !(14.0 * scale0..=34.0 * scale0).contains(&label_h) {
        return Err(format!(
            "Claude's label is not the tooltip's size: {lsize} at scale {scale0}"
        ));
    }
    let to_x = p["to"][0].as_f64().unwrap_or(-1.0);
    let page_w = s["ui"]["page_rect"][2].as_f64().unwrap_or(0.0);
    if !(0.0..page_w).contains(&to_x) {
        return Err(format!("the pointer is not on the page: {p}"));
    }
    // The press is where the click went: inside the search box (CSS px times the scale).
    let scale = s["ui"]["scale"].as_f64().unwrap_or(1.0).max(0.1);
    let (px, py) = (
        p["pressed_at"][0].as_f64().unwrap_or(-1.0) / scale,
        p["pressed_at"][1].as_f64().unwrap_or(-1.0) / scale,
    );
    let f = |i: usize| search[i].as_f64().unwrap_or(f64::NAN);
    let (bx, by, bw, bh) = (f(0), f(1), f(2), f(3));
    if !(px >= bx - 1.0 && px <= bx + bw + 1.0 && py >= by - 1.0 && py <= by + bh + 1.0) {
        return Err(format!(
            "the pointer pressed at ({px:.1}, {py:.1}), not in the search box {search}"
        ));
    }
    // The paint time of one frame (the rings and the pointer, on the UI thread), held to one frame at 60 Hz.
    let rest_ms = g["windows"]["frame_ms"].as_f64().unwrap_or(f64::MAX);
    if grown_ms > FRAME_BUDGET_MS || rest_ms > FRAME_BUDGET_MS {
        return Err(format!(
            "a glow frame takes {grown_ms} ms grown, {rest_ms} ms at rest: over {FRAME_BUDGET_MS} ms"
        ));
    }
    println!(
        "  an action grows the glow (peak {:.2}), between actions it rests and stays; the pointer pressed in the search box and scrolled",
        g["peak"].as_f64().unwrap_or(0.0)
    );
    println!(
        "  a frame at {}x{} device px: {grown_ms} ms grown, {rest_ms} ms at rest (worst {} ms, {} painted, {} unchanged)",
        s["ui"]["page_rect"][2],
        s["ui"]["page_rect"][3],
        g["windows"]["worst_ms"],
        g["windows"]["frames"],
        g["windows"]["skipped"]
    );

    // The page sees nothing of it.
    let after = run.script(false, PAGE_LOOKS_JS)?;
    if after["shadows"] != before["shadows"]
        || after["ours"] != 0
        || after["conic"] != 0
        || after["claude"] != false
        || after["top"] != before["top"]
    {
        return Err(format!(
            "the page found something: before {before}, after {after}"
        ));
    }
    println!("  a page script finds no element, shadow root, style or word of the glow");

    // Pictures: at rest, grown with the pointer where Claude clicked (the search box), at rest with the pointer.
    let at = |i: usize| (p["pressed_at"][i].as_f64().unwrap_or(0.0) / scale).round() as i64;
    let click = json!([at(0), at(1)]);
    let shots = crate::pages::shots_dir(ctx, &run)?;
    let mut pics = Vec::new();
    for (name, level, pointer) in [
        ("glow-rest", 0, Value::Null),
        ("glow-grown-pointer", 100, click.clone()),
        ("glow-rest-pointer", 0, click.clone()),
    ] {
        let path = shots.join(format!("{name}.png"));
        let want = path.to_string_lossy().to_string();
        run.cmd(json!({"do": "glow-shot", "path": want, "level": level, "pointer": pointer}))?;
        run.wait_for("the glow's picture", WAIT, |s| {
            glow(s)["shot"]["path"] == want.as_str()
        })?;
        let s = run.state().ok_or("no state")?;
        if glow(&s)["shot"]["ok"] != true {
            return Err(format!("the glow's picture: {}", glow(&s)["shot"]));
        }
        pics.push(want);
    }
    println!("  pictures: {}", pics.join(", "));

    glow_hidden_and_back(&mut run, &dir, ctx)?;
    glow_big_frame(&mut run, &dir)?;

    // The stop hook ends the turn: the glow fades out and its windows hide.
    let out = hook_run(&mut run, &dir, "stop", "stop.out")?;
    if !out.trim().is_empty() {
        return Err(format!("the stop hook printed {out:?}"));
    }
    let s = run.wait_for("the glow gone after the stop hook", WAIT, |s| {
        let g = glow(s);
        g["visible"] == false && g["shown"] == false && g["ended"] == "stop"
    })?;
    check_park(&s)?;
    // Its windows, pictures and maps are let go with it.
    if !glow(&s)["windows"].is_null() {
        return Err(format!(
            "the glow's windows kept after the turn: {}",
            glow(&s)
        ));
    }
    println!("  the stop hook ends it: faded out, its windows let go");

    // PR 37: a turn that never uses the browser never glows (the prompt, then its stop).
    let lit = glow(&s)["turns"].as_u64().unwrap_or(0);
    hook_run(&mut run, &dir, "", "hook-dark.out")?;
    glow_stays_dark(&mut run, "through a turn with no browser action", lit)?;
    hook_run(&mut run, &dir, "stop", "stop-dark.out")?;
    glow_stays_dark(&mut run, "after the dark turn's stop", lit)?;
    println!("  a turn with no browser action never glows");

    // Audit 2026-12-07, finding 39: with the terminal detached, a new turn's glow windows (made after the terminal's
    // window) are kept under it, so they never draw over the terminal.
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the terminal detached", WAIT, |s| {
        term(s)["place"] == "detached" && term(s)["window"]["hwnd"].as_i64().unwrap_or(0) != 0
    })?;
    hook_run(&mut run, &dir, "", "hook-detached.out")?;
    // The turn's first browser action brings the glow in (a look at the page).
    let mark = mcp_begin(&mut run, &dir, &[("snapshot", json!({}))])?;
    run.wait_for("the snapshot", WAIT, |s| has_row(s, &mark))?;
    let s = run.wait_for("the glow with the terminal detached", WAIT, |s| {
        let g = glow(s);
        g["on"] == true
            && g["shown"] == true
            && g["windows"]["edges"]
                .as_array()
                .is_some_and(|e| e.iter().all(|e| e["visible"] == true))
    })?;
    let edges = glow(&s)["windows"]["edges"].clone();
    let over: Vec<&Value> = edges
        .as_array()
        .map(|e| e.iter().filter(|e| e["above_term"] != false).collect())
        .unwrap_or_default();
    if !over.is_empty() {
        return Err(format!(
            "glow windows above the detached terminal's: {over:?}"
        ));
    }
    hook_run(&mut run, &dir, "stop", "stop-detached.out")?;
    run.wait_for("the glow gone again", WAIT, |s| {
        glow(s)["visible"] == false && glow(s)["shown"] == false
    })?;
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the terminal docked again", WAIT, |s| {
        term(s)["docked"] == true && term(s)["window"].is_null()
    })?;
    println!("  with the terminal detached, the glow's windows sit under its window");
    let turns = glow(&run.state().ok_or("no state")?)["turns"].clone();

    // The settings page's switch: off, a prompt shows no glow; saved in settings.json.
    run.cmd(json!({"do": "settings-glow"}))?;
    run.wait_for("the glow's switch off", WAIT, |s| {
        glow(s)["switch"] == false
    })?;
    let saved: Value = serde_json::from_str(&got(run.profile(), "settings.json"))
        .map_err(|e| format!("settings.json: {e}"))?;
    if saved["helper"]["show_work"] != false {
        return Err(format!("settings.json: {saved}"));
    }
    hook_run(&mut run, &dir, "", "hook2.out")?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.state().ok_or("no state")?;
    if glow(&s)["visible"] != false || glow(&s)["turns"] != turns {
        return Err(format!("a glow with the switch off: {}", glow(&s)));
    }
    println!("  the settings switch turns it off (saved)");
    run.quit()
}

/// The longest one glow frame may take on the UI thread (smoothed): one frame at 60 Hz.
const FRAME_BUDGET_MS: f64 = 16.0;

/// PR 37: the glow stays off (not on, not visible, no windows shown, still `turns` lit turns) for a while, sampled.
fn glow_stays_dark(run: &mut Run, what: &str, turns: u64) -> Result<(), String> {
    let until = std::time::Instant::now() + Duration::from_millis(800);
    while std::time::Instant::now() < until {
        let s = run.state().ok_or("no state")?;
        let g = glow(&s);
        if g["on"] != false || g["visible"] != false || g["shown"] == true || g["turns"] != turns {
            return Err(format!("a glow {what}: {g}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Waits until the glow's turn is on (the second lit turn) and its windows show (`shown`) or not, with `also`.
fn glow_shown(
    run: &mut Run,
    what: &str,
    shown: bool,
    also: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    run.wait_for(what, WAIT, |s| {
        let g = glow(s);
        g["on"] == true && g["shown"] == shown && g["turns"] == 2 && also(s)
    })
}

/// The glow hides while the front page is not shown live and comes back after, the turn on throughout: under a
/// menu's still, on an internal page (the settings page), under an extension's toolbar popup (a view above the page,
/// the phase still live); and it goes on through a navigation.
fn glow_hidden_and_back(run: &mut Run, dir: &std::path::Path, ctx: &Ctx) -> Result<(), String> {
    // PR 37: a new prompt (one request now, the note and the turn's start) while the glow is on ends it (its stop
    // never came): the next turn starts dark until its first browser action.
    let out = hook_run(run, dir, "", "hook-again.out")?;
    if !out.contains("additionalContext") {
        return Err(format!("the second prompt hook's output: {out:?}"));
    }
    run.wait_for("the glow gone at the next prompt", WAIT, |s| {
        let g = glow(s);
        g["visible"] == false && g["ended"] == "prompt" && g["turns"] == 1
    })?;
    glow_stays_dark(run, "at the next prompt, before an action", 1)?;
    // Review of PR 37: a list of the tabs does not touch a page, so it does not bring the glow in.
    let mark = mcp_begin(run, dir, &[("list_tabs", json!({}))])?;
    run.wait_for("the list of tabs", WAIT, |s| has_row(s, &mark))?;
    glow_stays_dark(run, "after a list of the tabs alone", 1)?;
    let mark = mcp_begin(run, dir, &[("snapshot", json!({}))])?;
    run.wait_for("the snapshot", WAIT, |s| has_row(s, &mark))?;
    glow_shown(
        run,
        "the glow at the next turn's first action",
        true,
        |_| true,
    )?;
    println!(
        "  the next prompt starts dark again; a list of tabs keeps it dark; its first page action brings the glow back"
    );

    run.cmd(json!({"do": "menu", "index": 0}))?;
    // The menu is a window of its own: the page stays live under it, the glow with it.
    glow_shown(run, "the glow kept under a menu", true, |s| {
        s["overlay"]["menu_shown"] == true && s["overlay"]["phase"] == "live"
    })?;
    run.cmd(json!({"do": "menu-close"}))?;
    let s = glow_shown(run, "the glow still there after the menu", true, |s| {
        s["overlay"]["menu_shown"] == false && s["overlay"]["phase"] == "live"
    })?;
    glow_windows_ok(&s, false)?;

    // The cog's way in (Ctrl+,): the settings page at the section shown last (here Extensions, from the install
    // above; PR 28), and the same way out.
    run.cmd(json!({"do": "settings"}))?;
    glow_shown(run, "the glow hidden on the settings page", false, |s| {
        s["settings"]["any"] == true && !s["internal_page"].is_null()
    })?;
    run.cmd(json!({"do": "settings-close"}))?;
    glow_shown(run, "the glow back after the settings page", true, |s| {
        s["settings"]["any"] == false && s["internal_page"].is_null()
    })?;

    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    glow_shown(run, "the glow hidden under the toolbar popup", false, |s| {
        s["extensions"]["popup"]["fit"]["shown"] == true
    })?;
    run.cmd(json!({"do": "popup-key", "key": "esc"}))?;
    glow_shown(run, "the glow back after the popup", true, |s| {
        s["extensions"]["popup"].is_null()
    })?;

    let url = format!("{}/page-a", ctx.base);
    run.script(false, &format!("location.href = {url:?}; 'going'"))?;
    let s = glow_shown(run, "the glow through a navigation", true, |s| {
        s["title"] == "fb-e2e page a" && s["loading"] != true
    })?;
    glow_windows_ok(&s, false)?;
    println!(
        "  hidden under a menu's still, on the settings page and under the toolbar popup, back after each; on through a navigation"
    );
    Ok(())
}

/// One frame's paint time on a large page area (a 3840 by 2160 window) while an action grows the rings.
fn glow_big_frame(run: &mut Run, dir: &std::path::Path) -> Result<(), String> {
    let (w, h) = (3840i64, 2160i64);
    let old = run.state().ok_or("no state")?["ui"]["window"].clone();
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    // The system may cap a window at about the screens' size: as big as it gets.
    run.wait_for("the big window", WAIT, |s| {
        s["ui"]["window"] == json!([w, h]) || s["ui"]["window"] != old
    })?;
    let mark = mcp_begin(run, dir, &[("wait", json!({"ms": 1500}))])?;
    let s = run.wait_for("the glow grown in the big window", WAIT, |s| {
        let g = glow(s);
        g["shown"] == true
            && g["busy"] == true
            && g["level"].as_f64().unwrap_or(0.0) > 0.8
            && g["opened"] == true
            && g["windows"]["edges"][0]["screen_box"][2] == s["ui"]["page_rect"][2]
    })?;
    glow_windows_ok(&s, true)?;
    let g = glow(&s);
    let ms = g["windows"]["frame_ms"].as_f64().unwrap_or(f64::MAX);
    println!(
        "  a frame at {}x{} device px, grown: {ms} ms (worst {} ms, the maps' first build included)",
        s["ui"]["page_rect"][2], s["ui"]["page_rect"][3], g["windows"]["worst_ms"]
    );
    if ms > FRAME_BUDGET_MS {
        return Err(format!(
            "a glow frame in the big window takes {ms} ms: over {FRAME_BUDGET_MS} ms"
        ));
    }
    run.wait_for("the wait", Duration::from_secs(30), |s| has_row(s, &mark))?;
    Ok(())
}

/// The exe the helper's files name.
fn exe_of(run: &Run) -> Result<String, String> {
    let mcp: Value = serde_json::from_str(&got(&run.profile().join("helper"), "mcp.json"))
        .map_err(|e| format!("mcp.json: {e}"))?;
    Ok(mcp["mcpServers"]["flare-browser"]["command"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// Every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => todo.push(p),
                Ok(t) if t.is_file() => out.push(p),
                _ => {}
            }
        }
    }
    out
}

/// By hand only (`FB_E2E_LIVE_CLAUDE` names a signed-in `claude.exe`; it costs a short model call): the real
/// Claude Code, started through the shim from the panel's shell, with only the helper's settings and MCP server
/// (`--setting-sources local --strict-mcp-config`, no session saved). Its answer must quote the boot page's text,
/// which only `current_page` gives, and name the title, which the hook gives.
fn live_claude(
    run: &mut Run,
    dir: &std::path::Path,
    claude: &std::path::Path,
) -> Result<(), String> {
    let d = dir.display();
    let batch = format!(
        "@echo off\r\n\
setlocal\r\n\
cd /d \"{d}\"\r\n\
set ANTHROPIC_API_KEY=\r\n\
set \"FB_HELPER_CLAUDE={}\"\r\n\
call claude -p \"Call the current_page tool, then answer in one line: the page title from the prompt note, a bar, then the first sentence of the page text.\" --setting-sources local --strict-mcp-config --no-session-persistence --output-format stream-json --verbose < nul > \"{d}\\live.out\" 2> \"{d}\\live.err\"\r\n\
call claude -p \"Do not call any tool. Reply with only the page title that the Flare Browser note in this prompt gives.\" --setting-sources local --strict-mcp-config --no-session-persistence --output-format stream-json --verbose < nul > \"{d}\\live2.out\" 2>> \"{d}\\live.err\"\r\n\
endlocal\r\n",
        claude.display()
    );
    let cmd = put(dir, "live.cmd", &batch)?;
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "type-here", "text": format!("& '{}'; echo ('fb-li' + 've-done')", cmd.display())}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the live claude run", Duration::from_secs(240), |s| {
        has_row(s, "fb-live-done")
    })?;
    let out = got(dir, "live.out");
    let events: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let init = events
        .iter()
        .find(|e| e["type"] == "system" && e["subtype"] == "init")
        .ok_or_else(|| format!("no init event; stderr: {}", got(dir, "live.err")))?;
    let servers = init["mcp_servers"].to_string();
    let tools: Vec<&str> = init["tools"]
        .as_array()
        .map(|t| {
            t.iter()
                .filter_map(Value::as_str)
                .filter(|n| n.contains("flare-browser"))
                .collect()
        })
        .unwrap_or_default();
    println!("  live: servers {servers}; tools {tools:?}");
    let used = events.iter().any(|e| {
        e["type"] == "assistant"
            && e["message"]["content"].as_array().is_some_and(|c| {
                c.iter().any(|b| {
                    b["type"] == "tool_use" && b["name"] == "mcp__flare-browser__current_page"
                })
            })
    });
    let result = events
        .iter()
        .rev()
        .find(|e| e["type"] == "result")
        .and_then(|e| e["result"].as_str())
        .unwrap_or_default()
        .to_string();
    println!("  live: current_page called: {used}; answer: {result:?}");
    if !servers.contains("connected") || tools.len() != 12 || !used {
        return Err(format!("the live run: {servers} {tools:?} used {used}"));
    }
    if !result.contains("fb-e2e boot") || !result.contains("Flare Browser e2e boot page") {
        return Err(format!("the live answer: {result:?}"));
    }
    // The second run calls no tool: the title can only come from the prompt hook's note. Any tool call fails it.
    let two: Vec<Value> = got(dir, "live2.out")
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let calls: Vec<String> = two
        .iter()
        .filter(|e| e["type"] == "assistant")
        .filter_map(|e| e["message"]["content"].as_array())
        .flatten()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| b["name"].as_str().unwrap_or_default().to_string())
        .collect();
    let title = two
        .iter()
        .rev()
        .find(|e| e["type"] == "result")
        .and_then(|e| e["result"].as_str())
        .unwrap_or_default()
        .to_string();
    println!("  live: the hook's title alone: {title:?}; tool calls {calls:?}");
    if !calls.is_empty() {
        return Err(format!(
            "the second run called tools, so the title may not be the hook's: {calls:?}"
        ));
    }
    if !title.contains("fb-e2e boot") {
        return Err(format!("the hook's note did not reach Claude: {title:?}"));
    }
    Ok(())
}

/// The terminal's caret as the app keeps it (PR 27).
fn caret(s: &Value) -> &Value {
    &term(s)["caret"]
}

/// What a magnifier reads of the window's thread, from this process: the caret's window and its rectangle (left,
/// top, right, bottom, client px), by `GetGUIThreadInfo` on the thread that owns `hwnd`.
fn system_caret_of(hwnd: i64) -> Option<(i64, [i64; 4])> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId,
    };
    // SAFETY: a plain query by a window handle (a stale one gives 0); a zeroed GUITHREADINFO with its size set is what
    // the second call asks for.
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd as _, std::ptr::null_mut());
        if tid == 0 {
            return None;
        }
        let mut g: GUITHREADINFO = std::mem::zeroed();
        g.cbSize = u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(0);
        if GetGUIThreadInfo(tid, &mut g) == 0 {
            return None;
        }
        let r = g.rcCaret;
        Some((
            g.hwndCaret as i64,
            [
                i64::from(r.left),
                i64::from(r.top),
                i64::from(r.right),
                i64::from(r.bottom),
            ],
        ))
    }
}

/// Windows reports the app's caret where the app put it, to another process (`GetGUIThreadInfo` on the window's
/// thread, what Magnifier reads): its window is `hwnd` and its rectangle the cell's left edge, 2 px wide, one cell tall.
fn system_matches(s: &Value, hwnd: i64) -> bool {
    let c = caret(s);
    let n = |v: &Value| v.as_i64().unwrap_or(i64::MIN);
    let (x, y, h) = (n(&c["rect"][0]), n(&c["rect"][1]), n(&c["rect"][2]));
    system_caret_of(hwnd) == Some((hwnd, [x, y, x + 2, y + h]))
}

/// Waits until the app has a caret in `hwnd` that `want` accepts and Windows reports it there too (the app makes the
/// caret again when Windows takes it away, so a moment without one is waited out).
fn caret_in(
    run: &mut Run,
    what: &str,
    hwnd: i64,
    want: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    run.wait_for(what, WAIT, |s| {
        let c = caret(s);
        c["made"] == true && c["hwnd"] == hwnd && want(c) && system_matches(s, hwnd)
    })
    .map_err(|e| {
        format!(
            "{e}\n  the app's caret: {}\n  Windows: {:?}\n  screen: {:#?}",
            run.state().map(|s| caret(&s).clone()).unwrap_or_default(),
            system_caret_of(hwnd),
            run.state().map(|s| screen(&s))
        )
    })
}

/// The caret is made in `hwnd`, one cell tall, with no call failing, and Windows reports it there; with `on_cursor`
/// it is on the cursor's cell (the emulator's view row and column). Gives (x, y, cell).
fn caret_ok(s: &Value, hwnd: i64, on_cursor: bool) -> Result<(i64, i64, (usize, usize)), String> {
    let c = caret(s);
    let n = |v: &Value| v.as_i64().unwrap_or(i64::MIN);
    if c["made"] != true || n(&c["hwnd"]) != hwnd {
        return Err(format!("no caret in window {hwnd}: {c}"));
    }
    let (x, y, h) = (n(&c["rect"][0]), n(&c["rect"][1]), n(&c["rect"][2]));
    let cell = &panel(s)["cell"];
    if h != n(&cell[1]) {
        return Err(format!("the caret is {h} px tall, a cell {cell}: {c}"));
    }
    if on_cursor && (c["cell"][0] != c["cursor"][0] || c["cell"][1] != c["cursor"][1]) {
        return Err(format!("the caret is not on the cursor's cell: {c}"));
    }
    if c["error"] != 0 {
        return Err(format!("a caret call failed: {c}"));
    }
    let (sys_hwnd, r) = system_caret_of(hwnd).ok_or("GetGUIThreadInfo failed")?;
    if sys_hwnd != hwnd || r != [x, y, x + 2, y + h] {
        return Err(format!(
            "Windows reports the caret in {sys_hwnd} at {r:?}, the app put it in {hwnd} at [{x}, {y}, {}, {}] (the app: {})",
            x + 2,
            y + h,
            c
        ));
    }
    let row = c["cell"][0].as_u64().unwrap_or(0) as usize;
    let col = c["cell"][1].as_u64().unwrap_or(0) as usize;
    Ok((x, y, (row, col)))
}

/// Types `text` one key at a time and checks that the caret follows each: one cell to the right on the same row,
/// as Windows reports it. With `parked`, the program moves the cursor up to the screen's first line after each echo
/// (Claude Code's kind of redraw): the cursor is reported there, and the caret stays on the typed cell.
fn caret_follows(run: &mut Run, hwnd: i64, text: &str, parked: bool) -> Result<(), String> {
    let s = caret_in(run, "the caret on the cursor's cell", hwnd, |c| {
        c["cell"][0] == c["cursor"][0] && c["cell"][1] == c["cursor"][1]
    })?;
    let (mut x, y, (row, mut col)) = caret_ok(&s, hwnd, true)?;
    if parked && row == 0 {
        return Err("the input line is the screen's first: nothing to park above it".into());
    }
    let cell_w = panel(&s)["cell"][0].as_i64().unwrap_or(0);
    for ch in text.chars() {
        run.cmd(json!({"do": "type-here", "text": ch.to_string()}))?;
        let want = col + 1;
        let s = caret_in(run, &format!("the caret past {ch:?}"), hwnd, |c| {
            c["cell"] == json!([row, want]) && (!parked || c["cursor"][0] == 0)
        })?;
        let (nx, ny, cell) = caret_ok(&s, hwnd, !parked)?;
        if ny != y || cell != (row, want) || (nx - x - cell_w).abs() > 1 {
            return Err(format!(
                "after {ch:?} the caret is at ({nx}, {ny}) cell {cell:?}, was ({x}, {y}) cell ({row}, {col}), a cell {cell_w} px"
            ));
        }
        (x, col) = (nx, want);
    }
    if parked {
        // Past the key's hold window the cursor still sits above: the caret stays where the typing is.
        std::thread::sleep(Duration::from_millis(400));
        let s = caret_in(run, "the caret still on the typed cell", hwnd, |c| {
            c["cell"] == json!([row, col])
        })?;
        if caret(&s)["cursor"][0] != 0 {
            return Err(format!("the cursor is not parked: {}", caret(&s)));
        }
    }
    Ok(())
}

/// `term-caret` (PR 27): magnifiers follow typing in the terminal. While the panel's body has the keys, the window
/// keeps a hidden system caret on the cursor's cell, which Windows reports to another process (`GetGUIThreadInfo`,
/// what Magnifier reads): it moves one cell per key typed at the prompt, in a program that hides the cursor and
/// echoes keys itself, and in one that parks the cursor higher up after each echo (as Claude Code's redraws do); it
/// goes when the address bar takes the keys and comes back; it moves to the detached window and back; it goes when the
/// panel hides.
///
/// Windows' own report is checked in every run. A plain run's window is parked and unfocusable and Slint's focus is
/// what counts there; on the e2e's hidden desktop (`tools/e2e/hidden.ps1`) the window runs with `--e2e-focus`, takes
/// the keys for real, and Windows' focus must be on it too.
pub fn caret_follow(ctx: &Ctx) -> Result<(), String> {
    let flags: Vec<std::ffi::OsString> = if ctx.hidden_desktop {
        vec!["--e2e-focus".into()]
    } else {
        Vec::new()
    };
    let mut run = Run::start_with(ctx, &format!("{}/boot", ctx.base), &flags, |_| Ok(()))?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    let s = open(&mut run)?;
    let main = s["hwnd"].as_i64().ok_or("no window handle")?;
    run.cmd(json!({"do": "term-focus"}))?;
    let s = caret_in(&mut run, "the caret in the window", main, |_| true)?;
    caret_ok(&s, main, true)?;
    // Inside the panel's box (device px of the window's client area).
    let pr = &term(&s)["panel_rect"];
    let f = |i: usize| pr[i].as_f64().unwrap_or(0.0);
    let (x, y) = (
        caret(&s)["rect"][0].as_f64().unwrap_or(-1.0),
        caret(&s)["rect"][1].as_f64().unwrap_or(-1.0),
    );
    if !(x >= f(0) && x <= f(0) + f(2) && y >= f(1) && y <= f(1) + f(3)) {
        return Err(format!("the caret ({x}, {y}) is not in the panel {pr}"));
    }
    caret_follows(&mut run, main, "echo", false)?;
    run.cmd(json!({"do": "type-here", "text": " fb-caret"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the echo", WAIT, |s| has_row(s, "fb-caret"))?;
    println!("  the caret follows each key at the prompt, where Windows reports it");

    // A program that hides the cursor and echoes the keys itself (Claude Code's kind of input).
    let line = "[Console]::Write([char]27 + '[?25l>'); while (($k = [Console]::ReadKey($true)).Key -ne 'Enter') { [Console]::Write($k.KeyChar) }; [Console]::Write([char]27 + '[?25h'); [Console]::WriteLine(); 'fb-hidden-done'";
    run.cmd(json!({"do": "type-here", "text": line}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the cursor hidden", WAIT, |s| {
        caret(s)["cursor"][2] == false && screen(s).iter().any(|r| r.trim() == ">")
    })
    .map_err(|e| format!("{e}\n  screen: {:#?}", run.state().map(|s| screen(&s))))?;
    caret_follows(&mut run, main, "abc", false)?;
    let s = run.state().ok_or("no state")?;
    if caret(&s)["cursor"][2] != false {
        return Err(format!("the cursor showed: {}", caret(&s)));
    }
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the program's end", WAIT, |s| has_row(s, "fb-hidden-done"))?;
    println!("  with the cursor hidden by the program, the caret still follows each key");

    // A program that, after each echo, parks the cursor on the screen's first line and writes a status there (a
    // streamed answer or a redrawn status line above the input, Claude Code's kind of output). The echo and the park
    // are two writes a moment apart, so they reach the terminal as two reads.
    let line = "$e = [char]27; [Console]::Write(\"$e[?25l)$e\" + '7'); $n = 0; while (($k = [Console]::ReadKey($true)).Key -ne 'Enter') { $n++; [Console]::Write(\"$e\" + '8' + $k.KeyChar + \"$e\" + '7'); Start-Sleep -Milliseconds 60; [Console]::Write(\"$e[1;1Hfb-status $n\") }; [Console]::Write(\"$e\" + '8' + \"$e[?25h\"); [Console]::WriteLine(); 'fb-parked-done'";
    run.cmd(json!({"do": "type-here", "text": line}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the cursor hidden", WAIT, |s| {
        caret(s)["cursor"][2] == false && screen(s).iter().any(|r| r.trim() == ")")
    })
    .map_err(|e| format!("{e}\n  screen: {:#?}", run.state().map(|s| screen(&s))))?;
    caret_follows(&mut run, main, "xyz", true)?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the program's end", WAIT, |s| has_row(s, "fb-parked-done"))?;
    println!(
        "  with the cursor parked above after each echo, the caret stays on the typed cell and moves one cell a key"
    );

    // The address bar takes the keys: no caret. Back in the terminal: the caret again.
    run.cmd(json!({"do": "click-address"}))?;
    run.wait_for("no caret while the address bar has the keys", WAIT, |s| {
        caret(s)["made"] == false && caret(s)["hwnd"].is_null()
    })?;
    let gone = system_caret_of(main).map(|c| c.0);
    if gone != Some(0) {
        return Err(format!("Windows still reports a caret: {gone:?}"));
    }
    run.cmd(json!({"do": "term-focus"}))?;
    let s = caret_in(&mut run, "the caret back", main, |_| true)?;
    caret_ok(&s, main, true)?;
    println!("  it goes while the address bar has the keys and comes back with them");

    // The detached window: the caret goes there, and comes back when the panel docks again.
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    let s = run.wait_for("the detached window", WAIT, |s| {
        let w = &term(s)["window"];
        w["styled"] == true && w["hwnd"].as_i64().unwrap_or(0) != 0
    })?;
    if !ctx.hidden_desktop {
        check_park(&s)?;
    }
    let win = term(&s)["window"]["hwnd"].as_i64().unwrap_or(0);
    run.cmd(json!({"do": "term-focus"}))?;
    let s = caret_in(&mut run, "the caret in the detached window", win, |_| true)?;
    caret_ok(&s, win, true)?;
    caret_follows(&mut run, win, "ec", false)?;
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the panel docked again", WAIT, |s| {
        term(s)["docked"] == true && term(s)["window"].is_null()
    })?;
    run.cmd(json!({"do": "term-focus"}))?;
    let s = caret_in(&mut run, "the caret back in the window", main, |_| true)?;
    caret_ok(&s, main, true)?;
    println!("  it moves to the detached window and back");

    // The panel hides: the caret goes.
    run.key("ctrl+`")?;
    run.wait_for("no caret with the panel hidden", WAIT, |s| {
        term(s)["open"] == false && caret(s)["made"] == false
    })?;
    if system_caret_of(main).map(|c| c.0) != Some(0) {
        return Err("Windows still reports a caret with the panel hidden".into());
    }
    println!("  it goes when the panel hides");
    let s = run.state().ok_or("no state")?;
    println!(
        "  calls that failed and were made again: {}, carets Windows took away and made again: {}",
        caret(&s)["fails"],
        caret(&s)["lost"]
    );
    run.quit()
}
