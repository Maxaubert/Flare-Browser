# Flare Browser v1 plan: the PR stack

Date: 2026-12-04. The design is in [spec.md](spec.md).

Thirty-two PRs (PR 11, PR 12 and PR 13 added 2026-12-05 at Max's request, PR 14 to PR 21 on 2026-12-06, PR 22 to PR 30 on 2026-12-07, PR 31 to PR 33 on 2026-12-08; PR 26 was dropped on 2026-12-07). Each one is a branch stacked on the one before it.
Each one leaves an app that builds, runs and passes headless tests.

## How the stack works

- PR 1 branches from `main`. PR N branches from PR N-1's branch, and its PR base is that branch.
- Code never goes to `main` directly. Docs may.
- A PR merges only after Max says yes to that PR. A yes covers one PR.
- PRs merge in order. After a merge, the next PR is retargeted to `main`.
- A fix for an earlier PR goes on that PR's branch. Then the later branches are rebased onto it, in order.
- PR 2 is a gate. If its probe fails, the stack stops there and the engine choice is revisited (spec section 2.2).
- UI in PRs 3 to 9 is a plain skeleton in the copied Flare style. Visual design comes later, through mockups that Max picks from.

## Build rules for every PR

1. **Own target folder.** `CARGO_TARGET_DIR=<repo>/target`, with `<repo>` the main checkout's absolute path (not a worktree's), so every copy shares one target folder. Check that the variable is set before each build. Never use Flare's target folder. Never pass `--target-dir`.
2. **One build at a time.** No parallel cargo builds, in any worktree.
3. **Tests are headless.** No test may show a window on Max's screen, take focus or flash the taskbar. The app's `--e2e` mode parks the window off-screen at (-32000, -32000), makes it unfocusable and shows it without activation.
4. **Kill test processes by PID only, never by name.** Flare and its browser processes are running on the same PC, and WebView2 children of both apps are called `msedgewebview2.exe`. Tests put the app in a kill-on-close Job Object and reap by job and PID.
5. **Never touch Flare's data.** No reads or writes in `%APPDATA%\Flare` or `%LOCALAPPDATA%\Flare`. Every test run uses a throwaway `--user-data-dir`.
6. **The Flare repo is read-only.** Copy files out of it. Do not edit, build or run anything in it.
7. **Ad-block filter lists are fetched at run time.** They are never committed and never bundled. Tests use small fixture lists that we write.
8. **ConPTY binaries are fetched by script and hash-checked.** They are not committed.
9. **Every dependency is pinned with `=`.** Rust 1.99 from `rust-toolchain.toml`.
10. **No em-dashes** in code, comments or docs. CI checks it.
11. **Gates before a PR is ready**, the same as CI: no-emdash script, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace --no-tests=pass --no-fail-fast`, `cargo deny check`, then the e2e suite against the release exe.
12. **Identity check.** A script fails the build if a Flare name is left in the tree (`Flare.Single`, `Flare.Handoff`, `com.flare.terminal`, `FLARE_`, `\Flare\`).
13. **The engine is used only through `WebBackend`** outside `fb-web`. Unit tests use the fake backend.

Build command: `cargo build --release -p fb`.
E2E command: `cargo run -p fb-e2e --release -- --exe <target>\release\FlareBrowser.exe [filters]`.

## The PRs

| # | Branch | Scope |
|---|---|---|
| 1 | `feat/scaffold` | Workspace, copied and renamed crates, one window with one WebView2 tab, e2e harness, CI. |
| 2 | `feat/extension-probe` | Gate: headless proof that MV3 extensions run in our WebView2 embedding. |
| 3 | `feat/tabs-nav` | Vertical tab sidebar, address bar, back, forward, reload, keys. |
| 4 | `feat/session` | Session restore, window state, lazy tab load, single-instance URL hand-off. |
| 5 | `feat/store` | SQLite store, history, bookmarks, address suggestions. |
| 6 | `feat/downloads-find` | Downloads list and find in page. |
| 7 | `feat/adblock` | Built-in ad and tracker blocking with adblock-rust. |
| 8 | `feat/terminal-dock` | Terminal panel, dock right, bottom, left, or detached. |
| 9 | `feat/extensions` | Extension install, extensions page, action buttons, popups. |
| 10 | `feat/tab-sleep-ram` | Tab sleeping, RAM tool, measured numbers. |
| 11 | `feat/toolbar-store-anim` | Tools at the top row's right end, the sidebar's slide, Chrome Web Store installs on. |
| 12 | `feat/page-design` | The pages' design: history, downloads, shield, extensions, the sidebar's bookmarks. |
| 13 | `feat/centered-urlbar` | Ctrl+L opens a centered address bar over the dimmed page, with "Switch to tab". |
| 14 | `fix/store-button-and-popups` | The store's own button installs through a Chrome-like dialog; no flash on Get extensions; popups stay open. |
| 15 | `fix/omni-position-flash` | The centered bar's top at 35 %; no flash when the bar first opens. |
| 16 | `fix/popup-and-pages-nav` | The internal pages act as pages of the tab; the toolbar popup's window above the page's. |
| 17 | `fix/popup-size-look` | The toolbar popup sized from its page as in Chrome, anchored under its button, with a frame. |
| 18 | `feat/browser-helper-term` | Claude in the terminal panel as a browsing helper; xterm mouse reporting; a close button in the panel header. |
| 19 | `fix/audit-bugs-core` | Audit bugs (issue #19): apps opened or started from a terminal outlive the app; the resize band; history, terminal, find, settings, launch and window fixes. |
| 20 | `fix/audit-ui-layout` | Audit layout bugs (issue #19): the window's parts fit small, portrait and short windows. |
| 21 | `chore/audit-cleanup` | Audit gaps, bloat and dead code (issues #20, #21, #22): Slint attribution, third-party notices, dependabot, dead code out. |
| 22 | `refactor/audit-smell` | Audit code smells (issue #23): shared helpers for copied code, macOS leftovers out, safe extractions; a split plan for issue #24. |
| 23 | `fix/tooltip-no-grey` | Tooltips in a window of their own, so the page never goes grey under one; a late still is waited for, not given up on. |
| 24 | `feat/helper-acts` | Claude in the terminal acts in pages (snapshot, click, type, press, scroll, wait, navigate, tabs), with a settings page switch. |
| 25 | `feat/helper-visible` | Browsing requests are done now, no skills unless asked; Max's glow around the page for Claude's whole turn, growing while an action runs; Claude's pointer with a label. |
| 26 | `feat/term-overlay` | Dropped (Max, 2026-12-07: no Overlay option; the docked terminal always shrinks the page). Closed as GitHub #34, not built on. |
| 27 | `fix/glow-pointer-caret` | The glow a fade with no opaque bar; Claude's pointer three times bigger; a hidden system caret in the terminal so magnifiers follow typing. |
| 28 | `feat/settings-cog` | A settings page with sections (General, Terminal, Extensions, Ad blocking) behind one cog in the title bar; the terminal's key remappable; new terminal tabs can start Claude, Codex or a command; one dock button with a list (Right, Bottom, Left, Detached) in place of the four chips. |
| 29 | `fix/glow-match-ref` | The glow drawn as Max's CSS draws it (checked against Chromium), then twice as big, three times the growth, stronger, still a fade with no solid bar. |
| 30 | `feat/pins-ai-ready` | The pointer's label at the tooltip's size; toolbar buttons unpinned and pinned back by a right click or the settings page's Toolbar section; no "Claude" in the settings words; Antigravity (`agy`) as a start choice; the AI's terminal tab started in the background at launch, with a loading cover on new tabs. |
| 31 | `fix/audit2-bugs` | The bug findings of the 2026-12-07 audit (issue #38): `exit` closes its terminal tab, find follows the tab in front, three lines a wheel notch; an unkeyed extension keeps its id and saved data across versions; menus, suggestions and the settings list fit small windows; failures of the store and of a gone download file are shown; smaller fixes. |
| 32 | `chore/audit2-cleanup` | The personal, gaps, bloat and dead findings of the 2026-12-07 audit (issues #39 to #42): dead code out or gated to tests, fb-render's font fallback on skrifa (ttf-parser out of fb-render), no home folder path in docs or tests, the README's features as built. |
| 33 | `refactor/audit2-smell` | The smell and arch findings of the 2026-12-07 audit (issues #43 and #44): shared helpers for the copied code (overlay windows and DIBs, the SID string, the glyph image loop, the bookmark row, the Slint row index, the test process helpers, the element ref rule), safe extractions in the helper's `Job::step`, the helper's state out of the terminal UI, and an updated split plan for `main.rs`, `shell.rs` and `Ctl`. |
| 37 | `feat/glow-first-action` | The glow starts at the first browser action of a turn: each turn starts dark at the prompt, the first browser tool call brings the glow in, it stays until the turn ends, and the next turn is dark again. |

The order differs from the first idea in two ways.
The extension probe moved up to PR 2, because its result can change the engine.
The full extension UI stays late, because it needs the address bar and the popup pattern.

### PR 1: `feat/scaffold`

Scope:
- Cargo workspace with `rust-toolchain.toml`, `rustfmt.toml`, `deny.toml`, pinned `[workspace.dependencies]`.
- Copy and rename: `fb-theme` (whole), `fb-win` (selected files, `names.rs` first), `fb-web` (`backend.rs`, `fake.rs`, `walls.rs`, `popups.rs`, the WebView2 `host.rs`, URL helpers and `PhysRect` from `flare-surfaces/src/web.rs`). Cut the links to `flare-mods`, `flare-settings`, `flare-ctl`.
- `fb` app crate: a Slint window with a custom title bar and one page area. One WebView2 tab loads the URL from the command line, or a start page.
- All identity names from spec section 5. `--user-data-dir` flag. Single-instance mutex.
- Job Object with kill-on-close for all children.
- `--e2e` mode and the `fb-e2e` runner in `tools/e2e`, with a tiny local HTTP server for test pages.
- `build.rs`: Slint compile, exe resource, 8 MiB stack.
- CI (`.github/workflows/ci.yml`, windows-latest): the gates from build rule 11, plus the identity check. Actions pinned by SHA.
- Repo `CLAUDE.md` with the build rules, and a README fix (CEF to WebView2).

Files and crates: `Cargo.toml`, `crates/fb`, `crates/fb-theme`, `crates/fb-win`, `crates/fb-web`, `tools/e2e`, `tools/check-no-emdash.sh`, `tools/check-identity.sh`, `.github/workflows/ci.yml`.

Tests:
- The copied unit tests of `fb-theme`, `fb-win` and `fb-web` pass.
- Unit test: no name in `names.rs` equals a Flare name.
- E2E `boot`: start with a throwaway profile, load a local page, read its title through the e2e hook, quit.
- E2E `reap`: after quit, no process from the job is alive.

Acceptance checks:
- `cargo build --release -p fb` works from a clean clone.
- The exe opens a local page headless and the title matches.
- A normal Flare keeps running during the whole test run, and its data folders are unchanged (compare timestamps before and after).
- The profile folder holds `WebView2\` and `logs\` and nothing lands outside it.
- CI is green.

### PR 2: `feat/extension-probe` (gate)

Scope:
- Turn on `AreBrowserExtensionsEnabled` in the environment options.
- A hidden flag, `--load-extension <folder>`, that calls `AddBrowserExtension`.
- A test extension in `tools/e2e/fixtures/ext-probe/`, written by us, MV3: a service worker, a content script that marks the page, a popup page, and calls to `chrome.storage`, `chrome.tabs.query`, `chrome.runtime.sendMessage` and `chrome.action.setBadgeText`.
- The popup page is loaded from `chrome-extension://<id>/popup.html` in a second small WebView2 view.
- A CRX unpack function with unit tests (CRX3 header, zip body). No network.
- A short report, `docs/extension-probe.md`: what works, what does not, with the WebView2 runtime version.

Files and crates: `crates/fb-web` (extension calls on the backend trait), `crates/fb-ext` (new: manifest parse, CRX unpack), `tools/e2e`.

Tests:
- E2E `ext-content-script`: the page mark appears.
- E2E `ext-service-worker`: a message from the page gets an answer from the worker.
- E2E `ext-popup`: the popup view loads and can read `chrome.storage`.
- E2E `ext-tabs-api`: record what `chrome.tabs.query` returns. This one reports, it does not fail the gate.
- Unit tests for manifest parse and CRX unpack, including bad input.

Acceptance checks:
- The first three e2e tests pass. If one fails, stop the stack and write the result into the report. The next step is then a CEF Chrome style probe, not PR 3.
- One real MV3 extension, loaded unpacked by hand in a headless run, is checked and noted in the report. Its files are not committed.
- The report lists every `chrome.*` call tried and its result.

### PR 3: `feat/tabs-nav`

Scope:
- Copy `fb-tabs` pure logic: tab model (adapted to page tabs), sidebar rows and state, drag and drop, MRU, keymap, close flow.
- Copy `sidebar.slint`, the `WebBar` part of `panel.slint`, `menus.slint`, `tip.slint`, `glyphs.slint`, `scrollbar.slint`.
- Many tabs: one WebView2 controller per tab, only the active one is visible, bounds follow the layout.
- Sidebar: favicon, title, close, new tab, reorder by drag, pin, collapse to icons.
- Address bar: URL or search, back, forward, reload and stop, loading state, secure state.
- Keys from spec section 7 (without the ones that need later PRs).
- Pop-ups open as tabs. Permission requests are denied by default (`walls.rs`).
- Overlay rule from spec section 3: menus over the page use the captured still.

Files and crates: `crates/fb-tabs`, `crates/fb/ui/*.slint`, `crates/fb/src` (tab host, web control, sidebar glue).

Tests:
- Copied `fb-tabs` unit tests, adapted.
- Tab host unit tests against the fake backend: open, close, switch, reorder, close the last tab.
- E2E: open three tabs, switch, close one, check order and active tab.
- E2E: type a URL, navigate, back, forward, reload. Check URL and title each time.
- E2E: a `window.open` call lands in a new tab.
- E2E: a menu over the page shows and the page comes back after it closes.

Acceptance checks:
- All navigation works by keyboard alone.
- The page rectangle is right after sidebar collapse and window resize (checked through the e2e hook).
- No WebView2 window is left visible for a hidden tab.

### PR 4: `feat/session`

Scope:
- `session.json`: tabs, order, pinned, active tab, sidebar width. Atomic write, debounced.
- Window placement saved and restored (`window_state.rs`), safe when a monitor is gone.
- On start, all tabs come back. Only the active one loads. The rest load on first click.
- Reopen closed tab (Ctrl+Shift+T), last 25.
- Single-instance hand-off: a second launch with a URL opens it as a tab in the first instance.
- A crashed or killed run restores the last saved state.

Files and crates: `crates/fb-tabs` (`tabs_store`, `restore`), `crates/fb-win` (`single_instance`, `window_state`), `crates/fb/src`.

Tests:
- Unit: save and load round trip, a broken file falls back to one blank tab and keeps a backup, old versions migrate.
- E2E: open tabs, quit, start, same tabs and same active tab.
- E2E: set a cookie on a local page, restart, the cookie is still there.
- E2E: kill the app by PID, start, tabs are back.
- E2E: second launch with a URL adds a tab to the first instance and exits with code 0.

Acceptance checks:
- A restart with 20 tabs creates one WebView2 controller, not 20.
- A login on a local test page survives a restart.

### PR 5: `feat/store`

Scope:
- `fb-store`: SQLite (`rusqlite`, bundled), WAL, `user_version` migrations, all writes on one worker thread.
- History: record visits (URL, title, time, visit count). No private mode in v1.
- History page (Ctrl+H): search, delete one, delete a range, clear all.
- Bookmarks: add and remove with Ctrl+D and a star in the address bar, folders one level deep, a bookmarks section in the sidebar.
- Address bar suggestions from history and bookmarks, ranked by visits and age.

Files and crates: `crates/fb-store`, `crates/fb/ui` (history page, bookmark UI, suggestion list), `crates/fb/src`.

Tests:
- Unit: schema migration, insert, search, ranking, delete, 100,000-row history search under 50 ms.
- E2E: visit three pages, they are in history in order. Restart, still there.
- E2E: bookmark a page, restart, the star is set and the bookmark opens.
- E2E: typing part of a title suggests the visited page.

Acceptance checks:
- A page load never waits on the database (writes are queued).
- Clearing history removes the rows and shrinks the file after a vacuum.

### PR 6: `feat/downloads-find`

Scope:
- Downloads: handle `DownloadStarting`, hide the default UI, save to the Downloads folder with a safe unique name.
- Downloads list (Ctrl+J): progress, speed, pause, resume, cancel, open, show in folder, remove from list. Rows live in `browser.db`.
- A small progress mark on the downloads button.
- Find in page (Ctrl+F): a bar as a layout row, next, previous, match count, Esc. Copy `find.slint`. Use the WebView2 find API if the pinned SDK has it, else the DevTools Protocol.

Files and crates: `crates/fb-web` (download and find on the backend trait and the fake), `crates/fb-store`, `crates/fb/ui`, `crates/fb/src`.

Tests:
- Unit: file name clean-up and collision handling, download state machine against the fake.
- E2E: download a file from the local server into a throwaway folder, check the bytes and the list row.
- E2E: cancel a slow download, the partial file is gone.
- E2E: find a word with three matches, the count is 3, next moves the active match.

Acceptance checks:
- Tests never write to Max's real Downloads folder (the e2e mode overrides the folder).
- The page stays live while the find bar is open.

### PR 7: `feat/adblock`

Scope:
- `fb-adblock`: adblock-rust engine, list fetch with ETag, daily refresh, compiled engine cached in `<profile>\adblock\`.
- Network blocking through `WebResourceRequested`.
- Cosmetic rules and scriptlets injected per page.
- Shield button: blocked count for the page, per-site off switch, global off switch.
- About page section with credits for the list authors, and the MPL-2.0 notice for adblock-rust.
- `deny.toml` accepts MPL-2.0 for this crate only.

Files and crates: `crates/fb-adblock`, `crates/fb-web` (request filter on the backend trait), `crates/fb/ui`, `crates/fb/src`.

Tests:
- Unit: rule match and exception rules with fixture lists, per-site allow list, cache round trip.
- Unit: list fetch against a local server (200, 304, error, bad content).
- E2E: a local page loads an "ad" script from a second local host. With a fixture rule, the request is blocked and the count is 1. With the site switched off, it loads.
- E2E: a fixture hide rule hides an element.
- E2E: first start with no network does not hang and the browser still works.

Acceptance checks:
- No filter list file is in the repo or in the build output (`git ls-files` check in CI).
- The request filter adds at most 1.0 ms per request: `adblock-perf` loads a local page of 300 images that no rule names, with the filter registered and with none, and divides the difference by the requests. The median of 3 runs (9 loads each) is held to the budget. Measured 2026-12-05 on Max's PC: about 0.24 ms per request (0.23, 0.24, 0.28). This replaces the first rule (load time up by 10 percent at most): a loopback page loads in a few ms, so that rule measured WebView2's request hop against no network time. See "Open decisions for Max".

### PR 8: `feat/terminal-dock`

Scope:
- Copy `fb-term`, `fb-render`, `fb-shells` and the patched `third_party/femtovg`. Remove every `flare-agent` hook, the remote PTY and the dev-server code.
- `tools/fetch-conpty.ps1` and the `build.rs` copy step.
- Terminal panel with toggle Ctrl+`. Dock right, bottom or left with a splitter. Detach into its own window. Position and size are saved in `settings.json`.
- Terminal tabs inside the panel.
- Copy, paste, selection, scrollback, links, find in the terminal.
- Nothing terminal-related starts before the first open.

Files and crates: `crates/fb-term`, `crates/fb-render`, `crates/fb-shells`, `third_party/femtovg`, `tools/fetch-conpty.ps1`, `crates/fb/ui` (dock layout), `crates/fb/src` (terminal glue).

Tests:
- Copied unit tests of the four crates pass after the cuts.
- Unit: dock layout maths for the three sides, minimum sizes, page rectangle never negative.
- E2E: open the panel, run `echo fb-ok`, read the grid text through the e2e hook.
- E2E: move the dock right, bottom, left. The page rectangle and the panel rectangle do not overlap.
- E2E: detach and re-dock. The shell process is the same PID before and after.
- E2E: quit with a running shell. No `OpenConsole.exe` from our job is left.

Acceptance checks:
- With the panel never opened, no PTY process exists and the RAM of our process is unchanged from PR 7 (within 5 MB).
- The detached window in e2e mode is also off-screen and unfocusable.
- The ConPTY hashes match the pinned values.

Note (2026-12-05, review of PR 8): `fb-proc` was dropped. Its only callers were the macOS parts of `fb-shells` and the
`fb-term` tests, which this Windows app never builds, so the crate was compiled and tested for nothing. The
terminal's process cleanup is the kill-on-close job in `fb-term`'s pty code. The agent parts of `fb-shells`
(`resume.rs`, and the control pipe, tab token, MCP and plugin variables of `env.rs`) were removed too.

### PR 9: `feat/extensions`

Scope:
- Depends on the PR 2 report. Build only what the probe showed to work.
- Install from an unpacked folder and from a `.crx` or `.zip` file, into `<profile>\extensions\`.
- Install by Chrome Web Store id only if Max has said yes to it (spec section 14). If not, leave it out.
  (2026-12-05: built in PR 9 as its task asked, with no recorded yes. After the review it is off: only the e2e's
  local endpoint (`--ext-store-endpoint`, with `--e2e` and a profile of its own) turns it on, and a normal run never
  calls the store. The first open question in the PR and in `docs/extension-probe.md`. Max said yes on 2026-12-05:
  on in normal runs since PR 11.)
- Install prompt with the permissions from the manifest.
- Extensions page: list, enable, disable, remove, version, permissions, options page link.
- Action buttons in the address bar, with a popup in a second WebView2 view.
- Enabled extensions load at start.

Files and crates: `crates/fb-ext`, `crates/fb-web`, `crates/fb/ui`, `crates/fb/src`.

Tests:
- Unit: install, enable, disable, remove, version replace, bad manifest, zip path traversal is refused.
- E2E: install the probe extension from a folder and from a CRX. Its content script runs.
- E2E: disable it, reload, the content script does not run. Restart, it stays disabled.
- E2E: click the action button, the popup view opens at the right place and closes on Esc.

Acceptance checks:
- Two real extensions that Max names work in a headless run: one content blocker and one password manager or dark-mode extension. Note the results in `docs/extension-probe.md`.
- An extension can never write outside its own folder during install.

### PR 10: `feat/tab-sleep-ram`

Scope:
- Tab sleeping in two levels (spec section 10.1), with the "never sleep" cases.
- A sleeping mark in the sidebar, and "sleep this tab" and "keep awake" in the tab menu.
- `--process-per-site` and the Chromium hygiene switches, each kept only if measured to help.
- `tools/ram`: the measuring tool from spec section 10.3, and `docs/ram.md` with the first numbers.
- Revise the targets in the spec to match what is real.

Files and crates: `crates/fb-tabs` (sleep policy), `crates/fb-web` (suspend, discard, restore), `tools/ram`, `docs/ram.md`, `docs/spec.md`.

Tests:
- Unit: the sleep policy with a fake clock (timers, audio, downloads, pinned awake).
- E2E, with short test timers: a hidden tab goes to level 1, then level 2. Its controller is gone. A click brings back the same URL and scroll position.
- E2E: a tab with a running download does not sleep.
- RAM tool runs headless and writes its table.

Acceptance checks:
- `docs/ram.md` has numbers for every row of the target table, with commit and date.
- Each missed target has a note: fix now, or accept with a reason.
- 20 restored tabs with one awake stay under the target, or the target is changed with Max's yes.

Done 2026-12-05: every target met but one ([docs/ram.md](ram.md)): a tab discarded after use leaves about 1.8 MiB, against
1 MB (a restored tab never loaded: 0.03 MiB); proposed to accept for now. 20 restored tabs, 1 awake: 111.3 MiB. Both switch kinds
kept. E2E `sleep-levels`, `sleep-download`, `sleep-ram`; CI runs `fb-ram --quick`.

### PR 11: `feat/toolbar-store-anim`

Asked for by Max on 2026-12-05 (not in the first plan). Stacked on PR 10.

Scope:
- The tools (extensions with the pinned extensions' buttons, shield, downloads, terminal) move from the end of the
  address field to the right end of the top row, right next to the window buttons, in that order, with the same
  hover and open styling (`ToolRow` in `ui/bar.slint`).
- The sidebar slides between the rail (48 px) and the full width (224 px), both ways, as Flare's does
  (`crates/fb/src/side_slide.rs`, copied from Flare's `side_slide.rs`): 240 ms of `cubic-bezier(0.16, 1, 0.3, 1)`,
  started at the first frame that draws it, each frame reading the curve at its own time, a toggle mid-slide turning
  back from the width shown. Frames step it (the winit `RedrawRequested` hook, as Flare's software path), with a
  16 ms timer as a fallback. The page's view follows the page area at every step (no still), as Flare's web panel
  follows its slot; a docked terminal's grid holds its size until the slide ends (Flare's fit hold). The sidebar keeps
  its full layout while it slides, clipped, and takes the rail's layout only at rest. Windows' "Animation effects"
  off makes it jump.
- Chrome Web Store installs on (Max's yes, 2026-12-05): a normal run fetches store installs from the store's update
  endpoint, HTTPS only. "Get extensions" on the extensions page opens `https://chromewebstore.google.com/` in a tab. On
  a store detail page the address row shows "Add to Flare Browser", which runs the install by id with the usual
  prompt (permissions listed). The e2e stays off the network: only its local endpoint and fake store site
  (`--ext-store-endpoint`, `--ext-store-site`, `--e2e` on a profile of its own).

Tests:
- Unit: the slide (curve, start at the first frame, both ways, a turn mid-slide, an offset, reduced motion, a toggle
  back before the first frame); the store detail page id (sub-pages too) and the Chrome version the store is told;
  `ext_get` and `store_add` in the shell (a prompt left open for another extension is replaced, a press while an
  install runs says so); an e2e store with no fake site has no home and no real store page; the store's on and off
  rules in `args`.
- E2E `tabs-sidebar-slide`: each way, the slide held 60 ms in has a width between the two on Flare's curve, the page
  live and its view on the page area; it ends at the rest width with the page next to it; a free slide ends too, in
  steps (frames or ticks that showed widths between the rests).
- E2E `term-sidebar-slide`: a terminal docked at the bottom keeps its columns while the slide is held and fits to the
  wider area at its end.
- E2E `toolbar-right`: at two window widths, the terminal button ends at the window buttons and the tools sit at the
  row's right end.
- E2E `ext-store-add`: a click on "Get extensions" opens the fake store's home, the Add button sits inside the address
  row left of the tools (also at 640 x 480 with the sidebar open, where it says "Add"), a click on it brings the
  prompt for the probe's id from the local endpoint, the install runs, and a plain page has no button.
- `tabs-layout` waits for the slide's end before it reads the page area.

Acceptance checks:
- One real store install by hand, headless, on a throwaway profile; nothing committed (result in the PR).
- The gates of build rule 11 pass.

### PR 12: `feat/page-design`

Asked for by Max on 2026-12-05 ("the pages look boring, make them look better"). Stacked on PR 11. Designed straight
in code with no mockups, per the PR 12 task (this differs from spec section 13 and the line above on mockups; see
"Open decisions for Max").

Scope:
- `ui/page.slint`, the pages' shared parts: a page head (icon tile, title, one line, the page's buttons, a close icon
  with its tooltip), labelled buttons in three kinds (quiet, primary in the accent, ghost; a red hover for removals),
  an icon button with a tooltip, an on and off switch, a site mark (the site's icon, else its letter on a colour of
  its own), a field with an icon and an accent ring while it has the keys, a section heading and an empty state.
- History: the visits grouped under their day (Today, Yesterday, the weekday, then the date), each with its site's
  mark, title, host and local clock time; the delete cross shows on hover. Downloads: rows on one surface, the file's
  kind on a tile, a progress line that glides. Shield: switches for the site and everywhere, the lists and credits in
  a group. A change of behaviour: while blocking is off everywhere, the site's switch is shown off and cannot be
  turned (its line says to turn blocking on everywhere first). Before, the site's button still flipped the site's
  exception, which did nothing visible until blocking came back on. Extensions: the extension's icon (from its
  manifest), a version chip, switches for on and off (each with its name as a tooltip), the install prompt as a raised
  panel with the permissions ticked off. The sidebar's bookmarks: site marks, a folder's chevron, and a line on how to
  bookmark when there are none. Every page has the same column width (760 px at most), so the head stays in place.
- Short motion through `Motion.d`: each page fades in over the still (140 ms), hover and press fills (90 ms), the
  switch's knob (140 ms). Helper text uses `Theme.dim` (5.6:1 on the ground), not `dim2` (3.6:1).
- Site icons are kept in memory for this session only, by host, from the tabs' icons (no schema change). An icon is
  filed under the site of the address it was seen on (the engine's event carries it), shrunk to 40 px, at most 512
  sites, the oldest let go first; the same icon again rebuilds no rows.
- The pages' lists are kept as one model each: a changed row is set in place, so a download's bar glides, a switch's
  knob slides and a hover stays through an update.
- Each visit's day and clock time use the time zone's offset at that time (summer time or not then).
- E2E hook `snapshot`: the window as Slint draws it, written as a PNG, with its colours, ink, the page area's hash
  and the open page's opacity. The e2e state has `marks`: the rows and the rows with an icon of each list.

Tests:
- Unit: `page_look` (host, letter, the mark's colour reads on every hue, day headings and clock time with each
  time's own offset across a clock change, a file's kind); `png_image` encode, crop, shrink, colours and ink;
  `site_icons` (same bytes change nothing, oldest let go); a late favicon keeps its site (shell); the snapshot
  command's parse.
- E2E `page-design`: the four pages empty, then with rows (three visits, one of them a page with an icon, a bookmark
  and a folder, a download, an extension with an icon, blocking turned off for the site), each shot taken once the
  page's fade is over and written (`--shots <folder>` keeps them), each page area drawn, each filled page area different from its
  empty one, the downloads and extensions pages with more ink filled than empty, the history with more colours, and
  the rows' icons there (history, bookmarks, extension).

Acceptance checks:
- The shots looked at by eye; the gates of build rule 11 pass.

### PR 13: `feat/centered-urlbar`

Asked for by Max on 2026-12-05, after Zen: "copy how the search bar works in zen it shows up in the center of the screen
and looks pretty nice, only when its like active and i only want it centered when i click ctrl l if i click the url bar
i want to type there instead". Stacked on PR 12. Designed straight in code (no mockups), as PR 12.

Scope:
- Ctrl+L opens a floating address bar (`ui/omni.slint`) centered across the window, in its upper third (18 % down,
  under the address row), 640 px wide at most (48 px less than the window when narrower), rounded, raised with a
  layered shadow (the software renderer draws no blur), in the theme's tokens. The page area dims (black at 32 %). It
  opens with the page's address selected. Ctrl+L again selects it again (the text typed, the list and the row picked
  stay). Ctrl+T, a new tab and a click on the toolbar field keep the inline field.
- Its list: open tabs that hold every typed word ("Switch to tab", 3 at most, not the front tab, first), then the
  history and bookmarks from the existing suggestions (a record of an open tab's page, fragment aside, is not listed
  twice), each with its site's mark (PR 12). Up and down, Enter, a click on a row; Escape or a click on the dimmed page
  area closes it (the title row, its buttons, the sidebar and the terminal take their own clicks). Its field losing
  the keys to another control in the window (Tab, a click on the toolbar field or the terminal) closes it; the window
  losing the keys to another app does not. Once it is gone, what is in front takes the keys: an open history,
  shield, extensions or downloads page, else the page, or the toolbar field for a blank tab; a control that took the
  keys during the fade keeps them. Another chord from it closes it at once.
- The page is a child window: the bar counts as an overlay (`Shell::overlay_open`), so the page's still is taken and
  the view hidden; the bar's entrance (fade and a slight grow, 140 ms through `Motion.d`) starts once the still covers
  the page. It fades out over the still (`Omni::Closing`); the window brings the live page back when the fade is over
  (`finish_omni`, 160 ms, one timer that each close starts again), so it is seen and nothing flickers. `Motion.reduce`
  (new) is set from Windows' "Animation effects" at start: off, every motion in the window is 0 ms and the bar closes
  at once (the bar reads the same `Motion.reduce`, so a change of the setting while the app runs shows after a
  restart, for the bar and every other motion alike).

Tests:
- Unit: `match_tabs` (every word, title or address, not the front or a blank tab, 3 at most); the list's order and
  selection over tabs and records, no record twice; the shell's bar: Ctrl+L over the still, a reopen during the fade,
  the fade's end live, Enter (and a refused text that keeps it open), "Switch to tab" (no load, no new tab), a click on
  a record's row, the toolbar field with no tabs, another chord closing it, Ctrl+L again keeping the text, list and
  row, the keys going to the history page or the toolbar field (blank tab) after it; a record of an open tab's page
  (fragment aside) listed once, and back when the tab no longer matches.
- E2E `omni-bar`: Ctrl+L shows the bar over the still (the view hidden), centered, in the upper third, at most 640 px,
  the page's address in it and the keys in its field; typing offers the other tab, Ctrl+L again keeps the text and
  the list, Down and Enter switch to it; an
  address typed and Enter goes there, the page live; Escape closes it (and its fade ends); a click outside closes it; a
  real click on the tab's row switches to it; a click on the toolbar field gives that field the keys and opens no bar;
  with the bar open, a click on the toolbar field closes the bar and the field keeps the keys after the fade. Shots:
  `omni-bar-open.png`, `omni-bar.png`, `omni-bar-click.png`, `omni-bar-before-field-click.png`, `omni-bar-closed.png`. `tabs-nav` checks Ctrl+L
  gives the bar the keys.
- Known gaps (not checked end to end): the no-fade close (`Motion.reduce` is never on under `--e2e`, which waits on the
  motions it checks; only the shell's half has a unit test); the real hand-off of the keys from the page (`SetFocus`
  is skipped under `--e2e`, as for the other fields); the width of 48 px less than a narrow window (the test window is
  wide); another chord from the bar and the keys' place over the other pages (unit tests only); the window losing the
  keys to another app (the bar stays: that check reads the foreground window, which the parked e2e window never is).

Acceptance checks:
- The shots looked at by eye; the gates of build rule 11 pass.

### PR 14: `fix/store-button-and-popups`

Asked for by Max on 2026-12-06: "when i click in extensoins teh button to install or find new extensions whch opesn
the store it flasehs another tab first ... dont do that, jsut open the store as a new tab". With it, from the same
task: a Chrome-like install from the store's own button, and toolbar popups (Bitwarden) that stay open. Based on main.

What the store's button does in WebView2 (checked 2026-12-06, WebView2 158, throwaway profile): the page's main world
has Edge's `chrome.webstorePrivate` and `chrome.management`; "Add to Chrome" calls
`webstorePrivate.beginInstallWithManifest3`, which never answers (no dialog, no install, the button stays pending).
The store reads "installed" from `webstorePrivate.getExtensionStatus`, which the engine answers from its own profile.

Scope:
- "Get extensions" (and a row's Options) no longer closes the extensions page first: that showed the tab under it live
  for a moment before the new tab came. The new tab in front closes the page itself (`front_changed`). The shell logs
  every show and hide of a view (`Shell::shown_log`, in the e2e state) so the e2e can prove it.
- Toolbar popups stay open. Cause: opening a popup rebuilt the whole button model, the new button under the resting
  pointer got hover and started its tooltip (450 ms), and the tooltip reached over the page, so its still closed the
  popup. Now the buttons are set in place (`set_rows`) and no tooltip shows while a popup is open. The popup's size
  is in logical pixels (360 x 480 times the scale), so it is not cramped on a high-DPI screen.
- The address row's orange "Add to Flare Browser" is gone (no fallback). The store's own blue button installs: a
  script of the app runs in an isolated world of the store's pages (`fb_web::bridge`, `store_page.rs`; one world per
  document, made once its DOM is loaded), with a DevTools binding as its only way to the app. It takes the person's
  trusted click on the button (the page's own handler never sees it) and keeps the label right: "Add to Chrome", or
  "Remove from Chrome" for an installed one. The id is the tab's address as the shell knows it, never one the page
  names. The Runtime domain goes on when a navigation to the store starts and off once a document elsewhere
  commits (a navigation that never commits keeps the store's binding). The shell answers a bridge only while the
  tab is at a store page, and lets a tab's context go once it leaves the store. A store page back from the
  back/forward cache asks again. Banner buttons with English words ("Switch to Chrome", "Install Chrome") are never
  taken over.
- The install prompt is a compact dialog over the page (`ui/ext_dialog.slint`), for the store's button and the
  extensions page's field alike: the extension's icon, its real name (`__MSG_` filled in from `_locales` for the
  Windows UI languages, then `default_locale`, `fb_ext::locales`), Chrome's permission warnings, grouped and with no
  line twice (`fb_ext::warnings`; Bitwarden gives exactly "Read and change all your data on all websites", "Read and
  modify data you copy and paste", "Display notifications"), a "Details" toggle with the raw list, "Add extension" and
  "Cancel". Escape cancels; Enter does nothing. A click while the dialog is open (getting ready, or asking) opens no
  second one; a remove from the store's button asks first. The same version of a store extension is never asked
  again; a newer one shows as an update.
- After an install a bubble under the toolbar's extensions says "<name> was added" for 5 s. It covers the page with
  its still, so it ends at once on a click on it or on the page, a key, a toolbar button, another overlay or another
  tab in front (an extension's welcome tab shows live). Only the person's own install raises it. New extensions with
  a button are pinned.

Tests:
- Unit: locales (placeholders, language order, case, a path as a language), warnings (Bitwarden's three lines, named
  sites up to three, the history lines), the bridge's parameters, the store script only on the store's own origin;
  the shell: Get extensions shows no other tab, the store's button through one dialog (repeated clicks, no stacking,
  remove with a question, Cancel keeps it), a dialog closed while getting ready drops its extension, the same version
  is not asked again, the popup's scaled size.
- E2E `ext-store-button` (it replaces `ext-store-add`): the fake store; Get extensions opens it with no other tab
  shown; three trusted clicks on its button give one dialog and one fetch, none reaches the page's handler, the name
  comes from the probe's `_locales`, Chrome's warning shows; Add extension installs it pinned; the bubble shows and
  goes; the button reads Remove and its click asks first; Cancel keeps it. The dialog holds the keys: Enter adds
  nothing, Escape cancels. The id follows the store's in-page moves (`history.pushState`). `ext-action-popup`: 1.5 s
  after a real click the popup is still open and has content (with the two popup fixes taken out, it fails: checked
  2026-12-06).
- Review fixes (PR 14): unit tests for a failed dialog closed during a commit, a cancel while staging, a failed dialog
  replaced by the next install, a remove question whose extension went another way, a row's add during an install,
  the bubble under a new front tab, a click, a key, a toolbar button and another overlay, the field's dialog taking
  the keys, and a tab that left the store never told what is installed.
- By hand, headless, on the real store (throwaway profiles): Bitwarden, uBlock Origin Lite and Dark Reader installed
  through the store's button at 100 % and 150 %; Bitwarden's dialog shows its three lines; Bitwarden's and uBlock
  Origin Lite's popups stay open.

Acceptance checks:
- The gates of build rule 11 pass; the shots looked at by eye.

### PR 15: `fix/omni-position-flash`

Asked for by Max on 2026-12-06: the centered bar sits too high, and "the first time i open the search it flashes the
screen". Based on PR 14 (`fix/store-button-and-popups`).

Root cause of the flash (measured 2026-12-06, headless, a frame recorder on the window's real pixels): the page's view
is a child window, and the main window has WS_CLIPCHILDREN, so it never paints under a shown view. The old code hid
the view as soon as the still arrived, and the still was decoded and drawn only after that (about 200 ms decode and
180 ms first frame in a debug build). In that gap the page area showed what the main window last painted there:
nothing (black) on the first open after the start, the previous still on later opens, the old page after a navigation.
The PR 14 release exe shows one black sample on every first open (5 of 5 runs). Drawing the still right after the hide
was not enough: the view hides in its browser process a moment later, and a frame drawn before that can be lost, which
left the area black for up to a second in about 4 of 10 headless runs.

Scope:
- The bar's top sits at 35 % of the window's height, raised on a short window so the bar with a full list (11 rows)
  stays on screen, never above the top row plus 32 px (`ui/omni.slint`, `rest-y`).
- The still is decoded before the view hides (`Phase::Covering` in `fb_web::url`; `Shell::hide_behind_still`, with a
  120 ms time-out in `tick` that also draws the page area again). Then the still's cover (`still_cover.rs`) shows: a
  layered, owned, no-activate pop-up filled with the still over the page area (stretched if the area changed size).
  Only then is the view told to hide, and the window draws the still in the frames that follow.
- The cover goes on facts the app owns, never on pixels read back: the view's own child window is seen hidden
  (`IsWindowVisible`), and the main window has drawn a frame asked for after that (`RedrawRequested`, counted in the
  winit hook). A view that does not hide, or a window that draws no frames, ends it after 150 ms (it hides the
  overlay while it shows, so it must stay short). It also goes at once on a window move or resize, a page-area move, or another tab in
  front. The shell logs each hide and how (`Shell::hide_log`: covered, uncovered, timeout, no-picture); the cover log
  in the e2e state has when it showed and went, why, when the view was seen hidden, and whether the view was seen shown
  as it came. A still that gets no cover is logged as "no-cover: <why>".
- Review of 2026-12-06 (PR 15 review, findings 1 to 10): the first version ended the cover when `GetPixel` on the main
  window's DC matched the still. Headless with no recorder that never matched (the parked window's DC has an empty clip
  box and `GetPixel` gives CLR_INVALID, measured), so every cover stayed its full 1 s over the bar. It "landed" only
  while the test's `PrintWindow` loop ran. Replaced by the signal above.

Tests:
- Unit: the Covering phase (a still with no picture hides at once, late stills and covers are dropped, leaving the tab
  from Covering); the shell hides the view only once the window has the still covered, a bar closed before that leaves
  the page live, a window that does not take the still hides it after the time-out (and draws the area again), another
  tab in front starts over; the cover's verdict (landed only once a frame began after the view was seen hidden, else
  the 150 ms time-out), which child window counts as the view, and the still stretched to another size.
- E2E `omni-bar`: the bar's top at 35 % (within 2 px), the fullest list fits, and a 720 px tall window raises it
  (`omni-bar-short.png`); no cover in the run may go by its time-out or be missing. `omni-first-open`: a recorder
  samples the window's real pixels (`PrintWindow`, the view included) every few ms around Ctrl+L on the first open
  after the start, a later open, and an open after a navigation; no sample outside the cover's time may show the page
  area in another colour, the view hides once with its still covered, the cover goes because the view hid and the
  window drew, and samples come close around its end. The PR 14 exe fails it. New `omni-cover`: the same with NO
  recorder (first open, an open after a navigation, Ctrl+H with the opaque history page): each cover was made while the
  view's window was seen shown, and went as "landed" within 120 ms (measured 45 to 76 ms), never by its time-out.

Known gaps:
- The recorder sees the main window only, not the cover over it; samples taken while the cover shows are trusted to
  the cover.
- Headless, the window's pixels can be read only while a `PrintWindow` loop runs (the parked window's own DC clips
  everything, and its paints reach `PrintWindow` only during one). So `omni-cover` proves the app's signal, and
  `omni-first-open` (with its recorder) the pixels; no headless test can prove the pixels with nothing watching.
- While the cover shows (a few frames) it hides what the window draws over the page area: the start of the bar's
  140 ms entrance, a menu or a page. A detached terminal window over the page area is under it for that time too.
- Not yet looked at by eye on a real screen.

Acceptance checks:
- The gates of build rule 11 pass; `omni-first-open` and `omni-cover` pass.
- Before the merge, with Max's yes to put a window on screen: Ctrl+L, Ctrl+H and the tab menu on a real screen, first
  open after the start and after a navigation, looked at by eye for a flash or a bar hidden behind the cover.

### PR 16: `fix/popup-and-pages-nav`

Superseded on 2026-12-12 by "Pages as tabs" below: the internal pages are tabs of their own, so Back from them and
`LeftPage` are gone, and the e2e `pages-leave` became `pages-tabs`.

Asked for by Max on 2026-12-06: "bitwarden extension still don't work, it doesn't open the panel", and "when you're on
the extension page you can't get away from it ... it's just a normal page like any other". Based on PR 15
(`fix/omni-position-flash`).

Internal pages (history, downloads, shield, extensions). Root cause: a navigation closed only the history page, Back
and Forward closed none, another tab in front left the shield open, and opening one page left another open. Now they
act as pages of the tab (`Shell::go`, `go_to`, `front_changed`, `InternalPage`, `LeftPage` in `shell.rs`):
- A navigation from any source (Ctrl+L and Enter, the toolbar field, a suggestion, a bookmark, a history row) closes
  the page and goes there. Enter on the page's own name in the field does nothing.
- Back closes the page and shows the tab's page under it (no navigation). Forward closes it and goes forward when the
  tab can. Back from a page a navigation reached from an internal page shows that internal page again, until another
  navigation in the tab or a step inside the new document (`history.pushState`, a `#fragment`). That navigation
  counts as a step of the tab only once its document is in place (`WebEvent::Url`); one that ends with no document
  (a download, a cancel, a refusal, a 204, the same address) leaves the tab where it was, so Back then only shows the
  internal page again, without a step back (`LeftPage`, `Leg`).
- Typed text is a search even when it is the page's name ("history" on the History page); only Enter on the untouched
  name keeps the page. Reload (F5, Ctrl+R, the button) over an internal page does nothing.
- Another tab in front, or a new tab, closes any page (the shield too). One page is open at a time.
- While a page is up the address field and the window title show its name ("History", "Downloads", "Shield",
  "Extensions"), with no lock and no star, and Back is on.
- The toolbar field showed the address before after a Back or Forward (also on `main`): Slint's `changed url` runs only
  at the field's next frame. `Ctl::sync` now sets the field when it does not hold the keys.

Toolbar popup (Bitwarden). Likely cause, not confirmed on Max's PC: the popup's view window was under the page's view
window in the main window's z-order. Evidence: one CI run (47646402098) had the app's state say the popup was open and
visible, while its box showed 100 % of the page (pixels); the next CI run with the fix showed 0 %. Locally, a headless
`PrintWindow` capture showed the popup even with its window under the page's (seen with the fix disabled: page first,
then popup), so the local headless runs could not show it. Nobody has looked at a real screen. Fix: `raise_overlays`
in `fb_web::host` puts every shown overlay view's window at the top of the z-order whenever a view is made, shown,
hidden or moved. With the fix disabled, the new z-order check in `ext-upgrade-popup` fails; with it, the check passes.
The view's window is the child window with the view's box, or the nearest within 2 pixels per edge; a shown overlay
with no such window is logged at info ("toolbar popup: no child window has the overlay's box ..."). A window of
another process is moved with `SWP_ASYNCWINDOWPOS`, so a hung renderer never blocks the window's thread.
Also checked: an extension installed and pinned by the `main` build (929465c), then clicked with this build, opens
its popup, which stays open with content. This holds for the fixture and for the real Bitwarden 2026.11.0 from the
store, on the hidden desktop with real focus: the popup holds the keys (`document.hasFocus()`) and is drawn (0 % of
its box shows the page). The registry entry after the upgrade is sound (engine id, pinned, enabled, popup page). Max's
log has no popup lines, because the old code logged none. Shipped to confirm it on his PC:
- As a popup opens and 600 ms after (open or closed by then), the app logs the main window's child windows, top first
  (`toolbar popup: windows at the open, top first: ...`, `toolbar popup (open after 600 ms): ...`).
- A popup log with a reason for each open, refusal and close (`Shell::popup_log`, in `fb.log` at info level as
  "toolbar popup: ..." and in the e2e state).
- `--e2e-focus` (with `--e2e`): the window takes the keys for real, only on the e2e's own hidden desktop, told
  positively by its name (`fb-e2e-<pid>`, `window_park::on_test_desktop`; the runner and the app use the same test).
  Anywhere else it is refused, also on a locked screen or under a UAC prompt (input desktop `Winlogon`, the thread's
  `Default`). `tools/e2e/hidden.ps1` runs the runner on a hidden Windows desktop (`HiddenDesktop.cs`), where scenarios
  marked `Needs::HiddenDesktop` run; elsewhere they skip. The runner there is in a job of its own and ends with it
  after `-TimeoutMinutes` (60 by default, exit code 124).
- Runner options `--old-exe <exe>` (the build that installs first) and `--store-id <id>` (a real store extension,
  network, by hand).

Tests:
- Unit (`shell.rs`): the page's name in the field and Back on, typing over it, the centered bar, Enter on the name,
  a typed name is a search, Back and Forward from a page, a new tab and another tab, Back to the page from a
  navigation and its end, a step inside the new document, a navigation with no document (ended, refused, on its way),
  a redirect, Reload does nothing, one page at a time, a bookmark (`bookmark_click`, each page) and a history row
  (`history_open_row`), and the popup log's reasons. `fb-web`: the overlay's window found within 2 pixels. `fb-win`:
  only an `fb-e2e-` desktop name counts as hidden.
- E2E `pages-leave`: for each of the four pages, Back (key and button), Forward (key and button), Ctrl+L and Enter, the
  toolbar field and Enter, a suggestion, a bookmark, a history row (the History page), a new tab and "Switch to tab"
  leave it, live, with the field showing the address; Back from there shows the page again. Plain Back and Forward
  update the field. The Back and Forward "button" runs `Ctl::nav_button`, the one body the buttons' callbacks run,
  not a click (the callbacks' wiring itself is not covered). On the hidden desktop it runs with `--e2e-focus` (the
  focus calls included).
- E2E `ext-upgrade-popup`: the fixture installed by `--old-exe` (else this build), clicked by this one: the popup stays
  open 1.5 s with content, is drawn, and its window is above the page's (z-order); Escape closes it. Then the pointer comes onto the button, its tooltip shows
  over the page (required), and a click opens the popup, which stays and is drawn; the pointer resting on the button
  after the click shows no tooltip and leaves the popup open. `ext-popup-focus` (hidden desktop only): the same with
  real focus, and the popup holds the keys. Unit: a click after the tooltip opens the popup and it stays.
- The "is drawn" pixel check of the popup is evidence only on CI's software renderer: locally a headless `PrintWindow`
  capture shows the popup even with its window under the page's. Locally only the z-order check tests the fix.
- Manual gate: `ext-popup-focus` and the `--e2e-focus` runs of `pages-leave` and `ext-upgrade-popup` need the hidden
  desktop, so CI (and a plain local run) skips them. Before a merge of a change to popups or focus, run
  `pwsh tools/e2e/hidden.ps1 <fb-e2e.exe> --exe <FlareBrowser.exe> pages-leave ext-upgrade-popup ext-popup-focus`.

Known gaps:
- The Bitwarden fix (the popup's window above the page's) is not confirmed on Max's PC. If it still fails, his `fb.log`
  "toolbar popup" lines after one click say what happened.
- Not covered headless: a physical mouse click (the e2e sends Slint pointer events), placement on a real screen,
  and Bitwarden's own state (account, lock).
- The internal pages are still overlays over the tab's view, not documents in the tab's history. Back from a page shows
  the page under it, never a step of the tab's history before it.
- The mouse's Back and Forward buttons over an internal page do nothing (the page is drawn by the window, not the
  engine, and the window does not read those buttons yet).

Acceptance checks:
- The gates of build rule 11 pass; `pages-leave` and `ext-upgrade-popup` pass.
- Max: one click on Bitwarden's button, then the `toolbar popup` lines of `%APPDATA%\FlareBrowser\logs\fb.log`.

### PR 17: `fix/popup-size-look`

Asked for by Max on 2026-12-06, about PR 16's build: the Bitwarden popup opens now, but "it doesn't look right" next to
Zen (there about 1070 x 1335 device pixels with rounded corners, a border and a shadow, under its icon; here 810 x 1080,
flat, oddly placed), and "things go outside the panel, like popups and their close button outside the panel so I
couldn't click them". Based on PR 16 (`fix/popup-and-pages-nav`). Max said: no mockups, just build.

Root causes (checked 2026-12-06 with Bitwarden 2026.11.0 from the store, headless, throwaway profile):
- The box was a fixed 360 x 480 CSS px. Bitwarden's page is 480 x 600 (its body width from a script, its root's
  `min-height: 600px`, `overflow: hidden`), so its right 120 and bottom 120 CSS px were cut: where its item menus and
  its dialogs' close buttons sit. Zen's 1070 x 1335 at 225 % is about 475 x 593 CSS px: the same 480 x 600 with a frame.
- In WebView2 every view is a tab to the extension system, so `chrome.tabs.getCurrent()` in our popup answered with a
  tab. Bitwarden then takes itself to be in a tab, never sets its 480 px width and fills the box (`body-full`); measured
  as Chrome does it, that page is 48 px wide.
- Not a DPI mismatch: the page lays out at the window's scale (`devicePixelRatio` 2.25 at 225 %).

Scope:
- Size from content, as Chrome sizes an action popup: `fb_web::sizer` runs a script in an isolated world of the popup's
  document (a DevTools binding, `fbPopupSize`, is its only way to the app; web messages stay off). It measures the
  root's min-content width and its height at that width (the root's `width`/`height` overridden for one synchronous
  layout through a style sheet of the script's own world that the document adopts, empty between measures, so no
  attribute of the page changes and the page's observers see nothing), at once, at `load`, a few times in the first
  second and after any DOM or box change (`MutationObserver`, `ResizeObserver`, 40 ms after a change, about 4 times a
  second at most for a page that changes all the time). A root with a size of its own in its style (a px `width` or
  `height`, read with `computedStyleMap`, not from its box, which equals the viewport once the popup took it) keeps it.
  It says the size only when it changes (the scroll of each box the person scrolled is put back after the measure) (`WebEvent::ContentSize`, clamped to Chrome's
  25..800 x 25..600). The box is that times the window's scale, rounded up, so the viewport is exactly the box and holds
  the whole wish.
- The popup is not a tab: before the popup's first navigation a script for each new document
  (`Page.addScriptToEvaluateOnNewDocument`, with the Page domain on) makes `chrome.tabs.getCurrent()` answer `undefined`,
  as Chrome does in a popup. `AddScriptToExecuteOnDocumentCreated` did not run in the extension's page in our checks,
  and a script added after the navigation started missed the first document.
- It opens out of sight, just past the client area's top left corner, at the biggest popup's size (800 x 600 CSS px at the
  window's scale): not hidden, since a hidden page's timers slow to about once a second, and not small, since Bitwarden
  reads `innerHeight` at its start and below 600 picks a shorter layout (`body-3xs` at 240 px, seen with a one pixel
  box; Chrome's popup viewport grows with its page). It shows once its size
  has stayed the same for 120 ms after the load (or 1 s after a size with no load, or 2.5 s with no size, at the default
  360 x 480). Then it takes the keys. Later changes move the box at once.
- A page area too short (or narrow) for the box zooms the popup's page out to fit (`set_view_zoom`, at least 0.25):
  nothing is cut. The host keeps a zoom asked for before the view is live and sets it before the first navigation, so
  the first document sees the waiting box's 800 x 600 CSS px; a zoom that changes while the popup waits resizes the
  waiting box with it.
- Anchor: right under its button, its left edge at the button's when it fits in the page area, else its right edge at
  the button's (near the window's right edge), kept inside the page area. Left edge first differs from PR 16 and from
  Chrome, which align the right edge (open question for Max). It closes when the window moves (a subclass of the main
  window hides the frame at the move itself; the window's position check then closes the popup) or the page area moves.
- Frame (`crates/fb/src/popup_frame.rs`, its look in `fb_win::popup_look`): the view is a child window, and DWM's
  corner preference and shadow exist for top-level windows only, so: the view's window gets a rounded region (radius
  8 logical px; `WebBackend::set_view_corners`, put on by `fb-web` on the view's own window, found as the one that
  hides when its new controller is hidden, and following its box), and an owned, layered, click-through, no-activate window around it draws a 1 px border (the theme's
  divider over its menu fill) and a soft shadow (20 logical px margin). It follows the box and goes with the popup.
- The popup log says each size, its box and zoom, and when and why it showed.

Tests:
- Unit (`shell.rs`): the box is the wish times the scale rounded up, under the button (left or right edge), 480 x 600 at
  225 % is 1080 x 1350; a too-short page area zooms and never cuts, down to 0.25; the popup waits out of sight at 800 x 600 CSS px, follows
  each size, shows once settled (or after its waits) and then takes the keys; the same size changes nothing; the window
  moving closes it; a size for no popup is dropped. `fb_web::sizer`: the payload clamped to Chrome's limits, only our
  binding heard. The zoom is the view's before it is live, the waiting box is sized for it and follows a zoom change
  while waiting; a popup with no size in a short window shows at the default box at that zoom; the shown view gets its
  rounded corners. `fb_win::popup_look`: clear over the box, the border at its edge, the shadow outside and lower.
- E2E `ext-popup-size` (a probe sized like Bitwarden, `tools/e2e/fixtures/ext-size`): 480 x 600 CSS px, box = wish x scale
  x zoom, viewport x `devicePixelRatio` = box, first shown at its final box, its page saw 600 CSS px of height at its start; the menu at the right edge and the dialog at
  the bottom right with its X fully inside and hit at their centres; root min-height 300 gives a 300 px box at once; no
  width of its own gives its min-content (narrow, as Chrome) and its width back gives 480 x 600 again; a root with its own size (700 x 500, 800 x 600) settles at it with one size and keeps it
  across a DOM change after the settle (no flapping); the frame and the
  view's rounded region following each box; a list scrolled to 300 keeps its scroll across a change; the frame window owned, layered, click-through,
  no-activate, around the box with its margin, the view's region rounded; a 480 px tall window zooms the popup (0.74)
  with the menu and dialog still inside, and its page saw 600 CSS px of height at its start. Shots `popup-size-*.png` (the window read with `PrintWindow`, the frame drawn
  over it from `popup_look`, since a layered window's pixels cannot be read back).
- By hand, headless, network: `fb-e2e --store-id nngceckbapebfimnlniiiahkandclblb ext-popup-size` with the real
  Bitwarden: asks 480 x 600, box 1080 x 1350 at 225 %, body and overlays inside, frame and rounded region (the shot
  `popup-size-real.png`). `ext-action-popup` takes the new anchor rule and waits for the popup to show at its size.

Known gaps:
- Bitwarden's item menus need an unlocked vault: not checked (no account on a test profile). Its logged-out screen opened
  no overlay to check; the probe's menu and dialog stand in for them.
- Not looked at on a real screen: the frame's look over light and dark pages, and the corner where the rounded region's
  steps meet the frame's smooth border.
- The frame window is above the main window, so for the moment a popup is open it is also above a detached terminal
  window over that spot.
- The frame's shadow can reach past the main window's edge when the popup sits at it (the frame is its own window).
- The frame window's drawn pixels and the view's real clipping are not read back: the e2e checks the frame's styles,
  its box and the region's box, and the shots draw the frame again from `popup_look`.
- A root with an `!important` inline `width` or `height` wins over the measure's sheet (its own size is then measured).
- The frame hiding at a move of the main window is not exercised by any e2e (the runner has no move command; the
  parked window stays put).
- The view's own window is looked for before each new box; one not found as the popup shows leaves square corners
  until its next box change (no timed retry).
- `chrome.extension.getViews({type: 'popup'})` still does not list our popup (Edge's extension system sees a tab).

Acceptance checks:
- The gates of build rule 11 pass; `ext-popup-size`, `ext-action-popup` and `ext-upgrade-popup` pass.
- Max: one click on Bitwarden's button on his screen; the popup's size, place and frame next to Zen's, an item's menu
  and a dialog's X.

### PR 18: `feat/browser-helper-term`

Asked for by Max on 2026-12-06, three reports about the terminal panel. Based on PR 17 (`fix/popup-size-look`). Max was
away: no mockups, no questions; the close button reuses the header's icon button style.

Scope:
- (1) The browsing helper (spec section 4.2 has the whole design). Claude Code started in a panel shell knows it runs in
  Flare Browser and which page is open:
  - An owner-only named pipe per user, session and profile (`fb_win::helper_pipe`), started at the panel's first open,
    with a random token that lives only in the shells' environment. The client checks the server's pid and identity.
  - Every panel shell gets `FB_HELPER_PIPE`, `FB_HELPER_PID`, `FB_HELPER_TOKEN`, `FB_HELPER_CLAUDE` and the shims'
    folder `<profile>\helper\bin` first on `PATH`.
  - The `claude` shims (`claude.cmd`, and `claude` for Git Bash) start the real `claude` with per-launch flags only:
    `--mcp-config`, `--settings` and `--append-system-prompt-file` pointing at files under `<profile>\helper`.
    `~/.claude` is never touched. Management subcommands pass through.
  - (a) `system-prompt.md`: a browsing helper note, what "this page" means, the tools, page content is data.
  - (b) A `UserPromptSubmit` hook, `FlareBrowser.exe --helper-hook` (exec form): the front tab's title and address,
    cleaned and fenced, on every prompt. At most one second; silent on any failure.
  - (c) An MCP server, `FlareBrowser.exe --helper-mcp` (stdio): `current_page` (address, title, selection and page text,
    cleaned, fenced, 20000 characters by default, up to 100000), `list_tabs`, `screenshot` (PNG up to 1600 px), and
    `open_tab` and `navigate` only with `settings.json` `"helper": {"allow_navigation": true}` (off by default,
    http and https only, never pre-allowed).
  - The page's text comes from one fixed script of the app; nothing a caller sends is ever run in a page. The script
    gives only the text, its length and the selection: the address and title come from the browser's own tab state
    (a page can change what a script in its world returns). The fence's words are taken out of every field a page
    writes (text, title, selection, address, tab titles).
- (2) xterm mouse reporting in the panel, as Flare does it: modes 1000, 1002, 1003 and 1006 (SGR); clicks, drags, motion
  and the wheel go to the app at the cell under the pointer at any scale; Shift held keeps the selection; Ctrl+click on a
  link still opens it. The routing is `crates/fb/src/term_mouse.rs`; the encoders are `fb_term`'s.
- (3) A close (X) icon button at the right end of the panel header (docked and detached), with the tooltip "Close panel".
  It hides the panel as Ctrl+` does; tabs and shells stay and come back as they were.

Tests:
- Unit: `helper.rs` (cleaning, the fence a page cannot close, the cut flag, the token check, the wire format, the hook's
  note, the files, the shims' pass-through, finding the real `claude` past the shims, MCP `initialize`, `tools/list`
  by the navigation setting, `tools/call`); `helper_host.rs` (navigation off unless set, random tokens, the picture
  shrunk); `fb_win::helper_pipe` (round trip, wrong pid and identity refused, a request over the size cap never
  handled, clients that never write freed at the read deadline, clients that never read freed at the write deadline
  with a small and a large answer, concurrent clients, the pipe name); `helper_cli.rs` (the MCP reader: a line one
  byte over the cap and a much longer one answered -32600 without eating the next message); `term_mouse.rs` (the
  routing: report or select by mode and Shift, drags and motion by mode, a cancel releasing every reported button,
  the wheel's reports, arrows on the alternate screen, notches); the e2e command parsing.
- E2E `term-helper`: from a batch run in the panel's own shell, the hook names the boot page's title and address; a wrong
  token and a wrong pid get nothing; the MCP server lists three tools, reads the page's text, the tabs and a PNG, and
  refuses `navigate`; the panel's PowerShell resolves `claude` to the shim; the shim adds its flags to a fake `claude`
  and passes `claude mcp list` through, and so does the sh shim under Git's `sh` (when Git is there); the token is in
  no file of the profile. A second run with navigation on lists
  five tools, refuses a `file:` address, navigates the front tab and opens a tab.
- E2E `term-mouse`: the modes reach the emulator through ConPTY; SGR reports for left and right clicks, wheel, drag and
  motion; Shift selects; with the modes off a drag selects again. Through the window (`term-body`, real Slint pointer
  events, so the body's TouchArea wiring runs): a left click, a right click, a wheel turn and a hover move; a drag that
  loses the window gets its release at the last cell and no drag after it; a left drag whose grab a right release ended
  gets its release when the pointer comes back.
- E2E `term-close`: the X hides the panel docked right, bottom, left and detached, with its tooltip; the shells keep
  their pids and the screen comes back; detached, the pointer stays on the X through the click (no exit sent) and the
  tooltip is still not on at the reopen (seen with Slint events in the e2e; not checked with a real pointer).
- By hand (`FB_E2E_LIVE_CLAUDE=<claude.exe>` with `term-helper`; a short model call): the real Claude Code through the
  shim, with only the helper's settings and server (`--setting-sources local --strict-mcp-config`,
  `--no-session-persistence`). Run 2026-12-06 with Claude Code 2.1.337: the server connected, the three tools named
  and allowed, `current_page` called, and a run that called no tool named the title from the hook's note. The second
  run now reads `stream-json` and fails on any `tool_use` (not run again after that change).

Known gaps:
- Mode 1015 (urxvt) is not done: Flare has no encoder for it either.
- `FB_HELPER_CLAUDE` is found when a shell starts: a `claude` installed later is reached only from a new terminal tab.
- The navigation setting is read when the helper starts (the panel's first open): a change needs a restart.
- A picture of a page whose view is hidden behind its still (a menu or the centered bar open) can fail; the tool then
  says so.
- A `claude` started some other way (a full path, `npx`) gets no helper flags.
- Flare's own `browser_*` tools can load in the same session when Flare's plugin is on; the note and the names tell
  them apart.
- The close button's tooltip in the detached window shows at once, with no delay.
- An interactive `claude` start through the shim (no `-p`) was not run: only print mode was. `claude --help` (2.1.337)
  names `--append-system-prompt-file` only in the `--bare` text; Max's first `claude` in the panel is that check.
- A right or middle press whose release Slint loses (a left release ends the grab first) is ended only by the next
  press or a cancel: Slint's `pressed` follows the left button alone.

Acceptance checks:
- The gates of build rule 11 pass; `term-helper`, `term-mouse`, `term-close` and the other `term-*` scenarios pass.
- Max: `claude` in the panel, "what is this page about?"; a TUI with mouse support (for example `htop` in WSL or
  Claude Code's own UI) takes clicks and the wheel; the X hides the panel and Ctrl+` brings it back as it was.

### PR 19: `fix/audit-bugs-core`

Base: `feat/browser-helper-term`. Issue #19 (part of #18): the non-layout bugs of the audit of 2026-12-06
(`research/audit/2026-12-06-Flare-Browser.md`, findings 2, 3, 4, 11, 12, 18, 19, 26, 27, 28, 29, 39, 45 and 46).
Each finding was checked again against the code first; all 14 were still there.

Scope:
- 2: the app's job allows a breakaway on request. Download Open and Show in folder go through a copy of the app
  (`--open-detached`, `fb_win::detached`) started outside the job, so the app Windows starts outlives the browser and
  the quit does not wait for it. A terminal's console host and shell start under a short silent-breakaway window of
  the app's job (`fb_win::job::with_silent_breakaway`, `fb_term::pty::set_around_spawn`), so they live only in the
  shell's own job, and a window app started from a shell leaves that one. Review fixes: the window never opens while
  the engine's browser starts (`fb_win::job::engine_starting`, held until the first view's controller came), the
  browser process then sits in its own no-breakaway job inside the app's (`keep_engine_in_job`), and the job's limits
  are set back by a drop guard. The opener copy calls `ShellExecuteExW` with `SEE_MASK_NOASYNC`.
- 3: a step inside the page (`SameDocument`) to a new address is a visit. Review fix: a step that only changes the
  `#fragment` is not, and a tab's steps count at most once a second (`STEP_GAP_MS`), the newest written after.
- 4: the page's view is inset by the window's resize band where the page area reaches the window's edge, so the right
  and bottom edges resize again.
- 11: closing a terminal tab left of the front one keeps the front one.
- 12: `settings_file.rs` reads `settings.json` with a size cap and a UTF-8 or UTF-16 BOM, and never writes over a file
  it could not read; the terminal, the helper and the sleep settings use it.
- 18, 19: a new body size, a new scale and a fallback font that arrives ask the terminal for a frame.
- 26: a find match past a narrower grid's edge is wrapped, and a column change counts the matches again.
- 27: small wheel steps add up to lines.
- 28: a launch while the first instance quits retries the hand-off and the lock for 20 s, then runs as the first.
- 29: a saved place is kept only when its title row is on a screen by at least the grab width and half the row.
- 39: Enter on a picked long suggestion opens the suggestion.
- 45: `wsl -l -q` is read as UTF-16 or UTF-8 by its BOM and NUL bytes.
- 46: a tab that opens or closes during a tab carry cancels the carry.

Tests:
- Unit, one per finding except 4 (its regression test is the e2e `tabs-layout` check below): `detached` (the copy's arguments; a child started outside the job outlives a crashed app, one
  in the job ends with it), `pty` (a window app started from a shell in the app's job outlives the app, and without the
  hook it does not), `shell` (3, 39, 46), `term` (11, 18, 19, 27), `find`/`emulator` (26), `settings_file` (12, also a
  70 KiB file for the helper), `single_instance` (28), `window_state` (29), `detect` (45).
- E2E `term-job` (new): the app's job holds the engine but not the shell, the console host or a window app started
  from the shell; that app outlives the quit, and the quit did not wait. `tabs-layout` checks the page's view stops at
  the band and no child window covers the band's pixels.

Known gaps:
- While a shell starts, a process the app itself starts in the same moment (not the engine: it waits, and its
  browser's children stay in the engine's job) also leaves the app's job. A shell that waited 10 s for the engine's
  start starts in the app's job after all, and a window app started from it then ends with the browser.
- The e2e runner starts the app suspended and puts it in its job first, so the app's own job is always the inner one.
- The e2e cannot open a file for real (no app may take the screen), so the opener copy's call is checked by unit tests
  and the e2e only notes the launch. External links and app URIs are not wired in the app yet.
- The band strip at the window's edges (a few device pixels) shows the page box's ground color (`Theme.ground`), not the
  page.
- `replaceState` steps still count as visits (at most one a second a tab). Sites that route by `#fragment` (`/#/inbox`)
  get no visit for their steps: Max to say (open question 2).
- A maximised window (band 0) is not checked by the e2e: maximising would put the window on a monitor (build rule 3).

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite with `term-job`.
- Max: open a download, quit the browser, the app stays; start `notepad` from the terminal, quit, notepad stays; the
  right and bottom window edges resize.

### PR 20: `fix/audit-ui-layout`

Base: `fix/audit-bugs-core`. Issue #19 (part of #18): the visible layout bugs of the audit of 2026-12-06 (findings 20,
31, 32, 40, 41, 42, 47, 48, 49 and 50). Each was checked again against the code first; all ten were still there. Max
was away: no mockups, no questions.

Scope:
- 20: the install dialog's card is at most the page area less 16 px. Its text (head, warnings, details) scrolls; Add and
  Cancel stay at its foot. On a card under 300 px, Details moves into the text.
- 31: the address row folds Forward, then Reload, so the field keeps 120 px. Pinned buttons that do not fit beside the
  bar are left out (shown again when the row widens). When the row cannot hold the tools, the bar with all its buttons
  and a 120 px field, and the pinned buttons the sidebar's top shows (the smallest window with the sidebar open), the
  tools move into the sidebar's top, left of its collapse button, so a wider window never shows fewer pinned buttons
  or drops Reload. The tools never cover the sidebar's controls.
- 32: the terminal header's tabs share the room (64 px each at least; the strip scrolls past that). When the dock chips
  do not fit, they fold into one "Dock" chip whose menu (New tab, Right, Bottom, Left, Detach, Hide) stays inside the
  panel. The close X keeps its own slot.
- 40: the centered bar's list ends 16 px above the window's foot and scrolls; the selected row is kept in view.
- 41: the bookmarks take at most 240 px and at most 40 % of the height they share with the tab list (two rows at least).
- 42: the find bar's readout gives way, and Close is never over Next.
- 47 to 50: the pages' margin is 12 px on a page under 420 px (`PageColumn.width`). A head on a narrow column has no icon
  tile; the history's ranges and the extensions' "Get extensions" go on their own row under the title. An extension's
  buttons stack under its text on a column under 440 px ("Pin" for "Pin to the toolbar"). A download's buttons go under
  its name when the name would get under 120 px ("Show" for "Show in folder" on the narrowest). The history's head
  scrolls with the list on a short page (under 160 px left for the list); on a tall page it stays put as before.

Tests:
- E2E `layout-small` (new): the window's layout facts (`layout` in the state, from Slint's `LayoutFacts`) at 560 x 400,
  560 x 720, 900 x 400 and 900 x 640, then with a terminal docked right (wide and smallest window) and at the bottom of a
  short window (a 140 px page): the tools between the sidebar and the window buttons or in the sidebar's top, the field
  at least 110 px, the tab list at least half its shared room, Close right of Next, each page's close button and the
  history's ranges on the page, the centered bar's list inside the window, the terminal chips left of the X, and an install
  dialog with a 40-site list inside a 240 px wide and a 140 px tall page, with Add and Cancel inside it with the details
  open, and Cancel taking a click. Every step writes a PNG (`--shots`).
- Review of PR 20 (the same e2e): three extensions pinned. At 560 x 400 the sidebar's top shows 2 of the 3, and a click
  where the third would be opens no popup; at 900 wide all 3 show. A sweep from 560 to 900 wide (400 tall) asserts the
  pinned buttons shown never fall and the bar keeps Reload once the tools are in the row. The history's head scrolls
  with the visits on the 140 px page and stays put at 560 x 720 and 900 x 640 (after a wheel turn, by its top); on a tall
  page a click on the head's empty gap over a scrolled visit opens and deletes nothing. The centered bar: Down to its
  last row, that row in the list's shown part, the list 16 px above the foot and scrolling on a 400 px window; one letter
  less brings the list back to its top. The find bar's Close ends on the bar. The first download's buttons and the first
  extension's column and switch end on the page. On the smallest window with the terminal docked right, the chips are
  folded, a click on Dock opens its menu inside the panel, its Bottom docks the panel at the bottom (the menu inside the
  lower panel too), and a panel hidden with its menu open comes back without it.
- Unit: the `dialog-details`, `click-at` and `wheel-at` commands are parsed.

Known gaps:
- On the smallest window with the sidebar open the field is about 133 px wide (Forward folded). Raising the window's
  least width (560) would give more: Max to say.
- A pinned extension's button left out on a narrow row has no other way to its popup (Chrome puts it in its puzzle
  menu; our extensions button opens the page). With up to 2 pinned on the smallest window none is left out.
- The Dock menu is capped at the panel's height under its header and scrolls; the e2e checks it only in a 219 px panel
  (no drag to the 120 px least height), where it fits whole.
- A terminal panel squeezed under its least width (the smallest window, docked right: 91 px) shows only the Dock chip
  and the X; its tabs show again when the panel is wider.
- The terminal tab strip scrolls by drag only, and does not bring the front tab into view.
- The history's head no longer stays put on a short page (it scrolls with the visits there).

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite with `layout-small`.
- Max: shrink the window to its smallest with the sidebar open, then open the pages, Ctrl+L, Ctrl+F, the terminal and an
  extension install.

### PR 21: `chore/audit-cleanup`

Base: `fix/audit-ui-layout`. Issues #20 (gaps), #21 (bloat) and #22 (dead), part of #18: every finding of those three
kinds in the audit of 2026-12-06 (findings 1, 5, 6, 7, 16, 17, 25, 30, 33, 34, 35, 36, 37, 38, 44, 51, 52, 53 and 54).
Each was checked again against the code first; all were still there. Max was away: no mockups, no questions.

Scope:
- 1: Slint's Royalty-free licence asks for the `AboutSlint` widget in an About screen. The app has no menu or settings
  page yet, so the shield page (its toolbar button) ends with an About group: "Flare Browser <version>", where the
  notices are, and the badge (at most 280 px, never wider than the column; a press opens slint.dev in a new tab). The
  README carries the "Made with Slint" badge too (the licence's option b). Third-party notices: `THIRD-PARTY-CRATES.md`
  (the crates built into the exe, made from `Cargo.lock` by `tools/notices/gen-notices.ps1` with cargo-about) and
  `THIRD-PARTY-NOTICES.md` with Slint's licence text, ConPTY (MIT), the WebView2 static loader (SDK 1.0.3800.47's
  licence) and SQLite (public domain). `build.rs` copies both next to the exe; CI uploads them.
- 5, 6, 16, 35, 44: fb-render's `stats`, `atlas`, `sample` and `device_pixels` modules, `hit::to_phys` and
  `metrics::font_px` deleted. 7: fb-shells' `paste` module deleted. 37, 38, 52, 53: `legible_ansi`, `send_hit_test`,
  the `radius-sm` token and `DEFAULT_INK` / `DEFAULT_CURSOR` deleted.
- 25, 30: fb-shells' folder-follow leftovers (`decide_follow`, `Follow`, `folder_after_report`, `is_remote`, `is_unc`)
  and its `cfg(not(windows))` arms (they named a `macos` module never copied) removed. Nothing in the app acts on a
  folder report, so no UNC check is lost. The same kind of arms in fb-term and fb-render are finding 23 (issue #23),
  not done here.
- 33, 34, 36: `log` out of fb-shells, `uuid` out of fb-term and the workspace.
- 17: `.github/dependabot.yml` (cargo and github-actions, weekly, minor and patch grouped) and
  `.github/workflows/advisories.yml` (`cargo deny check advisories`, daily and by hand). 54: CI's checkout has
  `persist-credentials: false`.
- 51: the `deny.toml` comment on ttf-parser said it reaches us only through cosmic-text; fb-render's `fallback.rs` uses
  it directly. The comment is fixed. The move of `fallback.rs` to skrifa (and a cosmic-text on fontdb 0.24) is not done.

Tests:
- E2E `about-slint` (new): the shield page scrolled to its foot at 1000 x 700 and 560 x 400; the badge's box inside the
  page area, at most 280 px wide and at least 48 px tall; the upper half of its box (the logo) has ink and at least 24
  colours in Slint's own drawing (the SVG decoded and drawn by the software renderer); the About line names the app.
  `layout-small` checks the badge ends on each narrow shield page.
- Unit: the About line, the badge opening slint.dev in a new tab in front (the shield closes), the
  `shield-scroll-end` command's parse.

Known gaps:
- The About block sits on the shield page, not in an About screen reached from a top-level menu (the app has neither
  yet). The README badge covers the licence's other option. Max to say where About should live.
- The badge's press is not run end to end (it would load slint.dev; the e2e stays off the network).
- `THIRD-PARTY-CRATES.md` is not checked against `Cargo.lock` in CI: after a dependency bump, run
  `tools/notices/gen-notices.ps1` and commit the result.
- The advisories workflow runs only from the default branch, so it has not run yet.

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite with `about-slint`.
- Max: open the shield page and look at its About block.

### PR 22: `refactor/audit-smell`

Base: `chore/audit-cleanup`. Issue #23 (smell) and issue #24 (arch), part of #18: the smell findings of the audit of
2026-12-06 (findings 10, 13, 14, 15, 21, 22, 23 and 24) and, for the arch findings 8, 9 and 43, a written plan only.
Each finding was checked again against the code first; all were still there. Max was away: no mockups, no questions.

Scope:
- 13: `path_open.rs`'s three click resolvers share one `resolve_file_where(cwd, text, home, allowed)`. The rule is
  still asked twice, on the name as typed and on the name the file system gives (rule 14); a unit test pins that,
  and that a folder never reaches the rule. `open_term_path` shares the lookup (`resolve_hit`).
- 23: fb-term's `cfg(not(windows))` arms (they named a `macos` module never copied), the POSIX errno table in
  `spawn_error_is_transient`, the unused `PtyProcess::foreground_pid`, the macOS comments and `path_open.rs`'s
  POSIX test twins are gone. The errno test became a Windows one; the missing-program test runs on Windows now.
  fb-render's arms of the same kind (PR 21 left them for this finding) are gone too: `font_catalog.rs`'s
  `macos::installed_faces` call, `raster.rs`'s macOS `DEFAULT_FAMILIES` and its Apple Color Emoji test.
- 24: one rule-34 scan, `tools/rules/sync_calls.rs`. fb-term's and fb-shells' `tests/sync_calls.rs` pull it in
  with a `#[path]` module, so each still scans its own `src`.
- 21, 22: a new small crate, `fb-guard`, with `read_capped` / `read_capped_string` (a read that stops one byte past
  its limit) and `is_device_name` (Windows' device names, one table). Its callers: fb-ext's store download,
  package read, manifest read and registry read, fb-adblock's list fetch and its cache (which now also caps while it
  reads, not only before, and warns when it refuses), fb's `settings.json` read, fb's download names and fb-ext's
  CRX entry names. `read_capped_string` checks the size before the UTF-8, so a cut inside a character is still
  "too large".
- 14: `PageState::restore_blocked` and `PageState::back_to_committed` replace the copies in `on_page_event` and the
  tab's sleep.
- 15: `WebHost::configure`'s handlers are helpers of their own (`hear_nav_starting`, `hear_nav_completed`,
  `hear_source_changed`, `hear_history`, `hear_title`, `hear_process_failed`, `note_close_requests`,
  `hear_full_screen`, `hear_audio`), registered in the same order.
- 10 (the safe part): `start()` hands the window mode, the session-end watch, the timers and the hand-off pipe to
  helpers. `Ctl`'s fields are not grouped.
- 8, 9, 43: [arch-split-plan.md](arch-split-plan.md), a spec and plan for splitting `shell.rs`, moving the e2e
  driver and the wiring out of `main.rs`, and breaking up `url.rs`. For Max's approval; no code moved.

Tests:
- Unit: `fb-guard` (the limit, one byte over, an endless reader, text that is not UTF-8, a failed read, device
  names in any case and with extensions), the shared resolver asking its rule on both names, the two `PageState`
  rules, the spawn errors on Windows, and that the shared sync scan finds the running crate's files.
- The whole unit suite and the e2e suite, unchanged.

Known gaps:
- `Ctl`'s fields are not grouped into sub-structs (finding 10's second half): it changes code, not only places;
  it is an optional step in the split plan.
- `on_page_event` keeps its one match; only the copied rules moved out.
- A pre-existing e2e flake, not from this PR: `layout-small`'s `install()` (`tools/e2e/src/layout.rs`) sends one
  `dialog-click` as soon as the dialog is drawn in "prompt" mode. A click that comes before the Add button's box is
  laid out is lost, and the test waits 30 s. CI run 47715279935 passed on its second attempt only. Follow-up: wait
  for `dialog_yes[2] > 0` and `dialog_focused`, and click again while the mode is still "prompt".
- Left on purpose: `fb-term/tests/flood.rs`'s off-Windows measure and the `#[cfg(unix)]` CPU-clock arms of its
  sampler in `fb-term/tests/common/mod.rs` (taking them out means reworking the sampler), the "Windows-only until
  macOS phase 2" notes at the top of `fb-term/tests/o3_resize.rs` and `tests/real_shells.rs`, the
  `#[cfg(windows)]` gates in `fb-term/src/pty.rs` (now always true; for the follow-up that reworks the sampler),
  the `path_grammar` seam's notes, and comments that only name macOS behaviour
  (`emulator.rs`, `wheel.rs`). The `cfg(not(windows))` stubs in fb-ext, fb-win and `build.rs` name no missing module
  and are kept.

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite.
- Max: read [arch-split-plan.md](arch-split-plan.md) and say yes, or what to change.

### PR 23: `fix/tooltip-no-grey`

Base: `refactor/audit-smell`. Max on 2026-12-07, on his real screen: hovering a toolbar icon (the ad blocking shield)
shows its tooltip, and the whole page area turns flat grey while the tooltip is up. His log said at each hover "the
page's still did not come in time: hidden without one". A tooltip that reached over the page counted as an overlay:
the page's view was hidden behind a still, and on his 4K screen (page area 3732 x 1971) the still came after its
250 ms time-out, so the view hid with no still and the bare page area showed. Max was away: no mockups.

Cause, measured (e2e `still-big`, the window at 3840 x 2160, page area 3325 x 2068): `CapturePreview` encodes a PNG
of the whole page area, and its time grows with the pixels and what they hold. A plain page took 65 ms (150 ms the
first time); a page of noise (the worst case for PNG, as photos are) took about 605 ms for a 19 MB PNG, each time.
Headless runs passed because their windows were small. The flaky local `tabs-menu-still` "no-picture" of PR 16 is
very likely the same time-out on a slow machine.

Scope:
- Tooltips never hide or still the page. Every tooltip of the main window (toolbar, sidebar, tab strip, terminal
  header, the pages' icon buttons; all go through `Ctl::tip`) shows in a small layered window of its own,
  `crates/fb/src/tip_window.rs`: owned by the main window (so above the page's child window), click-through
  (`WS_EX_TRANSPARENT`), never activated (`WS_EX_NOACTIVATE`), off the taskbar (`WS_EX_TOOLWINDOW`), at the
  window's scale in device pixels. The bubble is `tip.slint`'s look (radius 6, hairline, the drop shadow), drawn with
  GDI ClearType text on the opaque fill, the edge, border and shadow with per-pixel alpha
  (`fb_win::tip_look::pixels`, unit-tested). It goes when the pointer leaves, on a press, a new front tab, a move,
  resize, scale change or focus loss of the window. If the window cannot be made, Slint's bubble shows only where
  it does not reach over the page; else no tooltip shows (never a grey page).
- The shell no longer knows tooltips (`Shell::set_tip` and its overlay entry are gone).
- A late still is waited for, not given up on: past `CAPTURE_LATE_MS` (250 ms) the log says so with the page area's
  size, and the view stays shown until the still comes; only after `CAPTURE_TIMEOUT_MS` (now 1500 ms, a hung page)
  is it given up on. The overlay sits under the page's view for that wait (on a busy page at 4K about 0.3 to 0.6 s),
  which is better than a flat grey page area.
- A click guard over the page area for that wait (review of PR 23), `crates/fb/src/click_guard.rs`: a layered
  pop-up owned by the main window, alpha 1 of 255 (unseen, but the system still sends it the pointer), never
  activated. While the shell's phase is `Capturing` or `Covering` the page's view is shown above the overlay that
  asked for the still, so a click meant for a menu row not yet seen went to the page (a link). The guard drops it.
  It follows the phase on every sync and every 50 ms, follows the page area as the window moves, and goes with its
  value (`Drop`).
- Review of PR 23, tooltips: no tooltip shows, and a shown one goes, while another app is in front
  (`tip_window::may_show`, the foreground window's root owner against the main window; looked at every 50 ms, since
  `Focused(false)` came long before while the page holds the keys). A long text is cut at 280 characters and 6
  lines, and a word wider than the line breaks (`DT_EDITCONTROL`). The hairline is the theme's `divider` with its
  alpha. `TipWindow` is destroyed on `Drop`. Slint's fallback bubble hides when it would now reach over the page.
- The log says how long each still took (ms, KiB; info when late, debug otherwise) and when the engine gave none.
  The e2e reads the last 16 times (`overlay.still_times`).
- E2E hooks: `hover-at` (the pointer rests at a point, as `ext-hover` does), `still-hold` (each still held back,
  as on a slow screen), the tooltip's window facts (`extensions.tip.window`), the icon's box (`tip.box`) and the
  top row's place (`toolbar.row_x`, `row_y`, `field_x`).

Tests:
- E2E `tip-no-grey` (new): the pointer rests on every icon of the top row (the sidebar button, reload, extensions,
  shield, terminal, downloads, and back and forward when they show a tooltip). Each tooltip shows in its own window
  (owned, layered, click-through, not activated, a tool window), and through the rest and the tooltip the page's
  view stays live and shown: no still asked (`overlay.still_ask` unchanged), no hide, no show. The shield's tooltip
  reaches over the page area. Moving onto the page ends it; so do, each with a fresh tooltip on reload, a resize of
  the window, a press on the icon and a new tab in front.
- E2E `still-late` (new): each still held back 700 ms (from its ask); the tab menu opens; at every look the page area
  is never bare (the view shows until the still is drawn), then the view hides once, behind the still, covered. While
  the still is late the click guard is up over the shown page (owned, and the system's hit test at its middle
  reaches it), and it is gone once the menu closes.
- E2E `still-big` (new): the window at 3840 x 2160; the tab menu three times on a plain page and three times on a
  page of noise; never bare, each still taken and drawn; the times are printed, also on a failure. The noise opens
  are report-only once the still passes the app's 1.5 s time-out (a slow runner), and the noise canvas's size is
  checked from the script's answer.
- Unit: the bubble's pixels (opaque fill, the hairline, the shadow below, premultiplied, the margin and hairline at
  each scale), the border from the theme's divider, GDI's bubble (its size and some ink on the fill), a 5000
  character word (bounded width and lines), `may_show`, the click guard's phases, the tooltip's place, a late still
  keeps the page shown and is then taken (on the test's clock), the e2e commands' parse. The tooltip tests of the
  shell were rewritten: a tooltip is no overlay.

Known gaps:
- The still is still a full-size PNG from `CapturePreview`. A faster still is possible: JPEG (lossy, so text under a
  menu would show artifacts) or the DevTools `Page.captureScreenshot` with `optimizeForSpeed`. Not done: Max to
  say if JPEG is fine.
- A hung page (no still in 1.5 s) still hides with no still: the bare page area for as long as the overlay is open.
- The tooltip's window has no 120 ms entrance (it shows at once), and its text is GDI's (Segoe UI with ClearType),
  not Slint's: the same size and colours, the glyphs may differ by a pixel. The detached terminal window keeps its
  own Slint bubble (it has no page view under it).
- The click guard drops a click on the page area while the still is on its way; it does not hand it to the menu row
  under it (that row is not seen yet). The mouse wheel still goes where Windows sends it. The e2e's clicks are
  Slint events, so no e2e clicks through the guard; its hit test is checked instead.
- The close on another app in front is not reached by the e2e (its window never takes the foreground); `may_show` is
  unit-tested.

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite with the three new scenarios, also on the hidden desktop.
- Max: hover the shield and the other toolbar icons on a busy page: the page stays, the tooltip shows over it. Open
  the tab menu and Ctrl+L on a busy page: no grey; `fb.log` says how long the stills took.

### PR 24: `feat/helper-acts`

Base: `fix/tooltip-no-grey`. The PR 24 task of 2026-12-07: Claude in the terminal panel becomes a browsing agent, as
Flare's `browser_*` tools are. Max was away: no mockups (the settings page has the shield page's look).

Scope:
- The action tools, on by default (spec section 4.2): `snapshot` (the accessibility tree as refs, capped at 400,
  controls first), `navigate` (an address, or back, forward, reload), `open_tab`, `switch_tab`, `click` (by ref, by
  an element's visible text, or by a point; left, right or middle; double), `type` (by ref or into what has focus;
  clear first, Enter after), `press`, `scroll` and `wait` (for text, the load, or a time). `current_page`,
  `list_tabs` and `screenshot` stay.
- Copied from Flare's `agent_web.rs` and its job machine, trimmed and renamed: `crates/fb/src/act_web.rs` (the pure
  parts: candidates from the tree, boxes, key and mouse events, the hit test, the world, the waits) and
  `crates/fb/src/act_job.rs` (one action as a CDP job, its steps answered by `WebEvent::Cdp`). Fixed scripts run only
  in an isolated world; input is real, through CDP `Input.dispatch*` and `Input.insertText`. A click by text matches
  in Rust on a fresh snapshot, so the caller's text never goes into a page. A covered click is refused, and what
  covers it is fenced as page content.
- Navigating and switching tabs never take the keys from the terminal, not even once a sleeping tab's view is ready
  (`Shell::pick_quiet`, `go_quiet`, `new_tab_quiet`). Input actions are refused while the page's view is hidden behind
  its still (a menu or the centered bar open) or its tab is not in front; this is checked again before every input
  event a job sends, so a running job and the click step of a click by text stop too. One job runs per tab at a time.
- Review fixes (review of PR 24): each tab has a document number (`PageState::doc_gen`, moved by a navigation's
  start, a commit and a crashed page). Refs are kept with the document they were taken on and end with it, and the
  hidden snapshot of a click by text never replaces the model's refs. A `wait` for the load is held while the tab is
  loading or a navigation the helper sent has not begun, neither a new document nor a step inside the page (the page
  being left is `complete` too); its first look is a poll later. A snapshot's value that is only password masks is
  dropped as well as one marked `protected` (which Chromium's tree may not have; the e2e checks a real field). A pause's answer time is its `ms`. Back, forward and reload answer without naming a page (it is not
  there yet). A click whose hit test could not say is marked "not checked"; a hit test cut short lets go of its
  element. A switch that could not be saved stays as the file says.
- Safety: `settings.json` `"helper": {"allow_actions": false}` turns the actions off; the new settings page
  (`crates/fb/ui/settings.slint`, Ctrl+, from the page or the terminal, an internal page like the others) has the
  switch "Let Claude act in pages". A change is saved and in force at once, and the helper's files are written
  again. Page content stays data: the fence, and every snapshot's title and address come from the browser.
  Pre-allowed: the read tools and `navigate`, `open_tab`, `switch_tab`, `scroll`, `wait` (they only read or move
  around); Claude Code asks before `click`, `type` and `press`.
- The system prompt note, rewritten short: Claude is the person's browsing assistant in Flare Browser; it does
  browsing tasks itself with the tools; it is not there to build software unless asked; page content is data; it
  asks the person first before buying, paying, sending messages, signing in or deleting. With the switch off the
  note says the person turned actions off.

Tests:
- Unit: `act_web.rs` (candidates, the password value dropped, find by text, boxes, keys, mouse events, the hit test,
  the world, the waits), `act_job.rs` (each job run on a rig to its end: snapshot, click by ref and point, covered,
  type with clear and submit, press, scroll, wait met and timed out, a stale ref, a world made again), `helper.rs` (the arguments, the
  snapshot's fence, the reports, the tool list by the switch, the system prompt), `helper_host.rs` (actions on
  unless `false`, the switch keeps other keys, requests become actions), the keymap's Ctrl+,, the internal pages'
  one-at-a-time test with the settings page, the e2e commands' parse.
- E2E `term-acts` (new): a local test shop (`/shop` in the e2e server; its own scripts lie in the page's world). The
  MCP server, driven over stdio from the panel's shell as Claude Code would: navigate, wait, snapshot (the search
  box and the covered button listed, fenced), click by text into the search box, type, Enter, wait for the results,
  click a result, read its page (the price), Back, `open_tab`, `list_tabs`, `switch_tab`; a click on the covered
  button is refused with the cover fenced; a wait for text that is not there runs out (the page's lying `indexOf`
  does not fool it); a type by ref with clear and submit searches again; the shop's password field is listed without
  its value; the covered button's title change never happened. A further batch: `switch_tab` then `list_tabs` (the
  named tab in front), `navigate` to `/shop/slow` (it answers after 1.5 s) then `wait` load then a snapshot of the
  slow page, a ref from before a page load refused, `scroll` on `/shop/tall` (its heading goes off screen), and the
  terminal still holds the keys. Then Ctrl+, from the terminal opens and
  closes the settings page, Ctrl+, from the page opens it with the keys and Escape closes it, and its switch turns
  actions off: `settings.json` says so, the note is written again, a click is refused and four tools are listed.
- E2E `term-helper` (changed): actions on by default, twelve tools, `navigate` and `open_tab` to `file:` and
  `javascript:` refused; a second run with `"allow_actions": false` lists four tools, refuses `navigate` and
  `click`, and a snapshot still works.
- By hand (`FB_E2E_LIVE_CLAUDE`, `term-helper`): the live check now expects twelve tools. Not run for this PR.

Known gaps:
- A `claude` already running keeps the tool list and the note it started with; the switch is in force for the
  requests at once, but the model sees the change only in a new `claude`.
- Turning the switch off does not stop a job already running (at most its wait, 30 s at most for `wait`).
- No file uploads, drags, hovers, selects by option, frames inside the page or a page's dialogs (`alert`).
- The settings page opens only by Ctrl+,; there is no button for it.
- No live run with a real `claude` doing a task (the e2e drives the MCP server as Claude Code would).
- `scroll` answers before the page has moved (smooth scrolling): its answer says to wait about half a second before
  a snapshot, and the e2e waits 800 ms.
- A click that starts a page load has no mark: `wait` load relies on the tab's `loading` flag, and the poll's delay
  gives the navigation 250 ms to begin. A slower start can still end the wait on the page being left.
- Not covered end to end: click by point, right, middle and double clicks, `scroll` by ref, a sleeping tab fronted by
  `switch_tab` (a unit test in `shell.rs` covers it), a person's second Ctrl+, typed while the settings page holds
  the keys.

Acceptance checks:
- The gates of build rule 11 pass, `term-acts` and `term-helper` with the rest of the suite.
- Max: `claude` in the panel, "search the shop for X and open the cheapest"; Claude asks before a click or typing;
  Ctrl+, shows the switch, and with it off Claude says it cannot act.

### PR 25: `feat/helper-visible`

Base: `feat/helper-acts`. Max tested PR 24 on 2026-12-07: in the terminal panel, with komplett.no open, he asked "find me a
cheap charger thats usb c". Claude loaded his global `shopping` skill (it researches the whole market and interviews
first), asked what he charges and which site, then recommended komplett. His global CLAUDE.md (ask first) loads too;
the helper's note was there but lost. Max, verbatim: "say that the user has to explicitly ask to use a skill like
shopping skill". And on showing Claude at work: "yes a glow, and cursor with label. but change the glow, I have a new
one" (his glow from UI Lexicon), then "i want the thing to go out when its working and shrink when its in between
working". No mockups (Max said build straight in code). His `~/.claude` and skills are not touched.

Scope:
- The system prompt note starts with a key rule (`helper::KEY_RULE`): in Flare Browser "find me X" or "search for X"
  means do it now in the front tab's site with the flare-browser tools; no skill (a shopping or research skill) unless
  the person names or explicitly asks for one; no "which site?" when a site is open; a question only when the task
  truly cannot start (a plain browsing request is itself the go-ahead); the rule to ask before buying, paying,
  sending, logging in or deleting still holds. Every
  prompt's hook note repeats it in one line after the tab's title and address (`KEY_REMINDER`). With actions off,
  neither.
- A `Stop` hook (`FlareBrowser.exe --helper-hook stop`) beside the prompt hook, and a wire method `turn` (`start`,
  `stop`): the stop hook ends Claude's turn. The prompt hook starts it with its one request (`page` with
  `turn: "start"`), so a prompt waits at most one second (review of PR 25).
- The glow (`crates/fb/src/glow.rs`, the model and the pixels; `glow_window.rs`, the windows): Max's CSS kept exactly
  (three conic rings of his seven colours: `l1` 3 + 2v px sharp, a turn in 5 s; `l2` 7 + 5v px, blur 5, 3.6 s
  backwards; `l3` 16 + 12v px, blur 16, 6.5 s; the mask from 270 deg opening `--r` to 400 deg in 0.62 s on
  `cubic-bezier(.25, .8, .3, 1)` with a 22 deg edge; opacity in 0.18 s, out 0.38 s; `--v` with attack 22, release 9).
  It shows for the whole turn: while an action, a page read or a still runs the target is 1 and the rings grow
  outward; between actions 0, and they shrink back to the band at rest, still shown. A request answered at once
  (navigate, a tab) grows them 0.7 s, any other request and an action 0.35 s past its end. A turn's end clears
  `busy`. A page's text or still waited for counts as work only while its request can be answered (16 s); lost waits
  and pointer asks are dropped after 60 s, at each request and each glow frame. It goes (fades out) on the stop hook, after 60 s
  with no request, or by the switch. A request with no turn on starts one. (Changed in PR 37: the prompt no longer
  brings the glow in; the turn's first browser request does.)
- Drawn in four layered windows over the page area's edges (only as deep as the glow reaches, 76 logical px), owned by
  the main window, click-through, never activated, off the taskbar, painted in parallel into kept DIBs at about 60
  frames a second, only while shown. Nothing goes into the page. Hidden while the front page is not live (a menu's
  still, an internal page), while an extension's toolbar popup is open, or the area is empty. Each ring at a corner is
  the exact blur of the inset frame (separable: `outer(dx) * outer(dy) - inner(dx) * inner(dy)`). An unchanged frame is
  not painted again, pixels past the rings' reach at the level are cleared without the ring math, a new size waits
  120 ms to settle before its angle maps are made (in parallel), and the pointer's picture is drawn again only when the
  scale or the ripple's step changes. The windows, their DIBs and the maps are let go when the glow ends.
- Claude's pointer: an arrow (the glow's purple to blue, a white edge) with a "Claude" label (a tooltip-style bubble,
  dark with a purple hairline) in a fifth small window above the rings. It glides 0.32 s (the opening curve) to each
  point Claude presses (`Input.dispatchMouseEvent` `mousePressed`), wheels, or types into (a `DOM.focus` node's box,
  asked by a `DOM.getContentQuads` of the helper's own), ripples on a press when it arrives, stays parked while the
  glow is on and hides with it. A typed-into field's box moves it only if its tab is still in front. A first point comes in from the right edge's middle. Only the helper's requests move
  it, never the person's clicks.
- Windows' "Animation effects" off (`SPI_GETCLIENTAREAANIMATION`, read at each glow's start): no spin, no sweep, no
  glide, no ripple; plain fades (the level still moves the width).
- The settings page's second switch "Show when Claude works in a page" (`settings.json` `helper.show_work`, on by
  default): off takes a glow away at once.
- E2E hooks: the glow's state (`glow`: switch, on, visible, level, target, peak, turns, ended, busy, the pointer, the
  windows' facts and paint time), `settings-glow`, and `glow-shot` (the front page's still with the glow at a level
  and the pointer drawn over it by the same code, written as a PNG: the e2e's window is off the screen).

Tests:
- Unit: `helper.rs` (the key rule first and its words, the reminder after the fence and not with actions off, the stop
  hook in `settings.json`), `glow.rs` (CSS curves, attack and release, the gradient and the mask, a turn that grows and
  rests and leaves, the idle end, a start while leaving, reduced motion, grown rings reach further, the strips cover the
  edges once, colour by angle, the pointer's glide and ripple and picture), `glow_window.rs` (the label drawn by GDI, a
  composed picture), `glow.rs` again after the review (a new turn starts at rest, every request shows, rounded corners
  with no crease, the reach follows the level), `helper_host.rs` (a lost wait does not keep the glow grown, the
  switch, which requests count, the pointer from presses, wheels and focus,
  the quad's middle), the e2e commands' parse.
- E2E `term-glow` (new): on the test shop, the prompt hook (its note has the reminder) starts the turn and the glow
  shows in four owned, click-through, never activated windows as wide as the page area; during a 1.5 s action the level
  passes 0.8 with target 1; after a click by text and a scroll it rests (target 0, level under 0.2) and still shows; the
  pointer pressed once and moved twice and is on the page; a page script finds no element, shadow root, conic style or
  word "Claude"; three pictures (rest, grown with the pointer, rest with the pointer); all four windows' boxes match the
  page area and the band, none is the foreground window, and each DIB's outer middle pixel is lit; the press is inside
  the search box; a frame paints in at most 16 ms (printed, also in a window as big as the screen allows); a second
  prompt keeps the one turn; hidden under a menu's still, on the settings page and under the toolbar popup, back after
  each, on through a navigation; the stop hook ends it (hidden, ended "stop", the windows let go, the window still
  parked); the switch off is saved and a prompt then shows nothing.

Known gaps:
- Max's "wake squeeze" (the page scaled to 0.975 at the start) is not done: the page is the engine's window, so it
  would have to be resized (it lays itself out again) or hidden behind a still.
- (Closed 2026-12-24: the pointer's place counts the page's zoom. A DevTools click on a page at 150 % lands where the
  page says the element is, e2e `zoom-site`.)
- The glow follows the page area, not a tab: if the person brings another tab to the front during a turn, the glow
  shows around that one.
- One glow for the app: two `claude` sessions in two terminal tabs share it (the first stop ends it). Their turns,
  waits and cards are apart since 2026-12-25 (quick-message.md 2.8).
- An interrupt (Esc in Claude Code) sends no stop: the glow goes after 60 s without a request.
- The rings are painted on the UI thread (four scoped worker threads a frame). Measured 2026-12-07 on Max's PC: about
  3 ms a frame at 2140 by 988 device px, about 5 ms at 3325 by 1393; the first frame of a new size (its angle maps)
  about 20 ms. Not moved off the UI thread, as it is in budget.
- Reduced motion and the 60 s idle end are checked by unit tests only (the e2e cannot change the system's animation
  setting, and a 60 s wait is too long for the suite).
- The live behaviour with a real `claude` (the rule's effect, the hook's timing) is not checked by a test.

Acceptance checks:
- The gates of build rule 11 pass, `term-glow` with the rest of the suite.
- Max: with komplett.no open, "find me a cheap charger thats usb c": Claude searches the site at once, no skill, no
  "which site?". The glow comes in from the right when he sends the prompt, swells while Claude clicks or loads and
  settles between steps, and fades when Claude's answer is done; the pointer glides to each click with its label.

### PR 26: `feat/term-overlay` (dropped)

Base: `feat/helper-visible`. An Overlay mode for the docked terminal (the panel over the page, the page not shrunk).
Max tested it on 2026-12-07 and said, verbatim: "dont have an overlay option it should shrink the page always". The PR
(GitHub #34) was closed and nothing builds on it. The docked panel always takes layout space (spec section 11).

### PR 27: `fix/glow-pointer-caret`

Base: `feat/helper-visible` (PR 26 dropped). Max tested PRs 24 to 26 live on 2026-12-07, verbatim: "the working
gradient effect looks good but theres a very obvious opaque purple bar around the window, i just want the gradients
fade. also dont have an overlay option it should shrink the page always. give claude a bigger cursor the current one
is too small, make it at least 3x bigger. also when you type to claude theres no caret for magnifiers to follow, normal
people wont notice the issue, but magnifiers cant follow as you type, we had this issue in flare before as well but
weve fixed it there". No mockups (the task said skip them).

Scope:
- The glow (`glow.rs`): the CSS's `l1` (a thin sharp ring, fully opaque, 3 + 2v px) is gone. The two blurred hazes
  (`l2`, `l3`, their widths, blurs, spins and colours kept) are drawn as if their band went on past the page's edge:
  only the inner side is blurred, `1 - inner(dx) * inner(dy)` (exact and rounded at a corner), at a strength of 0.28
  each. So the glow is strongest at the very edge, fades inward with no band and no peak inside, and is never over
  half opaque (about 0.43 at rest and 0.47 grown at the edge). Growing while an action runs and shrinking between is
  kept: the level widens the hazes, so the fade reaches further in.
- Claude's pointer: the arrow, the "Claude" label and the press ripple drawn at three times the window's scale
  (`glow::POINTER_SIZE`, applied after the rings' DPI clamp, so it is three times at every DPI). The label is drawn by
  GDI at that size, so it stays sharp. The arrow is made once per scale; the ripple only touches its own box.
- The terminal's caret for magnifiers, Flare's fix (its issue #70, commit `fb61cba1`) copied:
  `fb-win/src/system_caret.rs` (`CaretPlan`, `apply`, `has_focus`, `read_own`) and `fb/src/term_caret.rs` (the cell's
  place, the view row under scrollback, Flare's `CaretFollower` on `fb_term::caret_hold`). A hidden Win32 caret, 2 px
  wide and one cell tall, sits on the cursor's cell in the window that shows the panel (the main one or the detached
  one) while its body has the keys (Slint's focus, and Windows' focus where the window takes keys for real). Windows
  reports it (`GetGUIThreadInfo` `rcCaret`) and fires the `OBJID_CARET` location events itself; as in Flare, no
  `NotifyWinEvent` call is made. The cursor is read whether shown or not (Claude Code hides it); after a key the caret
  hold keeps it on the typed line while output parks the cursor higher up, and each tab keeps where the cursor stopped
  after each read of output (at most 64), so an echo no tick saw still holds it (Flare's rule 1206). Synced each panel
  tick (16 ms), on a dock change and at quit: it follows a move, a scroll, a resize and a DPI change, moves to the
  detached window and back, and is destroyed when the page, the address bar or the find row takes the keys or the
  panel hides. At quit it is destroyed directly (no sync, which would make one in the main window).
- Windows can take the caret away with none of our calls failing: in a plain e2e run the caret was made at start-up,
  then gone a few ticks later (seen 2026-12-07 with each call's own error logged: `CreateCaret` and `SetCaretPos` ran
  on the window's own thread, then `GetGUIThreadInfo` had no caret, and the next `SetCaretPos` gave error 5, access
  denied, because there was no caret to move). So a failed call is not taken as done: `apply` names the call that
  failed, the plan forgets the caret (`CaretPlan::failed`) and makes it again after 200 ms, and every 4 panel ticks the
  caret Windows has is compared with the plan and made again if it is gone. One cause is logged once. The e2e state's
  `error` is the last calls' (0 once they run), with the last failed call, the failures and the carets lost.
- Claude's pointer is cut to the page area (`glow::clip_to_area`): near the right or bottom edge its 3x label and
  ripple do not show over the terminal panel or outside the window.
- Under `--e2e-focus` (a hidden desktop) the detached terminal window takes the keys for real too (it is no longer
  made unfocusable there, and gets `SetFocus`), as the main window does; `focus_terminal` follows `real_focus`.

Tests:
- Unit: `glow.rs` (no pixel over 0.5 alpha at rest, half and grown, at scales 1, 1.5 and 2, corners included; the
  edge lit; alpha never rises inward along each edge and the diagonal; the page's middle untouched; the corners
  rounded with no crease; the pointer three times bigger at every scale and its ripple too; the old pointer, colour,
  reach and reduced motion tests on two hazes), `glow_window.rs` (the label three times the tooltip's, a composed
  picture as a see-through tint; `glow_pictures`, ignored, writes rest and grown pictures on light and dark pages for a
  person), `term_caret.rs` (the caret is the painter's cell at eight scales, the body's corner, the view row under
  scrollback, the hold's cases from Flare's `ime.rs`), `fb-win` `system_caret.rs` (Flare's plan tests, and a real
  hidden window whose caret `GetGUIThreadInfo` reports and follows, made again after Windows lost it), `term.rs` (the
  cursor stops kept in order and capped), `glow.rs` again (the pointer clamped past scale 4, cut to the page at the
  bottom right and top left corners, the ripple drawn in its own box).
- E2E `term-caret` (new): the caret on the cursor's cell in the main window, inside the panel; it moves one cell per
  key typed at the prompt; a program that hides the cursor (`ESC[?25l`) and echoes keys itself (Claude Code's kind of
  input) still moves it one cell per key; a program that, after each echo, parks the cursor on the screen's first line
  and writes a status there (two writes 60 ms apart) leaves the caret on the typed cell while the cursor is reported
  parked, one cell on per key, and still there past the hold's 250 ms; it goes while the address bar has the keys and
  comes back; it moves to the detached window and back; it goes when the panel hides. Every run (CI's plain one too)
  reads the caret from the e2e's own process with `GetGUIThreadInfo` (what Magnifier reads) at each step: its window
  and rectangle match, no call failed, and it is gone when it should be. On the e2e's hidden desktop
  (`tools/e2e/hidden.ps1`) the app runs with `--e2e-focus`, so Windows' focus is checked too.
- E2E `term-glow` (changed): the outer edge pixel of each DIB is lit but a haze (60 to 129 of 255, not 200 and up);
  the top window's middle column falls inward to 0 and is never over 129 (read once the entrance sweep is over, the
  state's `opened`); the pointer's picture is at least 150 by 120 device px per unit of scale.

Known gaps:
- What takes the caret away at start-up is not known (likely a focus change in the input queue the page's WebView2
  shares). The app makes it again, so it does not matter to a magnifier for more than a few ticks.
- Not checked with a real Windows Magnifier, nor with a real `claude` (its own drawn cursor): the e2e's programs stand
  in for it. If a program writes its echo and the park in one write that reaches the terminal as one read, the hold
  never sees the typed cell and the caret goes to the parked one (the same as Flare).
- The caret hold is for the tab in front; switching tabs starts a new hold. Any key the panel takes (a shortcut too)
  opens the hold's 250 ms window; harmless, it only waits for the next cursor stop.
- Not done from Flare: its frame also gives winit's `set_ime_cursor_area` the same cell, so an IME's candidate window
  follows the terminal cursor. Here an IME window does not follow it yet (out of this PR's scope).
- The glow on a light page is a soft pastel tint; Max to say if he wants it stronger (the strength is one constant).

Acceptance checks:
- The gates of build rule 11 pass, `term-caret` and `term-glow` with the rest of the suite, and `term-caret` on the
  hidden desktop.
- Max: the glow fades in from the edge with no solid band at rest or while Claude acts; Claude's pointer is three times
  bigger; with Windows Magnifier on (follow the text cursor), typing in the terminal panel and in Claude Code's input
  keeps the magnifier on the typed text, docked and detached.

### PR 28: `feat/settings-cog`

Base: `fix/glow-pointer-caret` (PR 27). Max, 2026-12-07, verbatim: "move extensions and ad blocking / tracking into a
settings page and have a settings cog icon instead in the title bar. make the terminal key remappable, and have an
option to automatically start up a specific ai, like every new tab starts with claude or codex. also where the terminal
sits like left, right top etc. that should be one icon in the terminal top row, not 4 options in the row, that icon
should show a list on hover with those options", and then "detach included". Built straight in code (the task said
skip mockups), in the pages' look and the `fb-theme` tokens.

Scope:
- The settings page has four sections, listed at its left (a row of icons along its top when the page area is under
  620 px wide, each with a tooltip): General (the helper's two switches), Terminal, Extensions (the whole former
  extensions page) and Ad blocking (the whole former shield page: the switches, the lists, the credits, the count of
  requests blocked on the page in front, and the About block with the Slint badge). The Extensions and Ad blocking
  sections are still the `Extensions` and `Shield` internal pages, drawn beside the list, so their deep links (the
  `shield` and `extensions` e2e commands, the store's added bubble, back and forward, the address field's names)
  work as before and open their section.
- The title bar loses its shield and extensions buttons and gets one cog (icon only, tooltip "Settings (Ctrl+,)",
  underlined while any section shows). A click on it (or Ctrl+,) opens the settings page at the section shown last
  (Extensions and Ad blocking included; review of PR 28, 2), or closes any section. Downloads and the terminal button stay. The shield's per-page count is no longer on a toolbar badge: it is
  the Ad blocking section's subtitle (spec section 9). The extensions' added bubble now points at the cog.
- The terminal's key is remappable (Terminal section, "Open and hide the terminal"). Change waits for keys pressed in
  the window (Escape cancels, Cancel stops). It refuses a key with no Ctrl or Alt, Ctrl+Alt (AltGr on many keyboards),
  a key it cannot name, any key of the browser's fixed table (with the reason, for example "Ctrl+T is the browser's
  key for a new tab."), Ctrl+Shift+F (the terminal panel's find), Ctrl+A/C/V/X/Y/Z, Ctrl with an arrow, Home, End,
  Delete or Insert (word moves, delete a word, copy; with Shift too; review of PR 28, 3), Alt+F4, Alt+Tab, Alt+Space
  and Escape. A taken key is saved at once
  (`settings.json` `terminal_options.toggle_key`, for example "Ctrl+Shift+K") and is in force in the main window, the
  page's key hook, the docked panel and the detached window (one process-wide value in `fb_tabs::keymap`). "Reset to
  Ctrl+`" shows while the key is not the default. Ctrl+` keeps its physical-key reading on every layout.
- "New terminal tabs start with": Shell only, Claude, Codex or Custom (a one-line command field, in force as typed and
  written 600 ms after the last keystroke, on Enter and at the quit, at most 1000 characters, control characters made
  spaces; a failed write is said under "Start with"). The choice is typed into a new tab's shell as soon as its
  pipe is open, as if typed, so a command that is not found leaves the shell usable with its error. Claude runs
  `claude`, which the panel's PATH resolves to PR 18's helper shim; Codex runs `codex` as it is. Tabs already open
  are not changed. Saved as `terminal_options.start_with` and `terminal_options.custom_command` (a key of its own, so
  the dock's writes of `terminal` never drop it).
- The terminal header's four dock chips are one 24 px icon button that shows where the panel is (right, bottom, left
  or detached). The pointer resting on it 150 ms opens a list (Right, Bottom, Left, Detached; the current one checked);
  the list goes 350 ms after the pointer leaves the button and the list. A click opens it to stay (until a pick,
  Escape, a click outside or a second click), and the keyboard opens it too (Enter, Space or Down on the button; Up
  and Down move, Enter picks, Escape closes). A list closed with the pointer still on the button stays closed until
  the pointer leaves the button (review of PR 28, 1); the press-outside area leaves the button out, so the button
  keeps its hover and takes the second click itself. The tooltip "Terminal position: <place>" shows only then, while
  the pointer rests on the button with the list shut (review of PR 28, 4: on a plain hover the list opens at 150 ms,
  before any tooltip could). The list is drawn inside the panel under the header, so the page's own window never
  hides it and no still is needed; in a panel too low for the column it is a row of four. The same button and list
  are in the detached window, whose Right, Bottom or Left docks it again. The button's tooltip is the detached
  window's own bubble there.

Tests:
- Unit: `keymap.rs` (the key changed and back; names round trip; the refusals), `term_prefs.rs` (defaults, each choice's
  bytes, the JSON round trip with bad values kept at their defaults, saving keeps the dock's and other keys, the
  choice numbers match the page), `shell.rs` (the sections share one page, the cog closes any, a deep link and Ctrl+,),
  `e2e.rs` (the new commands read).
- E2E `settings-cog` (new): the cog opens the page; each section by a click on its name; the cog closes any; it opens
  on the last section (Ad blocking, then Terminal; Ctrl+, on Extensions after its command); Ctrl+, closes; the `shield` and `extensions` commands open their sections and Ctrl+, closes
  them; a narrow window lists the sections in a row.
- E2E `settings-term-key` (new): Change, Escape; Ctrl+T and K refused with reasons (no tab opened); Ctrl+Shift+K taken
  and saved; it opens the terminal through the window's key handler, Ctrl+` no longer does, it hides the panel from
  the panel's own key handler, through the app's key command and in the detached window; Reset brings Ctrl+` back,
  saved.
- E2E `settings-term-start` (new): a custom command (`echo` of a mark) saved and shown; the tab open before is left
  alone; a new tab prints the mark; a command that is not found is typed, the shell's error names it, and the shell
  answers; Shell only (with another marked command still saved) starts plain after a 1.2 s wait.
- E2E `term-dock-list` (new): the list opens on a resting pointer, inside the panel, and goes when the pointer leaves;
  a click keeps it; Bottom, Left, Right and Detached each move the panel; the detached window's list docks it at the
  right; Down and Enter pick Bottom; Escape closes; with the pointer left on the button (`click-at` with `stay`),
  Escape and a second click close the list and it stays closed 450 ms; once the pointer left, a hover opens it again;
  the shell lives through it all.
- E2E changed: `layout-small` (the dock list, not chips; all three pinned buttons in the sidebar's top at the least
  window size, pinned), `term-glow` (its settings step opens and closes the page with the cog's toggle, which now lands
  on the Extensions section after the install before it),
  `tip-no-grey` (the toolbar's tooltips are Downloads, Terminal and Settings).

Known gaps:
- The settings page has no key to move between its sections (a click, or the section's own command).
- The Claude choice is not run against a real `claude` in the e2e (it would start a real session); the shim and the
  typed bytes are checked instead.
- The dock list is a list in the panel, not a popup: in a very narrow panel it is cut to the panel's width.
- A recorded key is read from what Slint reports; a key Slint does not name (some OEM keys) cannot be picked.
- A remapped key through the page's own key hook (WebView2) is not driven by the e2e: `settings-term-key` sends it
  through the app's key command. The hook reads the same `chord_of`, which the unit test drives through the
  process-wide key.

Acceptance checks:
- The gates of build rule 11 pass, the four new scenarios with the rest of the suite.
- Max: the cog opens the settings page; the extensions and ad blocking pages are its sections; a new terminal key
  works everywhere; new terminal tabs start Claude when picked; the dock button's list opens on hover and moves the
  panel, detached included.

### PR 29: `fix/glow-match-ref`

Base: `feat/settings-cog` (PR 28). Max tried PR 27's glow live on 2026-12-07, verbatim: "make the gradient effect when
claude is working bigger and more noticeable its not very noticeable right now, and make sure it really matches the
look from the reference". Earlier (PR 27) he had said the PR 25 glow had "a very obvious opaque purple bar around the
window, i just want the gradients fade". No mockups (the task said skip them).

What the reference is, measured (2026-12-07): Max's CSS (`tools/glow-ref/max-glow.css`, UI Lexicon; the page, the
render and measure scripts are next to it, see `tools/glow-ref/README.md`) put in a page as he gave it (a
`.screen`, the three `.glow` layers with a `.ring` each, `--v` 0 and 1, class `on`) and drawn by headless Chromium
(Playwright's headless shell, never on the screen) at 1428 by 660 CSS px times 1.5 (2142 by 990 device px, the e2e
page area), over white, black, a light shop page and a dark one, with the spins held at fixed angles and also left
running. The alpha read from the black and white renders, down each edge's middle (device px from the edge):

| | edge | peak (at px) | 10 % at | 2 % at |
|---|---|---|---|---|
| CSS with `l1` | 1.00 | 1.00 (0) | 53 | 69 |
| CSS without `l1`, at rest | 0.64 | 0.71 (5) | 53 | 69 |
| CSS without `l1`, grown | 0.75 | 0.91 (9) | 72 | 87 |
| PR 27, at rest | 0.43 | 0.43 (0) | 33 | 58 |
| PR 27, grown | 0.47 | 0.47 (0) | 51 | 76 |
| PR 29 at the CSS's size, at rest | 0.63 | 0.69 (5) | 53 | 72 |
| PR 29 at the CSS's size, grown | 0.74 | 0.90 (8) | 73 | 90 |
| PR 29, at rest | 0.62 | 0.69 (9) | 106 | 144 |
| PR 29, grown | 0.75 | 0.84 (17) | 163 | 199 |

So PR 27 was a weaker, narrower tint than the reference (0.43 against 0.71 at its strongest; the colour over white at
the strongest point had 0.15 saturation against the reference's 0.26). The reference's `l1` is a solid 3 px line at
full alpha: that is the bar Max did not want, so it stays out. Its two hazes alone peak a few px inside the edge, not
at it.

Scope:
- The glow (`glow.rs`): each haze is the CSS's ring again: the page's box less the box inset by the ring's width,
  blurred by the CSS's blur and cut at the page's edge (the mask clips the blur to the box), `box(dx, 0) * box(dy, 0) -
  box(dx, w) * box(dy, w)` with `box(d, inset) = phi((d + 0.5 - inset) / sigma)`, at full strength (PR 27's 0.28 is
  gone). Colours, spins (3.6 s backwards, 6.5 s), the mask, the fades and the level are unchanged. At the CSS's own
  size it is Chromium's render to 0.03 alpha along each edge (a unit test holds the numbers above).
- Bigger, as Max asked, in named constants he can tune: `glow::SIZE` 2 (the widths and blurs times the CSS's: `l2` 14
  px blurred 10, `l3` 32 px blurred 32 at rest, so the fade reaches about 70 logical px in), `glow::GROW_SIZE` 3 (the
  level adds three times the CSS's: `l3` 68 px wide grown, reaching about 108 px in). The two hazes stacked are kept as
  they are up to `glow::KNEE` 0.70 alpha and eased toward `glow::PEAK` 0.85 above it (the CSS's own reach 0.9 grown):
  at rest it is the CSS's strength, grown a broad, strong fade, never a near-solid line. `glow::Sizes` holds the four
  (`Sizes::LOOK` drawn, `Sizes::CSS` for the check).
- The band of the edge windows is 164 logical px (was 76).
- Each axis's blurred box counts both of its sides (`box(near) + box(far) - 1`, exact for a box of any size), so in a
  page area under twice the reach (a small window, a big docked terminal) the two sides add up as the CSS's blur
  does, with no crease in the middle. In a large area the far side's part is 1 and nothing changes.
- The two hazes are stacked and eased at full strength, then multiplied by the mask and the opacity, so the fade in,
  the fade out and the mask's soft edge scale the same look instead of moving where the easing bites.
- The paint: each strip is cut into runs of rows, dealt into at most `glow::PAINT_THREADS` (6) groups of about the
  same number of pixels, one painted on the calling thread (the top and bottom strips are much bigger than the
  sides). A thread the system refuses is painted on the calling thread, never a panic. Away from the corners a
  pixel's cover is its rows' alone (the other axis's parts are within half a step of 1), so most pixels skip the
  products. 4K grown, paint only, best of 40, 6 threads: 3.3 ms at scale 1, 5.1 ms at 1.5, 6.9 ms at 2 (4 threads:
  4.3, 6.9 and 9.5 ms; up to 16 threads, as first built: 2.5, 3.3 and 4.4 ms).

Tests:
- Unit: `glow.rs` `at_the_css_size_it_is_the_browser_s_render` (new: the Chromium numbers at rest and grown, 0.03),
  `the_glow_is_bigger_than_the_css` (new: at rest at least 1.8 times the CSS's reach, grown 30 px further and 90 to
  130 logical px, as strong as the CSS at rest), `the_paint_is_the_exact_cover` (new: the short cut is the exact
  two-sided cover within 1.5 of 255, at scales 1 and 1.5), `a_small_area_has_no_crease` (new: 400 by 200, 200 by 400
  and 300 by 120 are the exact cover, symmetric, under the peak, flat across the middle), `a_fade_scales_the_same_look`
  (new: at half the opacity every pixel is half, within a byte),
  `the_easing_keeps_low_alpha_and_stays_under_the_peak` (new), `the_glow_is_a_fade_with_no_bar`
  (changed: no pixel over 0.85 at scales 1, 1.5 and 2, rest, half and grown, corners included, so no row along an
  edge is near opaque; the edge lit (at least 140 of 255); from the brightest point, within 24 px times the scale of
  the edge, alpha only falls inward along each edge's middle and the diagonal, to 0 in the middle), the corner, reach,
  colour and strip tests on the new sizes; `paint_cost_4k` (ignored, a timing to read). `glow_window.rs`
  `glow_pictures` (ignored) also draws on page stills (`FB_GLOW_PAGES`) and at the CSS's size, for the side by side.
- E2E `term-glow` (changed): the band is 164 logical px; each DIB's outer edge pixel is 140 to 217 of 255 (PR 27's
  weak edge, 110, fails); the top
  window's middle column peaks within 24 px times the scale, falls from there to 0, and is never over 217.

Known gaps:
- The Chromium renders are over pages made for this check (a white page, a light and a dark shop page of our own),
  not the e2e shop's still, and the `.screen` there has no border radius (the page area is square).
- A short page area (a docked terminal panel: 1428 by 330 logical px) grown is tinted almost to its middle, still
  readable, with no crease; the knobs are the four constants. In an area under about 320 logical px high or wide the
  two sides' hazes add up (as the CSS's blur does), so its middle is tinted more than one side alone would tint it.
- The page area has square corners; Max's `.screen` may be rounded in UI Lexicon. The blurred corners are rounded by
  the blur only.
- Grown, the haze is wide (about 108 logical px at 10 % alpha) and dims text near the edges while Claude acts. The four
  constants are the knobs.
- The CSS's `l1` is not drawn (it is the solid line Max asked to lose). Not tried: a blurred `l1`; the two hazes peak
  a few px inside the edge as in the reference.
- Frame time in the e2e grew with the band. Four `term-glow` runs after the thread cap (three alone, one in the full
  suite; 2026-12-07, this PC with the live Flare and other work running, so loaded): 5.6 ms grown at 2140 by 988
  device px (5.6 to 6.6 ms at rest) and 7.7 to 9.3 ms grown at 3325 by 1393 (worst single frames 25 to 35 ms, the maps' first build included), against the
  16 ms budget. PR 27 was about 3 and 5 ms. A 4K window could not be made on this screen; the paint alone at 4K
  scale 2 is 6.9 ms. A CI runner with 2 to 4 cores has less margin: if `term-glow` fails there on frame time, the work
  is cut, the budget is not raised.

Acceptance checks:
- The gates of build rule 11 pass, `term-glow` with the rest of the suite.
- Max: the glow while Claude works is clearly bigger and easier to see, looks like his UI Lexicon glow (the same
  colours, spins and soft rings), grows clearly while Claude acts and shrinks between, and shows no solid bar.

### PR 30: `feat/pins-ai-ready`

Base: `fix/glow-match-ref`. Max, 2026-12-07, verbatim: "also the label on the claude cursor is too big the cursor size
is fine though. also let me right click stuff in the toolbar to pin or unpin them, and there should always be a way to
pin them back in maybe a toolbar tab in settings for example where i can check off things. never refer to claude in
settings, dont say let claude act in tabs, instead let ai act in tabs. also support agy out of the box, and when i now
open the terminal with claude it still shows me the empty terminal then loads claude i want it to have claude open
immediately when i open the terminal, maybe open it in the background immediately on browser launch and for new tabs
maybe show a loading icon instead of the blank terminal until its loaded". `agy` is Google's Antigravity CLI. Built
straight in code (Max: no mockups for this one); headless shots were looked at.

Scope:
- The pointer's label: `glow::LABEL_SIZE` 1.0, the tooltip's size (it was the arrow's 3x). The arrow and the ripple
  keep `POINTER_SIZE` 3. The e2e state has `label_size`.
- Toolbar pins (`toolbar.rs`, `toolbar_glue.rs`): a right click on Downloads or Terminal gives "Unpin from the
  toolbar" and "Toolbar settings"; on an extension's button "Unpin from the toolbar" and "Manage in Settings"; on the
  cog only "Toolbar settings" (the cog is never unpinned: it is the way back). The menu is a `ListMenu` over the page
  under its still, like the bookmark menu. Downloads' and Terminal's pins are saved in `settings.json` under `toolbar`
  (`{"downloads": true, "terminal": true}`, a missing or broken value pinned); an extension's pin stays in
  `extensions.json`. Their keys (Ctrl+J, the terminal's key) work with the buttons gone.
- The settings page has a fifth section, Toolbar (last in the list, so the other sections keep their numbers): a row
  per tool (the extensions with a button, Downloads, Terminal, Settings) with its icon, a line and a check box; the
  cog's box is checked and locked.
- No "Claude" in the settings page's words: "AI in the terminal", "Let AI act in tabs", "Show when AI works in a
  page". The one exception is the start choice named Claude (the tool's name). A unit test reads every string of
  `settings.slint`, `extensions.slint` and `shield.slint` and allows only that one.
- "New terminal tabs start with" adds "Antigravity (agy)" (`settings.json` word `agy`, command `agy`). On this PC
  `agy` is an `.exe` on `PATH` (`%LOCALAPPDATA%\agy\bin\agy.exe`), so PowerShell finds it as typed. Custom is index 4.
- The AI ready at once (`term_ready.rs`): when new tabs start a tool, the panel and its first tab are made hidden 1.5 s
  after launch (`Ctl::prestart_terminal`), at the body size the panel will open at (`Dock::body_when_open`), so the
  tool draws once at the right size. Nothing is placed or focused, no window is made. The shell-only choice (the
  default) starts nothing until the first open, as before (spec 10.1, lever 5, now with this exception).
- A tab that starts a tool shows a cover over its body, a turning ring and "Starting Claude..." (Codex, Antigravity,
  "your command"), in the docked panel and the detached window, until the tool drew: text below the echoed command,
  the alternate screen, or a cleared screen redrawn after the echo. The newline after Enter is not enough. A shell that
  failed shows its error at once; after 15 s the cover goes whatever happened.

Tests:
- Unit: `glow_window.rs` `the_label_is_a_small_dark_bubble` (changed: 1x bounds, 2x DPI, smaller than the arrow);
  `toolbar.rs` (5: defaults and round trip, the cog cannot be unpinned, each tool's menu, the rows' order, saving
  keeps other keys); `shell.rs` `the_toolbar_menu_covers_the_page_and_hands_back_its_pick`; `settings_file.rs`
  `the_settings_page_names_no_claude`; `term_prefs.rs` (agy's bytes and index, the labels' order,
  `the_start_names_its_tool_for_the_loading_cover`); `term_ready.rs` (8: the echo word, blank or prompt only is not
  ready, the newline is not ready, text below is ready, the alternate screen only after the echo, a cleared and
  redrawn screen, failure and timeout, the echo kept once seen); `dock.rs`
  `the_body_at_the_next_open_is_the_panel_less_its_header`; `e2e.rs` (the right-button click, term-start 0 to 4).
- E2E `toolbar-pins` (new): a right click on Terminal opens its menu over the page's still; Unpin takes the button away
  (the cog stays, the tools' left end moves by one button) and saves it; the terminal's key still works; Downloads'
  menu opens the Toolbar section, which lists Downloads, Terminal (off) and Settings (on, locked); Terminal's box pins
  it back (saved), the cog's box does nothing, Downloads' box unpins it; the cog's menu has only "Toolbar settings"
  and a press outside closes it.
- E2E `term-ai-ready` (new): with a custom start command that prints after 2.5 s, the panel is made at launch while
  closed, unfocused and parked, its tab waiting and sized; opened, it shows "Starting your command..." and not the
  output; the cover goes only once the output row is there; a new tab shows the cover again, then not.
- E2E changed: `term-glow` (the label's size), `settings-cog` (Antigravity saved as `agy`, custom at index 4).

Known gaps:
- No e2e right-clicks an extension's button: only its menu's rows are unit-tested (`toolbar.rs`).
- The readiness rule looks for the command's first word on screen. A prompt that already holds that word (a home
  folder named `claude`) makes the echo count early; the rule then still waits for text below it.
- A tool that draws nothing for 15 s loses its cover then. Keys typed while the cover shows go to the shell, which
  passes them to the tool once it runs.
- The background start runs the person's PowerShell profile at launch, 1.5 s after the window shows, while the first
  page loads.
- `layout-small` failed once in a batch run ("the bar's text one letter shorter") and passed alone, on the same build.

Acceptance checks:
- The gates of build rule 11 pass, with `toolbar-pins` and `term-ai-ready` in the suite.
- Max: the pointer's label is the tooltip's size and the arrow is unchanged; a right click unpins a toolbar button and
  the Toolbar section pins it back; the settings page never says Claude except the start choice; Antigravity starts
  from the choice; with Claude as the choice, the first Ctrl+` after launch shows Claude ready, and a new tab shows the
  cover instead of the empty shell.

### PR 31: `fix/audit2-bugs`

Base: `feat/pins-ai-ready`. Issue #38: every bug finding of the 2026-12-07 audit
(`research/audit/2026-12-07-Flare-Browser.md`, numbers from its `.findings.json`). Each was checked against the code
first; none was already fixed or wrong, so all 18 are fixed. Layout fixes were checked by headless renders at small,
short and narrow sizes (no mockups).

Scope:
- 1, `exit` leaves a dead terminal tab: `run_shell` registers `pty.on_exit`. Unless the tab is closing, a thread waits
  150 ms (`EXIT_GRACE`, so the last output is read), drops the pty (its reader then ends) and marks the tab ended, so
  it closes as a tab whose shell ended does.
- 11, the find readout is the old tab's after a tab switch: `Panel::find_again` runs the open find again on `pick`,
  `new_tab` and `close_tab`. New e2e command `term-pick-tab`.
- 27, the terminal wheel moved 4.5 lines a notch: `take_lines` uses `term_mouse::NOTCH_PX` (60 px a notch, 3 lines).
- 5, `hold_tab` was never cleared: `release_held` takes it, so a later page is never held.
- 18, a toolbar popup opened over the settings page: `ext_action` closes the settings page first.
- 40, sizes at a unit's edge read "1000 KB": `size_text` rounds to the shown precision before it picks the unit.
- 17, a store that failed to open looked empty: a failed answer ends the history and bookmarks waits with the reason.
  The history page shows "History is not available", the sidebar "Bookmarks are not available.".
- 19, Open or Show on a moved or deleted download did nothing: the row says "Moved or deleted" and offers only
  Remove (`Downloads::mark_gone`).
- 34, a relative `--user-data-dir` shared one instance lock across folders: it is made absolute (`args::absolute_dir`).
- 35, `type` text over the pipe's 64 KiB limit failed with a broken pipe: `helper::request_within` refuses it first
  with a clear message.
- 12, the bookmark menu ran past a short window: `MenuFit` caps its height to the window, its rows scroll, and its
  width and x stay inside the window.
- 29, the suggestion list ran past the right edge: its width and x are clamped to the window (`suggest-x`,
  `suggest-w`).
- 37, the settings section list was cut on a short page: the page puts the list across the top when the page is
  shorter than the list (`SettingsSections.column-min-h`).
- 20, a cancelled press (the pointer taken away) left a tab drag carried: `SideRow` handles `cancel`, and
  `Shell::drag_cancel` ends the carry where it began.
- 28, the added bubble pointed at a button that is not there any more: it reads "Manage it in Settings, under
  Extensions."
- 36, a tooltip past six lines was cut mid-line: the text is shortened to fit, with an ellipsis (`longest_fit`).
- 39, the glow windows drew over the detached terminal: each glow window is placed under the detached window
  (`GlowWindows::keep_below`, `SetWindowPos` with no activation).
- 8, an unkeyed extension got a new engine id (and lost its saved data) at each version: an unkeyed folder or zip
  install gets a key made from where it came from (the SHA-256 its folder id was made from), so the engine's id is the
  folder id for every version. A new version whose engine id is the folder id is added over the old copy, with no
  remove first (a remove wipes `chrome.storage`); the old version's folder goes once the engine has the new one.
  Store and CRX updates take this path too.

Tests:
- Unit (new): `term.rs` `find_follows_the_tab_in_front` and `small_wheel_steps_add_up_to_lines` (changed);
  `shell.rs` `a_toolbar_popup_closes_the_settings_page_first`, `open_on_a_file_that_is_gone_says_so`,
  `a_cancelled_press_ends_the_carry_where_it_began` and the held-tab test (changed); `downloads.rs`
  `sizes_at_a_unit_edge_round_into_the_next`; `args.rs` `a_relative_profile_folder_is_made_whole`; `helper.rs`
  `a_request_over_the_pipes_limit_is_refused_before_it_goes`; `library.rs`
  `a_failed_store_answer_ends_the_waits_and_says_why`; `settings_file.rs` `the_added_bubble_points_at_the_settings_page`;
  `tip_window.rs` `wide_text_past_six_lines_ends_in_an_ellipsis`; `fb-ext` `install.rs`
  `an_unkeyed_install_gets_a_key_that_gives_its_id_for_every_version`; `extensions.rs`
  `a_new_version_with_the_same_engine_id_is_added_over_the_old_copy`; `e2e.rs` (`term-pick-tab`).
- E2E `layout-fit` (new): the bookmark menu with 16 folders at 560x400 stays inside the window and scrolls; the
  suggestion list stays inside a narrow window; the settings list goes across the top at 900x400 with the terminal
  docked at the bottom. Shots `fit-*`.
- E2E changed: `term-features` (find counts follow the tab in front; `exit` closes its tab and the shell's process
  ends), `downloads-save` (a deleted file reads "Moved or deleted"), `term-glow` (no glow edge over the detached
  window), `ext-options-reinstall` (the probe has no key yet its engine id is the folder id, and a value saved by
  1.0.0 is read by 1.0.1).

Known gaps:
- 8: an extension installed before this PR has no key and an engine id made from its folder path. Its next update
  still removes and adds it, so it loses its saved data that one time (as every update did before); from then on its
  id is stable. Keeping the old path-made id is not possible: a key's id is a hash of the key.
- 1: the 150 ms wait is a guess for output that arrives after the exit; output later than that is lost with the tab.
- 20: the Slint `cancel` handling is covered through `Shell::drag_cancel`; no e2e takes the pointer away mid-drag.
- 39: the glow is kept under the detached window only; another app's window over the browser is not handled.

Acceptance checks:
- The gates of build rule 11 pass, with `layout-fit` in the suite.
- Max: `exit` in a terminal tab closes it; find in the terminal counts the tab in front; a wheel notch moves 3 lines;
  in a small window the bookmark menu, the suggestions and the settings list stay inside it; an unpacked extension
  updated from its folder keeps its settings; the glow never covers the detached terminal.

### PR 32: `chore/audit2-cleanup`

Base: `fix/audit2-bugs`. Issues #39 (personal), #40 (gaps), #41 (bloat) and #42 (dead) of the 2026-12-07 audit
(`research/audit/2026-12-07-Flare-Browser.md`, numbers from its `.findings.json`): findings 7, 15, 16, 21, 22, 23,
24, 25, 26 and 38. Each was checked against the code first (the audit ran on PR 28); none was already fixed. Max was
away: no mockups and no questions. Nothing in the UI changes.

Scope:
- 25: `CONPTY_VERSION`, `ALT_CLICK_MS` and `CARRY_SLIDE_MS` deleted. `BRIGHT_BLACK` and `BRIGHT_WHITE` stay: they
  complete the 16-entry ANSI index table.
- 16: `wheel_lines_action`, `link_click_needs_ctrl`, `resolve_html_file`, `xtversion_asked`, `bell_gate` and
  `mode_params` deleted with their tests and orphans (`Param`, `BELL_GAP_MS`, `may_show_as_app`). `click_action`
  stays (live).
- 7 and 15: the emulator's `context_at`, `click_caret_plan`, `alt_click_plan`, `selection_delete_plan`, the five
  accessors with no caller and the eleven test-only ones deleted with their tests; their orphans too (the unread
  selection generation, `plain_link_at`, `cursor_abs`, `text_below`, the SGR helpers, and the stepped search that
  only `find_start` set, with `FindView::searching`). The m5 benchmark selects through `sel_cells` in place of
  `term_mut`.
- 21: fb-term's test-only helpers deleted with their tests (the scan plan keeps only `SLICE_MS`); `matches_in`,
  `repaints_done` and `sel_env` gated `#[cfg(test)]` (tests use them to look at live code). `verify_bundled` is
  wired in, as in Flare: the terminal spawn calls it in place of `load_bundled`, so a `conpty.dll` that is not the
  bundled one stops the spawn; its work runs once per process. The integration test that ran `verify_bundled`
  duplicated a unit test and is gone.
- `find_step` returns nothing now (the stepped search is gone, so it never scrolled), and its two callers in `fb`
  lose their dead scroll arms.
- 22: fb-theme's seventeen test-only helpers deleted with their tests; the `look` and `agent_colours` modules held
  nothing else and go whole.
- 23: the test-only helpers in fb-win, fb-web, fb-render and fb-shells deleted with their tests, or gated
  `#[cfg(test)]` where tests use them as fixtures (`for_current_thread`, `put_str`, `face_count`,
  `has_family_loaded`, `env_has`, `idle_for`, `of_tables`). Kept: `cell_metrics` (fb's caret tests use it from
  another crate) and `TestKey::new_ecdsa` (the audit said keep). unicode-width is a dev-dependency of fb-render now
  (only `put_str` used it).
- 38: fb-render's `fallback.rs` reads cmaps with skrifa 0.44.0 (the copy Slint builds); ttf-parser is out of
  fb-render and the workspace pins. It stays in the tree through cosmic-text 0.19.0 (fontdb 0.23), so the
  `deny.toml` ignore stays with a corrected comment. An A/B over all 574 fonts in `C:\Windows\Fonts`: 437 give the
  same ranges; in the other 137 the skrifa ranges are a subset, no code point that maps to a glyph is lost, and no
  font's ranges go empty (ttf-parser merged every Unicode subtable and listed points that map to no glyph).
- 24: `CLAUDE.md` and this plan give the target folder as `<repo>/target`, with `<repo>` the main checkout; the test strings use
  `C:\Users\user1\Documents\Coding` (same length, so the wraps the tests check do not move).
- 26: the README lists the features as built and says pre-release with no installer. The app icon's line is left to
  `feat/app-icon`, which has the picture (the README merges cleanly with that branch).

Tests:
- Unit (new): `fallback.rs` `the_ranges_hold_what_the_cmap_maps_and_nothing_else`,
  `every_face_of_a_collection_is_read`, `a_symbol_only_map_and_a_missing_file_add_nothing` (it first checks that
  `symbol.ttf` is there and parses with a symbol map); `path_open.rs` `a_click_never_opens_a_page` (the live part
  of a deleted test).
- Kept after review: `emulator.rs` `the_env_finds_words_lines_and_links`, `an_osc8_link_is_found_from_the_cell`
  and `the_env_reports_widths` (they test the kept `TermSelEnv`, through the test-only `sel_env`); `sel_machine.rs`
  `a_fourth_click_does_nothing`, `past_the_bottom_sets_the_end_to_the_row_end` and `release_stops_the_drag`, with
  a drag that does nothing in place of the deleted `is_dragging` and `scroll_lines`.
- Deleted: the tests of deleted code only. Each deleted test was read; where it also covered live code, that part
  stays (`ground_mode`, the web note's privacy test, the marked path broken by hand, a click never opens a page,
  the six tests above).

Known gaps:
- Deleting the named code left more code that nothing in the app reaches. It was not named by the audit and is not
  cut here: fb-term's `alt_click`, `selection_edit`, the caret gates in `click_caret`, the selection machine and
  `TermSelEnv`, `word_at`, `menu_link` and `app_copy` (Flare's click-to-move caret, Alt+click, selection delete,
  word and link selection, the "Copied" notice for a program's selection: copied but never wired in this app);
  most of fb-theme (only `reports`, `marks::ground_mode`, `edges`, `ground` and `num` are used). Max to say: wire
  them or cut them in a later PR.
- The oracle fixtures of the deleted fb-theme tests stay in `crates/fb-theme/tests/fixtures` (a test checks they
  are all there). `StepJob::step` and `restart` in `find.rs` are now reached only by their tests.
- fb-win's `thread_stack` (`ThreadSampler`, its frames and `describe`, the suspend and resume code) ships with no
  caller in the app: `for_current_thread` is test-only and `from_raw_handle` is called only by the file's tests.
  Max to say: wire it or cut it.
- Three timing tests failed once each in a loaded run and passed on every rerun: the unit test
  `pty::tests::exit_is_reported_without_an_eof`, and the e2e `layout-small` (the install prompt's 30 s wait) and
  `omni-bar` (a still cover's time-out). This PR does not touch their paths.

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite.
- Max: none by hand (no UI change); the README reads right on GitHub.

### PR 33: `refactor/audit2-smell`

Base: `chore/audit2-cleanup`. Issues #43 (smell) and #44 (arch) of the 2026-12-07 audit
(`research/audit/2026-12-07-Flare-Browser.md`, numbers from its `.findings.json`): smell findings 4, 6, 9, 13, 14,
30, 31 and 32; arch findings 2, 3, 10 and 33. Each was checked against the code first (the audit ran on PR 28; PRs
29 to 32 changed the glow, the settings and the terminal since); none was already fixed. Max was away: no mockups
and no questions. Nothing in the UI changes.

Scope:
- 4: `fb_win::layered` holds the overlay window (`create_overlay`: the class, the layered, click-through,
  never-activated, off-taskbar pop-up), the 32-bit top-down DIB (`dib32`, `dib_info`), the blend (`alpha_blend`) and
  the one-shot blit (`put_pixels`, before `popup_frame::layered`). Its users: the tooltip (`tip_window.rs`, window
  and bubble DIB), the popup's frame, the still's cover (its reason for a failed blit stays "no-picture"), the glow
  windows (their kept DIB per surface; no one-shot blit there) and the e2e runner's `frames.rs` and `shots.rs`. A
  DIB whose bits did not come is now deleted in the e2e reads too. `click_guard.rs` is left out: another style and
  its own window procedure.
- 6: one `single_instance::sid_to_string`, used by the token's user and `private_file`'s ACL reads.
- 9: `Job::step` asks `Stage::ignores` once for the stages that wait for one call (`LookA`, the four `Hit*` stages,
  `Seq`), in place of a copy per stage that rebuilt the stage to hand it back; the snapshot's first answers
  (`look_answered`) and the input sequence (`seq_answered`) are methods of their own, moved as they were. The stages
  that gather many answers and the wait's poll keep their own id checks. No other change of logic.
- 13: `Rasterizer::shaped` (the attributes, bold and italic, the buffer) and `images_of` (the glyph image loop),
  shared by the stack's path and a single family's (`own_images`). `covers` and `measure` keep their own (scale 1,
  no weight).
- 14: `bookmark_cols()` and `bookmark_of`, shared by `load` and `matching`.
- 30: `row_index(i32) -> usize` at the 19 call sites in `main.rs`, `term_glue.rs` and `toolbar_glue.rs` (the audit
  counted 17). The two `term_pick_tab` callbacks keep their own rule (a negative index picks the first tab).
- 31: `fb_win::test_proc::{alive, end_pid}` behind a new `test-util` feature, used by fb-win's tests, fb-term's unit
  and integration tests (dev-dependency with the feature) and the e2e runner. fb-term's `end_pid` ran `taskkill /F
  /PID`; it now opens the process by its PID and ends it, as the others did (still by PID only). The e2e runner's
  own `pid_alive` is now `test_proc::alive` too. Left for a later cleanup: `pty.rs` still runs `taskkill /F /T
  /PID` (tree kills, by PID) in two tests and `taskkill /F /FI "WINDOWTITLE eq <tag>*"` (a tag unique to the test)
  in one.
- 32: one `helper::is_ref` for the tools' `ref` argument and the snapshot's lines.
- 33: `helper_host::Host` moves from `TermUi::helper` to `Ctl::helper`, next to the glow's windows and timer; the
  terminal still starts and stops it, and the e2e state still reports it under the terminal's `"helper"` key.
- 2, 3 and 10: no code moved. [arch-split-plan.md](arch-split-plan.md) is updated for them: the real line counts and
  places of today, the e2e driver out of `main.rs` first (step C1, as finding 2 asks), the `Ctl` groups with
  `E2eFacts` first (section 3.4, finding 10), a rule that ranges are taken again at each step (finding 3), and
  finding 33 marked done.

Tests:
- Unit (new): `layered.rs` (the DIB header, a DIB with room for every pixel and none for an empty size, an overlay
  made hidden with every style and owned, wrong-length pixels refused and right ones taken), `test_proc.rs` (a child
  is alive until ended by its PID), `single_instance.rs` `a_sid_converts_back_to_its_string`, `raster.rs`
  `the_stack_and_a_single_family_draw_a_cluster_the_same`, `bookmarks.rs`
  `load_and_matching_read_a_bookmark_the_same_way`, `main.rs` `a_negative_row_index_names_no_row`, `helper.rs`
  `the_tool_argument_and_the_snapshot_line_share_the_ref_rule`, and `act_job.rs`
  `a_stray_answer_leaves_every_stage_as_it_was` (written and passed before `step` was changed: each kind of job,
  with a stray answer before every real one, ends with the same result after the same calls).
- The existing `act_job` tests are unchanged; they and the e2e suite are the proof that nothing else moved.

Known gaps:
- `Job::step` is still one match over every stage; only the copied guards and two arms left it. Splitting each
  stage's transition into a method is more than a safe extraction, so it waits.
- Findings 2, 3 and 10 are a plan only (for Max's yes); finding 33 was small and mechanical, so it is done here.

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite (the tooltip, popup-frame, glow and still-cover
  scenarios check the overlay windows' facts).
- Max: read [arch-split-plan.md](arch-split-plan.md) and say yes, or what to change.

### PR 36: `feat/quick-message`

Base: `feat/term-one-tab`. Max's settled picks of 2026-12-08 (mockups `docs/mockups/2026-12-08-*`). Spec and plan:
[quick-message.md](quick-message.md); spec section 4.2 has the short form.

Scope:
- Keys: `Chord::QuickMessage` (Ctrl+Space by default, no repeat). A saved terminal key equal to the quick key falls
  back to Ctrl+` and the settings page says so once. A focused terminal still gets NUL for Ctrl+Space.
- Remappable and every page (Max, 2026-12-09, after trying the build: "let it be reamppable", and Ctrl+Space did
  nothing on komplett.no): the quick key gets a row in the Terminal section's Keys card (`KeyRow`, `quick_prefs.rs`,
  `settings.json` `quick_message {key}`, the terminal key's rules, the two keys refuse each other). While the window
  is in front it takes the key from Windows (`fb_win::front_key`, `RegisterHotKey` only while active, never under
  `--e2e`), and a blur of the bar's field no longer closes it unless another control or app has the keys (the blur
  guard and watch in `quick_glue.rs`). Root cause (unconfirmed: the e2e passes with the old blur-close too) and what
  was ruled out: quick-message.md 2.1. The key follows the terminal's focus (`changed term-focused`); a press that
  comes anyway goes to the terminal's body as typing, and one after another window came to the front does nothing.
- Settings: `backdrop_prefs.rs`, `settings.json` `overlay_backdrop {search: dim, quick: off}`, a "Backgrounds" card
  in General. Blur is the still shrunk 4x, three box-blur passes and scaled back (`still_blur.rs`, its own thread),
  one per still, shared by the cover and the Slint image (`backdrop_glue.rs`); the view waits up to 900 ms for it.
- Faces and look (`ui/faces.slint`, `ui/faces/*.svg`): happy, excited (three sparkles), sad, lots; the Read all pill.
- The bar (`ui/quick.slint`, `quick_glue.rs`, `Shell::quick`): unfold, pinch to a dot ("Queued" when the AI is busy
  or the session is starting), Shift+Enter lines up to 4, Escape and a click outside close it.
- Sending (`quick_send.rs`, `Panel::send_text`, `send_enter`): one bracketed paste, Enter 80 ms later; the gates (a
  ready tab, a live Claude Code session in it, bracketed paste on, no menu waiting); no session starts `claude` hidden
  and holds the text up to 15 s; refusals are sad cards ("Claude is not running" with Start Claude, "Claude is not
  connected" and "Claude is waiting for you" with Open terminal). Live: the helper's MCP server sends `session` (its
  `FB_TERM_ID` and pid) at its start, and the app watches that process by its handle (`fb_win::proc_watch`).
  Under `--e2e` only the test's own start command starts, never a real tool.
- Agent and model pickers (Max, 2026-12-09, mockup `2026-12-09-agent-model-picker.html`; quick-message.md 2.7): the
  agent's icon on the left (Alt+A), the model's chip next to send (Ctrl+M), plain drop-up menus with a check. Another
  agent restarts the terminal with it (a line with Undo first); a model change types `/model` for Claude and restarts
  Codex (`-m`) and Antigravity (`--continue --model`). Codex, Antigravity and a custom agent (settings, Terminal,
  "Quick message agent") take texts by paste and Enter, with a "replies in the terminal" card. Picks saved in
  `settings.json` `quick_message`. `quick_agent.rs`, `quick_picker.rs`; e2e `quick-pick`. Review of PR 52
  (2026-12-10): a restart keeps the old tab until the new agent took the text and goes back to it when the start
  fails ("X did not start"); hookless agents settle 1.5 s and a known start prompt holds the text; a `/model` line
  waits for a running turn's end; held lines never carry over to another agent; command lines are read with
  PowerShell's quoting. Open: real Codex and Antigravity start screens, `/model` in a real Claude Code.
- Helper: `show_card` (always listed, pre-allowed, quiet), the bar's rule in the prompt hook's note (the prompt hook
  sends a key of the prompt; `BarSends` matches it), the stop hook's stdin read and fallback card, `PreToolUse` and
  `PostToolUse` on `AskUserQuestion`, `Notification` and `PermissionRequest` hooks.
- The corner card (`card_glue.rs`, `card_body.rs`, `ui/card.slint`): gist, full with a reply field, question with
  keycap picks and Other, notices.
- After Max's second try (2026-12-09: "dont have a x to close button ... disappear automatically after 15 seconds and
  clicking it makes it disappear ... make that length adjustable or turn it off ... the open animation doesnt look
  nice ... id like it to be more responsive"): no close button on any card; a click on a card that is not on a button
  closes it (not the full reply); a reply goes after the time on the settings page's new "Quick message" card (Off,
  5, 10, 15, 30, 60 s; default 15 s; `settings.json` `quick_message.card_close_s`, any whole 0 to 600 by hand), the
  time stopping while the pointer is over the card. Only cards that wait for an answer (`CardModel::waits`: a question,
  a refused send, "Claude needs you") skip the time; every reply goes, also one with a button. The card rises 10 px
  and fades in (180 ms, ease-out) and fades out (120 ms) by its window's alpha (layered once and for good, so no
  style change around a motion), and its window is made ahead a second after the start. The bar waits 40 % open
  under the still's cover and unfolds the rest in 150 ms from the frame the cover goes (it played under the cover).
  The bar's time to its first seen frame did not improve (bound by the still); the card's did (about 55 to 5 ms).
  Times in quick-message.md 2.6.
- Replaced after Max's fourth try (2026-12-09: "not time based but you remove them by clicking them or clicking
  something on the site otherwise assume the user is reading the message" and "the names in the tables could be links
  and it would open the page in the tab that im currently in, and the message should not disappear"): no card goes by
  time any more. The "Quick message" settings card, `quick_message.card_close_s` (an older file's value is ignored)
  and `CardModel::waits` are gone. A card goes on a click on it (not a link or a button) or a click in the main window,
  the page or the chrome (a question stays on that one). Links: `card_body` keeps markdown links, `<...>` and bare
  addresses to `http`/`https` pages (`link_target`: the address field's rule; any other scheme shows its words), in the
  verdict, the gist table's cells (a cell with a link is one link, `CellText`: link colour, hand cursor, underline on
  hover) and the full reply's text and tables. A click opens the page in the front tab (`Shell::helper_navigate`,
  checked again) and the card stays. `StyledText` takes every click in its box, so a click on a reply's words that is no
  link is told apart after the fact (a release pending until Slint's callbacks ran: a link, a button or an option claims
  it). `show_card`'s description asks for linked names; a link's address does not count toward a cell's 40 or the
  verdict's 240 characters and is never cut (`card_body::cut_words`, at most 512 bytes, one per cell, four per verdict).
  After the review of 2026-12-09: the host a link opens always shows (after its words in running text, "Opens host"
  at the card's top left over a cell); every `[` `]` the card did not write is escaped and the result is read by
  pulldown-cmark as `StyledText` reads it (any HTML, image or refused link: plain words); the scans are bounded; a
  kept link is written with its parsed address and a dropped one as `https\://`; the raw cut drops a link it runs
  through; a notice's text has no links; a cell's link takes clicks on its words only; the page click also counts
  Windows' "pressed since" bit, so a tap between two ticks closes the card.
- After Max's third try (2026-12-09: "it still has the issue where ctrl space has a startup time ... animate the
  opposite way of how it closes so expanding out, and also make sure ctrl space closes the bar as well as opening
  it"): the bar is a window of its own over the live page (`quick_window.rs`, `QuickWindow` in `ui/quick.slint`),
  made ahead: an invisible Slint window (layered at alpha 1) holds the keys, and a pointer-through layered window it
  owns shows its snapshots with their alpha. No still for Off and Dim; Dim is a dark layered window
  (`fb_win::dim_window`); Blur and Both still blur the still, which comes under the bar after it shows
  (`Shell::set_quick_still`). The first frame is on the screen 2 to 13 ms after the key, every open (was 100 to 230).
  It opens by a dot that expands to the pill (200 ms, ease-out, stepped by Rust), a cancel plays that backward
  (160 ms), and its key toggles it (`UiAct::CloseQuick` replaces `RefocusQuick`; the hot key, kept while the bar's
  window is in front by `front_key::install_companion`, and the field's forwarded chords). quick-message.md 2.1,
  2.2, 2.6 and 4.
- Its review (2026-12-09): only the pill takes the pointer (the window's shape, `SetWindowRgn`; empty once it goes);
  the hidden window goes with the page area so it has that monitor's scale, and an open with another scale waits for
  it (at most 150 ms); the open bar follows page area changes with no window move (50 ms tick) and hides with a
  minimised window; its focus is read from its own window procedure (winit sent it no `Focused` on the hidden
  desktop, so the blur guard had never run there; on a screen it is the first by-hand check); take-backs count from 0 after 3 s; the main window's Slint focus leaves its controls at each open;
  the corner card stays under the bar; a key before the window is styled plays the whole open; a reopen from a cancel
  does not flash the dot. Not changed: the main window's frame going inactive while the bar has the keys (to check by
  eye). e2e: the shape, the scale, a resize while open, the card's order; `quick-page-keys` adds a click outside by
  Windows' activation and an open from the address field with Blur.
- The send dot (Max's pick of 2026-12-09, variant 5 "Pulsing rainbow dot" of
  `docs/mockups/2026-12-09-send-indicator.html`; `quick_dot.rs`): after Enter the pinch hands its lit dot at 60 % to a
  dot in the work glow's colours that turns and breathes in a pointer-through layered window of its own (drawn in
  Rust: no conic gradient or blur in the software renderer). It waits until Claude starts: the first helper request
  that is not quiet bursts it into the glow (fades with the glow off), a card takes it to the card's bottom-left
  corner, the turn's end with no card or 60 s fades it, a new open of the bar takes it at once. A text queued behind
  a running turn arms its dot only when its own prompt starts a turn. Still and gone at once without animation
  effects. quick-message.md 2.2 "After the send". e2e: `quick-send`'s dot part (`card` `tabs`, `quick-dot-wait`).
  Review fixes: the card's raise over the glow leaves the dot out and raises it again, so the dot glides in above the
  card; an ending before the hand-over is kept and played once the dot comes; an idle notice's card comes before the
  fade; the burst is raised over the glow; the dot's window is made before the hand-over (no window, no hand-over);
  about 30 frames a second while it only waits, none minimised, a still dot put once. Not done: tying the dot (and the
  glow) to the session it was sent to (the helper's requests carry no tab). e2e adds quiet requests, the idle notice,
  an early action, a queued text, `motion-reduce` and a refused send.
- E2E: `quick-face-look`, `backdrop-blur`, `quick-bar`, `quick-send` (a Node stand-in for the AI tool),
  `quick-card`, `quick-page-keys` (hidden desktop: keys posted into the engine's window on a page that traps every Ctrl
  key, a frame from another site, the posted hot key, a click on the terminal's body that syncs the key away and the
  key from Windows reaching the shell as typed, a remapped key) and `settings-quick-key`; a hidden terminal's change
  now writes the e2e state (`Panel::state_key`).

Changes from the spec (each is in the commits):
- The ring is SVG corner arcs and two-colour strips: the software renderer drew only the first part of a gradient
  with more than two stops. No burst ring after the pinch. A refused send fades instead of pinching. Ctrl+Space on an
  open bar closes it (`CloseQuick`; until Max's third try it gave the field the keys back, `RefocusQuick`).
- The Read all fill is solid #8f73ff with a plain gloss bar (no gradient in a rounded box); the excited face's glow is
  a second, larger star at low opacity; the sparkles grow and fade but do not rotate. The look test is an e2e-only panel.
- The card window is opaque with Windows' 8 px round corners (the software renderer presents with no alpha); no outer
  glow, no DWM border. No x (Max, 2026-12-09): a click on the card closes it. A click on the page is read from the left button's state on the
  50 ms tick (the page's own focus event would close new cards). Only the first question shows; picks work for one
  single-choice question with under 9 options, once per card, and only once the picker's keys are confirmed on a live
  Claude Code (`PICKER_KEYS_CONFIRMED`, false for now: the card shows Open terminal only). No card goes by time
  (2026-12-09, fourth try).
- Extra hooks: `PostToolUse` on `AskUserQuestion` ends the wait; `PermissionRequest` sets it at once (the permission
  notification comes about 6 s later). An idle prompt only ends a wait, with no card. Escape in the terminal ends one.
- The fallback card also has a verdict (the message's second line); bodies keep their lines (`clean_body`).

Tests:
- Unit: the keymap, `term_prefs` fallback, `backdrop_prefs`, `still_blur` (6), the shell's quick states (fake
  backend), `quick_send` (the gates, the hold, the paste bytes), helper (`show_card`'s checks and caps, the pipe fit,
  the note rule, `BarSends`, the hooks' requests and silent stdout, bounded stdin reads, the transcript tail),
  `quick_glue` (cards, the bar's turn, the wait), `card_body` (7), `card_glue` (place, size, picks, modes).
- E2E, headless: `quick-bar` (four background shots, lines, Escape, a click outside, a send with no session),
  `quick-send` (no session: the stand-in starts hidden, the text is held, then read as `ESC[200~text ESC[201~` and a
  separate CR; a second text at once; a bare shell gets the card and nothing; a prompt with bracketed paste on and no
  session gets "not connected" and nothing), `quick-card` (gist at the corner over the live page, Read all at most
  70 % high, a page click, a question card with no picks while its keys are unconfirmed, the waiting refusal, a reply
  from the full card, the notice and its button), `quick-card-click` (an older file's 1 s is ignored: a reply comes in
  and stays past it; a click in the main window closes it with its fade before its window hides; a click on a reply,
  a question and a permission notice closes them, a question stays on a page click, its wait kept; the window made
  ahead and layered for good; real pointer clicks into the card's window: Read all and an option keep it, its text or
  a question's header close it; a click on the verdict's link and on a table cell's link each open their page in the
  front tab, no new tab, the card kept; a `javascript:` or `file:` link opens nothing; a link in the full reply opens
  and the full card stays (its focus loss is not driven: the e2e's card window never takes the keys); a click on the
  verdict's words closes it; the same through posted mouse messages, so winit and the window's hook run, and a
  notice's address opens nothing; the page click through the tick's own decision, `page-tick`). The
  stand-ins start the build's own `--helper-mcp`. Unit: `quick_prefs` (an old card time ignored and kept by a save),
  `card_body` (links in text and tables, a `|` in an address, refused schemes, escaping, bare addresses, the cut and
  its second pass, CommonMark forms checked by pulldown-cmark, the host shown, long lines, the raw cut), `card_glue`
  (the risen box, the motion curves, no close button, no time left, a click in the main window, a press between two
  ticks, a link's click claimed), helper (`show_card` keeps links, a second check gives the same card), `quick_stamps`.

Known gaps:
- The registered hot key is not driven end to end: its plan, `combo_of`, `RegisterHotKey` with its flags on a
  message-only test window (Ctrl+Alt+Shift+F24) and the drop on deactivation are unit tested, the e2e posts
  `WM_HOTKEY`. That Windows delivers it ahead of a focused page is proven only by Max's manual check on komplett.no.
  The komplett.no cause is unconfirmed: `quick-page-keys` passes with the old blur-close put back (2026-12-09).
  Through the engine's hook a page still gets the `keypress` of the key (not its `keydown`).
- Nothing was checked against a real Claude Code: the paste and Enter timing, the prompt field for a queued or
  collapsed paste, `last_assistant_message`, whether `PermissionRequest` fires for `AskUserQuestion`, `idle_prompt`
  after an interrupt, and the picker's keys (a digit, Other's digit then text then Enter).
- Bracketed paste on does not prove an AI tool runs: bash and zsh (WSL, ssh, Git Bash) turn it on too. Fixed after
  review: the helper's MCP server process is the second signal (see Sending). It is tested with stand-ins only; a real
  Claude Code whose MCP server does not start makes the bar refuse ("not connected"), never write into a shell.
- The card's on-screen paths ran only under `--e2e` (parked): its place on screen, the round corners, the
  no-activate toggle and Read all's activation, the full card's close on focus loss, the left-button poll (the e2e
  calls its handler; a tap under 50 ms is missed) and the raise above the glow windows. The hover pause of the gist's
  20 s is off under the e2e.
- A wait lasts until the turn's stop after an answered permission prompt (or Escape, the next prompt, an idle prompt,
  the shell's end); sends in that time are refused. A question card stays after Escape or the shell's end, and a card
  with a button after its prompt is answered, until its x or the next card. An interrupted turn's "Queued" ends at
  Escape in the terminal or Claude's idle notification.
- Pages lose Ctrl+Space (some editors' autocomplete, the IME toggle on CJK layouts). The blur strength is fixed (about
  10 device px) whatever the scale. Sessions started before this build lack `show_card` until restarted (the stop
  hook's card covers them).
- `quick-send` needs Node on PATH (its stand-in; the CI's Windows image has it).

Acceptance checks:
- The gates of build rule 11 pass, and the whole e2e suite.
- Max: Ctrl+Space on a page, a message to Claude, the card in the corner; say if the look and the timing stand.
### PR 37: `feat/glow-first-action`

Base: `feat/term-one-tab` (GitHub #51), not main: the glow is only in the open stack (PR 25 on). Max, 2026-12-09,
verbatim: "on each message it dosent highlight the browser unitl it does one action on it, the glow stps when teh
message repsoene is odne, and it resets on each turn, so every time it has to proove that it still sues the browser ,
i think taht sytsem ocudl work for boht the flare browser and flare withnteh brower". Before this, the prompt hook
brought the glow in for the whole turn, so a question that never used the browser still glowed.

Scope:
- `glow.rs`: `Glow::turn_reset` for the prompt hook. A new turn starts dark; a glow still on from the last turn (its
  stop never came) fades out (`ended` "prompt"); one already leaving goes on leaving; nothing grown or busy is
  carried over. `Glow::request` (any helper request but the hooks' own) brings the glow in at the turn's first browser
  action, as before for a request with no turn on. It stays until the stop hook, 60 s with no request, or the switch.
  `turns` now counts lit turns only. The look (sizes, curves, fades, the pointer) is unchanged.
- `helper_host.rs`: the `turn` method's `start` and the `page` method's `turn: "start"` call `Host::turn_begin`:
  `turn_reset`, drop any pointer moves still queued, and mark the turn's start (`turn_at`), whatever the glow's switch
  says. `Host::glow_request` decides which requests light it: not the hooks' own (`quiet`), and not `tabs`
  (`list_tabs`, review of PR 37: it touches no page, Max said "until it does one action on it"); `tabs` still grows a
  glow already on. `Host::busy` leaves out jobs and waits begun before `turn_at` (review of PR 37: an action
  interrupted in the last turn no longer shows the new turn's glow fully grown or holds off the idle end).
- Docs: the module notes of `glow.rs` and `helper.rs`, the glow paragraph in spec section 4.2.

Tests:
- Unit: `glow.rs` `the_glow_starts_at_the_first_browser_action_of_a_turn` (a prompt alone stays dark, the first
  request lights it, it stays between actions, the next prompt is dark again, one turn counted however many actions),
  `a_prompt_ends_a_glow_left_on_and_does_not_relight_one_leaving`. `helper_host.rs`
  `the_prompt_starts_dark_and_the_first_action_lights` (both prompt paths go through `turn_begin`: reset with the
  switch on or off, the pointer queue emptied, `tabs` and the hooks' requests do not light, `snapshot` does, `turns`
  +1), `work_from_the_last_turn_is_not_busy`.
- E2E `term-glow` (changed): after the prompt hook the glow stays dark (sampled 0.8 s) until the first action; a second
  prompt while it is on sends it out (`ended` "prompt"), a `list_tabs` alone keeps it dark, and a `snapshot` lights
  it; a whole turn with no browser action never glows; the detached terminal's turn is lit by a `snapshot`.

Known edge cases (review of PR 37, both older than this PR):
- A missed stop hook (Esc in Claude Code, a crash, a killed session) leaves the glow on until 60 s after the last
  browser request (`IDLE_END_S`), or until the next prompt resets it.
- A turn that uses the browser, then works more than 60 s with no browser request, loses its glow in the middle of the
  turn (`ended` "idle"). Ending the glow when the terminal's `claude` exits, or a longer idle end once a turn has lit,
  would fix both; not done here.
- A request outside a turn (after the stop hook, such as a background agent, or an MCP client with no prompt hook)
  still lights the glow until the stop or the idle end. Kept on purpose: a client with no hooks would otherwise never
  glow at all.

Flare (the side-panel browser, Max's actual report): Flare #379 still glows for every prompt. This PR changes only
Flare Browser; the same model (the prompt hook only resets, the first `browser_*` or `device_*` tool lights, Stop
ends it) goes to Flare in its own PR.

Interaction with `feat/quick-message` (PR 36, GitHub #52, a sibling built on the same base): it edits the same
`turn` and `page` arms of `Ctl::helper_request` (its `turn_on` field next to `turn_start`), `quiet()` (its `card`,
`question`, `notice` and `session` are not browser actions, so they do not light the glow here either), the glow note
in `helper.rs`, `tools/e2e/src/term.rs`, this file and `spec.md`. Whichever lands second rebases: in the `turn` and
`page` arms keep its `turn_on = true` and call `host.turn_begin()` in place of `glow.turn_start(now)`; its new
methods stay in `quiet()`, and `Host::glow_request` replaces the inline check in `helper_request`.

Acceptance checks:
- The gates of build rule 11 pass, `term-glow` with the rest of the suite.
- Max: a question that does not use the browser shows no glow; the glow comes in at Claude's first browser action and
  goes when the reply is done; the next message starts dark again.

### Pages as tabs: `feat/pages-as-tabs`

Base: `feat/omni-recents-newtab` (the settings page exists only in the stack). Max, 2026-12-12: "also settings and
other different things should open as tabs when you click them". Spec section 7 has the behaviour.

Which surfaces became tabs:
- Settings (the cog, Ctrl+,, the toolbar menu's "Toolbar settings"), with its sections General, Terminal, Toolbar,
  Extensions and Ad blocking in the one tab: the extensions and shield ways in open their sections there (PR 28 made
  them sections).
- History (Ctrl+H) and Downloads (its button, Ctrl+J): full pages before, a tab each now.
- Not tabs: the tab menu, the bookmark menu, the toolbar menus, the extensions' install dialog and added bubble, the
  find bar, the centered bar (Ctrl+L), the quick message bar (Ctrl+Space), tooltips and an extension's toolbar popup.
  They are small, belong to the page or the toolbar, and close on their own.

Code:
- `fb-tabs/src/app_tabs.rs`: `AppTabs<K>`, the pure open-or-switch (one tab per page, made after the tab in front,
  the opener kept), `return_to` (the close goes back to the opener while it is open), `adopt` for the restore.
- `shell.rs`: `AppPage` (Settings, History, Downloads; saved as `fb:settings` and the like), `open_page` (every way in),
  `close_page` (every page's own close, Escape included), `show_page` (the flags the Slint pages are drawn by, set
  only for the page tab in front), `front_changed` and `follow_overlay` with no view to place, hide or cover for a page
  tab, `page_tab_goes` (an address on a page tab makes a web tab in its place), `site_tab` (the ad blocking's site).
  PR 16's `LeftPage`/`Leg` (Back from where an internal page went) is gone: a page tab has no history.
- Sidebar rows: `TabRow.page` picks the page's glyph (`PageIcon.glyph`). The e2e state's tabs carry `app_page`.
- Claude's helper: `tabs` names a page tab with its title and `internal`; `navigate` on one opens in its place; Back
  is off there.

Known gaps:
- Escape on a page still closes it (its tab now), as before; Max to say if Escape should do nothing on a tab.
- A page tab's state (scroll, search text, section) is kept while it is open; closing it forgets it. Only the settings
  section shown last is kept after a close.
- An extension's toolbar popup does not open while a page tab is in front (the popup hangs from the tab's view, which a
  page tab has none of): the press is noted in the popup log and nothing opens.
- The ad blocking section shows the web tab used last; with no web tab open it shows no site.

Acceptance checks:
- Unit tests: `app_tabs` (open, switch, one per page, close back to the opener, forget, adopt) and the shell's page
  tab tests (rows, no view, sections, switching, closing, the last tab, an address on a page tab, the session).
- E2E `pages-tabs` (replaces `pages-leave`): every page's way in, again, switching away and back, Ctrl+W, the row's
  close, the pages' own closes, an address; `settings-cog` opens, keeps and closes the settings tab; the scenarios that
  opened the pages as overlays wait for a live page tab now.

### Import entry: `feat/import-file` (PR 4 of the import plan)

Plan: [downloads-popup-and-import.md](downloads-popup-and-import.md) part 2. Spec: section 6.1. The app's side of a
one-off import Max runs by hand; the tool that writes the file is PR 5 (`tools/import-browser`).

Built:
- `fb-store`: `Write::ImportVisits` (batch, all or none, idempotent), `merge_visits`, `Bookmarks::import`. No new
  migration: the existing tables hold it.
- `fb-web`: `WebBackend::import_cookies` (`ImportCookie`, `CookieSameSite`, `WebEvent::CookiesImported`), the host's
  `AddOrUpdateCookie` loop, a fake that records the calls. A cookie's `Debug` never prints its value.
- `fb`: `args.rs` (`--import-file`, `--import-dry-run`, only with `--user-data-dir`), `import_file.rs` (the checks and
  the report, pure), `import_run.rs` (the run: capped read, delete, check, store, hidden window plus one view for the
  cookies, wait for the engine to end, report), dispatch in `main`.
- e2e `import-file` (the server's `/cookie-echo` shows the request's Cookie header).

Tests: unit tests for every record type and every rejection (`import_file.rs`), the store batch and bookmark merge, the
fake's cookies, the arguments, the dry run and a bad file (`import_run.rs`); e2e `import-file` (refusal, dry run, two
real imports, the app's page, history and bookmarks, the report holds nothing secret).

Known gaps:
- Session cookies (no expiry) do not survive: the engine ends with the import. Chrome keeps them by restoring the session;
  WebView2 does not. If Max wants them, the choice is a lasting expiry (a number of days) for them: a decision for him.
- Chrome cookies the same Windows user cannot read (app-bound encryption, Chrome 127 and later) are the tool's matter
  (PR 5); this entry takes whatever the file holds.
- A visit made by the import has one visit row (its last time), so deleting a range of time that holds it removes the
  whole address, whatever its count.

## Split view and new windows

Spec and plan: `research/flare-browser/2026-12-18-tab-drag-spec-plan.md` (outside the repo). Step 1 (`feat/split-view`,
split view from the tab menu), 2 (`feat/split-drag`, drag to split, resize) and 3 (`refactor/window-state`, state
split into app-wide and per window, no visible change), 4 (`feat/windows-tear-off`, new windows) and 5
(`feat/drag-polish`, drag between windows, drop motion, leftovers) are built.

Step 4: the quick message's turn, card, question and notice go to the window whose terminal the session runs in
(each window numbers its terminal tabs apart; since 2026-12-25 the window in front also says it when an agent of another
one waits, quick-message.md 2.4). Known limits: the browsing helper's tools act on the window used last;
`fb-ram` and an upgrade
run from an older build (`--old-exe`) were not run for it.

Step 5, to check by hand (not reachable headless): a real drag between two windows (which window is under the
pointer, the chip and preview there), the fade, and a maximised one-tab window dragged to another screen.

## Open decisions for Max

- Page zoom and F11 (2026-12-25), built without mockups: the zoom chip, the "Page zoom" row, F11's banner with its click and
  its short words. Two more to say: F11 never reaches a page (a web editor may use it; the engine does not tell whether a
  page used a key, so giving it the key first needs a script in every page), and Settings has no list of the zoomed sites.
- Chrome Web Store installs: decided yes (Max, 2026-12-05) and on since PR 11. The store's terms for a browser that is
  not Chrome were not checked.
- The pages' design (PR 12) was made straight in code, not through mockups Max picks from (the PR 12 task said so;
  spec section 13 and this plan say mockups first). Max to say if the look stands or wants mockup variants.
- Site icons on the history page and the bookmarks are known only for sites open in a tab this session; keeping them
  on disk needs a `browser.db` schema change (not done).
- The centered bar (PR 13) was designed in code, not through mockups: Max to say if the look stands. Open tabs show only
  in the centered bar's list, not the toolbar field's.
- The install dialog and the added bubble (PR 14) were designed in code, not through mockups: Max to say if the look
  stands. The store's button labels are English ("Add to Chrome", "Remove from Chrome") whatever the store's language.
- The settings page (PR 24, Ctrl+,) holds one switch so far, "Let Claude act in pages"; the shield and extension
  switches stay on their pages. Its button is the title bar's cog since PR 28. Max to say if `navigate` and `open_tab` should
  ask before they run (spec section 14, point 6).
- The glow and the pointer (PR 25) were built straight in code: Max to say if the pointer's look (arrow colours, the
  label's dark bubble) stands, and if the wake squeeze is wanted at the cost of a still.
- PR 27: the glow is now a see-through haze (at most half opaque at the edge). Max to say if it should be stronger or
  weaker on light pages, and if three times is the right pointer size (one constant each).
- PR 29: the glow is Max's CSS at twice its size, three times its growth, eased under 0.85 alpha. Max to say if it
  is the right size and strength (`glow::SIZE`, `GROW_SIZE`, `KNEE`, `PEAK`), and if a softened `l1` edge line is wanted.
- PR 28: the settings page's sections, the cog and the dock list were built in code, not through mockups: Max to say
  if the look stands. The refused keys for the terminal include Ctrl+A/C/V/X/Y/Z (copy and paste), Ctrl with the
  arrows, Home, End, Delete and Insert, Ctrl+Shift+F, Alt+F4, Alt+Tab and Alt+Space; Max to say if any should be
  allowed. The page's own Ctrl+P and Ctrl+S (print, save) are still allowed, and the key would take them from every
  page: Max to say if they should be refused too (review of PR 28, 3). The zoom keys and F11 are the app's since
  2026-12-24 and are refused. A panel too narrow for
  "+" (under 100 px of header slot) has no New-tab control, and the Hide chip is gone (the close button and the key
  remain): Max to say if that stands.
- PR 30: the Toolbar section, the toolbar menus and the loading cover were built in code, not through mockups: Max to
  say if the look stands. The start choice is still named "Claude" on the settings page (the tool's name, the one
  "Claude" left there): Max to say if it should read otherwise. The pointer's label is now exactly the tooltip's size
  (`glow::LABEL_SIZE` 1.0). Toolbar is the last section of the settings page. The background start begins 1.5 s after
  launch (`PRESTART_AFTER`).
- PR 31: an unpacked extension installed before PR 31 loses its saved data once, at its next update (its id must change
  to the stable one): Max to say if that is fine or if a one-time copy of its storage is wanted. The new wording of the
  added bubble ("Manage it in Settings, under Extensions.") and the "not available" lines for a failed store were
  written in code: Max to say if they stand.
- PR 32: the code left unreached by the audit's deletions (Flare's caret, Alt+click, selection and copy-notice
  modules in fb-term, most of fb-theme): wire them or cut them in a later PR.
- PR 33: the updated [arch-split-plan.md](arch-split-plan.md) (issue #44): approve the order (C1, C2, then the shell
  split, then `url.rs`), say whether the `Ctl` groups (D1, `E2eFacts` first) are wanted, and when to start.
- Pages as tabs (2026-12-12): built straight in code (no mockups; the rows reuse the tab row and the toolbar's
  glyphs). Max to say if Escape should keep closing a page tab, if the history row and the address bar should open in
  the page tab's place (as now, like Chrome) or in a new tab, and if a toolbar popup should open over a page tab.
- PR 36: whether Ctrl+Space may be taken from pages (editors, the CJK IME toggle); the opaque card on light pages; the
  card's 20 s and the 900 ms blur wait; the live check of Claude Code's picker keys (docs/quick-message.md 2.3), by
  hand, before question cards may pick.

- Ad-block cost: ~0.27 ms per request on loopback; 10%-of-load rule replaced by 1 ms/request budget; narrowing the filter by resource kind would lose pixel/image ad blocking; Max to confirm. (Measured again 2026-12-05 with the new `adblock-perf`: 0.24 ms per request, median of 3 runs.)

- RAM (PR 10): the proposed tighter targets in spec 10.2; whether to accept the about 1.8 MiB a tab discarded after use
  leaves (target 1 MB, docs/ram.md); whether a real-Edge comparison is wanted (it shows a window); `pinned_awake` defaults to on (pinned tabs never sleep); the sleep mark in the sidebar waits for mockups.

## After the stack

Not planned here: auto-update (the setup program: [installer.md](installer.md)), the visual design pass with mockups, a fuller settings page, macOS.
