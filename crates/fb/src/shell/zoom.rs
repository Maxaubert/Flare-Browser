//! Each site's zoom (`site_zoom.rs`) on its pages. The engine asks for it as a document commits (the zoom rule); a
//! change goes to every page of that site that has a view, in every window.

use super::*;
use crate::site_zoom::{self, NO_SITE, SiteZoom};

/// Something the person just did whose sign is in the bars: the window says it over the page while they are hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Zoom(u16),
    Bookmark(bool),
    /// No video could float: nothing in the bars says that, so it is always said.
    CannotFloat,
    /// Ctrl+Shift+A with no AI tool in a terminal tab: always said.
    NoAgent,
    /// No window more can open: always said too.
    WindowLimit,
    /// A window with rooms closed, and they are in this one now: always said.
    RoomsCame,
}

/// The site of `url` ([`NO_SITE`] for one with none).
fn site_of(url: &str) -> String {
    site_zoom::site(url).unwrap_or_else(|| NO_SITE.into())
}

impl Shell {
    /// The zooms as saved. Before the first view.
    pub fn with_zoom(mut self, zoom: SiteZoom) -> Self {
        *self.zoom.borrow_mut() = zoom;
        let (rule, private) = (Rc::clone(&self.zoom), Rc::clone(&self.private_zoom));
        self.web.set_zoom_rule(Rc::new(move |tab: &str, url: &str| {
            // A private page's own zoom, on the site it was given on.
            let own = private.try_borrow().ok().and_then(|p| {
                let (site, percent) = p.get(tab)?;
                (*site == site_of(url)).then_some(*percent)
            });
            let percent = own.or_else(|| Some(rule.try_borrow().ok()?.of(url)));
            site_zoom::factor(percent.unwrap_or(100))
        }));
        self
    }

    pub fn default_zoom(&self) -> u16 {
        self.zoom.borrow().default_percent()
    }

    /// The address the page of the tab `id` is really at (a typed one may still load).
    fn zoom_url(&self, id: &str) -> &str {
        self.pages.get(id).map_or("", |p| {
            if p.committed.is_empty() {
                &p.url
            } else {
                &p.committed
            }
        })
    }

    /// Ctrl++ and Ctrl+-: the site of the page shown goes a step up or down.
    pub(super) fn zoom_step(&mut self, up: bool) {
        if let Some(site) = self.shown_site() {
            let now = self.zoom_here(&site);
            self.zoom_site(&site, site_zoom::step(now, up), None);
        }
    }

    /// Ctrl+0 and the chip: the site of the page shown is back at the default zoom.
    pub fn zoom_reset(&mut self) {
        if let Some(site) = self.shown_site() {
            let base = self.zoom.borrow().base_of(&site);
            self.zoom_site(&site, base, None);
        }
    }

    /// Whether the page never gets this zoom key. They go to the page first, as in other browsers: an editor may zoom
    /// its own canvas with them. The engine zooms if the page lets it, and says so as it does for the wheel. Its reset
    /// goes to the zoom the app gave the page last, so while that is not the default the app takes the key
    /// ([`Shell::note_zoom_key`]).
    pub(super) fn takes_zoom_key(ours: &std::cell::Cell<bool>, chord: Chord) -> bool {
        chord == Chord::ZoomReset && ours.get()
    }

    /// Tells the page's key hook whether Ctrl+0 is the app's now: the page in front is zoomed, or was since it came.
    pub(super) fn note_zoom_key(&self) {
        if self.win_id == self.front {
            let wheeled = self.shown_tab().is_some_and(|id| self.wheeled.contains(id));
            self.zoom_key.set(wheeled || self.zoom_chip().is_some());
        }
    }

    /// What to say over the selected window's page, once.
    pub fn take_said(&mut self) -> Option<Said> {
        let here = self.win_id;
        self.said.take_if(|(win, _)| *win == here).map(|(_, s)| s)
    }

    /// The selected window is to say `what` over its page.
    pub fn say(&mut self, what: Said) {
        self.said = Some((self.win_id, what));
    }

    /// How much the page shown is zoomed (1.0: not).
    pub fn shown_zoom(&self) -> f64 {
        site_zoom::factor(self.shown_tab().map_or(100, |id| self.tab_zoom(id)))
    }

    /// The site of the page shown ([`NO_SITE`] for one with none); None: the app draws what shows, and no zoom reaches it.
    fn shown_site(&self) -> Option<String> {
        let id = self.shown_tab()?;
        if self.app_page_of(id).is_some() || self.blank_fallback(id) || !self.has_view(id) {
            return None;
        }
        Some(self.site_of_tab(id))
    }

    fn site_of_tab(&self, id: &str) -> String {
        site_of(self.zoom_url(id))
    }

    /// The person zoomed the page of `tab` in the engine: the wheel, or a key the page let be.
    pub(super) fn on_zoom(&mut self, tab: &str, url: &str, percent: u16) {
        let site = site_of(url);
        self.wheeled.insert(tab.to_string());
        // Not sent back to its own page: a fast wheel would be pulled back.
        self.zoom_site(&site, percent, Some(tab));
    }

    fn zoom_site(&mut self, site: &str, percent: u16, from: Option<&str>) {
        // A private page's zoom is its tab's alone: the sites' are saved.
        let private = from
            .map(str::to_string)
            .or_else(|| self.shown_tab().map(str::to_string))
            .filter(|id| is_private(id));
        if let Some(id) = private {
            let percent = site_zoom::clamped(percent);
            self.said = Some((self.win_id, Said::Zoom(percent)));
            (self.private_zoom.borrow_mut()).insert(id.clone(), (site.to_string(), percent));
            if from.is_none() {
                self.web.set_zoom(&id, site_zoom::factor(percent));
            }
            return;
        }
        let was = self.zoom.borrow().of_site(site);
        let changed = self.zoom.borrow_mut().set(site, percent);
        let now = self.zoom.borrow().of_site(site);
        self.said = Some((self.win_id, Said::Zoom(now)));
        self.zoom_unsaved |= changed;
        if now == was {
            return;
        }
        let ids: Vec<String> = (self.pages.keys())
            .filter(|id| from != Some(id.as_str()))
            .filter(|id| self.site_of_tab(id) == site)
            .cloned()
            .collect();
        self.zoom_pages(ids);
    }

    /// After a delete from the history: only the sites whose host is in `keep` keep their zoom, as with their icons. A
    /// site with an open tab keeps its zoom too: its page is in use, and would jump.
    pub fn forget_zooms(&mut self, keep: &BTreeSet<String>) {
        let open: BTreeSet<String> = (self.pages.keys())
            .filter(|id| !is_private(id))
            .map(|id| crate::page_look::host_of(self.zoom_url(id)))
            .collect();
        self.drop_zooms(|s| {
            let host = crate::page_look::host_of(s);
            keep.contains(&host) || open.contains(&host)
        });
    }

    /// Only the sites that `stays` says yes to keep their zoom.
    pub(super) fn drop_zooms(&mut self, stays: impl Fn(&str) -> bool) {
        if !self.zoom.borrow_mut().retain(&stays) {
            return;
        }
        self.zoom_unsaved = true;
        let ids: Vec<String> = (self.pages.keys())
            .filter(|id| site_zoom::site(self.zoom_url(id)).is_some_and(|s| !stays(&s)))
            .cloned()
            .collect();
        self.zoom_pages(ids);
    }

    /// The default zoom of Settings: the sites the person zoomed keep theirs.
    pub fn set_default_zoom(&mut self, percent: u16) {
        if !self.zoom.borrow_mut().set_default(percent) {
            return;
        }
        self.zoom_unsaved = true;
        let ids: Vec<String> = (self.pages.keys())
            .filter(|id| site_zoom::site(self.zoom_url(id)).is_some())
            .cloned()
            .collect();
        self.zoom_pages(ids);
    }

    /// Puts each page at its site's zoom. One the engine suspended takes it as it shows ([`Shell::fit_zoom`]).
    fn zoom_pages(&mut self, ids: Vec<String>) {
        for id in ids {
            if !self.has_view(&id) {
                continue;
            }
            self.zoom_late.insert(id.clone());
            if !self.suspended.contains(&id) {
                self.fit_zoom(&id);
            }
        }
    }

    /// The page of `id` takes the zoom it missed, if any.
    pub(super) fn fit_zoom(&mut self, id: &str) {
        if self.zoom_late.remove(id) {
            self.wheeled.remove(id);
            let percent = self.tab_zoom(id);
            self.web.set_zoom(id, site_zoom::factor(percent));
        }
    }

    /// The zoom of the tab `id`'s page: its site's, or in a private window what the person gave it there.
    fn tab_zoom(&self, id: &str) -> u16 {
        match self.private_zoom.borrow().get(id) {
            Some((site, percent)) if *site == self.site_of_tab(id) => *percent,
            _ => self.zoom.borrow().of(self.zoom_url(id)),
        }
    }

    /// The zoom of the page shown, which is on `site`.
    fn zoom_here(&self, site: &str) -> u16 {
        let own = self.private_zoom.borrow();
        match self.shown_tab().and_then(|id| own.get(id)) {
            Some((of, percent)) if of == site => *percent,
            _ => self.zoom.borrow().of_site(site),
        }
    }

    /// The percent the address field's chip shows: only when the page shown is not at the default zoom.
    pub(super) fn zoom_chip(&self) -> Option<u16> {
        let site = self.shown_site()?;
        let percent = self.zoom_here(&site);
        let zoom = self.zoom.borrow();
        (percent != zoom.base_of(&site)).then_some(percent)
    }

    /// The zooms to save, once after each change.
    pub fn take_zoom_save(&mut self) -> Option<serde_json::Value> {
        std::mem::take(&mut self.zoom_unsaved).then(|| self.zoom.borrow().to_value())
    }

    /// F11: the window covers its monitor with no bars, or is back. Over a page in full screen it always comes back.
    pub(super) fn toggle_browser_full(&mut self) {
        let was = self.bars_hidden();
        self.end_full();
        self.win.browser_full = !was;
    }

    /// The mouse's way out of F11's full screen.
    pub fn leave_browser_full(&mut self) {
        self.win.browser_full = false;
    }

    /// F11's full screen is on in this window.
    pub fn browser_full(&self) -> bool {
        self.win.browser_full
    }

    /// The window covers its monitor, with no sidebar and no top row: F11, or a page in full screen.
    pub fn bars_hidden(&self) -> bool {
        self.win.browser_full || self.page_full().is_some()
    }
}
