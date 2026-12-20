//! TabModel: the window's page tabs, the used list and the Ctrl walk (a lean take on Flare's
//! `flare-tabs/src/model.rs`, with no agents, remote tabs or settings tab). One object the UI thread owns;
//! the shell calls it. Ids are `t1`, `t2`, ... in the order tabs were made.

use crate::tab_mru::{Walk, start_walk, step_walk, sync_mru, touch_mru, walk_holds, walk_target};
use crate::tabs::{self, PageTab, Place, TabState};

/// What closing a tab did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    /// The tab in front now (None: the list is empty).
    pub front: Option<String>,
    /// The tab in front changed.
    pub front_changed: bool,
}

#[derive(Debug, Default)]
pub struct TabModel {
    state: TabState,
    mru: Vec<String>,
    walk: Option<Walk>,
    seq: u64,
}

impl TabModel {
    pub fn new() -> Self {
        Self::default()
    }

    fn new_id(&mut self) -> String {
        self.seq += 1;
        format!("t{}", self.seq)
    }

    pub fn tabs(&self) -> &[PageTab] {
        &self.state.tabs
    }

    pub fn ids(&self) -> Vec<String> {
        self.state.tabs.iter().map(|t| t.id.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.state.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.state.tabs.is_empty()
    }

    /// The tab in front.
    pub fn active(&self) -> Option<&str> {
        self.state.active_id.as_deref()
    }

    pub fn get(&self, id: &str) -> Option<&PageTab> {
        self.state.tabs.iter().find(|t| t.id == id)
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        tabs::index_of(&self.state.tabs, id)
    }

    pub fn pinned_count(&self) -> usize {
        tabs::pinned_count(&self.state.tabs)
    }

    /// The used list, most recent first.
    pub fn mru(&self) -> &[String] {
        &self.mru
    }

    /// A Ctrl walk is under way (Ctrl is held after a Ctrl+Tab).
    pub fn walking(&self) -> bool {
        self.walk.is_some()
    }

    /// The Ctrl walk as the switcher shows it: the used list as it was at the first press (most recent first) and
    /// the place the walk is at (the tab it landed on). None outside a walk.
    pub fn walk_view(&self) -> Option<(&[String], usize)> {
        self.walk.as_ref().map(|w| (w.list.as_slice(), w.at))
    }

    /// Opens a tab at `place`; `front` puts it in front. The answer is its id.
    pub fn open(&mut self, place: &Place, front: bool) -> String {
        let id = self.new_id();
        self.state = tabs::add_tab(&self.state, &id, place, front);
        self.after_change();
        id
    }

    /// Closes a tab. None when it is unknown. Closing the tab in front hands over to the tab used last before it
    /// (pick 9.4E-mru, as Firefox does); with none used before (a restore that has not settled), the right
    /// neighbour, else the left (`tabs::close_tab`).
    pub fn close(&mut self, id: &str) -> Option<Closed> {
        self.index_of(id)?;
        let before = self.state.active_id.clone();
        let used_last = (before.as_deref() == Some(id))
            .then(|| {
                self.mru
                    .iter()
                    .find(|t| t.as_str() != id && self.index_of(t).is_some())
                    .cloned()
            })
            .flatten();
        self.state = tabs::close_tab(&self.state, id);
        if let Some(next) = used_last {
            self.state = tabs::pick_tab(&self.state, &next);
        }
        self.after_change();
        Some(Closed {
            front: self.state.active_id.clone(),
            front_changed: self.state.active_id != before,
        })
    }

    /// Fronts a tab. True when the tab in front changed.
    pub fn pick(&mut self, id: &str) -> bool {
        let before = self.state.active_id.clone();
        self.state = tabs::pick_tab(&self.state, id);
        self.after_change();
        self.state.active_id != before
    }

    /// Ctrl+Tab (`dir` 1) and Ctrl+Shift+Tab (`dir` -1): a walk of the used list, taken as a snapshot at the
    /// first press and kept while Ctrl is held ([`TabModel::commit_walk`] ends it). True when the tab in
    /// front changed.
    pub fn step(&mut self, dir: i32) -> bool {
        let walk = match self.walk.take() {
            Some(w) => step_walk(&w, dir),
            None => {
                let ids = self.ids();
                let active = self.state.active_id.clone();
                let synced = sync_mru(&self.mru, &ids, active.as_deref());
                let list = match &active {
                    Some(a) => touch_mru(&synced, a),
                    None => synced,
                };
                let Some(w) = start_walk(&list) else {
                    return false;
                };
                step_walk(&w, dir)
            }
        };
        let target = walk_target(&walk).to_string();
        self.walk = Some(walk);
        let before = self.state.active_id.clone();
        self.state = tabs::pick_tab(&self.state, &target);
        self.after_change();
        self.state.active_id != before
    }

    /// Ctrl+PageDown and Ctrl+PageUp: the next or the previous tab in list order. True when the tab in front
    /// changed.
    pub fn step_in_order(&mut self, dir: i32) -> bool {
        let before = self.state.active_id.clone();
        self.state = tabs::step_tab(&self.state, dir);
        self.after_change();
        self.state.active_id != before
    }

    /// Ctrl released: the tab the walk landed on moves to the front of the used list.
    pub fn commit_walk(&mut self) {
        if let Some(w) = self.walk.take() {
            let target = walk_target(&w).to_string();
            if self.state.tabs.iter().any(|t| t.id == target) {
                self.mru = touch_mru(&self.mru, &target);
            }
        }
    }

    /// Ctrl+1..8 front that tab, Ctrl+9 the last one. False (the key is not taken) for 0 or past the last
    /// tab.
    pub fn jump(&mut self, n: usize) -> bool {
        let len = self.state.tabs.len();
        let at = match n {
            9 if len > 0 => len - 1,
            1..=8 if n <= len => n - 1,
            _ => return false,
        };
        let id = self.state.tabs[at].id.clone();
        self.pick(&id);
        true
    }

    /// Moves a tab in front of the slot `to` (in the list as it is now), inside its group.
    pub fn reorder(&mut self, id: &str, to: usize) {
        self.state.tabs = tabs::reorder_tabs(&self.state.tabs, id, to);
        self.after_change();
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        self.state = tabs::set_pinned(&self.state, id, pinned);
        self.after_change();
    }

    /// After every change: a walk that no longer matches the list ends, and outside a walk the tab in front
    /// leads the used list.
    fn after_change(&mut self) {
        let ids = self.ids();
        let active = self.state.active_id.clone();
        if let Some(w) = &self.walk
            && !walk_holds(w, &ids, active.as_deref())
        {
            self.walk = None;
        }
        if self.walk.is_none() {
            self.mru = sync_mru(&self.mru, &ids, active.as_deref());
            if let Some(a) = &active {
                self.mru = touch_mru(&self.mru, a);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> (TabModel, [String; 3]) {
        let mut m = TabModel::new();
        let a = m.open(&Place::End, true);
        let b = m.open(&Place::End, true);
        let c = m.open(&Place::End, true);
        (m, [a, b, c])
    }

    #[test]
    fn ids_count_up_and_a_new_tab_comes_to_the_front() {
        let (m, [a, b, c]) = three();
        assert_eq!([a.as_str(), b.as_str(), c.as_str()], ["t1", "t2", "t3"]);
        assert_eq!(m.active(), Some("t3"));
        assert_eq!(m.mru(), ["t3", "t2", "t1"]);
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn a_background_tab_does_not_take_the_front() {
        let (mut m, [a, ..]) = three();
        m.pick(&a);
        let x = m.open(&Place::After(a.clone()), false);
        assert_eq!(m.active(), Some(a.as_str()));
        assert_eq!(m.index_of(&x), Some(1));
        assert_eq!(m.mru()[0], a);
    }

    #[test]
    fn closing_says_who_is_in_front_now() {
        let (mut m, [a, b, c]) = three();
        m.pick(&b);
        let closed = m.close(&b).unwrap();
        assert_eq!(closed.front.as_deref(), Some(c.as_str()));
        assert!(closed.front_changed);
        let other = m.close(&a).unwrap();
        assert!(!other.front_changed);
        assert!(m.close("t99").is_none());
        let last = m.close(&c).unwrap();
        assert_eq!(last.front, None);
        assert!(m.is_empty());
        assert!(m.mru().is_empty());
    }

    #[test]
    fn closing_the_front_tab_returns_to_the_tab_used_last() {
        let (mut m, [a, b, c]) = three();
        // Used: c, b, a. Go to a, then to c: closing c returns to a, not to c's neighbour b.
        m.pick(&a);
        m.pick(&c);
        let closed = m.close(&c).unwrap();
        assert_eq!(closed.front.as_deref(), Some(a.as_str()));
        assert!(closed.front_changed);
        // A tab behind the front one closes: the front stays.
        let (mut m, [a, b2, _]) = three();
        m.pick(&a);
        let other = m.close(&b2).unwrap();
        assert!(!other.front_changed);
        assert_eq!(m.active(), Some(a.as_str()));
        let _ = b;
    }

    #[test]
    fn ctrl_tab_walks_the_used_list_and_the_release_commits() {
        let (mut m, [a, b, c]) = three();
        // Used: c, b, a. One press goes to b; holding on goes to a.
        assert!(m.step(1));
        assert_eq!(m.active(), Some(b.as_str()));
        assert!(m.walking());
        assert!(m.step(1));
        assert_eq!(m.active(), Some(a.as_str()));
        // The used list is not touched while Ctrl is held.
        assert_eq!(m.mru(), [c.as_str(), b.as_str(), a.as_str()]);
        m.commit_walk();
        assert!(!m.walking());
        assert_eq!(m.mru(), [a.as_str(), c.as_str(), b.as_str()]);
        // A fresh hold flips back to the tab used before.
        m.step(1);
        m.commit_walk();
        assert_eq!(m.active(), Some(c.as_str()));
        // Shift walks the other way, from the oldest.
        m.step(-1);
        assert_eq!(m.active(), Some(b.as_str()));
    }

    #[test]
    fn the_walk_view_names_the_list_and_the_place() {
        let (mut m, [a, b, c]) = three();
        assert_eq!(m.walk_view(), None);
        m.step(1);
        let (list, at) = m.walk_view().unwrap();
        assert_eq!(list, [c.as_str(), b.as_str(), a.as_str()]);
        assert_eq!(at, 1);
        m.step(1);
        assert_eq!(m.walk_view().unwrap().1, 2);
        m.step(-1);
        assert_eq!(m.walk_view().unwrap().1, 1);
        m.commit_walk();
        assert_eq!(m.walk_view(), None);
    }

    #[test]
    fn a_click_mid_walk_ends_the_walk() {
        let (mut m, [a, _, c]) = three();
        m.step(1);
        m.pick(&a);
        assert!(!m.walking());
        assert_eq!(m.mru()[0], a);
        // One tab: nothing to walk.
        let mut one = TabModel::new();
        one.open(&Place::End, true);
        assert!(!one.step(1));
        assert!(!one.walking());
        let _ = c;
    }

    #[test]
    fn order_steps_and_jumps() {
        let (mut m, [a, b, c]) = three();
        m.pick(&a);
        assert!(m.step_in_order(1));
        assert_eq!(m.active(), Some(b.as_str()));
        assert!(m.step_in_order(-1));
        assert!(m.step_in_order(-1));
        assert_eq!(m.active(), Some(c.as_str()));
        assert!(m.jump(1));
        assert_eq!(m.active(), Some(a.as_str()));
        assert!(m.jump(9));
        assert_eq!(m.active(), Some(c.as_str()));
        assert!(m.jump(2));
        assert_eq!(m.active(), Some(b.as_str()));
        assert!(!m.jump(4));
        assert!(!m.jump(0));
        assert!(!TabModel::new().jump(9));
    }

    #[test]
    fn reorder_and_pin_keep_the_groups() {
        let (mut m, [a, b, c]) = three();
        m.reorder(&c, 0);
        assert_eq!(m.ids(), [c.as_str(), a.as_str(), b.as_str()]);
        m.set_pinned(&b, true);
        assert_eq!(m.ids(), [b.as_str(), c.as_str(), a.as_str()]);
        assert_eq!(m.pinned_count(), 1);
        assert!(m.get(&b).unwrap().pinned);
        m.reorder(&a, 0);
        assert_eq!(m.ids(), [b.as_str(), a.as_str(), c.as_str()]);
        m.set_pinned(&b, false);
        assert_eq!(m.pinned_count(), 0);
    }
}
