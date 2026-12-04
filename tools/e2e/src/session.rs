//! The session scenarios (PR 4). A restart is a second run on the first run's profile (`take_profile`, then
//! `Run::start_on`), started with no address so the app opens what its session holds.
//!
//! - `session-restore`: three tabs, one pinned, the sidebar collapsed and the window resized; quit and start.
//!   The same tabs come back in order, with the same tab in front, the sidebar and the window size. Only the
//!   front tab has a view; a click wakes a sleeping one. Ctrl+W then Ctrl+Shift+T brings a tab back.
//! - `session-cookie`: a lasting, HttpOnly login cookie set by the test server survives a restart (the
//!   server sees it come back).
//! - `session-kill`: the app is killed by its PID once its session is on disk; the next start has the tabs.
//! - `session-handoff`: a second launch with an address adds a tab to the first instance and ends with 0.
//! - `session-lazy-20`: a session of 20 tabs restores with one view, not 20.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::server::{LOGGED_IN, LOGIN_DONE};
use crate::tabs::{
    WAIT, active, check, front_title, ids, open_tab, start, tabs, views_follow_front,
};
use crate::{Ctx, Run, check_park};

const START: Duration = Duration::from_secs(45);

/// The tab's address starts with `url`.
fn at(t: &Value, url: &str) -> bool {
    t["url"].as_str().is_some_and(|u| u.starts_with(url))
}

/// A window size `[w, h]` within 2 device pixels of `w` x `h` (the size is saved in logical pixels).
fn near(size: &Value, w: i64, h: i64) -> bool {
    let got = |i: usize| size[i].as_i64().unwrap_or(-100);
    (got(0) - w).abs() <= 2 && (got(1) - h).abs() <= 2
}

/// The tabs with no view yet: each must say it sleeps and have no controller.
fn sleeping(s: &Value) -> usize {
    tabs(s)
        .iter()
        .filter(|t| t["asleep"] == true && t["probe"].is_null())
        .count()
}

/// The session file on disk, parsed (None while it is missing or being replaced).
fn session_on_disk(profile: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(profile.join(fb_win::names::SESSION_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// `session-restore`.
pub fn restore(ctx: &Ctx) -> Result<(), String> {
    let (a, b, c) = (
        format!("{}/page-a", ctx.base),
        format!("{}/page-b", ctx.base),
        format!("{}/page-c", ctx.base),
    );
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    open_tab(&mut run, ctx, "/page-c", "fb-e2e page c")?;
    // Pin page c (the menu's third row): it moves first.
    run.cmd(json!({"do": "menu", "index": 2}))?;
    run.cmd(json!({"do": "menu-pick", "item": 2}))?;
    run.cmd(json!({"do": "pick", "index": 1}))?;
    run.cmd(json!({"do": "sidebar"}))?;
    // 720 x 540 logical pixels (above the 560 x 400 floor at any scale), in device pixels.
    let scale = run
        .state()
        .and_then(|s| s["ui"]["scale"].as_f64())
        .unwrap_or(1.0);
    let (w, h) = (
        (720.0 * scale).round() as i64,
        (540.0 * scale).round() as i64,
    );
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    let s = run.wait_for("page a in front, c pinned, the window resized", WAIT, |s| {
        ids(s) == ["t3", "t1", "t2"]
            && active(s) == "t1"
            && s["sidebar"]["mode"] == "collapsed"
            && near(&s["ui"]["window"], w, h)
            && views_follow_front(s)
    })?;
    check_park(&s)?;
    // The window's size is saved on a short delay; the quit writes it at once (this checks that too).
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the restored session", START, |s| {
        tabs(s).len() == 3 && front_title(s, "fb-e2e page a")
    })?;
    check_park(&s)?;
    let all = tabs(&s);
    check(
        at(&all[0], &c) && at(&all[1], &a) && at(&all[2], &b),
        "the tabs come back in order",
        &s,
    )?;
    check(
        all.iter().map(|t| t["pinned"] == true).collect::<Vec<_>>() == [true, false, false],
        "the pinned tab stays pinned",
        &s,
    )?;
    check(s["active_index"] == 1, "the same tab is in front", &s)?;
    check(
        s["sidebar"]["mode"] == "collapsed",
        "the sidebar stays collapsed",
        &s,
    )?;
    check(
        near(&s["ui"]["window"], w, h),
        &format!("the window size comes back (it is {})", s["ui"]["window"]),
        &s,
    )?;
    check(s["controllers"] == 1, "only the front tab has a view", &s)?;
    check(sleeping(&s) == 2, "the other two tabs sleep", &s)?;
    check(
        all[0]["title"] == "fb-e2e page c" && all[2]["title"] == "fb-e2e page b",
        "a sleeping tab shows its saved title",
        &s,
    )?;
    // A click wakes a sleeping tab.
    run.cmd(json!({"do": "pick", "index": 2}))?;
    let s = run.wait_for("page b woken by a click", WAIT, |s| {
        active(s) == "t3" && front_title(s, "fb-e2e page b") && views_follow_front(s)
    })?;
    check(s["controllers"] == 2, "a click made one more view", &s)?;
    // Ctrl+W, then Ctrl+Shift+T brings it back where it stood.
    run.key("ctrl+w")?;
    run.wait_for("page b closed", WAIT, |s| tabs(s).len() == 2)?;
    run.key("ctrl+shift+t")?;
    let s = run.wait_for("page b reopened", WAIT, |s| {
        tabs(s).len() == 3
            && front_title(s, "fb-e2e page b")
            && s["active_index"] == 2
            && views_follow_front(s)
    })?;
    check(
        s["closed"].as_array().is_some_and(Vec::is_empty),
        "the reopened tab left the closed list",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// The login cookie as the engine of the tab in front holds it (name, lasting or not, expiry), for the log.
fn engine_cookie(run: &mut Run, ctx: &Ctx) -> String {
    match run.cdp("Network.getCookies", &json!({"urls": [ctx.base]})) {
        Ok(v) => {
            let all = v["cookies"].as_array().cloned().unwrap_or_default();
            let mine: Vec<String> = all
                .iter()
                .map(|c| {
                    format!(
                        "{} (session {}, expires {})",
                        c["name"], c["session"], c["expires"]
                    )
                })
                .collect();
            format!("[{}]", mine.join(", "))
        }
        Err(e) => format!("unknown ({e})"),
    }
}

/// What the engine left on disk for the cookie: the cookie database (and whether the login's name is in it:
/// names are stored in plain text, values encrypted) and `Local State` (which holds the key of the values).
fn cookie_files(profile: &Path) -> String {
    let engine = profile.join("WebView2").join("EBWebView");
    let file = |rel: &str| {
        let p = engine.join(rel);
        match std::fs::read(&p) {
            Ok(b) => format!("{rel} {} bytes", b.len()),
            Err(_) => format!("{rel} missing"),
        }
    };
    let db =
        std::fs::read(engine.join("Default").join("Network").join("Cookies")).unwrap_or_default();
    let has_name = db.windows(8).any(|w| w == b"fb_login");
    let state = std::fs::read_to_string(engine.join("Local State")).unwrap_or_default();
    format!(
        "{}, login name in it: {has_name}; {}; {}, its key: {}",
        file("Default/Network/Cookies"),
        file("Default/Network/Cookies-journal"),
        file("Local State"),
        state.contains("encrypted_key")
    )
}

/// The app's own log lines about the quit (how long the engine took to end).
fn quit_lines(profile: &Path) -> String {
    let log =
        std::fs::read_to_string(fb_win::paths::log_dir(profile).join("fb.log")).unwrap_or_default();
    log.lines()
        .filter(|l| l.contains("engine") || l.contains("quit asked") || l.contains(" ended"))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `session-cookie`. It prints what the engine held and wrote, on a pass too, so a CI log shows it.
pub fn cookie(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/login", LOGIN_DONE)?;
    // The cookie works in this run.
    run.cmd(json!({"do": "address", "text": format!("{}/whoami", ctx.base)}))?;
    run.wait_for("logged in before the restart", WAIT, |s| {
        front_title(s, LOGGED_IN)
    })?;
    println!(
        "  first run, the engine holds: {}",
        engine_cookie(&mut run, ctx)
    );
    run.quit()?;
    let profile = run.take_profile()?;
    println!("  after the quit: {}", cookie_files(profile.path()));
    println!("  the first run's quit: {}", quit_lines(profile.path()));
    let mut run = Run::start_on(ctx, &format!("{}/whoami", ctx.base), &[], profile)?;
    let s = run.wait_for("logged in after the restart", START, |s| {
        front_title(s, LOGGED_IN) || front_title(s, crate::server::LOGGED_OUT)
    })?;
    println!(
        "  second run, the engine holds: {}",
        engine_cookie(&mut run, ctx)
    );
    check(
        front_title(&s, LOGGED_IN),
        "the login cookie did not survive the restart",
        &s,
    )?;
    check(
        tabs(&s).len() == 2,
        "the restored tab and the new one are both there",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `session-kill`.
pub fn kill(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    let b = format!("{}/page-b", ctx.base);
    let t0 = std::time::Instant::now();
    loop {
        let saved = session_on_disk(run.profile());
        if let Some(v) = &saved
            && v["tabs"].as_array().is_some_and(|t| t.len() == 2)
            && at(&v["tabs"][1], &b)
            && v["active"] == 1
        {
            break;
        }
        if t0.elapsed() > WAIT {
            return Err(format!("the session never reached the disk: {saved:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run.kill()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the tabs after the kill", START, |s| {
        tabs(s).len() == 2 && front_title(s, "fb-e2e page b")
    })?;
    check(s["active_index"] == 1, "the same tab is in front", &s)?;
    check(
        at(&tabs(&s)[0], &format!("{}/page-a", ctx.base)),
        "the first tab is page a",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `session-handoff`.
pub fn handoff(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let code = run.second_launch(ctx, &format!("{}/page-b", ctx.base))?;
    if code != Some(0) {
        return Err(format!("the second launch ended with {code:?}, not 0"));
    }
    let s = run.wait_for("the handed address in a new tab", WAIT, |s| {
        ids(s) == ["t1", "t2"] && active(s) == "t2" && front_title(s, "fb-e2e page b")
    })?;
    check(
        at(&tabs(&s)[0], &format!("{}/page-a", ctx.base)),
        "the first tab stays where it was",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `session-lazy-20`.
pub fn lazy_twenty(ctx: &Ctx) -> Result<(), String> {
    let saved: Vec<Value> = (0..20)
        .map(
            |i| json!({"url": format!("{}/page-a?n={i}", ctx.base), "title": format!("Saved {i}")}),
        )
        .collect();
    let session = json!({"version": 1, "tabs": saved, "active": 4}).to_string();
    let mut run = Run::start_in(ctx, "", |p| {
        std::fs::write(p.join(fb_win::names::SESSION_FILE), session)
    })?;
    let s = run.wait_for("20 restored tabs", START, |s| {
        tabs(s).len() == 20 && front_title(s, "fb-e2e page a")
    })?;
    check(s["active_index"] == 4, "the saved tab is in front", &s)?;
    check(
        s["controllers"] == 1,
        &format!("one view, not {}", s["controllers"]),
        &s,
    )?;
    check(sleeping(&s) == 19, "19 tabs sleep", &s)?;
    check(
        tabs(&s)[10]["title"] == "Saved 10",
        "a sleeping tab shows its saved title",
        &s,
    )?;
    check_park(&s)?;
    run.cmd(json!({"do": "pick", "index": 10}))?;
    let s = run.wait_for("the eleventh tab woken", WAIT, |s| {
        active(s) == "t11"
            && front_title(s, "fb-e2e page a")
            && s["url"].as_str().is_some_and(|u| u.ends_with("n=10"))
            && views_follow_front(s)
    })?;
    check(s["controllers"] == 2, "one view more after the click", &s)?;
    check(sleeping(&s) == 18, "18 tabs still sleep", &s)?;
    run.quit()
}
