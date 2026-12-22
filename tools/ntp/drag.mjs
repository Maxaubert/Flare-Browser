// Real pointer drags on the new tab page in headless Edge (a throwaway profile, killed by PID), with every frame
// recorded: the check for flicker while widgets are moved or resized. Run by hand:
//   node tools/ntp/drag.mjs [outdir] [--shots]
// Exit 1 when a card or tile that is not held moves before the drop, the held one leaves the pointer, or a widget's
// frame is loaded or moved in the DOM during a drag.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const outdir = process.argv[2] && !process.argv[2].startsWith('--') ? process.argv[2] : fs.mkdtempSync(path.join(os.tmpdir(), 'fbdrag-shots-'));
const shots = process.argv.includes('--shots');
fs.mkdirSync(outdir, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const W = 1280, H = 900;

const webPort = 8700 + Math.floor(Math.random() * 200);
const web = spawn(process.execPath, [path.join(here, 'serve.mjs'), String(webPort)], { stdio: 'ignore' });
const port = 9300 + Math.floor(Math.random() * 500);
const udd = fs.mkdtempSync(path.join(os.tmpdir(), 'fbdrag-'));
const edge = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const browser = spawn(edge, ['--headless=new', '--disable-gpu', `--remote-debugging-port=${port}`, `--user-data-dir=${udd}`, `--window-size=${W},${H}`, '--no-first-run', '--no-default-browser-check', '--hide-scrollbars', 'about:blank'], { stdio: 'ignore' });

let targets;
for (let i = 0; i < 60; i++) { try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); if (targets.length) break; } catch {} await sleep(250); }
const ws = new WebSocket(targets.find((x) => x.type === 'page').webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const pend = new Map(); const logs = [];
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pend.has(d.id)) { pend.get(d.id)(d); pend.delete(d.id); } else if (d.method === 'Runtime.exceptionThrown') logs.push(JSON.stringify(d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text)); };
const send = (method, params = {}) => new Promise((r) => { const i = ++id; pend.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }); if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description); return r.result.result.value; };
const mouse = (type, x, y, extra = {}) => send('Input.dispatchMouseEvent', { type, x, y, button: 'left', ...extra });
await send('Runtime.enable'); await send('Page.enable');
await send('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: 1, mobile: false });

/* Recorded in the page, one entry a frame: every card's box, the slot, the grid's height and the scroll. Also every
 * new place a card is told to take, frames loaded, and frames or cards moved in the DOM. */
const RECORD = `(() => {
  const R = window.__rec = { frames: [], targets: {}, loads: 0, moved: 0, on: true, p: [0, 0] };
  const grid = document.getElementById('grid');
  const key = (e) => e.dataset.id || e.className;
  document.querySelectorAll('iframe').forEach((f) => f.addEventListener('load', () => R.loads++));
  R.slots = []; R.rebuilt = 0;
  new MutationObserver((ms) => R.rebuilt += ms.filter((m) => m.removedNodes.length > 1).length).observe(document.getElementById('tiles'), { childList: true });
  new MutationObserver((ms) => ms.forEach((m) => {
    if (m.type === 'attributes' && m.target.classList.contains('ghost')) { const g = m.target.style.transform + ' ' + m.target.style.width + ' ' + m.target.style.height; if (R.slots[R.slots.length - 1] !== g) R.slots.push(g); return; }
    if (m.type === 'childList') { [...m.addedNodes, ...m.removedNodes].forEach((n) => { if (n.nodeType === 1 && (n.tagName === 'IFRAME' || n.classList.contains('gi') || n.querySelector('iframe'))) R.moved++; }); return; }
    const e = m.target; if (!e.classList.contains('gi')) return;
    const list = R.targets[key(e)] = R.targets[key(e)] || [];
    const t = e.style.transform; if (list[list.length - 1] !== t) list.push(t);
  })).observe(grid.parentNode, { subtree: true, childList: true, attributes: true, attributeFilter: ['style'] });
  addEventListener('pointermove', (e) => { R.p = [e.clientX, e.clientY]; }, true);
  const tick = () => {
    if (!R.on) return;
    const cards = {};
    document.querySelectorAll('.gi:not([hidden]), .tile:not(.add)').forEach((e) => { const r = e.getBoundingClientRect(); cards[e.classList.contains('tile') ? 't:' + e.dataset.url : e.dataset.id] = [r.left, r.top, r.width, r.height]; });
    R.frames.push({ cards, p: R.p.slice(), h: grid.getBoundingClientRect().height, s: document.getElementById('page').scrollTop });
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  return true;
})()`;

async function open(query) {
  await send('Page.navigate', { url: `http://127.0.0.1:${webPort}/?${query}` });
  await sleep(2600);
  const b = await ev(`(() => { const r = document.getElementById('editBtn').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; })()`);
  await mouse('mousePressed', b[0], b[1], { buttons: 1, clickCount: 1 }); await mouse('mouseReleased', b[0], b[1], { clickCount: 1 });
  await mouse('mouseMoved', 5, 500, { button: 'none' });
  await sleep(1400);
}
const widget = (wid) => ev(`JSON.parse(localStorage.getItem('stub-layout') || 'null')?.items.find((i) => i.wid === '${wid}')?.id || [...document.querySelectorAll('.gi[data-kind=widget]')].find((e) => e.querySelector('iframe')?.title.toLowerCase().includes('${wid}'))?.dataset.id`);
const boxOf = (sel) => ev(`(() => { const r = document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect(); return [r.left, r.top, r.width, r.height]; })()`);

/* Presses at `from`, walks the path (3 px a step, a frame or two apart), lets go. `held` is the card under the
 * pointer and `mode` what the press does. */
async function drag(name, held, mode, from, path_) {
  await ev(RECORD);
  await mouse('mousePressed', from[0], from[1], { buttons: 1, clickCount: 1 });
  let at = from, n = 0, shot = 0;
  for (const to of path_) {
    const d = Math.hypot(to[0] - at[0], to[1] - at[1]);
    const steps = Math.max(1, Math.round(d / 3));
    for (let i = 1; i <= steps; i++) {
      await mouse('mouseMoved', at[0] + (to[0] - at[0]) * i / steps, at[1] + (to[1] - at[1]) * i / steps, { buttons: 1 });
      await sleep(16);
      if (shots && ++n % 8 === 0) { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(outdir, `${name}-${String(shot++).padStart(2, '0')}.png`), Buffer.from(r.result.data, 'base64')); }
    }
    at = to;
  }
  await sleep(500);
  const during = await ev('({ frames: __rec.frames.length, targets: __rec.targets, loads: __rec.loads, moved: __rec.moved, slots: __rec.slots.slice() })');
  await mouse('mouseReleased', at[0], at[1], { clickCount: 1 });
  await sleep(1000);
  const rec = await ev('(__rec.on = false, __rec)');
  if (shots) { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(outdir, `${name}-end.png`), Buffer.from(r.result.data, 'base64')); }
  return report(name, held, mode, from, rec, during);
}

/* A card that is not held must go one way to its place and stay: count turns in its path (over 2 px) and places it
 * is sent back to. The held card must stay with the pointer (move) or keep its top left corner (size). */
function report(name, held, mode, from, rec, during) {
  const out = { name, frames: rec.frames.length, others: 0, turns: 0, sentBack: 0, placeChanges: 0, slotBacks: 0, rebuilt: rec.rebuilt, held: 0, loads: during.loads, domMoves: during.moved };
  const down = rec.frames.slice(0, during.frames);
  const ids = Object.keys(rec.frames[0].cards);
  for (const cid of ids) {
    if (cid === held) continue;
    for (const axis of [0, 1]) {
      let dir = 0, ext = null;
      for (const f of down) {
        const c = f.cards[cid]; if (!c) continue;
        const v = c[axis] + (axis ? f.s : 0);
        if (ext === null) { ext = v; continue; }
        const d = v - ext;
        if (Math.abs(d) < 2) continue;
        const now = Math.sign(d);
        if (dir && now !== dir) out.turns++;
        dir = now; ext = v;
      }
    }
  }
  /* Until the drop, no other card moves at all (2 px of slack for rounding). */
  for (const cid of ids) {
    if (cid === held || !down.length) continue;
    const a = down[0].cards[cid];
    if (down.some((f) => { const c = f.cards[cid]; return c && (Math.abs(c[0] - a[0]) > 2 || Math.abs(c[1] + f.s - (a[1] + down[0].s)) > 2 || Math.abs(c[2] - a[2]) > 2 || Math.abs(c[3] - a[3]) > 2); })) out.others++;
  }
  for (const [k, list] of Object.entries(during.targets)) {
    if (k === held) continue;
    const seq = list.filter((v, i) => i === 0 || v !== list[i - 1]);
    out.placeChanges += Math.max(0, seq.length - 1);
    for (let i = 2; i < seq.length; i++) if (seq.slice(0, i - 1).includes(seq[i])) out.sentBack++;
  }
  /* The slot of a trembling hand never goes back to where it was (a sweep over and back may). */
  if (name === 'jitter' || name === 'resize' || name === 'tiles') {
    const s = during.slots;
    for (let i = 2; i < s.length; i++) if (s.slice(0, i - 1).includes(s[i])) out.slotBacks++;
  }
  const start = rec.frames[0].cards[held];
  const grab = [from[0] - start[0], from[1] - start[1]];
  for (const f of down) {
    const c = f.cards[held]; if (!c || Math.hypot(f.p[0] - from[0], f.p[1] - from[1]) < 8) continue;
    const off = mode === 'size' ? Math.hypot(c[0] - start[0], c[1] + f.s - (start[1] + down[0].s)) : Math.hypot(f.p[0] - c[0] - grab[0], f.p[1] - c[1] - grab[1]);
    // A pointer event is a frame ahead of its drawing: allow one step.
    if (off > 14) out.held++;
  }
  console.log(JSON.stringify(out));
  /* The press did something: the held card ended somewhere else, or with another size. */
  const last = rec.frames[rec.frames.length - 1];
  const a = rec.frames[0].cards[held], b = last.cards[held];
  out.changed = Math.hypot(a[0] - b[0], a[1] + rec.frames[0].s - (b[1] + last.s)) > 20 || Math.hypot(a[2] - b[2], a[3] - b[3]) > 20;
  fs.writeFileSync(path.join(outdir, name + '.json'), JSON.stringify({ out, frames: rec.frames, targets: during.targets }));
  return out;
}

const results = [];
try {
  const mid = (b) => [b[0] + b[2] / 2, b[1] + 24];
  const grid = () => boxOf('#grid');
  const fresh = async () => { await open('layout=dashboard&clear=1&calm=0&wall=soft'); };
  const cardOf = async (n) => ev(`[...document.querySelectorAll('.gi[data-kind=widget]')][${n}].dataset.id`);

  // 1. Hold a card on the line between two cells and tremble.
  await fresh();
  let w = await cardOf(0), box = await boxOf(`.gi[data-id="${w}"]`), g = await grid(), from = mid(box);
  const pitchY = 64, pitchX = (g[2] + 14) / 12;
  let edge0 = [from[0] + pitchX * 2.5, from[1] + pitchY * 1.5];
  const shake = []; for (let i = 0; i < 20; i++) shake.push([edge0[0] + (i % 2 ? 2 : -2), edge0[1] + (i % 2 ? -2 : 2)]);
  results.push(await drag('jitter', w, 'move', from, [edge0, ...shake]));

  // 2. A slow sweep across the other cards and back up.
  await fresh();
  w = await cardOf(0); box = await boxOf(`.gi[data-id="${w}"]`); from = mid(box);
  results.push(await drag('sweep', w, 'move', from, [[from[0] + 420, from[1] + 40], [from[0] + 420, from[1] + 260], [from[0] + 760, from[1] + 120]]));

  // 3. Down to the bottom edge, where the page scrolls by itself, and hold.
  await fresh();
  w = await cardOf(1); box = await boxOf(`.gi[data-id="${w}"]`); from = mid(box);
  const hold = []; for (let i = 0; i < 30; i++) hold.push([from[0] + (i % 2), H - 20]);
  results.push(await drag('bottom', w, 'move', from, [[from[0], H - 20], ...hold]));

  // 4. Resize: slowly larger, then tremble on a snap line, then smaller.
  await fresh();
  w = await cardOf(0); await ev(`document.querySelector('.gi[data-id="${w}"]').scrollIntoView({ block: 'center' })`); await sleep(500); const rz = await boxOf(`.gi[data-id="${w}"] .rz`); from = [rz[0] + rz[2] / 2, rz[1] + rz[3] / 2];
  const line = [from[0] + pitchX * 1.5, from[1] + pitchY * 0.5];
  const shake2 = []; for (let i = 0; i < 16; i++) shake2.push([line[0] + (i % 2 ? 2 : -2), line[1] + (i % 2 ? 2 : -2)]);
  results.push(await drag('resize', w, 'size', from, [[from[0] + pitchX * 3, from[1] + pitchY * 2], line, ...shake2, [from[0] - 40, from[1] - 100]]));

  // 5. A site tile dragged along its row and back over a boundary.
  await fresh();
  const tile = await ev(`document.querySelector('.tile').dataset.url`);
  const t0 = await boxOf('.tile'), t1 = await boxOf('.tile:nth-child(2)');
  from = [t0[0] + t0[2] / 2, t0[1] + t0[3] / 2];
  const bound = [(from[0] + t1[0] + t1[2] / 2) / 2, from[1]];
  const shake3 = []; for (let i = 0; i < 16; i++) shake3.push([bound[0] + (i % 2 ? 2 : -2), bound[1]]);
  results.push(await drag('tiles', 't:' + tile, 'move', from, [bound, ...shake3, [from[0] + (t1[0] - t0[0]) * 3, from[1]]]));

  // 6. (2026-12-17) The sites card is dragged well down: a gap opens above it, the clock card does not move, nothing
  // overlaps, and no column lines are drawn.
  await open('layout=minimal&clear=1&calm=0&wall=soft');
  const heroId = await ev(`document.getElementById('heroBlk').dataset.id`), sitesId = await ev(`document.getElementById('tilesBlk').dataset.id`);
  const rectsOf = () => ev(`(() => { const o = {}; document.querySelectorAll('.gi:not([hidden])').forEach((e) => { const r = e.getBoundingClientRect(); o[e.dataset.id] = [r.left, r.top + document.getElementById('page').scrollTop, r.width, r.height]; }); return o; })()`);
  const lines = await ev(`[...document.querySelectorAll('*')].filter((e) => /grid-?lines/i.test(e.className && e.className.baseVal === undefined ? String(e.className) : '')).length`);
  const before = await rectsOf();
  const sb = await boxOf('#tilesBlk');
  from = [sb[0] + 12, sb[1] + sb[3] / 2];
  await mouse('mousePressed', from[0], from[1], { buttons: 1, clickCount: 1 });
  for (let i = 1; i <= 40; i++) { await mouse('mouseMoved', from[0], from[1] + i * 8, { buttons: 1 }); await sleep(16); }
  await mouse('mouseReleased', from[0], from[1] + 320, { clickCount: 1 });
  await sleep(900);
  const after = await rectsOf();
  const gap = after[sitesId][1] - (after[heroId][1] + after[heroId][3]);
  const heroSame = before[heroId].every((v, i) => Math.abs(v - after[heroId][i]) < 2);
  const apart = after[sitesId][1] >= after[heroId][1] + after[heroId][3];
  const six = { name: 'sites-down', lines, heroSame, gap: Math.round(gap), apart };
  console.log(JSON.stringify(six));
  if (shots) { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(outdir, 'sites-down-end.png'), Buffer.from(r.result.data, 'base64')); }
  if (lines || !heroSame || gap < 100 || !apart) { console.log('FAIL: sites-down'); process.exitCode = 1; }
  // Then the clock card is dragged down over the sites card: it goes to a free place, nothing overlaps, and the sites
  // card stays where it was dropped.
  const hb = await boxOf('#heroBlk');
  from = [hb[0] + 12, hb[1] + hb[3] / 2];
  await mouse('mousePressed', from[0], from[1], { buttons: 1, clickCount: 1 });
  for (let i = 1; i <= 45; i++) { await mouse('mouseMoved', from[0], from[1] + i * 8, { buttons: 1 }); await sleep(16); }
  await mouse('mouseReleased', from[0], from[1] + 360, { clickCount: 1 });
  await sleep(900);
  const end = await rectsOf();
  const [hr, sr] = [end[heroId], end[sitesId]];
  const overlap = hr[0] < sr[0] + sr[2] && sr[0] < hr[0] + hr[2] && hr[1] < sr[1] + sr[3] && sr[1] < hr[1] + hr[3];
  const sitesStayed = Math.abs(sr[1] - after[sitesId][1]) < 2;
  console.log(JSON.stringify({ name: 'no-overlap', overlap, sitesStayed }));
  if (overlap || !sitesStayed) { console.log('FAIL: no-overlap'); process.exitCode = 1; }

  // 7. (2026-12-17) Edit mode: every change is saved without Done, a click on empty ground leaves edit mode, and a drag
  // that ends over empty ground (or a click right after a drop) does not.
  await open('layout=minimal&clear=1&calm=0&wall=soft');
  const editing = () => ev(`document.documentElement.classList.contains('editing')`);
  const saved = () => ev(`JSON.stringify((JSON.parse(localStorage.getItem('stub-layout') || 'null') || { items: [] }).items.map((i) => [i.kind, i.x, i.y, i.w, i.h]))`);
  /* a point on empty ground, found with the page's own rule, away from the cards and the toolbar */
  const emptyPoint = () => ev(`(() => { for (let y = 120; y < innerHeight - 10; y += 20) for (let x = 6; x < innerWidth - 6; x += 20) { const t = document.elementFromPoint(x, y); if (t && FBCore.emptyGround(t) && t !== document.documentElement) return [x, y]; } return null; })()`);
  const click = async (p) => { await mouse('mousePressed', p[0], p[1], { buttons: 1, clickCount: 1 }); await mouse('mouseReleased', p[0], p[1], { clickCount: 1 }); };
  const seven = { name: 'empty-click', startedEditing: await editing(), saved0: await saved() };
  // a drag of the sites card that ends over empty ground: still editing, saved at once with no Done
  const sb7 = await boxOf('#tilesBlk');
  const f7 = [sb7[0] + 12, sb7[1] + sb7[3] / 2];
  await mouse('mousePressed', f7[0], f7[1], { buttons: 1, clickCount: 1 });
  for (let i = 1; i <= 30; i++) { await mouse('mouseMoved', f7[0], f7[1] + i * 8, { buttons: 1 }); await sleep(16); }
  await mouse('mouseReleased', f7[0], f7[1] + 240, { clickCount: 1 });
  await sleep(60);
  const ep = await emptyPoint();
  if (ep) await click(ep); /* a click right after the drop: no exit */
  seven.afterDrop = await editing();
  await sleep(700);
  seven.afterDropSaved = await saved();
  seven.savedChanged = seven.afterDropSaved !== seven.saved0 && seven.afterDropSaved !== '[]';
  // a click on a card does not leave
  const hb7 = await boxOf('#heroBlk');
  await click([hb7[0] + 6, hb7[1] + 6]);
  await sleep(500);
  seven.afterCard = await editing();
  // a click on empty ground (well after the drop) leaves edit mode, and the layout is still the saved one
  const ep2 = await emptyPoint();
  seven.emptyPoint = !!ep2;
  if (ep2) await click(ep2);
  await sleep(500);
  seven.afterEmpty = await editing();
  seven.keptAfterLeaving = (await saved()) === seven.afterDropSaved;
  // out of edit mode a click on empty ground does nothing
  await click(ep2 || [5, 500]); await sleep(200);
  seven.stillOut = !(await editing());
  // Done still works: back into edit mode, then the Done button
  const eb = await boxOf('#editBtn');
  await click([eb[0] + eb[2] / 2, eb[1] + eb[3] / 2]); await sleep(900);
  seven.reentered = await editing();
  const db = await boxOf('#etools .primary');
  await click([db[0] + db[2] / 2, db[1] + db[3] / 2]); await sleep(500);
  seven.doneWorks = !(await editing());
  console.log(JSON.stringify(seven));
  if (shots) { const r = await send('Page.captureScreenshot', { format: 'png' }); fs.writeFileSync(path.join(outdir, 'empty-click-end.png'), Buffer.from(r.result.data, 'base64')); }
  if (!seven.startedEditing || !ep || !seven.afterDrop || !seven.savedChanged || !seven.afterCard || !seven.emptyPoint || seven.afterEmpty || !seven.keptAfterLeaving || !seven.stillOut || !seven.reentered || !seven.doneWorks) { console.log('FAIL: empty-click'); process.exitCode = 1; }
} finally {
  if (logs.length) console.log('PAGE ERRORS\n' + logs.slice(0, 10).join('\n'));
  console.log('out: ' + outdir);
  ws.close();
  try { process.kill(browser.pid); } catch {}
  try { process.kill(web.pid); } catch {}
  await sleep(800);
  try { fs.rmSync(udd, { recursive: true, force: true }); } catch {}
}
const bad = results.filter((r) => r.others || r.turns || r.sentBack || r.held > 2 || r.loads || r.rebuilt || (r.name !== 'resize' && r.slotBacks) || r.domMoves || (r.name !== 'jitter' && !r.changed)); // a drop on a taken place goes back to the nearest free one (the jitter's)
if (bad.length || logs.length || results.length < 5) { console.log('FAIL: ' + bad.map((r) => r.name).join(', ')); process.exit(1); }
if (process.exitCode) process.exit(process.exitCode);
console.log('ok');
process.exit(0);
