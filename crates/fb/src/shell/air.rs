//! The airspace and the still cover over the page, and the helper's use of the view.

use super::*;

/// The front tab's life with the overlays (spec section 3).
#[derive(Clone, Debug)]
pub(super) struct Airspace {
    pub(super) phase: Phase,
    pub(super) token: u64,
    /// When the still was asked for (for the time-out).
    pub(super) asked: Option<Instant>,
    /// The last still asked for and when, kept after a give-up, so the log can say how late a still came (PR 23).
    pub(super) last_ask: Option<(u64, Instant)>,
    /// The ask is past [`CAPTURE_LATE_MS`] and the log said so.
    pub(super) late: bool,
    /// The last stills' times (see [`Shell::still_times`]).
    pub(super) times: Vec<(u64, Option<usize>)>,
    /// The e2e holds each still back this long ([`Shell::hold_stills`]), and the stills held: when each goes on.
    pub(super) hold: Option<Duration>,
    pub(super) held: Vec<(Instant, String, u64, Option<Vec<u8>>)>,
    /// When the still was given to the window to draw under the view (for its time-out, PR 15).
    pub(super) drawn: Option<Instant>,
    /// The window needs longer than [`COVER_TIMEOUT_MS`] to take this still (it blurs it first,
    /// [`Shell::cover_wait`]).
    pub(super) cover_wait: Option<Duration>,
    pub(super) still: Option<Vec<u8>>,
    /// The panes asked for a still with the last ask (one with no split), and what has come from each.
    pub(super) asked_tabs: Vec<String>,
    pub(super) parts: BTreeMap<String, Option<Vec<u8>>>,
    /// Counts the stills, so the window decodes each once.
    pub(super) still_gen: u64,
}

impl Shell {
    /// Shows or hides the view of the tab `id`, and keeps it in the log of what was shown.
    pub(super) fn set_shown(&mut self, id: &str, on: bool) {
        let on = self.newtab_gate(id, on);
        let (now, was) = ((self.clock)(), self.on_screen(id));
        if on != was
            && let Some(p) = self.pages.get_mut(id)
        {
            if on && let Some(q) = &mut p.quiet {
                q.seen(now);
            }
            p.quiet.take_if(|q| !on && q.over(now, true));
        }
        if on {
            self.win.shown.insert(id.to_string());
            self.fit_zoom(id);
        } else {
            self.win.shown.remove(id);
        }
        self.web.set_visible(id, on);
        self.log_shown(id, on);
    }

    /// Keeps the last [`SHOWN_LOG`] shows and hides of the tabs' views, in order (the e2e reads it: "Get
    /// extensions" never shows another tab on its way to the store's, PR 14).
    pub(super) fn log_shown(&mut self, id: &str, on: bool) {
        if self.shown_log.len() >= SHOWN_LOG {
            self.shown_log.remove(0);
        }
        self.shown_seq += 1;
        self.shown_log.push((self.shown_seq, id.to_string(), on));
    }

    /// The log of shows and hides: (its number in the run, the tab, shown).
    pub fn shown_log(&self) -> &[(u64, String, bool)] {
        &self.shown_log
    }

    /// An overlay is open over the page: the menu, the suggestions, the history page or the bookmark menu. A
    /// tooltip is not one (PR 23): it shows in a small window of its own above the page's view
    /// (`tip_window.rs`), so the page stays live under it.
    pub(super) fn overlay_open(&self) -> bool {
        self.other_overlay_open() || self.win.bubble.is_some()
    }

    /// The overlays open now, by name (the popup log says which one closed a popup).
    pub(super) fn overlay_names(&self) -> Vec<&'static str> {
        [
            (self.win.omni != Omni::Closed, "centered bar"),
            (self.quick_covers(), "quick message bar"),
            (self.pick_covers(), "element pick"),
            (self.suggesting_here(), "suggestions"),
            (self.dialog_here(), "dialog"),
            (self.icon_edited().is_some(), "tile icons"),
            (self.win.bubble.is_some(), "bubble"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    /// The suggestions are open under this window's field.
    fn suggesting_here(&self) -> bool {
        self.lib.suggesting() && self.lib_win == self.win_id
    }

    /// The extensions' dialog, or the question before a close, is open in this window.
    fn dialog_here(&self) -> bool {
        self.win.close_ask || (self.exts.dialog_open() && self.dialog_win == self.win_id)
    }

    /// An overlay other than the added bubble is open.
    fn other_overlay_open(&self) -> bool {
        // The centered bar is a window of its own over the live page (`omni_window.rs`): it covers nothing, and the list
        // it shows is its own, not the toolbar field's. The menus are too (`menu_window.rs`): the page stays live
        // and keeps moving under them.
        self.quick_covers()
            || self.pick_covers()
            || (self.suggesting_here() && self.win.omni == Omni::Closed)
            || self.dialog_here()
            || self.icon_edited().is_some()
    }

    /// A menu opened: a toolbar popup gives way to it (one thing over the page at a time).
    pub(super) fn menu_opens(&mut self) {
        // The added bubble gives way too (it covers the page with its still).
        self.win.bubble = None;
        if self.win.ext_popup.is_some() {
            self.close_ext_popup("a menu opened");
        }
    }

    /// Moves the front tab's view toward what the overlays want (spec section 3).
    pub(super) fn follow_overlay(&mut self, now: Instant) {
        self.follow_air(now);
        self.glance_step();
    }

    fn follow_air(&mut self, now: Instant) {
        // One thing over the page at a time: the card of a tile's icons gives way, and goes with its tile.
        let other = self.dialog_here() || self.quick_covers() || self.pick_covers();
        if other || self.win.omni != Omni::Closed || self.icon_edited().is_none() {
            self.win.icon_edit = None;
        }
        // Another overlay ends the added bubble: the bubble's catch of clicks on the page area must never sit over
        // the extensions page, a menu or the dialog.
        if self.win.bubble.is_some() && self.other_overlay_open() {
            self.win.bubble = None;
        }
        // An overlay acts on the page in front: it takes its place first. A new page not painted yet is waited for
        // a moment, the old one still on show.
        if self.overlay_open() {
            self.win.overlay_held = self.overlay_waits(now);
            if self.win.overlay_held {
                return;
            }
            self.end_hold("overlay");
        }
        if self.win.glance.is_some() {
            self.end_hold("glance");
        }
        let Some(active) = self.active().map(str::to_string) else {
            return;
        };
        // A page tab and the built-in new tab page have no view to cover: the Slint overlays draw over them as
        // they are. In a split, only when no pane has a view.
        if self.web_panes().is_empty()
            && (self.app_page_of(&active).is_some() || self.newtab_covers(&active))
        {
            self.win.air.phase = Phase::Live;
            self.win.air.still = None;
            self.win.air.asked = None;
            self.win.air.drawn = None;
            return;
        }
        // The page under the link popup is covered as under an overlay; the popup's own view is no pane.
        let want = if self.overlay_open() || self.win.glance.is_some() {
            // A popup is a view of its own above the page: it would stay over the Slint overlay.
            // Only an extension's own window stays over the link popup: a click on that popup's page asked for it.
            let stays =
                !self.overlay_open() && self.win.popup_fit.as_ref().is_some_and(|f| f.window);
            if self.win.ext_popup.is_some() && !stays {
                let why = format!("an overlay opened ({})", self.overlay_names().join(", "));
                self.close_ext_popup(&why);
            }
            WebShow::Still
        } else {
            WebShow::Live
        };
        self.win.air.token += 1;
        let (phase, acts) = step(self.win.air.phase, want, self.win.air.token);
        self.win.air.phase = phase;
        self.apply_air(&acts, now);
    }

    /// Every visible web pane is stilled and hidden together, then all come back.
    fn apply_air(&mut self, acts: &[fb_web::url::Act], now: Instant) {
        use fb_web::url::Act;
        for a in acts {
            let panes = self.web_panes();
            match a {
                Act::Show => panes.iter().for_each(|t| self.set_shown(t, true)),
                Act::Hide => panes.iter().for_each(|t| self.set_shown(t, false)),
                Act::Capture(t) => {
                    self.win.air.asked = Some(now);
                    self.win.air.last_ask = Some((*t, now));
                    self.win.air.late = false;
                    self.win.air.parts.clear();
                    for tab in &panes {
                        self.web.capture_still(tab, *t);
                    }
                    self.win.air.asked_tabs = panes;
                }
                Act::DropStill => {
                    self.win.air.still = None;
                    self.win.air.asked = None;
                    self.win.air.drawn = None;
                    self.win.air.parts.clear();
                }
            }
        }
    }

    /// The still arrived (or could not be taken). A picture is decoded in the window first, the view still shown;
    /// the window then covers the page area with it and hides the view ([`Shell::hide_behind_still`]). With none
    /// the view hides now.
    pub(super) fn still_arrived(&mut self, tab: &str, token: u64, png: Option<Vec<u8>>) {
        self.log_still_time(token, png.as_ref().map(Vec::len));
        self.take_still(tab, token, png);
    }

    /// How long the still `token` took (ms since its ask), for the log and the e2e (PR 23): Max's 4K screen gave up
    /// on every still at the old 250 ms time-out, and nothing said how long they took.
    fn log_still_time(&mut self, token: u64, bytes: Option<usize>) {
        let Some((t, at)) = self.win.air.last_ask else {
            return;
        };
        if t != token {
            return;
        }
        let ms = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let b = self.win.bounds;
        match bytes {
            Some(n) if ms >= CAPTURE_LATE_MS => log::info!(
                "the page's still came after {ms} ms ({} x {} px, {} KiB)",
                b.w,
                b.h,
                n / 1024
            ),
            Some(n) => log::debug!("the page's still came after {ms} ms ({} KiB)", n / 1024),
            None => log::info!("the engine gave no still after {ms} ms"),
        }
        if self.win.air.times.len() >= STILL_TIMES_KEPT {
            self.win.air.times.remove(0);
        }
        self.win.air.times.push((ms, bytes));
    }

    /// The token of the last still asked for (None before the first): the e2e checks that a tooltip asks for none.
    pub fn last_still_ask(&self) -> Option<u64> {
        self.win.air.last_ask.map(|a| a.0)
    }

    /// The e2e's late still (PR 23): each still the engine gives is held back `ms` before the shell takes it, as on
    /// a screen where the capture is slow (0: as it comes).
    pub fn hold_stills(&mut self, ms: u64) {
        self.win.air.hold = (ms > 0).then(|| Duration::from_millis(ms));
    }

    /// The held stills whose time came go on (see [`Shell::hold_stills`]). True when one did.
    pub(super) fn release_stills(&mut self, now: Instant) -> bool {
        let (due, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.win.air.held)
            .into_iter()
            .partition(|h| h.0 <= now);
        self.win.air.held = kept;
        let any = !due.is_empty();
        for (_, tab, token, png) in due {
            self.still_arrived(&tab, token, png);
        }
        any
    }

    /// The last stills' times: (ms from the ask, bytes or None when the engine gave none), oldest first.
    pub fn still_times(&self) -> &[(u64, Option<usize>)] {
        &self.win.air.times
    }

    pub(super) fn take_still(&mut self, tab: &str, token: u64, png: Option<Vec<u8>>) {
        if !self.is_visible(tab) {
            return;
        }
        if self.win.air.phase == Phase::Capturing(token) {
            self.win.air.parts.insert(tab.to_string(), png);
        }
        let waiting = self
            .win
            .air
            .asked_tabs
            .iter()
            .any(|t| self.is_visible(t) && !self.win.air.parts.contains_key(t));
        if !waiting {
            self.finish_still(token);
        }
    }

    /// The stills that did not come are given up on: the panes hide with what there is.
    pub(super) fn stills_given_up(&mut self, token: u64) {
        self.finish_still(token);
    }

    /// Every still asked for is in (or given up on): the views go under them.
    fn finish_still(&mut self, token: u64) {
        let png = self.win.air.parts.values().flatten().next().cloned();
        if let Some((phase, acts)) = fb_web::url::captured(self.win.air.phase, token, png.is_some())
        {
            let now = Instant::now();
            self.win.air.phase = phase;
            self.win.air.asked = None;
            self.win.air.drawn = matches!(phase, Phase::Covering(_)).then_some(now);
            self.win.air.cover_wait = None;
            self.win.air.still = png;
            self.win.air.still_gen += 1;
            if phase == Phase::Still {
                self.log_hide("no-picture");
                self.win.uncovered_hide = true;
            }
            self.apply_air(&acts, now);
            self.glance_step();
        }
    }

    /// The stills of a split's panes, each with its box from the page area's corner (empty with no split: the one
    /// still is [`Shell::still`]).
    pub fn still_parts(&self) -> Vec<(PhysRect, &[u8])> {
        if !self.front_in_split() {
            return Vec::new();
        }
        self.panes()
            .into_iter()
            .filter_map(|(id, r)| {
                let png = self.win.air.parts.get(&id)?.as_deref()?;
                let at = PhysRect {
                    x: r.x - self.win.bounds.x,
                    y: r.y - self.win.bounds.y,
                    ..r
                };
                Some((at, png))
            })
            .collect()
    }

    /// The still decoded and waiting under the view, by its token: the window covers the page area with it and
    /// hides the view ([`Shell::hide_behind_still`]).
    pub fn covering(&self) -> Option<u64> {
        match self.win.air.phase {
            Phase::Covering(t) => Some(t),
            _ => None,
        }
    }

    /// The window is still making the still `token`'s picture (a blurred background, `still_blur.rs`): the view waits
    /// up to `wait` from the still's arrival, not [`COVER_TIMEOUT_MS`], before it hides anyway. An older still, or
    /// none in wait, changes nothing.
    pub fn cover_wait(&mut self, token: u64, wait: Duration) {
        if self.win.air.phase == Phase::Covering(token) {
            self.win.air.cover_wait = Some(wait);
        }
    }

    /// The window has the still `token` decoded and (when `covered`) shown in its cover over the page area: the
    /// view is told to hide now, and the window draws the still in its place in the frames that follow. True when
    /// the view hid (an older still, or one after the overlay closed, is ignored).
    pub fn hide_behind_still(&mut self, token: u64, covered: bool) -> bool {
        self.hide_over_still(token, if covered { "covered" } else { "uncovered" })
    }

    pub(super) fn hide_over_still(&mut self, token: u64, how: &'static str) -> bool {
        let Some((phase, acts)) = fb_web::url::painted(self.win.air.phase, token) else {
            return false;
        };
        if self.active().is_none() {
            return false;
        }
        self.win.air.phase = phase;
        self.win.air.drawn = None;
        self.log_hide(how);
        self.apply_air(&acts, Instant::now());
        self.glance_step();
        true
    }

    /// The view hid with no cover and no window pass that draws the page area again (the time-out in
    /// [`Shell::tick`], or no picture) since the last ask: the window draws it again now. Cleared by the ask.
    pub fn take_uncovered_hide(&mut self) -> bool {
        std::mem::take(&mut self.win.uncovered_hide)
    }

    /// Notes when (wall clock, ms) and how the front view hid behind its still, for the e2e (PR 15): "covered"
    /// (the still decoded and its cover shown first), "uncovered" (decoded, but no cover could be shown),
    /// "timeout" (the window did not take the still in time) or "no-picture".
    fn log_hide(&mut self, how: &'static str) {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        if self.hide_log.len() >= HIDE_LOG {
            self.hide_log.remove(0);
        }
        self.hide_log.push((ms, how));
    }

    /// The last hides of the front view behind its still: (wall clock ms, how), see [`Shell::log_hide`].
    pub fn hide_log(&self) -> &[(u64, &'static str)] {
        &self.hide_log
    }

    // ---- the browsing helper (PR 18) ----

    /// Runs the helper's fixed script `js` in the page of the tab `tab`; the answer comes back by `id` (from
    /// [`HELPER_IDS`] up) through [`Shell::take_helper`].
    pub fn helper_script(&mut self, tab: &str, id: u64, js: &str) {
        if is_private(tab) {
            return (self.helper_done).push(HelperDone::Script(id, Err(PRIVATE_PAGE.into())));
        }
        self.web.run_quiet_script(tab, id, js);
    }

    /// Asks for a picture of the page of the tab `tab`; it comes back by `token` (from [`HELPER_IDS`] up). The
    /// view and the still's phases are not touched.
    pub fn helper_still(&mut self, tab: &str, token: u64) {
        if is_private(tab) {
            return self.helper_done.push(HelperDone::Still(token, None));
        }
        self.web.capture_still(tab, token);
    }

    /// Calls a DevTools Protocol method of the page of the tab `tab` for the helper's actions (PR 24); the answer comes
    /// back by `id` (from [`HELPER_IDS`] up) through [`Shell::take_helper`].
    pub fn helper_cdp(&mut self, tab: &str, id: u64, method: &str, params: &str) {
        if is_private(tab) {
            return (self.helper_done).push(HelperDone::Cdp(id, Err(PRIVATE_PAGE.into())));
        }
        self.web.cdp(tab, id, method, params);
    }

    /// Calls a DevTools Protocol method of the front tab's page for the quick bar's page colour (`quick_tone.rs`); the
    /// answer comes back by `id` (from [`TONE_IDS`] up) through [`Shell::take_tone`]. The tab asked, or None with no
    /// tab.
    pub fn tone_cdp(&mut self, id: u64, method: &str, params: &str) -> Option<String> {
        let tab = self.active()?.to_string();
        self.web.cdp(&tab, id, method, params);
        Some(tab)
    }

    /// The quick bar's page colour answers that came since the last call.
    pub fn take_tone(&mut self) -> Vec<(u64, Result<String, String>)> {
        std::mem::take(&mut self.tone_done)
    }

    /// The helper's answers that came since the last call.
    pub fn take_helper(&mut self) -> Vec<HelperDone> {
        std::mem::take(&mut self.helper_done)
    }

    /// Sends the tab in front to `url` (an address the caller checked). False with no tab.
    pub fn helper_navigate(&mut self, url: &str) -> bool {
        let Some(id) = self.active().map(str::to_string) else {
            return false;
        };
        self.go_to(&id, url);
        true
    }
}
