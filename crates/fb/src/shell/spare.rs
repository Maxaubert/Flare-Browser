//! A new tab page made ahead of its tab, one per window, as Firefox does (`NewTabPagePreloading`): a hidden view that
//! has loaded our own page. Ctrl+T gives it a tab instead of making a view, and another is made once things are quiet.
//!
//! It is in no tab list, so it is not counted, saved or listed for the AI helper. It is a view the engine knows, so an
//! extension's `chrome.tabs` can still see it. It is hidden, so it paints nothing and its wallpaper stands still; it
//! is muted and nothing it asks for is granted. Shown for the first time it has nothing painted: the old page stays
//! up until the spare says it has (`hold.rs`, `ntp/app.js`).
//!
//! Only our own page is made ahead. The person's own new tab address is not: a hidden site would be visited, and
//! could play, download or open windows, for a tab nobody opened.
//!
//! With that address the spare is a blank view that was never sent anywhere, in the front window only. Ctrl+T sends it
//! to the address, so a new tab does not wait for its view to be made (about 50 ms).

use super::*;

/// How long after a new tab (or the start) the spare is made (ms): not while tabs are being opened.
pub(super) const SPARE_DELAY_MS: u64 = 1_000;

/// The longest a spare is kept before a fresh one takes its place (ms): what a widget drew once (a date) ages.
/// Each fresh one loads the widgets again, so not often. What a widget reads again as it shows is fresh anyway.
pub(super) const SPARE_MAX_MS: u64 = 60 * 60_000;

/// How long a loaded spare is shown below the window before it is hidden (ms). The engine tells a view made hidden
/// that it is visible; only a show and a hide make its page stand still, and it has then painted once too.
pub(super) const WARM_MS: u64 = 300;

/// The longest the old page stays up for a taken spare that does not say it painted (ms).
pub(super) const SHOW_MS: u64 = 400;

/// How far to the right of its place a warming spare sits: past any window, and apart from a waiting tab's place
/// below it (`hold.rs`), so the e2e can tell them apart.
const PARK_X: i32 = 20_000;

/// After what a spare has drawn went out of date, how long before another is made (ms): longer than the pause
/// between two saves of a widget someone is typing in.
pub(super) const STALE_MS: u64 = 3_000;

/// A widget may save on a timer. Each spare that goes out of date within [`STALE_CALM_MS`] of the one before doubles
/// the wait, up to this: a view is then made and thrown away once in five minutes at most.
const STALE_MAX_MS: u64 = 5 * 60_000;

/// So long without a spare going out of date, and the wait is [`STALE_MS`] again (ms).
const STALE_CALM_MS: u64 = 15 * 60_000;

/// A front page that goes on loading this long past the delay does not hold the spare back (ms).
const BUSY_MS: u64 = 10_000;

#[derive(Debug)]
pub(crate) struct Spare {
    /// The id its view has, and its tab gets.
    pub(super) tab: String,
    since: Instant,
    warm: Warm,
    /// A view sent nowhere, for the person's own address; else it has our own page.
    blank: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Warm {
    /// Its page has not said it is ready (a blank one: the engine has not made the view).
    Loading,
    /// Shown below the window since then, to paint.
    Showing(Instant),
    /// Hidden, its page standing still: ready for its tab.
    Done,
}

impl Shell {
    /// Whether a blank view is made ahead for the person's own new tab address: always, but for a test's
    /// `--e2e-no-view-ahead`.
    pub fn with_blank_ahead(mut self, on: bool) -> Self {
        self.blank_ahead = on;
        self
    }

    /// The selected window's spare: its id, and whether it is ready for its tab (loaded, painted and hidden).
    pub fn spare(&self) -> Option<(&str, bool)> {
        self.win
            .spare
            .as_ref()
            .map(|s| (s.tab.as_str(), s.warm == Warm::Done))
    }

    /// `id` is a window's spare.
    pub(super) fn is_spare(&self, id: &str) -> bool {
        let is = |w: &WinState| w.spare.as_ref().is_some_and(|s| s.tab == id);
        is(&self.win) || self.parked.values().any(is)
    }

    /// What a spare asks for is refused: no tab is there to ask the person in. True: the event goes no further.
    pub(super) fn spare_refuses(&mut self, e: &WebEvent) -> bool {
        match e {
            WebEvent::Permission { tab, id, .. } if self.is_spare(tab) => {
                self.web.answer_permission(*id, false);
            }
            WebEvent::Download { tab, id, .. } if self.is_spare(tab) => {
                self.web.answer_download(*id, None);
            }
            WebEvent::NewTab { tab, .. } if self.is_spare(tab) => {}
            WebEvent::Glance { tab, .. } if self.is_spare(tab) => {}
            _ => return false,
        }
        true
    }

    /// The next spare of the selected window is not made before a quiet moment from `now`.
    pub(super) fn spare_later(&mut self, now: Instant) {
        self.win.spare_after = Some(now + Duration::from_millis(SPARE_DELAY_MS));
    }

    /// The selected window's spare goes, if it has one.
    pub(crate) fn drop_spare(&mut self) {
        let Some(s) = self.win.spare.take() else {
            return;
        };
        self.web.close(&s.tab);
        self.pages.remove(&s.tab);
        self.placed.remove(&s.tab);
        // Its page's bookkeeping goes at the next `ntp_prune`.
    }

    /// What a widget keeps changed (notes typed in another tab, a to-do, a reset): a spare drew it before, would
    /// show the old text and could save it over the new one. Every window's goes; `by`, if it is a spare itself,
    /// changes nothing (its own page's saves as it loads). A blank one drew nothing and stays.
    pub(crate) fn spares_stale(&mut self, by: Option<&str>, now: Instant) {
        if by.is_some_and(|t| self.is_spare(t)) {
            return;
        }
        let back = self.win_id;
        // The last wait, if it still counts: not after a calm time.
        let last = self
            .spare_stale
            .filter(|(at, _)| {
                now.saturating_duration_since(*at) < Duration::from_millis(STALE_CALM_MS)
            })
            .map(|(_, wait)| wait);
        let drew = |w: &WinState| w.spare.as_ref().is_some_and(|s| !s.blank);
        let wait = if drew(&self.win) || self.parked.values().any(drew) {
            let wait = last.map_or(STALE_MS, |w| (w * 2).min(STALE_MAX_MS));
            self.spare_stale = Some((now, wait));
            wait
        } else {
            last.unwrap_or(STALE_MS)
        };
        let after = Some(now + Duration::from_millis(wait));
        for id in self.windows() {
            if self.select(id) && self.win.spare.as_ref().is_none_or(|s| !s.blank) {
                self.drop_spare();
                self.win.spare_after = after;
            }
        }
        self.select(back);
    }

    /// New tabs open our own web page, so one is worth having ahead.
    fn spare_wanted(&self) -> bool {
        !self.win.private
            && self.web_ntp_active()
            && self.start_page.url().is_none()
            && self.ext.is_none()
    }

    /// New tabs open the person's own address, and the selected window is the one a blank view is worth having in.
    fn blank_wanted(&self) -> bool {
        self.blank_ahead
            && !self.win.private
            && self.front == self.win_id
            && self.start_page.url().is_some()
            && self.ext.is_none()
    }

    /// Things are quiet enough to make a view nobody waits for.
    fn spare_may_start(&self, now: Instant, after: Instant) -> bool {
        // Not before the start is over, nor in a window behind, nor while a new or closed tab waits.
        self.front == self.win_id
            && self.hold_tab.is_none()
            && self.settle_at.is_none()
            // The first view of the run is a web tab's, which waits for the saved extensions (`first_address`).
            && !self.exts.must_hold()
            && self.win.hold.is_none()
            && self.win.closing.is_empty()
            && self.win.glance.is_none()
            // A view made now could take the keys from a toolbar popup, and close it.
            && self.win.ext_popup.is_none()
            && self.win.bounds.w > 0
            && self.win.bounds.h > 0
            && self.active().is_some_and(|a| {
                self.app_page_of(a).is_some()
                    || self.pages.get(a).is_some_and(|p| {
                        p.ready
                            && (!(p.loading || self.ntp_waiting(a))
                                || now.saturating_duration_since(after)
                                    >= Duration::from_millis(BUSY_MS))
                    })
            })
    }

    /// The spare's keeping in the selected window: a broken, old or unwanted one goes, its box follows the page
    /// area's (so its layout is done before it shows), and a missing one is made. True when a view came or went.
    pub(super) fn spare_tick(&mut self, now: Instant) -> bool {
        // A taken spare that says nothing is shown as it is: it was ready and has painted once. Owed nothing more,
        // it never counts as a late page.
        if let Some((tab, at)) = self.win.taken.clone()
            && now.saturating_duration_since(at) >= Duration::from_millis(SHOW_MS)
        {
            self.win.taken = None;
            if self.ntp_loaded.remove(&tab).is_some() {
                self.ntp_said.insert(tab.clone());
            }
            if self.is_held(&tab) {
                self.place_held("late", now);
            }
        }
        if let Some(s) = &self.win.spare {
            let (tab, since, blank) = (s.tab.clone(), s.since, s.blank);
            let failed = self.ntp_fallback.contains(&tab)
                || self.pages.get(&tab).is_none_or(|p| p.failed.is_some());
            // Nothing in a blank one ages.
            let old = !blank
                && now.saturating_duration_since(since) >= Duration::from_millis(SPARE_MAX_MS);
            let wanted = if blank {
                self.blank_wanted()
            } else {
                self.spare_wanted()
            };
            if failed || old || !wanted {
                if failed {
                    // Never a loop of views that fail: none for a while.
                    log::info!("the new tab page made ahead failed: none for a while");
                    self.spare_off = Some(now + Duration::from_millis(ntp::NTP_RETRY_MS));
                }
                self.drop_spare();
                self.spare_later(now);
                return true;
            }
            return self.warm_spare(&tab, now);
        }
        if !(self.spare_wanted() || self.blank_wanted())
            || self.spare_off.is_some_and(|until| now < until)
        {
            return false;
        }
        let Some(after) = self.win.spare_after else {
            self.spare_later(now);
            return false;
        };
        if now < after || !self.spare_may_start(now, after) {
            return false;
        }
        self.make_spare(now);
        true
    }

    /// The next step of the spare's first paint, and its box kept at the page area's.
    fn warm_spare(&mut self, tab: &str, now: Instant) -> bool {
        let area = self.win.bounds;
        let said = self.ntp_said.contains(tab);
        let made = self.pages.get(tab).is_some_and(|p| p.ready);
        let Some(s) = self.win.spare.as_mut() else {
            return false;
        };
        let next = match s.warm {
            // It has no page to paint.
            Warm::Loading if s.blank && made => Warm::Done,
            Warm::Loading if said => Warm::Showing(now),
            Warm::Showing(at)
                if now.saturating_duration_since(at) >= Duration::from_millis(WARM_MS) =>
            {
                Warm::Done
            }
            w => w,
        };
        let changed = next != s.warm;
        s.warm = next;
        if area.w <= 0 || area.h <= 0 {
            return changed;
        }
        let at = match next {
            Warm::Showing(_) => PhysRect {
                x: area.x + PARK_X,
                ..area
            },
            Warm::Loading | Warm::Done => area,
        };
        if changed && next == Warm::Done {
            self.web.set_visible(tab, false);
        }
        if self.placed.get(tab) != Some(&at) {
            self.placed.insert(tab.to_string(), at);
            self.web.set_bounds(tab, at);
        }
        if changed && matches!(next, Warm::Showing(_)) {
            self.web.set_visible(tab, true);
        }
        changed
    }

    fn make_spare(&mut self, now: Instant) {
        let blank = self.blank_wanted();
        let id = self.win.tabs.reserve_id();
        // No address: the engine makes the view and sends it nowhere.
        let page = if blank {
            PageState::default()
        } else {
            PageState {
                url: START_PAGE.to_string(),
                loading: true,
                ..PageState::default()
            }
        };
        self.pages.insert(id.clone(), page);
        let area = self.win.bounds;
        self.placed.insert(id.clone(), area);
        let first = if blank {
            ""
        } else {
            self.ntp_first(&id, START_PAGE)
        };
        self.open_page_view(&id, first, area, false);
        self.web.set_muted(&id, true);
        self.web.set_background(&id, true);
        self.win.spare = Some(Spare {
            tab: id,
            since: now,
            warm: Warm::Loading,
            blank,
        });
    }

    /// The spare becomes a tab at `place`, in front. Err: there is none to use (why, for the log), and the tab is made
    /// as any other.
    pub(super) fn adopt_spare(&mut self, place: &Place) -> Result<String, &'static str> {
        let Some(spare) = self.win.spare.as_ref() else {
            return Err("made_ahead=none");
        };
        // While it paints below the window its page is visible already, and would say nothing when its tab shows it.
        if matches!(spare.warm, Warm::Showing(_)) {
            return Err("made_ahead=painting");
        }
        let tab = spare.tab.clone();
        let usable = !spare.blank
            && self.web_ntp_active()
            && !self.ntp_fallback.contains(&tab)
            && self.pages.get(&tab).is_some_and(|p| p.failed.is_none());
        if !usable {
            return Err("made_ahead=unusable");
        }
        self.win.spare = None;
        let now = Instant::now();
        self.spare_later(now);
        let before = self.active().map(str::to_string);
        let id = self.win.tabs.open_as(tab, place, true);
        diag::begin(diag::Kind::NewTab, &id);
        // Ready but never shown: nothing is painted yet, and it says so again when it has.
        if self.ntp_said.remove(&id) {
            self.ntp_loaded.insert(id.clone(), now);
            self.win.taken = Some((id.clone(), now));
        }
        let area = self.pane_of(&id).unwrap_or(self.win.bounds);
        self.placed.insert(id.clone(), area);
        self.web.set_bounds(&id, area);
        self.web.set_muted(&id, false);
        self.front_changed(before.as_deref());
        // A new tab appears as it is: no switch effect.
        self.win.switch = None;
        // The most visited sites may have changed since it asked.
        self.lib.ask_tiles();
        diag::part(&id, "handler", now.elapsed());
        Ok(id)
    }

    /// The blank view made ahead becomes a tab at `place`, in front, and is sent to the person's address `url` now.
    /// None: there is none that is ready, and the tab is made as any other.
    pub(super) fn adopt_blank(&mut self, place: &Place, url: &str) -> Option<String> {
        let usable = |s: &Spare| {
            s.blank
                && s.warm == Warm::Done
                && (self.pages.get(&s.tab)).is_some_and(|p| p.ready && p.failed.is_none())
        };
        if !self.win.spare.as_ref().is_some_and(usable) {
            return None;
        }
        let tab = self.win.spare.take()?.tab;
        let now = Instant::now();
        self.spare_later(now);
        let before = self.active().map(str::to_string);
        let id = self.win.tabs.open_as(tab, place, true);
        diag::begin(diag::Kind::NewTab, &id);
        diag::waits(&id);
        // As `make_view` has it for a new tab at this address, but its view is there.
        let mut page = PageState {
            ready: true,
            ..PageState::new_start(url)
        };
        page.own.send(url);
        self.pages.insert(id.clone(), page);
        self.web.set_muted(&id, false);
        // Not `go_to`: that is the person sending the tab somewhere.
        self.web.navigate(&id, url);
        self.front_changed(before.as_deref());
        // A new tab appears as it is: no switch effect.
        self.win.switch = None;
        diag::part(&id, "handler", now.elapsed());
        Some(id)
    }
}
