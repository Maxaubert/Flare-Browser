//! The tool's process. Three small threads of its own read, write and keep its last error words: the caller never
//! waits for it.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::claude::{Claude, Start};
use crate::event::{Event, Reply};

/// Longest line taken from a tool (a picture in a step's result is one line). A longer one ends the process.
const LINE_MAX: u64 = 64 * 1024 * 1024;
/// How many of its last error lines are kept, and how much of each.
const ERRORS: usize = 6;
const ERROR_MAX: usize = 400;
/// How long its last error words are waited for once it says no more.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// `CREATE_SUSPENDED | CREATE_NO_WINDOW`
#[cfg(windows)]
const FLAGS: u32 = 0x4 | 0x0800_0000;

/// Where and how a tool's process runs.
pub struct Place {
    pub program: PathBuf,
    /// The chat's own folder.
    pub folder: PathBuf,
    /// ALL of its variables: nothing of this app's own environment is passed on. The caller leaves out what names another
    /// session (this app may itself have been started from an AI tool or another terminal).
    pub env: Vec<(String, String)>,
}

/// A Claude Code process that runs. Dropped, the process ends.
pub struct Run {
    talk: Arc<Mutex<Claude>>,
    /// Lines for its writer thread; gone once the process is told to end.
    lines: Option<Sender<String>>,
    child: Child,
}

impl Run {
    /// Starts it. `adopt` gets the process id while the process is still held (on Windows it is made suspended): it puts
    /// it in the app's job and lets it go. `on` hears every event, on the reader's thread.
    pub fn claude(
        place: &Place,
        start: &Start,
        adopt: impl FnOnce(u32) -> io::Result<()>,
        on: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Run> {
        let mut child = spawn(&place.program, &start.args(), place)?;
        if let Err(e) = adopt(child.id()) {
            let _ = child.kill();
            return Err(e);
        }
        let talk = Arc::new(Mutex::new(Claude::default()));
        let (tx, rx) = channel::<String>();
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
                let talk = talk.clone();
                named("out").spawn(move || {
                    read(from, &talk, on, move || {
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
        let mut run = Run {
            talk,
            lines: Some(tx),
            child,
        };
        run.tell(|c| Some(c.hello()));
        Ok(run)
    }

    /// The person's message; `id` is a UUID.
    pub fn say(&mut self, id: &str, text: &str) -> bool {
        self.tell(|c| Some(c.say(id, text)))
    }

    pub fn model(&mut self, model: &str) -> bool {
        self.tell(|c| Some(c.model(model)))
    }

    pub fn stop(&mut self) -> bool {
        self.tell(|c| Some(c.stop()))
    }

    /// False when the question is gone, or when this is no answer to it.
    pub fn reply(&mut self, id: &str, reply: &Reply) -> bool {
        self.tell(|c| c.reply(id, reply))
    }

    /// No more messages: it ends by itself once it has nothing left to do.
    pub fn finish(&mut self) {
        self.lines = None;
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

    fn tell(&mut self, line: impl FnOnce(&mut Claude) -> Option<String>) -> bool {
        // Held only while a line is read or made, never over the process's pipes.
        let line = line(&mut self.talk.lock().unwrap_or_else(PoisonError::into_inner));
        match (line, &self.lines) {
            (Some(l), Some(tx)) => tx.send(l).is_ok(),
            _ => false,
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // What it started itself ends with the job that `adopt` put it in.
        let _ = self.child.kill();
    }
}

fn spawn(program: &Path, args: &[String], place: &Place) -> io::Result<Child> {
    let mut c = Command::new(program);
    c.args(args)
        .current_dir(&place.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c.env_clear();
    c.envs(place.env.iter().map(|(k, v)| (k, v)));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, FLAGS);
    c.spawn()
}

fn read(
    from: impl Read,
    talk: &Mutex<Claude>,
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
        let events = talk
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .line(line.trim());
        events.into_iter().for_each(&mut on);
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
            &Mutex::default(),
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
