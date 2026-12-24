// The page script (crates/fb/ntp/app.js) run whole under node, for test.mjs: just enough of a document, a clock the
// test turns by hand, an engine and widget instances that only note what they are told, and the app's end of the bus.
import fs from 'node:fs';
import path from 'node:path';

class Target {
  constructor() { this.on = {}; }
  addEventListener(t, f) { (this.on[t] = this.on[t] || []).push(f); }
  removeEventListener(t, f) { this.on[t] = (this.on[t] || []).filter((x) => x !== f); }
  dispatchEvent(e) { (this.on[e.type] || []).slice().forEach((f) => f.call(this, e)); }
}

class Style { setProperty(k, v) { this[k] = v; } }

class El extends Target {
  constructor(tag) {
    super();
    Object.assign(this, { tagName: tag.toUpperCase(), children: [], parentNode: null, attrs: {}, dataset: {}, style: new Style(), className: '', hidden: false, value: '', clientWidth: 1000, offsetHeight: 40, offsetWidth: 260, text: '' });
    const names = () => this.className.split(/\s+/).filter(Boolean);
    this.classList = {
      contains: (c) => names().includes(c),
      add: (...cs) => { this.className = [...new Set([...names(), ...cs])].join(' '); },
      remove: (...cs) => { this.className = names().filter((c) => !cs.includes(c)).join(' '); },
      toggle: (c, on = !names().includes(c)) => { this.classList[on ? 'add' : 'remove'](c); },
    };
  }
  get firstChild() { return this.children[0] || null; }
  get lastChild() { return this.children.at(-1) || null; }
  get isConnected() { return true; }
  get textContent() { return this.text + this.children.map((c) => c.textContent).join(''); }
  set textContent(v) { this.children.forEach((c) => { c.parentNode = null; }); this.children = []; this.text = String(v); }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, at) { c.remove(); const i = at ? this.children.indexOf(at) : -1; this.children.splice(i < 0 ? this.children.length : i, 0, c); c.parentNode = this; return c; }
  removeChild(c) { this.children = this.children.filter((x) => x !== c); c.parentNode = null; return c; }
  remove() { if (this.parentNode) this.parentNode.removeChild(this); }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; }
  hasAttribute(k) { return k in this.attrs; }
  removeAttribute(k) { delete this.attrs[k]; }
  get src() { return this.attrs.src || ''; }
  set src(v) { this.attrs.src = String(v); }
  getBoundingClientRect() { return { left: 0, top: 0, width: 100, height: 40, right: 100, bottom: 40 }; }
  /* One class, or one tag name, is all the page asks for here. */
  is(sel) { return sel.startsWith('.') ? sel.slice(1).split('.').every((c) => this.classList.contains(c)) : this.tagName === sel.toUpperCase(); }
  querySelectorAll(sel) {
    if (sel.startsWith(':scope > ')) return this.children.filter((c) => c.is(sel.slice(9)));
    return this.children.flatMap((c) => [...(c.is(sel) ? [c] : []), ...c.querySelectorAll(sel)]);
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  closest() { return null; }
  contains(x) { return x === this || this.children.some((c) => c.contains(x)); }
  focus() {}
  blur() {}
  click() { this.dispatchEvent({ type: 'click', target: this, stopPropagation() {}, preventDefault() {} }); }
}

/* As the real one where the page looks: no src means nothing to play and no frame; a load starts from nothing. */
class Video extends El {
  constructor() { super('video'); this.paused = true; this.readyState = 0; this.currentTime = 0; }
  play() { this.paused = false; return Promise.resolve(); }
  pause() { this.paused = true; }
  load() { this.readyState = 0; if (this.src) this.paused = true; }
  /* The first frame is there. */
  loaded() { this.readyState = 4; this.dispatchEvent({ type: 'loadeddata' }); }
}

export function openPage(dir, libs, state) {
  const { C, W, G, M, B } = libs;
  const ids = {}, sent = [], kinds = [], insts = [], posters = [];
  const root = new El('html'), body = new El('body'), win = new Target(), doc = new Target();
  const get = (id) => { if (!ids[id]) { ids[id] = id === 'wvid' ? new Video() : new El(id === 'wc' ? 'canvas' : 'div'); body.appendChild(ids[id]); } return ids[id]; };
  const make = (tag) => {
    const e = new El(tag);
    if (tag === 'canvas') { e.getContext = () => ({ drawImage: (from) => posters.push(from.readyState) }); e.toDataURL = () => 'data:image/jpeg;base64,AAAAAAAAAAAA'; }
    return e;
  };
  Object.assign(doc, { documentElement: root, body, hidden: false, activeElement: null, getElementById: get, createElement: make, createElementNS: (_, tag) => make(tag), querySelector: (s) => (s === '.hero' ? get('hero') : body.querySelector(s)), querySelectorAll: (s) => body.querySelectorAll(s) });

  /* The clock: timers and frames run only in tick(). */
  let now = 0, seq = 0, timers = [];
  const later = (f, ms) => { timers.push({ id: ++seq, at: now + (ms || 0), f }); return seq; };
  const cancel = (id) => { timers = timers.filter((t) => t.id !== id); };
  const settle = () => new Promise((r) => setImmediate(r));
  async function tick(ms) {
    const end = now + ms;
    for (;;) {
      await settle();
      const t = timers.filter((x) => x.at <= end).sort((a, b) => a.at - b.at || a.id - b.id)[0];
      if (!t) break;
      cancel(t.id); now = Math.max(now, t.at); t.f(now);
    }
    now = end;
  }

  class Engine {
    constructor() { this.kind = null; this.reasons = {}; this.mouse = [-1, -1]; this.lost = false; }
    setKind(k) { this.kind = k; if (k) kinds.push(k); return true; }
    setColors() {}
    setSpeed() {}
    setReason(n, on) { if (on) this.reasons[n] = true; else delete this.reasons[n]; }
    pausedBecause() { return Object.keys(this.reasons).join(','); }
    resize() {}
  }
  class Instance {
    constructor(o) { Object.assign(this, { rec: o.rec, wid: o.rec.id, options: o.options, visible: true, told: [], dead: false, frame: new El('iframe'), perms: o.rec.approved.perms }); insts.push(this); }
    setOptions(o) { this.options = o; this.told.push(o); }
    setVisible(v) { this.visible = v; }
    setSize() {}
    setTheme() {}
    stored() {}
    note() {}
    onCall() {}
    destroy() { this.dead = true; this.frame.remove(); }
  }
  let sight = null;
  class IntersectionObserver { constructor(f) { sight = f; } observe() {} unobserve() {} }
  let api = null;
  const ST = { init: (a) => { api = a; }, builtinRec: (d) => ({ id: d.manifest.id, custom: false, manifest: d.manifest, approved: { hosts: d.manifest.hosts, perms: d.manifest.permissions } }), logsFor: () => [], log() {}, close() {} };
  Object.assign(win, { FBCore: C, FBWalls: { ...W, Engine }, FBGrid: G, FBManifest: M, FBWidgets: { Instance }, FBBuiltin: B, FBStudio: ST, IntersectionObserver, innerWidth: 1000, innerHeight: 800 });

  /* The app's end: get_state is answered with `state` (null: never), the rest with a plain yes. */
  const tx = get('fb-tx'), rx = get('fb-rx');
  const reply = (o) => { const i = new El('i'); i.textContent = JSON.stringify(o); rx.appendChild(i); rx.dispatchEvent({ type: 'fb-rx' }); };
  tx.addEventListener('fb-tx', () => {
    while (tx.firstChild) {
      const m = JSON.parse(tx.removeChild(tx.firstChild).textContent);
      sent.push(m);
      if (m.t === 'get_state') { if (state) reply({ ok: true, id: m.id, tiles: [], widgets: [], ...state }); }
      else if (m.t === 'widget_get') { const w = (state.widgets || []).find((x) => x.manifest.id === m.wid); reply({ id: m.id, ok: !!w, widget: w && { ...w, html: '', js: '' } }); }
      else if (m.t === 'most_visited') reply({ id: m.id, ok: true, tiles: [], hidden: 0 });
      else reply({ id: m.id, ok: true });
    }
  });

  const env = {
    window: win, document: doc, location: { search: '' }, innerWidth: 1000, innerHeight: 800, performance: { now: () => now },
    setTimeout: later, clearTimeout: cancel, setInterval: () => 0, clearInterval() {}, requestAnimationFrame: (f) => later(f, 16), cancelAnimationFrame: cancel,
    Event: class { constructor(type) { this.type = type; } }, Image: class extends El { constructor() { super('img'); } }, IntersectionObserver,
  };
  new Function(...Object.keys(env), fs.readFileSync(path.join(dir, 'app.js'), 'utf8'))(...Object.values(env));

  return {
    ids, root, sent, kinds, insts, posters, tick, api, S: win.__ntp.S, engine: win.__ntp.engine, setWall: win.__ntp.setWall, setEditing: win.__ntp.setEditing,
    push: (m) => reply(m),
    hide: (hidden) => { doc.hidden = hidden; doc.dispatchEvent({ type: 'visibilitychange' }); },
    key: (key) => doc.dispatchEvent({ type: 'keydown', key, ctrlKey: true, preventDefault() {}, stopPropagation() {} }),
    card: (id) => get('grid').children.find((c) => c.dataset.id === id),
    /* The card is scrolled into or out of view. */
    see: (id, on) => sight([{ target: get('grid').children.find((c) => c.dataset.id === id), isIntersecting: on }]),
  };
}
