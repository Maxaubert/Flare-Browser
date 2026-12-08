//! The quick message's look and the bars' backgrounds (`docs/quick-message.md`, plan steps 1 to 4).
//!
//! - `quick-face-look`: the four mood faces (SVG), the excited face's sparkles and the Read all button (empty, half
//!   full, full) are drawn by this build's renderer: each face's colour and the button's purples are in a snapshot.
//!   The shot is written (`--shots <folder>` keeps it as `quick-face-look.png`).
//! - `backdrop-blur`: with the search bar's background set to Blur in `settings.json`, Ctrl+L opens the centered bar
//!   over a blurred still: the blur is made once, its cover goes over the page area before the view hides
//!   ("covered"), and the bar shows. Set back to Dim on the settings card (saved to `settings.json`), the next open
//!   makes no blur. Shots of both (`backdrop-blur.png`, `backdrop-dim.png`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::tabs::{WAIT, check, front_title};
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

fn omni_shown(s: &Value) -> bool {
    let o = &s["omni"];
    o["state"] == "open"
        && o["drawn"] == true
        && s["overlay"]["phase"] == "still"
        && s["overlay"]["still_shown"] == true
        && o["shown"].as_f64().unwrap_or(0.0) >= 0.999
}

fn made(s: &Value) -> u64 {
    s["still_blur"]["made"].as_u64().unwrap_or(0)
}

fn last_hide(s: &Value) -> String {
    s["overlay"]["hides"]
        .as_array()
        .and_then(|h| h.last())
        .and_then(|h| h[1].as_str())
        .unwrap_or_default()
        .to_string()
}

/// `backdrop-blur`.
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
    // The parked window draws (and so runs the bar's entrance) only for a shot: the shot waits for that.
    run.wait_for("the bar over the blurred still", WAIT, |s| {
        s["omni"]["state"] == "open"
            && s["overlay"]["phase"] == "still"
            && made(s) == 1
            && s["still_blur"]["wanted"] == true
    })?;
    let s = shot_until(ctx, &mut run, "backdrop-blur", omni_shown)?;
    check(
        last_hide(&s) == "covered",
        &format!(
            "the blurred still's cover went over the page before the view hid ({})",
            s["overlay"]["hides"]
        ),
        &s,
    )?;
    check(made(&s) == 1, "one blur for one still", &s)?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    let s = run.wait_for("the bar closed, the page live", WAIT, |s| {
        s["omni"]["state"] == "closed" && s["overlay"]["phase"] == "live"
    })?;
    check(
        s["still_blur"]["wanted"] == false,
        "no blur wanted once closed",
        &s,
    )?;
    // Back to Dim on the settings card: saved, and the next open makes no blur.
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
    run.key("ctrl+l")?;
    run.wait_for("the bar over the dimmed still", WAIT, |s| {
        s["omni"]["state"] == "open" && s["overlay"]["phase"] == "still"
    })?;
    let s = shot_until(ctx, &mut run, "backdrop-dim", omni_shown)?;
    check(
        made(&s) == 1 && s["still_blur"]["wanted"] == false,
        "no blur for Dim",
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    let s = run.wait_for("the bar closed again", WAIT, |s| {
        s["omni"]["state"] == "closed" && s["overlay"]["phase"] == "live"
    })?;
    check_park(&s)?;
    run.quit()
}
