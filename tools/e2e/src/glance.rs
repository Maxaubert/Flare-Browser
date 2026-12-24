//! The link popup (Glance). Clicks go through the DevTools Protocol, so the page sees them as the person's.
//!
//! - `glance` (dark, accent #f04f4f) and `glance-light`: Alt+click opens the popup over the tab, with no tab and no
//!   download; Close, a click beside it and Escape end it; a new-window link in it stays in it; "Open as tab" and
//!   "Open in split" keep the loaded page (a mark in it survives, no second load).
//! - `glance-pinned`: a pinned tab's click on a link to another site opens the popup; its own site, a redirect, a
//!   script's navigation and an unpinned tab do not.
//!
//! The context menu's item is not driven here (the menu is the engine's own window).

use std::time::Duration;

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::tabs::{WAIT, active, check, front_title, ids, start_with_settings, tabs};
use crate::{Ctx, Run, shots};

const FROM: &str = "fb-e2e glance";
const PIN: i32 = 2;

fn glance(s: &Value) -> &Value {
    &s["glance"]
}

fn path(ctx: &Ctx) -> String {
    format!("/glance?o={}", ctx.ad_base)
}

/// The popup is up: shown at its card, its page loaded at an address holding `url`.
fn popup(run: &mut Run, url: &str) -> Result<Value, String> {
    run.wait_for(&format!("the popup at {url}"), WAIT, |s| {
        let g = glance(s);
        g["visible"] == true
            && g["view_visible"] == true
            && g["drawn"] == true
            && g["bounds"] == g["card"]
            && g["loaded"].as_u64().unwrap_or(0) >= 1
            && g["url"].as_str().is_some_and(|u| u.contains(url))
    })
}

fn gone(run: &mut Run) -> Result<Value, String> {
    run.wait_for("the popup gone", WAIT, |s| {
        s["glance"].is_null() && s["overlay"]["phase"] == "live"
    })
}

/// A click on the element `id` of the page on show, with `modifiers` (1: Alt).
pub(crate) fn click(run: &mut Run, id: &str, modifiers: u32) -> Result<(), String> {
    press(run, id, "left", modifiers)
}

/// A press and release of `button` on the element `id` of the page on show, with `modifiers` (1: Alt, 2: Ctrl,
/// 8: Shift). It waits for the page's first paint: the engine drops input to a page that has not painted yet (seen
/// 2026-12-21).
pub(crate) fn press(run: &mut Run, id: &str, button: &str, modifiers: u32) -> Result<(), String> {
    let at = run.script_until(
        false,
        &format!("the element {id}"),
        &format!(
            "(() => {{ const e = document.getElementById('{id}'); if (!e || document.readyState !== 'complete' || !performance.getEntriesByName('first-contentful-paint').length) return null; \
             const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()"
        ),
        WAIT,
        |v| v.is_array(),
    )?;
    for kind in ["mousePressed", "mouseReleased"] {
        run.cdp(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": at[0], "y": at[1], "button": button, "clickCount": 1, "modifiers": modifiers}),
        )?;
    }
    Ok(())
}

/// The window point (logical px) `dx`, `dy` from the card's top right (`right`) or left corner.
fn at_card(s: &Value, right: bool, dx: f64, dy: f64) -> Value {
    let n = |i: usize| glance(s)["card"][i].as_f64().unwrap_or(0.0);
    let scale = s["ui"]["scale"].as_f64().unwrap_or(1.0);
    let x = if right { n(0) + n(2) } else { n(0) };
    json!({"do": "click-at", "x": (x / scale + dx).round() as i64, "y": (n(1) / scale + dy).round() as i64})
}

/// The button at `index` of the column beside the card: Close, Open as tab, Open in split.
fn button(run: &mut Run, s: &Value, index: u32) -> Result<(), String> {
    run.cmd(at_card(s, true, 8.0 + 16.0, 16.0 + 40.0 * f64::from(index)))?;
    Ok(())
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(json!({"do": "noop"}))?;
    let path = shot_path(ctx, run, name)?;
    shots::save(run.hwnd()?, None, &path)?;
    println!("    shot: {}", path.display());
    // The window's own drawing (the dimmed still, the card, the buttons), which the shot above does not hold.
    let path = shot_path(ctx, run, &format!("{name}-window"))?;
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

fn open(ctx: &Ctx, appearance: &str) -> Result<Run, String> {
    start_with_settings(
        ctx,
        &path(ctx),
        FROM,
        json!({"appearance": appearance, "accent": "#f04f4f"}),
    )
}

pub fn dark(ctx: &Ctx) -> Result<(), String> {
    let mut run = open(ctx, "dark")?;

    click(&mut run, "alt", 1)?;
    let s = popup(&mut run, "/page-b")?;
    check(tabs(&s).len() == 1, "the popup is no tab", &s)?;
    check(
        s["ui"]["address"]
            .as_str()
            .is_some_and(|a| a.contains("/page-b")),
        &format!(
            "the field shows the popup's address ({})",
            s["ui"]["address"]
        ),
        &s,
    )?;
    check(
        s["marks"]["download_rows"] == 0,
        "Alt+click started a download",
        &s,
    )?;
    let n = |v: &Value, i: usize| v[i].as_i64().unwrap_or(-1);
    let (card, area) = (glance(&s)["card"].clone(), s["ui"]["page_rect"].clone());
    check(
        n(&card, 0) > n(&area, 0)
            && n(&card, 0) + n(&card, 2) < n(&area, 0) + n(&area, 2)
            && n(&card, 1) > n(&area, 1),
        &format!("the card {card} is inside the page area {area}"),
        &s,
    )?;
    shot(ctx, &mut run, "glance-dark")?;
    button(&mut run, &s, 0)?;
    let s = gone(&mut run)?;
    check(
        tabs(&s)[0]["probe"]["visible"] == true,
        "the page under it is back",
        &s,
    )?;

    // A click beside the card.
    click(&mut run, "alt", 1)?;
    let s = popup(&mut run, "/page-b")?;
    run.cmd(at_card(&s, false, -12.0, 120.0))?;
    gone(&mut run)?;

    // Escape.
    click(&mut run, "alt", 1)?;
    popup(&mut run, "/page-b")?;
    run.key("esc")?;
    gone(&mut run)?;

    // Links of the popup stay in it: the same page in the popup, and its new-window link.
    click(&mut run, "self", 1)?;
    popup(&mut run, "/glance?")?;
    click(&mut run, "blank", 0)?;
    let s = popup(&mut run, "/page-c")?;
    check(tabs(&s).len() == 1, "the popup's link opened a tab", &s)?;

    // Open as tab: the same page, not loaded again.
    run.script(false, "window.fbKept = 7")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    let (id, loaded) = (glance(&s)["id"].clone(), glance(&s)["loaded"].clone());
    button(&mut run, &s, 1)?;
    let s = run.wait_for("the popup as a tab", WAIT, |s| {
        s["glance"].is_null() && tabs(s).len() == 2 && s["active"] == id
    })?;
    check(
        run.script(false, "window.fbKept || 0")? == 7,
        "the page was loaded again",
        &s,
    )?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(s["loaded"] == loaded, "no second load", &s)?;
    run.key("ctrl+w")?;
    run.wait_for("one tab again", WAIT, |s| {
        tabs(s).len() == 1 && front_title(s, FROM)
    })?;

    // Open in split.
    click(&mut run, "alt", 1)?;
    let s = popup(&mut run, "/page-b")?;
    check(glance(&s)["can_split"] == true, "split can act", &s)?;
    run.script(false, "window.fbKept = 8")?;
    button(&mut run, &s, 2)?;
    let s = run.wait_for("two panes", WAIT, |s| {
        s["glance"].is_null() && s["split"]["panes"].as_array().map(Vec::len) == Some(2)
    })?;
    check(
        ids(&s).len() == 2 && active(&s) != "t1",
        "the new pane has the focus",
        &s,
    )?;
    check(
        run.script(false, "window.fbKept || 0")? == 8,
        "the pane's page was loaded again",
        &s,
    )?;
    shot(ctx, &mut run, "glance-split-dark")?;
    // None of the Alt+clicks above started a download, late ones included.
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["marks"]["download_rows"] == 0
            && s["downloads"]["items"]
                .as_array()
                .is_some_and(Vec::is_empty),
        "Alt+click started a download",
        &s,
    )?;
    run.quit()
}

pub fn light(ctx: &Ctx) -> Result<(), String> {
    let mut run = open(ctx, "light")?;
    click(&mut run, "alt", 1)?;
    popup(&mut run, "/page-b")?;
    shot(ctx, &mut run, "glance-light")?;
    run.quit()
}

/// The tab's address is `want` again after Back.
fn back(run: &mut Run) -> Result<(), String> {
    run.key("alt+left")?;
    run.wait_for("back on the first page", WAIT, |s| front_title(s, FROM))?;
    Ok(())
}

/// The click sends the tab itself on to the other site, with no popup.
fn stays_in_tab(run: &mut Run, id: &str, title: &str) -> Result<(), String> {
    click(run, id, 0)?;
    let s = run.wait_for(&format!("{id} in the tab"), WAIT, |s| s["title"] == title)?;
    check(s["glance"].is_null(), &format!("{id} opened the popup"), &s)?;
    back(run)
}

pub fn pinned(ctx: &Ctx) -> Result<(), String> {
    let mut run = open(ctx, "dark")?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": PIN}))?;
    let s = run.wait_for("the tab pinned", WAIT, |s| tabs(s)[0]["pinned"] == true)?;
    check(tabs(&s).len() == 1, "one tab", &s)?;

    stays_in_tab(&mut run, "same", "fb-e2e page b")?;
    stays_in_tab(&mut run, "redirect", "fb-e2e page a")?;
    stays_in_tab(&mut run, "jump", "fb-e2e page a")?;
    stays_in_tab(&mut run, "handled", "fb-e2e page a")?;

    for id in ["other", "blank"] {
        click(&mut run, id, 0)?;
        let s = popup(&mut run, "/page-c")?;
        check(tabs(&s).len() == 1, "the popup is no tab", &s)?;
        check(
            glance(&s)["can_split"] == false,
            "no split beside a pinned tab",
            &s,
        )?;
        check(
            s["bar"]["window_title"] != FROM,
            "the window's title is the popup's",
            &s,
        )?;
        run.key("esc")?;
        let s = gone(&mut run)?;
        check(front_title(&s, FROM), "the pinned tab did not move", &s)?;
    }

    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": PIN}))?;
    run.wait_for("the tab unpinned", WAIT, |s| tabs(s)[0]["pinned"] == false)?;
    stays_in_tab(&mut run, "other", "fb-e2e page c")?;
    run.quit()
}
