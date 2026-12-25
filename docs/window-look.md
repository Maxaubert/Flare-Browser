# Window look (look plan P4)

Date: 2026-12-15. Setting `window_look` in `settings.json` (Settings, General, Appearance, "Window look"). A missing or
broken value is `classic`. Code: `crates/fb-theme/src/look.rs` (`WindowLook`), `crates/fb/src/window_look.rs`,
`ui/app.slint` (`window-look`).

| Value | What it is |
|---|---|
| Classic | The row beside the sidebar, the page edge to edge. The same sidebar as the other looks (2026-12-17). |
| Inset | The picks: flat window buttons 15.1A, inset rounded page card 15.5E, centered address pill that widens on focus 15.6A, nav at the far left of a row across the window 17E. |
| Quiet Pro | Page 5E: the Inset row, the page edge to edge, hairlines (row foot, sidebar edge). |

Every look (Classic too since 2026-12-17) gets: the front tab row tinted with the page's colour (9.1E), the hover card with site and ads
blocked (9.8A, a tooltip with three lines), and the sidebar foot as an icon bar (9.16B: Settings, History, Downloads with
a progress ring, Collapse) whose icons grow near the pointer (9.16D; a `Path` drawn at another size, no element scale).
Collapsed, the four are a column of icons. 9.4E-mru (closing the front tab returns to the tab used last) is for every look.

## How it works

- The top row is placed by hand (`top-row` in `app.slint`), not by a layout: beside the sidebar (Classic) or across
  the window with the sidebar under it (17E). A spacer in each column keeps its room.
- The pill is centered over the page when the room on both sides of the page's middle allows 240 px; else it fills the
  gap between the nav and the tools. Small window: Forward folds first, then pinned tools (`fwd-fits`, `max-pinned`).
  Forward shows only while the page can go forward.
- The page card is the `page` rectangle less 6 px at the right and bottom, radius 8 px. The page's view is a child
  window with no clip of its own: `Shell::set_page_corners` gives each page view of its window a window region (the way
  the toolbar popup's view has one); another window's full screen does not touch it. The host finds a page view's own window like an overlay's: the new child window after
  the controller was made, the one with the view's box. Only asked while a card look is on. A docked terminal makes
  the page square again (its boxes are Rust's).
- `layout_test.rs` is the unit form of `layout-small`'s top row and sidebar checks, for each look at four sizes.

## Not built (see the PR)

5A Calm Mica, 5B Liquid Glass (removed), 5C Warm Paper, 5D Night Studio's beam, 15.5A to 15.5D window borders, 15.7D floating
card, 9.14C tab-switch slide, memory in the hover card. The real page corners were not seen on screen (headless only).

## Search and downloads rows (P5)

- Centered bar rows are one dense line (7.3A, `OmniLook.row-h` 34 px, `omni_window::ROW_H`): mark, title, dim address, then
  "Switch to tab" or a star. The typed text is marked in the accent in the title and the address (7.2B,
  `suggest_hit.rs` splits the text, `HitText` in `omni.slint` draws it) and flashes for 120 ms per key (stepped by a
  timer, off when Windows' animation effects are off).
- Focus (7.8A): the centered bar gets an accent ring; the toolbar pill gets the ring in every look, and in the new row
  it widens over the tool buttons while it has the keys (the tools hide; a click on that spot lands on the pill).
- Downloads rows (8.4F): 3 px bar under the name, a red bar kept on a failed row, a green check or red cross on the tile
  corner when it is over (`DlBadge`). Tokens `ok`, `ok-ink`, `fail`.
- The toolbar field's own suggestion list (`SuggestList`) is unchanged.
