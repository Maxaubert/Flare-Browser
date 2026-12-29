//! Antigravity without its terminal: `agy acp`, the Agent Client Protocol (JSON-RPC lines in and out).
//!
//! Recorded from agy 1.6.4 on 2026-12-28; its odd sides are also in T3 Code's `AntigravityAcpSupport.ts` (MIT). The person's
//! own settings decide what it may do without a question. A message into a turn that runs is one more `session/prompt`:
//! the one before it is answered at once, and the turn goes on under the new one.

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{Map, Value, json};

use crate::claude::{detail, shown, step, text, title};
use crate::event::{Ask, AskKind, Command, End, Event, Picture, Question, Reply};
use crate::run::Talk;

/// The program's arguments.
pub const ARGS: [&str; 1] = ["acp"];
/// Its error for "nobody is signed in".
const SIGNED_OUT: i64 = -32000;

/// How to start a chat.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// `None` for the person's own default.
    pub model: Option<String>,
    /// The session to go on with.
    pub session: Option<String>,
    pub folder: String,
    pub instructions: String,
    /// The app's own MCP server, beside the person's.
    pub server: Option<Server>,
    /// The app's name.
    pub client: String,
}

#[derive(Debug, Clone, Default)]
pub struct Server {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    /// For the server only: what Antigravity runs in a shell does not get them.
    pub env: Vec<(String, String)>,
    /// Its tools that need no question.
    pub allowed: Vec<String>,
}

/// What one of our requests was for.
enum Asked {
    Hello,
    Resume,
    Open,
    Model(String),
    Prompt,
}

/// A message Antigravity has, whose request is not answered yet.
struct Prompt {
    request: u64,
    id: String,
    /// It works on it, and that was said.
    taken: bool,
}

/// A question that waits for the person.
struct Waiting {
    /// Its id as it came: a number or a text.
    id: Value,
    how: How,
}

enum How {
    /// The options' ids for yes and no.
    Pick(Value, Option<Value>),
    /// Each question's name, its options (the word to send, the label), and whether several may be picked.
    Form(Vec<Field>),
}

struct Field {
    name: String,
    options: Vec<(String, String)>,
    many: bool,
}

pub struct Agy {
    start: Start,
    /// The model wanted, and the one it was told.
    model: Option<String>,
    set: Option<String>,
    requests: u64,
    asked: HashMap<u64, Asked>,
    session: Option<String>,
    queue: VecDeque<(String, String, Vec<Picture>)>,
    running: VecDeque<Prompt>,
    stopping: bool,
    /// The stop dropped messages that Antigravity did not have.
    dropped: bool,
    waiting: HashMap<String, Waiting>,
    steps: HashSet<String>,
    /// The piece of the answer that is written: another one starts a new paragraph.
    piece: Option<Value>,
    /// What it says with no message to answer (a command it left running ended).
    late: String,
    out: Vec<String>,
}

impl Agy {
    pub fn new(start: Start) -> Self {
        Self {
            model: start.model.clone(),
            start,
            set: None,
            requests: 0,
            asked: HashMap::new(),
            session: None,
            queue: VecDeque::new(),
            running: VecDeque::new(),
            stopping: false,
            dropped: false,
            waiting: HashMap::new(),
            steps: HashSet::new(),
            piece: None,
            late: String::new(),
            out: Vec::new(),
        }
    }

    fn request(&mut self, method: &str, params: &Value, what: Asked) -> u64 {
        self.requests += 1;
        self.asked.insert(self.requests, what);
        self.out.push(request(self.requests, method, params));
        self.requests
    }

    fn open(&mut self, method: &str, what: Asked) {
        let mut p = json!({"cwd": self.start.folder, "mcpServers": []});
        let mut own = json!({});
        if let Some(s) = &self.start.server {
            let env = s.env.iter().map(|(k, v)| json!({"name": k, "value": v}));
            p["mcpServers"] = json!([{
                "name": s.name, "command": s.program, "args": s.args, "env": env.collect::<Vec<_>>(),
            }]);
            // Offered as they are. Else it reads each tool's file first, and calls it through another tool.
            own["eagerMcpServers"] = json!([s.name]);
        }
        if !self.start.instructions.is_empty() {
            own["systemPrompt"] = json!({"append": self.start.instructions});
        }
        p["_meta"] = json!({"antigravity": own});
        if let Some(s) = self
            .start
            .session
            .as_ref()
            .filter(|_| method != "session/new")
        {
            p["sessionId"] = json!(s);
        }
        self.request(method, &p, what);
    }

    /// Sends what waits, as far as it can take it now.
    fn flush(&mut self) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let modeling = self.asked.values().any(|a| matches!(a, Asked::Model(_)));
        if modeling || self.stopping {
            return;
        }
        // From the next turn on.
        if let Some(m) = self.model.clone()
            && self.running.is_empty()
            && !self.queue.is_empty()
            && self.set.as_ref() != Some(&m)
        {
            let p = json!({"sessionId": session, "modelId": m});
            self.request("session/set_model", &p, Asked::Model(m));
            return;
        }
        // It takes messages in any order until it works on the one before.
        while self.running.back().is_none_or(|p| p.taken)
            && let Some((id, text, pictures)) = self.queue.pop_front()
        {
            let picture =
                |p: &Picture| json!({"type": "image", "mimeType": p.kind, "data": &*p.data});
            let mut prompt: Vec<Value> = Vec::new();
            if !text.is_empty() {
                prompt.push(json!({"type": "text", "text": text}));
            }
            prompt.extend(pictures.iter().map(picture));
            let p = json!({"sessionId": session, "prompt": prompt});
            let request = self.request("session/prompt", &p, Asked::Prompt);
            self.running.push_back(Prompt {
                request,
                id,
                taken: false,
            });
        }
    }

    /// It works on the message in front.
    fn taken(&mut self) -> Vec<Event> {
        let Some(p) = self.running.front_mut().filter(|p| !p.taken) else {
            return Vec::new();
        };
        p.taken = true;
        let id = p.id.clone();
        let out = self.took(id);
        self.flush();
        out
    }

    fn took(&mut self, id: String) -> Vec<Event> {
        let mut out = vec![Event::Took(id)];
        // The message came into something it said by itself: that goes on in this answer.
        if !self.late.is_empty() {
            out.push(Event::Text(std::mem::take(&mut self.late)));
        }
        out
    }

    fn answered(&mut self, id: u64, m: &Value) -> Vec<Event> {
        let Some(what) = self.asked.remove(&id) else {
            return Vec::new();
        };
        let error = m.get("error").map(why);
        let r = &m["result"];
        if m["error"]["code"].as_i64() == Some(SIGNED_OUT) && !matches!(what, Asked::Prompt) {
            return closed(
                "Antigravity is not signed in. Sign in once in a terminal with: agy login".into(),
            );
        }
        match (what, error) {
            (Asked::Hello | Asked::Open, Some(e)) => return closed(e),
            (Asked::Hello, None) if self.start.session.is_some() => {
                self.open("session/resume", Asked::Resume);
            }
            (Asked::Hello, None) => self.open("session/new", Asked::Open),
            // It says here only that it could not read it. This one says whether it is there; all that was said comes with
            // it, and is not read: no session is up yet.
            (Asked::Resume, Some(_)) => self.open("session/load", Asked::Open),
            (Asked::Resume | Asked::Open, None) => {
                let new = r["sessionId"].as_str().map(String::from);
                let session = new.or(self.start.session.clone()).unwrap_or_default();
                self.session = Some(session.clone());
                let mut out = vec![Event::Ready {
                    session,
                    model: text(&r["models"]["currentModelId"]),
                }];
                out.extend(self.stopped_early());
                self.flush();
                return out;
            }
            (Asked::Model(m), None) => {
                self.set = Some(m);
                let out = self.stopped_early();
                self.flush();
                return out;
            }
            (Asked::Model(m), Some(e)) => {
                // Not with another model than the person picked.
                if self.model.as_ref() == Some(&m) {
                    let mut out = self.stopped_early();
                    let n = out.len();
                    out.extend(self.queue.drain(..).map(|(id, ..)| Event::Took(id)));
                    // Nothing waits for it after a stop.
                    if out.len() > n {
                        out.push(Event::TurnEnd(End::Failed(e)));
                        out.extend(self.said_late());
                    }
                    return out;
                }
                let out = self.stopped_early();
                self.flush();
                return out;
            }
            (Asked::Prompt, error) => return self.prompt_done(id, r, error),
        }
        Vec::new()
    }

    /// The stop came before any message was sent.
    fn stopped_early(&mut self) -> Vec<Event> {
        self.dropped = false;
        if !std::mem::take(&mut self.stopping) {
            return Vec::new();
        }
        let mut out = vec![Event::TurnEnd(End::Stopped)];
        if self.queue.is_empty() {
            out.extend(self.said_late());
        }
        out
    }

    /// What it said by itself, as an answer of its own.
    fn said_late(&mut self) -> Vec<Event> {
        self.piece = None;
        if self.late.is_empty() {
            return Vec::new();
        }
        let late = std::mem::take(&mut self.late);
        vec![Event::Text(late), Event::TurnEnd(End::Done)]
    }

    fn prompt_done(&mut self, request: u64, r: &Value, error: Option<String>) -> Vec<Event> {
        let Some(at) = self.running.iter().position(|p| p.request == request) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(p) = self.running.remove(at)
            && !p.taken
        {
            out.extend(self.took(p.id));
        }
        let error = error.or_else(|| match r["stopReason"].as_str() {
            Some("refusal") => {
                Some("Antigravity did not go on. Your limit may be used up: agy usage".into())
            }
            Some("max_tokens" | "max_turn_requests") => {
                Some("The answer got too long for Antigravity.".into())
            }
            _ => None,
        });
        if !self.running.is_empty() && (error.is_none() || self.stopping) {
            // The turn goes on under the next message.
            out.extend(self.taken());
            return out;
        }
        // With another message there an error is this one's end, not that one's.
        let end = match error {
            Some(e) => End::Failed(e),
            None if r["stopReason"] == "cancelled" => End::Stopped,
            None => End::Done,
        };
        out.extend(self.over(end));
        out
    }

    /// The turn ended.
    fn over(&mut self, end: End) -> Vec<Event> {
        self.piece = None;
        self.steps.clear();
        if !self.stopping {
            self.refuse_all();
        }
        let mut out: Vec<Event> = (self.waiting.drain())
            .map(|(id, _)| Event::AskGone(id))
            .collect();
        let stopped = std::mem::take(&mut self.stopping);
        let dropped = std::mem::take(&mut self.dropped);
        let end = if stopped && end != End::Done {
            End::Stopped
        } else {
            end
        };
        let late = end == End::Done && dropped;
        out.push(Event::TurnEnd(end));
        // It was done before the stop came; the messages that waited were stopped.
        out.extend(late.then_some(Event::TurnEnd(End::Stopped)));
        self.flush();
        out
    }

    fn heard(&mut self, p: &Value) -> Vec<Event> {
        if self.session.is_none() || p["sessionId"].as_str() != self.session.as_deref() {
            return Vec::new();
        }
        let u = &p["update"];
        match u["sessionUpdate"].as_str() {
            Some("available_commands_update") => {
                let all = u["availableCommands"].as_array().into_iter().flatten();
                let one = |c: &Value| Command {
                    name: text(&c["name"]),
                    about: text(&c["description"]),
                    args: text(&c["input"]["hint"]),
                };
                return vec![Event::Commands(all.map(one).collect())];
            }
            Some("agent_message_chunk") => return self.text(u),
            Some("agent_thought_chunk") => return self.taken(),
            // It ends each of the model's replies.
            // A message that waits for its model stands below already: the text goes into its answer.
            Some("usage_update") if self.running.is_empty() && self.queue.is_empty() => {
                return self.said_late();
            }
            Some("tool_call" | "tool_call_update") if !self.running.is_empty() => {
                return self.step(u);
            }
            _ => {}
        }
        Vec::new()
    }

    fn text(&mut self, u: &Value) -> Vec<Event> {
        let t = text(&u["content"]["text"]);
        if t.is_empty() {
            return Vec::new();
        }
        let id = &u["messageId"];
        let gap = self.piece.as_ref().is_some_and(|p| p != id);
        self.piece = Some(id.clone());
        let t = if gap { format!("\n\n{t}") } else { t };
        if self.running.is_empty() {
            self.late.push_str(&t);
            return Vec::new();
        }
        let mut out = self.taken();
        out.push(Event::Text(t));
        out
    }

    fn step(&mut self, u: &Value) -> Vec<Event> {
        let id = text(&u["toolCallId"]);
        // An agent of its own has its session's id in front: that is its step's business.
        if id.is_empty() || id.contains(':') {
            return Vec::new();
        }
        let mut out = self.taken();
        if self.steps.insert(id.clone()) {
            let c = self.call(u);
            out.push(Event::Step {
                id: id.clone(),
                title: step(&c.tool, &c.input),
            });
        }
        let ok = match u["status"].as_str() {
            // A command that failed is "completed" too.
            Some("completed") => u["rawOutput"]["exit_code"].as_i64().unwrap_or(0) == 0,
            Some("failed") => false,
            _ => return out,
        };
        out.push(Event::StepDone { id, ok });
        out
    }

    /// Its tool's name and input, in the words the other tools use.
    fn call(&self, u: &Value) -> Call {
        let args = if u["args"].is_object() {
            &u["args"]
        } else {
            &u["rawInput"]
        };
        let mut input = args.as_object().cloned().unwrap_or_default();
        // Only words are its words. Whatever else it sends stays in sight, under its own name.
        let says = match input.remove("toolSummary") {
            Some(Value::String(s)) => Some(s),
            Some(v) => {
                input.insert("toolSummary".into(), v);
                None
            }
            None => None,
        };
        let mut ours = None;
        let mut named = |from: &str, to: &str| {
            if let Some(v) = input.remove(from) {
                input.insert(to.into(), v);
            }
        };
        let name = text(&u["name"]);
        let own = self.start.server.as_ref().map_or("", |s| &s.name);
        let tool = match name.as_str() {
            "run_command" => {
                named("CommandLine", "command");
                input.remove("WaitMsBeforeAsync");
                "Bash".into()
            }
            "read_file" | "write_file" | "edit_file" => {
                named("Path", "file_path");
                match name.as_str() {
                    "read_file" => "Read",
                    "write_file" => "Write",
                    _ => "Edit",
                }
                .into()
            }
            "ask_question" => "AskUserQuestion".into(),
            "call_mcp_tool" => {
                let server = field(&input, "ServerName");
                let tool = field(&input, "ToolName");
                if !own.is_empty() && server == own {
                    ours = Some(tool.clone());
                }
                // The tool's own arguments, when there is nothing else to show; else all of it, as it came.
                if input.len() == 3
                    && let Some(Value::Object(a)) = input.get("Arguments").cloned()
                {
                    input = a;
                }
                format!("mcp__{server}__{tool}")
            }
            _ => match name.strip_prefix("mcp_") {
                None => name,
                Some(rest) => {
                    let t = rest.strip_prefix(own).and_then(|t| t.strip_prefix('_'));
                    ours = t.filter(|_| !own.is_empty()).map(String::from);
                    match &ours {
                        Some(t) => format!("mcp__{own}__{t}"),
                        // Another server's name must not read as ours.
                        None if rest.starts_with("mcp__") => name,
                        None => rest.into(),
                    }
                }
            },
        };
        Call {
            tool,
            ours,
            input: Value::Object(input),
            says: says.filter(|s| !s.trim().is_empty()),
        }
    }

    /// It asks for something, and waits.
    fn asks(&mut self, id: &Value, method: &str, p: &Value) -> Vec<Event> {
        // With no message to answer nobody asked for it, and after a stop nobody wants it.
        let nobody = self.running.is_empty() || self.stopping;
        let (kind, how) = match method {
            "session/request_permission" => {
                let option = |kind: &str| {
                    let all = p["options"].as_array().into_iter().flatten();
                    let mut of = all.filter(|o| o["kind"] == kind);
                    of.next().map(|o| o["optionId"].clone())
                };
                let (yes, no) = (option("allow_once"), option("reject_once"));
                let Some(yes) = yes.filter(|_| !nobody) else {
                    self.out.push(result(id, &no.map_or_else(cancelled, pick)));
                    return Vec::new();
                };
                let c = self.call(&p["toolCall"]);
                if self.allowed(&c) {
                    self.out.push(result(id, &pick(yes)));
                    return Vec::new();
                }
                (permission(&c), How::Pick(yes, no))
            }
            "elicitation/create" => {
                match form(p).filter(|_| !nobody) {
                    Some((q, fields)) => (AskKind::Questions(q), How::Form(fields)),
                    // A form or a page we do not show.
                    None => {
                        self.out.push(result(id, &json!({"action": "cancel"})));
                        return Vec::new();
                    }
                }
            }
            _ => {
                // With no answer the turn would wait for ever.
                let e = json!({"code": -32601, "message": "not supported here"});
                let m = json!({"jsonrpc": "2.0", "id": id, "error": e});
                self.out.push(m.to_string());
                return Vec::new();
            }
        };
        let key = format!("agy-{id}");
        let waiting = Waiting {
            id: id.clone(),
            how,
        };
        self.waiting.insert(key.clone(), waiting);
        let mut out = self.taken();
        out.push(Event::Ask(Ask { id: key, kind }));
        out
    }

    /// The protocol wants each question answered. The turn's end takes them away.
    fn refuse_all(&mut self) {
        for w in self.waiting.values() {
            let r = match w.how {
                How::Pick(..) => cancelled(),
                How::Form(_) => json!({"action": "cancel"}),
            };
            self.out.push(result(&w.id, &r));
        }
    }

    fn allowed(&self, c: &Call) -> bool {
        let allowed = self.start.server.iter().flat_map(|s| &s.allowed);
        (c.ours.as_ref()).is_some_and(|t| allowed.into_iter().any(|a| a == t))
    }
}

fn field(input: &Map<String, Value>, k: &str) -> String {
    input.get(k).map(text).unwrap_or_default()
}

struct Call {
    tool: String,
    /// The tool's name, when it is one of the app's own server. What needs no question goes by this, never by `tool`.
    ours: Option<String>,
    input: Value,
    /// Its own words about it: never in a title.
    says: Option<String>,
}

impl Talk for Agy {
    fn hello(&mut self) {
        let p = json!({
            "protocolVersion": 1,
            "clientInfo": {"name": self.start.client, "title": self.start.client, "version": env!("CARGO_PKG_VERSION")},
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false,
                // Without it, its questions are a list of numbers in the answer.
                "elicitation": {"form": {}},
            },
        });
        self.request("initialize", &p, Asked::Hello);
    }

    fn say(&mut self, id: &str, text: &str, pictures: &[Picture]) {
        let m = (id.to_string(), text.to_string(), pictures.to_vec());
        self.queue.push_back(m);
        self.flush();
    }

    /// From the next turn on.
    fn model(&mut self, model: &str) {
        self.model = Some(model.to_string());
    }

    fn stop(&mut self) -> bool {
        let waits = !self.queue.is_empty();
        self.queue.clear();
        if self.running.is_empty() {
            // As soon as there is something to stop.
            self.stopping |= waits;
            return self.stopping;
        }
        (self.stopping, self.dropped) = (true, self.dropped || waits);
        self.refuse_all();
        let p = json!({"sessionId": self.session});
        let m = json!({"jsonrpc": "2.0", "method": "session/cancel", "params": p});
        self.out.push(m.to_string());
        true
    }

    fn reply(&mut self, id: &str, reply: &Reply) -> bool {
        let Some(w) = self.waiting.get(id).filter(|_| !self.stopping) else {
            return false;
        };
        let r = match (&w.how, reply) {
            (How::Pick(yes, _), Reply::Allow) => pick(yes.clone()),
            (How::Pick(_, no), Reply::Deny) => no.clone().map_or_else(cancelled, pick),
            (How::Form(_), Reply::Deny) => json!({"action": "decline"}),
            (How::Form(fields), Reply::Answers(a)) if a.len() == fields.len() => {
                let mut content = Map::new();
                for (f, a) in fields.iter().zip(a) {
                    let (k, v) = f.answer(a);
                    content.insert(k, v);
                }
                json!({"action": "accept", "content": content})
            }
            _ => return false,
        };
        self.out.push(result(&w.id, &r));
        self.waiting.remove(id);
        true
    }

    fn line(&mut self, line: &str) -> Vec<Event> {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match (m["method"].as_str(), m.get("id")) {
            (Some(method), Some(id)) => self.asks(id, method, &m["params"]),
            (Some("session/update"), None) => self.heard(&m["params"]),
            (None, Some(id)) => id
                .as_u64()
                .map_or_else(Vec::new, |id| self.answered(id, &m)),
            _ => Vec::new(),
        }
    }

    fn lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.out)
    }
}

/// Finds the sessions it has of one folder: a small talk of its own, with no chat in it. Pure.
pub struct Sessions {
    folder: String,
    requests: u64,
    found: Vec<String>,
}

impl Sessions {
    pub fn new(folder: &str) -> Self {
        Self {
            folder: folder.to_string(),
            requests: 0,
            found: Vec::new(),
        }
    }

    fn ask(&mut self, method: &str, params: &Value) -> String {
        self.requests += 1;
        request(self.requests, method, params)
    }

    pub fn hello(&mut self) -> String {
        let info = json!({"name": "cleaner", "version": env!("CARGO_PKG_VERSION")});
        let p = json!({"protocolVersion": 1, "clientInfo": info, "clientCapabilities": {}});
        self.ask("initialize", &p)
    }

    /// One line of its: the lines to send, or all the sessions' ids.
    pub fn line(&mut self, line: &str) -> Result<Vec<String>, Result<Vec<String>, String>> {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return Ok(Vec::new());
        };
        if m["id"].as_u64() != Some(self.requests) || !m["method"].is_null() {
            return Ok(Vec::new());
        }
        if let Some(e) = m.get("error") {
            return Err(Err(why(e)));
        }
        let mut p = json!({"cwd": self.folder});
        if self.requests > 1 {
            let r = &m["result"];
            let Some(all) = r["sessions"].as_array() else {
                return Err(Err("no list".into()));
            };
            // Only this very folder's, whatever the list holds.
            let ours = all.iter().filter(|s| {
                let cwd = s["cwd"].as_str().unwrap_or_default();
                cwd.eq_ignore_ascii_case(&self.folder)
            });
            self.found.extend(ours.map(|s| text(&s["sessionId"])));
            match r["nextCursor"].as_str() {
                Some(c) if !all.is_empty() => p["cursor"] = json!(c),
                _ => return Err(Ok(std::mem::take(&mut self.found))),
            }
        }
        Ok(vec![self.ask("session/list", &p)])
    }
}

fn request(id: u64, method: &str, params: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

fn result(id: &Value, result: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

fn pick(option: Value) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option}})
}

fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

/// An error's words, with what stands behind "Internal error".
fn why(e: &Value) -> String {
    let more = e["data"].as_str().or(e["data"]["details"].as_str());
    match more.filter(|m| !m.trim().is_empty()) {
        Some(m) => format!("{}: {m}", text(&e["message"])),
        None => text(&e["message"]),
    }
}

/// It cannot go on.
fn closed(error: String) -> Vec<Event> {
    vec![Event::Closed { error: Some(error) }]
}

fn permission(c: &Call) -> AskKind {
    let mut detail = detail(&c.input);
    if let Some(s) = &c.says {
        detail.push(("Antigravity says".into(), shown(s)));
    }
    let (tool, title) = match c.tool.as_str() {
        "Bash" => ("a command".into(), "Run a command".into()),
        "Write" | "Edit" => ("file changes".into(), title(&c.tool, &c.input)),
        "Read" => ("a file".into(), title(&c.tool, &c.input)),
        t => (shown(t), title(t, &c.input)),
    };
    AskKind::Permission {
        tool,
        title,
        detail,
        // It offers a yes for once only.
        for_chat: Vec::new(),
    }
}

/// Its questions: `q1` with a choice each, and `q1_other` for words of the person's own. `None`: a form with more in it.
fn form(p: &Value) -> Option<(Vec<Question>, Vec<Field>)> {
    let all = p["requestedSchema"]["properties"].as_object();
    let all = all.filter(|a| p["mode"] == "form" && !a.is_empty())?;
    let own = |k: &str| {
        k.strip_suffix("_other")
            .is_some_and(|of| all.contains_key(of))
    };
    let mut names: Vec<&String> = all.keys().filter(|k| !own(k)).collect();
    // `q10` comes after `q9`.
    names.sort_by_key(|k| (k.len(), k.as_str()));
    let (mut questions, mut fields) = (Vec::new(), Vec::new());
    for name in names {
        let q = &all[name];
        let many = q["type"] == "array";
        let of = if many { &q["items"] } else { q };
        let options = of["oneOf"].as_array().or(of["anyOf"].as_array())?;
        let options: Vec<(String, String)> = options
            .iter()
            .map(|o| (text(&o["const"]), text(&o["title"])))
            .collect();
        questions.push(Question {
            text: text(&q["title"]),
            options: (options.iter())
                .map(|(_, label)| (label.clone(), String::new()))
                .collect(),
            many,
            secret: false,
        });
        fields.push(Field {
            name: name.clone(),
            options,
            many,
        });
    }
    Some((questions, fields))
}

impl Field {
    /// The form's field and value for the person's answer: labels it offered, or other words.
    fn answer(&self, a: &str) -> (String, Value) {
        let word = |label: &str| {
            let of = self.options.iter().find(|(_, l)| l == label);
            of.map(|(w, _)| w.clone())
        };
        let picked = word(a).map(|w| vec![w]).or_else(|| {
            let parts = a.split(", ").map(word);
            parts.collect::<Option<Vec<_>>>().filter(|_| self.many)
        });
        match picked {
            Some(p) if self.many => (self.name.clone(), json!(p)),
            Some(p) => (self.name.clone(), json!(p[0])),
            None => (format!("{}_other", self.name), json!(a)),
        }
    }
}

#[cfg(test)]
#[path = "agy_test.rs"]
mod tests;
