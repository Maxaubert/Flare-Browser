//! The window's side of the agent list (docs/quick-message.md 2.8, `agents.rs`): the rows of every window's terminal
//! tabs, the same in every window's sidebar, and the click that goes to an agent.
//!
//! The rows are looked at on each terminal's tick, and at once after a hook's request, a closed tab or a closed window.
//! They are one Slint model that all windows draw, and a second one for the private windows: only that one has the task of
//! an agent in a private window. The task line is the person's own words: never in a log or a file.

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::Model as _;

use crate::agents::{self, State};
use crate::quick_agent::Agent;
use crate::shell::WinId;
use crate::win_ui::WinUi;
use crate::{AgentRow, AppWindow, Ctl, with_win};

/// How often the tabs are looked at (a look reads the screen of an agent with no hooks).
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// The terminal tab, and its window.
    tab: u64,
    window: WinId,
    /// None: a terminal with no agent (a shell, a dev server) beside another tab. Its row is the only way to it.
    agent: Option<Agent>,
    letter: String,
    name: String,
    task: String,
    state: State,
    /// Since when it is in this state. None with no agent: a time that moves would make every look a change.
    since: Option<Instant>,
    hooks: bool,
    line1: String,
    line2: String,
    /// Its window is private: these are its lines in a normal window, without the task.
    far: Option<(String, String)>,
}

/// The app's agent list.
#[derive(Default)]
pub(crate) struct AgentList {
    pub(crate) rows: Vec<Row>,
    /// What a normal window draws, and what a private one draws.
    model: Rc<slint::VecModel<AgentRow>>,
    private: Rc<slint::VecModel<AgentRow>>,
    looked: Option<Instant>,
}

impl AgentList {
    /// The list in window `id` (`app`), a private one or not.
    pub(crate) fn show_in(&self, app: &AppWindow, id: WinId, private: bool) {
        let model = if private { &self.private } else { &self.model };
        app.set_agents(slint::ModelRc::from(Rc::clone(model)));
        app.set_win_id(id.0 as i32);
    }

    /// The models take the rows, only the ones that changed (a click under way stays on its row).
    fn draw(&self) {
        for (model, private) in [(&self.model, false), (&self.private, true)] {
            for (i, r) in self.rows.iter().enumerate() {
                let new = r.drawn(private);
                match model.row_data(i) {
                    None => model.push(new),
                    Some(old) if old != new => model.set_row_data(i, new),
                    Some(_) => {}
                }
            }
            while model.row_count() > self.rows.len() {
                model.remove(model.row_count() - 1);
            }
        }
    }
}

impl Row {
    /// The row as a window draws it, a `private` one or not.
    fn drawn(&self, private: bool) -> AgentRow {
        let (line1, line2) = match self.far.as_ref().filter(|_| !private) {
            Some((a, b)) => (a, b),
            None => (&self.line1, &self.line2),
        };
        AgentRow {
            id: self.tab.to_string().into(),
            window: self.window.0 as i32,
            icon: self.agent.unwrap_or(Agent::Custom).index(),
            letter: self.letter.as_str().into(),
            line1: line1.as_str().into(),
            line2: line2.as_str().into(),
            needs: self.state == State::NeedsYou,
        }
    }
}

/// The numbers taken, by the agents' names.
type Numbers = Vec<(String, u32)>;

/// The rows of the terminal tabs with no agent.
fn plain_rows(tabs: Vec<u64>, window: WinId) -> impl Iterator<Item = Row> {
    tabs.into_iter().zip(1..).map(move |(tab, n)| Row {
        tab,
        window,
        agent: None,
        letter: ">".into(),
        name: String::new(),
        task: String::new(),
        state: State::Ready,
        since: None,
        hooks: false,
        line1: if n == 1 {
            "Terminal".into()
        } else {
            format!("Terminal {n}")
        },
        line2: "No agent".into(),
        far: None,
    })
}

/// The rows of one window's terminal tabs. `gone`: the tabs whose agent ended just now. `looked`: the person has this
/// window in front. `private`: it is a private one.
fn look_at(
    (id, private): (WinId, bool),
    ui: &mut WinUi,
    looked: bool,
    numbers: &mut Numbers,
    gone: &mut Vec<(WinId, u64)>,
    now: Instant,
) -> Vec<Row> {
    let Some(panel) = ui.term.panel.as_ref() else {
        return Vec::new();
    };
    let old = ui.quick.restart_old();
    let seen = panel
        .active_tab()
        .map(|t| t.id)
        .filter(|_| looked && ui.term.dock.open);
    let custom = &ui.picker.prefs.custom;
    let mut rows = Vec::new();
    let mut plain = Vec::new();
    for (tab, agent, facts) in panel.agent_facts() {
        // A restart's old tab is hidden behind the new one until that one took the text.
        if old == Some(tab) {
            continue;
        }
        if agent.is_none() && !ui.quick.sessions.contains_key(&tab) {
            plain.push(tab);
            continue;
        }
        ui.quick.adopt(tab);
        let s = ui.quick.session(tab);
        let name = agent.map(|a| a.name(custom));
        if s.look(agent.zip(name.as_deref()), &facts, now) {
            gone.push((id, tab));
        }
        if s.gone() && seen == Some(tab) {
            // The person looks at its tab: they know.
            s.forget_gone();
        }
        let Some((agent, name)) = s.agent.clone() else {
            plain.push(tab);
            continue;
        };
        if s.number == 0 {
            let taken: Vec<u32> = numbers
                .iter()
                .filter(|(n, _)| *n == name)
                .map(|(_, n)| *n)
                .collect();
            s.number = agents::free_number(&taken);
            numbers.push((name, s.number));
        }
        let (state, since) = s.shows(&facts, now);
        let title = s.title();
        let (line1, line2) = agents::lines(&title, &s.task, state, since);
        let far = private.then(|| agents::lines(&title, "", state, since));
        rows.push(Row {
            tab,
            window: id,
            agent: Some(agent),
            letter: custom.shown_letter(),
            name: title,
            task: s.task.clone(),
            state,
            since: Some(s.since()),
            hooks: facts.hooked,
            line1,
            line2,
            far,
        });
    }
    // With one tab there is nothing to go to.
    if rows.len() + plain.len() > 1 {
        rows.extend(plain_rows(plain, id));
    }
    rows
}

impl Ctl {
    /// Looks at every window's agents and draws what changed: now (`at_once`), or when the last look is old enough.
    pub(crate) fn sync_agents(&mut self, at_once: bool) {
        let now = Instant::now();
        let fresh = |t: Instant| now.saturating_duration_since(t) < LOOK_EVERY;
        if self.ending || (!at_once && self.agents.looked.is_some_and(fresh)) {
            return;
        }
        self.agents.looked = Some(now);
        let (mut numbers, mut gone, mut rows) = (Vec::new(), Vec::new(), Vec::new());
        let here = self.win_id;
        self.win.quick.note_numbers(&mut numbers);
        self.parked
            .values()
            .for_each(|ui| ui.quick.note_numbers(&mut numbers));
        let front = self.shell.front();
        let looks = |id: WinId, ui: &WinUi| {
            // A parked window is never Windows' front one: under the e2e the one used last counts.
            id == front && (self.e2e || crate::quick_dot::in_front(ui.hwnd))
        };
        let looked = looks(here, &self.win);
        rows.extend(look_at(
            (here, self.shell.private_window(here)),
            &mut self.win,
            looked,
            &mut numbers,
            &mut gone,
            now,
        ));
        for (id, ui) in &mut self.parked {
            let looked = looks(*id, ui);
            let of = (*id, self.shell.private_window(*id));
            rows.extend(look_at(of, ui, looked, &mut numbers, &mut gone, now));
        }
        rows.sort_by_key(|r| r.tab);
        for (window, tab) in gone {
            log::info!("the agent in terminal tab {tab} is gone");
            if self.select(window) {
                self.drop_blocking(tab);
            }
        }
        self.select(here);
        if rows != self.agents.rows {
            self.agents.rows = rows;
            self.agents.draw();
            self.write_state();
        }
        self.show_front_agents();
    }

    /// Each window marks the row of its own terminal tab in front, and an open quick message bar names that agent.
    fn show_front_agents(&mut self) {
        for ui in std::iter::once(&self.win).chain(self.parked.values()) {
            if let Some(app) = ui.app.upgrade() {
                let front = ui.term.panel.as_ref().and_then(|p| p.active_tab());
                app.set_agent_front(front.map(|t| t.id.to_string()).unwrap_or_default().into());
            }
        }
        if self.win.qwin.shown
            && let Some(w) = self.win.qwin.component()
        {
            w.set_to_name(self.quick_to_name().into());
        }
    }

    /// A hook, a key or a click changed what an agent does.
    pub(crate) fn agents_changed(&mut self) {
        self.sync_agents(true);
        self.write_state();
    }

    /// The window that has terminal tab `id`.
    fn window_of_term(&self, id: u64) -> Option<WinId> {
        let has = |ui: &WinUi| {
            let panel = ui.term.panel.as_ref();
            panel.is_some_and(|p| p.tabs.iter().any(|t| t.id == id))
        };
        if has(&self.win) {
            return Some(self.win_id);
        }
        let found = self.parked.iter().find(|(_, ui)| has(ui));
        found.map(|(id, _)| *id)
    }

    /// An agent's terminal is asked for (its row, the key, "Open terminal" on its card): its window comes forward with its terminal tab in
    /// front in the open panel, which takes the keys. Never shuts the panel. Its question and "needs you" cards go: the
    /// person sees the question itself.
    pub(crate) fn open_agent(&mut self, id: u64) {
        if self.ending || self.crash_pending() {
            return;
        }
        let Some(window) = self.window_of_term(id) else {
            log::info!("an agent's row was clicked, but its terminal tab is closed");
            self.sync_agents(true);
            return;
        };
        self.hide_tip();
        self.front_window(window);
        if let Some(panel) = self.win.term.panel.as_mut()
            && let Some(i) = panel.tabs.iter().position(|t| t.id == id)
            && i != panel.active
        {
            panel.pick(i);
        }
        self.terminal_to_front();
        if self.win.qwin.shown {
            self.sync_picker();
        }
        self.drop_blocking(id);
        self.agents_changed();
    }

    /// A click on a row of the list: its terminal, or, when that is in front in the open panel already, the panel hides.
    /// Not a terminal in a window of its own: it may be behind this one, so a click brings it forward.
    pub(crate) fn agent_clicked(&mut self, id: u64) {
        let term = &self.win.term;
        let docked = matches!(term.dock.place, crate::dock::Place::Docked(_));
        let front = (term.panel.as_ref())
            .and_then(|p| p.active_tab())
            .is_some_and(|t| t.id == id);
        if term.dock.open && docked && front && !self.ending && !self.crash_pending() {
            self.hide_tip();
            self.toggle_terminal();
        } else {
            self.open_agent(id);
        }
    }

    /// Ctrl+Shift+A: as a click on the row of the agent that needs the person ([`agents::jump`]).
    pub(crate) fn jump_to_agent(&mut self) {
        if self.ending {
            return;
        }
        self.sync_agents(true);
        let rows = self.agents.rows.iter();
        let rows: Vec<_> = rows
            .filter_map(|r| Some((r.tab, r.state, r.since?)))
            .collect();
        // Only a tab the person can see counts as the one in front.
        let term = &self.win.term;
        let panel = term.panel.as_ref().filter(|_| term.dock.open);
        let front = panel.and_then(|p| p.active_tab()).map(|t| t.id);
        match agents::jump(&rows, front) {
            Some(tab) => self.open_agent(tab),
            None => self.shell.say(crate::shell::Said::NoAgent),
        }
    }

    /// The e2e state's `terminals`: the tabs of the rows with no agent.
    pub(crate) fn plain_json(&self) -> serde_json::Value {
        let rows = self.agents.rows.iter();
        rows.filter(|r| r.agent.is_none()).map(|r| r.tab).collect()
    }

    /// The e2e state's `agents` (`shown`: the two lines this window draws).
    pub(crate) fn agents_json(&self) -> serde_json::Value {
        let private = self.shell.private_window(self.win_id);
        self.agents
            .rows
            .iter()
            .filter_map(|r| r.agent.map(|a| (r, a)))
            .map(|(r, agent)| {
                let drawn = r.drawn(private);
                serde_json::json!({
                    "shown": [drawn.line1.as_str(), drawn.line2.as_str()],
                    "id": r.tab,
                    "window": r.window.0,
                    "agent": agent.word(),
                    "name": r.name,
                    "task": r.task,
                    "state": r.state.word(),
                    "line1": r.line1,
                    "line2": r.line2,
                    "hooks": r.hooks,
                })
            })
            .collect()
    }
}

/// The list's clicks.
pub(crate) fn wire_agents(app: &AppWindow, win: WinId) {
    app.on_agent_open(move |id| {
        if let Ok(id) = id.parse::<u64>() {
            with_win(win, move |c| c.agent_clicked(id));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list is drawn and the state written only when a look finds a change.
    #[test]
    fn two_looks_at_plain_terminals_find_no_change() {
        let look = || plain_rows(vec![4, 9], WinId(2)).collect::<Vec<_>>();
        let first = look();
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(first, look());
        assert_eq!(first[1].line1, "Terminal 2");
    }

    /// Audit 2026-12-25: the task typed in a private window stood in every normal window's sidebar.
    #[test]
    fn a_private_window_s_task_is_drawn_in_private_windows_only() {
        let lines = |task: &str| agents::lines("Claude", task, State::NeedsYou, Duration::ZERO);
        let (line1, line2) = lines("My secret plan");
        let row = |far| Row {
            tab: 7,
            window: WinId(2),
            agent: Some(Agent::Claude),
            letter: String::new(),
            name: "Claude".into(),
            task: "My secret plan".into(),
            state: State::NeedsYou,
            since: Some(Instant::now()),
            hooks: true,
            line1: line1.clone(),
            line2: line2.clone(),
            far,
        };
        let list = AgentList {
            rows: vec![row(Some(lines(""))), row(None)],
            ..AgentList::default()
        };
        list.draw();
        let first = |m: &slint::VecModel<AgentRow>, i| m.row_data(i).unwrap().line1;
        assert_eq!(first(&list.model, 0), "Claude");
        assert_eq!(
            list.model.row_data(0).unwrap().line2,
            "Needs you \u{b7} now"
        );
        assert_eq!(first(&list.private, 0), "My secret plan");
        assert_eq!(first(&list.model, 1), "My secret plan");
        let r = list.model.row_data(0).unwrap();
        assert_eq!((r.window, r.needs), (2, true));
    }
}
