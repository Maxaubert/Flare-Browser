# New tab: layout editor and widgets (look N2)

The new tab page (`crates/fb/ntp/`) has an edit mode and a widget runtime. This page is for people who write widgets.
The code: `grid.js` (grid maths, presets), `manifest.js` (manifest check, RPC check), `widgets.js` (frame and SDK),
`builtin.js` (shipped widgets and templates), `studio.js` (gallery and editor), `app.js` (the editor on the page).
Host side: `ntp_widgets.rs` (saved data), `ntp_fetch.rs` (the guarded fetch), `ntp_glue.rs` and `ntp_page.rs` (the bridge).

## Edit mode

The pencil button (Customize) turns on a 12 column grid. Drag a widget or the clock or the site tiles; drag the corner
handle to resize (it snaps to cells). The toolbar has Add widget (the gallery), Layouts (Minimal, Dashboard, Focus, Zen),
Undo, Redo, Reset, Import, Export and Appearance. Each widget has Options, Duplicate and Remove. Moves use spring motion
on GPU transforms; in edit mode the cards wobble lightly. Reduced motion turns both off.

The layout is saved as `new_tab.json` in the profile (at most 24 items, 12 of them widgets) and is cleaned when read back.
Export writes a JSON file; Import reads a layout, a widget (`.json`) or a single-file widget (`.html`).

## A widget

A widget is a manifest plus HTML plus JS.

```json
{
  "id": "euro-in-dollars",
  "name": "Euro in dollars",
  "version": "1.0.0",
  "description": "One line for the gallery.",
  "icon": "EUR",
  "size": { "min": { "w": 2, "h": 2 }, "default": { "w": 4, "h": 3 }, "max": { "w": 12, "h": 12 } },
  "options": [ { "key": "city", "type": "text", "label": "City", "default": "Oslo" } ],
  "permissions": ["storage", "host_fetch"],
  "hosts": ["api.frankfurter.dev"],
  "refresh": 60
}
```

| Field | Rule |
|---|---|
| `id` | 2 to 40 characters: a-z, 0-9, hyphen. A custom widget cannot take a shipped widget's id. |
| `name` | 1 to 40 characters. |
| `version`, `description`, `icon` | 16, 160 and 8 characters at most. |
| `size` | `min`, `default`, `max` in grid cells (width of 12 columns, height in rows of 50 px). `min <= default <= max`. |
| `options` | At most 12. Types: `text`, `number` (`min`, `max`), `toggle`, `select` (`choices`), `color`. Each has `key`, `label`, `default`. |
| `permissions` | A subset of `storage`, `open_url`, `host_fetch`, `location`. |
| `hosts` | At most 8. `example.com` or `*.example.com` (a wildcard is a subdomain, never the bare name). No IP addresses, no `*`. Needed with `host_fetch` and only then. |
| `refresh` | Minutes between runs of `widget.every` (1 to 1440). A hint. |

The whole manifest is at most 8 KB. Sources are at most 100 KB each; a widget file at most 400 KB.
Unknown fields are dropped. Every broken rule gives one plain sentence in the editor.

## SDK

The SDK is injected into the frame as `window.widget`. Calls return promises.

| Call | What it does |
|---|---|
| `widget.ready` | Promise that resolves when the host has sent options and theme. |
| `widget.getOptions()` | The person's options laid over the manifest defaults. `widget.onOptions(fn)` runs on change. |
| `widget.theme`, `widget.onTheme(fn)` | `{name, dark, tokens}`. The tokens are also CSS variables: `--t-accent`, `--t-text`, `--t-dim` and so on. |
| `widget.storage.get(key, fallback)`, `.set(key, value)`, `.remove(key)`, `.keys()` | Needs `storage`. JSON values. 256 KB per widget, 200 keys, 64 KB per value. Keys: 1 to 64 of `A-Za-z0-9_.:-`. |
| `widget.fetch(url)` | Needs `host_fetch`. Returns `{ok, status, contentType, text, json()}`. GET only. See the security model. |
| `widget.openUrl(url)` | Needs `open_url`. http or https only. Works only right after a click inside the widget. |
| `widget.getLocation()` | Needs `location`. The place the person chose in Appearance: `{name, lat, lon}` rounded to 2 decimals. Never the real position. |
| `widget.resize(px)` | Ask for a height (when the card is on auto height). |
| `widget.onVisible(fn)`, `widget.visible` | False while the page or card is hidden. |
| `widget.every(ms, fn)` | Runs `fn` now, then each `ms` (1 s at least), only while visible. |
| `console.log/info/warn/error` | Go to the editor's console panel. |

## Permissions

The editor lists what the manifest asks for in plain words. The person must tick the approval box before a widget can be
saved. The approval is stored with the widget in `new_tab_widgets.json` (the approved hosts and permissions). The host checks
those records. It never believes the page's word for what was approved. Importing a widget never approves it.

## Security model

1. **Bridge.** Only the internal new tab origin gets the bridge. A web page, a sub frame or a widget frame has none. The
   bridge messages are a closed list with a strict shape, size caps and rate limits (`ntp_page.rs`).
2. **Frame.** Each widget runs in an iframe with `sandbox="allow-scripts"` only: an opaque origin, so no access to the host
   page, no storage, no cookies, no forms, no pop-ups, no downloads, no navigation of the top page. Its document carries its
   own CSP: `default-src 'none'`, `connect-src 'none'`, `frame-src 'none'`, `form-action 'none'`, `base-uri 'none'`,
   `worker-src 'none'`, and images and fonts only from `data:` and `blob:`. The page's own CSP has `frame-src about:`.
3. **No network in the widget.** This is stricter than "connect-src from the manifest hosts". A widget has no network of its
   own. `widget.fetch` sends a message over a private MessageChannel port. The host page checks it (the schema, the
   permission, the approved host list), then asks the app. The app fetches. Answers come back as text.
4. **Host fetch** (`ntp_fetch.rs`). https and port 443 only, no user name in the address, no cookies, no credentials, a
   polite user agent, a 1 MB cap (`fb_guard::read_capped`), 10 s, up to 3 redirects followed by hand and each one checked
   again against the approved hosts. A custom resolver refuses every loopback, private, link-local, unique-local,
   multicast, documentation and mapped address at connect time, so DNS rebinding and a redirect to an internal address both
   fail. Rate: 20 per minute per widget, 60 per minute in all, 4 at once, answers cached 60 s. Under `--e2e` it never fetches.
5. **Messages.** Every message from a frame is checked against a schema (`manifest.js validateCall`): version, integer id,
   a method from a closed list, parameters of the right kind and size (70 KB at most), a token bucket per widget. A method
   needs its approved permission. Nothing can reach `eval` or a generic proxy.
6. **open_url** needs the frame to be the focused element (a real click inside it) and has a rate limit. The address is
   checked again in the app.
7. **Files.** Imports are read with `fb_guard::read_capped`, typed by signature, size capped (video up to 200 MB), copied
   into the profile. A path is never saved. Saved data is untrusted when read back and cleaned again.

`tools/ntp/security.mjs` runs a deliberately hostile widget (`tools/ntp/hostile.js`) in the real page in headless Edge. It checks
that the widget cannot read the parent, use storage, open windows, use the network, navigate, or get an unapproved call
through, and that the page forwards none of them. Run it by hand: `node tools/ntp/security.mjs`. The same rules have
Node unit tests (`tools/ntp/test.mjs`, run by `cargo nextest` through `crates/fb/tests/ntp_js.rs`) and Rust tests.

## Shipped widgets

Weather (Open-Meteo, the place from Appearance), Notes, To do, Quote, Hacker News, Exchange rates (Frankfurter), Sun and
moon (computed), Shop search (opens a search on a shop the person picks; no scraping, no account), Countdown, World clock.
Templates in the editor: Hello, Clock, Fetch JSON, Counter.

## Examples

```js
// Counter: storage only
const n = (await widget.storage.get('n', 0)) + 1;
await widget.storage.set('n', n);
document.body.textContent = 'Opened ' + n + ' times';
```

```js
// Fetch JSON: manifest has "permissions": ["host_fetch"], "hosts": ["api.frankfurter.dev"]
widget.every(600000, async () => {
  const r = await widget.fetch('https://api.frankfurter.dev/v1/latest?base=EUR&symbols=USD');
  document.body.textContent = '1 EUR = ' + r.json().rates.USD + ' USD';
});
```

## Not built

Prisjakt or Amazon account import, FINN or Prisjakt scraping and any logged-in scraping (no public API; scraping would break
terms and needs the person's cookies). Precise or IP location (a chosen place only). A generic proxy or eval bridge.
A widget store. Widget network from inside the frame.
