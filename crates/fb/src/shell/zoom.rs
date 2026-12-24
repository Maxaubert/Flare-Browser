//! Each site's zoom (`site_zoom.rs`) on its pages. The engine asks for it as a document commits (the zoom rule); a
//! change goes to every page of that site that has a view, in every window.

use super::*;
use crate::site_zoom::{self, SiteZoom};

impl Shell {
    /// The zooms as saved. Before the first view.
    pub fn with_zoom(mut self, zoom: SiteZoom) -> Self {
        *self.zoom.borrow_mut() = zoom;
        let rule = Rc::clone(&self.zoom);
        self.web.set_zoom_rule(Rc::new(move |url: &str| {
            site_zoom::factor(rule.try_borrow().map_or(100, |z| z.of(url)))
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
            let now = self.zoom.borrow().of_site(&site);
            self.zoom_site(&site, site_zoom::step(now, up), None);
        }
    }

    /// Ctrl+0 and the chip: the site of the page shown is back at the default zoom.
    pub fn zoom_reset(&mut self) {
        if let Some(site) = self.shown_site() {
            self.zoom_site(&site, self.default_zoom(), None);
        }
    }

    /// How much the page shown is zoomed (1.0: not).
    pub fn shown_zoom(&self) -> f64 {
        let url = self.shown_tab().map_or("", |id| self.zoom_url(id));
        site_zoom::factor(self.zoom.borrow().of(url))
    }

    fn shown_site(&self) -> Option<String> {
        site_zoom::site(self.zoom_url(self.shown_tab()?))
    }

    /// The person zoomed the page of `tab` with the wheel.
    pub(super) fn on_zoom(&mut self, tab: &str, url: &str, percent: u16) {
        if let Some(site) = site_zoom::site(url) {
            // Not sent back to its own page: a fast wheel would be pulled back.
            self.zoom_site(&site, percent, Some(tab));
        }
    }

    fn zoom_site(&mut self, site: &str, percent: u16, from: Option<&str>) {
        self.zoom.borrow_mut().set(site, percent);
        self.zoom_unsaved = true;
        let ids: Vec<String> = (self.pages.keys())
            .filter(|id| from != Some(id.as_str()))
            .filter(|id| site_zoom::site(self.zoom_url(id)).as_deref() == Some(site))
            .cloned()
            .collect();
        self.zoom_pages(ids);
    }

    /// The default zoom of Settings: the sites the person zoomed keep theirs.
    pub fn set_default_zoom(&mut self, percent: u16) {
        self.zoom.borrow_mut().set_default(percent);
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
            let percent = self.zoom.borrow().of(self.zoom_url(id));
            self.web.set_zoom(id, site_zoom::factor(percent));
        }
    }

    /// The percent the address field's chip shows: only when the page shown is not at the default zoom.
    pub(super) fn zoom_chip(&self) -> Option<u16> {
        let percent = self.zoom.borrow().of_site(&self.shown_site()?);
        (percent != self.default_zoom()).then_some(percent)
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

    /// F11's full screen is on in this window.
    pub fn browser_full(&self) -> bool {
        self.win.browser_full
    }

    /// The window covers its monitor, with no sidebar and no top row: F11, or a page in full screen.
    pub fn bars_hidden(&self) -> bool {
        self.win.browser_full || self.page_full().is_some()
    }
}
