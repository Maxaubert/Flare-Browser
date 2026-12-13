//! The quick message bar's agent and model picks (docs/quick-message.md 2.7; Max's design of 2026-12-09,
//! `docs/mockups/2026-12-09-agent-model-picker.html`, approved 2026-12-10). Pure: the window's side is
//! `quick_glue.rs` and `quick_picker.rs`.
//!
//! - Four agents: Claude, Codex, Antigravity (`agy`) and one custom agent from the settings page. The terminal runs
//!   one agent at a time: picking another restarts the terminal with it, then sends.
//! - Each agent's models: Claude's four names (Default, Opus, Sonnet, Haiku); Codex's from its own model cache
//!   (`~/.codex/models_cache.json`, the rows it lists); Antigravity's from `agy models`, one row per model (its
//!   effort levels merged, Medium kept); the custom agent's from its settings. "Default" means no change.
//! - What is typed: a start line into the shell (`claude --model opus`, `codex -m <id>`, `agy --model <id>`, the
//!   custom command with its flag template), or a line into a running session before the message (`/model <id>` for
//!   Claude, the custom session template). A model id from a file or a program is typed only when it is made of safe
//!   characters; a model the person typed for the custom agent is quoted for PowerShell when it is not.

use serde_json::{Value, json};

/// "No change": the session keeps the model it runs.
pub const DEFAULT: &str = "default";
/// The longest model id kept (characters).
pub const MODEL_MAX: usize = 100;
/// The most models a list keeps.
pub const MODELS_MAX: usize = 40;
/// The custom agent's name, at most (characters).
pub const NAME_MAX: usize = 40;
/// The custom agent's template, at most (characters).
pub const TEMPLATE_MAX: usize = 200;

/// One of the bar's agents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Agy,
    Custom,
}

impl Agent {
    pub const ALL: [Agent; 4] = [Agent::Claude, Agent::Codex, Agent::Agy, Agent::Custom];

    pub fn word(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Agy => "agy",
            Agent::Custom => "custom",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.word() == w)
    }

    /// Its place in the agent menu (and the icon the bar draws: 0 Claude, 1 Codex, 2 Antigravity, 3 the letter).
    pub fn index(self) -> i32 {
        match self {
            Agent::Claude => 0,
            Agent::Codex => 1,
            Agent::Agy => 2,
            Agent::Custom => 3,
        }
    }

    pub fn from_index(i: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.index() == i)
    }

    /// The name the bar shows (the custom agent's own name from the settings).
    pub fn name(self, custom: &CustomAgent) -> String {
        match self {
            Agent::Claude => "Claude".into(),
            Agent::Codex => "Codex".into(),
            Agent::Agy => "Antigravity".into(),
            Agent::Custom => custom.shown_name(),
        }
    }

    /// The helper's hooks and MCP server run with this agent (Claude Code only): a live session, reply cards, the
    /// send dot's endings and the question cards. The others get the text pasted and Enter, nothing more.
    pub fn hooks(self) -> bool {
        self == Agent::Claude
    }
}

/// A model in a menu: what is typed (`id`) and what is shown (`name`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
}

impl Model {
    fn new(id: &str, name: &str) -> Self {
        Model {
            id: id.into(),
            name: name.into(),
        }
    }

    fn default_row() -> Self {
        Model::new(DEFAULT, "Default")
    }
}

/// A model id that may be typed into a shell as it is: letters, digits and `. _ - : / @ +`, not starting with `-`
/// (it would read as a flag) or `@` (PowerShell reads `@name` as splatting), at most [`MODEL_MAX`] characters.
pub fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= MODEL_MAX
        && !s.starts_with(['-', '@'])
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@' | '+')
        })
}

/// `s` as one PowerShell argument: as it is when [`safe_id`], else in single quotes (a quote doubled).
pub fn quote_ps(s: &str) -> String {
    if safe_id(s) {
        s.to_string()
    } else {
        quote_always(s)
    }
}

/// `s` in PowerShell single quotes (a quote doubled).
fn quote_always(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A model as a start flag's value: quoted when it must be. None when it starts with `-`: PowerShell drops the quotes
/// of a native command's argument, so the agent would read it as a flag of its own.
fn model_arg(m: &str) -> Option<String> {
    (!m.trim_start().starts_with('-')).then(|| quote_ps(m))
}

/// The custom agent's flag template with the model in it: quoted once (a template that quotes `{model}` itself gets
/// the model in single quotes, its own quotes replaced).
pub(crate) fn fill_flag(template: &str, m: &str) -> Option<String> {
    let arg = model_arg(m)?;
    let quoted = quote_always(m);
    Some(
        template
            .replace("'{model}'", &quoted)
            .replace("\"{model}\"", &quoted)
            .replace("{model}", &arg),
    )
}

/// A command line split as PowerShell reads its words: spaces apart, single quotes (a doubled quote in them is one)
/// and double quotes keep their spaces, the quotes gone.
pub fn split_ps(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut w = String::new();
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                while let Some(q) = chars.next() {
                    if q == '\'' {
                        if chars.peek() == Some(&'\'') {
                            chars.next();
                            w.push('\'');
                        } else {
                            break;
                        }
                    } else {
                        w.push(q);
                    }
                }
            }
            '"' => {
                started = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' if chars.peek() == Some(&'"') => {
                            chars.next();
                            w.push('"');
                        }
                        '"' => break,
                        '`' => {
                            if let Some(n) = chars.next() {
                                w.push(n);
                            }
                        }
                        q => w.push(q),
                    }
                }
            }
            c if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut w));
                    started = false;
                }
            }
            c => {
                started = true;
                w.push(c);
            }
        }
    }
    if started {
        words.push(w);
    }
    words
}

/// One line, no control characters, trimmed, at most `max` characters.
fn one_line(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Claude's models (Max, 2026-12-09): the names Claude Code takes for `--model` and `/model`.
pub fn claude_models() -> Vec<Model> {
    vec![
        Model::default_row(),
        Model::new("opus", "Opus"),
        Model::new("sonnet", "Sonnet"),
        Model::new("haiku", "Haiku"),
    ]
}

/// Codex's models when its cache cannot be read (as listed on this PC, 2026-12-09).
pub fn codex_fallback() -> Vec<Model> {
    let mut v = vec![Model::default_row()];
    for (id, name) in [
        ("gpt-6.2-sol", "GPT-6.2-Sol"),
        ("gpt-6.2-astra", "GPT-6.2-Astra"),
        ("gpt-6.1-terra", "GPT-6.1 Terra"),
        ("gpt-6.1-sol", "GPT-6.1-Sol"),
        ("gpt-6-astra", "GPT-6-Astra"),
        ("gpt-6-sol", "GPT-6-Sol"),
        ("gpt-6-luna", "GPT-6-Luna"),
        ("gpt-5.6-luna", "GPT-5.6-Luna"),
    ] {
        v.push(Model::new(id, name));
    }
    v
}

/// Antigravity's models when `agy models` gives nothing (as listed on this PC, 2026-12-09).
pub fn agy_fallback() -> Vec<Model> {
    let mut v = vec![Model::default_row()];
    for (id, name) in [
        ("gemini-4-neon-medium", "Gemini 4 Neon"),
        ("gemini-4-carbon-medium", "Gemini 4 Carbon"),
        ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen"),
        ("claude-opus-5-5-medium", "Claude Opus 5.5"),
        ("claude-sonnet-5-5-medium", "Claude Sonnet 5.5"),
    ] {
        v.push(Model::new(id, name));
    }
    v
}

/// Codex's model cache (`~/.codex/models_cache.json`): the rows it lists (`visibility` "list"), by `priority`, with
/// Default first. None when the file is not such a cache or lists none.
pub fn parse_codex_cache(bytes: &[u8]) -> Option<Vec<Model>> {
    let cache: Value = serde_json::from_slice(bytes).ok()?;
    let mut rows: Vec<(f64, usize, Model)> = cache["models"]
        .as_array()?
        .iter()
        .enumerate()
        .filter(|(_, r)| r["visibility"] == "list")
        .filter_map(|(i, r)| {
            let id = r["slug"].as_str().filter(|s| safe_id(s))?.to_string();
            let name = r["display_name"]
                .as_str()
                .map(|n| one_line(n, NAME_MAX))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.clone());
            Some((
                r["priority"].as_f64().unwrap_or(f64::MAX),
                i,
                Model { id, name },
            ))
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out = vec![Model::default_row()];
    out.extend(rows.into_iter().map(|r| r.2).take(MODELS_MAX));
    Some(out)
}

/// The effort levels `agy models` lists each model at, in its names' last brackets.
const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// `agy models`' output (an id, a tab, a name per line, as "Gemini 4 Neon (High)"): one row per model, its effort
/// levels merged into the Medium one (else the first listed), in the order first seen. Rows with no effort level in
/// their name stay as they are. Default first; an empty list when no row could be read.
pub fn parse_agy_models(text: &str) -> Vec<Model> {
    // (base name, chosen id, the chosen row is Medium)
    let mut merged: Vec<(String, String, bool)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((id, name)) = line
            .split_once('\t')
            .or_else(|| line.split_once("  "))
            .map(|(a, b)| (a.trim(), b.trim()))
        else {
            continue;
        };
        if !safe_id(id) || name.is_empty() {
            continue;
        }
        let name = one_line(name, NAME_MAX);
        let (base, effort) = match name.rsplit_once(" (") {
            Some((b, rest)) if rest.ends_with(')') => {
                let e = rest.trim_end_matches(')').to_ascii_lowercase();
                if EFFORTS.contains(&e.as_str()) {
                    (b.trim().to_string(), Some(e))
                } else {
                    (name.clone(), None)
                }
            }
            _ => (name.clone(), None),
        };
        let medium = effort.as_deref() == Some("medium");
        match merged.iter_mut().find(|m| m.0 == base) {
            Some(m) => {
                if medium && !m.2 {
                    m.1 = id.to_string();
                    m.2 = true;
                }
            }
            None => merged.push((base, id.to_string(), medium)),
        }
    }
    if merged.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Model::default_row()];
    out.extend(
        merged
            .into_iter()
            .take(MODELS_MAX)
            .map(|(name, id, _)| Model { id, name }),
    );
    out
}

/// How the custom agent picks a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum How {
    /// A start flag: a model change restarts its command with the template added (`--model {model}`).
    #[default]
    Flag,
    /// A command typed into the running session before the message (`/model {model}`).
    Session,
}

impl How {
    pub fn word(self) -> &'static str {
        match self {
            How::Flag => "flag",
            How::Session => "session",
        }
    }

    pub fn index(self) -> i32 {
        match self {
            How::Flag => 0,
            How::Session => 1,
        }
    }

    pub fn from_index(i: i32) -> Option<Self> {
        match i {
            0 => Some(How::Flag),
            1 => Some(How::Session),
            _ => None,
        }
    }

    /// The template a new pick of this way starts with.
    pub fn template(self) -> &'static str {
        match self {
            How::Flag => "--model {model}",
            How::Session => "/model {model}",
        }
    }
}

/// The custom agent, as the settings page defines it (`settings.json` `quick_message.custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomAgent {
    pub name: String,
    pub letter: String,
    pub command: String,
    pub models: Vec<String>,
    pub how: How,
    pub template: String,
}

impl Default for CustomAgent {
    fn default() -> Self {
        CustomAgent {
            name: String::new(),
            letter: String::new(),
            command: String::new(),
            models: Vec::new(),
            how: How::Flag,
            template: How::Flag.template().to_string(),
        }
    }
}

impl CustomAgent {
    /// It can be picked: it has a name and a command.
    pub fn defined(&self) -> bool {
        !self.name.trim().is_empty() && !self.command.trim().is_empty()
    }

    /// The name the menu and the tooltip show.
    pub fn shown_name(&self) -> String {
        match self.name.trim() {
            "" => "Custom".into(),
            n => n.to_string(),
        }
    }

    /// The letter the bar draws as its icon: its own letter, else its name's first, upper case; `?` when neither.
    pub fn shown_letter(&self) -> String {
        self.letter
            .trim()
            .chars()
            .chain(self.name.trim().chars())
            .find(|c| !c.is_whitespace())
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".to_string())
    }

    /// Its models with Default first; none when it lists none (the bar shows no chip).
    pub fn model_list(&self) -> Vec<Model> {
        if self.models.is_empty() {
            return Vec::new();
        }
        let mut v = vec![Model::default_row()];
        v.extend(self.models.iter().map(|m| Model::new(m, m)));
        v
    }

    /// The models as typed into the settings field: one per line, each line cleaned, empty lines dropped, at most
    /// [`MODELS_MAX`].
    pub fn models_from_text(text: &str) -> Vec<String> {
        text.lines()
            .map(|l| one_line(l, MODEL_MAX))
            .filter(|l| !l.is_empty() && l != DEFAULT)
            .take(MODELS_MAX)
            .collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "letter": self.letter,
            "command": self.command,
            "models": self.models,
            "how": self.how.word(),
            "template": self.template,
        })
    }

    /// From `settings.json`; anything missing or broken keeps its default.
    pub fn from_json(v: &Value) -> Self {
        let mut c = CustomAgent::default();
        let text = |k: &str, max: usize| v[k].as_str().map(|s| one_line(s, max));
        if let Some(n) = text("name", NAME_MAX) {
            c.name = n;
        }
        if let Some(l) = text("letter", 4) {
            c.letter = l.chars().take(1).collect();
        }
        if let Some(cmd) = v["command"].as_str() {
            c.command = crate::term_prefs::clean_command(cmd);
        }
        if let Some(list) = v["models"].as_array() {
            let joined: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
            c.models = Self::models_from_text(&joined.join("\n"));
        }
        if v["how"].as_str() == Some("session") {
            c.how = How::Session;
            c.template = How::Session.template().to_string();
        }
        if let Some(t) = text("template", TEMPLATE_MAX) {
            c.template = t;
        }
        c
    }
}

/// The bar's pick: an agent and its model (an id from its list, or [`DEFAULT`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub agent: Agent,
    pub model: String,
}

impl Default for Pick {
    fn default() -> Self {
        Pick {
            agent: Agent::Claude,
            model: DEFAULT.into(),
        }
    }
}

/// The bar's saved choices (`settings.json` `quick_message`): the last pick and the custom agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPrefs {
    /// None until the person picked once.
    pub pick: Option<Pick>,
    pub custom: CustomAgent,
}

impl AgentPrefs {
    /// From the `quick_message` object; a missing or broken value keeps its default. A saved model is kept only when it
    /// may be typed: a safe id ([`safe_id`]) for the built-in agents, one of its own list for the custom agent (it is
    /// quoted when typed); else Default.
    pub fn from_json(v: &Value) -> Self {
        let custom = CustomAgent::from_json(&v["custom"]);
        let pick = v["agent"].as_str().and_then(Agent::from_word).map(|agent| {
            let model = v["model"]
                .as_str()
                .map(|m| one_line(m, MODEL_MAX))
                .filter(|m| match agent {
                    Agent::Custom => custom.models.iter().any(|c| c == m),
                    _ => safe_id(m),
                })
                .unwrap_or_else(|| DEFAULT.into());
            Pick { agent, model }
        });
        AgentPrefs { pick, custom }
    }
}

/// What runs in the terminal's tab: an agent and the model it was started with or switched to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub agent: Agent,
    pub model: String,
}

/// The model `pick` names is one Enter would change to: not Default, and not what runs (a pick of another agent:
/// any model but Default). The chip is outlined then.
pub fn model_changes(pick: &Pick, running: Option<&Running>) -> bool {
    if pick.model == DEFAULT {
        return false;
    }
    match running {
        Some(r) if r.agent == pick.agent => r.model != pick.model,
        _ => true,
    }
}

/// What starts an agent, with a model (or Default): the line typed into the shell. An error for a custom agent that is
/// not defined, or a model that would read as a flag.
pub fn start_line(pick: &Pick, custom: &CustomAgent) -> Result<String, NoPlan> {
    let m = (pick.model != DEFAULT).then_some(pick.model.as_str());
    let arg = |m: &str| model_arg(m).ok_or(NoPlan::BadModel);
    Ok(match (pick.agent, m) {
        (Agent::Claude, None) => "claude".into(),
        (Agent::Claude, Some(m)) => format!("claude --model {}", arg(m)?),
        (Agent::Codex, None) => "codex".into(),
        (Agent::Codex, Some(m)) => format!("codex -m {}", arg(m)?),
        (Agent::Agy, None) => "agy".into(),
        (Agent::Agy, Some(m)) => format!("agy --model {}", arg(m)?),
        (Agent::Custom, m) => {
            if !custom.defined() {
                return Err(NoPlan::CustomUndefined);
            }
            let cmd = custom.command.trim();
            match (m, custom.how) {
                (Some(m), How::Flag) => format!(
                    "{cmd} {}",
                    fill_flag(&custom.template, m).ok_or(NoPlan::BadModel)?
                ),
                _ => cmd.to_string(),
            }
        }
    })
}

/// The line typed into a session the bar just started (or restarted) before the text: the custom agent's session
/// template when it picks a model that way (its start line cannot name the model). None for every other pick.
pub fn start_prelude(pick: &Pick, custom: &CustomAgent) -> Option<String> {
    (pick.agent == Agent::Custom && custom.how == How::Session && pick.model != DEFAULT)
        .then(|| session_line(custom, &pick.model))
}

/// The custom agent's session template with the model in it, as one line.
fn session_line(custom: &CustomAgent, m: &str) -> String {
    one_line(
        &custom.template.replace("{model}", m),
        TEMPLATE_MAX + MODEL_MAX,
    )
}

/// What Enter does before the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Only the message.
    Send,
    /// A line typed into the running session first (`/model opus`), then the message.
    Prelude(String),
    /// The terminal's tab closes and a new one starts with this line (another agent, or a model the agent takes only
    /// at its start), then the message once it is ready.
    Restart(String),
    /// Nothing runs: the line starts the agent (the send's own gates decide where), then the message.
    Start(String),
}

/// Why no plan could be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPlan {
    /// The custom agent is picked but has no name or no command.
    CustomUndefined,
    /// The model starts with `-`: on a start line it would read as a flag.
    BadModel,
}

/// What Enter does for `pick` with `running` in the terminal (None: no agent runs, or a shell only).
///
/// - Another agent than the one that runs: restart with the pick's start line (its model as a start flag).
/// - The same agent, another model: Claude gets `/model <id>` typed first; Codex restarts with `-m <id>` (its
///   `/model` opens a chooser, it takes no name); Antigravity restarts with `--continue --model <id>`, so the
///   conversation goes on; the custom agent restarts with its flag or gets its session template typed.
/// - Nothing runs: the pick's start line.
///
/// A restart or a start of a custom agent that picks its model in the session also types [`start_prelude`] first.
pub fn plan(pick: &Pick, running: Option<&Running>, custom: &CustomAgent) -> Result<Plan, NoPlan> {
    let start = || start_line(pick, custom);
    let Some(r) = running else {
        return start().map(Plan::Start);
    };
    if r.agent != pick.agent {
        return start().map(Plan::Restart);
    }
    if !model_changes(pick, running) {
        return Ok(Plan::Send);
    }
    let m = pick.model.as_str();
    Ok(match pick.agent {
        Agent::Claude => Plan::Prelude(format!("/model {m}")),
        Agent::Codex => Plan::Restart(start()?),
        Agent::Agy => Plan::Restart(format!(
            "agy --continue --model {}",
            model_arg(m).ok_or(NoPlan::BadModel)?
        )),
        Agent::Custom => match custom.how {
            How::Flag => Plan::Restart(start()?),
            How::Session => {
                if !custom.defined() {
                    return Err(NoPlan::CustomUndefined);
                }
                Plan::Prelude(session_line(custom, m))
            }
        },
    })
}

/// Enter restarts the terminal for `pick` (another agent, or a model the agent takes only at its start): the bar
/// shows the restart line with Undo.
pub fn restarts(pick: &Pick, running: Option<&Running>, custom: &CustomAgent) -> bool {
    matches!(plan(pick, running, custom), Ok(Plan::Restart(_)))
}

/// The agent a command line starts (the "New terminal tabs start with" choice, or what the bar typed): its first
/// word, `claude`, `codex` or `agy` (with `.exe`, `.cmd`, `.ps1` or a folder before it), or the custom agent's own
/// command's first word; with the model its flag names (`--model x`, `-m x`, `--model=x`, `-m=x`, quoted or not, read
/// as PowerShell reads it: [`split_ps`]), else Default.
pub fn agent_of_command(line: &str, custom: &CustomAgent) -> Option<Running> {
    let words = split_ps(line);
    let first = words.first()?;
    let custom_first = split_ps(&custom.command).first().map(|w| program_stem(w));
    let agent = match program_stem(first).as_str() {
        _ if custom.defined() && custom.command.trim() == line.trim() => Agent::Custom,
        "claude" => Agent::Claude,
        "codex" => Agent::Codex,
        "agy" => Agent::Agy,
        w if custom.defined() && custom_first.as_deref() == Some(w) => Agent::Custom,
        _ => return None,
    };
    let mut model = None;
    for (i, w) in words.iter().enumerate().skip(1) {
        let inline = ["--model=", "-m="]
            .iter()
            .find_map(|p| w.strip_prefix(p).map(str::to_string));
        let next = (w == "--model" || w == "-m").then(|| words.get(i + 1).cloned());
        if let Some(m) = inline.or(next.flatten()) {
            model = Some(m);
            break;
        }
    }
    let model = model
        .map(|m| one_line(&m, MODEL_MAX))
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| DEFAULT.into());
    Some(Running { agent, model })
}

/// A program's name as a command line's first word names it: no folder, no `.exe`/`.cmd`/`.ps1`/`.bat`, lower case
/// (`C:\bin\codex.cmd` is `codex`).
pub fn program_stem(w: &str) -> String {
    let base = w
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(w)
        .to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".ps1", ".bat"] {
        if let Some(b) = base.strip_suffix(ext) {
            return b.to_string();
        }
    }
    base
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

    fn aider() -> CustomAgent {
        CustomAgent {
            name: "Aider".into(),
            letter: "A".into(),
            command: "aider".into(),
            models: vec!["sonnet".into(), "gpt 6".into()],
            how: How::Flag,
            template: "--model {model}".into(),
        }
    }

    #[test]
    fn codex_s_cache_gives_its_listed_models_by_priority() {
        let cache = br#"{"fetched_at": "x", "models": [
            {"slug": "gpt-b", "display_name": "GPT B", "visibility": "list", "priority": 2},
            {"slug": "gpt-hidden", "display_name": "Hidden", "visibility": "hide", "priority": 0},
            {"slug": "gpt-a", "display_name": "GPT A", "visibility": "list", "priority": 1},
            {"slug": "bad id; rm", "display_name": "Evil", "visibility": "list", "priority": 3},
            {"slug": "gpt-c", "visibility": "list"},
            {"nothing": true}
        ]}"#;
        let m = parse_codex_cache(cache).unwrap();
        let ids: Vec<&str> = m.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["default", "gpt-a", "gpt-b", "gpt-c"]);
        assert_eq!(m[1].name, "GPT A");
        assert_eq!(m[3].name, "gpt-c", "no display name: its id");
        assert_eq!(parse_codex_cache(b"not json"), None);
        assert_eq!(parse_codex_cache(br#"{"models": []}"#), None);
        assert_eq!(
            parse_codex_cache(br#"{"models": [{"slug": "x", "visibility": "hide"}]}"#),
            None
        );
    }

    #[test]
    fn agy_s_models_merge_by_model_at_medium() {
        let out = "gemini-4-neon-high\tGemini 4 Neon (High)\n\
                   gemini-4-neon-medium\tGemini 4 Neon (Medium)\n\
                   gemini-4-neon-low\tGemini 4 Neon (Low)\n\
                   gemini-4-carbon-low\tGemini 4 Carbon (Low)\n\
                   gemini-4-carbon-high\tGemini 4 Carbon (High)\n\
                   gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n\
                   claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)\n\
                   claude-opus-5-5-xhigh\tClaude Opus 5.5 (XHigh)\n\
                   \n\
                   Fetching available models...\n\
                   bad;id\tEvil (Medium)\n";
        let m = parse_agy_models(out);
        let rows: Vec<(&str, &str)> = m.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect();
        assert_eq!(
            rows,
            [
                ("default", "Default"),
                ("gemini-4-neon-medium", "Gemini 4 Neon"),
                ("gemini-4-carbon-low", "Gemini 4 Carbon"),
                ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                ("claude-opus-5-5-medium", "Claude Opus 5.5"),
            ]
        );
        assert!(parse_agy_models("").is_empty());
        assert!(parse_agy_models("Fetching available models...\n").is_empty());
    }

    #[test]
    fn the_lists_start_with_default() {
        for list in [claude_models(), codex_fallback(), agy_fallback()] {
            assert_eq!(list[0].id, DEFAULT);
            assert!(list.iter().skip(1).all(|m| safe_id(&m.id)));
        }
        assert_eq!(
            claude_models()
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["Default", "Opus", "Sonnet", "Haiku"]
        );
        assert!(
            CustomAgent::default().model_list().is_empty(),
            "no models: no chip"
        );
        let names: Vec<String> = aider().model_list().into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["Default", "sonnet", "gpt 6"]);
    }

    #[test]
    fn model_ids_are_typed_only_when_safe_and_the_person_s_are_quoted() {
        assert!(
            safe_id("gpt-6.1-sol") && safe_id("claude-opus-5-5-medium") && safe_id("org/model:v2")
        );
        for bad in [
            "",
            "-rf",
            "a b",
            "a;b",
            "a`b",
            "$(x)",
            "a'b",
            "a|b",
            &"x".repeat(101),
        ] {
            assert!(!safe_id(bad), "{bad}");
        }
        assert_eq!(quote_ps("sonnet"), "sonnet");
        assert_eq!(quote_ps("gpt 6"), "'gpt 6'");
        assert_eq!(quote_ps("it's"), "'it''s'");
        assert_eq!(quote_ps("$(evil)"), "'$(evil)'");
    }

    #[test]
    fn each_agent_starts_with_its_model_as_a_start_flag() {
        let c = aider();
        assert_eq!(
            start_line(&pick(Agent::Claude, DEFAULT), &c).unwrap(),
            "claude"
        );
        assert_eq!(
            start_line(&pick(Agent::Claude, "opus"), &c).unwrap(),
            "claude --model opus"
        );
        assert_eq!(
            start_line(&pick(Agent::Codex, "gpt-6.1-sol"), &c).unwrap(),
            "codex -m gpt-6.1-sol"
        );
        assert_eq!(
            start_line(&pick(Agent::Codex, DEFAULT), &c).unwrap(),
            "codex"
        );
        assert_eq!(
            start_line(&pick(Agent::Agy, "gemini-4-neon-medium"), &c).unwrap(),
            "agy --model gemini-4-neon-medium"
        );
        assert_eq!(
            start_line(&pick(Agent::Custom, "gpt 6"), &c).unwrap(),
            "aider --model 'gpt 6'"
        );
        assert_eq!(
            start_line(&pick(Agent::Custom, DEFAULT), &c).unwrap(),
            "aider"
        );
        let session = CustomAgent {
            how: How::Session,
            template: "/model {model}".into(),
            ..aider()
        };
        assert_eq!(
            start_line(&pick(Agent::Custom, "sonnet"), &session).unwrap(),
            "aider",
            "a session template is not a start flag"
        );
        assert_eq!(
            start_line(&pick(Agent::Custom, DEFAULT), &CustomAgent::default()),
            Err(NoPlan::CustomUndefined)
        );
    }

    /// Review of PR 52: a model that starts with `-` would reach the agent as a flag (PowerShell drops the quotes of a
    /// native command's argument); `@name` would be splatting; a template that quotes `{model}` itself is not quoted
    /// twice.
    #[test]
    fn a_model_never_becomes_a_flag_or_a_splat() {
        let c = aider();
        for bad in ["-rf", "--help", " -x"] {
            assert_eq!(
                start_line(&pick(Agent::Codex, bad), &c),
                Err(NoPlan::BadModel)
            );
            assert_eq!(
                start_line(&pick(Agent::Custom, bad), &c),
                Err(NoPlan::BadModel)
            );
            assert_eq!(
                plan(&pick(Agent::Agy, bad), Some(&run(Agent::Agy, DEFAULT)), &c),
                Err(NoPlan::BadModel)
            );
        }
        assert!(!safe_id("@args"));
        assert_eq!(
            start_line(&pick(Agent::Codex, "@args"), &c).unwrap(),
            "codex -m '@args'"
        );
        let quoted = CustomAgent {
            template: "--model '{model}'".into(),
            ..aider()
        };
        assert_eq!(
            start_line(&pick(Agent::Custom, "gpt 6"), &quoted).unwrap(),
            "aider --model 'gpt 6'"
        );
        let dquoted = CustomAgent {
            template: "--model \"{model}\"".into(),
            ..aider()
        };
        assert_eq!(
            start_line(&pick(Agent::Custom, "it's"), &dquoted).unwrap(),
            "aider --model 'it''s'"
        );
    }

    /// Review of PR 52: a custom agent that picks its model in the session gets its line typed after a start or a
    /// restart too (its start line cannot name the model).
    #[test]
    fn a_session_custom_agent_gets_its_model_line_after_a_start() {
        let session = CustomAgent {
            how: How::Session,
            template: "/model {model}".into(),
            ..aider()
        };
        let p = pick(Agent::Custom, "sonnet");
        assert_eq!(plan(&p, None, &session), Ok(Plan::Start("aider".into())));
        assert_eq!(
            plan(&p, Some(&run(Agent::Claude, DEFAULT)), &session),
            Ok(Plan::Restart("aider".into()))
        );
        assert_eq!(start_prelude(&p, &session), Some("/model sonnet".into()));
        assert_eq!(start_prelude(&pick(Agent::Custom, DEFAULT), &session), None);
        assert_eq!(start_prelude(&p, &aider()), None, "a flag names it");
        assert_eq!(start_prelude(&pick(Agent::Claude, "opus"), &session), None);
    }

    #[test]
    fn a_command_line_splits_as_powershell_reads_it() {
        assert_eq!(
            split_ps("aider --model 'gpt 6' -x"),
            ["aider", "--model", "gpt 6", "-x"]
        );
        assert_eq!(split_ps("a 'it''s' \"b c\""), ["a", "it's", "b c"]);
        assert_eq!(split_ps("  a   b "), ["a", "b"]);
        assert_eq!(split_ps("a ''"), ["a", ""]);
        assert!(split_ps("").is_empty());
        assert_eq!(split_ps("x\"`\"y\""), ["x\"y"]);
    }

    /// Review of PR 52: what the bar types is read back as the same agent and model, so a tab it started never shows a
    /// model change it does not have.
    #[test]
    fn a_start_line_reads_back_as_its_pick() {
        let c = aider();
        for p in [
            pick(Agent::Claude, "opus"),
            pick(Agent::Codex, "gpt-6.1-sol"),
            pick(Agent::Agy, "gemini-4-neon-medium"),
            pick(Agent::Custom, "gpt 6"),
            pick(Agent::Custom, "sonnet"),
            pick(Agent::Codex, DEFAULT),
        ] {
            let line = start_line(&p, &c).unwrap();
            assert_eq!(
                agent_of_command(&line, &c),
                Some(run(p.agent, &p.model)),
                "{line}"
            );
        }
        assert_eq!(
            agent_of_command("aider --model=gpt-x", &c),
            Some(run(Agent::Custom, "gpt-x"))
        );
        assert_eq!(
            agent_of_command("codex -m=o9", &c),
            Some(run(Agent::Codex, "o9"))
        );
        assert_eq!(
            agent_of_command("'C:\\Program Files\\x\\agy.exe' --continue", &c),
            Some(run(Agent::Agy, DEFAULT))
        );
    }

    #[test]
    fn the_restart_decision() {
        let c = aider();
        let claude = run(Agent::Claude, DEFAULT);
        // The same agent, Default: only the message.
        assert_eq!(
            plan(&pick(Agent::Claude, DEFAULT), Some(&claude), &c),
            Ok(Plan::Send)
        );
        // Another agent: a restart, with its model as a start flag.
        assert_eq!(
            plan(&pick(Agent::Codex, DEFAULT), Some(&claude), &c),
            Ok(Plan::Restart("codex".into()))
        );
        assert_eq!(
            plan(&pick(Agent::Codex, "gpt-6-sol"), Some(&claude), &c),
            Ok(Plan::Restart("codex -m gpt-6-sol".into()))
        );
        assert!(restarts(&pick(Agent::Codex, DEFAULT), Some(&claude), &c));
        let codex = Running {
            agent: Agent::Codex,
            model: DEFAULT.into(),
        };
        assert!(
            restarts(&pick(Agent::Codex, "gpt-6-sol"), Some(&codex), &c),
            "Codex takes a model only at its start: the restart line shows"
        );
        assert!(!restarts(&pick(Agent::Claude, "opus"), Some(&claude), &c));
        assert!(
            !restarts(&pick(Agent::Codex, DEFAULT), None, &c),
            "nothing runs: a start, no restart line"
        );
        // Claude, another model: /model first.
        assert_eq!(
            plan(&pick(Agent::Claude, "opus"), Some(&claude), &c),
            Ok(Plan::Prelude("/model opus".into()))
        );
        // The model that runs already: nothing more.
        assert_eq!(
            plan(
                &pick(Agent::Claude, "opus"),
                Some(&run(Agent::Claude, "opus")),
                &c
            ),
            Ok(Plan::Send)
        );
        assert!(!model_changes(
            &pick(Agent::Claude, "opus"),
            Some(&run(Agent::Claude, "opus"))
        ));
        assert!(model_changes(&pick(Agent::Codex, "x"), Some(&claude)));
        // Codex takes a model only at its start; Antigravity goes on with its conversation.
        assert_eq!(
            plan(
                &pick(Agent::Codex, "gpt-6-sol"),
                Some(&run(Agent::Codex, DEFAULT)),
                &c
            ),
            Ok(Plan::Restart("codex -m gpt-6-sol".into()))
        );
        assert_eq!(
            plan(
                &pick(Agent::Agy, "gemini-4-neon-medium"),
                Some(&run(Agent::Agy, DEFAULT)),
                &c
            ),
            Ok(Plan::Restart(
                "agy --continue --model gemini-4-neon-medium".into()
            ))
        );
        // The custom agent: by its flag, or its session template.
        assert_eq!(
            plan(
                &pick(Agent::Custom, "sonnet"),
                Some(&run(Agent::Custom, DEFAULT)),
                &c
            ),
            Ok(Plan::Restart("aider --model sonnet".into()))
        );
        let session = CustomAgent {
            how: How::Session,
            template: "/model {model}".into(),
            ..aider()
        };
        assert_eq!(
            plan(
                &pick(Agent::Custom, "gpt 6"),
                Some(&run(Agent::Custom, DEFAULT)),
                &session
            ),
            Ok(Plan::Prelude("/model gpt 6".into()))
        );
        // Nothing runs: a start.
        assert_eq!(
            plan(&pick(Agent::Claude, "haiku"), None, &c),
            Ok(Plan::Start("claude --model haiku".into()))
        );
        // A custom agent with no command cannot run.
        assert_eq!(
            plan(
                &pick(Agent::Custom, DEFAULT),
                Some(&claude),
                &CustomAgent::default()
            ),
            Err(NoPlan::CustomUndefined)
        );
    }

    #[test]
    fn a_command_line_names_its_agent() {
        let c = aider();
        assert_eq!(
            agent_of_command("claude", &c),
            Some(run(Agent::Claude, DEFAULT))
        );
        assert_eq!(
            agent_of_command("claude --model opus", &c),
            Some(run(Agent::Claude, "opus"))
        );
        assert_eq!(
            agent_of_command("C:\\bin\\codex.cmd -m gpt-6-sol", &c),
            Some(run(Agent::Codex, "gpt-6-sol"))
        );
        assert_eq!(
            agent_of_command("agy.exe", &c),
            Some(run(Agent::Agy, DEFAULT))
        );
        assert_eq!(
            agent_of_command("aider --model 'gpt 6'", &c).map(|r| r.agent),
            Some(Agent::Custom)
        );
        assert_eq!(agent_of_command("pwsh -c echo", &c), None);
        assert_eq!(agent_of_command("", &c), None);
        assert_eq!(agent_of_command("aider", &CustomAgent::default()), None);
        // The custom agent's whole command, whatever its first word.
        let node = CustomAgent {
            command: "node fake.js".into(),
            ..aider()
        };
        assert_eq!(
            agent_of_command("node fake.js", &node).map(|r| r.agent),
            Some(Agent::Custom)
        );
    }

    #[test]
    fn the_settings_round_trip_and_bad_values_keep_the_defaults() {
        let c = CustomAgent {
            how: How::Session,
            template: "/model {model}".into(),
            ..aider()
        };
        assert_eq!(CustomAgent::from_json(&c.to_json()), c);
        assert_eq!(CustomAgent::from_json(&Value::Null), CustomAgent::default());
        let bad = CustomAgent::from_json(&json!({
            "name": 5, "letter": "xyz", "command": "a\nb", "models": ["a", 3, "", "default", " b "],
            "how": "telepathy", "template": null,
        }));
        assert_eq!(bad.letter, "x");
        assert_eq!(
            bad.command, "a b",
            "one line: a line break cannot run a second command"
        );
        assert_eq!(bad.models, ["a", "b"]);
        assert_eq!(
            (bad.how, bad.template.as_str()),
            (How::Flag, "--model {model}")
        );
        assert_eq!(CustomAgent::default().shown_letter(), "?");
        assert_eq!(
            CustomAgent {
                name: "aider".into(),
                ..CustomAgent::default()
            }
            .shown_letter(),
            "A"
        );
        assert_eq!(CustomAgent::default().shown_name(), "Custom");
        assert!(!CustomAgent::default().defined() && aider().defined());
        let p = AgentPrefs::from_json(
            &json!({"key": "Ctrl+Space", "agent": "codex", "model": "gpt-6-sol"}),
        );
        assert_eq!(p.pick, Some(pick(Agent::Codex, "gpt-6-sol")));
        let p = AgentPrefs::from_json(&json!({"agent": "gemini"}));
        assert_eq!(p.pick, None);
        let p = AgentPrefs::from_json(&json!({"agent": "agy"}));
        assert_eq!(p.pick, Some(pick(Agent::Agy, DEFAULT)));
        // A saved model that may not be typed is Default: not a safe id for a built-in agent, not in the custom list.
        let p = AgentPrefs::from_json(&json!({"agent": "claude", "model": "opus; rm x"}));
        assert_eq!(p.pick, Some(pick(Agent::Claude, DEFAULT)));
        let p = AgentPrefs::from_json(&json!({"agent": "custom", "model": "gpt 6",
            "custom": {"name": "Aider", "command": "aider", "models": ["gpt 6"]}}));
        assert_eq!(p.pick, Some(pick(Agent::Custom, "gpt 6")));
        let p = AgentPrefs::from_json(&json!({"agent": "custom", "model": "other",
            "custom": {"name": "Aider", "command": "aider", "models": ["gpt 6"]}}));
        assert_eq!(p.pick, Some(pick(Agent::Custom, DEFAULT)));
        assert_eq!(
            CustomAgent::models_from_text("a\n\n  b  \r\nc\u{7}d"),
            ["a", "b", "c d"]
        );
    }

    #[test]
    fn the_agents_and_their_numbers() {
        for a in Agent::ALL {
            assert_eq!(Agent::from_word(a.word()), Some(a));
            assert_eq!(Agent::from_index(a.index()), Some(a));
        }
        assert!(
            Agent::Claude.hooks()
                && !Agent::Codex.hooks()
                && !Agent::Agy.hooks()
                && !Agent::Custom.hooks()
        );
        assert_eq!(Agent::Agy.name(&aider()), "Antigravity");
        assert_eq!(Agent::Custom.name(&aider()), "Aider");
        assert_eq!(How::from_index(1), Some(How::Session));
        assert_eq!(How::from_index(2), None);
    }
}
