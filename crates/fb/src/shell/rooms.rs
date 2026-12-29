//! Rooms (docs/rooms.md): what the shell does when the person makes, picks, changes or removes one. The tab lists are
//! the model's ([`fb_tabs::rooms`]); a room that is not in front keeps its views, hidden, as any tab behind.

use fb_tabs::keymap::set_rooms_on;
use fb_tabs::restore::SavedRoom;
use fb_tabs::rooms::{COLOURS, TakenRoom, clean_name};

use super::*;

/// The rooms of a window that closes, and which of their tabs are the browser's own pages.
pub(super) type LeavingRooms = (Vec<TakenRoom>, Vec<(String, AppPage)>);

impl Shell {
    /// The rooms' keys are the app's while some window has rooms.
    pub(super) fn sync_rooms_on(&self) {
        let any = self.win.tabs.has_rooms() || self.parked.values().any(|w| w.tabs.has_rooms());
        set_rooms_on(any);
    }

    /// Settings > Tabs > New room: an empty room; the first one makes the tabs now a room too. The room in front stays.
    pub fn new_room(&mut self) -> bool {
        let made = !self.win.private && self.win.tabs.add_room().is_some();
        self.sync_rooms_on();
        made
    }

    /// The room `k` gets the name `name`. False (it keeps its own): nothing is left of the name.
    pub fn rename_room(&mut self, k: usize, name: &str) -> bool {
        let (Some(name), Some(room)) = (clean_name(name), self.win.tabs.rooms().get(k)) else {
            return false;
        };
        let label = fb_tabs::rooms::Label {
            name,
            ..room.label.clone()
        };
        self.win.tabs.set_label(k, label);
        true
    }

    pub fn set_room_colour(&mut self, k: usize, colour: u8) {
        if let Some(room) = self.win.tabs.rooms().get(k).filter(|_| colour < COLOURS) {
            let label = fb_tabs::rooms::Label {
                colour,
                ..room.label.clone()
            };
            self.win.tabs.set_label(k, label);
        }
    }

    /// Removes the room `k`: its tabs join the room in front.
    pub fn remove_room(&mut self, k: usize) {
        if self.room_busy() || !self.win.tabs.merge_room(k) {
            return;
        }
        self.win.room_switched = true;
        self.sync_panes();
        self.sync_rooms_on();
    }

    /// Removes the room `k` and closes its tabs (Ctrl+Shift+T brings one back). For the room in front the next room comes
    /// to the front, and the settings page, where this is asked, goes with the person.
    pub fn close_room(&mut self, k: usize) -> Vec<UiAct> {
        let rooms = self.win.tabs.rooms();
        let Some(id) = rooms.get(k).map(fb_tabs::rooms::Room::id) else {
            return Vec::new();
        };
        if self.room_busy() {
            return Vec::new();
        }
        let mut acts = Vec::new();
        if self.win.tabs.front_room() == Some(k) {
            let to = (k + 1) % rooms.len();
            let to_id = rooms[to].id();
            let settings = (self.active())
                .filter(|a| self.app_page_of(a) == Some(AppPage::Settings))
                .map(str::to_string);
            if let Some(page) = settings {
                self.move_to_room(&page, to_id);
            }
            acts = self.switch_room(to);
        }
        let hidden = |k: &usize| self.win.tabs.front_room() != Some(*k);
        let Some(k) = self.win.tabs.room_at(id).filter(hidden) else {
            return acts;
        };
        let tabs = self.win.tabs.room_tabs(k).iter();
        for tab in tabs.map(|t| t.id.clone()).collect::<Vec<_>>() {
            self.close_hidden(&tab);
        }
        self.remove_room(k);
        acts
    }

    /// The front list must not change under a held row, a held gap or a tab carried here.
    fn room_busy(&self) -> bool {
        self.holding() || self.win.incoming.is_some()
    }

    /// The room `k` comes to the front, as it was left. An empty one gets a new tab.
    pub fn switch_room(&mut self, k: usize) -> Vec<UiAct> {
        if self.room_busy() || self.win.tabs.front_room() == Some(k) {
            return Vec::new();
        }
        self.close_menu();
        self.close_tool_menu();
        self.end_full();
        let before = self.active().map(str::to_string);
        if !self.win.tabs.swap_room(k) {
            return Vec::new();
        }
        // No tab of its own: the tiles alone are not a page.
        if self.active().is_none() {
            if let Some(b) = before.as_deref()
                && self.win.find.open
                && self.has_view(b)
            {
                self.web.find(b, FindAsk::Stop);
            }
            self.new_start_tab(Place::End, true);
        } else {
            self.front_changed(before.as_deref());
        }
        // The two rooms' tabs have no order between them to slide along.
        self.win.switch = None;
        self.win.room_switched = true;
        vec![self.focus_front()]
    }

    /// The room `dir` places on, round the end.
    pub(super) fn step_room(&mut self, dir: i32) -> Vec<UiAct> {
        let n = self.win.tabs.rooms().len();
        match self.win.tabs.front_room() {
            Some(at) if dir > 0 => self.switch_room((at + 1) % n),
            Some(at) => self.switch_room((at + n - 1) % n),
            None => Vec::new(),
        }
    }

    /// The room that has the number `id` comes to the front.
    pub fn switch_room_id(&mut self, id: u32) -> Vec<UiAct> {
        let at = self.win.tabs.room_at(id);
        at.map(|k| self.switch_room(k)).unwrap_or_default()
    }

    /// The tab `id` goes to the room numbered `room`, in front there; the person stays. The last tab of the room in
    /// front is followed by a new one.
    pub fn move_to_room(&mut self, id: &str, room: u32) -> Vec<UiAct> {
        let Some(k) = self.win.tabs.room_at(room) else {
            return Vec::new();
        };
        if self.room_busy()
            || self.win.tabs.front_room() == Some(k)
            || self.win.tabs.get(id).is_none_or(|t| t.tile)
        {
            return Vec::new();
        }
        self.close_menu();
        if self.glance().is_some_and(|(_, owner)| owner == id) {
            self.close_glance();
        }
        if self.win.full.as_deref() == Some(id) {
            self.end_full();
        }
        // The new tab is in front before the move, so the move does not change the front.
        let last = !self.win.tabs.others_than(id);
        if last {
            self.new_start_tab(Place::End, true);
        }
        let before = self.active().map(str::to_string);
        let Some(closed) = self.win.tabs.move_to_room(id, k) else {
            return Vec::new();
        };
        if closed.front_changed {
            self.front_changed(before.as_deref());
            self.win.switch = None;
        }
        self.sync_panes();
        if closed.front_changed || last {
            vec![self.focus_front()]
        } else {
            Vec::new()
        }
    }

    /// Fronts the tab `id` of any room; its room comes to the front with it.
    pub fn go_to_tab(&mut self, id: &str) -> Vec<UiAct> {
        match self.win.tabs.room_of(id) {
            Some(k) if self.win.tabs.is_hidden(id) => {
                if self.room_busy() {
                    return Vec::new();
                }
                self.win.tabs.in_room(k, |m| m.pick(id));
                self.switch_room(k)
            }
            _ => self.pick(id),
        }
    }

    /// A tab of a room that is not in front closes by itself (`window.close()`, a link that was a file). Nothing on
    /// the screen changes, and its room stays, empty or not.
    pub(super) fn close_hidden(&mut self, id: &str) {
        let Some(k) = self.win.tabs.room_of(id) else {
            return;
        };
        let index = self.win.tabs.room_tabs(k).iter().position(|t| t.id == id);
        let pinned = self.win.tabs.get_any(id).is_some_and(|t| t.pinned);
        self.win.tabs.close(id);
        self.win.app_tabs.forget(id);
        let had_view = self.release_tab(id, index, pinned);
        self.perms.tab_closed(id);
        if self.glance_lingering.values().any(|(_, t)| t == id) {
            self.web.set_visible(id, false);
            self.web.set_muted(id, true);
        } else if had_view {
            self.web.close(id);
        }
    }

    /// A window with rooms has no tab in front (its last one went to another window): it gets a new one.
    pub fn refill(&mut self) {
        if self.active().is_none() && self.win.tabs.has_rooms() {
            self.new_start_tab(Place::End, true);
        }
    }

    /// The saved rooms of the selected window come back, asleep; its own tabs are there already.
    pub(super) fn restore_rooms(&mut self, saved: &[SavedRoom]) {
        if saved.is_empty() || self.ext.is_some() || self.win.private {
            return;
        }
        if !self.win.tabs.has_rooms() {
            let front = saved.iter().position(|r| r.front).unwrap_or(0);
            let labels = saved.iter().map(|r| r.label.clone()).collect();
            self.win.tabs.set_rooms(labels, front);
            for (k, r) in saved.iter().enumerate().filter(|(_, r)| !r.front) {
                self.fill_room(k, r);
            }
        } else {
            for r in saved.iter().filter(|r| !r.front) {
                let k = self.win.tabs.push_room(r.label.clone());
                self.fill_room(k, r);
            }
        }
        self.sync_rooms_on();
    }

    fn fill_room(&mut self, k: usize, saved: &SavedRoom) {
        let Some(front) = self.win.tabs.front_room() else {
            return;
        };
        let tabs = usable_tabs(&saved.tabs);
        let shown = self.active().map(str::to_string);
        // Only the lists change places: no view hides or shows.
        if self.win.tabs.swap_room(k) {
            self.adopt_saved(&tabs, saved.active, &saved.splits);
            self.win.tabs.swap_room(front);
            // A tile in front does not stay so through a change of rooms.
            if let Some(id) = shown {
                self.win.tabs.pick(&id);
            }
        }
    }

    /// The selected window closes and another one takes its rooms: every tab goes to sleep, and leaves the window.
    pub(super) fn park_rooms(&mut self) -> LeavingRooms {
        self.end_full();
        self.drop_hold();
        let ids = self.win.tabs.all_ids();
        let rooms = self.win.tabs.take_rooms();
        let mut pages = Vec::new();
        for id in ids {
            if let Some(page) = self.win.app_tabs.forget(&id) {
                pages.push((id, page));
                continue;
            }
            self.park_tab(&id);
        }
        (rooms, pages)
    }

    /// Puts the tab `id` to sleep, which left the list of the closing window for another one's.
    pub(super) fn park_tab(&mut self, id: &str) {
        // It still waited for the start's extensions: it sleeps at the address it was to open.
        if self.hold_tab.as_deref() == Some(id) {
            self.hold_tab = None;
            if let (Some(url), Some(p)) = (self.held_url.take(), self.pages.get_mut(id)) {
                p.url = url;
                p.committed.clear();
            }
        }
        if self.ext_tab.as_deref() == Some(id) {
            self.ext_tab = None;
        }
        self.perms.tab_closed(id);
        if self.win.shown.remove(id) {
            self.web.set_visible(id, false);
        }
        self.discard(id, None);
    }

    /// Takes in the rooms of a window that closed. A browser page this window has already is not taken twice.
    pub(super) fn take_in_rooms(&mut self, dest: WinId, (mut rooms, pages): LeavingRooms) {
        let back = self.win_id;
        if !self.select(dest) {
            return;
        }
        for (id, page) in pages {
            if !self.win.app_tabs.adopt(&id, page) {
                rooms.iter_mut().for_each(|r| r.drop_tab(&id));
                self.pages.remove(&id);
            }
        }
        self.win.tabs.adopt_rooms(rooms);
        self.say(Said::RoomsCame);
        self.select(back);
    }

    /// True once after the list became another room's.
    pub fn take_room_switched(&mut self) -> bool {
        std::mem::take(&mut self.win.room_switched)
    }

    /// The selected window's rooms, for the e2e.
    pub fn rooms_json(&self) -> serde_json::Value {
        let tabs = &self.win.tabs;
        (tabs.rooms().iter().enumerate())
            .map(|(k, r)| {
                let list: Vec<serde_json::Value> = (tabs.room_tabs(k).iter())
                    .map(|t| {
                        serde_json::json!({
                            "id": t.id,
                            "url": self.pages.get(&t.id).map_or("", |p| p.url.as_str()),
                            "pinned": t.pinned,
                            "sleep": self.sleep_level(&t.id).number(),
                            "view": self.has_view(&t.id),
                        })
                    })
                    .collect();
                serde_json::json!({
                    "id": r.id(), "name": r.label.name, "colour": r.label.colour, "front": r.is_front(),
                    "active": tabs.room_view(k).0, "tabs": list,
                })
            })
            .collect()
    }
}
