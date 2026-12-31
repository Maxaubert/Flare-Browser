//! The chats on the disk (docs/chat-plan.md, step 3). One file a chat, `<profile>\chat-log\<id>.jsonl`: its first line
//! says what the list needs, then one line a message. It is not in the chat's folder (`<profile>\chats\<id>`), where the AI
//! tool works and may change every file.
//!
//! A chat that goes leaves `<id>.gone` until the tool's own copy went too, so a quit in between only puts it off.
//! Two threads of their own do the work: one for the files, one for the slow rest of a chat that goes.

use std::cell::OnceCell;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use fb_agents::End;
use fb_agents::chat::{Attached, Item, Step};
use fb_guard::read_capped;
use fb_win::atomic::write_atomic;
use serde_json::{Value, json};

use crate::chat_files::{is_ours, preview_of};
use crate::quick_agent::{Agent, Pick};

/// A chat goes this long after its last message.
pub const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);
pub const TITLE_MAX: usize = 80;
/// The first line, and the whole file, as they are read; a chat over `SAVE_MAX` loses its oldest messages.
const HEAD_MAX: u64 = 64 * 1024;
const FILE_MAX: u64 = 32 * 1024 * 1024;
const SAVE_MAX: usize = 8 * 1024 * 1024;
/// Another program (a virus scanner, a backup) may hold a file for a moment.
const TRIES: u32 = 5;
const TRY_AGAIN: Duration = Duration::from_millis(200);
/// The tool's own delete command is given this long.
const PURGE_MAX: Duration = Duration::from_secs(60);

/// What the list knows of a chat without its messages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    pub title: String,
    /// Its last message (ms since 1970).
    pub used: i64,
    /// The tool and model the next message is for.
    pub pick: Pick,
    /// The session, the tool it is with, and that the tool has it.
    pub session: String,
    pub of: Option<Agent>,
    pub begun: bool,
    /// A command went to the session before the copy of the chat could: it still knows nothing of it.
    pub owed: bool,
    /// The tools that ran in its folder, so that each deletes its own copy. `None`: not known.
    pub tools: Option<Vec<Agent>>,
}

impl Head {
    /// `agent` ran in the chat's folder, so it may keep something of it.
    pub fn ran(&mut self, agent: Agent) {
        if let Some(all) = &mut self.tools
            && !all.contains(&agent)
        {
            all.push(agent);
        }
    }
}

/// The form of our ids. Nothing else ever becomes a path or an argument.
pub fn is_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(n, b)| match n {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

fn logs(profile: &Path) -> PathBuf {
    profile.join("chat-log")
}

/// The folder the tool works in for chat `id`.
pub fn folder(profile: &Path, id: &str) -> Option<PathBuf> {
    is_id(id).then(|| profile.join("chats").join(id))
}

/// What the app keeps for chat `id` beside its messages: small pictures. The tool does not work there.
pub fn own(profile: &Path, id: &str) -> Option<PathBuf> {
    is_id(id).then(|| logs(profile).join(format!("{id}.d")))
}

fn line(i: &Item) -> Value {
    match i {
        Item::Mine { text, files, .. } if files.is_empty() => json!({"me": text}),
        Item::Mine { text, files, .. } => {
            let files = files.iter().map(|f| json!([f.name, f.file, f.picture]));
            json!({"me": text, "files": files.collect::<Vec<_>>()})
        }
        Item::Asked(all) => json!({"asked": all}),
        Item::Note(text) => json!({"note": text}),
        Item::Answer { text, steps, end } => {
            let steps: Vec<Value> = steps.iter().map(|s| json!([s.title, s.ok])).collect();
            let end = match end {
                None => Value::Null,
                Some(End::Done) => json!("done"),
                Some(End::Stopped) => json!("stopped"),
                Some(End::Failed(e)) => json!({"failed": e}),
            };
            json!({"ai": text, "steps": steps, "end": end})
        }
    }
}

fn item(v: &Value) -> Option<Item> {
    if let Some(t) = v["me"].as_str() {
        let files = v["files"].as_array().into_iter().flatten();
        let files = files.filter_map(|f| {
            Some(Attached {
                name: crate::helper::clean_text(f[0].as_str()?, 200),
                file: f[1].as_str().filter(|f| is_ours(f))?.to_string(),
                picture: f[2] == true,
                preview: "".into(),
            })
        });
        return Some(Item::Mine {
            id: String::new(),
            text: t.to_string(),
            files: files.collect(),
        });
    }
    if v["asked"].is_array() {
        return serde_json::from_value(v["asked"].clone())
            .ok()
            .map(Item::Asked);
    }
    if let Some(t) = v["note"].as_str() {
        return Some(Item::Note(t.to_string()));
    }
    let steps = v["steps"].as_array().into_iter().flatten();
    let steps = steps.filter_map(|s| {
        Some(Step {
            id: String::new(),
            title: s[0].as_str()?.to_string(),
            // One that ran when the app ended did not end well.
            ok: Some(s[1] == true),
        })
    });
    Some(Item::Answer {
        text: v["ai"].as_str()?.to_string(),
        steps: steps.collect(),
        end: Some(match (v["end"].as_str(), v["end"]["failed"].as_str()) {
            (Some("done"), _) => End::Done,
            (_, Some(e)) => End::Failed(e.to_string()),
            _ => End::Stopped,
        }),
    })
}

/// The whole file of a chat.
pub fn text(h: &Head, items: &[Item]) -> String {
    let head = json!({
        "v": 1, "title": h.title, "used": h.used, "agent": h.pick.agent.word(), "model": h.pick.model,
        "session": h.session, "of": h.of.map(Agent::word), "begun": h.begun, "owed": h.owed,
        "tools": h.tools.as_ref().map(|t| t.iter().map(|a| a.word()).collect::<Vec<_>>()),
    });
    let lines: Vec<String> = items.iter().map(|i| line(i).to_string()).collect();
    let mut left = SAVE_MAX;
    let fits = lines.iter().rev().take_while(|l| {
        let ok = l.len() < left;
        left = left.saturating_sub(l.len() + 1);
        ok
    });
    let from = lines.len() - fits.count();
    let mut out = format!("{head}\n");
    for l in &lines[from..] {
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Removes `file`; one that is not there is as good.
fn remove(file: &Path) -> Result<(), String> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn head(line: &str) -> Option<Head> {
    let v: Value = serde_json::from_str(line).ok()?;
    let s = |k: &str| v[k].as_str().unwrap_or_default();
    let session = Some(s("session")).filter(|s| is_id(s)).unwrap_or_default();
    let agent = |v: &Value| v.as_str().and_then(Agent::from_word);
    // Before 2026-12-27 a chat had Claude only, and did not say so.
    let first = v["agent"].is_null();
    let tools = v["tools"].as_array();
    let tools = tools.map(|all| all.iter().filter_map(agent).collect());
    (v["v"] == 1).then(|| Head {
        title: crate::helper::clean_text(s("title"), TITLE_MAX),
        // As it is, also when it is still to come: the clock may be the one that is wrong now.
        used: v["used"].as_i64().unwrap_or(0).max(0),
        pick: Pick {
            agent: agent(&v["agent"]).unwrap_or_default(),
            model: s("model").chars().take(100).collect(),
        },
        session: session.to_string(),
        of: agent(&v["of"]).or((first && !session.is_empty()).then_some(Agent::Claude)),
        begun: v["begun"] == true && !session.is_empty(),
        owed: v["owed"] == true,
        tools: tools.or_else(|| first.then(|| vec![Agent::Claude])),
    })
}

/// The messages of a chat's file. An answer that was under way is a stopped one; a line that is damaged is left out.
pub fn read(profile: &Path, id: &str) -> Result<Vec<Item>, String> {
    let file = logs(profile).join(format!("{id}.jsonl"));
    let once = || {
        let f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
        read_capped(f, FILE_MAX).map_err(|e| e.to_string())
    };
    let mut all = once();
    for _ in 1..TRIES {
        if all.is_ok() {
            break;
        }
        std::thread::sleep(TRY_AGAIN); // sync-ok: the files' own thread
        all = once();
    }
    let all = all?;
    let all = String::from_utf8_lossy(&all);
    let lines = all.lines().skip(1);
    let mut items: Vec<Item> = lines
        .filter_map(|l| item(&serde_json::from_str(l).ok()?))
        .collect();
    if let Some(dir) = own(profile, id) {
        for i in &mut items {
            if let Item::Mine { files, .. } = i {
                for f in files {
                    f.preview = preview_of(&dir, &f.file);
                }
            }
        }
    }
    Ok(items)
}

/// What is there: the chats, and the ids of those that are not wholly gone yet.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub chats: Vec<(String, Head)>,
    pub gone: Vec<String>,
}

fn names(dir: &Path) -> Vec<(String, SystemTime)> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.filter_map(|e| {
        let at = e.metadata().and_then(|m| m.modified()).ok()?;
        Some((e.file_name().into_string().ok()?, at))
    })
    .collect()
}

pub fn find(profile: &Path, now: i64) -> Found {
    let (dir, mut out) = (logs(profile), Found::default());
    for (name, at) in names(&dir) {
        let Some((id, kind)) = name.split_once('.').filter(|(id, _)| is_id(id)) else {
            continue;
        };
        if kind == "gone" {
            out.gone.push(id.to_string());
        } else if kind == "jsonl.tmp" {
            // A write that was cut. None is under way: the writes run on this thread too.
            let _ = remove(&dir.join(&name));
        } else if kind == "jsonl" {
            let first = std::fs::File::open(dir.join(&name)).ok().and_then(|f| {
                let mut l = Vec::new();
                BufReader::new(f.take(HEAD_MAX))
                    .read_until(b'\n', &mut l)
                    .ok()?;
                String::from_utf8(l).ok()
            });
            // One that cannot be read is listed too, or it would stay for ever.
            let h = first.and_then(|l| head(&l)).unwrap_or_else(|| Head {
                title: "A chat that cannot be read".into(),
                used: at
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |d| (d.as_millis() as i64).min(now)),
                ..Head::default()
            });
            out.chats.push((id.to_string(), h));
        }
    }
    // A closed chat whose file came back (a crash between the two steps) is a closed one.
    let gone = &out.gone;
    out.chats.retain(|(id, _)| !gone.contains(id));
    // Folders of chats with no file: the first version of the chat kept none.
    for (id, at) in names(&profile.join("chats")) {
        let known = out.gone.contains(&id) || out.chats.iter().any(|(c, _)| *c == id);
        if is_id(&id) && !known && at.elapsed().is_ok_and(|t| t > KEEP) && mark(profile, &id, None)
        {
            out.gone.push(id);
        }
    }
    out
}

/// The chat is gone for the person; what is left of it is owed, by `tools` among others.
fn mark(profile: &Path, id: &str, tools: Option<&[Agent]>) -> bool {
    if !is_id(id) {
        return false;
    }
    let dir = logs(profile);
    let owes = tools.map(|t| t.iter().map(|a| a.word()).collect::<Vec<_>>());
    let owes = owes.map(|t| format!("tools {}", t.join(" ")));
    let ok = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(format!("{id}.gone")), owes.unwrap_or_default()));
    if let Err(e) = &ok {
        log::warn!("a chat that goes was not marked: {e}");
    }
    let _ = remove(&dir.join(format!("{id}.jsonl")));
    ok.is_ok()
}

/// The tools whose copy is owed, by the chat's mark; `None`: it does not say.
fn owes(profile: &Path, id: &str) -> Option<Vec<Agent>> {
    let f = std::fs::File::open(logs(profile).join(format!("{id}.gone"))).ok()?;
    let text = String::from_utf8(read_capped(f, 1024).ok()?).ok()?;
    let words = text.strip_prefix("tools ")?.split_whitespace();
    Some(words.filter_map(Agent::from_word).collect())
}

/// The tools' own copies of a chat go.
fn tools_forget(
    profile: &Path,
    id: &str,
    find: impl Fn(Agent) -> Result<Tool, String>,
) -> Result<(), String> {
    let dir = folder(profile, id).ok_or("not a chat's id")?;
    let codex = |t| crate::chat_tools::forget_codex(profile, &dir, t);
    let agy = |t| crate::chat_tools::forget_agy(profile, &dir, t);
    let Some(all) = owes(profile, id) else {
        // It had Claude, and maybe the others, if they are here.
        let done = [
            find(Agent::Claude).and_then(|t| purge(profile, id, &t)),
            find(Agent::Codex).map_or(Ok(()), codex),
            find(Agent::Agy).map_or(Ok(()), agy),
        ];
        return done.into_iter().collect();
    };
    // Each is tried, whatever the others say.
    let done = all.iter().map(|a| match a {
        Agent::Claude => find(*a).and_then(|t| purge(profile, id, &t)),
        Agent::Codex => find(*a).and_then(codex),
        Agent::Agy => find(*a).and_then(agy),
    });
    done.collect::<Vec<_>>().into_iter().collect()
}

/// How the tool's own copy of a chat is deleted.
pub struct Tool {
    pub program: PathBuf,
    pub env: Vec<(String, String)>,
}

/// `claude purge` takes a folder AND every folder in it: it is only ever given the exact folder of one chat.
fn purge(profile: &Path, id: &str, tool: &Tool) -> Result<(), String> {
    let of = folder(profile, id).ok_or("not a chat's id")?;
    let args = ["purge".into(), "--yes".into(), of.into_os_string()];
    match run_once(profile, tool, &args)? {
        // It never ran there, or the folder went on an earlier try.
        Err((_, said)) if said.contains("No Claude Code project data") => Ok(()),
        Err((done, _)) => Err(format!("it ended with {done}")),
        Ok(()) => Ok(()),
    }
}

/// Runs the tool with `args` until it ends; how, and what it said, when that was not well. The outer error: it did not
/// run, or not to its end.
pub fn run_once(
    folder: &Path,
    tool: &Tool,
    args: &[OsString],
) -> Result<Result<(), (ExitStatus, String)>, String> {
    let mut c = Command::new(&tool.program);
    c.args(args).current_dir(folder);
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c.env_clear();
    c.envs(tool.env.iter().map(|(k, v)| (k, v)));
    // As `fb_agents::run` does: what the tool calls by a bare name is on the PATH, not in the current folder.
    c.env("NoDefaultCurrentDirectoryInExePath", "1");
    // CREATE_NO_WINDOW
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if t0.elapsed() < PURGE_MAX => {
                std::thread::sleep(Duration::from_millis(100)); // sync-ok: the cleaner's own thread
            }
            r => {
                let _ = child.kill();
                return Err(format!("no end after {:?} ({r:?})", t0.elapsed()));
            }
        }
    };
    if done.success() {
        return Ok(Ok(()));
    }
    let said = child.stderr.take().map(|e| read_capped(e, 64 * 1024));
    let said = said.and_then(Result::ok).unwrap_or_default();
    Ok(Err((done, String::from_utf8_lossy(&said).into_owned())))
}

/// The rest of a chat goes: the tool's copy, its folder, our file if it is still there, and then the mark. What fails stays
/// owed.
pub fn clean(
    profile: &Path,
    id: &str,
    find: impl Fn(Agent) -> Result<Tool, String>,
) -> Result<(), String> {
    let dir = folder(profile, id).ok_or("not a chat's id")?;
    let tools = tools_forget(profile, id, find);
    // What the tool had started may still hold a file for a moment.
    let mut left = Ok(());
    for _ in 0..10 {
        left = match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
        if left.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300)); // sync-ok: the cleaner's own thread
    }
    tools.map_err(|e| format!("the tool's copy: {e}"))?;
    left.map_err(|e| format!("its folder: {e}"))?;
    match own(profile, id).map(std::fs::remove_dir_all) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("its pictures: {e}"));
        }
        _ => {}
    }
    // Without its mark a file that is left would be a chat again.
    for kind in ["jsonl", "jsonl.tmp", "gone"] {
        let file = logs(profile).join(format!("{id}.{kind}"));
        remove(&file).map_err(|e| format!("its {kind} file: {e}"))?;
    }
    Ok(())
}

fn write(profile: &Path, id: &str, text: &str) -> std::io::Result<()> {
    let dir = logs(profile);
    let file = dir.join(format!("{id}.jsonl"));
    let once = || std::fs::create_dir_all(&dir).and_then(|()| write_atomic(&file, text));
    let mut r = once();
    for _ in 1..TRIES {
        if r.is_ok() {
            break;
        }
        std::thread::sleep(TRY_AGAIN); // sync-ok: the files' own thread
        r = once();
    }
    r
}

type Job = Box<dyn FnOnce() + Send>;

/// The two threads, each made at its first job.
pub struct Store {
    profile: PathBuf,
    files: OnceCell<Option<Sender<Job>>>,
    cleaner: OnceCell<Option<Sender<Job>>>,
}

fn run(q: &OnceCell<Option<Sender<Job>>>, name: &str, job: Job) {
    let tx = q.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let t = std::thread::Builder::new().name(name.to_string());
        t.spawn(move || rx.into_iter().for_each(|j| j()))
            .map_err(|e| log::warn!("the chats' files have no thread: {e}"))
            .ok()
            .map(|_| tx)
    });
    if let Some(tx) = tx {
        let _ = tx.send(job);
    }
}

impl Store {
    pub fn new(profile: &Path) -> Self {
        Self {
            profile: profile.to_path_buf(),
            files: OnceCell::new(),
            cleaner: OnceCell::new(),
        }
    }

    /// `job` runs after every file job asked for so far.
    pub fn then(&self, job: impl FnOnce(&Path) + Send + 'static) {
        let p = self.profile.clone();
        run(&self.files, "chat-files", Box::new(move || job(&p)));
    }

    pub fn clean_with(&self, job: impl FnOnce(&Path) + Send + 'static) {
        let p = self.profile.clone();
        run(&self.cleaner, "chat-clean", Box::new(move || job(&p)));
    }

    /// Writes a chat's file. `failed` hears it when that did not work, on the files' thread.
    pub fn save(&self, id: &str, text: String, failed: impl FnOnce(String) + Send + 'static) {
        let id = id.to_string();
        self.then(move |p| {
            if let Err(e) = write(p, &id, &text) {
                log::warn!("a chat was not saved: {e}");
                failed(id);
            }
        });
    }

    /// The person's side of a chat goes now. `tools`: those that ran in it.
    pub fn forget(&self, id: &str, tools: Option<Vec<Agent>>) {
        let id = id.to_string();
        self.then(move |p| {
            mark(p, &id, tools.as_deref());
        });
    }

    /// Waits for the files asked for so far, at most `max` (the quit).
    pub fn flush_within(&self, max: Duration) -> bool {
        if self.files.get().is_none() {
            return true;
        }
        let (tx, rx) = channel::<()>();
        self.then(move |_| {
            let _ = tx.send(());
        });
        rx.recv_timeout(max).is_ok() // sync-ok: the quit, bounded by `max`
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0ec9abf9-b527-469a-af8b-83ab95043e43";
    const B: &str = "1ec9abf9-b527-469a-af8b-83ab95043e43";

    fn mine(t: &str) -> Item {
        Item::Mine {
            id: String::new(),
            text: t.into(),
            files: Vec::new(),
        }
    }

    fn save(p: &Path, id: &str, text: &str) {
        std::fs::create_dir_all(logs(p)).unwrap();
        std::fs::write(logs(p).join(format!("{id}.jsonl")), text).unwrap();
    }

    #[test]
    fn a_tools_own_cleaning_finds_its_helper_on_the_path_not_in_the_folder() {
        let (tools, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let write = |dir: &Path, name: &str, text: &str| {
            std::fs::write(dir.join(name), format!("@{text}\r\n")).unwrap();
        };
        write(tools.path(), "tool.cmd", "call fb-test-helper");
        write(tools.path(), "fb-test-helper.cmd", "exit 0");
        write(folder.path(), "fb-test-helper.cmd", "exit 7");
        let root = std::env::var("SystemRoot").unwrap();
        let path = format!("{};{root}\\System32", tools.path().display());
        let tool = Tool {
            program: tools.path().join("tool.cmd"),
            env: vec![("SystemRoot".into(), root), ("PATH".into(), path)],
        };
        assert_eq!(run_once(folder.path(), &tool, &[]), Ok(Ok(())));
    }

    #[test]
    fn a_chat_comes_back_as_it_was_and_a_cut_answer_is_a_stopped_one() {
        let d = tempfile::tempdir().unwrap();
        let h = Head {
            title: "Chargers".into(),
            used: 5,
            pick: Pick {
                agent: Agent::Codex,
                model: "gpt-6-luna".into(),
            },
            session: B.into(),
            of: Some(Agent::Claude),
            begun: true,
            owed: true,
            tools: Some(vec![Agent::Claude, Agent::Codex]),
        };
        let answer = |end| Item::Answer {
            text: "One\ntwo".into(),
            steps: vec![Step {
                id: String::new(),
                title: "Read the page".into(),
                ok: Some(true),
            }],
            end,
        };
        let failed = End::Failed("why".into());
        let items = [
            mine("Hi \u{1f600}\n\"x\""),
            answer(Some(End::Done)),
            Item::Note("Codex goes on from here".into()),
            answer(Some(failed)),
            Item::Mine {
                id: String::new(),
                text: String::new(),
                files: vec![Attached {
                    name: "a.pdf".into(),
                    file: "files/1-a.pdf".into(),
                    ..Attached::default()
                }],
            },
        ];
        save(d.path(), A, &text(&h, &items));
        assert_eq!(read(d.path(), A).unwrap(), items);
        assert_eq!(find(d.path(), 9).chats, [(A.to_string(), h.clone())]);
        // A clock that is behind must not make it older than it is.
        assert_eq!(find(d.path(), 3).chats[0].1.used, 5);
        assert_eq!(read(d.path(), B).ok(), None);
        save(d.path(), A, &text(&h, &[answer(None)]));
        assert_eq!(read(d.path(), A).unwrap(), [answer(Some(End::Stopped))]);
    }

    #[test]
    fn a_damaged_file_is_listed_and_brings_nothing_into_the_arguments() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(logs(d.path())).unwrap();
        let bytes = b"\0\nnot json\n{\"me\":\"\xff\"\n{\"me\":\"still here\"}\n";
        std::fs::write(logs(d.path()).join(format!("{A}.jsonl")), bytes).unwrap();
        save(
            d.path(),
            B,
            r#"{"v":1,"title":"x","used":1,"session":"--dangerous","begun":true}"#,
        );
        std::fs::write(logs(d.path()).join("..jsonl"), "").unwrap();
        let mut f = find(d.path(), 9);
        f.chats.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!((f.chats.len(), f.chats[0].1.used), (2, 9));
        assert_eq!(
            (f.chats[1].1.session.as_str(), f.chats[1].1.begun),
            ("", false)
        );
        assert_eq!(read(d.path(), A).unwrap(), [mine("still here")]);
    }

    #[test]
    fn a_very_long_chat_loses_its_oldest_messages() {
        let big = "x".repeat(SAVE_MAX / 3);
        let items = [
            mine("first"),
            mine(&big),
            mine(&big),
            mine(&big),
            mine("last"),
        ];
        let t = text(&Head::default(), &items);
        assert!(t.len() < SAVE_MAX + 1000 && !t.contains("first") && t.contains("last"));
    }

    /// The tool's delete command takes all below the folder it is given: only the exact folder of a chat may reach it.
    #[test]
    fn only_a_chats_own_folder_is_ever_deleted() {
        let d = tempfile::tempdir().unwrap();
        for bad in [
            "",
            ".",
            "..",
            "chats",
            "../chats",
            &A[..35],
            &A.to_uppercase(),
            &format!("{A}\\.."),
        ] {
            assert_eq!(folder(d.path(), bad), None, "{bad}");
            assert!(!mark(d.path(), bad, None), "{bad}");
            assert!(clean(d.path(), bad, |_| Err("no".into())).is_err(), "{bad}");
        }
        assert_eq!(folder(d.path(), A), Some(d.path().join("chats").join(A)));
    }

    #[test]
    fn what_cannot_go_yet_stays_owed() {
        let d = tempfile::tempdir().unwrap();
        let dir = folder(d.path(), A).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        save(d.path(), A, &text(&Head::default(), &[mine("x")]));
        assert!(mark(d.path(), A, None));
        let owed = |p| find(p, 9);
        assert_eq!(
            (owed(d.path()).chats.len(), owed(d.path()).gone),
            (0, vec![A.to_string()])
        );
        // Something held its file, and a write had been cut.
        save(d.path(), A, "left");
        std::fs::write(logs(d.path()).join(format!("{A}.jsonl.tmp")), "cut").unwrap();
        // No tool: our folder goes, the tool's copy is still owed.
        assert!(clean(d.path(), A, |_| Err("no tool".into())).is_err());
        assert!(!dir.exists() && owed(d.path()).gone == [A]);
        let tool = |name: &str, body: &str| {
            let f = d.path().join(name);
            std::fs::write(&f, body).unwrap();
            // It is Claude's; the others are not on this PC.
            move |a| match a {
                Agent::Claude => Ok(Tool {
                    program: f.clone(),
                    env: std::env::vars().collect(),
                }),
                _ => Err("not here".into()),
            }
        };
        assert!(clean(d.path(), A, tool("bad.cmd", "@exit 3\r\n")).is_err());
        assert_eq!(owed(d.path()).gone, [A]);
        let args = d.path().join("args.txt");
        let good = format!("@echo %* > \"{}\"\r\n", args.display());
        clean(d.path(), A, tool("good.cmd", &good)).unwrap();
        assert_eq!(owed(d.path()), Found::default());
        assert_eq!(names(&logs(d.path())).len(), 0, "nothing of it is left");
        let said = std::fs::read_to_string(args).unwrap().replace('"', "");
        assert_eq!(said.trim(), format!("purge --yes {}", dir.display()));
    }

    #[test]
    fn each_tool_that_ran_in_it_owes_its_copy() {
        let d = tempfile::tempdir().unwrap();
        let asked = |tools: Option<&[Agent]>| {
            assert!(mark(d.path(), A, tools));
            let all = std::cell::RefCell::new(Vec::new());
            let r = clean(d.path(), A, |a| {
                all.borrow_mut().push(a);
                Err("no tool".into())
            });
            (all.into_inner(), r.is_ok())
        };
        use Agent::{Agy, Claude, Codex};
        assert_eq!(asked(Some(&[Claude, Codex])), (vec![Claude, Codex], false));
        assert_eq!(asked(Some(&[Codex])), (vec![Codex], false));
        // None ran: nothing is owed, whatever is on this PC.
        assert_eq!(asked(Some(&[])), (vec![], true));
        assert_eq!(asked(None), (vec![Claude, Codex, Agy], false));
        // A chat of a version that had Claude only.
        let old = json!({"v": 1, "title": "x", "model": "opus", "session": B, "begun": true});
        let h = head(&old.to_string()).unwrap();
        assert_eq!((h.of, h.tools), (Some(Claude), Some(vec![Claude])));
        assert_eq!((h.pick.agent, h.pick.model.as_str()), (Claude, "opus"));
        assert_eq!(head(&text(&Head::default(), &[])).unwrap().tools, None);
    }
}
