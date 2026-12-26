//! Always-on diagnostics for `<profile>\logs\fb.log` (docs/logging.md): one line for each tab action with its
//! parts, slow pieces of the UI thread, a stall watchdog, panics, and the log file's own writer (a thread, with
//! rotation). Nothing here ever holds an address, a title or typed text: tab ids, fixed words and numbers only.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The log target of the action lines: `FB_LOG=info,diag=debug` shows every action, not only the slow ones.
pub const TARGET: &str = "diag";

/// An action that waits for a page and has none by now is logged as it stands.
pub const ACTION_LIMIT: Duration = Duration::from_secs(10);
/// A piece of the UI thread's work that took longer is logged.
pub const SLOW_SPAN: Duration = Duration::from_millis(50);
/// One turn of the event loop (its timers, events and drawing) that took longer is logged.
pub const SLOW_TURN: Duration = Duration::from_millis(100);
/// The event loop's heartbeat (the app's 50 ms tick) may be this old before it is a stall: 150 ms and one tick.
pub const STALL_AFTER: Duration = Duration::from_millis(200);
/// The watchdog's own 100 ms took this long: the PC slept, and the window's silence is not told.
const PC_SLEPT: Duration = Duration::from_secs(10);
/// `fb.log` is moved to `fb.log.1` when it passes this size.
pub const LOG_MAX: u64 = 2 * 1024 * 1024;

// ---- the actions (pure) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    NewTab,
    CloseTab,
    SwitchTab,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::NewTab => "new-tab",
            Kind::CloseTab => "close-tab",
            Kind::SwitchTab => "switch-tab",
        }
    }
}

#[derive(Debug)]
struct Action {
    kind: Kind,
    tab: String,
    start: Instant,
    /// A view was opened for the tab: the action ends when its page is ready, not at the first sync.
    waits: bool,
    synced: bool,
    /// The "still not done" line was written for it.
    told: bool,
    /// Name and milliseconds, in the order they came; a name that comes again adds up.
    parts: Vec<(&'static str, u64)>,
    note: String,
}

impl Action {
    fn add(&mut self, name: &'static str, ms: u64) {
        match self.parts.iter_mut().find(|p| p.0 == name) {
            Some(p) => p.1 += ms,
            None => self.parts.push((name, ms)),
        }
    }

    fn line(&self, done: &str, now: Instant) -> Line {
        let total = now.saturating_duration_since(self.start);
        let mut text = format!(
            "action={} tab={} total_ms={} done={done}",
            self.kind.word(),
            self.tab,
            total.as_millis()
        );
        for (name, ms) in &self.parts {
            let _ = write!(text, " {name}={ms}");
        }
        text.push_str(&self.note);
        Line { total, text }
    }
}

/// A finished action's line.
#[derive(Debug)]
pub struct Line {
    pub total: Duration,
    pub text: String,
}

/// The actions under way, one per tab.
#[derive(Default)]
pub struct Actions {
    open: Vec<Action>,
}

impl Actions {
    /// A new action of `tab`. One still open for it is given back as it stands.
    pub fn begin(&mut self, kind: Kind, tab: &str, note: String, now: Instant) -> Option<Line> {
        let old = self.finish(tab, "superseded", now);
        self.open.push(Action {
            kind,
            tab: tab.to_string(),
            start: now,
            waits: false,
            synced: false,
            told: false,
            parts: Vec::new(),
            note,
        });
        old
    }

    fn of(&mut self, tab: &str) -> Option<&mut Action> {
        self.open.iter_mut().find(|a| a.tab == tab)
    }

    pub fn waits(&mut self, tab: &str) {
        if let Some(a) = self.of(tab) {
            a.waits = true;
        }
    }

    /// A part that took `ms`.
    pub fn part(&mut self, tab: &str, name: &'static str, ms: u64) {
        if let Some(a) = self.of(tab) {
            a.add(name, ms);
        }
    }

    /// A moment: its time from the action's start (the first one of a name counts).
    pub fn at(&mut self, tab: &str, name: &'static str, now: Instant) {
        if let Some(a) = self.of(tab)
            && !a.parts.iter().any(|p| p.0 == name)
        {
            let ms = millis(now.saturating_duration_since(a.start));
            a.add(name, ms);
        }
    }

    /// A word on how the action went, at the end of its line.
    pub fn note(&mut self, tab: &str, note: &str) {
        if let Some(a) = self.of(tab) {
            a.note.push(' ');
            a.note.push_str(note);
        }
    }

    /// A piece of the UI thread's work that every open action waited for.
    pub fn busy(&mut self, name: &'static str, ms: u64) {
        for a in &mut self.open {
            a.add(name, ms);
        }
    }

    /// The window showed the shell's state (a sync).
    pub fn synced(&mut self) {
        for a in &mut self.open {
            a.synced = true;
        }
    }

    pub fn finish(&mut self, tab: &str, done: &str, now: Instant) -> Option<Line> {
        let i = self.open.iter().position(|a| a.tab == tab)?;
        Some(self.open.remove(i).line(done, now))
    }

    /// The loop is free again: the actions that wait for no page are done once a sync showed them.
    pub fn turn(&mut self, now: Instant) -> Vec<Line> {
        self.drain("shown", now, |a| a.synced && !a.waits)
    }

    /// The tabs whose action is not done after [`STUCK_AFTER`], each once.
    pub fn overdue(&mut self, now: Instant) -> Vec<String> {
        let mut out = Vec::new();
        for a in &mut self.open {
            if !a.told && now.saturating_duration_since(a.start) >= STUCK_AFTER {
                a.told = true;
                out.push(a.tab.clone());
            }
        }
        out
    }

    /// The actions that waited too long.
    pub fn expire(&mut self, now: Instant) -> Vec<Line> {
        self.drain("timeout", now, |a| {
            now.saturating_duration_since(a.start) >= ACTION_LIMIT
        })
    }

    fn drain(&mut self, done: &str, now: Instant, which: impl Fn(&Action) -> bool) -> Vec<Line> {
        let mut out = Vec::new();
        self.open.retain(|a| {
            let gone = which(a);
            if gone {
                out.push(a.line(done, now));
            }
            !gone
        });
        out
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

// ---- the actions of this process ----

/// An action not done by now gets a line with the window's state.
pub const STUCK_AFTER: Duration = Duration::from_secs(2);

static ACTIONS: Mutex<Actions> = Mutex::new(Actions { open: Vec::new() });
/// What the UI thread does now, and the last piece of work that ended.
static DOING: Mutex<Doing> = Mutex::new(Doing {
    now: "start",
    ended: "none",
});
/// When each picture of a page still under way was asked for.
static STILLS: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
/// A picture not answered by now never will be (its view closed first): it is no longer counted.
const STILL_GONE: Duration = Duration::from_secs(10);

fn actions<R>(f: impl FnOnce(&mut Actions) -> R) -> R {
    f(&mut ACTIONS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Every action, so the log tells how long they usually take (a person makes few of them).
fn emit(line: &Line) {
    log::info!(target: TARGET, "{}", line.text);
}

fn emit_all(lines: Vec<Line>) {
    lines.iter().for_each(emit);
}

/// The word while the event loop waits for something to do.
const IDLE: &str = "idle";
/// The word inside a turn of the event loop, between the named pieces of work.
const LOOP: &str = "loop";

/// What the UI thread does, in fixed words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Doing {
    now: &'static str,
    ended: &'static str,
}

impl Doing {
    /// A piece of work begins: the word it began in comes back at its end.
    fn begin(&mut self, what: &'static str) -> &'static str {
        std::mem::replace(&mut self.now, what)
    }

    fn end(&mut self, what: &'static str, outer: &'static str) {
        *self = Doing {
            now: outer,
            ended: what,
        };
    }

    /// For a line of the log: between named pieces, the one that ended last helps to find the place.
    fn words(self) -> String {
        if self.now == IDLE || self.now == LOOP {
            format!("{} after={}", self.now, self.ended)
        } else {
            self.now.to_string()
        }
    }
}

fn doing<R>(f: impl FnOnce(&mut Doing) -> R) -> R {
    f(&mut DOING.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Notes what the UI thread starts to do (for the stall line). Fixed words only.
pub fn crumb(what: &'static str) {
    doing(|d| d.begin(what));
}

/// How many turns the event loop made, and when the one under way began (ms from [`EPOCH`], 0: it waits).
static TURNS: AtomicU64 = AtomicU64::new(0);
static TURN_AT: AtomicU64 = AtomicU64::new(0);

/// The event loop woke: a turn begins.
pub fn loop_woke() {
    TURNS.fetch_add(1, Relaxed);
    TURN_AT.store(since_epoch(), Relaxed);
    crumb(LOOP);
}

/// The event loop is about to wait: the turn is over.
pub fn loop_waits() {
    let at = TURN_AT.swap(0, Relaxed);
    let was = doing(|d| {
        let was = d.ended;
        d.now = IDLE;
        was
    });
    let took = since_epoch().saturating_sub(at);
    if at != 0 && took >= millis(SLOW_TURN) {
        log::info!(target: TARGET, "slow loop turn ms={took} last={was}");
    }
}

pub fn begin(kind: Kind, tab: &str) {
    crumb(kind.word());
    // Nothing of a private window is written down: with no action open, its other marks go nowhere.
    if crate::private::is_private(tab) {
        return;
    }
    let stills = stills_open();
    let note = if stills > 0 {
        format!(" stills_open={stills}")
    } else {
        String::new()
    };
    if let Some(old) = actions(|a| a.begin(kind, tab, note, Instant::now())) {
        emit(&old);
    }
}

pub fn waits(tab: &str) {
    actions(|a| a.waits(tab));
}

/// A word on how the tab's action went (fixed words only).
pub fn note(tab: &str, note: &str) {
    actions(|a| a.note(tab, note));
}

pub fn part(tab: &str, name: &'static str, took: Duration) {
    actions(|a| a.part(tab, name, millis(took)));
}

pub fn at(tab: &str, name: &'static str) {
    actions(|a| a.at(tab, name, Instant::now()));
}

pub fn finish(tab: &str, done: &str) {
    if let Some(l) = actions(|a| a.finish(tab, done, Instant::now())) {
        emit(&l);
    }
}

/// A sync ended. True when an action is open (the caller then asks for [`turn`] on the loop's next turn).
pub fn synced() -> bool {
    actions(|a| {
        a.synced();
        !a.is_empty()
    })
}

pub fn turn() {
    emit_all(actions(|a| a.turn(Instant::now())));
}

/// The tabs whose action is not done after [`STUCK_AFTER`], each told once.
pub fn overdue() -> Vec<String> {
    actions(|a| a.overdue(Instant::now()))
}

/// The pictures of pages still under way.
pub fn stills_open() -> usize {
    let mut asked = STILLS.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|at| at.elapsed() < STILL_GONE);
    asked.len()
}

pub fn still_asked(at: Instant) {
    STILLS.lock().unwrap_or_else(|e| e.into_inner()).push(at);
}

/// The answer to the picture asked for at `at`.
pub fn still_answered(at: Instant, bytes: usize) {
    let mut asked = STILLS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = asked.iter().position(|a| *a == at) {
        asked.swap_remove(i);
    }
    drop(asked);
    let took = at.elapsed();
    let level = if took >= Duration::from_millis(500) {
        log::Level::Info
    } else {
        log::Level::Debug
    };
    log::log!(target: TARGET, level, "engine=still ms={} kib={}", took.as_millis(), bytes / 1024);
}

/// A piece of the UI thread's work, timed until it is dropped: the stall line's "last", a part of every open
/// action when it took 2 ms or more, and a line of its own when it was slow.
pub struct Span {
    name: &'static str,
    /// What it began in.
    outer: &'static str,
    start: Instant,
}

pub fn span(name: &'static str) -> Span {
    Span {
        name,
        outer: doing(|d| d.begin(name)),
        start: Instant::now(),
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        let took = self.start.elapsed();
        doing(|d| d.end(self.name, self.outer));
        if took >= Duration::from_millis(2) {
            actions(|a| a.busy(self.name, millis(took)));
        }
        if took >= SLOW_SPAN {
            log::info!(target: TARGET, "slow ui={} ms={}", self.name, took.as_millis());
        }
    }
}

// ---- the start ----

/// The steps of the start so far: a name and the ms since the process began. None once they are told.
static STEPS: Mutex<Option<Vec<(&'static str, u64)>>> = Mutex::new(Some(Vec::new()));

/// A step of the start is done. Nothing after [`start_done`].
pub fn step(name: &'static str) {
    if let Some(s) = STEPS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        s.push((name, sys::process_age_ms()));
    }
}

/// The start is over with `name` (the first page loaded, or failed): one line with every step, once.
pub fn start_done(name: &'static str) {
    step(name);
    let steps = STEPS.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(steps) = steps {
        log::info!(target: TARGET, "start{}", step_words(&steps));
    }
}

fn step_words(steps: &[(&'static str, u64)]) -> String {
    let mut text = String::new();
    for (name, ms) in steps {
        let _ = write!(text, " {name}={ms}");
    }
    text
}

// ---- the stall watchdog ----

static EPOCH: OnceLock<Instant> = OnceLock::new();
/// Milliseconds from [`EPOCH`] of the last heartbeat (0: none yet).
static BEAT: AtomicU64 = AtomicU64::new(0);

fn since_epoch() -> u64 {
    millis(EPOCH.get_or_init(Instant::now).elapsed()).max(1)
}

/// The event loop is alive: the app's 50 ms tick says so. It also gives up on actions that wait too long.
pub fn beat() {
    BEAT.store(since_epoch(), Relaxed);
    emit_all(actions(|a| a.expire(Instant::now())));
}

/// The heartbeat stops for good (the quit): no stall is told from here on.
pub fn rest() {
    BEAT.store(0, Relaxed);
}

/// Starts the watchdog for the calling thread (the UI thread).
pub fn watch_this_thread() {
    let Some(thread) = sys::this_thread() else {
        log::warn!(target: TARGET, "no stall watchdog: the UI thread's handle could not be taken");
        return;
    };
    let _ = since_epoch();
    let spawned = std::thread::Builder::new()
        .name("fb-watchdog".into())
        .spawn(move || watch(&thread));
    if let Err(e) = spawned {
        log::warn!(target: TARGET, "no stall watchdog: {e}");
    }
}

struct Stall {
    since: u64,
    ui: u64,
    system: (u64, u64),
    /// What the UI thread did when the stall was seen (later it has moved on).
    last: Doing,
    /// The turns the event loop had made by then: more at the end say that it ran, but its timers did not.
    turns: u64,
    /// What Windows did with the window then (`moving`, `menu`), and whether it was the one in front.
    window: &'static str,
    front: bool,
    told: bool,
}

fn watch(thread: &sys::Thread) {
    let step = Duration::from_millis(100);
    let mut stall: Option<Stall> = None;
    let mut ui_before = thread.cpu_ms();
    loop {
        let slept = Instant::now();
        std::thread::sleep(step); // sync-ok: the watchdog's own thread
        let slept = slept.elapsed();
        let (beat, now) = (BEAT.load(Relaxed), since_epoch());
        // After a sleep of the PC the last beat is hours old: that is not a stall of the window.
        if slept > PC_SLEPT {
            stall = None;
            if beat != 0 {
                BEAT.store(now, Relaxed);
            }
        }
        if slept > Duration::from_secs(1) {
            log::warn!(
                target: TARGET,
                "the watchdog slept {} ms for 100: the whole process was held up (the PC slept or is starved)",
                slept.as_millis()
            );
        }
        let beat = BEAT.load(Relaxed);
        // The quit: a stall under way has no end to tell.
        if beat == 0 {
            stall = None;
        }
        let late = beat != 0 && now.saturating_sub(beat) >= millis(STALL_AFTER);
        match (&mut stall, late) {
            (None, true) => {
                stall = Some(Stall {
                    since: beat,
                    ui: ui_before,
                    system: sys::system_times(),
                    last: doing(|d| *d),
                    turns: TURNS.load(Relaxed),
                    window: thread.window_mode(),
                    front: sys::in_front(),
                    told: false,
                });
            }
            (Some(s), true) => {
                let age = now.saturating_sub(s.since);
                if age >= 2000 && !s.told {
                    s.told = true;
                    log::warn!(
                        target: TARGET,
                        "ui stall ongoing: {age} ms so far, last={}",
                        s.last.words()
                    );
                }
            }
            (Some(s), false) => {
                log::warn!(
                    target: TARGET,
                    "ui stall ms={} last={} ui_cpu_ms={} sys_cpu={} turns={} window={} front={}",
                    beat.saturating_sub(s.since),
                    s.last.words(),
                    thread.cpu_ms().saturating_sub(s.ui),
                    percent(s.system, sys::system_times()),
                    TURNS.load(Relaxed).saturating_sub(s.turns),
                    s.window,
                    s.front,
                );
                stall = None;
            }
            (None, false) => ui_before = thread.cpu_ms(),
        }
    }
}

/// The share of the time between two readings `(busy, total)` that the processors were busy.
fn percent(a: (u64, u64), b: (u64, u64)) -> String {
    let (busy, total) = (b.0.saturating_sub(a.0), b.1.saturating_sub(a.1));
    if total == 0 {
        return "?".into();
    }
    format!("{}%", busy.saturating_mul(100) / total)
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::Foundation::{
        DUPLICATE_SAME_ACCESS, DuplicateHandle, FILETIME, HANDLE,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId,
        GetProcessTimes, GetSystemTimes, GetThreadTimes,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, GUITHREADINFO,
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    };

    /// A real handle of one thread (kept for the run), and its id.
    pub struct Thread(usize, u32);

    pub fn this_thread() -> Option<Thread> {
        let mut h: HANDLE = std::ptr::null_mut();
        // SAFETY: the two pseudo-handles are of the caller; `h` is a valid out value.
        let ok = unsafe {
            let p = GetCurrentProcess();
            DuplicateHandle(
                p,
                GetCurrentThread(),
                p,
                &raw mut h,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        // SAFETY: a plain query.
        (ok != 0).then_some(Thread(h as usize, unsafe { GetCurrentThreadId() }))
    }

    fn zero() -> FILETIME {
        FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        }
    }

    fn units(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    /// How long this process has run.
    pub fn process_age_ms() -> u64 {
        let (mut c, mut e, mut k, mut u) = (zero(), zero(), zero(), zero());
        // SAFETY: the pseudo-handle of this process and four valid out values.
        let ok = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &raw mut c,
                &raw mut e,
                &raw mut k,
                &raw mut u,
            )
        };
        if ok == 0 {
            return 0;
        }
        let mut now = zero();
        // SAFETY: a valid out value.
        unsafe { GetSystemTimeAsFileTime(&raw mut now) };
        units(now).saturating_sub(units(c)) / 10_000
    }

    /// The window in front of all is one of this process.
    pub fn in_front() -> bool {
        let mut pid = 0;
        // SAFETY: plain queries; `pid` is a valid out value, and no window in front gives 0.
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &raw mut pid);
            pid == GetCurrentProcessId()
        }
    }

    impl Thread {
        /// What Windows does with the thread's windows: it holds the app's timers while one is moved or sized.
        pub fn window_mode(&self) -> &'static str {
            // SAFETY: plain old data; all zeroes is a valid value of it.
            let mut g: GUITHREADINFO = unsafe { std::mem::zeroed() };
            g.cbSize = u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(0);
            // SAFETY: a valid in-out value of the size it says; an ended thread fails the call.
            if unsafe { GetGUIThreadInfo(self.1, &raw mut g) } == 0 {
                return "?";
            }
            if g.flags & GUI_INMOVESIZE != 0 {
                "moving"
            } else if g.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE) != 0 {
                "menu"
            } else {
                "still"
            }
        }

        pub fn cpu_ms(&self) -> u64 {
            let (mut c, mut e, mut k, mut u) = (zero(), zero(), zero(), zero());
            // SAFETY: a live thread handle and four valid out values.
            let ok = unsafe {
                GetThreadTimes(
                    self.0 as HANDLE,
                    &raw mut c,
                    &raw mut e,
                    &raw mut k,
                    &raw mut u,
                )
            };
            if ok == 0 {
                return 0;
            }
            (units(k) + units(u)) / 10_000
        }
    }

    /// The processors' `(busy, total)` time since the start of Windows.
    pub fn system_times() -> (u64, u64) {
        let (mut idle, mut kernel, mut user) = (zero(), zero(), zero());
        // SAFETY: three valid out values.
        if unsafe { GetSystemTimes(&raw mut idle, &raw mut kernel, &raw mut user) } == 0 {
            return (0, 0);
        }
        let total = units(kernel) + units(user);
        (total.saturating_sub(units(idle)), total)
    }
}

#[cfg(not(windows))]
mod sys {
    pub struct Thread;
    pub fn this_thread() -> Option<Thread> {
        None
    }
    impl Thread {
        pub fn cpu_ms(&self) -> u64 {
            0
        }
        pub fn window_mode(&self) -> &'static str {
            "?"
        }
    }
    pub fn process_age_ms() -> u64 {
        0
    }
    pub fn in_front() -> bool {
        false
    }
    pub fn system_times() -> (u64, u64) {
        (0, 0)
    }
}

// ---- the log file ----

enum Msg {
    Bytes(Vec<u8>),
    Flush(SyncSender<()>),
}

static WRITER: OnceLock<SyncSender<Msg>> = OnceLock::new();
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);
static PANICKING: AtomicBool = AtomicBool::new(false);

/// The logger's target: hands each line to the writer's thread and never waits (a full queue drops the line and
/// counts it).
pub struct LogPipe(SyncSender<Msg>);

impl Write for LogPipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.try_send(Msg::Bytes(buf.to_vec())).is_err() {
            DROPPED.fetch_add(1, Relaxed);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The log file at `path` with a thread of its own. None when neither could be made.
pub fn log_pipe(path: PathBuf) -> Option<LogPipe> {
    let file = RotatingFile::open(path.clone(), LOG_MAX)?;
    let (tx, rx) = sync_channel(2048);
    std::thread::Builder::new()
        .name("fb-log".into())
        .spawn(move || write_lines(&rx, file))
        .ok()?;
    let _ = LOG_PATH.set(path);
    let _ = WRITER.set(tx.clone());
    Some(LogPipe(tx))
}

fn write_lines(rx: &Receiver<Msg>, mut file: RotatingFile) {
    // sync-ok: the log's own thread
    while let Ok(m) = rx.recv() {
        let dropped = DROPPED.swap(0, Relaxed);
        if dropped > 0 {
            file.write(
                format!("({dropped} log lines were dropped: the file was slow)\n").as_bytes(),
            );
        }
        match m {
            Msg::Bytes(b) => file.write(&b),
            Msg::Flush(done) => {
                let _ = done.try_send(());
            }
        }
    }
}

/// Waits until the lines asked for so far are in the file, for at most `max`.
pub fn flush_log(max: Duration) {
    if let Some(tx) = WRITER.get() {
        let (done, wait) = sync_channel(1);
        if tx.try_send(Msg::Flush(done)).is_ok() {
            let _ = wait.recv_timeout(max); // sync-ok: the quit, bounded by `max`
        }
    }
}

/// A file that is moved to `<name>.1` (the one before goes) when it would pass `max`.
pub struct RotatingFile {
    path: PathBuf,
    max: u64,
    file: Option<File>,
    size: u64,
}

impl RotatingFile {
    pub fn open(path: PathBuf, max: u64) -> Option<Self> {
        let mut f = Self {
            path,
            max,
            file: None,
            size: 0,
        };
        f.reopen();
        f.file.is_some().then_some(f)
    }

    fn reopen(&mut self) {
        self.file = append(&self.path);
        self.size = self
            .file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map_or(0, |m| m.len());
    }

    pub fn write(&mut self, bytes: &[u8]) {
        if self.size > 0 && self.size + bytes.len() as u64 > self.max {
            let mut old = self.path.clone().into_os_string();
            old.push(".1");
            self.file = None;
            // A file another program holds cannot be moved: it is emptied, so it never grows without end.
            // sync-ok: the log's own thread
            if std::fs::rename(&self.path, old).is_err() {
                let _ = File::create(&self.path); // sync-ok: the log's own thread
            }
            self.reopen();
        }
        if let Some(f) = self.file.as_mut()
            && f.write_all(bytes).is_ok()
        {
            self.size += bytes.len() as u64;
        }
    }
}

fn append(path: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// A panic goes to the log file at once (not through the queue: the process may end), with where it was.
pub fn log_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A panic inside this hook must not start over.
        if !PANICKING.swap(true, Relaxed) {
            let place = info
                .location()
                .map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
            let thread = std::thread::current();
            let trace = std::backtrace::Backtrace::force_capture();
            if let Some(mut f) = LOG_PATH.get().and_then(|p| append(p)) {
                // The message is left out: it may hold what the person typed or a page's address.
                let _ = writeln!(
                    f,
                    "PANIC thread={} at={place} last={}\n{trace}",
                    thread.name().unwrap_or("?"),
                    doing(|d| *d).words(),
                );
            }
            PANICKING.store(false, Relaxed);
        }
        before(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn a_stuck_action_is_told_once_after_two_seconds() {
        let t0 = Instant::now();
        let mut a = Actions::default();
        let _ = a.begin(Kind::NewTab, "t1", String::new(), t0);
        assert!(
            a.overdue(t0 + STUCK_AFTER - Duration::from_millis(1))
                .is_empty()
        );
        assert_eq!(a.overdue(t0 + STUCK_AFTER), ["t1"]);
        assert!(a.overdue(t0 + STUCK_AFTER * 2).is_empty());
    }

    #[test]
    fn an_action_that_waits_ends_with_its_page_and_says_its_parts() {
        let t = Instant::now();
        let mut a = Actions::default();
        assert!(a.begin(Kind::NewTab, "t2", String::new(), t).is_none());
        a.waits("t2");
        a.busy("sync", 12);
        a.busy("sync", 3);
        a.synced();
        assert!(a.turn(at(t, 20)).is_empty(), "it waits for the page");
        a.at("t2", "ready_at", at(t, 300));
        a.at("t2", "ready_at", at(t, 900));
        let line = a.finish("t2", "ready", at(t, 310)).expect("open");
        assert_eq!(
            line.text,
            "action=new-tab tab=t2 total_ms=310 done=ready sync=15 ready_at=300"
        );
        assert!(a.is_empty());
    }

    #[test]
    fn an_action_with_no_page_ends_once_shown_and_a_hung_one_times_out() {
        let t = Instant::now();
        let mut a = Actions::default();
        let _ = a.begin(Kind::CloseTab, "t1", String::new(), t);
        assert!(a.turn(at(t, 1)).is_empty(), "not synced yet");
        a.synced();
        assert_eq!(a.turn(at(t, 2)).len(), 1);
        let _ = a.begin(Kind::NewTab, "t3", String::new(), t);
        a.waits("t3");
        assert!(a.expire(at(t, 9_999)).is_empty());
        let lines = a.expire(at(t, 10_000));
        assert!(lines[0].text.ends_with("done=timeout"), "{}", lines[0].text);
    }

    #[test]
    fn a_tabs_next_action_gives_the_open_one_back() {
        let t = Instant::now();
        let mut a = Actions::default();
        let _ = a.begin(Kind::NewTab, "t4", String::new(), t);
        let old = a.begin(Kind::CloseTab, "t4", String::new(), at(t, 5));
        assert!(old.expect("given back").text.contains("done=superseded"));
    }

    #[test]
    fn the_log_file_moves_on_at_its_size() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("x.log");
        let mut f = RotatingFile::open(path.clone(), 10).expect("opened");
        for line in [b"aaaaaaaa\n", b"bbbbbbbb\n", b"cccccccc\n"] {
            f.write(line);
        }
        let read = |p: &Path| std::fs::read_to_string(p).expect("read");
        assert_eq!(read(&path), "cccccccc\n");
        assert_eq!(read(&dir.path().join("x.log.1")), "bbbbbbbb\n");
    }

    #[test]
    fn a_log_file_that_cannot_be_moved_is_emptied() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("x.log");
        // A folder with a file in it stands where the old log would go: the move fails.
        std::fs::create_dir_all(dir.path().join("x.log.1").join("in")).expect("in the way");
        let mut f = RotatingFile::open(path.clone(), 10).expect("opened");
        f.write(b"aaaaaaaa\n");
        f.write(b"bbbbbbbb\n");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "bbbbbbbb\n");
    }

    #[test]
    fn work_inside_work_gives_the_outer_word_back() {
        let mut d = Doing {
            now: LOOP,
            ended: "none",
        };
        let outer = d.begin("tick");
        let inner = d.begin("sync");
        assert_eq!((outer, inner), (LOOP, "tick"));
        assert_eq!(d.words(), "sync");
        d.end("sync", inner);
        assert_eq!(d.words(), "tick");
        d.end("tick", outer);
        assert_eq!(d.words(), "loop after=tick");
        d.now = IDLE;
        assert_eq!(d.words(), "idle after=tick");
    }

    #[test]
    fn a_note_ends_the_actions_line() {
        let t = Instant::now();
        let mut a = Actions::default();
        let _ = a.begin(Kind::NewTab, "t5", " stills_open=1".into(), t);
        a.note("t5", "made_ahead=no");
        let line = a.finish("t5", "loaded", at(t, 7)).expect("open");
        assert_eq!(
            line.text,
            "action=new-tab tab=t5 total_ms=7 done=loaded stills_open=1 made_ahead=no"
        );
    }

    #[test]
    fn the_steps_of_the_start_are_told_in_order() {
        assert_eq!(
            step_words(&[("log", 12), ("shown", 90)]),
            " log=12 shown=90"
        );
        assert!(sys::process_age_ms() < 24 * 3600 * 1000);
    }

    #[test]
    fn busy_time_is_a_share_of_the_total() {
        assert_eq!(percent((10, 100), (60, 200)), "50%");
        assert_eq!(percent((1, 1), (1, 1)), "?");
    }
}
