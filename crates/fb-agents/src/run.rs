//! The tool's process. Three small threads of its own read, write and keep its last error words: the caller never
//! waits for it.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::event::{Command as Offer, Event, Picture, Reply};

/// Longest line taken from a tool (a picture in a step's result is one line). A longer one ends the process.
const LINE_MAX: u64 = 64 * 1024 * 1024;
/// How many of its last error lines are kept, and how much of each.
const ERRORS: usize = 6;
const ERROR_MAX: usize = 400;
/// How long its last error words are waited for once it says no more.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// `CREATE_NO_WINDOW`, and with it `CREATE_SUSPENDED`
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const SUSPENDED: u32 = 0x4 | NO_WINDOW;

/// One tool's own words. No process in here: what is to be sent waits in [`Talk::lines`].
pub trait Talk: Send {
    /// What goes first.
    fn hello(&mut self);
    /// The person's message; `id` (a UUID) comes back in [`Event::Took`]. `text` may be empty when there are pictures.
    fn say(&mut self, id: &str, text: &str, pictures: &[Picture]);
    fn model(&mut self, model: &str);
    /// Stops the turn that runs; the process stays.
    fn stop(&mut self);
    /// False when the question waits no more, or when this is no answer to it.
    fn reply(&mut self, id: &str, reply: &Reply) -> bool;
    /// One line from the tool. After an [`Event::Closed`] nothing more is read from it.
    fn line(&mut self, line: &str) -> Vec<Event>;
    /// The lines to send now.
    fn lines(&mut self) -> Vec<String>;
}

/// Lines for the writer's thread; `None` once the process is told to end (its input closes with the last sender).
type Lines = Arc<Mutex<Option<Sender<String>>>>;

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends what `talk` has to say. `talk` is locked by the caller, so the lines of two threads keep their order.
fn send(talk: &mut dyn Talk, lines: &Lines) -> bool {
    let all = talk.lines();
    let tx = held(lines);
    tx.as_ref()
        .is_some_and(|tx| all.into_iter().all(|l| tx.send(l).is_ok()))
}

/// Where and how a tool's process runs.
pub struct Place {
    pub program: PathBuf,
    /// The chat's own folder.
    pub folder: PathBuf,
    /// ALL of its variables: nothing of this app's own environment is passed on. The caller leaves out what names another
    /// session (this app may itself have been started from an AI tool or another terminal).
    pub env: Vec<(String, String)>,
}

/// A tool's process that runs. Dropped, the process ends.
pub struct Run {
    talk: Arc<Mutex<Box<dyn Talk>>>,
    lines: Lines,
    child: Child,
}

impl Run {
    /// Starts it. `adopt` gets the process id while the process is still held (on Windows it is made suspended): it puts
    /// it in the app's job and lets it go. `on` hears every event, on the reader's thread.
    pub fn start(
        place: &Place,
        args: &[String],
        talk: Box<dyn Talk>,
        adopt: impl FnOnce(u32) -> io::Result<()>,
        on: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Run> {
        let mut c = command(&place.program, args, place);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, SUSPENDED);
        let mut child = c.spawn()?;
        if let Err(e) = adopt(child.id()) {
            let _ = child.kill();
            return Err(e);
        }
        let talk = Arc::new(Mutex::new(talk));
        let (tx, rx) = channel::<String>();
        let lines: Lines = Arc::new(Mutex::new(Some(tx)));
        let (Some(mut to), Some(from), Some(err)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            return Err(io::Error::other("no pipes"));
        };
        let words = Arc::new(Mutex::new(VecDeque::new()));
        let kept = words.clone();
        let (said, all_said) = channel::<()>();
        let named = |n: &str| thread::Builder::new().name(format!("agent-{n}"));
        let threads = named("in")
            .spawn(move || {
                for l in rx {
                    if writeln!(to, "{l}").and_then(|()| to.flush()).is_err() {
                        return;
                    }
                }
            })
            .and_then(|_| {
                named("err").spawn(move || {
                    keep_last(err, &kept);
                    let _ = said.send(());
                })
            })
            .and_then(|_| {
                let (talk, lines) = (talk.clone(), lines.clone());
                named("out").spawn(move || {
                    read(from, &talk, &lines, on, move || {
                        // A program it left running may hold the pipe open: no longer than this, on this thread.
                        // sync-ok: the reader's own thread, half a second at most
                        let _ = all_said.recv_timeout(LAST_WORDS);
                        let words = words.lock().unwrap_or_else(PoisonError::into_inner);
                        words.iter().cloned().collect::<Vec<_>>().join("\n")
                    })
                })
            });
        if let Err(e) = threads {
            let _ = child.kill();
            return Err(e);
        }
        let run = Run { talk, lines, child };
        run.tell(|c| c.hello());
        Ok(run)
    }

    /// The person's message; `id` is a UUID. False when it was told to end.
    pub fn say(&mut self, id: &str, text: &str, pictures: &[Picture]) -> bool {
        self.tell(|c| c.say(id, text, pictures))
    }

    pub fn model(&mut self, model: &str) -> bool {
        self.tell(|c| c.model(model))
    }

    pub fn stop(&mut self) -> bool {
        self.tell(|c| c.stop())
    }

    /// False when the question is gone, or when this is no answer to it.
    pub fn reply(&mut self, id: &str, reply: &Reply) -> bool {
        let mut talk = held(&self.talk);
        talk.reply(id, reply) && send(&mut **talk, &self.lines)
    }

    /// No more messages: it ends by itself once it has nothing left to do.
    pub fn finish(&mut self) {
        *held(&self.lines) = None;
    }

    /// Ends it now, without a wait.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    /// Ends it now and waits until it is gone, with the files it held.
    pub fn end(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait(); // sync-ok: the caller's own thread, and the process was killed
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn tell(&self, say: impl FnOnce(&mut dyn Talk)) -> bool {
        // Held only while a line is read or made, never over the process's pipes.
        let mut talk = held(&self.talk);
        say(&mut **talk);
        send(&mut **talk, &self.lines)
    }
}

/// Deletes what Codex keeps of the chat whose folder is or was `of`; how many sessions that were. It waits at most `max`:
/// not for a window's thread.
pub fn forget_codex(place: &Place, of: &Path, max: Duration) -> Result<usize, String> {
    let mut talk = crate::codex::Forget::new(&of.to_string_lossy());
    let first = talk.hello();
    small_talk(place, &crate::codex::ARGS, first, max, |l| {
        talk.line(l).map_err(|end| end.map(|()| talk.deleted))
    })
}

/// The ids of the sessions Antigravity has of the chat whose folder is or was `of`, as [`forget_codex`] waits.
pub fn agy_sessions(place: &Place, of: &Path, max: Duration) -> Result<Vec<String>, String> {
    let mut talk = crate::agy::Sessions::new(&of.to_string_lossy());
    let first = talk.hello();
    small_talk(place, &crate::agy::ARGS, first, max, |l| talk.line(l))
}

/// The skills Codex has, as [`forget_codex`] waits.
pub fn codex_skills(place: &Place, max: Duration) -> Result<Vec<Offer>, String> {
    let talk = crate::codex::Skills::new(&place.folder.to_string_lossy());
    small_talk(place, &crate::codex::ARGS, talk.hello(), max, |l| {
        talk.line(l)
    })
}

/// The slash commands and skills Claude Code has, as [`forget_codex`] waits. Nothing is said, so it keeps no session.
pub fn claude_commands(place: &Place, max: Duration) -> Result<Vec<Offer>, String> {
    let mut talk = crate::claude::Claude::default();
    let first = talk.hello();
    small_talk(place, &crate::claude::ASK_ARGS, first, max, |l| {
        for e in talk.line(l) {
            if let Event::Commands(all) = e {
                return Err(Ok(all));
            }
        }
        Ok(Vec::new())
    })
}

/// A process of its own for a few questions: `line` gives what to send next, or how it ended.
fn small_talk<T>(
    place: &Place,
    args: &[&str],
    first: String,
    max: Duration,
    line: impl FnMut(&str) -> Result<Vec<String>, Result<T, String>>,
) -> Result<T, String> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let mut child = command(&place.program, &args, place)
        .spawn()
        .map_err(|e| e.to_string())?;
    let r = talk_to(&mut child, first, max, line);
    let _ = child.kill();
    let _ = child.wait(); // sync-ok: the caller's own thread, and the process was killed
    r
}

fn talk_to<T>(
    child: &mut Child,
    first: String,
    max: Duration,
    mut line: impl FnMut(&str) -> Result<Vec<String>, Result<T, String>>,
) -> Result<T, String> {
    let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("no pipes".into());
    };
    let (tx, rx) = channel::<String>();
    // It ends with the process.
    thread::spawn(move || {
        let lines = BufReader::new(from).lines();
        let _ = lines.map_while(Result::ok).try_for_each(|l| tx.send(l));
    });
    let mut out = vec![first];
    let t0 = Instant::now();
    loop {
        for l in out {
            writeln!(to, "{l}").map_err(|e| e.to_string())?;
        }
        to.flush().map_err(|e| e.to_string())?;
        let left = max.saturating_sub(t0.elapsed());
        let l = rx.recv_timeout(left).map_err(|e| e.to_string())?; // sync-ok: the caller's own thread, `max` at most
        out = match line(&l) {
            Ok(out) => out,
            Err(end) => return end,
        };
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // What it started itself ends with the job that `adopt` put it in.
        let _ = self.child.kill();
    }
}

fn command(program: &Path, args: &[String], place: &Place) -> Command {
    let mut c = Command::new(program);
    c.args(args)
        .current_dir(&place.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c.env_clear();
    c.envs(place.env.iter().map(|(k, v)| (k, v)));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, NO_WINDOW);
    c
}

fn read(
    from: impl Read,
    talk: &Mutex<Box<dyn Talk>>,
    lines: &Lines,
    mut on: impl FnMut(Event),
    last_words: impl FnOnce() -> String,
) {
    let mut from = BufReader::new(from);
    let mut buf = Vec::new();
    let mut too_long = false;
    loop {
        buf.clear();
        match from.by_ref().take(LINE_MAX).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) if n as u64 == LINE_MAX && !buf.ends_with(b"\n") => {
                too_long = true;
                break;
            }
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        let events = {
            let mut talk = held(talk);
            let events = talk.line(line.trim());
            send(&mut **talk, lines);
            events
        };
        for e in events {
            let end = matches!(e, Event::Closed { .. });
            on(e);
            if end {
                return;
            }
        }
    }
    // The pipe closes before a process that sent too much ends: its last words would be waited for.
    let error = if too_long {
        "The tool sent more than the chat can take.".to_string()
    } else {
        last_words()
    };
    on(Event::Closed {
        error: Some(error).filter(|e| !e.is_empty()),
    });
}

fn keep_last(err: impl Read, kept: &Mutex<VecDeque<String>>) {
    let mut err = BufReader::new(err);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match err.by_ref().take(64 * 1024).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line: String = String::from_utf8_lossy(&buf)
            .trim()
            .chars()
            .take(ERROR_MAX)
            .collect();
        if line.is_empty() {
            continue;
        }
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.len() == ERRORS {
            kept.pop_front();
        }
        kept.push_back(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(out: &str) -> Vec<Event> {
        let mut got = Vec::new();
        read(
            out.as_bytes(),
            &Mutex::new(Box::new(crate::claude::ClaudeTalk::default())),
            &Lines::default(),
            |e| got.push(e),
            || "why".into(),
        );
        got
    }

    #[test]
    fn the_end_of_the_pipe_is_the_end_of_the_tool() {
        let closed = Event::Closed {
            error: Some("why".into()),
        };
        assert_eq!(heard(""), std::slice::from_ref(&closed));
        let took = r#"{"type":"user","uuid":"m","isReplay":true,"message":{"content":"x"}}"#;
        // A last line with no line end counts too.
        assert_eq!(
            heard(&format!("noise\r\n{took}")),
            [Event::Took("m".into()), closed]
        );
    }

    #[test]
    fn only_the_last_error_words_are_kept() {
        let kept = Mutex::default();
        let all: String = (0..20).map(|n| format!("line {n}\n\n")).collect();
        keep_last(all.as_bytes(), &kept);
        let kept = kept.into_inner().expect("lock");
        assert_eq!((kept.len(), kept[5].as_str()), (ERRORS, "line 19"));
    }
}
