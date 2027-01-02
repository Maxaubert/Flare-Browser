//! What the setup program needs of the app, and the backups (docs/installer.md). Nothing is installed or registered here.
//!
//! - `default-browser-row`: Settings > Advanced says whether this is the default browser, and has the button to
//!   Windows' settings only when Windows knows the browser and another one is the default.
//! - `open-url-handoff`: a link as Windows hands it over (`--open-url`) opens in the running window, whole: what looks
//!   like flags in it is part of the address. One that is no web address opens nothing.
//! - `open-local-file`: a file of this PC given at the start, to the running window or in the address field opens, with
//!   reload, its links and Back; a website's link to one, and a file on a server, open nothing.
//! - `backup-daily`: the day's backup has the three files, and a second one the same day changes nothing.
//! - `backup-forget`: clearing the history takes the copies of the tabs with it, and leaves the settings.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::settings_cog::section;
use crate::tabs::{WAIT, check, front_title, start, tabs};
use crate::{Ctx, Run, check_park};

const ADVANCED: usize = 9;

/// `default-browser-row`.
pub fn default_row(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    run.key("ctrl+comma")?;
    run.wait_for("the settings page", WAIT, |s| {
        s["internal_page"] == "Settings"
    })?;
    section(&mut run, ADVANCED, "Settings")?;
    let row = |s: &Value| s["settings"]["default_browser"].clone();
    for (state, words, button) in [
        ("not-installed", "Install Flare Browser", false),
        ("registered", "Another browser is the default", true),
        ("default", "is your default browser", false),
    ] {
        run.cmd(json!({"do": "default-state", "state": state}))?;
        // One more state, after the row's layout.
        let s = run.cmd(json!({"do": "still-hold", "ms": 0}))?;
        let r = row(&s);
        check(
            r["state"] == state
                && r["line"].as_str().is_some_and(|l| l.contains(words))
                && r["can_open"] == button
                && (r["box"][2].as_f64() > Some(0.0)) == button,
            &format!("the row for {state}: {r}"),
            &s,
        )?;
        if button {
            let at = |i: usize| r["box"][i].as_f64().unwrap_or(0.0);
            let (x, y) = (at(0) + at(2) / 2.0, at(1) + at(3) / 2.0);
            run.cmd(json!({"do": "click-at", "x": x.round() as i64, "y": y.round() as i64}))?;
            run.wait_for("Windows' settings asked for", WAIT, |s| {
                s["launched"]
                    == json!(["settings ms-settings:defaultapps?registeredAppUser=Flare%20Browser"])
            })?;
        }
    }
    // Windows' settings did not open: the row says where to go, until the next press.
    run.cmd(json!({"do": "default-state", "state": "registered", "failed": true}))?;
    let s = run.cmd(json!({"do": "still-hold", "ms": 0}))?;
    let r = row(&s);
    check(
        r["failed"] == true
            && r["line"]
                .as_str()
                .is_some_and(|l| l.contains("Default apps")),
        &format!("the row after a failure: {r}"),
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// `open-url-handoff`.
pub fn open_url(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let link = format!("{}/page-b?q=1", ctx.base);
    // A link with a quote in it ends its own argument: the rest comes as more of them.
    let odd = "--import-file=x";
    for (args, code) in [
        (vec!["--open-url", &link, odd], Some(0)),
        (vec!["--open-url", "file:///C:/Windows/win.ini"], Some(0)),
        (vec!["--open-url", "two words"], Some(0)),
    ] {
        let got = run.second_launch_with(ctx, &args)?;
        if got != code {
            return Err(format!("{args:?} ended with {got:?}, not {code:?}"));
        }
    }
    let whole = format!("{link}%20{odd}");
    run.wait_for("the link in a new tab", WAIT, |s| {
        tabs(s).len() == 2 && s["url"] == whole.as_str()
    })?;
    // The other two were handed over before a third link is.
    let last = format!("{}/page-c", ctx.base);
    run.second_launch_with(ctx, &["--open-url", &last])?;
    let s = run.wait_for("the last link", WAIT, |s| s["url"] == last.as_str())?;
    check(tabs(&s).len() == 3, "only the web links opened", &s)?;
    check_park(&s)?;
    run.quit()
}

/// `open-local-file`.
pub fn local_file(ctx: &Ctx) -> Result<(), String> {
    let dir = tempfile::Builder::new()
        .prefix("fb e2e #")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let file = |name: &str, next: &str| {
        let path = dir.path().join(name);
        let html = format!("<title>file {name}</title><a id=a href='{next}'>next</a>");
        std::fs::write(&path, html).map_err(|e| e.to_string())?;
        let url = url::Url::from_file_path(&path).map_err(|()| "no address for the file")?;
        Ok::<_, String>((path.to_string_lossy().into_owned(), url.to_string()))
    };
    let (_, one) = file("one.html", "two.html")?;
    let (two_path, two) = file("two.html", "one.html")?;
    let at = |run: &mut Run, title: &str| {
        let s = run.wait_for(title, WAIT, |s| front_title(s, title))?;
        Ok::<_, String>(s)
    };
    // At the start, as an address.
    let mut run = Run::start(ctx, &one)?;
    let s = at(&mut run, "file one.html")?;
    check_park(&s)?;
    run.script(false, "document.title = 'old'; 1")?;
    run.key("ctrl+r")?;
    at(&mut run, "file one.html")?;
    // A file's link to a file, and the way back.
    run.script(false, "document.getElementById('a').click(); 1")?;
    at(&mut run, "file two.html")?;
    // To a website and back to the file.
    run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
    at(&mut run, "fb-e2e page a")?;
    run.key("alt+left")?;
    at(&mut run, "file two.html")?;
    // The website opens none itself.
    run.cmd(json!({"do": "address", "text": format!("{}/page-b", ctx.base)}))?;
    at(&mut run, "fb-e2e page b")?;
    run.script(false, &format!("location.href = {}; 1", json!(one)))?;
    // To the running window, as a path; a file on a server opens nothing.
    for given in ["file://127.0.0.1/c$/x.html", two_path.as_str()] {
        run.second_launch_with(ctx, &[given])?;
    }
    let s = run.wait_for("the file in a new tab", WAIT, |s| {
        s["url"] == two.as_str() && front_title(s, "file two.html")
    })?;
    let all = tabs(&s);
    check(
        all.len() == 2 && s.to_string().contains("/page-b"),
        "the website stayed where it was",
        &s,
    )?;
    run.quit()
}

fn root(run: &Run) -> PathBuf {
    run.profile().join(fb_win::names::BACKUPS_FOLDER)
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    all
}

/// The copies in the backups' folder; the steps to put one back must be beside them.
fn copies(run: &Run) -> Result<Vec<String>, String> {
    let mut all = names(&root(run));
    let help = (all.iter().position(|n| n == "How to restore.txt"))
        .ok_or_else(|| format!("no steps to put a copy back: {all:?}"))?;
    all.remove(help);
    Ok(all)
}

/// A run with its session and its settings on disk, and the day's backup made: its folder.
fn backed_up(ctx: &Ctx) -> Result<(Run, PathBuf), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let settings = run.profile().join("settings.json");
    if !settings.exists() {
        std::fs::write(&settings, "{}").map_err(|e| e.to_string())?;
    }
    let session = run.profile().join("session.json");
    run.wait_for("the session saved", WAIT, |_| {
        std::fs::read_to_string(&session).is_ok_and(|t| t.contains("/page-a"))
    })?;
    run.cmd(json!({"do": "backup-now"}))?;
    let days = copies(&run)?;
    let [day] = days.as_slice() else {
        return Err(format!("not one folder in the backups: {days:?}"));
    };
    let day = root(&run).join(day);
    let files = names(&day);
    if files != ["browser.db", "session.json", "settings.json"] {
        return Err(format!("the backup holds {files:?}"));
    }
    Ok((run, day))
}

/// `backup-daily`.
pub fn daily(ctx: &Ctx) -> Result<(), String> {
    let (mut run, day) = backed_up(ctx)?;
    let read = |name: &str| std::fs::read(day.join(name)).map_err(|e| format!("{name}: {e}"));
    if !read("browser.db")?.starts_with(b"SQLite format 3") {
        return Err("the copy is no database".into());
    }
    let before = (read("browser.db")?, read("session.json")?);
    run.cmd(json!({"do": "address", "text": format!("{}/page-b", ctx.base)}))?;
    let session = run.profile().join("session.json");
    run.wait_for("the session with page b", WAIT, |_| {
        std::fs::read_to_string(&session).is_ok_and(|t| t.contains("/page-b"))
    })?;
    run.cmd(json!({"do": "backup-now"}))?;
    if copies(&run)?.len() != 1 || before != (read("browser.db")?, read("session.json")?) {
        return Err("a second backup the same day changed something".into());
    }
    let file = run.profile().join("browser.db");
    run.cmd(json!({"do": "open-profile"}))?;
    run.wait_for("the profile folder asked for", WAIT, |s| {
        s["launched"] == json!([format!("show {}", file.to_string_lossy())])
    })?;
    run.quit()
}

/// `backup-forget`.
pub fn forget(ctx: &Ctx) -> Result<(), String> {
    let (mut run, day) = backed_up(ctx)?;
    let holds = |what: &str| {
        std::fs::read(day.join("browser.db"))
            .is_ok_and(|b| b.windows(what.len()).any(|w| w == what.as_bytes()))
    };
    if !holds("/page-a") {
        return Err("the visit is not in the copy: the scenario proves nothing".into());
    }
    run.key("ctrl+h")?;
    run.wait_for("the history page", WAIT, |s| {
        s["records"]["history"]["loaded"] == true
    })?;
    run.cmd(json!({"do": "history-clear"}))?;
    run.wait_for("the copy without the history", WAIT, |_| {
        names(&day) == ["browser.db", "settings.json"] && !holds("/page-a")
    })?;
    run.quit()
}
