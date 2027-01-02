//! The shell's side of an agent that works in a tab of its own (`agent_work.rs`). Nothing here moves the person's view
//! or the keys.

use super::*;
use crate::agent_work::Who;

/// So long after an agent's input its page may still open a window for it: a little over the engine's own time.
const INPUT_OPENS: Duration = Duration::from_secs(8);
/// The same on a page the person sees, once they used the mouse or a key: their own link opens in front.
const SEEN_OPENS: Duration = Duration::from_secs(2);

/// The agents' last input to one page.
#[derive(Debug)]
pub(super) struct AgentInput {
    at: Instant,
    /// The last click or Enter.
    click_at: Option<Instant>,
    /// Whose it was and whether with the middle button, until a window came of it.
    click: Option<(Who, bool)>,
}

/// Whether a window that a page on show asks for so long after an agent's click there opens behind: always, while the
/// person touched nothing since (`person`: how long ago they did).
fn seen_behind(click: Duration, person: Duration) -> bool {
    click < SEEN_OPENS || (click < INPUT_OPENS && person > click)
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
    /// button. Other input takes no click from the agent that made it.
    pub fn agent_input(&mut self, id: &str, who: Who, click: Option<bool>) {
        let at = Instant::now();
        self.agent_inputs
            .retain(|_, i| i.at.elapsed() < INPUT_OPENS);
        let i = (self.agent_inputs.entry(id.to_string())).or_insert(AgentInput {
            at,
            click_at: None,
            click: None,
        });
        i.at = at;
        if let Some(middle) = click {
            i.click_at = Some(at);
            i.click = Some((who, middle));
        }
    }

    /// The page of the tab `id` asks for a window (`behind`: by a Ctrl+click or a middle click). Every one that may come
    /// of an agent's input opens behind; the agent follows one for each click.
    pub(super) fn agent_asked(&mut self, id: &str, behind: bool) -> Asked {
        let seen = self.is_visible(id);
        let Some(i) = self.agent_inputs.get_mut(id) else {
            return Asked {
                behind: false,
                who: None,
            };
        };
        let person = fb_win::keyboard::since_input();
        let of_click = (i.click_at).is_some_and(|at| seen_behind(at.elapsed(), person));
        let mine = of_click || (!seen && i.at.elapsed() < INPUT_OPENS);
        let click = i.click.take_if(|(_, middle)| mine && *middle == behind);
        Asked {
            behind: mine,
            who: click.map(|(who, _)| who),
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

    /// The tab `id` shows a file of this PC or is on its way to or from one: closed to agents.
    pub fn shows_file(&self, id: &str) -> bool {
        self.page_of(id).is_some_and(|p| {
            let file = fb_web::url::is_local_file;
            file(&p.url) || file(&p.committed) || (p.loading && file(&p.heading))
        })
    }

    /// The address and title of the tab `id` as agents are told them: neither for a file of this PC.
    pub fn told_page(&self, id: &str) -> (&str, &str) {
        match self.page_of(id) {
            Some(_) if self.shows_file(id) => ("", "a file of this PC"),
            Some(p) => (&p.url, &p.title),
            None => ("", ""),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_window_is_the_agents_while_the_person_touched_nothing() {
        let s = Duration::from_secs;
        assert!(seen_behind(s(1), s(0)));
        assert!(seen_behind(s(5), s(60)));
        assert!(!seen_behind(s(5), s(1)), "it may be the person's own click");
        assert!(!seen_behind(s(9), s(60)));
    }
}
