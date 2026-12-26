# Private windows

Ctrl+Shift+N, or "New private window" in a tab's right click menu, opens a private window (Settings > Keyboard names
the key). A new tab there is a short page that says what is forgotten, and the window's title ends with " - Private".

What says that it is private (2026-12-25, after an audit: one faint chip was easy to miss):

- the top row and the sidebar lean to violet in every theme (`Theme.frame`), and the quiet text and glyphs
  on them are made strong enough to read there (4.5:1, `look::set_private`);
- a solid violet **Private** chip in the top row. It keeps its word at every window size with the usual tools; only with
  so many tools that the address field would get under 120 px is it a glyph alone (`chip-short` in `app.slint`);
- in F11 (no bars) a violet line of 4 px along the top edge, for as long as it lasts, and F11's banners begin with
  "Private window". A page's own full screen (a film) has no line.

The look is not approved by Max yet.

## What it does

- All private windows share one InPrivate profile of the engine. Cookies, storage and the cache live in memory and go
  when the last private window closes. A login in a normal window is not known in a private one, nor the other way round.
- Not written down: history, page icons and colours, the session, the closed tabs (Ctrl+Shift+T does nothing there), a
  site's zoom, permission answers, the ad blocker's switch for a site (shown, but only a normal window changes it), the
  download list. A private tab behind is paused as any other, but its view is never closed: its page would be lost.
- "Clear browsing data" is not offered there: what it clears is the normal windows' history, cookies and cached files.
  The page says so, and that private pages go when all private windows close.
- Kept on purpose: the files that were downloaded, and bookmarks the person adds with Ctrl+D.
- A new tab is blank: no widgets, no tiles, no start address. The address bar still suggests from the normal
  history and the bookmarks. It keeps nothing new.
- Extensions are off (their buttons and scripts). They are added, changed and removed in a normal window only: the
  settings page shows them with a note, and the store's button says why it installs nothing. Ad blocking works as set.
- A saved Block of a site holds. A saved Allow asks again. "Allow always" is not offered. An answer holds for that
  tab only, and the address field's permission icon changes it for that tab.
- A download still running ends with the last private window, so closing that window asks first ("Close window" or "Keep
  open"). With all windows closed at once the last private one asks and stays. The question goes away if the file is done meanwhile. Private downloads show in private windows only. A normal
  download shows in a private window only while no normal window is open, and only if it began in this run.
- A tab cannot be moved or dragged between a private and a normal window; the drag's label says so. "Move to new window" makes another private one.
- AI tools get nothing of it: while a private window is in front (or the tool runs in a private window's terminal), the
  helper answers only the terminal's own requests, and the prompt's note says that the page is private. An element of a
  private page cannot be picked for the quick message, and a local page's errors are not offered to it.
- An AI tool in a private window's terminal is in every window's list. What you wrote to it and what it asks show in
  private windows only: a normal one has its name, its state and the time.
- An address from another program opens in a normal window. If none is open, one is made, with the tabs, the size and
  the place of the last one that was closed. A quit then keeps those tabs too.

It does not hide anything from the network, the sites or an employer, and what the person types into the terminal
panel of a private window goes into the shell's own history.

## How it is built

- `fb_win::private::is_private(id)`: a private tab's id begins with `p` (`p12`), a normal one's with `t`. One counter gives
  both, so every layer that has a tab's id knows, and a new record must ask it.
- `fb-web/src/host.rs`: the view is asked for with `ICoreWebView2ControllerOptions::IsInPrivateModeEnabled`. After it is
  made, `adopt` reads the profile back: a view of the wrong kind is closed and the tab shows an error. It is never shown
  as a normal view. Calls that need the person's profile (extensions, cookies) take a normal view only.
- `crates/fb/src/shell/private.rs`: the window's side (the last normal window held, the end of the last private one).
- Unit tests: `shell/tests/private.rs`. E2e: `private-window`, `private-leaves-nothing` (a byte search of every file in the
  profile for a word used in private pages, with the same in a normal page as the control), `private-extensions`,
  `private-close-asks`, `private-popup`, `private-handoff`, `private-helper`.

## Not there yet

- A button in the top row to open one, and a setting. The key cannot be changed.
- A crash dump that the engine writes while a private page is open can hold parts of that page.
- Windows marks a downloaded file with the address it came from (the file's zone information). That stays with the file.
