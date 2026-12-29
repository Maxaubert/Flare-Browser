'use strict';
// The chat panel's page. It draws what the app says and tells the app what the person does (docs/chat-plan.md); it knows
// nothing of the AI tools. The app's words come as nodes of text (`textContent`), never as HTML.
(() => {
  const $ = (id) => document.getElementById(id), host = window.chrome.webview;
  // Each word names the chat it is about: the app may have gone to another one since. Until the first chat is here there
  // is none to name, and the app can do nothing with the word: it waits, and goes out with that chat's name.
  let known = false; const early = [];
  const tell = (t, more) => {
    if (!known && !['ready', 'close', 'leave', 'list', 'new', 'pick', 'drop'].includes(t)) return early.push([t, more]);
    host.postMessage(JSON.stringify({ t, chat: now.chat || '', ...more }));
  };
  const icon = (d) => `<svg class="i" viewBox="0 0 18 18" aria-hidden="true"><path d="${d}"/></svg>`;
  const I = { plus: icon('M9 4v10M4 9h10'), x: icon('m5 5 8 8M13 5l-8 8'), up: icon('M9 14.5v-11M4.5 8 9 3.5 13.5 8'), stop: icon('M6 6h6v6H6z'), dn: icon('m5 7 4 4 4-4'), side: icon('m7 4.500 4.500 4.500L7 13.500'), down: icon('M9 3.5v11M4.5 10 9 14.5l4.500-4.500'), ok: icon('m4 9.500 3.500 3.500L14 6'), clock: icon('M9 2.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13zM9 5.500V9l2.300 1.500'), clip: icon('m14.5 8.300-5.800 5.800a3.300 3.300 0 0 1-4.700-4.700l6-6a2.200 2.200 0 0 1 3.100 3.100l-5.900 5.900a1.100 1.100 0 0 1-1.600-1.600l5.300-5.300'), file: icon('M5 2.500h5.500L14 6v9.500H5zM10.500 2.500V6H14'), mic: icon('M9 2.500a2.300 2.300 0 0 0-2.300 2.300v3.900a2.300 2.300 0 0 0 4.600 0V4.800A2.300 2.300 0 0 0 9 2.500zM4.300 8.500a4.700 4.700 0 0 0 9.400 0M9 13.200v2.300'), play: icon('M3.500 7v4H6l3.500 3V4L6 7zM12 6.500a3.500 3.500 0 0 1 0 5M13.800 4.500a6.300 6.300 0 0 1 0 9'), copy: icon('M7 7h7.500v7.500H7zM11 7V3.500H3.500V11H7') };
  const LOGO = { claude: '__CLAUDE__', codex: '__CODEX__', agy: '__AGY__' };
  const DOTS = '<span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>';
  const log = $('log'), field = $('in'), send = $('send'), menu = $('menu'), chip = $('model');
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; };
  const svg = (e, s) => { e.innerHTML = s; return e; };
  let items = [], rows = [], asks = new Map(), now = { state: 'idle', agent: 'claude', model: '', models: [] }, stick = true, last = 0, open = new Set(), pics = new Map();
  const toFoot = () => { log.scrollTop = log.scrollHeight; last = log.scrollTop; };

  svg($('new'), I.plus); svg($('close'), I.x); svg($('all'), I.clock); svg($('down'), I.down);

  // A picture, or a file by its name. `preview` is a small picture in the page's own words: nothing is loaded.
  function thing(f) {
    const box = el('div', f.preview ? 'pic' : 'file');
    if (f.preview) { const i = el('img'); i.src = f.preview; i.alt = f.name; i.title = f.name; i.draggable = false; box.append(i); } else { svg(box, I.file); box.append(el('span', '', f.name)); box.title = f.name; }
    return box;
  }
  function mine(it) {
    if (!it.files) return el('div', 'me', it.text);
    const wrap = el('div', 'mine'), all = el('div', 'things'); all.append(...it.files.map(thing)); wrap.append(all);
    if (it.text) wrap.append(el('div', 'me', it.text));
    return wrap;
  }
  // Questions that were answered stay where they were asked.
  function asked(it) {
    const box = el('dl', 'asked');
    for (const [q, a] of it.all) box.append(el('dt', '', q), el('dd', a ? '' : 'skip', a || 'Skipped'));
    return box;
  }
  const note = (it) => el('p', 'turned', it.text);
  function answer(it, n) {
    const box = el('div', 'ai');
    // When the answer is there, its steps are one line that opens. Until then a long list folds to its last three.
    const fold = it.end && it.steps.length > 1;
    if (fold) {
      const b = el('button', 'sum'), bad = it.steps.some((s) => s.ok === false);
      b.type = 'button'; b.setAttribute('aria-expanded', open.has(n)); svg(b, bad ? I.x : I.ok); if (bad) b.classList.add('bad');
      b.append(el('span', '', [...new Set(it.steps.map((s) => s.title))].join(', '))); b.insertAdjacentHTML('beforeend', I.side);
      b.onclick = () => { if (!open.delete(n)) open.add(n); redraw(n); }; box.append(b);
    }
    if (it.steps.length && (!fold || open.has(n))) {
      const ul = el('ul', 'steps'), all = open.has(n) || it.steps.length <= 4, hidden = all ? 0 : it.steps.length - 3;
      if (hidden) {
        const li = el('li'), b = el('button', '', `${hidden} more steps`);
        b.type = 'button'; b.onclick = () => { open.add(n); redraw(n); }; li.append(b); ul.append(li);
      }
      for (const s of it.steps.slice(hidden)) {
        const li = el('li', s.ok === null ? 'now' : s.ok ? '' : 'bad');
        svg(li, s.ok === null ? DOTS : s.ok ? I.ok : I.x); li.append(el('span', '', s.title)); ul.append(li);
      }
      box.append(ul);
    }
    const md = el('div', 'md');
    Md.draw(Md.parse(it.text), md, (u) => pics.get(u));
    box.append(md);
    if (md.querySelector('.codebox, table, .card')) box.classList.add('wide');
    if (it.end === 'stopped') box.append(el('p', 'note', 'Stopped'));
    if (it.end === 'failed') box.append(el('p', 'note bad', it.error || 'That did not work.'));
    const wrap = el('div', 'said'); wrap.append(box);
    // Only looks at the page so far.
    wrap.hidden = !it.text && !it.steps.length && !box.querySelector('.note');
    if (!it.end || !it.text) return wrap;
    const under = el('div', 'under'), c = svg(el('button', 'ib'), I.copy);
    c.type = 'button'; c.title = 'Copy'; c.setAttribute('aria-label', 'Copy the answer');
    c.onclick = () => copied(c, it.text, () => svg(c, I.ok), () => svg(c, I.copy));
    const of = `${now.chat} ${n}`, on = read.of === of, p = svg(el('button', 'ib'), on ? I.stop : I.play), what = on ? 'Stop reading' : 'Read aloud';
    p.type = 'button'; p.title = what; p.setAttribute('aria-label', what); p.dataset.of = of;
    p.onclick = () => aloud(of, n);
    under.append(c, p); wrap.append(under);
    return wrap;
  }
  // Reading aloud: the app has it done, or says that this page does it with the voices in Windows.
  let read = { of: '' }, reads = 0;
  const talk = window.speechSynthesis;
  function hush(of) {
    const was = read; read = { of };
    if (was.page) { was.page = false; talk.cancel(); }
    log.querySelectorAll('[data-of]').forEach((p) => { const on = p.dataset.of === of, what = on ? 'Stop reading' : 'Read aloud'; if (p.title !== what) { svg(p, on ? I.stop : I.play); p.title = what; p.setAttribute('aria-label', what); } });
  }
  // What a person would read out: no code, and a stop after each part.
  function words(n) {
    const md = rows[n].querySelector('.md').cloneNode(true);
    md.querySelectorAll('.codebox, img, button').forEach((e) => e.remove());
    md.querySelectorAll('td, th').forEach((e) => e.append(', '));
    md.querySelectorAll('p, li, tr, h1, h2, h3, h4, h5, h6, .card').forEach((e) => { if (!/[.!?:,]\s*$/.test(e.textContent)) e.append('.'); e.append('\n'); });
    return md.textContent.replace(/,\s*\n/g, '.\n').replace(/\n\s*\n+/g, '\n').trim().slice(0, 60000);
  }
  function aloud(of, n) {
    if (read.of === of) { hush(''); return tell('hush'); }
    const text = words(n); if (!text) return;
    hush(of); read.text = text; read.id = `r${++reads}`; tell('speak', { of: read.id, text });
  }
  function voice(m) {
    // Each reading has a name of its own: a word about the one before is not about this one.
    if (!read.id || m.of !== read.id || m.by === 'app') return;
    if (!m.by) return hush('');
    // A voice of this PC: the others send the text away. In parts: a long one stops halfway in some voices.
    const mine = read, v = talk.getVoices().filter((x) => x.localService), pick = v.find((x) => x.default) || v[0], over = () => { if (read === mine) { mine.page = false; hush(''); tell('hush'); } };
    if (!pick) return over();
    const parts = mine.text.split('\n').filter((x) => x.trim()); mine.page = true;
    parts.forEach((t, k) => { const u = new SpeechSynthesisUtterance(t); u.voice = pick; u.lang = pick.lang; if (k === parts.length - 1) u.onend = over; u.onerror = over; talk.speak(u); });
  }
  talk?.getVoices();
  function copied(b, text, on, off) { tell('copy', { text }); on(); setTimeout(off, 1400); }
  const draw = (n) => ({ me: mine, note, asked }[items[n].k] || answer)(items[n], n);
  // An answer grows many times a second: only what differs is touched, so a click, a selection or a code block's scroll
  // in it stays.
  function kids(a, b) {
    const want = [...b.childNodes];
    while (a.childNodes.length > want.length) a.lastChild.remove();
    want.forEach((k, n) => { const had = a.childNodes[n]; if (had) grow(had, k); else a.append(k); });
  }
  function grow(a, b) {
    if (a.nodeName !== b.nodeName) return a.replaceWith(b);
    if (a.nodeType === 3) { if (b.data.startsWith(a.data)) a.appendData(b.data.slice(a.data.length)); else a.data = b.data; return; }
    for (const { name } of [...a.attributes]) if (!b.hasAttribute(name)) a.removeAttribute(name);
    for (const { name, value } of b.attributes) if (a.getAttribute(name) !== value) a.setAttribute(name, value);
    kids(a, b);
  }
  function redraw(n) {
    const e = draw(n), had = rows[n];
    if (had && had.className.includes('said') && e.className === 'said') { had.hidden = e.hidden; return kids(had, e); }
    if (had) had.replaceWith(e);
    rows[n] = e;
  }

  function permission(a, who) {
    const box = el('section', 'ai ask'), h = el('h2', '', `${a.title}?`), dl = el('dl');
    box.append(h, el('p', 'tool', `${who} asks to use ${a.tool}`));
    for (const [k, v] of a.detail) dl.append(el('dt', '', k), el('dd', '', v));
    if (a.detail.length) box.append(dl);
    const btns = el('div', 'btns');
    const b = (how, text, p) => { const e = el('button', p ? 'btn p' : 'btn', text); e.type = 'button'; e.onclick = () => { btns.querySelectorAll('button').forEach((x) => (x.disabled = true)); tell('reply', { id: a.id, how }); }; btns.append(e); };
    b('allow', 'Allow', true);
    if (a.for_chat.length) {
      b('chat', 'Allow for this chat');
      const w = el('p', 'wide', '“Allow for this chat” covers:'); for (const s of a.for_chat) w.append(el('b', '', s)); box.append(w);
    }
    b('deny', 'No'); box.append(btns); hold(btns);
    return box;
  }
  // Answers that are filled in and not given yet: a look at another chat must not empty them.
  const half = new Map();
  function questions(a, of) {
    const mine = half.get(of) || { picks: a.questions.map(() => new Set()), texts: a.questions.map(() => '') };
    half.set(of, mine);
    const box = el('section', 'ai ask'), picks = mine.picks, own = [];
    a.questions.forEach((q, n) => {
      const f = el('fieldset'); f.append(el('legend', '', q.text));
      const mark = () => f.querySelectorAll('.opt').forEach((o, k) => o.setAttribute('aria-checked', picks[n].has(k)));
      q.options.forEach(([label, about], k) => {
        const o = el('button', 'opt', label); o.type = 'button'; o.setAttribute('role', q.many ? 'checkbox' : 'radio');
        if (about && about !== label) o.append(el('small', '', about));
        o.onclick = () => { const was = picks[n].has(k); if (!q.many) picks[n].clear(); if (was) picks[n].delete(k); else picks[n].add(k); if (!q.many) own[n].value = ''; mark(); ready(); };
        f.append(o);
      });
      const t = el('input', 'own'); t.placeholder = q.secret ? 'Hidden, and not saved in this chat' : 'Something else'; if (q.secret) { t.type = 'password'; t.autocomplete = 'off'; } t.setAttribute('aria-label', `Your own answer to: ${q.text}`); t.maxLength = 4000;
      t.oninput = () => { if (!q.many && t.value.trim()) { picks[n].clear(); mark(); } ready(); };
      t.onkeydown = (e) => { if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); if (!go.disabled) go.click(); } };
      t.value = mine.texts[n]; own[n] = t; f.append(t); mark(); box.append(f);
    });
    const said = () => a.questions.map((q, n) => [...picks[n]].sort((x, y) => x - y).map((k) => q.options[k][0]).concat(own[n].value.trim() || []).join(', '));
    const btns = el('div', 'btns'), go = el('button', 'btn p', 'Answer'), no = el('button', 'btn', 'Skip'); go.type = no.type = 'button';
    const ready = () => { own.forEach((t, n) => (mine.texts[n] = t.value)); go.disabled = said().some((s) => !s); };
    go.onclick = () => { go.disabled = no.disabled = true; tell('answers', { id: a.id, answers: said() }); };
    no.onclick = () => { go.disabled = no.disabled = true; tell('reply', { id: a.id, how: 'deny' }); };
    btns.append(go, no); box.append(btns); ready();
    return box;
  }
  // A click or key already on its way must not answer a question that just came (the app checks it too).
  const holds = new WeakMap();
  function hold(btns) {
    const all = [...btns.querySelectorAll('button')], set = (off) => all.forEach((b) => (b.disabled = off));
    clearTimeout(holds.get(btns)); set(true); holds.set(btns, setTimeout(set, 600, false));
  }

  // Works: a line at the foot of the chat for as long as it does, whatever stands above it. One element: made anew it would
  // blink with every word.
  const work = svg(el('p', 'work'), DOTS), clock = el('span'); let since = 0, tick = 0;
  work.setAttribute('role', 'status'); work.append('Working', clock);
  function works(m) {
    const on = m.state === 'working';
    if (!on || m.chat !== work.dataset.chat) { clearInterval(tick); tick = since = 0; clock.textContent = ''; }
    if (!on) return work.remove();
    if (!since) { since = Date.now(); work.dataset.chat = m.chat; tick = setInterval(() => { const s = Math.floor((Date.now() - since) / 1000); clock.textContent = s < 5 ? '' : s < 60 ? ` ${s} s` : ` ${Math.floor(s / 60)} min ${s % 60} s`; }, 1000); }
    if (log.lastChild !== work) log.append(work);
  }

  // A step up lets go of the foot at once; near the foot it takes hold again.
  function look() {
    if (log.hidden) return;
    const at = log.scrollTop;
    if (at !== last) stick = log.scrollHeight - at - log.clientHeight < (at < last ? 1 : 60);
    last = at; $('down').hidden = stick;
  }
  // A question that is longer than the panel is read from its top: its buttons come after all of it.
  let came = null;
  function place(e) {
    if (e.offsetHeight > log.clientHeight - $('foot').offsetHeight - 60) { stick = false; log.scrollTop = e.offsetTop - log.offsetTop - 24; $('down').hidden = false; }
  }
  // Its question went while somebody typed in it: the rest of the answer, which may be a secret, must not become a message
  // (which is kept as a draft). The keys go nowhere until a pause.
  let lost = false, typed = -1e9;
  // The message that was typed in the chat that was here last: the app may bring that one back before it heard the words.
  let left = { at: -1e9 };
  function chat(m) {
    const at = document.activeElement?.closest('.ask');
    if (!known) { stick = true; document.body.dataset.chat = m.chat; }
    else if (m.chat !== now.chat) {
      // What is typed belongs to the chat that was here; the new one's own comes right after this.
      const back = left.chat === m.chat && performance.now() - left.at < 1000 ? left.text : '';
      left = { chat: now.chat, text: field.value, at: performance.now() };
      keep(); shut(); field.value = back; slash(); stick = true; document.body.dataset.chat = m.chat;
    }
    look(); // its scroll event may still be on the way
    const fresh = items.length;
    if (m.all) { items = []; rows = []; asks.clear(); open.clear(); log.replaceChildren(); }
    items.length = Math.min(items.length, m.len);
    rows.splice(m.len).forEach((r) => r.remove());
    log.querySelectorAll('.new,.wait').forEach((e) => e.remove());
    for (const [n, it] of m.set) {
      const had = rows[n]; items[n] = it; redraw(n);
      if (!had) {
        // Questions stay under the last message.
        log.insertBefore(rows[n], [...asks.values()][0] || (work.isConnected ? work : null));
        if (!m.all && n >= fresh) rows[n].classList.add('fresh');
      }
    }
    const ids = new Set(m.asks.map((a) => a.id)), before = asks.size;
    for (const [id, e] of asks) if (!ids.has(id)) { e.remove(); asks.delete(id); }
    // The others moved: the second half of a double click must not say yes to one nobody read.
    if (asks.size < before) for (const [id, e] of asks) if (!m.asks.find((a) => a.id === id).questions) hold(e.querySelector('.btns'));
    for (const a of m.asks) if (!asks.has(a.id)) { const e = a.questions ? questions(a, `${m.chat} ${a.id}`) : permission(a, m.asker); e.classList.add('fresh'); asks.set(a.id, e); log.append(e);
      if (log.hidden) came = e; else place(e);
    }
    for (const k of half.keys()) if (k.startsWith(`${m.chat} `) && !ids.has(k.slice(`${m.chat} `.length))) half.delete(k);
    if (at && !at.isConnected && performance.now() - typed < 1000) lost = true;
    log.querySelector('.unread')?.remove();
    if (m.note) log.prepend(el('p', 'unread', m.note));
    works(m);
    const names = (s) => s.models.map((x) => x.agent + x.id).join(), more = names(m) !== names(now);
    now = m;
    // The models can come after a quick click on their button.
    if (more && !menu.hidden) offer();
    if (!known) { known = true; for (const [t, more] of early.splice(0)) tell(t, more); }
    if (m.loading && !m.len) { const w = svg(el('div', 'ai wait'), DOTS); w.setAttribute('aria-label', 'Loading'); log.append(w); }
    else if (!m.len && !m.asks.length && !m.note) {
      const e = svg(el('div', 'new'), LOGO[m.agent]); e.append(el('b', '', 'What are you looking for?'), m.about); log.append(e);
    }
    const name = m.name;
    svg(chip, LOGO[m.agent]); chip.append(el('span', '', name)); chip.insertAdjacentHTML('beforeend', I.dn); chip.setAttribute('aria-label', `Model: ${name}`);
    head(); button();
    if (stick) toFoot();
  }
  // All chats, newest first. The rows are kept: a click under way stays on its own.
  const list = $('list'), lines = new Map();
  const head = () => { $('head').textContent = list.hidden ? now.title || 'New chat' : 'All chats'; };
  function chats(all) {
    const on = !!all, was = !list.hidden;
    list.hidden = !on; head(); log.hidden = on; $('foot').hidden = on; chip.hidden = on; slash(true); $('all').setAttribute('aria-pressed', on);
    if (on) { shut(); $('down').hidden = true; } else if (was) { if (stick) toFoot(); if (came?.isConnected) place(came); came = null; field.focus(); }
    if (!on) return;
    const ids = new Set(all.map((c) => c.id));
    for (const [id, l] of lines) if (!ids.has(id)) { l.row.remove(); lines.delete(id); }
    list.querySelector('.none')?.remove();
    if (!all.length) list.append(el('p', 'none', 'No chats yet.'));
    all.forEach((c, n) => {
      let l = lines.get(c.id);
      if (!l) {
        const row = el('div', 'line'), go = el('button', 'go'), title = el('b'), line = el('small'), x = el('button', 'x');
        row.setAttribute('role', 'listitem'); go.type = x.type = 'button'; go.append(title, line); row.append(go, x);
        go.onclick = () => tell('pick', { id: c.id }); x.onclick = () => tell('drop', { id: c.id });
        l = { row, go, title, line, x }; lines.set(c.id, l);
      }
      if (list.children[n] !== l.row) list.insertBefore(l.row, list.children[n] || null);
      l.title.textContent = c.title; l.line.textContent = c.line;
      l.row.className = 'line' + (c.on ? ' on' : '') + (c.needs ? ' needs' : '') + (c.works ? ' works' : '') + (c.sure ? ' sure' : '');
      const t = c.sure ? 'Click again to delete' : 'Delete this chat';
      if (l.x.title !== t) { l.x.title = t; l.x.setAttribute('aria-label', `${t}: ${c.title}`); if (c.sure) l.x.textContent = 'Delete'; else svg(l.x, I.x); }
      if (c.on) l.go.setAttribute('aria-current', 'true'); else l.go.removeAttribute('aria-current');
    });
    if (!was) (list.querySelector('.on .go') || list.querySelector('.go') || $('all')).focus();
  }
  function button() {
    const stop = now.state === 'working' && !full();
    if (send.dataset.is !== String(stop)) { svg(send, stop ? I.stop : I.up); send.dataset.is = stop; send.setAttribute('aria-label', stop ? 'Stop' : 'Send'); send.title = stop ? 'Stop' : 'Send'; }
    send.disabled = !stop && (!full() || waits());
  }
  function theme(m) {
    const s = document.documentElement.style;
    for (const [k, v] of Object.entries(m.tokens)) s.setProperty('--' + k, v);
    s.colorScheme = m.dark ? 'dark' : 'light'; s.setProperty('--good', m.dark ? '#7fc99a' : '#2f7d4c'); s.setProperty('--shade', m.dark ? '40%' : '14%');
    document.body.classList.toggle('still', !m.motion);
  }

  // Pictures and files: the app has them, and this page draws what the app says.
  // `out`: given here, and the app has not said it knows of them. A message waits for these too.
  let held = [], count = 0, out = [];
  const coming = () => out.some((f) => f.chat === now.chat);
  const waits = () => talks() || coming() || held.some((f) => !f.ready), full = () => field.value.trim() || held.length || coming();
  const STEP = 3 * 180000;
  async function small(file) {
    if (!/^image\/(png|jpeg|gif|webp|bmp|avif)$/.test(file.type)) return '';
    try {
      const b = await createImageBitmap(file), k = Math.min(1, 360 / Math.max(b.width, b.height)), c = el('canvas');
      c.width = Math.max(1, Math.round(b.width * k)); c.height = Math.max(1, Math.round(b.height * k));
      const g = c.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(b, 0, 0, c.width, c.height); b.close();
      return [0.8, 0.5, 0.2].map((q) => c.toDataURL('image/webp', q)).find((u) => u.length < 80000) || '';
    } catch { return ''; }
  }
  const base64 = (blob) => new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result.slice(r.result.indexOf(',') + 1)); r.onerror = () => no(r.error); r.readAsDataURL(blob); });
  let line = Promise.resolve();
  function attach(files) {
    const chat = now.chat;
    // One after the other, in the order they were given.
    const all = [...files].map((file) => ({ file, about: { id: `f${Date.now().toString(36)}-${++count}`, chat } }));
    out.push(...all.map((f) => f.about)); button();
    all.forEach(({ file, about }, n) => line = line.then(async () => {
      tell('attach', { ...about, first: !n, name: file.name || 'picture.png', size: file.size, preview: await small(file) });
      if (file.size > 25 * 1024 * 1024) return;
      try { for (let n = 0; n < file.size; n += STEP) tell('piece', { ...about, data: await base64(file.slice(n, n + STEP)) }); } catch { tell('unattach', { ...about, failed: true }); }
    }));
    field.focus();
  }
  function files(m) {
    held = m.rows;
    // They are told in order: all up to this one are known.
    const got = out.findIndex((f) => f.id === m.got); out = out.slice(got + 1);
    const box = $('files'); box.hidden = !held.length && !m.note;
    box.replaceChildren(...held.map((f) => {
      const t = thing(f), x = svg(el('button', 'off'), I.x); t.setAttribute('role', 'listitem'); t.classList.toggle('waits', !f.ready);
      x.type = 'button'; x.title = 'Remove'; x.setAttribute('aria-label', `Remove ${f.name}`); x.onclick = () => { tell('unattach', { id: f.id }); field.focus(); };
      t.append(x); return t;
    }));
    if (m.note) { const p = el('p', '', m.note); p.setAttribute('role', 'alert'); box.append(p); }
    button();
  }
  // Dictation: the app hears and writes; the words come into the field, and the person sends them.
  let mic = { step: 'idle' };
  const talks = () => ['opens', 'hears', 'writes'].includes(mic.step);
  function dictate(m) {
    const was = mic.step, b = $('mic'), box = $('talk'), on = m.step === 'hears'; mic = m;
    const what = on ? 'Stop and write it down' : 'Dictate';
    b.title = what; b.setAttribute('aria-label', what); b.classList.toggle('on', on); b.disabled = ['writes', 'loads'].includes(m.step);
    if (was !== m.step || !b.firstChild) { svg(b, on ? I.stop : I.mic); b.style.removeProperty('--loud'); }
    const act = (text, t, go) => { const a = el('button', 'act' + (go ? ' yes' : ''), text); a.type = 'button'; a.onclick = () => { tell(t); field.focus(); }; return a; };
    if (m.step === 'loads' && was === 'loads') { box.querySelector('p').textContent = `Getting the speech model: ${m.pct} %`; box.querySelector('.bar i').style.width = `${m.pct}%`; return; }
    const p = (text) => el('p', '', text), dots = () => { const d = el('span', 'dots'); d.append(el('i'), el('i'), el('i')); return d; };
    const bars = el('span', 'bars'); if (on) for (let n = 0; n < 5; n++) bars.append(el('i'));
    const bar = el('span', 'bar'); bar.append(el('i'));
    const say = { opens: () => [dots(), p('Opening the microphone')], hears: () => [bars, p('Listening. Press Enter when you are done.'), act('Cancel', 'micoff')], writes: () => [dots(), p('Writing it down'), act('Cancel', 'micoff')],
      asks: () => [p(`Dictation needs a speech model, once (${m.mb}\u00a0MB). It runs on this PC: nothing you say is sent out.`), act('Not now', 'micoff'), act('Download', 'micget', true)], loads: () => [p(`Getting the speech model: ${m.pct} %`), act('Cancel', 'micoff'), bar] }[m.step];
    box.replaceChildren(...(say ? say() : m.note ? [p(m.note)] : [])); box.hidden = !box.firstChild;
    if (bar.isConnected) bar.firstChild.style.width = `${m.pct}%`;
    button();
  }
  function loud(v) {
    // A voice is about a tenth of the most there is.
    const x = Math.min(1, Math.sqrt(v) * 2.2); $('mic').style.setProperty('--loud', x.toFixed(2));
    $('talk').querySelectorAll('.bars i').forEach((b, n) => { b.style.transform = `scaleY(${Math.max(0.17, x * [0.5, 0.8, 1, 0.75, 0.45][n]).toFixed(2)})`; });
  }
  function said(text) {
    const a = field.selectionStart, z = field.selectionEnd, v = field.value;
    const t = (a && !/\s/.test(v[a - 1]) ? ' ' : '') + text + (v[z] && !/\s/.test(v[z]) ? ' ' : '');
    field.setRangeText(t, a, z, 'end'); field.oninput(); field.scrollTop = field.scrollHeight;
  }
  $('mic').onclick = () => { tell('mic'); field.focus(); };
  svg($('clip'), I.clip);
  $('clip').onclick = () => $('pick').click();
  $('pick').onchange = () => { attach([...$('pick').files]); $('pick').value = ''; };
  field.onpaste = (e) => {
    const all = [...e.clipboardData.files];
    // Cells and formatted text come with a picture of themselves: the words are what is meant.
    if (!all.length || e.clipboardData.getData('text/plain').trim()) return;
    e.preventDefault(); attach(all);
  };
  const brings = (e) => e.dataTransfer?.types.includes('Files') && list.hidden;
  document.addEventListener('dragover', (e) => { if (brings(e)) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; $('drop').hidden = false; } else if (e.target !== field) { e.preventDefault(); if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'; } });
  document.addEventListener('dragleave', (e) => { if (!e.relatedTarget) $('drop').hidden = true; });
  document.addEventListener('drop', (e) => { $('drop').hidden = true; if (brings(e)) { e.preventDefault(); attach([...e.dataTransfer.files]); } else if (e.target !== field) e.preventDefault(); });

  // The "/" menu: the tool's commands and skills, while the message is one word that begins with "/".
  const cmds = $('cmds');
  let offers = { state: 'none', rows: [] }, at = 0, off = '';
  // The app's own, which no tool lists.
  const OWN = ['clear', 'Start a new chat', ''];
  let chosen = false;
  const word = () => /^\/(\S*)$/.exec(field.value)?.[1].toLowerCase();
  // Names that begin with it, then parts of a name, then the words about it.
  function found(w) {
    const rank = ([n, about]) => { const l = n.toLowerCase(); return l === w ? -1 : l.startsWith(w) ? 0 : l.split(/[:_.-]/).some((p) => p.startsWith(w)) ? 1 : l.includes(w) ? 2 : w.length > 2 && about.toLowerCase().includes(w) ? 3 : 9; };
    return (offers.state === 'ready' ? [...offers.rows, OWN] : []).map((r) => [rank(r), r]).filter(([k]) => k < 9).sort((a, b) => a[0] - b[0]).map(([k, r]) => [...r, k]);
  }
  function hint(text, busy) { const p = el('p', '', busy ? '' : text); if (busy) { svg(p, DOTS); p.append(text); } p.setAttribute('role', 'status'); return p; }
  function slash(moved) {
    const w = word(), on = w !== undefined && off !== field.value && list.hidden;
    if (w === undefined) off = '';
    if (on && ['none', 'failed'].includes(offers.state) && !moved) tell('offers');
    const rows = on ? found(w) : [];
    // Nothing fits what is typed: it is a message, and Enter sends it.
    const show = on && (rows.length > 0 || offers.state !== 'ready' || !w);
    cmds.hidden = !show; field.setAttribute('aria-expanded', show); field.removeAttribute('aria-activedescendant');
    if (!show) return;
    shut();
    if (!moved) { at = 0; chosen = false; }
    if (!rows.length) {
      const say = { ready: 'No commands.', later: `The commands of ${offers.name} show here after your first message.`, failed: 'The commands could not be read.' }[offers.state];
      return cmds.replaceChildren(hint(say || 'Looking for commands', !say));
    }
    at = Math.max(0, Math.min(rows.length - 1, at));
    cmds.replaceChildren(...rows.map(([name, about, args, rank], n) => {
      const b = el('div', 'cmd'), line = el('span', '', '/' + name); b.id = `c${n}`; b.dataset.name = name; b.dataset.far = rank === 3;
      b.setAttribute('role', 'option'); b.setAttribute('aria-selected', n === at);
      if (args) line.append(el('i', '', args));
      b.append(line); if (about) b.append(el('small', '', about));
      return b;
    }));
    field.setAttribute('aria-activedescendant', `c${at}`);
    cmds.children[at].scrollIntoView({ block: 'nearest' });
  }
  function take(name) { field.value = `/${name} `; field.focus(); field.dispatchEvent(new Event('input')); }
  // The field keeps the keys.
  cmds.onpointerdown = (e) => e.preventDefault();
  cmds.onclick = (e) => { const c = e.target.closest('.cmd'); if (c) take(c.dataset.name); };
  function slashKey(e) {
    if (cmds.hidden || e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return false;
    const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 6, PageUp: -6 }[e.key], n = cmds.querySelectorAll('.cmd').length, row = cmds.children[at]?.dataset, one = row?.name;
    if (e.key === 'Escape') { off = field.value; slash(true); e.stopPropagation(); }
    else if (!n) return false;
    // Only the words about it fit: Enter takes such a one when it was gone to.
    else if (e.key === 'Enter' && row.far === 'true' && !chosen) return false;
    else if (step) { chosen = true; at = Math.abs(step) === 1 ? (at + step + n) % n : at + step; slash(true); }
    // Typed in full it is sent.
    else if ((e.key === 'Enter' && !e.shiftKey && field.value !== `/${one}`) || (e.key === 'Tab' && !e.shiftKey)) take(one);
    else return false;
    e.preventDefault();
    return true;
  }

  $('foot').onsubmit = (e) => {
    e.preventDefault();
    const text = field.value.trim();
    if (full()) { if (waits()) return; clearTimeout(later); later = 0; tell('say', { text }); field.value = ''; slash(); stick = true; button(); } else if (now.state === 'working') tell('stop');
  };
  // The app keeps what is typed: this page is made anew when the chat opens in another window.
  let later = 0;
  const keep = () => { if (later) { clearTimeout(later); later = 0; tell('draft', { text: field.value }); } };
  // A note about dictation was read by who goes on typing.
  field.oninput = () => { if (mic.note) dictate({ ...mic, note: '' }); button(); slash(); clearTimeout(later); later = setTimeout(keep, 300); };
  field.onblur = keep;
  field.onkeydown = (e) => {
    if (talks() && !e.isComposing && (e.key === 'Escape' || (e.key === 'Enter' && !e.shiftKey))) { e.preventDefault(); e.stopPropagation(); if (e.key === 'Escape') tell('micoff'); else if (mic.step === 'hears' && !e.repeat) tell('mic'); return; }
    if (slashKey(e)) return; if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); if (full() && !e.repeat) $('foot').requestSubmit(); } };
  $('new').onclick = () => { tell('new'); field.focus(); };
  $('all').onclick = () => tell('list', { on: list.hidden });
  list.onkeydown = (e) => {
    // A key that is held clicks again and again: that is no second click.
    if (e.key === 'Enter' && e.repeat) return e.preventDefault();
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key], all = [...list.querySelectorAll('.go')];
    const at = all.indexOf(e.target.closest('.line')?.querySelector('.go'));
    if (step && all.length) { e.preventDefault(); all[Math.max(0, Math.min(all.length - 1, at + step))].focus(); }
    if (e.key === 'Delete' && at >= 0 && !e.repeat) all[at].nextSibling.click();
  };
  $('close').onclick = () => tell('close');
  $('down').onclick = () => { stick = true; toFoot(); };
  log.onscroll = look;
  log.onclick = (e) => {
    const a = e.target.closest('.link, .card'), c = e.target.closest('.copy');
    if (a) tell('link', { url: a.dataset.url });
    if (c) copied(c, c.closest('.codebox').querySelector('pre').textContent, () => (c.textContent = 'Copied'), () => (c.textContent = 'Copy'));
  };
  // The pictures of the cards, by their pages' addresses.
  const drawn = (m) => {
    if (m.all) pics.clear();
    for (const [u, d] of m.set) if (d.startsWith('data:image/')) pics.set(u, d);
    for (const c of log.querySelectorAll('.card')) { const b = c.querySelector('.art'); if (!b.firstChild) Md.picture(b, pics.get(c.dataset.of)); }
  };
  const shut = (back) => { if (!menu.hidden) { menu.hidden = true; chip.setAttribute('aria-expanded', 'false'); if (back) chip.focus(); } };
  const offer = () => {
    menu.replaceChildren(...now.models.map((m) => {
      const on = m.id === now.model && m.agent === now.agent, b = svg(el('button'), LOGO[m.agent]); b.type = 'button'; b.setAttribute('role', 'menuitemradio'); b.setAttribute('aria-checked', on);
      b.append(el('span', '', m.name)); if (on) b.insertAdjacentHTML('beforeend', I.ok);
      b.onclick = () => { shut(); tell('model', { agent: m.agent, id: m.id }); field.focus(); };
      return b;
    }));
    (menu.querySelector('[aria-checked=true]') || menu.firstChild)?.focus();
  };
  chip.onclick = () => {
    if (!menu.hidden) return shut();
    off = field.value; slash(true);
    menu.hidden = false; chip.setAttribute('aria-expanded', 'true');
    offer();
  };
  menu.onkeydown = (e) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key], all = [...menu.children];
    if (step) { e.preventDefault(); all[(all.indexOf(document.activeElement) + step + all.length) % all.length].focus(); }
  };
  document.addEventListener('pointerdown', (e) => { if (!menu.contains(e.target) && !chip.contains(e.target)) shut(); if (!cmds.hidden && !cmds.contains(e.target) && e.target !== field) { off = field.value; slash(true); } });
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !e.isComposing) { if (!menu.hidden) shut(true); else if (!list.hidden) tell('list', { on: false }); else tell('leave'); } });
  // Typing anywhere goes to the field.
  document.addEventListener('keydown', (e) => {
    const before = typed; typed = performance.now();
    if (lost && document.activeElement === document.body && typed - before < 1000) return;
    lost = false;
    if (list.hidden && e.key.length === 1 && e.key !== ' ' && !e.ctrlKey && !e.altKey && !e.metaKey && !/^(INPUT|TEXTAREA)$/.test(document.activeElement.tagName)) field.focus(); });
  new ResizeObserver(() => { document.documentElement.style.setProperty('--foot', $('foot').offsetHeight + 'px'); if (stick) toFoot(); }).observe($('foot'));
  new ResizeObserver(() => { if (stick) toFoot(); }).observe(log);
  host.addEventListener('message', (e) => { const m = e.data; if (m.t === 'theme') theme(m); else if (m.t === 'chat') chat(m); else if (m.t === 'list') chats(m.rows); else if (m.t === 'files') files(m); else if (m.t === 'pics') drawn(m); else if (m.t === 'voice') voice(m); else if (m.t === 'mic') dictate(m); else if (m.t === 'loud') loud(m.v); else if (m.t === 'said') said(m.text); else if (m.t === 'offers') { offers = m; slash(true); } else if (m.t === 'hold') log.querySelectorAll('.ask .btns').forEach((b) => { if (!b.parentNode.querySelector('fieldset')) hold(b); }); else if (m.t === 'draft') { if (!field.value) { field.value = m.text; off = m.text; button(); } } else if (m.t === 'focus' && list.hidden) field.focus(); });
  dictate(mic); tell('ready');
})();
