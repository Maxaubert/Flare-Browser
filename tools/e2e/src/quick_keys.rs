//! `quick-page-keys` (hidden desktop only, `--e2e-focus`): the quick message key typed as Windows delivers it into the
//! page engine's own window (`os-key`: `WM_KEYDOWN` posted to the window that has the keys, so the engine's whole key
//! path runs, its accelerator hook included), on a page that fights for every Ctrl and Alt key: capture-phase
//! `keydown`, `keypress` and `keyup` handlers on the window and the document that call `preventDefault` and
//! `stopImmediatePropagation`, an autofocused field, and a field in a frame from another site (Max, 2026-12-09:
//! "make sure it works on every page overriding whatever keybind it has by default").
//!
//! Each time the bar opens, keeps its field focused (the blur guard, docs/quick-message.md 2.1) and the page never
//! sees the key. Then the key as Windows hands it to the window in front (its `WM_HOTKEY`, posted: a real hot key
//! cannot be pressed on the hidden desktop, and the e2e never registers one). The terminal keeps the key: a click on its
//! body syncs the key away, and the key from Windows that comes anyway reaches its shell as typed, the bar closed. That
//! Windows registers the key and delivers it ahead of a focused page is not shown here (`fb_win::front_key`'s tests
//! register a key on a message-only window; the delivery is Max's manual check). A second run with a remapped key (Ctrl+Shift+K in `settings.json`): it opens the bar from the
//! page's field and the frame's, and Ctrl+Space is the page's again.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run};

const TITLE: &str = "fb-e2e keytrap";

/// How long the bar must stay open with its field focused after it opened.
const STAYS: Duration = Duration::from_millis(1500);

/// The class of the main window (winit's), where the window's own keys arrive.
const MAIN_WINDOW_CLASS: &str = "Window Class";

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
    // Looked at every 100 ms: open, and the keys in the field or in the main window itself, never in the page's engine.
    // The field alone cannot be required here: on the hidden desktop the window is never the desktop's window in front
    // and its caption flashes about once a second; a flash can move the keys from the field to the main window, and the
    // blur guard then reads "another app is in front" and leaves them there (tried 2026-12-09: requiring the field,
    // with 1 or up to 4 looks in a row without it, failed 4 of 9 runs, keys at the main window, nothing taken back).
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
    println!(
        "  {case}: the bar's open took {}",
        s["quick"]["timing"]["steps"]
    );
    Ok(s)
}

/// Sends the quick key by `how` with the bar open: it closes (the open played backward), sends nothing, and the page
/// is live again.
fn toggles_closed(run: &mut Run, how: Value, case: &str) -> Result<(), String> {
    let s = run.state().ok_or("no state")?;
    let sent = s["quick"]["sent"].as_array().map_or(0, Vec::len);
    run.cmd(how)?;
    let s = run
        .wait_for(&format!("{case}: its key closed the bar"), WAIT, |s| {
            s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "live"
        })
        .map_err(|e| {
            let s = run.state().unwrap_or_default();
            format!(
                "{case}: the bar {}, its text {}, the keys typed {}; {}",
                s["quick"]["state"],
                s["quick"]["text"],
                s["page_keys"]["typed"],
                e.chars().take(200).collect::<String>()
            )
        })?;
    check(
        s["quick"]["window"]["last_out"] == "cancel"
            && s["quick"]["window"]["shown"] == false
            && s["quick"]["sent"].as_array().map_or(0, Vec::len) == sent,
        &format!(
            "{case}: closed by its key, nothing sent ({})",
            s["quick"]["window"]
        ),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

/// A click outside the bar as Windows sees it: a button held and the main window made the active one, so the bar's
/// window loses the keys and the blur check (its focus message, the button, the active window) closes it. No real
/// input is sent (it would reach the person's own desktop), so a real click's reaching the page is not shown here.
fn click_outside_closes(run: &mut Run) -> Result<(), String> {
    opens_and_stays(
        run,
        json!({"do": "os-key", "key": "ctrl+space"}),
        "before a click outside",
    )?;
    let s = run.state().ok_or("no state")?;
    let (sent, blurs) = (
        s["quick"]["sent"].as_array().map_or(0, Vec::len),
        s["quick"]["blurs"].as_u64().unwrap_or(0),
    );
    run.cmd(json!({"do": "quick-click-outside"}))?;
    let s = run
        .wait_for("a click outside closed the bar", WAIT, |s| {
            s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "live"
        })
        .map_err(|e| {
            let s = run.state().unwrap_or_default();
            format!(
                "the bar {}, {} blurs, keys at {}; {}",
                s["quick"]["state"],
                s["quick"]["blurs"],
                s["quick"]["keys_at"],
                e.chars().take(160).collect::<String>()
            )
        })?;
    check(
        s["quick"]["blurs"].as_u64().unwrap_or(0) > blurs
            && s["quick"]["window"]["last_out"] == "cancel"
            && s["quick"]["sent"].as_array().map_or(0, Vec::len) == sent,
        &format!(
            "closed by the blur check after the click, nothing sent ({})",
            s["quick"]["window"]
        ),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

/// Opened from the address field with Blur (the page comes back at the motion's end, which gives it the keys): the
/// main window's own focus left the address field at the open, so at the close the page takes the keys.
fn address_field_gives_way(run: &mut Run) -> Result<(), String> {
    run.cmd(json!({"do": "backdrop", "row": "quick", "index": 2}))?;
    run.cmd(json!({"do": "click-address"}))?;
    run.wait_for("the address field has the keys", WAIT, |s| {
        s["ui"]["address_focused"] == true
    })?;
    opens_and_stays(
        run,
        json!({"do": "front-key"}),
        "from the address field (Blur)",
    )?;
    let s = run.state().ok_or("no state")?;
    check(
        s["ui"]["address_focused"] == false,
        "the address field gave up the window's focus as the bar opened",
        &s,
    )?;
    toggles_closed(
        run,
        json!({"do": "chord", "key": "ctrl+space"}),
        "closed (Blur)",
    )?;
    let s = run
        .wait_for("the page has the keys after the close", WAIT, |s| {
            s["ui"]["address_focused"] == false
                && s["quick"]["keys_at"]
                    .as_str()
                    .is_some_and(|c| c != MAIN_WINDOW_CLASS)
        })
        .map_err(|e| {
            let s = run.state().unwrap_or_default();
            format!(
                "address focused {}, keys at {}; {}",
                s["ui"]["address_focused"],
                s["quick"]["keys_at"],
                e.chars().take(160).collect::<String>()
            )
        })?;
    println!(
        "  after a close opened from the address field: keys at {}",
        s["quick"]["keys_at"]
    );
    run.cmd(json!({"do": "backdrop", "row": "quick", "index": 0}))?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

fn close_bar(run: &mut Run) -> Result<(), String> {
    // A click outside the bar (on the page): Escape would go to the field, which a caption flash can leave
    // without the keys on the hidden desktop.
    run.cmd(json!({"do": "click-page"}))?;
    run.wait_for("the bar closed, the page live", WAIT, |s| {
        s["quick"]["state"] == "closed" && s["overlay"]["phase"] == "live"
    })?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

/// Starts a hidden-desktop run on the key trap page, `settings` (if any) written as its `settings.json` first.
pub(crate) fn start(ctx: &Ctx, settings: Option<Value>) -> Result<Run, String> {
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

pub(crate) fn focus_field(run: &mut Run) -> Result<(), String> {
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

/// The shell line that reads one key and prints its character's code (`fb-key 0` for a NUL).
const READ_KEY: &str = "$k = [Console]::ReadKey($true); 'fb-key ' + [int]$k.KeyChar";

/// The rows the shell printed for [`READ_KEY`].
fn key_rows(s: &Value) -> Vec<String> {
    crate::term::screen(s)
        .into_iter()
        .map(|r| r.trim().to_string())
        .filter(|r| {
            r.strip_prefix("fb-key ")
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        })
        .collect()
}

fn quick_key(s: &Value, name: &str) -> u64 {
    s["settings"]["quick_key"][name].as_u64().unwrap_or(0)
}

/// The terminal keeps the key. Ctrl+Space typed into its body (the panel's own key path) is calibrated first: what the
/// shell reads for it. Then the keys go elsewhere (the address field) and come back by a click on the body: each change
/// syncs the key Windows hands the window (`term_syncs`), and none is wanted while the terminal has the keys. Then the
/// key as Windows hands it (its `WM_HOTKEY`, as if the sync had not dropped it yet): the shell reads the same as typed,
/// and the bar stays closed.
fn terminal_keeps_the_key(run: &mut Run) -> Result<(), String> {
    run.cmd(json!({"do": "chord", "key": "ctrl+`"}))?;
    run.wait_for(
        "the terminal's first prompt",
        Duration::from_secs(90),
        crate::term::shell_ready,
    )?;
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "type-here", "text": READ_KEY}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    std::thread::sleep(Duration::from_millis(1500));
    run.cmd(json!({"do": "term-key", "key": " ", "ctrl": true}))?;
    let s = run
        .wait_for("the shell read Ctrl+Space typed", WAIT, |s| {
            !key_rows(s).is_empty()
        })
        .map_err(|e| {
            let last = run
                .state()
                .map(|s| crate::term::screen(&s))
                .unwrap_or_default();
            format!("{e}\n  screen: {last:#?}")
        })?;
    let typed = key_rows(&s)[0].clone();
    check(
        typed == "fb-key 0",
        &format!("Ctrl+Space typed in the terminal reaches the shell as NUL ({typed})"),
        &s,
    )?;

    // The keys to the address field, then back by a click on the terminal's body.
    run.cmd(json!({"do": "type-here", "text": READ_KEY}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    std::thread::sleep(Duration::from_millis(1500));
    let before = run.state().ok_or("no state")?;
    let syncs = quick_key(&before, "term_syncs");
    let was = format!(
        "before the click: terminal focused {}, keys at {}, syncs {syncs}",
        before["term"]["focused"], before["quick"]["keys_at"]
    );
    run.cmd(json!({"do": "click-address"}))?;
    let s = run
        .wait_for(
            "the address field has the keys, the key wanted from Windows again",
            WAIT,
            |s| {
                s["term"]["focused"] == false
                    && !s["settings"]["quick_key"]["front_key"].is_null()
                    && quick_key(s, "term_syncs") > syncs
            },
        )
        .map_err(|e| {
            let s = run.state().unwrap_or_default();
            format!(
                "{was}; after: terminal focused {}, address focused {}, keys at {}, syncs {}; {}",
                s["term"]["focused"],
                s["ui"]["address_focused"],
                s["quick"]["keys_at"],
                quick_key(&s, "term_syncs"),
                e.chars().take(120).collect::<String>()
            )
        })?;
    let syncs = quick_key(&s, "term_syncs");
    run.cmd(json!({"do": "term-pointer", "kind": 0, "button": 0, "x": 20, "y": 20}))?;
    run.cmd(json!({"do": "term-pointer", "kind": 2, "button": 0, "x": 20, "y": 20}))?;
    let s = run.wait_for(
        "a click on the body gives the terminal the keys, and no key is wanted from Windows",
        WAIT,
        |s| {
            s["term"]["focused"] == true
                && s["settings"]["quick_key"]["front_key"].is_null()
                && quick_key(s, "term_syncs") > syncs
        },
    )?;
    let (presses, handed) = (
        quick_key(&s, "front_presses"),
        quick_key(&s, "front_handed"),
    );
    run.cmd(json!({"do": "front-key"}))?;
    let s = run
        .wait_for("the shell read the key from Windows", WAIT, |s| {
            key_rows(s).len() >= 2
        })
        .map_err(|e| {
            let last = run
                .state()
                .map(|s| crate::term::screen(&s))
                .unwrap_or_default();
            format!("{e}\n  screen: {last:#?}")
        })?;
    let rows = key_rows(&s);
    check(
        rows[1] == typed,
        &format!("the shell read the key from Windows as typed ({typed}): {rows:?}"),
        &s,
    )?;
    check(
        s["quick"]["state"] == "closed"
            && quick_key(&s, "front_presses") == presses
            && quick_key(&s, "front_handed") == handed + 1,
        &format!(
            "the bar stayed closed, the key handed to the terminal ({})",
            s["settings"]["quick_key"]
        ),
        &s,
    )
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
    // Its key toggles it (Max, 2026-12-09: "make sure ctrl space closes the bar as well as opening it"): in the bar's
    // own window that has the keys (Slint's key path; a posted key carries no Ctrl for winit, which tracks the
    // modifiers from their own key messages, so the window's key event is sent), then as the key from Windows.
    toggles_closed(
        &mut run,
        json!({"do": "chord", "key": "ctrl+space"}),
        "pressed in the bar's window",
    )?;
    opens_and_stays(&mut run, ctrl_space(), "opened again")?;
    toggles_closed(&mut run, json!({"do": "front-key"}), "the key from Windows")?;
    click_outside_closes(&mut run)?;
    address_field_gives_way(&mut run)?;

    terminal_keeps_the_key(&mut run)?;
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
