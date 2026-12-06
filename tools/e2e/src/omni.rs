//! The centered address bar (PR 13). `omni-bar`: Ctrl+L opens the bar centered in the window, its top 35 % down,
//! over the page's still (the page's view hidden), with the page's address in it and the keys in its field. Typing
//! offers an open tab ("Switch to tab") and Enter on it brings that tab to the front. Typing an address and Enter
//! goes there; Escape closes the bar; a click outside it closes it; a real click on the tab's row switches to it;
//! each time the page is live again with its view shown. A click on the toolbar's own field types there and opens no centered bar. A shot of the open bar with its
//! list is written (`--shots <folder>` keeps it; else the run's profile).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{
    WAIT, active, check, front_title, open_tab, start, tabs, typed, views_follow_front,
};
use crate::{Ctx, Run, check_park};

/// How long the bar's entrance may take to end in the shots (it is 140 ms).
const SETTLE: Duration = Duration::from_secs(3);

fn omni(s: &Value) -> &Value {
    &s["omni"]
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// The bar is open over the page's still, its field holding the keys (its entrance may still run).
fn shown(s: &Value) -> bool {
    let o = omni(s);
    o["state"] == "open"
        && o["drawn"] == true
        && o["focused"] == true
        && s["overlay"]["phase"] == "still"
        && s["overlay"]["still_shown"] == true
}

/// Writes the window as `path` once the bar's entrance is over (the parked window draws only when asked, so the
/// shot is taken again until the bar is fully shown); the answer is the state after that shot.
fn settle(run: &mut Run, path: &std::path::Path) -> Result<Value, String> {
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    loop {
        let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
        check(
            s["snapshot"]["error"].is_null() && s["snapshot"]["path"] == want.as_str(),
            &format!("the bar's shot written ({})", s["snapshot"]),
            &s,
        )?;
        if f(&omni(&s)["shown"]) >= 0.999 {
            return Ok(s);
        }
        if t0.elapsed() > SETTLE {
            return Err(format!(
                "the bar's entrance did not end within {SETTLE:?}: {}",
                omni(&s)
            ));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The bar is closed and the page is live with its view shown (the bar's fade-out is checked by [`gone`]).
fn live_again(s: &Value) -> bool {
    omni(s)["state"] == "closed" && views_follow_front(s)
}

/// The bar's fade-out ends and it is no longer drawn (the parked window draws only when asked, so a shot is taken
/// again until then).
fn gone(run: &mut Run, path: &std::path::Path) -> Result<Value, String> {
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    loop {
        let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
        check(
            s["snapshot"]["error"].is_null() && s["snapshot"]["path"] == want.as_str(),
            &format!("the closed bar's shot written ({})", s["snapshot"]),
            &s,
        )?;
        if omni(&s)["drawn"] == false && f(&omni(&s)["shown"]) <= 0.001 {
            return Ok(s);
        }
        if t0.elapsed() > SETTLE {
            return Err(format!(
                "the bar's fade-out did not end within {SETTLE:?}: {}",
                omni(&s)
            ));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The bar's box sits centered in the window, its top 35 % down, below the address row and inside the page area,
/// at most 640 px wide.
fn check_box(s: &Value) -> Result<(), String> {
    let b = &omni(s)["box"];
    let (x, y, w, h) = (f(&b[0]), f(&b[1]), f(&b[2]), f(&b[3]));
    let scale = f(&s["ui"]["scale"]).max(0.5);
    let win_w = f(&s["ui"]["window"][0]) / scale;
    let win_h = f(&s["ui"]["window"][1]) / scale;
    let page = &s["ui"]["page_rect"];
    let page_y = f(&page[1]) / scale;
    let centre = x + w / 2.0;
    let what =
        format!("the bar's box {x},{y} {w}x{h} in a {win_w}x{win_h} window (page from y {page_y})");
    check(
        (centre - win_w / 2.0).abs() <= 1.5,
        &format!("{what}: centered"),
        s,
    )?;
    check(
        (300.0..=640.5).contains(&w),
        &format!("{what}: about 640 px wide"),
        s,
    )?;
    // Its top 35 % down the window (PR 15), raised only on a short window so the fullest list still fits.
    let want_y = (win_h * 0.35)
        .min(win_h - BOTTOM_GAP - FULL_H)
        .max(BAR_H + 32.0);
    check(
        y >= page_y && (y - want_y).abs() <= 2.0,
        &format!("{what}: its top 35 % down (about {want_y}), over the page area"),
        s,
    )?;
    if win_h >= BAR_H + 32.0 + FULL_H + BOTTOM_GAP {
        check(
            y + FULL_H <= win_h - BOTTOM_GAP + 1.0,
            &format!("{what}: the fullest list ends inside the window"),
            s,
        )?;
    }
    check(h >= 40.0, &format!("{what}: has its field"), s)
}

/// The bar with its fullest list (11 rows) in logical px, and the room kept under it (`omni.slint`'s `OmniLook`).
const FULL_H: f64 = 54.0 + 1.0 + 12.0 + 11.0 * 44.0;
const BOTTOM_GAP: f64 = 16.0;
/// The address row's height (`Theme.bar-height`): the bar never goes above 32 px under it.
const BAR_H: f64 = 36.0;

/// Where the shot `name` goes: `--shots`, or the run's profile.
fn shot_path(ctx: &Ctx, run: &Run, name: &str) -> Result<PathBuf, String> {
    let dir = ctx
        .shots
        .clone()
        .unwrap_or_else(|| run.profile().join("shots"));
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("the shots folder {}: {e}", dir.display()))?;
    Ok(dir.join(format!("{name}.png")))
}

/// `omni-bar`.
pub fn bar(ctx: &Ctx) -> Result<(), String> {
    let nav1 = format!("{}/nav-1", ctx.base);
    let nav2 = format!("{}/nav-2", ctx.base);
    let page_b = format!("{}/page-b", ctx.base);
    let mut run = start(ctx, "/nav-1", "fb-e2e nav 1")?;
    // A second tab, for "Switch to tab"; then back to the first.
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    run.key("ctrl+1")?;
    run.wait_for("the first tab in front", WAIT, |s| {
        active(s) == "t1" && front_title(s, "fb-e2e nav 1") && views_follow_front(s)
    })?;

    // Ctrl+L: the centered bar, over the page's still, the page's address in it.
    run.key("ctrl+l")?;
    run.wait_for("the centered bar shown over the page", WAIT, shown)?;
    let path = shot_path(ctx, &run, "omni-bar-open")?;
    let s = settle(&mut run, &path)?;
    println!("    shot: {}", path.display());
    check(
        omni(&s)["text"] == nav1.as_str(),
        "the bar opens with the page's address",
        &s,
    )?;
    check(
        s["ui"]["address_focused"] == false,
        "the toolbar field does not hold the keys",
        &s,
    )?;
    let front_hidden = tabs(&s)
        .iter()
        .any(|t| t["active"] == true && t["probe"]["visible"] == false);
    check(front_hidden, "the page's view hides behind its still", &s)?;
    check_box(&s)?;

    // Typing offers the other tab first; a shot of the open bar with its list.
    run.cmd(json!({"do": "type-here", "text": "page b"}))?;
    run.wait_for("the other tab offered", WAIT, |s| {
        shown(s)
            && s["records"]["tab_hits"]
                .as_array()
                .is_some_and(|h| h.len() == 1 && h[0]["url"] == page_b.as_str())
    })?;
    let path = shot_path(ctx, &run, "omni-bar")?;
    let s = settle(&mut run, &path)?;
    check_box(&s)?;
    check(
        f(&omni(&s)["box"][3]) > 54.0 + 44.0,
        "the list shows under the field",
        &s,
    )?;
    println!("    shot: {}", path.display());
    // Ctrl+L again: the keys stay in the field, and the text typed and its list stay (no reset to the address).
    run.key("ctrl+l")?;
    let s = run.wait_for("the bar after Ctrl+L again", WAIT, shown)?;
    check(
        omni(&s)["text"] == "page b"
            && s["records"]["tab_hits"]
                .as_array()
                .is_some_and(|h| h.len() == 1),
        "Ctrl+L again keeps the text typed and its list",
        &s,
    )?;
    // Down and Enter: the tab comes to the front, no tab is opened, the page is live.
    run.cmd(json!({"do": "press", "key": "down"}))?;
    run.wait_for("the tab's row picked", WAIT, |s| {
        s["records"]["suggest_selected"] == 0
    })?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("switched to the other tab", WAIT, |s| {
        active(s) == "t2" && front_title(s, "fb-e2e page b") && live_again(s)
    })?;
    check(tabs(&s).len() == 2, "a switch opens no tab", &s)?;

    // Back to the first tab: an address typed into the bar and Enter goes there.
    run.key("ctrl+1")?;
    run.wait_for("the first tab in front again", WAIT, |s| {
        active(s) == "t1" && views_follow_front(s)
    })?;
    run.key("ctrl+l")?;
    run.wait_for("the bar again", WAIT, shown)?;
    run.cmd(json!({"do": "type-here", "text": typed(ctx, "/nav-2")}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("nav 2 by the centered bar, the page live", WAIT, |s| {
        active(s) == "t1"
            && front_title(s, "fb-e2e nav 2")
            && s["url"].as_str().is_some_and(|u| u.starts_with(&nav2))
            && live_again(s)
    })?;
    check(
        s["ui"]["address_focused"] == false && omni(&s)["focused"] == false,
        "the page takes the keys back after Enter",
        &s,
    )?;

    // Escape closes it: the page is live again.
    run.key("ctrl+l")?;
    run.wait_for("the bar for Escape", WAIT, shown)?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed by Escape, the page live", WAIT, live_again)?;
    let closed = shot_path(ctx, &run, "omni-bar-closed")?;
    let s = gone(&mut run, &closed)?;
    check(
        live_again(&s),
        "the page stays live once the bar is gone",
        &s,
    )?;
    check(front_title(&s, "fb-e2e nav 2"), "Escape goes nowhere", &s)?;

    // A click outside it (on the dimmed page) closes it too.
    run.key("ctrl+l")?;
    run.wait_for("the bar for a click outside", WAIT, shown)?;
    run.cmd(json!({"do": "click-page"}))?;
    run.wait_for("the bar closed by a click outside", WAIT, live_again)?;

    // A real click on the tab's row in the bar's list (its rows' place and their click areas): the tab comes to
    // the front.
    run.key("ctrl+l")?;
    run.wait_for("the bar for a click on a row", WAIT, shown)?;
    run.cmd(json!({"do": "type-here", "text": "page b"}))?;
    run.wait_for("the other tab offered for a click", WAIT, |s| {
        shown(s)
            && s["records"]["tab_hits"]
                .as_array()
                .is_some_and(|h| h.len() == 1 && h[0]["url"] == page_b.as_str())
    })?;
    // The click lands only once the entrance is over (the rows take clicks while the bar is open).
    let path = shot_path(ctx, &run, "omni-bar-click")?;
    settle(&mut run, &path)?;
    run.cmd(json!({"do": "click-suggestion", "index": 0}))?;
    let s = run.wait_for("switched to the other tab by a click", WAIT, |s| {
        active(s) == "t2" && front_title(s, "fb-e2e page b") && live_again(s)
    })?;
    check(tabs(&s).len() == 2, "a click on a row opens no tab", &s)?;

    // A click on the toolbar's field types there: no centered bar.
    run.cmd(json!({"do": "click-address"}))?;
    run.wait_for("the toolbar field holds the keys", WAIT, |s| {
        s["ui"]["address_focused"] == true
    })?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.state().ok_or("no state")?;
    check(
        omni(&s)["state"] == "closed"
            && omni(&s)["focused"] == false
            && s["ui"]["address_focused"] == true
            && s["overlay"]["phase"] == "live",
        "a click on the toolbar field opens no centered bar",
        &s,
    )?;

    // With the bar open, a click on the toolbar field (outside the dimmed page area): the field takes the click
    // and the keys, the bar closes as its field lets them go, and the fade's end leaves them in the toolbar field.
    run.key("ctrl+l")?;
    run.wait_for("the bar for a click on the toolbar field", WAIT, shown)?;
    let path = shot_path(ctx, &run, "omni-bar-before-field-click")?;
    settle(&mut run, &path)?;
    run.cmd(json!({"do": "click-address"}))?;
    run.wait_for(
        "the bar closed by a click on the toolbar field",
        WAIT,
        |s| {
            omni(s)["state"] == "closed"
                && s["ui"]["address_focused"] == true
                && s["overlay"]["phase"] == "live"
        },
    )?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.state().ok_or("no state")?;
    check(
        omni(&s)["state"] == "closed"
            && omni(&s)["focused"] == false
            && s["ui"]["address_focused"] == true,
        "the toolbar field keeps the keys after the bar's fade",
        &s,
    )?;
    check_park(&s)?;

    // A short window (720 px tall, logical): the bar rises so its fullest list still ends inside the window.
    let scale = f(&s["ui"]["scale"]).max(0.5);
    let w = s["ui"]["window"][0].as_u64().unwrap_or(1600);
    let h = (720.0 * scale).round() as u64;
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    run.wait_for("the short window", WAIT, |s| {
        s["ui"]["window"] == json!([w, h])
    })?;
    run.key("ctrl+l")?;
    run.wait_for("the bar in the short window", WAIT, shown)?;
    let path = shot_path(ctx, &run, "omni-bar-short")?;
    let s = settle(&mut run, &path)?;
    println!("    shot: {}", path.display());
    check_box(&s)?;
    check(
        f(&omni(&s)["box"][1]) < 720.0 * 0.35 - 1.0,
        "the bar rises on a short window",
        &s,
    )?;
    run.quit()
}
