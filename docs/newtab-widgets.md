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

## Shipped widgets (look N3)

Each is a manifest plus a page and a script on the SDK, in `crates/fb/ntp/bw_time.js`, `bw_web.js`, `bw_local.js`,
`bw_shop.js` (and the older ones in `builtin.js`). The gallery tags say what each one needs.

| Widget | Network (host) | Reads |
| --- | --- | --- |
| Clock (analog and digital, zones) | none | none |
| Calendar, Focus timer (Pomodoro and timer), Countdown, World clock, Sun and moon | none | none (sun and moon: the chosen place) |
| Weather (7 days, hourly, animated scene; city search) | api.open-meteo.com, geocoding-api.open-meteo.com | the chosen place |
| Location (place, local time, sun arc; opt-in "use my approximate location") | api.open-meteo.com; ipwho.is only after the person taps the button and confirms | the chosen place |
| Search (engine picker), Quick links (folders), Notes, To-do, Shop search | none | none (own storage) |
| Most visited | none | `top_sites` |
| Bookmarks | none | `bookmarks` |
| Downloads | none | `downloads` |
| This PC (CPU, memory, disk, battery, uptime; every 2 s while visible) | none | `system_stats` |
| Hacker News | hn.algolia.com | none |
| News (RSS and Atom) | the feeds the person adds, public https only | `feeds` |
| GitHub repo | api.github.com | none |
| Exchange rates | api.frankfurter.dev | none |
| Crypto | api.coinbase.com | none |
| Electricity price (NO1 to NO5) | www.hvakosterstrommen.no | none |
| Departures (Entur) | api.entur.io (the app adds the `ET-Client-Name` header) | none |
| Picture of the day | api.nasa.gov, apod.nasa.gov (DEMO_KEY is rate limited and sometimes 503: the card shows an offline state and keeps the last picture) | none |
| Price watch | the product pages the person adds, public https only | `price_watch` |
| Recent shopping searches | none | `shop_history` |

Templates in the editor: Hello, Big clock, Fetch JSON, Counter.

### New permissions

`top_sites`, `bookmarks`, `downloads`, `shop_history`, `system_stats`, `price_watch`, `feeds` (plus the older `host_fetch`,
`storage`, `open_url`, `location`). A widget that has `host_fetch` and also a personal-data permission gets a red warning
in the approval text. The shipped widgets are approved at add time with exactly the hosts in their manifest.

### New bridge messages (page to app, closed list, strict schema)

`widget_fetch` (now with an optional JSON `body` of at most 4000 characters: a POST, only to an approved host),
`widget_image` (png, jpeg or webp only, sniffed, at most 4 MB, returned as a data address), `widget_place` (city search,
needs `location`), `wdata` (`top_sites`, `bookmarks`, `downloads`, `shop_searches`, `system`: read only, capped, each needs
its permission), `price_read`, `feed_read`. The page asks the app for each; the app checks the permission against its own
record, never against the page's claim.

### Price watch rules (host side, `ntp_glue.rs` and `ntp_read.rs`)

The app fetches each product page at most every 6 hours (30 minutes when the person presses Check now), with a polite
user agent, through the guarded fetch (https only, no private or loopback address at connect time, no cookies, 1 MB cap,
10 s timeout). It reads `robots.txt` first and stops if it disallows the path. A 403 or 429 blocks that address for 24
hours. The gate is saved in `new_tab_price.json`. FINN is refused (its terms forbid it). Amazon and Prisjakt are read only
where robots.txt allows, and the card warns that they often refuse. The price comes from JSON-LD `Product` offers, then
`og:price` and `product:price` meta tags, then an optional CSS selector (tag, class, id and attribute only). Only the parsed
price, currency and title reach the widget. The history (at most 90 points) stays in the widget's own storage. A price
that reaches the target, or falls 5 percent, shows a toast on the new tab. The widget says it reads public pages only.

### Recent shopping searches

The app asks the history database for the latest 600 visits (the same read the address bar uses) and `ntp_read.rs` picks out
search pages of Amazon, Prisjakt, FINN, Komplett, Elkjop, Proshop, Power, Kjell, NetOnNet, Webhallen, eBay, AliExpress,
CamelCamelCamel, PriceRunner, Geizhals, idealo and Google Shopping. Only the search words, the shop name, the host and a
rebuilt https address go to the page. There is no network. The widget has a switch (off reads nothing) and a Clear button
(it hides what is listed now with a time cut-off; it never deletes history).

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

Prisjakt or Amazon account import, FINN scraping and any logged-in scraping (no public API; scraping would break terms and
needs the person's cookies). Precise location (a chosen place, or the opt-in approximate one, only). A generic proxy or
eval bridge. A widget store. Widget network from inside the frame. From the research list, not built in N3: Wikipedia on this
day, air quality and pollen, MET weather warnings, stocks (no stable free source), Keepa charts, earthquakes, tides and
marine, now playing, link tiles for CamelCamelCamel and FINN (the Quick links widget can hold them).
