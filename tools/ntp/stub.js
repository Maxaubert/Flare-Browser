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
  };
  var theme = themes[q.get('theme')] || themes.dark;
  // ?accent=3d8bfd: another accent colour on the theme (for pictures of the frosted look)
  if (/^[0-9a-f]{6}$/i.test(q.get('accent') || '')) theme = { name: theme.name, dark: theme.dark, tokens: Object.assign({}, theme.tokens, { accent: '#' + q.get('accent'), accentHi: '#' + q.get('accent'), accentInk: '#' + q.get('accent') }) };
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
  // a sheet of widgets for pictures: ?sheet=clock,weather,... packs them at their default size (12 columns), under a short hero
  if (q.get('sheet')) {
    var ids = q.get('sheet').split(',').filter(Boolean), its = [{ kind: 'hero', x: 0, y: 0, w: 12, h: Number(q.get('hero') || 3) }], cx = 0, cy = Number(q.get('hero') || 3), rowH = 0;
    ids.forEach(function (id) {
      var d = window.FBBuiltin.BUILTIN[id]; if (!d) return; var sz = d.manifest.size.default;
      if (cx + sz.w > 12) { cx = 0; cy += rowH; rowH = 0; }
      its.push({ kind: 'widget', wid: id, x: cx, y: cy, w: sz.w, h: sz.h, opts: {} }); cx += sz.w; rowH = Math.max(rowH, sz.h);
    });
    G.PRESETS.sheet = { name: 'Sheet', note: '', items: its };
    layout = { v: 1, set: true, items: G.presetItems('sheet'), place: null, preset: '' };
  }
  if (!layout) layout = { v: 1, set: false, items: [], place: null, preset: '' };
  if (q.get('place') === '1') layout.place = { name: 'Oslo, Oslo, Norway', lat: 59.91, lon: 10.75 };
  var widgets = lsGet('stub-widgets', {});
  var wsrc = lsGet('stub-wsrc', {});
  var wstore = lsGet('stub-wstore', {});
  // ?seed=price: three watched products with a history (the app's first check then moves them), so the card can be pictured
  if (q.get('seed') === 'price') {
    var DAYMS = 86400000, now0 = Date.now();
    function hist(a, b, n) { var o = []; for (var i = 0; i < n; i++) o.push([now0 - (n - i) * DAYMS * 2, Math.round(a + (b - a) * (i / (n - 1)) + Math.sin(i * 1.7) * (a - b) * 0.08)]); return o; }
    wstore.pricewatch = { items: JSON.stringify([
      { id: 'p1', url: 'https://www.komplett.no/product/1234567', title: 'Logitech MX Master 3S wireless mouse', cur: 1090, ccy: 'NOK', added: { p: 1290, t: now0 - 40 * DAYMS }, hist: hist(1290, 1090, 14), target: 1100, sel: '', last: now0 - 7 * 3600000, err: '', warn: '', below: false },
      { id: 'p2', url: 'https://www.amazon.de/dp/B0C1234567', title: 'Anker 737 Power Bank 24000mAh', cur: 119.99, ccy: 'EUR', added: { p: 109.99, t: now0 - 12 * DAYMS }, hist: hist(109.99, 119.99, 8), target: 90, sel: '', last: now0 - 7 * 3600000, err: '', warn: 'amazon', below: false },
      { id: 'p3', url: 'https://www.prisjakt.no/product.php?p=555', title: 'LG UltraGear 27GP850 27 inch monitor', cur: 3190, ccy: 'NOK', added: { p: 3190, t: now0 - 3 * DAYMS }, hist: [[now0 - 3 * DAYMS, 3190]], target: 0, sel: '', last: now0 - 7 * 3600000, err: 'The shop asked us to stop. Trying again tomorrow.', warn: 'prisjakt', below: false }
    ]) };
  }
  function pad(n) { return (n < 10 ? '0' : '') + n; }
  function iso(d) { return d.getFullYear() + '-' + pad(d.getMonth() + 1) + '-' + pad(d.getDate()) + 'T' + pad(d.getHours()) + ':00'; }
  function weather() {
    var now = new Date(); now.setMinutes(0, 0, 0);
    var time = [], temp = [], code = [], codes = [2, 2, 3, 3, 61, 61, 3, 2, 1, 1, 0, 0, 2, 3, 3, 3];
    for (var i = 0; i < 16; i++) { var d = new Date(now.getTime() + i * 3600000); time.push(iso(d)); temp.push(+(6 + 4 * Math.sin((d.getHours() - 9) / 24 * 2 * Math.PI)).toFixed(1)); code.push(codes[i]); }
    var days = [], hi = [9, 8, 6, 7, 10], lo = [3, 2, 1, 2, 4], dc = [2, 61, 71, 3, 1];
    for (var j = 0; j < 5; j++) { var dd = new Date(now.getTime() + j * 86400000); days.push(dd.getFullYear() + '-' + pad(dd.getMonth() + 1) + '-' + pad(dd.getDate())); }
    var wc = Number(q.get('wx') || 2), pp = time.map(function (_, i) { return wc >= 51 ? 30 + (i * 7) % 60 : (i % 5 === 0 ? 20 : 0); });
    var hours7 = 7; for (var j2 = 5; j2 < hours7; j2++) { var d7 = new Date(now.getTime() + j2 * 86400000); days.push(d7.getFullYear() + '-' + pad(d7.getMonth() + 1) + '-' + pad(d7.getDate())); hi.push(5 + j2); lo.push(j2 - 2); dc.push([3, 61, 0][j2 % 3]); }
    return { timezone: 'Europe/Oslo', current: { time: iso(now), temperature_2m: 7.4, apparent_temperature: 4.1, weather_code: wc, wind_speed_10m: 14.2, relative_humidity_2m: 78, precipitation: wc >= 51 ? 0.6 : 0, is_day: q.get('night') ? 0 : 1 }, current_units: { wind_speed_10m: 'km/h' }, hourly: { time: time, temperature_2m: temp, weather_code: code, precipitation_probability: pp }, daily: { time: days, weather_code: dc, temperature_2m_max: hi, temperature_2m_min: lo, precipitation_probability_max: [10, 70, 85, 30, 5, 20, 40] } };
  }
  var HN = { hits: [['Show HN: A browser with a customizable new tab page', 'example.org', 482, 231], ['The state of the Rust ecosystem in 2026', 'blog.rust-lang.org', 391, 120], ['Why sandboxed iframes are the right plugin boundary', 'security.example.com', 288, 95], ['Open-Meteo: free weather API for open-source projects', 'open-meteo.com', 240, 61], ['A tour of WebGL shaders that run at 144 Hz', 'shaders.example.net', 201, 44], ['Show HN: I made my dotfiles a web app', 'dotfiles.example.io', 150, 38], ['How the CSS spring easing function works', 'css.example.dev', 133, 27], ['SQLite WAL mode explained', 'sqlite.org', 120, 33]].map(function (h, i) { return { objectID: String(1000 + i), title: h[0], url: 'https://' + h[1] + '/post', points: h[2], num_comments: h[3] }; }) };
  var net = q.get('net') !== 'off', slow = q.get('slow') === '1' ? 2600 : 0;
  var NO = { ok: false, note: 'the request failed: network error' };
  function powerDay(d) { var out = []; for (var h = 0; h < 24; h++) { var v = 0.55 + 0.9 * Math.exp(-Math.pow((h - 8) / 2.2, 2)) + 1.1 * Math.exp(-Math.pow((h - 18) / 2.6, 2)) - (h > 0 && h < 5 ? 0.35 : 0); out.push({ NOK_per_kWh: +v.toFixed(4), EUR_per_kWh: +(v / 11.6).toFixed(5), EXR: 11.6, time_start: d + 'T' + pad(h) + ':00:00+01:00', time_end: d + 'T' + pad(h + 1) + ':00:00+01:00' }); } return out; }
  function fetchAnswer(m) {
    var rec = widgets[m.wid];
    if (!rec || rec.approved.perms.indexOf('host_fetch') < 0) return { ok: false, note: 'That widget may not fetch.' };
    var u; try { u = new URL(m.url); } catch (e) { return { ok: false, note: 'That is not a fetchable address.' }; }
    if (u.protocol !== 'https:') return { ok: false, note: 'only https addresses on port 443 can be fetched' };
    if (rec.approved.hosts.indexOf(u.hostname) < 0 && !rec.approved.hosts.some(function (h) { return h.indexOf('*.') === 0 && u.hostname.slice(-(h.length - 1)) === h.slice(1); })) return { ok: false, note: "that host is not in the widget's approved list" };
    if (!net) return NO;
    var body = null, host = u.hostname, path = u.pathname;
    if (host === 'api.open-meteo.com') body = weather();
    else if (host === 'hn.algolia.com') body = HN;
    else if (host === 'api.frankfurter.dev') {
      var syms = (u.searchParams.get('symbols') || 'USD').split(','), base = { USD: 1.082, NOK: 11.63, GBP: 0.846, SEK: 11.21, JPY: 163.4, CHF: 0.94 };
      if (path.indexOf('..') > 0) { var rates = {}; for (var di = 0; di < 22; di++) { var dd = new Date(Date.now() - (30 - di) * 86400000), r2 = {}; syms.forEach(function (s, si) { r2[s] = +((base[s] || 1.5) * (1 + 0.02 * Math.sin(di / 3 + si) + di * 0.0007 * (si % 2 ? -1 : 1))).toFixed(4); }); rates[dd.toISOString().slice(0, 10)] = r2; } body = { base: u.searchParams.get('base') || 'EUR', rates: rates }; }
      else { var r = {}; syms.forEach(function (s) { r[s] = base[s] || 1.5; }); body = { base: u.searchParams.get('base') || 'EUR', date: '2026-12-15', rates: r }; }
    }
    else if (host === 'api.coinbase.com') { var pair = path.split('/')[3] || 'BTC-USD', px = { BTC: 98234.5, ETH: 3612.25, SOL: 187.4, DOGE: 0.3421 }[pair.split('-')[0]] || 12.5; body = { data: { amount: String(px), base: pair.split('-')[0], currency: pair.split('-')[1] } }; }
    else if (host === 'api.github.com') {
      if (path.indexOf('/releases/latest') > 0) body = { tag_name: 'v1.94.0', html_url: 'https://github.com/rust-lang/rust/releases/tag/1.94.0', published_at: new Date(Date.now() - 9 * 86400000).toISOString() };
      else body = { name: path.split('/')[3], full_name: path.slice(7), owner: { login: path.split('/')[2] }, html_url: 'https://github.com' + path.slice(6), description: 'Empowering everyone to build reliable and efficient software.', stargazers_count: 104832, forks_count: 13410, open_issues_count: 9871, language: 'Rust', license: { spdx_id: 'Apache-2.0' }, archived: false };
    }
    else if (host === 'www.hvakosterstrommen.no') { var seg = path.split('/').slice(-1)[0], dstr = new Date().toISOString().slice(0, 4) + '-' + seg.slice(0, 5); if (new Date().toISOString().slice(0, 10).slice(5) !== seg.slice(0, 5)) return { ok: false, note: 'the server answered 404' }; body = powerDay(new Date().getFullYear() + '-' + seg.slice(0, 5)); }
    else if (host === 'api.entur.io') {
      if (path.indexOf('autocomplete') > 0) body = { features: [{ properties: { id: 'NSR:StopPlace:59872', name: 'Oslo S', locality: 'Oslo', county: 'Oslo' } }, { properties: { id: 'NSR:StopPlace:58366', name: 'Jernbanetorget', locality: 'Oslo', county: 'Oslo' } }] };
      else { var cl = []; [['FLY2', 'rail', 'Oslo Lufthavn', 4], ['L1', 'rail', 'Lillestrøm', 6], ['R12', 'rail', 'Kongsberg', 9], ['20', 'bus', 'Ski', 12], ['5', 'metro', 'Vestli', 14], ['11', 'tram', 'Kjelsås', 17], ['RE10', 'rail', 'Drammen', 24], ['31', 'bus', 'Snarøya', 31]].forEach(function (c) { cl.push({ expectedDepartureTime: new Date(Date.now() + c[3] * 60000).toISOString(), realtime: c[3] % 2 === 0, destinationDisplay: { frontText: c[2] }, serviceJourney: { line: { publicCode: c[0], transportMode: c[1] } } }); }); body = { data: { stopPlace: { name: 'Oslo S', estimatedCalls: cl } } }; }
    }
    else if (host === 'api.nasa.gov') body = { title: 'The Pillars of Creation in Infrared', date: '2026-12-15', copyright: 'NASA, ESA, CSA, STScI', media_type: 'image', url: 'https://apod.nasa.gov/apod/image/2612/pillars.jpg', explanation: 'x' };
    else if (host === 'ipwho.is') body = { success: true, city: 'Halden', region: 'Viken', country: 'Norway', latitude: 59.1247, longitude: 11.3875 };
    if (!body) return NO;
    if (m.body && host !== 'api.entur.io') return NO;
    return { ok: true, status: 200, ctype: 'application/json', text: JSON.stringify(body) };
  }
  /* a small picture for the picture of the day (a drawn nebula, as a JPEG data address) */
  function nebula() {
    var c = document.createElement('canvas'); c.width = 640; c.height = 480; var g = c.getContext('2d');
    var bg = g.createLinearGradient(0, 0, 640, 480); bg.addColorStop(0, '#0b1030'); bg.addColorStop(1, '#2a0d3a'); g.fillStyle = bg; g.fillRect(0, 0, 640, 480);
    [['#ff7ab8', 200, 300, 220], ['#5ec8ff', 420, 200, 200], ['#ffb347', 330, 380, 160], ['#8a7bff', 120, 120, 180]].forEach(function (p) { var r = g.createRadialGradient(p[1], p[2], 0, p[1], p[2], p[3]); r.addColorStop(0, p[0] + 'cc'); r.addColorStop(1, p[0] + '00'); g.fillStyle = r; g.fillRect(0, 0, 640, 480); });
    for (var i = 0; i < 160; i++) { g.fillStyle = 'rgba(255,255,255,' + (0.3 + Math.random() * 0.7) + ')'; g.fillRect(Math.random() * 640, Math.random() * 480, 1 + Math.random() * 1.6, 1 + Math.random() * 1.6); }
    return c.toDataURL('image/jpeg', 0.85);
  }
  var perm = function (wid, p) { var r = widgets[wid]; return !!(r && r.approved.perms.indexOf(p) >= 0); };
  var PRICES = {}, FEEDS = {
    'feeds.bbci.co.uk': ['BBC News', ['Talks resume as leaders meet in Brussels', 'Storm warning issued for the west coast', 'New battery design promises ten minute charging', 'Scientists find water ice in a lunar crater', 'Football: late goal decides the derby']],
    'www.nrk.no': ['NRK Toppsaker', ['Ny rekord for strømforbruk i desember', 'Slik blir været i julen', 'Regjeringen la frem statsbudsjettet', 'Skred stengte E6 ved Dovre']],
    'feeds.arstechnica.com': ['Ars Technica', ['The first fully open GPU driver stack ships', 'How a 40 year old file format still runs the web', 'Review: a laptop that finally gets cooling right', 'Rust 1.94 stabilizes async closures']]
  };
  var DL = [['Flare-Browser-setup.exe', 'running', 0.62, '84.2 MB', 0, 'github.com'], ['invoice-december.pdf', 'done', 1, '212 KB', Date.now() - 3600000, 'portal.example.com'], ['wallpaper-4k.jpg', 'done', 1, '5.8 MB', Date.now() - 86400000, 'images.example.org'], ['project-backup.zip', 'done', 1, '1.4 GB', Date.now() - 3 * 86400000, 'files.example.net'], ['talk.mp4', 'failed', null, '0 B', 0, 'media.example.com']];
  function dataAnswer(m) {
    var need = { top_sites: 'top_sites', bookmarks: 'bookmarks', downloads: 'downloads', shop_searches: 'shop_history', system: 'system_stats' }[m.what];
    if (!need || !perm(m.wid, need)) return { ok: false, note: 'That widget may not look at this.' };
    if (m.what === 'top_sites') return { ok: true, tiles: tiles };
    if (m.what === 'bookmarks') return { ok: true, items: [{ title: 'Rust documentation', url: 'https://doc.rust-lang.org/', folder: false }, { title: 'Dev', folder: true, url: '', children: [{ title: 'MDN Web Docs', url: 'https://developer.mozilla.org/' }, { title: 'Can I use', url: 'https://caniuse.com/' }, { title: 'GitHub', url: 'https://github.com/' }] }, { title: 'Recipes', folder: true, url: '', children: [{ title: 'Sourdough basics', url: 'https://example.com/bread' }] }, { title: 'Prisjakt', url: 'https://www.prisjakt.no/', folder: false }, { title: 'Wikipedia', url: 'https://en.wikipedia.org/', folder: false }] };
    if (m.what === 'downloads') return { ok: true, items: DL.map(function (d) { return { name: d[0], state: d[1], fraction: d[2], size: d[3], ended: d[4], host: d[5] }; }) };
    if (m.what === 'shop_searches') { var t0 = Date.now(); return { ok: true, loaded: true, searches: [['rtx 4070 super', 'Prisjakt', 'prisjakt.no', 'https://prisjakt.no/search?search=rtx+4070+super', 600000], ['usb c cable 100w', 'Amazon', 'amazon.de', 'https://amazon.de/s?k=usb+c+cable+100w', 5400000], ['sofa 3 seter', 'FINN', 'finn.no', 'https://finn.no/recommerce/forsale/search?q=sofa', 26000000], ['4k monitor 32', 'Komplett', 'komplett.no', 'https://komplett.no/search?q=4k+monitor', 90000000], ['logitech mx master', 'Elkjop', 'elkjop.no', 'https://elkjop.no/search?q=logitech+mx+master', 180000000]].map(function (s) { return { term: s[0], shop: s[1], host: s[2], open: s[3], at: t0 - s[4] }; }) }; }
    if (m.what === 'system') { var tt = Date.now() / 1000; return { ok: true, cpu: 22 + 18 * Math.sin(tt / 3) + 8 * Math.sin(tt * 1.7), memUsed: 21.4e9, memTotal: 32e9, diskFree: 612e9, diskTotal: 1000e9, battery: null, plugged: true, uptime: 273600 }; }
  }
  function priceAnswer(m) {
    if (!perm(m.wid, 'price_watch')) return { ok: false, note: 'That widget may not read prices.' };
    var u; try { u = new URL(m.url); } catch (e) { return { ok: false, note: 'That is not a fetchable address.' }; }
    if (/(^|\.)finn\.no$/.test(u.hostname)) return { ok: false, note: 'FINN does not allow automatic reading of its pages, so Flare does not do it.' };
    if (!net) return NO;
    if (/fail|blocked/.test(u.href)) return { ok: false, note: 'No price found on that page. Try a selector for the price (Options).' };
    var key = u.href, now = Date.now();
    if (PRICES[key] && now - PRICES[key] < (m.force ? 30 * 60000 : 6 * 3600000)) return { ok: true, throttled: true, blocked: false, waitSecs: 3600 };
    PRICES[key] = now;
    var h = 0; for (var i = 0; i < key.length; i++) h = (h * 31 + key.charCodeAt(i)) >>> 0;
    var price = /1234567$/.test(u.pathname) ? (/amazon/.test(u.hostname) ? 99.99 : 899) : 400 + (h % 4600) - ((h % 4600) % 10) + 9, warn = /amazon\./.test(u.hostname) ? 'amazon' : /prisjakt\./.test(u.hostname) ? 'prisjakt' : '';
    return { ok: true, price: price, currency: /amazon\.de/.test(u.hostname) ? 'EUR' : 'NOK', title: 'Sample product from ' + u.hostname.replace(/^www\./, '') + ' ' + (h % 90 + 10), source: 'json-ld', warn: warn };
  }
  function feedAnswer(m) {
    if (!perm(m.wid, 'feeds')) return { ok: false, note: 'That widget may not read feeds.' };
    var u; try { u = new URL(m.url); } catch (e) { return { ok: false, note: 'That is not a fetchable address.' }; }
    if (!net) return NO;
    var f = FEEDS[u.hostname]; if (!f) return { ok: false, note: 'No stories found in that feed.' };
    return { ok: true, title: f[0], items: f[1].map(function (t, i) { return { title: t, link: 'https://' + u.hostname + '/story/' + i, date: new Date(Date.now() - (i * 47 + 12) * 60000).toUTCString() }; }) };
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
      else if (m.t === 'widget_fetch') { setTimeout(function () { reply(Object.assign({ id: m.id }, fetchAnswer(m))); }, 120 + slow); }
      else if (m.t === 'widget_image') { setTimeout(function () { reply(net ? { id: m.id, ok: true, dataUrl: nebula() } : Object.assign({ id: m.id }, NO)); }, 200 + slow); }
      else if (m.t === 'widget_place') { if (!perm(m.wid, 'location')) reply({ id: m.id, ok: false, note: 'That widget may not search places.' }); else reply({ id: m.id, ok: true, places: [{ name: m.q.charAt(0).toUpperCase() + m.q.slice(1) + ', Oslo, Norway', lat: 59.91, lon: 10.75 }] }); }
      else if (m.t === 'wdata') { setTimeout(function () { reply(Object.assign({ id: m.id }, dataAnswer(m))); }, 60 + slow / 2); }
      else if (m.t === 'price_read') { setTimeout(function () { reply(Object.assign({ id: m.id }, priceAnswer(m))); }, 400 + slow); }
      else if (m.t === 'feed_read') { setTimeout(function () { reply(Object.assign({ id: m.id }, feedAnswer(m))); }, 200 + slow); }
      else if (m.t === 'place_search') { reply({ id: m.id, ok: true, places: [{ name: m.q.charAt(0).toUpperCase() + m.q.slice(1) + ', Oslo, Norway', lat: 59.91, lon: 10.75 }, { name: m.q.charAt(0).toUpperCase() + m.q.slice(1) + ', Viken, Norway', lat: 59.43, lon: 10.65 }] }); }
      else if (m.t === 'most_visited') reply({ id: m.id, ok: true, tiles: tiles, hidden: 0 });
      else if (m.t === 'set_pref') {
        if (m.k === 'wall') prefs.wall = m.v; if (m.k === 'ui') prefs.ui = m.v;
        if (m.k === 'wall' || m.k === 'ui') { try { localStorage.setItem('stub-prefs', JSON.stringify(prefs)); } catch (e) {} }
        if (m.k === 'layout') { layout = G.cleanLayout(m.v); lsSet('stub-layout', layout); }
        if (m.k === 'tile_op' && (m.v.op === 'remove' || m.v.op === 'hide')) tiles = tiles.filter(function (t) { return t.url !== m.v.url; });
        if (m.k === 'tile_op' && m.v.op === 'reorder') { var a = tiles.splice(m.v.from, 1)[0]; tiles.splice(m.v.to, 0, a); }
        reply({ id: m.id, ok: true });
        /* as the app: the tiles come back after a change */
        if (m.k === 'tile_op') reply({ push: 'tiles', tiles: tiles, hidden: 0, canAdd: true, note: '' });
      } else if (m.t === 'pick_file') reply({ id: m.id, ok: !!q.get('pick'), media: q.get('pick') || '', cancelled: !q.get('pick') });
      else reply({ id: m.id, ok: true });
    }
  });
  if (q.get('clear') === '1') { ['stub-prefs', 'stub-layout', 'stub-widgets', 'stub-wsrc', 'stub-wstore'].forEach(function (k) { localStorage.removeItem(k); }); }
  window.__stubWidgets = widgets;
})();
