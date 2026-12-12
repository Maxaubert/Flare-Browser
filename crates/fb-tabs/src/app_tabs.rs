//! The browser's own pages as tabs (Max, 2026-12-12: "also settings and other different things should open as tabs
//! when you click them"). A page such as Settings, History or Downloads lives in a tab of its own in the tab list,
//! one tab per page: opening it again switches to its tab. Which page a tab shows, and which tab opened it (the
//! tab its close goes back to), are kept here; the tab list itself is the [`TabModel`]'s, so these tabs pin, drag,
//! walk and close like any other.

use crate::model::TabModel;
use crate::tabs::Place;

/// One page tab: its tab id, its page and the tab that was in front when it was opened or last switched to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AppTab<K> {
    id: String,
    kind: K,
    opener: Option<String>,
}

/// What [`AppTabs::open_or_switch`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    /// The page's tab.
    pub id: String,
    /// The tab was made now (false: it was open already).
    pub made: bool,
    /// The tab in front changed (false: the page's tab was in front already).
    pub front_changed: bool,
}

/// The page tabs open now, by page kind `K` (one tab per kind).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppTabs<K> {
    tabs: Vec<AppTab<K>>,
}

impl<K> Default for AppTabs<K> {
    fn default() -> Self {
        Self { tabs: Vec::new() }
    }
}

impl<K: Copy + Eq> AppTabs<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The page the tab `id` shows; None for a web tab.
    pub fn kind_of(&self, id: &str) -> Option<K> {
        self.tabs.iter().find(|t| t.id == id).map(|t| t.kind)
    }

    /// The tab of the page `kind`, when it is open.
    pub fn id_of(&self, kind: K) -> Option<&str> {
        self.tabs
            .iter()
            .find(|t| t.kind == kind)
            .map(|t| t.id.as_str())
    }

    /// The tab that was in front when the page tab `id` was opened or last switched to.
    pub fn opener_of(&self, id: &str) -> Option<&str> {
        self.tabs
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.opener.as_deref())
    }

    /// Opens the page `kind` in front: its tab when it is open (one tab per page), else a new tab right after the
    /// tab in front (at the end with none). The tab that was in front is kept as the tab's opener.
    pub fn open_or_switch(&mut self, model: &mut TabModel, kind: K) -> Opened {
        let before = model.active().map(str::to_string);
        if let Some(id) = self.id_of(kind).map(str::to_string) {
            let changed = model.pick(&id);
            if changed && let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                t.opener = before;
            }
            return Opened {
                id,
                made: false,
                front_changed: changed,
            };
        }
        let place = before.clone().map_or(Place::End, Place::After);
        let id = model.open(&place, true);
        self.tabs.push(AppTab {
            id: id.clone(),
            kind,
            opener: before,
        });
        Opened {
            id,
            made: true,
            front_changed: true,
        }
    }

    /// The page tab `id` came to the front from the tab `from` (a click on its row, Ctrl+Tab, a close that landed
    /// on it): its close goes back there. Nothing for a web tab or when `from` is `id`.
    pub fn came_from(&mut self, id: &str, from: &str) {
        if id == from {
            return;
        }
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.opener = Some(from.to_string());
        }
    }

    /// Takes the tab `id` (already in the list) as the page `kind`'s, as a saved session brings it back. A second
    /// tab for a kind that has one is refused (false): one tab per page.
    pub fn adopt(&mut self, id: &str, kind: K) -> bool {
        if self.id_of(kind).is_some() || self.kind_of(id).is_some() {
            return false;
        }
        self.tabs.push(AppTab {
            id: id.to_string(),
            kind,
            opener: None,
        });
        true
    }

    /// The tab `id` closed (or became a web tab): it is no page tab any more. The answer is the page it showed.
    pub fn forget(&mut self, id: &str) -> Option<K> {
        let at = self.tabs.iter().position(|t| t.id == id)?;
        Some(self.tabs.remove(at).kind)
    }

    /// Where the front goes when the page tab `id`, in front, closes: its opener while that tab is still in the
    /// list (and is not `id`). None: the tab list's own rule (the right neighbour, else the left).
    pub fn return_to(&self, model: &TabModel, id: &str) -> Option<String> {
        let opener = self.opener_of(id)?;
        (opener != id && model.index_of(opener).is_some()).then(|| opener.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Page {
        Settings,
        History,
    }

    fn model(n: usize) -> TabModel {
        let mut m = TabModel::new();
        for _ in 0..n {
            m.open(&Place::End, true);
        }
        m
    }

    #[test]
    fn the_first_open_makes_a_tab_after_the_front_one_in_front() {
        let mut m = model(3);
        m.pick("t1");
        let mut a = AppTabs::new();
        let o = a.open_or_switch(&mut m, Page::Settings);
        assert_eq!(
            o,
            Opened {
                id: "t4".into(),
                made: true,
                front_changed: true
            }
        );
        assert_eq!(m.ids(), ["t1", "t4", "t2", "t3"]);
        assert_eq!(m.active(), Some("t4"));
        assert_eq!(a.kind_of("t4"), Some(Page::Settings));
        assert_eq!(a.kind_of("t1"), None);
        assert_eq!(a.opener_of("t4"), Some("t1"));
    }

    #[test]
    fn a_second_open_switches_to_the_one_tab_of_that_page() {
        let mut m = model(2);
        let mut a = AppTabs::new();
        let first = a.open_or_switch(&mut m, Page::Settings);
        m.pick("t1");
        let again = a.open_or_switch(&mut m, Page::Settings);
        assert_eq!(
            again,
            Opened {
                id: first.id.clone(),
                made: false,
                front_changed: true
            }
        );
        assert_eq!(m.len(), 3, "no second settings tab");
        assert_eq!(m.active(), Some(first.id.as_str()));
        // The opener is the tab it was switched to from, so its close goes back there.
        assert_eq!(a.opener_of(&first.id), Some("t1"));
    }

    #[test]
    fn opening_the_page_in_front_again_changes_nothing() {
        let mut m = model(1);
        let mut a = AppTabs::new();
        let first = a.open_or_switch(&mut m, Page::History);
        let again = a.open_or_switch(&mut m, Page::History);
        assert!(!again.made && !again.front_changed);
        assert_eq!(again.id, first.id);
        assert_eq!(a.opener_of(&first.id), Some("t1"), "the opener stays");
    }

    #[test]
    fn each_page_has_its_own_tab() {
        let mut m = model(1);
        let mut a = AppTabs::new();
        let s = a.open_or_switch(&mut m, Page::Settings);
        let h = a.open_or_switch(&mut m, Page::History);
        assert_ne!(s.id, h.id);
        assert_eq!(a.id_of(Page::Settings), Some(s.id.as_str()));
        assert_eq!(a.id_of(Page::History), Some(h.id.as_str()));
        // History was opened from the settings tab: it goes right after it.
        assert_eq!(m.ids(), ["t1", "t2", "t3"]);
        assert_eq!(a.opener_of(&h.id), Some(s.id.as_str()));
    }

    #[test]
    fn with_no_tab_the_page_tab_is_the_first() {
        let mut m = TabModel::new();
        let mut a = AppTabs::new();
        let o = a.open_or_switch(&mut m, Page::Settings);
        assert_eq!(m.ids(), std::slice::from_ref(&o.id));
        assert_eq!(a.opener_of(&o.id), None);
    }

    #[test]
    fn closing_goes_back_to_the_opener_while_it_is_open() {
        let mut m = model(3);
        m.pick("t1");
        let mut a = AppTabs::new();
        let o = a.open_or_switch(&mut m, Page::Settings);
        assert_eq!(a.return_to(&m, &o.id), Some("t1".to_string()));
        m.close("t1");
        assert_eq!(a.return_to(&m, &o.id), None, "the opener is gone");
    }

    #[test]
    fn forget_ends_the_page_tab_and_a_new_open_makes_a_new_tab() {
        let mut m = model(1);
        let mut a = AppTabs::new();
        let o = a.open_or_switch(&mut m, Page::Settings);
        m.close(&o.id);
        assert_eq!(a.forget(&o.id), Some(Page::Settings));
        assert_eq!(a.forget(&o.id), None);
        assert_eq!(a.kind_of(&o.id), None);
        let again = a.open_or_switch(&mut m, Page::Settings);
        assert!(again.made);
        assert_ne!(again.id, o.id);
    }

    #[test]
    fn adopt_takes_one_tab_per_page() {
        let mut m = model(3);
        let mut a = AppTabs::new();
        assert!(a.adopt("t2", Page::Settings));
        assert!(!a.adopt("t3", Page::Settings), "a second settings tab");
        assert!(!a.adopt("t2", Page::History), "a tab with a page already");
        assert_eq!(a.kind_of("t2"), Some(Page::Settings));
        m.pick("t1");
        let o = a.open_or_switch(&mut m, Page::Settings);
        assert_eq!(o.id, "t2");
        assert!(!o.made && o.front_changed);
    }
}
