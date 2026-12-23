// Tests of the new tab page's pure code (core.js, walls.js). Run: node --test tools/ntp/test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';
import { openPage } from './page.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(here, '..', '..', 'crates', 'fb', 'ntp');
const require = createRequire(import.meta.url);
const C = require(path.join(dir, 'core.js'));
const W = require(path.join(dir, 'walls.js'));
const G = require(path.join(dir, 'grid.js'));
const M = require(path.join(dir, 'manifest.js'));
globalThis.FBManifest = M;
const WG = require(path.join(dir, 'widgets.js'));
const B = require(path.join(dir, 'builtin.js'));

test('greeting follows the hour', () => {
  assert.equal(C.greeting(3), 'Good night');
  assert.equal(C.greeting(5), 'Good morning');
  assert.equal(C.greeting(11), 'Good morning');
  assert.equal(C.greeting(12), 'Good afternoon');
  assert.equal(C.greeting(17), 'Good afternoon');
  assert.equal(C.greeting(18), 'Good evening');
  assert.equal(C.greeting(23), 'Good evening');
  assert.equal(C.greeting(NaN), 'Good afternoon');
  assert.equal(C.greeting(99), 'Good afternoon');
});

test('clock text in 12 and 24 hour', () => {
  assert.equal(C.clockText(new Date(2026, 0, 1, 0, 5), false), '12:05');
  assert.equal(C.clockText(new Date(2026, 0, 1, 13, 7), false), '1:07');
  assert.equal(C.clockText(new Date(2026, 0, 1, 13, 7), true), '13:07');
  assert.equal(C.clockText(new Date(2026, 0, 1, 7, 7), true), '07:07');
  assert.equal(C.ampm(new Date(2026, 0, 1, 11, 59)), 'AM');
  assert.equal(C.ampm(new Date(2026, 0, 1, 12, 0)), 'PM');
  assert.ok(C.msToNextMinute(new Date(2026, 0, 1, 1, 1, 59, 900)) >= 250);
  assert.equal(C.msToNextMinute(new Date(2026, 0, 1, 1, 1, 0, 0)), 60000);
});

test('reorder moves one item and never mutates', () => {
  const a = ['a', 'b', 'c', 'd'];
  assert.deepEqual(C.reorder(a, 0, 2), ['b', 'c', 'a', 'd']);
  assert.deepEqual(C.reorder(a, 3, 0), ['d', 'a', 'b', 'c']);
  assert.deepEqual(C.reorder(a, 1, 1), a);
  assert.deepEqual(C.reorder(a, -1, 2), a);
  assert.deepEqual(C.reorder(a, 0, 9), a);
  assert.deepEqual(a, ['a', 'b', 'c', 'd']);
});

test('nearest slot picks the closest centre', () => {
  const rects = [{ x: 0, y: 0, w: 100, h: 100 }, { x: 120, y: 0, w: 100, h: 100 }, { x: 0, y: 120, w: 100, h: 100 }];
  assert.equal(C.nearestSlot(rects, 10, 10), 0);
  assert.equal(C.nearestSlot(rects, 200, 40), 1);
  assert.equal(C.nearestSlot(rects, 30, 200), 2);
  assert.equal(C.nearestSlot([], 1, 1), -1);
});

test('host colours: only colour text reaches CSS', () => {
  const t = C.cleanTokens({ accent: '#ff8800', text: 'red; background:url(x)', ground: 'rgba(10, 20, 30, 0.5)', line: 'url(javascript:1)', dim: '#abc', hover: 'rgb(1 2 3 / 50%)' });
  assert.equal(t.accent, '#ff8800');
  assert.equal(t.ground, 'rgba(10, 20, 30, 0.5)');
  assert.equal(t.dim, '#abc');
  assert.equal(t.hover, 'rgb(1 2 3 / 50%)');
  assert.equal(t.text, '#dedacf');
  assert.equal(t.line, 'rgba(255,255,255,0.06)');
  for (const v of Object.values(C.cleanTokens(null))) assert.match(v, C.COLOR_RE);
});

test('theme names are a closed list', () => {
  assert.equal(C.cleanTheme({ name: 'noctua' }).name, 'noctua');
  assert.equal(C.cleanTheme({ name: '<script>' }).name, 'dark');
  assert.equal(C.cleanTheme({ name: 'light', dark: false }).dark, false);
  assert.equal(C.cleanTheme(5).dark, true);
});

test('ui settings are clamped and the name is cleaned', () => {
  const u = C.cleanUi({ name: '  <b>Max</b>\u0000  Aubert-Berg  ', clockSize: 'xl', h24: 'yes', greeting: false });
  assert.equal(u.name, 'bMaxb Aubert-Berg'.slice(0, 24));
  assert.equal(u.clockSize, 'm');
  assert.equal(u.h24, false);
  assert.equal(u.greeting, false);
  assert.equal(C.cleanUi({ name: 'x'.repeat(100) }).name.length, 24);
  assert.equal(C.cleanUi(null).clock, true);
});

test('tiles from the host: http(s) only, icons are PNG data urls', () => {
  const good = { url: 'https://example.com/', host: 'example.com', label: 'Example', letter: 'E', tint: '#112233', icon: 'data:image/png;base64,iVBORw0KGgo=', kind: 0 };
  assert.deepEqual(C.cleanTile(good), good);
  assert.equal(C.cleanTile({ ...good, url: 'javascript:alert(1)' }), null);
  assert.equal(C.cleanTile({ ...good, url: 'file:///c:/x' }), null);
  assert.equal(C.cleanTile({ ...good, url: 'https://a b.com/' }), null);
  assert.equal(C.cleanTile({ ...good, icon: 'https://evil.example/x.png' }).icon, '');
  assert.equal(C.cleanTile({ ...good, icon: 'data:text/html;base64,AAAAAAAAAA==' }).icon, '');
  assert.equal(C.cleanTile({ ...good, tint: 'red;x' }).tint, '');
  assert.equal(C.cleanTile(null), null);
  assert.equal(C.cleanTiles(new Array(100).fill(good)).length, 24);
  assert.deepEqual(C.cleanTiles('x'), []);
});

test('search text: control characters go, the length is capped', () => {
  assert.equal(C.searchText('  hello\nworld  '), 'hello world');
  assert.equal(C.searchText('   '), '');
  assert.equal(C.searchText(5), '');
  assert.equal(C.searchText('x'.repeat(2001)), '');
  assert.equal(C.searchText('x'.repeat(2000)).length, 2000);
});

test('wallpaper settings read back from disk are cleaned', () => {
  const d = W.cleanWall({ kind: 'nope', palette: 'x', speed: 99, dim: -4, blur: 500, media: '../../secret.mp4', poster: 'http://x' });
  assert.equal(d.kind, 'aurora');
  assert.equal(d.palette, 'theme');
  assert.equal(d.speed, 3);
  assert.equal(d.dim, 0);
  assert.equal(d.blur, 24);
  assert.equal(d.media, '');
  assert.equal(d.poster, '');
  const ok = W.cleanWall({ kind: 'video', media: 'media/wall-ab12.mp4', poster: 'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ==' });
  assert.equal(ok.media, 'media/wall-ab12.mp4');
  assert.ok(ok.poster.startsWith('data:image/jpeg'));
  for (const bad of ['media/../x.mp4', 'media/a/b.mp4', '/media/x.mp4', 'media/x.exe', 'media/.mp4', 'file:///c:/x.mp4', 'media/X.MP4', 'media/' + 'a'.repeat(60) + '.mp4']) {
    assert.equal(W.MEDIA_RE.test(bad), false, bad);
  }
  assert.equal(W.cleanWall(null).kind, 'aurora');
});

test('every wallpaper kind with a shader has source, and every shader has a kind', () => {
  const withShader = W.KINDS.filter((k) => k.shader).map((k) => k.id).sort();
  assert.deepEqual(withShader, [...W.SHADER_IDS].sort());
  assert.ok(W.KINDS.length >= 15);
  assert.equal(new Set(W.KIND_IDS).size, W.KIND_IDS.length);
});

test('palettes: four colours each, the theme one follows the host', () => {
  for (const id of W.PALETTE_IDS) assert.equal(W.paletteColors(id, { ground: '#101010', accent: '#ff8800' }).length, 4, id);
  const a = W.paletteColors('theme', { groundSolid: '#101010', accent: '#ff0000' });
  const b = W.paletteColors('theme', { groundSolid: '#101010', accent: '#0000ff' });
  assert.notDeepEqual(a[2], b[2]);
  assert.deepEqual(W.parseColor('#ff8000'), [1, 128 / 255, 0]);
  assert.equal(W.parseColor('url(x)'), null);
});

/* The frosted look (2026-12-17): its two glows and the card's edge light come from the accent, and the ink stays
 * readable on the brightest place the glows can make, for every swatch of the picker (fb-theme `ACCENTS`) and white. */
const SWATCHES = { Orange: '#fe8f34', Red: '#f04f4f', Pink: '#e85ca8', Violet: '#8f73ff', Blue: '#3d8bfd', Sky: '#35b4e8', Teal: '#22b8a6', Green: '#4cc25e', Yellow: '#e8c52c', Grey: '#9aa0aa', White: '#ffffff' };
const THEMES = {
  dark: { dark: true, ground: '#171717', text: '#dedacf', dim: '#929089' },
  light: { dark: false, ground: '#f4f2ee', text: '#262420', dim: '#7a756b' }
};
const over = (base, top, k) => base.map((v, i) => v * (1 - k) + top[i] * k);
function frostWorst(accent, th) {
  const ft = W.frostTones(accent, th.dark), g = W.parseColor(th.ground);
  // the soft glow's two pools (26 % and 22 % at their centres in the corners; where cards sit about half of that, and
  // the pools do not overlap there), the card's tint on top (9 % and 5 %, the css), then the card veil
  let wall = over(over(g, ft.a, 0.13), ft.b, 0.11);
  wall = over(over(wall, ft.b, 0.09), ft.a, 0.05);
  const card = th.dark ? over(wall, [1, 1, 1], 0.07) : over(wall, [1, 1, 1], 0.62);
  return { wall, card, ft };
}
test('frost: every accent gives two glow colours that suit it, and the ink reads on the brightest place', () => {
  const rows = [];
  for (const [name, hex] of Object.entries(SWATCHES)) {
    const acc = W.parseColor(hex);
    for (const [tn, th] of Object.entries(THEMES)) {
      const { wall, card, ft } = frostWorst(hex, th);
      const text = W.parseColor(th.text), dim = W.parseColor(th.dim);
      const cw = W.contrast(text, wall), cc = W.contrast(text, card), cd = W.contrast(dim, card);
      rows.push(`${name}/${tn} text/wall ${cw.toFixed(1)} text/card ${cc.toFixed(1)} dim/card ${cd.toFixed(1)} a=${ft.hexA} b=${ft.hexB}`);
      const plain = th.dark ? over(W.parseColor(th.ground), [1, 1, 1], 0.07) : over(W.parseColor(th.ground), [1, 1, 1], 0.62);
      const base = W.contrast(dim, plain);
      assert.ok(cw >= 6.5, `${name} ${tn}: ink on the glow is ${cw.toFixed(2)}`);
      assert.ok(cc >= 5.5, `${name} ${tn}: ink on a card is ${cc.toFixed(2)}`);
      assert.ok(cd >= Math.max(2.4, base * 0.6), `${name} ${tn}: dim text on a card is ${cd.toFixed(2)} (without a glow ${base.toFixed(2)})`);
    }
    // the companion is a different hue, but not a clash: a hue turn of 20 to 60 degrees (a grey accent stays slate)
    const hue = (c) => { const [h, s] = (() => { const mx = Math.max(...c), mn = Math.min(...c), d = mx - mn; if (!d) return [0, 0]; const h = mx === c[0] ? ((c[1] - c[2]) / d + 6) % 6 : mx === c[1] ? (c[2] - c[0]) / d + 2 : (c[0] - c[1]) / d + 4; return [h * 60, d / (1 - Math.abs(mx + mn - 1) || 1)]; })(); return h; };
    const ft = W.frostTones(hex, true);
    if (name !== 'Grey' && name !== 'White') {
      const d = Math.abs(((hue(ft.b) - hue(ft.a) + 540) % 360) - 180);
      assert.ok(d >= 20 && d <= 60, `${name}: companion hue is ${d.toFixed(0)} degrees away`);
    }
    // the glow keeps the accent's own colour, never turns grey
    assert.ok(Math.max(...ft.a) - Math.min(...ft.a) >= (name === 'Grey' || name === 'White' ? 0 : 0.3), name + ' glow washed out');
    // the aurora ramp (the default wall) climbs from deep to a light highlight
    const pal = W.paletteColors('theme', { groundSolid: '#171717', accent: hex });
    assert.ok(W.relLum(pal[0]) < W.relLum(pal[1]) && W.relLum(pal[1]) < W.relLum(pal[3]), name + ' ramp is not ordered');
    void acc;
  }
  if (process.env.FROST_ROWS) console.log(rows.join('\n'));
});

test('no file in the page holds an em-dash or a remote address in code', () => {
  for (const f of fs.readdirSync(dir)) {
    const text = fs.readFileSync(path.join(dir, f), 'utf8');
    assert.equal(text.includes('\u2014'), false, f + ' has an em-dash');
    // the page itself never opens a connection (a widget's `widget.fetch` is a call to the host through its port)
    if (f.endsWith('.js')) assert.equal(/(?<![.\w])(fetch|XMLHttpRequest|WebSocket|EventSource|sendBeacon)\s*\(|\b(window|globalThis|self|navigator)\.(fetch|sendBeacon)\b|new\s+(XMLHttpRequest|WebSocket|EventSource)/.test(text), false, f + ' reaches for the network');
  }
});


/* ------------------------------------------------------------------------------------ look N2: the grid ---- */
const it = (id, x, y, w, h, kind = 'widget') => ({ id, kind, wid: kind === 'widget' ? 'notes' : undefined, x, y, w, h });
const at = (items, id) => items.find((i) => i.id === id);
const noOverlap = (items) => items.every((a, i) => items.every((b, j) => i === j || !G.overlaps(a, b)));

test('grid: overlap is by area, not by touching', () => {
  assert.equal(G.overlaps(it('a', 0, 0, 4, 4), it('b', 4, 0, 4, 4)), false);
  assert.equal(G.overlaps(it('a', 0, 0, 4, 4), it('b', 3, 3, 4, 4)), true);
  assert.equal(G.overlaps(it('a', 0, 0, 4, 4), it('b', 0, 4, 4, 4)), false);
});

test('grid: no gravity, a gap stays a gap (2026-12-17)', () => {
  const out = G.compact([it('a', 0, 5, 4, 2), it('b', 4, 9, 4, 2), it('c', 0, 8, 4, 2)]);
  assert.equal(at(out, 'a').y, 5);
  assert.equal(at(out, 'b').y, 9);
  assert.equal(at(out, 'c').y, 8);
  assert.ok(noOverlap(out));
  // items on one another are pushed down, never up
  const hit = G.compact([it('a', 0, 2, 4, 3), it('b', 0, 3, 4, 3)]);
  assert.equal(at(hit, 'a').y, 2);
  assert.equal(at(hit, 'b').y, 5);
});

test('grid: a moved item keeps its place; a taken place sends it to the nearest free one, the others never move', () => {
  const items = [it('a', 0, 0, 6, 3), it('b', 6, 0, 6, 3), it('c', 0, 3, 6, 3)];
  const free = G.moveTo(items, 'c', 0, 10);
  assert.deepEqual([at(free, 'c').x, at(free, 'c').y], [0, 10], 'a gap above it is fine');
  assert.deepEqual([at(free, 'a').y, at(free, 'b').y], [0, 0]);
  const out = G.moveTo(items, 'c', 0, 0);
  assert.ok(noOverlap(out));
  assert.deepEqual([at(out, 'a').x, at(out, 'a').y, at(out, 'b').x, at(out, 'b').y], [0, 0, 6, 0], 'nobody was pulled along');
  assert.equal(at(out, 'c').y, 3, 'c snapped to the nearest free place');
  const far = G.moveTo(items, 'a', 99, -5);
  assert.equal(at(far, 'a').x <= 6, true);
  assert.ok(noOverlap(far));
  assert.deepEqual(G.moveTo(items, 'zz', 1, 1), items);
  assert.equal(items[2].y, 3, 'the input is never changed');
});

test('grid: the sites card dragged down leaves a gap and the clock card stays', () => {
  const items = [it('h', 0, 0, 12, 6, 'hero'), it('t', 0, 6, 12, 4, 'tiles')];
  const out = G.moveTo(items, 't', 0, 14);
  assert.deepEqual([at(out, 'h').x, at(out, 'h').y, at(out, 'h').h], [0, 0, 6]);
  assert.equal(at(out, 't').y, 14);
  assert.ok(noOverlap(out));
  // and the clock card back down over it does not pull it up
  const back = G.moveTo(out, 'h', 0, 9);
  assert.equal(at(back, 't').y, 14);
  assert.ok(noOverlap(back));
});

test('grid: a card that needs more or fewer rows moves what is below it by the same rows, gap kept', () => {
  const items = [it('h', 0, 0, 12, 6, 'hero'), it('t', 0, 9, 12, 4, 'tiles')];
  const grown = G.setHeight(items, 'h', 8);
  assert.equal(at(grown, 't').y, 11);
  const shrunk = G.setHeight(items, 'h', 5);
  assert.equal(at(shrunk, 't').y, 8);
  assert.ok(noOverlap(grown) && noOverlap(shrunk));
});

test('grid: the page draws no column lines in edit mode', () => {
  const css = fs.readFileSync(path.join(dir, 'ntp.css'), 'utf8');
  const js = fs.readFileSync(path.join(dir, 'app.js'), 'utf8');
  assert.equal(/gridlines/.test(css + js), false);
});

test('grid: resize snaps inside the widget\'s own limits and the grid', () => {
  const items = [it('a', 0, 0, 4, 3), it('b', 4, 0, 4, 3), it('c', 8, 0, 4, 3)];
  const big = G.resizeTo(items, 'a', 9, 9, { w: 2, h: 2 }, { w: 6, h: 5 });
  assert.deepEqual([at(big, 'a').w, at(big, 'a').h], [4, 5], 'it stops short of b');
  assert.ok(noOverlap(big));
  assert.equal(at(big, 'b').x, 4);
  const small = G.resizeTo(items, 'a', 0, 0, { w: 2, h: 2 }, { w: 6, h: 5 });
  assert.deepEqual([at(small, 'a').w, at(small, 'a').h], [2, 2]);
  const edge = G.resizeTo(items, 'c', 9, 3, { w: 2, h: 2 }, { w: 12, h: 12 });
  assert.equal(at(edge, 'c').x + at(edge, 'c').w <= 12, true);
});

test('grid: the first free spot is in reading order', () => {
  const items = [it('a', 0, 0, 6, 3), it('b', 6, 0, 3, 3)];
  assert.deepEqual(G.findSpot(items, 3, 3), { x: 9, y: 0 });
  assert.deepEqual(G.findSpot(items, 6, 3), { x: 0, y: 3 });
  assert.deepEqual(G.findSpot([], 12, 2), { x: 0, y: 0 });
});

test('grid: pixels to cells and back', () => {
  const geo = G.geometry(1120);
  assert.ok(Math.abs(geo.colW - (1120 - 11 * 14) / 12) < 1e-9);
  const it1 = it('a', 2, 3, 4, 2);
  const r = G.rect(it1, geo);
  assert.deepEqual(G.cellAt(r.x + 3, r.y - 4, geo), { x: 2, y: 3 });
  assert.deepEqual(G.cellAt(r.x + geo.pitchX * 0.6, r.y, geo), { x: 3, y: 3 });
  assert.deepEqual(G.snapSize(r.w, r.h, geo), { w: 4, h: 2 });
  assert.deepEqual(G.snapSize(r.w + geo.pitchX * 0.6, r.h, geo), { w: 5, h: 2 });
  assert.equal(G.rowsFor(geo.rowH, geo), 1);
  assert.equal(G.rowsFor(geo.rowH + 1, geo), 2);
  assert.ok(G.geometry(10).colW >= 8, 'never a zero width column');
});

test('drag: the slot holds still while the hand trembles on a line', () => {
  const pitch = 64;
  for (const margin of [undefined, 0.2]) {
    let cell = 3, changes = 0;
    // to the half way line between 3 and 4, then 40 trembles of 2 px each side of it
    for (const px of [200, 215, 224, ...Array.from({ length: 40 }, (_, i) => 224 + (i % 2 ? 2 : -2))]) {
      const next = G.stickyCell(cell, px, pitch, margin);
      if (next !== cell) { cell = next; changes++; }
    }
    assert.equal(changes, 0);
  }
  assert.equal(G.stickyCell(3, 3.71 * pitch, pitch), 4, 'well past the line it moves');
  assert.equal(G.stickyCell(4, 3.4 * pitch, pitch), 4, 'and keeps the new cell on the way back');
  assert.equal(G.stickyCell(4, 3.29 * pitch, pitch), 3);
  assert.equal(G.stickyCell(null, 2.6 * pitch, pitch), 3);
});

test('drag: a one way sweep visits each cell once and never steps back', () => {
  let cell = 0;
  const seen = [0];
  for (let px = 0; px <= 640; px += 3) {
    const next = G.stickyCell(cell, px + (px % 2 ? 2 : -2), 64);
    if (next !== cell) { cell = next; seen.push(next); }
  }
  assert.deepEqual(seen, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
});

test('drag: a tile takes another slot only when clearly nearer to it', () => {
  const rects = [0, 1, 2].map((i) => ({ x: i * 120, y: 0, w: 100, h: 100 }));
  assert.equal(C.nearestSlot(rects, 112, 50, 0, 16), 0, 'just past half way');
  assert.equal(C.nearestSlot(rects, 112, 50, 1, 16), 1, 'the same point keeps either');
  assert.equal(C.nearestSlot(rects, 122, 50, 0, 16), 1);
  assert.equal(C.nearestSlot(rects, 122, 50, 9, 16), 1, 'an unknown slot is no anchor');
  assert.equal(C.nearestSlot([], 1, 1, 0, 16), -1);
});

test('drag: a held card moves nothing else until the drop (the page code)', () => {
  const app = fs.readFileSync(path.join(dir, 'app.js'), 'utf8');
  const body = (name) => app.slice(app.indexOf('function ' + name + '('), app.indexOf('\n  }', app.indexOf('function ' + name + '(')));
  assert.match(body('place'), /if \(dragging && dragging\.started\) return;/);
  for (const name of ['dragMove', 'tileMove']) assert.doesNotMatch(body(name), /place\(|insertBefore\(d\.b|appendChild\(c\.el|commit\(|saveLayout/, name);
});

test('tiles: a right click opens our own menu, whose Remove asks the app to remove (the page code)', () => {
  const app = fs.readFileSync(path.join(dir, 'app.js'), 'utf8');
  assert.match(app, /addEventListener\('contextmenu', function \(e\) \{ e\.preventDefault\(\); e\.stopPropagation\(\); tileMenu\(b,/);
  const body = app.slice(app.indexOf('function tileMenu('), app.indexOf('function removeTile('));
  assert.match(body, /'Remove'/);
  assert.match(body, /removeTile\(b, 'remove'\)/);
  assert.doesNotMatch(body, /innerHTML/, 'a tile label never becomes markup');
  assert.match(app, /op: op \|\| 'hide', url: url, kind: kind/);
});

test('grid: undo and redo walk a bounded history', () => {
  const h = new G.History(3);
  h.push('1'); h.push('2'); h.push('3'); h.push('4');
  assert.equal(h.past.length, 3, 'bounded');
  assert.equal(h.undo('5'), '4');
  assert.equal(h.undo('4'), '3');
  assert.equal(h.redo('3'), '4');
  assert.equal(h.canRedo(), true);
  h.push('x');
  assert.equal(h.canRedo(), false, 'a new change forgets the redo list');
  assert.equal(new G.History().undo('a'), null);
});

test('grid: a saved layout is cleaned like the app cleans it', () => {
  const raw = {
    items: [
      { id: 'a', kind: 'hero', x: 0, y: 0, w: 12, h: 6 }, { id: 'b', kind: 'tiles', x: 0, y: 6, w: 12, h: 4 },
      { id: 'c', kind: 'widget', wid: 'weather', x: 8, y: 0, w: 5, h: 4 }, { id: 'd', kind: 'widget', wid: 'weather', x: 0, y: 10, w: 4, h: 4, opts: { u: 'C', bad: [1], 'x y': 1, n: 4 } },
      { id: 'a', kind: 'widget', wid: 'notes', x: 4, y: 10, w: 4, h: 4 }, { id: 'e', kind: 'hero', x: 0, y: 30, w: 4, h: 2 },
      { id: 'f', kind: 'evil', x: 0, y: 0, w: 1, h: 1 }, { id: 'g', kind: 'widget', wid: '../x', x: 0, y: 0, w: 1, h: 1 }, { id: 'h', kind: 'widget', wid: 'ok-w', x: 0.5, y: 0, w: 1, h: 1 }, null, 5,
    ],
    place: { name: 'Oslo', lat: 59.9139, lon: 10.7522 }, preset: 'dashboard',
  };
  const l = G.cleanLayout(raw);
  assert.deepEqual(l.items.map((i) => i.id), ['a', 'b', 'd']);
  assert.deepEqual(l.items[2].opts, { u: 'C', n: 4 });
  assert.deepEqual(l.place, { name: 'Oslo', lat: 59.91, lon: 10.75 });
  assert.equal(l.preset, 'dashboard');
  assert.equal(G.cleanLayout(null).items.length, 0);
  assert.equal(G.cleanLayout({ items: 'x', place: { name: 'a', lat: 99, lon: 0 } }).place, null);
  const many = G.cleanLayout({ items: Array.from({ length: 30 }, (_, i) => ({ id: 'w' + i, kind: 'widget', wid: 'notes', x: 0, y: i, w: 4, h: 1 })) });
  assert.equal(many.items.length, G.WIDGETS_MAX);
});

test('grid: every preset is a clean layout without overlaps, and names real widgets', () => {
  for (const name of Object.keys(G.PRESETS)) {
    const items = G.presetItems(name);
    assert.ok(items.length >= 2, name);
    assert.ok(noOverlap(items), name + ' overlaps');
    assert.equal(G.cleanLayout({ items }).items.length, items.length, name + ' is not clean');
    for (const i of items) if (i.kind === 'widget') assert.ok(B.BUILTIN[i.wid], name + ' names ' + i.wid);
    assert.equal(new Set(items.map((i) => i.id)).size, items.length, name + ' repeats an id');
  }
  assert.deepEqual(G.presetItems('nope'), []);
});

/* ------------------------------------------------------------------- look N2: manifests, hosts and the RPC ---- */
const goodManifest = () => ({ id: 'my-widget', name: 'Mine', version: '1.0.0', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 } }, options: [{ key: 'city', type: 'text', label: 'City', default: 'Oslo' }], permissions: ['storage', 'host_fetch'], hosts: ['api.example.com'] });

test('manifest: a good one is kept and defaulted', () => {
  const v = M.validateManifest(goodManifest());
  assert.equal(v.ok, true);
  assert.deepEqual(v.manifest.size.max, { w: 12, h: 12 });
  assert.deepEqual(v.manifest.permissions, ['storage', 'host_fetch']);
  assert.equal(v.manifest.options[0].default, 'Oslo');
});

test('manifest: every rule has a plain error', () => {
  const bad = (f) => { const m = goodManifest(); f(m); const v = M.validateManifest(m); assert.equal(v.ok, false); return v.errors.join(' | '); };
  assert.match(bad((m) => { m.id = 'Bad Id'; }), /id:/);
  assert.match(bad((m) => { m.id = 'a'; }), /id:/);
  assert.match(bad((m) => { m.name = ''; }), /name:/);
  assert.match(bad((m) => { m.permissions = ['root']; }), /not a permission/);
  assert.match(bad((m) => { m.hosts = ['*']; }), /not a host name/);
  assert.match(bad((m) => { m.hosts = ['http://a.com']; }), /not a host name/);
  assert.match(bad((m) => { m.hosts = ['127.0.0.1']; }), /not a host name/);
  assert.match(bad((m) => { m.hosts = []; }), /host_fetch and hosts/);
  assert.match(bad((m) => { m.permissions = ['storage']; }), /host_fetch and hosts/);
  assert.match(bad((m) => { m.size.min = { w: 6, h: 2 }; }), /size:/);
  assert.match(bad((m) => { m.description = 'x'.repeat(9000); }), /too long/);
  assert.equal(M.validateManifest(null).ok, false);
  assert.equal(M.validateManifest([]).ok, false);
  assert.equal(M.validateManifest('x').ok, false);
});

test('manifest: option lists are cleaned, defaults merge only known keys and kinds', () => {
  const v = M.validateManifest({ ...goodManifest(), options: [
    { key: 'n', type: 'number', label: 'N', min: 1, max: 9, default: 3 }, { key: 's', type: 'select', label: 'S', choices: ['a', 'b'], default: 'a' },
    { key: 't', type: 'toggle', label: 'T' }, { key: 'bad key', type: 'text', label: 'X' }, { key: 'u', type: 'select', label: 'U', choices: [] }, { key: 'z', type: 'weird', label: 'Z' },
  ] });
  assert.deepEqual(v.manifest.options.map((o) => o.key), ['n', 's', 't']);
  const m = v.manifest;
  assert.deepEqual(M.optionDefaults(m), { n: 3, s: 'a', t: false });
  assert.deepEqual(M.mergeOptions(m, { n: 99, s: 'zzz', t: 'yes', other: 1 }), { n: 9, s: 'a', t: false });
  assert.deepEqual(M.mergeOptions(m, { n: 5, s: 'b', t: true }), { n: 5, s: 'b', t: true });
  assert.deepEqual(M.mergeOptions(m, null), { n: 3, s: 'a', t: false });
});

test('hosts: a pattern is a name or a subdomain wildcard and nothing wider', () => {
  for (const ok of ['api.open-meteo.com', '*.example.com', 'a-b.c.dev']) assert.equal(M.hostPatternOk(ok), true, ok);
  for (const bad of ['*', '*.*', 'example', '*.com.', '*example.com', 'ex*ample.com', 'Example.com', 'a..b.com', '-a.com', 'a.com/', 'a.com:443', '127.0.0.1', '1.2.3.4', 'a b.com', '', '*.', 'a.1', 5, null]) assert.equal(M.hostPatternOk(bad), false, String(bad));
  const a = ['*.example.com', 'api.other.org'];
  assert.equal(M.hostAllowed('x.example.com', a), true);
  assert.equal(M.hostAllowed('example.com', a), false);
  assert.equal(M.hostAllowed('badexample.com', a), false);
  assert.equal(M.hostAllowed('example.com.evil.net', a), false);
  assert.equal(M.hostAllowed('x.api.other.org', a), false);
  assert.equal(M.hostAllowed('a.com', ['*']), false);
  assert.equal(M.httpsHost('https://API.example.com:443/x?y'), 'api.example.com');
  for (const bad of ['http://a.com/', 'https://u:p@a.com/', 'https://a.com:8443/', 'https://a.com/\nx', 'ftp://a.com', 'javascript:alert(1)', 'https://', '']) assert.equal(M.httpsHost(bad), '', bad);
});

test('rpc: each method needs its approved permission', () => {
  const ctx = { perms: ['storage'], hosts: [] };
  assert.equal(M.validateCall({ v: 1, id: 1, m: 'storage.set', p: { key: 'a', value: '1' } }, ctx).ok, true);
  assert.equal(M.validateCall({ v: 1, id: 2, m: 'fetch', p: { url: 'https://api.example.com/x' } }, ctx).ok, false);
  assert.match(M.validateCall({ v: 1, id: 2, m: 'fetch', p: { url: 'https://api.example.com/x' } }, ctx).err, /host_fetch is not approved/);
  assert.match(M.validateCall({ v: 1, id: 3, m: 'open_url', p: { url: 'https://a.com/' } }, ctx).err, /open_url is not approved/);
  assert.match(M.validateCall({ v: 1, id: 4, m: 'location.get', p: {} }, ctx).err, /location is not approved/);
  assert.equal(M.validateCall({ v: 1, id: 5, m: 'options.get', p: {} }, { perms: [] }).ok, true);
  assert.equal(M.validateCall({ v: 1, id: 5, m: 'log', p: { level: 'info', text: 'x' } }, { perms: [] }).ok, true);
});

test('rpc: fetch only reaches approved https hosts', () => {
  const ctx = { perms: ['host_fetch'], hosts: ['api.example.com', '*.cdn.example.org'] };
  const call = (url) => M.validateCall({ v: 1, id: 1, m: 'fetch', p: { url } }, ctx);
  assert.equal(call('https://api.example.com/v1?x=1').ok, true);
  assert.equal(call('https://a.cdn.example.org/z').ok, true);
  for (const bad of ['http://api.example.com/', 'https://evil.net/', 'https://127.0.0.1/', 'https://localhost/', 'https://[::1]/', 'https://169.254.169.254/latest', 'https://api.example.com.evil.net/', 'https://cdn.example.org/', 'file:///c:/x', 'javascript:1', 'https://api.example.com:8443/', 'https://u:p@api.example.com/', 5, null, undefined]) assert.equal(call(bad).ok, false, String(bad));
});

test('rpc: open_url takes web addresses only', () => {
  const ctx = { perms: ['open_url'] };
  const call = (url) => M.validateCall({ v: 1, id: 1, m: 'open_url', p: { url } }, ctx).ok;
  assert.equal(call('https://a.com/x'), true);
  assert.equal(call('http://a.com/x'), true);
  for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'file:///c:/x', 'chrome://settings', 'ftp://a', 'https://a b.com', 'https://a.com/' + 'x'.repeat(2000), '', 5]) assert.equal(call(bad), false, String(bad));
});

test('rpc: storage keys and sizes', () => {
  const ctx = { perms: ['storage'] };
  const set = (key, value) => M.validateCall({ v: 1, id: 1, m: 'storage.set', p: { key, value } }, ctx).ok;
  assert.equal(set('k_1.a:b-c', 'x'), true);
  assert.equal(set('k'.repeat(64), ''), true);
  assert.equal(set('k'.repeat(65), 'x'), false);
  assert.equal(set('bad key', 'x'), false);
  assert.equal(set('__proto__ x', 'x'), false);
  assert.equal(set('k', 'x'.repeat(65536)), true);
  assert.equal(set('k', 'x'.repeat(65537)), false);
  assert.equal(set('k', 5), false);
  assert.equal(set('k', { a: 1 }), false);
});

test('rpc: nothing a widget sends can throw or name a method that is not on the list', () => {
  const ctx = { perms: M.PERMS.slice(), hosts: ['api.example.com'] };
  const junk = [null, undefined, 5, 'x', [], {}, { v: 1 }, { v: 2, id: 1, m: 'ready' }, { v: 1, id: 0, m: 'ready' }, { v: 1, id: -1, m: 'ready' }, { v: 1, id: 1.5, m: 'ready' }, { v: 1, id: '1', m: 'ready' },
    { v: 1, id: 1, m: 'eval', p: { code: '1' } }, { v: 1, id: 1, m: '__proto__' }, { v: 1, id: 1, m: 'constructor' }, { v: 1, id: 1, m: 'toString' }, { v: 1, id: 1, m: 'hasOwnProperty' }, { v: 1, id: 1, m: ['ready'] },
    { v: 1, id: 1, m: 'fetch', p: null }, { v: 1, id: 1, m: 'fetch', p: [] }, { v: 1, id: 1, m: 'resize', p: { h: NaN } }, { v: 1, id: 1, m: 'resize', p: { h: Infinity } }, { v: 1, id: 1, m: 'resize', p: { h: 99999 } },
    { v: 1, id: 1, m: 'log', p: { level: 'fatal', text: 'x' } }, { v: 1, id: 1, m: 'storage.get', p: { key: 5 } }];
  const evil = {}; Object.defineProperty(evil, 'm', { get() { throw new Error('boom'); } }); junk.push(evil);
  const loop = { v: 1, id: 1, m: 'log', p: {} }; loop.p.self = loop; loop.p.level = 'log'; loop.p.text = 'x'; junk.push(loop);
  for (const j of junk) {
    let r;
    assert.doesNotThrow(() => { r = M.validateCall(j, ctx); }, JSON.stringify(Object.keys(j || {})));
    if (r.ok) assert.ok(M.METHOD_NAMES.includes(r.m), 'accepted ' + r.m + ' for ' + String(j && j.m));
  }
  const ok = M.validateCall({ v: 1, id: 7, m: 'resize', p: { h: 300.4 } }, ctx);
  assert.deepEqual([ok.ok, ok.p.h], [true, 300]);
  assert.deepEqual(M.METHOD_NAMES.slice().sort(), ['data.bookmarks', 'data.downloads', 'data.shop_searches', 'data.system', 'data.top_sites', 'feed.read', 'fetch', 'fetch.image', 'location.get', 'log', 'open_url', 'options.get', 'place.search', 'price.read', 'ready', 'resize', 'storage.get', 'storage.keys', 'storage.remove', 'storage.set', 'toast']);
});

test('rpc: a message over the size cap is refused whatever it says', () => {
  const big = { v: 1, id: 1, m: 'log', p: { level: 'log', text: 'x'.repeat(2000) }, junk: 'y'.repeat(M.MESSAGE_MAX) };
  assert.match(M.validateCall(big, { perms: [] }).err, /too large/);
});

test('rpc: a token bucket allows a burst and then the rate', () => {
  const b = new M.Bucket(2, 3);
  assert.deepEqual([b.take(0), b.take(0), b.take(0), b.take(0)], [true, true, true, false]);
  assert.equal(b.take(500), true);
  assert.equal(b.take(500), false);
  assert.equal(b.take(10000), true);
});

test('permissions are described in plain words, one line each', () => {
  const d = M.describePermissions({ permissions: ['host_fetch', 'storage', 'open_url', 'location'], hosts: ['a.com', 'b.org'] });
  assert.equal(d.length, 5);
  assert.equal(d[4].risk, 'high');
  assert.match(d[0].text, /a\.com, b\.org/);
  assert.equal(M.describePermissions({ permissions: [], hosts: [] })[0].perm, 'none');
});

test('files: a widget comes from .json or .html, a page from an export, and nothing is approved', () => {
  const j = M.parseWidgetFile(JSON.stringify({ manifest: goodManifest(), html: '<p>x</p>', js: '1' }), 'w.json');
  assert.equal(j.ok, true); assert.equal(j.kind, 'widget'); assert.equal(j.widget.manifest.id, 'my-widget');
  const h = M.parseWidgetFile('<title>Cool Thing</title><div id=a>hi</div><script>var x = 1;</script><script>x++</script>', 'cool-thing.html');
  assert.equal(h.ok, true); assert.equal(h.widget.manifest.id, 'cool-thing'); assert.equal(h.widget.manifest.name, 'Cool Thing');
  assert.match(h.widget.js, /var x = 1;[\s\S]*x\+\+/); assert.doesNotMatch(h.widget.html, /script/); assert.deepEqual(h.widget.manifest.permissions, []);
  const b = M.parseWidgetFile(JSON.stringify({ flare_newtab: 1, layout: { items: [] }, widgets: [{ manifest: goodManifest(), html: '', js: '' }] }), 'page.json');
  assert.equal(b.ok, true); assert.equal(b.kind, 'bundle'); assert.equal(b.widgets.length, 1);
  assert.equal(M.parseWidgetFile('not json', 'x.json').ok, false);
  assert.equal(M.parseWidgetFile(JSON.stringify({ manifest: { id: 'X' } }), 'x.json').ok, false);
  assert.equal(M.parseWidgetFile('x'.repeat(400001), 'x.json').ok, false);
  assert.equal(M.parseWidgetFile(JSON.stringify({ manifest: goodManifest(), html: 'x'.repeat(100001) }), 'x.json').ok, false);
  assert.equal(M.parseWidgetFile(JSON.stringify({ manifest: { ...goodManifest(), hosts: ['*'] } }), 'x.json').ok, false);
});

/* ------------------------------------------------------------------------------- look N2: the widget frame ---- */
test('frame: the page of a widget has a policy that closes the network, and our script runs first', () => {
  const doc = WG.buildSrcdoc('<p>hi</p>', 'console.log(1)', { name: 'dark', dark: true, tokens: { accent: '#ff8800', text: 'red;background:url(x)' } });
  assert.match(doc, /Content-Security-Policy/);
  assert.match(doc, /connect-src 'none'/);
  assert.match(doc, /default-src 'none'/);
  assert.match(doc, /frame-src 'none'/);
  assert.match(doc, /form-action 'none'/);
  assert.match(doc, /base-uri 'none'/);
  assert.doesNotMatch(doc, /https?:\/\//);
  assert.ok(doc.indexOf('Content-Security-Policy') < doc.indexOf('<p>hi</p>'), 'policy before the widget\'s own html');
  assert.ok(doc.indexOf('window.widget') < doc.indexOf('console.log(1)'), 'sdk before the widget\'s script');
  assert.match(doc, /--t-accent:#ff8800/);
  assert.doesNotMatch(doc, /url\(x\)/, 'a token that is not a colour never reaches the page');
  assert.match(doc, /color-scheme:dark/);
});

test('frame: a script tag in the widget\'s own code cannot end the script early', () => {
  const doc = WG.buildSrcdoc('', 'var s = "</script><img src=x onerror=1>";', null);
  const user = doc.slice(doc.lastIndexOf('<script>'));
  assert.equal((user.match(/<\/script>/g) || []).length, 1);
});

test('frame: the sdk is plain code that parses on its own and talks only through a port', () => {
  const src = WG.sdk.toString();
  assert.doesNotThrow(() => new Function('(' + src + ')'));
  assert.doesNotMatch(src, /\b(XMLHttpRequest|WebSocket|sendBeacon|eval|localStorage|document\.cookie)\b/);
  assert.match(src, /e\.source !== window\.parent/, 'only the parent may hand over the port');
  assert.match(src, /fbInit/);
});

test('shipped widgets: manifests are valid, hosts are pinned, scripts parse, no secrets', () => {
  assert.equal(new Set(B.ORDER).size, B.ORDER.length);
  assert.deepEqual(Object.keys(B.BUILTIN).sort(), B.ORDER.slice().sort());
  for (const id of B.ORDER) {
    const d = B.BUILTIN[id];
    const v = M.validateManifest(d.manifest);
    assert.equal(v.ok, true, id + ': ' + (v.errors || []).join(' '));
    assert.equal(d.manifest.id, id);
    assert.doesNotThrow(() => new Function(d.js), id + ' script');
    assert.equal(d.js.includes('\u2014') || d.html.includes('\u2014'), false);
    // every address in a script that can fetch is on a host the manifest declares (others only open links)
    if (d.manifest.permissions.includes('host_fetch')) for (const m of d.js.matchAll(/https?:\/\/([a-z0-9.-]+)/g)) {
      if (['www.prisjakt.no', 'www.amazon.de', 'www.finn.no', 'www.komplett.no', 'camelcamelcamel.com', 'open-meteo.com', 'news.ycombinator.com', 'entur.no', 'github.com', 'apod.nasa.gov', 'www.entur.no', 'www.coinbase.com'].includes(m[1])) continue;
      assert.ok(M.hostAllowed(m[1], d.manifest.hosts) || m[1] === 'www.w3.org', id + ' reaches ' + m[1] + ' without declaring it');
    }
    assert.ok(d.manifest.size.default.w >= d.manifest.size.min.w);
  }
});

test('templates: each one is a valid widget a person can start from', () => {
  assert.deepEqual(B.TEMPLATES.map((t) => t.id), ['hello', 'big-clock', 'fetch-json', 'counter']);
  for (const t of B.TEMPLATES) {
    assert.equal(M.validateManifest(t.manifest).ok, true, t.id);
    assert.doesNotThrow(() => new Function(t.js), t.id);
    assert.equal(B.BUILTIN[t.manifest.id], undefined, t.id + ' must not take a shipped id');
  }
});

/* ------------------------------------------------------------------------ look N4: attacks that must fail ---- */

test('attack: a wallpaper name that is a path, an address or an encoded path is dropped', () => {
  for (const bad of ['../x.mp4', 'media/../x.mp4', 'media/..%2fx.mp4', 'media/%2e%2e/x.mp4', 'media\\x.mp4', 'media/x.mp4\0.exe', 'https://evil.example/x.mp4', '//evil.example/media/x.mp4', 'file:///c:/x.mp4', 'media/' + 'a'.repeat(60) + '.mp4', 'media/a.mp4.exe', 'media/.mp4', 'MEDIA/a.mp4', 'media/a/b.mp4', 5, {}, [], null]) {
    const w = W.cleanWall({ kind: 'video', media: bad });
    assert.equal(w.media, '', 'kept ' + JSON.stringify(bad));
  }
  assert.equal(W.cleanWall({ kind: 'video', media: 'media/wall-0123456789ab.mp4' }).media, 'media/wall-0123456789ab.mp4');
});

test('attack: a manifest cannot smuggle keys, hosts or sizes', () => {
  const bad = (f) => { const m = goodManifest(); f(m); return M.validateManifest(m); };
  for (const host of ['a.com@evil.net', 'api.example.com.', 'api.example.com:8443', 'api.example.com/path', 'a\u0430.com', 'a.com\n.evil.net', ' a.com', '*.com', '*.', '*.*.com', 'localhost', '[::1]', '0x7f.1', '2130706433', 'a..com', '-a.com', 'a_b.com', 'x'.repeat(260) + '.com']) {
    const v = bad((m) => { m.hosts = [host]; });
    assert.equal(v.ok, false, 'accepted host ' + JSON.stringify(host));
  }
  assert.equal(bad((m) => { m.hosts = Array.from({ length: 9 }, (_, i) => 'a' + i + '.example.com'); }).ok, false);
  const many = bad((m) => { m.options = Array.from({ length: 13 }, (_, i) => ({ key: 'k' + i, type: 'text', label: 'L', default: '' })); });
  assert.ok(!many.ok || many.manifest.options.length <= 12);
  const hole = bad((m) => { m.options = new Array(5e6); });
  assert.ok(!hole.ok || hole.manifest.options.length <= 12);
  assert.equal(bad((m) => { m.id = 'constructor'; }).ok === true ? M.validateManifest({ ...goodManifest(), id: 'constructor' }).manifest.id : 'refused', 'constructor');
  const neg = bad((m) => { m.size = { min: { w: -1, h: 2 }, default: { w: 4, h: 3 } }; });
  assert.ok(!neg.ok || neg.manifest.size.min.w >= 1);
  assert.equal(bad((m) => { m.size = { min: { w: 2, h: 2 }, default: { w: 4, h: 3 }, max: { w: 1e9, h: 1e9 } }; }).ok && M.validateManifest({ ...goodManifest(), size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 }, max: { w: 1e9, h: 1e9 } } }).manifest.size.max.w <= 12, true);
  // unknown fields and prototype keys never reach the clean manifest
  const polluted = JSON.parse('{"id":"my-widget","name":"Mine","version":"1","size":{"min":{"w":2,"h":2},"default":{"w":4,"h":3}},"permissions":[],"__proto__":{"admin":true},"constructor":{"prototype":{"x":1}},"evil":"yes"}');
  const v = M.validateManifest(polluted);
  assert.equal(v.ok, true);
  assert.equal(v.manifest.evil, undefined); assert.equal(v.manifest.admin, undefined); assert.equal(({}).admin, undefined);
  assert.equal(Object.prototype.hasOwnProperty.call(v.manifest, '__proto__'), false);
});

test('attack: a file that says __proto__ or is nested a thousand deep pollutes and crashes nothing', () => {
  const r = M.parseWidgetFile('{"__proto__":{"polluted":1},"manifest":{"id":"x"}}', 'x.json');
  assert.equal(r.ok, false); assert.equal(({}).polluted, undefined);
  const deep = '['.repeat(5000) + ']'.repeat(5000);
  assert.doesNotThrow(() => M.parseWidgetFile(deep, 'x.json'));
  assert.doesNotThrow(() => G.cleanLayout(JSON.parse('{"v":1,"items":[{"kind":"widget","wid":"__proto__","x":0,"y":0,"w":4,"h":4,"opts":{"__proto__":{"a":1},"constructor":1}}]}')));
  assert.equal(({}).a, undefined);
});

test('attack: a layout with a million items, NaN and huge numbers is cut to the grid', () => {
  const items = []; for (let i = 0; i < 100000; i++) items.push({ id: 'i' + i, kind: 'widget', wid: 'clock', x: 1e9, y: -5, w: NaN, h: Infinity, opts: {} });
  const l = G.cleanLayout({ v: 1, set: true, items });
  assert.ok(l.items.length <= 24, 'items ' + l.items.length);
  for (const it of l.items) { assert.ok(it.x >= 0 && it.x + it.w <= 12, JSON.stringify(it)); assert.ok(Number.isInteger(it.y) && it.y >= 0 && it.y < 500); assert.ok(it.w >= 1 && it.h >= 1 && it.h <= 40); }
  assert.ok(l.items.filter((i) => i.kind === 'widget').length <= 12);
});

test('attack: tiles and the search text from damaged data stay plain', () => {
  const t = C.cleanTiles([{ url: 'javascript:alert(1)', label: 'x' }, { url: 'data:text/html,x', label: 'y' }, { url: 'file:///c:/x', label: 'z' }, { url: 'https://ok.example/', label: '<img src=x onerror=1>', icon: 'javascript:1' }, { url: 'https://ok.example/', label: 'a', icon: 'data:text/html;base64,AAAA' }]);
  for (const x of t) { assert.match(x.url, /^https?:/); assert.ok(!x.icon || /^data:image\/png;base64,/.test(x.icon), String(x.icon)); }
  assert.ok(t.length <= 2);
});

test('attack: a message flood gets the burst and then almost nothing', () => {
  const b = new M.Bucket(30, 60);
  let ok = 0; for (let i = 0; i < 100000; i++) if (b.take(i % 1000 === 0 ? 1 : 0)) ok++;
  assert.ok(ok < 200, 'let through ' + ok);
});

test('attack: the page and widget sources hold no eval, no inner html with data, no remote script', () => {
  for (const f of ['app.js', 'core.js', 'grid.js', 'manifest.js', 'studio.js', 'walls.js', 'widgets.js']) {
    const s = fs.readFileSync(path.join(dir, f), 'utf8');
    assert.doesNotMatch(s, /\beval\s*\(/, f + ' uses eval');
    assert.doesNotMatch(s, /new Function\s*\(/, f + ' builds code');
    assert.doesNotMatch(s, /document\.write\s*\(/, f + ' writes the document');
    assert.doesNotMatch(s, /<script[^>]+src=["']?https?:/i, f + ' loads a remote script');
  }
  // the host page (the only one with the bridge) never turns a widget's or a site's text into markup
  for (const f of ['app.js', 'studio.js', 'grid.js', 'core.js', 'manifest.js']) {
    assert.doesNotMatch(fs.readFileSync(path.join(dir, f), 'utf8'), /\.(innerHTML|outerHTML)\s*=|insertAdjacentHTML/, f + ' writes markup');
  }
  const html = fs.readFileSync(path.join(dir, 'index.html'), 'utf8');
  assert.doesNotMatch(html, /<script[^>]+src=["']?(https?:)?\/\//i);
  assert.match(html, /connect-src 'none'/); assert.match(html, /frame-src about:/); assert.match(html, /object-src 'none'/);
});

/* ---- Edit mode: a click on empty ground leaves it, every change is saved (2026-12-17) ---- */
const fake = (...keep) => ({ closest: (sel) => (keep.some((k) => sel.split(',').map((x) => x.trim()).includes(k)) ? {} : null) });

test('empty ground: a card, tile, control, toolbar, menu, panel or sheet is not empty; the page and the grid are', () => {
  for (const k of ['.gi', '.tile', '#etools', '#pop', '#panel', '#sheet', '#editBtn', 'button', 'a', 'input', 'select', '.toasts', '[role="dialog"]']) {
    assert.equal(C.emptyGround(fake(k)), false, k);
  }
  assert.equal(C.emptyGround(fake()), true, 'the page or the grid itself');
  assert.equal(C.emptyGround({}), true, 'the document');
  assert.equal(C.emptyGround(null), false);
  assert.ok(C.EMPTY_KEEP.includes('.gi') && C.EMPTY_KEEP.includes('#etools'));
});

test('a click on empty ground leaves edit mode only when nothing else is going on', () => {
  const ok = { editing: true, downEmpty: true, upEmpty: true, held: false, overlay: false, sinceDrag: 5000 };
  assert.equal(C.leaveOnEmptyClick(ok), true);
  assert.equal(C.leaveOnEmptyClick({ ...ok, editing: false }), false, 'not editing');
  assert.equal(C.leaveOnEmptyClick({ ...ok, downEmpty: false }), false, 'pressed on a card, released on empty ground (a drag)');
  assert.equal(C.leaveOnEmptyClick({ ...ok, upEmpty: false }), false, 'pressed on empty ground, released on a card');
  assert.equal(C.leaveOnEmptyClick({ ...ok, held: true }), false, 'a card is held');
  assert.equal(C.leaveOnEmptyClick({ ...ok, sinceDrag: 50 }), false, 'right after a drop');
  assert.equal(C.leaveOnEmptyClick({ ...ok, sinceDrag: 399 }), false);
  assert.equal(C.leaveOnEmptyClick({ ...ok, sinceDrag: 400 }), true);
  assert.equal(C.leaveOnEmptyClick({ ...ok, overlay: true }), false, 'the press closed a menu or sheet');
  assert.equal(C.leaveOnEmptyClick({ ...ok, sinceDrag: Infinity }), true, 'no drag yet');
  assert.equal(C.leaveOnEmptyClick(null), false);
});

test('edit mode saves every change at once and sends what waits when it ends', () => {
  const src = fs.readFileSync(path.join(dir, 'app.js'), 'utf8');
  const wait = Number(/var SAVE_WAIT = (\d+)/.exec(src)[1]);
  assert.ok(wait <= 150, 'the wait only joins the steps of one gesture, not ' + wait + ' ms');
  // Leaving by any route (Done, Escape, an empty click, the edit button) goes through setEditing, which flushes first.
  assert.match(src, /function setEditing\(on\) \{\s*if \(!on\) flushSaves\(\);/);
  assert.match(src, /function flushSaves\(\) \{ sendLayout\(\); sendWall\(\); sendUi\(\); \}/);
  assert.match(src, /addEventListener\('pagehide', flushSaves\)/);
  // The ways out all call setEditing(false): Done, Escape, the empty click.
  assert.match(src, /'done', 'Done', 'check', 'primary', function \(\) \{ setEditing\(false\); \}/);
  assert.match(src, /Escape'\) \{ if \(S\.editing\) setEditing\(false\)/);
  assert.match(src, /C\.leaveOnEmptyClick\(.*\)\) setEditing\(false\)/);
});

// Audit 2026-12-23: what widgets keep.
function shippedJs(id) { return B.BUILTIN[id].js; }

test('storage: any city or feed gives a key the app takes, and plain keys stay as they are', () => {
  const m = /W\.storageKey = (function \(s\) \{[\s\S]*?\n    \});/.exec(WG.sdk.toString());
  const key = new Function('return ' + m[1])();
  assert.equal(key('place:oslo'), 'place:oslo');
  const texts = ['place:new york', 'place:tromsø', 'place:ålesund', 'cache.feed:https://example.com/rss?a=1&b=2', 'x'.repeat(500), 'x'.repeat(501), '', '東京'];
  const keys = texts.map(key);
  keys.forEach((k) => assert.match(k, M.KEY_RE));
  assert.equal(new Set(keys).size, texts.length);
});

test('storage: the size limit counts bytes, as the app does', () => {
  const g = { perms: ['storage'], hosts: [] };
  const call = (value) => M.validateCall({ v: 1, id: 1, m: 'storage.set', p: { key: 'k', value } }, g).ok;
  assert.equal(call('x'.repeat(65536)), true);
  assert.equal(call('å'.repeat(32768)), true);
  assert.equal(call('å'.repeat(32769)), false);
});

function inst(deps) {
  const i = Object.create(WG.Instance.prototype);
  const out = [];
  Object.assign(i, { wid: 'todo', deps, logs: [], errors: 0, perms: ['storage'], hosts: [], bucket: { take: () => true }, port: { postMessage: (m) => out.push(m) } });
  return { i, out };
}
const settle = () => new Promise((r) => setTimeout(r, 5));

test('storage: a refused save says so and the old value stays', async () => {
  const { i, out } = inst({ storageLoad: async () => ({ a: '1' }), storageSet: async () => { throw new Error('the quota is full'); } });
  i.onCall({ v: 1, id: 1, m: 'storage.set', p: { key: 'a', value: '2' } });
  await settle();
  assert.equal(out[0].ok, false);
  assert.match(out[0].err, /quota/);
  i.onCall({ v: 1, id: 2, m: 'storage.get', p: { key: 'a' } });
  await settle();
  assert.equal(out[1].r.value, '1');
});

test('storage: a change made on another page reaches this one', async () => {
  const { i, out } = inst({ storageLoad: async () => ({ a: '1', b: '1' }), storageSet: async () => {} });
  i.stored('a', '9'); // never read yet: nothing to correct
  i.onCall({ v: 1, id: 1, m: 'storage.get', p: { key: 'a' } });
  await settle();
  i.stored('a', '2');
  await settle();
  assert.deepEqual(out[1], { v: 1, ev: 'stored', key: 'a' });
  i.onCall({ v: 1, id: 2, m: 'storage.get', p: { key: 'a' } });
  await settle();
  assert.equal(out[2].r.value, '2');
  i.stored(null, null);
  await settle();
  i.onCall({ v: 1, id: 3, m: 'storage.keys', p: {} });
  await settle();
  assert.deepEqual(out.at(-1).r.keys, []);
});

test('price watch: a shop that refused is asked again when its day is over', () => {
  const src = shippedJs('pricewatch');
  assert.ok(!/SIX \+ 60000 && !\//.test(src), 'the due list goes by time, not by the words of an old error');
  assert.match(src, /!\(i\.wait > Date\.now\(\)\)/);
});

// Audit 2026-12-23: the page script itself, run whole on a small stand-in document (page.mjs).
const VIDEO = { kind: 'video', media: 'media/wall-ab12.mp4' };
const CUSTOM = { custom: true, manifest: { id: 'mine', name: 'Mine', version: '1.0.0', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 }, max: { w: 12, h: 12 } }, options: [{ key: 'big', type: 'toggle', label: 'Big', default: false }, { key: 'city', type: 'text', label: 'City', default: 'Oslo' }], permissions: ['location'], hosts: [] }, approved: { hosts: [], perms: ['location'] } };
const card = (id, opts, y = 0) => ({ id, kind: 'widget', wid: 'mine', x: 0, y, w: 4, h: 3, opts });
const layoutOf = (...items) => ({ v: 1, set: true, items, place: null, preset: '' });
async function page(state) {
  const p = openPage(dir, { C, W, G, M, B }, state && { layout: layoutOf(), widgets: [CUSTOM], ...state });
  await p.tick(1000);
  return p;
}

test('wallpaper: a video that is no longer the wallpaper stops and lets go of its file', async () => {
  for (const next of [{ kind: 'plain' }, { kind: 'aurora' }, { kind: 'picture', media: 'media/wall-cd34.jpg' }, { kind: 'video', media: '' }]) {
    const p = await page({ prefs: { wall: VIDEO } }), vid = p.ids.wvid;
    vid.loaded();
    assert.equal(vid.paused, false);
    p.setWall(next);
    assert.equal(vid.paused, true, next.kind);
    assert.equal(vid.hasAttribute('src'), false, next.kind);
    assert.equal(vid.readyState, 0, next.kind + ': without load() the element keeps the file');
    p.setWall(VIDEO);
    assert.equal(vid.getAttribute('src'), VIDEO.media);
    vid.loaded();
    assert.equal(vid.paused, false, 'chosen again, it plays');
  }
});

test('wallpaper: no poster is kept from a video that was left at once, and the next time it is made', async () => {
  const p = await page({ prefs: { wall: VIDEO } }), vid = p.ids.wvid;
  vid.loaded();
  p.setWall({ kind: 'plain', media: VIDEO.media });
  await p.tick(1000);
  assert.equal(p.S.wall.poster, '');
  assert.deepEqual(p.posters, []);
  p.setWall(VIDEO);
  vid.loaded();
  await p.tick(1000);
  assert.deepEqual(p.posters, [4]);
  assert.match(p.S.wall.poster, /^data:image\/jpeg/);
});

test('wallpaper: nothing is drawn before the saved settings are in, and without them the page still has one', async () => {
  assert.deepEqual((await page({ prefs: { wall: { kind: 'plain' } } })).kinds, []);
  const drawn = W.SHADER_IDS.find((k) => k !== 'aurora');
  assert.deepEqual([...new Set((await page({ prefs: { wall: { kind: drawn } } })).kinds)], [drawn]);
  const p = await page(null);
  assert.deepEqual(p.kinds, [], 'the app has not answered yet');
  await p.tick(60000);
  assert.equal(p.engine.kind, 'aurora');
  assert.ok(p.ids.wc.classList.contains('on') && p.root.classList.contains('live'));
});

test('options: a change made on another page reaches the running widget, and only a real change does', async () => {
  const p = await page({ layout: layoutOf(card('a', {})) });
  assert.equal(p.insts.length, 1);
  assert.deepEqual(p.insts[0].options, { big: false, city: 'Oslo' });
  p.push({ push: 'layout', layout: layoutOf(card('a', { big: true, city: 'Bergen' })) });
  await p.tick(100);
  assert.equal(p.insts.length, 1, 'not made again');
  assert.deepEqual(p.insts[0].options, { big: true, city: 'Bergen' });
  // The app may give the keys back in another order, and a card that only moved has the same options.
  p.push({ push: 'layout', layout: layoutOf(card('a', { city: 'Bergen', big: true }, 6)) });
  await p.tick(100);
  assert.equal(p.insts[0].told.length, 1);
});

test('options: undo and redo give the widget the options the layout has', async () => {
  const p = await page({ layout: layoutOf(card('a', {})) });
  p.setEditing(true);
  await p.api.addWidget('mine', {});
  p.card('a').querySelector('.opt').click();
  p.ids.pop.querySelector('.sw-switch').click();
  assert.equal(p.insts[0].options.big, true);
  assert.equal(p.insts[0].told.length, 1);
  const same = () => assert.deepEqual(p.insts[0].options, M.mergeOptions(CUSTOM.manifest, G.find(p.S.layout.items, 'a').opts));
  p.key('z');
  assert.equal(p.insts[0].options.big, false);
  same();
  p.key('y');
  assert.equal(p.insts[0].options.big, true);
  same();
});

test('visible: a widget below the fold stays not visible when the tab is shown again', async () => {
  const p = await page({ layout: layoutOf(card('a', {}), card('b', {}, 40)) });
  const [a, b] = p.insts;
  p.see('a', true); p.see('b', false);
  assert.deepEqual([a.visible, b.visible], [true, false]);
  p.hide(true);
  assert.deepEqual([a.visible, b.visible], [false, false]);
  p.hide(false);
  assert.deepEqual([a.visible, b.visible], [true, false]);
  p.see('b', true);
  assert.equal(b.visible, true);
});

test('visible: a widget made again below the fold does not start as visible', async () => {
  const p = await page({ layout: layoutOf(card('a', {}), card('b', {}, 40)) });
  p.see('a', true); p.see('b', false);
  await p.api.installRecord({ manifest: CUSTOM.manifest, html: '', js: '', approved: CUSTOM.approved });
  await p.tick(100);
  assert.deepEqual(p.insts.map((i) => i.dead), [true, true, false, false]);
  assert.deepEqual(p.insts.slice(2).map((i) => i.visible), [true, false]);
});
