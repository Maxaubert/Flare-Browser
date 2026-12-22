//! The quick message bar.

use super::*;

impl Shell {
    // ---- the quick message bar (Ctrl+Space, docs/quick-message.md) ----

    /// The quick message bar now.
    pub fn quick(&self) -> Omni {
        self.win.quick
    }

    /// The quick message bar's background wants the page's still (Blur or Both): only then is the bar an overlay that
    /// hides the page's view. Off and Dim draw over the live page (the bar's own window, a dim window).
    pub fn set_quick_still(&mut self, on: bool) {
        if self.win.quick_still == on {
            return;
        }
        self.win.quick_still = on;
        if self.win.quick != Omni::Closed {
            self.follow_overlay(Instant::now());
        }
    }

    /// The quick message bar is open (or on its way out) with a background that needs the page's still.
    pub(super) fn quick_covers(&self) -> bool {
        self.win.quick != Omni::Closed && self.win.quick_still
    }

    /// Ctrl+Space: the quick message bar opens, its field empty and holding the keys; over the live page, or over the
    /// page's still when its background is Blur or Both. Open already, the same key closes it (Max, 2026-12-09: "make
    /// sure ctrl space closes the bar as well as opening it"); while it goes, the key opens it again. The centered
    /// bar, the inline list and the menus close; the pages over the page area stay under it.
    pub fn open_quick(&mut self) -> Vec<UiAct> {
        if self.active().is_none() {
            return Vec::new();
        }
        if self.win.quick == Omni::Open {
            return vec![UiAct::CloseQuick];
        }
        self.lib.end_suggest();
        self.close_menu();
        self.close_bookmark_menu();
        self.win.omni = Omni::Closed;
        self.win.quick = Omni::Open;
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusQuick]
    }

    /// Escape or a click outside it: the quick message bar closes. `fade`: it fades out over the still first (the
    /// window calls [`Shell::finish_quick`] when the motion is over); else the page comes back live now.
    pub fn close_quick(&mut self, fade: bool) -> Vec<UiAct> {
        if self.win.quick != Omni::Open {
            return Vec::new();
        }
        self.win.quick = Omni::Closing;
        if fade {
            return Vec::new();
        }
        self.finish_quick()
    }

    /// The quick message bar's motion out is over: the page comes back live and takes the keys (see
    /// `focus_behind_quick`). Nothing when it was opened again (or closed another way) in the meantime.
    pub fn finish_quick(&mut self) -> Vec<UiAct> {
        if self.win.quick != Omni::Closing {
            return Vec::new();
        }
        self.win.quick = Omni::Closed;
        self.follow_overlay(Instant::now());
        vec![self.focus_behind_quick()]
    }

    /// Where the keys go after the quick message bar: the front tab's page, or the browser's own page open over it.
    /// Never the address field, not even on a blank tab or the new tab page (Max, 2026-12-18: closing the bar with
    /// Ctrl+Space opened the URL bar there).
    fn focus_behind_quick(&self) -> UiAct {
        self.keys_to_front()
    }

    /// Enter in the quick message bar: a text with more than blanks in it goes to the terminal's AI session
    /// ([`UiAct::QuickSend`], at most [`QUICK_TEXT_MAX`] characters) and the bar closes (`fade`: it pinches to a dot
    /// over the still first). A blank text does nothing.
    pub fn submit_quick(&mut self, text: &str, fade: bool) -> Vec<UiAct> {
        if self.win.quick != Omni::Open || text.trim().is_empty() {
            return Vec::new();
        }
        let text: String = text.trim().chars().take(QUICK_TEXT_MAX).collect();
        let mut acts = vec![UiAct::QuickSend(text)];
        acts.extend(self.close_quick(fade));
        acts
    }
}
