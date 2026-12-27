# RAM measurements

The numbers behind spec section 10. Measured with `tools/ram` (`fb-ram`), headless, on Max's PC. Memory is the
private working set (Task Manager's "Memory" column) summed over every process in the app's Job Object, found by job
and PID only. "Private commit" is what those processes have committed in RAM or the page file.

How to run it again (by hand, before a merge that touches the engine, the tabs or the terminal; never a CI gate):

```
cargo build --release -p fb-ram
cargo build --release -p fb
target/release/fb-ram.exe --exe target/release/FlareBrowser.exe --runs 3 --out <a temp file>
```

Then copy its table here, with what changed. CI runs `fb-ram --quick` only, to see that it works.

## 2026-12-27, the chat panel (chat step 2)

One look each on the EVO-X2, by hand, in a visible window with one Wikipedia page (private working set of the app and all
that it started). Rough numbers, not from `fb-ram`: the page itself moves by some MiB.

| State | MiB | Processes |
|---|---:|---:|
| Before the chat was opened | 321 | 8 |
| Chat open, nothing sent | 342 | 9 |
| After an answer, Claude Code still running | 412 | 15 |

With the switch off, or before the first click on the button, no view and no process of the chat exists.

## 2026-12-05, PR 10

Measured 2026-12-05 with `fb-ram`: app code at commit 7838228, `fb-ram` as committed in eb8e2ef (its "Private commit"
columns were not yet committed when it ran, and the tool printed 7838228; it now adds `-dirty` to a tree with changes).
WebView2 Runtime 158.0.4370.61, AMD64 Family 26 Model 68 Stepping 0, AuthenticAMD, 32 logical processors, 62 GiB RAM. 3 run(s), median; each number is the median of 5 looks taken after 8 s to settle. Pages: `tools/ram/src/server.rs` (8 MiB of script memory each, a canvas, 150 paragraphs, a 300-row table, a 1 s timer), one loopback site per tab. Took 1078 s.

| Scenario | Flare Browser, whole tree (MiB) | FlareBrowser.exe alone (MiB) | Processes | Private commit (MiB) | Stock WebView2, whole tree (MiB) | Processes | Stock commit (MiB) |
|---|---:|---:|---:|---:|---:|---:|---:|
| Empty start (one blank tab) | 83.0 | 22.9 | 7 | 165.8 | 86.7 | 7 | 169.7 |
| 1 tab | 110.7 | 22.9 | 7 | 223.3 | 113.8 | 7 | 228.0 |
| 10 tabs, 10 sites | 268.4 | 24.3 | 16 | 648.5 | 401.5 | 16 | 660.5 |
| 10 tabs, 9 at level 1 (suspended) | 268.2 | 24.2 | 16 | 634.5 | 401.5 | 16 | 660.5 |
| 10 tabs, 9 at level 2 (no view) | 127.1 | 24.1 | 7 | 287.8 | 401.5 | 16 | 660.5 |
| 20 restored tabs, 1 awake | 111.3 | 23.9 | 7 | 225.2 | n/a | n/a | n/a |

The stock column's level rows repeat its 10-tab number: it does not sleep.

The table was not measured again after the review fixes (8faab91 and later): they change when the Low target is set
(behind the front tab, not on any hide) and the level-2 step of a suspended tab, not the scenarios measured here.

### The engine switches, 10 tabs (whole tree, MiB; processes)

| Variant | 10 sites | 1 site |
|---|---:|---:|
| All switches (shipped) | 268.4 (16) | 197.4 (7) |
| Without `--process-per-site` | 268.4 (16) | 268.4 (16) |
| Without the hygiene switches | 271.3 (16) | n/a |
| Stock WebView2 (no switches, no low target) | 401.5 (16) | 402.6 (16) |

"Stock WebView2" is the same exe with `--ram-baseline`: no engine switches, no low memory target, no sleeping. It
stands in for "Edge with the same pages" (the spec's comparison): the same engine, run with no launch of `msedge.exe`
(that would put a window on the screen). A comparison with real Edge is still open (see below).

## 2026-12-13, PR 63 (audit fixes)

Measured 2026-12-13 with `fb-ram`: commit 4da0770, WebView2 Runtime 158.0.4370.61, AMD64 Family 26 Model 68 Stepping 0, AuthenticAMD, 32 logical processors, 62 GiB RAM. 3 run(s), median; each number is the median of 5 looks taken after 8 s to settle. Pages: `tools/ram/src/server.rs` (8 MiB of script memory each, a canvas, 150 paragraphs, a 300-row table, a 1 s timer), one loopback site per tab. Took 1128 s.

| Scenario | Flare Browser, whole tree (MiB) | FlareBrowser.exe alone (MiB) | Processes | Private commit (MiB) | Stock WebView2, whole tree (MiB) | Processes | Stock commit (MiB) |
|---|---:|---:|---:|---:|---:|---:|---:|
| Empty start (one blank tab) | 87.4 | 25.8 | 7 | 191.6 | 90.8 | 7 | 195.0 |
| 1 tab | 115.2 | 26.2 | 7 | 246.7 | 118.5 | 7 | 252.4 |
| 10 tabs, 10 sites | 270.2 | 27.2 | 16 | 821.2 | 401.6 | 16 | 831.4 |
| 10 tabs, 9 at level 1 (suspended) | 269.3 | 27.2 | 16 | 806.9 | 401.6 | 16 | 831.4 |
| 10 tabs, 9 at level 2 (no view) | 148.2 | 27.5 | 7 | 299.6 | 401.6 | 16 | 831.4 |
| 20 restored tabs, 1 awake | 113.3 | 26.3 | 7 | 243.3 | n/a | n/a | n/a |

The stock column's level rows repeat its 10-tab number: it does not sleep.

### The engine switches, 10 tabs (whole tree, MiB; processes)

| Variant | 10 sites | 1 site |
|---|---:|---:|
| All switches (shipped) | 270.2 (16) | 167.1 (7) |
| Without `--process-per-site` | 265.8 (16) | 267.5 (16) |
| Without the hygiene switches | 230.3 (16) | n/a |
| Stock WebView2 (no switches, no low target) | 401.6 (16) | 397.2 (16) |

## 2026-12-13, PR 64 (sharp page icons)

One run, not three: `fb-ram` often ends with "no page 0 within 45s" (2 of 3 tries, the same on the build from before
the 2026-12-13 audit fixes). Its pages have no icons, so the large icon reads of PR 64 are not measured here.

Measured 2026-12-13 with `fb-ram`: commit c6c681f, WebView2 Runtime 158.0.4370.61, AMD64 Family 26 Model 68 Stepping 0, AuthenticAMD, 32 logical processors, 62 GiB RAM. 1 run(s), median; each number is the median of 5 looks taken after 8 s to settle. Pages: `tools/ram/src/server.rs` (8 MiB of script memory each, a canvas, 150 paragraphs, a 300-row table, a 1 s timer), one loopback site per tab. Took 358 s.

| Scenario | Flare Browser, whole tree (MiB) | FlareBrowser.exe alone (MiB) | Processes | Private commit (MiB) | Stock WebView2, whole tree (MiB) | Processes | Stock commit (MiB) |
|---|---:|---:|---:|---:|---:|---:|---:|
| Empty start (one blank tab) | 87.2 | 25.9 | 7 | 243.4 | 93.1 | 7 | 197.0 |
| 1 tab | 114.6 | 26.6 | 7 | 298.6 | 120.9 | 7 | 253.9 |
| 10 tabs, 10 sites | 272.5 | 27.6 | 16 | 867.2 | 412.6 | 16 | 833.8 |
| 10 tabs, 9 at level 1 (suspended) | 271.3 | 27.5 | 16 | 854.2 | 412.6 | 16 | 833.8 |
| 10 tabs, 9 at level 2 (no view) | 151.6 | 28.5 | 7 | 353.5 | 412.6 | 16 | 833.8 |
| 20 restored tabs, 1 awake | 114.4 | 26.5 | 7 | 297.4 | n/a | n/a | n/a |

The stock column's level rows repeat its 10-tab number: it does not sleep.

### The engine switches, 10 tabs (whole tree, MiB; processes)

| Variant | 10 sites | 1 site |
|---|---:|---:|
| All switches (shipped) | 272.5 (16) | 200.8 (7) |
| Without `--process-per-site` | 274.7 (16) | 271.0 (16) |
| Without the hygiene switches | 275.8 (16) | n/a |
| Stock WebView2 (no switches, no low target) | 412.6 (16) | 404.7 (16) |

## What the numbers say

| Target (spec 10.2) | Measured | Verdict |
|---|---|---|
| `FlareBrowser.exe` alone, one blank tab: under 100 MB | 22.9 MiB | Met. |
| Whole tree, one blank tab: under 350 MB | 83.0 MiB | Met, with room. |
| Whole tree, 20 restored tabs, 1 awake: under 500 MB | 111.3 MiB | Met, with room. |
| Each level-2 sleeping tab, never loaded (a restored tab): under 1 MB extra | about 0.03 MiB ((111.3 - 110.7) / 19, two launches, within run-to-run noise) | Met. |
| Each level-2 sleeping tab, discarded after it was awake: under 1 MB extra | about 1.8 MiB ((127.1 - 110.7) / 9, same run, 7 processes both) | Missed. See the note below. |
| Whole tree, 10 pages, 1 awake and 9 hidden behind it: not above Edge | 268.4 MiB against 401.5 MiB stock | Met for the working set (against stock WebView2, not real Edge). Commit is the same (648.5 against 660.5 MiB): the low target trims, it does not free. |

One target is missed: a tab discarded after use leaves about 1.8 MiB behind, against 1 MB. Of the 16.4 MiB the 9 tabs
leave, 1.2 MiB is in `FlareBrowser.exe` (24.1 against 22.9 MiB); the rest is in the WebView2 processes that stay (the
same 7 in both rows). Which of them holds it, and whether it goes later, was not measured. Commit says more: 287.8
against 223.3 MiB, about 7.2 MiB per discarded tab. Not fixed in PR 10. Proposed: accept it for now (it is a small
fraction of the 15.7 MiB a level-2 step frees per tab), and measure per process before the next RAM pass. Max to say
yes or no (plan, open decisions).

The other targets were set far above what is real; spec 10.2 now lists proposed tighter ones, for Max to say yes or no
to.

The levers, one by one:

- **Low memory target for pages behind the front one** (`MemoryUsageTargetLevel` Low, set as a page goes behind the
  front one; an overlay that hides the front page does not lower it): the biggest lever. 10 tabs: 268.4 MiB against 401.5 MiB stock (-33 %). Its commit stays (648.5 against 660.5 MiB): the
  engine trims the hidden pages' working sets, it does not free them. A page brought back pays soft page faults, not
  a reload. Kept.
- **Level 1, suspend** (`TrySuspend`, 5 min by default): no RAM on top of the low target (268.2 against 268.4 MiB;
  commit -14 MiB). What it buys is CPU and battery: the page's timers and scripts stop. Kept, for that.
- **Level 2, no view** (30 min by default, or "Sleep now"): 9 tabs to level 2 take the tree from 268.4 to 127.1 MiB,
  about 15.7 MiB per tab with these pages, and 9 renderer processes end (16 to 7). A tab discarded after use then
  costs about 1.8 MiB (against 1 tab awake); a restored tab never loaded costs about 0.03 MiB. Kept.
- **`--process-per-site`**: no change with one site per tab (268.4 against 268.4 MiB, 16 processes both), and -26 %
  with 10 tabs of one site (197.4 against 268.4 MiB, 7 processes against 16): tabs of one site share a renderer. Kept.
  The cost: tabs of one site also share a crash and a busy main thread.
- **The hygiene switches** (`--disable-background-networking`, `--disable-component-update`, `--no-pings`,
  `--disable-features=...`, `fb-web/src/switches.rs`): -2.9 MiB with 10 tabs (268.4 against 271.3), about -4 MiB at
  the empty start (run 1: 83.6 against 87.5). Small, never a cost, and they stop the engine calling anyone on its
  own. Kept.

The empty start is 7 processes: the app, and WebView2's browser, GPU, network, storage, crashpad and one renderer.

## Growth since 13 December (issue 136, looked at 2026-12-22)

The full run of 2026-12-20 (`fb-ram --runs 3`, from the issue) against 2026-12-13:

| Scenario | 13 Dec (MiB) | 20 Dec (MiB) |
|---|---:|---:|
| 1 tab, whole tree | 114.6 | 139.5 |
| 10 tabs, whole tree | 272.5 | 317.5 |
| 10 tabs, 9 at level 2 | 151.6 | 169.6 |
| 10 tabs, `FlareBrowser.exe` alone | 27.6 | 57.7 |

CI builds of the days between, `FlareBrowser.exe` alone (one `--quick` run each, several at once, so only big steps
mean something):

| Build | 1 tab (MiB) | 10 tabs (MiB) |
|---|---:|---:|
| 15 Dec, first | 33.5 | 37.0 |
| 15 Dec, second | 33.9 | 51.0 |
| 16 Dec | 38.0 | 61.1 |
| 18 Dec | 36.4 | 77.5 |
| 19 Dec | 40.3 | 80.7 |
| 21 Dec (main) | 39.3 | 77.9 |

So the app's own growth is per tab. A large part is the mid-size pictures for the tab switch's slide (`thumbs.rs`): up
to 8 of them, about 4 to 6 MiB each as raw pixels. Now the 2 newest stay raw and the others are kept as PNG (95 and
310 KiB for two test pictures) and unpacked when a slide needs one (3 to 5 ms).

Before and after, the same quick build profile, `--quick`:

| Scenario | Before (MiB) | After (MiB) |
|---|---:|---:|
| 1 tab, app alone (2 runs each) | 39.0 | 38.8 to 39.8 |
| 10 tabs, app alone (4 before, 8 after) | 78.4 to 79.6 | 50.2 to 52.4 |
| 10 tabs, whole tree (4 before, 8 after) | 328.8 to 329.7 | 299.0 to 305.3 |

The full run after it, 2026-12-22 (`--runs 3`, commit aea89c7, release build, WebView2 159.0.4402.72):

| Scenario | Whole tree (MiB) | `FlareBrowser.exe` alone (MiB) | Stock WebView2 (MiB) |
|---|---:|---:|---:|
| Empty start | 94.6 | 33.3 | 97.9 |
| 1 tab | 141.9 | 39.4 | 145.2 |
| 10 tabs, 10 sites | 303.1 | 48.8 | 433.1 |
| 10 tabs, 9 at level 1 | 305.5 | 50.1 | 433.1 |
| 10 tabs, 9 at level 2 | 170.7 | 48.2 | 433.1 |
| 20 restored tabs, 1 awake | 141.0 | 40.2 | n/a |

- With 9 tabs at level 2 the whole tree is 176 to 180 MiB after, 205 to 208 before. Some runs of both builds read about
  90 to 110 MiB more (3 of 8 after, 1 of 10 before) with no more commit: memory not trimmed yet when it was looked at.
- Not explained: the app alone with 1 tab (about 39 MiB) and the rest of the growth from 1 to 10 tabs (about 12 MiB).
- `fb-ram` does not turn on the web new tab page or its preloaded tab, so their cost is not in these rows.

## 2026-12-24, a blank view ready for the own new tab address

`newtab-time` with `FB_NT_ADDRESS=/slow-picture` (a page of the test server), release build, with the view and without it
(`FB_E2E_NO_AHEAD=1`), taking turns:

| | Without | With |
|---|---:|---:|
| Ctrl+T to the page on screen, median of 40 (ms) | 315 | 271 |
| Private working set at rest, mean of 3 (MB) | 97.9 | 108.4 |
| Private commit at rest, mean of 3 (MB) | 206.2 | 225.2 |
| CPU in 30 s at rest, mean of 3 (s) | 0.48 | 0.54 |

One window has the view, however many are open. `fb-ram` sets no own address, so its rows do not have it.

## 2026-12-26, the ten new features (PRs 188 to 197 and 201)

`fb-ram`, release builds, against `main` before them. Median of 3 runs, "20 restored" of 2 (the run was ended in its third
round). MiB:

| State | Whole tree, before | after | App alone, before | after |
|---|---|---|---|---|
| Empty | 90.7 | 91.1 | 31.2 | 31.7 |
| 1 tab | 131.3 | 131.8 | 36.7 | 37.0 |
| 10 tabs | 255.1 | 256.4 | 46.4 | 47.9 |
| 10 tabs, level 2 | 154.9 | 156.9 | 45.9 | 46.8 |
| 20 restored | 131.9 | 133.1 | 37.1 | 37.5 |

About 1 MiB more, most of it in the app.

## Open

- Real Edge with the same pages is not measured: the tool would have to start `msedge.exe`, which shows a window
  (headless Edge is a different program shape). Max to say if that comparison is wanted, and how it may run.
- The pages are synthetic (8 MiB of script memory, a canvas, text, a table). Real sites (mail, video, docs) weigh more
  and differ more between awake and asleep; a by-hand run on real sites would make the per-tab numbers concrete.
- The audio guard (a tab that plays sound never sleeps) is tested with the fake engine only. An e2e against the real
  engine needs a page that plays without a click and without a sound on the PC that runs it (a muted page and an
  autoplay switch for the e2e only); not done in PR 10.
- The terminal's cost (spec 11) is not in these rows: the panel is never opened here. The PR 8 check stands
  (unchanged within 5 MB while the panel is never opened).
