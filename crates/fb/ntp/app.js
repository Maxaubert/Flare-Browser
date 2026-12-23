/* Flare new tab page. Talks to the app only through the bus below (#fb-tx and #fb-rx); the app's script in an
 * isolated world of this page relays it. Everything it gets back is cleaned before use (core.js, walls.js). */
(function () {
  'use strict';
  var C = window.FBCore, W = window.FBWalls, G = window.FBGrid, M = window.FBManifest, WG = window.FBWidgets, B = window.FBBuiltin, ST = window.FBStudio;
  var SPRING = 'linear(0, 0.084, 0.266, 0.471, 0.657, 0.805, 0.911, 0.979, 1.017, 1.035, 1.038, 1.034, 1.027, 1.019, 1.012, 1.007, 1.003, 1.001, 0.999, 0.999, 0.999, 0.999, 0.999, 0.999, 1)';
  var root = document.documentElement;
  function $(id) { return document.getElementById(id); }
  function el(tag, cls, text) { var e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }

  /* ------------------------------------------------------------------ bridge ---------------------------------- */
  var tx = $('fb-tx'), rx = $('fb-rx');
  var seq = 0, pending = {}, pushes = [];
  function send(msg, timeout) {
    return new Promise(function (resolve) {
      var id = ++seq;
      msg.id = id;
      var timer = setTimeout(function () { delete pending[id]; resolve({ ok: false, timeout: true }); }, timeout || 8000);
      pending[id] = function (m) { clearTimeout(timer); resolve(m); };
      var i = document.createElement('i');
      i.textContent = JSON.stringify(msg);
      tx.appendChild(i);
      tx.dispatchEvent(new Event('fb-tx'));
    });
  }
  function drain() {
    while (rx.firstChild) {
      var n = rx.firstChild; var text = n.textContent; rx.removeChild(n);
      var m; try { m = JSON.parse(text); } catch (e) { continue; }
      if (!m || typeof m !== 'object') continue;
      if (m.id && pending[m.id]) { var f = pending[m.id]; delete pending[m.id]; f(m); }
      else if (m.push) pushes.forEach(function (h) { h(m); });
    }
  }
  rx.addEventListener('fb-rx', drain);

  /* ------------------------------------------------------------------- state ---------------------------------- */
  var S = {
    theme: C.cleanTheme(null), motion: { reduce: false, saver: false }, ui: C.cleanUi(null), wall: W.cleanWall(null),
    tiles: [], hidden: 0, count: 8, canAdd: true, caps: { picture: '24 MB', video: '200 MB' }, live: false, editing: false, note: '',
    layout: G.cleanLayout(null), widgets: {}, panel: false
  };
  var params = new URLSearchParams(location.search);

  function kebab(s) { return s.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); }); }
  function applyTheme() {
    var t = S.theme;
    C.TOKEN_NAMES.forEach(function (n) { root.style.setProperty('--t-' + kebab(n), t.tokens[n]); });
    root.style.setProperty('--t-shadow', t.dark ? 'rgba(0,0,0,.55)' : 'rgba(40,30,20,.28)');
    /* The frosted look follows the accent: two glow colours and the light on a card's edge (walls.js frostTones). */
    var ft = W.frostTones(t.tokens.accent, t.dark);
    root.style.setProperty('--frost-a', ft.hexA); root.style.setProperty('--frost-b', ft.hexB); root.style.setProperty('--frost-edge', ft.hexEdge);
    root.dataset.theme = t.name;
    root.dataset.dark = t.dark ? '1' : '0';
    root.style.colorScheme = t.dark ? 'dark' : 'light';
    if (typeof eachInst === 'function') eachInst(function (o) { o.inst.setTheme(S.theme); });
  }

  function calm() {
    var mq = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    return !!(S.motion.reduce || S.motion.saver || mq || params.get('calm') === '1');
  }

  /* ----------------------------------------------------------------- wallpaper -------------------------------- */
  var canvas = $('wc'), layers = { plain: $('wplain'), soft: $('wsoft'), theme: $('wtheme'), img: $('wimg'), vid: $('wvid'), cv: canvas };
  var scrim = $('wscrim'), vid = layers.vid, img = layers.img;
  /* The engine keeps only so many GPU contexts: with many new tab pages open the oldest page loses its own, and a lost
     canvas is painted pale grey with a sad face over the whole page. It is taken off the screen at once, and a new one
     is made when the page is looked at. */
  function makeEngine() {
    canvas.addEventListener('webglcontextrestored', function () { this.style.display = ''; });
    return new W.Engine(canvas, { onLost: onLost });
  }
  function onLost() { canvas.style.display = 'none'; if (!document.hidden) setTimeout(revive, 0); }
  function revive() {
    if (!engine.lost || document.hidden) return; /* given back by the engine: shown again above */
    var next = canvas.cloneNode(false);
    next.style.display = '';
    canvas.replaceWith(next);
    canvas = layers.cv = next;
    var mouse = engine.mouse;
    engine = makeEngine();
    engine.mouse = mouse;
    if (window.__ntp) window.__ntp.engine = engine;
    applyWall();
  }
  var engine = makeEngine();
  var posterTried = '';

  function mediaIsVideo(m) { return /\.(mp4|webm)$/.test(m); }
  function showLayer(name) {
    Object.keys(layers).forEach(function (k) { layers[k].classList.toggle('on', k === name); });
  }
  function palette() {
    var t = S.theme;
    var c = W.paletteColors(S.wall.palette, t.tokens);
    // A light theme's own colours are too pale for the additive sky shaders: they use the accent over a deep ground.
    if (S.wall.palette === 'theme' && !t.dark) {
      var a = W.parseColor(t.tokens.accent) || [.99, .56, .2], ft = W.frostTones(t.tokens.accent, true);
      var deep = [a[0] * .1 + .02, a[1] * .1 + .02, a[2] * .1 + .03];
      c = [deep, W.mix3(deep, ft.b, .3), a, W.mix3(ft.b, [1, 1, 1], .45)];
    }
    return c;
  }
  function wallPlay() {
    var hold = engine.pausedBecause();
    var kind = S.wall.kind;
    if (kind === 'video' && vid.src) {
      var stop = document.hidden || calm() || S.wall.still;
      if (stop) { if (!vid.paused) vid.pause(); }
      else { var p = vid.play(); if (p && p.catch) p.catch(function () {}); }
    }
    return hold;
  }
  function syncReasons() {
    engine.setReason('hidden', document.hidden);
    engine.setReason('calm', calm() || S.wall.still);
    root.classList.toggle('calm', calm());
    wallPlay();
  }

  function applyWall() {
    var w = S.wall, k = W.kindOf(w.kind);
    root.dataset.ink = (k.shader || k.needsMedia) ? 'light' : 'theme';
    scrim.style.opacity = (k.shader || k.needsMedia) ? String(w.dim) : '0';
    var blur = k.needsMedia ? w.blur : 0;
    img.style.filter = vid.style.filter = blur ? 'blur(' + blur + 'px)' : '';
    img.style.transform = vid.style.transform = blur ? 'scale(1.06)' : '';
    /* A video that is no longer the wallpaper lets go of its file: behind another layer it would play on, unseen. */
    if (!(w.kind === 'video' && w.media && mediaIsVideo(w.media)) && vid.hasAttribute('src')) { vid.pause(); vid.removeAttribute('src'); vid.load(); }
    if (k.shader) {
      engine.setColors(palette(), S.theme.dark);
      engine.setSpeed(w.speed);
      var ok = engine.setKind(w.kind);
      showLayer(ok ? 'cv' : 'soft');
    } else if (w.kind === 'picture' && w.media && !mediaIsVideo(w.media)) {
      if (img.getAttribute('src') !== w.media) img.src = w.media;
      showLayer('img');
      engine.setKind(null);
    } else if (w.kind === 'video' && w.media && mediaIsVideo(w.media)) {
      if (vid.getAttribute('src') !== w.media) {
        vid.src = w.media; vid.muted = true; vid.volume = 0; vid.defaultMuted = true;
        if (w.poster) img.src = w.poster; else img.removeAttribute('src');
        vid.load();
      }
      // The poster shows until the first frame is up; the video shows once it can (also when held still).
      showLayer(w.poster && !vid.readyState ? 'img' : 'vid');
      engine.setKind(null);
    } else if (w.kind === 'soft') { showLayer('soft'); engine.setKind(null); }
    else if (w.kind === 'theme') { showLayer('theme'); engine.setKind(null); }
    else { showLayer('plain'); engine.setKind(null); }
    syncReasons();
  }

  vid.addEventListener('loadeddata', function () {
    if (S.wall.kind !== 'video') return;
    if (vid.paused) { try { vid.currentTime = Math.min(0.2, vid.duration || 0.2); } catch (e) {} }
    showLayer('vid');
    makePoster();
    wallPlay();
  });
  vid.addEventListener('error', function () { showLayer(S.wall.poster ? 'img' : 'soft'); });
  img.addEventListener('error', function () { if (S.wall.kind === 'picture') showLayer('soft'); });

  /* A poster for a video: the first frame as a small JPEG, kept with the settings, so the page looks right at once. */
  function makePoster() {
    if (S.wall.poster || posterTried === S.wall.media) return;
    posterTried = S.wall.media;
    setTimeout(function () {
      if (S.wall.kind !== 'video' || vid.readyState < 2) { posterTried = ''; return; } /* left already: the next time it is up */
      try {
        var cv = document.createElement('canvas'); cv.width = 480; cv.height = 270;
        cv.getContext('2d').drawImage(vid, 0, 0, 480, 270);
        var url = cv.toDataURL('image/jpeg', 0.55);
        if (url.length < 120000) { S.wall.poster = url; saveWall(); }
      } catch (e) { /* a poster is a nicety */ }
    }, 400);
  }

  var saveTimer = 0, wallDirty = false, uiDirty = false;
  function sendWall() { clearTimeout(saveTimer); if (!wallDirty) return; wallDirty = false; send({ t: 'set_pref', k: 'wall', v: S.wall }); }
  function saveWall() {
    wallDirty = true;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(sendWall, SAVE_WAIT);
  }
  function sendUi() { clearTimeout(saveUi.t); if (!uiDirty) return; uiDirty = false; send({ t: 'set_pref', k: 'ui', v: S.ui }); }
  function saveUi() {
    uiDirty = true;
    clearTimeout(saveUi.t);
    saveUi.t = setTimeout(sendUi, SAVE_WAIT);
  }
  /* What waits to be saved goes now: on leaving edit mode, by any route, and when the page is hidden or closed. */
  function flushSaves() { sendLayout(); sendWall(); sendUi(); }
  window.addEventListener('pagehide', flushSaves);
  document.addEventListener('visibilitychange', function () { if (document.hidden) flushSaves(); });

  document.addEventListener('visibilitychange', syncReasons);
  document.addEventListener('visibilitychange', revive);
  if (window.matchMedia) {
    var mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    if (mq.addEventListener) mq.addEventListener('change', syncReasons);
  }
  window.addEventListener('pointermove', function (e) { engine.mouse = [e.clientX / innerWidth, e.clientY / innerHeight]; }, { passive: true });
  window.addEventListener('pointerleave', function () { engine.mouse = [-1, -1]; });
  window.addEventListener('resize', function () { if (engine.kind) engine.resize(); });

  /* -------------------------------------------------------------------- hero ---------------------------------- */
  var clockTimer = 0;
  function renderClock() {
    var d = new Date(), u = S.ui;
    $('clock').style.display = u.clock ? '' : 'none';
    $('time').textContent = C.clockText(d, u.h24);
    $('ap').textContent = u.h24 ? '' : C.ampm(d);
    var g = $('greet');
    g.style.display = u.greeting ? '' : 'none';
    g.textContent = C.greeting(d.getHours()) + (u.name ? ', ' + u.name : '');
    var dt = $('date');
    dt.style.display = u.date ? '' : 'none';
    try { dt.textContent = new Intl.DateTimeFormat(undefined, { weekday: 'long', month: 'long', day: 'numeric' }).format(d); } catch (e) { dt.textContent = d.toDateString(); }
    root.dataset.clockSize = u.clockSize;
    document.title = 'New tab';
    clearTimeout(clockTimer);
    if (!document.hidden) clockTimer = setTimeout(renderClock, C.msToNextMinute(d));
  }
  document.addEventListener('visibilitychange', function () { if (!document.hidden) renderClock(); });

  var qEl = $('q');
  $('search').addEventListener('submit', function (e) {
    e.preventDefault();
    var t = C.searchText(qEl.value);
    if (!t) return;
    send({ t: 'open_url', text: t });
  });
  document.addEventListener('keydown', function (e) {
    if (e.key === '/' && document.activeElement !== qEl && !/^(INPUT|TEXTAREA)$/.test((document.activeElement || {}).tagName || '')) { e.preventDefault(); qEl.focus(); qEl.select(); }
    else if (e.key === 'Escape') { if (S.editing) setEditing(false); else if (document.activeElement === qEl) qEl.blur(); }
  });

  /* ------------------------------------------------------------------- tiles ---------------------------------- */
  var tilesEl = $('tiles');
  function tileEl(t, i) {
    var b = el('div', 'tile frost'); b.tabIndex = 0; b.setAttribute('role', 'link');
    b.style.setProperty('--i', String(i));
    if (t.tint) b.style.setProperty('--tint', t.tint);
    b.dataset.url = t.url; b.dataset.kind = String(t.kind);
    var ic = el('div', 'ic');
    if (t.icon) { var im = new Image(); im.src = t.icon; im.alt = ''; im.draggable = false; ic.appendChild(im); }
    else ic.appendChild(el('b', null, t.letter || (t.label || '?').charAt(0)));
    b.appendChild(ic);
    b.appendChild(el('div', 'nm', t.label));
    b.title = t.label;
    var x = el('button', 'x', '×'); x.type = 'button'; x.setAttribute('aria-label', 'Remove ' + t.label);
    x.addEventListener('click', function (e) { e.stopPropagation(); removeTile(b); });
    b.appendChild(x);
    b.addEventListener('click', function () { if (S.editing || b.dataset.moved === '1') { b.dataset.moved = ''; return; } send({ t: 'open_url', url: t.url }); });
    b.addEventListener('keydown', function (e) { if (e.key === 'Enter' && !S.editing) send({ t: 'open_url', url: t.url }); });
    b.addEventListener('pointerdown', function (e) { tileDown(e, b); });
    b.addEventListener('contextmenu', function (e) { e.preventDefault(); e.stopPropagation(); tileMenu(b, e.clientX, e.clientY); });
    return b;
  }
  function addTileEl() {
    var b = el('div', 'tile frost add'); b.tabIndex = 0; b.setAttribute('role', 'button'); b.setAttribute('aria-label', 'Add a site');
    var ic = el('div', 'ic'); ic.appendChild(el('b', null, '+')); b.appendChild(ic);
    var nm = el('div', 'nm', 'Add site'); b.appendChild(nm);
    var open = function () {
      if (b.querySelector('input')) return;
      b.removeChild(ic); b.removeChild(nm);
      var inp = el('input'); inp.type = 'text'; inp.placeholder = 'example.com'; inp.maxLength = 300; inp.spellcheck = false; b.appendChild(inp); inp.focus();
      var done = false;
      var finish = function (ok) {
        if (done) return; done = true;
        var v = inp.value.trim();
        if (ok && v) send({ t: 'set_pref', k: 'tile_op', v: { op: 'add', text: v } }).then(function (r) { if (r && r.ok === false && r.note) { S.note = String(r.note).slice(0, 120); $('tilesNote').textContent = S.note; } });
        else renderTiles();
      };
      inp.addEventListener('keydown', function (e) { if (e.key === 'Enter') finish(true); else if (e.key === 'Escape') { e.stopPropagation(); finish(false); } });
      inp.addEventListener('blur', function () { finish(!!inp.value.trim()); });
    };
    b.addEventListener('click', open);
    b.addEventListener('keydown', function (e) { if (e.key === 'Enter') open(); });
    return b;
  }
  function renderTiles() {
    if (drag && drag.started) { drag.stale = true; return; } /* never under the hand: it is drawn after the drop */
    if (renaming) { renaming.stale = true; return; } /* nor under a name being typed */
    $('tilesNote').textContent = S.note || '';
    /* The app sends the tiles back after a drop: the same row is left alone, so the drop's motion is not cut short. */
    var drawn = Array.prototype.map.call(tilesEl.children, function (c) { return c.classList.contains('add') ? '+' : c.dataset.sig; });
    var want = S.tiles.map(function (t) { return JSON.stringify(t); }).concat(S.canAdd ? ['+'] : []);
    if (!tilesEl.querySelector('input') && drawn.join('\n') === want.join('\n')) return;
    tilesEl.textContent = '';
    S.tiles.forEach(function (t, i) { var b = tileEl(t, i); b.dataset.sig = want[i]; tilesEl.appendChild(b); });
    if (S.canAdd) tilesEl.appendChild(addTileEl());
  }
  /* The tile's own menu (a right click, or the menu key on it), in place of the engine's page menu. */
  function tileMenu(b, x, y) {
    if ((drag && drag.started) || renaming) return;
    openPop(b, function (p) {
      p.setAttribute('role', 'menu');
      var add = function (ic, label, act) {
        var it = el('button', 'item'); it.type = 'button'; it.setAttribute('role', 'menuitem');
        it.appendChild(icon(ic)); it.appendChild(el('b', null, label));
        it.addEventListener('click', function () { closePop(); act(); });
        p.appendChild(it);
      };
      var op = function (name) { return function () { send({ t: 'set_pref', k: 'tile_op', v: { op: name, url: b.dataset.url, kind: Number(b.dataset.kind) } }); b.focus(); }; };
      add('newtab', 'Open in new tab', op('open_tab'));
      add('newwin', 'Open in new window', op('open_window'));
      add('link', 'Copy link', op('copy'));
      add('pencil', 'Rename', function () { renameTile(b); });
      add('unstar', 'Remove', function () { removeTile(b, 'remove'); });
      pop.classList.add('menu');
    });
    /* Where the click was, else (the menu key) under the tile; always inside the window. */
    var r = b.getBoundingClientRect();
    if (!x && !y) { x = r.left; y = r.bottom + 6; }
    pop.style.left = Math.max(8, Math.min(window.innerWidth - pop.offsetWidth - 8, x)) + 'px';
    pop.style.top = Math.max(8, Math.min(window.innerHeight - pop.offsetHeight - 8, y)) + 'px';
    pop.style.setProperty('--ox', '0px');
    pop.menuFor = b;
    pop.querySelector('.item').focus();
  }
  /* The name under the tile becomes a field: Enter or a click elsewhere keeps it, Esc does not. Empty gives the
   * site's own name back. */
  var renaming = null;
  function renameTile(b) {
    var nm = b.querySelector('.nm'); if (!nm || renaming) return;
    var was = nm.textContent, inp = el('input', 'rn'); inp.type = 'text'; inp.maxLength = 80; inp.spellcheck = false; inp.value = was; inp.setAttribute('aria-label', 'Name of ' + was);
    renaming = { stale: false };
    nm.style.display = 'none'; b.appendChild(inp); inp.focus(); inp.select();
    var done = false;
    var finish = function (ok, refocus) {
      if (done) return; done = true;
      var name = inp.value.trim(), stale = renaming.stale; renaming = null;
      inp.remove(); nm.style.display = '';
      if (ok && name !== was) {
        if (name) { nm.textContent = name; b.title = name; }
        send({ t: 'set_pref', k: 'tile_op', v: { op: 'rename', url: b.dataset.url, kind: Number(b.dataset.kind), name: name } });
      }
      if (stale) renderTiles();
      if (refocus && b.isConnected) b.focus();
    };
    ['click', 'pointerdown', 'contextmenu'].forEach(function (k) { inp.addEventListener(k, function (e) { e.stopPropagation(); }); });
    inp.addEventListener('keydown', function (e) {
      e.stopPropagation();
      if (e.key === 'Enter') { e.preventDefault(); finish(true, true); } else if (e.key === 'Escape') { e.preventDefault(); finish(false, true); }
    });
    inp.addEventListener('blur', function () { finish(true, false); });
  }
  function removeTile(b, op) {
    var url = b.dataset.url, kind = Number(b.dataset.kind);
    b.animate([{ opacity: 1, transform: 'scale(1)' }, { opacity: 0, transform: 'scale(.7)' }], { duration: 220, easing: 'ease-in', fill: 'forwards' }).onfinish = function () { b.remove(); };
    S.tiles = S.tiles.filter(function (t) { return t.url !== url; });
    send({ t: 'set_pref', k: 'tile_op', v: { op: op || 'hide', url: url, kind: kind } });
  }

  /* Drag to reorder (edit mode): the tile follows the pointer and a slot shows where it goes. The others stay where
   * they are until the drop, then move once. */
  var drag = null;
  var EASE = 'cubic-bezier(.2,.8,.2,1)';
  function realTiles() { return Array.prototype.filter.call(tilesEl.children, function (c) { return !c.classList.contains('add'); }); }
  function tileDown(e, b) {
    if (drag || !S.editing || e.button !== 0 || b.classList.contains('add') || e.target.closest('.x')) return;
    drag = { b: b, px: e.clientX, py: e.clientY, started: false, from: realTiles().indexOf(b), id: e.pointerId };
    window.addEventListener('pointermove', tileMove); window.addEventListener('pointerup', tileUp); window.addEventListener('pointercancel', tileUp);
  }
  function tileMove(e) {
    var d = drag; if (!d || e.pointerId !== d.id) return;
    var dx = e.clientX - d.px, dy = e.clientY - d.py;
    if (!d.started) {
      if (dx * dx + dy * dy < 25) return;
      d.started = true;
      var base = tilesEl.getBoundingClientRect();
      d.rects = realTiles().map(function (t) { var r = t.getBoundingClientRect(); return { x: r.left - base.left, y: r.top - base.top, w: r.width, h: r.height }; });
      var host = $('tilesBlk').getBoundingClientRect();
      d.off = { x: base.left - host.left, y: base.top - host.top };
      d.slot = d.from;
      d.mark = el('div', 'ghost tslot on');
      $('tilesBlk').appendChild(d.mark);
      markSlot(d);
      d.b.classList.add('dragging'); d.b.dataset.moved = '1'; root.classList.add('dragging');
      try { d.b.setPointerCapture(e.pointerId); } catch (x) {}
    }
    d.b.style.translate = dx + 'px ' + dy + 'px';
    var now = tilesEl.getBoundingClientRect();
    var slot = C.nearestSlot(d.rects, e.clientX - now.left, e.clientY - now.top, d.slot, 16);
    if (slot >= 0 && slot !== d.slot) { d.slot = slot; markSlot(d); }
  }
  function markSlot(d) {
    var r = d.rects[d.slot];
    d.mark.style.width = r.w + 'px'; d.mark.style.height = r.h + 'px';
    d.mark.style.transform = 'translate(' + (d.off.x + r.x) + 'px,' + (d.off.y + r.y) + 'px)';
  }
  function tileUp(e) {
    var d = drag; if (d && e.pointerId !== d.id) return;
    drag = null;
    window.removeEventListener('pointermove', tileMove); window.removeEventListener('pointerup', tileUp); window.removeEventListener('pointercancel', tileUp);
    if (!d || !d.started) return;
    lastDragEnd = Date.now();
    var b = d.b, tiles = realTiles(), to = e.type === 'pointercancel' ? d.from : d.slot;
    function centre(t) { var r = t.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; }
    var before = tiles.map(centre);
    d.mark.remove();
    b.classList.remove('dragging'); b.style.translate = ''; root.classList.remove('dragging');
    if (to !== d.from) tilesEl.insertBefore(b, to > d.from ? tiles[to].nextSibling : tiles[to]);
    if (!calm()) tiles.forEach(function (t, i) {
      var n = centre(t), x = before[i].x - n.x, y = before[i].y - n.y;
      if (x || y) t.animate([{ translate: x + 'px ' + y + 'px' }, { translate: '0px 0px' }], { duration: 320, easing: EASE });
    });
    if (to !== d.from) {
      S.tiles = C.reorder(S.tiles, d.from, to);
      send({ t: 'set_pref', k: 'tile_op', v: { op: 'reorder', from: d.from, to: to } });
    }
    if (d.stale) renderTiles();
    setTimeout(function () { b.dataset.moved = ''; }, 50);
  }

  /* ======================================================================== the grid and the widgets (look N2) ======== */
  /* The entry motion runs once: an element that had it never runs it again (leaving edit mode replayed it). */
  var gridEl = $('grid'), geo = G.geometry(Math.max(320, gridEl.clientWidth || 1000));
  var cells = {};            // item id -> { el, kind, inst }
  var hist = new G.History(60);
  var saveLayoutTimer = 0, recs = {}, pendingRecs = {};
  var ghost = el('div', 'ghost'); gridEl.appendChild(ghost);

  var ICONS = {
    gear: 'M8 5.5a2.5 2.5 0 100 5 2.5 2.5 0 000-5zM8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M3.4 12.6l1.1-1.1M11.5 4.5l1.1-1.1',
    dup: 'M5.5 5.5h7v7h-7zM3.5 10.5v-7h7',
    rm: 'M3.5 3.5l9 9M12.5 3.5l-9 9',
    plus: 'M8 3v10M3 8h10',
    undo: 'M5 3.5L2.5 6 5 8.5M2.5 6h6.2a3.8 3.8 0 010 7.6H6',
    redo: 'M11 3.5L13.5 6 11 8.5M13.5 6H7.3a3.8 3.8 0 000 7.6H10',
    layout: 'M2.5 2.5h4.5v6H2.5zM9 2.5h4.5v3H9zM9 7.5h4.5v6H9zM2.5 10.5h4.5v3H2.5z',
    brush: 'M13.5 2.5L7.5 8.5M6.2 8.7c-1.5 0-2.7 1.2-2.7 2.7 0 .8-.5 1.4-1 1.7 2.8.4 5.4-.5 5.4-3.2M7.5 8.5l1.3 1.3',
    reset: 'M2.8 8a5.2 5.2 0 105.2-5.2c-1.6 0-3 .7-4 1.8M2.5 2.5v3h3',
    down: 'M3.5 9.5L8 14l4.5-4.5M8 14V2.5',
    up: 'M3.5 6.5L8 2l4.5 4.5M8 2v11.5',
    check: 'M3.5 8.5l3 3 6-6.5',
    newtab: 'M2.5 3h11v10h-11zM8 5.5v5M5.5 8h5',
    newwin: 'M2.5 3h11v10h-11zM2.5 6h11M8 7.8v3.6M6.2 9.6h3.6',
    link: 'M6.7 9a2.7 2.7 0 004 .3l2-2a2.7 2.7 0 00-3.8-3.8l-1 1M9.3 7a2.7 2.7 0 00-4-.3l-2 2a2.7 2.7 0 003.8 3.8l1-1',
    pencil: 'M2.5 13.5l.6-2.9 7.8-7.8 2.3 2.3-7.8 7.8-2.9.6zM9.5 4.2l2.3 2.3',
    unstar: 'M8 2l1.8 3.7 4 .6-2.9 2.8.7 4L8 11.2l-3.6 1.9.7-4-2.9-2.8 4-.6zM2.5 2.5l11 11'
  };
  function icon(name) {
    var ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg'), pa = document.createElementNS(ns, 'path');
    svg.setAttribute('viewBox', '0 0 16 16'); pa.setAttribute('d', ICONS[name] || ''); svg.appendChild(pa); return svg;
  }
  function eachInst(fn) { Object.keys(cells).forEach(function (k) { if (cells[k].inst) fn(cells[k], k); }); }

  function itemOf(id) { return G.find(S.layout.items, id); }
  function record(wid) { return B.BUILTIN[wid] ? ST.builtinRec(B.BUILTIN[wid]) : null; }
  function manifestOf(wid) { return B.BUILTIN[wid] ? B.BUILTIN[wid].manifest : (S.widgets[wid] ? S.widgets[wid].manifest : null); }
  function bounds(it) {
    if (it.kind !== 'widget') return { min: { w: 4, h: it.h }, max: { w: 12, h: it.h } };
    var m = manifestOf(it.wid);
    return m ? { min: m.size.min, max: m.size.max } : { min: { w: 2, h: 2 }, max: { w: 12, h: 12 } };
  }

  /* -- saving -- */
  /* Every change is saved as it is made (Max, 2026-12-17: no Done needed). The wait is only to join the steps of one
   * gesture; leaving edit mode or the page sends what waits at once (flushSaves). */
  var SAVE_WAIT = 120, layoutDirty = false;
  function sendLayout() { clearTimeout(saveLayoutTimer); if (!layoutDirty) return; layoutDirty = false; send({ t: 'set_pref', k: 'layout', v: S.layout }); }
  function saveLayout() {
    layoutDirty = true;
    clearTimeout(saveLayoutTimer);
    saveLayoutTimer = setTimeout(sendLayout, SAVE_WAIT);
  }
  function snap() { return JSON.stringify(S.layout.items); }
  /* A change the person made: undoable, saved. */
  function commit(items, keepPreset) {
    hist.push(snap());
    S.layout.items = items; S.layout.set = true; if (!keepPreset) S.layout.preset = '';
    renderGrid(); saveLayout(); syncTools();
  }

  /* -- geometry -- */
  function place(items) {
    if (dragging && dragging.started) return; /* nothing but the held card and its slot moves during a drag */
    items.forEach(function (it) {
      var c = cells[it.id]; if (!c) return;
      var r = G.rect(it, geo);
      c.el.style.width = r.w + 'px'; c.el.style.height = r.h + 'px';
      c.el.style.transform = 'translate(' + r.x + 'px,' + r.y + 'px)';
      c.r = r;
    });
    var rows = G.rowsUsed(items);
    gridEl.style.height = (rows ? rows * geo.pitchY - geo.gap + (S.editing ? 90 : 0) : 120) + 'px';
  }
  function reflow() {
    var w = gridEl.clientWidth;
    if (!w) return;
    geo = G.geometry(w);
    place(S.layout.items);
    fitBlocks();
  }
  if (window.ResizeObserver) new ResizeObserver(function () { reflow(); }).observe(gridEl);

  /* The rows a block's content needs (the clock block, the sites): the item follows its content. */
  var fitting = false;
  function fitBlocks() {
    if (fitting || dragging) return;
    fitting = true;
    var changed = false, items = S.layout.items;
    items.forEach(function (it) {
      if (it.kind === 'widget') return;
      var c = cells[it.id]; if (!c) return;
      var need = G.rowsFor(blockHeight(it, c), geo), cur = G.find(items, it.id);
      /* the cards below keep their gap: they move by as many rows as this one grew or shrank */
      if (need !== cur.h) { changed = true; items = G.setHeight(items, it.id, need); }
    });
    if (changed) { S.layout.items = items; place(S.layout.items); }
    fitting = false;
  }
  function blockHeight(it, c) {
    var kids = c.el.children, h = 0;
    for (var i = 0; i < kids.length; i++) { var k = kids[i]; if (k.classList.contains('ctl') || k.classList.contains('rz') || k.classList.contains('ghost')) continue; h += k.offsetHeight + (it.kind === 'tiles' ? 6 : 0); }
    return Math.max(40, h);
  }
  if (window.ResizeObserver) { var bro = new ResizeObserver(function () { fitBlocks(); }); bro.observe($('tiles')); bro.observe(document.querySelector('.hero')); }

  /* -- elements -- */
  function ctlButton(cls, label, name, on) {
    var b = el('button', cls); b.type = 'button'; b.setAttribute('aria-label', label); b.title = label; b.appendChild(icon(name));
    b.addEventListener('click', function (e) { e.stopPropagation(); on(b); });
    b.addEventListener('pointerdown', function (e) { e.stopPropagation(); });
    return b;
  }
  function decorate(it, host) {
    var ctl = el('div', 'ctl');
    if (it.kind === 'widget') {
      ctl.appendChild(ctlButton('opt', 'Options', 'gear', function (b) { openOptions(it.id, b); }));
      ctl.appendChild(ctlButton('dup', 'Duplicate', 'dup', function () { duplicate(it.id); }));
    }
    ctl.appendChild(ctlButton('rm', 'Remove', 'rm', function () { removeItem(it.id); }));
    host.appendChild(ctl);
    var rz = el('div', 'rz'); rz.setAttribute('aria-label', 'Resize'); host.appendChild(rz);
  }
  function mountBlock(it) {
    var host = it.kind === 'hero' ? $('heroBlk') : $('tilesBlk');
    host.dataset.id = it.id; host.hidden = false; host.classList.add('blk');
    if (!host.querySelector(':scope > .ctl')) decorate(it, host);
    return { el: host, kind: it.kind, inst: null };
  }
  function widgetRec(wid) {
    if (B.BUILTIN[wid]) return Promise.resolve(Object.assign(record(wid), { html: B.BUILTIN[wid].html, js: B.BUILTIN[wid].js }));
    if (recs[wid]) return Promise.resolve(recs[wid]);
    if (!pendingRecs[wid]) pendingRecs[wid] = send({ t: 'widget_get', wid: wid }).then(function (r) {
      delete pendingRecs[wid];
      if (r && r.ok && r.widget) { var v = M.validateManifest(r.widget.manifest); if (v.ok) { recs[wid] = { id: wid, custom: true, manifest: v.manifest, html: String(r.widget.html || ''), js: String(r.widget.js || ''), approved: r.widget.approved || { hosts: [], perms: [] } }; return recs[wid]; } }
      return null;
    });
    return pendingRecs[wid];
  }
  /* Network jobs go through a small queue: at most 4 run at once (the app allows 4), the rest wait their turn. A
   * "too many requests" answer is tried once more after a short wait, so a page full of widgets does not start with errors. */
  var netBusy = 0, netWait = [];
  function queued(job) {
    return new Promise(function (resolve, reject) {
      function run(again) {
        netBusy++;
        job().then(function (r) {
          netBusy--; next();
          if (again && r && r.ok === false && /too many/i.test(String(r.note || ''))) { setTimeout(function () { enqueue(false); }, 2500 + Math.random() * 1500); return; }
          resolve(r);
        }, function (e) { netBusy--; next(); reject(e); });
      }
      function enqueue(again) { if (netBusy < 4) run(again); else netWait.push(function () { run(again); }); }
      enqueue(true);
    });
  }
  function next() { while (netBusy < 4 && netWait.length) netWait.shift()(); }

  /* A notice from a widget (a price fell): a card at the foot of the page, 8 seconds, at most 3. */
  var toastBox = null;
  function showToast(name, text) {
    if (!toastBox) { toastBox = el('div', 'toasts'); toastBox.setAttribute('role', 'status'); toastBox.setAttribute('aria-live', 'polite'); document.body.appendChild(toastBox); }
    while (toastBox.children.length >= 3) toastBox.removeChild(toastBox.firstChild);
    var t = el('div', 'toast frost'); t.appendChild(el('b', null, String(name).slice(0, 40))); t.appendChild(el('span', null, String(text).slice(0, 140)));
    var x = el('button', 'tx', '\u00d7'); x.type = 'button'; x.setAttribute('aria-label', 'Dismiss'); x.addEventListener('click', function () { gone(); }); t.appendChild(x);
    toastBox.appendChild(t);
    function gone() { if (!t.parentNode) return; t.classList.add('out'); setTimeout(function () { if (t.parentNode) t.parentNode.removeChild(t); }, 300); }
    setTimeout(gone, 8000);
  }
  /* The same widget twice on this page: the other one takes what this one kept. */
  function storedHere(from, wid, k, v) { eachInst(function (o) { if (o !== from && o.wid === wid) o.inst.stored(k, v); }); }
  function instDeps(it, c) {
    return {
      fetch: function (wid, url, body) { var m = { t: 'widget_fetch', wid: wid, url: url }; if (body) m.body = body; return queued(function () { return send(m, 15000); }).then(function (r) { if (r && r.ok) return { status: r.status, ctype: String(r.ctype || ''), text: String(r.text || '') }; throw new Error((r && r.note) || 'the request failed'); }); },
      image: function (wid, url) { return queued(function () { return send({ t: 'widget_image', wid: wid, url: url }, 20000); }).then(function (r) { if (r && r.ok && typeof r.dataUrl === 'string' && /^data:image\/(png|jpeg|webp);base64,[A-Za-z0-9+\/=]+$/.test(r.dataUrl)) return r.dataUrl; throw new Error((r && r.note) || 'the picture failed'); }); },
      placeSearch: function (wid, q) { return send({ t: 'widget_place', wid: wid, q: q }, 15000).then(function (r) { if (r && r.ok) return r.places || []; throw new Error((r && r.note) || 'the search failed'); }); },
      data: function (wid, what) { return send({ t: 'wdata', wid: wid, what: what }).then(function (r) { if (r && r.ok) { var o = Object.assign({}, r); delete o.id; delete o.ok; return o; } throw new Error((r && r.note) || 'no data'); }); },
      priceRead: function (wid, p) { var m = { t: 'price_read', wid: wid, url: p.url, force: !!p.force }; if (p.selector) m.selector = p.selector; return queued(function () { return send(m, 30000); }).then(function (r) { if (r && r.ok) { var o = Object.assign({}, r); delete o.id; delete o.ok; return o; } var e = new Error((r && r.note) || 'the price could not be read'); throw e; }); },
      feedRead: function (wid, url) { return queued(function () { return send({ t: 'feed_read', wid: wid, url: url }, 20000); }).then(function (r) { if (r && r.ok) return { title: String(r.title || ''), items: Array.isArray(r.items) ? r.items : [] }; throw new Error((r && r.note) || 'the feed could not be read'); }); },
      toast: function (name, text) { showToast(name, text); },
      storageLoad: function (wid) { return send({ t: 'wstore_get', wid: wid }).then(function (r) { return r && r.ok ? r.data : {}; }); },
      storageSet: function (wid, k, v) { return send({ t: 'wstore_set', wid: wid, key: k, value: v }).then(function (r) { if (!r || !r.ok) throw new Error((r && r.note) || 'it could not be saved'); storedHere(c, wid, k, v); }); },
      storageDel: function (wid, k) { storedHere(c, wid, k, null); send({ t: 'wstore_del', wid: wid, key: k }); },
      openUrl: function (url) { send({ t: 'open_url', url: url }); },
      resized: function (px) {
        var cur = itemOf(it.id); if (!cur || !cur.auto || dragging) return;
        var b = bounds(cur), rows = Math.max(b.min.h, Math.min(b.max.h, G.rowsFor(px, geo)));
        if (rows !== cur.h) { S.layout.items = G.setHeight(S.layout.items, cur.id, rows); place(S.layout.items); }
      },
      place: function () { return S.layout.place; },
      log: function (e) { ST.log(e); var cc = cells[it.id]; if (cc && e.level === 'error') cc.el.classList.add('haserr'); }
    };
  }
  function mountWidget(it) {
    var host = el('div', 'gi wcard frost loading'); host.dataset.id = it.id; host.dataset.kind = 'widget';
    var c = { el: host, kind: 'widget', inst: null, wid: it.wid };
    var m = manifestOf(it.wid);
    host.appendChild(el('div', 'werr', m ? '' : 'This widget is not installed any more.'));
    if (!m) { host.classList.remove('loading'); host.classList.add('bad'); }
    decorate(it, host);
    widgetRec(it.wid).then(function (rec) {
      if (cells[it.id] !== c) return;
      if (!rec) { host.classList.remove('loading'); host.classList.add('bad'); host.querySelector('.werr').textContent = 'This widget could not be loaded.'; return; }
      var cur = itemOf(it.id) || it;
      var inst = new WG.Instance({ rec: rec, theme: S.theme, options: M.mergeOptions(rec.manifest, cur.opts), deps: instDeps(it, c) });
      c.inst = inst;
      host.insertBefore(inst.frame, host.firstChild);
      var r = c.r || G.rect(cur, geo); inst.setSize(Math.round(r.w), Math.round(r.h));
      var t = setTimeout(function () { host.classList.remove('loading'); host.classList.add('live'); }, 3500);
      var origNote = inst.note.bind(inst);
      inst.note = function (lv, tx) { origNote(lv, tx); };
      var origCall = inst.onCall.bind(inst);
      inst.onCall = function (d) { if (d && d.m === 'ready') { clearTimeout(t); host.classList.remove('loading'); host.classList.add('live'); } origCall(d); };
      if (io) io.observe(host);
    });
    return c;
  }
  var io = window.IntersectionObserver ? new IntersectionObserver(function (es) {
    es.forEach(function (e) { var id = e.target.dataset.id; var c = cells[id]; if (!c) return; c.onScreen = e.isIntersecting; if (c.inst) c.inst.setVisible(inSight(c)); });
  }, { threshold: 0.01 }) : null;
  /* The observer tells only of changes: the last one is kept, for a tab shown again and a widget made again. */
  function inSight(c) { return !document.hidden && c.onScreen !== false; }
  document.addEventListener('visibilitychange', function () { eachInst(function (o) { o.inst.setVisible(inSight(o)); }); });
  /* Options changed elsewhere (another new tab page, undo) reach the running widget. */
  function syncOptions(it, c) {
    var m = c.inst && c.wid === it.wid && manifestOf(it.wid); if (!m) return;
    var o = M.mergeOptions(m, it.opts);
    if (JSON.stringify(o) !== JSON.stringify(c.inst.options)) c.inst.setOptions(o);
  }

  /* Brings the elements in line with the items: new ones appear, gone ones leave. */
  function renderGrid() {
    var items = S.layout.items, ids = {};
    items.forEach(function (it, k) {
      ids[it.id] = true;
      var c = cells[it.id];
      if (!c) {
        c = it.kind === 'widget' ? mountWidget(it) : mountBlock(it);
        cells[it.id] = c;
        if (it.kind === 'widget') gridEl.appendChild(c.el);
        c.el.classList.add('nomove');
        var r0 = G.rect(it, geo); c.el.style.transform = 'translate(' + r0.x + 'px,' + r0.y + 'px)';
        requestAnimationFrame(function () { requestAnimationFrame(function () { c.el.classList.remove('nomove'); }); });
      } else syncOptions(it, c);
      c.el.style.setProperty('--k', String(k));
    });
    Object.keys(cells).forEach(function (id) {
      if (ids[id]) return;
      var c = cells[id]; delete cells[id];
      if (c.inst) { c.inst.destroy(); if (io) io.unobserve(c.el); }
      if (c.kind === 'widget') c.el.remove(); else if (!Object.keys(cells).some(function (k) { return cells[k].el === c.el; })) { c.el.hidden = true; } /* a preset gives the blocks new ids: the new cell shares this element, so it stays */
    });
    // a block that is not in the layout stays hidden
    [['hero', 'heroBlk'], ['tiles', 'tilesBlk']].forEach(function (b) { if (!items.some(function (i) { return i.kind === b[0]; })) $(b[1]).hidden = true; });
    place(items);
    requestAnimationFrame(fitBlocks);
  }

  /* -- default layout, presets, adding and removing -- */
  function ensureInstalled(wid) {
    var def = B.BUILTIN[wid]; if (!def) return Promise.resolve(true);
    var have = S.widgets[wid], m = def.manifest;
    if (have && !have.custom && JSON.stringify(have.approved.perms.slice().sort()) === JSON.stringify(m.permissions.slice().sort()) && JSON.stringify(have.approved.hosts.slice().sort()) === JSON.stringify(m.hosts.slice().sort())) return Promise.resolve(true);
    var rec = ST.builtinRec(def);
    S.widgets[wid] = { id: wid, custom: false, manifest: m, approved: rec.approved };
    return send({ t: 'widget_save', w: { custom: false, manifest: m, approved: rec.approved } }).then(function (r) { return !!(r && r.ok); });
  }
  function ensureAll(items) { return Promise.all(items.filter(function (i) { return i.kind === 'widget'; }).map(function (i) { return ensureInstalled(i.wid); })); }
  function widgetCount() { return S.layout.items.filter(function (i) { return i.kind === 'widget'; }).length; }

  function addWidgetItem(wid, opts) {
    var m = manifestOf(wid); if (!m) return false;
    if (widgetCount() >= G.WIDGETS_MAX) return false;
    var d = m.size.default, items = S.layout.items;
    var spot = G.findSpot(items, d.w, d.h);
    var it = { id: G.newId(items), kind: 'widget', wid: wid, x: spot.x, y: spot.y, w: d.w, h: d.h, opts: opts || {}, auto: false };
    commit(G.compact(items.concat([it])));
    var c = cells[it.id];
    if (c) setTimeout(function () { c.el.scrollIntoView({ block: 'nearest', behavior: calm() ? 'auto' : 'smooth' }); }, 120);
    return true;
  }
  function addBlock(kind) {
    var items = S.layout.items; if (items.some(function (i) { return i.kind === kind; })) return;
    var w = 12, h = kind === 'hero' ? 6 : 4, spot = G.findSpot(items, w, h);
    commit(G.compact(items.concat([{ id: G.newId(items), kind: kind, x: 0, y: spot.y, w: w, h: h }])));
  }
  function removeItem(id) {
    var c = cells[id]; var go = function () { commit(G.compact(S.layout.items.filter(function (i) { return i.id !== id; }))); closePop(); };
    if (c && !calm()) { var a = c.el.animate([{ opacity: 1, scale: 1 }, { opacity: 0, scale: .82 }], { duration: 230, easing: 'ease-in' }); a.onfinish = go; } else go();
  }
  function duplicate(id) {
    var it = itemOf(id); if (!it || widgetCount() >= G.WIDGETS_MAX) return;
    var items = S.layout.items, spot = G.findSpot(items, it.w, it.h);
    var d = Object.assign({}, it, { id: G.newId(items), x: spot.x, y: spot.y, opts: JSON.parse(JSON.stringify(it.opts || {})) });
    commit(G.compact(items.concat([d])));
  }
  function applyPreset(name) {
    var items = G.presetItems(name);
    ensureAll(items).then(function () { hist.push(snap()); S.layout.items = items; S.layout.set = true; S.layout.preset = name; renderGrid(); saveLayout(); syncTools(); });
  }
  function ensureDefault() {
    if (!S.layout.set && !S.layout.items.length) S.layout.items = G.presetItems('minimal');
  }
  function setLayout(l) {
    S.layout = G.cleanLayout(l); ensureDefault(); S.layout.items = G.compact(S.layout.items);
    return ensureAll(S.layout.items).then(function () { renderGrid(); });
  }

  /* -- the place for the weather -- */
  function rebuildLocationWidgets() {
    var ids = Object.keys(cells).filter(function (id) { var c = cells[id]; return c.inst && (c.inst.perms.indexOf('location') >= 0); });
    ids.forEach(function (id) {
      var c = cells[id], it = itemOf(id); if (!it) return;
      c.inst.destroy(); if (io) io.unobserve(c.el); c.inst = null; c.el.classList.remove('live'); c.el.classList.add('loading');
      widgetRec(it.wid).then(function (rec) {
        if (!rec || cells[id] !== c) return;
        var inst = new WG.Instance({ rec: rec, theme: S.theme, options: M.mergeOptions(rec.manifest, (itemOf(id) || it).opts), deps: instDeps(it, c) });
        c.inst = inst; inst.setVisible(inSight(c)); c.el.insertBefore(inst.frame, c.el.firstChild);
        var r = c.r || G.rect(it, geo); inst.setSize(Math.round(r.w), Math.round(r.h));
        var origCall = inst.onCall.bind(inst);
        inst.onCall = function (d) { if (d && d.m === 'ready') { c.el.classList.remove('loading'); c.el.classList.add('live'); } origCall(d); };
        if (io) io.observe(c.el);
      });
    });
  }
  function setPlace(p) {
    S.layout.place = p ? G.cleanPlace(p) : null; S.layout.set = S.layout.set || S.layout.items.length > 0;
    saveLayout(); rebuildLocationWidgets();
  }

  /* -- drag and resize (edit mode) -- */
  var dragging = null, scrollTimer = 0, lastY = 0;
  gridEl.addEventListener('pointerdown', function (e) {
    if (dragging || !S.editing || e.button !== 0) return;
    var gi = e.target.closest('.gi'); if (!gi || e.target.closest('.ctl')) return;
    var rz = e.target.closest('.rz');
    if (!rz && e.target.closest('.tile')) return;
    var id = gi.dataset.id;
    var it = id && itemOf(id); if (!it) return;
    var c = cells[id], r = c.r || G.rect(it, geo);
    var others = S.layout.items.filter(function (x) { return x.id !== id; });
    dragging = { id: id, mode: rz ? 'size' : 'move', sx: e.clientX, sy: e.clientY, ox: r.x, oy: r.y, ow: r.w, oh: r.h, base: S.layout.items, before: snap(), started: false, pid: e.pointerId,
      /* the slot it points at now, and the lowest row it can be put on: well under everything else (a gap is allowed) */
      cell: rz ? { w: it.w, h: it.h } : { x: it.x, y: it.y }, floor: Math.max(it.y, G.rowsUsed(others)) + 14, next: null };
    document.querySelectorAll('.gi.sel').forEach(function (n) { n.classList.remove('sel'); });
    gi.classList.add('sel'); S.sel = id;
    window.addEventListener('pointermove', dragMove); window.addEventListener('pointerup', dragEnd); window.addEventListener('pointercancel', dragEnd);
    e.preventDefault();
  });
  function setGhost(r) {
    ghost.style.width = r.w + 'px'; ghost.style.height = r.h + 'px'; ghost.style.transform = 'translate(' + r.x + 'px,' + r.y + 'px)';
  }
  function dragMove(e) {
    var d = dragging; if (!d || e.pointerId !== d.pid) return;
    var dx = e.clientX - d.sx, dy = e.clientY - d.sy, c = cells[d.id], it = G.find(d.base, d.id);
    if (!d.started) {
      if (dx * dx + dy * dy < 25) return;
      d.started = true; d.scroll0 = $('page').scrollTop; d.width = gridEl.clientWidth;
      c.el.classList.add(d.mode === 'move' ? 'drag' : 'sizing', 'nomove');
      root.classList.add('dragging', d.mode === 'move' ? 'moving' : 'resizing');
      /* the slot starts on the card: no flight in from where it last was */
      ghost.style.transition = 'none'; setGhost(G.rect(it, geo)); void ghost.offsetWidth; ghost.style.transition = '';
      ghost.classList.add('on'); lastY = e.clientY; scrollTimer = setInterval(autoScroll, 16);
    }
    lastY = e.clientY; d.cx = e.clientX; d.cy = e.clientY;
    var sdy = dy + ($('page').scrollTop - d.scroll0);
    var next;
    if (d.mode === 'move') {
      var px = d.ox + dx, py = Math.max(-10, d.oy + sdy);
      c.el.style.transform = 'translate(' + px + 'px,' + py + 'px)';
      var cx = G.clamp(G.stickyCell(d.cell.x, px, geo.pitchX), 0, G.COLS - it.w);
      var cy = G.clamp(G.stickyCell(d.cell.y, py, geo.pitchY), 0, d.floor);
      if (cx === d.cell.x && cy === d.cell.y) return;
      d.cell = { x: cx, y: cy };
      next = G.moveTo(d.base, d.id, cx, cy);
    } else {
      var b = bounds(it), maxW = Math.min(b.max.w, G.COLS - it.x);
      var pw = G.clamp(d.ow + dx, Math.min(b.min.w, maxW) * geo.pitchX - geo.gap, maxW * geo.pitchX - geo.gap);
      var ph = it.kind === 'widget' ? G.clamp(d.oh + sdy, b.min.h * geo.pitchY - geo.gap, b.max.h * geo.pitchY - geo.gap) : d.oh;
      c.el.style.width = pw + 'px'; c.el.style.height = ph + 'px';
      var sw = G.stickyCell(d.cell.w, pw + geo.gap, geo.pitchX);
      var sh = it.kind === 'widget' ? G.stickyCell(d.cell.h, ph + geo.gap, geo.pitchY) : it.h;
      if (sw === d.cell.w && sh === d.cell.h) return;
      d.cell = { w: sw, h: sh };
      next = G.resizeTo(d.base, d.id, sw, sh, b.min, b.max);
    }
    d.next = next;
    var slot = G.find(next, d.id);
    setGhost(G.rect(slot, geo));
    /* the page only grows while a card is held: a shrinking page would move the scroll under the hand */
    var h = Math.max(parseFloat(gridEl.style.height) || 0, (slot.y + slot.h) * geo.pitchY - geo.gap + 90);
    gridEl.style.height = h + 'px';
  }
  function autoScroll() {
    var pg = $('page'), h = window.innerHeight;
    /* down only while the grid goes on below the window: the held card itself would make the page longer for ever */
    if (lastY > h - 70) { if (gridEl.getBoundingClientRect().bottom > h - 20) pg.scrollTop += Math.min(22, (lastY - (h - 70)) / 2); }
    else if (lastY < 80) pg.scrollTop -= Math.min(22, (80 - lastY) / 2);
    if (dragging && dragging.cx != null) dragMove({ pointerId: dragging.pid, clientX: dragging.cx, clientY: dragging.cy });
  }
  function dragEnd(e) {
    var d = dragging; if (d && e.pointerId !== d.pid) return;
    dragging = null; clearInterval(scrollTimer);
    window.removeEventListener('pointermove', dragMove); window.removeEventListener('pointerup', dragEnd); window.removeEventListener('pointercancel', dragEnd);
    if (!d || !d.started) return;
    lastDragEnd = Date.now();
    var c = cells[d.id];
    ghost.classList.remove('on');
    root.classList.remove('dragging', 'moving', 'resizing');
    if (!c) { place(S.layout.items); return; }
    c.el.classList.remove('drag', 'sizing', 'nomove');
    var items = (e.type !== 'pointercancel' && d.next) || d.base;
    // widgets the person sized stop following their own content
    items = items.map(function (x) { if (x.id === d.id && d.mode === 'size' && d.next && x.kind === 'widget') { var o = Object.assign({}, x); o.auto = false; return o; } return x; });
    if (JSON.stringify(items) !== d.before) { hist.push(d.before); S.layout.items = items; S.layout.set = true; S.layout.preset = ''; saveLayout(); syncTools(); }
    place(S.layout.items);
    if (gridEl.clientWidth !== d.width) reflow();
    if (d.mode === 'size' && c.inst) { var r = G.rect(G.find(S.layout.items, d.id), geo); c.inst.setSize(Math.round(r.w), Math.round(r.h)); }
    c.el.dataset.moved = '1'; setTimeout(function () { c.el.dataset.moved = ''; }, 60);
  }

  /* -- undo and redo -- */
  function undo() { var cur = snap(), prev = hist.undo(cur); if (prev == null) return; S.layout.items = JSON.parse(prev); saveLayout(); renderGrid(); syncTools(); }
  function redo() { var cur = snap(), nx = hist.redo(cur); if (nx == null) return; S.layout.items = JSON.parse(nx); saveLayout(); renderGrid(); syncTools(); }
  document.addEventListener('keydown', function (e) {
    if (!S.editing || dragging || !(e.ctrlKey || e.metaKey) || /^(INPUT|TEXTAREA|SELECT)$/.test((document.activeElement || {}).tagName || '')) return;
    var k = e.key.toLowerCase();
    if (k === 'z' && !e.shiftKey) { e.preventDefault(); undo(); } else if (k === 'y' || (k === 'z' && e.shiftKey)) { e.preventDefault(); redo(); }
  });

  /* -- the popover: presets and a widget's options -- */
  var press = null;
  function overlayOpen() { return !pop.hidden || !$('sheet').hidden; }
  document.addEventListener('pointerdown', function (e) {
    press = { empty: S.editing && e.button === 0 && C.emptyGround(e.target), overlay: overlayOpen() };
  }, true);
  var pop = $('pop');
  function openPop(anchor, build) {
    pop.hidden = false; pop.textContent = ''; pop.classList.remove('menu'); pop.removeAttribute('role'); build(pop);
    var r = anchor.getBoundingClientRect(), w = pop.offsetWidth || 260;
    var left = Math.min(window.innerWidth - w - 12, Math.max(12, r.left + r.width / 2 - w / 2));
    pop.style.left = left + 'px'; pop.style.top = Math.min(window.innerHeight - 120, r.bottom + 10) + 'px';
    pop.style.setProperty('--ox', (r.left + r.width / 2 - left) + 'px');
    pop.style.animation = 'none'; void pop.offsetWidth; pop.style.animation = '';
  }
  function closePop() { pop.hidden = true; pop.textContent = ''; pop.classList.remove('menu'); pop.removeAttribute('role'); }
  /* The menu's keys: arrows, Home and End move, Enter is the button's own, Esc and Tab close it. */
  document.addEventListener('keydown', function (e) {
    if (pop.hidden || !pop.classList.contains('menu')) return;
    var items = Array.prototype.slice.call(pop.querySelectorAll('.item')), at = items.indexOf(document.activeElement), to = -1;
    if (e.key === 'ArrowDown') to = (at + 1) % items.length;
    else if (e.key === 'ArrowUp') to = (at <= 0 ? items.length : at) - 1;
    else if (e.key === 'Home') to = 0;
    else if (e.key === 'End') to = items.length - 1;
    else if (e.key === 'Escape' || e.key === 'Tab') { var b = pop.menuFor; e.preventDefault(); e.stopPropagation(); closePop(); if (b && b.isConnected) b.focus(); return; }
    else return;
    e.preventDefault(); e.stopPropagation(); items[to].focus();
  }, true);
  document.addEventListener('pointerdown', function (e) { if (!pop.hidden && !pop.contains(e.target) && !e.target.closest('.opt') && !e.target.closest('#etools')) closePop(); }, true);

  function openOptions(id, anchor) {
    var it = itemOf(id), m = it && manifestOf(it.wid); if (!m) return;
    var c = cells[id];
    openPop(anchor, function (p) {
      p.appendChild(el('h4', null, m.name));
      var frm = el('div', 'frm');
      var cur = M.mergeOptions(m, it.opts);
      var push = function () { var o = {}; Object.keys(cur).forEach(function (k) { o[k] = cur[k]; }); var items = S.layout.items.map(function (x) { if (x.id !== id) return x; var y = Object.assign({}, x); y.opts = G.cleanOpts(o); return y; }); S.layout.items = items; S.layout.set = true; saveLayout(); if (c && c.inst) c.inst.setOptions(M.mergeOptions(m, o)); };
      var any = false;
      m.options.forEach(function (op) {
        any = true;
        var ctl;
        if (op.type === 'toggle') ctl = toggle(!!cur[op.key], function (v) { cur[op.key] = v; push(); });
        else if (op.type === 'select') { ctl = el('select', 'field'); op.choices.forEach(function (ch) { var o = el('option', null, ch); o.value = ch; ctl.appendChild(o); }); ctl.value = cur[op.key]; ctl.addEventListener('change', function () { cur[op.key] = ctl.value; push(); }); }
        else if (op.type === 'number') { ctl = el('input', 'field'); ctl.type = 'number'; if (op.min != null) ctl.min = op.min; if (op.max != null) ctl.max = op.max; if (op.step != null) ctl.step = op.step; ctl.value = cur[op.key]; ctl.addEventListener('input', function () { var v = parseFloat(ctl.value); if (isFinite(v)) { cur[op.key] = v; push(); } }); }
        else if (op.type === 'color') { ctl = el('input', 'field'); ctl.type = 'color'; ctl.value = /^#[0-9a-f]{6}$/i.test(cur[op.key]) ? cur[op.key] : '#fe8f34'; ctl.style.padding = '2px'; ctl.addEventListener('input', function () { cur[op.key] = ctl.value; push(); }); }
        else { ctl = el('input', 'field'); ctl.type = 'text'; ctl.maxLength = 300; ctl.value = cur[op.key]; ctl.addEventListener('input', function () { cur[op.key] = ctl.value; push(); }); }
        frm.appendChild(row(op.label, ctl));
      });
      if (!any) frm.appendChild(el('div', 'none', 'This widget has no options.'));
      p.appendChild(frm);
      var lg = ST.logsFor(m.id === it.wid ? it.wid : it.wid).slice(-12);
      if (lg.length) { p.appendChild(el('h4', null, 'Console')); var box = el('div', 'log'); lg.forEach(function (l) { box.appendChild(el('div', l.level === 'error' ? 'e' : l.level === 'warn' ? 'w' : '', l.text)); }); p.appendChild(box); }
      if (!B.BUILTIN[it.wid]) { var eb = el('button', 'item'); eb.type = 'button'; eb.appendChild(el('b', null, 'Edit the code')); eb.addEventListener('click', function () { closePop(); getSource(it.wid).then(function (r) { if (r) ST.openEditor(r); }); }); p.appendChild(eb); }
    });
  }

  /* -- the edit toolbar -- */
  var tools = $('etools'), tb = {};
  function tbtn(key, label, ic, cls, on) {
    var b = el('button', 'tb ' + (cls || '')); b.type = 'button'; b.setAttribute('aria-label', label); b.title = label;
    if (ic) b.appendChild(icon(ic)); if (label && cls !== 'ico') b.appendChild(el('span', null, label));
    b.addEventListener('click', function (e) { e.stopPropagation(); on(b); }); tb[key] = b; tools.appendChild(b); return b;
  }
  function sep() { tools.appendChild(el('i', 'sep')); }
  tbtn('add', 'Add widget', 'plus', '', function () { ST.openGallery(); });
  tbtn('presets', 'Layouts', 'layout', '', function (b) {
    openPop(b, function (p) {
      p.appendChild(el('h4', null, 'Layouts'));
      Object.keys(G.PRESETS).forEach(function (k) {
        var it = el('button', 'item' + (S.layout.preset === k ? ' on' : '')); it.type = 'button';
        it.appendChild(el('b', null, G.PRESETS[k].name)); it.appendChild(el('small', null, G.PRESETS[k].note));
        it.addEventListener('click', function () { closePop(); applyPreset(k); }); p.appendChild(it);
      });
    });
  });
  sep();
  tbtn('undo', 'Undo', 'undo', 'ico', undo);
  tbtn('redo', 'Redo', 'redo', 'ico', redo);
  tbtn('reset', 'Reset', 'reset', '', function (b) {
    if (b.dataset.sure !== '1') { b.dataset.sure = '1'; b.lastChild.textContent = 'Sure?'; setTimeout(function () { b.dataset.sure = ''; b.lastChild.textContent = 'Reset'; }, 2600); return; }
    b.dataset.sure = ''; b.lastChild.textContent = 'Reset'; applyPreset('minimal');
  });
  sep();
  tbtn('import', 'Import', 'down', '', function () { pickFile(); });
  tbtn('export', 'Export', 'up', '', function () { exportPage(); });
  sep();
  tbtn('appearance', 'Appearance', 'brush', '', function () { setPanel(!S.panel); });
  tbtn('done', 'Done', 'check', 'primary', function () { setEditing(false); });
  function syncTools() {
    if (tb.undo) { tb.undo.disabled = !hist.canUndo(); tb.redo.disabled = !hist.canRedo(); tb.appearance.setAttribute('aria-pressed', String(S.panel)); }
  }

  /* -- import and export -- */
  function pickFile() { var f = $('pickjson'); f.value = ''; f.click(); }
  $('pickjson').addEventListener('change', function () {
    var f = this.files && this.files[0]; if (!f) return;
    if (f.size > 400000) { ST.openImport({ ok: false, errors: ['The file is too big (400 KB at most).'] }); return; }
    var rd = new FileReader();
    rd.onload = function () { ST.openImport(M.parseWidgetFile(String(rd.result || ''), f.name), f.name); };
    rd.onerror = function () { ST.openImport({ ok: false, errors: ['The file could not be read.'] }); };
    rd.readAsText(f);
  });
  function exportPage() {
    var wids = {}; S.layout.items.forEach(function (i) { if (i.kind === 'widget' && !B.BUILTIN[i.wid]) wids[i.wid] = true; });
    Promise.all(Object.keys(wids).map(getSource)).then(function (list) {
      var out = { flare_newtab: 1, exported: new Date().toISOString().slice(0, 10), layout: { v: 1, items: S.layout.items, preset: S.layout.preset }, widgets: list.filter(Boolean).map(function (r) { return { manifest: r.manifest, html: r.html, js: r.js }; }) };
      var blob = new Blob([JSON.stringify(out, null, 2)], { type: 'application/json' });
      var a = document.createElement('a'); a.href = URL.createObjectURL(blob); a.download = 'flare-new-tab.json'; document.body.appendChild(a); a.click();
      setTimeout(function () { URL.revokeObjectURL(a.href); a.remove(); }, 4000);
    });
  }

  /* -- what the studio needs from the page -- */
  function getSource(wid) { return widgetRec(wid); }
  function installRecord(rec) {
    var m = rec.manifest;
    if (B.BUILTIN[m.id]) return Promise.resolve({ ok: false, note: 'That id belongs to a built-in widget.' });
    return send({ t: 'widget_save', w: rec }).then(function (r) {
      if (r && r.ok) {
        S.widgets[m.id] = { id: m.id, custom: true, manifest: m, approved: rec.approved };
        recs[m.id] = { id: m.id, custom: true, manifest: m, html: rec.html, js: rec.js, approved: rec.approved };
        // a widget already on the page runs the new code
        Object.keys(cells).forEach(function (id) { var c = cells[id]; if (c.wid === m.id && c.inst) { var it = itemOf(id); c.inst.destroy(); c.inst = null; c.el.classList.remove('live'); c.el.classList.add('loading'); widgetRec(m.id).then(function (rec2) { if (!rec2 || cells[id] !== c) return; var inst = new WG.Instance({ rec: rec2, theme: S.theme, options: M.mergeOptions(rec2.manifest, (itemOf(id) || it).opts), deps: instDeps(it, c) }); c.inst = inst; inst.setVisible(inSight(c)); c.el.insertBefore(inst.frame, c.el.firstChild); var oc = inst.onCall.bind(inst); inst.onCall = function (d) { if (d && d.m === 'ready') { c.el.classList.remove('loading'); c.el.classList.add('live'); } oc(d); }; }); } });
      }
      return { ok: !!(r && r.ok), note: r && r.note };
    });
  }
  function removeWidgetEverywhere(wid) {
    return send({ t: 'widget_delete', wid: wid }).then(function () {
      delete S.widgets[wid]; delete recs[wid];
      if (S.layout.items.some(function (i) { return i.wid === wid; })) commit(G.compact(S.layout.items.filter(function (i) { return i.wid !== wid; })));
    });
  }
  ST.init({
    S: S, theme: function () { return S.theme; },
    addWidget: addWidgetItem, addBlock: addBlock, addBuiltin: function (id) { return ensureInstalled(id).then(function () { return addWidgetItem(id); }); },
    installRecord: installRecord, removeWidget: removeWidgetEverywhere, getSource: getSource, pickFile: pickFile,
    fetchAs: function (wid, url) { return send({ t: 'widget_fetch', wid: wid, url: url }, 15000).then(function (r) { if (r && r.ok) return { status: r.status, ctype: String(r.ctype || ''), text: String(r.text || '') }; throw new Error((r && r.note) || 'the request failed'); }); },
    applyLayout: function (lay) { hist.push(snap()); lay.set = true; S.layout.items = lay.items; S.layout.preset = ''; S.layout.set = true; ensureAll(lay.items).then(function () { renderGrid(); saveLayout(); syncTools(); }); }
  });

  /* ------------------------------------------------------------- edit mode and the appearance panel ------------- */
  var panel = $('panel');
  var thumbsDone = '';
  function setPanel(on) {
    S.panel = !!on; root.classList.toggle('panel', S.panel);
    if (S.panel) buildPanel(); syncTools();
    setTimeout(reflow, 20);
  }
  var lastDragEnd = 0;
  function setEditing(on) {
    if (!on) flushSaves();
    S.editing = !!on;
    root.classList.toggle('editing', S.editing);
    $('editBtn').setAttribute('aria-pressed', S.editing ? 'true' : 'false');
    if (!S.editing) { closePop(); ST.close(); setPanel(false); document.querySelectorAll('.gi.sel').forEach(function (n) { n.classList.remove('sel'); }); }
    else { hist = new G.History(60); syncTools(); }
    place(S.layout.items);
    setTimeout(function () { reflow(); }, 30);
  }
  $('editBtn').addEventListener('click', function () { setEditing(!S.editing); });

  /* A click on empty ground leaves edit mode (Max, 2026-12-17). Empty is anywhere that is not a card, tile, control,
   * toolbar, menu, panel or sheet. The press and the release must both be on empty ground (a drag that ends over
   * empty ground is not a click on it), nothing is held, no drag ended just now, and no menu or sheet was open at the
   * press (that click closes it and nothing more). */
  document.addEventListener('click', function (e) {
    var p = press; press = null;
    if (!p) return;
    if (C.leaveOnEmptyClick({ editing: S.editing, downEmpty: p.empty, upEmpty: C.emptyGround(e.target), held: !!(dragging || drag), sinceDrag: Date.now() - lastDragEnd, overlay: p.overlay })) setEditing(false);
  });

  function seg(items, current, on) {
    var s = el('div', 'seg'); s.setAttribute('role', 'radiogroup');
    items.forEach(function (it) {
      var b = el('button', null, it.label); b.type = 'button'; b.setAttribute('role', 'radio'); b.setAttribute('aria-checked', String(it.value === current));
      b.addEventListener('click', function () { Array.prototype.forEach.call(s.children, function (c) { c.setAttribute('aria-checked', 'false'); }); b.setAttribute('aria-checked', 'true'); on(it.value); });
      s.appendChild(b);
    });
    return s;
  }
  function toggle(value, on) {
    var b = el('button', 'sw-switch'); b.type = 'button'; b.setAttribute('role', 'switch'); b.setAttribute('aria-checked', String(!!value));
    b.addEventListener('click', function () { var v = b.getAttribute('aria-checked') !== 'true'; b.setAttribute('aria-checked', String(v)); on(v); });
    return b;
  }
  function row(label, ctl) { var r = el('div', 'row'); r.appendChild(el('label', null, label)); r.appendChild(ctl); return r; }
  function slider(min, max, step, value, fmt, on) {
    var i = el('input'); i.type = 'range'; i.min = min; i.max = max; i.step = step; i.value = value;
    var paint = function () { i.style.setProperty('--p', ((i.value - min) / (max - min) * 100) + '%'); };
    paint();
    i.addEventListener('input', function () { paint(); on(Number(i.value)); });
    return i;
  }

  function swatchFor(k) {
    var b = el('button', 'sw'); b.type = 'button'; b.setAttribute('role', 'radio'); b.dataset.kind = k.id;
    b.setAttribute('aria-checked', String(S.wall.kind === k.id)); b.title = k.name;
    if (k.id === 'plain') { var p = el('i'); p.style.background = 'var(--t-ground-solid)'; b.appendChild(p); }
    else if (k.id === 'soft') { var s = el('i'); s.style.background = 'radial-gradient(80% 70% at 78% 12%, color-mix(in srgb, var(--frost-a, var(--t-accent)) 40%, transparent), transparent 62%), radial-gradient(70% 60% at 12% 92%, color-mix(in srgb, var(--frost-b, #7a5cff) 30%, transparent), transparent 64%), var(--t-ground-solid)'; b.appendChild(s); }
    else if (k.id === 'theme') { var t = el('i'); t.style.background = 'linear-gradient(160deg, color-mix(in srgb, var(--t-side) 100%, #fff 5%), var(--t-side))'; b.appendChild(t); }
    else if (k.id === 'picture' || k.id === 'video') {
      var m = S.wall.media;
      var have = m && (k.id === 'video') === mediaIsVideo(m);
      if (have && S.wall.poster) { var im = new Image(); im.src = S.wall.poster; im.alt = ''; b.appendChild(im); }
      else if (have && k.id === 'picture') { var im2 = new Image(); im2.src = m; im2.alt = ''; b.appendChild(im2); }
      else { var g = el('i'); g.style.background = 'repeating-linear-gradient(135deg, rgba(255,255,255,.05) 0 8px, rgba(255,255,255,.1) 8px 16px)'; b.appendChild(g); }
    } else { var cv = el('canvas'); cv.width = 240; cv.height = 150; b.appendChild(cv); }
    b.appendChild(el('span', null, k.name));
    b.addEventListener('click', function () { chooseKind(k); });
    return b;
  }

  function chooseKind(k) {
    if (k.needsMedia) {
      var m = S.wall.media, have = m && (k.id === 'video') === mediaIsVideo(m);
      if (!have) { pick(k.id); return; }
    }
    S.wall.kind = k.id; saveWall(); applyWall(); buildPanel(true);
  }

  function pick(kind) {
    S.note = ''; var note = panel.querySelector('.pnote'); if (note) { note.textContent = 'Choosing a file...'; note.className = 'note pnote'; }
    send({ t: 'pick_file', kind: kind }, 600000).then(function (r) {
      if (r && r.ok && typeof r.media === 'string' && W.MEDIA_RE.test(r.media)) {
        S.wall.kind = kind; S.wall.media = r.media; S.wall.poster = ''; posterTried = '';
        saveWall(); applyWall(); buildPanel(true);
      } else {
        var n = panel.querySelector('.pnote');
        if (n) { n.textContent = r && r.note ? String(r.note).slice(0, 160) : (r && r.cancelled ? '' : 'That did not work.'); n.className = 'note pnote' + (r && r.note ? ' err' : ''); }
      }
    });
  }

  var thumbQueue = 0;
  function drawThumbs() {
    var key = S.wall.palette + '|' + S.theme.name + '|' + S.theme.tokens.accent;
    var cvs = Array.prototype.slice.call(panel.querySelectorAll('.sw canvas'));
    if (!cvs.length) return;
    var gen = ++thumbQueue;
    var off = document.createElement('canvas'); off.width = 240; off.height = 150; off.style.cssText = 'position:fixed;left:-9999px;width:240px;height:150px';
    document.body.appendChild(off);
    var e = new W.Engine(off, { scale: 1 });
    // The offscreen engine is sized by its own CSS box; its scale stays 1 at any display scale.
    e.resize = function () { return false; };
    e.setColors(palette(), S.theme.dark);
    var i = 0;
    (function next() {
      if (gen !== thumbQueue || i >= cvs.length) { if (e.gl) { var ext = e.gl.getExtension('WEBGL_lose_context'); if (ext) ext.loseContext(); } off.remove(); if (gen === thumbQueue) thumbsDone = key; return; }
      var c = cvs[i++], id = c.parentNode.dataset.kind;
      if (e.setKind(id)) { e._draw(14 + i * 5); var g = c.getContext('2d'); g.drawImage(off, 0, 0, c.width, c.height); }
      requestAnimationFrame(next);
    })();
  }

  function buildPanel(keepScroll) {
    var sc = panel.querySelector('.body'), top = sc ? sc.scrollTop : 0;
    panel.textContent = '';
    var hd = el('div', 'hd'); hd.appendChild(el('h2', null, 'Appearance'));
    var done = el('button', 'done', 'Close'); done.type = 'button'; done.addEventListener('click', function () { setPanel(false); }); hd.appendChild(done);
    panel.appendChild(hd);
    var body = el('div', 'body'); panel.appendChild(body);

    body.appendChild(el('h3', null, 'Wallpaper'));
    var groups = {};
    W.KINDS.forEach(function (k) { (groups[k.group] = groups[k.group] || []).push(k); });
    Object.keys(groups).forEach(function (g) {
      body.appendChild(el('div', 'group', g));
      var grid = el('div', 'swatches'); grid.setAttribute('role', 'radiogroup');
      groups[g].forEach(function (k) { grid.appendChild(swatchFor(k)); });
      body.appendChild(grid);
    });

    var k = W.kindOf(S.wall.kind);
    var opts = el('div', 'opts'); body.appendChild(opts);
    if (k.shader) {
      var dots = el('div', 'dots'); dots.setAttribute('role', 'radiogroup');
      W.PALETTE_IDS.forEach(function (pid) {
        var d = el('button', 'dot'); d.type = 'button'; d.setAttribute('role', 'radio'); d.setAttribute('aria-label', pid); d.title = pid[0].toUpperCase() + pid.slice(1);
        d.setAttribute('aria-checked', String(S.wall.palette === pid));
        var c = pid === 'theme' ? W.paletteColors('theme', S.theme.tokens) : W.PALETTES[pid];
        var css = function (v) { return 'rgb(' + v.map(function (x) { return Math.round(Math.min(1, x) * 255); }).join(',') + ')'; };
        d.style.background = 'linear-gradient(135deg,' + css(c[1]) + ',' + css(c[2]) + ' 60%,' + css(c[3]) + ')';
        d.addEventListener('click', function () { S.wall.palette = pid; saveWall(); applyWall(); Array.prototype.forEach.call(dots.children, function (x) { x.setAttribute('aria-checked', String(x === d)); }); drawThumbs(); });
        dots.appendChild(d);
      });
      opts.appendChild(row('Colours', dots));
      opts.appendChild(row('Speed', slider(0.2, 2.5, 0.1, S.wall.speed, null, function (v) { S.wall.speed = v; engine.setSpeed(v); saveWall(); })));
    }
    if (k.shader || k.needsMedia) opts.appendChild(row('Dim', slider(0, 0.8, 0.02, S.wall.dim, null, function (v) { S.wall.dim = v; scrim.style.opacity = String(v); saveWall(); })));
    if (k.needsMedia) opts.appendChild(row('Blur', slider(0, 20, 1, S.wall.blur, null, function (v) { S.wall.blur = v; applyWall(); })));
    if (k.anim) opts.appendChild(row('Hold still', toggle(S.wall.still, function (v) { S.wall.still = v; saveWall(); syncReasons(); })));
    var btns = el('div', 'btns');
    var bp = el('button', 'btn', 'Choose picture...'); bp.type = 'button'; bp.addEventListener('click', function () { pick('picture'); });
    var bv = el('button', 'btn', 'Choose video...'); bv.type = 'button'; bv.addEventListener('click', function () { pick('video'); });
    btns.appendChild(bp); btns.appendChild(bv); body.appendChild(btns);
    var pn = el('p', 'note pnote', 'Pictures up to ' + S.caps.picture + ', videos up to ' + S.caps.video + ' (MP4 or WebM, no sound). A copy is kept in your profile.');
    body.appendChild(pn);
    if (calm()) body.appendChild(el('p', 'note', 'Windows animation effects are off, so wallpapers hold a still frame.'));

    body.appendChild(el('h3', null, 'Place'));
    var placeBox = el('div'); body.appendChild(placeBox);
    (function drawPlace() {
      placeBox.textContent = '';
      var cur = S.layout.place;
      var inp = el('input', 'field'); inp.type = 'text'; inp.maxLength = 60; inp.placeholder = cur ? cur.name : 'Search a city'; inp.style.width = '100%';
      var res = el('div', 'places');
      placeBox.appendChild(inp); placeBox.appendChild(res);
      if (cur) { var b0 = el('button', 'btn', 'Clear place'); b0.type = 'button'; b0.style.marginTop = '8px'; b0.addEventListener('click', function () { setPlace(null); drawPlace(); }); placeBox.appendChild(b0); }
      placeBox.appendChild(el('p', 'note', cur ? 'Used by the weather and the sun. Only the city name and a rough position are kept, on this PC.' : 'For the weather and the sun. Type a city and pick it. It is looked up once; nothing else is sent.'));
      var timer = 0;
      inp.addEventListener('input', function () {
        clearTimeout(timer); var q = inp.value.trim();
        if (q.length < 2) { res.textContent = ''; return; }
        timer = setTimeout(function () {
          send({ t: 'place_search', q: q }, 15000).then(function (r) {
            res.textContent = '';
            if (!r || !r.ok) { res.appendChild(el('div', 'note err', (r && r.note) || 'The search did not work.')); return; }
            if (!Array.isArray(r.places) || !r.places.length) { res.appendChild(el('div', 'note', 'No city found.')); return; }
            r.places.slice(0, 6).forEach(function (p0) {
              var p = G.cleanPlace(p0); if (!p) return;
              var b = el('button', null, p.name); b.type = 'button';
              b.addEventListener('click', function () { setPlace(p); drawPlace(); });
              res.appendChild(b);
            });
          });
        }, 350);
      });
    })();

    body.appendChild(el('h3', null, 'Sites'));
    body.appendChild(row('How many', seg([{ label: '4', value: 4 }, { label: '8', value: 8 }, { label: '12', value: 12 }], S.count, function (v) { S.count = v; send({ t: 'set_pref', k: 'tile_count', v: v }); })));
    if (S.hidden > 0) {
      var uh = el('button', 'btn', 'Show ' + S.hidden + ' hidden site' + (S.hidden === 1 ? '' : 's')); uh.type = 'button';
      uh.addEventListener('click', function () { send({ t: 'set_pref', k: 'tile_op', v: { op: 'unhide' } }); });
      var w = el('div', 'btns'); w.appendChild(uh); body.appendChild(w);
    }
    body.appendChild(el('p', 'note', 'Drag a site to move it. The cross removes it from this page; your history stays.'));

    body.appendChild(el('h3', null, 'Page'));
    body.appendChild(row('Clock', toggle(S.ui.clock, function (v) { S.ui.clock = v; saveUi(); renderClock(); })));
    body.appendChild(row('24-hour time', toggle(S.ui.h24, function (v) { S.ui.h24 = v; saveUi(); renderClock(); })));
    body.appendChild(row('Clock size', seg([{ label: 'S', value: 's' }, { label: 'M', value: 'm' }, { label: 'L', value: 'l' }], S.ui.clockSize, function (v) { S.ui.clockSize = v; saveUi(); renderClock(); })));
    body.appendChild(row('Date', toggle(S.ui.date, function (v) { S.ui.date = v; saveUi(); renderClock(); })));
    body.appendChild(row('Greeting', toggle(S.ui.greeting, function (v) { S.ui.greeting = v; saveUi(); renderClock(); })));
    var nm = el('input', 'field'); nm.type = 'text'; nm.maxLength = 24; nm.placeholder = 'Your name'; nm.value = S.ui.name;
    nm.addEventListener('input', function () { S.ui.name = C.cleanUi({ name: nm.value }).name; saveUi(); renderClock(); });
    body.appendChild(row('Name', nm));

    var sw = panel.querySelectorAll('.sw');
    if (keepScroll) body.scrollTop = top;
    if (thumbsDone !== S.wall.palette + '|' + S.theme.name + '|' + S.theme.tokens.accent || sw.length) setTimeout(drawThumbs, 60);
  }
  panel.addEventListener('pointermove', glow, { passive: true });
  function glow(e) { var g = e.target.closest && e.target.closest('.frost'); if (!g) return; var r = g.getBoundingClientRect(); g.style.setProperty('--mx', (e.clientX - r.left) + 'px'); g.style.setProperty('--my', (e.clientY - r.top) + 'px'); }
  document.addEventListener('pointermove', glow, { passive: true });

  /* ------------------------------------------------------------------ startup --------------------------------- */
  function applyAll(m) {
    if (m.theme) S.theme = C.cleanTheme(m.theme);
    if (m.motion) S.motion = { reduce: m.motion.reduce === true, saver: m.motion.saver === true };
    if (m.prefs) { S.ui = C.cleanUi(m.prefs.ui); S.wall = W.cleanWall(m.prefs.wall); }
    if (m.tiles) { S.tiles = C.cleanTiles(m.tiles); }
    if (typeof m.hidden === 'number') S.hidden = Math.max(0, Math.min(999, m.hidden | 0));
    if (typeof m.count === 'number') S.count = [4, 8, 12].indexOf(m.count) >= 0 ? m.count : 8;
    if (typeof m.canAdd === 'boolean') S.canAdd = m.canAdd;
    if (m.caps && typeof m.caps === 'object') { S.caps = { picture: String(m.caps.picture || S.caps.picture).slice(0, 12), video: String(m.caps.video || S.caps.video).slice(0, 12) }; }
    if (m.widgets) { S.widgets = {}; m.widgets.forEach(function (r) { var v = r && r.manifest ? M.validateManifest(r.manifest) : null; if (v && v.ok) S.widgets[v.manifest.id] = { id: v.manifest.id, custom: r.custom === true, manifest: v.manifest, approved: { hosts: (r.approved && r.approved.hosts) || [], perms: (r.approved && r.approved.perms) || [] } }; }); }
    if (m.layout && !dragging) { S.layout = G.cleanLayout(m.layout); } /* a held card is saved by its drop */
    ensureDefault();
    applyTheme(); applyWall(); renderClock(); renderTiles();
    var placed = ensureAll(S.layout.items).then(renderGrid);
    root.classList.toggle('perf', S.ui.perf || params.get('perf') === '1');
    perfArm();
    if (S.panel) buildPanel(true);
    return placed;
  }
  pushes.push(function (m) {
    if (m.push === 'state') applyAll(m);
    else if (m.push === 'stored') eachInst(function (o) { if (m.reset === true) o.inst.stored(null, null); else if (o.wid === m.wid && typeof m.key === 'string') o.inst.stored(m.key, m.value); });
    else if (m.push === 'layout') { if (!S.editing && m.layout) { S.layout = G.cleanLayout(m.layout); ensureDefault(); ensureAll(S.layout.items).then(renderGrid); } }
    else if (m.push === 'widgets') { if (m.widgets) { m.widgets.forEach(function (r) { var v = r && r.manifest ? M.validateManifest(r.manifest) : null; if (v && v.ok && !B.BUILTIN[v.manifest.id]) S.widgets[v.manifest.id] = { id: v.manifest.id, custom: r.custom === true, manifest: v.manifest, approved: { hosts: (r.approved && r.approved.hosts) || [], perms: (r.approved && r.approved.perms) || [] } }; }); } }
    else if (m.push === 'tiles') { if (m.tiles) { S.tiles = C.cleanTiles(m.tiles); } if (typeof m.hidden === 'number') S.hidden = Math.max(0, m.hidden | 0); if (typeof m.canAdd === 'boolean') S.canAdd = m.canAdd; S.note = typeof m.note === 'string' ? m.note.slice(0, 120) : ''; renderTiles(); if (S.editing) buildPanel(true); }
  });

  var started = performance.now(), told = false;
  function ready() {
    if (told) return;
    told = true;
    send({ t: 'report_ready', ms: Math.round(performance.now() - started) });
  }
  /* The page is drawn whole and at once: nothing of it shows before its settings and layout are in (ntp.css), and it
     says ready only after a frame with them was painted (the app keeps the old tab up until then). A hidden page gets
     no frames: the timer says it then. */
  function show() {
    void document.body.offsetWidth;
    root.classList.add('live');
    requestAnimationFrame(function () { requestAnimationFrame(ready); });
    setTimeout(ready, 250);
  }
  function onState(m) {
    if (S.live || !(m && m.ok)) return;
    S.live = true; applyAll(m).then(show, show);
    setTimeout(show, 600); /* a widget that is slow to install does not hold the page back */
    if (m.edit === true) setTimeout(function () { if (!S.editing) setEditing(true); }, 450);
    send({ t: 'most_visited' }).then(function (r) { if (r && r.ok) { S.tiles = C.cleanTiles(r.tiles); if (typeof r.hidden === 'number') S.hidden = r.hidden | 0; renderTiles(); } });
  }
  /* Back or Forward onto a kept page runs no script again: it says ready again. */
  window.addEventListener('pageshow', function (e) { if (e.persisted && S.live) { told = false; ready(); } });
  /* A page shown again (one made ahead of its tab, above all) says ready once more, after a frame: the app keeps the
     old tab up until then. */
  document.addEventListener('visibilitychange', function () {
    if (document.hidden || !S.live) return;
    told = false;
    requestAnimationFrame(function () { requestAnimationFrame(ready); });
    setTimeout(ready, 250);
  });
  /* A slow PC answers late: every ask stays open, the next one waits longer, and the page reports ready either way. */
  function boot(tries) {
    send({ t: 'get_state' }, 60000).then(onState);
    setTimeout(function () {
      if (S.live) return;
      if (tries < 5) boot(tries + 1);
      else { applyAll({}).then(show, show); }
    }, 400 << Math.min(tries, 3));
  }
  /* No wallpaper yet: the saved one is not known, and nothing of the page shows before it is (applyAll draws it). */
  applyTheme(); syncReasons(); renderClock(); renderTiles();
  boot(0);

  /* ----------------------------------------------------------------- measuring -------------------------------- */
  /* The page's own frame probe runs only while it is asked for (the perf overlay or a test): an idle rAF loop would keep
     the compositor drawing 60 frames a second for a still page. */
  var probe = { frames: 0, t0: performance.now(), deltas: [], last: 0, on: false };
  function probeLoop(now) {
    if (!probe.on || document.hidden) { probe.on = false; probe.last = 0; return; }
    if (probe.last) { probe.deltas.push(now - probe.last); if (probe.deltas.length > 300) probe.deltas.shift(); }
    probe.last = now; probe.frames++;
    requestAnimationFrame(probeLoop);
  }
  function probeOn() { if (!probe.on) { probe.on = true; probe.last = 0; requestAnimationFrame(probeLoop); } }
  function pageFps() { probeOn(); var d = probe.deltas; if (!d.length) return 0; var s = 0; for (var i = 0; i < d.length; i++) s += d[i]; return 1000 / (s / d.length); }
  var perfTimer = 0;
  function perfArm() { var want = root.classList.contains('perf'); if (want && !perfTimer) perfTimer = setInterval(perfTick, 500); else if (!want && perfTimer) { clearInterval(perfTimer); perfTimer = 0; } }
  function perfTick() {
    if (document.hidden) return;
    probeOn();
    var r = engine.report();
    $('perf').textContent = 'page ' + pageFps().toFixed(0) + ' fps | wall ' + S.wall.kind + ' ' + r.fps + ' fps ' + (r.p95ms || 0) + ' ms p95 | ' + r.backend + (r.paused ? ' | paused: ' + r.paused : '');
  }
  window.__ntp = { S: S, engine: engine, W: W, C: C, setWall: function (w) { S.wall = W.cleanWall(w); applyWall(); }, setEditing: setEditing, pageFps: pageFps, resetProbe: function () { probeOn(); probe.deltas = []; engine.stats.deltas = []; }, report: function () { return { page: +pageFps().toFixed(1), wall: engine.report(), kind: S.wall.kind }; } };
})();
