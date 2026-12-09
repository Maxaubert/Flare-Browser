//! `quick-page-keys` (hidden desktop only, `--e2e-focus`): the quick message key typed as Windows delivers it into the
//! page engine's own window (`os-key`: `WM_KEYDOWN` posted to the window that has the keys, so the engine's whole key
//! path runs, its accelerator hook included), on a page that fights for every Ctrl and Alt key: capture-phase
//! `keydown`, `keypress` and `keyup` handlers on the window and the document that call `preventDefault` and
//! `stopImmediatePropagation`, an autofocused field, and a field in a frame from another site (Max, 2026-12-09:
//! "make sure it works on every page overriding whatever keybind it has by default").
//!
//! Each time the bar opens, keeps its field focused (the blur guard, docs/quick-message.md 2.1) and the page never
//! sees the key. Then the key as Windows hands it to the window in front (its `WM_HOTKEY`, posted: a real hot key
//! cannot be pressed on the hidden desktop, and the e2e never registers one), and with the terminal focused no key is
//! wanted from Windows. A second run with a remapped key (Ctrl+Shift+K in `settings.json`): it opens the bar from the
//! page's field and the frame's, and Ctrl+Space is the page's again.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run};

const TITLE: &str = "fb-e2e keytrap";

/// The class of the main window (winit's), where the window's own keys arrive.
const MAIN_WINDOW_CLASS: &str = "Window Class";

/// How long the bar must stay open with its field focused after it opened.
const STAYS: Duration = Duration::from_millis(1500);

fn quick_open(s: &Value) -> bool {
    s["quick"]["state"] == "open"
}

fn heard(s: &Value) -> String {
    s["page_keys"]["heard"].to_string()
}

/// What the page and its frame saw of the keys: Ctrl and Alt keys their handlers caught.
fn page_saw(run: &mut Run) -> Result<Value, String> {
    // The frame answers every message with what it caught: ask it now.
    run.script(
        false,
        "document.getElementById('fr').contentWindow.postMessage('hello', '*'); 'ok'",
    )?;
    std::thread::sleep(Duration::from_millis(400));
    let text = run.script(
        false,
        "JSON.stringify({trapped: window.trapped || 0, codes: window.trappedCodes || [], active: document.activeElement && document.activeElement.id, frame: window.frameSays || null})",
    )?;
    let text = text
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| text.to_string());
    serde_json::from_str(&text).map_err(|e| format!("the page's answer {text}: {e}"))
}

/// The page's and the frame's handlers never saw `code` pressed: no `keydown` (they record every Ctrl or Alt key event
/// that reaches them as `type:code`). The key's release is the page's, as in any browser. Through the engine's
/// accelerator hook the `keypress` of the character Windows makes from the key still reaches the page (seen
/// 2026-12-09; the hook only stops the key's `keydown`). The key taken from Windows while the window is in front (the
/// window's hot key) leaves the page nothing at all; the e2e cannot press that one for real.
fn unseen(saw: &Value, code: &str) -> bool {
    let down = [format!("keydown:{code}")];
    let has = |v: &Value| {
        v.as_array().is_some_and(|a| {
            a.iter()
                .any(|c| c.as_str().is_some_and(|c| down.iter().any(|d| d == c)))
        })
    };
    !has(&saw["codes"]) && !has(&saw["frame"]["codes"])
}

/// Sends `how` (an `os-key` or the `front-key` command), then checks the bar opens and keeps its field focused.
fn opens_and_stays(run: &mut Run, how: Value, case: &str) -> Result<Value, String> {
    run.cmd(how)?;
    run.wait_for(&format!("{case}: the quick bar"), WAIT, quick_open)
        .map_err(|e| {
            let h = run.state().map(|s| heard(&s)).unwrap_or_default();
            format!("{e}; the engine's hook heard {h}")
        })?;
    run.wait_for(
        &format!("{case}: the bar's field has the keys"),
        WAIT,
        |s| quick_open(s) && s["quick"]["focused"] == true,
    )?;
    // Looked at every 100 ms: open, and the keys in the field, or at least in the main window (never in the page's
    // engine). On the hidden desktop the window's caption flashes about once a second (it is never the desktop's
    // window in front), and each flash takes the field's focus away for a moment and gives it back.
    let t0 = std::time::Instant::now();
    let mut s = run.state().ok_or("no state")?;
    while t0.elapsed() < STAYS {
        s = run.state().ok_or("no state")?;
        let keys_ok = s["quick"]["focused"] == true || s["quick"]["keys_at"] == MAIN_WINDOW_CLASS;
        check(
            quick_open(&s) && keys_ok,
            &format!(
                "{case}: the bar stays open, the keys in its field or the window ({} blurs, {} taken back, keys at {})",
                s["quick"]["blurs"], s["quick"]["take_backs"], s["quick"]["keys_at"]
            ),
            &s,
        )?;
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(s)
}

fn close_bar(run: &mut Run) -> Result<(), String> {
    // A click outside the bar (on the page's still): Escape would go to the field, which a caption flash can leave
    // without the keys on the hidden desktop.
    run.cmd(json!({"do": "click-page"}))?;
    run.wait_for("the bar closed, the page live", WAIT, |s| {
        s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "live"
    })?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

/// Starts a hidden-desktop run on the key trap page, `settings` (if any) written as its `settings.json` first.
fn start(ctx: &Ctx, settings: Option<Value>) -> Result<Run, String> {
    let host = ctx.ad_base.trim_start_matches("http://").to_string();
    let url = format!("{}/keytrap?ad={host}", ctx.base);
    let flags: Vec<OsString> = vec!["--e2e-focus".into()];
    let mut run = Run::start_with(ctx, &url, &flags, move |p| {
        if let Some(s) = &settings {
            std::fs::write(p.join("settings.json"), s.to_string())?;
        }
        Ok(())
    })?;
    run.wait_for("the key trap page", Duration::from_secs(45), |s| {
        front_title(s, TITLE) && s["loading"] != true
    })?;
    // The frame loaded and answers.
    run.script(
        false,
        "document.getElementById('fr').contentWindow.postMessage('hello', '*'); 'ok'",
    )?;
    std::thread::sleep(Duration::from_millis(800));
    Ok(run)
}

fn focus_field(run: &mut Run) -> Result<(), String> {
    run.script(false, "document.getElementById('field').focus(); 'ok'")?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

fn focus_frame_field(run: &mut Run) -> Result<(), String> {
    run.script(
        false,
        "document.getElementById('fr').contentWindow.postMessage('focus', '*'); 'ok'",
    )?;
    std::thread::sleep(Duration::from_millis(500));
    Ok(())
}

/// `quick-page-keys`.
pub fn page_keys(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, None)?;
    let s = run.state().ok_or("no state")?;
    check(
        s["settings"]["quick_key"]["front_key"] == json!({"mods": 0x4002, "vk": 0x20}),
        &format!(
            "the window would take Ctrl+Space from Windows while in front ({})",
            s["settings"]["quick_key"]
        ),
        &s,
    )?;
    let ctrl_space = || json!({"do": "os-key", "key": "ctrl+space"});

    // The page's autofocused field, the page with nothing focused, the frame's field.
    focus_field(&mut run)?;
    opens_and_stays(&mut run, ctrl_space(), "the page's focused field")?;
    close_bar(&mut run)?;
    run.script(false, "document.activeElement.blur(); 'ok'")?;
    std::thread::sleep(Duration::from_millis(300));
    opens_and_stays(&mut run, ctrl_space(), "the page with no field focused")?;
    close_bar(&mut run)?;
    focus_frame_field(&mut run)?;
    opens_and_stays(&mut run, ctrl_space(), "the other site's frame's field")?;
    close_bar(&mut run)?;
    let saw = page_saw(&mut run)?;
    let s = run.state().ok_or("no state")?;
    check(
        unseen(&saw, "Space"),
        &format!("the page's and the frame's handlers never saw Ctrl+Space ({saw})"),
        &s,
    )?;

    // The key as Windows hands it to the window in front.
    focus_field(&mut run)?;
    let before = s["settings"]["quick_key"]["front_presses"]
        .as_u64()
        .unwrap_or(0);
    let s = opens_and_stays(&mut run, json!({"do": "front-key"}), "the key from Windows")?;
    check(
        s["settings"]["quick_key"]["front_presses"].as_u64() == Some(before + 1),
        "the window's own message opened it",
        &s,
    )?;
    close_bar(&mut run)?;

    // The terminal focused keeps the key: none is wanted from Windows.
    run.cmd(json!({"do": "chord", "key": "ctrl+`"}))?;
    run.wait_for("the terminal open", Duration::from_secs(60), |s| {
        s["term"]["open"] == true
    })?;
    run.cmd(json!({"do": "term-focus"}))?;
    let s = run.wait_for(
        "no key wanted from Windows while the terminal has the keys",
        WAIT,
        |s| s["term"]["focused"] == true && s["settings"]["quick_key"]["front_key"].is_null(),
    )?;
    check(s["quick"]["state"] == "closed", "the bar stayed closed", &s)?;
    run.quit()?;

    // Remapped: Ctrl+Shift+K opens the bar from the page's field and the frame's; Ctrl+Space is the page's again.
    let mut run = start(ctx, Some(json!({"quick_message": {"key": "Ctrl+Shift+K"}})))?;
    let s = run.state().ok_or("no state")?;
    check(
        s["settings"]["quick_key"]["key"] == "Ctrl+Shift+K"
            && s["settings"]["quick_key"]["front_key"] == json!({"mods": 0x4006, "vk": 0x4B}),
        &format!("the saved key is in force ({})", s["settings"]["quick_key"]),
        &s,
    )?;
    let ctrl_shift_k = || json!({"do": "os-key", "key": "ctrl+shift+k"});
    focus_field(&mut run)?;
    opens_and_stays(&mut run, ctrl_shift_k(), "remapped: the page's field")?;
    close_bar(&mut run)?;
    focus_frame_field(&mut run)?;
    opens_and_stays(&mut run, ctrl_shift_k(), "remapped: the frame's field")?;
    close_bar(&mut run)?;
    focus_field(&mut run)?;
    run.cmd(ctrl_space())?;
    std::thread::sleep(Duration::from_millis(800));
    let s = run.state().ok_or("no state")?;
    let saw = page_saw(&mut run)?;
    check(
        s["quick"]["state"] == "closed" && !unseen(&saw, "Space") && unseen(&saw, "KeyK"),
        &format!(
            "Ctrl+Space went to the page and opened nothing; Ctrl+Shift+K never reached it ({saw})"
        ),
        &s,
    )?;
    opens_and_stays(
        &mut run,
        json!({"do": "front-key"}),
        "remapped: the key from Windows",
    )?;
    run.quit()
}
