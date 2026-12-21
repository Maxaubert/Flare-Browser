//! A site permission shows as an icon in the address field, not as a note at the sidebar's foot (Max, 2026-12-21:
//! "don't show that; you can have an icon in the url bar and you can click it to readjust the setting for that").
//!
//! - `permission-icon` (dark, accent #f04f4f) and `permission-icon-light`: no icon before a site asked; the page asks
//!   for the location; Block in the drawer gives the struck-through icon and the page is refused; a click on the icon
//!   opens its menu; Allow takes effect in the same document; the tooltip names it; Block then takes the grant away
//!   (the page loads again) and refuses; Ask next time removes the icon and the drawer asks again. Location only: a
//!   camera or a microphone needs a device. Shots of the window and of the menu are written.

use std::time::Duration;

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::tabs::{WAIT, check, start_with_settings};
use crate::{Ctx, Run};

/// Asks for the location; `window.fbAnswer` says how it ended ("ok", or "code1" refused, 2 unavailable, 3 late).
const ASK: &str = "window.fbAnswer = 'waiting'; navigator.geolocation.getCurrentPosition(\
    () => { window.fbAnswer = 'ok' }, e => { window.fbAnswer = 'code' + e.code }, { timeout: 3000 }); 1";
const ANSWER: &str = "window.fbAnswer || 'none'";

pub fn dark(ctx: &Ctx) -> Result<(), String> {
    scenario(ctx, "dark")
}

pub fn light(ctx: &Ctx) -> Result<(), String> {
    scenario(ctx, "light")
}

fn icons(s: &Value) -> Vec<String> {
    s["perm"]["icons"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|i| i["tip"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The middle of the first icon (the field's middle line is 18 px from the window's top).
fn icon_at(s: &Value) -> Result<(i64, i64), String> {
    let x = s["perm"]["x"].as_f64().unwrap_or(0.0);
    check(
        x > 0.0 && s["perm"]["w"].as_f64().unwrap_or(0.0) > 0.0,
        &format!("the icon has a place in the address field ({})", s["perm"]),
        s,
    )?;
    Ok(((x + 11.0).round() as i64, 18))
}

fn open_menu(run: &mut Run, head: &str) -> Result<Value, String> {
    let s = run.cmd(json!({"do": "noop"}))?;
    let (x, y) = icon_at(&s)?;
    run.cmd(json!({"do": "click-at", "x": x, "y": y}))?;
    run.wait_for(&format!("the menu headed {head}"), WAIT, |s| {
        s["perm"]["menu"]["items"][0] == head
    })
}

/// A click on the open menu's row (28 px each, 4 px of padding above).
fn pick(run: &mut Run, menu: &Value, row: i64) -> Result<(), String> {
    let r = &menu["perm"]["menu"]["rect"];
    let x = r[0].as_f64().unwrap_or(0.0) + 100.0;
    let y = r[1].as_f64().unwrap_or(0.0) + 4.0 + 28.0 * row as f64 + 14.0;
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    run.wait_for("the menu gone", WAIT, |s| s["perm"]["menu"].is_null())?;
    Ok(())
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str, what: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(400));
    let path = shot_path(ctx, run, name)?;
    let want = path.to_string_lossy().to_string();
    run.cmd(json!({"do": what, "path": want}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

/// The page asks and the drawer is answered with `button` (the app takes an answer only a moment after it showed).
fn ask_and_answer(run: &mut Run, button: i64) -> Result<(), String> {
    run.script(false, ASK)?;
    run.wait_for("the drawer's question", WAIT, |s| {
        s["perm"]["drawer"] == true
    })?;
    std::thread::sleep(Duration::from_millis(800));
    run.cmd(json!({"do": "perm-choose", "button": button}))?;
    run.wait_for("the drawer gone", WAIT, |s| s["perm"]["drawer"] == false)?;
    Ok(())
}

/// The page asks and is refused at once, with no question.
fn refused(run: &mut Run, when: &str) -> Result<(), String> {
    run.script(false, ASK)?;
    run.script_until(false, &format!("a refusal {when}"), ANSWER, WAIT, |v| {
        v == "code1"
    })?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["perm"]["drawer"] == false,
        "no question for a blocked site",
        &s,
    )
}

fn scenario(ctx: &Ctx, appearance: &str) -> Result<(), String> {
    let mut run = start_with_settings(
        ctx,
        "/nav-1",
        "fb-e2e nav 1",
        json!({"appearance": appearance, "accent": "#f04f4f"}),
    )?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(icons(&s).is_empty(), "no icon before the site asked", &s)?;

    ask_and_answer(&mut run, 2)?;
    run.wait_for("the blocked icon", WAIT, |s| {
        icons(s) == ["Location blocked"] && s["perm"]["icons"][0]["tone"] == 1
    })?;
    run.script_until(false, "the refusal", ANSWER, WAIT, |v| v == "code1")?;
    shot(
        ctx,
        &mut run,
        &format!("permission-icon-blocked-{appearance}"),
        "snapshot",
    )?;

    let menu = open_menu(&mut run, "Location blocked")?;
    check(
        menu["perm"]["menu"]["items"][3] == "Ask next time"
            && menu["perm"]["menu"]["glyphs"][2] == "check",
        &format!("Block is marked ({})", menu["perm"]["menu"]),
        &menu,
    )?;
    shot(
        ctx,
        &mut run,
        &format!("permission-icon-menu-{appearance}"),
        "menu-shot",
    )?;
    pick(&mut run, &menu, 1)?;
    run.wait_for("the allowed icon", WAIT, |s| {
        icons(s) == ["Location allowed"] && s["perm"]["icons"][0]["tone"] == 0
    })?;
    // The same document asks again: no question, and the app tells the engine yes. What the page then gets also
    // depends on the PC (Windows' location may be off), so it is only printed.
    let before = run.cmd(json!({"do": "noop"}))?["perm"]["answered"][0]
        .as_u64()
        .unwrap_or(0);
    run.script(false, ASK)?;
    let s = run.wait_for("the app's yes with no reload", WAIT, |s| {
        let a = &s["perm"]["answered"];
        a[0].as_u64().unwrap_or(0) > before && a[1] == "location" && a[2] == true
    })?;
    check(s["perm"]["drawer"] == false, "no question after Allow", &s)?;
    let answer = run.script_until(false, "an answer", ANSWER, WAIT, |v| v != "waiting")?;
    println!("    the page got {answer}");
    let s = run.cmd(json!({"do": "noop"}))?;

    let (x, y) = icon_at(&s)?;
    run.cmd(json!({"do": "hover-at", "x": x, "y": y}))?;
    run.wait_for("the icon's tooltip", WAIT, |s| {
        s["extensions"]["tip"]["want"] == "Location allowed"
            || s["extensions"]["tip"]["shown"] == "Location allowed"
    })?;
    shot(
        ctx,
        &mut run,
        &format!("permission-icon-allowed-{appearance}"),
        "snapshot",
    )?;

    // Block takes the grant away: the page loads again (its mark is gone) and is refused.
    run.script(false, "window.fbSame = 1")?;
    let menu = open_menu(&mut run, "Location allowed")?;
    check(
        menu["perm"]["menu"]["items"][4] == "Block or Ask reloads page",
        "the menu says the page will reload",
        &menu,
    )?;
    pick(&mut run, &menu, 2)?;
    run.script_until(false, "the reload", "window.fbSame || 0", WAIT, |v| v == 0)?;
    run.wait_for("blocked again", WAIT, |s| icons(s) == ["Location blocked"])?;
    refused(&mut run, "after Block")?;

    // Ask next time: the icon goes, and the next request is a question.
    let menu = open_menu(&mut run, "Location blocked")?;
    pick(&mut run, &menu, 3)?;
    run.wait_for("no icon", WAIT, |s| icons(s).is_empty())?;
    ask_and_answer(&mut run, 0)?;
    run.wait_for("allowed for now", WAIT, |s| {
        icons(s) == ["Location allowed for now"]
    })?;
    run.quit()
}
