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

fn term(s: &Value) -> &Value {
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
fn screen(s: &Value) -> Vec<String> {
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
fn has_row(s: &Value, text: &str) -> bool {
    screen(s).iter().any(|r| r.trim() == text)
}

/// The panel has a tab whose shell started and drew something.
fn shell_ready(s: &Value) -> bool {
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
fn start(ctx: &Ctx) -> Result<Run, String> {
    let mut run = Run::start(ctx, &format!("{}/boot", ctx.base))?;
    let s = run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    Ok(run)
}

/// Ctrl+` through the app's key handler, then the first prompt.
fn open(run: &mut Run) -> Result<Value, String> {
    run.key("ctrl+`")?;
    let s = run.wait_for("the terminal's first prompt", SHELL_WAIT, shell_ready)?;
    if term(&s)["open"] != true {
        return Err(format!("the panel is not open: {}", term(&s)));
    }
    Ok(s)
}

/// Types `line` and Enter into the window that holds the keys (real Slint key events), and waits for a row that
/// reads exactly `want`.
fn run_line(run: &mut Run, line: &str, want: &str) -> Result<Value, String> {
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
    // Hidden, the timer slows down; opened again it is fast and the shell still answers.
    run.wait_for("the hidden panel's slow timer", WAIT, |s| {
        term(s)["tick_ms"] == 500
    })?;
    std::thread::sleep(Duration::from_millis(1200));
    run.key("ctrl+`")?;
    run.wait_for("the panel open again", WAIT, |s| {
        term(s)["open"] == true && term(s)["tick_ms"] == 16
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
    run.quit()
}
