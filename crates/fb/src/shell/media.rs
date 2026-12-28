//! What plays: the now playing card in the sidebar and the floating video (docs/now-playing.md).
//!
//! A tab whose page makes sound is followed; the page is asked about its player only then (`media_script.rs`), and
//! never when nothing plays. It is asked in an isolated world of the app's own, so its scripts cannot change what is
//! answered. The small window of a floating video is the engine's own (its picture in picture). The
//! engine says nothing when that window closes, so a floating tab is read every [`LOOK`].

use super::*;
use serde_json::Value;

use crate::act_web;
use crate::media_script::{self, Facts, SKIP, Verb};

/// How long a page must sound before the card shows: a message's ding never does.
pub(super) const SETTLE: Duration = Duration::from_secs(3);
/// How long the card waits for the page's first answer after that: it comes with its buttons, and does not grow.
pub(super) const FIRST_ANSWER: Duration = Duration::from_secs(1);
/// How often a page is read that floats, or whose sound and player do not agree (a quiet passage).
pub(super) const LOOK: Duration = Duration::from_secs(2);
/// The same for a page whose player cannot be reached (it seldom changes), and for one that did not answer.
pub(super) const FAR_LOOK: Duration = Duration::from_secs(30);
/// How long the card of a player that is not heard stays (paused, or playing without a sound), and of a page that went
/// quiet with no player to be found.
pub(super) const PAUSED_KEEP: Duration = Duration::from_secs(5 * 60);
pub(super) const QUIET_KEEP: Duration = Duration::from_secs(10);
/// A question not answered within this is given up.
pub(super) const ASK_FOR: Duration = Duration::from_secs(10);

/// A followed tab.
#[derive(Clone, Debug)]
pub(super) struct Media {
    /// Its page sounds now, or stopped, since then.
    sound: bool,
    since: Instant,
    /// Whether it sounded, played and floated at the last look, and since when that is so.
    state: (bool, bool, bool),
    same_since: Instant,
    /// It sounded for [`SETTLE`], or floated: it may have the card.
    settled: bool,
    /// The player as the page said last, and whether it is the one that is heard (a player in another site's frame
    /// cannot be reached).
    facts: Option<Facts>,
    reached: bool,
    /// The document it was asked on last, and whether that is a new one nothing is known of yet.
    doc: u64,
    moved: bool,
    /// When it was asked last (None: it is to be asked now).
    looked: Option<Instant>,
    /// It did not answer the last time.
    missed: bool,
    /// The order in which the tabs began to play.
    order: u64,
}

impl Media {
    fn floating(&self) -> bool {
        self.facts.is_some_and(|f| f.floating)
    }

    /// The player the card's buttons work on.
    fn player(&self) -> Option<Facts> {
        self.facts.filter(|f| f.found && self.reached)
    }

    fn playing(&self) -> bool {
        self.player().map_or(self.sound, |f| !f.paused)
    }
}

/// What is wanted of a page, and from where.
#[derive(Clone, Debug)]
struct Want {
    verb: Verb,
    /// The window the person asked in.
    win: WinId,
    /// Asked by the key: when nothing here can float (or floats any more), this tab's video is next.
    key: bool,
    next: Option<String>,
}

/// Where a question is: the page's main frame, the app's world in it, then the script itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Tree,
    World,
    /// `known`: in a world made for an earlier question.
    Eval {
        known: bool,
    },
}

/// A question to a page under way.
#[derive(Clone, Debug)]
pub(super) struct MediaAsk {
    tab: String,
    want: Want,
    step: Step,
    doc: u64,
    at: Instant,
}

/// The now playing card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NowPlaying {
    pub tab: String,
    pub title: String,
    pub site: String,
    pub playing: bool,
    /// The page's player can be played and paused from here.
    pub controls: bool,
    pub skip: bool,
    pub can_float: bool,
    pub floating: bool,
}

/// The card's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAct {
    Toggle,
    Back,
    Forward,
    /// To the tab.
    Jump,
    /// Floats the video, or puts it back.
    Float,
    /// Takes the card away.
    Dismiss,
}

impl MediaAct {
    pub fn of_index(i: i32) -> Option<Self> {
        Some(match i {
            0 => MediaAct::Toggle,
            1 => MediaAct::Back,
            2 => MediaAct::Forward,
            3 => MediaAct::Jump,
            4 => MediaAct::Float,
            5 => MediaAct::Dismiss,
            _ => return None,
        })
    }
}

impl Shell {
    /// Whether a video really floats (false under `--e2e` on the person's own desktop: the engine's window would show
    /// on the screen).
    pub fn set_float_real(&mut self, real: bool) {
        self.float_real = real;
    }

    /// The tab `id` is a web page of some window's list whose page can be asked. Never a suspended one: the question
    /// would wake it.
    pub(super) fn media_tab(&self, id: &str) -> bool {
        let listed = std::iter::once(&self.win)
            .chain(self.parked.values())
            .any(|w| w.tabs.get_any(id).is_some());
        listed
            && self.has_view(id)
            && !self.suspended.contains(id)
            && !self.ntp_on.contains_key(id)
            && self.pages.get(id).is_some_and(|p| recordable(&p.committed))
    }

    /// The tab's video floats.
    pub(super) fn floats(&self, id: &str) -> bool {
        self.media.get(id).is_some_and(Media::floating)
    }

    /// The tab is not followed any more.
    pub(super) fn forget_media(&mut self, id: &str) {
        self.media.remove(id);
        self.media_worlds.remove(id);
        self.media_asks.retain(|_, a| a.tab != id);
    }

    /// Looks at what plays. True when a card changed.
    pub(super) fn media_tick(&mut self, now: Instant) -> bool {
        if self.audio.is_empty() && self.media.is_empty() && self.media_asks.is_empty() {
            return false;
        }
        let mut changed = false;
        let late: Vec<u64> = (self.media_asks.iter())
            .filter(|(_, a)| now.saturating_duration_since(a.at) >= ASK_FOR)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            if let Some(ask) = self.media_asks.remove(&id) {
                changed |= self.media_missed(&ask);
            }
        }
        for id in self.audio.iter().cloned().collect::<Vec<_>>() {
            if !self.media.contains_key(&id) && self.media_tab(&id) {
                self.follow(&id, now);
            }
        }
        let ids: Vec<String> = self.media.keys().cloned().collect();
        for id in ids {
            if !self.media_tab(&id) {
                self.forget_media(&id);
                changed = true;
                continue;
            }
            let sound = self.audio.contains(&id);
            let doc = self.doc_of(&id).unwrap_or(0);
            let next = self.media_order + 1;
            let Some(m) = self.media.get_mut(&id) else {
                continue;
            };
            if m.sound != sound {
                m.sound = sound;
                m.since = now;
                m.looked = None;
                if sound {
                    m.order = next;
                    self.media_order = next;
                }
            }
            if m.doc != doc {
                m.doc = doc;
                m.moved = true;
                m.looked = None;
            }
            if !m.settled {
                let lasted = now.saturating_duration_since(m.since);
                let answered = m.facts.is_some() || lasted >= SETTLE + FIRST_ANSWER;
                if !sound {
                    self.forget_media(&id);
                    continue;
                } else if lasted < SETTLE {
                    continue;
                } else if answered {
                    m.settled = true;
                    changed = true;
                } else {
                    if m.looked.is_none() {
                        self.media_ask(&id, Verb::Read, now);
                    }
                    continue;
                }
            }
            let state = (sound, m.playing(), m.floating());
            if m.state != state {
                m.state = state;
                m.same_since = now;
            }
            let player = m.player().filter(|f| !f.muted);
            let keep = if player.is_some() {
                PAUSED_KEEP
            } else {
                QUIET_KEEP
            };
            // A player that plays on with nothing to hear (a clip without a sound) has the card no longer than a pause.
            let over = now.saturating_duration_since(m.same_since) >= keep;
            if over && !sound && !m.floating() {
                self.forget_media(&id);
                changed = true;
                continue;
            }
            let every = if m.missed {
                Some(FAR_LOOK)
            } else if m.floating() || m.playing() != sound {
                Some(LOOK)
            } else {
                (sound && !m.reached).then_some(FAR_LOOK)
            };
            let due = m
                .looked
                .is_none_or(|at| every.is_some_and(|e| now.saturating_duration_since(at) >= e));
            if due {
                self.media_ask(&id, Verb::Read, now);
            }
        }
        changed
    }

    fn follow(&mut self, id: &str, now: Instant) {
        self.media_order += 1;
        self.media.insert(
            id.to_string(),
            Media {
                sound: self.audio.contains(id),
                since: now,
                state: (false, false, false),
                same_since: now,
                settled: false,
                facts: None,
                reached: true,
                doc: self.doc_of(id).unwrap_or(0),
                moved: false,
                looked: None,
                missed: false,
                order: self.media_order,
            },
        );
    }

    /// Asks the page of `id`, one question at a time; the person's own goes over a read under way.
    pub(super) fn media_ask(&mut self, id: &str, verb: Verb, now: Instant) {
        if verb == Verb::Read && self.media_asks.values().any(|a| a.tab == id) {
            return;
        }
        let want = Want {
            verb,
            win: self.win_id,
            key: false,
            next: None,
        };
        self.media_send(id, want, now);
    }

    fn media_send(&mut self, id: &str, want: Want, now: Instant) {
        let Some(doc) = self.doc_of(id).filter(|_| self.media_tab(id)) else {
            return;
        };
        if let Some(m) = self.media.get_mut(id) {
            m.looked = Some(now);
        }
        if want.verb.floats() && !self.float_real {
            self.float_wanted = Some(id.to_string());
            return;
        }
        self.media_asks
            .retain(|_, a| a.tab != id || a.want.verb != Verb::Read);
        self.media_count += 1;
        let ask = MediaAsk {
            tab: id.to_string(),
            want,
            step: Step::Tree,
            doc,
            at: now,
        };
        match self.media_worlds.get(id) {
            Some((d, context)) if *d == doc => self.media_eval(ask, *context, true),
            _ => self.media_call(ask, "Page.getFrameTree", "{}"),
        }
    }

    fn media_eval(&mut self, mut ask: MediaAsk, context: i64, known: bool) {
        ask.step = Step::Eval { known };
        let params = media_script::params(ask.want.verb, context);
        self.media_call(ask, "Runtime.evaluate", &params);
    }

    fn media_call(&mut self, ask: MediaAsk, method: &str, params: &str) {
        self.own_seq += 1;
        let tab = ask.tab.clone();
        let click = matches!(
            (ask.want.verb, ask.step),
            (Verb::Float { .. }, Step::Eval { .. })
        );
        self.media_asks.insert(self.own_seq, ask);
        if click {
            // What the page does with the click is not the person's doing.
            self.web.cdp_click(&tab, self.own_seq, method, params);
        } else {
            self.web.cdp(&tab, self.own_seq, method, params);
        }
    }

    /// The page did not say what it plays. True when the window says so.
    fn media_missed(&mut self, ask: &MediaAsk) -> bool {
        log::info!("a page did not say what it plays ({:?})", ask.step);
        if let Some(m) = self.media.get_mut(&ask.tab) {
            m.missed = true;
        }
        if ask.want.verb.floats() {
            self.said = Some((ask.want.win, Said::CannotFloat));
        }
        ask.want.verb.floats()
    }

    /// The answer `id` of a page. False when it is not one of the questions here.
    pub(super) fn media_answer(&mut self, id: u64, result: &Result<String, String>) -> bool {
        let Some(mut ask) = self.media_asks.remove(&id) else {
            return false;
        };
        // The document it was asked of is gone.
        if self.doc_of(&ask.tab) != Some(ask.doc) || !self.media_tab(&ask.tab) {
            return true;
        }
        let json = || -> Option<Value> { serde_json::from_str(result.as_ref().ok()?).ok() };
        match ask.step {
            Step::Tree => {
                if let Some(frame) = json().as_ref().and_then(act_web::main_frame) {
                    ask.step = Step::World;
                    let params = act_web::world_params(&frame).to_string();
                    self.media_call(ask, "Page.createIsolatedWorld", &params);
                    return true;
                }
            }
            Step::World => {
                if let Some(context) = json().as_ref().and_then(act_web::world_context) {
                    self.media_worlds
                        .insert(ask.tab.clone(), (ask.doc, context));
                    self.media_eval(ask, context, false);
                    return true;
                }
            }
            Step::Eval { known } => {
                if let Some(facts) = result.as_ref().ok().and_then(|a| media_script::parse(a)) {
                    self.media_said(&ask, facts);
                    return true;
                }
                self.media_worlds.remove(&ask.tab);
                // The world went with a document before this one: made anew. The script did not run there.
                if known && result.is_err() {
                    ask.step = Step::Tree;
                    self.media_call(ask, "Page.getFrameTree", "{}");
                    return true;
                }
            }
        }
        self.media_missed(&ask);
        // Nothing says any more that it floats.
        if let Some(f) = (self.media.get_mut(&ask.tab)).and_then(|m| m.facts.as_mut()) {
            f.floating = false;
        }
        true
    }

    /// The page's word for `ask`.
    fn media_said(&mut self, ask: &MediaAsk, facts: Facts) {
        let verb = ask.want.verb;
        if let Some(why) = facts.error.filter(|_| verb != Verb::Read) {
            log::info!("the player: {verb:?} was not done: {why}");
        }
        let now = Instant::now();
        if facts.floating && !self.media.contains_key(&ask.tab) {
            self.follow(&ask.tab, now);
        }
        if facts.floating && !self.floats(&ask.tab) {
            // The engine has one such window: the video that floated before is back in its page.
            for (tab, m) in &mut self.media {
                if *tab != ask.tab
                    && let Some(f) = &mut m.facts
                {
                    f.floating = false;
                }
            }
        }
        let known = self.media.get_mut(&ask.tab).is_none_or(|m| {
            let new = std::mem::take(&mut m.moved);
            !new || m.sound || facts.found
        });
        if !known {
            // The page went to another one that plays nothing.
            self.forget_media(&ask.tab);
        }
        if let Some(m) = self.media.get_mut(&ask.tab) {
            m.missed = false;
            match verb {
                Verb::CanFloat { .. } | Verb::Float { .. } | Verb::Back if !facts.found => {
                    // Nothing floats there; the player itself is read anew.
                    if let Some(f) = &mut m.facts {
                        f.floating = false;
                    }
                    m.looked = None;
                }
                _ => {
                    m.facts = Some(facts);
                    // While the page sounds, a player that does not is not the one that is heard.
                    if verb == Verb::Read && m.sound {
                        m.reached =
                            facts.floating || (facts.found && !facts.paused && !facts.muted);
                    } else if facts.floating {
                        m.reached = true;
                    }
                }
            }
            m.settled |= facts.floating;
        }
        let mut want = ask.want.clone();
        match verb {
            Verb::CanFloat { only_playing } if facts.found => {
                want.verb = Verb::Float { only_playing };
                self.media_send(&ask.tab, want, now);
            }
            Verb::CanFloat { .. } | Verb::Float { .. } if facts.error.is_some() => {
                match want.next.take().filter(|_| !facts.found) {
                    Some(next) => {
                        want.verb = Verb::CanFloat {
                            only_playing: false,
                        };
                        self.media_send(&next, want, now);
                    }
                    None => self.said = Some((want.win, Said::CannotFloat)),
                }
            }
            Verb::Float { .. } if facts.floating => self.end_full_of(&ask.tab),
            // The small window was closed a moment ago: the key means a new float, in the window it was pressed in.
            Verb::Back if want.key && !facts.found => {
                let back = self.win_id;
                if self.select(want.win) {
                    self.float_key();
                    self.select(back);
                }
            }
            _ => {}
        }
    }

    /// The video of `tab` floats: its page's full screen ends, in any window. Another tab's stays.
    fn end_full_of(&mut self, tab: &str) {
        let back = self.win_id;
        if self.window_of(tab).is_some_and(|w| self.select(w)) {
            if self.win.full.as_deref() == Some(tab) {
                self.end_full();
            }
            self.select(back);
        }
    }

    /// The followed tab the selected window's card is about: the floating one, else the one that began to play last,
    /// else the one paused last.
    fn media_shown(&self) -> Option<(&String, &Media)> {
        self.media
            .iter()
            .filter(|(id, m)| m.settled && self.win.tabs.get_any(id).is_some())
            .max_by_key(|(_, m)| {
                let playing = m.playing();
                let order = if playing { m.order } else { 0 };
                (m.floating(), playing, order, m.same_since)
            })
    }

    /// The selected window's card (None: nothing plays in its tabs).
    pub fn now_playing(&self) -> Option<NowPlaying> {
        let (id, m) = self.media_shown()?;
        let page = self.pages.get(id)?;
        let site = fb_web::url::host_label(&page.committed);
        let title = self.web_title(id);
        let player = m.player();
        Some(NowPlaying {
            tab: id.clone(),
            title: if title.is_empty() {
                site.clone()
            } else {
                title
            },
            site,
            playing: m.playing(),
            controls: player.is_some(),
            skip: player.is_some_and(|f| f.skip),
            can_float: player.is_some_and(|f| f.video || f.floating),
            floating: m.floating(),
        })
    }

    /// A button of the card.
    pub fn media_act(&mut self, act: MediaAct) -> Vec<UiAct> {
        let Some((id, floating)) = self.media_shown().map(|(id, m)| (id.clone(), m.floating()))
        else {
            return Vec::new();
        };
        let verb = match act {
            MediaAct::Jump => return self.go_to_tab(&id),
            MediaAct::Dismiss => {
                self.forget_media(&id);
                return Vec::new();
            }
            MediaAct::Toggle => Verb::Toggle,
            MediaAct::Back => Verb::Skip(-SKIP),
            MediaAct::Forward => Verb::Skip(SKIP),
            MediaAct::Float if floating => Verb::Back,
            MediaAct::Float => Verb::CanFloat {
                only_playing: false,
            },
        };
        self.media_ask(&id, verb, Instant::now());
        Vec::new()
    }

    /// Alt+V: the floating video of any window goes back into its page; with none, the front tab's playing video
    /// floats, else the card's. The tab in front never changes. When nothing can float, the window says so.
    pub(super) fn float_key(&mut self) {
        let now = Instant::now();
        let floating = self
            .media
            .iter()
            .find(|(_, m)| m.floating())
            .map(|(id, _)| id.clone());
        if let Some(id) = floating {
            let want = Want {
                verb: Verb::Back,
                win: self.win_id,
                key: true,
                next: None,
            };
            self.media_send(&id, want, now);
            return;
        }
        let card = self.media_shown().map(|(id, _)| id.clone());
        let front = self
            .active()
            .filter(|id| self.media_tab(id))
            .map(str::to_string);
        let (tab, next) = match (front, card) {
            (Some(f), Some(c)) if f != c => (f, Some(c)),
            (Some(t), _) | (None, Some(t)) => (t, None),
            (None, None) => {
                self.said = Some((self.win_id, Said::CannotFloat));
                return;
            }
        };
        let want = Want {
            verb: Verb::CanFloat {
                only_playing: next.is_some(),
            },
            win: self.win_id,
            key: true,
            next,
        };
        self.media_send(&tab, want, now);
    }

    /// What is followed, for the e2e.
    pub fn media_json(&self) -> serde_json::Value {
        let tabs: serde_json::Map<String, serde_json::Value> = self
            .media
            .iter()
            .map(|(id, m)| {
                let f = m.facts.unwrap_or_default();
                let v = serde_json::json!({
                    "sound": m.sound, "settled": m.settled, "reached": m.reached, "found": f.found,
                    "paused": f.paused, "muted": f.muted, "floating": f.floating,
                });
                (id.clone(), v)
            })
            .collect();
        let card = self.now_playing().map(|c| {
            serde_json::json!({
                "tab": c.tab, "title": c.title, "site": c.site, "playing": c.playing,
                "controls": c.controls, "skip": c.skip, "can_float": c.can_float,
                "floating": c.floating,
            })
        });
        serde_json::json!({
            "card": card, "tabs": tabs, "asks": self.media_count, "float_wanted": self.float_wanted,
        })
    }
}
