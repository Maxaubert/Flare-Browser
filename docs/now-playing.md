# Now playing and the floating video

Built 2026-12-25. The look is not approved yet.

## What you see
- **The card.** A tab that has made sound for 3 seconds gets a card at the foot of the sidebar, above the dock: the tab's
  icon, title and site, and under them 10 seconds back, play or pause, 10 seconds forward, and float. Only the buttons
  that work are there. A click on the title goes to the tab. In the rail it is one button: play or pause.
- **Which tab.** Each window's card is about its own tabs: the one whose video floats, else the one that began to play
  last, else the one paused last.
- **When it goes.** With its tab, when the tab sleeps, when the page goes on to one that plays nothing, or 5 minutes
  after a pause.
- **Alt+V** (or the card's last button) floats the video in a small window on top of the others. Pressed again, from any
  tab or window, it puts it back. The front tab's playing video comes first, a silent one too, then the card's. The
  tab in front never changes. A tab whose video floats never sleeps by itself.
- A focused terminal keeps Alt+V. It does nothing under a link popup. A person who had set Alt+V as the terminal's or the
  quick message's key keeps it there.

## Limits
- A player in another site's frame (an embedded video) or one the page keeps out of its document cannot be reached: the
  card then only goes to the tab, and the video does not float.
- Protected players and live streams have no skip buttons.
- There is no volume slider: many sites save their own volume. Mute is in the tab menu.
- When there is nothing to float, Alt+V does nothing and says nothing.
- In a very low window the card gives way, so that two tabs stay in sight. Alt+V still works.
- Float works on sites that ask browsers not to offer it.

## How it works
- `crates/fb/src/shell/media.rs` follows the tabs that sound (`WebEvent::Audio`); `media_script.rs` is the one script and
  the reading of its answer. A page is asked only once it has sounded (or by Alt+V), when its sound starts or stops, on a
  new document, and every 2 s while its video floats or while the player plays with no sound. With no sound anywhere
  nothing is asked. A suspended tab is never asked: that would wake it.
- The small window is the engine's own picture in picture. The engine says nothing when it is closed, so a floating
  tab is read every 2 s.
- The card is `NowPlayingCard` in `ui/sidebar.slint`. Nothing is saved.
- Under `--e2e` a video floats only on the hidden test desktop; elsewhere the state's `media.float_wanted` says which
  tab's would have.

## Checked in the engine (2026-12-25, hidden desktop)
- Picture in picture works in WebView2, also when it is started while the tab is behind.
- The video plays on while its tab is behind, and while the tab moves to another window its small window stays.
- Closing the small window or the tab ends it, and no window is left after a quit.
- `IsDocumentPlayingAudio` comes and goes within 0.2 s, and stays on for a tab muted in the tab menu.
- Not checked: real sites (YouTube, Spotify, Netflix), and what the small window's own "back to tab" button does.

## Tests
Unit: `media_script.rs`, `shell/tests/media.rs`, `now_card_test.rs`. e2e: `media-none`, `media-card`, `media-card-light`,
`media-float-dry`, `media-float` (hidden desktop).
