//! Several windows (step 4 of the tab drag plan). The state describes one window (the first, until
//! `focus-window` names another) and lists every window's tabs under `windows`.
//!
//! - `window-tear-off`: a tab let go outside the window gets a window of its own; its page is not loaded again.
//! - `window-menu-move`: the tab menu's "Move to new window"; then that window closes and the first stays.
//! - `window-restore-two`: a quit, and a close of every window at once, bring both windows back.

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
    run.cmd(json!({"do": "close-window"}))?;
    let s = run.wait_for("the first window alone", WAIT, |s| {
        by_window(s).len() == 1 && alone(s, "t2")
    })?;
    check_park(&s)?;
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
