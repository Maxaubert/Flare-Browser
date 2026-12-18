//! Split view (docs/spec.md section 7), through the tab menu's rows. A pane's focus is given by the hook's
//! `pane-focus` (the engine's own focus event, which the parked, unfocusable window never raises) and a click in a
//! pane with no view by `pane-click`.
//!
//! - `split-open`: two views side by side, each at its pane box; the other tabs stay hidden.
//! - `split-focus`: the other pane takes the focus; the address field and a typed address act on it.
//! - `split-menu`: "Remove from split" and "Separate all" give one pane the whole area again.
//! - `split-close`: closing a pane gives the other the whole area.
//! - `split-restore`: a quit and a start bring the split back, both panes loaded and the rest asleep.
//! - `split-sleep`: a visible pane never sleeps, also not by "Sleep now"; the tab behind does.
//! - `split-pages`: the history page is a pane, a click in it focuses it, and an address typed there gives its
//!   pane to the new web tab.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::{WAIT, active, check, ids, open_tab, start, tabs, typed};
use crate::{Ctx, Run, check_park};

/// The menu's rows.
const SPLIT: i32 = 6;
const REMOVE: i32 = 7;
const SEPARATE: i32 = 8;
const SLEEP_NOW: i32 = 4;

const A: &str = "fb-e2e page a";
const B: &str = "fb-e2e page b";
const C: &str = "fb-e2e page c";

fn tab(s: &Value, id: &str) -> Value {
    tabs(s)
        .into_iter()
        .find(|t| t["id"] == id)
        .unwrap_or(Value::Null)
}

fn shown(s: &Value, id: &str) -> bool {
    tab(s, id)["probe"]["visible"] == true
}

/// The ids whose views are visible, in the sidebar's order.
fn visible(s: &Value) -> Vec<String> {
    ids(s).into_iter().filter(|id| shown(s, id)).collect()
}

fn panes(s: &Value) -> Vec<Value> {
    s["split"]["panes"].as_array().cloned().unwrap_or_default()
}

/// Every web pane's view is at the box the state names for it.
fn placed(s: &Value) -> bool {
    panes(s).iter().all(|p| {
        let probe = tab(s, p["id"].as_str().unwrap_or("?"))["probe"].clone();
        !p["page"].is_null() || probe["bounds"] == p["box"]
    })
}

/// The one view of `id` fills the page area and no split shows.
fn alone(s: &Value, id: &str) -> bool {
    s["split"].is_null()
        && visible(s) == [id]
        && active(s) == id
        && tab(s, id)["probe"]["bounds"] == s["ui"]["page_rect"]
}

fn menu(run: &mut Run, s: &Value, id: &str, item: i32) -> Result<(), String> {
    let index = ids(s)
        .iter()
        .position(|t| t == id)
        .ok_or_else(|| format!("no tab {id}"))?;
    run.cmd(json!({"do": "menu", "index": index}))?;
    run.cmd(json!({"do": "menu-pick", "item": item}))?;
    Ok(())
}

/// Pages a, b and c (t1, t2, t3), then "Split with current tab" on a: c left, a right, b behind.
fn split(ctx: &Ctx) -> Result<(Run, Value), String> {
    let mut run = start(ctx, "/page-a", A)?;
    open_tab(&mut run, ctx, "/page-b", B)?;
    let s = open_tab(&mut run, ctx, "/page-c", C)?;
    menu(&mut run, &s, "t1", SPLIT)?;
    let s = run.wait_for("two panes", WAIT, |s| {
        panes(s).len() == 2 && visible(s) == ["t3", "t1"] && placed(s)
    })?;
    Ok((run, s))
}

pub fn open(ctx: &Ctx) -> Result<(), String> {
    let (mut run, s) = split(ctx)?;
    check_park(&s)?;
    check(ids(&s) == ["t2", "t3", "t1"], "the rows stand together", &s)?;
    check(active(&s) == "t3", "the front tab stays in front", &s)?;
    let at = |i: usize| panes(&s)[i]["box"].clone();
    let n = |v: &Value, i: usize| v[i].as_i64().unwrap_or(-1);
    let (left, right) = (at(0), at(1));
    check(
        n(&left, 0) + n(&left, 2) < n(&right, 0) && n(&left, 1) == n(&right, 1),
        &format!("the panes are side by side ({left} and {right})"),
        &s,
    )?;
    let area = s["ui"]["page_rect"].clone();
    check(
        n(&left, 0) > n(&area, 0) && n(&right, 0) + n(&right, 2) < n(&area, 0) + n(&area, 2),
        "the panes leave room for the ring",
        &s,
    )?;
    run.quit()
}

pub fn focus(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = split(ctx)?;
    run.cmd(json!({"do": "pane-focus", "tab": "t1"}))?;
    let s = run.wait_for("the right pane in front", WAIT, |s| {
        active(s) == "t1"
            && s["title"] == A
            && s["ui"]["address"]
                .as_str()
                .is_some_and(|a| a.ends_with("/page-a"))
    })?;
    check(
        visible(&s) == ["t3", "t1"],
        "both views stay through a focus change",
        &s,
    )?;
    // The address field takes the keys: the pane stays, and the address goes to it.
    run.cmd(json!({"do": "address", "text": typed(ctx, "/page-b")}))?;
    let s = run.wait_for("page b in the right pane", WAIT, |s| {
        active(s) == "t1" && tab(s, "t1")["title"] == B
    })?;
    check(
        tab(&s, "t3")["title"] == C && visible(&s) == ["t3", "t1"],
        "the left pane is left alone",
        &s,
    )?;
    run.quit()
}

pub fn menu_rows(ctx: &Ctx) -> Result<(), String> {
    let (mut run, s) = split(ctx)?;
    menu(&mut run, &s, "t1", REMOVE)?;
    let s = run.wait_for("one pane again", WAIT, |s| alone(s, "t3"))?;
    menu(&mut run, &s, "t1", SPLIT)?;
    let s = run.wait_for("two panes again", WAIT, |s| panes(s).len() == 2)?;
    menu(&mut run, &s, "t1", SEPARATE)?;
    let s = run.wait_for("all separate", WAIT, |s| alone(s, "t3"))?;
    check(
        ids(&s) == ["t2", "t3", "t1"],
        "the tabs stay where they stood",
        &s,
    )?;
    run.quit()
}

pub fn close(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = split(ctx)?;
    // The pane that is not in front (t1, the third row).
    run.cmd(json!({"do": "close", "index": 2}))?;
    let s = run.wait_for("the front pane over the whole area", WAIT, |s| {
        tabs(s).len() == 2 && alone(s, "t3")
    })?;
    menu(&mut run, &s, "t2", SPLIT)?;
    run.wait_for("two panes again", WAIT, |s| {
        panes(s).len() == 2 && visible(s) == ["t3", "t2"]
    })?;
    // The pane in front.
    run.cmd(json!({"do": "close", "index": 0}))?;
    run.wait_for("the other pane over the whole area", WAIT, |s| {
        tabs(s).len() == 1 && alone(s, "t2")
    })?;
    run.quit()
}

pub fn restore(ctx: &Ctx) -> Result<(), String> {
    let (mut run, _) = split(ctx)?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    // The ids are new, in the saved order: b, c, a.
    let s = run.wait_for("the restored split", Duration::from_secs(45), |s| {
        panes(s).len() == 2
            && visible(s) == ["t2", "t3"]
            && placed(s)
            && tab(s, "t2")["title"] == C
            && tab(s, "t3")["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    check(active(&s) == "t2", "the same pane is in front", &s)?;
    check(
        tab(&s, "t3")["title"] == A,
        "the other pane is page a",
        &s,
    )?;
    check(
        tab(&s, "t1")["asleep"] == true,
        "the tab behind waits asleep",
        &s,
    )?;
    run.quit()
}

pub fn sleep(ctx: &Ctx) -> Result<(), String> {
    let flags: Vec<OsString> = [
        "--sleep-after-ms",
        "1500",
        "--discard-after-ms",
        "4000",
    ]
    .map(OsString::from)
    .to_vec();
    let url = format!("{}/page-a", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags, |_| Ok(()))?;
    run.wait_for("page a", Duration::from_secs(45), |s| s["title"] == A)?;
    open_tab(&mut run, ctx, "/page-b", B)?;
    let s = open_tab(&mut run, ctx, "/page-c", C)?;
    // a may sleep already: a split wakes it.
    menu(&mut run, &s, "t1", SPLIT)?;
    let s = run.wait_for("two panes", WAIT, |s| {
        panes(s).len() == 2 && visible(s) == ["t3", "t1"]
    })?;
    menu(&mut run, &s, "t1", SLEEP_NOW)?;
    let s = run.wait_for("the tab behind with no view", WAIT, |s| {
        tab(s, "t2")["sleep"] == "discarded"
    })?;
    check(
        ["t1", "t3"]
            .iter()
            .all(|id| tab(&s, id)["sleep"] == "awake" && shown(&s, id)),
        "a visible pane went to sleep",
        &s,
    )?;
    run.quit()
}

pub fn pages(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", A)?;
    let s = run.key("ctrl+h")?;
    let history = active(&s);
    run.cmd(json!({"do": "pick", "index": 0}))?;
    let s = run.wait_for("page a in front", WAIT, |s| {
        active(s) == "t1" && shown(s, "t1")
    })?;
    menu(&mut run, &s, &history, SPLIT)?;
    let s = run.wait_for("a page pane beside the web pane", WAIT, |s| {
        panes(s).len() == 2 && panes(s)[1]["page"] == "History" && placed(s)
    })?;
    check(
        visible(&s) == ["t1"] && active(&s) == "t1",
        "the web pane is shown and focused",
        &s,
    )?;
    let at = panes(&s)[1]["box"].clone();
    let n = |i: usize| at[i].as_i64().unwrap_or(0);
    run.cmd(json!({"do": "pane-click", "x": n(0) + n(2) / 2, "y": n(1) + n(3) / 2}))?;
    run.wait_for("the history pane in front", WAIT, |s| active(s) == history)?;
    run.cmd(json!({"do": "address", "text": typed(ctx, "/page-b")}))?;
    let s = run.wait_for("page b in the history pane's place", WAIT, |s| {
        s["title"] == B && panes(s).len() == 2 && visible(s).len() == 2 && placed(s)
    })?;
    check(
        !ids(&s).contains(&history) && panes(&s).iter().all(|p| p["page"].is_null()),
        "the history tab is gone and both panes are web pages",
        &s,
    )?;
    run.quit()
}
