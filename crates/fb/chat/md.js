'use strict';
// An answer's text to a tree of plain pieces (no HTML is ever made from it): `Md.parse(text)` gives blocks
// { t: 'p'|'h'|'code'|'ul'|'ol'|'quote'|'table'|'hr', ... } whose text is a list of inline pieces
// { t: 'text'|'b'|'i'|'s'|'code'|'a', v | c, href, host? }. `Md.draw(blocks, parent)` puts them in the page as nodes.
const Md = (() => {
  const DEPTH = 6;
  // Only a whole web address is a link; anything else stays the text it is.
  const web = (u) => {
    try { const x = new URL(u); return x.protocol === 'https:' || x.protocol === 'http:' ? x.href : null; } catch { return null; }
  };
  // The words of a drawn text, for a look at what a reader sees.
  const words = (list) => list.map((n) => n.v ?? (n.c ? words(n.c) : '')).join('');
  // The site that the name of a link says it goes to, or null. What does not show in it hides nothing.
  function says(name) {
    if (name.length > 4000) return '';
    const s = name.replace(/[\p{C}\p{M}\u115f\u1160\u3164\uffa0]/gu, '').replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}/]{1,50}$/gu, '');
    // An @ can put another site's name in front of the real one: '' is no site, so the real one always shows.
    if (/[@\uff20\ufe6b]/.test(s)) return '';
    const m = /^(?:[a-z]+:\/\/)?([\p{L}\p{N}_-]+(?:[.\u3002\uff0e][\p{L}\p{N}_-]+)+)(?:[/\\:?#]\S*)?$/iu.exec(s) || /https?:\/\/([^\s/\\:?#]+)/i.exec(s);
    // "3.5" and "v2.0.1" are versions.
    if (!m || /^v?\d+(?:\.\d+){1,2}$/i.test(m[1])) return null;
    const u = web(`https://${m[1]}`);
    return u ? new URL(u).hostname : m[1].toLowerCase();
  }
  const INLINE = /(`+)([\s\S]*?[^`])\1(?!`)|!?\[([^\]\n]*)\]\(\s*<?([^\s()<>]*(?:\([^\s()<>]*\)[^\s()<>]*)*)>?(?:\s+"[^"\n]*")?\s*\)|\*\*(?=\S)([\s\S]*?\S)\*\*|__(?=\S)([\s\S]*?\S)__(?!\w)|~~(?=\S)([\s\S]*?\S)~~|\*(?=[^\s*])([^*\n]*[^\s*])\*|(?<!\w)_(?=[^\s_])([^_\n]*[^\s_])_(?!\w)|(https?:\/\/[^\s<>"'`]+)|\\([\\`*_{}\[\]()#+\-.!~|>])/g;
  function inline(s, depth = 0) {
    const out = [];
    const text = (v) => { const l = out[out.length - 1]; if (l && l.t === 'text') l.v += v; else if (v) out.push({ t: 'text', v }); };
    if (depth > DEPTH) { text(s); return out; }
    let at = 0;
    for (const m of s.matchAll(INLINE)) {
      text(s.slice(at, m.index));
      at = m.index + m[0].length;
      if (m[1]) out.push({ t: 'code', v: m[2].replace(/\n/g, ' ') });
      else if (m[4] !== undefined) {
        const href = web(m[4]);
        // The address of a link that says another address is shown too: the text must not lie about where it goes.
        if (href) {
          const c = inline(m[3] || href, DEPTH).flatMap((p) => (p.t === 'a' ? p.c : [p])), u = new URL(href), site = says(words(c)), own = (s) => s.replace(/^www\./, '');
          out.push(site !== null && own(site) !== own(u.hostname) ? { t: 'a', href, host: u.host, c } : { t: 'a', href, c });
        } else text(m[0]);
      } else if (m[5] ?? m[6]) out.push({ t: 'b', c: inline(m[5] ?? m[6], depth + 1) });
      else if (m[7]) out.push({ t: 's', c: inline(m[7], depth + 1) });
      else if (m[8] ?? m[9]) out.push({ t: 'i', c: inline(m[8] ?? m[9], depth + 1) });
      else if (m[10]) {
        const tail = /[.,;:!?)\]*_]+$/.exec(m[10]);
        const u = tail && !(tail[0][0] === ')' && m[10].includes('(')) ? m[10].slice(0, -tail[0].length) : m[10];
        const href = web(u);
        if (href) out.push({ t: 'a', href, c: [{ t: 'text', v: u }] }); else text(u);
        text(m[10].slice(u.length));
      } else text(m[11]);
    }
    text(s.slice(at));
    return out;
  }
  const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([\w+#.-]*)/, ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/, HEAD = /^ {0,3}(#{1,6})\s+(.*?)\s*#*$/;
  // A line that begins as a picture is a card for the page it names. The picture is the app's to find: an address in an answer
  // is never loaded.
  const CARD = /^ {0,3}!\[([^\]\n]+)\]\(\s*<?(https?:\/\/[^\s()<>]*(?:\([^\s()<>]*\)[^\s()<>]*)*)>?\s*\)\s*(.*)$/;
  const card = (l) => { const m = CARD.exec(l), href = m && web(m[2]); return href && { t: 'card', name: m[1], href, url: m[2], c: inline(m[3].replace(/^[-:,\u2013\u2014|]\s*/, '')) }; };
  const HR = /^ {0,3}([-*_])(\s*\1){2,}\s*$/, SEP = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;
  const cells = (l) => l.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map((c) => inline(c.trim().replace(/\\\|/g, '|')));
  function parse(src, depth = 0) {
    const lines = String(src).replace(/\r\n?/g, '\n').split('\n'), out = [];
    let i = 0;
    const special = (l, next) => FENCE.test(l) || HEAD.test(l) || HR.test(l) || CARD.test(l) || ITEM.test(l) || /^ {0,3}>/.test(l) || (l.includes('|') && next !== undefined && next.includes('-') && SEP.test(next));
    while (i < lines.length) {
      const l = lines[i];
      let m;
      if (!l.trim()) { i++; continue; }
      if ((m = card(l))) { out.push(m); i++; }
      else if ((m = FENCE.exec(l))) {
        const body = [], end = new RegExp('^ {0,3}' + (m[1][0] === '`' ? '`' : '~') + '{' + m[1].length + ',}\\s*$');
        // A block not closed yet (the answer is still being written) goes to the end.
        for (i++; i < lines.length && !end.test(lines[i]); i++) body.push(lines[i]);
        i++;
        out.push({ t: 'code', lang: m[2], v: body.join('\n') });
      } else if ((m = HEAD.exec(l))) { out.push({ t: 'h', n: m[1].length, c: inline(m[2]) }); i++; }
      else if (HR.test(l)) { out.push({ t: 'hr' }); i++; }
      else if (/^ {0,3}>/.test(l) && depth < DEPTH) {
        const body = [];
        for (; i < lines.length && /^ {0,3}>/.test(lines[i]); i++) body.push(lines[i].replace(/^ {0,3}> ?/, ''));
        out.push({ t: 'quote', c: parse(body.join('\n'), depth + 1) });
      } else if ((m = ITEM.exec(l)) && depth < DEPTH) {
        const base = m[1].length, ordered = /\d/.test(m[2]), items = [];
        while (i < lines.length && (m = ITEM.exec(lines[i])) && m[1].length <= base + 1 && /\d/.test(m[2]) === ordered) {
          const inner = m[1].length + m[2].length + 1, body = [m[3]];
          for (i++; i < lines.length; i++) {
            const n = lines[i], pad = /^\s*/.exec(n)[0].length;
            if (!n.trim()) { if (lines[i + 1] !== undefined && /^\s*/.exec(lines[i + 1])[0].length >= inner && lines[i + 1].trim()) { body.push(''); continue; } break; }
            if (pad > base + 1) body.push(n.slice(Math.min(pad, inner)));
            else if (ITEM.test(n) || special(n, lines[i + 1])) break;
            else body.push(n.trim());
          }
          items.push(parse(body.join('\n'), depth + 1));
          let j = i;
          while (j < lines.length && !lines[j].trim()) j++;
          const nx = lines[j] !== undefined && ITEM.exec(lines[j]);
          if (nx && nx[1].length <= base + 1 && /\d/.test(nx[2]) === ordered) i = j;
        }
        out.push({ t: ordered ? 'ol' : 'ul', from: ordered ? parseInt(ITEM.exec(l)[2], 10) : 1, items });
      } else if (l.includes('|') && lines[i + 1] !== undefined && lines[i + 1].includes('-') && SEP.test(lines[i + 1])) {
        const head = cells(l), rows = [];
        for (i += 2; i < lines.length && lines[i].includes('|') && lines[i].trim(); i++) rows.push(cells(lines[i]).slice(0, head.length));
        out.push({ t: 'table', head, rows });
      } else {
        const body = [l.trimStart()];
        for (i++; i < lines.length && lines[i].trim() && !special(lines[i], lines[i + 1]); i++) body.push(lines[i].trimStart());
        out.push({ t: 'p', c: inline(body.join('\n')) });
      }
    }
    return out;
  }
  function el(tag, parent, cls) { const e = document.createElement(tag); if (cls) e.className = cls; parent.append(e); return e; }
  function put(list, parent) {
    for (const n of list) {
      if (n.t === 'text') n.v.split('\n').forEach((v, k) => { if (k) el('br', parent); parent.append(v); });
      else if (n.t === 'code') el('code', parent).textContent = n.v;
      else if (n.t === 'a') { const a = el('button', parent, 'link'); a.type = 'button'; a.dataset.url = n.href; a.title = n.href; put(n.c, a); if (n.host) el('span', a, 'host').textContent = ` (${n.host})`; }
      else put(n.c, el({ b: 'strong', i: 'em', s: 's' }[n.t], parent));
    }
  }
  // Its place is always there, so the text does not jump when the picture comes.
  function picture(box, data) { if (data) { const i = el('img', box); i.alt = ''; i.src = data; } }
  function draw(blocks, parent, pic = () => '') {
    for (const b of blocks) {
      if (b.t === 'card') {
        const a = el('button', parent, 'card'); a.type = 'button'; a.dataset.url = b.href; a.dataset.of = b.url; a.title = b.href;
        picture(el('span', a, 'art'), pic(b.url));
        const t = el('span', a, 'what'); el('b', t).textContent = b.name;
        if (b.c.length) put(b.c.flatMap(function flat(p) { return p.t === 'a' ? p.c.flatMap(flat) : [p]; }), el('span', t, 'fact'));
        el('small', t).textContent = new URL(b.href).hostname.replace(/^www\./, '');
        el('span', a, 'go').textContent = '\u203a';
        continue;
      }
      if (b.t === 'p') put(b.c, el('p', parent));
      else if (b.t === 'h') put(b.c, el(b.n < 3 ? 'h3' : 'h4', parent));
      else if (b.t === 'hr') el('hr', parent);
      else if (b.t === 'quote') draw(b.c, el('blockquote', parent), pic);
      else if (b.t === 'code') {
        const box = el('div', parent, 'codebox'), bar = el('div', box, 'codebar');
        el('span', bar).textContent = b.lang || 'text';
        const c = el('button', bar, 'copy'); c.type = 'button'; c.textContent = 'Copy';
        const pre = el('pre', box); pre.tabIndex = 0; el('code', pre).textContent = b.v;
      } else if (b.t === 'table') {
        const t = el('table', el('div', parent, 'scroll')), h = el('tr', el('thead', t)), body = el('tbody', t);
        for (const c of b.head) put(c, el('th', h));
        for (const r of b.rows) { const tr = el('tr', body); for (const c of r) put(c, el('td', tr)); }
      } else {
        const l = el(b.t, parent); if (b.t === 'ol' && b.from !== 1) l.start = b.from;
        for (const it of b.items) {
          const li = el('li', l);
          // A line of its own in an item needs no paragraph's room around it.
          if (it.length && it[0].t === 'p') { put(it[0].c, li); draw(it.slice(1), li, pic); } else draw(it, li, pic);
        }
      }
    }
  }
  return { parse, inline, draw, picture };
})();
if (typeof module !== 'undefined') module.exports = Md;
