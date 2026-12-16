# Real liquid glass: proof

Date: 2026-12-16. Spike in `tools/glass-proof` (branch `spike/real-glass`, not for merge as it is).

**Result: it works.** A live WebView2 page (scrolling text, grid, moving colours) is refracted under glass shapes
by a GPU pixel shader, with edge bend, colour dispersion, frost, a lit rim and a drop shadow. Nothing is a still
or a painted picture. It ran only in an offscreen, never-activated window; **nobody has seen it on a monitor yet**,
and the glass over the desktop behind the window is **not built**.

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

## Desktop windows behind the glass

Not built and not verified.
- Blur only: the host backdrop brush (above). It cannot refract.
- Refraction: the shader needs the pixels behind the window. The known way is to capture the whole monitor and set
  our window to `WDA_EXCLUDEFROMCAPTURE` so it does not see itself. Costs: **the browser then vanishes from every
  screenshot, recording and screen share**, a capture runs all the time over everything on screen (a privacy
  step), Windows draws a capture border unless the app gets borderless access, and monitor and window moves need
  handling. It was not tried because it cannot be done without a window on screen.

## Moving the browser onto it

The app today: Slint's software renderer draws the chrome into the window, and WebView2 is a child window. A child
window cannot be sampled or drawn over by this tree, so both must change.

| PR | Work | Main files | Size |
|---|---|---|---|
| 1 | Composition hosting behind `WebBackend`: tree per window, bounds, DPI, mouse, cursor, focus, capture of the mouse | `fb-web/src/host.rs`, `backend.rs`, `fake.rs`, new `fb-web/src/compose.rs`; `fb/src/main.rs` | Large |
| 2 | The rest of input: keyboard and accelerators check, IME, touch, drag and drop, accessibility, popups, menus, downloads and permission UI, extensions' popups | `fb-web`, `popup_frame.rs`, e2e | Large, the riskiest |
| 3 | Slint chrome as a texture with alpha, drawn above the glass | a Slint platform or window adapter that renders into our buffer; `main.rs`, `ui/*.slint` | Large |
| 4 | The glass renderer: shader, capture, a render thread, shapes reported by the UI, device-lost handling | new crate `fb-glass` | Medium |
| 5 | Layout: the page under the sidebar and top bar; e2e captures; RAM and cost gates | `shell.rs`, `dock.rs`, `side_slide.rs`, `tools/e2e` | Medium |
| 6 | Remove the old still-picture glass | `still_blur.rs` and the lens work | Small |

Five or six PRs, two or three of them large. Only the "Liquid glass" theme needs the capture and the shader, but
composition hosting changes input for **all** themes unless both hosting modes are kept (two code paths to test).

Risks:
- PR 3 is the open question. This spike drew no Slint. Slint's software renderer can draw into a caller's buffer,
  but the app uses Slint's winit backend, and how to get the chrome above the glass with correct alpha, input and
  accessibility is not proven. A smaller spike should answer it first.
- Input breaks in small ways that only hand testing finds (IME, touch pads with smooth scroll, drag and drop).
- A web page has no "safe area": content under the sidebar is hidden, not moved. Either the page view starts
  beside the sidebar (then the sidebar glass has only the app's own backdrop to bend), or the page runs under it
  and some sites lose their left edge.
- Tests: the e2e window is parked offscreen; capture works there (shown here), GitHub CI has no real GPU and this
  was not tried on WARP.
- `MinUpdateInterval` and `WDA_EXCLUDEFROMCAPTURE` need newer Windows builds; keep the flat glass as the fallback.
- Cost on laptops and integrated GPUs is unknown.

## What stays out of reach

- Zero lag: the capture route draws after the page. Only filters inside the compositor or the page have none, and
  neither offers our shader on the browser side.
- Refracting the desktop while the browser stays visible to screen sharing and screenshots.
- Protected (DRM) video under the glass: expected to capture as black. Not tested.

## Verified and not verified

Verified by running it here: composition hosting, visual capture of a live page while offscreen, plain H.264 video
in it, the shader, the composed result, mouse, wheel and click forwarding, the numbers above, that the window never took the foreground.

Not verified: how it looks and paces on a monitor, HDR, mixed DPI, minimised or covered windows, device loss,
keyboard and the list under "Input", the desktop behind, protected video, other GPUs.

## Run it

Offscreen; it never shows a window. Use throwaway folders.

```
cd tools/glass-proof
cargo build --profile proof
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
