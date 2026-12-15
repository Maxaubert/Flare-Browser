/* Flare new tab page. Talks to the app only through the bus below (#fb-tx and #fb-rx); the app's script in an
 * isolated world of this page relays it. Everything it gets back is cleaned before use (core.js, walls.js). */
(function () {
  'use strict';
  var C = window.FBCore, W = window.FBWalls;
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
    tiles: [], hidden: 0, count: 8, canAdd: true, caps: { picture: '24 MB', video: '200 MB' }, live: false, editing: false, note: ''
  };
  var params = new URLSearchParams(location.search);

  function kebab(s) { return s.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); }); }
  function applyTheme() {
    var t = S.theme;
    C.TOKEN_NAMES.forEach(function (n) { root.style.setProperty('--t-' + kebab(n), t.tokens[n]); });
    root.style.setProperty('--t-shadow', t.dark ? 'rgba(0,0,0,.55)' : 'rgba(40,30,20,.28)');
    root.dataset.theme = t.name;
    root.dataset.dark = t.dark ? '1' : '0';
    root.style.colorScheme = t.dark ? 'dark' : 'light';
  }

  function calm() {
    var mq = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    return !!(S.motion.reduce || S.motion.saver || mq || params.get('calm') === '1');
  }

  /* ----------------------------------------------------------------- wallpaper -------------------------------- */
  var canvas = $('wc'), layers = { plain: $('wplain'), soft: $('wsoft'), theme: $('wtheme'), img: $('wimg'), vid: $('wvid'), cv: canvas };
  var scrim = $('wscrim'), vid = layers.vid, img = layers.img;
  var engine = new W.Engine(canvas, { onLost: function () { /* a lost context leaves the last frame; the page keeps working */ } });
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
      var a = W.parseColor(t.tokens.accent) || [.99, .56, .2];
      var deep = [a[0] * .1 + .02, a[1] * .1 + .02, a[2] * .1 + .03];
      c = [deep, [deep[0] + a[0] * .38, deep[1] + a[1] * .38, deep[2] + a[2] * .38], a, [Math.min(1, a[0] * .5 + .5), Math.min(1, a[1] * .5 + .5), Math.min(1, a[2] * .5 + .5)]];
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
      try {
        var cv = document.createElement('canvas'); cv.width = 480; cv.height = 270;
        cv.getContext('2d').drawImage(vid, 0, 0, 480, 270);
        var url = cv.toDataURL('image/jpeg', 0.55);
        if (url.length < 120000) { S.wall.poster = url; saveWall(); }
      } catch (e) { /* a poster is a nicety */ }
    }, 400);
  }

  var saveTimer = 0;
  function saveWall() {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(function () { send({ t: 'set_pref', k: 'wall', v: S.wall }); }, 250);
  }
  function saveUi() {
    clearTimeout(saveUi.t);
    saveUi.t = setTimeout(function () { send({ t: 'set_pref', k: 'ui', v: S.ui }); }, 250);
  }

  document.addEventListener('visibilitychange', syncReasons);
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
    var b = el('div', 'tile glass'); b.tabIndex = 0; b.setAttribute('role', 'link');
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
    return b;
  }
  function addTileEl() {
    var b = el('div', 'tile glass add'); b.tabIndex = 0; b.setAttribute('role', 'button'); b.setAttribute('aria-label', 'Add a site');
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
    tilesEl.textContent = '';
    S.tiles.forEach(function (t, i) { tilesEl.appendChild(tileEl(t, i)); });
    if (S.canAdd) tilesEl.appendChild(addTileEl());
    $('tilesNote').textContent = S.note || '';
  }
  function removeTile(b) {
    var url = b.dataset.url, kind = Number(b.dataset.kind);
    b.animate([{ opacity: 1, transform: 'scale(1)' }, { opacity: 0, transform: 'scale(.7)' }], { duration: 220, easing: 'ease-in', fill: 'forwards' }).onfinish = function () { b.remove(); };
    S.tiles = S.tiles.filter(function (t) { return t.url !== url; });
    send({ t: 'set_pref', k: 'tile_op', v: { op: 'hide', url: url, kind: kind } });
  }

  /* drag to reorder (edit mode): the tile follows the pointer, the others slide aside with a spring */
  var drag = null;
  function realTiles() { return Array.prototype.filter.call(tilesEl.children, function (c) { return !c.classList.contains('add'); }); }
  function tileDown(e, b) {
    if (!S.editing || e.button !== 0 || b.classList.contains('add') || e.target.closest('.x')) return;
    drag = { b: b, px: e.clientX, py: e.clientY, started: false, offL: b.offsetLeft, offT: b.offsetTop, from: realTiles().indexOf(b), id: e.pointerId };
    window.addEventListener('pointermove', tileMove); window.addEventListener('pointerup', tileUp); window.addEventListener('pointercancel', tileUp);
  }
  function tileMove(e) {
    var d = drag; if (!d || e.pointerId !== d.id) return;
    var dx = e.clientX - d.px, dy = e.clientY - d.py;
    if (!d.started) {
      if (dx * dx + dy * dy < 25) return;
      d.started = true; d.b.classList.add('dragging'); d.b.dataset.moved = '1';
      try { d.b.setPointerCapture(e.pointerId); } catch (x) {}
    }
    var follow = function () { var sc = d.b.getBoundingClientRect().width / (d.b.offsetWidth || 1) || 1; d.sc = sc; d.tx = dx / sc - (d.b.offsetLeft - d.offL); d.ty = dy / sc - (d.b.offsetTop - d.offT); d.b.style.translate = d.tx + 'px ' + d.ty + 'px'; };
    follow();
    var tiles = realTiles();
    var rects = tiles.map(function (t) {
      var r = t.getBoundingClientRect();
      return t === d.b ? { x: r.left - d.tx * d.sc, y: r.top - d.ty * d.sc, w: r.width, h: r.height } : { x: r.left, y: r.top, w: r.width, h: r.height };
    });
    var slot = C.nearestSlot(rects, e.clientX, e.clientY);
    var cur = tiles.indexOf(d.b);
    if (slot >= 0 && slot !== cur) {
      var before = tiles.map(function (t) { return t.getBoundingClientRect(); });
      var ref = tiles[slot];
      if (slot > cur) tilesEl.insertBefore(d.b, ref.nextSibling); else tilesEl.insertBefore(d.b, ref);
      var after = realTiles();
      after.forEach(function (t) {
        if (t === d.b) return;
        var o = before[tiles.indexOf(t)], n = t.getBoundingClientRect();
        var ddx = o.left - n.left, ddy = o.top - n.top;
        if (ddx || ddy) t.animate([{ transform: 'translate(' + ddx + 'px,' + ddy + 'px)' }, { transform: 'none' }], { duration: 420, easing: SPRING });
      });
      follow();
    }
  }
  function tileUp() {
    var d = drag; drag = null;
    window.removeEventListener('pointermove', tileMove); window.removeEventListener('pointerup', tileUp); window.removeEventListener('pointercancel', tileUp);
    if (!d || !d.started) return;
    var b = d.b;
    var tr = (b.style.translate || '0px 0px').split(' ');
    b.classList.remove('dragging');
    var a = b.animate([{ translate: tr.join(' ') }, { translate: '0px 0px' }], { duration: 420, easing: SPRING });
    a.onfinish = function () { b.style.translate = ''; };
    b.style.translate = '0px 0px';
    var to = realTiles().indexOf(b);
    if (to !== d.from) {
      S.tiles = C.reorder(S.tiles, d.from, to);
      send({ t: 'set_pref', k: 'tile_op', v: { op: 'reorder', from: d.from, to: to } });
    }
    setTimeout(function () { b.dataset.moved = ''; }, 50);
  }

  /* ------------------------------------------------------------- edit panel ---------------------------------- */
  var panel = $('panel');
  var thumbsDone = '';
  function setEditing(on) {
    S.editing = !!on;
    root.classList.toggle('editing', S.editing);
    $('editBtn').setAttribute('aria-pressed', S.editing ? 'true' : 'false');
    if (S.editing) { buildPanel(); }
  }
  $('editBtn').addEventListener('click', function () { setEditing(!S.editing); });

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
    else if (k.id === 'soft') { var s = el('i'); s.style.background = 'radial-gradient(80% 70% at 78% 12%, color-mix(in srgb, var(--t-accent) 40%, transparent), transparent 62%), radial-gradient(70% 60% at 12% 92%, color-mix(in srgb, var(--t-violet, #7a5cff) 30%, transparent), transparent 64%), var(--t-ground-solid)'; b.appendChild(s); }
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
    var hd = el('div', 'hd'); hd.appendChild(el('h2', null, 'Customize'));
    var done = el('button', 'done', 'Done'); done.type = 'button'; done.addEventListener('click', function () { setEditing(false); }); hd.appendChild(done);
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
  function glow(e) { var g = e.target.closest && e.target.closest('.glass'); if (!g) return; var r = g.getBoundingClientRect(); g.style.setProperty('--mx', (e.clientX - r.left) + 'px'); g.style.setProperty('--my', (e.clientY - r.top) + 'px'); }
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
    applyTheme(); applyWall(); renderClock(); renderTiles();
    root.classList.toggle('perf', S.ui.perf || params.get('perf') === '1');
    if (S.editing) buildPanel(true);
  }
  pushes.push(function (m) {
    if (m.push === 'state') applyAll(m);
    else if (m.push === 'tiles') { if (m.tiles) { S.tiles = C.cleanTiles(m.tiles); } if (typeof m.hidden === 'number') S.hidden = Math.max(0, m.hidden | 0); if (typeof m.canAdd === 'boolean') S.canAdd = m.canAdd; S.note = typeof m.note === 'string' ? m.note.slice(0, 120) : ''; renderTiles(); if (S.editing) buildPanel(true); }
  });

  var started = performance.now();
  function boot(tries) {
    send({ t: 'get_state' }, 400).then(function (m) {
      if (m && m.ok) {
        S.live = true; applyAll(m);
        send({ t: 'report_ready', ms: Math.round(performance.now() - started) });
        send({ t: 'most_visited' }).then(function (r) { if (r && r.ok) { S.tiles = C.cleanTiles(r.tiles); if (typeof r.hidden === 'number') S.hidden = r.hidden | 0; renderTiles(); } });
      } else if (tries < 12) { boot(tries + 1); }
      else { applyAll({}); }
    });
  }
  applyTheme(); applyWall(); renderClock(); renderTiles();
  boot(0);

  /* ----------------------------------------------------------------- measuring -------------------------------- */
  var probe = { frames: 0, t0: performance.now(), deltas: [], last: 0 };
  (function loop(now) {
    if (probe.last) { probe.deltas.push(now - probe.last); if (probe.deltas.length > 300) probe.deltas.shift(); }
    probe.last = now; probe.frames++;
    requestAnimationFrame(loop);
  })(performance.now());
  function pageFps() { var d = probe.deltas; if (!d.length) return 0; var s = 0; for (var i = 0; i < d.length; i++) s += d[i]; return 1000 / (s / d.length); }
  setInterval(function () {
    if (!root.classList.contains('perf')) return;
    var r = engine.report();
    $('perf').textContent = 'page ' + pageFps().toFixed(0) + ' fps | wall ' + S.wall.kind + ' ' + r.fps + ' fps ' + (r.p95ms || 0) + ' ms p95 | ' + r.backend + (r.paused ? ' | paused: ' + r.paused : '');
  }, 500);
  window.__ntp = { S: S, engine: engine, W: W, C: C, setWall: function (w) { S.wall = W.cleanWall(w); applyWall(); }, setEditing: setEditing, pageFps: pageFps, resetProbe: function () { probe.deltas = []; engine.stats.deltas = []; }, report: function () { return { page: +pageFps().toFixed(1), wall: engine.report(), kind: S.wall.kind }; } };
})();
