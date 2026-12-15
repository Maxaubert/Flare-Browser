# The look: final notes

Date: 2026-12-16 (visual round 4). Branch `look/z-integrated`. Picks and plan: `docs/look-spec-and-plan.md`
(on the `look` worktree), glass details: `docs/glass-mica-spike.md`, window layout: `docs/window-look.md`.

## What the look contains

- **Themes** (one picker, Settings, Look, and the setup's step 2): Dark, OLED, Light, Cream, Noctua, Liquid glass, System.
  System follows Windows' app mode, or sunrise and sunset ("Switch with the sun").
- **Accent colour** (ten swatches or an own `#rrggbb`) and **background tint** with a strength slider, on top of any theme.
- **Liquid glass**: a real lens over a picture of the desktop wallpaper (the window's ground). The sidebar, the top
  row, the nav group and the address pill bend the picture at their rim, split colour at the edge (dispersion) and
  carry a lit rim. Styles Clear, Frosted and Edge, and a strength slider. The glass follows the window when it moves,
  because the ground is read again from the wallpaper at the window's new place. Glass chrome never gets brighter
  than a fixed luma (`max_luma` in `glass_chrome.rs`), so icons stay readable over a bright wallpaper.
- **Top row**: Back, Forward (always shown unless "hide Forward" is on), Reload or Stop, and the sidebar toggle, at the far
  left. The address pill widens when clicked and narrows when the page takes the keys back. Downloads and terminal
  buttons and the window buttons sit at the right.
- **Sidebar**: tabs only, the New tab row under the last tab, and the foot icon bar (Settings, History, Downloads).
  A hover chip and a front-tab chip glide between rows. Tabs are tinted from their favicon (memory only: the cache is
  never written to disk). The collapse button turns the sidebar into an icon rail.
- **Tab switch**: a short slide on a click (setting `tab_switch_effect`), and the Ctrl+Tab picture switcher.
- **Pages as tabs**: Settings (sections Look, Layout, Tabs, New tab, Search and Downloads, Privacy and Shield,
  Extensions, Terminal and AI, Keyboard, Advanced, with a search field), History and Downloads.
- **Downloads**: a card under the toolbar button (also a toast when a download starts or ends), Ctrl+J for the list.
- **Permission drawer** from the sidebar edge, **Ctrl+L bar** (overlay window), context menus, tooltips.
- **Setup** at the first start: full screen, five steps (Welcome, Theme, Accent, Layout and window material, Done), a
  slow animated ground at 40 fps. It can be run again from Settings, Look.

## Settings and where they are

All of them are saved at once in `<profile>\settings.json`.

| Setting | Key | Where in Settings |
|---|---|---|
| Theme | `appearance` (`dark`, `oled`, `light`, `cream`, `noctua`, `glass`, `system`) | Look, Theme |
| Switch with the sun, place | `sun_theme`, `sun_place` | Look |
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
- The new tab page is still the Slint one; another workflow is rebuilding it as a web page.
- Display scaling of 125 and 150 percent was not tested: changing Windows' display scale is not safe to automate on this
  PC. The window was checked at 225 percent only. Layout uses logical pixels and `GetDpiForSystem`, and the e2e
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
