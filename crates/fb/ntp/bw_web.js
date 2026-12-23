/* Flare new tab: the built-in widgets that read from the web (look N3). Each one is a manifest, a page and a script on the
 * widget SDK, exactly like a widget the person writes. They name the hosts they call; the person approves them when the
 * widget is added; the app does every request (https only, public addresses only, no cookies). A widget with no network
 * shows its last good data with its time (widget.cached). */
(function (root) {
  'use strict';

  function build(H) {
    var def = H.def, S = H.S;

    /* ------------------------------------------------------------------------------------------ weather */
    function weatherJs() {
      var root = document.getElementById('root'), sceneEl = document.getElementById('scene');
      var CODES = { 0: ['Clear', 'sun'], 1: ['Mostly clear', 'sun'], 2: ['Partly cloudy', 'part'], 3: ['Overcast', 'cloud'], 45: ['Fog', 'fog'], 48: ['Rime fog', 'fog'], 51: ['Light drizzle', 'rain'], 53: ['Drizzle', 'rain'], 55: ['Heavy drizzle', 'rain'], 56: ['Freezing drizzle', 'rain'], 57: ['Freezing drizzle', 'rain'], 61: ['Light rain', 'rain'], 63: ['Rain', 'rain'], 65: ['Heavy rain', 'rain'], 66: ['Freezing rain', 'rain'], 67: ['Freezing rain', 'rain'], 71: ['Light snow', 'snow'], 73: ['Snow', 'snow'], 75: ['Heavy snow', 'snow'], 77: ['Snow grains', 'snow'], 80: ['Showers', 'rain'], 81: ['Showers', 'rain'], 82: ['Heavy showers', 'rain'], 85: ['Snow showers', 'snow'], 86: ['Snow showers', 'snow'], 95: ['Thunderstorm', 'storm'], 96: ['Thunderstorm, hail', 'storm'], 99: ['Thunderstorm, hail', 'storm'] };
      function info(code) { return CODES[code] || ['Unknown', 'cloud']; }
      var CLOUD = '<path d="M7 19a4.5 4.5 0 01-.4-9A6 6 0 0118 8.6 4.8 4.8 0 0117.5 19z" fill="url(#cg)"/>';
      var DEFS = '<defs><linearGradient id="sg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ffe27a"/><stop offset="1" stop-color="#ff9d2e"/></linearGradient><linearGradient id="cg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#f7f9fc"/><stop offset="1" stop-color="#a9b8cb"/></linearGradient><linearGradient id="mg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#fff6d6"/><stop offset="1" stop-color="#c9c3a4"/></linearGradient></defs>';
      function icon(kind, day, size) {
        var sun = day ? '<circle cx="12" cy="12" r="5" fill="url(#sg)"/>' + [0, 45, 90, 135, 180, 225, 270, 315].map(function (a) { return '<rect x="11.2" y="1.6" width="1.6" height="3.4" rx=".8" fill="#ffc94d" transform="rotate(' + a + ' 12 12)"/>'; }).join('') : '<path d="M17 14.5A6.5 6.5 0 019.5 7a6.5 6.5 0 107.5 7.5z" fill="url(#mg)"/>';
        var inner;
        if (kind === 'sun') inner = sun;
        else if (kind === 'part') inner = '<g transform="translate(-3 -4) scale(.78)">' + sun + '</g><g transform="translate(2 2) scale(.82)">' + CLOUD + '</g>';
        else if (kind === 'cloud') inner = CLOUD;
        else if (kind === 'fog') inner = '<g transform="translate(0 -2)">' + CLOUD + '</g><g stroke="#aebccd" stroke-width="1.6" stroke-linecap="round"><path d="M5 20h14M7 23h10" opacity=".8"/></g>';
        else if (kind === 'rain') inner = '<g transform="translate(0 -3)">' + CLOUD + '</g><g stroke="#5ab0ff" stroke-width="1.8" stroke-linecap="round"><path d="M8 20l-1 3M12.5 20l-1 3M17 20l-1 3"/></g>';
        else if (kind === 'snow') inner = '<g transform="translate(0 -3)">' + CLOUD + '</g><g fill="#e9f3ff"><circle cx="8" cy="21" r="1.2"/><circle cx="12.5" cy="22.4" r="1.2"/><circle cx="17" cy="21" r="1.2"/></g>';
        else inner = '<g transform="translate(0 -3)">' + CLOUD + '</g><path d="M12.8 16.5l-3 4.2h2.4l-1 3.3 3.8-4.8h-2.4z" fill="#ffd34d"/>';
        return '<svg width="' + size + '" height="' + size + '" viewBox="0 0 24 24" aria-hidden="true" style="filter:drop-shadow(0 1px 1.5px rgba(30,45,70,.45))">' + inner + '</svg>';
      }
      document.getElementById('defsHost').innerHTML = '<svg width="0" height="0" style="position:absolute">' + DEFS + '</svg>';
      function t(n) { return Math.round(n) + '°'; }
      function dayName(iso) { return new Date(iso + 'T12:00:00').toLocaleDateString(undefined, { weekday: 'short' }); }

      /* the scene behind the card: a sky wash and weather that moves (CSS only, paused while hidden) */
      var sceneKey = '';
      function rnd(a, b) { return a + Math.random() * (b - a); }
      function setScene(kind, day) {
        var key = kind + (day ? 'd' : 'n'); if (key === sceneKey) return; sceneKey = key;
        var h = '<div class="sky ' + (day ? 'day' : 'night') + ' k-' + kind + '"></div>';
        if (!day && (kind === 'sun' || kind === 'part')) { for (var s = 0; s < 26; s++) h += '<i class="star" style="left:' + rnd(2, 98).toFixed(1) + '%;top:' + rnd(2, 58).toFixed(1) + '%;animation-delay:' + rnd(0, 4).toFixed(1) + 's;scale:' + rnd(.5, 1.2).toFixed(2) + '"></i>'; }
        if (day && (kind === 'sun' || kind === 'part')) h += '<div class="sunball"></div><div class="rays"></div>';
        if (kind === 'part' || kind === 'cloud' || kind === 'rain' || kind === 'snow' || kind === 'storm' || kind === 'fog') {
          var n = kind === 'cloud' || kind === 'rain' || kind === 'storm' || kind === 'snow' ? 4 : 2;
          for (var c = 0; c < n; c++) h += '<i class="cl" style="top:' + (c * 9 + rnd(-2, 4)).toFixed(1) + '%;width:' + rnd(90, 170).toFixed(0) + 'px;height:' + rnd(26, 44).toFixed(0) + 'px;animation-duration:' + rnd(46, 90).toFixed(0) + 's;animation-delay:-' + rnd(0, 60).toFixed(0) + 's;opacity:' + rnd(.25, .5).toFixed(2) + '"></i>';
        }
        if (kind === 'rain' || kind === 'storm') { for (var d = 0; d < 34; d++) h += '<i class="drop" style="left:' + rnd(-5, 100).toFixed(1) + '%;animation-delay:-' + rnd(0, 1.2).toFixed(2) + 's;animation-duration:' + rnd(.6, 1.0).toFixed(2) + 's;height:' + rnd(12, 22).toFixed(0) + 'px"></i>'; }
        if (kind === 'snow') { for (var f = 0; f < 30; f++) h += '<i class="flake" style="left:' + rnd(0, 100).toFixed(1) + '%;animation-delay:-' + rnd(0, 9).toFixed(1) + 's;animation-duration:' + rnd(5, 10).toFixed(1) + 's;width:' + rnd(3, 6).toFixed(1) + 'px;height:' + rnd(3, 6).toFixed(1) + 'px"></i>'; }
        if (kind === 'storm') h += '<div class="bolt"></div>';
        if (kind === 'fog') h += '<div class="fogband" style="top:30%"></div><div class="fogband b2" style="top:48%"></div>';
        sceneEl.innerHTML = h;
      }
      widget.onVisible(function (v) { document.body.classList.toggle('paused', !v); });

      function place() {
        var city = String(widget.options.city || '').trim();
        if (!city) return widget.getLocation();
        var key = widget.storageKey('place:' + city.toLowerCase());
        return widget.storage.get(key, null).then(function (p) {
          if (p) return p;
          return widget.searchPlace(city).then(function (list) {
            if (!list.length) throw new Error('No place called "' + city.slice(0, 30) + '"');
            widget.storage.set(key, list[0]);
            return list[0];
          });
        });
      }
      function draw(d, p, stale, at) {
        var c = d.current, h = d.hourly, dl = d.daily, i = info(c.weather_code), day = !!c.is_day;
        setScene(i[1], day);
        var start = 0; for (var k = 0; k < h.time.length; k++) { if (h.time[k] >= c.time) { start = k; break; } }
        var hours = '';
        for (var j = 0; j < 8; j++) {
          var idx = start + j * 2; if (idx >= h.time.length) break;
          var hr = +h.time[idx].slice(11, 13), isDay = hr >= 6 && hr < 21, pp = h.precipitation_probability ? h.precipitation_probability[idx] : 0;
          hours += '<div class="hr"><span class="dim">' + (j === 0 ? 'Now' : h.time[idx].slice(11, 13)) + '</span>' + icon(info(h.weather_code[idx])[1], isDay, 24) + '<b>' + t(h.temperature_2m[idx]) + '</b><em>' + (pp >= 20 ? pp + '%' : '') + '</em></div>';
        }
        var lo = Math.min.apply(null, dl.temperature_2m_min), hi = Math.max.apply(null, dl.temperature_2m_max), span = Math.max(1, hi - lo), days = '';
        for (var n = 0; n < Math.min(7, dl.time.length); n++) {
          var a = dl.temperature_2m_min[n], b = dl.temperature_2m_max[n], pr = dl.precipitation_probability_max ? dl.precipitation_probability_max[n] : 0;
          days += '<div class="dy"><span class="dn">' + (n === 0 ? 'Today' : dayName(dl.time[n])) + '</span>' + icon(info(dl.weather_code[n])[1], true, 22) + '<span class="pr">' + (pr >= 20 ? pr + '%' : '') + '</span><span class="dim lo">' + t(a) + '</span><span class="bar"><i style="left:' + ((a - lo) / span * 100).toFixed(1) + '%;width:' + Math.max(10, (b - a) / span * 100).toFixed(1) + '%"></i></span><span class="hi">' + t(b) + '</span></div>';
        }
        var unitW = d.current_units && d.current_units.wind_speed_10m === 'mph' ? 'mph' : 'km/h';
        root.innerHTML = '<div class="place"><span class="pn"></span><span class="upd dim"></span></div>' +
          '<div class="top w-fade"><div class="ic">' + icon(i[1], day, 62) + '</div><div class="tm">' + t(c.temperature_2m) + '</div><div class="meta"><div class="cond"></div><div class="dim sm hl"></div><div class="dim sm fl"></div></div></div>' +
          '<div class="chips w-fade"><span class="w-chip">Wind ' + Math.round(c.wind_speed_10m) + ' ' + unitW + '</span><span class="w-chip">Humidity ' + Math.round(c.relative_humidity_2m) + '%</span>' + (c.precipitation > 0 ? '<span class="w-chip">Rain ' + Number(c.precipitation).toFixed(1) + ' mm</span>' : '') + '</div>' +
          '<div class="hrs w-fade">' + hours + '</div><div class="dys w-fade">' + days + '</div>' +
          '<div class="w-foot"><span class="stl"></span><a id="cr">Weather data by Open-Meteo.com</a></div>';
        root.querySelector('.pn').textContent = p.name.split(',')[0] + (p.name.split(',').length > 2 ? ', ' + p.name.split(',').slice(-1)[0].trim() : '');
        root.querySelector('.cond').textContent = i[0];
        root.querySelector('.hl').textContent = 'High ' + t(dl.temperature_2m_max[0]) + '  ·  Low ' + t(dl.temperature_2m_min[0]);
        root.querySelector('.fl').textContent = 'Feels like ' + t(c.apparent_temperature);
        root.querySelector('.stl').textContent = stale ? widget.ui.stale(at) : '';
        root.querySelector('.upd').textContent = '';
        document.getElementById('cr').addEventListener('click', function () { widget.openUrl('https://open-meteo.com/'); });
      }
      function load() {
        return place().then(function (p) {
          if (!p) { setScene('part', true); widget.ui.state(root, 'empty', 'Pick a place', 'Open Customize, then Appearance, and search your city under Place. Or type a city in this widget\'s options.'); return; }
          var F = widget.options.units === 'Fahrenheit';
          var url = 'https://api.open-meteo.com/v1/forecast?latitude=' + p.lat + '&longitude=' + p.lon + '&current=temperature_2m,apparent_temperature,weather_code,wind_speed_10m,relative_humidity_2m,precipitation,is_day&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=7&forecast_hours=17' + (F ? '&temperature_unit=fahrenheit&wind_speed_unit=mph' : '');
          return widget.cached('wx:' + p.lat + ',' + p.lon + (F ? 'F' : 'C'), function () { return widget.fetch(url).then(function (r) { return r.json(); }); }).then(function (r) { draw(r.data, p, r.stale, r.at); });
        }).catch(function (e) {
          setScene('cloud', true);
          var offline = /network|timed out|failed|host not found/i.test(String(e && e.message));
          widget.ui.state(root, offline ? 'offline' : 'error', offline ? 'No weather right now' : 'Weather did not load', String(e && e.message || e).slice(0, 90), { label: 'Try again', run: function () { widget.ui.state(root, 'loading'); load(); } });
        });
      }
      widget.ui.state(root, 'loading');
      widget.every(15 * 60 * 1000, load);
      widget.onOptions(load);
    }
    var WEATHER_HTML = '<style>' +
      'body{padding:0;overflow:hidden}#scene{position:absolute;inset:0;overflow:hidden;pointer-events:none;-webkit-mask-image:linear-gradient(180deg,#000 0,#000 34%,transparent 78%);mask-image:linear-gradient(180deg,#000 0,#000 34%,transparent 78%)}' +
      '.sky{position:absolute;inset:0;opacity:.85}.sky.day.k-sun,.sky.day.k-part{background:linear-gradient(180deg,rgba(74,163,255,.55),rgba(120,200,255,.18) 60%,transparent)}.sky.day.k-cloud,.sky.day.k-fog{background:linear-gradient(180deg,rgba(96,112,140,.66),rgba(96,112,140,.14) 70%,transparent)}.sky.day.k-rain,.sky.day.k-storm{background:linear-gradient(180deg,rgba(70,92,125,.7),rgba(70,92,125,.15) 70%,transparent)}.sky.day.k-snow{background:linear-gradient(180deg,rgba(88,112,150,.7),rgba(88,112,150,.14) 70%,transparent)}' +
      '.sky.night{background:linear-gradient(180deg,rgba(20,28,68,.8),rgba(40,40,100,.2) 70%,transparent)}' +
      '.sunball{position:absolute;right:14px;top:-26px;width:120px;height:120px;border-radius:50%;background:radial-gradient(circle,#fff6c8 0,#ffd66b 35%,rgba(255,190,70,.0) 70%);animation:pulse 5s ease-in-out infinite}.rays{position:absolute;right:-34px;top:-76px;width:220px;height:220px;border-radius:50%;background:repeating-conic-gradient(from 0deg,rgba(255,226,140,.20) 0 6deg,transparent 6deg 24deg);-webkit-mask-image:radial-gradient(circle,transparent 24%,#000 26%,transparent 70%);mask-image:radial-gradient(circle,transparent 24%,#000 26%,transparent 70%);animation:spin 70s linear infinite}' +
      '@keyframes pulse{50%{transform:scale(1.08);opacity:.85}}@keyframes spin{to{transform:rotate(360deg)}}' +
      '.cl{position:absolute;left:-30%;border-radius:40px;background:rgba(255,255,255,.42);filter:blur(8px);animation:drift linear infinite}@keyframes drift{to{transform:translateX(160vw)}}' +
      '.star{position:absolute;width:2px;height:2px;border-radius:50%;background:#fff;animation:tw 3s ease-in-out infinite}@keyframes tw{50%{opacity:.2}}' +
      '.drop{position:absolute;top:-24px;width:1.6px;border-radius:2px;background:linear-gradient(180deg,transparent,rgba(160,210,255,.9));transform:rotate(12deg);animation:fall linear infinite}@keyframes fall{to{transform:translate(-26px,260px) rotate(12deg)}}' +
      '.flake{position:absolute;top:-10px;border-radius:50%;background:#fff;opacity:.9;animation:snowf linear infinite}@keyframes snowf{50%{margin-left:14px}to{transform:translateY(270px);margin-left:-8px}}' +
      '.bolt{position:absolute;inset:0;background:rgba(220,230,255,.85);opacity:0;animation:flash 6s infinite}@keyframes flash{0%,90%,100%{opacity:0}91%{opacity:.7}92%{opacity:.05}93%{opacity:.55}95%{opacity:0}}' +
      '.fogband{position:absolute;left:-10%;width:120%;height:34px;background:linear-gradient(90deg,transparent,rgba(255,255,255,.35),transparent);filter:blur(10px);animation:fogm 14s ease-in-out infinite alternate}.fogband.b2{animation-duration:19s;animation-direction:alternate-reverse}@keyframes fogm{from{transform:translateX(-6%)}to{transform:translateX(6%)}}' +
      'body.paused *{animation-play-state:paused!important}' +
      '#root{position:relative;height:100%;padding:14px 16px 10px;display:flex;flex-direction:column;overflow:hidden}.place{display:flex;justify-content:space-between;font:600 13px var(--font);letter-spacing:.02em}' +
      '.top{display:flex;align-items:center;gap:12px;margin-top:6px}.ic{flex:none;filter:drop-shadow(0 8px 12px rgba(0,0,0,.3))}.tm{font:200 62px/1 var(--font-display);letter-spacing:-.045em}.meta{min-width:0;margin-left:auto;text-align:right;position:relative;z-index:2;text-shadow:0 1px 8px rgba(0,0,0,.55),0 0 2px rgba(0,0,0,.35)}.cond{font:600 15px var(--font-display);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.meta{text-shadow:0 1px 6px var(--t-ground-solid),0 0 2px var(--t-ground-solid)}.meta .dim{color:var(--t-text-soft)}.sm{font-size:12px}' +
      '.chips{display:flex;gap:6px;flex-wrap:wrap;margin-top:10px}' +
      '.hrs{display:flex;justify-content:space-between;margin:12px 0 6px;padding:9px 6px 7px;border-radius:16px;background:var(--t-hover);flex:none}.hr{display:flex;flex-direction:column;align-items:center;gap:2px;font-size:11.5px;min-width:30px}.hr b{font-weight:600}.hr em{font-style:normal;font-size:10px;color:#6db8ff;height:11px}' +
      '.dys{flex:1;min-height:0;overflow:hidden;margin-top:2px}.dy{display:grid;grid-template-columns:42px 24px 30px 30px 1fr 30px;align-items:center;gap:6px;height:28px;font-size:13px}.dn{font-weight:500}.pr{font-size:10.5px;color:color-mix(in srgb,#4aa3ff 70%,var(--t-text));text-align:right}.lo{text-align:right}.bar{position:relative;height:5px;border-radius:3px;background:var(--t-hover-hi)}.bar i{position:absolute;top:0;bottom:0;border-radius:3px;background:linear-gradient(90deg,#5ab0ff,#ffc94d,var(--t-accent))}.hi{text-align:right;font-weight:600}.dim{color:var(--t-dim)}' +
      '.w-foot a{cursor:pointer}.w-state{position:relative}' +
      '@media (max-height:420px){.dys{display:none}}@media (max-height:300px){.hrs,.chips{display:none}}' +
      '</style><div id="scene"></div><div id="defsHost"></div><div id="root"></div>';

    /* ------------------------------------------------------------------------------------------ location */
    function locationJs() {
      var root = document.getElementById('root'), tz = '', place = null, tick = 0;
      function fmtIn(zone, o) { try { return new Intl.DateTimeFormat(undefined, Object.assign({ timeZone: zone || undefined }, o)); } catch (e) { return new Intl.DateTimeFormat(undefined, o); } }
      function paint() {
        if (!place) return;
        var now = new Date(), f = fmtIn(tz, { hour: '2-digit', minute: '2-digit', hour12: widget.options.h24 === false }), g = fmtIn(tz, { weekday: 'long', day: 'numeric', month: 'long' });
        var el = document.getElementById('lt'); if (!el) return;
        el.textContent = f.format(now); document.getElementById('ld').textContent = g.format(now);
        var zname = ''; try { zname = (new Intl.DateTimeFormat('en', { timeZone: tz || undefined, timeZoneName: 'short' }).formatToParts(now).filter(function (p) { return p.type === 'timeZoneName'; })[0] || {}).value || ''; } catch (e) { /* none */ }
        document.getElementById('lz').textContent = (tz || 'your time zone') + (zname ? '  ·  ' + zname : '');
        var st = sunTimes(now, place.lat, place.lon), frac = 0.5, isDay = true;
        if (st.rise && st.set) { frac = (now - st.rise) / (st.set - st.rise); isDay = frac >= 0 && frac <= 1; }
        else isDay = st.polar === 'sun';
        var arc = document.getElementById('arc');
        if (arc) {
          var cl = Math.max(0, Math.min(1, frac)), ang = Math.PI * (1 - cl), cx = 100 + Math.cos(ang) * 84, cy = 92 - Math.sin(ang) * 80;
          var dot = document.getElementById('sd'); dot.setAttribute('cx', cx.toFixed(1)); dot.setAttribute('cy', cy.toFixed(1)); dot.style.opacity = isDay ? 1 : .25;
        }
        document.getElementById('lsun').textContent = isDay ? 'Daytime' : 'Night';
        var ff = function (d) { return fmtIn(tz, { hour: '2-digit', minute: '2-digit', hour12: widget.options.h24 === false }).format(d); };
        document.getElementById('lr').textContent = st.rise ? ff(st.rise) : (st.polar === 'sun' ? 'No sunset' : '-');
        document.getElementById('ls').textContent = st.set ? ff(st.set) : (st.polar === 'night' ? 'No sunrise' : '-');
        if (st.rise && st.set) { var len = (st.set - st.rise) / 3600000; document.getElementById('lday').textContent = Math.floor(len) + 'h ' + Math.round((len % 1) * 60) + 'm'; }
      }
      function build(p, how) {
        place = p;
        var parts = p.name.split(',').map(function (s) { return s.trim(); });
        root.innerHTML = '<div class="w-title">' + (how === 'approx' ? 'Approximate location' : 'Your place') + '</div><div class="nm"></div><div class="sub dim"></div>' +
          '<div class="tm w-fade"><b id="lt"></b></div><div id="ld" class="dim"></div><div id="lz" class="dim sm"></div>' +
          '<svg class="sunarc" viewBox="0 0 200 100" aria-hidden="true"><path id="arc" d="M16 92A84 84 0 0 1 184 92" fill="none" stroke="var(--t-hover-hi)" stroke-width="2" stroke-dasharray="3 5" stroke-linecap="round"/><path d="M4 92H196" stroke="var(--t-line)" stroke-width="1"/><circle id="sd" r="7" fill="#ffc94d" style="filter:drop-shadow(0 0 8px #ffb53d)"/></svg>' +
          '<div class="sun"><div><span class="dim">Sunrise</span><b id="lr"></b></div><div><span class="dim">Daylight</span><b id="lday"></b></div><div><span class="dim">Sunset</span><b id="ls"></b></div></div>' +
          '<div class="foot dim sm"><span id="lsun"></span><span class="co"></span></div>';
        root.querySelector('.nm').textContent = parts[0];
        root.querySelector('.sub').textContent = parts.slice(1).join(', ');
        root.querySelector('.co').textContent = p.lat.toFixed(2) + ', ' + p.lon.toFixed(2);
        if (widget.options.approx === true) {
          var b = document.createElement('button'); b.className = 'w-btn ghost ap'; b.textContent = 'Use my approximate location';
          b.addEventListener('click', ask); root.appendChild(b);
        }
        paint();
      }
      function ask() {
        var box = document.createElement('div'); box.className = 'ask w-fade';
        box.innerHTML = '<b>Send your IP address to ipwho.is?</b><p class="dim sm">This looks up roughly where your internet connection is (usually the town). It sends your IP address to ipwho.is, a third party, once. Nothing is saved there by Flare. The result is kept only in this widget.</p><div class="w-row"><button class="w-btn ghost" id="no">Cancel</button><button class="w-btn" id="yes">Send and look up</button></div>';
        root.appendChild(box);
        box.querySelector('#no').addEventListener('click', function () { box.remove(); });
        box.querySelector('#yes').addEventListener('click', function () {
          box.querySelector('#yes').textContent = 'Looking up...';
          widget.fetch('https://ipwho.is/').then(function (r) {
            var j = r.json(); if (!j || j.success === false || typeof j.latitude !== 'number') throw new Error('No answer');
            var p = { name: [j.city, j.region, j.country].filter(Boolean).join(', '), lat: Math.round(j.latitude * 100) / 100, lon: Math.round(j.longitude * 100) / 100 };
            widget.storage.set('approx', p); return start(p, 'approx');
          }).catch(function (e) { box.querySelector('p').textContent = 'That did not work: ' + String(e.message || e).slice(0, 80); box.querySelector('#yes').textContent = 'Try again'; });
        });
      }
      function start(p, how) {
        return widget.cached('tz:' + p.lat + ',' + p.lon, function () { return widget.fetch('https://api.open-meteo.com/v1/forecast?latitude=' + p.lat + '&longitude=' + p.lon + '&current=temperature_2m&forecast_days=1&timezone=auto').then(function (r) { return r.json().timezone; }); })
          .then(function (r) { tz = r.data || ''; }, function () { tz = ''; })
          .then(function () { build(p, how); clearInterval(tick); tick = setInterval(paint, 5000); });
      }
      function init() {
        return widget.storage.get('approx', null).then(function (ap) {
          return widget.getLocation().then(function (loc) {
            var p = widget.options.approx === true && ap ? ap : loc;
            if (!p) { widget.ui.state(root, 'empty', 'Pick a place', 'Open Customize, then Appearance, and search your city under Place.'); return; }
            return start(p, p === ap ? 'approx' : 'chosen');
          });
        });
      }
      widget.ui.state(root, 'loading');
      widget.ready.then(init); widget.onOptions(init);
      widget.onVisible(function (v) { clearInterval(tick); if (v) { paint(); tick = setInterval(paint, 5000); } });
    }
    var LOCATION_HTML = '<style>body{padding:16px 18px;overflow:hidden}#root{height:100%;display:flex;flex-direction:column;position:relative}.nm{font:600 28px/1.1 var(--font-display);letter-spacing:-.02em}.sub{font-size:13px;margin-top:2px}.tm{margin-top:10px}.tm b{font:200 52px/1 var(--font-display);letter-spacing:-.04em;font-variant-numeric:tabular-nums}#ld{margin-top:2px}.dim{color:var(--t-dim)}.sm{font-size:12px}.sunarc{width:100%;max-height:78px;margin-top:8px;overflow:visible}.sun{display:flex;justify-content:space-between;margin-top:4px;padding:8px 12px;border-radius:14px;background:var(--t-hover)}.sun div{display:flex;flex-direction:column;gap:2px;font-size:11px;text-align:center}.sun b{font:500 14px var(--font-display);font-variant-numeric:tabular-nums}.foot{display:flex;justify-content:space-between;margin-top:auto;padding-top:8px}.ap{margin-top:8px;height:30px;font-size:12px}.ask{position:absolute;inset:auto 0 0 0;padding:14px;border-radius:18px;background:var(--t-ground-solid);border:1px solid var(--t-line);box-shadow:0 20px 40px rgba(0,0,0,.4);display:flex;flex-direction:column;gap:8px}.ask p{margin:0}.ask .w-row{justify-content:flex-end}@media (max-height:360px){.sunarc,.sun{display:none}}</style><div id="root"></div>';

    /* ----------------------------------------------------------------------------------------------- hacker news */
    function hnJs() {
      var root = document.getElementById('root');
      function host(u) { try { return new URL(u).hostname.replace(/^www\./, ''); } catch (e) { return 'news.ycombinator.com'; } }
      function draw(hits, stale, at) {
        root.innerHTML = '<div class="hd"><p class="w-title">Hacker News</p><span class="dim sm"></span></div><ol class="w-list lst"></ol>';
        root.querySelector('.hd span').textContent = stale ? widget.ui.stale(at) : '';
        var ol = root.querySelector('ol');
        hits.forEach(function (h, i) {
          var url = h.url || ('https://news.ycombinator.com/item?id=' + h.objectID);
          var li = document.createElement('li'); li.className = 'w-fade'; li.style.animationDelay = i * 35 + 'ms';
          li.innerHTML = '<span class="rk"></span><div class="w-grow"><a class="ti"></a><div class="mt dim"></div></div><button class="cm" title="Open the discussion"></button>';
          li.querySelector('.rk').textContent = String(i + 1);
          var a = li.querySelector('.ti'); a.textContent = h.title; a.addEventListener('click', function () { widget.openUrl(url); });
          li.querySelector('.mt').textContent = host(h.url) + ' · ' + h.points + ' points';
          var cm = li.querySelector('.cm'); cm.textContent = String(h.num_comments); cm.addEventListener('click', function () { widget.openUrl('https://news.ycombinator.com/item?id=' + h.objectID); });
          ol.appendChild(li);
        });
      }
      function load() {
        return widget.cached('hn:' + (widget.options.count || 8), function () { return widget.fetch('https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=' + (widget.options.count || 8)).then(function (r) { return r.json().hits || []; }); })
          .then(function (r) { draw(r.data, r.stale, r.at); })
          .catch(function (e) { widget.ui.state(root, 'offline', 'Could not load', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(10 * 60 * 1000, load); widget.onOptions(load);
    }
    var HN_HTML = '<style>body{padding:14px 14px 8px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;align-items:baseline}.hd p{margin:0 0 6px 2px}.sm{font-size:11px}.dim{color:var(--t-dim)}.lst{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -6px;padding:0 6px}.lst li{display:flex;gap:10px;align-items:flex-start;padding:8px 0}.rk{width:18px;flex:none;font:600 12px var(--font-display);color:var(--t-accent-ink);text-align:right;padding-top:2px;opacity:.85}.ti{display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;font-weight:500;line-height:1.3;color:var(--t-text);text-decoration:none}.ti:hover{color:var(--t-accent-ink);text-decoration:none}.mt{font-size:11.5px;margin-top:2px}.cm{flex:none;border:0;border-radius:11px;min-width:34px;height:22px;padding:0 8px;background:var(--t-hover);color:var(--t-text-soft);font-size:11.5px;cursor:pointer;transition:background .2s}.cm:hover{background:var(--t-hover-hi)}</style><div id="root"></div>';

    /* ------------------------------------------------------------------------------------------------- news (RSS) */
    function rssJs() {
      var root = document.getElementById('root'), feeds = [], items = [], viewing = 'news', errs = {};
      var DEFAULTS = [{ n: 'BBC World', u: 'https://feeds.bbci.co.uk/news/world/rss.xml' }, { n: 'NRK', u: 'https://www.nrk.no/toppsaker.rss' }, { n: 'Ars Technica', u: 'https://feeds.arstechnica.com/arstechnica/index' }];
      function save() { return widget.storage.set('feeds', feeds); }
      function okFeeds(f) { return f.filter(function (x) { return x && typeof x.u === 'string' && /^https:\/\//.test(x.u); }).slice(0, 8); }
      function when(s) { var t = Date.parse(s); if (!t) return 0; return t; }
      function draw(stale, at) {
        root.innerHTML = '<div class="hd"><p class="w-title">News</p><span class="dim sm st"></span><button class="gear" title="Choose feeds" aria-label="Choose feeds">' + widget.ui.icon('list', 16) + '</button></div><ul class="w-list lst"></ul>';
        root.querySelector('.st').textContent = stale ? widget.ui.stale(at) : '';
        root.querySelector('.gear').addEventListener('click', function () { viewing = 'feeds'; drawFeeds(); });
        var ul = root.querySelector('ul');
        if (!items.length) { widget.ui.state(root.querySelector('.lst'), 'empty', 'No stories', 'Add a feed with the list button.'); }
        items.slice(0, +widget.options.count || 10).forEach(function (it, i) {
          var li = document.createElement('li'); li.className = 'w-fade'; li.style.animationDelay = i * 30 + 'ms';
          li.innerHTML = '<a class="ti"></a><div class="mt dim"><b class="src"></b><span class="ago"></span></div>';
          var a = li.querySelector('.ti'); a.textContent = it.title; a.addEventListener('click', function () { widget.openUrl(it.link); });
          li.querySelector('.src').textContent = it.src; li.querySelector('.ago').textContent = it.t ? ' · ' + widget.ui.ago(it.t) : '';
          ul.appendChild(li);
        });
        var bad = Object.keys(errs); if (bad.length) { var e = document.createElement('div'); e.className = 'ft dim'; e.textContent = bad.length + ' feed' + (bad.length > 1 ? 's' : '') + ' did not load: ' + bad.slice(0, 2).join(', '); root.appendChild(e); }
      }
      function drawFeeds() {
        root.innerHTML = '<div class="hd"><p class="w-title">Feeds</p><button class="w-btn ghost done">Done</button></div><ul class="w-list lst fl"></ul><div class="add"><input id="fu" placeholder="https://example.com/feed.xml" maxlength="300"><button class="w-btn" id="fa">Add</button></div><div class="ft dim" id="fm">Any public https feed. Flare reads it for you; the feed never sees your cookies.</div>';
        root.querySelector('.done').addEventListener('click', function () { viewing = 'news'; load(); });
        var ul = root.querySelector('.fl');
        feeds.forEach(function (f, i) {
          var li = document.createElement('li'); li.innerHTML = '<div class="w-grow"><b></b><div class="dim sm"></div></div><button class="x" aria-label="Remove">×</button>';
          li.querySelector('b').textContent = f.n; li.querySelector('.dim').textContent = widget.ui.host(f.u);
          li.querySelector('.x').addEventListener('click', function () { feeds.splice(i, 1); save(); drawFeeds(); });
          ul.appendChild(li);
        });
        var inp = root.querySelector('#fu'), msg = root.querySelector('#fm');
        function add() {
          var u = inp.value.trim(); if (!/^https:\/\/[^\s]+$/i.test(u)) { msg.textContent = 'That needs to be an https address.'; return; }
          if (feeds.length >= 8) { msg.textContent = 'Eight feeds at most.'; return; }
          msg.textContent = 'Checking the feed...';
          widget.feed.read(u).then(function (r) { feeds.push({ n: (r.title || widget.ui.host(u)).slice(0, 40), u: u }); save(); drawFeeds(); }, function (e) { msg.textContent = String(e.message || e).slice(0, 100); });
        }
        root.querySelector('#fa').addEventListener('click', add); inp.addEventListener('keydown', function (e) { if (e.key === 'Enter') add(); });
      }
      function load() {
        if (viewing !== 'news') return Promise.resolve();
        if (!feeds.length) { draw(false, 0); return Promise.resolve(); }
        errs = {};
        return Promise.all(feeds.map(function (f) {
          return widget.cached('feed:' + f.u.slice(-50), function () { return widget.feed.read(f.u); }).then(function (r) { return { f: f, r: r }; }, function (e) { errs[f.n] = 1; return null; });
        })).then(function (res) {
          items = []; var stale = false, at = 0;
          res.forEach(function (x) { if (!x) return; if (x.r.stale) { stale = true; at = at || x.r.at; } (x.r.data.items || []).forEach(function (it) { items.push({ title: it.title, link: it.link, src: x.f.n, t: when(it.date) }); }); });
          if (!res.some(Boolean)) throw new Error('No feed answered');
          items.sort(function (a, b) { return b.t - a.t; });
          // keep a spread: no more than 6 from one feed in the first screen
          draw(stale, at);
        }).catch(function (e) { widget.ui.state(root, 'offline', 'No news right now', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.storage.onChange('feeds', function () { widget.storage.get('feeds', null).then(function (f) { if (!Array.isArray(f)) return; feeds = okFeeds(f); if (viewing === 'feeds') { if (!document.getElementById('fu').value) drawFeeds(); } else load(); }); });
      widget.storage.get('feeds', null).then(function (f) { feeds = Array.isArray(f) ? okFeeds(f) : DEFAULTS.slice(); if (!Array.isArray(f)) save(); widget.every(15 * 60 * 1000, load); });
      widget.onOptions(load);
    }
    var RSS_HTML = '<style>body{padding:14px 14px 8px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;align-items:baseline;gap:8px}.hd p{margin:0 0 6px 2px}.hd .st{margin-left:auto}.gear{border:0;background:var(--t-hover);color:var(--t-text-soft);width:28px;height:26px;border-radius:9px;cursor:pointer;display:grid;place-items:center}.gear:hover{background:var(--t-hover-hi)}.sm{font-size:11px}.dim{color:var(--t-dim)}.lst{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -6px;padding:0 6px}.lst li{padding:9px 0}.ti{display:-webkit-box;-webkit-line-clamp:3;-webkit-box-orient:vertical;overflow:hidden;font-weight:500;line-height:1.3;color:var(--t-text);text-decoration:none}.ti:hover{color:var(--t-accent-ink);text-decoration:none}.mt{font-size:11.5px;margin-top:3px}.src{font-weight:600;color:var(--t-text-soft)}.ft{font-size:11.5px;padding-top:6px}.fl li{display:flex;align-items:center;gap:8px}.x{border:0;background:none;color:var(--t-dim);font-size:20px;cursor:pointer;width:28px;height:28px;border-radius:8px}.x:hover{background:var(--t-hover);color:var(--t-danger)}.add{display:flex;gap:8px;margin-top:8px}.add input{flex:1;min-width:0}.done{height:26px;margin-left:auto}</style><div id="root"></div>';

    /* ----------------------------------------------------------------------------------------------- github */
    function githubJs() {
      var root = document.getElementById('root');
      function n(x) { return x >= 10000 ? (x / 1000).toFixed(x >= 100000 ? 0 : 1) + 'k' : String(x); }
      function draw(r, rel, stale, at) {
        root.innerHTML = '<div class="hd"><span class="own"></span><span class="st dim"></span></div><a class="nm"></a><p class="ds"></p><div class="stats w-fade"><div><b class="s1"></b><span>Stars</span></div><div><b class="s2"></b><span>Forks</span></div><div><b class="s3"></b><span>Open issues</span></div></div><div class="rl"></div><div class="tags"></div>';
        root.querySelector('.own').textContent = r.owner.login; root.querySelector('.st').textContent = stale ? widget.ui.stale(at) : '';
        var a = root.querySelector('.nm'); a.textContent = r.name; a.addEventListener('click', function () { widget.openUrl(r.html_url); });
        root.querySelector('.ds').textContent = (r.description || 'No description').slice(0, 160);
        root.querySelector('.s1').textContent = n(r.stargazers_count); root.querySelector('.s2').textContent = n(r.forks_count); root.querySelector('.s3').textContent = n(r.open_issues_count);
        var rl = root.querySelector('.rl');
        if (rel && rel.tag_name) { rl.innerHTML = '<span class="dim">Latest release</span><b></b><span class="dim"></span>'; rl.children[1].textContent = rel.tag_name; rl.children[2].textContent = rel.published_at ? widget.ui.ago(Date.parse(rel.published_at)) : ''; rl.style.cursor = 'pointer'; rl.onclick = function () { widget.openUrl(rel.html_url); }; } else rl.remove();
        var tg = root.querySelector('.tags'); [r.language, r.license && r.license.spdx_id, r.archived ? 'Archived' : ''].filter(function (x) { return x && x !== 'NOASSERTION'; }).forEach(function (x) { var c = document.createElement('span'); c.className = 'w-chip'; c.textContent = x; tg.appendChild(c); });
      }
      function load() {
        var repo = String(widget.options.repo || '').trim();
        if (!/^[A-Za-z0-9_.-]{1,60}\/[A-Za-z0-9_.-]{1,100}$/.test(repo)) { widget.ui.state(root, 'empty', 'Choose a repository', 'Open the options and type owner/name, for example rust-lang/rust.'); return Promise.resolve(); }
        return widget.cached('gh:' + repo, function () {
          return widget.fetch('https://api.github.com/repos/' + repo).then(function (r) { var repoJson = r.json(); return widget.fetch('https://api.github.com/repos/' + repo + '/releases/latest').then(function (x) { return { r: repoJson, rel: x.json() }; }, function () { return { r: repoJson, rel: null }; }); });
        }).then(function (x) { draw(x.data.r, x.data.rel, x.stale, x.at); }).catch(function (e) { var m = String(e.message || e); widget.ui.state(root, /404/.test(m) ? 'empty' : 'error', /404/.test(m) ? 'No such repository' : 'GitHub did not answer', /403|429/.test(m) ? 'GitHub allows 60 reads an hour without an account. Try later.' : m.slice(0, 90), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(20 * 60 * 1000, load); widget.onOptions(load);
    }
    var GITHUB_HTML = '<style>body{padding:16px 18px;overflow:hidden}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;font-size:12px}.own{color:var(--t-dim);font-weight:500}.dim{color:var(--t-dim)}.nm{font:600 26px/1.15 var(--font-display);letter-spacing:-.02em;color:var(--t-text);cursor:pointer;margin-top:2px;overflow-wrap:anywhere}.nm:hover{color:var(--t-accent-ink);text-decoration:none}.ds{margin:6px 0 0;color:var(--t-text-soft);font-size:13px;display:-webkit-box;-webkit-line-clamp:3;-webkit-box-orient:vertical;overflow:hidden}.stats{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;margin-top:14px}.stats div{background:var(--t-hover);border-radius:14px;padding:10px 6px;text-align:center;display:flex;flex-direction:column;gap:2px}.stats b{font:300 24px/1 var(--font-display);letter-spacing:-.02em}.stats span{font-size:10.5px;color:var(--t-dim)}.rl{display:flex;align-items:center;gap:8px;margin-top:12px;padding:9px 12px;border-radius:12px;border:1px solid var(--t-line);font-size:12.5px}.rl b{color:var(--t-accent-ink)}.rl span:last-child{margin-left:auto}.tags{display:flex;gap:6px;margin-top:auto;flex-wrap:wrap}</style><div id="root"></div>';

    /* ----------------------------------------------------------------------------------------------- currency */
    function currencyJs() {
      var root = document.getElementById('root'), data = null, amount = 1;
      function fmt(v) { return v.toLocaleString(undefined, { maximumFractionDigits: v < 10 ? 4 : 2 }); }
      function draw(stale, at) {
        var base = data.base;
        root.innerHTML = '<div class="hd"><p class="w-title">Exchange rates</p><span class="dim sm"></span></div><label class="amt"><input id="am" type="number" min="0" step="any" value="' + amount + '"><b></b></label><div id="rows"></div><div class="w-foot"><span>European Central Bank</span><span id="dt"></span></div>';
        root.querySelector('.amt b').textContent = base; root.querySelector('.hd span').textContent = stale ? widget.ui.stale(at) : '';
        root.querySelector('#dt').textContent = data.date;
        var rows = root.querySelector('#rows');
        Object.keys(data.rates).forEach(function (s, i) {
          var sp = data.spark && data.spark[s] ? widget.ui.spark(data.spark[s], 70, 24, 2) : null;
          var up = sp && data.spark[s][data.spark[s].length - 1] >= data.spark[s][0];
          var row = document.createElement('div'); row.className = 'rw w-fade'; row.style.animationDelay = i * 40 + 'ms';
          row.innerHTML = '<span class="cc"></span><svg class="sp" viewBox="0 0 70 24" width="70" height="24">' + (sp ? '<path d="' + sp.area + '" fill="' + (up ? 'rgba(95,211,154,.16)' : 'rgba(255,138,122,.16)') + '"/><path d="' + sp.line + '" fill="none" stroke="' + (up ? '#5fd39a' : '#ff8a7a') + '" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>' : '') + '</svg><b class="v"></b>';
          row.children[0].textContent = s; row.querySelector('.v').textContent = fmt(data.rates[s] * amount);
          rows.appendChild(row);
        });
        var inp = root.querySelector('#am');
        inp.addEventListener('input', function () { var v = parseFloat(inp.value); amount = isFinite(v) && v >= 0 ? v : 0; var vs = rows.querySelectorAll('.v'); Object.keys(data.rates).forEach(function (s, i) { vs[i].textContent = fmt(data.rates[s] * amount); }); });
      }
      function load() {
        var base = String(widget.options.base || 'EUR').toUpperCase().replace(/[^A-Z]/g, '').slice(0, 3) || 'EUR';
        var syms = String(widget.options.quotes || 'USD,NOK,GBP,SEK').toUpperCase().replace(/[^A-Z,]/g, '').split(',').filter(function (s) { return s.length === 3 && s !== base; }).slice(0, 6);
        if (!syms.length) { widget.ui.state(root, 'empty', 'Add currencies', 'Open the options and list them, like USD,NOK,GBP.'); return Promise.resolve(); }
        function iso(d) { return d.toISOString().slice(0, 10); }
        return widget.cached('fx:' + base + syms.join(''), function () {
          var from = new Date(Date.now() - 30 * 86400000);
          return widget.fetch('https://api.frankfurter.dev/v1/latest?base=' + base + '&symbols=' + syms.join(',')).then(function (r) {
            var d = r.json();
            return widget.fetch('https://api.frankfurter.dev/v1/' + iso(from) + '..?base=' + base + '&symbols=' + syms.join(',')).then(function (h) {
              var series = h.json().rates || {}, days = Object.keys(series).sort(), spark = {};
              syms.forEach(function (s) { spark[s] = days.map(function (k) { return series[k][s]; }).filter(function (x) { return typeof x === 'number'; }); });
              d.spark = spark; return d;
            }, function () { return d; });
          });
        }).then(function (r) { data = { base: r.data.base || base, date: r.data.date, rates: r.data.rates, spark: r.data.spark }; draw(r.stale, r.at); })
          .catch(function (e) { widget.ui.state(root, 'offline', 'Rates did not load', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(60 * 60 * 1000, load); widget.onOptions(load);
    }
    var CURRENCY_HTML = '<style>body{padding:14px 16px 10px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;align-items:baseline}.hd p{margin:0 0 8px}.sm{font-size:11px}.dim{color:var(--t-dim)}.amt{display:flex;align-items:center;gap:8px;margin-bottom:6px}.amt input{width:100%;font:300 22px var(--font-display);border-radius:12px;padding:6px 12px}.amt b{font-size:12px;letter-spacing:.06em;color:var(--t-dim)}#rows{flex:1;overflow:auto;scrollbar-width:thin}.rw{display:flex;align-items:center;gap:10px;height:34px;border-top:1px solid var(--t-divider)}.rw:first-child{border:0}.cc{font-weight:600;font-size:12px;letter-spacing:.06em;padding:3px 8px;border-radius:8px;background:var(--t-hover);min-width:46px;text-align:center}.sp{margin-left:auto;flex:none}.v{font:500 16px var(--font-display);font-variant-numeric:tabular-nums;min-width:80px;text-align:right}</style><div id="root"></div>';

    /* ------------------------------------------------------------------------------------------------- crypto */
    function cryptoJs() {
      var root = document.getElementById('root'), SPOT = 'https://api.coinbase.com/v2/prices/';
      var NAMES = { BTC: 'Bitcoin', ETH: 'Ethereum', SOL: 'Solana', DOGE: 'Dogecoin', ADA: 'Cardano', XRP: 'XRP', LTC: 'Litecoin', DOT: 'Polkadot', AVAX: 'Avalanche', LINK: 'Chainlink' };
      var COLORS = { BTC: '#f7931a', ETH: '#7b8cff', SOL: '#14f195', DOGE: '#c2a633', ADA: '#3d7cff', XRP: '#9aa7b5', LTC: '#b8b8b8', DOT: '#e6007a', AVAX: '#e84142', LINK: '#2a5ada' };
      var hist = {};
      function money(v, cur) { try { return new Intl.NumberFormat(undefined, { style: 'currency', currency: cur, maximumFractionDigits: v < 1 ? 4 : v < 100 ? 2 : 0 }).format(v); } catch (e) { return v.toFixed(2) + ' ' + cur; } }
      function draw(rows, cur, stale, at) {
        root.innerHTML = '<div class="hd"><p class="w-title">Crypto</p><span class="dim sm"></span></div><div id="rows"></div><div class="w-foot"><span>Spot prices from Coinbase</span><span>' + cur + '</span></div>';
        root.querySelector('.hd span').textContent = stale ? widget.ui.stale(at) : '';
        var box = root.querySelector('#rows');
        rows.forEach(function (r, i) {
          var h = hist[r.sym] || [], sp = widget.ui.spark(h.map(function (x) { return x[1]; }), 90, 30, 2), first = h.length ? h[0][1] : r.price, ch = first ? (r.price - first) / first * 100 : 0, up = ch >= 0;
          var row = document.createElement('div'); row.className = 'rw w-fade'; row.style.animationDelay = i * 45 + 'ms';
          row.innerHTML = '<span class="coin"></span><div class="w-grow"><b class="n"></b><div class="dim sm s"></div></div><svg viewBox="0 0 90 30" width="90" height="30">' + (sp ? '<path d="' + sp.area + '" fill="' + (up ? 'rgba(95,211,154,.14)' : 'rgba(255,138,122,.14)') + '"/><path d="' + sp.line + '" fill="none" stroke="' + (up ? '#5fd39a' : '#ff8a7a') + '" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>' : '<path d="M2 15H88" stroke="var(--t-hover-hi)" stroke-dasharray="2 4"/>') + '</svg><div class="pc"><b class="p"></b><span class="ch"></span></div>';
          var coin = row.querySelector('.coin'); coin.textContent = r.sym.slice(0, 1); coin.style.background = COLORS[r.sym] || 'var(--t-accent)';
          row.querySelector('.n').textContent = NAMES[r.sym] || r.sym; row.querySelector('.s').textContent = r.sym;
          row.querySelector('.p').textContent = money(r.price, cur);
          var chEl = row.querySelector('.ch'); chEl.textContent = h.length > 2 ? (up ? '+' : '') + ch.toFixed(2) + '%' : ''; chEl.className = 'ch ' + (up ? 'w-down' : 'w-up');
          box.appendChild(row);
        });
      }
      function load() {
        var cur = String(widget.options.currency || 'USD').toUpperCase().replace(/[^A-Z]/g, '').slice(0, 3) || 'USD';
        var coins = String(widget.options.coins || 'BTC,ETH,SOL').toUpperCase().replace(/[^A-Z0-9,]/g, '').split(',').filter(function (s) { return s.length >= 2 && s.length <= 6; }).slice(0, 6);
        if (!coins.length) { widget.ui.state(root, 'empty', 'Add coins', 'Open the options and list them, like BTC,ETH,SOL.'); return Promise.resolve(); }
        return widget.cached('cx:' + cur + coins.join(''), function () {
          return Promise.all(coins.map(function (c) { return widget.fetch(SPOT + c + '-' + cur + '/spot').then(function (r) { return { sym: c, price: parseFloat(r.json().data.amount) }; }, function () { return null; }); })).then(function (all) { all = all.filter(function (x) { return x && isFinite(x.price); }); if (!all.length) throw new Error('No price answered'); return all; });
        }).then(function (r) {
          if (!r.stale) { var now = Date.now(); r.data.forEach(function (x) { var k = x.sym + cur, h = hist[k] = hist[k] || []; if (!h.length || now - h[h.length - 1][0] > 4 * 60000) h.push([now, x.price]); if (h.length > 60) h.shift(); hist[x.sym] = h; }); widget.storage.set('hist:' + cur, hist); }
          draw(r.data, cur, r.stale, r.at);
        }).catch(function (e) { widget.ui.state(root, 'offline', 'Prices did not load', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.ready.then(function () { var cur = String(widget.options.currency || 'USD').toUpperCase().slice(0, 3); return widget.storage.get('hist:' + cur, {}); }).then(function (h) { hist = h && typeof h === 'object' ? h : {}; widget.every(5 * 60 * 1000, load); });
      widget.onOptions(load);
    }
    var CRYPTO_HTML = '<style>body{padding:14px 16px 10px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;align-items:baseline}.hd p{margin:0 0 6px}.sm{font-size:11px}.dim{color:var(--t-dim)}#rows{flex:1;overflow:auto;scrollbar-width:thin}.rw{display:flex;align-items:center;gap:10px;height:52px;border-top:1px solid var(--t-divider)}.rw:first-child{border:0}.coin{width:30px;height:30px;border-radius:50%;display:grid;place-items:center;font:700 14px var(--font-display);color:#fff;flex:none;box-shadow:inset 0 -6px 10px rgba(0,0,0,.18),0 4px 10px -3px rgba(0,0,0,.4)}.n{font-weight:600}.pc{text-align:right;min-width:86px;display:flex;flex-direction:column}.p{font:500 15px var(--font-display);font-variant-numeric:tabular-nums}.ch{font-size:11px;font-weight:600}</style><div id="root"></div>';

    /* ----------------------------------------------------------------------------------------------- electricity */
    function powerJs() {
      var root = document.getElementById('root');
      function p2(n) { return (n < 10 ? '0' : '') + n; }
      function dayUrl(d, zone) { return 'https://www.hvakosterstrommen.no/api/v1/prices/' + d.getFullYear() + '/' + p2(d.getMonth() + 1) + '-' + p2(d.getDate()) + '_' + zone + '.json'; }
      function hourly(list) {
        var by = {};
        list.forEach(function (x) { var h = +x.time_start.slice(11, 13), k = x.time_start.slice(0, 10) + h; (by[k] = by[k] || { h: h, v: [] }).v.push(x.NOK_per_kWh); });
        return Object.keys(by).map(function (k) { var o = by[k]; return { h: o.h, v: o.v.reduce(function (a, b) { return a + b; }, 0) / o.v.length }; }).sort(function (a, b) { return a.h - b.h; });
      }
      function draw(today, tomorrow, zone, stale, at) {
        var ore = widget.options.unit !== 'kr/kWh', conv = function (v) { return ore ? v * 100 : v; }, f = function (v) { return ore ? Math.round(conv(v)) : conv(v).toFixed(2); };
        var nowH = new Date().getHours(), cur = today.filter(function (x) { return x.h === nowH; })[0] || today[0];
        var vals = today.map(function (x) { return x.v; }), mx = Math.max.apply(null, vals), mn = Math.min.apply(null, vals);
        var cheap = today.slice().sort(function (a, b) { return a.v - b.v; })[0], dear = today.slice().sort(function (a, b) { return b.v - a.v; })[0];
        var level = cur.v <= mn + (mx - mn) * 0.33 ? 'low' : cur.v >= mn + (mx - mn) * 0.66 ? 'high' : 'mid';
        var bars = today.map(function (x) { var hh = Math.max(6, (x.v - Math.min(0, mn)) / ((mx - Math.min(0, mn)) || 1) * 100); return '<div class="b' + (x.h === nowH ? ' now' : '') + ' ' + (x.v <= mn + (mx - mn) * 0.33 ? 'lo' : x.v >= mn + (mx - mn) * 0.66 ? 'hi' : 'md') + '" style="height:' + hh.toFixed(0) + '%" title="' + p2(x.h) + ':00  ' + f(x.v) + '"></div>'; }).join('');
        var tm = tomorrow && tomorrow.length ? '<div class="tmw dim sm">Tomorrow: ' + f(Math.min.apply(null, tomorrow.map(function (x) { return x.v; }))) + ' to ' + f(Math.max.apply(null, tomorrow.map(function (x) { return x.v; }))) + ' ' + (ore ? 'øre' : 'kr') + '</div>' : '';
        root.innerHTML = '<div class="hd"><p class="w-title">Electricity ' + zone + '</p><span class="dim sm st"></span></div><div class="big w-fade"><b>' + f(cur.v) + '</b><span>' + (ore ? 'øre/kWh' : 'kr/kWh') + '</span><i class="lv ' + level + '">' + (level === 'low' ? 'Cheap now' : level === 'high' ? 'Expensive now' : 'Normal') + '</i></div><div class="chart">' + bars + '</div><div class="axis dim sm"><span>00</span><span>06</span><span>12</span><span>18</span><span>24</span></div><div class="mm"><div><span class="dim">Cheapest</span><b>' + p2(cheap.h) + ':00</b><em>' + f(cheap.v) + '</em></div><div><span class="dim">Priciest</span><b>' + p2(dear.h) + ':00</b><em>' + f(dear.v) + '</em></div></div>' + tm + '<div class="w-foot"><a id="cr">hvakosterstrommen.no</a><span>spot price, no grid fee</span></div>';
        root.querySelector('.st').textContent = stale ? widget.ui.stale(at) : '';
        document.getElementById('cr').addEventListener('click', function () { widget.openUrl('https://www.hvakosterstrommen.no/'); });
      }
      function load() {
        var zone = String(widget.options.zone || 'NO1').slice(0, 3), now = new Date(), tm = new Date(now.getTime() + 86400000);
        return widget.cached('pw:' + zone + now.toDateString(), function () {
          return widget.fetch(dayUrl(now, zone)).then(function (r) {
            var today = hourly(r.json());
            return widget.fetch(dayUrl(tm, zone)).then(function (x) { return { today: today, tomorrow: hourly(x.json()) }; }, function () { return { today: today, tomorrow: null }; });
          });
        }).then(function (r) { draw(r.data.today, r.data.tomorrow, zone, r.stale, r.at); })
          .catch(function (e) { widget.ui.state(root, 'offline', 'Prices did not load', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(30 * 60 * 1000, load); widget.onOptions(load);
    }
    var POWER_HTML = '<style>body{padding:14px 16px 10px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;align-items:baseline}.hd p{margin:0 0 4px}.sm{font-size:11px}.dim{color:var(--t-dim)}.big{display:flex;align-items:baseline;gap:8px;flex-wrap:wrap}.big b{font:200 54px/1 var(--font-display);letter-spacing:-.04em}.big span{color:var(--t-text-soft);font-size:13px}.lv{margin-left:auto;font-style:normal;font-size:11px;font-weight:700;padding:3px 9px;border-radius:10px}.lv.low{background:rgba(95,211,154,.18);color:color-mix(in srgb,#2fbf7f 72%,var(--t-text,#222))}.lv.mid{background:var(--t-hover);color:var(--t-text-soft)}.lv.high{background:rgba(255,138,122,.18);color:color-mix(in srgb,#ff6a55 72%,var(--t-text,#222))}.chart{flex:1;min-height:60px;display:flex;align-items:flex-end;gap:2px;margin-top:10px}.b{flex:1;border-radius:3px 3px 1px 1px;opacity:.7;transition:opacity .2s,transform .5s var(--spring);transform-origin:bottom;animation:grow .8s var(--spring) both}.b.lo{background:#5fd39a}.b.md{background:var(--t-accent)}.b.hi{background:#ff8a7a}.b.now{opacity:1;outline:2px solid var(--t-text);outline-offset:1px}.b:hover{opacity:1}@keyframes grow{from{transform:scaleY(0)}}.axis{display:flex;justify-content:space-between;margin-top:4px}.mm{display:flex;gap:8px;margin-top:8px}.mm div{flex:1;background:var(--t-hover);border-radius:12px;padding:7px 10px;display:flex;flex-direction:column;font-size:11px}.mm b{font:500 15px var(--font-display)}.mm em{font-style:normal;color:var(--t-text-soft)}.tmw{margin-top:6px}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------------- entur */
    function enturJs() {
      var root = document.getElementById('root'), stop = null, timer = 0, MODE = { rail: ['T', '#2a7de1'], bus: ['B', '#e0482d'], tram: ['T', '#2f9e6f'], metro: ['M', '#ff7a1a'], water: ['F', '#1fa5c9'], air: ['A', '#8a7bff'], coach: ['B', '#a35bd9'] };
      function q(s) { return JSON.stringify({ query: s }); }
      function fmtTime(iso) { var d = new Date(iso), mins = Math.round((d - Date.now()) / 60000); return mins <= 0 ? 'Now' : mins < 15 ? mins + ' min' : d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }); }
      function picker(msg) {
        root.innerHTML = '<div class="hd"><p class="w-title">Departures</p></div><div class="srch"><input id="si" placeholder="Search a stop, like Oslo S" maxlength="60"></div><ul class="w-list lst" id="sr"></ul><div class="dim sm ft">' + (msg || 'Stops and times from Entur. Norway only.') + '</div>';
        var si = root.querySelector('#si'), sr = root.querySelector('#sr'), t = 0;
        si.addEventListener('input', function () { clearTimeout(t); t = setTimeout(function () {
          var v = si.value.trim(); if (v.length < 2) { sr.innerHTML = ''; return; }
          widget.fetch('https://api.entur.io/geocoder/v1/autocomplete?text=' + encodeURIComponent(v) + '&size=6&layers=venue').then(function (r) {
            sr.innerHTML = '';
            (r.json().features || []).forEach(function (f) {
              var p = f.properties || {}; if (!/^NSR:StopPlace:\d+$/.test(p.id || '')) return;
              var li = document.createElement('li'); li.innerHTML = '<button class="pk"><b></b><span class="dim sm"></span></button>';
              li.querySelector('b').textContent = p.name; li.querySelector('span').textContent = [p.locality, p.county].filter(Boolean).join(', ');
              li.querySelector('button').addEventListener('click', function () { stop = { id: p.id, name: p.name }; widget.storage.set('stop', stop); load(); });
              sr.appendChild(li);
            });
            if (!sr.children.length) sr.innerHTML = '<li class="dim sm">No stop found.</li>';
          }).catch(function (e) { sr.innerHTML = '<li class="dim sm"></li>'; sr.firstChild.textContent = 'Search failed: ' + String(e.message || e).slice(0, 60); });
        }, 300); });
        si.focus();
      }
      function draw(d, stale, at) {
        var calls = (d && d.estimatedCalls) || [];
        root.innerHTML = '<div class="hd"><p class="w-title"></p><span class="dim sm st"></span><button class="gear" aria-label="Change stop">' + widget.ui.icon('search', 15) + '</button></div><div class="stn"></div><ul class="w-list lst"></ul>';
        root.querySelector('.w-title').textContent = 'Departures'; root.querySelector('.stn').textContent = d.name;
        root.querySelector('.st').textContent = stale ? widget.ui.stale(at) : '';
        root.querySelector('.gear').addEventListener('click', function () { stop = null; picker(); });
        var ul = root.querySelector('ul');
        if (!calls.length) ul.innerHTML = '<li class="dim sm">No departures soon.</li>';
        calls.forEach(function (c, i) {
          var line = c.serviceJourney && c.serviceJourney.line || {}, m = MODE[line.transportMode] || ['?', '#7a7f8c'];
          var li = document.createElement('li'); li.className = 'w-fade'; li.style.animationDelay = i * 35 + 'ms';
          li.innerHTML = '<span class="ln"></span><span class="w-grow w-ell dest"></span><span class="tt"></span>';
          var ln = li.querySelector('.ln'); ln.textContent = line.publicCode || m[0]; ln.style.background = m[1];
          li.querySelector('.dest').textContent = c.destinationDisplay && c.destinationDisplay.frontText || '';
          var tt = li.querySelector('.tt'); tt.textContent = fmtTime(c.expectedDepartureTime); if (c.realtime) tt.classList.add('rt');
          ul.appendChild(li);
        });
        root.insertAdjacentHTML('beforeend', '<div class="w-foot"><a id="cr">Data from Entur</a><span><i class="dot"></i> live</span></div>');
        document.getElementById('cr').addEventListener('click', function () { widget.openUrl('https://entur.no/'); });
      }
      function load() {
        if (!stop) { picker(); return Promise.resolve(); }
        var query = '{ stopPlace(id:"' + stop.id + '"){ name estimatedCalls(numberOfDepartures:8){ expectedDepartureTime realtime destinationDisplay{frontText} serviceJourney{ line{ publicCode transportMode } } } } }';
        return widget.cached('entur:' + stop.id, function () { return widget.fetch('https://api.entur.io/journey-planner/v3/graphql', { body: q(query) }).then(function (r) { var d = r.json(); if (!d.data || !d.data.stopPlace) throw new Error('No such stop'); return d.data.stopPlace; }); })
          .then(function (r) { draw(r.data, r.stale, r.at); })
          .catch(function (e) { widget.ui.state(root, 'offline', 'Departures did not load', String(e.message || e).slice(0, 80), { label: 'Choose another stop', run: function () { stop = null; picker(); } }); });
      }
      widget.ui.state(root, 'loading');
      widget.storage.get('stop', null).then(function (s) { stop = s && /^NSR:StopPlace:\d+$/.test(s.id || '') ? s : { id: 'NSR:StopPlace:59872', name: 'Oslo S' }; widget.every(60 * 1000, load); });
    }
    var ENTUR_HTML = '<style>body{padding:14px 14px 8px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;align-items:baseline;gap:8px}.hd p{margin:0 0 2px 2px}.hd .st{margin-left:auto}.gear{border:0;background:var(--t-hover);color:var(--t-text-soft);width:28px;height:26px;border-radius:9px;cursor:pointer;display:grid;place-items:center}.gear:hover{background:var(--t-hover-hi)}.stn{font:600 20px var(--font-display);letter-spacing:-.01em;margin:0 0 6px 2px}.sm{font-size:11px}.dim{color:var(--t-dim)}.lst{flex:1;overflow:auto;scrollbar-width:thin}.lst li{display:flex;align-items:center;gap:10px;padding:7px 0}.ln{min-width:40px;height:24px;padding:0 7px;border-radius:7px;display:grid;place-items:center;font:700 12.5px var(--font-display);color:#fff;flex:none}.dest{font-weight:500}.tt{font:600 14px var(--font-display);font-variant-numeric:tabular-nums;min-width:52px;text-align:right}.tt.rt{color:color-mix(in srgb,#2fbf7f 72%,var(--t-text,#222))}.dot{display:inline-block;width:6px;height:6px;border-radius:50%;background:#5fd39a;animation:blink 2s ease-in-out infinite}@keyframes blink{50%{opacity:.3}}.srch input{width:100%;height:38px;border-radius:19px;padding:0 16px;margin:6px 0}.pk{width:100%;text-align:left;border:0;background:none;padding:8px 6px;border-radius:10px;cursor:pointer;display:flex;flex-direction:column}.pk:hover{background:var(--t-hover)}.ft{margin-top:auto}</style><div id="root"></div>';

    /* ------------------------------------------------------------------------------------------------- nasa */
    function nasaJs() {
      var root = document.getElementById('root');
      function draw(d, img, stale, at) {
        root.innerHTML = '<div class="pic"></div><div class="cap"><div class="w-title">Picture of the day</div><b class="tt"></b><span class="dim sm"></span></div>';
        var pic = root.querySelector('.pic');
        if (img) { pic.style.backgroundImage = 'url("' + img + '")'; pic.classList.add('on'); } else { pic.innerHTML = '<div class="nopic">' + widget.ui.icon('cloud', 30) + '<span></span></div>'; pic.querySelector('span').textContent = d.media_type === 'video' ? 'Today is a video. Click to watch.' : 'The picture did not load.'; }
        root.querySelector('.tt').textContent = d.title; root.querySelector('.sm').textContent = d.date + (d.copyright ? '  ·  © ' + String(d.copyright).replace(/\s+/g, ' ').trim() : '') + (stale ? '  ·  ' + widget.ui.stale(at) : '');
        root.onclick = function () { widget.openUrl('https://apod.nasa.gov/apod/astropix.html'); };
      }
      function load() {
        return widget.cached('apod', function () { return widget.fetch('https://api.nasa.gov/planetary/apod?api_key=DEMO_KEY&thumbs=true').then(function (r) { var j = r.json(); if (!j || !j.title) throw new Error('No picture today'); return { title: String(j.title).slice(0, 120), date: String(j.date || ''), copyright: j.copyright ? String(j.copyright).slice(0, 80) : '', media_type: j.media_type, url: j.media_type === 'image' ? j.url : (j.thumbnail_url || '') }; }); })
          .then(function (r) {
            var u = r.data.url;
            if (!u || !/^https:\/\/(apod\.nasa\.gov|api\.nasa\.gov)\//.test(u)) { draw(r.data, null, r.stale, r.at); return; }
            return widget.fetchImage(u).then(function (img) { draw(r.data, img, r.stale, r.at); }, function () { draw(r.data, null, r.stale, r.at); });
          }).catch(function (e) { widget.ui.state(root, 'offline', 'No picture right now', 'NASA\'s free service is sometimes busy. ' + String(e.message || e).slice(0, 50), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(6 * 3600 * 1000, load);
    }
    var NASA_HTML = '<style>body{padding:0;overflow:hidden;cursor:pointer}#root{height:100%;position:relative}.pic{position:absolute;inset:0;background:var(--t-hover) center/cover no-repeat;opacity:0;transition:opacity .9s;transform:scale(1.02)}.pic.on{opacity:1;animation:kb 40s ease-in-out infinite alternate}@keyframes kb{to{transform:scale(1.09) translate(-1%,-1%)}}.nopic{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;color:var(--t-dim);font-size:12px;padding:20px;text-align:center}.cap{position:absolute;left:0;right:0;bottom:0;padding:44px 16px 14px;background:linear-gradient(180deg,transparent,rgba(5,8,18,.82));color:#f4f1ea;display:flex;flex-direction:column;gap:2px}.cap .w-title{color:rgba(244,241,234,.7);margin:0}.tt{font:600 17px/1.2 var(--font-display)}.sm{font-size:11px}.dim{color:rgba(244,241,234,.7)}.w-state{padding:16px;position:relative}@media (prefers-reduced-motion:reduce){.pic.on{animation:none}}</style><div id="root"></div>';

    return [
      def('weather', 'Weather', '☀', 'Now, the next hours and seven days, with a little scene that moves. Your chosen place or any city (Open-Meteo).', { min: S(3, 4), default: S(4, 8), max: S(8, 10) },
        [{ key: 'city', type: 'text', label: 'City (empty: your place)', default: '' }, { key: 'units', type: 'select', label: 'Units', choices: ['Celsius', 'Fahrenheit'], default: 'Celsius' }],
        ['host_fetch', 'location', 'open_url', 'storage'], ['api.open-meteo.com'], WEATHER_HTML, weatherJs, { refresh: 15 }),
      def('location', 'Location', '◉', 'Your place, its local time, sunrise and sunset. An optional, clearly labelled button can find your approximate position.', { min: S(3, 4), default: S(4, 6), max: S(6, 9) },
        [{ key: 'h24', type: 'toggle', label: '24-hour time', default: true }, { key: 'approx', type: 'toggle', label: 'Show the "approximate location" button (sends your IP address to ipwho.is when you click it)', default: false }],
        ['host_fetch', 'location', 'storage'], ['api.open-meteo.com', 'ipwho.is'], LOCATION_HTML, locationJs, null, [H.sunTimes]),
      def('hackernews', 'Hacker News', 'Y', 'The front page, refreshed every ten minutes.', { min: S(3, 4), default: S(4, 6), max: S(8, 12) },
        [{ key: 'count', type: 'select', label: 'Stories', choices: ['5', '8', '10', '15'], default: '8' }], ['host_fetch', 'open_url', 'storage'], ['hn.algolia.com'], HN_HTML, hnJs, { refresh: 10 }),
      def('rss', 'News feeds', '▤', 'Headlines from feeds you choose (BBC, NRK and Ars Technica to start). Any public https feed.', { min: S(3, 4), default: S(4, 7), max: S(8, 12) },
        [{ key: 'count', type: 'select', label: 'Stories', choices: ['5', '8', '10', '15', '20'], default: '10' }], ['feeds', 'open_url', 'storage'], [], RSS_HTML, rssJs, { refresh: 15 }),
      def('github', 'GitHub repo', '⑂', 'Stars, forks, issues and the latest release of one public repository.', { min: S(3, 3), default: S(4, 5), max: S(6, 7) },
        [{ key: 'repo', type: 'text', label: 'Repository (owner/name)', default: 'rust-lang/rust' }], ['host_fetch', 'open_url', 'storage'], ['api.github.com'], GITHUB_HTML, githubJs, { refresh: 20 }),
      def('currency', 'Exchange rates', '€', 'Daily rates from the European Central Bank, a 30 day line and an amount you can change (Frankfurter).', { min: S(3, 3), default: S(4, 5), max: S(6, 8) },
        [{ key: 'base', type: 'text', label: 'From', default: 'EUR' }, { key: 'quotes', type: 'text', label: 'To (comma list)', default: 'USD,NOK,GBP,SEK' }], ['host_fetch', 'storage'], ['api.frankfurter.dev'], CURRENCY_HTML, currencyJs, { refresh: 60 }),
      def('crypto', 'Crypto prices', '₿', 'Spot prices from Coinbase, with a line of the prices seen on this PC.', { min: S(3, 3), default: S(4, 5), max: S(6, 8) },
        [{ key: 'coins', type: 'text', label: 'Coins (comma list)', default: 'BTC,ETH,SOL' }, { key: 'currency', type: 'text', label: 'Currency', default: 'USD' }], ['host_fetch', 'storage'], ['api.coinbase.com'], CRYPTO_HTML, cryptoJs, { refresh: 5 }),
      def('electricity', 'Electricity price', '⚡', 'Today\'s spot price per hour for Norway (NO1 to NO5), with the cheapest and priciest hours.', { min: S(3, 4), default: S(4, 6), max: S(8, 9) },
        [{ key: 'zone', type: 'select', label: 'Price area', choices: ['NO1', 'NO2', 'NO3', 'NO4', 'NO5'], default: 'NO1' }, { key: 'unit', type: 'select', label: 'Unit', choices: ['øre/kWh', 'kr/kWh'], default: 'øre/kWh' }], ['host_fetch', 'open_url', 'storage'], ['www.hvakosterstrommen.no'], POWER_HTML, powerJs, { refresh: 30 }),
      def('entur', 'Departures', '▶', 'The next buses, trams, metro and trains from a stop you pick (Entur, Norway).', { min: S(3, 4), default: S(4, 6), max: S(6, 10) },
        [], ['host_fetch', 'open_url', 'storage'], ['api.entur.io'], ENTUR_HTML, enturJs, { refresh: 1 }),
      def('nasa', 'Picture of the day', '✶', 'NASA\'s astronomy picture, once a day, with its title and credit.', { min: S(3, 3), default: S(4, 5), max: S(8, 9) },
        [], ['host_fetch', 'open_url', 'storage'], ['api.nasa.gov', 'apod.nasa.gov'], NASA_HTML, nasaJs, { refresh: 360 })
    ];
  }

  if (typeof module !== 'undefined' && module.exports) module.exports = build;
  else (root.FBBuiltinParts = root.FBBuiltinParts || []).push(build);
})(typeof window !== 'undefined' ? window : globalThis);
