//! `newtab-preload`: a new tab page is made ahead, hidden, and Ctrl+T gives it a tab; another is made after.
//! `newtab-time` (by name only) measures a new tab, from the moment the app handles Ctrl+T (its log's `new tab key`) to
//! the page on the screen. It asks nothing of the app a build without the preload lacks, so the same runner measures an
//! older exe (`--exe`); one without that log line is timed from the runner's command, up to 50 ms earlier.
//!
//! `newtab-time` environment: `FB_NT_RUNS` (9, about a minute), `FB_NT_WALL` (a wallpaper's id, such as `aurora`),
//! `FB_NT_ADDRESS` (new tabs at the person's own address: a whole one, or a page of the test server such as
//! `/slow-picture`; not `/green`, which the first tab shows; a slow one takes up to 4.5 s a new tab), `FB_NT_REST`
//! (`1`: then memory and CPU at rest too, about a minute more). `FB_E2E_NO_AHEAD=1` (any scenario) starts the app without
//! the blank view made ahead for `FB_NT_ADDRESS`: run once with it and once without, and compare.
//!
//! `newtab-own-ahead`: that blank view asks the person's address for nothing until Ctrl+T, then for one page; the old
//! page stays up while a slow site answers, and Back has nowhere to go.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::newtab_smooth::{area, read_log};
use crate::newtab_url::os_type;
use crate::{Ctx, Run, frames};

const GREEN: [u8; 3] = [0x1f, 0xa0, 0x40];

/// The same as `newtab-smooth`'s: under this share of odd samples a frame is empty.
const FLAT: f64 = 0.004;

fn flags() -> [OsString; 2] {
    [
        OsString::from("--e2e-web-ntp"),
        OsString::from("--e2e-motion"),
    ]
}

/// The first page is up, alone.
fn start(ctx: &Ctx, prepare: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<Run, String> {
    let url = format!("{}/green", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags(), prepare)?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    std::thread::sleep(Duration::from_secs(3));
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["tabs"].as_array().is_some_and(|t| t.len() > 1) {
        run.key("ctrl+w")?;
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(run)
}

fn tabs(s: &Value) -> usize {
    s["tabs"].as_array().map_or(0, Vec::len)
}

fn spare(run: &mut Run, other_than: &str) -> Result<String, String> {
    let s = run.wait_for("a new tab page made ahead", Duration::from_secs(30), |s| {
        s["spare"]["ready"] == true && s["spare"]["id"] != other_than
    })?;
    if s["spare"]["visible"] != false {
        return Err(format!("the spare shows: {}", s["spare"]));
    }
    Ok(s["spare"]["id"].as_str().unwrap_or_default().to_string())
}

/// How long the site of `newtab-own-ahead` takes to answer.
const SITE_MS: u64 = 1_000;

pub fn own_ahead(ctx: &Ctx) -> Result<(), String> {
    let path = format!("/late?ms={SITE_MS}&own-ahead");
    let address = format!("{}{path}", ctx.base);
    let mut run = start(ctx, |p| crate::tab_perf::own_address(p, &address))?;
    let mut last = spare(&mut run, "")?;
    // What a hidden page would have asked for by now.
    std::thread::sleep(Duration::from_secs(1));
    let before = crate::server::hits(&path);
    if before != 0 {
        return Err(format!(
            "the address was asked {before} times before Ctrl+T"
        ));
    }
    let rec = frames::Recorder::start(run.hwnd()?, area(&mut run)?, GREEN);
    std::thread::sleep(Duration::from_millis(300));
    for n in 1..=3 {
        run.key("ctrl+t")?;
        let s = run.wait_for(
            "the address in the view made ahead",
            Duration::from_secs(20),
            |s| {
                s["active"] == last.as_str()
                    && s["loading"] != true
                    && crate::tabs::front_title(s, crate::server::LATE_TITLE)
            },
        )?;
        let asked = crate::server::hits(&path);
        if asked != n || s["bar"]["can_back"] == true || tabs(&s) != n + 1 {
            return Err(format!(
                "after new tab {n}: {asked} requests, Back {}, {} tabs",
                s["bar"]["can_back"],
                tabs(&s)
            ));
        }
        if s["ui"]["address"] != "" || s["ui"]["address_focused"] != true {
            return Err(format!("the address field: {}", s["ui"]));
        }
        std::thread::sleep(Duration::from_millis(500));
        last = spare(&mut run, &last)?;
    }
    let seen = rec.finish()?;
    // The first page is one green all over: flat, but not empty.
    let bare = (seen.iter())
        .filter(|f| f.detail < FLAT && f.page_share < 0.5)
        .count();
    println!("{} frames, {bare} empty", seen.len());
    run.quit()?;
    if bare > 0 {
        return Err(format!("{bare} of {} frames were empty", seen.len()));
    }
    Ok(())
}

/// How its document came to be, and what it is now.
const BORN: &str = "(function(){var v=performance.getEntriesByType('visibility-state');\
return {seen:v.map(function(e){return e.name}),now:document.visibilityState,live:document.documentElement.classList.contains('live')}})()";

pub fn preload(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, |_| Ok(()))?;
    let first = spare(&mut run, "")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    if tabs(&s) != 1 || s["controllers"] != 2 {
        return Err(format!(
            "the spare must be one view more and no tab: {} tabs, {} views",
            tabs(&s),
            s["controllers"]
        ));
    }
    let front = area(&mut run)?;
    run.key("ctrl+t")?;
    let s = run.wait_for("the spare in front", Duration::from_secs(10), |s| {
        s["active"] == first.as_str()
    })?;
    if tabs(&s) != 2 {
        return Err(format!("{} tabs after Ctrl+T", tabs(&s)));
    }
    std::thread::sleep(Duration::from_millis(500));
    let at = area(&mut run)?;
    if (at.x, at.y, at.w, at.h) != (front.x, front.y, front.w, front.h) {
        return Err(format!("the new tab page is not in its place: {at:?}"));
    }
    let born: Value = run.script(false, BORN)?;
    let seen: Vec<&str> = born["seen"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // It stood hidden before its tab showed it.
    let stood = seen.ends_with(&["hidden", "visible"]);
    if !stood || born["now"] != "visible" || born["live"] != true {
        return Err(format!(
            "not a page that stood hidden and now shows: {born}"
        ));
    }
    // Typing right after Ctrl+T goes to the empty address field.
    run.cmd(json!({"do": "type-here", "text": "abc"}))?;
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["ui"]["address"] != "abc" || s["ui"]["address_focused"] != true {
        return Err(format!("typing went elsewhere: {}", s["ui"]));
    }
    run.key("esc")?;
    // Another is made, and the next tab takes that one.
    let second = spare(&mut run, &first)?;
    run.key("ctrl+t")?;
    run.wait_for("the next spare in front", Duration::from_secs(10), |s| {
        s["active"] == second.as_str()
    })?;
    // Closed tabs and the quit leave nothing behind.
    spare(&mut run, &second)?;
    run.key("ctrl+w")?;
    run.key("ctrl+w")?;
    std::thread::sleep(Duration::from_secs(2));
    let s = run.cmd(json!({"do": "noop"}))?;
    if tabs(&s) != 1 || s["controllers"] != 2 {
        return Err(format!(
            "after the closes: {} tabs, {} views",
            tabs(&s),
            s["controllers"]
        ));
    }
    run.quit()
}

/// The real keyboard focus (a hidden desktop): a page made ahead never takes it, and what is typed right after
/// Ctrl+T lands in the address field.
pub fn focus(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/green", ctx.base);
    let mut flags = flags().to_vec();
    flags.push(OsString::from("--e2e-focus"));
    let mut run = Run::start_with(ctx, &url, &flags, |_| Ok(()))?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    let before = run.cmd(json!({"do": "noop"}))?["keys_class"].clone();
    let first = spare(&mut run, "")?;
    let after = run.cmd(json!({"do": "noop"}))?["keys_class"].clone();
    println!("  the keys before the spare: {before}, after: {after}");
    if before != after {
        return Err(format!("the spare moved the keys: {before} to {after}"));
    }
    run.key("ctrl+t")?;
    os_type(&mut run, "ab")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["active"] != first.as_str() || s["ui"]["address"] != "ab" {
        return Err(format!(
            "typing after Ctrl+T: active {}, {}",
            s["active"], s["ui"]
        ));
    }
    let page: Value = run.script(false, "document.hasFocus()")?;
    if page != false {
        return Err("the new tab's page has the keys".into());
    }
    run.quit()
}

/// The processes' CPU seconds so far.
fn cpu_seconds(pids: &[u32]) -> Result<f64, String> {
    let ids = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let out = std::process::Command::new("pwsh")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {ids} -ErrorAction SilentlyContinue | Measure-Object -Sum CPU).Sum.ToString([cultureinfo]::InvariantCulture)"),
        ])
        .output()
        .map_err(|e| format!("pwsh: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim()
        .parse()
        .map_err(|e| format!("CPU time {text:?}: {e}"))
}

fn wall(profile: &Path) -> std::io::Result<()> {
    crate::tab_perf::prepare(profile)?;
    if let Ok(kind) = std::env::var("FB_NT_WALL") {
        std::fs::write(
            profile.join("newtab-page.json"),
            json!({"wall": {"kind": kind}}).to_string(),
        )?;
    }
    Ok(())
}

/// The numbers after `key` in the log's lines that hold `what`, in order of size.
fn numbers(log: &str, what: &str, key: &str) -> Vec<u64> {
    let mut all: Vec<u64> = log
        .lines()
        .filter(|l| l.contains(what))
        .filter_map(|l| l.split_once(key)?.1.split_whitespace().next()?.parse().ok())
        .collect();
    all.sort_unstable();
    all
}

/// Prints the median, least and most of `sorted`.
fn spread(what: &str, sorted: &[u64]) {
    if let (Some(least), Some(most)) = (sorted.first(), sorted.last()) {
        let median = sorted[sorted.len() / 2];
        println!("{what}: median {median} ms, least {least}, most {most}");
    }
}

/// Our own page is recorded this long after Ctrl+T (ms).
const OURS_MS: u64 = 1500;

/// The longest a new tab at the person's address is recorded (ms): the app shows it after 4 s as it is (`HOLD_MS` in
/// `hold.rs`).
const OWN_MS: u64 = 4500;

/// Waits until the new tab at the person's address, opened at `from` (wall clock, ms), took its place, by the app's
/// log, and a moment more for its frames; [`OWN_MS`] at most.
fn own_shown(run: &Run, from: u64) {
    while frames::wall_ms().saturating_sub(from) < OWN_MS {
        if frames::logged_at(&read_log(run), "new tab shown (", from).is_some() {
            std::thread::sleep(Duration::from_millis(300));
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn time(ctx: &Ctx) -> Result<(), String> {
    let runs: usize = std::env::var("FB_NT_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(9);
    let own = std::env::var("FB_NT_ADDRESS").ok().map(|a| {
        if a.starts_with('/') {
            format!("{}{a}", ctx.base)
        } else {
            a
        }
    });
    println!("new tabs at {}", own.as_deref().unwrap_or("our own page"));
    let mut run = start(ctx, |p| {
        wall(p)?;
        own.as_deref()
            .map_or(Ok(()), |a| crate::tab_perf::own_address(p, a))
    })?;
    let (mut times, mut unmarked, mut missed) = (Vec::new(), 0, 0);
    let mut back = 0;
    for i in 0..runs {
        std::thread::sleep(Duration::from_secs(3));
        let a = area(&mut run)?;
        let rec = frames::Recorder::start(run.hwnd()?, a, GREEN);
        std::thread::sleep(Duration::from_millis(200));
        let from = frames::wall_ms();
        run.key("ctrl+t")?;
        if own.is_some() {
            own_shown(&run, from);
        } else {
            std::thread::sleep(Duration::from_millis(OURS_MS));
        }
        let frames = rec.finish()?;
        let painted = frames
            .iter()
            .find(|f| f.ms >= from && f.page_share < 0.05 && f.detail >= FLAT);
        if let Some(painted) = painted {
            // The app looks for the runner's commands every 50 ms: that wait is not the new tab's.
            let handled = frames::logged_at(&read_log(&run), "new tab key", from);
            unmarked += usize::from(handled.is_none());
            times.push(painted.ms.saturating_sub(handled.unwrap_or(from)));
        } else {
            missed += 1;
        }
        if i == 0 && own.is_none() {
            let wall = run.script(false, "window.__ntp?window.__ntp.report().kind:null")?;
            println!("the wallpaper: {wall}");
        }
        if own.is_some() {
            let s = run.cmd(json!({"do": "noop"}))?;
            back += usize::from(s["bar"]["can_back"] == true);
        }
        run.key("ctrl+w")?;
    }
    println!("ms from Ctrl+T to the page on screen: {times:?}");
    if missed > 0 {
        println!(
            "{missed} of {runs} new tabs showed nothing while they were recorded: not in the numbers"
        );
    }
    if unmarked > 0 {
        println!("{unmarked} of them from the runner's command: no \"new tab key\" in the log");
    }
    times.sort_unstable();
    spread("Ctrl+T to the page on screen", &times);
    if std::env::var("FB_NT_REST").is_ok_and(|v| v == "1") {
        at_rest(&run)?;
    }
    let log = run.profile().join("logs").join("fb.log");
    run.quit()?;
    let text = std::fs::read_to_string(&log).map_err(|e| format!("the log: {e}"))?;
    spread(
        "of it the app's own work (handler)",
        &numbers(&text, "action=new-tab", " handler="),
    );
    spread(
        "of it the wait for the page, unseen",
        &numbers(&text, "new tab shown (", " after_ms="),
    );
    if own.is_some() {
        let ahead = |word: &str| {
            text.lines()
                .filter(|l| l.contains("action=new-tab") && l.contains(word))
                .count()
        };
        println!(
            "a blank view made ahead: used by {} new tabs, not there for {}; Back was on in {back} of {runs}",
            ahead("made_ahead=yes-blank"),
            ahead("made_ahead=no-blank")
        );
    }
    crate::tab_perf::report(&text);
    // How long each new page waited unseen before it took its place, and why it did (`hold.rs`).
    for line in text.lines().filter(|l| l.contains("new tab shown (")) {
        if let Some(at) = line.find("new tab shown (") {
            println!("  {}", &line[at..]);
        }
    }
    // A web page may be slow now and then; our own page may not.
    if missed > 0 && (own.is_none() || times.is_empty()) {
        return Err(format!(
            "the new tab page never showed in {missed} of {runs} new tabs"
        ));
    }
    Ok(())
}

/// Memory and CPU at rest, a web page in front.
fn at_rest(run: &Run) -> Result<(), String> {
    std::thread::sleep(Duration::from_secs(20));
    // The median of five looks, two seconds apart.
    let (mut ws, mut commit) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        let job = run.job.as_ref().ok_or("no job")?;
        let mem = fb_win::mem::of_job(job).map_err(|e| format!("the memory: {e}"))?;
        ws.push(mem.private_ws());
        commit.push(mem.procs.iter().map(|p| p.private_commit).sum::<u64>());
        std::thread::sleep(Duration::from_secs(2));
    }
    ws.sort_unstable();
    commit.sort_unstable();
    let pids = run.job_pids()?;
    let before = cpu_seconds(&pids)?;
    std::thread::sleep(Duration::from_secs(30));
    let used = cpu_seconds(&pids)? - before;
    println!(
        "at rest: {} processes, private working set {:.1} MB, private commit {:.1} MB, CPU {:.2} s in 30 s",
        pids.len(),
        ws[2] as f64 / 1048576.0,
        commit[2] as f64 / 1048576.0,
        used
    );
    Ok(())
}
