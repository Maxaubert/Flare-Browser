//! The chats of the app and their list (docs/chat-plan.md, step 3): what one chat is, its row in the sidebar and in the
//! panel's "All chats", closing one, and the 30 days. The files are `chat_store.rs`'s, the runs `chat_glue.rs`'s.
//! A chat's title is the person's own words: never in a log.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use fb_agents::chat::{Attached, State};
use fb_agents::{Chat, End, Event, Picture};
use serde_json::{Value, json};
use slint::Model as _;

use crate::chat_cards::{self, Cards};
use crate::chat_files::Loose;
use crate::chat_glue::new_id;
use crate::chat_quick::{self, Key, News, Told};
use crate::chat_store::{self, Found, Head, KEEP, TITLE_MAX};
use crate::chat_tools::{self, Live, find_tool};
use crate::quick_agent::{Agent, DEFAULT, Pick};
use crate::shell::WinId;
use crate::{AgentRow, AppWindow, Ctl, agents, helper, library, with_app};

/// How many chats the sidebar has at rest.
const NEWEST: usize = 3;
/// How often the rows are looked at (their times go on by themselves).
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// A chat under way is saved this often, so that a crash costs little of it.
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// The second click that deletes comes in this time. Sooner it is a double click, which deletes nothing.
const SURE: std::ops::Range<Duration> = Duration::from_millis(400)..Duration::from_secs(4);
/// When the old ones are looked for: a while after the start, then daily.
/// (Windows may set a wrong clock right in the first minutes.)
const SWEEP_FIRST: Duration = Duration::from_secs(600);
/// The clock went on this much more or less than time did: it was set (ms).
const CLOCK_SET: i64 = 3_600_000;
const SWEEP_EVERY: Duration = Duration::from_secs(24 * 3600);

/// A message of the person's that waits for its tool.
#[derive(Debug, Clone, Default)]
pub struct Waits {
    pub id: String,
    pub text: String,
    /// It came from the quick bar, and nobody sees the chat.
    pub quick: bool,
    pub pictures: Vec<Picture>,
}

/// One chat.
#[derive(Default)]
pub struct One {
    pub id: String,
    /// Its number for the cards and the send dot, and what it owes the person outside the panel.
    pub key: Key,
    pub told: Told,
    pub head: Head,
    pub chat: Chat,
    /// Its messages are here (they are read when it is first opened).
    pub loaded: bool,
    loading: bool,
    /// They could not be read. Its file is left alone until they can: what is said meanwhile is saved then.
    pub broken: bool,
    /// The person wrote in it in this run.
    fresh: bool,
    /// When its state last changed (ms since 1970), and that a turn ended that the person has not seen.
    changed: i64,
    unseen: bool,
    unsaved: Option<Instant>,
    pub live: Option<Live>,
    /// A process is being started, first of all by reading what was said (`wait_read`); the messages that wait for it.
    pub starting: bool,
    pub wait_read: bool,
    pub waiting: Vec<Waits>,
    /// What it was started with, and a Stop that came before it ran.
    pub started_with: Pick,
    pub stop_asked: bool,
    /// The next message carries the copy of the chat for a new session.
    pub copy_due: bool,
    /// It went, and the tool has said nothing since.
    copy_sent: bool,
    /// Typed and not sent.
    pub draft: String,
    /// Attached and not sent, and why the last one was not taken.
    pub attach: Vec<Loose>,
    pub attach_note: String,
    pub attach_got: String,
    /// The pictures of the cards in its answers.
    pub cards: Cards,
    /// The start that events belong to.
    pub turn: u64,
    pub asked_at: HashMap<String, Instant>,
    pub quiet_since: Option<Instant>,
}

impl One {
    pub fn new(id: String, pick: &Pick) -> Self {
        Self {
            id,
            head: Head {
                pick: pick.clone(),
                tools: Some(Vec::new()),
                ..Head::default()
            },
            loaded: true,
            ..Self::default()
        }
    }

    /// When it was last used (ms since 1970): a message of the person's, or a change in this run.
    pub fn last(&self) -> i64 {
        self.head.used.max(self.changed)
    }

    /// The tool that runs in it, or is being started, if any.
    fn runs(&self) -> Option<Agent> {
        let starts = self.starting && !self.wait_read;
        let live = self.live.as_ref().map(|l| l.agent);
        live.or(starts.then_some(self.started_with.agent))
    }

    /// `agent` is not the tool that runs in it or has its session.
    pub fn other_tool(&self, agent: Agent) -> bool {
        self.runs().or(self.head.of).is_some_and(|a| a != agent)
    }

    /// Who speaks in it now, by name.
    pub fn speaker(&self) -> &'static str {
        self.runs().unwrap_or(self.head.pick.agent).name()
    }

    /// The process that runs changes to the model picked, if that is one of its own.
    pub fn live_model(&mut self) {
        let pick = &self.head.pick;
        if let Some(l) = &mut self.live
            && l.agent == pick.agent
            && pick.model != DEFAULT
        {
            l.run.model(&pick.model);
        }
    }

    /// The person's Stop, before the new session took a message: the copy goes again with the next one.
    pub fn stop_drops_copy(&mut self) {
        self.copy_due |= !self.head.begun;
    }

    /// The copy of the chat before the message `msg`, when the process that runs may not have it.
    pub fn copy_again(&mut self, msg: &str) -> String {
        let owed = std::mem::take(&mut self.head.owed);
        let due = std::mem::take(&mut self.copy_due) || owed;
        let due = due && (self.copy_sent || !self.head.begun || owed);
        let copy = due.then(|| chat_tools::before(&self.chat.items, msg));
        let copy = copy.flatten().unwrap_or_default();
        self.copy_sent |= !copy.is_empty();
        copy
    }

    /// The command `msg` goes to the tool alone: a copy that is due goes with the message after it.
    pub fn copy_later(&mut self, msg: &str) {
        let due = self.copy_due && (self.copy_sent || !self.head.begun);
        self.head.owed |= due && chat_tools::before(&self.chat.items, msg).is_some();
    }

    /// The next start begins a new session.
    pub fn forget_session(&mut self) {
        self.head.session.clear();
        (self.head.begun, self.head.of) = (false, None);
        (self.copy_due, self.copy_sent, self.head.owed) = (false, false, false);
    }

    /// Nothing was ever said in it: it is in no list and no file.
    pub fn empty(&self) -> bool {
        self.loaded && self.chat.items.is_empty()
    }

    /// In a turn, so that a glow may be its own.
    pub fn busy(&self) -> bool {
        self.chat.state() != State::Idle
    }

    /// A question went, and the others moved: a click under way must not say yes to one of them.
    pub fn ask_gone(&mut self, id: &str) {
        self.asked_at.remove(id);
        self.asks_moved();
    }

    pub fn asks_moved(&mut self) {
        self.asked_at.values_mut().for_each(|t| *t = Instant::now());
    }

    /// The person's message.
    pub fn said(&mut self, id: &str, text: &str, files: Vec<Attached>) {
        if self.head.title.is_empty() {
            let file = files.first().map_or("", |f| f.name.as_str());
            self.head.title = title(if text.trim().is_empty() { file } else { text });
        }
        self.chat.sent_with(id, text, files);
        self.changed = library::now_ms();
        self.head.used = self.head.used.max(self.changed);
        self.fresh = true;
        self.unseen = false;
    }

    /// [`One::apply`], and what it means for the cards and the send dot.
    pub fn apply_told(&mut self, e: Event) -> Vec<News> {
        let before = chat_quick::ended(self);
        // It may say better why the answer that just ended did not work.
        let closed = self.busy() && matches!(e, Event::Closed { .. });
        let took = match &e {
            Event::Took(m) => Some(m.clone()),
            _ => None,
        };
        self.apply(e);
        let mut news = Vec::new();
        if chat_quick::ended(self) != before || closed {
            let idle = self.chat.state() == State::Idle;
            news.extend(self.told.over(&self.chat, idle));
        }
        // Taken into a turn that runs, it ends the answer before it.
        news.extend(took.and_then(|m| self.told.took(&m)));
        news
    }

    pub fn apply(&mut self, e: Event) {
        let before = self.chat.state();
        match e {
            Event::Text(_) | Event::Step { .. } => self.copy_sent = false,
            // It said nothing to the message with the copy: it may never have got it (refused, or blocked by a hook).
            Event::TurnEnd(End::Done | End::Failed(_)) => self.copy_due |= self.copy_sent,
            _ => {}
        }
        let ended = matches!(e, Event::TurnEnd(_)) || matches!(e, Event::Closed { .. });
        self.chat.apply(e);
        self.unsaved.get_or_insert_with(Instant::now);
        let now = self.chat.state();
        if now != before {
            self.changed = library::now_ms();
            if ended && now == State::Idle {
                self.unseen = true;
            }
        }
    }

    /// Its row now, `now` in ms since 1970.
    /// Its name, empty before the first message.
    pub fn title(&self) -> &str {
        &self.head.title
    }

    fn row(&self, now: i64) -> Row {
        let state = self.chat.state();
        let since = |t: i64| Duration::from_millis(u64::try_from(now - t).unwrap_or(0));
        let word = match state {
            State::NeedsYou => "Needs you",
            State::Working => "Working",
            State::Idle if self.unseen => match self.chat.items.last() {
                Some(fb_agents::chat::Item::Answer {
                    end: Some(End::Failed(_)),
                    ..
                }) => "Did not work",
                _ => "Done",
            },
            State::Idle => "",
        };
        let line = if word.is_empty() {
            match agents::time_text(since(self.head.used)).as_str() {
                "now" => "Just now".to_string(),
                t => format!("{t} ago"),
            }
        } else {
            format!(
                "{word} \u{b7} {}",
                agents::time_text(since(self.changed.max(1)))
            )
        };
        Row {
            id: self.id.clone(),
            title: self.head.title.clone(),
            line,
            state,
            icon: self.head.pick.agent.index(),
            news: state != State::Idle || self.unseen,
            sure: false,
        }
    }
}

/// A chat's name: the first line of the first message that has words.
fn title(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty());
    helper::clean_text(line.unwrap_or("Chat"), TITLE_MAX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    title: String,
    line: String,
    pub state: State,
    /// The tool's.
    icon: i32,
    /// It works, needs the person, or ended with nobody looking.
    news: bool,
    /// Its delete button was clicked once.
    sure: bool,
}

/// The sidebar's rows of `all` (newest first): the newest three, and every one with news. The order is that of the
/// person's own messages, so an answer that ends moves no row under the mouse.
fn short(all: &[Row]) -> impl Iterator<Item = &Row> {
    all.iter()
        .enumerate()
        .filter(|(n, r)| *n < NEWEST || r.news)
        .map(|(_, r)| r)
}

/// The app's chats.
pub struct Chats {
    pub all: Vec<One>,
    /// The one in the panel.
    pub shown: String,
    /// The panel shows the list of all chats.
    pub listing: bool,
    /// The list was asked for on the disk.
    asked: bool,
    pub store: chat_store::Store,
    rows: Vec<Row>,
    model: Rc<slint::VecModel<AgentRow>>,
    looked: Option<Instant>,
    sure: Option<(String, Instant)>,
    sweep: Instant,
    /// The time and the clock at one moment.
    clock: (Instant, i64),
    /// Closed while their process was being started: the rest goes when that came.
    late: HashSet<String>,
    /// All that were deleted in this run: an answer of the disk's that is a moment old must not bring one back.
    dropped: HashSet<String>,
}

impl Chats {
    pub fn new(profile: &std::path::Path) -> Self {
        Self {
            all: Vec::new(),
            shown: String::new(),
            listing: false,
            asked: false,
            store: chat_store::Store::new(profile),
            rows: Vec::new(),
            model: Rc::default(),
            looked: None,
            sure: None,
            sweep: Instant::now() + SWEEP_FIRST,
            clock: (Instant::now(), library::now_ms()),
            late: HashSet::new(),
            dropped: HashSet::new(),
        }
    }

    pub fn get(&mut self, id: &str) -> Option<&mut One> {
        self.all.iter_mut().find(|c| c.id == id)
    }

    pub fn front(&self) -> Option<&One> {
        self.all.iter().find(|c| c.id == self.shown)
    }

    pub fn busy(&self) -> bool {
        self.all.iter().any(One::busy)
    }

    pub fn works(&self) -> bool {
        let mut all = self.all.iter();
        all.any(|c| c.chat.state() == State::Working)
    }

    /// How far the clock was set since the last call (ms; 0: it was not). Asked at each tick, so that a chat written
    /// before has the old clock's time, and one written after has not.
    fn clock_set(&mut self, now: i64) -> i64 {
        let (at, was) = self.clock;
        let by = now - was - i64::try_from(at.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.clock = (Instant::now(), now);
        if by.abs() < CLOCK_SET {
            return 0;
        }
        for c in self.all.iter_mut().filter(|c| c.fresh) {
            // Never later than now: a message after the clock was set has the new time already.
            c.head.used = (c.head.used + by).min(now);
            c.unsaved.get_or_insert_with(Instant::now);
        }
        by
    }

    fn save(&mut self, id: &str) {
        if let Some(c) = self.all.iter_mut().find(|c| c.id == id)
            && c.loaded
            && !c.empty()
        {
            c.unsaved = None;
            let text = chat_store::text(&c.head, &c.chat.items);
            self.store.save(id, text, |id| {
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(move |c| {
                        // The tick and the quit try again.
                        if let Some(c) = c.chat.chats.get(&id) {
                            c.unsaved.get_or_insert_with(Instant::now);
                        }
                    });
                });
            });
        }
    }

    /// Every row, newest first.
    fn look(&self) -> Vec<Row> {
        let now = library::now_ms();
        let sure = self.sure.as_ref();
        let sure = sure.filter(|(_, t)| t.elapsed() < SURE.end).map(|s| &s.0);
        let mut all: Vec<&One> = self.all.iter().filter(|c| !c.empty()).collect();
        all.sort_by(|a, b| b.head.used.cmp(&a.head.used).then(a.id.cmp(&b.id)));
        let rows = all.into_iter().map(|c| Row {
            sure: sure == Some(&c.id),
            ..c.row(now)
        });
        rows.collect()
    }

    fn draw(&self) {
        let new: Vec<AgentRow> = short(&self.rows)
            .map(|r| AgentRow {
                id: r.id.as_str().into(),
                window: 0,
                icon: r.icon,
                line1: r.title.as_str().into(),
                line2: if r.sure {
                    "Click again to delete".into()
                } else {
                    r.line.as_str().into()
                },
                needs: r.state == State::NeedsYou,
            })
            .collect();
        for (i, r) in new.iter().enumerate() {
            match self.model.row_data(i) {
                None => self.model.push(r.clone()),
                Some(old) if old != *r => self.model.set_row_data(i, r.clone()),
                Some(_) => {}
            }
        }
        while self.model.row_count() > new.len() {
            self.model.remove(self.model.row_count() - 1);
        }
    }

    /// What the page's list shows; null: it shows the chat.
    pub fn list(&self) -> Value {
        if !self.listing {
            return Value::Null;
        }
        let rows = self.rows.iter().map(|r| {
            json!({
                "id": r.id, "title": r.title, "line": r.line, "sure": r.sure, "on": r.id == self.shown,
                "needs": r.state == State::NeedsYou, "works": r.state == State::Working,
            })
        });
        rows.collect()
    }

    /// For the e2e state.
    pub fn facts(&self) -> Value {
        let rows = self.rows.iter().map(|r| {
            let run = self.all.iter().find(|c| c.id == r.id);
            let pid = run.and_then(|c| c.live.as_ref()).map(|l| l.run.pid());
            json!({"id": r.id, "title": r.title, "line": r.line, "sure": r.sure, "pid": pid})
        });
        json!({
            "rows": rows.collect::<Vec<_>>(), "shown": self.shown, "listing": self.listing,
            "side": self.model.iter().map(|r| r.line1.to_string()).collect::<Vec<_>>(),
        })
    }
}

impl Ctl {
    /// The chat in the panel; an empty one when there is none.
    pub(crate) fn chat_front(&mut self) -> Option<&mut One> {
        if self.chat.chats.front().is_none() {
            let id = new_id()?;
            let new = One::new(id.clone(), &self.chat.pick);
            self.chat.chats.all.push(new);
            self.chat.chats.shown = id;
        }
        let id = self.chat.chats.shown.clone();
        self.chat.chats.get(&id)
    }

    /// Puts chat `id` in the panel (not yet the panel in a window).
    pub(crate) fn chat_pick(&mut self, id: &str) {
        self.chat.chats.listing = false;
        self.chat_to(id);
    }

    pub(crate) fn chat_to(&mut self, id: &str) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        // Its questions were not on the screen: a click under way was for something else.
        c.asks_moved();
        c.unseen = false;
        self.chat.chats.shown = id.to_string();
        self.chat_load(id);
        self.chat_push(false);
        self.chat_hold();
        self.chat_look(true);
        self.write_state();
    }

    /// The plus: the one empty chat there is, or a new one. The others go on.
    pub(crate) fn chat_new(&mut self) {
        self.chat.chats.listing = false;
        self.chat_empty();
    }

    /// Reads the messages of chat `id`, unless they are here or on their way.
    pub(crate) fn chat_load(&mut self, id: &str) {
        let chats = &mut self.chat.chats;
        let Some(c) = chats.get(id) else { return };
        if c.loaded || std::mem::replace(&mut c.loading, true) {
            return;
        }
        let id = id.to_string();
        chats.store.then(move |p| {
            let r = chat_store::read(p, &id).map(|items| {
                let own = chat_store::own(p, &id);
                let cards = own.map(|d| chat_cards::kept(&d, &items));
                (items, cards.unwrap_or_default())
            });
            let _ = slint::invoke_from_event_loop(move || with_app(move |c| c.chat_read(&id, r)));
        });
    }

    pub(crate) fn chat_empty(&mut self) {
        let empty = self.chat.chats.all.iter().find(|c| c.empty());
        let id = empty.map(|c| c.id.clone()).unwrap_or_default();
        let pick = self.chat.pick.clone();
        self.chat.chats.shown = id.clone();
        if let Some(c) = self.chat_front()
            && c.draft.is_empty()
            && c.attach.is_empty()
        {
            c.head.pick = pick;
        }
        let id = self.chat.chats.shown.clone();
        self.chat_to(&id);
    }

    fn chat_read(&mut self, id: &str, r: Result<(Vec<fb_agents::chat::Item>, Cards), String>) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        c.loading = false;
        c.broken = r.is_err();
        let (items, cards) = match r {
            Ok(all) => all,
            Err(e) => {
                log::warn!("a chat could not be read: {e}");
                self.chat_start_read(id);
                return self.chat_push(false);
            }
        };
        // What was said since stands under it.
        c.chat.items.splice(0..0, items);
        c.cards.extend(cards);
        c.loaded = true;
        if c.unsaved.is_some() {
            self.chat.chats.save(id);
        }
        self.chat_start_read(id);
        self.chat_push(false);
        self.write_state();
    }

    /// The start that waited for what was said in chat `id` goes on.
    fn chat_start_read(&mut self, id: &str) {
        let c = self.chat.chats.get(id);
        if c.is_some_and(|c| std::mem::take(&mut c.wait_read)) {
            self.chat_start(id);
        }
    }

    /// Writes chat `id` now.
    pub(crate) fn chat_keep(&mut self, id: &str) {
        self.chat.chats.save(id);
        self.chat_look(true);
    }

    pub(crate) fn chat_seen(&self) -> bool {
        let Some(w) = self.chat.open_in else {
            return false;
        };
        let ui = if w == self.win_id {
            Some(&self.win)
        } else {
            self.parked.get(&w)
        };
        !self.chat.chats.listing
            && if self.e2e {
                self.shell.front() == w
            } else {
                ui.is_some_and(|ui| crate::quick_dot::in_front(ui.hwnd))
            }
    }

    /// Draws what changed in the list: now (`at_once`), or when the last look is old enough.
    pub(crate) fn chat_look(&mut self, at_once: bool) {
        if self.ending
            || (!at_once
                && self
                    .chat
                    .chats
                    .looked
                    .is_some_and(|t| t.elapsed() < LOOK_EVERY))
        {
            return;
        }
        let seen = self.chat_seen();
        let on = self.chat.on;
        let chats = &mut self.chat.chats;
        chats.looked = Some(Instant::now());
        let shown = chats.shown.clone();
        if seen && let Some(c) = chats.get(&shown) {
            c.unseen = false;
            let key = c.key.0;
            c.told.ask = c
                .chat
                .asks
                .first()
                .map(|a| a.id.clone())
                .unwrap_or_default();
            // That a message was not sent is said until the question it waits for is answered.
            let answered = c.chat.asks.is_empty();
            self.chat_cards_go(key, answered);
        }
        let chats = &mut self.chat.chats;
        let rows = if on { chats.look() } else { Vec::new() };
        if rows != chats.rows {
            chats.rows = rows;
            chats.draw();
            self.chat_push_list();
            self.write_state();
        }
        let chats = &self.chat.chats;
        let more = chats.rows.len() > chats.model.row_count();
        let wins = std::iter::once((self.win_id, &self.win));
        for (id, ui) in wins.chain(self.parked.iter().map(|(id, ui)| (*id, ui))) {
            if let Some(app) = ui.app.upgrade() {
                let here = self.chat.open_in == Some(id);
                let front = if here && !chats.listing {
                    shown.as_str()
                } else {
                    ""
                };
                app.set_chat_front(front.into());
                app.set_chats_more(more && !self.shell.private_window(id));
                app.set_chats_listing(here && chats.listing);
            }
        }
    }

    /// The list in a window that opens; a private one has none.
    pub(crate) fn chat_list_in(&self, app: &AppWindow, private: bool) {
        if !private {
            app.set_chats(slint::ModelRc::from(Rc::clone(&self.chat.chats.model)));
        }
    }

    /// A click on a chat's row: it opens in this window's panel; the one that is there already closes the panel.
    fn chat_clicked(&mut self, id: &str) {
        self.hide_tip();
        let chats = &self.chat.chats;
        if self.chat.open_at(self.win_id) && chats.shown == id && !chats.listing {
            return self.chat_toggle();
        }
        self.chat_pick(id);
        self.chat_open();
    }

    /// The row "All chats".
    fn chat_all(&mut self) {
        self.hide_tip();
        if self.chat.open_at(self.win_id) && self.chat.chats.listing {
            return self.chat_toggle();
        }
        self.chat.chats.listing = true;
        self.chat_open();
        self.chat_push_list();
        self.chat_look(true);
    }

    /// A chat's delete button: the second click deletes it, for good.
    pub(crate) fn chat_drop_click(&mut self, id: &str) {
        let sure = self.chat.chats.sure.take();
        match sure.filter(|(i, _)| i == id).map(|(_, t)| t) {
            Some(t) if SURE.contains(&t.elapsed()) => self.chat_delete(id),
            Some(t) if t.elapsed() < SURE.start => {
                self.chat.chats.sure = Some((id.to_string(), t));
            }
            _ => self.chat.chats.sure = Some((id.to_string(), Instant::now())),
        }
        self.chat_look(true);
    }

    /// Chat `id` goes: its process, our file, its folder and the tool's own copy.
    fn chat_delete(&mut self, id: &str) {
        let chats = &mut self.chat.chats;
        let Some(at) = chats.all.iter().position(|c| c.id == id) else {
            return;
        };
        let mut c = chats.all.remove(at);
        let key = c.key.0;
        let mut tools = c.head.tools.take();
        if let (Some(all), Some(a)) = (&mut tools, c.runs())
            && !all.contains(&a)
        {
            all.push(a);
        }
        chats.store.forget(id, tools);
        chats.dropped.insert(id.to_string());
        if c.starting && !c.wait_read {
            chats.late.insert(id.to_string());
        } else {
            self.chat_clean(id, c.live.take());
        }
        self.work_stop(crate::agent_work::Who::Term(key));
        self.chat_glow_off();
        self.chat_cards_go(key, true);
        self.chat_dot_over(c.told.win(), key);
        if self.chat.chats.shown == id {
            // The list, if it is up, stays as it is.
            self.chat_empty();
        }
        self.chat_push(false);
        self.chat_push_list();
        self.write_state();
    }

    /// A start that came for a chat that is gone, or that went on without it.
    pub(crate) fn chat_came_late(&mut self, id: &str, live: Option<Live>) {
        if let (Some(c), Some(l)) = (self.chat.chats.get(id), &live) {
            c.head.ran(l.agent);
        }
        if self.chat.chats.late.remove(id) {
            self.chat_clean(id, live);
        }
    }

    /// The slow rest, on the cleaner's thread, after the mark is on the disk.
    fn chat_clean(&self, id: &str, mut live: Option<Live>) {
        // That thread may be busy with another chat for a while, and this one must do no more.
        if let Some(l) = &mut live {
            l.kill();
        }
        let (id, stand_ins, e2e) = (id.to_string(), self.chat.stand_ins.clone(), self.e2e);
        self.chat.chats.store.clean_with(move |p| {
            if let Some(l) = live {
                l.end();
            }
            match chat_store::clean(p, &id, |a| find_tool(a, p, &stand_ins, e2e)) {
                Ok(()) => log::info!("a chat is deleted, with the tool's copy"),
                Err(e) => {
                    log::warn!("a chat is not wholly deleted yet, the next start tries again: {e}")
                }
            }
        });
    }

    /// Reads which chats there are, and goes on with those that are not wholly gone.
    pub(crate) fn chat_find(&mut self) {
        self.chat.chats.store.then(|p| {
            let f = chat_store::find(p, library::now_ms());
            let _ = slint::invoke_from_event_loop(move || with_app(move |c| c.chat_found(f)));
        });
    }

    fn chat_found(&mut self, f: Found) {
        if self.ending {
            return;
        }
        for (id, head) in f.chats {
            if self.chat.chats.get(&id).is_none() && !self.chat.chats.dropped.contains(&id) {
                self.chat.chats.all.push(One {
                    id,
                    head,
                    ..One::default()
                });
            }
        }
        for id in f.gone {
            if !self.chat.chats.dropped.contains(&id) {
                self.chat_clean(&id, None);
            }
        }
        self.chat_look(true);
        self.write_state();
    }

    /// Those with no message for 30 days go, bar the one in the open panel and any that works.
    pub(crate) fn chat_sweep(&mut self) {
        let old = library::now_ms() - KEEP.as_millis() as i64;
        let open = self.chat.open_in.map(|_| self.chat.chats.shown.clone());
        let all = self.chat.chats.all.iter();
        let ids: Vec<String> = all
            .filter(|c| {
                c.head.used < old && !c.empty() && !c.busy() && open.as_ref() != Some(&c.id)
            })
            .map(|c| c.id.clone())
            .collect();
        if !ids.is_empty() {
            log::info!("{} chats were not used for 30 days: they go", ids.len());
        }
        ids.iter().for_each(|id| self.chat_delete(id));
        self.chat_look(true);
    }

    /// The list's part of the tick.
    pub(crate) fn chat_list_tick(&mut self) {
        // The copy that waits hidden touches no file.
        if self.standby.is_some() || self.ending {
            return;
        }
        if !std::mem::replace(&mut self.chat.chats.asked, true) {
            if let Some(app) = self.win.app.upgrade() {
                self.chat_list_in(&app, self.shell.private());
            }
            self.chat_find();
        }
        self.chat_asks_wait();
        let by = self.chat.chats.clock_set(library::now_ms());
        if by != 0 {
            log::warn!(
                "the clock was set by {} h: no chat goes today",
                by / CLOCK_SET
            );
            self.chat.chats.sweep = Instant::now() + SWEEP_EVERY;
        }
        if !self.e2e && Instant::now() >= self.chat.chats.sweep {
            self.chat.chats.sweep = Instant::now() + SWEEP_EVERY;
            self.chat_find();
            self.chat_sweep();
        }
        let due = |c: &&One| c.unsaved.is_some_and(|t| t.elapsed() > SAVE_EVERY);
        let ids = self.chat.chats.all.iter().filter(due);
        let ids: Vec<String> = ids.map(|c| c.id.clone()).collect();
        for id in &ids {
            let c = self.chat.chats.get(id);
            if let Some(c) = c.filter(|c| !c.loaded) {
                // What was said in one that could not be read waits until it can.
                c.unsaved = Some(Instant::now());
                self.chat_load(id);
            } else {
                self.chat.chats.save(id);
            }
        }
        self.chat_look(false);
    }

    /// Every process ends and every chat is written (the quit, or the switch off).
    pub(crate) fn chat_end_all(&mut self) {
        for c in &mut self.chat.chats.all {
            if c.busy() {
                c.apply(Event::TurnEnd(End::Stopped));
                c.apply(Event::Closed { error: None });
                c.unseen = false;
            }
            c.turn = 0;
            c.live = None;
            c.waiting.clear();
            c.asked_at.clear();
            c.told = Told::default();
            (c.starting, c.wait_read, c.stop_asked) = (false, false, false);
        }
        let ids = self.chat.chats.all.iter().filter(|c| c.unsaved.is_some());
        let ids: Vec<String> = ids.map(|c| c.id.clone()).collect();
        ids.iter().for_each(|id| self.chat.chats.save(id));
    }
}

pub fn wire(app: &AppWindow, win: WinId) {
    app.on_chat_row(move |id| crate::with_win(win, move |c| c.chat_clicked(&id)));
    app.on_chat_drop(move |id| crate::with_win(win, move |c| c.chat_drop_click(&id)));
    app.on_chats_all(move || crate::with_win(win, Ctl::chat_all));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn chat(id: &str, used: i64) -> One {
        let mut c = One::new(id.into(), &Pick::default());
        c.said("1", &format!("chat {id}"), Vec::new());
        c.apply(Event::Took("1".into()));
        c.apply(Event::TurnEnd(End::Done));
        c.head.used = used;
        c.changed = used;
        c
    }

    #[test]
    fn a_stop_does_not_lose_the_copy_for_the_new_tool() {
        let mut c = chat("a", MIN);
        c.forget_session();
        c.said("2", "Go on", Vec::new());
        assert_eq!(c.copy_again("2"), "", "its start sends it");
        c.stop_drops_copy();
        c.said("3", "Again", Vec::new());
        assert!(c.copy_again("3").contains("chat a"));
        assert_eq!(c.copy_again("3"), "", "once");
        // Taken, and refused: nothing says that the tool has it.
        c.head.begun = true;
        c.apply(Event::TurnEnd(End::Failed("no".into())));
        assert!(c.copy_again("3").contains("chat a"));
        c.apply(Event::Text("Yes".into()));
        c.apply(Event::TurnEnd(End::Done));
        assert_eq!(c.copy_again("3"), "", "it answered");
        // It had taken and read the message with the copy when the Stop came.
        c.head.begun = false;
        c.stop_drops_copy();
        c.head.begun = true;
        assert_eq!(c.copy_again("3"), "");
        c.stop_drops_copy();
        assert!(!c.copy_due);
    }

    #[test]
    fn a_row_says_what_the_chat_does() {
        let mut c = chat("a", MIN);
        assert_eq!(c.row(3 * MIN).line, "Done \u{b7} 2 min");
        c.unseen = false;
        assert_eq!(c.row(3 * MIN).line, "2 min ago");
        assert_eq!(c.row(MIN).line, "Just now");
        // A clock that was set back.
        assert_eq!(c.row(0).line, "Just now");
        c.said("2", "more", Vec::new());
        assert!(c.row(library::now_ms()).line.starts_with("Working"));
        assert_eq!(c.head.title, "chat a", "the first message names it");
        c.apply(Event::Closed {
            error: Some("x".into()),
        });
        assert!(c.row(library::now_ms()).line.starts_with("Did not work"));
    }

    #[test]
    fn a_copy_that_a_command_cannot_carry_goes_with_the_next_message() {
        let mut c = chat("a", MIN);
        // Another tool goes on with it, and the first thing is a command.
        c.forget_session();
        c.copy_due = true;
        c.said("2", "/compact", Vec::new());
        c.copy_later("2");
        // The new session took the command: it has begun, and still knows nothing of the chat.
        c.head.begun = true;
        c.apply(Event::Took("2".into()));
        c.apply(Event::Text("Done".into()));
        c.apply(Event::TurnEnd(End::Done));
        c.said("3", "Go on", Vec::new());
        assert!(c.copy_again("3").contains("chat a"));
        c.apply(Event::Took("3".into()));
        c.apply(Event::Text("Yes".into()));
        c.said("4", "And?", Vec::new());
        assert_eq!(c.copy_again("4"), "");
        // Nothing was said before it: nothing is owed.
        let mut c = One::new("b".into(), &Pick::default());
        c.copy_due = true;
        c.said("1", "/compact", Vec::new());
        c.copy_later("1");
        c.head.begun = true;
        c.copy_due = false;
        c.said("2", "Hi", Vec::new());
        assert_eq!(c.copy_again("2"), "");
    }

    #[test]
    fn a_clock_that_is_set_makes_no_chat_old() {
        let d = tempfile::tempdir().unwrap();
        let mut chats = Chats::new(d.path());
        chats.all = vec![chat("a", 5), chat("b", 5)];
        chats.all[1].fresh = false;
        let now = library::now_ms();
        assert_eq!(chats.clock_set(now), 0);
        let year = 365 * 24 * CLOCK_SET;
        let by = chats.clock_set(now + year);
        assert!((by - year).abs() < MIN);
        // The one written in this run has the old clock's time, the other one its own.
        let used = (chats.all[0].head.used, chats.all[1].head.used);
        assert_eq!(used, (5 + by, 5));
        assert_eq!(chats.clock_set(now + year), 0, "said once");
        chats.all[0].head.used = now + 2 * year - 7;
        chats.clock_set(now + 2 * year);
        assert_eq!(
            chats.all[0].head.used,
            now + 2 * year,
            "never in the future"
        );
    }

    #[test]
    fn a_chat_that_could_not_be_read_keeps_its_file() {
        let d = tempfile::tempdir().unwrap();
        let mut chats = Chats::new(d.path());
        let mut c = chat("a", 5);
        (c.loaded, c.broken) = (false, true);
        c.unsaved = Some(Instant::now());
        chats.all = vec![c];
        chats.save("a");
        assert!(chats.all[0].unsaved.is_some(), "still to be saved");
    }

    #[test]
    fn the_sidebar_has_the_newest_and_those_that_work() {
        let d = tempfile::tempdir().unwrap();
        let mut chats = Chats::new(d.path());
        chats.all = (1..=6).map(|n| chat(&n.to_string(), n * MIN)).collect();
        chats.all.iter_mut().for_each(|c| c.unseen = false);
        chats.all.push(One::new("empty".into(), &Pick::default()));
        chats.get("2").unwrap().chat.sent("x", "go on");
        let rows = chats.look();
        let ids = |r: &mut dyn Iterator<Item = &Row>| r.map(|r| r.id.clone()).collect::<String>();
        assert_eq!(ids(&mut rows.iter()), "654321");
        assert_eq!(ids(&mut short(&rows)), "6542");
    }

    #[test]
    fn another_tool_is_one_that_neither_runs_nor_has_the_session() {
        let mut c = chat("a", 5);
        assert!(!c.other_tool(Agent::Codex), "no tool has it");
        c.head.of = Some(Agent::Claude);
        assert!(c.other_tool(Agent::Codex) && !c.other_tool(Agent::Claude));
        c.head.pick.agent = Agent::Codex;
        assert_eq!(c.speaker(), "Codex");
        // One that is being started speaks until the next message.
        c.starting = true;
        assert_eq!(c.speaker(), "Claude");
        c.head.ran(Agent::Claude);
        c.head.ran(Agent::Claude);
        c.forget_session();
        assert_eq!((c.head.of, c.head.tools), (None, Some(vec![Agent::Claude])));
    }

    #[test]
    fn a_title_is_one_short_line() {
        assert_eq!(
            title("\n  Find me\ta charger \nplease"),
            "Find me a charger"
        );
        assert!(title(&"x".repeat(500)).chars().count() <= TITLE_MAX + 3);
    }
}
