/* Test stand-in for the app: plays the relay (the isolated-world script) and answers the page's messages. */
(function () {
  'use strict';
  var q = new URLSearchParams(location.search);
  var themes = {
    dark: { name: 'dark', dark: true, tokens: {} },
    oled: { name: 'oled', dark: true, tokens: { ground: '#000000', groundSolid: '#000000', side: '#050505', accent: '#7aa7ff', accentHi: '#9bbcff', accentInk: '#9bbcff', onAccent: '#06142e', text: '#e8e8e8' } },
    light: { name: 'light', dark: false, tokens: { ground: '#f4f2ee', groundSolid: '#f4f2ee', text: '#262420', textSoft: '#4a463f', dim: '#7a756b', dim2: '#9a958a', side: '#ebe8e2', accent: '#d9600a', accentHi: '#e87a2b', accentInk: '#b24a05', onAccent: '#ffffff', field: 'rgba(0,0,0,0.05)', hover: 'rgba(0,0,0,0.05)', hoverHi: 'rgba(0,0,0,0.09)', line: 'rgba(0,0,0,0.08)', surface: 'rgba(0,0,0,0.03)' } },
    cream: { name: 'cream', dark: false, tokens: { ground: '#f3ecdc', groundSolid: '#f3ecdc', text: '#2f2a1f', textSoft: '#51493a', dim: '#857b66', side: '#eae1cc', accent: '#b5651d', accentHi: '#c97a30', accentInk: '#8f4d12', onAccent: '#fff8ea', field: 'rgba(60,40,0,0.06)', hover: 'rgba(60,40,0,0.06)', hoverHi: 'rgba(60,40,0,0.1)', line: 'rgba(60,40,0,0.09)' } },
    noctua: { name: 'noctua', dark: true, tokens: { ground: '#1b1812', groundSolid: '#1b1812', side: '#15130e', accent: '#c8a46a', accentHi: '#d8b67e', accentInk: '#d8b67e', onAccent: '#1a1407', text: '#e6dcc6' } },
    liquid: { name: 'liquid', dark: true, tokens: { ground: '#10131c', groundSolid: '#10131c', side: '#0d1017', accent: '#5ec8ff', accentHi: '#8ad8ff', accentInk: '#8ad8ff', onAccent: '#03141d', text: '#eaf1fb', violet: '#8a7bff' } }
  };
  var theme = themes[q.get('theme')] || themes.dark;
  var letters = function (h) { return h.charAt(0).toUpperCase(); };
  var tints = ['#fe8f34', '#5b8def', '#3ec28f', '#c25bd9', '#e5534b', '#d4a72c', '#4fb3d9', '#8a7bff'];
  var sites = [['GitHub', 'github.com'], ['YouTube', 'youtube.com'], ['Wikipedia', 'wikipedia.org'], ['NRK', 'nrk.no'], ['Reddit', 'reddit.com'], ['Hacker News', 'news.ycombinator.com'], ['Prisjakt', 'prisjakt.no'], ['Amazon', 'amazon.de'], ['Figma', 'figma.com'], ['Linear', 'linear.app']];
  var tiles = sites.slice(0, Number(q.get('tiles') || 8)).map(function (s, i) { return { url: 'https://' + s[1] + '/', host: s[1], label: s[0], letter: letters(s[0]), tint: tints[i % tints.length], icon: '', kind: 0 }; });
  var saved = {};
  try { saved = JSON.parse(localStorage.getItem('stub-prefs') || '{}'); } catch (e) {}
  var prefs = {
    wall: q.get('wall') ? { kind: q.get('wall'), palette: q.get('palette') || 'theme', speed: Number(q.get('speed') || 1), dim: Number(q.get('dim') || 0.18), blur: Number(q.get('blur') || 0), media: q.get('media') || '' } : (saved.wall || { kind: 'aurora' }),
    ui: Object.assign({ name: q.get('name') || '' }, saved.ui || {})
  };
  if (q.get('h24')) prefs.ui.h24 = true;
  // N2: the layout, the widgets, their storage and canned answers for the hosts the shipped widgets use
  var G = window.FBGrid;
  var lsGet = function (k, d) { try { return JSON.parse(localStorage.getItem(k) || 'null') || d; } catch (e) { return d; } };
  var lsSet = function (k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch (e) {} };
  var layout = lsGet('stub-layout', null);
  if (q.get('layout')) layout = { v: 1, set: true, items: G.presetItems(q.get('layout')), place: null, preset: q.get('layout') };
  if (!layout) layout = { v: 1, set: false, items: [], place: null, preset: '' };
  if (q.get('place') === '1') layout.place = { name: 'Oslo, Oslo, Norway', lat: 59.91, lon: 10.75 };
  var widgets = lsGet('stub-widgets', {});
  var wsrc = lsGet('stub-wsrc', {});
  var wstore = lsGet('stub-wstore', {});
  function pad(n) { return (n < 10 ? '0' : '') + n; }
  function iso(d) { return d.getFullYear() + '-' + pad(d.getMonth() + 1) + '-' + pad(d.getDate()) + 'T' + pad(d.getHours()) + ':00'; }
  function weather() {
    var now = new Date(); now.setMinutes(0, 0, 0);
    var time = [], temp = [], code = [], codes = [2, 2, 3, 3, 61, 61, 3, 2, 1, 1, 0, 0, 2, 3, 3, 3];
    for (var i = 0; i < 16; i++) { var d = new Date(now.getTime() + i * 3600000); time.push(iso(d)); temp.push(+(6 + 4 * Math.sin((d.getHours() - 9) / 24 * 2 * Math.PI)).toFixed(1)); code.push(codes[i]); }
    var days = [], hi = [9, 8, 6, 7, 10], lo = [3, 2, 1, 2, 4], dc = [2, 61, 71, 3, 1];
    for (var j = 0; j < 5; j++) { var dd = new Date(now.getTime() + j * 86400000); days.push(dd.getFullYear() + '-' + pad(dd.getMonth() + 1) + '-' + pad(dd.getDate())); }
    return { current: { time: iso(now), temperature_2m: 7.4, apparent_temperature: 4.1, weather_code: 2, wind_speed_10m: 14.2, is_day: 1 }, current_units: { wind_speed_10m: 'km/h' }, hourly: { time: time, temperature_2m: temp, weather_code: code }, daily: { time: days, weather_code: dc, temperature_2m_max: hi, temperature_2m_min: lo } };
  }
  var HN = { hits: [['Show HN: A browser with a customizable new tab page', 'example.org', 482, 231], ['The state of the Rust ecosystem in 2026', 'blog.rust-lang.org', 391, 120], ['Why sandboxed iframes are the right plugin boundary', 'security.example.com', 288, 95], ['Open-Meteo: free weather API for open-source projects', 'open-meteo.com', 240, 61], ['A tour of WebGL shaders that run at 144 Hz', 'shaders.example.net', 201, 44], ['Show HN: I made my dotfiles a web app', 'dotfiles.example.io', 150, 38], ['How the CSS spring easing function works', 'css.example.dev', 133, 27], ['SQLite WAL mode explained', 'sqlite.org', 120, 33]].map(function (h, i) { return { objectID: String(1000 + i), title: h[0], url: 'https://' + h[1] + '/post', points: h[2], num_comments: h[3] }; }) };
  function fetchAnswer(m) {
    var rec = widgets[m.wid];
    if (!rec || rec.approved.perms.indexOf('host_fetch') < 0) return { ok: false, note: 'That widget may not fetch.' };
    var u; try { u = new URL(m.url); } catch (e) { return { ok: false, note: 'That is not a fetchable address.' }; }
    if (u.protocol !== 'https:') return { ok: false, note: 'only https addresses on port 443 can be fetched' };
    if (rec.approved.hosts.indexOf(u.hostname) < 0 && !rec.approved.hosts.some(function (h) { return h.indexOf('*.') === 0 && u.hostname.slice(-(h.length - 1)) === h.slice(1); })) return { ok: false, note: "that host is not in the widget's approved list" };
    var body = null;
    if (u.hostname === 'api.open-meteo.com') body = weather();
    else if (u.hostname === 'hn.algolia.com') body = HN;
    else if (u.hostname === 'api.frankfurter.dev') { var syms = (u.searchParams.get('symbols') || 'USD').split(','); var r = {}; var base = { USD: 1.082, NOK: 11.63, GBP: 0.846, SEK: 11.21, JPY: 163.4, CHF: 0.94 }; syms.forEach(function (s) { r[s] = base[s] || 1.5; }); body = { base: u.searchParams.get('base') || 'EUR', date: '2026-12-15', rates: r }; }
    if (!body) return { ok: false, note: 'the request failed: network error' };
    return { ok: true, status: 200, ctype: 'application/json', text: JSON.stringify(body) };
  }
  if (window.__HOSTILE) {
    widgets.evil = { custom: true, manifest: { id: 'evil', name: 'Evil', version: '1.0.0', description: '', icon: '', size: { min: { w: 2, h: 2 }, default: { w: 6, h: 4 }, max: { w: 12, h: 12 } }, options: [], permissions: ['storage', 'open_url', 'host_fetch'], hosts: ['api.frankfurter.dev'], refresh: 0 }, approved: { hosts: ['api.frankfurter.dev'], perms: ['storage', 'open_url', 'host_fetch'] } };
    wsrc.evil = { html: '<p>hostile</p>', js: window.__HOSTILE };
    layout = { v: 1, set: true, items: [{ id: 'e1', kind: 'widget', wid: 'evil', x: 0, y: 0, w: 6, h: 4, opts: {}, auto: false }], place: null, preset: '' };
  }
  var motion = { reduce: q.get('calm') === '1', saver: q.get('saver') === '1' };
  var tx = document.getElementById('fb-tx'), rx = document.getElementById('fb-rx');
  window.__stubLog = [];
  function reply(o) { var i = document.createElement('i'); i.textContent = JSON.stringify(o); rx.appendChild(i); rx.dispatchEvent(new Event('fb-rx')); }
  function state() { return { ok: true, v: 1, theme: theme, motion: motion, prefs: prefs, tiles: tiles, hidden: 0, count: 8, canAdd: true, caps: { picture: '24 MB', video: '200 MB' }, layout: layout, widgets: Object.keys(widgets).map(function (k) { return { id: k, custom: widgets[k].custom, manifest: widgets[k].manifest, approved: widgets[k].approved }; }) }; }
  tx.addEventListener('fb-tx', function () {
    while (tx.firstChild) {
      var n = tx.firstChild; var m = JSON.parse(n.textContent); tx.removeChild(n);
      window.__stubLog.push(m);
      if (m.t === 'get_state') reply(Object.assign(state(), { id: m.id }));
      else if (m.t === 'widget_save') { var w = m.w; widgets[w.manifest.id] = { custom: w.custom !== false, manifest: w.manifest, approved: w.approved || { hosts: [], perms: [] } }; if (w.custom !== false) wsrc[w.manifest.id] = { html: w.html || '', js: w.js || '' }; lsSet('stub-widgets', widgets); lsSet('stub-wsrc', wsrc); reply({ id: m.id, ok: true }); }
      else if (m.t === 'widget_get') { var r0 = widgets[m.wid]; if (!r0) reply({ id: m.id, ok: false, note: 'No such widget.' }); else reply({ id: m.id, ok: true, widget: { id: m.wid, custom: r0.custom, manifest: r0.manifest, html: (wsrc[m.wid] || {}).html || '', js: (wsrc[m.wid] || {}).js || '', approved: r0.approved } }); }
      else if (m.t === 'widget_delete') { delete widgets[m.wid]; delete wsrc[m.wid]; delete wstore[m.wid]; lsSet('stub-widgets', widgets); lsSet('stub-wsrc', wsrc); lsSet('stub-wstore', wstore); reply({ id: m.id, ok: true }); }
      else if (m.t === 'wstore_get') { reply({ id: m.id, ok: true, data: wstore[m.wid] || {} }); }
      else if (m.t === 'wstore_set') { (wstore[m.wid] = wstore[m.wid] || {})[m.key] = m.value; lsSet('stub-wstore', wstore); reply({ id: m.id, ok: true }); }
      else if (m.t === 'wstore_del') { if (wstore[m.wid]) delete wstore[m.wid][m.key]; lsSet('stub-wstore', wstore); reply({ id: m.id, ok: true }); }
      else if (m.t === 'widget_fetch') { setTimeout(function () { reply(Object.assign({ id: m.id }, fetchAnswer(m))); }, 120); }
      else if (m.t === 'place_search') { reply({ id: m.id, ok: true, places: [{ name: m.q.charAt(0).toUpperCase() + m.q.slice(1) + ', Oslo, Norway', lat: 59.91, lon: 10.75 }, { name: m.q.charAt(0).toUpperCase() + m.q.slice(1) + ', Viken, Norway', lat: 59.43, lon: 10.65 }] }); }
      else if (m.t === 'most_visited') reply({ id: m.id, ok: true, tiles: tiles, hidden: 0 });
      else if (m.t === 'set_pref') {
        if (m.k === 'wall') prefs.wall = m.v; if (m.k === 'ui') prefs.ui = m.v;
        if (m.k === 'wall' || m.k === 'ui') { try { localStorage.setItem('stub-prefs', JSON.stringify(prefs)); } catch (e) {} }
        if (m.k === 'layout') { layout = G.cleanLayout(m.v); lsSet('stub-layout', layout); }
        if (m.k === 'tile_op' && m.v.op === 'reorder') { var a = tiles.splice(m.v.from, 1)[0]; tiles.splice(m.v.to, 0, a); }
        reply({ id: m.id, ok: true });
      } else if (m.t === 'pick_file') reply({ id: m.id, ok: !!q.get('pick'), media: q.get('pick') || '', cancelled: !q.get('pick') });
      else reply({ id: m.id, ok: true });
    }
  });
  if (q.get('clear') === '1') { ['stub-prefs', 'stub-layout', 'stub-widgets', 'stub-wsrc', 'stub-wstore'].forEach(function (k) { localStorage.removeItem(k); }); }
  window.__stubWidgets = widgets;
})();
