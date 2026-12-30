//! TabModel: the window's page tabs, the used list and the Ctrl walk (a lean take on Flare's
//! `flare-tabs/src/model.rs`, with no agents, remote tabs or settings tab). One object the UI thread owns;
//! the shell calls it. Ids are `t1`, `t2`, ... in the order tabs were made, over all models that share one
//! [`Ids`] (one per window, one counter per app).

use std::cell::Cell;
use std::rc::Rc;

use crate::rooms::Room;
use crate::split::{Limits, MAX_PANES, Node, Rect, Refusal, Spot};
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

/// The app's one counter of tab ids. A clone counts on the same number, so no two windows give a tab the same id
/// (the engine keys its views by it).
#[derive(Clone, Debug, Default)]
pub struct Ids {
    last: Rc<Cell<u64>>,
    private: bool,
}

impl Ids {
    /// The same counter for a private window: its tabs' ids say so (`p12`, `fb_win::private`).
    pub fn private(&self) -> Self {
        Self {
            last: Rc::clone(&self.last),
            private: true,
        }
    }

    pub fn is_private(&self) -> bool {
        self.private
    }

    /// The next id: no tab of any window has it.
    pub fn next_id(&self) -> String {
        self.last.set(self.last.get() + 1);
        let first = if self.private {
            fb_win::private::PREFIX
        } else {
            't'
        };
        format!("{first}{}", self.last.get())
    }
}

#[derive(Debug, Default)]
pub struct TabModel {
    pub(crate) state: TabState,
    pub(crate) mru: Vec<String>,
    pub(crate) walk: Option<Walk>,
    ids: Ids,
    /// The split views. Each has 2 to [`MAX_PANES`] tabs; a tab is in one at most, is never pinned, and the
    /// tabs of one split stand next to each other in the list.
    pub(crate) splits: Vec<Node<String>>,
    /// The window's rooms (`rooms.rs`); the fields above are the one in front. Empty: it has none.
    pub(crate) rooms: Vec<Room>,
    /// The number of the last room made.
    pub(crate) last_room: u32,
}

impl TabModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// A model that takes its ids from `ids`.
    pub fn with_ids(ids: Ids) -> Self {
        Self {
            ids,
            ..Self::default()
        }
    }

    /// The counter this model takes its ids from: another window's model is made with it.
    pub fn id_source(&self) -> Ids {
        self.ids.clone()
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

    pub fn tile_count(&self) -> usize {
        tabs::tile_count(&self.state.tabs)
    }

    pub fn is_tile(&self, id: &str) -> bool {
        self.get_any(id).is_some_and(|t| t.tile)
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
        let id = self.ids.next_id();
        self.open_as(id, place, front)
    }

    /// An id for a view made ahead of its tab: no tab has it until [`TabModel::open_as`] gives it one.
    pub fn reserve_id(&self) -> String {
        self.ids.next_id()
    }

    /// [`TabModel::open`] with an id [`TabModel::reserve_id`] gave.
    pub fn open_as(&mut self, id: String, place: &Place, front: bool) -> String {
        // Beside a tab of a room that is not in front: in that room, which stays behind.
        if let Place::After(opener) = place
            && self.is_hidden(opener)
        {
            let opener = opener.clone();
            self.in_room_of(&opener, |m| m.open_as(id.clone(), place, front));
            return id;
        }
        // A tab opened beside a member of a split goes after the whole group.
        let after_group = match place {
            Place::After(opener) => self
                .split_at(opener)
                .and_then(|k| self.group(k))
                .and_then(|(_, end)| self.state.tabs.get(end - 1))
                .map(|t| Place::After(t.id.clone())),
            Place::End => None,
        };
        self.state = tabs::add_tab(
            &self.state,
            &id,
            after_group.as_ref().unwrap_or(place),
            front,
        );
        self.after_change();
        id
    }

    /// Takes in a tab that another window's model gave up ([`TabModel::close`]), at the end of its group; its id
    /// stays. `front` puts it in front. False when the id is in the list already.
    pub fn insert(&mut self, tab: &PageTab, front: bool) -> bool {
        let id = &tab.id;
        if self.get_any(id).is_some() {
            return false;
        }
        self.state = tabs::add_tab(&self.state, id, &Place::End, front);
        if tab.tile {
            self.state = tabs::set_tile(&self.state, id, tab.cold);
        } else if tab.pinned {
            self.state = tabs::set_pinned(&self.state, id, true);
        }
        self.after_change();
        true
    }

    /// Closes a tab. None when it is unknown. A pane of a split in front hands over to the pane used last (the
    /// split ends when one tab is left). Else closing the tab in front hands over to the tab used last before it
    /// (pick 9.4E-mru, as Firefox does); with none used before (a restore that has not settled), the right
    /// neighbour, else the left (`tabs::close_tab`). A tab of a room that is not in front closes there. The front
    /// never goes to a tile nobody opened: with only such ones left, no tab is in front.
    pub fn close(&mut self, id: &str) -> Option<Closed> {
        if self.is_hidden(id) {
            self.in_room_of(id, |m| m.close(id));
            return Some(Closed {
                front: self.state.active_id.clone(),
                front_changed: false,
            });
        }
        self.index_of(id)?;
        let before = self.state.active_id.clone();
        let used_last = (before.as_deref() == Some(id))
            .then(|| {
                self.mru
                    .iter()
                    .find(|t| t.as_str() != id && self.get(t).is_some_and(|t| !t.cold))
                    .cloned()
            })
            .flatten();
        // The front stays in the split: the other pane used last, else the first one.
        let used_last = match self.split_of(id) {
            Some(tree) if before.as_deref() == Some(id) => {
                let other = |t: &&String| t.as_str() != id && tree.contains(t);
                let first = tree.leaves().into_iter().find(other);
                self.mru.iter().find(other).or(first).cloned()
            }
            _ => used_last,
        };
        self.leave_split(id);
        self.state = tabs::close_tab(&self.state, id);
        if let Some(next) = used_last {
            self.state = tabs::pick_tab(&self.state, &next);
        } else if before.as_deref() == Some(id) {
            self.state.active_id = None;
        }
        self.after_change();
        Some(Closed {
            front: self.state.active_id.clone(),
            front_changed: self.state.active_id != before,
        })
    }

    // ---- tiles (docs/tiles.md) ----

    /// Makes a tab a tile, the last of them. It leaves its split. False: unknown, in a hidden room, or one already.
    /// `cold`: it has no page yet (a saved one).
    pub fn make_tile(&mut self, id: &str, cold: bool) -> bool {
        if self.get(id).is_none_or(|t| t.tile) {
            return false;
        }
        self.leave_split(id);
        self.state = tabs::set_tile(&self.state, id, cold);
        self.after_change();
        true
    }

    /// Closes the page of the tile `id`: the tab closes, and a new one that nobody opened stands in its place. The
    /// answer has that one's id.
    pub fn close_tile_page(&mut self, id: &str) -> Option<(Closed, String)> {
        let at = self.index_of(id).filter(|&i| self.state.tabs[i].tile)?;
        let closed = self.close(id)?;
        let new = PageTab {
            id: self.ids.next_id(),
            pinned: true,
            tile: true,
            cold: true,
        };
        let id = new.id.clone();
        self.state.tabs.insert(at, new);
        self.after_change();
        Some((closed, id))
    }

    /// A tab beside `id` has a page of its own, or is more than a tile nobody opened.
    pub fn others_than(&self, id: &str) -> bool {
        self.state.tabs.iter().any(|t| t.id != id && !t.cold)
    }

    /// Gives up the tiles (another room comes to the front, or the window closes). A tile in front hands over to the tab
    /// used last.
    pub fn take_tiles(&mut self) -> Vec<PageTab> {
        let n = self.tile_count();
        if n == 0 {
            return Vec::new();
        }
        let tiles: Vec<PageTab> = self.state.tabs.drain(..n).collect();
        self.mru.retain(|t| tiles.iter().all(|x| x.id != *t));
        if self.active().is_some_and(|a| self.index_of(a).is_none()) {
            let first = self.state.tabs.first().map(|t| &t.id);
            self.state.active_id = self.mru.first().or(first).cloned();
        }
        self.after_change();
        tiles
    }

    /// Takes in tiles after its own. The tab in front stays.
    pub fn adopt_tiles(&mut self, tiles: Vec<PageTab>) {
        let at = self.tile_count();
        self.state.tabs.splice(at..at, tiles);
        self.after_change();
    }

    /// Fronts a tab. True when the tab in front changed.
    pub fn pick(&mut self, id: &str) -> bool {
        let before = self.state.active_id.clone();
        self.state = tabs::pick_tab(&self.state, id);
        self.after_change();
        self.state.active_id != before
    }

    /// Ctrl+Tab (`dir` 1) and Ctrl+Shift+Tab (`dir` -1): a walk of the used list, taken as a snapshot at the
    /// first press and kept while Ctrl is held. The tab in front stays (Max, 2026-12-30: "if I hold, I should stay on
    /// whatever page I'm on"): [`TabModel::commit_walk`] brings the one the walk is at. False: nothing to walk.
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
        self.walk = Some(walk);
        true
    }

    /// Ctrl+PageDown and Ctrl+PageUp: the next or the previous tab in list order. True when the tab in front
    /// changed.
    pub fn step_in_order(&mut self, dir: i32) -> bool {
        let before = self.state.active_id.clone();
        self.state = tabs::step_tab(&self.state, dir);
        self.after_change();
        self.state.active_id != before
    }

    /// Ctrl released: the tab the walk is at comes to the front, and to the front of the used list. True when the tab in
    /// front changed.
    pub fn commit_walk(&mut self) -> bool {
        let Some(w) = self.walk.take() else {
            return false;
        };
        let target = walk_target(&w).to_string();
        self.state.tabs.iter().any(|t| t.id == target) && self.pick(&target)
    }

    /// The walk ends where it began: the tab in front stays.
    pub fn drop_walk(&mut self) {
        self.walk = None;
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

    /// Moves a tab in front of the slot `to` (in the list as it is now), inside its group. A tab of a split moved
    /// within the split's rows changes the order only; moved out of them, it leaves the split. A tab from outside
    /// cannot land between the tabs of a split: it goes to the nearer end of the group.
    /// Where a tab from another list would stand when its row is let go before row `row`: a pinned one stays in the
    /// pinned block, any other after it, and none between the rows of a split.
    pub fn landing_slot(&self, tab: &PageTab, row: usize) -> usize {
        let (tiles, block) = (self.tile_count(), self.pinned_count());
        if tab.tile {
            return row.min(tiles);
        }
        if tab.pinned {
            return row.clamp(tiles, block);
        }
        let mut to = row.clamp(block, self.len());
        for k in 0..self.splits.len() {
            if let Some((start, end)) = self.group(k)
                && start < to
                && to < end
            {
                to = if to - start <= end - to { start } else { end };
            }
        }
        to
    }

    pub fn reorder(&mut self, id: &str, to: usize) {
        let mut to = to;
        let own = self.split_at(id).and_then(|k| self.group(k));
        if !own.is_some_and(|(start, end)| (start..=end).contains(&to)) {
            self.leave_split(id);
            for k in 0..self.splits.len() {
                if let Some((start, end)) = self.group(k)
                    && start < to
                    && to < end
                {
                    to = if to - start <= end - to { start } else { end };
                }
            }
        }
        self.state.tabs = tabs::reorder_tabs(&self.state.tabs, id, to);
        self.after_change();
    }

    /// Pins or unpins a tab. A pinned tab leaves its split.
    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        if pinned {
            self.leave_split(id);
        }
        self.state = tabs::set_pinned(&self.state, id, pinned);
        self.after_change();
    }

    // ---- split view ----

    /// The split views, each a tree of tab ids.
    pub fn splits(&self) -> &[Node<String>] {
        &self.splits
    }

    /// The split the tab `id` is in.
    pub fn split_of(&self, id: &str) -> Option<&Node<String>> {
        self.split_at(id).map(|k| &self.splits[k])
    }

    fn split_at(&self, id: &str) -> Option<usize> {
        let id = id.to_string();
        self.splits.iter().position(|s| s.contains(&id))
    }

    /// The tab `id` is shown as a pane: it is in the same split as the tab in front (the front tab of a split
    /// too). False for a tab shown alone.
    pub fn in_front_split(&self, id: &str) -> bool {
        let id = id.to_string();
        self.active()
            .and_then(|a| self.split_of(a))
            .is_some_and(|s| s.contains(&id))
    }

    /// The places in the list the split `k` covers: the first and one past the last.
    fn group(&self, k: usize) -> Option<(usize, usize)> {
        let at: Vec<usize> = self
            .splits
            .get(k)?
            .leaves()
            .into_iter()
            .filter_map(|t| self.index_of(t))
            .collect();
        Some((*at.iter().min()?, at.iter().max()? + 1))
    }

    /// Takes `id` out of its split, if it is in one. Its place in the list is not changed.
    fn leave_split(&mut self, id: &str) {
        let Some(k) = self.split_at(id) else {
            return;
        };
        match self.splits[k].without(&id.to_string()) {
            Some(rest @ Node::Branch { .. }) => self.splits[k] = rest,
            _ => {
                self.splits.remove(k);
            }
        }
    }

    /// Moves `id` in the list to the place `at` gives, counted in the list without it.
    fn move_row(&mut self, id: &str, at: impl FnOnce(&Self) -> Option<usize>) {
        let Some(from) = self.index_of(id) else {
            return;
        };
        let row = self.state.tabs.remove(from);
        let at = at(self).unwrap_or(from).min(self.state.tabs.len());
        self.state.tabs.insert(at, row);
    }

    /// Puts the tab `added` at `spot` of the pane `target`, making a split when `target` is shown alone. `added`
    /// leaves any other split; in the target's own split it moves. Its row goes beside the target's (before it for
    /// left and top), or to that end of the group for an edge of the layout. The tab in front is not changed. On a
    /// refusal nothing changes.
    pub fn split_add(
        &mut self,
        target: &str,
        added: &str,
        spot: Spot,
        area: Rect,
        limits: Limits,
    ) -> Result<(), Refusal> {
        let (Some(a), Some(b)) = (self.get(target), self.get(added)) else {
            return Err(Refusal::Unknown);
        };
        if a.pinned || b.pinned {
            return Err(Refusal::Pinned);
        }
        let (target_id, added_id) = (target.to_string(), added.to_string());
        let alone = Node::Pane(target_id.clone());
        let next = self
            .split_of(target)
            .unwrap_or(&alone)
            .joined(&target_id, &added_id, spot, area, limits)?;
        let others: Vec<String> = next
            .leaves()
            .into_iter()
            .filter(|t| t.as_str() != added)
            .cloned()
            .collect();
        // A tab that moves within the target's split has its tree replaced whole (with `added` as its own
        // target, on an edge, the split could not be found again after leaving it).
        let same = self
            .split_at(target)
            .filter(|&k| self.splits[k].contains(&added_id));
        let k = same.or_else(|| {
            self.leave_split(added);
            self.split_at(target)
        });
        match k {
            Some(k) => self.splits[k] = next,
            None => self.splits.push(next),
        }
        self.move_row(added, |m| {
            let rows = others.iter().filter_map(|t| m.index_of(t));
            match spot {
                Spot::Beside(side) => m.index_of(target).map(|i| i + usize::from(!side.before())),
                Spot::Edge(side) if side.before() => rows.min(),
                Spot::Edge(_) => rows.max().map(|i| i + 1),
            }
        });
        self.after_change();
        Ok(())
    }

    /// Puts the tab `added` into the pane of `target`, which leaves the split and moves to just after the group.
    /// For a split that cannot take one more pane. `target` must be in a split.
    pub fn split_replace(&mut self, target: &str, added: &str) -> Result<(), Refusal> {
        let (Some(a), Some(b)) = (self.get(target), self.get(added)) else {
            return Err(Refusal::Unknown);
        };
        if a.pinned || b.pinned {
            return Err(Refusal::Pinned);
        }
        if target == added {
            return Err(Refusal::Same);
        }
        if self.split_at(target).is_none() {
            return Err(Refusal::Unknown);
        }
        self.leave_split(added);
        // Both were in one split of two: what is left is `added` alone, and no split.
        let mut rows = vec![added.to_string()];
        if let Some(k) = self.split_at(target) {
            self.splits[k].replace(&target.to_string(), &added.to_string());
            rows = self.splits[k].leaves().into_iter().cloned().collect();
        }
        self.move_row(added, |m| m.index_of(target));
        self.move_after(target, &rows);
        self.after_change();
        Ok(())
    }

    /// Moves `id` to just after the last of `rows`.
    fn move_after(&mut self, id: &str, rows: &[String]) {
        self.move_row(id, |m| {
            rows.iter()
                .filter_map(|t| m.index_of(t))
                .max()
                .map(|i| i + 1)
        });
    }

    /// Hands the pane of `old` over to `new` (a page tab that becomes a web tab): `new` takes its place in the
    /// layout and in the list, and takes the front when `old` had it. `old` stays in the list, in no split, for
    /// the caller to close. False (nothing done) when `old` is in no split.
    pub fn split_hand_over(&mut self, old: &str, new: &str) -> bool {
        if old == new || self.get(new).is_none() || self.split_at(old).is_none() {
            return false;
        }
        self.leave_split(new);
        let Some(k) = self.split_at(old) else {
            return false;
        };
        self.splits[k].replace(&old.to_string(), &new.to_string());
        self.move_row(new, |m| m.index_of(old));
        if self.active() == Some(old) {
            self.pick(new);
        }
        self.after_change();
        true
    }

    /// "Remove from split": the tab leaves and moves to just after the group. False when it is in no split.
    pub fn split_remove(&mut self, id: &str) -> bool {
        let Some(tree) = self.split_of(id) else {
            return false;
        };
        let rest: Vec<String> = tree
            .leaves()
            .into_iter()
            .filter(|t| t.as_str() != id)
            .cloned()
            .collect();
        self.leave_split(id);
        self.move_after(id, &rest);
        self.after_change();
        true
    }

    /// "Separate all": the split of `id` ends and its tabs stay as they stand. False when it is in no split.
    pub fn split_dissolve(&mut self, id: &str) -> bool {
        let found = self.split_at(id);
        if let Some(k) = found {
            self.splits.remove(k);
        }
        found.is_some()
    }

    /// Drags a gap of the split `id` is in ([`Node::resize`]).
    pub fn split_resize(
        &mut self,
        id: &str,
        path: &[usize],
        index: usize,
        delta: i32,
        area: Rect,
        limits: Limits,
    ) -> bool {
        self.split_at(id)
            .is_some_and(|k| self.splits[k].resize(path, index, delta, area, limits))
    }

    /// Equal sizes for one row or column of the split `id` is in ([`Node::equalize`]).
    pub fn split_equalize(&mut self, id: &str, path: &[usize], area: Rect, limits: Limits) -> bool {
        self.split_at(id)
            .is_some_and(|k| self.splits[k].equalize(path, area, limits))
    }

    /// Brings back a saved split, its leaves already renamed to tab ids. Unknown, pinned and already split tabs
    /// are left out; the rest are brought together at the first one's place, in list order. False (and nothing
    /// done) when fewer than two are left or there are more than [`MAX_PANES`].
    pub fn adopt_split(&mut self, tree: &Node<String>) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let kept = tree.filter_map(&mut |id: &String| {
            let ok = self.get(id).is_some_and(|t| !t.pinned)
                && self.split_at(id).is_none()
                && !seen.contains(id);
            if ok {
                seen.push(id.clone());
            }
            ok.then(|| id.clone())
        });
        let Some(kept) = kept else {
            return false;
        };
        if !(2..=MAX_PANES).contains(&seen.len()) {
            return false;
        }
        seen.sort_by_key(|id| self.index_of(id));
        for i in 1..seen.len() {
            self.move_after(&seen[i], &seen[i - 1..i]);
        }
        self.splits.push(kept);
        self.after_change();
        true
    }

    /// After every change: a walk that no longer matches the list ends, and outside a walk the tab in front
    /// leads the used list.
    pub(crate) fn after_change(&mut self) {
        let ids = self.ids();
        let active = self.state.active_id.clone();
        if let Some(t) = (self.state.tabs.iter_mut()).find(|t| Some(&t.id) == active.as_ref()) {
            t.cold = false;
        }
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
    use crate::split::Side;

    fn plain(id: &str) -> PageTab {
        PageTab {
            id: id.to_string(),
            ..PageTab::default()
        }
    }

    #[test]
    fn a_tile_stays_when_its_page_closes_and_is_nobodys_next() {
        let mut m = TabModel::new();
        let ids: Vec<String> = (0..3).map(|_| m.open(&Place::End, true)).collect();
        assert!(
            m.make_tile(&ids[0], true) && m.make_tile(&ids[1], true) && !m.make_tile(&ids[1], true)
        );
        assert_eq!((m.tile_count(), m.pinned_count()), (2, 2));
        // Two tiles behind that nobody opened: the last page of the window is the third tab.
        assert!(!m.others_than(&ids[2]));
        m.pick(&ids[0]);
        let (closed, new) = m.close_tile_page(&ids[0]).expect("a tile");
        assert_eq!(closed.front.as_deref(), Some(ids[2].as_str()));
        assert_eq!(m.ids(), [new.clone(), ids[1].clone(), ids[2].clone()]);
        assert!(m.get(&new).is_some_and(|t| t.tile && t.cold));
        // Opened, it takes the front back as any tab does.
        m.pick(&new);
        m.pick(&ids[2]);
        assert_eq!(m.close(&ids[2]).and_then(|c| c.front), Some(new.clone()));
        // Only tiles nobody opened are left: none of them comes to the front.
        let (closed, _) = m.close_tile_page(&new).expect("a tile");
        assert_eq!(closed.front, None);
        assert!(m.active().is_none() && m.len() == 2);
        assert!(m.close_tile_page("t99").is_none());
        // The next tab is in front, asked or not.
        let id = m.open(&Place::End, false);
        assert_eq!(m.active(), Some(id.as_str()));
    }

    #[test]
    fn a_tab_moves_to_another_model_with_its_id() {
        let ids = Ids::default();
        let mut a = TabModel::with_ids(ids.clone());
        let mut b = TabModel::with_ids(ids);
        let (one, two) = (a.open(&Place::End, true), a.open(&Place::End, true));
        let three = b.open(&Place::End, true);
        assert!(a.close(&two).is_some());
        assert!(b.insert(&plain(&two), true));
        assert!(!b.insert(&plain(&two), true));
        assert_eq!(a.ids(), [one]);
        assert_eq!(b.ids(), [three, two.clone()]);
        assert_eq!(b.active(), Some(two.as_str()));
        assert!(b.insert(
            &PageTab {
                pinned: true,
                ..plain("p")
            },
            false
        ));
        assert_eq!(b.ids()[0], "p");
        assert_eq!(b.active(), Some(two.as_str()));
    }

    fn three() -> (TabModel, [String; 3]) {
        let mut m = TabModel::new();
        let a = m.open(&Place::End, true);
        let b = m.open(&Place::End, true);
        let c = m.open(&Place::End, true);
        (m, [a, b, c])
    }

    #[test]
    fn two_models_on_one_counter_never_give_the_same_id() {
        let mut one = TabModel::new();
        let mut two = TabModel::with_ids(one.id_source());
        let ids = [
            one.open(&Place::End, true),
            two.open(&Place::End, true),
            one.open(&Place::End, true),
            two.open(&Place::End, true),
        ];
        assert_eq!(ids, ["t1", "t2", "t3", "t4"]);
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
        // The tab in front stays while Ctrl is held.
        assert!(m.step(1));
        assert_eq!(m.active(), Some(c.as_str()));
        assert!(m.walking());
        assert!(m.step(1));
        assert_eq!(m.active(), Some(c.as_str()));
        // The used list is not touched while Ctrl is held.
        assert_eq!(m.mru(), [c.as_str(), b.as_str(), a.as_str()]);
        assert!(m.commit_walk());
        assert_eq!(m.active(), Some(a.as_str()));
        assert!(!m.walking());
        assert_eq!(m.mru(), [a.as_str(), c.as_str(), b.as_str()]);
        // A fresh hold flips back to the tab used before.
        m.step(1);
        m.commit_walk();
        assert_eq!(m.active(), Some(c.as_str()));
        // Shift walks the other way, from the oldest.
        m.step(-1);
        m.commit_walk();
        assert_eq!(m.active(), Some(b.as_str()));
        // Walked round to where it began: nothing changed.
        m.step(1);
        m.step(-1);
        assert!(!m.commit_walk());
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

    #[test]
    fn a_row_from_another_list_keeps_to_its_block() {
        let (mut m, [a, _, _]) = three();
        m.set_pinned(&a, true);
        let pin = m.get(&a).cloned().unwrap();
        assert_eq!((m.landing_slot(&pin, 0), m.landing_slot(&pin, 9)), (0, 1));
        let tab = plain("x");
        assert_eq!((m.landing_slot(&tab, 0), m.landing_slot(&tab, 9)), (1, 3));
    }

    // ---- split view ----

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        w: 1600,
        h: 1000,
    };

    fn n<const N: usize>() -> (TabModel, [String; N]) {
        let mut m = TabModel::new();
        let ids = std::array::from_fn(|_| m.open(&Place::End, true));
        (m, ids)
    }

    fn add(m: &mut TabModel, target: &str, added: &str, spot: Spot) -> Result<(), Refusal> {
        let r = m.split_add(target, added, spot, AREA, Limits::default());
        check(m);
        r
    }

    fn right(m: &mut TabModel, target: &str, added: &str) {
        add(m, target, added, Spot::Beside(Side::Right)).unwrap();
    }

    /// The model's rules for splits and rooms, after any change.
    fn check(m: &TabModel) {
        check_front(m);
        if m.has_rooms() {
            assert!(m.rooms().len() > 1);
            assert_eq!(m.rooms().iter().filter(|r| r.is_front()).count(), 1);
        }
        let mut ids = m.all_ids();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), m.all_ids().len(), "a tab in two rooms");
        for p in m.rooms().iter().filter_map(|r| r.parked.clone()) {
            assert_eq!(p.state.active_id.is_none(), p.state.tabs.is_empty());
            assert_eq!(p.mru.len(), p.state.tabs.len());
            check_front(&TabModel {
                state: p.state,
                mru: p.mru,
                splits: p.splits,
                ..TabModel::default()
            });
        }
    }

    fn check_front(m: &TabModel) {
        let pinned = m.tabs().iter().filter(|t| t.pinned).count();
        assert_eq!(pinned, m.pinned_count(), "pinned tabs first");
        let mut seen: Vec<String> = Vec::new();
        for (k, s) in m.splits.iter().enumerate() {
            crate::split::assert_in_form(s);
            let leaves = s.leaves();
            assert!((2..=MAX_PANES).contains(&leaves.len()), "{s:?}");
            for t in &leaves {
                assert!(!seen.contains(*t), "{t} in two places");
                seen.push((*t).clone());
                assert!(!m.get(t).expect("a pane of a closed tab").pinned);
            }
            let (start, end) = m.group(k).unwrap();
            assert_eq!(end - start, leaves.len(), "apart: {:?}", m.ids());
        }
    }

    #[test]
    fn a_split_brings_its_tabs_together() {
        let (mut m, [a, b, c, d]) = n::<4>();
        m.pick(&a);
        right(&mut m, &a, &d);
        assert_eq!(m.ids(), [a.as_str(), d.as_str(), b.as_str(), c.as_str()]);
        assert_eq!(m.active(), Some(a.as_str()));
        add(&mut m, &a, &c, Spot::Beside(Side::Left)).unwrap();
        assert_eq!(m.ids(), [c.as_str(), a.as_str(), d.as_str(), b.as_str()]);
        add(&mut m, &a, &b, Spot::Edge(Side::Top)).unwrap();
        assert_eq!(m.ids(), [b.as_str(), c.as_str(), a.as_str(), d.as_str()]);
        assert!(m.in_front_split(&a) && m.in_front_split(&b));
        let e = m.open(&Place::End, false);
        assert_eq!(
            add(&mut m, &a, &e, Spot::Beside(Side::Left)),
            Err(Refusal::Full)
        );
        assert_eq!(m.index_of(&e), Some(4));
        assert!(!m.in_front_split(&e));
        // Another tab in front: no pane is shown.
        m.pick(&e);
        assert!(!m.in_front_split(&a));
    }

    #[test]
    fn a_member_moves_to_an_edge_of_its_own_split() {
        let (mut m, [a, b, c]) = n::<3>();
        right(&mut m, &a, &b);
        right(&mut m, &b, &c);
        add(&mut m, &a, &a, Spot::Edge(Side::Right)).unwrap();
        assert_eq!(m.splits().len(), 1);
        assert_eq!(m.split_of(&a).unwrap().leaves(), [&b, &c, &a]);
        assert_eq!(m.ids(), [&b, &c, &a].map(String::clone));
    }

    #[test]
    fn a_tab_from_another_split_leaves_it() {
        let (mut m, [a, b, c, d]) = n::<4>();
        right(&mut m, &a, &b);
        right(&mut m, &c, &d);
        assert_eq!(m.splits().len(), 2);
        right(&mut m, &a, &c);
        assert_eq!(m.splits().len(), 1);
        assert!(m.split_of(&d).is_none());
        assert_eq!(m.ids(), [a.as_str(), c.as_str(), b.as_str(), d.as_str()]);
    }

    #[test]
    fn pinned_and_unknown_tabs_are_refused_and_pinning_leaves_the_split() {
        let (mut m, [a, b, c]) = n::<3>();
        m.set_pinned(&c, true);
        let edge = Spot::Edge(Side::Left);
        assert_eq!(add(&mut m, &a, &c, edge), Err(Refusal::Pinned));
        assert_eq!(add(&mut m, &c, &a, edge), Err(Refusal::Pinned));
        assert_eq!(add(&mut m, &a, "t99", edge), Err(Refusal::Unknown));
        assert_eq!(
            add(&mut m, &a, &a, Spot::Beside(Side::Left)),
            Err(Refusal::Same)
        );
        right(&mut m, &a, &b);
        m.set_pinned(&b, true);
        check(&m);
        assert!(m.splits().is_empty());
        assert_eq!(m.ids(), [c.as_str(), b.as_str(), a.as_str()]);
    }

    #[test]
    fn closing_a_pane_keeps_the_front_in_the_split() {
        let (mut m, [a, b, c, d]) = n::<4>();
        right(&mut m, &a, &b);
        right(&mut m, &b, &c);
        // Used last: c, then d (outside the split), then b.
        for t in [&a, &b, &d, &c] {
            m.pick(t);
        }
        assert_eq!(m.close(&c).unwrap().front.as_deref(), Some(b.as_str()));
        check(&m);
        assert_eq!(m.split_of(&a).unwrap().leaves(), [&a, &b]);
        // The last pane but one closes: the split ends, the other pane is in front.
        assert_eq!(m.close(&b).unwrap().front.as_deref(), Some(a.as_str()));
        assert!(m.splits().is_empty());
        // A pane closed from behind leaves the front alone.
        right(&mut m, &a, &d);
        let e = m.open(&Place::End, true);
        assert!(!m.close(&a).unwrap().front_changed);
        assert!(m.splits().is_empty());
        assert_eq!(m.active(), Some(e.as_str()));
    }

    #[test]
    fn a_new_tab_goes_after_the_group() {
        let (mut m, [a, b, c]) = n::<3>();
        right(&mut m, &a, &b);
        let x = m.open(&Place::After(a.clone()), false);
        check(&m);
        assert_eq!(m.ids(), [a.as_str(), b.as_str(), x.as_str(), c.as_str()]);
    }

    #[test]
    fn moving_rows_keeps_a_group_together() {
        let (mut m, [a, b, c, d, e]) = n::<5>();
        right(&mut m, &b, &c);
        right(&mut m, &c, &d);
        let start = [&a, &b, &c, &d, &e].map(String::clone);
        assert_eq!(m.ids(), start);
        // From outside: never between the members, the nearer end instead.
        m.reorder(&a, 2);
        check(&m);
        assert_eq!(m.ids(), start);
        m.reorder(&a, 3);
        check(&m);
        assert_eq!(m.ids(), [&b, &c, &d, &a, &e].map(String::clone));
        m.reorder(&e, 1);
        check(&m);
        assert_eq!(m.ids()[0], e);
        // Inside the group's rows (its end too): the order only.
        m.reorder(&b, 4);
        check(&m);
        assert_eq!(m.ids(), [&e, &c, &d, &b, &a].map(String::clone));
        assert_eq!(m.split_of(&b).unwrap().leaves().len(), 3);
        // Past them: the tab leaves the split.
        m.reorder(&c, 5);
        check(&m);
        assert!(m.split_of(&c).is_none());
        assert_eq!(m.ids().last(), Some(&c));
        m.reorder(&b, 0);
        check(&m);
        assert!(m.splits().is_empty());
        assert_eq!(m.ids()[0], b);
    }

    #[test]
    fn remove_replace_and_separate() {
        let (mut m, [a, b, c, d]) = n::<4>();
        right(&mut m, &a, &b);
        right(&mut m, &b, &c);
        assert!(m.split_remove(&a));
        check(&m);
        assert_eq!(m.ids(), [&b, &c, &a, &d].map(String::clone));
        assert!(!m.split_remove(&a));
        // Replace: the new tab takes the pane, the old one goes after the group.
        m.split_replace(&b, &d).unwrap();
        check(&m);
        assert_eq!(m.split_of(&d).unwrap().leaves(), [&d, &c]);
        assert_eq!(m.ids(), [&d, &c, &b, &a].map(String::clone));
        assert_eq!(m.split_replace(&b, &a), Err(Refusal::Unknown));
        assert_eq!(m.split_replace(&d, &d), Err(Refusal::Same));
        // One pane onto the other of two: the split ends.
        m.split_replace(&d, &c).unwrap();
        check(&m);
        assert!(m.splits().is_empty());
        assert_eq!(m.ids(), [&c, &d, &b, &a].map(String::clone));
        right(&mut m, &c, &d);
        let order = m.ids();
        assert!(m.split_dissolve(&d));
        assert!(!m.split_dissolve(&d));
        assert!(m.splits().is_empty());
        assert_eq!(m.ids(), order);
    }

    #[test]
    fn a_gap_of_a_tabs_split_is_resized() {
        let (mut m, [a, b]) = n::<2>();
        assert!(!m.split_resize(&a, &[], 0, 10, AREA, Limits::default()));
        right(&mut m, &a, &b);
        assert!(m.split_resize(&b, &[], 0, 10, AREA, Limits::default()));
        check(&m);
        assert!(m.split_equalize(&a, &[], AREA, Limits::default()));
        check(&m);
    }

    #[test]
    fn a_saved_split_is_adopted_and_its_tabs_brought_together() {
        let (mut m, [a, b, c, d]) = n::<4>();
        m.set_pinned(&d, true);
        let row = |ids: &[&String]| Node::Branch {
            axis: crate::split::Axis::Row,
            parts: ids
                .iter()
                .map(|i| crate::split::Part {
                    size: 1,
                    node: Node::Pane((*i).clone()),
                })
                .collect(),
        };
        assert!(!m.adopt_split(&row(&[&a, &d])));
        assert!(!m.adopt_split(&row(&[&a, &a])));
        assert!(m.adopt_split(&row(&[&c, &d, &a])));
        check(&m);
        assert_eq!(m.ids(), [&d, &a, &c, &b].map(String::clone));
        // A tab already split is left out.
        assert!(!m.adopt_split(&row(&[&a, &b])));
    }

    #[test]
    fn many_tab_changes_keep_the_splits_in_order() {
        let mut m = TabModel::new();
        m.open(&Place::End, true);
        let mut seed = 11u64;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % n.max(1)
        };
        let sides = [Side::Left, Side::Right, Side::Top, Side::Bottom];
        let mut most = 0;
        for _ in 0..8000 {
            if m.is_empty() {
                m.open(&Place::End, true);
            }
            let (all, rooms) = (m.all_ids().len(), m.rooms().len());
            match roll(24) {
                0 if rooms < 4 => {
                    m.add_room();
                }
                1 | 2 => {
                    m.swap_room(roll(rooms));
                }
                3..=5 if rooms > 0 => {
                    let any = m.all_ids();
                    m.move_to_room(&any[roll(any.len())], roll(rooms));
                }
                6 => {
                    m.merge_room(roll(rooms + 1));
                }
                7 if rooms > 0 => {
                    let any = m.all_ids();
                    m.bring_here(&any[roll(any.len())]);
                }
                _ => {}
            }
            assert_eq!(m.all_ids().len(), all, "rooms never lose a tab");
            check(&m);
            if m.is_empty() {
                continue;
            }
            let ids = m.ids();
            let a = ids[roll(ids.len())].clone();
            let b = ids[roll(ids.len())].clone();
            let side = sides[roll(4)];
            match roll(10) {
                0 if ids.len() < 9 => {
                    m.open(&Place::After(a), roll(2) == 0);
                }
                1 if ids.len() > 3 => {
                    m.close(&a);
                }
                2 => m.reorder(&a, roll(ids.len() + 1)),
                3 => {
                    let pinned = m.get(&a).unwrap().pinned;
                    m.set_pinned(&a, !pinned);
                }
                4 | 5 => {
                    let spot = if roll(2) == 0 {
                        Spot::Beside(side)
                    } else {
                        Spot::Edge(side)
                    };
                    let _ = m.split_add(&a, &b, spot, AREA, Limits::default());
                }
                6 => {
                    let _ = m.split_replace(&a, &b);
                }
                7 => {
                    m.split_remove(&a);
                }
                8 => {
                    m.pick(&a);
                }
                _ => {
                    m.step(1);
                }
            }
            check(&m);
            most = m
                .splits()
                .iter()
                .map(|s| s.leaves().len())
                .fold(most, usize::max);
        }
        assert_eq!(most, MAX_PANES, "the walk reached a full split");
    }
}
