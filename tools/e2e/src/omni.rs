//! The centered address bar (PR 13). `omni-bar`: Ctrl+L opens the bar centered in the window, its top 35 % down,
//! over the page's still (the page's view hidden), with the page's address in it and the keys in its field. Typing
//! offers an open tab ("Switch to tab") and Enter on it brings that tab to the front. Typing an address and Enter
//! goes there; Escape closes the bar; a click outside it closes it; a real click on the tab's row switches to it;
//! each time the page is live again with its view shown. A click on the toolbar's own field types there and opens no centered bar. A shot of the open bar with its
//! list is written (`--shots <folder>` keeps it; else the run's profile).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::frames::Area;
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

/// The bar is open in its own window over the live page (no still), its field holding the keys (its entrance may
/// still run).
fn shown(s: &Value) -> bool {
    let o = omni(s);
    o["state"] == "open"
        && o["drawn"] == true
        && o["focused"] == true
        && s["overlay"]["phase"] == "live"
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
const FULL_H: f64 = 54.0 + 1.0 + 12.0 + 11.0 * 34.0;
const BOTTOM_GAP: f64 = 16.0;
/// The address row's height (`Theme.bar-height`): the bar never goes above 32 px under it.
const BAR_H: f64 = 36.0;

/// Where the shot `name` goes: `--shots`, or the run's profile.
pub(crate) fn shot_path(ctx: &Ctx, run: &Run, name: &str) -> Result<PathBuf, String> {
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
    // The page stays live under the bar's own window: no still, no hidden view.
    let front_hidden = tabs(&s)
        .iter()
        .any(|t| t["active"] == true && t["probe"]["visible"] == false);
    check(
        !front_hidden && s["overlay"]["phase"] == "live",
        "the page's view stays live under the bar (no still)",
        &s,
    )?;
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
        f(&omni(&s)["box"][3]) > 54.0 + 34.0,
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

    // A short window (600 px tall, logical): the bar rises so its fullest list still ends inside the window.
    let scale = f(&s["ui"]["scale"]).max(0.5);
    let w = s["ui"]["window"][0].as_u64().unwrap_or(1600);
    let h = (600.0 * scale).round() as u64;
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
        f(&omni(&s)["box"][1]) < 600.0 * 0.35 - 1.0,
        "the bar rises on a short window",
        &s,
    )?;
    run.quit()
}

/// of the samples.
pub(crate) fn page_area(s: &Value) -> Area {
    let p = &s["ui"]["page_rect"];
    let px = |v: &Value| v.as_i64().and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
    let scale = f(&s["ui"]["scale"]).max(0.5);
    let win_w = px(&s["ui"]["window"][0]);
    let half = ((640.0 / 2.0 + 30.0) * scale).round() as i32;
    Area {
        x: px(&p[0]),
        y: px(&p[1]),
        w: px(&p[2]),
        h: px(&p[3]),
        skip: (win_w / 2 - half, win_w / 2 + half),
    }
}

/// `omni-window` (docs/omni-window.md, Max on 2026-12-14: opening the bar took half a second and its drop-down did
/// not show): the bar is a window of its own over the live page. Ctrl+L shows it with no still (the page's view
/// stays shown, no cover), its first frame comes at once, its entrance is stepped (several frames, not a jump) and
/// ends fully shown, and Escape hides it with the page still live.
pub fn window(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/green", "fb-e2e green")?;
    // Twice: the first open (the window may be made on the spot) and a later one.
    for open in ["first", "second"] {
        run.key("ctrl+l")?;
        let s = run.wait_for(&format!("the bar shown ({open} open)"), WAIT, shown)?;
        let front_live = tabs(&s)
            .iter()
            .any(|t| t["active"] == true && t["probe"]["visible"] == true);
        check(
            front_live && s["overlay"]["phase"] == "live",
            &format!("the page stays live under the bar, no still ({open} open)"),
            &s,
        )?;
        let covers = s["covers"].as_array().map_or(0, Vec::len);
        check(
            covers == 0,
            &format!("no still's cover was made ({open} open): {covers}"),
            &s,
        )?;
        let s = run.wait_for(&format!("the entrance ends ({open} open)"), SETTLE, |s| {
            f(&omni(s)["window"]["t"]) >= 0.999
        })?;
        let w = &omni(&s)["window"];
        let steps = f(&w["steps"]);
        check(
            steps >= 4.0,
            &format!("the entrance was stepped, not a jump ({steps} steps, {open} open)"),
            &s,
        )?;
        let gap = f(&w["step_gap_ms"]);
        check(
            gap < 120.0,
            &format!("no step of the entrance waited {gap:.0} ms ({open} open)"),
            &s,
        )?;
        println!(
            "  {open} open: shown after {} ms, {steps} steps, longest wait {gap:.0} ms",
            w["open_ms"]
        );
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        run.wait_for(
            &format!("the bar gone, the page live ({open} open)"),
            WAIT,
            |s| live_again(s) && omni(s)["window"]["shown"] == false,
        )?;
    }
    run.quit()
}

/// The suggestion rows' addresses (the records' rows, after any open tab's).
fn rows(s: &Value) -> Vec<String> {
    s["records"]["suggestions"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| r["url"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Goes to `path` in the front tab by the toolbar's field and waits for the page.
fn visit(run: &mut Run, ctx: &Ctx, path: &str) -> Result<Value, String> {
    let want = format!("{}{path}", ctx.base);
    run.cmd(json!({"do": "address", "text": typed(ctx, path)}))?;
    run.wait_for(&format!("the page {path}"), WAIT, |s| {
        s["url"] == want.as_str() && s["bar"]["loading"] == false && views_follow_front(s)
    })
}

/// `omni-recents` (Max, 2026-12-11: "I just see an empty search bar when I open it"): Ctrl+L opens the bar with a
/// list already, the recent pages newest first (one row per page, not the page in front) under "Recent", then the
/// bookmarks not among them under "Bookmarks". Down and Enter open a recent page; a click on the bookmark's row (under
/// both labels) opens it; typed text lists matches, and an emptied field brings the recent pages back. A shot of the
/// list is written (`omni-recents.png`).
pub fn recents(ctx: &Ctx) -> Result<(), String> {
    let nav1 = format!("{}/nav-1", ctx.base);
    let mut run = start(ctx, "/nav-1", "fb-e2e nav 1")?;
    // nav 1 is bookmarked, then seven newer pages push it out of the recent rows that leave the bookmarks room.
    run.cmd(json!({"do": "star"}))?;
    run.wait_for("nav 1 bookmarked", WAIT, |s| {
        s["records"]["starred"] == true
    })?;
    for v in 1..=7 {
        visit(&mut run, ctx, &format!("/page-a?v={v}"))?;
    }
    visit(&mut run, ctx, "/page-b")?;

    run.key("ctrl+l")?;
    run.wait_for("the centered bar shown", WAIT, shown)?;
    let want_first = format!("{}/page-a?v=7", ctx.base);
    let s = run.wait_for("the recent pages and the bookmark listed", WAIT, |s| {
        s["records"]["suggest_recent"] == 6 && rows(s).len() == 7
    })?;
    let r = rows(&s);
    let page_b = format!("{}/page-b", ctx.base);
    check(
        r[0] == want_first && r[5] == format!("{}/page-a?v=2", ctx.base),
        &format!("the recent pages, newest first: {r:?}"),
        &s,
    )?;
    check(!r.contains(&page_b), "the page in front is not offered", &s)?;
    check(
        r[6] == nav1 && s["records"]["suggestions"][6]["bookmarked"] == true,
        "the bookmark follows the recent pages",
        &s,
    )?;
    check(
        omni(&s)["text"] == page_b.as_str() && s["records"]["suggest_selected"].is_null(),
        "the field holds the page's address, no row picked",
        &s,
    )?;
    // The list shows under the field with both labels: 7 rows and 2 labels.
    let path = shot_path(ctx, &run, "omni-recents")?;
    let s = settle(&mut run, &path)?;
    println!("    shot: {}", path.display());
    let h = f(&omni(&s)["box"][3]);
    check(
        h >= 54.0 + 7.0 * 34.0 + 2.0 * 26.0,
        &format!("the bar ({h} tall) holds 7 rows and 2 labels"),
        &s,
    )?;

    // Down and Enter: the newest recent page opens.
    run.cmd(json!({"do": "press", "key": "down"}))?;
    run.wait_for("the first recent row picked", WAIT, |s| {
        s["records"]["suggest_selected"] == 0
    })?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the recent page opened by Enter", WAIT, |s| {
        s["url"] == want_first.as_str() && omni(s)["state"] == "closed" && views_follow_front(s)
    })?;

    // A click on the bookmark's row (below both labels): it opens.
    run.key("ctrl+l")?;
    run.wait_for("the recent pages again", WAIT, |s| {
        shown(s) && rows(s).len() == 7 && rows(s)[6] == nav1
    })?;
    // Drawn in full before the click (the parked window draws only on a shot; this one stays in the run's profile).
    let path = run.profile().join("omni-recents-again.png");
    settle(&mut run, &path)?;
    run.cmd(json!({"do": "click-suggestion", "index": 6}))?;
    run.wait_for("the bookmark opened by a click", WAIT, |s| {
        s["url"] == nav1.as_str() && omni(s)["state"] == "closed" && views_follow_front(s)
    })?;

    // Typed text lists matches (no labels); an emptied field brings the recent pages back.
    run.key("ctrl+l")?;
    run.wait_for("the bar for typing", WAIT, |s| {
        shown(s) && s["records"]["suggest_recent"].is_u64()
    })?;
    run.cmd(json!({"do": "type-here", "text": "nav"}))?;
    run.wait_for("the match for the typed text", WAIT, |s| {
        s["records"]["suggest_recent"].is_null() && rows(s) == [nav1.clone()]
    })?;
    // One key per command: keys sent in one command reach the window's handler through zero-delay timers, whose
    // order is not kept (a person's keys come one by one from the event loop).
    for left in ["na", "n", ""] {
        run.cmd(json!({"do": "type-here", "text": "\u{8}"}))?;
        run.wait_for(&format!("the field holds \"{left}\""), WAIT, |s| {
            omni(s)["text"] == left
        })?;
        std::thread::sleep(Duration::from_millis(100));
    }
    run.wait_for("the recent pages after the field emptied", WAIT, |s| {
        omni(s)["text"] == "" && s["records"]["suggest_recent"].is_u64() && rows(s).len() >= 6
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed", WAIT, live_again)?;
    run.quit()
}
