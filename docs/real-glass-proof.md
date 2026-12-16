# Real liquid glass: proof

Date: 2026-12-16. Spike in `tools/glass-proof` (branch `spike/real-glass`, not for merge as it is).

**Result: it works.** A live WebView2 page (scrolling text, grid, moving colours) is refracted under glass shapes
by a GPU pixel shader, with edge bend, colour dispersion, frost, a lit rim and a drop shadow. Nothing is a still
or a painted picture. It ran only in an offscreen, never-activated window; **nobody has seen it on a monitor yet**,
and the glass over the desktop behind the window is built as a demo (below), also not yet seen on a monitor.

**Step 1 gate (the app's Slint chrome above the glass): go**, with a small patch to Slint's winit backend. See
[Step 1](#step-1-slint-chrome-above-the-glass). The page's keyboard, IME and accessibility are still not verified.

![glass](real-glass/glass.png)

| File | What it is |
|---|---|
| `real-glass/glass.png` | The composed window: page plus glass |
| `real-glass/page-only.png` | The same page without glass (taken a few frames later) |
| `real-glass/rim-crops.png` | 3x crops: sidebar corner, bottom capsule, round lens |
| `real-glass/video.png` | A playing muted `<video>` with the round lens over it |
| `real-glass/live.gif` | 36 frames, one each 80 ms: the page moves, the glass follows |
| `real-glass/contact-sheet.png` | 9 of those frames |

The pictures are a capture of the root visual (what the compositor puts together), not a screenshot of a monitor.

## How it works

One top-level window (`WS_EX_NOREDIRECTIONBITMAP`) with a `Windows.UI.Composition` tree:

```
root
  web    WebView2 draws here (composition hosting, RootVisualTarget)
  glass  sprite with a premultiplied swapchain, above web
```

1. `CreateCoreWebView2CompositionController` puts the page into `web`.
2. `GraphicsCaptureItem::CreateFromVisual(web)` gives every new page frame as a D3D11 texture. Only `web` is
   captured, so the glass never sees itself. Whether Windows draws a capture border for a visual capture on screen is
   not verified (nothing was on screen).
3. The shader (`src/glass.hlsl`) makes a half-size Gaussian blur, then draws one quad per shape: rounded-rectangle
   distance field, convex bezel, Snell's law (index 1.5), three samples for dispersion, frost thinner at the rim,
   rim light, shadow. Outside the shapes the swapchain is clear, so the page itself shows, untouched and sharp.
4. The same DWM composition that shows the page shows the glass above it.

## Measured

PC: RTX 5090, one 3840x2160 144 Hz display. Window 1280x800, four glass shapes. A weaker GPU will differ.
The PC was in normal use (the CPU figures move by tens of percent between runs: read them as rough).

| | Glass, capture unlocked | Glass, capture default | No glass |
|---|---|---|---|
| Page's own frames per second | 144 | 144 | 144 |
| Frames the glass (or the capture) got per second | 90 | 48 | 144 |
| GPU, shader work per frame (timestamp queries), median | 0.033 ms | 0.030 ms | - |
| GPU engines, our processes (perf counter, sum) | 3.8 % | 3.2 % | 2.5 % |
| CPU in draw and present, median | 11.0 ms (mostly waiting in `Present`) | 0.13 ms | - |
| CPU, host process (% of one core) | 34 | 1 to 6 | 2 |
| CPU, host and engine (% of one core) | 48 to 70 | 18 to 41 | 19 to 39 |
| Glass behind the page (page frames): median, and spread of 80 samples | 2 (about 14 ms); 1: 38, 2: 23, 3: 19 | 2 (about 14 ms); 1: 28, 2: 31, 3: 21 | - |

- "Capture default" is the API as it comes: it delivered 48 per second here. `MinUpdateInterval` (1 ms) unlocks it.
  The no-glass column captured the page too (to count frames) but drew nothing.
- With the capture unlocked, `Present` blocks for 11 ms, so the glass gets exactly 90.0 frames a second while the
  page makes 144. A third buffer and a frame-latency waitable object did not change it. A fixed 90 Hz pace with a
  144 Hz display points at the offscreen parking or the display setup (this PC also has virtual displays), not at
  the capture route. **Not verified.** It must be measured on screen before any decision, and the real build
  should draw on its own thread.
- **The glass is always late.** It shows a page frame 1 to 3 frames (7 to 21 ms) older than the sharp page around
  it, with either capture pacing. During a
  fast scroll the content under glass trails by that much. This comes from the route itself (capture, then draw).
  The `lag` mode measures it: the page paints its frame number as a colour, a probe shape copies half of that
  strip through the capture and the shader, and both halves are read from the composed result.
- GPU cost of DWM and of the capture copy itself is not in the shader figure and was not isolated.

## Video

A muted, looping, autoplaying H.264 `<video>` (a generated test clip, inlined into the page with `--page`) played in
the composition-hosted page. It was captured, and the lens bent it like the rest of the page (`real-glass/video.png`).
Protected (DRM) video, hardware overlays on a visible monitor and HDR video were not tested.

## Input in composition hosting

The page's window gets no mouse input by itself. Tested with messages posted to our own window (no system input):

| What | Result |
|---|---|
| Mouse move and click, sent on with `SendMouseInput` | The page button counted the click |
| Wheel (screen coordinates made client coordinates) | The page scrolled 300 px in three steps |
| Click on the sidebar, where the page has a button under it | Kept by the app; the button did not count |
| Cursor shape | `CursorChanged` asked for arrow and I-beam |

What a real app must forward or set:
- every mouse message, `WM_MOUSELEAVE` (with `TrackMouseEvent`), and `SetCapture` during drags (not built here);
- the cursor: on `CursorChanged`, `SetCursor` in `WM_SETCURSOR` (only observed, not applied);
- touch and pen with `SendPointerInput`; file and text drag and drop with `ICoreWebView2CompositionController3`
  (not built);
- focus with `ICoreWebView2Controller::MoveFocus`; screen readers through the composition controller's automation
  provider (not built);
- DPI: rasterization scale and raw-pixel bounds are ours to set.

**Not verified:** keyboard, IME, touch, drag and drop, accessibility, page popups such as `<select>` lists and
context menus on screen. They need real focus or a visible window.

## The other routes, and why they fall short

| Route | What it does | Why not |
|---|---|---|
| Today: CPU lens on a still picture | Bends a frozen picture | The page does not move under it |
| `Compositor.CreateBackdropBrush` / `CreateHostBackdropBrush` with effects | Live blur, saturation, tint; no lag (from the docs, not tried) | The app cannot read the pixels, and `DisplacementMapEffect` is `[NoComposition]`: no bend, no dispersion |
| DirectComposition effects (`IDCompositionDevice3`) | Blur, colour matrix, blend, shadow and so on | Its effect list has no displacement and no custom shader |
| DWM backdrops (Mica, Acrylic: `DWM_SYSTEMBACKDROP_TYPE`) | Fixed system materials behind the window | No shape, no shader, not over the page |
| In the page: CSS `backdrop-filter` with an SVG `feDisplacementMap` (Chromium) | Real bend of the live page with **no lag** | The glass must be injected into every site: the page can see, restyle or remove it, a site's CSP or its own stacking can break it, engine pages and error pages get nothing, and the browser's chrome would live in web content. Not tried here |
| WebGL over the page from inside it | - | A page cannot read its own pixels |

## The desktop behind the glass (demo)

`src/bin/desk-glass` is a browser-shaped window: the sidebar and top bar are clear glass over **the live desktop
behind the window**, the page (WebView2, composition hosting) is opaque in a hole of the glass, and the chrome is the
Slint route of step 1. Max chose this after he saw the browser's picture glass ("you cannot see anything through it").

**Not yet seen on a monitor.** Every run behind this section was offscreen. The person runs the demo.

```
C:\Users\Admin\Documents\Claude\Github\Flare-Browser\target\proof\desk-glass.exe --show
```

| Key or action | What it does |
|---|---|
| `1` `2` `3` | Clear, medium, frosted |
| `+` `-` | Bend strength, 0 to 250 % |
| `Esc`, or the X | Quit |
| Drag empty glass; drag the edge | Move; resize |

![clear](real-glass/desk-clear.png)

| Medium | Frosted |
|---|---|
| ![medium](real-glass/desk-medium.png) | ![frosted](real-glass/desk-frosted.png) |

These three are **not screenshots**. The "desktop" in them is made up (`backdrop.rs`), and the proof blends the page,
the shader's output and that picture as DWM would.

### How

1. `GraphicsCaptureItem` for the window's monitor, with no border and no pointer
   (`IsBorderRequired(false)`, `IsCursorCaptureEnabled(false)`).
2. `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` keeps our window out of that picture. If it fails, the desktop
   is not shown. At the start a magenta square is drawn and the first captured frame is checked for it; the console
   says `exclusion self-check passed` or `FAILED` (then a made-up desktop is shown).
3. The box under the window is copied out. An occlusion query counts the pixels that differ from the last box:
   none, and nothing is redrawn or presented. This also ends a feedback loop, should the exclusion ever fail.
4. Three blur levels, then the shader (`desk.hlsl`): lens at the rims, dispersion, tint that follows how light the
   surroundings are, a thin highlight from the top left, soft shadow. White text turns dark over light surroundings.
5. A move only changes the box's place, so the held frame is drawn again at once.

### Checked offscreen

| Check | Result |
|---|---|
| Scales 1, 1.25, 1.5, 1.75, 2, 2.25 (`SLINT_SCALE_FACTOR`), and a size change at each | Layout holds; 1, 1.5 and 2.25 looked at |
| Monitor capture of the real 3840x2160 desktop | Frames arrive; border reported off. The pictures stay private |
| Affinity | Set, and read back as `0x11` |
| Self-check code path (`--mode selfcheck`) | Runs. It cannot fail offscreen, so it proves nothing about exclusion |
| Click on a tab row, click on the page's button, keys `3 + +`, resize hit zones | As expected |

### Cost (RTX 5090, 3840x2160, window 1280x820 at scale 1, PC in use)

| Phase | Redraws/s | App CPU (% of a core) | Our GPU engines | DWM GPU | GPU per redraw |
|---|---|---|---|---|---|
| Nothing changes (made-up desktop) | 0 | 0.0 | 0.1 % | 5.6 % | - |
| Window moving (made-up desktop) | 82 | 33 | 1.3 % | 6.4 % | 0.05 ms |
| Real desktop, window still | 45 (86 captured) | 4.2 | 1.2 % | 8.9 % | 0.05 ms |
| Real desktop, window moving | 89 | 34 | 1.3 % | 8.8 % | 0.04 ms |

- Idle is free only while the screen is still. Anything that changes on the monitor makes a captured frame, which is
  copied (whole monitor) and compared. A change under the window is redrawn.
- The engine's processes are in the GPU column, not in the CPU column. DWM's figure is the whole PC's.
- About 90 redraws a second is the same `Present` wait as in the first proof. It is on the UI thread here.

### Limits

- **Not verified:** that the window is really left out of the capture, that no border shows, how the glass keeps up
  while dragged or resized, pacing on screen, HDR, more than one monitor, DPI change, minimise, the page's keyboard.
- **The window is not in screenshots, recordings or screen shares** (that is what the exclusion means).
- The app reads the whole monitor all the time it runs.
- With HDR on, the capture is converted to 8 bits, so bright parts may look different behind the glass.
- The glass shows the desktop one captured frame or more late.
- A window that spans two monitors shows grey glass for the part off its monitor.
- Offscreen modes: `--mode shots|input|live|perf|selfcheck --out <scratch folder> [--scale 1.5]`. `live`, `perf` and
  `selfcheck` read the real desktop: their folder is private.

## Step 1: Slint chrome above the glass

Question: can the app's chrome (Slint 1.18.1, software renderer, winit backend) be drawn sharp above the GPU glass,
with input going to the right layer? Proof: `tools/glass-proof/src/bin/chrome-proof.rs` with `ui/chrome.slint`
(tab rows with icons and text, buttons, an address field, hover states; glyphs from the app's `glyphs.slint`).

![chrome over glass](real-glass/chrome-hover.png)

![4K, the compositor's own picture](real-glass/chrome-4k-crop.png)

| File (all at scale 1.5) | What it is | Made by |
|---|---|---|
| `real-glass/chrome-4k-crop.png` | Top left of a 3840x2160 window: chrome, glass and live page | the compositor's capture |
| `real-glass/chrome-hover.png` | Chrome over glass over the live page, a tab row hovered | blended by the proof |
| `real-glass/chrome-crop-sidebar.png` | 3x crop: text, icons, rounded fills, glass rim | blended by the proof |
| `real-glass/chrome-crop-address.png` | 4x crop: typed text, caret, focus ring | blended by the proof |
| `real-glass/chrome-flat.png` | Glass off, flat page: the chrome as the compositor shows it | the compositor's capture |

"Blended by the proof" means: the page frame plus our premultiplied swapchain picture, added as DWM adds them. The
proof does that when the capture of the composed result gives no frame, which happened for most pictures (see
"Limits"). The two were compared only with the glass off (flat page: no difference). The first full run at scale 1
got all six of its pictures from the compositor's capture, and they were looked at (not committed).

### Route

The browser keeps Slint's winit backend. Only the presentation changes.

1. The window is made with `with_no_redirection_bitmap(true)` through the attribute hook the app already has.
2. `chrome-sink.patch` (two files of `i-slint-backend-winit`, about 80 lines): the software renderer draws into a
   premultiplied buffer of ours and hands it on with its dirty box, in place of the softbuffer present.
3. The buffer goes into an `R8G8B8A8` texture and is drawn after the glass, 1:1 with `Load` (no filtering). One
   swapchain, above the page's visual.
4. The window procedure is subclassed in front of winit's: a mouse message on the chrome goes on to winit (so Slint
   sees it as today), any other goes to the page with `SendMouseInput`.

The patch is needed. Slint's public API cannot hand out the buffer: the renderer trait is private and there is no
platform hook for it. The public `take_snapshot()` works, but redraws the whole window and costs 18 to 21 ms at 4K
for every change (see "The other route"). An own `slint::platform::Platform` would avoid the patch, but loses winit's keyboard, IME,
clipboard, accessibility and window handling. Slint's Royalty-free licence 2.0 allows modification (in the crate's
`LICENSES` folder, "modify").

### The other route: a layered window above

The chrome could instead be a layered owned window above the glass, as `omni_window` and `quick_window` do today:
`take_snapshot()`, premultiply, `UpdateLayeredWindow`. It needs no patch. It was not built here. Against it: 18 to
21 ms of redraw per change at 4K (measured above) plus the hand-over of the whole picture, a second window whose
moves and sizes can trail the main one, and chrome that is not in the same frame as the glass under it. It is the
fallback if a patched Slint crate is not wanted.

### Checked (all by running it, offscreen)

| Check | Result |
|---|---|
| Text, icons, rounded shapes, alpha edges at scale 1 and 1.5 | Crisp and clean in the frames (looked at); greyscale anti-aliasing, no fringes |
| Buffer over a flat page against the compositor's capture | Largest difference 0, at scale 1 and 1.5 |
| Partial redraws after hover, click and leave, against a fresh full render | 0 pixels differ |
| The same after typing | Only the blinking caret differs, every second look |
| Glass still bends the page | Yes: the rims, the round lens and the capsule |
| Hover and click on tab rows and buttons | Slint got them; one row's box was redrawn on hover |
| Click on the sidebar where the page has a button under it | Slint counted it, the page did not |
| Click on the page's button, three wheel steps | The page counted 1 click and scrolled 300 px |
| Keys a, b, c, Backspace after a click in the Slint field | The field got them; the page counted no key |

### Cost at 3840x2160 (scale 1.5, RTX 5090, PC in use)

| Step | Median | p95 |
|---|---|---|
| Slint, full redraw of the chrome | 1.0 to 1.3 ms | 1.4 to 1.6 ms |
| Slint, hover from row to row | 0.14 ms | 0.24 ms |
| Upload, whole texture (`UpdateSubresource`), until the GPU is done | 1.06 ms | 1.5 ms |
| Upload, a hover box (351x138) | 0.04 ms | 0.2 ms |
| Upload, whole texture with `Map` discard | 1.5 ms | 1.9 ms |
| One compose pass on the GPU (glass and chrome) | 0.08 to 0.09 ms | 0.14 ms |
| Compose call, CPU side | 11 ms, waiting in `Present` | 11 ms |

The chrome is cheap to draw and to upload: upload only the dirty box, with `UpdateSubresource`. The 11 ms in
`Present` is the same wait as above. It was on the UI thread here, so the real build must compose on its own thread.

The compose figure is the draw pass alone: the copy of the page and the blur are outside the timer here, so it is
not comparable with the 0.033 ms of the first table. The chrome measured is sparse (one sidebar, one bar). Full-window
Slint pages (settings, history) and the terminal were not measured.

### Limits of this proof

- **Page keyboard not verified.** It needs real focus, which the never-activated window does not have. IME, touch,
  drag and drop, `<select>` lists, context menus and screen readers were not tried, for the page or for Slint.
- The keys to Slint were messages posted to our window, not typed.
- **Windows sends no paint message to a window that is off every screen.** The proof sends `WM_PAINT` itself. On
  screen this is not needed (from how winit asks for a redraw; not verified). The e2e must do the same.
- **The capture of the composed result often gave no frame here, unexplained.** The page's capture (the one the
  glass uses) never failed, and the first proof captured its composed window without trouble. What differs here is
  not isolated (the winit window, the 11 ms `Present` on the UI thread). Sort this out before the e2e depends on it.
- One run of about a dozen ended when `ExecuteScript` on the page answered `0x8007139F` (wrong state). Not explained.
- **In one run the offscreen window became the foreground window** (scale 1.5, the clicks and keys run). The cause
  was not found. The window then lacked the app's `--e2e` styles; they were added and about six later runs did not
  repeat it, which does not prove they fixed it (`WS_EX_NOACTIVATE` does not stop a program's own foreground call).
  winit can force a window to the front (`focus_window`); no caller of it was found on this path, and WebView2's
  focus on a click was not checked. The proof now ends itself if it happens. Settle this before click tests of the
  composed window run on the person's desktop.
- The sink in the patch is for every Slint window. The app needs it per window (below).
- Not built: resize (swapchain, capture pool), device loss, DPI change.

## Moving the browser onto it

### What in the app is affected

| Part | Today | On composition |
|---|---|---|
| `fb-web/src/host.rs` (3200 lines), `backend.rs`, `fake.rs` | A child window per view; z-order raises, window regions for corners, `child_windows` | A composition controller and a visual per view; order and clip on visuals. `MoveFocus`, `AcceleratorKeyPressed` stay (check) |
| `still_cover.rs`, the still in `shell.rs`/`main.rs`, `app.slint`'s still image | Hide the page behind a picture of itself for menus and dialogs | Not needed: Slint draws above the live page. Delete |
| `menus.slint`, dialogs, the extensions/history/downloads pages | Drawn under the page's window | Drawing unchanged; the input router must know which areas are chrome now (an open menu's dismiss layer is all of the window) |
| Own windows: `omni_window`, `quick_window`, `downloads_popup`, `tip_window`, `glow_window`, `quick_dot`, the card | Layered top-level windows owned by the main one | Keep working, above the composed window (not tried). Their Slint windows, and the detached terminal, must keep the softbuffer present: the sink is per window |
| `still_blur.rs`, `backdrop_glue.rs` | Blur of the still under the centered bars | Still a picture at first; later the GPU's blur |
| Extension popup, `popup_frame.rs` | A raised child window, cut corners, shadow in a layered window | A second web visual above the chrome layer; corners and shadow by clip or shader |
| `side_slide.rs` | The page's view follows each frame | One compose per step. A capture pool that changes size at every step is likely costly (not measured): keep the page visual the window's size and move the page inside it |
| Terminal dock | Slint images | In the chrome buffer; output uploads its dirty box. Unchanged otherwise |
| `main.rs` | Attribute hook, `page_rect`, resize band, `take_snapshot` for e2e pictures | No redirection bitmap on the main window only; window procedure routing; resize band without a child window; a snapshot shows the chrome alone, so e2e pictures need the page composed in |

A web page has no "safe area": content under the sidebar is hidden, not moved. Either the page view starts beside
the sidebar (then the sidebar glass has only the app's own backdrop to bend), or the page runs under it and some
sites lose their left edge.

### PR scopes

Each keeps the app usable; composition stays behind a settings switch until PR 4 is done.

| PR | Scope | Done when | Size |
|---|---|---|---|
| 1 | The chrome sink: the patched backend in `vendor/` through `[patch.crates-io]`, sink per window, notices say "modified". No behaviour change | Gates and e2e pass with the sink off; a test shows the buffer equals `take_snapshot` | Small |
| 2 | Composition path behind the switch: composition controller behind `WebBackend`, visual tree, a swapchain with the chrome only, a render thread, resize and DPI, mouse, wheel, cursor, capture, window procedure routing. The UI reports which areas are chrome (bars, open menus, dialogs, pages); the proof used two fixed rectangles | Browsing by mouse and keys works on a hidden desktop (needs Max's OK); a RAM and frame-time table | Large |
| 3 | The rest of input and the engine's own UI: focus moves, accelerators, IME, touch, drag and drop, accessibility, `<select>` and context menus, extension popup as a visual | A hand test list signed off by Max | Large, the riskiest |
| 4 | Remove the stills: menus, dialogs and pages over the live page; delete `still_cover.rs` and the still logic; composition on by default | e2e passes without stills; old path deleted | Large (mostly deletion) |
| 5 | `fb-glass`: page capture, the shader, shapes reported by the UI, device loss, flat fallback; the Liquid glass theme | Frames looked at on screen; lag and frame rate measured on screen | Medium |
| 6 | Layout under sidebar and top bar (Max decides), e2e pictures, RAM and cost gates, delete the old picture glass | Gates in CI | Medium |

Risks:
- The patch must be carried over at every Slint bump. Ask Slint for a public hook.
- Input breaks in small ways that only hand testing finds (IME, touch pads with smooth scroll, drag and drop).
- Tests: capture of the page works offscreen; GitHub CI has no real GPU and this was not tried on WARP.
- `MinUpdateInterval` needs a newer Windows build; keep the flat glass as the fallback.
- Cost on laptops and integrated GPUs is unknown.

## What stays out of reach

- Zero lag: the capture route draws after the page. Only filters inside the compositor or the page have none, and
  neither offers our shader on the browser side.
- Refracting the desktop while the browser stays visible to screen sharing and screenshots (the demo gives it up).
- Protected (DRM) video under the glass: expected to capture as black. Not tested.

## Verified and not verified (first proof; step 1 has its own lists above)

Verified by running it here: composition hosting, visual capture of a live page while offscreen, plain H.264 video
in it, the shader, the composed result, mouse, wheel and click forwarding, the numbers above, that the window never took the foreground.

Not verified: how it looks and paces on a monitor, HDR, mixed DPI, minimised or covered windows, device loss,
keyboard and the list under "Input", protected video, other GPUs.

## Run it

Offscreen; it never shows a window. Use throwaway folders.

```
cd tools/glass-proof
bash vendor.sh   # makes vendor/: the registry's winit backend plus chrome-sink.patch
cargo build --profile proof
desk-glass --show   # the demo: the only command here that shows a window
chrome-proof --mode run|cost --out <folder> --user-data-dir <folder> [--scale 1.5]
glass-proof --mode shots|lag|perf|input --out <folder> --user-data-dir <folder>
            [--glass off] [--capture-interval default] [--seconds 10] [--page <our own .html>]
```

The exe lands in `<CARGO_TARGET_DIR or tools/glass-proof/target>/proof/`.

## Sources (read 2026-12-16)

- [Windowed vs. Visual hosting of WebView2](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/windowed-vs-visual-hosting)
- [ICoreWebView2CompositionController](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2compositioncontroller)
- [GraphicsCaptureItem.CreateFromVisual](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscaptureitem.createfromvisual)
- [GraphicsCaptureSession.MinUpdateInterval](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.minupdateinterval),
  [IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)
- [Compositor.CreateHostBackdropBrush](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.createhostbackdropbrush)
- [CompositionEffectBrush](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositioneffectbrush) and
  [Win2D DisplacementMapEffect](https://microsoft.github.io/Win2D/WinUI2/html/T_Microsoft_Graphics_Canvas_Effects_DisplacementMapEffect.htm)
- [IDCompositionDevice3](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nn-dcomp-idcompositiondevice3)
- [SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
- [DWM_SYSTEMBACKDROP_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type),
  [CSS backdrop-filter](https://developer.mozilla.org/en-US/docs/Web/CSS/backdrop-filter)
