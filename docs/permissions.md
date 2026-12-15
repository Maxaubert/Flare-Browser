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
  width, none when Windows animations are off). The chip above the sidebar foot says what the tab in front has:
  "Camera on" with Stop, "Location allowed", or "Camera blocked".

## Limits
- WebView2 has no call that says a camera or microphone stream is running, so "on" means allowed for this page
  until it leaves the site, not a live stream. Stop reloads the page and denies it camera and microphone until it
  leaves the origin.
- Notifications are not asked about: a grant may let the engine show Windows toasts, which was not checked. They stay denied.
- A request from a frame of another site is denied, not asked.
- The e2e suite has no scenario for the drawer yet (it was not run for this PR).
