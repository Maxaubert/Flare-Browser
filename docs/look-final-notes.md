# The look: final notes

Date: 2026-12-16 (visual round 4, last sweep W4). Branch `look/z-integrated`. Picks and plan: `docs/look-spec-and-plan.md`
(on the `look` worktree), glass details: `docs/glass-mica-spike.md`, window layout: `docs/window-look.md`.

## What the look contains

- **Themes** (one picker, Settings, Look, and the setup's step 2): Dark, OLED, Light, Cream, Noctua, Liquid glass.
  No "System" theme: a new profile starts Light or Dark as Windows' apps are (see Round T9 below).
- **Accent colour** (ten swatches or an own `#rrggbb`) and **background tint** with a strength slider, on top of any theme.
- **Liquid glass**: a real lens over a picture of the desktop wallpaper (the window's ground). The sidebar, the top
  row, the nav group and the address pill bend the picture at their rim, split colour at the edge (dispersion) and
  carry a lit rim. Styles Clear, Frosted and Edge, and a strength slider. The glass follows the window when it moves,
  because the ground is read again from the wallpaper at the window's new place. Glass chrome never gets brighter
  than a fixed luma (`max_luma` in `glass_chrome.rs`), so icons stay readable over a bright wallpaper.
- **Top row**: Back, Forward (always shown unless "hide Forward" is on), Reload or Stop, and the sidebar toggle, at the far
  left. The address pill widens when clicked and narrows when the page takes the keys back. Downloads and terminal
  buttons and the window buttons sit at the right.
- **Sidebar**: tabs only, the New tab row under the last tab, and the foot dock (9.16D: Settings, History, Downloads, Ad blocking, Terminal, Collapse).
  A hover chip and a front-tab chip glide between rows. Tabs are tinted from their favicon (memory only: the cache is
  never written to disk). The collapse button turns the sidebar into an icon rail.
- **Tab switch** (9.14C plus 9.14D): the page rises into place (setting `tab_switch_effect`), the sidebar's front
  tab shape travels to the new row, and the Ctrl+Tab picture switcher.
- **Pages as tabs**: Settings (sections Look, Layout, Tabs, New tab, Search and Downloads, Privacy and Shield,
  Extensions, Terminal and AI, Keyboard, Advanced, with a search field), History and Downloads.
- **Downloads**: a card under the toolbar button (also a toast when a download starts or ends), Ctrl+J for the list.
- **Permission drawer** from the sidebar edge, **Ctrl+L bar** (overlay window), context menus, tooltips.
- **New tab studio**: the new tab page is a web page (`crates/fb/ntp/`) with an edit mode. Customize turns on a 12 column
  grid; the clock, the search bar, the site tiles and widgets are cards you drag and resize. The toolbar has Add widget (a
  gallery of ready widgets: Clock, Weather, Location, Search, Most visited, Quick links, Notes, To-do, Calendar, Focus timer,
  Bookmarks, Downloads and more), Layouts (Minimal, Dashboard, Focus, Zen), Undo, Redo, Reset, Import, Export and Appearance
  (wallpaper: still, drawn, premium, your own picture or video up to 200 MB; dim, blur, hold still; place; how many sites;
  clock, date, greeting). Widgets run in a sealed frame with a permission and host list in their manifest. How to write one,
  the bridge, the fetch rules and the attack tests: [newtab-widgets.md](newtab-widgets.md). The layout is `new_tab.json` in the
  profile. A coloured tab's colour is never written to a file that outlives the session (it lives in `session.json` only).
- **Setup** at the first start: full screen, five steps (Welcome, Theme, Accent, Layout and window material, Done), a
  slow animated ground at 40 fps. It can be run again from Settings, Look.

## Settings and where they are

All of them are saved at once in `<profile>\settings.json`.

| Setting | Key | Where in Settings |
|---|---|---|
| Theme | `appearance` (`dark`, `oled`, `light`, `cream`, `noctua`, `glass`, `system`) | Look, Theme |
| Switch with the sun, place | `sun_theme`, `sun_place` | hidden, see Round T9 |
| Accent, tint, tint strength | `accent`, `tint`, `tint_strength` | Look, Colours |
| Window material | `material` | Look / Layout |
| Glass style and strength | `glass` | Look, Liquid glass (only while Liquid glass is chosen) |
| Layout (Classic, Inset, Quiet Pro), hide Forward | `window_look`, `hide_forward` | Layout |
| Tab colours, tab switch effect | `tab_colours`, `tab_switch_effect` | Tabs |
| New tab page options | `new_tab` | New tab |
| Floating bar backdrop | `overlay_backdrop` | Look |
| Toolbar buttons | `toolbar` | Layout |
| Quick message | `quick_message` | Terminal and AI |
| Setup done | `setup_done` | "Run setup again" in Look |

The window's size and place are in `window.json`; a first start (no file) fits the default size inside the first
monitor's work area and centres it.

## Known limits

- Real glass cannot warp the live page. The page is a WebView2 child window that the software renderer cannot sample. Glass
  bends only the wallpaper picture; floating bars show a frozen, blurred picture of the page.
- Mica is not supported by the renderer (softbuffer copies the frame with opaque GDI `BitBlt`, no alpha). The setup
  still lists it as "experimental"; see `docs/glass-mica-spike.md`.
- Bright wallpaper under glass is darkened to a fixed luma on the chrome (by design, for contrast). The page-area popup
  (downloads card) is a smoky tint; its fainter text ("No downloads yet") is lower in contrast than the rest.
- The context menus, tooltips and the quick bar keep a plain tint (no lens): see W3 item 15.
- Windows behind the browser are not shown through the glass. The glass bends a picture of the desktop wallpaper, not
  the other windows (the software renderer has no way to sample them).
- A page with no background of its own (a plain hand-written HTML file) draws on the engine's dark default ground, so its
  black text is hard to read. Chrome would draw such a page on white. Not changed in this round (an engine setting).
- The downloads card closes on a click elsewhere by polling the mouse (`GetAsyncKeyState`). Synthetic input from the
  test helper (`mouse_event`, `keybd_event`) was not seen by that poll in this session, so the poll could not be proven
  with a real click here. The card also closes now on a press in the window's own parts, on a changed front tab, on a
  move of the window and on its own button.
- Display scaling of 125 and 150 percent was not tested: changing Windows' display scale is not safe to automate on this
  PC. Earlier rounds checked 225 percent; round W4 ran at 100 percent (the screen was at 100 percent that night, so a 1280 x 800
  window is 1280 x 800 pixels). Layout uses logical pixels and `GetDpiForSystem`, and the e2e
  `layout-small` scenario covers narrow windows.
- A page that animates (for example the GitHub home page) keeps its own WebView2 renderer busy. The browser process
  itself idles at 0 to 1 percent of one core in every theme.

## Measured (2026-12-16, 3000 x 1900 px window at 225 percent, release build)

- Idle CPU of `FlareBrowser.exe` over 8 to 10 s, a still page, mouse away: Dark 0.4 %, OLED 0.2 %, Light 0.8 %,
  Cream 0.6 %, Noctua 0.2 %, System 0.0 %, Liquid glass 0.2 % of one core.
- The setup screen animates its ground on purpose (about 65 % of one core at 3000 x 1900 in the software renderer); it
  is shown once.

## How to run the visual test

Nothing here touches your own profile. Use a throwaway profile folder and the helper script described below.

1. Build: `cargo build --release -p fb` in the worktree (`CARGO_TARGET_DIR` is preset). The exe is
   `<repo>\target\release\FlareBrowser.exe`. Close any running copy first (it locks the exe), by its PID.
2. Start it windowed with a new profile: `FlareBrowser.exe --user-data-dir <scratch>\prof-x`.
3. Drive it with a small PowerShell helper that finds the window of that PID (`EnumWindows`, the largest visible
   one), brings it to the front, and checks that the foreground window belongs to that PID before every input
   (`SetCursorPos`, `mouse_event`, `keybd_event`). Take pictures with `System.Drawing` `CopyFromScreen` on the
   window's rectangle (`PrintWindow` shows black for the engine page). Look at every PNG.
4. Tour: setup (Dark, then Liquid glass), six sites in tabs, Ctrl+T, Ctrl+L, Ctrl+Tab (hold Ctrl with `keybd_event`
   key down and up), Settings, Downloads, the collapse button, a resize and a move with `MoveWindow`, maximise
   (`ShowWindow` 3) and restore (9). Move the window over a bright part of the wallpaper to check glass legibility.
5. Idle CPU: sum `TotalProcessorTime` of the app process over 10 s with the mouse outside the window.
6. Stop the app by its PID (`CloseMainWindow`, wait 4 s, then `Stop-Process -Id`), never by image name.
7. The headless suite stays the gate for logic: `cargo run -p fb-e2e --release -- --exe target/release/FlareBrowser.exe`.

## Round W3 (2026-12-16): leftovers, checked on screen in the release build

Each line: the fault before, what was done, and how it looks now. Pictures were taken windowed on a throwaway profile.

1. **Restored sleeping tabs lost their icon and colour (a globe after a restart).** Each open tab's entry in
   `session.json` now carries `icon` (the page's PNG, at most 12 KB, base64) and `tint` (`#rrggbb` or `neutral`). The
   closed-tab list never carries them. Both go with the session file and are cleared with it; nothing else on disk holds a
   colour. On restore the icon and colour show at once (`Shell::restore`, `Shell::set_tint`, `Ctl::keep_tint`). After a
   restart on three hosts the sleeping rows show their round icons and green, blue and orange washes.
   Tests: `restore.rs` (round trip, cap, closed tabs, bad hand-made values).
2. **A profile with `appearance: glass` and `setup_done` showed the setup and the dark theme.** Not reproduced: a profile
   written before the first start opens in glass with no setup. The log of the earlier profile shows its first start at
   the time the profile was made, and `settings.json` was written 21 minutes later, so the setup was right at that start.
   The file reader accepts BOM and UTF-16 files too. A test now covers a hand-written file in every encoding
   (`setup_glue.rs`).
3. **Glass sidebar: a bright ribbon and a pink blob cut at its edge.** The desktop wallpaper (`img24.jpg`) is a bright
   glass ribbon and a pink fold: it is the wallpaper, not a drawing fault. Kept. The sidebar slab is now calmer: blur 5 px
   (was 1.2), colour 1.08 (was 1.35), a weaker bend at the rim and a stronger tint, so no hard bright shape is cut at its edge.
4. **Glass downloads card and foot icons.** Glass fainter inks lifted: icon `#d2cec3`, dim `#c4c0b4`, dim2 `#9f9c92` (was
   `#a39f95`, `#a39f95`, `#85827a`). "3.0 MB" and the foot icons read clearly over the vivid wallpaper.
5. **Permission drawer.** In the Inset look it is a rounded card (8 px, the page card's ground, 6 px gaps) with no hard right
   edge and no seam at the sidebar's edge. The in-use chip says "Camera and mic" when both are on (a test).
6. **Collapsed rail.** The front tab's chip is stronger (14 %) and has a short accent bar on its left edge, in every theme.
7. **Tab menu.** Keep awake has a sun; Allow sleep and Sleep now keep the crescent.
8. **Dragging a tab.** The carried row is drawn over its neighbours (`z`), and the neighbours' rows fade to 28 % while one is
   carried, so the two texts never read as one line.
9. **Foot magnify.** Falloff 1.0, 0.55 and 0.25 of the peak (12 px wider, 8 px bigger glyph), whole pixels, sliding between
   items. The pointer comes from the window, so the bar does not shake. Note: a `TouchArea`'s `moved` is called only while
   it is pressed; a hover move is `PointerEventKind.move` in `pointer-event`.
10. **Sun place list.** It closes on a pick (it already did on screen). A place typed into `settings.json` has a row of its
    own, so "Custom (59.91, 10.75)" is not cut.
11. **Settings at 900 x 600.** All ten sections, scrolled to the end, in Dark; Look and Tabs in all seven themes. One fault:
    long titles were cut ("Search bar backgr..."); they wrap now.
12. **Dead code** in `setup.slint` (the `heat` function, `dim`, `ringed`, the glow plumbing in Slint and `setup_glue.rs`) is gone.
13. **New Settings tab position.** Already as spec section 7 says: right after the front tab (checked from Ctrl+, and from the
    foot gear with the first of four tabs in front).
14. **Collapse in the foot bar.** Mockup 9.16B shows four icons (Settings, History, Downloads, Collapse), so the bar has the
    fourth; the top row's Collapse (17E) stays. Both exist.
15. **Glass for the quick bar, tooltips and menus: not done.** The tooltip is drawn with GDI, with ClearType text on an
    opaque fill, which cannot sit on a translucent lens; the quick bar's window is drawn by its own pipeline (glow, ring,
    send motion, menus that change its size), so a lens per size would show flat first and again at each size. Menus are
    Slint overlays in the main window, which has no picture to sample. None of these is cheap. They keep their tint.

## Round W4 (2026-12-16): the last sweep

One tour on a fresh throwaway profile, release build, windowed. Pictures in `docs/screenshots/look/final/`:

| # | Picture |
|---|---|
| 01 | Setup, step 2: the seven looks, Liquid glass among them |
| 02 | Liquid glass main window on a real site (GitHub) |
| 03 | New tab: video wallpaper, clock, search, four sites, widgets below |
| 04 | New tab studio: edit grid and the Appearance panel (toolbar as icons) |
| 05 | New tab studio: the Add widget gallery |
| 06 | Settings, Look, with Liquid glass chosen |
| 07 | The downloads card under its button (glass lens) |
| 08 | The permission drawer in glass (calm veil in the gap round the card) |
| 09 | Ctrl+L, the centered address bar over the page |
| 10 | The collapsed icon rail |
| 11 | All seven themes (Dark, OLED, Light, Cream, Noctua, Liquid glass, System), Settings, Look |
| 12 | The Ctrl+Tab picture switcher |

What was done on screen: setup (Liquid glass), six sites in tabs (example.com, Wikipedia, GitHub, Hacker News, BBC, MDN),
close a tab, drag a tab to the top (neighbours fade), switch tabs (the slide), Ctrl+L, Ctrl+T, a video wallpaper (picked
through the file dialog) and three widgets (Clock, Notes, To-do), Settings, a download (toast, then the card), the
permission drawer (microphone, camera, location), collapse and expand, resize (900 x 600, 1500 x 950), maximise and restore,
move, restart (twice), and all seven themes live.

Restart: the theme (Liquid glass), the window's size and place, every tab with its icon and colour wash, the new tab's video
wallpaper, widgets and site count all came back. Restored tabs sleep until picked.

Idle CPU of `FlareBrowser.exe` itself over 10 s, mouse outside, front tab a still page, a New tab with a video wallpaper and
widgets open as a background tab: Liquid glass 0.5 %, Dark 0.8 % of one core. The whole process tree (the engine's 17
processes included) was 1.4 % and 1.7 %. With the new tab in front and its video playing the tree was 30 % (the video decode),
the browser process 0.3 %.

Faults found and fixed in this round:

1. **Permission drawer, glass: a thin vivid streak** of the wallpaper picture in the gap between the drawer card and the page.
   The drawer now lays a dark veil under its card over Liquid glass (`permission.slint`).
2. **New tab studio at 1280 px: the toolbar ran under the Appearance panel** and off the left edge, and sat on the Customize
   chip. The toolbar goes to icons below 1500 px while the panel is open (a "Sure?" confirm still shows its word), and the
   Customize chip steps aside while editing (`ntp.css`).
3. **Downloads card did not close on a press in the sidebar or on another front tab** (the mouse poll could not be proven
   here, see Known limits). It now also closes on both (`downloads_popup.rs`, `main.rs`).

Not done: see the list in Known limits, and the display scales above.

## Round T9 (2026-12-16): the tab switch and the theme list

Max's picks from the look mockups, page 9 (`2026-12-14-look-9-tabs.html`, "Switching tabs"): **9.14 is now 9.14C for
the page plus 9.14D for the sidebar**. Both have their own times. `Motion.d` keeps its 150 ms cap for everything else.
Reduced motion turns both off. Checked with headless frame tests only (`tab_slide.rs`, `chip_test.rs`), not on screen.

- **Page (9.14C), 220 ms, `cubic-bezier(.16,1,.3,1)`.** The new page's still rises from 40 % in the direction of tab
  order and fades in. The old one moves 25 % and fades out. An opaque ground hides the live view meanwhile. In the
  last 30 % of the time the new still fades into the live page (a woken tab: once it has loaded, at most 600 ms). The accent line of the first version is gone.
- **Stand-in** (ground with a wash of the tab's colour) is used when there is no still: a restored tab not yet seen
  in this run, a tab outside the 8 last pictured, a still older than 30 minutes, a page that navigated in the
  background, or a page area of another shape (window resized, sidebar toggled).
- **Still instant:** a Ctrl+Tab walk, to or from Settings, History, Downloads or the new tab page, a failed page,
  closing the front tab, and while an overlay, the sidebar's slide or the address bar is up.
- **Sidebar (9.14D), 450 ms, same curve.** One 30 px shape travels to the new row, also in the rail and after the
  last tab closed. A tab opened or closed above the front one moves the shape with its row at once.
- **System theme removed** from Settings and the setup. No saved theme, or a saved `system`, becomes Light or Dark
  from Windows at load. The setup saves it at its end.
- **Open for Max:** "Switch with the sun" was part of System. Its two rows are hidden (`SettingsSections.sun-offered`)
  and the switch changes nothing now; the code and the saved keys are kept. A profile that used it now gets Windows'
  mode. Give it a new home or remove it.

## Foot dock (2026-12-16): 9.16D replaces 9.16B

Max said the icon bar with a weak magnify did not work. The foot of the new looks is now mockup 9.16D, "Floating dock
that magnifies" (`FootDock` in `ui/sidebar.slint`). It replaces what the lines above say about the foot icon bar (W3
items 9 and 14). Classic keeps its two rows. The top row is unchanged.

- A rounded panel (14 px), six buttons of 30 px, 4 px apart. Size is `30 + 14 * exp(-x*x / (2*30*30))`, x the pointer's
  distance to the button's middle along the dock. The panel and the neighbours reflow; the buttons grow up out of the
  panel. It eases in and out over 150 ms (off with reduced motion); between, the sizes follow each pointer move.
- The collapsed rail is the same dock as a column (42 px wide), magnifying along y. It grows within its own room,
  so it never covers the permission chip or the tabs.
- **Difference from the mockup:** its dock is about 247 px long under the pointer and the sidebar is 224 px (the page is
  an engine view, nothing can draw over it). The padding goes from 7 to 3 px and the gaps from 4 to 2 px while it grows,
  and every button gives up a little: the peak is about 42.5 px, not 44. The rail's column follows the same rule.
- Icons are the app's vector glyphs (not the mockup's drawings) at 55 % of the button.
- States: a lit fill for the page in front (Settings, History, Downloads, Ad blocking) and for an open terminal; a ring
  on Downloads while files come, a ring with a check when one ended well. Tooltips sit above the row, beside the rail.
  The buttons are accessible buttons; there is no Tab-key focus in the foot (there was none before).
- The shadow is three faint layers (the software renderer draws no drop shadow). In Liquid glass the panel is opaque.
- Checked with headless frames only (`foot_dock_test.rs`, pictures with `FB_LOOK_SHOT_DIR`), not on screen.
