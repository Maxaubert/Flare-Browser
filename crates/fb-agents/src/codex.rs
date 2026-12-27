//! Codex without its terminal: `codex app-server`, JSON-RPC lines in and out.
//!
//! Recorded from codex-cli 0.180.0 on 2026-12-27. What is asked for, and when, follows T3 Code's `CodexAdapter.ts` (MIT):
//! a message into a turn that runs is a `turn/steer`, and only its own `userMessage` item says that it was taken. Other than
//! there, one process has one chat, and Codex's own settings decide what it may do.

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{Value, json};

use crate::claude::{cut, detail, shown, text, title};
use crate::event::{Ask, AskKind, End, Event, Question, Reply};
use crate::run::Talk;

/// The program's arguments.
pub const ARGS: [&str; 1] = ["app-server"];
const TITLE_MAX: usize = 90;

/// How to start a chat.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// `None` for the person's own default.
    pub model: Option<String>,
    /// The session to go on with.
    pub session: Option<String>,
    pub folder: String,
    pub instructions: String,
    /// Settings for this run only, by Codex's dotted names (`mcp_servers.x`: the person's other servers stay).
    pub config: Value,
    /// The app's name, as Codex's service hears it.
    pub client: String,
}

/// What one of our requests was for.
enum Asked {
    Hello,
    Account,
    Open,
    Turn,
    Steer(Message),
    Other,
}

#[derive(Debug, Clone)]
struct Message {
    /// Its place in the order they were said.
    n: u64,
    id: String,
    text: String,
}

/// A question that waits for the person.
struct Waiting {
    /// Its id as it came: a number or a text.
    id: Value,
    how: How,
}

enum How {
    /// Yes, yes for the chat (when offered), no.
    Pick(Value, Option<Value>, Value),
    /// The questions' ids.
    Answers(Vec<String>),
}

pub struct Codex {
    start: Start,
    model: Option<String>,
    requests: u64,
    asked: HashMap<u64, Asked>,
    /// The session, once it is up, and its turn.
    thread: Option<String>,
    turn: Option<String>,
    /// A turn was asked for and has no id yet.
    turning: bool,
    /// Messages Codex does not have yet, and those it has and did not say it took.
    said_so_far: u64,
    queue: VecDeque<Message>,
    given: Vec<Message>,
    /// This turn takes no more messages: what comes waits for its end.
    full: bool,
    stopping: bool,
    /// The stop dropped messages that the turn had not taken.
    dropped: bool,
    waiting: HashMap<String, Waiting>,
    /// The file changes under way: a question about one does not say what it changes.
    changes: HashMap<String, Value>,
    streamed: HashSet<String>,
    said: bool,
    gap: bool,
    out: Vec<String>,
}

impl Codex {
    pub fn new(start: Start) -> Self {
        Self {
            model: start.model.clone(),
            start,
            requests: 0,
            asked: HashMap::new(),
            thread: None,
            turn: None,
            turning: false,
            said_so_far: 0,
            queue: VecDeque::new(),
            given: Vec::new(),
            full: false,
            stopping: false,
            dropped: false,
            waiting: HashMap::new(),
            changes: HashMap::new(),
            streamed: HashSet::new(),
            said: false,
            gap: false,
            out: Vec::new(),
        }
    }

    fn request(&mut self, method: &str, params: &Value, what: Asked) {
        self.requests += 1;
        self.asked.insert(self.requests, what);
        let m = json!({"id": self.requests, "method": method, "params": params});
        self.out.push(m.to_string());
    }

    /// Sends what waits, as far as Codex can take it now.
    fn flush(&mut self) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        if self.turning || self.stopping || self.full {
            return;
        }
        while let Some(m) = self.queue.pop_front() {
            let input = json!([{"type": "text", "text": m.text, "text_elements": []}]);
            let mut p = json!({"threadId": thread, "clientUserMessageId": m.id, "input": input});
            self.given.push(m.clone());
            if let Some(turn) = &self.turn {
                p["expectedTurnId"] = json!(turn);
                self.request("turn/steer", &p, Asked::Steer(m));
                continue;
            }
            if let Some(model) = &self.model {
                p["model"] = json!(model);
            }
            self.turning = true;
            self.request("turn/start", &p, Asked::Turn);
            // The next ones go into this turn, once it has an id.
            return;
        }
    }

    /// Codex did not take these after all: they wait again, in the order they were said.
    fn again(&mut self, all: Vec<Message>) {
        self.queue.extend(all);
        self.queue.make_contiguous().sort_by_key(|m| m.n);
    }

    fn interrupt(&mut self) {
        if let (Some(thread), Some(turn)) = (&self.thread, &self.turn) {
            let p = json!({"threadId": thread, "turnId": turn});
            self.request("turn/interrupt", &p, Asked::Other);
        }
    }

    /// The turn has its id.
    fn turn_is(&mut self, id: String) {
        if id.is_empty() || self.turn.as_ref() == Some(&id) {
            return;
        }
        self.turning = false;
        self.turn = Some(id);
        if self.stopping {
            self.interrupt();
        }
        self.flush();
    }

    /// Codex's answer to a request of ours.
    fn answered(&mut self, id: u64, m: &Value) -> Vec<Event> {
        let Some(what) = self.asked.remove(&id) else {
            return Vec::new();
        };
        let error = m.get("error").map(|e| text(&e["message"]));
        let r = &m["result"];
        match (what, error) {
            (Asked::Hello | Asked::Open, Some(e)) => return closed(e),
            (Asked::Hello, None) => {
                self.out.push(json!({"method": "initialized"}).to_string());
                self.request("account/read", &json!({}), Asked::Account);
            }
            (Asked::Account, error) => {
                if error.is_none() && r["account"].is_null() && r["requiresOpenaiAuth"] == true {
                    return closed(
                        "Codex is not signed in. Sign in once in a terminal with: codex login"
                            .into(),
                    );
                }
                self.open();
            }
            (Asked::Open, None) => {
                let session = text(&r["thread"]["id"]);
                self.thread = Some(session.clone());
                let mut out = vec![Event::Ready {
                    session,
                    model: text(&r["model"]),
                }];
                self.dropped = false;
                if std::mem::take(&mut self.stopping) {
                    out.push(Event::TurnEnd(End::Stopped));
                }
                self.flush();
                return out;
            }
            (Asked::Turn, None) => self.turn_is(text(&r["turn"]["id"])),
            (Asked::Turn, Some(e)) => {
                self.turning = false;
                return self.over(End::Failed(e));
            }
            // The turn ended meanwhile, or takes none: the message goes first in the next one.
            (Asked::Steer(m), Some(_)) => {
                if let Some(at) = self.given.iter().position(|g| g.id == m.id) {
                    self.given.remove(at);
                    if self.stopping {
                        // The stop was for this one too.
                        self.dropped = true;
                    } else {
                        self.again(vec![m]);
                        self.full = self.turn.is_some();
                        self.flush();
                    }
                }
            }
            (Asked::Steer(_) | Asked::Other, _) => {}
        }
        Vec::new()
    }

    fn open(&mut self) {
        let mut p = json!({
            "cwd": self.start.folder,
            "developerInstructions": self.start.instructions,
            "config": self.start.config,
        });
        if let Some(m) = &self.model {
            p["model"] = json!(m);
        }
        let how = if let Some(s) = &self.start.session {
            p["threadId"] = json!(s);
            p["excludeTurns"] = json!(true);
            "thread/resume"
        } else {
            "thread/start"
        };
        self.request(how, &p, Asked::Open);
    }

    /// The turn ended.
    fn over(&mut self, end: End) -> Vec<Event> {
        self.turn = None;
        self.full = false;
        (self.said, self.gap) = (false, false);
        self.streamed.clear();
        self.changes.clear();
        let mut out: Vec<Event> = self
            .waiting
            .drain()
            .map(|(id, _)| Event::AskGone(id))
            .collect();
        let left = std::mem::take(&mut self.given);
        // What was handed over before a stop goes with it, however the turn ended.
        let stopped = std::mem::take(&mut self.stopping);
        let dropped = std::mem::take(&mut self.dropped) || (stopped && !left.is_empty());
        let end = if stopped && end != End::Done {
            End::Stopped
        } else {
            end
        };
        match end {
            // It dropped them, as Claude Code does.
            End::Stopped => {}
            End::Done if stopped => {}
            // It ended before it read them: they begin the next turn.
            End::Done => {
                // An answer to one of them that is still on its way says nothing new.
                for a in self.asked.values_mut() {
                    if matches!(a, Asked::Steer(_)) {
                        *a = Asked::Other;
                    }
                }
                self.again(left);
            }
            // It failed before it said that it took them: this is their answer.
            End::Failed(_) => out.extend(left.into_iter().map(|m| Event::Took(m.id))),
        }
        let late = end == End::Done && dropped;
        out.push(Event::TurnEnd(end));
        // It was done before the stop came; the messages that waited were stopped.
        out.extend(late.then_some(Event::TurnEnd(End::Stopped)));
        self.flush();
        out
    }

    fn heard(&mut self, method: &str, p: &Value) -> Vec<Event> {
        // An agent of its own has a thread of its own: what it says is that step's business.
        if p["threadId"].as_str() != self.thread.as_deref() {
            return Vec::new();
        }
        match method {
            "turn/started" => self.turn_is(text(&p["turn"]["id"])),
            "turn/completed" => {
                let turn = &p["turn"];
                if self.turn.is_some() && turn["id"].as_str() != self.turn.as_deref() {
                    return Vec::new();
                }
                return self.over(match turn["status"].as_str() {
                    Some("completed") => End::Done,
                    Some("interrupted") => End::Stopped,
                    _ => End::Failed(text(&turn["error"]["message"])),
                });
            }
            "item/started" => return self.began(&p["item"]),
            "item/completed" => return self.done(&p["item"]),
            "item/agentMessage/delta" => {
                self.streamed.insert(text(&p["itemId"]));
                return self.text(&p["delta"]);
            }
            "serverRequest/resolved" => {
                let id = ask_id(&p["requestId"]);
                if self.waiting.remove(&id).is_some() {
                    return vec![Event::AskGone(id)];
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn text(&mut self, t: &Value) -> Vec<Event> {
        let t = text(t);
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

    fn began(&mut self, i: &Value) -> Vec<Event> {
        match i["type"].as_str() {
            Some("userMessage") => {
                let id = text(&i["clientId"]);
                let Some(at) = self.given.iter().position(|m| m.id == id) else {
                    return Vec::new();
                };
                self.given.remove(at);
                return vec![Event::Took(id)];
            }
            Some("agentMessage") => self.gap = self.said,
            Some("fileChange") => {
                self.changes.insert(text(&i["id"]), i["changes"].clone());
            }
            _ => {}
        }
        let id = text(&i["id"]);
        step(i)
            .map(|title| Event::Step { id, title })
            .into_iter()
            .collect()
    }

    fn done(&mut self, i: &Value) -> Vec<Event> {
        let id = text(&i["id"]);
        if i["type"] == "agentMessage" {
            return if self.streamed.contains(&id) {
                Vec::new()
            } else {
                self.text(&i["text"])
            };
        }
        if step(i).is_none() {
            return Vec::new();
        }
        let ok = i["status"].as_str().is_none_or(|s| s == "completed");
        vec![Event::StepDone { id, ok }]
    }

    /// It asks for something, and waits.
    fn asks(&mut self, id: &Value, method: &str, p: &Value) -> Vec<Event> {
        let pick = |s: &str| json!({"decision": s});
        let (kind, how) = match method {
            "item/commandExecution/requestApproval" => (
                command(p),
                How::Pick(
                    pick("accept"),
                    Some(pick("acceptForSession")),
                    pick("decline"),
                ),
            ),
            "item/fileChange/requestApproval" => {
                let changes = self.changes.get(p["itemId"].as_str().unwrap_or_default());
                (
                    files(p, changes),
                    How::Pick(
                        pick("accept"),
                        Some(pick("acceptForSession")),
                        pick("decline"),
                    ),
                )
            }
            "item/permissions/requestApproval" => {
                let give = |scope: &str| json!({"permissions": p["permissions"], "scope": scope});
                let mut detail = detail(&p["permissions"]);
                detail.extend(rest(p, &["permissions"]));
                detail.extend(why(p));
                let kind = AskKind::Permission {
                    tool: "more access".into(),
                    title: "Get more access".into(),
                    detail,
                    for_chat: vec!["The same access".into()],
                };
                let no = json!({"permissions": {}, "scope": "turn"});
                (kind, How::Pick(give("turn"), Some(give("session")), no))
            }
            "mcpServer/elicitation/request" => match elicitation(p) {
                Some(x) => x,
                None => {
                    // A form or a page we do not show. A "no" may be kept as the person's; this is not.
                    self.reply_raw(id, &json!({"action": "cancel"}));
                    return Vec::new();
                }
            },
            "item/tool/requestUserInput" => {
                let q: Vec<&Value> = p["questions"].as_array().into_iter().flatten().collect();
                let ids = q.iter().map(|q| text(&q["id"])).collect();
                let q = q.into_iter().map(question).collect();
                (AskKind::Questions(q), How::Answers(ids))
            }
            _ => {
                // With no answer the turn would wait for ever.
                let e = json!({"code": -32601, "message": "not supported here"});
                self.out.push(json!({"id": id, "error": e}).to_string());
                return Vec::new();
            }
        };
        let key = ask_id(id);
        let waiting = Waiting {
            id: id.clone(),
            how,
        };
        self.waiting.insert(key.clone(), waiting);
        vec![Event::Ask(Ask { id: key, kind })]
    }

    fn reply_raw(&mut self, id: &Value, result: &Value) {
        self.out
            .push(json!({"id": id, "result": result}).to_string());
    }
}

impl Talk for Codex {
    fn hello(&mut self) {
        let p = json!({
            "clientInfo": {"name": self.start.client, "title": self.start.client, "version": env!("CARGO_PKG_VERSION")},
            // The words that nothing here reads stay away.
            "capabilities": {"experimentalApi": true, "optOutNotificationMethods": [
                "turn/diff/updated", "item/commandExecution/outputDelta", "item/reasoning/textDelta",
                "item/reasoning/summaryTextDelta",
            ]},
        });
        self.request("initialize", &p, Asked::Hello);
    }

    fn say(&mut self, id: &str, text: &str) {
        self.said_so_far += 1;
        self.queue.push_back(Message {
            n: self.said_so_far,
            id: id.to_string(),
            text: text.to_string(),
        });
        self.flush();
    }

    /// From the next turn on.
    fn model(&mut self, model: &str) {
        self.model = Some(model.to_string());
    }

    fn stop(&mut self) {
        let waits = !self.queue.is_empty();
        self.queue.clear();
        if self.turn.is_some() {
            (self.stopping, self.dropped) = (true, self.dropped || waits);
            self.interrupt();
        } else if self.turning || (waits && self.thread.is_none()) {
            // As soon as there is something to stop.
            (self.stopping, self.dropped) = (true, waits);
        }
    }

    fn reply(&mut self, id: &str, reply: &Reply) -> bool {
        let Some(w) = self.waiting.get(id) else {
            return false;
        };
        let result = match (&w.how, reply) {
            (How::Pick(yes, ..), Reply::Allow) => yes.clone(),
            (How::Pick(_, Some(yes), _), Reply::AllowForChat) => yes.clone(),
            (How::Pick(.., no), Reply::Deny) => no.clone(),
            (How::Answers(_), Reply::Deny) => json!({"answers": {}}),
            (How::Answers(ids), Reply::Answers(a)) if a.len() == ids.len() => {
                let all = ids.iter().zip(a);
                let all = all.map(|(id, a)| (id.clone(), json!({"answers": [a]})));
                json!({"answers": all.collect::<serde_json::Map<_, _>>()})
            }
            _ => return false,
        };
        let id_raw = w.id.clone();
        self.waiting.remove(id);
        self.reply_raw(&id_raw, &result);
        true
    }

    fn line(&mut self, line: &str) -> Vec<Event> {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match (m["method"].as_str(), m.get("id")) {
            (Some(method), Some(id)) => self.asks(id, method, &m["params"]),
            (Some(method), None) => self.heard(method, &m["params"]),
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

/// Deletes every session Codex has of one folder: its own small talk, with no chat in it. Pure.
pub struct Forget {
    folder: String,
    requests: u64,
    left: usize,
    pub deleted: usize,
}

impl Forget {
    pub fn new(folder: &str) -> Self {
        Self {
            folder: folder.to_string(),
            requests: 0,
            left: 0,
            deleted: 0,
        }
    }

    fn ask(&mut self, method: &str, params: &Value) -> String {
        self.requests += 1;
        json!({"id": self.requests, "method": method, "params": params}).to_string()
    }

    fn list(&mut self) -> String {
        let p = json!({"cwd": self.folder, "limit": 50});
        self.ask("thread/list", &p)
    }

    pub fn hello(&mut self) -> String {
        let p = json!({"clientInfo": {"name": "cleaner", "version": env!("CARGO_PKG_VERSION")}});
        self.ask("initialize", &p)
    }

    /// One line of Codex's: the lines to send, or how it ended.
    pub fn line(&mut self, line: &str) -> Result<Vec<String>, Result<(), String>> {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            return Ok(Vec::new());
        };
        let Some(id) = m["id"].as_u64().filter(|_| m["method"].is_null()) else {
            return Ok(Vec::new());
        };
        if let Some(e) = m.get("error") {
            return Err(Err(text(&e["message"])));
        }
        if id == 1 {
            let hello = json!({"method": "initialized"}).to_string();
            return Ok(vec![hello, self.list()]);
        }
        if let Some(all) = m["result"]["data"].as_array() {
            // Only this very folder's, whatever the list holds.
            let ours = all.iter().filter(|t| t["cwd"] == *self.folder);
            let ids: Vec<Value> = ours.map(|t| json!({"threadId": t["id"]})).collect();
            if ids.is_empty() {
                return Err(if all.is_empty() {
                    Ok(())
                } else {
                    Err("its list has other folders' sessions only".into())
                });
            }
            self.left = ids.len();
            let out = ids.iter().map(|p| self.ask("thread/delete", p));
            return Ok(out.collect());
        }
        self.left -= self.left.min(1);
        self.deleted += 1;
        // More of them, or none: the list says it.
        Ok(if self.left == 0 {
            vec![self.list()]
        } else {
            Vec::new()
        })
    }
}

/// It cannot go on.
fn closed(error: String) -> Vec<Event> {
    vec![Event::Closed { error: Some(error) }]
}

/// Our name for a request of Codex's (a number or a text).
fn ask_id(id: &Value) -> String {
    format!("codex-{id}")
}

/// Its own words about why it asks: never in the title.
fn why(p: &Value) -> Option<(String, String)> {
    let r = p["reason"].as_str().filter(|r| !r.trim().is_empty())?;
    Some(("Codex says".to_string(), shown(r)))
}

/// What `p` holds besides [`KNOWN`] and what stands there already (`shown`): more rights, or what a newer Codex asks for. A yes covers it, so it is shown.
fn rest(p: &Value, shown: &[&str]) -> Vec<(String, String)> {
    let all = p.as_object().into_iter().flatten();
    let more = all.filter(|(k, v)| {
        !v.is_null() && !KNOWN.contains(&k.as_str()) && !shown.contains(&k.as_str())
    });
    detail(&more.map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// Ids, and what only another answer than ours would use (an offer to change the person's own rules).
const KNOWN: [&str; 10] = [
    "threadId",
    "turnId",
    "itemId",
    "approvalId",
    "startedAtMs",
    "environmentId",
    "availableDecisions",
    "proposedExecpolicyAmendment",
    "proposedNetworkPolicyAmendments",
    // `why` shows it.
    "reason",
];

fn command(p: &Value) -> AskKind {
    let mut detail = Vec::new();
    let mut put = |k: &str, v: &Value| {
        if let Some(v) = v.as_str().filter(|v| !v.is_empty()) {
            detail.push((k.to_string(), shown(v)));
        }
    };
    let net = &p["networkApprovalContext"];
    put("host", &net["host"]);
    put("protocol", &net["protocol"]);
    put("command", &p["command"]);
    put("folder", &p["cwd"]);
    let kind = p["kind"].as_str().unwrap_or("command");
    if kind != "command" || detail.is_empty() {
        detail.push(("kind".into(), shown(kind)));
    }
    // The parts of a command are the command itself, which stands there whole.
    let own = [
        "networkApprovalContext",
        "command",
        "commandActions",
        "cwd",
        "kind",
    ];
    detail.extend(rest(p, &own));
    detail.extend(why(p));
    let host = net["host"].as_str();
    AskKind::Permission {
        tool: if host.is_some() {
            "the network"
        } else {
            "a command"
        }
        .into(),
        title: if host.is_some() {
            "Connect to a server"
        } else {
            "Run a command"
        }
        .into(),
        detail,
        for_chat: vec![match host {
            Some(h) => format!("Connections to {}", shown(h)),
            None if p["additionalPermissions"].is_null() => "This same command, again".into(),
            None => "This same command, again, with the rights shown here".into(),
        }],
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// "Write notes.txt", "Change 3 files".
fn change(changes: &Value) -> String {
    match changes.as_array().map(Vec::as_slice) {
        Some([one]) => {
            let what = match one["kind"]["type"].as_str() {
                Some("add") => "Write",
                Some("delete") => "Delete",
                _ => "Edit",
            };
            let path = text(&one["path"]);
            cut(&format!("{what} {}", name_of(&path)), TITLE_MAX)
        }
        Some(all) if !all.is_empty() => format!("Change {} files", all.len()),
        _ => "Change files".into(),
    }
}

fn files(p: &Value, changes: Option<&Value>) -> AskKind {
    let none = Value::Null;
    let changes = changes.unwrap_or(&none);
    let mut detail = Vec::new();
    for c in changes.as_array().into_iter().flatten() {
        let what = c["kind"]["type"].as_str().unwrap_or("change");
        detail.push((shown(what), shown(&text(&c["path"]))));
        if let Some(to) = c["kind"]["move_path"].as_str() {
            detail.push(("to".into(), shown(to)));
        }
        detail.push(("content".into(), shown(&text(&c["diff"]))));
    }
    if detail.is_empty() {
        detail.push(("files".into(), "Codex did not say which".into()));
    }
    let mut for_chat = vec!["More changes to the same files".to_string()];
    if let Some(root) = p["grantRoot"].as_str() {
        detail.push(("all of the folder".into(), shown(root)));
        for_chat = vec![format!("Every change in {}", shown(root))];
    }
    detail.extend(rest(p, &["grantRoot"]));
    detail.extend(why(p));
    AskKind::Permission {
        tool: "file changes".into(),
        title: change(changes),
        detail,
        for_chat,
    }
}

/// A server's question. A tool of its own that wants to run is a permission; one with a form to fill in is not shown.
fn elicitation(p: &Value) -> Option<(AskKind, How)> {
    let fields = p["requestedSchema"]["properties"].as_object();
    if p["mode"] != "form" || fields.is_some_and(|f| !f.is_empty()) {
        return None;
    }
    let (meta, server) = (&p["_meta"], text(&p["serverName"]));
    let yes = json!({"action": "accept", "content": {}});
    let no = json!({"action": "decline"});
    if meta["codex_approval_kind"] != "mcp_tool_call" {
        let kind = AskKind::Permission {
            tool: shown(&server),
            title: "Answer a server".into(),
            detail: vec![("it asks".into(), shown(&text(&p["message"])))],
            for_chat: Vec::new(),
        };
        return Some((kind, How::Pick(yes, None, no)));
    }
    let tool = format!("mcp__{server}__{}", text(&meta["tool_name"]));
    let persist = &meta["persist"];
    let session = persist == "session"
        || persist
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x == "session"));
    let mut always = yes.clone();
    always["_meta"] = json!({"persist": "session"});
    let args = &meta["tool_params"];
    let kind = AskKind::Permission {
        title: title(&tool, args),
        detail: detail(args),
        for_chat: session
            .then(|| format!("Every use of {}", shown(&tool)))
            .into_iter()
            .collect(),
        tool: shown(&tool),
    };
    Some((kind, How::Pick(yes, session.then_some(always), no)))
}

fn question(q: &Value) -> Question {
    let options = q["options"].as_array().into_iter().flatten();
    Question {
        text: text(&q["question"]),
        options: options
            .map(|o| (text(&o["label"]), text(&o["description"])))
            .collect(),
        many: false,
    }
}

/// An item that is a step, in a few words.
fn step(i: &Value) -> Option<String> {
    Some(match i["type"].as_str()? {
        "commandExecution" => {
            // Without the shell round it, when Codex could read it.
            let own = match i["commandActions"].as_array().map(Vec::as_slice) {
                Some([one]) => one["command"].as_str(),
                _ => None,
            };
            let c = own.map_or_else(|| text(&i["command"]), String::from);
            title("Bash", &json!({"command": c}))
        }
        "fileChange" => change(&i["changes"]),
        "mcpToolCall" => {
            let tool = format!("mcp__{}__{}", text(&i["server"]), text(&i["tool"]));
            title(&tool, &i["arguments"])
        }
        "dynamicToolCall" => title(&text(&i["tool"]), &i["arguments"]),
        "webSearch" => title("WebSearch", i),
        "imageView" => title("Read", &json!({"file_path": i["path"]})),
        "imageGeneration" => "Make a picture".into(),
        "collabAgentToolCall" => "Work with an agent of its own".into(),
        "contextCompaction" => "Shorten what it remembers".into(),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "codex_test.rs"]
mod tests;
