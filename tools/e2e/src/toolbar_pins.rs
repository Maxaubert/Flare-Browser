//! The toolbar's pins (PR 30; Max, 2026-12-07: "let me right click stuff in the toolbar to pin or unpin them, and
//! there should always be a way to pin them back in maybe a toolbar tab in settings for example where i can check off
//! things").
//!
//! - `toolbar-pins`: a right click on the Terminal button opens its menu over the live page (a window of its own);
//!   Unpin takes the button away and saves it; the page is live again. A right click on Downloads, then "Toolbar
//!   settings", opens the settings page's Toolbar section, which lists Downloads, Terminal (unchecked) and Settings
//!   (checked, locked). A click on Terminal's box pins it back (saved); a click on the cog's box changes nothing. The
//!   cog's own menu (its tile in the foot dock) has no Unpin; a press outside a menu closes it. The terminal's key
//!   works with its button gone. The dock holds neither Downloads nor Terminal here (see `foot-dock-edit`).

use std::time::Duration;

use serde_json::{Value, json};

use crate::Ctx;
use crate::pages::shots_dir;
use crate::tabs::start_with_toolbar_tools;
use crate::tabs::{WAIT, check};

/// The boot page with the toolbar's own Downloads and Terminal buttons (the dock does not hold them).
fn start(ctx: &Ctx) -> Result<crate::Run, String> {
    start_with_toolbar_tools(ctx, "/boot", "fb-e2e boot")
}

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
    // A right click on Terminal: its menu, over the live page.
    let b = pins(&s)["terminal"].clone();
    right_click(&mut run, &b)?;
    let s = run.wait_for("the Terminal button's menu", WAIT, |s| {
        menu(s) == ["Unpin from the toolbar", "Toolbar settings"]
    })?;
    check(
        s["overlay"]["phase"] == "live" && s["overlay"]["still_shown"] == false,
        "the page stays live under the menu",
        &s,
    )?;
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
    // The cog is Settings' tile in the foot dock: its menu moves and removes the tile, and leads to the Toolbar
    // section; it has no Unpin.
    let s = run.wait_for("the cog's menu", WAIT, |s| {
        let m = menu(s);
        m.iter().any(|w| w == "Toolbar settings") && !m.iter().any(|w| w.starts_with("Unpin"))
    })?;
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

/// The dock's state (`toolbar.pins` is the toolbar's; this is the foot dock's list and boxes).
fn dock(s: &Value) -> &Value {
    &s["toolbar"]["dock"]
}

/// The dock's list as words.
fn dock_items(s: &Value) -> Vec<String> {
    dock(s)["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `settings.json`'s `foot_dock` list, waited for to be `want` (the app writes it on its settings thread).
fn check_dock_saved(run: &crate::Run, want: &[&str], s: &Value) -> Result<(), String> {
    let read = || -> Vec<String> {
        std::fs::read_to_string(run.profile().join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| {
                v["foot_dock"]["items"].as_array().map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default()
    };
    let t0 = std::time::Instant::now();
    while read() != want && t0.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(30));
    }
    check(
        read() == want,
        &format!("the dock's list is saved ({:?})", read()),
        s,
    )
}

/// `foot-dock-edit` (Max, 2026-12-17: the dock's tiles are rainbow, can be added and removed, and a tool is in the dock
/// or in the toolbar, never both): by default the dock holds Settings, History, Bookmarks, Downloads, Shield,
/// Terminal and Extensions and the toolbar has none of their buttons. A right click on the Downloads tile removes it: the
/// toolbar has its button, the list is saved. A right click on a tile adds it back: the toolbar's button goes.
pub fn dock_scenario(ctx: &Ctx) -> Result<(), String> {
    let mut run = crate::term::start(ctx)?;
    crate::layout::resize(&mut run, 1100.0, 760.0)?;
    let s = run.state().ok_or("no state")?;
    check(
        dock_items(&s)
            == [
                "settings",
                "history",
                "bookmarks",
                "downloads",
                "shield",
                "terminal",
                "extensions",
            ],
        &format!("the dock holds all seven by default ({:?})", dock_items(&s)),
        &s,
    )?;
    let bar = &dock(&s)["toolbar"];
    check(
        bar["downloads"] == false
            && bar["terminal"] == false
            && bar["history"] == false
            && bar["bookmarks"] == false
            && bar["shield"] == false
            && bar["settings"] == false
            && bar["extensions"] == false
            && f(&pins(&s)["downloads"][2]) == 0.0
            && f(&pins(&s)["terminal"][2]) == 0.0,
        "what the dock holds is not in the toolbar",
        &s,
    )?;
    let boxes = dock(&s)["boxes"].clone();
    check(
        boxes.as_array().map(Vec::len) == Some(7),
        &format!("seven tiles are drawn ({boxes})"),
        &s,
    )?;
    // A right click on the Downloads tile (the fourth): its menu.
    right_click(&mut run, &boxes[3])?;
    let s = run.wait_for("the Downloads tile's menu", WAIT, |s| {
        menu(s) == ["Move left", "Move right", "Remove from the dock"]
    })?;
    pick(&mut run, &s, 2)?;
    let s = run.wait_for("Downloads out of the dock, in the toolbar", WAIT, |s| {
        menu(s).is_empty()
            && !dock_items(s).iter().any(|i| i == "downloads")
            && dock(s)["toolbar"]["downloads"] == true
            && f(&pins(s)["downloads"][2]) > 0.0
            && s["overlay"]["phase"] == "live"
    })?;
    check(
        dock_items(&s)
            == [
                "settings",
                "history",
                "bookmarks",
                "shield",
                "terminal",
                "extensions",
            ],
        &format!("the other tiles keep their order ({:?})", dock_items(&s)),
        &s,
    )?;
    check(
        dock(&s)["toolbar"]["terminal"] == false && f(&pins(&s)["terminal"][2]) == 0.0,
        "Terminal is still the dock's only",
        &s,
    )?;
    check_dock_saved(
        &run,
        &[
            "settings",
            "history",
            "bookmarks",
            "shield",
            "terminal",
            "extensions",
        ],
        &s,
    )?;
    // A right click on the first tile (Settings): Add Downloads puts it back at the end, and the toolbar's button goes.
    let boxes = dock(&s)["boxes"].clone();
    right_click(&mut run, &boxes[0])?;
    let s = run.wait_for("Settings' tile menu", WAIT, |s| {
        menu(s).iter().any(|w| w == "Add Downloads")
    })?;
    let at = menu(&s)
        .iter()
        .position(|w| w == "Add Downloads")
        .ok_or("no Add Downloads row")?;
    pick(&mut run, &s, at)?;
    let s = run.wait_for("Downloads back in the dock", WAIT, |s| {
        menu(s).is_empty()
            && dock_items(s).last().is_some_and(|i| i == "downloads")
            && dock(s)["toolbar"]["downloads"] == false
            && f(&pins(s)["downloads"][2]) == 0.0
    })?;
    check_dock_saved(
        &run,
        &[
            "settings",
            "history",
            "bookmarks",
            "shield",
            "terminal",
            "extensions",
            "downloads",
        ],
        &s,
    )?;
    run.quit()
}
