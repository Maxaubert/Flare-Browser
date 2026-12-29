// The chat page's text rules (`crates/fb/chat/md.js`): node --test tools/chat/test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
const Md = createRequire(import.meta.url)('../../crates/fb/chat/md.js');
const T = (v) => ({ t: 'text', v });
const p = (s) => Md.parse(s);

test('text, bold, italic and code', () => {
  assert.deepEqual(p('a **b _c_** `x*y`')[0].c, [T('a '), { t: 'b', c: [T('b '), { t: 'i', c: [T('c')] }] }, T(' '), { t: 'code', v: 'x*y' }]);
  assert.deepEqual(p('snake_case_name 2 * 3 * 4 \\*no\\*')[0].c, [T('snake_case_name 2 * 3 * 4 *no*')]);
});
test('only web addresses are links', () => {
  assert.equal(p('[x](https://a.no/b_(c))')[0].c[0].href, 'https://a.no/b_(c)');
  for (const u of ['javascript:alert(1)', 'file:///c:/x', 'data:text/html,x', '/x', 'ms-settings:x']) {
    assert.deepEqual(p(`[x](${u})`)[0].c, [T(`[x](${u})`)]);
  }
  assert.deepEqual(p('See https://a.no/x. Bye')[0].c, [T('See '), { t: 'a', href: 'https://a.no/x', c: [T('https://a.no/x')] }, T('. Bye')]);
});
test('a link has no link in it: a click opens where the outer one says', () => {
  const a = p('[https://a.no/x](https://b.no/y)')[0].c[0];
  assert.deepEqual([a.href, a.host, a.c], ['https://b.no/y', 'b.no', [T('https://a.no/x')]]);
  assert.ok(p('[](https://b.no/y)')[0].c[0].c.every((x) => x.t !== 'a'));
});
test('a name that is another site gets the real one beside it', () => {
  const host = (name, to = 'https://evil.no/y') => p(`[${name}](${to})`)[0].c[0].host;
  for (const n of ['bank.no', 'www.bank.no/login', '**bank.no**', '`bank.no`', 'go to https://bank.no now', 'evil.no@bank.no', 'bank\u200b.no', '(bank.no)']) assert.equal(host(n), 'evil.no', n);
  for (const n of ['the shop', 'evil.no', 'www.evil.no/other', 'v2.0.1', '3.5', 'Node 20']) assert.equal(host(n), undefined, n);
  assert.equal(host('bank.no', 'https://www.bank.no/x'), undefined);
  assert.equal(p('See https://a.no/x')[0].c[1].host, undefined);
});
test('a picture is a card or a link, never a picture, and HTML stays text', () => {
  assert.equal(p('See ![x](https://a.no/p.png)')[0].c[1].t, 'a');
  const b = p('Two:\n![One](https://a.no/1) - 100,-\n![Two](https://a.no/2_(b))\nEnd');
  assert.deepEqual(b.map((x) => x.t), ['p', 'card', 'card', 'p']);
  assert.deepEqual([b[1].name, b[1].href, b[1].c, b[2].url], ['One', 'https://a.no/1', [T('100,-')], 'https://a.no/2_(b)']);
  assert.equal(p('- ![One](https://a.no/1)')[0].items[0][0].t, 'card');
  assert.equal(p('![x](javascript:alert(1))')[0].t, 'p');
  assert.deepEqual(p('<img src=x onerror=alert(1)>')[0].c, [T('<img src=x onerror=alert(1)>')]);
});
test('blocks', () => {
  const b = p('# Hi\none\ntwo\n\n- a\n  - b\n- c\n\n3. x\n4. y\n\n> q\n\n---\n| a | b |\n|---|:-:|\n| 1 | 2 | 3 |\n');
  assert.deepEqual(b.map((x) => x.t), ['h', 'p', 'ul', 'ol', 'quote', 'hr', 'table']);
  assert.equal(b[2].items.length, 2);
  assert.equal(b[2].items[0][1].t, 'ul');
  assert.equal(b[3].from, 3);
  assert.equal(b[6].rows[0].length, 2);
});
test('code keeps its text, also before it is closed', () => {
  assert.deepEqual(p('```js\n**a**\n\n  b\n```\nx').map((x) => x.t), ['code', 'p']);
  assert.deepEqual(p('```\na\nb')[0], { t: 'code', lang: '', v: 'a\nb' });
  assert.equal(p('- a\n  ```\n  x\n  ```')[0].items[0][1].v, 'x');
});
test('hostile and half written text ends soon and never throws', () => {
  const t0 = Date.now();
  for (const s of ['*'.repeat(20000), '['.repeat(20000), '`'.repeat(20001), '> '.repeat(5000), '- '.repeat(5000), '_a'.repeat(10000), '**a '.repeat(8000), '|'.repeat(20000), '[a](' .repeat(5000), 'https://' + '('.repeat(20000), '~~a'.repeat(8000)]) p(s);
  const text = '# A *b* [c](https://d.e) ```x\n- 1\n  2. `q`\n| a |\n|--|\n';
  for (let i = 0; i <= text.length; i++) p(text.slice(0, i));
  assert.ok(Date.now() - t0 < 3000, `${Date.now() - t0} ms`);
});
