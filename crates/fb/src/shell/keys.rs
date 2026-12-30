//! Keys and chords.

use super::*;

/// The chord table's key code for a key the page saw: by its physical key where the layout matters (Ctrl+`).
pub(super) fn page_vk(k: &fb_web::KeyPress) -> u32 {
    fb_tabs::keymap::layout_free_vk(k.vk, k.scan, k.extended)
}

impl Shell {
    /// The tab held on `about:blank`, and the address it waits to open.
    pub fn held(&self) -> Option<(&str, &str)> {
        Some((self.hold_tab.as_deref()?, self.held_url.as_deref()?))
    }

    // ---- keys ----

    /// Hands the page's key hook the chord table: a chord never reaches the page, but for the zoom keys
    /// ([`Shell::takes_zoom_key`]).
    pub fn take_keys(&mut self) {
        let glance = std::rc::Rc::clone(&self.glance_keys);
        let zoom = std::rc::Rc::clone(&self.zoom_key);
        self.web
            .set_key_filter(std::rc::Rc::new(move |k: &fb_web::KeyPress| {
                chord_of(&Key::new(page_vk(k), k.ctrl, k.shift, k.alt)).is_some_and(|c| match c {
                    Chord::ZoomIn | Chord::ZoomOut | Chord::ZoomReset => {
                        Shell::takes_zoom_key(&zoom, c)
                    }
                    _ => true,
                }) || Shell::popup_takes(k)
                    || (glance.get()
                        && k.vk == fb_tabs::keymap::vk::ESCAPE
                        && !(k.ctrl || k.shift || k.alt))
            }));
    }

    /// Whether the app takes this key from an extension popup beyond the chords: Escape, which closes it.
    pub fn popup_takes(k: &fb_web::KeyPress) -> bool {
        k.overlay && k.vk == fb_tabs::keymap::vk::ESCAPE
    }

    /// Whether this key is the app's while the window has the keys.
    pub fn takes_key(k: &Key) -> bool {
        chord_of(k).is_some()
    }

    /// A key the app took, from the page's hook or the window's own handler. `repeat`: an autorepeat of a
    /// key already held.
    pub fn on_key(&mut self, k: &Key, repeat: bool) -> Vec<UiAct> {
        if k.vk == fb_tabs::keymap::vk::ESCAPE
            && let Some(acts) = self.escape_drag()
        {
            return acts;
        }
        // An element is being picked: Escape and the bar's own key go back to the bar, another chord ends the pick.
        if self.picking() {
            let chord = chord_of(k);
            let esc = k.vk == fb_tabs::keymap::vk::ESCAPE && !(k.ctrl || k.shift || k.alt);
            if repeat || (!esc && chord.is_none()) {
                return Vec::new();
            }
            if esc || chord == Some(Chord::QuickMessage) {
                return self.pick_return();
            }
            self.drop_pick();
            let mut acts = self.on_key(k, false);
            if acts.is_empty() {
                acts.push(self.keys_to_front());
            }
            return acts;
        }
        // The keys are in the window, not in the page (which leaves full screen by itself on Escape).
        if k.vk == fb_tabs::keymap::vk::ESCAPE
            && !(k.ctrl || k.shift || k.alt)
            && !self.overlay_open()
            && self.end_full()
        {
            return vec![UiAct::FocusPage];
        }
        if k.vk == fb_tabs::keymap::vk::ESCAPE
            && !(k.ctrl || k.shift || k.alt)
            && self.win.glance.is_some()
            && !self.overlay_open()
        {
            return vec![UiAct::LeaveGlance];
        }
        let Some(chord) = chord_of(k) else {
            return Vec::new();
        };
        if repeat && !repeats(chord) {
            return Vec::new();
        }
        // A key ends the added bubble, so the page it covers comes back.
        self.dismiss_bubble();
        // Another chord from the centered bar or the quick message bar closes it at once (no fade: the chord's own
        // result shows), and the page takes the keys unless the chord gives them to something else. A bar's own key
        // gives it the keys again, and a zoom key changes the page behind it.
        let zoom = matches!(chord, Chord::ZoomIn | Chord::ZoomOut | Chord::ZoomReset);
        let own = zoom
            || (chord == Chord::Address && self.win.omni != Omni::Closed)
            || (chord == Chord::QuickMessage && self.win.quick != Omni::Closed);
        if own || (self.win.omni == Omni::Closed && self.win.quick == Omni::Closed) {
            return self.on_chord(chord);
        }
        self.win.omni = Omni::Closed;
        self.win.quick = Omni::Closed;
        self.lib.end_suggest();
        let mut acts = self.on_chord(chord);
        self.follow_overlay(Instant::now());
        if acts.is_empty() {
            acts.push(self.focus_under_omni());
        }
        acts
    }

    fn on_chord(&mut self, chord: Chord) -> Vec<UiAct> {
        self.close_menu();
        self.close_bookmark_menu();
        if chord == Chord::FullScreen {
            self.toggle_browser_full();
            return Vec::new();
        }
        if chord == Chord::Sidebar {
            // With the bars hidden (F11, a page in full screen) nobody would see it change.
            if !self.bars_hidden() {
                self.toggle_sidebar();
            }
            return Vec::new();
        }
        // The bars, the pages and the terminal have no room beside a page in full screen: it ends for them. (A new
        // front tab ends it too, in `front_changed`, and a video that floats out of it, in `media_said`.)
        if !matches!(
            chord,
            Chord::Reload
                | Chord::Back
                | Chord::Forward
                | Chord::NextTab
                | Chord::PrevTab
                | Chord::CloseTab
                | Chord::ZoomIn
                | Chord::ZoomOut
                | Chord::ZoomReset
                | Chord::FloatVideo
                | Chord::PrivateWindow
        ) {
            self.end_full();
        }
        // Another key while the switcher is up is about the tab it is at.
        if !matches!(chord, Chord::NextTab | Chord::PrevTab) {
            self.ctrl_released();
        }
        let before = self.active().map(str::to_string);
        // The link popup in front: the keys are about it, or end it.
        if self.win.glance.is_some() {
            match chord {
                Chord::CloseTab => return self.close_glance(),
                // The find bar searches the front tab, which is covered.
                Chord::Find | Chord::FindNext | Chord::FindPrevious => return Vec::new(),
                // The popup is over the page and its video.
                Chord::FloatVideo => return Vec::new(),
                // Another page, or the field: the popup ends first.
                Chord::NewTab
                | Chord::ReopenTab
                | Chord::Address
                | Chord::History
                | Chord::Bookmarks
                | Chord::Downloads
                | Chord::ClearData
                | Chord::Settings => {
                    self.close_glance();
                }
                // These act on the popup (reload, back, the star), or change the tab, which ends it.
                _ => {}
            }
        }
        match chord {
            Chord::NewTab => {
                // The moment the key is handled: the e2e's `newtab-time` counts from this line's time.
                log::debug!(target: diag::TARGET, "new tab key");
                return self.new_blank_tab();
            }
            Chord::ReopenTab => return self.reopen_closed(),
            Chord::PrivateWindow => return vec![UiAct::NewPrivateWindow],
            Chord::AgentJump => return vec![UiAct::AgentJump],
            Chord::CloseTab => {
                return match before {
                    Some(id) => self.close_tab(&id),
                    None => Vec::new(),
                };
            }
            Chord::Address => return self.open_omni(),
            Chord::Reload => {
                self.go(Nav::Reload);
            }
            Chord::Back => return self.go(Nav::Back),
            Chord::Forward => return self.go(Nav::Forward),
            Chord::Bookmark => {
                if let Some(on) = self.toggle_star() {
                    self.said = Some((self.win_id, Said::Bookmark(on)));
                }
            }
            Chord::History => return self.toggle_history(),
            Chord::Bookmarks => return self.toggle_bookmarks(),
            Chord::Downloads => return self.toggle_downloads(),
            Chord::Terminal => return vec![UiAct::ToggleTerminal],
            Chord::Settings => return self.toggle_settings(),
            Chord::ClearData => return self.open_clear(),
            Chord::QuickMessage => return self.open_quick(),
            Chord::ZoomIn | Chord::ZoomOut => self.zoom_step(chord == Chord::ZoomIn),
            Chord::ZoomReset => self.zoom_reset(),
            Chord::FloatVideo => self.float_key(),
            Chord::FullScreen | Chord::Sidebar => {}
            Chord::Find => return self.open_find(),
            Chord::FindNext | Chord::FindPrevious => {
                if !self.win.find.open || self.win.find.query.is_empty() {
                    return self.open_find();
                }
                self.find_step(chord == Chord::FindNext);
            }
            Chord::NextTab | Chord::PrevTab => {
                // The front tab stays until Ctrl is let go ([`Shell::ctrl_released`]).
                self.win
                    .tabs
                    .step(if chord == Chord::NextTab { 1 } else { -1 });
            }
            Chord::NextInOrder | Chord::PrevInOrder => {
                let dir = if chord == Chord::NextInOrder { 1 } else { -1 };
                if self.win.tabs.step_in_order(dir) {
                    return self.fronted_by_key(before.as_deref());
                }
            }
            Chord::NextRoom => return self.step_room(1),
            Chord::PrevRoom => return self.step_room(-1),
            Chord::Jump(n) => {
                let changed =
                    self.win.tabs.jump(usize::from(n)) && self.active() != before.as_deref();
                if changed {
                    return self.fronted_by_key(before.as_deref());
                }
            }
        }
        Vec::new()
    }

    /// A key brought another tab to the front: its page (or the address field, for a blank page) takes the
    /// keys, so they never go on to the hidden page.
    fn fronted_by_key(&mut self, before: Option<&str>) -> Vec<UiAct> {
        if self.active() == before {
            return Vec::new();
        }
        self.front_changed(before);
        vec![self.focus_front()]
    }

    /// The page of `tab` is one the person can click now: the front tab's, another pane of its split, or the link popup.
    pub fn can_take_keys(&self, tab: &str) -> bool {
        self.is_visible(tab) || self.shown_tab() == Some(tab)
    }

    /// The full screen of the page `was` ended and the window is back: whether that page takes the keys again (Escape,
    /// its own button). Not when another page shows by now, nor when a bar has the keys or gets them (`taken`: a field
    /// in the window has them), as after Ctrl+T, Ctrl+L or Ctrl+F.
    pub fn page_keys_after_full(&self, was: &str, taken: bool) -> bool {
        !taken
            && self.win.omni == Omni::Closed
            && self.win.quick == Omni::Closed
            && self.shown_tab() == Some(was)
    }

    /// Ctrl was let go: the tab a Ctrl+Tab walk is at comes to the front.
    pub fn ctrl_released(&mut self) -> Vec<UiAct> {
        let before = self.active().map(str::to_string);
        self.win.tabs.commit_walk();
        self.fronted_by_key(before.as_deref())
    }
}
