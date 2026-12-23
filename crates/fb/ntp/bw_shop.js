/* Flare new tab: the built-in shopping widgets (look N3).
 *
 * Price Watch reads the public page of a product the person added, at most once in six hours for each product (the app
 * keeps that rhythm, not the widget), looks for the price in the page's own product data (JSON-LD), then its meta tags,
 * then a selector the person gave, and keeps the history on this PC. It never logs in, sends no cookies, and stops
 * for a day at a shop that says no. FINN is not read at all (its rules forbid it). Amazon and Prisjakt are read only
 * where their robots.txt allows, with a warning, because they often refuse programs.
 *
 * Recent shopping searches is made only from this browser's own history: the app finds the shop searches in it and
 * hands over the search words and the shop, nothing else. It has no network at all. */
(function (root) {
  'use strict';

  function build(H) {
    var def = H.def, S = H.S;

    /* ------------------------------------------------------------------------------------------ price watch */
    function priceJs() {
      var root = document.getElementById('root'), items = [], adding = false, busy = {}, msg = '', DAY = 86400000, SIX = 6 * 3600000, MAX = 12;
      function save() { return widget.storage.set('items', items); }
      function uid() { return Math.random().toString(36).slice(2, 9); }
      function money(v, ccy) { if (v == null) return '-'; try { return new Intl.NumberFormat(undefined, { style: 'currency', currency: ccy || 'NOK', maximumFractionDigits: v >= 100 ? 0 : 2 }).format(v); } catch (e) { return String(Math.round(v * 100) / 100) + (ccy ? ' ' + ccy : ''); } }
      function clean(v) {
        return Array.isArray(v) ? v.filter(function (x) { return x && typeof x.url === 'string' && /^https:\/\//.test(x.url) && x.url.length < 2000; }).slice(0, MAX).map(function (x) {
          return { id: String(x.id || uid()).slice(0, 12), url: x.url, title: String(x.title || '').slice(0, 140), cur: isFinite(x.cur) ? +x.cur : null, ccy: String(x.ccy || '').slice(0, 3), added: x.added && isFinite(x.added.p) ? { p: +x.added.p, t: +x.added.t || 0 } : null, hist: Array.isArray(x.hist) ? x.hist.filter(function (h) { return Array.isArray(h) && isFinite(h[0]) && isFinite(h[1]); }).slice(-90) : [], target: isFinite(x.target) && x.target > 0 ? +x.target : 0, sel: String(x.sel || '').slice(0, 120), last: +x.last || 0, wait: +x.wait || 0, err: String(x.err || '').slice(0, 140), warn: x.warn === 'amazon' || x.warn === 'prisjakt' ? x.warn : '', below: x.below === true };
        }) : [];
      }
      function check(it, force) {
        if (busy[it.id]) return Promise.resolve();
        busy[it.id] = true; draw();
        return widget.price.read(it.url, { selector: it.sel, force: !!force }).then(function (r) {
          if (r.throttled) { if (r.blocked) it.wait = Date.now() + DAY; it.err = r.blocked ? 'The shop asked us to stop. Trying again tomorrow.' : ''; if (force) msg = 'Checked a little while ago. Flare keeps to every 6 hours; by hand it can be every 30 minutes.'; return; }
          var now = Date.now(); it.last = now; it.wait = 0; it.err = ''; it.warn = r.warn || it.warn;
          if (r.title && !it.title) it.title = r.title;
          if (!it.added) it.added = { p: r.price, t: now };
          var prev = it.cur; it.cur = r.price; it.ccy = r.currency || it.ccy;
          if (!it.hist.length || it.hist[it.hist.length - 1][1] !== r.price) it.hist.push([now, r.price]); else it.hist[it.hist.length - 1][0] = now;
          if (it.hist.length > 90) it.hist.shift();
          var below = it.target > 0 && r.price <= it.target;
          if (below && !it.below) widget.toast((it.title || widget.ui.host(it.url)).slice(0, 60) + ' is ' + money(r.price, it.ccy) + ', at or under your ' + money(it.target, it.ccy));
          else if (prev != null && r.price < prev * 0.95) widget.toast((it.title || widget.ui.host(it.url)).slice(0, 60) + ' dropped to ' + money(r.price, it.ccy));
          it.below = below;
        }).catch(function (e) { it.err = String(e.message || e).slice(0, 140); if (/stop|refuse|robots|FINN/i.test(it.err)) it.wait = Date.now() + DAY; }).then(function () { delete busy[it.id]; save(); draw(); });
      }
      function autoCheck() { var due = items.filter(function (i) { return !busy[i.id] && Date.now() - i.last > SIX + 60000 && !(i.wait > Date.now()); }); (function next() { var i = due.shift(); if (!i) return; check(i, false).then(function () { setTimeout(next, 5200); }); })(); }
      function card(it, k) {
        var c = document.createElement('div'); c.className = 'it w-fade' + (it.below ? ' hit' : ''); c.style.animationDelay = k * 40 + 'ms';
        var ch = it.added && it.cur != null ? (it.cur - it.added.p) : 0, pct = it.added && it.added.p ? ch / it.added.p * 100 : 0;
        var sp = widget.ui.spark(it.hist.map(function (h) { return h[1]; }), 84, 30, 2), down = ch < 0;
        c.innerHTML = '<div class="tp"><span class="hs"></span><span class="ck dim"></span></div><div class="ti"></div><div class="pr"><b class="cp"></b><span class="dl"></span><svg class="sp" viewBox="0 0 84 30" width="84" height="30"></svg></div><div class="bd"></div><div class="er"></div><div class="ac"></div>';
        c.querySelector('.hs').textContent = widget.ui.host(it.url);
        c.querySelector('.ck').textContent = busy[it.id] ? 'Checking...' : it.last ? 'Checked ' + widget.ui.ago(it.last) : 'Not checked yet';
        var ti = c.querySelector('.ti'); ti.textContent = it.title || widget.ui.host(it.url); ti.title = it.url; ti.addEventListener('click', function () { widget.openUrl(it.url); });
        c.querySelector('.cp').textContent = money(it.cur, it.ccy);
        var dl = c.querySelector('.dl'); if (it.added && it.hist.length > 1 && Math.abs(ch) > 0.004) { dl.textContent = (down ? '↓ ' : '↑ ') + Math.abs(pct).toFixed(1) + '%'; dl.className = 'dl ' + (down ? 'dn' : 'up'); } else { dl.textContent = it.hist.length > 1 ? 'No change' : ''; dl.className = 'dl'; }
        if (sp) c.querySelector('.sp').innerHTML = '<path d="' + sp.area + '" fill="' + (down ? 'rgba(95,211,154,.16)' : 'rgba(255,255,255,.07)') + '"/><path d="' + sp.line + '" fill="none" stroke="' + (down ? '#5fd39a' : 'var(--t-text-soft)') + '" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/><circle cx="' + sp.last.x.toFixed(1) + '" cy="' + sp.last.y.toFixed(1) + '" r="2.4" fill="' + (down ? '#5fd39a' : 'var(--t-accent)') + '"/>';
        var bd = c.querySelector('.bd');
        if (it.below) { var b = document.createElement('span'); b.className = 'w-pill drop'; b.textContent = 'At or under your target'; bd.appendChild(b); }
        if (it.target > 0 && !it.below) { var t = document.createElement('span'); t.className = 'w-pill'; t.textContent = 'Target ' + money(it.target, it.ccy); bd.appendChild(t); }
        if (it.added) { var a = document.createElement('span'); a.className = 'w-pill dim'; a.textContent = 'Since ' + new Date(it.added.t).toLocaleDateString(undefined, { day: 'numeric', month: 'short' }) + ' ' + money(it.added.p, it.ccy); bd.appendChild(a); }
        if (it.warn) { var w = document.createElement('span'); w.className = 'w-pill warn'; w.textContent = it.warn === 'amazon' ? 'Amazon often refuses' : 'Prisjakt often refuses'; bd.appendChild(w); }
        c.querySelector('.er').textContent = it.err;
        var ac = c.querySelector('.ac');
        var now = document.createElement('button'); now.textContent = 'Check now'; now.disabled = !!busy[it.id]; now.addEventListener('click', function () { msg = ''; check(it, true).then(function () { draw(); }); });
        var tg = document.createElement('button'); tg.textContent = it.target ? 'Change target' : 'Set target'; tg.addEventListener('click', function () { var v = prompt0(it); });
        var rm = document.createElement('button'); rm.textContent = 'Remove'; rm.className = 'rm'; rm.addEventListener('click', function () { if (rm.dataset.sure !== '1') { rm.dataset.sure = '1'; rm.textContent = 'Sure?'; setTimeout(function () { rm.dataset.sure = ''; rm.textContent = 'Remove'; }, 2500); return; } items = items.filter(function (x) { return x.id !== it.id; }); save(); draw(); });
        ac.appendChild(now); ac.appendChild(tg); ac.appendChild(rm);
        return c;
      }
      function prompt0(it) {
        var ac = document.querySelector('.it .ac'); void ac;
        var box = document.createElement('form'); box.className = 'tgt w-fade';
        box.innerHTML = '<label>Tell me when it is at or under<input type="number" min="0" step="any" id="tv" value="' + (it.target || '') + '"></label><div class="w-row"><button class="w-btn ghost" type="button" id="tc">Cancel</button><button class="w-btn" type="submit">Save</button></div>';
        root.appendChild(box); box.querySelector('#tv').focus();
        box.querySelector('#tc').addEventListener('click', function () { box.remove(); });
        box.addEventListener('submit', function (e) { e.preventDefault(); var v = parseFloat(box.querySelector('#tv').value); it.target = isFinite(v) && v > 0 ? v : 0; it.below = it.target > 0 && it.cur != null && it.cur <= it.target; save(); draw(); });
      }
      function draw() {
        var focusUrl = adding && document.getElementById('au') ? document.getElementById('au').value : '';
        root.innerHTML = '<div class="hd"><p class="w-title">Price watch</p><button class="plus" id="pl" aria-label="Add a product">' + widget.ui.icon('plus', 16) + '</button></div>';
        var list = document.createElement('div'); list.className = 'lst w-scroll';
        if (!items.length && !adding) list.innerHTML = '<div class="emp"><div class="ei">' + widget.ui.icon('tag', 26) + '</div><b>Watch a price</b><span>Add the address of a product page. Flare checks it every few hours and tells you when it falls.</span></div>';
        items.forEach(function (it, k) { list.appendChild(card(it, k)); });
        root.appendChild(list);
        var note = document.createElement('div'); note.className = 'nt dim'; note.textContent = msg || 'Reads public product pages only, at most every 6 hours each. No login, no cookies. Prices stay on this PC.'; root.appendChild(note);
        root.querySelector('#pl').addEventListener('click', function () { adding = !adding; draw(); if (adding) document.getElementById('au').focus(); });
        if (adding) form(focusUrl);
      }
      function form(v) {
        var f = document.createElement('form'); f.className = 'af w-fade'; f.autocomplete = 'off';
        f.innerHTML = '<b>Add a product</b><input id="au" placeholder="https://shop.example/product" maxlength="500"><div class="w-row"><input id="at" type="number" min="0" step="any" placeholder="Target price (optional)"><button type="button" class="mo" id="mo">More</button></div><input id="as" class="hid" placeholder="CSS selector of the price (optional), like span.price" maxlength="120"><div class="fm dim" id="fm">Amazon and Prisjakt often refuse programs. Flare keeps to their robots.txt and stops for a day if they say no. FINN does not allow it at all.</div><div class="w-row"><button type="button" class="w-btn ghost" id="ac">Cancel</button><button class="w-btn" type="submit" id="ad">Add and check</button></div>';
        root.appendChild(f); var au = f.querySelector('#au'); au.value = v || '';
        f.querySelector('#mo').addEventListener('click', function () { f.querySelector('#as').classList.toggle('hid'); });
        f.querySelector('#ac').addEventListener('click', function () { adding = false; draw(); });
        f.addEventListener('submit', function (e) {
          e.preventDefault(); var u = au.value.trim(), fm = f.querySelector('#fm');
          if (!/^https:\/\/[^\s]{4,}$/i.test(u)) { fm.textContent = 'Paste the https address of the product page.'; fm.className = 'fm err'; return; }
          if (items.length >= MAX) { fm.textContent = 'Twelve products at most.'; fm.className = 'fm err'; return; }
          if (items.some(function (x) { return x.url === u; })) { fm.textContent = 'You are watching that one already.'; fm.className = 'fm err'; return; }
          var it = { id: uid(), url: u, title: '', cur: null, ccy: '', added: null, hist: [], target: Math.max(0, parseFloat(f.querySelector('#at').value) || 0), sel: f.querySelector('#as').value.trim(), last: 0, err: '', warn: '', below: false };
          f.querySelector('#ad').disabled = true; f.querySelector('#ad').textContent = 'Checking...'; fm.className = 'fm dim'; fm.textContent = 'Reading the page...';
          widget.price.read(u, { selector: it.sel, force: true }).then(function (r) {
            if (r.throttled) throw new Error('Checked a moment ago. Try again later.');
            var now = Date.now(); it.last = now; it.title = r.title || ''; it.cur = r.price; it.ccy = r.currency || ''; it.warn = r.warn || ''; it.added = { p: r.price, t: now }; it.hist = [[now, r.price]]; it.below = it.target > 0 && r.price <= it.target;
            items.unshift(it); adding = false; msg = ''; save(); draw();
          }, function (e) { fm.textContent = String(e.message || e).slice(0, 160); fm.className = 'fm err'; f.querySelector('#ad').disabled = false; f.querySelector('#ad').textContent = 'Add and check'; f.querySelector('#as').classList.remove('hid'); });
        });
      }
      /* Another page (or the settings) changed the list. A product being read now keeps its object, which the read
         writes to; a form the person is filling in stays. */
      function take(v) {
        items = clean(v).map(function (x) { var o = busy[x.id] && items.filter(function (y) { return y.id === x.id; })[0]; if (!o) return x; o.target = x.target; o.below = x.below; o.hist = x.hist; return o; });
        if (!adding && !root.querySelector('.tgt')) draw();
      }
      widget.storage.onChange('items', function () { widget.storage.get('items', []).then(take); });
      widget.storage.get('items', []).then(function (v) { items = clean(v); draw(); widget.every(30 * 60 * 1000, autoCheck); });
      widget.onVisible(function (v) { if (v) draw(); });
    }
    var PRICE_HTML = '<style>body{padding:14px 14px 8px}#root{height:100%;display:flex;flex-direction:column;position:relative}.hd{display:flex;justify-content:space-between;align-items:center}.hd p{margin:0 0 6px 2px}.plus{width:28px;height:26px;border:0;border-radius:9px;background:var(--t-accent);color:var(--t-on-accent);cursor:pointer;display:grid;place-items:center;transition:transform .4s var(--spring)}.plus:hover{transform:scale(1.1) rotate(90deg)}.dim{color:var(--t-dim)}.lst{flex:1;overflow:auto;scrollbar-width:thin;display:flex;flex-direction:column;gap:8px;margin:0 -4px;padding:0 4px}' +
      '.it{border-radius:16px;background:var(--t-hover);padding:11px 12px 8px;display:flex;flex-direction:column;gap:4px;position:relative;transition:box-shadow .3s}.it.hit{box-shadow:inset 0 0 0 1.5px #5fd39a,0 8px 24px -10px #5fd39a}.tp{display:flex;justify-content:space-between;font-size:10.5px}.hs{font-weight:600;letter-spacing:.04em;text-transform:uppercase;color:var(--t-text-soft)}.ti{font-weight:500;line-height:1.3;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;cursor:pointer}.ti:hover{color:var(--t-accent-ink)}.pr{display:flex;align-items:center;gap:8px}.cp{font:300 26px var(--font-display);letter-spacing:-.02em;font-variant-numeric:tabular-nums}.dl{font-size:12px;font-weight:700;padding:2px 8px;border-radius:9px;background:var(--t-hover-hi);color:var(--t-text-soft)}.dl.dn{background:rgba(95,211,154,.18);color:color-mix(in srgb,#2fbf7f 72%,var(--t-text,#222))}.dl.up{background:rgba(255,138,122,.16);color:color-mix(in srgb,#ff6a55 72%,var(--t-text,#222))}.sp{margin-left:auto}.bd{display:flex;gap:5px;flex-wrap:wrap}.bd:empty{display:none}.w-pill.drop{background:rgba(95,211,154,.2);color:color-mix(in srgb,#2fbf7f 72%,var(--t-text,#222))}.w-pill.warn{background:rgba(232,181,61,.18);color:color-mix(in srgb,#d99a1c 70%,var(--t-text,#222))}.er{font-size:11.5px;color:var(--t-danger)}.er:empty{display:none}.ac{display:flex;gap:4px;opacity:.55;transition:opacity .2s}.it:hover .ac,.it:focus-within .ac{opacity:1}.ac button{border:0;background:none;color:var(--t-text-soft);font-size:11px;padding:2px 7px;border-radius:7px;cursor:pointer}.ac button:hover{background:var(--t-hover-hi)}.ac .rm:hover{color:var(--t-danger)}.ac button:disabled{opacity:.4}.nt{font-size:10.5px;line-height:1.35;padding-top:6px}' +
      '.emp{display:flex;flex-direction:column;align-items:center;text-align:center;gap:6px;padding:18px 12px;color:var(--t-dim);font-size:12.5px}.emp b{color:var(--t-text);font:600 15px var(--font-display)}.ei{width:46px;height:46px;border-radius:15px;display:grid;place-items:center;background:var(--t-hover);color:var(--t-accent-ink)}' +
      '.af,.tgt{position:absolute;left:0;right:0;bottom:0;padding:14px;border-radius:18px;background:var(--t-ground-solid);border:1px solid var(--t-line);box-shadow:0 -10px 40px rgba(0,0,0,.4);display:flex;flex-direction:column;gap:8px;z-index:3}.af .w-row,.tgt .w-row{justify-content:flex-end}.af input,.tgt input{width:100%}.af .w-row input{flex:1;min-width:0}.mo{border:0;background:var(--t-hover);color:var(--t-text-soft);border-radius:10px;height:32px;padding:0 12px;cursor:pointer;font-size:12px}.hid{display:none}.fm{font-size:11.5px;line-height:1.35}.fm.err{color:var(--t-danger)}.tgt label{display:flex;flex-direction:column;gap:6px;font-size:12.5px}</style><div id="root"></div>';

    /* ------------------------------------------------------------------------------------ recent shopping searches */
    function shoppingJs() {
      var root = document.getElementById('root'), cut = 0, off = false, ready = false, tries = 0;
      var COL = { Amazon: '#ff9900', Prisjakt: '#1ba0e2', FINN: '#06bffa', Komplett: '#e4002b', Elkjop: '#00a0e2', Proshop: '#e5322d', Power: '#e60000', Kjell: '#e2001a', NetOnNet: '#ee2e24', Webhallen: '#e50f1c', eBay: '#3b7de6', AliExpress: '#ff4747', CamelCamelCamel: '#c9942b', PriceRunner: '#1fa774', 'Google Shopping': '#4c8bf5', Geizhals: '#e07a1a', idealo: '#e5322d' };
      function save() { widget.storage.set('state', { cut: cut, off: off }); }
      function draw(list, loaded) {
        root.innerHTML = '<div class="hd"><p class="w-title">Shopping searches</p><label class="sw" title="Show or hide this list"><input type="checkbox" id="sw"><i></i></label><button class="cl" id="cl" title="Hides what is listed now. Your history is not touched.">Clear</button></div><div class="lst w-scroll" id="ls"></div><div class="nt dim">Made from this PC\'s history only. Nothing is sent anywhere.</div>';
        var sw = root.querySelector('#sw'); sw.checked = !off; sw.addEventListener('change', function () { off = !sw.checked; save(); load(); });
        root.querySelector('#cl').addEventListener('click', function () { cut = Date.now(); save(); load(); });
        var ls = root.querySelector('#ls');
        if (off) { ls.innerHTML = '<div class="emp"><b>Switched off</b><span>The list is hidden and nothing is read from your history.</span></div>'; return; }
        if (!loaded) { widget.ui.state(ls, 'loading'); return; }
        if (!list.length) { ls.innerHTML = '<div class="emp"><div class="ei">' + widget.ui.icon('search', 24) + '</div><b>No shop searches</b><span>Searches you make on Amazon, Prisjakt, Komplett, Elkjop, Proshop and similar shops will appear here.</span></div>'; return; }
        list.forEach(function (s, i) {
          var b = document.createElement('button'); b.className = 'row w-fade'; b.style.animationDelay = i * 28 + 'ms'; b.title = 'Search ' + s.shop + ' again';
          b.innerHTML = '<span class="sh"></span><span class="w-grow"><span class="tm w-ell"></span><small class="dim"></small></span><span class="go">›</span>';
          var sh = b.querySelector('.sh'); sh.textContent = s.shop.slice(0, 2); sh.style.background = COL[s.shop] || 'var(--t-accent)';
          b.querySelector('.tm').textContent = s.term; b.querySelector('small').textContent = s.shop + ' · ' + widget.ui.ago(s.at);
          b.addEventListener('click', function () { widget.openUrl(s.open); });
          ls.appendChild(b);
        });
      }
      function load() {
        if (off) { draw([], true); return Promise.resolve(); }
        return widget.data.shopSearches().then(function (r) {
          var list = (r.searches || []).filter(function (s) { return s.at > cut; }).slice(0, 12);
          draw(list, r.loaded);
          if (!r.loaded && tries++ < 6) setTimeout(load, 1200);
        }).catch(function (e) { widget.ui.state(root, 'error', 'Could not read the history', String(e.message || e).slice(0, 80), { label: 'Try again', run: load }); });
      }
      widget.ui.state(root, 'loading');
      widget.storage.onChange('state', function () { widget.storage.get('state', {}).then(function (s) { cut = +(s && s.cut) || 0; off = !!(s && s.off); load(); }); });
      widget.storage.get('state', {}).then(function (s) { cut = +(s && s.cut) || 0; off = !!(s && s.off); ready = true; widget.every(20000, function () { tries = 0; return load(); }); });
    }
    var SHOPPING_HTML = '<style>body{padding:14px 14px 8px}#root{height:100%;display:flex;flex-direction:column}.hd{display:flex;align-items:center;gap:8px}.hd p{margin:0 0 6px 2px;flex:1}.dim{color:var(--t-dim)}.sw{position:relative;width:32px;height:18px;flex:none}.sw input{position:absolute;opacity:0;inset:0;margin:0;cursor:pointer;z-index:1}.sw i{position:absolute;inset:0;border-radius:9px;background:var(--t-hover-hi);transition:background .25s}.sw i::after{content:"";position:absolute;left:2px;top:2px;width:14px;height:14px;border-radius:50%;background:var(--t-text);transition:transform .4s var(--spring)}.sw input:checked+i{background:var(--t-accent)}.sw input:checked+i::after{transform:translateX(14px);background:var(--t-on-accent)}.cl{border:0;background:var(--t-hover);color:var(--t-text-soft);height:24px;padding:0 10px;border-radius:12px;font-size:11.5px;cursor:pointer}.cl:hover{background:var(--t-hover-hi)}.lst{flex:1;overflow:auto;scrollbar-width:thin;margin:0 -6px;padding:0 6px;display:flex;flex-direction:column;gap:2px}.row{display:flex;align-items:center;gap:11px;border:0;background:none;padding:7px 8px;border-radius:13px;cursor:pointer;text-align:left;transition:background .2s,transform .4s var(--spring)}.row:hover{background:var(--t-hover);transform:translateX(2px)}.sh{width:32px;height:32px;border-radius:10px;display:grid;place-items:center;color:#fff;font:700 12px var(--font-display);flex:none;box-shadow:inset 0 -9px 12px rgba(0,0,0,.18),0 4px 10px -4px rgba(0,0,0,.45)}.tm{display:block;font-weight:500}.row small{font-size:11px}.go{color:var(--t-dim);font-size:18px}.nt{font-size:10.5px;padding-top:6px}.emp{display:flex;flex-direction:column;align-items:center;text-align:center;gap:6px;padding:22px 10px;color:var(--t-dim);font-size:12.5px}.emp b{color:var(--t-text);font:600 15px var(--font-display)}.ei{width:46px;height:46px;border-radius:15px;display:grid;place-items:center;background:var(--t-hover);color:var(--t-accent-ink)}</style><div id="root"></div>';

    return [
      def('pricewatch', 'Price watch', '↓', 'Add a product page from any shop. Flare checks its price every few hours, keeps the history, and tells you when it falls.', { min: S(3, 5), default: S(4, 8), max: S(6, 12) },
        [], ['price_watch', 'storage', 'open_url'], [], PRICE_HTML, priceJs, { refresh: 30 }),
      def('shopping', 'Recent shopping searches', '⌕', 'The searches you made in shops like Amazon, Prisjakt and Komplett, from your own history. Click to search again.', { min: S(3, 3), default: S(4, 5), max: S(6, 9) },
        [], ['shop_history', 'storage', 'open_url'], [], SHOPPING_HTML, shoppingJs)
    ];
  }

  if (typeof module !== 'undefined' && module.exports) module.exports = build;
  else (root.FBBuiltinParts = root.FBBuiltinParts || []).push(build);
})(typeof window !== 'undefined' ? window : globalThis);
