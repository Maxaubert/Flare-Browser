//! Dictation in the chat: the microphone button. The sound and the words are `fb-dictation`'s; here is what the button
//! does, and where the words go: into the text field of the chat it was clicked in, never sent by themselves.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fb_dictation::engine::{self, Engine};
use fb_dictation::mic::{Problem, Source};
use fb_dictation::model::{Fail, PARAKEET};
use fb_dictation::take::{News, Take};
use serde_json::{Value, json};

use crate::{Ctl, with_app};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    #[default]
    Idle,
    /// The model is not on this PC: the person may have it fetched.
    Asks,
    Loads,
    /// The microphone is not open yet.
    Opens,
    Hears,
    /// The microphone is closed; the last words come.
    Writes,
}

/// The microphone button's state. One for the app: there is one microphone.
#[derive(Default)]
pub struct Mic {
    pub step: Step,
    /// Goes up with every start and end: what comes from an older one is not heard.
    n: u64,
    /// The chat that gets the words.
    chat: String,
    take: Option<Take>,
    fetch: Option<Arc<AtomicBool>>,
    pct: u64,
    note: &'static str,
    /// The engine's files were checked in this run.
    checked: bool,
    /// The e2e's folder: `mic.wav`, and `says.txt` with what is heard. Without it there is no model under the e2e.
    pub stand_in: Option<PathBuf>,
}

impl Mic {
    /// The note was read: a page made anew does not show it again.
    pub fn seen(&mut self) {
        self.note = "";
    }

    pub fn busy(&self) -> bool {
        matches!(self.step, Step::Opens | Step::Hears | Step::Writes)
    }

    pub fn page(&self) -> Value {
        let step = format!("{:?}", self.step).to_lowercase();
        let mb = PARAKEET.bytes / 1_000_000;
        json!({"t": "mic", "step": step, "pct": self.pct, "mb": mb, "note": self.note})
    }

    /// The state after everything that ran is ended.
    fn turn(&mut self, step: Step, note: &'static str) -> u64 {
        self.take = None;
        if let Some(f) = self.fetch.take() {
            f.store(true, Ordering::SeqCst);
        }
        (self.step, self.note, self.pct) = (step, note, 0);
        self.n += 1;
        self.n
    }
}

/// Why it cannot start.
enum No {
    Model,
    Files(&'static str),
}

/// `models/<name>.bin` below a folder of the app, as Flare has it: Flare looks here for a model too.
fn folder() -> Option<PathBuf> {
    let local = fb_win::paths::local_app_data()?;
    let speech = local.join(fb_win::names::LOCAL_FOLDER).join("speech");
    Some(speech.join("models"))
}

/// The engine, with the model of this app, or the one Flare has here: that folder is only read (Max, 2026-12-28).
fn find(checked: bool) -> Result<Engine, No> {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.with_file_name(engine::FOLDER);
    if !checked {
        engine::check(&dir).map_err(No::Files)?;
    }
    let ours = folder().ok_or(No::Model)?;
    let flares = fb_win::paths::local_app_data().map(|l| l.join("FlareDictation").join("models"));
    let model = PARAKEET
        .in_dir(&ours)
        .or_else(|| PARAKEET.take_from(&flares?, &ours));
    let model = model.ok_or(No::Model)?;
    Ok(Engine::Real { dir, model })
}

/// The e2e's engine; the real one when its folder has the model (by hand: `chat-mic-real`).
fn stand_in(folder: PathBuf) -> Engine {
    let model = folder.join("model.bin");
    if !model.exists() {
        return Engine::Says(folder.join("says.txt"));
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.with_file_name(engine::FOLDER);
    if let Err(name) = engine::check(&dir) {
        log::warn!("dictation: {name} is missing or is another file");
    }
    Engine::Real { dir, model }
}

/// Words put behind others.
fn join(before: &str, more: &str) -> String {
    let gap = !before.is_empty() && !before.ends_with(char::is_whitespace);
    format!("{before}{}{more}", if gap { " " } else { "" })
}

fn on_ui(f: impl FnOnce(&mut Ctl) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with_app(f));
}

impl Ctl {
    /// The button: starts, or says that it is enough.
    pub(crate) fn chat_mic(&mut self, chat: &str) {
        match self.chat.mic.step {
            Step::Hears => return self.chat_mic_enough(),
            Step::Opens => return self.chat_mic_off(),
            Step::Writes | Step::Loads => return,
            Step::Idle | Step::Asks => {}
        }
        // Else it hears what is read aloud.
        self.chat_hush();
        let n = self.chat.mic.turn(Step::Opens, "");
        self.chat.mic.chat = chat.to_string();
        self.chat_mic_tell();
        if self.e2e {
            let s = self.chat.mic.stand_in.clone().ok_or(No::Model);
            return self.chat_mic_go(n, s.map(stand_in));
        }
        let checked = self.chat.mic.checked;
        self.chat_mic_work(n, move || {
            let e = find(checked);
            on_ui(move |c| c.chat_mic_go(n, e));
        });
    }

    fn chat_mic_work(&mut self, n: u64, f: impl FnOnce() + Send + 'static) {
        if let Err(e) = std::thread::Builder::new().name("chat-mic".into()).spawn(f) {
            log::warn!("no thread for dictation: {e}");
            self.chat_mic_over(n, "Dictation could not start.");
        }
    }

    fn chat_mic_go(&mut self, n: u64, engine: Result<Engine, No>) {
        if self.chat.mic.n != n {
            return;
        }
        let engine = match engine {
            Ok(e) => e,
            Err(No::Model) => {
                self.chat.mic.turn(Step::Asks, "");
                return self.chat_mic_tell();
            }
            Err(No::Files(name)) => {
                log::warn!("dictation: {name} is missing or is another file");
                let note = "Dictation's own files are missing. Install Flare Browser again.";
                return self.chat_mic_over(n, note);
            }
        };
        self.chat.mic.checked = true;
        let file = |s: &PathBuf| Source::File(s.join("mic.wav"));
        let source = self
            .chat
            .mic
            .stand_in
            .as_ref()
            .map_or(Source::Default, file);
        let tell = move |news| on_ui(move |c| c.chat_mic_news(n, news));
        self.chat.mic.take = Some(Take::start(source, engine, tell));
    }

    fn chat_mic_news(&mut self, n: u64, news: News) {
        if self.chat.mic.n != n {
            return;
        }
        match news {
            News::Loud(v) => {
                if self.chat.mic.step == Step::Hears {
                    self.shell.chat_tell(&json!({"t": "loud", "v": v}).to_string());
                }
            }
            News::Open => {
                self.chat.mic.step = Step::Hears;
                self.chat_mic_tell();
            }
            News::Closed => {
                self.chat.mic.step = Step::Writes;
                self.chat_mic_tell();
            }
            News::Said(words) => {
                let note = if words.is_empty() { "Nothing was heard." } else { "" };
                self.chat_mic_put(&words);
                self.chat_mic_over(n, note);
            }
            News::Broke(words) => {
                self.chat_mic_put(&words);
                self.chat_mic_over(n, "Not all of it could be written down.");
            }
            News::Deaf(p) => self.chat_mic_over(
                n,
                match p {
                    Problem::None => "No microphone was found.",
                    Problem::Denied => {
                        "Windows does not let apps use the microphone. Turn it on in Windows' Settings, under Privacy & security, Microphone."
                    }
                    Problem::Other => "The microphone could not be opened.",
                },
            ),
        }
    }

    /// The words go where the caret is, in the chat they were said in. Is another one in front, they wait in its draft.
    fn chat_mic_put(&mut self, words: &str) {
        if words.is_empty() {
            return;
        }
        let id = self.chat.mic.chat.clone();
        let front = self.chat.chats.front().is_some_and(|c| c.id == id);
        if front && self.chat.ready {
            let m = json!({"t": "said", "text": words});
            self.shell.chat_tell(&m.to_string());
        } else if let Some(c) = self.chat.chats.get(&id) {
            c.draft = join(&c.draft, words);
        }
    }

    fn chat_mic_over(&mut self, n: u64, note: &'static str) {
        if self.chat.mic.n == n {
            self.chat.mic.turn(Step::Idle, note);
            self.chat_mic_tell();
        }
    }

    /// The microphone closes, and what was said is kept.
    pub(crate) fn chat_mic_enough(&mut self) {
        match (self.chat.mic.step, &self.chat.mic.take) {
            (Step::Hears, Some(t)) => t.enough(),
            (Step::Opens, _) => self.chat_mic_off(),
            _ => {}
        }
    }

    /// The person wants nothing of it: the sound, the words and a download that runs are dropped.
    pub(crate) fn chat_mic_off(&mut self) {
        self.chat.mic.turn(Step::Idle, "");
        self.chat_mic_tell();
    }

    /// Another chat is in front: what was said so far belongs to the one before.
    pub(crate) fn chat_mic_follow(&mut self) {
        let mic = &self.chat.mic;
        let same = self.chat.chats.front().is_some_and(|c| c.id == mic.chat);
        if mic.busy() && !same {
            self.chat_mic_enough();
        }
    }

    pub(crate) fn chat_mic_get(&mut self) {
        if self.chat.mic.step != Step::Asks || self.e2e {
            return;
        }
        let n = self.chat.mic.turn(Step::Loads, "");
        let stop = Arc::new(AtomicBool::new(false));
        self.chat.mic.fetch = Some(stop.clone());
        self.chat_mic_tell();
        self.chat_mic_work(n, move || {
            let mut came = |b| {
                on_ui(move |c| {
                    let pct = b * 100 / PARAKEET.bytes;
                    if c.chat.mic.n == n && c.chat.mic.pct != pct {
                        c.chat.mic.pct = pct;
                        c.chat_mic_tell();
                    }
                });
            };
            let got = folder()
                .ok_or(Fail::Disk)
                .and_then(|f| PARAKEET.fetch(&f, &stop, &mut came));
            let note = match got {
                Ok(_) => "Dictation is ready. Click the microphone and speak.",
                Err(Fail::Network) => "The download broke off. Try again.",
                Err(Fail::Wrong) => "The download was damaged. Try again.",
                Err(Fail::Disk) => "The download could not be saved. Is the disk full?",
                Err(Fail::Stopped) => "",
            };
            on_ui(move |c| c.chat_mic_over(n, note));
        });
    }

    pub(crate) fn chat_mic_tell(&mut self) {
        log::info!("dictation: {:?}", self.chat.mic.step);
        self.shell.chat_tell(&self.chat.mic.page().to_string());
        // The e2e's (nothing in a normal run): no step of it draws the window.
        self.write_state();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_go_behind_a_draft() {
        assert_eq!(join("", "Hi."), "Hi.");
        assert_eq!(join("One.", "Two."), "One. Two.");
        assert_eq!(join("One.\n", "Two."), "One.\nTwo.");
    }

    #[test]
    fn what_ends_is_not_heard_again() {
        let mut m = Mic::default();
        let n = m.turn(Step::Loads, "");
        let stop = Arc::new(AtomicBool::new(false));
        m.fetch = Some(stop.clone());
        assert!(!m.busy() && m.page()["step"] == "loads");
        assert_ne!(m.turn(Step::Idle, "x"), n);
        assert!(stop.load(Ordering::SeqCst) && m.page()["note"] == "x");
        m.seen();
        assert_eq!(m.page()["note"], "");
    }
}
