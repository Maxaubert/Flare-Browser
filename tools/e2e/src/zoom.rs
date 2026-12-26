//! `zoom-site`: a site's zoom is on from its page's first script, is kept over a restart and is nobody else's.
//! `full-browser`: F11 gives the page the whole window and gives it back; the mouse can leave it, and what the hidden bars
//! would have shown is said over the page. `full-new-tab`: F11 on a fresh new tab gives its page the keys.

use serde_json::{Value, json};
use std::time::Duration;

use crate::glance::click;
use crate::omni::shot_path;
use crate::tabs::{WAIT, check, front_title, open_tab, start_with_settings, tabs};
use crate::{Ctx, Run, shots};

const TITLE: &str = "fb-e2e zoom";
const START: Duration = Duration::from_secs(45);

/// Goes to `base` + `/zoom?<n>` and waits for that very page.
fn go(run: &mut Run, base: &str, n: u32) -> Result<Value, String> {
    run.cmd(json!({"do": "address", "text": format!("{}/zoom?{n}", base)}))?;
    run.wait_for(&format!("the page {n}"), WAIT, |s| {
        front_title(s, TITLE)
            && s["probe"]["url"]
                .as_str()
                .is_some_and(|u| u.starts_with(base) && u.ends_with(&format!("?{n}")))
    })
}

/// The page in front is at `percent`. The answer: its first script saw another zoom, and its first frame was drawn at another.
/// (The engine puts the zoom on by itself after it is told: the page's first script may be before it.)
fn at(run: &mut Run, percent: u32, what: &str) -> Result<(bool, bool), String> {
    let s = run.wait_for(&format!("{what}: {percent} %"), WAIT, |s| {
        s["probe"]["zoom"] == percent * 10
    })?;
    let scale = s["ui"]["scale"].as_f64().unwrap_or(1.0);
    let want = f64::from(percent) / 100.0 * scale;
    let near = |v: &Value| v.as_f64().is_some_and(|d| (d - want).abs() < 0.02 * scale);
    let v = run.script_until(
        false,
        &format!("{what}: the page's own ratio {want}"),
        "[window.fbFirst, window.fbFrame, devicePixelRatio]",
        WAIT,
        |v| near(&v[2]) && !v[1].is_null(),
    )?;
    println!("    {what}: first script, first frame, now: {v}");
    Ok((!near(&v[0]), !near(&v[1])))
}

/// An AI click's own sources: the box DevTools gives for the button and the viewport it is checked against are in the
/// page's own pixels, as the click is, and a click in that box's middle lands.
fn ai_points(run: &mut Run) -> Result<(), String> {
    let doc = run.cdp("DOM.getDocument", &json!({}))?;
    let node = run.cdp(
        "DOM.querySelector",
        &json!({"nodeId": doc["root"]["nodeId"], "selector": "#go"}),
    )?;
    let quads = run.cdp("DOM.getContentQuads", &json!({"nodeId": node["nodeId"]}))?;
    let metrics = run.cdp("Page.getLayoutMetrics", &json!({}))?;
    let page = run.script(
        false,
        "[document.getElementById('go').getBoundingClientRect().x, innerWidth, devicePixelRatio]",
    )?;
    let view = &metrics["cssVisualViewport"]["clientWidth"];
    let q = &quads["quads"][0];
    println!("    the button's box {q}, the viewport {view}; the page says {page}");
    let near = |a: &Value, b: &Value, by: f64| {
        a.as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= by)
    };
    // The viewport leaves out the scroll bar.
    if !near(&q[0], &page[0], 1.0) || !near(view, &page[1], 20.0) {
        return Err("DevTools and the page count in other pixels".into());
    }
    let mid =
        |a: usize, b: usize| (q[a].as_f64().unwrap_or(0.0) + q[b].as_f64().unwrap_or(0.0)) / 2.0;
    for kind in ["mousePressed", "mouseReleased"] {
        run.cdp(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": mid(0, 4), "y": mid(1, 5), "button": "left", "clickCount": 1}),
        )?;
    }
    run.script_until(false, "the AI's click", "window.fbHit", WAIT, |v| *v == 2)
        .map(drop)
}

fn saved(run: &Run) -> Value {
    std::fs::read_to_string(run.profile().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map_or(Value::Null, |v| v["page_zoom"].clone())
}

fn shoot(ctx: &Ctx, run: &mut Run, name: &str) -> Result<(), String> {
    let path = shot_path(ctx, run, name)?;
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

fn site(ctx: &Ctx, appearance: &str) -> Result<(), String> {
    let mut run = start_with_settings(
        ctx,
        "/zoom?0",
        TITLE,
        json!({"appearance": appearance, "page_zoom": {"default": 100, "sites": {&ctx.base: 150}}}),
    )?;
    at(&mut run, 150, "a saved site at the start")?;
    // A click by the DevTools Protocol lands where the page says the element is.
    click(&mut run, "go", 0)?;
    run.script_until(false, "the click", "window.fbHit", WAIT, |v| *v == 1)?;
    ai_points(&mut run)?;
    run.key("ctrl+plus")?;
    at(&mut run, 175, "Ctrl and plus")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(s["zoom"]["chip"] == "175%", "the chip says 175%", &s)?;
    let file = saved(&run);
    check(
        file["sites"][&ctx.base] == 175,
        &format!("the file says 175 ({file})"),
        &s,
    )?;
    shoot(ctx, &mut run, &format!("zoom-chip-{appearance}"))?;

    let s = go(&mut run, &ctx.ad_base, 1)?;
    at(&mut run, 100, "another site")?;
    check(s["zoom"]["chip"] == "", "a chip on a site not zoomed", &s)?;
    go(&mut run, &ctx.base, 2)?;
    at(&mut run, 175, "the first site again")?;
    run.script(false, "window.fbHit = 7")?;
    run.key("ctrl+r")?;
    run.script_until(false, "the page loaded again", "window.fbHit", WAIT, |v| {
        *v == 0
    })?;
    at(&mut run, 175, "after a reload")?;
    go(&mut run, &ctx.base, 6)?;
    at(&mut run, 175, "another page of the site")?;

    // A second tab of the site, and a change that reaches the first one.
    open_tab(&mut run, ctx, "/zoom?3", TITLE)?;
    at(&mut run, 175, "a second tab of the site")?;
    run.key("ctrl+minus")?;
    at(&mut run, 150, "Ctrl and minus")?;
    run.key("ctrl+1")?;
    at(&mut run, 150, "the tab behind")?;

    run.cmd(json!({"do": "zoom-chip"}))?;
    at(&mut run, 100, "a click on the chip")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(s["zoom"]["chip"] == "", "the chip stays", &s)?;

    // The default zoom of Settings, and the site zoomed by hand keeps its own.
    run.key("ctrl+minus")?;
    run.cmd(json!({"do": "zoom-default", "index": 7}))?;
    at(&mut run, 90, "a zoomed site under a new default")?;
    go(&mut run, &ctx.ad_base, 4)?;
    at(&mut run, 125, "a site with the default zoom")?;
    run.key("ctrl+t")?;
    let s = run.wait_for("the new tab", WAIT, |s| tabs(s).len() == 3)?;
    check(s["zoom"]["chip"] == "", "a chip on the new tab page", &s)?;

    // Back and forth between two sites.
    let (mut late, mut drawn) = (0, 0);
    for n in 10..22 {
        let (base, percent) = if n % 2 == 0 {
            (&ctx.base, 90)
        } else {
            (&ctx.ad_base, 125)
        };
        go(&mut run, base, n)?;
        let (l, d) = at(&mut run, percent, "back and forth")?;
        late += u32::from(l);
        drawn += u32::from(d);
    }
    println!("    of 12 pages {late} began at the old zoom, {drawn} had drawn at it");

    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, &format!("{}/zoom?5", ctx.base), &[], profile)?;
    run.wait_for("the page after a restart", START, |s| front_title(s, TITLE))?;
    at(&mut run, 90, "after a restart")?;
    run.quit()
}

/// `zoom-keys` (hidden desktop only): the keys and the wheel as Windows delivers them, into the engine's own window. The
/// engine has zoom keys of its own: one press is one step. The wheel is the engine's, and is kept for the site.
pub fn keys(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/zoom?0", ctx.base);
    let mut run = Run::start_with(
        ctx,
        &url,
        &["--e2e-focus".into(), "--e2e-web-ntp".into()],
        |_| Ok(()),
    )?;
    run.wait_for("the page with the keys", WAIT, |s| {
        front_title(s, TITLE) && s["loading"] != true && s["keys_class"] != "Window Class"
    })?;
    std::thread::sleep(Duration::from_millis(500));
    let steady = |run: &mut Run, percent: u32, what: &str| {
        at(run, percent, what)?;
        std::thread::sleep(Duration::from_millis(500));
        run.cmd(json!({"do": "noop"}))?;
        at(run, percent, what)
    };
    run.cmd(json!({"do": "os-key", "key": "ctrl+plus"}))?;
    steady(&mut run, 110, "one real press")?;
    run.cmd(json!({"do": "os-wheel", "up": true}))?;
    let s = run.wait_for("the wheel's zoom kept", WAIT, |s| {
        s["probe"]["zoom"].as_u64().is_some_and(|z| z > 1100)
            && s["zoom"]["chip"].as_str().is_some_and(|c| c != "110%")
    })?;
    let chip = s["zoom"]["chip"].as_str().unwrap_or_default().to_string();
    let percent: u32 = chip.trim_end_matches('%').parse().unwrap_or(0);
    println!("    one notch of the wheel: {chip}");
    check(
        saved(&run)["sites"][&ctx.base] == percent,
        &format!("the file says {percent} ({})", saved(&run)),
        &s,
    )?;
    go(&mut run, &ctx.ad_base, 1)?;
    steady(&mut run, 100, "another site after the wheel")?;
    go(&mut run, &ctx.base, 2)?;
    steady(&mut run, percent, "the wheeled site again")?;
    run.cmd(json!({"do": "os-key", "key": "ctrl+0"}))?;
    steady(&mut run, 100, "a real Ctrl and 0")?;

    // A page that uses the keys itself gets them, and is not zoomed.
    let own = |s: &Value| front_title(s, "fb-e2e zoom own") && s["loading"] != true;
    run.cmd(json!({"do": "address", "text": format!("{}/zoom-own", ctx.base)}))?;
    run.wait_for("the page with zoom keys of its own", WAIT, own)?;
    std::thread::sleep(Duration::from_millis(500));
    for (n, key) in [(1, "ctrl+plus"), (2, "ctrl+minus"), (3, "ctrl+0")] {
        run.cmd(json!({"do": "os-key", "key": key}))?;
        run.script_until(false, key, "window.fbKeys", WAIT, |v| *v == n)?;
        std::thread::sleep(Duration::from_millis(400));
    }
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["probe"]["zoom"] == 1000 && s["zoom"]["chip"] == "",
        "the page was not zoomed",
        &s,
    )?;

    // Ctrl and 0 goes to the default zoom, not to the engine's own 100 %.
    run.cmd(json!({"do": "zoom-default", "index": 7}))?;
    go(&mut run, &ctx.base, 3)?;
    steady(&mut run, 125, "the default zoom")?;
    run.cmd(json!({"do": "os-key", "key": "ctrl+plus"}))?;
    steady(&mut run, 150, "a real press over the default")?;
    run.cmd(json!({"do": "os-key", "key": "ctrl+0"}))?;
    steady(&mut run, 125, "a real Ctrl and 0 to the default")?;

    // The new tab page: the wheel zooms it, the keys too, and Ctrl and 0 puts it back.
    run.key("ctrl+t")?;
    run.wait_for("the new tab page", WAIT, |s| {
        tabs(s).len() == 2 && s["loading"] != true && s["probe"]["zoom"] == 1000
    })?;
    std::thread::sleep(Duration::from_millis(1000));
    // F11 gives its page the keys.
    run.key("f11")?;
    run.wait_for("its page with the keys", WAIT, |s| {
        s["keys_class"] != "Window Class"
    })?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(json!({"do": "os-wheel", "up": true}))?;
    run.wait_for("the new tab page zoomed", WAIT, |s| {
        s["probe"]["zoom"].as_u64().is_some_and(|z| z > 1000) && s["zoom"]["chip"] != ""
    })?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(json!({"do": "os-key", "key": "ctrl+0"}))?;
    run.wait_for("the new tab page back", WAIT, |s| {
        s["probe"]["zoom"] == 1000 && s["zoom"]["chip"] == ""
    })?;
    run.quit()
}

/// `full-new-tab` (hidden desktop only): a fresh tab at the person's own new tab address, where the address field has the keys, and F11 hides it: they go to the page and stay.
pub fn new_tab(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/zoom?0", ctx.base);
    let home =
        json!({"new_tab_address": {"custom": true, "address": format!("{}/page-a", ctx.base)}});
    let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |p| {
        std::fs::write(p.join("settings.json"), home.to_string())
    })?;
    run.wait_for("the page", WAIT, |s| {
        front_title(s, TITLE) && s["loading"] != true
    })?;
    run.key("ctrl+t")?;
    run.wait_for("the address field with the keys", WAIT, |s| {
        tabs(s).len() == 2 && s["keys_class"] == "Window Class" && s["loading"] != true
    })?;
    std::thread::sleep(Duration::from_millis(500));
    run.key("f11")?;
    run.wait_for("the page with the keys", WAIT, |s| {
        full(s) && s["keys_class"] != "Window Class" && s["keys_class"] != ""
    })?;
    std::thread::sleep(Duration::from_millis(1000));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["keys_class"] != "Window Class" && s["keys_class"] != "",
        &format!("the page keeps the keys ({})", s["keys_class"]),
        &s,
    )?;
    run.quit()
}

pub fn dark(ctx: &Ctx) -> Result<(), String> {
    site(ctx, "dark")
}

pub fn light(ctx: &Ctx) -> Result<(), String> {
    site(ctx, "light")
}

fn full(s: &Value) -> bool {
    let (win, page) = (&s["ui"]["window"], &s["ui"]["page_rect"]);
    s["full"]["bars_hidden"] == true
        && page[0] == 0
        && page[1] == 0
        && page[2] == win[0]
        && page[3] == win[1]
        && s["probe"]["bounds"] == *page
}

/// `full-browser`.
pub fn browser(ctx: &Ctx) -> Result<(), String> {
    let mut run = start_with_settings(ctx, "/zoom?0", TITLE, json!({"appearance": "dark"}))?;
    let before = run.cmd(json!({"do": "noop"}))?;
    run.key("f11")?;
    let s = run.wait_for("the page over the whole window", WAIT, full)?;
    let banner = &s["full"]["banner"];
    check(
        banner["key"] == "F11" && s["full"]["f11"] == true && s["full"]["on"] == false,
        &format!("the banner names F11 ({banner})"),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(json!({"do": "noop"}))?;
    let path = shot_path(ctx, &run, "full-browser")?;
    shots::save(run.hwnd()?, None, &path)?;
    println!("    shot: {}", path.display());

    // What the hidden bars would have shown.
    let words = |text: &'static str| {
        move |s: &Value| s["full"]["banner"]["text"] == text && s["full"]["banner"]["key"] == ""
    };
    run.key("ctrl+plus")?;
    run.key("ctrl+plus")?;
    run.wait_for("the zoom said", WAIT, words("Zoom 125%"))?;
    std::thread::sleep(Duration::from_millis(100));
    let path = shot_path(ctx, &run, "full-browser-zoom")?;
    shots::save(run.hwnd()?, None, &path)?;
    println!("    shot: {}", path.display());
    run.key("ctrl+0")?;
    run.wait_for("the reset said", WAIT, words("Zoom 100%"))?;
    run.key("ctrl+d")?;
    run.wait_for("the bookmark said", WAIT, words("Bookmark added"))?;
    run.key("ctrl+d")?;
    run.wait_for("its removal said", WAIT, words("Bookmark removed"))?;
    run.script(false, "location.href = '/file.bin'")?;
    let s = run.wait_for("a download's card", WAIT, |s| {
        s["dl_popup"]["mode"] == "toast"
            && s["dl_popup"]["shown"] == true
            && s["dl_popup"]["t"].as_f64().unwrap_or(0.0) >= 0.999
    })?;
    let (win, scale) = (&s["ui"]["window"], s["ui"]["scale"].as_f64().unwrap_or(1.0));
    println!("    the card at {}, the window {win}", s["dl_popup"]["at"]);
    let from_right = s["dl_popup"]["size"][0].as_f64().unwrap_or(0.0) + 8.0;
    let left = s["dl_popup"]["at"][0].as_f64().unwrap_or(0.0)
        - fb_win::window_park::parked_origin().0 as f64;
    check(
        (left - (win[0].as_f64().unwrap_or(0.0) - from_right * scale)).abs() <= 2.0,
        "the card is at the top right",
        &s,
    )?;

    // The mouse's way out: the top edge brings the banner, it stays while the pointer is there, and a click leaves.
    let clicks = |s: &Value| s["full"]["banner"]["clicks"] == true;
    run.cmd(json!({"do": "full-edge", "on": true}))?;
    std::thread::sleep(Duration::from_millis(2500));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(clicks(&s), "the banner stays under the pointer", &s)?;
    run.cmd(json!({"do": "full-edge", "on": false}))?;
    run.wait_for("the banner gone", WAIT, |s| s["full"]["banner"].is_null())?;
    run.cmd(json!({"do": "full-edge", "on": true}))?;
    run.cmd(json!({"do": "full-banner-click"}))?;
    run.wait_for("the window as it was, by the mouse", WAIT, |s| {
        s["full"]["bars_hidden"] == false && s["full"]["banner"].is_null()
    })?;
    run.key("f11")?;
    run.wait_for("full screen again", WAIT, full)?;

    // Escape is the page's. The find bar opens over the page and full screen stays.
    run.key("esc")?;
    run.key("ctrl+f")?;
    run.wait_for("the find bar in full screen", WAIT, |s| {
        s["full"]["bars_hidden"] == true && s["ui"]["page_rect"][1] != 0
    })?;
    run.cmd(json!({"do": "find-close"}))?;
    run.wait_for("the page whole again", WAIT, full)?;
    // The address is typed in the centered bar: the field is hidden.
    run.key("ctrl+t")?;
    run.wait_for("a new tab and the centered bar", WAIT, |s| {
        tabs(s).len() == 2 && s["omni"]["state"] == "open" && s["full"]["bars_hidden"] == true
    })?;
    // F11 typed in the bar's own window leaves.
    run.cmd(json!({"do": "press", "key": "f11"}))?;
    run.wait_for("out of full screen from the bar", WAIT, |s| {
        s["full"]["f11"] == false && s["full"]["bars_hidden"] == false
    })?;
    run.key("f11")?;
    run.key("ctrl+l")?;
    // A zoom key in it changes the page and leaves the bar.
    run.wait_for("the bar in full screen", WAIT, |s| {
        s["omni"]["state"] == "open" && s["full"]["bars_hidden"] == true
    })?;
    let s = run.key("ctrl+plus")?;
    check(s["omni"]["state"] == "open", "the bar stays", &s)?;
    run.key("ctrl+0")?;
    run.key("esc")?;
    run.key("ctrl+w")?;
    run.wait_for("the first page, whole", WAIT, |s| {
        tabs(s).len() == 1 && full(s)
    })?;
    run.key("f11")?;
    let rect = before["ui"]["page_rect"].clone();
    run.wait_for("the window as it was", WAIT, |s| {
        s["full"]["bars_hidden"] == false
            && s["full"]["banner"].is_null()
            && s["ui"]["page_rect"] == rect
    })?;
    run.quit()
}
