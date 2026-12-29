//! Tiles in the sidebar (docs/tiles.md), against the real engine.
//!
//! - `tiles`: with none there is no grid. A tab becomes a tile; it goes to another page and stays there; its close leaves the
//!   tile without a view, and the next click opens its home. Its address is changed by typing.
//! - `tiles-restart`: a tile that was on another page is at its home after a restart, asleep, in every room.
//! - `tiles-drag`: tiles change places, a tab dropped on them becomes one, a tile dropped on the list becomes a tab.
//! - `tiles-icon`: an icon and a colour are picked in the card over the page; both are there after a restart, and the site's own icon comes back.
//! - `tiles-off`: the switch makes them rows and back; the homes stay.

use std::time::Duration;

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::tabs::{WAIT, active, check, front_title, ids, open_tab, start, tabs, typed};
use crate::{Ctx, Run, check_park, rooms};

const START: Duration = Duration::from_secs(45);

fn list(s: &Value) -> &[Value] {
    s["tiles"]["list"].as_array().map_or(&[], Vec::as_slice)
}

/// The end of each tile's home address.
fn homes(s: &Value) -> Vec<String> {
    let home = |t: &Value| t["home"].as_str().unwrap_or("?").to_string();
    (list(s).iter().map(home))
        .map(|u| u.rsplit('/').next().unwrap_or(&u).to_string())
        .collect()
}

fn view(s: &Value, id: &str) -> bool {
    (tabs(s).iter()).any(|t| t["id"] == id && !t["probe"].is_null())
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(300));
    let path = shot_path(ctx, run, name)?;
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

fn menu(run: &mut Run, index: usize, item: i32) -> Result<Value, String> {
    run.cmd(json!({"do": "menu", "index": index}))?;
    run.cmd(json!({"do": "menu-pick", "item": item}))
}

/// Pages a and b are tiles (b first made, so a is the second), page c is a tab in front.
fn two_tiles(ctx: &Ctx, run: &mut Run) -> Result<Value, String> {
    menu(run, 0, 15)?;
    open_tab(run, ctx, "/page-b", "fb-e2e page b")?;
    menu(run, 1, 15)?;
    open_tab(run, ctx, "/page-c", "fb-e2e page c")?;
    run.wait_for("two tiles and a tab", WAIT, |s| {
        homes(s) == ["page-a", "page-b"] && ids(s).len() == 3
    })
}

pub fn tiles(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(s["tiles"]["h"] == 0.0, "no tile, no grid", &s)?;
    let s = two_tiles(ctx, &mut run)?;
    check(
        s["tiles"]["shown"] == 2 && s["tiles"]["h"].as_f64() > Some(40.0),
        "the grid",
        &s,
    )?;
    shot(ctx, &mut run, "tiles")?;
    let a = ids(&s)[0].clone();
    run.cmd(json!({"do": "tile-open", "index": 0}))?;
    run.wait_for("page a in front", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-c", ctx.base)}))?;
    run.wait_for("away from home", WAIT, |s| {
        front_title(s, "fb-e2e page c") && list(s)[0]["away"] == true && active(s) == a
    })?;
    run.key("ctrl+w")?;
    let s = run.wait_for("the page is closed, the tile is there", WAIT, |s| {
        homes(s) == ["page-a", "page-b"] && ids(s).len() == 3 && active(s) != ids(s)[0]
    })?;
    let a = ids(&s)[0].clone();
    check(!view(&s, &a), "it has no view", &s)?;
    run.cmd(json!({"do": "tile-open", "index": 0}))?;
    run.wait_for("home again", WAIT, |s| {
        front_title(s, "fb-e2e page a") && active(s) == a && list(s)[0]["away"] == false
    })?;
    // Its address, typed in the centered bar.
    menu(&mut run, 0, 18)?;
    run.wait_for("the bar with the home in it", WAIT, |s| {
        s["omni"]["state"] == "open"
    })?;
    run.cmd(json!({"do": "type-here", "text": typed(ctx, "/page-c")}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the new home", WAIT, |s| {
        homes(s) == ["page-c", "page-b"] && front_title(s, "fb-e2e page c")
    })?;
    check_park(&s)?;
    // Removed: a tab again.
    menu(&mut run, 0, 15)?;
    run.wait_for("one tile", WAIT, |s| {
        homes(s) == ["page-b"] && ids(s).len() == 3
    })?;
    run.quit()
}

pub fn restart(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_tiles(ctx, &mut run)?;
    run.cmd(json!({"do": "tile-open", "index": 0}))?;
    run.wait_for("page a in front", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-c", ctx.base)}))?;
    run.wait_for("away from home", WAIT, |s| list(s)[0]["away"] == true)?;
    run.cmd(json!({"do": "pick", "index": 2}))?;
    run.wait_for("the tab in front", WAIT, |s| active(s) == ids(s)[2])?;
    run.cmd(json!({"do": "room-new"}))?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the tab in front again", START, |s| {
        front_title(s, "fb-e2e page c") && ids(s).len() == 3
    })?;
    check(
        homes(&s) == ["page-a", "page-b"] && list(&s).iter().all(|t| t["away"] == false),
        "the tiles are at home",
        &s,
    )?;
    let asleep = ids(&s)[..2].iter().all(|t| !view(&s, t));
    check(asleep && s["controllers"] == 1, "asleep", &s)?;
    let s = rooms::go(&mut run, 1)?;
    check(
        homes(&s) == ["page-a", "page-b"],
        "in the other room too",
        &s,
    )?;
    run.cmd(json!({"do": "tile-open", "index": 0}))?;
    run.wait_for("its home loads", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    run.quit()
}

pub fn drag(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = two_tiles(ctx, &mut run)?;
    run.cmd(json!({"do": "tile-carry", "index": 0, "to": 1}))?;
    run.wait_for("they changed places", WAIT, |s| {
        homes(s) == ["page-b", "page-a"]
    })?;
    // The tab onto the grid.
    let scale = s["ui"]["scale"].as_f64().unwrap_or(1.0);
    let y = (s["tiles"]["y"].as_f64().unwrap_or(0.0) + 20.0) * scale;
    run.cmd(json!({"do": "drag-start", "index": 2}))?;
    run.cmd(json!({"do": "drag-to", "x": 60, "y": y as i64}))?;
    run.wait_for("the grid takes it", WAIT, |s| s["tiles"]["aimed"] == true)?;
    run.cmd(json!({"do": "drag-drop"}))?;
    run.wait_for("three tiles", WAIT, |s| {
        homes(s).len() == 3 && ids(s).len() == 3
    })?;
    // And one out of it.
    run.cmd(json!({"do": "tile-out", "index": 0}))?;
    let s = run.wait_for("two tiles and a tab", WAIT, |s| homes(s).len() == 2)?;
    check(ids(&s).len() == 3, "nothing closed", &s)?;
    run.quit()
}

pub fn icon(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_tiles(ctx, &mut run)?;
    let act = |run: &mut Run, act: &str, with: &str| {
        run.cmd(json!({"do": "tile-icon", "act": act, "with": with}))
    };
    menu(&mut run, 0, 19)?;
    run.wait_for("the card", WAIT, |s| {
        s["tiles"]["picker"]["offered"].as_u64() > Some(100)
    })?;
    act(&mut run, "find", "chatgpt")?;
    let s = run.wait_for("the search", WAIT, |s| {
        s["tiles"]["picker"]["first"][0] == "a:openai"
    })?;
    check(
        s["tiles"]["picker"]["drawn"].as_u64() > Some(0),
        "drawn",
        &s,
    )?;
    shot(ctx, &mut run, "tiles-icon")?;
    act(&mut run, "take", "a:openai")?;
    act(&mut run, "colour", "2")?;
    let has = |s: &Value| {
        list(s)[0]["face"] == "a:openai #f04f4f"
            && list(s)[0]["face_drawn"] == true
            && list(s)[1]["face"].is_null()
    };
    let s = run.wait_for("the tile has it at once", WAIT, has)?;
    check(!s["tiles"]["picker"].is_null(), "the card stays", &s)?;
    act(&mut run, "done", "")?;
    run.wait_for("the page is back", WAIT, |s| {
        s["tiles"]["picker"].is_null() && s["overlay"]["phase"] == "live"
    })?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    run.wait_for("after a restart", START, |s| homes(s).len() == 2 && has(s))?;
    shot(ctx, &mut run, "tiles-icon-restart")?;
    menu(&mut run, 0, 19)?;
    act(&mut run, "site", "")?;
    run.wait_for("the site's icon", WAIT, |s| list(s)[0]["face"].is_null())?;
    run.quit()
}

pub fn off(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_tiles(ctx, &mut run)?;
    run.cmd(json!({"do": "tiles-toggle"}))?;
    let s = run.wait_for("rows", WAIT, |s| s["tiles"]["shown"] == 0)?;
    check(
        s["tiles"]["h"] == 0.0 && homes(&s) == ["page-a", "page-b"],
        "no grid, and the homes stay",
        &s,
    )?;
    run.cmd(json!({"do": "pick", "index": 1}))?;
    run.wait_for("the row opens page b", WAIT, |s| {
        front_title(s, "fb-e2e page b")
    })?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    run.wait_for("still off after a restart", START, |s| {
        s["tiles"]["shown"] == 0 && homes(s).len() == 2
    })?;
    run.cmd(json!({"do": "tiles-toggle"}))?;
    run.wait_for("tiles again", WAIT, |s| s["tiles"]["shown"] == 2)?;
    run.quit()
}
