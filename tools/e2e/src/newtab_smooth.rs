//! `newtab-smooth`: new tabs just appear. What the window really shows is recorded frame by frame while tabs are
//! opened one by one and as fast as a held Ctrl+T: no frame may have an empty page area, and no address list may
//! open. Then a new tab page's lost GPU canvas (too many of them, or a GPU reset) must be replaced, never left as the
//! pale grey sheet with a sad face.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Ctx, Run, frames, shots};

/// Under this share of samples off the commonest colour a frame is empty (the ground, black, one flat picture).
const FLAT: f64 = 0.004;

/// The front view's box, once it is shown and its page has had time to paint.
fn area(run: &mut Run) -> Result<frames::Area, String> {
    let s = run.cmd(json!({"do": "noop"}))?;
    let front = s["active"].clone();
    let b: Vec<i32> = s["tabs"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == front))
        .and_then(|t| t["probe"]["bounds"].as_array())
        .map(|b| {
            b.iter()
                .filter_map(|v| v.as_i64().and_then(|v| i32::try_from(v).ok()))
                .collect()
        })
        .unwrap_or_default();
    let [x, y, w, h] = <[i32; 4]>::try_from(b).map_err(|_| "no bounds of the front view")?;
    Ok(frames::Area {
        x,
        y,
        w,
        h,
        skip: (0, 0),
    })
}

fn open(run: &mut Run, then_ms: u64, listed: &mut u32) -> Result<(), String> {
    let s = run.key("ctrl+t")?;
    if s["records"]["suggestions"]
        .as_array()
        .is_some_and(|l| !l.is_empty())
    {
        *listed += 1;
    }
    std::thread::sleep(Duration::from_millis(then_ms));
    Ok(())
}

fn shot(run: &mut Run, name: &str) -> Result<(), String> {
    if let Some(dir) = std::env::var_os("FB_E2E_SHOT_DIR") {
        let pic = shots::window_with(run.hwnd()?, None)?;
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        std::fs::write(path, shots::png(&pic)).map_err(|e| format!("a picture: {e}"))?;
    }
    Ok(())
}

/// The canvas of the page in front: is one up, and is its GPU context alive.
const CANVAS: &str = "(function(){var c=document.getElementById('wc'),g=c.getContext('webgl2');\
return {shown:getComputedStyle(c).display!=='none',alive:!!g&&!g.isContextLost()}})()";

/// How the page in front is drawn at first: the entrance animations of its parts, and what would show of it before
/// its settings are in (the page is marked `live` only then).
const FIRST_LOOK: &str = "(function(){var r=document.documentElement,q=function(s){return getComputedStyle(\
document.querySelector(s))},a=[q('.hero > .search').animationName,q('.gi').animationName,q('.tile').animationName];\
r.classList.remove('live');var v=[q('#page').visibility,q('#wc').visibility];r.classList.add('live');\
return {moving:a.filter(function(n){return n!=='none'}).length,early:v.filter(function(n){return n!=='hidden'}).length}})()";

pub fn smooth(ctx: &Ctx) -> Result<(), String> {
    let flags = [
        OsString::from("--e2e-web-ntp"),
        OsString::from("--e2e-motion"),
    ];
    let url = format!("{}/page-a", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags, crate::tab_perf::prepare)?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    std::thread::sleep(Duration::from_secs(3));
    // An extension's welcome page of a first install is not part of it.
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["tabs"].as_array().is_some_and(|t| t.len() > 1) {
        run.key("ctrl+w")?;
        std::thread::sleep(Duration::from_secs(2));
    }
    let mut listed = 0;
    let mut wrong = Vec::new();
    open(&mut run, 3000, &mut listed)?;
    let first: Value = run.script(false, FIRST_LOOK)?;
    println!("a new tab page at first: {first}");
    if first["moving"] != 0 {
        wrong.push(format!("parts of a new tab page still animate in: {first}"));
    }
    if first["early"] != 0 {
        wrong.push(format!(
            "a new tab page shows before its settings are in: {first}"
        ));
    }
    let a = area(&mut run)?;
    shot(&mut run, "newtab")?;
    let rec = frames::Recorder::start(run.hwnd()?, a, [0, 0, 0]);
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..5 {
        open(&mut run, 900, &mut listed)?;
    }
    // Held down: the keyboard's repeat.
    for _ in 0..12 {
        open(&mut run, 30, &mut listed)?;
    }
    std::thread::sleep(Duration::from_secs(3));
    let frames = rec.finish()?;
    let flat: Vec<&frames::Frame> = frames.iter().filter(|f| f.detail < FLAT).collect();
    let least = frames.iter().map(|f| f.detail).fold(1.0, f64::min);
    println!(
        "{} frames, {} empty, least detail {least:.4}, list seen after {listed} opens",
        frames.len(),
        flat.len()
    );
    if frames.len() < 100 {
        wrong.push(format!("only {} frames recorded", frames.len()));
    }
    for f in flat.iter().take(8) {
        println!("  empty at {} (frame clock, ms), mean {:?}", f.ms, f.mean);
    }
    if let Some(f) = flat.first() {
        wrong.push(format!(
            "{} of {} frames had an empty page area (the first: mean colour {:?})",
            flat.len(),
            frames.len(),
            f.mean
        ));
    }
    if listed > 0 {
        wrong.push(format!("an address list was open after {listed} new tabs"));
    }
    // The first new tab page, now long behind: more pages were opened than the engine keeps GPU contexts for.
    run.cmd(json!({"do": "pick", "index": 1}))?;
    std::thread::sleep(Duration::from_secs(2));
    let old: Value = run.script(false, CANVAS)?;
    println!("an old new tab page's canvas: {old}");
    shot(&mut run, "old-newtab")?;
    if old["shown"] == true && old["alive"] != true {
        wrong.push(format!("an old new tab page shows a lost canvas: {old}"));
    }
    // And a context lost while the page is looked at.
    run.script(
        false,
        "(document.getElementById('wc').getContext('webgl2').getExtension('WEBGL_lose_context').loseContext(),1)",
    )?;
    std::thread::sleep(Duration::from_secs(1));
    let after: Value = run.script(false, CANVAS)?;
    println!("after a lost context: {after}");
    shot(&mut run, "lost-context")?;
    if after["shown"] == true && after["alive"] != true {
        wrong.push(format!("the lost canvas stayed up: {after}"));
    }
    run.quit()?;
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
