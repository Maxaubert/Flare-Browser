//! New blank tabs at the person's own address (`start_page.rs`). Such a tab is "untouched" until the person clicks
//! its page, presses Escape or sends it somewhere: until then the address field is empty and has the keys, the page
//! never takes them by itself, and the page's load is no visit.

use super::*;
use crate::start_page::StartPage;

impl PageState {
    /// A new tab on its way to the person's address `url`.
    pub(super) fn new_start(url: &str) -> Self {
        Self {
            url: url.to_string(),
            loading: true,
            untouched: true,
            start_load: true,
            new_tab: true,
            ..Self::default()
        }
    }

    /// The page is about to be at `url`. A new tab the person has clicked in is one no longer once its page changes; until
    /// then the site itself moved it (a sign-in, a language), and it stays a new tab.
    pub(super) fn moves_to(&mut self, url: &str) {
        if !self.untouched
            && !self.committed.is_empty()
            && without_fragment(&self.committed) != without_fragment(url)
        {
            self.end_new_tab();
        }
    }

    /// The tab goes elsewhere: a new tab no longer. Back brings it to where it was.
    pub(super) fn end_new_tab(&mut self) {
        if self.new_tab {
            self.start_home.clone_from(&self.committed);
        }
        self.new_tab = false;
    }
}

impl Shell {
    /// The new tab page the shell starts with.
    pub fn with_start_page(mut self, start: StartPage) -> Self {
        self.start_page = start;
        self
    }

    /// The new tab page as set.
    pub fn start_page(&self) -> &StartPage {
        &self.start_page
    }

    /// The settings page changed it: the next new tab follows, in every window. Tabs already open are left.
    pub fn set_start_page(&mut self, start: StartPage) {
        self.start_page = start;
    }

    /// Opens a new blank tab: at the person's address when one is set (the tab is then untouched), else the blank
    /// page. The answer is its id.
    pub(super) fn new_start_tab(&mut self, place: Place, front: bool) -> String {
        let custom = self.start_page.url().filter(|_| !self.win.private);
        // What was made ahead becomes the tab: our own page, or a blank view for the person's address (that address is
        // never loaded before its tab opens).
        let ahead = if !front {
            "made_ahead=behind"
        } else if let Some(url) = &custom {
            if let Some(id) = self.adopt_blank(&place, url) {
                diag::note(&id, "made_ahead=yes-blank");
                return id;
            }
            "made_ahead=no-blank"
        } else {
            match self.adopt_spare(&place) {
                Ok(id) => {
                    diag::note(&id, "made_ahead=yes");
                    return id;
                }
                Err(why) => why,
            }
        };
        self.opening_start = custom.is_some();
        let id = self.new_tab(custom.as_deref().unwrap_or(START_PAGE), place, front);
        self.opening_start = false;
        diag::note(&id, ahead);
        id
    }

    /// A link on the page of the tab `id` that asks for a tab of its own opens in this one: the page is the person's new
    /// tab page, so a tab left there is one more "New tab" in the list. Off in the settings, and never for a pinned tab.
    pub(super) fn start_keeps_links(&self, id: &str) -> bool {
        if self.start_page.links_apart || self.win.tabs.get(id).is_none_or(|t| t.pinned) {
            return false;
        }
        let Some(p) = self.pages.get(id) else {
            return false;
        };
        let at = |home: &str| {
            !home.is_empty() && without_fragment(home) == without_fragment(&p.committed)
        };
        p.new_tab || at(&p.start_home) || self.start_page.url().is_some_and(|u| at(&u))
    }

    /// The page of the tab `id` goes to its own link `url`, by itself: the engine knows which site sent the person there
    /// (its cookies and its referrer), and the address changes once the new page is there, as for any link.
    pub(super) fn page_follows(&mut self, id: &str, url: &str) {
        self.own_seq += 1;
        let script = format!("location.assign({})", serde_json::Value::from(url));
        // As a click: without one the engine leaves the page out of what Back goes to. A lent one, so the page opens no
        // window with it.
        let params = serde_json::json!({"expression": script, "userGesture": true}).to_string();
        self.web
            .cdp_click(id, self.own_seq, "Runtime.evaluate", &params);
    }

    /// The title the row of the web tab `id` has.
    pub(super) fn web_title(&self, id: &str) -> String {
        self.pages.get(id).map_or(String::new(), tab_title)
    }

    /// The browser's own icon the row of the tab `id` has as a new tab; 0 for any other tab, or for the site's icon.
    pub fn start_icon(&self, id: &str) -> i32 {
        // The web new tab page has a title of its own ("New tab"); a blank page a site opened is the site's.
        let blank = |p: &PageState| {
            p.url.eq_ignore_ascii_case(START_PAGE) && !self.page_opened.contains(id)
        };
        (self.pages.get(id))
            .filter(|p| self.app_page_of(id).is_none() && p.failed.is_none())
            .filter(|&p| p.new_tab || blank(p))
            .map_or(0, |p| self.start_page.icon_number(p.new_tab))
    }

    /// The row of the tab `id` has the site's own icon as a new tab at the person's address: until the page has said
    /// its icon, the one kept for the site stands in.
    pub fn takes_kept_icon(&self, id: &str) -> bool {
        self.start_icon(id) == 0
            && (self.pages.get(id)).is_some_and(|p| p.new_tab && p.failed.is_none())
    }

    /// The tab `id` is a new tab at the person's address that nothing was done with yet.
    pub fn is_untouched(&self, id: &str) -> bool {
        self.pages.get(id).is_some_and(|p| p.untouched)
    }

    /// The person took the tab `id`'s page: its address shows from now on.
    pub fn touch(&mut self, id: &str) {
        if let Some(p) = self.pages.get_mut(id) {
            p.untouched = false;
        }
    }

    /// [`Shell::touch`] for the tab in front.
    pub fn touch_front(&mut self) {
        if let Some(id) = self.active().map(str::to_string) {
            self.touch(&id);
        }
    }

    /// The new tab at the person's address has nothing painted yet: it waits unseen as the new tab page does
    /// (`hold.rs`). It says when it has; a moment after its load ended, however it ended, it counts as painted anyway.
    pub(super) fn start_waiting(&self, id: &str, now: Instant) -> bool {
        self.pages.get(id).is_some_and(|p| {
            p.start_load
                && p.failed.is_none()
                && !self.start_painted(id)
                && p.start_done.is_none_or(|at| {
                    now.saturating_duration_since(at) < Duration::from_millis(hold::PAINT_MS)
                })
        })
    }
}
