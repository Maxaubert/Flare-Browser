# Rooms

A room is a named set of tabs, for one project. A window shows one room at a time. A window with no rooms looks and works
as it always did. The look is not approved by Max yet.

## What it does

- Settings > Tabs > Rooms: **New room** makes one. The first press also turns the tabs of the window into "Room 1". Each
  room has a name (type it), one of six colours, and Remove. A new room scrolls into view with the keys in its name. A
  window has at most 12.
- Remove asks first: **Move tabs** (they join the room in front; if that is the removed one, the next room's tabs join
  it, and it takes that room's name) or **Close tabs** (they join the closed list, of which the last 25 can come back). A
  removed room that leaves one room ends the rooms, and the question says that the other name goes too. An empty room
  goes at once when two or more are left after it.
- A row above the tab list names the room in front. A click opens the list of rooms, each with its colour, and "Room
  settings". In the narrow sidebar the row is a box with an edge in the room's colour and a mark in it: the
  number its name ends in ("Room 7"), else its first letter. The name is in the tooltip.
- Ctrl+Shift+Page Down and Page Up go to the next and the previous room, from a page and from the terminal too, docked or
  in its own window (the room's page then has the keys). In a browser with no rooms the page and the terminal get these keys. A key the person set for the terminal or the quick
  message bar goes first.
- The tab menu's "Move to room..." moves a tab. The person stays where they are.
- Every room keeps its order, pins, splits and front tab. Its pages go on while another room is in front (music plays on),
  and sleep as any other tab behind.
- A link that a page of another room opens gets its tab in that room.
- Settings, History and Downloads have one tab per window: opened while it is in another room, it comes to this one.
- The room's last tab closes: the room gets a new tab, and the window stays.
- A window with rooms that closes while another normal window is open gives its rooms to that window, asleep. If it is the last
  normal window, it is saved as before. The window that gets them says so. A room that comes with a name this window has
  already gets the next free number, and a free colour.
- The only tab of the room in front can go to a window of its own: the other rooms stay, and the room gets a new tab.
- A private window has no rooms.
- The now playing card shows the tab that plays in any room; a click on it goes there.
- AI tools see the tabs of the room in front only. After the person goes to another room, or removes one, `switch_tab`
  and `close_tab` answer that the tool must call `list_tabs` again, since its numbers are of other tabs. This is kept for
  each session (the MCP server says its process with these three), so one tool's list does not make another's numbers good.

## How it is built

- `fb-tabs/src/rooms.rs`: the room in front is the `TabModel`'s own list; the others wait beside it. So all code that
  asks for "the tabs" sees the room in front, and code that must see every tab asks `all_tabs`, `all_ids` or `get_any`.
- `crates/fb/src/shell/rooms.rs`: switch, move, remove, restore, and a closing window's rooms. `rooms_glue.rs` and
  `ui/rooms.slint`: the row and the settings page. `rooms_glue::COLOURS` is in the order that is saved: never change it.
- `session.json` is version 3 only while some window has rooms; else it is the same version 2 file, byte for byte. The
  old fields hold the room in front, and `rooms` the others.

## Going back to an older version

An older version opens the room in front of each window, and puts the whole file aside as `session.json.v3`. The next
start of a version with rooms brings the other rooms back from it, once, beside what the older version saved, and deletes
the copy: it has the addresses of every tab, and "Clear browsing data" would not reach it.

## Tests

Unit: `fb-tabs` (`rooms.rs`, `restore.rs`, `tabs_store.rs`), `shell/tests/rooms.rs`, `rooms_test.rs` (the row and the settings
page, dark and light, with pictures). E2e: `rooms`, `rooms-split`, `rooms-restore`, `rooms-windows`, `rooms-helper`,
`rooms-terminal`, `rooms-keys` on the hidden desktop (the keys typed into a page), and by name `rooms-downgrade` with `--old-exe <a release without rooms>`.

## Not there yet

- Drag a tab onto the row, a key per room, rooms in the address bar's suggestions, more than one window's rooms in one
  list, moving the rooms in their order.
- `list_tabs` does not say that there are other rooms.
- Open for Max: a window with one named room (now one room means none), and an undo for Remove.
