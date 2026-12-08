//! The AI ready at once (PR 30; Max, 2026-12-07: "i want it to have claude open immediately when i open the terminal,
//! maybe open it in the background immediately on browser launch and for new tabs maybe show a loading icon instead of
//! the blank terminal until its loaded").
//!
//! - `term-ai-ready`: with new tabs set to start a command (a stand-in for a tool that takes 2.5 s to draw), the
//!   terminal's first tab starts in the background at launch: the panel is made but stays closed, nothing takes the
//!   keys, the window stays parked. Opened while the command runs, the panel shows the loading cover ("Starting your
//!   command...") over the body, not the shell's prompt; the cover goes once the command printed, and the printed row
//!   is there. A new terminal tab shows the cover again until its command printed.

use std::time::Duration;

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::term::{has_row, term};
use crate::{Ctx, Run, check_park};

const WAIT: Duration = Duration::from_secs(30);
/// What the command prints (built from two halves, so the typed line itself never reads it).
const MARK: &str = "FBREADY";
const COMMAND: &str = "Start-Sleep -Milliseconds 2500; Write-Output ('FB'+'READY')";
const COVER: &str = "Starting your command...";

fn tabs(s: &Value) -> Vec<Value> {
    term(s)["panel"]["tabs"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// `term-ai-ready`.
pub fn ai_ready(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/boot", ctx.base), |p| {
        std::fs::write(
            p.join("settings.json"),
            json!({"terminal_options": {"start_with": "custom", "custom_command": COMMAND}})
                .to_string(),
        )
    })?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    // Started in the background: made, closed, its tab waiting for the command.
    let s = run.wait_for("the terminal made at launch", WAIT, |s| {
        term(s)["prestarted"] == true && term(s)["made"] == true
    })?;
    check_park(&s)?;
    let t = term(&s);
    if t["open"] != false || !t["window"].is_null() || t["focused"] != false {
        return Err(format!("the background start showed the panel: {t}"));
    }
    let first = tabs(&s);
    if first.len() != 1 || first[0]["loading"] != "your command" {
        return Err(format!("one tab, waiting for its command: {first:?}"));
    }
    let body = &term(&s)["panel"]["body"];
    if body[0].as_u64().unwrap_or(0) == 0 || body[1].as_u64().unwrap_or(0) == 0 {
        return Err(format!(
            "the background tab has the size it will show at: {body}"
        ));
    }
    // Opened while the command runs: the cover, not the prompt.
    run.key("ctrl+`")?;
    let s = run.wait_for("the panel open with its loading cover", WAIT, |s| {
        term(s)["open"] == true && term(s)["cover"] == COVER
    })?;
    if has_row(&s, MARK) {
        return Err("the command printed before the cover showed: the check proves nothing".into());
    }
    let dir = shots_dir(ctx, &run)?;
    crate::pages::shot(&mut run, &dir, "term-loading", "colours", true)?;
    // The cover goes once the command printed (never before).
    let s = run.wait_for("the cover gone", WAIT, |s| term(s)["cover"] == "")?;
    let t = tabs(&s);
    if !has_row(&s, MARK) || !t[0]["loading"].is_null() {
        return Err(format!(
            "the cover went before the command printed: {:?}",
            term(&s)["panel"]["screen"]
        ));
    }
    crate::pages::shot(&mut run, &dir, "term-ready", "colours", true)?;
    // A new tab: the cover again, then gone once its command printed.
    run.cmd(json!({"do": "term-new-tab"}))?;
    run.wait_for("the new tab's loading cover", WAIT, |s| {
        tabs(s).len() == 2 && term(s)["cover"] == COVER
    })?;
    run.wait_for("the new tab's cover gone after its command", WAIT, |s| {
        term(s)["cover"] == "" && has_row(s, MARK) && tabs(s).iter().all(|t| t["loading"].is_null())
    })?;
    run.quit()
}
