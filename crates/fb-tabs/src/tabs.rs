//! The tab list as plain values (adapted from Flare's `flare-tabs/src/tabs.rs` to page tabs): every
//! function takes a state and gives the next one. Pinned tabs always come first; a move or a pin keeps
//! each tab inside its own group. Tiles (docs/tiles.md) are the first of the pinned tabs.

/// One page tab: its id and whether it is pinned. What the page says (address, title, icon) lives with
/// the app, which keeps it per tab id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageTab {
    pub id: String,
    pub pinned: bool,
    /// It is a tile: a tab with a home address, which the app keeps. A tile is always `pinned` too.
    pub tile: bool,
    /// A tile whose page nobody opened since the start or since it was closed. No close hands the front to it.
    pub cold: bool,
}

/// The tabs in order, and the one in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabState {
    pub tabs: Vec<PageTab>,
    pub active_id: Option<String>,
}

/// How many tabs are pinned (they are the first ones).
pub fn pinned_count(tabs: &[PageTab]) -> usize {
    tabs.iter().take_while(|t| t.pinned).count()
}

/// How many tabs are tiles (they are the first ones).
pub fn tile_count(tabs: &[PageTab]) -> usize {
    tabs.iter().take_while(|t| t.tile).count()
}

/// The place of the tab `id`.
pub fn index_of(tabs: &[PageTab], id: &str) -> Option<usize> {
    tabs.iter().position(|t| t.id == id)
}

/// Where a new tab goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// At the end of the list.
    End,
    /// Right after this tab (a page's pop-up beside the page that opened it). A pinned opener's pop-up
    /// goes first among the unpinned tabs. An unknown opener: at the end.
    After(String),
}

/// Adds an unpinned tab at `place`; `front` puts it in front.
pub fn add_tab(s: &TabState, id: &str, place: &Place, front: bool) -> TabState {
    let mut tabs = s.tabs.clone();
    let pinned = pinned_count(&tabs);
    let at = match place {
        Place::End => tabs.len(),
        Place::After(opener) => match index_of(&tabs, opener) {
            Some(i) => (i + 1).max(pinned),
            None => tabs.len(),
        },
    };
    tabs.insert(
        at,
        PageTab {
            id: id.to_string(),
            ..PageTab::default()
        },
    );
    TabState {
        tabs,
        active_id: if front || s.active_id.is_none() {
            Some(id.to_string())
        } else {
            s.active_id.clone()
        },
    }
}

/// Closing the tab in front hands over to its right neighbour, else its left. Unknown id: unchanged.
/// (Flare's rule.)
pub fn close_tab(s: &TabState, id: &str) -> TabState {
    let Some(at) = index_of(&s.tabs, id) else {
        return s.clone();
    };
    let mut tabs = s.tabs.clone();
    tabs.remove(at);
    if s.active_id.as_deref() != Some(id) {
        return TabState {
            tabs,
            active_id: s.active_id.clone(),
        };
    }
    // After the removal, `at` is the right neighbour and `at - 1` the left one.
    let next = tabs
        .get(at)
        .or_else(|| at.checked_sub(1).and_then(|i| tabs.get(i)));
    let active_id = next.map(|t| t.id.clone());
    TabState { tabs, active_id }
}

/// Fronts a tab. Unknown or already in front: unchanged.
pub fn pick_tab(s: &TabState, id: &str) -> TabState {
    let known = s.tabs.iter().any(|t| t.id == id);
    if !known || s.active_id.as_deref() == Some(id) {
        return s.clone();
    }
    TabState {
        tabs: s.tabs.clone(),
        active_id: Some(id.to_string()),
    }
}

/// The next tab in list order (`dir` 1) or the one before (`dir` -1). Wraps. Fewer than two tabs:
/// unchanged.
pub fn step_tab(s: &TabState, dir: i32) -> TabState {
    let len = s.tabs.len();
    if len < 2 {
        return s.clone();
    }
    let at = s
        .tabs
        .iter()
        .position(|t| Some(t.id.as_str()) == s.active_id.as_deref())
        .map_or(-1, |i| i as i64);
    let next = (at + i64::from(dir)).rem_euclid(len as i64) as usize;
    TabState {
        tabs: s.tabs.clone(),
        active_id: Some(s.tabs[next].id.clone()),
    }
}

/// Moves a tab. `to_index` is the slot in the CURRENT list to land in front of; the removed slot is
/// corrected for (Flare's rule). The tab stays inside its group: a tile among the tiles, a pinned tab among the
/// pinned ones, an unpinned one after them. Unknown id: a copy of the list.
pub fn reorder_tabs(tabs: &[PageTab], id: &str, to_index: usize) -> Vec<PageTab> {
    let mut next = tabs.to_vec();
    let Some(from) = index_of(&next, id) else {
        return next;
    };
    let moved = next.remove(from);
    let aim = if to_index > from {
        to_index - 1
    } else {
        to_index
    };
    let (tiles, pinned) = (tile_count(&next), pinned_count(&next));
    let at = if moved.tile {
        aim.min(tiles)
    } else if moved.pinned {
        aim.clamp(tiles, pinned)
    } else {
        aim.clamp(pinned, next.len())
    };
    next.insert(at, moved);
    next
}

/// Pins or unpins a tab. A pinned tab goes to the end of the pinned group, an unpinned one to the start
/// of the unpinned group; a tile is no tile then. Unknown id or no change: unchanged.
pub fn set_pinned(s: &TabState, id: &str, pinned: bool) -> TabState {
    let Some(from) = index_of(&s.tabs, id) else {
        return s.clone();
    };
    if s.tabs[from].pinned == pinned {
        return s.clone();
    }
    let mut tabs = s.tabs.clone();
    let mut moved = tabs.remove(from);
    moved.pinned = pinned;
    moved.tile = false;
    moved.cold = false;
    let at = pinned_count(&tabs);
    tabs.insert(at, moved);
    TabState {
        tabs,
        active_id: s.active_id.clone(),
    }
}

/// Makes a tab a tile, the last of them (`cold`: nobody opened it yet). Unknown id, or one already: unchanged.
pub fn set_tile(s: &TabState, id: &str, cold: bool) -> TabState {
    let Some(from) = index_of(&s.tabs, id).filter(|&i| !s.tabs[i].tile) else {
        return s.clone();
    };
    let mut tabs = s.tabs.clone();
    let mut moved = tabs.remove(from);
    moved.pinned = true;
    moved.tile = true;
    moved.cold = cold && s.active_id.as_deref() != Some(id);
    tabs.insert(tile_count(&tabs), moved);
    TabState {
        tabs,
        active_id: s.active_id.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(ids: &[&str], pinned: usize, active: &str) -> TabState {
        TabState {
            tabs: ids
                .iter()
                .enumerate()
                .map(|(i, id)| PageTab {
                    id: id.to_string(),
                    pinned: i < pinned,
                    ..PageTab::default()
                })
                .collect(),
            active_id: Some(active.to_string()),
        }
    }

    fn ids(s: &TabState) -> Vec<&str> {
        s.tabs.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn a_new_tab_goes_to_the_end_or_beside_its_opener() {
        let s = st(&["a", "b", "c"], 0, "a");
        let end = add_tab(&s, "x", &Place::End, true);
        assert_eq!(ids(&end), ["a", "b", "c", "x"]);
        assert_eq!(end.active_id.as_deref(), Some("x"));
        let beside = add_tab(&s, "x", &Place::After("a".into()), false);
        assert_eq!(ids(&beside), ["a", "x", "b", "c"]);
        assert_eq!(beside.active_id.as_deref(), Some("a"));
        let unknown = add_tab(&s, "x", &Place::After("zz".into()), false);
        assert_eq!(ids(&unknown), ["a", "b", "c", "x"]);
        // A pinned opener's pop-up is the first unpinned tab.
        let p = st(&["p1", "p2", "a"], 2, "p1");
        assert_eq!(
            ids(&add_tab(&p, "x", &Place::After("p1".into()), false)),
            ["p1", "p2", "x", "a"]
        );
        // The first tab of all is in front even when not asked.
        let first = add_tab(&TabState::default(), "x", &Place::End, false);
        assert_eq!(first.active_id.as_deref(), Some("x"));
    }

    #[test]
    fn closing_the_front_tab_hands_over_right_then_left() {
        let s = st(&["a", "b", "c"], 0, "b");
        assert_eq!(close_tab(&s, "b").active_id.as_deref(), Some("c"));
        let s = st(&["a", "b", "c"], 0, "c");
        assert_eq!(close_tab(&s, "c").active_id.as_deref(), Some("b"));
        let s = st(&["a", "b", "c"], 0, "a");
        let other = close_tab(&s, "c");
        assert_eq!(ids(&other), ["a", "b"]);
        assert_eq!(other.active_id.as_deref(), Some("a"));
        let last = close_tab(&st(&["a"], 0, "a"), "a");
        assert!(last.tabs.is_empty() && last.active_id.is_none());
        assert_eq!(close_tab(&s, "zz"), s);
    }

    #[test]
    fn pick_and_step_wrap() {
        let s = st(&["a", "b", "c"], 0, "a");
        assert_eq!(pick_tab(&s, "c").active_id.as_deref(), Some("c"));
        assert_eq!(pick_tab(&s, "zz"), s);
        assert_eq!(step_tab(&s, 1).active_id.as_deref(), Some("b"));
        assert_eq!(step_tab(&s, -1).active_id.as_deref(), Some("c"));
        let one = st(&["a"], 0, "a");
        assert_eq!(step_tab(&one, 1), one);
    }

    #[test]
    fn a_move_lands_in_front_of_its_slot_and_stays_in_its_group() {
        let tabs = st(&["a", "b", "c", "d"], 0, "a").tabs;
        let m = |id, to| {
            reorder_tabs(&tabs, id, to)
                .into_iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(m("a", 2), ["b", "a", "c", "d"]);
        assert_eq!(m("a", 4), ["b", "c", "d", "a"]);
        assert_eq!(m("d", 0), ["d", "a", "b", "c"]);
        assert_eq!(m("zz", 0), ["a", "b", "c", "d"]);
        let tabs = st(&["p1", "p2", "a", "b"], 2, "a").tabs;
        let m = |id, to| {
            reorder_tabs(&tabs, id, to)
                .into_iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        // An unpinned tab cannot pass above the pinned ones; a pinned one cannot leave them.
        assert_eq!(m("b", 0), ["p1", "p2", "b", "a"]);
        assert_eq!(m("p1", 4), ["p2", "p1", "a", "b"]);
        assert_eq!(m("p2", 0), ["p2", "p1", "a", "b"]);
    }

    #[test]
    fn tiles_stand_before_the_pinned_tabs_and_keep_to_themselves() {
        let s = st(&["p1", "a", "b"], 1, "b");
        let s = set_tile(&set_tile(&s, "b", true), "a", true);
        assert_eq!(ids(&s), ["b", "a", "p1"]);
        assert_eq!((tile_count(&s.tabs), pinned_count(&s.tabs)), (2, 3));
        // The one in front has its page; the other was never opened.
        assert_eq!((s.tabs[0].cold, s.tabs[1].cold), (false, true));
        assert_eq!(set_tile(&s, "a", true), s);
        let m = |id, to| {
            let ids = |t: PageTab| t.id;
            let moved = reorder_tabs(&s.tabs, id, to).into_iter();
            moved.map(ids).collect::<Vec<_>>()
        };
        assert_eq!(m("b", 3), ["a", "b", "p1"]);
        assert_eq!(m("p1", 0), ["b", "a", "p1"]);
        // No longer a tile: a normal tab, the first of them.
        let off = set_pinned(&s, "b", false);
        assert_eq!(ids(&off), ["a", "p1", "b"]);
        assert!(!off.tabs[2].tile && !off.tabs[2].pinned);
    }

    #[test]
    fn pinning_moves_a_tab_to_the_edge_of_its_new_group() {
        let s = st(&["p1", "a", "b", "c"], 1, "b");
        let pinned = set_pinned(&s, "c", true);
        assert_eq!(ids(&pinned), ["p1", "c", "a", "b"]);
        assert_eq!(pinned_count(&pinned.tabs), 2);
        assert_eq!(pinned.active_id.as_deref(), Some("b"));
        let unpinned = set_pinned(&pinned, "p1", false);
        assert_eq!(ids(&unpinned), ["c", "p1", "a", "b"]);
        assert_eq!(pinned_count(&unpinned.tabs), 1);
        assert_eq!(set_pinned(&s, "a", false), s);
        assert_eq!(set_pinned(&s, "zz", true), s);
    }
}
