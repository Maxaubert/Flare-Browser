// Tests of the new tab page's pure code (core.js, walls.js). Run: node --test tools/ntp/test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(here, '..', '..', 'crates', 'fb', 'ntp');
const require = createRequire(import.meta.url);
const C = require(path.join(dir, 'core.js'));
const W = require(path.join(dir, 'walls.js'));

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
  const u = C.cleanUi({ name: '  <b>Max</b>\u0000  Aubert-Berg  ', clockSize: 'xl', glass: 7, h24: 'yes', greeting: false });
  assert.equal(u.name, 'bMaxb Aubert-Berg'.slice(0, 24));
  assert.equal(u.clockSize, 'm');
  assert.equal(u.glass, 1);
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

test('no file in the page holds an em-dash or a remote address in code', () => {
  for (const f of fs.readdirSync(dir)) {
    const text = fs.readFileSync(path.join(dir, f), 'utf8');
    assert.equal(text.includes('\u2014'), false, f + ' has an em-dash');
    if (f.endsWith('.js')) assert.equal(/\b(fetch|XMLHttpRequest|WebSocket|EventSource|sendBeacon)\s*\(/.test(text), false, f + ' reaches for the network');
  }
});
