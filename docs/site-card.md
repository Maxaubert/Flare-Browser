# Site card and clear browsing data (2026-12-25)

## The site card
A click on the lock in the address field opens a card (the native menu window, 248 px wide) over the live page:

- the site's name (whole, on up to three rows; a longer one loses its beginning, never its end), its connection, its
  cookies and stored size, the requests blocked, and its saved or given permissions;
- **Clear data and reload**: cookies and site storage go, then every open page of the site loads again;
- **Forget this site**: the same, and its history, closed tabs, zoom and permission answers go too.

"Not secure" (no encryption, or a bad certificate) is in the danger colour with a mark, and a line stands between what the
card says and what it can do.

Both ask first. The question's two answers are above the rows that lead to it, and the question is never shorter than
the card: a double click's second press lands on a row that does nothing. While it runs the site's card says
"Clearing..." (another site's card works as ever); it closes when all is gone, or stays, counts again and says "Some
data could not be cleared". That is said once: the next card shows the counts only.

**What "this site" is** (`fb_web::site::Site`): the page's host with http and https, and its `www.` twin, at the same
port. Other subdomains are other sites. A cookie counts when it is sent to one of those hosts, so a cookie of the
parent domain goes too, and a sister site that shares it may sign out. A cookie has no port either: clearing
`localhost:3000` takes the cookies of every other port, so the question says "Cookies of all ports go" for an address
with a port, `localhost` and an address of numbers.

**How:** cookies through the engine's cookie manager (`WebBackend::site_cookies`). `DeleteCookie` only sends the removal
on its way: the next read can still show the cookie (seen on runtime 159), so the host reads again, at most 40 times,
before it says a cookie stayed. A cookie with a partition (kept apart for each site around the page) is not matched by
`DeleteCookie`; those go through DevTools: `Storage.getCookies`, then `Network.deleteCookies` with the cookie's
`partitionKey`. Storage with DevTools `Storage.clearDataForOrigin` for each origin; `sessionStorage`
with a script in each open tab. The engine has 15 s, then the pages load again and the card says it failed.
Every open page of the site loads again, in all windows and rooms: with more than one the question says how many. A tab on
its way to another site is not loaded again, unless its old page is still there when that load ends, or after 15 s: it
could write everything back. When no other tab is at the site, the site is cleared once more before that load, or when
the old page is gone; with another tab there you may have signed in again, so it is not. An address you typed gets all
the time it needs. After a Forget such a page keeps its
permissions, and the icon that shows them, until it is gone.
Private windows have their own data: their pages, permissions and cards stay as they are.

**After Forget** the page that comes back is no visit, wherever it lands (a sign-in page), and neither is where the
site's own script takes it in the first 10 s. In a tab nobody has looked at since, no step at the site is one. An
address the person types is always a visit, and so are other sites. The cost: a link pressed at the forgotten site in
those 10 s is not recorded.

**The engine's own history** (a file in its profile; nothing of the app reads it) can only be cleared for all sites, and
every open tab then loses its Back. So Forget leaves a note (`unfinished_clears` in `settings.json`) and the next start
clears it, up to the time of the Forget. Visited links lose their colour then.

**It keeps:** the open tabs with their Back, bookmarks, downloads, the site's ad blocking switch, and cached files (the engine clears those for all
sites only). The stored size is the engine's own count: it leaves out cookies and `localStorage`.

## Clear browsing data
Settings, Privacy and Shield, or Ctrl+Shift+Delete. A range (last hour, day, week, all time) and four switches:

| Switch | At first | What goes |
|---|---|---|
| History | on | the app's visits, the page zoom of sites that are then in no history, bookmark, pin or open tab, and the engine's own history; with All time the closed tabs list too (it has no times) |
| Cookies | off | every site's cookies |
| Cached files | on | the engine's HTTP cache |
| Downloads list | off | rows of ended downloads, and the engine's own list; the files stay |

Clear asks once more under the switches, and the question names what goes and from when ("Delete history and cached files
from the last hour?"). It scrolls into view. Any change ends the question. A private window does not offer the group
([private-windows.md](private-windows.md)).
The engine's part (`WebBackend::clear_data`, `ICoreWebView2Profile2`) runs through a hidden view of its own, which
is never a tab: all web tabs may be asleep. When its window closes, another view starts over in the window that stays.
When the browser ends first, the next start does it (`unfinished_clears`), up to the time of the question. After 120 s
with no answer it says that some data could not be cleared. The choices and the result stay until the settings tab
closes. Escape ends the question, not the page. Clearing the engine's history takes the open tabs' Back.

**It keeps:** site storage (`localStorage`, IndexedDB: extensions and the new tab page have theirs in the same
profile; the Cookies row says so), saved passwords, bookmarks, permissions and settings. Open pages are not loaded again. The settings search finds the group and opens it.

## Code and tests
`crates/fb/src/shell/site.rs`, `crates/fb-web/src/site.rs`, `ui/shield.slint` (`ClearData`), `ui/bar.slint` (`lock`).
e2e: `site-card`, `site-card-light`, `site-forget`, `clear-data`, `clear-data-asleep`.
