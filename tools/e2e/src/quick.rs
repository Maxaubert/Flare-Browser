//! The quick message's look and the bars' backgrounds (`docs/quick-message.md`, plan steps 1 to 4).
//!
//! - `quick-face-look`: the four mood faces (SVG), the excited face's sparkles and the Read all button (empty, half
//!   full, full) are drawn by this build's renderer: each face's colour and the button's purples are in a snapshot.
//!   The shot is written (`--shots <folder>` keeps it as `quick-face-look.png`).
//! - `backdrop-blur`: with the search bar's background set to Blur in `settings.json`, Ctrl+L opens the centered bar
//!   over a blurred still: the blur is made once, its cover goes over the page area before the view hides
//!   ("covered"), and the bar shows. Set back to Dim on the settings card (saved to `settings.json`), the next open
//!   makes no blur. Shots of both (`backdrop-blur.png`, `backdrop-dim.png`).
//! - `quick-bar`: the quick message bar in its four backgrounds, its lines, Escape, a click outside, and a send with
//!   no session (see [`bar`]).
//! - `quick-glow`: the bar's glow over a dark, a light and a coloured page: it reads the page's colour under the bar,
//!   takes the strength Max picked for it, and looks that strong on a plain screen and on an HDR one (see [`glow`]).
//! - `quick-flicker` and `quick-tone-cost` (`quick_flicker.rs`): reading the page's colour never makes the page flash,
//!   and what it costs at about a 4K page area.
//! - `quick-send`: the send into a stand-in for the AI tool, held while it starts, the send dot and its endings, and
//!   the refusal in a bare shell (see [`send`]).
//! - `quick-card`: the corner card: a gist, Read all, a click on the page, a question's pick, a reply, a notice (see
//!   [`card`]).
//! - `quick-card-click`: no card goes by time; a click on it or in the main window closes it, a question keeps its
//!   rule, and a link in a card opens in the front tab with the card kept (see [`card_click`]).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::server::TONE_TITLE;
use crate::tabs::{WAIT, check, front_title, typed};
use crate::{Ctx, Run, check_park};

/// How long a shot may be taken again until what it checks is drawn.
const SETTLE: Duration = Duration::from_secs(5);

/// Takes the shot `name` until `done` holds for its state (the parked window draws only when asked).
fn shot_until(
    ctx: &Ctx,
    run: &mut Run,
    name: &str,
    done: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let path = shots_dir(ctx, run)?.join(format!("{name}.png"));
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    loop {
        let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
        check(
            s["snapshot"]["error"].is_null() && s["snapshot"]["path"] == want.as_str(),
            &format!("the shot {name} written ({})", s["snapshot"]),
            &s,
        )?;
        if done(&s) {
            return Ok(s);
        }
        if t0.elapsed() > SETTLE {
            return Err(format!(
                "the shot {name} did not show what it should within {SETTLE:?}: {}",
                s["snapshot"]
            ));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn count(s: &Value, what: &str) -> u64 {
    s["snapshot"]["faces"][what].as_u64().unwrap_or(0)
}

/// `quick-face-look`.
pub fn face_look(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    let s = run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check_park(&s)?;
    let s = run.cmd(json!({"do": "face-look", "on": true}))?;
    check(s["face_look"] == true, "the look is shown", &s)?;
    let parts = ["green", "blue", "yellow", "sparkle", "edge", "fill"];
    let s = shot_until(ctx, &mut run, "quick-face-look", |s| {
        parts.iter().all(|p| count(s, p) > 0)
    })?;
    // Each face is a 28 and a 56 px bubble: its colour covers far more than a few stray pixels.
    for p in ["green", "blue", "yellow"] {
        check(
            count(&s, p) >= 200,
            &format!("the {p} faces are drawn ({})", s["snapshot"]["faces"]),
            &s,
        )?;
    }
    let s = run.cmd(json!({"do": "face-look", "on": false}))?;
    check(s["face_look"] == false, "the look is gone", &s)?;
    check_park(&s)?;
    run.quit()
}

fn made(s: &Value) -> u64 {
    s["still_blur"]["made"].as_u64().unwrap_or(0)
}

/// `backdrop-blur`: the settings are read and saved. The centered bar (Ctrl+L) is a window of its own over the live
/// page (docs/omni-window.md): its Blur and Both take no still, so it dims the page as Dim does (the quick bar's Blur
/// is checked by `quick-blur`).
pub fn backdrop_blur(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/nav-1", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            json!({"overlay_backdrop": {"search": "blur", "quick": "off"}}).to_string(),
        )
    })?;
    let s = run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check_park(&s)?;
    let b = &s["settings"]["backdrop"];
    check(
        b["search"] == 2 && b["quick"] == 0,
        &format!("the saved backgrounds are read ({b})"),
        &s,
    )?;
    check(made(&s) == 0, "no blur before a bar opens", &s)?;
    run.key("ctrl+l")?;
    let s = run.wait_for("the bar over the live page", WAIT, |s| {
        s["omni"]["state"] == "open"
            && s["overlay"]["phase"] == "live"
            && s["omni"]["window"]["shown"] == true
    })?;
    check(
        made(&s) == 0 && s["omni"]["window"]["dims"] == true,
        "Blur makes no still for the centered bar: it dims the page",
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed, the page live", WAIT, |s| {
        s["omni"]["state"] == "closed" && s["overlay"]["phase"] == "live"
    })?;
    // Back to Dim on the settings card: saved.
    let s = run.cmd(json!({"do": "backdrop", "row": "search", "index": 1}))?;
    check(
        s["settings"]["backdrop"]["search"] == 1 && s["settings"]["backdrop"]["note"] == "",
        &format!("Dim is picked ({})", s["settings"]["backdrop"]),
        &s,
    )?;
    let saved = std::fs::read_to_string(run.profile().join("settings.json"))
        .map_err(|e| format!("settings.json: {e}"))?;
    let saved: Value = serde_json::from_str(&saved).map_err(|e| format!("settings.json: {e}"))?;
    check(
        saved["overlay_backdrop"] == json!({"search": "dim", "quick": "off"}),
        &format!("Dim is saved ({saved})"),
        &s,
    )?;
    // Off: the bar dims nothing.
    let s = run.cmd(json!({"do": "backdrop", "row": "search", "index": 0}))?;
    check(
        s["settings"]["backdrop"]["search"] == 0,
        "Off is picked",
        &s,
    )?;
    run.key("ctrl+l")?;
    let s = run.wait_for("the bar over the live page, no dim", WAIT, |s| {
        s["omni"]["state"] == "open" && s["omni"]["window"]["shown"] == true
    })?;
    check(s["omni"]["window"]["dims"] == false, "Off dims nothing", &s)?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    let s = run.wait_for("the bar closed again", WAIT, |s| {
        s["omni"]["state"] == "closed" && s["overlay"]["phase"] == "live"
    })?;
    check_park(&s)?;
    run.quit()
}

/// The bar is open and fully drawn in its own window: over the page's still with Blur and Both (backgrounds 2 and
/// 3), over the live page with Off and Dim.
fn quick_shown(s: &Value) -> bool {
    let q = &s["quick"];
    let blur = q["backdrop"].as_i64().unwrap_or(0) >= 2;
    let phase = if blur { "still" } else { "live" };
    q["state"] == "open"
        && q["drawn"] == true
        && s["overlay"]["phase"] == phase
        && q["shown"].as_f64().unwrap_or(0.0) >= 0.999
}

/// How many times the page's view was hidden behind a still in this run.
fn hides(s: &Value) -> usize {
    s["overlay"]["hides"].as_array().map_or(0, Vec::len)
}

/// Takes the bar window's shot `name` (its own window, with its alpha) until `done` holds for its state.
pub(crate) fn quick_shot_until(
    ctx: &Ctx,
    run: &mut Run,
    name: &str,
    done: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let path = shots_dir(ctx, run)?.join(format!("{name}.png"));
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    loop {
        let s = run.cmd(json!({"do": "quick-snapshot", "path": want}))?;
        check(
            s["snapshot"]["error"].is_null() && s["snapshot"]["path"] == want.as_str(),
            &format!("the bar's shot {name} written ({})", s["snapshot"]),
            &s,
        )?;
        if done(&s) {
            return Ok(s);
        }
        if t0.elapsed() > SETTLE {
            return Err(format!(
                "the bar's shot {name} did not show what it should within {SETTLE:?}: {}",
                s["quick"]
            ));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

pub(crate) fn quick_closed(s: &Value) -> bool {
    s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "live"
}

pub(crate) fn card_title(s: &Value) -> String {
    s["quick"]["card"]["title"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The texts the bar wrote into the terminal, oldest first.
pub(crate) fn sent(s: &Value) -> Vec<String> {
    s["quick"]["sent"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| t.as_str().unwrap_or_default().to_string())
        .collect()
}

/// A state written now: a harmless command (the look panel stays off) is answered with the state written right
/// after it, so a hidden terminal's screen in it is read from the emulator at that moment.
pub(crate) fn fresh_state(run: &mut Run) -> Result<Value, String> {
    run.cmd(json!({"do": "face-look", "on": false}))
}

/// The terminal's one tab.
fn tab(s: &Value) -> &Value {
    &s["term"]["panel"]["tabs"][0]
}

/// The glow's alpha at the pill's edge for a page of colour `c` (Max's pick, 2026-12-11; `quick_glow::edge_alpha`).
fn glow_rule(c: [f64; 3]) -> f64 {
    let lin = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
    0.16 + 0.22 * (1.6 * l).min(1.0)
}

/// The glow's page colour read is `c` (within 2 of 255 a channel) and no longer easing.
fn glow_read(s: &Value, c: [f64; 3]) -> bool {
    let g = &s["quick"]["window"]["glow"];
    let t = &g["target"];
    g["reads"].as_u64().unwrap_or(0) >= 1
        && g["easing"] == false
        && (0..3).all(|i| t[i].as_f64().is_some_and(|v| (v - c[i]).abs() <= 2.0))
}

/// Opens and closes the bar once: pages are read ahead only from the bar's first open of a run.
pub(crate) fn use_bar_once(run: &mut Run) -> Result<(), String> {
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    // On the screen, not only on its way: until then the main window has the keys.
    run.wait_for("the bar's first open", WAIT, |s| {
        s["quick"]["state"] == "open" && s["quick"]["window"]["shown"] == true
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed again", WAIT, |s| {
        s["quick"]["state"] == "closed"
    })?;
    Ok(())
}

/// `quick-glow`: the bar's glow ("Rainbow echo", Max's pick of 2026-12-11) over a dark page (#121212), a light one
/// (#f4f4f4) and a coloured one (#14857a, three screens tall, #f4f4f4 below). Each time the page's colour under the
/// bar is read (DevTools: the page's own picture, that stretch cut from it) ahead, while the bar is closed, so the bar opens
/// with it; it is read again once open, and its strength is Max's
/// rule (0.16 + 0.22 * min(1, 1.6 * L)). Blended as a plain screen blends and as an HDR screen blends (forced, as
/// the e2e's screen may be either), the glow just under the pill looks as strong as that rule says, and it fades out
/// inside the window. Scrolled to the coloured page's foot with the bar open, the colour is read again and eases to
/// the light one. Shots: `glow-<page>-<blend>.png` (the bar's window with its alpha) and `glow-<page>-<blend>-seen.png`
/// (as the screen shows it over the page).
pub fn glow(ctx: &Ctx) -> Result<(), String> {
    let pages: [(&str, &str, [f64; 3], &str); 3] = [
        ("dark", "121212", [18.0, 18.0, 18.0], ""),
        ("light", "f4f4f4", [244.0, 244.0, 244.0], ""),
        ("colour", "14857a", [20.0, 133.0, 122.0], "&bg2=f4f4f4"),
    ];
    let mut run = Run::start(ctx, &format!("{}/tone?bg=333333", ctx.base))?;
    let dir = shots_dir(ctx, &run)?;
    run.wait_for(
        "the bar's window made ahead",
        Duration::from_secs(45),
        |s| s["quick"]["window"]["styled"] == true,
    )?;
    // Audit 2026-12-13, 8: with the bar never opened, a loaded page in front is not captured.
    run.wait_for("the first page", Duration::from_secs(45), |s| {
        front_title(s, &format!("{TONE_TITLE} 333333"))
    })?;
    std::thread::sleep(Duration::from_millis(1500));
    let s = fresh_state(&mut run)?;
    check(
        s["quick"]["window"]["glow"]["reads"] == 0 && s["quick"]["window"]["glow_ahead"] == false,
        &format!(
            "no page is read before the bar's first open ({})",
            s["quick"]["window"]["glow"]
        ),
        &s,
    )?;
    use_bar_once(&mut run)?;
    for (name, bg, c, more) in &pages {
        let title = format!("{TONE_TITLE} {bg}");
        run.cmd(json!({"do": "address", "text": typed(ctx, &format!("/tone?bg={bg}{more}"))}))?;
        run.wait_for(&format!("the {name} page"), Duration::from_secs(45), |s| {
            front_title(s, &title)
        })?;
        // Read ahead while the bar is closed, once the page has loaded.
        let s = run.wait_for(&format!("the {name} page's colour read ahead"), WAIT, |s| {
            s["quick"]["window"]["glow_ahead"] == true
        })?;
        println!(
            "  {name}: read ahead (a read takes {} ms)",
            s["quick"]["window"]["glow"]["last_ms"]
        );
        let builds_ahead = s["quick"]["window"]["glow_builds"].as_u64();
        let t0 = Instant::now();
        open_bar(ctx, &mut run, &format!("glow-{name}-open"))?;
        let s = run.wait_for(&format!("the {name} page's colour read"), WAIT, |s| {
            glow_read(s, *c)
        })?;
        let g = &s["quick"]["window"]["glow"];
        println!(
            "  {name}: read again {} ms after the open (one read takes {} ms; the runner saw it after {} ms)",
            g["first_ms"],
            g["last_ms"],
            t0.elapsed().as_millis()
        );
        check(
            g["strength"] == 1.0 && g["known_at_open"] == true,
            &format!("the glow opened with its page's colour, read ahead ({g})"),
            &s,
        )?;
        // The colour table was made when the read ahead came, so the open's frames did not make it again.
        let builds_open = s["quick"]["window"]["glow_builds"].as_u64();
        println!(
            "  {name}: the colour table made {builds_ahead:?} times by the read ahead, {builds_open:?} after the \
             open; the screen's blend read in {} ms on a worker",
            g["blend_check_ms"]
        );
        check(
            builds_ahead.is_some() && builds_open == builds_ahead,
            &format!(
                "the open's frames found the glow's colour table ready (made {builds_ahead:?} times at the read \
                 ahead, {builds_open:?} after the open; the screen's blend read in {} ms)",
                g["blend_check_ms"]
            ),
            &s,
        )?;
        let rule = glow_rule(*c);
        let edge = s["quick"]["window"]["glow"]["edge_alpha"]
            .as_f64()
            .unwrap_or(0.0);
        check(
            (edge - rule).abs() < 0.002,
            &format!(
                "the glow's strength on the {name} page is Max's rule ({edge}, the rule {rule})"
            ),
            &s,
        )?;
        for blend in ["srgb", "linear"] {
            run.cmd(json!({"do": "quick-blend", "blend": blend}))?;
            let path = dir.join(format!("glow-{name}-{blend}.png"));
            let seen = dir.join(format!("glow-{name}-{blend}-seen.png"));
            let s = run.cmd(json!({
                "do": "quick-snapshot",
                "path": path.to_string_lossy(),
                "seen": seen.to_string_lossy(),
            }))?;
            let shot = &s["snapshot"];
            let looks = shot["seen"]["looks_alpha"].as_f64().unwrap_or(-1.0);
            let design = shot["seen"]["design_alpha"].as_f64().unwrap_or(0.0);
            check(
                shot["error"].is_null()
                    && shot["seen_error"].is_null()
                    && shot["edge_alpha"] == 0
                    && shot["pill_alpha"] == 255
                    && (design - rule).abs() < 0.002
                    && (looks - design).abs() <= 0.02,
                &format!(
                    "on the {name} page, blended in {blend}, the glow under the pill looks {looks:.3} strong, the \
                     design {design:.3}, and fades out inside the window ({shot})"
                ),
                &s,
            )?;
        }
        run.cmd(json!({"do": "quick-blend"}))?;
        if !more.is_empty() {
            let s = run.wait_for("the blend as Windows says again", WAIT, |s| {
                s["quick"]["window"]["glow"]["blend_forced"] == false
            })?;
            let before = s["quick"]["window"]["glow_builds"].as_u64().unwrap_or(0);
            // The bar stays open; the page scrolls to its foot (#f4f4f4): the colour is read again and eases in.
            run.script(false, "window.scrollTo(0, document.body.scrollHeight); 1")?;
            run.wait_for("the colour read again after the scroll", WAIT, |s| {
                glow_read(s, [244.0, 244.0, 244.0])
            })?;
            let s = run.wait_for("the new colour eased in", WAIT, |s| {
                s["quick"]["window"]["glow"]["easing"] == false
            })?;
            check(
                s["quick"]["state"] == "open",
                "the bar stayed open through the scroll",
                &s,
            )?;
            // The table is made once for the new colour, not in each frame of the 200 ms ease.
            let after = s["quick"]["window"]["glow_builds"].as_u64().unwrap_or(0);
            check(
                after.saturating_sub(before) <= 2,
                &format!(
                    "the glow's colour table was made {} times for the scroll's new colour",
                    after.saturating_sub(before)
                ),
                &s,
            )?;
        }
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        run.wait_for(
            &format!("the bar closed on the {name} page"),
            WAIT,
            quick_closed,
        )?;
    }
    Ok(())
}

/// The quick message bar's backgrounds, as the settings card numbers them.
const MODES: [&str; 4] = ["off", "dim", "blur", "both"];

/// Opens the bar through the window's own key path and waits until it is drawn whole (shot `name`).
pub(crate) fn open_bar(ctx: &Ctx, run: &mut Run, name: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    quick_shot_until(ctx, run, name, quick_shown)
}

/// Frames of the open ("Slit", Max's pick of 2026-12-12), drawn by the app with the open's look held that far in
/// (`quick-open-<t>.png`, and as the screen shows them over the page, `quick-open-<t>-seen.png`): a thin rainbow line
/// 3 px tall that draws out to the pill's width and then opens up to its height, with no dot and no glow until half
/// way, then the whole pill.
fn open_frames(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    let dir = shots_dir(ctx, run)?;
    let mut widths = Vec::new();
    for (t, name) in [
        (0.1, "010"),
        (0.3, "030"),
        (0.5, "050"),
        (0.75, "075"),
        (1.0, "100"),
    ] {
        let path = dir.join(format!("quick-open-{name}.png"));
        let seen = dir.join(format!("quick-open-{name}-seen.png"));
        let s = run.cmd(json!({
            "do": "quick-snapshot",
            "path": path.to_string_lossy(),
            "seen": seen.to_string_lossy(),
            "at": t,
        }))?;
        let shot = &s["snapshot"];
        let b = &shot["box"];
        let (w, h) = (b[2].as_f64().unwrap_or(0.0), b[3].as_f64().unwrap_or(0.0));
        let glow = shot["glow_o"].as_f64().unwrap_or(-1.0);
        println!("  the open at {t}: the pill {w:.1} by {h:.1}, glow {glow:.2}");
        check(
            shot["error"].is_null() && shot["at"].as_f64().is_some_and(|a| (a - t).abs() < 1e-3),
            &format!("the open's frame at {t} drawn ({shot})"),
            &s,
        )?;
        let want = if t < 0.38 {
            h <= 4.0 && glow == 0.0
        } else if t < 1.0 {
            h > 3.0 && h < 52.0
        } else {
            (h - 52.0).abs() < 1.0 && (glow - 1.0).abs() < 1e-3
        };
        check(
            want,
            &format!(
                "at {t} the pill is a 3 px line before 38 %, opening after, whole at the end ({shot})"
            ),
            &s,
        )?;
        widths.push(w);
    }
    check(
        widths.windows(2).all(|p| p[1] >= p[0]) && widths[0] > 52.0,
        &format!("the line draws out wider and wider ({widths:?})"),
        &json!({}),
    )?;
    Ok(())
}

/// `quick-bar`: Ctrl+Space through the window's own key path opens the quick message bar in its own window, with its
/// field holding the keys, in each of its four backgrounds (picked on the settings card; shots of the bar's window
/// `quick-bar-off.png`, `-dim`, `-blur`, `-both`). Off and Dim open over the live page: no still is asked for, the
/// view never hides, and the bar's first frame goes to the screen in the key's own turn; Dim shows its dim window.
/// Blur and Both make one blurred still under the bar. The window's pixels carry their alpha (its corner is
/// see-through, the pill is not), and the open is "Slit": a thin rainbow line that draws out and opens up to the pill
/// (its frames held at 10, 30, 50, 75 and 100 %, `quick-open-*.png`). Its
/// key toggles it: pressed in the bar's own window (Slint's key path) and as the key from Windows (`WM_HOTKEY`), it
/// closes the bar. Shift+Enter makes new lines and the pill grows to 4 lines at most (`quick-bar-lines.png`). Escape
/// and a click outside it close it and send nothing, and the page is live again. With no session and no stand-in to
/// start (the e2e never starts a real tool), a send shows the "not running" card and writes nothing. The terminal
/// panel stays closed throughout. Each open's times are printed. Only the pill takes the pointer (the window's
/// shape; nothing once it goes), its hidden window has the main window's scale, and a resize while it is open places
/// it again.
pub fn bar(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/nav-1", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            json!({"overlay_backdrop": {"search": "dim", "quick": "off"}}).to_string(),
        )
    })?;
    let s = run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check_park(&s)?;
    // The bar's window is made ahead, out of sight, under a second after the start: the opens below are the usual
    // ones (a key in that first second shows the bar once the window is ready).
    let s = run.wait_for("the bar's window made ahead", WAIT, |s| {
        s["quick"]["window"]["styled"] == true
    })?;
    check(
        s["quick"]["window"]["shown"] == false
            && s["quick"]["window"]["presents"] == 1
            && s["quick"]["window"]["born_hooked"] == 1,
        &format!(
            "made ahead hidden by the attributes hook (once), its first frame drawn out of sight ({})",
            s["quick"]["window"]
        ),
        &s,
    )?;
    // Its hidden window went to the page area with the main window: it has the main window's scale (both are on one
    // monitor here; a move to a monitor with another scale is not tested headless).
    check(
        s["quick"]["window"]["scale_match"] == true,
        &format!(
            "the bar's window has the main window's scale ({} and {})",
            s["quick"]["window"]["scale"], s["quick"]["window"]["main_scale"]
        ),
        &s,
    )?;
    for (i, mode) in MODES.iter().enumerate() {
        let s = run.cmd(json!({"do": "backdrop", "row": "quick", "index": i}))?;
        check(
            s["settings"]["backdrop"]["quick"] == i && s["settings"]["backdrop"]["note"] == "",
            &format!("{mode} is picked ({})", s["settings"]["backdrop"]),
            &s,
        )?;
        let before = made(&s);
        let hid_before = hides(&s);
        let blur = i >= 2;
        run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
        run.wait_for(&format!("the quick bar open ({mode})"), WAIT, |s| {
            s["quick"]["state"] == "open"
                && (!blur || (s["overlay"]["phase"] == "still" && made(s) == before + 1))
        })?;
        let shot = quick_shot_until(ctx, &mut run, &format!("quick-bar-{mode}"), quick_shown)?;
        check(
            shot["snapshot"]["corner_alpha"] == 0
                && shot["snapshot"]["pill_alpha"] == 255
                && shot["snapshot"]["edge_alpha"] == 0,
            &format!(
                "the window's pixels carry their alpha: a see-through corner, an opaque pill, a glow that fades out \
                 before the window's foot and sides ({})",
                shot["snapshot"]
            ),
            &shot,
        )?;
        let s = run.wait_for(&format!("the bar's open timed ({mode})"), WAIT, |s| {
            s["quick"]["timing"]["done"] == true
        })?;
        let steps = &s["quick"]["timing"]["steps"];
        println!(
            "  {mode}: the bar's open took {steps} (a frame costs {} ms)",
            s["quick"]["window"]["present_ms"]
        );
        let g = &s["quick"]["window"]["glow"];
        println!(
            "  {mode}: the glow's page colour: {} read(s), {} failed ({}), strength {}",
            g["reads"], g["fails"], g["last_error"], g["strength"]
        );
        // Its first frame went to its window in the key's own turn, and the open's motion ("Slit", 260 ms) played
        // after it.
        let drawn = steps["drawn"].as_u64().unwrap_or(u64::MAX);
        let open = steps["open"].as_u64().unwrap_or(0);
        check(
            drawn <= 30 && steps["shown"].as_u64().is_some_and(|v| v <= 30) && open >= drawn + 150,
            &format!("the first frame at once, then the open's motion ({mode}: {steps})"),
            &s,
        )?;
        check(
            s["quick"]["backdrop"] == i,
            &format!("the bar draws {mode} ({})", s["quick"]["backdrop"]),
            &s,
        )?;
        let w = &s["quick"]["window"];
        check(
            w["window"]["owned"] == true
                && w["window"]["layered"] == true
                && w["window"]["visible"] == true
                && w["window"]["problems"]
                    .as_array()
                    .is_some_and(Vec::is_empty),
            &format!("the bar's window is owned, layered, shown and parked ({w})"),
            &s,
        )?;
        check(
            w["dim_visible"] == (i == 1 || i == 3),
            &format!("the dim window only for Dim and Both ({mode}: {w})"),
            &s,
        )?;
        if blur {
            // The still's cover (and the click guard) came over the page after the bar showed: the bar was raised
            // over them, its picture on top, then its window, then the dim.
            check(
                w["raised_over"] == true,
                &format!("the bar went over the still's cover ({mode}: {w})"),
                &s,
            )?;
        }
        if !blur {
            // Off and Dim: no still was asked for and the view never hid.
            check(
                s["overlay"]["phase"] == "live"
                    && hides(&s) == hid_before
                    && s["quick"]["timing"]["steps"].get("still").is_none(),
                &format!(
                    "opens without a still over the live page ({mode}: phase {}, hides {} then {})",
                    s["overlay"]["phase"],
                    hid_before,
                    hides(&s)
                ),
                &s,
            )?;
        }
        check(
            s["still_blur"]["wanted"] == blur && (blur || made(&s) == before),
            &format!(
                "a blurred still only for Blur and Both ({mode}: {})",
                s["still_blur"]
            ),
            &s,
        )?;
        check(s["quick"]["focused"] == true, "its field has the keys", &s)?;
        check(s["term"]["open"] != true, "the terminal stays closed", &s)?;
        if i == 0 {
            let b = &s["quick"]["box"];
            check(
                (b[3].as_f64().unwrap_or(0.0) - 52.0).abs() < 1.0
                    && b[2].as_f64().unwrap_or(0.0) > 300.0,
                &format!("a one-line pill ({b})"),
                &s,
            )?;
            // Only the pill takes the pointer: the room above a one-line pill (for more lines) and the glow are the
            // page's (the window's shape).
            let hit = &s["quick"]["window"]["hit"];
            check(
                hit["shaped"] == true && hit["above_pill"] == false && hit["in_pill"] == true,
                &format!("the window takes the pointer only on the pill ({hit})"),
                &s,
            )?;
            println!(
                "  Windows' window at a point above the pill is the bar's: {}; at its middle: {}",
                hit["from_point_above_is_bar"], hit["from_point_mid_is_bar"]
            );
            // Windows' own hit test (it looks at parked windows too, seen 2026-12-09): the bar at the pill's middle,
            // not above it.
            check(
                hit["from_point_mid_is_bar"] == true && hit["from_point_above_is_bar"] == false,
                &format!("Windows' hit test finds the bar on the pill only ({hit})"),
                &s,
            )?;
            open_frames(ctx, &mut run)?;
        }
        if *mode == "both" {
            run.cmd(json!({"do": "type-here", "text": "Find this cheaper"}))?;
            for line in ["two", "three", "four", "five"] {
                run.cmd(json!({"do": "chord", "key": "shift+enter"}))?;
                run.cmd(json!({"do": "type-here", "text": line}))?;
            }
            // What is typed reaches the screen: the picture put on it is what Slint draws now.
            let s = quick_shot_until(ctx, &mut run, "quick-bar-lines", |s| {
                s["quick"]["text"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("five"))
                    && s["snapshot"]["on_screen"] == true
            })?;
            let text = s["quick"]["text"].as_str().unwrap_or_default().to_string();
            check(
                text.lines().count() == 5 && s["quick"]["state"] == "open",
                &format!("Shift+Enter made new lines and sent nothing ({text:?})"),
                &s,
            )?;
            let h = s["quick"]["box"][3].as_f64().unwrap_or(0.0);
            check(
                h > 100.0 && h < 115.0,
                &format!("the pill grew to 4 lines and no more ({h})"),
                &s,
            )?;
        }
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        let s = run.wait_for(
            &format!("the bar closed by Escape ({mode})"),
            WAIT,
            quick_closed,
        )?;
        check(sent(&s).is_empty(), "Escape sent nothing", &s)?;
    }
    // Its key toggles it (Max, 2026-12-09: "make sure ctrl space closes the bar as well as opening it"), with Off.
    run.cmd(json!({"do": "backdrop", "row": "quick", "index": 0}))?;
    open_bar(ctx, &mut run, "quick-bar-toggle")?;
    run.cmd(json!({"do": "type-here", "text": "a draft"}))?;
    // Pressed in the bar's own window: Slint's key path, forwarded to the app's chords.
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    let s = run.wait_for("the bar closed by its key", WAIT, quick_closed)?;
    check(
        sent(&s).is_empty()
            && s["quick"]["window"]["shown"] == false
            && s["quick"]["window"]["last_out"] == "cancel",
        &format!(
            "closed by its key, the open played backward, nothing sent, its window hidden ({})",
            s["quick"]["window"]
        ),
        &s,
    )?;
    check(
        s["quick"]["window"]["shape_on"] == false,
        &format!(
            "from its close on, nothing of the bar's window takes the pointer ({})",
            s["quick"]["window"]["hit"]
        ),
        &s,
    )?;
    // Opened again it has the text that was not sent; its key from Windows closes it too.
    let s = open_bar(ctx, &mut run, "quick-bar-toggle-again")?;
    check(
        s["quick"]["text"] == "a draft",
        "it opens with the unsent text",
        &s,
    )?;
    let presses = s["settings"]["quick_key"]["front_presses"]
        .as_u64()
        .unwrap_or(0);
    run.cmd(json!({"do": "front-key"}))?;
    let s = run.wait_for("the bar closed by the key from Windows", WAIT, quick_closed)?;
    check(
        s["settings"]["quick_key"]["front_presses"].as_u64() == Some(presses + 1)
            && sent(&s).is_empty(),
        "the key from Windows closed it",
        &s,
    )?;
    // A press while it goes opens it again (from how far it still was).
    let s = open_bar(ctx, &mut run, "quick-bar-toggle-third")?;
    let reopens = s["quick"]["window"]["reopens"].as_u64().unwrap_or(0);
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    let s = run.wait_for("open again", WAIT, quick_shown)?;
    println!(
        "  a press while it went: reopened {} time(s) from its way out",
        s["quick"]["window"]["reopens"].as_u64().unwrap_or(0) - reopens
    );
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed again", WAIT, quick_closed)?;
    // A click outside the bar (on the page) closes it.
    let s = open_bar(ctx, &mut run, "quick-bar-again")?;
    check(
        s["quick"]["text"] == "a draft",
        "the draft is still there",
        &s,
    )?;
    // It is selected: typing starts a new one.
    run.cmd(json!({"do": "type-here", "text": "not this"}))?;
    run.wait_for("the new text alone", WAIT, |s| {
        s["quick"]["text"] == "not this"
    })?;
    run.cmd(json!({"do": "click-page"}))?;
    let s = run.wait_for("the bar closed by a click outside", WAIT, quick_closed)?;
    check(sent(&s).is_empty(), "a click outside sent nothing", &s)?;
    // No session and no stand-in: the card, nothing written, no terminal made.
    open_bar(ctx, &mut run, "quick-bar-send")?;
    run.cmd(json!({"do": "type-here", "text": "hello"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the not-running card, the page live", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Claude is not running"
    })?;
    check(
        sent(&s).is_empty() && s["term"]["made"] == false && s["term"]["open"] != true,
        "nothing written and no terminal started",
        &s,
    )?;
    check(
        s["card"]["shown"] == true && s["quick"]["card"]["action"] == "Start Claude",
        &format!("the card shows with its button ({})", s["card"]),
        &s,
    )?;
    check_park(&s)?;
    // The window gets smaller while the bar is open: it follows the page area, narrower and in its new middle. The
    // card still shows: the bar opens above it.
    let s = open_bar(ctx, &mut run, "quick-bar-resize")?;
    let w = &s["quick"]["window"];
    check(
        w["z"]["card"].is_null() || w["raised_over"] == true,
        &format!("the bar opened above the card ({})", w["z"]),
        &s,
    )?;
    let (at, size) = (w["at"].clone(), w["size"].clone());
    // A page area 440 logical px wide (the window's size is in device px).
    let scale = s["ui"]["scale"].as_f64().unwrap_or(1.0);
    let side = s["sidebar"]["now"].as_f64().unwrap_or(0.0);
    let (w, h) = (
        ((side + 440.0) * scale).round() as u64,
        (600.0 * scale).round() as u64,
    );
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    let s = run
        .wait_for("the open bar followed the smaller page area", WAIT, |s| {
            let w = &s["quick"]["window"];
            w["shown"] == true
                && w["at"] != at
                && w["size"][0].as_f64().unwrap_or(f64::MAX) < size[0].as_f64().unwrap_or(0.0)
        })
        .map_err(|e| {
            let now = run.state().unwrap_or_default();
            let w = &now["quick"]["window"];
            format!(
                "{}; before: at {at}, size {size}, page {}; after: at {}, size {}, page {}, window {}",
                e.chars().take(80).collect::<String>(),
                s["ui"]["page_rect"],
                w["at"],
                w["size"],
                now["ui"]["page_rect"],
                now["ui"]["window"]
            )
        })?;
    check(
        s["quick"]["state"] == "open" && s["quick"]["window"]["hit"]["in_pill"] == true,
        &format!(
            "still open, its shape on the narrower pill ({})",
            s["quick"]["window"]["hit"]
        ),
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed after the resize", WAIT, quick_closed)?;
    run.quit()
}

/// What the stand-in prints once it runs.
const READY: &str = "stand-in ready";

/// The build under test as an absolute path with forward slashes, for a stand-in's command line.
fn exe_path(ctx: &Ctx) -> String {
    std::path::absolute(&ctx.exe)
        .unwrap_or_else(|_| ctx.exe.clone())
        .to_string_lossy()
        .replace('\\', "/")
}

/// The stand-in for the AI tool in `quick-send`, typed into the panel's shell as its start command. Like Claude Code
/// it is a Node program that reads its input raw from its start, starts the helper's MCP server (the build's own
/// `--helper-mcp`, which tells the app a session runs in this tab and lives as long as the stand-in) and turns
/// bracketed paste on; it says it is ready 2 s later (the tool starting), then prints each line it reads (up to a CR)
/// as `got <n>: <line>`, the escape character shown as `^[`, so the paste's marks show. Its marks are built from two
/// halves, so the echoed command never reads as them. Node is on the CI's Windows image; [`send`] says so when it is
/// missing.
pub(crate) fn lines(ctx: &Ctx) -> String {
    format!(
        "node -e \"process.stdin.setRawMode(true); let n = 0, b = ''; \
    globalThis.mcp = require('child_process').spawn('{}', ['--helper-mcp'], {{ stdio: ['pipe', 'ignore', 'ignore'] }}); \
    process.stdin.on('data', d => {{ for (const c of d.toString()) {{ if (c === '\\r') {{ n++; \
    console.log('go' + 't ' + n + ': ' + b.split(String.fromCharCode(27)).join('^[')); b = ''; }} else {{ b += c; }} }} }}); \
    process.stdout.write(String.fromCharCode(27) + '[?2004h'); setTimeout(() => console.log('stand' + '-in ready'), 2000);\"",
        exe_path(ctx)
    )
}

/// The stand-in in `quick-card`: the helper's MCP server started (see [`lines`]), bracketed paste on at once, then
/// each key it reads as `key <code>`.
fn keys(ctx: &Ctx) -> String {
    format!(
        "$i = [Diagnostics.ProcessStartInfo]::new('{}', '--helper-mcp'); $i.UseShellExecute = $false; \
    $i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.CreateNoWindow = $true; \
    $mcp = [Diagnostics.Process]::Start($i); \
    $e = [char]27; [Console]::Write($e + '[?2004h'); 'stand' + '-in ready'; \
    while ($true) {{ $k = [Console]::ReadKey($true); 'ke' + 'y ' + [int]$k.KeyChar }}",
        exe_path(ctx)
    )
}

/// A stand-in that is no AI tool: it turns bracketed paste on (as bash, zsh, fish and Python's prompt do) and goes
/// back to the shell's prompt, with no helper session.
const UNLINKED: &str = "[Console]::Write([char]27 + '[?2004h'); 'stand' + '-in ready'";

/// The row the line-reading stand-in printed for its `n`th line.
pub(crate) fn got(s: &Value, n: usize) -> Option<String> {
    let mark = format!("got {n}: ");
    crate::term::screen(s)
        .into_iter()
        .find(|r| r.trim_start().starts_with(&mark))
}

/// Waits until the stand-in printed its `n`th line holding `text`, checks that the line is the text as one bracketed
/// paste and nothing else (the Enter came after the paste's end mark: one submit), and gives that row.
fn wait_got(run: &mut Run, n: usize, text: &str) -> Result<(Value, String), String> {
    let s = run
        .wait_for(&format!("the stand-in's line {n}: {text}"), WAIT, |s| {
            got(s, n).is_some_and(|r| r.contains(text))
        })
        .map_err(|e| {
            let last = run
                .state()
                .map(|s| crate::term::screen(&s))
                .unwrap_or_default();
            format!("{e}\n  screen: {last:#?}")
        })?;
    let row = got(&s, n).unwrap_or_default();
    check(
        row.trim() == format!("got {n}: ^[[200~{text}^[[201~"),
        &format!("the stand-in read the text alone as line {n} ({row:?})"),
        &s,
    )?;
    Ok((s, row))
}

/// `quick-send`: new terminal tabs are set (after the launch, so nothing starts in the background) to start a
/// stand-in for the AI tool (see [`lines`]). The first send finds no session: the terminal starts hidden with the
/// stand-in, the text is held ("Queued" under the dot) and goes once the stand-in's helper session runs and it turned
/// bracketed paste on; it reaches the stand-in as one line holding only the text (one paste, then Enter apart). A
/// second text goes at once (the pinch, shot `quick-send-pinch.png`). The panel stays closed and the page live. Then,
/// in a fresh profile with a bare shell (no bracketed paste), a send writes nothing and shows the "not running" card;
/// its "Start Claude" starts nothing under the e2e (no stand-in set), so the card comes again and the shell still got
/// nothing. Last, a shell prompt with bracketed paste on but no helper session (bash's case) gets nothing either.
pub fn send(ctx: &Ctx) -> Result<(), String> {
    const FIRST: &str = "find a usb-c cable under 200 kr";
    const SECOND: &str = "and one that is 2 m long";
    let node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !node {
        return Err("quick-send's stand-in for the AI tool needs Node on PATH".to_string());
    }
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    // New tabs start the stand-in from now on.
    let s = run.cmd(json!({"do": "term-start", "command": lines(ctx)}))?;
    check(
        s["term"]["made"] == false,
        "no session before the first send",
        &s,
    )?;
    check_park(&s)?;
    let s = open_bar(ctx, &mut run, "quick-send-open")?;
    check(s["term"]["open"] != true, "the terminal stays closed", &s)?;
    run.cmd(json!({"do": "type-here", "text": FIRST}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    // No session: one starts hidden, and the text waits for it ("Queued" under the dot).
    let s = run.wait_for("the session started and the text held", WAIT, |s| {
        s["quick"]["held"] == FIRST && s["term"]["made"] == true && s["quick"]["label"] == "Queued"
    })?;
    check(
        s["quick"]["label"] == "Queued" && sent(&s).is_empty() && tab(&s)["loading"].is_string(),
        &format!(
            "held while the stand-in starts, Queued ({}, {})",
            s["quick"]["label"],
            tab(&s)
        ),
        &s,
    )?;
    check(s["term"]["open"] != true, "the panel stays closed", &s)?;
    let (s, row) = wait_got(&mut run, 1, FIRST)?;
    println!("  the stand-in read: {row:?}");
    check(
        got(&s, 2).is_none() && sent(&s) == [FIRST],
        "one text, one line",
        &s,
    )?;
    check(
        tab(&s)["live"] == true,
        &format!(
            "the stand-in's helper session runs in the tab ({})",
            tab(&s)
        ),
        &s,
    )?;
    check(
        s["quick"]["held"].is_null() && s["term"]["open"] != true && quick_closed(&s),
        "sent with the panel closed and the page live",
        &s,
    )?;
    // Ready now: the next text goes at once, with the pinch to a dot.
    open_bar(ctx, &mut run, "quick-send-ready")?;
    run.cmd(json!({"do": "type-here", "text": SECOND}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = quick_shot_until(ctx, &mut run, "quick-send-pinch", |s| {
        s["quick"]["sent_motion"] == true
    })?;
    check(
        s["quick"]["held"].is_null() && sent(&s).iter().any(|t| t == SECOND),
        "written at once",
        &s,
    )?;
    let (s, row) = wait_got(&mut run, 2, SECOND)?;
    println!("  the stand-in read: {row:?}");
    check(got(&s, 3).is_none(), "one line again", &s)?;
    let s = run.wait_for("the bar gone, the page live", WAIT, quick_closed)?;
    check(
        s["term"]["open"] != true && s["card"]["shown"] != true,
        "the panel stayed closed and no card came",
        &s,
    )?;
    check_park(&s)?;
    send_dot(ctx, &mut run)?;
    run.quit()?;
    bare_shell(ctx)?;
    unlinked_shell(ctx)
}

/// The send dot's part of the e2e state.
fn dot(s: &Value) -> &Value {
    &s["quick"]["dot"]
}

/// The send dot came for a send and waits: on the screen (frames put), click-through and never activated.
fn dot_waits(s: &Value) -> bool {
    let d = dot(s);
    d["phase"] == "waiting" && d["shown"] == true && d["frames"].as_u64().unwrap_or(0) > 0
}

/// The send dot went, for `why`, and its window is hidden.
fn dot_gone(s: &Value, why: &str) -> bool {
    let d = dot(s);
    d["phase"] == "idle" && d["ended"] == why && d["shown"] == false
}

/// Opens the bar, sends `text` as the stand-in's line `n` and waits for the send dot.
fn send_for_dot(ctx: &Ctx, run: &mut Run, n: usize, text: &str) -> Result<Value, String> {
    send_for_dot_as(ctx, run, n, text, true)
}

/// [`send_for_dot`], the dot `armed` (it takes the turn's events) or not (its text was queued behind a turn).
fn send_for_dot_as(
    ctx: &Ctx,
    run: &mut Run,
    n: usize,
    text: &str,
    armed: bool,
) -> Result<Value, String> {
    open_bar(ctx, run, &format!("quick-send-dot-{n}"))?;
    run.cmd(json!({"do": "type-here", "text": text}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    wait_got(run, n, text)?;
    let s = run.wait_for(&format!("the send dot after line {n}"), WAIT, dot_waits)?;
    check(
        dot(&s)["armed"] == armed && dot(&s)["pointer_through"] == true,
        &format!(
            "the dot takes this turn's events ({armed}) and lets the pointer through ({})",
            dot(&s)
        ),
        &s,
    )?;
    Ok(s)
}

/// A helper request through the helper's whole path (the e2e's `card` command).
pub(crate) fn helper(run: &mut Run, method: &str, params: Value) -> Result<Value, String> {
    run.cmd(json!({"do": "card", "method": method, "params": params}))
}

/// `quick-send`'s send dot (Max's pick of 2026-12-09, docs/quick-message.md 2.2 "After the send"): after the second
/// send's pinch the dot waits, click-through and never activated, in the bar's middle; a look at the tab list alone
/// leaves it waiting (PR 37: no action on a page); Claude's first browser action (a `page_text` request through the
/// helper's path) bursts it into the glow. A third send's dot goes to the reply card's
/// corner when `show_card` comes. With a short wait a fourth send's dot fades by itself; a fifth fades when the turn
/// ends with no card; a sixth goes at once when the bar opens again.
fn send_dot(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    // The second send's dot.
    let s = run.wait_for("the send dot after the second send", WAIT, dot_waits)?;
    let bar = &s["quick"]["window"];
    println!("  the send dot: {} (bar window {})", dot(&s), bar["at"]);
    check(
        dot(&s)["pointer_through"] == true && dot(&s)["armed"] == true,
        &format!("the dot is click-through and armed ({})", dot(&s)),
        &s,
    )?;
    check(
        dot(&s)["seen"]
            .as_array()
            .is_some_and(|a| a.first().is_some_and(|p| p == "waiting")),
        &format!("it waits from its start ({})", dot(&s)["seen"]),
        &s,
    )?;
    // PR 37: a look at the tab list touches no page, so the dot still waits.
    let s = run.cmd(json!({"do": "card", "method": "tabs", "params": {}}))?;
    check(
        dot(&s)["phase"] == "waiting" && dot(&s)["ended"].is_null(),
        &format!("a list of the tabs leaves it waiting ({})", dot(&s)),
        &s,
    )?;
    // Claude's first browser action: it bursts into the glow and goes.
    let s = run.cmd(json!({"do": "card", "method": "page_text", "params": {}}))?;
    check(
        dot(&s)["ended"] == "work" && dot(&s)["phase"] != "waiting",
        &format!("the first action ends its wait ({})", dot(&s)),
        &s,
    )?;
    let s = run.wait_for("the dot gone into the glow", WAIT, |s| dot_gone(s, "work"))?;
    println!(
        "  the dot's costliest frame (the burst): {} ms",
        dot(&s)["frame_ms_max"]
    );
    check(
        dot(&s)["seen"]
            .as_array()
            .is_some_and(|a| a.iter().any(|p| p == "burst")),
        &format!("it burst out ({})", dot(&s)["seen"]),
        &s,
    )?;
    // A reply card: the dot goes to its bottom-left corner as the card comes.
    send_for_dot(ctx, run, 3, "which one is cheapest")?;
    let s = run.cmd(json!({"do": "card", "method": "card", "params": {
        "mood": "happy", "title": "The cheapest", "verdict": "The 1 m one at 99 kr."
    }}))?;
    check(
        dot(&s)["phase"] == "to_card" && s["card"]["shown"] == true,
        &format!(
            "the dot goes to the card ({}, card {})",
            dot(&s),
            s["card"]["shown"]
        ),
        &s,
    )?;
    let to = &dot(&s)["to"];
    let placed = &s["card"]["box"];
    // The order of the windows is printed only: the e2e parks the card and never has the foreground, so the dot's
    // raise (only while one of the app's windows is in front) does not run here.
    println!(
        "  the dot goes to {to} (the card's box {placed}; above the card: {})",
        dot(&s)["above_card"]
    );
    if let (Some(t), Some(b)) = (to.as_array(), placed.as_array()) {
        let (tx, ty) = (num(&t[0]), num(&t[1]));
        let (bx, by, bw, bh) = (num(&b[0]), num(&b[1]), num(&b[2]), num(&b[3]));
        check(
            tx > bx && tx < bx + bw / 2.0 && ty > by + bh / 2.0 && ty < by + bh,
            "its target is in the card's bottom-left corner",
            &s,
        )?;
    }
    run.wait_for("the dot gone into the card", WAIT, |s| dot_gone(s, "card"))?;
    // Nothing comes: with a short wait the dot fades by itself.
    run.cmd(json!({"do": "quick-dot-wait", "ms": 1500}))?;
    let t0 = Instant::now();
    send_for_dot(ctx, run, 4, "anything in stock")?;
    let s = run.wait_for("the dot faded after its wait", WAIT, |s| {
        dot_gone(s, "timeout")
    })?;
    check(
        t0.elapsed() >= Duration::from_millis(1500)
            && dot(&s)["seen"]
                .as_array()
                .is_some_and(|a| a.iter().any(|p| p == "fade")),
        &format!(
            "it waited, then faded ({:?}, {})",
            t0.elapsed(),
            dot(&s)["seen"]
        ),
        &s,
    )?;
    run.cmd(json!({"do": "quick-dot-wait", "ms": 60000}))?;
    // The turn ends with no card (not a turn from the bar's prompt hook here): the dot fades.
    send_for_dot(ctx, run, 5, "thanks")?;
    run.cmd(json!({"do": "card", "method": "stop", "params": {}}))?;
    run.wait_for("the dot faded at the turn's end", WAIT, |s| {
        dot_gone(s, "turn")
    })?;
    // The bar opens again while a dot waits: the dot goes at once.
    send_for_dot(ctx, run, 6, "one more")?;
    let s = open_bar(ctx, run, "quick-send-dot-reopen")?;
    check(
        dot_gone(&s, "reopen"),
        &format!("the dot went as the bar opened ({})", dot(&s)),
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed", WAIT, quick_closed)?;
    send_dot_more(ctx, run)
}

/// `quick-send`'s send dot, the rest (review of PR 52): quiet requests do not end the wait and an idle notice does;
/// an ending that comes while the pinch still hands over is played as soon as the dot is there; a text queued behind
/// a turn takes none of that turn's events and is armed by its own prompt hook; without animation effects the dot is
/// still (drawn once) and goes at once.
fn send_dot_more(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    // The hook's and the card's own requests are quiet: the dot still waits. Claude idle ends the turn: it fades.
    send_for_dot(ctx, run, 7, "is the 2 m one in stock")?;
    helper(run, "hello", json!({}))?;
    helper(run, "page", json!({}))?;
    let s = helper(run, "notice", json!({"kind": "auth_success"}))?;
    check(
        dot(&s)["phase"] == "waiting",
        &format!("quiet requests leave it waiting ({})", dot(&s)),
        &s,
    )?;
    helper(run, "notice", json!({"kind": "idle_prompt"}))?;
    run.wait_for("the dot faded as Claude went idle", WAIT, |s| {
        dot_gone(s, "turn")
    })?;
    // The first action comes while the pinch still hands over: the dot comes and bursts at once, it does not wait.
    let dots = fresh_state(run)?["quick"]["dot"]["dots"]
        .as_u64()
        .unwrap_or(0);
    open_bar(ctx, run, "quick-send-dot-8")?;
    run.cmd(json!({"do": "type-here", "text": "and a 3 m one"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = helper(run, "page_text", json!({}))?;
    println!(
        "  an action during the hand-over: pending {}",
        dot(&s)["pending"]
    );
    let t0 = Instant::now();
    let s = run.wait_for("the early action's dot gone", WAIT, |s| {
        dot_gone(s, "work") && dot(s)["dots"].as_u64().unwrap_or(0) > dots
    })?;
    check(
        t0.elapsed() < Duration::from_secs(5),
        &format!("it did not wait ({:?}, {})", t0.elapsed(), dot(&s)),
        &s,
    )?;
    wait_got(run, 8, "and a 3 m one")?;
    // A text queued behind another turn: that turn's action and end are not its own; its own prompt arms it.
    helper(
        run,
        "page",
        json!({"turn": "start", "prompt": "somethingtypedintheterminal"}),
    )?;
    const QUEUED: &str = "after that, the cheapest one";
    send_for_dot_as(ctx, run, 9, QUEUED, false)?;
    helper(run, "page_text", json!({}))?;
    let s = helper(run, "turn", json!({"phase": "stop", "again": true}))?;
    check(
        dot(&s)["phase"] == "waiting" && dot(&s)["armed"] == false,
        &format!("the turn before it did not end it ({})", dot(&s)),
        &s,
    )?;
    // The hook sends the prompt's key: its text with no white space (`helper::prompt_key`).
    let key: String = QUEUED.split_whitespace().collect();
    let s = helper(run, "page", json!({"turn": "start", "prompt": key}))?;
    check(
        dot(&s)["phase"] == "waiting" && dot(&s)["armed"] == true,
        &format!("its own turn armed it ({})", dot(&s)),
        &s,
    )?;
    helper(run, "page_text", json!({}))?;
    run.wait_for("the queued text's dot gone into the glow", WAIT, |s| {
        dot_gone(s, "work")
    })?;
    helper(run, "turn", json!({"phase": "stop", "again": true}))?;
    // No animation effects: a still dot, drawn once, that goes at once.
    run.cmd(json!({"do": "motion-reduce", "on": true}))?;
    let s = send_for_dot(ctx, run, 10, "no motion please")?;
    let frames = dot(&s)["frames"].as_u64().unwrap_or(0);
    std::thread::sleep(Duration::from_millis(500));
    let s = fresh_state(run)?;
    check(
        dot(&s)["phase"] == "waiting" && dot(&s)["frames"].as_u64() == Some(frames),
        &format!("a still dot is not drawn again ({frames}, {})", dot(&s)),
        &s,
    )?;
    let s = helper(run, "page_text", json!({}))?;
    run.cmd(json!({"do": "motion-reduce", "on": false}))?;
    check(
        dot_gone(&s, "work")
            && !dot(&s)["seen"]
                .as_array()
                .is_some_and(|a| a.iter().any(|p| p == "burst")),
        &format!("it went at once, no burst ({})", dot(&s)),
        &s,
    )?;
    Ok(())
}

/// `quick-send`'s last part (review of PR 36): bash (readline 8.1+), zsh, fish and Python's prompt turn bracketed
/// paste on too, so it is no proof that Claude runs. A shell whose start command turned it on and went back to the
/// prompt, with no helper session, gets nothing: the "not connected" card, whose button only opens the terminal.
fn unlinked_shell(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    run.cmd(json!({"do": "term-start", "command": UNLINKED, "hidden": true}))?;
    let s = run.wait_for(
        "the prompt back, bracketed paste on",
        Duration::from_secs(90),
        |s| {
            tab(s)["bracketed"] == true
                && tab(s)["loading"].is_null()
                && crate::term::has_row(s, READY)
        },
    )?;
    check(
        tab(&s)["live"] == false && s["term"]["open"] != true,
        &format!("no helper session, the panel hidden ({})", tab(&s)),
        &s,
    )?;
    open_bar(ctx, &mut run, "quick-send-unlinked")?;
    run.cmd(json!({"do": "type-here", "text": "echo fb-quick-unlinked"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the not-connected card", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Claude is not connected"
    })?;
    check(
        sent(&s).is_empty() && s["quick"]["held"].is_null(),
        "nothing written, nothing held",
        &s,
    )?;
    check(
        s["quick"]["card"]["action"] == "Open terminal",
        &format!("its button opens the terminal ({})", s["quick"]["card"]),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(600));
    // A command's answer is a state written now, its screen read from the emulator (not the panel's last tick).
    let s = fresh_state(&mut run)?;
    check(
        !crate::term::screen(&s)
            .iter()
            .any(|r| r.contains("fb-quick-unlinked")),
        "the text never reached the shell",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `quick-send`'s second half: a bare shell prompt has no bracketed paste, so a send writes nothing there.
fn bare_shell(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    run.key("ctrl+`")?;
    let s = run.wait_for("the shell's prompt", Duration::from_secs(90), |s| {
        crate::term::shell_ready(s)
    })?;
    check(
        tab(&s)["bracketed"] == false,
        &format!(
            "a bare shell prompt has no bracketed paste ({})",
            tab(&s)["bracketed"]
        ),
        &s,
    )?;
    check(
        tab(&s)["shell_child"] == false,
        "a bare prompt runs no program, so the card's button may type into it",
        &s,
    )?;
    run.key("ctrl+`")?;
    run.wait_for("the panel hidden", WAIT, |s| s["term"]["open"] == false)?;
    open_bar(ctx, &mut run, "quick-send-shell")?;
    run.cmd(json!({"do": "type-here", "text": "echo fb-quick-bad"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the not-running card", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Claude is not running"
    })?;
    check(sent(&s).is_empty(), "the shell got nothing", &s)?;
    // A refused send makes no send dot (the bar plays its open backward, no pinch).
    check(
        dot(&s)["dots"] == 0 && dot(&s)["phase"] == "idle" && dot(&s)["pending"] == false,
        &format!("no send dot for a refused send ({})", dot(&s)),
        &s,
    )?;
    let cards = s["quick"]["cards"].as_u64().unwrap_or(0);
    // Its button: under the e2e nothing is set to start, so nothing starts and the card says so again.
    run.cmd(json!({"do": "card-press", "what": "act"}))?;
    let s = run.wait_for("the card again", WAIT, |s| {
        s["quick"]["cards"].as_u64().unwrap_or(0) > cards
    })?;
    check(
        card_title(&s) == "Claude is not running"
            && sent(&s).is_empty()
            && s["term"]["panel"]["tabs"]
                .as_array()
                .is_some_and(|t| t.len() == 1),
        "Start Claude started nothing under the e2e",
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(600));
    // A command's answer is a state written now, its screen read from the emulator (not the panel's last tick).
    let s = fresh_state(&mut run)?;
    check(
        !crate::term::screen(&s)
            .iter()
            .any(|r| r.contains("fb-quick-bad")),
        "the text never reached the shell",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// Takes the corner card's shot `name` until `done` holds for its state.
pub(crate) fn card_shot(
    ctx: &Ctx,
    run: &mut Run,
    name: &str,
    done: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let path = shots_dir(ctx, run)?.join(format!("{name}.png"));
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    loop {
        let s = run.cmd(json!({"do": "card-snapshot", "path": want}))?;
        check(
            s["snapshot"]["error"].is_null() && s["snapshot"]["path"] == want.as_str(),
            &format!("the card's shot {name} written ({})", s["snapshot"]),
            &s,
        )?;
        // The window drawn at the size the card asked for (a resize lands a frame or two later).
        let drawn_h = num(&s["snapshot"]["h"]);
        let want_h = num(&s["card"]["size"][1]) * num(&s["ui"]["scale"]);
        if done(&s) && (drawn_h - want_h).abs() <= 2.0 {
            return Ok(s);
        }
        if t0.elapsed() > SETTLE {
            return Err(format!(
                "the card's shot {name} did not show what it should within {SETTLE:?}: {}",
                s["card"]
            ));
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// A reply as `show_card` sends it: a mood, a title, a verdict, a small table and a body long enough to scroll.
fn reply() -> Value {
    let mut body = String::from(
        "## All the shops\n\nI looked at three shops near you.\n\n- **Kjell**: 189 kr, in stock\n\
         - **Clas Ohlson**: 229 kr, in stock\n- Elkjop: 249 kr, sold out\n\n### How I checked\n\n",
    );
    for i in 1..=8 {
        body.push_str(&format!(
            "Step {i}: I opened the shop's search, typed the cable's name and read the price and the stock of the \
             first three results, then kept the cheapest one that is in stock.\n\n"
        ));
    }
    body.push_str(
        "```\nGET /search?q=usb-c\n```\n\n| Shop | Price |\n|---|---|\n| Kjell | 189 kr |\n",
    );
    json!({
        "mood": "excited",
        "title": "Kjell is cheapest",
        "verdict": "A 1 m USB-C cable for 189 kr, in stock in Oslo.",
        "table": [["Shop", "Price"], ["Kjell", "189 kr"], ["Clas Ohlson", "229 kr"]],
        "body": body,
    })
}

/// `quick-card`: with a stand-in for the AI tool running hidden (see [`keys`]), a reply injected through the same host
/// path as `show_card` shows a gist card at the page area's bottom right, 16 px in, over the live page (the view
/// stays shown; the card never takes the keys or the foreground; shot `quick-card-gist.png`). Read all makes it the
/// full card: the body's blocks, its reply field with the keys, at most 70 % of the page's height
/// (`quick-card-full.png`). A click on the page closes it (the handler the button poll calls: the poll itself is off
/// under the e2e). A question card (`quick-card-question.png`) shows the options with "Suggested" on the recommended
/// one; a click on the page leaves it; while the picker's keys are not confirmed on a live Claude Code
/// (`quick_send::PICKER_KEYS_CONFIRMED`) it offers no picks, only "Open terminal", and a pick types nothing; a send
/// from the bar meanwhile is refused with "Claude is waiting for you". A reply from the full card's field goes
/// through the bar's send. A permission notice shows "Claude needs you" (`quick-card-notice.png`), and its button
/// opens the terminal.
pub fn card(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    run.cmd(json!({"do": "term-start", "command": keys(ctx), "hidden": true}))?;
    let s = run.wait_for("the stand-in ready, hidden", WAIT, |s| {
        tab(s)["bracketed"] == true
            && tab(s)["live"] == true
            && tab(s)["loading"].is_null()
            && crate::term::has_row(s, READY)
    })?;
    check(s["term"]["open"] != true, "the terminal stays closed", &s)?;
    check_park(&s)?;

    // The gist, at the corner, over the live page.
    run.cmd(json!({"do": "card", "method": "card", "params": reply()}))?;
    let s = card_shot(ctx, &mut run, "quick-card-gist", |s| {
        s["card"]["shown"] == true
            && num(&s["card"]["size"][1]) > 0.0
            && s["card"]["box"].is_array()
    })?;
    let c = &s["card"];
    println!("  the first card's show took {}", c["timing"]["steps"]);
    check(
        c["mode"] == "gist" && c["slint_mode"] == 0 && c["has_body"] == true && c["action"] == "",
        &format!("a gist with Read all ({c})"),
        &s,
    )?;
    check(
        s["quick"]["card"]["title"] == "Kjell is cheapest"
            && s["quick"]["card"]["mood"] == "excited",
        "the reply's title and mood",
        &s,
    )?;
    check(
        s["overlay"]["phase"] == "live" && quick_closed(&s),
        "the page stays live under the card",
        &s,
    )?;
    let w = &c["window"];
    check(
        w["owned"] == true
            && w["no_activate"] == true
            && w["foreground"] == false
            && w["problems"].as_array().is_some_and(Vec::is_empty),
        &format!("the card's window is owned, never activated, parked ({w})"),
        &s,
    )?;
    let (b, p, park) = (&c["box"], &s["ui"]["page_rect"], &s["park"]["rect"]);
    let scale = num(&s["ui"]["scale"]);
    let inset = (16.0 * scale).round();
    let right = num(&b[0]) + num(&b[2]);
    let bottom = num(&b[1]) + num(&b[3]);
    let page_right = num(&park[0]) + num(&p[0]) + num(&p[2]);
    let page_bottom = num(&park[1]) + num(&p[1]) + num(&p[3]);
    println!("  card box {b}, page {p}, window {park}, scale {scale}");
    check(
        (page_right - inset - right).abs() <= 2.0 && (page_bottom - inset - bottom).abs() <= 2.0,
        &format!(
            "the card sits 16 px in from the page's bottom right (right {right} of {page_right}, bottom {bottom} of {page_bottom})"
        ),
        &s,
    )?;
    let gist_h = num(&c["size"][1]);

    // Read all: the full card, its field with the keys.
    run.cmd(json!({"do": "card-press", "what": "read-all"}))?;
    let s = card_shot(ctx, &mut run, "quick-card-full", |s| {
        s["card"]["mode"] == "full" && num(&s["card"]["size"][1]) > gist_h
    })?;
    let c = &s["card"];
    let page_h = num(&p[3]) / scale;
    check(
        c["slint_mode"] == 1
            && c["field_focused"] == true
            && c["blocks"].as_u64().unwrap_or(0) >= 5
            && num(&c["size"][0]) == 420.0
            && num(&c["size"][1]) <= page_h * 0.7 + 1.0,
        &format!("the full card: blocks, the field with the keys, at most 70 % of {page_h} ({c})"),
        &s,
    )?;
    check(
        s["overlay"]["phase"] == "live",
        "the page is still live",
        &s,
    )?;
    // A click on the page closes it.
    let s = run.cmd(json!({"do": "card-press", "what": "page"}))?;
    check(
        s["card"]["shown"] == false && s["quick"]["card"].is_null(),
        "a click on the page closed the full card",
        &s,
    )?;

    // A question: its options, "Suggested", and a pick typed into the terminal once.
    run.cmd(
        json!({"do": "card", "method": "question", "params": {"phase": "open", "questions": [{
            "question": "Which shop should I order from?",
            "header": "Shop",
            "multiSelect": false,
            "options": [
                {"label": "Kjell", "description": "189 kr, pick up today"},
                {"label": "Clas Ohlson (Recommended)", "description": "229 kr, home by Friday"},
                {"label": "Elkjop", "description": "249 kr, sold out"}
            ]
        }]}}),
    )?;
    let s = card_shot(ctx, &mut run, "quick-card-question", |s| {
        s["card"]["shown"] == true
            && s["card"]["slint_mode"] == 2
            && num(&s["card"]["size"][1]) > 0.0
    })?;
    let o = &s["quick"]["card"]["questions"][0]["options"];
    check(
        s["quick"]["card"]["kind"] == "question"
            && o[1]["label"] == "Clas Ohlson"
            && o[1]["suggested"] == true
            && o[0]["suggested"] == false
            && o[2]["suggested"] == false,
        &format!("the options, Clas Ohlson suggested ({o})"),
        &s,
    )?;
    // The picker's keys are not confirmed on a live Claude Code: no picks, the terminal's button only.
    check(
        s["quick"]["waiting"] == true
            && s["card"]["can_pick"] == false
            && s["card"]["other_n"] == 0
            && s["card"]["action"] == "Open terminal",
        &format!("the menu waits, no picks, Open terminal ({})", s["card"]),
        &s,
    )?;
    let s = run.cmd(json!({"do": "card-press", "what": "page"}))?;
    check(
        s["card"]["shown"] == true,
        "a click on the page leaves a question",
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "pick", "n": 2}))?;
    std::thread::sleep(Duration::from_millis(500));
    // A command's answer is a state written now, its screen read from the emulator (not the panel's last tick).
    let s = fresh_state(&mut run)?;
    let typed = crate::term::screen(&s)
        .iter()
        .filter(|r| r.trim().starts_with("key "))
        .count();
    check(
        typed == 0 && (s["card"]["picked"].is_null() || s["card"]["picked"] == 0),
        &format!(
            "a pick typed nothing ({typed} keys, {})",
            s["card"]["picked"]
        ),
        &s,
    )?;
    // The menu still waits: a send from the bar is refused and writes nothing.
    open_bar(ctx, &mut run, "quick-card-bar")?;
    run.cmd(json!({"do": "type-here", "text": "not now"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the waiting card", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Claude is waiting for you"
    })?;
    check(
        sent(&s).is_empty() && s["quick"]["card"]["action"] == "Open terminal",
        "nothing written while the menu waits",
        &s,
    )?;
    let s = run.cmd(json!({"do": "card", "method": "question", "params": {"phase": "done"}}))?;
    check(
        s["quick"]["waiting"] == false,
        "the answered question ends the wait",
        &s,
    )?;

    // A reply from the full card's field goes as the bar's send does.
    run.cmd(json!({"do": "card", "method": "card", "params": reply()}))?;
    run.wait_for("the gist again", WAIT, |s| {
        s["card"]["shown"] == true && card_title(s) == "Kjell is cheapest"
    })?;
    run.cmd(json!({"do": "card-press", "what": "read-all"}))?;
    run.wait_for("the full card again", WAIT, |s| s["card"]["mode"] == "full")?;
    run.cmd(json!({"do": "card-press", "what": "reply", "text": "order the Kjell one"}))?;
    let s = run.wait_for("the reply sent and the card closed", WAIT, |s| {
        s["card"]["shown"] == false && sent(s).iter().any(|t| t == "order the Kjell one")
    })?;
    check(s["term"]["open"] != true, "the terminal stays closed", &s)?;
    // Its Enter goes a moment after its text. A prompt that opens before it holds the Enter back, with a card of its own
    // that says so (seen on a busy PC): not what is looked at here.
    std::thread::sleep(Duration::from_millis(1000));

    // A permission prompt: "Claude needs you", and its button opens the terminal.
    run.cmd(json!({"do": "card", "method": "notice", "params": {
        "kind": "permission_prompt", "message": "Claude needs your permission to use Bash"
    }}))?;
    let s = card_shot(ctx, &mut run, "quick-card-notice", |s| {
        s["card"]["shown"] == true
            && s["card"]["slint_mode"] == 3
            && num(&s["card"]["size"][1]) > 0.0
    })?;
    check(
        card_title(&s) == "Claude needs you" && s["card"]["action"] == "Open terminal",
        &format!("the notice with its button ({})", s["card"]),
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "act"}))?;
    let s = run.wait_for("the terminal open", WAIT, |s| s["term"]["open"] == true)?;
    check(
        s["card"]["shown"] == false,
        "the card went with its button",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// Real clicks on the card (pointer events into its window, so Slint picks the touch area): Read all and a question's option take their click and the card stays (the card's own
/// click-to-close area under them does not fire); a click on a reply's text or a question's header closes it.
fn real_taps(run: &mut Run) -> Result<(), String> {
    // Settle a moment after each tap: the card's callbacks run once the command is done.
    let settle = |run: &mut Run| -> Result<Value, String> {
        std::thread::sleep(Duration::from_millis(400));
        fresh_state(run)
    };
    run.cmd(json!({"do": "card", "method": "card", "params": {
        "mood": "happy", "title": "Taps", "verdict": "Done.", "body": "## All\n\n- one"
    }}))?;
    run.wait_for("the card with Read all", WAIT, |s| {
        s["card"]["shown"] == true && s["card"]["has_body"] == true
    })?;
    run.cmd(json!({"do": "card-press", "what": "tap-read-all"}))?;
    let s = settle(run)?;
    check(
        s["card"]["shown"] == true && s["card"]["mode"] == "full",
        &format!(
            "a real click on Read all opens the full reply and does not close the card ({}, {})",
            s["card"]["shown"], s["card"]["mode"]
        ),
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "close"}))?;

    run.cmd(json!({"do": "card", "method": "card", "params": short_reply("Tap my text")}))?;
    run.wait_for("the plain reply", WAIT, |s| {
        s["card"]["shown"] == true && card_title(s) == "Tap my text"
    })?;
    run.cmd(json!({"do": "card-press", "what": "tap-text"}))?;
    let s = run.wait_for("a real click on its text closes it", WAIT, |s| {
        s["card"]["shown"] == false
    })?;
    check(
        s["quick"]["card"].is_null(),
        "the reply went on a click on its text",
        &s,
    )?;

    run.cmd(
        json!({"do": "card", "method": "question", "params": {"phase": "open", "questions": [{
            "question": "Tap which?", "header": "Pick", "multiSelect": false,
            "options": [{"label": "A", "description": ""}, {"label": "B", "description": ""}]
        }]}}),
    )?;
    run.wait_for("the question", WAIT, |s| {
        s["card"]["shown"] == true && s["quick"]["card"]["kind"] == "question"
    })?;
    run.cmd(json!({"do": "card-press", "what": "tap-option"}))?;
    let s = settle(run)?;
    check(
        s["card"]["shown"] == true && s["quick"]["card"]["kind"] == "question",
        "a real click on an option keeps the question (the option takes the click, picks off or on)",
        &s,
    )?;
    // Its header row is no button: a click there closes it, the menu's wait kept.
    run.cmd(json!({"do": "card-press", "what": "tap-text"}))?;
    let s = run.wait_for("a real click on its header closes it", WAIT, |s| {
        s["card"]["shown"] == false
    })?;
    check(
        s["quick"]["waiting"] == true,
        "the question's menu still waits",
        &s,
    )?;
    run.cmd(json!({"do": "card", "method": "question", "params": {"phase": "done"}}))?;
    Ok(())
}

/// A short reply, as `show_card` sends it.
fn short_reply(title: &str) -> Value {
    json!({"mood": "happy", "title": title, "verdict": "Done."})
}

/// The links of a card (Max, 2026-12-09: "the names in the tables could be links and it would open the page in the tab
/// that im currently in, and the message should not disappear"): real clicks into the card's window on a link in the
/// verdict and on a table cell's link each open their page in the front tab (no new tab) and keep the card; a click on
/// the verdict's words that is no link (a `StyledText` takes it, so the card tells it apart after the fact) closes it.
/// A refused address (`javascript:`) opens nothing. In the full reply a link (pressed through its callback) opens
/// its page and the full card stays.
fn link_taps(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    let settle = |run: &mut Run| -> Result<Value, String> {
        std::thread::sleep(Duration::from_millis(400));
        fresh_state(run)
    };
    let nav1 = format!("{}/nav-1", ctx.base);
    let nav2 = format!("{}/nav-2", ctx.base);
    let tabs_before = crate::tabs::tabs(&fresh_state(run)?).len();
    run.cmd(json!({"do": "card", "method": "card", "params": {
        "mood": "happy",
        "title": "Two pages",
        "verdict": format!("[Nav two]({nav2}) is the one."),
        "table": [["Page", "Note"], [format!("[Nav one]({nav1})"), "first"]],
        "body": format!("## Both\n\nSee [nav one]({nav1}) and [this](javascript:alert(1)).\n\n| Page |\n|---|\n| [Nav two]({nav2}) |\n"),
    }}))?;
    let s = card_shot(ctx, run, "quick-card-links", |s| {
        s["card"]["shown"] == true && card_title(s) == "Two pages" && s["card"]["box"].is_array()
    })?;
    check(
        s["quick"]["card"]["verdict"] == format!("[Nav two]({nav2}) is the one.").as_str()
            && s["quick"]["card"]["table"][1][0] == format!("[Nav one]({nav1})").as_str(),
        &format!("the links kept in the card ({})", s["quick"]["card"]),
        &s,
    )?;
    let opened = |s: &Value| s["card"]["links_opened"].as_u64().unwrap_or(0);
    let n0 = opened(&s);

    // The verdict's link: the front tab goes to nav 2, the card stays.
    run.cmd(json!({"do": "card-press", "what": "tap-link"}))?;
    let s = run.wait_for("the front tab at nav 2 by the verdict's link", WAIT, |s| {
        front_title(s, "fb-e2e nav 2")
    })?;
    check(
        s["card"]["shown"] == true
            && card_title(&s) == "Two pages"
            && opened(&s) == n0 + 1
            && s["card"]["last_link"]
                .as_str()
                .is_some_and(|u| u.ends_with("/nav-2")),
        &format!(
            "a click on the verdict's link opened it and kept the card ({}, {})",
            s["card"]["shown"], s["card"]["last_link"]
        ),
        &s,
    )?;
    check(
        crate::tabs::tabs(&s).len() == tabs_before,
        "the link opened in the tab in front, not a new one",
        &s,
    )?;

    // The table's link: back to nav 1, the card stays.
    run.cmd(json!({"do": "card-press", "what": "tap-cell"}))?;
    let s = run.wait_for("the front tab at nav 1 by the table's link", WAIT, |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check(
        s["card"]["shown"] == true && opened(&s) == n0 + 2,
        &format!(
            "a click on the table's link opened it and kept the card ({}, {})",
            s["card"]["shown"], s["card"]["last_link"]
        ),
        &s,
    )?;

    // A refused address opens nothing.
    run.cmd(json!({"do": "card-press", "what": "link", "text": "javascript:alert(1)"}))?;
    run.cmd(json!({"do": "card-press", "what": "link", "text": "file:///C:/Windows/win.ini"}))?;
    let s = settle(run)?;
    check(
        s["card"]["shown"] == true && opened(&s) == n0 + 2 && front_title(&s, "fb-e2e nav 1"),
        "javascript: and file: links open nothing",
        &s,
    )?;

    // The full reply: its body's link opens in the front tab, the full card stays.
    run.cmd(json!({"do": "card-press", "what": "read-all"}))?;
    let s = run.wait_for("the full card", WAIT, |s| s["card"]["mode"] == "full")?;
    check(
        s["card"]["blocks"].as_u64().unwrap_or(0) >= 3,
        &format!("the full card's blocks ({})", s["card"]["blocks"]),
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "link", "text": nav2}))?;
    let s = run.wait_for("the front tab at nav 2 from the full card", WAIT, |s| {
        front_title(s, "fb-e2e nav 2")
    })?;
    check(
        s["card"]["shown"] == true && s["card"]["mode"] == "full" && opened(&s) == n0 + 3,
        "a link in the full reply opened and the full card stays",
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "close"}))?;

    // A click on the verdict's words that is no link closes the card.
    run.cmd(json!({"do": "card", "method": "card", "params": {
        "mood": "happy", "title": "Words", "verdict": format!("[Nav one]({nav1}) wins.")
    }}))?;
    run.wait_for("the card with a verdict", WAIT, |s| {
        s["card"]["shown"] == true && card_title(s) == "Words"
    })?;
    run.cmd(json!({"do": "card-press", "what": "tap-words"}))?;
    let s = run.wait_for("a click on the verdict's words closes it", WAIT, |s| {
        s["card"]["shown"] == false
    })?;
    check(
        opened(&s) == n0 + 3 && front_title(&s, "fb-e2e nav 2"),
        "a click on words opened no link",
        &s,
    )?;
    Ok(())
}

/// Clicks through the card window's own mouse messages (`card-press post-*`: a move, a press and a release posted to
/// its HWND), so winit, the window's hook and its zero timer run as for the person's click: a verdict's link and a
/// table's link open in the front tab and keep the card, a click on the verdict's words closes it. A notice's address
/// is no link: a click on it closes the notice and opens nothing.
fn posted_clicks(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    let nav1 = format!("{}/nav-1", ctx.base);
    let nav2 = format!("{}/nav-2", ctx.base);
    let opened = |s: &Value| s["card"]["links_opened"].as_u64().unwrap_or(0);
    run.cmd(json!({"do": "card", "method": "card", "params": {
        "mood": "happy",
        "title": "Posted",
        "verdict": format!("[Nav one]({nav1}) is the one."),
        "table": [["Page", "Note"], [format!("[Nav two]({nav2})"), "second"]],
    }}))?;
    let s = run.wait_for("the card for posted clicks", WAIT, |s| {
        s["card"]["shown"] == true && card_title(s) == "Posted" && s["card"]["motion"] == "still"
    })?;
    let n0 = opened(&s);
    let at_nav2 = front_title(&s, "fb-e2e nav 2");
    check(at_nav2, "the front tab starts at nav 2", &s)?;

    run.cmd(json!({"do": "card-press", "what": "post-link"}))?;
    let s = run.wait_for("the front tab at nav 1 by a posted click", WAIT, |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check(
        s["card"]["shown"] == true && opened(&s) == n0 + 1,
        &format!(
            "a posted click on the verdict's link opened it and kept the card ({}, {})",
            s["card"]["shown"],
            opened(&s)
        ),
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "post-cell"}))?;
    let s = run.wait_for("the front tab at nav 2 by a posted click", WAIT, |s| {
        front_title(s, "fb-e2e nav 2")
    })?;
    // The zero timer has run by now: the card stays.
    std::thread::sleep(Duration::from_millis(300));
    let s2 = fresh_state(run)?;
    check(
        s2["card"]["shown"] == true && opened(&s2) == n0 + 2,
        &format!(
            "a posted click on the table's link opened it and kept the card ({}, {})",
            s2["card"]["shown"],
            opened(&s2)
        ),
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "post-words"}))?;
    let s = run.wait_for(
        "a posted click on the verdict's words closes it",
        WAIT,
        |s| s["card"]["shown"] == false,
    )?;
    check(
        opened(&s) == n0 + 2 && front_title(&s, "fb-e2e nav 2"),
        "a posted click on words opened no link",
        &s,
    )?;

    // A notice whose text starts with an address: a click on it closes the notice and opens nothing.
    run.cmd(json!({"do": "card", "method": "notice", "params": {
        "kind": "permission_prompt", "message": format!("{nav1} is what Claude wants to fetch")
    }}))?;
    run.wait_for("the notice with an address", WAIT, |s| {
        s["card"]["shown"] == true
            && card_title(s) == "Claude needs you"
            && s["card"]["motion"] == "still"
    })?;
    run.cmd(json!({"do": "card-press", "what": "post-link"}))?;
    let s = run.wait_for("a click on the notice's address closes it", WAIT, |s| {
        s["card"]["shown"] == false
    })?;
    check(
        opened(&s) == n0 + 2 && front_title(&s, "fb-e2e nav 2"),
        "the notice's address opened nothing",
        &s,
    )?;
    Ok(())
}

/// `quick-card-keys` (hidden desktop, `--e2e-focus`): a reply is open in full, its field with the keys, as the window the
/// page in front was opened as closes itself. The card keeps the keys: they went to the page that came in front, and
/// the card with them.
pub fn card_keys(ctx: &Ctx) -> Result<(), String> {
    let flags = vec!["--e2e-focus".into()];
    let mut run = Run::start_with(ctx, &format!("{}/signin", ctx.base), &flags, |_| Ok(()))?;
    run.wait_for("the page that signs in", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e signin")
    })?;
    run.cdp(
        "Runtime.evaluate",
        &json!({"expression": "window.open('/page-b', 'b', 'width=400,height=400'); 1", "userGesture": true}),
    )?;
    run.wait_for("its window in front", WAIT, |s| {
        front_title(s, "fb-e2e page b")
    })?;
    run.cmd(json!({"do": "card", "method": "card", "params": reply()}))?;
    run.wait_for("the card", WAIT, |s| {
        s["card"]["shown"] == true && s["card"]["motion"] == "still"
    })?;
    // The page ends itself a while after the script, with the person at the card's field by then.
    run.script(false, "setTimeout(() => window.close(), 2500); 1")?;
    run.cmd(json!({"do": "card-press", "what": "read-all"}))?;
    let has = |s: &Value| {
        s["card"]["shown"] == true
            && s["card"]["mode"] == "full"
            && s["card"]["field_focused"] == true
            && s["keys_class"] == "Window Class"
            && s["keys_in_main"] == false
    };
    let s = run.wait_for("the card's field with the keys", WAIT, has)?;
    check(
        crate::tabs::tabs(&s).len() == 2,
        "the window is still open",
        &s,
    )?;
    run.wait_for("the opener in front", WAIT, |s| {
        crate::tabs::tabs(s).len() == 1 && front_title(s, "fb-e2e signin")
    })?;
    std::thread::sleep(Duration::from_millis(700));
    let s = fresh_state(&mut run)?;
    check(
        has(&s),
        &format!(
            "the card keeps the keys ({}, {})",
            s["card"], s["keys_class"]
        ),
        &s,
    )?;
    run.quit()
}

/// `quick-card-click` (Max, 2026-12-09: "not time based but you remove them by clicking them or clicking something on
/// the site otherwise assume the user is reading the message"): `settings.json` still holds an older build's card
/// time (1 s), which is read no more. The card's window was made ahead (hidden, parked, layered for good). A reply
/// comes in (its motion) and stays long past that second; a click in the main window (`card-press page`, the handler
/// the button poll calls) closes it with its fade, and its window hides at the fade's end. A click on a reply closes
/// it too. A question stays on a page click and goes on a click on it, its wait kept; so does a "Claude needs you"
/// notice. Then the real clicks ([`real_taps`]) and the links ([`link_taps`]).
pub fn card_click(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/nav-1", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            json!({"quick_message": {"key": "Ctrl+Space", "card_close_s": 1}}).to_string(),
        )
    })?;
    let s = run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check_park(&s)?;
    check(
        s["settings"]["card_close"].is_null(),
        "no card time on the settings page any more",
        &s,
    )?;
    // The window is made ahead, out of sight, a second after the start.
    let s = run.wait_for("the card's window made ahead", WAIT, |s| {
        s["card"]["window"]["visible"] == false
    })?;
    check(
        s["card"]["shown"] == false
            && s["card"]["window"]["problems"]
                .as_array()
                .is_some_and(Vec::is_empty),
        &format!("made ahead, hidden and parked ({})", s["card"]["window"]),
        &s,
    )?;
    // Layered from the start and for good: no motion changes its style (a change drops its pixels for a frame).
    check(
        s["card"]["window"]["layered"] == true && s["card"]["alpha"] == 0,
        &format!(
            "layered while hidden ({}, alpha {})",
            s["card"]["window"]["layered"], s["card"]["alpha"]
        ),
        &s,
    )?;

    // A reply: it comes in and stays.
    let s = run.cmd(json!({"do": "card", "method": "card", "params": short_reply("Stays")}))?;
    check(
        s["card"]["shown"] == true && s["card"]["motion"] == "in",
        &format!(
            "the card comes in ({}, {})",
            s["card"]["motion"], s["card"]["alpha"]
        ),
        &s,
    )?;
    let s = run.wait_for("the card still, in its place", WAIT, |s| {
        s["card"]["motion"] == "still" && s["card"]["shown"] == true
    })?;
    println!(
        "  the card's show took {} (made ahead)",
        s["card"]["timing"]["steps"]
    );
    check(
        s["card"]["timing"]["steps"].get("made").is_none()
            && s["card"]["window"]["visible"] == true
            && s["card"]["window"]["layered"] == true
            && s["card"]["alpha"] == 255,
        "no window was made for it, it only showed, fully seen and still layered",
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(3000));
    let s = fresh_state(&mut run)?;
    check(
        s["card"]["shown"] == true && card_title(&s) == "Stays",
        "the reply stays past the old file's second (no time)",
        &s,
    )?;
    // A click in the main window closes it, with its fade; its window hides at the fade's end. The press goes
    // through the tick's own look (`page-tick`), as the person's does.
    run.cmd(json!({"do": "card-press", "what": "page-tick"}))?;
    let s = run.wait_for("a click in the main window closes the reply", WAIT, |s| {
        s["card"]["shown"] == false
    })?;
    check(
        s["quick"]["card"].is_null(),
        &format!(
            "a click in the main window closed the reply, with its fade ({})",
            s["card"]["motion"]
        ),
        &s,
    )?;
    let s = run.wait_for("its window hidden after the fade", WAIT, |s| {
        s["card"]["window"]["visible"] == false && s["card"]["motion"] == "still"
    })?;
    check(
        s["card"]["window"]["layered"] == true && s["card"]["alpha"] == 0,
        &format!(
            "hidden at the fade's end, its style unchanged (alpha {})",
            s["card"]["alpha"]
        ),
        &s,
    )?;
    // A click on a reply closes it.
    run.cmd(json!({"do": "card", "method": "card", "params": short_reply("Click me")}))?;
    run.wait_for("the reply", WAIT, |s| {
        s["card"]["shown"] == true && card_title(s) == "Click me"
    })?;
    let s = run.cmd(json!({"do": "card-press", "what": "click"}))?;
    check(
        s["card"]["shown"] == false,
        "a click on the reply closed it",
        &s,
    )?;

    // A question stays on a page click; a click on it closes it, and the wait for its answer stays.
    run.cmd(json!({"do": "card", "method": "question", "params": {"phase": "open", "questions": [{
        "question": "Which one?", "header": "Pick", "multiSelect": false,
        "options": [{"label": "A", "description": ""}, {"label": "B (Recommended)", "description": ""}]
    }]}}))?;
    run.wait_for("the question", WAIT, |s| {
        s["card"]["shown"] == true && s["quick"]["card"]["kind"] == "question"
    })?;
    run.cmd(json!({"do": "card-press", "what": "page-tick"}))?;
    std::thread::sleep(Duration::from_millis(300));
    let s = fresh_state(&mut run)?;
    check(
        s["card"]["shown"] == true,
        "a click in the main window leaves a question",
        &s,
    )?;
    let s = run.cmd(json!({"do": "card-press", "what": "click"}))?;
    check(
        s["card"]["shown"] == false && s["quick"]["waiting"] == true,
        "a click closed the question; its menu still waits",
        &s,
    )?;
    run.cmd(json!({"do": "card", "method": "question", "params": {"phase": "done"}}))?;

    // "Claude needs you" goes on a click on it too.
    run.cmd(json!({"do": "card", "method": "notice", "params": {
        "kind": "permission_prompt", "message": "Claude needs your permission to use Bash"
    }}))?;
    run.wait_for("the notice", WAIT, |s| {
        s["card"]["shown"] == true && card_title(s) == "Claude needs you"
    })?;
    let s = run.cmd(json!({"do": "card-press", "what": "click"}))?;
    check(s["card"]["shown"] == false, "a click closed the notice", &s)?;

    real_taps(&mut run)?;
    link_taps(ctx, &mut run)?;
    posted_clicks(ctx, &mut run)?;
    // The old time is still in the file, untouched and unread.
    let saved = std::fs::read_to_string(run.profile().join("settings.json"))
        .map_err(|e| format!("settings.json: {e}"))?;
    let saved: Value = serde_json::from_str(&saved).map_err(|e| format!("settings.json: {e}"))?;
    check(
        saved["quick_message"]["card_close_s"] == 1,
        &format!("the old time is left in the file ({saved})"),
        &s,
    )?;
    let s = run.wait_for("the window hidden", WAIT, |s| {
        s["card"]["window"]["visible"] == false
    })?;
    check_park(&s)?;
    run.quit()
}

/// The pickers' part of the state (`quick_picker.rs`).
fn picker(s: &Value) -> &Value {
    &s["quick"]["picker"]
}

/// The pick is `agent` with `model`.
fn picked(s: &Value, agent: &str, model: &str) -> bool {
    picker(s)["agent"] == agent && picker(s)["model"] == model
}

/// A chord through the window that holds the keys (the bar's while it is open).
pub(crate) fn chord(run: &mut Run, key: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "chord", "key": key}))
}

pub(crate) fn press(run: &mut Run, key: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "press", "key": key}))
}

pub(crate) fn click(run: &mut Run, what: &str, n: usize) -> Result<Value, String> {
    run.cmd(json!({"do": "quick-click", "what": what, "n": n}))
}

/// Codex's and Antigravity's stand-in in `quick-pick`: a Node program with no hooks (no helper session)
/// that turns bracketed paste on, prints the flags it was started with (`args: ...`), says it is ready, then prints
/// each line it reads as `got <n>: <line>` (see [`lines`]). Written as a file, so its flags reach it as arguments.
pub(crate) const ECHO_AGENT: &str = "process.stdin.setRawMode(true); let n = 0, b = ''; \
process.stdin.on('data', d => { for (const c of d.toString()) { if (c === '\\r') { n++; \
console.log('go' + 't ' + n + ': ' + b.split(String.fromCharCode(27)).join('^[')); \
if (b.includes('qu' + 'it')) setTimeout(() => process.exit(0), 200); b = ''; } else { b += c; } } }); \
process.stdout.write(String.fromCharCode(27) + '[?2004h'); \
console.log('ar' + 'gs: ' + process.argv.slice(2).join(' ')); \
setTimeout(() => console.log('stand' + '-in ready'), 1000);\n";

/// `quick-pick`: the bar's model list (docs/quick-message.md 2.7). With nothing running and nothing picked yet, the
/// chip shows Claude's icon and Sonnet; what it does and Ctrl+M show over it. A click on it opens one list of every
/// tool's models on the row in use (the window grows and its shape takes the list in), Down moves the ring and Escape
/// closes the list only, the bar staying open with the keys. Alt+A opens it from the keys, End and Home go to its ends.
/// Opus by the keys and Fable by the pointer are picked and saved; a Codex model puts Codex's icon in the chip, and
/// the next open begins with it. Then a Claude stand-in (with the helper's session) is started by a send; Opus picked,
/// the next send types `/model opus` first and then the text. A Codex model picked while Claude runs: the restart line
/// shows under the bar, Undo and Escape take it back; picked again, Enter restarts the terminal with Codex's stand-in
/// (no hooks, `-m <id>` as its flag) and the text reaches it once it is ready, the old tab gone, and a card says its
/// replies are in the terminal; then the same with an Antigravity model. A second text goes with no card and its send
/// dot goes; once the stand-in ended, another program with bracketed paste in the same shell gets nothing.
pub fn pick(ctx: &Ctx) -> Result<(), String> {
    let node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !node {
        return Err("quick-pick's stand-ins need Node on PATH".to_string());
    }
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    let s = open_bar(ctx, &mut run, "quick-pick-open")?;
    let p = picker(&s);
    check(
        picked(&s, "claude", "sonnet")
            && p["icon"] == 0
            && p["shown_model"] == "Sonnet"
            && p["has_models"] == true
            && p["saved"].is_null()
            && p["pending"] == false
            && p["menu"] == 0,
        &format!("Claude Sonnet with nothing running and nothing picked yet ({p})"),
        &s,
    )?;
    // One list: every tool's models, one tool after the other (under the e2e the fallback lists).
    let rows = rows_of(&s);
    let tools: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    check(
        rows[..4]
            .iter()
            .map(|r| r.1.as_str())
            .eq(["fable", "opus", "sonnet", "haiku"])
            && tools.iter().filter(|t| **t == "codex").count() > 3
            && tools.iter().filter(|t| **t == "agy").count() > 3
            && tools.windows(2).filter(|w| w[0] != w[1]).count() == 2
            && rows.iter().all(|r| r.1 != "default"),
        &format!("the list ({rows:?})"),
        &s,
    )?;
    // What the chip does and its key, a moment after the pointer comes.
    click(&mut run, "hover-chip", 0)?;
    let s = quick_shot_until(ctx, &mut run, "quick-pick-tip", |s| {
        picker(s)["tip_shown"] == true
    })?;
    check(
        picker(&s)["tip"] == "Choose a model  Ctrl+M",
        &format!("the tip ({})", picker(&s)["tip"]),
        &s,
    )?;
    // A click on the chip opens the list over it, on the row in use; the window's shape takes the list in.
    click(&mut run, "chip", 0)?;
    let s = quick_shot_until(ctx, &mut run, "quick-pick-list", |s| {
        picker(s)["menu"] == 2 && s["quick"]["window"]["hit"]["in_menu_row"] == true
    })?;
    check(
        picker(&s)["kb"] == false
            && picker(&s)["hi"] == 2
            && picker(&s)["extra_h"].as_f64().unwrap_or(0.0) > 100.0
            && s["quick"]["window"]["shape_parts"].as_u64().unwrap_or(0) >= 2,
        &format!(
            "the list by the pointer, the window taller ({}, {})",
            picker(&s),
            s["quick"]["window"]
        ),
        &s,
    )?;
    let s = press(&mut run, "down")?;
    check(
        picker(&s)["hi"] == 3 && picker(&s)["kb"] == true,
        &format!("Down moves the ring ({})", picker(&s)),
        &s,
    )?;
    // Escape closes the list, not the bar; the keys stay in its field.
    press(&mut run, "escape")?;
    let s = run.wait_for("the list closed, the bar open", WAIT, |s| {
        picker(s)["menu"] == 0 && s["quick"]["state"] == "open"
    })?;
    check(picked(&s, "claude", "sonnet"), "nothing was picked", &s)?;
    run.cmd(json!({"do": "type-here", "text": "x"}))?;
    let s = fresh_state(&mut run)?;
    check(
        s["quick"]["text"] == "x",
        &format!("the field kept the keys ({})", s["quick"]["text"]),
        &s,
    )?;
    // Alt+A opens it too; End and Home go to its ends.
    let s = chord(&mut run, "alt+a")?;
    check(
        picker(&s)["menu"] == 2 && picker(&s)["hi"] == 2 && picker(&s)["kb"] == true,
        &format!("Alt+A opened the list ({})", picker(&s)),
        &s,
    )?;
    let s = press(&mut run, "end")?;
    check(picker(&s)["hi"] == rows.len() - 1, "End: the last row", &s)?;
    let s = press(&mut run, "home")?;
    check(picker(&s)["hi"] == 0, "Home: the first row", &s)?;
    press(&mut run, "escape")?;
    // By the keys: Opus, saved.
    choose(&mut run, "claude", "opus")?;
    let s = quick_shot_until(ctx, &mut run, "quick-pick-opus", |s| {
        picker(s)["shown_model"] == "Opus"
    })?;
    check(
        picker(&s)["model_changes"] == true && picker(&s)["saved"] == json!(["claude", "opus"]),
        &format!("Opus shown and saved ({})", picker(&s)),
        &s,
    )?;
    // By the pointer: the first row.
    click(&mut run, "chip", 0)?;
    run.wait_for("the list", WAIT, |s| picker(s)["menu"] == 2)?;
    click(&mut run, "row", 0)?;
    let s = run.wait_for("Fable by a click", WAIT, |s| {
        picked(s, "claude", "fable") && picker(s)["menu"] == 0
    })?;
    check(s["quick"]["state"] == "open", "the bar stays open", &s)?;
    // A Codex model: its icon in the chip, and nothing to restart with nothing running.
    let codex = first_of(&rows, "codex");
    choose(&mut run, "codex", &codex)?;
    let s = quick_shot_until(ctx, &mut run, "quick-pick-codex", |s| {
        picker(s)["icon"] == 1
    })?;
    check(
        picker(&s)["shown_name"] == "Codex" && picker(&s)["pending"] == false,
        &format!("Codex picked ({})", picker(&s)),
        &s,
    )?;
    // The next open begins with it.
    press(&mut run, "escape")?;
    run.wait_for("the bar closed", WAIT, quick_closed)?;
    let s = open_bar(ctx, &mut run, "quick-pick-again")?;
    check(
        picked(&s, "codex", &codex),
        &format!("the last pick ({})", picker(&s)),
        &s,
    )?;
    choose(&mut run, "claude", "sonnet")?;
    press(&mut run, "escape")?;
    run.wait_for("the bar closed", WAIT, quick_closed)?;
    pick_send(ctx, &mut run)?;
    run.quit()
}

/// The list's rows: each model's tool and id.
fn rows_of(s: &Value) -> Vec<(String, String)> {
    let word = |v: &Value| v.as_str().unwrap_or_default().to_string();
    (picker(s)["rows"].as_array().into_iter().flatten())
        .map(|r| (word(&r[0]), word(&r[1])))
        .collect()
}

/// The first model the list has of `tool`.
fn first_of(rows: &[(String, String)], tool: &str) -> String {
    rows.iter()
        .find(|r| r.0 == tool)
        .map(|r| r.1.clone())
        .unwrap_or_default()
}

/// Picks `model` of `tool` in the open bar's list by the keys.
pub(crate) fn choose(run: &mut Run, tool: &str, model: &str) -> Result<(), String> {
    let s = chord(run, "ctrl+m")?;
    let at = rows_of(&s)
        .iter()
        .position(|r| r.0 == tool && r.1 == model)
        .ok_or_else(|| format!("no {tool} {model} in the list ({})", picker(&s)))?;
    press(run, "home")?;
    for _ in 0..at {
        press(run, "down")?;
    }
    press(run, "enter")?;
    run.wait_for(&format!("{tool} {model} picked"), WAIT, |s| {
        picked(s, tool, model) && picker(s)["menu"] == 0
    })?;
    Ok(())
}

/// `quick-pick`'s sends: Claude's stand-in, `/model` before the text, then a restart with Codex's.
fn pick_send(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    const FIRST: &str = "fb-pick first";
    const SECOND: &str = "fb-pick second";
    const THIRD: &str = "fb-pick third";
    // Claude starts as the stand-in with the helper's session (the e2e's start command).
    run.cmd(json!({"do": "term-start", "command": lines(ctx)}))?;
    open_bar(ctx, run, "quick-pick-first")?;
    run.cmd(json!({"do": "type-here", "text": FIRST}))?;
    press(run, "enter")?;
    wait_got(run, 1, FIRST)?;
    let s = run.wait_for("Claude runs", WAIT, |s| {
        picker(s)["running"] == json!(["claude", "sonnet"])
    })?;
    check(
        tab(&s)["agent"] == "claude",
        &format!("the tab knows its agent ({})", tab(&s)),
        &s,
    )?;
    // Opus: `/model opus` goes first, then the text, each its own line.
    open_bar(ctx, run, "quick-pick-model")?;
    choose(run, "claude", "opus")?;
    let s = fresh_state(run)?;
    check(
        picker(&s)["pending"] == false && picker(&s)["model_changes"] == true,
        "the same agent: no restart, the model changes",
        &s,
    )?;
    run.cmd(json!({"do": "type-here", "text": SECOND}))?;
    press(run, "enter")?;
    wait_got(run, 2, "/model opus")?;
    let (s, _) = wait_got(run, 3, SECOND)?;
    check(
        s["quick"]["preludes"] == json!(["/model opus"]) && sent(&s).iter().any(|t| t == SECOND),
        &format!(
            "the line before the text, not one of the sends ({})",
            s["quick"]
        ),
        &s,
    )?;
    let s = run.wait_for("the tab runs Opus", WAIT, |s| tab(s)["model"] == "opus")?;
    check(
        picker(&s)["running"] == json!(["claude", "opus"]),
        "Opus runs",
        &s,
    )?;
    queued_model(ctx, run)?;
    restart_fails(ctx, run)?;
    // Codex and Antigravity: one stand-in with no hooks. Its flags show in its first row.
    let dir = shots_dir(ctx, run)?;
    let script = dir.join("fb-echo-agent.js");
    std::fs::write(&script, ECHO_AGENT).map_err(|e| format!("{}: {e}", script.display()))?;
    let command = format!("node '{}'", script.to_string_lossy().replace('\\', "/"));
    for agent in ["codex", "agy"] {
        run.cmd(json!({"do": "quick-agent-cmd", "agent": agent, "command": command}))?;
    }
    let s = open_bar(ctx, run, "quick-pick-restart")?;
    let model = first_of(&rows_of(&s), "codex");
    choose(run, "codex", &model)?;
    let s = quick_shot_until(ctx, run, "quick-pick-restart-line", |s| {
        picker(s)["pending"] == true
            && picker(s)["shown_pending"] == true
            && s["quick"]["window"]["hit"]["in_undo"] == true
    })?;
    check(
        picker(&s)["icon"] == 1 && picker(&s)["note"] == "Restarts the terminal with Codex",
        &format!("Codex picked, the restart line shown ({})", picker(&s)),
        &s,
    )?;
    // Undo takes it back to the agent that runs (Claude with Sonnet).
    click(run, "undo", 0)?;
    let s = run.wait_for("Undo", WAIT, |s| picker(s)["pending"] == false)?;
    check(
        picked(&s, "claude", "sonnet"),
        &format!("back to what runs ({})", picker(&s)),
        &s,
    )?;
    // Escape does too, before it closes the bar.
    choose(run, "codex", &model)?;
    press(run, "escape")?;
    let s = run.wait_for("Escape undid it", WAIT, |s| picker(s)["pending"] == false)?;
    check(s["quick"]["state"] == "open", "the bar is still open", &s)?;
    // Once more: Enter restarts the terminal with it.
    choose(run, "codex", &model)?;
    let s = fresh_state(run)?;
    let old = tab(&s)["id"].clone();
    run.cmd(json!({"do": "type-here", "text": THIRD}))?;
    press(run, "enter")?;
    let s = run.wait_for(
        "the stand-in started with its flag",
        Duration::from_secs(60),
        |s| crate::term::has_row(s, &format!("args: -m {model}")),
    )?;
    // Until it took the text, the old tab stays behind it (a failed start would go back to it).
    check(
        tab_count(&s) == 2
            && s["quick"]["restart"]["old"] == old
            && front(&s)["id"] != old
            && front(&s)["agent"] == "codex"
            && front(&s)["model"] == model,
        &format!(
            "a new tab in front running Codex with {model}, the old one kept ({}, {})",
            front(&s),
            s["quick"]["restart"]
        ),
        &s,
    )?;
    let (s, row) = wait_got(run, 1, THIRD)?;
    println!("  the stand-in read: {row:?}");
    check(
        tab(&s)["agent_live"] == true
            && tab(&s)["agent_settled"] == true
            && picker(&s)["running"] == json!(["codex", model]),
        &format!("Codex runs and takes the bar's texts ({})", tab(&s)),
        &s,
    )?;
    let s = run.wait_for("the old tab closed", WAIT, |s| tab_count(s) == 1)?;
    check(
        s["quick"]["restart"].is_null() && tab(&s)["id"] != old,
        "one tab: the new one",
        &s,
    )?;
    // No hook will come: a card says where its replies are, and the send dot does not wait for one.
    let s = run.wait_for("the replies-in-the-terminal card", WAIT, |s| {
        card_title(s) == "Codex replies in the terminal"
    })?;
    check(
        picker(&s)["noticed"] == tab(&s)["id"],
        "said once for this start",
        &s,
    )?;
    agy_restart(ctx, run)?;
    // A second send: no card this time, and the send dot does not wait for a hook that never comes.
    let cards = fresh_state(run)?["quick"]["cards"].as_u64().unwrap_or(0);
    open_bar(ctx, run, "quick-pick-echo-again")?;
    run.cmd(json!({"do": "type-here", "text": QUIT}))?;
    press(run, "enter")?;
    wait_got(run, 2, QUIT)?;
    let s = run.wait_for("the send dot gone", WAIT, |s| {
        let d = dot(s);
        d["phase"] != "waiting" && d["pending"] == false
    })?;
    check(
        s["quick"]["cards"].as_u64().unwrap_or(0) == cards,
        "no second card",
        &s,
    )?;
    // The stand-in ended (it reads "quit"): the tab runs no agent any more.
    let s = run.wait_for("the agent ended", WAIT, |s| {
        tab(s)["agent"].is_null() && tab(s)["agent_live"] == false
    })?;
    check(picker(&s)["running"].is_null(), "nothing runs", &s)?;
    // Another program in the same shell, with bracketed paste on: never taken for the agent.
    run.key("ctrl+`")?;
    run.wait_for("the panel open", WAIT, |s| s["term"]["open"] == true)?;
    run.cmd(json!({"do": "type-here", "text": OTHER}))?;
    press(run, "enter")?;
    let s = run.wait_for(
        "another program in the shell",
        Duration::from_secs(30),
        |s| tab(s)["shell_child"] == true && tab(s)["bracketed"] == true,
    )?;
    check(
        tab(&s)["agent"].is_null() && tab(&s)["agent_live"] == false,
        &format!("not the agent ({})", tab(&s)),
        &s,
    )?;
    run.key("ctrl+`")?;
    run.wait_for("the panel hidden", WAIT, |s| s["term"]["open"] == false)?;
    open_bar(ctx, run, "quick-pick-other")?;
    run.cmd(json!({"do": "type-here", "text": LAST}))?;
    press(run, "enter")?;
    let s = run.wait_for("the not-connected card", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Antigravity is not connected"
    })?;
    check(
        !sent(&s).iter().any(|t| t == LAST) && s["quick"]["held"].is_null(),
        "nothing written to the other program",
        &s,
    )?;
    check_park(&s)
}

/// Review of PR 52: a model change while a turn runs. Claude Code would queue `/model sonnet` and the text and may take
/// them as one prompt, so both wait for the turn's end: nothing is typed, the tab still runs Opus. The turn's stop
/// hook lets them go, the line first, then the text, and the tab runs Sonnet.
fn queued_model(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    const AFTER: &str = "fb-pick after the turn";
    helper(
        run,
        "page",
        json!({"turn": "start", "prompt": "typedintheterminal"}),
    )?;
    open_bar(ctx, run, "quick-pick-queued")?;
    choose(run, "claude", "sonnet")?;
    run.cmd(json!({"do": "type-here", "text": AFTER}))?;
    press(run, "enter")?;
    run.wait_for("held behind the turn", WAIT, |s| {
        s["quick"]["held_prelude"] == "/model sonnet"
    })?;
    std::thread::sleep(Duration::from_millis(1500));
    let s = fresh_state(run)?;
    check(
        s["quick"]["held"] == AFTER
            && s["quick"]["preludes"] == json!(["/model opus"])
            && tab(&s)["model"] == "opus"
            && s["quick"]["busy"] == true,
        &format!(
            "nothing typed while the turn runs, Opus still ({}, tab {})",
            s["quick"]["preludes"],
            tab(&s)["model"]
        ),
        &s,
    )?;
    helper(run, "turn", json!({"phase": "stop"}))?;
    wait_got(run, 4, "/model sonnet")?;
    let (s, _) = wait_got(run, 5, AFTER)?;
    check(
        s["quick"]["held"].is_null() && tab(&s)["model"] == "sonnet",
        &format!("the line, then the text; Sonnet runs ({})", tab(&s)),
        &s,
    )?;
    Ok(())
}

/// `quick-pick-asks` (2026-12-26): in a running conversation Claude Code asks "Switch model?" after `/model`, and a text
/// pasted into the question is lost. The stand-in asks the same way and swallows all but an Enter: the bar says Yes, and
/// the text comes whole after it.
pub fn pick_asks(ctx: &Ctx) -> Result<(), String> {
    const FIRST: &str = "fb-asks first";
    const SECOND: &str = "fb-asks second";
    const NEVER: &str = "fb-asks never";
    let mut run = Run::start(ctx, &format!("{}/nav-1", ctx.base))?;
    run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    let script = shots_dir(ctx, &run)?.join("fb-asks.js");
    let source = format!(
        "process.stdin.setRawMode(true); let n = 0, b = '', ask = false; const say = s => console.log(s); \
globalThis.mcp = require('child_process').spawn('{}', ['--helper-mcp'], {{ stdio: ['pipe', 'ignore', 'ignore'] }}); \
process.stdin.on('data', d => {{ d = d.toString(); \
if (ask) {{ if (d === '\\r') {{ ask = false; process.stdout.write('\\x1b[2J\\x1b[H'); say('> /model opus'); say('  Set model to Opus'); }} return; }} \
for (const c of d) {{ if (c !== '\\r') {{ b += c; continue; }} n++; \
if (b.includes('/model')) {{ ask = true; say('Switch model?'); say('\\u276f 1. Yes, switch to Opus'); say('  2. No, go back'); }} \
else say('got ' + n + ': ' + b.split('\\x1b').join('^[')); b = ''; }} }}); \
process.stdout.write('\\x1b[?2004h'); setTimeout(() => say('stand-in ready'), 1000);\n",
        exe_path(ctx)
    );
    std::fs::write(&script, source).map_err(|e| format!("{}: {e}", script.display()))?;
    let command = format!("node '{}'", script.to_string_lossy().replace('\\', "/"));
    run.cmd(json!({"do": "term-start", "command": command}))?;
    open_bar(ctx, &mut run, "quick-asks-first")?;
    run.cmd(json!({"do": "type-here", "text": FIRST}))?;
    press(&mut run, "enter")?;
    wait_got(&mut run, 1, FIRST)?;
    open_bar(ctx, &mut run, "quick-asks-model")?;
    choose(&mut run, "claude", "opus")?;
    run.cmd(json!({"do": "type-here", "text": SECOND}))?;
    press(&mut run, "enter")?;
    let (s, _) = wait_got(&mut run, 3, SECOND)?;
    check(
        crate::term::has_row(&s, "Set model to Opus") && tab(&s)["model"] == "opus",
        &format!("the question got its yes ({})", tab(&s)),
        &s,
    )?;
    // A permission prompt opens while a text waits behind its line: no Yes and no text goes into it.
    open_bar(ctx, &mut run, "quick-asks-waits")?;
    choose(&mut run, "claude", "haiku")?;
    run.cmd(json!({"do": "type-here", "text": NEVER}))?;
    press(&mut run, "enter")?;
    run.wait_for("the question again", WAIT, |s| {
        !s["quick"]["after_prelude"].is_null()
    })?;
    helper(&mut run, "notice", json!({"kind": "permission_request"}))?;
    let s = run.wait_for("the text refused", WAIT, |s| {
        s["quick"]["after_prelude"].is_null()
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let last = fresh_state(&mut run)?;
    check(
        !sent(&last).iter().any(|t| t == NEVER) && got(&last, 5).is_none(),
        "nothing went into the prompt",
        &s,
    )?;
    run.quit()
}

/// The terminal's tab in front.
fn front(s: &Value) -> &Value {
    let i = s["term"]["panel"]["active"].as_u64().unwrap_or(0);
    &s["term"]["panel"]["tabs"][usize::try_from(i).unwrap_or(0)]
}

/// The terminal's tabs.
fn tab_count(s: &Value) -> usize {
    s["term"]["panel"]["tabs"].as_array().map_or(0, Vec::len)
}

/// Review of PR 52: a restart whose agent does not start never costs the session that ran. Codex's
/// command is one that does not exist: Enter starts a new tab with it in front of the Claude stand-in's, the text waits,
/// and when no agent came up the new tab closes, the old one (Claude with Sonnet) is in front again, and a card says the
/// agent did not start.
fn restart_fails(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    const NEVER: &str = "fb-pick never";
    let s = fresh_state(run)?;
    let old = tab(&s)["id"].clone();
    run.cmd(json!({"do": "quick-agent-cmd", "agent": "codex", "command": "fb-no-such-agent-e2e"}))?;
    let s = open_bar(ctx, run, "quick-pick-fail")?;
    choose(run, "codex", &first_of(&rows_of(&s), "codex"))?;
    run.wait_for("the restart line", WAIT, |s| picker(s)["pending"] == true)?;
    run.cmd(json!({"do": "type-here", "text": NEVER}))?;
    press(run, "enter")?;
    let s = run.wait_for("the restart under way", WAIT, |s| {
        !s["quick"]["restart"].is_null()
    })?;
    check(
        tab_count(&s) == 2 && s["quick"]["held"] == NEVER,
        &format!("the old tab kept, the text held ({})", s["quick"]),
        &s,
    )?;
    let s = run.wait_for("the did-not-start card", Duration::from_secs(60), |s| {
        card_title(s) == "Codex did not start"
    })?;
    check(
        tab_count(&s) == 1
            && tab(&s)["id"] == old
            && s["quick"]["restart"].is_null()
            && s["quick"]["held"].is_null()
            && !sent(&s).iter().any(|t| t == NEVER)
            && picker(&s)["running"] == json!(["claude", "sonnet"]),
        &format!(
            "the new tab gone, Claude with Sonnet in front again, nothing written ({}, {})",
            tab(&s),
            picker(&s)
        ),
        &s,
    )?;
    Ok(())
}

/// Review of PR 52: an Antigravity model picked while Codex runs: the terminal restarts with Antigravity's stand-in and
/// the model as its start flag, and the text reaches it once it settled; its own "replies are in the terminal" card
/// comes.
fn agy_restart(ctx: &Ctx, run: &mut Run) -> Result<(), String> {
    const FOURTH: &str = "fb-pick fourth";
    let s = fresh_state(run)?;
    let old = tab(&s)["id"].clone();
    let cards = s["quick"]["cards"].as_u64().unwrap_or(0);
    let s = open_bar(ctx, run, "quick-pick-agy-restart")?;
    let model = first_of(&rows_of(&s), "agy");
    choose(run, "agy", &model)?;
    let s = run.wait_for("the restart line", WAIT, |s| picker(s)["pending"] == true)?;
    check(
        picker(&s)["note"] == "Restarts the terminal with Antigravity" && picker(&s)["icon"] == 2,
        &format!("the restart line names it ({})", picker(&s)["note"]),
        &s,
    )?;
    run.cmd(json!({"do": "type-here", "text": FOURTH}))?;
    press(run, "enter")?;
    let flag = format!("args: --model {model}");
    run.wait_for(
        "Antigravity's stand-in with --model",
        Duration::from_secs(60),
        |s| crate::term::has_row(s, &flag),
    )?;
    let (s, _) = wait_got(run, 1, FOURTH)?;
    check(
        front(&s)["agent"] == "agy" && front(&s)["model"] == model && front(&s)["id"] != old,
        &format!("a new tab runs Antigravity with {model} ({})", front(&s)),
        &s,
    )?;
    let s = run.wait_for("Antigravity's own card, one tab", WAIT, |s| {
        card_title(s) == "Antigravity replies in the terminal" && tab_count(s) == 1
    })?;
    check(
        s["quick"]["cards"].as_u64().unwrap_or(0) > cards,
        "a card for this start",
        &s,
    )?;
    Ok(())
}

/// The stand-in ends when it reads this.
const QUIT: &str = "fb-pick quit";
/// A program that is no agent: bracketed paste on, then it waits.
const OTHER: &str = "node -e \"process.stdout.write(String.fromCharCode(27) + '[?2004h'); setInterval(() => {}, 1000)\"";
/// The text that must not reach it.
const LAST: &str = "fb-pick last";
