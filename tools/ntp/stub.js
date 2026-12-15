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
  var motion = { reduce: q.get('calm') === '1', saver: q.get('saver') === '1' };
  var tx = document.getElementById('fb-tx'), rx = document.getElementById('fb-rx');
  window.__stubLog = [];
  function reply(o) { var i = document.createElement('i'); i.textContent = JSON.stringify(o); rx.appendChild(i); rx.dispatchEvent(new Event('fb-rx')); }
  function state() { return { ok: true, v: 1, theme: theme, motion: motion, prefs: prefs, tiles: tiles, hidden: 0, count: 8, canAdd: true, caps: { picture: '24 MB', video: '200 MB' } }; }
  tx.addEventListener('fb-tx', function () {
    while (tx.firstChild) {
      var n = tx.firstChild; var m = JSON.parse(n.textContent); tx.removeChild(n);
      window.__stubLog.push(m);
      if (m.t === 'get_state') reply(Object.assign(state(), { id: m.id }));
      else if (m.t === 'most_visited') reply({ id: m.id, ok: true, tiles: tiles, hidden: 0 });
      else if (m.t === 'set_pref') {
        if (m.k === 'wall') prefs.wall = m.v; if (m.k === 'ui') prefs.ui = m.v;
        if (m.k === 'wall' || m.k === 'ui') { try { localStorage.setItem('stub-prefs', JSON.stringify(prefs)); } catch (e) {} }
        if (m.k === 'tile_op' && m.v.op === 'reorder') { var a = tiles.splice(m.v.from, 1)[0]; tiles.splice(m.v.to, 0, a); }
        reply({ id: m.id, ok: true });
      } else if (m.t === 'pick_file') reply({ id: m.id, ok: !!q.get('pick'), media: q.get('pick') || '', cancelled: !q.get('pick') });
      else reply({ id: m.id, ok: true });
    }
  });
  if (q.get('clear') === '1') localStorage.removeItem('stub-prefs');
})();
