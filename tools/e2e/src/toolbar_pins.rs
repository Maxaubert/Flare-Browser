//! The toolbar's pins (PR 30; Max, 2026-12-07: "let me right click stuff in the toolbar to pin or unpin them, and
//! there should always be a way to pin them back in maybe a toolbar tab in settings for example where i can check off
//! things").
//!
//! - `toolbar-pins`: a right click on the Terminal button opens its menu over the page (the page under its still);
//!   Unpin takes the button away and saves it; the page is live again. A right click on Downloads, then "Toolbar
//!   settings", opens the settings page's Toolbar section, which lists Downloads, Terminal (unchecked) and Settings
//!   (checked, locked). A click on Terminal's box pins it back (saved); a click on the cog's box changes nothing. The
//!   cog's own menu has no Unpin; a press outside a menu closes it. The terminal's key works with its button gone.

use std::time::Duration;

use serde_json::{Value, json};

use crate::Ctx;
use crate::pages::shots_dir;
use crate::tabs::{WAIT, check};
use crate::term::start;

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn pins(s: &Value) -> &Value {
    &s["toolbar"]["pins"]
}

/// The menu's rows (empty: closed).
fn menu(s: &Value) -> Vec<String> {
    pins(s)["menu"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A right click on a button box `[x, y, w]` (26 px tall).
fn right_click(run: &mut crate::Run, b: &Value) -> Result<Value, String> {
    let (x, y) = (f(&b[0]) + f(&b[2]) / 2.0, f(&b[1]) + 13.0);
    run.cmd(
        json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64, "button": "right"}),
    )
}

/// A click on row `i` of the open menu (`ListMenu`: 4 px padding, 28 px rows).
fn pick(run: &mut crate::Run, s: &Value, i: usize) -> Result<Value, String> {
    let at = &pins(s)["menu_at"];
    let (x, y) = (f(&at[0]) + 40.0, f(&at[1]) + 4.0 + 28.0 * i as f64 + 14.0);
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))
}

/// `settings.json`'s `toolbar` object.
fn saved(run: &crate::Run) -> Value {
    std::fs::read_to_string(run.profile().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| v["toolbar"].clone())
        .unwrap_or(Value::Null)
}

/// Waits for the saved pins to be `want`: the app writes them on its settings thread, after the state shows them.
fn check_saved(run: &crate::Run, want: &Value, what: &str, s: &Value) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    while saved(run) != *want && t0.elapsed() < WAIT {
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    check(saved(run) == *want, &format!("{what} ({})", saved(run)), s)
}

/// `toolbar-pins`.
pub fn pins_scenario(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let dir = shots_dir(ctx, &run)?;
    crate::layout::resize(&mut run, 1100.0, 760.0)?;
    let s = run.state().ok_or("no state")?;
    check(
        f(&pins(&s)["terminal"][2]) > 0.0 && f(&pins(&s)["downloads"][2]) > 0.0,
        "Downloads and Terminal are pinned at first",
        &s,
    )?;
    let (cog_x, left_x) = (f(&s["toolbar"]["cog"][0]), f(&s["toolbar"]["ext_x"]));
    // A right click on Terminal: its menu, over the page's still.
    let b = pins(&s)["terminal"].clone();
    right_click(&mut run, &b)?;
    let s = run.wait_for("the Terminal button's menu", WAIT, |s| {
        menu(s) == ["Unpin from the toolbar", "Toolbar settings"]
    })?;
    run.wait_for("the page under its still", WAIT, |s| {
        s["overlay"]["phase"] != "live"
    })?;
    crate::pages::shot(&mut run, &dir, "toolbar-menu", "colours", true)?;
    // Unpin: the button goes (the tools keep their right end at the cog, so their left end moves right by its width),
    // the choice is saved, the page is live.
    pick(&mut run, &s, 0)?;
    let s = run.wait_for("Terminal unpinned", WAIT, |s| {
        menu(s).is_empty()
            && pins(s)["pins"]["terminal"] == false
            && f(&pins(s)["terminal"][2]) == 0.0
            && s["overlay"]["phase"] == "live"
    })?;
    let moved = f(&s["toolbar"]["ext_x"]) - left_x;
    check(
        (f(&s["toolbar"]["cog"][0]) - cog_x).abs() < 0.5 && (20.0..40.0).contains(&moved),
        &format!("the cog stays, the tools' left end moves right by one button ({moved})"),
        &s,
    )?;
    check_saved(
        &run,
        &json!({"downloads": true, "terminal": false}),
        "the pins are saved",
        &s,
    )?;
    // The terminal's key still opens the panel.
    run.key("ctrl+`")?;
    run.wait_for("the terminal opens by its key", WAIT, |s| {
        s["term"]["open"] == true
    })?;
    run.key("ctrl+`")?;
    run.wait_for("the terminal hides by its key", WAIT, |s| {
        s["term"]["open"] == false
    })?;
    // Downloads' menu: Toolbar settings opens the Toolbar section.
    let s = run.state().ok_or("no state")?;
    let b = pins(&s)["downloads"].clone();
    right_click(&mut run, &b)?;
    let s = run.wait_for("the Downloads button's menu", WAIT, |s| menu(s).len() == 2)?;
    pick(&mut run, &s, 1)?;
    let s = run.wait_for("the Toolbar section", WAIT, |s| {
        s["internal_page"] == "Settings" && s["settings"]["section"] == 1 && menu(s).is_empty()
    })?;
    let rows: Vec<(String, bool, bool)> = pins(&s)["rows"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    (
                        r["title"].as_str().unwrap_or_default().to_string(),
                        r["on"] == true,
                        r["locked"] == true,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    check(
        rows == [
            ("Downloads".to_string(), true, false),
            ("Terminal".to_string(), false, false),
            ("Settings".to_string(), true, true),
        ],
        &format!("the section lists every tool ({rows:?})"),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(400));
    crate::pages::shot(&mut run, &dir, "toolbar-settings", "colours", true)?;
    // Terminal's box (row 1) pins it back.
    let s = run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    let c = &pins(&s)["check"];
    let step = f(&pins(&s)["row_step"]);
    check(f(&c[2]) > 0.0, "the boxes have a place", &s)?;
    let (x, y) = (f(&c[0]) + f(&c[2]) / 2.0, f(&c[1]) + f(&c[2]) / 2.0);
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": (y + step).round() as i64}))?;
    let s = run.wait_for("Terminal pinned back from the section", WAIT, |s| {
        pins(s)["pins"]["terminal"] == true && f(&pins(s)["terminal"][2]) > 0.0
    })?;
    check_saved(
        &run,
        &json!({"downloads": true, "terminal": true}),
        "pinned back is saved",
        &s,
    )?;
    // The cog's box (row 2) is locked: a click changes nothing.
    run.cmd(
        json!({"do": "click-at", "x": x.round() as i64, "y": (y + 2.0 * step).round() as i64}),
    )?;
    std::thread::sleep(Duration::from_millis(300));
    let s = run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    check(
        f(&s["toolbar"]["cog"][2]) > 0.0 && pins(&s)["rows"][2]["on"] == true,
        "the cog stays",
        &s,
    )?;
    // Downloads' box (row 0) unpins it from the section too.
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    run.wait_for("Downloads unpinned from the section", WAIT, |s| {
        pins(s)["pins"]["downloads"] == false && f(&pins(s)["downloads"][2]) == 0.0
    })?;
    // The cog's menu: no Unpin; a press outside closes it. Ctrl+W closes the settings tab first (2026-12-12).
    run.key("ctrl+w")?;
    run.wait_for("the settings page closed", WAIT, |s| {
        s["internal_page"].is_null()
    })?;
    let s = run.state().ok_or("no state")?;
    let cog = &s["toolbar"]["cog"];
    right_click(&mut run, &json!([cog[0], cog[1], cog[2]]))?;
    let s = run.wait_for("the cog's menu", WAIT, |s| menu(s) == ["Toolbar settings"])?;
    let page = &s["ui"]["page_rect"];
    let scale = f(&s["ui"]["scale"]).max(0.1);
    let (px, py) = (
        (f(&page[0]) + f(&page[2]) / 2.0) / scale,
        (f(&page[1]) + f(&page[3]) * 0.8) / scale,
    );
    run.cmd(json!({"do": "click-at", "x": px.round() as i64, "y": py.round() as i64}))?;
    run.wait_for("a press outside closed the menu", WAIT, |s| {
        menu(s).is_empty() && s["overlay"]["phase"] == "live" && s["internal_page"].is_null()
    })?;
    run.quit()
}
