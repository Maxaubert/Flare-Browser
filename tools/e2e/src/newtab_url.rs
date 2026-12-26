//! A new tab at the person's own address (Max, 2026-12-20: "add an option in settings to set any page as the new tab
//! page ... have it still open the url bar empty on new tab so that you can immediately start typing").
//!
//! - `newtab-url`: the address is set through the settings page's New tab section; a new tab opens it with an empty
//!   address field that has the keys, no frame of the page area is empty on the way, the load is no visit, a click on
//!   the page or Escape shows the address, Enter takes the tab elsewhere, and a restart keeps the setting.
//! - `newtab-links`: a link that asks for a new tab takes over the new tab page's own tab; Ctrl+click, and every link
//!   with the setting off, opens another.
//! - `newtab-first-paint`: a page that loads long shows as soon as it has something to show.
//! - `newtab-url-focus` (hidden desktop, `--e2e-focus`): the page grabs for the keys (`autofocus`, late `focus()`);
//!   typed keys, delivered as Windows delivers them, still land in the address field.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::newtab_smooth::{area, read_log};
use crate::server::SHOP_SLOW_MS;
use crate::settings_cog::section;
use crate::tabs::{WAIT, check, front_title, start_with_settings};
use crate::{Ctx, Run, frames};

/// The settings list's New tab entry (`settings_nav.rs`).
const NEW_TAB: usize = 3;
/// The title `/focus-grab` takes after its last grab for the keys.
const GRABBED: &str = "fb-e2e grabbed";
/// What the page's own field holds (nothing typed may reach it) and whether the page has the keys.
const PAGE: &str = "({value: document.getElementById('i').value, focus: document.hasFocus()})";

fn front_url(s: &Value) -> &str {
    s["tabs"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == s["active"]))
        .and_then(|t| t["url"].as_str())
        .unwrap_or("")
}

fn start_at(run: &mut Run) -> Result<Value, String> {
    run.key("ctrl+t")?;
    run.wait_for(
        "the new tab page grabbed for the keys",
        Duration::from_secs(30),
        |s| front_title(s, GRABBED) && s["loading"] != true,
    )?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(json!({"do": "noop"}))
}

fn empty_field(s: &Value) -> Result<(), String> {
    check(
        s["ui"]["address"] == "" && s["bar"]["address"] == "" && s["ui"]["address_focused"] == true,
        "a new tab's address field is empty and has the keys",
        s,
    )
}

fn click_at(run: &mut Run, b: &Value, across: f64) -> Result<Value, String> {
    let f = |i: usize| b[i].as_f64().unwrap_or(0.0);
    let x = (f(0) + f(2) * across).round() as i64;
    let y = (f(1) + f(3) / 2.0).round() as i64;
    run.cmd(json!({"do": "click-at", "x": x, "y": y}))
}

/// The new tabs `newtab-first-paint` opens.
const OPENS: usize = 5;

/// Why each new tab took its place and how long it had waited (ms), in the log's order.
fn shown(log: &str) -> Vec<(&str, u64)> {
    log.lines()
        .filter_map(|l| {
            let (why, rest) = l.split_once("new tab shown (")?.1.split_once(')')?;
            let ms = rest.split_once("after_ms=")?.1;
            Some((why, ms.trim().parse().ok()?))
        })
        .collect()
}

/// Whether the new tabs `shown` came up at their pages' first paint, not at the end of their loads. One may miss it,
/// for a slow CI PC.
fn at_first_paint(shown: &[(&str, u64)]) -> Result<(), String> {
    let good = (shown.iter())
        .filter(|(why, ms)| *why == "first paint" && *ms < SHOP_SLOW_MS)
        .count();
    if shown.len() != OPENS || good + 1 < OPENS {
        return Err(format!(
            "the new tabs did not show before their pages' loads ended: {shown:?} ms"
        ));
    }
    Ok(())
}

/// `newtab-first-paint`: a new tab at a page whose picture takes 1.5 s shows once its text is there, not at the end of
/// its load, and no frame on the way is empty.
pub fn shows_at_first_paint(ctx: &Ctx) -> Result<(), String> {
    let settings = json!({"new_tab_address":
        {"custom": true, "address": format!("{}/slow-picture", ctx.base)}});
    let mut run = start_with_settings(ctx, "/focus-grab", GRABBED, settings)?;
    std::thread::sleep(Duration::from_millis(500));
    let rec = frames::Recorder::start(run.hwnd()?, area(&mut run)?, [0, 0, 0]);
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..OPENS {
        run.key("ctrl+t")?;
        std::thread::sleep(Duration::from_millis(2200));
    }
    let seen = rec.finish()?;
    let bare = seen.iter().filter(|f| f.detail < 0.004).count();
    let log = read_log(&run);
    let shown = shown(&log);
    println!(
        "new tabs shown (why, after ms): {shown:?}; {} frames, {bare} empty",
        seen.len()
    );
    run.quit()?;
    if bare > 0 {
        return Err(format!("{bare} empty frames while a new tab came up"));
    }
    at_first_paint(&shown)
}

pub fn links(ctx: &Ctx) -> Result<(), String> {
    let home = format!("{}/opener", ctx.base);
    let target = format!("{}/popup-target", ctx.base);
    for same in [true, false] {
        // The setting is on when nothing is saved for it.
        let mut start = json!({"custom": true, "address": home});
        if !same {
            start["links_same_tab"] = json!(false);
        }
        let settings = json!({"new_tab_address": start});
        let mut run = start_with_settings(ctx, "/page-a", "fb-e2e page a", settings)?;
        run.key("ctrl+t")?;
        let opener = |s: &Value| front_title(s, "fb-e2e opener") && s["loading"] != true;
        run.wait_for("the new tab page", WAIT, opener)?;
        let count = |s: &Value| s["tabs"].as_array().map_or(0, Vec::len);
        let there = |s: &Value| front_url(s) == target && front_title(s, "fb-e2e popup target");
        crate::glance::click(&mut run, "blank", 0)?;
        let s = run.wait_for("the link's page", WAIT, there)?;
        let want = if same { 2 } else { 3 };
        check(count(&s) == want, &format!("{want} tabs"), &s)?;
        if same {
            // Back, and with Ctrl. The click the app lent the page is over by then: the test's own clicks are not the
            // mouse's, so they would pass for it.
            std::thread::sleep(Duration::from_secs(6));
            run.key("alt+left")?;
            run.wait_for("the new tab page again", WAIT, opener)?;
            crate::glance::press(&mut run, "blank", "left", 2)?;
            let s = run.wait_for("a tab behind", WAIT, |s| count(s) == 3)?;
            check(front_url(&s) == home, "the page stays in front", &s)?;
            crate::glance::click(&mut run, "blank", 0)?;
            let s = run.wait_for("the link's page again", WAIT, there)?;
            check(count(&s) == 3, "no further tab", &s)?;
        }
        run.quit()?;
    }
    Ok(())
}

pub fn set_and_use(ctx: &Ctx) -> Result<(), String> {
    let home = format!("{}/focus-grab", ctx.base);
    let other = format!("{}/page-b", ctx.base);
    // The first page has something to see, so that a frame without it counts as empty.
    let mut run = Run::start(ctx, &format!("{home}?first"))?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        front_title(s, GRABBED)
    })?;
    // Through the settings page, as a person does.
    run.cmd(json!({"do": "settings"}))?;
    run.wait_for("the settings page", WAIT, |s| {
        s["internal_page"] == "Settings" && s["settings"]["any"] == true
    })?;
    let s = section(&mut run, NEW_TAB, "Settings")?;
    check(
        s["settings"]["start"]["custom"] == false,
        "the default page is chosen at first",
        &s,
    )?;
    // The row's place once the section's entrance is over.
    std::thread::sleep(Duration::from_millis(500));
    let s = run.cmd(json!({"do": "noop"}))?;
    // The click's effect comes a turn after its command: the answer to it may be too early.
    click_at(&mut run, &s["settings"]["start"]["mode_box"], 0.75)?;
    run.wait_for("a click to choose Custom address", WAIT, |s| {
        s["settings"]["start"]["custom"] == true
    })?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.cmd(json!({"do": "noop"}))?;
    click_at(&mut run, &s["settings"]["start"]["field_box"], 0.5)?;
    run.cmd(json!({"do": "type-here", "text": home}))?;
    let s = run.wait_for("the typed address taken", WAIT, |s| {
        s["settings"]["start"]["address"] == home.as_str() && s["settings"]["start"]["error"] == ""
    })?;
    let file = run.profile().join("settings.json");
    let t0 = std::time::Instant::now();
    let saved = loop {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        if v["new_tab_address"]["address"] == home.as_str() || t0.elapsed() > WAIT {
            break v["new_tab_address"].clone();
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    check(
        saved["custom"] == true && saved["address"] == home.as_str(),
        &format!(
            "settings.json keeps it: file {}",
            std::fs::read_to_string(&file).unwrap_or_default()
        ),
        &json!({"saved": saved, "state": s["settings"]["start"]}),
    )?;
    // The new tab icon: the last choice is the cup (17), at the foot of the tiles: the last of eight in a row, or of
    // two rows of four.
    std::thread::sleep(Duration::from_millis(400));
    let s = run.cmd(json!({"do": "noop"}))?;
    let mut tiles = s["settings"]["start"]["icon_box"].clone();
    // The lower part of the box, so its middle is in the last row.
    let (top, high) = (
        tiles[1].as_f64().unwrap_or(0.0),
        tiles[3].as_f64().unwrap_or(0.0),
    );
    tiles[1] = json!(top + high - 64.0);
    tiles[3] = json!(64.0);
    click_at(&mut run, &tiles, 0.95)?;
    run.wait_for("a click to choose the cup", WAIT, |s| {
        s["settings"]["start"]["icon"] == 7
    })?;
    if let Some(dir) = std::env::var_os("FB_E2E_SHOT_DIR") {
        std::thread::sleep(Duration::from_millis(500));
        let path = std::path::Path::new(&dir).join("newtab-url-settings.png");
        run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    }
    run.key("ctrl+w")?;
    let s = run.wait_for("back on the first page", WAIT, |s| front_title(s, GRABBED))?;
    std::thread::sleep(Duration::from_millis(500));

    // No empty frame on the way to the new tab, and typing at once goes to the field.
    let b = s["tabs"][0]["probe"]["bounds"].clone();
    let n = |i: usize| {
        b[i].as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(0)
    };
    let area = frames::Area {
        x: n(0),
        y: n(1),
        w: n(2),
        h: n(3),
        skip: (0, 0),
    };
    let rec = frames::Recorder::start(run.hwnd()?, area, [0, 0, 0]);
    std::thread::sleep(Duration::from_millis(500));
    let s = start_at(&mut run)?;
    std::thread::sleep(Duration::from_millis(500));
    let seen = rec.finish()?;
    let bare = seen.iter().filter(|f| f.detail < 0.004).count();
    println!("  opening: {} frames, {bare} empty", seen.len());
    check(
        seen.len() > 10 && bare == 0,
        "no frame of the page area was empty",
        &json!({"frames": seen.len(), "empty": bare}),
    )?;
    empty_field(&s)?;
    check(front_url(&s) == home, "the new tab is at the address", &s)?;
    let front = |s: &Value| {
        s["tabs"]
            .as_array()
            .and_then(|t| t.iter().find(|t| t["id"] == s["active"]).cloned())
            .unwrap_or_default()
    };
    check(
        front(&s)["new_tab"] == true && front(&s)["start_icon"] == 17,
        "its row says New tab, with the cup",
        &front(&s),
    )?;
    if let Some(dir) = std::env::var_os("FB_E2E_SHOT_DIR") {
        let path = std::path::Path::new(&dir).join("newtab-url-row.png");
        run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    }
    let s = run.cmd(json!({"do": "type-here", "text": "pag"}))?;
    check(s["ui"]["address"] == "pag", "typing lands in the field", &s)?;
    let page: Value = run.script(false, PAGE)?;
    check(page["value"] == "", "nothing typed reached the page", &page)?;

    // Escape: the field is the page's again.
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("Escape shows the address", WAIT, |s| {
        s["ui"]["address"] == home.as_str() && s["ui"]["address_focused"] == false
    })?;

    // The page taking the keys by itself changes nothing; a click on it does.
    let s = start_at(&mut run)?;
    let tab = s["active"].clone();
    let s = run.cmd(json!({"do": "pane-focus", "tab": tab}))?;
    empty_field(&s)?;
    run.cmd(json!({"do": "click-page"}))?;
    run.wait_for("a click on the page shows the address", WAIT, |s| {
        s["ui"]["address"] == home.as_str() && s["ui"]["address_focused"] == false
    })?;

    // Enter takes the new tab elsewhere.
    let tabs = start_at(&mut run)?["tabs"].as_array().map_or(0, Vec::len);
    run.cmd(json!({"do": "type-here", "text": other}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("Enter opens in the new tab", WAIT, |s| {
        front_title(s, "fb-e2e page b")
    })?;
    check(
        s["tabs"].as_array().map_or(0, Vec::len) == tabs,
        "in the same tab",
        &s,
    )?;
    check(
        front(&s)["new_tab"] == false && front(&s)["start_icon"] == 0,
        "its row is the page's own again",
        &front(&s),
    )?;

    // The new tab's own page is no visit.
    run.key("ctrl+h")?;
    let s = run.wait_for("the history", WAIT, |s| {
        s["records"]["history"]["loaded"] == true
    })?;
    let entries = &s["records"]["history"]["entries"];
    let urls: Vec<&str> = entries
        .as_array()
        .map(|e| e.iter().filter_map(|e| e["url"].as_str()).collect())
        .unwrap_or_default();
    check(
        urls.contains(&other.as_str()) && !urls.contains(&home.as_str()),
        "the history has the typed page and not the new tab's",
        entries,
    )?;

    // A restart keeps it.
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[] as &[OsString], profile)?;
    run.wait_for("the session back", Duration::from_secs(60), |s| {
        s["tabs"].as_array().is_some_and(|t| t.len() > 1)
    })?;
    std::thread::sleep(Duration::from_secs(2));
    let s = start_at(&mut run)?;
    empty_field(&s)?;
    check(front_url(&s) == home, "the address after a restart", &s)?;
    run.quit()
}

/// Types `text` as Windows delivers it: each key goes to the window that has the keys, and shows in the field.
/// (A key is sent again when it does not show: on the hidden desktop the window's caption may flash, and while it
/// does the field is without the keys half of the time and drops what was typed, as with the default new tab.)
pub(crate) fn os_type(run: &mut Run, text: &str) -> Result<(), String> {
    for c in text.chars() {
        let mut shown = false;
        for attempt in 0..30 {
            let s = run.cmd(json!({"do": "os-key", "key": c.to_string()}))?;
            check(
                s["keys_class"] == "Window Class",
                "the keys are the window's, not the page's",
                &json!({"keys_class": s["keys_class"], "ui": s["ui"]}),
            )?;
            // Looked at soon, before a flash takes it; the key's release (150 ms) is waited out after.
            std::thread::sleep(Duration::from_millis(60));
            let s = run.cmd(json!({"do": "noop"}))?;
            shown = s["ui"]["address"].as_str().is_some_and(|d| d.ends_with(c));
            // Not in step with the flashing.
            std::thread::sleep(Duration::from_millis(160 + attempt * 41 % 300));
            if shown {
                break;
            }
        }
        if !shown {
            return Err(format!("the key {c} never showed in the address field"));
        }
    }
    Ok(())
}

fn page_has_no_keys(run: &mut Run) -> Result<(), String> {
    let page: Value = run.script(false, PAGE)?;
    println!("  the page: {page}");
    check(
        page["value"] == "" && page["focus"] == false,
        "the page never had the keys",
        &page,
    )
}

pub fn keeps_the_keys(ctx: &Ctx) -> Result<(), String> {
    let home = format!("{}/focus-grab", ctx.base);
    let flags: Vec<OsString> = vec!["--e2e-focus".into()];
    let settings = json!({"new_tab_address": {"custom": true, "address": home}});
    let profile = tempfile::Builder::new()
        .prefix("fb-e2e-")
        .tempdir()
        .map_err(|e| format!("a profile folder: {e}"))?;
    std::fs::write(profile.path().join("settings.json"), settings.to_string())
        .map_err(|e| format!("settings.json: {e}"))?;
    // A start with nothing to restore and no address: the first tab is a new tab.
    let mut run = Run::start_on(ctx, "", &flags, profile)?;
    let grabbed = |run: &mut Run| {
        run.wait_for(
            "the page grabbed for the keys",
            Duration::from_secs(60),
            |s| front_title(s, GRABBED) && s["loading"] != true,
        )?;
        std::thread::sleep(Duration::from_secs(1));
        run.cmd(json!({"do": "noop"}))
    };
    let s = grabbed(&mut run)?;
    check(
        s["ui"]["address"] == "" && s["keys_class"] == "Window Class",
        "a first start: the empty field has the keys",
        &s,
    )?;
    os_type(&mut run, "ab")?;
    page_has_no_keys(&mut run)?;
    // A new tab, typed into while its page is still on its way, and again after its last grab.
    run.key("ctrl+t")?;
    os_type(&mut run, "cd")?;
    grabbed(&mut run)?;
    os_type(&mut run, "ef")?;
    page_has_no_keys(&mut run)?;
    // Escape gives the page its keys back.
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("Escape shows the address", WAIT, |s| {
        s["ui"]["address"] == home.as_str()
    })?;
    std::thread::sleep(Duration::from_millis(300));
    let page: Value = run.script(false, PAGE)?;
    check(
        page["focus"] == true,
        "after Escape the page has the keys",
        &page,
    )?;
    run.quit()
}

/// Back goes to the first page a tab had: a tab opened behind the front one, a restored tab woken by a pick, and the
/// first new tab at the person's own address. The engine dropped that page when the view was sent to it too early.
pub fn first_page_back(ctx: &Ctx) -> Result<(), String> {
    let opener = format!("{}/opener", ctx.base);
    let behind = |s: &Value| {
        (s["tabs"].as_array()).is_some_and(|t| t.len() == 2 && t[1]["title"] == "fb-e2e opener")
    };

    let mut run = Run::start(ctx, &opener)?;
    let shown = |s: &Value| front_title(s, "fb-e2e opener");
    run.wait_for("the first page", Duration::from_secs(45), shown)?;
    for round in 0..3 {
        link_to(&mut run, &opener)?;
        crate::glance::press(&mut run, "blank", "left", 2)?;
        run.wait_for("a tab behind", WAIT, behind)?;
        run.cmd(json!({"do": "pick", "index": 1}))?;
        there_and_back(ctx, &mut run, &format!("a tab opened behind, {round}"))?;
        run.key("ctrl+w")?;
        run.wait_for("one tab", WAIT, |s| {
            s["tabs"].as_array().map_or(0, Vec::len) == 1 && shown(s)
        })?;
    }
    run.quit()?;

    let profile = run.take_profile()?;
    let tabs = json!([{"url": opener, "title": "x"}, {"url": opener, "title": "y"}]);
    let session = json!({"version": 1, "tabs": tabs, "active": 0}).to_string();
    std::fs::write(profile.path().join("session.json"), session).map_err(|e| e.to_string())?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    run.wait_for("the restored tab", Duration::from_secs(45), shown)?;
    run.cmd(json!({"do": "pick", "index": 1}))?;
    run.wait_for("the woken tab", WAIT, |s| {
        shown(s) && s["tabs"][1]["active"] == true
    })?;
    there_and_back(ctx, &mut run, "a woken tab")?;
    run.quit()?;

    let settings = json!({"new_tab_address": {"custom": true, "address": opener}});
    let mut run = start_with_settings(ctx, "/page-a", "fb-e2e page a", settings)?;
    run.key("ctrl+t")?;
    there_and_back(ctx, &mut run, "the first new tab")?;
    run.quit()
}

/// The link of the test page goes to `url` in its own tab. Not as a click: that alone would keep the page for Back.
fn link_to(run: &mut Run, url: &str) -> Result<(), String> {
    let js = format!(
        "(a => {{ a.removeAttribute('target'); a.href = {}; }})(document.getElementById('blank'))",
        json!(url)
    );
    run.cdp(
        "Runtime.evaluate",
        &json!({"expression": js, "userGesture": false}),
    )?;
    Ok(())
}

/// Follows a link in the front tab's first page, and goes Back to that page.
fn there_and_back(ctx: &Ctx, run: &mut Run, what: &str) -> Result<(), String> {
    run.wait_for(&format!("{what}: its first page"), WAIT, |s| {
        front_title(s, "fb-e2e opener") && s["loading"] != true
    })?;
    link_to(run, &format!("{}/page-b", ctx.base))?;
    crate::glance::click(run, "blank", 0)?;
    run.wait_for(&format!("{what}: the link's page"), WAIT, |s| {
        front_title(s, "fb-e2e page b")
    })?;
    run.key("alt+left")?;
    run.wait_for(&format!("{what}: Back to its first page"), WAIT, |s| {
        front_title(s, "fb-e2e opener")
    })?;
    println!("  {what}: Back goes to its first page");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{at_first_paint, shown};

    #[test]
    fn the_reason_and_the_wait_are_read_from_the_log() {
        let log = "[2026-12-23T00:00:01.050Z DEBUG diag] new tab waits unseen tab=t2\n\
                   [2026-12-23T00:00:01.250Z INFO  diag] new tab shown (first paint) tab=t2 after_ms=70\n\
                   [2026-12-23T00:00:03.250Z INFO  diag] new tab shown (ready) tab=t3 after_ms=1600\n";
        assert_eq!(shown(log), [("first paint", 70), ("ready", 1600)]);
    }

    #[test]
    fn one_new_tab_of_five_may_miss_its_first_paint() {
        let all = [50, 60, 70, 80, 90].map(|ms| ("first paint", ms));
        assert!(at_first_paint(&all).is_ok());
        let mut one = all;
        one[4] = ("ready", 1600);
        assert!(at_first_paint(&one).is_ok());
        let mut two = one;
        two[3] = ("ready", 1600);
        assert!(at_first_paint(&two).is_err());
        // Shown early, but not for its first paint; or for it, but as late as the load's end.
        let mut early = one;
        early[3] = ("ready", 80);
        assert!(at_first_paint(&early).is_err());
        let mut late = one;
        late[3] = ("first paint", 1500);
        assert!(at_first_paint(&late).is_err());
        // One never showed.
        assert!(at_first_paint(&all[..4]).is_err());
    }
}
