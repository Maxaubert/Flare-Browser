# Flare Browser

A native Windows browser with vertical tabs: Rust, Slint (winit, software renderer) and WebView2.
Design: [docs/spec.md](docs/spec.md). Build order and PR scopes: [docs/plan.md](docs/plan.md).

## New features: look at T3 Code first (Max, 2026-12-27)
Before you design a new feature, check if [T3 Code](https://github.com/pingdotgg/t3code) (MIT) has a solution for it. Assume
that it is probably the best one, or take it as the starting point: it has a huge community. Say in the plan or the PR what
was taken from it, and why anything differs. What was read so far: [docs/t3code-notes.md](docs/t3code-notes.md).

## Layout
- `crates/fb`: the app (`FlareBrowser.exe`). the glue is `main.rs` (the `Ctl` controller), `wiring.rs` (the window's
  callbacks), `startup.rs` (start and timers) and `e2e_ctl.rs` (the e2e commands and state). The logic is `shell/`
  (`mod.rs`: the `Shell` struct and tab basics; an `impl Shell` file per area: `air`, `sleep`, `shield`, `ext`,
  `popup`, `keys`, `nav`, `records`, `omni`, `quick`, `ntp`, `perms`, `switch`, `events`), tested with the fake backend
  in `shell/tests/`. `ui/*.slint` is the window (sidebar, address row, menu).
- Windows (tab drag step 3): per-window state is `shell/win.rs` `WinState` and `win_ui.rs` `WinUi`, picked by `WinId`
  (one window so far). A window's callback or timer uses `with_win(id, ..)`; only app-wide answers use `with_app`.
  Tab ids come from one counter (`fb_tabs::model::Ids`); `WebBackend::move_view` puts a view in another window.
- `crates/fb-tabs`: tab logic (tab list with pinned group, used list and Ctrl walk, drag, chord table) and the
  saved session (`restore.rs` reads and writes `session.json`, `tabs_store.rs` keeps the file).
- Profile files: `session.json` (tabs, front tab, sidebar, last 25 closed tabs), `window.json` (normal size,
  place, maximised), `browser.db` (history, bookmarks, downloads) and `site-icons.bin` (the sites' icons, at most
  512 and 4 MiB; `fb-store/src/icons.rs`, a thread of its own; after a delete from the history, the icons of the sites it
  no longer holds go, bar bookmarked, pinned and added ones). The icons are not a table: an older build refuses a
  newer `user_version`. Restored tabs sleep (no view) until first picked; only
  the front tab loads.
- The quit (`fb/src/quit.rs`): call `quit::ask`, never `slint::quit_event_loop` alone, and only after every file is
  written. winit's hidden window is guarded against `WM_CLOSE` (`fb_win::loop_window`): destroyed, every wake-up of the
  loop is lost silently. e2e `quit-close-window`, `quit-close-all-windows`, `quit-no-wake`.
- Split view (step 1: from the tab menu; drag and gap resize are step 2): `fb-tabs/src/split.rs` is the layout tree,
  `TabModel` holds the splits (never pinned, members adjacent), `shell/split.rs` the visible panes, `split_glue.rs` the
  boxes and the composed still. `active()` is the FOCUSED pane; ask `is_visible` for "on screen" (never
  `active() == id` for that). e2e `split-*`; spec section 7.
- `crates/fb-store`: `browser.db` (SQLite, WAL, `user_version` migrations): history, bookmarks (folders one level
  deep), suggestion ranking. `Db` is its own thread: every read and write goes through it, the UI never waits.
  New tables go as a new entry at the end of `schema::MIGRATIONS`, never an edit of a shipped one. A quit closes
  `Db` with a time limit (`close_within`), never an unbounded join. A delete leaves no bytes in the file or its log
  (`secure_delete`, the log cut when idle); backups and costs: docs/installer.md. Addresses read from the file reach the
  engine only through `shell::from_records` (http and https only).
- `crates/fb/src/library.rs`: the shell's side of the records (bookmark copy in memory, suggestions, history
  page); it queues `StoreOp`s that `main.rs` hands to `Db`. A visit is a good load at a new http(s) address
  (not a reload, not a restored or woken tab's first load).
- `crates/fb/src/downloads.rs`: the downloads list (file name clean-up, unique names, states, rows in
  `browser.db`). Downloads go to the Downloads folder; under `--e2e` only to `<profile>\downloads`, and Open and
  Show in folder launch nothing there (they are noted in the state). The find bar (Ctrl+F, `ui/find.slint`) is a
  layout row above the page, never an overlay: the page stays live. The downloads list covers the page (still).
- A new tab page never takes the screen unpainted (`shell/hold.rs`): the old view stays up, the new one is shown below
  the window until `report_ready`, then moves over it; new tabs have no switch effect. A closed front tab's view
  stays up the same way, until the next page answers that it has painted (two animation frames, `PAINTED`; 2 s at most,
  0.7 s for a tab that slept, e2e `newtab-close-sleeping`). The page shows nothing but the
  ground before its state is in (`html.live`), has no entrance animations, and replaces a lost WebGL canvas
  (docs/logging.md). An overlay waits up to 0.7 s for that page before its still. e2e `newtab-smooth`
  (`FB_E2E_FRAME_DIR` keeps the recorded frames to look at).
- `crates/fb-adblock`: ad blocking (adblock-rust 0.13.7, MPL-2.0, unmodified). Lists are fetched at run time with
  ETags into `<profile>\adblock\`, refreshed daily, the compiled engine cached; its own thread (`Worker`), and the
  switches on a second small thread that the quit waits for (`close_within`). Scriptlet resources are pinned to one
  commit of brave/adblock-resources with its SHA-256 (`lists::RESOURCES_COMMIT`); a new version is a change there.
  Under `--e2e` only `--filter-list` URLs are fetched (none by default); `--no-request-filter` is the perf
  baseline. `crates/fb/src/shield.rs` is the shell's side (the shield page, switches, credits); the engine asks it
  through `RequestFilter`/`PageScripts` on `WebBackend`, with `try_borrow` only. Notices: `THIRD-PARTY-NOTICES.md`.
  `tools/check-no-lists.sh` keeps lists out of the repo and the build.
- Stay ready after closing (2026-12-26, off by default, spec section 7): `standby.rs`. The run ends as always, then a
  copy with `--standby` waits hidden and saves nothing; a start hands over to it (`Ctl::leave_standby`). Before you copy a new
  exe over the installed one, run it with `--end-standby`. Never spawned under `--e2e`; e2e `standby-wait`.
- Third-party notices (PR 21): after any crate change (a dependabot bump too) run `tools/notices/gen-notices.ps1` and
  commit `THIRD-PARTY-CRATES.md`; non-crate code (Slint, ConPTY, WebView2 loader, SQLite) is in
  `THIRD-PARTY-NOTICES.md` by hand. A bump of `slint*`, `webview2-com-sys` (its loader SHA-256 and SDK version),
  `libsqlite3-sys`/`rusqlite` (the SQLite version) or `adblock` also needs the hand-written versions there and in
  `shield.rs` `ENGINE_NOTICE` updated. Slint's `AboutSlint` badge (its licence's attribution) is on the shield page.
- Ad-block cost (measured 2026-12-05, `adblock-perf`, 300 loopback images): the `WebResourceRequested` hop costs
  about 0.24 to 0.27 ms per request; our handler about 6 us; the page scripts nothing measurable. The gate is a
  budget of 1 ms per request (median of 3 runs), not 10 % of a loopback load. Narrowing the filter by resource
  context would drop pixel/image ad blocking: open in `docs/plan.md` "Open decisions for Max".
- The page script leaves nothing on `window` (no per-run mark: it would be a cross-site id). It runs once per
  document because `AddScriptToExecuteOnDocumentCreated` is its only way in; do not add a second run.
- Brave's `dist/resources.json` (checked 2026-12-05) holds 34 Brave-only resources (consent rejecters, YouTube
  fixes), not uBlock Origin's scriptlets (`set-constant` and the like): most uBO `+js(...)` rules find no resource.
- ureq with `native-tls-no-default` must be given `RootCerts::PlatformVerifier`: its default (WebPki) panics.
- One-off import (PR 4, spec 6.1): `--import-file <path>` with `--user-data-dir` only (else refused, exit 2), `--import-dry-run`.
  No app, no window: `import_run.rs` reads the file with `read_capped`, takes the profile's lock, deletes the file, checks
  it (`import_file.rs`), puts
  history and bookmarks in the store (`Write::ImportVisits`, `Bookmarks::import`) and cookies through
  `WebBackend::import_cookies` (a hidden view in a never-shown window), waits for the engine to end, writes
  `<profile>\import-report.json` (counts only) and exits. Never log or print a cookie value. e2e `import-file`.
- Pages as tabs (2026-12-12): Settings, History, Bookmarks and Downloads open as tabs (`fb-tabs/src/app_tabs.rs`, `AppPage` in
  `shell/mod.rs`), with no view: the Slint page draws in the page area while its tab is in front. Spec section 7.
- Theme (look P2): `fb-theme/src/look.rs` has `Palette::dark/light` and `Appearance` (Dark, OLED, Light, Cream, Noctua; Liquid glass is removed and a saved `glass` reads as Dark); `theme_glue.rs` saves it as `appearance` in `settings.json`, follows Windows (`ThemeChanged`) and calls `look::apply_theme` (all windows, DWM frames, a 150 ms cross-fade stepped in Rust) and `WebBackend::set_page_look`. Tooltips stay dark (`tip-*` tokens).
- Look P3 (2026-12-15): the new controls are in `ui/controls.slint` (toggle, button face, slider, segmented, floating-label field), the settings accordion in `ui/accordion.slint`, its search match in `settings_find.rs`; `look_demo.rs` draws them headless (`FB_LOOK_SHOT_DIR` keeps PNGs).
- Look P4 (2026-12-15, [docs/window-look.md](docs/window-look.md)): the setting `window_look` (Classic, Inset, Quiet Pro; `window_look.rs`, `fb_theme::look::WindowLook`) lays the window out (row across the window, pill, inset card, flat buttons); `layout_test.rs` checks the layout facts headless; the foot icon bar and row tint/card come with any look but Classic.
- Site permissions (look pick 16A, [docs/permissions.md](docs/permissions.md)): `WebEvent::Permission` and `answer_permission` on `WebBackend`, the saved answers in `browser.db`, `crates/fb/src/permissions.rs`, `ui/permission.slint`.
- Buttons and the sidebar's menu (2026-12-30): `toolbar.rs` (`Button`, `Tool::Sidebar`, `Tool::Manage`: a pick there keeps the menu open), a button hides by `Pins`; the sidebar's key (Ctrl+S) is the third settable key: `side_key_glue.rs`. e2e `sidebar-menu`.
- Ctrl+Tab switcher (look pick 9.15; the front tab changes only when Ctrl is let go, `Shell::ctrl_released`): `switcher_glue.rs` + `ui/switcher.slint` draw a bar of the walk (`TabModel::walk_view`) in a
  window of their own once Ctrl has been held 200 ms (`switcher_glue::SHOW_AFTER`); `thumbs.rs` keeps small page pictures (stills asked in `Shell::ask_thumb` when a tab is
  left, tokens from `THUMB_IDS`, decoded off-thread, memory only). Never shown under `--e2e`.
- Restore card after a crash (look pick window.p): `crash.rs` (`running.marker` in the profile, written at start, removed at
  a clean quit or log-off; not used under `--e2e`), `crash_glue.rs`, `ui/crash_card.slint`. After a bad end the start opens
  one blank tab with the card over it and saves nothing until Restore or Start fresh (copy to `session.crashed.json`).
- Tab switch slide (look G2, 9.14C): `tab_slide.rs` (plan, guards, the pop-up over the page area; setting `tab_switch_effect`, off by default since 2026-12-29: Max wants a switch to be instant). The old tab's mid-size picture (`thumbs.rs` `slide`, same address and navigation, at most 30 minutes old; only the 2 newest are raw pixels, the others PNG: `MID_PLAIN`) slides 25 % and fades in 150 ms; the new view does not move. Never under `--e2e`, reduced motion or an overlay; `take_switch` in `shell/switch.rs` says when it may.
- Setup (look M3): `ui/setup.slint` is a full-window overlay (no sidebar, no top row) with ONE theme picker (step 2); its ground is
  `newtab_art::setup_mesh`, drawn at 2 fps by `setup_glue.rs` (still under reduce motion, never under `--e2e`). Keys: Enter, Esc, arrows,
  Backspace. `Motion.slow` is for the pictures' tests only. Pictures: `m3_setup_pictures`, `m3_setup_transition_sheet` (`FB_LOOK_SHOT_DIR`).
- New tab editor and widgets (look N2, [docs/newtab-widgets.md](docs/newtab-widgets.md)): sandboxed iframes with no network of their own; `widget.fetch` goes through `ntp_fetch.rs` (https, public addresses only, checked at connect time). `tools/ntp/security.mjs` is the hostile widget check (by hand, headless Edge); `tools/ntp/test.mjs` runs under nextest.
- Diagnostics (`fb-win/src/diag.rs`): action timings, UI stall watchdog, panics, log rotation in `<profile>\logs\fb.log`;
  no addresses, titles or typed text in it. How to read it and measure tabs: [docs/logging.md](docs/logging.md).
- New tab made ahead (`shell/spare.rs`, as Firefox preloads): one hidden view per window with our own page
  (the person's new tab address is never loaded ahead), in `pages` and the ntp maps but in no tab list, so app pushes reach it. After
  its load it shows 300 ms far right of the window (the engine calls a view made hidden "visible"; only a show and a
  hide stop its page), Ctrl+T gives it a tab, the old page stays until it reports a frame. Made 1 s after the last new
  tab, replaced after an hour, none for 5 minutes after one fails. A change of widget storage drops every spare
  (`spares_stale`): it drew the old text and could save it back.
  Repeats double the wait before the next one (3 s up to 5 min). e2e `newtab-preload`; `newtab-time` (by name)
  measures, also against an older exe (`FB_NT_ADDRESS`: at the person's own address; `FB_NT_REST=1`: memory and CPU
  too). At the person's own address the spare is one blank view in the front window, sent nowhere until Ctrl+T (log
  word `made_ahead=yes-blank`); e2e `newtab-own-ahead`, and `FB_E2E_NO_AHEAD=1` runs any scenario without it.
- `crates/fb-web`: the engine behind the `WebBackend` trait (WebView2 host, fake backend, URL rules).
- Page icons: WebView2's `GetFavicon` is always 16 px, so `fb-web/src/favicon.rs` has the engine draw the icon's file at
  up to 64 px. Slint's software renderer scales images by nearest pixel: scale them yourself to the exact device size
  (`png_image::fit`) before they reach a `.slint` `Image`.
- `crates/fb-ext`: extension packages (manifest parse, CRX3 signature check and unpack, staged install, the
  `extensions.json` list, the store fetch). No engine. App side (PR 9): `crates/fb/src/extensions.rs` (the list
  against the engine, the page, buttons), `ext_worker.rs` (its thread), `ui/extensions.slint`. The first tab waits on
  `about:blank` until the saved extensions are in step with the engine. Results: `docs/extension-probe.md`.
- PR 11: the tools (`ToolRow`, `ui/bar.slint`) sit at the top row's right end by the window buttons. The sidebar slides
  (`crates/fb/src/side_slide.rs`, Flare's 240 ms curve, stepped per frame in the winit `RedrawRequested` hook plus a
  16 ms timer; the page's view follows each step; e2e `sidebar-at`/`sidebar-hold` hold it at an offset, state
  `sidebar.sliding`). Chrome Web Store installs are on in normal runs (Max's yes 2026-12-05; `--e2e` only with its own
  `--ext-store-endpoint` and `--ext-store-site`).
- PR 14: the store's own button installs (`store_page.rs` script in an isolated world via `fb_web::bridge`) through the
  install dialog (`ui/ext_dialog.slint`); names from `_locales` (`fb_ext::locales`), Chrome's warnings (`fb_ext::warnings`).
  Popups: no tooltip while one is open (a tooltip's still closes it). e2e `ext-store-button`.
- PR 17: the toolbar popup takes its page's size (`fb_web::sizer`: isolated-world measure, `WebEvent::ContentSize`,
  Chrome's 25..800 x 25..600 CSS px), waits out of sight at 800 x 600 CSS px (Bitwarden reads `innerHeight` at its start) until it settles, zooms out when the page area is too short,
  and gets a frame (`popup_frame.rs`, look in `fb_win::popup_look`; the view's rounded corners are `fb-web`'s,
  `WebBackend::set_view_corners`, rule 13). In the popup `chrome.tabs.getCurrent()` answers
  `undefined` (CDP `Page.addScriptToEvaluateOnNewDocument` before the first navigation; WebView2's
  `AddScriptToExecuteOnDocumentCreated` did not run in the extension's page in our checks). e2e `ext-popup-size` (`--store-id` for Bitwarden).
- An extension's own window (`chrome.windows.create`, Bitwarden's "Unlock account"): `Shell::ext_window` shows it as a popup at the
  page's top right. A web page's click looks the same to us, so its view is only ever GIVEN to the engine's request, never sent to
  the address. `chrome.windows.remove` ends the whole engine: `fb-web/src/ext_workers.rs` replaces it in each worker. e2e `ext-window*`.
- PR 13: Ctrl+L opens the centered address bar (`ui/omni.slint`, `Shell::open_omni`); a click on the toolbar field
  types inline. It is an overlay (still, view hidden), fades out over the still and goes live at `finish_omni`.
  `Motion.reduce` follows Windows' "Animation effects" (not under `--e2e`). The parked e2e window draws only on a
  `snapshot`, so the e2e takes shots until an animation ends.
- Downloads popup (2026-12-14, [docs/downloads-popup-and-import.md](docs/downloads-popup-and-import.md)): the toolbar button
  opens a card under it (`downloads_popup.rs`, `ui/downloads_popup.slint`: a window of its own shown as the centered bar's is);
  a download that starts or ends well shows it by itself for 4 s (the toast); Ctrl+J and the card's foot row open the full
  list tab. `Downloads::mark().done` is the button's check mark (a download ended well, nobody looked since); the card
  open or the list open clears it (`note_seen`). A click elsewhere is found by polling the mouse (not under `--e2e`). e2e
  `downloads-popup`; `FB_E2E_SHOT_DIR` saves the card's pictures.
- New tab page as a web page (look N1): `crates/fb/ntp/*` (HTML, CSS, JS, WebGL wallpapers) is embedded in the exe
  (`ntp_page.rs`), written to `<profile>\ntp\` and served at `https://newtab.fbapp.localhost/` by a WebView2 virtual host
  mapping (`WebBackend::map_site`). A blank tab opens it in its own view; the shell renames its address to `about:blank`
  (`Shell::alias_ntp`), so the address bar, history and session see a blank page. Slint's page is the fallback (load fails,
  or no `report_ready` 2 s after load). Bridge: DocBridge in an isolated world on the exact page URL, DOM-element bus
  (`#fb-tx`/`#fb-rx`), closed message list in `ntp_page::parse`, handled in `ntp_glue.rs`. Pure scripts have node tests
  (`tools/ntp`, run by `crates/fb/tests/ntp_js.rs`). `--e2e` keeps the Slint page unless `--e2e-web-ntp`. Widgets, security model and the checks: [docs/newtab-widgets.md](docs/newtab-widgets.md).
- Inline autofill (2026-12-20): the toolbar field and the centered bar share one rule, `Library::autofill` with
  `autofill.rs` (the rest of the best matching host after the typed text, selected; none after a deletion or a picked
  row); both fields also offer open tabs. e2e `address-autofill`, `address-autofill-light`.
- The centered bar opens on the recent pages and bookmarks (`Library::recent`, a `Read::History` with no text; e2e
- New tab QA (look N4): pictures `docs/newtab-gallery.html`; headless tools in `tools/ntp` (`serve.mjs` stand-in, `headless.mjs` shots,
  `perf.mjs` frame rate and idle CPU, `security.mjs` hostile widget; run by hand, never touch the real window). Every rAF loop and
  interval on the page must stop when the tab is hidden (`perf.mjs` checks 0); the page's own frame probe runs only on `?perf=1`.
- Settings > New tab on the web page: Customize (opens a tab in edit mode), Reset the page, Clear price history, Clear shopping list
  (`ntp_glue.rs` `ntp_settings_*`; pure parts on `WStore`). Any-public readers (price, feeds) use `ntp_fetch::check_url_in`: keep it strict.
  `omni-recents`). The sidebar's New tab row is inside the tab list, under the last tab (e2e `sidebar-newtab`).
- New tab fallback (2026-12-19): a late web page puts the Slint page over its own tab only (15 s after load, 30 s in all;
  `shell/ntp.rs`), and a late `report_ready` brings it back. Only two real load failures in a row turn the web page off,
  for 5 minutes. The Slint page's drawn background is one still frame: a drift redrew a 4K page in software.
- A tile's own icon ([docs/tiles.md](docs/tiles.md)): `icon_pack.rs` (the pack, search, `Face`), `icon_picker.rs` + `ui/tile_icons.slint` (the card).
  `pwsh -NoProfile -File tools/fetch-icons.ps1` before the first build; no logo goes into the repo. e2e `tiles-icon`.
- Right-click menus: every row has a line icon (native: `Glyphs` + `MenuGlyph` in `ui/menus.slint`, a new list row
  needs a glyph name; new tab page: `ICONS` in `ntp/app.js`). Tab menu row numbers are `MenuItem::of_index` (0..12).
  Mute is per tab for the run (`Shell::muted`, `WebBackend::set_muted`). The tile menu's ops are `tile_op` messages,
  obeyed only for a tile the page was given; Rename is kept in `settings.json` (`NewTabPrefs::names`). The engine's
  own page menu is not ours.
- New tab at a custom address (`start_page.rs`, `shell/start.rs`): the tab is `untouched` until clicked, Escape or
  sent somewhere. Read `untouched` wherever `about:blank` stands for "a blank tab". Only `start_waiting` (not
  `ntp_waiting`) holds the old page for it (`hold.rs`). A new blank tab is opened with `new_start_tab`. Its row says
  "New tab" while `PageState::new_tab` (cleared by `moves_to` and `go_to`), with the icon of `StartIcon`. e2e
  `newtab-url`, `newtab-url-fast` (opened and closed at key-repeat speed), `newtab-url-focus` (hidden desktop; flaky
  when the window's caption flashes there).
- PR 20: small windows. The row folds Forward, then Reload, and moves the tools into the sidebar's top on the smallest
  window; pages use `PageColumn.width`. e2e `layout-small` reads Slint's `LayoutFacts` (`layout` in the state).
- Tab row motion (look G1): `crates/fb/src/tab_motion.rs` is pure (time is an argument): a closing row is a ghost that keeps its
  slot and shrinks, an opening row's slot grows, neighbours slide aside, a release settles with the pointer's speed, a pin flies
  as a ghost along an arc and bumps. `Ctl::sync_tab_motion` feeds it and sets `TabRow.offset/unborn/bump`, `ghosts`, `tab-tail`;
  frames from the `RedrawRequested` hook plus a 16 ms timer. Off under `--e2e` and `Motion.reduce` (plain rows).
- Split view: the tree `fb-tabs/src/split.rs`, the drag's zones `drag_zone.rs` (the preview box is always the drop's own
  `joined` and `panes`, never a second geometry), `shell/split.rs`, `shell/drag.rs`, `drag_glue.rs` (the 16 ms timer
  reads the real mouse, never under `--e2e`; e2e `drag-start`, `drag-to`, `drag-drop`), `drag_overlay.rs` (preview and
  chip, layered click-through windows). e2e `split-*`, `drag-*`.
- Several windows (tab drag step 4): one `Shell` and `Ctl`; per window `WinState` (`shell/win.rs`) and `WinUi`
  (`win_ui.rs`), the selected one acts. `with_app` selects the window used last, `with_win` a given one; a loop over
  windows uses `each_window`/`Shell::windows` and selects back. Making and closing: `win_glue.rs`; moving a tab:
  `shell/windows.rs` (views leave a window before it goes). A new setting kept in `WinUi` must be re-read in
  `Ctl::prefs_changed`. e2e `focus-window`, `window-*`.
- Tab drag between windows (step 5): the carry stays in its own window's state; `Shell::drag_across` puts an
  `Incoming` preview in the window under the pointer (`drag_glue::window_under`; the e2e names it with `window` on
  `drag-to`), and `Shell::land` moves the tab there (`UiAct::MoveAcross`, run a turn later).
- Link popup (Glance, 2026-12-21): Alt+click, the page menu's "Open link in popup", and a pinned tab's click on a
  link to another site open a live view over a dimmed still (`shell/glance.rs`, `ui/glance.slint`,
  `fb-web/src/glance.rs`). It is no tab until "Open as tab" or "Open in split" (same view, no reload). The click is
  seen by a script in the page's own world (`window.open` with our window name), so a page can ask for a popup itself
  after a click. The pinned rule's window name counts only for a pinned tab's view, and a pinned tab's sign-in link (by
  host, path or query) stays in the tab. e2e `glance`, `glance-light`, `glance-pinned` (the menu item is not driven).
  The same page script asks for the tab of a Ctrl+click or middle click, which opens behind (`NAME_BEHIND`,
  `Shell::new_tab_behind`): the engine's request does not say how a link was clicked. e2e `links-behind`.
  A link that is a file: `Shell::empty_tab_downloads` closes its empty tab, the view stays in `glance_lingering` until
  the download ends. e2e `downloads-new-tab`.
- `crates/fb-guard` (PR 22): the one capped read (`read_capped`) and Windows device-name check (`is_device_name`)
  for untrusted input; use them, never a new copy. Rule 34's blocking-call scan is `tools/rules/sync_calls.rs`, pulled
  into a crate's `tests/sync_calls.rs` with `#[path]`. Split plan: `docs/arch-split-plan.md` (`main.rs` and `shell/` done; `url.rs`
  waits for Max).
- New tab page (look picks 10.3E, 10.7A, 2026-12-15): a blank tab (`about:blank`, not held, not opened by a page) keeps its view
  HIDDEN and the window draws `ui/newtab.slint` in the page area (`ShellView.newtab`, `Shell::newtab_covers`; every show goes
  through `set_shown`, which turns it into a hide; the view comes back through the reveal when the tab leaves the blank page).
  Tiles = `Read::Visited` (most visited, one per host, `Library::tiles`); a click is `Shell::open_tile` (`from_records`).
  Background (Plain, Soft, Picture, Theme) is `settings.json` `new_tab` (`newtab_prefs.rs`, only a word). The picture is a copy
  (`newtab_picture.rs`: capped read, PNG/JPEG by signature, pixel cap, shrunk, kept as `<profile>\newtab\wallpaper.png`) chosen
  with `fb_win::file_dialog` on a thread; `newtab_glue.rs` is the window's side. Under `--e2e` the dialog never opens.
  More (f2): eight backgrounds (Plain, Soft, Picture, Theme, Aurora, Stars, Waves, Dots); the four drawn ones are Rust pixels
  (`newtab_art.rs`: pure `render(kind, w, h, step, palette)`, a thread makes the frame at the exact device size, a step every 500 ms
  only while the page shows, a drawn one is chosen, Static is off, `Motion.reduce` is off and not `--e2e`; one still frame
  otherwise). The settings' swatch grid and mini window (`WallpaperPicker`) show `Wallpaper` layers with thumbs made on a thread.
  `new_tab` also holds `still`, `tiles` (4, 8, 12), `hidden` hosts (cap 100) and `added` sites (cap 12, `normalize_url`): read with
  checks. A tile's x hides a host (an added site is removed); one TouchArea per tile reads the x from the click's place.
- `tools/import-browser` (PR 5): reads Zen and Chrome profiles from copies and writes the `--import-file` JSON ([README](tools/import-browser/README.md)); counts mode first, Chrome v20 (app-bound) cookies are counted and never copied, no value is ever printed. Not in the app or installer.
- Chat beside the page (chat steps 2 to 5, on by default, off under `--e2e`, [docs/chat-plan.md](docs/chat-plan.md)): `chat_glue.rs`, `chat_page.rs`,
  `shell/chat.rs`, `crates/fb/chat/*`; its view is a `Slot::panel` in an engine profile of its own (`fb-web/src/panel.rs`): no
  extension, no navigation, no new window. `node tools/chat/shots.mjs <folder>` draws it in each theme. e2e `chat-*`.
  Several chats: `chat_list.rs` (one chat, rows, delete, 30 days), `chat_store.rs` (files outside the tool's folder; the only
  maker of the path for `claude purge`, which deletes all below what it is given). A page's word names its chat: act on that id.
  The quick bar, the cards and the localhost button use it through `chat_quick.rs`: a chat's `Key` stands where a terminal
  tab's id does (cards, send dot, `FB_TERM_ID`); ask `is_chat` before a card's `from` or `to` is taken for a tab.
  Two tools (step 5): `chat_tools.rs` finds, starts and lists them; a switch in the middle of a chat is `chat_leave_tool`, and the
  new tool gets a copy (`fb-agents/src/handoff.rs`). A tool is added there and as a `Talk`. e2e `chat-codex`.
  Voice (docs/chat-plan.md "Voice"): read aloud by Sonara, else Windows (`chat_voice.rs`); dictation `chat_mic.rs` over
  `crates/fb-dictation` (`tools/fetch-speech.ps1` before the first build). `%LOCALAPPDATA%\FlareDictation\models` may be READ for the
  model (Max, 2026-12-28), nothing else of Flare's. Never the real microphone or Sonara under `--e2e`. e2e `chat-voice`, `chat-mic`.
- `crates/fb-agents` (chat step 1, [docs/chat-plan.md](docs/chat-plan.md)): AI tools with no terminal. `event.rs` (the same for every
  tool), `chat.rs` (the chat as drawn), `claude.rs` (Claude Code's JSON lines, pure), `run.rs` (the process; `adopt` must put it
  in the job and resume it). No app name and no `fb-*` crate in it: Flare may take it over. After a Claude Code
  update, by hand: `cargo run -p fb-agents --example real -- <claude.exe> <empty folder>`. Never commit a raw recording: it
  lists the person's skills and folders.
- `crates/fb-win`: Windows glue (names, paths, job object, single instance, window parking, resize edges).
- Site card and clear browsing data ([docs/site-card.md](docs/site-card.md)): `shell/site.rs`, `fb-web/src/site.rs` (what a
  site is). `DeleteCookie` is late: read again before saying a cookie stayed. e2e `site-card`, `site-forget`, `clear-data`.
- Localhost tools ([docs/localhost.md](docs/localhost.md)): `local_page.rs` (pure), `shell/local.rs`, `local_glue.rs`,
  `local_probe.rs`, `fb-web/src/page_watch.rs`. The DevTools Runtime domain of a page has two users: turn it on or off
  only through `fb-web/src/runtime_use.rs`, never off and on for one document (its first errors come twice). Off under
  `--e2e` but for `--e2e-local-tools`. e2e `local-chip`, `local-wait`, `local-errors`, `local-bridge`, `local-send`, `local-sleep`.
- Site permissions ([docs/permissions.md](docs/permissions.md)): a drawer asks; after that an icon per kind in the
  address field (`ui/bar.slint` `PermIcon`, menu Allow / Block / Ask next time in `shell/perms.rs`), no note at the
  sidebar's foot (Max, 2026-12-21). e2e `permission-icon`.
- `crates/fb-theme`: theme tokens (copied from Flare). `look.rs` is the chrome `Palette` (dark today): every colour in `ui/*.slint` is a `Theme` token, set only through `crates/fb/src/look.rs` (`apply_theme`, `join` for popup windows); no literal colours in `.slint`.
- The link popup's motion (issue 131): Windows moves the card, not our drawing (`glance_fade.rs`, a layered window: a
  see-through card over a 4K page took 20 to 26 ms a frame). In: a plain card grows 200 ms, then the view shows
  (`Shell::glance_arrived`). Out: one `PrintWindow` picture of the card fades 160 ms. It starts only when the still's
  cover is down (`Ctl::glance_begins`), and only after a `sync` told the window of the popup. The still behind is always
  blurred. The cost per frame at 4K: unit test `frame_cost`.
- A picture of a live page (`CapturePreview`, `Page.captureScreenshot`) makes a video on it blink for one to five frames, on a
  real screen only (issue 133, recorded 2026-12-22). So `refresh_front_thumb` first asks the page (`VIDEO_ON_SHOW`), and a new
  repeated capture must ask `Shell::video_on_show` too. e2e `page-video`.
- Full screen (`page_full.rs`, issue 132): `Shell::page_full` says which page (tab or link popup), `Ctl::sync_page_full`
  is the only caller of `set_fullscreen` (never under `--e2e`), `page-full` in `app.slint` hides all but the page; the
  banner is a layered window, never a page script. The change happens behind black (`fb_win::shroud`, from Prism X: a topmost
  window over the monitor on its own thread, lifts by itself after 3 s; never under `--e2e`). A real Escape is the engine's; the DevTools one does not count. The
  engine grants full screen to a parked page only after CDP `Page.bringToFront`. e2e `page-full`, `page-full-esc` (hidden desktop).
  On the way out the page takes the keys back only when `Shell::page_keys_after_full` says so (e2e `page-full-keys`, hidden desktop).
- Back from another window (`fb_win::keys_home`): Windows gives the keys to the main window itself; the child that had them
  (a page, the chat) gets them again. Not for the window's own bars. e2e `window-back-keys` (hidden desktop).
- F11 (`shell/zoom.rs`, `WinState::browser_full`): `Shell::bars_hidden` (F11 or a page in full screen) decides the window's
  mode and `bars-hidden` in `app.slint`; `page-full` still means a page's own. While it is on, `UiAct::FocusAddress` opens
  the centered bar. The mouse leaves by the banner the top edge brings (`full_edge_tick`; the only banner that takes
  clicks), and the banner says what the hidden bars would show (`Shell::said`). e2e `full-browser`, `full-new-tab` (hidden desktop).
- A page's ground: a web page with no background of its own lies on white (`PageLook::ground_of`, set as its document comes);
  the look's ground is for our own pages and a view with no page yet. e2e `page-ground`.
- Page zoom: `site_zoom.rs` (the list, pure), `shell/zoom.rs`, `fb-web/src/page_zoom.rs`. The engine asks the zoom rule
  (`WebBackend::set_zoom_rule`) inside its own commit callback; a queued event would be too late. A change within 300 ms of
  a commit is the engine's own memory and is put back; a later one is the wheel or a key (`WebEvent::Zoom`), never sent
  back to its page. The zoom keys go to the page first and the engine zooms; its Ctrl+0 goes to the last `SetZoomFactor`
  value (measured), so the app takes that key while the page is zoomed (`note_zoom_key`). Set at
  `NavigationStarting` instead, a page's first script still saw the old one (measured), and the old page would move. A
  DevTools `mouseWheel` with Ctrl does not zoom: use `os-wheel`. e2e `zoom-site`, `zoom-keys` (hidden desktop).
- App icon (settled by Max 2026-12-07): `assets/icon/flare-browser-*.svg` (colour, black-on-white, white-on-black).
  `python tools/make-icon.py` turns the colour one into `build/icon.ico` (committed) and the README picture; `build.rs`
  embeds it as icon resource 1 and `fb_win::window_icon::set` puts it on each window (and again on a DPI change).
- Terminal (PR 8): `crates/fb-term` (emulator on alacritty_terminal, pty over the bundled ConPTY, links, paths),
  `crates/fb-render` (CPU cell painter), `crates/fb-shells` (shell detection and the shell's
  environment), all copied from Flare with the agent, remote and macOS parts cut. App side: `crates/fb/src/term.rs` (tabs,
  keys, painter frames), `term_glue.rs` (Ctrl+`, dock, detached window, splitter), `dock.rs` (the layout maths),
  `ui/term.slint`. Nothing starts before the first Ctrl+`. The dock is saved in `<profile>\settings.json`.
- Private windows ([docs/private-windows.md](docs/private-windows.md)): a private tab's id starts with `p`
  (`fb_win::private::is_private`). Anything new that is saved, or that reads a page for a tool, must ask it first. e2e
  `private-*`; `private-leaves-nothing` searches the whole profile.
- Quick message (PR 36, [docs/quick-message.md](docs/quick-message.md)): Ctrl+Space bar `ui/quick.slint` +
  `quick_glue.rs`, in its own window over the live page `quick_window.rs` (gates in `quick_send.rs`, sends via `Panel::send_text`; a tab is live only while the helper MCP
  server that sent `session` from it runs, never on bracketed paste alone); the send dot after Enter `quick_dot.rs` (drawn
  in Rust, its own pointer-through window); corner card `card_glue.rs`, `ui/card.slint`;
  `show_card` and the hooks in `helper.rs`. A hidden panel writes the e2e state through `Panel::state_key`. e2e
  `quick-bar`, `quick-send` (a Node stand-in for the AI tool), `quick-card`, `quick-card-click` (no close button, no time:
  a click on it or the main window; links open in the front tab, `card_body.rs`). Its key is settable (`quick_prefs.rs`,
  `quick_key_glue.rs`) and registered with Windows only while the window is in front and the terminal does not have
  the keys (`fb_win::front_key`; `changed term-focused` in `app.slint` re-syncs it; never under `--e2e`); e2e
  `settings-quick-key`, `quick-page-keys` (hidden desktop). Its unit test registers Ctrl+Alt+Shift+F24 on a
  message-only window, never Ctrl+Space (a hot key is session-wide). One model list of the tools found on PATH, no settings (quick-message.md 2.7):
  `quick_agent.rs` (pure), `quick_picker.rs`; hookless agents are live while the process `Panel::watch_agents` found for them runs
  and get texts only once settled (`term::AGENT_SETTLE`, `quick_send::START_PROMPTS`); a restart keeps the old tab until
  the new agent took the text (`quick_glue::Restart`); never hold an emulator lock across a second `emu()`; under
  `--e2e` only stand-ins start (`quick-agent-cmd`, `term-start`) and no model list is read; e2e `quick-pick`.
  Its glow is drawn in Rust under the snapshot (`quick_glow.rs`, page colour `quick_tone.rs`, e2e `quick-glow`, `quick-flicker`: never a clipped or scaled capture, it flashes the page; `quick-tone-cost`). With
  HDR on, DWM blends layered windows in linear light: translucent pixels look stronger on dark pages (`fb_win::advanced_color`, 2.2).
- Chat step 7 ([docs/chat-plan.md](docs/chat-plan.md), "Step 7 as built"): "/" menu `chat_offers.rs`, pictures and files `chat_files.rs`,
  cards `chat_cards.rs` + `shell/pics.rs`. The tool can change its own folder, also into a link: write there only under `Held`, and keep
  what the app reads again in `chat_store::own`. A card's picture is never requested, only read from an open page. e2e `chat-attach`.
- An agent works in a tab of its own ([docs/chat-plan.md](docs/chat-plan.md), "After step 5"): `agent_work.rs` (who, pure), `helper_host.rs`
  (`helper_tab`: every tool asks it, never `active()`), `shell/agent.rs`, `WebBackend::set_working`. Nothing an agent does moves the
  person's view or keys. e2e `agent-tabs`, `agent-tab-keys`.
- Agent list and card queue (docs/quick-message.md 2.8): one `agents.rs` `Session` per terminal tab, keyed by its id
  (`FB_TERM_ID`, `Ctl::sender_tab`); every delayed write to a terminal names its tab. `agents_glue.rs` (sidebar rows,
  click), `card_queue.rs`. The typed-answer guess is for the list only, never for the send gate; no task text in logs.
- Now playing card and floating video ([docs/now-playing.md](docs/now-playing.md)): `shell/media.rs`, `media_script.rs`,
  `NowPlayingCard` in `ui/sidebar.slint`, Alt+V. The engine's small window is on top of everything: a video really floats
  under `--e2e` only on the hidden desktop (`Shell::set_float_real`). Never float one through `run.cdp` elsewhere.
- ConPTY: `pwsh -NoProfile -File tools/fetch-conpty.ps1` before the first build (CI does it too); `crates/fb/build.rs`
  copies `conpty.dll` and `OpenConsole.exe` next to the exe, and `fb-term` checks their SHA-256 again at load.
- A new view's first address waits for its empty first document (`FirstAddress` in `fb-web/src/host.rs`, PR 207): sent
  sooner, the engine drops that page from Back. e2e `first-page-back`. A test script run with a user gesture hides the bug.
- Tab sleeping (PR 10, spec 10.1): `fb-tabs/src/sleep.rs` is the policy (idle clocks, never-sleep guards), driven from
  `Shell::tick`. Level 1 = `WebBackend::suspend` (TrySuspend), level 2 = the view closed, the tab joins `asleep` (the
  restored tabs' wake path). Scroll is read by a shell script (ids from `OWN_SCRIPTS`, never in the e2e's answers) and put
  back after the woken page's first good load. Hidden pages get `MemoryUsageTargetLevel` Low in the host. Times and
  `pinned_awake` come from `settings.json`'s `sleep` object (`sleep_settings.rs`); keep awake is saved per tab (`awake`).
- Engine switches (`AdditionalBrowserArguments`): only the list in `fb-web/src/switches.rs`. E2E-only flags
  `--sleep-after-ms`, `--discard-after-ms`, `--engine-switch-off <name>`, `--ram-baseline` (stock WebView2).
- `tools/e2e`: `fb-e2e`, the headless end-to-end runner with its own tiny HTTP server.
- Setup program, default browser, backups ([docs/installer.md](docs/installer.md)): `installer/FlareBrowser.iss` alone
  writes the registry; the app only reads it (`default_browser.rs`). A new `Write` that deletes goes in
  `fb-store/src/forget.rs` (`to_value`, `from_value`, `forget_in`): each copy owes it in `backups\owed.json` until done. The C runtime is static (`.cargo/config.toml`). e2e `default-browser-row`, `open-url-handoff`, `backup-*`.
- Rooms ([docs/rooms.md](docs/rooms.md)): `Shell::tabs()` is the room in front only; code about every tab uses `all_tabs`,
  `all_ids` or `get_any`. `session.json` is version 3 only while a window has rooms. e2e `rooms*`.
- Tiles ([docs/tiles.md](docs/tiles.md)): a tile is a tab (`PageTab::tile`, always first and pinned) with a home in `Shell::tiles`
  (`shell/tiles.rs`). The grid is `ui/tiles.slint` + `tiles_glue.rs`; the list's rows start after `win.tiles.shown` tabs, so a
  row number from the window goes through `Ctl::tab_at_row` and a list top through `Ctl::list_top`. e2e `tiles*`.
- `tools/ram`: `fb-ram`, the RAM tool (private working set of the job's processes, `fb_win::mem`). Run by hand before a
  merge that touches the engine, tabs or terminal: `fb-ram --exe target/release/FlareBrowser.exe --runs 3 --out <tmp>`,
  then copy the table into `docs/ram.md`. CI runs `--quick` only. Results: [docs/ram.md](docs/ram.md).

- Settings look (2026-12-21, "calm cards"): `Card`, `GroupTitle` and `MoreRow` in `ui/page.slint`; a short title, at
  most one short line. Every setting always shows: no "More options" fold (Max, 2026-12-31); only the licence text is
  folded (`credits-open` in `shield.slint`). The search matches `SettingsKeys` only, not the text on screen: a new or renamed
  row puts its words there. A note or error is never folded away. Pictures: `h3_settings_pictures` with
  `FB_LOOK_SHOT_DIR`.

## Build rules (from docs/plan.md, every PR)
1. Own target folder: `export CARGO_TARGET_DIR=<repo>/target` (`<repo>` is the main checkout's absolute
   path, not a worktree's: one shared target) in every shell before cargo (the session may point it at Flare's). Never pass `--target-dir`.
2. One cargo build at a time, in any worktree.
3. Tests are headless. `--e2e` parks the window at (-32000, -32000), unfocusable, shown without activation.
4. Kill test processes by PID or job only, never by image name: Flare and its `msedgewebview2.exe` run on this PC.
5. Never touch Flare's data folders (its own folders under `%APPDATA%` and `%LOCALAPPDATA%`). Every run uses a
   throwaway `--user-data-dir`.
6. The Flare repo is read-only: copy out of it, never edit, build or run there.
7. Ad-block filter lists are fetched at run time; tests use small fixture lists (consts in `tools/e2e/src/server.rs`).
8. ConPTY binaries are fetched by script and hash-checked, never committed.
9. Every dependency is pinned with `=` in `[workspace.dependencies]`. Rust 1.99 from `rust-toolchain.toml`.
10. No em-dashes anywhere (`tools/check-no-emdash.sh`).
11. Gates before a PR is ready, the same as CI:
    `bash tools/check-no-emdash.sh`, `bash tools/check-identity.sh`, `cargo fmt --all --check`,
    `cargo clippy --workspace --all-targets -- -D warnings`,
    `cargo nextest run --workspace --no-tests=pass --no-fail-fast`, `cargo deny check`, then the e2e suite.
12. Identity: no Flare name (its mutex, pipe, AUMID, env prefix or data folders) in the tree; see
    `tools/check-identity.sh`. Our names live in `crates/fb-win/src/names.rs`.
13. The engine is used only through `WebBackend` outside `fb-web`.

## Commands
- Build: `cargo build --release -p fb`
- E2E: `cargo run -p fb-e2e --release -- --exe target/release/FlareBrowser.exe [filters]` (`--list`, `--keep`)
- A real extension, by hand only: `--real-ext <crx, zip or folder> ext-real` (fetched into a scratch folder,
  never committed, never in CI). Results: [docs/extension-probe.md](docs/extension-probe.md).
- Real focus, headless: `pwsh -NoProfile -File tools/e2e/hidden.ps1 <fb-e2e.exe> --exe <FlareBrowser.exe> [args]` runs
  the runner on a hidden Windows desktop, where `Needs::HiddenDesktop` scenarios (`ext-popup-focus`) run with
  `--e2e-focus`. Upgrade checks: `--old-exe <older FlareBrowser.exe>`; a store extension: `--store-id <id>` (network).
- The e2e hook is the folder `<profile>\e2e\`: the app writes `state.json`, the runner creates `quit`,
  `script.json` (one script to run in the page or the popup view) and `cmd.json` (one key or click, run through
  the same handler as the person's; never system input). `keys`, `type-here`, `press`, `click-suggestion` and `click-page`
  go further: Slint key and pointer events through `Window::dispatch_event`, so the `.slint` bindings run too.

## Git
- Code goes on a branch and a PR, never on main. Never merge without Max's yes.
