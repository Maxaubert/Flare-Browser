//! The browsing helper's app side (plan PR 18, actions PR 24): the pipe server, started at the terminal panel's first
//! open, the token and the environment every shell in the panel gets, and the answers to the helper's requests. The
//! pure parts are `helper.rs`, `act_web.rs` and `act_job.rs`; the pipe is `fb_win::helper_pipe`.
//!
//! A request comes in on a pipe thread. Its token is checked there; the method then runs on the UI thread (through
//! `with_app`), and the pipe thread waits for its answer ([`helper::answer_wait`]). A page's text, a picture of the
//! page and the DevTools Protocol answers of an action come back later, as the engine's answers
//! (`Shell::take_helper`); they are matched to the waiting request or the running action by id. The actions' clock
//! is the window's 50 ms tick ([`Ctl::helper_tick`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::act_job::{self, Call, Ids, Job, JobError, Op, Out, RefMap, RefStore, Target};
use crate::act_web::{self, Button, WaitFor};
use crate::agent_work::{News, Who, Work};
use crate::glow;
use crate::helper;
use crate::shell::{HELPER_IDS, HelperDone};
use crate::{Ctl, with_app};
use fb_win::helper_pipe::{Handler, HelperServer};
use fb_win::names;

/// A request still waiting after this is dropped (its pipe thread gave up already).
const WAIT_DROP: Duration = Duration::from_secs(60);

/// A page's text or picture waited for counts as Claude at work this long at most: just past the time the pipe
/// thread waits for its answer ([`helper::answer_wait`], 15 s), after which nobody reads it.
const WAIT_BUSY: Duration = Duration::from_secs(16);

/// A navigation the helper sent holds the tab's load waits until it begins, at most this long (one that never
/// begins, such as a held tab's, does not hold later waits).
const NAV_MARK_MAX: Duration = Duration::from_secs(35);

/// An action's input is refused when its tab went, or the person has something open over its page.
const NOT_SHOWN: &str = "your tab was closed, or shows a page of the browser's own, or a menu or the address bar of Flare Browser opened over it; nothing more was sent to it";

/// So soon after its last step on a page an agent whose turn did not end is taken for still at work.
const STILL_AT_WORK: Duration = Duration::from_secs(15);

/// Whether this input can open a window: a mouse button, Enter or Space; and whether it is the middle button.
fn opens_window(c: &Call) -> Option<bool> {
    let p = |k: &str| c.params[k].as_str().unwrap_or_default();
    match (c.method.as_str(), p("type")) {
        ("Input.dispatchMouseEvent", "mousePressed" | "mouseReleased") => {
            Some(p("button") == "middle")
        }
        ("Input.dispatchKeyEvent", "keyDown" | "rawKeyDown") => {
            matches!(p("key"), "Enter" | " ").then_some(false)
        }
        _ => None,
    }
}

/// The person opened it: its links and folder lists would lead an agent through the whole disk.
const FILE_TAB: &str = "refused: your tab shows a file of this PC, not a web page";
/// The agent's own tab is gone: it does not go on in the person's.
const TAB_CLOSED: &str = "the tab you worked in was closed: open one with open_tab, or take one of list_tabs with switch_tab";

/// What every shell started in the panel gets, once the helper runs.
#[derive(Clone)]
struct ShellEnv {
    pipe: String,
    pid: u32,
    token: String,
    bin: PathBuf,
}

/// The helper's environment for the shells: set at the helper's start, read by `term::shell_env` on the
/// panel's thread and the shells' start.
static SHELL_ENV: Mutex<Option<ShellEnv>> = Mutex::new(None);

/// The names the helper sets in a shell's environment (dropped from the inherited one first).
pub const ENV_NAMES: [&str; 4] = [
    names::ENV_HELPER_PIPE,
    names::ENV_HELPER_PID,
    names::ENV_HELPER_TOKEN,
    names::ENV_HELPER_CLAUDE,
];

/// Adds the helper's variables to a shell's environment `env` (when the helper runs): the pipe, the app's pid,
/// the token, the real `claude`, and the shims' folder first on `PATH`.
pub fn add_env(env: &mut Vec<(String, String)>) {
    let Some(e) = SHELL_ENV.lock().ok().and_then(|g| g.clone()) else {
        return;
    };
    let path_at = env.iter().position(|(k, _)| k.eq_ignore_ascii_case("PATH"));
    let old_path = path_at.map(|i| env[i].1.clone()).unwrap_or_default();
    let pathext = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATHEXT"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let claude = helper::find_claude(&old_path, &pathext, &e.bin)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let new_path = helper::path_with(&old_path, &e.bin);
    match path_at {
        Some(i) => env[i].1 = new_path,
        None => env.push(("PATH".into(), new_path)),
    }
    env.push((names::ENV_HELPER_PIPE.into(), e.pipe));
    env.push((names::ENV_HELPER_PID.into(), e.pid.to_string()));
    env.push((names::ENV_HELPER_TOKEN.into(), e.token));
    env.push((names::ENV_HELPER_CLAUDE.into(), claude));
}

/// 32 random bytes from the system's generator, as hex.
pub(crate) fn new_token() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut bytes = [0u8; 32];
    // SAFETY: the buffer is live and its length is given; a null algorithm with the flag uses the system RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status >= 0).then(|| helper::hex(&bytes))
}

/// Whether `settings.json` lets the helper act (PR 24): on unless `"helper": {"allow_actions": false}`.
pub fn actions_allowed(settings: &Path) -> bool {
    crate::settings_file::read(settings).get("helper")["allow_actions"] != false
}

/// Sets `"helper": {"allow_actions": on}` in `settings.json`, every other key kept.
pub fn save_actions(settings: &Path, on: bool) -> Result<(), String> {
    save_helper_switch(settings, "allow_actions", on)
}

/// Whether `settings.json` lets the glow show while Claude works (PR 25): on unless `"helper": {"show_work": false}`.
pub fn glow_allowed(settings: &Path) -> bool {
    crate::settings_file::read(settings).get("helper")["show_work"] != false
}

/// Sets `"helper": {key: on}` in `settings.json`, every other key kept.
fn save_helper_switch(settings: &Path, key: &str, on: bool) -> Result<(), String> {
    let mut helper = crate::settings_file::read(settings).get("helper");
    if !helper.is_object() {
        helper = json!({});
    }
    helper[key] = json!(on);
    crate::settings_file::update(settings, "helper", helper)
}

/// The requests that do not count as Claude at work: the hooks' own (`hello`, `page`, `turn`, `question`, `notice`),
/// the MCP server's `session` and the reply card (`card`), which is no work on a page.
fn quiet(method: &str) -> bool {
    matches!(
        method,
        "hello" | "page" | "turn" | "card" | "question" | "notice" | "session"
    )
}

/// The requests that look only at the list of tabs, not at a page: they do not bring the glow in (Max, 2026-12-09:
/// "until it does one action on it"), though they grow a glow already on for a moment.
fn tabs_only(method: &str) -> bool {
    method == "tabs"
}

/// The requests answered at once (no job, nothing waited for): they grow the glow for a moment
/// ([`glow::PULSE_S`]).
fn instant(method: &str) -> bool {
    matches!(
        method,
        "navigate" | "open_tab" | "switch_tab" | "close_tab" | "tabs"
    )
}

/// The middle of the first quad of a `DOM.getContentQuads` answer (CSS px of the viewport).
fn quad_middle(result: &str) -> Option<(f64, f64)> {
    let v: Value = serde_json::from_str(result).ok()?;
    let q = v["quads"].get(0)?.as_array()?;
    if q.len() < 8 {
        return None;
    }
    let n: Vec<f64> = q.iter().filter_map(Value::as_f64).collect();
    if n.len() < 8 {
        return None;
    }
    Some((
        (n[0] + n[2] + n[4] + n[6]) / 4.0,
        (n[1] + n[3] + n[5] + n[7]) / 4.0,
    ))
}

/// Where Claude's pointer goes for the calls of one step (CSS px of the viewport, and whether it is a press): a mouse
/// press (a click), a wheel (a scroll); a `DOM.focus` (typing into an element) gives its node, whose box is asked.
fn pointer_of(calls: &[Call]) -> (Vec<(f64, f64, bool)>, Vec<i64>) {
    let mut goes = Vec::new();
    let mut focus = Vec::new();
    for c in calls {
        match c.method.as_str() {
            "Input.dispatchMouseEvent" => {
                let press = match c.params["type"].as_str() {
                    Some("mousePressed") => true,
                    Some("mouseWheel") => false,
                    _ => continue,
                };
                if let (Some(x), Some(y)) = (c.params["x"].as_f64(), c.params["y"].as_f64()) {
                    goes.push((x, y, press));
                }
            }
            "DOM.focus" => {
                if let Some(b) = c.params["backendNodeId"].as_i64() {
                    focus.push(b);
                }
            }
            _ => {}
        }
    }
    (goes, focus)
}

/// What a request waits for.
enum Want {
    /// The page's text, at most `max` characters; the address and title the browser had for the tab when the
    /// request came (never the page script's own: a page can make those up).
    Text {
        max: usize,
        url: String,
        title: String,
        tab: String,
    },
    /// A picture of this tab's page.
    Shot(String),
    /// The e2e's picture of the glow (PR 25): the still with the glow at `level` and the pointer at `pointer` (CSS
    /// px) drawn over it at `scale`, written to `path`.
    GlowShot {
        path: PathBuf,
        level: f64,
        pointer: Option<(f64, f64)>,
        scale: f32,
    },
}

/// What comes after an action's job.
enum After {
    /// Its answer goes back.
    Answer,
    /// A snapshot made to find what a click by text means: the click by ref follows.
    ClickText {
        text: String,
        button: Button,
        double: bool,
    },
    /// The click a click by text found: its answer names the element.
    Clicked {
        r: String,
        role: String,
        name: String,
    },
}

/// A navigation the helper sent: the tab's document number and committed address then, and when.
struct NavMark {
    doc: u64,
    committed: String,
    at: Instant,
}

/// Whether a load wait is held (review of PR 24, 1): the tab's page is loading, or a navigation the helper sent
/// (`mark`) has not begun yet: neither a new document (a navigation began, a commit) nor a step inside the page
/// (Back to a `history.pushState` entry raises no navigation) since. The page being left still says `complete`. A
/// mark older than [`NAV_MARK_MAX`] holds nothing (a navigation that never began, such as a held tab's).
fn load_held(
    loading: bool,
    doc: u64,
    committed: &str,
    mark: Option<&NavMark>,
    now: Instant,
) -> bool {
    loading
        || mark.is_some_and(|m| {
            now.duration_since(m.at) < NAV_MARK_MAX && m.doc == doc && m.committed == committed
        })
}

/// An action under way on a tab's page.
struct Running {
    who: Who,
    tx: Sender<String>,
    tab: String,
    /// The tab's document when the job began ([`crate::shell::PageState::doc_gen`]).
    doc: u64,
    job: Job,
    after: After,
    /// When it began (a job begun before the turn's prompt does not keep the new turn's rings grown).
    at: Instant,
}

/// The helper's part of the controller.
pub struct Host {
    profile: PathBuf,
    server: Option<HelperServer>,
    tried: bool,
    /// The action switch (Settings page; `settings.json` `helper.allow_actions`, on by default).
    actions: bool,
    waits: HashMap<u64, (Sender<String>, Want, Instant)>,
    /// The ids of scripts, stills and DevTools calls (from [`HELPER_IDS`] up).
    seq: u64,
    served: u64,
    /// The last answer the e2e's own request got at once.
    pub e2e_answer: Option<String>,
    pub e2e_waits: Option<std::sync::mpsc::Receiver<String>>,
    /// The actions under way.
    jobs: Vec<Running>,
    /// The refs of each tab's last snapshot the model saw, with its document.
    refs: RefStore,
    /// The navigations the helper sent: the tab's document number then, and when (see [`Ctl::helper_load_held`]).
    navs: HashMap<String, NavMark>,
    /// The actions' clock starts here.
    t0: Instant,
    /// Which tab each agent works in, and the tabs worked in now with the icon of who does.
    pub work: Work,
    pub work_icons: HashMap<String, i32>,
    /// Actions done (for the e2e).
    acted: u64,
    /// The glow around the page while Claude works (PR 25, `glow.rs`), and its switch (Settings page,
    /// `settings.json` `helper.show_work`, on by default).
    pub glow: glow::Glow,
    pub show_glow: bool,
    /// Claude's pointer (device px of the page area) and where it is asked to go next (CSS px, a press).
    pub pointer: glow::Pointer,
    pointer_goes: Vec<(f64, f64, bool)>,
    /// The `DOM.getContentQuads` calls asked for the pointer (a field typed into), by id: the tab, and when.
    pointer_asks: HashMap<u64, (String, Instant)>,
    /// The glow's clock.
    glow_t0: Instant,
    /// When the turn began (its prompt): jobs and waits from before it are left out of [`Host::busy`].
    turn_at: Instant,
    /// The e2e's last picture of the glow: its path and whether it was written.
    pub glow_shot: Option<Value>,
}

impl Host {
    pub fn new(profile: &Path) -> Self {
        let file = profile.join(names::SETTINGS_FILE);
        Self {
            glow: glow::Glow::new(glow::reduced_motion()),
            show_glow: glow_allowed(&file),
            pointer: glow::Pointer::default(),
            pointer_goes: Vec::new(),
            pointer_asks: HashMap::new(),
            glow_t0: Instant::now(),
            turn_at: Instant::now(),
            glow_shot: None,
            profile: profile.to_path_buf(),
            server: None,
            tried: false,
            actions: actions_allowed(&profile.join(names::SETTINGS_FILE)),
            waits: HashMap::new(),
            seq: HELPER_IDS,
            served: 0,
            e2e_answer: None,
            e2e_waits: None,
            jobs: Vec::new(),
            refs: RefStore::default(),
            navs: HashMap::new(),
            t0: Instant::now(),
            work: Work::default(),
            work_icons: HashMap::new(),
            acted: 0,
        }
    }

    /// The AI's turn is over: the glow goes, and the pointer with it; nothing queued for it is drawn after.
    pub fn turn_end(&mut self, now: f64) {
        self.glow.turn_stop(now, "stop");
        self.pointer_goes.clear();
    }

    /// Starts the helper once (the panel's first open): files, token, pipe, the shells' environment. A failure
    /// is logged and the panel works without the helper.
    pub fn start(&mut self) {
        if self.tried {
            return;
        }
        self.tried = true;
        let t0 = Instant::now();
        match self.try_start() {
            Ok(()) => log::info!("the browsing helper started in {:?}", t0.elapsed()),
            Err(e) => log::warn!("the browsing helper did not start: {e}"),
        }
    }

    fn try_start(&mut self) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| format!("the exe's path: {e}"))?;
        self.actions = actions_allowed(&self.profile.join(names::SETTINGS_FILE));
        helper::write_files(&self.profile, &exe, self.actions)
            .map_err(|e| format!("the helper's files: {e}"))?;
        let pipe = fb_win::helper_pipe::pipe_name(&self.profile).ok_or("no pipe name")?;
        let token = new_token().ok_or("no random token")?;
        let check = Arc::new(token.clone());
        let handler: Handler = Arc::new(move |line: &str| serve(line, &check));
        let server = HelperServer::start(&pipe, handler)?;
        if let Ok(mut g) = SHELL_ENV.lock() {
            *g = Some(ShellEnv {
                pipe,
                pid: std::process::id(),
                token,
                bin: helper::bin_folder(&self.profile),
            });
        }
        self.server = Some(server);
        Ok(())
    }

    /// The quit: the pipe closes.
    pub fn stop(&mut self) {
        if let Some(s) = self.server.take() {
            s.stop();
        }
        if let Ok(mut g) = SHELL_ENV.lock() {
            *g = None;
        }
    }

    /// The action switch.
    pub fn actions(&self) -> bool {
        self.actions
    }

    /// The Settings page's switch: saved in `settings.json`, in force at once, and the system prompt note written
    /// again (a `claude` started after this reads the new one).
    /// A switch that could not be saved stays as the file says (the page shows that), so this run and the next agree.
    pub fn set_actions(&mut self, on: bool) {
        let file = self.profile.join(names::SETTINGS_FILE);
        crate::settings_writer::later(
            "the helper's action switch was not saved",
            move || save_actions(&file, on),
            |c, _| {
                let file = c.helper.profile.join(names::SETTINGS_FILE);
                c.helper.actions_are(actions_allowed(&file));
                c.sync();
            },
        );
        self.actions_are(on);
    }

    /// The action switch is `on` from now: the files a `claude` reads at its start say so too.
    fn actions_are(&mut self, on: bool) {
        self.actions = on;
        if self.server.is_some() {
            let written = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| {
                    helper::write_files(&self.profile, &exe, on).map_err(|e| e.to_string())
                });
            if let Err(e) = written {
                log::warn!("the helper's files: {e}");
            }
        }
    }

    /// The e2e's view: running, the pipe's name (never the token), the action switch, requests served.
    pub fn json(&self) -> Value {
        json!({
            "running": self.server.is_some(),
            "pipe": self.server.as_ref().map(HelperServer::pipe),
            "actions": self.actions,
            "served": self.served,
            "waiting": self.waits.len(),
            "jobs": self.jobs.iter().map(|r| r.job.op()).collect::<Vec<_>>(),
            "acted": self.acted,
            "answer": self.e2e_answer,
            "work": self.work_icons,
        })
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.t0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The glow's clock, seconds.
    pub fn glow_now(&self) -> f64 {
        self.glow_t0.elapsed().as_secs_f64()
    }

    /// Claude is at work on the page: an action runs, or a page's text or picture is waited for. A wait counts only
    /// while its request can still be answered ([`WAIT_BUSY`]): one whose answer never comes does not keep the rings
    /// grown. Jobs and waits begun before the turn's prompt (an action interrupted in the last turn) do not count:
    /// the new turn's first action starts from rest, and a leftover cannot hold off the idle end.
    pub fn busy(&self) -> bool {
        let now = Instant::now();
        self.jobs.iter().any(|j| j.at >= self.turn_at)
            || self
                .waits
                .values()
                .any(|w| w.2 >= self.turn_at && now.duration_since(w.2) < WAIT_BUSY)
    }

    /// The prompt hook (`turn` phase `start`, or `page` with `turn: "start"`): a new turn starts dark (Max,
    /// 2026-12-09). The glow left from the last turn leaves, the pointer's queue empties, and the jobs and waits
    /// still under way from before stop counting as work. The glow's switch does not matter here.
    pub fn turn_begin(&mut self) {
        let now = self.glow_now();
        self.glow.turn_reset(now);
        self.pointer_goes.clear();
        self.turn_at = Instant::now();
    }

    /// A helper request for the glow: a browser action brings it in (the turn's first) or keeps it on, and grows
    /// the rings. The hook's own requests do nothing; a list of the tabs only grows a glow already on. True when
    /// the glow was told (the frames need a kick).
    pub fn glow_request(&mut self, method: &str) -> bool {
        if !self.show_glow
            || !helper::METHODS.contains(&method)
            || quiet(method)
            || (tabs_only(method) && !self.glow.on())
        {
            return false;
        }
        let now = self.glow_now();
        self.glow.request(now, instant(method));
        true
    }

    /// Drops the waits and the pointer's asks whose answer did not come in [`WAIT_DROP`] (a tab closed, a view
    /// gone). Run at each request and each frame of the glow.
    pub fn prune(&mut self, now: Instant) {
        self.waits
            .retain(|_, w| now.saturating_duration_since(w.2) < WAIT_DROP);
        self.pointer_asks
            .retain(|_, a| now.saturating_duration_since(a.1) < WAIT_DROP);
    }

    /// Where the pointer was asked to go since the last frame (CSS px, a press).
    pub fn take_pointer_goes(&mut self) -> Vec<(f64, f64, bool)> {
        std::mem::take(&mut self.pointer_goes)
    }

    /// The glow's switch (Settings page): saved in `settings.json` and in force at once; off ends a glow that shows.
    /// A switch that could not be saved stays as the file says.
    pub fn set_show_glow(&mut self, on: bool) {
        let file = self.profile.join(names::SETTINGS_FILE);
        crate::settings_writer::later(
            "the glow's switch was not saved",
            move || save_helper_switch(&file, "show_work", on),
            |c, _| {
                let file = c.helper.profile.join(names::SETTINGS_FILE);
                c.helper.glow_is(glow_allowed(&file));
                c.glow_kick();
                c.sync();
            },
        );
        self.glow_is(on);
    }

    fn glow_is(&mut self, on: bool) {
        self.show_glow = on;
        if !on {
            self.glow.clear("off");
            self.pointer.hide();
            self.pointer_goes.clear();
        }
    }

    /// The e2e's view of the glow: the turn, the level and its target, the pointer.
    pub fn glow_json(&self) -> Value {
        let now = self.glow_now();
        let at = self.pointer.at(now);
        json!({
            "switch": self.show_glow,
            "on": self.glow.on(),
            "visible": self.glow.visible(),
            "level": self.glow.level(),
            "target": self.glow.target(now),
            "peak": self.glow.peak(),
            "turns": self.glow.turns(),
            "ended": self.glow.ended(),
            "opened": self.glow.opened(now),
            "reduced": self.glow.reduced(),
            "busy": self.busy(),
            "shot": self.glow_shot,
            "pointer": {
                "shown": self.pointer.shown(),
                "at": [at.0, at.1],
                "to": [self.pointer.target().0, self.pointer.target().1],
                "moves": self.pointer.moves,
                "presses": self.pointer.presses,
                "pressed_at": [self.pointer.pressed_at.0, self.pointer.pressed_at.1],
            },
        })
    }
}

/// One request line on a pipe thread: the token checked, the method run on the UI thread, its answer line.
fn serve(line: &str, token: &str) -> String {
    let (method, params) = match helper::parse_request(line, token) {
        Ok(r) => r,
        Err(e) => return helper::answer_err(&e),
    };
    let wait = helper::answer_wait(&method, &params);
    let (tx, rx) = channel::<String>();
    let posted = slint::invoke_from_event_loop(move || {
        with_app(move |c| c.helper_request(&method, &params, tx));
    });
    if posted.is_err() {
        return helper::answer_err("the browser is closing");
    }
    rx.recv_timeout(wait)
        .unwrap_or_else(|_| helper::answer_err("the browser did not answer in time"))
}

/// The action switch is off: what a refused action says.
/// What is still answered while a private window is concerned: the terminal's own requests, which tell nothing of a page
/// (`page` answers with no page then).
const PRIVATE_ALLOWED: [&str; 7] = [
    "hello", "turn", "page", "card", "question", "notice", "session",
];
const ACTIONS_OFF: &str = "actions are off: the person turned off \"Let AI act in tabs\" on Flare Browser's Settings page (Ctrl+,). Reading still works; ask the person to do this step";

/// A job's error as the answer line.
fn job_error(e: &JobError) -> String {
    match e.fail {
        act_job::Fail::Covered => helper::answer_err(&format!("{}{}", helper::COVERED, e.message)),
        _ => helper::answer_err(&e.message),
    }
}

/// The action of a request, out of its parameters (checked once more here: the pipe is the boundary).
fn op_of(method: &str, p: &Value) -> Result<Op, String> {
    let r = p["ref"].as_str().map(str::to_string);
    let button = match p["button"].as_str() {
        None => Button::Left,
        Some(b) => Button::parse(b).ok_or("button is left, right or middle")?,
    };
    let double = p["double"] == true;
    let num = |k: &str| p[k].as_f64().filter(|n| n.is_finite());
    Ok(match method {
        "snapshot" => Op::Look,
        "click" => {
            let target = match (r, num("x"), num("y")) {
                (Some(r), _, _) => Target::Ref(r),
                (None, Some(x), Some(y)) => Target::Point(x, y),
                _ => return Err("give ref, text, or x and y".into()),
            };
            Op::Click {
                target,
                button,
                double,
            }
        }
        "type" => {
            let text = p["text"].as_str().ok_or("give text")?;
            if text.chars().count() > act_web::TYPE_MAX {
                return Err("text is longer than 20000 characters".into());
            }
            Op::Type {
                text: text.to_string(),
                target: r,
                clear: p["clear"] == true,
                submit: p["submit"] == true,
            }
        }
        "press" => Op::Press {
            key: act_web::parse_key(p["key"].as_str().unwrap_or_default())?,
        },
        "scroll" => Op::Scroll {
            dx: num("dx").unwrap_or(0.0),
            dy: num("dy").unwrap_or(0.0),
            target: r,
        },
        "wait" => {
            let timeout = act_web::wait_timeout(p["timeout_ms"].as_u64());
            if let Some(t) = p["text"].as_str() {
                Op::Wait {
                    what: WaitFor::Text(helper::clean_text(t, act_web::WAIT_TEXT_MAX)),
                    timeout_ms: timeout,
                }
            } else if p["load"] == true {
                Op::Wait {
                    what: WaitFor::Load,
                    timeout_ms: timeout,
                }
            } else {
                let ms = p["ms"].as_u64().ok_or("give text, load or ms")?;
                let ms = ms.min(act_web::WAIT_MAX_MS);
                Op::Wait {
                    what: WaitFor::Ms(ms),
                    timeout_ms: ms,
                }
            }
        }
        _ => return Err("unknown method".into()),
    })
}

impl Ctl {
    /// Runs `f` on the window whose terminal the request came from (a closed or unnamed one: the window selected).
    pub(crate) fn in_sender<T>(&mut self, params: &Value, f: impl FnOnce(&mut Self) -> T) -> T {
        let back = self.win_id;
        if let Some(n) = helper::sender_window(params) {
            self.select(crate::shell::WinId(n));
        }
        let r = f(self);
        self.select(back);
        r
    }

    /// The person's message begins a turn of `who`: it works in the tab in front of this window (not a private one).
    pub(crate) fn work_begin(&mut self, who: Who) {
        if let Some(t) = self.shell.active().filter(|_| !self.shell.private()) {
            self.helper.work.begin(who, t, Instant::now());
        }
    }

    /// The turn of `who` is over: its page rests like any other.
    pub(crate) fn work_stop(&mut self, who: Who) {
        self.helper.work.stop(who);
        self.work_sync();
    }

    /// The page of the agent `who`, for the note that goes with a prompt ([`helper::hook_note`]).
    pub(crate) fn page_facts(&mut self, who: Who, private: bool, quick: &Value) -> Value {
        let actions = self.helper.actions;
        if private {
            return json!({"private": true, "actions": actions, "quick": quick});
        }
        let open = |t: &&str| self.shell.window_of(t).is_some();
        let own = self.helper.work.tab(who).filter(open);
        let tab = own.or(self.shell.active()).map(str::to_string);
        let before = self.helper.work.before(who).filter(open).is_some();
        let internal = tab.as_deref().and_then(|t| self.shell.internal_of(t));
        let p = tab.as_deref().and_then(|t| self.shell.page_of(t));
        let (url, title) = (tab.as_deref()).map_or(("", ""), |t| self.shell.told_page(t));
        json!({
            "tab": tab,
            "url": helper::clean_text(url, helper::HREF_MAX),
            "title": helper::clean_text(title, helper::FIELD_MAX),
            "loading": p.is_some_and(|p| p.loading),
            "internal": internal,
            // The person's message came while it works, from another tab; it worked in another one before.
            "elsewhere": tab.as_deref() != self.shell.active(),
            "before": before,
            "actions": actions,
            "quick": quick,
        })
    }

    /// One helper request on the UI thread; the answer goes to `tx` now or when the engine answers. One about tabs or
    /// a page runs in the window of the agent's own tab, wherever the person is.
    pub(crate) fn helper_request(&mut self, method: &str, params: &Value, tx: Sender<String>) {
        let who = Who::of(params);
        let back = self.win_id;
        self.work_sync();
        if helper::TAB_METHODS.contains(&method) {
            let own = (self.helper.work.tab(who)).and_then(|t| self.shell.window_of(t));
            // With no tab yet: the one in front in the window it was started in.
            if let Some(w) = own.or(helper::sender_window(params).map(crate::shell::WinId)) {
                self.select(w);
            }
        }
        self.helper_request_here(who, method, params, tx);
        self.work_sync();
        self.select(back);
    }

    fn helper_request_here(&mut self, who: Who, method: &str, params: &Value, tx: Sender<String>) {
        let host = &mut self.helper;
        host.served += 1;
        let now = Instant::now();
        host.prune(now);
        let actions = host.actions;
        // A private window in front, or the asking terminal's own window is private: the terminal's own requests go on,
        // and nothing about a page or a tab does.
        let private = self.shell.private()
            || helper::sender_window(params)
                .is_some_and(|n| self.shell.private_window(crate::shell::WinId(n)));
        if private && !PRIVATE_ALLOWED.contains(&method) {
            let _ = tx.send(helper::answer_err(crate::shell::PRIVATE_PAGE));
            return;
        }
        let now_at = Instant::now();
        let acts = matches!(
            method,
            "open_tab"
                | "navigate"
                | "switch_tab"
                | "close_tab"
                | "click"
                | "type"
                | "press"
                | "scroll"
                | "wait"
        );
        if acts && !actions {
            let _ = tx.send(helper::answer_err(ACTIONS_OFF));
            return;
        }
        // The glow (PR 25): any request of Claude at work in the browser brings the glow in (the turn's first one,
        // Max 2026-12-09) or keeps it on; a quick one grows the rings for a moment, a job grows them while it runs
        // (`Host::busy`). A look at the tab list alone is no action on a page, so it ends no send dot either.
        let works = helper::METHODS.contains(&method) && !quiet(method) && !tabs_only(method);
        let glow = self.helper.show_glow;
        if self.helper.glow_request(method) {
            self.glow_kick();
        }
        // Claude's first browser action after a quick message: its send dot bursts into the glow (or fades with
        // the glow turned off, or round a tab the person does not see). The first agent at work ends an armed dot's
        // wait, whichever it is (docs/quick-message.md 2.2).
        if works {
            self.each_window(|c| {
                let sees = c
                    .helper
                    .work
                    .tab(who)
                    .is_none_or(|t| c.shell.active() == Some(t));
                c.quick_dot_work(glow && sees);
            });
        }
        let answer = match method {
            "hello" => {
                helper::answer_ok(json!({"actions": actions, "product": names::PRODUCT_TITLE}))
            }
            "turn" => {
                let host = &mut self.helper;
                let now = host.glow_now();
                match params["phase"].as_str() {
                    Some("start") => host.turn_begin(),
                    Some("stop") => {
                        host.work.stop(who);
                        // Another agent may still be at work.
                        if host.work.at_work(now_at).is_empty() {
                            host.turn_end(now);
                        }
                    }
                    _ => {
                        let _ = tx.send(helper::answer_err("phase is start or stop"));
                        return;
                    }
                }
                let on = host.glow.on();
                self.glow_kick();
                // The turn is its own tab's; a request out of a closed tab changes no other agent's.
                let stop = params["phase"] == "stop";
                self.in_sender(params, |c| match c.sender_tab(params) {
                    // The quick message bar's turn ends: its card from Claude's last message when none came.
                    Some(tab) if stop => c.quick_turn_stop(tab, params),
                    Some(tab) => {
                        let s = c.win.quick.session(tab);
                        s.turn_on = true;
                        s.done = false;
                        c.agents_changed();
                    }
                    None => {}
                });
                helper::answer_ok(json!({ "glow": on }))
            }
            "page" => {
                // The prompt hook's one request (review of PR 25): `turn: "start"` begins Claude's turn as the
                // `turn` method does, so the hook waits for one answer, not two. The turn starts dark (Max,
                // 2026-12-09); its first browser action brings the glow in.
                let host = &mut self.helper;
                let start = params["turn"] == "start";
                if start {
                    host.turn_begin();
                    self.glow_kick();
                }
                // A chat took its tab as the message went (`chat_say`).
                let chat_asks = params["term"]
                    .as_u64()
                    .is_some_and(crate::chat_quick::is_chat);
                // A prompt the person did not write now moves no agent: one that a background task of its own sent, or
                // one that waited while it works. (A turn cut off with Escape never says it ended: its last step tells.)
                let runs = self.in_sender(params, |c| {
                    let tab = c.sender_tab(params);
                    tab.is_some_and(|t| c.win.quick.session(t).turn_on)
                });
                let stays = params["notice"] == true
                    || (runs && self.helper.work.busy(who, now_at, STILL_AT_WORK));
                let open =
                    (self.helper.work.tab(who)).is_some_and(|t| self.shell.window_of(t).is_some());
                if start && !chat_asks && !(stays && open) {
                    self.in_sender(params, |c| c.work_begin(who));
                }
                // Whether the quick message bar sent this prompt: its note then asks for the card.
                let chat = start && self.chat_quick_turn(params);
                let quick = start
                    && self.in_sender(params, |c| {
                        c.sender_tab(params).is_some_and(|tab| {
                            let (prompt, task) =
                                (params["prompt"].as_str(), params["task"].as_str());
                            c.quick_turn_start(tab, prompt, task)
                        })
                    });
                let quick = if chat { json!("chat") } else { json!(quick) };
                let facts = self.in_sender(params, |c| c.page_facts(who, private, &quick));
                helper::answer_ok(facts)
            }
            "card" => match self.in_sender(params, |c| match params["term"].as_u64() {
                Some(k) if crate::chat_quick::is_chat(k) => c.chat_helper_card(k, params),
                _ => {
                    let tab = c.sender_tab(params);
                    c.helper_card(tab, params)
                }
            }) {
                Ok(()) => helper::answer_ok(json!({ "shown": true })),
                Err(e) => helper::answer_err(&e),
            },
            "question" => match self.in_sender(params, |c| {
                let tab = c.sender_tab(params);
                c.helper_question(tab, params)
            }) {
                Ok(()) => helper::answer_ok(json!({})),
                Err(e) => helper::answer_err(&e),
            },
            "notice" => {
                self.in_sender(params, |c| {
                    let tab = c.sender_tab(params);
                    c.helper_notice(tab, params);
                });
                helper::answer_ok(json!({}))
            }
            "session" => match self.helper_session(params) {
                Ok(()) => helper::answer_ok(json!({})),
                Err(e) => helper::answer_err(&e),
            },
            "tabs" => {
                let ids = self.shell.tabs().ids();
                self.helper.work.list(who, ids, now_at);
                let mut a = json!({ "tabs": self.helper_tabs(who) });
                // Its own tab is in another room.
                let own = self.helper.work.tab(who).map(str::to_string);
                if let Some(t) = own.filter(|t| {
                    self.shell.tabs().get(t).is_none() && self.shell.page_of(t).is_some()
                }) {
                    let (url, title) = self.shell.told_page(&t);
                    a["own"] = json!({
                        "url": helper::clean_text(url, helper::HREF_MAX),
                        "title": helper::clean_text(title, helper::FIELD_MAX),
                    });
                }
                helper::answer_ok(a)
            }
            "page_text" | "screenshot" => {
                let tab = match self.helper_page(who, method) {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = tx.send(helper::answer_err(&e));
                        return;
                    }
                };
                let host = &mut self.helper;
                host.seq += 1;
                let id = host.seq;
                if method == "page_text" {
                    let max = params["max"].as_u64().map_or(helper::TEXT_DEFAULT, |n| {
                        (n as usize).clamp(1, helper::TEXT_MAX)
                    });
                    let (url, title) = self
                        .shell
                        .page_of(&tab)
                        .map(|p| (p.url.clone(), p.title.clone()))
                        .unwrap_or_default();
                    let want = Want::Text {
                        max,
                        url,
                        title,
                        tab: tab.clone(),
                    };
                    self.helper.waits.insert(id, (tx, want, now));
                    self.shell.helper_script(&tab, id, helper::PAGE_TEXT_JS);
                } else {
                    host.waits.insert(id, (tx, Want::Shot(tab.clone()), now));
                    self.shell.helper_still(&tab, id);
                }
                // A backend that answers at once (no view) answers inside the call.
                self.helper_drain();
                return;
            }
            "open_tab" | "navigate" if params["action"].is_null() => {
                match fb_web::url::normalize_url(params["url"].as_str().unwrap_or_default()) {
                    Err(_) => helper::answer_err("refused: only http and https addresses open"),
                    Ok(url) => {
                        let went = if method == "open_tab" {
                            // Behind: the person's view never moves by itself (Max, 2026-12-27).
                            let own = self.helper.work.tab(who).map(str::to_string);
                            Ok(self.shell.agent_new_tab(&url, own.as_deref()))
                        } else {
                            let tab = self.helper_tab(who, "wait");
                            let tab = tab.and_then(|t| self.helper_news(who, method).map(|()| t));
                            tab.and_then(|t| {
                                self.shell
                                    .agent_navigate(&t, &url)
                                    .ok_or_else(|| TAB_CLOSED.into())
                            })
                        };
                        match went {
                            Ok(tab) => {
                                self.helper.work.go(who, &tab, now_at);
                                self.helper.work.used(who, now_at);
                                self.helper_went(&tab);
                                self.sync();
                                self.helper.acted += 1;
                                helper::answer_ok(json!({ "url": url }))
                            }
                            Err(e) => helper::answer_err(&e),
                        }
                    }
                }
            }
            "navigate" => {
                let nav = match params["action"].as_str() {
                    Some("back") => fb_web::Nav::Back,
                    Some("forward") => fb_web::Nav::Forward,
                    Some("reload") => fb_web::Nav::Reload,
                    _ => {
                        let _ = tx.send(helper::answer_err("action is back, forward or reload"));
                        return;
                    }
                };
                let tab = self.helper_tab(who, "wait");
                let tab = match tab.and_then(|t| self.helper_news(who, method).map(|()| t)) {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = tx.send(helper::answer_err(&e));
                        return;
                    }
                };
                if self.shell.shows_file(&tab) {
                    let _ = tx.send(helper::answer_err(FILE_TAB));
                    return;
                }
                let internal = self.shell.internal_of(&tab);
                let can = self.shell.page_of(&tab).is_some_and(|p| match nav {
                    fb_web::Nav::Back => p.can_back,
                    fb_web::Nav::Forward => p.can_forward,
                    _ => true,
                });
                if can {
                    // The terminal keeps the keys: the page is not focused.
                    self.shell.agent_go(&tab, nav);
                    let now_internal = self.shell.internal_of(&tab);
                    // Forward from an internal page leaves it for the tab's next page: a navigation too.
                    if now_internal.is_none() && (internal.is_none() || nav == fb_web::Nav::Forward)
                    {
                        self.helper_went(&tab);
                    } else {
                        // Only an internal page opened or closed over it: no navigation to wait for.
                        self.helper.refs.drop_tab(&tab);
                    }
                    self.sync();
                    self.helper.acted += 1;
                    // The page it goes to is not there yet: the answer names none (review of PR 24, 6).
                    let mut a = json!({ "action": params["action"] });
                    if let Some(label) = now_internal {
                        a["internal"] = json!(label);
                    }
                    helper::answer_ok(a)
                } else {
                    helper::answer_err(&format!(
                        "your tab cannot go {}",
                        params["action"].as_str().unwrap_or_default()
                    ))
                }
            }
            "switch_tab" => {
                let n = params["number"].as_u64().unwrap_or(0) as usize;
                match self.helper_numbered(who, &[n]).map(|mut ids| ids.remove(0)) {
                    Err(e) => helper::answer_err(&e),
                    Ok(id) => {
                        // The agent goes there; the person's view and keys stay.
                        self.helper.work.go(who, &id, now_at);
                        self.helper.work.used(who, now_at);
                        if self.shell.wake_behind(&id) {
                            self.helper_went(&id);
                        }
                        self.sync();
                        self.helper.acted += 1;
                        let (url, title) = self.shell.told_page(&id);
                        helper::answer_ok(json!({
                            "number": n,
                            "url": helper::clean_text(url, helper::HREF_MAX),
                            "title": helper::clean_text(title, helper::FIELD_MAX),
                        }))
                    }
                }
            }
            "close_tab" => {
                let nums: Vec<usize> = params["numbers"]
                    .as_array()
                    .map(|l| {
                        l.iter()
                            .filter_map(|v| v.as_u64())
                            .map(|n| n as usize)
                            .collect()
                    })
                    .unwrap_or_default();
                // Every number is read against the list as it was, before any tab closes.
                match self.helper_numbered(who, &nums) {
                    Err(e) => helper::answer_err(&format!("{e}; nothing was closed")),
                    Ok(picked) if picked.is_empty() => helper::answer_err("give numbers"),
                    Ok(picked) => {
                        // Its own choice: it is not taken back to the page of a click.
                        if let Some(own) = self.helper.work.tab(who).map(str::to_string)
                            && picked.contains(&own)
                        {
                            self.helper.work.go(who, &own, now_at);
                        }
                        let mut closed = 0;
                        for id in &picked {
                            self.helper.refs.drop_tab(id);
                            closed += usize::from(self.shell.agent_close(id));
                        }
                        self.sync();
                        self.helper.acted += 1;
                        let own = self.helper.work.tab(who);
                        helper::answer_ok(json!({
                            "closed": closed,
                            "open": self.shell.tabs().ids().len(),
                            "own_closed": own.is_some_and(|t| self.shell.window_of(t).is_none()),
                        }))
                    }
                }
            }
            "snapshot" | "click" | "type" | "press" | "scroll" | "wait" => {
                self.helper_act(who, method, params, tx);
                return;
            }
            _ => helper::answer_err("unknown method"),
        };
        let _ = tx.send(answer);
    }

    /// The tabs as `list_tabs` reads them.
    fn helper_tabs(&self, who: Who) -> Vec<Value> {
        let front = self.shell.active();
        let own = self.helper.work.tab(who);
        let before = self.helper.work.before(who);
        self.shell
            .tabs()
            .ids()
            .iter()
            .map(|id| {
                let (url, title) = self.shell.told_page(id);
                // A page tab (Settings, History, Downloads) has no web page: its title, and `internal`.
                if let Some(page) = self.shell.app_page_of(id) {
                    return json!({
                        "front": front == Some(id.as_str()),
                        "yours": own == Some(id.as_str()),
                        "before": before == Some(id.as_str()),
                        "url": "",
                        "title": page.title(),
                        "internal": page.title(),
                    });
                }
                json!({
                    "front": front == Some(id.as_str()),
                    "yours": own == Some(id.as_str()),
                    "before": before == Some(id.as_str()),
                    "url": helper::clean_text(url, helper::HREF_MAX),
                    "title": helper::clean_text(title, helper::FIELD_MAX),
                })
            })
            .collect()
    }

    /// The tab the agent `who` works in, for a request about its page: the tab in front when it has none yet. Its page
    /// goes on while hidden from here ([`Ctl::work_sync`]).
    fn helper_tab(&mut self, who: Who, method: &str) -> Result<String, String> {
        let now = Instant::now();
        let tab = match self.helper.work.tab(who).map(str::to_string) {
            Some(t) if self.shell.window_of(&t).is_some() => t,
            Some(_) => return Err(TAB_CLOSED.into()),
            None => {
                let t = self.shell.active().ok_or("no tab is open")?.to_string();
                self.helper.work.go(who, &t, now);
                t
            }
        };
        self.helper.work.used(who, now);
        self.work_sync();
        if self.shell.wake_behind(&tab) {
            self.helper_went(&tab);
            if method != "wait" {
                return Err(
                    "your tab slept and loads its page again: wait (load), then try again".into(),
                );
            }
        }
        Ok(tab)
    }

    /// Its last click moved it to another tab, which came after the answer: what was meant for the old page goes nowhere,
    /// once. A snapshot or the page's text names the page it is on now, a wait or a picture does not.
    fn helper_news(&mut self, who: Who, method: &str) -> Result<(), String> {
        let acts = matches!(method, "click" | "type" | "press" | "scroll" | "navigate");
        if !acts && !matches!(method, "snapshot" | "page_text") {
            return Ok(());
        }
        let news = self.helper.work.take_news(who).filter(|_| acts);
        news.map_or(Ok(()), |n| Err(match n {
            News::Opened => "your click opened a new tab, and you work in that tab now: nothing was sent to it. Take a snapshot of it; switch_tab goes back to the old one",
            News::Back => "the tab your click opened closed again (a download does that), and you are back in the tab before it: nothing was sent to it. Take a snapshot of it",
        }.into()))
    }

    /// The same, when it shows a web page.
    fn helper_page(&mut self, who: Who, method: &str) -> Result<String, String> {
        let tab = self.helper_tab(who, method)?;
        self.helper_news(who, method)?;
        // The person opened it, not the agent: its links and folder lists would lead through the whole disk.
        if self.shell.shows_file(&tab) {
            return Err(FILE_TAB.into());
        }
        match self.shell.internal_of(&tab) {
            Some(label) => Err(format!(
                "your tab shows the browser's own {label} page, not a web page"
            )),
            None => Ok(tab),
        }
    }

    /// The tabs `numbers` name in the last list that `who` got (with none, in the tabs as they are).
    fn helper_numbered(&self, who: Who, numbers: &[usize]) -> Result<Vec<String>, String> {
        let now = self.shell.tabs().ids();
        let ids = self.helper.work.listed(who).unwrap_or(&now);
        let of = |n: &usize| {
            let id = n.checked_sub(1).and_then(|i| ids.get(i)).ok_or(format!(
                "there is no tab {n}: list_tabs numbers {} tabs",
                ids.len()
            ))?;
            if self.shell.window_of(id).is_none() {
                return Err(format!("tab {n} was closed since: call list_tabs again"));
            }
            Ok(id.clone())
        };
        numbers.iter().map(of).collect()
    }

    /// The pages agents work in go on while hidden, and the sidebar shows who works where.
    pub(crate) fn work_sync(&mut self) {
        for (who, from, to) in self.shell.take_agent_opened() {
            self.helper.work.follow(who, &from, &to);
        }
        let shell = &self.shell;
        (self.helper.work).settle(|t| shell.window_of(t).is_some());
        let mut icons: HashMap<String, i32> = HashMap::new();
        let on = self.helper.work.at_work(Instant::now());
        if on.is_empty() && self.helper.work_icons.is_empty() {
            return;
        }
        let on: Vec<(String, Who)> = on.into_iter().map(|(t, w)| (t.to_string(), w)).collect();
        for (tab, who) in on {
            if self.shell.window_of(&tab).is_some() && !icons.contains_key(&tab) {
                let icon = self.work_icon(who);
                icons.insert(tab, icon);
            }
        }
        if icons == self.helper.work_icons {
            return;
        }
        let old = std::mem::replace(&mut self.helper.work_icons, icons);
        for t in old
            .keys()
            .filter(|t| !self.helper.work_icons.contains_key(*t))
        {
            self.shell.work_tab(t, false);
        }
        for t in self.helper.work_icons.keys() {
            if !old.contains_key(t) {
                self.shell.work_tab(t, true);
            }
        }
        self.each_window(|c| {
            c.sync();
            c.glow_kick();
        });
        self.write_state();
    }

    /// The icon of the agent `who` ([`quick_agent::Agent::index`]; one we do not know: the prompt's mark).
    fn work_icon(&mut self, who: Who) -> i32 {
        let agent = match who {
            Who::Term(k) if crate::chat_quick::is_chat(k) => self.chat_agent(k),
            Who::Term(k) => {
                let mut found = None;
                self.each_window(|c| {
                    found = found.or(c
                        .win
                        .quick
                        .sessions
                        .get(&k)
                        .and_then(|s| s.agent.as_ref())
                        .map(|a| a.0));
                });
                found
            }
            _ => None,
        };
        agent.map_or(3, crate::quick_agent::Agent::index)
    }

    /// Starts an action on the page of the agent's tab (PR 24).
    fn helper_act(&mut self, who: Who, method: &str, params: &Value, tx: Sender<String>) {
        let tab = match self.helper_page(who, method) {
            Ok(t) => t,
            Err(e) => {
                let _ = tx.send(helper::answer_err(&e));
                return;
            }
        };
        // No input to a page in front under a menu or the centered bar: the person sees a still of it. Reading and
        // waiting still work.
        let input = matches!(method, "click" | "type" | "press" | "scroll");
        if input && self.shell.under_overlay(&tab) {
            let _ = tx.send(helper::answer_err(
                "a menu or the address bar of Flare Browser is open over the page; wait a moment and try again, or ask the person to close it",
            ));
            return;
        }
        if self.helper.jobs.iter().any(|j| j.tab == tab) {
            let _ = tx.send(helper::answer_err(
                "another action is still running on this page; wait for it",
            ));
            return;
        }
        // A click by text: a fresh snapshot finds what the text means, then the click by ref.
        if method == "click"
            && let Some(text) = params["text"].as_str()
        {
            let button = params["button"]
                .as_str()
                .and_then(Button::parse)
                .unwrap_or(Button::Left);
            let after = After::ClickText {
                text: text.to_string(),
                button,
                double: params["double"] == true,
            };
            self.helper_start(who, &tab, Op::Look, after, tx, None);
            return;
        }
        match op_of(method, params) {
            Ok(op) => self.helper_start(who, &tab, op, After::Answer, tx, None),
            Err(e) => {
                let _ = tx.send(helper::answer_err(&e));
            }
        }
    }

    /// The tab's document number now (0 for a tab that is gone).
    fn helper_doc(&self, tab: &str) -> u64 {
        self.shell.page_of(tab).map_or(0, |p| p.doc_gen)
    }

    /// The helper sent the tab `tab` somewhere: its refs end, and its load waits hold until the navigation begins
    /// and ends.
    fn helper_went(&mut self, tab: &str) {
        let (doc, committed) = self
            .shell
            .page_of(tab)
            .map(|p| (p.doc_gen, p.committed.clone()))
            .unwrap_or_default();
        let host = &mut self.helper;
        host.refs.drop_tab(tab);
        host.navs.insert(
            tab.to_string(),
            NavMark {
                doc,
                committed,
                at: Instant::now(),
            },
        );
    }

    /// Whether a load wait on the tab `tab` is held (see [`load_held`]).
    fn helper_load_held(&self, tab: &str) -> bool {
        let Some(p) = self.shell.page_of(tab) else {
            return false;
        };
        load_held(
            p.loading,
            p.doc_gen,
            &p.committed,
            self.helper.navs.get(tab),
            Instant::now(),
        )
    }

    /// Tells every load wait whether the window holds it.
    fn helper_hold_loads(&mut self) {
        let held: Vec<bool> = self
            .helper
            .jobs
            .iter()
            .map(|r| r.job.waits_for_load() && self.helper_load_held(&r.tab))
            .collect();
        for (r, h) in self.helper.jobs.iter_mut().zip(held) {
            r.job.hold(h);
        }
    }

    /// Whether input may go to the tab `tab`'s page now: it is there, a web page, and not in front behind a still (a
    /// menu, the centered bar). The person may look at another tab.
    fn helper_may_input(&mut self, tab: &str) -> bool {
        self.shell.window_of(tab).is_some()
            && self.shell.internal_of(tab).is_none()
            && !self.shell.under_overlay(tab)
    }

    /// Starts a job on the tab `tab`'s page. `local` are the refs of a hidden snapshot (a click by text): they serve
    /// this job only, and the model's refs stay as they were.
    fn helper_start(
        &mut self,
        who: Who,
        tab: &str,
        op: Op,
        after: After,
        tx: Sender<String>,
        local: Option<RefMap>,
    ) {
        let doc = self.helper_doc(tab);
        let host = &mut self.helper;
        let now = host.now_ms();
        let refs = local.unwrap_or_else(|| host.refs.get(who, tab, doc));
        let (job, out) = Job::start(op, &refs, now, &mut Ids(&mut host.seq));
        let Some(job) = job else {
            if let Out::Done(r) = out {
                self.helper_finish((who, tab), doc, None, r, after, tx);
            }
            return;
        };
        host.jobs.push(Running {
            who,
            tx,
            tab: tab.to_string(),
            doc,
            job,
            after,
            at: Instant::now(),
        });
        let at = host.jobs.len() - 1;
        self.helper_hold_loads();
        self.helper_out(at, out);
    }

    /// Carries out what the job at `at` asked. Input for a page the person no longer sees ends the job instead
    /// (review of PR 24, 9): the second step of a click by text and a running sequence are checked here too.
    fn helper_out(&mut self, at: usize, out: Out) {
        // The page became a file of this PC while the action ran: it stops, and what it read is not told.
        if !matches!(out, Out::Idle) && self.shell.shows_file(&self.helper.jobs[at].tab) {
            let host = &mut self.helper;
            let mut run = host.jobs.remove(at);
            for c in run.job.cancel(&mut Ids(&mut host.seq)) {
                self.shell
                    .helper_cdp(&run.tab, c.id, &c.method, &c.params.to_string());
            }
            let _ = run.tx.send(helper::answer_err(FILE_TAB));
            return;
        }
        match out {
            Out::Idle => {}
            Out::Calls(calls) => {
                let tab = self.helper.jobs[at].tab.clone();
                let input = calls.iter().any(|c| {
                    c.method.starts_with("Input.")
                        && !matches!(c.params["type"].as_str(), Some("mouseReleased" | "keyUp"))
                });
                if input && !self.helper_may_input(&tab) {
                    // What is not input still goes (the hit test's release), and what was pressed is let go of.
                    let host = &mut self.helper;
                    let mut run = host.jobs.remove(at);
                    let mut send: Vec<Call> = calls
                        .into_iter()
                        .filter(|c| !c.method.starts_with("Input."))
                        .collect();
                    send.extend(run.job.cancel(&mut Ids(&mut host.seq)));
                    for c in send {
                        self.shell
                            .helper_cdp(&tab, c.id, &c.method, &c.params.to_string());
                    }
                    let _ = run.tx.send(helper::answer_err(NOT_SHOWN));
                    return;
                }
                let click = calls.iter().find_map(opens_window);
                if input || click.is_some() {
                    let who = self.helper.jobs[at].who;
                    self.shell.agent_input(&tab, who, click);
                }
                // Claude's pointer (PR 25) goes where this step clicks, scrolls or types, on the page in front.
                let (goes, focus) = if self.shell.active() == Some(tab.as_str()) {
                    pointer_of(&calls)
                } else {
                    (Vec::new(), Vec::new())
                };
                for c in calls {
                    self.shell
                        .helper_cdp(&tab, c.id, &c.method, &c.params.to_string());
                }
                let host = &mut self.helper;
                if host.show_glow && host.glow.on() {
                    host.pointer_goes.extend(goes);
                    for node in focus {
                        host.seq += 1;
                        let id = host.seq;
                        host.pointer_asks.insert(id, (tab.clone(), Instant::now()));
                        let params = json!({ "backendNodeId": node }).to_string();
                        self.shell
                            .helper_cdp(&tab, id, "DOM.getContentQuads", &params);
                    }
                }
            }
            Out::Done(r) => {
                let mut run = self.helper.jobs.remove(at);
                let refs = run.job.take_refs();
                let release = run.job.release_calls(&mut Ids(&mut self.helper.seq));
                for c in release {
                    self.shell
                        .helper_cdp(&run.tab, c.id, &c.method, &c.params.to_string());
                }
                self.helper_finish((run.who, &run.tab), run.doc, refs, r, run.after, run.tx);
            }
        }
    }

    /// A job ended: its answer, or the step after it. `doc` is the tab's document when the job began.
    fn helper_finish(
        &mut self,
        (who, tab): (Who, &str),
        doc: u64,
        refs: Option<RefMap>,
        r: Result<Value, JobError>,
        after: After,
        tx: Sender<String>,
    ) {
        // A snapshot the model sees gives the tab its refs; a hidden one (a click by text) keeps them to itself.
        let refs = match (&after, refs) {
            (After::ClickText { .. }, refs) => refs,
            (_, Some(refs)) => {
                let live = self.shell.all_tab_ids();
                let host = &mut self.helper;
                host.refs.keep(&live);
                host.navs.retain(|t, _| live.contains(t));
                host.refs.put(who, tab, doc, refs);
                None
            }
            (_, None) => None,
        };
        let page = |c: &Ctl| {
            c.shell
                .page_of(tab)
                .map(|p| {
                    (
                        helper::clean_text(&p.url, helper::HREF_MAX),
                        helper::clean_text(&p.title, helper::FIELD_MAX),
                    )
                })
                .unwrap_or_default()
        };
        match (r, after) {
            (Err(e), _) => {
                let _ = tx.send(job_error(&e));
            }
            (
                Ok(v),
                After::ClickText {
                    text,
                    button,
                    double,
                },
            ) => {
                let empty = Vec::new();
                let els = v["elements"].as_array().unwrap_or(&empty);
                let Some(r) = act_web::find_by_text(els, &text) else {
                    let _ = tx.send(helper::answer_err(
                        "nothing on the page has that text; take a snapshot to see what is there",
                    ));
                    return;
                };
                let el = els
                    .iter()
                    .find(|e| e["ref"].as_str() == Some(r.as_str()))
                    .cloned()
                    .unwrap_or_default();
                let after = After::Clicked {
                    r: r.clone(),
                    role: el["role"].as_str().unwrap_or_default().to_string(),
                    name: el["name"].as_str().unwrap_or_default().to_string(),
                };
                // The page may have moved on while it was read, or gone out of sight.
                if self.helper_doc(tab) != doc {
                    let _ = tx.send(helper::answer_err(
                        "the page changed while it was read; nothing was clicked. Wait for it, then try again",
                    ));
                    return;
                }
                if !self.helper_may_input(tab) {
                    let _ = tx.send(helper::answer_err(NOT_SHOWN));
                    return;
                }
                let op = Op::Click {
                    target: Target::Ref(r),
                    button,
                    double,
                };
                self.helper_start(who, tab, op, after, tx, refs);
            }
            (Ok(mut v), After::Clicked { r, role, name }) => {
                self.helper.acted += 1;
                v["ref"] = json!(r);
                v["role"] = json!(role);
                v["name"] = json!(name);
                let _ = tx.send(helper::answer_ok(v));
            }
            (Ok(mut v), After::Answer) => {
                if v.get("elements").is_some() {
                    // A snapshot names its page from the browser's own tab state, never the page's.
                    let (url, title) = page(self);
                    v["url"] = json!(url);
                    v["title"] = json!(title);
                } else {
                    self.helper.acted += 1;
                }
                let _ = tx.send(helper::answer_ok(v));
            }
        }
    }

    /// The actions' clock: a wait may be due to look again, a job past its time ends.
    pub(crate) fn helper_tick(&mut self) {
        self.work_sync();
        if let Some(a) = (self.helper.e2e_waits.as_ref()).and_then(|r| r.try_recv().ok()) {
            self.helper.e2e_answer = Some(a);
            self.helper.e2e_waits = None;
            self.write_state();
        }
        if self.helper.jobs.is_empty() {
            return;
        }
        let now = self.helper.now_ms();
        self.helper_hold_loads();
        let mut i = 0;
        while i < self.helper.jobs.len() {
            let host = &mut self.helper;
            let out = host.jobs[i].job.on_tick(now, &mut Ids(&mut host.seq));
            let done = matches!(out, Out::Done(_));
            self.helper_out(i, out);
            if !done {
                i += 1;
            }
        }
        self.helper_drain();
    }

    /// Hands the engine's answers to the requests and actions waiting for them. An answer can bring the next calls,
    /// and a view that answers at once answers inside them: looked at until none is left.
    pub(crate) fn helper_drain(&mut self) {
        for _ in 0..64 {
            let done = self.shell.take_helper();
            if done.is_empty() {
                return;
            }
            for d in done {
                self.helper_one(d);
            }
        }
    }

    fn helper_one(&mut self, done: HelperDone) {
        let id = match &done {
            HelperDone::Script(id, _) | HelperDone::Still(id, _) => *id,
            HelperDone::Cdp(id, result) => {
                // The box of a field typed into, asked for Claude's pointer: no job's call.
                if let Some((tab, _)) = self.helper.pointer_asks.remove(id) {
                    // Only for the tab still in front: the pointer is drawn over the front page.
                    let front = self.shell.active() == Some(tab.as_str());
                    if let Some((x, y)) = result.as_deref().ok().and_then(quad_middle)
                        && front
                    {
                        let host = &mut self.helper;
                        if host.glow.on() {
                            host.pointer_goes.push((x, y, false));
                        }
                    }
                    return;
                }
                let now = self.helper.now_ms();
                self.helper_hold_loads();
                let mut i = 0;
                while i < self.helper.jobs.len() {
                    let host = &mut self.helper;
                    let out = host.jobs[i].job.on_reply(
                        *id,
                        result.clone(),
                        now,
                        &mut Ids(&mut host.seq),
                    );
                    let busy = !matches!(out, Out::Idle);
                    self.helper_out(i, out);
                    if busy {
                        // One job owns a call id.
                        return;
                    }
                    i += 1;
                }
                return;
            }
        };
        let Some((tx, want, _)) = self.helper.waits.remove(&id) else {
            return;
        };
        if let Want::Text { tab, .. } | Want::Shot(tab) = &want
            && self.shell.shows_file(tab)
        {
            let _ = tx.send(helper::answer_err(FILE_TAB));
            return;
        }
        match (done, want) {
            (
                HelperDone::Script(_, result),
                Want::Text {
                    max, url, title, ..
                },
            ) => {
                let answer = match result {
                    Ok(json) => match helper::script_object(&json) {
                        Some(obj) => {
                            helper::answer_ok(helper::page_text_result(&obj, max, &url, &title))
                        }
                        None => helper::answer_err("the page gave no text"),
                    },
                    Err(e) => helper::answer_err(&format!(
                        "the page could not be read: {}",
                        helper::clean_text(&e, helper::FIELD_MAX)
                    )),
                };
                let _ = tx.send(answer);
            }
            (HelperDone::Still(_, png), Want::Shot(_)) => {
                let Some(png) = png else {
                    let _ = tx.send(helper::answer_err("no picture of the page could be taken"));
                    return;
                };
                // Shrinking and encoding take a moment: off the UI thread.
                let _ = std::thread::Builder::new()
                    .name("fb-helper-shot".into())
                    .spawn(move || {
                        let _ = tx.send(shot_answer(&png));
                    });
            }
            (
                HelperDone::Still(_, png),
                Want::GlowShot {
                    path,
                    level,
                    pointer,
                    scale,
                },
            ) => {
                let r = glow_shot(png.as_deref(), &path, level, pointer, scale);
                if let Err(e) = &r {
                    log::warn!("e2e: the glow's picture: {e}");
                }
                self.helper.glow_shot = Some(json!({
                    "path": path.to_string_lossy(),
                    "ok": r.is_ok(),
                    "error": r.err(),
                }));
                self.write_state();
            }
            _ => {
                let _ = tx.send(helper::answer_err("a mixed-up answer"));
            }
        }
    }

    /// The e2e's picture of the glow (PR 25, `glow-shot`): a still of the front page is asked for; the glow at
    /// `level` (0 to 1) and the pointer at `pointer` (CSS px) are drawn over it when it comes ([`glow_shot`]).
    pub(crate) fn helper_glow_shot(
        &mut self,
        path: &str,
        level: f64,
        pointer: Option<(f64, f64)>,
        scale: f32,
    ) {
        let host = &mut self.helper;
        host.glow_shot = None;
        let Some(tab) = self.shell.active().map(str::to_string) else {
            host.glow_shot = Some(json!({"path": path, "ok": false, "error": "no tab"}));
            return;
        };
        host.seq += 1;
        let id = host.seq;
        // Nobody waits on the answer line: the result is in the e2e's state.
        let (tx, _) = channel::<String>();
        let want = Want::GlowShot {
            path: PathBuf::from(path),
            level,
            pointer,
            scale,
        };
        host.waits.insert(id, (tx, want, Instant::now()));
        self.shell.helper_still(&tab, id);
        self.helper_drain();
    }
}

/// Draws the glow at `level` (and the pointer) over the still `png` and writes it to `path` as a PNG.
fn glow_shot(
    png: Option<&[u8]>,
    path: &Path,
    level: f64,
    pointer: Option<(f64, f64)>,
    scale: f32,
) -> Result<(), String> {
    use crate::png_image::{STILL_MAX_PIXELS, decode_png, encode_png};
    let png = png.ok_or("no still of the page")?;
    let mut img = decode_png(png, STILL_MAX_PIXELS).ok_or("the still could not be read")?;
    let look = glow::Look {
        opacity: 1.0,
        r: glow::R_OPEN,
        level: level.clamp(0.0, 1.0),
        // A fixed moment of the spin, so the pictures compare.
        angles: [300.0, 60.0],
    };
    let s = f64::from(scale);
    crate::glow_window::compose(&mut img, scale, &look, pointer.map(|(x, y)| (x * s, y * s)));
    let bytes = encode_png(&img).ok_or("the picture could not be made")?;
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// A picture of the page as the answer: shrunk to [`helper::SHOT_SIDE`], PNG, base64.
fn shot_answer(png: &[u8]) -> String {
    use crate::png_image::{STILL_MAX_PIXELS, decode_png, encode_png, shrink};
    let Some(img) = decode_png(png, STILL_MAX_PIXELS) else {
        return helper::answer_err("the picture could not be read");
    };
    let img = shrink(img, helper::SHOT_SIDE);
    let Some(bytes) = encode_png(&img) else {
        return helper::answer_err("the picture could not be made");
    };
    helper::answer_ok(json!({
        "png": base64::engine::general_purpose::STANDARD.encode(bytes),
        "width": img.width,
        "height": img.height,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_on_unless_turned_off() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("settings.json");
        assert!(actions_allowed(&f), "on with no file");
        std::fs::write(&f, r#"{"helper": {"allow_navigation": false}}"#).unwrap();
        assert!(actions_allowed(&f), "the old key does not turn them off");
        std::fs::write(&f, r#"{"helper": {"allow_actions": "no"}}"#).unwrap();
        assert!(actions_allowed(&f), "only false turns them off");
        std::fs::write(
            &f,
            r#"{"terminal": {"side": "left"}, "helper": {"allow_actions": false, "x": 1}}"#,
        )
        .unwrap();
        assert!(!actions_allowed(&f));
        // The switch keeps every other key, in the helper's object too.
        save_actions(&f, true).unwrap();
        assert!(actions_allowed(&f));
        let s = crate::settings_file::read(&f);
        assert_eq!(s.get("terminal"), json!({"side": "left"}));
        assert_eq!(s.get("helper"), json!({"allow_actions": true, "x": 1}));
        save_actions(&f, false).unwrap();
        assert!(!actions_allowed(&f));
        // A file over the old 64 KiB read is read now, and never deleted (audit 2026-12-06, 12).
        let pad = " ".repeat(70 * 1024);
        std::fs::write(
            &f,
            format!(r#"{{"helper": {{"allow_actions": false}}}}{pad}"#),
        )
        .unwrap();
        assert!(!actions_allowed(&f));
        assert!(f.exists());
    }

    /// PR 25: the glow's switch is on unless `false`, and keeps the action switch and every other key.
    #[test]
    fn the_glow_is_on_unless_turned_off() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("settings.json");
        assert!(glow_allowed(&f), "on with no file");
        std::fs::write(
            &f,
            r#"{"helper": {"allow_actions": false, "show_work": false}}"#,
        )
        .unwrap();
        assert!(!glow_allowed(&f));
        save_helper_switch(&f, "show_work", true).unwrap();
        assert!(glow_allowed(&f));
        assert!(!actions_allowed(&f), "the other switch kept");
        let mut h = Host::new(d.path());
        assert!(h.show_glow);
        h.glow.turn_start(0.0);
        h.pointer.go(0.0, (1.0, 1.0), true, (0.0, 0.0), false);
        h.set_show_glow(false);
        assert!(crate::settings_writer::flush_within(
            crate::settings_writer::CLOSE_WITHIN
        ));
        assert!(!h.show_glow && !glow_allowed(&f));
        assert!(
            !h.glow.visible() && !h.pointer.shown(),
            "off takes the glow away at once"
        );
        assert_eq!(h.glow.ended(), "off");
    }

    /// Review of PR 25: a page's text or picture whose answer never comes keeps the glow grown only while its
    /// request can still be answered, and is dropped (with the pointer's asks) after [`WAIT_DROP`].
    #[test]
    fn a_lost_wait_does_not_keep_the_glow_grown() {
        let d = tempfile::tempdir().unwrap();
        let mut h = Host::new(d.path());
        assert!(!h.busy());
        let now = Instant::now();
        let (tx, _rx) = channel::<String>();
        h.waits.insert(1, (tx, Want::Shot(String::new()), now));
        h.pointer_asks.insert(2, ("t1".into(), now));
        assert!(h.busy());
        // Past the pipe's wait it no longer counts as work, though it is still kept.
        if let Some(old) = now.checked_sub(WAIT_BUSY + Duration::from_secs(1)) {
            let (tx, _rx) = channel::<String>();
            let mut h2 = Host::new(d.path());
            h2.waits.insert(3, (tx, Want::Shot(String::new()), old));
            assert!(!h2.busy());
            assert_eq!(h2.waits.len(), 1);
        }
        h.prune(now + Duration::from_secs(1));
        assert_eq!((h.waits.len(), h.pointer_asks.len()), (1, 1));
        h.prune(now + WAIT_DROP + Duration::from_secs(1));
        assert!(h.waits.is_empty() && h.pointer_asks.is_empty());
        assert!(!h.busy());
    }

    /// PR 37 (Max, 2026-12-09): the prompt hook starts the turn dark, with the glow's switch on or off: a glow left
    /// on leaves, the pointer's queue empties, nothing is counted. The turn's first browser action brings it in; a
    /// list of the tabs alone does not, the hook's own requests never do.
    #[test]
    fn the_prompt_starts_dark_and_the_first_action_lights() {
        let d = tempfile::tempdir().unwrap();
        let mut h = Host::new(d.path());
        assert!(h.glow_request("click"));
        assert!(h.glow.on());
        h.pointer_goes.push((1.0, 2.0, true));
        let turns = h.glow.turns();
        h.turn_begin();
        assert!(!h.glow.on(), "the prompt ends the glow left on");
        assert!(h.pointer_goes.is_empty());
        assert_eq!(h.glow.turns(), turns);
        for m in ["hello", "page", "turn", "tabs", "no_such_method"] {
            assert!(!h.glow_request(m), "{m}");
            assert!(!h.glow.on(), "{m} lit the glow");
        }
        assert!(h.glow_request("snapshot"));
        assert!(h.glow.on());
        assert_eq!(h.glow.turns(), turns + 1);
        assert!(h.glow_request("tabs"), "the tabs grow a glow already on");
        assert_eq!(h.glow.turns(), turns + 1);
        // With the switch off the prompt still resets, and nothing lights.
        h.show_glow = false;
        h.pointer_goes.push((1.0, 2.0, false));
        h.turn_begin();
        assert!(!h.glow.on() && h.pointer_goes.is_empty());
        assert!(!h.glow_request("click"));
        assert!(!h.glow.on());
    }

    /// Review of PR 37: a wait begun before the prompt (an action interrupted in the last turn) does not count as the
    /// new turn's work; one begun after it does.
    #[test]
    fn work_from_the_last_turn_is_not_busy() {
        let d = tempfile::tempdir().unwrap();
        let mut h = Host::new(d.path());
        let (tx, _rx) = channel::<String>();
        h.waits
            .insert(1, (tx, Want::Shot(String::new()), Instant::now()));
        assert!(h.busy());
        std::thread::sleep(Duration::from_millis(5));
        h.turn_begin();
        assert!(!h.busy(), "the last turn's wait is left out");
        let (tx, _rx) = channel::<String>();
        h.waits
            .insert(2, (tx, Want::Shot(String::new()), Instant::now()));
        assert!(h.busy());
    }

    /// PR 25: the hook's own requests are not Claude at work; the requests answered at once grow the glow a moment.
    #[test]
    fn which_requests_count_as_work() {
        // Nor do they end the send dot's wait (the card, the question and the notice end it their own way).
        for m in [
            "hello", "page", "turn", "session", "card", "question", "notice",
        ] {
            assert!(quiet(m), "{m}");
        }
        for m in ["snapshot", "click", "page_text", "screenshot", "navigate"] {
            assert!(!quiet(m), "{m}");
        }
        for m in ["navigate", "open_tab", "switch_tab", "tabs"] {
            assert!(instant(m), "{m}");
        }
        for m in ["click", "type", "wait", "snapshot"] {
            assert!(!instant(m), "{m}");
        }
    }

    /// PR 25: Claude's pointer goes where a step presses or wheels, and to the box of a field it focuses to type.
    #[test]
    fn the_pointer_follows_presses_wheels_and_focus() {
        let call = |method: &str, params: Value| Call {
            id: 1,
            method: method.into(),
            params,
        };
        let (goes, focus) = pointer_of(&[
            call(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": 1.0, "y": 2.0}),
            ),
            call(
                "Input.dispatchMouseEvent",
                json!({"type": "mousePressed", "x": 10.5, "y": 20.0}),
            ),
            call(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseReleased", "x": 10.5, "y": 20.0}),
            ),
            call(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseWheel", "x": 300.0, "y": 200.0, "deltaY": 100}),
            ),
            call("DOM.focus", json!({"backendNodeId": 42})),
            call("Input.insertText", json!({"text": "x"})),
        ]);
        assert_eq!(goes, vec![(10.5, 20.0, true), (300.0, 200.0, false)]);
        assert_eq!(focus, vec![42]);
        assert_eq!(
            quad_middle(r#"{"quads": [[10, 20, 30, 20, 30, 40, 10, 40]]}"#),
            Some((20.0, 30.0))
        );
        assert_eq!(quad_middle(r#"{"quads": []}"#), None);
        assert_eq!(quad_middle(r#"{"quads": [[1, 2]]}"#), None);
        assert_eq!(quad_middle("not json"), None);
    }

    #[test]
    fn requests_become_actions() {
        assert_eq!(op_of("snapshot", &json!({})).unwrap(), Op::Look);
        assert!(matches!(
            op_of("click", &json!({"ref": "e2"})).unwrap(),
            Op::Click {
                target: Target::Ref(_),
                button: Button::Left,
                double: false
            }
        ));
        assert!(op_of("click", &json!({})).is_err());
        assert!(op_of("click", &json!({"ref": "e1", "button": "side"})).is_err());
        assert!(matches!(
            op_of("wait", &json!({"text": "Results", "timeout_ms": 99_999})).unwrap(),
            Op::Wait {
                what: WaitFor::Text(_),
                timeout_ms: 30_000
            }
        ));
        assert!(matches!(
            op_of("wait", &json!({"load": true})).unwrap(),
            Op::Wait {
                what: WaitFor::Load,
                ..
            }
        ));
        assert!(op_of("press", &json!({"key": "Nope+x"})).is_err());
        assert!(op_of("eval", &json!({})).is_err());
        let long = "x".repeat(act_web::TYPE_MAX + 1);
        assert!(op_of("type", &json!({"text": long})).is_err());
        // A covered click's error keeps its mark for the MCP side's fence.
        let e = JobError {
            fail: act_job::Fail::Covered,
            message: "div: Cookies".into(),
        };
        let err = helper::parse_answer(&job_error(&e)).unwrap_err();
        assert!(err.starts_with(helper::COVERED), "{err}");
    }

    #[test]
    fn a_load_wait_holds_until_the_navigation_begins_and_ends() {
        let t0 = Instant::now();
        let mark = NavMark {
            doc: 5,
            committed: "https://a.example/".into(),
            at: t0,
        };
        let m = Some(&mark);
        // Sent, not begun: the page being left is complete, but the wait is held.
        assert!(load_held(false, 5, "https://a.example/", m, t0));
        // Begun, under way: held.
        assert!(load_held(true, 6, "https://a.example/", m, t0));
        // Ended in a new document: not held.
        assert!(!load_held(false, 7, "https://b.example/", m, t0));
        // A reload: the same address, a new document.
        assert!(!load_held(false, 6, "https://a.example/", m, t0));
        // Back to a `pushState` entry: no navigation, only a step inside the page.
        assert!(!load_held(false, 5, "https://a.example/#2", m, t0));
        // A navigation that never began holds no wait for ever.
        assert!(!load_held(
            false,
            5,
            "https://a.example/",
            m,
            t0 + NAV_MARK_MAX
        ));
        // No mark (a click that loads a page): only loading holds.
        assert!(!load_held(false, 5, "https://a.example/", None, t0));
        assert!(load_held(true, 5, "https://a.example/", None, t0));
    }

    #[test]
    fn tokens_are_random_hex() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn a_shot_is_shrunk_and_encoded() {
        let img = crate::png_image::Rgba {
            width: 3200,
            height: 100,
            pixels: vec![200; 3200 * 100 * 4],
        };
        let png = crate::png_image::encode_png(&img).unwrap();
        let a = helper::parse_answer(&shot_answer(&png)).unwrap();
        assert_eq!(a["width"], 1600);
        assert!(a["png"].as_str().unwrap().len() > 10);
        assert!(helper::parse_answer(&shot_answer(b"nope")).is_err());
    }
}
