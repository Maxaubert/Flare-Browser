//! Rooms: named sets of tabs of one window, one of them in front (docs/rooms.md). A window with no rooms has none of
//! this. The room in front lives in the [`TabModel`]'s own fields, so all that asks for "the tabs" sees that room only;
//! the others wait beside it, each with its order, pins, splits, tab in front and used list.

use crate::model::{Closed, TabModel};
use crate::split::Node;
use crate::tabs::{PageTab, Place, TabState, pinned_count};

/// Most rooms "New room" makes in a window. Rooms that come from elsewhere (a closed window, an older session) are
/// all kept.
pub const MAX_ROOMS: usize = 12;
/// The colours a room can have (the window draws them, `rooms_glue`).
pub const COLOURS: u8 = 6;
/// The longest name kept, in characters.
pub const NAME_MAX: usize = 40;

/// What the person sees of a room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// Under [`COLOURS`].
    pub colour: u8,
}

/// A name as kept: one line with no control characters, at most [`NAME_MAX`] characters. None: nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cut: String = line.trim().chars().take(NAME_MAX).collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| cut.to_string())
}

/// `label` for a room beside the ones of `taken`: a name one of them has gets the next free number ("Room 1" is then
/// "Room 3", "Work" is "Work 2"), and a colour no one has while there is one. Else it stays as it is, its colour too.
pub(crate) fn unlike(label: Label, taken: &[Label]) -> Label {
    let has = |name: &str| taken.iter().any(|l| l.name == name);
    if !has(&label.name) {
        return label;
    }
    let cut = label.name.rsplit_once(' ').filter(|(_, n)| {
        // Not a year: "Trip 2026" is "Trip 2026 2".
        n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit())
    });
    let base = cut.map_or(label.name.as_str(), |(base, _)| base);
    // Room for the space and the number.
    let base: String = base.chars().take(NAME_MAX - 5).collect();
    let name = (2..)
        .map(|n| format!("{} {n}", base.trim_end()))
        .find(|n| !has(n))
        .unwrap_or_default();
    let free = (0..COLOURS).find(|c| taken.iter().all(|l| l.colour != *c));
    Label {
        name,
        colour: free.unwrap_or(label.colour),
    }
}

/// The tabs of a room that is not in front.
#[derive(Clone, Debug, Default)]
pub struct Parked {
    pub(crate) state: TabState,
    pub(crate) mru: Vec<String>,
    pub(crate) splits: Vec<Node<String>>,
}

#[derive(Clone, Debug)]
pub struct Room {
    id: u32,
    pub label: Label,
    /// None: this is the room in front.
    pub(crate) parked: Option<Parked>,
}

impl Room {
    /// Its number: no other room of the window has or had it. The room in front gets a new one when another room's
    /// tabs join it, so a list made before is known to be old.
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn is_front(&self) -> bool {
        self.parked.is_none()
    }
}

/// A room given up by one window for another ([`TabModel::take_rooms`]).
#[derive(Clone, Debug)]
pub struct TakenRoom {
    pub label: Label,
    set: Parked,
}

impl TakenRoom {
    /// Lets go of the tab `id`.
    pub fn drop_tab(&mut self, id: &str) {
        let mut m = TabModel::default();
        m.swap_set(&mut self.set);
        m.close(id);
        m.swap_set(&mut self.set);
    }
}

impl TabModel {
    /// The window's rooms in order. Empty: it has none, and else exactly one is in front.
    pub fn rooms(&self) -> &[Room] {
        &self.rooms
    }

    pub fn has_rooms(&self) -> bool {
        !self.rooms.is_empty()
    }

    /// The place of the room in front.
    pub fn front_room(&self) -> Option<usize> {
        self.rooms.iter().position(Room::is_front)
    }

    /// The place of the room that has the number `id`.
    pub fn room_at(&self, id: u32) -> Option<usize> {
        self.rooms.iter().position(|r| r.id == id)
    }

    /// The tabs of the room `k`.
    pub fn room_tabs(&self, k: usize) -> &[PageTab] {
        match self.rooms.get(k) {
            Some(Room {
                parked: Some(p), ..
            }) => &p.state.tabs,
            Some(_) => self.tabs(),
            None => &[],
        }
    }

    /// The tab in front of the room `k`, and its splits.
    pub fn room_view(&self, k: usize) -> (Option<&str>, &[Node<String>]) {
        match self.rooms.get(k) {
            Some(Room {
                parked: Some(p), ..
            }) => (p.state.active_id.as_deref(), &p.splits),
            Some(_) => (self.active(), self.splits()),
            None => (None, &[]),
        }
    }

    /// The hidden room that has the tab `id`.
    fn hidden_in(&self, id: &str) -> Option<usize> {
        self.rooms.iter().position(|r| {
            (r.parked.as_ref()).is_some_and(|p| p.state.tabs.iter().any(|t| t.id == id))
        })
    }

    /// The tab `id` is in a room that is not in front.
    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden_in(id).is_some()
    }

    /// Every tab of the window: the room in front first, then the others in order.
    pub fn all_tabs(&self) -> impl Iterator<Item = &PageTab> {
        let hidden = self.rooms.iter().filter_map(|r| r.parked.as_ref());
        (self.state.tabs.iter()).chain(hidden.flat_map(|p| p.state.tabs.iter()))
    }

    pub fn all_ids(&self) -> Vec<String> {
        self.all_tabs().map(|t| t.id.clone()).collect()
    }

    /// The tab `id` of any room.
    pub fn get_any(&self, id: &str) -> Option<&PageTab> {
        self.all_tabs().find(|t| t.id == id)
    }

    /// The set in front and `p` change places.
    fn swap_set(&mut self, p: &mut Parked) {
        std::mem::swap(&mut self.state, &mut p.state);
        std::mem::swap(&mut self.mru, &mut p.mru);
        std::mem::swap(&mut self.splits, &mut p.splits);
    }

    /// Runs `f` with the tabs of the room `k` as the model's tabs. The room in front stays in front, and a Ctrl walk
    /// in it goes on.
    pub fn in_room<T>(&mut self, k: usize, f: impl FnOnce(&mut Self) -> T) -> T {
        let Some(mut p) = self.rooms.get_mut(k).and_then(|r| r.parked.take()) else {
            return f(self);
        };
        // While `f` runs, the tabs of the room in front are in `p`: `f` sees none of them.
        let walk = self.walk.take();
        self.swap_set(&mut p);
        let r = f(self);
        self.swap_set(&mut p);
        self.walk = walk;
        self.rooms[k].parked = Some(p);
        r
    }

    /// Runs `f` in the hidden room of the tab `id`. None: the tab is in no hidden room.
    pub(crate) fn in_room_of<T>(&mut self, id: &str, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        let k = self.hidden_in(id)?;
        Some(self.in_room(k, f))
    }

    fn new_room(&mut self, label: Label, parked: Option<Parked>) -> Room {
        self.last_room += 1;
        Room {
            id: self.last_room,
            label,
            parked,
        }
    }

    fn labels(&self) -> Vec<Label> {
        self.rooms.iter().map(|r| r.label.clone()).collect()
    }

    /// The first "Room N" and the first colour that no room has, nor one of `coming`.
    fn free_label(&self, coming: &[Label]) -> Label {
        let taken = [&self.labels(), coming].concat();
        let name = (1..)
            .map(|n| format!("Room {n}"))
            .find(|n| taken.iter().all(|l| l.name != *n))
            .unwrap_or_default();
        let colour = (0..COLOURS)
            .find(|c| taken.iter().all(|l| l.colour != *c))
            .unwrap_or((self.rooms.len() % usize::from(COLOURS)) as u8);
        Label { name, colour }
    }

    /// The tabs now become the first room, when there are none. `coming`: the rooms to be added next, which keep
    /// their names.
    fn begin_rooms(&mut self, coming: &[Label]) {
        if self.rooms.is_empty() {
            let label = self.free_label(coming);
            let room = self.new_room(label, None);
            self.rooms.push(room);
        }
    }

    /// Adds an empty room at the end, not in front; the first one makes the tabs now a room too. None: there are
    /// [`MAX_ROOMS`].
    pub fn add_room(&mut self) -> Option<usize> {
        if self.rooms.len() >= MAX_ROOMS {
            return None;
        }
        self.begin_rooms(&[]);
        let label = self.free_label(&[]);
        let room = self.new_room(label, Some(Parked::default()));
        self.rooms.push(room);
        Some(self.rooms.len() - 1)
    }

    /// The rooms of a saved session, for a window that has none: `front` is the place of the one in front, the others
    /// are empty. Nothing with fewer than two.
    pub fn set_rooms(&mut self, labels: Vec<Label>, front: usize) {
        if self.has_rooms() || labels.len() < 2 || front >= labels.len() {
            return;
        }
        for (k, label) in labels.into_iter().enumerate() {
            let room = self.new_room(label, (k != front).then(Parked::default));
            self.rooms.push(room);
        }
    }

    /// The room `k` comes to the front, and the tiles with it. No tab is in front when it has none of its own. False: it
    /// is there already, or unknown.
    pub fn swap_room(&mut self, k: usize) -> bool {
        let Some(front) = self.front_room() else {
            return false;
        };
        self.commit_walk();
        let Some(mut p) = self.rooms.get_mut(k).and_then(|r| r.parked.take()) else {
            return false;
        };
        // The tiles are the window's, not a room's: a hidden room has none.
        let tiles = self.take_tiles();
        self.swap_set(&mut p);
        self.rooms[front].parked = Some(p);
        self.adopt_tiles(tiles);
        true
    }

    /// Moves the tab `id` to the end of its group in the room `k`, in front there. The room in front stays. None:
    /// nothing was done (a tile is in every room already).
    pub fn move_to_room(&mut self, id: &str, k: usize) -> Option<Closed> {
        let tab = self.get_any(id).filter(|t| !t.tile)?.clone();
        if k >= self.rooms.len() || self.room_tabs(k).iter().any(|t| t.id == id) {
            return None;
        }
        let closed = self.close(id)?;
        self.in_room(k, |m| m.insert(&tab, true));
        Some(closed)
    }

    /// The tab `id` of a hidden room comes to the front of the room in front. False: it is in no hidden room.
    pub fn bring_here(&mut self, id: &str) -> bool {
        let to = self.front_room();
        self.is_hidden(id) && to.is_some_and(|k| self.move_to_room(id, k).is_some())
    }

    /// Removes the room `k`; no tab closes. A hidden room's tabs join the room in front. For the room in front, the
    /// next room's tabs join it and it takes that room's name and colour. With one room left there are none.
    pub fn merge_room(&mut self, k: usize) -> bool {
        let Some(front) = self.front_room().filter(|_| k < self.rooms.len()) else {
            return false;
        };
        let gone = if k == front {
            (k + 1) % self.rooms.len()
        } else {
            k
        };
        if gone == front {
            self.rooms.clear();
            return true;
        }
        let room = self.rooms.remove(gone);
        let front = if gone < front { front - 1 } else { front };
        if k != gone {
            self.rooms[front].label = room.label;
        }
        self.last_room += 1;
        self.rooms[front].id = self.last_room;
        let p = room.parked.unwrap_or_default();
        let at = pinned_count(&self.state.tabs);
        let more = pinned_count(&p.state.tabs);
        let mut tabs = p.state.tabs;
        let rest = tabs.split_off(more);
        self.state.tabs.splice(at..at, tabs);
        self.state.tabs.extend(rest);
        if self.state.active_id.is_none() {
            self.state.active_id = p.state.active_id;
        }
        self.splits.extend(p.splits);
        self.mru.extend(p.mru);
        if self.rooms.len() < 2 {
            self.rooms.clear();
        }
        self.after_change();
        true
    }

    /// Gives up every room, the one in front too, and leaves the model empty (its window closes).
    pub fn take_rooms(&mut self) -> Vec<TakenRoom> {
        self.commit_walk();
        let mut here = Parked::default();
        self.swap_set(&mut here);
        let mut here = Some(here);
        (std::mem::take(&mut self.rooms).into_iter())
            .filter_map(|r| {
                Some(TakenRoom {
                    label: r.label,
                    set: r.parked.or_else(|| here.take())?,
                })
            })
            .collect()
    }

    /// Takes in another window's rooms, none in front. Two rooms never have one name after it.
    pub fn adopt_rooms(&mut self, rooms: Vec<TakenRoom>) {
        if rooms.is_empty() {
            return;
        }
        let coming: Vec<Label> = rooms.iter().map(|r| r.label.clone()).collect();
        self.begin_rooms(&coming);
        for (k, r) in rooms.into_iter().enumerate() {
            let taken = [&self.labels(), &coming[k + 1..]].concat();
            let label = if self.rooms.iter().any(|o| o.label.name == r.label.name) {
                unlike(r.label, &taken)
            } else {
                r.label
            };
            let room = self.new_room(label, Some(r.set));
            self.rooms.push(room);
        }
    }

    /// Adds an empty room with this name and colour, not in front (a saved one). The answer is its place.
    pub fn push_room(&mut self, label: Label) -> usize {
        self.begin_rooms(std::slice::from_ref(&label));
        let label = unlike(label, &self.labels());
        let room = self.new_room(label, Some(Parked::default()));
        self.rooms.push(room);
        self.rooms.len() - 1
    }

    pub fn set_label(&mut self, k: usize, label: Label) {
        if let Some(r) = self.rooms.get_mut(k) {
            r.label = label;
        }
    }

    /// The place of the room that has the tab `id`.
    pub fn room_of(&self, id: &str) -> Option<usize> {
        self.hidden_in(id)
            .or_else(|| self.front_room().filter(|_| self.index_of(id).is_some()))
    }

    /// Opens a tab at the end of the room `k` with an id of its own, in front there when it is the first.
    pub fn open_in_room(&mut self, k: usize) -> String {
        self.in_room(k, |m| m.open(&Place::End, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split::{Axis, Part, WHOLE};

    fn row(a: &str, b: &str) -> Node<String> {
        Node::Branch {
            axis: Axis::Row,
            parts: [a, b]
                .map(|t| Part {
                    size: WHOLE / 2,
                    node: Node::Pane(t.to_string()),
                })
                .into(),
        }
    }

    /// Room 1 (front): t1 pinned, t2 and t3 split, t2 in front. Room 2: t4 pinned, t5 and t6 split, t6 in front.
    fn two_rooms() -> TabModel {
        let mut m = TabModel::new();
        for _ in 0..3 {
            m.open(&Place::End, true);
        }
        m.set_pinned("t1", true);
        assert!(m.adopt_split(&row("t2", "t3")));
        m.pick("t2");
        assert_eq!(m.add_room(), Some(1));
        for _ in 0..3 {
            m.open_in_room(1);
        }
        m.in_room(1, |m| {
            m.set_pinned("t4", true);
            assert!(m.adopt_split(&row("t5", "t6")));
            m.pick("t6");
        });
        m
    }

    #[test]
    fn the_tiles_are_in_the_room_in_front_whichever_it_is() {
        let mut m = two_rooms();
        let tile = m.open(&Place::End, true);
        assert!(m.make_tile(&tile, false));
        assert!(m.swap_room(1));
        assert_eq!(m.ids(), [tile.as_str(), "t4", "t5", "t6"]);
        assert_eq!(m.active(), Some("t6"));
        assert!(m.mru().contains(&tile));
        // The room left behind has none, and the tab used last there is its front.
        assert!(m.room_tabs(0).iter().all(|t| !t.tile));
        assert_eq!(m.room_view(0).0, Some("t2"));
        assert!(m.move_to_room(&tile, 0).is_none());
        assert!(m.swap_room(0));
        assert_eq!(m.ids(), [tile.as_str(), "t1", "t2", "t3"]);
        // A room with no tab of its own: the tiles are there, and none of them is in front.
        let k = m.add_room().expect("room");
        assert!(m.swap_room(k));
        assert_eq!((m.ids(), m.active()), (vec![tile.clone()], None));
        assert!(m.swap_room(0) && m.merge_room(1));
        assert_eq!(m.ids(), [tile.as_str(), "t1", "t4", "t2", "t3", "t5", "t6"]);
        assert_eq!(m.take_tiles().len(), 1);
        assert_eq!(m.tile_count(), 0);
    }

    #[test]
    fn the_first_new_room_names_the_tabs_there_are_and_does_not_switch() {
        let mut m = TabModel::new();
        m.open(&Place::End, true);
        assert!(!m.has_rooms() && m.front_room().is_none());
        assert_eq!(m.add_room(), Some(1));
        let names: Vec<&str> = m.rooms().iter().map(|r| r.label.name.as_str()).collect();
        assert_eq!(names, ["Room 1", "Room 2"]);
        assert_eq!(m.front_room(), Some(0));
        assert_eq!((m.ids().len(), m.room_tabs(1).len()), (1, 0));
        assert_ne!(m.rooms()[0].label.colour, m.rooms()[1].label.colour);
        while m.rooms().len() < MAX_ROOMS {
            assert!(m.add_room().is_some());
        }
        assert_eq!(m.add_room(), None);
    }

    #[test]
    fn a_switch_and_back_changes_nothing() {
        let mut m = two_rooms();
        let before = (m.ids(), m.mru().to_vec(), m.splits().to_vec());
        assert!(!m.swap_room(0) && !m.swap_room(9));
        assert!(m.swap_room(1));
        assert_eq!(m.ids(), ["t4", "t5", "t6"]);
        assert_eq!(m.active(), Some("t6"));
        assert_eq!(m.pinned_count(), 1);
        assert!(m.in_front_split("t5"));
        assert!(m.is_hidden("t2") && !m.is_hidden("t6"));
        assert_eq!(m.get("t2"), None);
        assert!(m.get_any("t1").unwrap().pinned);
        assert!(m.swap_room(0));
        assert_eq!((m.ids(), m.mru().to_vec(), m.splits().to_vec()), before);
        assert_eq!(m.active(), Some("t2"));
    }

    #[test]
    fn a_hidden_rooms_changes_leave_the_front_alone() {
        let mut m = two_rooms();
        m.step(1);
        let front = m.active().map(str::to_string);
        let c = m.close("t6").unwrap();
        assert_eq!((c.front, c.front_changed), (front.clone(), false));
        assert!(m.walking(), "Ctrl is still held");
        assert_eq!(m.room_view(1), (Some("t5"), &[][..]));
        // A hidden page's popup stays with it.
        let new = m.open(&Place::After("t5".into()), false);
        assert_eq!(m.room_tabs(1).last().unwrap().id, new);
        assert_eq!(m.active(), front.as_deref());
        assert!(
            !m.insert(
                &PageTab {
                    id: "t5".into(),
                    ..PageTab::default()
                },
                true
            ),
            "it is in the window already"
        );
        // Its last tab goes: the room stays.
        for id in ["t4", "t5", &new] {
            m.close(id);
        }
        assert_eq!((m.rooms().len(), m.room_tabs(1).len()), (2, 0));
        assert!(m.close("t5").is_none());
    }

    #[test]
    fn a_tab_moves_to_a_room_and_is_in_front_there() {
        let mut m = two_rooms();
        let c = m.move_to_room("t2", 1).unwrap();
        assert!(c.front_changed);
        assert_eq!(m.active(), Some("t3"));
        assert!(m.splits().is_empty());
        assert_eq!(m.room_view(1).0, Some("t2"));
        assert!(m.move_to_room("t2", 1).is_none(), "it is there");
        assert!(m.move_to_room("t1", 7).is_none());
        // A pinned one stays pinned.
        m.move_to_room("t1", 1).unwrap();
        assert_eq!(m.room_tabs(1).iter().take_while(|t| t.pinned).count(), 2);
        // The other way.
        assert!(m.bring_here("t6"));
        assert_eq!(m.active(), Some("t6"));
        assert!(!m.bring_here("t6") && !m.bring_here("t99"));
        assert_eq!(m.all_ids().len(), 6);
    }

    #[test]
    fn a_removed_room_keeps_its_tabs() {
        let mut m = two_rooms();
        assert!(m.merge_room(1));
        assert!(!m.has_rooms());
        assert_eq!(m.ids(), ["t1", "t4", "t2", "t3", "t5", "t6"]);
        assert_eq!(m.active(), Some("t2"));
        assert_eq!((m.splits().len(), m.pinned_count()), (2, 2));
        assert_eq!(m.mru().len(), 6);
        assert!(!m.merge_room(0));
        // The room in front takes the next one's name and tabs.
        let mut m = two_rooms();
        m.add_room();
        m.rooms[1].label.name = "Work".into();
        assert!(m.merge_room(0));
        assert_eq!(m.rooms().len(), 2);
        assert_eq!(m.rooms()[0].label.name, "Work");
        assert_eq!((m.front_room(), m.ids().len()), (Some(0), 6));
        // The last in the list goes on to the first.
        m.swap_room(1);
        assert!(m.merge_room(1));
        assert_eq!((m.ids().len(), m.active().is_some()), (6, true));
        assert!(!m.has_rooms());
    }

    #[test]
    fn a_closing_windows_rooms_go_to_another() {
        let mut a = two_rooms();
        let mut b = TabModel::with_ids(a.id_source());
        let own = b.open(&Place::End, true);
        let mut taken = a.take_rooms();
        assert!(a.is_empty() && !a.has_rooms());
        taken[0].drop_tab("t3");
        b.adopt_rooms(taken);
        assert_eq!(b.rooms().len(), 3);
        assert_eq!((b.front_room(), b.active()), (Some(0), Some(own.as_str())));
        assert_eq!(b.room_view(1), (Some("t2"), &[][..]));
        assert_eq!(b.room_view(2).1.len(), 1);
        assert_eq!(b.all_ids().len(), 6);
        let mut nums: Vec<u32> = b.rooms().iter().map(Room::id).collect();
        nums.dedup();
        assert_eq!(nums.len(), 3);
    }

    /// The names and colours of the rooms.
    fn labels(m: &TabModel) -> Vec<(&str, u8)> {
        let rooms = m.rooms().iter();
        rooms
            .map(|r| (r.label.name.as_str(), r.label.colour))
            .collect()
    }

    #[test]
    fn rooms_that_come_never_share_a_name() {
        // A window with no rooms: its own tabs get the name that is free.
        let mut a = two_rooms();
        let mut b = TabModel::with_ids(a.id_source());
        b.open(&Place::End, true);
        b.adopt_rooms(a.take_rooms());
        assert_eq!(labels(&b), [("Room 3", 2), ("Room 1", 0), ("Room 2", 1)]);
        // One with the same default rooms: the ones that come give way.
        let mut a = two_rooms();
        a.add_room();
        a.rooms[2].label = Label {
            name: "Work".into(),
            colour: 0,
        };
        let mut b = TabModel::with_ids(a.id_source());
        b.open(&Place::End, true);
        b.add_room();
        b.adopt_rooms(a.take_rooms());
        assert_eq!(
            labels(&b),
            [
                ("Room 1", 0),
                ("Room 2", 1),
                ("Room 3", 2),
                ("Room 4", 3),
                ("Work", 0)
            ],
            "a name of its own keeps its colour"
        );
        b.push_room(Label {
            name: "Work".into(),
            colour: 0,
        });
        assert_eq!(labels(&b)[5], ("Work 2", 4));
        let one = |name: &str| Label {
            name: name.into(),
            colour: 0,
        };
        let long = "å".repeat(NAME_MAX);
        let got = unlike(one(&long), &[one(&long)]).name;
        assert!(got.ends_with(" 2") && got.chars().count() <= NAME_MAX);
        assert_eq!(
            unlike(one("Trip 2026"), &[one("Trip 2026")]).name,
            "Trip 2026 2"
        );
    }

    #[test]
    fn a_merge_gives_the_front_room_a_new_number() {
        for gone in [0, 1] {
            let mut m = two_rooms();
            m.add_room();
            let before: Vec<u32> = m.rooms().iter().map(Room::id).collect();
            assert!(m.merge_room(gone));
            assert!(!before.contains(&m.rooms()[0].id()));
            assert_eq!(m.rooms()[1].id(), before[2]);
        }
    }

    #[test]
    fn names_are_one_short_line() {
        assert_eq!(clean_name("  Work\n "), Some("Work".into()));
        assert_eq!(clean_name("a\tb"), Some("a b".into()));
        assert_eq!(clean_name(" \u{7} "), None);
        assert_eq!(clean_name(&"å".repeat(99)).unwrap().chars().count(), 40);
    }
}
