//! The window's side of the quick message bar's model list (docs/quick-message.md 2.7; the pure part is
//! `quick_agent.rs`): the tools this PC has and their models, read off the UI thread, the pick for each open, what runs
//! in the terminal, the list's rows in the bar's window, and the saved pick.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::quick_agent::{self, Agent, DEFAULT, ListRow, Model, Pick, Running};
use crate::{Ctl, PickRow, quick_prefs, with_win};

/// The longest `agy models` may take, and the most of its output read.
const AGY_WAIT: Duration = Duration::from_secs(20);
const AGY_OUT_MAX: u64 = 256 * 1024;
/// The largest Codex model cache read (it was 595 KB on this PC, 2026-12-10).
const CODEX_CACHE_MAX: u64 = 8 * 1024 * 1024;
/// The bar's menus as its window numbers them: none, and the models (the chip, Ctrl+M or Alt+A); 3 is the prompts'.
const MENU_NONE: i32 = 0;
const MENU_MODELS: i32 = 2;

/// The model list's part of the controller.
pub struct Picker {
    settings_file: PathBuf,
    /// The last pick (None until the person picked or sent once).
    pub saved: Option<Pick>,
    /// The pick of the bar now (this open).
    pub pick: Pick,
    /// The tools this PC has (None until looked for).
    tools: Option<Vec<Agent>>,
    /// The models read from this PC (None until read, an empty list when they could not be: the fallback list shows).
    codex: Option<Vec<Model>>,
    agy: Option<Vec<Model>>,
    /// The list's rows as the bar's window shows them (a pick is its row's number).
    rows: Vec<ListRow>,
    /// The person picked in this open of the bar.
    touched: bool,
    /// A look at the tools and their models runs now.
    loading: bool,
    e2e: bool,
    /// Under the e2e, the stand-in each built-in agent starts as (never the real tool; none set: it is not started).
    pub e2e_cmds: HashMap<Agent, String>,
    /// The terminal tab whose "replies are in the terminal" notice was shown (once per agent start).
    pub noticed: Option<u64>,
    /// The menu open as the bar last said (0 none, 2 the models, 3 the prompts), and the picks made (e2e).
    pub menu: i32,
    pub picks: u64,
}

impl Picker {
    pub fn new(profile: &Path, e2e: bool) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let saved = quick_agent::saved_pick(
            &crate::settings_file::read(&settings_file).get(quick_prefs::SETTINGS_KEY),
        );
        Self {
            settings_file,
            pick: saved.clone().unwrap_or_default(),
            saved,
            // Under the e2e nothing of the person's PC is looked at: every tool, with its fallback list.
            tools: e2e.then(|| Agent::ALL.to_vec()),
            codex: None,
            agy: None,
            rows: Vec::new(),
            touched: false,
            loading: false,
            e2e,
            e2e_cmds: HashMap::new(),
            noticed: None,
            menu: MENU_NONE,
            picks: 0,
        }
    }

    /// The models of `agent` as the list shows them: none while they are still being read, its fallback list when they
    /// could not be.
    pub fn models(&self, agent: Agent) -> Vec<Model> {
        let (read, fallback): (_, fn() -> Vec<Model>) = match agent {
            Agent::Claude => return quick_agent::claude_models(),
            Agent::Codex => (&self.codex, quick_agent::codex_fallback),
            Agent::Agy => (&self.agy, quick_agent::agy_fallback),
        };
        match read {
            Some(list) if !list.is_empty() => list.clone(),
            None if !self.e2e => Vec::new(),
            _ => fallback(),
        }
    }

    /// The name the chip shows for `model` of `agent`: the tool's own name for a model the bar does not know
    /// ([`DEFAULT`]), an id no list holds as it is.
    fn model_name(&self, agent: Agent, model: &str) -> String {
        if model == DEFAULT {
            return agent.name().into();
        }
        let find = |list: Vec<Model>| list.into_iter().find(|m| m.id == model).map(|m| m.name);
        find(self.models(agent))
            .or_else(|| match agent {
                Agent::Claude => None,
                Agent::Codex => find(quick_agent::codex_fallback()),
                Agent::Agy => find(quick_agent::agy_fallback()),
            })
            .unwrap_or_else(|| model.to_string())
    }

    /// The pick for a new open: the tool that runs (the chip shows it, so Enter never ends a session the bar did not
    /// say it would), with the last model picked for it when that was saved for the same tool; with nothing running,
    /// [`quick_agent::first_pick`].
    fn pick_for_open(&self, running: Option<&Running>) -> Pick {
        match (running, self.saved.as_ref()) {
            (Some(r), Some(p)) if p.agent == r.agent && p.model != DEFAULT => p.clone(),
            (Some(r), _) => Pick {
                agent: r.agent,
                model: r.model.clone(),
            },
            // Not looked for yet: the last pick as it is.
            (None, saved) => match self.tools.as_deref() {
                Some(tools) => quick_agent::first_pick(saved, tools, |a| {
                    let read = a != Agent::Agy || self.agy.as_ref().is_some_and(|l| !l.is_empty());
                    quick_agent::or_keep(saved, a, read, self.models(a))
                }),
                None => quick_agent::first_pick(saved, &Agent::ALL, |_| Vec::new()),
            },
        }
    }
}

/// The Codex model cache's path: `%CODEX_HOME%`, else `%USERPROFILE%\.codex`.
fn codex_cache() -> Option<PathBuf> {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".codex")))?;
    Some(home.join("models_cache.json"))
}

/// Codex's models from its cache (a worker thread only).
fn read_codex() -> Option<Vec<Model>> {
    let file = std::fs::File::open(codex_cache()?).ok()?; // sync-ok: the models worker thread
    let bytes = fb_guard::read_capped(file, CODEX_CACHE_MAX).ok()?;
    quick_agent::parse_codex_cache(&bytes)
}

/// Where the program `name` is in the folders `dirs` (PATH's), as a shell would find it: `name.exe`, or an npm-style
/// shim (`.cmd`, `.bat`, `.ps1`). The app's own helper folder is passed over: its `claude.exe` starts the person's
/// Claude Code and is there without one.
fn find_program(name: &str, dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let own = Path::new("helper").join("bin");
    dirs.into_iter()
        .filter(|d| d.is_absolute() && !d.ends_with(&own))
        .flat_map(|d| ["exe", "cmd", "bat", "ps1"].map(|ext| d.join(format!("{name}.{ext}"))))
        .find(|f| f.is_file()) // sync-ok: the models worker thread
}

/// [`find_program`] on this PC's PATH (a worker thread only: a folder of a network drive can be slow).
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_program(name, std::env::split_paths(&path))
}

/// The tools this PC has (a worker thread only).
fn find_tools() -> Vec<Agent> {
    (Agent::ALL.into_iter())
        .filter(|a| on_path(a.word()).is_some())
        .collect()
}

/// How `agy` runs: its `.exe`, or a shim through `cmd /c` or PowerShell (Rust's `Command` finds only `.exe` by
/// itself). None when PATH has none.
fn agy_command() -> Option<std::process::Command> {
    let file = on_path("agy")?;
    Some(match file.extension().and_then(|e| e.to_str()) {
        Some("exe") => std::process::Command::new(file),
        Some("ps1") => {
            let mut c = std::process::Command::new("powershell");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(file);
            c
        }
        _ => {
            let mut c = std::process::Command::new("cmd");
            c.arg("/d").arg("/c").arg(file);
            c
        }
    })
}

/// Ends process `pid` and the processes it started (a shim's `node` would keep the output pipe open).
fn kill_tree(pid: u32) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status(); // sync-ok: the models worker thread
}

/// Antigravity's models from `agy models` (a worker thread only): started with no window, ended with its children
/// after [`AGY_WAIT`].
fn run_agy() -> Option<Vec<Model>> {
    use std::io::Read as _;
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(mut cmd) = agy_command() else {
        log::info!("agy is not on PATH: Antigravity's fallback models");
        return None;
    };
    let mut child = cmd
        .arg("models")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("fb-agy-models".into())
        .spawn(move || {
            let mut text = String::new();
            let _ = out.take(AGY_OUT_MAX).read_to_string(&mut text);
            let _ = tx.send(text);
        })
        .ok()?;
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < AGY_WAIT => {
                std::thread::sleep(Duration::from_millis(100)); // sync-ok: the models worker thread
            }
            _ => {
                log::warn!("agy models took too long: ended");
                kill_tree(child.id());
                let _ = child.kill();
                break;
            }
        }
    }
    let text = rx.recv_timeout(Duration::from_secs(2)).ok()?; // sync-ok: the models worker thread
    let _ = reader.join(); // sync-ok: the reader ended (it sent its text)
    let list = quick_agent::parse_agy_models(&text);
    (!list.is_empty()).then_some(list)
}

impl Ctl {
    /// Looks for the tools this PC has and reads their models, on a thread of its own, at each open of the bar (a tool
    /// installed meanwhile shows at the next one); `agy models` takes seconds, so its list is read once. Not under the
    /// e2e: nothing of the person's is read and no tool is run.
    pub(crate) fn picker_load(&mut self) {
        let win = self.win_id;
        if self.win.picker.loading || self.win.picker.e2e {
            return;
        }
        self.win.picker.loading = true;
        // Another window read them.
        if let Some(l) = self.chat.agy.as_ref().filter(|l| !l.is_empty()) {
            self.win.picker.agy = Some(l.clone());
        }
        let agy_known = (self.win.picker.agy.as_ref()).is_some_and(|l| !l.is_empty());
        let spawned = std::thread::Builder::new()
            .name("fb-agent-models".into())
            .spawn(move || {
                let tools = find_tools();
                let codex =
                    (tools.contains(&Agent::Codex)).then(|| read_codex().unwrap_or_default());
                let ask_agy = tools.contains(&Agent::Agy) && !agy_known;
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.picker_found(tools, codex, !ask_agy));
                });
                if ask_agy {
                    let agy = run_agy().unwrap_or_default();
                    let _ = slint::invoke_from_event_loop(move || {
                        with_win(win, move |c| c.picker_agy(agy));
                    });
                }
            });
        if let Err(e) = spawned {
            self.win.picker.loading = false;
            log::warn!("the tools' models: {e}");
        }
    }

    /// The worker found the tools, and Codex's models (empty: they could not be read; the fallback list shows).
    fn picker_found(&mut self, tools: Vec<Agent>, codex: Option<Vec<Model>>, done: bool) {
        let p = &mut self.win.picker;
        if p.tools.as_ref() != Some(&tools) {
            let words: Vec<&str> = tools.iter().map(|a| a.word()).collect();
            log::info!("the AI tools on this PC: {words:?}");
        }
        if let Some(l) = codex.as_ref().filter(|_| p.codex != codex) {
            log::info!("codex models: {} read", l.len());
        }
        p.tools = Some(tools.clone());
        p.codex.clone_from(&codex);
        p.loading = !done;
        self.chat_tools_found(&tools, codex.as_ref());
        self.picker_news();
    }

    /// Antigravity's models came from the worker (empty: they could not be read).
    fn picker_agy(&mut self, list: Vec<Model>) {
        log::info!("agy models: {} read", list.len());
        self.win.picker.agy = Some(list.clone());
        self.win.picker.loading = false;
        self.chat_agy_found(list);
        self.picker_news();
    }

    /// The list changed: the pick goes with it while the person made none in this open and nothing runs (the last
    /// pick's tool may be gone, or its model).
    fn picker_news(&mut self) {
        let running = self.bar_runs_at_open();
        if running.is_none() && !self.win.picker.touched {
            let chat = self.bar_pick_of_chat();
            self.win.picker.pick = chat.unwrap_or_else(|| self.win.picker.pick_for_open(None));
        }
        self.sync_picker();
        self.write_state();
    }

    /// What runs in the terminal's tab in front: a Claude Code session (its helper said so), else the agent the bar
    /// started there or the tab's start line names, while it starts, or after while its process runs
    /// (`term::agent_live`). None: no tab, an ended one, or a shell only.
    pub(crate) fn quick_running(&self) -> Option<Running> {
        self.running_in(self.win.term.panel.as_ref()?.active_tab()?)
    }

    /// The terminal tab with an agent in it that a text of the app's own goes to: the one in front, else the one made
    /// last. One that is away for a moment counts too (Claude Code starts its helper again on `/mcp`).
    pub(crate) fn quick_agent_tab(&self) -> Option<u64> {
        let panel = self.win.term.panel.as_ref()?;
        let old = self.win.quick.restart_old();
        let has = |t: &&crate::term::TermTab| {
            let seen = self.win.quick.sessions.get(&t.id);
            Some(t.id) != old
                && !t.ended()
                && (self.running_in(t).is_some()
                    || seen.is_some_and(|s| s.agent.is_some() && !s.gone()))
        };
        (panel.active_tab().filter(has))
            .or_else(|| panel.tabs.iter().rev().find(has))
            .map(|t| t.id)
    }

    /// The terminal tab where Claude Code was started and is not connected yet ([`crate::term::TermTab::claude_comes`]):
    /// the one in front, else the one made last.
    pub(crate) fn quick_coming_tab(&self) -> Option<u64> {
        let panel = self.win.term.panel.as_ref()?;
        let old = self.win.quick.restart_old();
        let comes = |t: &&crate::term::TermTab| Some(t.id) != old && t.claude_comes();
        (panel.active_tab().filter(comes))
            .or_else(|| panel.tabs.iter().rev().find(comes))
            .map(|t| t.id)
    }

    /// What runs in the terminal tab `t`.
    fn running_in(&self, t: &crate::term::TermTab) -> Option<Running> {
        if t.ended() {
            return None;
        }
        let known = t.agent.clone().or_else(|| {
            t.start_line
                .as_deref()
                .and_then(quick_agent::agent_of_command)
        });
        if t.hooked() {
            let model = known
                .filter(|k| k.agent == Agent::Claude)
                .map_or_else(|| DEFAULT.to_string(), |k| k.model);
            return Some(Running {
                agent: Agent::Claude,
                model,
            });
        }
        if t.loading.is_some() {
            return known;
        }
        crate::term::agent_live(t)
            .then(|| t.agent.clone())
            .flatten()
    }

    /// The bar opens: its pick and its list. The tools and their models are looked for off the UI thread.
    pub(crate) fn picker_open(&mut self) {
        self.picker_load();
        let running = self.bar_runs_at_open();
        let chat = self.bar_pick_of_chat();
        self.win.picker.pick =
            chat.unwrap_or_else(|| self.win.picker.pick_for_open(running.as_ref()));
        self.win.picker.touched = false;
        self.win.picker.menu = MENU_NONE;
        self.sync_picker();
    }

    /// Who the bar's field says it writes to: the agent in the terminal tab in front by its number ("Claude 2") when it
    /// is the pick, else the pick.
    pub(crate) fn quick_to_name(&self) -> String {
        let pick = &self.win.picker.pick;
        if self.quick_chat_on() {
            return pick.agent.name().into();
        }
        let title = (self.quick_running().filter(|r| r.agent == pick.agent))
            .and_then(|_| self.win.term.panel.as_ref()?.active_tab())
            .and_then(|t| self.win.quick.sessions.get(&t.id))
            .map(crate::agents::Session::title)
            .filter(|t| !t.is_empty());
        title.unwrap_or_else(|| pick.agent.name().into())
    }

    /// The bar's window shows the pick (the chip's icon and name), the restart line and the list.
    pub(crate) fn sync_picker(&mut self) {
        let running = self.bar_runs();
        let p = &mut self.win.picker;
        let old = std::mem::take(&mut p.rows);
        p.rows = quick_agent::list_rows(p.tools.as_deref().unwrap_or_default(), |a| p.models(a));
        let p = &self.win.picker;
        let pick = &p.pick;
        let on = p.rows.iter().position(|r| r.is(pick));
        // The line under the pill, with Undo, whenever Enter restarts the terminal: another tool, or a model the tool
        // takes only at its start (Codex, Antigravity).
        let pending = quick_agent::restarts(pick, running.as_ref());
        let name = p.model_name(pick.agent, &pick.model);
        let note = match running.as_ref() {
            Some(r) if r.agent == pick.agent => {
                format!("Restarts {} with {name}", pick.agent.name())
            }
            _ => format!("Restarts the terminal with {}", pick.agent.name()),
        };
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        w.set_agent_icon(pick.agent.index());
        w.set_agent_name(pick.agent.name().into());
        w.set_to_name(self.quick_to_name().into());
        w.set_model_name(name.into());
        w.set_has_models(!p.rows.is_empty());
        w.set_model_changed(quick_agent::model_changes(pick, running.as_ref()));
        let was_pending = w.get_pending();
        w.set_pending(pending);
        w.set_note_text(note.into());
        w.set_model_on(on.map_or(-1, |i| i as i32));
        let changed = p.rows != old;
        if changed {
            // The row under the keys stays the same model when others come in before it.
            let hi = usize::try_from(w.get_hi()).ok().and_then(|i| old.get(i));
            if let Some(i) = hi.and_then(|h| p.rows.iter().position(|r| r == h))
                && w.get_menu() == MENU_MODELS
            {
                w.set_hi(i as i32);
            }
        }
        let mut last = None;
        let rows: Vec<PickRow> = p
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| PickRow {
                name: r.model.name.as_str().into(),
                on: Some(i) == on,
                hint: "".into(),
                icon: r.agent.index(),
                first: last.replace(r.agent).is_some_and(|a| a != r.agent),
            })
            .collect();
        w.set_model_rows(ModelRc::new(VecModel::from(rows)));
        if was_pending != pending || (changed && p.menu != MENU_NONE) {
            self.quick_window_reshape();
        }
    }

    /// A pick in the list (its row `i`): the next open and the next start of the browser begin with it.
    pub(crate) fn picker_model(&mut self, i: i32) {
        let row = usize::try_from(i)
            .ok()
            .and_then(|i| self.win.picker.rows.get(i));
        let Some(ListRow { agent, model }) = row.cloned() else {
            return;
        };
        self.win.picker.pick = Pick {
            agent,
            model: model.id,
        };
        self.win.picker.touched = true;
        self.win.picker.picks += 1;
        self.chat.bar_picked = true;
        self.save_pick();
        self.sync_picker();
        self.write_state();
    }

    /// Undo on the restart line (or Escape): the tool that runs, and its model, are the pick again.
    pub(crate) fn picker_undo(&mut self) {
        if let Some(r) = self.quick_running() {
            self.win.picker.pick = Pick {
                agent: r.agent,
                model: r.model,
            };
            self.win.picker.touched = true;
            self.save_pick();
        }
        self.sync_picker();
        self.write_state();
    }

    /// A menu opened or closed (0 none, 2 the models): the window grows for it and its shape takes it in.
    pub(crate) fn picker_menu(&mut self, m: i32) {
        let was = std::mem::replace(&mut self.win.picker.menu, m);
        self.quick_window_reshape();
        // The models' list shut over a prompt's name: the prompts come back, so Enter takes the prompt again.
        if (was, m) == (MENU_MODELS, MENU_NONE)
            && self.shell.quick() == crate::shell::Omni::Open
            && !self.win.quick.slash_shut
            && (self.win.qwin.component()).is_some_and(|w| w.get_text().starts_with('/'))
        {
            self.quick_typed();
        }
        self.write_state();
    }

    /// The pick is remembered across starts (`settings.json` `quick_message.agent` and `.model`), a model the bar does
    /// not know ([`DEFAULT`]) is not.
    pub(crate) fn save_pick(&mut self) {
        let p = self.win.picker.pick.clone();
        if p.model == DEFAULT || self.win.picker.saved.as_ref() == Some(&p) {
            return;
        }
        // Every window: the next bar opened in another one begins with it, and never saves an older one over it.
        self.each_window(|c| c.win.picker.saved = Some(p.clone()));
        let file = self.win.picker.settings_file.clone();
        crate::settings_writer::later(
            "the quick message's pick",
            move || {
                quick_prefs::save_field(&file, "agent", serde_json::json!(p.agent.word()))?;
                quick_prefs::save_field(&file, "model", serde_json::json!(p.model))
            },
            |_, _| {},
        );
    }

    /// The pick has run (the message went, or the terminal restarted with it): the tab's agent and model are the pick.
    pub(crate) fn picker_ran(&mut self, tab: Option<u64>) {
        let run = Running {
            agent: self.win.picker.pick.agent,
            model: self.win.picker.pick.model.clone(),
        };
        self.picker_ran_as(tab, run);
        self.save_pick();
    }

    /// Tab `tab` (None: the one in front) runs `run` now ([`DEFAULT`]: the model it ran with stays when it is the same
    /// agent).
    pub(crate) fn picker_ran_as(&mut self, tab: Option<u64>, run: Running) {
        if let Some(panel) = self.win.term.panel.as_mut() {
            let id = tab.unwrap_or_else(|| panel.active_tab().map_or(0, |t| t.id));
            // Default changes nothing: the model it ran with stays.
            let model = if run.model == DEFAULT {
                panel
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.agent.as_ref())
                    .filter(|a| a.agent == run.agent)
                    .map_or_else(|| DEFAULT.to_string(), |a| a.model.clone())
            } else {
                run.model.clone()
            };
            panel.set_agent(
                id,
                Running {
                    agent: run.agent,
                    model,
                },
            );
        }
    }

    /// The command that starts `line` (a start line of [`quick_agent`]) for `agent`. Under the e2e only a stand-in: the
    /// one set for the tool (the line's flags after it), or for Claude with none set the test's start command
    /// (`TermUi::test_start`); else nothing.
    pub(crate) fn agent_start_cmd(
        &self,
        agent: Agent,
        line: &str,
    ) -> Option<crate::term::StartCmd> {
        let name = Some(agent.name().to_string());
        let line = if self.e2e {
            match self.win.picker.e2e_cmds.get(&agent) {
                Some(cmd) => {
                    let flags = line.split_once(' ').map(|(_, f)| f).unwrap_or_default();
                    format!("{cmd} {flags}").trim().to_string()
                }
                None if agent == Agent::Claude => {
                    let start = self.win.term.start_cmd();
                    return start.map(|s| crate::term::StartCmd { name, ..s });
                }
                None => return None,
            }
        } else {
            line.to_string()
        };
        Some(crate::term::StartCmd {
            bytes: format!("{line}\r").into_bytes(),
            name,
        })
    }

    /// A pointer on the open bar through its window, as the person's (e2e; `what`: see `e2e::Cmd::QuickClick`). The
    /// bar's own TouchAreas and callbacks run.
    pub(crate) fn quick_click_e2e(&mut self, what: &str, n: usize) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let Some(w) = self.win.qwin.component() else {
            log::warn!("e2e: no quick bar to click");
            return;
        };
        let row_h = w.get_row_h();
        let (x, y) = match what {
            "chip" | "hover-chip" => (w.get_chip_cx(), w.get_chip_cy()),
            "row" => (w.get_row0_cx(), w.get_row0_cy() + row_h * n as f32),
            "pick" | "hover-pick" => (w.get_pick_cx(), w.get_pick_cy()),
            "send" => (w.get_send_cx(), w.get_send_cy()),
            "attach-x" => (w.get_att_x_cx(), w.get_att_y() + w.get_att_h() / 2.0),
            _ => (w.get_undo_cx(), w.get_undo_cy()),
        };
        let win = w.window();
        let position = slint::LogicalPosition::new(x, y);
        win.dispatch_event(WindowEvent::PointerMoved { position });
        if !what.starts_with("hover-") {
            for press in [true, false] {
                let button = PointerEventButton::Left;
                win.dispatch_event(if press {
                    WindowEvent::PointerPressed { position, button }
                } else {
                    WindowEvent::PointerReleased { position, button }
                });
            }
        }
        win.request_redraw();
    }

    /// The e2e state's part.
    pub(crate) fn picker_json(&self) -> serde_json::Value {
        let running = self.bar_runs();
        let p = &self.win.picker;
        let w = self.win.qwin.component();
        serde_json::json!({
            "agent": p.pick.agent.word(),
            "model": p.pick.model,
            "saved": p.saved.as_ref().map(|s| [s.agent.word(), s.model.as_str()]),
            "running": running.as_ref().map(|r| [r.agent.word(), r.model.as_str()]),
            "pending": quick_agent::restarts(&p.pick, running.as_ref()),
            "note": w.map(|w| w.get_note_text().to_string()),
            "model_changes": quick_agent::model_changes(&p.pick, running.as_ref()),
            "rows": p.rows.iter().map(|r| [r.agent.word(), r.model.id.as_str()]).collect::<Vec<_>>(),
            "menu": w.map(crate::QuickWindow::get_menu),
            "hi": w.map(crate::QuickWindow::get_hi),
            "kb": w.map(crate::QuickWindow::get_kb),
            "shown_name": w.map(|w| w.get_agent_name().to_string()),
            "to_name": w.map(|w| w.get_to_name().to_string()),
            "shown_model": w.map(|w| w.get_model_name().to_string()),
            "shown_pending": w.map(crate::QuickWindow::get_pending),
            "has_models": w.map(crate::QuickWindow::get_has_models),
            "icon": w.map(crate::QuickWindow::get_agent_icon),
            "tip": w.map(|w| w.get_tip_text().to_string()),
            "tip_shown": w.map(crate::QuickWindow::get_tip_shown),
            "extra_h": w.map(crate::QuickWindow::get_extra_h),
            "picks": p.picks,
            "noticed": p.noticed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(agent: Agent, model: &str) -> Pick {
        Pick {
            agent,
            model: model.into(),
        }
    }

    fn run(agent: Agent, model: &str) -> Running {
        Running {
            agent,
            model: model.into(),
        }
    }

    #[test]
    fn a_new_open_takes_what_runs_with_the_last_model_picked_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Picker::new(dir.path(), true);
        let claude = run(Agent::Claude, DEFAULT);
        // Nothing picked yet: a session the person started keeps the model it runs.
        assert_eq!(p.pick_for_open(Some(&claude)), pick(Agent::Claude, DEFAULT));
        assert_eq!(p.model_name(Agent::Claude, DEFAULT), "Claude");
        // The last pick was another tool: what runs wins (Enter must not end a session the bar did not show).
        p.saved = Some(pick(Agent::Codex, "gpt-6-sol"));
        assert_eq!(p.pick_for_open(Some(&claude)), pick(Agent::Claude, DEFAULT));
        // The same tool: its last model picked.
        p.saved = Some(pick(Agent::Claude, "opus"));
        assert_eq!(p.pick_for_open(Some(&claude)).model, "opus");
        // Saved by an older version with no model: the one that runs.
        p.saved = Some(pick(Agent::Claude, DEFAULT));
        let haiku = run(Agent::Claude, "haiku");
        assert_eq!(p.pick_for_open(Some(&haiku)).model, "haiku");
    }

    #[test]
    fn a_new_open_with_nothing_running_takes_the_last_pick_else_claude_sonnet() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Picker::new(dir.path(), false);
        // Before the tools were looked for, and after.
        assert_eq!(p.pick_for_open(None), pick(Agent::Claude, "sonnet"));
        p.saved = Some(pick(Agent::Agy, "gemini-4-neon-medium"));
        assert_eq!(p.pick_for_open(None), p.saved.clone().unwrap());
        p.tools = Some(vec![Agent::Claude, Agent::Codex]);
        assert_eq!(p.pick_for_open(None), pick(Agent::Claude, "sonnet"));
        // Its tool is there and its list is still being read: the last pick, by its name.
        p.tools = Some(vec![Agent::Agy]);
        assert_eq!(p.pick_for_open(None), p.saved.clone().unwrap());
        assert!(p.models(Agent::Agy).is_empty());
        assert_eq!(
            p.model_name(Agent::Agy, "gemini-4-neon-medium"),
            "Gemini 4 Neon"
        );
        // It could not be read: the fallback list.
        p.agy = Some(Vec::new());
        assert_eq!(p.models(Agent::Agy), quick_agent::agy_fallback());
        assert_eq!(p.model_name(Agent::Codex, "gpt-x"), "gpt-x");
    }

    #[test]
    fn the_saved_pick_is_read_at_the_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(fb_win::names::SETTINGS_FILE),
            r#"{"quick_message": {"key": "Ctrl+Space", "agent": "agy", "model": "gemini-4-neon-medium"}}"#,
        )
        .unwrap();
        let p = Picker::new(dir.path(), true);
        assert_eq!(p.pick, pick(Agent::Agy, "gemini-4-neon-medium"));
    }

    #[test]
    fn a_tool_is_found_as_a_program_or_a_shim_but_not_as_the_app_s_own() {
        let dir = tempfile::tempdir().unwrap();
        let at = |d: &str| dir.path().join(d);
        let put = |d: &str, f: &str| {
            std::fs::create_dir_all(at(d)).unwrap();
            std::fs::write(at(d).join(f), "").unwrap();
        };
        put("helper/bin", "claude.exe");
        put("npm", "codex.ps1");
        put("npm", "codex.cmd");
        let dirs = || [at("missing"), at("helper").join("bin"), at("npm")];
        assert_eq!(find_program("claude", dirs()), None, "the app's own only");
        assert_eq!(
            find_program("codex", dirs()),
            Some(at("npm").join("codex.cmd"))
        );
        put("local", "claude.exe");
        let more = dirs().into_iter().chain([at("local")]);
        assert_eq!(
            find_program("claude", more),
            Some(at("local").join("claude.exe"))
        );
        assert_eq!(find_program("agy", dirs()), None);
    }
}
