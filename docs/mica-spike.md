# Mica: the spike (timeboxed, not verified on screen)

The setting this was for is removed (Max, 2026-12-31).

Date: 2026-12-15. Question: can the main window show Windows' Mica (`BackdropType::TabbedWindow`) behind a translucent
sidebar and top row? This is the "Window material: Mica (experimental)" choice.

Read in the sources, nothing run (nothing may show on screen here):

- winit 0.30.13 has `WindowAttributesExtWindows::with_system_backdrop` and `WindowExtWindows::set_system_backdrop`. Both
  only call `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`.
- Mica shows only through client pixels that are transparent. Flare's window is drawn by Slint's software renderer
  through softbuffer 0.4.8. Its Windows backend (`backends/win32.rs`) copies the buffer with GDI `BitBlt`, which has
  no alpha handling, so every pixel is opaque. No backdrop can show through, whatever the pixels' alpha is.
- Getting alpha through would need a different present path (a layered window or DirectComposition), or a softbuffer
  with an alpha mode. That is not a spike-sized change and it is out of scope here.

Result: fails (by reading the code); unverified on screen. If someone wants to retry: set the attribute at window
creation in `window_attributes` (main.rs) and check a pixel of a screenshot of a window with a half transparent
sidebar, on a hidden desktop.
