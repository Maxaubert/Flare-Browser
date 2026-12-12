// Headless Chromium renders of Max's glow CSS (ground truth). Never on screen.
// node render.mjs <jobs.json>: [{url, out, wait}] (url relative to this folder, hash allowed).
// The browser: FB_GLOW_CHROMIUM names a Chromium (or Playwright's headless shell) exe; without it Playwright's own
// installed Chromium is used (`npx playwright-core install chromium-headless-shell`).
import { chromium } from 'playwright-core';
import { readFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const exe = process.env.FB_GLOW_CHROMIUM || undefined;
const jobs = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const browser = await chromium.launch({ executablePath: exe, headless: true });
// The e2e's page area: 1428 by 660 CSS px at 1.5 (2142 by 990 device px).
const ctx = await browser.newContext({ viewport: { width: 1428, height: 660 }, deviceScaleFactor: 1.5 });
const page = await ctx.newPage();
for (const j of jobs) {
  const [file, hash] = j.url.split('#');
  const u = pathToFileURL(join(here, file)).href + (hash ? '#' + hash : '');
  await page.goto('about:blank');
  await page.goto(u);
  await page.waitForTimeout(j.wait ?? 1200);
  mkdirSync(dirname(join(here, j.out)), { recursive: true });
  await page.screenshot({ path: join(here, j.out) });
  console.log(j.out);
}
await browser.close();
