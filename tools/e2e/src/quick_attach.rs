//! What goes along with a quick message, and the saved prompts (`docs/quick-message.md` 2.9).
//!
//! - `quick-attach-selection`: the text selected on the page is on a chip over the bar and in the message the stand-in
//!   gets, between the helper's fence; a password field's is not; a removed or sent one does not come back; a command
//!   goes alone.
//! - `quick-attach-pick`: Alt+P hides the bar and holds the page still, the element under the pointer is outlined, a
//!   click takes it with its text, selector and picture and the bar is back with its text and pick; Escape only goes
//!   back; the page itself gets no pointer or key.
//! - `quick-attach-again`: the same text selected anew is attached again, a slow answer of another tab is not, a page
//!   that was reloaded under the open bar still gives its selection, and a cut text is said to be cut.
//! - `quick-attach-ends`: the page scrolls while an element is picked, the arrow keys and Enter pick one, a pick left
//!   for the address field ends with the bar closed, one whose page changes says so, and the pictures go with "Clear
//!   browsing data" and the quit.
//! - `quick-attach-scroll-click`: a click right after the wheel, while the page is live for the scroll, takes the element
//!   there and never reaches the page.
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
    let back =
        |s: &Value| bar_open(s) && attach(s)["picking"] == false && s["overlay"]["phase"] == "live";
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
        bar_open(s) && attach(s)["list"][0]["picture"].is_string()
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

/// Opens the bar and waits for the answer to its question; then closes it, giving the state it had.
fn asked(run: &mut Run) -> Result<Value, String> {
    let asks = |s: &Value| attach(s)["asks"].as_u64().unwrap_or(0);
    let before = asks(&fresh_state(run)?);
    chord(run, "ctrl+space")?;
    let s = run.wait_for("the page asked", WAIT, |s| {
        asks(s) > before && s["quick"]["shown"] == 1.0
    })?;
    press(run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    Ok(s)
}

/// `quick-attach-again`.
pub fn again(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let select = "getSelection().selectAllChildren(document.getElementById('buy')); 1";
    run.script(false, select)?;
    chord(&mut run, "ctrl+space")?;
    shot(ctx, &mut run, "attach-buy", |s| chip(s) == "Buy now")?;
    // The agent's name over its icon stays clear of the chip.
    click(&mut run, "hover-agent", 0)?;
    shot(ctx, &mut run, "attach-tip", |s| {
        s["quick"]["picker"]["tip_shown"] == true
    })?;
    press(&mut run, "backspace")?;
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    let s = asked(&mut run)?;
    check(chip(&s).is_empty(), "one taken off stays away", &s)?;
    // Nothing selected, then the same text: the person chose it again, with no open of the bar in between.
    run.script(false, "getSelection().removeAllRanges(); 1")?;
    std::thread::sleep(Duration::from_millis(100));
    run.script(false, select)?;
    let s = asked(&mut run)?;
    check(chip(&s) == "Buy now", "the same text selected anew", &s)?;

    // Most of a long text's first part is blanks: what is left is short, and still said to be a part.
    run.script(
        false,
        "(() => { const p = document.createElement('pre'); p.id = 'long'; \
         p.textContent = ('word' + ' '.repeat(60) + '\\n').repeat(800); document.body.append(p); \
         getSelection().selectAllChildren(p); return 1; })()",
    )?;
    let s = asked(&mut run)?;
    let a = &attach(&s)["list"][0];
    check(
        a["cut"] == true
            && a["text"].as_str().is_some_and(|t| t.len() < 3000)
            && chip(&s).starts_with("Only the start: word"),
        &format!("a cut text is said to be cut ({})", chip(&s)),
        &s,
    )?;

    // This page is busy as it is asked; the bar opens on another tab before it answers.
    run.script(
        false,
        "setTimeout(() => { const t = Date.now(); while (Date.now() - t < 2500); }, 50); 1",
    )?;
    std::thread::sleep(Duration::from_millis(150));
    chord(&mut run, "ctrl+space")?;
    std::thread::sleep(Duration::from_millis(100));
    press(&mut run, "escape")?;
    run.cmd(json!({"do": "new-tab"}))?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
    run.wait_for("the other tab", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    chord(&mut run, "ctrl+space")?;
    std::thread::sleep(Duration::from_millis(3000));
    let s = fresh_state(&mut run)?;
    check(
        attach(&s)["list"].as_array().is_some_and(Vec::is_empty) && s["quick"]["state"] == "open",
        "nothing of the other tab",
        &s,
    )?;
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    run.cmd(json!({"do": "address", "text": format!("{}/shop/slow", ctx.base)}))?;
    run.wait_for("the slow page", WAIT, |s| {
        front_title(s, "fb-e2e shop slow")
    })?;

    // The bar opens while a reload is on its way: the next open still gets what is selected in the new page.
    run.key("ctrl+r")?;
    std::thread::sleep(Duration::from_millis(300));
    asked(&mut run)?;
    run.wait_for("the reload is done", WAIT, |s| {
        s["bar"]["loading"] == false && front_title(s, "fb-e2e shop slow")
    })?;
    std::thread::sleep(Duration::from_millis(300));
    run.script(false, "getSelection().selectAllChildren(document.body); 1")?;
    let s = asked(&mut run)?;
    check(
        chip(&s).starts_with("The slow page"),
        &format!("the new page's selection ({})", chip(&s)),
        &s,
    )?;
    run.quit()
}

/// The bar is open and its window is there: only then the keys go to it.
fn bar_open(s: &Value) -> bool {
    s["quick"]["state"] == "open" && s["quick"]["window"]["shown"] == true
}

/// `quick-attach-ends`.
pub fn ends(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let ready = |s: &Value| attach(s)["ready"] == true;
    let back = |s: &Value| bar_open(s) && attach(s)["picking"] == false;
    let begin = |run: &mut Run| {
        chord(run, "alt+p")?;
        run.wait_for("the page stands still", WAIT, ready)
    };
    open_bar(ctx, &mut run, "ends-bar")?;
    run.cmd(json!({"do": "type-here", "text": "kept"}))?;
    begin(&mut run)?;
    // Only what is seen names an element: no script and nothing hidden.
    let at = run.script(
        false,
        "(() => { const r = document.getElementById('card').getBoundingClientRect(); \
         return [(r.left + r.width - 20) / innerWidth, (r.top + r.height - 10) / innerHeight]; })()",
    )?;
    let to = |i: usize| (at[i].as_f64().unwrap_or(0.0) * 1000.0).round() as u64;
    run.cmd(json!({"do": "pick-at", "x": to(0), "y": to(1)}))?;
    run.wait_for("the card's name", WAIT, |s| {
        attach(s)["label"] == "part of the page \"Blue mug\""
    })?;

    // The pointer leaves the page before a slow answer comes: that outlines nothing.
    run.script(
        false,
        // (A hidden page's timers run late; its messages do not.)
        "(() => { const c = new MessageChannel(); c.port1.onmessage = () => { \
         const t = Date.now(); while (Date.now() - t < 1500); }; c.port2.postMessage(0); return 1; })()",
    )?;
    std::thread::sleep(Duration::from_millis(50));
    let asks = |s: &Value| attach(s)["asks"].as_u64().unwrap_or(0);
    let s = run.cmd(json!({"do": "pick-at", "x": 300, "y": 300}))?;
    let before = asks(&s);
    run.cmd(json!({"do": "hover-at", "x": 60, "y": 400}))?;
    run.wait_for("no outline", WAIT, |s| attach(s)["box"][2] == 0)?;
    let s = run.wait_for("the late answer", WAIT, |s| asks(s) > before)?;
    check(attach(&s)["box"][2] == 0, "no outline after it", &s)?;

    // The wheel scrolls the page, which then stands still again with what is under the pointer outlined.
    run.cmd(json!({"do": "pick-at", "x": 500, "y": 400, "wheel": -240}))?;
    let s = run.wait_for("the page scrolled and still again", WAIT, |s| {
        ready(s)
            && attach(s)["scrolled"].as_f64().unwrap_or(0.0) > 300.0
            && attach(s)["box"][2].as_i64().unwrap_or(0) > 0
    })?;
    check(s["quick"]["state"] == "closed", "still picking", &s)?;
    let y = run.script(false, "scrollY")?;
    check(
        y.as_f64().is_some_and(|y| (y - 400.0).abs() < 2.0),
        &format!("as far as in the page ({y})"),
        &s,
    )?;
    press(&mut run, "page-up")?;
    run.wait_for("back at the top", WAIT, |s| {
        ready(s) && attach(s)["scrolled"] == 0.0 && attach(s)["box"][2].as_i64().unwrap_or(0) > 0
    })?;

    // The arrow keys: the point starts in the middle and Enter takes what is there.
    run.script(
        false,
        "document.getElementById('buy').style.cssText += 'position:fixed;margin:0;left:calc(50% - 150px);top:calc(50% + 10px)'; 1",
    )?;
    press(&mut run, "escape")?;
    run.wait_for("the bar back", WAIT, back)?;
    begin(&mut run)?;
    press(&mut run, "down")?;
    let s = run.wait_for("the keys' point", WAIT, |s| attach(s)["cross"][2] == 1)?;
    let first = attach(&s)["cross"][1].as_i64().unwrap_or(0);
    press(&mut run, "down")?;
    press(&mut run, "down")?;
    let s = run.wait_for("the button under it", WAIT, |s| {
        attach(s)["label"] == "button \"Buy now\""
    })?;
    check(
        attach(&s)["cross"][1].as_i64().unwrap_or(0) > first,
        "the point moved",
        &s,
    )?;
    let png = shots_dir(ctx, &run)?.join("pick-keys.png");
    run.cmd(json!({"do": "snapshot", "path": png.to_string_lossy()}))?;
    press(&mut run, "enter")?;
    let s = run.wait_for("the button on the chip", WAIT, |s| {
        back(s) && chip(s) == "button \"Buy now\"" && attach(s)["list"][0]["picture"].is_string()
    })?;
    check(s["quick"]["text"] == "kept", "with the text", &s)?;

    // "Clear browsing data" takes the picture, and the message goes without it.
    let picks = run.profile().join("helper").join("picks");
    let pictures = || std::fs::read_dir(&picks).map_or(0, |d| d.flatten().count());
    check(pictures() == 1, "one picture", &s)?;
    run.cmd(json!({"do": "clear", "op": "pick", "index": 1}))?;
    run.cmd(json!({"do": "clear", "op": "ask"}))?;
    run.cmd(json!({"do": "clear", "op": "yes"}))?;
    // The click is queued behind the command that made it, so the command's own answer can come first.
    run.wait_for("the picture is forgotten", WAIT, |s| {
        attach(s)["list"][0]["label"] == "button \"Buy now\""
            && attach(s)["list"][0]["picture"].is_null()
    })?;
    let gone = std::time::Instant::now();
    while pictures() > 0 {
        if gone.elapsed() > WAIT {
            return Err("the picture is still on the disk".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    // The page changes under a pick: the bar is back and says so.
    begin(&mut run)?;
    run.script(false, "setTimeout(() => location.reload(), 50); 1")?;
    let s = shot(ctx, &mut run, "pick-changed", |s| {
        back(s)
            && attach(s)["note"]
                .as_str()
                .is_some_and(|n| n.contains("page changed"))
    })?;
    check(s["quick"]["text"] == "kept", "with the text", &s)?;
    run.wait_for("the note goes by itself", WAIT, |s| attach(s)["note"] == "")?;

    // The person goes to the address field in the middle of a pick, and the page changes: nothing takes the keys back.
    begin(&mut run)?;
    run.cmd(json!({"do": "click-address"}))?;
    let s = run.wait_for("the pick is over", WAIT, |s| attach(s)["picking"] == false)?;
    check(quick_closed(&s), "the bar stays closed", &s)?;
    run.cmd(json!({"do": "type-here", "text": "abc"}))?;
    run.script(false, "location.reload(); 1")?;
    std::thread::sleep(Duration::from_millis(1200));
    let s = fresh_state(&mut run)?;
    check(
        quick_closed(&s) && s["ui"]["address_focused"] == true,
        "the address field keeps the keys",
        &s,
    )?;
    press(&mut run, "escape")?;
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the text is kept", WAIT, |s| {
        bar_open(s) && s["quick"]["text"] == "kept"
    })?;

    // The same for the terminal, and for another window.
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    run.key("ctrl+`")?;
    run.wait_for("the terminal docked", WAIT, |s| {
        s["term"]["focused"] == true
    })?;
    run.cmd(json!({"do": "click-page"}))?;
    run.wait_for("the page has the keys", WAIT, |s| {
        s["term"]["focused"] == false
    })?;
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the bar", WAIT, |s| {
        bar_open(s) && s["quick"]["shown"] == 1.0
    })?;
    begin(&mut run)?;
    run.cmd(json!({"do": "term-focus"}))?;
    let over = |s: &Value| attach(s)["picking"] == false && quick_closed(s);
    run.wait_for("the pick is over, the bar closed", WAIT, over)?;
    run.key("ctrl+`")?;
    run.cmd(json!({"do": "new-tab"}))?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
    run.wait_for("a second tab", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    run.cmd(json!({"do": "drag-start", "index": 1}))?;
    run.cmd(json!({"do": "drag-to", "x": -200, "y": 200}))?;
    run.wait_for("the carry is outside", WAIT, |s| {
        s["drag"]["over"] == "outside"
    })?;
    run.cmd(json!({"do": "drag-drop"}))?;
    // (The new window comes to the front a moment later, which would end a pick in the first one.)
    run.wait_for("two windows, the new one in front", WAIT, |s| {
        s["windows"].as_array().map_or(0, Vec::len) == 2 && s["windows"][1]["front"] == true
    })?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    run.wait_for("the first window", WAIT, |s| front_title(s, TITLE))?;
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the bar", WAIT, |s| {
        bar_open(s) && s["quick"]["shown"] == 1.0
    })?;
    begin(&mut run)?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    std::thread::sleep(Duration::from_millis(300));
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    run.wait_for("the pick is over in the first window", WAIT, over)?;
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the bar", WAIT, |s| {
        bar_open(s) && s["quick"]["shown"] == 1.0
    })?;

    // A page of the browser's own: the bar says that there is nothing to pick.
    press(&mut run, "escape")?;
    run.wait_for("the bar gone", WAIT, quick_closed)?;
    run.cmd(json!({"do": "settings"}))?;
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the bar", WAIT, |s| {
        bar_open(s) && s["quick"]["shown"] == 1.0
    })?;
    chord(&mut run, "alt+p")?;
    let s = run.wait_for("why not", WAIT, |s| {
        attach(s)["note"] == "Nothing can be picked here."
    })?;
    check(s["quick"]["state"] == "open", "the bar stays", &s)?;

    // The quit empties the folder too.
    std::fs::write(picks.join("pick-1000-1.png"), "x").map_err(|e| e.to_string())?;
    run.quit()?;
    if pictures() > 0 {
        return Err("a picture is left after the quit".into());
    }
    Ok(())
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
        // The page is live while it scrolls, and never gets the keys.
        run.cmd(json!({"do": "pick-at", "x": 500, "y": 400, "wheel": -60}))?;
        let s = run.wait_for("the page scrolled", WAIT, |s| {
            attach(s)["ready"] == true && attach(s)["box"][2].as_i64().unwrap_or(0) > 0
        })?;
        check(
            s["quick"]["keys_at"] == "Window Class",
            "the keys are still the window's",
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
        &format!(
            "Escape closes the menu, not the bar (menu {}, {})",
            menu(&s),
            s["quick"]["state"]
        ),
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

    // Plain letters do not size and draw the bar again.
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the bar", WAIT, |s| {
        s["quick"]["shown"] == 1.0 && s["quick"]["window"]["motion"] == "still"
    })?;
    std::thread::sleep(Duration::from_millis(300));
    let reshapes = |s: &Value| s["quick"]["window"]["reshapes"].as_u64();
    let before = reshapes(&fresh_state(&mut run)?);
    for key in ["a", "b", "c", "backspace", "backspace", "backspace"] {
        press(&mut run, key)?;
    }
    let s = fresh_state(&mut run)?;
    check(
        before.is_some() && reshapes(&s) == before,
        &format!("no reshape for letters ({before:?}, {:?})", reshapes(&s)),
        &s,
    )?;

    // Many prompts: the list opens at its top though it was scrolled before.
    let many: String = (0..12).map(|i| format!("p{i}: Text {i}.\n")).collect();
    let typed = format!("{many}clear up: Tidy this page.");
    run.cmd(json!({"do": "quick-prompts", "text": typed}))?;
    run.cmd(json!({"do": "type-here", "text": "/p"}))?;
    // The window takes the menu's room a moment after it opened.
    let top = |s: &Value| menu(s) == 3 && s["quick"]["window"]["hit"]["in_menu_row"] == true;
    run.wait_for("the first row in sight", WAIT, top)?;
    for _ in 0..11 {
        press(&mut run, "down")?;
    }
    press(&mut run, "enter")?;
    run.wait_for("the last one", WAIT, |s| s["quick"]["text"] == "Text 11.")?;
    for _ in 0.."Text 11.".len() {
        press(&mut run, "backspace")?;
    }
    run.cmd(json!({"do": "type-here", "text": "/p"}))?;
    shot(ctx, &mut run, "prompts-many", top)?;
    // Words after the name go with the prompt's text.
    run.cmd(json!({"do": "type-here", "text": "3 and more"}))?;
    run.wait_for("the menu stays", WAIT, |s| menu(s) == 3)?;
    press(&mut run, "enter")?;
    run.wait_for("the text and the words", WAIT, |s| {
        s["quick"]["text"] == "Text 3. and more"
    })?;
    send(&mut run, "", 2)?;
    // The send button does what Enter does, also after the agent menu was opened and shut over the list.
    chord(&mut run, "ctrl+space")?;
    run.wait_for("the bar", WAIT, |s| {
        bar_open(s) && s["quick"]["shown"] == 1.0
    })?;
    run.cmd(json!({"do": "type-here", "text": "/p3"}))?;
    run.wait_for("the menu for /p3", WAIT, |s| menu(s) == 3)?;
    chord(&mut run, "alt+a")?;
    run.wait_for("the agent menu", WAIT, |s| menu(s) == 1)?;
    press(&mut run, "escape")?;
    run.wait_for("the prompts' menu is back", WAIT, |s| menu(s) == 3)?;
    run.cmd(json!({"do": "quick-click", "what": "send"}))?;
    let s = run.wait_for("the prompt in the field by the button", WAIT, |s| {
        s["quick"]["text"] == "Text 3."
    })?;
    check(sent(&s).len() == 2, "it is not sent yet", &s)?;
    for _ in 0.."Text 3.".len() {
        press(&mut run, "backspace")?;
    }
    // A command of the AI tool's is sent, whatever longer name begins so.
    let said = send(&mut run, "/clear", 3)?;
    check(
        said == "/clear",
        &format!("the command goes as typed ({said:?})"),
        &fresh_state(&mut run)?,
    )?;
    run.quit()
}

/// `quick-attach-scroll-click`.
pub fn scroll_click(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    // A click while the page scrolls takes the element there, and the page (live for the scroll) never gets it.
    let mid = run.script(
        false,
        "(() => { document.getElementById('buy').style.cssText += 'position:fixed;margin:0;left:calc(50% - 150px);top:calc(50% + 10px)'; window.hits = 0; for (const n of ['pointerdown', 'mousedown', 'click']) addEventListener(n, () => hits++, true); \
         const r = document.getElementById('buy').getBoundingClientRect(); \
         return [(r.left + r.width / 2) / innerWidth, (r.top + r.height / 2) / innerHeight]; })()",
    )?;
    let share = |i: usize| (mid[i].as_f64().unwrap_or(0.0) * 1000.0) as u32;
    open_bar(ctx, &mut run, "scroll-click-bar")?;
    chord(&mut run, "alt+p")?;
    run.wait_for("the page stands still", WAIT, |s| {
        attach(s)["ready"] == true
    })?;
    run.cmd(json!({"do": "pick-at", "x": 500, "y": 200, "wheel": -240}))?;
    let s = run.wait_for("the guard over the live page", WAIT, |s| {
        s["overlay"]["click_guard"]["hit"] == true && s["overlay"]["phase"] == "live"
    })?;
    check(attach(&s)["picking"] == true, "the pick goes on", &s)?;
    run.cmd(json!({"do": "guard-click", "x": share(0), "y": share(1)}))?;
    let s = run.wait_for("the clicked button on the chip", WAIT, |s| {
        bar_open(s) && chip(s) == "button \"Buy now\""
    })?;
    check(s["overlay"]["click_guard"].is_null(), "no guard stays", &s)?;
    let hits = run.script(false, "hits")?;
    check(hits == 0, &format!("the page got no click ({hits})"), &s)?;
    run.quit()
}
