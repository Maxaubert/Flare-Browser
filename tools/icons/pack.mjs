// Packs the icon sets for the tiles' icon picker: node tools/icons/pack.mjs <folder with simple, lucide, lobe> <out file>.
// `crates/fb/src/icon_pack.rs` reads it: "FBI1", the packed list's length and its length unpacked (u32, little endian), the
// list, then the pictures, each packed by itself (raw deflate). A line of the list, with tabs between:
//   kind (a: AI, s: logo, l: symbol), id, name, words to find it by, colour (or empty), then place, packed and unpacked
//   length of its picture, and the same of the one in its own colours (0 0 0: there is none).
// In a picture `currentColor` is the ink.
import { deflateRawSync } from 'node:zlib';
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [from, out] = process.argv.slice(2);
const read = (...p) => readFileSync(join(from, ...p), 'utf8');
const names = (dir) => readdirSync(join(from, dir)).filter((f) => f.endsWith('.svg')).map((f) => f.slice(0, -4)).sort();
const SHAPES = new Set('svg title path defs stop linearGradient radialGradient g clipPath mask circle ellipse rect line polyline polygon filter feGaussianBlur feBlend feFlood feColorMatrix feOffset feComposite use'.split(' '));
const inner = (svg, file) => {
  for (const [, tag] of svg.matchAll(/<([a-zA-Z]+)/g)) if (!SHAPES.has(tag)) throw new Error(`${file}: <${tag}>`);
  if (/href="[^#]|url\((?!#)|\son[a-z]+=/i.test(svg)) throw new Error(`${file}: it points outside`);
  if (!/viewBox="0 0 24 24"/.test(svg)) throw new Error(`${file}: not 24 x 24`);
  return /<svg[^>]*>([\s\S]*)<\/svg>/.exec(svg)[1].replace(/<title>[^<]*<\/title>/, '').replace(/\s+/g, ' ').trim();
};
const doc = (attrs, body) => `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 24 24" ${attrs}>${body}</svg>`;
// The fill rules the picture's own <svg> has.
const root = (svg) => (/<svg[^>]*>/.exec(svg)[0].match(/\sfill(-rule)?="[a-zA-Z#0-9]+"/g) ?? []).join('');
const clean = (t) => t.replace(/&amp;/g, '&').replace(/[\t\r\n]+/g, ' ').trim();
const blobs = []; let at = 0; const lines = [];
const blob = (text) => { if (!text) return [0, 0, 0]; const raw = Buffer.from(text), b = deflateRawSync(raw, { level: 9 }), p = [at, b.length, raw.length]; blobs.push(b); at += b.length; return p; };
const add = (kind, id, name, words, hex, picture, own) => lines.push([kind, id, clean(name), clean(words).toLowerCase(), hex, ...blob(picture), ...blob(own)].join('\t'));

const simple = JSON.parse(read('simple/package/data/simple-icons.json'));
const slug = (t) => t.toLowerCase().replace(/\+/g, 'plus').replace(/\./g, 'dot').replace(/&/g, 'and').replace(/đ/g, 'd').replace(/ħ/g, 'h').replace(/ı/g, 'i').replace(/ĸ/g, 'k').replace(/ŀ/g, 'l').replace(/ł/g, 'l').replace(/ß/g, 'ss').replace(/ŧ/g, 't').replace(/ø/g, 'o').normalize('NFD').replace(/[^a-z0-9]/g, '');
const brands = new Map(simple.map((x) => [x.slug || slug(x.title), x]));

// AI: Lobe Icons. In it are also some that are no AI: those the logos have are left to them.
const lobe = names('lobe/package/icons'), base = lobe.filter((n) => !/-(color|text|text-cn|brand|brand-color|cn|combine)$/.test(n));
const OTHERS = new Set('adobe apple appwrite aws alibaba alibabacloud azure bilibili bilibiliindex bing capcut cloudflare digitalocean figma github google googlecloud huawei huaweicloud ibm lg microsoft notion obsidian railway snowflake tencent tencentcloud vercel yandex zapier amdradeoncloud docsearch rsshub'.split(' '));
const ALSO = { openai: 'chatgpt gpt chat', claude: 'anthropic', claudecode: 'anthropic terminal', grok: 'xai x', metaai: 'llama facebook', meta: 'facebook llama', copilot: 'microsoft', gemini: 'google bard', geminicli: 'google', gemma: 'google', notebooklm: 'google', antigravity: 'google', deepmind: 'google', codex: 'openai chatgpt', sora: 'openai video', dalle: 'openai pictures', qwen: 'alibaba tongyi', kimi: 'moonshot', midjourney: 'pictures', suno: 'music', elevenlabs: 'voice', runway: 'video', aws: 'amazon' };
const aiTitles = new Set();
for (const n of base) {
  const svg = read('lobe/package/icons', `${n}.svg`), name = /<title>([^<]*)<\/title>/.exec(svg)[1], other = OTHERS.has(n);
  if (other && (brands.has(n) || brands.has(slug(name)))) continue;
  const colour = lobe.includes(`${n}-color`) ? read('lobe/package/icons', `${n}-color.svg`) : '';
  const hex = /(?:fill|stop-color)="#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})"/.exec(colour)?.[1] ?? '';
  const six = hex.length === 3 ? [...hex].map((c) => c + c).join('') : hex;
  if (!other) aiTitles.add(slug(name));
  add(other ? 's' : 'a', n, n === 'openai' ? 'ChatGPT (OpenAI)' : name, `${ALSO[n] ?? ''}${other ? '' : ' ai'}`, six.toLowerCase(), doc('fill="currentColor" fill-rule="evenodd"', inner(svg, n)), colour && doc(root(colour), inner(colour, `${n}-color`)));
}
for (const n of names('simple/package/icons')) {
  const b = brands.get(n);
  if (!b) throw new Error(`simple: no words about ${n}`);
  if (aiTitles.has(slug(b.title))) continue;
  const words = [...(b.aliases?.aka ?? []), ...Object.values(b.aliases?.loc ?? {})].join(' ');
  add('s', n, b.title, words, b.hex.toLowerCase(), doc('fill="currentColor"', inner(read('simple/package/icons', `${n}.svg`), n)), '');
}
const tags = existsSync(join(from, 'lucide/package/tags.json')) ? JSON.parse(read('lucide/package/tags.json')) : {};
for (const n of names('lucide/package/icons')) {
  const name = n.replace(/-/g, ' ').replace(/^./, (c) => c.toUpperCase());
  add('l', n, name, (tags[n] ?? []).join(' '), '', doc('fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"', inner(read('lucide/package/icons', `${n}.svg`), n)), '');
}
const raw = Buffer.from(lines.join('\n')), list = deflateRawSync(raw, { level: 9 }), head = Buffer.alloc(12);
head.write('FBI1', 0, 'latin1'); head.writeUInt32LE(list.length, 4); head.writeUInt32LE(raw.length, 8);
writeFileSync(out, Buffer.concat([head, list, ...blobs]));
const n = (k) => lines.filter((l) => l[0] === k).length;
console.log(`OK icons.pack: ${n('a')} AI, ${n('s')} logos, ${n('l')} symbols, ${Math.round((12 + list.length + at) / 1024)} KB (the list ${Math.round(raw.length / 1024)} KB)`);
