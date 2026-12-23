/* Flare new tab: the built-in widgets about the person's own browser and PC (look N3): search, most visited, quick links,
 * bookmarks, recent downloads, system stats and notes. They read through closed, read-only bridge messages that each
 * need their own permission; none of them has any network. */
(function (root) {
  'use strict';

  function build(H) {
    var def = H.def, S = H.S;

    /* the look of a letter chip (the widgets draw them in their own scripts) */
    var CHIP_CSS = '.chip{display:grid;place-items:center;width:30px;height:30px;border-radius:10px;color:#fff;font:700 14px var(--font-display);flex:none;box-shadow:inset 0 -8px 12px rgba(0,0,0,.16),0 4px 10px -4px rgba(0,0,0,.4)}';

    /* ------------------------------------------------------------------------------------------------ search */
    function searchJs() {
      var ENG = [
        { n: 'Google', u: 'https://www.google.com/search?q=', c: '#4c8bf5' }, { n: 'DuckDuckGo', u: 'https://duckduckgo.com/?q=', c: '#e0572a' },
        { n: 'Bing', u: 'https://www.bing.com/search?q=', c: '#1b8f87' }, { n: 'Brave', u: 'https://search.brave.com/search?q=', c: '#fb542b' },
        { n: 'Wikipedia', u: 'https://en.wikipedia.org/w/index.php?search=', c: '#8a8f98' }, { n: 'YouTube', u: 'https://www.youtube.com/results?search_query=', c: '#e5322d' },
        { n: 'GitHub', u: 'https://github.com/search?q=', c: '#6e5cd6' }, { n: 'Maps', u: 'https://www.google.com/maps/search/', c: '#2fa36b' }
      ];
      var cur = 0, root = document.getElementById('root');
      root.innerHTML = '<form id="f" autocomplete="off"><span class="lead"></span><input id="q" placeholder="Search" maxlength="300" aria-label="Search"><button class="go" aria-label="Search">' + widget.ui.icon('search', 18) + '</button></form><div class="eng" id="e" role="tablist"></div>';
      var inp = document.getElementById('q'), box = document.getElementById('e'), lead = root.querySelector('.lead');
      ENG.forEach(function (e, i) {
        var b = document.createElement('button'); b.type = 'button'; b.setAttribute('role', 'tab'); b.innerHTML = '<i></i><span></span>'; b.querySelector('i').style.background = e.c; b.querySelector('span').textContent = e.n;
        b.addEventListener('click', function () { pick(i); inp.focus(); }); box.appendChild(b);
      });
      function pick(i) { cur = i; Array.prototype.forEach.call(box.children, function (b, k) { b.setAttribute('aria-selected', String(k === i)); }); lead.style.background = ENG[i].c; lead.textContent = ENG[i].n.charAt(0); inp.placeholder = 'Search with ' + ENG[i].n; widget.storage.set('eng', i); }
      document.getElementById('f').addEventListener('submit', function (e) {
        e.preventDefault(); var q = inp.value.trim(); if (!q) return;
        widget.openUrl(ENG[cur].u + encodeURIComponent(q)); inp.value = '';
      });
      widget.storage.get('eng', -1).then(function (i) { var d = ENG.map(function (e) { return e.n; }).indexOf(widget.options.engine); pick(i >= 0 && i < ENG.length ? i : d >= 0 ? d : 0); });
      widget.onOptions(function (o) { var d = ENG.map(function (e) { return e.n; }).indexOf(o.engine); if (d >= 0) pick(d); });
    }
    var SEARCH_HTML = '<style>body{padding:14px 16px;display:flex;flex-direction:column;justify-content:center;gap:12px}#f{display:flex;align-items:center;gap:10px;height:50px;padding:0 6px 0 8px;border-radius:25px;background:var(--t-field);border:1px solid var(--t-line);transition:border-color .2s,box-shadow .3s,background .2s}#f:focus-within{border-color:var(--t-accent);box-shadow:0 0 0 4px color-mix(in srgb,var(--t-accent) 22%,transparent);background:var(--t-hover)}.lead{width:34px;height:34px;border-radius:50%;display:grid;place-items:center;font:700 15px var(--font-display);color:#fff;flex:none;transition:background .3s}#q{flex:1;min-width:0;border:0;background:none;font:400 16px var(--font);padding:0}#q:focus{border:0}.go{width:38px;height:38px;border:0;border-radius:50%;background:var(--t-accent);color:var(--t-on-accent);cursor:pointer;display:grid;place-items:center;transition:transform .4s var(--spring)}.go:hover{transform:scale(1.08)}.eng{display:flex;gap:6px;flex-wrap:wrap;justify-content:center}.eng button{display:inline-flex;align-items:center;gap:6px;height:28px;padding:0 11px 0 9px;border:0;border-radius:14px;background:var(--t-hover);color:var(--t-text-soft);font-size:12px;cursor:pointer;transition:background .2s,color .2s,transform .4s var(--spring)}.eng button:hover{background:var(--t-hover-hi);transform:translateY(-1px)}.eng i{width:8px;height:8px;border-radius:50%}.eng button[aria-selected=true]{background:var(--t-hover-hi);color:var(--t-text);font-weight:600;box-shadow:inset 0 0 0 1.5px var(--t-accent)}@media (max-height:120px){.eng{display:none}}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------- most visited */
    function topsitesJs() {
      var root = document.getElementById('root');
      function load() {
        return widget.data.topSites().then(function (tiles) {
          var n = +widget.options.count || 8; tiles = tiles.slice(0, n);
          if (!tiles.length) { widget.ui.state(root, 'empty', 'Nothing yet', 'The sites you visit most show up here.'); return; }
          root.innerHTML = '<div class="grid"></div>';
          var g = root.firstChild;
          tiles.forEach(function (t, i) {
            var a = document.createElement('button'); a.className = 'tl w-fade'; a.style.animationDelay = i * 40 + 'ms'; a.title = t.label;
            var ic = document.createElement('span'); ic.className = 'ic';
            if (t.icon && /^data:image\/png;base64,[A-Za-z0-9+\/=]+$/.test(t.icon)) { var im = document.createElement('img'); im.src = t.icon; im.alt = ''; ic.appendChild(im); } else { ic.textContent = String(t.letter || '?').slice(0, 2); ic.style.background = /^rgb\(\d{1,3},\d{1,3},\d{1,3}\)$/.test(t.tint) ? t.tint : '#666'; ic.classList.add('lt'); }
            a.appendChild(ic); if (widget.options.labels !== false) { var l = document.createElement('span'); l.className = 'lb w-ell'; l.textContent = t.host || t.label; a.appendChild(l); }
            a.addEventListener('click', function () { widget.openUrl(t.url); });
            g.appendChild(a);
          });
        }).catch(function (e) { widget.ui.state(root, 'error', 'Could not read your sites', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(60000, load); widget.onOptions(load);
    }
    var TOPSITES_HTML = '<style>body{padding:12px 14px}#root{height:100%;overflow:auto;scrollbar-width:thin}.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(78px,1fr));gap:8px;align-content:start}.tl{display:flex;flex-direction:column;align-items:center;gap:6px;padding:10px 4px 8px;border:0;border-radius:16px;background:none;cursor:pointer;color:var(--t-text);transition:background .2s,transform .5s var(--spring)}.tl:hover{background:var(--t-hover);transform:translateY(-3px)}.tl:active{transform:scale(.96)}.ic{width:46px;height:46px;border-radius:14px;display:grid;place-items:center;overflow:hidden;background:var(--t-hover);box-shadow:0 8px 16px -8px rgba(0,0,0,.5)}.ic img{width:30px;height:30px;object-fit:contain}.ic.lt{font:700 20px var(--font-display);color:#fff;box-shadow:inset 0 -10px 14px rgba(0,0,0,.16),0 8px 16px -8px rgba(0,0,0,.5)}.lb{font-size:11.5px;color:var(--t-text-soft);max-width:100%}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------- quick links */
    function linksJs() {
      var root = document.getElementById('root'), items = [], editing = false, open = {};
      function save() { widget.storage.set('items', items); }
      function okUrl(u) { return /^https?:\/\/[^\s]{3,1900}$/i.test(u); }
      function uid() { return Math.random().toString(36).slice(2, 9); }
      function row(it, parent) {
        var li = document.createElement('li'); li.className = 'w-fade';
        var chipEl = document.createElement('span'); chipEl.className = 'chip';
        if (it.kids) { chipEl.className = 'chip fo'; chipEl.innerHTML = widget.ui.icon('list', 15); chipEl.style.background = 'var(--t-accent)'; chipEl.style.color = 'var(--t-on-accent)'; }
        else { chipEl.textContent = (it.name.match(/[A-Za-z0-9]/) || ['?'])[0].toUpperCase(); var h = 0, s = widget.ui.host(it.url) || it.name; for (var i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0; chipEl.style.background = 'hsl(' + (h % 360) + ' 55% 52%)'; }
        var b = document.createElement('button'); b.className = 'lk'; b.appendChild(chipEl);
        var nm = document.createElement('span'); nm.className = 'w-grow w-ell'; nm.textContent = it.name; b.appendChild(nm);
        if (it.kids) { var cv = document.createElement('span'); cv.className = 'cv' + (open[it.id] ? ' o' : ''); cv.textContent = '›'; b.appendChild(cv); var n = document.createElement('small'); n.className = 'dim'; n.textContent = String(it.kids.length); b.insertBefore(n, cv); }
        b.addEventListener('click', function () { if (it.kids) { open[it.id] = !open[it.id]; draw(); } else widget.openUrl(it.url); });
        li.appendChild(b);
        if (editing) { var x = document.createElement('button'); x.className = 'x'; x.textContent = '×'; x.setAttribute('aria-label', 'Remove ' + it.name); x.addEventListener('click', function () { var arr = parent ? parent.kids : items; arr.splice(arr.indexOf(it), 1); save(); draw(); }); li.appendChild(x); }
        return li;
      }
      function draw() {
        root.innerHTML = '<div class="hd"><p class="w-title">Quick links</p><button class="ed" id="ed"></button></div><ul class="w-list lst" id="ul"></ul><div id="ad"></div>';
        var ed = root.querySelector('#ed'); ed.textContent = editing ? 'Done' : 'Edit'; ed.addEventListener('click', function () { editing = !editing; draw(); });
        var ul = root.querySelector('#ul');
        if (!items.length) { ul.innerHTML = '<li class="dim emp">Nothing here yet. Press Edit to add links and folders.</li>'; }
        items.forEach(function (it) {
          ul.appendChild(row(it, null));
          if (it.kids && open[it.id]) { var sub = document.createElement('ul'); sub.className = 'w-list sub'; it.kids.forEach(function (k) { sub.appendChild(row(k, it)); }); if (editing) sub.appendChild(adder(it)); ul.lastChild.appendChild(sub); }
        });
        if (editing) root.querySelector('#ad').appendChild(adder(null));
      }
      function adder(folder) {
        var f = document.createElement('form'); f.className = 'add'; f.autocomplete = 'off';
        f.innerHTML = '<input class="nm" placeholder="' + (folder ? 'Name' : 'Name (or a folder name)') + '" maxlength="40"><input class="ur" placeholder="https://" maxlength="300"><button class="w-btn" type="submit">Add</button>' + (folder ? '' : '<button class="w-btn ghost fb" type="button">Folder</button>');
        f.addEventListener('submit', function (e) {
          e.preventDefault(); var n = f.querySelector('.nm').value.trim(), u = f.querySelector('.ur').value.trim();
          if (!n) return; if (u && !/^https?:\/\//i.test(u)) u = 'https://' + u; if (!okUrl(u)) { f.querySelector('.ur').style.borderColor = 'var(--t-danger)'; return; }
          var arr = folder ? folder.kids : items; if (arr.length >= 30) return; arr.push({ id: uid(), name: n, url: u }); save(); draw();
        });
        var fb = f.querySelector('.fb'); if (fb) fb.addEventListener('click', function () { var n = f.querySelector('.nm').value.trim(); if (!n || items.length >= 30) return; var fo = { id: uid(), name: n, kids: [] }; items.push(fo); open[fo.id] = true; save(); draw(); });
        return f;
      }
      function clean(v) {
        function one(x, deep) { if (!x || typeof x.name !== 'string') return null; var o = { id: typeof x.id === 'string' ? x.id.slice(0, 12) : uid(), name: x.name.slice(0, 40) }; if (Array.isArray(x.kids) && !deep) { o.kids = x.kids.map(function (k) { return one(k, true); }).filter(function (k) { return k && k.url; }).slice(0, 30); return o; } if (typeof x.url === 'string' && okUrl(x.url)) { o.url = x.url; return o; } return null; }
        return Array.isArray(v) ? v.map(function (x) { return one(x, false); }).filter(Boolean).slice(0, 30) : [];
      }
      widget.storage.onChange('items', function () { widget.storage.get('items', []).then(function (v) { items = clean(v); if (![].some.call(root.querySelectorAll('input'), function (n) { return n.value; })) draw(); }); });
      widget.storage.get('items', null).then(function (v) { items = v === null ? [{ id: uid(), name: 'Wikipedia', url: 'https://en.wikipedia.org/' }, { id: uid(), name: 'Reading', kids: [{ id: uid(), name: 'Hacker News', url: 'https://news.ycombinator.com/' }, { id: uid(), name: 'Ars Technica', url: 'https://arstechnica.com/' }] }, { id: uid(), name: 'Maps', url: 'https://www.openstreetmap.org/' }] : clean(v); if (v === null) save(); open = {}; draw(); });
    }
    var LINKS_HTML = '<style>' + CHIP_CSS + 'body{padding:14px 14px 10px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;justify-content:space-between;align-items:center}.hd p{margin:0 0 6px 2px}.ed{border:0;background:var(--t-hover);color:var(--t-text-soft);height:24px;padding:0 10px;border-radius:12px;font-size:11.5px;cursor:pointer}.ed:hover{background:var(--t-hover-hi)}.lst{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -6px;padding:0 6px}.lst>li{padding:2px 0;border:0;display:flex;flex-wrap:wrap;align-items:center}.lk{flex:1;display:flex;align-items:center;gap:10px;border:0;background:none;padding:6px 8px;border-radius:12px;cursor:pointer;text-align:left;min-width:0;transition:background .2s}.lk:hover{background:var(--t-hover)}.chip{width:28px;height:28px;border-radius:9px;font-size:13px}.cv{font-size:18px;color:var(--t-dim);transition:transform .5s var(--spring)}.cv.o{transform:rotate(90deg)}small.dim,.dim{color:var(--t-dim)}.sub{width:100%;margin:0 0 4px 22px;padding-left:10px;border-left:2px solid var(--t-hover-hi)}.sub li{border:0;padding:1px 0;display:flex;align-items:center}.x{border:0;background:none;color:var(--t-dim);font-size:18px;width:28px;height:28px;border-radius:8px;cursor:pointer}.x:hover{background:var(--t-hover);color:var(--t-danger)}.add{display:flex;gap:6px;margin:6px 0 2px;width:100%;flex-wrap:wrap}.add input{flex:1 1 90px;min-width:0;height:30px}.add .w-btn{height:30px;padding:0 12px;font-size:12px}.emp{padding:14px 4px;font-size:12.5px}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------- bookmarks */
    function bookmarksJs() {
      var root = document.getElementById('root'), all = [], open = {}, q = '';
      function draw() {
        root.innerHTML = '<div class="hd"><p class="w-title">Bookmarks</p></div><input id="s" placeholder="Filter" maxlength="60"><ul class="w-list lst" id="ul"></ul>';
        var inp = root.querySelector('#s'); inp.value = q;
        inp.addEventListener('input', function () { q = inp.value.trim().toLowerCase(); list(); inp.focus(); });
        list();
      }
      function item(b, deep) {
        var li = document.createElement('li'); li.className = 'w-fade';
        var bt = document.createElement('button'); bt.className = 'bk'; bt.title = b.url || b.title;
        var c = document.createElement('span'); c.className = 'chip'; if (b.folder) { c.innerHTML = widget.ui.icon('star', 14); c.style.background = 'var(--t-accent)'; c.style.color = 'var(--t-on-accent)'; } else { c.textContent = ((b.title || b.url).match(/[A-Za-z0-9]/) || ['?'])[0].toUpperCase(); var h = 0, s = widget.ui.host(b.url) || b.title; for (var i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0; c.style.background = 'hsl(' + (h % 360) + ' 55% 52%)'; }
        bt.appendChild(c); var n = document.createElement('span'); n.className = 'w-grow w-ell'; n.textContent = b.title || widget.ui.host(b.url) || b.url; bt.appendChild(n);
        if (!b.folder) { var hs = document.createElement('small'); hs.className = 'dim w-ell hs'; hs.textContent = widget.ui.host(b.url); bt.appendChild(hs); } else { var cv = document.createElement('span'); cv.className = 'cv' + (open[b.title] ? ' o' : ''); cv.textContent = '›'; bt.appendChild(cv); }
        bt.addEventListener('click', function () { if (b.folder) { open[b.title] = !open[b.title]; list(); } else widget.openUrl(b.url); });
        li.appendChild(bt); return li;
      }
      function list() {
        var ul = root.querySelector('#ul'); ul.innerHTML = '';
        var shown = 0;
        all.forEach(function (b) {
          if (b.folder) {
            var kids = (b.children || []).filter(function (k) { return !q || (k.title + ' ' + k.url).toLowerCase().indexOf(q) >= 0; });
            if (q && !kids.length) return;
            var li = item(b, false); ul.appendChild(li); shown++;
            if (open[b.title] || q) { var sub = document.createElement('ul'); sub.className = 'w-list sub'; kids.forEach(function (k) { sub.appendChild(item(k, true)); shown++; }); li.appendChild(sub); }
          } else if (!q || (b.title + ' ' + b.url).toLowerCase().indexOf(q) >= 0) { ul.appendChild(item(b, false)); shown++; }
        });
        if (!shown) ul.innerHTML = '<li class="dim emp"></li>', ul.firstChild.textContent = all.length ? 'No bookmark matches.' : 'No bookmarks yet. Press Ctrl+D on a page to add one.';
      }
      function load() {
        return widget.data.bookmarks().then(function (items) { all = items; if (!root.querySelector('#ul')) draw(); else list(); })
          .catch(function (e) { widget.ui.state(root, 'error', 'Could not read your bookmarks', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading'); draw(); widget.every(30000, load);
    }
    var BOOKMARKS_HTML = '<style>' + CHIP_CSS + 'body{padding:14px 14px 10px}#root{height:100%;display:flex;flex-direction:column;gap:6px}.hd p{margin:0 0 2px 2px}#s{width:100%;height:32px;border-radius:16px;padding:0 14px}.lst{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -6px;padding:0 6px}.lst>li{padding:1px 0;border:0}.bk{width:100%;display:flex;align-items:center;gap:10px;border:0;background:none;padding:5px 8px;border-radius:12px;cursor:pointer;text-align:left;transition:background .2s}.bk:hover{background:var(--t-hover)}.chip{width:26px;height:26px;border-radius:8px;font-size:12px}.hs{max-width:34%;font-size:11px}.dim{color:var(--t-dim)}.cv{font-size:18px;color:var(--t-dim);transition:transform .5s var(--spring)}.cv.o{transform:rotate(90deg)}.sub{margin:0 0 4px 20px;padding-left:8px;border-left:2px solid var(--t-hover-hi)}.sub li{border:0;padding:0}.emp{padding:16px 6px;font-size:12.5px;border:0}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------- downloads */
    function downloadsJs() {
      var root = document.getElementById('root');
      var EXT = { pdf: '#e5534b', zip: '#d4a72c', rar: '#d4a72c', '7z': '#d4a72c', exe: '#5b8def', msi: '#5b8def', mp4: '#c25bd9', mkv: '#c25bd9', mp3: '#3ec28f', flac: '#3ec28f', png: '#4fb3d9', jpg: '#4fb3d9', jpeg: '#4fb3d9', gif: '#4fb3d9', webp: '#4fb3d9', doc: '#5b8def', docx: '#5b8def', xls: '#3ec28f', xlsx: '#3ec28f', iso: '#8a7bff', txt: '#8f8f8f' };
      function ago(ms) { return ms ? widget.ui.ago(ms) : ''; }
      function load() {
        return widget.data.downloads().then(function (items) {
          if (!items.length) { widget.ui.state(root, 'empty', 'No downloads yet', 'Files you download show up here.'); return; }
          root.innerHTML = '<div class="hd"><p class="w-title">Recent downloads</p></div><ul class="w-list lst"></ul>';
          var ul = root.querySelector('ul');
          items.forEach(function (d, i) {
            var ext = (String(d.name).split('.').pop() || '').toLowerCase().slice(0, 4), col = EXT[ext] || '#7a7f8c';
            var li = document.createElement('li'); li.className = 'w-fade'; li.style.animationDelay = i * 30 + 'ms';
            li.innerHTML = '<span class="ex"></span><div class="w-grow"><div class="nm w-ell"></div><div class="mt dim"></div><div class="pg"><i></i></div></div>';
            var ex = li.querySelector('.ex'); ex.textContent = ext || 'file'; ex.style.background = col;
            li.querySelector('.nm').textContent = d.name;
            var st = d.state === 'done' ? d.size + (d.host ? ' · ' + d.host : '') + (d.ended ? ' · ' + ago(d.ended) : '') : d.state === 'running' ? 'Downloading ' + (d.fraction != null ? Math.round(d.fraction * 100) + '%' : '') : d.state === 'paused' ? 'Paused' : d.state === 'cancelled' ? 'Cancelled' : d.state === 'interrupted' ? 'Interrupted' : 'Failed';
            li.querySelector('.mt').textContent = st;
            var pg = li.querySelector('.pg'); if (d.state === 'running' && d.fraction != null) { pg.firstChild.style.width = Math.round(d.fraction * 100) + '%'; pg.style.display = 'block'; }
            if (d.state === 'failed' || d.state === 'cancelled') li.classList.add('bad');
            ul.appendChild(li);
          });
        }).catch(function (e) { widget.ui.state(root, 'error', 'Could not read downloads', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.every(5000, load);
    }
    var DOWNLOADS_HTML = '<style>body{padding:14px 14px 8px}#root{height:100%;display:flex;flex-direction:column}.hd p{margin:0 0 4px 2px}.lst{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -6px;padding:0 6px}.lst li{display:flex;align-items:center;gap:11px;padding:8px 0}.ex{width:36px;height:40px;border-radius:9px 9px 9px 9px;display:grid;place-items:end center;padding-bottom:6px;color:#fff;font:700 9.5px var(--font);letter-spacing:.04em;text-transform:uppercase;flex:none;position:relative;box-shadow:inset 0 -12px 14px rgba(0,0,0,.16),0 6px 12px -6px rgba(0,0,0,.5)}.ex::before{content:"";position:absolute;right:0;top:0;width:11px;height:11px;background:rgba(255,255,255,.35);border-radius:0 9px 0 9px}.nm{font-weight:500}.mt{font-size:11.5px;margin-top:1px}.dim{color:var(--t-dim)}.pg{display:none;height:4px;border-radius:2px;background:var(--t-hover-hi);margin-top:5px;overflow:hidden}.pg i{display:block;height:100%;background:var(--t-accent);border-radius:2px;transition:width .6s}li.bad .nm{color:var(--t-dim);text-decoration:line-through}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------- system */
    function systemJs() {
      var root = document.getElementById('root'), hist = [], timer = 0, built = false;
      function gb(b) { return (b / 1073741824).toFixed(b > 107374182400 ? 0 : 1) + ' GB'; }
      function gauge(id, label) { return '<div class="g" id="' + id + '"><svg viewBox="0 0 100 100"><circle cx="50" cy="50" r="42" class="trk"/><circle cx="50" cy="50" r="42" class="arc" transform="rotate(-90 50 50)"/></svg><div class="gi"><b></b><span>' + label + '</span></div><small class="dim"></small></div>'; }
      function set(id, frac, big, small) {
        var g = document.getElementById(id); if (!g) return; var C = 2 * Math.PI * 42, arc = g.querySelector('.arc');
        arc.setAttribute('stroke-dasharray', C.toFixed(1)); arc.setAttribute('stroke-dashoffset', (C * (1 - Math.max(0, Math.min(1, frac)))).toFixed(1));
        g.className = 'g' + (frac > .9 ? ' hot' : frac > .75 ? ' warm' : '');
        g.querySelector('b').textContent = big; g.querySelector('small').textContent = small || '';
      }
      function up(s) { var d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60); return (d ? d + 'd ' : '') + h + 'h ' + m + 'm'; }
      function paint(s) {
        if (!built) {
          root.innerHTML = '<p class="w-title">This PC</p><div class="gs">' + gauge('gc', 'CPU') + gauge('gm', 'Memory') + gauge('gd', 'Disk') + '</div><div class="cpu"><svg viewBox="0 0 300 54" preserveAspectRatio="none"><path id="ca" fill="color-mix(in srgb,var(--t-accent) 20%,transparent)"/><path id="cl" fill="none" stroke="var(--t-accent)" stroke-width="1.6" stroke-linejoin="round"/></svg><span class="dim">CPU, last minute</span></div><div class="ft"><span id="bt"></span><span id="up" class="dim"></span></div>';
          built = true;
        }
        if (s.cpu != null) s = Object.assign({}, s, { cpu: Math.max(0, Math.min(100, +s.cpu || 0)) });
        if (s.cpu != null) { hist.push(s.cpu); if (hist.length > 60) hist.shift(); }
        set('gc', (s.cpu || 0) / 100, s.cpu == null ? '..' : Math.round(s.cpu) + '%', hist.length > 1 ? 'busy' : 'reading');
        set('gm', s.memUsed / s.memTotal, Math.round(s.memUsed / s.memTotal * 100) + '%', gb(s.memUsed) + ' of ' + gb(s.memTotal));
        set('gd', 1 - s.diskFree / s.diskTotal, Math.round((1 - s.diskFree / s.diskTotal) * 100) + '%', gb(s.diskFree) + ' free');
        var sp = widget.ui.spark(hist.length > 1 ? hist : null, 300, 54, 2);
        if (sp) { document.getElementById('cl').setAttribute('d', sp.line); document.getElementById('ca').setAttribute('d', sp.area); }
        document.getElementById('bt').textContent = s.battery == null ? 'Mains power' : 'Battery ' + s.battery + '%' + (s.plugged ? ', charging' : '');
        document.getElementById('up').textContent = 'Up ' + up(s.uptime);
      }
      function load() { return widget.data.system().then(paint).catch(function (e) { widget.ui.state(root, 'error', 'Could not read the PC', String(e.message || e).slice(0, 80)); built = false; }); }
      widget.ui.state(root, 'loading');
      // two seconds, and only while the card is on screen (every() rests while hidden)
      widget.every(2000, load);
    }
    var SYSTEM_HTML = '<style>body{padding:14px 16px 10px}#root{height:100%;display:flex;flex-direction:column}.w-title{margin-bottom:6px}.gs{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}.g{position:relative;text-align:center}.g svg{width:100%;display:block}.trk{fill:none;stroke:var(--t-hover-hi);stroke-width:8}.arc{fill:none;stroke:var(--t-accent);stroke-width:8;stroke-linecap:round;transition:stroke-dashoffset .8s var(--ease,ease),stroke .4s}.g.warm .arc{stroke:#e8b53d}.g.hot .arc{stroke:#ff7a6a}.gi{position:absolute;left:0;right:0;top:0;aspect-ratio:1;display:flex;flex-direction:column;align-items:center;justify-content:center}.gi b{font:300 clamp(16px,2.6vw,24px) var(--font-display);font-variant-numeric:tabular-nums}.gi span{font-size:10.5px;color:var(--t-dim);letter-spacing:.06em;text-transform:uppercase}.g small{display:block;font-size:10.5px;margin-top:2px}.dim{color:var(--t-dim)}.cpu{position:relative;flex:1;min-height:40px;margin-top:10px;border-radius:14px;background:var(--t-hover);overflow:hidden}.cpu svg{position:absolute;inset:0;width:100%;height:100%}.cpu span{position:absolute;left:8px;top:6px;font-size:10px;padding:1px 7px;border-radius:8px;background:color-mix(in srgb,var(--t-ground-solid) 80%,transparent)}.ft{display:flex;justify-content:space-between;font-size:12px;margin-top:8px}@media (max-height:260px){.cpu{display:none}}</style><div id="root"></div>';

    /* -------------------------------------------------------------------------------------------- notes */
    function notesJs() {
      var root = document.getElementById('root'), text = '', preview = false, loaded = false, timer = 0;
      root.innerHTML = '<div class="hd"><p class="w-title">Notes</p><span id="st" class="dim"></span><div class="sg"><button id="e" aria-pressed="true">Write</button><button id="p" aria-pressed="false">Read</button></div></div><textarea id="ta" spellcheck="false" placeholder="Type anything. Markdown works: # heading, **bold**, *italic*, `code`, - list, - [ ] task, [link](https://...). It stays on this PC."></textarea><div id="pv" class="pv w-scroll" hidden></div><div class="ft dim"><span id="wc"></span></div>';
      var ta = document.getElementById('ta'), pv = document.getElementById('pv'), st = document.getElementById('st');
      function inline(parent, s) {
        var re = /(\*\*[^*]+\*\*|\*[^*\s][^*]*\*|`[^`]+`|\[[^\]]+\]\(https?:\/\/[^)\s]+\))/g, last = 0, m;
        while ((m = re.exec(s))) {
          if (m.index > last) parent.appendChild(document.createTextNode(s.slice(last, m.index)));
          var t = m[0], e;
          if (t.charAt(0) === '`') { e = document.createElement('code'); e.textContent = t.slice(1, -1); }
          else if (t.slice(0, 2) === '**') { e = document.createElement('strong'); inline(e, t.slice(2, -2)); }
          else if (t.charAt(0) === '*') { e = document.createElement('em'); inline(e, t.slice(1, -1)); }
          else { var mm = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/.exec(t); e = document.createElement('a'); e.textContent = mm[1]; (function (u) { e.addEventListener('click', function () { widget.openUrl(u); }); })(mm[2]); }
          parent.appendChild(e); last = m.index + t.length;
        }
        if (last < s.length) parent.appendChild(document.createTextNode(s.slice(last)));
      }
      function render() {
        pv.textContent = ''; var lines = text.split('\n'), list = null;
        lines.forEach(function (ln, idx) {
          var m;
          if ((m = /^(#{1,3})\s+(.*)$/.exec(ln))) { list = null; var h = document.createElement('h' + (m[1].length + 1)); inline(h, m[2]); pv.appendChild(h); }
          else if ((m = /^\s*[-*]\s+\[( |x|X)\]\s+(.*)$/.exec(ln))) { if (!list) { list = document.createElement('ul'); list.className = 'tl'; pv.appendChild(list); } var li = document.createElement('li'), on = m[1] !== ' '; li.className = on ? 'done' : ''; var cb = document.createElement('button'); cb.className = 'cb'; cb.setAttribute('aria-label', on ? 'Mark not done' : 'Mark done'); if (on) cb.innerHTML = '<svg viewBox="0 0 16 16"><path d="M4 8.4l2.6 2.6L12 5.6"/></svg>'; (function (i) { cb.addEventListener('click', function () { var all = text.split('\n'); all[i] = all[i].replace(/\[( |x|X)\]/, on ? '[ ]' : '[x]'); text = all.join('\n'); ta.value = text; changed(); render(); }); })(idx); li.appendChild(cb); var sp = document.createElement('span'); inline(sp, m[2]); li.appendChild(sp); list.appendChild(li); }
          else if ((m = /^\s*[-*]\s+(.*)$/.exec(ln))) { if (!list || list.className === 'tl') { list = document.createElement('ul'); pv.appendChild(list); } var l2 = document.createElement('li'); inline(l2, m[1]); list.appendChild(l2); }
          else if (!ln.trim()) { list = null; }
          else { list = null; var p = document.createElement('p'); inline(p, ln); pv.appendChild(p); }
        });
        if (!text.trim()) { var e = document.createElement('p'); e.className = 'dim'; e.textContent = 'Nothing written yet.'; pv.appendChild(e); }
      }
      function counts() { var w = (text.trim().match(/\S+/g) || []).length; document.getElementById('wc').textContent = w + ' word' + (w === 1 ? '' : 's') + '  ·  ' + text.length + ' of 40000'; }
      function changed() { if (!loaded) return; counts(); st.textContent = 'Saving...'; clearTimeout(timer); timer = setTimeout(function () { timer = 0; widget.storage.set('text', text.slice(0, 40000)).then(function () { st.textContent = 'Saved'; setTimeout(function () { st.textContent = ''; }, 1200); }, function (e) { st.textContent = e.message; }); }, 500); }
      function mode(p) { preview = p; ta.hidden = p; pv.hidden = !p; document.getElementById('e').setAttribute('aria-pressed', String(!p)); document.getElementById('p').setAttribute('aria-pressed', String(p)); if (p) render(); else ta.focus(); }
      document.getElementById('e').addEventListener('click', function () { mode(false); }); document.getElementById('p').addEventListener('click', function () { mode(true); });
      ta.addEventListener('input', function () { text = ta.value.slice(0, 40000); changed(); });
      widget.storage.get('text', '').then(function (t) { text = String(t); ta.value = text; loaded = true; counts(); if (text.trim()) mode(true); });
      widget.storage.onChange('text', function () { widget.storage.get('text', '').then(function (t) { if (timer || String(t) === text) return; text = String(t); ta.value = text; counts(); if (preview) render(); }); });
      function size() { var f = (widget.options.fontSize || 14) + 'px'; ta.style.fontSize = f; pv.style.fontSize = f; }
      widget.ready.then(size); widget.onOptions(size);
    }
    var NOTES_HTML = '<style>body{padding:14px 16px 10px;display:flex;flex-direction:column}#root,body>*{min-height:0}.hd{display:flex;align-items:baseline;gap:8px}.hd p{margin:0 0 6px}#st,.dim{color:var(--t-dim);font-size:11px}.sg{margin-left:auto;display:flex;padding:2px;border-radius:12px;background:var(--t-hover)}.sg button{border:0;background:none;color:var(--t-text-soft);font-size:11.5px;height:22px;padding:0 10px;border-radius:10px;cursor:pointer}.sg button[aria-pressed=true]{background:var(--t-hover-hi);color:var(--t-text);font-weight:600}textarea{flex:1;resize:none;border:0;background:transparent;padding:0;border-radius:0;line-height:1.55;width:100%}textarea:focus{border:0}.pv{flex:1;line-height:1.55;user-select:text;overflow:auto}.pv h2,.pv h3,.pv h4{font-family:var(--font-display);margin:.7em 0 .3em;line-height:1.2}.pv h2{font-size:1.5em;font-weight:600}.pv h3{font-size:1.25em;font-weight:600}.pv h4{font-size:1.08em;font-weight:600;color:var(--t-text-soft)}.pv p{margin:.35em 0}.pv code{background:var(--t-hover);padding:1px 6px;border-radius:6px;font:12.5px Consolas,monospace}.pv ul{margin:.3em 0;padding-left:1.3em}.pv ul.tl{list-style:none;padding:0}.pv ul.tl li{display:flex;gap:10px;align-items:flex-start;padding:2px 0}.pv a{cursor:pointer}.cb{width:19px;height:19px;border-radius:6px;border:1.5px solid var(--t-dim);background:none;padding:0;cursor:pointer;display:grid;place-items:center;flex:none;margin-top:2px;transition:background .2s}.cb svg{width:13px;height:13px;fill:none;stroke:var(--t-on-accent);stroke-width:2.3;stroke-linecap:round;stroke-linejoin:round}li.done .cb{background:var(--t-accent);border-color:var(--t-accent)}li.done span{text-decoration:line-through;color:var(--t-dim)}.ft{font-size:11px;padding-top:6px;text-align:right}[hidden]{display:none!important}</style><div id="root"></div>';

    return [
      def('search', 'Search', '⌕', 'A search box with a choice of search engines. It remembers the last one.', { min: S(4, 2), default: S(6, 3), max: S(12, 4) },
        [{ key: 'engine', type: 'select', label: 'Start with', choices: ['Google', 'DuckDuckGo', 'Bing', 'Brave', 'Wikipedia', 'YouTube', 'GitHub', 'Maps'], default: 'DuckDuckGo' }], ['storage', 'open_url'], [], SEARCH_HTML, searchJs),
      def('topsites', 'Most visited', '▦', 'The sites you open most, as tiles with their icons.', { min: S(3, 2), default: S(6, 3), max: S(12, 6) },
        [{ key: 'count', type: 'select', label: 'Sites', choices: ['4', '6', '8', '12'], default: '6' }, { key: 'labels', type: 'toggle', label: 'Show names', default: true }], ['top_sites', 'open_url'], [], TOPSITES_HTML, topsitesJs),
      def('links', 'Quick links', '↗', 'Links of your own, with folders. Add and remove them with Edit.', { min: S(3, 3), default: S(4, 6), max: S(8, 12) },
        [], ['storage', 'open_url'], [], LINKS_HTML, linksJs),
      def('bookmarks', 'Bookmarks', '★', 'Your bookmarks and folders, with a filter.', { min: S(3, 4), default: S(4, 6), max: S(8, 12) },
        [], ['bookmarks', 'open_url'], [], BOOKMARKS_HTML, bookmarksJs),
      def('downloads', 'Downloads', '↓', 'Your latest downloads with their size and progress.', { min: S(3, 3), default: S(4, 5), max: S(8, 10) },
        [], ['downloads'], [], DOWNLOADS_HTML, downloadsJs),
      def('system', 'This PC', '⚙', 'Processor, memory, disk, battery and uptime. It looks every two seconds, only while you see it.', { min: S(3, 4), default: S(4, 5), max: S(6, 8) },
        [], ['system_stats'], [], SYSTEM_HTML, systemJs),
      def('notes', 'Notes', '✎', 'A page to write on, with Markdown you can read back and tick tasks in. It stays on this PC.', { min: S(2, 3), default: S(4, 6), max: S(12, 12) },
        [{ key: 'fontSize', type: 'number', label: 'Text size', min: 11, max: 22, default: 14 }], ['storage', 'open_url'], [], NOTES_HTML, notesJs)
    ];
  }

  if (typeof module !== 'undefined' && module.exports) module.exports = build;
  else (root.FBBuiltinParts = root.FBBuiltinParts || []).push(build);
})(typeof window !== 'undefined' ? window : globalThis);
