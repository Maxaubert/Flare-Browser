//! The chat beside the page (docs/chat-plan.md): chats with Claude Code, Codex or Antigravity, which run in the background
//! (`fb-agents`), in a panel at the window's right side. Its page is `chat_page.rs`, its view `shell/chat.rs`, the chats' list
//! `chat_list.rs`, what differs per tool `chat_tools.rs`.
//!
//! Each chat has a process of its own. It starts at the first message, not before, and ends after ten quiet minutes; the
//! next message resumes the same session. It runs in the chat's own folder in the profile and in a job of its own, so what
//! it started ends with it.
//! A chat that goes on with another tool gets a new process and session, and that one a shortened copy of what was said.
//! No text of the chat is ever logged.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fb_agents::chat::State;
use fb_agents::{End, Event, Lost, Reply};
use fb_web::WebEvent;
use fb_web::url::{Act, Phase, PhysRect, WebShow};
use fb_win::names;
use serde_json::{Value, json};

use crate::agent_work::Who;
use crate::chat_cards;
use crate::chat_files::{self, With, with_paths};
use crate::chat_list::{Chats, Waits};
use crate::chat_mic::Mic;
use crate::chat_offers::Offers;
use crate::chat_page::{self, Req, Sent};
use crate::chat_store::{self, is_id};
use crate::chat_tools::{self, Launch, Live, StandIns};
use crate::chat_voice;
use crate::quick_agent::{Agent, Model, Pick};
use crate::shell::{UiAct, WinId};
use crate::{AppWindow, Ctl, helper_host, settings_file, settings_writer, with_app, with_win};

pub const SETTINGS_KEY: &str = "chat";
/// The strip between the page and the chat: its width is dragged there.
const STRIP: f32 = 8.0;
const WIDTH: f32 = 440.0;
const WIDTH_MIN: f32 = 340.0;
const WIDTH_MAX: f32 = 760.0;
/// What the page keeps.
const PAGE_MIN: f32 = 360.0;
/// A yes this soon after its question came was a click or key already on its way.
pub const ANSWER_AFTER: Duration = Duration::from_millis(500);
/// How long a new view waits after one died, by how many did in a row; after the last the chat closes.
const VIEW_AGAIN: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(2),
    Duration::from_secs(8),
];
/// A view that listened this long was a good one.
const VIEW_GOOD: Duration = Duration::from_secs(60);
/// A quiet process ends after this.
const QUIET: Duration = Duration::from_secs(600);
const UNREAD: &str =
    "The earlier messages of this chat could not be read just now. Open it again to try once more.";
/// The still is on the screen by then, and the view may go.
const STILL_DRAWN: Duration = Duration::from_millis(40);

#[derive(Default)]
struct Queue {
    events: Mutex<Vec<Event>>,
    asked: AtomicBool,
}

pub struct ChatUi {
    pub on: bool,
    /// The window it is open in, and the one its view is in.
    pub open_in: Option<WinId>,
    view_in: Option<WinId>,
    width: f32,
    /// The page is up and listens.
    pub ready: bool,
    want_keys: bool,
    has_keys: bool,
    phase: Phase,
    token: u64,
    placed: Option<PhysRect>,
    look: String,
    pub chats: Chats,
    sent: Sent,
    /// The list, as the page has it.
    sent_list: Value,
    /// The "/" menu: what the tools offer, and what the page has of it.
    pub offers: Offers,
    sent_offers: Value,
    /// What is attached and not sent, as the page has it.
    sent_files: Value,
    /// The cards whose pictures the page has.
    sent_cards: Vec<String>,
    /// The tool and model picked last: a new chat starts with them.
    pub pick: Pick,
    /// The tools this PC has, and Codex's and Antigravity's models (`None`: not looked for yet).
    pub tools: Option<Vec<Agent>>,
    pub codex: Option<Vec<Model>>,
    pub agy: Option<Vec<Model>>,
    /// Views that died in a row, when the last one began to listen, and when the next may come.
    view_fails: usize,
    ready_at: Option<Instant>,
    view_after: Option<Instant>,
    /// The number of the last start.
    turns: u64,
    pub stand_ins: StandIns,
    /// The person picked in the quick bar, and nothing went with that pick yet.
    pub bar_picked: bool,
    /// The answer that is read aloud, and how many were.
    pub voice: Option<chat_voice::Voice>,
    pub voices: u64,
    pub mic: Mic,
}

impl ChatUi {
    pub fn new(profile: &Path, e2e: bool) -> Self {
        let v = settings_file::read(&profile.join(names::SETTINGS_FILE)).get(SETTINGS_KEY);
        let agent = v["agent"].as_str().and_then(Agent::from_word);
        let pick = Pick {
            agent: agent.unwrap_or_default(),
            model: v["model"].as_str().unwrap_or_default().into(),
        };
        Self {
            // The normal way, unless the person turned it off. The tests turn it on themselves.
            on: v["on"].as_bool().unwrap_or(!e2e),
            open_in: None,
            view_in: None,
            width: v["width"]
                .as_f64()
                .map_or(WIDTH, |w| w as f32)
                .clamp(WIDTH_MIN, WIDTH_MAX),
            ready: false,
            want_keys: false,
            has_keys: false,
            phase: Phase::Hidden,
            token: 0,
            placed: None,
            look: String::new(),
            chats: Chats::new(profile),
            sent: Sent::default(),
            sent_list: Value::Null,
            offers: Offers::default(),
            sent_offers: Value::Null,
            sent_files: Value::Null,
            sent_cards: Vec::new(),
            pick: Some(pick).filter(chat_tools::fits).unwrap_or_default(),
            // Under the e2e nothing of the person's PC is looked at.
            tools: e2e.then(|| Agent::ALL.to_vec()),
            codex: None,
            // None is read under the e2e: the list the app has.
            agy: e2e.then(Vec::new),
            view_fails: 0,
            ready_at: None,
            view_after: None,
            turns: 0,
            stand_ins: StandIns::default(),
            bar_picked: false,
            voice: None,
            voices: 0,
            mic: Mic::default(),
        }
    }

    /// The width it takes of a content area `w` wide, its strip included.
    pub fn take(&self, w: f32) -> f32 {
        taken(self.width, w)
    }

    pub fn open_at(&self, win: WinId) -> bool {
        self.open_in == Some(win)
    }

    /// The person types in it.
    pub fn typing(&self, win: WinId) -> bool {
        self.open_at(win) && self.has_keys
    }

    pub fn facts(&self) -> Value {
        let c = self.chats.front();
        let pick = c.map_or(&self.pick, |c| &c.head.pick);
        json!({
            "on": self.on, "open": self.open_in.map(|w| w.0), "ready": self.ready, "keys": self.has_keys,
            "phase": format!("{:?}", self.phase), "model": pick.model, "agent": pick.agent.word(),
            "items": c.map_or(0, |c| c.chat.items.len()), "asks": c.map_or(0, |c| c.chat.asks.len()),
            "state": format!("{:?}", c.map_or(State::Idle, |c| c.chat.state())),
            "running": c.and_then(|c| c.live.as_ref()).map(|l| l.run.pid()),
            "mic": self.mic.page()["step"], "rect": self.placed.map(|r| [r.x, r.y, r.w, r.h]), "list": self.chats.facts(),
        })
    }
}

fn taken(width: f32, w: f32) -> f32 {
    let most = (w - PAGE_MIN).max(w / 2.0);
    (width + STRIP).min(most).max(0.0)
}

/// A random id in the form the tools want (a UUID of version 4).
pub fn new_id() -> Option<String> {
    let h = helper_host::new_token()?;
    Some(format!(
        "{}-{}-4{}-a{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..15],
        &h[15..18],
        &h[18..30]
    ))
}

impl Ctl {
    /// The Settings switch.
    pub(crate) fn chat_switch(&mut self) {
        self.chat.on = !self.chat.on;
        if !self.chat.on {
            let busy = self.chat.chats.busy();
            let all = self.chat.chats.all.iter();
            let all: Vec<_> = all.map(|c| (c.key.0, c.told.win())).collect();
            for (key, win) in all {
                self.work_stop(Who::Term(key));
                self.chat_cards_go(key, true);
                self.chat_dot_over(win, key);
            }
            self.chat_end();
            if busy {
                self.chat_glow_off();
            }
        }
        self.chat_look(true);
        self.chat_save();
        self.sync();
        self.sync_others_soon();
    }

    fn chat_save(&self) {
        let c = &self.chat;
        let v = json!({
            "on": c.on, "width": c.width.round(), "agent": c.pick.agent.word(), "model": c.pick.model,
        });
        let file = self.profile.join(names::SETTINGS_FILE);
        settings_writer::later(
            "the chat's settings",
            move || settings_file::update(&file, SETTINGS_KEY, v),
            |_, _| {},
        );
    }

    /// The toolbar's button: opens the chat in this window, or closes it.
    pub(crate) fn chat_toggle(&mut self) {
        if self.chat.open_at(self.win_id) {
            return self.chat_hide();
        }
        self.chat.chats.listing = false;
        self.chat_open();
    }

    /// Opens the panel in this window, with the keys.
    pub(crate) fn chat_open(&mut self) {
        if !self.chat.on || self.shell.private() || self.ending {
            return;
        }
        if self.chat.open_at(self.win_id) {
            self.chat.want_keys = true;
            return self.chat_keys();
        }
        let from = self.chat.open_in.replace(self.win_id);
        if self.chat.view_in != Some(self.win_id) {
            // Its view belongs to the other window: a new one, which gets the whole chat again.
            self.chat_drop_view();
        }
        // A tool that was installed meanwhile is in the list.
        self.picker_load();
        self.chat.want_keys = true;
        (self.chat.view_fails, self.chat.view_after) = (0, None);
        if from.is_some() {
            self.sync_others_soon();
        }
        self.sync();
        self.chat_keys();
        self.chat_look(true);
    }

    fn chat_hide(&mut self) {
        self.chat_hush();
        self.chat_mic_enough();
        self.chat.open_in = None;
        self.chat.has_keys = false;
        self.sync();
        self.chat_look(true);
        self.apply(vec![UiAct::FocusPage]);
    }

    fn chat_drop_view(&mut self) {
        self.chat_hush();
        self.chat_mic_enough();
        if self.chat.view_in.take().is_some() {
            self.shell.chat_close();
        }
        let c = &mut self.chat;
        (c.ready, c.has_keys, c.phase, c.placed) = (false, false, Phase::Hidden, None);
    }

    /// The window `id` goes: a view in it goes first. The chat itself lives on.
    pub(crate) fn chat_leaves(&mut self, id: WinId) {
        if self.chat.view_in == Some(id) {
            self.chat_drop_view();
        }
        if self.chat.open_in == Some(id) {
            self.chat.open_in = None;
        }
    }

    /// The tools and the view end (the quit, or the switch off). The chats stay, in their files.
    pub(crate) fn chat_end(&mut self) {
        self.chat.open_in = None;
        self.chat_mic_off();
        self.chat_drop_view();
        self.chat_end_all();
        if self.ending
            && !self
                .chat
                .chats
                .store
                .flush_within(settings_writer::CLOSE_WITHIN)
        {
            log::warn!("quit: the chats were not saved in time (left)");
        }
    }

    /// The chat's part of a sync: its room, its view, its look.
    pub(crate) fn sync_chat(&mut self, app: &AppWindow) {
        let win = self.win_id;
        let open = self.chat.open_at(win);
        app.set_chat_on(self.chat.on);
        app.set_show_chat(self.chat.on && !self.shell.private());
        if app.get_chat_open() != open {
            app.set_chat_open(open);
            self.layout_terminal();
        }
        if !open {
            if self.chat.view_in == Some(win) {
                self.chat_show(WebShow::Hidden, app);
            }
            return;
        }
        let at = chat_rect(app);
        let fits = at.w > 0 && at.h > 0;
        let may = self.chat.view_after.is_none_or(|t| Instant::now() >= t);
        if self.chat.view_in.is_none() && fits && may {
            let look = self.ntp_theme();
            let nonce = new_id().unwrap_or_default();
            self.shell
                .chat_make(&chat_page::document(&nonce, &look), at);
            (self.chat.view_in, self.chat.placed) = (Some(win), Some(at));
        }
        if fits && self.chat.placed != Some(at) {
            self.chat.placed = Some(at);
            self.shell.chat_place(at);
        }
        let want = if !fits || !self.chat.ready || app.get_setup_open() || self.crash_pending() {
            WebShow::Hidden
        } else if self.shell.chat_covered() {
            WebShow::Still
        } else {
            WebShow::Live
        };
        self.chat_show(want, app);
        self.chat_push(false);
    }

    fn chat_show(&mut self, want: WebShow, app: &AppWindow) {
        self.chat.token += 1;
        let (phase, acts) = fb_web::url::step(self.chat.phase, want, self.chat.token);
        self.chat.phase = phase;
        self.chat_acts(&acts, app);
    }

    fn chat_acts(&mut self, acts: &[Act], app: &AppWindow) {
        for a in acts {
            match a {
                Act::Show => self.shell.chat_visible(true),
                Act::Hide => {
                    self.shell.chat_visible(false);
                    crate::repaint_page_area(app);
                }
                Act::Capture(t) => {
                    let (win, t) = (self.win_id, *t);
                    self.shell.chat_still(t);
                    // A page that hangs never answers, and its view would stay over everything.
                    let most = Duration::from_millis(fb_web::url::CAPTURE_TIMEOUT_MS);
                    slint::Timer::single_shot(most, move || {
                        with_win(win, move |c| c.chat_still_came(t, None));
                    });
                }
                Act::DropStill => app.set_chat_still(slint::Image::default()),
            }
        }
    }

    /// The keys go to its field, once it can take them.
    fn chat_keys(&mut self) {
        if self.chat.ready
            && self.chat.phase == Phase::Live
            && std::mem::take(&mut self.chat.want_keys)
        {
            if self.real_focus {
                self.shell.chat_focus();
            }
            self.shell.chat_tell(r#"{"t":"focus"}"#);
        }
    }

    /// What the page lacks: the look, and what changed in the chat.
    pub(crate) fn chat_push(&mut self, all: bool) {
        self.chat_mic_follow();
        if !self.chat.ready || self.chat_front().is_none() {
            return;
        }
        let (theme, motion) = (self.ntp_theme(), self.ntp_motion());
        let look = format!("{theme}{motion}");
        if all || look != self.chat.look {
            self.chat.look = look;
            let still = motion["reduce"] == true;
            let m = json!({"t": "theme", "dark": theme["dark"], "tokens": theme["tokens"], "motion": !still});
            self.shell.chat_tell(&m.to_string());
        }
        if all {
            self.chat_mic_tell();
        }
        let Some(c) = self.chat.chats.front() else {
            return;
        };
        let about = json!({
            "chat": c.id,
            "loading": !c.loaded && !c.broken,
            "note": if c.broken { UNREAD } else { "" },
            "agent": c.head.pick.agent.word(),
            "model": c.head.pick.model,
            "name": self.chat.name(&c.head.pick),
            "asker": c.speaker(),
            "models": self.chat.rows().iter().map(|r| {
                json!({"agent": r.agent.word(), "id": r.model.id, "name": r.model.name})
            }).collect::<Vec<_>>(),
            "about": if self.helper.actions() { "I can see and use the page beside this chat." } else { "I can see the page beside this chat." },
        });
        let other = self.chat.sent.chat() != c.id;
        if let Some(m) = self.chat.sent.news(&c.chat, about, all || other) {
            self.shell.chat_tell(&m.to_string());
        }
        if (all || other) && !c.draft.is_empty() {
            let m = json!({"t": "draft", "text": c.draft});
            self.shell.chat_tell(&m.to_string());
        }
        let files = chat_files::page(&c.attach, &c.attach_note, &c.attach_got);
        if all || other || files != self.chat.sent_files {
            self.shell.chat_tell(&files.to_string());
            self.chat.sent_files = files;
        }
        if let Some(m) = chat_cards::page(&c.cards, &mut self.chat.sent_cards, all || other) {
            self.shell.chat_tell(&m.to_string());
        }
        let offers = self.chat.offers.page(c.head.pick.agent);
        if all || offers != self.chat.sent_offers {
            self.shell.chat_tell(&offers.to_string());
            self.chat.sent_offers = offers;
        }
        if all {
            self.chat.sent_list = Value::Null;
        }
        self.chat_push_list();
    }

    /// The buttons of the questions in the page wait a moment, then take a click.
    pub(crate) fn chat_hold(&mut self) {
        if self.chat.ready {
            self.shell.chat_tell(r#"{"t":"hold"}"#);
        }
    }

    /// The list in the page, when it changed.
    pub(crate) fn chat_push_list(&mut self) {
        let list = self.chat.chats.list();
        if self.chat.ready && list != self.chat.sent_list {
            let m = json!({"t": "list", "rows": list});
            self.shell.chat_tell(&m.to_string());
            self.chat.sent_list = list;
        }
    }

    /// What the view said, after each engine event.
    pub(crate) fn chat_pump(&mut self) {
        for e in self.shell.take_chat_inbox() {
            let Some(win) = self.chat.view_in else { return };
            let back = self.win_id;
            if !self.select(win) {
                return;
            }
            match e {
                WebEvent::Said(text) => match chat_page::parse(&text) {
                    Some((id, r)) => self.chat_req(&id, r),
                    None => log::warn!("the chat's page said something that is not on the list"),
                },
                WebEvent::Focus { has, .. } => self.chat.has_keys = has,
                WebEvent::Still { token, png, .. } => self.chat_still_came(token, png),
                WebEvent::Failed { .. } | WebEvent::Gone { .. } => {
                    self.chat_view_died(win);
                }
                _ => {}
            }
            self.select(back);
        }
    }

    /// A new view comes, later each time; when none lives the chat closes, and its button tries again.
    fn chat_view_died(&mut self, win: WinId) {
        let c = &mut self.chat;
        if c.ready_at.take().is_some_and(|t| t.elapsed() > VIEW_GOOD) {
            c.view_fails = 0;
        }
        let wait = VIEW_AGAIN.get(c.view_fails).copied();
        c.view_fails += 1;
        c.view_after = wait.map(|w| Instant::now() + w);
        log::warn!(
            "the chat's view is gone ({} in a row), a new one: {wait:?}",
            c.view_fails
        );
        self.chat_drop_view();
        match wait {
            Some(w) => {
                let w = w + Duration::from_millis(20);
                slint::Timer::single_shot(w, move || with_win(win, Ctl::sync));
            }
            None => {
                self.chat.open_in = None;
                self.sync();
            }
        }
    }

    fn chat_still_came(&mut self, token: u64, png: Option<Vec<u8>>) {
        let img = png.and_then(|p| crate::slint_image(&p, 40_000_000));
        let Some((phase, acts)) = fb_web::url::captured(self.chat.phase, token, img.is_some())
        else {
            return;
        };
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        self.chat.phase = phase;
        self.chat_acts(&acts, &app);
        if let Some(img) = img {
            app.set_chat_still(img);
            let win = self.win_id;
            slint::Timer::single_shot(STILL_DRAWN, move || {
                with_win(win, move |c| {
                    if let (Some((phase, acts)), Some(app)) = (
                        fb_web::url::painted(c.chat.phase, token),
                        c.win.app.upgrade(),
                    ) {
                        c.chat.phase = phase;
                        c.chat_acts(&acts, &app);
                        c.write_state();
                    }
                });
            });
        }
    }

    /// The page's words. `id`: the chat it showed when it said them, which may not be the one it shows now. Empty: it was
    /// not told of a chat yet, and what was typed is for the one it is about to show (it was lost before, 2026-12-29).
    fn chat_req(&mut self, id: &str, r: Req) {
        let front = match self.chat.chats.front() {
            Some(c) if id.is_empty() => c.id.clone(),
            _ => String::new(),
        };
        let id = if id.is_empty() { front.as_str() } else { id };
        if matches!(r, Req::Say(_) | Req::Draft(_)) {
            self.chat.mic.seen();
        }
        match r {
            Req::Ready => {
                (self.chat.ready, self.chat.ready_at) = (true, Some(Instant::now()));
                self.chat_files_cut();
                self.chat_push(true);
                self.sync();
                self.chat_keys();
            }
            // The tool's own would leave the messages here, and a session the app knows nothing of.
            Req::Say(text) if text.trim() == "/clear" => {
                if let Some(c) = self.chat.chats.get(id) {
                    c.draft.clear();
                }
                self.chat_new();
            }
            Req::Offers => self.chat_offers_ask(id),
            Req::Attach(of, name, size, small, first) => {
                self.chat_attach(id, (&of, &name, size), &small, first);
            }
            Req::Piece(of, data) => self.chat_piece(id, &of, &data),
            Req::Unattach(of, failed) => self.chat_unattach(id, &of, failed),
            Req::Say(text) => {
                let Some(c) = self.chat.chats.get(id) else {
                    return;
                };
                let Some(with) = c.take_files() else {
                    // The page waits for them itself; its text comes back.
                    let m = json!({"t": "draft", "text": text});
                    return self.shell.chat_tell(&m.to_string());
                };
                if text.trim().is_empty() && with.files.is_empty() {
                    return;
                }
                c.attach_note.clear();
                self.chat_say(id, text, None, with);
                if let Some(c) = self.chat.chats.get(id) {
                    c.told.quick = false;
                }
            }
            Req::Stop => {
                if let Some(c) = self.chat.chats.get(id) {
                    c.stop_drops_copy();
                    if let Some(l) = &mut c.live {
                        l.run.stop();
                    } else if c.starting {
                        c.stop_asked = true;
                    }
                }
            }
            Req::Reply(ask, how) => self.chat_answer(id, &ask, &how),
            Req::Model(pick) => {
                if self.chat.rows().iter().any(|r| r.is(&pick)) {
                    self.chat.bar_picked = false;
                    self.chat_model(id, pick);
                }
            }
            Req::New => self.chat_new(),
            Req::Pick(id) => self.chat_pick(&id),
            Req::Drop(id) => self.chat_drop_click(&id),
            Req::List(on) => {
                self.chat.chats.listing = on;
                self.chat_look(true);
                self.chat_push_list();
            }
            Req::Close => self.chat_hide(),
            Req::Leave => self.apply(vec![UiAct::FocusPage]),
            Req::Link(url) => {
                let acts = self.shell.chat_link(&url);
                self.apply(acts);
            }
            Req::Speak(of, text) => self.chat_speak(of, text),
            Req::Hush => self.chat_hush(),
            Req::Mic => self.chat_mic(id),
            Req::MicOff => self.chat_mic_off(),
            Req::MicGet => self.chat_mic_get(),
            Req::Copy(text) => self.apply(vec![UiAct::CopyText(text)]),
            Req::Draft(text) => {
                if let Some(c) = self.chat.chats.get(id) {
                    c.draft = text;
                }
            }
        }
        self.chat_push(false);
    }

    /// A turn is over: the glow round the page goes (it comes with the turn's first browser action), unless another chat
    /// still works. The helper cannot tell the chats apart.
    pub(crate) fn chat_glow_off(&mut self) {
        if self.chat.chats.works() || !self.helper.work.at_work(Instant::now()).is_empty() {
            return;
        }
        let now = self.helper.glow_now();
        self.helper.turn_end(now);
        self.glow_kick();
    }

    pub(crate) fn chat_answer(&mut self, id: &str, ask: &str, how: &Reply) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        let soon = c
            .asked_at
            .get(ask)
            .is_none_or(|t| t.elapsed() < ANSWER_AFTER);
        if soon && matches!(how, Reply::Allow | Reply::AllowForChat) {
            log::warn!("a yes that came too soon after its question was not taken");
            // The page's buttons went off with the click: they come back.
            self.chat_hold();
            return;
        }
        if let Some(l) = &mut c.live
            && l.run.reply(ask, how)
        {
            c.chat.replied(ask, how);
            c.ask_gone(ask);
        }
        self.chat_ask_card(id);
        self.chat_look(true);
    }

    /// `pick` for chat `id` from its next message on, and for new chats. Another tool starts with that message.
    pub(crate) fn chat_model(&mut self, id: &str, pick: Pick) {
        if !chat_tools::fits(&pick) {
            return;
        }
        let Some(c) = self.chat.chats.get(id).filter(|c| c.head.pick != pick) else {
            return;
        };
        c.head.pick = pick.clone();
        c.live_model();
        self.chat.pick = pick;
        self.chat_save();
        self.chat_keep(id);
    }

    /// The person's message `text`; `told`: what the tool gets, when that is more, and that it is a quick message nobody
    /// sees in the panel. Its id.
    pub(crate) fn chat_say(
        &mut self,
        id: &str,
        text: String,
        told: Option<(String, bool)>,
        with: With,
    ) -> Option<String> {
        let msg = new_id()?;
        let folder = chat_store::folder(&self.profile, id)?;
        let agent = self.chat.chats.get(id)?.head.pick.agent;
        if self.chat.chats.get(id)?.other_tool(agent) {
            self.chat_leave_tool(id);
        }
        let c = self.chat.chats.get(id)?;
        let begins = !c.busy();
        let who = Who::Term(c.key.0);
        c.said(&msg, &text, with.files.clone());
        let (text, quick) = told.unwrap_or((text, false));
        let text = with_paths(&text, &with, &folder);
        c.draft.clear();
        c.stop_asked = false;
        let runs = c.live.is_some();
        let said = self.chat.offers.said(agent, &text);
        let copy = match (runs, said.alone) {
            (true, false) => c.copy_again(&msg),
            (true, true) => {
                c.copy_later(&msg);
                String::new()
            }
            _ => String::new(),
        };
        if begins {
            // It works in the tab the person looks at now, and stays there.
            self.work_begin(who);
        }
        let went = runs && {
            let full = self.chat_text(who, agent, &said, quick, begins);
            let full = format!("{copy}{full}");
            let live = self.chat.chats.get(id)?.live.as_mut();
            live.is_some_and(|l| l.run.say(&msg, &full, &with.pictures))
        };
        if !went {
            // None runs, or it was told to end (a long quiet): the session goes on in a new one.
            let c = self.chat.chats.get(id)?;
            c.live = None;
            c.waiting.push(Waits {
                id: msg.clone(),
                text,
                quick,
                pictures: with.pictures,
            });
            if !c.starting {
                self.chat_start(id);
            }
        }
        self.chat_keep(id);
        Some(msg)
    }

    /// Chat `id` goes on with another tool: the old one's process and session are done with. What it was saying is
    /// stopped; messages it did not get yet go to the new one.
    fn chat_leave_tool(&mut self, id: &str) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        // What still comes from it is another start's.
        (c.turn, c.starting, c.wait_read) = (0, false, false);
        let mut news = Vec::new();
        if let Some(mut l) = c.live.take() {
            l.kill();
            if c.busy() {
                news = c.apply_told(Event::TurnEnd(End::Stopped));
            }
        }
        c.asked_at.clear();
        c.forget_session();
        let who = Who::Term(c.key.0);
        if !c.empty() {
            let name = c.head.pick.agent.name();
            c.chat.note(&format!("{name} goes on from here"));
        }
        log::info!("a chat goes on with another tool");
        self.work_stop(who);
        self.chat_glow_off();
        self.chat_news(id, news);
    }

    pub(crate) fn chat_start(&mut self, id: &str) {
        let Some(new) = new_id() else { return };
        self.chat.turns += 1;
        let turn = self.chat.turns;
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        c.starting = true;
        if !c.head.begun && !c.loaded && !c.broken {
            // The new session gets a copy of what was said, which is still on the disk.
            c.wait_read = true;
            return self.chat_load(id);
        }
        // Its model, or its tool, may be one that this version of the app does not have.
        if !chat_tools::fits(&c.head.pick) {
            c.head.pick = Pick::default();
        }
        let pick = c.head.pick.clone();
        if !c.head.begun {
            // Claude Code takes our id; the others tell their own.
            c.head.session = if pick.agent == Agent::Claude {
                new
            } else {
                String::new()
            };
        }
        c.head.of = Some(pick.agent);
        let key = c.key.0;
        c.started_with.clone_from(&pick);
        c.turn = turn;
        let (session, begun) = (c.head.session.clone(), c.head.begun);
        self.helper.start();
        let l = Launch {
            profile: self.profile.clone(),
            id: id.to_string(),
            key,
            pick,
            session,
            begun,
            stand_ins: self.chat.stand_ins.clone(),
            e2e: self.e2e,
            actions: self.helper.actions(),
        };
        let q = Arc::new(Queue::default());
        let (of, id) = (id.to_string(), id.to_string());
        let on = move |e| {
            q.events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(e);
            // One wake-up at a time: an answer comes in many small pieces.
            if !q.asked.swap(true, Ordering::AcqRel) {
                let (q, of) = (q.clone(), of.clone());
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(move |c| {
                        q.asked.store(false, Ordering::Release);
                        let all = std::mem::take(
                            &mut *q.events.lock().unwrap_or_else(PoisonError::into_inner),
                        );
                        c.chat_events(&of, turn, all);
                    });
                });
            }
        };
        let failed = id.clone();
        let work = move || {
            let t0 = Instant::now();
            let r = chat_tools::launch(&l, on);
            log::info!(
                "the chat's tool: {} in {:?}",
                if r.is_ok() {
                    "started"
                } else {
                    "did not start"
                },
                t0.elapsed()
            );
            let _ = slint::invoke_from_event_loop(move || {
                with_app(move |c| c.chat_started(&id, turn, r))
            });
        };
        if let Err(e) = std::thread::Builder::new()
            .name("chat-start".into())
            .spawn(work)
        {
            self.chat_started(&failed, turn, Err(e.to_string()));
        }
    }

    fn chat_started(&mut self, id: &str, turn: u64, r: Result<Live, String>) {
        let Some(c) = self.chat.chats.get(id).filter(|c| c.turn == turn) else {
            // The chat was closed since, went on with another tool, or all of them ended.
            self.chat_came_late(id, r.ok());
            return;
        };
        c.starting = false;
        let who = Who::Term(c.key.0);
        let mut news = Vec::new();
        let waiting = std::mem::take(&mut c.waiting);
        c.copy_due |= !c.head.begun;
        let mut say = Vec::new();
        if let Ok(l) = &r {
            for (n, w) in waiting.iter().enumerate() {
                let said = self.chat.offers.said(l.agent, &w.text);
                let full = self.chat_text(who, l.agent, &said, w.quick, n == 0);
                let Some(c) = self.chat.chats.get(id) else {
                    return;
                };
                // The first message takes the copy of the chat along; a command cannot.
                let copy = if said.alone {
                    c.copy_later(&w.id);
                    String::new()
                } else {
                    c.copy_again(&w.id)
                };
                say.push((&w.id, format!("{copy}{full}"), &w.pictures));
            }
        }
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        match r {
            Ok(mut l) => {
                for (id, text, pictures) in &say {
                    l.run.say(id, text, pictures);
                }
                if std::mem::take(&mut c.stop_asked) {
                    l.run.stop();
                    c.stop_drops_copy();
                }
                c.head.ran(l.agent);
                c.live = Some(l);
                // What the person picked while it was starting.
                if c.started_with != c.head.pick {
                    c.live_model();
                }
            }
            Err(e) => news = c.apply_told(Event::Closed { error: Some(e) }),
        }
        c.quiet_since = Some(Instant::now());
        self.chat_glow_off();
        self.chat_push(false);
        self.chat_keep(id);
        self.chat_news(id, news);
    }

    fn chat_events(&mut self, id: &str, turn: u64, events: Vec<Event>) {
        if self.ending {
            return;
        }
        let Some(c) = self.chat.chats.get(id).filter(|c| c.turn == turn) else {
            return;
        };
        let (mut keep, mut over) = (false, false);
        let mut news = Vec::new();
        let (mut said, mut done) = (false, false);
        for mut e in events {
            said |= matches!(e, Event::Text(_));
            done |= matches!(e, Event::TurnEnd(_));
            match &mut e {
                Event::Took(_) => {
                    // With no id there is nothing to go on with later.
                    (c.head.begun, keep) = (!c.head.session.is_empty(), true);
                }
                Event::Ready { session, .. } if c.started_with.agent != Agent::Claude => {
                    if is_id(session) {
                        c.head.session.clone_from(session);
                        keep = true;
                    } else {
                        log::warn!("the tool's id of a session is not one");
                    }
                }
                Event::Ask(a) => {
                    c.asked_at.insert(a.id.clone(), Instant::now());
                }
                Event::Commands(all) => self
                    .chat
                    .offers
                    .heard(c.started_with.agent, std::mem::take(all)),
                Event::AskGone(id) => c.ask_gone(id),
                Event::Closed { error } => {
                    over |= c.busy();
                    keep = true;
                    c.live = None;
                    match fb_agents::lost(error.as_deref().unwrap_or_default()) {
                        Some(Lost::Unknown) => {
                            log::warn!("the tool no longer has a chat's session: a new one comes");
                            let who = c.started_with.agent.name();
                            c.forget_session();
                            *error = Some(format!(
                                "{who} no longer remembers this chat. Send your message again: a short copy of the chat goes with it."
                            ));
                        }
                        Some(Lost::Taken) => {
                            c.head.begun = true;
                            *error = Some("That did not get through. Send it again.".into());
                        }
                        None => {}
                    }
                }
                Event::TurnEnd(_) => (over, keep) = (true, true),
                _ => {}
            }
            news.extend(c.apply_told(e));
        }
        c.quiet_since = Some(Instant::now());
        let who = Who::Term(c.key.0);
        if said || done {
            self.chat_cards_look(id, done);
        }
        if over {
            self.work_stop(who);
            self.chat_glow_off();
        }
        self.chat_push(false);
        if keep {
            self.chat_keep(id);
        }
        self.chat_news(id, news);
        self.write_state();
    }

    /// Ends the processes nobody has used for a while. The chats stay, and their sessions are resumed.
    pub(crate) fn chat_tick(&mut self) {
        for c in &mut self.chat.chats.all {
            if c.chat.state() == State::Idle
                && c.quiet_since.is_some_and(|t| t.elapsed() > QUIET)
                && let Some(l) = &mut c.live
            {
                c.quiet_since = None;
                l.run.finish();
            }
        }
        self.chat_list_tick();
    }

    /// The strip was dragged to `x` (the window's logical pixels).
    fn chat_drag(&mut self, x: f32) {
        if let Some(app) = self.win.app.upgrade() {
            let w = app.get_content_x() + app.get_content_w() - x - STRIP / 2.0;
            self.chat.width = w.clamp(WIDTH_MIN, WIDTH_MAX);
            self.layout_terminal();
        }
    }
}

/// The chat's view in device pixels: right of the strip, clear of the window's resize band.
fn chat_rect(app: &AppWindow) -> PhysRect {
    PhysRect {
        x: app.get_chat_x(),
        y: app.get_chat_y(),
        w: app.get_chat_px_w(),
        h: app.get_chat_px_h(),
    }
}

pub fn wire(app: &AppWindow, win: WinId) {
    crate::chat_list::wire(app, win);
    app.on_chat_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            c.chat_toggle();
        })
    });
    app.on_chat_switched(move || with_win(win, Ctl::chat_switch));
    app.on_chat_drag(move |x| with_win(win, move |c| c.chat_drag(x)));
    app.on_chat_dragged(move || with_win(win, |c| c.chat_save()));
    app.on_chat_moved(move || {
        with_win(win, |c| {
            if let Some(app) = c.win.app.upgrade() {
                c.sync_chat(&app);
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_keeps_its_room() {
        assert_eq!(taken(440.0, 1600.0), 448.0);
        assert_eq!(taken(760.0, 1000.0), 640.0);
        // A small window: half each.
        assert_eq!(taken(440.0, 600.0), 300.0);
        assert_eq!(taken(440.0, 0.0), 0.0);
    }

    #[test]
    fn an_id_is_a_uuid_and_new_each_time() {
        let (a, b) = (new_id().expect("an id"), new_id().expect("an id"));
        assert_ne!(a, b);
        let parts: Vec<usize> = a.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12]);
        assert!(a.as_bytes()[14] == b'4' && a.as_bytes()[19] == b'a');
    }
}
