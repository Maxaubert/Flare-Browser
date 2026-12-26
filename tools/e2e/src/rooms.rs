//! Rooms (docs/rooms.md), against the real engine.
//!
//! - `rooms`: with no rooms there is no room row, and the session file is version 2. A new room, then the list's pick
//!   and the two keys go between them; the pages live on, hidden; the tab menu's "Move to room..." moves a tab; the
//!   last tab of a room closes and the window stays; Remove closes a room's tabs with it, or brings them together.
//! - `rooms-split`: both halves of a split hide with their room and come back where they stood.
//! - `rooms-restore`: a restart brings every room back, with its name, colour and tabs; only the front tab loads.
//! - `rooms-windows`: a window with rooms closes and its rooms go to the other window, which says so. The only tab of
//!   the room in front goes to a window of its own.
//! - `rooms-helper`: an AI tool's tab numbers are refused once the person went to another room, or removed one, also
//!   when another tool made a new list.
//! - `rooms-terminal`: the two keys, typed in the terminal's own window.
//! - `rooms-keys` (hidden desktop only, `--e2e-focus`): the two keys as Windows hands them to a page that fights for
//!   every key. With no rooms the page has them.
//! - `rooms-downgrade`: by name only, with `--old-exe <a release without rooms>`: that release opens the room in front
//!   and keeps the file; this build then has every room back, with what the old one opened.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::private::ask;
use crate::quick_keys;
use crate::tabs::{WAIT, active, check, front_title, ids, open_tab, start, tabs};
use crate::{Ctx, Run, check_park};

const START: Duration = Duration::from_secs(45);

fn rooms_of(s: &Value) -> &[Value] {
    s["rooms"].as_array().map_or(&[], Vec::as_slice)
}

/// The names of the rooms, the one in front with a star.
fn names(s: &Value) -> Vec<String> {
    let star = |r: &Value| if r["front"] == true { "*" } else { "" };
    (rooms_of(s).iter())
        .map(|r| format!("{}{}", star(r), r["name"].as_str().unwrap_or("?")))
        .collect()
}

/// The ids of the tabs of the room at `k`.
fn in_room(s: &Value, k: usize) -> Vec<String> {
    let list = s["rooms"][k]["tabs"].as_array();
    (list.into_iter().flatten())
        .filter_map(|t| t["id"].as_str().map(str::to_string))
        .collect()
}

/// The end of the addresses of the room at `k`'s tabs.
fn pages(s: &Value, k: usize) -> Vec<String> {
    let list = s["rooms"][k]["tabs"].as_array();
    (list.into_iter().flatten())
        .filter_map(|t| t["url"].as_str())
        .map(|u| u.rsplit('/').next().unwrap_or(u).to_string())
        .collect()
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str, what: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(300));
    let path = shot_path(ctx, run, name)?;
    run.cmd(json!({"do": what, "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

/// Picks the room at `k` in the room row's list.
pub(crate) fn go(run: &mut Run, k: usize) -> Result<Value, String> {
    run.cmd(json!({"do": "room-menu"}))?;
    run.wait_for("the rooms' list", WAIT, |s| {
        s["tool_menu"].as_array().map(Vec::len) == Some(rooms_of(s).len() + 1)
    })?;
    run.cmd(json!({"do": "tool-pick", "item": k}))?;
    run.wait_for("the room in front", WAIT, |s| {
        s["rooms"][k]["front"] == true && s["tool_menu"].is_null()
    })
}

/// Page a and page b in "Work", page c in "Home"; Work is in front, with page a.
fn two_rooms(ctx: &Ctx, run: &mut Run) -> Result<Value, String> {
    open_tab(run, ctx, "/page-b", "fb-e2e page b")?;
    run.cmd(json!({"do": "room-new"}))?;
    run.cmd(json!({"do": "room-name", "index": 0, "text": "Work"}))?;
    run.cmd(json!({"do": "room-name", "index": 1, "text": "Home"}))?;
    run.cmd(json!({"do": "room-colour", "index": 1, "colour": 5}))?;
    go(run, 1)?;
    let url = format!("{}/page-c", ctx.base);
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for("page c in the second room", WAIT, |s| {
        front_title(s, "fb-e2e page c") && ids(s).len() == 1
    })?;
    go(run, 0)?;
    run.cmd(json!({"do": "pick", "index": 0}))?;
    run.wait_for("page a in the first room", WAIT, |s| {
        front_title(s, "fb-e2e page a") && names(s) == ["*Work", "Home"]
    })
}

pub fn rooms(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        rooms_of(&s).is_empty() && s["layout"]["room_h"] == 0.0,
        "no rooms and no room row",
        &s,
    )?;
    run.key("ctrl+shift+pgdn")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        rooms_of(&s).is_empty() && ids(&s) == ["t1"],
        "the key does nothing",
        &s,
    )?;
    run.script(false, "window.fbMark = 7; 1")?;
    let s = two_rooms(ctx, &mut run)?;
    check(
        s["layout"]["room_h"].as_f64().is_some_and(|h| h >= 30.0),
        "the room row",
        &s,
    )?;
    shot(ctx, &mut run, "rooms-window", "snapshot")?;
    let mark = run.script(false, "window.fbMark || 0")?;
    if mark != 7 {
        return Err(format!("page a was loaded again: {mark}"));
    }
    // The other room's page lives, hidden.
    let s = run.cmd(json!({"do": "noop"}))?;
    let home = in_room(&s, 1);
    check(
        s["rooms"][1]["tabs"][0]["view"] == true && s["controllers"].as_u64() >= Some(3),
        "the hidden room's view is there",
        &s,
    )?;
    run.cmd(json!({"do": "room-menu"}))?;
    let s = run.wait_for("the rooms' list", WAIT, |s| s["tool_menu"].is_array())?;
    check(
        s["tool_menu"] == json!(["Work", "Home", "Room settings"]),
        "the list has the rooms",
        &s,
    )?;
    shot(ctx, &mut run, "rooms-list", "menu-shot")?;
    run.cmd(json!({"do": "tool-pick", "item": 1}))?;
    run.wait_for("Home by the list", WAIT, |s| {
        names(s) == ["Work", "*Home"] && front_title(s, "fb-e2e page c")
    })?;
    // The keys go round, both ways.
    run.key("ctrl+shift+pgdn")?;
    run.wait_for("Work by the key", WAIT, |s| {
        names(s) == ["*Work", "Home"] && front_title(s, "fb-e2e page a")
    })?;
    run.key("ctrl+shift+pgup")?;
    run.wait_for("Home by the other key", WAIT, |s| active(s) == home[0])?;
    let s = go(&mut run, 0)?;
    // Page b moves; the person stays.
    let b = ids(&s)[1].clone();
    run.cmd(json!({"do": "menu", "index": 1}))?;
    shot(ctx, &mut run, "rooms-tab-menu", "menu-shot")?;
    run.cmd(json!({"do": "menu-pick", "item": 14}))?;
    let s = run.wait_for("the other rooms", WAIT, |s| s["tool_menu"].is_array())?;
    check(s["tool_menu"] == json!(["Home"]), "only the other room", &s)?;
    run.cmd(json!({"do": "tool-pick", "item": 0}))?;
    let s = run.wait_for("page b in Home", WAIT, |s| in_room(s, 1).contains(&b))?;
    check(
        ids(&s).len() == 1 && front_title(&s, "fb-e2e page a") && names(&s) == ["*Work", "Home"],
        "page a stays in front",
        &s,
    )?;
    // The room's last tab closes: the window stays, with a new tab.
    run.key("ctrl+w")?;
    let s = run.wait_for("a new tab", WAIT, |s| {
        ids(s).len() == 1 && !front_title(s, "fb-e2e page a")
    })?;
    check(names(&s) == ["*Work", "Home"], "the rooms stay", &s)?;
    // A third room closes with its tab; Work stays in front.
    run.cmd(json!({"do": "room-new"}))?;
    let s = go(&mut run, 2)?;
    let gone = active(&s).to_string();
    go(&mut run, 0)?;
    run.cmd(json!({"do": "room-close", "index": 2}))?;
    let s = run.wait_for("two rooms", WAIT, |s| rooms_of(s).len() == 2)?;
    check(
        names(&s) == ["*Work", "Home"]
            && ![in_room(&s, 0), in_room(&s, 1)].concat().contains(&gone),
        "the third is gone with its tab",
        &s,
    )?;
    // Settings, from the list's last row.
    run.cmd(json!({"do": "room-menu"}))?;
    run.wait_for("the rooms' list", WAIT, |s| s["tool_menu"].is_array())?;
    run.cmd(json!({"do": "tool-pick", "item": 2}))?;
    run.wait_for("the settings page", WAIT, |s| ids(s).len() == 2)?;
    shot(ctx, &mut run, "rooms-settings", "snapshot")?;
    run.cmd(json!({"do": "room-remove", "index": 1}))?;
    let s = run.wait_for("one list again", WAIT, |s| rooms_of(s).is_empty())?;
    check(
        ids(&s).len() == 4 && s["layout"]["room_h"] == 0.0,
        "every tab is there and the row is gone",
        &s,
    )?;
    check_park(&s)?;
    run.quit()?;
    let profile = run.take_profile()?;
    let file = on_disk(profile.path())?;
    if file["version"] != 2 || !file["rooms"].is_null() {
        return Err(format!(
            "the file with no rooms: version {}",
            file["version"]
        ));
    }
    Ok(())
}

pub fn keys(ctx: &Ctx) -> Result<(), String> {
    let mut run = quick_keys::start(ctx, None)?;
    quick_keys::focus_field(&mut run)?;
    let codes = |run: &mut Run| run.script(false, "JSON.stringify(window.trappedCodes || [])");
    run.cmd(json!({"do": "os-key", "key": "ctrl+shift+pgdn"}))?;
    std::thread::sleep(Duration::from_millis(500));
    let seen = codes(&mut run)?.to_string();
    // The posted key says no "extended" bit, so the page names it by its place on the number pad.
    if !seen.contains("keydown:PageDown") && !seen.contains("keydown:Numpad3") {
        return Err(format!(
            "with no rooms the page did not get the key: {seen}"
        ));
    }
    run.cmd(json!({"do": "room-new"}))?;
    quick_keys::focus_field(&mut run)?;
    let before = active(&run.cmd(json!({"do": "noop"}))?).to_string();
    run.cmd(json!({"do": "os-key", "key": "ctrl+shift+pgdn"}))?;
    run.wait_for("the second room, by the key in the page", WAIT, |s| {
        s["rooms"][1]["front"] == true && active(s) != before
    })?;
    go(&mut run, 0)?;
    run.wait_for("the first room", WAIT, |s| active(s) == before)?;
    std::thread::sleep(Duration::from_millis(500));
    quick_keys::focus_field(&mut run)?;
    run.cmd(json!({"do": "os-key", "key": "ctrl+shift+pgup"}))?;
    run.wait_for("the second room, by the other key", WAIT, |s| {
        s["rooms"][1]["front"] == true
    })?;
    run.quit()
}

pub fn split(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = two_rooms(ctx, &mut run)?;
    run.cmd(json!({"do": "menu", "index": 1}))?;
    run.cmd(json!({"do": "menu-pick", "item": 6}))?;
    let shown = |s: &Value| -> usize {
        (tabs(s).iter())
            .filter(|t| t["probe"]["visible"] == true)
            .count()
    };
    run.wait_for("both halves", WAIT, |s| shown(s) == 2)?;
    let both = ids(&s);
    let at = |s: &Value| -> Vec<Value> {
        let b = |t: &Value| t["probe"]["bounds"].clone();
        tabs(s).iter().map(b).collect()
    };
    let before = at(&run.cmd(json!({"do": "noop"}))?);
    go(&mut run, 1)?;
    let s = run.wait_for("only Home's page", WAIT, |s| {
        shown(s) == 1 && front_title(s, "fb-e2e page c")
    })?;
    check(
        ids(&s).iter().all(|i| !both.contains(i)),
        "no half is here",
        &s,
    )?;
    go(&mut run, 0)?;
    let s = run.wait_for("both halves again", WAIT, |s| shown(s) == 2)?;
    check(at(&s) == before, "in their places", &s)?;
    run.quit()
}

pub fn restore(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_rooms(ctx, &mut run)?;
    run.quit()?;
    let profile = run.take_profile()?;
    if on_disk(profile.path())?["version"] != 3 {
        return Err("the session file with rooms is not version 3".into());
    }
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the rooms again", START, |s| {
        names(s) == ["*Work", "Home"] && front_title(s, "fb-e2e page a")
    })?;
    check_park(&s)?;
    check(
        pages(&s, 0) == ["page-a", "page-b"] && pages(&s, 1) == ["page-c"],
        "each with its tabs",
        &s,
    )?;
    check(s["rooms"][1]["colour"] == 5, "its colour", &s)?;
    check(s["controllers"] == 1, "only the front tab has a view", &s)?;
    go(&mut run, 1)?;
    run.wait_for("page c wakes", WAIT, |s| front_title(s, "fb-e2e page c"))?;
    run.quit()
}

pub fn windows(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_rooms(ctx, &mut run)?;
    let count = |s: &Value| s["windows"].as_array().map_or(0, Vec::len);
    // Page b goes to a window of its own.
    run.cmd(json!({"do": "menu", "index": 1}))?;
    run.cmd(json!({"do": "menu-pick", "item": 9}))?;
    run.wait_for("a second window", START, |s| count(s) == 2)?;
    // The only tab of Home goes alone too, dragged out: Work stays where it is.
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    go(&mut run, 1)?;
    run.cmd(json!({"do": "drag-start", "index": 0}))?;
    run.cmd(json!({"do": "drag-to", "x": -200, "y": 200}))?;
    run.wait_for("the tab is outside", WAIT, |s| {
        s["drag"]["over"] == "outside"
    })?;
    run.cmd(json!({"do": "drag-drop"}))?;
    run.wait_for("a third window", START, |s| count(s) == 3)?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let s = run.wait_for("a new tab in Home", WAIT, |s| {
        in_room(s, 1).len() == 1 && pages(s, 1) != ["page-c"]
    })?;
    check(
        names(&s) == ["Work", "*Home"] && pages(&s, 0) == ["page-a"],
        "the rooms stay",
        &s,
    )?;
    run.cmd(json!({"do": "focus-window", "index": 2}))?;
    run.wait_for("page c alone", WAIT, |s| front_title(s, "fb-e2e page c"))?;
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("two windows", WAIT, |s| count(s) == 2)?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let url = format!("{}/page-c", ctx.base);
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for("page c again", WAIT, |s| front_title(s, "fb-e2e page c"))?;
    go(&mut run, 0)?;
    // The first one, with the rooms, closes.
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    run.wait_for("the window with the rooms", WAIT, |s| {
        rooms_of(s).len() == 2
    })?;
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("one window that says what came", WAIT, |s| {
        count(s) == 1 && s["full"]["banner"]["text"] == "The closed window's rooms are here now"
    })?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let s = run.wait_for("its rooms are here", WAIT, |s| rooms_of(s).len() == 3)?;
    check(
        front_title(&s, "fb-e2e page b") && names(&s)[1..] == ["Work", "Home"],
        "behind this window's own tabs",
        &s,
    )?;
    go(&mut run, 1)?;
    run.wait_for("page a loads here", WAIT, |s| {
        front_title(s, "fb-e2e page a")
    })?;
    go(&mut run, 2)?;
    run.wait_for("page c loads here", WAIT, |s| {
        front_title(s, "fb-e2e page c")
    })?;
    run.quit()
}

pub fn helper(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_rooms(ctx, &mut run)?;
    let list = ask(&mut run, "tabs", json!({"from": 1}))?.to_string();
    if !list.contains("/page-b") || list.contains("/page-c") {
        return Err(format!("the list has the room in front only: {list}"));
    }
    go(&mut run, 1)?;
    // Another tool's new list does not make the first one's numbers good.
    ask(&mut run, "tabs", json!({"from": 2}))?;
    for (method, params) in [
        ("close_tab", json!({"numbers": [1], "from": 1})),
        ("switch_tab", json!({"number": 1, "from": 1})),
    ] {
        let a = ask(&mut run, method, params)?.to_string();
        if !a.contains("switched rooms") {
            return Err(format!("{method} with another room's numbers: {a}"));
        }
    }
    let s = run.cmd(json!({"do": "noop"}))?;
    check(front_title(&s, "fb-e2e page c"), "nothing closed", &s)?;
    for from in [2, 1] {
        if from == 1 {
            ask(&mut run, "tabs", json!({"from": 1}))?;
        }
        let a = ask(&mut run, "switch_tab", json!({"number": 1, "from": from}))?.to_string();
        if !a.contains("page-c") {
            return Err(format!("{from} after a new list: {a}"));
        }
    }
    // A room behind is removed: its tabs are among these now.
    run.cmd(json!({"do": "room-new"}))?;
    run.cmd(json!({"do": "room-remove", "index": 0}))?;
    let s = run.wait_for("Work's tabs here", WAIT, |s| ids(s).len() == 3)?;
    check(rooms_of(&s).len() == 2, "two rooms are left", &s)?;
    let a = ask(&mut run, "close_tab", json!({"numbers": [1], "from": 1}))?.to_string();
    if !a.contains("switched rooms") {
        return Err(format!("numbers from before a room was removed: {a}"));
    }
    run.quit()
}

pub fn terminal(ctx: &Ctx) -> Result<(), String> {
    let mut run = crate::term::start(ctx)?;
    crate::term::open(&mut run)?;
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the terminal's own window", WAIT, |s| {
        !s["term"]["window"].is_null()
    })?;
    let chord =
        |run: &mut Run, key: &str| run.cmd(json!({"do": "chord", "key": key, "in": "detached"}));
    let before = ids(&run.cmd(json!({"do": "noop"}))?);
    run.cmd(json!({"do": "room-new"}))?;
    chord(&mut run, "ctrl+shift+pgdn")?;
    run.wait_for("the second room", WAIT, |s| {
        s["rooms"][1]["front"] == true && ids(s) != before
    })?;
    chord(&mut run, "ctrl+shift+pgup")?;
    let s = run.wait_for("the first room", WAIT, |s| s["rooms"][0]["front"] == true)?;
    check(
        ids(&s) == before && s["term"]["open"] == true && !s["term"]["window"].is_null(),
        "with its tabs, and the terminal's window stays",
        &s,
    )?;
    run.quit()
}

fn on_disk(profile: &Path) -> Result<Value, String> {
    let file = profile.join(fb_win::names::SESSION_FILE);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn downgrade(ctx: &Ctx) -> Result<(), String> {
    let old = (ctx.old_exe.clone()).ok_or("give --old-exe, a release without rooms")?;
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    two_rooms(ctx, &mut run)?;
    run.quit()?;
    let profile = run.take_profile()?;
    // The older release: the room in front, and nothing of the other.
    let mut run = Run::start_exe(ctx, &old, "", &[], profile)?;
    let s = run.wait_for("the older release", START, |s| {
        ids(s).len() == 2 && front_title(s, "fb-e2e page a")
    })?;
    check(s["rooms"].is_null(), "a release without rooms", &s)?;
    open_tab(&mut run, ctx, "/page-b?later", "fb-e2e page b")?;
    run.quit()?;
    let profile = run.take_profile()?;
    if on_disk(profile.path())?["version"] == 3 {
        return Err("the older release wrote no file of its own".into());
    }
    // This build again: every room, and the old release's tab.
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the rooms are back", START, |s| rooms_of(s).len() == 2)?;
    check(names(&s) == ["*Work", "Home"], "with their names", &s)?;
    check(
        pages(&s, 0) == ["page-a", "page-b", "page-b?later"] && pages(&s, 1) == ["page-c"],
        "with every tab",
        &s,
    )?;
    run.quit()?;
    // Once: the next start has the same two.
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the next start", START, |s| !tabs(s).is_empty())?;
    check(
        names(&s) == ["*Work", "Home"],
        "the rooms came back once",
        &s,
    )?;
    run.quit()
}
