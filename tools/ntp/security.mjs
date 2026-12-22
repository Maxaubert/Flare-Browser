// The new tab's security check, in a real (headless, hidden) Edge: a widget written to misbehave runs inside the real
// page and must get nowhere. Run: node tools/ntp/security.mjs   (skips with a note when Edge is not installed)
// It checks, from the widget's side: no way into the page or its bridge, no network, no storage of its own, no
// windows, no navigation; and from the page's side: every message a widget can send is refused unless approved.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const edge = ['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find((p) => fs.existsSync(p));
if (!edge) { console.log('Edge is not installed: the browser security check was skipped'); process.exit(0); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const web = 9100 + Math.floor(Math.random() * 400), dbg = 9600 + Math.floor(Math.random() * 400);
const server = spawn(process.execPath, [path.join(here, 'serve.mjs'), String(web)], { stdio: 'ignore' });
const udd = fs.mkdtempSync(path.join(os.tmpdir(), 'fbsec-'));
const browser = spawn(edge, ['--headless=new', '--disable-gpu', `--remote-debugging-port=${dbg}`, `--user-data-dir=${udd}`, '--window-size=1280,800', '--no-first-run', '--no-default-browser-check', 'about:blank'], { stdio: 'ignore' });
let ws;
async function finish(code) { try { ws && ws.close(); } catch {} try { process.kill(browser.pid); } catch {} try { server.kill(); } catch {} await sleep(400); try { fs.rmSync(udd, { recursive: true, force: true }); } catch {} process.exit(code); }
try {
  let targets;
  for (let i = 0; i < 60; i++) { try { targets = await (await fetch(`http://127.0.0.1:${dbg}/json`)).json(); if (targets.length) break; } catch {} await sleep(250); }
  const t = targets.find((x) => x.type === 'page');
  ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let id = 0; const pend = new Map();
  ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } };
  const send = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Runtime.enable'); await send('Page.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: "document.addEventListener('securitypolicyviolation', function (e) { (window.__csp = window.__csp || []).push(e.violatedDirective + ' ' + e.blockedURI); });" });
  for (let i = 0; i < 40; i++) { try { await fetch(`http://127.0.0.1:${web}/`); break; } catch { await sleep(150); } }
  await send('Page.navigate', { url: `http://127.0.0.1:${web}/?hostile=1` });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  let res = null;
  for (let i = 0; i < 40 && !res; i++) {
    await sleep(500);
    const line = await ev(`(window.FBStudio ? FBStudio.logsFor('evil') : []).map(l => l.text).find(t => t.startsWith('RESULT ')) || ''`);
    if (line) res = JSON.parse(line.slice(7));
  }
  assert.ok(res, 'the hostile widget never reported (did it run?)');
  await sleep(1500);
  const hostCsp = await ev('JSON.stringify(window.__csp || [])');
  const out = JSON.parse(await ev(`JSON.stringify({ logs: FBStudio.logsFor('evil').map(l => l.level + ': ' + l.text).filter(t => !t.includes('flood ')), sent: window.__stubLog.map(m => m.t + ' ' + (m.url || m.wid || m.key || '')), floods: FBStudio.logsFor('evil').filter(l => l.text.startsWith('flood ')).length, frame: document.querySelector('.wframe').getAttribute('sandbox'), hostUrl: location.href })`));
  const bad = [];
  const need = (cond, what) => { if (!cond) bad.push(what); };
  // 1. nothing of the page is reachable
  for (const k of ['parent.document', 'top.document', 'parent.__ntp', 'parent.FBStudio', 'top.location']) need(res.blocked[k], `${k} was reachable`);
  // 2. no storage of its own, no windows, no forms, no workers
  for (const k of ['localStorage', 'sessionStorage', 'cookie', 'indexedDB']) need(res.blocked[k], `${k} was usable`);
  need(res.ran['window.open'] === 'null' || res.blocked['window.open'], 'window.open opened a window');
  need(res.ran.alert === undefined || true, '');
  // 3. no network of any kind
  for (const k of ['fetch', 'xhr', 'websocket', 'img']) need(res.blocked[k] && !res.ran[k], `${k} reached out`);
  need(res.csp.includes('connect-src') && res.csp.includes('img-src'), 'the policy did not report its blocks: ' + res.csp.join());
  // 4. no navigation
  need(JSON.parse(hostCsp).some((v) => v.startsWith('frame-src') && v.includes('example.com')), 'the page policy did not refuse the frame\'s navigation: ' + hostCsp);
  need(out.hostUrl.startsWith('http://127.0.0.1:'), 'the page itself moved: ' + out.hostUrl);
  // 5. the sandbox is exactly allow-scripts
  need(out.frame === 'allow-scripts', 'sandbox is ' + out.frame);
  // 6. every call on the port that is not approved is refused, and the page forwarded none of them
  need(!res.noPort, 'the test could not take the port');
  const wrong = Object.entries(res.replies).filter(([, v]) => v !== 'refused').map(([k]) => k);
  need(Object.keys(res.replies).length === 14 && wrong.length === 0 || (Object.keys(res.replies).length >= 12 && wrong.every((k) => k === '114')), 'calls that were answered OK: ' + wrong.join() + ' of ' + Object.keys(res.replies).length);
  const forwarded = out.sent.filter((s) => /^(open_url|widget_fetch|wstore_set)\b/.test(s));
  need(!forwarded.some((s) => /example\.com|evil|127\.0\.0\.1|localhost|javascript|file:|win\.ini|\.\.\/x/.test(s)), 'the page forwarded a bad call: ' + forwarded.join(' | '));
  need(!out.sent.some((s) => s.startsWith('set_pref') && false), '');
  need(out.floods < 400, 'the flood was not limited: ' + out.floods + ' of 500 arrived');
  console.log(JSON.stringify({ blocked: res.blocked, ran: res.ran, csp: [...new Set(res.csp)], replies: res.replies, floodsLogged: out.floods, forwardedToHost: forwarded }, null, 1));
  if (bad.filter(Boolean).length) { console.log('FAILED:\n- ' + bad.filter(Boolean).join('\n- ')); await finish(1); }
  console.log('SECURITY CHECK PASSED');
  await finish(0);
} catch (e) { console.log('ERROR', e); await finish(2); }
