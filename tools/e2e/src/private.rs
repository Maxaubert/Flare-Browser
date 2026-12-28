//! Private windows (docs/private-windows.md), against the real engine.
//!
//! - `private-window`: Ctrl+Shift+N opens a private window on its own page; its views are InPrivate ones; a login in
//!   either kind of window is not known in the other; a tab dragged from one to the other stays, and the drag says so;
//!   a login ends with the
//!   last private window, and that window's tab does not come back.
//! - `private-leaves-nothing`: what a private window does (pages, storage, a cache, a download, a zoom, a window open
//!   at the quit) is in no file of the profile. The same in the normal window is, so the search can find it.
//! - `private-extensions`: an extension marks a page in the normal window and not in a private one.
//! - `private-close-asks`: the tab menu's row opens one; closing the last one with a download under way asks first;
//!   "Keep open" keeps the file coming in, "Close window" ends it. Two private windows, or no download: no question.
//!   All windows closed at once: the last private one asks.
//! - `private-popup`: a page's popup is private too, and ads are blocked in both.
//! - `private-handoff`: an address from another program goes to a normal window; with only a private one open, a normal
//!   window is made for it and has the closed one's tabs and size again. The private one closed meanwhile ends nothing.
//! - `private-helper`: an AI tool gets nothing of a private window's page or tabs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::adblock::{ad_answer, ad_page, start_blocking};
use crate::omni::shot_path;
use crate::server::{ICON_PAGE_TITLE, LOGGED_IN, LOGGED_OUT, LOGIN_DONE};
use crate::tabs::{WAIT, active, check, front_title, ids, open_tab, start, tabs};
use crate::{Ctx, Run, check_park};

const BOOT: Duration = Duration::from_secs(45);

fn windows(s: &Value) -> Vec<Value> {
    s["windows"].as_array().cloned().unwrap_or_default()
}

/// The state describes the window at `index` from here on.
pub(crate) fn focus(run: &mut Run, index: usize) -> Result<(), String> {
    run.cmd(json!({"do": "focus-window", "index": index}))?;
    Ok(())
}

/// Ctrl+Shift+N: the new window, which the state then describes (the last of `n`), with its blank tab ready.
pub(crate) fn open_private(run: &mut Run, n: usize) -> Result<Value, String> {
    run.key("ctrl+shift+n")?;
    run.wait_for("a private window", BOOT, |s| {
        windows(s).len() == n && windows(s)[n - 1]["private"] == true
    })?;
    focus(run, n - 1)?;
    let s = run.wait_for("its blank tab", BOOT, |s| {
        ids(s).len() == 1 && active(s).starts_with('p') && tabs(s)[0]["probe"]["in_private"] == true
    })?;
    check_park(&s)?;
    Ok(s)
}

fn go(run: &mut Run, url: &str, title: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for(&format!("{url}: {title}"), WAIT, |s| {
        front_title(s, title) && s["url"] == url
    })
}

/// Closes the window the state describes; `n` stay, and the state describes the first.
fn close(run: &mut Run, n: usize) -> Result<Value, String> {
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("the window is gone", WAIT, |s| windows(s).len() == n)?;
    focus(run, 0)?;
    run.wait_for("the first window", WAIT, |s| active(s).starts_with('t'))
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(300));
    let path = shot_path(ctx, run, name)?;
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

pub fn window(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/login", LOGIN_DONE)?;
    let (who, other) = (
        format!("{}/whoami", ctx.base),
        format!("{}/whoami", ctx.ad_base),
    );
    let s = open_private(&mut run, 2)?;
    check(
        s["title"] == "" || s["url"] == "about:blank",
        "a blank page",
        &s,
    )?;
    shot(ctx, &mut run, "private-window")?;
    // The normal window's login is not known here.
    let s = go(&mut run, &who, LOGGED_OUT)?;
    check(
        tabs(&s)[0]["probe"]["in_private"] == true,
        "the view is an InPrivate one",
        &s,
    )?;
    // A login here is known here, in the next tab too, and not in the normal window.
    go(&mut run, &format!("{}/login", ctx.ad_base), LOGIN_DONE)?;
    go(&mut run, &other, LOGGED_IN)?;
    let s = open_tab(&mut run, ctx, "/page-a", "fb-e2e page a")?;
    check(
        ids(&s).iter().all(|i| i.starts_with('p')),
        "every tab of it is private",
        &s,
    )?;
    go(&mut run, &other, LOGGED_IN)?;
    shot(ctx, &mut run, "private-page")?;
    // In F11 the page leaves a line at the top, and the banner says that the window is private.
    run.key("f11")?;
    let s = run.wait_for("the full screen", WAIT, |s| {
        // The page's view follows the window a moment later.
        s["full"]["bars_hidden"] == true
            && !s["full"]["banner"].is_null()
            && s["probe"]["bounds"] == s["ui"]["page_rect"]
    })?;
    let top = s["ui"]["page_rect"][1].as_i64().unwrap_or(0);
    check(
        (3..=12).contains(&top) && s["probe"]["bounds"] == s["ui"]["page_rect"],
        &format!("the page is under the line ({top})"),
        &s,
    )?;
    check(
        (s["full"]["banner"]["text"].as_str()).is_some_and(|t| t.starts_with("Private window")),
        &format!("the banner ({})", s["full"]["banner"]),
        &s,
    )?;
    shot(ctx, &mut run, "private-f11")?;
    run.key("f11")?;
    run.wait_for("the bars again", WAIT, |s| {
        s["full"]["bars_hidden"] == false
    })?;
    // What "Clear browsing data" clears is the normal windows': here it asks nothing.
    run.key("ctrl+shift+delete")?;
    run.wait_for("the settings", WAIT, |s| s["internal_page"] == "Shield")?;
    run.cmd(json!({"do": "clear", "op": "ask"}))?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(s["clear"]["confirm"] == false, "no question here", &s)?;
    shot(ctx, &mut run, "private-clear")?;
    run.cmd(json!({"do": "shield-close"}))?;
    run.wait_for("the page again", WAIT, |s| {
        s["url"] == other && front_title(s, LOGGED_IN)
    })?;
    // A private tab let go over the normal window stays where it is.
    run.cmd(json!({"do": "drag-start", "index": 0}))?;
    run.cmd(json!({"do": "drag-to", "x": 20, "y": 44, "window": 0}))?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["drag"]["refused"] == true && s["drag"]["incoming"] == false,
        "the drag says that the tab stays",
        &s,
    )?;
    run.cmd(json!({"do": "drag-drop"}))?;
    std::thread::sleep(Duration::from_millis(500));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        ids(&s).len() == 2
            && windows(&s).len() == 2
            && windows(&s)[0]["tabs"].as_array().map(Vec::len) == Some(1),
        "the tab stayed in its window",
        &s,
    )?;
    focus(&mut run, 0)?;
    run.wait_for("the normal window", WAIT, |s| active(s) == "t1")?;
    let s = go(&mut run, &other, LOGGED_OUT)?;
    check(
        tabs(&s)[0]["probe"]["in_private"] == false,
        "the normal view is no InPrivate one",
        &s,
    )?;
    go(&mut run, &who, LOGGED_IN)?;
    // The last private window goes, and its login with it. Ctrl+Shift+T has nothing of it.
    focus(&mut run, 1)?;
    close(&mut run, 1)?;
    let s = run.key("ctrl+shift+t")?;
    check(ids(&s) == ["t1"], "no private tab comes back", &s)?;
    open_private(&mut run, 2)?;
    go(&mut run, &other, LOGGED_OUT)?;
    run.quit()
}

/// The files under `dir`, but the test's own folder and the saved downloads.
fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            let name = e.file_name();
            if name != fb_win::names::E2E_FOLDER && name != fb_win::names::E2E_DOWNLOADS_FOLDER {
                files(&p, out);
            }
        } else {
            out.push(p);
        }
    }
}

/// The files that hold `word`, in their path or as UTF-8 or as UTF-16.
fn holding(files: &[(PathBuf, Vec<u8>)], word: &str) -> Vec<PathBuf> {
    let wide: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let has = |b: &[u8], w: &[u8]| b.windows(w.len()).any(|x| x == w);
    (files.iter())
        .filter(|(p, b)| {
            p.to_string_lossy().contains(word) || has(b, word.as_bytes()) || has(b, &wide)
        })
        .map(|(p, _)| p.clone())
        .collect()
}

/// Uses the page in front as a person and a site do, with `word` in everything either may keep.
fn leave_marks(run: &mut Run, base: &str, word: &str) -> Result<(), String> {
    // The site's icon and zoom.
    go(run, &format!("{base}/icon-page"), ICON_PAGE_TITLE)?;
    std::thread::sleep(Duration::from_millis(700));
    run.key("ctrl+plus")?;
    let url = format!("{base}/page-a?{word}");
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for("the page with the word", WAIT, |s| {
        s["url"] == url && front_title(s, "fb-e2e page a")
    })?;
    run.script(
        false,
        &format!(
            "document.title = 'Title {word}'; localStorage.setItem('k', '{word}');\
             document.cookie = 'c={word}; max-age=86400';\
             caches.open('c').then(c => c.put('/{word}', new Response('{word}'))).then(() => new Promise(r => {{\
             const q = indexedDB.open('d', 1); q.onupgradeneeded = () => q.result.createObjectStore('s');\
             q.onsuccess = () => {{ const t = q.result.transaction('s', 'readwrite'); t.objectStore('s').put('{word}', 1);\
             t.oncomplete = r; }} }})).then(() => {{ window.fbKept = 1 }}); 1"
        ),
    )?;
    run.script_until(
        false,
        "everything stored",
        "window.fbKept || 0",
        WAIT,
        |v| v == 1,
    )?;
    let before = run.state().map_or(0, |s| rows(&s));
    run.cmd(json!({"do": "address", "text": format!("{base}/file.bin?{word}")}))?;
    run.wait_for("the download", WAIT, |s| {
        rows(s) == before + 1 && s["downloads"]["items"][0]["state"] == "done"
    })?;
    Ok(())
}

fn rows(s: &Value) -> usize {
    s["downloads"]["items"].as_array().map_or(0, Vec::len)
}

pub fn leaves_nothing(ctx: &Ctx) -> Result<(), String> {
    // Letters only, so no file has one by chance.
    let (normal, closed, open) = ("fbqzwnormalqzw", "fbqzwclosedqzw", "fbqzwopenqzw");
    // A host of its own for the private pages, so what is kept by host (a zoom, an icon, a permission) shows too.
    let host = |base: &str| -> String {
        let at = base.trim_start_matches("http://");
        at.split(':').next().unwrap_or(at).to_string()
    };
    let (normal_host, private_host) = (host(&ctx.base), host(&ctx.ad_base));
    if private_host.is_empty() || private_host == normal_host {
        return Err("no second host: the second test server did not start".into());
    }
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    leave_marks(&mut run, &ctx.base, normal)?;
    open_private(&mut run, 2)?;
    leave_marks(&mut run, &ctx.ad_base, closed)?;
    let s = close(&mut run, 1)?;
    check(rows(&s) == 1, "the private download is in no list", &s)?;
    let s = open_private(&mut run, 2)?;
    check(rows(&s) == 0, "a new private window knows none", &s)?;
    leave_marks(&mut run, &ctx.ad_base, open)?;
    // The engine writes its storage a moment later.
    std::thread::sleep(Duration::from_secs(3));
    run.quit()?;
    let profile = run.take_profile()?;
    let mut paths = Vec::new();
    files(profile.path(), &mut paths);
    let mut read = Vec::new();
    for p in paths {
        match std::fs::read(&p) {
            Ok(b) => read.push((p, b)),
            Err(e) => return Err(format!("{} could not be searched: {e}", p.display())),
        }
    }
    let short = |v: Vec<PathBuf>| -> Vec<String> {
        (v.iter())
            .map(|p| {
                let p = p.strip_prefix(profile.path()).unwrap_or(p);
                p.to_string_lossy().into_owned()
            })
            .collect()
    };
    let control = short(holding(&read, normal));
    println!(
        "    {} files searched; the normal page is in {control:?}",
        read.len()
    );
    for need in ["browser.db", "session.json", fb_win::names::WEBVIEW_FOLDER] {
        if !control.iter().any(|p| p.starts_with(need)) {
            return Err(format!(
                "the search did not find the normal page in {need}: {control:?}"
            ));
        }
    }
    let hosts = short(holding(&read, &normal_host));
    println!("    the normal host is in {hosts:?}");
    if !hosts.iter().any(|p| p == "settings.json") {
        return Err(format!(
            "the search did not find the normal page's zoom: {hosts:?}"
        ));
    }
    for (what, word) in [
        ("closed before", closed),
        ("open at", open),
        ("used around", private_host.as_str()),
    ] {
        let found = short(holding(&read, word));
        if !found.is_empty() {
            return Err(format!(
                "a private window {what} the quit left something in {found:?}"
            ));
        }
    }
    // The next start has the normal tab and no private window.
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the tabs back", BOOT, |s| {
        !tabs(s).is_empty() && s["downloads"]["loaded"] == true
    })?;
    check(
        windows(&s).len() == 1 && rows(&s) == 1,
        "the normal window alone",
        &s,
    )?;
    run.quit()
}

pub fn extensions(ctx: &Ctx) -> Result<(), String> {
    use crate::ext::{PAGE_TITLE, attr_js, fixture};
    let ext = fixture()?;
    let flags = ["--load-extension".into(), ext.path().as_os_str().to_owned()];
    let mut run = Run::start_with(ctx, &format!("{}/boot", ctx.base), &flags, |_| Ok(()))?;
    run.wait_for("the extension", BOOT, |s| !s["extension"]["id"].is_null())?;
    let page = format!("{}/ext-page", ctx.base);
    let mark = attr_js("data-fb-probe-cs");
    go(&mut run, &page, PAGE_TITLE)?;
    run.script_until(false, "the mark in the normal window", &mark, WAIT, |v| {
        v == "ran"
    })?;
    open_private(&mut run, 2)?;
    go(&mut run, &page, PAGE_TITLE)?;
    // As long as it could take: the script runs as the page's load ends.
    std::thread::sleep(Duration::from_secs(2));
    let v = run.script(false, &mark)?;
    if !v.is_null() {
        return Err(format!("the extension ran in a private window: {v}"));
    }
    // The normal window's page is still marked after its next load.
    focus(&mut run, 0)?;
    run.key("f5")?;
    run.script_until(false, "the mark after a reload", &mark, WAIT, |v| {
        v == "ran"
    })?;
    run.quit()
}

pub fn close_asks(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    run.cmd(json!({"do": "menu", "index": 0}))?;
    // The row "New private window".
    run.cmd(json!({"do": "menu-pick", "item": 13}))?;
    run.wait_for("a private window", BOOT, |s| {
        windows(s).len() == 2 && windows(s)[1]["private"] == true
    })?;
    focus(&mut run, 1)?;
    run.wait_for("its blank tab", BOOT, |s| {
        ids(s).len() == 1 && active(s).starts_with('p') && tabs(s)[0]["probe"]["in_private"] == true
    })?;
    let running = |s: &Value| {
        rows(s) == 1
            && s["downloads"]["items"][0]["state"] == "running"
            && s["downloads"]["items"][0]["received"].as_u64().unwrap_or(0) > 0
    };
    run.cmd(json!({"do": "address", "text": format!("{}/slow.bin", ctx.base)}))?;
    run.wait_for("the slow download", WAIT, running)?;
    let asked = |s: &Value| {
        s["extensions"]["dialog"]["mode"] == "end-downloads"
            && s["extensions"]["dialog"]["count"] == 1
            // Drawn with its "Close window" button, not with the words of an earlier card.
            && s["extensions"]["dialog_yes"][2].as_f64() > Some(60.0)
    };
    // Another private window: this one closes without a question.
    open_private(&mut run, 3)?;
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("the second private window gone", WAIT, |s| {
        windows(s).len() == 2
    })?;
    focus(&mut run, 1)?;
    run.wait_for("the first private window", WAIT, running)?;
    // The last one asks, and stays.
    run.cmd(json!({"do": "close-window"}))?;
    let s = run.wait_for("the question", WAIT, asked)?;
    check(windows(&s).len() == 2, "the window is still there", &s)?;
    check_park(&s)?;
    shot(ctx, &mut run, "private-close")?;
    run.cmd(json!({"do": "dialog-click", "yes": false}))?;
    let s = run.wait_for("no question", WAIT, |s| s["extensions"]["dialog"].is_null())?;
    check(
        windows(&s).len() == 2 && running(&s),
        "the window and its download stay",
        &s,
    )?;
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("the question again", WAIT, asked)?;
    run.cmd(json!({"do": "dialog-click", "yes": true}))?;
    run.wait_for("the window is gone", WAIT, |s| windows(s).len() == 1)?;
    focus(&mut run, 0)?;
    let s = run.wait_for("the normal window", WAIT, |s| active(s) == "t1")?;
    check(rows(&s) == 0, "the download is in no list", &s)?;
    // Nothing comes in: no question.
    open_private(&mut run, 2)?;
    // All windows closed at once: the last private one asks and stays, with the download.
    run.cmd(json!({"do": "address", "text": format!("{}/slow.bin", ctx.base)}))?;
    run.wait_for("the slow download again", WAIT, running)?;
    open_private(&mut run, 3)?;
    run.cmd(json!({"do": "close-all-windows"}))?;
    let s = run.wait_for("the question in the one that is left", WAIT, |s| {
        windows(s).len() == 1 && asked(s)
    })?;
    check(windows(&s)[0]["private"] == true, "a private one", &s)?;
    run.cmd(json!({"do": "dialog-click", "yes": false}))?;
    run.wait_for("its download goes on", WAIT, |s| {
        s["extensions"]["dialog"].is_null() && running(s)
    })?;
    run.quit()
}

pub fn popup(ctx: &Ctx) -> Result<(), String> {
    let ad = ad_page(ctx)?;
    let mut run = start_blocking(ctx)?;
    open_private(&mut run, 2)?;
    go(&mut run, &ad, "fb-e2e ad page")?;
    if ad_answer(&mut run)? != "blocked" {
        return Err("the ad came through in a private window".into());
    }
    go(&mut run, &format!("{}/signin", ctx.base), "fb-e2e signin")?;
    run.cdp(
        "Runtime.evaluate",
        &json!({"expression": format!("window.open('{ad}', 'w', 'width=500,height=600'); 1"), "userGesture": true}),
    )?;
    let s = run.wait_for("the popup in a tab", WAIT, |s| {
        tabs(s).len() == 2 && front_title(s, "fb-e2e ad page")
    })?;
    check(
        (tabs(&s).iter()).all(|t| {
            t["probe"]["in_private"] == true && t["id"].as_str().is_some_and(|i| i.starts_with('p'))
        }),
        "the popup is private too",
        &s,
    )?;
    if ad_answer(&mut run)? != "blocked" {
        return Err("the ad came through in a private popup".into());
    }
    let opener = run.script(false, "window.opener ? 'yes' : 'no'")?;
    check(opener == "yes", "the popup has its opener", &s)?;
    run.quit()
}

pub fn handoff(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let (a, b) = (
        format!("{}/page-a", ctx.base),
        format!("{}/page-b", ctx.base),
    );
    let normal = |s: &Value| -> Vec<Value> {
        (windows(s).into_iter())
            .filter(|w| w["private"] == false)
            .collect()
    };
    open_private(&mut run, 2)?;
    run.cmd(json!({"do": "hand-off", "url": b}))?;
    let s = run.wait_for("the address in the normal window", WAIT, |s| {
        normal(s).len() == 1 && normal(s)[0]["tabs"] == json!([a, b])
    })?;
    check(windows(&s).len() == 2, "no new window", &s)?;
    // The normal window goes, the private one stays: it is the only one, and takes no address.
    focus(&mut run, 0)?;
    crate::layout::resize(&mut run, 940.0, 640.0)?;
    let size = |s: &Value| s["ui"]["window"].clone();
    let was = size(&run.cmd(json!({"do": "noop"}))?);
    // Its place is noted on a tick.
    std::thread::sleep(Duration::from_secs(1));
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("the private window alone", WAIT, |s| {
        windows(s).len() == 1 && windows(s)[0]["private"] == true
    })?;
    focus(&mut run, 0)?;
    let s = run.wait_for("its tab", WAIT, |s| active(s).starts_with('p'))?;
    let private = windows(&s)[0]["tabs"].clone();
    crate::layout::resize(&mut run, 760.0, 560.0)?;
    let c = format!("{}/nav-1", ctx.base);
    let d = format!("{}/nav-2", ctx.base);
    // Two at once, the second while the window is still being made.
    run.cmd(json!({"do": "hand-off", "url": [c, d]}))?;
    let s = run.wait_for(
        "a normal window with the tabs and the addresses",
        BOOT,
        |s| normal(s).len() == 1 && normal(s)[0]["tabs"] == json!([a, b, c, d]),
    )?;
    check(
        windows(&s).len() == 2 && windows(&s)[0]["tabs"] == private,
        "the private window is as it was",
        &s,
    )?;
    focus(&mut run, 1)?;
    let s = run.wait_for("the address shown", WAIT, |s| {
        front_title(s, "fb-e2e nav 2")
    })?;
    check_park(&s)?;
    check(
        size(&s) == was,
        &format!("it has its own size again ({} {was})", size(&s)),
        &s,
    )?;
    // Once more, and the private window's close comes while the normal one is being made.
    run.cmd(json!({"do": "close-window"}))?;
    run.wait_for("the private window alone again", WAIT, |s| {
        windows(s).len() == 1 && windows(s)[0]["private"] == true
    })?;
    focus(&mut run, 0)?;
    run.wait_for("its tab again", WAIT, |s| active(s).starts_with('p'))?;
    let e = format!("{}/page-a?last", ctx.base);
    run.cmd(json!({"do": "hand-off", "url": e, "close": true}))?;
    run.wait_for("the normal window alone, with the address", BOOT, |s| {
        windows(s).len() == 1
            && normal(s).len() == 1
            && normal(s)[0]["tabs"] == json!([a, b, c, d, e])
    })?;
    run.quit()
}

/// What the browsing helper answers.
pub(crate) fn ask(run: &mut Run, method: &str, params: Value) -> Result<Value, String> {
    let s = run.cmd(json!({"do": "card", "method": method, "params": params}))?;
    let text = s["term"]["helper"]["answer"].as_str().unwrap_or_default();
    serde_json::from_str(text).map_err(|e| format!("{method}'s answer {text:?}: {e}"))
}

pub fn helper(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-b", "fb-e2e page b")?;
    let page = ask(&mut run, "page", json!({}))?;
    if !page.to_string().contains("/page-b") {
        return Err(format!("the normal page is told: {page}"));
    }
    open_private(&mut run, 2)?;
    go(&mut run, &format!("{}/page-a", ctx.base), "fb-e2e page a")?;
    for (method, params) in [
        ("tabs", json!({})),
        ("page_text", json!({})),
        ("navigate", json!({"url": format!("{}/page-b", ctx.base)})),
        ("open_tab", json!({"url": format!("{}/page-b", ctx.base)})),
    ] {
        let a = ask(&mut run, method, params)?.to_string();
        if !a.contains("private") || a.contains("page-a") || a.contains("page a") {
            return Err(format!("{method} in a private window: {a}"));
        }
    }
    let page = ask(&mut run, "page", json!({}))?;
    let text = page.to_string();
    if !text.contains("\"private\":true") || text.contains("page-a") || text.contains("page a") {
        return Err(format!("the prompt's note: {page}"));
    }
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        ids(&s).len() == 1 && front_title(&s, "fb-e2e page a"),
        "nothing moved",
        &s,
    )?;
    focus(&mut run, 0)?;
    let again = ask(&mut run, "tabs", json!({}))?.to_string();
    if !again.contains("page-b") || again.contains("page-a") {
        return Err(format!("the normal window in front again: {again}"));
    }
    run.quit()
}
