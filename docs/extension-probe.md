# Extension probe (PR 2)

Date: 2026-12-04. Branch `feat/extension-probe`. Spec section 2.2, plan PR 2.

Question: do real Chrome Manifest V3 extensions run in our WebView2 embedding (a WebView2 child window of the
Slint window, one environment, one profile)?

**Answer: yes. The three gate checks pass. WebView2 stays the engine.**
One real gap was found: an extension popup in its own view does not know which tab is "current".
PR 9 has to handle it (see "Gaps" below).

## Setup

| Item | Value |
|---|---|
| WebView2 Runtime | 158.0.4370.45 (Evergreen, this PC) |
| SDK bindings | `webview2-com` 0.39.1 |
| Environment option | `AreBrowserExtensionsEnabled = true` (`ICoreWebView2EnvironmentOptions6`) |
| Load call | `ICoreWebView2_13::Profile` cast to `ICoreWebView2Profile7`, then `AddBrowserExtension(folder)` |
| How the app loads one | hidden flag `--load-extension <folder>`, honoured only with `--e2e` and `--user-data-dir` (a normal launch logs and ignores it, because an added extension stays in the profile, see gap 6). The page waits on `about:blank` until the engine answers, or at most 10 s, then loads its address. |
| Popup | hidden flag `--ext-popup`: after the page loads, `chrome-extension://<id>/<default_popup>` opens in a second WebView2 controller (the overlay slot), 360 x 480 px at the page's top right |
| Popup wall | an overlay view may open `chrome-extension://<id>/` only for an id the engine added in this run (`walls::extension_page_allowed`). A page's main frame still may not. |
| Test extension | `tools/e2e/fixtures/ext-probe/` (ours): service worker, content script, popup |
| Run | `fb-e2e --exe target\release\FlareBrowser.exe ext`, headless (parked off-screen, unfocusable), throwaway profile per run. `ext-popup`, `ext-tabs-api` and `ext-real` check again, with the popup view shown, that the window is still parked, unfocusable and in the background, and that the popup lies inside the page view. |

## Gate checks

| # | Check | Result | Evidence |
|---|---|---|---|
| 1 | MV3 service worker runs | **PASS** | `ext-service-worker`: the page sets a nonce and fires an event. The content script relays it with `chrome.runtime.sendMessage`. The worker answers with the same nonce, `isWorker: true` (`self instanceof ServiceWorkerGlobalScope`), and a token it wrote to `chrome.storage` at start. `chrome.runtime.onInstalled` fired with `reason: "install"`. |
| 2 | Content script runs on a normal page | **PASS** | `ext-content-script`: `data-fb-probe-cs="ran"` is on `<html>` of `http://127.0.0.1:<port>/ext-page`. A control run without the extension has no mark. The content script's `chrome.runtime.id` is the id the engine returned. |
| 3 | Popup loads as `chrome-extension://<id>/popup.html` in our own view | **PASS** | `ext-popup`: the overlay controller's `Source` is `chrome-extension://<id>/popup.html`, visible, bounds `[2287,89,360,480]` beside the page's `[0,81,2655,1674]`. The popup's `chrome.runtime.sendMessage` reaches the worker, and its `chrome.storage.local.get` returns the token the worker wrote (`workerTokenMatches: true`). |
| 4 | `chrome.tabs` and `chrome.action` | **Works, with a gap** (report only) | See the table below. |
| 5 | CRX from the Chrome Web Store, unpack, `AddBrowserExtension` | **PASS** (by hand, not in CI) | Dark Reader (MIT) and uBlock Origin Lite (GPLv3), fetched at test time from the store's update endpoint into a scratch folder, unpacked by `fb_ext::unpack`, loaded. The engine's id equals the store id, because the unpack writes the CRX's public key into `manifest.json` as `"key"`. Nothing was committed. |

## Every `chrome.*` call tried

From the worker (`sw.js`), the content script (`content.js`) and the popup (`popup.js`). "ok" means the call
resolved, and the value is what it returned.

| Where | Call | Result |
|---|---|---|
| worker | `chrome.storage.local.set` (at start) | ok |
| worker | `chrome.runtime.onInstalled` | fired, `reason: "install"` |
| worker | `chrome.runtime.onMessage` + async `sendResponse` | ok (answers from the page and from the popup) |
| worker | `chrome.storage.local.get(null)` | ok, `{installedReason, swStarted, swToken}` |
| worker | `chrome.tabs.query({})` | ok, **2 tabs**: the page (`active`, `status: complete`, URL and title right) and the popup view (`chrome-extension://<id>/popup.html`), each in its own window id |
| worker | `chrome.tabs.query({active, currentWindow})` | ok, `[<page tab id>]` |
| worker | `chrome.action.setBadgeText({text: "7"})` | ok |
| worker | `chrome.action.getBadgeText({})` | ok, `"7"` |
| worker | `chrome.action.setTitle` / `getTitle` | ok, `"fb probe set"` round trip |
| worker | `chrome.runtime.getManifest().version`, `chrome.runtime.id` | ok, `"1.0.0"`, the engine's id |
| worker | message `sender` | `tabId` of the page, `url`, `origin`, `frameId: 0` |
| content script | `chrome.runtime.id` | ok, the engine's id |
| content script | `chrome.storage.local.get(null)` | ok, `{}` (read at page load, before the worker's write was seen) |
| content script | `chrome.runtime.sendMessage` | ok, the worker's answer |
| popup | `chrome.runtime.sendMessage` | ok, the worker's answer. `sender.tabId` is the popup's own tab id. |
| popup | `chrome.storage.local.get(null)` | ok, the worker's token |
| popup | `chrome.tabs.query({active, currentWindow})` | ok, **but returns the popup itself**, not the page |
| popup | `chrome.tabs.query({})` | ok, the same 2 tabs as from the worker |
| popup | `chrome.action.getBadgeText({})` | ok, `"7"` |
| popup | `chrome.windows.getCurrent()` | ok, `{type: "popup", focused: false}`, the popup's own window |

## Real extensions (by hand, headless)

Run with `fb-e2e --exe <exe> --real-ext <crx, zip or folder> ext-real`. The file is fetched by hand into a scratch
folder. The scenario is skipped in CI and nothing is committed.

| Extension | Source | Loaded | Content scripts | Popup |
|---|---|---|---|---|
| Dark Reader 4.9.135 (MIT) | Chrome Web Store CRX3 (`eimadpbcbfnmbkopoojfekhnkhdbieeh`), 89 files, with `_metadata/` | yes, id = store id | yes: `<html data-darkreader-mode="dynamic" data-darkreader-scheme="dark">`, 9 `style.darkreader` elements, body `rgb(24, 26, 27)` | loads (`ui/popup/index.html`). It shows "This page is protected by browser", because it sees itself as the current tab. |
| Dark Reader 4.9.136 (MIT) | GitHub release `darkreader-chrome-mv3.zip`, 88 files | yes, id from the folder path (no key) | yes, same as above | same as above |
| uBlock Origin Lite 2026.1127.1828 (GPLv3) | Chrome Web Store CRX3 (`ddkjiahejlhfcafbddmgiahcphecmpfh`), 933 files, `__MSG_extName__` name | yes, id = store id. The engine names it "uBlock Origin Lite" (locales work). | not checked (no ad page in the test) | loads (`popup.html`). It shows "not a website", for the same reason. |

A `_metadata/` folder from the store CRX does not stop `AddBrowserExtension`. It is kept as it is.

## Gaps for PR 9 and earlier

1. **The popup's current tab is the popup.** WebView2 counts each controller as a tab in its own window. So in the popup,
   `tabs.query({active: true, currentWindow: true})` and `windows.getCurrent()` return the popup, not the page.
   Popups that act on "this page" (most of them: Dark Reader, uBlock Origin Lite) show the wrong state.
   Options to test in PR 9: open the popup with a query that names the page's tab id, if the extension reads it (most do not).
   Or a small script, put in the popup before its own scripts, that makes `chrome.tabs.query` with `currentWindow` return the page tab.
   Or ask Microsoft for a parent-tab hint (WebView2Feedback). Not solved here.
2. **An extension's new tab lands in our only tab.** Dark Reader opens its help page on install, and that page
   replaced the test page in the single tab. Traced with `FB_LOG=debug`: the engine raised `NewWindowRequested`
   (log `web Popup darkreader.org from 127.0.0.1 page`), and the skeleton's pop-up rule opens such a request in the
   view that asked. So PR 3's "pop-ups open as tabs" catches it. PR 3 must also make sure a request that no click
   started, but an extension made, opens as a new background tab and never replaces the active page.
3. **Badge and action state stay inside the engine.** `setBadgeText` and `setTitle` round-trip for the extension.
   WebView2 has no host API to read them, so our toolbar button cannot show the badge. (Spec section 12 already accepts this.)
4. **The popup view is a tab to extensions.** Every open popup shows up in `chrome.tabs.query({})` as a second tab
   with `active: true`. Extensions that count or list tabs see one extra.
5. **No signature check.** `fb_ext::crx` reads the CRX3 header (id and key) but does not verify the RSA or ECDSA
   signatures. A CRX from anywhere but the store's own HTTPS endpoint must be treated as unsigned until PR 9 adds the check.
6. **An added extension stays in the profile.** `ext-persist` adds the probe in one run, then starts a second run
   on the same profile without `--load-extension`: the content script still marks the page. So an extension is
   installed once, not on every start. PR 9 must keep its own list in step with the engine's
   (`GetBrowserExtensions`), give a remove button (`Remove`), and let the popup wall accept ids added in an earlier
   run (today it knows only this run's). This is why the probe flags work only with `--e2e` on a profile of its own.
7. **Manifest comments.** Chrome accepts `//` and `/* */` comments in `manifest.json`. `fb_ext` drops them before it
   parses (outside strings), and a CRX unpack rewrites the manifest without them when it adds the key.
8. Not checked: `declarativeNetRequest` blocking (uBlock Origin Lite on a page with ads). Options pages and the
   permission prompt came in PR 9.

## PR 9: what was built on these results (2026-12-05)

- **Install.** The extensions page (puzzle button in the address row) takes the full path of a folder, `.crx` or
  `.zip` file. (PR 11 turned the store on: see below.) Install by Chrome Web Store link or id is built but off (review of PR 9, 2026-12-05): with no yes
  from Max it runs only when the e2e names its local endpoint (`--ext-store-endpoint`, with `--e2e` and a profile of
  its own), and a store id typed in a normal run is refused before any connection; the app never calls
  `clients2.google.com`. Staging (copy, unpack, download) runs on a thread of its own; the list's writes, file
  removals and the commit run in order on a second one, so a slow download never holds up a write before quit
  (`crates/fb/src/ext_worker.rs`). An unpacked folder or zip without a manifest `key` gets an id made from its full
  path, so installing the same folder again replaces it (as Chrome does for an unpacked extension).
  A package is unpacked into `<profile>\extensions\.staging\` first; the prompt lists its permissions and host
  permissions; only "Add extension" moves it to `<profile>\extensions\<id>\<version>\` and adds it to the engine.
  A folder is copied (symlinks and reparse points refused, size and file limits). The zip unpack refuses `..`,
  absolute paths and drive letters (unit tests in `fb_ext::crx` and `fb_ext::install`).
- **Signature check (gap 5 closed).** `fb_ext::verify` checks every RSA (PKCS#1 v1.5, SHA-256) and ECDSA P-256 proof of
  a CRX3 with Windows CNG, as Chromium's `crx_verifier` does, and needs one proof by the key whose hash is the signed
  id. Checked by hand on the store CRX files of Dark Reader 4.9.135 and uBlock Origin Lite 2026.1127.1828 (2 RSA and
  1 ECDSA proof each): both pass, and one changed byte fails. A store install must be signed for the id asked for.
  A `.crx` from a file must verify; a `.zip` or folder is installed as "unsigned". Only a store package is called
  "signature checked": a signed file only proves it matches its own key, so the page says "self-signed package, id
  <id>". Unit tests sign with fresh RSA 2048 and ECDSA P-256 keys (CNG) and check both kinds of proof.
- **The app's list (gap 6).** `<profile>\extensions\extensions.json` holds each extension's source, switch and pin.
  At start the app reads the engine's list (`GetBrowserExtensions`) and brings it in step: it turns extensions on
  or off, adds the missing ones and removes the ones its list does not have (so `ext-persist` now reports "not
  kept"). Unknown extensions are removed only after the start's own adds have answered (an add of a folder the
  engine already has answers with the id it has), and a keyed entry whose engine id was never saved is matched by
  its own id. The first tab waits on `about:blank` until this is done (at most 10 s), so a turned-off extension
  never runs on the first page. Only that first view is held: a tab opened or switched to during those seconds loads
  at once. A missing or unreadable `extensions.json` is set aside (`extensions.json.bad`) and the list is rebuilt
  from `<id>\<version>\manifest.json` (newest version of each id, on); that run removes nothing and writes the
  rebuilt list, so the next start reads a whole list and never sweeps the installed folders.
- **Buttons and popups.** Each enabled, pinned extension with an `action` gets a button left of the shield, with its
  manifest icon (PNG only, size-capped) or a puzzle piece. Its popup opens in the tab's overlay view under the
  button, inside the page. It closes on Escape (the key hook passes Escape from the overlay view), on the popup's
  own `window.close()`, on a click in the page, on a second click of its button, on a window resize (the buttons
  move) and when a Slint overlay opens. Once its view is ready the popup takes the keys, so Escape reaches its key
  hook even when the page had them before the click.
- **Options.** A row's Options opens the extension's `options_ui.page` or `options_page` in a new tab. Its page is
  allowed in a tab only when the app sent the tab to that very address (the host keeps a one-shot mark per view,
  set by an open or a navigate and taken by the next navigation) or a page of the same extension did. A web page, a
  redirect or a new window never passes.
- **Still open.** The badge and changing icons (gap 3: no host API). An action without a popup: its
  `action.onClicked` cannot be fired from the host, so its button does nothing. The popup's current tab (gap 1).
- **Tests.** E2E `ext-install-folder`, `ext-install-crx`, `ext-install-store` (a local endpoint, `--ext-store-endpoint`,
  only with `--e2e` and a profile of its own), `ext-disable-restart`, `ext-remove`, `ext-action-popup`,
  `ext-options-reinstall` (a web page cannot open the options page, Options can; the same folder again and a raised
  version replace the entry).
- **What the tests do not prove.** Escape in the popup: `ext-action-popup` hands the shell the key event the
  engine's hook would pass from the overlay view (`popup-key`); the hook itself on the overlay view is not driven,
  because a parked, unfocusable window gets no real keys and the e2e never sends system input. The popup taking
  the keys when ready is skipped under `--e2e` (as every focus move is). An HTTPS-to-HTTP redirect from the store
  is refused by ureq's `https_only`; the unit test covers a plain HTTP address (no connection made), not a redirect.

## PR 11: the Chrome Web Store is on (2026-12-05)

- **Decision.** Max said yes to Chrome Web Store installs on 2026-12-05 ("install through the Mozilla or Chrome store";
  WebView2 is Chromium, so it is the Chrome Web Store). Install by store link or id is now on in a normal run: the CRX
  comes from the store's update endpoint over HTTPS only, and its signature must prove the id asked for, as before.
  Under `--e2e` it stays off unless the test names its own local endpoint (`--ext-store-endpoint`), so a test never
  reaches the store.
- **Get extensions.** The extensions page has a "Get extensions" button: `https://chromewebstore.google.com/` opens in a
  new tab in front. The install field also takes a store link.
- **Add to Flare Browser (PR 11, replaced by PR 14).** When the page in front is a store detail page (`chromewebstore.google.com/detail/<name>/<id>`,
  or the older `chrome.google.com/webstore/detail/...`), the address row shows an "Add to Flare Browser" button after
  the address field. It is the browser's own button, not an injected banner (the page script runs once per document
  and gets no second run), so it works whatever the store's page says ("Switch to Chrome"). It opens the extensions
  page and runs the usual install by id: fetch, signature check, then the prompt with the permissions, and "Add
  extension" installs it.
- **Tests.** E2E `ext-store-add` uses a fake store site (`--ext-store-site <url>`, `--e2e` on a profile of its own only):
  "Get extensions" opens its home, its detail page shows the button, the button opens the prompt for the probe's id
  (fetched from the local endpoint), and the install runs. Unit tests: `fb_ext::store::detail_page_id`, the shell's
  `ext_get` and `store_add`, the store's on/off rules in `args`.
- **By hand.** One real store install, headless, on a throwaway profile: see the PR 11 description for the result.
  Nothing of it is committed.
- **The store's own button (PR 14, checked 2026-12-06, WebView2 158).** The store page's main world has Edge's
  `chrome.webstorePrivate` and `chrome.management`. Its "Add to Chrome" calls
  `webstorePrivate.beginInstallWithManifest3`, which never answers in WebView2: no dialog, no install, the button
  stays pending. The store reads "installed" from `webstorePrivate.getExtensionStatus`, which the engine answers from
  its own profile. So the app takes the button over: its own script, in an isolated world of the store's pages
  (`fb_web::bridge`, `crates/fb/src/store_page.rs`), catches the person's trusted click, the app installs the
  tab's id through its dialog, and the script sets the label ("Add to Chrome" or "Remove from Chrome"). The address
  row's button is gone. `Page.addScriptToEvaluateOnNewDocument` missed the first store load from `about:blank` (a
  new renderer process), so the script runs at each document's DOMContentLoaded in a new isolated world instead.
  E2E `ext-store-button` replaces `ext-store-add`.

## Open questions for Max

- **Chrome Web Store terms.** Turned on with your yes (2026-12-05). The store's terms of use for a browser that is
  not Chrome were not checked (spec sections 12 and 14).
- **Two real extensions (acceptance check, still open).** The plan asks for one content blocker and one password
  manager or dark-mode extension that you name, run headless (`ext-real`, or an install of the `.crx` from a file),
  with the results here. Not done yet: only the CRX signatures of Dark Reader and uBlock Origin Lite were checked by
  hand. Which two?
- **Popup "current tab" gap (gap 1).** Is a shim acceptable (our script in the popup page), or should PR 9
  ship with the gap documented?

## Windows an extension opens itself (2026-12-27, Runtime 159.0.4402.78)

Found through Bitwarden 2026.11.0: "Unlock account" in its inline menu opened nothing. Probe: `tools/e2e/fixtures/ext-window/`.

| What | Result |
|---|---|
| `chrome.windows.create`, `chrome.tabs.create` from a worker | Raise `NewWindowRequested` on a page's view, as the person's own (`IsUserInitiated`), without size, place or name, and with the page as their source. The call answers `undefined`, where Chrome answers the window. Bitwarden goes on with its `id` for a passkey, so that threw: the site heard "failed" at once and the window stayed empty (Max, 2026-12-29). |
| A web page's click on a link to, or `window.open` of, the same extension page | The same event with the same facts. The two cannot be told apart there. |
| The request answered with a new view (`SetNewWindow`) | The extension's page loads. A web page's does not: the engine stops it, as Chrome does for a page that is not web accessible. |
| `chrome.windows.remove` on any view, a web page's tab too | **Ends the engine's browser process**, with every page. |
| `chrome.tabs.remove`, `window.close()` | Fine: `WindowCloseRequested`. |
| `chrome.windows.update` with a place off the screen | Refused by the engine ("Bounds must be at least 50% within visible screen space"). |
| `chrome.windows.create` with such a place | Refused the same way; the caller's callback has `lastError`, which Bitwarden does not read (2026-12-28). It works the place out from `chrome.windows.get` of the page's window. |
| `chrome.windows.update` with a size or place that is on the screen | The engine changes its own window inside ours and tells the app nothing. The view's box stays, and **draws nothing from then on**: old pixels of the window show in it (2026-12-28, Bitwarden's page asks for 480 px as it starts). A parked window's place is refused, so only the numbers (`innerWidth` against the box) tell it there. |
| `chrome.action.openPopup` | "Could not find an active browser window." |

So the app gives the request a view and never sends that view to the address itself. In each worker as it starts, it puts a
`windows.remove` that closes the window's tabs (`fb-web/src/ext_workers.rs`), and a `windows.create` that leaves the place
out: the app puts the window at the page's corner itself. It answers with the new window, found by its page
among the tabs that were not there before. A `windows.update` leaves out the size, place and state too. The page that asked may hold on to the
window, so the host lets it go only to pages of an extension, never to the web (`extension_windows` in `host.rs`). It
opens in the window in front, over a link popup too, which stays.

Still open: only the page an extension has as its popup opens this way, not its other pages. A window asked for while a
toolbar popup is open is refused. The safe `windows.remove` is in workers, popups and these windows, not in an
extension's page that is open as a tab (an options page).
