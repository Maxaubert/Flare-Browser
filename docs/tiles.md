# Tiles

Status: approved by Max 2026-12-29 (address both ways, the same tiles in every room), being built. The look is mockup A of that day: wide tiles at the top of the sidebar, as Zen's
"Essentials".

## What it does

- A tile is a tab with a home address. It shows the site's icon in a wide box over the tab list. One tile fills the width, two and
  four stand in pairs, any other number three in a row. In the narrow sidebar they stand under each other.
- With no tiles there is nothing: no gap, no line, no text.
- A click opens the tab where it was left. The person can go to any page in it.
- The tile you are on has the colour of its site, as the front tab's row has (Max, 2026-12-29); the others are grey. With
  "Coloured tabs" off it is a lighter grey.
- After a restart of the browser every tile is at its home address again, asleep until the first click. A tile that was in front
  loads its home.
- Ctrl+W and Close close its page only: the tile stays, uses no memory, and the next click opens the home address.
- A tab's right click menu has "Add to tiles": the page it shows becomes the home. A tile's menu has "Go to home", "Use this page
  as home", "Change address..." and "Remove tile". A removed tile is a normal tab again, and one with no page just goes.
- "Change icon..." (Max, 2026-12-29) opens a card beside the tiles: a search over about 6,300 icons (AI, other logos, symbols), a tab for
  each, and the colour: the icon's own or one of seven. A pick shows at once and the card stays; Enter, Escape or a click elsewhere ends
  it. "Site's icon" goes back. The icon and its colour stay with the tile, also when its address changes. Own pictures were left out.
- Tiles are dragged among each other. A tab dragged onto the tiles becomes one, a tile dragged into the list becomes a tab.
- Pinned rows stay as they are, under the tiles.
- Settings > Tabs > "Tiles in the sidebar", on at first. Off: tiles are rows at the top of the list, and keep their home.
- Rooms: the same tiles show in every room. A second window has its own, none at first. A window that closes gives its tiles to the one that stays.
  A private window has none.
- Tiles follow the sleep setting of pinned tabs (`pinned_awake`). A tile opened in a new window by the menu goes there as a tile.

## How it is built

1. `fb-tabs`: `PageTab.tile` and `cold` (nobody opened it); the homes are the shell's. The order is tiles, pinned, others; add, remove, set the home, move, and what a close
   does. Tiles go along when another room comes to the front. `restore.rs` writes `home` only when set, so a session with no tiles
   stays the same file, byte for byte. An older version must read the file and show a tile as a pinned tab.
2. `shell/tiles.rs`: a click, a close to sleep, home, the restart. Only http and https addresses.
3. `ui/tiles.slint` and `tiles_glue.rs`: the grid, its names for screen readers, the menu, the address field, drag.
4. The icons: `tools/fetch-icons.ps1` gets three pinned packages (Simple Icons, Lucide, Lobe Icons; SHA-256 checked) and
   `tools/icons/pack.mjs` packs them into `crates/fb/bundled/icons.pack` (3.5 MB, git-ignored: no logo is in the public repo), which
   `build.rs` puts in the exe. `icon_pack.rs` reads it: the list is unpacked while it is used only, each picture by itself.
   `icon_picker.rs` + `ui/tile_icons.slint` are the card, an overlay like the extensions' dialog (`UiAct::FocusIcons`); only the lines in
   sight are made. `Home::face` is saved as `face` (`s:youtube #f04f4f`), written only when set; an id this build does not have
   shows the site's icon. A logo too dark or too light for the theme is drawn in the text colour. The sets have no logo of Amazon,
   LinkedIn, Slack or Outlook.
5. The setting, its search words, `docs/spec.md`, `CLAUDE.md`.

## Tests

Unit tests of the model (order, close, rooms, restore, an old file), the shell with the fake backend, layout facts and pictures in dark
and light. E2e: `tiles` (add, browse away, close, click), `tiles-restart` (home again, asleep), `tiles-drag`, `tiles-off`, `tiles-icon` (pick, colour, restart).

## Left out

Zen's "Clear" line, folders of tiles, tiles that follow into every window.
