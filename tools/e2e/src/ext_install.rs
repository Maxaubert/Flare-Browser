//! Installed extensions (PR 9): the extensions page installs the probe extension (`fixtures/ext-probe`) from a
//! folder, from a signed `.crx` file and from a store endpoint (a local server here: the real store is only tried
//! by hand), and turns it off, on and removes it. Each step goes through the page's own handlers (the e2e hook's
//! commands), and the content script's mark on a test page says whether the engine runs the extension.
//!
//! - `ext-install-folder`: no mark before; the prompt lists the permissions; after the install the folder is
//!   copied into the profile and a new page load has the mark, from the engine's id.
//! - `ext-install-crx`: a CRX signed with a fresh key installs with its signature checked and the key's id; the
//!   same CRX with one byte changed is refused and nothing is installed.
//! - `ext-install-store`: a store id fetched from the e2e's endpoint installs as a store extension; an id the
//!   package is not signed for is refused.
//! - `ext-store-button` (PR 14): with a fake store site (`--ext-store-site`), "Get extensions" opens its home in a
//!   new tab with no other tab shown on the way; on its detail page three trusted clicks on the store's own button
//!   open one dialog (one fetch), named from the probe's `_locales`, with Chrome's warnings; Add extension installs
//!   it pinned, the bubble says so and goes, the button then reads Remove and asks before it removes.
//! - `ext-disable-restart`: turned off, a reload has no mark; after a restart it is still off and still has no
//!   mark; turned on again, the mark is back.
//! - `ext-remove`: removed, a reload has no mark and its folder goes.
//! - `ext-action-popup`: a click on its button in the address row opens the popup under the button, inside the
//!   page; Escape in the popup, or in the window after the click, closes it, and so does a second click. What
//!   this proves of Escape in the popup: the shell's handling of a key the engine's hook passes from the overlay
//!   view (`popup-key` hands the shell that event). The engine's own hook on the overlay view is not driven here:
//!   a parked, unfocusable window gets no real key input, and the e2e never sends system input.
//! - `ext-options-reinstall`: a web page cannot send its tab to the extension's options page; the row's Options
//!   opens it in a new tab. The same folder installed again replaces the entry (one entry, the same id), and with
//!   its version raised it replaces it again: the old version's folder goes and the new copy runs. The probe has
//!   no key, yet its engine id is the folder id (a made key, audit finding 8), and what its options page saved
//!   in `chrome.storage` is still there after the update.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ext::{FIXTURE, PAGE_TITLE, attr_js, fixture};
use crate::{Ctx, Run, check_park};

/// The probe's version (its folder's name under the extension's id).
const VERSION: &str = "1.0.0";

/// Starts the app on the test page and waits until the start's extensions are settled and the page loaded.
pub(crate) fn start(ctx: &Ctx, flags: &[OsString]) -> Result<Run, String> {
    let url = format!("{}/ext-page", ctx.base);
    let mut run = Run::start_with(ctx, &url, flags, |_| Ok(()))?;
    let s = run.wait_for("the page", Duration::from_secs(45), |s| {
        s["extensions"]["settle"] == "done"
            && s["title"] == PAGE_TITLE
            && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    Ok(run)
}

/// Types `text` into the extensions page's field, takes its prompt (which must list the permissions) and waits
/// until the engine has the extension. The answer is its entry in the list.
pub(crate) fn install(run: &mut Run, text: &str) -> Result<Value, String> {
    install_version(run, text, VERSION)
}

/// [`install`], for a package of `version`.
fn install_version(run: &mut Run, text: &str, version: &str) -> Result<Value, String> {
    let s = run.cmd(json!({"do": "extensions"}))?;
    if s["extensions"]["open"] != true {
        return Err("the extensions page did not open".into());
    }
    run.cmd(json!({"do": "ext-install", "text": text}))?;
    let s = run.wait_for("the install prompt", Duration::from_secs(30), |s| {
        !s["extensions"]["prompt"].is_null() || s["extensions"]["message"]["error"] == true
    })?;
    let p = &s["extensions"]["prompt"];
    if p.is_null() {
        return Err(format!("no prompt: {}", s["extensions"]["message"]["text"]));
    }
    let perms = p["permissions"].as_array().cloned().unwrap_or_default();
    let listed = |word: &str| {
        perms
            .iter()
            .any(|x| x.as_str().is_some_and(|t| t.to_lowercase().contains(word)))
    };
    if !listed("storage") || !listed("tabs") {
        return Err(format!(
            "the prompt does not list the probe's permissions (storage, tabs): {p}"
        ));
    }
    println!(
        "  prompt: {} {} (signed {}), {} permission lines",
        p["name"],
        p["version"],
        p["signed"],
        perms.len()
    );
    run.cmd(json!({"do": "ext-confirm", "yes": true}))?;
    let s = run.wait_for("the engine's copy", Duration::from_secs(30), |s| {
        let x = &s["extensions"];
        (x["entries"][0]["engine_id"].is_string() && x["busy"] == false)
            || x["message"]["error"] == true
    })?;
    if s["extensions"]["message"]["error"] == true {
        return Err(format!(
            "the install failed: {}",
            s["extensions"]["message"]["text"]
        ));
    }
    let e = s["extensions"]["entries"][0].clone();
    let folder = PathBuf::from(e["folder"].as_str().unwrap_or_default());
    if !folder.join("manifest.json").is_file() || !folder.ends_with(version) {
        return Err(format!("no copy of the extension at {}", folder.display()));
    }
    println!(
        "  installed {} as {} (engine id {}, source {}, signed {})",
        e["name"], e["id"], e["engine_id"], e["source"]["kind"], e["signed"]
    );
    run.cmd(json!({"do": "ext-close"}))?;
    Ok(e)
}

/// Loads the test page again at `?<n>` and waits for it.
fn reload(ctx: &Ctx, run: &mut Run, n: &str) -> Result<(), String> {
    let url = format!("{}/ext-page?{n}", ctx.base);
    run.script(false, &format!("location.href = {url:?}; 'going'"))?;
    run.wait_for("the page again", Duration::from_secs(30), |s| {
        s["url"].as_str().is_some_and(|u| u.starts_with(&url))
            && s["title"] == PAGE_TITLE
            && s["loading"] != true
    })?;
    Ok(())
}

/// The content script marked the page, with the engine's id for the extension.
fn has_mark(run: &mut Run, engine_id: &str) -> Result<(), String> {
    run.script_until(
        false,
        "the content script's mark",
        &attr_js("data-fb-probe-cs"),
        Duration::from_secs(10),
        |v| v == "ran",
    )?;
    let id = run.script(false, &attr_js("data-fb-probe-cs-id"))?;
    if id != engine_id {
        return Err(format!(
            "the content script's chrome.runtime.id is {id}, the list says {engine_id}"
        ));
    }
    Ok(())
}

/// The page has no mark, three seconds after it loaded.
fn no_mark(run: &mut Run, what: &str) -> Result<(), String> {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(3) {
        let mark = run.script(false, &attr_js("data-fb-probe-cs"))?;
        if !mark.is_null() {
            return Err(format!("{what}: the content script ran ({mark})"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// The probe packed as a zip, then signed into a CRX with a fresh key. The answer: the CRX and its id.
fn probe_crx() -> Result<(Vec<u8>, String), String> {
    let files: Vec<(&str, &[u8])> = FIXTURE.iter().map(|(n, t)| (*n, t.as_bytes())).collect();
    let zip = fb_ext::verify::sign::zip(&files)?;
    let key = fb_ext::verify::sign::TestKey::new()?;
    let crx = fb_ext::verify::sign::crx(&zip, &key)?;
    let id = fb_ext::id_from_key(&key.public_der);
    Ok((crx, id))
}

/// `ext-install-folder`.
pub fn install_folder(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let mut run = start(ctx, &[])?;
    no_mark(&mut run, "before the install")?;
    let e = install(&mut run, &ext.path().to_string_lossy())?;
    if e["source"]["kind"] != "folder" || e["signed"] != false {
        return Err(format!("not a folder install: {e}"));
    }
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    println!("  a new page load has the content script's mark");
    run.quit()
}

/// `ext-install-crx`.
pub fn install_crx(ctx: &Ctx) -> Result<(), String> {
    let (crx, id) = probe_crx()?;
    let dir = tempfile::Builder::new()
        .prefix("fb-e2e-crx-")
        .tempdir()
        .map_err(|e| format!("a folder for the CRX: {e}"))?;
    let good = dir.path().join("probe.crx");
    std::fs::write(&good, &crx).map_err(|e| format!("the CRX: {e}"))?;
    let mut bad_bytes = crx.clone();
    let last = bad_bytes.len() - 30;
    bad_bytes[last] ^= 0x55;
    let bad = dir.path().join("changed.crx");
    std::fs::write(&bad, &bad_bytes).map_err(|e| format!("the changed CRX: {e}"))?;

    let mut run = start(ctx, &[])?;
    // The changed package is refused before any prompt, and nothing is installed.
    run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-install", "text": bad.to_string_lossy()}))?;
    let s = run.wait_for("the refusal", Duration::from_secs(30), |s| {
        s["extensions"]["message"]["error"] == true || !s["extensions"]["prompt"].is_null()
    })?;
    if !s["extensions"]["prompt"].is_null() || !s["extensions"]["entries"][0].is_null() {
        return Err("a CRX with a changed byte was offered for install".into());
    }
    println!(
        "  the changed CRX is refused: {}",
        s["extensions"]["message"]["text"]
    );
    run.cmd(json!({"do": "ext-close"}))?;

    let e = install(&mut run, &good.to_string_lossy())?;
    if e["source"]["kind"] != "file" || e["signed"] != true || e["id"] != id.as_str() {
        return Err(format!("not the signed CRX's install (id {id}): {e}"));
    }
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    println!("  a new page load has the content script's mark");
    run.quit()
}

/// A local stand-in for the store's update endpoint: every request gets `crx`. The answer is its address.
fn serve_crx(crx: Vec<u8>) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("the CRX server: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("the CRX server: {e}"))?;
    let crx = std::sync::Arc::new(crx);
    std::thread::Builder::new()
        .name("fb-e2e-crx".into())
        .spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let crx = std::sync::Arc::clone(&crx);
                std::thread::spawn(move || {
                    let Ok(clone) = stream.try_clone() else {
                        return;
                    };
                    let mut reader = BufReader::new(clone).take(16 * 1024);
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 2 {
                        line.clear();
                    }
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/x-chrome-extension\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        crx.len()
                    );
                    let _ = stream.write_all(&crx);
                    let _ = stream.flush();
                });
            }
        })
        .map_err(|e| format!("the CRX server: {e}"))?;
    Ok(format!("http://{addr}/service/update2/crx"))
}

/// `ext-install-store`.
pub fn install_store(ctx: &Ctx) -> Result<(), String> {
    let (crx, id) = probe_crx()?;
    let endpoint = serve_crx(crx)?;
    let flags = [
        OsString::from("--ext-store-endpoint"),
        OsString::from(&endpoint),
    ];
    let mut run = start(ctx, &flags)?;
    // An id the package is not signed for is refused.
    let other = "a".repeat(32);
    run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-install", "text": other}))?;
    let s = run.wait_for("the refusal", Duration::from_secs(30), |s| {
        s["extensions"]["message"]["error"] == true || !s["extensions"]["prompt"].is_null()
    })?;
    if !s["extensions"]["prompt"].is_null() {
        return Err("a package signed for another id was offered for install".into());
    }
    println!(
        "  a package for another id is refused: {}",
        s["extensions"]["message"]["text"]
    );
    run.cmd(json!({"do": "ext-close"}))?;

    let link = format!("https://chromewebstore.google.com/detail/fb-probe/{id}");
    let e = install(&mut run, &link)?;
    if e["source"]["kind"] != "store" || e["signed"] != true || e["id"] != id.as_str() {
        return Err(format!("not the store install of {id}: {e}"));
    }
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    println!("  a new page load has the content script's mark");
    run.quit()
}

/// A box `[x, y, width, height]` from the state (zeros where it is missing).
fn num4(v: &Value) -> [f64; 4] {
    std::array::from_fn(|i| v[i].as_f64().unwrap_or(0.0))
}

/// The store page's button, clicked as the person would: a press and a release through DevTools at its middle
/// (trusted events, as the app's script asks for).
pub(crate) fn click_store_button(run: &mut Run) -> Result<(), String> {
    let r = run.script(
        false,
        "(() => { const r = document.getElementById('store-btn').getBoundingClientRect(); return {x: r.x + r.width / 2, y: r.y + r.height / 2}; })()",
    )?;
    let (x, y) = (
        r["x"].as_f64().unwrap_or(0.0),
        r["y"].as_f64().unwrap_or(0.0),
    );
    for kind in ["mousePressed", "mouseReleased"] {
        run.cdp(
            "Input.dispatchMouseEvent",
            &json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}),
        )?;
    }
    Ok(())
}

/// The text of the store page's button, and how many clicks reached the page's own handler.
const STORE_BUTTON_JS: &str = "[document.getElementById('store-btn').textContent.trim(), document.body.dataset.ownClicks || '0']";

/// A store that gives the probe extension: where its package comes from, and its id.
pub(crate) fn fake_store() -> Result<(String, String), String> {
    let (crx, id) = probe_crx()?;
    Ok((serve_crx(crx)?, id))
}

/// `ext-store-button` (PR 14; it replaces PR 11's `ext-store-add`).
pub fn store_button(ctx: &Ctx) -> Result<(), String> {
    let (crx, id) = probe_crx()?;
    let endpoint = serve_crx(crx)?;
    let site = format!("{}/store", ctx.base);
    let flags = [
        OsString::from("--ext-store-endpoint"),
        OsString::from(&endpoint),
        OsString::from("--ext-store-site"),
        OsString::from(&site),
    ];
    let mut run = start(ctx, &flags)?;
    let s = run.cmd(json!({"do": "extensions"}))?;
    if s["extensions"]["store_on"] != true || !s["extensions"]["store_page"].is_null() {
        return Err(format!("the store is not on: {}", s["extensions"]));
    }
    let get = num4(&s["extensions"]["get_btn"]);
    if get[2] < 20.0 || get[3] < 10.0 {
        return Err(format!("the Get extensions button has no room: {get:?}"));
    }
    // "Get extensions": the store's home in one new tab in front, and no other tab shown on the way (Max's flash:
    // the tab under the page showed live for a moment). The log of the views' shows and hides says so.
    let first = s["active"].as_str().unwrap_or_default().to_string();
    let seq = s["shown_log"]
        .as_array()
        .and_then(|l| l.last())
        .and_then(|e| e[0].as_u64())
        .unwrap_or(0);
    run.cmd(json!({"do": "ext-get"}))?;
    let s = run.wait_for(
        "the store's home in a new tab",
        Duration::from_secs(30),
        |s| {
            // The page's tab, the settings tab (2026-12-12: pages are tabs) and the store's, at the end.
            s["tabs"].as_array().map_or(0, Vec::len) == 3
                && s["active_index"] == 2
                && s["url"].as_str().is_some_and(|u| u.starts_with(&site))
                && s["extensions"]["open"] == false
        },
    )?;
    let store_tab = s["active"].as_str().unwrap_or_default().to_string();
    let after: Vec<Value> = s["shown_log"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter(|e| e[0].as_u64().unwrap_or(0) > seq)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if after.iter().any(|e| e[1] == first.as_str() && e[2] == true) {
        return Err(format!(
            "Get extensions showed the tab under the page first: {after:?}"
        ));
    }
    println!(
        "  Get extensions opened {} with no other tab shown (views: {after:?}, store tab {store_tab})",
        s["url"]
    );
    // The detail page: the app's script is there and knows nothing is installed.
    let page = format!("{site}/detail/fb-probe/{id}");
    run.cmd(json!({"do": "address", "text": page}))?;
    let s = run.wait_for("the store page's bridge", Duration::from_secs(30), |s| {
        s["extensions"]["store_page"] == id.as_str()
            && s["title"] == crate::server::STORE_TITLE
            && s["loading"] != true
            && s["extensions"]["store_bridged"]
                .as_array()
                .is_some_and(|b| b.iter().any(|t| *t == s["active"]))
    })?;
    check_park(&s)?;
    let b = run.script(false, STORE_BUTTON_JS)?;
    if b[0] != "Add to Chrome" {
        return Err(format!(
            "the store's button does not read Add to Chrome: {b}"
        ));
    }
    // The store moves between its pages without a new load (PR 11's check, kept): the id the app installs follows
    // the address (another item, then the home with none), and comes back for the probe's page. The script's
    // half-second follow keeps the button's label.
    let other = "b".repeat(32);
    for (path, want) in [
        (
            format!("/store/detail/other/{other}"),
            Value::from(other.as_str()),
        ),
        ("/store/".to_string(), Value::Null),
        (
            format!("/store/detail/fb-probe/{id}"),
            Value::from(id.as_str()),
        ),
    ] {
        run.script(
            false,
            &format!("history.pushState({{}}, '', {path:?}); 'moved'"),
        )?;
        run.wait_for(
            &format!("the store page's id after a move to {path}"),
            Duration::from_secs(15),
            |s| s["extensions"]["store_page"] == want,
        )?;
        if !want.is_null() {
            run.script_until(
                false,
                &format!("the button's label after a move to {path}"),
                STORE_BUTTON_JS,
                Duration::from_secs(5),
                |v| v[0] == "Add to Chrome",
            )?;
        }
    }
    println!("  the id follows the store's in-page moves");
    // Three quick clicks: one dialog, one fetch, and none reaches the page's own handler.
    for _ in 0..3 {
        click_store_button(&mut run)?;
    }
    let s = run.wait_for("the install dialog", Duration::from_secs(30), |s| {
        let d = &s["extensions"]["dialog"];
        d["mode"] == "prompt" || d["mode"] == "failed"
    })?;
    let x = &s["extensions"];
    let d = &x["dialog"];
    if d["mode"] != "prompt" {
        return Err(format!("the install could not go on: {d}"));
    }
    if d["name"] != crate::ext::PROBE_NAME {
        return Err(format!(
            "the dialog's name is not the probe's (its __MSG_ name filled in): {d}"
        ));
    }
    let warns = d["warnings"].as_array().cloned().unwrap_or_default();
    if warns.first().and_then(Value::as_str)
        != Some("Read and change all your data on all websites")
    {
        return Err(format!("the dialog's warnings are not Chrome's: {d}"));
    }
    if x["stages"] != 1 || x["open"] != false || x["dialog_drawn"] != true {
        return Err(format!(
            "not one dialog over the page (stages {}, extensions page {}, drawn {})",
            x["stages"], x["open"], x["dialog_drawn"]
        ));
    }
    let b = run.script(false, STORE_BUTTON_JS)?;
    if b[1] != "0" {
        return Err(format!("a click reached the store's own handler: {b}"));
    }
    println!(
        "  three clicks gave one dialog: {} {} ({} warning lines: {:?})",
        d["name"],
        d["version"],
        warns.len(),
        warns
    );
    // The dialog holds the keys: Enter does not add (the person must press the button), Escape cancels (checked
    // on the remove question below, so the install goes on here).
    if s["extensions"]["dialog_focused"] != true {
        return Err("the install dialog does not hold the keys".into());
    }
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    std::thread::sleep(Duration::from_millis(500));
    let s = run.state().unwrap_or_default();
    if s["extensions"]["dialog"]["mode"] != "prompt"
        || s["extensions"]["entries"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
    {
        return Err(format!(
            "Enter acted on the dialog: {}",
            s["extensions"]["dialog"]
        ));
    }
    println!("  the dialog holds the keys and Enter adds nothing");
    // Add extension, through the dialog's own button.
    run.cmd(json!({"do": "dialog-click", "yes": true}))?;
    let s = run.wait_for("the engine's copy", Duration::from_secs(30), |s| {
        let x = &s["extensions"];
        (x["entries"][0]["engine_id"].is_string() && x["busy"] == false)
            || x["message"]["error"] == true
    })?;
    let e = s["extensions"]["entries"][0].clone();
    if e["source"]["kind"] != "store" || e["signed"] != true || e["id"] != id.as_str() {
        return Err(format!("not the store install of {id}: {e}"));
    }
    if e["name"] != crate::ext::PROBE_NAME || e["pinned"] != true {
        return Err(format!("not named and pinned as it should be: {e}"));
    }
    let s = run.wait_for("the added bubble", Duration::from_secs(10), |s| {
        s["extensions"]["bubble"] == crate::ext::PROBE_NAME
            && s["extensions"]["bubble_drawn"] == true
    })?;
    println!(
        "  installed and pinned; the bubble says {} was added",
        s["extensions"]["bubble"]
    );
    // The store's button now reads Remove; a click asks first and fetches nothing.
    run.script_until(
        false,
        "the store's button reading Remove",
        STORE_BUTTON_JS,
        Duration::from_secs(10),
        |v| v[0] == "Remove from Chrome",
    )?;
    // The bubble goes by itself.
    run.wait_for("the bubble gone", Duration::from_secs(10), |s| {
        s["extensions"]["bubble"].is_null()
    })?;
    click_store_button(&mut run)?;
    let s = run.wait_for("the remove question", Duration::from_secs(15), |s| {
        s["extensions"]["dialog"]["mode"] == "remove"
    })?;
    if s["extensions"]["stages"] != 1 {
        return Err("the click on an installed extension fetched it again".into());
    }
    if s["extensions"]["dialog_focused"] != true {
        return Err("the remove question does not hold the keys".into());
    }
    // Escape cancels it and keeps the extension.
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    let s = run.wait_for(
        "the question cancelled by Escape",
        Duration::from_secs(10),
        |s| s["extensions"]["dialog"].is_null() && s["extensions"]["dialog_drawn"] == false,
    )?;
    if s["extensions"]["entries"].as_array().map_or(0, Vec::len) != 1 {
        return Err("Escape removed the extension".into());
    }
    println!("  Escape cancels the dialog");
    click_store_button(&mut run)?;
    run.wait_for("the remove question again", Duration::from_secs(15), |s| {
        s["extensions"]["dialog"]["mode"] == "remove"
    })?;
    // Cancel keeps it; the dialog goes and the page is live again.
    run.cmd(json!({"do": "dialog-click", "yes": false}))?;
    let s = run.wait_for("the dialog closed", Duration::from_secs(10), |s| {
        s["extensions"]["dialog"].is_null() && s["extensions"]["dialog_drawn"] == false
    })?;
    if s["extensions"]["entries"].as_array().map_or(0, Vec::len) != 1 {
        return Err("Cancel removed the extension".into());
    }
    println!("  the store's button reads Remove; its click asks first, and Cancel keeps it");
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    println!("  a plain page has the content script's mark");
    run.quit()
}
/// `ext-disable-restart`.
pub fn disable_restart(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let mut run = start(ctx, &[])?;
    let e = install(&mut run, &ext.path().to_string_lossy())?;
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-toggle", "index": 0}))?;
    run.wait_for("the extension off", Duration::from_secs(15), |s| {
        s["extensions"]["entries"][0]["enabled"] == false && s["extensions"]["busy"] == false
    })?;
    run.cmd(json!({"do": "ext-close"}))?;
    reload(ctx, &mut run, "2")?;
    no_mark(&mut run, "turned off")?;
    println!("  turned off: a reload has no mark");
    run.quit()?;
    let profile = run.take_profile()?;
    drop(run);

    let url = format!("{}/ext-page?after", ctx.base);
    let mut again = Run::start_on(ctx, &url, &[], profile)?;
    let s = again.wait_for("the page after the restart", Duration::from_secs(45), |s| {
        s["extensions"]["settle"] == "done"
            && s["title"] == PAGE_TITLE
            && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    if s["extensions"]["entries"][0]["enabled"] != false {
        return Err(format!(
            "after the restart the extension is not off: {}",
            s["extensions"]["entries"]
        ));
    }
    no_mark(&mut again, "after the restart")?;
    println!("  after a restart it is still off and the page has no mark");
    again.cmd(json!({"do": "extensions"}))?;
    again.cmd(json!({"do": "ext-toggle", "index": 0}))?;
    again.wait_for("the extension on", Duration::from_secs(15), |s| {
        s["extensions"]["entries"][0]["enabled"] == true && s["extensions"]["busy"] == false
    })?;
    again.cmd(json!({"do": "ext-close"}))?;
    reload(ctx, &mut again, "3")?;
    has_mark(&mut again, &engine)?;
    println!("  turned on again: the mark is back");
    again.quit()
}

/// `ext-remove`.
pub fn remove(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let mut run = start(ctx, &[])?;
    let e = install(&mut run, &ext.path().to_string_lossy())?;
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    let folder = PathBuf::from(e["folder"].as_str().unwrap_or_default());
    let id_folder = folder.parent().map(Path::to_path_buf).unwrap_or_default();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-remove", "index": 0}))?;
    run.wait_for("the list without it", Duration::from_secs(15), |s| {
        s["extensions"]["entries"]
            .as_array()
            .is_some_and(Vec::is_empty)
            && s["extensions"]["busy"] == false
    })?;
    run.cmd(json!({"do": "ext-close"}))?;
    reload(ctx, &mut run, "2")?;
    no_mark(&mut run, "removed")?;
    let t0 = Instant::now();
    while id_folder.exists() {
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!("{} is still there", id_folder.display()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("  removed: a reload has no mark and its folder is gone");
    run.quit()
}

/// `ext-action-popup`.
pub fn action_popup(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let mut run = start(ctx, &[])?;
    let e = install(&mut run, &ext.path().to_string_lossy())?;
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    let s = run.wait_for("the extension's button", Duration::from_secs(10), |s| {
        s["extensions"]["buttons"]
            .as_array()
            .is_some_and(|b| b.len() == 1)
    })?;
    println!("  button: {}", s["extensions"]["buttons"][0]);
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    let s = run.wait_for("the popup", Duration::from_secs(30), |s| {
        let p = &s["extensions"]["popup"];
        p["page"]["loaded"].as_u64().unwrap_or(0) >= 1
            && !s["extensions"]["popup_probe"].is_null()
            && p["fit"]["shown"] == true
    })?;
    let x = &s["extensions"];
    let want = format!("chrome-extension://{engine}/popup.html");
    let url = x["popup_probe"]["url"].as_str().unwrap_or_default();
    if !url.eq_ignore_ascii_case(&want) {
        return Err(format!("the popup is at {url}, not {want}"));
    }
    let n = |v: &Value| v.as_i64().unwrap_or(i64::MIN);
    let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let pop = &x["popup_probe"]["bounds"];
    let anchor = &x["popup"]["anchor"];
    let page = &s["probe"]["bounds"];
    let (px, py, pw, ph) = (n(&pop[0]), n(&pop[1]), n(&pop[2]), n(&pop[3]));
    let (ax, ay, aw, ah) = (n(&anchor[0]), n(&anchor[1]), n(&anchor[2]), n(&anchor[3]));
    let (gx, gy, gw, gh) = (n(&page[0]), n(&page[1]), n(&page[2]), n(&page[3]));
    // The anchor is the button the click landed on: where the bar draws the first button, in device pixels.
    let scale = f(&x["scale"]);
    let bx = (f(&x["button_row"][0]) * scale).round() as i64;
    let by = (f(&x["button_row"][1]) * scale).round() as i64;
    if (ax - bx).abs() > 2 || (ay - by).abs() > 2 || aw <= 0 || ah <= 0 {
        return Err(format!(
            "the popup's anchor {anchor} is not the button at ({bx}, {by})"
        ));
    }
    let inside = px >= gx && py >= gy && px + pw <= gx + gw && py + ph <= gy + gh;
    // Under the button: its top on the page's top edge (the button sits above it), its left edge on the button's,
    // or its right edge (near the window's right edge), or pushed inside the page (PR 17).
    let under = py == gy.max(ay + ah)
        && (px == ax || px + pw == (ax + aw).min(gx + gw) || px == gx || px + pw == gx + gw);
    if pw <= 0 || ph <= 0 || !inside || !under {
        return Err(format!(
            "the popup {pop} is not under the button {anchor} inside the page {page}"
        ));
    }
    check_park(&s)?;
    println!("  popup {pop} under the button {anchor}, inside the page {page}");
    // It stays open with the pointer resting on the button (PR 14, Max's Bitwarden: the buttons were made anew
    // when the popup opened, the new one under the pointer started its tooltip, and the tooltip's still closed
    // the popup about 450 ms later), and it has content.
    std::thread::sleep(Duration::from_millis(1500));
    let s = run.state().unwrap_or_default();
    if s["extensions"]["popup"].is_null() || s["extensions"]["popup_probe"].is_null() {
        return Err("the popup closed by itself after the click".into());
    }
    let text = run.script(true, "document.body.innerText.trim().length")?;
    if text.as_u64().unwrap_or(0) == 0 {
        return Err("the popup has no content".into());
    }
    println!("  1.5 s after the click it is still open, with {text} characters of content");
    let s = run.cmd(json!({"do": "popup-key", "key": "esc"}))?;
    let closed =
        |s: &Value| s["extensions"]["popup"].is_null() && s["extensions"]["popup_probe"].is_null();
    if !closed(&s) {
        run.wait_for("the popup closed", Duration::from_secs(10), closed)?;
    }
    println!("  Escape in the popup closes it");
    // After a click on the button the keys stay in the window: Escape there closes the popup too (a Slint key
    // event through the window, as the person's).
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    run.wait_for("the popup again", Duration::from_secs(30), |s| {
        !s["extensions"]["popup_probe"].is_null()
            && s["extensions"]["popup"]["fit"]["shown"] == true
    })?;
    let s = run.cmd(json!({"do": "press", "key": "escape"}))?;
    if !closed(&s) {
        run.wait_for(
            "the popup closed by the window's Escape",
            Duration::from_secs(10),
            closed,
        )?;
    }
    println!("  Escape in the window closes it");
    // A second click opens it again; a click on the button while it is open closes it.
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    run.wait_for("the popup again", Duration::from_secs(30), |s| {
        !s["extensions"]["popup_probe"].is_null()
            && s["extensions"]["popup"]["fit"]["shown"] == true
    })?;
    let s = run.cmd(json!({"do": "ext-action", "index": 0}))?;
    if !closed(&s) {
        run.wait_for(
            "the popup closed by its button",
            Duration::from_secs(10),
            closed,
        )?;
    }
    println!("  its button closes it again");
    run.quit()
}

/// Clicks the first toolbar button and checks that its popup opens, is still open 1.5 s later and has content.
/// The answer is the popup's log (its opens and closes with their reasons). On a failure the log is in the error.
fn popup_stays(run: &mut Run, what: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    let opened = run.wait_for(
        &format!("the popup ({what})"),
        Duration::from_secs(30),
        |s| {
            let x = &s["extensions"];
            !x["popup_probe"].is_null()
                && x["popup"]["page"]["loaded"].as_u64().unwrap_or(0) >= 1
                && x["popup"]["fit"]["shown"] == true
        },
    );
    let opened = opened.map_err(|e| {
        let log = run
            .state()
            .map(|s| s["extensions"]["popup_log"].clone())
            .unwrap_or_default();
        format!("{e}; the popup's log: {log}")
    })?;
    println!(
        "  {what}: the popup opened at {}",
        opened["extensions"]["popup"]["page"]["url"]
    );
    std::thread::sleep(Duration::from_millis(1500));
    let s = run.state().unwrap_or_default();
    let log = s["extensions"]["popup_log"].clone();
    if s["extensions"]["popup"].is_null() || s["extensions"]["popup_probe"].is_null() {
        return Err(format!(
            "{what}: the popup closed by itself after the click; its log: {log}"
        ));
    }
    if s["extensions"]["popup_probe"]["visible"] == false {
        return Err(format!("{what}: the popup's view is open but not shown"));
    }
    let text = run.script_until(
        true,
        "the popup's content",
        "document.body ? document.body.innerText.trim().length : 0",
        Duration::from_secs(10),
        |v| v.as_u64().unwrap_or(0) > 0,
    )?;
    println!(
        "  {what}: 1.5 s after the click it is still open, with {text} characters; log: {log}"
    );
    Ok(log)
}

/// `ext-upgrade-popup` (PR 16, Max's Bitwarden): an extension installed and pinned by an older build (`--old-exe`,
/// else this one) on a profile, and the build under test started on that profile: its toolbar button opens the
/// popup, which stays open with content. With `--store-id` the extension is the real store's (network, by hand).
pub fn upgrade_popup(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let old = ctx.old_exe.clone().unwrap_or_else(|| ctx.exe.clone());
    let mut flags: Vec<OsString> = Vec::new();
    if ctx.store_id.is_some() {
        flags.push("--ext-store-endpoint".into());
        flags.push(fb_ext::store::UPDATE_ENDPOINT.into());
    }
    let url = format!("{}/ext-page", ctx.base);
    let profile = tempfile::Builder::new()
        .prefix("fb-e2e-")
        .tempdir()
        .map_err(|e| format!("a profile folder: {e}"))?;
    let mut first = Run::start_exe(ctx, &old, &url, &flags, profile)?;
    first.wait_for("the page (first build)", Duration::from_secs(45), |s| {
        s["extensions"]["settle"] == "done" && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    let e = match &ctx.store_id {
        Some(id) => install_any(&mut first, id)?,
        None => install(&mut first, &ext.path().to_string_lossy())?,
    };
    println!("  installed by {} ({})", old.display(), e["name"]);
    if ctx.store_id.is_some() {
        // A real extension may open its welcome tab after the install; it is part of the profile Max has.
        let _ = first.wait_for("a welcome tab", Duration::from_secs(8), |s| {
            s["tabs"].as_array().is_some_and(|t| t.len() > 1)
        });
    }
    let s = first.wait_for("its button (first build)", Duration::from_secs(10), |s| {
        s["extensions"]["buttons"]
            .as_array()
            .is_some_and(|b| b.len() == 1)
    })?;
    if s["extensions"]["entries"][0]["pinned"] != true {
        return Err("the first build did not pin it".into());
    }
    first.quit()?;
    let profile = first.take_profile()?;
    drop(first);

    // On a hidden desktop the build under test takes the keys for real, as on Max's screen.
    if ctx.hidden_desktop {
        flags.push("--e2e-focus".into());
    }
    let green = format!("{}/green", ctx.base);
    let mut run = Run::start_on(ctx, &green, &flags, profile)?;
    let s = run.wait_for("the page (this build)", Duration::from_secs(45), |s| {
        s["extensions"]["settle"] == "done"
            && s["title"] == "fb-e2e green"
            && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&s)?;
    let s = run.wait_for("its button (this build)", Duration::from_secs(10), |s| {
        s["extensions"]["buttons"]
            .as_array()
            .is_some_and(|b| b.len() == 1)
    })?;
    println!(
        "  this build: entry {}, button {}",
        s["extensions"]["entries"][0], s["extensions"]["buttons"][0]
    );
    // The restored session's tabs come back too (a welcome tab of the first run): the green page is in front.
    let s = run.state().unwrap_or_default();
    println!(
        "  this build's tabs: {}",
        s["tabs"].as_array().map_or(0, Vec::len)
    );
    popup_stays(&mut run, "after the upgrade")?;
    popup_drawn(&mut run)?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    // A second open is the same, with the pointer resting on the button first.
    hover_then_click(&mut run)?;
    run.quit()
}

/// Installs whatever `text` names through the extensions page (no check of the permissions), and waits until the
/// engine has it. The answer is its entry.
pub(crate) fn install_any(run: &mut Run, text: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-install", "text": text}))?;
    let s = run.wait_for("the install prompt", Duration::from_secs(90), |s| {
        !s["extensions"]["prompt"].is_null() || s["extensions"]["message"]["error"] == true
    })?;
    if s["extensions"]["prompt"].is_null() {
        return Err(format!("no prompt: {}", s["extensions"]["message"]["text"]));
    }
    run.cmd(json!({"do": "ext-confirm", "yes": true}))?;
    let s = run.wait_for("the engine's copy", Duration::from_secs(60), |s| {
        let x = &s["extensions"];
        (x["entries"][0]["engine_id"].is_string() && x["busy"] == false)
            || x["message"]["error"] == true
    })?;
    if s["extensions"]["message"]["error"] == true {
        return Err(format!(
            "the install failed: {}",
            s["extensions"]["message"]["text"]
        ));
    }
    run.cmd(json!({"do": "ext-close"}))?;
    Ok(s["extensions"]["entries"][0].clone())
}

/// `ext-popup-focus` (PR 16, on a hidden desktop only): with the window taking the keys for real, as on Max's
/// screen (`--e2e-focus`), a click on the toolbar button opens the popup, the popup takes the keys, and it stays
/// open with content. A plain e2e run never moves the keys (its parked window must not be activated), so this is
/// the only run that sees what the popup's focus does.
pub fn popup_focus(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let mut flags = vec![OsString::from("--e2e-focus")];
    if ctx.store_id.is_some() {
        flags.push("--ext-store-endpoint".into());
        flags.push(fb_ext::store::UPDATE_ENDPOINT.into());
    }
    let mut run = start(ctx, &flags)?;
    match &ctx.store_id {
        Some(id) => {
            install_any(&mut run, id)?;
            // A real extension may open its welcome tab after the install: the click comes after it.
            let _ = run.wait_for("a welcome tab", Duration::from_secs(8), |s| {
                s["tabs"].as_array().is_some_and(|t| t.len() > 1)
            });
            std::thread::sleep(Duration::from_secs(2));
        }
        None => {
            install(&mut run, &ext.path().to_string_lossy())?;
        }
    }
    run.wait_for("the extension's button", Duration::from_secs(10), |s| {
        s["extensions"]["buttons"]
            .as_array()
            .is_some_and(|b| b.len() == 1)
    })?;
    // The front page is one strong colour, so the window's real pixels tell whether the popup is drawn over it.
    let green = format!("{}/green", ctx.base);
    run.script(false, &format!("location.href = {green:?}; 'going'"))?;
    run.wait_for("the green page", Duration::from_secs(30), |s| {
        s["title"] == "fb-e2e green" && s["loading"] != true
    })?;
    let page_focus = run.script(false, "document.hasFocus()")?;
    println!("  before the click the page has the keys: {page_focus}");
    popup_stays(&mut run, "with real focus")?;
    popup_drawn(&mut run)?;
    let focused = run.script(true, "document.hasFocus()")?;
    if focused != true {
        return Err(format!("the popup does not have the keys ({focused})"));
    }
    println!("  the popup has the keys");
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    hover_then_click(&mut run)?;
    run.quit()
}

/// The open popup is really drawn: the window's pixels (`PrintWindow`, the views included) in the popup's box are
/// not the green page's under it, for a whole second.
fn popup_drawn(run: &mut Run) -> Result<(), String> {
    let s = run.state().ok_or("no state")?;
    let b = &s["extensions"]["popup_probe"]["bounds"];
    let n = |v: &Value| i32::try_from(v.as_i64().unwrap_or(0)).unwrap_or(0);
    let area = crate::frames::Area {
        x: n(&b[0]),
        y: n(&b[1]),
        w: n(&b[2]),
        h: n(&b[3]),
        skip: (0, 0),
    };
    if area.w <= 0 || area.h <= 0 {
        return Err(format!("the popup has no box: {b}"));
    }
    let rec = crate::frames::Recorder::start(run.hwnd()?, area, [0x1f, 0xa0, 0x40]);
    std::thread::sleep(Duration::from_millis(1000));
    let frames = rec.finish()?;
    if frames.is_empty() {
        return Err("no frame of the window was read".into());
    }
    let worst = frames.iter().map(|f| f.page_share).fold(0.0f64, f64::max);
    println!(
        "  the popup's box in {} frames of the window: at most {:.0} % the page's green",
        frames.len(),
        worst * 100.0
    );
    let children = fb_win::child_order::children(run.hwnd()?);
    let order = fb_win::child_order::describe(&children);
    println!("  the window's child windows, top first: {order}");
    // The popup's window is above the page's in the z-order (PR 16): a compositor that draws child windows in
    // their order (the CI's software renderer) shows the page over a popup that is under it.
    // The runner is not DPI-aware, so the window boxes may come scaled: the page's window is the widest shown
    // child, and its width against the page's box gives the scale.
    let page = &s["probe"]["bounds"];
    let page_at = children
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible)
        .max_by_key(|(_, c)| c.rect.2)
        .map(|(i, _)| i);
    let scale = page_at.map_or(1.0, |i| {
        f64::from(n(&page[2])) / f64::from(children[i].rect.2.max(1))
    });
    let near = |a: i32, want: i32| (f64::from(a) * scale - f64::from(want)).abs() <= 3.0 * scale;
    let popup_at = children.iter().enumerate().position(|(i, c)| {
        Some(i) != page_at && c.visible && near(c.rect.2, n(&b[2])) && near(c.rect.3, n(&b[3]))
    });
    match (popup_at, page_at) {
        (Some(p), Some(g)) if p < g => {}
        _ => {
            return Err(format!(
                "the popup's window is not above the page's (popup at {popup_at:?}, page at {page_at:?}); child \
                 windows, top first: {order}"
            ));
        }
    }
    if worst > 0.5 {
        return Err(format!(
            "the popup is open but the page shows in its box ({:.0} % green, mean {:?}); child windows, top first: \
             {order}",
            worst * 100.0,
            frames.last().map(|f| f.mean)
        ));
    }
    Ok(())
}

/// The pointer rests on the button until its tooltip shows (as a person's does before a click), then the click:
/// the popup opens and stays.
fn hover_then_click(run: &mut Run) -> Result<(), String> {
    run.cmd(json!({"do": "ext-hover", "index": 0}))?;
    run.wait_for(
        "the button's tooltip over the page",
        Duration::from_secs(5),
        |s| s["extensions"]["tip_over_page"] == true,
    )?;
    println!("  the pointer rested on the button: its tooltip shows over the page");
    popup_stays(run, "after the tooltip")?;
    popup_drawn(run)?;
    // The pointer stays on the button after the click, past the tooltip's wait, as a person's does.
    run.cmd(json!({"do": "ext-hover", "index": 0}))?;
    std::thread::sleep(Duration::from_millis(1500));
    let s = run.state().unwrap_or_default();
    let p = &s["extensions"]["popup"];
    if p.is_null() || s["extensions"]["popup_probe"]["visible"] != true {
        return Err(format!(
            "the popup closed while the pointer rested on its button; log: {}",
            s["extensions"]["popup_log"]
        ));
    }
    if s["extensions"]["tip_over_page"] == true {
        return Err("a tooltip showed over the open popup".into());
    }
    println!(
        "  the pointer rests on the button after the click: the popup stays, no tooltip over it"
    );
    Ok(())
}

/// `ext-options-reinstall`.
pub fn options_reinstall(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let path = ext.path().to_string_lossy().into_owned();
    let mut run = start(ctx, &[])?;
    let e = install(&mut run, &path)?;
    let id = e["id"].as_str().unwrap_or_default().to_string();
    let engine = e["engine_id"].as_str().unwrap_or_default().to_string();
    let options = format!("chrome-extension://{engine}/options.html");

    // A web page cannot send its tab to the extension's page (only the app, or the extension itself, may).
    run.script(false, &format!("location.href = {options:?}; 'going'"))?;
    std::thread::sleep(Duration::from_secs(2));
    let s = run.cmd(json!({"do": "extensions"}))?;
    let at = s["url"].as_str().unwrap_or_default();
    if at.eq_ignore_ascii_case(&options) || s["title"] == "fb-probe options" {
        return Err(format!("a web page sent its tab to {at}"));
    }
    println!("  a web page's navigation to the options page is refused (the tab is at {at})");

    // The row's Options opens it in a new tab in front.
    run.cmd(json!({"do": "ext-options", "index": 0}))?;
    let s = run.wait_for("the options page", Duration::from_secs(30), |s| {
        s["url"]
            .as_str()
            .is_some_and(|u| u.eq_ignore_ascii_case(&options))
            && s["title"] == "fb-probe options"
            && s["loading"] != true
    })?;
    println!("  Options opens {} in a new tab", s["url"]);

    // Audit finding 8: the probe's manifest has no key, yet the engine's id is the folder id (a made key), so a
    // new version keeps it, and the extension's saved data with it.
    if engine != id {
        return Err(format!(
            "an unkeyed folder's engine id {engine} is not its folder id {id}"
        ));
    }
    let kept = page_promise(
        &mut run,
        "chrome.storage.local.set({fbKeep: 'kept-1'}).then(() => 'set')",
    )?;
    if kept != "set" {
        return Err(format!("the options page could not save: {kept}"));
    }
    println!("  the engine's id is the folder id ({id}); the options page saved a value");

    // The same folder again: the same id, one entry, the engine's copy replaced.
    let again = install(&mut run, &path)?;
    let s = run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-close"}))?;
    let n = s["extensions"]["entries"].as_array().map_or(0, Vec::len);
    if again["id"] != id.as_str() || n != 1 {
        return Err(format!(
            "the same folder installed again is not a replace ({n} entries, id {} then {})",
            id, again["id"]
        ));
    }
    println!("  the same folder again replaces it (id {id}, one entry)");

    // A raised version replaces it again; the old version's folder goes.
    let manifest = ext.path().join("manifest.json");
    let text = std::fs::read_to_string(&manifest).map_err(|e| format!("the manifest: {e}"))?;
    std::fs::write(
        &manifest,
        text.replace("\"version\": \"1.0.0\"", "\"version\": \"1.0.1\""),
    )
    .map_err(|e| format!("the manifest: {e}"))?;
    let old_folder = PathBuf::from(e["folder"].as_str().unwrap_or_default());
    let newer = install_version(&mut run, &path, "1.0.1")?;
    let s = run.cmd(json!({"do": "extensions"}))?;
    run.cmd(json!({"do": "ext-close"}))?;
    let n = s["extensions"]["entries"].as_array().map_or(0, Vec::len);
    if newer["id"] != id.as_str() || newer["version"] != "1.0.1" || n != 1 {
        return Err(format!("1.0.1 did not replace 1.0.0: {n} entries, {newer}"));
    }
    let t0 = Instant::now();
    while old_folder.exists() {
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!("{} is still there", old_folder.display()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The tab in front is the options page; the test page is loaded in it again.
    let engine = newer["engine_id"].as_str().unwrap_or_default().to_string();
    reload(ctx, &mut run, "1")?;
    has_mark(&mut run, &engine)?;
    println!("  1.0.1 replaces 1.0.0, its folder goes and the new copy runs");

    // The new version has the same engine id and still has what the old one saved.
    if engine != id {
        return Err(format!(
            "1.0.1's engine id {engine} is not the folder id {id}"
        ));
    }
    run.cmd(json!({"do": "ext-options", "index": 0}))?;
    run.wait_for("the options page again", Duration::from_secs(30), |s| {
        s["url"]
            .as_str()
            .is_some_and(|u| u.eq_ignore_ascii_case(&options))
            && s["title"] == "fb-probe options"
            && s["loading"] != true
    })?;
    let got = page_promise(
        &mut run,
        "chrome.storage.local.get('fbKeep').then(v => v.fbKeep || 'none')",
    )?;
    if got != "kept-1" {
        return Err(format!(
            "the value 1.0.0 saved is gone after the update to 1.0.1 (read {got})"
        ));
    }
    let runs = page_promise(
        &mut run,
        "Promise.resolve(chrome.runtime.getManifest().version)",
    )?;
    if runs != "1.0.1" {
        return Err(format!("the engine runs version {runs}, not 1.0.1"));
    }
    println!("  1.0.1 keeps the engine id and reads the value 1.0.0 saved");
    run.quit()
}

/// Runs the promise `js` in the page in front and waits for the text it settles with.
fn page_promise(run: &mut Run, js: &str) -> Result<String, String> {
    run.script(
        false,
        &format!(
            "window.__fbP = undefined; ({js}).then(v => window.__fbP = String(v), e => window.__fbP = 'error: ' + e); 'started'"
        ),
    )?;
    let t0 = Instant::now();
    loop {
        let v = run.script(false, "window.__fbP === undefined ? null : window.__fbP")?;
        if let Some(t) = v.as_str() {
            return Ok(t.to_string());
        }
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!("the page's promise did not settle: {js}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
