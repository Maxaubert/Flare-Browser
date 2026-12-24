//! A new tab page that is not painted yet never takes the screen.
//!
//! The page's view is a child window. With the old view hidden and the new one not painted, the window showed its own
//! surface there: empty, black, or whatever Slint last drew under the views (an old still with the address list). So
//! the old view stays up, and the new one is shown below the window's edge, where the engine paints it unseen, until
//! the page says it is ready; then it takes its place, over the old one, which hides a moment later (a view moved in
//! needs a frame or two before it shows at its new place).
//!
//! A close of the tab in front is the same: its view stays on the screen until the next one is painted and in place,
//! and only then is it closed. A view shown again needs a moment before it has something to show, too. A closed page
//! is muted while it waits, and it never waits longer than [`CLOSE_MS`] for
//! each of the two (a page that let the first run out is not asked to wait for again). When the next tab slept, its
//! view is only made then and its page loads: the closed one waits for its first paint, [`WAKE_MS`] at most.
//!
//! "Has it painted" is asked of the page, not guessed by a time: it answers after two animation frames
//! ([`PAINTED`]), once while it waits unseen and once in its place. On a busy PC a fixed wait ran out first, and the
//! window was empty for a frame when the closed page went (issue 134). A page that shows in its place already never
//! goes away to wait ([`Shell::under_hold`]). The closed page hides first and its view is closed after that
//! ([`LEAVE_MS`]).

use super::*;

/// The longest the old page stays up for a new one that does not say it is ready (ms): then the new one is shown as
/// it is, its own ground.
pub(super) const HOLD_MS: u64 = 4_000;

/// How long the old page stays under the one that took its place (ms).
pub(super) const SWAP_MS: u64 = 150;

/// The shortest a view shown again waits unseen for its picture, after a close (ms).
pub(super) const PAINT_MS: u64 = 100;

/// The longest an overlay (suggestions typed right after Ctrl+T) waits for the new page before it covers the page
/// area (ms). Sooner, its still would be taken of a page with nothing painted.
pub(super) const OVERLAY_MS: u64 = 700;

/// The longest a closed tab's page stays on the screen (ms).
pub(super) const CLOSE_MS: u64 = 2_000;

/// The same when the next tab slept (ms): its page comes from the network, and the closed one is not to stay up for
/// all of a slow load. A first guess, not measured.
const WAKE_MS: u64 = 700;

/// How long a closed tab's view stays hidden before it is closed (ms). Closed while it still showed, the window was
/// black for a frame 20 ms later on a busy PC, though the next page was in place (issue 134: 9 of 16 runs, 0 of 16 so).
pub(super) const LEAVE_MS: u64 = 400;

/// Answers once the page has made two frames: the first is on its way to the screen by then. The engine takes calls in
/// order, so the frames come after the show or the move asked for just before.
const PAINTED: &str = r#"{"expression":"new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(1))))","awaitPromise":true,"returnByValue":true,"silent":true}"#;

/// As [`PAINTED`], once the page has drawn its first text or picture: a new tab at the person's own address shows then,
/// not when all of it has loaded. The blank page before it never answers; its call fails when the address comes.
const FIRST_PAINT: &str = r#"{"expression":"new Promise(r=>{const go=()=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(1)));const seen=l=>l.some(e=>e.name==='first-contentful-paint');if(seen(performance.getEntriesByType('paint')))go();else new PerformanceObserver((l,o)=>{if(seen(l.getEntries())){o.disconnect();go()}}).observe({type:'paint',buffered:true})})","awaitPromise":true,"returnByValue":true,"silent":true}"#;

/// How far below its place a view waits: below any window.
const PARK_Y: i32 = 20_000;

/// The new front tab whose view waits below the window.
#[derive(Debug)]
pub(super) struct Hold {
    pub(super) tab: String,
    since: Instant,
    /// Since when it is in its place, the old one still under it.
    placed: Option<Instant>,
    /// The number of the last [`PAINTED`] asked of it, and whether it was answered.
    asked: u64,
    painted: bool,
    /// It was hidden until now, and takes its place only once it has painted ([`Shell::can_wait_unseen`]).
    unpainted: bool,
    /// It slept until now ([`Shell::can_hold_woken`]).
    woken: bool,
    /// The question was for the page's first paint ([`FIRST_PAINT`]), and it could not be answered: the page went to
    /// another address meanwhile, or its view is not there yet. It is asked again at the next look.
    first: bool,
    again: bool,
    /// The views on the screen when it began to wait.
    under: Vec<String>,
}

impl Shell {
    /// The tab `id`'s view waits below the window.
    pub(super) fn is_held(&self, id: &str) -> bool {
        self.win
            .hold
            .as_ref()
            .is_some_and(|h| h.tab == id && h.placed.is_none())
    }

    /// The new view still waits unseen and is young enough for an overlay to wait with it.
    pub(super) fn overlay_waits(&self, now: Instant) -> bool {
        self.win.hold.as_ref().is_some_and(|h| {
            h.placed.is_none()
                && now.saturating_duration_since(h.since) < Duration::from_millis(OVERLAY_MS)
        })
    }

    /// Another tab comes to the front than the one waiting: that one hides. The old views stay as they are, for the
    /// front change to keep or hide. The answer is the tab that waited.
    pub(super) fn drop_hold(&mut self) -> Option<String> {
        let h = self.win.hold.take()?;
        // In its place already: it is left like any tab.
        if h.placed.is_some() {
            return None;
        }
        if self.has_view(&h.tab) {
            self.set_shown(&h.tab, false);
            self.web.set_background(&h.tab, true);
            let area = self.pane_of(&h.tab).unwrap_or(self.win.bounds);
            self.placed.insert(h.tab.clone(), area);
            self.web.set_bounds(&h.tab, area);
        }
        Some(h.tab)
    }

    /// The new front tab `id` can wait below the window: its new tab page is not ready, and another view is up to be
    /// looked at meanwhile.
    pub(super) fn can_hold(&self, id: &str) -> bool {
        self.has_view(id)
            && self.app_page_of(id).is_none()
            && !self.newtab_covers(id)
            && !self.front_in_split()
            && !self.overlay_open()
            && (!self.win.closing.is_empty()
                || ((self.ntp_waiting(id) || self.start_waiting(id, Instant::now()))
                    && self.win.shown.iter().any(|v| v != id && self.has_view(v))))
    }

    /// A closed tab's view is on the screen and the new front tab `id` sleeps: that view stays while the one of `id`,
    /// made next, waits below the window.
    pub(super) fn can_hold_woken(&self, id: &str) -> bool {
        self.asleep.contains(id)
            && self.pages.contains_key(id)
            && !self.win.closing.is_empty()
            && self.app_page_of(id).is_none()
            && !self.newtab_covers(id)
            && !self.front_in_split()
            && !self.overlay_open()
    }

    /// A new tab that was never seen is left again, for `id`, whose own view is hidden: it has nothing to show yet, so
    /// what is on the screen stays until it has (issue 134).
    pub(super) fn can_wait_unseen(&self, id: &str) -> bool {
        self.has_view(id)
            && self.app_page_of(id).is_none()
            && !self.newtab_covers(id)
            && !self.front_in_split()
            && !self.overlay_open()
            && !self.win.shown.contains(id)
            && self.win.shown.iter().any(|v| self.has_view(v))
    }

    /// The view of `id` is on the screen under the one that waits or comes in (that one is closed before it is done).
    /// It has its picture, and it is all there is to see: moved away to wait, it left the window empty.
    pub(super) fn under_hold(&self, id: &str) -> bool {
        self.win
            .hold
            .as_ref()
            .is_some_and(|h| h.under.iter().any(|u| u == id))
            && self.win.shown.contains(id)
    }

    /// The views of closed tabs that stayed on the screen hide, and are closed [`LEAVE_MS`] later.
    pub(super) fn close_lingering(&mut self) {
        for id in std::mem::take(&mut self.win.closing) {
            log::debug!(target: diag::TARGET, "a closed tab's view hides tab={id}");
            self.web.set_visible(&id, false);
            self.win.leaving.push((id, Instant::now()));
        }
    }

    /// The hidden views of closed tabs whose time is over are closed.
    pub(super) fn close_left(&mut self, now: Instant) {
        // In the order they were hidden.
        while let Some((_, at)) = self.win.leaving.first()
            && now.saturating_duration_since(*at) >= Duration::from_millis(LEAVE_MS)
        {
            let (id, _) = self.win.leaving.remove(0);
            log::debug!(target: diag::TARGET, "a closed tab's view goes tab={id}");
            self.web.close(&id);
        }
    }

    /// The window goes: the views of its closed tabs are closed now.
    pub(super) fn close_left_now(&mut self) {
        self.close_lingering();
        for (id, _) in std::mem::take(&mut self.win.leaving) {
            self.web.close(&id);
        }
    }

    /// The view of `id` goes below the window, shown there so the page paints; `woken`: it slept until now.
    pub(super) fn start_hold(&mut self, id: &str, unpainted: bool, woken: bool) {
        let area = self.pane_of(id).unwrap_or(self.win.bounds);
        let parked = PhysRect {
            y: area.y + PARK_Y,
            ..area
        };
        self.placed.insert(id.to_string(), parked);
        self.web.set_bounds(id, parked);
        self.web.set_background(id, false);
        if !self.win.shown.contains(id) {
            self.set_shown(id, true);
        }
        log::debug!(target: diag::TARGET, "new tab waits unseen tab={id}");
        let under = (self.win.shown.iter())
            .filter(|v| *v != id)
            .cloned()
            .collect();
        self.win.hold = Some(Hold {
            tab: id.to_string(),
            since: Instant::now(),
            placed: None,
            asked: 0,
            painted: false,
            unpainted,
            woken,
            first: false,
            again: false,
            under,
        });
        // A view that is still being made cannot answer yet, which is not "painted" (a page that failed never will).
        let first = (self.pages.get(id)).is_some_and(|p| {
            (p.start_load && p.start_done.is_none()) || (!p.ready && p.failed.is_none())
        });
        self.ask_painted(first);
    }

    /// Asks the waiting view to say when it has painted, from now on; `first`: when it has anything to show at all.
    fn ask_painted(&mut self, first: bool) {
        let Some(h) = self.win.hold.as_mut() else {
            return;
        };
        self.own_seq += 1;
        h.asked = self.own_seq;
        h.painted = false;
        h.first = first;
        h.again = false;
        let js = if first { FIRST_PAINT } else { PAINTED };
        self.web.cdp(&h.tab, h.asked, "Runtime.evaluate", js);
    }

    /// The waiting tab's address came: its document is there now, so it is asked for its first paint at once, not at
    /// the next look. The answer to the question before counts no more.
    pub(super) fn address_came(&mut self, id: &str) {
        let waits = (self.win.hold.as_ref())
            .is_some_and(|h| h.tab == id && h.placed.is_none() && h.first && !h.painted);
        if waits {
            self.ask_painted(true);
        }
    }

    /// The load of the waiting tab ended: a page that drew no text and no picture until now is not waited for
    /// longer.
    pub(super) fn start_loaded(&mut self, id: &str) {
        let waits = (self.win.hold.as_ref())
            .is_some_and(|h| h.tab == id && h.placed.is_none() && h.first && !h.painted);
        if waits {
            self.ask_painted(false);
        }
    }

    /// The new tab at the person's address `id` waits below the window and has said that it painted.
    pub(super) fn start_painted(&self, id: &str) -> bool {
        (self.win.hold.as_ref()).is_some_and(|h| h.tab == id && h.painted)
    }

    /// The answer to the [`PAINTED`] numbered `id`, in whichever window asked. A page that cannot answer (it failed,
    /// or went to another address meanwhile) is not waited for, but for its first paint it is asked again.
    pub(super) fn painted(&mut self, id: u64, ok: bool) {
        let holds = std::iter::once(&mut self.win).chain(self.parked.values_mut());
        for h in holds.filter_map(|w| w.hold.as_mut()) {
            if h.asked == id {
                h.again = h.first && !ok;
                h.painted = !h.again;
                log::debug!(
                    target: diag::TARGET,
                    "new tab painted tab={} in_place={} ok={ok}",
                    h.tab,
                    h.placed.is_some()
                );
            }
        }
        // A new tab at the person's address shows at once, not at the next look.
        let shows = (self.win.hold.as_ref()).is_some_and(|h| {
            h.asked == id
                && h.painted
                && h.placed.is_none()
                && self.pages.get(&h.tab).is_some_and(|p| p.start_load)
        });
        if shows {
            self.hold_step(Instant::now());
        }
    }

    /// The waiting view takes its place, over the old ones: they hide in [`SWAP_MS`] ([`Shell::hold_step`]).
    pub(super) fn place_held(&mut self, why: &str, now: Instant) {
        let Some(mut h) = self.win.hold.take() else {
            return;
        };
        if h.placed.is_none() && self.has_view(&h.tab) {
            let area = self.pane_of(&h.tab).unwrap_or(self.win.bounds);
            self.placed.insert(h.tab.clone(), area);
            self.web.set_bounds(&h.tab, area);
            h.placed = Some(now);
            log::info!(
                target: diag::TARGET,
                "new tab shown ({why}) tab={} after_ms={}",
                h.tab,
                now.saturating_duration_since(h.since).as_millis()
            );
            self.win.hold = Some(h);
            self.ask_painted(false);
            return;
        }
        self.win.hold = Some(h);
    }

    /// The waiting view takes its place and the old ones hide, at once.
    pub(super) fn end_hold(&mut self, why: &str) {
        if self.win.hold.is_none() {
            return;
        }
        self.place_held(why, Instant::now());
        self.win.hold = None;
        self.sync_panes();
        self.close_lingering();
    }

    /// The waiting view is shown once its page is ready, is no longer the new tab page, or took too long; the old
    /// ones hide after it.
    pub(super) fn hold_step(&mut self, now: Instant) -> bool {
        let Some(h) = &self.win.hold else {
            return false;
        };
        if let Some(at) = h.placed {
            let up = now.saturating_duration_since(at);
            if up < Duration::from_millis(SWAP_MS)
                || (!h.painted && up < Duration::from_millis(CLOSE_MS))
            {
                return false;
            }
            self.end_hold("swapped");
            return true;
        }
        if h.again && self.has_view(&h.tab) {
            self.ask_painted(true);
        }
        let Some(h) = &self.win.hold else {
            return false;
        };
        if !self.has_view(&h.tab) {
            self.end_hold("gone");
        } else if !self.ntp_waiting(&h.tab)
            && !self.start_waiting(&h.tab, now)
            && ((self.win.closing.is_empty() && !h.unpainted)
                || (h.painted
                    && now.saturating_duration_since(h.since) >= Duration::from_millis(PAINT_MS)))
        {
            let first = h.first && h.painted;
            self.place_held(if first { "first paint" } else { "ready" }, now);
        } else if now.saturating_duration_since(h.since)
            >= Duration::from_millis(if self.win.closing.is_empty() && !h.unpainted {
                HOLD_MS
            } else if h.woken {
                WAKE_MS
            } else {
                CLOSE_MS
            })
        {
            self.place_held("late", now);
            // It had its time: no second wait for its answer.
            if let Some(h) = self.win.hold.as_mut() {
                h.painted = true;
            }
        } else {
            return false;
        }
        true
    }
}
