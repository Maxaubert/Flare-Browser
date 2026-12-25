//! The site card and "Clear browsing data" (docs/site-card.md), against the real engine.
//!
//! - `site-card` (dark) and `site-card-light`: a login cookie, local storage and session storage; a click on the lock
//!   opens the card with their count; Clear asks first; then the server sees no login, the storage is empty, and
//!   another site's cookie is still there.
//! - `site-forget`: the site's visits leave the history, another site's stay, and neither the reload nor what the
//!   page's script does then records any. The tab keeps its Back. The engine's own history goes at the next start.
//! - `clear-data`: Ctrl+Shift+Delete shows the group; Escape ends its question and not the page; cached files alone
//!   keep the login; cookies end it.
//! - `clear-data-asleep`: the same with only the settings tab in front and every web tab asleep.

use std::time::Duration;

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::server::{COOKIE_ECHO, LOGGED_IN, LOGGED_OUT, LOGIN_DONE, PART};
use crate::tabs::{WAIT, check, front_title, open_tab, start_with_settings};
use crate::{Ctx, Run};

const KEEP: &str =
    "localStorage.setItem('fb', 'x'.repeat(5000)); sessionStorage.setItem('fb', '1'); 1";
/// A file of 200 kB in the site's cache storage; `window.fbPut` says when it is there.
const STORE: &str = "caches.open('fb').then(c => c.put('/fb-file', new Response('x'.repeat(200000))))\
    .then(() => { window.fbPut = 1 }); 1";
const KEPT: &str =
    "String(localStorage.getItem('fb') === null) + String(sessionStorage.getItem('fb') === null)";

fn start(ctx: &Ctx, appearance: &str) -> Result<Run, String> {
    start_with_settings(
        ctx,
        "/login",
        LOGIN_DONE,
        json!({"appearance": appearance, "accent": "#f04f4f"}),
    )
}

fn go(run: &mut Run, url: &str, title: &str) -> Result<(), String> {
    let loads = |s: &Value| s["loaded"].as_u64().unwrap_or(0);
    let before = loads(&run.cmd(json!({"do": "noop"}))?);
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for(&format!("{url}: {title}"), WAIT, |s| {
        // Loaded to its end: only then it is a visit, and the page before can have the same title.
        front_title(s, title) && s["url"] == url && loads(s) > before
    })?;
    Ok(())
}

fn items(s: &Value) -> Vec<String> {
    s["perm"]["menu"]["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|i| i.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// A click on the lock (its middle; the field's middle line is 18 px from the window's top), and the counted card.
fn open_card(run: &mut Run) -> Result<Value, String> {
    let s = run.cmd(json!({"do": "noop"}))?;
    let at = |i: usize| s["perm"]["lock"][i].as_f64().unwrap_or(0.0);
    check(at(1) > 0.0, "the lock is a button", &s)?;
    let x = (at(0) + at(1) / 2.0).round() as i64;
    run.cmd(json!({"do": "click-at", "x": x, "y": 18}))?;
    run.wait_for("the counted card", WAIT, |s| {
        items(s)
            .get(2)
            .is_some_and(|t| t.contains("cookie") || t.contains("Cookie"))
    })
}

/// A click on the open card's row with these words (28 px each, 4 px of padding above).
fn pick(run: &mut Run, word: &str) -> Result<(), String> {
    let s = run.wait_for(&format!("the row {word}"), WAIT, |s| {
        items(s).iter().any(|i| i == word)
    })?;
    let row = items(&s).iter().position(|i| i == word).unwrap_or(0) as f64;
    let r = &s["perm"]["menu"]["rect"];
    let x = r[0].as_f64().unwrap_or(0.0) + 100.0;
    let y = r[1].as_f64().unwrap_or(0.0) + 4.0 + 28.0 * row + 14.0;
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    Ok(())
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str, what: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(400));
    let path = shot_path(ctx, run, name)?;
    run.cmd(json!({"do": what, "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

pub fn card(ctx: &Ctx) -> Result<(), String> {
    card_in(ctx, "dark")
}

pub fn card_light(ctx: &Ctx) -> Result<(), String> {
    card_in(ctx, "light")
}

fn card_in(ctx: &Ctx, appearance: &str) -> Result<(), String> {
    let mut run = start(ctx, appearance)?;
    // Another page of the site, behind.
    let page_b = "fb-e2e page b";
    go(&mut run, &format!("{}/page-b", ctx.base), page_b)?;
    open_tab(&mut run, ctx, "/page-b", page_b)?;
    // Two cookies with a partition: the site's own, and one of its frame in another site.
    go(&mut run, &format!("{}/part?set=own", ctx.base), PART)?;
    // Another site with a login of its own.
    go(&mut run, &format!("{}/login", ctx.ad_base), LOGIN_DONE)?;
    let frame = format!(
        "addEventListener('message', () => {{ window.fbFramed = 1 }}); \
         const f = document.createElement('iframe'); f.src = '{}/part?set=framed'; document.body.append(f); 1",
        ctx.base
    );
    run.script(false, &frame)?;
    run.script_until(false, "the frame", "window.fbFramed || 0", WAIT, |v| v == 1)?;
    let who = format!("{}/whoami", ctx.base);
    go(&mut run, &who, LOGGED_IN)?;
    run.script(false, KEEP)?;
    run.script(false, STORE)?;
    run.script_until(false, "the stored file", "window.fbPut || 0", WAIT, |v| {
        v == 1
    })?;
    let s = open_card(&mut run)?;
    check(
        items(&s)[0].starts_with("127.0.0.1:")
            && items(&s)[2].starts_with("3 cookies, ")
            && items(&s)[2].ends_with(" stored"),
        &format!("the card names the site and its cookies ({:?})", items(&s)),
        &s,
    )?;
    println!("    the card: {:?}", items(&s));
    shot(
        ctx,
        &mut run,
        &format!("site-card-{appearance}"),
        "menu-shot",
    )?;
    shot(
        ctx,
        &mut run,
        &format!("site-card-window-{appearance}"),
        "snapshot",
    )?;
    pick(&mut run, "Clear data and reload")?;
    let s = run.wait_for("the question", WAIT, |s| {
        items(s).iter().any(|i| i == "Clear data")
    })?;
    for says in ["Signs you out, reloads 2 tabs", "Cookies of all ports go"] {
        check(items(&s).iter().any(|i| i == says), says, &s)?;
    }
    shot(
        ctx,
        &mut run,
        &format!("site-card-ask-{appearance}"),
        "menu-shot",
    )?;
    check(
        run.script(false, KEPT)?.as_str() == Some("falsefalse"),
        "nothing went before the yes",
        &s,
    )?;
    pick(&mut run, "Clear data")?;
    run.wait_for("signed out, with no card", WAIT, |s| {
        front_title(s, LOGGED_OUT) && items(s).is_empty()
    })?;
    run.script_until(false, "empty storage", KEPT, WAIT, |v| v == "truetrue")?;
    let s = open_card(&mut run)?;
    check(
        items(&s)[2] == "No cookies",
        &format!("nothing left ({:?})", items(&s)),
        &s,
    )?;
    pick(&mut run, "Forget this site")?;
    run.wait_for("the other question", WAIT, |s| {
        items(s).iter().any(|i| i == "Forget")
    })?;
    shot(
        ctx,
        &mut run,
        &format!("site-card-forget-{appearance}"),
        "menu-shot",
    )?;
    pick(&mut run, "Cancel")?;
    run.wait_for("no card", WAIT, |s| items(s).is_empty())?;
    go(&mut run, &format!("{}/whoami", ctx.ad_base), LOGGED_IN)?;
    go(&mut run, &format!("{}/cookie-echo", ctx.base), COOKIE_ECHO)?;
    let got = run.script(false, "document.getElementById('hdr').textContent")?;
    if got != "" {
        return Err(format!("the site still gets {got}"));
    }
    run.quit()
}

fn visited(s: &Value) -> Vec<String> {
    s["records"]["history"]["entries"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| r["url"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

pub fn forget(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "dark")?;
    go(&mut run, &format!("{}/login", ctx.ad_base), LOGIN_DONE)?;
    go(&mut run, &format!("{}/whoami", ctx.base), LOGGED_IN)?;
    let of = |s: &Value, base: &str| visited(s).iter().filter(|u| u.starts_with(base)).count();
    run.key("ctrl+h")?;
    run.wait_for("three visits", WAIT, |s| {
        of(s, &ctx.base) == 2 && of(s, &ctx.ad_base) == 1
    })?;
    run.cmd(json!({"do": "history-close"}))?;
    run.wait_for("the page again", WAIT, |s| front_title(s, LOGGED_IN))?;
    open_card(&mut run)?;
    pick(&mut run, "Forget this site")?;
    pick(&mut run, "Forget")?;
    let s = run.wait_for("signed out", WAIT, |s| {
        front_title(s, LOGGED_OUT) && items(s).is_empty()
    })?;
    check(s["bar"]["can_back"] == true, "the tab keeps its Back", &s)?;
    // The page finds the person signed out and moves on by itself.
    run.script(false, "history.pushState(0, '', '/whoami?signed-out'); 1")?;
    run.wait_for("the page moved on", WAIT, |s| {
        s["url"] == format!("{}/whoami?signed-out", ctx.base)
    })?;
    run.key("ctrl+h")?;
    run.wait_for("only the other site's visit", WAIT, |s| {
        of(s, &ctx.base) == 0 && of(s, &ctx.ad_base) == 1
    })?;
    run.cmd(json!({"do": "history-close"}))?;
    run.wait_for("the page in front", WAIT, |s| front_title(s, LOGGED_OUT))?;
    run.quit()?;
    // The engine's own history: every site is in it, and gone after the next start.
    let left = format!("{}/login", ctx.base);
    let has = |run: &Run| {
        engine_history(run.profile()).map(|f| f.windows(left.len()).any(|w| w == left.as_bytes()))
    };
    if !has(&run)? {
        return Err("the engine's own history has no such page, so this checks nothing".into());
    }
    let owed = |run: &Run| {
        let file = run.profile().join(fb_win::names::SETTINGS_FILE);
        let text = std::fs::read_to_string(file).unwrap_or_default();
        serde_json::from_str::<Value>(&text).unwrap_or_default()["unfinished_clears"].clone()
    };
    if owed(&run)[0]["history"] != true {
        return Err(format!(
            "the next start is not told to clear it ({})",
            owed(&run)
        ));
    }
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    run.wait_for("the page of the run before", WAIT, |s| {
        front_title(s, LOGGED_OUT)
    })?;
    let t0 = std::time::Instant::now();
    while owed(&run) != json!([]) {
        if t0.elapsed() > WAIT {
            return Err(format!(
                "the engine's history was not cleared ({})",
                owed(&run)
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run.quit()?;
    if has(&run)? {
        return Err("the engine's own history still has the site".into());
    }
    Ok(())
}

/// The engine's history file, once the engine let go of it.
fn engine_history(profile: &std::path::Path) -> Result<Vec<u8>, String> {
    let path = profile.join("WebView2/EBWebView/Default/History");
    let t0 = std::time::Instant::now();
    loop {
        match std::fs::read(&path) {
            Ok(b) => return Ok(b),
            Err(e) if t0.elapsed() > WAIT => return Err(format!("{}: {e}", path.display())),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn clear(run: &mut Run, range: usize, picks: [bool; 4]) -> Result<(), String> {
    let s = run.cmd(json!({"do": "noop"}))?;
    for (i, want) in picks.into_iter().enumerate() {
        if s["clear"]["picks"][i] != want {
            run.cmd(json!({"do": "clear", "op": "pick", "index": i}))?;
        }
    }
    run.cmd(json!({"do": "clear", "op": "range", "index": range}))?;
    run.cmd(json!({"do": "clear", "op": "ask"}))?;
    run.wait_for("the question", WAIT, |s| {
        s["clear"]["confirm"] == true && s["clear"]["picks"] == json!(picks)
    })?;
    run.cmd(json!({"do": "clear", "op": "yes"}))?;
    run.wait_for("cleared", WAIT, |s| s["clear"]["note"] == "Cleared.")?;
    Ok(())
}

/// Opens the settings tab, puts the only web tab to sleep, clears, and wakes it.
pub fn clear_asleep(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "light")?;
    let who = format!("{}/whoami", ctx.base);
    go(&mut run, &who, LOGGED_IN)?;
    run.key("ctrl+shift+delete")?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    run.cmd(json!({"do": "menu-pick", "item": 4}))?;
    run.wait_for("no web view at all", WAIT, |s| s["controllers"] == 0)?;
    shot(ctx, &mut run, "clear-data-light", "snapshot")?;
    // The last hour, as the page comes: the cookie is some seconds old.
    clear(&mut run, 0, [false, true, true, false])?;
    let s = run.wait_for("the clear's view gone", WAIT, |s| s["controllers"] == 0)?;
    check(
        s["tabs"].as_array().is_some_and(|t| t.len() == 2),
        "the clear's view was never a tab",
        &s,
    )?;
    run.cmd(json!({"do": "shield-close"}))?;
    // The tab wakes at its page, with no login.
    run.wait_for("signed out", WAIT, |s| front_title(s, LOGGED_OUT))?;
    run.quit()
}

pub fn clear_data(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "dark")?;
    let who = format!("{}/whoami", ctx.base);
    go(&mut run, &who, LOGGED_IN)?;
    run.key("ctrl+shift+delete")?;
    let s = run.wait_for("the group on the page", WAIT, |s| {
        s["internal_page"] == "Shield" && s["clear"]["top"].as_f64().is_some_and(|t| t < 400.0)
    })?;
    check(
        s["clear"]["picks"] == json!([true, false, true, false]) && s["clear"]["range"] == 0,
        &format!("the first picks ({})", s["clear"]),
        &s,
    )?;
    shot(ctx, &mut run, "clear-data", "snapshot")?;
    run.cmd(json!({"do": "clear", "op": "ask"}))?;
    run.wait_for("the question", WAIT, |s| s["clear"]["confirm"] == true)?;
    shot(ctx, &mut run, "clear-data-ask", "snapshot")?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the question gone, the page not", WAIT, |s| {
        s["clear"]["confirm"] == false && s["internal_page"] == "Shield"
    })?;
    clear(&mut run, 3, [false, false, true, false])?;
    run.cmd(json!({"do": "shield-close"}))?;
    run.wait_for("the page", WAIT, |s| front_title(s, LOGGED_IN))?;
    go(&mut run, &format!("{who}?2"), LOGGED_IN)?;
    run.key("ctrl+shift+delete")?;
    clear(&mut run, 3, [true, true, true, true])?;
    run.cmd(json!({"do": "shield-close"}))?;
    go(&mut run, &format!("{who}?3"), LOGGED_OUT)?;
    run.key("ctrl+h")?;
    run.wait_for("only the visit after the clear", WAIT, |s| {
        visited(s) == [format!("{who}?3")]
    })?;
    run.quit()
}
