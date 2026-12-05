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

## 2026-12-05, PR 10

Measured 2026-12-05 with `fb-ram`: commit 7838228, WebView2 Runtime 158.0.4370.61, AMD64 Family 26 Model 68 Stepping 0, AuthenticAMD, 32 logical processors, 62 GiB RAM. 3 run(s), median; each number is the median of 5 looks taken after 8 s to settle. Pages: `tools/ram/src/server.rs` (8 MiB of script memory each, a canvas, 150 paragraphs, a 300-row table, a 1 s timer), one loopback site per tab. Took 1078 s.

| Scenario | Flare Browser, whole tree (MiB) | FlareBrowser.exe alone (MiB) | Processes | Private commit (MiB) | Stock WebView2, whole tree (MiB) | Processes | Stock commit (MiB) |
|---|---:|---:|---:|---:|---:|---:|---:|
| Empty start (one blank tab) | 83.0 | 22.9 | 7 | 165.8 | 86.7 | 7 | 169.7 |
| 1 tab | 110.7 | 22.9 | 7 | 223.3 | 113.8 | 7 | 228.0 |
| 10 tabs, 10 sites | 268.4 | 24.3 | 16 | 648.5 | 401.5 | 16 | 660.5 |
| 10 tabs, 9 at level 1 (suspended) | 268.2 | 24.2 | 16 | 634.5 | 401.5 | 16 | 660.5 |
| 10 tabs, 9 at level 2 (no view) | 127.1 | 24.1 | 7 | 287.8 | 401.5 | 16 | 660.5 |
| 20 restored tabs, 1 awake | 111.3 | 23.9 | 7 | 225.2 | n/a | n/a | n/a |

The stock column's level rows repeat its 10-tab number: it does not sleep.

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

## What the numbers say

| Target (spec 10.2) | Measured | Verdict |
|---|---|---|
| `FlareBrowser.exe` alone, one blank tab: under 100 MB | 22.9 MiB | Met. |
| Whole tree, one blank tab: under 350 MB | 83.0 MiB | Met, with room. |
| Whole tree, 20 restored tabs, 1 awake: under 500 MB | 111.3 MiB | Met, with room. |
| Each level-2 sleeping tab: under 1 MB extra | about 0.03 MiB ((111.3 - 110.7) / 19) | Met. |
| Whole tree, 10 awake pages: not above Edge | 268.4 MiB against 401.5 MiB stock | Met (against stock WebView2, not real Edge). |

No target is missed. The targets were set far above what is real; spec 10.2 now lists proposed tighter ones, for Max
to say yes or no to.

The levers, one by one:

- **Low memory target for pages behind the front one** (`MemoryUsageTargetLevel` Low, set as a page is hidden): the
  biggest lever. 10 tabs: 268.4 MiB against 401.5 MiB stock (-33 %). Its commit stays (648.5 against 660.5 MiB): the
  engine trims the hidden pages' working sets, it does not free them. A page brought back pays soft page faults, not
  a reload. Kept.
- **Level 1, suspend** (`TrySuspend`, 5 min by default): no RAM on top of the low target (268.2 against 268.4 MiB;
  commit -14 MiB). What it buys is CPU and battery: the page's timers and scripts stop. Kept, for that.
- **Level 2, no view** (30 min by default, or "Sleep now"): 9 tabs to level 2 take the tree from 268.4 to 127.1 MiB,
  about 15.7 MiB per tab with these pages, and 9 renderer processes end (16 to 7). A sleeping tab then costs about
  0.03 MiB. Kept.
- **`--process-per-site`**: no change with one site per tab (268.4 against 268.4 MiB, 16 processes both), and -26 %
  with 10 tabs of one site (197.4 against 268.4 MiB, 7 processes against 16): tabs of one site share a renderer. Kept.
  The cost: tabs of one site also share a crash and a busy main thread.
- **The hygiene switches** (`--disable-background-networking`, `--disable-component-update`, `--no-pings`,
  `--disable-features=...`, `fb-web/src/switches.rs`): -2.9 MiB with 10 tabs (268.4 against 271.3), about -4 MiB at
  the empty start (run 1: 83.6 against 87.5). Small, never a cost, and they stop the engine calling anyone on its
  own. Kept.

The empty start is 7 processes: the app, and WebView2's browser, GPU, network, storage, crashpad and one renderer.

## Open

- Real Edge with the same pages is not measured: the tool would have to start `msedge.exe`, which shows a window
  (headless Edge is a different program shape). Max to say if that comparison is wanted, and how it may run.
- The pages are synthetic (8 MiB of script memory, a canvas, text, a table). Real sites (mail, video, docs) weigh more
  and differ more between awake and asleep; a by-hand run on real sites would make the per-tab numbers concrete.
- The terminal's cost (spec 11) is not in these rows: the panel is never opened here. The PR 8 check stands
  (unchanged within 5 MB while the panel is never opened).
