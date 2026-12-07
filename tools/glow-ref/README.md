# The glow's reference

Max's glow CSS and the scripts that measured it (plan PR 29). The unit test `at_the_css_size_it_is_the_browser_s_render`
in `crates/fb/src/glow.rs` holds the numbers these renders gave.

| File | What |
|---|---|
| `max-glow.css` | Max's CSS, verbatim, as he gave it on 2026-12-07 (UI Lexicon, "Feedback and status / Badges and alerts"). |
| `ref.html` | The CSS in a page, plus a size knob `--k` (1 is the CSS as given). Params in the hash: `v`, `k`, `bg`, `l1`, `a2`, `a3`, `radius`. |
| `shop.html` | A light and a dark (`#dark`) shop page of our own, used as backgrounds. |
| `jobs.py` | Writes the list of renders: `python jobs.py jobs.json`. |
| `render.mjs` | Renders each job in headless Chromium (never on screen) at 1428 by 660 CSS px times 1.5. |
| `measure.py` | Reads the alpha down each edge's middle from a render over black and one over white. |

Make the numbers again:

```
npm install
python jobs.py jobs.json
node render.mjs jobs.json
python measure.py css-rest ref/ref-k1-v0-l10-black.png ref/ref-k1-v0-l10-white.png
```

`FB_GLOW_CHROMIUM` can name a Chromium exe; without it Playwright's installed Chromium is used. The renders
(`bg/`, `ref/`), `jobs.json` and `node_modules/` are not committed.
