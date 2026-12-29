//! The centered bar and the address field's suggestions.

use super::*;

/// The centered address bar (Ctrl+L, PR 13). It covers the page with its still while it is open, and while it fades
/// out: the page comes back live only once the fade is over, so the fade is seen. The quick message bar (Ctrl+Space)
/// has the same three states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Omni {
    #[default]
    Closed,
    Open,
    /// Fading out over the still; [`Shell::finish_omni`] ends it.
    Closing,
}

impl Shell {
    /// The address field's text changed while it holds the keys (typed, not set by the app).
    pub fn address_typed(&mut self, text: &str) {
        let now = (self.clock)();
        if self.internal_page().is_some() {
            self.win.typed_over_page = true;
        }
        // The centered bar's field emptied: the recent pages and the bookmarks again.
        if self.win.omni == Omni::Open && text.trim().is_empty() {
            let front = self.front_address();
            self.lib_win = self.win_id;
            self.lib.recent(&front);
            self.follow_overlay(Instant::now());
            return;
        }
        self.lib_win = self.win_id;
        self.lib.typed(text, now);
        // Both fields offer the open tabs that match too ("Switch to tab"): one list, one rule. An untouched new tab
        // is as good as blank: there is nothing in it to switch to.
        let front = self.active();
        let tabs: Vec<(&str, &str, &str)> = self
            .win
            .tabs
            .tabs()
            .iter()
            .filter_map(|t| {
                self.pages
                    .get(&t.id)
                    .filter(|p| !p.untouched)
                    .map(|p| (t.id.as_str(), p.url.as_str(), p.title.as_str()))
            })
            .collect();
        let hits = match_tabs(text, tabs, front, START_PAGE);
        self.lib.set_tab_hits(hits);
        self.follow_overlay(Instant::now());
    }

    // ---- the centered address bar (Ctrl+L, PR 13) ----

    /// The centered bar now.
    pub fn omni(&self) -> Omni {
        self.win.omni
    }

    /// Ctrl+L: the centered bar opens over the page (its still), the page's address selected in it. Open already,
    /// it stays and its text is selected again: the text typed, the list and the row the arrows picked stay.
    pub fn open_omni(&mut self) -> Vec<UiAct> {
        if self.active().is_none() {
            return Vec::new();
        }
        if self.win.omni == Omni::Open {
            return vec![UiAct::SelectOmni];
        }
        // The inline field's list and the menus close; the pages over the page area stay under the bar.
        self.lib.end_suggest();
        self.close_menu();
        self.close_bookmark_menu();
        self.drop_pick();
        self.win.quick = Omni::Closed;
        self.win.home_edit = None;
        self.win.omni = Omni::Open;
        // Its list starts with the recent pages and the bookmarks (the field holds the page's address, selected, not
        // typed text).
        let front = self.front_address();
        self.lib_win = self.win_id;
        self.lib.recent(&front);
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusOmni]
    }

    /// The address of the page in front (its committed one when there is one), left out of the recent pages.
    fn front_address(&self) -> String {
        let p = self.page();
        if p.committed.is_empty() {
            p.url.clone()
        } else {
            p.committed.clone()
        }
    }

    /// Who takes the keys for what is in front now (see `focus_under_omni`).
    pub fn focus_in_front(&self) -> UiAct {
        self.focus_under_omni()
    }

    /// Where the keys go once the centered bar is gone: the page open over the page area (history, shield,
    /// extensions, downloads), else the tab in front's page, or the toolbar field for a blank tab.
    /// While F11 hides the field, the page takes them: the field's stand-in is the bar itself, which would open again.
    pub(super) fn focus_under_omni(&self) -> UiAct {
        match self.focus_front() {
            UiAct::FocusAddress if self.win.browser_full => UiAct::FocusPage,
            act => act,
        }
    }

    /// Escape, a click outside it, or Enter: the centered bar closes. `fade`: it fades out over the still first
    /// (the window calls [`Shell::finish_omni`] when the fade is over); else the page comes back live now.
    pub fn close_omni(&mut self, fade: bool) -> Vec<UiAct> {
        if self.win.omni != Omni::Open {
            return Vec::new();
        }
        self.lib.end_suggest();
        // What was typed in the bar goes with it: the toolbar field shows the page's name, untouched.
        self.win.typed_over_page = false;
        self.win.omni = Omni::Closing;
        if fade {
            return Vec::new();
        }
        self.finish_omni()
    }

    /// The centered bar's fade is over: the page comes back live, and what is in front takes the keys (an open
    /// history, shield, extensions or downloads page, else the page, or the toolbar field for a blank tab; see
    /// `focus_under_omni`). Nothing when it was opened
    /// again (or closed another way) in the meantime.
    pub fn finish_omni(&mut self) -> Vec<UiAct> {
        if self.win.omni != Omni::Closing {
            return Vec::new();
        }
        self.win.omni = Omni::Closed;
        self.follow_overlay(Instant::now());
        vec![self.focus_under_omni()]
    }

    /// Enter in the centered bar: the row the arrows picked (an open tab comes to the front), else the text, as
    /// the inline field's Enter. A refused text keeps the bar open.
    pub fn submit_omni(&mut self, text: &str, fade: bool) -> Vec<UiAct> {
        if self.win.omni != Omni::Open {
            return Vec::new();
        }
        let picked = self.lib.selected().and_then(|i| self.lib.pick(i));
        if let Some(acts) = self.home_typed(picked.clone(), text, fade) {
            return acts;
        }
        if let Some(Picked::Tab(id)) = picked {
            return self.switch_from_omni(&id);
        }
        if !self.submit_address(text) {
            return Vec::new();
        }
        // A page tab that went somewhere is a new tab in front: the bar closed with the front change.
        if self.win.omni == Omni::Closed {
            return vec![self.focus_front()];
        }
        self.close_omni(fade)
    }

    /// A click on the row at `index` of the centered bar's list.
    pub fn pick_omni(&mut self, index: usize, fade: bool) -> Vec<UiAct> {
        let picked = self.lib.pick(index);
        if picked.is_some()
            && let Some(acts) = self.home_typed(picked.clone(), "", fade)
        {
            return acts;
        }
        match picked {
            Some(Picked::Tab(id)) => self.switch_from_omni(&id),
            Some(Picked::Url(url)) => {
                self.lib.end_suggest();
                if let (Some(url), Some(id)) =
                    (from_records(&url), self.active().map(str::to_string))
                {
                    self.go_to(&id, &url);
                }
                self.close_omni(fade)
            }
            None => Vec::new(),
        }
    }

    /// "Switch to tab": the bar closes at once and the tab comes to the front (its page, live, takes the keys).
    fn switch_from_omni(&mut self, id: &str) -> Vec<UiAct> {
        self.lib.end_suggest();
        self.win.omni = Omni::Closed;
        let acts = self.pick(id);
        // `pick` brought it to the front (which ends the bar's still); a tab gone since gives nothing.
        self.follow_overlay(Instant::now());
        if acts.is_empty() {
            vec![self.focus_under_omni()]
        } else {
            acts
        }
    }

    /// The address field let the keys go (or Enter, or Escape): the suggestions close.
    pub fn end_suggest(&mut self) {
        if self.lib.suggesting() {
            self.lib.end_suggest();
            self.follow_overlay(Instant::now());
        } else {
            self.lib.end_suggest();
        }
    }

    /// The toolbar field shows the page again (Escape in it, or it lost the keys with the centered bar closed): what
    /// was typed is dropped, so Enter on an internal page's name is its name once more.
    pub fn address_reset(&mut self) {
        self.win.typed_over_page = false;
    }

    /// The arrow keys in the address field: the suggestion picked moves.
    pub fn suggest_move(&mut self, delta: i32) {
        self.lib.move_selection(delta);
    }

    /// A click on the suggestion at `index`: the page in front goes there.
    pub fn pick_suggestion(&mut self, index: usize) -> Vec<UiAct> {
        let url = match self.lib.pick(index) {
            Some(Picked::Url(url)) => url,
            Some(Picked::Tab(id)) => {
                self.end_suggest();
                let acts = self.pick(&id);
                return if acts.is_empty() {
                    vec![UiAct::FocusPage]
                } else {
                    acts
                };
            }
            None => return Vec::new(),
        };
        self.end_suggest();
        let Some(url) = from_records(&url) else {
            return vec![UiAct::FocusPage];
        };
        match self.active().map(str::to_string) {
            Some(id) => {
                self.go_to(&id, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }
}
