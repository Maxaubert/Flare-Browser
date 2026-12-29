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
use crate::ext_install::{install, install_any, start};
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
    (
        "popup-size.js",
        include_str!("../fixtures/ext-window/popup-size.js"),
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
            on_screen(&mut run)?;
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
    // Once on GitHub (2026-12-28) the window was gone here: its log says what closed it.
    let title = run
        .script(true, "document.title + ' ' + location.hash")
        .map_err(|e| {
            let s = run.state().unwrap_or_default();
            format!("{e}; the window's log: {}", s["extensions"]["popup_log"])
        })?;
    if title != "fb-window popup #/lock" {
        return Err(format!("the window shows {title}"));
    }
    drawn(run)?;
    keeps_its_size(run)?;
    if ask(run, "remove")? != 1 {
        return Err("the worker did not find its one window".into());
    }
    run.wait_for("the window's end", WAIT, closed)?;
    alive(run)
}

/// The answer to `windows.create` is the window (2026-12-29, Bitwarden's passkeys: with no answer the site heard "failed" at
/// once), and the worker hears of that window's end.
fn says_which(run: &mut Run) -> Result<(), String> {
    for how in ["passkey", "passkey-promise"] {
        let w = ask(run, how)?;
        println!("  the window's number, {how}: {w}");
        if !w["id"].is_i64() || w["id"] != w["its"] || w["tab"] != true {
            return Err(format!("{how}: the answer is not the new window: {w}"));
        }
        run.wait_for("the passkey's window", WAIT, shown)?;
        run.script(true, "setTimeout(() => window.close(), 50); 'closing'")?;
        run.wait_for("the passkey window's end", WAIT, closed)?;
        let t0 = Instant::now();
        loop {
            let gone = ask(run, "gone")?;
            if gone.as_array().is_some_and(|g| g.contains(&w["id"])) {
                break;
            }
            if t0.elapsed() > WAIT {
                return Err(format!("{how}: the worker did not hear of its end: {gone}"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

/// The page and the worker ask the engine for another size, as Bitwarden does (2026-12-28): the engine would give it to its
/// own window only, and the view draws nothing from then on. It does that on a real screen; for a parked window it refuses,
/// and the refusal is what tells here that it was asked.
fn keeps_its_size(run: &mut Run) -> Result<(), String> {
    let t0 = Instant::now();
    let page = loop {
        if let Value::String(said) = run.script(true, &attr_js("data-fb-update"))? {
            break said;
        }
        if t0.elapsed() > WAIT {
            return Err("the window's page got no answer to its new size".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let worker = ask(run, "again")?;
    println!("  a new size, asked by the page: {page}, by the worker: {worker}");
    fits(run)?;
    drawn(run)?;
    if page != "no error" || worker != "no error" {
        return Err(format!(
            "the engine was asked for a new size (the page: {page}, the worker: {worker})"
        ));
    }
    Ok(())
}

/// The page is as wide as its box: the engine did not size it by itself.
fn fits(run: &mut Run) -> Result<(), String> {
    let s = run.state().ok_or("no state")?;
    let want = s["extensions"]["popup"]["fit"]["rect"][2]
        .as_f64()
        .unwrap_or(0.0);
    let v = run.script(true, "[innerWidth, devicePixelRatio]")?;
    let wide = v[0].as_f64().unwrap_or(0.0) * v[1].as_f64().unwrap_or(0.0);
    if want <= 0.0 || (wide - want).abs() > 3.0 {
        return Err(format!(
            "the page is {wide} px wide ({v}) in a box of {want}: the engine sized it by itself"
        ));
    }
    Ok(())
}

/// By hand, on a PC whose screen is free: `FB_E2E_ON_SCREEN=1` puts the parked window on the screen, over the others and
/// without the keys. The engine treats a view out of the window's sight differently there.
fn on_screen(run: &mut Run) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
    };
    if std::env::var_os("FB_E2E_ON_SCREEN").is_none() {
        return Ok(());
    }
    let hwnd = run.hwnd()?;
    // SAFETY: a plain call on the app's own window; nothing is kept.
    let ok = unsafe {
        SetWindowPos(
            hwnd as _,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE,
        )
    };
    println!("  the window is on the screen: {}", ok != 0);
    std::thread::sleep(Duration::from_millis(1500));
    Ok(())
}

/// The window is really drawn (Max, 2026-12-28: a loaded page, and in its box an old picture of another tab): the main
/// window's pixels in its box are the popup page's blue.
fn drawn(run: &mut Run) -> Result<(), String> {
    let sees = run.script(true, "document.visibilityState")?;
    let s = run.state().ok_or("no state")?;
    let b = &s["extensions"]["popup"]["fit"]["rect"];
    let n = |i: usize| i32::try_from(b[i].as_i64().unwrap_or(0)).unwrap_or(0);
    let area = crate::frames::Area {
        x: n(0),
        y: n(1),
        w: n(2),
        h: n(3),
        skip: (0, 0),
    };
    if area.w <= 0 || area.h <= 0 {
        return Err(format!("the window has no box: {b}"));
    }
    let rec = crate::frames::Recorder::start(run.hwnd()?, area, [0x1f, 0x5f, 0xd0]);
    std::thread::sleep(Duration::from_millis(1000));
    let frames = rec.finish()?;
    let last = frames.last().ok_or("no frame of the window was read")?;
    println!(
        "  drawn: {:.0} % its page's blue (mean {:?}), the page is {sees}",
        last.page_share * 100.0,
        last.mean
    );
    if last.page_share < 0.5 {
        return Err(format!(
            "the window is open and its page ({sees}) is not drawn: {:.0} % blue, mean {:?}; child windows, top first: {}",
            last.page_share * 100.0,
            last.mean,
            fb_win::child_order::describe(&fb_win::child_order::children(run.hwnd()?))
        ));
    }
    Ok(())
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
    says_which(&mut run)?;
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
    drawn(&mut run)?;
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

/// By name, by hand: a real password manager's page in the window. `FB_E2E_BW` is a copy of its package with the probe's
/// `content.js` in it and a worker that opens its popup page when asked "open".
pub fn real(ctx: &Ctx) -> Result<(), String> {
    let Some(dir) = std::env::var_os("FB_E2E_BW") else {
        println!("  FB_E2E_BW is not set: nothing to do");
        return Ok(());
    };
    let mut run = start(ctx, &[])?;
    install_any(&mut run, &dir.to_string_lossy())?;
    // Its welcome tab comes first, then the page in the first tab.
    std::thread::sleep(Duration::from_secs(4));
    run.cmd(json!({"do": "pick", "index": 0}))?;
    let page = format!("{}/ext-page", ctx.base);
    run.script(false, &format!("location.href = {page:?}; 'going'"))?;
    std::thread::sleep(Duration::from_secs(2));
    on_screen(&mut run)?;
    println!("  the worker: {}", ask(&mut run, "open")?);
    run.wait_for("the extension's window", WAIT, shown)?;
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(1000));
        let facts = run.script(
            true,
            "JSON.stringify([location.href, document.visibilityState, innerWidth, innerHeight, \
             getComputedStyle(document.documentElement).backgroundColor, getComputedStyle(document.body).backgroundColor, \
             document.body.innerText.slice(0, 200)])",
        )?;
        println!("  the page: {facts}");
        // The share of the probe's blue says nothing here: the frames (`FB_E2E_FRAME_DIR`) are to be looked at.
        let _ = drawn(&mut run);
        fits(&mut run)?;
    }
    // The person clicks "Unlock account" again.
    println!("  the worker, again: {}", ask(&mut run, "open")?);
    std::thread::sleep(Duration::from_millis(1500));
    let _ = drawn(&mut run);
    fits(&mut run)?;
    run.quit()
}
