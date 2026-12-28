//! The quick message bar's tools and models (docs/quick-message.md 2.7; one list since 2026-12-26). Pure: the window's
//! side is `quick_glue.rs` and `quick_picker.rs`.
//!
//! - Three tools: Claude, Codex and Antigravity (`agy`). The bar lists the models of those this PC has, in one list.
//!   The terminal runs one of them at a time: picking a model of another restarts the terminal with it, then sends.
//! - Each tool's models: Claude's names (Fable, Opus, Sonnet, Haiku); Codex's from its own model cache
//!   (`~/.codex/models_cache.json`, the rows it lists); Antigravity's from `agy models`, one row per model (its
//!   effort levels merged, Medium kept).
//! - [`DEFAULT`] is no row of the list: it stands for "the model it runs, which the bar does not know" (a session the
//!   person started by hand).
//! - What is typed: a start line into the shell (`claude --model opus`, `codex -m <id>`, `agy --model <id>`), or a line
//!   into a running session before the message (`/model <id>` for Claude). A model id from a file or a program is typed
//!   only when it is made of safe characters.

use serde_json::Value;

/// "No change": the session keeps the model it runs.
pub const DEFAULT: &str = "default";
/// The longest model id kept (characters).
pub const MODEL_MAX: usize = 100;
/// The most models a list keeps.
pub const MODELS_MAX: usize = 40;
/// The longest model name kept (characters).
const NAME_MAX: usize = 40;
/// Claude's model until the person picks one (Max, 2026-12-26: "by default, it could be like Claude Sonnet").
const CLAUDE_FIRST: &str = "sonnet";

/// One of the AI tools the bar can write to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Agy,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Agy];

    pub fn word(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Agy => "agy",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.word() == w)
    }

    /// The icon drawn for it (0 Claude, 1 Codex, 2 Antigravity).
    pub fn index(self) -> i32 {
        match self {
            Agent::Claude => 0,
            Agent::Codex => 1,
            Agent::Agy => 2,
        }
    }

    /// The name the bar shows.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
            Agent::Agy => "Antigravity",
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

/// Claude's models: the names Claude Code takes for `--model` and `/model` (2.1.358, 2026-12-26).
pub fn claude_models() -> Vec<Model> {
    vec![
        Model::new("fable", "Fable"),
        Model::new("opus", "Opus"),
        Model::new("sonnet", "Sonnet"),
        Model::new("haiku", "Haiku"),
    ]
}

/// Codex's models when its cache cannot be read (as listed on this PC, 2026-12-09).
pub fn codex_fallback() -> Vec<Model> {
    [
        ("gpt-6.2-sol", "GPT-6.2-Sol"),
        ("gpt-6.2-astra", "GPT-6.2-Astra"),
        ("gpt-6.1-terra", "GPT-6.1 Terra"),
        ("gpt-6.1-sol", "GPT-6.1-Sol"),
        ("gpt-6-astra", "GPT-6-Astra"),
        ("gpt-6-sol", "GPT-6-Sol"),
        ("gpt-6-luna", "GPT-6-Luna"),
        ("gpt-5.6-luna", "GPT-5.6-Luna"),
    ]
    .map(|(id, name)| Model::new(id, name))
    .to_vec()
}

/// Antigravity's models when `agy models` gives nothing (as listed on this PC, 2026-12-09).
pub fn agy_fallback() -> Vec<Model> {
    [
        ("gemini-4-neon-medium", "Gemini 4 Neon"),
        ("gemini-4-carbon-medium", "Gemini 4 Carbon"),
        ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen"),
        ("claude-opus-5-5-medium", "Claude Opus 5.5"),
        ("claude-sonnet-5-5-medium", "Claude Sonnet 5.5"),
    ]
    .map(|(id, name)| Model::new(id, name))
    .to_vec()
}

/// Codex's model cache (`~/.codex/models_cache.json`): the rows it lists (`visibility` "list"), by `priority`.
/// None when the file is not such a cache or lists none.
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
    Some(rows.into_iter().map(|r| r.2).take(MODELS_MAX).collect())
}

/// The effort levels `agy models` lists each model at, in its names' last brackets.
const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// `agy models`' output (an id, a tab, a name per line, as "Gemini 4 Neon (High)"): one row per model, its effort
/// levels merged into the Medium one (else the first listed), in the order first seen. Rows with no effort level in
/// their name stay as they are. An empty list when no row could be read.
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
    merged
        .into_iter()
        .take(MODELS_MAX)
        .map(|(name, id, _)| Model { id, name })
        .collect()
}

/// The bar's pick: a tool and its model (an id from its list, or [`DEFAULT`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub agent: Agent,
    pub model: String,
}

impl Default for Pick {
    fn default() -> Self {
        Pick {
            agent: Agent::Claude,
            model: CLAUDE_FIRST.into(),
        }
    }
}

/// The last pick as `settings.json`'s `quick_message` object holds it. None when nothing was picked, or by a tool the
/// bar no longer knows (the custom agent, gone since 2026-12-26). A model that may not be typed ([`safe_id`]) is
/// [`DEFAULT`].
pub fn saved_pick(v: &Value) -> Option<Pick> {
    let agent = v["agent"].as_str().and_then(Agent::from_word)?;
    let model = v["model"]
        .as_str()
        .map(|m| one_line(m, MODEL_MAX))
        .filter(|m| safe_id(m))
        .unwrap_or_else(|| DEFAULT.into());
    Some(Pick { agent, model })
}

/// One row of the bar's list: a model of a tool this PC has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRow {
    pub agent: Agent,
    pub model: Model,
}

impl ListRow {
    pub fn is(&self, pick: &Pick) -> bool {
        self.agent == pick.agent && self.model.id == pick.model
    }
}

/// The bar's list: every model of the `tools` this PC has, one tool after the other.
pub fn list_rows(tools: &[Agent], models: impl Fn(Agent) -> Vec<Model>) -> Vec<ListRow> {
    Agent::ALL
        .into_iter()
        .filter(|a| tools.contains(a))
        .flat_map(|agent| {
            models(agent)
                .into_iter()
                .map(move |model| ListRow { agent, model })
        })
        .collect()
}

/// `list` for [`first_pick`]: nothing when it was not `read` and the person picked a model of it, so that the pick stays.
pub fn or_keep(saved: Option<&Pick>, agent: Agent, read: bool, list: Vec<Model>) -> Vec<Model> {
    let picked = saved.is_some_and(|p| p.agent == agent && p.model != DEFAULT);
    if picked && !read { Vec::new() } else { list }
}

/// The pick with nothing running: the last one while its tool is there, else Claude Sonnet, else the first model of
/// the first tool this PC has. A model its list (`models`) does not hold gives way to that tool's first one, unless
/// the list is empty (not read yet).
pub fn first_pick(
    saved: Option<&Pick>,
    tools: &[Agent],
    models: impl Fn(Agent) -> Vec<Model>,
) -> Pick {
    let has = |a: Agent| tools.contains(&a);
    let agent = saved
        .map(|p| p.agent)
        .filter(|a| has(*a))
        .or_else(|| Agent::ALL.into_iter().find(|a| has(*a)))
        .unwrap_or_default();
    let list = models(agent);
    let known = |m: &str| list.iter().any(|x| x.id == m);
    let model = saved
        .filter(|p| p.agent == agent && p.model != DEFAULT)
        .map(|p| p.model.clone())
        .filter(|m| list.is_empty() || known(m))
        .or_else(|| (agent == Agent::Claude).then(|| CLAUDE_FIRST.into()))
        .or_else(|| list.first().map(|m| m.id.clone()))
        .unwrap_or_else(|| DEFAULT.into());
    Pick { agent, model }
}

/// What runs in the terminal's tab: an agent and the model it was started with or switched to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub agent: Agent,
    pub model: String,
}

/// The model `pick` names is one Enter would change to: not Default, and not what runs (a pick of another agent:
/// any model but [`DEFAULT`]). The chip is outlined then.
pub fn model_changes(pick: &Pick, running: Option<&Running>) -> bool {
    if pick.model == DEFAULT {
        return false;
    }
    match running {
        Some(r) if r.agent == pick.agent => r.model != pick.model,
        _ => true,
    }
}

/// What starts a tool, with a model (or [`DEFAULT`]: none named): the line typed into the shell. An error for a model
/// that would read as a flag.
pub fn start_line(pick: &Pick) -> Result<String, BadModel> {
    let (cmd, flag) = match pick.agent {
        Agent::Claude => ("claude", "--model"),
        Agent::Codex => ("codex", "-m"),
        Agent::Agy => ("agy", "--model"),
    };
    if pick.model == DEFAULT {
        return Ok(cmd.into());
    }
    let model = model_arg(&pick.model).ok_or(BadModel)?;
    Ok(format!("{cmd} {flag} {model}"))
}

/// The model starts with `-`: on a start line it would read as a flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadModel;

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

/// What Enter does for `pick` with `running` in the terminal (None: no tool runs, or a shell only).
///
/// - Another tool than the one that runs: restart with the pick's start line (its model as a start flag).
/// - The same tool, another model: Claude gets `/model <id>` typed first; Codex restarts with `-m <id>` (its
///   `/model` opens a chooser, it takes no name); Antigravity restarts with `--continue --model <id>`, so the
///   conversation goes on.
/// - Nothing runs: the pick's start line.
pub fn plan(pick: &Pick, running: Option<&Running>) -> Result<Plan, BadModel> {
    let Some(r) = running else {
        return start_line(pick).map(Plan::Start);
    };
    if r.agent != pick.agent {
        return start_line(pick).map(Plan::Restart);
    }
    if !model_changes(pick, running) {
        return Ok(Plan::Send);
    }
    let m = pick.model.as_str();
    Ok(match pick.agent {
        Agent::Claude => Plan::Prelude(format!("/model {m}")),
        Agent::Codex => Plan::Restart(start_line(pick)?),
        Agent::Agy => Plan::Restart(format!(
            "agy --continue --model {}",
            model_arg(m).ok_or(BadModel)?
        )),
    })
}

/// Enter restarts the terminal for `pick` (another tool, or a model the tool takes only at its start): the bar shows
/// the restart line with Undo.
pub fn restarts(pick: &Pick, running: Option<&Running>) -> bool {
    matches!(plan(pick, running), Ok(Plan::Restart(_)))
}

/// The tool a command line starts (what the bar typed): its first word, `claude`, `codex` or `agy` (with `.exe`,
/// `.cmd`, `.ps1` or a folder before it); with the model its flag names (`--model x`, `-m x`, `--model=x`, `-m=x`,
/// quoted or not, read as PowerShell reads it: [`split_ps`]), else [`DEFAULT`].
pub fn agent_of_command(line: &str) -> Option<Running> {
    let words = split_ps(line);
    let agent = Agent::from_word(&program_stem(words.first()?))?;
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
    use serde_json::json;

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

    fn fallbacks(a: Agent) -> Vec<Model> {
        match a {
            Agent::Claude => claude_models(),
            Agent::Codex => codex_fallback(),
            Agent::Agy => agy_fallback(),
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
        assert_eq!(ids, ["gpt-a", "gpt-b", "gpt-c"]);
        assert_eq!(m[0].name, "GPT A");
        assert_eq!(m[2].name, "gpt-c", "no display name: its id");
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
                ("gemini-4-neon-medium", "Gemini 4 Neon"),
                ("gemini-4-carbon-low", "Gemini 4 Carbon"),
                ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                ("claude-opus-5-5-medium", "Claude Opus 5.5"),
            ]
        );
        assert!(parse_agy_models("").is_empty());
        assert!(
            parse_agy_models(
                "Fetching available models...\nError: Please sign in to view available models.\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn the_list_holds_every_model_of_the_tools_found_and_no_default() {
        let all = list_rows(&Agent::ALL, fallbacks);
        assert!(
            all.iter()
                .all(|r| safe_id(&r.model.id) && r.model.id != DEFAULT)
        );
        let tools: Vec<Agent> = all.iter().map(|r| r.agent).collect();
        assert!(tools.is_sorted_by_key(|a| a.index()), "one tool at a time");
        assert_eq!(
            all.len(),
            claude_models().len() + codex_fallback().len() + agy_fallback().len()
        );
        // Whatever order they were found in.
        let two = list_rows(&[Agent::Agy, Agent::Claude], fallbacks);
        assert_eq!(two[0].model.name, "Fable");
        assert!(two.iter().all(|r| r.agent != Agent::Codex));
        assert!(list_rows(&[], fallbacks).is_empty());
        // The same model name of two tools is two rows: only the tool's own is the pick.
        let p = pick(Agent::Claude, "sonnet");
        assert_eq!(all.iter().filter(|r| r.is(&p)).count(), 1);
    }

    #[test]
    fn the_first_pick_is_the_last_one_else_claude_sonnet_else_the_first_tool() {
        let all = &Agent::ALL;
        let sonnet = pick(Agent::Claude, "sonnet");
        assert_eq!(first_pick(None, all, fallbacks), sonnet);
        assert_eq!(Pick::default(), sonnet);
        let luna = pick(Agent::Codex, "gpt-6-luna");
        assert_eq!(first_pick(Some(&luna), all, fallbacks), luna);
        // Its tool is gone from the PC.
        assert_eq!(first_pick(Some(&luna), &[Agent::Claude], fallbacks), sonnet);
        // No Claude: the first tool's first model.
        assert_eq!(
            first_pick(None, &[Agent::Agy, Agent::Codex], fallbacks),
            pick(Agent::Codex, "gpt-6.2-sol")
        );
        // Saved as Default by an older version.
        assert_eq!(
            first_pick(Some(&pick(Agent::Claude, DEFAULT)), all, fallbacks),
            sonnet
        );
        // A model the tool no longer lists; kept while the list is not read.
        let gone = pick(Agent::Codex, "gpt-1");
        assert_eq!(
            first_pick(Some(&gone), all, fallbacks),
            pick(Agent::Codex, "gpt-6.2-sol")
        );
        assert_eq!(first_pick(Some(&gone), all, |_| Vec::new()), gone);
        assert_eq!(
            first_pick(None, &[Agent::Agy], |_| Vec::new()),
            pick(Agent::Agy, DEFAULT)
        );
        // Nothing found at all: Claude, whose start then says what is missing.
        assert_eq!(first_pick(None, &[], fallbacks), sonnet);
    }

    #[test]
    fn model_ids_are_typed_only_when_safe_else_quoted() {
        assert!(
            safe_id("gpt-6.1-sol") && safe_id("claude-opus-5-5-medium") && safe_id("org/model:v2")
        );
        for bad in [
            "",
            "-rf",
            "@args",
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
    fn each_tool_starts_with_its_model_as_a_start_flag() {
        for (p, line) in [
            (pick(Agent::Claude, DEFAULT), "claude"),
            (pick(Agent::Claude, "opus"), "claude --model opus"),
            (pick(Agent::Codex, "gpt-6.1-sol"), "codex -m gpt-6.1-sol"),
            (pick(Agent::Codex, DEFAULT), "codex"),
            (
                pick(Agent::Agy, "gemini-4-neon-medium"),
                "agy --model gemini-4-neon-medium",
            ),
            (pick(Agent::Codex, "@args"), "codex -m '@args'"),
        ] {
            assert_eq!(start_line(&p).as_deref(), Ok(line));
        }
    }

    /// Review of PR 52: a model that starts with `-` would reach the agent as a flag (PowerShell drops the quotes of a
    /// native command's argument).
    #[test]
    fn a_model_never_becomes_a_flag() {
        for bad in ["-rf", "--help", " -x"] {
            assert_eq!(start_line(&pick(Agent::Codex, bad)), Err(BadModel));
            assert_eq!(
                plan(&pick(Agent::Agy, bad), Some(&run(Agent::Agy, DEFAULT))),
                Err(BadModel)
            );
        }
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

    /// Review of PR 52: what the bar types is read back as the same tool and model, so a tab it started never shows a
    /// model change it does not have.
    #[test]
    fn a_start_line_reads_back_as_its_pick() {
        for p in [
            pick(Agent::Claude, "opus"),
            pick(Agent::Codex, "gpt-6.1-sol"),
            pick(Agent::Agy, "gemini-4-neon-medium"),
            pick(Agent::Codex, DEFAULT),
        ] {
            let line = start_line(&p).unwrap();
            assert_eq!(agent_of_command(&line), Some(run(p.agent, &p.model)));
        }
        for (line, agent, model) in [
            ("codex -m=o9", Agent::Codex, "o9"),
            ("C:\\bin\\codex.cmd -m gpt-6-sol", Agent::Codex, "gpt-6-sol"),
            (
                "'C:\\Program Files\\x\\agy.exe' --continue",
                Agent::Agy,
                DEFAULT,
            ),
            ("claude --model=opus", Agent::Claude, "opus"),
        ] {
            assert_eq!(agent_of_command(line), Some(run(agent, model)), "{line}");
        }
        assert_eq!(agent_of_command("pwsh -c echo"), None);
        assert_eq!(agent_of_command(""), None);
    }

    #[test]
    fn the_restart_decision() {
        let claude = run(Agent::Claude, DEFAULT);
        let codex = run(Agent::Codex, DEFAULT);
        // A session whose model is not known, nothing picked: only the message.
        assert_eq!(
            plan(&pick(Agent::Claude, DEFAULT), Some(&claude)),
            Ok(Plan::Send)
        );
        // Another tool: a restart, with its model as a start flag.
        let sol = pick(Agent::Codex, "gpt-6-sol");
        assert_eq!(
            plan(&sol, Some(&claude)),
            Ok(Plan::Restart("codex -m gpt-6-sol".into()))
        );
        assert!(restarts(&sol, Some(&claude)));
        assert!(
            restarts(&sol, Some(&codex)),
            "Codex takes a model only at its start: the restart line shows"
        );
        assert!(!restarts(&pick(Agent::Claude, "opus"), Some(&claude)));
        assert!(
            !restarts(&sol, None),
            "nothing runs: a start, no restart line"
        );
        // Claude, another model: /model first; the one that runs already: nothing more.
        let opus = pick(Agent::Claude, "opus");
        assert_eq!(
            plan(&opus, Some(&claude)),
            Ok(Plan::Prelude("/model opus".into()))
        );
        assert_eq!(
            plan(&opus, Some(&run(Agent::Claude, "opus"))),
            Ok(Plan::Send)
        );
        assert!(!model_changes(&opus, Some(&run(Agent::Claude, "opus"))));
        assert!(model_changes(&sol, Some(&claude)));
        // Antigravity goes on with its conversation.
        assert_eq!(
            plan(
                &pick(Agent::Agy, "gemini-4-neon-medium"),
                Some(&run(Agent::Agy, DEFAULT))
            ),
            Ok(Plan::Restart(
                "agy --continue --model gemini-4-neon-medium".into()
            ))
        );
        // Nothing runs: a start.
        assert_eq!(
            plan(&pick(Agent::Claude, "haiku"), None),
            Ok(Plan::Start("claude --model haiku".into()))
        );
    }

    #[test]
    fn a_list_that_could_not_be_read_changes_no_pick() {
        let first = |model: &str, read| {
            let p = Pick {
                agent: Agent::Agy,
                model: model.into(),
            };
            let of = |a| or_keep(Some(&p), a, read, agy_fallback());
            first_pick(Some(&p), &[Agent::Claude, Agent::Agy], of).model
        };
        assert_eq!(first("gemini-9", false), "gemini-9");
        assert_eq!(first("gemini-9", true), agy_fallback()[0].id);
        assert_eq!(first(DEFAULT, false), agy_fallback()[0].id);
    }

    #[test]
    fn the_saved_pick_is_read_with_care() {
        let read = |v: Value| saved_pick(&v);
        assert_eq!(
            read(json!({"key": "Ctrl+Space", "agent": "codex", "model": "gpt-6-sol"})),
            Some(pick(Agent::Codex, "gpt-6-sol"))
        );
        assert_eq!(read(json!({"agent": "gemini"})), None);
        assert_eq!(read(Value::Null), None);
        // The custom agent of an older version.
        assert_eq!(
            read(json!({"agent": "custom", "model": "m", "custom": {"command": "aider"}})),
            None
        );
        assert_eq!(
            read(json!({"agent": "agy"})),
            Some(pick(Agent::Agy, DEFAULT))
        );
        // A model that may not be typed.
        assert_eq!(
            read(json!({"agent": "claude", "model": "opus; rm x"})),
            Some(pick(Agent::Claude, DEFAULT))
        );
    }

    /// What an older version saved (its Default row, its custom agent) gives Claude Sonnet, a row of the list.
    #[test]
    fn an_older_version_s_pick_opens_on_claude_sonnet() {
        for old in [
            json!({"agent": "claude", "model": "default"}),
            json!({"agent": "claude"}),
            json!({"agent": "custom", "model": "default", "custom": {"command": "aider"}}),
        ] {
            let first = first_pick(saved_pick(&old).as_ref(), &Agent::ALL, |_| claude_models());
            assert_eq!(first, pick(Agent::Claude, "sonnet"), "{old}");
            let rows = list_rows(&[Agent::Claude], |_| claude_models());
            assert!(rows.iter().any(|r| r.is(&first)), "{old}");
        }
    }

    #[test]
    fn the_tools_and_their_words() {
        for a in Agent::ALL {
            assert_eq!(Agent::from_word(a.word()), Some(a));
        }
        assert_eq!(Agent::ALL.map(Agent::index), [0, 1, 2]);
        assert!(Agent::Claude.hooks() && !Agent::Codex.hooks() && !Agent::Agy.hooks());
        assert_eq!(Agent::Agy.name(), "Antigravity");
    }
}
