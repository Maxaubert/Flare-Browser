//! The extension probe (PR 2, spec section 2.2): does a Manifest V3 extension run in our WebView2 embedding?
//!
//! The probe extension is ours (`fixtures/ext-probe`): a service worker, a content script and a popup page,
//! each recording what its `chrome.*` calls return. It is written into a fresh folder for each run, outside
//! the app's profile, and loaded with the app's hidden `--load-extension` flag.
//!
//! - `ext-content-script`: the content script marks the page. A control run without the extension has no mark.
//! - `ext-service-worker`: a ping from the page (through the content script) gets the worker's answer, with
//!   the page's nonce echoed back.
//! - `ext-popup`: the popup page loads as `chrome-extension://<id>/popup.html` in a second small view of ours
//!   and reads, from `chrome.storage`, the token the worker wrote.
//! - `ext-tabs-api`: records what `chrome.tabs`, `chrome.action` and `chrome.windows` return. It reports and
//!   fails only when nothing answers at all.
//! - `ext-persist`: a report. Does an added extension stay in the profile? A second run on the same profile,
//!   without `--load-extension`, looks for the content script's mark. Since PR 9 the app's own list rules at
//!   start: an extension the engine kept that the list does not have is removed, so the answer is "not kept".
//! - `ext-real`: a real extension given by hand (`--real-ext`, a CRX, a zip or a folder; never committed).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::{Ctx, Run, check_park};

/// The probe extension's files, written out fresh for each run.
pub(crate) const FIXTURE: &[(&str, &str)] = &[
    (
        "manifest.json",
        include_str!("../fixtures/ext-probe/manifest.json"),
    ),
    ("sw.js", include_str!("../fixtures/ext-probe/sw.js")),
    (
        "content.js",
        include_str!("../fixtures/ext-probe/content.js"),
    ),
    (
        "popup.html",
        include_str!("../fixtures/ext-probe/popup.html"),
    ),
    ("popup.js", include_str!("../fixtures/ext-probe/popup.js")),
    (
        "options.html",
        include_str!("../fixtures/ext-probe/options.html"),
    ),
    // Its name is `__MSG_extName__`, filled in from here (PR 14).
    (
        "_locales/en/messages.json",
        include_str!("../fixtures/ext-probe/_locales/en/messages.json"),
    ),
];

/// The probe's name once its `__MSG_extName__` is filled in.
pub(crate) const PROBE_NAME: &str = "fb ext probe";

pub(crate) const PAGE_TITLE: &str = "fb-e2e ext page";
const POPUP_DONE: &str = "fb-probe popup done";

/// Writes the probe extension into a new temporary folder.
pub(crate) fn fixture() -> Result<tempfile::TempDir, String> {
    let dir = tempfile::Builder::new()
        .prefix("fb-e2e-ext-")
        .tempdir()
        .map_err(|e| format!("a folder for the probe extension: {e}"))?;
    for (name, text) in FIXTURE {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("the probe extension's {name}: {e}"))?;
        }
        std::fs::write(path, text).map_err(|e| format!("the probe extension's {name}: {e}"))?;
    }
    Ok(dir)
}

fn flags(folder: &Path, popup: bool) -> Vec<OsString> {
    let mut f = vec![
        OsString::from("--load-extension"),
        folder.as_os_str().to_owned(),
    ];
    if popup {
        f.push("--ext-popup".into());
    }
    f
}

/// Starts the app with the extension and waits until the engine has answered for it and the page has
/// loaded. The answer is the extension's id.
fn start_loaded(
    ctx: &Ctx,
    folder: &Path,
    popup: bool,
    page: &str,
) -> Result<(Run, String), String> {
    let url = format!("{}{page}", ctx.base);
    let mut run = Run::start_with(ctx, &url, &flags(folder, popup), |_| Ok(()))?;
    let s = run.wait_for(
        "the engine's answer for the extension",
        Duration::from_secs(45),
        |s| !s["extension"]["id"].is_null() || !s["extension"]["error"].is_null(),
    )?;
    if let Some(e) = s["extension"]["error"].as_str() {
        return Err(format!(
            "the engine did not add the extension: {e} (runtime {}, manifest check: {})",
            s["runtime"], s["extension"]["manifest_error"]
        ));
    }
    let id = s["extension"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    println!(
        "  runtime {}; extension {:?} added as {id} (enabled: {})",
        s["runtime"].as_str().unwrap_or("?"),
        s["extension"]["name"].as_str().unwrap_or("?"),
        s["extension"]["enabled"]
    );
    let s = run.wait_for("the page", Duration::from_secs(30), |s| {
        s["url"].as_str().is_some_and(|u| u.starts_with(&url))
            && s["loaded"].as_u64().unwrap_or(0) >= 1
            && s["title"] == PAGE_TITLE
    })?;
    check_park(&s)?;
    Ok((run, id))
}

/// The window is still headless with the popup's second view shown, and that view lies inside the page
/// view and inside the (parked) window.
fn check_popup_park(s: &Value) -> Result<(), String> {
    check_park(s)?;
    let n = |v: &Value| v.as_i64().unwrap_or(i64::MIN);
    let pop = &s["extension"]["popup_probe"]["bounds"];
    let page = &s["probe"]["bounds"];
    let (px, py, pw, ph) = (n(&pop[0]), n(&pop[1]), n(&pop[2]), n(&pop[3]));
    let (gx, gy, gw, gh) = (n(&page[0]), n(&page[1]), n(&page[2]), n(&page[3]));
    let inside_page = px >= gx && py >= gy && px + pw <= gx + gw && py + ph <= gy + gh;
    let r = &s["park"]["rect"];
    // The park rectangle is the window's, in screen coordinates; the views' bounds are in its client area.
    let (ww, wh) = (n(&r[2]) - n(&r[0]), n(&r[3]) - n(&r[1]));
    let inside_window = px >= 0 && py >= 0 && px + pw <= ww && py + ph <= wh;
    if pw <= 0 || ph <= 0 || !inside_page || !inside_window {
        return Err(format!(
            "the popup view {pop} is not inside the page view {page} and the window {r}"
        ));
    }
    Ok(())
}

/// Fails at once when the app said the popup could not be opened.
fn popup_error(s: &Value) -> Result<(), String> {
    match s["extension"]["popup_error"].as_str() {
        Some(e) => Err(format!("the popup was not opened: {e}")),
        None => Ok(()),
    }
}

/// The value of one attribute of `<html>` (null when it is missing).
pub(crate) fn attr_js(name: &str) -> String {
    format!("document.documentElement.getAttribute({name:?})")
}

/// Parses an attribute the probe wrote as JSON text.
fn attr_json(v: &Value) -> Value {
    v.as_str()
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or(Value::Null)
}

/// Prints a JSON value on one indented line, cut to a readable length.
fn show(label: &str, v: &Value) {
    let mut text = v.to_string();
    if text.len() > 1500 {
        let mut end = 1500;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("...");
    }
    println!("  {label}: {text}");
}

/// `ext-content-script`: the probe's content script marks the page; without the extension, no mark.
pub fn content_script(ctx: &Ctx) -> Result<(), String> {
    // The control: the same page with no extension has no mark.
    {
        let url = format!("{}/ext-page", ctx.base);
        let mut run = Run::start(ctx, &url)?;
        run.wait_for("the control page", Duration::from_secs(45), |s| {
            s["title"] == PAGE_TITLE && s["loaded"].as_u64().unwrap_or(0) >= 1
        })?;
        let mark = run.script(false, &attr_js("data-fb-probe-cs"))?;
        if !mark.is_null() {
            return Err(format!("the control page has a mark already: {mark}"));
        }
        if !run.state().is_some_and(|s| s["extension"].is_null()) {
            return Err("the control run has an extension".into());
        }
        run.quit()?;
        println!("  control (no extension): no mark");
    }
    let ext = fixture()?;
    let (mut run, id) = start_loaded(ctx, ext.path(), false, "/ext-page")?;
    let mark = run.script_until(
        false,
        "the content script's mark",
        &attr_js("data-fb-probe-cs"),
        Duration::from_secs(10),
        |v| v == "ran",
    )?;
    println!("  the page's mark: {mark}");
    let cs_id = run.script(false, &attr_js("data-fb-probe-cs-id"))?;
    if cs_id != id.as_str() {
        return Err(format!(
            "the content script's chrome.runtime.id is {cs_id}, the engine said {id}"
        ));
    }
    let storage = run.script_until(
        false,
        "the content script's storage read",
        &attr_js("data-fb-probe-cs-storage"),
        Duration::from_secs(10),
        |v| !v.is_null(),
    )?;
    show(
        "content script chrome.storage.local.get",
        &attr_json(&storage),
    );
    run.quit()
}

/// Sends a ping from the page through the content script to the worker and waits for the answer.
fn ping_worker(run: &mut Run, nonce: &str) -> Result<Value, String> {
    let js = format!(
        "document.documentElement.removeAttribute('data-fb-probe-sw');\
         document.documentElement.setAttribute('data-fb-probe-nonce', {nonce:?});\
         document.dispatchEvent(new CustomEvent('fb-probe-ping')); 'sent'"
    );
    // The content script may still be starting: wait for its mark first.
    run.script_until(
        false,
        "the content script's mark",
        &attr_js("data-fb-probe-cs"),
        Duration::from_secs(10),
        |v| v == "ran",
    )?;
    run.script(false, &js)?;
    let answer = run.script_until(
        false,
        "the worker's answer",
        &attr_js("data-fb-probe-sw"),
        Duration::from_secs(20),
        |v| !v.is_null(),
    )?;
    Ok(attr_json(&answer))
}

/// `ext-service-worker`: a message from the page gets an answer from the MV3 service worker.
pub fn service_worker(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let (mut run, id) = start_loaded(ctx, ext.path(), false, "/ext-page")?;
    let nonce = format!("nonce-{}", std::process::id());
    let a = ping_worker(&mut run, &nonce)?;
    if let Some(e) = a["err"].as_str() {
        return Err(format!("the message to the worker failed: {e}"));
    }
    if a["from"] != "service-worker" || a["nonce"] != nonce.as_str() {
        return Err(format!("not the worker's answer to this ping: {a}"));
    }
    if a["isWorker"] != true {
        return Err(format!(
            "the answer did not come from a ServiceWorkerGlobalScope: {a}"
        ));
    }
    if !a["swToken"].as_str().is_some_and(|t| t.starts_with("sw-")) {
        return Err(format!("the worker gave no token: {a}"));
    }
    let worker_id = &a["calls"]["runtime.id"]["ok"];
    if worker_id != id.as_str() {
        return Err(format!(
            "the worker's chrome.runtime.id is {worker_id}, the engine said {id}"
        ));
    }
    println!(
        "  the worker answered the page's nonce (isWorker {}, token {})",
        a["isWorker"], a["swToken"]
    );
    show("worker sender", &a["sender"]);
    show("worker startup calls", &a["startup"]);
    show("worker storage.local.get", &a["calls"]["storage.local.get"]);
    run.quit()
}

/// `ext-popup`: the popup page loads in our second view and reads the worker's token from storage.
pub fn popup(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let (mut run, id) = start_loaded(ctx, ext.path(), true, "/ext-page")?;
    let s = run.wait_for("the popup view", Duration::from_secs(30), |s| {
        let p = &s["extension"]["popup"];
        p["loaded"].as_u64().unwrap_or(0) >= 1
            || !p["failed"].is_null()
            || !s["extension"]["popup_error"].is_null()
    })?;
    popup_error(&s)?;
    let p = &s["extension"]["popup"];
    if let Some(why) = p["failed"].as_str() {
        return Err(format!(
            "the popup view failed: {why} (asked for {})",
            s["extension"]["popup_url"]
        ));
    }
    let probe = &s["extension"]["popup_probe"];
    let url = probe["url"].as_str().unwrap_or_default();
    let want = format!("chrome-extension://{id}/popup.html");
    if !url.eq_ignore_ascii_case(&want) {
        return Err(format!("the popup view is at {url}, not {want}"));
    }
    if probe["visible"] != true || probe["bounds"][2].as_i64().unwrap_or(0) <= 0 {
        return Err(format!("the popup view is not shown: {probe}"));
    }
    println!(
        "  popup view at {url}, bounds {}, the page's view stays at {}",
        probe["bounds"], s["probe"]["bounds"]
    );
    run.script_until(
        true,
        "the popup's results",
        "document.title",
        Duration::from_secs(20),
        |v| v == POPUP_DONE,
    )?;
    let out = run.script(true, "document.getElementById('out').textContent")?;
    let out = attr_json(&out);
    show("popup results", &out);
    if out["storage.local.get"]["ok"].is_null() {
        return Err(format!(
            "the popup could not read chrome.storage: {}",
            out["storage.local.get"]
        ));
    }
    if out["workerTokenMatches"] != true {
        return Err(format!(
            "the popup did not read the worker's token from chrome.storage (message {}, storage {})",
            out["runtime.sendMessage"], out["storage.local.get"]
        ));
    }
    // The state written after the popup's last script: the second view is up and loaded.
    let s = run.state().ok_or("no state after the popup")?;
    check_popup_park(&s)?;
    println!(
        "  with the popup shown the window is still parked, unfocusable and in the background"
    );
    run.quit()
}

/// `ext-tabs-api`: what `chrome.tabs`, `chrome.action` and `chrome.windows` return, from the worker and the
/// popup. A report: it fails only when neither answers.
pub fn tabs_api(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let (mut run, _) = start_loaded(ctx, ext.path(), true, "/ext-page")?;
    let a = ping_worker(&mut run, "tabs")?;
    if !a["err"].is_null() {
        return Err(format!("the worker did not answer: {a}"));
    }
    for name in [
        "tabs.query",
        "tabs.query(active,currentWindow)",
        "action.setBadgeText",
        "action.getBadgeText",
        "action.setTitle",
        "action.getTitle",
    ] {
        show(&format!("worker {name}"), &a["calls"][name]);
    }
    let s = run.wait_for("the popup view", Duration::from_secs(30), |s| {
        s["extension"]["popup"]["loaded"].as_u64().unwrap_or(0) >= 1
            || !s["extension"]["popup_error"].is_null()
    })?;
    popup_error(&s)?;
    run.script_until(
        true,
        "the popup's results",
        "document.title",
        Duration::from_secs(20),
        |v| v == POPUP_DONE,
    )?;
    let out = attr_json(&run.script(true, "document.getElementById('out').textContent")?);
    for name in [
        "tabs.query",
        "tabs.query(active,currentWindow)",
        "action.getBadgeText",
        "windows.getCurrent",
    ] {
        show(&format!("popup {name}"), &out[name]);
    }
    check_popup_park(&run.state().ok_or("no state after the popup")?)?;
    run.quit()
}

/// The folder a real extension is loaded from: given as a folder, or unpacked from a CRX or zip into a
/// new temporary folder (outside the profile). With it, the id the package's key gives, when it has one.
fn real_folder(
    path: &Path,
) -> Result<(PathBuf, Option<tempfile::TempDir>, Option<String>), String> {
    if path.is_dir() {
        let m = fb_ext::Manifest::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("  folder {}: {:?} {}", path.display(), m.name, m.version);
        return Ok((path.to_path_buf(), None, None));
    }
    let bytes = fb_ext::install::read_package(path, fb_ext::install::MAX_PACKAGE)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let dir = tempfile::Builder::new()
        .prefix("fb-e2e-real-")
        .tempdir()
        .map_err(|e| format!("a folder for the extension: {e}"))?;
    let out = dir.path().join("ext");
    let u = fb_ext::unpack(&bytes, &out).map_err(|e| format!("unpack: {e}"))?;
    println!(
        "  unpacked {} files of {:?} {} (store id {}, key written: {}, popup {:?}, worker {:?})",
        u.files,
        u.manifest.name,
        u.manifest.version,
        u.id.as_deref().unwrap_or("none"),
        u.key_added,
        u.manifest.popup(),
        u.manifest.service_worker()
    );
    let metadata = out.join("_metadata");
    if metadata.exists() {
        println!("  the package has a _metadata folder (kept)");
    }
    Ok((out, Some(dir), u.id))
}

/// `ext-real`: a real extension, given by hand, is added; its id, its effect on a page and its popup are
/// reported. Fails only when the engine refuses it or the page does not load.
pub fn real(ctx: &Ctx) -> Result<(), String> {
    let path = ctx.real_ext.as_deref().ok_or("no --real-ext")?;
    let (folder, _keep, store_id) = real_folder(path)?;
    let has_popup = fb_ext::Manifest::read_dir(&folder)
        .ok()
        .and_then(|m| m.popup().map(str::to_string))
        .is_some();
    let (mut run, id) = start_loaded(ctx, &folder, has_popup, "/ext-page")?;
    if let Some(store) = &store_id {
        if *store == id {
            println!("  the engine's id is the store's id");
        } else {
            println!("  NOTE: the engine's id {id} differs from the store's {store}");
        }
    }
    // An extension may open a page of its own on install (`chrome.tabs.create`); with one tab it lands in
    // ours. Say where the tab is after a moment, then send it back to the test page and report what the
    // extension's content scripts did to it.
    std::thread::sleep(Duration::from_secs(3));
    if let Some(s) = run.state() {
        println!("  after 3 s the tab is at {} ({})", s["url"], s["title"]);
    }
    let url = format!("{}/ext-page?again", ctx.base);
    run.script(false, &format!("location.href = {url:?}; 'going'"))?;
    run.wait_for("the test page again", Duration::from_secs(30), |s| {
        s["url"].as_str().is_some_and(|u| u.starts_with(&url)) && s["title"] == PAGE_TITLE
    })?;
    std::thread::sleep(Duration::from_secs(3));
    let facts = run.script(
        false,
        "({ htmlAttributes: [...document.documentElement.attributes].map(a => a.name + '=' + a.value.slice(0, 60)), \
           styles: [...document.querySelectorAll('style')].map(e => e.className || e.id || 'style'), \
           scripts: document.querySelectorAll('script').length, \
           bodyBackground: getComputedStyle(document.body).backgroundColor, \
           title: document.title })",
    )?;
    show("page facts", &facts);
    if has_popup {
        let s = run.wait_for("the popup view", Duration::from_secs(30), |s| {
            let p = &s["extension"]["popup"];
            p["loaded"].as_u64().unwrap_or(0) >= 1
                || !p["failed"].is_null()
                || !s["extension"]["popup_error"].is_null()
        });
        match s {
            Ok(s) => {
                let p = &s["extension"]["popup"];
                println!(
                    "  popup: loaded {}, failed {}, url {}",
                    p["loaded"], p["failed"], s["extension"]["popup_probe"]["url"]
                );
                std::thread::sleep(Duration::from_secs(2));
                match run.script(
                    true,
                    "({ title: document.title, text: (document.body && document.body.innerText || '').slice(0, 300) })",
                ) {
                    Ok(v) => show("popup page", &v),
                    Err(e) => println!("  popup script: {e}"),
                }
                if p["loaded"].as_u64().unwrap_or(0) >= 1 {
                    check_popup_park(&run.state().ok_or("no state after the popup")?)?;
                }
            }
            Err(e) => println!("  popup: {e}"),
        }
    }
    run.quit()
}

/// `ext-persist` (a report): the probe extension is added in a first run; a second run on the same profile,
/// without `--load-extension`, looks for the content script's mark. It says what it found and fails only when
/// a run does not work.
pub fn persist(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let (mut first, _) = start_loaded(ctx, ext.path(), false, "/ext-page")?;
    first.script_until(
        false,
        "the content script's mark",
        &attr_js("data-fb-probe-cs"),
        Duration::from_secs(10),
        |v| v == "ran",
    )?;
    first.quit()?;
    let profile = first.take_profile()?;
    drop(first);
    let url = format!("{}/ext-page?second", ctx.base);
    let mut second = Run::start_on(ctx, &url, &[], profile)?;
    let s = second.wait_for("the page in the second run", Duration::from_secs(45), |s| {
        s["title"] == PAGE_TITLE && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    if !s["extension"].is_null() {
        return Err("the second run was asked to load the extension".into());
    }
    let mark = second.script_until(
        false,
        "the content script's mark",
        &attr_js("data-fb-probe-cs"),
        Duration::from_secs(8),
        |v| v == "ran",
    );
    match mark {
        Ok(_) => println!(
            "  PERSISTS: the second run, with no --load-extension, still runs the content script"
        ),
        Err(_) => println!(
            "  not kept: the second run has no content script mark (since PR 9 the app removes at start what \
             the engine has that its own list does not)"
        ),
    }
    second.quit()
}
