/* Flare new tab: the widgets that ship with the browser, and the templates the editor starts from. A shipped widget is
 * a manifest, a page and a script exactly like one the person writes: it runs in the same sandboxed frame with the same
 * SDK, and the person approves its hosts the same way. Nothing here has any other way out. */
(function (root) {
  'use strict';

  function body(fn) { return '(' + fn.toString() + ')();'; }
  function S(w, h) { return { w: w, h: h }; }
  function def(id, name, icon, desc, size, opts, perms, hosts, html, js, extra) {
    var m = { id: id, name: name, icon: icon, description: desc, version: '1.0.0', size: size, options: opts || [], permissions: perms || [], hosts: hosts || [] };
    if (extra) for (var k in extra) m[k] = extra[k];
    return { manifest: m, html: html, js: body(js), shipped: true };
  }

  /* ---------------------------------------------------------------------------------------------- weather */
  function weatherJs() {
    var root = document.getElementById('root');
    var CODES = { 0: ['Clear', 'sun'], 1: ['Mostly clear', 'sun'], 2: ['Partly cloudy', 'part'], 3: ['Overcast', 'cloud'], 45: ['Fog', 'fog'], 48: ['Rime fog', 'fog'], 51: ['Light drizzle', 'rain'], 53: ['Drizzle', 'rain'], 55: ['Heavy drizzle', 'rain'], 56: ['Freezing drizzle', 'rain'], 57: ['Freezing drizzle', 'rain'], 61: ['Light rain', 'rain'], 63: ['Rain', 'rain'], 65: ['Heavy rain', 'rain'], 66: ['Freezing rain', 'rain'], 67: ['Freezing rain', 'rain'], 71: ['Light snow', 'snow'], 73: ['Snow', 'snow'], 75: ['Heavy snow', 'snow'], 77: ['Snow grains', 'snow'], 80: ['Showers', 'rain'], 81: ['Showers', 'rain'], 82: ['Heavy showers', 'rain'], 85: ['Snow showers', 'snow'], 86: ['Snow showers', 'snow'], 95: ['Thunderstorm', 'storm'], 96: ['Thunderstorm, hail', 'storm'], 99: ['Thunderstorm, hail', 'storm'] };
    function info(code) { return CODES[code] || ['Unknown', 'cloud']; }
    var CLOUD = '<path d="M7 19a4.5 4.5 0 01-.4-9A6 6 0 0118 8.6 4.8 4.8 0 0117.5 19z" fill="url(#cg)"/>';
    function icon(kind, day, size) {
      var s = size || 40;
      var sun = day ? '<circle cx="12" cy="12" r="5" fill="url(#sg)"/>' + [0, 45, 90, 135, 180, 225, 270, 315].map(function (a) { return '<rect x="11.2" y="1.6" width="1.6" height="3.4" rx=".8" fill="#ffc94d" transform="rotate(' + a + ' 12 12)"/>'; }).join('') : '<path d="M17 14.5A6.5 6.5 0 019.5 7a6.5 6.5 0 107.5 7.5z" fill="url(#mg)"/>';
      var g = '<defs><linearGradient id="sg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ffe27a"/><stop offset="1" stop-color="#ff9d2e"/></linearGradient><linearGradient id="cg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#f4f7fb"/><stop offset="1" stop-color="#aebccd"/></linearGradient><linearGradient id="mg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#fff6d6"/><stop offset="1" stop-color="#c9c3a4"/></linearGradient></defs>';
      var inner = '';
      if (kind === 'sun') inner = sun;
      else if (kind === 'part') inner = '<g transform="translate(-3 -4) scale(.78)">' + sun + '</g><g transform="translate(2 2) scale(.82)">' + CLOUD + '</g>';
      else if (kind === 'cloud') inner = CLOUD;
      else if (kind === 'fog') inner = '<g transform="translate(0 -2)">' + CLOUD + '</g><g stroke="#aebccd" stroke-width="1.6" stroke-linecap="round"><path d="M5 20h14M7 23h10" opacity=".8"/></g>';
      else if (kind === 'rain') inner = '<g transform="translate(0 -3)">' + CLOUD + '</g><g stroke="#5ab0ff" stroke-width="1.8" stroke-linecap="round"><path d="M8 20l-1 3M12.5 20l-1 3M17 20l-1 3"/></g>';
      else if (kind === 'snow') inner = '<g transform="translate(0 -3)">' + CLOUD + '</g><g fill="#e9f3ff"><circle cx="8" cy="21" r="1.2"/><circle cx="12.5" cy="22.4" r="1.2"/><circle cx="17" cy="21" r="1.2"/></g>';
      else inner = '<g transform="translate(0 -3)">' + CLOUD + '</g><path d="M12.8 16.5l-3 4.2h2.4l-1 3.3 3.8-4.8h-2.4z" fill="#ffd34d"/>';
      return '<svg width="' + s + '" height="' + s + '" viewBox="0 0 24 24" aria-hidden="true">' + g + inner + '</svg>';
    }
    function t(n, F) { return Math.round(n) + '°'; }
    function hour(iso) { return iso.slice(11, 13); }
    function day(iso) { var d = new Date(iso + 'T12:00:00'); return d.toLocaleDateString(undefined, { weekday: 'short' }); }
    function empty(msg, hint) { root.innerHTML = '<div class="empty w-fade"><div class="ei">' + icon('part', true, 48) + '</div><div class="et"></div><div class="w-dim eh"></div></div>'; root.querySelector('.et').textContent = msg; root.querySelector('.eh').textContent = hint || ''; }
    function draw(d, place) {
      var c = d.current, h = d.hourly, dl = d.daily, i = info(c.weather_code);
      var now = c.time, start = 0;
      for (var k = 0; k < h.time.length; k++) { if (h.time[k] >= now) { start = k; break; } }
      var hours = '';
      for (var j = 0; j < 7; j++) {
        var idx = start + j * 2; if (idx >= h.time.length) break;
        var hr = +hour(h.time[idx]);
        var isDay = hr >= 6 && hr < 21;
        hours += '<div class="hr"><span class="w-dim">' + (j === 0 ? 'Now' : hour(h.time[idx])) + '</span>' + icon(info(h.weather_code[idx])[1], isDay, 22) + '<b>' + t(h.temperature_2m[idx]) + '</b></div>';
      }
      var lo = Math.min.apply(null, dl.temperature_2m_min), hi = Math.max.apply(null, dl.temperature_2m_max), span = Math.max(1, hi - lo);
      var days = '';
      for (var n = 0; n < Math.min(4, dl.time.length); n++) {
        var a = dl.temperature_2m_min[n], b = dl.temperature_2m_max[n];
        days += '<div class="dy"><span class="dn">' + (n === 0 ? 'Today' : day(dl.time[n])) + '</span>' + icon(info(dl.weather_code[n])[1], true, 20) + '<span class="w-dim lo">' + t(a) + '</span><span class="bar"><i style="left:' + ((a - lo) / span * 100) + '%;width:' + Math.max(8, (b - a) / span * 100) + '%"></i></span><span class="hi">' + t(b) + '</span></div>';
      }
      root.innerHTML = '<div class="top w-fade"><div class="ic">' + icon(i[1], !!c.is_day, 58) + '</div><div class="tm">' + t(c.temperature_2m) + '</div><div class="meta"><div class="cond"></div><div class="w-dim sm"></div><div class="w-dim sm wnd"></div></div></div>' +
        '<div class="hrs w-fade">' + hours + '</div><div class="dys w-fade">' + days + '</div><div class="cr w-dim"><a data-u="https://open-meteo.com/">Weather data by Open-Meteo.com</a></div>';
      root.querySelector('.cond').textContent = i[0] + ' · ' + place.name.split(',')[0];
      root.querySelector('.sm').textContent = 'Feels like ' + t(c.apparent_temperature);
      root.querySelector('.wnd').textContent = 'Wind ' + Math.round(c.wind_speed_10m) + ' ' + (d.current_units && d.current_units.wind_speed_10m ? d.current_units.wind_speed_10m : 'km/h');
      var cr = root.querySelector('.cr a'); cr.addEventListener('click', function () { widget.openUrl(cr.dataset.u); });
      widget.resize(root.scrollHeight + 32);
    }
    function load() {
      return widget.getLocation().then(function (p) {
        if (!p) { empty('Pick a place', 'Customize, then Place: search your city.'); return; }
        var F = widget.options.units === 'Fahrenheit';
        var url = 'https://api.open-meteo.com/v1/forecast?latitude=' + p.lat + '&longitude=' + p.lon + '&current=temperature_2m,apparent_temperature,weather_code,wind_speed_10m,is_day&hourly=temperature_2m,weather_code&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=5&forecast_hours=16' + (F ? '&temperature_unit=fahrenheit&wind_speed_unit=mph' : '');
        return widget.fetch(url).then(function (r) { draw(r.json(), p); });
      }).catch(function (e) { empty('No weather right now', String(e && e.message || e).slice(0, 90)); });
    }
    widget.every(15 * 60 * 1000, load);
    widget.onOptions(load);
  }
  var WEATHER_HTML = '<style>body{padding:14px 16px}.top{display:flex;align-items:center;gap:12px}.ic{flex:none;filter:drop-shadow(0 6px 10px rgba(0,0,0,.25))}.tm{font:200 56px/1 var(--font-display);letter-spacing:-.04em}.meta{min-width:0}.cond{font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.sm{font-size:12px}' +
    '.hrs{display:flex;justify-content:space-between;margin:14px 0 8px;padding:10px 4px;border-radius:14px;background:var(--t-hover)}.hr{display:flex;flex-direction:column;align-items:center;gap:3px;font-size:11.5px}.hr b{font-weight:600}' +
    '.dy{display:grid;grid-template-columns:44px 24px 30px 1fr 30px;align-items:center;gap:6px;height:27px;font-size:13px}.dn{font-weight:500}.lo{text-align:right}.bar{position:relative;height:5px;border-radius:3px;background:var(--t-hover-hi)}.bar i{position:absolute;top:0;bottom:0;border-radius:3px;background:linear-gradient(90deg,#5ab0ff,var(--t-accent))}.hi{text-align:right;font-weight:600}' +
    '.cr{margin-top:6px;font-size:10.5px;text-align:right}.cr a{cursor:pointer;color:inherit;opacity:.7}.empty{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;text-align:center;gap:6px}.et{font:600 15px var(--font-display)}.eh{font-size:12px}</style><div id="root"></div>';

  /* ----------------------------------------------------------------------------------------------- notes */
  function notesJs() {
    var ta = document.getElementById('ta'), st = document.getElementById('st'), timer = 0, loaded = false;
    widget.storage.get('text', '').then(function (t) { ta.value = t; loaded = true; });
    ta.addEventListener('input', function () {
      if (!loaded) return;
      st.textContent = 'Saving...'; clearTimeout(timer);
      timer = setTimeout(function () { widget.storage.set('text', ta.value.slice(0, 40000)).then(function () { st.textContent = 'Saved'; setTimeout(function () { st.textContent = ''; }, 1200); }, function (e) { st.textContent = e.message; }); }, 500);
    });
    function size() { ta.style.fontSize = (widget.options.fontSize || 14) + 'px'; }
    widget.ready.then(size); widget.onOptions(size);
  }
  var NOTES_HTML = '<style>body{padding:14px 16px 12px;display:flex;flex-direction:column}.h{display:flex;justify-content:space-between;align-items:baseline}textarea{flex:1;resize:none;border:0;background:transparent;padding:0;border-radius:0;line-height:1.55;user-select:text;width:100%}textarea:focus{border:0}#st{font-size:11px;color:var(--t-dim)}</style><div class="h"><p class="w-title">Notes</p><span id="st"></span></div><textarea id="ta" spellcheck="false" placeholder="Type anything. It stays on this PC."></textarea>';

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
    widget.storage.get('items', []).then(function (v) { list = Array.isArray(v) ? v.filter(function (i) { return i && typeof i.t === 'string'; }).slice(0, 200) : []; draw(); });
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

  /* ------------------------------------------------------------------------------------------ hacker news */
  function hnJs() {
    var ul = document.getElementById('ul');
    function host(u) { try { return new URL(u).hostname.replace(/^www\./, ''); } catch (e) { return 'news.ycombinator.com'; } }
    function load() {
      return widget.fetch('https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=' + (widget.options.count || 8)).then(function (r) {
        var hits = r.json().hits || [];
        ul.innerHTML = '';
        hits.forEach(function (h, i) {
          var url = h.url || ('https://news.ycombinator.com/item?id=' + h.objectID);
          var li = document.createElement('li'); li.className = 'w-fade'; li.style.animationDelay = i * 30 + 'ms';
          var a = document.createElement('a'); a.className = 'ti'; a.textContent = h.title; a.addEventListener('click', function () { widget.openUrl(url); });
          var m = document.createElement('div'); m.className = 'mt w-dim'; m.textContent = host(h.url) + ' · ' + h.points + ' points · ' + h.num_comments + ' comments';
          li.appendChild(a); li.appendChild(m); ul.appendChild(li);
        });
        document.getElementById('err').textContent = '';
      }).catch(function (e) { document.getElementById('err').textContent = 'Could not load: ' + String(e.message || e).slice(0, 80); });
    }
    widget.every(10 * 60 * 1000, load); widget.onOptions(load);
  }
  var HN_HTML = '<style>body{display:flex;flex-direction:column}#ul{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -4px;padding:0 4px}.ti{display:block;font-weight:500;line-height:1.3;color:var(--t-text);text-decoration:none;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}.ti:hover{color:var(--t-accent-ink);text-decoration:none}.mt{font-size:11.5px;margin-top:2px}#err{color:var(--t-danger);font-size:12px}</style><p class="w-title">Hacker News</p><div id="err"></div><ul id="ul" class="w-list"></ul>';

  /* ------------------------------------------------------------------------------------------- currency */
  function currencyJs() {
    var rows = document.getElementById('rows');
    function load() {
      var base = String(widget.options.base || 'EUR').toUpperCase().replace(/[^A-Z]/g, '').slice(0, 3) || 'EUR';
      var syms = String(widget.options.quotes || 'USD,NOK,GBP,SEK').toUpperCase().replace(/[^A-Z,]/g, '').split(',').filter(function (s) { return s.length === 3 && s !== base; }).slice(0, 6);
      if (!syms.length) { rows.textContent = 'Add currencies in the options.'; return; }
      return widget.fetch('https://api.frankfurter.dev/v1/latest?base=' + base + '&symbols=' + syms.join(',')).then(function (r) {
        var d = r.json(); rows.innerHTML = '';
        document.getElementById('sub').textContent = '1 ' + base + ' · ' + d.date;
        syms.forEach(function (s, i) {
          if (d.rates[s] == null) return;
          var row = document.createElement('div'); row.className = 'rw w-fade'; row.style.animationDelay = i * 40 + 'ms';
          row.innerHTML = '<span class="cc"></span><span class="w-grow"></span><b></b>';
          row.children[0].textContent = s; row.children[2].textContent = d.rates[s].toLocaleString(undefined, { maximumFractionDigits: d.rates[s] < 10 ? 4 : 2 });
          rows.appendChild(row);
        });
      }).catch(function (e) { rows.textContent = 'Could not load: ' + String(e.message || e).slice(0, 80); });
    }
    widget.every(60 * 60 * 1000, load); widget.onOptions(load);
  }
  var CURRENCY_HTML = '<style>.h{display:flex;justify-content:space-between;align-items:baseline}.h p{margin:0 0 8px}#sub{font-size:11.5px;color:var(--t-dim)}.rw{display:flex;align-items:center;gap:10px;height:30px;border-top:1px solid var(--t-divider)}.rw:first-child{border:0}.cc{font-weight:600;font-size:12px;letter-spacing:.06em;padding:3px 8px;border-radius:8px;background:var(--t-hover)}.rw b{font:500 16px var(--font-display);font-variant-numeric:tabular-nums}</style><div class="h"><p class="w-title">Exchange rates</p><span id="sub"></span></div><div id="rows"></div>';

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

  var BUILTIN = {
    weather: def('weather', 'Weather', '☀', 'Now, the next hours and four days, for the place you chose (Open-Meteo).', { min: S(3, 4), default: S(4, 5), max: S(6, 8) },
      [{ key: 'units', type: 'select', label: 'Units', choices: ['Celsius', 'Fahrenheit'], default: 'Celsius' }], ['host_fetch', 'location', 'open_url'], ['api.open-meteo.com'], WEATHER_HTML, weatherJs, { refresh: 15 }),
    notes: def('notes', 'Notes', '✎', 'A page to write on. It stays on this PC.', { min: S(2, 3), default: S(4, 5), max: S(12, 12) },
      [{ key: 'fontSize', type: 'number', label: 'Text size', min: 11, max: 22, default: 14 }], ['storage'], [], NOTES_HTML, notesJs),
    todo: def('todo', 'To-do', '✓', 'A short list with a progress bar.', { min: S(3, 4), default: S(4, 5), max: S(8, 12) }, [], ['storage'], [], TODO_HTML, todoJs),
    quote: def('quote', 'Quote of the day', '“', 'One line to start the day. Works offline.', { min: S(3, 2), default: S(4, 3), max: S(12, 5) }, [], [], [], QUOTE_HTML, quoteJs),
    hackernews: def('hackernews', 'Hacker News', 'Y', 'The front page, refreshed every ten minutes.', { min: S(3, 4), default: S(4, 5), max: S(8, 12) },
      [{ key: 'count', type: 'select', label: 'Stories', choices: ['5', '8', '10', '15'], default: '8' }], ['host_fetch', 'open_url'], ['hn.algolia.com'], HN_HTML, hnJs, { refresh: 10 }),
    currency: def('currency', 'Exchange rates', '€', 'Daily rates from the European Central Bank (Frankfurter).', { min: S(3, 3), default: S(4, 4), max: S(6, 6) },
      [{ key: 'base', type: 'text', label: 'From', default: 'EUR' }, { key: 'quotes', type: 'text', label: 'To (comma list)', default: 'USD,NOK,GBP,SEK' }], ['host_fetch'], ['api.frankfurter.dev'], CURRENCY_HTML, currencyJs, { refresh: 60 }),
    sunmoon: def('sunmoon', 'Sun and moon', '☽', 'Sunrise, sunset, day length and the moon, computed on this PC.', { min: S(3, 3), default: S(4, 3), max: S(6, 5) }, [], ['location'], [], SUNMOON_HTML, sunmoonJs),
    shopsearch: def('shopsearch', 'Shop search', '⌕', 'Search Prisjakt, Amazon, FINN and more from here. Opens the shop in a tab; nothing is read from them.', { min: S(3, 3), default: S(4, 4), max: S(8, 8) },
      [], ['storage', 'open_url'], [], SHOP_HTML, shopJs),
    countdown: def('countdown', 'Countdown', '⏳', 'Days to a date that matters to you.', { min: S(2, 2), default: S(4, 3), max: S(8, 5) },
      [{ key: 'label', type: 'text', label: 'Label', default: 'New year' }, { key: 'date', type: 'text', label: 'Date (YYYY-MM-DD)', default: '' }], [], [], COUNTDOWN_HTML, countdownJs),
    worldclock: def('worldclock', 'World clock', '◷', 'Time in a few cities.', { min: S(3, 3), default: S(4, 4), max: S(6, 6) },
      [{ key: 'zones', type: 'text', label: 'Cities (Name=Zone)', default: 'Oslo=Europe/Oslo,London=Europe/London,New York=America/New_York,Tokyo=Asia/Tokyo' }, { key: 'h24', type: 'toggle', label: '24-hour time', default: true }], [], [], WORLD_HTML, worldJs)
  };
  var BUILTIN_ORDER = ['weather', 'notes', 'todo', 'hackernews', 'shopsearch', 'currency', 'sunmoon', 'worldclock', 'countdown', 'quote'];

  /* ----------------------------------------------------------------------------------- editor templates */
  var TEMPLATES = [
    { id: 'hello', name: 'Hello', desc: 'The smallest widget: a page and a line of script.',
      manifest: { id: 'hello', name: 'Hello', version: '1.0.0', description: 'Says hello.', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 } }, options: [{ key: 'name', type: 'text', label: 'Name', default: 'there' }], permissions: [], hosts: [] },
      html: '<div class="w-col" style="height:100%;justify-content:center;text-align:center">\n  <div class="w-big" id="msg">Hello</div>\n  <div class="w-dim">Edit me in the code editor.</div>\n</div>',
      js: 'function show() {\n  document.getElementById(\'msg\').textContent = \'Hello, \' + (widget.options.name || \'there\');\n}\nwidget.ready.then(show);\nwidget.onOptions(show);\n' },
    { id: 'clock', name: 'Clock', desc: 'A big clock that follows the theme.',
      manifest: { id: 'clock', name: 'Clock', version: '1.0.0', description: 'A clock.', size: { min: { w: 2, h: 2 }, default: { w: 4, h: 3 } }, options: [{ key: 'h24', type: 'toggle', label: '24-hour time', default: true }], permissions: [], hosts: [] },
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
