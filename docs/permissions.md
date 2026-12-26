# Site permissions (look pick 16A)

A page that asks for the camera, the microphone, the location or the clipboard text gets a drawer. Before this,
every permission was denied with no question.

## What happens
- `fb-web` (`host.rs`, `hold_permissions`): WebView2's `PermissionRequested` is held with a deferral, like a download.
  The engine asks only when the request is one of four kinds, comes from a page view (not a popup), and the asking
  origin is the page's own http(s) origin (`walls::askable`). Everything else is denied at once and noted in the log.
  `SavesInProfile` is off, so the engine keeps no answer of its own.
- `WebEvent::Permission { tab, id, kind, origin }` goes to the shell. `WebBackend::answer_permission(id, allow)`
  answers it. A request still held when its view closes is denied.
- `crates/fb/src/permissions.rs` (pure, tested): the questions, the answers, the grants. Allow once is never saved.
  Allow always and Block are saved per origin and per kind in the `permissions` table (migration 4).
  Nothing is allowed before the saved answers are read. A question ends when its tab closes or the page goes to
  another origin (denied). Only the tab in front shows its question; a tab with a question or a grant never sleeps.
- The drawer (`ui/permission.slint`) is a column between the sidebar and the page. It pushes the page over (150 ms
  width, none when Windows animations are off).

## The address field's icons (2026-12-21)
Max: "don't show that; you can have an icon in the url bar and you can click it to readjust the setting for that".
The chip above the sidebar foot ("Location allowed") is gone. The drawer's question stays.

- One icon per kind, left of the star, for the page in front: the site has a saved answer, or this tab was allowed
  or denied. No icon otherwise. Blocked is struck through and dimmed; a camera or microphone that is open now is red.
  The tooltip says it ("Location allowed", "Location allowed for now", "Camera blocked", "Camera in use"). A narrow
  field shows fewer (none under 150 px). They follow the document that runs, not an address still loading.
- A click opens a menu (the native menu window): Allow, Block, Ask next time, the saved answer marked. It acts on
  the site in every tab. Block and Ask next time load again each tab that held a grant (the only way to take a
  camera's stream or an engine grant back); Allow loads nothing, and the menu says to reload if the page does not
  ask again. Ask next time deletes the saved row.
- The site card under the lock lists the same answers, and its Forget deletes them ([site-card.md](site-card.md)).
- The chip's Stop is gone with it: Block in the menu does that job (and saves the block).

## Limits
- Block and Ask next time take a grant back by loading the page again. A page with a `beforeunload` handler may get
  the engine's "Reload site?" question; if the person cancels it, the old document keeps what it had (a camera stream
  too) while the icon already says blocked, and new requests are refused. Not checked in a real window.
- A narrow field shows only the first icons that fit (camera and microphone first); widen the window for the rest.
- WebView2 has no call that says a camera or microphone stream is running, so "on" means allowed for this page
  until it leaves the site, not a live stream. "In use" comes from Windows' consent store, per PC, not per tab.
- Notifications are not asked about: a grant may let the engine show Windows toasts, which was not checked. They stay denied.
- A request from a frame of another site is denied, not asked.
- e2e `permission-icon` (and `-light`) covers the location; camera, microphone and clipboard are unit-tested only.
