//! The window at small, portrait and short sizes (audit 2026-12-06, issue #19, findings 20, 31, 32, 40, 41, 42 and 47
//! to 50). Each check reads where the window's parts sit (`layout` in the state, logical pixels, from Slint) and
//! takes a shot of Slint's own drawing for the eye (`--shots <folder>` keeps them).
//!
//! - `layout-small`: with history, ten bookmark folders, a download and an extension pinned to the toolbar, at 560 x 400 (the
//!   smallest window), 560 x 720 (portrait), 900 x 400 (short) and 900 x 640: the tools never cover the sidebar and the
//!   address field keeps its room (pinned buttons that do not fit are left out), the tab list keeps most of its room
//!   beside the bookmarks, the find bar's Close stays right of Next, each internal page's close button (and the
//!   history's ranges) stay on the page, a short history page scrolls its head, and the centered bar's list ends in the
//!   window (it scrolls when it is longer). Then with a terminal docked right and two terminal tabs: the header's chips
//!   end left of its close button, and the pages at the page width the panel leaves. Then docked at the bottom on a
//!   short window (the page 140 px tall) and docked right on the smallest window (the page 240 px wide): the install
//!   dialog of an extension with a long list stays in the page, its Add and Cancel in it with the details open, and
//!   Cancel takes a click.

use std::path::Path;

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

/// Resizes the window to `lw` x `lh` logical pixels and waits for it.
fn resize(run: &mut Run, lw: f64, lh: f64) -> Result<Value, String> {
    let scale = run
        .state()
        .and_then(|s| s["ui"]["scale"].as_f64())
        .unwrap_or(1.0);
    let (w, h) = ((lw * scale).round() as i64, (lh * scale).round() as i64);
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    run.wait_for(&format!("the window at {lw} x {lh}"), WAIT, |s| {
        let got = |i: usize| s["ui"]["window"][i].as_i64().unwrap_or(-100);
        (got(0) - w).abs() <= 2 && (got(1) - h).abs() <= 2
    })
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
    let shared = h - 40.0 - 38.0 - 30.0;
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
    let (next, close) = (
        f(&lay(&s)["find_next_right"]),
        f(&lay(&s)["find_close_left"]),
    );
    let (w, _) = logical(&s);
    check(
        close >= next + 2.0 && close <= w,
        &format!(
            "{name}: the find bar's Close ({close}) is right of Next ({next}) and in the window"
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

/// One internal page: open, its head's close button (and the history's ranges) on the page, a shot, closed.
fn check_page(
    run: &mut Run,
    dir: &Path,
    name: &str,
    page: &str,
    open: Value,
    is_open: impl Fn(&Value) -> bool,
    close: Value,
) -> Result<(), String> {
    run.cmd(open)?;
    run.wait_for(&format!("{name}: the {page} page"), WAIT, |s| {
        is_open(s) && s["overlay"]["phase"] == "still"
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
        let list = f(&l["history_list_h"]);
        check(
            l["history_head_scrolls"] == true || list >= 150.0,
            &format!(
                "{name}: the history's list keeps {list} px (or its head scrolls: {})",
                l["history_head_scrolls"]
            ),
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

/// The four internal pages.
fn check_pages(run: &mut Run, dir: &Path, name: &str) -> Result<(), String> {
    check_page(
        run,
        dir,
        name,
        "history",
        json!({"do": "key", "key": "ctrl+h"}),
        history_open,
        json!({"do": "history-close"}),
    )?;
    check_page(
        run,
        dir,
        name,
        "downloads",
        json!({"do": "downloads"}),
        |s| s["downloads"]["open"] == true,
        json!({"do": "downloads"}),
    )?;
    check_page(
        run,
        dir,
        name,
        "shield",
        json!({"do": "shield"}),
        |s| s["adblock"]["open"] == true,
        json!({"do": "shield-close"}),
    )?;
    check_page(
        run,
        dir,
        name,
        "extensions",
        json!({"do": "extensions"}),
        |s| s["extensions"]["open"] == true,
        json!({"do": "ext-close"}),
    )
}

/// The centered bar with every visit listed: its list ends in the window, and scrolls when it is longer.
fn check_omni(run: &mut Run, dir: &Path, name: &str) -> Result<(), String> {
    run.key("ctrl+l")?;
    run.wait_for(&format!("{name}: the centered bar"), WAIT, |s| {
        s["omni"]["state"] == "open" && s["omni"]["focused"] == true
    })?;
    run.cmd(json!({"do": "type-here", "text": "page a"}))?;
    run.wait_for(&format!("{name}: the bar's rows"), WAIT, |s| {
        f(&s["omni"]["box"][3]) > 120.0
    })?;
    // Down to the last row: the list scrolls it into view.
    for _ in 0..12 {
        run.cmd(json!({"do": "press", "key": "down"}))?;
    }
    let path = dir.join(format!("{name}-omni.png"));
    let want = path.to_string_lossy().to_string();
    let t0 = std::time::Instant::now();
    let s = loop {
        let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
        if f(&s["omni"]["shown"]) >= 0.999 || t0.elapsed() > std::time::Duration::from_secs(3) {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    };
    let (_, h) = logical(&s);
    let bottom = f(&lay(&s)["omni_bottom"]);
    check(
        bottom <= h - 8.0,
        &format!("{name}: the centered bar's list ends at {bottom}, inside the window ({h})"),
        &s,
    )?;
    println!(
        "  {name}: the bar's list ends at {bottom:.0} of {h:.0} (scrolls: {}), {}",
        lay(&s)["omni_scrolls"],
        path.display()
    );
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
    let ext = long_fixture()?;
    let ext_path = ext.path().to_string_lossy().to_string();
    // A second copy, never added: its dialog is the one checked on the small pages.
    let other = long_fixture()?;
    let other_path = other.path().to_string_lossy().to_string();
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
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
    // The extension, installed through its dialog's own Add button.
    run.cmd(json!({"do": "extensions"}))?;
    run.wait_for("the extensions page", WAIT, |s| {
        s["extensions"]["open"] == true
    })?;
    run.cmd(json!({"do": "ext-install", "text": ext_path}))?;
    run.wait_for("the install dialog", WAIT, |s| {
        s["extensions"]["dialog_drawn"] == true && s["extensions"]["dialog"]["mode"] == "prompt"
    })?;
    run.cmd(json!({"do": "dialog-click", "yes": true}))?;
    run.wait_for("the extension installed", WAIT, |s| {
        s["extensions"]["entries"][0]["engine_id"].is_string() && s["extensions"]["busy"] == false
    })?;
    // A new extension with an action is pinned to the toolbar.
    run.wait_for("the extension's button", WAIT, |s| {
        s["layout"]["pinned"].as_i64() == Some(1)
    })?;
    run.cmd(json!({"do": "ext-close"}))?;
    run.wait_for("the extensions page closed", WAIT, |s| {
        s["extensions"]["open"] != true && s["overlay"]["phase"] == "live"
    })?;

    for (name, lw, lh) in [
        ("min", 560.0, 400.0),
        ("portrait", 560.0, 720.0),
        ("short", 900.0, 400.0),
        ("wide", 900.0, 640.0),
    ] {
        let s = resize(&mut run, lw, lh)?;
        check_park(&s)?;
        check_top_row(&s, name)?;
        check_sidebar(&s, name)?;
        // The one pinned button: left out on the smallest window (the field keeps its room), shown on a wide one.
        let shown = lay(&s)["pinned_shown"].as_i64().unwrap_or(-1);
        if lw >= 900.0 && shown != 1 {
            return Err(format!("{name}: the pinned button is not shown ({shown})"));
        }
        shot(&mut run, &dir, &format!("{name}-main"), "colours", true)?;
        check_find(&mut run, &dir, name)?;
        check_pages(&mut run, &dir, name)?;
        check_omni(&mut run, &dir, name)?;
    }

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
    for (name, lw, lh) in [("term-wide", 900.0, 640.0), ("term-min", 560.0, 400.0)] {
        resize(&mut run, lw, lh)?;
        run.cmd(json!({"do": "term-dock", "place": "right"}))?;
        let s = run.wait_for(&format!("{name}: docked right"), WAIT, |s| {
            s["term"]["place"] == "right" && s["term"]["docked"] == true
        })?;
        check_term_header(&s, name)?;
        check_top_row(&s, name)?;
        shot(&mut run, &dir, &format!("{name}-main"), "colours", true)?;
        check_pages(&mut run, &dir, name)?;
        if lw < 900.0 {
            // The page as narrow as it gets beside the panel: the dialog stays in it.
            check_dialog(&mut run, &dir, name, &other_path)?;
        }
    }
    // Docked at the bottom of a short window: a page 140 px tall.
    resize(&mut run, 900.0, 400.0)?;
    run.cmd(json!({"do": "term-dock", "place": "bottom"}))?;
    let s = run.wait_for("term-short: docked at the bottom", WAIT, |s| {
        s["term"]["place"] == "bottom" && s["term"]["docked"] == true
    })?;
    check_term_header(&s, "term-short")?;
    shot(&mut run, &dir, "term-short-main", "colours", true)?;
    check_pages(&mut run, &dir, "term-short")?;
    check_dialog(&mut run, &dir, "term-short", &other_path)?;
    let s = run.state().ok_or("no state")?;
    check_park(&s)?;
    run.quit()
}
