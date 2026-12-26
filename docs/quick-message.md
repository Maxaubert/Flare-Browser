# Quick message: spec and plan

Branch `feat/quick-message`, base `feat/term-one-tab` (GitHub #51). Mockups in `docs/mockups/2026-12-08-*` (the settled
flow: `quick-send-flow.html`; the faces: `faces-final.html` and `faces/final/*.svg`). Code map from 2026-12-08 (four
readers over helper, terminal, overlays, keys and tests) is folded in below with file refs.

## 1. What Max asked for (settled picks, 2026-12-08)

- Ctrl+Space opens a pill bar over the page. Type, press Enter: the text goes to the Claude session in the terminal
  panel. The panel stays closed.
- The bar looks like style 2 with the rainbow ring (the same for every AI). Opening: "Unfold" (since 2026-12-12
  "Slit", see "Motion" in 2.2). Sending: "Pinch to a dot".
- Settings: two rows, Off / Dim / Blur / Both: "Search bar background" (default Dim, today's look) and "Quick message
  bar background" (default Off).
- Replies never open in the middle of the window. They come as a gist card in the bottom-right corner, over the live
  page: a face, a short title and a one or two line verdict. A small table fits in the card; a big answer gets only its
  tag line plus "Read all".
- "Read all" (combo 1: an outline pill that fills with a purple wave on hover and squashes on press) opens the full
  reply in the same corner, with a reply field under it. It stays until a click outside it.
- A question from Claude (AskUserQuestion) shows as a question card: keycap numbers, a "Suggested" label on the
  recommended option.
- Faces, speech bubble style: happy (green), excited (green, three sparkles that pulse and glow in turn), sad (blue),
  lots (yellow, wide eyes: "a big answer, read all"). No upset: a failure is sad.

## 2. How it works

### 2.1 Sending (no panel, no MCP)
- `Chord::QuickMessage`, Ctrl+Space by default, no repeat (`fb-tabs/src/keymap.rs`). `Shell::on_chord` opens the bar.
  The key can be changed on the settings page (2.5; Max, 2026-12-09: "let it be remappable"): `keymap::quick_key()` /
  `set_quick_key()`, read by `chord_with(k, terminal, quick)` like the terminal's key. A focused terminal keeps the key
  (Ctrl+Space sends NUL there, as now). A saved terminal key equal to the quick key is refused and falls back to
  Ctrl+` (`TermPrefs::from_json`, checked against the quick key); the settings page notes it once.
- Every page (Max, 2026-12-09: "ctrl space isnt working on every page ... make sure it works on every page overriding
  whatever keybind it has by default"; komplett.no failed, about:blank worked). What was found:
  - The key does reach the app on such pages: posted `WM_KEYDOWN`s into the engine's window on a test page with a
    focused field, a field in a frame from another site, and capture-phase `keydown`/`keypress`/`keyup` handlers that
    `preventDefault` and `stopImmediatePropagation` were all heard and taken by the `AcceleratorKeyPressed` hook
    (`host.rs`, `page_keys.heard` in the e2e state), and so was komplett.no itself. The page's handlers never see the
    `keydown`; the `keypress` of the character still reaches them (the hook only stops the key down).
  - Max's log (2026-12-09 06:46:55Z to 06:47:03Z) shows 9 page stills in 8 s: the bar opened on each press and was
    gone again before the next. Most likely cause (not reproduced with a physical key): when the bar opens from the
    page path the keys move from the engine's window to ours, the bar's field gets a blur in that move, and
    `quick_blurred` closed the bar at once, since our window was in front. On about:blank the move is quicker.
    **Unconfirmed** (checked 2026-12-09): `quick-page-keys` passes on this branch with the old blur-close put back
    (`quick_blurred` closing at once, no watch; the build otherwise this branch's, since 72724ff has no `os-key`), so
    the e2e does not reproduce the bug. The fix that does not rest on this cause is the key from Windows below.
  - Ruled out: the page's handlers, a focused field, a frame, the page still loading, an input method (only nb-NO is
    installed), another program's hot key on Ctrl+Space (a `RegisterHotKey` probe got it).
- What changed:
  - The blur guard (`quick_window::quick_blur_settled`, 2026-12-09 since the bar is a window of its own, 2.2): the
    bar's window holds the keys while it is open (it is activated; the main window stays its owner). When it loses
    them, whether a mouse button was down is read at once and where the keys went 80 ms later. The main window has
    them by a click (the page, the chrome): the bar closes. Another app is in front: it stays, and its field takes
    the keys again when the main window comes back (`quick_main_active`, from the main window's `WM_ACTIVATE`). Else
    nobody chose to take them (a page's script focusing its own field): the bar's window takes them back; 3 take-backs
    in a row that do not give it the keys close the bar. The count starts from 0 again once the field kept the keys
    for 3 s since the last take-back (`TAKE_BACK_QUIET`): a page that takes them now and then over a long message does
    not close the bar. When Windows already counts the bar's window as holding the
    keys, no focus message comes, so Slint is told (`WindowActiveChanged`). A close gives the keys back to the main
    window and the page at once, not after the motion. The old 250 ms watch is gone.
  - The bar window's focus is read from its own window procedure (`WM_SETFOCUS`, `WM_KILLFOCUS`; `listen_focus`):
    winit's `Focused` never came for this window on the hidden desktop (seen 2026-12-09, review fix: its `Moved` and
    `Resized` came), so the blur guard above never ran there before; whether it ran on a screen is not known. A return to the bar's window clears the "another app was in front" mark, so a
    later click on the page after an Alt+Tab back closes the bar instead of giving it the keys again. A click made the
    main window active also counts when it is only the thread's active window (the e2e's hidden desktop, where none
    of our windows is ever in front).
  - The main window's own Slint focus moves to its neutral key scope at each open (`blur-address`), as the bar's field
    in the main window did before: the address field, find or a page of ours no longer counts as "took the keys" at
    the close, so with Blur and Both the page gets the keys back after Escape.
  - The key from Windows itself (`fb_win::front_key`, `quick_key_glue.rs`): while one of our windows is the foreground
    window (the main window or the bar's own, `front_key::install_companion` / `is_ours`) and neither the terminal has
    the keys nor the settings page waits for a key, the quick key is registered with `RegisterHotKey`
    (`MOD_NOREPEAT`) on the main window. The main window's deactivation in favour of the bar's window (`WM_ACTIVATE`'s
    `lParam` names it) keeps the key, so the komplett.no fix holds while the bar is open; the bar's window losing the
    front to another app drops it. It is unregistered at once when our windows stop being
    active (in the window procedure itself, once the window's thread handles `WM_ACTIVATE`), when the terminal takes
    the keys (any way: a click on its body, Tab, its find field; `changed term-focused` in `app.slint` syncs it), while
    a key is recorded, and re-registered after a remap. A press that still comes as the key is dropped goes where Slint
    would have sent it: to the terminal's body as typing (NUL for Ctrl+Space), to the settings page waiting for a key
    as that key, nowhere in the terminal's find field. A press while another window is in front does nothing (the
    thread was busy as the window lost the front). Windows hands a hot key to its window before any input method, engine or page sees
    the key, so no page can keep it, and the page gets no `keypress` either. It is never a key for the whole desktop:
    another app in front gets the key as usual. If Windows refuses (another program holds the key), the accelerator
    hook path still works and a warning is logged. Never registered under `--e2e` (a hot key belongs to the whole
    session); the e2e posts the window's `WM_HOTKEY` (`front-key`) and reads what would be registered
    (`settings.quick_key.front_key`).
- Enter returns `UiAct::QuickSend(text)`. The glue writes it into the terminal's tab with a new
  `Panel::send_text(text)` (next to `Panel::paste`, `term.rs`): clear the selection, scroll to the bottom, write
  `paste_bytes(text, true)` (bracketed paste), then a separate `\r` 80 ms later from a `slint::Timer`, so Claude's
  input box reads it as submit and not as a newline in the paste.
- Safety gates. Text is only written when all hold, else a sad card says why and offers one button:
  - the tab exists, has not ended and is not loading (`term_ready`);
  - a Claude Code session runs in the tab (review of PR 36, 2026-12-08). Bracketed paste alone is no proof: bash
    (readline 8.1+), zsh, fish and Python's prompt turn it on too, so a WSL tab back at bash after Claude exited would
    run the text as a command. The helper's MCP server (`--helper-mcp`, which Claude Code starts and ends with the
    session) sends a `session` request at its start with its `FB_TERM_ID` and its pid; the app keeps a handle to that
    process (`fb_win::proc_watch`, `Panel::ai_started`) and the tab is live only while it runs. A crash ends it too.
    A WSL Claude is expected to get no helper (its shell gets no `FB_HELPER_*` unless `WSLENV` passes them), so it is
    never live and the bar refuses there (expected, not checked). The Enter after the paste is not written either if
    the session ended in those 80 ms;
  - the program asked for bracketed paste (DECSET 2004), so the paste reaches Claude's input box whole;
  - no permission prompt or question menu is waiting (the hook state in 2.3). If one is, the card says "Claude is
    waiting for you" with "Open terminal".
- No session yet: the send makes the panel hidden (the `prestart_terminal` path, `term_glue.rs`) with `claude`, and
  holds the text until the tab is ready (up to 15 s), whatever "New terminal tabs start with" says. A tab with only a
  shell (Claude exited, no bracketed paste) gets the card "Claude is not running" with "Start Claude" (types `claude`
  and Enter, then sends). A tab with bracketed paste but no session (another program, bash, or Claude started without
  the shim) gets "Claude is not connected" with "Open terminal": nothing is typed into it. "Start Claude" types the
  command only into a tab that is not loading, has no session and no bracketed paste; else it holds the text again.
- Claude busy (a turn running): the text is still sent (Claude Code queues it); the bar says "Queued" in the pinch.

### 2.2 The bar
- A window of its own over the live page (`quick_window.rs`, `QuickWindow` in `quick.slint`; Max, 2026-12-09: "ctrl
  space has a startup time, fix that so its more responsive"). Until then it was drawn in the main window, so the
  page's view (a child window) had to hide behind a still first: 100 to 230 ms from the key to the first frame (2.6).
  - Two windows, made ahead about 0.6 s after the start, owned by the main window (no taskbar button, minimised
    with it), born off every screen and hidden. The Slint window (`QuickWindow`) is layered at alpha 1: not seen, it
    holds the keys, the caret, the input method and the clicks. Its pictures go to a layered window of our own that
    it owns (so always just above it) and that lets the pointer through: each frame is the Slint window's snapshot
    (`take_snapshot`, real alpha), premultiplied and put with `UpdateLayeredWindow` (`fb_win::layered::put_pixels`).
    The pill's round ends and its glow sit on the page itself. Windows refuses `UpdateLayeredWindow` on winit's
    own window (error 87, seen 2026-12-09; a window of fb-win's takes the same pixels), hence the second window.
  - Placed on the page area's foot, in its middle: the pill is the page area's width less 24 px each side, at most
    560 px, plus 24 px of glow room each side; 162 px tall (4 lines at most). It follows the window as it moves, and
    the page area as it changes with no move (the sidebar's slide, the terminal panel, a page gone fullscreen: looked
    at every 50 ms). Hidden, it still goes with the page area (moved there on each move, resize or scale change), so
    it has that monitor's scale before an open. An open whose window has another scale than the main window's waits
    for its `ScaleFactorChanged`, at most 150 ms (`SCALE_WAIT`), then shows anyway. Minimised with the main window,
    both its windows hide (the picture is owned by the bar's window, which Windows does not hide with its owner's);
    they come back with it.
  - The glow under the pill, "Rainbow echo" (Max's pick of 2026-12-11, `docs/mockups/2026-12-11-quick-glow-adaptive.html`
    row 5; his words: "5Rainbow echo", after "the glow ... is too harsh on dark bgs though it's fine on lighter bgs
    ... i'd like the gradient or fade glow to be more gradual" and "can it adapt to the bg"). Drawn in Rust under the
    Slint picture (`quick_glow.rs`, `QuickWin::screen_bytes`), not by Slint: the software renderer draws no blur and
    rounds each blend, and a colour per column and a strength per page need exact sums.
    - Colours: the ring's own top edge along the bar (quick.slint's `Ring`: #ffa64a at the far left, #ffb03a, #4fe08a
      at 36 %, #4f8bff at 70 %, #7a6cff, #a964ff at the far right). A unit test reads the stops out of quick.slint.
    - Strength: alpha at the pill's edge = 0.16 + 0.22 * min(1, 1.6 * L), L the WCAG relative luminance of the page's
      average colour under the bar (dimmed first in Dim and Both: the dim is under the bar). #121212 gives 0.16,
      #f4f4f4 gives 0.38, #14857a about 0.33. Not tuned: the shots matched the mockup.
    - Shape: from a box 6 px inside the pill and 6 px lower (its foot is the pill's foot), out to 22 px, on
      (1 - t)^3 (1 + 3t): close to a Gaussian, flat at both ends, no plateau and no band. A 4 by 4 ordered dither
      keeps the faint tail smooth. It comes in over the open's second half (`glow-o`), and in the pinch fades with
      the pill and goes as the dot lights. It ends 22 px under the pill, inside the window's 26 px foot; `quick-bar`
      and `quick-glow` check the window's foot row and side columns stay fully see-through (`edge_alpha` 0).
    - The page's colour (`quick_tone.rs`): DevTools' `Page.captureScreenshot` of the whole viewport (no clip, scale 1,
      from the surface, a JPEG at quality 40, `optimizeForSpeed`); a worker thread decodes it (`zune-jpeg`, the
      version Slint already ships) and averages the stretch under the bar and its glow in linear light. Why: it is the
      page's real pixels (photos and gradients too, which a script reading the computed background cannot see), the
      page alone (never the bar's own glow, another window), nothing heavy on the window's thread (a whole page still
      through WebView2's `CapturePreview` took over 250 ms there on Max's 4K screen), headless, and it reads nothing
      of the profile; only the average colour is kept, in memory. Cost at about a 4K page area (3535 by 2158 px, e2e
      `quick-tone-cost`, 5 runs): a flat page's answer 64 KB, a read 85 to 122 ms, the first colour (read at the open)
      100 to 130 ms after the open (180 in a run under load); a page of random noise (worse than any photo) 3.3 MB, a
      read 190 to 230 ms, the first colour 200 to 250 ms (330 under load). Those were measured with the read at once;
      since the review of 2026-12-12 an open whose colour is known reads again only after its motion (the next colour
      255 to 270 ms after the open, 365 to 378 on noise, the glow drawn from the known colour all along), and an open
      with no colour known (right after a navigation, before its read ahead, printed by `quick-tone-cost`) gets its
      first colour 94 to 97 ms after the open (a read 83 to 86 ms, flat page, 4K). As a PNG the same reads were 157 KB
      and 31 MB, the noise read 1.3 s: hence the JPEG. The clipped read before was 25 to 35 ms, but it flashed. The
      open's first frame stays 5 to 15 ms and its motion ends at 202 to 218 ms (once 276 under load). With a read
      ahead the open starts from its page's colour anyway; these times matter only for a page not read yet. Read ahead
      while the bar is closed (only once it has been opened in this run), once per loaded page (tab, navigation and load count are the key) once it has been in
      front for 500 ms (`WARM_AFTER`: a redirect or tabs gone through with the keys cost no capture): the first
      DevTools read of a page took 0.5 to 1.5 s in the e2e, later ones 25 to 140 ms. At the open: with its page's
      colour known, the next read waits for the open's motion to end (260 ms), because a read's answer over a 4K page
      of noise held a step of the motion up to 49 ms (e2e `quick-tone-cost`, 2026-12-12; after: 22.5 to 23.6 ms,
      checked: at most 15 ms over the flat page's); with none known, read in the turn after the open's first frame
      (the open never waits for it). Then every 400 ms while open and the page is on the screen (a scroll, a
      navigation); not behind the still (Blur, Both) nor while minimised. One decode at a time: no read starts while a
      worker still decodes the last picture (even one given up), so two 4K decodes never overlap. A new colour eases
      in over 200 ms. An open with no colour for its page yet keeps the glow unseen until the first read, then fades
      it in (a glow solved for a guessed grey looked like the old harsh one for that moment on an HDR screen); no read
      by 1.5 s: it fades in for #808080, and a later read eases to the page's colour. A read ahead still under way at
      the open is kept. A read may take 4 s before it is given up (well over the slowest first read). A failed read
      (an error, a picture that does not decode, no answer) waits 2 s before the next try on that page, doubled for
      each failure in a row up to 32 s; while the bar is closed a page is given up after 3 failures in a row, so a
      page that never gives a picture (an internal page, a PDF viewer) costs no DevTools calls in the background.
      Review of 2026-12-11: before this a failed read was asked again every 400 ms. The answers have their own ids
      (`TONE_IDS`), are taken as they come, and never reach the e2e's answers.
    - What it costs in the background (review of 2026-12-12): each read is a whole-viewport capture, at about a 4K
      page area 85 to 230 ms of the engine's and a worker's time and a decoded picture of about 23 MB for that while,
      once per page that stays loaded and in front for 500 ms, once the bar has been opened in this run (the old clipped
      read was a picture of about 160 px, but it flashed). While the bar is open, the same every 400 ms. A cheaper way
      if this shows: one frame of `Page.startScreencast` at a small `maxWidth` (the engine scales it down; starting
      and stopping one flashed in no frame in a screening), which needs DevTools events in `fb-web`. Any new way must
      pass `quick-flicker` first.
    - The flash (Max, 2026-12-12, on the combined build of 2026-12-11: "the screen flickers in flare browser, when I
      create a new tab or right before a search finishes loading it flashes the screen, don't think that was there
      before", and "if I open the ctrl space message bar it flashes the screen repeatedly like once a second, until I
      close it"). The cause was this read: it first asked for a clip of the stretch at a low scale. With a clip (at
      any scale) the page is drawn moved and scaled on the screen for a frame or more (most likely the engine
      emulating another viewport for the capture; the page itself sees no event, only the pictures show it). The read
      ahead once each page had loaded gave the flash on a new tab and at the end of a load; the reads every 400 ms
      gave the repeated one while the bar was open. e2e `quick-flicker` proves it headless: a page green on top with a
      magenta band under the bar, recorded with `PrintWindow` every few ms (the page's view included) while the page
      counts `resize`, `visualViewport` changes, a new `devicePixelRatio` (its `matchMedia`), `ResizeObserver` calls
      and changed viewport facts in each animation frame. A real viewport emulation
      (`Emulation.setDeviceMetricsOverride`, the control) is seen by both. Twelve clipped captures through DevTools:
      32 to 39 frames of about 220 lost the green (share 0), the same at scale 1, and the page saw no event at all
      (only the pictures show it). The whole viewport at scale 1, and a page script, flashed in none. The old app: a
      new tab 2 flashed frames, a navigation 2, the bar open 4 s 29 (10 reads). This build: 0, 0 and 0, the colour
      read (#c0208c), the first colour 71 to 140 ms after the open with the read at once (255 to 257 ms since the read
      waits for the motion, the colour known all along), a read 57 to 67 ms (page area 2140 by 1663 px, scale 2.25).
      Never add a clip or a scale to the capture (`quick_tone::shot_params`, unit-tested).
    - `quick-flicker` also (review of 2026-12-12): a second detector, blips, judges any page by its mean colour (it
      leaves the colour it settled on and is back within 150 ms; a new page stays). With it the moment a tab is made
      is recorded from before Ctrl+T, judged from the new tab's first page frame on, and a clipped capture over the
      new tab's page is the control (it shows as blips). The old build fails there too (2 to 3 frames, #f4f4f4 over
      the dark new-tab page). Each app step must see a read while recorded, and the recorder must keep a median frame
      gap of 33 ms or less, so a flash of two frames (the old read's) is seen; one of a single frame may pass (7 to 14
      here, 16 to 26 on CI) (else "the recorder too slow", not a pass). Seen in some runs of both the old and the
      fixed build: one white frame as a new tab's view is made, over the bare ground, before its page's first frame
      and so before any read. Not the glow's; printed as a NOTE, not fixed here (most likely the engine's default
      white before its first paint: with `WEBVIEW2_DEFAULT_BACKGROUND_COLOR` at `FF121212` it came in 0 of 5 runs,
      against 5 of 9 without; whether the screen shows it as PrintWindow does is not proven). Also seen, in about 1 of
      10 runs of `quick-tone-cost` on this build, the builder's and the old clipped read's alike: the browser's
      process ends on the navigation to `/noise`.
    - The read ahead starts with the bar's first open of the run (audit 2026-12-13, finding 8, as the review of
      2026-12-11 asked): a person who never uses the bar pays for no capture. That first open has no colour yet: the
      glow waits for its read (0.5 to 1.5 s the first time) and fades in, or comes in for a middle grey at 1.5 s. Later
      opens start from their page's colour. It runs in the engine, once per loaded page, and stops on failures
      (above).
    - Cost (release, headless, scale 2.25, linear blend, the pill at full width): premultiply about 1 ms, the glow
      about 2.3 ms more; the colour table (256 places by 65 alphas, about 2.5 ms) is made again only when the
      blend, the pill's full width, the scale or (on a linear screen only) the page's colour changes. It is solved
      over the colour the ease goes to (the page has already changed) and only the strength eases, so a new colour
      makes it once, not in each frame of the 200 ms ease; a read ahead makes it before the open, so the open's
      frames do not. The e2e checks both (`glow_builds`). The e2e's frames at 2.25 stay 7 to 11 ms, as before.
    - The bug behind "too harsh on dark bgs" (found 2026-12-11; the note of the earlier fix said the blend path was
      fine, which was wrong for Max's screen): Max's screen has Windows' advanced colour (HDR) on
      (`DisplayConfigGetDeviceInfo`: enabled, 10 bits). Then DWM blends layered windows in linear light, while the
      design and every web page blend in sRGB. The bytes were right (alpha 51 = 20 % at scale 1, 2 and 2.25, Slint's
      snapshot is straight RGBA and `premultiplied_bgra` is right), but blended in linear light over #121212 the 20 %
      violet looks like 43 % (model: (68, 63, 112); Max's screenshot: (74, 68, 122), a linear fit of 0.24 in all three
      channels along the whole fade, where an sRGB fit gives 0.44 to 0.49 and disagrees between channels). On light
      pages linear light makes a glow weaker instead. Fix: `fb_win::advanced_color` reads whether the bar's screen
      blends in linear light (when the window is made, and after each open on a worker thread: the display queries
      ask the driver, and the open's motion must not wait for them; `blend_check_ms` in the e2e state); then each
      pixel's alpha and colour
      are solved so the linear blend over the page's colour gives what the design's sRGB blend gives
      (`quick_glow::solve`; the design's own alpha is kept where it can be, for more of the 8 bits). The test
      `the_glow_on_the_screen_is_as_strong_as_designed` takes the exact bytes for `UpdateLayeredWindow` from a
      headless render at scale 2.25, blends them as DWM does (both ways) over dark, light and coloured pages and
      checks the look against the design at 1, 6, 11 and 16 px under the pill (within 0.015). The e2e can force the
      blend (`quick-blend`). What these tests prove: the bytes match the model of DWM (`quick_glow::dwm_over`).
      `solve` is that model's exact inverse, so they pass by construction once the model is right; they cannot show
      that the model is what DWM does. Shots: `docs/screenshots/quick/glow-dark.png`, `glow-light.png`,
      `glow-colour.png`. These are model composites (`quick-glow`'s `-seen` pictures: the bytes blended by
      `dwm_over` over a flat colour), not captures of a screen.
    - The solve is exact only over the page's average colour under the bar. DWM blends against the real pixel under
      each glow pixel, so on an HDR screen the glow looks a little weaker than designed over parts lighter than the
      average (white text on a dark page) and a little stronger over darker ones; the ring's soft edge pixels are
      blended in linear light too. A colour per column along the bar could narrow this; not done.
    - Left open: the fit to Max's screenshot needs 1.2 times the alpha the bytes carry (0.24, not 0.20) even in
      linear light; the cause is not known (the HDR screenshot's own mapping is the likeliest). It needs one new
      screenshot on his screen after this fix, of the bar over #121212 and #f4f4f4, measured 1, 6 and 11 px under
      the pill against the design (0.16 and 0.38), before the PR merges. Until then the fix is shown against the
      model only. The dim window, the work glow's windows and the send dot are layered
      too and have the same linear blend; not changed here.
  - Only the pill takes the pointer (review of 2026-12-09: the window's whole 608 x 162 box caught clicks, the wheel
    and the hover above a one-line pill). The Slint window's shape (`SetWindowRgn`) is the pill's full box with its
    round ends, set again as its lines grow; once the bar starts to go (a cancel, the pinch, "Queued") the shape is
    empty and nothing of it takes the pointer. A click on the page or the chrome, the glow and the room above the pill
    included, goes there and closes the bar (the main window takes the keys: the blur guard, 2.1). `quick-bar` checks
    the shape read back and Windows' own hit test (`WindowFromPoint`): the bar at the pill's middle, not above it.
  - With Dim or Both an open corner card is under the dim too (dimmed), and a click on it goes to the dim, which
    closes the bar.
  - An open corner card stays under the bar (raised when the card shows or the bar opens).
- Backgrounds (the same setting drives the address bar):
  - Off: nothing over the page. No still is made and the view never hides.
  - Dim: a black layered window over the page area (`fb_win::dim_window`, alpha 82 of 255, about the omni's 0.32)
    just under the bar, fading in with the open. It never takes the keys; a click on it closes the bar.
  - Blur and Both still need the page's still (`Shell::set_quick_still`): the shell hides the view behind the
    blurred still as before (Rust blur: scale down 4x, three box blur passes, scale up, on a worker thread, cached
    per still). The bar does not wait for it: it shows at once over the live page and the still comes under it
    about 45 to 75 ms later (the bar and its dim are raised above the still's cover when the cover comes). Both adds
    the dim window.
- Motion, stepped by Rust every 16 ms (each step a new snapshot, so it plays under the e2e too; `quick_window::Motion`):
  - Open: "Slit", 260 ms (`open_look`). Max, 2026-12-12: "the opening and closing animation for the quick message is
    not good the blue dot appears super quick then disappears and doesn't flow well with the bar since the bar is
    dark grey and the dot is blue". He was shown `docs/mockups/2026-12-12-quick-open-motion.html` and picked
    "4. Slit260 ms open, 180 ms close". It opens like an eye: a thin rainbow line (the bar's own edge) draws out to
    the full width, then opens up to the bar's height about its middle line. There is no dot. With t the open's
    progress (0 to 1), share(t, a, len) = clamp((t - a) / len), H the one-line height (52 px) and W, Hfull the
    pill's full size:
    - width: H * 0.2 + (W - H * 0.2) * easeOutCubic(share(t, 0, 0.5))
    - height: 3 px + (Hfull - 3 px) * easeInOutCubic(share(t, 0.38, 0.62)), centred on the full pill's middle line
    - rainbow ring opacity share(t, 0, 0.12), grey fill share(t, 0.35, 0.3), content (field, caret, send button)
      share(t, 0.7, 0.3), glow share(t, 0.5, 0.5), dim share(t, 0, 0.6)
    - The pill's window shape follows the pill's box in each step of the open (a click beside the line reaches the
      page), and the whole pill's box once open. The glow (`quick_glow.rs`) follows the box too.
    - Below the one-line height the ring's corners are drawn in Rust at that radius with the same 1.5 px stroke
      (`quick_ring.rs`; an SVG drawn smaller thins its stroke with it), and the line's two straight edges are half
      its height each while it is 3 px tall, so no see-through row shows between them. At the full height the corner
      SVGs draw as before. Unit tests check a clean line at scales 1, 1.5 and 2.25 (`quick_window` tests).
  - Cancel (Escape, its key again, a click outside): the same look played backward in 180 ms, to nothing.
  - Send: "Pinch to a dot" as before (360 ms; with "Queued" under the dot, its 1 s beat).
  - A press of the key while it goes opens it again from how far it still was: the open and the cancel are one look,
    so the frame does not jump.
  - The open's frames, drawn by the app with the look held (e2e `quick-bar`, `quick-snapshot` with `at`):
    `docs/screenshots/quick/open-010.png` (10 %), `open-030.png`, `open-050.png`, `open-075.png`, `open-100.png`.
  - A key before the window is styled (about the first 0.6 s) or while it waits for its scale: the bar shows with its
    whole open motion once it is ready; the "open" step is noted only for an open that was seen.
  - `Motion.reduce` (Windows' animation effects off): it shows and goes at once.
- After the send (Max's pick, 2026-12-09: variant 5 "Pulsing rainbow dot" of
  `docs/mockups/2026-12-09-send-indicator.html`, asked with the mockup open in Zen; `quick_dot.rs`): the dot of the
  pinch stays and shows the message went out and Claude is on it.
  - Hand-over: at 60 % of the pinch (216 ms, the bar's dot fully lit, before it would shrink away) the bar stops
    drawing its dot (`hand-off` in `quick.slint`) and the send dot takes over at the same place, the pill's middle, one
    dot's height above its foot. The white dot fades out (260 ms), a dot in the work glow's colours (#bc82f3,
    #f5b9ea, #8d9fff, #ff6778, #ffba71, #c686ff, a conic gradient) fades in over it (200 ms), and the whole shrinks to
    46 % (300 ms, the mockup's `cubic-bezier(0.16, 1, 0.3, 1)`). Then it turns once in 2.4 s and breathes (0.86 to
    1.12 in 1.5 s, ease-in-out), its halo from 10 px blur, 2 px spread in #bc82f3 at 60 % to 22 px, 7 px in #ff6778 at
    40 %. "Queued" still plays under it for its 1 s.
  - It is drawn in Rust (`quick_dot::paint`, premultiplied BGRA) into a layered window of its own, owned by the main
    window and made at the first send (`fb_win::layered::create_overlay`: click-through, never activated, off the
    taskbar), and put on the screen every 16 ms with `UpdateLayeredWindow`; the picture is clipped to the page area.
    The window is made at the send, before the bar is told to hand over: with no window or no place for it the bar
    keeps its own dot to the end of the pinch and no send dot comes. Once settled, the waiting dot is put on the
    screen about 30 times a second (`WAIT_STEP`); a frame like the last is not put again (the still dot without
    animation effects is put once); nothing is drawn while the main window is minimised (its wait still runs).
    Not Slint: the software renderer has no conic gradient or blur, and the endings go far outside the bar's window.
    A frame of the waiting dot is about 90 x 90 device px at 2.25 scale and costs about 0.3 to 1.5 ms (painted and
    put); the burst's, up to some 650 px across, worked out per 2 x 2 block once the dot is over 120 px in radius,
    at most about 5 ms (14 to 20 ms before the blocks, on a busy PC).
  - It stays until Claude starts on the message, whichever comes first:
    - Claude's first browser action in the turn, the same signal that lights the work glow (the helper's first request
      that is not quiet and not a list of the tabs alone, `helper_host.rs`): it bursts out into the glow, to 5 times its size as it fades (560 ms). With
      the glow turned off ("show_work": false) it only fades.
    - A card (`show_card`, the stop hook's fallback, a notice or question, a refusal of a held text): it glides to the
      card's bottom-left corner, 28 px in (340 ms), shrinking to 60 %, and fades from 280 ms over 200 ms as the card
      rises in. The card itself shows at once (a clean hand-off; the mockup's card growing out of the dot as a circle
      is not done: the card is its own window).
    - The turn ends with no card (the stop hook of a turn that was not the bar's, an idle prompt, Escape in the
      terminal, the session's shell ending), or 60 s pass (`WAIT_MAX`): it fades (260 ms).
    - The bar opens again (its key): the dot goes at once.
    - An ending that comes in the 216 ms before the hand-over (an action, a card, the turn's end; for example a held
      text refused at once) is kept and played as soon as the dot is there, so the dot never waits for a turn that
      already ended or next to a card already shown.
    - The dot belongs to the terminal tab its text went to (2.8): another agent's hooks do not end its wait. An
      action in the page still ends it, whichever agent made it.
  - A text queued behind a turn that runs ("Queued") would otherwise take that turn's actions, card and end for its
    own: its dot is armed only once the prompt hook says its own prompt began a turn. Its 60 s count from the send
    and start again at the arming, so a text queued behind a turn of more than 60 s loses its dot before its turn.
    A text held while a session starts is armed at once (no other turn runs).
  - It never takes the keys or a click: the page under it stays live. It hides with the main window when it is
    minimised (an owned window), and goes with the page area as the window moves or the page area changes (its
    place is read again at each frame). It is raised over the card only while one of our windows is in front, and
    on its glide into the card it stays above it: the card's own raise over the glow's windows (each frame of its
    rise) leaves the dot's window out, and each placing of the card raises the dot again after it (a card just
    shown comes over it too). A burst is raised over the glow's
    windows the same request may just have shown.
  - Without Windows' animation effects (`Motion.reduce`; there is no pinch then): a still rainbow dot at the bar's
    middle that goes at once on any ending.
- Its key toggles it (Max, 2026-12-09: "make sure ctrl space closes the bar as well as opening it"): pressed while
  it is open, `Shell::open_quick` returns `UiAct::CloseQuick` and the bar cancels as by Escape. It comes by the key
  from Windows (`WM_HOTKEY` on the main window, registered while the bar's window is in front too) and by Slint's
  key path in the bar's own window (the field forwards the app's chords, `QuickBar.key`, `window_chord` in
  `main.rs`, so Ctrl+L, Ctrl+T and the rest also act from it). The bar keeps a text that was not sent
  (2026-12-23, it opened empty before): it opens with it, all selected, so typing starts a new one. A text refused
  later (a session that did not start) and a refused reply from the card come back there too; a sent one is gone. More
  than one of them: the last one first, then the one before it.
- Esc or a click outside closes it. Empty Enter does nothing. Shift+Enter is a new line (the bar grows to 4 lines,
  then scrolls). The bar keeps no history in this PR.

### 2.3 Replies and questions (helper bridge)
- New MCP tool `show_card` (always listed, pre-allowed so it never prompts, `quiet()` so it does not light the glow):
  `mood` (happy, excited, sad, lots), `title` (up to 80 characters), `verdict` (up to 240), optional `table` (up to 4
  columns by 6 rows, cells up to 40), `body` (markdown, up to 48 KiB, the full reply for Read all). The verdict, the
  cells and the body may hold markdown links to web pages (2.4, Links).
- Claude is told to call it only for prompts from the bar: the `UserPromptSubmit` hook's note (fresh each turn, so it
  works in a session that is already running) adds a short rule when the prompt was sent by the bar. The host knows
  this with a one-shot flag set by the send and the prompt's text matched. The system prompt gets one line too.
- Fallback: the `Stop` hook reads its stdin (capped at 256 KiB, 2 s deadline; `stop_hook_active` respected) and sends
  `last_assistant_message`, or the last assistant text from the tail of `transcript_path` when that field is missing.
  If a bar turn ends with no `show_card`, the card shows the message's first line as the title, mood happy, the rest
  as the body with Read all. Nothing prints on the hook's stdout.
- Questions: a new `PreToolUse` hook with matcher `AskUserQuestion` sends the questions (text, header, options with
  labels and descriptions, multiSelect) and returns no decision, so Claude's own picker still works in the panel. The
  card shows each option with its keycap number and "Suggested" on an option whose label ends in "(Recommended)". A
  click (or the number key while the card has focus) types the option's number into the terminal; "Other" opens the
  card's field and types the text and Enter. A first live check confirms the picker's keys on the installed Claude
  Code; if they differ, the card falls back to "Open terminal".
- Status (2026-12-08): the live check is NOT done yet. It needs the logged-in Claude Code (2.1.339 on Max's PC), which
  writes under `~/.claude` and spends the account, so it is a step for Max by hand. Until it is done,
  `quick_send::PICKER_KEYS_CONFIRMED` is false: a question card lists the options with "Suggested" but offers no
  picks and no Other, only "Open terminal" ("Answer in the terminal."). The pick code stays, tested with the flag on.
  The check: in the terminal panel run `claude`, ask it to use AskUserQuestion with one single-choice question of 3
  options, and confirm that (1) pressing `2` selects and submits option 2 at once (no Enter needed), and (2) Other is
  option 4 (`3` options + 1), and that pressing `4` opens its text field. If both hold, set the flag to true and
  update `quick-card`'s question part; if not, leave it false.
- A `Notification` hook (permission prompts, idle prompts) shows a small card "Claude needs you" with "Open terminal",
  because a hidden panel would otherwise hang the turn unseen.
- Every text from Claude goes through `clean_text` before Slint shows it.
- Each of these requests names the terminal tab it came from (`FB_TERM_ID`), and changes that tab's agent only (2.8).

### 2.4 The corner card
- Its own Slint window owned by the main window (the detached terminal's pattern, `term_glue.rs:537`): borderless,
  rounded (DWM round corners; transparent window if winit allows it on the software renderer, else an opaque card on
  the page colour), placed at the page area's bottom-right, 16 px in, re-placed on every move and resize. It shows
  without taking focus (gist mode never steals the caret from a page form) and above the glow windows.
- Gist: the rainbow ring, the face at 28 px top right, title, verdict, a small table if given, Read all when there is
  a body. A new card replaces the old one.
- Closing (Max, 2026-12-09, second try: "dont have a x to close button"; fourth try: "not time based but you remove
  them by clicking them or clicking something on the site otherwise assume the user is reading the message"): no card
  has a close button and none goes by time. A click anywhere on a card that is not a link or one of its buttons (Read
  all, Open terminal, Start Claude, the options) closes it; so does a click in the main window (the page or the
  chrome; the left button's state is read on the 50 ms tick, with the main window in front and the pointer not over
  the card: a press is the button down now and up at the last look, or Windows' "pressed since" bit, so a quick
  click or a touchpad tap between two ticks counts too; the bit is cleared when a card comes, so an older press does
  not close it) and Escape while it has the keys. A notice ("Claude needs you", a permission prompt) is plain text:
  an address in it (one Claude wants to fetch) is no link, and a click on it closes the notice. A question stays on a click in the main window (its menu waits); a click
  on it closes it: nothing is lost, as the question's menu still waits in the terminal and the bar still refuses to
  send ("Claude is waiting for you") until it is answered there. A click on one of a question's options does not
  close it (the option takes the click, even while picks are off). While a question's Other field is open, a click on
  the card does not close it (it would lose the typed text). The time of the second try (the "Close reply cards
  after" row, `quick_message.card_close_s`, the hover hold) is gone; an older file's `card_close_s` is left there and
  never read.
- Links (Max, 2026-12-09: "the names in the tables could be links and it would open the page in the tab that im
  currently in, and the message should not disappear"; `card_body.rs`): a markdown link `[words](address)`, an
  autolink `<https://...>` or a bare `https://...` address in a reply's verdict, its table's cells (`show_card`'s
  `table`, and the fallback card's verdict) and the full reply's paragraphs, lists and tables is a link when its
  address is a web page (`card_body::link_target`: `http` or `https` written out, then the address field's rule: a
  host, no login, at most 512 bytes). Any other link (`javascript:`, `file:`, `about:`, no scheme) shows its words
  only. In running text (`StyledText`) a link is in the link colour, underlined (Slint draws every link so) with a
  hand cursor over it; a table cell with a link is one link as a whole (its first web address; `CellText`: link
  colour, hand cursor, underlined on hover; only its words take the click, the room beside them closes the card).
  The words are Claude's and may come from a page ("Komplett Anker 100W" can point anywhere), so the host a link
  opens always shows (review of 2026-12-09): in running text after the link's words, "Anker (www.komplett.no)",
  unless the words hold it as a whole name ("komplett.com" does not hold `t.co`); on a cell, "Opens www.komplett.no" at the card's top left while the pointer is over it
  (`StyledText` tells no hover, so running text has the host written out). Every `[` and `]` that is not a link the
  card writes itself is escaped, and the result is then read by the parser `StyledText` uses (pulldown-cmark, Slint's
  options): a text with any HTML, image or link to an address `link_target` refuses (a form the card's own scan reads
  otherwise: link words over two lines, a space before the address, nested links, a reference definition, an
  unclosed code tick) shows as plain words. The scans are bounded (512 bytes of words, 2 KiB of address, the parsed
  address at most 512 bytes too), so a line of 48 KiB of `[` or `)` costs little on the UI thread. A click opens the page in the front tab (`Shell::helper_navigate`, the
  address checked again, so a reference link that `card_body` did not see is checked too) and the card stays, the
  full reply too (its navigation sends no `FocusPage`; whether a page that takes the keys after its load closes the
  full card is not checked: the e2e's card window never takes the keys). Titles and headings are plain
  text: a link there shows its words. `StyledText` takes every click in its box, link or not, so the card's own close
  area never sees a click on a reply's words: a release of the left button on the card stays pending until Slint has
  run its callbacks for it (the window's own `MouseInput` before Slint, a zero timer after); a link, a button or an
  option claims it, else it closes the card.
- `show_card` (helper) tells Claude it may use markdown links to web pages in the verdict, the cells and the body
  (tables with links too) and to make the names of things found on the web links to their pages; the bar's prompt
  note says so too. A link's address does not count toward a cell's 40 or the verdict's 240 characters and is never
  cut (`card_body::cut_words`; one link per cell, four per verdict, the rest show their words, written `https\://` so
  they are not found again), so a second check of the same card in the app gives the same card (a kept link is
  written with its parsed address). The raw cut before it (4096 characters as written, `card_body::cut_raw`) drops a
  link it runs through rather than keep half an address as a bare link.
- Full: the card grows upward to at most 70 % of the page height, scrolls the body (markdown: paragraphs, lists,
  bold, code, tables), and has a reply field at the bottom. The card takes focus here; it closes when it loses focus
  (a click on the page or anywhere else) or by Escape, not by a click inside it (its text, its links and its field
  take clicks). A reply goes through the same send path as the bar.
- Motion: the card rises 10 px to its place and fades in over 180 ms (ease-out cubic), and fades out over 120 ms
  (ease-in) before its window hides; a card shown again while it fades goes on from where it is. The fade is the
  window's own alpha (`SetLayeredWindowAttributes`). The window is made layered (`WS_EX_LAYERED`) once, when it is
  styled and still hidden, and stays so for its whole life (alpha 255 when still): each change of that style drops
  the window's pixels until its next frame, so turning it on and off around each motion could flash a blank frame.
  At that one change the whole window is drawn again (`repaint`). Without Windows' animation effects
  (`Motion.reduce`) it shows and hides at once.
- Its window is made a second after the start, out of sight (born at -32000, -32000, hidden by its HWND once styled),
  so a card only fills it and shows it: winit makes a window's HWND a moment after its first show, which made the
  first card wait for the next 50 ms tick for its styles.
- Question: as described in 2.3.
- Several cards (`card_queue.rs`, 2026-12-25): a question and "Claude needs you" wait their turn behind a card that is
  still open, and show when it closes. A new reply takes the place of an older reply. A refusal of a send shows at once;
  a question it covers comes back after it, before any newer reply. An agent's question leaves (shown or waiting) when
  it is answered, when that agent's turn starts or stops, when it ends, and when its row is clicked. For 1.5 s after a
  card came out of the queue a click on the page does not close it, and for 0.5 s a click on the card, its button or a
  link does nothing: that click was meant for the card before it. The queue holds 20 cards.
- Two browser windows: each has its own queue, and a card shows in its agent's window. When that window is not the one
  used last, a question or "Claude needs you" also shows a short notice there ("Claude 2 needs you", with the question
  and "Open terminal"). Both go when it is answered. A reply does not show in the other window: it can wait.
- A refused text keeps the tab it was for. The card names that agent, and its button goes to that tab, whatever tab is
  in front. A refused reply has no "Start": a new session does not know the conversation. The bar opens with the text.
- A half-typed reply stays with its agent: the next agent's card has its own field.
- With several agents, or with cards waiting, a foot line says whose card it is and how many wait ("Claude 2 · 1
  more waiting"). A card's reply, picks and "Open terminal" go to its own agent's tab. The full card has no foot
  line: it says the agent's name at its head and in its reply field ("Reply to Claude 2").
- The window gets the main window's `Theme`, `Px.scale` and `Motion.reduce` on every change.
- Faces: the four SVGs from `docs/mockups/faces/final`, rendered by Slint (PNG at 1x, 2x, 3x made by a script if the
  build's Slint has no SVG support). The excited face's sparkles are separate small images animated in Slint (scale
  and opacity in turn, 1.6 s), still when motion is reduced.
- Read all button: an outline pill; on hover a purple fill rises with a moving wave edge (two offset sine paths) and
  the label turns white where the fill covers it; on press it squashes (x 1.06, y 0.9) and springs back.

### 2.5 Settings
- `backdrop_prefs.rs` (copy of `term_prefs.rs`'s shape): `settings.json` key `overlay_backdrop`,
  `{"search": "dim", "quick": "off"}`; a broken or missing value keeps the default.
- Settings page, General: a "Backgrounds" card with the two rows (`Choice` buttons). No "Claude" in its words (the
  existing test checks it): "Quick message bar background". Its line names the current quick key.
- The quick key (2026-12-09): `quick_prefs.rs`, `settings.json` key `quick_message`, `{"key": "Ctrl+Space"}`. The
  Terminal section's Keys card has a second row, "Open the quick message bar", made from the same `KeyRow` as the
  terminal's (key cap, Change/Cancel, "Reset to Ctrl+Space"). The rules are the terminal key's (`keymap::check_key`):
  browser keys are refused with their name, so is the terminal's key (and the terminal's row refuses the quick key).
  One row waits at a time. Both keys are read together at the start (`quick_prefs::resolve`): the quick key first; a
  saved quick key that is refused, or equals the terminal key that is kept, falls back to Ctrl+Space with a note
  shown once (and the default is saved).
- No card time (Max, 2026-12-09, fourth try: "not time based"): the "Quick message" card with its "Close reply
  cards after" row is gone from General, and so is `quick_message.card_close_s`. A file from the build before keeps its
  `card_close_s`: it is never read, and a save of the key keeps it as it is (`quick_prefs::save_field`).

### 2.6 Responsiveness (Max, 2026-12-09: "it isnt super responsive")
- Measured with timing stamps (`quick_stamps.rs`): each open writes one log line, `quick bar timing: still 40 ms,
  hidden 65 ms, unveiled 103 ms, frame ...` or `quick card timing: shown 7 ms, frame ...`, and the e2e state has the
  last one (`quick.timing`, `card.timing`; `quick-bar` and `quick-card` print them). The bar's steps count from the key:
  the still came (the engine's `CapturePreview` PNG), the view hid (after the still was decoded and its cover shown),
  the cover went (the bar can be seen), the main window's next frame. The card's from its ask: its window made (only
  without the early window), shown, styled, its window's first frame. A parked e2e window draws only for a shot, so
  the e2e has no `frame` step, and its cover waits for frames that a parked window does not draw (up to its 150 ms),
  so its "unveiled" is later than on a screen, where the cover goes at the first frame after the view hid.
- Before (e2e, page area 2140 x 1663 device px at 2.25 scale, release build, 2026-12-09): the bar's first open still
  132 to 180 ms, hidden 157 to 197, unveiled 196 to 233; later opens (Off, Dim) still 41 to 48, hidden 65 to 76,
  unveiled 103 to 111 (Blur and Both: hidden about 95, the blur's own 50 ms). The first card: shown 0 ms, styled 49 to
  60 ms (it waited for the tick to get its HWND and styles).
- What was slow, and what changed:
  - The card's first show waited for its window: now made ahead (2.4), the first card shows in 7 to 9 ms with its
    styles.
  - The bar's unfold played under the still's cover and read as no motion: it now waits part way open under the
    cover and unfolds the rest from the frame the cover goes (2.2). Its first seen frame is no later than before (the
    bar could not be seen before the cover went anyway), but it is no earlier either.
  - The bar's own wait is the still: the engine's capture (about 40 ms on this page area, 130 to 180 ms for the first
    one after the start) and its decode and cover (about 25 ms on the UI thread). It is not changed here: the bar is
    drawn by the main window, which cannot draw over the page's view, so it needs the still; a bar in a window of its
    own over the live page would show at once but moves the keys into another window (the focus path of 2.1). Open.
- After (same setup, four `quick-bar` runs, 2026-12-09): the bar's time to its first seen frame did NOT improve. Its
  steps are as before: first open (Off) still 115 to 210 ms, hidden 143 to 239, unveiled 181 to 366; later opens
  still 44 to 54, hidden 75 to 143 (Blur and Both the higher ones: the blur's own wait), unveiled 109 to 185, with 2 of
  16 opens at 344 and 366. Those two are the parked e2e's cover ending by its 150 ms time-out (a parked window draws
  no frames to end it sooner) plus a late timer: hidden + 150 + 40 to 70 ms. That path is not changed here and is not
  measured on a screen. What changed is what the first seen frame shows and how soon it is done: a pill at full
  opacity at once, its field about 20 ms later, 90 % open about 45 ms and fully open 150 ms after the cover went
  (from the curve; the first try of the same day: 220 ms; before it: all but done under the cover, seen as a jump).
  The bar is bound by the still (the engine's capture and its cover); a faster first frame needs a still
  kept ready while the page is idle, or a bar in a window of its own over the live page (2.1's focus path), both
  open for Max. The card: 4 to 9 ms to shown and styled (was 49 to 60).
- The bar in its own window (Max tried that build, 2026-12-09: "it still has the issue where ctrl space has a startup
  time"; 2.2). Its steps now: `drawn` (its first frame made and put on its picture window, in the key's own turn),
  `shown` (its windows shown), `focused` (its field has the keys, real focus only), `open` (the open's motion ended),
  `ready` (the line's end; with Blur and Both also `still` and `hidden`, which the bar no longer waits for). Its frames
  are its own snapshots put on the screen by hand, so the e2e makes and times them too, parked or not (a parked
  window only receives them off every screen). A frame costs 4 to 5 ms (the snapshot of a 1368 x 365 device px
  window, premultiplying it and `UpdateLayeredWindow`).
- Before (the build Max tried, same setup, parked e2e, `quick-bar`): first open (Off) still 155, hidden 184, unveiled
  220 ms; Dim 40 / 65 / 100; Blur 44 / 98 / 131; Both 44 / 105 / 139 (the first seen frame came after `unveiled`).
- After (same setup, 2026-12-09): the first frame is on the screen 2 to 13 ms after the key (most runs under 8), the first
  open included, in every background (parked, four `quick-bar` runs: Off drawn 5 to 7 shown 5 to 11, Dim 2 to 3 /
  4 to 13, Blur 2 to 4 / 4 to 10, Both 2 to 3 / 3 to 11; the hidden desktop with real focus, `quick-page-keys`: drawn 2 to 6, shown 2 to 7, the field has the
  keys 4 to 15 ms). The open's motion ends at 200 to 220 ms. With Blur and Both the blurred still comes under the
  bar at 43 to 75 ms and the view hides at 96 to 128 ms, behind the bar already shown. A key in the first 0.6 s
  after the start (before the window is made ahead) shows the bar once its window is styled: 51 ms in the one run
  that did it (the time now counts from the key, the window's making included). The numbers run from the key's
  handler to `UpdateLayeredWindow` and `ShowWindow` returning: the key's way to the app (the hot key's message, or
  the engine's accelerator hook) is not in them. Not measured on a screen (nothing composes on the hidden desktop
  either): when the compositor puts the frame up after `UpdateLayeredWindow`, about one refresh.
- After the open, a frame goes up when the Slint window asks to be drawn (winit's `RedrawRequested`: typing, the
  caret's blink, the pill growing a line). `quick-bar` checks that the picture last put on the screen is what Slint
  draws now after typing 5 lines (`quick-snapshot`'s `on_screen`), parked and on the hidden desktop. With Blur and
  Both, the still's cover and the click guard come over the page after the bar showed; the dim, the bar's window and
  its picture are raised over each, and `quick-bar` checks the order then (`raised_over`).
- After the review fixes (same setup, 2026-12-09: the window's shape, the scale check, the follow on page changes):
  six parked `quick-bar` runs: Off drawn 6 to 13 shown 8 to 18, Dim 2 to 4 / 8 to 15, Blur 2 to 4 / 5 to 8, Both
  3 to 5 / 6 to 14 ms (frames 4.4 to 7.3 ms; the higher ones in the runs right after the full test suite, a busier
  PC); the hidden desktop `quick-page-keys`, five runs: drawn 2 to 7, shown 3 to 11, the field has the keys 5 to
  22 ms (one open 50: the field's focus now comes by the window's own focus message); the open's motion ends at 200 to 226 ms. Still within the 16 to 30 ms goal; the window's shape is set without
  a redraw (it is not seen).

### 2.7 Agent and model pickers (Max, 2026-12-09; built 2026-12-10)
Max's words: "the menu picker on the right side next to the send button and it should open a drop down, or drop up
menu I guess, simple just list the model names and a checkmark next to the selected one, no icons. On the left side
you should be able to select claude, codex, agy or custom. Custom has to be predefined though in settings so it just
selects what you have there", and "for the engine picker I want only the icon to show in the prompt box on the left
... and when you open the drop up menu it shows the names". Mockup: `docs/mockups/2026-12-09-agent-model-picker.html`.

- Code: `quick_agent.rs` (pure: agents, model lists, the cache and `agy models` parsers, start lines with PowerShell
  quoting, `plan`, the start line's agent), `quick_picker.rs` (the window's side: the pick, what runs, the menus' rows,
  the models read off the UI thread, the saved picks, the custom agent's settings), `ui/quick.slint` (the icon button,
  the chip, the drop-up menus, the tip, the restart line), `quick_window.rs` (the window grows upward for a menu or the
  line, and its shape is the union of the pill, the menu and the line).
- Left: the agent's icon only (Claude, the OpenAI mark for Codex, Antigravity, the custom agent's letter on a grey
  square). Its tip, "Name  Alt+A", shows 350 ms after the pointer comes. A click or Alt+A (not with Ctrl, so AltGr does
  not open it) opens the agent menu: names and a check, no icons. Up, Down, Home, End move the ring, Enter picks,
  Escape closes the menu only. The custom agent's row says "Custom (set up in Settings)" and cannot be picked until it
  has a name and a command.
- Right, next to send: the model's name as a chip (at most 150 px), outlined in purple when Enter will change the
  model. A click or Ctrl+M opens the model menu (Default first). No chip when the agent lists no models.
- Model lists: Claude: Default, Opus, Sonnet, Haiku. Codex: Default plus the rows of `%CODEX_HOME%` (else
  `%USERPROFILE%\.codex`) `\models_cache.json` whose `visibility` is `list`, by `priority` (read capped at 8 MiB; only
  this file, never `auth.json`). Antigravity: Default plus `agy models` (one line per model and effort, `id<TAB>Name
  (Effort)`), merged to one row per model, the Medium effort's id kept; started with no window, ended after 20 s. Both
  are read once on a worker thread at the bar's first open; until then, or when they cannot be read, a fallback list
  from the mockup shows. Under `--e2e` nothing of the PC's is read and no agent runs: the fallback lists show.
- What runs: a Claude Code session whose helper said so (`hooked`), else the agent the bar started in the tab
  (`TermTab::agent`) or the one its start line names ("New terminal tabs start with": `claude`, `codex`, `agy`, or the
  custom agent's command), while it starts, and after that while its process runs: once the start is up,
  `Panel::watch_agents` looks at the shell's child processes (`fb_win::proc_watch::children`, at most every 250 ms: a
  snapshot of every process) and takes the one named as the start line's program (`term::agent_child`), else any but a
  prompt helper (`oh-my-posh`, `git`, `starship` and the like; an npm shim runs as `node` or `cmd`), and watches it
  (`ProcWatch`, as the helper's MCP server is watched). When it ends, the tab runs no agent; a program started later
  in the same shell (an `ssh`, a `python` prompt) is never taken for it, even with bracketed paste on (review,
  2026-12-10). No agent process within 10 s: none runs. An agent started by hand later in that shell is not found (the
  bar knows only the agents a start line named).
- Command lines are read as PowerShell reads them (`quick_agent::split_ps`: single quotes with `''`, double quotes),
  with the model from `--model x`, `-m x`, `--model=x` or `-m=x`; what the bar types reads back as its own pick (a unit
  test), so a tab it started never shows a model change it does not have.
- The bar opens on the agent that runs (so Enter never ends a session the icon did not show), with the last model
  picked for it; with nothing running, on the last pick (saved in `settings.json` `quick_message.agent` and `.model`),
  else Claude.
- Enter (`quick_agent::plan`):
  - Another agent than the one that runs: a line under the pill, "Restarts the terminal with X" with Undo (Escape
    undoes it too, before it closes the bar). On Enter a new hidden tab starts the agent with its model as a start
    flag in front of the old one, and the text is held until the new agent is ready (the same hold as a first send, up
    to 15 s, counted from the restart). The old tab stays behind the new one until the new agent took the text, then
    closes. When the new agent does not start (its command is missing or fails, its shell ends, or the 15 s pass), the
    new tab closes, the old one is in front again with its session's state as it was (its turn, a menu that waits, its
    sends), and the card "X did not start" (Open terminal, no Start button: the session in front is not the one
    picked) says the message was not sent (review of PR 52). A new agent that waits at a start prompt did start: it
    stays, the old tab closes, and the card is "X is waiting for you". Start lines: `claude --model <m>`, `codex -m <m>`,
    `agy --model <m>`, the custom command with its template.
  - The same agent, another model: Claude gets `/model <m>` typed first (a paste and Enter), then the text 700 ms
    after that Enter. While a turn runs, both wait for the turn's end (Claude Code queues inputs and may take them as
    one prompt, so `/model` would not run as a command). Codex restarts with `codex -m <m>`: its `/model` opens a
    chooser and takes no name (seen in its binary's strings, codex-cli 0.162.1, 2026-12-10), so the conversation starts
    over. Antigravity restarts with `agy --continue --model <m>`, so its conversation goes on. The custom agent restarts
    with its flag, or gets its session template typed first. A restart shows the line too ("Restarts Codex with
    gpt-6.1-sol", with Undo).
  - A custom agent that picks its model in the session gets that line after a start or a restart too (its start line
    cannot name the model, `quick_agent::start_prelude`); the tab runs Default until the line is typed, so a refused
    hold changes nothing.
  - A line held for the old agent (Claude's `/model opus` held while it loaded) is dropped by a restart: only the text
    goes to the new agent.
  - Default changes nothing: no flag, no line.
  - Nothing runs: the pick's start line starts hidden, as before.
  - The restart line is checked again at Enter: if what runs changed since the bar was drawn (an agent came up or
    ended), the bar shows the new line and sends nothing; the next Enter sends. The bar also redraws it when
    `watch_agents` sees a change while it is open.
- Quoting: a model id from a file or a program is typed only when it is safe (letters, digits, `. _ - : / @ +`, not
  starting with `-` or `@`); a model the person typed for the custom agent is quoted for PowerShell, once (a template
  that quotes `{model}` itself is not quoted twice). A model that starts with `-` is refused on a start line ("That
  model name cannot be used"): PowerShell drops the quotes of a native command's argument, so it would be a flag. A
  saved pick's model is kept only when it may be typed (a safe id, or one of the custom agent's own models).
- Keys: Ctrl+M reaches the bar as "m" (winit's logical key is not changed by Ctrl, winit 0.30), so it never reads as
  Enter; Ctrl+Enter does nothing (it never sends).
- Agents with no hooks (Codex, Antigravity, the custom agent): the text goes by the same bracketed paste and Enter,
  only to a tab the bar or the start option started with that agent, while the shell has a child (the agent) and the
  agent turned bracketed paste on. It is not written until the agent settled: bracketed paste stayed on for 1.5 s since
  its process came up (`term::AGENT_SETTLE`, latched once per start, so a streaming answer does not undo it). While
  one of the known start prompts shows on the screen's last 14 rows (`quick_send::START_PROMPTS`: Codex's folder
  trust and sign-in, "Press enter to continue", an update notice), the text is held, then refused with "X is waiting
  for you": an Enter would make that choice for the person. The screen is read for them only until the bar first wrote
  to that agent start (its answers may hold any words). No prompt or stop hook comes, so no reply card: the first
  send after each start shows "X replies in the terminal" (Open terminal); later sends fade the send dot 1.2 s after
  the send.
- Per agent:

  | Agent | Start | Model change | Ready when | Replies |
  |---|---|---|---|---|
  | Claude | `claude [--model m]` | `/model m` typed first (after a running turn) | its helper said it runs, bracketed paste on | reply card, send dot |
  | Codex | `codex [-m m]` | restart with `-m m` (conversation starts over) | its process up, settled, no start prompt | in the terminal; one notice card per start, the dot fades |
  | Antigravity | `agy [--model m]` | restart with `--continue --model m` | as Codex | as Codex |
  | Custom | its command [+ flag template] | restart with the flag, or the session template typed first | as Codex | as Codex |

- `agy models` is run as `agy.exe` from PATH, or its `agy.cmd`/`.bat` (through `cmd /c`) or `agy.ps1` (through
  PowerShell) shim; a run that takes over 20 s is ended with its children (`taskkill /T`). On this PC it is
  `%LOCALAPPDATA%\agy\bin\agy.exe` (2026-12-10).
- Refusal cards name the agent picked ("Codex is not running", "Start Codex"). A custom agent picked with no name or
  command gets "Set up the custom agent first".
- Settings, Terminal, "Quick message agent": the custom agent's name, icon letter, start command, models (one per line),
  and how a model is chosen: "Start flag" (template `--model {model}`, the model quoted for PowerShell) or "Command in
  the session" (template `/model {model}`, typed before the message). Saved 400 ms after the last keystroke under
  `quick_message.custom`; anything broken in the file keeps its default.
- Open, unverified (no real Codex, Antigravity or Claude session was started for it; check by hand before shipping):
  - The start screens of a real Codex and Antigravity: whether the 1.5 s settle is long enough, and whether
    `START_PROMPTS` holds the words they show (folder trust, sign-in, update, approval prompts). A prompt not in the
    list still gets the paste and the Enter.
  - That Claude Code takes `/model <name>` pasted as a line, and that holding it to the turn's end is enough (not
    checked with a queued input in a real session).
  - That Antigravity turns bracketed paste on (if not, its texts are held and refused after 15 s), and that
    `agy --continue` resumes the conversation of the folder it starts in.
  - The old Claude session runs on behind the new tab during a restart, and its hook requests carry no tab. In a
    restart to an agent with no hooks they are not read for the hold; at the restart's end its turn and menu state
    goes; on a failed restart what they said meanwhile is kept (a wait is never cleared early). In a restart to Claude
    (a Claude with another model) the two sessions' hooks cannot be told apart for those seconds.
  - Ctrl+M and Alt+A pressed for real: the e2e sends the window's key events (a real key press cannot be made on the
    hidden desktop without reaching the person's own); the Ctrl+M text comes from reading winit's source.
- e2e `quick-pick`: the menus by the pointer and the keys, Escape closing the menu before the bar, the field keeping
  the keys, the tip, the window's shape over a menu row and Undo, `/model opus` before the text for a Claude stand-in;
  Sonnet picked while a turn runs (nothing typed, the tab still on Opus, until the stop hook; then `/model sonnet` and
  the text); a restart to a custom agent whose command does not exist (the old Claude tab kept behind the new one, then in front
  again with Opus, "Echo did not start", nothing written); a custom stand-in with no hooks restarted with `--model m1`
  (the old tab kept until it took the text, then closed; it settled first); Codex picked with a model while it runs
  (a Codex stand-in restarted with `-m <id>` gets the text and its own notice card); a second send to it (no second
  card, the send dot gone); after it ends, another program with bracketed paste in the same shell gets nothing ("Codex
  is not connected"). Not covered by an e2e: Antigravity's restart (the same path as Codex's), a custom agent with the session template after a restart (unit tests of
  `plan` and `start_prelude`).

**A send from the page** (2026-12-25): the count of a local page's errors ([localhost.md](localhost.md)) sends through the
same gates to the agent that runs, whatever the bar's pick is, and never restarts it: the one in the tab in front, else
one in another tab. With none the pick starts in a new tab in front. One that is refused, at once or after it was held,
shows its card and leaves the bar's own unsent text as it was (`Msg::own` is what the person wrote of a text). The card's
"Start" types nothing into a tab whose shell runs a program (a dev server): it starts the agent in a new tab.

### 2.8 The agents in the sidebar (built 2026-12-25; look approved 2026-12-26)
- What you see: under the tabs, one row for each AI tool in a terminal tab, from every browser window. The first line is
  its task (the first line of your last longer prompt; its name before that), the second its state, how long, and its
  name (last, so a long name is what a narrow row cuts). With no agent the list takes no room. The rail shows the icons,
  with a dot on one that needs you.
- States: Claude has Ready, Working, Needs you and Done from its hooks. Codex, Antigravity and the custom agent have no
  hooks, so they are only Running, or Needs you while they show a question at their start. Gone: the program ended while
  its tab stays; the row goes when you look at that tab with the panel open and its window in front, or when the tab
  closes.
- A terminal tab with no agent, beside another tab, has a row too: "Terminal", "No agent". It is the only way back to a
  dev server that runs there.
- A click on a row brings its window forward with its terminal tab in front in the open panel. It never shuts the
  panel. A page in full screen ends for a docked panel; F11's full screen stays. "Open terminal" on a card does the same.
- The row of the terminal tab in front has the tab list's marker, and an open quick message bar names that agent
  ("Message Claude 2..."). A row of another window has a small window at its right end, and says "In another window" in
  its tooltip. In the rail, one that needs you has a line around it too.
- An agent of a private window: a normal window shows its name, state and time only, and its card there says only that it
  needs you.
- The list takes at most 4 rows and at most 40 % of the tab list's room, one row at least, and scrolls beyond that.
  The rows keep their order. One that starts to need you scrolls into sight (not while the pointer is on the list), and
  an accent dot on the scrollbar marks each one that needs you.
- A restart from the bar with another tab in front: its end leaves you in that tab. A text to the tab that is about to
  close is refused. A text that must wait in another tab, or a restart from there, gives the first restart up: the old
  agent stays, and a card says the new one did not get its message.
- One session per terminal tab (`agents.rs` `Session`): turn, wait, the bar's sends. One agent's stop no longer ends
  another one's wait or bar turn. The bar still writes to the front tab of its window. A request that names a tab
  that is not there changes nothing; one with no tab counts for the front tab.
- Answered in the terminal: Enter or a digit typed at a permission prompt sets the row back to Working at once. The
  send gate does not trust that guess: it opens only when a hook says so.
- The task stays in memory and in the list. It is not written to the log or to a file.
- Code: `agents.rs` (states and words, pure), `agents_glue.rs` (the list, the click), `card_queue.rs`, `AgentLine` in
  `ui/sidebar.slint`. Tests: `agents_test.rs` (room, click, pictures); e2e `agents-list`, `agents-hookless`,
  `agents-queue`, `agents-refused`, `agents-restart`, `agents-windows`, `agents-private`, `agents-full`.
- Ctrl+Shift+A (Max's pick, 2026-12-26) goes to the agent that has needed you longest, as a click on its row does; again,
  to the next one that needs you. With none waiting it goes to the one whose state changed last. With no agent a short
  line says so. It works from a page and from the terminal. A key you gave to the terminal or the quick bar stays theirs.
- Not built: a taskbar flash, and finding a `codex` or `agy` that was typed by hand (only agents that the bar or
  "New terminal tabs start with" started are known; a hand-typed `claude` is found by its helper session).

### 2.9 What goes along: selected text, a picked element, saved prompts (built 2026-12-25; look approved 2026-12-26)
- Selected text: when the bar opens, the text selected on the page shows on a chip over the pill. It goes with the
  message. The x on the chip, or Backspace in the empty field, takes it away. A selection that you removed or sent does
  not come back by itself; the same text does when you select it anew. A password field is never read. The chip begins
  with "Only the start:" when the text is longer than what goes along.
- Pick an element: the target button (left of the model) or Alt+P. The bar hides, the page stands still, and a line goes
  around the element under the pointer, with its name in plain words ("link", "picture", "part of the page"; the AI gets
  the tag). A click takes it, and the bar is back with its text and its pick. Escape or the bar's key goes back with
  nothing. A narrow bar has no button; Alt+P works there too.
- The wheel, Page Up and Page Down scroll the page during a pick. The page is live for that moment and stands still again
  350 ms after it last moved (`SCROLL_QUIET`). The click guard is over it for that moment: the page gets no click, and
  the element there is taken as soon as the page stands still.
- By the keys: the arrows move a small cross over the page (from its middle) and scroll at its edge, Enter takes what is
  under it.
- A pick ends with the bar closed when you go on to something else: another tab, Ctrl+L, a click in the address field, the
  find bar or the terminal, another window. The bar keeps its text. A pick that fails (the page changed, gave no answer
  or no picture) opens the bar with the reason in the chip's place for 6 s, but only when this window is in front. On the
  browser's own pages, a new tab or a link popup Alt+P says that nothing can be picked.
- One thing goes along at a time: a new pick or selection takes the old one's place, but a selection never takes a picked
  element's place.
- What is sent: your words first, then a block between the helper's `BEGIN PAGE CONTENT` and `END PAGE CONTENT` lines
  with the page's title and address, the text (at most 4,000 characters, "(cut)" when it was longer) and, for an element,
  its name and a CSS selector (`>>>` is a step into a shadow root). The words are cleaned as the helper cleans a page's,
  and an `@` that begins a word gets a blank after it, so it names no file. After the block comes the path of the
  element's picture, a PNG in `<profile>\helper\picks`. The newest 20 are kept. The quit, each start and "Clear browsing
  data" (history, cookies or cached files, any range) empty the folder. The
  helper's settings file lets Claude Code read that folder without a question.
- The message is put together only when it is written into the terminal, so a long text of yours is cut and the block
  never is. A message that is held, refused or joined to another keeps what goes with it.
- A command (a text that starts with `/` or `!`) goes alone. The chip hides while you type one, and
  is there again for the next words. It stays while the saved prompts' list is open.
- Saved prompts: Settings, Terminal and AI, Quick message. One per line: a name, a colon and the text; a line that starts
  with a blank goes on the prompt above it. At most 50, a name up to 40 characters and a text up to 2,000. The page names
  the first line that is no prompt; until it is one, the whole text of the box is kept beside the list (`prompts_draft`),
  so nothing typed is lost. Kept in `settings.json` as `quick_message.prompts` (`[{"name", "text"}]`).
- `/` in the empty field lists them, and more letters narrow the list. Up, Down, Enter or a click puts the text into the
  field, where you can go on typing; the next Enter sends it. Words after the name (`/summary about the prices`) go after
  the prompt's text. Escape closes the list. With no prompt of that name (`/clear`), Enter sends the text to the agent as
  before. A usual command of the AI tools (`COMMANDS` in `quick_prompts.rs`) is sent too when only a longer name begins
  so ("clear up"). A prompt of just that name comes first, also with words after it (a prompt `model` takes `/model opus`;
  Escape, then Enter, sends it as typed). A skill's own command that is not in that list is taken by a longer name.
- In the code: `quick_attach.rs`, `shell/pick.rs`, `quick_prompts.rs`, `PickLayer` in `ui/app.slint`. e2e
  `quick-attach-selection`, `quick-attach-pick`, `quick-attach-again`, `quick-attach-ends`,
  `quick-attach-scroll-click`, `quick-prompts`, and `quick-attach-focus` on the hidden desktop.
- Not built: more than one pick in a message, an element inside a frame (the frame is taken whole), a prompt with blanks to
  fill in.

## 3. Plan (one PR, in this order)

1. Faces and look: the SVG files into `crates/fb/ui/faces/`, a `faces.slint` (Face, Sparkles, ReadAllButton) and a
   card look test page under `--e2e` shots.
2. Keys: `Chord::QuickMessage`, its tests, `e2e::parse_key` learns `space`.
3. Settings: `backdrop_prefs.rs`, the two rows, wiring, the address bar uses its row.
4. Blur: the still blur (worker, cache, cover and image share it), unit tests on a small image.
5. The bar: `quick.slint`, `Shell::quick`, unfold and pinch, `UiAct::QuickSend`, shell tests with the fake backend.
6. Sending: `Panel::send_text`, the gates, the hidden start, the delayed Enter, unit tests on the bytes.
7. Helper: `show_card` (METHODS, tools, PRE_ALLOWED, call_tool, host arm, quiet), the hook note rule, the Stop hook's
   stdin read and fallback, the `PreToolUse` and `Notification` hooks, tests for each.
8. Corner card window: gist, full with reply, question, need-you; placement, focus, close rules.
9. E2E (all headless, parked windows, nothing takes the foreground):
   - `quick-bar`: Ctrl+Space through the real key path opens the bar in its own window; each background mode gives
     its shot of that window (a see-through corner, an opaque pill); Off and Dim open without a still (the phase stays
     live, no view hide, no `still` step), Dim and Both show the dim window; the first frame within 30 ms and the
     open's motion after it; its window is made ahead, owned, layered and parked. Its key toggles it: in the bar's
     window (Slint's key path) and from Windows (`front-key`) it closes the bar, played backward, nothing sent; it
     opens empty again; a press while it goes opens it again. Esc and an outside click close it; the panel stays
     closed. Only the pill takes the pointer (a point above a one-line pill is outside the window's shape, its middle
     inside; the shape is empty after a close); the hidden window has the main window's scale; a resize while it is
     open places it again, narrower, in the new middle; it opens above the corner card. `quick-page-keys` adds, with
     real focus on the hidden desktop, the toggle, a click outside by Windows' activation (a button held for the
     controller, the main window made active: no real input, which would reach the person's desktop) and an open from
     the address field with Blur whose close gives the page the keys.
   - `quick-send`: a stand-in for Claude (a tiny script that turns on bracketed paste and prints each line it reads)
     as the start command, which also starts the build's `--helper-mcp` so its tab is live; the text arrives as one
     submit; a shell without bracketed paste gets the sad card and no text; a shell prompt with bracketed paste on and
     no session gets "Claude is not connected" and no text. The send dot (2.2, "After the send"): after a send it
     waits, shown, armed, click-through and never activated (its window's styles read back), at the bar's middle; a
     list of the tabs alone (`card` method `tabs`) leaves it waiting (PR 37: it touches no page); a `page_text`
     request through the helper's own path (`card` method `page_text`) bursts it and it goes; a `show_card` takes
     it to a point in the card's bottom-left quarter; with a 1.5 s wait (`quick-dot-wait`) it fades by itself; a
     stop with no card fades it; a new open of the bar takes it at once; quiet requests (`hello`, `page`, a notice
     that ends nothing) leave it waiting and an idle notice fades it; an action that comes before the hand-over
     makes the dot come and burst at once; a text queued behind a turn (a `page` turn start with another prompt)
     ignores that turn's action and stop and is armed by its own prompt; with `motion-reduce` the dot is drawn once
     and goes at once with no burst; a refused send (the bare shell) makes no dot. Unit tests (`quick_dot`): the
     hand-over's look, the turn and breath, each ending, an ending kept from before the hand-over, a queued text's
     dot ignoring the turn before it and its wait counted from its arming, no motion without animation effects, the
     fewer frames while it waits, the picture (premultiplied, the halo, the colours turning, clipped to the page
     area).
   - `quick-card`: a fake reply injected through the same host path as `show_card` shows a gist card at the corner
     over the live page (the view stays shown); Read all opens the full card with the field; a page click closes it;
     a question card offers no picks while the picker's keys are not confirmed (a pick types nothing).
   - `quick-card-keys` (2026-12-26, hidden desktop): a page that closes itself does not take the keys from the full
     card's reply field.
   - `quick-card-click` (2026-12-09, was `quick-card-time`): an older file's `card_close_s: 1` is ignored and left in the
     file; a reply comes in and stays past it; a click in the main window closes it with its fade before its window
     hides; a click on a reply, a question (its wait kept) and a permission notice closes them, a question stays on a
     click in the main window; the window was made ahead, is layered from the start and stays layered. Real clicks
     (pointer events into the card's window at its `tap-*` points, so Slint picks the item): Read all and a question's
     option keep the card, a click on a reply's title or a question's header closes it; a click on the verdict's link
     (`tap-link`) and on a table cell's link (`tap-cell`) each open their page in the front tab (no new tab) and keep
     the card; `javascript:` and `file:` links open nothing; a link in the full reply opens and the full card stays; a
     click on the verdict's words right of the link (`tap-words`) closes it. Clicks through the window's own mouse
     messages (`post-*`: a move, a press and a release posted to its HWND, so winit, the window's `MouseInput` hook
     and its zero timer run as for the person's click): the verdict's and a cell's link open and keep the card, the
     verdict's words close it, a notice's address opens nothing and closes it. The page click goes through the tick's
     own decision (`page-tick`: a press in the middle of the main window, in front). Not checked with real focus: a
     parked or hidden-desktop card window never takes the keys (`had_keys` stays false), so its close on losing them
     is not driven, nor a full card's link to a page that takes the keys (autofocus). Unit tests: `card_body` (links
     in text and in tables, a `|` in an address, escaping, refused schemes, bare and `<...>` addresses, the cut that
     never cuts an address and holds on a second pass for `<...>` and bracketed addresses, CommonMark forms checked
     by pulldown-cmark, the host shown, bare addresses past the limit, long lines of brackets, an address that grows
     when parsed, the raw cut through a link), `card_glue` (the risen box, the motion's curves, no close button,
     nothing of a time left, a click in the main window, a press between two ticks, a link's click claimed, the link
     callbacks in `card.slint`), helper (`show_card` keeps links, the app's second check gives the same card),
     `quick_prefs` (an old `card_close_s` ignored and kept by a save).
10. Docs: spec section 4.2 and plan PR entry, README line, version bump, CLAUDE.md layout line.
11. Gates of build rule 11, then build and install on this PC for Max to try, then the PR and the merge question.

## 4. Risks and open points

- Ctrl+Space is taken from pages, like Ctrl+L. Web apps that use it (some editors' autocomplete) lose it; the key
  can be moved on the settings page.
- The registered key path is not tested end to end (a real hot key cannot be pressed on the hidden desktop and the
  e2e never registers one). Tested: its rules (`front_key::Plan`), the key's code (`quick_key_glue` tests:
  `combo_of`, the key left of 1 by the layout), `RegisterHotKey` with these flags on a message-only window of the test
  (Ctrl+Alt+Shift+F24, never Ctrl+Space, which the person's own browser may hold), the posted `WM_HOTKEY` reaching
  the app and the key dropped on `WM_ACTIVATE(WA_INACTIVE)`. Not tested: that Windows delivers the key ahead of a
  focused page or frame. That is proven only by Max's manual check on komplett.no with the next build.
- The komplett.no cause in 2.1 is unconfirmed: the e2e passes with the old blur-close too.
- e2e: `quick-page-keys` (hidden desktop, `--e2e-focus`; the terminal step: a click on the body syncs the key away,
  `settings.quick_key.term_syncs`, and the key from Windows reaches the shell as Ctrl+Space typed there does,
  `front_handed`) and `settings-quick-key`.
- The still takes 0.3 to 1.5 s on a busy 4K page. The bar no longer waits for it (2.2); with Blur and Both the
  blurred still slides in under the bar when it comes.
- The bar's own window (2.2, 2026-12-09). Not seen on a screen yet: the e2e runs parked or on the hidden desktop,
  where nothing is composed. To check by hand with the next build: the dot-to-pill open looks right; typing and an
  input method go to the field; a click on the page closes it and the click reaches the page (the glow and the room
  above the pill included: the window's shape); the page above the pill scrolls and shows its hover while the bar is
  open; Alt+Tab away and back gives the field the keys again; the hot key toggles
  it on komplett.no with the bar's window in front; minimise and restore with the bar open (Win+D too).
- First by-hand check: the blur guard on a screen (a click outside, a page's script taking the keys, Alt+Tab away and
  back). It hears the bar window's focus from its own window procedure since winit sent no `Focused` for it on the
  hidden desktop; on a screen it is tested only by the e2e's synthetic click.
- Not tested headless: a key before the window is styled, the scale wait, a real click's reaching the page (real input goes to the person's desktop; the e2e's click
  outside runs Windows' activation with a held button for the controller), minimise, and a move to a monitor with
  another scale (one monitor here: only that the hidden window's scale matches the main window's is checked).
- Each open makes the main window inactive while the bar's window has the keys (`WM_NCACTIVATE(FALSE)`, Slint's
  `WindowActiveChanged(false)`), so its frame and DWM shadow may switch to inactive and back on each open and close.
  Not changed (review of 2026-12-09, rejected for now): keeping the frame active needs the main window's
  `WM_NCACTIVATE` answered with TRUE when the bar's window takes the front, but that message does not reliably name
  the window being activated, and a guess would keep the frame painted active after an Alt+Tab to another app. To
  check by eye with the next build; if it shows, the fix is a flag set around our own `SetActiveWindow` plus an
  inactive paint when the bar's window loses the front to another app. The Slint window is layered at alpha 1 (1/255 of its own GDI
  drawing could show; not seen as a risk). A real Ctrl+Space typed into the bar's window comes as the key from
  Windows first (it is registered while our windows are in front); the e2e checks Slint's path with the window's key
  event, since a posted key carries no Ctrl for winit (it tracks the modifiers from their own key messages).
- `quick-page-keys` on the hidden desktop was flaky during this work (the second open's focus, the terminal step's
  address click) until the bar's windows swapped the keys with `SetActiveWindow` and `SetFocus` only
  (`quick_window::take_keys`): a refused `SetForegroundWindow` there flashes the caption, which moves the keys. The
  5 runs since passed. The baseline build passed 3 of 3.
- The paste and Enter timing and AskUserQuestion's keys depend on the Claude Code version. Both are to be checked live
  once by hand (see the status line in 2.3: the picker's keys are not confirmed yet, so picks are off); the fallbacks
  are the Stop-hook card and "Open terminal".
- The bar's live-session gate is tested with stand-ins only (they start the build's own `--helper-mcp`). If a real
  Claude Code starts its MCP servers late, the text waits up to 15 s; if the server does not start at all (MCP turned
  off, a failed start), the bar refuses with "Claude is not connected". It fails closed, never into a shell.
- A prompt hook with no prompt, or with Claude Code's "[Pasted text #...]" line, is taken for the bar's text only
  within 10 s of when that text was due (written to an idle Claude, or the turn it was queued behind stopped).
- One helper token is shared by all shells. Requests carry `FB_TERM_ID`, which sorts them by tab (2.8); it is a label,
  not a proof.
- The card's window is layered for its whole life (no style change, so no flash at a motion's start or end). Not
  seen on a screen yet (the tests run parked or on the hidden desktop, where nothing is composed): whether the
  system's round corners hold on a layered window. If they do not, the fallback is the motion without the fade (the
  rise only) and a plain window again.
- A link inside running text is always underlined (Slint's `StyledText` draws links so), not only on hover; a table
  cell's link is underlined on hover only. Not seen on a screen yet: the hand cursor over a link, a cell's host hint,
  and that a page that takes the keys after a link's load does not close the full card (the e2e's card window never
  takes the keys).
- The page click is read from the button's state on the 50 ms tick (a WebView2 page's input goes to the engine's
  own process, so the main window hears no click there). Windows' "pressed since" bit can be taken by another reader
  first (the quick bar's own look reads the same button): a click shorter than a tick may then still be missed, and
  the pointer is where it is at the tick, not at the press. The e2e cannot press the real button (real input goes to
  the person's desktop): `page-tick` feeds the tick's decision instead.
- A transparent owned window on the software renderer may not work; the fallback is an opaque card with DWM round
  corners (it looks the same on the dark page colour, not over a light page).
- The send dot (2.2) is not seen on a screen yet (the e2e runs parked: its frames are put off every screen). To
  check by eye with the next build: the hand-over from the pinch has no jump, the colours and the halo match the
  mockup's variant 5, the burst into the glow and the glide to the card. The armed rule for a queued text rests on
  the prompt hook; a session without it (an older shim) has its queued dot wait the full 60 s. Not tested above the
  state machine: the dot following a moved window or a changed page area (its home is read from the page area at
  each frame), Escape in the terminal and the session's shell ending (the same `turn_over` as the idle notice), and
  the real order of the windows (the dot above the card on its glide): the e2e parks the card and never has the
  foreground, so neither raise runs there; the state's `above_card` is printed, not checked. A hidden-desktop run
  with real placement would check it.
- Claude sessions started before this build do not know `show_card` until restarted (the hook note still asks for
  it, the tool just is not there): those turns use the Stop-hook fallback card.
