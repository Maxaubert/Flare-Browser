//! The window's side of the agent list (docs/quick-message.md 2.8, `agents.rs`): the rows of every window's terminal
//! tabs, the same in every window's sidebar, and the click that goes to an agent.
//!
//! The rows are looked at on each terminal's tick, and at once after a hook's request, a closed tab or a closed window.
//! They are one Slint model that all windows draw. The task line is the person's own words: never in a log or a file.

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
    hooks: bool,
    line1: String,
    line2: String,
}

/// The app's agent list.
#[derive(Default)]
pub(crate) struct AgentList {
    pub(crate) rows: Vec<Row>,
    model: Rc<slint::VecModel<AgentRow>>,
    looked: Option<Instant>,
}

impl AgentList {
    /// The list in window `app`: one model for all of them.
    pub(crate) fn show_in(&self, app: &AppWindow) {
        app.set_agents(slint::ModelRc::from(Rc::clone(&self.model)));
    }

    /// The model takes the rows, only the ones that changed (a click under way stays on its row).
    fn draw(&self) {
        for (i, r) in self.rows.iter().enumerate() {
            let new = AgentRow {
                id: r.tab.to_string().into(),
                icon: r.agent.unwrap_or(Agent::Custom).index(),
                letter: r.letter.as_str().into(),
                line1: r.line1.as_str().into(),
                line2: r.line2.as_str().into(),
                needs: r.state == State::NeedsYou,
            };
            match self.model.row_data(i) {
                None => self.model.push(new),
                Some(old) if old != new => self.model.set_row_data(i, new),
                Some(_) => {}
            }
        }
        while self.model.row_count() > self.rows.len() {
            self.model.remove(self.model.row_count() - 1);
        }
    }
}

/// The numbers taken, by the agents' names.
type Numbers = Vec<(String, u32)>;

fn note_numbers(ui: &WinUi, all: &mut Numbers) {
    for s in ui.quick.sessions.values() {
        if let Some((_, name)) = s.agent.as_ref()
            && s.number > 0
        {
            all.push((name.clone(), s.number));
        }
    }
}

/// The rows of one window's terminal tabs. `gone`: the tabs whose agent ended just now. `looked`: the person has this
/// window in front.
fn look_at(
    id: WinId,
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
        rows.push(Row {
            tab,
            window: id,
            agent: Some(agent),
            letter: custom.shown_letter(),
            name: title,
            task: s.task.clone(),
            state,
            hooks: facts.hooked,
            line1,
            line2,
        });
    }
    // With one tab there is nothing to go to.
    if rows.len() + plain.len() > 1 {
        rows.extend(plain.into_iter().zip(1..).map(|(tab, n)| Row {
            tab,
            window: id,
            agent: None,
            letter: ">".into(),
            name: String::new(),
            task: String::new(),
            state: State::Ready,
            hooks: false,
            line1: if n == 1 {
                "Terminal".into()
            } else {
                format!("Terminal {n}")
            },
            line2: "No agent".into(),
        }));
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
        note_numbers(&self.win, &mut numbers);
        self.parked
            .values()
            .for_each(|ui| note_numbers(ui, &mut numbers));
        let front = self.shell.front();
        let looks = |id: WinId, ui: &WinUi| {
            // A parked window is never Windows' front one: under the e2e the one used last counts.
            id == front && (self.e2e || crate::quick_dot::in_front(ui.hwnd))
        };
        let looked = looks(here, &self.win);
        rows.extend(look_at(
            here,
            &mut self.win,
            looked,
            &mut numbers,
            &mut gone,
            now,
        ));
        for (id, ui) in &mut self.parked {
            let looked = looks(*id, ui);
            rows.extend(look_at(*id, ui, looked, &mut numbers, &mut gone, now));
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

    /// A click on an agent's row (or "Open terminal" on its card): its window comes forward with its terminal tab in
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
        if self.win.term.dock.open {
            self.focus_terminal();
        } else {
            self.show_terminal();
        }
        if self.win.qwin.shown {
            self.sync_picker();
        }
        self.drop_blocking(id);
        self.agents_changed();
    }

    /// The e2e state's `terminals`: the tabs of the rows with no agent.
    pub(crate) fn plain_json(&self) -> serde_json::Value {
        let rows = self.agents.rows.iter();
        rows.filter(|r| r.agent.is_none()).map(|r| r.tab).collect()
    }

    /// The e2e state's `agents`.
    pub(crate) fn agents_json(&self) -> serde_json::Value {
        self.agents
            .rows
            .iter()
            .filter_map(|r| r.agent.map(|a| (r, a)))
            .map(|(r, agent)| {
                serde_json::json!({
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
            with_win(win, move |c| c.open_agent(id));
        }
    });
}
