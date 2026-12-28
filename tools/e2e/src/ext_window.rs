//! `ext-window` (Max's Bitwarden, 2026-12-27: "Unlock account" opened nothing) and `ext-window-woken`. A probe whose
//! worker does what Bitwarden's does (`fixtures/ext-window`):
//! - Its `chrome.windows.create` for its own popup page opens that page over the page in front, with another tab open too.
//! - So does one with a `left` and `top` off the screen, which the engine alone refuses.
//! - Its `chrome.windows.remove` ends it. By itself that call ends the whole engine (`fb-web/src/ext_workers.rs`), so the
//!   page behind must still answer after it, also when the page's own window is the one it names.
//! - A web page's link to that page, clicked, shows nothing: the engine stops the load.
//! - It never goes to a page of the web, and over the link popup it leaves that one open.
//! - `ext-window-woken`: the same with a worker that slept and was started again (about 40 s).
//! - `ext-window-focus`: with real focus, the window has the keys.

use std::ffi::OsString;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ext::{attr_js, fixture};
use crate::ext_install::{install, start};
use crate::{Ctx, Run};

const FILES: &[(&str, &str)] = &[
    (
        "content.js",
        include_str!("../fixtures/ext-window/content.js"),
    ),
    ("sw.js", include_str!("../fixtures/ext-window/sw.js")),
    (
        "popup.html",
        include_str!("../fixtures/ext-window/popup.html"),
    ),
];

const WAIT: Duration = Duration::from_secs(20);

fn shown(s: &Value) -> bool {
    s["extensions"]["popup"]["fit"]["shown"] == true
}

fn closed(s: &Value) -> bool {
    s["extensions"]["popup"].is_null()
}

/// The probe installed, its page in front with another tab beside it; the extension's id.
fn begin(ctx: &Ctx, flags: &[OsString]) -> Result<(tempfile::TempDir, Run, String), String> {
    let ext = fixture()?;
    for (name, text) in FILES {
        std::fs::write(ext.path().join(name), text)
            .map_err(|e| format!("the window probe's {name}: {e}"))?;
    }
    let mut run = start(ctx, flags)?;
    install(&mut run, &ext.path().to_string_lossy())?;
    run.cmd(json!({"do": "new-tab"}))?;
    run.cmd(json!({"do": "pick", "index": 0}))?;
    let page = format!("{}/ext-page", ctx.base);
    run.script(false, &format!("location.href = {page:?}; 'going'"))?;
    let t0 = Instant::now();
    loop {
        // The page may still be on its way.
        if let Ok(Value::String(id)) = run.script(false, &attr_js("data-fb-window")) {
            return Ok((ext, run, id));
        }
        if t0.elapsed() > WAIT {
            return Err("the probe's content script did not run".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Has the worker do `what`; its answer.
fn ask(run: &mut Run, what: &str) -> Result<Value, String> {
    run.script(
        false,
        &format!(
            "document.documentElement.removeAttribute('data-fb-said'); \
             document.dispatchEvent(new CustomEvent('fb-ask', {{detail: {what:?}}})); 'sent'"
        ),
    )?;
    let t0 = Instant::now();
    while t0.elapsed() < WAIT {
        if let Value::String(s) = run.script(false, &attr_js("data-fb-said"))? {
            let v: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
            return match v["error"].as_str() {
                Some(e) => Err(format!("the worker's {what}: {e}")),
                None => Ok(v["ok"].clone()),
            };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("the worker gave no answer to {what}"))
}

/// The worker opens its window and ends it, and the page behind lives.
fn open_and_remove(run: &mut Run) -> Result<(), String> {
    ask(run, "open")?;
    let s = run.wait_for("the extension's window", WAIT, shown)?;
    println!("  the window: {}", s["extensions"]["popup"]["fit"]["rect"]);
    let title = run.script(true, "document.title + ' ' + location.hash")?;
    if title != "fb-window popup #/lock" {
        return Err(format!("the window shows {title}"));
    }
    if ask(run, "remove")? != 1 {
        return Err("the worker did not find its one window".into());
    }
    run.wait_for("the window's end", WAIT, closed)?;
    alive(run)
}

/// The engine is up: the crash came within a second.
fn alive(run: &mut Run) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(1500));
    match run.script(false, "1 + 1")? {
        v if v == 2 => Ok(()),
        v => Err(format!("the page behind does not answer: {v}")),
    }
}

pub fn window(ctx: &Ctx) -> Result<(), String> {
    let (_ext, mut run, id) = begin(ctx, &[])?;
    open_and_remove(&mut run)?;
    open_and_remove(&mut run).map_err(|e| format!("the second time: {e}"))?;
    // With a place, as Bitwarden asks: the engine refuses one that is not on the screen, and says so to nobody.
    let said = ask(&mut run, "open-placed")?;
    println!("  with a place: {said}");
    run.wait_for("the window with a place", WAIT, shown)?;
    ask(&mut run, "remove")?;
    run.wait_for("its end", WAIT, closed)?;
    ask(&mut run, "remove-page")?;
    alive(&mut run).map_err(|e| format!("after the page's own window: {e}"))?;
    // A web page's link to the same page, clicked for real (the DevTools click counts as the person's).
    run.script(
        false,
        &format!(
            "const a = document.createElement('a'); a.href = 'chrome-extension://{id}/popup.html?web'; \
             a.target = '_blank'; a.textContent = 'x'; \
             a.style.cssText = 'position:fixed;left:0;top:0;width:200px;height:200px;z-index:9'; document.body.append(a); 1"
        ),
    )?;
    let log = |s: &Value| s["extensions"]["popup_log"].to_string();
    let was = log(&run.state().ok_or("no state")?);
    for kind in ["mousePressed", "mouseReleased"] {
        run.cdp(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": 50, "y": 50, "button": "left", "clickCount": 1}),
        )?;
    }
    let s = run.wait_for("the web page's request to end", WAIT, |s| {
        closed(s) && log(s) != was
    })?;
    let last = s["extensions"]["popup_log"]
        .as_array()
        .and_then(|l| l.last());
    let last = last.and_then(Value::as_str).unwrap_or_default();
    println!("  a web page's click: {last}");
    if last != "close: its page was not let through" {
        return Err(format!(
            "a web page's click on the extension's page: {last}"
        ));
    }
    open_and_remove(&mut run).map_err(|e| format!("after the web page's click: {e}"))?;
    // Nothing takes the window to the web.
    ask(&mut run, "open")?;
    run.wait_for("the extension's window", WAIT, shown)?;
    run.script(true, &format!("location.href = '{}/page-b'; 1", ctx.base))?;
    std::thread::sleep(Duration::from_millis(800));
    let at = run.script(true, "location.protocol")?;
    if at != "chrome-extension:" {
        return Err(format!("the extension's window went to {at}"));
    }
    ask(&mut run, "remove")?;
    run.wait_for("the window's end", WAIT, closed)?;
    // From a page in the link popup: it opens over that, which stays.
    run.script(
        false,
        &format!("const l = document.querySelector('a[target]'); l.id = 'up'; l.href = '{}/ext-page?up'; 1", ctx.base),
    )?;
    crate::glance::click(&mut run, "up", 1)?;
    run.wait_for("the link popup", WAIT, |s| {
        s["glance"]["view_visible"] == true && s["glance"]["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    std::thread::sleep(Duration::from_millis(500));
    open_and_remove(&mut run).map_err(|e| format!("over the link popup: {e}"))?;
    let s = run.state().ok_or("no state")?;
    if s["glance"]["view_visible"] != true {
        return Err("the link popup went".into());
    }
    run.quit()
}

/// `ext-window-focus` (hidden desktop only): the window takes the keys, for the master password, and stays.
pub fn focus(ctx: &Ctx) -> Result<(), String> {
    let (_ext, mut run, _) = begin(ctx, &["--e2e-focus".into()])?;
    run.script(false, "window.focus(); 1")?;
    ask(&mut run, "open")?;
    run.wait_for("the extension's window", WAIT, shown)?;
    std::thread::sleep(Duration::from_millis(1500));
    if !shown(&run.state().ok_or("no state")?) {
        return Err("the window did not stay".into());
    }
    let at = run.script(
        true,
        "document.hasFocus() + ' ' + document.activeElement.id",
    )?;
    if at != "true password" {
        return Err(format!("the keys are not in the window's field: {at}"));
    }
    run.quit()
}

pub fn woken(ctx: &Ctx) -> Result<(), String> {
    let (_ext, mut run, _) = begin(ctx, &[])?;
    let first = ask(&mut run, "born")?;
    // The engine ends a worker that had nothing to do for 30 s.
    std::thread::sleep(Duration::from_secs(36));
    if ask(&mut run, "born")? == first {
        return Err("the worker did not sleep".into());
    }
    open_and_remove(&mut run)?;
    run.quit()
}
