//! Which tab each agent works in (docs/chat-plan.md, "an agent works in its own tab"). Pure: the app side is
//! `helper_host.rs`, the page that goes on while hidden is `fb_web::WebBackend::set_working`.
//!
//! An agent takes the tab in front when the person's message begins its turn. That tab stays its own while the person
//! goes elsewhere; `open_tab` and `switch_tab` move the agent, never the person's view (T3 Code's preview broker keeps
//! one current tab per session the same way).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

/// So long after its last request an agent's page goes on as if it was shown. It may think for a while between two.
pub const RESTS: Duration = Duration::from_secs(120);

/// The sessions kept: the one that asked longest ago goes first.
const KEPT: usize = 100;

/// A session: a chat or a terminal tab by its `FB_TERM_ID`, else the process of its MCP server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    Term(u64),
    Server(u64),
    Unknown,
}

impl Who {
    pub fn of(params: &Value) -> Self {
        let n = |k: &str| params[k].as_u64().filter(|&n| n > 0);
        match (n("term").or_else(|| n("agent")), n("from")) {
            (Some(t), _) => Self::Term(t),
            (None, Some(p)) => Self::Server(p),
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug)]
struct One {
    tab: Option<String>,
    /// The tab it had before the person's last message gave it another one.
    before: Option<String>,
    /// Its click opened its tab, and it was not told yet.
    moved: bool,
    /// Its last work on a page in this turn.
    used: Option<Instant>,
    /// Its last request of any kind.
    asked: Instant,
    /// The tabs as `list_tabs` numbered them for it.
    listed: Option<Vec<String>>,
}

#[derive(Debug, Default)]
pub struct Work(HashMap<Who, One>);

impl Work {
    fn one(&mut self, who: Who, now: Instant) -> &mut One {
        if !self.0.contains_key(&who)
            && self.0.len() >= KEPT
            && let Some(old) = self.0.iter().min_by_key(|(_, o)| o.asked).map(|(w, _)| *w)
        {
            self.0.remove(&old);
        }
        let one = self.0.entry(who).or_insert(One {
            tab: None,
            before: None,
            moved: false,
            used: None,
            asked: now,
            listed: None,
        });
        one.asked = now;
        one
    }

    /// The person's message begins a turn: the agent works in the tab `front` from here.
    pub fn begin(&mut self, who: Who, front: &str, now: Instant) {
        let one = self.one(who, now);
        let old = one.tab.replace(front.to_string());
        one.before = old.filter(|t| t != front);
        one.moved = false;
        one.used = None;
    }

    /// The tab of `who`. It may be closed since.
    pub fn tab(&self, who: Who) -> Option<&str> {
        self.0.get(&who)?.tab.as_deref()
    }

    pub fn before(&self, who: Who) -> Option<&str> {
        self.0.get(&who)?.before.as_deref()
    }

    /// `who` goes on in the tab `tab`.
    pub fn go(&mut self, who: Who, tab: &str, now: Instant) {
        let one = self.one(who, now);
        one.tab = Some(tab.to_string());
        one.moved = false;
    }

    /// `who` does something on its page now.
    pub fn used(&mut self, who: Who, now: Instant) {
        self.one(who, now).used = Some(now);
    }

    /// The turn of `who` is over.
    pub fn stop(&mut self, who: Who) {
        if let Some(o) = self.0.get_mut(&who) {
            o.used = None;
        }
    }

    pub fn list(&mut self, who: Who, ids: Vec<String>, now: Instant) {
        self.one(who, now).listed = Some(ids);
    }

    pub fn listed(&self, who: Who) -> Option<&[String]> {
        self.0.get(&who)?.listed.as_deref()
    }

    /// The page of the tab `from` opened the tab `to` after an agent's click: who was at work there goes on in it.
    pub fn follow(&mut self, from: &str, to: &str) {
        for o in self.0.values_mut() {
            if o.used.is_some() && o.tab.as_deref() == Some(from) {
                o.before = o.tab.replace(to.to_string());
                o.moved = true;
            }
        }
    }

    /// Whether a click took `who` to its tab since the last call.
    pub fn take_moved(&mut self, who: Who) -> bool {
        (self.0.get_mut(&who)).is_some_and(|o| std::mem::take(&mut o.moved))
    }

    /// The tabs worked in at `now`, and by whom.
    pub fn at_work(&self, now: Instant) -> Vec<(&str, Who)> {
        let mut on: Vec<_> = (self.0.iter())
            .filter(|(_, o)| {
                o.used
                    .is_some_and(|t| now.saturating_duration_since(t) < RESTS)
            })
            .filter_map(|(w, o)| Some((o.tab.as_deref()?, *w, o.used)))
            .collect();
        // The one that did something last comes first.
        on.sort_by_key(|(_, _, used)| std::cmp::Reverse(*used));
        on.into_iter().map(|(t, w, _)| (t, w)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: Who = Who::Term(1);
    const B: Who = Who::Server(1);

    #[test]
    fn a_session_is_its_terminal_tab_else_its_server() {
        for (p, who) in [
            (json!({"term": 7, "from": 9}), Who::Term(7)),
            (json!({"agent": 7, "from": 9}), Who::Term(7)),
            (json!({"from": 9}), Who::Server(9)),
            (json!({"agent": 0, "from": "9"}), Who::Unknown),
            (json!({}), Who::Unknown),
        ] {
            assert_eq!(Who::of(&p), who, "{p}");
        }
    }

    #[test]
    fn each_agent_keeps_its_tab() {
        let t0 = Instant::now();
        let mut w = Work::default();
        w.begin(A, "t1", t0);
        w.begin(B, "t2", t0);
        assert_eq!((w.tab(A), w.tab(B)), (Some("t1"), Some("t2")));
        assert!(w.at_work(t0).is_empty(), "it has done nothing yet");
        w.used(A, t0);
        w.go(A, "t3", t0);
        assert_eq!(w.at_work(t0), [("t3", A)]);
        assert_eq!(w.tab(B), Some("t2"));
        // The next message gives it the tab in front, and it can go back.
        w.begin(A, "t2", t0);
        assert_eq!((w.tab(A), w.before(A)), (Some("t2"), Some("t3")));
        w.begin(A, "t2", t0);
        assert_eq!(w.before(A), None);
    }

    #[test]
    fn work_ends_with_the_turn_or_a_long_rest() {
        let t0 = Instant::now();
        let mut w = Work::default();
        w.begin(A, "t1", t0);
        w.begin(B, "t1", t0);
        w.used(A, t0);
        w.used(B, t0 + Duration::from_secs(1));
        assert_eq!(w.at_work(t0), [("t1", B), ("t1", A)]);
        w.stop(A);
        assert_eq!(w.at_work(t0), [("t1", B)], "the other one goes on");
        assert!(w.at_work(t0 + RESTS + Duration::from_secs(1)).is_empty());
        assert_eq!(w.tab(B), Some("t1"), "the tab stays its own");
    }

    #[test]
    fn it_follows_a_tab_its_click_opened() {
        let t0 = Instant::now();
        let mut w = Work::default();
        w.begin(A, "t1", t0);
        w.begin(B, "t1", t0);
        w.used(A, t0);
        w.follow("t1", "t9");
        assert_eq!((w.tab(A), w.tab(B)), (Some("t9"), Some("t1")));
        assert_eq!(w.before(A), Some("t1"));
        assert!(w.take_moved(A) && !w.take_moved(A) && !w.take_moved(B));
    }

    #[test]
    fn old_sessions_go() {
        let t0 = Instant::now();
        let mut w = Work::default();
        for i in 0..=KEPT as u64 {
            w.begin(Who::Server(i), "t", t0 + Duration::from_secs(i));
        }
        assert_eq!(w.0.len(), KEPT);
        assert_eq!(w.tab(Who::Server(0)), None);
    }
}
