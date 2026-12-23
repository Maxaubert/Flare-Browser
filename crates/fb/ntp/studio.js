/* Flare new tab: the widget gallery, the code editor with its live preview and console, and the import sheet.
 * Everything from a widget or a file is shown with textContent only; a widget's code runs only in its sandboxed frame. */
(function (root) {
  'use strict';
  var M = root.FBManifest, B = root.FBBuiltin, WG = root.FBWidgets;
  var ctx = null;
  var logs = [];
  var sheetEl = null, onCloseSheet = null;
  var preview = null;
  /* An editor with typed code answers here whether it may go; close() itself always closes. */
  var mayLeave = null;

  function el(tag, cls, text) { var e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }
  function btn(label, cls, on) { var b = el('button', cls || 'btn', label); b.type = 'button'; if (on) b.addEventListener('click', on); return b; }

  function init(c) { ctx = c; }

  /* ------------------------------------------------------------------------------------------------- logs */
  function log(e) { logs.push(e); if (logs.length > 300) logs.shift(); }
  function logsFor(wid) { return logs.filter(function (l) { return l.wid === wid; }); }

  /* ------------------------------------------------------------------------------------------------ sheets */
  function sheet(wide) {
    close();
    sheetEl = document.getElementById('sheet');
    sheetEl.textContent = '';
    sheetEl.hidden = false;
    var box = el('div', 'sheetbox frost' + (wide ? ' wide' : ''));
    box.setAttribute('role', 'dialog'); box.setAttribute('aria-modal', 'true');
    sheetEl.appendChild(box);
    sheetEl.onpointerdown = function (e) { if (e.target === sheetEl) leave(close); };
    document.addEventListener('keydown', onKey, true);
    return box;
  }
  function onKey(e) { if (e.key === 'Escape' && sheetEl && !sheetEl.hidden) { e.stopPropagation(); if (!e.repeat) leave(close); } }
  function leave(then) { if (!mayLeave || mayLeave()) then(); }
  function close() {
    mayLeave = null;
    if (preview) { try { preview.destroy(); } catch (e) { /* none */ } preview = null; }
    if (!sheetEl || sheetEl.hidden) return;
    sheetEl.hidden = true; sheetEl.textContent = '';
    document.removeEventListener('keydown', onKey, true);
    var f = onCloseSheet; onCloseSheet = null; if (f) f();
  }
  function header(box, title, back) {
    var hd = el('div', 'sh-hd');
    if (back) { var b = btn('←', 'x', function () { leave(back); }); b.setAttribute('aria-label', 'Back'); hd.appendChild(b); }
    hd.appendChild(el('h2', null, title));
    var x = btn('×', 'x', function () { leave(close); }); x.setAttribute('aria-label', 'Close'); hd.appendChild(x);
    box.appendChild(hd);
  }

  var ASK = ['host_fetch', 'location', 'top_sites', 'bookmarks', 'downloads', 'shop_history', 'system_stats', 'price_watch', 'feeds'];
  function needsApproval(m) { return (m.permissions || []).some(function (p) { return ASK.indexOf(p) >= 0; }); }
  function permList(m) {
    var box = el('div', 'perms');
    M.describePermissions(m).forEach(function (p) {
      var r = el('div', 'perm ' + p.risk); r.appendChild(el('i')); r.appendChild(el('span', null, p.text)); box.appendChild(r);
    });
    return box;
  }
  /* honest tags: what leaves this PC and where it goes, and what the widget may look at */
  function tags(m) {
    var t = el('div', 'tags'), p = m.permissions || [], has = function (x) { return p.indexOf(x) >= 0; };
    if ((m.hosts || []).length) t.appendChild(el('span', 'tag net', 'Network: ' + m.hosts.join(', ')));
    if (has('feeds')) t.appendChild(el('span', 'tag net', 'Network: the feeds you add'));
    if (has('price_watch')) t.appendChild(el('span', 'tag net', 'Network: the shop pages you add'));
    if (has('location')) t.appendChild(el('span', 'tag', 'Place'));
    if (has('top_sites')) t.appendChild(el('span', 'tag', 'Reads your most visited'));
    if (has('bookmarks')) t.appendChild(el('span', 'tag', 'Reads bookmarks'));
    if (has('downloads')) t.appendChild(el('span', 'tag', 'Reads downloads'));
    if (has('shop_history')) t.appendChild(el('span', 'tag', 'Reads shop searches in history'));
    if (has('system_stats')) t.appendChild(el('span', 'tag', 'Reads CPU, memory, battery'));
    if (has('storage')) t.appendChild(el('span', 'tag', 'Saves data'));
    if (!(m.hosts || []).length && !has('feeds') && !has('price_watch')) t.appendChild(el('span', 'tag ok', 'No network'));
    return t;
  }
  function builtinRec(def) {
    var m = def.manifest;
    return { id: m.id, custom: false, manifest: m, html: '', js: '', approved: { hosts: m.hosts.slice(), perms: m.permissions.slice() } };
  }
  function countOf(wid) { return ctx.S.layout.items.filter(function (i) { return i.kind === 'widget' && i.wid === wid; }).length; }

  /* ----------------------------------------------------------------------------------------------- gallery */
  function openGallery() {
    var box = sheet(false);
    header(box, 'Add a widget');
    var body = el('div', 'sh-body'); box.appendChild(body);
    var full = ctx.S.layout.items.filter(function (i) { return i.kind === 'widget'; }).length >= 12;
    if (full) body.appendChild(el('p', 'note err', 'The page holds 12 widgets. Remove one to add another.'));

    var blocks = ctx.S.layout.items.map(function (i) { return i.kind; });
    if (blocks.indexOf('hero') < 0 || blocks.indexOf('tiles') < 0) {
      body.appendChild(el('div', 'sh-sec', 'Parts of the page'));
      var bg = el('div', 'gal');
      [['hero', 'Clock and search', '◷', 'The big clock, the greeting and the search box.'], ['tiles', 'Your sites', '▦', 'The cards of the sites you visit most.']].forEach(function (d, k) {
        if (blocks.indexOf(d[0]) >= 0) return;
        var c = el('button', 'gcard'); c.type = 'button'; c.style.setProperty('--k', k);
        var ic = el('div', 'gi-ic', d[2]); c.appendChild(ic); c.appendChild(el('b', null, d[1])); c.appendChild(el('small', null, d[3]));
        c.addEventListener('click', function () { ctx.addBlock(d[0]); close(); });
        bg.appendChild(c);
      });
      body.appendChild(bg);
    }

    body.appendChild(el('div', 'sh-sec', 'Ready to use'));
    var gal = el('div', 'gal'); body.appendChild(gal);
    B.ORDER.forEach(function (id, k) {
      var def = B.BUILTIN[id], m = def.manifest;
      var c = el('button', 'gcard'); c.type = 'button'; c.style.setProperty('--k', k);
      c.appendChild(el('div', 'gi-ic', m.icon || '▣'));
      c.appendChild(el('b', null, m.name)); c.appendChild(el('small', null, m.description)); c.appendChild(tags(m));
      var n = countOf(id); if (n) c.appendChild(el('span', 'added', n + ' on page'));
      c.addEventListener('click', function () { if (full) return; chooseBuiltin(def); });
      gal.appendChild(c);
    });

    var mine = Object.keys(ctx.S.widgets).map(function (k) { return ctx.S.widgets[k]; }).filter(function (r) { return r.custom; });
    if (mine.length) {
      body.appendChild(el('div', 'sh-sec', 'Your widgets'));
      var g2 = el('div', 'gal'); body.appendChild(g2);
      mine.forEach(function (r, k) {
        var m = r.manifest;
        var c = el('div', 'gcard'); c.style.setProperty('--k', k); c.tabIndex = 0; c.setAttribute('role', 'button');
        c.appendChild(el('div', 'gi-ic', m.icon || '▣')); c.appendChild(el('b', null, m.name)); c.appendChild(el('small', null, m.description || 'Your own widget.'));
        var row = el('div', 'tags');
        var add = btn('Add', 'btn', function (e) { e.stopPropagation(); if (full) return; ctx.addWidget(m.id); close(); });
        var ed = btn('Edit', 'btn', function (e) { e.stopPropagation(); ctx.getSource(m.id).then(function (rec) { if (rec) openEditor(rec); }); });
        var rm = btn('Delete', 'btn', function (e) { e.stopPropagation(); if (rm.dataset.sure !== '1') { rm.dataset.sure = '1'; rm.textContent = 'Sure?'; setTimeout(function () { rm.dataset.sure = ''; rm.textContent = 'Delete'; }, 2500); return; } ctx.removeWidget(m.id).then(openGallery); });
        row.appendChild(add); row.appendChild(ed); row.appendChild(rm); c.appendChild(row);
        c.addEventListener('click', function () { if (!full) { ctx.addWidget(m.id); close(); } });
        g2.appendChild(c);
      });
    }

    body.appendChild(el('div', 'sh-sec', 'Make your own'));
    var g3 = el('div', 'gal'); body.appendChild(g3);
    var mk = el('button', 'gcard mk'); mk.type = 'button';
    mk.appendChild(el('div', 'gi-ic', '+')); mk.appendChild(el('b', null, 'New widget')); mk.appendChild(el('small', null, 'Write it in HTML and JavaScript. See it live as you type.'));
    mk.addEventListener('click', function () { openEditor(null); });
    g3.appendChild(mk);
    B.TEMPLATES.forEach(function (t, k) {
      var c = el('button', 'gcard'); c.type = 'button'; c.style.setProperty('--k', k + 1);
      c.appendChild(el('div', 'gi-ic', '{ }')); c.appendChild(el('b', null, 'Template: ' + t.name)); c.appendChild(el('small', null, t.desc));
      c.addEventListener('click', function () { openEditor(templateRec(t)); });
      g3.appendChild(c);
    });
    var imp = el('button', 'gcard mk'); imp.type = 'button';
    imp.appendChild(el('div', 'gi-ic', '↑')); imp.appendChild(el('b', null, 'Import a file')); imp.appendChild(el('small', null, 'A widget (.json or .html) or a whole page you exported.'));
    imp.addEventListener('click', function () { ctx.pickFile(); });
    g3.appendChild(imp);
    var foot = el('div', 'sh-foot'); foot.appendChild(el('span', 'note', 'Widgets run in their own sealed frame. They see nothing of this page, your history or your files.')); box.appendChild(foot);
  }

  function chooseBuiltin(def) {
    var m = def.manifest;
    if (!needsApproval(m)) { ctx.addBuiltin(def.manifest.id).then(function () { close(); }); return; }
    var box = sheet(false);
    header(box, m.name, openGallery);
    var body = el('div', 'sh-body'); box.appendChild(body);
    body.appendChild(el('p', null, m.description));
    body.appendChild(el('div', 'sh-sec', 'What it may do'));
    body.appendChild(permList(m));
    if ((m.permissions || []).indexOf('location') >= 0 && !ctx.S.layout.place) body.appendChild(el('p', 'note', 'No place is chosen yet. Open Appearance in the toolbar and search your city under Place.'));
    var foot = el('div', 'sh-foot'); foot.appendChild(el('span', 'sp'));
    foot.appendChild(btn('Cancel', 'btn', openGallery));
    foot.appendChild(btn('Allow and add', 'btn pri', function () { ctx.addBuiltin(m.id).then(function () { close(); }); }));
    box.appendChild(foot);
  }

  /* ------------------------------------------------------------------------------------------------ editor */
  /* A new widget never takes the id of one the person has: saving it would replace that one. */
  function freeId(id) { var n = 1, out = id; while (ctx.S.widgets[out] || B.BUILTIN[out]) out = id.slice(0, 36) + '-' + (++n); return out; }
  function templateRec(t) { var m = Object.assign({}, t.manifest, { id: freeId(t.manifest.id) }); return { id: m.id, custom: true, manifest: m, html: t.html, js: t.js, approved: { hosts: [], perms: [] }, fresh: true }; }

  function openEditor(rec) {
    var start = rec || templateRec(B.TEMPLATES[0]);
    var box = sheet(true);
    header(box, rec && !rec.fresh ? 'Edit ' + start.manifest.name : 'New widget', openGallery);
    var st = { tab: 'manifest', manifest: JSON.stringify(start.manifest, null, 2), html: start.html || '', js: start.js || '', saved: !start.fresh, dirty: false };
    var prior = start.approved || { hosts: [], perms: [] };

    var ed = el('div', 'ed'); box.appendChild(ed);
    var left = el('div', 'ed-l'); ed.appendChild(left);
    var right = el('div', 'ed-r'); ed.appendChild(right);

    var tabsEl = el('div', 'ed-tabs'); tabsEl.setAttribute('role', 'tablist'); left.appendChild(tabsEl);
    var tabBtns = {};
    [['manifest', 'Manifest'], ['html', 'HTML'], ['js', 'JavaScript']].forEach(function (t) {
      var b = btn(t[1], null, function () { setTab(t[0]); }); b.setAttribute('role', 'tab'); tabsEl.appendChild(b); tabBtns[t[0]] = b;
    });
    var tplWrap = el('div', 'tpls'); tplWrap.style.marginLeft = 'auto';
    B.TEMPLATES.forEach(function (t) { tplWrap.appendChild(btn(t.name, 'btn', function () { if (!mayGo()) return; st.dirty = false; var r = templateRec(t); st.manifest = JSON.stringify(r.manifest, null, 2); st.html = r.html; st.js = r.js; setTab(st.tab); refresh(true); })); });
    tabsEl.appendChild(tplWrap);

    var code = el('div', 'code'); left.appendChild(code);
    var ln = el('div', 'ln'); var ta = el('textarea'); ta.spellcheck = false; ta.setAttribute('aria-label', 'Code'); ta.wrap = 'off';
    code.appendChild(ln); code.appendChild(ta);
    var note = el('div', 'ed-note'); left.appendChild(note);

    function setTab(t) {
      st.tab = t; ta.value = st[t];
      Object.keys(tabBtns).forEach(function (k) { tabBtns[k].setAttribute('aria-selected', String(k === t)); });
      lines(); ta.scrollTop = 0; ta.focus();
    }
    function lines() {
      var n = ta.value.split('\n').length, out = [];
      for (var i = 1; i <= n; i++) out.push(i);
      ln.textContent = out.join('\n'); ln.scrollTop = ta.scrollTop;
    }
    ta.addEventListener('scroll', function () { ln.scrollTop = ta.scrollTop; });
    ta.addEventListener('input', function () { st[st.tab] = ta.value; lines(); st.saved = false; st.dirty = true; schedule(); });
    ta.addEventListener('keydown', function (e) {
      if (e.key === 'Tab') {
        e.preventDefault();
        var s = ta.selectionStart, en = ta.selectionEnd;
        if (e.shiftKey) {
          var a = ta.value.lastIndexOf('\n', s - 1) + 1;
          if (ta.value.slice(a, a + 2) === '  ') { ta.value = ta.value.slice(0, a) + ta.value.slice(a + 2); ta.selectionStart = Math.max(a, s - 2); ta.selectionEnd = Math.max(a, en - 2); }
        } else { ta.value = ta.value.slice(0, s) + '  ' + ta.value.slice(en); ta.selectionStart = ta.selectionEnd = s + 2; }
        st[st.tab] = ta.value; st.dirty = true; lines(); schedule();
      } else if (e.key === 'Enter') {
        var s2 = ta.selectionStart, a2 = ta.value.lastIndexOf('\n', s2 - 1) + 1, indent = /^[ \t]*/.exec(ta.value.slice(a2, s2))[0];
        if (indent) { e.preventDefault(); ta.value = ta.value.slice(0, s2) + '\n' + indent + ta.value.slice(ta.selectionEnd); ta.selectionStart = ta.selectionEnd = s2 + 1 + indent.length; st[st.tab] = ta.value; st.dirty = true; lines(); schedule(); }
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save(false); }
    });

    // the right side: preview, permissions, console
    right.appendChild(el('div', 'sh-sec', 'Live preview'));
    var pvBox = el('div', 'pv-box'); right.appendChild(pvBox);
    var pvCard = el('div', 'pv-card frost'); pvBox.appendChild(pvCard);
    right.appendChild(el('div', 'sh-sec', 'It asks for'));
    var permsHost = el('div'); right.appendChild(permsHost);
    var apprRow = el('label', 'appr'); var cb = el('input'); cb.type = 'checkbox'; apprRow.appendChild(cb); apprRow.appendChild(el('span', null, 'I understand and allow this.'));
    right.appendChild(apprRow);
    var conHd = el('div', 'sh-sec', 'Console'); right.appendChild(conHd);
    var con = el('div', 'con'); right.appendChild(con);
    var clr = btn('Clear', 'btn', function () { logs = logs.filter(function (l) { return l.wid !== 'preview'; }); drawCon(); }); clr.style.alignSelf = 'flex-start'; right.appendChild(clr);

    var foot = el('div', 'sh-foot'); box.appendChild(foot);
    var fnote = el('span', 'note'); fnote.style.margin = '0'; foot.appendChild(fnote); foot.appendChild(el('span', 'sp'));
    foot.appendChild(btn('Import a file', 'btn', function () { leave(ctx.pickFile); }));
    foot.appendChild(btn('Cancel', 'btn', function () { leave(close); }));
    var askedAt = 0;
    function mayGo() {
      if (!st.dirty || Date.now() - askedAt < 4000) return true;
      askedAt = Date.now(); fnote.textContent = 'Your code is not saved. Do that again to drop it.'; fnote.className = 'note err';
      return false;
    }
    mayLeave = mayGo;
    var bSave = btn('Save', 'btn', function () { save(false); });
    var bAdd = btn('Save and add to page', 'btn pri', function () { save(true); });
    foot.appendChild(bSave); foot.appendChild(bAdd);

    var cur = null, timer = 0;
    function schedule() { clearTimeout(timer); timer = setTimeout(function () { refresh(false); }, 350); }
    function parse() {
      var j;
      try { j = JSON.parse(st.manifest); } catch (e) { return { ok: false, errors: ['Manifest: ' + e.message] }; }
      var v = M.validateManifest(j);
      if (v.ok && B.BUILTIN[v.manifest.id]) return { ok: false, errors: ['id: "' + v.manifest.id + '" is a built-in widget. Pick another id.'] };
      return v;
    }
    function drawCon() {
      con.textContent = '';
      var l = logs.filter(function (x) { return x.wid === 'preview'; });
      if (!l.length) { con.appendChild(el('div', 'empty', 'console.log, errors and refused calls from your widget show here.')); return; }
      l.slice(-60).forEach(function (x) { con.appendChild(el('div', x.level === 'error' ? 'e' : x.level === 'warn' ? 'w' : x.level === 'info' ? 'i' : 'l', x.text)); });
      con.scrollTop = con.scrollHeight;
    }
    function refresh(force) {
      var v = parse();
      note.textContent = '';
      tabBtns.manifest.classList.toggle('bad', !v.ok);
      if (!v.ok) { v.errors.forEach(function (e) { note.appendChild(el('span', 'er', e)); }); }
      else note.appendChild(el('span', null, 'Looks right. ' + v.manifest.name + ' ' + v.manifest.version + ', ' + v.manifest.size.default.w + ' by ' + v.manifest.size.default.h + ' cells.'));
      permsHost.textContent = '';
      if (v.ok) {
        permsHost.appendChild(permList(v.manifest));
        var needs = M.describePermissions(v.manifest)[0].perm !== 'none';
        apprRow.style.display = needs ? '' : 'none';
        var same = JSON.stringify(prior.perms.slice().sort()) === JSON.stringify(v.manifest.permissions.slice().sort()) && JSON.stringify(prior.hosts.slice().sort()) === JSON.stringify(v.manifest.hosts.slice().sort());
        if (force || !cb.dataset.touched) cb.checked = needs && same && !!prior.perms.length;
      }
      bSave.disabled = bAdd.disabled = !v.ok;
      if (!v.ok) { if (preview) { preview.destroy(); preview = null; } return; }
      mountPreview(v.manifest);
    }
    cb.addEventListener('change', function () { cb.dataset.touched = '1'; mountPreview((parse() || {}).manifest); });
    function mountPreview(m) {
      if (!m) return;
      if (preview) { preview.destroy(); preview = null; }
      logs.length = 0;
      var geo = root.FBGrid.geometry(12 * 80 + 11 * 14), w = m.size.default.w * geo.pitchX - geo.gap, h = m.size.default.h * geo.pitchY - geo.gap;
      var maxW = 420; if (w > maxW) { h = h * maxW / w; w = maxW; }
      pvCard.style.width = Math.round(w) + 'px'; pvCard.style.height = Math.round(h) + 'px';
      var mem = {};
      var allowed = { hosts: cb.checked ? m.hosts : [], perms: cb.checked ? m.permissions : [] };
      var rec = { id: 'preview', manifest: Object.assign({}, m, { id: 'preview' }), html: st.html, js: st.js, approved: allowed };
      preview = new WG.Instance({
        rec: rec, theme: ctx.theme(), options: M.mergeOptions(m, null),
        deps: {
          fetch: function (wid, url) {
            if (!st.saved || !ctx.S.widgets[m.id] || !cb.checked) return Promise.reject(new Error('Tick "I understand and allow this" and press Save once: then the preview can fetch.'));
            return ctx.fetchAs(m.id, url);
          },
          storageLoad: function () { return Promise.resolve(mem); },
          storageSet: function (w, k, v) { mem[k] = v; }, storageDel: function (w, k) { delete mem[k]; },
          openUrl: function () { /* a preview opens nothing */ }, resized: function () {}, place: function () { return ctx.S.layout.place; },
          log: function (e) { logs.push(e); if (logs.length > 300) logs.shift(); drawCon(); }
        }
      });
      pvCard.textContent = ''; pvCard.appendChild(preview.frame);
      preview.setSize(Math.round(w), Math.round(h));
    }
    function save(add) {
      var v = parse();
      if (!v.ok) return;
      var needs = M.describePermissions(v.manifest)[0].perm !== 'none';
      if (needs && !cb.checked) { fnote.textContent = 'Tick "I understand and allow this" first.'; fnote.className = 'note err'; return; }
      var rec2 = { custom: true, manifest: v.manifest, html: st.html, js: st.js, approved: { hosts: cb.checked ? v.manifest.hosts : [], perms: cb.checked ? v.manifest.permissions : [] } };
      var code0 = st.manifest + st.html + st.js;
      ctx.installRecord(rec2).then(function (r) {
        if (!r.ok) { fnote.textContent = r.note || 'The widget could not be saved.'; fnote.className = 'note err'; return; }
        st.saved = true; st.dirty = code0 !== st.manifest + st.html + st.js; prior = rec2.approved; fnote.textContent = 'Saved.'; fnote.className = 'note';
        if (add) { ctx.addWidget(v.manifest.id); close(); } else refresh(false);
      });
    }
    setTab('manifest'); drawCon(); refresh(true);
    onCloseSheet = function () { clearTimeout(timer); };
  }

  /* ---------------------------------------------------------------------------------------------- import */
  function openImport(parsed, filename) {
    if (!parsed.ok) {
      var b0 = sheet(false); header(b0, 'Import');
      var bd0 = el('div', 'sh-body'); b0.appendChild(bd0);
      bd0.appendChild(el('p', 'note err', 'That file cannot be used:'));
      parsed.errors.slice(0, 8).forEach(function (e) { bd0.appendChild(el('p', 'note', e)); });
      return;
    }
    if (parsed.kind === 'widget') { var w = parsed.widget; openEditor({ id: w.manifest.id, custom: true, manifest: w.manifest, html: w.html, js: w.js, approved: { hosts: [], perms: [] }, fresh: true }); return; }
    var box = sheet(false);
    header(box, 'Import a page');
    var body = el('div', 'sh-body'); box.appendChild(body);
    var lay = root.FBGrid.cleanLayout(parsed.layout);
    body.appendChild(el('p', null, 'This file holds a layout with ' + lay.items.length + ' item' + (lay.items.length === 1 ? '' : 's') + ' and ' + parsed.widgets.length + ' widget' + (parsed.widgets.length === 1 ? '' : 's') + ' of your own. It replaces the page you have now.'));
    var list = el('div', 'imp-list'); body.appendChild(list);
    var checks = [];
    parsed.widgets.forEach(function (w) {
      var card = el('div', 'imp-w'); card.appendChild(el('b', null, w.manifest.name + '  ' + w.manifest.version));
      if (w.manifest.description) card.appendChild(el('small', 'w-dim', w.manifest.description));
      card.appendChild(permList(w.manifest));
      var needs = M.describePermissions(w.manifest)[0].perm !== 'none';
      var row = el('label', 'appr'); var c = el('input'); c.type = 'checkbox'; row.appendChild(c); row.appendChild(el('span', null, needs ? 'Allow these' : 'Needs nothing')); if (!needs) { c.checked = true; c.disabled = true; }
      card.appendChild(row); checks.push({ w: w, c: c, needs: needs }); list.appendChild(card);
    });
    var foot = el('div', 'sh-foot'); foot.appendChild(el('span', 'sp'));
    foot.appendChild(btn('Cancel', 'btn', close));
    foot.appendChild(btn('Import', 'btn pri', function () {
      var ps = checks.map(function (k) {
        var m = k.w.manifest;
        return ctx.installRecord({ custom: true, manifest: m, html: k.w.html, js: k.w.js, approved: { hosts: k.c.checked ? m.hosts : [], perms: k.c.checked ? m.permissions : [] } });
      });
      Promise.all(ps).then(function () { ctx.applyLayout(lay); close(); });
    }));
    box.appendChild(foot);
  }

  var api = { init: init, openGallery: openGallery, openEditor: openEditor, openImport: openImport, close: close, log: log, logsFor: logsFor, builtinRec: builtinRec, permList: permList, needsApproval: needsApproval };
  root.FBStudio = api;
})(typeof window !== 'undefined' ? window : globalThis);
