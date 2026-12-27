//! The window at small, portrait and short sizes (audit 2026-12-06, issue #19, findings 20, 31, 32, 40, 41, 42 and 47
//! to 50). Each check reads where the window's parts sit (`layout` in the state, logical pixels, from Slint) and
//! takes a shot of Slint's own drawing for the eye (`--shots <folder>` keeps them).
//!
//! - `layout-small`: with history, ten bookmark folders, a download and three extensions pinned to the toolbar, at 560 x
//!   416 (the smallest window), 560 x 720 (portrait), 900 x 416 (short) and 900 x 640: the tools never cover the sidebar
//!   and the address field keeps its room (pinned buttons that do not fit are left out: 2 of 3 on the smallest window,
//!   and a widening window never shows fewer; review of PR 20), the tab list keeps most of its room
//!   beside the bookmarks, the find bar's Close stays right of Next, each internal page's close button (and the
//!   history's ranges, a download's buttons, an extension's switch) stay on the page, a short history page scrolls its
//!   head and a tall one keeps it put (a click on it reaches no visit under it), and the centered bar's list ends in the
//!   window (it scrolls when it is longer, the selected row in view, new text back to its top). Then with a terminal
//!   docked right and two terminal tabs: the header's chips end left of its close button, and the pages at the page width
//!   the panel leaves. Then docked at the bottom on a short window (the page 140 px tall) and docked right on the
//!   smallest window (the page 240 px wide): the install dialog of an extension with a long list stays in the page, its
//!   Add and Cancel in it with the details open, and Cancel takes a click; there the folded Dock chip's menu opens inside
//!   the panel and docks it.
//! - `layout-fit` (audit 2026-12-07, findings 12, 29 and 37): the bookmark menu, the address field's suggestions and
//!   the settings page's section list fit the smallest and the shortest page area.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ext::fixture;
use crate::pages::{shot, shots_dir};
use crate::tabs::{WAIT, check, front_title, start, typed};
use crate::{Ctx, Run, check_park};

/// The terminal's first prompt can take a while on a cold machine.
const SHELL_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// A little room for rounding to whole device pixels.
const SLACK: f64 = 1.0;

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn lay(s: &Value) -> &Value {
    &s["layout"]
}

/// The window's logical size.
fn logical(s: &Value) -> (f64, f64) {
    let scale = f(&s["ui"]["scale"]).max(0.5);
    (
        f(&s["ui"]["window"][0]) / scale,
        f(&s["ui"]["window"][1]) / scale,
    )
}

/// The page area's right and bottom ends (logical).
fn page_end(s: &Value) -> (f64, f64) {
    let p = &lay(s)["page"];
    (f(&p[0]) + f(&p[2]), f(&p[1]) + f(&p[3]))
}

/// The page area's left end (logical).
fn page_start(s: &Value) -> f64 {
    f(&lay(s)["page"][0])
}

/// Resizes the window to `lw` x `lh` logical pixels and waits for it.
pub(crate) fn resize(run: &mut Run, lw: f64, lh: f64) -> Result<Value, String> {
    let scale = run
        .state()
        .and_then(|s| s["ui"]["scale"].as_f64())
        .unwrap_or(1.0);
    let (w, h) = ((lw * scale).round() as i64, (lh * scale).round() as i64);
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    run.wait_for(&format!("the window at {lw} x {lh}"), WAIT, |s| {
        let got = |i: usize| s["ui"]["window"][i].as_i64().unwrap_or(-100);
        (got(0) - w).abs() <= 2 && (got(1) - h).abs() <= 2
    })?;
    at_rest(run)
}

/// The address pill eases to its place (150 ms), and the parked window draws only when asked: shots are taken until
/// the field's box is the same in two of them 200 ms apart.
fn at_rest(run: &mut Run) -> Result<Value, String> {
    let path = run
        .profile
        .as_ref()
        .ok_or("no profile")?
        .path()
        .join("at-rest.png")
        .to_string_lossy()
        .to_string();
    let field = |s: &Value| (f(&lay(s)["field_x"]), f(&lay(s)["field_w"]));
    let t0 = Instant::now();
    let mut s = run.cmd(json!({"do": "snapshot", "path": path}))?;
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let next = run.cmd(json!({"do": "snapshot", "path": path}))?;
        if field(&next) == field(&s) {
            return Ok(next);
        }
        check(
            t0.elapsed() < WAIT,
            &format!(
                "the address field came to rest (at {:?} then {:?})",
                field(&s),
                field(&next)
            ),
            &next,
        )?;
        s = next;
    }
}

/// The top row: the tools between the sidebar and the window buttons (or in the sidebar's top), the field left of them.
fn check_top_row(s: &Value, name: &str) -> Result<(), String> {
    let l = lay(s);
    let (side, tools_x, tools_r, buttons) = (
        f(&l["side_right"]),
        f(&l["tools_x"]),
        f(&l["tools_right"]),
        f(&l["buttons_x"]),
    );
    let (field_x, field_w) = (f(&l["field_x"]), f(&l["field_w"]));
    let in_side = l["tools_in_side"] == true;
    if in_side {
        // In the sidebar's top, clear of its collapse button (24 px, 8 px from its right end).
        check(
            tools_x >= 0.0 && tools_r <= side - 32.0 + SLACK,
            &format!(
                "{name}: the tools ({tools_x} to {tools_r}) sit in the sidebar's top, left of its button (sidebar to {side})"
            ),
            s,
        )?;
    } else {
        check(
            tools_x >= side - SLACK && tools_r <= buttons + SLACK,
            &format!(
                "{name}: the tools ({tools_x} to {tools_r}) sit between the sidebar ({side}) and the window buttons ({buttons})"
            ),
            s,
        )?;
    }
    let end = if in_side { buttons } else { tools_x };
    check(
        field_w >= 0.0 && field_x + field_w <= end + SLACK,
        &format!(
            "{name}: the field ({field_x}, {field_w} wide) ends left of the tools or the window buttons ({end})"
        ),
        s,
    )?;
    // A usable field at every size: the row folds Forward and Reload, then moves the tools, before it gets narrower.
    check(
        field_w >= 110.0,
        &format!("{name}: the address field is {field_w} wide, at least 110"),
        s,
    )?;
    println!(
        "  {name}: field {field_w:.0} wide (folded {}, tools in the sidebar {in_side}), {} of {} pinned buttons shown",
        l["bar_folded"], l["pinned_shown"], l["pinned"]
    );
    Ok(())
}

/// The tab list keeps at least half of what it shares with the bookmarks.
fn check_sidebar(s: &Value, name: &str) -> Result<(), String> {
    let (_, h) = logical(s);
    // The top row, the bookmarks' header and the foot's two rows (Settings, Collapse); the new tab row is in the tab
    // list, under the last tab.
    let shared = h - 40.0 - 30.0 - 70.0;
    let list = f(&lay(s)["tab_list_h"]);
    check(
        list >= shared * 0.5 - SLACK,
        &format!("{name}: the tab list keeps {list} of {shared} beside the bookmarks"),
        s,
    )
}

/// The find bar: Close right of Next.
fn check_find(run: &mut Run, dir: &Path, name: &str) -> Result<(), String> {
    run.cmd(json!({"do": "find", "text": "page"}))?;
    let s = run.wait_for(&format!("{name}: the find bar"), WAIT, |s| {
        s["find"]["open"] == true
    })?;
    let l = lay(&s);
    let (next, close, close_r, bar_r) = (
        f(&l["find_next_right"]),
        f(&l["find_close_left"]),
        f(&l["find_close_right"]),
        f(&l["find_bar_right"]),
    );
    let (w, _) = logical(&s);
    // Close wholly on the bar, and the bar in the window (review of PR 20, 8).
    check(
        close >= next + 2.0 && close_r > close && close_r <= bar_r + SLACK && bar_r <= w + SLACK,
        &format!(
            "{name}: the find bar's Close ({close} to {close_r}) is right of Next ({next}) and on the bar (to {bar_r}, window {w})"
        ),
        &s,
    )?;
    shot(run, dir, &format!("{name}-find"), "colours", true)?;
    run.cmd(json!({"do": "find-close"}))?;
    run.wait_for(&format!("{name}: the find bar closed"), WAIT, |s| {
        s["find"]["open"] != true
    })?;
    Ok(())
}

/// The history's head as the visits scroll (review of PR 20, 1 and 4). It moves with them on a short page and stays
/// put otherwise (`want_short` pins which, where the size says). On a tall page, a click on the head's empty gap with a
/// visit under it opens nothing and deletes nothing. The list is scrolled back to its top after.
fn check_history_scroll(
    run: &mut Run,
    dir: &Path,
    name: &str,
    s: &Value,
    want_short: Option<bool>,
) -> Result<(), String> {
    let l = lay(s);
    let short = l["history_head_scrolls"] == true;
    if let Some(want) = want_short {
        check(
            short == want,
            &format!("{name}: the history's head scrolls with the visits: {short}, want {want}"),
            s,
        )?;
    }
    let p = &l["page"];
    let (px, py, pw, ph) = (f(&p[0]), f(&p[1]), f(&p[2]), f(&p[3]));
    let at = |v: f64| v.round() as i64;
    run.cmd(
        json!({"do": "wheel-at", "x": at(px + pw / 2.0), "y": at(py + ph - 12.0), "dy": -240}),
    )?;
    let scrolled = run.wait_for(
        &format!("{name}: the visits scrolled"),
        Duration::from_secs(2),
        |s| f(&lay(s)["history_scrolled"]) > 0.5,
    );
    let s = match scrolled {
        Ok(s) => s,
        // A tall page with every visit in view: nothing scrolls, so the head cannot move.
        Err(_) if !short => {
            println!("  {name}: the history has no room to scroll");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let l = lay(&s);
    let (top, by) = (f(&l["history_head_top"]), f(&l["history_scrolled"]));
    if short {
        check(
            top < py - 0.5,
            &format!(
                "{name}: the short page's head moved up with the visits (its top {top}, the page's {py}, scrolled {by})"
            ),
            &s,
        )?;
    } else {
        check(
            (top - py).abs() <= SLACK,
            &format!(
                "{name}: the head stays at the page's top ({top}, the page's {py}) as the visits scroll {by}"
            ),
            &s,
        )?;
        // The gap's place in the list's content: a visit is under it once it lies past the head and the first day's
        // title.
        let head_h = ph - f(&l["history_list_h"]);
        let (gx, gy) = (f(&l["history_gap"][0]), f(&l["history_gap"][1]));
        if gy - py + by >= head_h + 40.0 {
            let url = s["url"].clone();
            let visits = |s: &Value| {
                s["records"]["history"]["entries"]
                    .as_array()
                    .map_or(0, Vec::len)
            };
            let n = visits(&s);
            run.cmd(json!({"do": "click-at", "x": at(gx), "y": at(gy)}))?;
            // The click's callbacks run on a later turn of the app's loop: one more round trip, then a look.
            std::thread::sleep(Duration::from_millis(300));
            run.cmd(json!({"do": "snapshot", "path": dir.join(format!("{name}-history-head-click.png")).to_string_lossy()}))?;
            std::thread::sleep(Duration::from_millis(200));
            let s = run.state().ok_or("no state")?;
            check(
                history_open(&s) && s["url"] == url && visits(&s) == n,
                &format!(
                    "{name}: a click on the head's gap at ({gx}, {gy}) over a visit opened or deleted nothing (history open {}, url {} was {url}, {} visits were {n})",
                    history_open(&s),
                    s["url"],
                    visits(&s)
                ),
                &s,
            )?;
            println!("  {name}: a click on the history's head over a scrolled visit did nothing");
        } else {
            println!("  {name}: no visit under the history's head after the scroll");
        }
    }
    run.cmd(
        json!({"do": "wheel-at", "x": at(px + pw / 2.0), "y": at(py + ph - 12.0), "dy": 100_000}),
    )?;
    run.wait_for(&format!("{name}: the visits back at the top"), WAIT, |s| {
        f(&lay(s)["history_scrolled"]) <= 0.5
    })?;
    Ok(())
}

/// One internal page: open, its head's close button (and the history's ranges, its head as it scrolls; a download's
/// buttons; an extension's column and switch) on the page, a shot, closed.
#[allow(clippy::too_many_arguments)]
fn check_page(
    run: &mut Run,
    dir: &Path,
    name: &str,
    page: &str,
    open: Value,
    is_open: impl Fn(&Value) -> bool,
    close: Value,
    want_short: Option<bool>,
) -> Result<(), String> {
    run.cmd(open)?;
    run.wait_for(&format!("{name}: the {page} page"), WAIT, |s| {
        // Its own tab (2026-12-12): nothing of a web page to cover.
        is_open(s) && s["overlay"]["phase"] == "live"
    })?;
    let got = shot(run, dir, &format!("{name}-{page}"), "page_colours", false)?;
    let s = got.state;
    let (right, _) = page_end(&s);
    let close_r = f(&lay(&s)["head_close_right"]);
    check(
        close_r > 0.0 && close_r <= right + SLACK,
        &format!(
            "{name}: the {page} page's close button ends at {close_r}, on the page (to {right})"
        ),
        &s,
    )?;
    if page == "history" {
        let l = lay(&s);
        let acts = f(&l["history_actions_right"]);
        check(
            acts > 0.0 && acts <= right + SLACK,
            &format!("{name}: the history's ranges end at {acts}, on the page (to {right})"),
            &s,
        )?;
        check_history_scroll(run, dir, name, &s, want_short)?;
    }
    // Review of PR 20, 9: the first download's buttons, the first extension's text column and switch on the page.
    let on_page = |key: &str, what: &str| {
        let r = f(&lay(&s)[key]);
        check(
            r > 0.0 && r <= right + SLACK,
            &format!("{name}: {what} ends at {r}, on the page (to {right})"),
            &s,
        )
    };
    if page == "downloads" {
        on_page("dl_acts_right", "the first download's buttons")?;
    }
    if page == "extensions" {
        on_page("ext_info_right", "the first extension's text and buttons")?;
        on_page("ext_switch_right", "the first extension's switch")?;
    }
    if page == "shield" {
        // PR 21: the About block's Slint badge stays on a narrow page (it shrinks with the column).
        let b = &lay(&s)["badge"];
        let r = f(&b[0]) + f(&b[2]);
        check(
            f(&b[2]) > 0.0 && f(&b[0]) >= page_start(&s) - SLACK && r <= right + SLACK,
            &format!("{name}: the Slint badge ends at {r}, on the page (to {right})"),
            &s,
        )?;
    }
    run.cmd(close)?;
    run.wait_for(&format!("{name}: the {page} page closed"), WAIT, |s| {
        !is_open(s)
    })?;
    Ok(())
}

fn history_open(s: &Value) -> bool {
    let h = &s["records"]["history"];
    !h.is_null() && h["loaded"] == true
}

/// The four internal pages (`want_short`: whether the history's head must scroll with its visits at this size).
fn check_pages(
    run: &mut Run,
    dir: &Path,
    name: &str,
    want_short: Option<bool>,
) -> Result<(), String> {
    check_page(
        run,
        dir,
        name,
        "history",
        json!({"do": "key", "key": "ctrl+h"}),
        history_open,
        json!({"do": "history-close"}),
        want_short,
    )?;
    check_page(
        run,
        dir,
        name,
        "downloads",
        json!({"do": "downloads"}),
        |s| s["downloads"]["open"] == true,
        json!({"do": "key", "key": "ctrl+w"}),
        None,
    )?;
    check_page(
        run,
        dir,
        name,
        "shield",
        json!({"do": "shield"}),
        |s| s["adblock"]["open"] == true,
        json!({"do": "shield-close"}),
        None,
    )?;
    check_page(
        run,
        dir,
        name,
        "extensions",
        json!({"do": "extensions"}),
        |s| s["extensions"]["open"] == true,
        json!({"do": "ext-close"}),
        None,
    )
}

/// The rows in the centered bar's list: the open tabs that match, then the records.
fn omni_rows(s: &Value) -> usize {
    let r = &s["records"];
    r["tab_hits"].as_array().map_or(0, Vec::len) + r["suggestions"].as_array().map_or(0, Vec::len)
}

/// A snapshot once the centered bar is fully shown (or after 3 s).
fn omni_shot(run: &mut Run, path: &Path) -> Result<Value, String> {
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    loop {
        let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
        if f(&s["omni"]["shown"]) >= 0.999 || t0.elapsed() > Duration::from_secs(3) {
            return Ok(s);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The centered bar with every visit listed: its list ends in the window (16 px above its foot) and scrolls when it
/// is longer, the last row in view once selected (review of PR 20, 6), and new text brings the list's top back
/// (review of PR 20, 5).
fn check_omni(run: &mut Run, dir: &Path, name: &str, lh: f64) -> Result<(), String> {
    run.key("ctrl+l")?;
    run.wait_for(&format!("{name}: the centered bar"), WAIT, |s| {
        s["omni"]["state"] == "open" && s["omni"]["focused"] == true
    })?;
    run.cmd(json!({"do": "type-here", "text": "page a"}))?;
    run.wait_for(&format!("{name}: the bar's rows"), WAIT, |s| {
        f(&s["omni"]["box"][3]) > 120.0 && omni_rows(s) >= 2
    })?;
    // The tabs' rows come at once, the records' a moment later: the count once it settles.
    std::thread::sleep(Duration::from_millis(500));
    let n = omni_rows(&run.state().ok_or("no state")?);
    // Down to the last row: the list scrolls it into view.
    for _ in 0..n {
        run.cmd(json!({"do": "press", "key": "down"}))?;
    }
    let last = n
        .checked_sub(1)
        .ok_or_else(|| format!("{name}: the bar's rows went away"))?;
    run.wait_for(
        &format!("{name}: the last of {n} rows selected"),
        WAIT,
        |s| s["records"]["suggest_selected"].as_u64() == Some(last as u64),
    )?;
    let path = dir.join(format!("{name}-omni.png"));
    let s = omni_shot(run, &path)?;
    let (_, h) = logical(&s);
    let l = lay(&s);
    let bottom = f(&l["omni_bottom"]);
    check(
        bottom <= h - 16.0 + SLACK,
        &format!("{name}: the centered bar's list ends at {bottom}, 16 px inside the window ({h})"),
        &s,
    )?;
    let (top, view_h) = (f(&l["omni_view_top"]), f(&l["omni_view_h"]));
    let row_top = f(&s["omni"]["rows_y"]) + 34.0 * last as f64;
    check(
        row_top >= top - SLACK && row_top + 34.0 <= top + view_h + SLACK,
        &format!(
            "{name}: the selected row {last} ({row_top} to {}) is in the list's shown part ({top} to {})",
            row_top + 34.0,
            top + view_h
        ),
        &s,
    )?;
    let scrolls = l["omni_scrolls"] == true;
    if lh <= 416.0 {
        check(
            scrolls,
            &format!("{name}: the bar's list of {n} rows scrolls on a window {lh} tall"),
            &s,
        )?;
    }
    println!(
        "  {name}: the bar's list of {n} rows ends at {bottom:.0} of {h:.0} (scrolls: {scrolls}), {}",
        path.display()
    );
    let scrolled = f(&l["omni_scrolled"]);
    if scrolled > 0.5 {
        // One letter less: the same rows, none selected; the best matches at the top come back into view.
        run.cmd(json!({"do": "type-here", "text": "\u{8}"}))?;
        run.wait_for(
            &format!("{name}: the bar's text one letter shorter"),
            WAIT,
            |s| s["omni"]["text"] == "page " && s["records"]["suggest_selected"].is_null(),
        )?;
        std::thread::sleep(Duration::from_millis(500));
        let s = run.state().ok_or("no state")?;
        let n2 = omni_rows(&s);
        let now = f(&lay(&s)["omni_scrolled"]);
        check(
            n2 == n && now <= 0.5,
            &format!(
                "{name}: after typing, the list ({n2} rows, was {n}) is back at its top (scrolled {now}, was {scrolled})"
            ),
            &s,
        )?;
        println!("  {name}: typing brought the bar's list back to its top (from {scrolled:.0})");
    }
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for(&format!("{name}: the bar closed"), WAIT, |s| {
        s["omni"]["state"] == "closed"
    })?;
    Ok(())
}

/// The docked terminal's header: the chips end left of the close button.
fn check_term_header(s: &Value, name: &str) -> Result<(), String> {
    let l = lay(s);
    let (chips, close) = (f(&l["term_chips_right"]), f(&l["term_close_x"]));
    check(
        chips <= close + SLACK,
        &format!(
            "{name}: the terminal header's chips end at {chips}, left of its close button ({close}); folded: {}",
            l["term_folded"]
        ),
        s,
    )
}

/// A box `[x, y, w, h]` inside another (both window coordinates).
fn box_inside(b: &Value, outer: &Value) -> bool {
    let (x, y, w, h) = (f(&b[0]), f(&b[1]), f(&b[2]), f(&b[3]));
    let (ox, oy, ow, oh) = (f(&outer[0]), f(&outer[1]), f(&outer[2]), f(&outer[3]));
    w > 0.0
        && x >= ox - SLACK
        && y >= oy - SLACK
        && x + w <= ox + ow + SLACK
        && y + h <= oy + oh + SLACK
}

/// Opens the dock button's list (PR 28) with a click on the button, and checks it lies inside the panel.
fn open_dock_menu(run: &mut Run, name: &str) -> Result<Value, String> {
    let s = run.state().ok_or("no state")?;
    let c = &lay(&s)["dock_chip"];
    let (x, y) = (f(&c[0]) + f(&c[2]) / 2.0, f(&c[1]) + f(&c[3]) / 2.0);
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    let s = run.wait_for(&format!("{name}: the dock list"), WAIT, |s| {
        f(&lay(s)["term_menu"][2]) > 0.0
    })?;
    let l = lay(&s);
    check(
        box_inside(&l["term_menu"], &l["term"]),
        &format!(
            "{name}: the dock list {} is inside the panel {} (a row: {})",
            l["term_menu"], l["term"], l["term_menu_across"]
        ),
        &s,
    )?;
    Ok(s)
}

/// The middle of item `k` of the dock list (Right, Bottom, Left, Detached), in window coordinates: a column of
/// items, or a row of four in a low panel, 4 px in from the list's edge.
pub fn dock_item(l: &Value, k: usize) -> (f64, f64) {
    let m = &l["term_menu"];
    let (mx, my, mw, mh) = (f(&m[0]), f(&m[1]), f(&m[2]), f(&m[3]));
    let (iw, ih) = (f(&l["term_menu_item"][0]), f(&l["term_menu_item"][1]));
    let k = k as f64;
    if l["term_menu_across"] == true {
        (mx + 4.0 + k * iw + iw / 2.0, my + mh / 2.0)
    } else {
        (mx + mw / 2.0, my + 4.0 + k * ih + ih / 2.0)
    }
}

/// The dock button on the smallest window (review of PR 20, 7; one button since PR 28): its list opens inside the
/// panel, its "Bottom" docks the panel at the bottom; there the list stays inside the lower panel (a row when the
/// panel is too low for the column); and a panel hidden with its list open shows no list when it comes back.
fn check_dock_menu(run: &mut Run, dir: &Path, name: &str) -> Result<(), String> {
    let s = open_dock_menu(run, name)?;
    shot(run, dir, &format!("{name}-dock-menu"), "colours", true)?;
    let (x, y) = dock_item(lay(&s), 1);
    let m = &lay(&s)["term_menu"];
    check(
        box_inside(&json!([x - 1.0, y - 1.0, 2.0, 2.0]), m),
        &format!("{name}: the list's Bottom item ({x}, {y}) is in the list {m}"),
        &s,
    )?;
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    let s = run.wait_for(
        &format!("{name}: docked at the bottom from the list"),
        WAIT,
        |s| {
            s["term"]["place"] == "bottom"
                && s["term"]["docked"] == true
                && f(&lay(s)["term_menu"][2]) <= 0.0
        },
    )?;
    check_term_header(&s, &format!("{name}-bottom"))?;
    let s = open_dock_menu(run, &format!("{name}-bottom"))?;
    shot(
        run,
        dir,
        &format!("{name}-bottom-dock-menu"),
        "colours",
        true,
    )?;
    println!(
        "  {name}-bottom: the dock list {} in a panel {} (a row: {})",
        lay(&s)["term_menu"],
        lay(&s)["term"],
        lay(&s)["term_menu_across"]
    );
    // Hidden with the list open, then shown again: no list.
    run.cmd(json!({"do": "term-hide"}))?;
    run.wait_for(&format!("{name}: the panel hidden"), WAIT, |s| {
        s["term"]["docked"] != true
    })?;
    run.cmd(json!({"do": "term-hide"}))?;
    let s = run.wait_for(&format!("{name}: the panel back"), WAIT, |s| {
        s["term"]["docked"] == true
    })?;
    check(
        f(&lay(&s)["term_menu"][2]) <= 0.0,
        &format!(
            "{name}: the panel came back without its list ({})",
            lay(&s)["term_menu"]
        ),
        &s,
    )?;
    Ok(())
}

/// Installs the extension at `path` through the extensions page's field and its dialog's own Add button (the page is
/// open), and waits until it is the `n`th, pinned to the toolbar.
fn install(run: &mut Run, path: &str, n: usize) -> Result<(), String> {
    run.cmd(json!({"do": "ext-install", "text": path}))?;
    run.wait_for(&format!("the install dialog of extension {n}"), WAIT, |s| {
        s["extensions"]["dialog_drawn"] == true && s["extensions"]["dialog"]["mode"] == "prompt"
    })?;
    run.cmd(json!({"do": "dialog-click", "yes": true}))?;
    run.wait_for(&format!("extension {n} installed"), WAIT, |s| {
        s["extensions"]["entries"]
            .as_array()
            .is_some_and(|e| e.len() == n && e.iter().all(|x| x["engine_id"].is_string()))
            && s["extensions"]["busy"] == false
    })?;
    // A new extension with an action is pinned to the toolbar.
    run.wait_for(&format!("extension {n}'s button"), WAIT, |s| {
        s["layout"]["pinned"].as_u64() == Some(n as u64)
    })?;
    Ok(())
}

/// The window made wider step by step on a short window (review of PR 20, 2): the pinned buttons shown never fall,
/// and once the tools sit in the row the bar keeps Reload.
fn check_widths(run: &mut Run) -> Result<(), String> {
    let mut before = 0;
    for lw in [
        560.0, 600.0, 640.0, 680.0, 700.0, 720.0, 760.0, 800.0, 900.0,
    ] {
        let s = resize(run, lw, 416.0)?;
        let name = format!("sweep-{lw}");
        check_top_row(&s, &name)?;
        let l = lay(&s);
        let shown = l["pinned_shown"].as_i64().unwrap_or(-1);
        check(
            shown >= before,
            &format!("{name}: {shown} pinned buttons shown, {before} at the narrower size"),
            &s,
        )?;
        check(
            l["tools_in_side"] == true || l["bar_reload"] == true,
            &format!("{name}: the tools in the row and the bar keeps Reload"),
            &s,
        )?;
        before = shown;
    }
    Ok(())
}

/// An install of `ext` through the extensions page's field: its dialog stays in the page area with Add and Cancel
/// in it, the details open too, and Cancel takes a click. The extensions page is closed again after.
fn check_dialog(run: &mut Run, dir: &Path, name: &str, ext: &str) -> Result<(), String> {
    run.cmd(json!({"do": "extensions"}))?;
    run.wait_for(&format!("{name}: the extensions page"), WAIT, |s| {
        s["extensions"]["open"] == true
    })?;
    run.cmd(json!({"do": "ext-install", "text": ext}))?;
    run.wait_for(&format!("{name}: the install dialog"), WAIT, |s| {
        s["extensions"]["dialog_drawn"] == true && s["extensions"]["dialog"]["mode"] == "prompt"
    })?;
    for details in [false, true] {
        if details {
            run.cmd(json!({"do": "dialog-details"}))?;
        }
        let what = if details { "dialog-details" } else { "dialog" };
        let got = shot(run, dir, &format!("{name}-{what}"), "colours", true)?;
        let s = got.state;
        let p = &lay(&s)["page"];
        let (px, py) = (f(&p[0]), f(&p[1]));
        let (right, bottom) = page_end(&s);
        let inside = |b: &Value| {
            let (x, y, w, h) = (f(&b[0]), f(&b[1]), f(&b[2]), f(&b[3]));
            w > 0.0
                && x >= px - SLACK
                && y >= py - SLACK
                && x + w <= right + SLACK
                && y + h <= bottom + SLACK
        };
        let x = &s["extensions"];
        check(
            inside(&x["dialog_yes"]) && inside(&x["dialog_no"]),
            &format!(
                "{name} ({what}): Add {} and Cancel {} are in the page area ({px}, {py} to {right}, {bottom})",
                x["dialog_yes"], x["dialog_no"]
            ),
            &s,
        )?;
        let (cy, ch) = (f(&lay(&s)["card_y"]), f(&lay(&s)["card_h"]));
        check(
            cy >= py - SLACK && cy + ch <= bottom + SLACK,
            &format!(
                "{name} ({what}): the card ({cy}, {ch} tall) is in the page area ({py} to {bottom})"
            ),
            &s,
        )?;
        println!(
            "  {name} ({what}): card {ch:.0} tall in a {:.0} page, text scrolls: {}",
            bottom - py,
            lay(&s)["card_scrolls"]
        );
    }
    run.cmd(json!({"do": "dialog-click", "yes": false}))?;
    run.wait_for(&format!("{name}: the dialog closed by Cancel"), WAIT, |s| {
        s["extensions"]["dialog_drawn"] != true
    })?;
    run.cmd(json!({"do": "ext-close"}))?;
    run.wait_for(&format!("{name}: the extensions page closed"), WAIT, |s| {
        s["extensions"]["open"] != true
    })?;
    Ok(())
}

/// The probe extension with a long list: forty sites in its host permissions.
fn long_fixture() -> Result<tempfile::TempDir, String> {
    let ext = fixture()?;
    let manifest = ext.path().join("manifest.json");
    let text = std::fs::read_to_string(&manifest).map_err(|e| format!("the manifest: {e}"))?;
    let mut m: Value = serde_json::from_str(&text).map_err(|e| format!("the manifest: {e}"))?;
    let hosts: Vec<String> = (1..=40)
        .map(|i| format!("https://site-{i}.example.com/*"))
        .collect();
    m["host_permissions"] = json!(hosts);
    std::fs::write(&manifest, m.to_string()).map_err(|e| format!("the manifest: {e}"))?;
    Ok(ext)
}

/// `layout-small`.
pub fn small(ctx: &Ctx) -> Result<(), String> {
    // Three extensions pinned (more than the sidebar's top holds on the smallest window), each a copy in its own
    // folder (its own id).
    let exts = [long_fixture()?, fixture()?, fixture()?];
    // Another copy, never added: its dialog is the one checked on the small pages.
    let other = long_fixture()?;
    let other_path = other.path().to_string_lossy().to_string();
    // The toolbar has Downloads and Terminal here (the dock does not hold them), as the widths below were set.
    let mut run = crate::tabs::start_with_toolbar_tools(ctx, "/page-a", "fb-e2e page a")?;
    let dir = shots_dir(ctx, &run)?;
    run.wait_for("the extensions settled", WAIT, |s| {
        s["extensions"]["settle"] == "done"
    })?;

    // Records: twelve visits that match "page a", ten bookmark folders, a download.
    for n in 1..=12 {
        run.cmd(json!({"do": "address", "text": typed(ctx, &format!("/page-a?v={n}"))}))?;
        run.wait_for(&format!("visit {n}"), WAIT, |s| {
            front_title(s, "fb-e2e page a")
                && s["url"]
                    .as_str()
                    .is_some_and(|u| u.ends_with(&format!("?v={n}")))
        })?;
    }
    for n in 1..=10 {
        run.cmd(json!({"do": "bookmark-folder"}))?;
        run.wait_for(&format!("folder {n}"), WAIT, |s| {
            s["records"]["bookmarks"]
                .as_array()
                .is_some_and(|b| b.len() >= n)
        })?;
    }
    run.cmd(json!({"do": "address", "text": typed(ctx, "/file.bin")}))?;
    run.wait_for("the download done", WAIT, |s| {
        s["downloads"]["items"][0]["state"] == "done"
    })?;
    run.cmd(json!({"do": "extensions"}))?;
    run.wait_for("the extensions page", WAIT, |s| {
        s["extensions"]["open"] == true
    })?;
    for (i, ext) in exts.iter().enumerate() {
        install(&mut run, &ext.path().to_string_lossy(), i + 1)?;
    }
    let pinned = exts.len() as i64;
    run.cmd(json!({"do": "ext-close"}))?;
    run.wait_for("the extensions page closed", WAIT, |s| {
        s["extensions"]["open"] != true && s["overlay"]["phase"] == "live"
    })?;

    // Where the history's head must scroll with its visits: never on a tall page.
    for (name, lw, lh, want_short) in [
        ("min", 560.0, 416.0, None),
        ("portrait", 560.0, 720.0, Some(false)),
        ("short", 900.0, 416.0, None),
        ("wide", 900.0, 640.0, Some(false)),
    ] {
        let s = resize(&mut run, lw, lh)?;
        check_park(&s)?;
        check_top_row(&s, name)?;
        check_sidebar(&s, name)?;
        let shown = lay(&s)["pinned_shown"].as_i64().unwrap_or(-1);
        if lw >= 900.0 {
            check(
                shown == pinned,
                &format!("{name}: {shown} of {pinned} pinned buttons shown"),
                &s,
            )?;
        }
        if name == "min" {
            // The sidebar's top holds what fits (PR 28: three tools since the cog took the shield's and the
            // extensions' places, so all three pinned buttons fit; pinned so a layout change shows here). One left
            // out (more pinned than fit) opens no popup from its place (another button sits there).
            check(
                shown == pinned.min(3),
                &format!(
                    "{name}: {shown} of {pinned} pinned buttons shown in the sidebar's top, want {}",
                    pinned.min(3)
                ),
                &s,
            )?;
            if shown < pinned {
                let log = |s: &Value| s["extensions"]["popup_log"].as_array().map_or(0, Vec::len);
                let logged = log(&s);
                run.cmd(json!({"do": "ext-action", "index": shown}))?;
                std::thread::sleep(Duration::from_millis(600));
                let s = run.state().ok_or("no state")?;
                check(
                    s["extensions"]["popup"].is_null() && log(&s) == logged,
                    &format!(
                        "{name}: a click where the left-out button {shown} would be opened no popup"
                    ),
                    &s,
                )?;
                // Whatever sits there may have opened a page: back to the page.
                if !s["internal_page"].is_null() {
                    run.key("escape")?;
                }
                run.wait_for(&format!("{name}: the page live again"), WAIT, |s| {
                    s["internal_page"].is_null() && s["overlay"]["phase"] == "live"
                })?;
            }
        }
        shot(&mut run, &dir, &format!("{name}-main"), "colours", true)?;
        check_find(&mut run, &dir, name)?;
        check_pages(&mut run, &dir, name, want_short)?;
        check_omni(&mut run, &dir, name, lh)?;
    }
    check_widths(&mut run)?;

    // A terminal docked right with two tabs.
    run.key("ctrl+`")?;
    run.wait_for("the terminal", SHELL_WAIT, |s| {
        s["term"]["open"] == true && s["term"]["docked"] == true
    })?;
    run.cmd(json!({"do": "term-new-tab"}))?;
    run.wait_for("two terminal tabs", WAIT, |s| {
        s["term"]["panel"]["tabs"]
            .as_array()
            .is_some_and(|t| t.len() >= 2)
    })?;
    for (name, lw, lh, want_short) in [
        ("term-wide", 900.0, 640.0, Some(false)),
        ("term-min", 560.0, 416.0, None),
    ] {
        resize(&mut run, lw, lh)?;
        run.cmd(json!({"do": "term-dock", "place": "right"}))?;
        let s = run.wait_for(&format!("{name}: docked right"), WAIT, |s| {
            s["term"]["place"] == "right" && s["term"]["docked"] == true
        })?;
        check_term_header(&s, name)?;
        check_top_row(&s, name)?;
        shot(&mut run, &dir, &format!("{name}-main"), "colours", true)?;
        check_pages(&mut run, &dir, name, want_short)?;
        if lw < 900.0 {
            // The page as narrow as it gets beside the panel: the dialog stays in it.
            check_dialog(&mut run, &dir, name, &other_path)?;
            check_dock_menu(&mut run, &dir, name)?;
        }
    }
    // Docked at the bottom of a short window: a page 140 px tall, its history's head scrolls with the visits.
    resize(&mut run, 900.0, 416.0)?;
    run.cmd(json!({"do": "term-dock", "place": "bottom"}))?;
    let s = run.wait_for("term-short: docked at the bottom", WAIT, |s| {
        s["term"]["place"] == "bottom" && s["term"]["docked"] == true
    })?;
    check_term_header(&s, "term-short")?;
    shot(&mut run, &dir, "term-short-main", "colours", true)?;
    check_pages(&mut run, &dir, "term-short", Some(true))?;
    check_dialog(&mut run, &dir, "term-short", &other_path)?;
    let s = run.state().ok_or("no state")?;
    check_park(&s)?;
    run.quit()
}

/// `layout-fit` (audit 2026-12-07, findings 12, 29 and 37): on the smallest window, a bookmark menu with more rows than
/// fit (a page and sixteen folders) stays in the window and scrolls its rows; the address field's suggestion list ends
/// in the window; and with the terminal docked at the bottom of a short window, the settings page lists its sections
/// along the top, every one on the page.
pub fn fit(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let dir = shots_dir(ctx, &run)?;
    for n in 1..=3 {
        run.cmd(json!({"do": "address", "text": typed(ctx, &format!("/page-a?v={n}"))}))?;
        run.wait_for(&format!("visit {n}"), WAIT, |s| {
            s["url"]
                .as_str()
                .is_some_and(|u| u.ends_with(&format!("?v={n}")))
        })?;
    }
    run.cmd(json!({"do": "star"}))?;
    for n in 1..=16 {
        run.cmd(json!({"do": "bookmark-folder"}))?;
        run.wait_for(&format!("folder {n}"), WAIT, |s| {
            s["records"]["bookmarks"]
                .as_array()
                .is_some_and(|b| b.len() > n)
        })?;
    }
    let s = resize(&mut run, 560.0, 416.0)?;
    let (_, lh) = logical(&s);
    let page_row = s["records"]["bookmarks"]
        .as_array()
        .and_then(|b| b.iter().position(|r| r["folder"] == false))
        .ok_or_else(|| format!("no page bookmark: {}", s["records"]["bookmarks"]))?;
    run.cmd(json!({"do": "bookmark-menu", "index": page_row}))?;
    run.wait_for("the bookmark menu", WAIT, |s| {
        s["records"]["bookmark_menu"]
            .as_array()
            .is_some_and(|m| m.len() >= 17)
    })?;
    // Read from the menu's own panel and its rows' scroll area (review of PR 31, 4), not worked out again.
    let s = run.wait_for("the bookmark menu's box", WAIT, |s| {
        f(&lay(s)["bookmark_menu"][1]) > 0.0
    })?;
    let m = &lay(&s)["bookmark_menu"];
    let (y, h, rows_h, view_h) = (f(&m[0]), f(&m[1]), f(&m[2]), f(&m[3]));
    check(
        y >= 4.0 - SLACK && y + h <= lh - 4.0 + SLACK,
        &format!(
            "the bookmark menu ({y} to {}) stays in the window ({lh} tall)",
            y + h
        ),
        &s,
    )?;
    check(
        view_h > 0.0 && view_h <= h + SLACK && rows_h > view_h + SLACK,
        &format!(
            "its rows ({rows_h}) are taller than their scroll area ({view_h}, in a panel {h} tall), so they scroll"
        ),
        &s,
    )?;
    shot(&mut run, &dir, "fit-bookmark-menu", "colours", true)?;
    // A pick past its rows only closes it.
    run.cmd(json!({"do": "bookmark-menu-pick", "item": 999}))?;

    // The address field's suggestions: typed text that matches the visits.
    run.cmd(json!({"do": "keys", "text": "page"}))?;
    let s = run.wait_for("the suggestions", WAIT, |s| {
        s["records"]["suggestions"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    })?;
    let (lw, _) = logical(&s);
    let sg = &lay(&s)["suggest"];
    let (sx, sw) = (f(&sg[0]), f(&sg[1]));
    check(
        sx >= 0.0 && sx + sw <= lw + SLACK,
        &format!("the suggestion list ({sx}, {sw} wide) ends in the window ({lw} wide)"),
        &s,
    )?;
    shot(&mut run, &dir, "fit-suggestions", "colours", true)?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;

    // Settings on a page area too short for its column.
    resize(&mut run, 900.0, 416.0)?;
    run.key("ctrl+`")?;
    run.wait_for("the terminal", SHELL_WAIT, |s| {
        s["term"]["open"] == true && s["term"]["docked"] == true
    })?;
    run.cmd(json!({"do": "term-dock", "place": "bottom"}))?;
    run.wait_for("docked at the bottom", WAIT, |s| {
        s["term"]["place"] == "bottom" && s["term"]["docked"] == true
    })?;
    run.cmd(json!({"do": "settings"}))?;
    std::thread::sleep(Duration::from_millis(300));
    let s = run.wait_for("the settings page", WAIT, |s| s["settings"]["any"] == true)?;
    let (_, page_bottom) = page_end(&s);
    let (it, step) = (&s["settings"]["nav_item"], &s["settings"]["nav_step"]);
    let last = f(&it[1]) + f(&step[1]) * 9.0 + f(&it[3]);
    check(
        s["settings"]["across"] == true && last <= page_bottom + SLACK,
        &format!(
            "a page {} tall lists the sections along the top (across {}), the last ending at {last}, the page at {page_bottom}",
            f(&lay(&s)["page"][3]),
            s["settings"]["across"]
        ),
        &s,
    )?;
    shot(&mut run, &dir, "fit-settings-short", "colours", true)?;
    run.quit()
}

/// `about-slint` (PR 21, audit finding 1): the shield page's About block, scrolled into view, shows Slint's
/// `AboutSlint` badge on the page, with its logo drawn (the upper half of its box has ink and many colours: the SVG
/// was decoded and drawn by this build's renderer), and its first line names the app. At the smallest window the badge
/// still ends on the page. A press on it (Slint's site in a new tab) is checked by a unit test only: the e2e stays off
/// the network.
pub fn about(ctx: &Ctx) -> Result<(), String> {
    // The About text says the notices ship with the app: both files must sit beside the exe, not empty.
    let bin = ctx.exe.parent().ok_or("the exe has no folder")?;
    for name in ["THIRD-PARTY-NOTICES.md", "THIRD-PARTY-CRATES.md"] {
        let len = std::fs::metadata(bin.join(name)).map_or(0, |m| m.len());
        if len == 0 {
            return Err(format!(
                "{name} is missing or empty beside {}",
                ctx.exe.display()
            ));
        }
    }
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    let dir = shots_dir(ctx, &run)?;
    for (lw, lh, name) in [(1000.0, 700.0, "about"), (560.0, 416.0, "about-small")] {
        resize(&mut run, lw, lh)?;
        run.cmd(json!({"do": "shield"}))?;
        run.wait_for(&format!("{name}: the shield page"), WAIT, |s| {
            s["adblock"]["open"] == true && s["overlay"]["phase"] == "live"
        })?;
        run.cmd(json!({"do": "shield-scroll-end"}))?;
        // The scroll lands at the next frame: wait until the badge's box is inside the page area.
        let inside = |s: &Value| {
            let b = &lay(s)["badge"];
            let (right, bottom) = page_end(s);
            f(&b[2]) > 0.0
                && f(&b[3]) > 0.0
                && f(&b[0]) >= page_start(s) - SLACK
                && f(&b[1]) >= f(&lay(s)["page"][1]) - SLACK
                && f(&b[0]) + f(&b[2]) <= right + SLACK
                && f(&b[1]) + f(&b[3]) <= bottom + SLACK
        };
        run.wait_for(&format!("{name}: the Slint badge in view"), WAIT, inside)?;
        let got = shot(
            &mut run,
            &dir,
            &format!("{name}-shield"),
            "page_colours",
            false,
        )?;
        let s = got.state;
        check(
            inside(&s),
            &format!("{name}: the Slint badge is on the page"),
            &s,
        )?;
        let b = &lay(&s)["badge"];
        check(
            f(&b[2]) <= 280.0 + SLACK,
            &format!(
                "{name}: the badge is at most 280 px wide ({} x {})",
                b[2], b[3]
            ),
            &s,
        )?;
        let snap = &s["snapshot"];
        let (ink, colours) = (f(&snap["logo_ink"]), f(&snap["logo_colours"]));
        check(
            ink >= 50.0 && colours >= 24.0,
            &format!("{name}: the Slint logo is drawn (ink {ink} per thousand, {colours} colours)"),
            &s,
        )?;
        check(
            s["adblock"]["about"]
                .as_str()
                .is_some_and(|a| a.starts_with("Flare Browser ")),
            &format!(
                "{name}: the About line names the app ({})",
                s["adblock"]["about"]
            ),
            &s,
        )?;
        println!("  {name}: badge {b}, logo ink {ink}, {colours} colours");
        run.cmd(json!({"do": "shield-close"}))?;
        run.wait_for(&format!("{name}: the shield page closed"), WAIT, |s| {
            s["adblock"]["open"] != true
        })?;
    }
    let s = run.state().ok_or("no state")?;
    check_park(&s)?;
    run.quit()
}
