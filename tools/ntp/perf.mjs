// Frame rate, memory and idle-CPU measurements for the new tab page, in headless Edge (a throwaway profile, killed by PID).
// Run by hand: node tools/ntp/perf.mjs [gpu]   (it starts the stand-in server itself). Prints one JSON line per scenario.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const gpu = process.argv[2] === 'gpu';
const edge = ['C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', 'C:/Program Files/Microsoft/Edge/Application/msedge.exe'].find((p) => fs.existsSync(p));
if (!edge) { console.log('Edge is not installed: skipped'); process.exit(0); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const web = 9100 + Math.floor(Math.random() * 400), dbg = 9600 + Math.floor(Math.random() * 400);
const server = spawn(process.execPath, [path.join(here, 'serve.mjs'), String(web)], { stdio: 'ignore' });
const udd = fs.mkdtempSync(path.join(os.tmpdir(), 'fbperf-'));
const args = ['--headless=new', `--remote-debugging-port=${dbg}`, `--user-data-dir=${udd}`, '--window-size=1280,800', '--no-first-run', '--no-default-browser-check', '--autoplay-policy=no-user-gesture-required', 'about:blank'];
if (!gpu) args.splice(1, 0, '--disable-gpu');
const browser = spawn(edge, args, { stdio: 'ignore' });
let ws;
async function finish(code) { try { ws && ws.close(); } catch {} try { process.kill(browser.pid); } catch {} try { server.kill(); } catch {} await sleep(400); try { fs.rmSync(udd, { recursive: true, force: true }); } catch {} process.exit(code); }
try {
  let targets;
  for (let i = 0; i < 60; i++) { try { targets = await (await fetch(`http://127.0.0.1:${dbg}/json`)).json(); if (targets.length) break; } catch {} await sleep(250); }
  ws = new WebSocket(targets.find((x) => x.type === 'page').webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let id = 0; const pend = new Map();
  ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } };
  const send = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async (expr) => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
  await send('Runtime.enable'); await send('Page.enable'); await send('Performance.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(function(){ var r = window.requestAnimationFrame, c = 0; window.__raf = 0; window.requestAnimationFrame = function (f) { return r.call(window, function (t) { window.__raf++; f(t); }); }; var si = window.setInterval; window.__timers = 0; window.setInterval = function (f, ms) { return si.call(window, function () { window.__timers++; f(); }, ms); }; })();` });
  for (let i = 0; i < 40; i++) { try { await fetch(`http://127.0.0.1:${web}/`); break; } catch { await sleep(150); } }
  const metric = async () => { const m = (await send('Performance.getMetrics')).result.metrics; const o = {}; m.forEach((x) => (o[x.name] = x.value)); return o; };
  const scenarios = [{ name: 'idle-plain-no-probe', q: 'wall=plain&layout=minimal', noProbe: true }, { name: 'idle-12-widgets-plain-no-probe', q: 'wall=plain&sheet=clock,weather,notes,todo,hackernews,sunmoon,currency,quote,calendar,focus,worldclock,crypto&hero=3&place=1', noProbe: true }];
  for (const w of ['plain', 'soft', 'aurora', 'stars', 'waves', 'dots', 'mesh', 'blobs', 'grain', 'rain', 'night', 'topo']) scenarios.push({ name: 'wall-' + w, q: `wall=${w}&layout=minimal` });
  scenarios.push({ name: 'dashboard-aurora', q: 'wall=aurora&layout=dashboard&place=1' });
  const all = 'clock,weather,notes,todo,hackernews,sunmoon,currency,quote,calendar,focus,worldclock,crypto';
  scenarios.push({ name: '12-widgets-aurora', q: `wall=aurora&sheet=${all}&hero=3&place=1` });
  scenarios.push({ name: '12-widgets-plain', q: `wall=plain&sheet=${all}&hero=3&place=1` });
  for (const sc of scenarios) {
    await send('Page.navigate', { url: `http://127.0.0.1:${web}/?${sc.q}&clear=1` });
    await sleep(3500);
    if (!sc.noProbe) await ev('window.__ntp && __ntp.resetProbe()');
    const m0 = await metric(); const t0 = Date.now();
    await sleep(4000);
    const m1 = await metric(); const dt = (Date.now() - t0) / 1000;
    const r = sc.noProbe ? { page: 0, wall: { fps: 0 } } : JSON.parse(await ev('JSON.stringify(__ntp.report())'));
    const rafs = await ev('window.__raf');
    const heap = await ev('performance.memory ? Math.round(performance.memory.usedJSHeapSize/1048576*10)/10 : -1');
    const out = { scenario: sc.name, rafPerSec: +(rafs / (dt + 7.5)).toFixed(1), pageFps: r.page, wallFps: r.wall.fps, p95ms: r.wall.p95ms, maxms: r.wall.maxms, backend: r.wall.backend, scale: r.wall.scale, cpuMainPct: +(((m1.TaskDuration - m0.TaskDuration) / dt) * 100).toFixed(1), scriptPct: +(((m1.ScriptDuration - m0.ScriptDuration) / dt) * 100).toFixed(1), layoutPerSec: +((m1.LayoutCount - m0.LayoutCount) / dt).toFixed(1), heapMB: heap, nodes: Math.round(m1.Nodes) };
    console.log(JSON.stringify(out));
  }
  // Hidden: pretend the tab is hidden and count what still runs (rAF callbacks, intervals, main-thread time).
  for (const sc of [{ name: 'hidden-aurora', q: 'wall=aurora&layout=minimal' }, { name: 'hidden-12-widgets-aurora', q: `wall=aurora&sheet=${all}&hero=3&place=1` }]) {
    await send('Page.navigate', { url: `http://127.0.0.1:${web}/?${sc.q}&clear=1` });
    await sleep(3500);
    await ev(`Object.defineProperty(document, 'hidden', { configurable: true, get: function () { return true; } }); Object.defineProperty(document, 'visibilityState', { configurable: true, get: function () { return 'hidden'; } }); document.dispatchEvent(new Event('visibilitychange'));`);
    await sleep(800);
    const m0 = await metric(); const a0 = await ev('window.__raf'); const b0 = await ev('window.__timers'); const t0 = Date.now();
    await sleep(5000);
    const m1 = await metric(); const dt = (Date.now() - t0) / 1000;
    const a1 = await ev('window.__raf'), b1 = await ev('window.__timers');
    console.log(JSON.stringify({ scenario: sc.name, rafPerSec: +((a1 - a0) / dt).toFixed(2), intervalsPerSec: +((b1 - b0) / dt).toFixed(2), cpuMainPct: +(((m1.TaskDuration - m0.TaskDuration) / dt) * 100).toFixed(2), engine: await ev('JSON.stringify(__ntp.engine.report())') }));
  }
  await finish(0);
} catch (e) { console.error(e); await finish(1); }
