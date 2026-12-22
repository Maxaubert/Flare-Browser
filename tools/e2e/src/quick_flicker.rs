//! `quick-flicker`: reading the page's colour for the quick bar's glow never makes the page flash (Max, 2026-12-12:
//! "the screen flickers in flare browser, when I create a new tab or right before a search finishes loading it
//! flashes the screen", and "if I open the ctrl space message bar it flashes the screen repeatedly like once a
//! second, until I close it").
//!
//! The page (`/flicker`) is green with a magenta band over its foot, where the bar's colour is read. Two detectors
//! watch it:
//! - What the window really shows (`frames::Recorder`, `PrintWindow` every few ms, the page's view included) in the
//!   page's top half: once the page has shown green there, every frame must stay green. A frame drawn scaled or
//!   moved (a viewport emulation) shows magenta or bare ground there.
//! - What the page sees (its own script, `window.__fx`): `resize`, `visualViewport` resize and scroll, a change of
//!   `matchMedia` for its resolution, a `ResizeObserver` call, and animation frames whose viewport facts changed.
//!
//! First a control: a real viewport emulation (`Emulation.setDeviceMetricsOverride`, then cleared) must be seen, or
//! the detectors' silence proves nothing. Then each way to read the page's pixels is tried many times through
//! DevTools (the bar closed, nothing else reading), and its flashes and times are printed; a clipped
//! `Page.captureScreenshot` (the old read) must flash, a whole-viewport one must not. Then the app itself: a new tab,
//! a navigation (each read ahead once loaded) and the bar open for a few seconds (read again and again): no flash,
//! nothing seen by the page, and the colour read.
//!
//! `quick-tone-cost` (here too): what that read costs at about a 4K page area, on a flat page and on noise (see
//! [`cost`]).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::frames::{Area, Frame, Recorder};
use crate::server::FLICKER_TITLE;
use crate::tabs::{WAIT, check, front_title, typed};
use crate::{Ctx, Run, check_park};

/// The page's green (top) and magenta (foot band).
const GREEN: [u8; 3] = [0x1f, 0xa0, 0x40];
const MAGENTA: [f64; 3] = [192.0, 32.0, 140.0];
/// Times each way to read is tried.
const TRIES: usize = 12;
/// The page's counters that a viewport change moves.
const COUNTERS: [&str; 6] = ["resize", "vv_resize", "vv_scroll", "mq", "ro", "jumps"];
/// A blip: the mean colour of the watched area leaves what it settled on by more than `BLIP_STEP` (in any channel)
/// and comes back within `BLIP_MS`. A real change (a new page) does not come back.
const BLIP_STEP: i32 = 24;
const BLIP_MS: u64 = 150;
/// The recorder's median gap between frames must stay under this, or a flash of two frames (33 ms, the old read's on
/// a new tab) could pass unseen. A flash of one frame may pass at any gap over 16 ms. Seen: 7 to 14 ms here, 16 to 26
/// on the CI runner (2026-12-12).
const GAP_MAX_MS: f64 = 33.0;

/// The page area's top half in the client area (physical px): green on `/flicker`, never under the bar.
fn top_half(s: &Value) -> Area {
    let p = &s["ui"]["page_rect"];
    let px = |v: &Value| v.as_i64().and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
    Area {
        x: px(&p[0]),
        y: px(&p[1]),
        w: px(&p[2]),
        h: px(&p[3]) / 2,
        skip: (0, 0),
    }
}

/// What the detectors saw over a stretch.
struct Seen {
    /// Frames recorded, and frames after the page first showed green whose top half was not green.
    frames: usize,
    flashes: usize,
    /// The lowest share of green after it first showed (1.0: none lower).
    worst: f64,
    /// The page's counters that moved (name, by how much), and its animation frames in the stretch.
    moved: Vec<(String, i64)>,
    page_frames: i64,
    log: Value,
    /// Frames in blips of the mean colour (any colour: also over a page that is not green), and the recorder's
    /// median and longest gap between frames (ms).
    blips: usize,
    first_blip: String,
    /// Blips from the first frame in the colour the area ends on (a new tab: its view made, its page drawn).
    late_blips: usize,
    late_first: String,
    gap: f64,
    gap_max: f64,
}

impl Seen {
    fn clean(&self) -> bool {
        self.flashes == 0 && self.moved.is_empty()
    }

    fn line(&self) -> String {
        format!(
            "{} of {} frames flashed (lowest green share {:.2}), {} in blips; page saw {:?} over {} animation frames; \
             a frame every {:.1} ms (longest gap {:.0}){}",
            self.flashes,
            self.frames,
            self.worst,
            self.blips,
            self.moved,
            self.page_frames,
            self.gap,
            self.gap_max,
            if self.first_blip.is_empty() {
                String::new()
            } else {
                format!("; the first blip: {}", self.first_blip)
            }
        )
    }

    /// The recorder kept up: a flash of a frame or two would have been caught.
    fn quick_enough(&self) -> bool {
        self.gap <= GAP_MAX_MS
    }
}

/// Frames in blips: the mean colour leaves the one it settled on and is back within [`BLIP_MS`] (a frame drawn moved or
/// scaled). A change that stays (a new page, a fade) is not one.
fn blips(frames: &[Frame]) -> (usize, String) {
    let far = |a: [u8; 3], b: [u8; 3]| {
        (0..3)
            .map(|k| (i32::from(a[k]) - i32::from(b[k])).abs())
            .max()
            .unwrap_or(0)
            > BLIP_STEP
    };
    let Some(first) = frames.first() else {
        return (0, String::new());
    };
    let (mut settled, mut n, mut i) = (first.mean, 0, 1);
    let mut first_blip = String::new();
    while i < frames.len() {
        if !far(frames[i].mean, settled) {
            settled = frames[i].mean;
            i += 1;
            continue;
        }
        let back = frames[i..].iter().position(|f| !far(f.mean, settled));
        match back {
            Some(k) if frames[i + k].ms.saturating_sub(frames[i].ms) <= BLIP_MS => {
                if first_blip.is_empty() {
                    // The frames around it, as mean colours with their time from the recording's start (ms).
                    let t0 = first.ms;
                    first_blip = frames[i.saturating_sub(3)..(i + k + 3).min(frames.len())]
                        .iter()
                        .map(|f| format!("{}:{:?}", f.ms.saturating_sub(t0), f.mean))
                        .collect::<Vec<_>>()
                        .join(" ");
                }
                n += k;
                i += k;
            }
            _ => {
                settled = frames[i].mean;
                i += 1;
            }
        }
    }
    (n, first_blip)
}

/// The first frame that shows the colour the area ends on (within 8 in each channel): a new tab's page first drawn.
/// The view's own making before it (bare ground, a first white frame) is not judged; a read's flash on the page is.
fn settled_at(frames: &[Frame]) -> usize {
    let Some(last) = frames.last() else {
        return 0;
    };
    frames
        .iter()
        .position(|f| (0..3).all(|k| (i32::from(f.mean[k]) - i32::from(last.mean[k])).abs() <= 8))
        .unwrap_or(frames.len())
}

/// The recorder's median and longest gap between frames (ms).
fn gaps(frames: &[Frame]) -> (f64, f64) {
    let mut g: Vec<u64> = frames
        .windows(2)
        .map(|w| w[1].ms.saturating_sub(w[0].ms))
        .collect();
    g.sort_unstable();
    let median = g.get(g.len() / 2).copied().unwrap_or(u64::MAX);
    (median as f64, g.last().copied().unwrap_or(u64::MAX) as f64)
}

/// Of `frames`, those after the first all-green one whose top half lost its green, and the lowest share then.
fn flashes(frames: &[Frame]) -> (usize, f64) {
    let Some(start) = frames.iter().position(|f| f.page_share >= 0.97) else {
        return (0, 1.0);
    };
    let after = &frames[start..];
    let n = after.iter().filter(|f| f.page_share < 0.9).count();
    let worst = after.iter().map(|f| f.page_share).fold(1.0, f64::min);
    (n, worst)
}

/// The page's counters now (all zero for a page without them). A view still being made answers "no web view": asked
/// again for up to 5 s.
fn fx(run: &mut Run) -> Result<Value, String> {
    let t0 = Instant::now();
    loop {
        match run.script(false, "window.__fx ? window.__fx : {}") {
            Err(e) if e.contains("no web view") && t0.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

fn count(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}

/// Records what the window shows and what the page sees while `act` runs. `same_page`: the counters are read on the
/// same page before and after (else the page after is new, and its counts since its load are taken).
fn watch(
    run: &mut Run,
    area: Area,
    same_page: bool,
    act: impl FnOnce(&mut Run) -> Result<(), String>,
) -> Result<Seen, String> {
    let before = if same_page { fx(run)? } else { json!({}) };
    let rec = Recorder::start(run.hwnd()?, area, GREEN);
    std::thread::sleep(Duration::from_millis(150));
    let done = act(run);
    std::thread::sleep(Duration::from_millis(300));
    let frames = rec.finish()?;
    done?;
    let after = fx(run)?;
    let (n, worst) = flashes(&frames);
    let (gap, gap_max) = gaps(&frames);
    let (blips, first_blip) = self::blips(&frames);
    let (late_blips, late_first) = self::blips(&frames[settled_at(&frames)..]);
    let moved = COUNTERS
        .iter()
        .map(|k| ((*k).to_string(), count(&after, k) - count(&before, k)))
        .filter(|(_, d)| *d != 0)
        .collect();
    Ok(Seen {
        frames: frames.len(),
        flashes: n,
        worst,
        moved,
        page_frames: count(&after, "frames") - count(&before, "frames"),
        log: after["log"].clone(),
        blips,
        first_blip,
        late_blips,
        late_first,
        gap,
        gap_max,
    })
}

/// A clip of the band under the bar (its middle half, the foot's 30 %) in the document's CSS px, from
/// `Page.getLayoutMetrics`, at `scale`.
fn foot_clip(run: &mut Run, scale_to_160: bool) -> Result<Value, String> {
    let m = run.cdp("Page.getLayoutMetrics", &json!({}))?;
    let vp = &m["cssVisualViewport"];
    let n = |k: &str| vp[k].as_f64().unwrap_or(0.0);
    let (cw, ch) = (n("clientWidth"), n("clientHeight"));
    let w = cw * 0.5;
    Ok(json!({
        "x": n("pageX") + cw * 0.25,
        "y": n("pageY") + ch * 0.7,
        "width": w,
        "height": ch * 0.3,
        "scale": if scale_to_160 { (160.0 / w).min(1.0) } else { 1.0 },
    }))
}

/// One way to read the page's pixels, tried [`TRIES`] times through DevTools: what the detectors saw and the median
/// time of a call (ms).
fn try_read(
    run: &mut Run,
    area: Area,
    name: &str,
    call: impl Fn(&mut Run) -> Result<(), String>,
) -> Result<(Seen, f64), String> {
    let mut times = Vec::new();
    let seen = watch(run, area, true, |run| {
        for _ in 0..TRIES {
            let t0 = Instant::now();
            call(run)?;
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            std::thread::sleep(Duration::from_millis(60));
        }
        Ok(())
    })?;
    times.sort_by(f64::total_cmp);
    let median = times.get(times.len() / 2).copied().unwrap_or(0.0);
    println!(
        "  {name}: {} (a call takes {median:.0} ms through the hook)",
        seen.line()
    );
    Ok((seen, median))
}

fn glow(s: &Value) -> &Value {
    &s["quick"]["window"]["glow"]
}

fn reads(s: &Value) -> u64 {
    glow(s)["reads"].as_u64().unwrap_or(0)
}

/// `quick-flicker`.
pub fn flicker(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/flicker", ctx.base))?;
    let s = run.wait_for("the flicker page", Duration::from_secs(45), |s| {
        front_title(s, FLICKER_TITLE)
    })?;
    check_park(&s)?;
    let s = run.wait_for("the bar's window made ahead", WAIT, |s| {
        s["quick"]["window"]["styled"] == true
    })?;
    let area = top_half(&s);
    check(
        area.w > 0 && area.h > 0,
        &format!("the page area is known ({})", s["ui"]["page_rect"]),
        &s,
    )?;
    // The app's own read ahead of this page is done first, so nothing else reads while the ways are tried.
    crate::quick::use_bar_once(&mut run)?;
    run.wait_for("the page's colour read ahead", WAIT, |s| {
        s["quick"]["window"]["glow_ahead"] == true
    })?;
    std::thread::sleep(Duration::from_millis(300));
    let quiet = watch(&mut run, area, true, |_| {
        std::thread::sleep(Duration::from_millis(800));
        Ok(())
    })?;
    println!("  nothing asked: {}", quiet.line());
    check(
        quiet.clean() && quiet.frames > 20,
        &format!("a quiet page shows no flash ({})", quiet.line()),
        &s,
    )?;
    check(
        quiet.page_frames > 0,
        "the page draws animation frames (its jump counter works)",
        &s,
    )?;

    // The control: a real viewport emulation is seen.
    let control = watch(&mut run, area, true, |run| {
        run.cdp(
            "Emulation.setDeviceMetricsOverride",
            &json!({"width": 360, "height": 240, "deviceScaleFactor": 1, "mobile": false}),
        )?;
        std::thread::sleep(Duration::from_millis(250));
        run.cdp("Emulation.clearDeviceMetricsOverride", &json!({}))?;
        Ok(())
    })?;
    println!("  control, a viewport emulation: {}", control.line());
    check(
        control.flashes > 0 && !control.moved.is_empty(),
        &format!(
            "the detectors see a real viewport emulation ({})",
            control.line()
        ),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(300));

    // The ways to read the page's pixels.
    let (old, _) = try_read(
        &mut run,
        area,
        "clipped, at a low scale (the old read)",
        |run| {
            let clip = foot_clip(run, true)?;
            run.cdp(
            "Page.captureScreenshot",
            &json!({"format": "png", "clip": clip, "fromSurface": true, "captureBeyondViewport": false}),
        )?;
            Ok(())
        },
    )?;
    let (clip1, _) = try_read(&mut run, area, "clipped, at scale 1", |run| {
        let clip = foot_clip(run, false)?;
        run.cdp(
            "Page.captureScreenshot",
            &json!({"format": "png", "clip": clip, "fromSurface": true, "captureBeyondViewport": false}),
        )?;
        Ok(())
    })?;
    let (whole, whole_ms) = try_read(
        &mut run,
        area,
        "the whole viewport (the app's read)",
        |run| {
            run.cdp(
            "Page.captureScreenshot",
            &json!({"format": "jpeg", "quality": 40, "fromSurface": true, "captureBeyondViewport": false, "optimizeForSpeed": true}),
        )?;
            Ok(())
        },
    )?;
    let (script, _) = try_read(&mut run, area, "a page script", |run| {
        run.cdp(
            "Runtime.evaluate",
            &json!({"expression": "getComputedStyle(document.body).backgroundColor", "returnByValue": true}),
        )?;
        Ok(())
    })?;
    check(
        !old.clean() && old.blips > 0,
        &format!(
            "the old read (a clipped, scaled capture) is seen to flash, also as blips ({})",
            old.line()
        ),
        &s,
    )?;
    check(
        whole.blips == 0 && script.blips == 0 && quiet.blips == 0,
        &format!(
            "no blips without a clipped capture (quiet {}, whole {}, script {})",
            quiet.blips, whole.blips, script.blips
        ),
        &s,
    )?;
    println!(
        "  clipped at scale 1 {}",
        if clip1.clean() {
            "did not flash"
        } else {
            "flashed too"
        }
    );
    check(
        whole.clean(),
        &format!(
            "a capture of the whole viewport does not flash ({})",
            whole.line()
        ),
        &s,
    )?;
    check(
        script.clean(),
        &format!("a page script does not flash ({})", script.line()),
        &s,
    )?;
    println!("  a whole-viewport capture takes {whole_ms:.0} ms through the hook");

    // The app: a new tab is made (recorded from before Ctrl+T). Its page is not green, so only blips count: the mean
    // colour leaving and coming back within 150 ms. Any flash on the new tab's page (its own read ahead included) and
    // any other window drawn over it for a moment (the bar's, a row) shows as one, from its page's first frame on.
    // Before that, while its view is being made, a single white frame over the bare ground was seen in some runs,
    // about 120 ms after Ctrl+T, before the page's first frame and so before any read: printed, not failed.
    let r0 = reads(&run.state().ok_or("no state")?);
    let made = watch(&mut run, area, false, |run| {
        run.key("ctrl+t")?;
        std::thread::sleep(Duration::from_millis(1500));
        Ok(())
    })?;
    let made_reads = reads(&run.state().ok_or("no state")?) - r0;
    println!(
        "  a new tab made: {} ({made_reads} reads while recorded)",
        made.line()
    );
    // The control on the new tab's page: a clipped capture there must show as blips, or a flash over that page
    // cannot be seen by its colour and the step above proves nothing about it.
    let made_control = watch(&mut run, area, true, |run| {
        for _ in 0..4 {
            let clip = foot_clip(run, true)?;
            run.cdp(
                "Page.captureScreenshot",
                &json!({"format": "png", "clip": clip, "fromSurface": true, "captureBeyondViewport": false}),
            )?;
            std::thread::sleep(Duration::from_millis(60));
        }
        Ok(())
    });
    let made_seen = match &made_control {
        Ok(c) => {
            println!(
                "  control, clipped captures on the new tab's page: {}",
                c.line()
            );
            c.blips > 0
        }
        Err(e) => {
            println!("  control on the new tab's page not run: {e}");
            false
        }
    };
    if !made_seen {
        println!(
            "  NOTE: a flash over the new tab's own page cannot be seen by its colour here; the step only shows no \
             blip came"
        );
    }
    // Its page loads, read ahead once loaded. The frames are judged from the first all-green one of its page on.
    let r0 = reads(&run.state().ok_or("no state")?);
    let new_tab = watch(&mut run, area, false, |run| {
        run.cmd(json!({"do": "address", "text": typed(ctx, "/flicker?n=2")}))?;
        run.wait_for("the new tab's page read ahead", WAIT, |s| {
            front_title(s, FLICKER_TITLE)
                && s["quick"]["window"]["glow_ahead"] == true
                && reads(s) > r0
        })?;
        Ok(())
    })?;
    let new_tab_reads = reads(&run.state().ok_or("no state")?) - r0;
    println!(
        "  a new tab's page: {} ({new_tab_reads} reads while recorded)",
        new_tab.line()
    );
    // A navigation in it, read ahead once loaded.
    let r1 = reads(&run.state().ok_or("no state")?);
    let nav = watch(&mut run, area, false, |run| {
        run.cmd(json!({"do": "address", "text": typed(ctx, "/flicker?n=3")}))?;
        run.wait_for("the navigation's page read ahead", WAIT, |s| {
            s["quick"]["window"]["glow_ahead"] == true && reads(s) > r1
        })?;
        Ok(())
    })?;
    let nav_reads = reads(&run.state().ok_or("no state")?) - r1;
    println!(
        "  a navigation: {} ({nav_reads} reads while recorded)",
        nav.line()
    );
    // The bar open for a few seconds: read again and again.
    let r2 = reads(&run.state().ok_or("no state")?);
    let mut open_reads = 0;
    let open = watch(&mut run, area, true, |run| {
        run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
        run.wait_for("the bar open", WAIT, |s| s["quick"]["state"] == "open")?;
        std::thread::sleep(Duration::from_secs(4));
        let s = run.state().ok_or("no state")?;
        open_reads = reads(&s) - r2;
        let g = glow(&s);
        println!(
            "  the bar open: {open_reads} reads, first colour {} ms after the open, the colour {} (one read {} ms)",
            g["first_ms"], g["target"], g["last_ms"]
        );
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        run.wait_for("the bar closed", WAIT, |s| s["quick"]["state"] == "closed")?;
        Ok(())
    })?;
    println!("  the bar open 4 s: {}", open.line());
    let s = run.state().ok_or("no state")?;
    if made.blips > made.late_blips {
        println!(
            "  NOTE: making a new tab: {} frames in blips while its view was being made (the first: {})",
            made.blips - made.late_blips,
            made.first_blip
        );
    }
    check(
        made.late_blips == 0,
        &format!(
            "a new tab's page, once drawn, shows no blip ({} frames; the first {}; {})",
            made.late_blips,
            made.late_first,
            made.line()
        ),
        &s,
    )?;
    check(
        new_tab_reads >= 1 && nav_reads >= 1,
        &format!(
            "the new tab's page and the navigation were read while recorded ({new_tab_reads}, {nav_reads})"
        ),
        &s,
    )?;
    for (what, seen) in [
        ("making a new tab", &made),
        ("a new tab", &new_tab),
        ("a navigation", &nav),
        ("the open bar", &open),
    ] {
        check(
            seen.quick_enough(),
            &format!(
                "the recorder too slow for {what}: a frame every {:.1} ms (at most {GAP_MAX_MS}), a flash of two \
                 frames could pass unseen ({})",
                seen.gap,
                seen.line()
            ),
            &s,
        )?;
    }
    for (what, seen) in [
        ("a new tab", &new_tab),
        ("a navigation", &nav),
        ("the open bar", &open),
    ] {
        check(
            seen.clean() && seen.blips == 0,
            &format!(
                "{what} with its colour reads shows no flash ({}; page log {})",
                seen.line(),
                seen.log
            ),
            &s,
        )?;
    }
    check(
        open_reads >= 4,
        &format!("the open bar read the colour again and again ({open_reads} reads in 4 s)"),
        &s,
    )?;
    let t = &glow(&s)["target"];
    let near = (0..3).all(|i| t[i].as_f64().is_some_and(|v| (v - MAGENTA[i]).abs() <= 3.0));
    check(
        near,
        &format!("the colour read is the band under the bar ({t})"),
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// The longest wait between two steps of the open's motion (16 ms each) in `quick-tone-cost`, over the noise page:
/// at most this much more than over the flat page (whose reads are small), so a busy machine slows both alike. A
/// read's answer handled during the motion made it 49 ms against 23 (2026-12-12); the motion now waits for no read.
const STEP_GAP_MORE_MS: f64 = 15.0;

/// `quick-tone-cost`: what the whole-viewport read costs at about a 4K page area (the window 1800 by 1000 at the
/// e2e's scale), on a flat page and on a page of random noise (no PNG makes it small: worse than any photo). Printed
/// for each: the answer's size, a read's time, the first colour after the open, the open's steps and a frame's cost.
/// Checked: the open's first frame still goes out at once and its motion is not held up (it ends by 500 ms; 260 ms
/// is its length), and a colour comes.
pub fn cost(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/flicker", ctx.base), |p| {
        std::fs::write(
            p.join("window.json"),
            json!({"width": 1800, "height": 1000, "maximised": false}).to_string(),
        )
    })?;
    let s = run.wait_for("the flicker page", Duration::from_secs(45), |s| {
        front_title(s, FLICKER_TITLE)
    })?;
    check_park(&s)?;
    run.wait_for("the bar's window made ahead", WAIT, |s| {
        s["quick"]["window"]["styled"] == true
    })?;
    println!(
        "  the page area {} (scale {})",
        s["ui"]["page_rect"], s["ui"]["scale"]
    );
    crate::quick::use_bar_once(&mut run)?;
    let mut flat_gap = 0.0;
    for (path, title, name) in [
        ("/flicker", FLICKER_TITLE, "flat"),
        ("/noise", crate::server::NOISE_TITLE, "noise"),
    ] {
        if name != "flat" {
            run.cmd(json!({"do": "address", "text": typed(ctx, path)}))?;
            run.wait_for(&format!("the {name} page"), WAIT, |s| front_title(s, title))?;
        }
        let s = run.wait_for(&format!("the {name} page read ahead"), WAIT, |s| {
            s["quick"]["window"]["glow_ahead"] == true
        })?;
        let g = glow(&s);
        println!(
            "  {name}: read ahead in {} ms, its answer {} bytes",
            g["last_ms"], g["last_bytes"]
        );
        let r0 = reads(&s);
        run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
        let s = run.wait_for(&format!("the open over the {name} page timed"), WAIT, |s| {
            s["quick"]["timing"]["done"] == true && !glow(s)["first_ms"].is_null()
        })?;
        let steps = &s["quick"]["timing"]["steps"];
        let g = glow(&s);
        println!(
            "  {name}: the open took {steps} (a frame costs {} ms); first colour {} ms after the open",
            s["quick"]["window"]["present_ms"], g["first_ms"]
        );
        let gap = s["quick"]["window"]["open_step_gap_ms"]
            .as_f64()
            .unwrap_or(f64::MAX);
        println!("  {name}: the longest wait between two steps of the open's motion {gap:.1} ms");
        let at = |k: &str| steps[k].as_f64().unwrap_or(f64::MAX);
        if name == "flat" {
            flat_gap = gap;
        }
        let most = flat_gap.max(25.0) + STEP_GAP_MORE_MS;
        check(
            gap <= most,
            &format!(
                "over the {name} page no frame of the open's motion waits long ({gap:.1} ms, at most {most:.1}: \
                 the flat page's {flat_gap:.1} and {STEP_GAP_MORE_MS})"
            ),
            &s,
        )?;
        check(
            at("drawn") <= 50.0 && at("open") <= 500.0,
            &format!(
                "over the {name} page the bar shows at once and its open ends on time ({steps})"
            ),
            &s,
        )?;
        std::thread::sleep(Duration::from_secs(2));
        let s = run.state().ok_or("no state")?;
        let g = glow(&s);
        println!(
            "  {name}: {} reads in 2 s open, the last {} ms, {} bytes, {} failed ({})",
            reads(&s) - r0,
            g["last_ms"],
            g["last_bytes"],
            g["fails"],
            g["last_error"]
        );
        check(
            reads(&s) > r0 && g["fails"] == 0,
            &format!("the {name} page's colour was read"),
            &s,
        )?;
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        run.wait_for("the bar closed", WAIT, |s| s["quick"]["state"] == "closed")?;
    }
    // Printed only: an open with no colour known for its page (at once after a navigation, before its read ahead),
    // the case where the first colour's time shows.
    run.cmd(json!({"do": "address", "text": typed(ctx, "/flicker?n=9")}))?;
    run.wait_for("a new page", WAIT, |s| {
        s["bar"]["address"]
            .as_str()
            .is_some_and(|a| a.ends_with("/flicker?n=9"))
            && s["bar"]["loading"] == false
    })?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    match run.wait_for("the open with no colour known", WAIT, |s| {
        s["quick"]["timing"]["done"] == true && !glow(s)["first_ms"].is_null()
    }) {
        Ok(s) => {
            let g = glow(&s);
            println!(
                "  an open right after a navigation: colour known at the open {}, first colour {} ms after the open \
                 (one read {} ms)",
                g["known_at_open"], g["first_ms"], g["last_ms"]
            );
        }
        Err(e) => println!("  an open right after a navigation: no colour came ({e})"),
    }
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed", WAIT, |s| s["quick"]["state"] == "closed")?;
    run.quit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(colours: &[[u8; 3]]) -> Vec<Frame> {
        colours
            .iter()
            .enumerate()
            .map(|(i, c)| Frame {
                ms: i as u64 * 14,
                page_share: 0.0,
                mean: *c,
                detail: 0.0,
            })
            .collect()
    }

    /// A short excursion is a blip; a change that stays (a new page) is not; the judging starts at the page's first
    /// frame in its final colour.
    #[test]
    fn blips_are_short_excursions_only() {
        let (g, w, d, k) = ([31, 160, 64], [255; 3], [18; 3], [2; 3]);
        assert_eq!(blips(&run(&[g, g, w, w, g, g])).0, 2);
        assert_eq!(
            blips(&run(&[g, g, d, d, d, d, d, d, d, d, d, d, d, d])).0,
            0
        );
        let made = run(&[g, k, k, w, d, d, d, d]);
        assert_eq!(blips(&made).0, 1);
        assert_eq!(settled_at(&made), 4);
        assert_eq!(blips(&made[settled_at(&made)..]).0, 0);
        let old = run(&[g, k, d, w, w, d, d, d]);
        assert_eq!(blips(&old[settled_at(&old)..]).0, 2);
        assert_eq!(gaps(&made), (14.0, 14.0));
    }
}
