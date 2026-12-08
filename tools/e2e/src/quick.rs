//! The quick message's look and the bars' backgrounds (`docs/quick-message.md`, plan steps 1 to 4).
//!
//! - `quick-face-look`: the four mood faces (SVG), the excited face's sparkles and the Read all button (empty, half
//!   full, full) are drawn by this build's renderer: each face's colour and the button's purples are in a snapshot.
//!   The shot is written (`--shots <folder>` keeps it as `quick-face-look.png`).
//! - `backdrop-blur`: with the search bar's background set to Blur in `settings.json`, Ctrl+L opens the centered bar
//!   over a blurred still: the blur is made once, its cover goes over the page area before the view hides
//!   ("covered"), and the bar shows. Set back to Dim on the settings card (saved to `settings.json`), the next open
//!   makes no blur. Shots of both (`backdrop-blur.png`, `backdrop-dim.png`).
//! - `quick-bar-probe` (plan steps 5 and 6): the quick message bar's look, its lines, Escape, and the send's gates
//!   with no session and with a bare shell (see [`bar_probe`]).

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

fn quick_shown(s: &Value) -> bool {
    let q = &s["quick"];
    q["state"] == "open"
        && q["drawn"] == true
        && s["overlay"]["phase"] == "still"
        && q["shown"].as_f64().unwrap_or(0.0) >= 0.999
}

fn quick_closed(s: &Value) -> bool {
    s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "live"
}

fn card_title(s: &Value) -> String {
    s["quick"]["card"]["title"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// `quick-bar-probe`: Ctrl+Space through the window's own key path opens the quick message bar over the still with
/// its field holding the keys (shot `quick-bar.png`); Shift+Enter makes new lines and the pill grows to 4 lines at
/// most (`quick-bar-lines.png`); Escape closes it and the page is live. With no session and no stand-in to start, a
/// send asks for the "not running" card and writes nothing. In a bare shell (no bracketed paste) a send writes
/// nothing either: the text never runs as a command.
pub fn bar_probe(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/nav-1", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            json!({"overlay_backdrop": {"search": "dim", "quick": "both"}}).to_string(),
        )
    })?;
    let s = run.wait_for("the page fb-e2e nav 1", Duration::from_secs(45), |s| {
        front_title(s, "fb-e2e nav 1")
    })?;
    check_park(&s)?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    // Both: the still is blurred (its own settings row) and dimmed.
    run.wait_for("the quick bar over the blurred still", WAIT, |s| {
        s["quick"]["state"] == "open"
            && s["overlay"]["phase"] == "still"
            && made(s) == 1
            && s["still_blur"]["wanted"] == true
    })?;
    let s = shot_until(ctx, &mut run, "quick-bar", quick_shown)?;
    check(s["quick"]["focused"] == true, "its field has the keys", &s)?;
    let b = &s["quick"]["box"];
    let h = b[3].as_f64().unwrap_or(0.0);
    check(
        (h - 52.0).abs() < 1.0 && b[2].as_f64().unwrap_or(0.0) > 300.0,
        &format!("a one-line pill ({b})"),
        &s,
    )?;
    check(s["term"]["open"] != true, "the terminal stays closed", &s)?;
    run.cmd(json!({"do": "type-here", "text": "Find this cheaper"}))?;
    for line in ["two", "three", "four", "five"] {
        run.cmd(json!({"do": "chord", "key": "shift+enter"}))?;
        run.cmd(json!({"do": "type-here", "text": line}))?;
    }
    let s = shot_until(ctx, &mut run, "quick-bar-lines", |s| {
        s["quick"]["text"]
            .as_str()
            .is_some_and(|t| t.ends_with("five"))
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
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    let s = run.wait_for("the bar closed, the page live", WAIT, quick_closed)?;
    check(
        s["quick"]["sent"].as_array().is_some_and(Vec::is_empty),
        "Escape sent nothing",
        &s,
    )?;
    // No session and no stand-in: the card, nothing written, no terminal made.
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    let s = shot_until(ctx, &mut run, "quick-bar-again", quick_shown)?;
    check(s["quick"]["text"] == "", "it opens empty", &s)?;
    run.cmd(json!({"do": "type-here", "text": "hello"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the card, the page live", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Claude is not running"
    })?;
    check(
        s["quick"]["sent"].as_array().is_some_and(Vec::is_empty) && s["term"]["made"] == false,
        "nothing written and no terminal started",
        &s,
    )?;
    // A bare shell: no bracketed paste, so a send writes nothing.
    run.key("ctrl+`")?;
    let s = run.wait_for("the shell's prompt", Duration::from_secs(90), |s| {
        crate::term::shell_ready(s)
    })?;
    let tab = &s["term"]["panel"]["tabs"][0];
    println!("  a bare shell's bracketed paste: {}", tab["bracketed"]);
    check(
        tab["bracketed"] == false,
        &format!(
            "a bare shell prompt has no bracketed paste ({})",
            tab["bracketed"]
        ),
        &s,
    )?;
    run.key("ctrl+`")?;
    run.wait_for("the panel hidden", WAIT, |s| s["term"]["open"] == false)?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    shot_until(ctx, &mut run, "quick-bar-shell", quick_shown)?;
    run.cmd(json!({"do": "type-here", "text": "echo fb-quick-bad"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the card again", WAIT, |s| {
        quick_closed(s) && s["quick"]["cards"].as_u64().unwrap_or(0) >= 2
    })?;
    check(
        card_title(&s) == "Claude is not running"
            && s["quick"]["sent"].as_array().is_some_and(Vec::is_empty),
        "the shell got nothing",
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(600));
    let s = run.wait_for("a state", WAIT, |_| true)?;
    check(
        !crate::term::screen(&s)
            .iter()
            .any(|r| r.contains("fb-quick-bad")),
        "the text never reached the shell",
        &s,
    )?;
    // A program that asks for bracketed paste (a stand-in for the AI tool: the shell is told to ask) gets the text as
    // one paste and Enter: the bar pinches to a dot and the panel stays closed.
    run.key("ctrl+`")?;
    crate::term::run_line(
        &mut run,
        "[Console]::Write([char]27 + '[?2004h'); 'fb-bp' + '-on'",
        "fb-bp-on",
    )?;
    let s = run.wait_for("bracketed paste on", WAIT, |s| {
        s["term"]["panel"]["tabs"][0]["bracketed"] == true
    })?;
    check_park(&s)?;
    run.key("ctrl+`")?;
    run.wait_for("the panel hidden", WAIT, |s| s["term"]["open"] == false)?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    shot_until(ctx, &mut run, "quick-bar-send", quick_shown)?;
    run.cmd(json!({"do": "type-here", "text": "echo fb-quick-ok"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = shot_until(ctx, &mut run, "quick-bar-pinch", |s| {
        s["quick"]["sent_motion"] == true
    })?;
    println!(
        "  pinch shot at {} of the pinch, label {:?}",
        s["quick"]["pinched"], s["quick"]["label"]
    );
    let s = run.wait_for("the text written, the bar gone", WAIT, |s| {
        quick_closed(s)
            && s["quick"]["sent"]
                .as_array()
                .is_some_and(|a| a.iter().any(|t| t == "echo fb-quick-ok"))
    })?;
    check(s["term"]["open"] != true, "the terminal stayed closed", &s)?;
    let got = run.wait_for("the shell ran it", WAIT, |s| {
        crate::term::screen(s)
            .iter()
            .any(|r| r.trim() == "fb-quick-ok")
    });
    let last = run.wait_for("a state", WAIT, |_| true)?;
    println!("  screen after the send: {:#?}", crate::term::screen(&last));
    got?;
    check_park(&last)?;
    run.quit()
}
