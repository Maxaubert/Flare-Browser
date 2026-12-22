# The new look: picks, spec and plan

Date: 2026-12-15. Source of truth for the look work. Max chose everything below from the mockups in
`docs/mockups/2026-12-14-look-*.html` and `2026-12-15-look-*.html` (the number before the dot is the page, the
letter is the option; e.g. `7.3A` = page 7, option A). Max then left and said: build as much as you can, ask nothing,
make assumptions and list them. The assumptions are at the end.

## 1. Picks (locked)

| Area | Pick |
|---|---|
| Micro-interactions (page 4) | 4.1C tab-row hover, 4.2C front tab, 4.3C open/close, 4.4D drag, 4.5D pin, 4.6 toolbar press = `4.6C-fixed` (see controls page 3 fragment), 4.7C reload/stop, 4.8B downloads button with the check drawn inside a circle, 4.9B star, 4.10C shield counter, 4.11B downloads card open, 4.13B toast, 4.14C Ctrl+L bar, 4.16B new tab / empty state |
| Tab context menu (4.12) | No shortcut keys shown in the menu |
| Settings (page 6) | 6.1C, 6.2E, 6.4A, 6.8A, skin 6.3-S1, first start 6.12C |
| Tabs (page 9) | 9.1E row look, 9.4E-mru close order, 9.8A hover card, 9.10B collapse, 9.11-plain many tabs, 9.14C tab switch |
| Sidebar foot | The items of 9.16B (icon bar with tips, ring for download progress) with the magnify effect of 9.16D (dock) |
| Themes | 1.1A dark, 1.1D light, 1.2C Light/Dark/System control, 1.3B theme change, 1.4A tooltips, 2.1A material, 2.2A floating, 2.3A edge. A FOURTH value "Liquid glass" (page 18) is an option, never the default |
| Controls | 3.1B toggle, 3.2B buttons, 3.3C slider, 3.4D segmented, 3.5A field |
| Search | 7.2B match, 7.3A rows, 7.8A focus |
| Downloads | 8.4F row progress (the other download picks are in page 4: 4.8B, 4.11B, 4.13B) |
| Window | 15.1A buttons, 15.5E inset page card, 15.6A centered address pill; top row nav layout `17E` (Back/Forward/Reload at the far left, Forward hides when it cannot go, Reload becomes Stop while loading) |
| New tab | 10.3E tiles (favicon on a card, lifts 3 px) |
| Permissions | 16A drawer from the sidebar edge (page `look-16`) |
| Not wanted | Tab groups. Anything Max did not pick and that is not listed here |
| Full-window looks (page 5 / 15) | Build ALL as a switch; the default is chosen by Max after testing |

## 2. Rules for the build

- Branch per step from `origin/main`, stacked in the order of section 4. A PR per step. Nothing is merged
  without Max's yes. Nothing goes on screen; tests are headless.
- Motion is capped at 150 ms (`Motion.d`). Picks that wanted more run clamped (assumption A3).
- Flare cannot draw live blur, box-shadow, element scale/rotate or shaders. Glass = flat tint + 1 px edge lines +
  the one-time blur of a frozen page picture for floating bars (already in `still_blur.rs`).
- No em-dashes. Identity check, fmt, clippy, nextest before each PR is ready.

## 3. Out of scope for now (listed as questions at the end)

The 223 "included" checklist boxes on the decision page were never confirmed by Max, so features that are not
in the picks above (split view, Ctrl+Tab picture switcher, new-tab backgrounds, and so on) are NOT built.

## 4. Plan (order = dependency order)

1. **P1 Token plumbing, no visual change.** One `Theme` palette struct, one `apply_theme`, replace the hard-coded
   colours in `.slint` files with tokens, wire `fb-theme`. Dark output identical.
2. **P2 Light / Dark / System (+ glass value).** Palette for 1.1A and 1.1D, the 1.2C control in Settings, saved
   in `settings.json`, WebView2 preferred colour scheme and default background through `WebBackend`, DWM dark flag
   per window, follow Windows when System. The value `glass` exists and selects P7.
3. **P3 Controls and micro-interactions.** 3.1B to 3.5A, 4.1C to 4.16B (those Slint can draw), settings skin.
4. **P4 Layout.** 15.5E inset page card, 15.6A pill, 17E nav, 15.1A buttons, sidebar foot (9.16B items, 9.16D magnify
   stepped in Rust or pre-scaled icons), 9.1E rows.
5. **P5 Search and downloads rows.** 7.2B, 7.3A, 7.8A, 8.4F.
6. **P6 Permission drawer 16A.** Only if Flare asks for permissions through `WebBackend` today; otherwise the engine
   side is its own PR and this is reported as not built.
7. **P7 Liquid glass option.** Flat-tint glass for the sidebar, top row and popups as the fourth theme value. A
   timeboxed Mica spike; if it fails, ship the flat glass and report the result.

## 5. Assumptions (to confirm with Max)

Filled in as the build goes. See the end report.
