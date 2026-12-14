# Downloads popup, the button's states, and a one-off import from Zen and Chrome (spec and plan)

Asked for by Max on 2026-12-14. No mockups (his choice): he judges the popup in the app.

## Part 1: downloads popup

What Max asked for, in his words: when something downloads, a small popup shows for a few seconds that it is downloading, with its progress. Clicking the downloads icon opens an overlay, a bit like the Bitwarden popup, not a separate page. From it he can go to the full downloads page (history, more management). Progress bars and speeds show. The icon turns into a checkmark when a download finishes; opening the popup clears the checkmark, so the mark is a notification that goes away once he has looked.

### Spec

- **The popup is a window of its own** over the live page, anchored under the toolbar's downloads button, like the Ctrl+L bar (`omni_window.rs`): a Slint window, shown as a snapshot on a layered window, rounded corners, a soft fade and small rise. It never takes the page's keys unless he clicks into it. The page stays live under it.
- **Toast** (not clicked): a download starts, the popup opens by itself for about 4 s showing that download only (name, progress bar, "12.4 MB of 80 MB, 3.2 MB/s, 21 s left"). It stays while the pointer is over it. It closes by itself, never takes focus, and Escape or a click elsewhere closes it. A second download starting in that time joins the list in it.
- **Opened by a click** on the button (or Ctrl+J, which today opens the page: it keeps opening the page, the button opens the popup): the recent downloads, newest first, at most 6. Each row: file icon or type letter, name, a progress bar and the line above while it runs, "Done" and the size when done, "Failed" or "Cancelled" with the reason. Row buttons: Pause or Resume, Cancel while it runs; Open and Show in folder when done (these already exist in `downloads.rs`). A foot row: "Show all downloads", which opens the Downloads tab (`fb:downloads`) and closes the popup.
- **The button's three looks**: idle (the arrow), running (the arrow with a progress ring from `Downloads::mark`, as today), done (a checkmark replaces the arrow, in the accent colour). Done comes when a download ends well and no popup was open to see it; it clears when the popup opens (by click) or the Downloads tab is shown. A failed download shows no checkmark (the popup row says so).
- **Speed and time left** come from `Item::speed` (already smoothed). Time left is `(total - received) / speed` when both are known, else "calculating".
- **Settings**: none now. The toast can be turned off later if wanted.
- **Under `--e2e`** the popup window is parked and unfocusable like the other windows. Nothing starts on screen.

### Plan

1. **PR 1, the popup window.** `ui/downloads_popup.slint` (`DownloadsPopup` window and its row), `crates/fb/src/downloads_popup.rs` (anchor under the button, show and hide with the snapshot method of `omni_window.rs`, the toast timer, hover pause, close on a click outside or Escape). The shared window helpers (layered picture window, fade and rise, premultiplied snapshot) move out of `omni_window.rs` into `float_window.rs` in this PR, so both windows use one copy. Tests: unit (toast timing, time-left text, row text), e2e `downloads-popup` (the fixture server serves a slow file: the toast shows with a rising bar, closes by itself, the click opens the list, "Show all downloads" opens the tab).
2. **PR 2, the button's states.** `Mark` gets a `done` flag (set when a download ends well while no popup shows, cleared by `Downloads::set_open` or the popup's open). The toolbar glyph switches arrow, ring, checkmark. e2e `downloads-button` reads the state.
3. **PR 3, polish.** Pause and Resume on a row, error text, narrow window (the popup keeps 16 px from the window's edges), keyboard (Up and Down pick a row, Enter opens it).

Gates for each PR: the gates of build rule 11. After each build I stop the running app by PID and start the new build for Max (his standing rule). Max merges each PR with his own yes.

## Part 2: one-off import from Zen and Chrome

Max: Zen / Firefox and Chrome, run by me by hand (not a button in the app), so he is logged in at most places and the address bar knows his history.

### What can be copied

| From | Cookies | History | Bookmarks | Logins |
|---|---|---|---|---|
| Zen | Yes. `cookies.sqlite` holds them in plain text. | Yes (`places.sqlite`). | Yes (`places.sqlite`). | No. Bitwarden holds them. |
| Chrome | **No.** Chrome 127 and later locks cookies with app-bound encryption: only Chrome's own elevation service can read them, on purpose, to stop malware. I will not build around that. I check the cookie file's version prefix and say what is true on this PC. If this PC's cookies are the older kind that the same Windows user can read with the profile's key, those are copied through the normal Windows data-protection call. | Yes (`History`). | Yes (`Bookmarks`). | No. |

Chrome's "Login Data" (saved passwords) is not copied: Max uses Bitwarden.

### Spec

- **How cookies get in.** The app's own engine API: `ICoreWebView2CookieManager::AddOrUpdateCookie`, one call per cookie, into the profile the app really uses. No file in the profile is edited. Session cookies (no expiry) are kept as session cookies; expired ones are skipped.
- **How history and bookmarks get in.** Through the app's own store (`fb-store`): new `StoreOp`s for a batch of visits and a batch of bookmarks, using the same code paths as a live visit and a star. Visit counts and times are kept. Duplicates (same address) are merged, never doubled. Only `http` and `https` addresses (`shell::from_records`).
- **The tool.** `tools/import-browser/` (a small Rust binary, run by me): reads the source profile from a COPY of the files (the browser may be running and has them locked), writes one temporary JSON file in the session scratchpad, and starts or talks to the app through its e2e-style hook, not through any new path in the shipped app. The app gets one small, narrow, documented entry: `--import-file <path>` (only with `--user-data-dir` of the real profile), which reads the JSON, applies it, deletes the file, writes a report, and exits. The JSON holds secrets: it lives only in the scratchpad and is deleted after, success or not.
- **Safety.** The source browsers are only read. Nothing is sent over the network. The report names counts only (cookies per site, history rows, bookmarks), never values. Max sees the counts and says yes before the cookies go in; "no" ends it with nothing written.
- **Not in the app:** no import button, no menu, no setting. If Max wants a button later, that is a new plan.

### Plan

4. **PR 4, `--import-file` in the app and the store ops.** Narrow, tested (`fb-store` batch ops, a unit test per source row type, an e2e `import-file` with a fixture JSON and a throwaway profile). Cookies through the cookie manager in `fb-web` behind the `WebBackend` trait (rule 13).
5. **PR 5, `tools/import-browser`** (Zen reader, Chrome reader with the version check). Then I run it for Max: counts first, his yes, then the import, then a check that he is logged in on two sites he names. The Zen profile folders found on this PC: `hu02knv2.Default (release)` and `hq1ng9m7.Default Profile`; I ask which one is the main one if both have cookies.

## Order

PR 1, 2, 3 (downloads), then PR 4, 5 (import). The Ctrl+L window PR (`feat/omni-window`) and the one-line status-bubble PR go first.

## Open decisions (my picks, change if wrong)

- The toast lasts about 4 s and stays while the pointer is over it.
- The popup lists 6 downloads.
- Ctrl+J keeps opening the full page; the button opens the popup.
- Chrome cookies are not forced past app-bound encryption.
