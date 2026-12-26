# Now playing and the floating video

Built 2026-12-25. Max approved the look on 2026-12-26.

## What you see
- **The card.** A tab that has made sound for 3 seconds gets a card at the foot of the sidebar, above the dock: the tab's
  icon, title and site, and under them 10 seconds back, play or pause, 10 seconds forward, and float. Only the buttons
  that work are there. A click on the title goes to the tab. In the rail it is one button: play or pause. It waits up to
  a second for the page's answer, so that it comes with its buttons.
- **A player that cannot be reached.** The card then has a note and "Playing on <site>" in place of the buttons, and goes
  to the tab. In the rail it is the note.
- **Which tab.** Each window's card is about its own tabs: the one whose video floats, else the one that began to play
  last, else the one paused last.
- **When it goes.** With its tab, when the tab sleeps, when the page goes on to one that plays nothing, or 5 minutes
  after a pause or the end of a float. A player that plays on with nothing to hear (a clip without sound) counts as
  paused here: 5 minutes. A paused card has a small cross that takes it away at once.
- **Alt+V** (or the card's last button) floats the video in a small window on top of the others. Pressed again, from any
  tab or window, it puts it back. The front tab's playing video comes first, a silent one too, then the card's. The
  tab in front never changes. A tab whose video floats never sleeps by itself.
- When nothing can float, the window says "No video here can float" (the zoom's words over the page).
- Full screen ends when its own video floats out of it. Another tab's video leaves it as it is.
- A focused terminal keeps Alt+V. It does nothing under a link popup. A person who had set Alt+V as the terminal's or the
  quick message's key keeps it there, and the button's tooltip then names no key. It cannot be set anew.

## Limits
- A player in another site's frame (an embedded video) or one the page keeps out of its document cannot be reached: the
  card then only goes to the tab, and the video does not float.
- Protected players and live streams have no skip buttons.
- There is no volume slider: many sites save their own volume. Mute is in the tab menu.
- In a very low window the card gives way, so that two tabs stay in sight. Alt+V still works.
- Float works on sites that ask browsers not to offer it.

## How it works
- `crates/fb/src/shell/media.rs` follows the tabs that sound (`WebEvent::Audio`); `media_script.rs` is the one script and
  the reading of its answer. A page is asked only once it has sounded (or by Alt+V), when its sound starts or stops, on a
  new document, and every 2 s while its video floats or while the player plays with no sound. One that does not answer
  in 10 s is asked again after 30 s. With no sound anywhere nothing is asked. A suspended tab is never asked: that would
  wake it.
- The script runs in the app's own isolated world of the page (`Page.createIsolatedWorld`, kept for the document), so the
  page's scripts cannot change what it calls or answers.
- The engine floats a video only on a person's click, so the float is sent as one. The page is asked without it first
  (`Verb::CanFloat`): only a page that has a video to float gets it. The page's own code can run in that click, or use it
  within the 5 s it lasts, so the host opens no window with it (`WebBackend::cdp_click`, `fb-web/src/lent.rs`). A press of
  the mouse, Enter or Space in that time makes the page's clicks the person's again.
- The small window is the engine's own picture in picture. The engine says nothing when it is closed, so a floating
  tab is read every 2 s.
- The card is `NowPlayingCard` in `ui/sidebar.slint`. Nothing is saved.
- Under `--e2e` a video floats only on the hidden test desktop; elsewhere the state's `media.float_wanted` says which
  tab's would have.

## Checked in the engine (2026-12-25, hidden desktop)
- Picture in picture works in WebView2, also when it is started while the tab is behind.
- The video plays on while its tab is behind, and while the tab moves to another window its small window stays.
- It works from the isolated world, for a video in a frame of the same site, and out of full screen.
- Closing the small window or the tab ends it, and no window is left after a quit.
- `IsDocumentPlayingAudio` comes and goes within 0.2 s, and stays on for a tab muted in the tab menu.
- YouTube, real screen (2026-12-26, EVO-X2, build of `aac50d5`): the card has all its buttons, Alt+V floats the video, it plays
  on over a new tab, and Alt+V there puts it back.
- Not checked: other real sites (Spotify, Netflix), and what the small window's own "back to tab" button does.

## Tests
Unit: `media_script.rs`, `shell/tests/media.rs`, `now_card_test.rs`. e2e: `media-none`, `media-card`, `media-card-light`,
`media-float-dry`, `media-float`, `media-float-click` (both on the hidden desktop).
