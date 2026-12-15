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
    var port = null, seq = 0, pend = {}, queue = [], handlers = { theme: [], options: [], visible: [] };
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
    W.storage = {
      get: function (key, fallback) { return send('storage.get', { key: key }).then(function (r) { if (r == null || r.value == null) return fallback; try { return JSON.parse(r.value); } catch (e) { return fallback; } }); },
      set: function (key, value) { var s = JSON.stringify(value); return send('storage.set', { key: key, value: s === undefined ? 'null' : s }); },
      remove: function (key) { return send('storage.remove', { key: key }); },
      keys: function () { return send('storage.keys').then(function (r) { return r.keys; }); }
    };
    W.fetch = function (url, opts) {
      return send('fetch', { url: url }).then(function (r) {
        return { ok: true, status: r.status, contentType: r.ctype, text: r.text, json: function () { return JSON.parse(r.text); } };
      });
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
    '.w-fade{animation:wf .6s var(--spring) both}@keyframes wf{from{opacity:0;transform:translateY(8px)}to{opacity:1;transform:none}}'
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
      case 'storage.set': this.ensureStore().then(function (c) { c[p.key] = p.value; self.deps.storageSet(self.wid, p.key, p.value); self.reply(id, true, {}); }); break;
      case 'storage.remove': this.ensureStore().then(function (c) { delete c[p.key]; self.deps.storageDel(self.wid, p.key); self.reply(id, true, {}); }); break;
      case 'fetch':
        if (!this.fetchBucket.take(performance.now())) { this.reply(id, false, null, 'too many requests: wait a little'); break; }
        this.deps.fetch(this.wid, p.url).then(function (r) { self.reply(id, true, { status: r.status, ctype: r.ctype, text: r.text }); }, function (e) { self.reply(id, false, null, e && e.message ? e.message : 'the request failed'); });
        break;
      default: this.reply(id, false, null, 'unknown method');
    }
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

  var api = { sdk: sdk, buildSrcdoc: buildSrcdoc, safeVars: safeVars, FRAME_CSP: FRAME_CSP, BASE_CSS: BASE_CSS, TOKEN_NAMES: TOKEN_NAMES };
  if (typeof document !== 'undefined') api.Instance = Instance;
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.FBWidgets = api;
})(typeof window !== 'undefined' ? window : globalThis);
