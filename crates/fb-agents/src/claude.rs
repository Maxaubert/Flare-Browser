//! Claude Code without its terminal: `claude -p` with JSON lines in and out.
//!
//! Recorded from claude 2.1.358 on 2026-12-27. `--permission-prompt-tool stdio` is not in its documentation; without it a
//! permission question is refused with no word to us. A message of a kind we do not know is passed over: a newer Claude
//! Code may say more.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::event::{Ask, AskKind, Command, End, Event, Picture, Question, Reply};
use crate::run::Talk;

/// The arguments of a process that is only asked for its commands.
pub const ASK_ARGS: [&str; 6] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
];

/// How to start it.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// `sonnet`, `opus` or a whole model id; `None` for the person's own default.
    pub model: Option<String>,
    /// A new session with this id (a UUID), or with `resume` the one that has it.
    pub session: String,
    pub resume: bool,
    /// A file with MCP servers for this run only.
    pub mcp_config: Option<PathBuf>,
    /// Leave the person's own MCP servers out. Off by Max's choice: a chat has what the tool has in a terminal.
    pub only_these_servers: bool,
    /// A file with text for the system prompt.
    pub prompt_file: Option<PathBuf>,
    /// A settings file on top of the person's own.
    pub settings: Option<PathBuf>,
}

impl Start {
    /// The program's arguments. The person's text is never one of them.
    pub fn args(&self) -> Vec<String> {
        let mut a: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--permission-prompt-tool",
            "stdio",
            if self.resume {
                "--resume"
            } else {
                "--session-id"
            },
        ]
        .map(String::from)
        .to_vec();
        a.push(self.session.clone());
        let mut two = |k: &str, v: String| a.extend([k.to_string(), v]);
        if let Some(m) = &self.model {
            two("--model", m.clone());
        }
        if let Some(f) = &self.mcp_config {
            two("--mcp-config", f.to_string_lossy().into_owned());
        }
        if let Some(f) = &self.settings {
            two("--settings", f.to_string_lossy().into_owned());
        }
        if let Some(f) = &self.prompt_file {
            two(
                "--append-system-prompt-file",
                f.to_string_lossy().into_owned(),
            );
        }
        if self.only_these_servers {
            a.push("--strict-mcp-config".to_string());
        }
        a
    }
}

/// [`Claude`] as every tool is spoken to.
#[derive(Default)]
pub struct ClaudeTalk {
    talk: Claude,
    out: Vec<String>,
}

impl Talk for ClaudeTalk {
    fn hello(&mut self) {
        self.out.push(self.talk.hello());
    }

    fn say(&mut self, id: &str, text: &str, pictures: &[Picture]) {
        self.out.push(self.talk.say(id, text, pictures));
    }

    fn model(&mut self, model: &str) {
        self.out.push(self.talk.model(model));
    }

    fn stop(&mut self) -> bool {
        self.out.extend(self.talk.stop());
        self.talk.stopping
    }

    fn reply(&mut self, id: &str, reply: &Reply) -> bool {
        let line = self.talk.reply(id, reply);
        let ok = line.is_some();
        self.out.extend(line);
        ok
    }

    fn line(&mut self, line: &str) -> Vec<Event> {
        let events = self.talk.line(line);
        self.out.append(&mut self.talk.refused);
        events
    }

    fn lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.out)
    }
}

/// The talk with one Claude Code process: its lines to [`Event`]s, and ours to lines. No process in here.
#[derive(Default)]
pub struct Claude {
    /// Our control requests so far (their ids).
    asked: u64,
    waiting: HashMap<String, Waiting>,
    /// The messages whose text came in pieces: the whole one that follows says nothing new.
    streamed: HashSet<String>,
    /// The streamed message now.
    message: String,
    /// The answer has text in this turn; and a new text block needs a gap before it.
    said: bool,
    gap: bool,
    stopping: bool,
    /// The messages it did not take yet, those of them that a stop drops, and whether a turn runs.
    given: Vec<String>,
    drops: Vec<String>,
    turn: bool,
    ready: bool,
    /// The message it began with and did not send back yet: a slash command's answer comes before that.
    began: Option<String>,
    /// The last one that was said to be taken before it came back.
    early: String,
    /// Answers of our own to what no person is asked about.
    refused: Vec<String>,
}

/// A question that waits for the person.
struct Waiting {
    input: Value,
    /// It is `AskUserQuestion`, which wants answers; anything else wants a yes or a no.
    questions: bool,
    /// What it offers for a yes that lasts.
    offers: Vec<Value>,
    /// An agent of its own asks, which may work on after the turn.
    agent: bool,
}

/// Most text of a step's title.
const TITLE_MAX: usize = 90;

impl Claude {
    /// The line that must go first. Its answer brings the slash commands.
    pub fn hello(&mut self) -> String {
        self.control(json!({"subtype": "initialize"}))
    }

    /// The person's message; `id` (a UUID) comes back in [`Event::Took`].
    pub fn say(&mut self, id: &str, text: &str, pictures: &[Picture]) -> String {
        self.given.push(id.to_string());
        let mut content = json!(text);
        if !pictures.is_empty() {
            // The words come last: a slash command before a picture is not one (2.1.358).
            let mut all: Vec<Value> = (pictures.iter())
                .map(|p| {
                    let of = json!({"type": "base64", "media_type": p.kind, "data": &*p.data});
                    json!({"type": "image", "source": of})
                })
                .collect();
            if !text.is_empty() {
                all.push(json!({"type": "text", "text": text}));
            }
            content = all.into();
        }
        json!({"type": "user", "uuid": id, "message": {"role": "user", "content": content}})
            .to_string()
    }

    /// Another model from the next message on. Unlike a typed `/model`, the person's saved default stays.
    pub fn model(&mut self, model: &str) -> String {
        self.control(json!({"subtype": "set_model", "model": model}))
    }

    /// Stops the turn that runs, and the messages that wait; the process stays. `None` when it does nothing: said all the
    /// same, a failure of the next turn would read as a stop.
    pub fn stop(&mut self) -> Option<String> {
        if !self.turn && self.given.is_empty() {
            return None;
        }
        self.stopping = true;
        self.drops.clone_from(&self.given);
        Some(self.control(json!({"subtype": "interrupt"})))
    }

    /// The answer to the question `id`. `None` when it waits no more, or when the answer is not one to that question.
    pub fn reply(&mut self, id: &str, reply: &Reply) -> Option<String> {
        let Waiting {
            input,
            questions,
            offers,
            ..
        } = self.waiting.get(id)?;
        let questions = input["questions"].as_array().filter(|_| *questions);
        let answer = match (reply, questions) {
            (Reply::Deny, _) => json!({"behavior": "deny", "message": "The person said no."}),
            (Reply::Answers(a), Some(q)) if a.len() == q.len() => {
                let mut input = input.clone();
                input["answers"] = q
                    .iter()
                    .zip(a)
                    .map(|(q, a)| (text(&q["question"]), Value::from(a.as_str())))
                    .collect::<serde_json::Map<_, _>>()
                    .into();
                json!({"behavior": "allow", "updatedInput": input})
            }
            (Reply::Allow, None) => json!({"behavior": "allow", "updatedInput": input}),
            (Reply::AllowForChat, None) if !offers.is_empty() => {
                json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": offers})
            }
            _ => return None,
        };
        self.waiting.remove(id);
        let r = json!({"subtype": "success", "request_id": id, "response": answer});
        Some(json!({"type": "control_response", "response": r}).to_string())
    }

    fn control(&mut self, request: Value) -> String {
        self.asked += 1;
        let id = format!("app-{}", self.asked);
        json!({"type": "control_request", "request_id": id, "request": request}).to_string()
    }

    /// One line from the tool.
    pub fn line(&mut self, line: &str) -> Vec<Event> {
        let events = self.heard(line);
        for e in &events {
            match e {
                Event::Took(id) => {
                    self.given.retain(|g| g != id);
                    self.turn = true;
                }
                Event::TurnEnd(_) => {
                    self.turn = false;
                    let drops = std::mem::take(&mut self.drops);
                    self.given.retain(|g| !drops.contains(g));
                }
                _ => {}
            }
        }
        events
    }

    fn heard(&mut self, line: &str) -> Vec<Event> {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        // What an agent of its own says is that step's business, not the answer. Its questions come as control requests.
        if m["parent_tool_use_id"].is_string() {
            return Vec::new();
        }
        match m["type"].as_str().unwrap_or_default() {
            "system" if m["subtype"] == "init" => self.init(&m),
            "stream_event" => self.stream(&m["event"]),
            "command_lifecycle" => {
                if m["state"] == "started" {
                    self.began = Some(text(&m["command_uuid"]));
                }
                Vec::new()
            }
            "assistant" => {
                let mut out = Vec::new();
                if m["message"]["model"] == "<synthetic>" {
                    out.extend(self.took_early());
                }
                out.extend(self.whole(&m["message"]));
                out
            }
            "user" => self.user(&m),
            "control_request" => self.asks(&m),
            "control_cancel_request" => {
                let id = text(&m["request_id"]);
                self.waiting.remove(&id);
                vec![Event::AskGone(id)]
            }
            "control_response" => commands(&m["response"]["response"]["commands"]),
            "result" => self.result(&m),
            _ => Vec::new(),
        }
    }

    /// It comes again at each turn; the first one says that the tool is up.
    fn init(&mut self, m: &Value) -> Vec<Event> {
        if std::mem::replace(&mut self.ready, true) {
            return Vec::new();
        }
        vec![Event::Ready {
            session: text(&m["session_id"]),
            model: text(&m["model"]),
        }]
    }

    fn stream(&mut self, e: &Value) -> Vec<Event> {
        match e["type"].as_str().unwrap_or_default() {
            "message_start" => self.message = text(&e["message"]["id"]),
            "content_block_start" if e["content_block"]["type"] == "text" => self.gap = self.said,
            "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                self.streamed.insert(self.message.clone());
                return self.text(text(&e["delta"]["text"]));
            }
            _ => {}
        }
        Vec::new()
    }

    fn text(&mut self, t: String) -> Vec<Event> {
        if t.is_empty() {
            return Vec::new();
        }
        self.said = true;
        let gap = if std::mem::take(&mut self.gap) {
            "\n\n"
        } else {
            ""
        };
        vec![Event::Text(format!("{gap}{t}"))]
    }

    /// A whole message: its steps, and its text when that did not come in pieces (an error of the service).
    fn whole(&mut self, m: &Value) -> Vec<Event> {
        let streamed = self.streamed.contains(m["id"].as_str().unwrap_or_default());
        let mut out = Vec::new();
        for b in m["content"].as_array().into_iter().flatten() {
            match b["type"].as_str().unwrap_or_default() {
                "tool_use" => out.push(Event::Step {
                    id: text(&b["id"]),
                    title: step(b["name"].as_str().unwrap_or_default(), &b["input"]),
                }),
                "text" if !streamed => {
                    self.gap = self.said;
                    out.extend(self.text(text(&b["text"])));
                }
                _ => {}
            }
        }
        out
    }

    /// A step's result, or our own message back: the tool took it.
    fn user(&mut self, m: &Value) -> Vec<Event> {
        let results = m["message"]["content"].as_array().into_iter().flatten();
        let mut out: Vec<Event> = results
            .filter(|b| b["type"] == "tool_result")
            .map(|b| Event::StepDone {
                id: text(&b["tool_use_id"]),
                ok: b["is_error"] != true,
            })
            .collect();
        if m["isReplay"] != true {
            return out;
        }
        if m["local_command_run"].is_null() {
            let id = text(&m["uuid"]);
            self.began.take_if(|b| *b == id);
            if id != self.early {
                out.push(Event::Took(id));
            }
        } else if !self.said {
            // Some commands (`/compact`) answer nowhere else.
            let words = command_words(m["message"]["content"].as_str().unwrap_or_default());
            if !words.is_empty() {
                out.extend(self.took_early());
                out.extend(self.text(words));
            }
        }
        out
    }

    /// A command's answer comes now: it took that message, whatever else waits.
    fn took_early(&mut self) -> Option<Event> {
        self.early = self.began.take()?;
        Some(Event::Took(self.early.clone()))
    }

    fn asks(&mut self, m: &Value) -> Vec<Event> {
        let (id, r) = (text(&m["request_id"]), &m["request"]);
        if r["subtype"] != "can_use_tool" {
            // Nobody here can answer it (a server's form, for one), and with no answer it would wait for ever.
            let e = json!({"subtype": "error", "request_id": id, "error": "not supported here"});
            let e = json!({"type": "control_response", "response": e});
            self.refused.push(e.to_string());
            return Vec::new();
        }
        let input = r["input"].clone();
        let list = input["questions"]
            .as_array()
            .filter(|_| r["tool_name"] == "AskUserQuestion");
        let questions = list.is_some();
        let mut offers = Vec::new();
        let kind = match list {
            Some(q) => AskKind::Questions(q.iter().map(question).collect()),
            None => {
                let tool = text(&r["tool_name"]);
                let mut says = Vec::new();
                // Some questions are to be answered one by one, whatever else it sends.
                if r["suppress_always_allow_rule"] != true {
                    (offers, says) = for_this_chat(&tool, &r["permission_suggestions"]);
                }
                let mut detail = detail(&input);
                for (name, k) in [
                    ("blocked path", "blocked_path"),
                    ("Claude says", "decision_reason"),
                ] {
                    if let Some(v) = r[k].as_str().filter(|v| !v.trim().is_empty()) {
                        detail.push((name.to_string(), shown(v)));
                    }
                }
                AskKind::Permission {
                    title: match tool.as_str() {
                        // Its description is the tool's own words: the command is what counts.
                        "Bash" | "PowerShell" => "Run a command".to_string(),
                        _ => title(&tool, &input),
                    },
                    detail,
                    for_chat: says,
                    tool,
                }
            }
        };
        let waiting = Waiting {
            input,
            questions,
            offers,
            agent: r["agent_id"].is_string(),
        };
        self.waiting.insert(id.clone(), waiting);
        vec![Event::Ask(Ask { id, kind })]
    }

    fn result(&mut self, m: &Value) -> Vec<Event> {
        let said = std::mem::take(&mut self.said);
        let stopped = std::mem::take(&mut self.stopping);
        self.gap = false;
        self.streamed.clear();
        let mut out = Vec::new();
        for (id, w) in std::mem::take(&mut self.waiting) {
            // The card goes with the turn. An agent that works on would wait for its answer for ever.
            if w.agent {
                let no = json!({"behavior": "deny", "message": "Nobody answered before the turn ended."});
                let r = json!({"subtype": "success", "request_id": id, "response": no});
                let r = json!({"type": "control_response", "response": r});
                self.refused.push(r.to_string());
            }
            out.push(Event::AskGone(id));
        }
        let last = text(&m["result"]);
        let end = if stopped && m["subtype"] != "success" {
            End::Stopped
        } else if m["is_error"] == true || m["subtype"] != "success" {
            let errors = m["errors"].as_array().into_iter().flatten();
            let why: Vec<&str> = errors.filter_map(Value::as_str).collect();
            End::Failed(if why.is_empty() { last } else { why.join("\n") })
        } else {
            // A slash command may answer here only.
            if !said && !last.is_empty() {
                out.push(Event::Text(last));
            }
            End::Done
        };
        out.push(Event::TurnEnd(end));
        out
    }
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// What a command of the tool's own printed, without a terminal's colours.
fn command_words(content: &str) -> String {
    let inside = content.split_once("<local-command-stdout>");
    let inside = inside.and_then(|(_, r)| r.rsplit_once("</local-command-stdout>"));
    let mut parts = inside.map_or("", |(w, _)| w).split('\u{1b}');
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        // "[2m": it ends with its first letter.
        let end = p.find(|c: char| c.is_ascii_alphabetic());
        out.push_str(end.map_or("", |n| &p[n + 1..]));
    }
    out.trim().to_string()
}

fn commands(list: &Value) -> Vec<Event> {
    let Some(list) = list.as_array() else {
        return Vec::new();
    };
    let one = |c: &Value| Command {
        name: text(&c["name"]),
        about: text(&c["description"])
            .trim_end_matches(c["descriptionEnding"].as_str().unwrap_or("\0"))
            .to_string(),
        args: text(&c["argumentHint"]),
    };
    vec![Event::Commands(list.iter().map(one).collect())]
}

fn question(q: &Value) -> Question {
    let options = q["options"].as_array().into_iter().flatten();
    Question {
        text: text(&q["question"]),
        options: options
            .map(|o| (text(&o["label"]), text(&o["description"])))
            .collect(),
        many: q["multiSelect"] == true,
        secret: false,
    }
}

/// What it offers for a yes that lasts, kept to this session (a click in a chat never changes the person's settings
/// files), and each in words. Only rules about the tool that asks, and the mode for file changes when a file tool asks;
/// a rule for every command is never offered.
fn for_this_chat(tool: &str, offers: &Value) -> (Vec<Value>, Vec<String>) {
    let (mut kept, mut says) = (Vec::new(), Vec::new());
    for o in offers.as_array().into_iter().flatten() {
        let words = match o["type"].as_str() {
            Some("addRules") if o["behavior"] == "allow" => rules(tool, &o["rules"]),
            Some("setMode")
                if o["mode"] == "acceptEdits"
                    && matches!(tool, "Write" | "Edit" | "NotebookEdit") =>
            {
                Some(vec![
                    "All file changes in the chat's folder, and simple file commands".to_string(),
                ])
            }
            _ => None,
        };
        if let Some(words) = words {
            let mut o = o.clone();
            o["destination"] = "session".into();
            kept.push(o);
            says.extend(words);
        }
    }
    (kept, says)
}

/// The rules in words; `None` when one of them is wider than what was asked.
fn rules(tool: &str, rules: &Value) -> Option<Vec<String>> {
    let rules = rules.as_array().filter(|r| !r.is_empty())?;
    let one = |r: &Value| {
        if r["toolName"] != tool {
            return None;
        }
        match r["ruleContent"].as_str().map(str::trim) {
            Some(c) if !matches!(c, "" | "*" | ":*") => Some(format!("{tool}: {}", shown(c))),
            _ if matches!(tool, "Bash" | "PowerShell") => None,
            _ => Some(format!("Every use of {tool}")),
        }
    };
    rules.iter().map(one).collect()
}

/// A step in a few words: "Write notes.txt", "Search the web: usb-c cable".
/// Steps that tell the person nothing: a look at the page, a wait, a question that stands in the chat itself (Max,
/// 2026-12-28). They get no line; the chat says that it works.
pub(crate) fn quiet(tool: &str) -> bool {
    const OURS: [&str; 7] = [
        "current_page",
        "list_tabs",
        "screenshot",
        "snapshot",
        "scroll",
        "wait",
        "show_card",
    ];
    ["AskUserQuestion", "ToolSearch"].contains(&tool)
        || tool
            .strip_prefix("mcp__flare-browser__")
            .is_some_and(|t| OURS.contains(&t))
}

/// The line of a step; empty for a quiet one.
pub(crate) fn step(tool: &str, input: &Value) -> String {
    if quiet(tool) {
        return String::new();
    }
    title(tool, input)
}

pub(crate) fn title(tool: &str, input: &Value) -> String {
    let get = |k: &str| input[k].as_str().unwrap_or_default();
    let file = |k: &str| {
        let p = get(k);
        p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()
    };
    let (what, on) = match tool {
        "Read" | "Write" | "Edit" => (tool.to_string(), file("file_path")),
        "NotebookEdit" => ("Edit".to_string(), file("notebook_path")),
        "Bash" | "PowerShell" if !get("description").is_empty() => {
            (String::new(), get("description").to_string())
        }
        "Bash" | "PowerShell" => ("Run".to_string(), get("command").to_string()),
        "WebSearch" => ("Search the web:".to_string(), get("query").to_string()),
        "WebFetch" => ("Read".to_string(), get("url").to_string()),
        "Glob" | "Grep" => ("Look for".to_string(), get("pattern").to_string()),
        "Task" | "Agent" => ("Agent:".to_string(), get("description").to_string()),
        "Skill" => ("Skill:".to_string(), get("skill").to_string()),
        "AskUserQuestion" => ("Ask you something".to_string(), String::new()),
        "ToolSearch" => ("Look for a tool".to_string(), String::new()),
        // The browser's own server, whose tools the person sees at work beside the chat.
        "mcp__flare-browser__current_page" => ("Read the page".to_string(), String::new()),
        "mcp__flare-browser__snapshot" => ("Look at the page".to_string(), String::new()),
        "mcp__flare-browser__screenshot" => {
            ("Take a picture of the page".to_string(), String::new())
        }
        "mcp__flare-browser__navigate" => ("Go to".to_string(), get("url").to_string()),
        "mcp__flare-browser__open_tab" => ("Open a tab".to_string(), get("url").to_string()),
        "mcp__flare-browser__click" => ("Click on the page".to_string(), String::new()),
        "mcp__flare-browser__type" => ("Type on the page".to_string(), String::new()),
        "mcp__flare-browser__press" => ("Press a key on the page".to_string(), String::new()),
        "mcp__flare-browser__list_tabs" => ("Look at the tabs".to_string(), String::new()),
        // mcp__server__open_tab
        _ => {
            let name = tool.rsplit("__").next().unwrap_or(tool).replace('_', " ");
            let mut c = name.chars();
            let first = c.next().map(|f| f.to_uppercase().to_string());
            (first.unwrap_or_default() + c.as_str(), String::new())
        }
    };
    let all = format!("{what} {on}");
    let one: Vec<&str> = all.split_whitespace().collect();
    cut(&one.join(" "), TITLE_MAX)
}

pub(crate) fn cut(s: &str, most: usize) -> String {
    if s.chars().count() <= most {
        return s.to_string();
    }
    let mut t: String = s.chars().take(most - 1).collect();
    t.push('\u{2026}');
    t
}

/// The fields that say what is touched: they come first.
const FIRST: [&str; 5] = ["command", "file_path", "notebook_path", "url", "path"];

/// Everything it would do, for the person who says yes: a name and a value each, nothing left out.
pub(crate) fn detail(input: &Value) -> Vec<(String, String)> {
    let Some(fields) = input.as_object() else {
        return vec![("input".to_string(), shown(&input.to_string()))];
    };
    let mut all: Vec<(String, String)> = fields
        .iter()
        .map(|(k, v)| {
            let v = v.as_str().map_or_else(|| v.to_string(), String::from);
            (shown(k), shown(&v))
        })
        .collect();
    all.sort_by_key(|(k, _)| FIRST.iter().position(|f| f == k).unwrap_or(FIRST.len()));
    all
}

/// Characters that do not show, or that turn the text around, written out: what the person reads is what runs.
pub(crate) fn shown(s: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if hidden(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
#[path = "claude_test.rs"]
mod tests;
