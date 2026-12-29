//! One take: the microphone from the click to the next one, and the words. The sound is written down in pieces while the
//! person still speaks, cut where it is quiet, so only the last piece is waited for at the end.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::mic::{self, Heard, Problem, Source};
use crate::wav::{self, RATE};

const SECOND: usize = RATE as usize;
/// A piece is cut once this much is there, at the quietest place after `FIRST`.
const PIECE: usize = 20 * SECOND;
const FIRST: usize = 8 * SECOND;
const PAUSE: usize = SECOND / 5;
/// Nobody speaks this long: it was forgotten.
const MOST: Duration = Duration::from_secs(20 * 60);
/// Below this there is no voice: the engine is not asked.
const SILENCE: f32 = 0.0008;

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// The microphone is open.
    Open,
    /// How loud it is, a few times a second.
    Loud(f32),
    /// The microphone is closed: the last words are written down.
    Closed,
    /// All of it. `Ok` may be empty: nothing was said.
    Said(String),
    /// No microphone.
    Deaf(Problem),
    /// The engine failed; the words that there are.
    Broke(String),
}

/// A take that runs. Dropped, it ends without a word.
pub struct Take {
    /// The microphone's, and everything's.
    shut: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Take {
    /// `tell` is called on the take's own thread.
    pub fn start(source: Source, engine: Engine, tell: impl Fn(News) + Send + 'static) -> Self {
        let me = Self {
            shut: Arc::default(),
            stop: Arc::default(),
        };
        let (shut, stop) = (me.shut.clone(), me.stop.clone());
        let run = move || {
            let (tx, rx) = channel();
            mic::open(source, shut.clone(), tx);
            let end = hear(&rx, &engine, &shut, &stop, &tell);
            shut.store(true, Ordering::SeqCst);
            if !stop.load(Ordering::SeqCst) {
                tell(end);
            }
        };
        let _ = std::thread::Builder::new().name("take".into()).spawn(run);
        me
    }

    /// Enough: the microphone closes, and the words come.
    pub fn enough(&self) {
        self.shut.store(true, Ordering::SeqCst);
    }
}

impl Drop for Take {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.shut.store(true, Ordering::SeqCst);
    }
}

fn hear(
    rx: &Receiver<Heard>,
    engine: &Engine,
    shut: &AtomicBool,
    stop: &AtomicBool,
    tell: &dyn Fn(News),
) -> News {
    let (mut sound, mut words, mut piece) = (Vec::<f32>::new(), String::new(), 0);
    let mut write = |sound: &[f32], words: &mut String| -> Result<(), String> {
        if !has_voice(sound) {
            return Ok(());
        }
        let more = engine.words(&wav::encode(sound), piece, stop)?;
        piece += 1;
        let gap = !words.is_empty() && !more.is_empty();
        words.push_str(if gap { " " } else { "" });
        words.push_str(&more);
        Ok(())
    };
    let (mut open, mut lost, mut since, mut told) = (false, None, Instant::now(), 0);
    // sync-ok: the take's own thread; the channel closes with the microphone
    while let Ok(h) = rx.recv() {
        if stop.load(Ordering::SeqCst) {
            return News::Said(String::new());
        }
        match h {
            Heard::Open => {
                (open, since) = (true, Instant::now());
                tell(News::Open);
            }
            Heard::Sound(s) => {
                sound.extend_from_slice(&s);
                told += s.len();
                if told >= SECOND / 10 {
                    told = 0;
                    let last = &sound[sound.len().saturating_sub(SECOND / 10)..];
                    tell(News::Loud(wav::loud(last)));
                }
                if since.elapsed() > MOST {
                    shut.store(true, Ordering::SeqCst);
                }
                // What comes meanwhile waits in the channel.
                if sound.len() >= PIECE {
                    let rest = sound.split_off(quietest(&sound));
                    if let Err(e) = write(&sound, &mut words) {
                        log::warn!("dictation: the engine failed: {e}");
                        return News::Broke(words);
                    }
                    sound = rest;
                }
            }
            Heard::Lost(p) => lost = Some(p),
        }
    }
    match lost {
        // A microphone that went away: what was said before it did is kept.
        Some(p) if !open || (sound.is_empty() && words.is_empty()) => return News::Deaf(p),
        None if !open && !shut.load(Ordering::SeqCst) => return News::Deaf(Problem::Other),
        _ => tell(News::Closed),
    }
    match write(&sound, &mut words) {
        Ok(()) => News::Said(words),
        Err(e) => {
            log::warn!("dictation: the engine failed: {e}");
            News::Broke(words)
        }
    }
}

fn has_voice(sound: &[f32]) -> bool {
    sound.chunks(PAUSE).any(|c| wav::loud(c) > SILENCE)
}

/// The middle of the quietest moment, for a cut between two words.
fn quietest(sound: &[f32]) -> usize {
    let at = (FIRST..sound.len().saturating_sub(PAUSE)).step_by(PAUSE / 4);
    let loud = |i: &usize| wav::loud(&sound[*i..*i + PAUSE]);
    at.min_by(|a, b| loud(a).total_cmp(&loud(b)))
        .map_or(sound.len(), |i| i + PAUSE / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A tone for `s` seconds.
    fn voice(s: f32) -> Vec<f32> {
        let n = (s * RATE as f32) as usize;
        (0..n).map(|i| (i as f32 * 0.2).sin() * 0.3).collect()
    }

    fn go(dir: &Path, sound: &[f32], says: &str) -> (Take, Receiver<News>) {
        std::fs::write(dir.join("mic.wav"), wav::encode(sound)).unwrap();
        std::fs::write(dir.join("says.txt"), says).unwrap();
        let (tx, rx) = channel();
        let engine = Engine::Says(dir.join("says.txt"));
        let t = Take::start(Source::File(dir.join("mic.wav")), engine, move |n| {
            let _ = tx.send(n);
        });
        (t, rx)
    }

    fn until(rx: &Receiver<News>, is: impl Fn(&News) -> bool) -> News {
        loop {
            let n = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            if is(&n) {
                return n;
            }
        }
    }

    #[test]
    fn the_words_come_after_the_click() {
        let d = tempfile::tempdir().unwrap();
        let (t, rx) = go(d.path(), &voice(1.0), "Hello there.");
        until(&rx, |n| matches!(n, News::Loud(l) if *l > 0.1));
        t.enough();
        until(&rx, |n| *n == News::Closed);
        assert_eq!(rx.recv().unwrap(), News::Said("Hello there.".into()));
    }

    #[test]
    fn nothing_said_is_no_words_and_the_engine_is_not_asked() {
        let d = tempfile::tempdir().unwrap();
        let (t, rx) = go(d.path(), &[], "!");
        until(&rx, |n| matches!(n, News::Loud(_)));
        t.enough();
        assert_eq!(
            until(&rx, |n| matches!(n, News::Said(_))),
            News::Said(String::new())
        );
    }

    #[test]
    fn a_click_before_it_is_open_and_a_drop_both_end_it() {
        let d = tempfile::tempdir().unwrap();
        let (t, rx) = go(d.path(), &voice(1.0), "x");
        t.enough();
        until(&rx, |n| matches!(n, News::Said(_)));
        let (t, rx) = go(d.path(), &voice(1.0), "x");
        drop(t);
        // The channel closes, and no words came.
        assert!(
            rx.iter()
                .all(|n| !matches!(n, News::Said(_) | News::Broke(_)))
        );
    }

    #[test]
    fn a_failed_engine_and_no_microphone_say_so() {
        let d = tempfile::tempdir().unwrap();
        let (t, rx) = go(d.path(), &voice(1.0), "!");
        until(&rx, |n| matches!(n, News::Loud(l) if *l > 0.1));
        t.enough();
        until(&rx, |n| *n == News::Broke(String::new()));
        let (tx, rx) = channel();
        let none = Source::File(d.path().join("none.wav"));
        let _t = Take::start(none, Engine::Says(d.path().into()), move |n| {
            tx.send(n).unwrap()
        });
        assert_eq!(rx.recv().unwrap(), News::Deaf(Problem::None));
    }

    #[test]
    fn a_long_take_is_cut_in_the_pauses() {
        let (tx, rx) = channel();
        tx.send(Heard::Open).unwrap();
        let mut all = voice(15.0);
        all.extend(vec![0.0; SECOND / 2]);
        all.extend(voice(14.0));
        for c in all.chunks(800) {
            tx.send(Heard::Sound(c.to_vec())).unwrap();
        }
        drop(tx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("s"), "One.\nTwo.\nThree.").unwrap();
        let no = AtomicBool::new(false);
        let end = hear(&rx, &Engine::Says(d.path().join("s")), &no, &no, &|_| ());
        assert_eq!(end, News::Said("One. Two.".into()));
        let cut = quietest(&all[..PIECE]);
        assert!(
            (15 * SECOND..15 * SECOND + SECOND / 2).contains(&cut),
            "{cut}"
        );
    }
}
