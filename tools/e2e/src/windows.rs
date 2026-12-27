//! Several windows (step 4 of the tab drag plan). The state describes one window (the first, until
//! `focus-window` names another) and lists every window's tabs under `windows`.
//!
//! - `window-tear-off`: a tab let go outside the window gets a window of its own; its page is not loaded again.
//! - `window-menu-move`: the tab menu's "Move to new window"; then that window goes into full screen (square page
//!   corners, there only) and closes, and the first stays.
//! - `drag-between-windows`, `drag-between-windows-split`: a tab carried over the other window shows its place
//!   there (a gap in its sidebar, a preview on its page), and the release moves it without a reload; the window it
//!   leaves empty closes.
//! - `window-restore-two`: a quit, and a close of every window at once, bring both windows back.
//! - `standby-quit`: with two windows, a close asks for a waiting copy, and Quit or the switch off asks for none.
//! - `standby-wait`: "Stay ready after closing": the waiting copy, the start that takes it, and its end.

use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::{WAIT, active, check, ids, open_tab, start, tabs};
use crate::{Ctx, Run, check_park};

const A: &str = "fb-e2e page a";
const B: &str = "fb-e2e page b";
const NEW_WINDOW: i32 = 9;
const BOOT: Duration = Duration::from_secs(45);

/// Page a (t1) and page b (t2), b in front.
fn two_pages(ctx: &Ctx) -> Result<(Run, Value), String> {
    let mut run = start(ctx, "/page-a", A)?;
    let s = open_tab(&mut run, ctx, "/page-b", B)?;
    Ok((run, s))
}

/// The addresses of each window's tabs, sorted.
fn by_window(s: &Value) -> Vec<Vec<String>> {
    let mut all: Vec<Vec<String>> = s["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            w["tabs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|u| u.as_str().map(str::to_string))
                .collect()
        })
        .collect();
    all.sort();
    all
}

/// One window holds page a alone, the other page b alone.
fn apart(ctx: &Ctx, s: &Value) -> bool {
    by_window(s)
        == [
            vec![format!("{}/page-a", ctx.base)],
            vec![format!("{}/page-b", ctx.base)],
        ]
}

/// The state's window shows the one tab `id` over its whole page area.
fn alone(s: &Value, id: &str) -> bool {
    ids(s) == [id]
        && active(s) == id
        && tabs(s)[0]["probe"]["visible"] == true
        && tabs(s)[0]["probe"]["bounds"] == s["ui"]["page_rect"]
}

/// The new window holds t1, shown; the first keeps t2.
fn check_moved(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    let s = run.wait_for("t1 in a window of its own", BOOT, |s| {
        apart(ctx, s) && alone(s, "t2")
    })?;
    check_park(&s)?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    let s = run.wait_for("t1 shown in the new window", WAIT, |s| alone(s, "t1"))?;
    check(tabs(&s)[0]["title"] == A, "the page came along", &s)?;
    check(
        tabs(&s)[0]["loaded"].as_u64() == Some(1),
        "the page was not loaded again",
        &s,
    )?;
    check_park(&s)
}

pub fn tear_off(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = two_pages(ctx)?;
    run.cmd(json!({"do": "drag-start", "index": 0}))?;
    run.cmd(json!({"do": "drag-to", "x": -200, "y": 200}))?;
    run.wait_for("the carry is outside", WAIT, |s| {
        s["drag"]["over"] == "outside" && s["drag"]["preview"]["visible"] != true
    })?;
    run.cmd(json!({"do": "drag-drop"}))?;
    check_moved(ctx, &mut run)?;
    run.quit()
}

pub fn menu_move(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = two_pages(ctx)?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": NEW_WINDOW}))?;
    check_moved(ctx, &mut run)?;
    let round = |s: &Value| !tabs(s)[0]["region"].is_null();
    run.wait_for("a rounded page in the new window", WAIT, round)?;
    run.key("f11")?;
    run.wait_for("a square page in full screen", WAIT, |s| {
        s["full"]["bars_hidden"] == true && !round(s)
    })?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    run.wait_for("the first window's page still rounded", WAIT, |s| {
        alone(s, "t2") && round(s)
    })?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.cmd(json!({"do": "close-window"}))?;
    let s = run.wait_for("the first window alone", WAIT, |s| {
        by_window(s).len() == 1 && alone(s, "t2") && round(s)
    })?;
    check_park(&s)?;
    run.quit()
}

/// Tab t1 in a window of its own, t2 in the first one, the state describing the new window (place 1).
pub(crate) fn two_apart(ctx: &Ctx) -> Result<Run, String> {
    let (mut run, _) = two_pages(ctx)?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": NEW_WINDOW}))?;
    run.wait_for("two windows", BOOT, |s| apart(ctx, s))?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.wait_for("t1 shown in the new window", WAIT, |s| alone(s, "t1"))?;
    Ok(run)
}

/// Carries t1 to `(x, y)` of the first window, which then shows the carry, and lets go.
fn carry_into_first(run: &mut Run, x: i32, y: i32, over: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "drag-start", "index": 0}))?;
    run.cmd(json!({"do": "drag-to", "x": x, "y": y, "window": 0}))?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let held = run.wait_for("the carry over the first window", WAIT, |s| {
        s["drag"]["incoming"] == true && s["drag"]["over"] == over
    })?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.cmd(json!({"do": "drag-drop"}))?;
    Ok(held)
}

pub fn between_windows(ctx: &Ctx) -> Result<(), String> {
    let mut run = two_apart(ctx)?;
    // The upper half of its first row (the rows start under the 36 px top row): it lands in front of that tab.
    carry_into_first(&mut run, 20, 44, "sidebar")?;
    let s = run.wait_for("one window with both tabs", BOOT, |s| {
        by_window(s).len() == 1 && ids(s).len() == 2 && active(s) == "t1"
    })?;
    check(ids(&s) == ["t1", "t2"], "it landed where the gap was", &s)?;
    // Only the moved tab's count says anything: t2's counts its first blank page too, when that ended in time.
    check(
        tabs(&s)[0]["loaded"].as_u64() == Some(1),
        "not loaded again",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

pub fn between_windows_split(ctx: &Ctx) -> Result<(), String> {
    let mut run = two_apart(ctx)?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let s = run.wait_for("the first window", WAIT, |s| alone(s, "t2"))?;
    let page = |i: usize| s["ui"]["page_rect"][i].as_i64().unwrap_or(0);
    let (x, y) = (page(0) + page(2) * 9 / 10, page(1) + page(3) / 2);
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.wait_for("the new window", WAIT, |s| alone(s, "t1"))?;
    let held = carry_into_first(&mut run, x as i32, y as i32, "page")?;
    let s = run.wait_for("a split in the one window", BOOT, |s| {
        by_window(s).len() == 1 && s["split"]["panes"].as_array().is_some_and(|p| p.len() == 2)
    })?;
    let right = s["split"]["panes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["id"] == "t1");
    check(
        right.is_some_and(|p| p["box"] == held["drag"]["box"]),
        "the preview was the pane",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `standby-wait`: the copy that waits after closing (docs/spec.md, section 7) has no window, opens no page and
/// saves nothing; a start hands over to it and both windows are back with the link; `--end-standby` ends it.
pub fn standby(ctx: &Ctx) -> Result<(), String> {
    let flag = [std::ffi::OsString::from("--standby")];
    let (mut run, _) = two_pages(ctx)?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": NEW_WINDOW}))?;
    run.wait_for("two windows", BOOT, |s| apart(ctx, s))?;
    // One with a window does not end for the setup program.
    let code = run.second_launch_with(ctx, &["--end-standby"])?;
    check(
        code == Some(1),
        "a browser with a window stays",
        &json!(code),
    )?;
    run.quit()?;
    let profile = run.take_profile()?;
    let saved = |p: &std::path::Path| {
        let read = |n: &str| std::fs::read(p.join(n)).unwrap_or_default();
        (read("session.json"), read("window.json"))
    };
    let before = saved(profile.path());
    let mut run = Run::start_on(ctx, "", &flag, profile)?;
    run.wait_for("a copy that waits", BOOT, |s| {
        s["standby"] == true && s["controllers"] == 1
    })?;
    // Longer than a save takes to be written.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let s = run.state().ok_or("no state")?;
    check(
        s["window_visible"] == false && s["controllers"] == 1,
        "no window, and one empty view",
        &s,
    )?;
    check(saved(run.profile()) == before, "nothing was saved", &s)?;
    let link = format!("{}/page-c", ctx.base);
    let code = run.second_launch_with(ctx, &["--open-url", &link])?;
    check(code == Some(0), "the start was handed over", &json!(code))?;
    let s = run.wait_for("the window with the link", BOOT, |s| {
        s["standby"] == false
            && s["window_visible"] == true
            && s["windows"].as_array().is_some_and(|w| w.len() == 2)
            && s.to_string().contains(&link)
    })?;
    check_park(&s)?;
    run.quit()?;
    let profile = run.take_profile()?;
    let before = saved(profile.path());
    let mut run = Run::start_on(ctx, "", &flag, profile)?;
    run.wait_for("it waits again", BOOT, |s| s["standby"] == true)?;
    let code = run.second_launch_with(ctx, &["--end-standby"])?;
    check(
        code == Some(0),
        "the setup program's flag ends it",
        &json!(code),
    )?;
    run.ended()?;
    check(
        saved(run.profile()) == before,
        "it saved nothing",
        &json!(null),
    )
}

/// `standby-quit`. Under `--e2e` no copy starts, the log says when one would.
pub fn standby_quit(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = two_pages(ctx)?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": NEW_WINDOW}))?;
    run.wait_for("two windows", BOOT, |s| apart(ctx, s))?;
    let mut seen = 0;
    // The switch before the close (it is off at first), how the run ends, and whether a copy is wanted after it.
    for (flip, end, wanted) in [
        (true, "close-all-windows", true),
        (false, "quit-for-real", false),
        (true, "close-all-windows", false),
    ] {
        if flip {
            let was = run.state().ok_or("no state")?["settings"]["stay_ready"] == true;
            run.cmd(json!({"do": "stay-ready"}))?;
            run.wait_for("the switch", WAIT, |s| s["settings"]["stay_ready"] == !was)?;
        }
        // The app may end before its answer is read.
        let _ = run.cmd(json!({"do": end}));
        run.ended()?;
        let log = fb_win::paths::log_dir(run.profile()).join("fb.log");
        let log = std::fs::read_to_string(log).map_err(|e| e.to_string())?;
        let now = log.matches("a copy waits after it").count();
        let what = format!("{end}: a copy after it is {}", now > seen);
        check((now > seen) == wanted, &what, &json!(null))?;
        seen = now;
        let profile = run.take_profile()?;
        run = Run::start_on(ctx, "", &[], profile)?;
        let s = run.wait_for("both windows back", BOOT, |s| apart(ctx, s))?;
        check_park(&s)?;
    }
    run.quit()
}

pub fn restore_two(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = two_pages(ctx)?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": NEW_WINDOW}))?;
    run.wait_for("two windows", BOOT, |s| apart(ctx, s))?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("both windows back", BOOT, |s| apart(ctx, s))?;
    check_park(&s)?;
    // Every window told to close at once: both are kept. The app may end before its answer is read.
    let _ = run.cmd(json!({"do": "close-all-windows"}));
    run.ended()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("both windows back again", BOOT, |s| apart(ctx, s))?;
    check_park(&s)?;
    run.quit()
}
