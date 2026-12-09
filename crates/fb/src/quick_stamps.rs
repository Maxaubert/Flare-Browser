//! How long the quick message bar and the corner card take to show (Max, 2026-12-09: "it isnt super responsive";
//! docs/quick-message.md 2.6). Each open notes the ms from its start (the key press, or the card asked for) to each
//! step, writes one log line when it ends, and the e2e reads the last one in the state.
//!
//! The bar's steps: `still` (the page's still came), `hidden` (the view hid behind it), `unveiled` (nothing covers
//! the main window's page area any more: the bar can be seen) and `frame` (the main window's first frame after that).
//! The card's: `made` (its window was made, the first card only), `shown` (shown by its HWND), `styled` (its HWND
//! styled) and `frame` (its window's first frame). A parked e2e window draws only when it is asked for a shot, so
//! under the e2e the `frame` step is missing and the line is written at the step before it.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// How long an open waits for its last step before its line is written anyway.
const GIVE_UP: Duration = Duration::from_secs(3);

/// One open's steps.
#[derive(Clone, Debug, Default)]
pub struct Stamps {
    what: &'static str,
    start: Option<Instant>,
    marks: Vec<(&'static str, u64)>,
    done: bool,
}

impl Stamps {
    pub fn new(what: &'static str) -> Self {
        Self {
            what,
            ..Self::default()
        }
    }

    /// A new open starts now (the one before is dropped).
    pub fn start(&mut self, at: Instant) {
        self.start = Some(at);
        self.marks.clear();
        self.done = false;
    }

    /// An open is being timed and has not ended.
    pub fn running(&self) -> bool {
        self.start.is_some() && !self.done
    }

    /// Whether the step was noted already.
    pub fn has(&self, name: &str) -> bool {
        self.marks.iter().any(|m| m.0 == name)
    }

    /// Notes the step `name` at `at` (only its first time).
    pub fn mark(&mut self, name: &'static str, at: Instant) {
        let Some(start) = self.start.filter(|_| !self.done) else {
            return;
        };
        if self.has(name) {
            return;
        }
        let ms = u64::try_from(at.saturating_duration_since(start).as_millis()).unwrap_or(u64::MAX);
        self.marks.push((name, ms));
    }

    /// Notes the step `name` as `ms` from the start, measured elsewhere (only its first time).
    pub fn mark_ms(&mut self, name: &'static str, ms: u64) {
        if self.running() && !self.has(name) {
            self.marks.push((name, ms));
        }
    }

    /// Notes the last step and writes the line.
    pub fn end(&mut self, name: &'static str, at: Instant) {
        if !self.running() {
            return;
        }
        self.mark(name, at);
        self.finish();
    }

    /// Writes the line with the steps noted so far (the last one never came within [`GIVE_UP`]).
    pub fn give_up(&mut self, now: Instant) {
        if self
            .start
            .is_some_and(|s| self.running() && now.saturating_duration_since(s) >= GIVE_UP)
        {
            self.finish();
        }
    }

    fn finish(&mut self) {
        self.done = true;
        log::info!("{} timing: {}", self.what, self.line());
    }

    /// The steps as the log writes them: `still 40 ms, hidden 52 ms`.
    pub fn line(&self) -> String {
        self.marks
            .iter()
            .map(|(n, ms)| format!("{n} {ms} ms"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The steps for the e2e state: `{"still": 40, ...}` and whether the open ended.
    pub fn json(&self) -> serde_json::Value {
        let mut m = serde_json::Map::new();
        for (n, ms) in &self.marks {
            m.insert((*n).to_string(), serde_json::json!(ms));
        }
        serde_json::json!({ "steps": m, "done": self.done, "timed": self.start.is_some() })
    }
}

thread_local! {
    /// The window whose next frame is waited for: the main window's, the card's.
    static MAIN_WAIT: Cell<bool> = const { Cell::new(false) };
    static MAIN_DREW: Cell<Option<Instant>> = const { Cell::new(None) };
    static CARD_WAIT: Cell<bool> = const { Cell::new(false) };
    static CARD_DREW: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The main window's next frame is to be noted.
pub fn wait_main_frame() {
    MAIN_WAIT.set(true);
    MAIN_DREW.set(None);
}

/// A frame of the main window begins (its `RedrawRequested` hook; never borrows the app's state).
pub fn main_frame() {
    if MAIN_WAIT.replace(false) {
        MAIN_DREW.set(Some(Instant::now()));
    }
}

/// When the main window drew the frame waited for (once).
pub fn take_main_frame() -> Option<Instant> {
    MAIN_DREW.take()
}

/// The card window's next frame is to be noted.
pub fn wait_card_frame() {
    CARD_WAIT.set(true);
    CARD_DREW.set(None);
}

/// A frame of the card's window begins.
pub fn card_frame() {
    if CARD_WAIT.replace(false) {
        CARD_DREW.set(Some(Instant::now()));
    }
}

/// When the card's window drew the frame waited for (once).
pub fn take_card_frame() -> Option<Instant> {
    CARD_DREW.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_are_noted_once_from_the_start() {
        let t0 = Instant::now();
        let mut s = Stamps::new("bar");
        s.mark("still", t0);
        assert_eq!(s.line(), "", "nothing before the start");
        s.start(t0);
        s.mark("still", t0 + Duration::from_millis(40));
        s.mark("still", t0 + Duration::from_millis(90));
        s.mark("hidden", t0 + Duration::from_millis(52));
        assert!(s.running());
        s.end("frame", t0 + Duration::from_millis(70));
        assert_eq!(s.line(), "still 40 ms, hidden 52 ms, frame 70 ms");
        assert!(!s.running());
        s.mark("late", t0 + Duration::from_millis(99));
        assert!(!s.has("late"));
        assert_eq!(s.json()["steps"]["hidden"], 52);
        assert_eq!(s.json()["done"], true);
    }

    #[test]
    fn an_open_that_never_ends_is_written_after_its_time() {
        let t0 = Instant::now();
        let mut s = Stamps::new("card");
        s.start(t0);
        s.mark("shown", t0 + Duration::from_millis(3));
        s.give_up(t0 + Duration::from_secs(1));
        assert!(s.running());
        s.give_up(t0 + GIVE_UP);
        assert!(!s.running() && s.has("shown"));
    }

    #[test]
    fn a_frame_is_noted_only_when_waited_for() {
        main_frame();
        assert_eq!(take_main_frame(), None);
        wait_main_frame();
        main_frame();
        assert!(take_main_frame().is_some());
        assert_eq!(take_main_frame(), None);
        wait_card_frame();
        card_frame();
        assert!(take_card_frame().is_some());
    }
}
