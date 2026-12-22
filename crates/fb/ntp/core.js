/* Flare new tab: pure helpers (no DOM). Node tests load this file; the page loads it as a script. */
(function (root) {
  'use strict';

  function clamp(v, lo, hi) { return v < lo ? lo : v > hi ? hi : v; }

  /* The greeting for an hour of the day (0..23). */
  function greeting(hour) {
    var h = Math.floor(Number(hour));
    if (!(h >= 0 && h <= 23)) h = 12;
    if (h < 5) return 'Good night';
    if (h < 12) return 'Good morning';
    if (h < 18) return 'Good afternoon';
    return 'Good evening';
  }

  /* "7:05" or "19:05" for a Date and the 24-hour choice. */
  function clockText(d, h24) {
    var h = d.getHours(), m = d.getMinutes();
    var mm = (m < 10 ? '0' : '') + m;
    if (h24) return (h < 10 ? '0' : '') + h + ':' + mm;
    var h12 = h % 12; if (h12 === 0) h12 = 12;
    return h12 + ':' + mm;
  }

  function ampm(d) { return d.getHours() < 12 ? 'AM' : 'PM'; }

  /* Milliseconds until the next minute starts (at least 250, so a timer never spins). */
  function msToNextMinute(d) { return Math.max(250, 60000 - (d.getSeconds() * 1000 + d.getMilliseconds())); }

  /* Moves the item at `from` to `to` (both indexes into the same list); returns a new list. Out of range: a copy. */
  function reorder(list, from, to) {
    var a = list.slice();
    if (!(from >= 0 && from < a.length && to >= 0 && to < a.length) || from === to) return a;
    var it = a.splice(from, 1)[0];
    a.splice(to, 0, it);
    return a;
  }

  /* The slot a dragged tile should take: the index of the nearest slot centre to (x, y). `rects` are {x,y,w,h}. With
   * `cur` (the slot it has now), another one wins only when it is `margin` px nearer. */
  function nearestSlot(rects, x, y, cur, margin) {
    function far(r) { return Math.hypot(x - (r.x + r.w / 2), y - (r.y + r.h / 2)); }
    var best = -1, bd = Infinity;
    for (var i = 0; i < rects.length; i++) {
      var d = far(rects[i]);
      if (d < bd) { bd = d; best = i; }
    }
    if (best >= 0 && rects[cur] && best !== cur && far(rects[cur]) - bd < (margin || 0)) return cur;
    return best;
  }

  /* Colours from the host: only hex or rgb()/rgba() text goes into CSS. */
  var COLOR_RE = /^(#[0-9a-f]{3,8}|rgba?\(\s*\d{1,3}(\.\d+)?\s*[, ]\s*\d{1,3}(\.\d+)?\s*[, ]\s*\d{1,3}(\.\d+)?\s*([,/]\s*[\d.]+%?\s*)?\))$/i;
  var TOKEN_NAMES = ['ground', 'groundSolid', 'text', 'textSoft', 'dim', 'dim2', 'accent', 'accentHi', 'accentInk', 'onAccent', 'surface', 'line', 'hover', 'hoverHi', 'side', 'field', 'danger', 'violet', 'link', 'divider', 'shadowCard'];
  var TOKEN_DEFAULTS = {
    ground: '#171717', groundSolid: '#171717', text: '#dedacf', textSoft: '#c2bfb5', dim: '#929089', dim2: '#716f6a',
    accent: '#fe8f34', accentHi: '#f6a25b', accentInk: '#f6a25b', onAccent: '#1d1306', surface: 'rgba(255,255,255,0.03)',
    line: 'rgba(255,255,255,0.06)', hover: 'rgba(255,255,255,0.06)', hoverHi: 'rgba(255,255,255,0.11)', side: '#131313',
    field: 'rgba(255,255,255,0.04)', danger: '#f0a39a', violet: '#7a5cff', link: '#b9a8ff', divider: 'rgba(255,255,255,0.07)', shadowCard: 'rgba(0,0,0,0.5)'
  };
  function cleanTokens(raw) {
    var out = {};
    var src = raw && typeof raw === 'object' ? raw : {};
    TOKEN_NAMES.forEach(function (n) { out[n] = typeof src[n] === 'string' && COLOR_RE.test(src[n].trim()) ? src[n].trim() : TOKEN_DEFAULTS[n]; });
    return out;
  }

  var THEMES = ['dark', 'oled', 'light', 'cream', 'noctua'];
  function cleanTheme(raw) {
    var t = raw && typeof raw === 'object' ? raw : {};
    var name = typeof t.name === 'string' && THEMES.indexOf(t.name) >= 0 ? t.name : 'dark';
    return { name: name, dark: t.dark !== false, tokens: cleanTokens(t.tokens) };
  }

  var CLOCK_SIZES = ['s', 'm', 'l'];
  var NAME_RE = /[^\p{L}\p{N} .'-]/gu;
  function cleanUi(raw) {
    var u = raw && typeof raw === 'object' ? raw : {};
    var name = typeof u.name === 'string' ? u.name.replace(NAME_RE, '').replace(/ {2,}/g, ' ').trim().slice(0, 24) : '';
    return {
      greeting: u.greeting !== false,
      name: name,
      h24: u.h24 === true,
      date: u.date !== false,
      clock: u.clock !== false,
      clockSize: CLOCK_SIZES.indexOf(u.clockSize) >= 0 ? u.clockSize : 'm',
      perf: u.perf === true
    };
  }

  /* A tile from the host: strings only, an http(s) address, the icon a PNG data URL or nothing. */
  function cleanTile(t) {
    if (!t || typeof t !== 'object') return null;
    var url = typeof t.url === 'string' ? t.url : '';
    if (!/^https?:\/\/[^\s]{1,2000}$/i.test(url) && t.kind !== 2) return null;
    var icon = typeof t.icon === 'string' && /^data:image\/png;base64,[A-Za-z0-9+/=]{8,60000}$/.test(t.icon) ? t.icon : '';
    var tint = typeof t.tint === 'string' && COLOR_RE.test(t.tint.trim()) ? t.tint.trim() : '';
    return {
      url: url,
      host: String(t.host || '').slice(0, 120),
      label: String(t.label || t.host || '').slice(0, 80),
      letter: String(t.letter || '').slice(0, 2),
      tint: tint,
      icon: icon,
      kind: t.kind === 1 ? 1 : t.kind === 2 ? 2 : 0
    };
  }
  function cleanTiles(list) {
    var out = [];
    if (!Array.isArray(list)) return out;
    for (var i = 0; i < list.length && out.length < 24; i++) { var t = cleanTile(list[i]); if (t) out.push(t); }
    return out;
  }

  /* An address typed in the search box: only a non-empty line up to 2000 characters leaves the page. */
  function searchText(s) {
    if (typeof s !== 'string') return '';
    var t = s.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
    return t.length > 0 && t.length <= 2000 ? t : '';
  }

  /* Empty ground (Max, 2026-12-17): a click there leaves edit mode. Not empty: a card (.gi), a site tile, any control,
   * the edit toolbar, a menu, the appearance panel, a sheet or a notice. */
  var KEEP = '.gi, .tile, .toasts, #etools, #pop, #panel, #sheet, #editBtn, #perf, button, a, input, textarea, select, label, summary, [role="dialog"], [role="menu"], [contenteditable]';
  function emptyGround(target) {
    if (!target) return false;
    if (typeof target.closest !== 'function') return true; /* the document itself */
    return !target.closest(KEEP);
  }
  /* Whether a click leaves edit mode: pressed and released on empty ground, nothing held, no drag or drop in the last
   * 400 ms (the click that ends a drag lands on whatever lies under the pointer), and no menu or sheet that this very
   * press closed. */
  function leaveOnEmptyClick(s) {
    return !!(s && s.editing && s.downEmpty && s.upEmpty && !s.held && !s.overlay && !(s.sinceDrag < 400));
  }

  var api = { emptyGround: emptyGround, leaveOnEmptyClick: leaveOnEmptyClick, EMPTY_KEEP: KEEP, clamp: clamp, greeting: greeting, clockText: clockText, ampm: ampm, msToNextMinute: msToNextMinute, reorder: reorder, nearestSlot: nearestSlot, cleanTokens: cleanTokens, cleanTheme: cleanTheme, cleanUi: cleanUi, cleanTile: cleanTile, cleanTiles: cleanTiles, searchText: searchText, COLOR_RE: COLOR_RE, TOKEN_NAMES: TOKEN_NAMES, THEMES: THEMES };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.FBCore = api;
})(typeof window !== 'undefined' ? window : globalThis);
