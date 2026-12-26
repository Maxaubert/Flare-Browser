//! The window's side of the quick message bar's agent and model pickers (docs/quick-message.md 2.7; the pure part is
//! `quick_agent.rs`): the pick for each open, what runs in the terminal, the menus' rows in the bar's window, the
//! models read from this PC off the UI thread, the saved picks and the custom agent's settings.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::quick_agent::{
    self, Agent, AgentPrefs, CustomAgent, DEFAULT, How, Model, Pick, Running,
};
use crate::{Ctl, PickRow, quick_prefs, with_win};

/// The longest `agy models` may take, and the most of its output read.
const AGY_WAIT: Duration = Duration::from_secs(20);
const AGY_OUT_MAX: u64 = 256 * 1024;
/// The largest Codex model cache read (it was 595 KB on this PC, 2026-12-10).
const CODEX_CACHE_MAX: u64 = 8 * 1024 * 1024;
/// How long after the last keystroke the custom agent's settings are written.
const CUSTOM_SAVE_WAIT: Duration = Duration::from_millis(400);

/// The pickers' part of the controller.
pub struct Picker {
    settings_file: PathBuf,
    /// The saved picks and the custom agent.
    pub prefs: AgentPrefs,
    /// The pick of the bar now (this open).
    pub pick: Pick,
    /// The models read from this PC (None until read: the fallback lists show).
    codex: Option<Vec<Model>>,
    agy: Option<Vec<Model>>,
    load_started: bool,
    e2e: bool,
    /// Under the e2e, the stand-in each built-in agent starts as (never the real tool; none set: it is not started).
    pub e2e_cmds: HashMap<Agent, String>,
    /// The terminal tab whose "replies are in the terminal" notice was shown (once per agent start).
    pub noticed: Option<u64>,
    /// The menu open as the bar last said (0 none, 1 agent, 2 model), and the picks made (e2e).
    pub menu: i32,
    pub picks: u64,
    /// A failed save, said on the settings page in red ("" when none).
    pub save_note: String,
    custom_save: slint::Timer,
    custom_unsaved: bool,
}

impl Picker {
    pub fn new(profile: &Path, e2e: bool) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let prefs = AgentPrefs::from_json(
            &crate::settings_file::read(&settings_file).get(quick_prefs::SETTINGS_KEY),
        );
        Self {
            settings_file,
            pick: prefs.pick.clone().unwrap_or_default(),
            prefs,
            codex: None,
            agy: None,
            load_started: false,
            e2e,
            e2e_cmds: HashMap::new(),
            noticed: None,
            menu: 0,
            picks: 0,
            save_note: String::new(),
            custom_save: slint::Timer::default(),
            custom_unsaved: false,
        }
    }

    /// The models of `agent` as its menu lists them (Default first; none for a custom agent with no models).
    pub fn models(&self, agent: Agent) -> Vec<Model> {
        match agent {
            Agent::Claude => quick_agent::claude_models(),
            Agent::Codex => self
                .codex
                .clone()
                .unwrap_or_else(quick_agent::codex_fallback),
            Agent::Agy => self.agy.clone().unwrap_or_else(quick_agent::agy_fallback),
            Agent::Custom => self.prefs.custom.model_list(),
        }
    }

    /// The name the chip shows for `model` of `agent` (an id no list has any more shows as it is).
    fn model_name(&self, agent: Agent, model: &str) -> String {
        self.models(agent)
            .into_iter()
            .find(|m| m.id == model)
            .map(|m| m.name)
            .unwrap_or_else(|| {
                if model == DEFAULT {
                    "Default".into()
                } else {
                    model.to_string()
                }
            })
    }

    /// The pick for a new open: the agent that runs (the icon shows it, so Enter never ends a session the bar did not
    /// say it would), with the last model picked for it when that was saved for the same agent; with nothing running,
    /// the last pick (a custom agent no longer set up falls back to Claude), else Claude.
    fn pick_for_open(&self, running: Option<&Running>) -> Pick {
        let saved = self
            .prefs
            .pick
            .clone()
            .filter(|p| p.agent != Agent::Custom || self.prefs.custom.defined());
        match (running, saved) {
            (Some(r), Some(p)) if p.agent == r.agent => p,
            (Some(r), _) => Pick {
                agent: r.agent,
                model: r.model.clone(),
            },
            (None, Some(p)) => p,
            (None, None) => Pick::default(),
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

/// How `agy` runs: found on PATH as `agy.exe`, or an npm-style shim (`agy.cmd`, `agy.bat` through `cmd /c`, `agy.ps1`
/// through PowerShell). Rust's `Command` finds only `.exe` by itself. None when PATH has none.
fn agy_command() -> Option<std::process::Command> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for ext in ["exe", "cmd", "bat", "ps1"] {
            let file = dir.join(format!("agy.{ext}"));
            if !file.is_file() {
                continue;
            }
            let cmd = match ext {
                "exe" => std::process::Command::new(file),
                "ps1" => {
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
            };
            return Some(cmd);
        }
    }
    None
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
    /// Reads Codex's and Antigravity's models once, on a thread of its own (not under the e2e: its lists are the
    /// fallback ones, nothing of the person's is read and no agent is run).
    pub(crate) fn picker_load(&mut self) {
        let win = self.win_id;
        if self.win.picker.load_started || self.win.picker.e2e {
            return;
        }
        self.win.picker.load_started = true;
        let spawned = std::thread::Builder::new()
            .name("fb-agent-models".into())
            .spawn(move || {
                let codex = read_codex();
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.picker_loaded(Agent::Codex, codex));
                });
                let agy = run_agy();
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.picker_loaded(Agent::Agy, agy));
                });
            });
        if let Err(e) = spawned {
            log::warn!("the agents' models: {e}");
        }
    }

    /// A model list came from the worker (None: it could not be read; the fallback stays).
    fn picker_loaded(&mut self, agent: Agent, list: Option<Vec<Model>>) {
        log::info!(
            "{} models: {}",
            agent.word(),
            list.as_ref().map_or_else(
                || "the fallback list".to_string(),
                |l| format!("{} read", l.len())
            )
        );
        match agent {
            Agent::Codex => self.win.picker.codex = list,
            Agent::Agy => self.win.picker.agy = list,
            _ => {}
        }
        self.sync_picker();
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
                .and_then(|l| quick_agent::agent_of_command(l, &self.win.picker.prefs.custom))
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

    /// The bar opens: its pick and its menus' rows. The models are read from this PC once, off the UI thread, at the
    /// first open.
    pub(crate) fn picker_open(&mut self) {
        self.picker_load();
        let running = self.quick_running();
        self.win.picker.pick = self.win.picker.pick_for_open(running.as_ref());
        self.win.picker.menu = 0;
        self.sync_picker();
    }

    /// Who the bar's field says it writes to: the agent in the terminal tab in front by its number ("Claude 2") when it
    /// is the pick, else the pick.
    pub(crate) fn quick_to_name(&self) -> String {
        let pick = &self.win.picker.pick;
        let title = (self.quick_running().filter(|r| r.agent == pick.agent))
            .and_then(|_| self.win.term.panel.as_ref()?.active_tab())
            .and_then(|t| self.win.quick.sessions.get(&t.id))
            .map(crate::agents::Session::title)
            .filter(|t| !t.is_empty());
        title.unwrap_or_else(|| pick.agent.name(&self.win.picker.prefs.custom))
    }

    /// The bar's window shows the pick: the icon, the names, the chip, the restart line and the menus' rows.
    pub(crate) fn sync_picker(&mut self) {
        let running = self.quick_running();
        let p = &self.win.picker;
        let custom = &p.prefs.custom;
        let pick = &p.pick;
        let models = p.models(pick.agent);
        let agent_rows: Vec<PickRow> = Agent::ALL
            .into_iter()
            .map(|a| {
                if a == Agent::Custom && !custom.defined() {
                    PickRow {
                        name: "Custom (set up in Settings)".into(),
                        on: false,
                        dim: true,
                        hint: "".into(),
                    }
                } else {
                    PickRow {
                        name: a.name(custom).into(),
                        on: a == pick.agent,
                        dim: false,
                        hint: "".into(),
                    }
                }
            })
            .collect();
        let model_rows: Vec<PickRow> = models
            .iter()
            .map(|m| PickRow {
                name: m.name.as_str().into(),
                on: m.id == pick.model,
                dim: false,
                hint: "".into(),
            })
            .collect();
        let model_on = models.iter().position(|m| m.id == pick.model).unwrap_or(0);
        // The line under the pill, with Undo, whenever Enter restarts the terminal: another agent, or a model the agent
        // takes only at its start (Codex, Antigravity, a custom agent with a start flag).
        let pending = quick_agent::restarts(pick, running.as_ref(), custom);
        let note = match running.as_ref() {
            Some(r) if r.agent == pick.agent => format!(
                "Restarts {} with {}",
                pick.agent.name(custom),
                p.model_name(pick.agent, &pick.model)
            ),
            _ => format!("Restarts the terminal with {}", pick.agent.name(custom)),
        };
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        w.set_agent_icon(pick.agent.index());
        w.set_agent_letter(custom.shown_letter().into());
        w.set_agent_name(pick.agent.name(custom).into());
        w.set_to_name(self.quick_to_name().into());
        w.set_model_name(p.model_name(pick.agent, &pick.model).into());
        w.set_has_models(!models.is_empty());
        w.set_model_changed(quick_agent::model_changes(pick, running.as_ref()));
        let was_pending = w.get_pending();
        w.set_pending(pending);
        w.set_note_text(note.into());
        w.set_agent_on(pick.agent.index());
        w.set_model_on(model_on as i32);
        w.set_agent_rows(ModelRc::new(VecModel::from(agent_rows)));
        w.set_model_rows(ModelRc::new(VecModel::from(model_rows)));
        if was_pending != pending {
            self.quick_window_reshape();
        }
    }

    /// A pick in the agent menu (its row `i`). The custom agent with nothing set up cannot be picked (its row says
    /// where to set it up). Another agent's model starts at Default, the one that runs at the model it runs.
    pub(crate) fn picker_agent(&mut self, i: i32) {
        let Some(agent) = Agent::from_index(i) else {
            return;
        };
        if agent == Agent::Custom && !self.win.picker.prefs.custom.defined() {
            self.sync_picker();
            return;
        }
        if agent != self.win.picker.pick.agent {
            let running = self.quick_running();
            self.win.picker.pick = Pick {
                agent,
                model: running
                    .filter(|r| r.agent == agent)
                    .map_or_else(|| DEFAULT.to_string(), |r| r.model),
            };
        }
        self.win.picker.picks += 1;
        self.save_pick();
        self.sync_picker();
        self.write_state();
    }

    /// A pick in the model menu (its row `i`).
    pub(crate) fn picker_model(&mut self, i: i32) {
        let models = self.win.picker.models(self.win.picker.pick.agent);
        let Some(m) = usize::try_from(i).ok().and_then(|i| models.get(i)) else {
            return;
        };
        self.win.picker.pick.model = m.id.clone();
        self.win.picker.picks += 1;
        self.save_pick();
        self.sync_picker();
        self.write_state();
    }

    /// Undo on the restart line (or Escape): the agent that runs, and its model, are the pick again.
    pub(crate) fn picker_undo(&mut self) {
        if let Some(r) = self.quick_running() {
            self.win.picker.pick = Pick {
                agent: r.agent,
                model: r.model,
            };
            self.save_pick();
        }
        self.sync_picker();
        self.write_state();
    }

    /// A menu opened or closed (0 none, 1 agent, 2 model): the window grows for it and its shape takes it in.
    pub(crate) fn picker_menu(&mut self, m: i32) {
        let was = std::mem::replace(&mut self.win.picker.menu, m);
        self.quick_window_reshape();
        // The agent menu shut over a prompt's name: its list comes back, so Enter takes the prompt again.
        if (was, m) == (1, 0)
            && self.shell.quick() == crate::shell::Omni::Open
            && !self.win.quick.slash_shut
            && (self.win.qwin.component()).is_some_and(|w| w.get_text().starts_with('/'))
        {
            self.quick_typed();
        }
        self.write_state();
    }

    /// The pick is remembered across starts (`settings.json` `quick_message.agent` and `.model`).
    pub(crate) fn save_pick(&mut self) {
        let p = self.win.picker.pick.clone();
        self.win.picker.prefs.pick = Some(p.clone());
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

    /// The command that starts `line` (a start line of [`quick_agent`]) for `agent`. Under the e2e only a stand-in:
    /// the custom agent's own command (the test's settings), the stand-in set for a built-in agent (the line's flags
    /// after it), or for Claude with none set the test's "New terminal tabs start with" command; else nothing.
    pub(crate) fn agent_start_cmd(
        &self,
        agent: Agent,
        line: &str,
    ) -> Option<crate::term::StartCmd> {
        let name = Some(agent.name(&self.win.picker.prefs.custom));
        let line = if self.e2e && agent != Agent::Custom {
            match self.win.picker.e2e_cmds.get(&agent) {
                Some(cmd) => {
                    let flags = line.split_once(' ').map(|(_, f)| f).unwrap_or_default();
                    format!("{cmd} {flags}").trim().to_string()
                }
                None if agent == Agent::Claude => {
                    return self
                        .win
                        .term
                        .prefs
                        .start_cmd()
                        .map(|s| crate::term::StartCmd { name, ..s });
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

    /// The custom agent's settings: a field typed (`name`, `letter`, `command`, `models` one per line, `template`),
    /// in force at once, written a moment after the last keystroke.
    pub(crate) fn set_custom_field(&mut self, field: &str, value: &str) {
        // Through the same reading as the file's, so a field is cleaned as a saved one is.
        let mut v = self.win.picker.prefs.custom.to_json();
        match field {
            "models" => v[field] = serde_json::json!(value.lines().collect::<Vec<_>>()),
            "name" | "letter" | "command" | "template" => v[field] = serde_json::json!(value),
            _ => return,
        }
        self.set_custom(CustomAgent::from_json(&v));
    }

    /// The custom agent's way to pick a model (0 a start flag, 1 a command in the session): its template starts over.
    pub(crate) fn set_custom_how(&mut self, i: i32) {
        let Some(how) = How::from_index(i) else {
            return;
        };
        let mut c = self.win.picker.prefs.custom.clone();
        if c.how != how {
            c.how = how;
            c.template = how.template().to_string();
        }
        self.set_custom(c);
        self.sync_custom_page(true);
    }

    fn set_custom(&mut self, c: CustomAgent) {
        let win = self.win_id;
        if c == self.win.picker.prefs.custom {
            return;
        }
        self.win.picker.prefs.custom = c;
        self.win.picker.custom_unsaved = true;
        self.win.picker.custom_save.start(
            slint::TimerMode::SingleShot,
            CUSTOM_SAVE_WAIT,
            move || with_win(win, Ctl::flush_custom_agent),
        );
        self.sync_custom_page(false);
        self.sync_picker();
        self.write_state();
    }

    /// Writes the custom agent if it is not written yet (its wait ended, the quit).
    pub(crate) fn flush_custom_agent(&mut self) {
        if !std::mem::take(&mut self.win.picker.custom_unsaved) {
            return;
        }
        let file = self.win.picker.settings_file.clone();
        let custom = self.win.picker.prefs.custom.to_json();
        self.win.picker.save_note = String::new();
        crate::settings_writer::later(
            "the custom agent",
            move || quick_prefs::save_field(&file, "custom", custom),
            |c, e| {
                c.win.picker.save_note = format!("Not saved: {e}");
                c.sync_custom_page(false);
            },
        );
        self.sync_custom_page(false);
    }

    /// The settings page's custom agent rows: the icon's letter, the example and the note; with `fields`, the fields'
    /// texts too (at the start and when the way to pick a model changed; never while one is typed in, which the
    /// cleaning would fight).
    pub(crate) fn sync_custom_page(&self, fields: bool) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let c = &self.win.picker.prefs.custom;
        if fields {
            app.set_custom_name(c.name.as_str().into());
            app.set_custom_letter(c.letter.as_str().into());
            app.set_custom_command(c.command.as_str().into());
            app.set_custom_models(c.models.join("\n").into());
            app.set_custom_template(c.template.as_str().into());
        }
        app.set_custom_how(c.how.index());
        app.set_custom_letter_shown(c.shown_letter().into());
        app.set_custom_example(custom_example(c).into());
        app.set_custom_note(self.win.picker.save_note.as_str().into());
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
            "agent" | "hover-agent" => (w.get_agent_cx(), w.get_agent_cy()),
            "chip" => (w.get_chip_cx(), w.get_chip_cy()),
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
        let running = self.quick_running();
        let p = &self.win.picker;
        let w = self.win.qwin.component();
        serde_json::json!({
            "agent": p.pick.agent.word(),
            "model": p.pick.model,
            "saved": p.prefs.pick.as_ref().map(|s| [s.agent.word(), s.model.as_str()]),
            "running": running.as_ref().map(|r| [r.agent.word(), r.model.as_str()]),
            "pending": quick_agent::restarts(&p.pick, running.as_ref(), &p.prefs.custom),
            "note": w.map(|w| w.get_note_text().to_string()),
            "model_changes": quick_agent::model_changes(&p.pick, running.as_ref()),
            "models": p.models(p.pick.agent).iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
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
            "custom": p.prefs.custom.to_json(),
            "noticed": p.noticed,
        })
    }
}

/// The settings page's example of the template: the command with the flag, or the line typed into the session.
pub fn custom_example(c: &CustomAgent) -> String {
    let m = c.models.first().map_or("sonnet", String::as_str);
    match c.how {
        How::Flag => {
            let cmd = match c.command.trim() {
                "" => "aider",
                cmd => cmd,
            };
            // As it is typed (`quick_agent::start_line`), which also refuses some models.
            match quick_agent::fill_flag(&c.template, m) {
                Some(filled) => format!("{cmd} {filled}"),
                None => format!("{cmd} (a model that starts with - is refused)"),
            }
        }
        How::Session => c.template.replace("{model}", m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_shows_what_is_typed() {
        let mut c = CustomAgent {
            name: "Aider".into(),
            command: "aider".into(),
            models: vec!["gpt 6".into()],
            ..CustomAgent::default()
        };
        assert_eq!(custom_example(&c), "aider --model 'gpt 6'");
        // A template that quotes the model itself is quoted once.
        c.template = "--model \"{model}\"".into();
        assert_eq!(custom_example(&c), "aider --model 'gpt 6'");
        c.models = vec!["-x".into()];
        assert_eq!(
            custom_example(&c),
            "aider (a model that starts with - is refused)"
        );
        c.models = vec!["gpt 6".into()];
        c.how = How::Session;
        c.template = "/model {model}".into();
        assert_eq!(custom_example(&c), "/model gpt 6");
        assert_eq!(
            custom_example(&CustomAgent::default()),
            "aider --model sonnet"
        );
    }

    #[test]
    fn a_new_open_takes_what_runs_with_the_last_model_picked_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Picker::new(dir.path(), true);
        let claude = Running {
            agent: Agent::Claude,
            model: DEFAULT.into(),
        };
        // The last pick was another agent: what runs wins (Enter must not end a session the icon did not show).
        p.prefs.pick = Some(Pick {
            agent: Agent::Codex,
            model: "gpt-6-sol".into(),
        });
        assert_eq!(
            p.pick_for_open(Some(&claude)),
            Pick {
                agent: Agent::Claude,
                model: DEFAULT.into()
            }
        );
        // The same agent: its last model picked.
        p.prefs.pick = Some(Pick {
            agent: Agent::Claude,
            model: "opus".into(),
        });
        assert_eq!(p.pick_for_open(Some(&claude)).model, "opus");
        // Nothing runs: the last pick.
        p.prefs.pick = Some(Pick {
            agent: Agent::Agy,
            model: DEFAULT.into(),
        });
        assert_eq!(p.pick_for_open(None).agent, Agent::Agy);
    }

    #[test]
    fn a_new_open_takes_the_last_pick_else_what_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Picker::new(dir.path(), true);
        let claude = Running {
            agent: Agent::Claude,
            model: "opus".into(),
        };
        assert_eq!(p.pick_for_open(None), Pick::default());
        assert_eq!(
            p.pick_for_open(Some(&claude)),
            Pick {
                agent: Agent::Claude,
                model: "opus".into()
            }
        );
        p.prefs.pick = Some(Pick {
            agent: Agent::Codex,
            model: DEFAULT.into(),
        });
        assert_eq!(p.pick_for_open(None).agent, Agent::Codex);
        // A saved custom pick with nothing set up any more falls back.
        p.prefs.pick = Some(Pick {
            agent: Agent::Custom,
            model: DEFAULT.into(),
        });
        assert_eq!(p.pick_for_open(None), Pick::default());
        // The fallback lists until the real ones are read; a model no list has shows its id.
        assert_eq!(p.models(Agent::Codex), quick_agent::codex_fallback());
        assert_eq!(p.model_name(Agent::Codex, "gpt-x"), "gpt-x");
        assert_eq!(p.model_name(Agent::Claude, "opus"), "Opus");
        assert_eq!(p.model_name(Agent::Custom, DEFAULT), "Default");
    }

    #[test]
    fn the_saved_picks_are_read_at_the_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(fb_win::names::SETTINGS_FILE),
            r#"{"quick_message": {"key": "Ctrl+Space", "agent": "agy", "model": "gemini-4-neon-medium",
                "custom": {"name": "Aider", "command": "aider", "models": ["a"]}}}"#,
        )
        .unwrap();
        let p = Picker::new(dir.path(), true);
        assert_eq!(
            p.pick,
            Pick {
                agent: Agent::Agy,
                model: "gemini-4-neon-medium".into()
            }
        );
        assert!(p.prefs.custom.defined());
        assert_eq!(p.models(Agent::Custom).len(), 2);
    }
}
