//! The downloads and find scenarios (PR 6). Under `--e2e` the app saves downloads to `<profile>\downloads` only,
//! so a test never writes to the person's own Downloads folder, and Open and Show in folder launch nothing (the app
//! only notes them in its state).
//!
//! - `downloads-save`: a file from the test server is saved under the profile's downloads folder with its bytes
//!   whole, its row says done, Ctrl+J opens the list over the page with the keys in it and Escape closes it, Open
//!   and Show in folder launch nothing; after a restart the row is still there.
//! - `downloads-cancel`: a slow download runs, its partial file in the profile's downloads folder, pauses, resumes
//!   and is cancelled: its row says cancelled and the folder holds no file (the engine's partial file is gone).
//! - `downloads-new-tab`: a link to a file that opens a new tab, in front (`target=_blank`) and behind (Ctrl): the
//!   empty tab goes while the file still comes, the page of the link is in front, and the file arrives whole. Nothing
//!   of it is left to open again, and a restart downloads nothing.
//! - `find-count`: Ctrl+F puts the keys in the bar's field, a word typed there with three matches is found three
//!   times in a page, F3 and Shift+F3 move the active match, Escape closes the bar, and the page stays live
//!   (visible, scripts run) in a page area the bar's row made shorter.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::glance::press;
use crate::server::{FILE_LEN, FILE_NAME, SLOW_NAME, STEADY_LEN, STEADY_NAME, file_bytes};
use crate::tabs::{WAIT, active, check, front_title, start, tabs, typed, views_follow_front};
use crate::{Ctx, Run, check_park};

/// The downloads part of the state.
fn downloads(s: &Value) -> &Value {
    &s["downloads"]
}

/// The list's row at `i`.
fn item(s: &Value, i: usize) -> &Value {
    &downloads(s)["items"][i]
}

/// The folder the run's downloads go to.
fn folder(run: &Run) -> PathBuf {
    run.profile().join(fb_win::names::E2E_DOWNLOADS_FOLDER)
}

/// The names in a folder (none when it is missing).
fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The saved file's bytes, read only once its size is known to be the expected one (never a huge read).
fn saved_bytes(path: &Path, want: usize) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("the saved file {}: {e}", path.display()))?
        .len();
    if len != want as u64 {
        return Err(format!("the saved file has {len} bytes, not {want}"));
    }
    std::fs::read(path).map_err(|e| format!("the saved file: {e}"))
}

/// The front tab goes to `path` through the address field.
fn go(run: &mut Run, ctx: &Ctx, path: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "address", "text": typed(ctx, path)}))
}

/// `downloads-save`.
pub fn save(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    let dir = folder(&run);
    let s = run.wait_for("the downloads list read", WAIT, |s| {
        downloads(s)["loaded"] == true
    })?;
    check(
        downloads(&s)["folder"].as_str().map(PathBuf::from) == Some(dir.clone()),
        &format!(
            "the downloads go to {} and not the profile's folder",
            downloads(&s)["folder"]
        ),
        &s,
    )?;
    go(&mut run, ctx, "/file.bin")?;
    let s = run.wait_for("the download done", WAIT, |s| item(s, 0)["state"] == "done")?;
    let path = PathBuf::from(item(&s, 0)["path"].as_str().unwrap_or(""));
    check(
        path == dir.join(FILE_NAME),
        &format!(
            "the file is saved at {} not in {}",
            path.display(),
            dir.display()
        ),
        &s,
    )?;
    check(
        item(&s, 0)["received"] == FILE_LEN && item(&s, 0)["total"] == FILE_LEN,
        &format!("the row's bytes: {}", item(&s, 0)),
        &s,
    )?;
    check(
        item(&s, 0)["url"]
            .as_str()
            .is_some_and(|u| u.ends_with("/file.bin")),
        "the row names where the file came from",
        &s,
    )?;
    if saved_bytes(&path, FILE_LEN)? != file_bytes() {
        return Err("the saved bytes differ from the server's".into());
    }
    // The engine's own (empty) downloads window never opened: the app logs it if it does (Max, 2026-12-30).
    let log = std::fs::read_to_string(run.profile().join("logs").join("fb.log"))
        .map_err(|e| format!("the app's log: {e}"))?;
    if log.contains("own downloads window opened") {
        return Err("the engine opened its own downloads window".into());
    }
    // The engine's partial file is gone: only the file is in the folder.
    let names = names_in(&dir);
    if names != [FILE_NAME] {
        return Err(format!("the downloads folder holds {names:?}"));
    }
    // The page stays where it was (a download is no navigation).
    check(
        front_title(&s, "fb-e2e boot"),
        "the page is still the boot page",
        &s,
    )?;
    // Ctrl+J: the list in a tab of its own (2026-12-12), holding the keys (so Escape closes it); Open and Show in
    // folder launch nothing under the e2e.
    run.key("ctrl+j")?;
    let s = run.wait_for("the list in its tab with the keys", WAIT, |s| {
        downloads(s)["shown"] == true
            && downloads(s)["focused"] == true
            && s["overlay"]["phase"] == "live"
            && s["active_index"] == 1
    })?;
    check_park(&s)?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("Escape closed the list and the page is back", WAIT, |s| {
        downloads(s)["open"] == false
            && downloads(s)["shown"] == false
            && s["overlay"]["phase"] == "live"
    })?;
    // The button opens it again.
    run.cmd(json!({"do": "downloads"}))?;
    run.wait_for("the list open again with the keys", WAIT, |s| {
        downloads(s)["shown"] == true && downloads(s)["focused"] == true
    })?;
    run.cmd(json!({"do": "download-open", "index": 0}))?;
    run.cmd(json!({"do": "download-show", "index": 0}))?;
    // The launch worker looks for the file first (review of PR 31, 6), so the two notes come back in either order.
    let mut want = [
        format!("open {}", path.display()),
        format!("show {}", path.display()),
    ];
    want.sort();
    let noted = |s: &Value| {
        let mut l: Vec<String> = s["launched"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        l.sort();
        l
    };
    let s = run
        .wait_for("open and show noted", WAIT, |s| noted(s).len() >= 2)
        .map_err(|e| format!("{e}: open and show were not both noted"))?;
    check(
        noted(&s) == want,
        &format!("open and show were noted, not launched: {}", s["launched"]),
        &s,
    )?;
    run.key("ctrl+w")?;
    run.wait_for("the list closed and the page back", WAIT, |s| {
        downloads(s)["open"] == false && s["overlay"]["phase"] == "live"
    })?;
    // A second download of the same name gets a name of its own.
    go(&mut run, ctx, "/file.bin")?;
    let s = run.wait_for("the second download done", WAIT, |s| {
        item(s, 0)["state"] == "done" && item(s, 1)["state"] == "done"
    })?;
    let second = dir.join("fb-e2e file (1).bin");
    check(
        item(&s, 0)["path"].as_str().map(PathBuf::from) == Some(second.clone()),
        &format!("the second file is {}", item(&s, 0)["path"]),
        &s,
    )?;
    saved_bytes(&second, FILE_LEN)?;
    run.quit()?;
    crate::check_profile(run.profile())?;
    // After a restart the rows are still in the list.
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the list after the restart", Duration::from_secs(45), |s| {
        downloads(s)["loaded"] == true
            && downloads(s)["items"]
                .as_array()
                .is_some_and(|a| a.len() == 2)
    })?;
    check(
        item(&s, 0)["state"] == "done" && item(&s, 1)["file"] == FILE_NAME,
        &format!("the rows after the restart: {}", downloads(&s)["items"]),
        &s,
    )?;
    // Audit 2026-12-07, finding 19: Open on a file deleted since launches nothing and the row says so.
    std::fs::remove_file(&second).map_err(|e| format!("deleting {}: {e}", second.display()))?;
    run.cmd(json!({"do": "downloads"}))?;
    run.cmd(json!({"do": "download-open", "index": 0}))?;
    let s = run.wait_for("the row says its file is gone", WAIT, |s| {
        item(s, 0)["gone"] == true
    })?;
    check(
        item(&s, 0)["text"] == "Moved or deleted"
            && s["launched"].as_array().is_none_or(Vec::is_empty),
        &format!("the gone row: {}, launched {}", item(&s, 0), s["launched"]),
        &s,
    )?;
    // A removal leaves the file on the disk.
    run.cmd(json!({"do": "download-remove", "index": 1}))?;
    run.wait_for("the row removed", WAIT, |s| {
        downloads(s)["items"]
            .as_array()
            .is_some_and(|a| a.len() == 1)
    })?;
    if !dir.join(FILE_NAME).is_file() {
        return Err("the removal took the file with it".into());
    }
    run.quit()
}

/// The popup's part of the state.
fn popup_of(s: &Value) -> &Value {
    &s["dl_popup"]
}

/// The card's picture into the folder named by `FB_E2E_SHOT_DIR`, when it is set (to look at by hand).
fn shot(run: &mut Run, name: &str) -> Result<(), String> {
    if let Ok(dir) = std::env::var("FB_E2E_SHOT_DIR") {
        let path = Path::new(&dir).join(format!("downloads-popup-{name}.png"));
        run.cmd(json!({"do": "downloads-popup-shot", "path": path.to_string_lossy()}))?;
    }
    Ok(())
}

/// `downloads-popup`: a download starts and a card shows by itself with its bar and speed over the live page, goes
/// by itself, the button opens the list (a foot row, no check mark), a finished download leaves a check mark on the
/// button until the list is looked at, and the foot row opens the full list as a tab.
pub fn popup(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    run.wait_for("the downloads list read", WAIT, |s| {
        downloads(s)["loaded"] == true
    })?;
    // A slow download starts: the toast shows by itself, over the live page (no still, no hidden view).
    go(&mut run, ctx, "/slow.bin")?;
    let s = run.wait_for("the toast with the running download", WAIT, |s| {
        popup_of(s)["mode"] == "toast"
            && popup_of(s)["shown"] == true
            && popup_of(s)["rows"][0]["state"] == "running"
            && popup_of(s)["t"].as_f64().unwrap_or(0.0) >= 0.999
    })?;
    check(
        s["overlay"]["phase"] == "live" && popup_of(&s)["foot"] == false,
        "the page stays live under the toast and the toast has no foot row",
        &s,
    )?;
    check(
        popup_of(&s)["steps"].as_u64().unwrap_or(0) >= 3,
        &format!("the entrance was stepped ({})", popup_of(&s)["steps"]),
        &s,
    )?;
    shot(&mut run, "toast")?;
    let s = run.wait_for("a speed in its line", WAIT, |s| {
        popup_of(s)["rows"][0]["status"]
            .as_str()
            .is_some_and(|t| t.contains(" of ") && t.contains("/s"))
    })?;
    println!("  toast line: {}", popup_of(&s)["rows"][0]["status"]);
    // It goes by itself (the download goes on).
    let s = run.wait_for("the toast gone by itself", Duration::from_secs(30), |s| {
        popup_of(s)["mode"] == "closed" && popup_of(s)["shown"] == false
    })?;
    check(
        downloads(&s)["active"] == 1,
        "the download still runs after its toast",
        &s,
    )?;
    // The button opens the list: this download, a foot row.
    run.cmd(json!({"do": "downloads-button"}))?;
    let s = run.wait_for("the list open", WAIT, |s| {
        popup_of(s)["mode"] == "open" && popup_of(s)["shown"] == true
    })?;
    check(
        popup_of(&s)["foot"] == true
            && popup_of(&s)["rows"][0]["file"] == SLOW_NAME
            && s["overlay"]["phase"] == "live",
        "the list has the running download and the foot row, over the live page",
        &s,
    )?;
    shot(&mut run, "list")?;
    // The button again closes it.
    run.cmd(json!({"do": "downloads-button"}))?;
    run.wait_for("the list closed", WAIT, |s| popup_of(s)["shown"] == false)?;
    // Cancel it, then a whole file: it ends well, the toast shows it, the button carries a check mark.
    run.cmd(json!({"do": "download-cancel", "index": 0}))?;
    run.wait_for("the download cancelled", WAIT, |s| {
        item(s, 0)["state"] == "cancelled"
    })?;
    run.wait_for("no toast left", Duration::from_secs(30), |s| {
        popup_of(s)["shown"] == false
    })?;
    go(&mut run, ctx, "/file.bin")?;
    let s = run.wait_for("the file done, a check mark on the button", WAIT, |s| {
        item(s, 0)["state"] == "done" && downloads(s)["done_mark"] == true
    })?;
    check(downloads(&s)["active"] == 0, "no download runs", &s)?;
    // Looking (the button) clears the mark.
    run.wait_for("the toast gone", Duration::from_secs(30), |s| {
        popup_of(s)["shown"] == false
    })?;
    run.cmd(json!({"do": "downloads-button"}))?;
    let s = run.wait_for("the list open and the mark gone", WAIT, |s| {
        popup_of(s)["mode"] == "open" && downloads(s)["done_mark"] == false
    })?;
    check(
        popup_of(&s)["rows"][0]["state"] == "done",
        "the finished file is the list's first row",
        &s,
    )?;
    // The foot row: the full list opens as a tab, the card goes.
    run.cmd(json!({"do": "downloads-popup-all"}))?;
    let s = run.wait_for("the full list open, the card gone", WAIT, |s| {
        downloads(s)["open"] == true && popup_of(s)["shown"] == false
    })?;
    check_park(&s)?;
    run.quit()
}

/// `downloads-cancel`.
pub fn cancel(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    let dir = folder(&run);
    go(&mut run, ctx, "/slow.bin")?;
    let s = run.wait_for("the slow download running", WAIT, |s| {
        item(s, 0)["state"] == "running" && item(s, 0)["received"].as_u64().unwrap_or(0) > 0
    })?;
    check(
        item(&s, 0)["path"].as_str().map(PathBuf::from) == Some(dir.join(SLOW_NAME)),
        &format!("the slow file goes to {}", item(&s, 0)["path"]),
        &s,
    )?;
    check(
        downloads(&s)["active"] == 1,
        "the button's mark counts the download",
        &s,
    )?;
    // The engine's partial file is in the profile's downloads folder (never anywhere else), so its going below
    // is a real check.
    let t0 = std::time::Instant::now();
    loop {
        let partial = names_in(&dir);
        if !partial.is_empty() {
            println!("  partial file while it runs: {partial:?}");
            break;
        }
        if t0.elapsed() > Duration::from_secs(15) {
            return Err(format!(
                "no partial file in {} while the download runs",
                dir.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run.cmd(json!({"do": "download-pause", "index": 0}))?;
    run.wait_for("the download paused", WAIT, |s| {
        item(s, 0)["state"] == "paused"
    })?;
    run.cmd(json!({"do": "download-resume", "index": 0}))?;
    run.wait_for("the download running again", WAIT, |s| {
        item(s, 0)["state"] == "running"
    })?;
    run.cmd(json!({"do": "download-cancel", "index": 0}))?;
    let s = run.wait_for("the download cancelled", WAIT, |s| {
        item(s, 0)["state"] == "cancelled"
    })?;
    check(downloads(&s)["active"] == 0, "no mark after the cancel", &s)?;
    // The engine removes its partial file; it may take a moment.
    let t0 = std::time::Instant::now();
    loop {
        let left = names_in(&dir);
        if left.is_empty() {
            break;
        }
        if t0.elapsed() > Duration::from_secs(15) {
            return Err(format!("the partial file is still there: {left:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run.quit()
}

/// `downloads-keys` (hidden desktop): after a link that opens a new tab for its file, the page of the link has the keys
/// again. The engine's own downloads window takes them there (Max, 2026-12-31).
pub fn keys(ctx: &Ctx) -> Result<(), String> {
    const FROM: &str = "fb-e2e files";
    let url = format!("{}/files", ctx.base);
    let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |_| Ok(()))?;
    let page = |s: &Value| {
        front_title(s, FROM)
            && s["loading"] != true
            && s["keys_class"]
                .as_str()
                .is_some_and(|c| c.starts_with("Chrome_"))
    };
    run.wait_for("the page with the keys", WAIT, page)?;
    let listen = "(() => { window.fbSaw = ''; addEventListener('keydown', e => { window.fbSaw += e.key; }); return 1; })()";
    run.script_until(false, "listening", listen, WAIT, |v| *v == 1)?;
    press(&mut run, "blank", "left", 0)?;
    run.wait_for("the empty tab gone while its file comes", WAIT, |s| {
        item(s, 0)["state"] == "running" && tabs(s).len() == 1 && active(s) == "t1"
    })?;
    // The engine's window comes and goes in this time.
    std::thread::sleep(Duration::from_millis(1500));
    run.cmd(json!({"do": "os-key", "key": "x"}))?;
    run.script_until(false, "the key in the page", "window.fbSaw", WAIT, |v| {
        *v == "x"
    })?;
    run.quit()
}

/// `downloads-new-tab`.
pub fn new_tab(ctx: &Ctx) -> Result<(), String> {
    const FROM: &str = "fb-e2e files";
    let mut run = start(ctx, "/files", FROM)?;
    let dir = folder(&run);
    run.wait_for("the downloads list read", WAIT, |s| {
        downloads(s)["loaded"] == true
    })?;
    let rows = |s: &Value| downloads(s)["items"].as_array().map_or(0, Vec::len);
    // How often the page of the links was shown or hidden.
    let moves = |s: &Value| {
        s["shown_log"]
            .as_array()
            .map_or(0, |l| l.iter().filter(|e| e[1] == "t1").count())
    };
    // (the link, the modifiers, the file's name)
    let clicks = [
        ("blank", 0, STEADY_NAME),
        ("plain", 2, "fb-e2e steady (1).bin"),
    ];
    for (n, (id, modifiers, name)) in clicks.into_iter().enumerate() {
        let before = moves(&run.cmd(json!({"do": "noop"}))?);
        press(&mut run, id, "left", modifiers)?;
        // The tab is gone while the server still sends: a view closed too early would cut the file.
        let s = run.wait_for(
            &format!("the empty tab of {id} gone while its file comes"),
            WAIT,
            |s| {
                rows(s) == n + 1
                    && item(s, 0)["state"] == "running"
                    && tabs(s).len() == 1
                    && active(s) == "t1"
                    && front_title(s, FROM)
                    && views_follow_front(s)
            },
        )?;
        check(
            modifiers == 0 || moves(&s) == before,
            "the page in front hid or showed for a file opened behind it",
            &s,
        )?;
        check(
            s["closed"].as_array().is_some_and(Vec::is_empty),
            &format!("the tab of {id} is among the closed ones"),
            &s,
        )?;
        let s = run.wait_for(&format!("the file of {id} ended"), WAIT, |s| {
            item(s, 0)["state"] != "running"
        })?;
        check(
            item(&s, 0)["state"] == "done"
                && item(&s, 0)["received"] == STEADY_LEN
                && item(&s, 0)["total"] == STEADY_LEN,
            &format!("the file of {id} did not come whole: {}", item(&s, 0)),
            &s,
        )?;
        let bytes = saved_bytes(&dir.join(name), STEADY_LEN)?;
        if bytes.iter().any(|b| *b != b's') {
            return Err(format!("the bytes of {name} differ from the server's"));
        }
        check(
            tabs(&s).len() == 1 && active(&s) == "t1" && views_follow_front(&s),
            "the page of the link is in front after the download",
            &s,
        )?;
    }
    check_park(&run.cmd(json!({"do": "noop"}))?)?;
    run.quit()?;
    // The next start has the page alone and downloads nothing.
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    run.wait_for("the page after the restart", Duration::from_secs(45), |s| {
        front_title(s, FROM) && downloads(s)["loaded"] == true && rows(s) == 2
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        tabs(&s).len() == 1 && rows(&s) == 2,
        "the restart opened the file again",
        &s,
    )?;
    run.quit()
}

/// The page area's height (device pixels) and the front view's own bounds' height.
fn heights(s: &Value) -> (i64, i64) {
    (
        s["ui"]["page_rect"][3].as_i64().unwrap_or(0),
        s["probe"]["bounds"][3].as_i64().unwrap_or(0),
    )
}

/// `find-count`.
pub fn find(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/find", "fb-e2e find")?;
    let before = run.wait_for("the page in place", WAIT, |s| {
        let (area, view) = heights(s);
        area > 0 && area == view
    })?;
    let (area0, _) = heights(&before);
    // Ctrl+F from the page: the bar opens with the keys in its field, and the word is typed there.
    run.key("ctrl+f")?;
    run.wait_for("the bar open with the keys in its field", WAIT, |s| {
        s["find"]["shown"] == true && s["find"]["focused"] == true
    })?;
    run.cmd(json!({"do": "type-here", "text": "kiwi"}))?;
    let s = run.wait_for("three matches, the first active", WAIT, |s| {
        s["find"]["count"] == 3 && s["find"]["active"] == 1 && s["find"]["readout"] == "1 of 3"
    })?;
    check(
        s["find"]["shown"] == true && s["find"]["text"] == "kiwi",
        "the bar shows the text",
        &s,
    )?;
    // The bar is a row: the page is live, visible and placed in a shorter area.
    let s = run.wait_for("the page placed under the bar", WAIT, |s| {
        let (area, view) = heights(s);
        area < area0 && view == area
    })?;
    check(
        s["overlay"]["phase"] == "live" && s["probe"]["visible"] == true,
        "the page is live and visible while the bar is open",
        &s,
    )?;
    check_park(&s)?;
    let title = run.script(false, "document.title")?;
    if title != "fb-e2e find" {
        return Err(format!(
            "a script in the page while the bar is open: {title}"
        ));
    }
    let first = s["find"]["active"].as_u64().unwrap_or(0);
    run.key("f3")?;
    let s = run.wait_for("the next match active", WAIT, |s| {
        s["find"]["count"] == 3 && s["find"]["active"].as_u64() == Some(first + 1)
    })?;
    let second = s["find"]["active"].as_u64().unwrap_or(0);
    println!(
        "  matches {} of {}, then {second} after next; readout {}",
        first, s["find"]["count"], s["find"]["readout"]
    );
    run.key("shift+f3")?;
    run.wait_for("the previous match active again", WAIT, |s| {
        s["find"]["active"].as_u64() == Some(first)
    })?;
    // The buttons step too.
    run.cmd(json!({"do": "find-next"}))?;
    run.wait_for("the button moved to the next match", WAIT, |s| {
        s["find"]["active"].as_u64() == Some(first + 1)
    })?;
    run.cmd(json!({"do": "find-prev"}))?;
    run.wait_for("the button moved back", WAIT, |s| {
        s["find"]["active"].as_u64() == Some(first)
    })?;
    // A word that is not there.
    run.cmd(json!({"do": "find", "text": "zebra"}))?;
    run.wait_for("no matches", WAIT, |s| {
        s["find"]["count"] == 0 && s["find"]["readout"] == "No matches"
    })?;
    // Escape in the field closes the bar.
    run.key("ctrl+f")?;
    run.wait_for("the keys in the field again", WAIT, |s| {
        s["find"]["focused"] == true
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the bar closed and the page area whole again", WAIT, |s| {
        let (area, view) = heights(s);
        s["find"]["open"] == false && s["find"]["shown"] == false && area == area0 && view == area0
    })?;
    run.quit()
}
