//! Tab sleeping.

use super::*;

/// A scroll read that does not come back within this goes on without it (a hung page still sleeps).
pub const SCROLL_READ_TIMEOUT: Duration = Duration::from_secs(2);

/// The script that reads a page's scroll position (its answer: `[x, y]`).
pub(super) const SCROLL_READ: &str = "[window.scrollX, window.scrollY]";

/// A scroll read under way before a step of a tab's sleep.
#[derive(Clone, Debug)]
pub(super) struct ScrollRead {
    tab: String,
    step: Step,
    at: Instant,
    /// The person asked ("Sleep now"): the rules that keep a tab awake do not apply, only front and download.
    manual: bool,
}

/// A scroll read's answer (`[x, y]`, the engine's JSON) as two finite numbers that are not both 0.
pub(super) fn scroll_of(json: &str) -> Option<(f64, f64)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let (x, y) = (v.get(0)?.as_f64()?, v.get(1)?.as_f64()?);
    (x.is_finite() && y.is_finite() && (x != 0.0 || y != 0.0)).then_some((x, y))
}

impl Shell {
    /// The tab `id` sleeps (no view yet).
    pub fn is_asleep(&self, id: &str) -> bool {
        self.asleep.contains(id)
    }

    /// How deep the tab `id` sleeps.
    pub fn sleep_level(&self, id: &str) -> Level {
        if self.asleep.contains(id) {
            Level::Discarded
        } else if self.suspended.contains(id) {
            Level::Suspended
        } else {
            Level::Awake
        }
    }

    /// The person keeps the tab `id` awake.
    pub fn kept_awake(&self, id: &str) -> bool {
        self.keep_awake.contains(id)
    }

    /// The tab `id`'s page plays sound.
    pub fn playing(&self, id: &str) -> bool {
        self.audio.contains(id)
    }

    /// When tabs sleep.
    pub fn sleep_config(&self) -> &SleepConfig {
        self.sleeper.config()
    }

    /// Why the tab `id` does not sleep now (None: it may).
    pub fn sleep_guard(&self, id: &str) -> Option<fb_tabs::sleep::Guard> {
        let f = self.sleep_facts(id)?;
        fb_tabs::sleep::guard(self.sleeper.config(), &f)
    }

    // ---- tab sleeping ----

    /// What the shell knows of the tab `id` for its sleep (None: no such tab).
    fn sleep_facts(&self, id: &str) -> Option<TabFacts> {
        let t = self.win.tabs.get_any(id)?;
        let page = self.pages.get(id)?;
        Some(TabFacts {
            front: self.active() == Some(id),
            shown: self.is_visible(id),
            // A floating video plays on in its own window, silent or paused too.
            audio: self.audio.contains(id) || self.floats(id),
            call: self.perms.in_call(id),
            downloading: self.downloading(id),
            keep_awake: self.keep_awake.contains(id) || self.working.contains(id),
            pinned: t.pinned,
            busy: self.busy(id, page, true),
            viewless: !self.has_view(id),
            // What a private tab holds (its form, its place) has nowhere to be kept, and its view may be the last that keeps
            // the private windows signed in.
            stays: is_private(id),
        })
    }

    /// A download from the tab `id` is under way (or paused).
    fn downloading(&self, id: &str) -> bool {
        self.download_tabs.iter().any(|(engine, tab)| {
            tab == id
                && self
                    .downloads
                    .items()
                    .iter()
                    .any(|i| i.engine == Some(*engine) && i.status.active())
        })
    }

    /// Nothing to put to sleep now: no ready view yet (a page whose process ended is not waited for: level 2
    /// frees its dead view), loading, or held for the extensions or (`menu`) by the tab menu open on it.
    pub(super) fn busy(&self, id: &str, page: &PageState, menu: bool) -> bool {
        let held = self.hold_tab.as_deref() == Some(id)
            || self.ext_tab.as_deref() == Some(id)
            || self.win.ext_popup.as_ref().is_some_and(|(t, _, _)| t == id)
            || (menu && self.win.menu.as_deref() == Some(id))
            // A question or a camera, microphone, location or clipboard grant: the page stays as it is.
            || self.perms.holds(id);
        (!page.ready && page.failed.is_none()) || page.loading || held
    }

    /// The tab menu's "Sleep now" can act on the tab `id` now (see [`Shell::sleep_now`]).
    pub(super) fn can_sleep_now(&self, id: &str) -> bool {
        !self.is_visible(id)
            && !self.working.contains(id)
            && !is_private(id)
            && self.has_view(id)
            && !self.downloading(id)
            && self.pages.get(id).is_some_and(|p| !self.busy(id, p, false))
    }

    /// Looks at the idle clocks: tabs that are due go a level deeper. Reads that did not come back in time go
    /// on without the scroll position. True when what the window shows changed.
    pub(super) fn sleep_tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        let late: Vec<u64> = self
            .scroll_reads
            .iter()
            .filter(|(_, r)| now.saturating_duration_since(r.at) >= SCROLL_READ_TIMEOUT)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            if let Some(r) = self.scroll_reads.remove(&id) {
                log::info!("a sleeping tab's scroll position did not come: it sleeps without it");
                changed |= self
                    .in_window_of(&r.tab, |s| s.sleep_step(&r, None))
                    .unwrap_or(false);
            }
        }
        // Every window's tabs: the clocks are the app's.
        let back = self.win_id;
        let mut facts: Vec<(String, TabFacts)> = Vec::new();
        for win in self.windows() {
            if self.select(win) {
                for id in self.win.tabs.all_ids() {
                    if let Some(f) = self.sleep_facts(&id) {
                        facts.push((id, f));
                    }
                }
            }
        }
        self.select(back);
        let steps = self
            .sleeper
            .tick(now, facts.iter().map(|(id, f)| (id.as_str(), *f)));
        for (id, step) in steps {
            changed |= self
                .in_window_of(&id, |s| s.begin_sleep(&id, step, now, false))
                .unwrap_or(false);
        }
        changed
    }

    /// Starts a step of the tab `id`'s sleep: its scroll position is read first, then [`Shell::sleep_step`]. A
    /// suspended tab is not read (the read would wake it): it already has the position read before level 1. A
    /// manual ask takes over a read under way for the tab. True when what the window shows changed.
    fn begin_sleep(&mut self, id: &str, step: Step, now: Instant, manual: bool) -> bool {
        if let Some(r) = self.scroll_reads.values_mut().find(|r| r.tab == id) {
            if manual {
                r.step = Step::Discard;
                r.manual = true;
            }
            return false;
        }
        let r = ScrollRead {
            tab: id.to_string(),
            step,
            at: now,
            manual,
        };
        if self.suspended.contains(id) {
            return match step {
                // Already at level 1 (asked again after a menu held it, say): nothing to do.
                Step::Suspend => {
                    self.sleeper.suspend_asked(id);
                    false
                }
                Step::Discard => {
                    let xy = self.scroll.get(id).copied();
                    self.sleep_step(&r, xy)
                }
            };
        }
        self.own_seq += 1;
        let script = self.own_seq;
        self.scroll_reads.insert(script, r);
        self.web.run_quiet_script(id, script, SCROLL_READ);
        false
    }

    /// The answer of one of the shell's own scripts: a scroll read goes on to its step.
    pub(super) fn own_answer(&mut self, id: u64, result: &Result<String, String>) {
        if self.video_answer(id, result) {
            return;
        }
        let Some(r) = self.scroll_reads.remove(&id) else {
            // A scroll put back answers too: nothing to do.
            return;
        };
        let xy = result.as_ref().ok().and_then(|j| scroll_of(j));
        self.in_window_of(&r.tab, |s| s.sleep_step(&r, xy));
    }

    /// Takes the tab a level deeper now, with the scroll position `xy` just read (None: at the top, or not known),
    /// unless something keeps it awake since the step was decided. True when what the window shows changed.
    fn sleep_step(&mut self, r: &ScrollRead, xy: Option<(f64, f64)>) -> bool {
        let id = r.tab.as_str();
        let (Some(f), Some(page)) = (self.sleep_facts(id), self.pages.get(id)) else {
            return false;
        };
        if f.viewless || f.front || f.shown || f.downloading {
            return false;
        }
        if r.manual {
            // The person asked: only a page that is not there yet, loads, or is held for the extensions stays
            // (the menu they asked from may still be open on it).
            if self.busy(id, page, false) {
                return false;
            }
        } else if fb_tabs::sleep::guard(self.sleeper.config(), &f).is_some() {
            // Busy counts too: a page that began to load during the read keeps its navigation.
            return false;
        }
        match r.step {
            Step::Suspend => {
                // The position counts only while the page stays at level 1.
                match xy {
                    Some(xy) => self.scroll.insert(id.to_string(), xy),
                    None => self.scroll.remove(id),
                };
                self.sleeper.suspend_asked(id);
                self.web.suspend(id);
                false
            }
            Step::Discard => self.discard(id, xy),
        }
    }

    /// Level 2: the tab's view is closed; its address, title, icon and scroll position `xy` stay, and it wakes as a
    /// restored tab does (on its first click). True when it had a view.
    pub(super) fn discard(&mut self, id: &str, xy: Option<(f64, f64)>) -> bool {
        if !self.has_view(id) || self.is_visible(id) {
            return false;
        }
        self.web.close(id);
        self.win.shown.remove(id);
        // Its page goes, and its full screen with it.
        if self.win.full.as_deref() == Some(id) {
            self.win.full = None;
        }
        self.placed.remove(id);
        self.asleep.insert(id.to_string());
        self.suspended.remove(id);
        self.scroll.remove(id);
        self.audio.remove(id);
        self.forget_media(id);
        if let Some(p) = self.pages.get_mut(id) {
            p.back_to_committed();
            // Its next load comes back to a page already in the history: not a visit.
            p.visited = p.url.clone();
            p.ready = false;
            p.loading = false;
            p.wait = None;
            p.late_reload = None;
            p.issues = Default::default();
            match xy {
                Some((x, y)) => self.restore.insert(id.to_string(), (p.url.clone(), x, y)),
                None => self.restore.remove(id),
            };
        }
        log::info!("a tab behind sleeps (level 2): its view is closed");
        true
    }

    /// The tab `id` is awake now (fronted, kept awake, loading, its page woken by a call, gone or made again): it
    /// leaves level 1, the position read for it goes, and its idle clock starts again. True when it was at level 1
    /// (the caller wakes the page when that is still to do).
    pub(super) fn woke_from_level_1(&mut self, id: &str) -> bool {
        self.scroll.remove(id);
        self.sleeper.woke(id);
        self.suspended.remove(id)
    }

    /// The tab menu's "Sleep now": a tab behind goes to level 2 at once, even one a rule keeps awake (the person
    /// asked). The front tab, or one with a download under way, stays (the menu does not offer it).
    pub fn sleep_now(&mut self, id: &str, now: Instant) {
        if !self.can_sleep_now(id) {
            return;
        }
        self.begin_sleep(id, Step::Discard, now, true);
    }

    /// The tab menu's "Keep awake": the tab never sleeps (a suspended one wakes), or may sleep again.
    pub fn toggle_keep_awake(&mut self, id: &str) {
        // A page tab never sleeps: no mark on its row (review, 2026-12-12).
        if self.win.tabs.get(id).is_none() || self.app_page_of(id).is_some() {
            return;
        }
        if self.keep_awake.remove(id) {
            return;
        }
        self.keep_awake.insert(id.to_string());
        if self.woke_from_level_1(id) {
            self.web.resume(id);
        }
    }

    /// A closed tab's sleep state goes.
    pub(super) fn forget_sleep(&mut self, id: &str) {
        self.zoom_late.remove(id);
        self.wheeled.remove(id);
        self.suspended.remove(id);
        self.keep_awake.remove(id);
        self.audio.remove(id);
        self.forget_media(id);
        self.scroll.remove(id);
        self.restore.remove(id);
        self.scroll_reads.retain(|_, r| r.tab != id);
        self.video_asks.retain(|_, (t, _)| t != id);
        self.videos.remove(id);
        self.download_tabs.retain(|_, t| t != id);
    }
}
