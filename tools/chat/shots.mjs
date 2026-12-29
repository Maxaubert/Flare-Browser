// Pictures of the chat page with sample chats, drawn by headless Edge: node tools/chat/shots.mjs <folder> [theme..]
import { readFileSync, writeFileSync, mkdirSync, rmSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
const dir = new URL('../../crates/fb/chat/', import.meta.url), read = (f) => readFileSync(new URL(f, dir), 'utf8');
// "=name" draws only the pictures whose name begins so.
const some = process.argv.slice(3).filter((a) => a[0] === '=').map((a) => a.slice(1));
const [out, ...only] = process.argv.slice(2).filter((a) => a[0] !== '='), here = resolve(out);
mkdirSync(here, { recursive: true });
const claude = /const CLAUDE_ICON: &str = r##"(.*?)"##;/s.exec(readFileSync(new URL('../../crates/fb/src/chat_page.rs', import.meta.url), 'utf8'))[1];
const codex = readFileSync(new URL('../../crates/fb/ui/quick/agent-openai.svg', import.meta.url), 'utf8').trim().replace('<svg ', '<svg width="18" height="18" aria-hidden="true" ').replace('fill="#e8e6df"', 'fill="currentColor"');
const agy = readFileSync(new URL('../../crates/fb/ui/quick/agent-agy.svg', import.meta.url), 'utf8').trim().replace('<svg ', '<svg width="18" height="18" aria-hidden="true" ');
const T = {
  oled: [1, '#000', '#000', '#e9e7e0', '#c6c3b9', '#9b9992', '#f04f4f', '#ff8583', '#210505'],
  dark: [1, '#1b1b1a', '#232322', '#e9e7e0', '#c6c3b9', '#a3a199', '#d97757', '#e8a48c', '#1d0d06'],
  light: [0, '#f1f0ec', '#ffffff', '#1d1d1b', '#44433f', '#6b6963', '#c2410c', '#9a3412', '#ffffff'],
};
const theme = (n) => { const [dark, side, groundSolid, text, textSoft, dim, accent, accentInk, onAccent] = T[n]; return { t: 'theme', dark: !!dark, motion: false, tokens: { side, groundSolid, text, textSoft, dim, accent, accentInk, onAccent, danger: '#e5484d' } }; };
const step = (title, ok) => ({ title, ok }), me = (text) => ({ k: 'me', text }), ai = (text, steps = [], end = 'done', error = '') => ({ k: 'ai', text, steps, end, error });
const base = { t: 'chat', all: true, asks: [], state: 'idle', agent: 'claude', model: 'sonnet', name: 'Sonnet', asker: 'Claude', about: 'I can see the page beside this chat.', models: [['claude', 'sonnet', 'Sonnet'], ['claude', 'opus', 'Opus'], ['claude', 'fable', 'Fable'], ['claude', 'haiku', 'Haiku'], ['codex', 'gpt-6-sol', 'GPT-6 Sol'], ['codex', 'gpt-6-luna', 'GPT-6 Luna'], ['agy', 'gemini-4-neon-medium', 'Gemini 4 Neon'], ['agy', 'gemini-4-carbon-medium', 'Gemini 4 Carbon'], ['agy', 'gemini-4-hydrogen-medium', 'Gemini 4 Hydrogen']].map(([agent, id, name]) => ({ agent, id, name })) };
const chat = (items, more) => ({ ...base, title: items[0]?.text || '', len: items.length, set: items.map((x, i) => [i, x]), ...more });
const long = '**Yes, get the new one.** It plays for 75 hours, more than twice as long, and it folds up.\n\n### What differs\n\n- Battery: `75 h` against `35 h`\n- Bluetooth 5.4\n  - and two devices at once\n\n| Model | Price | Hours |\n|---|---|---|\n| CH730N | 1 490,- | 75 |\n| CH720N | 990,- | 35 |\n\n```js\nconst better = models.sort((a, b) => b.hours - a.hours)[0]; // a long line that has to scroll\n```\n\nMore at [What Hi-Fi?](https://www.whathifi.com/).';
const cx = { agent: 'codex', model: 'gpt-6-sol', name: 'GPT-6 Sol', asker: 'Codex' };
const ag = { agent: 'agy', model: 'gemini-4-neon-medium', name: 'Gemini 4 Neon', asker: 'Antigravity' };
const cmdRows = [['compact', 'Make the chat shorter for the tool, and go on', '[what to keep]'], ['context', 'What fills the memory of this chat', ''], ['compare', 'Compare two or more products in a table', '[products]'], ['recipe', 'Turn the page into a shopping list and short steps', ''], ['shop:deal', 'Is this a good price? Looks at other shops first', '[address]'], ['summary', 'The page in five lines', '']];
const offers = (state, rows, name = 'Claude') => ({ t: 'offers', state, name, rows });
// A drawn picture: nothing of a shop's is in here.
const art = (a, b) => `(() => { const c = document.createElement('canvas'); c.width = 360; c.height = 250; const g = c.getContext('2d'), l = g.createLinearGradient(0, 0, 360, 250); l.addColorStop(0, '${a}'); l.addColorStop(1, '${b}'); g.fillStyle = l; g.fillRect(0, 0, 360, 250); g.strokeStyle = '#fff'; g.lineWidth = 16; g.beginPath(); g.arc(180, 135, 62, Math.PI, 0); g.stroke(); g.fillStyle = '#fff'; g.fillRect(104, 130, 30, 60); g.fillRect(226, 130, 30, 60); return c.toDataURL('image/webp', .8); })()`;
const files = (rows, note = '') => ({ t: 'files', rows, note });
const S = {
  attach: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { type: 'Which of these fits me best?', more: files([{ id: '1', name: 'one.png', preview: 'ART1', ready: true }, { id: '2', name: 'two.png', preview: 'ART2', ready: false }, { id: '3', name: 'Headphones test 2026.pdf', preview: '', ready: true }]) }),
  attachnote: chat([], { more: files([], 'film.mp4 is too large: 25 MB is the most.') }),
  attached: chat([{ k: 'me', text: 'What is this, and is it any good?', files: [{ name: 'one.png', preview: 'ART1' }] }, ai('Over-ear headphones with a thick headband.'), { k: 'me', text: '', files: [{ name: 'one.png', preview: 'ART1' }, { name: 'two.png', preview: 'ART2' }, { name: 'Headphones test 2026.pdf', preview: '' }] }, ai('The first one. The test gives it the best sound.')]),
  cards: chat([me('Which of these should I get?'), ai('**The first one.** It plays longest, and it folds up.\n\n![Soundwell H9 wireless headphones](https://shop.example/p/1) 1 490,- and in stock\n![Soundwell H7](https://shop.example/p/2) 990,-\n![A name that is long enough to need a second line in this narrow chat, and then a third](https://other.example/p/3)\n\nThe other two have no case.')], { more: { t: 'pics', all: true, set: [['https://shop.example/p/1', 'ART1'], ['https://shop.example/p/2', 'ART2']] } }),
  slash: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { type: '/', more: offers('ready', cmdRows) }),
  slashc: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { type: '/com', more: offers('ready', cmdRows) }),
  slashwait: chat([], { type: '/', more: offers('asked', []) }),
  slashlater: chat([], { ...ag, type: '/', more: offers('later', [], 'Antigravity') }),
  mica: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { more: { t: 'mic', step: 'asks', pct: 0, mb: 669, note: '' } }),
  micb: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { more: { t: 'mic', step: 'loads', pct: 34, mb: 669, note: '' } }),
  micc: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { more: { t: 'mic', step: 'hears', pct: 0, mb: 669, note: '' }, then: { t: 'loud', v: 0.12 } }),
  micd: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { more: { t: 'mic', step: 'writes', pct: 0, mb: 669, note: '' } }),
  codex: chat([], cx),
  models: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { ...cx, open: true }),
  turned: chat([me('Is this worth it, or should I get the older one?'), ai('**Yes, get the new one.** It plays for 75 hours, more than twice as long.', [step('Look at the page', true)]), { k: 'note', text: 'Codex goes on from here' }, me('And where is it cheapest?'), ai('Kjell has it for `1 490,-`. The other two shops are 100 kr above that.', [step('Search the web', true)])], cx),
  codexask: chat([me('Save the link in my shopping list'), ai('I will add one line.', [], null)], { ...cx, state: 'needs', asks: [{ id: 'q', tool: 'Shell', title: 'Run a command', detail: [['command', 'Add-Content shopping.txt "https://example.com/headphones"']], for_chat: [] }] }),
  agymodels: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.')], { ...ag, open: true }),
  agyturned: chat([me('Is this worth it?'), ai('**Yes.** It plays for 75 hours.', [step('Look at the page', true)]), { k: 'note', text: 'Antigravity goes on from here' }, me('Save the link in my shopping list'), ai('I will add one line.', [], null)], { ...ag, state: 'needs', asks: [{ id: 'q', tool: 'a command', title: 'Run a command', detail: [['command', 'Add-Content shopping.txt "https://example.com/headphones"'], ['Antigravity says', 'Adds the link to the list']], for_chat: [] }] }),
  new: chat([]),
  answer: chat([me('Is this worth it, or should I get the older one?'), ai(long, [step('Look at the page', true), step('Search the web', true)])]),
  work: chat([me('Is this worth it?'), ai('', ['Read a.md', 'Read b.md', 'Read c.md', 'Search the web', 'Look at the page'].map((x) => step(x, true)).concat(step('Compare the two', null)), null)], { state: 'working' }),
  ask: chat([me('Save the link in my shopping list'), ai('I will add one line.', [], null)], { state: 'needs', asks: [{ id: 'q', tool: 'Bash', title: 'Run a command', detail: [['command', 'echo "https://example.com/very/long/address/that/wraps" >> shopping.txt\necho done'], ['description', 'Add the link']], for_chat: ['Bash: echo:*'] }] }),
  pick: chat([me('Order one'), ai('Two shops have it.', [], null)], { state: 'needs', asks: [{ id: 'q', questions: [{ text: 'Which shop should I use?', many: false, options: [['Kjell', '189 kr, pick up today'], ['Clas Ohlson', '229 kr, home by Friday']] }] }] }),
  secret: chat([me('Sign me in to the test server'), ai('I need its key first.', [], null)], { ...cx, state: 'needs', asks: [{ id: 'q', questions: [{ text: 'What is the key of the test server?', many: false, secret: true, options: [] }] }] }),
  linkhost: chat([me('Where do I sign in?'), ai('Sign in at [bank.example](https://other.example/login), or read [the guide](https://bank.example/guide) first. Both open in a new tab.')]),
  asked: chat([me('Order one for me'), ai('Two shops near you have it. I need to know which one you want.'), { k: 'asked', all: [['Which shop should I use?', 'Kjell'], ['Should it be a gift?', '']] }, ai('Kjell it is. I put it in the basket there, and stop before the payment.', [step('Click', true)], null)], { state: 'working' }),
  failed: chat([me('Hello'), ai('', [], 'failed', 'You are not signed in. Run claude and sign in there first.'), me('Again'), ai('One, two', [step('Read x', false)], 'stopped')]),
};
const edge = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
for (const t of only.length ? only : ['oled', 'light']) for (const [n, m] of Object.entries(S)) {
  if (some.length && !some.some((x) => n.startsWith(x))) continue;
  const stub = `window.chrome=window.chrome||{};chrome.webview={postMessage(){setTimeout(()=>{for(const m of ${JSON.stringify([theme(t), m, ...(m.more ? [m.more] : []), ...(m.then ? [m.then] : [])]).replace(/</g, '\\u003c').replaceAll('"ART1"', art('#e2574c', '#5b2a86')).replaceAll('"ART2"', art('#2a9d8f', '#1d3557'))})cb({data:m})},0)},addEventListener(_,f){cb=f}};let cb;`;
  const js = stub + read('md.js') + read('chat.js').replaceAll('__CLAUDE__', () => claude).replaceAll('__CODEX__', () => codex).replaceAll('__AGY__', () => agy) + (m.type ? `;setTimeout(()=>{const f=document.getElementById('in');f.value=${JSON.stringify(m.type)};f.dispatchEvent(new Event('input'))},50)` : '') + (m.open ? ";setTimeout(()=>document.getElementById('model').click(),50)" : '');
  const f = join(here, `${t}-${n}.html`);
  writeFileSync(f, read('index.html').replace('__CSS__', () => read('chat.css')).replace('__JS__', () => js).replaceAll('__NONCE__', 'x'));
  const prof = join(here, 'profile');
  execFileSync(edge, ['--headless=new', '--hide-scrollbars', `--user-data-dir=${prof}`, '--window-size=520,820', `--screenshot=${join(here, `${t}-${n}.png`)}`, pathToFileURL(f).href], { stdio: 'ignore', timeout: 30000 });
  rmSync(f);
}
rmSync(join(here, 'profile'), { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
