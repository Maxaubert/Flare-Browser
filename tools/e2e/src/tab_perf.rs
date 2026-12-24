//! `tab-perf` (by name only, never in the default run): many tabs opened and closed on the real engine, then the
//! app's own action lines (`diag`, docs/logging.md) summed up: median, 90th centile and most of each part.
//!
//! Environment: `FB_PERF_CYCLES` (8, about a minute; 40 for steadier numbers, about three), `FB_PERF_PROFILE` (a
//! profile folder whose look, new tab settings and extensions are copied, read only), `FB_PERF_OUT` (the log is copied
//! there). Start the runner with `FB_LOG=info,diag=debug` so every action is logged, not only the slow ones.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use crate::tabs::typed;
use crate::{Ctx, Run};

/// A window as large as a maximised one on a 4K screen at 225 percent (logical pixels).
const WINDOW: &str = r#"{"width":1700,"height":930,"x":0,"y":0,"maximised":false,"scale":2.25}"#;

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

pub(crate) fn prepare(profile: &Path) -> std::io::Result<()> {
    std::fs::write(profile.join("window.json"), WINDOW)?;
    let Some(from) = std::env::var_os("FB_PERF_PROFILE") else {
        return Ok(());
    };
    let from = Path::new(&from);
    for name in ["new_tab.json", "newtab-page.json"] {
        if from.join(name).is_file() {
            std::fs::copy(from.join(name), profile.join(name))?;
        }
    }
    if let Ok(text) = std::fs::read_to_string(from.join("settings.json")) {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        // The panel starts with its shell only: no AI tool is run by a test.
        v["terminal_options"]["start_with"] = json!("shell");
        std::fs::write(profile.join("settings.json"), v.to_string())?;
    }
    if from.join("extensions").is_dir() {
        copy_tree(&from.join("extensions"), &profile.join("extensions"))?;
    }
    Ok(())
}

/// Sets the person's own new tab address in the profile; the rest of a copied `settings.json` stays.
pub(crate) fn own_address(profile: &Path, address: &str) -> std::io::Result<()> {
    let file = profile.join("settings.json");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    v["new_tab_address"] = json!({"custom": true, "address": address});
    std::fs::write(file, v.to_string())
}

pub fn perf(ctx: &Ctx) -> Result<(), String> {
    let cycles: usize = std::env::var("FB_PERF_CYCLES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8);
    let flags = [OsString::from("--e2e-web-ntp")];
    let url = format!("{}/page-a", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags, prepare)?;
    run.wait_for("the first page", Duration::from_secs(60), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    std::thread::sleep(Duration::from_secs(4));
    // An extension's welcome page of a first install is not part of the measurement.
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["tabs"].as_array().is_some_and(|t| t.len() > 1) {
        run.key("ctrl+w")?;
        std::thread::sleep(Duration::from_secs(2));
    }
    // The terminal panel runs, as on the person's screen.
    let s = run.cmd(json!({"do": "noop"}))?;
    if s["term"]["open"] != true {
        run.key("ctrl+`")?;
        std::thread::sleep(Duration::from_secs(3));
    }
    let s = run.cmd(json!({"do": "noop"}))?;
    println!(
        "page view: {}, terminal open: {}",
        s["tabs"][0]["probe"]["bounds"], s["term"]["open"]
    );
    // As a person does: open, look, close. Every fourth tab goes on to a web page first.
    for i in 0..cycles {
        run.key("ctrl+t")?;
        std::thread::sleep(Duration::from_millis(2500));
        if i % 4 == 3 {
            run.cmd(json!({"do": "address", "text": typed(ctx, "/page-b")}))?;
            std::thread::sleep(Duration::from_millis(1200));
        }
        run.key("ctrl+w")?;
        std::thread::sleep(Duration::from_millis(500));
    }
    // Fast after each other.
    for _ in 0..cycles / 4 {
        for _ in 0..4 {
            run.key("ctrl+t")?;
        }
        for _ in 0..4 {
            run.key("ctrl+w")?;
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    std::thread::sleep(Duration::from_secs(5));
    // A cold engine: only the history page (no view) is left, then a new tab.
    for _ in 0..3 {
        run.key("ctrl+h")?;
        loop {
            let s = run.cmd(json!({"do": "noop"}))?;
            let other = s["tabs"].as_array().and_then(|t| {
                (t.len() > 1).then(|| t.iter().position(|t| t["id"] != s["active"]))?
            });
            let Some(i) = other else { break };
            run.cmd(json!({"do": "close", "index": i}))?;
        }
        std::thread::sleep(Duration::from_secs(3));
        run.key("ctrl+t")?;
        std::thread::sleep(Duration::from_secs(4));
    }
    let s = run.cmd(json!({"do": "noop"}))?;
    println!("tabs left {}", s["tabs"].as_array().map_or(0, Vec::len));
    std::thread::sleep(Duration::from_secs(2));
    let log = run.profile().join("logs").join("fb.log");
    run.quit()?;
    let mut text = std::fs::read_to_string(log.with_extension("log.1")).unwrap_or_default();
    text.push_str(&std::fs::read_to_string(&log).map_err(|e| format!("the log: {e}"))?);
    if let Some(out) = std::env::var_os("FB_PERF_OUT") {
        std::fs::write(out, &text).map_err(|e| format!("the log's copy: {e}"))?;
    }
    report(&text);
    Ok(())
}

/// The `key=number` parts of every action line, summed up by the action's kind.
pub(crate) fn report(log: &str) {
    let mut parts: BTreeMap<(String, String), Vec<u64>> = BTreeMap::new();
    let (mut other, mut stills) = (Vec::new(), Vec::new());
    for line in log.lines() {
        if let Some(at) = line.find("action=") {
            let mut kind = "";
            for word in line[at..].split_whitespace() {
                let Some((k, v)) = word.split_once('=') else {
                    continue;
                };
                if k == "action" {
                    kind = v;
                } else if k != "tab" {
                    if let Ok(n) = v.parse() {
                        parts.entry((kind.into(), k.into())).or_default().push(n);
                    } else if k == "done" {
                        parts
                            .entry((kind.into(), format!("done:{v}")))
                            .or_default()
                            .push(1);
                    }
                }
            }
        } else if let Some(at) = line.find("engine=still ms=") {
            let ms = line[at + 16..].split_whitespace().next();
            stills.extend(ms.and_then(|v| v.parse::<u64>().ok()));
        } else if line.contains(" WARN ") || line.contains("slow ") || line.contains("stall") {
            other.push(line);
        }
    }
    if !stills.is_empty() {
        parts.insert(("engine".into(), "still_ms".into()), stills);
    }
    println!(
        "{:<11} {:<14} {:>5} {:>7} {:>7} {:>7}",
        "action", "part", "n", "median", "p90", "max"
    );
    for ((kind, part), mut v) in parts {
        v.sort_unstable();
        let at = |q: usize| v[(v.len() - 1) * q / 100];
        println!(
            "{kind:<11} {part:<14} {:>5} {:>7} {:>7} {:>7}",
            v.len(),
            at(50),
            at(90),
            at(100)
        );
    }
    println!(
        "{} other warning, slow and stall lines; the first 40:",
        other.len()
    );
    for line in other.iter().take(40) {
        println!("  {line}");
    }
}
