//! The shell's side of an agent that works in a tab of its own (`agent_work.rs`). Nothing here moves the person's view
//! or the keys.

use super::*;
use crate::agent_work::Who;

/// So long after an agent's input its page may still open a window for it: a little over the engine's own time.
const INPUT_OPENS: Duration = Duration::from_secs(8);
/// The same on a page the person sees: they may click there too, and their own link opens in front.
const SEEN_OPENS: Duration = Duration::from_secs(2);

/// An agent's last input to a page.
#[derive(Debug)]
pub(super) struct AgentInput {
    who: Who,
    at: Instant,
    /// Its last click or Enter, until a window came of it, and whether that was a middle click.
    click: Option<(Instant, bool)>,
}

/// What a page that asks for a window has to do with an agent.
pub(super) struct Asked {
    /// The window is no one's in front: it opens behind.
    pub behind: bool,
    /// The agent whose click it was.
    pub who: Option<Who>,
}

impl Shell {
    /// An agent begins or ends its work in the page of the tab `id` ([`fb_web::WebBackend::set_working`]).
    pub fn work_tab(&mut self, id: &str, on: bool) {
        if on {
            self.working.insert(id.to_string());
            if self.woke_from_level_1(id) {
                self.web.resume(id);
            }
        } else {
            self.working.remove(id);
        }
        self.web.set_working(id, on);
    }

    /// `who` sent input to the page of the tab `id`. `click`: one that can open a window, and whether with the middle
    /// button.
    pub fn agent_input(&mut self, id: &str, who: Who, click: Option<bool>) {
        let at = Instant::now();
        self.agent_inputs
            .retain(|_, i| i.at.elapsed() < INPUT_OPENS);
        let old = self.agent_inputs.remove(id).and_then(|i| i.click);
        let click = click.map(|middle| (at, middle)).or(old);
        self.agent_inputs
            .insert(id.to_string(), AgentInput { who, at, click });
    }

    /// The page of the tab `id` asks for a window (`behind`: by a Ctrl+click or a middle click). One click brings one.
    pub(super) fn agent_asked(&mut self, id: &str, behind: bool) -> Asked {
        let seen = self.is_visible(id);
        let time = if seen { SEEN_OPENS } else { INPUT_OPENS };
        let Some(i) = self.agent_inputs.get_mut(id) else {
            return Asked {
                behind: false,
                who: None,
            };
        };
        let clicked = (i.click).is_some_and(|(at, middle)| at.elapsed() < time && middle == behind);
        if clicked {
            i.click = None;
        }
        Asked {
            // A page the person does not see never comes in front of them because of an agent.
            behind: clicked || (!seen && i.at.elapsed() < time),
            who: clicked.then_some(i.who),
        }
    }

    /// The tabs that opened after an agent's click since the last call: who, the page's tab and the new one.
    pub fn take_agent_opened(&mut self) -> Vec<(Who, String, String)> {
        std::mem::take(&mut self.agent_opened)
    }

    /// What the tab `id` shows when that is one of the browser's own pages.
    pub fn internal_of(&mut self, id: &str) -> Option<&'static str> {
        self.in_window_of(id, |s| {
            if s.active() == Some(id) {
                return s.internal_page().map(InternalPage::label);
            }
            s.app_page_of(id).map(|p| s.section_of(p).label())
        })
        .flatten()
    }

    /// The tab `id` is on the screen under a menu or the centered bar.
    pub fn under_overlay(&mut self, id: &str) -> bool {
        self.in_window_of(id, |s| {
            s.is_visible(id) && matches!(s.phase(), Phase::Still | Phase::Covering(_))
        })
        .unwrap_or(false)
    }

    /// A sleeping tab wakes where it is. False when it did not sleep.
    pub fn wake_behind(&mut self, id: &str) -> bool {
        self.in_window_of(id, |s| s.wake(id, false))
            .unwrap_or(false)
    }

    /// A new tab behind for an agent, beside its own tab `after` (None: at the end).
    pub fn agent_new_tab(&mut self, url: &str, after: Option<&str>) -> String {
        let beside = after.and_then(|t| {
            self.in_window_of(t, |s| {
                s.quietly(|s| s.new_tab(url, Place::After(t.to_string()), false))
            })
        });
        beside.unwrap_or_else(|| self.quietly(|s| s.new_tab(url, Place::End, false)))
    }

    /// Sends the tab `id` to `url` (an address the caller checked). The tab's id from then on: a page tab (Settings,
    /// History) becomes a web tab with a new one. None: no such tab.
    pub fn agent_navigate(&mut self, id: &str, url: &str) -> Option<String> {
        self.in_window_of(id, |s| {
            let before = s.win.tabs.all_ids();
            s.wake(id, false);
            s.quietly(|s| s.go_to(id, url));
            if s.win.tabs.get_any(id).is_some() {
                return Some(id.to_string());
            }
            (s.win.tabs.all_ids().into_iter()).find(|t| !before.contains(t))
        })
        .flatten()
    }

    /// Back, forward or reload in the tab `id`.
    pub fn agent_go(&mut self, id: &str, nav: Nav) {
        self.in_window_of(id, |s| s.quietly(|s| s.go_in(id, nav)));
    }

    /// Closes the tab `id` (Ctrl+Shift+T brings it back). False when it was gone.
    pub fn agent_close(&mut self, id: &str) -> bool {
        self.in_window_of(id, |s| s.close_tab_quiet(id)).is_some()
    }
}
