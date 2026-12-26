//! The AI agents in the terminal tabs, one [`Session`] a tab: what each does now, for the sidebar's list, the corner
//! card and the quick message bar's gates (docs/quick-message.md 2.8). Pure: the window's side is `agents_glue.rs`.
//!
//! Claude Code says what it does through the helper's hooks. An agent with no hooks (Codex, Antigravity, the custom
//! agent) says nothing, so it is only ever "Running", "Needs you" (at a start prompt its screen shows) or "Gone": the
//! list does not guess.

use std::time::{Duration, Instant};

use crate::helper::BarSends;
use crate::quick_agent::Agent;

/// The longest task line, in characters.
pub const TASK_MAX: usize = 80;
/// A shorter prompt ("yes", "go on") says nothing of the task: the old one stays.
const TASK_MIN: usize = 8;
/// How long an agent's process may be away before it is gone (Claude Code starts its MCP server again on `/mcp`).
pub const GONE_AFTER: Duration = Duration::from_secs(2);

/// What waits in the terminal for the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wait {
    #[default]
    None,
    /// A question menu: a hook says when it was answered.
    Question,
    /// A permission prompt or a dialog: no hook says when it was answered.
    Prompt,
}

/// What an agent does, as its row says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Working,
    NeedsYou,
    Done,
    /// An agent with no hooks runs; what it does is not known.
    Running,
    /// It ended and its tab is still there.
    Gone,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Ready => "Ready",
            State::Working => "Working",
            State::NeedsYou => "Needs you",
            State::Done => "Done",
            State::Running => "Running",
            State::Gone => "Gone",
        }
    }
}

/// What the terminal says of a tab's agent now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Claude Code with the helper's hooks runs in it.
    pub hooked: bool,
    /// An agent runs in it (hooks or not).
    pub live: bool,
    /// An agent with no hooks shows one of its start prompts, and nobody typed into it yet.
    pub start_prompt: bool,
    /// The program in it asked for bracketed paste.
    pub bracketed: bool,
}

/// What is known of the agent in one terminal tab.
pub struct Session {
    /// The agent seen here last and its name (kept once it ended, for "Gone"), and its number among those of its name.
    pub agent: Option<(Agent, String)>,
    pub number: u32,
    /// The bar refuses to send while something waits. Cleared late, never early: by the question's answer, the next
    /// prompt, the turn's end or Escape (a stale wait costs one refused send; an early clear would paste into the menu).
    pub wait: Wait,
    /// The person typed what may be the answer to a [`Wait::Prompt`]: the list and the card take it as answered. A
    /// guess, so the send gate never reads it.
    pub answered: bool,
    /// A turn runs: from its prompt hook to its stop hook.
    pub turn_on: bool,
    /// The turn under way came from the bar, and whether its `show_card` came.
    pub bar_turn: bool,
    pub carded: bool,
    /// The last turn ended with its stop hook.
    pub done: bool,
    /// The texts the bar wrote here, waiting for their prompt hook's match (docs/quick-message.md 2.3).
    pub bar: BarSends,
    /// The first line of the last prompt that said something: the person's own words, never logged.
    pub task: String,
    /// The state the row shows, and since when.
    shown: Option<State>,
    since: Instant,
    /// When the agent was last seen running.
    live_at: Option<Instant>,
    ended: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            agent: None,
            number: 0,
            wait: Wait::None,
            answered: false,
            turn_on: false,
            bar_turn: false,
            carded: false,
            done: false,
            bar: BarSends::default(),
            task: String::new(),
            shown: None,
            since: Instant::now(),
            live_at: None,
            ended: false,
        }
    }
}

impl Session {
    /// Something waits for the person in the terminal, as the send gate sees it.
    pub fn waiting(&self) -> bool {
        self.wait != Wait::None
    }

    /// Something new waits.
    pub fn waits(&mut self, wait: Wait) {
        self.wait = wait;
        self.answered = false;
    }

    /// No turn runs and nothing waits; the texts queued behind the turn are due now.
    pub fn quiet(&mut self, now: Instant) {
        self.wait = Wait::None;
        self.turn_on = false;
        self.bar_turn = false;
        self.carded = false;
        self.bar.stopped(now);
    }

    /// A turn began with a prompt: whether the bar wrote it (`prompt`: its key).
    pub fn turn_start(&mut self, prompt: Option<&str>, task: Option<&str>, now: Instant) -> bool {
        self.wait = Wait::None;
        self.turn_on = true;
        self.done = false;
        self.bar_turn = self.bar.take(prompt, now);
        self.carded = false;
        if let Some(t) = task.and_then(task_of) {
            self.task = t;
        }
        self.bar_turn
    }

    /// The person typed `text` while a prompt waits: whether it answers it, as far as the list and the card go.
    pub fn typed(&mut self, text: &str) -> bool {
        let hit = self.wait == Wait::Prompt && !self.answered && answers(text);
        self.answered |= hit;
        hit
    }

    /// The agent `now` runs (or not: None), as the terminal's `facts` say. True when it went just now: nothing waits
    /// for an answer any more.
    pub fn look(&mut self, runs: Option<(Agent, &str)>, facts: &Facts, now: Instant) -> bool {
        if let Some((agent, name)) = runs.filter(|_| facts.live) {
            let same = self
                .agent
                .as_ref()
                .is_some_and(|(a, n)| *a == agent && n == name);
            if !same {
                if self.agent.is_some() {
                    self.task.clear();
                    self.done = false;
                }
                self.agent = Some((agent, name.to_string()));
                self.number = 0;
            }
            if self.ended {
                self.done = false;
            }
            self.ended = false;
            self.live_at = Some(now);
            return false;
        }
        let over = self.agent.is_some()
            && !self.ended
            && self
                .live_at
                .is_none_or(|t| now.saturating_duration_since(t) >= GONE_AFTER);
        if over {
            self.ended = true;
            self.turn_on = false;
            self.bar_turn = false;
            self.answered = true;
            // Bracketed paste off: the menu it left cannot be there any more. Else the bar goes on refusing.
            if !facts.bracketed {
                self.wait = Wait::None;
            }
        }
        over
    }

    /// The agent is gone and its tab was looked at: no row for it any more.
    pub fn forget_gone(&mut self) {
        if self.ended {
            self.agent = None;
            self.number = 0;
            self.task.clear();
            self.done = false;
            self.ended = false;
            self.shown = None;
        }
    }

    pub fn gone(&self) -> bool {
        self.ended
    }

    /// What the row says now.
    pub fn state(&self, facts: &Facts) -> State {
        if self.ended {
            return State::Gone;
        }
        let hooks = facts.hooked || self.agent.as_ref().is_some_and(|(a, _)| a.hooks());
        if !hooks {
            return if facts.start_prompt {
                State::NeedsYou
            } else {
                State::Running
            };
        }
        if self.waiting() && !self.answered {
            State::NeedsYou
        } else if self.turn_on {
            State::Working
        } else if self.done {
            State::Done
        } else {
            State::Ready
        }
    }

    /// [`Session::state`], and how long the row has said so.
    pub fn shows(&mut self, facts: &Facts, now: Instant) -> (State, Duration) {
        let s = self.state(facts);
        if self.shown != Some(s) {
            self.shown = Some(s);
            self.since = now;
        }
        (s, now.saturating_duration_since(self.since))
    }

    /// Since when the row says what it says.
    pub fn since(&self) -> Instant {
        self.since
    }

    /// Its name with its number: "Claude", then "Claude 2".
    pub fn title(&self) -> String {
        match self.agent.as_ref() {
            None => String::new(),
            Some((_, n)) if self.number > 1 => format!("{n} {}", self.number),
            Some((_, n)) => n.clone(),
        }
    }
}

/// The task a prompt's first line says, or None: too short, a command (`/model`), a notice in tags, or the line Claude
/// Code shows for a long paste.
pub fn task_of(prompt: &str) -> Option<String> {
    let line = prompt.lines().find(|l| !l.trim().is_empty())?;
    let line = crate::helper::clean_text(line, TASK_MAX);
    let says = line.chars().count() >= TASK_MIN
        && !line.starts_with(['/', '<'])
        && !line.starts_with("[Pasted text");
    says.then_some(line)
}

/// A key that may answer a permission prompt: Enter, or an option's number.
pub fn answers(text: &str) -> bool {
    matches!(text, "\r" | "\n") || matches!(text.as_bytes(), [b'1'..=b'9'])
}

/// How long, in the row's short words.
pub fn time_text(d: Duration) -> String {
    let min = d.as_secs() / 60;
    match min {
        0 => "now".into(),
        1..=59 => format!("{min} min"),
        60..=1439 => format!("{} h", min / 60),
        _ => format!("{} d", min / 1440),
    }
}

/// A row's two lines: the task over the state, the time and the name; with no task, the name over the other two. The
/// state is first: a narrow row cuts the line's end, and a long name must not take the state with it.
pub fn lines(title: &str, task: &str, state: State, since: Duration) -> (String, String) {
    let tail = format!("{} \u{b7} {}", state.word(), time_text(since));
    if task.is_empty() {
        (title.to_string(), tail)
    } else {
        (task.to_string(), format!("{tail} \u{b7} {title}"))
    }
}

/// The lowest number no agent of the same name has.
pub fn free_number(taken: &[u32]) -> u32 {
    (1..).find(|n| !taken.contains(n)).unwrap_or(1)
}

/// Where Ctrl+Shift+A goes, of the agents as (tab, state, since when) in the list's order: the one that has needed the
/// person longest, or the next such one when that tab is in `front`; with none, the one that changed last. None: no
/// agent runs.
pub fn jump(rows: &[(u64, State, Instant)], front: Option<u64>) -> Option<u64> {
    let mut asks: Vec<_> = rows.iter().filter(|r| r.1 == State::NeedsYou).collect();
    asks.sort_by_key(|r| r.2);
    if let Some(first) = asks.first() {
        let at = asks.iter().position(|r| Some(r.0) == front);
        let next = at.and_then(|i| asks.get(i + 1));
        return Some(next.unwrap_or(first).0);
    }
    let runs = rows.iter().filter(|r| r.1 != State::Gone);
    runs.max_by_key(|r| r.2).map(|r| r.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOOKED: Facts = Facts {
        hooked: true,
        live: true,
        start_prompt: false,
        bracketed: true,
    };
    const BARE: Facts = Facts {
        hooked: false,
        live: true,
        start_prompt: false,
        bracketed: true,
    };
    const OFF: Facts = Facts {
        hooked: false,
        live: false,
        start_prompt: false,
        bracketed: false,
    };

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn claude(t0: Instant) -> Session {
        let mut s = Session::default();
        assert!(!s.look(Some((Agent::Claude, "Claude")), &HOOKED, t0));
        s
    }

    #[test]
    fn a_turn_goes_from_ready_to_working_to_done() {
        let t0 = Instant::now();
        let mut s = claude(t0);
        assert_eq!(s.state(&HOOKED), State::Ready);
        s.turn_start(None, Some("Find a usb-c cable"), t0);
        assert_eq!(s.state(&HOOKED), State::Working);
        assert_eq!(s.task, "Find a usb-c cable");
        s.waits(Wait::Question);
        assert_eq!(s.state(&HOOKED), State::NeedsYou);
        s.quiet(t0);
        s.done = true;
        assert_eq!(s.state(&HOOKED), State::Done);
        // Claude's idle notice a minute later ends no more than a turn.
        s.quiet(t0 + secs(60));
        assert_eq!(s.state(&HOOKED), State::Done);
    }

    #[test]
    fn the_key_goes_to_who_waited_longest_then_to_the_next() {
        let t0 = Instant::now();
        let row = |id, state, at| (id, state, t0 + secs(at));
        let mut rows = vec![
            row(1, State::Working, 9),
            row(2, State::NeedsYou, 5),
            row(3, State::NeedsYou, 2),
            row(4, State::Gone, 20),
        ];
        assert_eq!(jump(&rows, Some(1)), Some(3));
        assert_eq!(jump(&rows, Some(3)), Some(2));
        assert_eq!(jump(&rows, Some(2)), Some(3), "round again");
        rows.retain(|r| r.1 != State::NeedsYou);
        rows.push(row(5, State::Done, 4));
        assert_eq!(jump(&rows, None), Some(1), "none asks: the last active");
        assert_eq!(jump(&[row(4, State::Gone, 20)], None), None);
        assert_eq!(jump(&[], None), None);
    }

    #[test]
    fn a_tool_without_hooks_is_never_working_or_done() {
        let t0 = Instant::now();
        let mut s = Session::default();
        s.look(Some((Agent::Codex, "Codex")), &BARE, t0);
        assert_eq!(s.state(&BARE), State::Running);
        s.turn_on = true;
        assert_eq!(s.state(&BARE), State::Running);
        s.done = true;
        s.turn_on = false;
        assert_eq!(s.state(&BARE), State::Running);
        let asks = Facts {
            start_prompt: true,
            ..BARE
        };
        assert_eq!(s.state(&asks), State::NeedsYou);
    }

    #[test]
    fn a_typed_answer_changes_the_list_not_the_send_gate() {
        let t0 = Instant::now();
        let mut s = claude(t0);
        s.turn_start(None, None, t0);
        s.waits(Wait::Prompt);
        assert!(!s.typed("x") && !s.typed("0") && !s.typed("12"));
        assert_eq!(s.state(&HOOKED), State::NeedsYou);
        assert!(s.typed("1"));
        assert_eq!(s.state(&HOOKED), State::Working);
        assert!(s.waiting(), "the bar still refuses to send");
        // The next prompt counts again; a question is answered by its hook alone.
        s.waits(Wait::Prompt);
        assert_eq!(s.state(&HOOKED), State::NeedsYou);
        s.waits(Wait::Question);
        assert!(!s.typed("\n"));
        assert_eq!(s.state(&HOOKED), State::NeedsYou);
    }

    #[test]
    fn an_mcp_reconnect_is_not_gone() {
        let t0 = Instant::now();
        let mut s = claude(t0);
        s.turn_start(None, None, t0);
        assert!(!s.look(None, &OFF, t0 + secs(1)));
        assert_eq!(s.state(&OFF), State::Working);
        assert!(!s.look(Some((Agent::Claude, "Claude")), &HOOKED, t0 + secs(2)));
        assert!(!s.look(None, &OFF, t0 + secs(3)));
        assert_eq!(s.state(&HOOKED), State::Working);
    }

    #[test]
    fn a_gone_agent_keeps_its_name() {
        let t0 = Instant::now();
        let mut s = claude(t0);
        s.number = 2;
        s.turn_start(None, Some("Write the report"), t0);
        s.waits(Wait::Prompt);
        assert!(s.look(None, &OFF, t0 + secs(2)));
        assert!(!s.look(None, &OFF, t0 + secs(3)), "said once");
        assert_eq!(s.state(&OFF), State::Gone);
        assert_eq!(
            (s.title().as_str(), s.task.as_str()),
            ("Claude 2", "Write the report")
        );
        assert!(!s.waiting() && !s.turn_on);
        s.forget_gone();
        assert!(s.agent.is_none());
        // One killed with bracketed paste left on: the bar goes on refusing.
        let mut s = claude(t0);
        s.waits(Wait::Prompt);
        let left = Facts {
            bracketed: true,
            ..OFF
        };
        assert!(s.look(None, &left, t0 + secs(2)));
        assert!(s.waiting());
        assert_eq!(s.state(&left), State::Gone);
    }

    #[test]
    fn a_short_or_slash_prompt_keeps_the_task() {
        let mut s = Session::default();
        let t0 = Instant::now();
        s.turn_start(None, Some("\n  Compare   the two plans\nand more"), t0);
        assert_eq!(s.task, "Compare the two plans");
        for p in [
            "yes",
            "",
            "/model opus",
            "<task-notification>x",
            "[Pasted text #1 +40 lines]",
        ] {
            s.turn_start(None, Some(p), t0);
            assert_eq!(s.task, "Compare the two plans", "{p}");
        }
        assert!(task_of(&"x".repeat(200)).unwrap().chars().count() <= TASK_MAX + 3);
    }

    #[test]
    fn the_time_counts_from_the_last_change_of_the_state() {
        let t0 = Instant::now();
        let mut s = claude(t0);
        s.shows(&HOOKED, t0);
        s.turn_start(None, None, t0);
        assert_eq!(s.shows(&HOOKED, t0 + secs(100)), (State::Working, secs(0)));
        s.turn_start(None, None, t0);
        assert_eq!(
            s.shows(&HOOKED, t0 + secs(340)),
            (State::Working, secs(240))
        );
        assert_eq!(time_text(secs(59)), "now");
        assert_eq!(time_text(secs(240)), "4 min");
        assert_eq!(time_text(secs(7200)), "2 h");
        assert_eq!(time_text(secs(3 * 86400)), "3 d");
    }

    #[test]
    fn a_row_says_the_task_then_the_rest() {
        assert_eq!(
            lines("Claude 2", "Fix the tests", State::NeedsYou, secs(240)),
            (
                "Fix the tests".into(),
                "Needs you \u{b7} 4 min \u{b7} Claude 2".into()
            )
        );
        assert_eq!(
            lines("Codex", "", State::Running, secs(1)),
            ("Codex".into(), "Running \u{b7} now".into())
        );
        assert_eq!(free_number(&[1, 3]), 2);
        assert_eq!(free_number(&[]), 1);
    }
}
