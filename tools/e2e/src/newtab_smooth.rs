//! `newtab-smooth`: new tabs just appear. What the window really shows is recorded frame by frame while tabs are
//! opened one by one and as fast as a held Ctrl+T: no frame may have an empty page area, and no address list may
//! open. Then a new tab page's lost GPU canvas (too many of them, or a GPU reset) must be replaced, never left as the
//! pale grey sheet with a sad face.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};

use crate::server::LATE_TITLE;
use crate::tabs::{active, check, front_title, tabs};
use crate::{Ctx, Run, frames, shots};

/// Under this share of samples off the commonest colour a frame is empty (the ground, black, one flat picture).
const FLAT: f64 = 0.004;

/// The green page's colour.
const GREEN: [u8; 3] = [0x1f, 0xa0, 0x40];

/// Prints the frames with an empty page area while tabs `did` ("opened", "closed"), each with the app's log lines
/// around it. What is wrong, if there are any.
fn empty_while(run: &Run, did: &str, seen: &[frames::Frame]) -> Option<String> {
    let bare: Vec<&frames::Frame> = seen.iter().filter(|f| f.detail < FLAT).collect();
    println!(
        "while tabs {did}: {} frames, {} empty",
        seen.len(),
        bare.len()
    );
    let log = read_log(run);
    for f in bare.iter().take(4) {
        println!("  empty at {} (frame clock, ms), mean {:?}", f.ms, f.mean);
        let near: Vec<String> = (seen.iter())
            .filter(|n| n.ms.abs_diff(f.ms) <= 100)
            .map(|n| format!("{}:{:.3}", n.ms, n.detail))
            .collect();
        println!("  the frames around it: {}", near.join(" "));
        for line in frames::log_near(&log, f.ms, 600, 100) {
            println!("    {line}");
        }
    }
    (!bare.is_empty()).then(|| {
        format!(
            "{} of {} frames had an empty page area while tabs {did}",
            bare.len(),
            seen.len()
        )
    })
}

/// Rounds of [`fast`], and the new tabs of each.
const ROUNDS: usize = 5;
const TABS: usize = 8;

/// `newtab-close-fast`: only the closes of a held Ctrl+W, many times over (issue 134: a frame now and then was empty,
/// on a slow PC only).
pub fn close_fast(ctx: &Ctx) -> Result<(), String> {
    fast(ctx, None)
}

/// `newtab-url-fast`: a held Ctrl+T and a held Ctrl+W with new tabs at the person's own address, whose load is slow.
/// They are never made ahead and wait for their first paint, so both the opens and the closes are looked at. The
/// page from before stays up until the new one has painted: that is no fault here, only an empty frame is.
pub fn url_fast(ctx: &Ctx) -> Result<(), String> {
    fast(ctx, Some(format!("{}/slow-picture", ctx.base)))
}

/// Tabs opened and closed at key-repeat speed, the closes recorded; with an `own` new tab address the opens too.
fn fast(ctx: &Ctx, own: Option<String>) -> Result<(), String> {
    let flags = [
        OsString::from("--e2e-web-ntp"),
        OsString::from("--e2e-motion"),
    ];
    let mut run = Run::start_with(ctx, &format!("{}/green", ctx.base), &flags, |p| {
        prepare(p)?;
        own.as_deref()
            .map_or(Ok(()), |a| crate::tab_perf::own_address(p, a))
    })?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let mut listed = 0;
    // The first page's box: a new tab's own is below the window while it waits.
    let a = area(&mut run)?;
    open(&mut run, 2000, &mut listed)?;
    if own.is_some() {
        run.wait_for(
            "the own address in the new tab",
            Duration::from_secs(10),
            |s| front_title(s, "fb-e2e slow picture"),
        )?;
    }
    let (mut opening, mut closing) = (Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        let rec = match own {
            Some(_) => Some(frames::Recorder::start(run.hwnd()?, a, [0, 0, 0])),
            None => None,
        };
        for _ in 0..TABS {
            open(&mut run, 60, &mut listed)?;
        }
        std::thread::sleep(Duration::from_millis(1500));
        if let Some(rec) = rec {
            opening.extend(rec.finish()?);
        }
        let rec = frames::Recorder::start(run.hwnd()?, a, [0, 0, 0]);
        std::thread::sleep(Duration::from_millis(200));
        for _ in 0..TABS {
            run.key("ctrl+w")?;
            std::thread::sleep(Duration::from_millis(30));
        }
        std::thread::sleep(Duration::from_millis(1200));
        closing.extend(rec.finish()?);
    }
    let wrong: Vec<String> = [("opened", &opening), ("closed", &closing)]
        .into_iter()
        .filter(|(_, seen)| !seen.is_empty())
        .filter_map(|(did, seen)| empty_while(&run, did, seen))
        .collect();
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

/// The tabs `newtab-close-sleeping` closes, each onto one that sleeps.
const SLEEPERS: usize = 4;

/// `newtab-close-sleeping`: the front tab of a restored session is closed, again and again, and the next one sleeps: its
/// view is made then, and its page is served late (`server::LATE_MS`). The closed page stays up until that one has
/// painted: no frame may be empty. On a PC so slow that the app gave up waiting (it says so in its log), a close says
/// nothing; one of them has to.
pub fn close_sleeping(ctx: &Ctx) -> Result<(), String> {
    let saved: Vec<Value> = (0..=SLEEPERS)
        .map(|i| json!({"url": format!("{}/late?n={i}", ctx.base), "title": format!("Saved {i}")}))
        .collect();
    let session = json!({"version": 1, "tabs": saved, "active": 0}).to_string();
    let flags = [OsString::from("--e2e-motion")];
    let mut run = Run::start_with(ctx, "", &flags, |p| {
        std::fs::write(p.join(fb_win::names::SESSION_FILE), session)
    })?;
    run.wait_for("the restored front tab", Duration::from_secs(30), |s| {
        tabs(s).len() == SLEEPERS + 1 && front_title(s, LATE_TITLE)
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let a = area(&mut run)?;
    let rec = frames::Recorder::start(run.hwnd()?, a, [0, 0, 0]);
    std::thread::sleep(Duration::from_millis(200));
    // The tab each close brought to the front, from when until when (wall clock, ms).
    let mut closes = Vec::new();
    for _ in 0..SLEEPERS {
        let before = run.cmd(json!({"do": "noop"}))?;
        let from = frames::wall_ms();
        let next = active(&run.key("ctrl+w")?);
        check(
            tabs(&before)
                .iter()
                .any(|t| t["id"] == next.as_str() && t["asleep"] == true),
            "the next tab did not sleep",
            &before,
        )?;
        run.wait_for("the woken tab", Duration::from_secs(5), |s| {
            active(s) == next && front_title(s, LATE_TITLE)
        })?;
        std::thread::sleep(Duration::from_millis(1000));
        closes.push((next, from, frames::wall_ms()));
    }
    let seen = rec.finish()?;
    let log = read_log(&run);
    for line in log.lines().filter(|l| l.contains("new tab shown (")) {
        println!("  {line}");
    }
    closes.retain(|(tab, _, _)| {
        !log.lines()
            .any(|l| l.contains(&format!("new tab shown (late) tab={tab} ")))
    });
    println!("{} of {SLEEPERS} closes in time", closes.len());
    if closes.is_empty() {
        return Err("no woken page painted in time: nothing to go by".into());
    }
    let judged: Vec<frames::Frame> = (seen.into_iter())
        .filter(|f| {
            closes
                .iter()
                .any(|(_, from, to)| (*from..*to).contains(&f.ms))
        })
        .collect();
    let wrong = empty_while(&run, "closed onto sleeping ones", &judged);
    run.quit()?;
    wrong.map_or(Ok(()), Err)
}

/// The front view's box, once it is shown and its page has had time to paint.
pub(crate) fn area(run: &mut Run) -> Result<frames::Area, String> {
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

/// The canvas of the page in front: is one up, is its GPU context alive, and does a row of it hold more than one
/// colour (`drawn`, read at once after a draw). A context given back with its program gone draws nothing.
const CANVAS: &str = "(function(){var c=document.getElementById('wc'),g=c.getContext('webgl2');\
return {wall:c.classList.contains('on'),shown:getComputedStyle(c).display!=='none',\
alive:!!g&&!g.isContextLost(),drawn:window.__ntp?(function(){var e=window.__ntp.engine,G=e.gl;e._draw(e.tAccum+8);\
var b=new Uint8Array(c.width*4),n={};G.readPixels(0,c.height>>1,c.width,1,G.RGBA,G.UNSIGNED_BYTE,b);\
for(var i=0;i<b.length;i+=4)n[b[i]+','+b[i+1]+','+b[i+2]]=1;return Object.keys(n).length>1})():null}})()";

/// How the page in front is drawn at first: the entrance animations of its parts, and what would show of it before
/// its settings are in (the page is marked `live` only then). Read without `calm` (Windows' animation effects off,
/// as on CI): its `.001s` transition of everything would give the value from before the change.
const FIRST_LOOK: &str = "(function(){var r=document.documentElement,q=function(s){return getComputedStyle(\
document.querySelector(s))},a=[q('.hero > .search').animationName,q('.gi').animationName,q('.tile').animationName];\
var look=function(){r.classList.remove('live');var v=[q('#page').visibility,q('#wc').visibility];\
var n=v.filter(function(x){return x!=='hidden'}).length;r.classList.add('live');q('#page').visibility;return n};\
var calm=r.classList.contains('calm');\
r.classList.remove('calm');q('#page').visibility;var early=look();r.classList.toggle('calm',calm);\
return {moving:a.filter(function(n){return n!=='none'}).length,early:early}})()";

/// The person's look, and their records when `FB_PERF_PROFILE` holds a copy of `browser.db`.
fn prepare(profile: &std::path::Path) -> std::io::Result<()> {
    crate::tab_perf::prepare(profile)?;
    if let Some(from) = std::env::var_os("FB_PERF_PROFILE") {
        let db = std::path::Path::new(&from).join("browser.db");
        if db.is_file() {
            std::fs::copy(db, profile.join("browser.db"))?;
        }
    }
    Ok(())
}

pub(crate) fn read_log(run: &Run) -> String {
    std::fs::read_to_string(run.profile().join("logs").join("fb.log")).unwrap_or_default()
}

pub fn smooth(ctx: &Ctx) -> Result<(), String> {
    let flags = [
        OsString::from("--e2e-web-ntp"),
        OsString::from("--e2e-motion"),
    ];
    let url = format!("{}/green", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags, prepare)?;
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
    let s = run.cmd(json!({"do": "noop"}))?;
    if !(s["tabs"].as_array()).is_some_and(|t| t.iter().any(|t| t["start_icon"] == 11)) {
        wrong.push("a new tab has no icon of its own".into());
    }
    let a = area(&mut run)?;
    shot(&mut run, "newtab")?;
    // The address list open over the green page, then left by a tab switch: the window has last drawn the list over
    // the page's still under the views, and must never show that again.
    run.cmd(json!({"do": "pick", "index": 0}))?;
    std::thread::sleep(Duration::from_secs(1));
    // Recorded from here: the parked window keeps what it paints only while it is being read.
    let rec = frames::Recorder::start(run.hwnd()?, a, GREEN);
    run.cmd(json!({"do": "type", "text": "green"}))?;
    run.wait_for(
        "the list over the green page's still",
        Duration::from_secs(10),
        |s| s["overlay"]["phase"] == "still",
    )?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(json!({"do": "pick", "index": 1}))?;
    std::thread::sleep(Duration::from_secs(2));
    let from = frames::wall_ms();
    for _ in 0..5 {
        open(&mut run, 900, &mut listed)?;
    }
    // Held down: the keyboard's repeat.
    for _ in 0..12 {
        open(&mut run, 30, &mut listed)?;
    }
    std::thread::sleep(Duration::from_secs(3));
    let mut frames = rec.finish()?;
    frames.retain(|f| f.ms >= from);
    let flat: Vec<&frames::Frame> = frames.iter().filter(|f| f.detail < FLAT).collect();
    // The green page is on no tab the recording shows: its colour is the old picture.
    let old = frames.iter().filter(|f| f.page_share > 0.05).count();
    println!("frames with an old picture of another tab: {old}");
    if old > 0 {
        wrong.push(format!("{old} frames showed an old picture of another tab"));
    }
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
    // Closed again: one by one, then as fast as a held Ctrl+W, and closed while the next one is still on its way.
    let rec = frames::Recorder::start(run.hwnd()?, a, [0, 0, 0]);
    std::thread::sleep(Duration::from_millis(300));
    let close = |run: &mut Run, then_ms: u64| -> Result<(), String> {
        run.key("ctrl+w")?;
        std::thread::sleep(Duration::from_millis(then_ms));
        Ok(())
    };
    for _ in 0..4 {
        close(&mut run, 700)?;
    }
    for _ in 0..6 {
        close(&mut run, 30)?;
    }
    std::thread::sleep(Duration::from_secs(1));
    for _ in 0..4 {
        open(&mut run, 60, &mut listed)?;
        close(&mut run, 500)?;
    }
    let closing = rec.finish()?;
    wrong.extend(empty_while(&run, "closed", &closing));
    // Between tabs that are there, after the list was open over another page's still; then typing at once.
    for _ in 0..3 {
        open(&mut run, 900, &mut listed)?;
    }
    run.cmd(json!({"do": "pick", "index": 0}))?;
    std::thread::sleep(Duration::from_secs(1));
    let rec = frames::Recorder::start(run.hwnd()?, a, GREEN);
    run.cmd(json!({"do": "type", "text": "green"}))?;
    std::thread::sleep(Duration::from_secs(1));
    run.cmd(json!({"do": "pick", "index": 1}))?;
    std::thread::sleep(Duration::from_secs(2));
    let from = frames::wall_ms();
    for i in [2, 3, 1, 3, 2, 1] {
        run.cmd(json!({"do": "pick", "index": i}))?;
        std::thread::sleep(Duration::from_millis(600));
    }
    let switched_at = frames::wall_ms();
    for wait in [0, 30, 100, 250] {
        run.key("ctrl+t")?;
        std::thread::sleep(Duration::from_millis(wait));
        run.cmd(json!({"do": "type", "text": "gre"}))?;
        let asked = frames::wall_ms();
        let up = run.wait_for("the list over the new page", Duration::from_secs(5), |s| {
            matches!(s["overlay"]["phase"].as_str(), Some("still" | "covering"))
        });
        println!(
            "typed {wait} ms after Ctrl+T: list up {} ({} ms)",
            up.is_ok(),
            frames::wall_ms() - asked
        );
        if let Err(e) = up {
            wrong.push(e.chars().take(200).collect());
        }
        std::thread::sleep(Duration::from_millis(600));
        run.key("ctrl+w")?;
        std::thread::sleep(Duration::from_millis(900));
    }
    let seen = rec.finish()?;
    for (what, part) in [
        (
            "switching",
            seen.iter()
                .filter(|f| f.ms >= from && f.ms < switched_at)
                .collect::<Vec<_>>(),
        ),
        (
            "typing at once",
            seen.iter().filter(|f| f.ms >= switched_at).collect(),
        ),
    ] {
        let bare = part.iter().filter(|f| f.detail < FLAT).count();
        let old = part.iter().filter(|f| f.page_share > 0.05).count();
        println!(
            "{what}: {} frames, {bare} empty, {old} with an old picture",
            part.len()
        );
        // The old picture is not held to: what the window last drew under the views can still show between two
        // tabs that are there, under the switch effect on a real screen.
        if what == "typing at once" && bare > 0 {
            wrong.push(format!(
                "{bare} empty frames while typing right after Ctrl+T"
            ));
        }
    }
    // Opened again for the canvas checks below.
    for _ in 0..10 {
        open(&mut run, 400, &mut listed)?;
    }
    std::thread::sleep(Duration::from_secs(2));
    // The first new tab page, now long behind: more pages were opened than the engine keeps GPU contexts for.
    run.cmd(json!({"do": "pick", "index": 1}))?;
    std::thread::sleep(Duration::from_secs(2));
    let old: Value = run.script(false, CANVAS)?;
    println!("an old new tab page's canvas: {old}");
    shot(&mut run, "old-newtab")?;
    if old["wall"] == true && (old["shown"] != true || old["alive"] != true || old["drawn"] != true)
    {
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
    if after["wall"] == true && (after["shown"] != true || after["alive"] != true) {
        wrong.push(format!("the lost canvas stayed up: {after}"));
    }
    let log = read_log(&run);
    let late = log.matches("new tab shown (late)").count();
    println!("new tabs shown late: {late}");
    if late > 0 {
        wrong.push(format!("{late} new tabs never said ready in time"));
    }
    run.quit()?;
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
