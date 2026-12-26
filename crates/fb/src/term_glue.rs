//! The terminal panel in the window (plan PR 8): Ctrl+` and the panel's buttons, the dock (right, bottom, left, or
//! its own window), the splitter, and the frames. The controller's side; the tabs and the painter are `term.rs`,
//! the maths `dock.rs`.
//!
//! Nothing is made before the first open: no panel, no painter, no shell, no timer. The dock's place and sizes
//! are read from `settings.json` at start (a small capped file) and written back when they change.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::dock::{self, Dock, Place, Side};
use crate::settings_file::{self, Settings};
use crate::settings_writer;
use crate::term::{Panel, PointerKind};
use crate::{AppWindow, Ctl, TermWindow, shell::WinId, with_win};
use fb_term::mouse_report::{MouseButton, MouseMods};

/// How often the panel looks for output while it is open.
const TICK: Duration = Duration::from_millis(16);
/// How often it looks while hidden, with nothing due: only for shells that ended (`exit`), so a hidden panel costs
/// next to nothing.
const IDLE_TICK: Duration = Duration::from_millis(500);
/// An open panel with a quiet shell. Output wakes the panel itself ([`Ctl::term_wake`]); this only catches what
/// has no event (a resize of its body, the caret's check).
const QUIET_TICK: Duration = Duration::from_millis(100);
/// After output, a change or a move of the panel, the timer stays fast this long (the caret's 250 ms hold ends
/// inside it).
const BUSY_FOR: Duration = Duration::from_millis(500);
/// A dock change is written this long after the last one (a splitter drag writes once, at its end).
const SETTINGS_DELAY: Duration = Duration::from_millis(400);
/// The longest a quit waits for the shells to end.
pub const TERM_CLOSE_WITHIN: Duration = Duration::from_secs(2);
/// The e2e state is written at most this often for terminal output alone.
const STATE_GAP: Duration = Duration::from_millis(100);

/// The terminal's part of the controller.
pub struct TermUi {
    pub panel: Option<Panel>,
    pub dock: Dock,
    pub window: Option<TermWindow>,
    timer: Option<slint::Timer>,
    /// A splitter drag: where it was pressed (logical, window) and the size then.
    split: Option<(f32, f32, f32)>,
    settings_file: PathBuf,
    settings_due: Option<Instant>,
    last_state: Option<Instant>,
    /// A change the e2e state has not been written for yet.
    state_owed: bool,
    /// The detached window got its styles (see `style_term_window`).
    window_styled: bool,
    /// The frame painted last goes to the detached window (true) or the docked panel.
    painted_detached: Option<bool>,
    /// The hidden system caret magnifiers follow (PR 27).
    caret: CaretGlue,
    /// The terminal's key and what a new tab starts with (PR 28, the settings page).
    pub prefs: crate::term_prefs::TermPrefs,
    /// The settings page is waiting for a new terminal key (PR 28), and its line under the key.
    pub recording: bool,
    pub key_note: Option<(String, bool)>,
    /// The saved key was refused at the start (Ctrl+Space, taken by the quick message bar since): the line the
    /// Terminal section shows the first time it is opened.
    pub refused_note: Option<String>,
    /// A failed save of what new tabs start with: the line under "Start with" (review of PR 28, 10).
    pub start_note: Option<String>,
    /// The command field's text is not written yet: it is saved a moment after the last keystroke, on Enter, and
    /// at the quit (review of PR 28, 6: a write per keystroke on the UI thread).
    custom_unsaved: bool,
    custom_save: slint::Timer,
    /// The panel was made at launch, hidden (PR 30), for the e2e.
    pub prestarted: bool,
    /// What the e2e state last said of a hidden panel's tab ([`crate::term::Panel::state_key`]).
    hidden_key: u64,
    /// The timer stays fast until then, and when its last tick ran.
    busy_until: Option<Instant>,
    ticked: Option<Instant>,
    tick_reported: Option<Duration>,
}

/// How long the command field rests before its text is written to `settings.json`.
const CUSTOM_SAVE_WAIT: Duration = Duration::from_millis(600);

/// The terminal's system caret (PR 27, `term_caret.rs`): the plan of calls, the window that has the caret, the hold.
#[derive(Debug, Default)]
struct CaretGlue {
    plan: fb_win::system_caret::CaretPlan,
    /// The window the caret was made in (the main window or the detached one), while one exists.
    hwnd: Option<isize>,
    follower: crate::term_caret::CaretFollower,
    /// The tab the hold is for (a new tab in front starts a new hold).
    tab: Option<u64>,
    /// The grid's columns and rows at the last tick (a resize lets the hold go).
    dims: (usize, usize),
    /// The cell (view row, column) and the place (client x, y, height, device px) last given, for the e2e.
    cell: Option<(usize, usize)>,
    rect: Option<(i32, i32, i32)>,
    /// The place given at the last sync.
    last: Option<(i32, i32, i32)>,
    /// The error of the last calls made (0: they all ran), for the e2e.
    error: u32,
    /// The last call that failed, how many batches failed, and how often Windows took the caret away (for the e2e).
    fail: Option<fb_win::system_caret::CaretFail>,
    fails: u32,
    lost: u32,
    /// No call before this, after a failure (a failing call is not made again every tick).
    retry_at: Option<Instant>,
    /// The failure last logged (the call's kind and the error), so one cause logs once.
    logged: Option<(std::mem::Discriminant<fb_win::system_caret::CaretOp>, u32)>,
    /// Ticks counted, for the check that the caret is still there.
    ticks: u32,
}

/// The pause after a failed caret call before it is tried again.
const CARET_RETRY: Duration = Duration::from_millis(200);
/// Every this many ticks the caret Windows has is compared with the plan.
const CARET_CHECK_TICKS: u32 = 4;

impl TermUi {
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let dock = read_settings(&settings_file);
        let (prefs, refused) = crate::term_prefs::read_noting(&settings_file);
        fb_tabs::keymap::set_terminal_key(prefs.key);
        // A saved key the browser took since (Ctrl+Space): Ctrl+` is saved in its place, so the page says it once.
        let refused_note = refused.inspect(|_| {
            if let Err(e) = crate::term_prefs::save(&settings_file, &prefs) {
                log::warn!("the terminal's settings: {e}");
            }
        });
        Self {
            panel: None,
            dock,
            window: None,
            timer: None,
            split: None,
            settings_file,
            settings_due: None,
            busy_until: None,
            ticked: None,
            tick_reported: None,
            last_state: None,
            state_owed: false,
            window_styled: false,
            painted_detached: None,
            caret: CaretGlue::default(),
            prefs,
            recording: false,
            key_note: None,
            refused_note,
            start_note: None,
            custom_unsaved: false,
            custom_save: slint::Timer::default(),
            prestarted: false,
            hidden_key: 0,
        }
    }
}

/// The dock as `settings.json` holds it (its `terminal` object); the default when the file is missing, too big or
/// broken (such a file is left as it is: never deleted, never written over).
fn read_settings(file: &Path) -> Dock {
    let s = settings_file::read(file);
    if let Settings::Unreadable(why) = &s {
        log::warn!("settings: {why}");
    }
    Dock::from_json(&s.get("terminal"))
}

/// The window's HWND, for a window that has one.
pub(crate) fn hwnd_of_window(w: &slint::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    w.with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    })
    .flatten()
}

impl Ctl {
    /// The settings page's "Let AI act in tabs" switch (PR 24; named so since PR 30): flipped, saved, and in force at once.
    pub(crate) fn toggle_helper_actions(&mut self) {
        let on = !self.helper.actions();
        self.helper.set_actions(on);
        self.sync();
    }

    /// The settings page's "Show when AI works in a page" switch (PR 25): flipped, saved, in force at once (off
    /// takes a glow that shows away now).
    pub(crate) fn toggle_helper_glow(&mut self) {
        let on = !self.helper.show_glow;
        self.helper.set_show_glow(on);
        self.glow_kick();
        self.sync();
    }

    /// The settings page's "New terminal tabs start with" (PR 28): 0 the shell only, 1 Claude, 2 Codex, 3 Antigravity
    /// (PR 30), 4 a command of the person's own. Saved at once; tabs already open are left as they are.
    pub(crate) fn set_term_start(&mut self, which: i32) {
        if let Some(s) = crate::term_prefs::StartWith::from_index(which) {
            self.win.term.prefs.start = s;
            self.save_start();
        }
        self.sync();
    }

    /// The settings page's command field (PR 28): in force as typed (one line), written a moment after the last
    /// keystroke ([`CUSTOM_SAVE_WAIT`]).
    pub(crate) fn set_term_custom(&mut self, text: &str) {
        let win = self.win_id;
        let clean = crate::term_prefs::clean_command(text);
        if clean != self.win.term.prefs.custom {
            self.win.term.prefs.custom = clean;
            self.win.term.custom_unsaved = true;
            self.win.term.custom_save.start(
                slint::TimerMode::SingleShot,
                CUSTOM_SAVE_WAIT,
                move || with_win(win, Ctl::flush_term_custom),
            );
        }
        self.sync();
    }

    /// Enter in the command field: its text is written now.
    pub(crate) fn term_custom_done(&mut self, text: &str) {
        self.set_term_custom(text);
        self.flush_term_custom();
    }

    /// Writes the command field's text if it is not written yet (its wait ended, Enter, the quit).
    pub(crate) fn flush_term_custom(&mut self) {
        if self.win.term.custom_unsaved {
            self.save_start();
            self.sync();
        }
    }

    /// Writes the start choice and its command; a failure is said under "Start with".
    fn save_start(&mut self) {
        self.win.term.start_note = None;
        self.save_term_prefs(|c, e| {
            c.win.term.start_note = Some(format!("Not saved: {e}"));
            c.sync();
        });
    }

    /// The terminal's settings, written off the window's thread; `failed` is told why they were not.
    fn save_term_prefs(&mut self, failed: impl FnOnce(&mut Ctl, String) + Send + 'static) {
        self.win.term.custom_unsaved = false;
        self.win.term.custom_save.stop();
        let file = self.win.term.settings_file.clone();
        let prefs = self.win.term.prefs.clone();
        settings_writer::later(
            "the terminal's settings",
            move || crate::term_prefs::save(&file, &prefs),
            failed,
        );
    }

    /// The settings page's "Change" on the terminal's key (PR 28): the next key pressed in the window is the new
    /// key (Escape cancels). Its Cancel (`on` false) stops waiting. Not a toggle: the button does what its label
    /// says, even when a second click arrives before the page shows the first.
    pub(crate) fn term_key_record(&mut self, on: bool) {
        self.win.term.recording = on;
        self.win.term.key_note = self
            .win
            .term
            .recording
            .then(|| ("Press the new keys. Esc cancels.".to_string(), false));
        if on {
            // One wait at a time: the quick message key's stops.
            self.win.quick_keys.recording = false;
            self.win.quick_keys.key_note = None;
        }
        self.sync();
    }

    /// A key pressed while the settings page waits for the terminal's new key. Lone modifiers wait on; Escape
    /// cancels; a refused key says why and waits on; an allowed one is saved and in force at once (the page, the
    /// window, the terminal and the detached window all read it from the keymap).
    pub(crate) fn term_key_recorded(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) {
        if !self.win.term.recording {
            return;
        }
        // Slint's own modifier keys (Shift U+0010 to MetaR U+0018) come as keys of their own. Ctrl+P to Ctrl+X never
        // come as those control characters here: the winit backend names a key by winit's `logical_key`, which Ctrl
        // does not change (Ctrl+P is "p"), so the overlap with `vk_of_slint`'s control-character path is not reached.
        if text
            .chars()
            .next()
            .is_some_and(|c| ('\u{10}'..='\u{18}').contains(&c))
        {
            return;
        }
        let vk = crate::slint_vk(text, ctrl);
        if vk == Some(fb_tabs::keymap::vk::ESCAPE) && !(ctrl || shift || alt) {
            self.win.term.recording = false;
            self.win.term.key_note = None;
            self.sync();
            return;
        }
        let key = fb_tabs::keymap::Key::new(vk.unwrap_or(0), ctrl, shift, alt);
        match fb_tabs::keymap::check_terminal_key(&key) {
            Ok(()) => {
                self.win.term.recording = false;
                self.set_terminal_key(key);
            }
            Err(why) => self.win.term.key_note = Some((why.message(&key), true)),
        }
        self.sync();
    }

    /// The settings page's "Reset": Ctrl+` again.
    pub(crate) fn term_key_reset(&mut self) {
        self.win.term.recording = false;
        self.set_terminal_key(fb_tabs::keymap::DEFAULT_TERMINAL_KEY);
        self.sync();
    }

    fn set_terminal_key(&mut self, key: fb_tabs::keymap::Key) {
        self.win.term.prefs.key = key;
        fb_tabs::keymap::set_terminal_key(key);
        self.win.term.key_note = Some((
            format!(
                "{} opens and hides the terminal.",
                self.win.term.prefs.key_label()
            ),
            false,
        ));
        self.save_term_prefs(|c, e| {
            c.win.term.key_note = Some((format!("Not saved: {e}"), true));
            c.sync();
        });
    }

    /// Ctrl+`: the panel opens (made at the first open, with one tab), or hides.
    pub(crate) fn toggle_terminal(&mut self) {
        if self.win.term.panel.is_some() && self.win.term.dock.open {
            self.hide_terminal();
        } else {
            self.show_terminal();
        }
    }

    /// The panel, its first tab, the helper and the timer, made once: at the first open, or at launch in the
    /// background ([`Ctl::prestart_terminal`]), or hidden by the quick message bar. `body` is the body's size in device
    /// pixels the first tab's grid takes (None: the open sizes it); `start` what the first tab types first.
    fn make_terminal(
        &mut self,
        app: &AppWindow,
        body: Option<(u32, u32)>,
        start: Option<crate::term::StartCmd>,
    ) {
        let win = self.win_id;
        let t0 = Instant::now();
        // The helper first: the first shell gets its environment.
        self.helper.start();
        let mut panel = Panel::for_window(app.window().scale_factor(), self.e2e, self.win_id.0);
        if let Some((w, h)) = body {
            panel.set_body(w, h);
        }
        if let Err(e) = panel.new_tab(start) {
            log::warn!("the terminal: {e}");
        }
        self.win.term.panel = Some(panel);
        log::info!("the terminal panel was made in {:?}", t0.elapsed());
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, TICK, move || {
            with_win(win, Ctl::term_tick);
        });
        self.win.term.timer = Some(timer);
    }

    /// At launch (PR 30; Max, 2026-12-07: "maybe open it in the background immediately on browser launch"): when new
    /// tabs start a tool (Claude, Codex, Antigravity or the person's command), the panel and its first tab are made
    /// hidden, so the tool is up when the panel first opens. The shell only starts nothing (spec 10.1, lever 5). The
    /// panel stays closed: nothing is placed, nothing takes the keys, no window is made.
    pub(crate) fn prestart_terminal(&mut self) {
        if self.win.term.panel.is_some() || self.ending {
            return;
        }
        let Some(start) = self.win.term.prefs.start_cmd() else {
            return;
        };
        if self.start_terminal_hidden(start) {
            self.win.term.prestarted = true;
            self.write_state();
        }
    }

    /// A tab that types `start` first, made with the panel hidden: the panel too when there is none yet (sized as it
    /// would open), else a new tab in front (the panel's tabs all ended). Nothing is placed, nothing takes the keys.
    /// The quick message bar's send with no session (docs/quick-message.md 2.1). False when nothing could start.
    pub(crate) fn start_terminal_hidden(&mut self, start: crate::term::StartCmd) -> bool {
        if self.ending {
            return false;
        }
        if let Some(panel) = self.win.term.panel.as_mut() {
            if let Err(e) = panel.new_tab(Some(start)) {
                log::warn!("the terminal: {e}");
                return false;
            }
            self.set_tick_rate();
            return true;
        }
        let Some(app) = self.win.app.upgrade() else {
            return false;
        };
        let area = dock::Rect::new(0.0, 0.0, app.get_content_w(), app.get_content_h());
        let (lw, lh) = self.win.term.dock.body_when_open(area);
        let scale = app.window().scale_factor().max(0.1);
        let body = (
            (lw * scale).round().max(0.0) as u32,
            (lh * scale).round().max(0.0) as u32,
        );
        log::info!("the terminal starts in the background ({body:?} device px)");
        self.make_terminal(&app, Some(body), Some(start));
        self.set_tick_rate();
        self.win
            .term
            .panel
            .as_ref()
            .is_some_and(|p| !p.tabs.is_empty())
    }

    /// The terminal in sight with the keys, open already or not: a button or a row that goes to it. A page in full
    /// screen covers a docked panel, so that ends (F11's leaves the panel in sight, and stays).
    pub(crate) fn terminal_to_front(&mut self) {
        if matches!(self.win.term.dock.place, Place::Docked(_)) && self.shell.end_full() {
            self.sync();
            self.full_leaves_for_terminal();
        }
        if self.win.term.panel.is_some() && self.win.term.dock.open {
            self.focus_terminal();
        } else {
            self.show_terminal();
        }
    }

    pub(crate) fn show_terminal(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.win.term.panel.is_none() {
            let start = self.win.term.prefs.start_cmd();
            self.make_terminal(&app, None, start);
        } else if self
            .win
            .term
            .panel
            .as_ref()
            .is_some_and(|p| p.tabs.is_empty())
            && let Some(p) = self.win.term.panel.as_mut()
            && let Err(e) = p.new_tab(self.win.term.prefs.start_cmd())
        {
            log::warn!("the terminal: {e}");
        }
        let place = self.win.term.dock.place;
        self.win.term.dock.move_to(place);
        self.place_terminal();
        // The tab row and the loading cover as they are now, before the first frame (a cover that ended while the
        // panel was hidden is not shown for a tick).
        self.term_rows();
        self.focus_terminal();
        self.set_tick_rate();
    }

    /// The timer runs fast while something is due (a settings write, the e2e state, the detached window's styles, a
    /// quick message held until its session is ready) or, with the panel showing, while it moves (output lately, a
    /// tool loading, a search, the sidebar's slide). A quiet open panel is looked at less often, a hidden one
    /// seldom.
    pub(crate) fn set_tick_rate(&self) {
        let Some(timer) = self.win.term.timer.as_ref() else {
            return;
        };
        let open = self.win.term.dock.open;
        let moving = open
            && (self.win.term.busy_until.is_some_and(|t| Instant::now() < t)
                || self.win.slide.running()
                || self
                    .win
                    .term
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.any_loading() || p.find_pending()));
        let fast = moving
            || self.win.term.settings_due.is_some()
            || self.win.term.state_owed
            || self.win.quick.holding()
            || (self.win.term.window.is_some() && !self.win.term.window_styled);
        let want = match (fast, open) {
            (true, _) => TICK,
            (false, true) => QUIET_TICK,
            (false, false) => IDLE_TICK,
        };
        if timer.interval() != want {
            timer.set_interval(want);
        }
    }

    /// The e2e sees the panel's rate (`tick_ms`). Written from the tick only: a state written in the middle of an
    /// event (a dock change, before its boxes are set) would send the runner's clicks to where things were.
    fn report_term_tick(&mut self) {
        let now = self.win.term.timer.as_ref().map(slint::Timer::interval);
        if self.win.term.tick_reported != now {
            self.win.term.tick_reported = now;
            self.write_state();
        }
    }

    fn hide_terminal(&mut self) {
        self.win.term.dock.open = false;
        self.place_terminal();
        // The page takes the keys back.
        self.apply(vec![crate::shell::UiAct::FocusPage]);
    }

    /// The panel's dock buttons: 0 right, 1 bottom, 2 left, 3 detach (or, when detached, dock again).
    pub(crate) fn term_dock(&mut self, which: i32) {
        let place = match which {
            0 => Place::Docked(Side::Right),
            1 => Place::Docked(Side::Bottom),
            2 => Place::Docked(Side::Left),
            _ if self.win.term.dock.place == Place::Detached => {
                Place::Docked(self.win.term.dock.last_side)
            }
            _ => Place::Detached,
        };
        self.win.term.dock.move_to(place);
        self.settings_changed();
        self.place_terminal();
        self.focus_terminal();
    }

    /// The detached window was closed by its own X: the panel docks again, hidden (spec section 11).
    pub(crate) fn term_window_closed(&mut self) {
        self.win.term.dock.detached_closed();
        self.settings_changed();
        self.place_terminal();
    }

    /// Puts the panel where the dock says: the window's boxes, the detached window made or let go.
    pub(crate) fn place_terminal(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let detached = self.win.term.dock.open && self.win.term.dock.place == Place::Detached;
        if detached && self.win.term.window.is_none() {
            // The hidden docked body lets go of the main window's focus: its keys are the browser's again.
            app.invoke_blur_address();
            self.open_term_window();
        } else if !detached && let Some(w) = self.win.term.window.take() {
            self.save_detached_size(&w);
            let _ = w.hide();
        }
        let side = self.win.term.dock.docked_side();
        app.set_term_open(self.win.term.dock.open);
        app.set_term_docked(side.is_some());
        app.set_term_side(match (side, detached) {
            (Some(s), _) => s.index(),
            (None, true) => 3,
            (None, false) => self.win.term.dock.last_side.index(),
        });
        if !self.win.term.dock.open || detached {
            // The docked body's cover is only kept up to date while it shows (review of PR 30): a hidden or detached
            // panel drops it, so its ring's timer stops; the next show sets it again.
            app.set_term_loading("".into());
        }
        self.layout_terminal();
        if let Some(p) = self.win.term.panel.as_ref()
            && let Some(t) = p.active_tab()
        {
            t.mark_dirty();
        }
        self.win.term.painted_detached = None;
        // A hidden panel lets go of the caret now; a moved one takes it to its new window.
        self.sync_caret();
        self.write_state();
    }

    /// Shares the content area between the page and a docked panel (`dock::layout`).
    pub(crate) fn layout_terminal(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        // The body's new size is taken by the next ticks.
        self.win.term.busy_until = Some(Instant::now() + BUSY_FOR);
        self.set_tick_rate();
        let area = dock::Rect::new(0.0, 0.0, app.get_content_w(), app.get_content_h());
        let l = self.win.term.dock.layout(area);
        app.set_page_box_x(l.page.x);
        app.set_page_box_y(l.page.y);
        app.set_page_box_w(l.page.w);
        app.set_page_box_h(l.page.h);
        let p = l.panel.unwrap_or_default();
        app.set_panel_box_x(p.x);
        app.set_panel_box_y(p.y);
        app.set_panel_box_w(p.w);
        app.set_panel_box_h(p.h);
        let s = l.splitter.unwrap_or_default();
        app.set_split_box_x(s.x);
        app.set_split_box_y(s.y);
        app.set_split_box_w(s.w);
        app.set_split_box_h(s.h);
    }

    /// The splitter was pressed at (x, y) in the window.
    pub(crate) fn split_press(&mut self, x: f32, y: f32) {
        if let Some(side) = self.win.term.dock.docked_side()
            && let Some(app) = self.win.app.upgrade()
        {
            let area = dock::Rect::new(0.0, 0.0, app.get_content_w(), app.get_content_h());
            self.win.term.split = Some((x, y, self.win.term.dock.shown_size(side, area)));
        }
    }

    /// The splitter is dragged to (x, y): the panel's size follows, inside its limits.
    pub(crate) fn split_drag(&mut self, x: f32, y: f32) {
        let (Some((x0, y0, start)), Some(side), Some(app)) = (
            self.win.term.split,
            self.win.term.dock.docked_side(),
            self.win.app.upgrade(),
        ) else {
            return;
        };
        let area = dock::Rect::new(0.0, 0.0, app.get_content_w(), app.get_content_h());
        let delta = if side.horizontal() { x - x0 } else { y - y0 };
        let size = dock::dragged_size(side, area, start, delta);
        self.win.term.dock.set_size(side, size);
        self.settings_changed();
        self.layout_terminal();
    }

    fn settings_changed(&mut self) {
        self.win.term.settings_due = Some(Instant::now() + SETTINGS_DELAY);
        self.set_tick_rate();
    }

    /// Writes `settings.json` now (the dock as it stands), keeping any other key the file holds.
    pub(crate) fn save_settings(&mut self) {
        self.win.term.settings_due = None;
        if let Some(w) = self.win.term.window.as_ref() {
            let w = w.clone_strong();
            self.save_detached_size(&w);
        }
        let file = self.win.term.settings_file.clone();
        let dock = self.win.term.dock.to_json();
        settings_writer::later(
            "the dock's settings",
            move || settings_file::update(&file, "terminal", dock),
            |_, _| {},
        );
    }

    fn save_detached_size(&mut self, w: &TermWindow) {
        let s = w.window().size();
        let scale = w.window().scale_factor().max(0.1);
        let (lw, lh) = (s.width as f32 / scale, s.height as f32 / scale);
        if lw >= 200.0 && lh >= 120.0 {
            self.win.term.dock.detached = (lw, lh);
        }
    }

    /// The detached window: made, wired like the docked panel, shown (under the e2e parked off-screen and
    /// unfocusable, like the main window).
    fn open_term_window(&mut self) {
        // Owned by the main window from birth (the attributes hook): no taskbar button, minimised with it.
        crate::set_window_owner(self.win.hwnd);
        let w = match TermWindow::new() {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the terminal window: {e}");
                self.win.term.dock.detached_closed();
                return;
            }
        };
        let (lw, lh) = self.win.term.dock.detached;
        w.window()
            .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(lw, lh)));
        wire_term_window(&w, self.win_id);
        if let Err(e) = w.show() {
            log::warn!("the terminal window could not show: {e}");
            self.win.term.dock.detached_closed();
            return;
        }
        self.win.term.window = Some(w);
        self.win.term.window_styled = false;
        self.style_term_window();
    }

    /// The detached window's styles, once its native window exists (winit makes it a moment after `show`, so the
    /// tick tries again until it is there): under the e2e parked off-screen and unfocusable, else dark.
    fn style_term_window(&mut self) {
        if self.win.term.window_styled {
            return;
        }
        let Some(hwnd) = self
            .win
            .term
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
        else {
            return;
        };
        if self.e2e {
            // Under `--e2e-focus` (a hidden desktop) it takes the keys for real, as the main window does.
            if !self.real_focus {
                fb_win::window_park::make_unfocusable(hwnd);
            }
            fb_win::window_park::park(hwnd);
        } else {
            crate::look::follow_frame(hwnd);
        }
        // The app icon, as the main window has (its title bar and Alt+Tab).
        fb_win::window_icon::set(hwnd);
        self.win.term.window_styled = true;
        self.win.term.state_owed = self.hook.is_some();
    }

    /// The terminal takes the keys (the docked panel's body, or the detached window's).
    pub(crate) fn focus_terminal(&mut self) {
        if !self.win.term.dock.open {
            return;
        }
        if let Some(w) = self.win.term.window.as_ref() {
            if self.real_focus
                && let Some(h) = hwnd_of_window(w.window())
            {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(h as *mut _);
                }
            }
            w.invoke_focus_term();
            return;
        }
        if let Some(app) = self.win.app.upgrade() {
            if self.real_focus {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                        self.win.hwnd as *mut _,
                    );
                }
            }
            app.invoke_focus_term();
        }
    }

    /// The panel's timer: ended shells close their tabs, a changed screen is painted, a due settings write runs, and
    /// the magnifiers' caret follows the cursor.
    pub(crate) fn term_tick(&mut self) {
        self.term_tick_inner();
        // A closed tab's session goes with it, and its cards.
        self.prune_sessions();
        self.sync_agents(false);
        // A quick message held until its session is ready goes now, or gives up (its loading cover was looked at).
        self.quick_hold_tick();
        self.sync_caret();
        self.report_term_tick();
    }

    /// A tab's screen changed (its reader thread, or the window's own marks): painted at once when the last tick
    /// is a frame old or more, else by the fast timer, so a flood of output still paints once a frame at most.
    pub(crate) fn term_wake(&mut self) {
        if self.win.term.timer.is_none() {
            return;
        }
        let now = Instant::now();
        self.win.term.busy_until = Some(now + BUSY_FOR);
        if self
            .win
            .term
            .ticked
            .is_none_or(|t| now.saturating_duration_since(t) >= TICK)
        {
            self.term_tick();
        } else {
            self.set_tick_rate();
        }
    }

    fn term_tick_inner(&mut self) {
        let win = self.win_id;
        let now = Instant::now();
        self.win.term.ticked = Some(now);
        self.style_term_window();
        if self.win.term.settings_due.is_some_and(|t| now >= t) {
            self.save_settings();
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let Some(panel) = self.win.term.panel.as_mut() else {
            return;
        };
        let mut changed = panel.drop_ended();
        // The quick message bar's agents with no hooks: found once up, forgotten once ended.
        if panel.watch_agents(&self.win.picker.prefs.custom, now) {
            changed = true;
            // An open bar shows what runs now: its icon and its restart line (at the next turn of the loop: the panel
            // is borrowed).
            if self.win.qwin.shown {
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    with_win(win, Ctl::sync_picker);
                });
            }
        }
        if changed && panel.tabs.is_empty() {
            // A send dot that waits for that session fades (at the next turn of the loop: the panel is borrowed).
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                with_win(win, Ctl::quick_dot_turn_over);
            });
        }
        // A tab waiting for its tool (PR 30): its cover goes once the tool drew (looked at hidden too, at the slow rate).
        if panel.any_loading() && panel.loading_tick(now) {
            changed = true;
        }
        if panel.tabs.is_empty() && self.win.term.dock.open {
            // The last shell was ended (`exit`): the panel hides; the next open starts a new one.
            self.win.term.dock.open = false;
            self.place_terminal();
            self.apply(vec![crate::shell::UiAct::FocusPage]);
            return;
        }
        let detached = self.win.term.window.is_some();
        let (w, h, scale, focused) = match self.win.term.window.as_ref() {
            Some(win) => (
                win.get_body_w(),
                win.get_body_h(),
                win.window().scale_factor(),
                win.get_term_focused(),
            ),
            None => (
                app.get_term_body_w(),
                app.get_term_body_h(),
                app.window().scale_factor(),
                app.get_term_focused(),
            ),
        };
        let showing = self.win.term.dock.open;
        // Nothing paints a hidden panel, so under the e2e its tab's change (a hidden session's output, the quick
        // message's send) is looked for here: the state the runner reads follows it.
        if !showing && self.hook.is_some() {
            let key = panel.state_key();
            if self.win.term.hidden_key != key {
                self.win.term.hidden_key = key;
                changed = true;
            }
        }
        if showing && panel.find_tick(now) {
            changed = true;
        }
        // While the sidebar slides (PR 11) a docked grid keeps its size: it fits once, at the slide's end (Flare's
        // fit hold), not at every frame.
        let hold = !detached && self.win.slide.running();
        if showing && w > 0 && h > 0 {
            panel.set_scale(scale);
            if !hold {
                panel.set_body(u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
            }
            let force = self.win.term.painted_detached != Some(detached);
            if let Some(img) = panel.frame(focused || self.e2e, force) {
                match self.win.term.window.as_ref() {
                    Some(win) => win.set_frame(img),
                    None => app.set_term_frame(img),
                }
                self.win.term.painted_detached = Some(detached);
                changed = true;
            }
        }
        if showing {
            self.term_rows();
        }
        if changed {
            self.win.term.busy_until = Some(now + BUSY_FOR);
        }
        self.term_state_due(changed, now);
        self.set_tick_rate();
    }

    /// The status line and the find readout, from the panel.
    fn term_rows(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let Some(panel) = self.win.term.panel.as_ref() else {
            return;
        };
        let status = match panel.active_tab() {
            Some(t) => match t.error() {
                Some(e) => e,
                None if t.pid() == 0 => "Starting the shell...".to_string(),
                None => String::new(),
            },
            None => String::new(),
        };
        let readout = panel.find_readout();
        let find_open = panel.find_open;
        let owned = panel.mouse_owned();
        let loading = panel.loading_label();
        match self.win.term.window.as_ref() {
            Some(win) => {
                win.set_mouse_owned(owned);
                win.set_loading(loading.into());
                win.set_status(status.into());
                win.set_find_open(find_open);
                win.set_find_readout(readout.into());
            }
            None => {
                app.set_term_mouse_owned(owned);
                app.set_term_loading(loading.into());
                app.set_term_status(status.into());
                app.set_term_find_open(find_open);
                app.set_term_find_readout(readout.into());
            }
        }
        self.show_offer();
    }

    /// The e2e state, when output changed the screen: at most every [`STATE_GAP`]. A change inside the gap is not
    /// lost: it is written on a later tick.
    fn term_state_due(&mut self, changed: bool, now: Instant) {
        if changed && self.hook.is_some() {
            self.win.term.state_owed = true;
        }
        if self.win.term.state_owed
            && self
                .win
                .term
                .last_state
                .is_none_or(|t| t.elapsed() >= STATE_GAP)
        {
            self.win.term.state_owed = false;
            self.win.term.last_state = Some(now);
            self.write_state();
        }
    }

    /// A key on the panel's body. True when the panel took it.
    pub(crate) fn term_key(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let win = self.win_id;
        // The terminal's key (Ctrl+` unless the settings page set another) hides the panel from inside it too.
        if is_terminal_key(text, ctrl, shift, alt) {
            self.toggle_terminal();
            return true;
        }
        // Ctrl+, opens the settings page from the terminal too (PR 24): the helper's refusal while actions are off
        // names it, and the person reads that in the terminal.
        if ctrl
            && !shift
            && !alt
            && fb_tabs::keymap::vk_of_slint(text) == Some(fb_tabs::keymap::vk::OEM_COMMA)
        {
            let acts = self.shell.toggle_settings();
            self.apply(acts);
            return true;
        }
        // The rooms' keys and Ctrl+Shift+A, from the detached window: the main window's own key handler does not see those. The room's
        // page gets the keys, as from the docked panel.
        if let Some(vk) = fb_tabs::keymap::vk_of_slint(text) {
            use fb_tabs::keymap::{Chord, Key, chord_of};
            let chord = chord_of(&Key::new(vk, ctrl, shift, alt));
            if matches!(
                chord,
                Some(Chord::NextRoom | Chord::PrevRoom | Chord::AgentJump)
            ) {
                self.slint_key(vk, (ctrl, shift, alt), false);
                return true;
            }
        }
        let Some(panel) = self.win.term.panel.as_mut() else {
            return false;
        };
        let was_find = panel.find_open;
        let taken = panel.key(text, ctrl, shift, alt);
        let front = panel.active_tab().map(|t| t.id);
        if taken {
            // A key opens the caret hold's window: its echo holds the caret on the line being typed.
            self.win
                .term
                .caret
                .follower
                .on_key(crate::term_caret::now_ms());
            if let Some(tab) = front.filter(|_| !ctrl && !shift && !alt) {
                if text == "\u{1b}" {
                    // Escape closes the AI's menu or stops its turn (no stop hook comes then): the quick bar sends
                    // again, and a send after it is not "Queued" (at the next turn of the loop: the panel is borrowed).
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        crate::with_win(win, move |c| c.quick_escaped(tab));
                    });
                } else if self.win.quick.session(tab).typed(text) {
                    // What may be the answer to a permission prompt: the list and the card take it as answered.
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        crate::with_win(win, move |c| {
                            c.drop_blocking(tab);
                            c.agents_changed();
                        });
                    });
                }
            }
        }
        if panel.find_open && !was_find {
            match self.win.term.window.as_ref() {
                Some(w) => {
                    w.set_find_open(true);
                    w.invoke_focus_find();
                }
                None => {
                    if let Some(app) = self.win.app.upgrade() {
                        app.set_term_find_open(true);
                        app.invoke_focus_term_find();
                    }
                }
            }
        }
        taken
    }

    /// A pointer event on the panel's body: `kind` 0 down, 1 move, 2 up, 3 a cancel (the press ended with no
    /// release: Slint lost the pointer during a grab); `button` 0 left, 1 middle, 2 right, -1 none; (x, y) device
    /// pixels from the body's corner; `mods` 1 Shift, 2 Alt, 4 Ctrl, and 8 on a move when the body's TouchArea has
    /// no left press (its `pressed` is false).
    pub(crate) fn term_pointer(&mut self, kind: i32, button: i32, x: f32, y: f32, mods: i32) {
        let kind = match kind {
            0 => PointerKind::Down,
            1 => PointerKind::Move,
            2 => PointerKind::Up,
            _ => PointerKind::Cancel,
        };
        // A move with the left button held for the panel, while Slint says it is up: its release went elsewhere
        // (another button's release ended the grab, then the left one came up outside the body). The press ends.
        if kind == PointerKind::Move
            && mods & 8 != 0
            && let Some(panel) = self.win.term.panel.as_mut()
            && panel.mouse_holds(MouseButton::Left)
        {
            panel.pointer(
                PointerKind::Cancel,
                None,
                f64::from(x),
                f64::from(y),
                MouseMods::default(),
            );
        }
        let button = match button {
            0 => Some(MouseButton::Left),
            1 => Some(MouseButton::Middle),
            2 => Some(MouseButton::Right),
            _ => None,
        };
        let mods = MouseMods {
            shift: mods & 1 != 0,
            alt: mods & 2 != 0,
            ctrl: mods & 4 != 0,
        };
        if kind == PointerKind::Down {
            // A click on the body takes the keys from the page too: Slint's focus alone leaves Win32's focus in the
            // page's WebView2 child.
            self.focus_terminal();
        }
        let Some(panel) = self.win.term.panel.as_mut() else {
            return;
        };
        // A Ctrl+click on a web address opens it as a browser tab.
        if let Some(url) = panel.pointer(kind, button, f64::from(x), f64::from(y), mods) {
            let acts = self.shell.open_handed(&url);
            self.apply(acts);
        }
    }

    /// The wheel on the panel's body: `dy` logical pixels (up positive) at (x, y) device pixels, `mods` as above.
    pub(crate) fn term_wheel(&mut self, dy: f32, x: f32, y: f32, mods: i32) {
        if let Some(panel) = self.win.term.panel.as_mut() {
            panel.wheel(dy, f64::from(x), f64::from(y), mods & 1 != 0);
        }
    }

    pub(crate) fn term_new_tab(&mut self) {
        let start = self.win.term.prefs.start_cmd();
        if let Some(panel) = self.win.term.panel.as_mut()
            && let Err(e) = panel.new_tab(start)
        {
            log::warn!("the terminal: {e}");
        }
    }

    pub(crate) fn term_close_tab(&mut self, index: usize) {
        if let Some(panel) = self.win.term.panel.as_mut() {
            panel.close_tab(index);
        }
    }

    pub(crate) fn term_pick_tab(&mut self, index: usize) {
        if let Some(panel) = self.win.term.panel.as_mut() {
            panel.pick(index);
        }
        self.focus_terminal();
    }

    pub(crate) fn term_find(&mut self, text: &str, step: Option<bool>) {
        if let Some(panel) = self.win.term.panel.as_mut() {
            panel.find_open = true;
            panel.find(text, step);
        }
    }

    pub(crate) fn term_find_close(&mut self) {
        if let Some(panel) = self.win.term.panel.as_mut() {
            panel.find_close();
        }
    }

    /// The quit: every shell ends (within a limit), the detached window goes, the dock is written.
    pub(crate) fn close_window_terminal(&mut self) {
        // The quick message bar's custom agent, if its last edit waits to be written.
        self.flush_custom_agent();
        self.flush_prompts();
        if self.win.term.custom_unsaved {
            self.save_term_prefs(|_, _| {});
        }
        if self.win.term.settings_due.is_some() || self.win.term.window.is_some() {
            self.save_settings();
        }
        self.win.term.timer = None;
        if let Some(mut p) = self.win.term.panel.take() {
            let t = Instant::now();
            let ended = p.close_within(TERM_CLOSE_WITHIN);
            log::info!(
                "quit: the terminal's shells {} in {:?}",
                if ended { "ended" } else { "not ended (left)" },
                t.elapsed()
            );
        }
        if let Some(w) = self.win.term.window.take() {
            let _ = w.hide();
        }
        // The caret goes (not synced: with the detached window gone a sync would make one in the main window).
        let c = &mut self.win.term.caret;
        if let Some(old) = c.hwnd.take() {
            fb_win::system_caret::apply(old, &c.plan.focus(false));
        }
        c.cell = None;
        c.rect = None;
    }

    /// The selected window's terminal and the browsing helper (the quit).
    pub(crate) fn close_terminal(&mut self) {
        self.close_window_terminal();
        self.helper.stop();
    }

    /// The hidden system caret at the cursor's cell, in the window that shows the panel, while the terminal has the
    /// keys there (Slint's focus on the body, and Windows' focus on that window: never while the page, the address
    /// bar or the find row has them). Destroyed otherwise. A plain e2e run's window is never focused (it is parked
    /// and unfocusable), so there Slint's focus alone counts, and Windows still keeps and reports the caret.
    ///
    /// Windows can take the caret away with no call of ours (seen at start-up in a plain e2e run: the caret made,
    /// then gone a few ticks later, so the next `SetCaretPos` failed with error 5, access denied, as there was no
    /// caret to move). So a failed call is not taken as done: the plan forgets the caret and it is made again after
    /// [`CARET_RETRY`], and every [`CARET_CHECK_TICKS`] ticks the caret Windows has is compared with the plan.
    pub(crate) fn sync_caret(&mut self) {
        let want = self.caret_want();
        // The e2e state is written again when the caret moved or went (a focus change prints nothing).
        if self.hook.is_some()
            && want.map(|w| (w.0, w.1)) != self.win.term.caret.hwnd.zip(self.win.term.caret.last)
        {
            self.win.term.state_owed = true;
        }
        self.win.term.caret.last = want.map(|w| w.1);
        let c = &mut self.win.term.caret;
        if let Some(old) = c.hwnd
            && want.map(|w| w.0) != Some(old)
        {
            fb_win::system_caret::apply(old, &c.plan.focus(false));
            c.hwnd = None;
        }
        let Some((hwnd, (x, y, h))) = want else {
            c.cell = None;
            c.rect = None;
            return;
        };
        c.hwnd = Some(hwnd);
        let now = Instant::now();
        if c.retry_at.is_some_and(|t| now < t) {
            return;
        }
        // Windows can take the caret away with no call of ours failing (a focus change in the input queue the page's
        // WebView2 shares): checked every few ticks, and made again when it is gone.
        c.ticks = c.ticks.wrapping_add(1);
        if c.plan.made()
            && c.ticks.is_multiple_of(CARET_CHECK_TICKS)
            && fb_win::system_caret::read_own().map(|o| o.0) != Some(hwnd)
        {
            c.lost += 1;
            c.plan.failed();
        }
        let mut ops = c.plan.focus(true);
        ops.extend(c.plan.place(x, y, h));
        if ops.is_empty() {
            return;
        }
        match fb_win::system_caret::apply(hwnd, &ops) {
            None => {
                c.error = 0;
                c.retry_at = None;
            }
            Some(f) => {
                // Not done: the plan forgets the caret, and the next try (after a pause) makes it again.
                c.plan.failed();
                c.retry_at = Some(now + CARET_RETRY);
                c.fails += 1;
                let what = (std::mem::discriminant(&f.op), f.code);
                if c.logged != Some(what) {
                    c.logged = Some(what);
                    let (owner, me) = fb_win::system_caret::threads_of(hwnd);
                    log::warn!(
                        "the terminal's caret: {:?} failed ({}); window thread {owner}, this thread {me}, keys here {}",
                        f.op,
                        f.code,
                        fb_win::system_caret::has_focus(hwnd)
                    );
                }
                c.error = f.code;
                c.fail = Some(f);
            }
        }
    }

    /// Where the caret goes now: the window and the cell's place in its client area. The hold reads the tab's
    /// cursor stops every tick, shown or not.
    fn caret_want(&mut self) -> Option<(isize, (i32, i32, i32))> {
        use crate::term_caret::{body_origin, caret_rect, hold_stops, now_ms, view_row};
        let term = &mut self.win.term;
        let panel = term.panel.as_ref()?;
        let tab = panel.active_tab()?;
        let stops = tab.take_cursor_stops();
        let (cursor, offset, alt, cols, rows) = {
            let e = tab.emu();
            let (line, col) = e.cursor();
            (
                fb_term::caret_hold::CaretPos {
                    line: i64::from(line),
                    x: i64::try_from(col).unwrap_or(0),
                },
                e.display_offset(),
                e.mode().alt_screen,
                e.cols(),
                e.view_rows(),
            )
        };
        let c = &mut term.caret;
        if c.tab != Some(tab.id) {
            c.follower = crate::term_caret::CaretFollower::new();
            c.tab = Some(tab.id);
        }
        let resized = std::mem::replace(&mut c.dims, (cols, rows)) != (cols, rows);
        c.follower.on_stops(&hold_stops(&stops));
        let held = c
            .follower
            .on_frame(cursor, resized || offset > 0 || alt, now_ms());
        if !term.dock.open || tab.ended() {
            return None;
        }
        let (hwnd, focused, (bx, by), scale) = match term.window.as_ref() {
            Some(w) => (
                hwnd_of_window(w.window())?,
                w.get_term_focused(),
                (w.get_body_x(), w.get_body_y()),
                w.window().scale_factor(),
            ),
            None => {
                let app = self.win.app.upgrade()?;
                (
                    self.win.hwnd,
                    app.get_term_focused(),
                    (app.get_term_body_x(), app.get_term_body_y()),
                    app.window().scale_factor(),
                )
            }
        };
        // Windows' focus counts only where the window takes the keys for real (a normal run, or `--e2e-focus` on a
        // hidden desktop): a plain e2e run's parked window never has it.
        if !focused || (self.real_focus && !fb_win::system_caret::has_focus(hwnd)) {
            return None;
        }
        let row = view_row(held.line, offset, rows);
        let col = usize::try_from(held.x.max(0))
            .unwrap_or(0)
            .min(cols.saturating_sub(1));
        let rect = caret_rect(row, col, &panel.view.metrics(), body_origin(bx, by, scale));
        c.cell = Some((row, col));
        c.rect = Some(rect);
        Some((hwnd, rect))
    }

    /// The e2e's view of the caret: the window it is in, the cell and its place, and the cursor as the emulator
    /// has it (view row, column, shown).
    fn caret_json(&self) -> serde_json::Value {
        let c = &self.win.term.caret;
        let cursor = self
            .win
            .term
            .panel
            .as_ref()
            .and_then(Panel::active_tab)
            .map(|t| {
                let e = t.emu();
                let (line, col) = e.cursor();
                let row =
                    crate::term_caret::view_row(i64::from(line), e.display_offset(), e.view_rows());
                serde_json::json!([row, col, e.mode().cursor_visible])
            });
        serde_json::json!({
            "hwnd": c.hwnd,
            "made": c.plan.made(),
            "cell": c.cell.map(|(r, col)| [r, col]),
            "rect": c.rect.map(|(x, y, h)| [x, y, h]),
            "cursor": cursor,
            "error": c.error,
            "fail": c.fail.map(|f| serde_json::json!({"op": format!("{:?}", f.op), "code": f.code})),
            "fails": c.fails,
            "lost": c.lost,

            // What Windows has for this thread's caret (its window and rectangle), read in the app.
            "system": fb_win::system_caret::read_own().map(|(h, r)| serde_json::json!({"hwnd": h, "rect": r})),
        })
    }

    /// The window that shows the panel now (the detached one, else the main one), and the close button's centre in
    /// its logical pixels.
    fn close_button_at(&self) -> Option<(PanelWindow, slint::LogicalPosition)> {
        if let Some(w) = self.win.term.window.as_ref() {
            let p = slint::LogicalPosition::new(
                w.get_close_x() + w.get_close_w() / 2.0,
                w.get_close_y() + w.get_close_h() / 2.0,
            );
            return Some((PanelWindow::Detached(w.as_weak()), p));
        }
        let app = self.win.app.upgrade()?;
        let p = slint::LogicalPosition::new(
            app.get_term_close_x() + app.get_term_close_w() / 2.0,
            app.get_term_close_y() + app.get_term_close_h() / 2.0,
        );
        Some((PanelWindow::Main(app.as_weak()), p))
    }

    /// The window that shows the panel now and the body's corner in its logical pixels.
    fn body_at(&self) -> Option<(PanelWindow, slint::LogicalPosition)> {
        if let Some(w) = self.win.term.window.as_ref() {
            let p = slint::LogicalPosition::new(w.get_body_x(), w.get_body_y());
            return Some((PanelWindow::Detached(w.as_weak()), p));
        }
        let app = self.win.app.upgrade()?;
        let p = slint::LogicalPosition::new(app.get_term_body_x(), app.get_term_body_y());
        Some((PanelWindow::Main(app.as_weak()), p))
    }

    /// The e2e: pointer events on the panel's body through the window, as the person's pointer, so the body's
    /// TouchArea and its kind, button and modifier wiring run (`term.slint`). (x, y) are device pixels from the
    /// body's corner.
    pub(crate) fn term_body_events(&mut self, events: Vec<crate::e2e::BodyEv>) {
        let id = self.win_id;
        use crate::e2e::BodyEv;
        let Some((win, origin)) = self.body_at() else {
            return;
        };
        // The events call back into the controller: they go after this command, on the event loop.
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::{PointerEventButton, WindowEvent};
            win.with(|w| {
                let scale = w.scale_factor();
                let at = |x: i32, y: i32| {
                    slint::LogicalPosition::new(
                        origin.x + x as f32 / scale,
                        origin.y + y as f32 / scale,
                    )
                };
                let button = |b: i32| match b {
                    1 => PointerEventButton::Middle,
                    2 => PointerEventButton::Right,
                    _ => PointerEventButton::Left,
                };
                for e in &events {
                    let ev = match *e {
                        BodyEv::Move { x, y } => WindowEvent::PointerMoved { position: at(x, y) },
                        BodyEv::Press { x, y, button: b } => WindowEvent::PointerPressed {
                            position: at(x, y),
                            button: button(b),
                        },
                        BodyEv::Release { x, y, button: b } => WindowEvent::PointerReleased {
                            position: at(x, y),
                            button: button(b),
                        },
                        BodyEv::Wheel { x, y, dy } => WindowEvent::PointerScrolled {
                            position: at(x, y),
                            delta_x: 0.0,
                            delta_y: dy as f32,
                        },
                        BodyEv::Exit => WindowEvent::PointerExited,
                    };
                    w.dispatch_event(ev);
                }
                w.request_redraw();
            });
            // The state shows the reports (nothing else writes it after events that came from no command).
            with_win(id, |c| c.write_state());
        });
    }

    /// The e2e: a real click on the panel's close button, through the window as the person's pointer. The pointer
    /// leaves the window after it unless it `stay`s.
    pub(crate) fn term_close_click(&mut self, stay: bool) {
        let Some((win, position)) = self.close_button_at() else {
            return;
        };
        let button = slint::platform::PointerEventButton::Left;
        // The events run the button's own `clicked`, which calls back into the controller: they go after this
        // command, on the event loop.
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::WindowEvent;
            win.with(|w| {
                w.dispatch_event(WindowEvent::PointerMoved { position });
                w.dispatch_event(WindowEvent::PointerPressed { position, button });
                w.dispatch_event(WindowEvent::PointerReleased { position, button });
                if !stay {
                    w.dispatch_event(WindowEvent::PointerExited);
                }
                w.request_redraw();
            });
        });
    }

    /// The e2e: the pointer comes onto the close button (`on`), so its tooltip shows, or leaves the window.
    pub(crate) fn term_close_hover(&mut self, on: bool) {
        let id = self.win_id;
        let Some((win, position)) = self.close_button_at() else {
            return;
        };
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::WindowEvent;
            win.with(|w| {
                w.dispatch_event(WindowEvent::PointerExited);
                if on {
                    w.dispatch_event(WindowEvent::PointerMoved { position });
                }
                w.request_redraw();
            });
            // The state shows the hover (the detached window's bubble changes nothing else that writes it).
            with_win(id, |c| c.write_state());
        });
    }

    /// The close button's box and the header's right end (logical pixels) in the window that shows the panel, and
    /// its tooltip there (the detached window's own bubble, or the main window's).
    fn close_json(&self, app: &AppWindow) -> serde_json::Value {
        match self.win.term.window.as_ref() {
            Some(w) => serde_json::json!({
                "box": [w.get_close_x(), w.get_close_y(), w.get_close_w(), w.get_close_h()],
                "header_right": w.get_header_right(),
                "tip": w.get_tip_text().to_string(),
            }),
            None => serde_json::json!({
                "box": [
                    app.get_term_close_x(),
                    app.get_term_close_y(),
                    app.get_term_close_w(),
                    app.get_term_close_h()
                ],
                "header_right": app.get_term_header_right(),
                "tip": self.tip_text_shown(app).unwrap_or_default(),
            }),
        }
    }

    /// The e2e's view of the terminal: the dock, the panel's box, the detached window's park check, the tabs.
    pub(crate) fn term_json(&self, app: &AppWindow) -> serde_json::Value {
        let window = self.win.term.window.as_ref().map(|w| {
            let hwnd = hwnd_of_window(w.window()).unwrap_or(0);
            let r = fb_win::window_park::report(hwnd);
            // SAFETY: GetWindow takes a plain handle and only reads; a stale handle gives null.
            let owner = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindow(
                    hwnd as *mut _,
                    windows_sys::Win32::UI::WindowsAndMessaging::GW_OWNER,
                )
            } as isize;
            serde_json::json!({
                "hwnd": hwnd,
                // The window that owns it: the main window's HWND (spec section 11).
                "owner": owner,
                "rect": [r.rect.0, r.rect.1, r.rect.2, r.rect.3],
                "problems": r.problems(),
                "body": [w.get_body_w(), w.get_body_h()],
                "focused": w.get_term_focused(),
                "styled": self.win.term.window_styled,
                // The dock button and its list (PR 28), logical pixels of this window; the list is 0 wide while closed.
                "dock": [w.get_dock_x(), w.get_dock_y(), w.get_dock_w(), w.get_dock_h()],
                "menu": [w.get_menu_x(), w.get_menu_y(), w.get_menu_w(), w.get_menu_h()],
                "menu_across": w.get_menu_across(),
                "menu_item": [w.get_menu_item_w(), w.get_menu_item_h()],
            })
        });
        serde_json::json!({
            "made": self.win.term.panel.is_some(),
            // Made at launch in the background (PR 30), and the loading cover's text as the window shows it.
            "prestarted": self.win.term.prestarted,
            "cover": match self.win.term.window.as_ref() {
                Some(w) => w.get_loading().to_string(),
                None => app.get_term_loading().to_string(),
            },
            "helper": self.helper.json(),
            "open": self.win.term.dock.open,
            "place": self.win.term.dock.place.word(),
            "docked": app.get_term_docked(),
            "panel_rect": [app.get_panel_x(), app.get_panel_y(), app.get_panel_w(), app.get_panel_h()],
            "focused": app.get_term_focused(),
            "sizes": {
                "right": self.win.term.dock.right,
                "bottom": self.win.term.dock.bottom,
                "left": self.win.term.dock.left,
            },
            "window": window,
            "close": self.close_json(app),
            // The panel timer's period in ms (16 while it shows, 500 while hidden and idle), none before the first open.
            "tick_ms": self.win.term.timer.as_ref().map(|t| t.interval().as_millis()),
            // Which ConPTY this process has loaded (none before the first open).
            "conpty": fb_term::conpty::loaded_module_path().map(|p| p.to_string_lossy().into_owned()),
            "panel": self.win.term.panel.as_ref().map(Panel::state_json),
            // The hidden system caret magnifiers follow (PR 27).
            "caret": self.caret_json(),
        })
    }
}

/// The window the panel shows in, held weakly (the e2e's pointer events go to it a moment later).
enum PanelWindow {
    Main(slint::Weak<AppWindow>),
    Detached(slint::Weak<TermWindow>),
}

impl PanelWindow {
    fn with(&self, f: impl FnOnce(&slint::Window)) {
        match self {
            Self::Main(w) => {
                if let Some(a) = w.upgrade() {
                    f(a.window());
                }
            }
            Self::Detached(w) => {
                if let Some(t) = w.upgrade() {
                    f(t.window());
                }
            }
        }
    }
}

/// The docked panel's callbacks.
pub fn wire_term(app: &AppWindow, win: WinId) {
    crate::local_glue::wire(app, win);
    app.on_content_moved(move || with_win(win, Ctl::layout_terminal));
    app.on_terminal_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            c.toggle_terminal();
        })
    });
    app.on_split_press(move |x, y| with_win(win, move |c| c.split_press(x, y)));
    app.on_split_drag(move |x, y| with_win(win, move |c| c.split_drag(x, y)));
    app.on_term_key(move |text, ctrl, shift, alt| term_key(text.as_str(), ctrl, shift, alt, win));
    app.on_term_dock(move |i| with_win(win, move |c| c.term_dock(i)));
    app.on_term_menu_shown(move |_| with_win(win, |c| c.write_state()));
    app.on_term_hide(move || with_win(win, Ctl::toggle_terminal));
    app.on_term_pointer(move |k, b, x, y, m| with_win(win, move |c| c.term_pointer(k, b, x, y, m)));
    app.on_term_wheel(move |d, x, y, m| with_win(win, move |c| c.term_wheel(d, x, y, m)));
    app.on_term_body_resized(|| {});
    app.on_term_find_edited(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.term_find(&t, None))
    });
    app.on_term_find_step({
        let weak = app.as_weak();
        move |fwd| {
            let q = weak
                .upgrade()
                .map(|a| a.get_term_find_query().to_string())
                .unwrap_or_default();
            with_win(win, move |c| c.term_find(&q, Some(fwd)))
        }
    });
    app.on_term_find_close(move || with_win(win, Ctl::term_find_close));
}

/// A key on a panel: answered at once (Slint asks whether it was taken), so the controller is borrowed here.
/// While it is busy (an e2e command dispatching keys through the window) the key waits in [`PENDING`] behind it,
/// in order, and counts as taken: every key on the terminal's body is the terminal's.
fn term_key(text: &str, ctrl: bool, shift: bool, alt: bool, win: WinId) -> bool {
    // The terminal's key; Ctrl+` by its physical key (read now, while it is down): on a layout whose key left of 1
    // types another character it still hides the panel, as it opens it from the page.
    if is_terminal_key(text, ctrl, shift, alt) {
        with_win(win, Ctl::toggle_terminal);
        return true;
    }
    let ctl = crate::CTL.with(|c| c.borrow().clone());
    let Some(ctl) = ctl else { return false };
    match ctl.try_borrow_mut() {
        Ok(mut c) => {
            if !c.select(win) {
                return false;
            }
            c.drain_keys();
            c.term_key(text, ctrl, shift, alt)
        }
        Err(_) => {
            let first = PENDING.with(|q| {
                let mut q = q.borrow_mut();
                // The first of its window's: that one asks for the drain.
                let first = !q.iter().any(|k| k.0 == win);
                q.push_back((win, text.to_string(), ctrl, shift, alt));
                first
            });
            if first {
                with_win(win, Ctl::drain_keys);
            }
            true
        }
    }
}

/// Whether a key Slint reports on a panel is the terminal's key as it is set now (PR 28).
fn is_terminal_key(text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    crate::slint_vk(text, ctrl).is_some_and(|vk| {
        fb_tabs::keymap::Key::new(vk, ctrl, shift, alt) == fb_tabs::keymap::terminal_key()
    })
}

/// A pending key: its window, text and Ctrl, Shift, Alt.
type PendingKey = (WinId, String, bool, bool, bool);

thread_local! {
    /// Keys that came while the controller was busy, in the order they came.
    static PENDING: std::cell::RefCell<std::collections::VecDeque<PendingKey>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

impl Ctl {
    /// The keys that waited, in order.
    fn drain_keys(&mut self) {
        let win = self.win_id;
        while let Some((_, text, ctrl, shift, alt)) = PENDING.with(|q| {
            let mut q = q.borrow_mut();
            let at = q.iter().position(|k| k.0 == win)?;
            q.remove(at)
        }) {
            self.term_key(&text, ctrl, shift, alt);
        }
    }
}

/// The detached window's callbacks: the same as the docked panel's, and its own close.
fn wire_term_window(w: &TermWindow, win: WinId) {
    w.on_key(move |text, ctrl, shift, alt| term_key(text.as_str(), ctrl, shift, alt, win));
    w.on_dock(move |i| with_win(win, move |c| c.term_dock(i)));
    w.on_menu_shown(move |_| with_win(win, |c| c.write_state()));
    w.on_hide_panel(move || with_win(win, Ctl::toggle_terminal));
    w.on_offer_answer(move |open| with_win(win, move |c| c.term_offer(open)));
    w.on_pointer(move |k, b, x, y, m| with_win(win, move |c| c.term_pointer(k, b, x, y, m)));
    w.on_wheel(move |d, x, y, m| with_win(win, move |c| c.term_wheel(d, x, y, m)));
    w.on_body_resized(|| {});
    w.on_find_edited(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.term_find(&t, None))
    });
    w.on_find_step({
        let weak = w.as_weak();
        move |fwd| {
            let q = weak
                .upgrade()
                .map(|w| w.get_find_query().to_string())
                .unwrap_or_default();
            with_win(win, move |c| c.term_find(&q, Some(fwd)))
        }
    });
    w.on_find_close(move || with_win(win, Ctl::term_find_close));
    w.window().on_close_requested(move || {
        with_win(win, Ctl::term_window_closed);
        slint::CloseRequestResponse::HideWindow
    });
}
