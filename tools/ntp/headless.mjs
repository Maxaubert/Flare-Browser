// Drives headless Edge over CDP (a throwaway profile, killed by PID) for pictures and frame-rate runs of the new tab page.
// usage: node headless.mjs <url> <outdir> <w> <h> <steps.json> [gpu]   steps: [{wait},{eval},{shot},{downSel},{moveSel},{upSel}]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
const [url, outdir, W, H, scriptFile, gpu] = process.argv.slice(2);
const steps = JSON.parse(fs.readFileSync(scriptFile, 'utf8'));
fs.mkdirSync(outdir, { recursive: true });
const port = 9300 + Math.floor(Math.random() * 500);
const udd = fs.mkdtempSync(path.join(os.tmpdir(), 'fbntp-'));
const edge = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const args = ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${udd}`, `--window-size=${W},${H}`, '--no-first-run', '--no-default-browser-check', '--hide-scrollbars', '--autoplay-policy=no-user-gesture-required', '--allow-file-access-from-files', 'about:blank'];
if (gpu !== 'gpu') args.splice(1, 0, '--disable-gpu');
const p = spawn(edge, args, { stdio: 'ignore' });
const pid = p.pid;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let targets;
for (let i = 0; i < 60; i++) { try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); if (targets.length) break; } catch {} await sleep(250); }
const t = targets.find((x) => x.type === 'page');
const ws = new WebSocket(t.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const pend = new Map(); const logs = [];
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } else if (d.method === 'Runtime.consoleAPICalled') logs.push(d.params.type + ': ' + d.params.args.map((a) => a.value ?? a.description).join(' ')); else if (d.method === 'Runtime.exceptionThrown') logs.push('EXC: ' + JSON.stringify(d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text)); };
const send = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
await send('Runtime.enable'); await send('Page.enable');
await send('Emulation.setDeviceMetricsOverride', { width: +W, height: +H, deviceScaleFactor: 1, mobile: false });
await send('Page.navigate', { url });
await sleep(1500);
const center = async (sel) => { const r = await send('Runtime.evaluate', { expression: `(()=>{const r=document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2]})()`, returnByValue: true }); return r.result.result.value; };
for (const s of steps) {
  if (s.downSel) { const c = await center(s.downSel); await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: c[0], y: c[1], button: 'left', buttons: 1, clickCount: 1 }); await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: c[0] + 12, y: c[1] + 2, button: 'left', buttons: 1 }); }
  if (s.moveSel) { const c = await center(s.moveSel); const steps2 = 8; for (let i = 1; i <= steps2; i++) { await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: c[0] * i / steps2 + 0, y: c[1], button: 'left', buttons: 1 }); } }
  if (s.upSel) { const c = await center(s.upSel); await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: c[0], y: c[1], button: 'left', clickCount: 1 }); }
  if (s.wait) await sleep(s.wait);
  if (s.eval) { const r = await send('Runtime.evaluate', { expression: s.eval, returnByValue: true, awaitPromise: true }); console.log('EVAL', JSON.stringify(r.result?.result?.value ?? r.result?.exceptionDetails?.exception?.description ?? r.result)); }
  if (s.shot) { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(outdir, s.shot + '.png'), Buffer.from(r.result.data, 'base64')); console.log('SHOT', s.shot); }
  if (s.mouse) await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: s.mouse[0], y: s.mouse[1] });
  if (s.click) { await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: s.click[0], y: s.click[1], button: 'left', clickCount: 1 }); await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: s.click[0], y: s.click[1], button: 'left', clickCount: 1 }); }
  if (s.down) await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: s.down[0], y: s.down[1], button: 'left', buttons: 1, clickCount: 1 });
  if (s.move) await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: s.move[0], y: s.move[1], button: 'left', buttons: 1 });
  if (s.up) await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: s.up[0], y: s.up[1], button: 'left', clickCount: 1 });
  if (s.key) { await send('Input.dispatchKeyEvent', { type: 'keyDown', key: s.key, text: s.key.length === 1 ? s.key : undefined }); await send('Input.dispatchKeyEvent', { type: 'keyUp', key: s.key }); }
}
if (logs.length) console.log('LOGS\n' + logs.slice(0, 30).join('\n'));
ws.close();
try { process.kill(pid); } catch {}
await sleep(500);
try { fs.rmSync(udd, { recursive: true, force: true }); } catch {}
process.exit(0);
