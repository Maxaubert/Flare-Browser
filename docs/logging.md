# Reading the log

The log is `<profile>\logs\fb.log` (the profile is `%APPDATA%\FlareBrowser`). At 2 MiB it moves to `fb.log.1`.
A thread of its own writes it, so a slow disk never holds the window. It holds tab ids, fixed words and numbers,
never an address, a title or typed text (code: `crates/fb-win/src/diag.rs`).

For the views' own steps too, start the app with `FB_LOG=info,diag=debug`.

## Lines to look for

| Line | Meaning |
|---|---|
| `action=new-tab tab=t5 total_ms=314 done=ntp-ready ...` | One tab action (`new-tab`, `close-tab`, `switch-tab`), every one of them (since 2026-12-23). |
| `new tab shown (ready) tab=t5 after_ms=300` | A new tab that waited unseen took its place. `first paint`: a page whose view was just made (at your own address, or of a tab that slept) had something to show, its load may still go on. |
| `new tab key` | (debug) Ctrl+T is handled now. The e2e's `newtab-time` counts from this line's time. |
| `start log=40 ui=95 ... loaded=900` | The steps of the start, once: ms from the process's start until each was done. `layout` is the first layout of the window, `restored` the saved tabs, `view` the first page's view. |
| `ui stall ms=1344 last=engine-close ui_cpu_ms=0 sys_cpu=99% turns=0 window=still front=true` | The window did not answer for this long. See "How to read a stall". |
| `slow loop turn ms=140 last=sync` | One turn of the event loop (timers, events, drawing) took 100 ms or more. |
| `ui stall ongoing: ...` | A stall of 2 s or more that has not ended yet. |
| `slow ui=sync ms=80` | One piece of the window's work took 50 ms or more. |
| `engine=still ms=1087 kib=23` | A picture of a page took 500 ms or more. |
| `slow engine=view-close tab=t3 ms=900` | The engine was slow to close a view. |
| `an engine process failed or hangs: ...` | A page's or the engine's process ended or hangs. |
| `not done after 2 s: tabs=t5 front=t7 ...` | An action still waits. The line has the front view's box, `phase`, `cover`, `effect` windows and `stills_open`. |
| `view tab=t3 page visible=false live=true` | (debug) A view was shown or hidden. `live=false`: the engine has not made it yet. |
| `view live visible=true bounds=...` | (debug) A new view arrived, with its box. |
| `still cover up` / `down (why)` | (debug) The picture that covers the page under a bar. |
| `effect windows up` / `down (why)` | (debug) The pop-ups of the tab switch effect. |
| `engine=start ms=900` | A view waited for the engine to start. |
| `slow ui=frame-rows ms=60` | A step of a motion was slow. The drawing of the window is not timed: a slow draw shows as a stall. |
| `PANIC thread=... at=file:line` | A crash in the app, with its call stack. |

## The parts of an action line

`done=` says what ended it: `shown` (nothing to wait for), `ntp-ready`, `loaded`, `superseded` (the tab had a new
action first, often a close before the page was ready), `timeout` (10 s), `gone` or `failed` (the engine).

- `engine_start`: the engine was not running (no view was left), and this is how long its start took.
- `handler`: the app's own work for the action. `sync`: showing it in the window.
- `view_ask`, `view_engine`, `view_queued`, `view_setup`: making the page's view (the call, the engine's answer,
  the wait for the window, the setup).
- `view_close`: closing the view.
- `view_at`, `nav_at`, `loaded_at`: ms from the action until the view was there, the load began and the load ended.
- `engine-*`: a call into the engine that took 2 ms or more (`engine-close`, `engine-visible`, ...).
- `made_ahead`: whether a new tab was the page made ahead: `yes`, `none` (not there yet), `painting`, `unusable`,
  `behind` (a tab in the background) or `own-address` (never made ahead). With `FB_WARM_VIEW=1` (an experiment) a new
  tab at your own address says `yes-blank` (it took the blank view made ahead) or `no-blank` (none was ready).
- `stills_open`: pictures of pages still under way when the action began.

## How to read a stall

- `last` is what the window did when the stall was seen. `idle after=tick`: nothing, it waited for Windows, and the
  tick was only the last thing to end. `loop after=...`: inside a turn, between two named pieces. Before 2026-12-23
  `last=tick` meant either.
- `turns`: how often the event loop went round meanwhile. 0: it was stuck in one place. Many: the loop ran, but its
  timers did not, so the window still took clicks.
- `window=moving` or `menu`: Windows held the app's timers, no real stall. `front=false`: another app was in front.
- `ui_cpu_ms` near `ms`: the app itself was busy (drawing, decoding).
- `ui_cpu_ms` near 0: the app waited for something, mostly the engine (`last=engine-...`).
- `sys_cpu` near 100%: the whole PC was busy.

## Measuring tabs

```
FB_LOG=info,diag=debug FB_PERF_CYCLES=40 cargo run -p fb-e2e --release -- --exe target/release/FlareBrowser.exe tab-perf
```

`FB_PERF_CYCLES` is 8 by default (about a minute); 40 takes about three minutes and gives steadier numbers.
`FB_PERF_PROFILE` copies the look, new tab settings and extensions of a profile (read only). `FB_PERF_OUT` keeps
the log.

## Measured (2026-12-19)

Real engine, hidden window, the person's settings and extension. Two causes of slow tabs:

- The new tab page's host ended in `.invalid`. Each load waited about 2 s for the name lookup.
- The small tab pictures (Ctrl+Tab, tab slide) were full-size PNGs. One took about 1 s on a page with a moving
  background, and calls into the engine (closing a tab) waited behind it. They are JPEG now.

## "An engine process failed or hangs: browser" (2026-12-20)

On the PC this was measured on, the crash is in a hook of RivaTuner Statistics Server (RTSS), not in the app. The
WebView2 browser process sometimes ends with 0xC0000005 inside `RTSSHooks64.dll`, a few seconds after its start.
The dumps show the path: the engine makes a window (`CreateWindowExW`), RTSS's `RTSSCBTProc` hook runs, and the
fault follows at `RTSSHooks64.dll` + 0x1490b6 (+ 0x1490af in the two older dumps).

- Engine crash dumps: `<profile>\WebView2\EBWebView\Crashpad\reports`. Five dumps fail there: three from the test
  below, and two from 12 and 14 December, before the web new tab page existed (added 15 December).
- Same code with only the new tab host changed, 209 engine starts each, runtime 159.0.4402.72: `.localhost` 1
  crash, `.invalid` 2 crashes. The host is not the cause.
- A way round it, not tested: in RTSS, add `msedgewebview2.exe` with the application detection level "None".

## New tabs staying grey (2026-12-20)

A renderer deadlocked. Its main thread waited in `cc::Animation::WaitForProtectedSequenceCompletion` while it
cancelled an animation of a page just hidden, and its compositor thread sat idle. All new tab pages share one
renderer (`--process-per-site`), so new tab pages opened after it in that renderer stayed grey. In the log: `not done after 2 s` for every new tab,
with `view=visible=true`, `phase=Live`, `cover=false`, `effect=false`.

- Fix: the engine switch `--disable-threaded-animation` (`fb-web/src/switches.rs`).
- Test: `fb-e2e ... tab-spam` (by name). Without the fix it failed in 3 of 7 runs, with it in none of 10 (hidden
  desktop, this PC). `--engine-switch-off no-threaded-animation` turns the fix off.
- Turning off `NonBlockingCommit` instead did not help (2 of 4 runs still failed).

## New tabs flashing, and a pale grey new tab page with a sad face (2026-12-20)

Three separate causes, found with a screen recording lined up with `fb.log` (log time = recording time + 31.2 s).

- **Empty, black or old pictures before a new tab.** The old view hid before the new one had painted, so the main
  window's own surface showed: black, the ground, or whatever Slint last drew under the views (an old still with the
  address list). The tab switch effect lay over the same gap. Now the old view stays up and the new one waits below
  the window until its page says ready (`shell/hold.rs`, at most 4 s); new tabs have no effect. A closed front tab's
  view stays up the same way until the next one is in place, 0.7 s at most when that one slept (`WAKE_MS`). In the log:
  `new tab waits unseen`, `new tab shown (ready|late|...)`.
- **Another wallpaper with parts out of place.** The page drew its default look before its settings came. Now nothing
  but the ground shows until then (`html.live`), with no entrance animations.
- **Pale grey sheet with a sad face.** A lost GPU canvas: the engine keeps a limited number of contexts, and every
  new tab page of the one renderer holds one. The page now takes a lost canvas off the screen and makes a new one when
  it is looked at.
- **A black wallpaper on a tab looked at again.** A context the engine gave back (`webglcontextrestored`) lost its
  shader program, and it was never built again: the page drew nothing while it counted frames (`walls.js`).
- **Black behind the list when typing right after Ctrl+T.** The list takes a still of the page, and the still was
  taken of the unpainted one. The list now waits for the new page, at most 0.7 s (`hold.rs`, `OVERLAY_MS`).
- Not fixed: the window keeps what it last drew under the views. Between two tabs that are both there, an old
  still (with the address list) can show for a frame or two before the switch effect covers it.
- Test: `fb-e2e ... newtab-smooth` records the page area while tabs open, also at key-repeat speed;
  `newtab-url-fast` does so for new tabs at your own address, `newtab-close-sleeping` while the front tab is closed
  onto one that sleeps. A recording with a failed capture, or under 5 frames a
  second, fails. By hand, `FB_E2E_FRAME_DIR` keeps a small picture of every change and `FB_PERF_PROFILE` gives it a
  copy of a real look.
