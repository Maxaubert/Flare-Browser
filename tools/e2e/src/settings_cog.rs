//! The settings cog, the terminal's key, what new terminal tabs start with, and the dock button's list (PR 28; Max,
//! 2026-12-07: "move extensions and ad blocking / tracking into a settings page and have a settings cog icon instead
//! in the title bar. make the terminal key remappable, and have an option to automatically start up a specific ai
//! ... also where the terminal sits ... should be one icon in the terminal top row ... that icon should show a list
//! on hover with those options", and "detach included").
//!
//! - `settings-cog`: a click on the title bar's cog opens the settings page in a tab of its own (Max, 2026-12-12:
//!   "also settings and other different things should open as tabs when you click them"); its sections (General,
//!   Terminal, Extensions, Ad blocking) each show by a click on the section's name, in the same tab. The cog again
//!   keeps the tab; from the page's tab it switches back to the settings tab at the section shown last. Ctrl+W
//!   closes the tab. The old ways in still work: the `shield` and `extensions` commands (the pages' deep links)
//!   open their sections in the settings tab. A narrow window puts the sections in a row across the top.
//! - `settings-term-key`: the Terminal section's Change waits for keys pressed through the window: a browser key
//!   (Ctrl+T) and a bare key (K) are refused with a reason, Escape cancels, Ctrl+Shift+K is taken and saved. Then
//!   Ctrl+Shift+K opens and hides the terminal from the window and from the panel, Ctrl+` no longer does, and it
//!   works in the detached window too. Reset brings Ctrl+` back.
//! - `settings-quick-key`: the same for the quick message bar's key (its row under the terminal's).
//! - `settings-term-start`: "New terminal tabs start with" a command of the person's own: a new tab runs it (a
//!   fake command that prints a mark); a command that is not found leaves the shell usable; tabs open before the
//!   change are left as they are; "Shell only" starts plain shells again.
//! - `term-dock-list`: the panel's one dock button: the pointer resting on it opens the list and it goes when the
//!   pointer leaves; a click keeps it; picking Bottom, Left, Right and Detached moves the panel each time; the list
//!   in the detached window docks it again; the keyboard (Down, Enter) picks too.
//!
//! Shots of each surface are written to `--shots` (or the run's profile) for a look by eye.

use std::path::Path;

/// The settings list's entries (`crates/fb/src/settings_nav.rs`; look round H3 made it ten): Search and Downloads,
/// Privacy and Shield, Extensions and Keyboard, where the terminal's and the quick bar's keys are.
const SEARCH: usize = 4;
const SHIELD: usize = 5;
const EXTENSIONS: usize = 6;
const KEYBOARD: usize = 8;
use std::time::Duration;

use serde_json::{Value, json};

use crate::layout::{dock_item, resize};
use crate::pages::shots_dir;
use crate::tabs::{WAIT, check};
use crate::term::{has_row, open, run_line, screen, shell_ready, start, term};
use crate::{Ctx, Run};

const SHELL_WAIT: Duration = Duration::from_secs(90);

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn settings(s: &Value) -> &Value {
    &s["settings"]
}

/// The middle of a box `[x, y, w, h]`, rounded for a click.
fn middle(b: &Value) -> (i64, i64) {
    (
        (f(&b[0]) + f(&b[2]) / 2.0).round() as i64,
        (f(&b[1]) + f(&b[3]) / 2.0).round() as i64,
    )
}

fn click(run: &mut Run, (x, y): (i64, i64)) -> Result<Value, String> {
    run.cmd(json!({"do": "click-at", "x": x, "y": y}))
}

/// The cog's middle; checks it has a box in the title bar.
fn cog(s: &Value) -> Result<(i64, i64), String> {
    let b = &s["toolbar"]["cog"];
    check(
        f(&b[2]) > 0.0 && f(&b[3]) > 0.0,
        &format!("the cog has a box in the title bar ({b})"),
        s,
    )?;
    Ok(middle(b))
}

/// A whole-window shot, after the page's entrance (about 200 ms).
fn shot(run: &mut Run, dir: &Path, name: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(400));
    crate::pages::shot(run, dir, name, "colours", true).map(|_| ())
}

/// A click on section `i`'s name in the settings frame's list (0 General, 1 Terminal, 2 Extensions, 3 Ad
/// blocking), and the section shown.
pub(crate) fn section(run: &mut Run, i: usize, label: &str) -> Result<Value, String> {
    let s = run.state().ok_or("no state")?;
    let (it, step) = (&settings(&s)["nav_item"], &settings(&s)["nav_step"]);
    let x = f(&it[0]) + f(&step[0]) * i as f64 + f(&it[2]) / 2.0;
    let y = f(&it[1]) + f(&step[1]) * i as f64 + f(&it[3]) / 2.0;
    click(run, (x.round() as i64, y.round() as i64))?;
    run.wait_for(&format!("the {label} section"), WAIT, |s| {
        settings(s)["section"] == i as i64
            && settings(s)["any"] == true
            && s["internal_page"] == label
    })?;
    // A state written after the section's layout (the one above can hold the boxes from before it), by a command
    // that changes nothing.
    std::thread::sleep(Duration::from_millis(200));
    run.cmd(json!({"do": "still-hold", "ms": 0}))
}

/// `settings-cog`.
pub fn cog_page(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let dir = shots_dir(ctx, &run)?;
    resize(&mut run, 1100.0, 760.0)?;
    let s = run.state().ok_or("no state")?;
    let at = cog(&s)?;
    click(&mut run, at)?;
    let s = run.wait_for("the settings page from the cog", WAIT, |s| {
        s["internal_page"] == "Settings"
            && settings(s)["any"] == true
            && settings(s)["section"] == 0
    })?;
    check(
        settings(&s)["across"] == false,
        "a wide window lists the sections in a column",
        &s,
    )?;
    shot(&mut run, &dir, "settings-general")?;
    section(&mut run, KEYBOARD, "Settings")?;
    shot(&mut run, &dir, "settings-terminal")?;
    section(&mut run, EXTENSIONS, "Extensions")?;
    shot(&mut run, &dir, "settings-extensions")?;
    let s = section(&mut run, SHIELD, "Shield")?;
    check(
        s["adblock"]["open"] == true,
        "the Ad blocking section is the shield page, with its count",
        &s,
    )?;
    shot(&mut run, &dir, "settings-adblock")?;
    // The cog again with the settings tab in front: the tab stays, at its section (2026-12-12: pages are tabs).
    let at = cog(&s)?;
    click(&mut run, at)?;
    let s = run.wait_for("the cog keeps the settings tab", WAIT, |s| {
        s["internal_page"] == "Shield" && settings(s)["any"] == true
    })?;
    check(
        s["tabs"].as_array().map_or(0, Vec::len) == 2 && s["active_index"] == 1,
        "one settings tab, in front after the page's",
        &s,
    )?;
    // The page's tab: no section shows; the cog switches back to the settings tab at the section shown last.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    run.wait_for("the page's tab", WAIT, |s| {
        s["internal_page"].is_null()
            && settings(s)["any"] == false
            && s["overlay"]["phase"] == "live"
    })?;
    click(&mut run, at)?;
    run.wait_for(
        "the settings tab on its last section (Ad blocking)",
        WAIT,
        |s| {
            s["internal_page"] == "Shield"
                && settings(s)["section"] == SHIELD as i64
                && settings(s)["any"] == true
                && s["active_index"] == 1
                && s["tabs"].as_array().map_or(0, Vec::len) == 2
        },
    )?;
    section(&mut run, KEYBOARD, "Settings")?;
    run.cmd(json!({"do": "pick", "index": 0}))?;
    run.wait_for("the page's tab", WAIT, |s| s["internal_page"].is_null())?;
    click(&mut run, at)?;
    run.wait_for(
        "the settings tab on its last section (Terminal)",
        WAIT,
        |s| s["internal_page"] == "Settings" && settings(s)["section"] == KEYBOARD as i64,
    )?;
    // Ctrl+W closes the settings tab: the page's tab is in front again.
    run.key("ctrl+w")?;
    run.wait_for("Ctrl+W closed the settings tab", WAIT, |s| {
        s["internal_page"].is_null()
            && settings(s)["any"] == false
            && s["tabs"].as_array().map_or(0, Vec::len) == 1
    })?;
    // The deep links: the shield's and the extensions' own ways in open the settings tab at their sections; its
    // close closes the tab.
    for (cmd, label, i) in [
        ("shield", "Shield", SHIELD as i64),
        ("extensions", "Extensions", EXTENSIONS as i64),
    ] {
        run.cmd(json!({"do": cmd}))?;
        run.wait_for(
            &format!("the {label} section by its own command"),
            WAIT,
            |s| {
                s["internal_page"] == label
                    && settings(s)["section"] == i
                    && settings(s)["any"] == true
                    && s["active_index"] == 1
            },
        )?;
        run.key("ctrl+w")?;
        run.wait_for(
            &format!("Ctrl+W closed the {label} section's tab"),
            WAIT,
            |s| {
                s["internal_page"].is_null()
                    && settings(s)["any"] == false
                    && s["tabs"].as_array().map_or(0, Vec::len) == 1
            },
        )?;
    }
    // A narrow window: the sections in a row across the top, the page under it. Ctrl+, opens the section shown
    // last (Extensions, by its command above).
    resize(&mut run, 560.0, 560.0)?;
    run.key("ctrl+comma")?;
    let s = run.wait_for("the settings page in a narrow window", WAIT, |s| {
        s["internal_page"] == "Extensions"
            && settings(s)["section"] == EXTENSIONS as i64
            && settings(s)["across"] == true
    })?;
    check(
        f(&settings(&s)["nav_step"][0]) > 0.0 && f(&settings(&s)["nav_step"][1]) == 0.0,
        &format!("the sections step across ({})", settings(&s)["nav_step"]),
        &s,
    )?;
    shot(&mut run, &dir, "settings-narrow")?;
    section(&mut run, KEYBOARD, "Settings")?;
    shot(&mut run, &dir, "settings-narrow-terminal")?;
    section(&mut run, SHIELD, "Shield")?;
    shot(&mut run, &dir, "settings-narrow-adblock")?;
    println!("  shots in {}", dir.display());
    run.quit()
}

/// Opens the settings page's Terminal section with Ctrl+, and a click on its name.
fn terminal_section(run: &mut Run) -> Result<Value, String> {
    run.key("ctrl+comma")?;
    run.wait_for("the settings page", WAIT, |s| {
        s["internal_page"] == "Settings"
    })?;
    section(run, KEYBOARD, "Settings")
}

/// A chord through the main window while the settings page waits for keys; the state once the page answered.
fn record(run: &mut Run, key: &str) -> Result<Value, String> {
    let before = run
        .state()
        .map(|s| settings(&s)["key_note"].clone())
        .unwrap_or(Value::Null);
    run.cmd(json!({"do": "chord", "key": key}))?;
    run.wait_for(&format!("the page's answer to {key}"), WAIT, |s| {
        settings(s)["recording"] == false || settings(s)["key_note"] != before
    })
}

/// `settings-term-key`.
pub fn term_key(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let dir = shots_dir(ctx, &run)?;
    resize(&mut run, 1100.0, 760.0)?;
    let s = terminal_section(&mut run)?;
    check(
        settings(&s)["term_key"] == "Ctrl+`" && settings(&s)["term_key_default"] == true,
        "the terminal's key is Ctrl+` at first",
        &s,
    )?;
    let change = middle(&settings(&s)["key_change"]);
    // Change, then Escape: nothing changes.
    click(&mut run, change)?;
    run.wait_for("the page waits for keys", WAIT, |s| {
        settings(s)["recording"] == true
    })?;
    run.cmd(json!({"do": "chord", "key": "esc"}))?;
    let s = run.wait_for("Escape cancelled", WAIT, |s| {
        settings(s)["recording"] == false && s["internal_page"] == "Settings"
    })?;
    check(
        settings(&s)["term_key"] == "Ctrl+`",
        "Escape kept the key",
        &s,
    )?;
    // Refused: a browser key, a bare key. Each says why and the page waits on.
    click(&mut run, change)?;
    run.wait_for("the page waits again", WAIT, |s| {
        settings(s)["recording"] == true
    })?;
    let s = record(&mut run, "ctrl+t")?;
    let note = settings(&s)["key_note"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    check(
        settings(&s)["recording"] == true
            && settings(&s)["key_note_error"] == true
            && note.contains("new tab")
            && settings(&s)["term_key"] == "Ctrl+`"
            // The page's tab and the settings tab (2026-12-12: pages are tabs).
            && s["tabs"].as_array().map_or(0, Vec::len) == 2,
        &format!("Ctrl+T is refused, as the browser's (\"{note}\"), and opened no tab"),
        &s,
    )?;
    shot(&mut run, &dir, "settings-key-refused")?;
    let s = record(&mut run, "k")?;
    let note2 = settings(&s)["key_note"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    check(
        settings(&s)["recording"] == true
            && settings(&s)["key_note_error"] == true
            && note2.contains("Ctrl or Alt"),
        &format!("a bare K is refused (\"{note2}\")"),
        &s,
    )?;
    let s = record(&mut run, "ctrl+shift+k")?;
    check(
        settings(&s)["recording"] == false
            && settings(&s)["term_key"] == "Ctrl+Shift+K"
            && settings(&s)["term_key_default"] == false
            && settings(&s)["key_note_error"] == false,
        &format!("Ctrl+Shift+K is taken ({})", settings(&s)),
        &s,
    )?;
    shot(&mut run, &dir, "settings-key-changed")?;
    // Saved in settings.json.
    let file = run.profile().join("settings.json");
    let saved: Value = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    check(
        saved["terminal_options"]["toggle_key"] == "Ctrl+Shift+K",
        &format!(
            "the key is saved in settings.json ({})",
            saved["terminal_options"]
        ),
        &s,
    )?;
    // Closed: the new key opens the terminal from the window, through its own key handler.
    // Ctrl+W closes the settings tab (2026-12-12: Ctrl+, keeps it).
    run.key("ctrl+w")?;
    run.wait_for("the settings page closed", WAIT, |s| {
        s["internal_page"].is_null()
    })?;
    run.cmd(json!({"do": "chord", "key": "ctrl+shift+k"}))?;
    run.wait_for("Ctrl+Shift+K opened the terminal", SHELL_WAIT, |s| {
        term(s)["open"] == true && shell_ready(s)
    })?;
    // Ctrl+` is a plain key now: the panel stays.
    run.key("ctrl+`")?;
    std::thread::sleep(Duration::from_millis(400));
    let s = run.state().ok_or("no state")?;
    check(
        term(&s)["open"] == true,
        "Ctrl+` no longer hides the terminal",
        &s,
    )?;
    // In the panel (its own key handler): the new key hides it.
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "term-key", "key": "K", "ctrl": true, "shift": true}))?;
    run.wait_for("Ctrl+Shift+K in the panel hid it", WAIT, |s| {
        term(s)["open"] == false
    })?;
    // Through the app's key command too (the e2e's own key path; the page's key hook is not driven here, it shares
    // `chord_of`: a known gap in plan.md), and in the detached window.
    run.key("ctrl+shift+k")?;
    run.wait_for("Ctrl+Shift+K opened it again", WAIT, |s| {
        term(s)["open"] == true
    })?;
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("the panel detached", WAIT, |s| !term(s)["window"].is_null())?;
    run.cmd(json!({"do": "chord", "key": "ctrl+shift+k", "in": "detached"}))?;
    run.wait_for("Ctrl+Shift+K in the detached window hid it", WAIT, |s| {
        term(s)["open"] == false && term(s)["window"].is_null()
    })?;
    run.key("ctrl+shift+k")?;
    run.wait_for("the detached window back", WAIT, |s| {
        term(s)["open"] == true && !term(s)["window"].is_null()
    })?;
    run.cmd(json!({"do": "term-dock", "place": "detach"}))?;
    run.wait_for("docked again", WAIT, |s| term(s)["docked"] == true)?;
    // Reset: Ctrl+` again, saved.
    run.cmd(json!({"do": "term-key-reset"}))?;
    let s = run.wait_for("the key reset", WAIT, |s| {
        settings(s)["term_key"] == "Ctrl+`" && settings(s)["term_key_default"] == true
    })?;
    run.key("ctrl+`")?;
    run.wait_for("Ctrl+` hides the terminal again", WAIT, |s| {
        term(s)["open"] == false
    })?;
    let saved: Value = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    check(
        saved["terminal_options"]["toggle_key"] == "Ctrl+`",
        &format!("the reset is saved ({})", saved["terminal_options"]),
        &s,
    )?;
    run.quit()
}

fn quick_key(s: &Value) -> &Value {
    &s["settings"]["quick_key"]
}

/// A chord through the main window while the page waits for the quick message key; the state once the page answered.
fn record_quick(run: &mut Run, key: &str) -> Result<Value, String> {
    let before = run
        .state()
        .map(|s| quick_key(&s)["note"].clone())
        .unwrap_or(Value::Null);
    run.cmd(json!({"do": "chord", "key": key}))?;
    run.wait_for(&format!("the page's answer to {key}"), WAIT, |s| {
        quick_key(s)["recording"] == false || quick_key(s)["note"] != before
    })
}

/// `settings-quick-key`: the Terminal section's second key row changes the quick message bar's key (Max, 2026-12-09:
/// "let it be remappable"), with the terminal key's rules: the terminal's own key and a browser key are refused with
/// a reason, Ctrl+Shift+K is taken and saved, then opens the bar while Ctrl+Space no longer does; the General
/// section's Backgrounds line names the new key; Reset brings Ctrl+Space back.
pub fn quick_key_row(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let dir = shots_dir(ctx, &run)?;
    resize(&mut run, 1100.0, 760.0)?;
    let s = terminal_section(&mut run)?;
    check(
        quick_key(&s)["key"] == "Ctrl+Space" && quick_key(&s)["default"] == true,
        &format!(
            "the quick message key is Ctrl+Space at first ({})",
            quick_key(&s)
        ),
        &s,
    )?;
    // Under the e2e no key is registered with Windows; what would be is read (Ctrl, no repeat, Space).
    check(
        quick_key(&s)["front_key"] == json!({"mods": 0x4002, "vk": 0x20}),
        "Windows would hand the window Ctrl+Space",
        &s,
    )?;
    let change = middle(&quick_key(&s)["change"]);
    click(&mut run, change)?;
    let s = run.wait_for("the page waits for the quick message key", WAIT, |s| {
        quick_key(s)["recording"] == true
    })?;
    check(
        settings(&s)["recording"] == false && quick_key(&s)["front_key"].is_null(),
        "only one row waits, and no key is taken from Windows while it does",
        &s,
    )?;
    // The terminal's key and a browser key are refused, each with its reason.
    let s = record_quick(&mut run, "ctrl+`")?;
    let note = quick_key(&s)["note"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    check(
        quick_key(&s)["recording"] == true
            && quick_key(&s)["note_error"] == true
            && note.contains("terminal")
            && term(&s)["open"] != true,
        &format!("Ctrl+` is refused, as the terminal's (\"{note}\"), and opened nothing"),
        &s,
    )?;
    let s = record_quick(&mut run, "ctrl+l")?;
    let note = quick_key(&s)["note"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    check(
        quick_key(&s)["recording"] == true && note.contains("address"),
        &format!("Ctrl+L is refused (\"{note}\")"),
        &s,
    )?;
    shot(&mut run, &dir, "settings-quick-key-refused")?;
    let s = record_quick(&mut run, "ctrl+shift+k")?;
    check(
        quick_key(&s)["recording"] == false
            && quick_key(&s)["key"] == "Ctrl+Shift+K"
            && quick_key(&s)["default"] == false
            && quick_key(&s)["note_error"] == false
            && quick_key(&s)["front_key"] == json!({"mods": 0x4006, "vk": 0x4B}),
        &format!("Ctrl+Shift+K is taken ({})", quick_key(&s)),
        &s,
    )?;
    shot(&mut run, &dir, "settings-quick-key-changed")?;
    let file = run.profile().join("settings.json");
    let saved: Value = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    check(
        saved["quick_message"]["key"] == "Ctrl+Shift+K",
        &format!(
            "the key is saved in settings.json ({})",
            saved["quick_message"]
        ),
        &s,
    )?;
    // The terminal may not take it now.
    click(&mut run, middle(&settings(&s)["key_change"]))?;
    run.wait_for("the terminal's row waits", WAIT, |s| {
        settings(s)["recording"] == true
    })?;
    let s = record(&mut run, "ctrl+shift+k")?;
    let note = settings(&s)["key_note"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    check(
        settings(&s)["recording"] == true && note.contains("quick message"),
        &format!("the terminal's row refuses Ctrl+Shift+K (\"{note}\")"),
        &s,
    )?;
    run.cmd(json!({"do": "chord", "key": "esc"}))?;
    run.wait_for("the wait cancelled", WAIT, |s| {
        settings(s)["recording"] == false
    })?;
    // The Search and Downloads section's Backgrounds line names the key.
    section(&mut run, SEARCH, "Settings")?;
    shot(&mut run, &dir, "settings-quick-key-backgrounds")?;
    // Closed: Ctrl+Space is no chord now; Ctrl+Shift+K opens the bar.
    // Ctrl+W closes the settings tab (2026-12-12: Ctrl+, keeps it).
    run.key("ctrl+w")?;
    run.wait_for("the settings page closed", WAIT, |s| {
        s["internal_page"].is_null()
    })?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    std::thread::sleep(Duration::from_millis(500));
    let s = run.state().ok_or("no state")?;
    check(
        s["quick"]["state"] == "closed",
        "Ctrl+Space no longer opens the bar",
        &s,
    )?;
    run.cmd(json!({"do": "chord", "key": "ctrl+shift+k"}))?;
    run.wait_for(
        "Ctrl+Shift+K opened the bar, its field has the keys",
        WAIT,
        |s| s["quick"]["state"] == "open" && s["quick"]["focused"] == true,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed", WAIT, |s| s["quick"]["state"] == "closed")?;
    // Reset: Ctrl+Space again, saved.
    run.cmd(json!({"do": "quick-key-reset"}))?;
    let s = run.wait_for("the key reset", WAIT, |s| {
        quick_key(s)["key"] == "Ctrl+Space" && quick_key(s)["default"] == true
    })?;
    let saved: Value = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    check(
        saved["quick_message"]["key"] == "Ctrl+Space",
        &format!("the reset is saved ({})", saved["quick_message"]),
        &s,
    )?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    run.wait_for("Ctrl+Space opens the bar again", WAIT, |s| {
        s["quick"]["state"] == "open"
    })?;
    run.quit()
}

/// The number of terminal tabs.
fn tab_count(s: &Value) -> usize {
    term(s)["panel"]["tabs"].as_array().map_or(0, Vec::len)
}

/// `settings-term-start`.
pub fn term_start(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let dir = shots_dir(ctx, &run)?;
    resize(&mut run, 1100.0, 760.0)?;
    // A tab open before the change: left as it is.
    open(&mut run)?;
    let mark = "fb-started-28";
    run.cmd(json!({"do": "term-start", "index": 4, "command": format!("echo {mark}")}))?;
    let s = terminal_section(&mut run)?;
    check(
        settings(&s)["term_start"] == 4 && settings(&s)["term_command"] == format!("echo {mark}"),
        &format!("the page shows the custom start ({})", settings(&s)),
        &s,
    )?;
    shot(&mut run, &dir, "settings-term-start")?;
    let saved: Value = std::fs::read_to_string(run.profile().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    check(
        saved["terminal_options"]["start_with"] == "custom"
            && saved["terminal_options"]["custom_command"] == format!("echo {mark}"),
        &format!("the start is saved ({})", saved["terminal_options"]),
        &s,
    )?;
    // Ctrl+W closes the settings tab (2026-12-12: Ctrl+, keeps it).
    run.key("ctrl+w")?;
    run.wait_for("the settings page closed", WAIT, |s| {
        s["internal_page"].is_null()
    })?;
    let s = run.state().ok_or("no state")?;
    check(
        !has_row(&s, mark),
        "the tab open before the change did not run the command",
        &s,
    )?;
    // A new tab runs it.
    run.cmd(json!({"do": "term-new-tab"}))?;
    run.wait_for("a new tab ran the start command", SHELL_WAIT, |s| {
        tab_count(s) == 2 && has_row(s, mark)
    })?;
    // A command that is not found: it is typed (the shell's error names it), and the shell stays and answers.
    let missing = "fb-no-such-command-28";
    run.cmd(json!({"do": "term-start", "index": 4, "command": missing}))?;
    run.cmd(json!({"do": "term-new-tab"}))?;
    // Two rows name it: the line it was typed on and the shell's error under it.
    run.wait_for(
        "a third tab, its shell up, the missing command typed and refused",
        SHELL_WAIT,
        |s| {
            tab_count(s) == 3
                && shell_ready(s)
                && screen(s).iter().filter(|r| r.contains(missing)).count() >= 2
        },
    )?;
    run_line(&mut run, "echo fb-still-here", "fb-still-here")?;
    // Shell only again, with a custom command that would print a mark of its own still saved: a new tab runs
    // nothing, given time to have run it.
    // PR 30: Antigravity is a choice of its own, saved as `agy` (not run here: it would start a real session).
    let s = run.cmd(json!({"do": "term-start", "index": 3}))?;
    let saved: Value = std::fs::read_to_string(run.profile().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    check(
        saved["terminal_options"]["start_with"] == "agy",
        &format!("Antigravity is saved ({})", saved["terminal_options"]),
        &s,
    )?;
    let plain_mark = "fb-plain-28";
    run.cmd(json!({"do": "term-start", "index": 4, "command": format!("echo {plain_mark}")}))?;
    run.cmd(json!({"do": "term-start", "index": 0}))?;
    run.cmd(json!({"do": "term-new-tab"}))?;
    run.wait_for("a fourth tab, plain", SHELL_WAIT, |s| {
        tab_count(s) == 4 && shell_ready(s)
    })?;
    std::thread::sleep(Duration::from_millis(1200));
    let s = run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    check(
        !has_row(&s, plain_mark) && !has_row(&s, mark),
        "a plain tab ran no start command",
        &s,
    )?;
    run.quit()
}

/// The dock list's box in the main window (0 wide while closed).
fn menu_w(s: &Value) -> f64 {
    f(&s["layout"]["term_menu"][2])
}

/// Picks item `k` of the open list in the main window and waits for the panel at `place`.
fn pick(run: &mut Run, k: usize, place: &str) -> Result<Value, String> {
    let s = run.state().ok_or("no state")?;
    let (x, y) = dock_item(&s["layout"], k);
    click(run, (x.round() as i64, y.round() as i64))?;
    run.wait_for(&format!("the panel at {place} from the list"), WAIT, |s| {
        term(s)["place"] == place && menu_w(s) <= 0.0
    })
}

/// Opens the list with a click on the dock button in the main window.
fn open_list(run: &mut Run, what: &str) -> Result<Value, String> {
    let s = run.state().ok_or("no state")?;
    click(run, middle(&s["layout"]["dock_chip"]))?;
    run.wait_for(&format!("{what}: the list open"), WAIT, |s| menu_w(s) > 0.0)
}

/// The list, closed with the pointer still on the button, stays closed past the hover's wait (150 ms).
fn stays_closed(run: &mut Run, when: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(450));
    let s = run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    check(
        menu_w(&s) <= 0.0,
        &format!("the list stays closed {when} with the pointer on the button"),
        &s,
    )
}

/// `term-dock-list`.
pub fn dock_list(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx)?;
    let dir = shots_dir(ctx, &run)?;
    resize(&mut run, 1100.0, 760.0)?;
    open(&mut run)?;
    // The panel at the right to begin with (the e2e's default side is the bottom).
    run.cmd(json!({"do": "term-dock", "place": "right"}))?;
    run.wait_for("the panel at the right", WAIT, |s| {
        term(s)["place"] == "right" && term(s)["docked"] == true
    })?;
    // The pointer resting on the button opens the list; leaving it closes it.
    let s = run.state().ok_or("no state")?;
    let (bx, by) = middle(&s["layout"]["dock_chip"]);
    run.cmd(json!({"do": "hover-at", "x": bx, "y": by}))?;
    let s = run.wait_for("the list open on hover", WAIT, |s| menu_w(s) > 0.0)?;
    let l = &s["layout"];
    check(
        f(&l["term_menu"][0]) >= f(&l["term"][0]) - 1.0
            && f(&l["term_menu"][0]) + f(&l["term_menu"][2])
                <= f(&l["term"][0]) + f(&l["term"][2]) + 1.0,
        &format!(
            "the list {} is inside the panel {}, never over the page",
            l["term_menu"], l["term"]
        ),
        &s,
    )?;
    shot(&mut run, &dir, "dock-list-hover")?;
    let page = &s["layout"]["page"];
    let (px, py) = middle(page);
    run.cmd(json!({"do": "hover-at", "x": px, "y": py}))?;
    run.wait_for("the list gone when the pointer left", WAIT, |s| {
        menu_w(s) <= 0.0
    })?;
    // A click keeps it; each place in turn.
    open_list(&mut run, "right")?;
    shot(&mut run, &dir, "dock-list-right")?;
    pick(&mut run, 1, "bottom")?;
    open_list(&mut run, "bottom")?;
    shot(&mut run, &dir, "dock-list-bottom")?;
    pick(&mut run, 2, "left")?;
    open_list(&mut run, "left")?;
    shot(&mut run, &dir, "dock-list-left")?;
    pick(&mut run, 0, "right")?;
    open_list(&mut run, "right again")?;
    let s = run.state().ok_or("no state")?;
    let (x, y) = dock_item(&s["layout"], 3);
    click(&mut run, (x.round() as i64, y.round() as i64))?;
    let s = run.wait_for("the panel detached from the list", WAIT, |s| {
        term(s)["place"] == "detached" && !term(s)["window"]["dock"].is_null()
    })?;
    // The detached window's own list: it opens on a click and docks the panel at the right.
    let w = &term(&s)["window"];
    let (dx, dy) = middle(&w["dock"]);
    run.cmd(json!({"do": "detached-pointer", "x": dx, "y": dy}))?;
    let s = run.wait_for("the detached window's list", WAIT, |s| {
        f(&term(s)["window"]["menu"][2]) > 0.0
    })?;
    let shot_path = dir.join("dock-list-detached.png");
    let snap = run.cmd(json!({"do": "detached-snapshot", "path": shot_path.to_string_lossy()}))?;
    check(
        snap["snapshot"]["error"].is_null() && shot_path.is_file(),
        &format!("the detached window's shot ({})", snap["snapshot"]),
        &s,
    )?;
    println!("  dock-list-detached: {}", snap["snapshot"]);
    let w = &term(&s)["window"];
    let m = &w["menu"];
    let (iw, ih) = (f(&w["menu_item"][0]), f(&w["menu_item"][1]));
    let (x, y) = if w["menu_across"] == true {
        (f(&m[0]) + 4.0 + iw / 2.0, f(&m[1]) + f(&m[3]) / 2.0)
    } else {
        (f(&m[0]) + f(&m[2]) / 2.0, f(&m[1]) + 4.0 + ih / 2.0)
    };
    run.cmd(json!({"do": "detached-pointer", "x": x.round() as i64, "y": y.round() as i64}))?;
    run.wait_for("docked at the right from the detached window", WAIT, |s| {
        term(s)["place"] == "right" && term(s)["docked"] == true && term(s)["window"].is_null()
    })?;
    // The keyboard: the button's click gives it the keys; Down moves to Bottom, Enter picks it.
    open_list(&mut run, "keys")?;
    run.cmd(json!({"do": "press", "key": "down"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("Down and Enter docked the panel at the bottom", WAIT, |s| {
        term(s)["place"] == "bottom" && menu_w(s) <= 0.0
    })?;
    // Escape closes the list, nothing moves.
    open_list(&mut run, "escape")?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    let s = run.wait_for("Escape closed the list", WAIT, |s| menu_w(s) <= 0.0)?;
    check(term(&s)["place"] == "bottom", "Escape moved nothing", &s)?;
    // Closed with the pointer still on the button (a click that leaves the pointer there): the list stays closed
    // past the hover's 150 ms wait, after Escape and after a second click.
    let s = run.state().ok_or("no state")?;
    let (bx, by) = middle(&s["layout"]["dock_chip"]);
    let (px, py) = middle(&s["layout"]["page"]);
    let click_stay =
        |run: &mut Run| run.cmd(json!({"do": "click-at", "x": bx, "y": by, "stay": true}));
    click_stay(&mut run)?;
    run.wait_for("the list open, the pointer on the button", WAIT, |s| {
        menu_w(s) > 0.0
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("Escape closed the list again", WAIT, |s| menu_w(s) <= 0.0)?;
    stays_closed(&mut run, "after Escape")?;
    click_stay(&mut run)?;
    run.wait_for("the list open by a click", WAIT, |s| menu_w(s) > 0.0)?;
    click_stay(&mut run)?;
    run.wait_for("a second click closed the list", WAIT, |s| menu_w(s) <= 0.0)?;
    stays_closed(&mut run, "after a second click")?;
    // Once the pointer has left the button, resting on it opens the list again.
    run.cmd(json!({"do": "hover-at", "x": px, "y": py}))?;
    std::thread::sleep(Duration::from_millis(300));
    run.cmd(json!({"do": "hover-at", "x": bx, "y": by}))?;
    run.wait_for("the list on hover again", WAIT, |s| menu_w(s) > 0.0)?;
    run.cmd(json!({"do": "hover-at", "x": px, "y": py}))?;
    run.wait_for("the hover's list gone", WAIT, |s| menu_w(s) <= 0.0)?;
    // The shell lived through every move.
    run_line(&mut run, "echo fb-dock-ok", "fb-dock-ok")?;
    println!("  shots in {}", dir.display());
    run.quit()
}
