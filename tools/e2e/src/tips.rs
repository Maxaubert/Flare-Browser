//! The tooltips and the late still (PR 23). Max on 2026-12-07: hovering a toolbar icon (the ad blocking shield) turned
//! the whole page area flat grey while its tooltip showed. A tooltip counted as an overlay, so the page hid behind a
//! still, and on his 4K screen the still came after its 250 ms time-out: the page hid without one.
//!
//! - `tip-no-grey`: the pointer rests on every icon of the top row (the buttons left of the address field and the
//!   tools at the row's right end). Each tooltip shows in its own window (owned, layered, click-through, never
//!   activated), and the page's view never leaves its live phase: no still is asked for, no hide, no show. The
//!   shield's tooltip reaches over the page area (Max's case) and the page stays live under it.
//! - `still-late`: each still is held back 700 ms (as on a slow screen) and the tab menu opens. While the still is
//!   late the page stays shown (never the bare page area), then it hides behind the still, covered.
//! - `still-big`: the window at 3840 x 2160 device pixels (Max's page area is 3732 x 1971); the tab menu opens three
//!   times. Each still is taken and the page never hides without one; the times are printed.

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

/// The page's view as a tooltip must leave it: live, shown, and no hide or show since `hides0` / `shown0`.
fn page_untouched(s: &Value, hides0: usize, shown0: usize) -> bool {
    s["overlay"]["phase"] == "live"
        && s["probe"]["visible"] == true
        && count(&s["overlay"]["hides"]) == hides0
        && count(&s["shown_log"]) == shown0
}

/// `tip-no-grey`.
pub fn no_grey(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.wait_for("the page shown and live", WAIT, |s| {
        s["probe"]["visible"] == true && s["overlay"]["phase"] == "live"
    })?;
    let (hides0, shown0) = (count(&s["overlay"]["hides"]), count(&s["shown_log"]));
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
    // The buttons left of the field (back, forward, reload) and the tools at the row's right end.
    let regions = [
        ((field_x - 120.0).max(2.0), field_x - 2.0),
        (row_x + 1.0, right - 1.0),
    ];
    let mut seen: Vec<String> = Vec::new();
    let mut over_page: Vec<String> = Vec::new();
    for (from, to) in regions {
        let mut x = from;
        while x < to {
            run.cmd(json!({"do": "hover-at", "x": x.round() as i64, "y": y.round() as i64}))?;
            // The pointer lands 150 ms after the command; the rest is asked for at once.
            std::thread::sleep(Duration::from_millis(260));
            let s = run.state().ok_or("no state")?;
            check(
                page_untouched(&s, hides0, shown0),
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
                    page_untouched(&s, hides0, shown0),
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
                    page_untouched(&s, hides0, shown0),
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
            if !seen.contains(&text) {
                seen.push(text);
            }
            x = next.max(x + 8.0);
        }
    }
    for want in ["Ad blocking", "Downloads", "Extensions"] {
        check(
            seen.iter().any(|t| t == want),
            &format!("the \"{want}\" icon's tooltip showed ({seen:?})"),
            &Value::Null,
        )?;
    }
    check(
        over_page.iter().any(|t| t == "Ad blocking"),
        &format!(
            "the shield's tooltip reaches over the page area, as on Max's screen ({over_page:?})"
        ),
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
        page_untouched(&s, hides0, shown0),
        "the page stayed live through every tooltip",
        &s,
    )?;
    println!("  {} tooltips, none hid the page", seen.len());
    run.quit()
}

/// Opens the tab menu and follows the page's view until it hid behind its still, checking at each look that the
/// page area is never bare: while no still is drawn, the view shows. Returns the state with the still drawn.
fn menu_never_bare(run: &mut Run, what: &str, within: Duration) -> Result<Value, String> {
    let hides0 = count(&run.state().ok_or("no state")?["overlay"]["hides"]);
    run.cmd(json!({"do": "menu", "index": 0}))?;
    let t0 = Instant::now();
    let mut phases: Vec<String> = Vec::new();
    loop {
        let s = run.state().ok_or("no state")?;
        let phase = s["overlay"]["phase"].as_str().unwrap_or("?").to_string();
        if phases.last() != Some(&phase) {
            phases.push(phase.clone());
        }
        let bare = s["probe"]["visible"] == false && s["overlay"]["still_picture"] != true;
        check(
            !bare,
            &format!("{what}: the page area is never bare (phases {phases:?})"),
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
            return Ok(s);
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

fn menu_closes(run: &mut Run) -> Result<(), String> {
    run.cmd(json!({"do": "menu-close"}))?;
    run.wait_for("the page back after the menu", WAIT, |s| {
        s["overlay"]["phase"] == "live" && s["probe"]["visible"] == true
    })?;
    Ok(())
}

/// `still-late`.
pub fn late(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    run.wait_for("the page shown", WAIT, |s| s["probe"]["visible"] == true)?;
    run.cmd(json!({"do": "still-hold", "ms": 700}))?;
    let s = menu_never_bare(&mut run, "a still 700 ms late", Duration::from_secs(10))?;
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
    menu_closes(&mut run)?;
    run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    menu_never_bare(&mut run, "a still on time", Duration::from_secs(10))?;
    menu_closes(&mut run)?;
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
        menu_never_bare(
            &mut run,
            &format!("plain page, open {i}"),
            Duration::from_secs(10),
        )?;
        menu_closes(&mut run)?;
    }
    // A page of photos packs badly: noise over the whole page area is the worst case for the still's PNG.
    run.script(
        false,
        "(() => { const c = document.createElement('canvas'); c.width = innerWidth * devicePixelRatio; \
         c.height = innerHeight * devicePixelRatio; c.style = 'position:fixed;inset:0;width:100vw;height:100vh'; \
         const x = c.getContext('2d'); const d = x.createImageData(c.width, c.height); \
         for (let i = 0; i < d.data.length; i++) d.data[i] = (Math.random() * 256) | 0; \
         x.putImageData(d, 0, 0); document.body.appendChild(c); return c.width + 'x' + c.height; })()",
    )?;
    std::thread::sleep(Duration::from_millis(500));
    for i in 1..=3 {
        menu_never_bare(
            &mut run,
            &format!("noise page, open {i}"),
            Duration::from_secs(10),
        )?;
        menu_closes(&mut run)?;
    }
    let s = run.state().ok_or("no state")?;
    println!(
        "  the stills' times (ms, bytes): {}",
        s["overlay"]["still_times"]
    );
    run.quit()
}
