//! `links-behind`: which clicks on a link open its tab behind the page, as in Chrome. The clicks go through the
//! DevTools Protocol, so the page and the engine see them as the person's.
//!
//! - Ctrl+click and the middle button: behind, the first one nearest to the page. Ctrl+Shift+click, Shift with the
//!   middle button and a plain click on a `target=_blank` link: in front.
//! - A page that only stops the click on its way: behind.
//! - A page that handles the click itself (`preventDefault`) keeps it: no tab.
//! - In a sandboxed frame that may open windows: behind. In one that may not, our script leaves the click to the
//!   engine, which opens the tab where it likes: the click is not lost.

use std::time::Duration;

use serde_json::{Value, json};

use crate::glance::press;
use crate::tabs::{WAIT, active, check, front_title, ids, start, tabs, views_follow_front};
use crate::{Ctx, Run, check_park};

const FROM: &str = "fb-e2e links";
const CTRL: u32 = 2;
const SHIFT: u32 = 8;

/// The tab a press opened, at an address ending in `path`: exactly one more than `before`. A second one (our tab and
/// the engine's own for one click) would come a moment later.
fn opened(
    run: &mut Run,
    before: &[String],
    what: &str,
    path: &str,
) -> Result<(Value, String), String> {
    run.wait_for(&format!("the tab of {what}"), WAIT, |s| {
        tabs(s).len() > before.len()
    })?;
    std::thread::sleep(Duration::from_millis(700));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        ids(&s).len() == before.len() + 1,
        &format!("{what} opened more than one tab"),
        &s,
    )?;
    let new = tabs(&s)
        .into_iter()
        .find(|t| !before.iter().any(|b| t["id"] == b.as_str()))
        .unwrap_or_default();
    check(
        new["url"].as_str().is_some_and(|u| u.ends_with(path)),
        &format!("{what} opened {}", new["url"]),
        &s,
    )?;
    let id = new["id"].as_str().unwrap_or("?").to_string();
    Ok((s, id))
}

/// The press opens a tab behind: the page in front stays, on show.
fn behind_page(
    run: &mut Run,
    id: &str,
    button: &str,
    modifiers: u32,
    path: &str,
) -> Result<(Value, String), String> {
    let what = format!("{button} with {modifiers} on {id}");
    let before = ids(&run.cmd(json!({"do": "noop"}))?);
    press(run, id, button, modifiers)?;
    let (s, new) = opened(run, &before, &what, path)?;
    check(
        active(&s) == "t1" && front_title(&s, FROM) && views_follow_front(&s),
        &format!("{what} left the page"),
        &s,
    )?;
    Ok((s, new))
}

/// Back to the page of links, if another tab is in front.
fn back(run: &mut Run) -> Result<(), String> {
    let s = run.cmd(json!({"do": "noop"}))?;
    if active(&s) != "t1" {
        run.cmd(json!({"do": "pick", "index": 0}))?;
    }
    run.wait_for("the page of links in front", WAIT, |s| {
        active(s) == "t1" && front_title(s, FROM) && views_follow_front(s)
    })?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

/// The press opens a tab right beside the page and in front.
fn in_front(
    run: &mut Run,
    id: &str,
    button: &str,
    modifiers: u32,
    path: &str,
) -> Result<(), String> {
    let what = format!("{button} with {modifiers} on {id}");
    let before = ids(&run.cmd(json!({"do": "noop"}))?);
    press(run, id, button, modifiers)?;
    let (s, new) = opened(run, &before, &what, path)?;
    check(
        active(&s) == new && ids(&s).get(1) == Some(&new),
        &format!("{what} did not open in front, beside the page"),
        &s,
    )?;
    back(run)
}

/// What the frame `id` said so far, once it said at least `n` things.
fn frame_said(run: &mut Run, id: &str, n: usize) -> Result<Value, String> {
    run.script_until(
        false,
        &format!("word {n} of the frame {id}"),
        &format!("window.fbFrames['{id}']"),
        WAIT,
        |v| v.as_array().is_some_and(|a| a.len() >= n),
    )
}

pub fn behind(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/links", FROM)?;

    // Two links queued for later: the page stays, and they stand in the order of the clicks.
    let (_, first) = behind_page(&mut run, "one", "left", CTRL, "/page-a")?;
    let (s, second) = behind_page(&mut run, "two", "middle", 0, "/page-b")?;
    check(
        ids(&s) == ["t1".to_string(), first.clone(), second.clone()],
        "the tabs behind are in the order of the clicks",
        &s,
    )?;
    check(tabs(&s)[0]["opened"] == 2, "the page counts its tabs", &s)?;
    // The page behind loads there.
    run.wait_for("the first tab's page, behind", WAIT, |s| {
        active(s) == "t1"
            && tabs(s)
                .iter()
                .any(|t| t["id"] == first.as_str() && t["title"] == "fb-e2e page a")
    })?;

    in_front(&mut run, "one", "left", CTRL | SHIFT, "/page-a")?;
    in_front(&mut run, "two", "middle", SHIFT, "/page-b")?;
    in_front(&mut run, "blank", "left", 0, "/page-c")?;
    // Ctrl and the middle button go behind on a new-window link too.
    behind_page(&mut run, "blank", "left", CTRL, "/page-c")?;
    behind_page(&mut run, "blank", "middle", 0, "/page-c")?;

    // A card that stops the click on its way, and does nothing with it.
    behind_page(&mut run, "held", "left", CTRL, "/page-a")?;
    behind_page(&mut run, "held", "middle", 0, "/page-a")?;

    // The page handles these clicks itself.
    let before = ids(&run.cmd(json!({"do": "noop"}))?);
    for (n, (button, modifiers)) in [("left", CTRL), ("middle", 0)].into_iter().enumerate() {
        press(&mut run, "own", button, modifiers)?;
        run.script_until(false, "the page's own click", "window.fbOwn", WAIT, |v| {
            *v == json!(n + 1)
        })?;
    }
    std::thread::sleep(Duration::from_millis(700));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        ids(&s) == before && active(&s) == "t1" && front_title(&s, FROM),
        "a click the page handled opened a tab",
        &s,
    )?;

    // The frames.
    for id in ["free", "shut"] {
        frame_said(&mut run, id, 1)?;
    }
    std::thread::sleep(Duration::from_millis(500));
    behind_page(&mut run, "free", "left", CTRL, "/page-b")?;
    behind_page(&mut run, "free", "middle", 0, "/page-b")?;
    for (n, (button, modifiers)) in [("left", CTRL), ("middle", 0)].into_iter().enumerate() {
        let what = format!("{button} with {modifiers} in the shut frame");
        let before = ids(&run.cmd(json!({"do": "noop"}))?);
        press(&mut run, "shut", button, modifiers)?;
        let (s, _) = opened(&mut run, &before, &what, "/page-b")?;
        println!("    {what}: a tab, in front: {}", active(&s) != "t1");
        back(&mut run)?;
        // The engine opened it: our script did not stop the click.
        let said = frame_said(&mut run, "shut", n + 2)?;
        check(
            said[n + 1] == "left",
            &format!("{what} was stopped ({said})"),
            &s,
        )?;
    }
    let s = run.cmd(json!({"do": "noop"}))?;
    check_park(&s)?;
    run.quit()
}
