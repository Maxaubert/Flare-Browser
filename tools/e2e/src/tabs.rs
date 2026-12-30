//! The tab and navigation scenarios (PR 3). Keys and clicks go through the app's own handlers by the e2e
//! hook's `cmd.json` (no input goes through the system: the window is unfocusable and parked). A click a page
//! must see as the person's (a `target=_blank` link) is sent through the DevTools Protocol.
//!
//! - `tabs-open-switch-close`: open three tabs by keyboard, switch by click and by key, close by button and
//!   by key, and close the last one. The order, the tab in front and each view's visibility are checked.
//! - `tabs-nav`: type an address, go back, forward, reload. The address and title are checked each time.
//! - `tabs-popup`: a `target=_blank` click and a `window.open` with a gesture open a tab beside the page; a
//!   `window.open` no click started opens nothing.
//! - `tabs-menu-live`: the tab menu shows over the live page (never a still) and its rows act.
//! - `tabs-layout`: the page view follows the page area after a sidebar collapse and a window resize, and a
//!   hidden tab is placed when it comes to the front.
//! - `tabs-drag-pin`: a drag in the sidebar reorders the tabs; a pinned tab leads and stays in its group.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Ctx, Run, check_park};

pub(crate) const WAIT: Duration = Duration::from_secs(30);

pub(crate) fn tabs(s: &Value) -> Vec<Value> {
    s["tabs"].as_array().cloned().unwrap_or_default()
}

pub(crate) fn ids(s: &Value) -> Vec<String> {
    tabs(s)
        .iter()
        .map(|t| t["id"].as_str().unwrap_or("?").to_string())
        .collect()
}

pub(crate) fn active(s: &Value) -> String {
    s["active"].as_str().unwrap_or("").to_string()
}

/// Every tab's view is visible exactly when its tab is in front (and nothing covers the page). The front
/// tab's view must exist; a hidden tab whose view is not made yet counts as not checked. A blank tab in front
/// shows the new tab page (look pick 10.3E): its view stays hidden, so no view is visible then.
pub(crate) fn views_follow_front(s: &Value) -> bool {
    let front = active(s);
    let newtab = s["newtab"]["open"] == true;
    let live = s["overlay"]["phase"] == "live" && !newtab;
    let all = tabs(s);
    let front_made = all
        .iter()
        .any(|t| t["id"].as_str() == Some(&front) && !t["probe"].is_null());
    front_made
        && all.iter().all(|t| {
            let p = &t["probe"];
            p.is_null() || p["visible"].as_bool() == Some(live && t["id"].as_str() == Some(&front))
        })
}

/// Every tab has its view.
pub(crate) fn all_ready(s: &Value) -> bool {
    tabs(s)
        .iter()
        .all(|t| t["ready"] == true && !t["probe"].is_null())
}

/// The front tab's title is `title`.
pub(crate) fn front_title(s: &Value, title: &str) -> bool {
    s["title"] == title && s["loaded"].as_u64().unwrap_or(0) >= 1
}

pub(crate) fn check(ok: bool, what: &str, s: &Value) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{what}; tabs {:?}, active {}, overlay {}, bar {}",
            ids(s),
            s["active"],
            s["overlay"],
            s["bar"]
        ))
    }
}

/// The address field's text for a test page: the server's address with no scheme, as a person types it.
pub(crate) fn typed(ctx: &Ctx, path: &str) -> String {
    format!("{}{path}", ctx.base.trim_start_matches("http://"))
}

/// Opens a tab by keyboard (Ctrl+T, the address, Enter) and waits for its page.
pub(crate) fn open_tab(run: &mut Run, ctx: &Ctx, path: &str, title: &str) -> Result<Value, String> {
    let before = run.state().map(|s| tabs(&s).len()).unwrap_or(0);
    let s = run.key("ctrl+t")?;
    check(tabs(&s).len() == before + 1, "Ctrl+T opened no tab", &s)?;
    check(
        s["ui"]["address_focused"] == true,
        "the new tab's address field does not hold the keys",
        &s,
    )?;
    check(
        s["ui"]["address"] == "",
        &format!(
            "the new tab's address field shows {} (the tab before's address)",
            s["ui"]["address"]
        ),
        &s,
    )?;
    run.cmd(json!({"do": "address", "text": typed(ctx, path)}))?;
    run.wait_for(&format!("the tab {title}"), WAIT, |s| {
        front_title(s, title) && views_follow_front(s)
    })
}

pub(crate) fn start(ctx: &Ctx, path: &str, title: &str) -> Result<Run, String> {
    let mut run = Run::start(ctx, &format!("{}{path}", ctx.base))?;
    let s = run.wait_for(&format!("the page {title}"), Duration::from_secs(45), |s| {
        front_title(s, title)
    })?;
    check_park(&s)?;
    Ok(run)
}

/// As [`start`], with `settings` written to the profile's `settings.json` first.
pub(crate) fn start_with_settings(
    ctx: &Ctx,
    path: &str,
    title: &str,
    settings: Value,
) -> Result<Run, String> {
    let mut run = Run::start_in(ctx, &format!("{}{path}", ctx.base), |p| {
        std::fs::write(p.join("settings.json"), settings.to_string())
    })?;
    let s = run.wait_for(&format!("the page {title}"), Duration::from_secs(45), |s| {
        front_title(s, title)
    })?;
    check_park(&s)?;
    Ok(run)
}

/// `settings.json` for the scenarios that look at the toolbar's own buttons (2026-12-17): the foot dock holds the tools
/// the toolbar did not have, and not Downloads and Terminal, so the toolbar has them as it did before the dock was
/// settable. (By default the dock holds Downloads and Terminal and the toolbar has neither: `foot-dock-edit`.)
pub(crate) fn toolbar_has_downloads_and_terminal() -> Value {
    json!({"foot_dock": {"items": ["settings", "history", "bookmarks", "shield", "extensions"], "v": 2}})
}

/// As [`start`], with the dock list `toolbar_has_downloads_and_terminal` written first.
pub(crate) fn start_with_toolbar_tools(ctx: &Ctx, path: &str, title: &str) -> Result<Run, String> {
    let mut run = Run::start_in(ctx, &format!("{}{path}", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            toolbar_has_downloads_and_terminal().to_string(),
        )
    })?;
    let s = run.wait_for(&format!("the page {title}"), Duration::from_secs(45), |s| {
        front_title(s, title)
    })?;
    check_park(&s)?;
    Ok(run)
}

/// `tabs-open-switch-close`.
pub fn open_switch_close(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    let s = open_tab(&mut run, ctx, "/page-c", "fb-e2e page c")?;
    check(
        ids(&s) == ["t1", "t2", "t3"],
        "the order after three opens",
        &s,
    )?;
    check(active(&s) == "t3", "the newest tab is in front", &s)?;
    let s = run.wait_for("every view made", WAIT, all_ready)?;
    check(views_follow_front(&s), "only the front view is visible", &s)?;
    check(s["controllers"] == 3, "one view per tab", &s)?;

    // The engine's small picture of a page is read (a JPEG). The state is written on a command, so it is asked again.
    let t0 = std::time::Instant::now();
    loop {
        let s = run.cmd(json!({"do": "noop"}))?;
        if tabs(&s).iter().any(|t| t["pictured"] == true) {
            break;
        }
        check(t0.elapsed() < WAIT, "no tab got its small picture", &s)?;
        std::thread::sleep(Duration::from_millis(100));
    }
    // A click on the first row.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    let s = run.wait_for("t1 in front", WAIT, |s| {
        active(s) == "t1" && front_title(s, "fb-e2e page a") && views_follow_front(s)
    })?;
    check_park(&s)?;
    // Ctrl+Tab goes to the tab used before (t3) once Ctrl is let go, Ctrl+2 to the second row.
    run.key("ctrl+tab")?;
    let s = run.wait_for("the walk under way", WAIT, |s| s["walking"] == true)?;
    check(active(&s) == "t1", "the page stays while Ctrl is held", &s)?;
    run.cmd(json!({"do": "ctrl-up"}))?;
    run.wait_for("Ctrl+Tab to t3", WAIT, |s| {
        active(s) == "t3" && views_follow_front(s)
    })?;
    run.key("ctrl+2")?;
    run.wait_for("Ctrl+2 to t2", WAIT, |s| {
        active(s) == "t2" && views_follow_front(s)
    })?;
    // The close button of the second row (t2, in front): the tab used last before it (t3, also its right neighbour) takes the front.
    run.cmd(json!({"do": "close", "index": 1}))?;
    run.wait_for("t2 closed", WAIT, |s| {
        ids(s) == ["t1", "t3"] && active(s) == "t3" && views_follow_front(s)
    })?;
    // Its view stays on the screen until t3's is painted, then goes.
    run.wait_for("the closed tab's view gone", WAIT, |s| {
        s["controllers"] == 2
    })?;
    // Ctrl+W twice: the last tab is replaced by a fresh one.
    run.key("ctrl+w")?;
    run.wait_for("t3 closed", WAIT, |s| ids(s) == ["t1"] && active(s) == "t1")?;
    run.key("ctrl+w")?;
    let s = run.wait_for("a fresh tab after the last one closed", WAIT, |s| {
        ids(s) == ["t4"] && active(s) == "t4" && s["controllers"] == 1
    })?;
    check(
        s["bar"]["address"] == "" && s["ui"]["address"] == "" && s["ui"]["address_focused"] == true,
        "the fresh tab is blank with the keys in its address field",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `tabs-nav`.
pub fn navigate(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/nav-1", "fb-e2e nav 1")?;
    let nav1 = format!("{}/nav-1", ctx.base);
    let nav2 = format!("{}/nav-2", ctx.base);
    let at = |s: &Value, url: &str, title: &str| {
        front_title(s, title)
            && s["url"].as_str().is_some_and(|u| u.starts_with(url))
            && s["bar"]["address"]
                .as_str()
                .is_some_and(|u| u.starts_with(url))
    };
    // Ctrl+L opens the centered bar with the keys (PR 13; `omni-bar` tests it), Escape closes it; then the address
    // typed into the toolbar's field and Enter.
    run.key("ctrl+l")?;
    run.wait_for("Ctrl+L gives the centered bar the keys", WAIT, |s| {
        s["omni"]["state"] == "open" && s["omni"]["focused"] == true
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the centered bar closed, the page live", WAIT, |s| {
        s["omni"]["state"] == "closed" && views_follow_front(s)
    })?;
    run.cmd(json!({"do": "address", "text": typed(ctx, "/nav-2")}))?;
    let s = run.wait_for("nav 2 by the address bar", WAIT, |s| {
        at(s, &nav2, "fb-e2e nav 2") && s["bar"]["can_back"] == true && s["bar"]["loading"] == false
    })?;
    check(
        s["ui"]["address_focused"] == false,
        "the page takes the keys back after Enter",
        &s,
    )?;
    check(s["bar"]["security"] == "plain", "an http page is plain", &s)?;
    run.key("alt+left")?;
    run.wait_for("nav 1 by Alt+Left", WAIT, |s| {
        at(s, &nav1, "fb-e2e nav 1") && s["bar"]["can_forward"] == true
    })?;
    run.key("alt+right")?;
    let s = run.wait_for("nav 2 by Alt+Right", WAIT, |s| at(s, &nav2, "fb-e2e nav 2"))?;
    let loaded = s["loaded"].as_u64().unwrap_or(0);
    run.key("ctrl+r")?;
    let s = run.wait_for("a reload by Ctrl+R", WAIT, |s| {
        at(s, &nav2, "fb-e2e nav 2") && s["loaded"].as_u64().unwrap_or(0) > loaded
    })?;
    let loaded = s["loaded"].as_u64().unwrap_or(0);
    run.key("f5")?;
    run.wait_for("a reload by F5", WAIT, |s| {
        at(s, &nav2, "fb-e2e nav 2") && s["loaded"].as_u64().unwrap_or(0) > loaded
    })?;
    // A refused address changes nothing.
    run.cmd(json!({"do": "address", "text": "javascript:alert(1)"}))?;
    std::thread::sleep(Duration::from_millis(500));
    let s = run.state().ok_or("no state")?;
    check(
        at(&s, &nav2, "fb-e2e nav 2"),
        "a javascript: address is refused",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `tabs-popup`.
pub fn popup(ctx: &Ctx) -> Result<(), String> {
    // A page that calls window.open by itself, with no click: the blocker opens nothing. (A script the e2e runs
    // through the engine counts as the person's gesture, so the page does it on its own.)
    let mut run = start(ctx, "/auto-popup", "fb-e2e auto popup tried")?;
    std::thread::sleep(Duration::from_millis(800));
    let s = run.state().ok_or("no state")?;
    check(
        tabs(&s).len() == 1,
        "a window.open with no click opens nothing",
        &s,
    )?;
    run.cmd(json!({"do": "address", "text": typed(ctx, "/opener")}))?;
    run.wait_for("the opener", WAIT, |s| front_title(s, "fb-e2e opener"))?;

    // A real click (through DevTools) on the target=_blank link.
    let r = run.script(
        false,
        "(() => { const r = document.getElementById('blank').getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + r.height / 2}; })()",
    )?;
    let (x, y) = (
        r["x"].as_f64().unwrap_or(0.0),
        r["y"].as_f64().unwrap_or(0.0),
    );
    for kind in ["mousePressed", "mouseReleased"] {
        run.cdp(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}),
        )?;
    }
    let target = format!("{}/popup-target", ctx.base);
    let s = run.wait_for("the link's tab", WAIT, |s| {
        let t = tabs(s);
        t.len() == 2
            && t[1]["url"].as_str().is_some_and(|u| u.starts_with(&target))
            && s["active_index"] == 1
            && front_title(s, "fb-e2e popup target")
            && views_follow_front(s)
    })?;
    check(tabs(&s)[0]["opened"] == 1, "the opener counts its tab", &s)?;

    // A window.open the page runs with a gesture lands beside its opener.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    run.wait_for("the opener in front", WAIT, |s| active(s) == "t1")?;
    run.cdp(
        "Runtime.evaluate",
        &json!({"expression": "window.open('/scripted'); 1", "userGesture": true}),
    )?;
    let scripted = format!("{}/scripted", ctx.base);
    let s = run.wait_for("the window.open tab", WAIT, |s| {
        let t = tabs(s);
        t.len() == 3
            && t[1]["url"]
                .as_str()
                .is_some_and(|u| u.starts_with(&scripted))
            && s["active_index"] == 1
            && front_title(s, "fb-e2e scripted")
    })?;
    check_park(&s)?;
    run.quit()
}

/// `tabs-menu-live`.
pub fn menu_live(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    run.wait_for("the page shown", WAIT, |s| s["probe"]["visible"] == true)?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    let s = run.wait_for("the menu over the live page", WAIT, |s| {
        s["overlay"]["menu_shown"] == true
    })?;
    check(
        s["overlay"]["phase"] == "live"
            && s["overlay"]["still_shown"] == false
            && s["probe"]["visible"] == true,
        "the page is not hidden or stilled under the menu",
        &s,
    )?;
    check_park(&s)?;
    run.cmd(json!({"do": "menu-close"}))?;
    let s = run.wait_for("the menu gone", WAIT, |s| {
        s["overlay"]["menu_shown"] == false
    })?;
    check(s["title"] == "fb-e2e page a", "the same page is there", &s)?;
    // A row of the menu: the menu closes, then it acts (Reload).
    let loaded = s["loaded"].as_u64().unwrap_or(0);
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.wait_for("the menu again", WAIT, |s| {
        s["overlay"]["menu_shown"] == true
    })?;
    run.cmd(json!({"do": "menu-pick", "item": 1}))?;
    run.wait_for("the reload from the menu", WAIT, |s| {
        s["overlay"]["phase"] == "live"
            && s["probe"]["visible"] == true
            && s["loaded"].as_u64().unwrap_or(0) > loaded
    })?;
    // Mute, Copy link (noted, never the real clipboard) and Duplicate.
    let pick = |run: &mut Run, item: u32| -> Result<(), String> {
        run.cmd(json!({"do": "menu", "index": 0}))?;
        run.wait_for("the menu for a row", WAIT, |s| {
            s["overlay"]["menu_shown"] == true
        })?;
        run.cmd(json!({"do": "menu-pick", "item": item}))?;
        Ok(())
    };
    pick(&mut run, 12)?;
    run.wait_for("the engine muted the page", WAIT, |s| {
        s["probe"]["muted"] == true
    })?;
    pick(&mut run, 11)?;
    let copy = format!("copy {}/page-a", ctx.base);
    run.wait_for("the link noted", WAIT, |s| {
        s["launched"]
            .as_array()
            .is_some_and(|l| l.iter().any(|v| v == copy.as_str()))
    })?;
    pick(&mut run, 10)?;
    run.wait_for("a muted copy in front", WAIT, |s| {
        tabs(s).len() == 2
            && s["active_index"] == 1
            && s["probe"]["visible"] == true
            && s["probe"]["muted"] == true
    })?;
    run.quit()
}

/// `tabs-icons-restart`: a site's icon is on disk and back in a later run, with no page of the site open.
pub fn icons_restart(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/icon-page", crate::server::ICON_PAGE_TITLE)?;
    run.wait_for("the site's icon", WAIT, |s| {
        s["marks"]["site_icons"].as_u64().unwrap_or(0) >= 1
    })?;
    run.quit()?;
    let profile = run.take_profile()?;
    // Without the session no tab brings the icon back: only the icons' own file can.
    std::fs::remove_file(profile.path().join(fb_win::names::SESSION_FILE))
        .map_err(|e| format!("the session file: {e}"))?;
    let mut run = Run::start_on(ctx, &format!("{}/page-a", ctx.base), &[], profile)?;
    let s = run.wait_for("the saved icon read", WAIT, |s| {
        front_title(s, "fb-e2e page a") && s["marks"]["saved_icons"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    run.quit()
}

/// The front view's bounds are the page area the window lays out.
fn placed_right(s: &Value) -> bool {
    let probe = &s["probe"]["bounds"];
    let area = &s["ui"]["page_rect"];
    !probe.is_null() && probe == area && &s["bounds"] == area && area[2].as_i64().unwrap_or(0) > 0
}

/// Audit 2026-12-06, 4: no child window (the page's view) covers the resize band at the right edge, the bottom edge
/// or the bottom-right corner, read with `ChildWindowFromPointEx` on the real window (Windows asks the window under
/// the pointer, so a view over the band hid the edge). A child is found at the page's middle, so the probe sees views.
fn check_band_clear(s: &Value) -> Result<(), String> {
    let e = &s["ui"]["edges"];
    let covered = e["covered"].as_array().cloned().unwrap_or_default();
    check(
        covered.len() == 5 && covered.iter().all(|c| c == false),
        "the page's view leaves the resize band clear",
        s,
    )?;
    let left_top = e["covered_left_top"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    check(
        left_top.len() == 5 && left_top.iter().all(|c| c == false),
        "no child window covers the left or top band",
        s,
    )?;
    check(
        e["page_center"] == true,
        "the probe finds the page's view in the page's middle",
        s,
    )
}

/// `tabs-layout`.
pub fn layout(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.wait_for("the page placed", WAIT, placed_right)?;
    let side_w = s["sidebar"]["width"].as_i64().unwrap_or(0);
    check(
        s["sidebar"]["mode"] == "expanded" && side_w > 0,
        "the sidebar starts expanded",
        &s,
    )?;
    check(
        s["ui"]["page_rect"][0].as_i64() == Some(side_w),
        "the page area starts where the sidebar ends",
        &s,
    )?;
    let x0 = side_w;
    run.cmd(json!({"do": "sidebar"}))?;
    let s = run.wait_for("the page after a collapse", WAIT, |s| {
        s["sidebar"]["mode"] == "collapsed"
            && s["sidebar"]["sliding"] == false
            && placed_right(s)
            && s["ui"]["page_rect"][0].as_i64().unwrap_or(i64::MAX) < x0
    })?;
    let side_w = s["sidebar"]["width"].as_i64().unwrap_or(0);
    check(
        s["ui"]["page_rect"][0].as_i64() == Some(side_w),
        "the collapsed sidebar leaves the page its room",
        &s,
    )?;
    // A second tab in front, then a resize, then the first tab back: it is placed when it shows.
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    run.cmd(json!({"do": "resize", "w": 940, "h": 640}))?;
    let s = run.wait_for("the page after a resize", WAIT, |s| {
        s["ui"]["window"] == json!([940, 640]) && placed_right(s)
    })?;
    let area = s["ui"]["page_rect"].clone();
    let band = s["ui"]["edges"]["band"].as_i64().unwrap_or(0);
    // The page is a card 6 logical px in from the right and bottom edges (look pick 15.5E): the view ends at the
    // card's edge, or at the resize band where that is wider.
    let card = (6.0 * s["ui"]["scale"].as_f64().unwrap_or(1.0)).round() as i64;
    let gap = band.max(card);
    check(
        band > 0
            && area[0].as_i64().unwrap_or(0) + area[2].as_i64().unwrap_or(0) == 940 - gap
            && area[1].as_i64().unwrap_or(0) + area[3].as_i64().unwrap_or(0) == 640 - gap,
        "the page's view reaches the card's edge at the right and bottom, clear of the resize band",
        &s,
    )?;
    check_band_clear(&s)?;
    check(
        tabs(&s)[0]["probe"]["visible"] == false,
        "the hidden tab stays hidden",
        &s,
    )?;
    run.cmd(json!({"do": "pick", "index": 0}))?;
    run.wait_for("the first tab placed when it shows", WAIT, |s| {
        active(s) == "t1" && placed_right(s) && views_follow_front(s)
    })?;
    run.cmd(json!({"do": "sidebar"}))?;
    let s2 = run.wait_for("the page after expanding again", WAIT, |s| {
        s["sidebar"]["mode"] == "expanded" && s["sidebar"]["sliding"] == false && placed_right(s)
    })?;
    check(
        s2["ui"]["page_rect"][0].as_i64() == Some(x0),
        "the expanded sidebar has its first width again",
        &s2,
    )?;
    check_park(&s2)?;
    run.quit()
}

/// The sidebar's width (logical pixels) at rest: the rail and the full width (`side_slide.rs`).
const RAIL_W: f64 = 48.0;
const FULL_W: f64 = 224.0;

/// CSS `cubic-bezier(0.16, 1, 0.3, 1)` at time fraction `t` (Flare's sidebar curve), worked out here on its own so
/// the check does not take the app's word for it.
fn flare_curve(t: f64) -> f64 {
    let at = |a: f64, b: f64, s: f64| {
        3.0 * a * (1.0 - s).powi(2) * s + 3.0 * b * (1.0 - s) * s * s + s.powi(3)
    };
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if at(0.16, 0.3, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(1.0, 1.0, (lo + hi) / 2.0)
}

/// `tabs-sidebar-slide` (PR 11): the sidebar slides between the rail and the full width both ways, on Flare's
/// curve, and the page's view follows the page area at every step (held at an offset for the check).
pub fn sidebar_slide(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.wait_for("the page placed", WAIT, placed_right)?;
    check(
        s["sidebar"]["now"].as_f64() == Some(FULL_W) && s["sidebar"]["sliding"] == false,
        "the sidebar starts at its full width, still",
        &s,
    )?;
    for (word, from, to) in [("collapsed", FULL_W, RAIL_W), ("expanded", RAIL_W, FULL_W)] {
        // The slide held 60 ms into its 240: a width between the two, and the page's view where the page area
        // is now (it follows each step, no still).
        run.cmd(json!({"do": "sidebar-at", "ms": 60}))?;
        let mid = run.wait_for(&format!("the sidebar mid-slide ({word})"), WAIT, |s| {
            let now = s["sidebar"]["now"].as_f64().unwrap_or(from);
            s["sidebar"]["mode"] == word
                && s["sidebar"]["sliding"] == true
                && now > from.min(to) + 1.0
                && now < from.max(to) - 1.0
                && placed_right(s)
        })?;
        let now = mid["sidebar"]["now"].as_f64().unwrap_or(0.0);
        // Flare's curve, cubic-bezier(0.16, 1, 0.3, 1), at 60 of 240 ms (the hold puts it exactly there).
        let k = (now - from) / (to - from);
        let want = flare_curve(60.0 / 240.0);
        check(
            (k - want).abs() < 0.01,
            &format!(
                "{word}: the curve is Flare's (at 60 ms: {k:.3} of the way, the curve says {want:.3})"
            ),
            &mid,
        )?;
        check(
            mid["overlay"]["still_shown"] == false && mid["probe"]["visible"] == true,
            &format!("{word}: the page stays live while it slides"),
            &mid,
        )?;
        println!(
            "  {word}: at 60 ms the sidebar is {now:.1} px wide ({k:.2} of the way), the page follows"
        );
        run.cmd(json!({"do": "sidebar-hold", "ms": null}))?;
        let end = run.wait_for(&format!("the slide's end ({word})"), WAIT, |s| {
            s["sidebar"]["sliding"] == false && placed_right(s)
        })?;
        check(
            end["sidebar"]["now"].as_f64() == Some(to),
            &format!("{word}: the slide ends at its rest width"),
            &end,
        )?;
        let side_w = end["sidebar"]["width"].as_i64().unwrap_or(-1);
        check(
            end["ui"]["page_rect"][0].as_i64() == Some(side_w),
            &format!("{word}: the page starts where the sidebar ends"),
            &end,
        )?;
    }
    // A slide left to run on its own ends too (the frames or the fallback step drive it).
    run.cmd(json!({"do": "sidebar"}))?;
    let s = run.wait_for("a free slide's end", WAIT, |s| {
        s["sidebar"]["mode"] == "collapsed"
            && s["sidebar"]["sliding"] == false
            && s["sidebar"]["now"].as_f64() == Some(RAIL_W)
            && placed_right(s)
    })?;
    // It went there in steps, not in one jump: frames or the fallback tick showed widths between the rests.
    let steps = &s["sidebar"]["steps"];
    let between = steps["between"].as_u64().unwrap_or(0);
    check(
        between >= 2,
        &format!("the free slide jumped instead of sliding (steps {steps})"),
        &s,
    )?;
    println!(
        "  a free slide: {} frames, {} ticks, {between} widths between the rests",
        steps["frames"], steps["ticks"]
    );
    // Once nothing is owed the 16 ms fallback timer stops: after a free slide, after a slide held past its end and
    // let go, and after two toggles in a row.
    let idle = |s: &Value| s["sidebar"]["sliding"] == false && s["sidebar"]["timer"] == false;
    run.wait_for("the fallback timer stopped after a free slide", WAIT, idle)?;
    run.cmd(json!({"do": "sidebar-at", "ms": 400}))?;
    run.cmd(json!({"do": "sidebar-hold", "ms": null}))?;
    run.wait_for(
        "the fallback timer stopped after a hold past the end",
        WAIT,
        |s| idle(s) && s["sidebar"]["now"].as_f64() == Some(FULL_W),
    )?;
    run.cmd(json!({"do": "sidebar"}))?;
    run.cmd(json!({"do": "sidebar"}))?;
    let s = run.wait_for("the fallback timer stopped after two toggles", WAIT, |s| {
        idle(s) && s["sidebar"]["now"].as_f64() == Some(FULL_W)
    })?;
    println!("  the fallback timer stops once nothing is owed");
    check_park(&s)?;
    run.quit()
}

/// `toolbar-right` (PR 11): the tools (extensions, shield, downloads, terminal) sit at the top row's right end, right
/// next to the window buttons, at any width.
pub fn toolbar_right(ctx: &Ctx) -> Result<(), String> {
    let mut run = start_with_toolbar_tools(ctx, "/page-a", "fb-e2e page a")?;
    // Each width: the tools' left end, their width and the window's width (logical).
    let mut seen: Vec<(f64, f64, f64)> = Vec::new();
    // 900 x 600 and 720 x 480 logical pixels (above the 560 x 416 floor, inside a small screen), in device pixels. Under
    // about 692 px with the sidebar open the row cannot hold the tools beside the whole bar, and the tools move to the
    // sidebar's top (`layout-small` checks that; review of PR 20, 2).
    let scale = run
        .state()
        .and_then(|s| s["ui"]["scale"].as_f64())
        .unwrap_or(1.0);
    for (lw, lh) in [(900.0, 600.0), (720.0, 480.0)] {
        let (w, h) = ((lw * scale).round() as i64, (lh * scale).round() as i64);
        run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
        let s = run.wait_for(&format!("the window at {w} x {h}"), WAIT, |s| {
            let got = |i: usize| s["ui"]["window"][i].as_i64().unwrap_or(-100);
            (got(0) - w).abs() <= 2 && (got(1) - h).abs() <= 2 && placed_right(s)
        })?;
        let t = &s["toolbar"];
        let (ext_x, right, buttons_x) = (
            t["ext_x"].as_f64().unwrap_or(-1.0),
            t["right"].as_f64().unwrap_or(-1.0),
            t["window_buttons_x"].as_f64().unwrap_or(-1.0),
        );
        let win_w = s["ui"]["window"][0].as_f64().unwrap_or(0.0) / scale;
        check(
            buttons_x > 0.0 && (buttons_x - right).abs() <= 6.0 && right <= buttons_x + 0.5,
            &format!(
                "{w}: the terminal button ends right at the window buttons ({right} vs {buttons_x})"
            ),
            &s,
        )?;
        check(
            ext_x > 0.0 && ext_x < right,
            &format!("{w}: the tools are laid out ({ext_x} to {right})"),
            &s,
        )?;
        println!(
            "  {w} x {h}: tools from {ext_x:.0} to {right:.0}, window buttons at {buttons_x:.0}"
        );
        if seen.is_empty() {
            check(
                ext_x > win_w * 0.5,
                &format!("{w}: the tools sit at the row's right end (from {ext_x} of {win_w})"),
                &s,
            )?;
        }
        if let Some(&(x0, tw0, ww0)) = seen.first() {
            // The tools move as one block with the window's right edge, the field takes the rest.
            check(
                ((right - ext_x) - tw0).abs() < 1.0 && ((x0 - ext_x) - (ww0 - win_w)).abs() < 1.5,
                &format!(
                    "{w}: the tools moved with the right edge ({x0} to {ext_x}, window {ww0} to {win_w})"
                ),
                &s,
            )?;
        }
        seen.push((ext_x, right - ext_x, win_w));
    }
    run.quit()
}

/// `tabs-drag-pin`.
pub fn drag_pin(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    open_tab(&mut run, ctx, "/page-c", "fb-e2e page c")?;
    run.cmd(json!({"do": "drag", "from": 0, "to": 3}))?;
    let s = run.wait_for("t1 dragged to the end", WAIT, |s| {
        ids(s) == ["t2", "t3", "t1"]
    })?;
    check(active(&s) == "t1", "the dragged tab is in front", &s)?;
    // Pin t1 from its menu: it leads.
    run.cmd(json!({"do": "menu", "index": 2}))?;
    run.wait_for("the menu", WAIT, |s| s["overlay"]["menu_shown"] == true)?;
    run.cmd(json!({"do": "menu-pick", "item": 2}))?;
    let s = run.wait_for("t1 pinned first", WAIT, |s| {
        ids(s) == ["t1", "t2", "t3"]
            && tabs(s)[0]["pinned"] == true
            && s["overlay"]["phase"] == "live"
            && views_follow_front(s)
    })?;
    check(tabs(&s)[1]["pinned"] == false, "only t1 is pinned", &s)?;
    // An unpinned tab dragged to the top stays after the pinned one.
    run.cmd(json!({"do": "drag", "from": 2, "to": 0}))?;
    let s = run.wait_for("t3 dragged up to the pinned edge", WAIT, |s| {
        ids(s) == ["t1", "t3", "t2"]
    })?;
    check_park(&s)?;
    run.quit()
}

/// The sidebar's layout facts (logical pixels, window coordinates).
fn side_y(s: &Value, key: &str) -> f64 {
    s["layout"][key].as_f64().unwrap_or(f64::NAN)
}

/// The new tab row sits right under the last tab (one row step, 32 px, per tab from the first row's top).
fn new_row_under_last(s: &Value) -> bool {
    let n = tabs(s).len() as f64;
    (side_y(s, "new_tab_y") - (side_y(s, "tab_rows_y") + n * 32.0)).abs() <= 1.0
}

/// The new tab row is under the last tab and in full inside the tab list's box.
fn new_row_in_view(s: &Value) -> bool {
    let (top, h) = (side_y(s, "tab_list_y"), side_y(s, "tab_list_h"));
    let y = side_y(s, "new_tab_y");
    new_row_under_last(s) && y >= top - 1.0 && y + 32.0 <= top + h + 1.0
}

/// The full list is scrolled to its end: the new tab row at the list's foot, over the 4 px the list keeps free there.
fn new_row_at_foot(s: &Value) -> bool {
    let foot = side_y(s, "tab_list_y") + side_y(s, "tab_list_h");
    (side_y(s, "new_tab_y") + 32.0 + 4.0 - foot).abs() <= 1.0
}

/// `sidebar-newtab` (Max, 2026-12-11: "add the new tab button below the last tab, not at the bottom of the
/// sidebar"): the New tab row is right under the last tab and moves down as tabs open; a click on it opens a tab.
/// With more tabs than the list shows it is at the list's end; a tab opened there in front scrolls the list to its end,
/// so the new tab and the row stay in view (review of PR 54), and a click on it works. Collapsed, it is a plus with the tooltip "New tab (Ctrl+T)". A shot is written (`sidebar-newtab.png`).
/// The full list is then run again with the rows' motion on ([`new_tab_row_moving`]).
pub fn new_tab_row(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.wait_for(
        "the new tab row under the only tab",
        WAIT,
        new_row_under_last,
    )?;
    let list_bottom = side_y(&s, "tab_list_y") + side_y(&s, "tab_list_h");
    check(
        side_y(&s, "new_tab_y") + 32.0 < list_bottom - 100.0,
        &format!(
            "the new tab row ({}) is high in the sidebar, not at its foot ({list_bottom})",
            side_y(&s, "new_tab_y")
        ),
        &s,
    )?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    let s = run.wait_for("the new tab row under two tabs", WAIT, new_row_under_last)?;
    // A click on it: a third tab, blank, its field holding the keys; the row moves under it.
    let y = side_y(&s, "new_tab_y") + 16.0;
    run.cmd(json!({"do": "click-at", "x": 60, "y": y.round() as i64}))?;
    let s = run.wait_for("a tab opened by the new tab row", WAIT, |s| {
        tabs(s).len() == 3 && active(s) == "t3" && new_row_under_last(s)
    })?;
    check(
        s["ui"]["address_focused"] == true,
        "the new tab's field holds the keys",
        &s,
    )?;
    let path = crate::omni::shot_path(ctx, &run, "sidebar-newtab")?;
    let want = path.to_string_lossy().to_string();
    let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
    check(s["snapshot"]["error"].is_null(), "the shot written", &s)?;
    println!("    shot: {}", path.display());

    // More tabs than the list shows: the row is at the list's end, and the list follows each new tab there.
    let s = run.state().ok_or("no state")?;
    let fits = (side_y(&s, "tab_list_h") / 32.0).ceil() as usize;
    for _ in tabs(&s).len()..fits + 2 {
        run.cmd(json!({"do": "new-tab"}))?;
    }
    let n = fits + 2;
    let s = run.wait_for("the tabs past the list's height", WAIT, |s| {
        tabs(s).len() == n && new_row_under_last(s)
    })?;
    let (top, h) = (side_y(&s, "tab_list_y"), side_y(&s, "tab_list_h"));
    // Scrolled up, then a new tab: the list goes back to its end, the row in full at the list's foot.
    run.cmd(
        json!({"do": "wheel-at", "x": 60, "y": (top + h / 2.0).round() as i64, "dy": 100_000}),
    )?;
    run.wait_for("the list scrolled to its top", WAIT, |s| {
        !new_row_in_view(s)
    })?;
    run.cmd(json!({"do": "new-tab"}))?;
    let s = run.wait_for("the list followed the new tab to its end", WAIT, |s| {
        tabs(s).len() == n + 1 && new_row_in_view(s)
    })?;
    // A click on the row opens a tab, and the row stays in view under it.
    let y = side_y(&s, "new_tab_y") + 16.0;
    run.cmd(json!({"do": "click-at", "x": 60, "y": y.round() as i64}))?;
    run.wait_for(
        "a tab opened from the list's end, the row still in view",
        WAIT,
        |s| tabs(s).len() == n + 2 && new_row_in_view(s),
    )?;

    // Collapsed: the plus under the last tab, its tooltip "New tab (Ctrl+T)".
    run.cmd(json!({"do": "sidebar"}))?;
    let s = run.wait_for("the sidebar collapsed", WAIT, |s| {
        s["sidebar"]["mode"] == "collapsed" && s["sidebar"]["sliding"] == false
    })?;
    let side_w = s["layout"]["side_right"].as_f64().unwrap_or(48.0);
    let (top, h) = (side_y(&s, "tab_list_y"), side_y(&s, "tab_list_h"));
    run.cmd(json!({"do": "wheel-at", "x": (side_w / 2.0).round() as i64, "y": (top + h / 2.0).round() as i64, "dy": -100_000}))?;
    let s = run.wait_for("the collapsed list at its end", WAIT, |s| {
        let y = side_y(s, "new_tab_y");
        new_row_under_last(s) && y + 32.0 <= top + h + 1.0
    })?;
    let y = side_y(&s, "new_tab_y") + 16.0;
    run.cmd(json!({"do": "hover-at", "x": (side_w / 2.0).round() as i64, "y": y.round() as i64}))?;
    run.wait_for("the plus's tooltip", WAIT, |s| {
        s["extensions"]["tip"]["want"] == "New tab (Ctrl+T)"
    })?;
    run.cmd(json!({"do": "click-at", "x": (side_w / 2.0).round() as i64, "y": y.round() as i64}))?;
    run.wait_for("a tab opened by the plus", WAIT, |s| tabs(s).len() == n + 3)?;
    run.quit()?;
    new_tab_row_moving(ctx)
}

/// The state once the rows' motion (150 ms) has ended. A motion's steps write no state, so it is asked for.
fn rows_at_rest(run: &mut Run) -> Result<Value, String> {
    let mut s = Value::Null;
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(400));
        s = run.cmd(json!({"do": "noop"}))?;
        if new_row_under_last(&s) {
            return Ok(s);
        }
    }
    check(false, "the tab rows came to rest", &s)?;
    Ok(s)
}

/// The full list of [`new_tab_row`] with the rows' motion on, as in a normal run: an opening row grows from nothing, and
/// the new tab row must still be in view when it is done, and after a close there too.
fn new_tab_row_moving(ctx: &Ctx) -> Result<(), String> {
    let flags = [OsString::from("--e2e-motion")];
    let mut run = Run::start_with(ctx, &format!("{}/page-a", ctx.base), &flags, |_| Ok(()))?;
    let s = run.wait_for("the page of the motion run", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e page a") && new_row_under_last(s)
    })?;
    check_park(&s)?;
    let n = (side_y(&s, "tab_list_h") / 32.0).ceil() as usize + 2;
    for _ in tabs(&s).len()..n {
        run.cmd(json!({"do": "new-tab"}))?;
    }
    rows_at_rest(&mut run)?;
    run.cmd(json!({"do": "new-tab"}))?;
    let s = rows_at_rest(&mut run)?;
    check(
        tabs(&s).len() == n + 1 && new_row_in_view(&s),
        &format!(
            "the new tab row ({}) is in view once the new tab's row has grown (the list: {} + {})",
            side_y(&s, "new_tab_y"),
            side_y(&s, "tab_list_y"),
            side_y(&s, "tab_list_h")
        ),
        &s,
    )?;
    // The last tab closed: its row shrinks away and the list follows, no empty slot left under the new tab row.
    run.cmd(json!({"do": "close", "index": n}))?;
    let s = rows_at_rest(&mut run)?;
    check(
        tabs(&s).len() == n && new_row_in_view(&s) && new_row_at_foot(&s),
        &format!(
            "the new tab row ({}) is at the list's foot once the closed tab's row is gone (the list: {} + {})",
            side_y(&s, "new_tab_y"),
            side_y(&s, "tab_list_y"),
            side_y(&s, "tab_list_h")
        ),
        &s,
    )?;
    run.quit()
}
