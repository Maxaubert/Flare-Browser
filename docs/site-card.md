# Site card and clear browsing data (2026-12-25)

## The site card
A click on the lock in the address field opens a card (the native menu window, 248 px wide) over the live page:

- the site's name, its cookies and stored size, the requests blocked, and its saved or given permissions;
- **Clear data and reload**: cookies and site storage go, then every open page of the site loads again;
- **Forget this site**: the same, and its history, closed tabs, zoom and permission answers go too.

Both ask first. The row that confirms is above the rows that lead to it, so a double click cannot confirm. While it
runs the card says "Clearing..."; it closes when all is gone, or stays and says "Some data could not be cleared".

**What "this site" is** (`fb_web::site::Site`): the page's host with http and https, and its `www.` twin, at the same
port. Other subdomains are other sites. A cookie counts when it is sent to one of those hosts, so a cookie of the
parent domain goes too, and a sister site that shares it may sign out.

**How:** cookies through the engine's cookie manager (`WebBackend::site_cookies`). `DeleteCookie` only sends the removal
on its way: the next read can still show the cookie (seen on runtime 159), so the host reads again, at most 40 times,
before it says a cookie stayed. Storage with DevTools `Storage.clearDataForOrigin` for each origin; `sessionStorage`
with a script in each open tab. The engine has 15 s, then the pages load again and the card says it failed.
A page that comes back after Forget is not recorded as a visit, also when it lands on a sign-in page.

**It keeps:** bookmarks, downloads, the site's ad blocking switch, and cached files (the engine clears those for all
sites only). The stored size is the engine's own count: it leaves out cookies and `localStorage`.

## Clear browsing data
Settings, Privacy and Shield, or Ctrl+Shift+Delete. A range (last hour, day, week, all time) and four switches:

| Switch | At first | What goes |
|---|---|---|
| History | on | the app's visits and the engine's own history; with All time the closed tabs list too (it has no times) |
| Cookies | off | every site's cookies |
| Cached files | on | the engine's HTTP cache |
| Downloads list | off | rows of ended downloads; the files stay |

Clear asks once more in the same row, and Cancel takes the button's place. Any change ends the question.
The engine's part (`WebBackend::clear_data`, `ICoreWebView2Profile2`) runs through a hidden view of its own, which
is never a tab: all web tabs may be asleep. After 120 s with no answer it says that some data could not be cleared.

**It keeps:** site storage (`localStorage`, IndexedDB: extensions and the new tab page have theirs in the same
profile), saved passwords, bookmarks, permissions and settings. Open pages are not loaded again.

## Code and tests
`crates/fb/src/shell/site.rs`, `crates/fb-web/src/site.rs`, `ui/shield.slint` (`ClearData`), `ui/bar.slint` (`lock`).
e2e: `site-card`, `site-card-light`, `site-forget`, `clear-data`, `clear-data-asleep`.
