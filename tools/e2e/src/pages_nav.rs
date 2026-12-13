//! The browser's own pages open as tabs (Max, 2026-12-12: "also settings and other different things should open as
//! tabs when you click them"; before, PR 16 made them pages of the tab, over its page). For each of the history,
//! downloads, settings (Ctrl+,), ad blocking and extensions pages (`pages-tabs`):
//!
//! - Its way in (key or button) opens a tab of its own after the tab in front, in front: its row has the page's
//!   title, the address field its name, Back is off, and the web tab's page is hidden behind it (no still).
//! - The same way in again switches to that tab: one tab per page. The ad blocking and extensions sections share
//!   the settings tab.
//! - Picking the web tab shows its page live with no page over it; picking the page tab again shows the page.
//! - Its close (Ctrl+W, the page's own close, the row's close) closes the tab, and the front goes back to the tab
//!   it was opened from, live.
//! - An address entered on the page tab turns it into a web tab in its place, live.
//!
//! On a hidden desktop (`tools/e2e/hidden.ps1`) it runs with `--e2e-focus`, the focus calls included.

use std::time::Duration;

use serde_json::{Value, json};

use crate::frames::{Area, Recorder, wall_ms};
use crate::tabs::front_title;
use crate::{Ctx, Run, check_park};

const NAV1: &str = "fb-e2e nav 1";
const NAV2: &str = "fb-e2e nav 2";
const WAIT: Duration = Duration::from_secs(10);

/// The pages: the label the address field shows, and the title of the tab it lives in.
const PAGES: [(&str, &str); 5] = [
    ("History", "History"),
    ("Downloads", "Downloads"),
    ("Settings", "Settings"),
    ("Shield", "Settings"),
    ("Extensions", "Settings"),
];

fn way_in(run: &mut Run, label: &str) -> Result<(), String> {
    match label {
        "History" => run.key("ctrl+h")?,
        "Downloads" => run.cmd(json!({"do": "downloads"}))?,
        "Settings" => run.key("ctrl+comma")?,
        "Shield" => run.cmd(json!({"do": "shield"}))?,
        _ => run.cmd(json!({"do": "extensions"}))?,
    };
    Ok(())
}

fn tabs(s: &Value) -> &[Value] {
    s["tabs"].as_array().map_or(&[], Vec::as_slice)
}

/// The page `label` shows in its tab, in front at `index`, with `count` tabs in all.
fn on_page_tab(
    run: &mut Run,
    what: &str,
    label: &str,
    tab: &str,
    index: usize,
    count: usize,
) -> Result<Value, String> {
    let s = run.wait_for(what, WAIT, |s| {
        s["internal_page"] == label
            && s["ui"]["address"] == label
            && s["active_index"] == index
            && tabs(s).len() == count
            && tabs(s)[index]["app_page"] == tab
            && tabs(s)[index]["title"] == tab
    })?;
    if s["bar"]["can_back"] == true {
        return Err(format!("{label}: Back is on in the page's tab"));
    }
    if s["bar"]["window_title"] != label {
        return Err(format!(
            "{label}: the window's title is {}",
            s["bar"]["window_title"]
        ));
    }
    if s["overlay"]["phase"] != "live" {
        return Err(format!(
            "{label}: the page tab is under a still ({})",
            s["overlay"]["phase"]
        ));
    }
    if tabs(&s)[0]["probe"]["visible"] == true {
        return Err(format!(
            "{label}: the web tab's page shows over the page tab"
        ));
    }
    Ok(s)
}

/// No page is up and the tab in front shows `title` at `url`, live, the field showing its address.
fn web_front(run: &mut Run, what: &str, url: &str, title: &str) -> Result<Value, String> {
    run.wait_for(what, Duration::from_secs(20), |s| {
        s["internal_page"].is_null()
            && s["title"] == title
            && s["bar"]["loading"] != true
            && s["overlay"]["phase"] == "live"
            && s["probe"]["visible"] == true
            && s["ui"]["address"]
                .as_str()
                .is_some_and(|a| a.starts_with(url))
            && s["downloads"]["shown"] != true
            && s["extensions"]["shown"] != true
            && s["adblock"]["shown"] != true
            && s["settings"]["shown"] != true
    })
}

/// `favicon-sharp`: the engine's own icon is 16 px whatever the screen's scale; the app gets the icon's file drawn
/// large: a PNG at its 32 px, an SVG at 64 px, the latter under a page whose rules allow no script.
pub fn favicon_sharp(ctx: &Ctx) -> Result<(), String> {
    let png = format!("{}/icon-page", ctx.base);
    let mut run = Run::start(ctx, &png)?;
    let wide = |s: &Value, w: u64| {
        s["tabs"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t["active"] == true && t["favicon_w"] == w))
    };
    run.wait_for("the PNG icon at its 32 px", Duration::from_secs(45), |s| {
        wide(s, 32)
    })?;
    let svg = format!("{}/icon-svg", ctx.base);
    run.cmd(json!({"do": "address", "text": svg}))?;
    run.wait_for(
        "the SVG icon drawn at 64 px",
        Duration::from_secs(30),
        |s| front_title(s, "fb-e2e svg icon") && wide(s, 64),
    )?;
    run.quit()
}

/// `pages-tabs`.
pub fn tabs_scenario(ctx: &Ctx) -> Result<(), String> {
    let (nav1, nav2) = (format!("{}/nav-1", ctx.base), format!("{}/nav-2", ctx.base));
    // On a hidden desktop the window takes the keys for real, as on Max's screen (the focus calls run).
    let flags: Vec<std::ffi::OsString> = if ctx.hidden_desktop {
        vec!["--e2e-focus".into()]
    } else {
        Vec::new()
    };
    let mut run = Run::start_with(ctx, &nav1, &flags, |_| Ok(()))?;
    let s = run.wait_for("the first page", Duration::from_secs(45), |s| {
        front_title(s, NAV1)
    })?;
    check_park(&s)?;
    for (label, tab) in PAGES {
        // Its way in: a tab of its own after the web tab, in front.
        way_in(&mut run, label)?;
        on_page_tab(&mut run, &format!("{label}: its tab"), label, tab, 1, 2)?;
        // Again: the same tab.
        way_in(&mut run, label)?;
        on_page_tab(&mut run, &format!("{label}: one tab"), label, tab, 1, 2)?;
        println!("  {label}: opens in the {tab} tab, and again switches to it");

        // The web tab, then the page tab again.
        run.cmd(json!({"do": "pick", "index": 0}))?;
        web_front(&mut run, &format!("{label}: the web tab"), &nav1, NAV1)?;
        run.cmd(json!({"do": "pick", "index": 1}))?;
        on_page_tab(
            &mut run,
            &format!("{label}: picked again"),
            label,
            tab,
            1,
            2,
        )?;
        // From the web tab, the way in switches to it too.
        run.cmd(json!({"do": "pick", "index": 0}))?;
        web_front(&mut run, &format!("{label}: the web tab"), &nav1, NAV1)?;
        way_in(&mut run, label)?;
        on_page_tab(
            &mut run,
            &format!("{label}: switched to from the web tab"),
            label,
            tab,
            1,
            2,
        )?;
        println!("  {label}: switching away and back keeps it");

        // Its close: Ctrl+W, then the row's close button. The front goes back to the web tab, live.
        run.key("ctrl+w")?;
        let s = web_front(&mut run, &format!("{label}: Ctrl+W"), &nav1, NAV1)?;
        if tabs(&s).len() != 1 {
            return Err(format!("{label}: {} tabs after the close", tabs(&s).len()));
        }
        way_in(&mut run, label)?;
        on_page_tab(&mut run, &format!("{label}: open again"), label, tab, 1, 2)?;
        run.cmd(json!({"do": "close", "index": 1}))?;
        web_front(&mut run, &format!("{label}: the row's close"), &nav1, NAV1)?;
        println!("  {label}: Ctrl+W and the row's close close the tab, back to the page");

        // An address entered on it: the tab becomes a web tab in its place.
        way_in(&mut run, label)?;
        on_page_tab(&mut run, &format!("{label}: open again"), label, tab, 1, 2)?;
        run.cmd(json!({"do": "address", "text": nav2}))?;
        let s = web_front(&mut run, &format!("{label}: an address"), &nav2, NAV2)?;
        if s["active_index"] != 1 || tabs(&s).len() != 2 || !tabs(&s)[1]["app_page"].is_null() {
            return Err(format!(
                "{label}: the address did not take the tab's place ({} tabs, {} in front)",
                tabs(&s).len(),
                s["active_index"]
            ));
        }
        run.cmd(json!({"do": "close", "index": 1}))?;
        web_front(&mut run, "back on the first tab", &nav1, NAV1)?;
        println!("  {label}: an address turns its tab into a web tab");
    }
    // The pages' own close commands (their X and Escape run the same calls). The cog opens the settings tab at the
    // section shown last (Ad blocking, just before).
    for (open, close, label) in [
        ("extensions", "ext-close", "Extensions"),
        ("shield", "shield-close", "Shield"),
        ("settings", "settings-close", "Shield"),
    ] {
        run.cmd(json!({"do": open}))?;
        on_page_tab(&mut run, &format!("{label}: open"), label, "Settings", 1, 2)?;
        run.cmd(json!({"do": close}))?;
        web_front(&mut run, &format!("{label}: its own close"), &nav1, NAV1)?;
    }
    run.key("ctrl+h")?;
    on_page_tab(&mut run, "History: open", "History", "History", 1, 2)?;
    run.cmd(json!({"do": "history-close"}))?;
    web_front(&mut run, "History: its own close", &nav1, NAV1)?;
    println!("  the pages' own close buttons close their tabs");
    run.quit()
}

/// `newtab-no-stale-page` (Max, 2026-12-12: "opening a new tab flashes the settings tab"): after the settings tab
/// was in front, a web tab's page covers the window's own pixels. A new tab hides that page before its own is up,
/// so no frame the window shows then may be the settings page.
pub fn new_tab_stale(ctx: &Ctx) -> Result<(), String> {
    let green = format!("{}/green", ctx.base);
    let mut run = Run::start(ctx, &green)?;
    let s = run.wait_for("the first page", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e green")
    })?;
    check_park(&s)?;
    let area = crate::omni::page_area(&s);
    // No column is left out: there is no bar here.
    let area = Area {
        skip: (0, 0),
        ..area
    };

    // One recording over the whole walk: the window's GDI paints reach `PrintWindow` only while one runs.
    let rec = Recorder::start(run.hwnd()?, area, [0, 0, 0]);
    run.key("ctrl+comma")?;
    run.wait_for("the settings tab", WAIT, |s| {
        s["internal_page"] == "Settings"
    })?;
    std::thread::sleep(Duration::from_millis(800));
    let on_settings = wall_ms();

    // Back on the web tab, then a new tab.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    web_front(&mut run, "the web tab", &green, "fb-e2e green")?;
    std::thread::sleep(Duration::from_millis(800));
    let new_tab = wall_ms();
    run.key("ctrl+t")?;
    std::thread::sleep(Duration::from_millis(1500));
    let all = rec.finish()?;
    let settings = all
        .iter()
        .rfind(|f| f.ms < on_settings)
        .ok_or("no frame of the settings page")?
        .mean;
    // A page never painted reads black, and then no frame could match it: that proves nothing.
    if settings == [0, 0, 0] {
        return Err("the recording never saw the settings page painted".into());
    }
    let frames: Vec<_> = all.into_iter().filter(|f| f.ms >= new_tab).collect();
    let mut seen: Vec<([u8; 3], usize)> = Vec::new();
    for f in &frames {
        match seen.last_mut() {
            Some((m, n)) if *m == f.mean => *n += 1,
            _ => seen.push((f.mean, 1)),
        }
    }
    println!("    settings {settings:?}; after Ctrl+T (mean, frames): {seen:?}");
    let stale = frames.iter().filter(|f| f.mean == settings).count();
    if stale > 0 {
        return Err(format!(
            "{stale} of {} frames showed the settings page after Ctrl+T",
            frames.len()
        ));
    }
    run.quit()
}
