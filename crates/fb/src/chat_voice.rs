//! An answer of the chat read aloud: by Sonara (its Kokoro voice) when it runs on this PC, else by the page itself with
//! the voices in Windows. Nothing leaves the PC. Sonara's protocol: `docs/protocol-v1.md` in its repo, TCP JSON lines.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{Ctl, with_app};

/// The longest text read aloud, in bytes (a line of the protocol is at most 1 MiB).
pub const TEXT_MAX: usize = 200_000;
/// How long Sonara may take for an answer, and how often a stop is looked for.
const WAIT: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);
const LINE_MAX: usize = 2 * 1024 * 1024;

/// Who reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Sonara,
    /// Sonara does not run: the page reads with the voices in Windows.
    Page,
    /// It is over, or was stopped.
    Nobody,
}

/// What is read now.
pub struct Voice {
    /// The page's name for this reading, and the app's number.
    of: String,
    n: u64,
    stop: Arc<AtomicBool>,
}

fn home() -> Option<PathBuf> {
    let own = std::env::var_os("SONARA_HOME").filter(|h| !h.is_empty());
    let local = || std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Sonara"));
    own.map(PathBuf::from).or_else(local)
}

struct Link {
    c: TcpStream,
    buf: Vec<u8>,
    /// What came before the answer to a question.
    early: VecDeque<Value>,
}

impl Link {
    /// A connection to the Sonara that `home` tells of. Its key goes to that process alone.
    fn open(home: &Path) -> Option<Self> {
        let f = std::fs::File::open(home.join("runtime.json")).ok()?;
        let v: Value = serde_json::from_slice(&fb_guard::read_capped(f, 64 * 1024).ok()?).ok()?;
        let port = u16::try_from(v["port"].as_u64()?).ok()?;
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let c = TcpStream::connect_timeout(&at, Duration::from_secs(1)).ok()?;
        let owner = fb_win::port_owner::server_of(&c)?;
        if Some(u64::from(owner)) != v["pid"].as_u64() {
            log::warn!("reading aloud: another program is where Sonara was");
            return None;
        }
        c.set_read_timeout(Some(TICK)).ok()?;
        c.set_write_timeout(Some(WAIT)).ok()?;
        let mut l = Self {
            c,
            buf: Vec::new(),
            early: VecDeque::new(),
        };
        let me = json!({"name": "flare-browser", "version": env!("CARGO_PKG_VERSION")});
        l.ask(&json!({"type": "hello", "token": v["token"], "client": me, "protocol": {"major": 1, "minor": 0}, "require": ["speak", "control", "subscribe"]}))?;
        l.ask(&json!({"type": "subscribe", "events": ["items"]}))?;
        Some(l)
    }

    fn send(&mut self, v: &Value) -> Option<()> {
        self.c.write_all(format!("{v}\n").as_bytes()).ok()
    }

    /// Sends `v`; its answer, when that is a yes.
    fn ask(&mut self, v: &Value) -> Option<Value> {
        self.send(v)?;
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            match self.line().ok()? {
                Some(a) if !a["ok"].is_null() => return (a["ok"] == true).then_some(a),
                Some(e) => self.early.push_back(e),
                None => {}
            }
        }
        None
    }

    /// The next event, or `None` as in [`Link::line`].
    fn event(&mut self) -> Result<Option<Value>, ()> {
        match self.early.pop_front() {
            Some(e) => Ok(Some(e)),
            None => self.line(),
        }
    }

    /// The next line, or `None` when none came for a moment. `Err`: it is gone.
    fn line(&mut self) -> Result<Option<Value>, ()> {
        loop {
            if let Some(n) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=n).collect();
                return Ok(serde_json::from_slice(&line).ok());
            }
            let mut part = [0; 8192];
            match self.c.read(&mut part) {
                Ok(0) => return Err(()),
                Ok(n) => self.buf.extend_from_slice(&part[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(None);
                }
                Err(_) => return Err(()),
            }
            if self.buf.len() > LINE_MAX {
                return Err(());
            }
        }
    }
}

/// Has the Sonara of `home` read `text`, and returns when it is over or `stop` is set. False: there is none.
fn read(home: &Path, text: &str, stop: &AtomicBool, began: impl FnOnce()) -> bool {
    let Some(mut l) = Link::open(home) else {
        return false;
    };
    // The person asked for this one now: what Sonara reads by itself ends.
    let say = json!({"type": "speak", "text": text, "interrupt": true, "label": "Flare Browser"});
    let Some(item) = l.ask(&say).map(|a| a["item_id"].clone()) else {
        return false;
    };
    began();
    loop {
        match l.event() {
            Ok(Some(e)) => {
                let over = ["finished", "skipped", "failed"];
                let over = e["phase"].as_str().is_some_and(|p| over.contains(&p));
                if e["event"] == "item" && e["item_id"] == item && over {
                    return true;
                }
            }
            Ok(None) => {}
            Err(()) => return true,
        }
        // Only while it is still ours: a skip of what comes after would not be.
        if stop.load(Ordering::Relaxed) {
            let _ = l.ask(&json!({"type": "control", "action": "skip"}));
            return true;
        }
    }
}

impl Ctl {
    /// Reads `text`, the answer that the page calls `of`; what is read now ends.
    pub(crate) fn chat_speak(&mut self, of: String, text: String) {
        self.chat_hush();
        // The microphone would hear it.
        if text.trim().is_empty() || self.chat.mic.busy() {
            return self.chat_voice_tell(&of, By::Nobody);
        }
        self.chat.voices += 1;
        let n = self.chat.voices;
        let stop = Arc::new(AtomicBool::new(false));
        self.chat.voice = Some(Voice {
            of,
            n,
            stop: stop.clone(),
        });
        // No sound comes from a test.
        if self.e2e {
            return self.chat_voice_came(n, By::Sonara);
        }
        let tell = move |by| {
            let _ = slint::invoke_from_event_loop(move || {
                with_app(move |c| c.chat_voice_came(n, by));
            });
        };
        let made = std::thread::Builder::new()
            .name("chat-voice".into())
            .spawn(move || {
                let began = move || tell(By::Sonara);
                let there = home().is_some_and(|h| read(&h, &text, &stop, began));
                tell(if there { By::Nobody } else { By::Page });
            });
        if let Err(e) = made {
            log::warn!("no thread to read aloud: {e}");
            self.chat_voice_came(n, By::Nobody);
        }
    }

    pub(crate) fn chat_hush(&mut self) {
        if let Some(v) = self.chat.voice.take() {
            v.stop.store(true, Ordering::Relaxed);
            self.chat_voice_tell(&v.of, By::Nobody);
        }
    }

    fn chat_voice_came(&mut self, n: u64, by: By) {
        let Some(v) = self.chat.voice.as_ref().filter(|v| v.n == n) else {
            return;
        };
        let of = v.of.clone();
        // The page says itself when its own reading is over.
        if by == By::Nobody {
            self.chat.voice = None;
        }
        self.chat_voice_tell(&of, by);
    }

    fn chat_voice_tell(&mut self, of: &str, by: By) {
        let by = match by {
            By::Sonara => "app",
            By::Page => "page",
            By::Nobody => "",
        };
        let m = json!({"t": "voice", "of": of, "by": by});
        self.shell.chat_tell(&m.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// A stand-in in this process: it hears what it is told, and ends the item by itself or once it is skipped.
    fn sonara(
        pid: u32,
        ends: bool,
        early: bool,
    ) -> (tempfile::TempDir, std::thread::JoinHandle<Vec<Value>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let port = l.local_addr().unwrap().port();
        let about = json!({"pid": pid, "port": port, "token": "k"});
        std::fs::write(dir.path().join("runtime.json"), about.to_string()).unwrap();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut heard = Vec::new();
            for line in BufReader::new(c.try_clone().unwrap())
                .lines()
                .map_while(Result::ok)
            {
                let v: Value = serde_json::from_str(&line).unwrap();
                let kind = v["type"].as_str().unwrap().to_string();
                heard.push(v);
                let other = json!({"event": "item", "item_id": 6, "phase": "skipped"});
                let mut out = format!("{other}\n{}\n", json!({"ok": true, "item_id": 7}));
                // Before its answer, as for a text with nothing to say.
                if early && kind == "speak" {
                    let e = json!({"event": "item", "item_id": 7, "phase": "skipped"});
                    out = format!("{e}\n{out}");
                } else if ends && kind == "speak" {
                    out += &json!({"event": "item", "item_id": 7, "phase": "finished"}).to_string();
                    out.push('\n');
                }
                // In two parts, as a network may.
                let (a, b) = out.split_at(9);
                c.write_all(a.as_bytes()).unwrap();
                std::thread::sleep(Duration::from_millis(150));
                c.write_all(b.as_bytes()).unwrap();
            }
            heard
        });
        (dir, t)
    }

    #[test]
    fn sonara_reads_to_the_end() {
        let (dir, t) = sonara(std::process::id(), true, false);
        let mut began = false;
        assert!(read(dir.path(), "Hello.", &AtomicBool::new(false), || {
            began = true
        }));
        let heard = t.join().unwrap();
        assert!(began && heard[0]["token"] == "k" && heard.len() == 3);
        assert_eq!(heard[2]["text"], "Hello.");
    }

    #[test]
    fn an_end_before_the_answer_is_an_end() {
        let (dir, t) = sonara(std::process::id(), false, true);
        assert!(read(dir.path(), "...", &AtomicBool::new(false), || ()));
        assert_eq!(t.join().unwrap().len(), 3);
    }

    #[test]
    fn a_stop_skips_it() {
        let (dir, t) = sonara(std::process::id(), false, false);
        assert!(read(dir.path(), "Hello.", &AtomicBool::new(true), || ()));
        assert_eq!(t.join().unwrap()[3]["action"], "skip");
    }

    #[test]
    fn another_program_on_its_port_hears_nothing() {
        let (dir, t) = sonara(4, true, false);
        assert!(!read(dir.path(), "Hello.", &AtomicBool::new(false), || ()));
        assert!(t.join().unwrap().is_empty());
        let none = tempfile::tempdir().unwrap();
        assert!(!read(none.path(), "Hello.", &AtomicBool::new(false), || ()));
    }
}
