//! `tab-spam` (by name only: about 2 minutes; without the switch `no-threaded-animation` it failed 7 of 11 runs): tabs opened and closed fast, as a person mashing Ctrl+T and Ctrl+W, on the real engine with the web new
//! tab page and the tab switch effect on (`--e2e-motion`). After each burst the front tab must have one shown view over
//! the page area, no cover or effect window may be left, and the page area's pixels must not be flat.
//! The last steps do the same with a bar or an app page over the page, with reopened tabs and with a split view.
//! The old code, for a comparison: `FB_SPAM_FLAGS="--engine-switch-off no-threaded-animation"`.
//!
//! `FB_PERF_PROFILE` copies a profile's look and new tab settings (read only), `FB_E2E_SHOT_DIR` saves the pictures,
//! `FB_PERF_OUT` keeps the log.

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetParent, GetWindowRect,
    GetWindowThreadProcessId, IsWindowVisible,
};

use crate::{Ctx, Run, shots};

/// The pop-ups that may lie over the page and must be gone once things are at rest.
const OVER: [&str; 4] = ["FbTabGround", "FbTabSlide", "FbTabRise", "FbStillCover"];

struct Found {
    main: HWND,
    pid: u32,
    out: Vec<String>,
}

unsafe fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: a buffer of the length given.
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), 128) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

unsafe extern "system" fn top(hwnd: HWND, lparam: LPARAM) -> i32 {
    // SAFETY: `lparam` is the `&mut Found` of the call below; plain queries on the handle given.
    unsafe {
        let f = &mut *(lparam as *mut Found);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &raw mut pid);
        if pid == f.pid && IsWindowVisible(hwnd) != 0 {
            let class = class_of(hwnd);
            if OVER.contains(&class.as_str()) {
                f.out.push(class);
            }
        }
    }
    1
}

unsafe extern "system" fn child(hwnd: HWND, lparam: LPARAM) -> i32 {
    // SAFETY: as above.
    unsafe {
        let f = &mut *(lparam as *mut Found);
        if GetParent(hwnd) == f.main && IsWindowVisible(hwnd) != 0 {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &raw mut r);
            let mut at = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(f.main, &raw mut at);
            // The new tab page made ahead paints for a moment far to the right of the window (`shell/spare.rs`).
            if at.x >= 15_000 {
                return 1;
            }
            f.out.push(format!(
                "{},{},{}x{}",
                at.x,
                at.y,
                r.right - r.left,
                r.bottom - r.top
            ));
        }
    }
    1
}

/// The visible pop-ups over the page, and the visible views (child windows of the main window).
fn windows(main: isize, pid: u32) -> (Vec<String>, Vec<String>) {
    let mut over = Found {
        main: main as HWND,
        pid,
        out: Vec::new(),
    };
    let mut views = Found {
        main: main as HWND,
        pid,
        out: Vec::new(),
    };
    // Device pixels, as the app places its views: scaled, the view parked at 20,000 is at 8,900 on a 225 % screen and
    // counted as one over the page (2026-12-22).
    // SAFETY: a setting of this thread, put back below; both outlive their calls; the callbacks run only inside them.
    unsafe {
        let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        EnumWindows(Some(top), (&raw mut over) as LPARAM);
        EnumChildWindows(main as HWND, Some(child), (&raw mut views) as LPARAM);
        SetThreadDpiAwarenessContext(before);
    }
    (over.out, views.out)
}

/// The share (0 to 1) of the pixels in the box that differ from its commonest colour.
fn detail(p: &shots::Picture, [x, y, w, h]: [i64; 4]) -> f64 {
    let mut seen = std::collections::HashMap::new();
    let mut n = 0u32;
    for py in (y + 8..y + h - 8).step_by(3) {
        for px in (x + 8..x + w - 8).step_by(3) {
            if px < 0 || py < 0 || px >= i64::from(p.w) || py >= i64::from(p.h) {
                continue;
            }
            let i = usize::try_from((py * i64::from(p.w) + px) * 4).unwrap_or(0);
            *seen
                .entry([p.bgra[i], p.bgra[i + 1], p.bgra[i + 2]])
                .or_insert(0u32) += 1;
            n += 1;
        }
    }
    let most = seen.values().copied().max().unwrap_or(0);
    if n == 0 {
        0.0
    } else {
        1.0 - f64::from(most) / f64::from(n)
    }
}

/// At rest: what is wrong with what the window shows, if anything.
fn check(run: &mut Run, step: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(2500));
    let s = run.cmd(json!({"do": "noop"}))?;
    let main = run.hwnd()?;
    let front = s["active"].as_str().unwrap_or("?").to_string();
    let tab = s["tabs"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == front.as_str()))
        .cloned()
        .unwrap_or(Value::Null);
    let probe = &tab["probe"];
    let (over, views) = windows(main, run.child.id());
    let mut wrong = Vec::new();
    if s["overlay"]["phase"] != "live" {
        wrong.push(format!("phase {}", s["overlay"]["phase"]));
    }
    if probe["visible"] != true {
        wrong.push(format!("the front view is not shown: {probe}"));
    }
    if !over.is_empty() {
        wrong.push(format!("left over the page: {over:?}"));
    }
    if views.len() != 1 {
        wrong.push(format!("{} view windows shown: {views:?}", views.len()));
    }
    let b: Vec<i64> = probe["bounds"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let mut shown = 0.0;
    if let Ok(b) = <[i64; 4]>::try_from(b) {
        let pic = shots::window_with(main, None)?;
        shown = detail(&pic, b);
        if let Some(dir) = std::env::var_os("FB_E2E_SHOT_DIR") {
            let name = step.replace(' ', "-");
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            std::fs::write(path, shots::png(&pic)).map_err(|e| format!("a picture: {e}"))?;
        }
        if shown < 0.01 {
            wrong.push(format!("the page area is flat ({shown:.4})"));
        }
    } else {
        wrong.push("no bounds".into());
    }
    if shown < 0.01 {
        // A renderer that hangs answers no script (the 2026-12-20 deadlock).
        let answers = run.script(false, "1+1").is_ok();
        println!("  the page's script answers: {answers}");
    }
    println!(
        "{step}: tabs {} front {front} detail {shown:.3} views {views:?}{}",
        s["tabs"].as_array().map_or(0, Vec::len),
        if wrong.is_empty() { "" } else { " WRONG" }
    );
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("{step}: {}", wrong.join("; ")))
    }
}

fn press(run: &mut Run, key: &str, then_ms: u64) -> Result<(), String> {
    run.key(key)?;
    std::thread::sleep(Duration::from_millis(then_ms));
    Ok(())
}

fn replay(run: &mut Run, wrong: &mut Vec<String>) -> Result<(), String> {
    let mut at = |run: &mut Run, step: &str| {
        if let Err(e) = check(run, step) {
            wrong.push(e);
        }
    };
    for _ in 0..6 {
        press(run, "ctrl+t", 700)?;
    }
    at(run, "six opens");
    // Down to the last tab and past it: a fresh one takes its place each time.
    for _ in 0..10 {
        press(run, "ctrl+w", 0)?;
    }
    at(run, "close burst");
    for _ in 0..4 {
        press(run, "ctrl+t", 250)?;
    }
    at(run, "quick opens");
    // A tab closed while its view, load or effect is still on the way.
    for wait in [0, 20, 60, 100, 150, 200, 300, 0, 40, 120] {
        press(run, "ctrl+t", wait)?;
        press(run, "ctrl+w", wait / 2)?;
    }
    at(run, "open and close");
    for _ in 0..6 {
        press(run, "ctrl+w", 30)?;
        press(run, "ctrl+t", 30)?;
    }
    at(run, "close and open");
    for round in 0..4 {
        for _ in 0..3 {
            for _ in 0..5 {
                press(run, "ctrl+w", 0)?;
            }
            for _ in 0..5 {
                press(run, "ctrl+t", 90)?;
            }
        }
        at(run, &format!("bursts {round}"));
    }
    // Closed and opened while a bar lies over the page (a still under it) or a page of the app's own is in front.
    for over in ["ctrl+l", "ctrl+f", "ctrl+h", "ctrl+j", "ctrl+,"] {
        for wait in [0, 250] {
            press(run, over, wait)?;
            press(run, "ctrl+w", wait)?;
            press(run, "ctrl+t", 60)?;
            press(run, over, wait)?;
            press(run, "ctrl+t", 60)?;
        }
    }
    press(run, "esc", 100)?;
    press(run, "ctrl+t", 600)?;
    at(run, "overlays");
    for _ in 0..4 {
        press(run, "ctrl+w", 0)?;
        press(run, "ctrl+shift+t", 40)?;
    }
    press(run, "ctrl+t", 600)?;
    at(run, "reopened");
    // A tab of a split closed while the other stays, then down to no split.
    for _ in 0..2 {
        press(run, "ctrl+t", 600)?;
        run.cmd(json!({"do": "menu", "index": 0}))?;
        run.cmd(json!({"do": "menu-pick", "item": crate::split::SPLIT}))?;
        press(run, "ctrl+w", 20)?;
        press(run, "ctrl+t", 20)?;
        for _ in 0..12 {
            press(run, "ctrl+w", 0)?;
        }
        press(run, "ctrl+t", 90)?;
    }
    at(run, "split closed");
    for i in 0..3 {
        press(run, "ctrl+t", 1500)?;
        at(run, &format!("slow open {i}"));
    }
    Ok(())
}

pub fn spam(ctx: &Ctx) -> Result<(), String> {
    let mut flags = vec![
        OsString::from("--e2e-web-ntp"),
        OsString::from("--e2e-motion"),
    ];
    let more = std::env::var("FB_SPAM_FLAGS").unwrap_or_default();
    flags.extend(more.split_whitespace().map(OsString::from));
    let url = format!("{}/page-a", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags, crate::tab_perf::prepare)?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    std::thread::sleep(Duration::from_secs(4));
    // An extension's welcome page of a first install is not part of it.
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["tabs"].as_array().is_some_and(|t| t.len() > 1) {
        press(&mut run, "ctrl+w", 2000)?;
    }
    if std::env::var_os("FB_PERF_PROFILE").is_some() {
        let s = run.cmd(json!({"do": "noop"}))?;
        if s["term"]["open"] != true {
            press(&mut run, "ctrl+`", 3000)?;
        }
    }
    let mut wrong = Vec::new();
    let done = replay(&mut run, &mut wrong);
    let log = run.profile().join("logs").join("fb.log");
    let quit = run.quit();
    if let Some(out) = std::env::var_os("FB_PERF_OUT") {
        std::fs::copy(&log, out).map_err(|e| format!("the log's copy: {e}"))?;
    }
    done?;
    quit?;
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
