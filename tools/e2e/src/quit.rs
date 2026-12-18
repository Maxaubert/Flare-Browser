//! A closed browser ends as a process. Each scenario closes through the window's own close request
//! (`WM_CLOSE`, not the hook's quit file) and waits for the exit.

use super::{Ctx, Run};
use serde_json::json;
use std::time::Duration;

/// The log's line for a loop that had to be ended from inside, and the one for a process that was ended.
const DIRECT: &str = "ending the event loop directly";
const KILLED: &str = "the process is ended";

fn close(ctx: &Ctx, cmds: &[&str]) -> Result<String, String> {
    let mut run = Run::start(ctx, &format!("{}/boot", ctx.base))?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    for cmd in cmds {
        // The last one ends the app, maybe before its answer is read: the exit is what counts.
        let _ = run.cmd(json!({ "do": cmd }));
    }
    run.ended()?;
    let log = std::fs::read_to_string(fb_win::paths::log_dir(run.profile()).join("fb.log"))
        .map_err(|e| format!("the log: {e}"))?;
    if !log.contains("the views closed") {
        return Err("the app ended without its shutdown".into());
    }
    if log.contains(KILLED) {
        return Err("the process had to be ended".into());
    }
    Ok(log)
}

/// `quit-close-window`: the main window's close ends the app, by the posted quit.
pub fn close_window(ctx: &Ctx) -> Result<(), String> {
    let log = close(ctx, &["close-window"])?;
    if log.contains(DIRECT) {
        return Err("the posted quit did not end the loop".into());
    }
    Ok(())
}

/// `quit-close-all-windows`: the same when every window of the app is told to close, the event loop's own
/// hidden one too (it must live through it).
pub fn close_all_windows(ctx: &Ctx) -> Result<(), String> {
    let log = close(ctx, &["close-all-windows"])?;
    if log.contains(DIRECT) {
        return Err("the event loop's window did not live through the close".into());
    }
    Ok(())
}

/// `quit-no-wake`: with the event loop's window gone no quit can be posted, and the app still ends.
pub fn no_wake(ctx: &Ctx) -> Result<(), String> {
    let log = close(ctx, &["lose-loop-window", "close-window"])?;
    if !log.contains(DIRECT) {
        return Err("the loop's window was not lost: the scenario proves nothing".into());
    }
    Ok(())
}
