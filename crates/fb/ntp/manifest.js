/* Flare new tab: widget manifests, permissions and the widget RPC schema (pure, no DOM). The same rules are in the
 * app (ntp_widgets.rs, ntp_fetch.rs); this copy gives the person the words before anything is sent. */
(function (root) {
  'use strict';

  var PERMS = ['storage', 'open_url', 'host_fetch', 'location', 'top_sites', 'bookmarks', 'downloads', 'shop_history', 'system_stats', 'price_watch', 'feeds'];
  /* The permissions that let a widget see something of the person's own browsing. With host_fetch they are a high risk. */
  var PERSONAL = ['location', 'top_sites', 'bookmarks', 'downloads', 'shop_history'];
  var OPTION_TYPES = ['text', 'number', 'toggle', 'select', 'color'];
  var ID_RE = /^[a-z0-9][a-z0-9-]{1,39}$/;
  var KEY_RE = /^[A-Za-z0-9_.:-]{1,64}$/;
  var CTRL = /[\u0000-\u001f\u007f]/;

  function str(v, max) { return typeof v === 'string' && v.length <= max && !CTRL.test(v) ? v : null; }
  function int(v, lo, hi) { return typeof v === 'number' && isFinite(v) && v === Math.floor(v) && v >= lo && v <= hi ? v : null; }

  /* example.com or *.example.com (lower case, two labels at least, no number as the last label). */
  function hostPatternOk(p) {
    if (typeof p !== 'string') return false;
    var body = p.indexOf('*.') === 0 ? p.slice(2) : p;
    if (!body || body.length > 253) return false;
    var labels = body.split('.');
    if (labels.length < 2) return false;
    for (var i = 0; i < labels.length; i++) {
      var l = labels[i];
      if (!l || l.length > 63 || !/^[a-z0-9-]+$/.test(l) || l[0] === '-' || l[l.length - 1] === '-') return false;
    }
    if (/^\d+$/.test(labels[labels.length - 1])) return false;
    return true;
  }
  function hostAllowed(host, approved) {
    if (typeof host !== 'string' || !Array.isArray(approved)) return false;
    return approved.some(function (p) {
      if (!hostPatternOk(p)) return false;
      if (p.indexOf('*.') === 0) { var base = p.slice(2); return host.length > base.length + 1 && host.slice(-(base.length + 1)) === '.' + base; }
      return host === p;
    });
  }

  /* The host of an https address on port 443 with no login part, or '' (the rest is the app's job, too). */
  function httpsHost(url) {
    if (typeof url !== 'string' || url.length > 2000 || /[\s\u0000-\u001f]/.test(url)) return '';
    var m = /^https:\/\/([^\/?#@:]+)(:443)?([\/?#].*)?$/i.exec(url);
    return m ? m[1].toLowerCase() : '';
  }

  function size(v, def) {
    var o = v && typeof v === 'object' ? v : {};
    var w = int(o.w, 1, 12), h = int(o.h, 1, 40);
    return { w: w == null ? def.w : w, h: h == null ? def.h : h };
  }

  function cleanOption(o) {
    if (!o || typeof o !== 'object') return null;
    var key = str(o.key, 24), label = str(o.label, 40);
    if (!key || !/^[A-Za-z0-9_]+$/.test(key) || !label || OPTION_TYPES.indexOf(o.type) < 0) return null;
    var out = { key: key, type: o.type, label: label };
    var d = o.default;
    if ((typeof d === 'string' && d.length <= 300 && !CTRL.test(d)) || typeof d === 'boolean' || (typeof d === 'number' && isFinite(d))) out.default = d;
    if (o.type === 'number') ['min', 'max', 'step'].forEach(function (k) { if (typeof o[k] === 'number' && isFinite(o[k])) out[k] = o[k]; });
    if (o.type === 'select') {
      var ch = (Array.isArray(o.choices) ? o.choices : []).map(function (c) { return str(c, 40); }).filter(function (c) { return c; }).slice(0, 24);
      if (!ch.length) return null;
      out.choices = ch;
    }
    return out;
  }

  /* {ok, manifest} or {ok:false, errors:[words]}. Unknown fields are dropped; a rule broken is an error. */
  function validateManifest(raw) {
    var errors = [];
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return { ok: false, errors: ['The manifest must be a JSON object.'] };
    if (JSON.stringify(raw).length > 8000) return { ok: false, errors: ['The manifest is too long (8 KB at most).'] };
    var id = str(raw.id, 40), name = str(raw.name, 40);
    if (!id || !ID_RE.test(id)) errors.push('id: 2 to 40 characters, a-z, 0-9 and hyphens, starting with a letter or a digit.');
    if (!name || !name.trim()) errors.push('name: 1 to 40 characters.');
    var perms = [];
    (Array.isArray(raw.permissions) ? raw.permissions : []).forEach(function (p) {
      if (PERMS.indexOf(p) < 0) errors.push('permissions: "' + String(p).slice(0, 30) + '" is not a permission (' + PERMS.join(', ') + ').');
      else if (perms.indexOf(p) < 0) perms.push(p);
    });
    var hosts = [];
    (Array.isArray(raw.hosts) ? raw.hosts : []).forEach(function (h) {
      if (!hostPatternOk(h)) errors.push('hosts: "' + String(h).slice(0, 40) + '" is not a host name (use example.com or *.example.com).');
      else if (hosts.indexOf(h) < 0) hosts.push(h);
    });
    if (hosts.length > 8) errors.push('hosts: 8 at most.');
    if ((perms.indexOf('host_fetch') >= 0) !== (hosts.length > 0)) errors.push('host_fetch and hosts go together: list the hosts, or drop host_fetch.');
    var sz = raw.size && typeof raw.size === 'object' ? raw.size : {};
    var def = size(sz.default, { w: 4, h: 4 }), min = size(sz.min, { w: 2, h: 2 }), max = size(sz.max, { w: 12, h: 12 });
    ['w', 'h'].forEach(function (k) { if (!(min[k] <= def[k] && def[k] <= max[k])) errors.push('size: min, default and max must be in order (' + k + ').'); });
    if (errors.length) return { ok: false, errors: errors };
    return {
      ok: true,
      manifest: {
        id: id, name: name.trim(), version: str(raw.version, 16) || '1.0.0', description: str(raw.description, 160) || '', icon: str(raw.icon, 8) || '',
        size: { min: min, default: def, max: max },
        options: (Array.isArray(raw.options) ? raw.options : []).map(cleanOption).filter(function (o) { return o; }).slice(0, 12),
        permissions: perms, hosts: hosts, refresh: int(raw.refresh, 1, 1440) || 0
      }
    };
  }

  /* What the person is asked to approve, in plain words (one line each). */
  function describePermissions(m) {
    var out = [];
    var p = m.permissions || [];
    function has(x) { return p.indexOf(x) >= 0; }
    if (has('host_fetch')) out.push({ perm: 'host_fetch', text: 'Read data from ' + (m.hosts || []).join(', ') + ' (through the browser, which keeps your cookies and address out of it).', risk: 'net' });
    if (has('storage')) out.push({ perm: 'storage', text: 'Keep up to 256 KB of its own data on this PC.', risk: 'low' });
    if (has('open_url')) out.push({ perm: 'open_url', text: 'Open web addresses in a new tab when you click.', risk: 'low' });
    if (has('location')) out.push({ perm: 'location', text: 'Read the place you chose for the weather (a city name and rough position), and search city names.', risk: 'med' });
    if (has('top_sites')) out.push({ perm: 'top_sites', text: 'See the sites you visit most (names and addresses).', risk: 'med' });
    if (has('bookmarks')) out.push({ perm: 'bookmarks', text: 'See your bookmarks (names and addresses).', risk: 'med' });
    if (has('downloads')) out.push({ perm: 'downloads', text: 'See your latest downloads (file names, sizes and the site they came from, never the folder).', risk: 'med' });
    if (has('shop_history')) out.push({ perm: 'shop_history', text: 'Look through your history for searches you made in shops, and see only the search words and the shop.', risk: 'med' });
    if (has('system_stats')) out.push({ perm: 'system_stats', text: 'Read processor load, memory, disk space, battery and uptime of this PC.', risk: 'low' });
    if (has('price_watch')) out.push({ perm: 'price_watch', text: 'Read the public pages of products you add, at most every 6 hours each, to find their price. No login, no cookies.', risk: 'net' });
    if (has('feeds')) out.push({ perm: 'feeds', text: 'Read the news feeds you add (any public https address you type in).', risk: 'net' });
    if (has('host_fetch') && PERSONAL.some(has)) {
      /* The chosen place alone (the weather) is no browsing data: say what really happens. */
      if (PERSONAL.filter(has).length === 1 && has('location')) out.push({ perm: 'combo', text: 'It sends the place you chose (a city and a rough position) to the sites above, to get the weather.', risk: 'med' });
      else out.push({ perm: 'combo', text: 'Warning: it can see personal browsing data and can also send data to the sites above.', risk: 'high' });
    }
    if (!out.length) out.push({ perm: 'none', text: 'Nothing: it cannot reach the network, your files or your history.', risk: 'none' });
    return out;
  }

  function optionDefaults(m) {
    var o = {};
    (m.options || []).forEach(function (op) {
      if (op.default !== undefined) o[op.key] = op.default;
      else o[op.key] = op.type === 'toggle' ? false : op.type === 'number' ? (op.min != null ? op.min : 0) : op.type === 'select' ? op.choices[0] : '';
    });
    return o;
  }
  /* The person's saved options laid over the defaults: only keys of the manifest, only values of the right kind. */
  function mergeOptions(m, saved) {
    var o = optionDefaults(m), s = saved && typeof saved === 'object' ? saved : {};
    (m.options || []).forEach(function (op) {
      var v = s[op.key];
      if (op.type === 'toggle' && typeof v === 'boolean') o[op.key] = v;
      else if (op.type === 'number' && typeof v === 'number' && isFinite(v)) o[op.key] = Math.min(op.max != null ? op.max : v, Math.max(op.min != null ? op.min : v, v));
      else if (op.type === 'select' && typeof v === 'string' && op.choices.indexOf(v) >= 0) o[op.key] = v;
      else if ((op.type === 'text' || op.type === 'color') && typeof v === 'string' && v.length <= 300 && !CTRL.test(v)) o[op.key] = v;
    });
    return o;
  }

  /* ---------------------------------------------------------------- the RPC a widget may speak -------------- */
  /* A message from a widget frame: {v:1, id:number, m:'<method>', p:{...}}. The list of methods is closed; each
   * one has a schema and a permission. `perms` is what the person approved for this widget. */
  var MESSAGE_MAX = 70000;
  var METHODS = {
    'ready': { need: null, check: function () { return {}; } },
    'options.get': { need: null, check: function () { return {}; } },
    'location.get': { need: 'location', check: function () { return {}; } },
    'storage.get': { need: 'storage', check: function (p) { return KEY_RE.test(p.key) ? { key: p.key } : null; } },
    'storage.set': { need: 'storage', check: function (p) { return KEY_RE.test(p.key) && typeof p.value === 'string' && p.value.length <= 65536 ? { key: p.key, value: p.value } : null; } },
    'storage.remove': { need: 'storage', check: function (p) { return KEY_RE.test(p.key) ? { key: p.key } : null; } },
    'storage.keys': { need: 'storage', check: function () { return {}; } },
    'fetch': { need: 'host_fetch', check: function (p, ctx) {
      var h = httpsHost(p.url);
      if (!h) return null;
      if (!hostAllowed(h, ctx.hosts)) return null;
      var out = { url: p.url };
      if (p.body !== undefined && p.body !== null) {
        if (typeof p.body !== 'string' || !p.body.length || p.body.length > 4000) return null;
        try { JSON.parse(p.body); } catch (e) { return null; }
        out.body = p.body;
      }
      return out;
    } },
    'fetch.image': { need: 'host_fetch', check: function (p, ctx) {
      var h = httpsHost(p.url);
      return h && hostAllowed(h, ctx.hosts) ? { url: p.url } : null;
    } },
    'place.search': { need: 'location', check: function (p) { return typeof p.q === 'string' && p.q.trim().length >= 2 && p.q.length <= 60 && !CTRL.test(p.q) ? { q: p.q.trim() } : null; } },
    'data.top_sites': { need: 'top_sites', check: function () { return {}; } },
    'data.bookmarks': { need: 'bookmarks', check: function () { return {}; } },
    'data.downloads': { need: 'downloads', check: function () { return {}; } },
    'data.shop_searches': { need: 'shop_history', check: function () { return {}; } },
    'data.system': { need: 'system_stats', check: function () { return {}; } },
    'price.read': { need: 'price_watch', check: function (p) {
      var h = httpsHost(p.url);
      if (!h) return null;
      var out = { url: p.url, force: p.force === true };
      if (p.selector !== undefined && p.selector !== null && p.selector !== '') {
        if (typeof p.selector !== 'string' || p.selector.length > 120 || CTRL.test(p.selector)) return null;
        out.selector = p.selector;
      }
      return out;
    } },
    'feed.read': { need: 'feeds', check: function (p) { return httpsHost(p.url) ? { url: p.url } : null; } },
    'toast': { need: null, check: function (p) { return typeof p.text === 'string' && p.text.length >= 1 && p.text.length <= 140 && !CTRL.test(p.text) ? { text: p.text } : null; } },
    'open_url': { need: 'open_url', check: function (p) { return /^https?:\/\/[^\s]{1,1990}$/i.test(p.url) ? { url: p.url } : null; } },
    'resize': { need: null, check: function (p) { return typeof p.h === 'number' && isFinite(p.h) && p.h >= 20 && p.h <= 3000 ? { h: Math.round(p.h) } : null; } },
    'log': { need: null, check: function (p) { return ['log', 'info', 'warn', 'error'].indexOf(p.level) >= 0 && typeof p.text === 'string' ? { level: p.level, text: p.text.slice(0, 2000) } : null; } }
  };
  var METHOD_NAMES = Object.keys(METHODS);

  /* -> {ok:true, id, m, p} or {ok:false, id?, err}. Never throws, whatever the widget sends. */
  function validateCall(msg, ctx) {
    try {
      if (!msg || typeof msg !== 'object' || Array.isArray(msg)) return { ok: false, err: 'not an object' };
      var id = int(msg.id, 1, 9007199254740991);
      if (id == null) return { ok: false, err: 'bad id' };
      if (msg.v !== 1) return { ok: false, id: id, err: 'bad version' };
      if (typeof msg.m !== 'string' || !Object.prototype.hasOwnProperty.call(METHODS, msg.m)) return { ok: false, id: id, err: 'unknown method' };
      var def = METHODS[msg.m];
      var perms = (ctx && ctx.perms) || [];
      if (def.need && perms.indexOf(def.need) < 0) return { ok: false, id: id, err: 'permission: ' + def.need + ' is not approved for this widget' };
      var p = msg.p && typeof msg.p === 'object' && !Array.isArray(msg.p) ? msg.p : {};
      var size = JSON.stringify(msg).length;
      if (size > MESSAGE_MAX) return { ok: false, id: id, err: 'message too large' };
      var clean = def.check(p, { hosts: (ctx && ctx.hosts) || [] });
      if (!clean) return { ok: false, id: id, err: 'bad parameters for ' + msg.m };
      return { ok: true, id: id, m: msg.m, p: clean };
    } catch (e) { return { ok: false, err: 'unreadable' }; }
  }


  /* ---------------------------------------------------------- files the person brings (import) -------------- */
  var FILE_MAX = 400000;
  function slug(name) {
    var s = String(name || 'widget').replace(/\.[a-z0-9]+$/i, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 30);
    return s.length >= 2 ? s : 'widget';
  }
  /* A .json (one widget, or a whole export of the page) or an .html file (a widget page with its script inline).
   * -> {ok, kind:'widget', widget:{manifest, html, js}} | {ok, kind:'bundle', layout, widgets:[...]} | {ok:false, errors}. Nothing is approved here. */
  function parseWidgetFile(text, filename) {
    if (typeof text !== 'string' || text.length > FILE_MAX) return { ok: false, errors: ['The file is too big (400 KB at most).'] };
    var name = String(filename || '');
    var isHtml = /\.html?$/i.test(name) || /^\s*<(!doctype|html|div|style|script|p|h1)/i.test(text);
    if (isHtml) {
      var js = [];
      var html = text.replace(/<script\b[^>]*>([\s\S]*?)<\/script\s*>/gi, function (_, code) { js.push(code); return ''; });
      var title = /<title>([^<]{1,40})<\/title>/i.exec(html);
      var man = { id: slug(name), name: title ? title[1].trim() : slug(name).replace(/-/g, ' '), version: '1.0.0', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 4 } }, options: [], permissions: [], hosts: [] };
      var v = validateManifest(man);
      if (!v.ok) return { ok: false, errors: v.errors };
      return { ok: true, kind: 'widget', widget: { manifest: v.manifest, html: html.replace(/<\/?(html|head|body)\b[^>]*>/gi, '').replace(/<title>[\s\S]*?<\/title>/i, '').trim(), js: js.join('\n;\n') } };
    }
    var j;
    try { j = JSON.parse(text); } catch (e) { return { ok: false, errors: ['That is not valid JSON.'] }; }
    if (!j || typeof j !== 'object') return { ok: false, errors: ['The file holds no widget.'] };
    function one(w) {
      if (!w || typeof w !== 'object') return { errors: ['A widget needs a manifest.'] };
      var m = validateManifest(w.manifest);
      if (!m.ok) return { errors: m.errors };
      var html = typeof w.html === 'string' ? w.html : '', js = typeof w.js === 'string' ? w.js : '';
      if (html.length > 100000 || js.length > 100000) return { errors: ['A widget source is at most 100 KB.'] };
      return { widget: { manifest: m.manifest, html: html, js: js } };
    }
    if (j.flare_newtab === 1) {
      var out = [], errors = [];
      (Array.isArray(j.widgets) ? j.widgets.slice(0, 16) : []).forEach(function (w) { var r = one(w); if (r.widget) out.push(r.widget); else errors = errors.concat(r.errors); });
      if (errors.length) return { ok: false, errors: errors };
      return { ok: true, kind: 'bundle', layout: j.layout, widgets: out };
    }
    var r = one(j);
    return r.widget ? { ok: true, kind: 'widget', widget: r.widget } : { ok: false, errors: r.errors };
  }

  /* A token bucket: `rate` calls a second, a burst of `burst`. */
  function Bucket(rate, burst) { this.rate = rate; this.burst = burst; this.tokens = burst; this.at = null; }
  Bucket.prototype.take = function (nowMs) {
    if (this.at !== null) this.tokens = Math.min(this.burst, this.tokens + (nowMs - this.at) / 1000 * this.rate);
    this.at = nowMs;
    if (this.tokens < 1) return false;
    this.tokens -= 1; return true;
  };

  var api = {
    PERMS: PERMS, PERSONAL: PERSONAL, OPTION_TYPES: OPTION_TYPES, METHOD_NAMES: METHOD_NAMES, MESSAGE_MAX: MESSAGE_MAX,
    hostPatternOk: hostPatternOk, hostAllowed: hostAllowed, httpsHost: httpsHost, validateManifest: validateManifest, describePermissions: describePermissions,
    parseWidgetFile: parseWidgetFile, optionDefaults: optionDefaults, mergeOptions: mergeOptions, validateCall: validateCall, Bucket: Bucket, KEY_RE: KEY_RE, ID_RE: ID_RE
  };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.FBManifest = api;
})(typeof window !== 'undefined' ? window : globalThis);
