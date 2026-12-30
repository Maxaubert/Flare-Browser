//! `page-full` (issue 132): a page in full screen has the whole window, with the banner that says how to leave it.
//!
//! A real click (DevTools Protocol) starts it, as `requestFullscreen` needs one. The window's own mode is never changed
//! under `--e2e` (it would come onto the screen): the state says what was wanted.

use serde_json::{Value, json};

use crate::glance::click;
use crate::omni::shot_path;
use crate::tabs::{WAIT, check, front_title, start_with_settings, tabs};
use crate::{Ctx, Run, shots};

pub(crate) const TITLE: &str = "fb-e2e full screen";

pub(crate) fn enter(run: &mut Run) -> Result<Value, String> {
    run.script(false, "window.fbAsk = null, 0")?;
    // The engine grants it only to a page that has the focus, which the parked window never has.
    run.cdp("Page.bringToFront", &json!({}))?;
    run.cdp(
        "Emulation.setFocusEmulationEnabled",
        &json!({"enabled": true}),
    )?;
    click(run, "go", 0)?;
    let said = run.script_until(
        false,
        "the engine's answer to the request",
        "window.fbAsk",
        WAIT,
        |v| v.as_str().is_some_and(|a| a != "asked"),
    )?;
    if said != "in" {
        return Err(format!("full screen was {said}"));
    }
    run.wait_for("the page over the whole window", WAIT, |s| {
        let (win, page) = (&s["ui"]["window"], &s["ui"]["page_rect"]);
        s["full"]["on"] == true
            && page[0] == 0
            && page[1] == 0
            && page[2] == win[0]
            && page[3] == win[1]
            && s["probe"]["bounds"] == *page
    })
}

fn left(run: &mut Run, how: &str, before: &Value) -> Result<Value, String> {
    let rect = before["ui"]["page_rect"].clone();
    run.wait_for(&format!("the window as it was, after {how}"), WAIT, |s| {
        s["full"]["on"] == false && s["full"]["banner"].is_null() && s["ui"]["page_rect"] == rect
    })
}

/// The page itself is out of full screen too.
fn page_left(run: &mut Run) -> Result<(), String> {
    run.script_until(
        false,
        "the page out of full screen",
        "document.fullscreenElement === null",
        WAIT,
        |v| v == true,
    )
    .map(drop)
}

pub fn full(ctx: &Ctx) -> Result<(), String> {
    let mut run = start_with_settings(ctx, "/full", TITLE, json!({"appearance": "dark"}))?;
    let before = run.cmd(json!({"do": "noop"}))?;
    check(
        before["full"]["on"] == false,
        "nothing is in full screen",
        &before,
    )?;

    let s = enter(&mut run)?;
    let banner = &s["full"]["banner"];
    check(
        banner["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("127.0.0.1") && t.ends_with("press")),
        &format!("the banner names the site ({banner})"),
        &s,
    )?;
    let n = |v: &Value| v.as_i64().unwrap_or(-1);
    let (b, w) = (&banner["box"], n(&s["ui"]["window"][0]));
    check(
        (n(&b[0]) * 2 + n(&b[2]) - w).abs() <= 1,
        &format!("the banner {b} is centred in {w}"),
        &s,
    )?;
    check(
        s["full"]["window_mode"] == false,
        "the e2e's window changed its mode",
        &s,
    )?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    run.cmd(json!({"do": "noop"}))?;
    let path = shot_path(ctx, &run, "page-full")?;
    shots::save(run.hwnd()?, None, &path)?;
    println!("    shot: {}", path.display());
    // The banner leaves by itself, the page stays.
    let s = run.wait_for("the banner gone", WAIT, |s| s["full"]["banner"].is_null())?;
    check(
        s["full"]["on"] == true,
        "the page is in full screen still",
        &s,
    )?;

    // The page's own way out.
    run.script(false, "void document.exitFullscreen()")?;
    left(&mut run, "the page's own exit", &before)?;

    // Escape with the keys in the window.
    enter(&mut run)?;
    run.key("esc")?;
    left(&mut run, "Escape in the window", &before)?;
    page_left(&mut run)?;

    // The find bar needs the window's rows.
    enter(&mut run)?;
    run.key("ctrl+f")?;
    run.wait_for("the find bar in the window", WAIT, |s| {
        s["full"]["on"] == false && s["ui"]["page_rect"][1] != 0
    })?;
    page_left(&mut run)?;
    run.cmd(json!({"do": "find-close"}))?;
    left(&mut run, "the find bar", &before)?;

    // Another tab ends it, and the tab is not in it when it is back.
    enter(&mut run)?;
    run.key("ctrl+t")?;
    let s = run.wait_for("a new tab in the window", WAIT, |s| tabs(s).len() == 2)?;
    check(s["full"]["on"] == false, "a new tab in full screen", &s)?;
    run.key("ctrl+w")?;
    run.wait_for("the first tab again", WAIT, |s| tabs(s).len() == 1)?;
    left(&mut run, "another tab", &before)?;
    page_left(&mut run)?;
    run.quit()
}

/// `page-full-esc` (hidden desktop only): Escape typed as Windows delivers it, into the engine's own window.
pub fn escape(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/full", ctx.base);
    let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |_| Ok(()))?;
    run.wait_for("the page", WAIT, |s| {
        front_title(s, TITLE) && s["loading"] != true
    })?;
    let before = run.cmd(json!({"do": "noop"}))?;
    enter(&mut run)?;
    run.cmd(json!({"do": "os-key", "key": "esc"}))?;
    left(&mut run, "a real Escape in the page", &before).map_err(|e| {
        let s = run.state().unwrap_or_default();
        format!(
            "{} {}",
            s["page_keys"],
            e.chars().take(200).collect::<String>()
        )
    })?;
    page_left(&mut run)?;
    run.quit()
}

/// `page-full-keys` (hidden desktop only): who has the keys once a full screen ended. The page after Escape; the find
/// bar, the terminal in its own window and the new tab's address field, which the page must not take them back from.
pub fn keys(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/full", ctx.base);
    let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |_| Ok(()))?;
    run.wait_for("the page", WAIT, |s| {
        front_title(s, TITLE) && s["loading"] != true
    })?;
    // The window's own class: the keys are not in the page's child window.
    let window = |s: &Value| s["keys_class"] == "Window Class";

    enter(&mut run)?;
    run.cmd(json!({"do": "os-key", "key": "esc"}))?;
    run.wait_for("the page with the keys after Escape", WAIT, |s| {
        s["full"]["on"] == false && !window(s) && s["keys_class"] != ""
    })?;

    enter(&mut run)?;
    run.key("ctrl+f")?;
    // A page that takes the keys back has done so by then.
    std::thread::sleep(std::time::Duration::from_millis(500));
    run.cmd(json!({"do": "noop"}))?;
    run.wait_for("the find bar with the keys", WAIT, |s| {
        s["full"]["on"] == false && s["find"]["focused"] == true && window(s)
    })?;
    run.cmd(json!({"do": "find-close"}))?;

    // The person is in the terminal's own window when the page leaves full screen by itself.
    crate::term::open(&mut run)?;
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the terminal in its own window", WAIT, |s| {
        s["term"]["window"]["styled"] == true
    })?;
    enter(&mut run)?;
    run.cmd(json!({"do": "term-focus"}))?;
    run.wait_for("the terminal's window with the keys", WAIT, |s| {
        s["full"]["on"] == true && s["term"]["window"]["focused"] == true && window(s)
    })?;
    run.script(false, "void document.exitFullscreen()")?;
    run.wait_for("the page out of full screen by itself", WAIT, |s| {
        s["full"]["on"] == false
    })?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["term"]["window"]["focused"] == true && window(&s),
        "the terminal's window kept the keys",
        &s,
    )?;
    run.cmd(json!({"do": "term-hide"}))?;

    enter(&mut run)?;
    run.key("ctrl+t")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    run.cmd(json!({"do": "noop"}))?;
    run.wait_for("the new tab's address field with the keys", WAIT, |s| {
        s["full"]["on"] == false
            && tabs(s).len() == 2
            && s["ui"]["address_focused"] == true
            && window(s)
    })?;
    run.quit()
}

/// The person goes to another window and comes back: what had the keys has them again, the page (Space on a video, with
/// no click first) or the find bar.
pub fn back(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/full", ctx.base);
    let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |_| Ok(()))?;
    run.wait_for("the page", WAIT, |s| {
        front_title(s, TITLE) && s["loading"] != true
    })?;
    let window = |s: &Value| s["keys_class"] == "Window Class";
    let page = |s: &Value| {
        s["keys_class"]
            .as_str()
            .unwrap_or("")
            .starts_with("Chrome_")
    };
    // A page's way out of full screen gives it the keys.
    enter(&mut run)?;
    run.cmd(json!({"do": "os-key", "key": "esc"}))?;
    run.wait_for("the page with the keys", WAIT, |s| {
        s["full"]["on"] == false && page(s)
    })?;
    run.script(
        false,
        "void addEventListener('keydown', (e) => { if (e.code === 'Space') document.title = 'space' })",
    )?;
    for _ in 0..2 {
        run.cmd(json!({"do": "os-away", "on": true}))?;
        run.wait_for("another window in front", WAIT, |s| {
            s["keys_class"] == "Static"
        })?;
        run.cmd(json!({"do": "os-away", "on": false}))?;
        run.wait_for("the page with the keys again", WAIT, page)?;
    }
    run.cmd(json!({"do": "os-key", "key": "space"}))?;
    run.wait_for("Space in the page", WAIT, |s| front_title(s, "space"))?;

    run.key("ctrl+f")?;
    run.wait_for("the find bar with the keys", WAIT, |s| {
        s["find"]["focused"] == true && window(s)
    })?;
    run.cmd(json!({"do": "os-away", "on": true}))?;
    run.wait_for("another window in front again", WAIT, |s| {
        s["keys_class"] == "Static"
    })?;
    run.cmd(json!({"do": "os-away", "on": false}))?;
    run.wait_for("the window with the keys", WAIT, window)?;
    // A page that takes them has done so by then.
    std::thread::sleep(std::time::Duration::from_millis(400));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        window(&s) && s["find"]["focused"] == true,
        "the find bar has the keys again",
        &s,
    )?;
    run.quit()
}
