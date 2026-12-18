//! Permission questions and screen capture.

use super::*;

impl Shell {
    // ---- site permissions (look pick 16A) ----

    /// The permission answers decided so far go to the engine.
    pub(super) fn flush_perms(&mut self) {
        for (id, allow) in self.perms.take_answers() {
            self.web.answer_permission(id, allow);
        }
    }

    /// The drawer's button (0 Allow once, 1 Allow always, 2 Block) for the question of the tab in front.
    pub fn permission_choose(&mut self, button: i32) {
        let (Some(choice), Some(tab)) = (
            Choice::from_index(button),
            self.perm_tab().map(String::from),
        ) else {
            return;
        };
        if let Some(id) = self.perms.front_request(&tab).map(|r| r.id) {
            // Clickjacking guard: the drawer must have shown this very question for `perm_guard`.
            if !self.perm_guard.is_zero() {
                match self.perm_shown.get() {
                    Some((shown, since)) if shown == id && since.elapsed() >= self.perm_guard => {}
                    _ => return,
                }
            }
            self.perms.choose(id, choice);
            self.flush_perms();
        }
    }

    /// The tab whose question the drawer shows: the focused pane's first, else another visible pane's.
    pub(super) fn perm_tab(&self) -> Option<&str> {
        let active = self.active()?;
        if self.perms.front_request(active).is_some() || !self.front_in_split() {
            return Some(active);
        }
        self.win
            .tabs
            .tabs()
            .iter()
            .map(|t| t.id.as_str())
            .find(|id| self.is_visible(id) && self.perms.front_request(id).is_some())
            .or(Some(active))
    }

    /// Notes which question the drawer shows now (called as the view is built): a new question starts the clock.
    pub(super) fn note_perm_shown(&self, open: bool) {
        let front = if open {
            self.perm_tab()
                .and_then(|t| self.perms.front_request(t))
                .map(|r| r.id)
        } else {
            None
        };
        match (front, self.perm_shown.get()) {
            (None, _) => self.perm_shown.set(None),
            (Some(id), Some((seen, _))) if seen == id => {}
            (Some(id), _) => self.perm_shown.set(Some((id, Instant::now()))),
        }
    }

    /// Sets where "in use" comes from (the registry one in normal runs).
    pub fn set_capture_source(&mut self, source: Box<dyn fb_win::capture_use::CaptureSource>) {
        self.capture = source;
        self.capture_at = None;
    }

    /// Reads Windows' answer once a second, only while a tab holds a camera or microphone grant; with none held
    /// nothing is read and the sign is off. True when the chip changed.
    pub(super) fn capture_tick(&mut self, now: Instant) -> bool {
        use fb_win::capture_use::Device;
        if !self.perms.holds_live() {
            self.capture_at = None;
            return self.perms.set_open_now(false, false);
        }
        if self
            .capture_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1))
        {
            return false;
        }
        self.capture_at = Some(now);
        let camera = self.capture.in_use(Device::Camera);
        let mic = self.capture.in_use(Device::Microphone);
        self.perms.set_open_now(camera, mic)
    }

    /// The chip's Stop: the tab in front lets go of its camera and microphone (its page is loaded again, and denied
    /// them until it leaves the site).
    pub fn permission_stop(&mut self) {
        let Some(tab) = self.active().map(String::from) else {
            return;
        };
        if self.perms.stop(&tab) {
            self.web.go(&tab, Nav::Reload);
        }
    }
}
