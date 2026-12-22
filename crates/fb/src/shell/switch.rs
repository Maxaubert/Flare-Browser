//! Tab pictures, the Ctrl+Tab walk and the note of a tab switch for its slide.

use super::*;

impl Shell {
    /// The picture of a tab being left is asked for, before its view hides. Not for a page that is not drawn live
    /// (an overlay has it hidden behind its still, a suspended page would wake), and in a Ctrl walk only for the tab
    /// the walk started from.
    pub(super) fn ask_thumb(&mut self, tab: &str) {
        if !self.win.tabs.walking() {
            self.win.walk_left = false;
        } else if std::mem::replace(&mut self.win.walk_left, true) {
            return;
        }
        if self.win.air.phase != Phase::Live || self.suspended.contains(tab) {
            return;
        }
        if let Some(token) = self.thumbs.ask(tab) {
            let tag = self.thumb_tag(tab);
            self.thumbs.tag(token, tag);
            self.web.capture_picture(tab, token);
        }
    }

    /// What a tab's page is, for a picture of it: its address and the number of its navigation. A picture is shown
    /// again only for the same tag.
    fn thumb_tag(&self, tab: &str) -> String {
        self.pages
            .get(tab)
            .map(|p| format!("{}#{}", p.committed, p.nav))
            .unwrap_or_default()
    }

    /// While a tab stays in front its picture is taken again now and then, so a good one is kept for when it is
    /// left (the picture taken just before the view hides may come out blank; a blank one is dropped).
    pub(super) fn refresh_front_thumb(&mut self, now: Instant) {
        if self.win.tabs.walking() || self.win.air.phase != Phase::Live {
            return;
        }
        let Some(tab) = self.active().map(str::to_string) else {
            return;
        };
        if !self.has_view(&tab) || self.suspended.contains(&tab) || !self.thumbs.refresh_due(now) {
            return;
        }
        if let Some(token) = self.thumbs.ask(&tab) {
            let tag = self.thumb_tag(&tab);
            self.thumbs.tag(token, tag);
            self.web.capture_picture(&tab, token);
        }
    }

    /// The engine's numbers of the view of `id` (the log's line for a stuck action, and the e2e).
    pub fn view_probe(&self, id: &str) -> Option<fb_web::ControllerProbe> {
        self.web.probe(id)
    }

    /// The mid-size picture of the tab `id` for the tab switch's slide: taken when its page had the address and
    /// navigation it has now, up to [`crate::thumbs::SLIDE_AGE`] old.
    pub fn slide_picture(&self, id: &str, now: Instant) -> Option<crate::thumbs::Slide<'_>> {
        self.thumbs.slide(id, &self.thumb_tag(id), now)
    }

    /// The switch to the front tab that may be shown as a slide, once (look 9.14C): the tab left and the tab now in
    /// front. Only a switch between two web pages with views (the new one may have just woken).
    pub fn take_switch(&mut self) -> Option<(String, String)> {
        self.win.switch.take()
    }

    /// The Ctrl walk as the switcher shows it: the used list at the first press and the place the walk is at.
    pub fn walk_view(&self) -> Option<(Vec<String>, usize)> {
        self.win.tabs.walk_view().map(|(l, at)| (l.to_vec(), at))
    }

    /// The small picture of a tab taken when it was left, and a count that changes with it.
    pub fn thumb_of(&self, id: &str) -> Option<(u64, &crate::png_image::Rgba)> {
        self.thumbs.get(id)
    }

    /// A Ctrl walk is under way: the window looks for Ctrl's release.
    pub fn walking(&self) -> bool {
        self.win.tabs.walking()
    }

    /// A switch from `before` to `now` whose new view was just shown (or made, `woke`): noted for the window's slide
    /// when both are web pages with views, the new one not failed, and no Ctrl walk is under way.
    pub(super) fn note_switch(&mut self, before: Option<&str>, now: &str, woke: bool) {
        self.win.switch = None;
        let Some(b) = before else {
            return;
        };
        // A page still loading moves too: the cover goes over whatever its view shows (the old rule waited for a
        // quiet page, which most pages in use are not).
        let quiet = self
            .pages
            .get(now)
            .is_some_and(|p| (p.ready || woke || self.ntp_waiting(now)) && p.failed.is_none());
        if quiet
            && self.win.tabs.split_of(b).is_none()
            && self.win.tabs.split_of(now).is_none()
            && b != now
            && self.has_view(b)
            && self.has_view(now)
            && !self.suspended.contains(b)
            && !self.newtab_covers(now)
            && self.app_page_of(b).is_none()
            && !self.win.tabs.walking()
        {
            self.win.switch = Some((b.to_string(), now.to_string()));
        }
    }
}
