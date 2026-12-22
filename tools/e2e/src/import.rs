//! The one-off import (PR 4 of docs/downloads-popup-and-import.md): `--import-file` puts cookies, history and
//! bookmarks from a JSON file in a profile, deletes the file, writes a counts-only report and ends. No window is made
//! by the import itself (it is not the app); the runner starts it in its job like any run.
//!
//! - `import-file`: a fixture file goes through the launch with no profile folder (refused, exit 2, file left), the dry
//!   run (counts only, file kept, nothing in the profile but the report), and the real import twice on one throwaway
//!   profile (exit 0, file gone, report with counts and site names only: none of the fixture's values, names,
//!   addresses or titles). Then the app starts on that profile: a page from the test server shows the imported
//!   cookies (the one a script can read in `document.cookie`, the HttpOnly one only in the request's header; the
//!   Secure one, the one of another path, the expired one and the one of another host not at all), the history has the
//!   two addresses with their counts and the bookmarks have the page and its folder, none of the rejected ones.

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fb_win::job::Job;
use serde_json::{Value, json};

use crate::server::COOKIE_ECHO;
use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run, check_park};

const START: Duration = Duration::from_secs(45);
/// Strings of the fixture that a report must never hold.
const SECRETS: &[&str] = &[
    "fbi_",
    "VALUE",
    "mark-a.example",
    "mark-b.example",
    "hist-b.example",
    "Secret Title",
    "News",
    "page-a",
];

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn cookie(host: &str, name: &str, value: &str, path: &str, expires: Value) -> Value {
    json!({"host": host, "name": name, "value": value, "path": path, "expires": expires,
           "secure": false, "http_only": false, "same_site": "lax"})
}

/// The fixture: 9 cookies (6 valid), 5 history rows (2 addresses) and 4 bookmarks (2 valid).
fn fixture(ctx: &Ctx) -> Value {
    let later = json!(now() + 86_400);
    let mut http = cookie("127.0.0.1", "fbi_http", "HTTPVALUE", "/", later.clone());
    http["http_only"] = json!(true);
    let mut secure = cookie("127.0.0.1", "fbi_secure", "SECUREVALUE", "/", later.clone());
    secure["secure"] = json!(true);
    let ms = now() * 1000;
    json!({
        "version": 1, "source": "zen",
        "cookies": [
            cookie("127.0.0.1", "fbi_plain", "OLDVALUE", "/", later.clone()),
            cookie("127.0.0.1", "fbi_plain", "PLAINVALUE", "/", later.clone()),
            http,
            secure,
            cookie("127.0.0.1", "fbi_path", "PATHVALUE", "/only-here", later.clone()),
            cookie("127.0.0.1", "fbi_expired", "EXPIREDVALUE", "/", json!(now() - 10)),
            cookie("127.0.0.1", "fbi_session", "SESSIONVALUE", "/", Value::Null),
            cookie("127.0.0.2", "fbi_other", "OTHERVALUE", "/", later),
            cookie("bad host", "fbi_bad", "BADVALUE", "/", json!(now() + 5000)),
        ],
        "history": [
            {"url": format!("{}/page-a", ctx.base), "title": "Secret Title", "visits": 3, "last_visit": ms - 7_200_000},
            {"url": format!("{}/page-a", ctx.base), "title": "Secret Title", "visits": 2, "last_visit": ms - 3_600_000},
            {"url": "https://hist-b.example/", "title": "", "visits": 1, "last_visit": ms - 1000},
            {"url": "javascript:alert(1)", "title": "x", "visits": 1, "last_visit": ms},
            {"url": "file:///C:/Users/x/secret.txt", "title": "x", "visits": 1, "last_visit": ms},
        ],
        "bookmarks": [
            {"url": "https://mark-a.example/", "title": "Secret Title", "folder": ""},
            {"url": "https://mark-b.example/", "title": "Secret Title", "folder": "News"},
            {"url": "https://mark-a.example/", "title": "again", "folder": "News"},
            {"url": "place:folder=5", "title": "x", "folder": ""},
        ],
    })
}

/// Runs the app with `args` in a job of the runner's (so by job, never by name); gives its exit code. One that does not
/// end in `limit` is killed by its own handle.
fn run_app(ctx: &Ctx, args: &[OsString], limit: Duration) -> Result<Option<i32>, String> {
    let job = Job::kill_on_close().map_err(|e| format!("the runner's job: {e}"))?;
    let mut command = Command::new(&ctx.exe);
    command.args(args);
    let mut child =
        crate::spawn_suspended(&mut command).map_err(|e| format!("the app did not start: {e}"))?;
    if let Err(e) = crate::join_and_resume(&job, &child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("the app could not join the runner's job: {e}"));
    }
    let t0 = Instant::now();
    while t0.elapsed() < limit {
        if let Ok(Some(status)) = child.try_wait() {
            return Ok(status.code());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(format!("the import did not end within {limit:?}"))
}

fn import_args(file: &Path, profile: &Path, extra: &[&str]) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["--import-file".into(), file.into()];
    a.push("--user-data-dir".into());
    a.push(profile.into());
    a.extend(extra.iter().map(OsString::from));
    a
}

fn report(profile: &Path) -> Result<(String, Value), String> {
    let path = profile.join("import-report.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("no report: {e}"))?;
    let v = serde_json::from_str(&text).map_err(|e| format!("the report is not JSON: {e}"))?;
    Ok((text, v))
}

fn expect(ok: bool, what: &str, report: &Value) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("{what}; report {report}"))
    }
}

/// The report holds none of the fixture's values, names, addresses or titles.
fn holds_nothing_secret(text: &str) -> Result<(), String> {
    for s in SECRETS {
        if text.contains(s) {
            return Err(format!("the report holds {s:?}: {text}"));
        }
    }
    Ok(())
}

fn records(s: &Value) -> &Value {
    &s["records"]
}

/// `import-file`.
pub fn file(ctx: &Ctx) -> Result<(), String> {
    let scratch = tempfile::Builder::new()
        .prefix("fb-e2e-import-")
        .tempdir()
        .map_err(|e| format!("a scratch folder: {e}"))?;
    let profile = tempfile::Builder::new()
        .prefix("fb-e2e-")
        .tempdir()
        .map_err(|e| format!("a profile folder: {e}"))?;
    let file = scratch.path().join("import.json");
    let write =
        || std::fs::write(&file, fixture(ctx).to_string()).map_err(|e| format!("the fixture: {e}"));
    write()?;

    // No profile folder: refused with 2, the file left alone, nothing started.
    let code = run_app(
        ctx,
        &["--import-file".into(), (&file).into()],
        Duration::from_secs(30),
    )?;
    if code != Some(2) || !file.exists() {
        return Err(format!(
            "no --user-data-dir: exit {code:?}, file there: {}",
            file.exists()
        ));
    }

    // The dry run: counts, the file kept, nothing in the profile but the report (and the log).
    let code = run_app(
        ctx,
        &import_args(&file, profile.path(), &["--import-dry-run"]),
        Duration::from_secs(60),
    )?;
    if code != Some(0) {
        return Err(format!("the dry run ended with {code:?}"));
    }
    if !file.exists() {
        return Err("the dry run deleted the file".into());
    }
    let (text, r) = report(profile.path())?;
    holds_nothing_secret(&text)?;
    expect(r["mode"] == "dry-run" && r["ok"] == true, "a dry run", &r)?;
    expect(
        r["source"] == "zen" && r["file_deleted"] == false,
        "the source",
        &r,
    )?;
    expect(
        r["cookies"]["in_file"] == 9 && r["cookies"]["valid"] == 6 && r["cookies"]["session"] == 1,
        "the cookie counts",
        &r,
    )?;
    expect(
        r["cookies"]["sites"]["127.0.0.1"] == 5 && r["cookies"]["sites"]["127.0.0.2"] == 1,
        "the cookies per site",
        &r,
    )?;
    expect(
        r["skipped"]["cookies"] == json!({"expired": 1, "bad-host": 1, "duplicate": 1}),
        "the skipped cookies",
        &r,
    )?;
    expect(
        r["history"]["in_file"] == 5
            && r["history"]["addresses"] == 2
            && r["skipped"]["history"] == json!({"not-web": 2, "duplicate": 1}),
        "the history counts",
        &r,
    )?;
    expect(
        r["bookmarks"]["in_file"] == 4
            && r["bookmarks"]["valid"] == 2
            && r["skipped"]["bookmarks"] == json!({"not-web": 1, "duplicate": 1}),
        "the bookmark counts",
        &r,
    )?;
    expect(
        r["cookies"]["applied"].is_null() && r["bookmarks"]["added"].is_null(),
        "a dry run applies nothing",
        &r,
    )?;
    for name in ["browser.db", "WebView2"] {
        if profile.path().join(name).exists() {
            return Err(format!("the dry run made {name} in the profile"));
        }
    }

    // The real import, twice: the file goes each time, and the second finds everything there.
    for pass in 1..=2 {
        if pass == 2 {
            write()?;
        }
        let code = run_app(
            ctx,
            &import_args(&file, profile.path(), &[]),
            Duration::from_secs(120),
        )?;
        let (text, r) = report(profile.path())?;
        if code != Some(0) {
            return Err(format!("import {pass} ended with {code:?}; report {r}"));
        }
        if file.exists() {
            return Err(format!("import {pass} left the file"));
        }
        holds_nothing_secret(&text)?;
        expect(
            r["mode"] == "import" && r["ok"] == true && r["file_deleted"] == true,
            "an import",
            &r,
        )?;
        expect(
            r["cookies"]["applied"] == 6 && r["cookies"]["refused"] == 0,
            "the cookies went in",
            &r,
        )?;
        expect(
            r["cookies"]["engine_ended"] == true,
            "the engine ended on its own",
            &r,
        )?;
        expect(r["history"]["written"] == 2, "the history went in", &r)?;
        let (added, there, folders) = if pass == 1 { (2, 0, 1) } else { (0, 2, 0) };
        expect(
            r["bookmarks"]["added"] == added
                && r["bookmarks"]["already_there"] == there
                && r["bookmarks"]["folders_made"] == folders,
            "the bookmarks went in once",
            &r,
        )?;
    }

    // The app on that profile: the page, the history and the bookmarks.
    let profile = profile;
    let mut run = Run::start_on(ctx, &format!("{}/cookie-echo", ctx.base), &[], profile)?;
    let s = run.wait_for("the cookie page", START, |s| front_title(s, COOKIE_ECHO))?;
    let seen = run.script(
        false,
        "({dc: document.cookie, hdr: document.getElementById('hdr').textContent})",
    )?;
    let (dc, hdr) = (
        seen["dc"].as_str().unwrap_or("").to_string(),
        seen["hdr"].as_str().unwrap_or("").to_string(),
    );
    println!("  cookie names in document.cookie: {}", names_of(&dc));
    println!("  cookie names in the request header: {}", names_of(&hdr));
    check(
        has(&hdr, "fbi_plain", "PLAINVALUE"),
        &format!(
            "the later of two cookies of one key wins: {}",
            names_of(&hdr)
        ),
        &s,
    )?;
    check(
        has(&dc, "fbi_plain", "PLAINVALUE"),
        "the plain cookie is readable by a script",
        &s,
    )?;
    check(
        has(&hdr, "fbi_http", "HTTPVALUE") && !dc.contains("fbi_http"),
        "the HttpOnly cookie is in the header only",
        &s,
    )?;
    // (A Secure cookie is sent to a loopback address over HTTP too: the engine counts it as a secure context.)
    for gone in ["fbi_path", "fbi_expired", "fbi_other", "fbi_bad"] {
        check(
            !hdr.contains(gone) && !dc.contains(gone),
            &format!("{gone} is not sent to this page"),
            &s,
        )?;
    }
    // The jar as the engine holds it: the flags, the place and the end of each cookie came through as given.
    let all = run.cdp("Network.getAllCookies", &json!({}))?;
    let jar = all["cookies"].as_array().cloned().unwrap_or_default();
    let get = |name: &str| jar.iter().find(|c| c["name"] == name);
    let soon = (now() + 86_400) as f64;
    let plain = get("fbi_plain");
    check(
        plain.is_some_and(|c| {
            c["domain"] == "127.0.0.1"
                && c["path"] == "/"
                && c["session"] == false
                && c["httpOnly"] == false
                && c["secure"] == false
                && c["sameSite"] == "Lax"
                && c["expires"]
                    .as_f64()
                    .is_some_and(|e| (e - soon).abs() < 300.0)
        }),
        &format!("the plain cookie's flags and expiry: {plain:?}").replace("PLAINVALUE", "..."),
        &s,
    )?;
    check(
        get("fbi_http").is_some_and(|c| c["httpOnly"] == true && c["secure"] == false)
            && get("fbi_secure").is_some_and(|c| c["secure"] == true && c["httpOnly"] == false),
        "the HttpOnly and Secure flags",
        &s,
    )?;
    check(
        get("fbi_path").is_some_and(|c| c["path"] == "/only-here")
            && get("fbi_other").is_some_and(|c| c["domain"] == "127.0.0.2"),
        "the path and the host of a cookie",
        &s,
    )?;
    check(
        get("fbi_expired").is_none() && get("fbi_bad").is_none(),
        "the expired cookie and the one of a bad host did not come in",
        &s,
    )?;
    // A session cookie lives while the engine runs: whether it outlived the import's engine is the engine's answer.
    println!(
        "  the session cookie after the import's engine ended: {}",
        if hdr.contains("fbi_session") {
            "kept"
        } else {
            "not kept"
        }
    );

    run.key("ctrl+h")?;
    let page_a = format!("{}/page-a", ctx.base);
    let urls = [("https://hist-b.example/", 1), (page_a.as_str(), 5)];
    let s = run.wait_for("the history with the imported addresses", WAIT, |s| {
        let h = &records(s)["history"];
        h["loaded"] == true
            && urls.iter().all(|(u, _)| {
                h["entries"]
                    .as_array()
                    .is_some_and(|e| e.iter().any(|x| x["url"] == *u))
            })
    })?;
    let entries = records(&s)["history"]["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for (u, n) in urls {
        let e = entries.iter().find(|x| x["url"] == u);
        check(
            e.is_some_and(|e| e["visits"] == n),
            &format!("{u} has {n} visits: {:?}", e.map(|e| e["visits"].clone())),
            &s,
        )?;
    }
    let order: Vec<&str> = entries
        .iter()
        .filter_map(|x| x["url"].as_str())
        .filter(|u| urls.iter().any(|(w, _)| w == u))
        .collect();
    check(
        order == ["https://hist-b.example/", page_a.as_str()],
        &format!("newest first: {order:?}"),
        &s,
    )?;
    check(
        !entries
            .iter()
            .any(|x| x["url"].as_str().is_some_and(|u| !u.starts_with("http"))),
        "no address that is not a web page",
        &s,
    )?;
    check(
        entries
            .iter()
            .find(|x| x["url"] == page_a.as_str())
            .is_some_and(|x| x["title"] == "Secret Title"),
        "a title is kept",
        &s,
    )?;

    let rows = records(&s)["bookmarks"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    check(
        rows.iter().any(|b| {
            b["url"] == "https://mark-a.example/" && b["folder"] == false && b["inner"] == false
        }),
        &format!("the page at the top is in the sidebar: {} rows", rows.len()),
        &s,
    )?;
    check(
        rows.iter()
            .any(|b| b["folder"] == true && b["title"] == "News"),
        "the folder is in the sidebar",
        &s,
    )?;
    check(
        rows.iter().filter(|b| b["folder"] == false).all(|b| {
            b["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://mark-"))
        }),
        "no bookmark that is not a web page",
        &s,
    )?;
    check_park(&s)?;
    run.quit()
}

/// A cookie of this name and value is in a `name=value; name=value` text.
fn has(text: &str, name: &str, value: &str) -> bool {
    text.split(';')
        .any(|c| c.trim() == format!("{name}={value}"))
}

/// The cookie names of a `name=value; ...` text (never the values), for the log.
fn names_of(text: &str) -> String {
    text.split(';')
        .filter_map(|c| c.trim().split('=').next())
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}
