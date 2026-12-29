# The look: final notes

Date: 2026-12-16 (visual round 4, last sweep W4). Branch `look/z-integrated`. Picks and plan: `docs/look-spec-and-plan.md`
(on the `look` worktree), window layout: `docs/window-look.md`.

## Decision: Liquid glass removed (2026-12-16)

Max: "doesnt really work so drop the glass thign entierly". Removed in full: the Liquid glass theme (Settings and
setup), its Glass style and strength settings, the lens, the wallpaper sampling, the glass chrome under the sidebar
and top row, the lens on the held controls and floating bars, and the "Glass tint" window material. A saved
`appearance: "glass"` loads as Dark, a saved `material: "glass"` as Solid, and the saved `glass` keys are ignored.

Kept: the other five themes (unchanged), the Backgrounds rows (Off, Dim, Blur, Both) with their still blur, which were
there before the look work, "Window material: Mica (experimental)" (not glass code, see [mica-spike.md](mica-spike.md)),
and the new tab page's frosted cards (the card look of every theme; the CSS class is now `frost`). The pick pages
and pictures of the earlier rounds that showed glass are gone; older pictures may still show its tile in the picker.

## Round of 2026-12-17 (Max's feedback after trying the new tab page and the setup)

- **No column lines** in the studio's edit mode (the `gridlines` element is gone). The selection outline and the dashed
  slot stay.
- **Free placement, no gravity.** Grid rows are absolute: a card stays where it was dropped and a gap stays a gap
  (`grid.js`: `settle` only moves an item DOWN, and only when it lies on another one). The sites card is an ordinary card
  and can be dragged far below the clock card (the lowest row while holding is 14 rows under the last card); the clock
  card does not follow it. A drop onto another card goes to the nearest free place (`moveTo`), never pulling or
  pushing the others; a resize stops short of a neighbour (`resizeTo`). When a block's content needs more or fewer rows
  (`fitBlocks`), what lies below it moves by the same rows (`setHeight`), so a gap is kept. Saved layouts hold absolute
  rows already, so old ones load as they were (sites right under the clock stay there). Presets, Reset, Import/Export and
  undo/redo go through the same code. Tests: `node --test tools/ntp/test.mjs` (grid tests), and scenario 6 `sites-down`
  of `node tools/ntp/drag.mjs` (no lines, gap, clock unmoved).
- **Wallpapers**: none added in this round (more are wanted later).
- **Setup**: the Mica option is gone from the setup (and its line in the Done step); the window material stays in Settings.
  The layout step no longer shows small pictures: the overlay turns transparent on that step, the real sidebar and top
  row show above a compact panel with three text chips (Classic, Inset, Quiet Pro), and each pick is applied at once
  through `set_window_look`. Skip moves to the foot on that step; the window's own buttons stay usable. Theme, accent
  and tint picks were already applied live (same callbacks as Settings, Look).
- **Frosted look follows the accent** (`walls.js` `frostTones`): the second glow was a fixed violet. Now the soft glow, the
  default aurora ramp and the frosted cards use the accent plus a companion hue turned about 25 degrees (orange with
  rose, blue with indigo, green with teal, grey with slate), lowered in light output on dark pages so ink keeps
  contrast. The CSS variables are `--frost-a`, `--frost-b`, `--frost-edge`. Test `frost:` in `tools/ntp/test.mjs` checks
  all ten swatches and white, on Dark and Light, for ink contrast on the glow and on a card.

## What the look contains

- **Themes** (one picker, Settings, Look, and the setup's step 2): Dark, OLED, Light, Cream, Noctua.
  No "System" theme: a new profile starts Light or Dark as Windows' apps are (see Round T9 below).
- **Accent colour** (ten swatches or an own `#rrggbb`) and **background tint** with a strength slider, on top of any theme.
- **Top row**: Back, Forward (always shown unless "hide Forward" is on), Reload or Stop, and the sidebar toggle, at the far
  left. The address pill widens when clicked and narrows when the page takes the keys back. Downloads and terminal
  buttons and the window buttons sit at the right.
- **Sidebar**: tabs only, the New tab row under the last tab, and the foot dock (9.16D: by default Settings, History, Downloads, Ad blocking, Terminal, Collapse; opaque rainbow tiles, the list is editable, see "Foot dock: opaque rainbow tiles" below).
  A hover chip glides between rows; the front-tab chip moves at once (Max, 2026-12-16). Tabs are tinted from their favicon (memory only: the cache is
  never written to disk). The collapse button turns the sidebar into an icon rail.
- **Tab switch** (9.14C): at once; with the setting `tab_switch_effect` (off by default) the page rises into place. The sidebar's front tab shape
  is on the new row at once, and the Ctrl+Tab picture switcher.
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
- **Dragging in the studio** (2026-12-16, replaces the live reflow that flickered): while a card or a site tile is held
  or resized, only it and the dashed slot move. The slot changes with a margin past the half way line. The others move
  once, at the drop. Widget frames are never moved in the DOM or loaded again. Check with real pointer events in headless
  Edge: `node tools/ntp/drag.mjs [outdir] --shots` (by hand).
- **Setup** at the first start: full screen, five steps (Welcome, Theme, Accent, Layout and window material, Done), a
  slow animated ground at 40 fps. It can be run again from Settings, Look.

## Settings and where they are

All of them are saved at once in `<profile>\settings.json`.

| Setting | Key | Where in Settings |
|---|---|---|
| Theme | `appearance` (`dark`, `oled`, `light`, `cream`, `noctua`) | Look, Theme |
| Switch with the sun, place | `sun_theme`, `sun_place` | hidden, see Round T9 |
| Accent, tint, tint strength | `accent`, `tint`, `tint_strength` | Look, Colours |
| Window material | `material` | Look / Layout |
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

- Mica is not supported by the renderer (softbuffer copies the frame with opaque GDI `BitBlt`, no alpha). It is
  "experimental" in Settings only (not in the setup any more); see [mica-spike.md](mica-spike.md).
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
  Cream 0.6 %, Noctua 0.2 %, System 0.0 % of one core.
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
4. Tour: setup, six sites in tabs, Ctrl+T, Ctrl+L, Ctrl+Tab (hold Ctrl with `keybd_event`
   key down and up), Settings, Downloads, the collapse button, a resize and a move with `MoveWindow`, maximise
   (`ShowWindow` 3) and restore (9).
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
11. **Settings at 900 x 600.** All ten sections, scrolled to the end, in Dark; Look and Tabs in every theme. One fault:
    long titles were cut ("Search bar backgr..."); they wrap now.
12. **Dead code** in `setup.slint` (the `heat` function, `dim`, `ringed`, the glow plumbing in Slint and `setup_glue.rs`) is gone.
13. **New Settings tab position.** Already as spec section 7 says: right after the front tab (checked from Ctrl+, and from the
    foot gear with the first of four tabs in front).
14. **Collapse in the foot bar.** Mockup 9.16B shows four icons (Settings, History, Downloads, Collapse), so the bar has the
    fourth; the top row's Collapse (17E) stays. Both exist.
## Round W4 (2026-12-16): the last sweep

One tour on a fresh throwaway profile, release build, windowed.

What was done on screen: setup, six sites in tabs (example.com, Wikipedia, GitHub, Hacker News, BBC, MDN),
close a tab, drag a tab to the top (neighbours fade), switch tabs (the slide), Ctrl+L, Ctrl+T, a video wallpaper (picked
through the file dialog) and three widgets (Clock, Notes, To-do), Settings, a download (toast, then the card), the
permission drawer (microphone, camera, location), collapse and expand, resize (900 x 600, 1500 x 950), maximise and restore,
move, restart (twice), and every theme live.

Restart: the theme, the window's size and place, every tab with its icon and colour wash, the new tab's video
wallpaper, widgets and site count all came back. Restored tabs sleep until picked.

Idle CPU of `FlareBrowser.exe` itself over 10 s, mouse outside, front tab a still page, a New tab with a video wallpaper and
widgets open as a background tab: Dark 0.8 % of one core. The whole process tree (the engine's 17
processes included) was 1.7 %. With the new tab in front and its video playing the tree was 30 % (the video decode),
the browser process 0.3 %.

Faults found and fixed in this round:

1. **New tab studio at 1280 px: the toolbar ran under the Appearance panel** and off the left edge, and sat on the Customize
   chip. The toolbar goes to icons below 1500 px while the panel is open (a "Sure?" confirm still shows its word), and the
   Customize chip steps aside while editing (`ntp.css`).
2. **Downloads card did not close on a press in the sidebar or on another front tab** (the mouse poll could not be proven
   here, see Known limits). It now also closes on both (`downloads_popup.rs`, `main.rs`).

Not done: see the list in Known limits, and the display scales above.

## Round T9 (2026-12-16): the tab switch and the theme list

Max's picks from the look mockups, page 9 (`2026-12-14-look-9-tabs.html`, "Switching tabs"): **9.14 is now 9.14C for
the page plus 9.14D for the sidebar**. The page has its own time. `Motion.d` keeps its 150 ms cap for everything else.
Reduced motion turns both off. Checked with headless frame tests only (`tab_slide.rs`, `chip_test.rs`), not on screen.

- **Page (9.14C), 220 ms, `cubic-bezier(.16,1,.3,1)`.** The new page's still rises from 40 % in the direction of tab
  order and fades in. The old one moves 25 % and fades out. An opaque ground hides the live view meanwhile. In the
  last 30 % of the time the new still fades into the live page (a woken tab: once it has loaded, at most 600 ms). The accent line of the first version is gone.
- **Stand-in** (ground with a wash of the tab's colour) is used when there is no still: a restored tab not yet seen
  in this run, a tab outside the 8 last pictured, a still older than 30 minutes, a page that navigated in the
  background, or a page area of another shape (window resized, sidebar toggled).
- **Still instant:** a Ctrl+Tab walk, to or from Settings, History or Downloads (and the Slint fallback new tab page), a failed page,
  closing the front tab, and while an overlay, the sidebar's slide or the address bar is up.
- **Sidebar (9.14D): no glide** (Max, 2026-12-16, replaces the 450 ms travel). One 30 px shape is on the new row in
  the first frame after a click, a key switch or a close, also in the rail. The hover chip still glides between rows
  under the pointer, but it goes at once when its row becomes the front one, and the rows' own fills do not fade.
  A tab opened or closed above the front one moves the shape with its row. Tests: `chip_test.rs`.
- **System theme removed** from Settings and the setup. No saved theme, or a saved `system`, becomes Light or Dark
  from Windows at load. The setup saves it at its end.
- **Open for Max:** "Switch with the sun" was part of System. Its two rows are hidden (`SettingsSections.sun-offered`)
  and the switch changes nothing now; the code and the saved keys are kept. A profile that used it now gets Windows'
  mode. Give it a new home or remove it.

## Foot dock (2026-12-16): 9.16D replaces 9.16B

Max said the icon bar with a weak magnify did not work. The foot of the new looks is now mockup 9.16D, "Floating dock
that magnifies" (`FootDock` in `ui/sidebar.slint`). It replaces what the lines above say about the foot icon bar (W3
items 9 and 14). Since 2026-12-17 Classic has the dock too (see below). The top row is unchanged.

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
- The shadow is three faint layers (the software renderer draws no drop shadow).
- 2026-12-29: a slow pointer made the dock shake (a tile turned back up to 141 times in one pass at 225 %). Every edge is now
  worked out from the exact sizes and rounded by itself; never add up rounded sizes here. Test: `a_slow_pointer_does_not_shake_the_tiles`.
- Checked with headless frames only (`foot_dock_test.rs`, pictures with `FB_LOOK_SHOT_DIR`), not on screen.

## Foot dock: opaque rainbow tiles, an editable list (2026-12-17)

Max (2026-12-17): the tiles were translucent grey. They are now opaque and rainbow, the user can add and remove items,
and a tool is in the dock or in the toolbar, never both. Code: `foot_dock.rs` (list, rainbow, contrast, exclusivity,
pure and tested), `foot_dock_glue.rs` (window side, menus, saving), `FootDock` in `ui/sidebar.slint`, `ToolRow` in
`ui/bar.slint`.

- **Colour follows the place, not the tool.** The row always spans the whole rainbow (coral red to violet; one tile is
  the first colour), fully opaque, and an item added or removed shifts every colour to keep the spread. The colours were
  redone on 2026-12-17, see "Dock colours" below (the first set, saturation 0.82 at lightness 0.52, was neon). The "+" tile is not an item: it is
  a quiet opaque grey outside the rainbow. Rust computes the colours and hands them over in the `DockTile` model, so the
  unit test checks what is drawn (a pixel of each tile equals the Rust colour in all five themes).
- **Glyphs** are white or black, whichever has the higher WCAG contrast on the tile (never below 4.5, tested for
  every count and along the whole rainbow); with the new colours that is black on every tile. The page-in-front mark is a 2 px ring of the glyph colour at the tile's edge (the accent
  fill is gone); Downloads' progress ring and check use the glyph colour too.
- **Items** (7): Settings, History, Downloads, Ad blocking, Terminal, Collapse sidebar, Extensions (opens the
  Extensions page). Default list: the first six, as before. Bookmarks is not a separate tool (History is "History and
  bookmarks"), so it is not an item.
- **Edit:** a right click on a tile opens a menu above the row (beside the rail): Move left, Move right, Remove from
  the dock, and one "Add X to the dock" row per tool that is out. The "+" tile (shown while the dock holds fewer than
  six items and a tool is out, and alone when the list is empty) opens the Add menu with a click. Dragging to reorder was
  skipped; Move left and Move right do it.
- **Saved** in `settings.json` under `foot_dock`: `{"items": ["settings", ...]}`. A missing or broken value is the
  default list; unknown and repeated ids are dropped; an empty list stays empty (only the "+" tile); a list with
  entries of which none is known is the default.
- **Size.** The geometry is unrolled for seven tiles and works for any count. Six tiles or fewer keep the old numbers
  (30 px at rest, peak about 42.5 px; three items and the "+" tile peak at 44 px). Seven tiles cannot be 30 px at rest
  inside 224 px: they rest at about 26 px and peak at about 36 px. Tested at 3, 6 and 7 tiles, row and rail.
- **Exclusive with the toolbar** (`foot_dock::in_toolbar`), in every window look (the dock is in all three since
  2026-12-17). `ToolRow` got buttons for the tools it did not have: History,
  Ad blocking, Extensions and the Settings cog, each shown only when the dock does not hold it. Downloads and Terminal
  show in the toolbar only when pinned (Toolbar settings) and not in the dock. By default the toolbar therefore has
  neither Downloads nor Terminal, and has an Extensions button (Extensions is not in the default dock). Removing Downloads
  or Terminal from the dock pins it again, so it is never nowhere. Collapse is not a ToolRow tool: the button beside
  Back/Forward (17E) stays, so Collapse is also there when the dock holds it. Pinned extension buttons are not dock items.
- The downloads card (and its 4 s toast) hangs by Downloads' tile when the dock holds it: above it in the row, beside it
  in the rail.
- e2e: `toolbar-pins`, `toolbar-right` and `layout-small` write a dock list without Downloads and Terminal first, so
  the toolbar has them as before; the cog's menu in `toolbar-pins` is the tile's (no Unpin). New `foot-dock-edit`
  removes and adds a tile on the default profile. Not run on screen: unit tests and headless Slint frames only
  (`foot_dock_test.rs`; pictures with `FB_LOOK_SHOT_DIR`).

## The slide and the new tab page (2026-12-17)

Max: a switch to or from a new tab showed a pink page and no slide. Causes: (1) a tab just opened with Ctrl+T has no
`Ready` yet, so `Shell::note_switch` skipped the slide; (2) with no picture of the new tab page yet (it was only just
open, or its wallpaper had not painted) the stand-in took an accent keyed by the title "New tab", a pink wash.
Now: a new tab on the web page slides in and waits for the page's ready message like a woken tab
(`Shell::ntp_waiting`, at most 600 ms); the page's ready message asks for its picture (`thumbs.poke`); and the blank
page's stand-in is the plain ground (`tab_slide::stand_in_accent`). The Slint fallback page (web page failed) still
switches instantly. Not seen on screen: only the unit tests ran.

## Round of 2026-12-17 (second): one sidebar, new dock colours, leave edit mode by a click

Max: "all layouts should have the same sidebar, they are different, not all have the Apple dock like bottom"; "the
colours you chose are horrible"; "in customization on the new tab screen clicking an empty area should take you out of
it, and things then should auto save".

- **One sidebar in every look.** Classic, Inset and Quiet Pro now share the same sidebar: tinted tab rows, the hover chip,
  the New tab row, and the foot dock (the old Settings and Collapse rows are removed from `ui/sidebar.slint`, with the
  `FootRow` component and the `dock-mode` switch). The looks differ only in the top row and the page frame: Classic puts
  the address row beside the sidebar and runs the page edge to edge, Inset has the row across the window and a rounded
  page card, Quiet Pro the same row with the page edge to edge and thin lines. Tab tints (`tint_prefs`) apply in all looks.
  The dock and toolbar rule (a tool is in one place) now holds in every look: `foot_dock::in_toolbar` lost its
  `dock_visible` argument. Settings (look descriptions in Settings and in the setup) say so. In Classic the top row has
  no Collapse button (changed 2026-12-18, see the round below).
- **Dock colours.** The first set was HSL at S 0.82, L 0.52: saturated neon. Three candidates were drawn with the
  headless Slint harness (3, 6 and 7 tiles on Dark, Light and Cream; the pictures were temporary, the other two are not in
  the code): A, an even hue step in OKLCH (L 0.66, C 0.13), which gave a muddy olive and dull tones; B, keyframes in OKLCH
  with the hue run bent around the muddy zone (coral, orange, a lighter golden yellow, fresh green, a soft teal, blue,
  violet; L 0.60 to 0.82, C 0.085 to 0.16); C, the same hues deeper (L 0.52 to 0.72), which needed white glyphs on some
  tiles and black on others, so the row looked uneven. **B was picked**: soft sorbet tones that keep one weight on dark
  and on light sidebars, black glyphs on all of them (contrast over 7), no neon. The teal's chroma was lowered (0.11 to
  0.085) because its first value left the sRGB gamut and clipped to a harsh cyan. A tile's colour is still its place in
  the row: `foot_dock::rainbow` interpolates the keys (`KEYS`) at `i / (n - 1)`. Tests: the spread for 1 to 7 tiles,
  hue only goes on, every key is inside sRGB, modest chroma and lightness, no channel near 0 or 255, tile weights within
  one band, glyph contrast along the whole run, the pixel test in all five themes. No gradient or inner highlight: the
  pixel test needs the tile to be the exact colour, and flat tiles look cleaner next to the panel.
- **New tab page, edit mode** (`crates/fb/ntp/app.js`, `core.js`). A click on empty ground leaves edit mode.
  Empty ground is anything that is not a card (`.gi`), site tile, control, the edit toolbar, a menu, the appearance
  panel, a sheet or a notice (`FBCore.emptyGround`). The press and the release must both be on empty ground, nothing may
  be held, no drag or drop may have ended in the last 400 ms, and no menu or sheet may have been open at the press
  (`FBCore.leaveOnEmptyClick`). Every change is saved on the spot: the layout, wallpaper and name saves wait 120 ms
  only to join the steps of one gesture (it was 250 to 300 ms), and leaving edit mode by any route (empty click, Done,
  Escape, the edit button) and hiding or closing the page send what waits first (`flushSaves`). Done, Undo, Redo and
  Reset are unchanged. Tests: `node --test tools/ntp/test.mjs` (empty ground, the click rule, the save and exit
  wiring) and scenario 7 `empty-click` of `node tools/ntp/drag.mjs` (a drag that ends over empty ground and a click
  right after the drop stay in edit mode and are saved with no Done; a card click stays; an empty click leaves with the
  layout kept; Done still works), headless Edge.
- Not seen on screen: the Slint pictures of the dock were looked at (headless frames); the whole window and the e2e run
  only in CI.

## Round of 2026-12-18

- **Ctrl+Tab bar** shows only once Ctrl has been held 200 ms (`switcher_glue::SHOW_AFTER`). A quick tap switches with no
  popup; more Tab presses keep walking.
- **Quick message, Ctrl+Space twice** no longer opens the address field. Cause: on a blank tab and the web new tab page
  closing the bar asked for address focus. It now gives the keys back to what is in front.
- **Dock and Collapse.** Collapse sidebar is no longer a dock item; Extensions has its place (6 items, all in the
  default list; a saved "collapse" reads as Extensions, once). Every window look has the Collapse button in the top row.
  This replaces the item list and the "+" tile numbers of the 2026-12-17 section above.
- **Dock, drag to reorder.** Press a tile and move 4 px: it lifts and the others slide aside. Release saves. Escape, or
  a release more than 48 px off the dock, leaves the row as it was. A plain click still activates. Row and rail.
- **New tab page:** a right click on a site tile offers Remove. It takes the tile off the page and deletes the bookmark
  of that address and of that site's front page (deeper bookmarked pages stay). "Show N hidden sites" or adding the site
  again brings it back.
- **Tab, bookmark and tool menus** are windows over the live page (`ui/menus.slint` `PopupMenu`, `menu_window.rs`): no
  still, so an animated page keeps running. A press elsewhere closes the menu and also does what it does there, so a
  right click on another row opens that row's menu at once.
- **Dock colours** (superseded below: all options are now pickable). Options page:
  `Documents\Claude\research\flare-browser\2026-12-18-dock-colour-options.html`.
- Not checked on screen: the menus with a real mouse (outside press is polled, not under `--e2e`), a real tile drag, the
  Ctrl+Tab delay by hand, Classic's Collapse button.

## Dock colour styles (2026-12-18)

- Five dock styles per theme (`dock_style.rs`): 1 to 4 are the options page's -1 to -4, 5 is the shipped rainbow ("Now",
  the default). Picked in Settings > Look and on the setup's theme step; saved per theme in `settings.json` under
  `foot_dock_style`.
- Derived, not on the page: a row with fewer than six tiles takes colours between the six stops by place; in styles 1 to
  4 the "+" tile is a ring and glyph in the theme's icon grey; a lifted see-through tile gets the panel colour behind it.
  Hover (magnify), active (ring in the glyph colour) and drag work as before.
- Headless tests only (pickers, pictures of every style, row and rail). Not seen on the real screen.
