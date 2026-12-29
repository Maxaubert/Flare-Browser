//! The chat beside the page (docs/chat-plan.md step 2). The tool is a stand-in in Node, never the real one.
//!
//! - `chat-panel`: the button opens it beside the page, which gives it room; a message is answered; a question waits for
//!   the person, and a yes that comes at once is not taken; the suggestions cover it and it comes back.
//! - `chat-walls`: its page goes nowhere, reaches nothing, opens nothing, and an extension with every right never gets
//!   into it, while the same extension is in the web page.
//! - `chat-ends`: a new chat and the quit end the tool and what it started; the same chat goes on after the tool died.
//! - `chat-quick`: the quick bar and the localhost button write to the chat, never to a terminal; its cards.
//! - `chat-quick-more`: Claude's own card, a message behind a running turn, a picked button.
//! - `chat-errors`: the localhost button.
//! - `chat-agy`: Antigravity's own stand-in: its answers, questions, a stop and its delete.
//! - `chat-attach`: the "/" menu, a picture and a file with a message, cards with a page's picture, for two tools.
//! - `chat-codex`: Codex's own stand-in: a switch of tool in the middle of a chat, and back.
//! - `chat-hangs`: a tool that ended while its pipe is held open, and one that does not stop: both chats go on.
//! - `chat-secret`: a secret answer reaches the tool, and is in no file of the profile.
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
// What comes during the slow turn waits for its end, as in the real tool.
let later = null, deaf = false;
const line = (l) => {
  if (later) return later.push(l);
  const m = JSON.parse(l);
  if (deaf) return;
  if (m.type === 'control_request' && m.request.subtype === 'interrupt') return end('error_during_execution');
  if (m.type === 'control_request' && m.request.subtype === 'initialize') return say({ type: 'control_response', response: { subtype: 'success', request_id: m.request_id, response: { commands: [{ name: 'fix-it', description: 'Fixes it', argumentHint: '[what]' }, { name: 'other', description: 'Something else', argumentHint: '' }] } } });
  if (m.type === 'control_response') {
    const r = m.response.response;
    const a = Object.values((r.updatedInput || {}).answers || {})[0];
    text(a ? `You chose ${a}.` : r.behavior === 'allow' ? 'You said yes.' : 'You said no.');
    return end();
  }
  if (m.type !== 'user') return;
  const all = m.message.content, parts = Array.isArray(all) ? all : [{ type: 'text', text: all }];
  const t = parts.filter((p) => p.type === 'text').map((p) => p.text).join('');
  say({ type: 'system', subtype: 'init', session_id: 's', model: 'stand-in' });
  say({ ...m, isReplay: true });
  if (t === 'die') process.exit(3);
  if (parts.length > 1 || parts[0].type === 'image') {
    text(`Saw ${parts.map((p) => (p.type === 'image' ? `${p.source.media_type} ${Buffer.from(p.source.data, 'base64').length}` : 'words')).join(', ')}.`);
    return end();
  }
  if (t.startsWith('/')) { text(`Ran ${t}.`); return end(); }
  const file = /Files that I attached:\n- (.*)/.exec(t);
  if (file) { text(`Read ${require('path').basename(file[1])}: ${fs.readFileSync(file[1].trim(), 'utf8')}.`); return end(); }
  if (t.startsWith('cards ')) { text(`Two:\n![Soundwell](${t.split(/\s/)[1]}) 100,-\n![Gone](https://nowhere.invalid/x)`); return end(); }
  if (t === 'slow') {
    // It ends when the test says so; the test speaks as this chat's helper meanwhile.
    fs.writeFileSync(here('term'), process.env.FB_TERM_ID || '');
    const look = setInterval(() => {
      if (!fs.existsSync(here('go'))) return;
      clearInterval(look);
      fs.unlinkSync(here('go'));
      text('The slow answer.');
      end();
      const all = later;
      later = null;
      all.forEach(line);
    }, 50);
    later = [];
    return;
  }
  if (t.includes('Picture of the element: ')) {
    text(`Seen ${fs.existsSync(t.split('Picture of the element: ')[1].trim()) ? 'with' : 'without'} its picture.`);
    return end();
  }
  if (t === 'wait') return text('Working on it.');
  if (t === 'deaf') { deaf = true; return text('I hear nothing.'); }
  if (t === 'orphan') {
    // It ends, and what it started holds its pipes open. Detached: Node ends the others with itself.
    spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { detached: true, windowsHide: true, stdio: ['ignore', 'inherit', 'inherit'] });
    text('I left one running.');
    return setTimeout(() => process.exit(3), 300);
  }
  if (t === 'ask') return say({ type: 'control_request', request_id: 'q1', request: { subtype: 'can_use_tool', tool_name: 'Bash', input: { command: 'del x', description: 'Tidy up' }, permission_suggestions: [] } });
  if (t === 'choose') return say({ type: 'control_request', request_id: 'q2', request: { subtype: 'can_use_tool', tool_name: 'AskUserQuestion', input: { questions: [{ question: 'Which one?', header: 'Pick', multiSelect: false, options: [{ label: 'Red', description: 'the first' }, { label: 'Blue', description: '' }] }] } } });
  if (t.includes('BEGIN PAGE CONTENT')) { text('I saw the errors.'); return end(); }
  text(`**Hello** <img src=x> from ${kid.pid} ${has('--resume') ? 'again' : 'new'} ${process.env.CLAUDE_CODE_SESSION_ID ? 'LEAK' : 'clean'} ${has('--strict-mcp-config') ? 'strict' : 'open'} ${t.includes('<chat_history>') ? 'told' : 'untold'} [link](https://example.com/)`);
  end();
};
require('readline').createInterface({ input: process.stdin }).on('line', line).on('close', () => process.exit(0));
"#;

/// Speaks as `codex app-server` does. A turn is one answer that says what the message had with it; "ask" asks for a
/// command, "wait" works on until it is stopped. With a file `out` nobody is signed in.
const CODEX: &str = r#"
const fs = require('fs'), here = (f) => require('path').join(__dirname, f);
const put = (m) => process.stdout.write(JSON.stringify(m) + '\n');
const tell = (method, params) => put({ method, params: { threadId: thread, ...params } });
let thread = '', turn = 0, asked = null;
const end = (status) => tell('turn/completed', { turn: { id: 'u' + turn, status } });
const text = (t) => {
  const id = 'a' + Math.random();
  tell('item/started', { item: { type: 'agentMessage', id, text: '' } });
  tell('item/agentMessage/delta', { itemId: id, delta: t });
  tell('item/completed', { item: { type: 'agentMessage', id, text: t } });
};
const did = {
  initialize: () => ({}),
  'account/read': () => ({ account: fs.existsSync(here('out')) ? null : { type: 'chatgpt' }, requiresOpenaiAuth: true }),
  'thread/start': (p) => ({ thread: { id: (thread = require('crypto').randomUUID()) }, model: p.model || 'its own' }),
  'thread/resume': (p) => ({ thread: { id: (thread = p.threadId) }, model: p.model || 'its own' }),
  'skills/list': () => ({ data: [{ skills: [{ name: 'pdf:read', description: 'Reads one', enabled: true }, { name: 'off', description: 'Not on', enabled: false }] }] }),
  'thread/list': (p) => ({ data: fs.existsSync(here('deleted.txt')) ? [] : [{ id: 'one', cwd: p.cwd }] }),
  'thread/delete': (p) => { fs.appendFileSync(here('deleted.txt'), p.threadId + '\n'); return {}; },
  'turn/interrupt': () => { setTimeout(() => end('interrupted'), 0); return {}; },
  'turn/start': (p) => {
    const all = p.input[0].text, words = all.split('\n\n<browser_note>')[0].split("The person's new message:\n\n").pop();
    turn++;
    setTimeout(() => {
      tell('turn/started', { turn: { id: 'u' + turn } });
      tell('item/started', { item: { type: 'userMessage', id: 'm' + turn, clientId: p.clientUserMessageId } });
      const pic = p.input.find((i) => i.type === 'localImage');
      if (pic) { text(`Codex saw ${fs.readFileSync(pic.path).length}.`); return end('completed'); }
      if (words.startsWith('$')) { text(`Codex used ${words}.`); return end('completed'); }
      if (words === 'wait') return text('Codex works on it.');
      if (words === 'secret') return put({ id: (asked = 0), method: 'item/tool/requestUserInput', params: { threadId: thread, turnId: 'u' + turn, itemId: 'k1', questions: [{ id: 'k', header: 'Key', question: 'What is the key?', isOther: false, isSecret: true, options: null }] } });
      if (words === 'ask') return put({ id: (asked = 0), method: 'item/commandExecution/requestApproval', params: { threadId: thread, turnId: 'u' + turn, itemId: 'c1', command: 'del y', cwd: 'C:\\x', reason: 'To tidy up' } });
      const told = all.includes('<chat_history>') && all.includes('Hello');
      text(`Codex answers ${words} with ${p.model || 'no model'}, ${told ? 'told' : 'untold'}, ${all.includes('<browser_note>') ? 'page' : 'no page'}, from ${process.pid} clean`);
      end('completed');
    }, 0);
    return { turn: { id: 'u' + turn } };
  },
};
require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
  const m = JSON.parse(l);
  if (m.id === asked && m.result && m.result.answers) { asked = null; text(`Codex got ${m.result.answers.k.answers[0].length} letters.`); return end('completed'); }
  if (m.id === asked && m.result) { asked = null; text(`Codex heard ${m.result.decision}.`); return end('completed'); }
  if (m.id !== undefined && did[m.method]) put({ id: m.id, result: did[m.method](m.params) });
}).on('close', () => process.exit(0));
"#;

/// Speaks as `agy acp` does (1.6.4), and cleans up as `agy conversations clean` does.
const AGY: &str = r#"
const fs = require('fs'), here = (f) => require('path').join(__dirname, f);
if (process.argv[2] === 'conversations') { fs.writeFileSync(here('cleaned.txt'), process.argv.slice(3).join(' ')); process.exit(0); }
const put = (m) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
const tell = (update) => put({ method: 'session/update', params: { sessionId: session, update } });
const text = (t) => tell({ sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: t }, messageId: 'm' + n });
let session = '', n = 0, model = 'no model', open = null, kid = '';
const end = (stopReason) => { const id = open; open = null; put({ id, result: { stopReason } }); };
const up = (p) => {
  const s = p.mcpServers[0], own = p._meta.antigravity;
  const leak = Object.keys(process.env).some((k) => k.includes('HELPER_TOKEN'));
  kid = `${s.env.some((e) => e.name.includes('HELPER_TOKEN')) ? 'tools' : 'no tools'} ${leak ? 'LEAK' : 'clean'} ${own.systemPrompt.append.length > 100 ? 'taught' : 'untaught'}`;
  return { sessionId: session, models: { currentModelId: 'its own' } };
};
const did = {
  initialize: () => ({ protocolVersion: 1 }),
  'session/new': (p) => { session = require('crypto').randomUUID(); fs.writeFileSync(here('session.txt'), session); fs.writeFileSync(here('folder.txt'), p.cwd); return up(p); },
  'session/resume': (p) => { session = p.sessionId; return up(p); },
  'session/set_model': (p) => { model = p.modelId; return {}; },
  'session/list': (p) => ({ sessions: [{ sessionId: fs.readFileSync(here('session.txt'), 'utf8'), cwd: p.cwd }, { sessionId: '11111111-1111-4111-8111-111111111111', cwd: 'C:\\other' }] }),
};
const call = { toolCallId: 'c1', name: 'run_command', args: { CommandLine: 'del z', toolSummary: 'To tidy up' } };
require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
  const m = JSON.parse(l);
  if (m.method === 'session/cancel') { setTimeout(() => open !== null && end('cancelled'), 0); return; }
  if (m.method === 'session/prompt') {
    const all = m.params.prompt[0].text, words = all.split('\n\n<browser_note>')[0].split("The person's new message:\n\n").pop();
    open = m.id; n++;
    if (words === 'wait') return text('Antigravity works on it.');
    if (words === 'ask') { tell({ sessionUpdate: 'tool_call', status: 'in_progress', ...call }); return put({ id: '1', method: 'session/request_permission', params: { sessionId: session, toolCall: call, options: [{ optionId: 'allow', kind: 'allow_once' }, { optionId: 'deny', kind: 'reject_once' }] } }); }
    if (words === 'choose') return put({ id: '2', method: 'elicitation/create', params: { sessionId: session, mode: 'form', requestedSchema: { type: 'object', properties: { q1: { type: 'string', title: 'Which one?', oneOf: [{ const: '1', title: 'Red' }, { const: '2', title: 'Blue' }] }, q1_other: { type: 'string', title: 'Other' } } } } });
    const told = all.includes('<chat_history>') && all.includes('Hello');
    text(`Antigravity answers ${words} with ${model}, ${told ? 'told' : 'untold'}, ${all.includes('<browser_note>') ? 'page' : 'no page'}, ${kid}, from ${process.pid} clean`);
    return end('end_turn');
  }
  if (m.id === '1' && m.result) { text(`Antigravity heard ${m.result.outcome.optionId}.`); return end('end_turn'); }
  if (m.id === '2' && m.result) { text(`You picked ${JSON.stringify(m.result.content)}.`); return end('end_turn'); }
  if (m.method === 'session/new' && fs.existsSync(here('out'))) return put({ id: m.id, error: { code: -32000, message: 'Authentication required' } });
  if (did[m.method]) put({ id: m.id, result: did[m.method](m.params) });
}).on('close', () => process.exit(0));
"#;

/// The stand-in's program, in the run's own folder.
fn tool(run: &mut Run) -> Result<(), String> {
    stand_in(run, "tool", TOOL)
}

fn stand_in(run: &mut Run, name: &str, program: &str) -> Result<(), String> {
    let dir = run.profile().join("stand-in");
    let cmd = dir.join(format!("{name}.cmd"));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(format!("{name}.js")), program))
        .and_then(|()| std::fs::write(&cmd, format!("@node \"%~dp0{name}.js\" %*\r\n")))
        .map_err(|e| format!("the stand-in: {e}"))?;
    run.cmd(json!({"do": "chat", "what": name, "path": cmd.to_string_lossy()}))?;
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

/// The chat's name, on top of the page.
fn named(run: &mut Run, name: &str) -> Result<(), String> {
    let v = js(run, "document.getElementById('head').textContent")?;
    if v == name {
        return Ok(());
    }
    Err(format!("the chat is called {v}, not {name:?}"))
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
    named(&mut run, "New chat")?;
    say(&mut run, "hi")?;
    reads(&mut run, " new clean")?;
    named(&mut run, "hi")?;
    let third = pids(&mut run)?;
    say(&mut run, "wait")?;
    reads(&mut run, "Working on it.")?;
    // `quit` fails when anything is left.
    run.quit()?;
    gone(&run, second)?;
    gone(&run, third)
}

pub fn hangs(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open(&mut run)?;
    let over = |s: &Value| s["chat"]["running"].is_null() && s["chat"]["state"] == "Idle";
    say(&mut run, "orphan")?;
    reads(&mut run, "I left one running.")?;
    run.wait_for("the end of a tool whose pipe is held open", WAIT, over)?;
    say(&mut run, "deaf")?;
    reads(&mut run, "I hear nothing.")?;
    let t0 = Instant::now();
    js(&mut run, "document.getElementById('send').click()")?;
    run.wait_for("the end of a tool that does not stop", WAIT, over)?;
    println!("  ended {:.1} s after the stop", t0.elapsed().as_secs_f32());
    reads(&mut run, "It did not stop in time")?;
    say(&mut run, "hi")?;
    reads(&mut run, " again clean")?;
    // `quit` fails when anything is left.
    run.quit()
}

pub fn secret(ctx: &Ctx) -> Result<(), String> {
    const KEY: &str = "hunter2-7f3a91";
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    stand_in(&mut run, "codex", CODEX)?;
    open(&mut run)?;
    pick(&mut run, "codex", "GPT")?;
    say(&mut run, "secret")?;
    reads(&mut run, "What is the key?")?;
    std::thread::sleep(Duration::from_millis(900));
    let kind = js(
        &mut run,
        &format!(
            "(() => {{ const f = document.querySelector('.own'); f.value = '{KEY}'; \
             f.dispatchEvent(new Event('input')); return f.type; }})()"
        ),
    )?;
    if kind != "password" {
        return Err(format!("the field shows what is typed: {kind}"));
    }
    if click(&mut run, "Answer")? != true {
        return Err("no Answer button to click".into());
    }
    let l = reads(&mut run, &format!("Codex got {} letters.", KEY.len()))?;
    if !l.contains("Answered") || l.contains(KEY) {
        return Err(format!("the answer in the chat: {l:?}"));
    }
    // The next tool is told of the chat.
    pick(&mut run, "claude", "Sonnet")?;
    say(&mut run, "hi")?;
    reads(&mut run, " told ")?;
    run.quit()?;
    let (mut files, mut dirs) = (0, vec![run.profile().to_path_buf()]);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if let Ok(b) = std::fs::read(&p) {
                files += 1;
                let wide: Vec<u8> = KEY.encode_utf16().flat_map(u16::to_le_bytes).collect();
                if [KEY.as_bytes(), &wide]
                    .iter()
                    .any(|k| b.windows(k.len()).any(|w| w == *k))
                {
                    return Err(format!("the secret is in {}", p.display()));
                }
            }
        }
    }
    println!("  not in any of {files} files");
    Ok(())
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
/// Types `text` into the quick bar and sends it.
fn quick(ctx: &Ctx, run: &mut Run, text: &str) -> Result<(), String> {
    run.wait_for("no bar", WAIT, |s| s["quick"]["state"] == "closed")?;
    crate::quick::open_bar(ctx, run, "chat-quick-bar")?;
    // Nothing: what the bar kept.
    if !text.is_empty() {
        run.cmd(json!({"do": "type-here", "text": text}))?;
    }
    run.cmd(json!({"do": "press", "key": "enter"})).map(|_| ())
}

fn card(run: &mut Run, title: &str) -> Result<Value, String> {
    run.wait_for(&format!("the card {title:?}"), WAIT, |s| {
        s["card"]["shown"] == true
            && s["quick"]["card"]["title"]
                .as_str()
                .is_some_and(|t| t.starts_with(title))
    })
}

fn no_card(run: &mut Run) -> Result<Value, String> {
    run.wait_for("no card", WAIT, |s| s["card"]["shown"] != true)
}

/// Picks the first model of `agent` in the chat's own list; the list's names.
fn pick(run: &mut Run, agent: &str, model: &str) -> Result<Value, String> {
    js(run, "document.getElementById('model').click(); 1")?;
    // The list may come a moment after the page.
    let until = std::time::Instant::now() + WAIT;
    while js(run, "document.querySelectorAll('#menu button').length")? == 0
        && std::time::Instant::now() < until
    {
        std::thread::sleep(Duration::from_millis(200));
    }
    let all = js(
        run,
        &format!(
            "(() => {{ const all = [...document.querySelectorAll('#menu button')]; const names = all.map((b) => b.innerText.trim()); \
             const b = all.find((b) => b.innerText.includes({model:?})); if (b) b.click(); return names; }})()"
        ),
    )?;
    run.wait_for(&format!("{agent} is picked (of {all})"), WAIT, |s| {
        s["chat"]["agent"] == agent
    })?;
    Ok(all)
}

pub fn codex(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    stand_in(&mut run, "codex", CODEX)?;
    open(&mut run)?;
    say(&mut run, "hi")?;
    let l = reads(&mut run, "Hello")?;
    if !l.contains(" untold ") {
        return Err(format!("a new chat has nothing to be told: {l:?}"));
    }
    let claude = pids(&mut run)?;
    // The other tool, in the same chat: it is told what was said, and about the page; the first one is gone.
    let all = pick(&mut run, "codex", "GPT")?;
    println!("  the list: {all}");
    say(&mut run, "one")?;
    let l = reads(&mut run, "Codex answers one")?;
    if !l.contains("Codex goes on from here") || !l.contains(", told, page,") {
        return Err(format!("the switch: {l:?}"));
    }
    if l.contains("chat_history") || l.contains("browser_note") {
        return Err(format!("the copy or the note shows: {l:?}"));
    }
    gone(&run, claude)?;
    if ctx.shots.is_some() || std::env::var_os("FB_E2E_SHOT_DIR").is_some() {
        let path = shots_dir(ctx, &run)?.join("chat-codex.png");
        run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    }
    say(&mut run, "two")?;
    let l = reads(&mut run, "Codex answers two")?;
    if !l[l.find("Codex answers two").unwrap_or(0)..].contains(", untold, page,") {
        return Err(format!("it is told once: {l:?}"));
    }
    // Its question, and a stop.
    say(&mut run, "ask")?;
    let l = reads(&mut run, "del y")?;
    if !l.contains("Codex asks to use") || !l.contains("To tidy up") {
        return Err(format!("the question: {l:?}"));
    }
    std::thread::sleep(Duration::from_millis(900));
    if click(&mut run, "Allow")? != true {
        return Err("no Allow button to click".into());
    }
    reads(&mut run, "Codex heard accept.")?;
    say(&mut run, "wait")?;
    reads(&mut run, "Codex works on it.")?;
    js(&mut run, "document.getElementById('send').click()")?;
    reads(&mut run, "Stopped")?;
    // The quick bar goes to the chat with Codex too, with a card, as the panel is closed.
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    run.wait_for("the panel closed", WAIT, |s| s["chat"]["phase"] == "Hidden")?;
    quick(ctx, &mut run, "three")?;
    let s = card(&mut run, "Codex")?;
    println!("  its card: {}", s["quick"]["card"]["title"]);
    press(&mut run)?;
    let l = reads(&mut run, "Codex answers three")?;
    if !l[l.find("Codex answers three").unwrap_or(0)..].contains(", untold, page,") {
        return Err(format!("the stop made it forget: {l:?}"));
    }
    // And back: a new session of the first one, told all of it.
    pick(&mut run, "claude", "Sonnet")?;
    say(&mut run, "hello again")?;
    let l = reads(&mut run, "Claude goes on from here")?;
    let l = if l.contains(" told ") {
        l
    } else {
        reads(&mut run, " told ")?
    };
    if !l.contains(" new clean open told ") {
        return Err(format!("the way back: {l:?}"));
    }
    // Deleted: neither tool keeps a copy.
    sure_drop(&mut run, "hi")?;
    let dir = run.profile().join("stand-in");
    let t0 = Instant::now();
    while !(dir.join("deleted.txt").exists() && dir.join("purged.txt").exists()) {
        if t0.elapsed() > BOOT {
            return Err("a tool still has its copy".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Nobody signed in: the chat says what to do.
    std::fs::write(dir.join("out"), "").map_err(|e| e.to_string())?;
    pick(&mut run, "codex", "GPT")?;
    say(&mut run, "four")?;
    reads(&mut run, "codex login")?;
    run.quit()
}

pub fn agy(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    stand_in(&mut run, "agy", AGY)?;
    tool(&mut run)?;
    open(&mut run)?;
    say(&mut run, "hi")?;
    reads(&mut run, "Hello")?;
    let all = pick(&mut run, "agy", "Gemini")?;
    println!("  the list: {all}");
    say(&mut run, "one")?;
    let l = reads(&mut run, "Antigravity answers one")?;
    // It has the browser's tools, and what it runs in a shell does not get their token.
    if !l.contains("Antigravity goes on from here")
        || !l.contains(" with gemini-")
        || !l.contains(", told, page, tools clean taught,")
    {
        return Err(format!("the switch: {l:?}"));
    }
    if ctx.shots.is_some() || std::env::var_os("FB_E2E_SHOT_DIR").is_some() {
        let path = shots_dir(ctx, &run)?.join("chat-agy.png");
        run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    }
    say(&mut run, "ask")?;
    let l = reads(&mut run, "del z")?;
    if !l.contains("Antigravity asks to use") || !l.contains("To tidy up") {
        return Err(format!("the question: {l:?}"));
    }
    std::thread::sleep(Duration::from_millis(900));
    if click(&mut run, "Allow")? != true {
        return Err("no Allow button to click".into());
    }
    reads(&mut run, "Antigravity heard allow.")?;
    say(&mut run, "choose")?;
    reads(&mut run, "Which one?")?;
    std::thread::sleep(Duration::from_millis(900));
    if click(&mut run, "Blue")? != true {
        return Err("no Blue button to click".into());
    }
    if click(&mut run, "Answer")? != true {
        return Err("no Answer button to click".into());
    }
    let l = reads(&mut run, "You picked")?;
    if !l.contains(r#"You picked {"q1":"2"}"#) {
        return Err(format!("the pick: {l:?}"));
    }
    say(&mut run, "wait")?;
    reads(&mut run, "Antigravity works on it.")?;
    js(&mut run, "document.getElementById('send').click()")?;
    reads(&mut run, "Stopped")?;
    // The quick bar goes to the chat, not to the terminal.
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    run.wait_for("the panel closed", WAIT, |s| s["chat"]["phase"] == "Hidden")?;
    quick(ctx, &mut run, "three")?;
    let s = card(&mut run, "Antigravity")?;
    check(
        s["term"]["made"] == false,
        "no terminal was made for it",
        &s,
    )?;
    press(&mut run)?;
    let l = reads(&mut run, "Antigravity answers three")?;
    if !l[l.find("Antigravity answers three").unwrap_or(0)..].contains(", untold, page,") {
        return Err(format!("the stop made it forget: {l:?}"));
    }
    // Deleted: its own session, by its id, and no other.
    sure_drop(&mut run, "hi")?;
    let dir = run.profile().join("stand-in");
    let t0 = Instant::now();
    let cleaned = loop {
        match std::fs::read_to_string(dir.join("cleaned.txt")) {
            Ok(t) if !t.is_empty() => break t,
            _ if t0.elapsed() > BOOT => return Err("Antigravity still has its copy".into()),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let id = std::fs::read_to_string(dir.join("session.txt")).map_err(|e| e.to_string())?;
    if cleaned != format!("clean --yes {id}") {
        return Err(format!("it was told {cleaned:?}, its session is {id}"));
    }
    std::fs::write(dir.join("out"), "").map_err(|e| e.to_string())?;
    pick(&mut run, "agy", "Gemini")?;
    say(&mut run, "four")?;
    reads(&mut run, "agy login")?;
    run.quit()
}

fn act(run: &mut Run, what: &str, n: usize) -> Result<Value, String> {
    // A click this soon after the card came may be meant for the one before it.
    std::thread::sleep(Duration::from_millis(600));
    run.cmd(json!({"do": "card-press", "what": what, "n": n}))
}

/// The quick bar writes to the chat with the panel closed: the answer, a question with options, a permission and a failure
/// come as cards, and "Open chat" shows the chat. A second message goes on in the same chat; with the panel open there is
/// no card; and no terminal ever starts.
pub fn quick_bar(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    tool(&mut run)?;
    run.cmd(json!({"do": "chat", "what": "switch"}))?;
    quick(ctx, &mut run, "hi")?;
    let s = card(&mut run, "Hello")?;
    check(
        s["quick"]["card"]["action"] == "Open chat"
            && s["chat"]["open"].is_null()
            && s["term"]["made"] == false
            && line(&s, "hi").starts_with("Done"),
        "the answer's card, with the panel closed and no terminal",
        &s,
    )?;
    act(&mut run, "act", 0)?;
    run.wait_for("the chat", BOOT, |s| live(s) && s["card"]["shown"] != true)?;
    reads(&mut run, " new clean")?;
    // On the screen it needs no card, and what is typed in the panel stays there.
    js(
        &mut run,
        "(() => { const f = document.getElementById('in'); f.value = 'a thought'; f.dispatchEvent(new Event('input')); })()",
    )?;
    std::thread::sleep(Duration::from_millis(600));
    quick(ctx, &mut run, "choose")?;
    reads(&mut run, "Which one?")?;
    let s = run.state().ok_or("no state")?;
    check(
        s["card"]["shown"] != true && s["chat"]["list"]["rows"].as_array().map(Vec::len) == Some(1),
        "the same chat, and no card for what is on the screen",
        &s,
    )?;
    js(
        &mut run,
        "document.querySelectorAll('.opt')[1].click(); [...document.querySelectorAll('.btn')].find((b) => b.textContent === 'Answer').click()",
    )?;
    reads(&mut run, "You chose Blue.")?;
    if js(&mut run, "document.getElementById('in').value")? != "a thought" {
        return Err("the quick message took what was typed in the panel".into());
    }
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    // A question on its card, answered there.
    quick(ctx, &mut run, "choose")?;
    let s = card(&mut run, "Which one?")?;
    check(
        s["quick"]["card"]["questions"][0]["options"][1]["label"] == "Blue",
        "its options",
        &s,
    )?;
    act(&mut run, "pick", 1)?;
    card(&mut run, "You chose Red.")?;
    act(&mut run, "close", 0)?;
    // An answer of the person's own.
    quick(ctx, &mut run, "choose")?;
    card(&mut run, "Which one?")?;
    act(&mut run, "other", 0)?;
    run.cmd(json!({"do": "card-press", "what": "other-text", "text": "Green"}))?;
    card(&mut run, "You chose Green.")?;
    act(&mut run, "close", 0)?;
    no_card(&mut run)?;
    // A permission is given in the chat only. Until then the chat takes no quick message, and the bar keeps it.
    quick(ctx, &mut run, "ask")?;
    let s = card(&mut run, "Claude asks: Run a command?")?;
    check(
        s["quick"]["card"]["verdict"] == "del x" && s["quick"]["card"]["action"] == "Open chat",
        "what it wants, and one button",
        &s,
    )?;
    quick(ctx, &mut run, "hi")?;
    card(&mut run, "Claude asked you something first")?;
    run.wait_for("no bar", WAIT, |s| s["quick"]["state"] == "closed")?;
    act(&mut run, "act", 0)?;
    run.wait_for("the chat", BOOT, |s| live(s) && s["card"]["shown"] != true)?;
    reads(&mut run, "Run a command?")?;
    // The same with the chat on the screen: the card stays until the question is answered.
    quick(ctx, &mut run, "")?;
    card(&mut run, "Claude asked you something first")?;
    std::thread::sleep(Duration::from_millis(1500));
    card(&mut run, "Claude asked you something first")?;
    if click(&mut run, "Allow")? != true {
        return Err("no Allow button".into());
    }
    reads(&mut run, "You said yes.")?;
    no_card(&mut run)?;
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    let s = crate::quick::open_bar(ctx, &mut run, "chat-quick-kept")?;
    check(s["quick"]["text"] == "hi", "the bar kept the text", &s)?;
    run.cmd(json!({"do": "type-here", "text": ""}))?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    // The tool dies.
    quick(ctx, &mut run, "die")?;
    let s = card(&mut run, "That did not work")?;
    check(
        s["term"]["made"] == false && s["chat"]["list"]["rows"].as_array().map(Vec::len) == Some(1),
        "still one chat and no terminal",
        &s,
    )?;
    // A deleted chat takes its card along.
    let id = row(&s, "hi").ok_or("no row")?["id"].clone();
    let cmd = json!({"do": "chat", "what": "drop", "path": id});
    run.cmd(cmd.clone())?;
    std::thread::sleep(Duration::from_millis(500));
    run.cmd(cmd)?;
    no_card(&mut run)?;
    run.quit()
}

/// A card Claude makes itself replaces the one of its answer; a quick message behind a running turn gets a card of its
/// own; a picked part of the page goes along with its picture.
pub fn quick_more(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/pick", ctx.base))?;
    run.wait_for("the page", BOOT, |s| {
        s["tabs"][0]["title"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    })?;
    tool(&mut run)?;
    let dir = run.profile().join("stand-in");
    run.cmd(json!({"do": "chat", "what": "switch"}))?;
    quick(ctx, &mut run, "slow")?;
    let term = until("the chat's number", || {
        std::fs::read_to_string(dir.join("term"))
            .ok()?
            .parse::<u64>()
            .ok()
    })?;
    let page = crate::private::ask(&mut run, "page", json!({"term": term, "turn": "start"}))?;
    if page["result"]["quick"] != "chat" {
        return Err(format!("the turn's note asks for a card: {page}"));
    }
    crate::private::ask(
        &mut run,
        "card",
        json!({"term": term, "mood": "excited", "title": "Its own card", "verdict": "Short.", "body": "Long."}),
    )?;
    let s = card(&mut run, "Its own card")?;
    check(
        s["quick"]["card"]["action"] == "Open chat" && s["quick"]["card"]["body"].is_null(),
        "one button, and all of it in the chat",
        &s,
    )?;
    // Behind the running turn.
    quick(ctx, &mut run, "hi")?;
    std::fs::write(dir.join("go"), "").map_err(|e| e.to_string())?;
    // The first answer has no second card; the second message's answer has its own, in the first one's place.
    let had = s["quick"]["cards"].as_u64().unwrap_or(0);
    let s = card(&mut run, "Hello")?;
    check(
        had > 0 && s["quick"]["cards"] == had + 1,
        "one more card, not two",
        &s,
    )?;
    act(&mut run, "close", 0)?;
    no_card(&mut run)?;
    // A picked button.
    run.wait_for("no bar", WAIT, |s| s["quick"]["state"] == "closed")?;
    crate::quick::open_bar(ctx, &mut run, "chat-quick-pick")?;
    run.cmd(json!({"do": "type-here", "text": "is this good?"}))?;
    // The engine may be too late with the page's picture: the bar comes back and says "Try again".
    let mut still = false;
    for _ in 0..4 {
        run.cmd(json!({"do": "chord", "key": "alt+p"}))?;
        run.wait_for("the pick", WAIT, |s| {
            s["quick"]["attach"]["ready"] == true || s["quick"]["attach"]["note"] != ""
        })?;
        std::thread::sleep(Duration::from_secs(2));
        still = run
            .state()
            .is_some_and(|s| s["quick"]["attach"]["ready"] == true);
        if still {
            break;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    if !still {
        return Err("the page never stood still for the pick".into());
    }
    let at = run.script(
        false,
        "(() => { const r = document.getElementById('buy').getBoundingClientRect(); \
         return [(r.left + r.width / 2) / innerWidth, (r.top + r.height / 2) / innerHeight]; })()",
    )?;
    let share = |i: usize| (at[i].as_f64().unwrap_or(0.0) * 1000.0).round() as u64;
    let at = json!({"do": "pick-at", "x": share(0), "y": share(1)});
    run.cmd(at.clone())?;
    run.wait_for("the outline", WAIT, |s| {
        s["quick"]["attach"]["label"] == "button \"Buy now\""
    })?;
    let mut click = at;
    click["click"] = json!(true);
    run.cmd(click)?;
    run.wait_for("the button on the chip", WAIT, |s| {
        s["quick"]["attach"]["list"][0]["picture"].is_string()
    })?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = card(&mut run, "Seen with its picture.")?;
    check(s["term"]["made"] == false, "no terminal", &s)?;
    act(&mut run, "act", 0)?;
    run.wait_for("the chat", BOOT, live)?;
    let l = reads(&mut run, "With it: button")?;
    if l.contains("Selector") || !l.contains("is this good?") {
        return Err(format!(
            "the bubble has the person's words and the button's name: {l:?}"
        ));
    }
    run.quit()
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> Result<T, String> {
    let from = std::time::Instant::now();
    while from.elapsed() < WAIT {
        if let Some(t) = f() {
            return Ok(t);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("not in time: {what}"))
}

/// Pastes a file into the chat's field, and waits until it can be sent. `make` is a script's value for a `File`.
fn paste(run: &mut Run, make: &str) -> Result<(), String> {
    js(
        run,
        &format!(
            "(() => {{ const d = new DataTransfer(); d.items.add({make}); \
             document.getElementById('in').dispatchEvent(new ClipboardEvent('paste', \
             {{ clipboardData: d, bubbles: true, cancelable: true }})); return 1; }})()"
        ),
    )?;
    until("the file is in the field", || {
        let v = js(
            run,
            "!document.querySelector('#files .off') ? '' : document.getElementById('send').disabled ? 'waits' : 'ready'",
        );
        (v.ok()? == "ready").then_some(())
    })
}

/// A drawn picture of a few bytes, as a `File`; what it holds is its own length's.
const PICTURE: &str = "(() => { const c = document.createElement('canvas'); c.width = c.height = 90; \
c.getContext('2d').fillRect(0, 0, 40, 40); const b = atob(c.toDataURL().split(',')[1]); \
const f = new File([Uint8Array.from(b, (x) => x.charCodeAt(0))], 'one.png', { type: 'image/png' }); \
window.size = f.size; return f; })()";

pub fn attach(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/cards", "fb-e2e shop")?;
    stand_in(&mut run, "codex", CODEX)?;
    open(&mut run)?;
    // "/" shows what the tool has; Enter takes the first that fits.
    let slash = |run: &mut Run, typed: &str, want: &str| {
        js(
            run,
            &format!(
                "(() => {{ const f = document.getElementById('in'); f.focus(); f.value = {}; f.setSelectionRange(9, 9); \
                 f.dispatchEvent(new Event('input')); return 1; }})()",
                json!(typed)
            ),
        )?;
        until(&format!("{want} in the menu"), || {
            let v = js(run, "document.getElementById('cmds').innerText").ok()?;
            v.as_str()?.contains(want).then_some(())
        })?;
        js(
            run,
            "(() => { const f = document.getElementById('in'); f.dispatchEvent(new KeyboardEvent('keydown', \
             { key: 'Enter', bubbles: true, cancelable: true })); return f.value; })()",
        )
    };
    let v = slash(&mut run, "/fi", "fix-it")?;
    if v != "/fix-it " {
        return Err(format!("Enter took {v}"));
    }
    say(&mut run, "/fix-it now")?;
    reads(&mut run, "Ran /fix-it now.")?;
    // A picture goes before the words, whole.
    paste(&mut run, PICTURE)?;
    let size = js(&mut run, "window.size")?;
    say(&mut run, "What is it?")?;
    reads(&mut run, &format!("Saw image/png {size}, words."))?;
    let v = js(&mut run, "document.querySelectorAll('.things img').length")?;
    if v != 1 {
        return Err(format!("the message shows {v} pictures"));
    }
    // A file goes as a path that the tool can read, under a name that is no instruction.
    paste(&mut run, "new File(['its words'], 'CLAUDE.md')")?;
    say(&mut run, "")?;
    reads(&mut run, "Read 1-CLAUDE.md: its words.")?;
    // Cards: the picture is the open page's, and nothing is asked of the server for it.
    let before = crate::server::hits("/cards.png");
    let page = format!("{}/page-b", ctx.base);
    say(&mut run, &format!("cards {page}"))?;
    reads(&mut run, "Soundwell")?;
    until("the card's picture", || {
        let v = js(
            &mut run,
            "[...document.querySelectorAll('.card')].map((c) => (c.querySelector('img')?.naturalWidth > 0 ? 1 : 0)).join()",
        );
        (v.ok()? == "1,0").then_some(())
    })?;
    if before != 1 || crate::server::hits("/cards.png") != 1 {
        return Err("the card's picture was asked of the server".into());
    }
    if ctx.shots.is_some() || std::env::var_os("FB_E2E_SHOT_DIR").is_some() {
        let path = shots_dir(ctx, &run)?.join("chat-attach.png");
        run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    }
    let logs = run.profile().join("chat-log");
    let kept = || {
        let all = std::fs::read_dir(&logs).ok()?.flatten();
        let d = all
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "d"))?;
        Some(std::fs::read_dir(d).ok()?.count())
    };
    until("the small picture and the card's are kept", || {
        (kept()? == 2).then_some(())
    })?;
    js(&mut run, "document.querySelector('.card b').click()")?;
    until("the card's page", || {
        (crate::server::hits("/page-b") > 0).then_some(())
    })?;
    // The same for Codex, in its own way.
    pick(&mut run, "codex", "GPT")?;
    slash(&mut run, "/pd", "pdf:read")?;
    say(&mut run, "/pdf:read it")?;
    reads(&mut run, "Codex used $pdf:read it.")?;
    paste(&mut run, PICTURE)?;
    say(&mut run, "")?;
    reads(&mut run, &format!("Codex saw {size}."))?;
    // All of it goes with the chat.
    sure_drop(&mut run, "/fix-it now")?;
    until("the pictures are gone", || kept().is_none().then_some(()))?;
    run.quit()
}

/// The localhost button's errors go to the chat, not to the terminal with the page's server.
pub fn errors(ctx: &Ctx) -> Result<(), String> {
    let mut run = crate::local::broken(ctx)?;
    tool(&mut run)?;
    run.cmd(json!({"do": "chat", "what": "switch"}))?;
    run.cmd(json!({"do": "issues-send"}))?;
    let s = card(&mut run, "I saw the errors.")?;
    check(s["term"]["made"] == false, "no terminal", &s)?;
    act(&mut run, "act", 0)?;
    run.wait_for("the chat", BOOT, live)?;
    let l = reads(&mut run, "3 errors")?;
    if l.contains("PAGE CONTENT") {
        return Err(format!("the marks for the tool are shown: {l:?}"));
    }
    run.quit()
}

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

/// Read aloud: the button turns into a stop, and the close of the chat ends it. (No sound comes from a test.)
pub fn voice(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/cards", "fb-e2e shop")?;
    open(&mut run)?;
    say(&mut run, "hi")?;
    reads(&mut run, "Hello")?;
    let is = |run: &mut Run, want: &str| {
        until(want, || {
            let v = js(run, "document.querySelector('[data-of]')?.title").ok()?;
            (v == want).then_some(())
        })
    };
    let click = "document.querySelector('[data-of]').click()";
    is(&mut run, "Read aloud")?;
    js(&mut run, click)?;
    is(&mut run, "Stop reading")?;
    js(&mut run, click)?;
    is(&mut run, "Read aloud")?;
    js(&mut run, click)?;
    is(&mut run, "Stop reading")?;
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    is(&mut run, "Read aloud")?;
    run.quit()
}

fn mic_is(run: &mut Run, step: &str) -> Result<Value, String> {
    run.wait_for(&format!("the microphone: {step}"), WAIT, |s| {
        s["chat"]["mic"] == step
    })
}

/// The microphone button, with a sound file for the microphone and a text for what is heard.
pub fn mic(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/cards", "fb-e2e shop")?;
    open(&mut run)?;
    let click = "document.getElementById('mic').click()";
    let field = "document.getElementById('in').value";
    // No model: it asks first, and nothing is fetched.
    js(&mut run, click)?;
    mic_is(&mut run, "asks")?;
    js(
        &mut run,
        "[...document.querySelectorAll('#talk button')][0].click()",
    )?;
    mic_is(&mut run, "idle")?;

    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    std::fs::write(dir.path().join("mic.wav"), tone()).map_err(|e| e.to_string())?;
    std::fs::write(dir.path().join("says.txt"), "Is it good?").map_err(|e| e.to_string())?;
    run.cmd(json!({"do": "chat", "what": "speech", "path": dir.path()}))?;
    let hear = |run: &mut Run| {
        js(run, click)?;
        mic_is(run, "hears")?;
        let mut seen = json!(null);
        let heard = until("a voice", || {
            let v = "document.getElementById('mic').style.getPropertyValue('--loud')";
            seen = js(run, v).ok()?;
            (seen.as_str()?.parse::<f32>().ok()? > 0.3).then_some(())
        });
        heard.map_err(|e| format!("{e}: the page shows {seen}"))
    };
    // The words come behind what is typed, and are not sent.
    js(
        &mut run,
        "(() => { const f = document.getElementById('in'); f.value = 'Hello.'; f.oninput(); f.setSelectionRange(6, 6); })()",
    )?;
    hear(&mut run)?;
    js(&mut run, click)?;
    let s = mic_is(&mut run, "idle")?;
    let v = js(&mut run, field)?;
    if v != "Hello. Is it good?" || s["chat"]["items"] != 0 {
        return Err(format!("the field holds {v}, {}", s["chat"]));
    }
    // Cancel: nothing comes.
    hear(&mut run)?;
    js(&mut run, "document.querySelector('#talk button').click()")?;
    mic_is(&mut run, "idle")?;
    // Another chat in front: the microphone closes, and the words wait in the chat they were said in.
    say(&mut run, "hi")?;
    reads(&mut run, "Hello")?;
    hear(&mut run)?;
    js(&mut run, "document.getElementById('new').click()")?;
    let s = mic_is(&mut run, "idle")?;
    check(s["chat"]["items"] == 0, "the new chat is in front", &s)?;
    let v = js(&mut run, field)?;
    if v != "" {
        return Err(format!("the new chat got {v}"));
    }
    js(&mut run, "document.getElementById('all').click()")?;
    until("the first chat in the list", || {
        js(
            &mut run,
            "(() => { const b = document.querySelector('#list .go'); b?.click(); return !!b; })()",
        )
        .ok()
        .filter(|v| *v == true)
    })?;
    until("the words in the first chat", || {
        let v = js(&mut run, field).ok()?;
        (v == "Is it good?").then_some(())
    })?;
    // The chat closes while it hears: the same.
    hear(&mut run)?;
    run.cmd(json!({"do": "chat", "what": "button"}))?;
    mic_is(&mut run, "idle")?;
    press(&mut run)?;
    until("both", || {
        let v = js(&mut run, field).ok()?;
        (v == "Is it good? Is it good?").then_some(())
    })?;
    run.quit()
}

/// By name, by hand: the real engine in the app. `FB_E2E_SPEECH` is a folder with `mic.wav` and `model.bin`.
pub fn mic_real(ctx: &Ctx) -> Result<(), String> {
    let Some(dir) = std::env::var_os("FB_E2E_SPEECH") else {
        println!("  FB_E2E_SPEECH is not set: nothing to do");
        return Ok(());
    };
    let mut run = start(ctx, "/cards", "fb-e2e shop")?;
    open(&mut run)?;
    run.cmd(json!({"do": "chat", "what": "speech", "path": std::path::Path::new(&dir)}))?;
    js(&mut run, "document.getElementById('mic').click()")?;
    mic_is(&mut run, "hears")?;
    std::thread::sleep(Duration::from_secs(25));
    js(&mut run, "document.getElementById('mic').click()")?;
    let t = Instant::now();
    mic_is(&mut run, "idle")?;
    let v = js(&mut run, "document.getElementById('in').value")?;
    println!("  after {} ms: {v}", t.elapsed().as_millis());
    if v.as_str().is_none_or(|v| v.split_whitespace().count() < 40) {
        return Err("too few words".into());
    }
    run.quit()
}

/// Fifteen seconds of a tone: 16 kHz, mono, 16 bits.
fn tone() -> Vec<u8> {
    let data: Vec<u8> = (0..240_000)
        .flat_map(|i| (((i as f32 * 0.2).sin() * 9000.0) as i16).to_le_bytes())
        .collect();
    let mut w = b"RIFF".to_vec();
    w.extend((36 + data.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    w.extend(16_000u32.to_le_bytes());
    w.extend(32_000u32.to_le_bytes());
    w.extend(b"\x02\0\x10\0data");
    w.extend((data.len() as u32).to_le_bytes());
    w.extend(data);
    w
}
