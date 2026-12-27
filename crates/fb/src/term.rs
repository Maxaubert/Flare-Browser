//! The terminal panel's glue (plan PR 8, spec section 11): its tabs, each a shell in the bundled ConPTY with the
//! emulator from `fb-term`, and the grid painted on the CPU (`fb-render`) into a Slint image.
//!
//! Nothing here exists before the person first opens the panel: no PTY, no shell, no font database (spec 10.1,
//! lever 5). Each tab has one worker thread that starts the shell (the start blocks) and then reads its output,
//! and one writer thread that owns the pipe into the shell, so the UI thread never waits on the console host.
//! A quit ends every shell with a time limit ([`Panel::close_within`]): the UI thread waits for them at most 2 s,
//! once, at the end. The first open loads the font database on the UI thread (one time, logged with its
//! duration).

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fb_render::color::Palette;
use fb_render::cpu::{RgbaImage, paint_scene, repaint_scene};
use fb_render::decor::{Decor, DecorInk, build_scene_decor, hair_px};
use fb_render::glyph::GlyphSource;
use fb_render::grid::Grid;
use fb_render::hit::hit_cell;
use fb_render::metrics::{BASE_FONT_PX, CellMetrics, cell_metrics_at, grid_dims};
use fb_render::raster::{DEFAULT_FAMILIES, Rasterizer};
use fb_render::scene::Scene;
use fb_term::click_caret::MouseTracking;
use fb_term::emulator::{DecorReq, Emulator, TermEvent};
use fb_term::keys::KeyEvent;
use fb_term::link_scan::LinkTarget;
use fb_term::link_target::LinkAction;
use fb_term::mouse_report::{MouseButton, MouseKind, MouseMods};
use fb_term::pty::{PortableSpawner, PtyProcess, PtySpawner, SpawnSpec};
use fb_term::wheel::{WheelAction, WheelContext};

use crate::term_caret::CursorStop;
use crate::term_mouse::{MouseModes, MouseRouter, PtrIn, Route, take_notches, wheel_route};

/// The longest paste written to a shell, in UTF-16 units (a bigger clipboard text is refused).
pub const PASTE_MAX: usize = 1 << 20;
/// How long a find keystroke may count matches on the UI thread before the tick takes over.
const FIND_BURST: Duration = Duration::from_millis(8);

/// The find count walks in time-boxed slices: a few now (a panel this size usually finishes in them), the rest one
/// per tick ([`Panel::find_tick`]), so a long scrollback never holds the UI thread or the reader.
fn count_burst(emu: &mut Emulator) {
    let clock = Instant::now();
    let now = move || clock.elapsed().as_secs_f64() * 1000.0;
    while emu.find_busy() && clock.elapsed() < FIND_BURST {
        emu.find_step(&now);
    }
}
/// The shortest gap between two recounts of the find matches while output arrives.
const FIND_REFRESH_GAP: Duration = Duration::from_millis(200);
/// The rows of the screen the e2e state carries (the last ones of the live screen).
const STATE_ROWS: usize = 60;
/// The most AI sessions a tab keeps watched (`Panel::ai_started`).
const AI_KEPT: usize = 4;
/// After a shell exits on its own, how long its last output has to arrive before the console host is closed.
const EXIT_GRACE: Duration = Duration::from_millis(150);
/// A shell that fails within this time of its start failed to start (a broken profile script): its tab stays.
const EARLY_EXIT: Duration = Duration::from_secs(2);

/// Pure: a shell's exit keeps its tab, with the reason, when it failed (any code but 0, or none) soon after its
/// start. An `exit` the person typed later (any code) closes the tab (review of PR 31, 3: the error text vanished).
fn early_failure(code: Option<u32>, lived: Duration) -> bool {
    code != Some(0) && lived < EARLY_EXIT
}

fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// What one tab's threads and the UI thread share.
struct Shared {
    emu: Mutex<Emulator>,
    /// Bytes for the shell, to the writer thread. None once the tab is closing.
    input: Mutex<Option<Sender<Vec<u8>>>>,
    pty: Mutex<Option<Box<dyn PtyProcess>>>,
    pid: AtomicU32,
    /// Output (or an end) arrived since the last paint.
    dirty: AtomicBool,
    /// Chunks of output read so far (find counts again when it moves).
    output: AtomicU64,
    /// The shell has ended, or never started.
    ended: AtomicBool,
    /// The tab is being closed: a shell that starts now is ended at once.
    closing: AtomicBool,
    error: Mutex<Option<String>>,
    title: Mutex<String>,
    /// The size the UI last asked for (cols, rows); the worker applies it once the shell exists.
    size: Mutex<(u16, u16)>,
    /// Where the cursor stood after each read of output, for the magnifiers' caret hold (PR 27,
    /// `term_caret.rs`); at most [`crate::term_caret::STOPS_KEPT`], taken each tick.
    stops: Mutex<Vec<CursorStop>>,
}

impl Shared {
    fn send(&self, bytes: Vec<u8>) {
        if let Some(tx) = lk(&self.input).as_ref() {
            let _ = tx.send(bytes);
        }
    }
}

/// How a shell is started.
#[derive(Clone, Debug)]
pub struct StartOpts {
    /// The e2e run: the shell starts without the person's profile scripts (`-NoProfile`), so a test never runs
    /// them and a slow profile never makes a test wait.
    pub e2e: bool,
    pub cols: u16,
    pub rows: u16,
}

/// What a new tab types into its shell first (PR 28), and the tool's name for its loading cover (PR 30; None: no
/// cover).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartCmd {
    pub bytes: Vec<u8>,
    pub name: Option<String>,
}

/// One terminal tab.
pub struct TermTab {
    pub id: u64,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    /// A start command's wait (PR 30): the loading cover shows over the tab until it ends.
    pub loading: Option<crate::term_ready::Loading>,
    /// The helper's MCP servers that said they run in this tab (the `session` request). Each lives exactly as long as
    /// the Claude Code session that started it, so one still running means Claude runs in this tab
    /// (docs/quick-message.md 2.1).
    ai: Vec<fb_win::proc_watch::ProcWatch>,
    /// The agent that runs in this tab, with its model (docs/quick-message.md 2.7): the one the quick message bar
    /// started, or the one its start line names ([`Panel::watch_agents`]). Cleared when an agent with no hooks ends.
    pub agent: Option<crate::quick_agent::Running>,
    /// What the tab typed into its shell first (its start command, no line end).
    pub start_line: Option<String>,
    /// The process of an agent with no hooks (the shell's child once the agent was up): the bar writes to it only while
    /// this process runs, so a program started later in the same shell never gets its texts.
    agent_proc: Option<fb_win::proc_watch::ProcWatch>,
    /// When the agent's process was first looked for, and whether the start line was read for its agent.
    agent_look: Option<Instant>,
    agent_checked: bool,
    /// When the shell's children are looked at next for the agent's process (a snapshot of every process: at most
    /// every [`AGENT_LOOK_EVERY`]).
    agent_next_look: Option<Instant>,
    /// Since when the agent with no hooks has had bracketed paste on, and whether it settled ([`AGENT_SETTLE`] of it,
    /// latched once per start: a streaming answer does not undo it).
    paste_since: Option<Instant>,
    agent_settled: bool,
    /// The bar wrote to this agent start: its start screen is over, and its screen is not read for start prompts.
    agent_written: bool,
    /// The person typed into it, or the bar wrote to it, since the agent's start: the agent list reads its screen for
    /// start prompts only before that (an answer may hold any words). The send gate has its own rule.
    touched: bool,
    /// The local address on its screen, offered in the header (docs/localhost.md).
    offers: crate::local_page::Offers,
}

/// The shell a tab starts: PowerShell 7 when it is installed, else Windows PowerShell (`fb_shells`). The first
/// call probes (BLOCKING): the start worker only.
fn pick_shell(e2e: bool) -> Option<(String, String, Vec<String>)> {
    let list = fb_shells::detect::cached_shells();
    let def = fb_shells::list::shell_by_id(None, list)?;
    let mut args = def.args.clone();
    if e2e && (def.id == "pwsh" || def.id == "powershell") {
        args.insert(0, "-NoProfile".into());
    }
    Some((def.id.clone(), def.exe.clone(), args))
}

/// The shell's environment: this process's through `fb_shells::env::pty_env` (another app's session and tab
/// variables dropped, the terminal's own TERM and COLORTERM), with the tab's id as `FB_TERM_ID`.
fn shell_env(id: u64, shell_id: &str) -> Vec<(String, String)> {
    let from: Vec<(String, String)> = std::env::vars().collect();
    let mut drop = vec![fb_win::names::ENV_TERM_ID];
    drop.extend(crate::helper_host::ENV_NAMES);
    let mut env = fb_shells::env::pty_env(&from, Some(shell_id), &drop);
    env.push((fb_win::names::ENV_TERM_ID.into(), id.to_string()));
    crate::helper_host::add_env(&mut env);
    env
}

/// The folder a shell starts in: the person's home folder.
fn home_dir() -> String {
    std::env::var("USERPROFILE")
        .ok()
        .filter(|h| std::path::Path::new(h).is_dir())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|d| d.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "C:\\".into())
}

impl TermTab {
    /// Starts a tab: its emulator now, its shell on a worker.
    pub fn start(id: u64, opts: StartOpts) -> std::io::Result<Self> {
        let (tx, rx) = channel::<Vec<u8>>();
        let shared = Arc::new(Shared {
            emu: Mutex::new(Emulator::new(
                usize::from(opts.cols.max(2)),
                usize::from(opts.rows.max(1)),
            )),
            input: Mutex::new(Some(tx)),
            pty: Mutex::new(None),
            pid: AtomicU32::new(0),
            dirty: AtomicBool::new(true),
            output: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            error: Mutex::new(None),
            title: Mutex::new(String::new()),
            size: Mutex::new((opts.cols.max(2), opts.rows.max(1))),
            stops: Mutex::new(Vec::new()),
        });
        let (writer_rx, writer_slot) = (rx, Arc::new(Mutex::new(None::<Box<dyn Write + Send>>)));
        let w_slot = Arc::clone(&writer_slot);
        let writer = std::thread::Builder::new()
            .name("fb-term-write".into())
            .spawn(move || writer_loop(writer_rx, w_slot))?;
        let sh = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("fb-term-read".into())
            .spawn(move || run_shell(id, opts, sh, writer_slot))?;
        Ok(Self {
            id,
            shared,
            worker: Some(worker),
            writer: Some(writer),
            loading: None,
            ai: Vec::new(),
            agent: None,
            start_line: None,
            agent_proc: None,
            agent_look: None,
            agent_checked: false,
            agent_next_look: None,
            paste_since: None,
            agent_settled: false,
            agent_written: false,
            touched: false,
            offers: Default::default(),
        })
    }

    /// A tab with no shell and nothing new to paint (tests: the panel's frame logic).
    #[cfg(test)]
    fn idle(id: u64) -> Self {
        Self::listened(id).0
    }

    /// A tab with no shell whose writes the test reads.
    #[cfg(test)]
    fn listened(id: u64) -> (Self, std::sync::mpsc::Receiver<Vec<u8>>) {
        let (tx, rx) = channel::<Vec<u8>>();
        let tab = Self {
            id,
            shared: Arc::new(Shared {
                emu: Mutex::new(Emulator::new(20, 5)),
                input: Mutex::new(Some(tx)),
                pty: Mutex::new(None),
                pid: AtomicU32::new(0),
                dirty: AtomicBool::new(false),
                output: AtomicU64::new(0),
                ended: AtomicBool::new(false),
                closing: AtomicBool::new(false),
                error: Mutex::new(None),
                title: Mutex::new(String::new()),
                size: Mutex::new((20, 5)),
                stops: Mutex::new(Vec::new()),
            }),
            worker: None,
            writer: None,
            loading: None,
            ai: Vec::new(),
            agent: None,
            start_line: None,
            agent_proc: None,
            agent_look: None,
            agent_checked: false,
            agent_next_look: None,
            paste_since: None,
            agent_settled: false,
            agent_written: false,
            touched: false,
            offers: Default::default(),
        };
        (tab, rx)
    }

    pub fn pid(&self) -> u32 {
        self.shared.pid.load(Ordering::SeqCst)
    }

    /// A Claude Code session with the helper's hooks runs here (its MCP server said so and still runs).
    pub fn hooked(&self) -> bool {
        self.ai.iter().any(fb_win::proc_watch::ProcWatch::alive)
    }

    /// Claude Code was started in this tab and its helper has not said so: it still connects, or it waits for the person
    /// (a sign-in, the folder's trust). The shell's child is the app's own launcher, `claude.exe`, whoever typed the
    /// line. A snapshot of every process: not on every frame.
    pub fn claude_comes(&self) -> bool {
        !self.ended()
            && self.loading.is_none()
            && !self.hooked()
            && is_claude(&fb_win::proc_watch::children(self.pid()))
    }

    /// The person typed into it.
    pub fn typed_in(&self) -> bool {
        self.touched
    }

    /// A program runs in the tab's shell (not one of the prompt's own helpers).
    pub fn runs(&self) -> bool {
        !self.ended() && agent_child(&fb_win::proc_watch::children(self.pid()), None).is_some()
    }

    /// The agent's process, and all that was learned of it, are forgotten (it ended, or another start begins).
    fn forget_agent_proc(&mut self) {
        self.agent_proc = None;
        self.agent_look = None;
        self.agent_next_look = None;
        self.paste_since = None;
        self.agent_settled = false;
        self.agent_written = false;
        self.touched = false;
    }

    /// The agent with no hooks in this tab shows one of its start prompts on the screen's last rows.
    fn agent_prompt(&self) -> bool {
        let emu = self.emu();
        let rows = emu.rows();
        let from = rows.saturating_sub(crate::quick_send::PROMPT_ROWS);
        let lines: Vec<String> = (from..rows)
            .map(|r| emu.row_text(i32::try_from(r).unwrap_or(0)))
            .collect();
        crate::quick_send::start_prompt(&lines)
    }

    pub fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::SeqCst)
    }

    pub fn error(&self) -> Option<String> {
        lk(&self.shared.error).clone()
    }

    pub fn title(&self) -> String {
        lk(&self.shared.title).clone()
    }

    /// Takes the "output arrived" mark.
    pub fn take_dirty(&self) -> bool {
        self.shared.dirty.swap(false, Ordering::SeqCst)
    }

    /// Chunks of output read so far.
    pub fn output_count(&self) -> u64 {
        self.shared.output.load(Ordering::SeqCst)
    }

    pub fn mark_dirty(&self) {
        self.shared.dirtied();
    }

    /// The cursor's stops since the last call, oldest first (the caret hold reads them each tick).
    pub fn take_cursor_stops(&self) -> Vec<CursorStop> {
        std::mem::take(&mut *lk(&self.shared.stops))
    }

    /// The emulator, locked (the reader holds it only while it feeds one chunk).
    pub fn emu(&self) -> MutexGuard<'_, Emulator> {
        lk(&self.shared.emu)
    }

    /// Bytes for the shell (typed keys, a paste), through the writer thread.
    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.shared.send(bytes);
        }
    }

    /// The grid's size changed: the emulator and the console host follow.
    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        {
            let mut size = lk(&self.shared.size);
            if *size == (cols, rows) {
                return;
            }
            *size = (cols, rows);
        }
        lk(&self.shared.emu).resize(usize::from(cols), usize::from(rows));
        if let Some(p) = lk(&self.shared.pty).as_mut()
            && let Err(e) = p.resize(cols, rows)
        {
            log::warn!("a terminal resize: {e}");
        }
        self.mark_dirty();
    }

    /// Ends the shell (and what it started) without waiting. All of it on a thread of its own: finding what the shell
    /// started held the window for up to 10 s on a busy PC, and closing the console host waits too (that is what ends
    /// the reader's blocked read).
    pub fn close(&mut self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        lk(&self.shared.input).take();
        let pty = lk(&self.shared.pty).take();
        if let Some(mut p) = pty {
            let spawned = std::thread::Builder::new()
                .name("fb-term-close".into())
                .spawn(move || {
                    p.kill();
                    drop(p);
                });
            if let Err(e) = spawned {
                log::warn!("the terminal's close thread: {e}");
            }
        }
    }

    /// Both threads have ended.
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
            && self.writer.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Joins the threads once they have ended (never waits on a live one).
    fn reap(&mut self) {
        for h in [&mut self.worker, &mut self.writer] {
            if h.as_ref().is_some_and(JoinHandle::is_finished)
                && let Some(h) = h.take()
            {
                let _ = h.join(); // sync-ok: the thread has finished
            }
        }
    }
}

impl Drop for TermTab {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    /// Something of this tab's screen or life changed: marked, and the window's thread told, once until it takes
    /// the mark (audit 2026-12-13, 15: the panel's timer need not look 60 times a second at a quiet shell).
    fn dirtied(&self) {
        if !self.dirty.swap(true, Ordering::SeqCst) {
            // No event loop in a unit test, or the window has gone: the timer looks anyway.
            let _ = slint::invoke_from_event_loop(|| {
                crate::with_app(|c| c.each_window(crate::Ctl::term_wake))
            });
        }
    }
}

/// The writer thread: owns the pipe into the shell once the worker has made it, and writes what the UI and the
/// reader (the emulator's replies) send, in order. Ends when every sender is gone.
fn writer_loop(rx: Receiver<Vec<u8>>, slot: Arc<Mutex<Option<Box<dyn Write + Send>>>>) {
    let mut held: Vec<Vec<u8>> = Vec::new();
    let mut writer: Option<Box<dyn Write + Send>> = None;
    while let Ok(bytes) = rx.recv() {
        if writer.is_none() {
            writer = lk(&slot).take();
        }
        match writer.as_mut() {
            Some(w) => {
                for b in held.drain(..) {
                    let _ = w.write_all(&b);
                }
                if w.write_all(&bytes).and_then(|()| w.flush()).is_err() {
                    break;
                }
            }
            // Typed before the shell existed: kept (bounded) until it does.
            None if held.len() < 256 => held.push(bytes),
            None => {}
        }
    }
}

/// The worker: starts the shell, then reads its output into the emulator until the console host closes.
fn run_shell(
    id: u64,
    opts: StartOpts,
    sh: Arc<Shared>,
    writer_slot: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
) {
    let fail = |msg: String| {
        log::warn!("terminal {id}: {msg}");
        let text = format!("\r\n  {msg}\r\n");
        lk(&sh.emu).feed(text.as_bytes());
        *lk(&sh.error) = Some(msg);
        sh.ended.store(true, Ordering::SeqCst);
        sh.dirtied();
    };
    let Some((shell_id, exe, args)) = pick_shell(opts.e2e) else {
        fail("No shell was found.".into());
        return;
    };
    let (cols, rows) = *lk(&sh.size);
    let spec = SpawnSpec {
        exe,
        args,
        cwd: home_dir(),
        env: shell_env(id, &shell_id),
        cols,
        rows,
    };
    let t0 = Instant::now();
    let mut pty = match PortableSpawner.spawn(&spec) {
        Ok(p) => p,
        Err(e) => {
            fail(format!("The terminal could not start: {e}"));
            return;
        }
    };
    let pid = pty.pid();
    log::info!(
        "terminal {id}: {shell_id} started as pid {pid} in {:?}",
        t0.elapsed()
    );
    let reader = pty.take_reader();
    *lk(&writer_slot) = pty.take_writer();
    sh.pid.store(pid, Ordering::SeqCst);
    {
        // The size may have changed while the shell started.
        let now = *lk(&sh.size);
        if now != (cols, rows) {
            let _ = pty.resize(now.0, now.1);
        }
    }
    // The shell may exit on its own (`exit`): ConPTY sends the reader no end-of-file then, so the console host is
    // closed here, which ends the read (audit 2026-12-07, finding 1: the tab stayed, dead, until closed by hand).
    let on_exit = Arc::clone(&sh);
    pty.on_exit(Box::new(move |code| {
        if on_exit.closing.load(Ordering::SeqCst) {
            return;
        }
        log::info!("terminal {id}: the shell exited ({code:?})");
        let kept = early_failure(code, t0.elapsed());
        // Not on this thread: the pty's drop joins the waiter thread this runs on.
        let spawned = std::thread::Builder::new()
            .name("fb-term-exit".into())
            .spawn(move || {
                // A moment for the last output to be read first.
                std::thread::sleep(EXIT_GRACE); // sync-ok: a thread of its own
                if kept {
                    // The tab stays with what the shell printed (review of PR 31, 3); set before `ended`, so
                    // `drop_ended` never sees the tab without it.
                    let msg = match code {
                        Some(c) => format!("The shell ended at once (code {c})."),
                        None => "The shell ended at once.".to_string(),
                    };
                    lk(&on_exit.emu).feed(format!("\r\n  {msg}\r\n").as_bytes());
                    *lk(&on_exit.error) = Some(msg);
                }
                let pty = lk(&on_exit.pty).take();
                // Told first: the drop ends the shell's leftover children (`start /b`), but the tab must not
                // wait on it (review of PR 31, 2).
                on_exit.ended.store(true, Ordering::SeqCst);
                on_exit.dirtied();
                drop(pty);
            });
        if let Err(e) = spawned {
            log::warn!("terminal {id}: the exit thread: {e}");
        }
    }));
    *lk(&sh.pty) = Some(pty);
    // Closed while it started: it ends now.
    if sh.closing.load(Ordering::SeqCst)
        && let Some(mut p) = lk(&sh.pty).take()
    {
        p.kill();
        drop(p);
    }
    // An empty write wakes the writer, so it takes the pipe and writes what was typed early.
    sh.send(Vec::new());
    let Some(mut reader) = reader else {
        // The shell and its console host end now; the tab stays to show why.
        if let Some(mut p) = lk(&sh.pty).take() {
            p.kill();
        }
        fail("The terminal has no output.".into());
        return;
    };
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let (evs, stop) = {
            let mut e = lk(&sh.emu);
            let mut evs = e.feed(&buf[..n]);
            evs.extend(e.release_sync_if_due(Instant::now()));
            // Not on the alternate screen: a full-screen program's cursor is not a typing line to hold.
            let stop = (!e.mode().alt_screen).then(|| e.cursor());
            (evs, stop)
        };
        if let Some((line, col)) = stop {
            record_stop(&sh.stops, line, col, Instant::now());
        }
        for ev in evs {
            match ev {
                TermEvent::Reply(bytes) => sh.send(bytes),
                TermEvent::Title(t) => *lk(&sh.title) = t,
                TermEvent::ResetTitle => lk(&sh.title).clear(),
                _ => {}
            }
        }
        sh.output.fetch_add(1, Ordering::SeqCst);
        sh.dirtied();
    }
    sh.ended.store(true, Ordering::SeqCst);
    sh.dirtied();
    log::info!("terminal {id}: the shell's output ended");
}

/// Keeps one cursor stop, the oldest let go past [`crate::term_caret::STOPS_KEPT`].
fn record_stop(stops: &Mutex<Vec<CursorStop>>, line: i32, col: usize, at: Instant) {
    let mut log = lk(stops);
    if log.len() >= crate::term_caret::STOPS_KEPT {
        log.remove(0);
    }
    log.push(CursorStop { line, col, at });
}

/// The key a Slint key event names, as the terminal's encoder takes it (W3C `key` and `code` names). None for a
/// lone modifier and for keys the terminal has no use for.
pub fn key_event(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<KeyEvent> {
    // Before the control characters below: Shift pressed with Ctrl held went to the shell as Ctrl+P (2026-12-26).
    if fb_tabs::keymap::is_lone_modifier(text) {
        return None;
    }
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        // More than one char: typed text (an IME commit) goes as it is.
        let mut e = KeyEvent::new("Unidentified", "");
        e.key = text.to_string();
        e.text = Some(text.to_string());
        return Some(e);
    }
    let named = |key: &str| Some((key.to_string(), key.to_string()));
    let (key, code) = match ch {
        '\r' | '\n' => named("Enter")?,
        '\t' => named("Tab")?,
        // Shift+Tab, as Slint names it (Shift is held). With Ctrl and no Shift it is Ctrl+Y as a control character.
        '\u{19}' if shift || !ctrl => named("Tab")?,
        '\u{8}' => named("Backspace")?,
        '\u{7f}' => named("Delete")?,
        '\u{1b}' => named("Escape")?,
        '\u{F700}' => named("ArrowUp")?,
        '\u{F701}' => named("ArrowDown")?,
        '\u{F702}' => named("ArrowLeft")?,
        '\u{F703}' => named("ArrowRight")?,
        '\u{F704}'..='\u{F70F}' => {
            let n = ch as u32 - 0xF704 + 1;
            (format!("F{n}"), format!("F{n}"))
        }
        '\u{F727}' => named("Insert")?,
        '\u{F729}' => named("Home")?,
        '\u{F72B}' => named("End")?,
        '\u{F72C}' => named("PageUp")?,
        '\u{F72D}' => named("PageDown")?,
        // A control character with Ctrl held is the letter (Ctrl+C can come as U+0003).
        '\u{1}'..='\u{1a}' if ctrl => {
            let l = char::from(b'a' + (ch as u8 - 1));
            (l.to_string(), format!("Key{}", l.to_ascii_uppercase()))
        }
        c if c.is_control() || ('\u{F700}'..='\u{F8FF}').contains(&c) => return None,
        c => {
            let code = if c.is_ascii_alphabetic() {
                format!("Key{}", c.to_ascii_uppercase())
            } else if c.is_ascii_digit() {
                format!("Digit{c}")
            } else if c == ' ' {
                "Space".into()
            } else {
                match c {
                    '[' | '{' => "BracketLeft".into(),
                    ']' | '}' => "BracketRight".into(),
                    '\\' | '|' => "Backslash".into(),
                    '-' | '_' => "Minus".into(),
                    '/' | '?' => "Slash".into(),
                    _ => String::new(),
                }
            };
            (c.to_string(), code)
        }
    };
    let mut e = KeyEvent::new(&key, &code);
    e.ctrl = ctrl;
    e.shift = shift || (ch == '\u{19}' && key == "Tab");
    e.alt = alt;
    // Printable keys carry their text (the encoder sends it); named keys and Ctrl chords do not.
    if key.chars().count() == 1 && !ctrl {
        e.text = Some(key);
    }
    Some(e)
}

/// What the panel does with a key before the shell sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKey {
    /// Ctrl+Shift+C, or Ctrl+C with a selection: the selection is copied.
    Copy,
    /// Ctrl+Shift+V or Ctrl+V: the clipboard is pasted.
    Paste,
    /// Ctrl+Shift+F: the panel's find row opens.
    Find,
    /// Shift+PageUp / Shift+PageDown: the view scrolls a page.
    ScrollPage(i32),
    /// Everything else goes to the shell.
    Shell,
}

/// The panel's own keys (pure).
pub fn panel_key(e: &KeyEvent, has_selection: bool) -> PanelKey {
    let letter = e.key.to_ascii_lowercase();
    match (e.ctrl, e.shift, e.alt, letter.as_str()) {
        (true, true, false, "c") => PanelKey::Copy,
        (true, false, false, "c") if has_selection => PanelKey::Copy,
        (true, _, false, "v") => PanelKey::Paste,
        (true, true, false, "f") => PanelKey::Find,
        (false, true, false, "pageup") => PanelKey::ScrollPage(1),
        (false, true, false, "pagedown") => PanelKey::ScrollPage(-1),
        _ => PanelKey::Shell,
    }
}

/// A paste as the shell gets it: line ends as CR, and the program's bracketed-paste marks when it asked for them
/// (a paste can then never run a command by itself). Control characters other than tab and line ends are dropped.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let clean: String = text
        .replace("\r\n", "\r")
        .replace('\n', "\r")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\r' | '\t'))
        .collect();
    let mut out = Vec::with_capacity(clean.len() + 12);
    if bracketed {
        out.extend_from_slice(b"\x1b[200~");
    }
    out.extend_from_slice(clean.as_bytes());
    if bracketed {
        out.extend_from_slice(b"\x1b[201~");
    }
    out
}

/// The grid painter: the glyph rasterizer (made at the first open), the palette, and the frame buffers.
pub struct View {
    glyphs: Rasterizer,
    palette: Palette,
    image: RgbaImage,
    /// What `image` shows; None when the next frame must paint it all (none yet, or the glyphs changed).
    shown: Option<Scene>,
    /// The two pixel buffers the window is handed in turn, so a frame copies only the rows that changed into the
    /// one the window let go of, and the rows each still lacks.
    buffers: [Buffer; 2],
    front: usize,
    grid: Grid,
    scale: f32,
}

type PixelBuffer = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

/// One of the window's two buffers, and the rows of the picture it has not been given yet.
#[derive(Default)]
struct Buffer {
    pixels: Option<PixelBuffer>,
    lacks: Vec<(u32, u32)>,
}

/// Copies the rows `spans` of `image` into `buffer`, which has its size. (A buffer the window still holds is
/// copied whole first, by Slint.)
fn copy_rows(buffer: &mut PixelBuffer, image: &RgbaImage, spans: &[(u32, u32)]) {
    let row = image.width as usize * 4;
    let bytes = buffer.make_mut_bytes();
    for &(from, to) in spans {
        // A span from when the picture was taller ends at its end (a change of size paints it all anyway).
        let (from, to) = (from.min(image.height), to.min(image.height));
        let part = from as usize * row..to as usize * row;
        bytes[part.clone()].copy_from_slice(&image.data[part]);
    }
}

impl View {
    pub fn new(scale: f32) -> Self {
        Self {
            glyphs: Rasterizer::new(DEFAULT_FAMILIES, scale),
            palette: Palette::pt_default(),
            image: RgbaImage::new(0, 0),
            shown: None,
            buffers: Default::default(),
            front: 0,
            grid: Grid::new(1, 1),
            scale,
        }
    }

    /// A new scale (a DPI change): the glyphs are made again at it. True when it changed.
    pub fn set_scale(&mut self, scale: f32) -> bool {
        if (scale - self.scale).abs() > f32::EPSILON && scale > 0.0 {
            self.scale = scale;
            self.glyphs.set_scale(scale);
            self.shown = None;
            return true;
        }
        false
    }

    /// A lazily found fallback font has arrived: cells drawn blank while it was looked for can draw now.
    pub fn fallback_ready(&self) -> bool {
        self.glyphs.fallback_ready()
    }

    pub fn metrics(&self) -> CellMetrics {
        cell_metrics_at(&self.glyphs.font_units(), BASE_FONT_PX, self.scale)
    }

    /// The columns and rows a body of `w` x `h` device pixels holds.
    pub fn dims(&self, w: u32, h: u32) -> (u16, u16) {
        let (c, r) = grid_dims(w, h, &self.metrics());
        (
            u16::try_from(c.max(2)).unwrap_or(u16::MAX),
            u16::try_from(r.max(1)).unwrap_or(u16::MAX),
        )
    }

    /// Paints the emulator's screen into a `w` x `h` device-pixel image ([`View::capture`], then [`View::paint`]).
    #[cfg(test)]
    pub fn render(
        &mut self,
        emu: &mut Emulator,
        w: u32,
        h: u32,
        focused: bool,
        find_open: bool,
    ) -> slint::Image {
        let decor = self.capture(emu, focused, find_open);
        self.paint(&decor, w, h)
    }

    /// Copies what a frame needs out of the emulator: the screen into the view's grid, and its marks. The part
    /// that needs the emulator's lock, which the shell's reader waits on; the paint runs without it.
    pub fn capture(&mut self, emu: &mut Emulator, focused: bool, find_open: bool) -> Decor {
        emu.snapshot_into(&mut self.grid);
        self.grid.cursor.hollow = !focused;
        let mut req = DecorReq {
            cwd: None,
            ink_key: 0,
            hover: None,
            find_open,
            ink: Some(DecorInk::pt_default()),
        };
        emu.decor(&mut req)
    }

    /// Paints the captured screen into a `w` x `h` device-pixel image.
    pub fn paint(&mut self, decor: &Decor, w: u32, h: u32) -> slint::Image {
        let (w, h) = (w.max(1), h.max(1));
        if self.glyphs.apply_fallbacks() {
            self.shown = None;
        }
        let metrics = self.metrics();
        let scene = build_scene_decor(
            &mut self.grid,
            &self.palette,
            &metrics,
            w,
            h,
            decor,
            hair_px(self.scale),
        );
        let spans = match &self.shown {
            Some(prev) => repaint_scene(prev, &scene, &mut self.glyphs, &mut self.image),
            None => {
                paint_scene(&scene, &mut self.glyphs, &mut self.image);
                vec![(0, h)]
            }
        };
        self.shown = Some(scene);
        slint::Image::from_rgba8_premultiplied(self.hand_over(&spans))
    }

    /// The buffer with the picture now, `changed` being the rows painted since the last one.
    fn hand_over(&mut self, changed: &[(u32, u32)]) -> PixelBuffer {
        let size = (self.image.width, self.image.height);
        for b in &mut self.buffers {
            b.lacks.extend_from_slice(changed);
        }
        // Nothing changed: the one the window has is it.
        if changed.is_empty()
            && let Some(b) = &self.buffers[self.front].pixels
        {
            return b.clone();
        }
        self.front = 1 - self.front;
        let slot = &mut self.buffers[self.front];
        let lacks = std::mem::take(&mut slot.lacks);
        match &mut slot.pixels {
            Some(b) if (b.width(), b.height()) == size => {
                copy_rows(b, &self.image, &lacks);
                b.clone()
            }
            _ => slot
                .pixels
                .insert(PixelBuffer::clone_from_slice(
                    &self.image.data,
                    size.0,
                    size.1,
                ))
                .clone(),
        }
    }

    /// The cell under (x, y) device pixels in a body holding `cols` x `rows`: (view row, column), clamped.
    pub fn cell_at(&self, x: f64, y: f64, cols: usize, rows: usize) -> (usize, usize) {
        let hit = hit_cell(x, y, &self.metrics(), cols, rows);
        let row = hit.row.clamp(0, rows.saturating_sub(1) as i64) as usize;
        (row, hit.col)
    }
}

/// A start command's bytes as the line typed (its line end gone).
fn start_line_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches(['\r', '\n'])
        .to_string()
}

/// An AI session the quick message bar may write to runs in tab `t` (docs/quick-message.md 2.1 and 2.7). Claude Code:
/// the helper's MCP server said so and still runs. An agent with no hooks (Codex, Antigravity, the custom agent):
/// [`agent_live`]. Never bracketed paste alone.
pub fn tab_live(t: &TermTab) -> bool {
    t.ai.iter().any(fb_win::proc_watch::ProcWatch::alive) || agent_live(t)
}

/// An agent with no hooks runs in tab `t`: the process found for it once it was up ([`Panel::watch_agents`]) still
/// runs. A program started later in the same shell (an `ssh`, a `python` prompt) is not it.
pub fn agent_live(t: &TermTab) -> bool {
    t.agent.as_ref().is_some_and(|a| !a.agent.hooks())
        && !t.ended()
        && t.agent_proc
            .as_ref()
            .is_some_and(fb_win::proc_watch::ProcWatch::alive)
}

/// How long after an agent's start its process is looked for before the tab is taken to run none (its command was
/// not found, or it ended at once).
const AGENT_LOOK: Duration = Duration::from_secs(10);
/// How often the shell's children are looked at while the agent's process is looked for.
const AGENT_LOOK_EVERY: Duration = Duration::from_millis(250);
/// How long an agent with no hooks keeps bracketed paste on before the bar writes to it: its start screen (a trust
/// or update prompt) is drawn by then, or it is the agent's input box.
pub const AGENT_SETTLE: Duration = Duration::from_millis(1500);

/// The programs a shell starts for its own prompt (never the agent).
const PROMPT_HELPERS: [&str; 6] = [
    "oh-my-posh",
    "starship",
    "git",
    "conhost",
    "openconsole",
    "where",
];

/// Which of a shell's children (`kids`: id and image name) is the agent its start line's program (`program`, the
/// line's first word) started: the one of that name, else any but a prompt helper (an npm shim runs as `node` or
/// `cmd`).
pub fn agent_child(kids: &[(u32, String)], program: Option<&str>) -> Option<u32> {
    let stem = crate::quick_agent::program_stem;
    let want = program.map(stem);
    kids.iter()
        .find(|(_, n)| want.as_deref() == Some(stem(n).as_str()))
        .or_else(|| {
            kids.iter()
                .find(|(_, n)| !PROMPT_HELPERS.contains(&stem(n).as_str()))
        })
        .map(|(pid, _)| *pid)
}

/// One of a shell's children is Claude Code.
fn is_claude(kids: &[(u32, String)]) -> bool {
    kids.iter()
        .any(|(_, n)| crate::quick_agent::program_stem(n) == "claude")
}

/// The terminal panel: its tabs, the one in front, the painter, and the pointer's selection.
pub struct Panel {
    pub tabs: Vec<TermTab>,
    pub active: usize,
    next_id: u64,
    pub view: View,
    e2e: bool,
    /// The body's size in device pixels, as last painted.
    pub body: (u32, u32),
    /// Where a selection drag started: (absolute row, column).
    anchor: Option<(usize, usize)>,
    /// The panel's find row: open, and its text.
    pub find_open: bool,
    pub find_query: String,
    /// The active tab's output count the find matches were last counted at, and when they are counted again.
    find_seen: u64,
    find_refresh_at: Option<Instant>,
    /// The e2e's clipboard (a test never touches the person's own).
    pub e2e_clip: Option<String>,
    /// Frames painted, for the e2e.
    pub frames: u64,
    /// Where pointer events go: the program's mouse reports or the selection (PR 18).
    mouse: MouseRouter,
    /// Wheel movement not yet a whole notch (logical pixels), for reports and arrows.
    wheel_acc: f32,
    /// Lines the wheel has moved the view by but not yet scrolled (less than one), for a slow touchpad scroll.
    lines_acc: f32,
    /// The body's size or the scale changed: the tab in front is painted again although its shell printed nothing.
    repaint: bool,
    /// The e2e only: the last mouse reports and wheel bytes written to the shell, as text with ESC as `\e`.
    mouse_log: VecDeque<String>,
}

/// The mouse reports the e2e state keeps.
const MOUSE_LOG_MAX: usize = 64;

impl Panel {
    /// The panel at its first open: the painter is made here (the font database loads now, never before).
    pub fn new(scale: f32, e2e: bool) -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            view: View::new(scale),
            e2e,
            body: (0, 0),
            anchor: None,
            find_open: false,
            find_query: String::new(),
            find_seen: 0,
            find_refresh_at: None,
            e2e_clip: None,
            frames: 0,
            mouse: MouseRouter::default(),
            wheel_acc: 0.0,
            lines_acc: 0.0,
            repaint: false,
            mouse_log: VecDeque::new(),
        }
    }

    /// The panel of the app's window `window` (the first is 1): each window's tabs are numbered apart, from the
    /// first one on (the helper knows a terminal tab, and so its window, by its number).
    pub fn for_window(scale: f32, e2e: bool, window: u32) -> Self {
        let mut p = Self::new(scale, e2e);
        p.next_id = u64::from(window.saturating_sub(1)) * crate::helper::TERM_IDS_PER_WINDOW + 1;
        p
    }

    /// The program in the tab in front asked for mouse reports.
    pub fn mouse_owned(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| t.emu().mode().mouse != MouseTracking::None)
    }

    /// Whether `b` is down on the body, as the mouse router knows it.
    pub fn mouse_holds(&self, b: MouseButton) -> bool {
        self.mouse.holds(b)
    }

    /// Bytes for the program from the mouse or the wheel (kept for the e2e).
    fn send_report(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if self.e2e {
            let text = String::from_utf8_lossy(&bytes).replace('\u{1b}', "\\e");
            self.mouse_log.push_back(text);
            while self.mouse_log.len() > MOUSE_LOG_MAX {
                self.mouse_log.pop_front();
            }
        }
        if let Some(tab) = self.tabs.get(self.active) {
            tab.write(bytes);
        }
    }

    pub fn active_tab(&self) -> Option<&TermTab> {
        self.tabs.get(self.active)
    }

    /// A new tab in front, its shell starting. `start` (PR 28, the settings page's "New terminal tabs start with") is
    /// typed into the shell as soon as its pipe exists, as if the person typed it first: a command that is not found
    /// leaves the shell's own error and its prompt.
    pub fn new_tab(&mut self, start: Option<StartCmd>) -> Result<(), String> {
        let (cols, rows) = if self.body.0 > 0 && self.body.1 > 0 {
            self.view.dims(self.body.0, self.body.1)
        } else {
            (100, 30)
        };
        let id = self.next_id;
        self.next_id += 1;
        let tab = TermTab::start(
            id,
            StartOpts {
                e2e: self.e2e,
                cols,
                rows,
            },
        )
        .map_err(|e| format!("a terminal tab: {e}"))?;
        let mut tab = tab;
        if let Some(s) = start {
            // A named tool (PR 30): the loading cover shows until it has drawn its first screen.
            tab.loading = s
                .name
                .as_deref()
                .map(|n| crate::term_ready::Loading::new(&s.bytes, n, Instant::now()));
            // Its agent is read from it once it is up (`watch_agents`), unless the bar says which it started.
            tab.start_line = Some(start_line_of(&s.bytes));
            // Held by the writer until the shell's pipe exists, then written before anything typed later.
            tab.write(s.bytes);
        }
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.find_again();
        Ok(())
    }

    /// Looks at each waiting tab's screen (PR 30, `term_ready`): true when a wait ended.
    pub fn loading_tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for t in &mut self.tabs {
            let Some(l) = t.loading.as_mut() else {
                continue;
            };
            let failed = t.shared.ended.load(Ordering::SeqCst) || lk(&t.shared.error).is_some();
            let (rows, alt) = {
                let e = lk(&t.shared.emu);
                let n = e.view_rows();
                let rows: Vec<String> = (0..n)
                    .map(|r| e.row_text(i32::try_from(r).unwrap_or(0)))
                    .collect();
                (rows, e.mode().alt_screen)
            };
            if l.done(&rows, alt, failed, now) {
                t.loading = None;
                t.mark_dirty();
                changed = true;
            }
        }
        changed
    }

    /// The loading cover's text for the tab in front ("" when none).
    pub fn loading_label(&self) -> String {
        self.active_tab()
            .and_then(|t| t.loading.as_ref())
            .map(crate::term_ready::Loading::label)
            .unwrap_or_default()
    }

    /// A tab is waiting for its start command.
    pub fn any_loading(&self) -> bool {
        self.tabs.iter().any(|t| t.loading.is_some())
    }

    pub fn pick(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
            self.anchor = None;
            self.mouse.reset();
            self.fit_front();
            self.tabs[index].mark_dirty();
            self.find_again();
        }
    }

    /// The find row is open with a query and another tab came to the front: the query is counted in that tab
    /// (audit 2026-12-07, finding 11: the matches are each tab's own, so the row said "No results" and nothing was
    /// marked after a switch). Only counted: no match is landed, so the tab's own selection and scroll stay (review
    /// of PR 31, 1). A tab searched before keeps its current match; Enter lands one in a tab that has none.
    fn find_again(&mut self) {
        if !self.find_open || self.find_query.is_empty() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let mut emu = tab.emu();
        emu.find_set(&self.find_query);
        count_burst(&mut emu);
        drop(emu);
        self.find_seen = tab.output_count();
        self.find_refresh_at = None;
        tab.mark_dirty();
    }

    /// Closes the tab at `index` (its shell ends). A tab in front that was not closed stays in front; closing the
    /// one in front brings the one after it (or the last).
    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let mut tab = self.tabs.remove(index);
        tab.close();
        self.graveyard(tab);
        self.mouse.reset();
        self.anchor = None;
        self.active = active_after_close(self.active, index, self.tabs.len());
        self.fit_front();
        if let Some(t) = self.tabs.get(self.active) {
            t.mark_dirty();
        }
        self.find_again();
    }

    /// A closed tab's threads end on their own; the tab is dropped on a thread of its own so its joins never
    /// wait here.
    fn graveyard(&mut self, mut tab: TermTab) {
        tab.reap();
        if !tab.finished() {
            let _ = std::thread::Builder::new()
                .name("fb-term-reap".into())
                .spawn(move || {
                    let t0 = Instant::now();
                    while !tab.finished() && t0.elapsed() < Duration::from_secs(30) {
                        std::thread::sleep(Duration::from_millis(50)); // sync-ok: a reaper thread
                    }
                    // After 30 s the reaper gives up: what is left of the tab is dropped here, its threads
                    // detached (the job ends them with the process).
                    tab.reap();
                });
        }
    }

    /// Tabs whose shell ended on its own (`exit`) close; true when one did.
    pub fn drop_ended(&mut self) -> bool {
        let ended: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.ended() && t.error().is_none())
            .map(|(i, _)| i)
            .collect();
        for i in ended.iter().rev() {
            self.close_tab(*i);
        }
        !ended.is_empty()
    }

    /// The body's size changed (device pixels): the front tab's grid follows.
    /// The image is painted again even when the grid keeps its columns and rows: the old one would be stretched to
    /// the new box.
    pub fn set_body(&mut self, w: u32, h: u32) {
        if (w, h) == self.body || w == 0 || h == 0 {
            return;
        }
        self.body = (w, h);
        self.regrid();
    }

    /// A new scale (the window moved to a monitor with another DPI): the cells change size, so the grid follows
    /// and the tab in front is painted again.
    pub fn set_scale(&mut self, scale: f32) {
        if self.view.set_scale(scale) && self.body.0 > 0 && self.body.1 > 0 {
            self.regrid();
        }
    }

    /// The front tab's grid to the body at the view's scale, and a new frame.
    fn regrid(&mut self) {
        self.fit_front();
        self.repaint = true;
    }

    /// The tab in front takes the grid the body holds. A tab behind it (a restart keeps the old one a while) keeps
    /// its own until it comes to the front, so a splitter drag or a window resize reflows one scrollback per step.
    fn fit_front(&self) {
        if self.body.0 == 0 || self.body.1 == 0 {
            return;
        }
        if let Some(t) = self.tabs.get(self.active) {
            let (cols, rows) = self.view.dims(self.body.0, self.body.1);
            t.resize(cols, rows);
        }
    }

    /// Something other than the shell's output asks for a frame: a new body or scale, or a fallback font that
    /// arrived for cells drawn blank.
    fn wants_frame(&self) -> bool {
        self.repaint || self.view.fallback_ready()
    }

    /// A key on the panel: the panel's own (copy, paste, find, scroll) or the shell's. True when it was taken.
    pub fn key(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let Some(e) = key_event(text, ctrl, shift, alt) else {
            return false;
        };
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        let has_sel = tab.emu().has_selection();
        match panel_key(&e, has_sel) {
            PanelKey::Copy => {
                self.copy();
            }
            PanelKey::Paste => self.paste(),
            PanelKey::Find => self.find_open = true,
            PanelKey::ScrollPage(dir) => {
                let mut emu = tab.emu();
                let rows = i32::try_from(emu.view_rows()).unwrap_or(1);
                emu.scroll_view(dir * rows.max(1));
                drop(emu);
                tab.mark_dirty();
            }
            PanelKey::Shell => {
                let bytes = {
                    let mut emu = tab.emu();
                    let app_cursor = emu.mode().app_cursor;
                    let bytes = fb_term::key_encode::encode_key(&e, app_cursor);
                    if bytes.is_some() {
                        // Typing ends a selection and brings the view back to the prompt.
                        emu.sel_clear();
                        emu.scroll_to_bottom();
                    }
                    bytes
                };
                match bytes {
                    Some(b) => {
                        tab.write(b);
                        tab.mark_dirty();
                        self.touch(self.active);
                    }
                    None => return false,
                }
            }
        }
        true
    }

    /// The selection's text to the clipboard (the e2e's own under the e2e). The selection then ends.
    pub fn copy(&mut self) -> Option<String> {
        let tab = self.tabs.get(self.active)?;
        let text = {
            let mut emu = tab.emu();
            if !emu.has_selection() {
                return None;
            }
            let t = emu.sel_text();
            emu.sel_clear();
            t
        };
        tab.mark_dirty();
        if self.e2e {
            self.e2e_clip = Some(text.clone());
        } else if let Err(e) = fb_win::clipboard::set_text(&text) {
            log::warn!("the terminal's copy: {e}");
        }
        Some(text)
    }

    /// The clipboard's text into the shell.
    pub fn paste(&mut self) {
        let text = if self.e2e {
            self.e2e_clip.clone()
        } else {
            fb_win::clipboard::get_text(PASTE_MAX)
        };
        let (Some(text), Some(tab)) = (text, self.tabs.get(self.active)) else {
            return;
        };
        let bracketed = tab.emu().mode().bracketed_paste;
        tab.write(paste_bytes(&text, bracketed));
        self.touch(self.active);
    }

    /// The person typed into the tab at `index`: its agent's start screen is taken as answered by the agent list.
    fn touch(&mut self, index: usize) {
        if let Some(t) = self.tabs.get_mut(index).filter(|t| t.loading.is_none()) {
            t.touched = true;
        }
    }

    /// A hash of what the e2e state says of the tab in front (its last rows, its bracketed paste) and of the tab count:
    /// it changes when the state would.
    pub fn state_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tabs.len().hash(&mut h);
        if let Some(t) = self.tabs.get(self.active) {
            let emu = t.emu();
            let rows = emu.view_rows();
            for r in rows.saturating_sub(STATE_ROWS)..rows {
                emu.row_text(i32::try_from(r).unwrap_or(0)).hash(&mut h);
            }
            emu.mode().bracketed_paste.hash(&mut h);
            t.loading.is_some().hash(&mut h);
        }
        h.finish()
    }

    /// What the quick message bar's send needs to know of the tab in front (`quick_send.rs`).
    #[cfg(test)]
    pub fn send_facts(&self) -> crate::quick_send::TabFacts {
        self.active_tab()
            .map(|t| self.send_facts_of(t.id))
            .unwrap_or_default()
    }

    /// The same of tab `id` (no tab of that id: no facts).
    pub fn send_facts_of(&self, id: u64) -> crate::quick_send::TabFacts {
        match self.tabs.iter().find(|t| t.id == id) {
            None => crate::quick_send::TabFacts::default(),
            Some(t) => {
                // An agent with no hooks: no hook says when it is ready, so its screen is read.
                let hookless = !t.hooked() && agent_live(t);
                // Each its own statement: the emulator's lock is not held while the next one takes it.
                let bracketed = t.emu().mode().bracketed_paste;
                let prompt = hookless && !t.agent_written && t.agent_prompt();
                crate::quick_send::TabFacts {
                    tab: true,
                    ended: t.ended(),
                    loading: t.loading.is_some(),
                    bracketed,
                    live: tab_live(t),
                    starting: hookless && !t.agent_settled,
                    prompt,
                }
            }
        }
    }

    /// The helper's MCP server `pid` says it runs in tab `id` (its `FB_TERM_ID`): Claude Code runs there for as long
    /// as that process does. Ended ones are dropped. False when there is no such tab or the process is gone.
    pub fn ai_started(&mut self, id: u64, pid: u32) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id && !t.ended()) else {
            return false;
        };
        tab.ai.retain(fb_win::proc_watch::ProcWatch::alive);
        if tab.ai.iter().any(|w| w.pid() == pid) {
            return true;
        }
        match fb_win::proc_watch::ProcWatch::open(pid) {
            Some(w) => {
                // A few at most (Claude started inside Claude); a flood of requests cannot grow it.
                if tab.ai.len() >= AI_KEPT {
                    tab.ai.remove(0);
                }
                tab.ai.push(w);
                true
            }
            None => false,
        }
    }

    /// What each tab's agent does, for the agent list (`agents.rs`): its id, the agent that runs in it, and the facts.
    pub fn agent_facts(
        &self,
    ) -> Vec<(u64, Option<crate::quick_agent::Agent>, crate::agents::Facts)> {
        self.tabs
            .iter()
            .map(|t| {
                let hooked = !t.ended() && t.hooked();
                let hookless = !hooked && agent_live(t);
                let agent = if hooked {
                    Some(crate::quick_agent::Agent::Claude)
                } else {
                    t.agent.as_ref().filter(|_| hookless).map(|a| a.agent)
                };
                // Each its own statement: the emulator's lock is not held while the next one takes it.
                let bracketed = t.emu().mode().bracketed_paste;
                let start_prompt = hookless && !t.touched && t.agent_prompt();
                let facts = crate::agents::Facts {
                    hooked,
                    live: hooked || hookless,
                    start_prompt,
                    bracketed,
                };
                (t.id, agent, facts)
            })
            .collect()
    }

    /// The quick message bar's text into tab `id`, as one bracketed paste with no Enter (the caller sends
    /// [`crate::quick_send::SUBMIT`] a moment later, [`Panel::send_enter`]): only to a Claude Code session that runs in
    /// the tab ([`Panel::ai_started`]) and asked for bracketed paste, in a tab that is not starting or ended
    /// (`quick_send::ready`), so the text can never run as a shell command. The selection ends and the view comes back to the prompt, as typing does. Gives the tab's id.
    pub fn send_text_to(&mut self, id: u64, text: &str) -> Option<u64> {
        if !crate::quick_send::ready(&self.send_facts_of(id)) {
            return None;
        }
        let tab = self.tabs.iter_mut().find(|t| t.id == id)?;
        {
            let mut emu = tab.emu();
            emu.sel_clear();
            emu.scroll_to_bottom();
        }
        tab.write(crate::quick_send::paste(text));
        tab.mark_dirty();
        // Past its start screen: its answers may hold any words, so the start prompts are not looked for any more.
        tab.agent_written = true;
        tab.touched = true;
        Some(tab.id)
    }

    /// [`Panel::send_text_to`] the tab in front.
    #[cfg(test)]
    pub fn send_text(&mut self, text: &str) -> Option<u64> {
        let id = self.active_tab()?.id;
        self.send_text_to(id, text)
    }

    /// The Enter after a send, into the tab `id` (not another one that came to the front since, and not one whose
    /// shell ended). True when it was written.
    pub fn send_enter(&self, id: u64) -> bool {
        match self.tabs.iter().find(|t| t.id == id) {
            // Its session ended since the paste: the Enter would run the text in the shell left behind.
            Some(t) if !t.ended() && tab_live(t) => {
                t.write(crate::quick_send::SUBMIT.to_vec());
                true
            }
            _ => false,
        }
    }

    /// A question card's pick: `key` as typed keys (no paste marks) into tab `id`, only when
    /// [`crate::quick_send::ready`] holds. Gives the tab's id.
    pub fn send_key_to(&mut self, id: u64, key: &[u8]) -> Option<u64> {
        if key.is_empty() || !crate::quick_send::ready(&self.send_facts_of(id)) {
            return None;
        }
        let tab = self.tabs.iter().find(|t| t.id == id)?;
        tab.emu().sel_clear();
        tab.write(key.to_vec());
        tab.mark_dirty();
        Some(tab.id)
    }

    /// [`Panel::send_key_to`] the tab in front.
    #[cfg(test)]
    pub fn send_key(&mut self, key: &[u8]) -> Option<u64> {
        let id = self.active_tab()?.id;
        self.send_key_to(id, key)
    }

    /// A program runs in the shell of the tab in front (a dev server). Looks at the system's processes: not each frame.
    pub fn front_runs(&self) -> bool {
        self.active_tab()
            .is_some_and(|t| !t.ended() && fb_win::proc_watch::has_child(t.pid()))
    }

    /// Types `start` into the tab in front's shell, which waits behind its loading cover again (the card's "Start
    /// Claude"). False when there is no live tab.
    pub fn start_in_front(&mut self, start: StartCmd) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|t| !t.ended()) else {
            return false;
        };
        tab.loading = start
            .name
            .as_deref()
            .map(|n| crate::term_ready::Loading::new(&start.bytes, n, Instant::now()));
        tab.start_line = Some(start_line_of(&start.bytes));
        tab.agent = None;
        tab.forget_agent_proc();
        tab.agent_checked = false;
        tab.write(start.bytes);
        true
    }

    /// The agents with no hooks in the tabs (docs/quick-message.md 2.7), at each tick: a tab whose start command
    /// is up gets the agent its start line names (`custom`: the custom agent's command), unless the bar said which;
    /// once up, the shell's child process is that agent's, watched from then on; when it ends (or none came within
    /// [`AGENT_LOOK`]) the tab runs no agent any more. True when a tab changed.
    pub fn watch_agents(&mut self, custom: &crate::quick_agent::CustomAgent, now: Instant) -> bool {
        let mut changed = false;
        for t in &mut self.tabs {
            if t.ended() || t.loading.is_some() {
                continue;
            }
            if !t.agent_checked {
                t.agent_checked = true;
                if t.agent.is_none() {
                    t.agent = t
                        .start_line
                        .as_deref()
                        .and_then(|l| crate::quick_agent::agent_of_command(l, custom));
                    changed |= t.agent.is_some();
                }
            }
            if t.agent.as_ref().is_none_or(|a| a.agent.hooks()) {
                continue;
            }
            match t.agent_proc.as_ref() {
                Some(p) if p.alive() => {
                    // Settled once bracketed paste stayed on for a while (latched for this start).
                    if !t.agent_settled {
                        if t.emu().mode().bracketed_paste {
                            let since = *t.paste_since.get_or_insert(now);
                            if now.duration_since(since) >= AGENT_SETTLE {
                                log::info!("the agent in terminal tab {} settled", t.id);
                                t.agent_settled = true;
                                changed = true;
                            }
                        } else {
                            t.paste_since = None;
                        }
                    }
                }
                Some(_) => {
                    log::info!("the agent in terminal tab {} ended", t.id);
                    t.agent = None;
                    t.forget_agent_proc();
                    changed = true;
                }
                None => {
                    let from = *t.agent_look.get_or_insert(now);
                    if t.agent_next_look.is_some_and(|at| now < at) {
                        continue;
                    }
                    t.agent_next_look = Some(now + AGENT_LOOK_EVERY);
                    let kids = fb_win::proc_watch::children(t.pid());
                    let program = t
                        .start_line
                        .as_deref()
                        .and_then(|l| crate::quick_agent::split_ps(l).into_iter().next());
                    if let Some(w) = agent_child(&kids, program.as_deref())
                        .and_then(fb_win::proc_watch::ProcWatch::open)
                    {
                        log::info!(
                            "the agent in terminal tab {} runs as process {}",
                            t.id,
                            w.pid()
                        );
                        t.agent_proc = Some(w);
                        changed = true;
                    } else if now.duration_since(from) > AGENT_LOOK {
                        log::info!("no agent came up in terminal tab {}", t.id);
                        t.agent = None;
                        t.forget_agent_proc();
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// The bar started `agent` in tab `id` (or changed its model): it is the tab's agent, looked for again if its
    /// process is not known yet.
    pub fn set_agent(&mut self, id: u64, agent: crate::quick_agent::Running) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.agent = Some(agent);
            t.agent_checked = true;
        }
    }

    /// A pointer event on the body at (x, y) device pixels: a press, move or release of `button` (None: a move with
    /// no button, or a button the terminal does not know) with the modifiers. When the program asked for the mouse
    /// (and Shift is not held) it goes to the program as a report ([`crate::term_mouse`]); else the left button
    /// makes the selection: a press starts it, a move grows it. A Ctrl+press on a link gives the link's web address
    /// (the caller opens it as a browser tab); that press is never the program's.
    pub fn pointer(
        &mut self,
        kind: PointerKind,
        button: Option<MouseButton>,
        x: f64,
        y: f64,
        mods: MouseMods,
    ) -> Option<String> {
        let tab = self.tabs.get(self.active)?;
        if kind == PointerKind::Cancel {
            // The press ended with no release: the program gets its releases, the selection stops growing.
            let modes = {
                let emu = tab.emu();
                let mode = emu.mode();
                MouseModes {
                    tracking: mode.mouse,
                    sgr: mode.sgr_mouse,
                }
            };
            for bytes in self.mouse.cancel(modes) {
                self.send_report(bytes);
            }
            self.anchor = None;
            return None;
        }
        let (row, col, abs, modes, link) = {
            let emu = tab.emu();
            let (cols, rows) = (emu.cols(), emu.view_rows());
            let (row, col) = self.view.cell_at(x, y, cols, rows);
            let col = col.min(cols.saturating_sub(1));
            let mode = emu.mode();
            let link =
                (kind == PointerKind::Down && button == Some(MouseButton::Left) && mods.ctrl)
                    .then(|| {
                        emu.link_at_view(row, col)
                            .and_then(|m| link_to_open(&m.target, emu.shown_for(&m).as_deref()))
                    })
                    .flatten();
            (
                row,
                col,
                emu.viewport_top() + row,
                MouseModes {
                    tracking: mode.mouse,
                    sgr: mode.sgr_mouse,
                },
                link,
            )
        };
        if link.is_some() {
            // The link opens; neither the program nor the selection gets this press.
            return link;
        }
        let input = PtrIn {
            kind: match kind {
                PointerKind::Down => MouseKind::Press,
                PointerKind::Move => MouseKind::Move,
                PointerKind::Up => MouseKind::Release,
                PointerKind::Cancel => return None,
            },
            button,
            col,
            row,
            mods,
        };
        match self.mouse.event(&input, modes) {
            Route::Report(bytes) => {
                self.anchor = None;
                self.send_report(bytes);
            }
            Route::Select => {
                let tab = self.tabs.get(self.active)?;
                let mut emu = tab.emu();
                match kind {
                    PointerKind::Down => {
                        emu.sel_clear();
                        self.anchor = Some((abs, col));
                    }
                    PointerKind::Move => {
                        if let Some(a) = self.anchor
                            && a != (abs, col)
                        {
                            let (s, e) = if (abs, col) < a {
                                ((abs, col), (a.0, a.1 + 1))
                            } else {
                                (a, (abs, col + 1))
                            };
                            emu.sel_cells(s, e);
                        }
                    }
                    PointerKind::Up | PointerKind::Cancel => self.anchor = None,
                }
                drop(emu);
                tab.mark_dirty();
            }
            Route::Nothing => {}
        }
        None
    }

    /// The wheel: `dy` logical pixels (up positive, 60 a notch) at (x, y) device pixels. A program that owns the
    /// mouse gets wheel reports at that cell and the alternate screen gets arrows (whole notches only; the rest
    /// waits for the next turn); else the view scrolls about three lines a notch. Shift always scrolls the view.
    pub fn wheel(&mut self, dy: f32, x: f64, y: f64, shift: bool) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let (ctx, row, col) = {
            let emu = tab.emu();
            let m = emu.mode();
            let (cols, rows) = (emu.cols(), emu.view_rows());
            let (row, col) = self.view.cell_at(x, y, cols, rows);
            (
                WheelContext {
                    mouse: m.mouse,
                    sgr_mouse: m.sgr_mouse,
                    alt_screen: m.alt_screen,
                    alternate_scroll: m.alternate_scroll,
                    app_cursor: m.app_cursor,
                },
                row,
                col.min(cols.saturating_sub(1)),
            )
        };
        // Probe with one notch: does the program take the wheel at all?
        if wheel_route(1, &ctx, shift, col, row).is_some() {
            let (notches, rest) = take_notches(self.wheel_acc + dy);
            self.wheel_acc = rest;
            self.lines_acc = 0.0;
            match wheel_route(notches, &ctx, shift, col, row) {
                Some(WheelAction::Bytes(b)) => self.send_report(b),
                Some(WheelAction::ScrollView(n)) => {
                    tab.emu().scroll_view(n);
                    tab.mark_dirty();
                }
                Some(WheelAction::None) | None => {}
            }
            return;
        }
        self.wheel_acc = 0.0;
        // About three lines per wheel notch (120 units of 40 logical pixels). The part of a line a small step gives
        // is kept for the next one (a touchpad's slow scroll).
        let (lines, rest) = take_lines(self.lines_acc, dy);
        self.lines_acc = rest;
        if lines != 0 {
            tab.emu().scroll_view(lines);
            tab.mark_dirty();
        }
    }

    /// The find row's text changed (or Enter: `step`): the matches are counted and the next one is shown.
    pub fn find(&mut self, query: &str, step: Option<bool>) {
        self.find_query = query.to_string();
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let mut emu = tab.emu();
        emu.find_set(query);
        let found = match step {
            Some(true) | None => emu.find_next(query, step.is_none()),
            Some(false) => emu.find_prev(query),
        };
        if let Some((_, Some(scroll))) = found {
            emu.scroll_view(-scroll);
        }
        count_burst(&mut emu);
        drop(emu);
        self.find_seen = tab.output_count();
        self.find_refresh_at = None;
        tab.mark_dirty();
    }

    /// The panel's tick for find: new output counts the matches again (at most every [`FIND_REFRESH_GAP`]), and a
    /// count still running takes one slice. True when the screen changed.
    pub fn find_tick(&mut self, now: Instant) -> bool {
        if !self.find_open || self.find_query.is_empty() {
            return false;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        let out = tab.output_count();
        if out != self.find_seen {
            self.find_seen = out;
            self.find_refresh_at.get_or_insert(now + FIND_REFRESH_GAP);
        }
        let mut emu = tab.emu();
        let mut changed = false;
        if self.find_refresh_at.is_some_and(|t| now >= t) {
            self.find_refresh_at = None;
            emu.find_refresh();
            changed = true;
        }
        if emu.find_busy() {
            let clock = Instant::now();
            let ms = move || clock.elapsed().as_secs_f64() * 1000.0;
            emu.find_step(&ms);
            changed = true;
        }
        drop(emu);
        if changed {
            tab.mark_dirty();
        }
        changed
    }

    /// Closes find in every tab: a tab visited while find was open has matches and maybe a current match of its
    /// own (review of PR 31, 1: its selection was left, so Ctrl+C copied it instead of interrupting the program).
    pub fn find_close(&mut self) {
        self.find_open = false;
        for tab in &self.tabs {
            tab.emu().find_close();
            tab.mark_dirty();
        }
    }

    /// A search still counting, or a refresh of it owed: the timer keeps its fast rate.
    pub fn find_pending(&self) -> bool {
        self.find_open
            && !self.find_query.is_empty()
            && (self.find_refresh_at.is_some()
                || self
                    .tabs
                    .get(self.active)
                    .is_some_and(|t| t.emu().find_busy()))
    }

    /// The find row's readout: "3 of 7", "No results", or "" while nothing is searched.
    pub fn find_readout(&self) -> String {
        let Some(tab) = self.tabs.get(self.active) else {
            return String::new();
        };
        if self.find_query.is_empty() {
            return String::new();
        }
        let v = tab.emu().find_view();
        match (v.count, v.index) {
            (0, _) if v.done => "No results".into(),
            (n, Some(i)) => format!("{} of {n}", i + 1),
            (n, None) => format!("{n}"),
        }
    }

    /// Paints the tab in front when it changed (or `force`). None when nothing needs painting.
    pub fn frame(&mut self, focused: bool, force: bool) -> Option<slint::Image> {
        let (w, h) = self.body;
        if w == 0 || h == 0 {
            return None;
        }
        let wants = self.wants_frame();
        let tab = self.tabs.get(self.active)?;
        if !tab.take_dirty() && !force && !wants {
            return None;
        }
        self.repaint = false;
        let find_open = self.find_open;
        // The lock is let go before the paint (milliseconds): the shell's output goes on meanwhile.
        let (decor, links) = {
            let mut emu = tab.emu();
            let decor = self.view.capture(&mut emu, focused, find_open);
            let mut marks: Vec<_> = emu.last_links().iter().collect();
            marks.sort_by_key(|m| m.pieces.first().map(|p| (p.row, p.col)));
            let links: Vec<String> = marks
                .into_iter()
                .filter_map(|m| link_to_open(&m.target, emu.shown_for(m).as_deref()))
                .collect();
            (decor, links)
        };
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.offers.look(&links);
        }
        let img = self.view.paint(&decor, w, h);
        self.frames += 1;
        Some(img)
    }

    /// The local address the header offers.
    pub fn offer(&self) -> Option<&str> {
        self.tabs.get(self.active)?.offers.offer()
    }

    /// The offer was opened, or refused with its x: its address.
    pub fn answer_offer(&mut self, opened: bool) -> Option<String> {
        self.tabs.get_mut(self.active)?.offers.answer(opened)
    }

    /// Ends every shell and waits at most `within` for their threads (a quit never hangs on a console host).
    pub fn close_within(&mut self, within: Duration) -> bool {
        let t0 = Instant::now();
        for t in &mut self.tabs {
            t.close();
        }
        while t0.elapsed() < within {
            if self.tabs.iter().all(TermTab::finished) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20)); // sync-ok: the quit's bounded wait for the shells
        }
        let all = self.tabs.iter().all(TermTab::finished);
        for t in &mut self.tabs {
            t.reap();
        }
        all
    }

    /// The mouse part of the e2e state: the modes of the program in front and the last reports written.
    fn mouse_json(&self) -> serde_json::Value {
        let (tracking, sgr) = match self.tabs.get(self.active) {
            Some(t) => {
                let m = t.emu().mode();
                (
                    match m.mouse {
                        MouseTracking::None => "none",
                        MouseTracking::X10 => "x10",
                        MouseTracking::Vt200 => "click",
                        MouseTracking::Drag => "drag",
                        MouseTracking::Any => "any",
                    },
                    m.sgr_mouse,
                )
            }
            None => ("none", false),
        };
        serde_json::json!({
            "tracking": tracking,
            "sgr": sgr,
            "reporting": self.mouse.reporting(),
            "log": self.mouse_log,
        })
    }

    /// The e2e's view of the panel: each tab's shell, and the screen of the one in front as text.
    pub fn state_json(&self) -> serde_json::Value {
        let tabs: Vec<serde_json::Value> = self
            .tabs
            .iter()
            .map(|t| {
                serde_json::json!({
                    "id": t.id,
                    "pid": t.pid(),
                    "ended": t.ended(),
                    "error": t.error(),
                    "title": t.title(),
                    // Its loading cover (PR 30): the tool's name while it waits.
                    "loading": t.loading.as_ref().map(|l| l.name.clone()),
                    // The program asked for bracketed paste (the quick message bar sends only then).
                    "bracketed": t.emu().mode().bracketed_paste,
                    // A Claude Code session runs in it (its helper MCP server said so and still runs).
                    "live": t.ai.iter().any(fb_win::proc_watch::ProcWatch::alive),
                    // The agent the quick message bar started here, and the tab's start line.
                    "agent": t.agent.as_ref().map(|a| a.agent.word()),
                    "agent_live": tab_live(t),
                    "agent_pid": t.agent_proc.as_ref().map(fb_win::proc_watch::ProcWatch::pid),
                    "agent_settled": t.agent_settled,
                    "shell_child": fb_win::proc_watch::has_child(t.pid()),
                    "model": t.agent.as_ref().map(|a| a.model.clone()),
                    "start_line": t.start_line,
                })
            })
            .collect();
        let (screen, cols, rows, scrolled, history) = match self.tabs.get(self.active) {
            Some(t) => {
                let emu = t.emu();
                let rows = emu.view_rows();
                let from = rows.saturating_sub(STATE_ROWS);
                let lines: Vec<String> = (from..rows)
                    .map(|r| emu.row_text(i32::try_from(r).unwrap_or(0)))
                    .collect();
                (
                    lines,
                    emu.cols(),
                    rows,
                    emu.display_offset(),
                    emu.history_size(),
                )
            }
            None => (Vec::new(), 0, 0, 0, 0),
        };
        let m = self.view.metrics();
        let cell = [m.cell_w, m.cell_h, m.padding];
        serde_json::json!({
            "tabs": tabs,
            "active": self.active,
            "screen": screen,
            "cols": cols,
            "rows": rows,
            // The scrollback: lines the view is scrolled up from the bottom, and lines held above the screen.
            "scrolled": scrolled,
            "history": history,
            "body": [self.body.0, self.body.1],
            "frames": self.frames,
            "find_open": self.find_open,
            "find_readout": self.find_readout(),
            "clip": self.e2e_clip,
            // Device pixels: the cell's width and height and the body's padding (the e2e points at cells).
            "cell": cell,
            "conpty": conpty_state(),
            // The program's mouse modes and the reports written to it (PR 18).
            "mouse": self.mouse_json(),
        })
    }
}

/// Which ConPTY this process loaded (the e2e checks it is the bundled one).
fn conpty_state() -> serde_json::Value {
    match fb_term::conpty::loaded_module_path() {
        Some(p) => serde_json::json!(p.to_string_lossy()),
        None => serde_json::Value::Null,
    }
}

/// The address a Ctrl+click on a link opens as a browser tab, if any. Only an http or https address passes
/// (`fb_term::link_target::click_action`: an OSC 8 link's target and the address its label shows are both
/// checked), and then the same check as an address handed over by a second launch (`fb_web::url::normalize_url`:
/// no login in the address, at most `TARGET_MAX` characters). A file path, `file:`, `javascript:`, `data:` or a
/// browser page opens nothing: any program's output can print such a link.
fn link_to_open(target: &LinkTarget, shown: Option<&str>) -> Option<String> {
    match fb_term::link_target::click_action(target, shown, None, 0) {
        LinkAction::OpenUrl(u) => fb_web::url::normalize_url(&u).ok(),
        LinkAction::OpenPath { .. } | LinkAction::Nothing => None,
    }
}

/// The tab in front after the tab at `closed` was removed, `left` tabs remaining: a tab left of the one in front
/// moves it one place down; the one in front closed gives the one after it (or the last).
fn active_after_close(active: usize, closed: usize, left: usize) -> usize {
    let active = if closed < active { active - 1 } else { active };
    active.min(left.saturating_sub(1))
}

/// Lines the view scrolls for `dy` logical pixels (up positive), with `acc` lines not yet scrolled from before:
/// three lines a wheel notch (`term_mouse::NOTCH_PX`, 60 px in Slint's winit backend). Gives the whole lines and
/// the rest, so a touchpad's many small steps add up instead of each rounding to nothing.
fn take_lines(acc: f32, dy: f32) -> (i32, f32) {
    let total = acc + dy / crate::term_mouse::NOTCH_PX * 3.0;
    if !total.is_finite() {
        return (0, 0.0);
    }
    let whole = total.trunc();
    (whole as i32, total - whole)
}

/// A pointer event on the terminal body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    Down,
    Move,
    Up,
    /// The press ended without a release reaching the body (Slint's `PointerEventKind::Cancel`, or the grab lost).
    Cancel,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review of PR 52: the agent's process is the shell's child of its program's name, never a prompt helper.
    #[test]
    fn the_agent_s_process_is_the_child_of_its_name() {
        let kids = |v: &[(u32, &str)]| -> Vec<(u32, String)> {
            v.iter().map(|(p, n)| (*p, (*n).to_string())).collect()
        };
        let both = kids(&[(1, "oh-my-posh.exe"), (2, "node.exe"), (3, "codex.exe")]);
        assert_eq!(agent_child(&both, Some("codex")), Some(3));
        assert_eq!(agent_child(&both, Some("C:\\bin\\codex.cmd")), Some(3));
        // An npm shim: no child of the program's name, the first that is no prompt helper.
        assert_eq!(agent_child(&both, Some("agy")), Some(2));
        // Only a prompt helper (the command failed, the prompt is drawn): none.
        assert_eq!(
            agent_child(
                &kids(&[(1, "oh-my-posh.exe"), (4, "git.exe")]),
                Some("aider")
            ),
            None
        );
        assert_eq!(agent_child(&[], Some("codex")), None);
        assert!(is_claude(&kids(&[(1, "git.exe"), (2, "Claude.exe")])));
        // A server started after it ended in the same shell is not it.
        assert!(!is_claude(&kids(&[(2, "node.exe"), (3, "claude-x.exe")])));
    }

    fn osc8(uri: &str) -> LinkTarget {
        LinkTarget::Osc8 { uri: uri.into() }
    }

    #[test]
    fn a_ctrl_click_opens_only_web_addresses() {
        assert_eq!(
            link_to_open(&LinkTarget::Web("https://example.com/a".into()), None).as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            link_to_open(&osc8("http://127.0.0.1:8080/x"), None).as_deref(),
            Some("http://127.0.0.1:8080/x")
        );
        for bad in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "data:text/html,hi",
            "edge://settings",
            "about:config",
            "ms-settings:privacy",
            "http://user:pass@example.com/",
        ] {
            assert_eq!(link_to_open(&osc8(bad), None), None, "{bad}");
            assert_eq!(
                link_to_open(&LinkTarget::Web(bad.into()), None),
                None,
                "{bad}"
            );
        }
        // A label that shows another web address opens the address it shows.
        assert_eq!(
            link_to_open(
                &osc8("https://other.example/"),
                Some("https://shown.example/p")
            )
            .as_deref(),
            Some("https://shown.example/p")
        );
        let long = format!(
            "https://example.com/{}",
            "a".repeat(fb_web::url::TARGET_MAX)
        );
        assert_eq!(link_to_open(&osc8(&long), None), None);
        assert_eq!(
            link_to_open(
                &LinkTarget::Path {
                    text: "C:/x.txt".into(),
                    line: None,
                    col: None,
                    alts: Vec::new(),
                },
                None
            ),
            None
        );
    }

    /// A question card's pick: the digit as a typed key, only into a program that asked for bracketed paste.
    #[test]
    fn a_question_pick_types_its_key_with_no_paste_marks() {
        let mut p = Panel::new(1.0, true);
        assert_eq!(p.send_key(b"1"), None, "no tab");
        let (tab, rx) = TermTab::listened(3);
        p.tabs.push(tab);
        p.active = 0;
        assert_eq!(p.send_key(b"1"), None, "a bare shell");
        assert!(rx.try_recv().is_err());
        p.tabs[0].emu().feed(b"\x1b[?2004h");
        assert_eq!(p.send_key(b"1"), None, "bracketed paste but no AI session");
        assert!(p.ai_started(3, std::process::id()));
        assert_eq!(p.send_key(b""), None);
        assert_eq!(p.send_key(b"2"), Some(3));
        assert_eq!(rx.try_recv().unwrap(), b"2".to_vec());
    }

    /// The local address on the painted screen is offered, a wrapped one whole; a site's is not.
    #[test]
    fn the_painted_screens_local_address_is_offered() {
        let mut p = Panel::new(1.0, true);
        assert_eq!(p.offer(), None);
        let (tab, _rx) = TermTab::listened(4);
        p.tabs.push(tab);
        p.active = 0;
        p.body = (320, 400);
        let show = |p: &mut Panel, text: &str| {
            p.tabs[0].emu().feed(text.as_bytes());
            assert!(p.frame(true, true).is_some());
            p.offer().map(str::to_string)
        };
        assert_eq!(show(&mut p, "see https://example.com/a\r\n"), None);
        let cols = p.tabs[0].emu().cols();
        let long = format!("http://localhost:5173/{}", "a".repeat(cols));
        assert_eq!(show(&mut p, &format!("{long}\r\n")), Some(long));
        let vite = "  Local:   http://localhost:5174/\r\n  Network: http://192.168.1.4:5174/\r\n";
        assert_eq!(
            show(&mut p, vite).as_deref(),
            Some("http://localhost:5174/")
        );
        // Opened: quiet while it stands there.
        assert!(p.answer_offer(true).is_some());
        assert_eq!(show(&mut p, "x"), None);
        assert_eq!(show(&mut p, "\x1b[2J\x1b[3J\x1b[H"), None);
        assert_eq!(
            show(&mut p, vite).as_deref(),
            Some("http://localhost:5174/")
        );
    }

    /// The quick message bar's send (docs/quick-message.md 2.1): only into a program that asked for bracketed paste,
    /// as one paste with the selection ended and the view at the prompt; the Enter goes apart, to the same tab only.
    #[test]
    fn the_quick_send_writes_one_bracketed_paste_then_enter_apart() {
        let mut p = Panel::new(1.0, true);
        assert_eq!(p.send_text("hi"), None, "no tab");
        let (tab, rx) = TermTab::listened(7);
        p.tabs.push(tab);
        p.active = 0;
        // A bare shell prompt: no bracketed paste, nothing written.
        assert_eq!(p.send_text("dir"), None);
        assert!(rx.try_recv().is_err());
        // The program turns bracketed paste on; the view is scrolled back and text is selected.
        {
            let mut emu = p.tabs[0].emu();
            emu.feed(b"\x1b[?2004h");
            for i in 0..40 {
                emu.feed(format!("line {i}\r\n").as_bytes());
            }
            emu.scroll_view(5);
            emu.sel_cells((0, 0), (0, 3));
            assert!(emu.has_selection() && emu.display_offset() > 0);
        }
        // Bracketed paste alone is no proof: bash, zsh, fish and Python's prompt turn it on too. Nothing is written
        // until the helper's MCP server of a Claude Code session in this tab said so (a running process stands in).
        assert!(!p.send_facts().live);
        assert_eq!(p.send_text("echo hi"), None);
        assert!(rx.try_recv().is_err());
        assert!(!p.ai_started(8, std::process::id()), "another tab");
        assert!(!p.ai_started(7, 0), "no such process");
        assert!(p.ai_started(7, std::process::id()));
        assert!(p.ai_started(7, std::process::id()), "once only");
        assert_eq!(p.tabs[0].ai.len(), 1);
        assert!(p.send_facts().live);
        assert_eq!(p.send_text("find this\ncheaper"), Some(7));
        assert_eq!(
            rx.try_recv().unwrap(),
            b"\x1b[200~find this\rcheaper\x1b[201~".to_vec()
        );
        assert!(rx.try_recv().is_err(), "no Enter in the paste's write");
        {
            let emu = p.tabs[0].emu();
            assert!(!emu.has_selection() && emu.display_offset() == 0);
        }
        // The Enter: to that tab only.
        assert!(p.send_enter(7));
        assert_eq!(rx.try_recv().unwrap(), b"\r".to_vec());
        assert!(!p.send_enter(8));
        assert!(rx.try_recv().is_err());
        // A tab waiting for its tool: held, nothing written.
        p.tabs[0].loading = Some(crate::term_ready::Loading::new(
            b"claude\r",
            "Claude",
            Instant::now(),
        ));
        assert_eq!(p.send_text("x"), None);
        assert!(rx.try_recv().is_err());
        // "Start Claude" types the command and waits again.
        p.tabs[0].loading = None;
        assert!(p.start_in_front(StartCmd {
            bytes: b"claude\r".to_vec(),
            name: Some("Claude".into()),
        }));
        assert_eq!(rx.try_recv().unwrap(), b"claude\r".to_vec());
        assert!(p.send_facts().loading);
    }

    /// Claude exits back to a shell that keeps bracketed paste on (bash): its MCP server ends with it, so the tab is
    /// no longer live and nothing is written.
    #[test]
    fn an_ended_ai_session_is_not_live_any_more() {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut p = Panel::new(1.0, true);
        let (tab, rx) = TermTab::listened(5);
        p.tabs.push(tab);
        p.active = 0;
        p.tabs[0].emu().feed(b"\x1b[?2004h");
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("ping starts");
        assert!(p.ai_started(5, child.id()));
        assert!(p.send_facts().live);
        assert_eq!(p.send_text("x"), Some(5));
        assert!(rx.try_recv().is_ok());
        // Ended by its handle (its PID), never by name.
        child.kill().expect("ended");
        child.wait().expect("waited");
        let facts = p.send_facts();
        assert!(facts.bracketed && !facts.live);
        // The paste's Enter, due a moment later, is not written into the shell left behind.
        assert!(!p.send_enter(5));
        assert_eq!(p.send_text("ls"), None);
        assert_eq!(p.send_key(b"1"), None);
        assert!(rx.try_recv().is_err());
    }

    /// Audit 2026-12-06, 11: closing a tab left of the one in front keeps that one in front (it used to bring the
    /// next one, which then took the keys and pastes).
    #[test]
    fn closing_a_tab_left_of_the_front_one_keeps_the_front_one() {
        // [A, B, C], B in front: A closes, B (now at 0) stays in front.
        assert_eq!(active_after_close(1, 0, 2), 0);
        // C closes: B stays.
        assert_eq!(active_after_close(1, 2, 2), 1);
        // B itself closes: the one after it (C, now at 1).
        assert_eq!(active_after_close(1, 1, 2), 1);
        // The last one in front closes: the new last.
        assert_eq!(active_after_close(2, 2, 2), 1);
        // The only tab closes.
        assert_eq!(active_after_close(0, 0, 0), 0);
        // `drop_ended` closes from the back: A and C ended, B in front stays in front.
        let mut active = 1;
        let mut len = 3;
        for i in [2, 0] {
            len -= 1;
            active = active_after_close(active, i, len);
        }
        assert_eq!((active, len), (0, 1));
    }

    /// PR 27: a tab keeps where the cursor stopped after each read of output, oldest first, capped, and a take
    /// empties it.
    #[test]
    fn the_cursor_stops_are_kept_in_order_and_capped() {
        let tab = TermTab::idle(1);
        let t0 = Instant::now();
        for i in 0..(crate::term_caret::STOPS_KEPT + 5) {
            record_stop(&tab.shared.stops, i32::try_from(i).unwrap(), 3, t0);
        }
        let stops = tab.take_cursor_stops();
        assert_eq!(stops.len(), crate::term_caret::STOPS_KEPT);
        assert_eq!(stops[0].line, 5, "the oldest let go");
        assert_eq!(
            stops.last().map(|s| s.line),
            Some(i32::try_from(crate::term_caret::STOPS_KEPT + 4).unwrap())
        );
        assert!(tab.take_cursor_stops().is_empty());
    }

    /// Audit 2026-12-06, 27: small wheel steps (a touchpad) add up to lines instead of each rounding to none.
    #[test]
    fn small_wheel_steps_add_up_to_lines() {
        let mut acc = 0.0;
        let mut lines = 0;
        // 6 px a step: 0.3 lines each, which used to round to 0 every time.
        for _ in 0..10 {
            let (n, rest) = take_lines(acc, 6.0);
            lines += n;
            acc = rest;
        }
        assert_eq!(lines, 3, "ten 6 px steps are three lines");
        assert!(acc.abs() < 1e-3, "{acc}");
        // A notch (60 px) is three lines, down as up. Audit 2026-12-07, finding 27: it was 4.5.
        assert_eq!(take_lines(0.0, 60.0), (3, 0.0));
        assert_eq!(take_lines(0.0, -60.0), (-3, 0.0));
        assert_eq!(take_lines(0.0, 40.0).0, 2);
        // Steps down take back what steps up left.
        let (n, rest) = take_lines(0.0, 6.0);
        assert_eq!(n, 0);
        let (n, rest) = take_lines(rest, -6.0);
        assert_eq!(n, 0);
        assert!(rest.abs() < 1e-6);
        assert_eq!(take_lines(0.0, f32::NAN), (0, 0.0));
    }

    /// Audit 2026-12-06, 18: a new body size that keeps the grid's columns and rows, and a new scale, paint the tab
    /// again (the old image was stretched until the shell printed).
    #[test]
    fn a_new_body_or_scale_asks_for_a_frame() {
        let mut p = Panel::new(1.0, true);
        assert!(!p.wants_frame());
        p.set_body(800, 400);
        assert!(p.repaint, "a first body");
        p.repaint = false;
        // A pixel more is the same grid, but the image's box changed.
        p.set_body(801, 400);
        assert!(p.repaint, "a body one pixel wider");
        p.repaint = false;
        p.set_body(801, 400);
        assert!(!p.repaint, "the same body");
        p.set_scale(1.0);
        assert!(!p.repaint, "the same scale");
        p.set_scale(1.5);
        assert!(p.repaint, "a new scale");
        assert!(p.wants_frame());
        // Review of PR 19, 9: with a tab that printed nothing new, the asked frame is painted without `force`, and
        // only once.
        p.tabs.push(TermTab::idle(1));
        p.active = 0;
        assert!(
            p.frame(false, false).is_some(),
            "the asked frame is painted"
        );
        assert!(p.frame(false, false).is_none(), "and then nothing is new");
        p.set_body(900, 400);
        assert!(p.frame(false, false).is_some(), "a new body is painted");
    }

    /// A new body size reflows the front tab only; a tab behind it takes the size when it comes to the front.
    #[test]
    fn a_tab_behind_is_resized_when_it_comes_to_the_front() {
        let mut p = Panel::new(1.0, true);
        for id in [1, 2] {
            p.tabs.push(TermTab::idle(id));
        }
        p.active = 0;
        p.set_body(800, 400);
        let cols = usize::from(p.view.dims(800, 400).0);
        assert_ne!(
            cols, 20,
            "the body asks for another width than the tabs have"
        );
        assert_eq!(p.tabs[0].emu().cols(), cols);
        assert_eq!(p.tabs[1].emu().cols(), 20);
        p.pick(1);
        assert_eq!(p.tabs[1].emu().cols(), cols);
    }

    /// Audit 2026-12-07, finding 11: with find open, the tab brought to the front (picked, or after a close) is
    /// searched for the query too; it used to say "No results" and mark nothing.
    #[test]
    fn each_window_numbers_its_terminal_tabs_apart_from_the_first() {
        assert_eq!(Panel::for_window(1.0, true, 1).next_id, 1);
        assert_eq!(Panel::for_window(1.0, true, 3).next_id, 2_000_001);
    }

    #[test]
    fn find_follows_the_tab_in_front() {
        let mut p = Panel::new(1.0, true);
        for id in [1, 2, 3] {
            let t = TermTab::idle(id);
            t.emu().feed(b"fb-x\r\nfb-x fb-x\r\n");
            p.tabs.push(t);
        }
        p.active = 0;
        p.find_open = true;
        p.find("fb-x", None);
        assert!(p.find_readout().ends_with(" of 3"), "{}", p.find_readout());
        // A tab brought to the front is counted, not landed on (review of PR 31, 1): no selection, no scroll.
        p.pick(1);
        assert_eq!(p.find_readout(), "3");
        assert!(!p.tabs[1].emu().has_selection());
        // The first tab keeps its own current match.
        p.pick(0);
        assert!(p.find_readout().ends_with(" of 3"), "{}", p.find_readout());
        // The tab in front closes: the one after it (never searched yet) comes to the front, counted.
        p.pick(1);
        p.close_tab(1);
        assert_eq!((p.active, p.tabs[1].id), (1, 3));
        assert_eq!(p.find_readout(), "3");
    }

    /// Review of PR 31, 3: a shell that fails at its start keeps its tab; a later exit, or a clean one, closes it.
    #[test]
    fn only_an_early_failure_keeps_the_tab() {
        let ms = Duration::from_millis;
        assert!(early_failure(Some(1), ms(300)));
        assert!(early_failure(None, ms(300)));
        assert!(!early_failure(Some(0), ms(300)));
        assert!(!early_failure(Some(1), ms(5000)));
        assert!(!early_failure(Some(0), ms(5000)));
    }

    /// Review of PR 31, 1: closing find clears every tab, not only the one in front. A tab that was searched keeps
    /// no current match, no matches and no selection the match put there.
    #[test]
    fn closing_find_clears_every_tab() {
        let mut p = Panel::new(1.0, true);
        for id in [1, 2] {
            let t = TermTab::idle(id);
            t.emu().feed(b"fb-x\r\nfb-x fb-x\r\n");
            p.tabs.push(t);
        }
        p.active = 0;
        p.find_open = true;
        p.find("fb-x", None);
        p.pick(1);
        // Enter in the second tab lands a match there and selects it.
        p.find("fb-x", Some(true));
        assert!(p.tabs[1].emu().has_selection());
        p.pick(0);
        assert!(p.tabs[0].emu().has_selection());
        p.find_close();
        for t in &p.tabs {
            let e = t.emu();
            let v = e.find_view();
            assert!(!e.has_selection(), "tab {}: a selection is left", t.id);
            assert!(
                v.active.is_none() && v.matches.is_empty(),
                "tab {}: a find view is left",
                t.id
            );
        }
    }

    /// Audit 2026-12-06, 19: a cell only a lazily found fallback font covers is drawn blank at first; when the font
    /// arrives the panel asks for a frame, even with no output from the shell after it.
    /// Audit 2026-12-13, 14: a view repaints only the rows that changed, and its frame is still the one a fresh
    /// view paints, also while the window holds the last frame.
    #[test]
    fn a_repainted_frame_equals_a_full_one() {
        let pixels = |i: &slint::Image| i.to_rgba8_premultiplied().unwrap().as_bytes().to_vec();
        let mut view = View::new(1.25);
        let mut emu = Emulator::new(30, 6);
        let writes = [
            "one\r\n",
            "\x1b[31mtwo\x1b[0m gjpqy |\r\n",
            "\x1b[1;1Hover\x1b[6;1H",
            "",
            "\x1b[4munder\x1b[0m\x1b[7mback\x1b[0m",
            "\x1b[2J",
            "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh",
            "\x1b[3;3H",
        ];
        // The frame the window holds, as it holds the last one.
        let mut held = None;
        for (i, w) in writes.iter().enumerate() {
            emu.feed(w.as_bytes());
            let focused = i % 3 != 0;
            let now = view.render(&mut emu, 320, 130, focused, false);
            let full = View::new(1.25).render(&mut emu, 320, 130, focused, false);
            assert!(pixels(&now) == pixels(&full), "write {i}");
            held = Some(now);
        }
        drop(held);
        // Sizes that grow, shrink and come back: a buffer of an old size may be the right one again, owing rows the
        // picture no longer has.
        let sizes = [
            (300, 120),
            (300, 120),
            (400, 300),
            (300, 120),
            (300, 120),
            (200, 80),
            (400, 300),
            (300, 120),
        ];
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            emu.feed(format!("\r\nsize {i}").as_bytes());
            let now = view.render(&mut emu, w, h, true, false);
            let full = View::new(1.25).render(&mut emu, w, h, true, false);
            assert!(pixels(&now) == pixels(&full), "size {i}: {w} x {h}");
        }
    }

    #[test]
    fn a_fallback_font_that_arrives_asks_for_a_frame() {
        let mut p = Panel::new(1.0, true);
        let mut emu = Emulator::new(10, 2);
        emu.feed("x\u{3FFFD}".as_bytes());
        let _ = p.view.render(&mut emu, 200, 60, true, false);
        let t0 = Instant::now();
        while !p.wants_frame() {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "the fallback's answer never asked for a frame"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!p.repaint, "only the fallback asks");
        // The frame takes the answer: no more frames are asked for.
        let _ = p.view.render(&mut emu, 200, 60, true, false);
        assert!(!p.wants_frame());
    }

    #[test]
    fn ctrl_y_as_a_control_character_is_not_shift_tab() {
        let e = key_event("\u{19}", true, false, false).unwrap();
        assert_eq!(
            (e.key.as_str(), e.code.as_str(), e.ctrl),
            ("y", "KeyY", true)
        );
        let e = key_event("\u{19}", false, true, false).unwrap();
        assert_eq!((e.key.as_str(), e.shift), ("Tab", true));
        let e = key_event("\u{19}", true, true, false).unwrap();
        assert_eq!(e.key, "Tab");
        // Ctrl+H as U+0008 is Ctrl+Backspace, which the encoder sends as ^H (0x08), as Ctrl+H.
        let e = key_event("\u{8}", true, false, false).unwrap();
        assert_eq!((e.key.as_str(), e.ctrl), ("Backspace", true));
    }

    #[test]
    fn slint_keys_become_the_encoders_keys() {
        let e = key_event("a", false, false, false).unwrap();
        assert_eq!((e.key.as_str(), e.code.as_str()), ("a", "KeyA"));
        assert_eq!(e.text.as_deref(), Some("a"));
        let up = key_event("\u{F700}", false, false, false).unwrap();
        assert_eq!(up.key, "ArrowUp");
        assert_eq!(
            key_event("\u{F704}", false, false, false).unwrap().key,
            "F1"
        );
        assert_eq!(
            key_event("\u{F70F}", false, false, false).unwrap().key,
            "F12"
        );
        let ret = key_event("\n", false, false, false).unwrap();
        assert_eq!(ret.key, "Enter");
        let back = key_event("\u{19}", false, true, false).unwrap();
        assert_eq!((back.key.as_str(), back.shift), ("Tab", true));
        // Ctrl+C as a control character is the letter, with no text.
        let c = key_event("\u{3}", true, false, false).unwrap();
        assert_eq!(
            (c.key.as_str(), c.code.as_str(), c.text),
            ("c", "KeyC", None)
        );
        // A lone Shift (Slint's U+0010) sends nothing.
        assert!(key_event("\u{10}", false, true, false).is_none());
        // Nor does any modifier key pressed while others are held: Ctrl+Shift+A sent Ctrl+P first.
        for c in '\u{10}'..='\u{18}' {
            for held in 0..8 {
                let (ctrl, shift, alt) = (held & 1 != 0, held & 2 != 0, held & 4 != 0);
                let e = key_event(&c.to_string(), ctrl, shift, alt);
                assert!(e.is_none(), "{c:?} with {held:03b}");
            }
        }
        // Ctrl+P itself still is one.
        let p = key_event("p", true, false, false).unwrap();
        assert_eq!(fb_term::key_encode::encode_key(&p, false), Some(vec![0x10]));
        assert!(key_event("", false, false, false).is_none());
    }

    #[test]
    fn the_encoded_bytes_are_the_shells() {
        let enc = |t: &str, c: bool| {
            fb_term::key_encode::encode_key(&key_event(t, c, false, false).unwrap(), false)
        };
        assert_eq!(enc("x", false), Some(b"x".to_vec()));
        assert_eq!(enc("\n", false), Some(b"\r".to_vec()));
        assert_eq!(enc("c", true), Some(vec![3]));
        assert_eq!(enc("\u{F702}", false), Some(b"\x1b[D".to_vec()));
        assert_eq!(enc("\u{8}", false), Some(vec![0x7f]));
    }

    #[test]
    fn the_panel_keys_copy_paste_find_and_scroll() {
        let k = |t: &str, c: bool, s: bool| key_event(t, c, s, false).unwrap();
        assert_eq!(panel_key(&k("C", true, true), false), PanelKey::Copy);
        assert_eq!(panel_key(&k("c", true, false), true), PanelKey::Copy);
        assert_eq!(
            panel_key(&k("c", true, false), false),
            PanelKey::Shell,
            "Ctrl+C with no selection interrupts the program"
        );
        assert_eq!(panel_key(&k("v", true, false), false), PanelKey::Paste);
        assert_eq!(panel_key(&k("F", true, true), false), PanelKey::Find);
        assert_eq!(
            panel_key(&k("\u{F72C}", false, true), false),
            PanelKey::ScrollPage(1)
        );
        assert_eq!(panel_key(&k("l", true, false), false), PanelKey::Shell);
    }

    #[test]
    fn a_paste_is_bracketed_when_asked_and_never_carries_control_bytes() {
        assert_eq!(paste_bytes("a\r\nb\nc", false), b"a\rb\rc".to_vec());
        assert_eq!(paste_bytes("ls\x1b[2J\x03", false), b"ls[2J".to_vec());
        assert_eq!(paste_bytes("x", true), b"\x1b[200~x\x1b[201~".to_vec());
    }
}
