//! The chat beside the page (docs/chat-plan.md): chats with Claude Code, which runs in the background (`fb-agents`), in a
//! panel at the window's right side. Its page is `chat_page.rs`, its view `shell/chat.rs`, the chats' list `chat_list.rs`.
//!
//! Each chat has a process of its own. It starts at the first message, not before, and ends after ten quiet minutes; the
//! next message resumes the same session. It runs in the chat's own folder in the profile and in a job of its own, so what
//! it started ends with it.
//! No text of the chat is ever logged.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fb_agents::chat::State;
use fb_agents::claude::{self, Start};
use fb_agents::run::{Place, Run};
use fb_agents::{Event, Reply};
use fb_web::WebEvent;
use fb_web::url::{Act, Phase, PhysRect, WebShow};
use fb_win::job::{Job, resume_threads};
use fb_win::names;
use serde_json::{Value, json};

use crate::chat_list::Chats;
use crate::chat_page::{self, Req, Sent};
use crate::chat_store::{self, Tool};
use crate::shell::{UiAct, WinId};
use crate::{
    AppWindow, Ctl, helper, helper_host, settings_file, settings_writer, with_app, with_win,
};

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
/// The tool's own copy of the session is gone.
const LOST: &str = "Claude Code no longer remembers what was said here. Send your message again to go on without it.";
const UNREAD: &str =
    "The earlier messages of this chat could not be read just now. Open it again to try once more.";
/// The still is on the screen by then, and the view may go.
const STILL_DRAWN: Duration = Duration::from_millis(40);

/// A process and the job that holds all it starts.
pub struct Live {
    pub run: Run,
    /// All it starts ends when this closes.
    job: Option<Job>,
}

impl Live {
    /// It and all it started stop now.
    pub fn kill(&mut self) {
        self.run.kill();
        self.job = None;
    }

    /// Waits until it is gone, with the files it held (not on the window's thread).
    pub fn end(self) {
        self.run.end();
    }
}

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
    ready: bool,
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
    /// The model picked last: a new chat starts with it.
    pub model: String,
    /// Views that died in a row, when the last one began to listen, and when the next may come.
    view_fails: usize,
    ready_at: Option<Instant>,
    view_after: Option<Instant>,
    /// The number of the last start.
    turns: u64,
    /// The e2e's stand-in: under `--e2e` no real tool ever starts.
    pub stand_in: Option<PathBuf>,
}

impl ChatUi {
    pub fn new(profile: &Path, e2e: bool) -> Self {
        let v = settings_file::read(&profile.join(names::SETTINGS_FILE)).get(SETTINGS_KEY);
        let model = v["model"].as_str().unwrap_or_default();
        let known = models().iter().any(|m| m["id"] == model);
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
            model: if known { model } else { "sonnet" }.to_string(),
            view_fails: 0,
            ready_at: None,
            view_after: None,
            turns: 0,
            stand_in: None,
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
        json!({
            "on": self.on, "open": self.open_in.map(|w| w.0), "ready": self.ready, "keys": self.has_keys,
            "phase": format!("{:?}", self.phase), "model": c.map_or(&self.model, |c| &c.head.model),
            "items": c.map_or(0, |c| c.chat.items.len()), "asks": c.map_or(0, |c| c.chat.asks.len()),
            "state": format!("{:?}", c.map_or(State::Idle, |c| c.chat.state())),
            "running": c.and_then(|c| c.live.as_ref()).map(|l| l.run.pid()),
            "rect": self.placed.map(|r| [r.x, r.y, r.w, r.h]), "list": self.chats.facts(),
        })
    }
}

fn taken(width: f32, w: f32) -> f32 {
    let most = (w - PAGE_MIN).max(w / 2.0);
    (width + STRIP).min(most).max(0.0)
}

fn models() -> Vec<Value> {
    crate::quick_agent::claude_models()
        .iter()
        .map(|m| json!({"id": m.id, "name": m.name}))
        .collect()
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

/// All that a process gets of the variables `all`: none of another session's, nor the helper's (they come new).
fn environment(all: Vec<(String, String)>) -> Vec<(String, String)> {
    // Started from an AI tool, this app has more of that session's than the known ones. Else they are the person's own
    // settings for the tool, and stay.
    let inside = all
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("CLAUDECODE"));
    let all: Vec<(String, String)> = all
        .into_iter()
        .filter(|(k, _)| !(inside && k.to_ascii_uppercase().starts_with("CLAUDE")))
        .collect();
    let mut drop = vec![names::ENV_TERM_ID];
    drop.extend(helper_host::ENV_NAMES);
    fb_shells::env::pty_env(&all, None, &drop)
}

/// The tool's program, and the variables it gets.
pub fn find_tool(profile: &Path, stand_in: Option<PathBuf>, e2e: bool) -> Result<Tool, String> {
    let own = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let env = environment(own);
    let var = |k: &str| {
        let v = env.iter().find(|(n, _)| n.eq_ignore_ascii_case(k));
        v.map(|(_, v)| v.clone()).unwrap_or_default()
    };
    let program = match stand_in {
        Some(p) => p,
        None if e2e => return Err("no stand-in for the tool".into()),
        None => helper::find_claude(&var("PATH"), &var("PATHEXT"), &helper::bin_folder(profile))
            .ok_or("Claude Code is not on this PC. Install it, then sign in once with: claude")?,
    };
    Ok(Tool { program, env })
}

struct Launch {
    profile: PathBuf,
    /// The chat's id: its folder's name.
    id: String,
    /// What its helper gives as the sender: no terminal tab has it, so nothing it does is taken for a terminal's.
    key: u64,
    start: Start,
    stand_in: Option<PathBuf>,
    e2e: bool,
    actions: bool,
}

/// Starts the tool (a thread of its own: it looks for the program and writes files).
fn launch(mut l: Launch, on: impl FnMut(Event) + Send + 'static) -> Result<Live, String> {
    let Tool { program, mut env } = find_tool(&l.profile, l.stand_in.take(), l.e2e)?;
    helper_host::add_env(&mut env);
    env.push((names::ENV_TERM_ID.to_string(), l.key.to_string()));
    let folder = chat_store::folder(&l.profile, &l.id).ok_or("not a chat's id")?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("the chat's folder: {e}"))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // All chats share these files: two that start together must not read half of one.
    static FILES: Mutex<()> = Mutex::new(());
    let files = {
        let _one = FILES.lock().unwrap_or_else(PoisonError::into_inner);
        helper::write_chat_files(&l.profile, &exe, l.actions)
            .map_err(|e| format!("the chat's files: {e}"))?
    };
    (l.start.settings, l.start.prompt_file) = (Some(files.0), Some(files.1));
    let job = Job::kill_on_close().map_err(|e| format!("a job: {e}"))?;
    let place = Place {
        program,
        folder,
        env,
    };
    let adopt = |pid| {
        job.assign(pid)
            .and_then(|()| resume_threads(pid).map(|_| ()))
    };
    let run = Run::claude(&place, &l.start, adopt, on)
        .map_err(|e| format!("Claude Code did not start: {e}"))?;
    Ok(Live {
        run,
        job: Some(job),
    })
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
        let v = json!({"on": c.on, "width": c.width.round(), "model": c.model});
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
        self.chat.open_in = None;
        self.chat.has_keys = false;
        self.sync();
        self.chat_look(true);
        self.apply(vec![UiAct::FocusPage]);
    }

    fn chat_drop_view(&mut self) {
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
        let Some(c) = self.chat.chats.front() else {
            return;
        };
        let about = json!({
            "chat": c.id,
            "loading": !c.loaded && !c.broken,
            "note": if c.broken { UNREAD } else { "" },
            "model": c.head.model,
            "models": models(),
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

    /// The page's words. `id`: the chat it showed when it said them, which may not be the one it shows now.
    fn chat_req(&mut self, id: &str, r: Req) {
        match r {
            Req::Ready => {
                (self.chat.ready, self.chat.ready_at) = (true, Some(Instant::now()));
                self.chat_push(true);
                self.sync();
                self.chat_keys();
            }
            Req::Say(text) => {
                self.chat_say(id, text, None);
                if let Some(c) = self.chat.chats.get(id) {
                    c.told.quick = false;
                }
            }
            Req::Stop => {
                if let Some(c) = self.chat.chats.get(id) {
                    if let Some(l) = &mut c.live {
                        l.run.stop();
                    } else if c.starting {
                        c.stop_asked = true;
                    }
                }
            }
            Req::Reply(ask, how) => self.chat_answer(id, &ask, &how),
            Req::Model(m) => {
                self.chat_model(id, m);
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
        if self.chat.chats.works() {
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
            c.chat.answered(ask);
            c.ask_gone(ask);
        }
        self.chat_ask_card(id);
        self.chat_look(true);
    }

    /// Model `m` for chat `id` from its next message on, and for new chats.
    pub(crate) fn chat_model(&mut self, id: &str, m: String) {
        if !models().iter().any(|x| x["id"] == *m) {
            return;
        }
        let Some(c) = self.chat.chats.get(id).filter(|c| c.head.model != m) else {
            return;
        };
        if let Some(l) = &mut c.live {
            l.run.model(&m);
        }
        c.head.model.clone_from(&m);
        self.chat.model = m;
        self.chat_save();
        self.chat_keep(id);
    }

    /// The person's message `text`; `told`: what the tool gets, when that is more. Its id.
    pub(crate) fn chat_say(
        &mut self,
        id: &str,
        text: String,
        told: Option<String>,
    ) -> Option<String> {
        let msg = new_id()?;
        let c = self.chat.chats.get(id)?;
        c.said(&msg, &text);
        c.draft.clear();
        c.stop_asked = false;
        let text = told.unwrap_or(text);
        let went = c.live.as_mut().is_some_and(|l| l.run.say(&msg, &text));
        if !went {
            // None runs, or it was told to end (a long quiet): the session goes on in a new one.
            c.live = None;
            c.waiting.push((msg.clone(), text));
            if !c.starting {
                self.chat_start(id);
            }
        }
        self.chat_keep(id);
        Some(msg)
    }

    fn chat_start(&mut self, id: &str) {
        let Some(new) = new_id() else { return };
        self.chat.turns += 1;
        let turn = self.chat.turns;
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        if c.head.session.is_empty() {
            c.head.session = new;
        }
        // Its model may be one that a newer version of this app no longer has.
        if !models().iter().any(|m| m["id"] == *c.head.model) {
            c.head.model = "sonnet".into();
        }
        let key = c.key.0;
        c.starting = true;
        c.started_with.clone_from(&c.head.model);
        c.turn = turn;
        let start = Start {
            model: Some(c.head.model.clone()),
            session: c.head.session.clone(),
            resume: c.head.begun,
            mcp_config: Some(helper::folder(&self.profile).join("mcp.json")),
            ..Start::default()
        };
        self.helper.start();
        let l = Launch {
            profile: self.profile.clone(),
            id: id.to_string(),
            key,
            start,
            stand_in: self.chat.stand_in.clone(),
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
            let r = launch(l, on);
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
            // The chat was closed since, or all of them ended.
            self.chat_came_late(id, r.ok());
            return;
        };
        c.starting = false;
        let mut news = Vec::new();
        let waiting = std::mem::take(&mut c.waiting);
        match r {
            Ok(mut l) => {
                // What the person did while it was starting.
                if c.started_with != c.head.model {
                    l.run.model(&c.head.model);
                }
                for (id, text) in &waiting {
                    l.run.say(id, text);
                }
                if std::mem::take(&mut c.stop_asked) {
                    l.run.stop();
                }
                c.live = Some(l);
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
        for mut e in events {
            match &mut e {
                Event::Took(_) => (c.head.begun, keep) = (true, true),
                Event::Ask(a) => {
                    c.asked_at.insert(a.id.clone(), Instant::now());
                }
                Event::AskGone(id) => c.ask_gone(id),
                Event::Closed { error } => {
                    over |= c.busy();
                    keep = true;
                    c.live = None;
                    match claude::lost(error.as_deref().unwrap_or_default()) {
                        Some(claude::Lost::Unknown) => {
                            log::warn!("the tool no longer has a chat's session: a new one comes");
                            (c.head.begun, c.head.session) = (false, String::new());
                            *error = Some(LOST.into());
                        }
                        Some(claude::Lost::Taken) => {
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
        if over {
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

    #[test]
    fn the_tool_gets_no_other_sessions_variables() {
        let given = |inside: bool| {
            let mut v = vec!["PATH", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_NEW_THING"];
            v.extend([names::ENV_TERM_ID, names::ENV_HELPER_TOKEN]);
            if inside {
                v.push("CLAUDECODE");
            }
            let all = v.iter().map(|k| (k.to_string(), "x".to_string()));
            let mut left: Vec<String> = environment(all.collect())
                .into_iter()
                .map(|e| e.0)
                .collect();
            left.retain(|k| !["TERM", "COLORTERM"].contains(&k.as_str()));
            left
        };
        assert_eq!(given(true), ["PATH"]);
        // The person's own setting for the tool stays.
        assert_eq!(given(false), ["PATH", "CLAUDE_CODE_NEW_THING"]);
    }
}
