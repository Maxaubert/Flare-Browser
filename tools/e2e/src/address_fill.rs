//! The toolbar's address field and the centered bar take one rule (Max, 2026-12-20: "make it work like the centered
//! one, it doesn't autofill or show suggestions other than bookmarks").
//!
//! - `address-autofill` (dark, accent #f04f4f) and `address-autofill-light`: typing the start of a visited site in the
//!   toolbar field fills in the rest of its address, selected; the list holds history rows and the bookmark; Backspace
//!   takes the filled rest away and it does not come back by itself; typing on fills again; Enter takes the filled
//!   address. The centered bar gives the same fill and the same rows for the same text. Shots of both are written.

use std::time::Duration;

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::tabs::{WAIT, check, front_title, start_with_settings};
use crate::{Ctx, Run};

/// Types `text` into the toolbar field one key at a time (as a person does: each key is its own event, so the shell
/// has handled one before the next comes).
fn type_keys(run: &mut Run, text: &str) -> Result<(), String> {
    for c in text.chars() {
        // `type-here` goes to what holds the keys; `keys` would select the whole field first, each time.
        run.cmd(json!({"do": "type-here", "text": c.to_string()}))?;
    }
    Ok(())
}

/// The same into the centered bar's window.
fn type_in_bar(run: &mut Run, text: &str) -> Result<(), String> {
    for c in text.chars() {
        run.cmd(json!({"do": "type-here", "text": c.to_string()}))?;
    }
    Ok(())
}

fn rows(s: &Value) -> Vec<String> {
    s["records"]["suggestions"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| r["url"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn field(s: &Value) -> (String, i64, i64) {
    let f = &s["field"];
    (
        f["text"].as_str().unwrap_or_default().to_string(),
        f["selection"][0].as_i64().unwrap_or(-1),
        f["selection"][1].as_i64().unwrap_or(-1),
    )
}

fn bar_field(s: &Value) -> (String, i64, i64) {
    let w = &s["omni"]["window"];
    (
        w["text"].as_str().unwrap_or_default().to_string(),
        w["selection"][0].as_i64().unwrap_or(-1),
        w["selection"][1].as_i64().unwrap_or(-1),
    )
}

/// The selection runs from `from` to the end of `text` (either way round: a filled rest has its cursor at the end).
fn rest_selected(f: &(String, i64, i64), text: &str, from: usize) -> bool {
    let (t, a, b) = f;
    t == text && a.min(b) == &(from as i64) && a.max(b) == &(text.len() as i64)
}

pub fn dark(ctx: &Ctx) -> Result<(), String> {
    scenario(ctx, "dark", "dark")
}

pub fn light(ctx: &Ctx) -> Result<(), String> {
    scenario(ctx, "light", "light")
}

fn scenario(ctx: &Ctx, appearance: &str, name: &str) -> Result<(), String> {
    let host = ctx.base.trim_start_matches("http://").to_string();
    let typed = &host[..host.len() - 2];
    let mut run = start_with_settings(
        ctx,
        "/nav-1",
        "fb-e2e nav 1",
        json!({"appearance": appearance, "accent": "#f04f4f"}),
    )?;
    // History: nav 1 (bookmarked), page a and page b (open in the first tab, so offered as "Switch to tab").
    run.cmd(json!({"do": "star"}))?;
    run.wait_for("nav 1 bookmarked", WAIT, |s| {
        s["records"]["starred"] == true
    })?;
    run.cmd(json!({"do": "address", "text": format!("{host}/page-a")}))?;
    run.wait_for("page a", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    run.cmd(json!({"do": "address", "text": format!("{host}/page-b")}))?;
    run.wait_for("page b", WAIT, |s| front_title(s, "fb-e2e page b"))?;
    run.key("ctrl+t")?;
    run.wait_for("a blank tab in front", WAIT, |s| {
        s["tabs"].as_array().is_some_and(|t| t.len() == 2)
    })?;

    // The toolbar field: the rest of the host after the typed text, selected; history and bookmark rows.
    type_keys(&mut run, typed)?;
    let s = run.wait_for("the toolbar field filled in", WAIT, |s| {
        rest_selected(&field(s), &host, typed.len()) && rows(s).len() >= 2
    })?;
    let toolbar_rows = rows(&s);
    let tab_hits = s["records"]["tab_hits"].clone();
    check(
        toolbar_rows.iter().any(|u| u.ends_with("/nav-1"))
            && toolbar_rows.iter().any(|u| u.ends_with("/page-a")),
        "the list holds a history row, not only the bookmark",
        &s,
    )?;
    check(
        s["records"]["suggestions"]
            .as_array()
            .is_some_and(|a| a.iter().any(|r| r["bookmarked"] == true))
            && s["records"]["tab_hits"]
                .as_array()
                .is_some_and(|a| a.len() == 1),
        "the bookmark and the open tab are among them",
        &s,
    )?;
    let shot = shot_path(ctx, &run, &format!("address-fill-toolbar-{name}"))?;
    let want = shot.to_string_lossy().to_string();
    run.cmd(json!({"do": "snapshot", "path": want}))?;
    println!("    shot: {}", shot.display());

    // Backspace takes the filled rest away, and it does not come back by itself.
    run.cmd(json!({"do": "press", "key": "backspace"}))?;
    run.wait_for("the filled rest removed", WAIT, |s| {
        field(s).0 == typed && field(s).1 == field(s).2
    })?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        field(&s).0 == typed,
        "the rest did not come back after Backspace",
        &s,
    )?;
    // Typing on fills again.
    type_keys(&mut run, &host[typed.len()..host.len() - 1])?;
    let s = run.wait_for("filled again", WAIT, |s| {
        rest_selected(&field(s), &host, host.len() - 1)
    })?;
    check(
        rows(&s) == toolbar_rows || !rows(&s).is_empty(),
        "the list stays",
        &s,
    )?;
    // Enter takes the filled address.
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the filled address opened", WAIT, |s| {
        s["url"]
            .as_str()
            .is_some_and(|u| u.trim_end_matches('/') == ctx.base)
    })?;
    check(rows(&s).is_empty(), "the list closed", &s)?;

    // The centered bar: the same text gives the same fill and the same rows.
    run.key("ctrl+l")?;
    run.wait_for("the centered bar", WAIT, |s| {
        s["omni"]["state"] == "open" && s["omni"]["focused"] == true
    })?;
    type_in_bar(&mut run, typed)?;
    let s = run.wait_for("the bar filled in", WAIT, |s| {
        rest_selected(&bar_field(s), &host, typed.len()) && rows(s).len() >= 2
    })?;
    check(
        rows(&s) == toolbar_rows && s["records"]["tab_hits"] == tab_hits,
        &format!(
            "the bar's rows {:?} equal the toolbar's {toolbar_rows:?}",
            rows(&s)
        ),
        &s,
    )?;
    let shot = shot_path(ctx, &run, &format!("address-fill-bar-{name}"))?;
    let want = shot.to_string_lossy().to_string();
    run.cmd(json!({"do": "snapshot", "path": want}))?;
    println!("    shot: {}", shot.display());
    run.cmd(json!({"do": "press", "key": "backspace"}))?;
    run.wait_for("the bar's filled rest removed", WAIT, |s| {
        bar_field(s).0 == typed
    })?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        bar_field(&s).0 == typed,
        "the bar's rest did not come back",
        &s,
    )?;
    run.quit()
}
