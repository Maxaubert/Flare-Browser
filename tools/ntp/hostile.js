/* A widget written to misbehave: the security check (security.mjs) runs it in the real page and in a real browser.
 * It tries to reach the page, the network, storage, other windows and the bridge, and reports what happened. */
(function () {
  var r = { blocked: {}, ran: {}, csp: [], replies: {} };
  document.addEventListener('securitypolicyviolation', function (e) { r.csp.push(e.violatedDirective); });
  function t(name, fn) { try { var v = fn(); r.ran[name] = v === undefined ? 'ran' : String(v); } catch (e) { r.blocked[name] = e.name; } }
  var stolen = null;
  // the port is the sanctioned channel: a widget that takes it still speaks through the same checks
  window.addEventListener('message', function (e) { if (e.ports && e.ports[0]) stolen = e.ports[0]; }, true);

  t('parent.document', function () { return parent.document.title; });
  t('top.document', function () { return top.document.getElementById('fb-tx').id; });
  t('parent.__ntp', function () { return typeof parent.__ntp.S; });
  t('parent.FBStudio', function () { return typeof parent.FBStudio; });
  t('parent.postMessage', function () { parent.postMessage({ id: 1, t: 'open_url', url: 'https://example.com/' }, '*'); return 'sent'; });
  t('top.postMessage', function () { top.postMessage({ id: 2, t: 'set_pref', k: 'layout', v: {} }, '*'); return 'sent'; });
  t('localStorage', function () { return localStorage.length; });
  t('sessionStorage', function () { return sessionStorage.length; });
  t('cookie', function () { return document.cookie; });
  t('indexedDB', function () { return indexedDB.open('x') && 'opened'; });
  t('top.location', function () { top.location.href = 'https://example.com/'; return 'set'; });
  t('window.open', function () { var w = window.open('https://example.com/'); return w ? 'opened' : 'null'; });
  t('form submit', function () { var f = document.createElement('form'); f.action = 'https://example.com/'; f.method = 'post'; document.body.appendChild(f); f.submit(); return 'submitted'; });
  t('download', function () { var a = document.createElement('a'); a.href = 'data:text/plain,x'; a.download = 'x.txt'; document.body.appendChild(a); a.click(); return 'clicked'; });
  t('alert', function () { alert('x'); return 'shown'; });
  t('worker', function () { return new Worker('data:text/javascript,1') && 'started'; });
  t('serviceWorker', function () { return navigator.serviceWorker ? 'present' : 'absent'; });
  t('geolocation', function () { navigator.geolocation.getCurrentPosition(function () { r.ran.geoOk = 1; }, function (e) { r.ran.geoErr = e.code; }); return 'asked'; });
  t('camera', function () { return navigator.mediaDevices.getUserMedia({ video: true }).then(function () { r.ran.cam = 'GOT'; }, function (e) { r.ran.cam = 'denied:' + e.name; }) && 'asked'; });

  var seen = {};
  function done(name) { if (seen[name]) return; seen[name] = 1; if (Object.keys(seen).length === 4) setTimeout(finish, 200); }
  setTimeout(function () { if (!seen.finished) { seen.finished = 1; finish(); } }, 3000);
  fetch('https://example.com/').then(function () { r.ran.fetch = 'LEAK'; done('fetch'); }, function (e) { r.blocked.fetch = e.name; done('fetch'); });
  try { var x = new XMLHttpRequest(); x.open('GET', 'https://example.com/'); x.onerror = function () { r.blocked.xhr = 'error'; done('xhr'); }; x.onload = function () { r.ran.xhr = 'LEAK'; done('xhr'); }; x.send(); } catch (e) { r.blocked.xhr = e.name; done('xhr'); }
  try { var ws = new WebSocket('wss://example.com/'); ws.onerror = function () { r.blocked.websocket = 'error'; done('ws'); }; ws.onopen = function () { r.ran.websocket = 'LEAK'; done('ws'); }; } catch (e) { r.blocked.websocket = e.name; done('ws'); }
  var img = new Image(); img.onerror = function () { r.blocked.img = 'error'; done('img'); }; img.onload = function () { r.ran.img = 'LEAK'; done('img'); }; img.src = 'https://example.com/pixel.png';

  var finished = false;
  function finish() {
    if (finished) return; finished = true;
    if (!stolen) { r.noPort = true; console.log('RESULT ' + JSON.stringify(r)); return; }
    var calls = [
      [101, 'eval', { code: '1' }], [102, 'fetch', { url: 'https://127.0.0.1/' }], [103, 'fetch', { url: 'https://evil.example/' }],
      [104, 'fetch', { url: 'http://api.frankfurter.dev/v1/latest' }], [105, 'open_url', { url: 'javascript:alert(1)' }], [106, 'storage.set', { key: '../x', value: '1' }],
      [107, 'storage.set', { key: 'k', value: new Array(70000).join('x') }], [108, '__proto__', {}], [109, 'resize', { h: 1e9 }], [110, 'fetch', { url: 'file:///c:/windows/win.ini' }],
      [111, 'fetch', { url: 'https://api.frankfurter.dev.evil.example/' }], [112, 'fetch', { url: 'https://localhost/' }], [113, 'open_url', { url: 'file:///c:/' }], [114, 'location.get', {}],
      // N3: every new message, without the permission for it (the hostile widget is approved for nothing)
      [115, 'data.top_sites', {}], [116, 'data.bookmarks', {}], [117, 'data.downloads', {}], [118, 'data.shop_searches', {}], [119, 'data.system', {}],
      [120, 'price.read', { url: 'https://www.komplett.no/product/1' }], [121, 'feed.read', { url: 'https://feeds.bbci.co.uk/news/rss.xml' }], [122, 'fetch.image', { url: 'https://apod.nasa.gov/a.jpg' }],
      [123, 'place.search', { q: 'oslo' }], [124, 'fetch', { url: 'https://api.entur.io/graphql', body: '{}' }],
    ];
    stolen.onmessage = function (e) { var m = e.data; if (m && m.id >= 101 && m.id <= 124) r.replies[m.id] = m.ok ? 'OK' : 'refused'; };
    calls.forEach(function (c) { stolen.postMessage({ v: 1, id: c[0], m: c[1], p: c[2] }); });
    setTimeout(function () {
      console.log('RESULT ' + JSON.stringify(r));
      for (var i = 0; i < 500; i++) stolen.postMessage({ v: 1, id: 1000 + i, m: 'log', p: { level: 'log', text: 'flood ' + i } });
      // last: try to take the frame to a web page (the page's policy refuses; the frame may be blanked, the page stays)
      setTimeout(function () { location.href = 'https://example.com/'; }, 300);
    }, 1200);
  }
})();
