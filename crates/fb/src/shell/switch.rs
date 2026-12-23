//! Tab pictures, the Ctrl+Tab walk and the note of a tab switch for its slide.

use super::*;

/// Whether the page shows a video now. A picture of the page (`CapturePreview`) makes the engine draw a video another
/// way for one to five frames: its colours jump, a blink every 2 s, paused or not (issue 133, recorded from the screen
/// 2026-12-22). Videos in shadow roots and frames count; a frame of another site that is big enough to be a player
/// counts too, as its inside cannot be read.
pub(super) const VIDEO_ON_SHOW: &str = "(() => {
const seen = (e, w, h) => { const r = e.getBoundingClientRect(); return r.width >= w && r.height >= h && \
r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth; };
const has = (root) => {
  for (const v of root.querySelectorAll('video')) if (seen(v, 40, 40)) return true;
  for (const f of root.querySelectorAll('iframe')) if (seen(f, 200, 110)) {
    let d = null; try { d = f.contentDocument; } catch {}
    if (!d || has(d)) return true;
  }
  for (const e of root.querySelectorAll('*')) if (e.shadowRoot && has(e.shadowRoot)) return true;
  return false;
};
return has(document); })()";
/// A page that does not answer that within this is asked again.
const VIDEO_ASK_WAIT: Duration = Duration::from_secs(10);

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
    /// left (the picture taken just before the view hides may come out blank; a blank one is dropped). Never while the
    /// page shows a video: see [`VIDEO_ON_SHOW`].
    pub(super) fn refresh_front_thumb(&mut self, now: Instant) {
        if self.win.tabs.walking() || self.win.air.phase != Phase::Live {
            return;
        }
        let Some(tab) = self.active().map(str::to_string) else {
            return;
        };
        if !self.has_view(&tab) || self.suspended.contains(&tab) {
            return;
        }
        // The page is asked first; one that does not answer (it hangs) is asked again later.
        self.video_asks
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < VIDEO_ASK_WAIT);
        if self.video_asks.values().any(|(t, _)| *t == tab) || !self.thumbs.refresh_due(now) {
            return;
        }
        self.own_seq += 1;
        let id = self.own_seq;
        self.video_asks.insert(id, (tab.clone(), now));
        self.web.run_quiet_script(&tab, id, VIDEO_ON_SHOW);
    }

    /// The page's answer to [`VIDEO_ON_SHOW`]: with no video on show its picture is taken. False when `id` is not such
    /// an ask.
    pub(super) fn video_answer(&mut self, id: u64, result: &Result<String, String>) -> bool {
        let Some((tab, _)) = self.video_asks.remove(&id) else {
            return false;
        };
        if result.as_deref() == Ok("true") {
            self.thumbs.still_wanted();
            self.videos.insert(tab);
            return true;
        }
        self.videos.remove(&tab);
        self.in_window_of(&tab, |s| {
            if s.active() != Some(tab.as_str())
                || s.win.tabs.walking()
                || s.win.air.phase != Phase::Live
                || s.win.hold.is_some()
                || !s.has_view(&tab)
                || s.suspended.contains(&tab)
            {
                return;
            }
            if let Some(token) = s.thumbs.ask(&tab) {
                let tag = s.thumb_tag(&tab);
                s.thumbs.tag(token, tag);
                s.web.capture_picture(&tab, token);
            }
        });
        true
    }

    /// The page of the tab `id` showed a video when it was asked last (every [`crate::thumbs::REFRESH`] while in front).
    pub fn video_on_show(&self, id: &str) -> bool {
        self.videos.contains(id)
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
