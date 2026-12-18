//! The tooltips and the late still (PR 23). Max on 2026-12-07: hovering a toolbar icon (the ad blocking shield) turned
//! the whole page area flat grey while its tooltip showed. A tooltip counted as an overlay, so the page hid behind a
//! still, and on his 4K screen the still came after its 250 ms time-out: the page hid without one.
//!
//! - `tip-no-grey`: the pointer rests on every icon of the top row (the buttons left of the address field and the
//!   tools at the row's right end). Each tooltip shows in its own window (owned, layered, click-through, never
//!   activated), and the page's view never leaves its live phase: no still is asked for, no hide, no show. The
//!   shield's tooltip reaches over the page area (Max's case) and the page stays live under it. Then the other ways
//!   a tooltip ends: a resize, a press on its icon, a new tab in front.
//! - `still-late`: each still is held back 700 ms (as on a slow screen) and the address suggestions open (the menus
//!   cover nothing since 2026-12-18). While the still is
//!   late the page stays shown (never the bare page area) under the click guard, then it hides behind the still,
//!   covered.
//! - `still-big`: the window at 3840 x 2160 device pixels (Max's page area is 3732 x 1971); the list opens three
//!   times on a plain page and three on noise. Each still is taken and the page never hides without one; the times
//!   are printed. A noise still past the app's time-out (a slow runner) is reported, not failed.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, start};
use crate::{Ctx, Run};

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(-1.0)
}

fn count(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

/// Where the page's view was before the tooltips: its hides, its shows and the last still asked for.
struct Before {
    hides: usize,
    shown: usize,
    ask: Value,
}

impl Before {
    fn of(s: &Value) -> Before {
        Before {
            hides: count(&s["overlay"]["hides"]),
            shown: count(&s["shown_log"]),
            ask: s["overlay"]["still_ask"].clone(),
        }
    }
}

/// The page's view as a tooltip must leave it: live, shown, no hide or show since `b`, and no still asked for.
fn page_untouched(s: &Value, b: &Before) -> bool {
    s["overlay"]["phase"] == "live"
        && s["probe"]["visible"] == true
        && count(&s["overlay"]["hides"]) == b.hides
        && count(&s["shown_log"]) == b.shown
        && s["overlay"]["still_ask"] == b.ask
}

/// The pointer onto the page, then onto the icon at (x, y) until its tooltip `text` shows in its own window.
fn tip_up(run: &mut Run, page: (f64, f64), (x, y): (f64, f64), text: &str) -> Result<(), String> {
    run.cmd(json!({"do": "hover-at", "x": page.0.round() as i64, "y": page.1.round() as i64}))?;
    run.wait_for("no tooltip with the pointer on the page", WAIT, |s| {
        s["extensions"]["tip"]["window"].is_null()
    })?;
    run.cmd(json!({"do": "hover-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    run.wait_for(&format!("\"{text}\"'s tooltip up"), WAIT, |s| {
        let w = &s["extensions"]["tip"]["window"];
        w["visible"] == true && w["text"] == text
    })?;
    Ok(())
}

/// The tooltip's window is gone after `what`.
fn tip_gone(run: &mut Run, what: &str) -> Result<(), String> {
    run.wait_for(&format!("the tooltip gone after {what}"), WAIT, |s| {
        s["extensions"]["tip"]["window"].is_null() && s["extensions"]["tip"]["shown"] == false
    })?;
    println!("  {what}: the tooltip's window went");
    Ok(())
}

/// `tip-no-grey`.
pub fn no_grey(ctx: &Ctx) -> Result<(), String> {
    let mut run = crate::tabs::start_with_toolbar_tools(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.wait_for("the page shown and live", WAIT, |s| {
        s["probe"]["visible"] == true && s["overlay"]["phase"] == "live"
    })?;
    let before = Before::of(&s);
    let t = &s["toolbar"];
    let (row_x, row_y, field_x, right) = (
        num(&t["row_x"]),
        num(&t["row_y"]),
        num(&t["field_x"]),
        num(&t["right"]),
    );
    check(
        row_x > 0.0 && row_y >= 0.0 && field_x > 0.0 && right > row_x,
        "the top row is laid out",
        &s,
    )?;
    let y = row_y + 13.0;
    // Everything left of the field (back, forward, reload at the window's far left, look pick 17E, and the sidebar's
    // button beside them) and the tools at the row's right end.
    let regions = [(2.0, field_x - 2.0), (row_x + 1.0, right - 1.0)];
    let mut seen: Vec<String> = Vec::new();
    let mut over_page: Vec<String> = Vec::new();
    // The reload button, for the other ways a tooltip ends: left of the field, it keeps its place when the window's
    // height changes, and a press on it changes no layout (the sidebar's button beside it would fold the sidebar).
    let mut spot: Option<(String, f64)> = None;
    for (from, to) in regions {
        let mut x = from;
        while x < to {
            run.cmd(json!({"do": "hover-at", "x": x.round() as i64, "y": y.round() as i64}))?;
            // The pointer lands 150 ms after the command; the rest is asked for at once.
            std::thread::sleep(Duration::from_millis(260));
            let s = run.state().ok_or("no state")?;
            check(
                page_untouched(&s, &before),
                &format!("at x {x:.0}: the page stays live"),
                &s,
            )?;
            let tip = &s["extensions"]["tip"];
            let Some(text) = tip["want"].as_str().map(str::to_string) else {
                x += 8.0;
                continue;
            };
            let b = &tip["box"];
            let next = num(&b[0]) + num(&b[2]) + 3.0;
            // Through the rest and the tooltip's showing, the page never leaves its live phase.
            let t0 = Instant::now();
            let s = loop {
                let s = run.state().ok_or("no state")?;
                check(
                    page_untouched(&s, &before),
                    &format!("\"{text}\": the page stays live while its tooltip comes"),
                    &s,
                )?;
                let w = &s["extensions"]["tip"]["window"];
                if w["visible"] == true && w["text"] == text.as_str() {
                    break s;
                }
                if t0.elapsed() > Duration::from_secs(5) {
                    return Err(format!(
                        "\"{text}\": its tooltip's window did not show: {}",
                        s["extensions"]["tip"]
                    ));
                }
                std::thread::sleep(Duration::from_millis(30));
            };
            let w = &s["extensions"]["tip"]["window"];
            check(
                w["owned"] == true
                    && w["layered"] == true
                    && w["click_through"] == true
                    && w["no_activate"] == true
                    && w["tool"] == true,
                &format!(
                    "\"{text}\": the tooltip's window is owned, layered, click-through, never activated"
                ),
                &s,
            )?;
            // It stays a moment: the page stays live under it.
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(50));
                let s = run.state().ok_or("no state")?;
                check(
                    page_untouched(&s, &before),
                    &format!("\"{text}\": the page stays live under its tooltip"),
                    &s,
                )?;
            }
            if s["extensions"]["tip_over_page"] == true {
                over_page.push(text.clone());
            }
            println!(
                "  \"{text}\": its own window at {} (bubble {}), over the page: {}",
                w["screen_box"], w["box"], s["extensions"]["tip_over_page"]
            );
            if spot.is_none() && text == "Reload (Ctrl+R)" {
                spot = Some((text.clone(), x));
            }
            if !seen.contains(&text) {
                seen.push(text);
            }
            x = next.max(x + 8.0);
        }
    }
    for want in ["Reload (Ctrl+R)", "Downloads", "Terminal (Ctrl+`)"] {
        check(
            seen.iter().any(|t| t == want),
            &format!("the \"{want}\" icon's tooltip showed ({seen:?})"),
            &Value::Null,
        )?;
    }
    check(
        over_page.iter().any(|t| t == "Downloads"),
        &format!("a tool's tooltip reaches over the page area, as on Max's screen ({over_page:?})"),
        &Value::Null,
    )?;
    // The pointer onto the page: the tooltip's window goes.
    let s = run.state().ok_or("no state")?;
    let (scale, p) = (num(&s["ui"]["scale"]).max(1.0), &s["ui"]["page_rect"]);
    let (px, py) = (
        (num(&p[0]) + num(&p[2]) / 2.0) / scale,
        (num(&p[1]) + num(&p[3]) / 2.0) / scale,
    );
    run.cmd(json!({"do": "hover-at", "x": px.round() as i64, "y": py.round() as i64}))?;
    let s = run.wait_for("the tooltip gone with the pointer", WAIT, |s| {
        s["extensions"]["tip"]["window"].is_null() && s["extensions"]["tip"]["shown"] == false
    })?;
    check(
        page_untouched(&s, &before),
        "the page stayed live through every tooltip",
        &s,
    )?;
    println!("  {} tooltips, none hid the page", seen.len());
    // The other ways a tooltip ends (each with a fresh one up): the window resized, a press on its icon, a new tab
    // in front. These may change the page, so they come after the checks above.
    let (text, x) = spot.ok_or("the reload button had no tooltip")?;
    let page = (px, py);
    tip_up(&mut run, page, (x, y), &text)?;
    let win = &s["ui"]["window"];
    let (w, h) = (win[0].as_i64().unwrap_or(0), win[1].as_i64().unwrap_or(0));
    run.cmd(json!({"do": "resize", "w": w, "h": h + 40}))?;
    tip_gone(&mut run, "a resize")?;
    tip_up(&mut run, page, (x, y), &text)?;
    run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
    tip_gone(&mut run, &format!("a press on \"{text}\""))?;
    tip_up(&mut run, page, (x, y), &text)?;
    run.key("ctrl+t")?;
    tip_gone(&mut run, "a new tab in front")?;
    run.quit()
}

/// The app's own give-up on a still (`CAPTURE_TIMEOUT_MS`, 1500 ms), less a margin: a bare page area seen after this
/// long can be the give-up, not a bug.
const GIVE_UP: Duration = Duration::from_millis(1400);

/// How an overlay's open went: the state with the still drawn (None: the still passed the app's time-out and the open
/// was only reported), and whether the click guard was seen over the shown view while it waited.
struct Open {
    s: Option<Value>,
    guarded: bool,
}

/// Opens the address suggestions and follows the page's view until it hid behind its still, checking at each look that the
/// page area is never bare: while no still is drawn, the view shows. `report_only`: a still that passes the app's
/// time-out (a slow machine) is reported, not failed. Each failure prints the stills' times.
fn list_never_bare(
    run: &mut Run,
    what: &str,
    within: Duration,
    report_only: bool,
) -> Result<Open, String> {
    let hides0 = count(&run.state().ok_or("no state")?["overlay"]["hides"]);
    run.cmd(json!({"do": "keys", "text": "page"}))?;
    let t0 = Instant::now();
    let mut phases: Vec<String> = Vec::new();
    let mut guarded = false;
    loop {
        let s = run.state().ok_or("no state")?;
        let phase = s["overlay"]["phase"].as_str().unwrap_or("?").to_string();
        if phases.last() != Some(&phase) {
            phases.push(phase.clone());
        }
        let g = &s["overlay"]["click_guard"];
        if phase == "capturing"
            && s["probe"]["visible"] == true
            && g["visible"] == true
            && g["owned"] == true
            && g["hit"] == true
        {
            guarded = true;
        }
        let bare = s["probe"]["visible"] == false && s["overlay"]["still_picture"] != true;
        if bare && report_only && t0.elapsed() >= GIVE_UP {
            println!(
                "  {what}: REPORTED, not failed: the still passed the app's time-out on this machine \
                 (phases {phases:?}, times {})",
                s["overlay"]["still_times"]
            );
            return Ok(Open { s: None, guarded });
        }
        check(
            !bare,
            &format!(
                "{what}: the page area is never bare (phases {phases:?}, {:?} after the open, stills' times {})",
                t0.elapsed(),
                s["overlay"]["still_times"]
            ),
            &s,
        )?;
        if phase == "still" && s["overlay"]["still_picture"] == true {
            let hides = s["overlay"]["hides"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let new: Vec<&Value> = hides.iter().skip(hides0).collect();
            check(
                new.len() == 1 && new[0][1] == "covered",
                &format!("{what}: the view hid once, behind its still ({new:?})"),
                &s,
            )?;
            println!("  {what}: phases {phases:?}");
            return Ok(Open {
                s: Some(s),
                guarded,
            });
        }
        if t0.elapsed() > within {
            return Err(format!(
                "{what}: the still was not drawn in {within:?} (phases {phases:?}): {}",
                s["overlay"]
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn list_closes(run: &mut Run) -> Result<(), String> {
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the page back after the list", WAIT, |s| {
        s["overlay"]["phase"] == "live" && s["probe"]["visible"] == true
    })?;
    Ok(())
}

/// `still-late`.
pub fn late(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    run.wait_for("the page shown", WAIT, |s| s["probe"]["visible"] == true)?;
    run.cmd(json!({"do": "still-hold", "ms": 700}))?;
    let open = list_never_bare(
        &mut run,
        "a still 700 ms late",
        Duration::from_secs(10),
        false,
    )?;
    check(
        open.guarded,
        "a still 700 ms late: the click guard covered the shown page while it waited (owned, hit by the pointer)",
        &Value::Null,
    )?;
    let s = open.s.ok_or("a still 700 ms late: no still")?;
    let times = s["overlay"]["still_times"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let last = times.last().cloned().unwrap_or(Value::Null);
    check(
        num(&last[0]) >= 650.0 && !last[1].is_null(),
        &format!("the late still was taken after its wait ({last})"),
        &s,
    )?;
    list_closes(&mut run)?;
    run.wait_for("the click guard gone with the list", WAIT, |s| {
        s["overlay"]["click_guard"].is_null()
    })?;
    run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    list_never_bare(&mut run, "a still on time", Duration::from_secs(10), false)?;
    list_closes(&mut run)?;
    run.wait_for("the click guard gone with the list", WAIT, |s| {
        s["overlay"]["click_guard"].is_null()
    })?;
    run.quit()
}

/// `still-big`.
pub fn big(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let (w, h) = (3840_i64, 2160_i64);
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    let s = run.wait_for(&format!("the window at {w} x {h}"), WAIT, |s| {
        let got = |i: usize| s["ui"]["window"][i].as_i64().unwrap_or(-100);
        (got(0) - w).abs() <= 2 && (got(1) - h).abs() <= 2 && s["probe"]["visible"] == true
    })?;
    println!("  the page area: {}", s["ui"]["page_rect"]);
    for i in 1..=3 {
        list_never_bare(
            &mut run,
            &format!("plain page, open {i}"),
            Duration::from_secs(10),
            false,
        )?;
        list_closes(&mut run)?;
    }
    // A page of photos packs badly: noise over the whole page area is the worst case for the still's PNG.
    let size = run.script(
        false,
        "(() => { const c = document.createElement('canvas'); c.width = innerWidth * devicePixelRatio; \
         c.height = innerHeight * devicePixelRatio; c.style = 'position:fixed;inset:0;width:100vw;height:100vh'; \
         const x = c.getContext('2d'); const d = x.createImageData(c.width, c.height); \
         for (let i = 0; i < d.data.length; i++) d.data[i] = (Math.random() * 256) | 0; \
         x.putImageData(d, 0, 0); document.body.appendChild(c); return c.width + 'x' + c.height; })()",
    )?;
    // `script` has waited for the answer: the canvas is in the page, at the page area's device size.
    let dims: Vec<i64> = size
        .as_str()
        .unwrap_or("")
        .split('x')
        .filter_map(|n| n.parse().ok())
        .collect();
    check(
        dims.len() == 2 && dims[0] > 1000 && dims[1] > 500,
        &format!("the noise canvas is in the page ({size})"),
        &Value::Null,
    )?;
    // Its first frame: the engine draws it at its next frame; the script's answer cannot wait for one (the
    // engine's answer does not await a promise), so a fixed moment, many frames long.
    std::thread::sleep(Duration::from_millis(500));
    // The noise opens are report-only past the app's time-out: the still's PNG of 3840 x 2160 noise took about
    // 600 ms on the builder's PC, and a runner 2.5 times slower would pass the 1500 ms give-up.
    for i in 1..=3 {
        list_never_bare(
            &mut run,
            &format!("noise page, open {i}"),
            Duration::from_secs(10),
            true,
        )?;
        list_closes(&mut run)?;
    }
    let s = run.state().ok_or("no state")?;
    println!(
        "  the stills' times (ms, bytes): {}",
        s["overlay"]["still_times"]
    );
    run.quit()
}
