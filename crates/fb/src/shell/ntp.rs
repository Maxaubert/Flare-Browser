//! The new tab page.

use super::*;

/// How long the page may take after its load to say it is ready, and in all to load, before the Slint page stands in
/// for that one tab. Generous: a busy PC is slow, not broken. A late answer brings the web page back.
pub(super) const NTP_READY_MS: u64 = 15_000;

pub(super) const NTP_LOAD_MS: u64 = 30_000;

/// Loads in a row that must fail before every tab gets the Slint page, and how long until the web page is tried again.
const NTP_FAILS: u32 = 2;

pub(super) const NTP_RETRY_MS: u64 = 5 * 60_000;

impl Shell {
    /// The tab `id` has a view (it is open and not asleep).
    /// The new tab page is the web page (and it has not failed): Settings shows its own rows then.
    pub fn web_ntp_active(&self) -> bool {
        self.web_ntp_on()
    }

    /// The new tab page is the web page (and it is not down).
    fn web_ntp_on(&self) -> bool {
        self.web_ntp && self.ntp_down.is_none()
    }

    /// The tab `id` gets the web page: it is in use and the Slint page does not stand in for this tab.
    fn web_ntp_for(&self, id: &str) -> bool {
        self.web_ntp_on() && !self.ntp_fallback.contains(id) && !is_private(id)
    }

    /// What is kept of the page in the tab `id` goes (its view closed: nothing is owed any more).
    fn ntp_forget(&mut self, id: &str) {
        self.ntp_on.remove(id);
        self.ntp_nav.remove(id);
        self.ntp_loaded.remove(id);
        self.ntp_said.remove(id);
        self.ntp_fallback.remove(id);
    }

    /// Tabs closed or put to sleep before the page answered must not time out: their entries go.
    fn ntp_prune(&mut self) {
        let gone: Vec<String> = (self.ntp_on.keys())
            .chain(self.ntp_nav.keys())
            .chain(self.ntp_loaded.keys())
            .chain(&self.ntp_said)
            .chain(&self.ntp_fallback)
            .filter(|t| !self.has_view(t))
            .cloned()
            .collect();
        for tab in gone {
            self.ntp_forget(&tab);
        }
    }

    /// A blank tab shows the new tab page when it is not held for the start's extensions and no page opened it.
    fn ntp_eligible(&self, id: &str) -> bool {
        self.hold_tab.as_deref() != Some(id)
            && !is_private(id)
            && !self.opening_by_page
            && !self.page_opened.contains(id)
            && self.app_page_of(id).is_none()
    }

    /// The address a view is first opened at: the page itself for a blank tab that shows the new tab page.
    pub(super) fn ntp_first<'a>(&mut self, id: &str, first: &'a str) -> &'a str {
        if self.web_ntp_for(id) && first.eq_ignore_ascii_case(START_PAGE) && self.ntp_eligible(id) {
            self.ntp_nav.insert(id.to_string(), Instant::now());
            return crate::ntp_page::URL;
        }
        first
    }

    /// Renames the engine's events for the new tab page's address to the blank page (the rest of the shell knows
    /// one blank page, as before), and keeps which tabs are on the page now.
    pub(super) fn alias_ntp(&mut self, e: WebEvent) -> WebEvent {
        use crate::ntp_page::is_page;
        if !self.web_ntp {
            return e;
        }
        match e {
            WebEvent::Loading { tab, url, nav } if is_page(&url) => {
                // A new document is coming: it has to say ready itself.
                self.ntp_said.remove(&tab);
                WebEvent::Loading {
                    tab,
                    url: START_PAGE.into(),
                    nav,
                }
            }
            WebEvent::Gone { tab, why } => {
                // Nothing is owed by a dead page. It stays noted as on the page: a dead view is not sent anywhere.
                self.ntp_nav.remove(&tab);
                self.ntp_loaded.remove(&tab);
                self.ntp_said.remove(&tab);
                WebEvent::Gone { tab, why }
            }
            WebEvent::Url { tab, url } => {
                if is_page(&url) {
                    // A new document: the bridge's context of an old one is not used.
                    self.ntp_on.insert(tab.clone(), None);
                    WebEvent::Url {
                        tab,
                        url: START_PAGE.into(),
                    }
                } else {
                    self.ntp_on.remove(&tab);
                    self.ntp_nav.remove(&tab);
                    self.ntp_loaded.remove(&tab);
                    self.ntp_said.remove(&tab);
                    // The blank page is where a tab the Slint page stands in for sits: that stays.
                    if !url.eq_ignore_ascii_case(START_PAGE) {
                        self.ntp_fallback.remove(&tab);
                    }
                    WebEvent::Url { tab, url }
                }
            }
            WebEvent::SameDocument { tab, url } if is_page(&url) => WebEvent::SameDocument {
                tab,
                url: START_PAGE.into(),
            },
            WebEvent::Loaded {
                tab,
                url,
                ok,
                status,
                nav,
            } if is_page(&url) => {
                // A load stopped by the person (another address, Escape) says nothing about the page.
                let failed =
                    !ok && fb_web::url::load_failure_logged(ok, status.parse().unwrap_or_default());
                if ok {
                    // The page may have said ready before the engine said its load ended.
                    if !self.ntp_said.contains(&tab) {
                        self.ntp_loaded.insert(tab.clone(), Instant::now());
                    }
                } else if failed {
                    self.ntp_load_failed(&tab, &status);
                }
                WebEvent::Loaded {
                    tab,
                    url: START_PAGE.into(),
                    ok,
                    status,
                    nav,
                }
            }
            other => other,
        }
    }

    /// A real load failure: the Slint page stands in for this tab. Only failures in a row take the web page from
    /// every tab, and even then it is tried again later.
    fn ntp_load_failed(&mut self, tab: &str, status: &str) {
        log::warn!("the new tab page did not load (error {status}): the Slint page is used");
        self.ntp_nav.remove(tab);
        self.ntp_loaded.remove(tab);
        self.ntp_on.remove(tab);
        self.ntp_fallback.insert(tab.to_string());
        // A spare that failed is only thrown away (`spare.rs`): no tab showed it, so it says nothing against the page.
        if self.is_spare(tab) {
            return;
        }
        if self.has_view(tab) {
            self.web.navigate(tab, START_PAGE);
        }
        self.ntp_fails += 1;
        if self.ntp_fails >= NTP_FAILS {
            log::warn!("the new tab page failed again: the Slint page for a while");
            self.ntp_down = Some(Instant::now() + Duration::from_millis(NTP_RETRY_MS));
        }
    }

    /// The new tab page's keeping: a blank tab in front that is not on the page yet goes there, and a tab whose page
    /// does not become ready gets the Slint page until it does. True when something changed.
    pub(super) fn ntp_sync(&mut self, now: Instant) -> bool {
        self.ntp_prune();
        if self.ntp_down.is_some_and(|until| now >= until) {
            // One more try: a single failure takes it away again.
            self.ntp_down = None;
            self.ntp_fails = NTP_FAILS - 1;
            self.ntp_fallback.clear();
        }
        if self.ntp_down.is_some() {
            self.ntp_nav.clear();
            self.ntp_loaded.clear();
            // The views on the page go back to the blank page: the Slint page covers them now.
            for tab in std::mem::take(&mut self.ntp_on).into_keys() {
                if self.has_view(&tab) {
                    self.web.navigate(&tab, START_PAGE);
                }
            }
            return false;
        }
        if !self.web_ntp {
            return false;
        }
        let mut changed = false;
        if let Some(a) = self.active().map(str::to_string)
            && self
                .pages
                .get(&a)
                .is_some_and(|p| p.url.eq_ignore_ascii_case(START_PAGE))
            && self.ntp_eligible(&a)
            && self.has_view(&a)
            && !self.ntp_on.contains_key(&a)
            && !self.ntp_nav.contains_key(&a)
            && !self.ntp_fallback.contains(&a)
        {
            self.ntp_nav.insert(a.clone(), now);
            self.web.navigate(&a, crate::ntp_page::URL);
            changed = true;
        }
        let late =
            |at: &Instant, ms: u64| now.saturating_duration_since(*at) >= Duration::from_millis(ms);
        let waited: Vec<String> = (self.ntp_loaded.iter())
            .filter(|(_, at)| late(at, NTP_READY_MS))
            .chain(
                (self.ntp_nav.iter())
                    .filter(|(t, at)| !self.ntp_on.contains_key(*t) && late(at, NTP_LOAD_MS)),
            )
            .map(|(t, _)| t.clone())
            .filter(|t| !self.ntp_fallback.contains(t))
            .collect();
        for tab in waited {
            // The view stays on the page: a late answer brings it back.
            log::warn!(
                "the new tab page is late (loaded: {}): the Slint page until it answers",
                self.ntp_on.contains_key(&tab)
            );
            self.ntp_fallback.insert(tab);
            changed = true;
        }
        changed
    }

    /// The page said it is ready.
    pub fn ntp_ready(&mut self, tab: &str) {
        self.ntp_loaded.remove(tab);
        self.ntp_nav.remove(tab);
        self.ntp_said.insert(tab.to_string());
        if self.is_held(tab) {
            // After a close it still has to paint: "ready" says nothing of a view that was hidden (issue 134).
            self.hold_step(Instant::now());
        }
        fb_win::diag::finish(tab, "ntp-ready");
        self.ntp_fails = 0;
        if self.ntp_fallback.remove(tab) {
            log::info!("the new tab page answered late: it is used again");
        }
        // The page has painted: its picture is taken soon, so a switch away from it (or to it) has a real one.
        if self.active() == Some(tab) {
            self.thumbs.poke(Instant::now());
        }
    }

    /// The tab `id` shows the web new tab page and the page has not said it is ready yet (a view just made, or still
    /// loading). Its slide waits for the page like a woken tab's.
    pub fn ntp_waiting(&self, id: &str) -> bool {
        self.web_ntp_for(id) && (self.ntp_nav.contains_key(id) || self.ntp_loaded.contains_key(id))
    }

    /// The messages the page sent that the window has not handled yet (tab, text).
    pub fn take_ntp_inbox(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.ntp_inbox)
    }

    /// The tabs on the page whose bridge has spoken.
    pub fn ntp_tabs(&self) -> Vec<String> {
        self.ntp_on
            .iter()
            .filter(|(_, c)| c.is_some())
            .map(|(t, _)| t.clone())
            .collect()
    }

    /// The web page is in use (served, and it has not failed).
    pub fn ntp_in_use(&self) -> bool {
        self.web_ntp_on()
    }

    /// Gives the page `js` to run in the bridge's world: only a tab that is on the page, with the context it spoke
    /// from.
    pub fn ntp_reply(&mut self, tab: &str, js: &str) {
        if let Some(Some(context)) = self.ntp_on.get(tab).copied() {
            self.web.bridge_reply(tab, context, js);
        }
    }

    /// The page's search box or a typed address: the address bar's rule (a search for text, `http` and `https`
    /// only) in the tab that asked. Nothing else opens.
    pub fn ntp_open_text(&mut self, tab: &str, text: &str) -> Vec<UiAct> {
        // A spare goes nowhere by itself: a widget of it would visit a site for a tab nobody opened.
        if !self.ntp_on.contains_key(tab) || self.is_spare(tab) {
            return Vec::new();
        }
        match address_or_search(text).ok().and_then(|u| from_records(&u)) {
            Some(url) => {
                self.go_to(tab, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// A click on one of the page's tiles: an address from the records (`http` and `https` only).
    pub fn ntp_open_url(&mut self, tab: &str, url: &str) -> Vec<UiAct> {
        // A spare goes nowhere by itself: a widget of it would visit a site for a tab nobody opened.
        if !self.ntp_on.contains_key(tab) || self.is_spare(tab) {
            return Vec::new();
        }
        match from_records(url) {
            Some(url) => {
                self.go_to(tab, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// A new tab at the end, in front, on the built-in new tab page, also when the person has an address of their own
    /// for new tabs (Settings' "Customize").
    pub fn new_builtin_tab(&mut self) -> Vec<UiAct> {
        self.close_menu();
        self.new_tab(START_PAGE, Place::End, true);
        vec![UiAct::FocusAddress]
    }

    /// A tile menu's "Open in new tab": the site opens in a tab behind; the page in front stays. False when the
    /// address is not a web page's.
    pub fn tile_open_behind(&mut self, url: &str) -> bool {
        let Some(url) = from_records(url) else {
            return false;
        };
        self.new_tab(&url, Place::End, false);
        true
    }

    /// A tile menu's "Open in new window": a tab behind, then moved to a window of its own.
    pub fn tile_open_window(&mut self, url: &str) -> Vec<UiAct> {
        let Some(url) = from_records(url) else {
            return Vec::new();
        };
        let tab = self.new_tab(&url, Place::End, false);
        vec![UiAct::TearOff {
            tab,
            dragged: false,
        }]
    }

    /// The page shows: the most visited sites are asked for again.
    pub fn ntp_refresh_tiles(&mut self) {
        self.lib.ask_tiles();
    }

    /// The tab `id` shows the new tab page: it is in front, a web tab at the blank page, not held for the start's
    /// extensions and not opened by a page. Its view stays hidden; the Slint page is drawn instead.
    pub(super) fn newtab_covers(&self, id: &str) -> bool {
        self.active() == Some(id) && self.blank_fallback(id)
    }

    /// The tab `id` is a blank one the built-in new tab page would stand in for, in front or not.
    pub(super) fn blank_fallback(&self, id: &str) -> bool {
        !self.web_ntp_for(id)
            && self.app_page_of(id).is_none()
            && self
                .pages
                .get(id)
                .is_some_and(|p| p.url.eq_ignore_ascii_case(START_PAGE))
            && self.hold_tab.as_deref() != Some(id)
            && !self.page_opened.contains(id)
            && !self.opening_by_page
    }

    /// A view made for `id` at `first` (the address its first load opens) is kept from showing: `first` is the
    /// blank page of a tab not held and not opened by a page, and it is to be in front (`front`).
    pub(super) fn newtab_blocks(&mut self, id: &str, first: &str, front: bool) -> bool {
        let blocks = front
            && !self.web_ntp_for(id)
            && first.eq_ignore_ascii_case(START_PAGE)
            && self.hold_tab.as_deref() != Some(id)
            && !self.opening_by_page
            && !self.page_opened.contains(id);
        if blocks {
            self.set_newtab_hidden(id);
        }
        blocks
    }

    /// The new tab page is up for `id`: the tiles are asked for again (a fresh list each time it shows).
    fn set_newtab_hidden(&mut self, id: &str) {
        if self.win.newtab_hidden.as_deref() != Some(id) {
            if !is_private(id) {
                self.lib.ask_tiles();
            }
            self.win.newtab_hidden = Some(id.to_string());
        }
    }

    /// A click on a tile of the new tab page: the tab in front goes to the site's address (from the records: a web
    /// page only).
    pub fn open_tile(&mut self, url: &str) -> Vec<UiAct> {
        let (Some(url), Some(id)) = (from_records(url), self.active().map(str::to_string)) else {
            return Vec::new();
        };
        if !self.newtab_covers(&id) {
            return Vec::new();
        }
        self.go_to(&id, &url);
        vec![UiAct::FocusPage]
    }

    /// A show of the view of `id` is turned into a hide while the new tab page covers it (the page is Slint's).
    pub(super) fn newtab_gate(&mut self, id: &str, on: bool) -> bool {
        if on && self.newtab_covers(id) {
            self.set_newtab_hidden(id);
            return false;
        }
        on && !self.blank_pane(id)
    }

    /// A blank pane of a split that is not the focused one: its view stays hidden and the plain ground shows (the
    /// window has one built-in new tab page, drawn by the focused pane).
    pub(super) fn blank_pane(&self, id: &str) -> bool {
        self.active() != Some(id) && self.blank_fallback(id) && self.is_visible(id)
    }

    /// Keeps the front blank tab's view hidden under the new tab page, and gives the view back (through the reveal,
    /// once the window has drawn the page area without the new tab page) when the tab left the blank page.
    pub(super) fn newtab_sync(&mut self) -> bool {
        self.page_opened.retain(|id| self.pages.contains_key(id));
        self.last_behind
            .retain(|page, last| self.pages.contains_key(page) && self.pages.contains_key(last));
        let want = self
            .active()
            .filter(|a| self.newtab_covers(a))
            .map(str::to_string);
        match want {
            Some(a) => {
                if self.win.newtab_hidden.as_deref() != Some(a.as_str()) {
                    if self.has_view(&a) {
                        self.set_shown(&a, false);
                    }
                    self.set_newtab_hidden(&a);
                    return true;
                }
            }
            None => {
                // An overlay open over the page waits: the show comes after it.
                if self.win.newtab_hidden.is_some() && !self.overlay_open() {
                    let h = self.win.newtab_hidden.take().unwrap_or_default();
                    if self.active() == Some(h.as_str())
                        && self.has_view(&h)
                        && self.app_page_of(&h).is_none()
                        && self.win.reveal.is_none()
                    {
                        self.win.reveal = Some(Reveal {
                            tab: h,
                            focus: false,
                            asked: false,
                        });
                    }
                    return true;
                }
            }
        }
        false
    }

    /// A Shopping searches widget looks at the history: the store is asked for the newest visits.
    pub fn ntp_ask_shop(&mut self) {
        self.lib.ask_shop();
    }
}
