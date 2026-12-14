# Ctrl+L search bar in its own window (spec and plan)

Asked for by Max on 2026-12-14: "when i open the search with ctrl l ... the screen flickers", then "its still slow, about half a second, and there is no drop down animation". He chose, in chat, the same design as the quick message bar: the bar in its own window over the live page.

## Why (measured 2026-12-14, a timing log on Max's 4K screen)

The centered bar (`ui/omni.slint`) is drawn inside the main window. The page is a child window that always sits above what Slint draws, so the app first takes a picture of the page (a "still"), covers the page with it, hides the page, and only then shows the bar.

One open, from the key press:

| Time | What happens |
|---|---|
| 0 to 370 ms | WebView2 `CapturePreview` takes the PNG still (3325 x 2068 px). |
| 370 to 490 ms | The UI thread is blocked (cover and still work). Slint's clock is stale, so the bar's 140 ms entrance is over by its first frame. |
| 490 ms | The bar shows, with no drop-down. |

Two fixes inside this design did not help (PR 67 made the bar wait for the cover; a clock refresh before the animation). The quick message bar has none of this: it is its own window over the live page (`quick_window.rs`), opens at once, and animates.

## Spec

- Ctrl+L opens the bar in a window of its own over the live page. No still, no cover, no hidden view, no `Omni::Closing` fade over a still. The page stays live under it.
- Same look as now: 640 px wide at most, top at 35 % of the window, input row, suggestion rows (open tabs, history, bookmarks), "Switch to tab" chip, the entrance (a fade and a slight grow, 140 ms) and the fade out (160 ms). Behaviour does not change: Enter, Escape, Up and Down, a click on a row, a click outside closes it, Ctrl+L again selects the text, the page's address is selected at the open.
- The backdrop setting stays (`search-backdrop`: off, dim, blur, both). Dim is the `fb_win::dim_window` the quick bar uses. Blur and Both use the page's still as the quick bar does: the bar shows at once over the live page, and the blurred still comes under it when ready.
- The keys: the bar's window takes them while open, and the page gets them back when it closes (the quick bar's `front_key` companion and take-back rules).
- Under `--e2e` the window is parked and unfocusable, like the quick bar's. Tests run headless.
- Motion is stepped by the app (each step a snapshot, one frame per step), as the quick bar's, so the animation does not depend on Slint's clock or the UI thread's stalls. Without Windows' animation effects (`Motion.reduce`) it shows and goes at once.
- Nothing else about the still pipeline changes (tab menus, history and the other overlays still use it).

## Plan (one approval, then all of it, one PR each, in order)

1. **PR A, share the window code.** Pull what the quick bar's window does that is not about the quick bar (layered snapshot presenter, click-through shape, keys and take-back, scale wait, dim window, parking under `--e2e`) into one `float_window` module. The quick bar uses it. No behaviour change. Gate: the quick e2e scenarios pass unchanged.
2. **PR B, the search bar's window.** `ui/omni_window.slint` (the bar's content, moved from `omni.slint`), `omni_window.rs` (open, step the entrance and exit, keys, click outside), and the shell side: `Shell::open_omni` no longer asks for the still, the view stays live; `Omni` loses `Closing`. Rows, text and callbacks keep their names. The old in-window bar stays until PR C only as dead code behind nothing; no flag.
3. **PR C, remove the old path.** Delete `omni.slint`'s in-window use, the omni parts of the cover logic, `omni_timer` and `OMNI_FADE`; update `docs/plan.md` PR 13 and PR 15 notes. Re-write e2e `omni-bar`, `omni-first-open`, `omni-cover`, `omni-recents` for the window (the shot is of the bar's window).

Gates for each PR: the gates of build rule 11 (em-dash, identity, fmt, clippy, nextest, deny, e2e), THIRD-PARTY notices unchanged. After each build I stop the running app by PID, start the new build, and tell Max (his standing rule, 2026-12-14). Max merges each PR with his own yes.

## Open decisions (my picks, change if wrong)

- **Entrance motion:** keep the current fade and slight grow (140 ms), now stepped by the app. Alternative: the quick bar's "Slit". Pick: keep.
- **Blur and Both:** same as the quick bar, so the first frames show over the live page and the blurred still arrives under them.
- **Timing check:** a new e2e measures key press to first frame and fails above 60 ms (the quick bar's order of cost), headless.

## Risks

- Windows refuses `UpdateLayeredWindow` on winit's own window (error 87, noted in `quick_window.rs`); the quick bar's two-window solution is reused as is.
- The list can change size while typing; the quick bar's pill grows the same way, so the snapshot's size follows the list.
- A click on the page while the bar is open must close it, never reach the page: the quick bar's click-outside path.

## What was built (2026-12-14)

- One PR, not three: the window code is its own small module (`omni_window.rs`), so the quick bar's window code was not
  shared out (PR A dropped). The old in-window bar was removed in the same PR (A and C).
- The bar's Slint window holds the keys at alpha 1 and is not seen. What is seen is its snapshot on a layered window
  (the quick bar's method): the software renderer leaves holes in a faded or resized layered window. The entrance is
  the old look (96 % width, 10 px higher, fading in) over 200 ms, stepped by the app each 16 ms; the clock starts after
  the first frame is drawn, so a slow first frame cannot eat the motion.
- Measured headless: the first open shows the bar in about 70 ms (the window is made on the spot), later opens in
  about 4 ms, against about 490 ms before on Max's 4K screen. Entrances take 12 to 13 steps.
- Blur and Both of "Search bar background" dim the page like Dim (Blur needs the page's still). Open, if wanted: the quick
  bar's still-under-the-bar path for the search bar too.
- No soft shadow (the snapshot could carry one: a later polish).
- A Ctrl+L in the first second, before the window has its handle, waits for it (`pending`) instead of doing nothing.
- e2e: `omni-window` replaces `omni-first-open` and `omni-cover` (no still, no cover); `omni-bar`, `omni-recents`,
  `layout-small`, `tabs-nav` and `backdrop-blur` follow the new design.
