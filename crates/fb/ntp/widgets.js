/* Flare new tab: the widget runtime. Each widget runs in its own sandboxed frame (allow-scripts only: an opaque
 * origin, no access to this page, no network of its own). The only way out is a MessagePort this file hands it, and
 * every message on that port is checked (manifest.js) against what the person approved before anything happens. */
(function (root) {
  'use strict';
  var M = root.FBManifest || (typeof require !== 'undefined' ? require('./manifest.js') : null);

  var TOKEN_NAMES = ['ground', 'groundSolid', 'text', 'textSoft', 'dim', 'dim2', 'accent', 'accentHi', 'accentInk', 'onAccent', 'surface', 'line', 'hover', 'hoverHi', 'side', 'field', 'danger', 'violet', 'link', 'divider', 'shadowCard'];

  /* ------------------------------------------------------------------------------------ the SDK (in the frame) */
  /* This function's text is put in each widget's page. It has no access to anything of the host page. */
  function sdk() {
    'use strict';
    var port = null, seq = 0, pend = {}, queue = [], handlers = { theme: [], options: [], visible: [], stored: [] };
    var readyRes;
    var ready = new Promise(function (r) { readyRes = r; });
    var NAMES = ['ground', 'groundSolid', 'text', 'textSoft', 'dim', 'dim2', 'accent', 'accentHi', 'accentInk', 'onAccent', 'surface', 'line', 'hover', 'hoverHi', 'side', 'field', 'danger', 'violet', 'link', 'divider', 'shadowCard'];
    var origConsole = {};
    function kebab(s) { return s.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); }); }
    function send(m, p) {
      return new Promise(function (resolve, reject) {
        var id = ++seq;
        var msg = { v: 1, id: id, m: m, p: p || {} };
        pend[id] = { resolve: resolve, reject: reject };
        if (port) port.postMessage(msg); else queue.push(msg);
        setTimeout(function () { if (pend[id]) { delete pend[id]; reject(new Error(m + ' timed out')); } }, 30000);
      });
    }
    function logTo(level, args) {
      var text = Array.prototype.map.call(args, function (a) {
        if (typeof a === 'string') return a;
        try { return a instanceof Error ? (a.stack || a.message) : JSON.stringify(a); } catch (e) { return String(a); }
      }).join(' ');
      try { var msg = { v: 1, id: ++seq, m: 'log', p: { level: level, text: text.slice(0, 2000) } }; if (port) port.postMessage(msg); else queue.push(msg); } catch (e) { /* the log is a nicety */ }
    }
    ['log', 'info', 'warn', 'error'].forEach(function (lv) {
      origConsole[lv] = console[lv];
      console[lv] = function () { logTo(lv, arguments); try { origConsole[lv].apply(console, arguments); } catch (e) { /* none */ } };
    });
    window.addEventListener('error', function (e) { logTo('error', [e.message + (e.lineno ? ' (line ' + e.lineno + ')' : '')]); });
    window.addEventListener('unhandledrejection', function (e) { logTo('error', ['Unhandled: ' + (e.reason && e.reason.message ? e.reason.message : String(e.reason))]); });

    var W = { ready: ready, options: {}, theme: null, visible: true, size: { w: 0, h: 0 } };
    function applyTheme(t) {
      W.theme = t;
      var s = document.documentElement.style;
      NAMES.forEach(function (n) { s.setProperty('--t-' + kebab(n), t.tokens[n]); });
      s.colorScheme = t.dark ? 'dark' : 'light';
      document.documentElement.dataset.dark = t.dark ? '1' : '0';
      document.documentElement.dataset.theme = t.name;
    }
    window.addEventListener('message', function (e) {
      if (e.source !== window.parent) return;
      var d = e.data;
      if (!d || typeof d !== 'object') return;
      if (d.fbInit === 1 && !port && e.ports && e.ports[0]) {
        port = e.ports[0];
        port.onmessage = function (ev) {
          var m = ev.data;
          if (!m || m.v !== 1) return;
          if (m.id && pend[m.id]) {
            var f = pend[m.id]; delete pend[m.id];
            if (m.ok) f.resolve(m.r); else f.reject(new Error(m.err || 'refused'));
          } else if (m.ev === 'theme') { applyTheme(m.theme); handlers.theme.forEach(function (h) { try { h(m.theme); } catch (x) { console.error(x); } }); }
          else if (m.ev === 'options') { W.options = m.options; handlers.options.forEach(function (h) { try { h(m.options); } catch (x) { console.error(x); } }); }
          else if (m.ev === 'visible') { W.visible = !!m.visible; handlers.visible.forEach(function (h) { try { h(W.visible); } catch (x) { console.error(x); } }); }
          else if (m.ev === 'size') { W.size = m.size; }
          else if (m.ev === 'stored') { handlers.stored.slice().forEach(function (h) { if (m.key === null || h.key === m.key) try { h.fn(); } catch (x) { console.error(x); } }); }
        };
        W.options = d.options || {}; W.size = d.size || W.size; W.visible = d.visible !== false; W.id = d.wid;
        applyTheme(d.theme);
        queue.splice(0).forEach(function (m) { port.postMessage(m); });
        readyRes(W);
        send('ready');
      }
    });

    W.onTheme = function (fn) { handlers.theme.push(fn); if (W.theme) fn(W.theme); };
    W.onOptions = function (fn) { handlers.options.push(fn); };
    W.onVisible = function (fn) { handlers.visible.push(fn); };
    W.getOptions = function () { return ready.then(function () { return W.options; }); };
    W.getLocation = function () { return send('location.get'); };
    /* Any text as a storage key: letters, digits and _ . : - stay, the rest is written as its code, and a long one is
       cut. A changed one ends with a sum of the whole text, so two of them do not meet. */
    W.storageKey = function (s) {
      s = String(s);
      if (/^[A-Za-z0-9_.:-]{1,64}$/.test(s)) return s;
      var h = 5381, out = '';
      for (var i = 0; i < s.length; i++) { h = (h * 33 ^ s.charCodeAt(i)) >>> 0; out += /[A-Za-z0-9_.:-]/.test(s[i]) ? s[i] : '_' + s.charCodeAt(i).toString(16); }
      return out.slice(0, 54) + '-' + h.toString(36);
    };
    W.storage = {
      /* fn runs when another open page (or the settings) changed what is kept under the key. */
      onChange: function (key, fn) { handlers.stored.push({ key: key, fn: fn }); },
      get: function (key, fallback) { return send('storage.get', { key: key }).then(function (r) { if (r == null || r.value == null) return fallback; try { return JSON.parse(r.value); } catch (e) { return fallback; } }); },
      set: function (key, value) { var s = JSON.stringify(value); return send('storage.set', { key: key, value: s === undefined ? 'null' : s }); },
      remove: function (key) { return send('storage.remove', { key: key }); },
      keys: function () { return send('storage.keys').then(function (r) { return r.keys; }); }
    };
    W.fetch = function (url, opts) {
      var p = { url: url };
      if (opts && opts.body !== undefined) p.body = typeof opts.body === 'string' ? opts.body : JSON.stringify(opts.body);
      return send('fetch', p).then(function (r) {
        return { ok: true, status: r.status, contentType: r.ctype, text: r.text, json: function () { return JSON.parse(r.text); } };
      });
    };
    /* A picture from an approved host, as a data: address you can put in an <img>. */
    W.fetchImage = function (url) { return send('fetch.image', { url: url }).then(function (r) { return r.dataUrl; }); };
    W.searchPlace = function (q) { return send('place.search', { q: q }).then(function (r) { return r.places || []; }); };
    W.data = {
      topSites: function () { return send('data.top_sites').then(function (r) { return r.tiles || []; }); },
      bookmarks: function () { return send('data.bookmarks').then(function (r) { return r.items || []; }); },
      downloads: function () { return send('data.downloads').then(function (r) { return r.items || []; }); },
      shopSearches: function () { return send('data.shop_searches'); },
      system: function () { return send('data.system'); }
    };
    W.price = { read: function (url, o) { return send('price.read', { url: url, selector: o && o.selector, force: !!(o && o.force) }); } };
    W.feed = { read: function (url) { return send('feed.read', { url: url }); } };
    W.toast = function (text) { return send('toast', { text: String(text).slice(0, 140) }); };
    /* Runs loader; on success keeps the answer, on failure gives the last kept one (stale: true). Needs storage. */
    W.cached = function (key, loader) {
      var k = W.storageKey('cache.' + key);
      return Promise.resolve().then(loader).then(function (data) {
        var at = Date.now();
        W.storage.set(k, { t: at, d: data }).catch(function () { /* no storage: no cache */ });
        return { data: data, stale: false, at: at };
      }, function (err) {
        return W.storage.get(k, null).then(function (c) {
          if (c && c.d !== undefined) return { data: c.d, stale: true, at: c.t, error: err };
          throw err;
        }, function () { throw err; });
      });
    };
    /* Small helpers every shipped widget uses: loading, empty, error and offline states, a sparkline, times. */
    var ICONS = {
      cloud: '<path d="M7 18a4 4 0 01-.4-8A5.5 5.5 0 0117 8.5 4.6 4.6 0 0117 18z"/>',
      warn: '<path d="M12 4l9 16H3z"/><path d="M12 10v4M12 17v.5"/>',
      off: '<path d="M3 3l18 18M8.5 8.6A7 7 0 005 13.5M2 9a15 15 0 015-3.5M12 19.5h.01M9 16.2a4.5 4.5 0 016 0"/>',
      plus: '<path d="M12 5v14M5 12h14"/>',
      list: '<path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01"/>',
      link: '<path d="M10 14a4 4 0 005.7 0l3-3a4 4 0 00-5.7-5.7l-1 1M14 10a4 4 0 00-5.7 0l-3 3A4 4 0 0011 18.7l1-1"/>',
      search: '<circle cx="10.5" cy="10.5" r="6"/><path d="M15 15l5 5"/>',
      star: '<path d="M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1-5.4-2.9-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z"/>',
      down: '<path d="M12 4v11M7 11l5 5 5-5M5 20h14"/>',
      tag: '<path d="M3 12V4h8l10 10-8 8z"/><circle cx="7.5" cy="8.5" r="1.2"/>'
    };
    W.ui = {
      icon: function (name, size) { return '<svg class="w-ic" width="' + (size || 22) + '" height="' + (size || 22) + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + (ICONS[name] || ICONS.cloud) + '</svg>'; },
      /* kind: empty | error | offline | loading */
      state: function (el, kind, title, hint, action) {
        el.innerHTML = '';
        var box = document.createElement('div'); box.className = 'w-state w-fade ' + kind;
        if (kind === 'loading') {
          box.innerHTML = '<div class="w-skel" style="width:46%"></div><div class="w-skel" style="width:78%"></div><div class="w-skel" style="width:62%"></div>';
        } else {
          var ic = document.createElement('div'); ic.className = 'w-state-ic'; ic.innerHTML = W.ui.icon(kind === 'error' ? 'warn' : kind === 'offline' ? 'off' : 'cloud', 26);
          var t = document.createElement('b'); t.textContent = title || '';
          var h = document.createElement('span'); h.textContent = hint || '';
          box.appendChild(ic); box.appendChild(t); if (hint) box.appendChild(h);
          if (action) { var b = document.createElement('button'); b.className = 'w-btn ghost'; b.textContent = action.label; b.addEventListener('click', action.run); box.appendChild(b); }
        }
        el.appendChild(box);
      },
      ago: function (ms) {
        var s = Math.max(0, Math.round((Date.now() - ms) / 1000));
        if (s < 60) return 'just now';
        if (s < 3600) return Math.round(s / 60) + ' min ago';
        if (s < 86400) return Math.round(s / 3600) + ' h ago';
        return Math.round(s / 86400) + ' d ago';
      },
      /* A line for the foot of a widget showing old data: "Offline - showing data from 14:05" */
      stale: function (at) { return 'Offline: showing data from ' + new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }); },
      /* values -> svg path text for a sparkline in a w x h box; returns {line, area, last:{x,y}} */
      spark: function (vals, w, h, pad) {
        pad = pad == null ? 3 : pad;
        if (!vals || vals.length < 2) return null;
        var lo = Math.min.apply(null, vals), hi = Math.max.apply(null, vals), span = hi - lo || 1;
        var pts = vals.map(function (v, i) { return [pad + i / (vals.length - 1) * (w - 2 * pad), pad + (1 - (v - lo) / span) * (h - 2 * pad)]; });
        var line = pts.map(function (p, i) { return (i ? 'L' : 'M') + p[0].toFixed(1) + ' ' + p[1].toFixed(1); }).join('');
        return { line: line, area: line + 'L' + pts[pts.length - 1][0].toFixed(1) + ' ' + h + 'L' + pts[0][0].toFixed(1) + ' ' + h + 'Z', last: { x: pts[pts.length - 1][0], y: pts[pts.length - 1][1] } };
      },
      host: function (u) { try { return new URL(u).hostname.replace(/^www\./, ''); } catch (e) { return ''; } },
      el: function (tag, cls, text) { var e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }
    };
    W.openUrl = function (url) { return send('open_url', { url: url }); };
    W.resize = function (px) { return send('resize', { h: px }); };
    /* Runs fn now and then every `ms` while the widget is on screen; stops while it is hidden. */
    W.every = function (ms, fn) {
      var t = 0;
      function run() { try { var r = fn(); if (r && r.catch) r.catch(function (e) { console.error(e && e.message ? e.message : e); }); } catch (e) { console.error(e && e.message ? e.message : e); } }
      function arm() { clearInterval(t); if (W.visible) { t = setInterval(run, Math.max(1000, ms)); } }
      ready.then(function () { if (W.visible) run(); arm(); });
      handlers.visible.push(function (v) { if (v) { run(); } arm(); });
    };
    window.widget = W;
  }

  /* ----------------------------------------------------------------------------------------- the frame's page */
  var FRAME_CSP = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; frame-src 'none'; object-src 'none'; form-action 'none'; base-uri 'none'";

  var BASE_CSS = [
    ':root{--font:"Segoe UI Variable Text","Segoe UI Variable","Segoe UI",system-ui,sans-serif;--font-display:"Segoe UI Variable Display","Segoe UI Variable","Segoe UI",system-ui,sans-serif;--spring:linear(0,.084,.266,.471,.657,.805,.911,.979,1.017,1.035,1.038,1.034,1.027,1.019,1.012,1.007,1.003,1.001,.999,.999,.999,.999,.999,.999,1)}',
    '*{box-sizing:border-box}',
    'html,body{margin:0;background:transparent;color:var(--t-text,#dedacf);font:400 14px/1.4 var(--font);-webkit-font-smoothing:antialiased;overflow:hidden}',
    'body{padding:16px;height:100vh;user-select:none}',
    'a{color:var(--t-accent-ink,#f6a25b);text-decoration:none;cursor:pointer}a:hover{text-decoration:underline}',
    'button{font:inherit;color:inherit}',
    'body{--t-dim:color-mix(in srgb,var(--t-text,#dedacf) 74%,var(--t-ground-solid,#171717))}::placeholder{color:var(--t-dim);opacity:.85}',
    'input,textarea,select{font:inherit;color:var(--t-text,#dedacf);background:var(--t-field,rgba(255,255,255,.06));border:1px solid var(--t-line,rgba(255,255,255,.1));border-radius:10px;padding:7px 10px;outline:0;user-select:text}',
    'input:focus,textarea:focus,select:focus{border-color:var(--t-accent,#fe8f34)}',
    'button.w-btn,.w-btn{height:32px;padding:0 14px;border-radius:16px;border:0;background:var(--t-accent,#fe8f34);color:var(--t-on-accent,#1d1306);font-weight:600;cursor:pointer;transition:transform .5s var(--spring)}',
    '.w-btn:hover{transform:scale(1.05)}.w-btn:active{transform:scale(.96)}',
    '.w-btn.ghost{background:var(--t-hover,rgba(255,255,255,.08));color:var(--t-text,#dedacf)}',
    '.w-title{font:600 11px var(--font);letter-spacing:.1em;text-transform:uppercase;color:var(--t-dim,#929089);margin:0 0 8px}',
    '.w-big{font:300 44px/1 var(--font-display);letter-spacing:-.02em}',
    '.w-dim{color:var(--t-dim,#929089)}.w-soft{color:var(--t-text-soft,#c2bfb5)}',
    '.w-row{display:flex;align-items:center;gap:10px}.w-col{display:flex;flex-direction:column;gap:6px}.w-grow{flex:1;min-width:0}',
    '.w-chip{display:inline-flex;align-items:center;height:22px;padding:0 9px;border-radius:11px;background:var(--t-hover,rgba(255,255,255,.08));font-size:12px}',
    '.w-list{list-style:none;margin:0;padding:0}.w-list li{padding:7px 0;border-top:1px solid var(--t-divider,rgba(255,255,255,.07))}.w-list li:first-child{border-top:0}',
    '.w-scroll{overflow:auto;scrollbar-width:thin;scrollbar-color:var(--t-hover-hi,rgba(255,255,255,.2)) transparent}',
    '.w-ell{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}',
    '.w-fade{animation:wf .6s var(--spring) both}@keyframes wf{from{opacity:0;transform:translateY(8px)}to{opacity:1;transform:none}}',
    '.w-state{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:6px;text-align:center;padding:10px}.w-state b{font:600 15px var(--font-display)}.w-state span{font-size:12px;color:var(--t-dim,#929089);max-width:30ch}.w-state-ic{width:46px;height:46px;border-radius:15px;display:grid;place-items:center;color:var(--t-accent-ink,#f6a25b);background:var(--t-hover,rgba(255,255,255,.08));margin-bottom:4px}.w-state.error .w-state-ic{color:var(--t-danger,#f0a39a)}',
    '.w-state.loading{align-items:stretch;justify-content:flex-start;gap:10px;padding:2px 0}',
    '.w-skel{height:14px;border-radius:7px;background:linear-gradient(100deg,var(--t-hover,rgba(255,255,255,.07)) 30%,var(--t-hover-hi,rgba(255,255,255,.16)) 50%,var(--t-hover,rgba(255,255,255,.07)) 70%) 0 0/300% 100%;animation:wsk 1.4s linear infinite}@keyframes wsk{to{background-position:-300% 0}}',
    '.w-ic{flex:none}.w-foot{font-size:11px;color:var(--t-dim,#929089);margin-top:auto;padding-top:6px;display:flex;justify-content:space-between;gap:8px}.w-foot a{color:inherit;opacity:.85}',
    '.w-pill{display:inline-flex;align-items:center;gap:4px;height:20px;padding:0 8px;border-radius:10px;font-size:11px;font-weight:600;background:var(--t-hover,rgba(255,255,255,.08))}',
    '.w-up{color:color-mix(in srgb,#ff6a55 72%,var(--t-text,#222))}.w-down{color:color-mix(in srgb,#2fbf7f 72%,var(--t-text,#222))}',
    '@media (prefers-reduced-motion:reduce){.w-fade,.w-skel{animation:none!important}}'
  ].join('\n');

  function kebab(s) { return s.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); }); }
  function themeVars(theme) {
    return TOKEN_NAMES.map(function (n) { return '--t-' + kebab(n) + ':' + (theme.tokens && theme.tokens[n] ? theme.tokens[n] : 'inherit'); }).join(';');
  }
  /* A colour token only: the host cleans them, and this is the second look at the same text. */
  function safeVars(theme) {
    var COLOR = /^(#[0-9a-f]{3,8}|rgba?\([0-9 ,.%\/]+\))$/i;
    var nm = theme && typeof theme.name === 'string' ? theme.name : '';
    var t = { name: /^[a-z]+$/.test(nm) ? nm : 'dark', dark: !theme || theme.dark !== false, tokens: {} };
    TOKEN_NAMES.forEach(function (n) { var v = theme && theme.tokens && theme.tokens[n]; if (typeof v === 'string' && COLOR.test(v.trim())) t.tokens[n] = v.trim(); });
    return t;
  }
  function escAttr(s) { return String(s).replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;'); }

  /* The text of a widget's page. The widget's own HTML comes after our policy and our styles; its script after ours. */
  function buildSrcdoc(html, js, theme) {
    var t = safeVars(theme);
    return '<!doctype html><html lang="en" data-dark="' + (t.dark ? '1' : '0') + '" style="color-scheme:' + (t.dark ? 'dark' : 'light') + ';' + themeVars(t) + '"><head><meta charset="utf-8">' +
      '<meta http-equiv="Content-Security-Policy" content="' + escAttr(FRAME_CSP) + '">' +
      '<meta name="viewport" content="width=device-width, initial-scale=1"><style>' + BASE_CSS + '</style></head><body>' +
      String(html || '') +
      '<script>(' + sdk.toString() + ')();<\/script>' +
      '<script>' + String(js || '').replace(/<\/script/gi, '<\\/script') + '\n<\/script></body></html>';
  }

  /* ------------------------------------------------------------------------------------ an instance (the host) */
  /* deps: { fetch: (wid, url) => Promise<{status, ctype, text}>, storageLoad: (wid) => Promise<{key: text}>, storageSet: (wid, k, v),
   *   storageDel(wid, k), openUrl(url), resized(px), log(entry), place() -> {name, lat, lon}|null } */
  function Instance(o) {
    var self = this;
    this.rec = o.rec;
    this.wid = o.rec.id;
    this.deps = o.deps;
    this.options = o.options || {};
    this.theme = o.theme;
    this.visible = true;
    this.logs = [];
    this.errors = 0;
    this.perms = (o.rec.approved && o.rec.approved.perms) || [];
    this.hosts = (o.rec.approved && o.rec.approved.hosts) || [];
    this.bucket = new M.Bucket(60, 120);
    this.fetchBucket = new M.Bucket(0.5, 6);
    this.openBucket = new M.Bucket(0.3, 2);
    this.dataBucket = new M.Bucket(1, 6);
    this.priceBucket = new M.Bucket(0.2, 4);
    this.feedBucket = new M.Bucket(0.3, 4);
    this.placeBucket = new M.Bucket(0.5, 3);
    this.toastBucket = new M.Bucket(0.1, 2);
    this.store = null;
    this.dead = false;
    this.size = { w: 0, h: 0 };
    var f = document.createElement('iframe');
    f.className = 'wframe';
    // The sandbox is set before the frame has a document: scripts yes, same origin no (an opaque origin), nothing else.
    f.setAttribute('sandbox', 'allow-scripts');
    f.setAttribute('referrerpolicy', 'no-referrer');
    f.setAttribute('allow', '');
    f.setAttribute('title', o.rec.manifest.name);
    f.srcdoc = buildSrcdoc(o.rec.html, o.rec.js, o.theme);
    this.frame = f;
    this.chan = new MessageChannel();
    this.port = this.chan.port1;
    this.port.onmessage = function (e) { self.onCall(e.data); };
    f.addEventListener('load', function () { self.hello(); }, { once: true });
  }
  Instance.prototype.hello = function () {
    if (this.dead || !this.frame.contentWindow) return;
    var init = { fbInit: 1, wid: this.wid, theme: safeVars(this.theme), options: this.options, visible: this.visible, size: this.size };
    this.frame.contentWindow.postMessage(init, '*', [this.chan.port2]);
  };
  Instance.prototype.reply = function (id, ok, r, err) {
    if (this.dead) return;
    var m = { v: 1, id: id, ok: ok };
    if (ok) m.r = r; else m.err = String(err || 'refused').slice(0, 300);
    try { this.port.postMessage(m); } catch (e) { /* a closed port */ }
  };
  Instance.prototype.push = function (ev, body) {
    if (this.dead) return;
    var m = { v: 1, ev: ev };
    for (var k in body) m[k] = body[k];
    try { this.port.postMessage(m); } catch (e) { /* closed */ }
  };
  Instance.prototype.note = function (level, text) {
    var e = { wid: this.wid, level: level, text: String(text).slice(0, 2000), t: Date.now() };
    if (level === 'error') this.errors++;
    this.logs.push(e); if (this.logs.length > 200) this.logs.shift();
    if (this.deps.log) this.deps.log(e);
  };
  Instance.prototype.ensureStore = function () {
    var self = this;
    if (!this.store) this.store = this.deps.storageLoad(this.wid).then(function (d) { self.cache = d && typeof d === 'object' ? d : {}; return self.cache; }, function () { self.cache = {}; return self.cache; });
    return this.store;
  };
  Instance.prototype.onCall = function (data) {
    if (this.dead) return;
    var self = this;
    if (!this.bucket.take(performance.now())) { var tn = performance.now(); if (!this.warnAt || tn - this.warnAt > 2000) { this.warnAt = tn; this.note('warn', 'Too many calls: slow down.'); } return; }
    var v = M.validateCall(data, { perms: this.perms, hosts: this.hosts });
    if (!v.ok) { if (v.id) this.reply(v.id, false, null, v.err); if (this.logs.length < 150) this.note('warn', 'Refused: ' + v.err); return; }
    var id = v.id, p = v.p;
    switch (v.m) {
      case 'ready': this.reply(id, true, {}); break;
      case 'options.get': this.reply(id, true, { options: this.options }); break;
      case 'location.get': this.reply(id, true, this.deps.place ? this.deps.place() : null); break;
      case 'log': this.note(p.level, p.text); this.reply(id, true, {}); break;
      case 'resize': this.deps.resized(p.h); this.reply(id, true, {}); break;
      case 'open_url':
        if (document.activeElement !== this.frame) { this.reply(id, false, null, 'click inside the widget first'); break; }
        if (!this.openBucket.take(performance.now())) { this.reply(id, false, null, 'too many links opened'); break; }
        this.deps.openUrl(p.url); this.reply(id, true, {}); break;
      case 'storage.get': this.ensureStore().then(function (c) { self.reply(id, true, { value: Object.prototype.hasOwnProperty.call(c, p.key) ? c[p.key] : null }); }); break;
      case 'storage.keys': this.ensureStore().then(function (c) { self.reply(id, true, { keys: Object.keys(c).slice(0, 200) }); }); break;
      case 'storage.set': 
        this.ensureStore().then(function (c) {
          var had = Object.prototype.hasOwnProperty.call(c, p.key), old = c[p.key];
          c[p.key] = p.value;
          return Promise.resolve(self.deps.storageSet(self.wid, p.key, p.value)).then(function () { self.reply(id, true, {}); }, function (e) {
            if (c[p.key] === p.value) { if (had) c[p.key] = old; else delete c[p.key]; }
            self.reply(id, false, null, e && e.message ? e.message : 'it could not be saved');
          });
        }); break;
      case 'storage.remove': this.ensureStore().then(function (c) { delete c[p.key]; self.deps.storageDel(self.wid, p.key); self.reply(id, true, {}); }); break;
      case 'fetch':
        if (!this.fetchBucket.take(performance.now())) { this.reply(id, false, null, 'too many requests: wait a little'); break; }
        this.deps.fetch(this.wid, p.url, p.body).then(function (r) { self.reply(id, true, { status: r.status, ctype: r.ctype, text: r.text }); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'the request failed'); });
        break;
      case 'fetch.image':
        if (!this.fetchBucket.take(performance.now())) { this.reply(id, false, null, 'too many requests: wait a little'); break; }
        this.deps.image(this.wid, p.url).then(function (r) { self.reply(id, true, { dataUrl: r }); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'the picture failed'); });
        break;
      case 'place.search':
        if (!this.placeBucket.take(performance.now())) { this.reply(id, false, null, 'too many searches: wait a little'); break; }
        this.deps.placeSearch(this.wid, p.q).then(function (r) { self.reply(id, true, { places: r }); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'the search failed'); });
        break;
      case 'data.top_sites': case 'data.bookmarks': case 'data.downloads': case 'data.shop_searches': case 'data.system':
        if (!this.dataBucket.take(performance.now())) { this.reply(id, false, null, 'too many requests: wait a little'); break; }
        this.deps.data(this.wid, v.m.slice(5)).then(function (r) { self.reply(id, true, r); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'no data'); });
        break;
      case 'price.read':
        if (!this.priceBucket.take(performance.now())) { this.reply(id, false, null, 'too many price reads: wait a little'); break; }
        this.deps.priceRead(this.wid, p).then(function (r) { self.reply(id, true, r); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'the price could not be read'); });
        break;
      case 'feed.read':
        if (!this.feedBucket.take(performance.now())) { this.reply(id, false, null, 'too many feed reads: wait a little'); break; }
        this.deps.feedRead(this.wid, p.url).then(function (r) { self.reply(id, true, r); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'the feed could not be read'); });
        break;
      case 'toast':
        if (!this.toastBucket.take(performance.now())) { this.reply(id, false, null, 'too many notices'); break; }
        if (this.deps.toast) this.deps.toast(this.rec.manifest.name, p.text);
        this.reply(id, true, {}); break;
      default: this.reply(id, false, null, 'unknown method');
    }
  };
  /* Another page changed what this widget keeps (value null: it is gone; key null: all of it is). */
  Instance.prototype.stored = function (key, value) {
    var self = this;
    if (!this.store) return; /* never read yet: the first read gets it */
    this.store.then(function (c) {
      if (key === null) Object.keys(c).forEach(function (k) { delete c[k]; });
      else if (typeof value === 'string') c[key] = value; else delete c[key];
      self.push('stored', { key: key });
    });
  };
  Instance.prototype.setTheme = function (t) { this.theme = t; this.push('theme', { theme: safeVars(t) }); };
  Instance.prototype.setOptions = function (o) { this.options = o; this.push('options', { options: o }); };
  Instance.prototype.setVisible = function (v) { if (this.visible === v) return; this.visible = v; this.push('visible', { visible: v }); };
  Instance.prototype.setSize = function (w, h) { this.size = { w: w, h: h }; this.push('size', { size: this.size }); };
  Instance.prototype.destroy = function () {
    this.dead = true;
    try { this.port.close(); } catch (e) { /* none */ }
    if (this.frame.parentNode) this.frame.parentNode.removeChild(this.frame);
    this.frame.srcdoc = '';
  };

  var api = { sdk: sdk, buildSrcdoc: buildSrcdoc, safeVars: safeVars, FRAME_CSP: FRAME_CSP, BASE_CSS: BASE_CSS, TOKEN_NAMES: TOKEN_NAMES, Instance: Instance };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.FBWidgets = api;
})(typeof window !== 'undefined' ? window : globalThis);
