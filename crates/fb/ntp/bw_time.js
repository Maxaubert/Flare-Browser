/* Flare new tab: the built-in widgets about time (look N3): clock, calendar, pomodoro and timer. They need no network
 * and no permission except `storage` where they keep a setting; they rest while the page or the card is hidden. */
(function (root) {
  'use strict';

  function build(H) {
    var def = H.def, S = H.S;

    /* ------------------------------------------------------------------------------------------------ clock */
    function clockJs() {
      var root = document.getElementById('root'), raf = 0, secEl = null, minEl = null, hrEl = null, secTail = null;
      function zones() {
        return String(widget.options.zones || '').split(',').map(function (s) { var p = s.split('='); return { n: (p[0] || '').trim().slice(0, 20), z: (p[1] || p[0] || '').trim() }; }).filter(function (z) { return z.n; }).slice(0, 4);
      }
      function parts(date, zone) {
        var f = new Intl.DateTimeFormat('en-GB', { timeZone: zone || undefined, hour: 'numeric', minute: 'numeric', second: 'numeric', hourCycle: 'h23' }), o = {};
        f.formatToParts(date).forEach(function (p) { if (p.type !== 'literal') o[p.type] = +p.value; });
        return o;
      }
      function face() {
        var h = '<svg class="face" viewBox="0 0 200 200" aria-hidden="true"><defs><radialGradient id="fg" cx=".35" cy=".28" r=".9"><stop offset="0" stop-color="rgba(255,255,255,.16)"/><stop offset="1" stop-color="rgba(255,255,255,.02)"/></radialGradient></defs><circle cx="100" cy="100" r="96" fill="url(#fg)" stroke="var(--t-line)" stroke-width="1.5"/>';
        for (var i = 0; i < 60; i++) { var big = i % 5 === 0, a = i * 6; h += '<line x1="100" y1="' + (big ? 10 : 12) + '" x2="100" y2="' + (big ? 21 : 16) + '" stroke="' + (big ? 'var(--t-text)' : 'var(--t-dim2)') + '" stroke-width="' + (big ? 2.4 : 1) + '" stroke-linecap="round" transform="rotate(' + a + ' 100 100)"/>'; }
        [12, 3, 6, 9].forEach(function (n, k) { var a = k * 90 * Math.PI / 180; h += '<text x="' + (100 + Math.sin(a) * 66).toFixed(1) + '" y="' + (100 - Math.cos(a) * 66 + 6).toFixed(1) + '" text-anchor="middle" font-size="17" font-weight="500" fill="var(--t-text-soft)" font-family="Segoe UI Variable Display, Segoe UI, sans-serif">' + n + '</text>'; });
        h += '<line id="hh" x1="100" y1="108" x2="100" y2="54" stroke="var(--t-text)" stroke-width="5.5" stroke-linecap="round"/><line id="mh" x1="100" y1="110" x2="100" y2="30" stroke="var(--t-text)" stroke-width="3.6" stroke-linecap="round"/><g id="sh"><line x1="100" y1="118" x2="100" y2="24" stroke="var(--t-accent)" stroke-width="1.8" stroke-linecap="round"/><circle cx="100" cy="100" r="4" fill="var(--t-accent)"/></g><circle cx="100" cy="100" r="2" fill="var(--t-ground-solid)"/></svg>';
        return h;
      }
      function build() {
        var style = widget.options.style || 'Both', zs = zones();
        var analog = style !== 'Digital', digital = style !== 'Analog';
        root.className = (analog ? 'an ' : '') + (digital ? 'dg ' : '') + (zs.length ? 'zn' : '');
        root.innerHTML = (analog ? '<div class="fw">' + face() + '</div>' : '') + '<div class="side">' + (digital ? '<div class="big"><b id="t"></b><small id="ap"></small></div><div class="dt" id="d"></div>' : '') + '<div class="zl" id="zl"></div></div>';
        hrEl = root.querySelector('#hh'); minEl = root.querySelector('#mh'); secEl = root.querySelector('#sh');
        tick();
      }
      function tick() {
        var now = new Date(), h24 = widget.options.h24 !== false, secs = widget.options.seconds !== false;
        var t = document.getElementById('t');
        if (t) {
          var h = now.getHours(), m = now.getMinutes(), s = now.getSeconds();
          var hh = h24 ? (h < 10 ? '0' + h : '' + h) : '' + (h % 12 || 12);
          t.textContent = hh + ':' + (m < 10 ? '0' : '') + m + (secs ? ':' + (s < 10 ? '0' : '') + s : '');
          document.getElementById('ap').textContent = h24 ? '' : (h < 12 ? 'AM' : 'PM');
          document.getElementById('d').textContent = now.toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' });
        }
        var zl = document.getElementById('zl');
        if (zl) {
          var me = new Intl.DateTimeFormat('en-CA', { year: 'numeric', month: '2-digit', day: '2-digit' }).format(now);
          zl.innerHTML = '';
          zones().forEach(function (z) {
            var row = document.createElement('div'); row.className = 'z';
            try {
              var dd = new Intl.DateTimeFormat('en-CA', { timeZone: z.z, year: 'numeric', month: '2-digit', day: '2-digit' }).format(now), pz = parts(now, z.z);
              var f = new Intl.DateTimeFormat(undefined, { timeZone: z.z, hour: h24 ? '2-digit' : 'numeric', minute: '2-digit', hour12: !h24 }).format(now);
              row.innerHTML = '<i class="' + (pz.hour >= 6 && pz.hour < 20 ? 'day' : 'night') + '"></i><span class="zn"></span><span class="dim zd"></span><b></b>';
              row.querySelector('.zn').textContent = z.n; row.querySelector('.zd').textContent = dd === me ? '' : (dd > me ? 'Tomorrow' : 'Yesterday'); row.querySelector('b').textContent = f;
            } catch (e) { row.textContent = z.n + ': unknown zone'; row.className = 'z dim'; }
            zl.appendChild(row);
          });
        }
        hands(now);
      }
      function hands(now) {
        if (!secEl) return;
        var ms = now.getMilliseconds(), s = now.getSeconds() + (widget.options.seconds !== false && !calm() ? ms / 1000 : 0), m = now.getMinutes() + s / 60, h = now.getHours() % 12 + m / 60;
        hrEl.setAttribute('transform', 'rotate(' + (h * 30) + ' 100 100)'); minEl.setAttribute('transform', 'rotate(' + (m * 6) + ' 100 100)');
        secEl.setAttribute('transform', 'rotate(' + (s * 6) + ' 100 100)'); secEl.style.display = widget.options.seconds === false ? 'none' : '';
      }
      function calm() { return window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)').matches; }
      var last = 0;
      function loop(ts) {
        raf = 0; if (!widget.visible) return;
        hands(new Date());
        if (ts - last > 250) { last = ts; var sNow = new Date().getSeconds(); if (sNow !== loop.s) { loop.s = sNow; tick(); } }
        if (secEl && widget.options.seconds !== false && !calm()) raf = requestAnimationFrame(loop); else setTimeout(function () { raf = requestAnimationFrame(loop); }, 1000);
      }
      function go() { cancelAnimationFrame(raf); build(); raf = requestAnimationFrame(loop); }
      widget.ready.then(go); widget.onOptions(go);
      widget.onVisible(function (v) { if (v) { tick(); cancelAnimationFrame(raf); raf = requestAnimationFrame(loop); } else cancelAnimationFrame(raf); });
    }
    var CLOCK_HTML = '<style>body{padding:14px 16px}#root{height:100%;display:flex;align-items:center;justify-content:center;gap:18px}.fw{flex:0 1 auto;height:100%;max-height:230px;aspect-ratio:1;min-width:0;filter:drop-shadow(0 12px 18px rgba(0,0,0,.25))}.face{width:100%;height:100%;display:block}.side{display:flex;flex-direction:column;justify-content:center;min-width:0;flex:1}#root.an:not(.dg) .side{flex:0 0 auto}#root:not(.dg) .side .zl{margin-top:0}.big{display:flex;align-items:baseline;gap:6px}.big b{font:200 clamp(34px,8.5vw,64px)/1 var(--font-display);letter-spacing:-.04em;font-variant-numeric:tabular-nums}.big small{font-size:13px;font-weight:600;color:var(--t-text-soft)}.dt{color:var(--t-text-soft);font-size:13.5px;margin-top:4px}.dim{color:var(--t-dim)}.zl{margin-top:12px;display:flex;flex-direction:column;gap:1px}.z{display:flex;align-items:center;gap:8px;height:28px;font-size:13px;border-top:1px solid var(--t-divider)}.z:first-child{border:0}.z i{width:8px;height:8px;border-radius:50%;flex:none}.z i.day{background:#ffc94d;box-shadow:0 0 8px #ffc94d88}.z i.night{background:#6e7bd8}.z .zn{font-weight:500;flex:1}.z .zd{font-size:10.5px}.z b{font:500 15px var(--font-display);font-variant-numeric:tabular-nums}@media (max-width:330px){.fw{max-height:150px}}@media (max-height:230px){.zl{display:none}}#root:not(.an) .big b{font-size:clamp(40px,11vw,76px)}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------------- calendar */
    function calendarJs() {
      var root = document.getElementById('root'), view = new Date(), dir = 0;
      view.setDate(1);
      function weekNo(d) { var t = new Date(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate())), n = t.getUTCDay() || 7; t.setUTCDate(t.getUTCDate() + 4 - n); var y0 = new Date(Date.UTC(t.getUTCFullYear(), 0, 1)); return Math.ceil(((t - y0) / 86400000 + 1) / 7); }
      function draw() {
        var mon = widget.options.weekStart !== 'Sunday', weeks = widget.options.weeks !== false, today = new Date();
        var first = new Date(view.getFullYear(), view.getMonth(), 1), off = (first.getDay() + (mon ? 6 : 0)) % 7, days = new Date(view.getFullYear(), view.getMonth() + 1, 0).getDate();
        var names = []; for (var i = 0; i < 7; i++) { var d = new Date(2024, 0, (mon ? 1 : 0) + i + 1 - (mon ? 0 : 1)); names.push(new Date(2024, 0, 1 + ((mon ? 0 : 6) + i) % 7).toLocaleDateString(undefined, { weekday: 'narrow' })); }
        var head = new Date(2024, 0, 1); names = []; for (var j = 0; j < 7; j++) { var dd = new Date(2024, 0, (mon ? 1 : 7) + j); names.push(dd.toLocaleDateString(undefined, { weekday: 'short' }).slice(0, 2)); }
        var h = '<div class="hd"><div><b class="mn"></b><span class="yr dim"></span></div><div class="nv"><button id="pv" aria-label="Previous month">‹</button><button id="td" aria-label="This month">Today</button><button id="nx" aria-label="Next month">›</button></div></div>';
        h += '<div class="grid' + (weeks ? ' wk' : '') + ' slide' + (dir > 0 ? 'R' : dir < 0 ? 'L' : '') + '">';
        if (weeks) h += '<span class="hdc"></span>';
        names.forEach(function (n) { h += '<span class="hdc">' + n + '</span>'; });
        var cells = Math.ceil((off + days) / 7) * 7;
        for (var c = 0; c < cells; c++) {
          if (weeks && c % 7 === 0) { var wd = new Date(view.getFullYear(), view.getMonth(), c - off + 1 + 3); h += '<span class="wn dim">' + weekNo(wd) + '</span>'; }
          var dn = c - off + 1, inM = dn >= 1 && dn <= days, date = new Date(view.getFullYear(), view.getMonth(), dn);
          var isToday = date.toDateString() === today.toDateString(), wkend = (date.getDay() === 0 || date.getDay() === 6);
          h += '<span class="d' + (inM ? '' : ' out') + (isToday ? ' now' : '') + (wkend ? ' we' : '') + '">' + date.getDate() + '</span>';
        }
        h += '</div>';
        root.innerHTML = h;
        root.querySelector('.mn').textContent = view.toLocaleDateString(undefined, { month: 'long' }); root.querySelector('.yr').textContent = ' ' + view.getFullYear();
        root.querySelector('#pv').addEventListener('click', function () { dir = -1; view.setMonth(view.getMonth() - 1); draw(); });
        root.querySelector('#nx').addEventListener('click', function () { dir = 1; view.setMonth(view.getMonth() + 1); draw(); });
        root.querySelector('#td').addEventListener('click', function () { dir = view > today ? -1 : 1; view = new Date(); view.setDate(1); draw(); });
      }
      widget.ready.then(draw); widget.onOptions(function () { dir = 0; draw(); });
      widget.onVisible(function (v) { if (v) { var n = new Date(); if (new Date(view.getFullYear(), view.getMonth(), 1).getTime() === new Date(n.getFullYear(), n.getMonth(), 1).getTime()) draw(); } });
    }
    var CALENDAR_HTML = '<style>body{padding:14px 16px 12px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;align-items:center;margin-bottom:8px}.mn{font:600 20px var(--font-display);letter-spacing:-.01em;text-transform:capitalize}.yr{font:300 20px var(--font-display);margin-left:4px}.dim{color:var(--t-dim)}.nv{display:flex;gap:4px}.nv button{border:0;background:var(--t-hover);color:var(--t-text-soft);height:28px;min-width:28px;padding:0 9px;border-radius:9px;cursor:pointer;font-size:15px;transition:background .15s,transform .4s var(--spring)}.nv button#td{font-size:12px}.nv button:hover{background:var(--t-hover-hi);transform:translateY(-1px)}.grid{flex:1;display:grid;grid-template-columns:repeat(7,1fr);grid-auto-rows:1fr;gap:2px;text-align:center;min-height:0}.grid.wk{grid-template-columns:22px repeat(7,1fr)}.hdc{font-size:10.5px;letter-spacing:.06em;text-transform:uppercase;color:var(--t-dim);align-self:center}.wn{font-size:10px;align-self:center}.d{display:grid;place-items:center;border-radius:50%;font-size:13px;font-variant-numeric:tabular-nums;transition:background .2s,transform .4s var(--spring);max-height:36px;aspect-ratio:1;margin:auto;width:100%}.d:hover{background:var(--t-hover);transform:scale(1.08)}.d.out{color:var(--t-dim2);opacity:.55}.d.we{color:var(--t-text-soft)}.d.now{background:var(--t-accent);color:var(--t-on-accent);font-weight:700;box-shadow:0 6px 16px -4px var(--t-accent)}.slideR{animation:sr .5s var(--spring)}.slideL{animation:sl .5s var(--spring)}@keyframes sr{from{opacity:0;transform:translateX(26px)}}@keyframes sl{from{opacity:0;transform:translateX(-26px)}}@media (prefers-reduced-motion:reduce){.slideR,.slideL{animation:none}}</style><div id="root"></div>';

    /* ------------------------------------------------------------------------------------------------ pomodoro */
    function pomodoroJs() {
      var root = document.getElementById('root'), st = null, timer = 0, MODES = { focus: 'Focus', short: 'Short', long: 'Long', timer: 'Timer' };
      var C = 2 * Math.PI * 88;
      function mins(m) { if (m === 'timer') return Math.max(1, Math.min(600, +st.custom || 10)); return Math.max(1, Math.min(180, +widget.options[m] || ({ focus: 25, short: 5, long: 15 })[m])); }
      function save() { widget.storage.set('state', st); }
      function left() { return st.endAt ? Math.max(0, st.endAt - Date.now()) : st.remain; }
      function fmt(ms) { var s = Math.ceil(ms / 1000), m = Math.floor(s / 60); return (m < 10 ? '0' : '') + m + ':' + (s % 60 < 10 ? '0' : '') + (s % 60); }
      function build() {
        root.innerHTML = '<div class="tabs" role="tablist"></div><div class="ringw"><svg viewBox="0 0 200 200" class="ring"><defs><linearGradient id="rg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="var(--t-accent-hi)"/><stop offset="1" stop-color="var(--t-accent)"/></linearGradient></defs><circle cx="100" cy="100" r="88" class="trk"/><circle cx="100" cy="100" r="88" class="prg" id="pg" transform="rotate(-90 100 100)"/></svg><div class="in"><b id="tm"></b><span class="dim" id="lb"></span></div></div><div class="ctl"><button class="w-btn ghost" id="rs" aria-label="Reset">Reset</button><button class="w-btn" id="go"></button><button class="w-btn ghost" id="sk" aria-label="Skip">Skip</button></div><div class="dots" id="ds"></div>';
        var tabs = root.querySelector('.tabs');
        Object.keys(MODES).forEach(function (m) { var b = document.createElement('button'); b.textContent = MODES[m]; b.setAttribute('role', 'tab'); b.setAttribute('aria-selected', String(st.mode === m)); b.addEventListener('click', function () { setMode(m); }); tabs.appendChild(b); });
        root.querySelector('#go').addEventListener('click', toggle);
        root.querySelector('#rs').addEventListener('click', function () { st.endAt = 0; st.remain = mins(st.mode) * 60000; save(); paint(); });
        root.querySelector('#sk').addEventListener('click', function () { finish(true); });
        paint();
      }
      function setMode(m) { st.mode = m; st.endAt = 0; st.remain = mins(m) * 60000; save(); build(); }
      function toggle() { if (st.endAt) { st.remain = left(); st.endAt = 0; } else { st.endAt = Date.now() + st.remain; } save(); paint(); }
      function paint() {
        var total = mins(st.mode) * 60000, l = left(), frac = total ? l / total : 0;
        document.getElementById('tm').textContent = fmt(l);
        document.getElementById('lb').textContent = st.endAt ? MODES[st.mode] + ' running' : (l < total ? 'Paused' : MODES[st.mode]);
        var pg = document.getElementById('pg'); pg.setAttribute('stroke-dasharray', C.toFixed(1)); pg.setAttribute('stroke-dashoffset', (C * (1 - frac)).toFixed(1));
        document.getElementById('go').textContent = st.endAt ? 'Pause' : (l < total ? 'Resume' : 'Start');
        var ds = document.getElementById('ds'); ds.innerHTML = ''; for (var i = 0; i < 4; i++) { var d = document.createElement('i'); if (i < (st.done % 4 || (st.done && st.done % 4 === 0 ? 4 : 0))) d.className = 'on'; ds.appendChild(d); }
        document.title = '';
        if (st.mode === 'timer') { var ti = document.getElementById('lb'); if (!st.endAt && l >= total) { ti.innerHTML = '<input id="cu" type="number" min="1" max="600" value="' + mins('timer') + '"> min'; var cu = document.getElementById('cu'); cu.addEventListener('change', function () { st.custom = Math.max(1, Math.min(600, +cu.value || 10)); st.remain = st.custom * 60000; save(); paint(); }); } }
      }
      function beep() { try { var a = new (window.AudioContext || window.webkitAudioContext)(), o = a.createOscillator(), g = a.createGain(); o.frequency.value = 880; g.gain.setValueAtTime(.0001, a.currentTime); g.gain.exponentialRampToValueAtTime(.18, a.currentTime + .03); g.gain.exponentialRampToValueAtTime(.0001, a.currentTime + .7); o.connect(g); g.connect(a.destination); o.start(); o.stop(a.currentTime + .75); } catch (e) { /* no sound */ } }
      function finish(skipped) {
        var was = st.mode;
        if (!skipped) { widget.toast(was === 'focus' ? 'Focus session done. Take a break.' : was === 'timer' ? 'Your timer is done.' : 'Break over. Ready to focus?'); beep(); }
        if (was === 'focus' && !skipped) st.done = (st.done || 0) + 1;
        st.mode = was === 'focus' ? (st.done % 4 === 0 && !skipped ? 'long' : 'short') : was === 'timer' ? 'timer' : 'focus';
        st.endAt = 0; st.remain = mins(st.mode) * 60000; save(); build();
        if (widget.options.auto === true && was !== 'timer' && !skipped) { st.endAt = Date.now() + st.remain; save(); paint(); }
      }
      function every() { if (!st) return; if (st.endAt && Date.now() >= st.endAt) { finish(false); return; } if (widget.visible) paint(); }
      widget.ready.then(function () {
        return widget.storage.get('state', null);
      }).then(function (s) {
        st = s && typeof s === 'object' ? s : {};
        if (!MODES[st.mode]) st.mode = 'focus';
        st.done = +st.done || 0; st.custom = +st.custom || 10; st.endAt = +st.endAt || 0; st.remain = +st.remain || mins(st.mode) * 60000;
        build(); timer = setInterval(every, 500);
      });
      widget.onOptions(function () { if (st && !st.endAt) { st.remain = mins(st.mode) * 60000; build(); } });
    }
    var POMODORO_HTML = '<style>body{padding:12px 14px}#root{height:100%;display:flex;flex-direction:column;align-items:center;gap:8px}.tabs{display:flex;gap:4px;padding:3px;border-radius:14px;background:var(--t-hover);flex:none}.tabs button{border:0;background:none;color:var(--t-text-soft);font-size:11.5px;height:24px;padding:0 9px;border-radius:11px;cursor:pointer;transition:background .2s,color .2s}.tabs button[aria-selected=true]{background:var(--t-accent);color:var(--t-on-accent);font-weight:700;box-shadow:0 4px 12px -4px var(--t-accent)}.ringw{position:relative;flex:1;min-height:0;aspect-ratio:1;max-width:100%;display:grid;place-items:center}.ring{position:absolute;inset:0;width:100%;height:100%}.trk{fill:none;stroke:var(--t-hover-hi);stroke-width:9}.prg{fill:none;stroke:url(#rg);stroke-width:9;stroke-linecap:round;transition:stroke-dashoffset .6s linear;filter:drop-shadow(0 0 8px color-mix(in srgb,var(--t-accent) 55%,transparent))}.in{position:relative;text-align:center;display:flex;flex-direction:column;align-items:center}.in b{font:200 clamp(30px,13vw,54px)/1 var(--font-display);letter-spacing:-.03em;font-variant-numeric:tabular-nums}.in span{font-size:12px;margin-top:3px}.dim{color:var(--t-dim)}.in input{width:48px;height:22px;padding:0 4px;text-align:center;border-radius:8px}.ctl{display:flex;gap:6px;flex:none}.ctl .w-btn{height:30px;padding:0 14px;font-size:12.5px}.dots{display:flex;gap:6px;flex:none;height:8px}.dots i{width:8px;height:8px;border-radius:50%;background:var(--t-hover-hi);transition:background .3s,transform .5s var(--spring)}.dots i.on{background:var(--t-accent);transform:scale(1.15)}</style><div id="root"></div>';

    return [
      def('clock', 'Clock', '◷', 'An analog face with a smooth second hand, a digital time, the date, and a few more time zones.', { min: S(3, 3), default: S(5, 4), max: S(8, 7) },
        [{ key: 'style', type: 'select', label: 'Style', choices: ['Both', 'Digital', 'Analog'], default: 'Both' }, { key: 'zones', type: 'text', label: 'More zones (Name=Zone)', default: 'London=Europe/London,New York=America/New_York,Tokyo=Asia/Tokyo' }, { key: 'h24', type: 'toggle', label: '24-hour time', default: true }, { key: 'seconds', type: 'toggle', label: 'Show seconds', default: true }], [], [], CLOCK_HTML, clockJs),
      def('calendar', 'Calendar', '▦', 'This month at a glance, with week numbers. Step through months.', { min: S(3, 4), default: S(4, 5), max: S(6, 8) },
        [{ key: 'weekStart', type: 'select', label: 'Week starts on', choices: ['Monday', 'Sunday'], default: 'Monday' }, { key: 'weeks', type: 'toggle', label: 'Week numbers', default: true }], [], [], CALENDAR_HTML, calendarJs),
      def('pomodoro', 'Focus timer', '◔', 'A Pomodoro timer and a plain timer. It keeps counting when you reload the page.', { min: S(2, 4), default: S(3, 5), max: S(5, 8) },
        [{ key: 'focus', type: 'number', label: 'Focus minutes', min: 1, max: 180, default: 25 }, { key: 'short', type: 'number', label: 'Short break minutes', min: 1, max: 60, default: 5 }, { key: 'long', type: 'number', label: 'Long break minutes', min: 1, max: 90, default: 15 }, { key: 'auto', type: 'toggle', label: 'Start the next one by itself', default: false }], ['storage'], [], POMODORO_HTML, pomodoroJs)
    ];
  }

  if (typeof module !== 'undefined' && module.exports) module.exports = build;
  else (root.FBBuiltinParts = root.FBBuiltinParts || []).push(build);
})(typeof window !== 'undefined' ? window : globalThis);
