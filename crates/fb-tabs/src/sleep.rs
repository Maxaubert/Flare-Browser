//! Tab sleeping (spec section 10.1): when a tab behind the front one goes to sleep, and how deep. Pure: the app
//! hands in the time and what it knows of each tab, and gets back what to do. No engine, no clock of its own, so
//! the tests run it on a made-up clock.
//!
//! - Level 1 (suspend): a tab idle behind the front one for [`SleepConfig::suspend_after`] is suspended (the
//!   engine's `TrySuspend`; the engine keeps the page, its scripts and timers stop).
//! - Level 2 (discard): after [`SleepConfig::discard_after`] its view is closed. Only the address, title, icon and
//!   scroll position are kept; a click loads it again.
//! - Never: the front tab, a tab shown in another pane of its split, a tab that plays audio, one in a call or sharing the screen, one with a download under way, one the person keeps awake, a
//!   pinned one when [`SleepConfig::pinned_awake`] is on, and one the app says is busy (no view yet, loading, or
//!   held for the extensions). While one of these holds, the idle clock does not run: it starts again from zero
//!   when the reason ends, so a tab that played music for an hour does not sleep the moment the music stops.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The default time behind the front tab before level 1 (spec section 10.1).
pub const SUSPEND_AFTER: Duration = Duration::from_secs(5 * 60);
/// The default time behind the front tab before level 2.
pub const DISCARD_AFTER: Duration = Duration::from_secs(30 * 60);

/// When tabs sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SleepConfig {
    /// Sleeping is on at all.
    pub on: bool,
    pub suspend_after: Duration,
    /// Counted from the same start as `suspend_after` (not from the suspend).
    pub discard_after: Duration,
    /// Pinned tabs never sleep.
    pub pinned_awake: bool,
}

impl Default for SleepConfig {
    fn default() -> Self {
        Self {
            on: true,
            suspend_after: SUSPEND_AFTER,
            discard_after: DISCARD_AFTER,
            pinned_awake: true,
        }
    }
}

/// How deep a tab sleeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    #[default]
    Awake,
    /// Level 1: the page is suspended, its view kept.
    Suspended,
    /// Level 2: no view (also a restored tab not yet fronted).
    Discarded,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::Awake => "awake",
            Level::Suspended => "suspended",
            Level::Discarded => "discarded",
        }
    }

    /// The number the sidebar's row gets (0 awake, 1 suspended, 2 discarded).
    pub fn number(self) -> i32 {
        match self {
            Level::Awake => 0,
            Level::Suspended => 1,
            Level::Discarded => 2,
        }
    }
}

/// Why a tab does not sleep now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    Front,
    Shown,
    Audio,
    Call,
    Download,
    KeepAwake,
    Pinned,
    Busy,
}

impl Guard {
    pub fn word(self) -> &'static str {
        match self {
            Guard::Front => "front",
            Guard::Shown => "shown",
            Guard::Audio => "audio",
            Guard::Call => "call",
            Guard::Download => "download",
            Guard::KeepAwake => "keep-awake",
            Guard::Pinned => "pinned",
            Guard::Busy => "busy",
        }
    }
}

/// What the app knows of one tab now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabFacts {
    pub front: bool,
    /// Shown in a pane beside the front tab (split view): a visible page never sleeps.
    pub shown: bool,
    pub audio: bool,
    /// Its page has the camera or microphone open, or asked to share the screen: a frozen page ends the call.
    pub call: bool,
    pub downloading: bool,
    pub keep_awake: bool,
    pub pinned: bool,
    /// No ready view yet, loading, or held: nothing to put to sleep now.
    pub busy: bool,
    /// The tab has no view (level 2 already).
    pub viewless: bool,
    /// Its view is never closed (a private tab): level 1 is as deep as it goes.
    pub stays: bool,
}

/// What the app is to do with a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Suspend,
    Discard,
}

/// The reason `facts` keep a tab awake under `cfg`, the first that holds.
pub fn guard(cfg: &SleepConfig, f: &TabFacts) -> Option<Guard> {
    if f.front {
        Some(Guard::Front)
    } else if f.shown {
        Some(Guard::Shown)
    } else if f.audio {
        Some(Guard::Audio)
    } else if f.call {
        Some(Guard::Call)
    } else if f.downloading {
        Some(Guard::Download)
    } else if f.keep_awake {
        Some(Guard::KeepAwake)
    } else if f.pinned && cfg.pinned_awake {
        Some(Guard::Pinned)
    } else if f.busy {
        Some(Guard::Busy)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct TabSleep {
    /// Since when it has been idle behind the front tab with nothing keeping it awake.
    idle_since: Option<Instant>,
    /// The engine was asked to suspend it.
    suspended: bool,
}

/// The idle clocks and the level-1 marks of the tabs.
#[derive(Clone, Debug, Default)]
pub struct Sleeper {
    cfg: SleepConfig,
    tabs: BTreeMap<String, TabSleep>,
}

impl Sleeper {
    pub fn new(cfg: SleepConfig) -> Self {
        Self {
            cfg,
            tabs: BTreeMap::new(),
        }
    }

    pub fn config(&self) -> &SleepConfig {
        &self.cfg
    }

    /// Looks at every tab (`facts` in any order) at `now`: what to put to sleep. Tabs not named are forgotten.
    pub fn tick<'a>(
        &mut self,
        now: Instant,
        facts: impl IntoIterator<Item = (&'a str, TabFacts)>,
    ) -> Vec<(String, Step)> {
        let mut steps = Vec::new();
        let mut seen = BTreeMap::new();
        for (id, f) in facts {
            let mut t = self.tabs.get(id).copied().unwrap_or_default();
            if f.viewless {
                // Level 2 already: nothing more to do, and its clock starts again once it has a view.
                t = TabSleep::default();
            } else if !self.cfg.on || guard(&self.cfg, &f).is_some() {
                // Kept awake: the clock stops and the level-1 mark goes, so level 1 is asked again once the
                // reason ends (an ask made before the guard came up may have done nothing).
                t = TabSleep::default();
            } else {
                let since = *t.idle_since.get_or_insert(now);
                let idle = now.saturating_duration_since(since);
                if idle >= self.cfg.discard_after && !f.stays {
                    steps.push((id.to_string(), Step::Discard));
                } else if idle >= self.cfg.suspend_after && !t.suspended {
                    steps.push((id.to_string(), Step::Suspend));
                }
            }
            seen.insert(id.to_string(), t);
        }
        self.tabs = seen;
        steps
    }

    /// The engine was asked to suspend the tab. Whatever it answers, it is not asked again until the tab is woken
    /// or kept awake for a while: a page the engine will not suspend waits for level 2 instead of being asked at
    /// each tick.
    pub fn suspend_asked(&mut self, id: &str) {
        self.tabs.entry(id.to_string()).or_default().suspended = true;
    }

    /// The tab is awake again (fronted, reloaded, or its view closed): its clock starts again.
    pub fn woke(&mut self, id: &str) {
        self.tabs.insert(id.to_string(), TabSleep::default());
    }

    /// The engine was asked to suspend the tab since it last woke.
    pub fn suspend_was_asked(&self, id: &str) -> bool {
        self.tabs.get(id).is_some_and(|t| t.suspended)
    }

    /// For how long the tab has been idle at `now` (None: its clock does not run).
    #[cfg(test)]
    pub fn idle_for(&self, id: &str, now: Instant) -> Option<Duration> {
        self.tabs
            .get(id)?
            .idle_since
            .map(|s| now.saturating_duration_since(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    fn cfg() -> SleepConfig {
        SleepConfig {
            on: true,
            suspend_after: 5 * S,
            discard_after: 30 * S,
            pinned_awake: true,
        }
    }

    fn behind() -> TabFacts {
        TabFacts::default()
    }

    /// One tick of one tab, the clock at `t` seconds from `t0`.
    fn at(s: &mut Sleeper, t0: Instant, t: u64, f: TabFacts) -> Vec<Step> {
        s.tick(t0 + Duration::from_secs(t), [("a", f)])
            .into_iter()
            .map(|(_, st)| st)
            .collect()
    }

    #[test]
    fn a_tab_behind_suspends_then_discards() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        assert!(at(&mut s, t0, 0, behind()).is_empty());
        assert!(at(&mut s, t0, 4, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 5, behind()), [Step::Suspend]);
        s.suspend_asked("a");
        assert!(s.suspend_was_asked("a"));
        // Asked once only.
        assert!(at(&mut s, t0, 6, behind()).is_empty());
        assert_eq!(s.idle_for("a", t0 + 10 * S), Some(10 * S));
        assert!(at(&mut s, t0, 29, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 30, behind()), [Step::Discard]);
        // Once it has no view, nothing more.
        let gone = TabFacts {
            viewless: true,
            ..behind()
        };
        assert!(at(&mut s, t0, 40, gone).is_empty());
        assert!(!s.suspend_was_asked("a"));
    }

    #[test]
    fn a_failed_suspend_waits_for_the_discard() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        at(&mut s, t0, 0, behind());
        assert_eq!(at(&mut s, t0, 5, behind()), [Step::Suspend]);
        s.suspend_asked("a");
        assert!(at(&mut s, t0, 10, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 31, behind()), [Step::Discard]);
    }

    /// A private tab: asked to suspend once, also after a long gap, and never more, whatever the engine answered.
    #[test]
    fn a_tab_whose_view_stays_is_only_suspended() {
        let stays = TabFacts {
            stays: true,
            ..behind()
        };
        for gap in [6, 60] {
            let t0 = Instant::now();
            let mut s = Sleeper::new(cfg());
            at(&mut s, t0, 0, stays);
            assert_eq!(at(&mut s, t0, gap, stays), [Step::Suspend]);
            s.suspend_asked("a");
            for t in gap..gap + 100 {
                assert!(at(&mut s, t0, t, stays).is_empty(), "{t}");
            }
        }
    }

    #[test]
    fn a_long_gap_goes_straight_to_the_discard() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        at(&mut s, t0, 0, behind());
        assert_eq!(at(&mut s, t0, 60, behind()), [Step::Discard]);
    }

    #[test]
    fn the_front_tab_audio_downloads_and_keep_awake_never_sleep() {
        let t0 = Instant::now();
        for (f, why) in [
            (
                TabFacts {
                    front: true,
                    ..behind()
                },
                Guard::Front,
            ),
            (
                TabFacts {
                    shown: true,
                    ..behind()
                },
                Guard::Shown,
            ),
            (
                TabFacts {
                    audio: true,
                    ..behind()
                },
                Guard::Audio,
            ),
            (
                TabFacts {
                    call: true,
                    ..behind()
                },
                Guard::Call,
            ),
            (
                TabFacts {
                    downloading: true,
                    ..behind()
                },
                Guard::Download,
            ),
            (
                TabFacts {
                    keep_awake: true,
                    ..behind()
                },
                Guard::KeepAwake,
            ),
            (
                TabFacts {
                    pinned: true,
                    ..behind()
                },
                Guard::Pinned,
            ),
            (
                TabFacts {
                    busy: true,
                    ..behind()
                },
                Guard::Busy,
            ),
        ] {
            assert_eq!(guard(&cfg(), &f), Some(why));
            let mut s = Sleeper::new(cfg());
            for t in [0, 5, 30, 600] {
                assert!(at(&mut s, t0, t, f).is_empty(), "{why:?} at {t}");
            }
            assert_eq!(s.idle_for("a", t0 + 600 * S), None);
        }
    }

    #[test]
    fn a_pinned_tab_sleeps_when_the_setting_is_off() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(SleepConfig {
            pinned_awake: false,
            ..cfg()
        });
        let pinned = TabFacts {
            pinned: true,
            ..behind()
        };
        assert_eq!(guard(s.config(), &pinned), None);
        at(&mut s, t0, 0, pinned);
        assert_eq!(at(&mut s, t0, 5, pinned), [Step::Suspend]);
    }

    #[test]
    fn the_clock_starts_again_when_audio_stops() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        at(&mut s, t0, 0, behind());
        let audio = TabFacts {
            audio: true,
            ..behind()
        };
        assert!(at(&mut s, t0, 4, audio).is_empty());
        assert!(at(&mut s, t0, 100, audio).is_empty());
        // The music stopped at 100 s: five more seconds before level 1, not at once.
        assert!(at(&mut s, t0, 101, behind()).is_empty());
        assert!(at(&mut s, t0, 105, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 106, behind()), [Step::Suspend]);
    }

    #[test]
    fn a_finished_download_lets_the_tab_sleep_later() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        let dl = TabFacts {
            downloading: true,
            ..behind()
        };
        assert!(at(&mut s, t0, 0, dl).is_empty());
        assert!(at(&mut s, t0, 3600, dl).is_empty());
        assert!(at(&mut s, t0, 3601, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 3631, behind()), [Step::Discard]);
    }

    #[test]
    fn a_woken_tab_starts_its_clock_again() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        at(&mut s, t0, 0, behind());
        assert_eq!(at(&mut s, t0, 5, behind()), [Step::Suspend]);
        s.suspend_asked("a");
        s.woke("a");
        assert!(!s.suspend_was_asked("a"));
        assert!(at(&mut s, t0, 6, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 11, behind()), [Step::Suspend]);
    }

    #[test]
    fn off_means_never_and_closed_tabs_are_forgotten() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(SleepConfig { on: false, ..cfg() });
        at(&mut s, t0, 0, behind());
        assert!(at(&mut s, t0, 3600, behind()).is_empty());
        let mut s = Sleeper::new(cfg());
        s.tick(t0, [("a", behind()), ("b", behind())]);
        s.tick(t0 + S, [("b", behind())]);
        assert_eq!(s.idle_for("a", t0 + S), None);
        assert_eq!(s.idle_for("b", t0 + S), Some(S));
    }

    #[test]
    fn a_guard_after_the_ask_lets_level_1_be_asked_again() {
        let t0 = Instant::now();
        let mut s = Sleeper::new(cfg());
        at(&mut s, t0, 0, behind());
        assert_eq!(at(&mut s, t0, 5, behind()), [Step::Suspend]);
        s.suspend_asked("a");
        let audio = TabFacts {
            audio: true,
            ..behind()
        };
        assert!(at(&mut s, t0, 6, audio).is_empty());
        assert!(!s.suspend_was_asked("a"));
        assert!(at(&mut s, t0, 7, behind()).is_empty());
        assert_eq!(at(&mut s, t0, 12, behind()), [Step::Suspend]);
    }

    #[test]
    fn levels_have_words_and_numbers() {
        assert_eq!(Level::Awake.word(), "awake");
        assert_eq!(Level::Suspended.number(), 1);
        assert_eq!(Level::Discarded.number(), 2);
        assert_eq!(Guard::KeepAwake.word(), "keep-awake");
    }
}
