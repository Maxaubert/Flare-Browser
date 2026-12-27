# Pages this PC serves itself (built 2026-12-25; look approved 2026-12-26)

For work on a site of your own with a server on this PC. "Local" is `localhost`, `127.0.0.1` and `[::1]` over http or
https, at any port. Your home network and names such as `app.localhost` are not local. There is no setting.

## What you see
- **The offer.** The terminal shows a local address: "Open localhost:5173" and an x come at the start of the panel's
  header, with the path and the query when there are any. In a narrow panel the word "Open" goes first; the tooltip has
  the whole address. A click opens the page beside the one in front, and the keys stay in the terminal. A tab that has the page
  comes there instead, a blank tab in front takes it, and with no room for a second pane it is a tab in front. The offer
  is away while its page shows. After a click it comes back once the address left the screen and is printed again. The x
  hides that address for good in this terminal.
- **The wait.** A local page that does not load as its server is not there: the tab is called "Waiting for
  localhost:5173". The port is tried each second for a minute, then every 5 seconds, and the page loads once something
  listens. A server that gives no page, or ends at each load and starts again, is asked less and less: the pause after a
  failed load of ours doubles up to 10 seconds and stays so while the wait lasts. Only an address that you or the app
  chose is waited for: typed, offered, a bookmark, a restored tab, or your reload of a page that loaded. A page's link,
  form or new tab to a server that is not there gets the engine's own tries and no more, as a load of the wait looks
  like a typed one to the server. That stays so when the tab sleeps, comes back after a restart (`by_page` in
  `session.json`) or crashes: a local address that another site opened is waited for only once you send the tab there.
  A download from your own local page changes nothing: the page stays yours.
  The wait ends with a good load, another address, a stop, a download, a crash, level 2 sleep or the tab's end. A server that
  stops while its page is open changes nothing until the page is loaded again.
- **The errors.** A red count in the address field, left of the permission icons: failed `console.error` and
  `console.assert` calls, uncaught exceptions and failed requests of the page in front. Not warnings, a missing
  `favicon.ico`, what the ad blocker stopped, or an extension's errors. A click sends them to the AI in the terminal at
  once: the one in the tab in front, else one in another terminal tab of the window. When none runs, the picked one
  starts in a terminal tab of its own, in front; a server or a shell that was there goes on, gets nothing typed, and is
  the "Terminal" row under the agents ([quick-message.md](quick-message.md) 2.8). When the agent does not come, its tab
  closes again and a card says so. One that runs but does not connect in 15 s (it may ask you to sign in, or to trust the
  folder) keeps its tab, and so does a tab you typed into: the card then goes to it. Claude Code that was just started, or
  waits like that, gets the errors once it is connected; no second one starts. The next click on the same page counts after 2 seconds. In a narrow field
  the zoom and the icons go before the count does.

## How it works
- `local_page.rs` holds the rules with no window or engine: `Offers`, `Wait`, `Issues`, and `message` (what the AI gets:
  at most 10 different errors, each quoted and cut to 200 characters, between the marks every page text has (the page's whole
  address too: the sentence before them names only the server, and an `@` in any of it names no file), then "And N
  more."). `shell/local.rs` is the shell's part, `local_glue.rs` the window's.
- The offer reads the link marks of the last painted frame (`Emulator::last_links`), so it costs no scan of its own, and
  an address that scrolls past between two frames is missed.
- `local_probe.rs` tries a port on a thread of its own, made at the first wait: loopback addresses only, 500 ms at most
  each, nothing sent.
- `fb-web/src/page_watch.rs` hears `Runtime.consoleAPICalled`, `Runtime.exceptionThrown` and `Log.entryAdded`, only in a
  tab's page at a local address. `ContentLoading` starts each document's count. At most 50 errors a second are sent in
  full, the rest are only counted (and not read), and at most 50 different ones are kept. No more than 64 K characters
  of one event are read; an error longer than that counts with no text of its own. The engine still builds each event's
  text and the first part is copied on the UI thread: that cannot be left out. Error texts and addresses are never logged.
- `fb-web/src/runtime_use.rs` is the only place that turns a page's Runtime domain on or off: the page bridge (the
  store's button, the new tab page) uses it too.
- Under `--e2e` all of it is off but for `--e2e-local-tools` (the runner's own pages are on 127.0.0.1).
  `FB_E2E_LOCAL_TOOLS=1` runs any scenario with them on.

## Seen with runtime 159 (2026-12-25)
- A closed port ends a load with status 0, "unknown", not 12. A page that failed with an empty body (a bare 500) gives 0
  too, so the port is tried at once: with something there it is no wait.
- An empty answer gives 8, a reset one 10. A file and a 204 give 9.
- The engine tries a failed page again by itself, after 1 second, 5, 30 and then longer. Those tries end with 9 as well,
  so 9 never starts a wait, and it ends one only after a load of ours.
- `Runtime.enable` tells the document's errors so far. Turned off and on for one document it told them twice.
- A page with both domains on still sleeps (`TrySuspend`).

## Not done
- A helper tool with which the AI reads the errors by itself (`page_errors` in the design). The click is the only way.
- Errors in frames of another site and in workers.
- The wait is said by the tab's name only: the page area keeps the engine's error page, so with the sidebar hidden
  nothing says that the page loads by itself. A mark in the address field needs a look first.
- No keys for the offer and the count: like the address field's other icons they are for the mouse and screen readers.
  Which keys is Max's choice.
- With the chat on (the default since 2026-12-27) the errors go to the chat, not to the terminal: [chat-plan.md](chat-plan.md), step 4.
- With the chat off, the bar (Ctrl+Space) still writes to the terminal tab in front only.

Tests: units beside the code, `shell/tests/local.rs`; e2e `local-chip`, `local-chip-light`, `local-chip-focus` (hidden
desktop), `local-wait`, `local-errors`, `local-errors-light`, `local-bridge`, `local-send`, `local-send-server`,
`local-send-fails`, `local-send-waits`, `local-send-coming`, `local-link`, `local-sleep`.
