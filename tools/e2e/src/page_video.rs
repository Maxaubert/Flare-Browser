//! `page-video` (issue 133): no picture is taken of a page while it shows a video, since each one makes the video blink on
//! the screen. The blink itself needs a real screen, so this reads that no picture is there.

use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title, start_with_settings, tabs};
use crate::{Ctx, Run};

fn pictured(run: &mut Run) -> Result<(bool, Value), String> {
    let s = run.cmd(json!({"do": "noop"}))?;
    let yes = tabs(&s).first().is_some_and(|t| t["pictured"] == true);
    Ok((yes, s))
}

fn waits_for_picture(run: &mut Run, what: &str) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    loop {
        let (yes, s) = pictured(run)?;
        if yes {
            return Ok(());
        }
        check(t0.elapsed() < WAIT, what, &s)?;
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn video(ctx: &Ctx) -> Result<(), String> {
    for path in ["/video", "/video?shadow"] {
        let mut run =
            start_with_settings(ctx, path, "fb-e2e video", json!({"appearance": "dark"}))?;
        run.wait_for("the page", WAIT, |s| {
            front_title(s, "fb-e2e video") && s["loading"] != true
        })?;
        // Two and a half times the pictures' rhythm.
        let t0 = std::time::Instant::now();
        while t0.elapsed() < Duration::from_secs(5) {
            let (yes, s) = pictured(&mut run)?;
            check(!yes, &format!("{path}: a picture over a video"), &s)?;
            std::thread::sleep(Duration::from_millis(200));
        }
        if path == "/video" {
            // Left, it gets its picture for the switcher.
            run.key("ctrl+t")?;
            waits_for_picture(&mut run, "the page left has no picture")?;
        } else {
            // The video goes: the page is an ordinary one again.
            run.script(false, "document.getElementById('at').remove()")?;
            waits_for_picture(&mut run, "no picture after the video went")?;
        }
        run.quit()?;
    }
    Ok(())
}
