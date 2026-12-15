# Liquid glass: what is built, and the Mica spike

Date: 2026-12-15 (look plan P7). Choice: Settings, General, Theme, "Liquid glass" (`appearance: "glass"`). Never the default.

## What is built (flat glass)

- `Palette::glass()` in `fb-theme/src/look.rs`: the dark palette plus a list of overrides (`glass_overrides`): a cool
  ground `#16181f` (opaque, also the engine's background), the sidebar, top row, fields and rows as white at 4 to 9 %
  over it, edge lines (`divider`, `line`) at 16 % white, fainter shadows, floating grounds at alpha `0xe6`.
- The scheme is dark in glass, whatever Windows says.
- Floating bars (the Ctrl+L bar and the quick message bar): under glass a saved Off or Dim shows as Blur
  (`Backdrop::for_glass`), so they sit over the page's frozen picture blurred once (`still_blur.rs`). The saved
  Backgrounds row is not changed. The downloads card and menus keep their near-opaque tinted grounds.
- Not claimed: no live blur, no bending of the page behind, no shadows (the software renderer draws none).

## Mica spike (timeboxed): not verified on screen, expected to fail

Question: can the main window show Windows' Mica (`BackdropType::TabbedWindow`) behind a translucent sidebar and top row?

Read in the sources, nothing run (nothing may show on screen here):

- winit 0.30.13 has `WindowAttributesExtWindows::with_system_backdrop` and `WindowExtWindows::set_system_backdrop`. Both
  only call `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`.
- Mica shows only through client pixels that are transparent. Flare's window is drawn by Slint's software renderer
  through softbuffer 0.4.8. Its Windows backend (`backends/win32.rs`) copies the buffer with GDI `BitBlt`, which has
  no alpha handling, so every pixel is opaque. No backdrop can show through, whatever the pixels' alpha is.
- Getting alpha through would need a different present path (a layered window or DirectComposition), or a softbuffer
  with an alpha mode. That is not a spike-sized change and it is out of scope here.

Result: fails (by reading the code); unverified on screen. The glass look therefore stays flat-tint. If someone wants to
retry: set the attribute at window creation in `window_attributes` (main.rs) and check a pixel of a screenshot of a
window with a half transparent sidebar, on a hidden desktop.
