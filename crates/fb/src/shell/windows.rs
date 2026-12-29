//! Several windows (step 4 of the tab drag plan): making, listing and closing them, and moving a tab between two.

use fb_tabs::restore::{MAX_WINDOWS, SavedWindow, WindowPlace};

use super::*;

impl Shell {
    /// The window the calls act on now.
    pub fn selected(&self) -> WinId {
        self.win_id
    }

    /// Every window, oldest first.
    pub fn windows(&self) -> Vec<WinId> {
        let mut ids: Vec<WinId> = self.parked.keys().copied().collect();
        ids.push(self.win_id);
        ids.sort();
        ids
    }

    /// The window used last.
    pub fn front(&self) -> WinId {
        self.front
    }

    pub fn set_front(&mut self, id: WinId) {
        if self.state_of(id).is_some() {
            self.front = id;
            if !self.private_window(id) {
                self.front_normal = id;
            }
        }
    }

    pub(super) fn state_of(&self, id: WinId) -> Option<&WinState> {
        if id == self.win_id {
            Some(&self.win)
        } else {
            self.parked.get(&id)
        }
    }

    /// Runs `f` with the window of the tab `tab` selected, then goes back. None: no window has the tab.
    pub(super) fn in_window_of<T>(
        &mut self,
        tab: &str,
        f: impl FnOnce(&mut Self) -> T,
    ) -> Option<T> {
        let back = self.win_id;
        let win = self.window_of(tab)?;
        self.select(win);
        let r = f(self);
        self.select(back);
        Some(r)
    }

    /// The selected window's HWND: views opened while it is selected are made in it.
    pub fn set_window_handle(&mut self, hwnd: isize) {
        self.win.hwnd = hwnd;
        if hwnd != 0 {
            self.web.set_parent(hwnd);
        }
    }

    /// Where the window `id` stands now, for the saved session. True when that changed.
    pub fn set_window_place(&mut self, id: WinId, place: WindowPlace) -> bool {
        let w = if id == self.win_id {
            Some(&mut self.win)
        } else {
            self.parked.get_mut(&id)
        };
        w.is_some_and(|w| w.place.replace(place) != Some(place))
    }

    /// A new window with no tabs, not selected; `private` is for good. None: there are as many as a session keeps.
    pub fn new_window(&mut self, private: bool) -> Option<WinId> {
        if self.parked.len() + 1 >= MAX_WINDOWS {
            return None;
        }
        let mut w = if private {
            WinState::new(&self.ids.private())
        } else {
            WinState::new(&self.ids)
        };
        w.ui_scale = self.win.ui_scale;
        w.sidebar = self.win.sidebar;
        self.last_win += 1;
        let id = WinId(self.last_win);
        self.parked.insert(id, w);
        Some(id)
    }

    /// What the e2e reads of every window, oldest first: its tabs' addresses and the one in front.
    pub fn windows_json(&self) -> serde_json::Value {
        self.windows()
            .into_iter()
            .filter_map(|id| Some((id, self.state_of(id)?)))
            .map(|(id, w)| {
                let ids = w.tabs.ids();
                let urls: Vec<&str> = ids
                    .iter()
                    .map(|t| self.pages.get(t).map_or("", |p| p.url.as_str()))
                    .collect();
                serde_json::json!({
                    "id": id.0,
                    "tabs": urls,
                    "active": w.tabs.active().and_then(|a| w.tabs.index_of(a)),
                    "front": id == self.front,
                    "private": w.private,
                    "rooms": w.tabs.rooms().iter().map(|r| r.label.name.as_str()).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    /// Every window's tab ids, of every room.
    pub fn all_tab_ids(&self) -> Vec<String> {
        let mut ids = self.win.tabs.all_ids();
        for w in self.parked.values() {
            ids.extend(w.tabs.all_ids());
        }
        ids
    }

    /// Forgets a window that never got a tab (it could not be made).
    pub fn drop_empty_window(&mut self, id: WinId) {
        if self
            .parked
            .get(&id)
            .is_some_and(|w| w.tabs.active().is_none())
        {
            self.parked.remove(&id);
            // The saved window it was made for still waits for one.
            for (win, _) in &mut self.unopened {
                win.take_if(|w| *w == id);
            }
        }
    }

    /// A saved window is to come back in the window `id` (None: none could be made). The session keeps it until
    /// [`Shell::restore_window`] brought it back.
    pub fn hold_saved(&mut self, id: Option<WinId>, saved: &SavedWindow) {
        self.unopened.push((id, saved.clone()));
    }

    /// A saved window beside the front one comes back in the selected (new) window.
    pub fn restore_window(&mut self, saved: &SavedWindow, bounds: PhysRect) {
        let usable = (saved.tabs.iter())
            .chain(saved.rooms.iter().flat_map(|r| &r.tabs))
            .any(|t| AppPage::from_saved(&t.url).is_some() || restorable(&t.url).is_some());
        // Under the extension probe nothing is restored: the saved window stays as it is.
        if self.ext.is_none() {
            let here = Some(self.win_id);
            self.unopened.retain(|(id, _)| *id != here);
        }
        if usable && self.ext.is_none() {
            self.restore_tabs(
                (&saved.tabs, saved.active, saved.sidebar, &saved.splits),
                None,
                bounds,
            );
            self.restore_rooms(&saved.rooms);
        }
    }

    /// Closes the window `id`: its tabs join the closed list and their views go (before the window itself does). A
    /// window with rooms gives them all to another normal window instead, asleep.
    /// Another window is selected after. False: it is the only window, or unknown.
    pub fn close_window(&mut self, id: WinId) -> bool {
        if self.parked.is_empty() || !self.select(id) {
            return false;
        }
        let closed = self.hold_last_normal();
        self.end_private_downloads();
        self.clear_across();
        self.win.incoming = None;
        // Its new tab page made ahead goes with it: a view whose window went first is dead.
        self.drop_spare();
        self.drop_glance();
        self.close_glance_lingering(id);
        self.clear_leaves(id);
        self.close_menu();
        self.close_ext_popup("its window closed");
        let heir = self.normal_beside(id).filter(|_| closed.is_none());
        let mut tiles = Vec::new();
        if heir.is_some() && self.win.tabs.tile_count() > 0 {
            self.end_full();
            self.drop_hold();
            tiles = self.park_tiles();
        }
        let leaving = heir
            .filter(|_| self.win.tabs.has_rooms())
            .map(|w| (w, self.park_rooms()));
        for (index, tab) in self.win.tabs.all_ids().into_iter().enumerate() {
            let pinned = self.win.tabs.get_any(&tab).is_some_and(|t| t.pinned);
            if self.win.tabs.close(&tab).is_none() {
                continue;
            }
            self.win.app_tabs.forget(&tab);
            let had_view = self.release_tab(&tab, Some(index), pinned);
            self.perms.tab_closed(&tab);
            if had_view {
                self.web.close(&tab);
            }
        }
        // A closed tab still waiting on the screen goes with its window, not with the state dropped below.
        self.close_left_now();
        self.close_pages_quiet();
        let next = if self.front != id && self.parked.contains_key(&self.front) {
            Some(self.front)
        } else {
            self.parked.keys().next().copied()
        };
        if let Some(closed) = closed {
            self.closed = closed;
        }
        let Some((next, state)) = next.and_then(|n| self.parked.remove(&n).map(|s| (n, s))) else {
            return false;
        };
        self.win = state;
        self.win_id = next;
        if self.win.hwnd != 0 {
            self.web.set_parent(self.win.hwnd);
        }
        self.clear_goes_on(id);
        if self.front == id {
            self.front = next;
        }
        // The extensions' dialog is the app's: it shows in a window that stays.
        if self.dialog_win == id {
            self.dialog_win = next;
        }
        self.forget_private();
        if let Some((dest, rooms)) = leaving {
            self.take_in_rooms(dest, rooms);
        }
        if let Some(dest) = heir.filter(|_| !tiles.is_empty()) {
            let back = self.win_id;
            if self.select(dest) {
                self.take_in_tiles(tiles);
                self.select(back);
            }
        }
        self.sync_rooms_on();
        true
    }

    /// Moves the tab `id` to the window `dest`, in front there; its page goes on as it is (no reload). The source
    /// window stays, even with no tab left: the caller closes it then. Both windows must exist and `dest` must have
    /// its handle. False: nothing changed (the engine refused to move the view, say). `dest` is selected after a
    /// move.
    pub fn move_tab(&mut self, id: &str, dest: WinId) -> bool {
        let back = self.win_id;
        let moved = self.move_between(id, dest);
        self.select(if moved { dest } else { back });
        moved
    }

    fn move_between(&mut self, id: &str, dest: WinId) -> bool {
        let Some(from) = self.window_of(id) else {
            return false;
        };
        let Some(hwnd) = self.state_of(dest).map(|w| w.hwnd) else {
            return false;
        };
        // A private tab stays among private windows, and any other out of them.
        if from == dest || self.private_window(dest) != is_private(id) || !self.select(from) {
            return false;
        }
        // A popup does not move with its tab.
        if self.glance().is_some_and(|(_, owner)| owner == id) {
            self.close_glance();
        }
        let page = self.app_page_of(id);
        let Some(tab) = self.win.tabs.get(id).cloned() else {
            return false;
        };
        if self.has_view(id) {
            // A suspended page is woken first: the engine does not move one that sleeps well.
            if self.woke_from_level_1(id) {
                self.web.resume(id);
            }
            if self.win.ext_popup.as_ref().is_some_and(|(t, _, _)| t == id) {
                self.close_ext_popup("its tab moved to another window");
            }
            // Nothing of the tabs' lists changes before the engine took the view.
            if !self.web.move_view(&Slot::page(id), hwnd) {
                return false;
            }
            if self.ext_tab.as_deref() == Some(id) && self.ext_state.popup_url.is_some() {
                self.web.move_view(&Slot::overlay(id), hwnd);
            }
        }
        if self.win.menu.as_deref() == Some(id) {
            self.close_menu();
        }
        if self.win.find.open && self.active() == Some(id) && !self.win.find.query.is_empty() {
            self.web.find(id, FindAsk::Stop);
        }
        let before = self.active().map(str::to_string);
        let back_to = (before.as_deref() == Some(id) && self.win.tabs.split_of(id).is_none())
            .then(|| self.win.app_tabs.return_to(&self.win.tabs, id))
            .flatten();
        let Some(mut closed) = self.win.tabs.close(id) else {
            return false;
        };
        self.win.app_tabs.forget(id);
        if let Some(b) = back_to
            && closed.front.as_deref() != Some(b.as_str())
        {
            self.win.tabs.pick(&b);
            closed.front = Some(b);
        }
        self.win.shown.remove(id);
        if self.win.full.as_deref() == Some(id) {
            self.end_full();
        }
        // Its box was the old window's.
        self.placed.remove(id);
        if closed.front_changed {
            // Not the moved tab: it must not be hidden from here.
            self.front_changed(before.as_deref().filter(|b| *b != id));
        }
        self.sync_panes();

        self.select(dest);
        // A page the destination has already: its own tab comes to the front, the moved one goes.
        if let Some(there) = page.and_then(|p| self.app_tab(p).map(str::to_string)) {
            self.pages.remove(id);
            let before = self.active().map(str::to_string);
            if self.win.tabs.bring_here(&there) {
                self.front_changed(before.as_deref());
            } else {
                self.pick(&there);
            }
            return true;
        }
        let before = self.active().map(str::to_string);
        self.win.tabs.insert(&tab, true);
        if let Some(p) = page {
            self.win.app_tabs.adopt(id, p);
        }
        if self.has_view(id) {
            self.web
                .set_view_corners(&Slot::page(id), self.win.page_corners);
        }
        self.front_changed(before.as_deref());
        true
    }
}
