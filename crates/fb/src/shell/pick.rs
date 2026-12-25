//! Picking an element of the page for the quick message bar (`quick_attach.rs`, docs/quick-message.md 2.9): which page
//! may be asked, the pick's state and its DevTools answers.
//!
//! While a pick runs the bar is closed and the page is hidden behind its still, as under any overlay, so the pointer and
//! the keys are the window's and the page sees none of it. Only while the person scrolls is it live for a moment.

use super::*;

/// A pick under way: the page it is on, its document and its place, any change of which ends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pick {
    tab: String,
    doc: u64,
    at: PhysRect,
    /// The page scrolls (when it last did): it is live for that long.
    scrolls: Option<Instant>,
}

/// The most answers kept that nobody took (a question given up).
const DONE_KEPT: usize = 16;

impl Shell {
    /// The page the bar may ask: the one the person looks at, when it is a web page with a view that is ready.
    fn attach_tab(&self) -> Option<&str> {
        let id = self.shown_tab()?;
        // A private page is not handed to the AI tool.
        let web = self.has_view(id)
            && !is_private(id)
            && self.app_page_of(id).is_none()
            && !self.newtab_covers(id)
            && !self.blank_pane(id)
            && !self.ntp_on.contains_key(id)
            && self.hold_tab.as_deref() != Some(id);
        (web && self.pages.get(id).is_some_and(|p| p.ready)).then_some(id)
    }

    /// The document the bar's questions go to now: its tab and its number.
    pub fn attach_doc(&self) -> Option<(String, u64)> {
        let tab = match &self.win.pick {
            Some(p) => p.tab.as_str(),
            None => self.attach_tab()?,
        };
        Some((tab.to_string(), self.doc_of(tab)?))
    }

    /// The number of the document in the tab `tab`.
    pub fn doc_of(&self, tab: &str) -> Option<u64> {
        self.pages.get(tab).map(|p| p.doc_gen)
    }

    /// The title and address of the page in `tab`.
    pub fn page_name(&self, tab: &str) -> (String, String) {
        self.pages
            .get(tab)
            .map(|p| (p.title.clone(), p.url.clone()))
            .unwrap_or_default()
    }

    /// An element of the page can be picked (not under a link popup: the still is the page's below it).
    pub fn can_pick(&self) -> bool {
        self.win.glance.is_none() && self.attach_tab().is_some()
    }

    /// A pick is under way.
    pub fn picking(&self) -> bool {
        self.win.pick.is_some()
    }

    /// Alt+P in the open bar: it closes and the page goes behind its still. False when nothing can be picked here.
    pub fn begin_pick(&mut self) -> bool {
        if self.win.quick != Omni::Open || !self.can_pick() {
            return false;
        }
        let Some((tab, doc)) = self.attach_doc() else {
            return false;
        };
        let at = self.focused_box();
        self.win.pick = Some(Pick {
            tab,
            doc,
            at,
            scrolls: None,
        });
        self.win.quick = Omni::Closed;
        self.close_menu();
        self.close_bookmark_menu();
        self.follow_overlay(Instant::now());
        true
    }

    /// The pick is over and the bar opens again as it was ([`Shell::take_pick_back`]).
    pub fn pick_return(&mut self) -> Vec<UiAct> {
        if self.win.pick.take().is_none() {
            return Vec::new();
        }
        let acts = self.open_quick();
        self.win.pick_back = !acts.is_empty();
        acts
    }

    /// The pick holds the page behind its still (not while it scrolls).
    pub(super) fn pick_covers(&self) -> bool {
        self.win.pick.as_ref().is_some_and(|p| p.scrolls.is_none())
    }

    /// The page scrolls while it is picked on: it shows itself.
    pub fn pick_scroll(&mut self, now: Instant) {
        if let Some(p) = &mut self.win.pick {
            p.scrolls = Some(now);
            self.follow_overlay(now);
        }
    }

    /// When the page last scrolled, while it is live for that.
    pub fn pick_scrolling(&self) -> Option<Instant> {
        self.win.pick.as_ref()?.scrolls
    }

    /// The page does not scroll any more: it stands still again.
    pub fn pick_settle(&mut self) {
        if (self.win.pick.as_mut()).is_some_and(|p| p.scrolls.take().is_some()) {
            self.follow_overlay(Instant::now());
        }
    }

    /// The pick ends with the bar closed: something else comes to the front.
    pub fn drop_pick(&mut self) {
        if self.win.pick.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// The bar that opens now comes back from a pick: its text, its agent and its chip stay.
    pub fn take_pick_back(&mut self) -> bool {
        std::mem::take(&mut self.win.pick_back)
    }

    /// The page has no picture to stand still behind.
    pub fn pick_blank(&self) -> bool {
        self.pick_covers() && self.win.air.phase == Phase::Still && self.win.air.still.is_none()
    }

    /// The page the pick is on changed or moved.
    pub fn pick_lost(&self) -> bool {
        self.win.pick.as_ref().is_some_and(|p| {
            self.active() != Some(p.tab.as_str())
                || self.doc_of(&p.tab) != Some(p.doc)
                || self.focused_box() != p.at
        })
    }

    /// Calls a DevTools Protocol method of the page of `tab` for the bar; the answer comes by the number given here
    /// ([`Shell::take_pick`]).
    pub fn pick_cdp(&mut self, tab: &str, method: &str, params: &str) -> u64 {
        self.pick_seq = (self.pick_seq + 1) % (HELPER_IDS - PICK_IDS);
        let id = PICK_IDS + self.pick_seq;
        self.web.cdp(tab, id, method, params);
        id
    }

    pub(super) fn pick_answer(&mut self, id: u64, result: Result<String, String>) {
        if self.pick_done.len() >= DONE_KEPT {
            drop(self.pick_done.remove(0));
        }
        self.pick_done.push((id, result));
    }

    /// The answer to the call `id`, once it came.
    pub fn take_pick(&mut self, id: u64) -> Option<Result<String, String>> {
        let i = self.pick_done.iter().position(|d| d.0 == id)?;
        Some(self.pick_done.remove(i).1)
    }
}
