//! The tab sleeping and RAM scenarios (PR 10, spec section 10). Short times come from the app's e2e flags
//! (`--sleep-after-ms`, `--discard-after-ms`); memory is the private working set of the processes in the runner's job
//! (`fb_win::mem`), found by job and PID only.
//!
//! - `sleep-levels`: a tab behind the front one is suspended (level 1: the engine says so, and its memory target is
//!   Low), then its view is closed (level 2: no controller), and a click brings back the same address at the same
//!   scroll position.
//! - `sleep-download`: a tab with a download under way never sleeps; once the download is cancelled it does.
//! - `sleep-ram`: ten tabs that each hold a known amount of memory, each on a site of its own; the menu's "Sleep
//!   now" on the nine behind the front one closes their views, and the job's private working set drops by most of
//!   what they held.

use std::ffi::OsString;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title, tabs, typed};
use crate::{Ctx, Run, check_park};

/// The memory each `sleep-ram` page holds, in MiB.
const HEAVY_MB: u64 = 24;
/// The tabs `sleep-ram` opens.
const RAM_TABS: usize = 10;

fn flags(sleep_ms: u64, discard_ms: u64) -> Vec<OsString> {
    vec![
        "--sleep-after-ms".into(),
        sleep_ms.to_string().into(),
        "--discard-after-ms".into(),
        discard_ms.to_string().into(),
    ]
}

/// The tab at `i` in the state.
fn tab(s: &Value, i: usize) -> Value {
    tabs(s).get(i).cloned().unwrap_or(Value::Null)
}

/// Opens a new tab in front at `url` (Ctrl+T, the address, Enter) and waits until its title is `title`.
fn open_url(run: &mut Run, url: &str, title: &str) -> Result<Value, String> {
    let before = run.state().map(|s| tabs(&s).len()).unwrap_or(0);
    let s = run.key("ctrl+t")?;
    check(tabs(&s).len() == before + 1, "Ctrl+T opened no tab", &s)?;
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for(&format!("the tab {title}"), WAIT, |s| front_title(s, title))
}

/// `sleep-levels`.
pub fn levels(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/tall", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags(1500, 6000), |_| Ok(()))?;
    let s = run.wait_for("the tall page", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e tall")
    })?;
    check_park(&s)?;
    check(
        s["sleep"]["suspend_after_ms"] == 1500 && s["sleep"]["discard_after_ms"] == 6000,
        "the e2e's sleep times are not in use",
        &s,
    )?;
    let y = run.script(
        false,
        "window.scrollTo(0, 1234); Math.round(window.scrollY)",
    )?;
    check(y == json!(1234), &format!("the page scrolled to {y}"), &s)?;
    open_url(&mut run, &typed(ctx, "/page-a"), "fb-e2e page a")?;
    // Level 1: the engine says the page behind is suspended, and its memory target is Low.
    let s = run.wait_for("the tab behind suspended", WAIT, |s| {
        let t = tab(s, 0);
        t["sleep"] == "suspended" && t["probe"]["suspended"] == true
    })?;
    check(
        tab(&s, 0)["probe"]["memory_low"] == true,
        "the suspended tab's memory target is not Low",
        &s,
    )?;
    check(
        tab(&s, 1)["probe"]["memory_low"] == false && tab(&s, 1)["sleep"] == "awake",
        "the front tab is not awake at the normal target",
        &s,
    )?;
    check(s["controllers"] == 2, "level 1 must keep the view", &s)?;
    println!("  level 1: suspended by the engine, memory target Low");
    // Level 2: the view is closed.
    let s = run.wait_for("the tab behind with no view", WAIT, |s| {
        let t = tab(s, 0);
        t["sleep"] == "discarded" && t["probe"].is_null() && s["controllers"] == 1
    })?;
    check(
        tab(&s, 0)["url"].as_str() == Some(url.as_str()),
        &format!("the sleeping tab keeps {url}, not {}", tab(&s, 0)["url"]),
        &s,
    )?;
    check(
        tab(&s, 0)["title"] == "fb-e2e tall",
        "the sleeping tab keeps its title",
        &s,
    )?;
    println!("  level 2: its view is closed, its address and title kept");
    // A click brings it back at the same address and scroll position.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    let s = run.wait_for("the woken tab", WAIT, |s| {
        front_title(s, "fb-e2e tall") && tab(s, 0)["sleep"] == "awake"
    })?;
    check(
        s["url"].as_str() == Some(url.as_str()),
        &format!("the woken tab is at {}", s["url"]),
        &s,
    )?;
    run.script_until(
        false,
        "the scroll position back",
        "Math.round(window.scrollY)",
        Duration::from_secs(10),
        |v| *v == json!(1234),
    )?;
    println!("  woken at the same address and scroll position");
    run.quit()
}

/// `sleep-download`.
pub fn download(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_with(
        ctx,
        &format!("{}/boot", ctx.base),
        &flags(1000, 2500),
        |_| Ok(()),
    )?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e boot")
    })?;
    run.cmd(json!({"do": "address", "text": typed(ctx, "/slow.bin")}))?;
    run.wait_for("the slow download running", WAIT, |s| {
        s["downloads"]["items"][0]["state"] == "running"
    })?;
    open_url(&mut run, &typed(ctx, "/page-a"), "fb-e2e page a")?;
    // Well past both times: the tab with the download stays awake, and says why.
    std::thread::sleep(Duration::from_secs(6));
    let s = run.state().ok_or("no state")?;
    check(
        tab(&s, 0)["sleep"] == "awake" && tab(&s, 0)["guard"] == "download",
        &format!(
            "the downloading tab sleeps ({}, guard {})",
            tab(&s, 0)["sleep"],
            tab(&s, 0)["guard"]
        ),
        &s,
    )?;
    check(
        s["downloads"]["items"][0]["state"] == "running",
        "the download stopped",
        &s,
    )?;
    println!("  a tab with a download under way stays awake");
    run.cmd(json!({"do": "download-cancel", "index": 0}))?;
    run.wait_for("the tab asleep once the download ended", WAIT, |s| {
        tab(s, 0)["sleep"] != "awake"
    })?;
    println!("  it sleeps once the download is cancelled");
    run.quit()
}

/// The memory of every process in the run's job, in bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ram {
    /// Private working set: what Task Manager shows, but Windows may trim it to the page file at any time.
    pub ws: u64,
    /// Private commit: all the memory the processes wrote to, in RAM or trimmed. The checks use this.
    pub commit: u64,
}

/// The memory of every process in the run's job once two looks 1 s apart agree within 3 % on private commit (or
/// after `within`). A process that ends between the job's list and the look is looked at again (10 tries).
pub(crate) fn settled_ram(run: &Run, within: Duration) -> Result<Ram, String> {
    let t0 = Instant::now();
    let mut last: Option<Ram> = None;
    loop {
        let mut look = None;
        for _ in 0..10 {
            let pids = run.job_pids()?;
            let m = fb_win::mem::of_pids(&pids).map_err(|e| format!("the job's memory: {e}"))?;
            if m.gone == 0 {
                look = Some(m);
                break;
            }
        }
        let m = look.ok_or("the job's processes kept ending while they were looked at")?;
        let now = Ram {
            ws: m.private_ws(),
            commit: m.private_commit(),
        };
        if let Some(prev) = last {
            let diff = (now.commit as f64 - prev.commit as f64).abs();
            if diff <= prev.commit as f64 * 0.03 || t0.elapsed() >= within {
                return Ok(now);
            }
        }
        last = Some(now);
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// `sleep-ram`.
pub fn ram(ctx: &Ctx) -> Result<(), String> {
    // Each tab on a site of its own (the runner's 127.0.0.1, then 127.0.0.3 to .11; .2 is the ad host): a
    // renderer process each, as the web has.
    let mut bases = vec![ctx.base.clone()];
    for n in 3..=11 {
        bases.push(
            crate::server::start_on(&format!("127.0.0.{n}"))
                .map_err(|e| format!("the server on 127.0.0.{n}: {e}"))?,
        );
    }
    let page = |b: &str| format!("{b}/heavy?mb={HEAVY_MB}");
    // No sleeping on its own: only the menu's "Sleep now" (one hour before level 1).
    let mut run = Run::start_with(ctx, &page(&bases[0]), &flags(3_600_000, 3_600_000), |_| {
        Ok(())
    })?;
    let s = run.wait_for("the first heavy page", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e heavy ready")
    })?;
    check_park(&s)?;
    for b in &bases[1..RAM_TABS] {
        open_url(&mut run, &page(b), "fb-e2e heavy ready")?;
    }
    let pids_awake = run.job_pids()?.len();
    let awake = settled_ram(&run, Duration::from_secs(20))?;
    // Every tab behind the front one sleeps now (the menu's row 4).
    for i in 0..RAM_TABS - 1 {
        run.cmd(json!({"do": "menu", "index": i}))?;
        run.cmd(json!({"do": "menu-pick", "item": 4}))?;
    }
    let s = run.wait_for("nine tabs with no view", WAIT, |s| {
        s["controllers"] == 1 && (0..RAM_TABS - 1).all(|i| tab(s, i)["sleep"] == "discarded")
    })?;
    check(
        tab(&s, RAM_TABS - 1)["sleep"] == "awake",
        "the front tab must stay awake",
        &s,
    )?;
    // The renderers of the closed views end a moment later.
    let t0 = Instant::now();
    while run.job_pids()?.len() + (RAM_TABS - 1) > pids_awake && t0.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(200));
    }
    let asleep = settled_ram(&run, Duration::from_secs(20))?;
    let pids_asleep = run.job_pids()?.len();
    let mib = fb_win::mem::mib;
    println!(
        "  {RAM_TABS} tabs of {HEAVY_MB} MiB each: {} MiB awake ({} MiB private commit, {pids_awake} processes), \
{} MiB with 9 asleep ({} MiB private commit, {pids_asleep} processes)",
        mib(awake.ws),
        mib(awake.commit),
        mib(asleep.ws),
        mib(asleep.commit),
    );
    check(
        pids_asleep + (RAM_TABS - 1) <= pids_awake,
        &format!(
            "the nine renderers did not end: {pids_awake} processes awake, {pids_asleep} asleep"
        ),
        &s,
    )?;
    // The nine pages wrote 9 x 24 MiB of their own: at least half of that must be gone. Private commit, not the
    // working set: Windows may trim a page's memory to the page file (a CI runner does), and a trimmed page still
    // holds it, so the working set would not show what the pages cost.
    let held = (RAM_TABS as u64 - 1) * HEAVY_MB * 1024 * 1024;
    check(
        awake.commit >= held && asleep.commit + held / 2 <= awake.commit,
        &format!(
            "RAM did not drop enough: {} MiB private commit awake, {} MiB asleep (the sleeping pages held {} MiB)",
            mib(awake.commit),
            mib(asleep.commit),
            mib(held)
        ),
        &s,
    )?;
    run.quit()
}
