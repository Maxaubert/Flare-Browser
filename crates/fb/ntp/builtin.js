/* Flare new tab: the widgets that ship with the browser, and the templates the editor starts from. A shipped widget is
 * a manifest, a page and a script exactly like one the person writes: it runs in the same sandboxed frame with the same
 * SDK, and the person approves its hosts the same way. Nothing here has any other way out. */
(function (root) {
  'use strict';

  /* A widget's script: the helper functions it names (plain function declarations), then the widget itself. */
  function body(fn, libs) { return (libs || []).map(function (f) { return f.toString(); }).join('\n') + '\n(' + fn.toString() + ')();'; }
  function S(w, h) { return { w: w, h: h }; }
  function def(id, name, icon, desc, size, opts, perms, hosts, html, js, extra, libs) {
    var m = { id: id, name: name, icon: icon, description: desc, version: '1.0.0', size: size, options: opts || [], permissions: perms || [], hosts: hosts || [] };
    if (extra) for (var k in extra) m[k] = extra[k];
    return { manifest: m, html: html, js: body(js, libs), shipped: true };
  }
  /* Sunrise and sunset by the standard formulas (the same maths as the sun and moon widget and the location widget). */
  function sunTimes(date, lat, lon) {
    var rad = Math.PI / 180, dayMs = 86400000, J1970 = 2440588, J2000 = 2451545, e = rad * 23.4397;
    function toJ(d) { return d.valueOf() / dayMs - 0.5 + J1970; }
    function fromJ(j) { return new Date((j + 0.5 - J1970) * dayMs); }
    var lw = rad * -lon, phi = rad * lat, d = toJ(date) - J2000, n = Math.round(d - 0.0009 - lw / (2 * Math.PI)), ds = 0.0009 + lw / (2 * Math.PI) + n;
    var M = rad * (357.5291 + 0.98560028 * ds), C = rad * (1.9148 * Math.sin(M) + 0.02 * Math.sin(2 * M) + 0.0003 * Math.sin(3 * M)), L = M + C + rad * 102.9372 + Math.PI;
    var dec = Math.asin(Math.sin(e) * Math.sin(L)), Jnoon = J2000 + ds + 0.0053 * Math.sin(M) - 0.0069 * Math.sin(2 * L);
    var cosw = (Math.sin(rad * -0.833) - Math.sin(phi) * Math.sin(dec)) / (Math.cos(phi) * Math.cos(dec));
    if (cosw > 1 || cosw < -1) return { noon: fromJ(Jnoon), polar: cosw > 1 ? 'night' : 'sun' };
    var w = Math.acos(cosw), a = 0.0009 + (w + lw) / (2 * Math.PI) + n, Jset = J2000 + a + 0.0053 * Math.sin(M) - 0.0069 * Math.sin(2 * L), Jrise = Jnoon - (Jset - Jnoon);
    return { noon: fromJ(Jnoon), rise: fromJ(Jrise), set: fromJ(Jset) };
  }
  var HELP = { def: def, S: S, body: body, sunTimes: sunTimes };

  /* ------------------------------------------------------------------------------------------------ to-do */
  function todoJs() {
    var list = [], ul = document.getElementById('ul'), inp = document.getElementById('in'), cnt = document.getElementById('cnt'), bar = document.getElementById('bar');
    function save() { widget.storage.set('items', list); }
    function draw() {
      ul.innerHTML = '';
      list.forEach(function (it, i) {
        var li = document.createElement('li'); li.className = it.d ? 'done' : '';
        var cb = document.createElement('button'); cb.className = 'cb'; cb.setAttribute('aria-label', it.d ? 'Mark not done' : 'Mark done'); cb.innerHTML = it.d ? '<svg viewBox="0 0 16 16"><path d="M4 8.4l2.6 2.6L12 5.6"/></svg>' : '';
        cb.addEventListener('click', function () { it.d = !it.d; save(); draw(); });
        var sp = document.createElement('span'); sp.className = 'w-grow w-ell tx'; sp.textContent = it.t;
        var x = document.createElement('button'); x.className = 'x'; x.textContent = '×'; x.setAttribute('aria-label', 'Remove'); x.addEventListener('click', function () { list.splice(i, 1); save(); draw(); });
        li.appendChild(cb); li.appendChild(sp); li.appendChild(x); ul.appendChild(li);
      });
      var done = list.filter(function (i) { return i.d; }).length;
      cnt.textContent = list.length ? done + ' of ' + list.length + ' done' : 'Nothing to do';
      bar.style.width = (list.length ? done / list.length * 100 : 0) + '%';
    }
    function load() { return widget.storage.get('items', []).then(function (v) { list = Array.isArray(v) ? v.filter(function (i) { return i && typeof i.t === 'string'; }).slice(0, 200) : []; draw(); }); }
    load(); widget.storage.onChange('items', load);
    inp.addEventListener('keydown', function (e) { if (e.key === 'Enter' && inp.value.trim() && list.length < 200) { list.unshift({ t: inp.value.trim().slice(0, 200), d: false }); inp.value = ''; save(); draw(); } });
  }
  var TODO_HTML = '<style>body{display:flex;flex-direction:column;gap:8px}.h{display:flex;justify-content:space-between;align-items:baseline}.h p{margin:0}#cnt{font-size:12px;color:var(--t-dim)}.pg{height:4px;border-radius:2px;background:var(--t-hover-hi);overflow:hidden}#bar{height:100%;width:0;background:var(--t-accent);border-radius:2px;transition:width .6s var(--spring)}#in{width:100%}#ul{flex:1;overflow:auto;scrollbar-width:thin}#ul li{display:flex;align-items:center;gap:10px;padding:6px 0;border:0}.cb{width:20px;height:20px;border-radius:7px;border:1.5px solid var(--t-dim);background:none;padding:0;cursor:pointer;display:grid;place-items:center;flex:none;transition:background .2s,border-color .2s}.cb svg{width:14px;height:14px;fill:none;stroke:var(--t-on-accent);stroke-width:2.2;stroke-linecap:round;stroke-linejoin:round}.done .cb{background:var(--t-accent);border-color:var(--t-accent)}.done .tx{text-decoration:line-through;color:var(--t-dim)}.x{border:0;background:none;color:var(--t-dim);font-size:18px;cursor:pointer;opacity:0;padding:0 4px}li:hover .x{opacity:1}.x:hover{color:var(--t-danger)}</style><div class="h"><p class="w-title">To-do</p><span id="cnt"></span></div><div class="pg"><div id="bar"></div></div><input id="in" placeholder="Add a task and press Enter" maxlength="200"><ul id="ul" class="w-list"></ul>';

  /* ----------------------------------------------------------------------------------------------- quote */
  function quoteJs() {
    var Q = [['The best way out is always through.', 'Robert Frost'], ['Well begun is half done.', 'Aristotle'], ['What we think, we become.', 'Buddha'], ['Simplicity is the ultimate sophistication.', 'Leonardo da Vinci'], ['Do what you can, with what you have, where you are.', 'Theodore Roosevelt'], ['It always seems impossible until it is done.', 'Nelson Mandela'], ['The only way to do great work is to love what you do.', 'Steve Jobs'], ['Fall seven times, stand up eight.', 'Japanese proverb'], ['Action is the foundational key to all success.', 'Pablo Picasso'], ['Quality is not an act, it is a habit.', 'Will Durant'], ['A journey of a thousand miles begins with a single step.', 'Lao Tzu'], ['Make it work, make it right, make it fast.', 'Kent Beck'], ['Programs must be written for people to read.', 'Harold Abelson'], ['Premature optimization is the root of all evil.', 'Donald Knuth'], ['Stay hungry, stay foolish.', 'Stewart Brand'], ['Whatever you are, be a good one.', 'Abraham Lincoln'], ['Light tomorrow with today.', 'Elizabeth Barrett Browning'], ['The secret of getting ahead is getting started.', 'Mark Twain'], ['Nothing great was ever achieved without enthusiasm.', 'Ralph Waldo Emerson'], ['Done is better than perfect.', 'Sheryl Sandberg'], ['Slow is smooth, smooth is fast.', 'Navy SEAL saying'], ['You miss 100% of the shots you do not take.', 'Wayne Gretzky'], ['Courage is grace under pressure.', 'Ernest Hemingway'], ['Everything you can imagine is real.', 'Pablo Picasso'], ['The obstacle is the way.', 'Marcus Aurelius'], ['Be yourself; everyone else is already taken.', 'Oscar Wilde'], ['Small steps every day.', 'Anonymous'], ['Energy and persistence conquer all things.', 'Benjamin Franklin'], ['Doubt kills more dreams than failure ever will.', 'Suzy Kassem'], ['Less, but better.', 'Dieter Rams'], ['Make something people want.', 'Y Combinator'], ['The details are not the details. They make the design.', 'Charles Eames'], ['Have no fear of perfection, you will never reach it.', 'Salvador Dali'], ['First, solve the problem. Then, write the code.', 'John Johnson'], ['Walk slowly, but never backward.', 'Proverb'], ['What gets measured gets managed.', 'Peter Drucker'], ['Rest is not idleness.', 'John Lubbock'], ['Begin anywhere.', 'John Cage'], ['Tell me and I forget. Teach me and I remember. Involve me and I learn.', 'Benjamin Franklin'], ['Turn your wounds into wisdom.', 'Oprah Winfrey'], ['The best time to plant a tree was 20 years ago. The second best time is now.', 'Chinese proverb']];
    var qt = document.getElementById('qt'), qa = document.getElementById('qa'), n = 0;
    var day = Math.floor(Date.now() / 86400000);
    function show(i) { var q = Q[((i % Q.length) + Q.length) % Q.length]; qt.classList.remove('w-fade'); void qt.offsetWidth; qt.classList.add('w-fade'); qt.textContent = '“' + q[0] + '”'; qa.textContent = q[1]; qa.classList.add('w-fade'); }
    show(day);
    document.getElementById('nx').addEventListener('click', function () { n++; show(day + n * 7 + 3); });
  }
  var QUOTE_HTML = '<style>body{display:flex;flex-direction:column;justify-content:center;gap:10px;text-align:center;padding:18px 22px}#qt{font:300 clamp(16px,2.6vw,22px)/1.4 var(--font-display);letter-spacing:-.005em;text-wrap:balance}#qa{font-size:12px;letter-spacing:.06em;text-transform:uppercase;color:var(--t-dim)}#nx{position:absolute;right:10px;bottom:8px;border:0;background:none;color:var(--t-dim);cursor:pointer;font-size:11px;opacity:0;transition:opacity .2s}body:hover #nx{opacity:1}#nx:hover{color:var(--t-accent-ink)}</style><div id="qt"></div><div id="qa"></div><button id="nx">Another</button>';

  /* ------------------------------------------------------------------------------------------- sun, moon */
  function sunmoonJs() {
    var rad = Math.PI / 180, dayMs = 86400000, J1970 = 2440588, J2000 = 2451545, e = rad * 23.4397;
    function toJulian(d) { return d.valueOf() / dayMs - 0.5 + J1970; }
    function fromJulian(j) { return new Date((j + 0.5 - J1970) * dayMs); }
    function toDays(d) { return toJulian(d) - J2000; }
    function solarMeanAnomaly(d) { return rad * (357.5291 + 0.98560028 * d); }
    function eclipticLongitude(M) { var C = rad * (1.9148 * Math.sin(M) + 0.02 * Math.sin(2 * M) + 0.0003 * Math.sin(3 * M)); return M + C + rad * 102.9372 + Math.PI; }
    function declination(l) { return Math.asin(Math.sin(e) * Math.sin(l)); }
    function julianCycle(d, lw) { return Math.round(d - 0.0009 - lw / (2 * Math.PI)); }
    function approxTransit(Ht, lw, n) { return 0.0009 + (Ht + lw) / (2 * Math.PI) + n; }
    function solarTransitJ(ds, M, L) { return J2000 + ds + 0.0053 * Math.sin(M) - 0.0069 * Math.sin(2 * L); }
    function hourAngle(h, phi, d) { return Math.acos((Math.sin(h) - Math.sin(phi) * Math.sin(d)) / (Math.cos(phi) * Math.cos(d))); }
    function times(date, lat, lon) {
      var lw = rad * -lon, phi = rad * lat, d = toDays(date), n = julianCycle(d, lw), ds = approxTransit(0, lw, n), M = solarMeanAnomaly(ds), L = eclipticLongitude(M), dec = declination(L), Jnoon = solarTransitJ(ds, M, L);
      var w = hourAngle(rad * -0.833, phi, dec);
      if (!isFinite(w)) return { noon: fromJulian(Jnoon), polar: dec * phi > 0 ? 'sun' : 'night' };
      var a = approxTransit(w, lw, n), Jset = solarTransitJ(a, M, L), Jrise = Jnoon - (Jset - Jnoon);
      return { noon: fromJulian(Jnoon), rise: fromJulian(Jrise), set: fromJulian(Jset) };
    }
    function moon(date) {
      var syn = 29.530588853, ref = Date.UTC(2000, 0, 6, 18, 14) / dayMs;
      var age = (((date.valueOf() / dayMs - ref) % syn) + syn) % syn, frac = (1 - Math.cos(2 * Math.PI * age / syn)) / 2;
      var names = ['New moon', 'Waxing crescent', 'First quarter', 'Waxing gibbous', 'Full moon', 'Waning gibbous', 'Last quarter', 'Waning crescent'];
      return { age: age, frac: frac, name: names[Math.round(age / syn * 8) % 8], phase: age / syn };
    }
    function moonSvg(ph) {
      // a lit disc, shadowed by an ellipse that sweeps with the phase
      var r = 22, k = Math.cos(2 * Math.PI * ph), waxing = ph < 0.5;
      var rx = Math.abs(k) * r, lit = waxing ? 1 : 0;
      var d = 'M 24 2 A 22 22 0 0 ' + (waxing ? 1 : 0) + ' 24 46 A ' + rx.toFixed(2) + ' 22 0 0 ' + ((k > 0) === waxing ? 0 : 1) + ' 24 2 Z';
      return '<svg viewBox="0 0 48 48" width="64" height="64"><defs><radialGradient id="mg" cx=".4" cy=".35" r=".8"><stop offset="0" stop-color="#fffbe9"/><stop offset="1" stop-color="#c8c19d"/></radialGradient></defs><circle cx="24" cy="24" r="22" fill="rgba(255,255,255,.07)"/><path d="' + d + '" fill="url(#mg)"/></svg>';
    }
    function fmt(d) { return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' }); }
    var el = document.getElementById('root');
    function draw() {
      widget.getLocation().then(function (p) {
        var m = moon(new Date());
        var html = '<div class="mo">' + moonSvg(m.phase) + '<div><div class="nm"></div><div class="w-dim sm"></div></div></div>';
        if (p) {
          var t = times(new Date(), p.lat, p.lon);
          if (t.rise) {
            var len = (t.set - t.rise) / 3600000, h = Math.floor(len), mi = Math.round((len - h) * 60);
            html += '<div class="sun"><div><span class="w-dim">Sunrise</span><b>' + fmt(t.rise) + '</b></div><div><span class="w-dim">Sunset</span><b>' + fmt(t.set) + '</b></div><div><span class="w-dim">Daylight</span><b>' + h + 'h ' + mi + 'm</b></div></div>';
          } else html += '<div class="w-dim sm" style="margin-top:12px">' + (t.polar === 'sun' ? 'The sun does not set today.' : 'The sun does not rise today.') + '</div>';
        } else html += '<div class="w-dim sm" style="margin-top:12px">Pick a place in Customize for sunrise and sunset.</div>';
        el.innerHTML = html;
        el.querySelector('.nm').textContent = m.name;
        el.querySelector('.sm').textContent = Math.round(m.frac * 100) + '% lit';
      });
    }
    widget.every(30 * 60 * 1000, draw);
  }
  var SUNMOON_HTML = '<style>.mo{display:flex;align-items:center;gap:14px}.nm{font:600 16px var(--font-display)}.sm{font-size:12px}.sun{display:flex;justify-content:space-between;margin-top:14px;padding:10px 12px;border-radius:14px;background:var(--t-hover)}.sun div{display:flex;flex-direction:column;gap:2px;font-size:11.5px}.sun b{font:500 15px var(--font-display);font-variant-numeric:tabular-nums}</style><p class="w-title">Sun and moon</p><div id="root"></div>';

  /* ----------------------------------------------------------------------------------------- shop search */
  function shopJs() {
    var SHOPS = [['Prisjakt', 'https://www.prisjakt.no/search?search='], ['Amazon', 'https://www.amazon.de/s?k='], ['FINN', 'https://www.finn.no/bap/forsale/search.html?q='], ['Komplett', 'https://www.komplett.no/search?q='], ['CamelCamelCamel', 'https://camelcamelcamel.com/search?sq=']];
    var cur = 0, tabs = document.getElementById('tabs'), inp = document.getElementById('q'), recent = document.getElementById('recent'), hist = [];
    SHOPS.forEach(function (s, i) { var b = document.createElement('button'); b.textContent = s[0]; b.className = 'tab'; b.addEventListener('click', function () { cur = i; sync(); inp.focus(); }); tabs.appendChild(b); });
    function sync() { Array.prototype.forEach.call(tabs.children, function (b, i) { b.setAttribute('aria-pressed', String(i === cur)); }); inp.placeholder = 'Search ' + SHOPS[cur][0]; }
    function go(q, i) { if (!q.trim()) return; widget.openUrl(SHOPS[i][1] + encodeURIComponent(q.trim())); hist = [{ q: q.trim(), s: i }].concat(hist.filter(function (h) { return h.q !== q.trim() || h.s !== i; })).slice(0, 6); widget.storage.set('hist', hist); draw(); }
    function draw() { recent.innerHTML = ''; hist.forEach(function (h) { var b = document.createElement('button'); b.className = 'rc w-ell'; b.textContent = h.q; b.title = SHOPS[h.s][0]; var s = document.createElement('i'); s.textContent = SHOPS[h.s][0]; b.appendChild(s); b.addEventListener('click', function () { go(h.q, h.s); }); recent.appendChild(b); }); }
    inp.addEventListener('keydown', function (e) { if (e.key === 'Enter') { go(inp.value, cur); inp.value = ''; } });
    widget.storage.get('hist', []).then(function (h) { hist = Array.isArray(h) ? h.filter(function (x) { return x && typeof x.q === 'string' && SHOPS[x.s]; }).slice(0, 6) : []; draw(); });
    sync();
  }
  var SHOP_HTML = '<style>body{display:flex;flex-direction:column;gap:10px}p{margin:0}#tabs{display:flex;gap:6px;flex-wrap:wrap}.tab{height:26px;padding:0 11px;border-radius:13px;border:0;background:var(--t-hover);cursor:pointer;font-size:12px;color:var(--t-text-soft);transition:background .2s,color .2s}.tab:hover{background:var(--t-hover-hi)}.tab[aria-pressed=true]{background:var(--t-accent);color:var(--t-on-accent);font-weight:600}#q{width:100%;height:38px;border-radius:19px;padding:0 16px}#recent{display:flex;flex-direction:column;gap:2px;overflow:auto}.rc{display:flex;justify-content:space-between;gap:8px;text-align:left;border:0;background:none;padding:5px 4px;border-radius:8px;cursor:pointer;color:var(--t-text-soft);font-size:13px}.rc:hover{background:var(--t-hover)}.rc i{font-style:normal;font-size:11px;color:var(--t-dim);flex:none}</style><p class="w-title">Shop search</p><div id="tabs"></div><input id="q" maxlength="120"><div id="recent"></div>';

  /* ------------------------------------------------------------------------------------------- countdown */
  function countdownJs() {
    var el = document.getElementById('root');
    function target() {
      var s = String(widget.options.date || '').trim(), m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s);
      if (m) { var d = new Date(+m[1], +m[2] - 1, +m[3]); if (!isNaN(d)) return d; }
      var n = new Date(); return new Date(n.getFullYear() + 1, 0, 1);
    }
    function draw() {
      var t = target(), ms = t - new Date(), past = ms < 0; ms = Math.abs(ms);
      var d = Math.floor(ms / 86400000), h = Math.floor(ms % 86400000 / 3600000), m = Math.floor(ms % 3600000 / 60000);
      el.innerHTML = '<div class="big"><b></b><span>' + (d === 1 ? 'day' : 'days') + '</span></div><div class="w-dim sm"></div><div class="lb"></div>';
      el.querySelector('b').textContent = String(d);
      el.querySelector('.sm').textContent = h + 'h ' + m + 'm ' + (past ? 'since' : 'to go');
      el.querySelector('.lb').textContent = widget.options.label || 'New year';
    }
    widget.every(30000, draw); widget.onOptions(draw);
  }
  var COUNTDOWN_HTML = '<style>body{display:flex;flex-direction:column;justify-content:center}#root{text-align:center}.big{display:flex;justify-content:center;align-items:baseline;gap:8px}.big b{font:200 64px/1 var(--font-display);letter-spacing:-.04em;color:var(--t-accent-ink)}.big span{font-size:16px;color:var(--t-text-soft)}.sm{margin-top:4px;font-size:12.5px}.lb{margin-top:6px;font:600 14px var(--font-display)}</style><div id="root"></div>';

  /* ------------------------------------------------------------------------------------------ world clock */
  function worldJs() {
    var el = document.getElementById('root');
    function zones() {
      return String(widget.options.zones || '').split(',').map(function (s) { var p = s.split('='); return { n: (p[0] || '').trim().slice(0, 20), z: (p[1] || p[0] || '').trim() }; }).filter(function (z) { return z.n; }).slice(0, 5);
    }
    function draw() {
      var now = new Date(), h24 = widget.options.h24 === true; el.innerHTML = '';
      zones().forEach(function (z) {
        try {
          var f = new Intl.DateTimeFormat(undefined, { timeZone: z.z, hour: h24 ? '2-digit' : 'numeric', minute: '2-digit', hour12: !h24 });
          var dd = new Intl.DateTimeFormat('en-CA', { timeZone: z.z, year: 'numeric', month: '2-digit', day: '2-digit' }).format(now), me = new Intl.DateTimeFormat('en-CA', { year: 'numeric', month: '2-digit', day: '2-digit' }).format(now);
          var r = document.createElement('div'); r.className = 'rw'; r.innerHTML = '<span class="w-grow"></span><span class="w-dim dd"></span><b></b>';
          r.children[0].textContent = z.n; r.children[1].textContent = dd === me ? '' : (dd > me ? 'Tomorrow' : 'Yesterday'); r.children[2].textContent = f.format(now); el.appendChild(r);
        } catch (e) { var bad = document.createElement('div'); bad.className = 'w-dim'; bad.textContent = z.n + ': unknown zone'; el.appendChild(bad); }
      });
    }
    widget.every(15000, draw); widget.onOptions(draw);
  }
  var WORLD_HTML = '<style>.rw{display:flex;align-items:center;gap:10px;height:34px;border-top:1px solid var(--t-divider)}.rw:first-child{border:0}.rw span:first-child{font-weight:500}.dd{font-size:11px}.rw b{font:300 22px var(--font-display);font-variant-numeric:tabular-nums;min-width:74px;text-align:right}</style><p class="w-title">World clock</p><div id="root"></div>';

  var LOCAL = {
    todo: def('todo', 'To-do', '\u2713', 'A short list with a progress bar.', { min: S(3, 4), default: S(4, 5), max: S(8, 12) }, [], ['storage'], [], TODO_HTML, todoJs),
    quote: def('quote', 'Quote of the day', '\u201c', 'One line to start the day. Works offline.', { min: S(3, 2), default: S(4, 3), max: S(12, 5) }, [], [], [], QUOTE_HTML, quoteJs),
    sunmoon: def('sunmoon', 'Sun and moon', '\u263d', 'Sunrise, sunset, day length and the moon, computed on this PC.', { min: S(3, 3), default: S(4, 3), max: S(6, 5) }, [], ['location'], [], SUNMOON_HTML, sunmoonJs),
    shopsearch: def('shopsearch', 'Shop search', '\u2315', 'Search Prisjakt, Amazon, FINN and more from here. Opens the shop in a tab; nothing is read from them.', { min: S(3, 3), default: S(4, 4), max: S(8, 8) },
      [], ['storage', 'open_url'], [], SHOP_HTML, shopJs),
    countdown: def('countdown', 'Countdown', '\u23f3', 'Days to a date that matters to you.', { min: S(2, 2), default: S(4, 3), max: S(8, 5) },
      [{ key: 'label', type: 'text', label: 'Label', default: 'New year' }, { key: 'date', type: 'text', label: 'Date (YYYY-MM-DD)', default: '' }], [], [], COUNTDOWN_HTML, countdownJs),
    worldclock: def('worldclock', 'World clock', '\u25f7', 'Time in a few cities.', { min: S(3, 3), default: S(4, 4), max: S(6, 6) },
      [{ key: 'zones', type: 'text', label: 'Cities (Name=Zone)', default: 'Oslo=Europe/Oslo,London=Europe/London,New York=America/New_York,Tokyo=Asia/Tokyo' }, { key: 'h24', type: 'toggle', label: '24-hour time', default: true }], [], [], WORLD_HTML, worldJs)
  };

  /* The widgets in the part files (time, web, local, shopping) and the ones above, in the order the gallery shows them. */
  var BUILTIN = {}, BUILTIN_ORDER = [];
  function add(d) { BUILTIN[d.manifest.id] = d; BUILTIN_ORDER.push(d.manifest.id); }
  var parts = root.FBBuiltinParts || (typeof require !== 'undefined' ? ['./bw_time.js', './bw_web.js', './bw_local.js', './bw_shop.js'].map(function (f) { return require(f); }) : []);
  var made = {};
  parts.forEach(function (build) { build(HELP).forEach(function (d) { made[d.manifest.id] = d; }); });
  Object.keys(LOCAL).forEach(function (k) { made[k] = LOCAL[k]; });
  ['clock', 'weather', 'location', 'search', 'topsites', 'links', 'notes', 'todo', 'calendar', 'pomodoro', 'bookmarks', 'downloads', 'system', 'hackernews', 'rss', 'github', 'currency', 'crypto', 'electricity', 'entur', 'nasa', 'pricewatch', 'shopping', 'shopsearch', 'sunmoon', 'worldclock', 'countdown', 'quote'].forEach(function (id) { if (made[id]) add(made[id]); });

  /* ----------------------------------------------------------------------------------- editor templates */
  var TEMPLATES = [
    { id: 'hello', name: 'Hello', desc: 'The smallest widget: a page and a line of script.',
      manifest: { id: 'hello', name: 'Hello', version: '1.0.0', description: 'Says hello.', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 } }, options: [{ key: 'name', type: 'text', label: 'Name', default: 'there' }], permissions: [], hosts: [] },
      html: '<div class="w-col" style="height:100%;justify-content:center;text-align:center">\n  <div class="w-big" id="msg">Hello</div>\n  <div class="w-dim">Edit me in the code editor.</div>\n</div>',
      js: 'function show() {\n  document.getElementById(\'msg\').textContent = \'Hello, \' + (widget.options.name || \'there\');\n}\nwidget.ready.then(show);\nwidget.onOptions(show);\n' },
    { id: 'big-clock', name: 'Clock', desc: 'A big clock that follows the theme.',
      manifest: { id: 'big-clock', name: 'Clock', version: '1.0.0', description: 'A clock.', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 } }, options: [{ key: 'h24', type: 'toggle', label: '24-hour time', default: true }], permissions: [], hosts: [] },
      html: '<div class="w-col" style="height:100%;justify-content:center;align-items:center">\n  <div class="w-big" id="t" style="font-size:56px"></div>\n  <div class="w-dim" id="d"></div>\n</div>',
      js: 'function tick() {\n  var n = new Date();\n  document.getElementById(\'t\').textContent = n.toLocaleTimeString([], { hour: \'2-digit\', minute: \'2-digit\', hour12: !widget.options.h24 });\n  document.getElementById(\'d\').textContent = n.toLocaleDateString([], { weekday: \'long\', day: \'numeric\', month: \'long\' });\n}\n// every() runs now and then while the widget is on screen, and rests while it is hidden\nwidget.every(1000, tick);\nwidget.onOptions(tick);\n' },
    { id: 'fetch-json', name: 'Fetch JSON', desc: 'Reads a public JSON address through the browser. Needs the host approved.',
      manifest: { id: 'fetch-json', name: 'Fetch JSON', version: '1.0.0', description: 'Shows a fact from the web.', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 } }, options: [], permissions: ['host_fetch'], hosts: ['api.frankfurter.dev'] },
      html: '<p class="w-title">Euro in dollars</p>\n<div class="w-big" id="v">...</div>\n<div class="w-dim" id="s"></div>',
      js: 'function load() {\n  // Only hosts listed in the manifest can be fetched, and only over https.\n  return widget.fetch(\'https://api.frankfurter.dev/v1/latest?base=EUR&symbols=USD\').then(function (r) {\n    var d = r.json();\n    document.getElementById(\'v\').textContent = d.rates.USD.toFixed(3);\n    document.getElementById(\'s\').textContent = \'ECB rate, \' + d.date;\n  }).catch(function (e) {\n    document.getElementById(\'s\').textContent = \'Could not load: \' + e.message;\n  });\n}\nwidget.every(60 * 60 * 1000, load);\n' },
    { id: 'counter', name: 'Counter', desc: 'A number that remembers itself (uses storage).',
      manifest: { id: 'counter', name: 'Counter', version: '1.0.0', description: 'A counter that keeps its value.', size: { min: { w: 2, h: 2 }, default: { w: 3, h: 3 } }, options: [{ key: 'step', type: 'number', label: 'Step', min: 1, max: 100, default: 1 }], permissions: ['storage'], hosts: [] },
      html: '<div class="w-col" style="height:100%;justify-content:center;align-items:center">\n  <div class="w-big" id="n">0</div>\n  <div class="w-row">\n    <button class="w-btn ghost" id="minus">-</button>\n    <button class="w-btn" id="plus">+</button>\n  </div>\n</div>',
      js: 'var n = 0;\nfunction draw() { document.getElementById(\'n\').textContent = n; }\nfunction bump(d) {\n  n += d * (widget.options.step || 1);\n  widget.storage.set(\'n\', n);\n  draw();\n}\nwidget.storage.get(\'n\', 0).then(function (v) { n = v; draw(); });\ndocument.getElementById(\'plus\').onclick = function () { bump(1); };\ndocument.getElementById(\'minus\').onclick = function () { bump(-1); };\n' }
  ];

  var api = { BUILTIN: BUILTIN, ORDER: BUILTIN_ORDER, TEMPLATES: TEMPLATES };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.FBBuiltin = api;
})(typeof window !== 'undefined' ? window : globalThis);
