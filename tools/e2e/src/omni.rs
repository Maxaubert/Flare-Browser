//! The centered address bar (PR 13). `omni-bar`: Ctrl+L opens the bar centered in the window, its top 35 % down,
//! over the page's still (the page's view hidden), with the page's address in it and the keys in its field. Typing
//! offers an open tab ("Switch to tab") and Enter on it brings that tab to the front. Typing an address and Enter
//! goes there; Escape closes the bar; a click outside it closes it; a real click on the tab's row switches to it;
//! each time the page is live again with its view shown. A click on the toolbar's own field types there and opens no centered bar. A shot of the open bar with its
//! list is written (`--shots <folder>` keeps it; else the run's profile).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::frames::{Area, Frame, Recorder};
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
    no_cover_timed_out(&s)?;
    run.quit()
}

/// The page's colours of the fixture pages `/green` and `/magenta`.
const GREEN: [u8; 3] = [0x1f, 0xa0, 0x40];
const MAGENTA: [u8; 3] = [0xc0, 0x20, 0x8c];

/// One recorded open of the bar (PR 15): what the window really showed (`PrintWindow`, the page's view included)
/// from just before Ctrl+L until the bar has settled. Every sample's page area (outside the bar's column) must keep
/// the page's colour: the live page, then its still, dimmed. A bare area (black) or another page's picture is a
/// flash. The still's cover (a window of its own over the page area, which `PrintWindow` of the main window does not
/// see) stands over the hand-over: samples taken while it shows are covered by it. It must go because the main
/// window showed the still ("landed"), and samples must come close enough around its end that a flash cannot fall
/// between them.
fn recorded_open(run: &mut Run, area: Area, want: [u8; 3], what: &str) -> Result<(), String> {
    let before = run.state().ok_or("no state")?;
    let count = |s: &Value, k: &str| s[k].as_array().map_or(0, Vec::len);
    let (hides_before, covers_before) = (
        before["overlay"]["hides"].as_array().map_or(0, Vec::len),
        count(&before, "covers"),
    );
    let rec = Recorder::start(run.hwnd()?, area, want);
    std::thread::sleep(Duration::from_millis(150));
    run.key("ctrl+l")?;
    run.wait_for(&format!("the bar shown ({what})"), WAIT, shown)?;
    let s = run.wait_for(&format!("the still's cover gone ({what})"), WAIT, |s| {
        s["cover_up"] == false && count(s, "covers") > covers_before
    })?;
    std::thread::sleep(Duration::from_millis(500));
    let frames = rec.finish()?;
    let hides: Vec<Value> = s["overlay"]["hides"]
        .as_array()
        .map(|h| h.iter().skip(hides_before).cloned().collect())
        .unwrap_or_default();
    let covers: Vec<Value> = s["covers"]
        .as_array()
        .map(|h| h.iter().skip(covers_before).cloned().collect())
        .unwrap_or_default();
    check(
        hides.len() == 1 && hides[0][1] == "covered",
        &format!("{what}: the view hid once, with its still ready ({hides:?})"),
        &s,
    )?;
    check(
        covers.len() == 1 && covers[0][2] == "landed",
        &format!("{what}: one cover, gone once the window showed the still ({covers:?})"),
        &s,
    )?;
    let (up, down) = (
        covers[0][0].as_u64().unwrap_or(0),
        covers[0][1].as_u64().unwrap_or(0),
    );
    let hid = hides[0][0].as_u64().unwrap_or(0);
    let covered = |ms: u64| ms >= up && ms <= down;
    println!(
        "    {what}: {}",
        frames
            .iter()
            .map(|f| if covered(f.ms) {
                'c'
            } else if f.page_share < 0.9 {
                'X'
            } else {
                '.'
            })
            .collect::<String>()
    );
    let bad: Vec<&Frame> = frames
        .iter()
        .filter(|f| !covered(f.ms) && f.page_share < 0.9)
        .collect();
    let near: Vec<u64> = frames
        .iter()
        .map(|f| f.ms)
        .filter(|&ms| ms + 150 >= down && ms <= down + 300)
        .collect();
    let gap = near
        .windows(2)
        .map(|w| w[1] - w[0])
        .max()
        .unwrap_or(u64::MAX);
    let after = frames.iter().find(|f| f.ms > down).map(|f| f.ms - down);
    println!(
        "    {what}: {} samples, {} off colour, cover up {} ms (from {} ms before the hide), largest gap around its end {gap} ms, first after it +{after:?} ms",
        frames.len(),
        bad.len(),
        down.saturating_sub(up),
        hid.saturating_sub(up),
    );
    check(
        frames.len() >= 20 && up <= hid + 3,
        &format!(
            "{what}: the window recorded ({} samples), the cover up before the hide",
            frames.len()
        ),
        &s,
    )?;
    check(
        bad.is_empty(),
        &format!(
            "{what}: no sample shows the page area bare or in another colour (ms after the hide: {:?})",
            bad.iter()
                .map(|f| (f.ms.saturating_sub(hid), f.mean))
                .collect::<Vec<_>>()
        ),
        &s,
    )?;
    check(
        after.is_some_and(|a| a <= 80) && gap <= 120,
        &format!(
            "{what}: samples close around the cover's end (first after it {after:?} ms, largest gap {gap} ms)"
        ),
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for(&format!("the page live again ({what})"), WAIT, live_again)?;
    std::thread::sleep(Duration::from_millis(400));
    Ok(())
}
/// `omni-first-open` (PR 15, Max on 2026-12-06: "the first time i open the search it flashes the screen"): the
/// very first Ctrl+L after the start (no overlay before it) shows no flash, nor does a later one, nor one after a
/// navigation to a page of another colour (where the window's leftover would be the old page).
pub fn first_open(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/green", "fb-e2e green")?;
    std::thread::sleep(Duration::from_millis(800));
    let s = run.state().ok_or("no state")?;
    let shows_only = s["shown_log"]
        .as_array()
        .is_some_and(|l| l.iter().all(|e| e[2] == true));
    let no_hides = s["overlay"]["hides"].as_array().is_none_or(Vec::is_empty);
    check(
        shows_only && no_hides && s["overlay"]["phase"] == "live",
        "Ctrl+L comes first: no view hid since the start",
        &s,
    )?;
    let area = page_area(&s);
    recorded_open(&mut run, area, GREEN, "the first open")?;
    recorded_open(&mut run, area, GREEN, "a later open")?;
    let magenta = format!("{}/magenta", ctx.base);
    run.cmd(json!({"do": "address", "text": magenta}))?;
    run.wait_for("the magenta page live", WAIT, |s| {
        front_title(s, "fb-e2e magenta") && live_again(s)
    })?;
    std::thread::sleep(Duration::from_millis(800));
    recorded_open(&mut run, area, MAGENTA, "an open after a navigation")?;
    run.quit()
}

/// The page area in the client area (physical px), with the bar's column (at most 640 px and its shadow) left out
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

/// The longest the still's cover may stay when nothing watches the window (ms): a few frames (measured 45 to 76
/// ms headless), under its own time-out of 150 ms.
const COVER_QUICK_MS: u64 = 120;

/// Waits for the still's cover after `covers_before` lines of its log to go, and checks it went because the
/// view's window was hidden and the window began frames since ("landed"), within [`COVER_QUICK_MS`], and that the
/// view's window was seen shown when the cover came (so the look for it finds it at all). The answer: the state.
fn cover_landed(run: &mut Run, covers_before: usize, what: &str) -> Result<Value, String> {
    let count = |s: &Value| s["covers"].as_array().map_or(0, Vec::len);
    let s = run.wait_for(&format!("the still's cover gone ({what})"), WAIT, |s| {
        s["cover_up"] == false && count(s) > covers_before
    })?;
    let covers: Vec<Value> = s["covers"]
        .as_array()
        .map(|h| h.iter().skip(covers_before).cloned().collect())
        .unwrap_or_default();
    let c = covers.first().cloned().unwrap_or(Value::Null);
    let up = c[1]
        .as_u64()
        .unwrap_or(0)
        .saturating_sub(c[0].as_u64().unwrap_or(0));
    println!(
        "    {what}: cover {} after {up} ms, the view seen hidden after {} ms (seen shown at the show: {})",
        c[2], c[3], c[4]
    );
    check(
        covers.len() == 1 && c[4] == true,
        &format!("{what}: one cover, the view's window seen shown as it came ({covers:?})"),
        &s,
    )?;
    check(
        c[2] == "landed" && up <= COVER_QUICK_MS,
        &format!(
            "{what}: the cover went because the view hid and the window drew, within {COVER_QUICK_MS} ms ({covers:?})"
        ),
        &s,
    )?;
    Ok(s)
}

/// `omni-cover` (PR 15 review): the still's cover with NOTHING recording the window (a `PrintWindow` loop changes
/// what the parked window does). Ctrl+L on the first open after the start and Ctrl+L after a navigation: each cover
/// goes because the view's window hid and the window began frames since, within [`COVER_QUICK_MS`], never by its
/// time-out. Ctrl+H opens the history tab (2026-12-12) and makes no cover.
///
/// It checks the app's own facts only, not pixels: the parked window's own DC clips everything away (an empty
/// clip box, `GetPixel` gives CLR_INVALID), and its GDI paints reach `PrintWindow` only while one is running, so
/// what the window shows with no recorder cannot be read headless. `omni-first-open` holds the pixel proof.
pub fn cover(ctx: &Ctx) -> Result<(), String> {
    let count = |s: &Value| s["covers"].as_array().map_or(0, Vec::len);
    let mut run = start(ctx, "/green", "fb-e2e green")?;
    std::thread::sleep(Duration::from_millis(800));
    for what in ["the first open", "an open after a navigation"] {
        if what != "the first open" {
            let magenta = format!("{}/magenta", ctx.base);
            run.cmd(json!({"do": "address", "text": magenta}))?;
            run.wait_for("the magenta page live", WAIT, |s| {
                front_title(s, "fb-e2e magenta") && live_again(s)
            })?;
            std::thread::sleep(Duration::from_millis(800));
        }
        let n = count(&run.state().ok_or("no state")?);
        run.key("ctrl+l")?;
        run.wait_for(&format!("the bar shown ({what})"), WAIT, shown)?;
        cover_landed(&mut run, n, what)?;
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        run.wait_for(&format!("the page live again ({what})"), WAIT, live_again)?;
        std::thread::sleep(Duration::from_millis(400));
    }
    // Ctrl+H: the history page is a tab of its own (2026-12-12), so nothing of the page is covered.
    let n = count(&run.state().ok_or("no state")?);
    run.key("ctrl+h")?;
    let s = run.wait_for("the history tab, live", WAIT, |s| {
        s["internal_page"] == "History" && s["overlay"]["phase"] == "live"
    })?;
    check(
        count(&s) == n,
        "the history tab made no cover of the page",
        &s,
    )?;
    run.key("ctrl+w")?;
    run.wait_for("the history tab closed", WAIT, live_again)?;
    run.quit()
}

/// No cover in the run went by its time-out, and every still had one (PR 15 review: a time-out means the cover
/// could not tell when the window had the still, and stood over the overlay all that time).
fn no_cover_timed_out(s: &Value) -> Result<(), String> {
    let covers = s["covers"].as_array().cloned().unwrap_or_default();
    let bad: Vec<&Value> = covers
        .iter()
        .filter(|c| c[2] == "timeout" || c[2].as_str().is_some_and(|w| w.starts_with("no-cover")))
        .collect();
    check(
        bad.is_empty(),
        &format!("no still's cover went by its time-out or was missing ({bad:?})"),
        s,
    )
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
        h >= 54.0 + 7.0 * 44.0 + 2.0 * 26.0,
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
