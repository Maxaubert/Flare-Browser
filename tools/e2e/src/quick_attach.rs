//! What goes along with a quick message, and the saved prompts (`docs/quick-message.md` 2.9).
//!
//! - `quick-attach-selection`: the text selected on the page is on a chip over the bar and in the message the stand-in
//!   gets, between the helper's fence; a password field's is not; a removed or sent one does not come back; a command
//!   goes alone.
//! - `quick-attach-pick`: Alt+P hides the bar and holds the page still, the element under the pointer is outlined, a
//!   click takes it with its text, selector and picture and the bar is back with its text and pick; Escape only goes
//!   back; the page itself gets no pointer or key.
//! - `quick-attach-focus` (hidden desktop only): the keys leave the bar for the window while an element is picked, so
//!   Escape works, and are the field's again after it.
//! - `quick-prompts`: saved prompts by `/name` in the bar, kept in `settings.json`.

use std::time::Duration;

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::quick::{
    chord, click, fresh_state, lines, open_bar, press, quick_closed, quick_shot_until, sent,
};
use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run, check_park};

const BEGIN: &str = "BEGIN PAGE CONTENT (from";
const END: &str = "END PAGE CONTENT";
const TITLE: &str = "fb-e2e pick";

fn attach(s: &Value) -> &Value {
    &s["quick"]["attach"]
}

fn chip(s: &Value) -> &str {
    attach(s)["chip"].as_str().unwrap_or_default()
}

/// The bar's shot `name` once `done` holds and the bar is drawn at its full strength. Taken once more then: the shot
/// that `done` was read after may be of the open's last step.
fn shot(
    ctx: &Ctx,
    run: &mut Run,
    name: &str,
    done: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let whole = |s: &Value| {
        s["quick"]["shown"] == 1.0
            && s["quick"]["window"]["motion"] == "still"
            && attach(s)["strength"] == 1.0
            && done(s)
    };
    quick_shot_until(ctx, run, name, whole)?;
    quick_shot_until(ctx, run, name, whole)
}

/// A run on the page `/pick`, with a stand-in for the AI tool as what a send starts.
fn start(ctx: &Ctx) -> Result<Run, String> {
    let mut run = Run::start(ctx, &format!("{}/pick", ctx.base))?;
    run.wait_for("the page", Duration::from_secs(45), |s| {
        front_title(s, TITLE)
    })?;
    // The launch's background start of a terminal is over by then (see `quick-send`).
    std::thread::sleep(Duration::from_secs(2));
    let s = run.cmd(json!({"do": "term-start", "index": 4, "command": lines(ctx)}))?;
    check_park(&s)?;
    Ok(run)
}

/// Types `text` and sends it; the last text written into the terminal once there are `n`.
fn send(run: &mut Run, text: &str, n: usize) -> Result<String, String> {
    if !text.is_empty() {
        run.cmd(json!({"do": "type-here", "text": text}))?;
    }
    press(run, "enter")?;
    let s = run.wait_for(&format!("text {n} written"), WAIT, |s| sent(s).len() >= n)?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    Ok(sent(&s).last().cloned().unwrap_or_default())
}

fn one_fence(said: &str) -> bool {
    said.matches(BEGIN).count() == 1 && said.matches(END).count() == 1
}

/// `quick-attach-selection`.
pub fn selection(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    // Nothing selected: no chip.
    open_bar(ctx, &mut run, "attach-none")?;
    std::thread::sleep(Duration::from_millis(500));
    let s = press(&mut run, "a")?;
    check(chip(&s).is_empty(), "no chip with nothing selected", &s)?;
    press(&mut run, "backspace")?;
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;

    // Selected text, with the fence's own words and a file mention in it.
    let select = "getSelection().selectAllChildren(document.getElementById('words')); 1";
    run.script(false, select)?;
    chord(&mut run, "ctrl+space")?;
    let s = shot(ctx, &mut run, "attach-selection", |s| {
        chip(s).starts_with("The delivery takes") && s["quick"]["shown"] == 1.0
    })?;
    check(
        s["quick"]["window"]["hit"]["in_att"] == true,
        "the chip takes the pointer",
        &s,
    )?;
    let said = send(&mut run, "what does this mean?", 1)?;
    check(
        said.starts_with("what does this mean?\n\nAttached from the page")
            && one_fence(&said)
            && said.contains("Title: \"fb-e2e pick\"")
            && said.contains("The delivery takes three days.")
            && said.contains("ask @ notes.md"),
        &format!("the words, then the fenced selection ({said:?})"),
        &fresh_state(&mut run)?,
    )?;
    let s = run.wait_for("the stand-in read it", WAIT, |s| {
        crate::term::screen(s)
            .iter()
            .any(|r| r.contains("what does this mean?"))
    })?;
    check(
        attach(&s)["list"].as_array().is_some_and(Vec::is_empty),
        "the chip went with the message",
        &s,
    )?;

    // The same selection does not come back by itself; another one does, and its x and Backspace take it away.
    chord(&mut run, "ctrl+space")?;
    std::thread::sleep(Duration::from_millis(600));
    let s = press(&mut run, "a")?;
    check(
        chip(&s).is_empty(),
        "a sent selection does not come back",
        &s,
    )?;
    press(&mut run, "backspace")?;
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    run.script(
        false,
        "getSelection().selectAllChildren(document.getElementById('buy')); 1",
    )?;
    chord(&mut run, "ctrl+space")?;
    let s = shot(ctx, &mut run, "attach-again", |s| {
        chip(s) == "Buy now" && s["quick"]["shown"] == 1.0
    })?;
    // This chip is short: the page beside it, over the bar's middle, keeps its own pointer.
    check(
        s["quick"]["window"]["hit"]["in_att"] == true
            && s["quick"]["window"]["hit"]["above_pill"] == false,
        "only the chip takes the pointer",
        &s,
    )?;
    // A command goes alone: the chip hides while one is typed.
    run.cmd(json!({"do": "type-here", "text": "/clear"}))?;
    run.wait_for("no chip on a command", WAIT, |s| chip(s).is_empty())?;
    let said = send(&mut run, "", 2)?;
    check(
        said == "/clear",
        "a command goes alone",
        &fresh_state(&mut run)?,
    )?;
    chord(&mut run, "ctrl+space")?;
    shot(ctx, &mut run, "attach-again", |s| {
        chip(s) == "Buy now" && s["quick"]["shown"] == 1.0
    })?;
    click(&mut run, "attach-x", 0)?;
    let s = run.wait_for("the chip gone", WAIT, |s| chip(s).is_empty())?;
    check(s["quick"]["state"] == "open", "the bar stays", &s)?;
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;

    // A password field's text is never read.
    run.script(false, "document.getElementById('pw').select(); 1")?;
    let asks = attach(&fresh_state(&mut run)?)["asks"]
        .as_u64()
        .unwrap_or(0);
    chord(&mut run, "ctrl+space")?;
    let s = run.wait_for("the page asked", WAIT, |s| {
        attach(s)["asks"].as_u64().unwrap_or(0) > asks
    })?;
    check(
        attach(&s)["list"].as_array().is_some_and(Vec::is_empty) && !s.to_string().contains("hush"),
        "nothing of a password field",
        &s,
    )?;
    run.quit()
}

/// `quick-attach-pick`.
pub fn pick(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    run.script(
        false,
        "window.heard = 0; for (const k of ['pointermove','mousedown','click','keydown']) \
         addEventListener(k, () => window.heard++, true); 1",
    )?;
    open_bar(ctx, &mut run, "pick-bar")?;
    chord(&mut run, "ctrl+m")?;
    press(&mut run, "down")?;
    press(&mut run, "enter")?;
    let s = run.cmd(json!({"do": "type-here", "text": "is this good?"}))?;
    let model = s["quick"]["picker"]["model"].clone();
    check(
        model != "default" && !model.is_null(),
        "a model is picked",
        &s,
    )?;

    // Escape: back in the bar with nothing picked.
    chord(&mut run, "alt+p")?;
    let s = run.wait_for("the page stands still", WAIT, |s| {
        attach(s)["ready"] == true
    })?;
    check(
        s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "still",
        "the bar is hidden",
        &s,
    )?;
    press(&mut run, "escape")?;
    let back = |s: &Value| {
        s["quick"]["state"] == "open"
            && attach(s)["picking"] == false
            && s["overlay"]["phase"] == "live"
    };
    let s = run.wait_for("the bar back", WAIT, back)?;
    check(
        s["quick"]["text"] == "is this good?"
            && s["quick"]["picker"]["model"] == model
            && chip(&s).is_empty(),
        "with its text and its pick, and nothing attached",
        &s,
    )?;

    // The button; the element under the pointer is outlined.
    shot(ctx, &mut run, "pick-bar-again", |s| {
        s["quick"]["shown"] == 1.0
    })?;
    click(&mut run, "pick", 0)?;
    run.wait_for("the page stands still", WAIT, |s| {
        attach(s)["ready"] == true
    })?;
    // The button's middle, in thousandths of the page.
    let at = run.script(
        false,
        "(() => { const r = document.getElementById('buy').getBoundingClientRect(); \
         return [(r.left + r.width / 2) / innerWidth, (r.top + r.height / 2) / innerHeight, \
         r.width / innerWidth]; })()",
    )?;
    let share = |i: usize| at[i].as_f64().unwrap_or(0.0);
    let (x, y) = (
        (share(0) * 1000.0).round() as u64,
        (share(1) * 1000.0).round() as u64,
    );
    run.cmd(json!({"do": "pick-at", "x": x, "y": y}))?;
    let s = run.wait_for("the outline", WAIT, |s| {
        attach(s)["label"] == "button \"Buy now\""
    })?;
    let page_w = s["overlay"]["page"][2]
        .as_f64()
        .or_else(|| s["layout"]["page_w"].as_f64());
    let (w, all) = (
        attach(&s)["box"][2].as_f64().unwrap_or(0.0),
        page_w.unwrap_or(0.0),
    );
    println!(
        "  the outline is {w} px of {all}, the share {:.4}; {} ms after the pointer",
        share(2),
        attach(&s)["hover_ms"]
    );
    check(w > 50.0, "the outline has the element's size", &s)?;
    let outline = shots_dir(ctx, &run)?.join("pick-outline.png");
    let s = run.cmd(json!({"do": "snapshot", "path": outline.to_string_lossy()}))?;
    check(s["snapshot"]["error"].is_null(), "a picture of it", &s)?;

    // The click takes it, and the bar is back with its text.
    run.cmd(json!({"do": "pick-at", "x": x, "y": y, "click": true}))?;
    let s = run.wait_for("the element on the chip", WAIT, |s| {
        back(s) && chip(s) == "button \"Buy now\"" && attach(s)["list"][0]["picture"].is_string()
    })?;
    let a = &attach(&s)["list"][0];
    check(
        a["selector"] == "#buy"
            && s["quick"]["text"] == "is this good?"
            && s["quick"]["picker"]["model"] == model,
        "its selector, and the bar as it was",
        &s,
    )?;
    let picture = a["picture"].as_str().unwrap_or_default().to_string();
    let (iw, ih, orange) = orange_of(&picture)?;
    check(
        orange > 0.5 && iw > 50 && ih > 20,
        &format!("the picture is the element's ({iw} x {ih}, {orange:.2} its colour)"),
        &s,
    )?;
    let heard = run.script(false, "window.heard")?;
    check(heard == 0, "the page got no pointer and no key", &s)?;
    shot(ctx, &mut run, "pick-chip", |s| {
        s["quick"]["shown"] == 1.0 && s["quick"]["attach"]["chip"] == "button \"Buy now\""
    })?;
    let said = send(&mut run, "", 1)?;
    let want = format!("Picture of the element: {}", picture.replace('\\', "/"));
    check(
        said.starts_with("is this good?\n\nAttached")
            && one_fence(&said)
            && said.contains("Selector: \"#buy\"")
            && said.ends_with(&want),
        &format!("the message has the element ({said:?})"),
        &fresh_state(&mut run)?,
    )?;

    // From a blurred page at 150 %, over the sharp one: the same element, its box and picture larger.
    run.cmd(json!({"do": "backdrop", "row": "quick", "index": 2}))?;
    for _ in 0..4 {
        run.key("ctrl+plus")?;
    }
    std::thread::sleep(Duration::from_millis(500));
    chord(&mut run, "ctrl+space")?;
    shot(ctx, &mut run, "pick-bar-blur", |s| {
        s["quick"]["shown"] == 1.0 && s["overlay"]["phase"] == "still"
    })?;
    chord(&mut run, "alt+p")?;
    run.wait_for("the page stands still", WAIT, |s| {
        attach(s)["ready"] == true
    })?;
    run.cmd(json!({"do": "pick-at", "x": 250, "y": 200}))?;
    let s = run.wait_for("the outline", WAIT, |s| {
        attach(s)["label"] == "button \"Buy now\""
    })?;
    let bigger = attach(&s)["box"][2].as_f64().unwrap_or(0.0);
    check(
        bigger > w * 1.3,
        &format!("the outline grew with the page ({w} to {bigger})"),
        &s,
    )?;
    run.cmd(json!({"do": "pick-at", "x": 250, "y": 200, "click": true}))?;
    let s = run.wait_for("the element on the chip", WAIT, |s| {
        s["quick"]["state"] == "open" && attach(s)["list"][0]["picture"].is_string()
    })?;
    let picture = attach(&s)["list"][0]["picture"]
        .as_str()
        .unwrap_or_default();
    let (iw, ih, orange) = orange_of(picture)?;
    check(
        orange > 0.5 && f64::from(iw) > w * 1.3,
        &format!("a sharp, larger picture ({iw} x {ih}, {orange:.2} its colour)"),
        &s,
    )?;
    run.quit()
}

/// `quick-attach-focus`.
pub fn focus(ctx: &Ctx) -> Result<(), String> {
    let flags = vec!["--e2e-focus".into()];
    let mut run = Run::start_with(ctx, &format!("{}/pick", ctx.base), &flags, |_| Ok(()))?;
    run.wait_for("the page", Duration::from_secs(45), |s| {
        front_title(s, TITLE)
    })?;
    // The page has the keys first, and the bar's own key comes as Windows sends it.
    run.script(false, "document.getElementById('buy').focus(); 1")?;
    std::thread::sleep(Duration::from_millis(300));
    run.cmd(json!({"do": "os-key", "key": "ctrl+space"}))?;
    // Drawn whole too: before that the test's keys go to the main window.
    run.wait_for("the field has the keys", WAIT, |s| {
        s["quick"]["shown"] == 1.0 && s["quick"]["focused"] == true
    })?;
    run.cmd(json!({"do": "type-here", "text": "kept"}))?;
    for key in ["escape", "front-key"] {
        chord(&mut run, "alt+p")?;
        let s = run.wait_for("the page stands still", WAIT, |s| {
            attach(s)["ready"] == true
        })?;
        check(
            s["quick"]["window"]["shown"] == false && s["quick"]["keys_at"] == "Window Class",
            &format!(
                "the keys are the window's, never the page's ({})",
                s["quick"]["keys_at"]
            ),
            &s,
        )?;
        // Escape, then the bar's own key as Windows hands it to the window in front.
        if key == "escape" {
            press(&mut run, key)?;
        } else {
            run.cmd(json!({"do": key}))?;
        }
        run.wait_for("the field has the keys again", WAIT, |s| {
            s["quick"]["shown"] == 1.0
                && s["quick"]["focused"] == true
                && attach(s)["picking"] == false
                && s["quick"]["text"] == "kept"
        })?;
    }
    run.quit()
}

/// The size of the PNG at `path` and the share of it in the button's colour (#c06020).
fn orange_of(path: &str) -> Result<(u32, u32, f64), String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut r = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .map_err(|e| format!("{path}: {e}"))?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("the picture's size")?];
    let info = r.next_frame(&mut buf).map_err(|e| format!("{path}: {e}"))?;
    let step = info.color_type.samples();
    let all = buf[..info.buffer_size()].chunks(step);
    let n = all.len();
    let near = |a: u8, b: u8| a.abs_diff(b) < 24;
    let hit = all
        .filter(|p| near(p[0], 0xc0) && near(p[1], 0x60) && near(p[2], 0x20))
        .count();
    Ok((info.width, info.height, hit as f64 / n.max(1) as f64))
}

/// `quick-prompts`.
pub fn prompts(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let typed = "summary: Sum up this page.\nsimple: Explain this\n  in plain words.\nno text here";
    let s = run.cmd(json!({"do": "quick-prompts", "text": typed}))?;
    let saved = &s["settings"]["prompts"];
    check(
        saved["list"].as_array().map(Vec::len) == Some(2)
            && saved["note"].as_str().is_some_and(|n| n.contains("Line 4")),
        &format!("two are saved and the wrong line is named ({saved})"),
        &s,
    )?;
    let file = run.profile().join("settings.json");
    let t0 = std::time::Instant::now();
    loop {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        if v["quick_message"]["prompts"][1]["text"] == "Explain this\nin plain words." {
            break;
        }
        if t0.elapsed() > WAIT {
            return Err(format!("the prompts are not in settings.json: {text}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    open_bar(ctx, &mut run, "prompts-bar")?;
    let menu = |s: &Value| s["quick"]["picker"]["menu"].as_i64().unwrap_or(-1);
    run.cmd(json!({"do": "type-here", "text": "/s"}))?;
    let s = shot(ctx, &mut run, "prompts-menu", |s| menu(s) == 3)?;
    check(
        s["quick"]["window"]["hit"]["in_menu_row"] == true,
        "the menu's rows take the pointer",
        &s,
    )?;
    // Escape closes the menu only, and it stays closed for this text.
    press(&mut run, "escape")?;
    let s = run.cmd(json!({"do": "type-here", "text": "i"}))?;
    check(
        menu(&s) == 0 && s["quick"]["state"] == "open",
        "Escape closes the menu, not the bar",
        &s,
    )?;
    for _ in 0..3 {
        press(&mut run, "backspace")?;
    }
    run.cmd(json!({"do": "type-here", "text": "/si"}))?;
    run.wait_for("the menu again", WAIT, |s| menu(s) == 3)?;
    press(&mut run, "enter")?;
    let s = run.wait_for("the prompt in the field", WAIT, |s| {
        s["quick"]["text"] == "Explain this\nin plain words."
    })?;
    check(
        menu(&s) == 0 && sent(&s).is_empty(),
        "it is there to send, not sent",
        &s,
    )?;
    let said = send(&mut run, " Thanks", 1)?;
    check(
        said == "Explain this\nin plain words. Thanks",
        &format!("the caret was after it ({said:?})"),
        &fresh_state(&mut run)?,
    )?;
    run.quit()
}
