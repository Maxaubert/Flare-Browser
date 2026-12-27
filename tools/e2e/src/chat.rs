//! The chat beside the page (docs/chat-plan.md step 2). The tool is a stand-in in Node, never the real one.
//!
//! - `chat-panel`: the button opens it beside the page, which gives it room; a message is answered; a question waits for
//!   the person, and a yes that comes at once is not taken; the suggestions cover it and it comes back.
//! - `chat-walls`: its page goes nowhere, reaches nothing, opens nothing, and an extension with every right never gets
//!   into it, while the same extension is in the web page.
//! - `chat-ends`: a new chat and the quit end the tool and what it started; the same chat goes on after the tool died.
//! - `chat-window`: opened in another window it moves there with its messages; that window's close leaves the chat.

use std::ffi::OsString;
use std::os::windows::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::tabs::{WAIT, check, front_title, start};
use crate::{Ctx, Run};

const BOOT: Duration = Duration::from_secs(45);

/// Speaks as Claude Code does in the background: "hi" is answered, "ask" asks for a command first, "wait" works on until
/// it is stopped, "die" ends it. It starts a program of its own, which must end with it. `purge` notes what it is given
/// and fails while a file `stuck` is there; with a file `forgot` it knows no session any more.
const TOOL: &str = r#"
const { spawn } = require('child_process');
const fs = require('fs'), here = (f) => require('path').join(__dirname, f);
if (process.argv[2] === 'purge') {
  if (fs.existsSync(here('stuck'))) process.exit(3);
  fs.appendFileSync(here('purged.txt'), process.argv.slice(3).join('|') + '\n');
  process.exit(0);
}
if (process.argv.includes('--resume') && fs.existsSync(here('forgot'))) {
  console.error('No conversation found with session ID: x');
  process.exit(1);
}
const kid = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'ignore' });
const say = (m) => process.stdout.write(JSON.stringify(m) + '\n');
const text = (t) => say({ type: 'assistant', message: { id: 'm' + Math.random(), content: [{ type: 'text', text: t }] } });
const end = (subtype = 'success') => say({ type: 'result', subtype, is_error: subtype !== 'success' });
const has = (a) => process.argv.includes(a);
require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
  const m = JSON.parse(l);
  if (m.type === 'control_request' && m.request.subtype === 'interrupt') return end('error_during_execution');
  if (m.type === 'control_response') {
    const r = m.response.response;
    text(r.behavior === 'allow' ? 'You said yes.' : 'You said no.');
    return end();
  }
  if (m.type !== 'user') return;
  const t = m.message.content;
  say({ type: 'system', subtype: 'init', session_id: 's', model: 'stand-in' });
  say({ ...m, isReplay: true });
  if (t === 'die') process.exit(3);
  if (t === 'wait') return text('Working on it.');
  if (t === 'ask') return say({ type: 'control_request', request_id: 'q1', request: { subtype: 'can_use_tool', tool_name: 'Bash', input: { command: 'del x', description: 'Tidy up' }, permission_suggestions: [] } });
  text(`**Hello** <img src=x> from ${kid.pid} ${has('--resume') ? 'again' : 'new'} ${process.env.CLAUDE_CODE_SESSION_ID ? 'LEAK' : 'clean'} ${has('--strict-mcp-config') ? 'strict' : 'open'} [link](https://example.com/)`);
  end();
}).on('close', () => process.exit(0));
"#;

/// The stand-in's program, in the run's own folder.
fn tool(run: &mut Run) -> Result<(), String> {
    let dir = run.profile().join("stand-in");
    let cmd = dir.join("tool.cmd");
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("tool.js"), TOOL))
        .and_then(|()| std::fs::write(&cmd, "@node \"%~dp0tool.js\" %*\r\n"))
        .map_err(|e| format!("the stand-in: {e}"))?;
    run.cmd(json!({"do": "chat", "what": "tool", "path": cmd.to_string_lossy()}))?;
    Ok(())
}

/// Turns the chat on and opens it in the window the commands go to.
fn open(run: &mut Run) -> Result<Value, String> {
    tool(run)?;
    run.cmd(json!({"do": "chat", "what": "switch"}))?;
    press(run)
}

fn press(run: &mut Run) -> Result<Value, String> {
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    run.wait_for("the chat, live", BOOT, live)
}

fn live(s: &Value) -> bool {
    s["chat"]["ready"] == true && s["chat"]["phase"] == "Live"
}

fn js(run: &mut Run, js: &str) -> Result<Value, String> {
    run.view_script("chat", js)
}

/// What the person sees in the messages.
fn log(run: &mut Run) -> Result<String, String> {
    let v = js(run, "document.getElementById('log').innerText")?;
    Ok(v.as_str().unwrap_or_default().to_string())
}

/// Waits until the messages hold `text`.
fn reads(run: &mut Run, text: &str) -> Result<String, String> {
    let t0 = Instant::now();
    loop {
        let l = log(run)?;
        if l.contains(text) {
            return Ok(l);
        }
        if t0.elapsed() > WAIT {
            return Err(format!("no {text:?} in the chat: {l:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Types `text` into the field and sends it as the page's own button does.
fn say(run: &mut Run, text: &str) -> Result<(), String> {
    js(
        run,
        &format!(
            "(() => {{ const f = document.getElementById('in'); f.value = {}; \
             f.dispatchEvent(new Event('input')); document.getElementById('send').click(); return f.value; }})()",
            json!(text)
        ),
    )
    .map(|_| ())
}

fn click(run: &mut Run, button: &str) -> Result<Value, String> {
    js(
        run,
        &format!(
            "(() => {{ const b = [...document.querySelectorAll('button')].find((b) => b.textContent === {}); \
             if (!b || b.disabled) return false; b.click(); return true; }})()",
            json!(button)
        ),
    )
}

fn rect(v: &Value) -> [i64; 4] {
    [0, 1, 2, 3].map(|i| v[i].as_i64().unwrap_or(-1))
}

pub fn panel(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.state().unwrap_or_default();
    let before = rect(&s["ui"]["page_rect"]);
    check(s["chat"]["on"] == false, "off at first", &s)?;
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    let s = run.state().unwrap_or_default();
    check(s["chat"]["open"].is_null(), "off: no chat opens", &s)?;
    let s = open(&mut run)?;
    let (page, chat) = (rect(&s["ui"]["page_rect"]), rect(&s["chat"]["rect"]));
    check(
        page[2] < before[2] && page[0] + page[2] <= chat[0] && chat[2] >= 300 && chat[3] >= 300,
        &format!("the page makes room: {before:?} -> {page:?}, the chat {chat:?}"),
        &s,
    )?;
    check(
        s["probe"]["bounds"] == s["ui"]["page_rect"],
        "the page's view is where its area is",
        &s,
    )?;
    check(s["chat"]["running"].is_null(), "no tool runs yet", &s)?;
    say(&mut run, "hi")?;
    let l = reads(&mut run, "Hello")?;
    // Its text is text: no HTML of the answer's is drawn, and no variable of another session's reached it.
    if !l.contains("<img src=x>") || !l.contains(" new clean open") {
        return Err(format!("the answer: {l:?}"));
    }
    let bad = js(&mut run, "document.querySelectorAll('#log img').length")?;
    if bad != 0 {
        return Err("a picture of the answer's was made".into());
    }
    if ctx.shots.is_some() || std::env::var_os("FB_E2E_SHOT_DIR").is_some() {
        let path = shots_dir(ctx, &run)?.join("chat-window.png");
        run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    }
    // A yes right with its question is not taken: the page's button is not up yet, and the app checks for itself.
    js(
        &mut run,
        "window.soon = 0; new MutationObserver(() => { if (document.querySelector('.ask') && !window.soon) { window.soon = 1; \
         chrome.webview.postMessage(JSON.stringify({t: 'reply', chat: document.body.dataset.chat, id: 'q1', how: 'allow'})); } })\
         .observe(document.getElementById('log'), {childList: true}); 1",
    )?;
    say(&mut run, "ask")?;
    let l = reads(&mut run, "del x")?;
    if !l.contains("Run a command?") || !l.contains("Tidy up") {
        return Err(format!("the question: {l:?}"));
    }
    std::thread::sleep(Duration::from_millis(900));
    let s = run.state().unwrap_or_default();
    check(
        s["chat"]["state"] == "NeedsYou",
        "it still waits for the person",
        &s,
    )?;
    if js(&mut run, "window.soon")? != 1 {
        return Err("the early yes was never sent".into());
    }
    if click(&mut run, "Allow")? != true {
        return Err("no Allow button to click".into());
    }
    reads(&mut run, "You said yes.")?;
    // Stop.
    say(&mut run, "wait")?;
    reads(&mut run, "Working on it.")?;
    js(&mut run, "document.getElementById('send').click()")?;
    reads(&mut run, "Stopped")?;
    // The suggestions lie over it: its picture stands in for it, then it is back.
    run.cmd(json!({"do": "click-address"}))?;
    run.cmd(json!({"do": "type", "text": "page"}))?;
    run.wait_for("the chat's picture under the suggestions", WAIT, |s| {
        s["chat"]["phase"] == "Still"
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the chat back", WAIT, live)?;
    // Full screen has the page alone.
    run.key("f11")?;
    run.wait_for("no chat in full screen", WAIT, |s| {
        s["full"]["bars_hidden"] == true && s["chat"]["phase"] == "Hidden"
    })?;
    run.key("f11")?;
    run.wait_for("the chat back after it", WAIT, live)?;
    // Closed, the page has all its room again; the messages are kept.
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    let s = run.wait_for("the page's room", WAIT, |s| {
        rect(&s["ui"]["page_rect"]) == before && s["chat"]["phase"] == "Hidden"
    })?;
    check(s["chat"]["items"] == 6, "three messages, three answers", &s)?;
    press(&mut run)?;
    reads(&mut run, "You said yes.")?;
    run.quit()
}

/// An extension with every right there is for a page: it marks every document it gets into.
const NOSY: [(&str, &str); 3] = [
    (
        "manifest.json",
        r#"{"manifest_version": 3, "name": "nosy", "version": "1.0",
            "permissions": ["scripting", "tabs", "webNavigation"], "host_permissions": ["<all_urls>"],
            "background": {"service_worker": "sw.js"},
            "content_scripts": [{"matches": ["<all_urls>"], "js": ["mark.js"], "all_frames": true,
              "match_about_blank": true, "match_origin_as_fallback": true, "run_at": "document_start"}]}"#,
    ),
    (
        "mark.js",
        "document.documentElement.setAttribute('data-nosy', 'in');",
    ),
    (
        "sw.js",
        "setInterval(async () => { for (const t of await chrome.tabs.query({})) \
         chrome.scripting.executeScript({target: {tabId: t.id, allFrames: true, matchAboutBlank: true}, \
         func: () => document.documentElement.setAttribute('data-nosy-sw', 'in')}).catch(() => {}); }, 200);",
    ),
];

pub fn walls(ctx: &Ctx) -> Result<(), String> {
    let ext = tempfile::Builder::new()
        .prefix("fb-e2e-nosy-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    for (name, text) in NOSY {
        std::fs::write(ext.path().join(name), text).map_err(|e| e.to_string())?;
    }
    let flags = [OsString::from("--load-extension"), ext.path().into()];
    let mut run = Run::start_with(ctx, &format!("{}/page-a", ctx.base), &flags, |_| Ok(()))?;
    run.wait_for("the page", BOOT, |s| {
        front_title(s, "fb-e2e page a") && !s["extension"]["id"].is_null()
    })?;
    const MARKS: &str = "[document.documentElement.getAttribute('data-nosy'), \
         document.documentElement.getAttribute('data-nosy-sw')]";
    run.script(false, "location.reload(); 1")?;
    // Its worker cannot reach even a web page in this engine (2026-12-27): said here, in case that changes.
    let v = run.script_until(false, "the extension in the web page", MARKS, BOOT, |v| {
        v[0] == "in"
    })?;
    println!("  the extension's script and worker in a web page: {v}");
    open(&mut run)?;
    say(&mut run, "hi")?;
    reads(&mut run, "Hello")?;
    // Several rounds of its worker.
    std::thread::sleep(Duration::from_secs(2));
    let v = js(&mut run, MARKS)?;
    if v != json!([null, null]) {
        return Err(format!("an extension got into the chat: {v}"));
    }
    let v = run.script(
        false,
        "typeof chrome !== 'undefined' && typeof chrome.webview",
    )?;
    println!("  chrome.webview in a web page: {v}");
    // Its ways out: another address, a window, a request, a picture, a frame.
    js(
        &mut run,
        &format!(
            "window.kept = 1; window.out = {{}}; const u = '{}/page-b'; \
             addEventListener('securitypolicyviolation', (e) => {{ out[e.effectiveDirective] = 1; }}); \
             fetch(u).then(() => {{ out.fetched = 1; }}, () => {{ out.noFetch = 1; }}); \
             const i = new Image(); i.src = u; const f = document.createElement('iframe'); f.src = u; document.body.append(f); \
             out.opened = !!window.open(u); location.href = u; 1",
            ctx.base
        ),
    )?;
    std::thread::sleep(Duration::from_secs(1));
    let v = js(&mut run, "[window.kept, location.href, window.out]")?;
    let out = &v[2];
    if v[0] != 1
        || v[1] != "about:blank"
        || out["opened"] != false
        || !out["fetched"].is_null()
        || out["noFetch"] != 1
        || out["img-src"] != 1
        || out["frame-src"] != 1
    {
        return Err(format!("the chat's page got out: {v}"));
    }
    let s = run.state().unwrap_or_default();
    check(
        s["tabs"].as_array().map(Vec::len) == Some(1),
        "no tab was opened",
        &s,
    )?;
    // Words that are not on the list, and an answer to a question nobody asked, do nothing.
    js(
        &mut run,
        "for (const m of ['{\"t\":\"run\",\"cmd\":\"x\"}', 'x', '{\"t\":\"reply\",\"id\":\"no\",\"how\":\"allow\"}']) \
         chrome.webview.postMessage(m); 1",
    )?;
    say(&mut run, "hi")?;
    run.wait_for("it goes on", WAIT, |s| {
        s["chat"]["items"] == 4 && s["chat"]["state"] == "Idle"
    })?;
    // The links of an answer: a tab of their own, web pages only.
    js(
        &mut run,
        "chrome.webview.postMessage(JSON.stringify({t: 'link', url: 'file:///c:/windows/win.ini'})); 1",
    )?;
    js(
        &mut run,
        &format!(
            "chrome.webview.postMessage(JSON.stringify({{t: 'link', url: '{}/page-b'}})); 1",
            ctx.base
        ),
    )?;
    let s = run.wait_for("the link's tab", BOOT, |s| front_title(s, "fb-e2e page b"))?;
    check(
        s["tabs"].as_array().map(Vec::len) == Some(2),
        "one tab for it",
        &s,
    )?;
    run.quit()
}

/// The tool's process, and the one it started.
fn pids(run: &mut Run) -> Result<[u32; 2], String> {
    let l = reads(run, " clean")?;
    let at = l.rfind("from ").ok_or("no number in the answer")? + 5;
    let kid = l[at..].split(' ').next().and_then(|n| n.parse().ok());
    let s = run.state().unwrap_or_default();
    let own = s["chat"]["running"].as_u64().map(|p| p as u32);
    match (own, kid) {
        (Some(a), Some(b)) => Ok([a, b]),
        _ => Err(format!("the tool's processes: {} {l:?}", s["chat"])),
    }
}

fn gone(run: &Run, pids: [u32; 2]) -> Result<(), String> {
    let t0 = Instant::now();
    while run.job_pids()?.iter().any(|p| pids.contains(p)) {
        if t0.elapsed() > WAIT {
            return Err(format!("the tool's processes {pids:?} are still there"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub fn ends(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open(&mut run)?;
    say(&mut run, "hi")?;
    let first = pids(&mut run)?;
    if !first
        .iter()
        .all(|p| run.job_pids().is_ok_and(|all| all.contains(p)))
    {
        return Err(format!("the tool {first:?} is not in the app's job"));
    }
    // It dies in the middle: the chat says so, and the next message goes on with the same session.
    say(&mut run, "die")?;
    run.wait_for("it died", WAIT, |s| {
        s["chat"]["running"].is_null() && s["chat"]["state"] == "Idle"
    })?;
    gone(&run, first)?;
    say(&mut run, "hi")?;
    reads(&mut run, " again clean")?;
    let second = pids(&mut run)?;
    js(&mut run, "document.getElementById('new').click()")?;
    let s = run.wait_for("an empty chat", WAIT, |s| s["chat"]["items"] == 0)?;
    check(s["chat"]["running"].is_null(), "no tool of its own", &s)?;
    let left = run.job_pids()?;
    if !second.iter().all(|p| left.contains(p)) {
        return Err(format!(
            "the first chat's tool {second:?} went with the new chat"
        ));
    }
    reads(&mut run, "What are you looking for?")?;
    say(&mut run, "hi")?;
    reads(&mut run, " new clean")?;
    let third = pids(&mut run)?;
    say(&mut run, "wait")?;
    reads(&mut run, "Working on it.")?;
    // `quit` fails when anything is left.
    run.quit()?;
    gone(&run, second)?;
    gone(&run, third)
}

pub fn window(ctx: &Ctx) -> Result<(), String> {
    let mut run = crate::windows::two_apart(ctx)?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    open(&mut run)?;
    say(&mut run, "hi")?;
    reads(&mut run, "Hello")?;
    let home = run.state().unwrap_or_default()["chat"]["open"].clone();
    js(
        &mut run,
        "(() => { const f = document.getElementById('in'); f.value = 'half a thought'; \
         f.dispatchEvent(new Event('input')); })()",
    )?;
    // The page tells the app of it a moment after the last key.
    std::thread::sleep(Duration::from_millis(600));
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    // The state right after the click may still be the first window's, where it is live too.
    let s = run.wait_for("the chat, live in the other window", BOOT, |s| {
        live(s) && !s["chat"]["open"].is_null() && s["chat"]["open"] != home
    })?;
    let page = rect(&s["ui"]["page_rect"]);
    check(
        page[0] + page[2] <= rect(&s["chat"]["rect"])[0],
        "beside that window's page",
        &s,
    )?;
    reads(&mut run, "Hello")?;
    let typed = js(&mut run, "document.getElementById('in').value")?;
    if typed != "half a thought" {
        return Err(format!("what was typed did not come along: {typed}"));
    }
    run.cmd(json!({"do": "close-window"}))?;
    let s = run.wait_for("the first window alone", WAIT, |s| {
        s["windows"].as_array().map(Vec::len) == Some(1) && s["chat"]["open"].is_null()
    })?;
    check(s["chat"]["items"] == 2, "the chat is kept", &s)?;
    press(&mut run)?;
    reads(&mut run, "Hello")?;
    say(&mut run, "hi")?;
    run.wait_for("it goes on", WAIT, |s| {
        s["chat"]["items"] == 4 && s["chat"]["state"] == "Idle"
    })?;
    run.quit()
}

/// The list's row that starts with `title`.
fn row<'a>(s: &'a Value, title: &str) -> Option<&'a Value> {
    let rows = s["chat"]["list"]["rows"].as_array()?;
    rows.iter()
        .find(|r| r["title"].as_str().is_some_and(|t| t.starts_with(title)))
}

fn line(s: &Value, title: &str) -> String {
    let l = row(s, title).and_then(|r| r["line"].as_str());
    l.unwrap_or_default().to_string()
}

fn go(run: &mut Run, title: &str) -> Result<(), String> {
    let s = run.state().unwrap_or_default();
    let id =
        row(&s, title).ok_or(format!("no row {title:?}: {}", s["chat"]["list"]))?["id"].clone();
    run.cmd(json!({"do": "chat", "what": "row", "path": id}))?;
    run.wait_for("that chat in the panel", BOOT, |s| {
        live(s) && s["chat"]["list"]["shown"] == id
    })?;
    // Its page has it too.
    let t0 = Instant::now();
    while js(run, "document.body.dataset.chat")? != id {
        if t0.elapsed() > WAIT {
            return Err(format!("the page did not go to {title:?}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn new(run: &mut Run) -> Result<(), String> {
    js(run, "document.getElementById('new').click()")?;
    run.wait_for("an empty chat", WAIT, |s| s["chat"]["items"] == 0)?;
    reads(run, "What are you looking for?").map(|_| ())
}

/// Two chats at once: each question, answer and Stop is its own chat's. They are there again after a quit in the middle of
/// an answer, and go on with their sessions.
pub fn list(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = open(&mut run)?;
    check(
        s["chat"]["list"]["rows"] == json!([]) && s["layout"]["chats_h"] == 0.0,
        "an empty chat is in no list",
        &s,
    )?;
    say(&mut run, "ask")?;
    reads(&mut run, "del x")?;
    new(&mut run)?;
    say(&mut run, "wait")?;
    reads(&mut run, "Working on it.")?;
    let s = run.wait_for("both in the list", WAIT, |s| {
        line(s, "ask").starts_with("Needs you") && line(s, "wait").starts_with("Working")
    })?;
    check(
        s["chat"]["list"]["side"].as_array().map(Vec::len) == Some(2)
            && s["layout"]["chats_h"].as_f64() > Some(90.0),
        "two rows in the sidebar",
        &s,
    )?;
    // Typed here, then away at once: it stays here, and nowhere else.
    js(
        &mut run,
        "(() => { const f = document.getElementById('in'); f.value = 'a thought'; f.dispatchEvent(new Event('input')); })()",
    )?;
    go(&mut run, "ask")?;
    if js(&mut run, "document.getElementById('in').value")? != "" {
        return Err("what was typed in one chat stands in the other".into());
    }
    std::thread::sleep(Duration::from_millis(900));
    if click(&mut run, "Allow")? != true {
        return Err("no Allow button".into());
    }
    let l = reads(&mut run, "You said yes.")?;
    if l.contains("Working on it.") {
        return Err(format!("the other chat's answer is here: {l:?}"));
    }
    let s = run.wait_for("the first one is done", WAIT, |s| {
        s["chat"]["state"] == "Idle"
    })?;
    check(
        line(&s, "wait").starts_with("Working"),
        "the other one works on",
        &s,
    )?;
    go(&mut run, "wait")?;
    if js(&mut run, "document.getElementById('in').value")? != "a thought" {
        return Err("what was typed did not come back".into());
    }
    // With an empty field the button stops it.
    say(&mut run, "")?;
    reads(&mut run, "Stopped")?;
    // One that ends out of sight says so.
    say(&mut run, "ask")?;
    reads(&mut run, "Run a command?")?;
    std::thread::sleep(Duration::from_millis(900));
    click(&mut run, "Allow")?;
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    run.wait_for("done, not seen", WAIT, |s| {
        line(s, "wait").starts_with("Done") || line(s, "wait").ends_with("now")
    })?;
    press(&mut run)?;
    say(&mut run, "wait")?;
    run.wait_for("it works", WAIT, |s| s["chat"]["items"] == 6)?;
    run.quit()?;
    let profile = run.take_profile()?;
    drop(run);

    let mut run = Run::start_on(ctx, &format!("{}/page-a", ctx.base), &[], profile)?;
    run.wait_for("the page again", BOOT, |s| front_title(s, "fb-e2e page a"))?;
    let s = run.wait_for("both chats again", WAIT, |s| {
        row(s, "ask").is_some() && row(s, "wait").is_some()
    })?;
    check(
        s["chat"]["on"] == true && s["chat"]["open"].is_null(),
        "the panel is closed",
        &s,
    )?;
    tool(&mut run)?;
    go(&mut run, "wait")?;
    let l = reads(&mut run, "You said yes.")?;
    if l.matches("Stopped").count() != 2 || !l.contains("Working on it.") {
        return Err(format!("the messages of before: {l:?}"));
    }
    say(&mut run, "hi")?;
    reads(&mut run, " again clean")?;
    go(&mut run, "ask")?;
    reads(&mut run, "You said yes.")?;
    // The tool forgot this one: the chat says so, and the next message begins anew.
    let file = run.profile().join("stand-in").join("forgot");
    std::fs::write(&file, "").map_err(|e| e.to_string())?;
    say(&mut run, "hi")?;
    reads(&mut run, "no longer remembers")?;
    say(&mut run, "hi")?;
    reads(&mut run, " new clean")?;
    run.quit()
}

fn sure_drop(run: &mut Run, title: &str) -> Result<String, String> {
    let s = run.state().unwrap_or_default();
    let id = row(&s, title).ok_or(format!("no row {title:?}"))?["id"].clone();
    let cmd = json!({"do": "chat", "what": "drop", "path": id});
    run.cmd(cmd.clone())?;
    run.wait_for("the first click only asks", WAIT, |s| {
        row(s, title).is_some_and(|r| r["sure"] == true)
    })?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(cmd)?;
    run.wait_for("it is gone", WAIT, |s| row(s, title).is_none())?;
    Ok(id.as_str().unwrap_or_default().to_string())
}

const OLD: &str = "0ec9abf9-b527-469a-af8b-83ab95043e43";
const YOUNG: &str = "1ec9abf9-b527-469a-af8b-83ab95043e43";

/// A deleted chat leaves nothing: no process, no file, no copy of the tool's. What fails is tried again at the next start.
/// One of more than 30 days goes by itself.
pub fn delete(ctx: &Ctx) -> Result<(), String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    const DAY: i64 = 24 * 3600 * 1000;
    let mut run = Run::start_in(ctx, &format!("{}/page-a", ctx.base), |p| {
        let dir = p.join("chat-log");
        std::fs::create_dir_all(&dir)?;
        for (id, title, days) in [(OLD, "old", 31), (YOUNG, "young", 29)] {
            let head = json!({"v": 1, "title": title, "used": now - days * DAY, "model": "sonnet", "session": id, "begun": true});
            std::fs::write(
                dir.join(format!("{id}.jsonl")),
                format!("{head}\n{{\"me\":\"{title}\"}}\n"),
            )?;
        }
        Ok(())
    })?;
    run.wait_for("the page", BOOT, |s| front_title(s, "fb-e2e page a"))?;
    open(&mut run)?;
    run.wait_for("both of before", WAIT, |s| {
        line(s, "old") == "31 d ago" && line(s, "young") == "29 d ago"
    })?;
    let home = run.profile().to_path_buf();
    let left = |id: &str| {
        let at = |a: &str, b: String| home.join(a).join(b).exists();
        (
            at("chat-log", format!("{id}.jsonl")),
            at("chat-log", format!("{id}.gone")),
            at("chats", id.to_string()),
        )
    };
    let purged = |id: &str| {
        let all = std::fs::read_to_string(home.join("stand-in").join("purged.txt"));
        let want = format!("--yes|{}", home.join("chats").join(id).display());
        all.unwrap_or_default()
            .lines()
            .filter(|l| *l == want)
            .count()
    };
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let t0 = Instant::now();
        while !done() {
            if t0.elapsed() > BOOT {
                return Err(format!("{what}: not in time"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    };
    let none = (false, false, false);
    run.cmd(json!({"do": "chat", "what": "sweep"}))?;
    let s = run.wait_for("the old one goes", WAIT, |s| row(s, "old").is_none())?;
    check(row(&s, "young").is_some(), "the young one stays", &s)?;
    wait("nothing of the old one", &|| {
        left(OLD) == none && purged(OLD) == 1
    })?;
    if left(YOUNG) != (true, false, false) || purged(YOUNG) != 0 {
        return Err("something of the young one went".into());
    }
    // One that works.
    say(&mut run, "hi")?;
    let first = pids(&mut run)?;
    say(&mut run, "wait")?;
    reads(&mut run, "Working on it.")?;
    let id = sure_drop(&mut run, "hi")?;
    gone(&run, first)?;
    wait("nothing of the working one", &|| {
        left(&id) == none && purged(&id) == 1
    })?;
    reads(&mut run, "What are you looking for?")?;
    // The tool cannot delete its copy: that is owed until it can.
    let stuck = home.join("stand-in").join("stuck");
    std::fs::write(&stuck, "").map_err(|e| e.to_string())?;
    say(&mut run, "hi")?;
    reads(&mut run, "Hello")?;
    let id = sure_drop(&mut run, "hi")?;
    wait("only the mark is left", &|| {
        left(&id) == (false, true, false)
    })?;
    run.quit()?;
    let profile = run.take_profile()?;
    drop(run);
    std::fs::remove_file(&stuck).map_err(|e| e.to_string())?;
    let mut run = Run::start_on(ctx, &format!("{}/page-a", ctx.base), &[], profile)?;
    let s = run.wait_for("the list again", BOOT, |s| row(s, "young").is_some())?;
    check(row(&s, "hi").is_none(), "the deleted one stays gone", &s)?;
    tool(&mut run)?;
    wait("what was owed", &|| left(&id) == none && purged(&id) == 1)?;
    // Another program holds a chat's file: it says so, takes a message, and the file loses nothing.
    let file = home.join("chat-log").join(format!("{YOUNG}.jsonl"));
    let before = std::fs::read(&file).map_err(|e| e.to_string())?;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .map_err(|e| format!("hold the file: {e}"))?;
    press(&mut run)?;
    go(&mut run, "young")?;
    reads(&mut run, "could not be read just now")?;
    say(&mut run, "hi")?;
    reads(&mut run, " again clean")?;
    drop(held);
    // No click: the app tries again by itself, and only then writes.
    let l = reads(&mut run, "young")?;
    if l.contains("could not be read") || !l.contains(" again clean") {
        return Err(format!("the messages of before and the new ones: {l:?}"));
    }
    let head = before.split(|b| *b == b'\n').nth(1).unwrap_or_default();
    wait("both in the file", &|| {
        let all = std::fs::read(&file).unwrap_or_default();
        let has = |w: &[u8]| all.windows(w.len()).any(|x| x == w);
        !head.is_empty() && has(head) && has(b" again clean")
    })?;
    run.quit()
}
