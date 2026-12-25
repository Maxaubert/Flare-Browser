//! Pages this PC serves itself (docs/localhost.md): opening the address the terminal shows, the wait for a server that
//! does not answer yet, and the errors of the page.

use fb_web::IssueNews;
use fb_web::url::is_local_url;

use crate::local_page::{Failed, Issues, Tried, Wait, same_page};
use crate::local_probe::Probe;

use super::*;

impl Shell {
    /// Local pages get their tools: set before the first view.
    pub fn with_local_tools(mut self, on: bool) -> Self {
        self.local_tools = on;
        self.web.set_local_watch(on);
        self
    }

    pub fn local_tools(&self) -> bool {
        self.local_tools
    }

    // ---- the address in the terminal ----

    /// The tab of this window that has the page of `url`.
    fn local_tab(&self, url: &str) -> Option<String> {
        let has = |id: &str| {
            (self.pages.get(id))
                .is_some_and(|p| self.app_page_of(id).is_none() && same_page(url, &p.url))
        };
        // The one in front first, then one beside it.
        let ids = self.win.tabs.ids();
        let front = self.active().filter(|a| has(a)).map(str::to_string);
        front
            .or_else(|| {
                ids.iter()
                    .find(|id| has(id) && self.is_visible(id))
                    .cloned()
            })
            .or_else(|| ids.iter().find(|id| has(id)).cloned())
    }

    /// The page of `url` is on the screen already.
    pub fn local_shown(&self, url: &str) -> bool {
        self.local_tab(url).is_some_and(|id| self.is_visible(&id))
    }

    /// Opens a local address beside the page in front, with the address field and the count its own; the keys stay
    /// where they are (the terminal). A tab that has the page already comes there instead, a blank tab in front takes
    /// it, and with no room for a second pane it is a tab in front.
    pub fn open_local(&mut self, url: &str) {
        if !is_local_url(url) {
            return;
        }
        self.quietly(|s| s.open_local_here(url));
    }

    fn open_local_here(&mut self, url: &str) {
        self.close_menu();
        self.close_glance();
        let Some(front) = self.active().map(str::to_string) else {
            return;
        };
        // A window a page opened is blank and still the page's own.
        let blank = self.front_is_blank() && !self.page_opened.contains(&front);
        let id = match self.local_tab(url) {
            Some(id) if self.is_visible(&id) => return self.focus_pane(&id),
            Some(id) if blank || self.win.tabs.split_of(&id).is_some() => {
                self.pick(&id);
                return;
            }
            Some(id) => id,
            None if blank => return self.go_to(&front, url),
            None => self.new_tab(url, Place::After(front), false),
        };
        if self.split_with_current(&id).is_empty() {
            self.pick(&id);
        } else {
            self.focus_pane(&id);
        }
    }

    // ---- the wait for a server ----

    /// The page of the tab `id` did not load. With nothing at its local address, the port is tried from now on
    /// ([`Shell::take_local_probes`]) and the page loads once something is there.
    pub(super) fn local_failed(&mut self, id: &str, how: Failed, now: Instant) {
        let Some(p) = self.pages.get_mut(id) else {
            return;
        };
        if let Some(w) = p.wait.as_mut().filter(|w| w.url == p.heading) {
            if !w.failed_again(how, now) {
                p.wait = None;
            }
            return;
        }
        // A page's link gets no load that looks typed.
        if !p.own.is(&p.heading) {
            p.wait = None;
            return;
        }
        self.local_seq += 1;
        p.wait = Wait::new(&p.heading, self.local_seq, how, now);
        if p.wait.is_some() {
            log::info!("a local page waits for its server");
        }
    }

    /// The ports to try now, of every window's waiting tabs. A tab that sleeps is left alone.
    pub fn take_local_probes(&mut self, now: Instant) -> Vec<Probe> {
        let mut out = Vec::new();
        for (id, p) in &mut self.pages {
            if p.loading || self.suspended.contains(id) || self.asleep.contains(id) {
                continue;
            }
            if let Some(w) = p.wait.as_mut()
                && w.due(now)
            {
                out.push(Probe {
                    tab: id.clone(),
                    seq: w.seq,
                    origin: w.origin.clone(),
                });
            }
        }
        out
    }

    /// A port was tried: with something there (`up`) the tab loads its page again. True when the window shows something
    /// else for it.
    pub fn local_answer(&mut self, id: &str, seq: u64, up: bool, now: Instant) -> bool {
        // While it loads (the engine tries by itself too) that load's end says what is next.
        let Some(p) = self.pages.get_mut(id).filter(|p| !p.loading) else {
            return false;
        };
        let Some(w) = p.wait.as_mut().filter(|w| w.seq == seq) else {
            return false;
        };
        let named = w.title().is_some();
        match w.answered(up, now) {
            Tried::Load => {
                log::info!("a local server is there: its page loads");
                let url = w.url.clone();
                p.own.send(&url);
                self.web.navigate(id, &url);
                true
            }
            Tried::End => {
                p.wait = None;
                named
            }
            Tried::Again => !named,
        }
    }

    // ---- the errors ----

    pub(super) fn on_issue(&mut self, id: &str, news: IssueNews) {
        if let Some(p) = self.pages.get_mut(id) {
            p.issues.hear(news);
        }
    }

    /// The errors the address field counts, with the page's address: the page the person looks at.
    pub fn shown_issues(&self) -> Option<(&str, &Issues)> {
        let p = self.shown_page();
        // They go to the AI tool: a private page offers none.
        let up = self.local_tools
            && !self.win.private
            && self.internal_page().is_none()
            && p.issues.total > 0;
        up.then_some((p.committed.as_str(), &p.issues))
    }
}
