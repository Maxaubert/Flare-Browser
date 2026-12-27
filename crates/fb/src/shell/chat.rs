//! The chat panel's view (docs/chat-plan.md), as the shell holds it: one for the whole app, in the window it is open in.
//! What it does and says is `chat_glue.rs`'s.

use super::*;

impl Shell {
    fn chat_slot() -> Slot {
        Slot::panel("chat")
    }

    /// Makes the view in the selected window, out of sight.
    pub fn chat_make(&mut self, html: &str, at: PhysRect) {
        self.chat_inbox.clear();
        self.web.open_panel(&Self::chat_slot(), html, at, false);
    }

    pub fn chat_close(&mut self) {
        self.chat_inbox.clear();
        self.web.close_view(&Self::chat_slot());
    }

    pub fn chat_place(&mut self, at: PhysRect) {
        self.web.set_view_bounds(&Self::chat_slot(), at);
    }

    pub fn chat_visible(&mut self, on: bool) {
        self.web.set_view_visible(&Self::chat_slot(), on);
    }

    pub fn chat_focus(&mut self) {
        self.web.focus_view(&Self::chat_slot());
    }

    pub fn chat_tell(&mut self, json: &str) {
        self.web.tell_panel(&Self::chat_slot(), json);
    }

    pub fn chat_still(&mut self, token: u64) {
        self.web.capture_panel(&Self::chat_slot(), token);
    }

    /// One of the e2e's scripts, in the chat's page.
    pub fn run_chat_script(&mut self, id: u64, js: &str) {
        self.web.run_view_script(&Self::chat_slot(), id, js);
    }

    /// What the view said since the last time.
    pub fn take_chat_inbox(&mut self) -> Vec<WebEvent> {
        std::mem::take(&mut self.chat_inbox)
    }

    /// Something the window draws itself may lie over the chat: the suggestions, a dialog, the added bubble. (Menus, the
    /// centered bar and cards are windows of their own.)
    pub fn chat_covered(&self) -> bool {
        self.overlay_open() && !self.quick_covers() && !self.pick_covers()
    }

    /// An event of the panel's view. A chord acts as from a page.
    pub(super) fn on_chat_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        if let WebEvent::Key { key, .. } = &e {
            if key.vk == fb_tabs::keymap::vk::ESCAPE {
                return Vec::new();
            }
            let k = Key::new(page_vk(key), key.ctrl, key.shift, key.alt);
            return self.on_key(&k, key.repeat);
        }
        if let WebEvent::Script { id, result } = e {
            self.keep_answer(id, result);
            return Vec::new();
        }
        if self.chat_inbox.len() < 1024 {
            self.chat_inbox.push(e);
        }
        Vec::new()
    }

    /// A link in an answer: a new tab in front, web pages only.
    pub fn chat_link(&mut self, url: &str) -> Vec<UiAct> {
        match from_records(url) {
            Some(u) => {
                let place = self
                    .active()
                    .map_or(Place::End, |t| Place::After(t.to_string()));
                self.new_tab(&u, place, true);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }
}
