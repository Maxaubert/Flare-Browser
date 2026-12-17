/* Flare new tab: the 12 column grid (pure, no DOM). Node tests load this file; the page loads it as a script.
 * An item is {id, kind: 'hero'|'tiles'|'widget', wid?, x, y, w, h, opts?, auto?}: x and w in columns, y and h in rows. */
(function (root) {
  'use strict';

  var COLS = 12, GAP = 14, ROW = 50, ROWS_MAX = 400, ITEMS_MAX = 24, WIDGETS_MAX = 12;

  function clamp(v, lo, hi) { return v < lo ? lo : v > hi ? hi : v; }
  function copy(it) { var o = {}; for (var k in it) if (Object.prototype.hasOwnProperty.call(it, k)) o[k] = it[k]; return o; }

  function overlaps(a, b) {
    return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
  }

  function byPosition(a, b) { return a.y - b.y || a.x - b.x; }

  /* The first row at or below `it`'s own y where it touches none of `placed`. */
  function freeFrom(it, placed) {
    var probe = copy(it);
    for (var y = it.y; y < ROWS_MAX + 60; y++) {
      probe.y = y;
      var hit = false;
      for (var i = 0; i < placed.length; i++) { if (overlaps(probe, placed[i])) { hit = true; break; } }
      if (!hit) return y;
    }
    return ROWS_MAX;
  }

  /* No gravity (Max, 2026-12-17): rows are absolute and a gap stays a gap. Items only move DOWN, and only when they
   * lie on another one: reading order, the earlier item keeps its place. `first` (an item) is placed before the rest
   * and keeps its place. Returns new items in the old order. */
  function settle(items, first) {
    var placed = [];
    var out = {};
    if (first) { var f = copy(first); placed.push(f); out[f.id] = f; }
    items.slice().filter(function (it) { return !first || it.id !== first.id; }).sort(byPosition).forEach(function (it) {
      var c = copy(it);
      c.y = freeFrom(c, placed);
      placed.push(c); out[c.id] = c;
    });
    return items.map(function (it) { return out[it.id]; });
  }

  function compact(items) { return settle(items, null); }

  function find(items, id) { for (var i = 0; i < items.length; i++) if (items[i].id === id) return items[i]; return null; }

  function free(m, others) {
    for (var i = 0; i < others.length; i++) if (overlaps(m, others[i])) return false;
    return true;
  }

  /* The free place nearest to (x, y) for an item of m.w x m.h among `others` (they never move). */
  function nearestFree(m, others, x, y) {
    var best = null, bd = Infinity, probe = copy(m);
    for (var py = Math.max(0, y - 60); py <= Math.min(ROWS_MAX, y + 60); py++) {
      for (var px = 0; px <= COLS - m.w; px++) {
        var d = (px - x) * (px - x) + (py - y) * (py - y);
        if (d >= bd) continue;
        probe.x = px; probe.y = py;
        if (free(probe, others)) { bd = d; best = { x: px, y: py }; }
      }
    }
    return best;
  }

  /* Moves an item to column x, row y (clamped to the grid). The others stay where they are: if the place is taken the
   * item goes to the nearest free place, never on another card. */
  function moveTo(items, id, x, y) {
    var it = find(items, id);
    if (!it) return items.slice();
    var m = copy(it);
    var cx = clamp(Math.round(x), 0, COLS - m.w), cy = clamp(Math.round(y), 0, ROWS_MAX);
    var others = items.filter(function (o) { return o.id !== id; });
    m.x = cx; m.y = cy;
    if (!free(m, others)) {
      var spot = nearestFree(m, others, cx, cy);
      if (!spot) return items.slice();
      m.x = spot.x; m.y = spot.y;
    }
    return items.map(function (o) { return o.id === id ? m : o; });
  }

  /* Gives an item a size within [min, max] (columns, rows). The others stay: a size that would reach another card
   * shrinks to the largest one that does not (or the item keeps its size). */
  function resizeTo(items, id, w, h, min, max) {
    var it = find(items, id);
    if (!it) return items.slice();
    var lo = min || { w: 1, h: 1 }, hi = max || { w: COLS, h: 40 };
    var m = copy(it);
    m.w = clamp(Math.round(w), lo.w, Math.min(hi.w, COLS - m.x));
    m.h = clamp(Math.round(h), lo.h, hi.h);
    if (m.w < lo.w) m.w = Math.min(lo.w, COLS);
    var others = items.filter(function (o) { return o.id !== id; });
    if (!free(m, others)) {
      var best = null, bs = Infinity, probe = copy(m);
      for (var pw = m.w; pw >= Math.min(lo.w, m.w); pw--) {
        for (var ph = m.h; ph >= Math.min(lo.h, m.h); ph--) {
          probe.w = pw; probe.h = ph;
          var cost = (m.w - pw) + (m.h - ph);
          if (cost < bs && free(probe, others)) { bs = cost; best = { w: pw, h: ph }; }
        }
      }
      if (!best) return items.slice();
      m.w = best.w; m.h = best.h;
    }
    return items.map(function (o) { return o.id === id ? m : o; });
  }

  /* A card's content needs `h` rows: everything that lies below it moves by the same number of rows, so a gap under
   * it stays as it was and nothing lands on it. (Not a drag: the person never moves a card this way.) */
  function setHeight(items, id, h) {
    var it = find(items, id);
    if (!it || it.h === h) return items.slice();
    var bottom = it.y + it.h, delta = h - it.h;
    return settle(items.map(function (o) {
      if (o.id === id) { var c = copy(o); c.h = h; return c; }
      if (o.y >= bottom) { var d = copy(o); d.y = clamp(d.y + delta, 0, ROWS_MAX); return d; }
      return o;
    }), null);
  }

  /* The first free place (reading order) for a w x h item. */
  function findSpot(items, w, h) {
    var probe = { x: 0, y: 0, w: w, h: h };
    for (var y = 0; y < ROWS_MAX; y++) {
      for (var x = 0; x + w <= COLS; x++) {
        probe.x = x; probe.y = y;
        var hit = false;
        for (var i = 0; i < items.length; i++) { if (overlaps(probe, items[i])) { hit = true; break; } }
        if (!hit) return { x: x, y: y };
      }
    }
    return { x: 0, y: ROWS_MAX };
  }

  function rowsUsed(items) {
    var r = 0;
    items.forEach(function (it) { r = Math.max(r, it.y + it.h); });
    return r;
  }

  /* Pixel geometry for a container width. */
  function geometry(width, gap, row) {
    var g = gap == null ? GAP : gap, r = row == null ? ROW : row;
    var colW = Math.max(8, (width - g * (COLS - 1)) / COLS);
    return { cols: COLS, gap: g, rowH: r, colW: colW, pitchX: colW + g, pitchY: r + g };
  }
  function rect(it, geo) {
    return { x: it.x * geo.pitchX, y: it.y * geo.pitchY, w: it.w * geo.pitchX - geo.gap, h: it.h * geo.pitchY - geo.gap };
  }
  /* The cell under a top left corner in pixels. */
  function cellAt(px, py, geo) { return { x: Math.round(px / geo.pitchX), y: Math.round(py / geo.pitchY) }; }
  /* The columns and rows a pixel size snaps to. */
  function snapSize(pw, ph, geo) { return { w: Math.round((pw + geo.gap) / geo.pitchX), h: Math.round((ph + geo.gap) / geo.pitchY) }; }
  /* The rows a content height (px) needs. */
  function rowsFor(px, geo) { return Math.max(1, Math.ceil((px + geo.gap) / geo.pitchY)); }

  /* The cell (or size) a drag points at, with hysteresis: `prev` is kept until the pointer is `margin` of a cell past
   * the half way line, so a hand that trembles on a line does not swap back and forth. */
  function stickyCell(prev, px, pitch, margin) {
    var v = px / pitch;
    if (prev != null && Math.abs(v - prev) <= 0.5 + (margin == null ? 0.2 : margin)) return prev;
    return Math.round(v);
  }

  var nextN = 0;
  function newId(items) {
    var used = {};
    items.forEach(function (it) { used[it.id] = true; });
    var id;
    do {
      nextN++;
      id = 'i' + (Date.now() % 100000).toString(36) + nextN.toString(36);
    } while (used[id] || id.length > 12);
    return id.slice(0, 12);
  }

  /* ---------- the layout as the host keeps it (the same rules as the app's cleaning) ---------- */
  var KINDS = ['hero', 'tiles', 'widget'];
  var WID_RE = /^[a-z0-9][a-z0-9-]{1,39}$/;
  var ID_RE = /^[a-z0-9]{1,12}$/;

  function cleanOpts(o) {
    var out = {};
    if (!o || typeof o !== 'object' || Array.isArray(o)) return out;
    var n = 0;
    Object.keys(o).forEach(function (k) {
      if (n >= 16 || !/^[A-Za-z0-9_]{1,24}$/.test(k)) return;
      var v = o[k];
      if ((typeof v === 'string' && v.length <= 300 && !/[\u0000-\u001f\u007f]/.test(v)) || typeof v === 'boolean' || (typeof v === 'number' && isFinite(v))) { out[k] = v; n++; }
    });
    return out;
  }
  function cleanItem(r) {
    if (!r || typeof r !== 'object') return null;
    if (typeof r.id !== 'string' || !ID_RE.test(r.id)) return null;
    if (KINDS.indexOf(r.kind) < 0) return null;
    var x = r.x, y = r.y, w = r.w, h = r.h;
    if (![x, y, w, h].every(function (n) { return typeof n === 'number' && isFinite(n) && n === Math.floor(n); })) return null;
    if (w < 1 || w > COLS || x < 0 || x > COLS - 1 || x + w > COLS || y < 0 || y > ROWS_MAX || h < 1 || h > 40) return null;
    var it = { id: r.id, kind: r.kind, x: x, y: y, w: w, h: h };
    if (r.kind === 'widget') {
      if (typeof r.wid !== 'string' || !WID_RE.test(r.wid)) return null;
      it.wid = r.wid; it.opts = cleanOpts(r.opts); it.auto = r.auto === true;
    }
    return it;
  }
  function cleanPlace(p) {
    if (!p || typeof p !== 'object') return null;
    var name = typeof p.name === 'string' ? p.name.replace(/[\u0000-\u001f\u007f]/g, '').trim().slice(0, 60) : '';
    if (!name || typeof p.lat !== 'number' || typeof p.lon !== 'number' || !isFinite(p.lat) || !isFinite(p.lon) || Math.abs(p.lat) > 90 || Math.abs(p.lon) > 180) return null;
    return { name: name, lat: Math.round(p.lat * 100) / 100, lon: Math.round(p.lon * 100) / 100 };
  }
  function cleanLayout(raw) {
    var l = raw && typeof raw === 'object' ? raw : {};
    var items = [], ids = {}, widgets = 0, blocks = {};
    (Array.isArray(l.items) ? l.items : []).forEach(function (r) {
      if (items.length >= ITEMS_MAX) return;
      var it = cleanItem(r);
      if (!it || ids[it.id]) return;
      if (it.kind === 'widget') { if (widgets >= WIDGETS_MAX) return; widgets++; }
      else { if (blocks[it.kind]) return; blocks[it.kind] = true; }
      ids[it.id] = true; items.push(it);
    });
    var presets = ['minimal', 'dashboard', 'focus', 'zen'];
    return { v: 1, set: typeof l.set === 'boolean' ? l.set : items.length > 0, items: items, place: cleanPlace(l.place), preset: presets.indexOf(l.preset) >= 0 ? l.preset : '' };
  }

  /* ---------- presets ---------- */
  function B(kind, x, y, w, h) { return { kind: kind, x: x, y: y, w: w, h: h }; }
  function Wd(wid, x, y, w, h, opts) { return { kind: 'widget', wid: wid, x: x, y: y, w: w, h: h, opts: opts || {} }; }
  var PRESETS = {
    minimal: { name: 'Minimal', note: 'The clock, the search and your sites.', items: [B('hero', 0, 0, 12, 6), B('tiles', 0, 6, 12, 4)] },
    dashboard: { name: 'Dashboard', note: 'Weather, notes and news under the clock.', items: [B('hero', 0, 0, 12, 6), B('tiles', 0, 6, 12, 4), Wd('weather', 0, 10, 4, 8), Wd('notes', 4, 10, 4, 8), Wd('hackernews', 8, 10, 4, 8), Wd('sunmoon', 0, 18, 4, 3), Wd('currency', 4, 18, 4, 5), Wd('quote', 8, 18, 4, 3)] },
    focus: { name: 'Focus', note: 'A to-do list and nothing else loud.', items: [B('hero', 0, 0, 12, 6), Wd('todo', 3, 6, 6, 6), Wd('countdown', 3, 12, 6, 3)] },
    zen: { name: 'Zen', note: 'The clock and one quiet line.', items: [B('hero', 0, 0, 12, 7), Wd('quote', 3, 7, 6, 3)] }
  };
  function presetItems(name) {
    var p = PRESETS[name];
    if (!p) return [];
    var items = [];
    p.items.forEach(function (d) { var it = copy(d); it.id = newId(items); if (it.kind === 'widget') it.auto = false; items.push(it); });
    return settle(items, null);
  }

  /* ---------- undo and redo ---------- */
  function History(limit) { this.past = []; this.future = []; this.limit = limit || 60; }
  History.prototype.push = function (snap) {
    if (this.past.length && this.past[this.past.length - 1] === snap) return;
    this.past.push(snap); if (this.past.length > this.limit) this.past.shift(); this.future = [];
  };
  History.prototype.undo = function (current) {
    if (!this.past.length) return null;
    this.future.push(current); return this.past.pop();
  };
  History.prototype.redo = function (current) {
    if (!this.future.length) return null;
    this.past.push(current); return this.future.pop();
  };
  History.prototype.canUndo = function () { return this.past.length > 0; };
  History.prototype.canRedo = function () { return this.future.length > 0; };

  var api = {
    clamp: clamp, COLS: COLS, GAP: GAP, ROW: ROW, ROWS_MAX: ROWS_MAX, ITEMS_MAX: ITEMS_MAX, WIDGETS_MAX: WIDGETS_MAX, PRESETS: PRESETS,
    overlaps: overlaps, compact: compact, setHeight: setHeight, moveTo: moveTo, resizeTo: resizeTo, findSpot: findSpot, rowsUsed: rowsUsed,
    geometry: geometry, rect: rect, cellAt: cellAt, stickyCell: stickyCell, snapSize: snapSize, rowsFor: rowsFor, newId: newId, find: find,
    cleanLayout: cleanLayout, cleanItem: cleanItem, cleanPlace: cleanPlace, cleanOpts: cleanOpts, presetItems: presetItems, History: History
  };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.FBGrid = api;
})(typeof window !== 'undefined' ? window : globalThis);
