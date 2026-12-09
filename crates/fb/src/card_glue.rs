//! The corner card's window (docs/quick-message.md 2.4): the cards `quick_glue` asks for (a reply's gist, Read all,
//! a question, a notice) in an owned window of their own at the page area's bottom right, 16 px in, over the live
//! page. `card.slint` draws it; `card_body.rs` splits a reply's markdown.
//!
//! - The window is made the way the detached terminal's is (owned by the main window, so it has no taskbar button and
//!   is minimised with it), borderless and opaque with the system's round corners: the software renderer presents
//!   through GDI with no alpha, so a see-through window would lose its anti-aliased corners.
//! - A gist shows without taking the keys (`WS_EX_NOACTIVATE`; it is shown and hidden by its HWND, because winit
//!   activates a window it shows a second time), so a page's form keeps its caret. It has no close button (Max,
//!   2026-12-09): a click anywhere on it that is not one of its buttons closes it, so does a click on the page (the
//!   left button's state is looked at on the tick: a click into the page's view never reaches the window), and a reply
//!   goes by itself after the settings page's time (15 s by default, `quick_prefs::card_close_secs`; Off: only a
//!   click). The time stops while the pointer is over the card and starts again from the top when it leaves. A
//!   question, a refused send and "Claude needs you" never go by time (`CardModel::waits`): they wait for their
//!   answer, and a click on them closes them like a reply's. A reply with a button (no message: "Open terminal") is
//!   still a reply and goes by time.
//! - Read all turns it into the full card: it takes the keys, grows up to 70 % of the page height, and closes when it
//!   loses them (a click outside it) or by Escape. It is not on the time.
//! - It comes in with a short motion (it rises 10 px and fades in over 180 ms, ease-out) and fades out over 120 ms
//!   before its window hides; none when Windows' animation effects are off. The fade is the window's own alpha: the
//!   window is layered (`WS_EX_LAYERED`) once, when it is styled and still hidden, and stays so for its whole life (alpha
//!   255 when still). Each change of that style drops the window's pixels until the next frame, so turning it on and
//!   off around each motion could flash a blank frame.
//! - Its window is made once, out of sight, a second after the start, so the first card shows at once.
//! - It is placed again on every move and size of the main window and on the 50 ms tick, and kept above the glow's
//!   click-through windows. Under `--e2e` it is parked and unfocusable like every window: the box it would take is in
//!   the state instead.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{RDW_FRAME, RDW_INVALIDATE, RedrawWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, HWND_TOP, IsWindowVisible, LWA_ALPHA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};

use crate::card_body::{self, Block};
use crate::quick_glue::{CardKind, CardModel, Mood, Sent};
use crate::quick_send;
use crate::term_glue::hwnd_of_window;
use crate::{CardBlock, CardOption, CardRow, CardWindow, Ctl, with_ctl};

/// How far in from the page area's right and bottom edges the card sits (logical px).
const INSET: f32 = 16.0;
/// The card's width: a gist or notice, the full reply, a question (logical px; less on a narrow page).
const GIST_W: f32 = 340.0;
const FULL_W: f32 = 420.0;
const QUESTION_W: f32 = 380.0;
/// The full card's tallest, as a share of the page area's height.
const FULL_SHARE: f32 = 0.7;
/// The narrowest page area the card shows over (logical px).
const MIN_PAGE_W: f32 = 120.0;
/// The card's motion in and out, and how far it rises as it comes (logical px).
const OPEN_FOR: Duration = Duration::from_millis(180);
const CLOSE_FOR: Duration = Duration::from_millis(120);
const RISE: f32 = 10.0;
/// How long after the start the card's window is made, out of sight.
const MAKE_AFTER: Duration = Duration::from_secs(1);

/// The next window made is the card's (read by the window attributes hook, once).
static CARD_NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the card's: it is born shown without activation and with no taskbar button.
pub(crate) fn take_card_next() -> bool {
    CARD_NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// How the card shows a reply: its gist, or the whole of it (Read all).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Gist,
    Full,
}

/// The card window's part of the controller.
pub struct CardUi {
    window: Option<CardWindow>,
    /// Its HWND, once winit made it and it was styled (the quick bar keeps above it).
    pub(crate) hwnd: Option<isize>,
    /// It shows (its HWND is visible, or it will be once made).
    shown: bool,
    mode: Mode,
    /// The count of the card on show (`QuickUi::cards`): a new one starts over as a gist.
    showing: u64,
    /// Since when the pointer has not been over the gist.
    idle_since: Instant,
    /// The left button was down at the last look (a click on the page is its press).
    button_down: bool,
    /// The card took the keys (full mode, or the question's Other field): losing them closes the full card.
    had_keys: bool,
    /// The question's option typed, and the Other field is open.
    picked: Option<usize>,
    other_open: bool,
    /// The Other text and its Enter, after its pick.
    key_timer: slint::Timer,
    /// The box it takes on the screen (device px: x, y, w, h); under the e2e the box it would take.
    placed: Option<(i32, i32, i32, i32)>,
    /// Its logical size as last set.
    size: (f32, f32),
    /// Where its window was put last (device px), with its rise in the motion.
    at: Option<(i32, i32)>,
    /// How long the last card took to show (`quick_stamps`).
    pub stamps: crate::quick_stamps::Stamps,
    /// The motion under way, its step timer, and the window's alpha (applied once its HWND is styled).
    motion: CardMotion,
    motion_timer: slint::Timer,
    alpha: u8,
    /// Bumped to draw the whole window again (after its layered style came, Windows has none of its pixels).
    repaint: i32,
    /// When the controller was made: the window is made out of sight [`MAKE_AFTER`] later.
    born: Instant,
    made_early: bool,
    /// The settings page's time for a reply (whole seconds, 0: until clicked), `settings.json`, a failed save.
    settings_file: PathBuf,
    pub close_s: u64,
    close_note: Option<String>,
}

/// The card's motion: none, coming in since, going out since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardMotion {
    Still,
    Opening(Instant),
    Closing(Instant),
}

impl CardUi {
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        Self {
            window: None,
            hwnd: None,
            shown: false,
            mode: Mode::Gist,
            showing: 0,
            idle_since: Instant::now(),
            button_down: false,
            had_keys: false,
            picked: None,
            other_open: false,
            key_timer: slint::Timer::default(),
            placed: None,
            size: (0.0, 0.0),
            at: None,
            stamps: crate::quick_stamps::Stamps::new("quick card"),
            motion: CardMotion::Still,
            motion_timer: slint::Timer::default(),
            alpha: 0,
            repaint: 0,
            born: Instant::now(),
            made_early: false,
            close_s: crate::quick_prefs::read_card_close(&settings_file),
            settings_file,
            close_note: None,
        }
    }
}

/// The card's alpha (0 to 255) and how far below its place it still is (logical px), `t` into its motion in:
/// ease-out (cubic), so it moves most at its start and settles softly.
fn open_at(t: Duration) -> (u8, f32) {
    let p = (t.as_secs_f32() / OPEN_FOR.as_secs_f32()).clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - p).powi(3);
    ((e * 255.0).round() as u8, RISE * (1.0 - e))
}

/// The card's alpha `t` into its fade out (ease-in, so it leaves at once and is gone softly).
fn close_at(t: Duration) -> u8 {
    let p = (t.as_secs_f32() / CLOSE_FOR.as_secs_f32()).clamp(0.0, 1.0);
    ((1.0 - p * p) * 255.0).round() as u8
}

/// How far into its motion in a card is that shows at `alpha` (a card shown again while it fades out goes on from
/// where it is).
fn open_from(alpha: u8) -> Duration {
    let e = f32::from(alpha) / 255.0;
    let p = 1.0 - (1.0 - e).cbrt();
    OPEN_FOR.mul_f32(p.clamp(0.0, 1.0))
}

/// How far into its fade out a card is that shows at `alpha` (a card closed while it comes in fades from there).
fn close_from(alpha: u8) -> Duration {
    let p = (1.0 - f32::from(alpha) / 255.0).max(0.0).sqrt();
    CLOSE_FOR.mul_f32(p.clamp(0.0, 1.0))
}

/// The settings page's line under the card's time.
fn card_close_line(secs: u64) -> String {
    if secs == 0 {
        return "A reply in the corner stays until you click it or the page.".to_string();
    }
    let by_hand = if crate::quick_prefs::card_close_index(secs) < 0 {
        " (set in settings.json)"
    } else {
        ""
    };
    format!(
        "A reply in the corner goes after {secs} s{by_hand} with the pointer away. A click on it or on the page \
         closes it too."
    )
}

/// The card goes by its time: a reply's gist or a plain notice (a card that waits for an answer, `CardModel::waits`,
/// stays, the full reply waits for a click outside it), with a time set (None: Off), the pointer away from it for that
/// long. A reply with a button (no message: "Open terminal") goes by time too.
fn time_up(card: &CardModel, mode: Mode, life: Option<Duration>, away: Duration) -> bool {
    let timed = !card.waits && mode == Mode::Gist;
    timed && life.is_some_and(|l| away >= l)
}

/// The card's mode in `card.slint`: 0 gist, 1 full, 2 question, 3 notice.
fn slint_mode(kind: CardKind, mode: Mode) -> i32 {
    match (kind, mode) {
        (CardKind::Question, _) => 2,
        (CardKind::Notice, _) => 3,
        (CardKind::Reply, Mode::Full) => 1,
        (CardKind::Reply, Mode::Gist) => 0,
    }
}

fn slint_mood(m: Mood) -> crate::Mood {
    match m {
        Mood::Happy => crate::Mood::Happy,
        Mood::Excited => crate::Mood::Excited,
        Mood::Sad => crate::Mood::Sad,
        Mood::Lots => crate::Mood::Lots,
    }
}

/// Markdown for `StyledText` (escaped first); plain text when it does not parse.
fn styled(md: &str) -> slint::StyledText {
    let md = card_body::escape(md);
    slint::StyledText::from_markdown(&md)
        .unwrap_or_else(|_| slint::StyledText::from_plain_text(&md))
}

fn strings(v: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

/// A reply's body as the card's blocks.
fn body_blocks(body: &str) -> Vec<CardBlock> {
    card_body::blocks(body)
        .into_iter()
        .map(|b| {
            let mut out = CardBlock {
                kind: 0,
                styled: slint::StyledText::default(),
                text: SharedString::default(),
                cells: strings(&[]),
                head: false,
            };
            match b {
                // Already escaped by `card_body`.
                Block::Text(md) => {
                    out.styled = slint::StyledText::from_markdown(&md)
                        .unwrap_or_else(|_| slint::StyledText::from_plain_text(&md));
                }
                Block::Heading(t) => {
                    out.kind = 1;
                    out.text = t.into();
                }
                Block::Code(t) => {
                    out.kind = 2;
                    out.text = t.into();
                }
                Block::Row { cells, head } => {
                    out.kind = 3;
                    out.cells = strings(&cells);
                    out.head = head;
                }
                Block::Rule => out.kind = 4,
            }
            out
        })
        .collect()
}

/// Whether the question card's options may type into the terminal: only once the picker's keys are confirmed on a
/// live Claude Code ([`quick_send::PICKER_KEYS_CONFIRMED`]); until then the card shows "Open terminal" only.
fn pickable(card: &CardModel) -> bool {
    pickable_with(card, quick_send::PICKER_KEYS_CONFIRMED)
}

/// [`pickable`] with the keys `confirmed` or not: one question, one choice (the picker's number keys; several
/// questions or a multi-choice one are answered in the terminal).
fn pickable_with(card: &CardModel, confirmed: bool) -> bool {
    confirmed
        && card.kind == CardKind::Question
        && card.questions.len() == 1
        && !card.questions[0].multi
        && card.questions[0].options.len() < 9
}

/// The Other option's number in the picker (after the options), when the card offers it.
fn other_number(card: &CardModel) -> Option<usize> {
    other_number_with(card, quick_send::PICKER_KEYS_CONFIRMED)
}

fn other_number_with(card: &CardModel, confirmed: bool) -> Option<usize> {
    pickable_with(card, confirmed).then(|| card.questions[0].options.len() + 1)
}

/// The card's place on the screen (device px) for a page area at `page` (x, y, w, h, on the screen), a card of
/// `size` (logical) and the window's `scale`.
fn place(page: (i32, i32, i32, i32), size: (f32, f32), scale: f32) -> (i32, i32, i32, i32) {
    let w = (size.0 * scale).round() as i32;
    let h = (size.1 * scale).round() as i32;
    let inset = (INSET * scale).round() as i32;
    (
        page.0 + page.2 - inset - w,
        page.1 + page.3 - inset - h,
        w,
        h,
    )
}

/// The card's logical size for its mode, the height its content wants, and the page area's logical size.
fn card_size(mode: i32, want_h: f32, page: (f32, f32)) -> (f32, f32) {
    let width = match mode {
        1 => FULL_W,
        2 => QUESTION_W,
        _ => GIST_W,
    }
    .min(page.0 - 2.0 * INSET)
    .max(MIN_PAGE_W - 2.0 * INSET);
    let cap = if mode == 1 {
        page.1 * FULL_SHARE
    } else {
        page.1 - 2.0 * INSET
    };
    (width, want_h.min(cap).max(40.0).round())
}

/// The theme, motion and scale come from the main window (a window has its own globals).
fn copy_globals(app: &crate::AppWindow, w: &CardWindow) {
    let a = app.global::<crate::Theme>();
    let t = w.global::<crate::Theme>();
    t.set_ground(a.get_ground());
    t.set_text(a.get_text());
    t.set_text_soft(a.get_text_soft());
    t.set_icon(a.get_icon());
    t.set_dim(a.get_dim());
    t.set_dim2(a.get_dim2());
    t.set_hover(a.get_hover());
    t.set_hover_hi(a.get_hover_hi());
    t.set_divider(a.get_divider());
    t.set_accent(a.get_accent());
    t.set_accent_hi(a.get_accent_hi());
    t.set_title(a.get_title());
    t.set_ground_solid(a.get_ground_solid());
    t.set_side(a.get_side());
    t.set_side_flat(a.get_side_flat());
    t.set_field(a.get_field());
    w.global::<crate::Motion>()
        .set_reduce(app.global::<crate::Motion>().get_reduce());
}

/// The window is under an own click-through window (the glow's, a tooltip's) that overlaps it.
fn under_own_overlay(card: isize, owner: isize, rect: (i32, i32, i32, i32)) -> bool {
    // SAFETY: plain queries on window handles; the walk ends at the top (a null window) or the cap.
    unsafe {
        let mut w = GetWindow(card as HWND, GW_HWNDPREV);
        for _ in 0..256 {
            if w.is_null() {
                return false;
            }
            if GetWindow(w, GW_OWNER) as isize == owner && IsWindowVisible(w) != 0 {
                let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(w, &raw mut r);
                let theirs = (r.left, r.top, r.right, r.bottom);
                let mine = (rect.0, rect.1, rect.0 + rect.2, rect.1 + rect.3);
                if ex & WS_EX_TRANSPARENT != 0 && fb_win::window_park::rects_overlap(theirs, mine) {
                    return true;
                }
            }
            w = GetWindow(w, GW_HWNDPREV);
        }
    }
    false
}

/// The pointer's place on the screen.
fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos writes the point it is given.
    (unsafe { GetCursorPos(&raw mut p) } != 0).then_some((p.x, p.y))
}

fn inside(p: (i32, i32), r: (i32, i32, i32, i32)) -> bool {
    p.0 >= r.0 && p.1 >= r.1 && p.0 < r.0 + r.2 && p.1 < r.1 + r.3
}

/// The box the card's window takes now: its place's size at where the window was put last (lower while it rises in).
fn shown_rect(
    placed: Option<(i32, i32, i32, i32)>,
    at: Option<(i32, i32)>,
) -> Option<(i32, i32, i32, i32)> {
    placed.map(|r| at.map_or(r, |a| (a.0, a.1, r.2, r.3)))
}

/// Since when a reply's time counts: the pointer over the card (or the full reply, never on the time) holds it at
/// `now`, so the time starts again from the top when the pointer leaves; away, it keeps counting from `since`.
fn idle_from(over: bool, full: bool, since: Instant, now: Instant) -> Instant {
    if over || full { now } else { since }
}

impl Ctl {
    /// Shows the card `quick.card` holds (a new one as a gist, in place of the old), or hides the window when it holds
    /// none. Every change of the card ends here.
    pub(crate) fn sync_card(&mut self) {
        let Some(card) = self.quick.card.clone() else {
            self.hide_card();
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.card.showing != self.quick.cards {
            self.card.stamps.start(Instant::now());
        }
        if self.card.window.is_none() {
            if !self.make_card_window() {
                return;
            }
            self.card.stamps.mark("made", Instant::now());
        }
        // A window made but not styled yet: its HWND may be there by now.
        self.style_card();
        let fresh = self.card.showing != self.quick.cards;
        let Some(w) = self.card.window.as_ref() else {
            return;
        };
        copy_globals(&app, w);
        if fresh {
            self.card.showing = self.quick.cards;
            self.card.mode = Mode::Gist;
            self.card.picked = None;
            self.card.other_open = false;
            self.card.had_keys = false;
            self.card.key_timer.stop();
            self.card.idle_since = Instant::now();
            // A button held as it comes (a drag on the page) is no click on the page.
            self.card.button_down = true;
            fill(w, &card);
            w.set_reply(SharedString::default());
        }
        w.set_mode(slint_mode(card.kind, self.card.mode));
        w.set_picked(self.card.picked.map_or(0, |n| n as i32));
        w.set_other_open(self.card.other_open);
        if !self.card.shown {
            self.card.shown = true;
            let moves = !app.global::<crate::Motion>().get_reduce();
            match self.card.hwnd {
                Some(h) => {
                    // Still on the screen when it was fading out: it comes back from where it is.
                    let fading = matches!(self.card.motion, CardMotion::Closing(_));
                    if moves {
                        let from = if fading {
                            open_from(self.card.alpha)
                        } else {
                            self.set_card_alpha(0);
                            Duration::ZERO
                        };
                        let now = Instant::now();
                        self.card.motion =
                            CardMotion::Opening(now.checked_sub(from).unwrap_or(now));
                        self.start_card_motion();
                    } else {
                        self.card.motion = CardMotion::Still;
                        self.card.motion_timer.stop();
                        self.set_card_alpha(255);
                    }
                    // Placed before it shows, so its first frame is in its place.
                    self.place_card();
                    if !fading {
                        // Shown again by its HWND: winit would activate it.
                        // SAFETY: our own window.
                        unsafe { ShowWindow(h as HWND, SW_SHOWNOACTIVATE) };
                    }
                    // An open quick bar stays above it.
                    self.raise_quick_window();
                }
                None => {
                    // Its window was made a moment ago (before the first tick could make it early): no motion, fully
                    // seen once it is styled and layered.
                    self.card.alpha = 255;
                    let shown = self.card.window.as_ref().map(slint::ComponentHandle::show);
                    if let Some(Err(e)) = shown {
                        log::warn!("the card window could not show: {e}");
                        self.card.shown = false;
                        return;
                    }
                }
            }
            self.card.stamps.mark("shown", Instant::now());
            if !self.e2e {
                crate::quick_stamps::wait_card_frame();
            }
        }
        if fresh {
            // A new card does not take the keys (a page's form keeps its caret).
            self.card_keys(false);
        }
        self.style_card();
        self.place_card();
        self.stamp_card();
        self.write_state();
    }

    /// Notes how far the card's show has come (`quick_stamps`): under the e2e it ends once shown and styled (a parked
    /// window draws only for a shot), else at its window's first frame.
    fn stamp_card(&mut self) {
        let s = &mut self.card.stamps;
        if !s.running() {
            return;
        }
        let now = Instant::now();
        if let Some(at) = crate::quick_stamps::take_card_frame() {
            s.end("frame", at);
        } else if self.e2e && s.has("shown") && self.card.hwnd.is_some() {
            s.end("ready", now);
        }
        s.give_up(now);
    }

    /// Makes the card's window (not shown yet): owned by the main window from birth, born out of sight, shown without
    /// activation (the attributes hook). False when Slint could not make it.
    fn make_card_window(&mut self) -> bool {
        crate::set_window_owner(self.hwnd);
        CARD_NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = CardWindow::new();
        CARD_NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        match made {
            Ok(w) => {
                wire_card(&w);
                self.card.window = Some(w);
                self.card.hwnd = None;
                self.card.shown = false;
                true
            }
            Err(e) => {
                log::warn!("the card window: {e}");
                false
            }
        }
    }

    /// Makes the card's window ahead of the first card (a second after the start), out of sight: winit makes its
    /// HWND at its first show, a moment late, so the first card would wait for it and come unstyled. Shown at its
    /// birth place off every screen, then hidden by its HWND once it is styled (`style_card`, on the tick).
    fn make_card_early(&mut self) {
        self.card.made_early = true;
        if self.card.window.is_some() || !self.make_card_window() {
            return;
        }
        if let Some(Err(e)) = self.card.window.as_ref().map(ComponentHandle::show) {
            log::warn!("the card window could not be made ahead: {e}");
        }
        self.style_card();
    }

    /// The window's alpha (0 to 255: 255 when still). The window stays layered, so this changes no style.
    fn set_card_alpha(&mut self, alpha: u8) {
        if self.card.alpha == alpha {
            return;
        }
        self.card.alpha = alpha;
        if let Some(h) = self.card.hwnd {
            // SAFETY: a plain window-manager call on our own (layered) window.
            unsafe { SetLayeredWindowAttributes(h as HWND, 0, alpha, LWA_ALPHA) };
        }
    }

    /// Makes the window layered, once, as it is styled (it is hidden, or out of sight, then), with its alpha. Windows
    /// keeps none of its pixels across the change, so the whole window is drawn again.
    fn layer_card(&mut self, h: isize) {
        // SAFETY: plain window-manager calls on our own window.
        unsafe {
            let ex = GetWindowLongPtrW(h as HWND, GWL_EXSTYLE) as u32;
            if ex & WS_EX_LAYERED == 0 {
                SetWindowLongPtrW(h as HWND, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as isize);
            }
            SetLayeredWindowAttributes(h as HWND, 0, self.card.alpha, LWA_ALPHA);
            RedrawWindow(
                h as HWND,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_FRAME,
            );
        }
        self.card.repaint = self.card.repaint.wrapping_add(1);
        if let Some(w) = self.card.window.as_ref() {
            w.set_repaint(self.card.repaint);
            w.window().request_redraw();
        }
    }

    /// Steps the card's motion each 16 ms until it ends.
    fn start_card_motion(&mut self) {
        self.card.motion_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            || with_ctl(Ctl::card_motion_step),
        );
        self.card_motion_step();
    }

    /// One step of the motion: in, its alpha and rise (then it is still, alpha 255); out, its alpha (then its window
    /// hides).
    fn card_motion_step(&mut self) {
        let now = Instant::now();
        match self.card.motion {
            CardMotion::Still => self.card.motion_timer.stop(),
            CardMotion::Opening(since) => {
                let t = now.saturating_duration_since(since);
                if t >= OPEN_FOR {
                    self.card.motion = CardMotion::Still;
                    self.card.motion_timer.stop();
                    self.set_card_alpha(255);
                    self.place_card();
                    self.write_state();
                    return;
                }
                self.set_card_alpha(open_at(t).0);
                self.place_card();
            }
            CardMotion::Closing(since) => {
                let t = now.saturating_duration_since(since);
                if t >= CLOSE_FOR {
                    self.card.motion = CardMotion::Still;
                    self.card.motion_timer.stop();
                    if let Some(h) = self.card.hwnd {
                        // SAFETY: our own window.
                        unsafe { ShowWindow(h as HWND, SW_HIDE) };
                    }
                    self.set_card_alpha(0);
                    self.write_state();
                } else {
                    self.set_card_alpha(close_at(t));
                }
            }
        }
    }

    /// The window's styles, once winit made its HWND (a moment after its first show: the tick tries again): under the
    /// e2e parked and unfocusable, else round corners and no keys until it asks for them.
    fn style_card(&mut self) {
        if self.card.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .card
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
        else {
            return;
        };
        self.card.hwnd = Some(h);
        self.card.stamps.mark("styled", Instant::now());
        if self.e2e {
            if !self.real_focus {
                fb_win::window_park::make_unfocusable(h);
            }
            fb_win::window_park::park(h);
        } else {
            fb_win::window_park::make_unfocusable(h);
            fb_win::dwm::set_round_corners(h);
            fb_win::dwm::set_border(h, &fb_win::dwm::Border::None);
            fb_win::dwm::set_immersive_dark(h, true);
        }
        // Layered for its whole life, so no motion changes its style.
        self.layer_card(h);
        if !self.card.shown {
            // SAFETY: our own window.
            unsafe { ShowWindow(h as HWND, SW_HIDE) };
        }
        self.card.placed = None;
        self.card.size = (0.0, 0.0);
    }

    /// The card takes the keys (`on`: Read all, the Other field) or gives them up (a gist never takes them). Under a
    /// plain e2e it stays unfocusable; Slint's own focus still moves, so the e2e's keys reach its field.
    fn card_keys(&mut self, on: bool) {
        let Some(h) = self.card.hwnd else {
            return;
        };
        if self.e2e && !self.real_focus {
            return;
        }
        // SAFETY: plain window-manager calls on our own window.
        unsafe {
            let ex = GetWindowLongPtrW(h as HWND, GWL_EXSTYLE) as u32;
            let new = if on {
                ex & !WS_EX_NOACTIVATE
            } else {
                ex | WS_EX_NOACTIVATE
            };
            if new != ex {
                SetWindowLongPtrW(h as HWND, GWL_EXSTYLE, new as isize);
            }
        }
        if on && self.real_focus {
            fb_win::window_park::activate(h);
        }
    }

    /// The card's size and place: its content's height (up to its cap), at the page area's bottom right. Under the
    /// e2e only its size: the box it would take is kept, the window stays parked.
    pub(crate) fn place_card(&mut self) {
        if !self.card.shown {
            return;
        }
        let (Some(app), Some(w)) = (self.app.upgrade(), self.card.window.as_ref()) else {
            return;
        };
        let scale = app.window().scale_factor().max(0.1);
        let p = crate::page_rect(&app);
        let page = (p.w as f32 / scale, p.h as f32 / scale);
        if page.0 < MIN_PAGE_W || page.1 < 80.0 {
            return;
        }
        let size = card_size(w.get_mode(), w.get_want_h(), page);
        if size != self.card.size {
            self.card.size = size;
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    size.0, size.1,
                )));
        }
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        if unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.hwnd as HWND, &raw mut origin)
        } == 0
        {
            return;
        }
        let rect = place((origin.x + p.x, origin.y + p.y, p.w, p.h), size, scale);
        let moved = self
            .card
            .placed
            .is_none_or(|r| (r.0, r.1) != (rect.0, rect.1));
        self.card.placed = Some(rect);
        if self.e2e {
            // The box it would take is the e2e's to read (the window stays parked).
            if moved {
                self.write_state();
            }
            return;
        }
        // Coming in, it rises to its place.
        let rise = match self.card.motion {
            CardMotion::Opening(since) => {
                open_at(Instant::now().saturating_duration_since(since)).1
            }
            _ => 0.0,
        };
        let at = (rect.0, rect.1 + (rise * scale).round() as i32);
        if moved || self.card.at != Some(at) {
            self.card.at = Some(at);
            w.window()
                .set_position(slint::PhysicalPosition::new(at.0, at.1));
        }
        if let Some(h) = self.card.hwnd
            && under_own_overlay(h, self.hwnd, rect)
        {
            // Above the glow's windows (a glow shown after the card would cover it).
            // SAFETY: our own window, raised among this app's windows without activation.
            unsafe {
                SetWindowPos(
                    h as HWND,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            // An open quick bar stays above it.
            self.raise_quick_window();
        }
    }

    /// Hides the card's window (it is kept for the next card).
    fn hide_card(&mut self) {
        self.card.key_timer.stop();
        if !self.card.shown {
            return;
        }
        self.card.shown = false;
        self.card.had_keys = false;
        let moves = self
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if let Some(h) = self.card.hwnd {
            if moves {
                // It fades out first, from the alpha it has (255 when still, less while it still comes in); the window
                // hides at the fade's end (`card_motion_step`).
                let back = close_from(self.card.alpha);
                let now = Instant::now();
                self.card.motion = CardMotion::Closing(now.checked_sub(back).unwrap_or(now));
                self.start_card_motion();
            } else {
                self.card.motion = CardMotion::Still;
                self.card.motion_timer.stop();
                // SAFETY: our own window.
                unsafe { ShowWindow(h as HWND, SW_HIDE) };
            }
        }
        self.write_state();
    }

    /// The card goes (a click on it, Escape, a click on the page, its time, a full card that lost the keys).
    /// `keys_back`: it held the keys, so the page takes them again.
    fn close_card(&mut self, keys_back: bool) {
        let had = self.card.had_keys;
        self.quick.card = None;
        self.hide_card();
        if keys_back && had {
            self.apply(vec![crate::shell::UiAct::FocusPage]);
        }
    }

    /// The 50 ms tick: the window made ahead, its styles once it exists, its place (the main window may have moved),
    /// a reply's time with the pointer away (it starts again from the top each time the pointer leaves the card), and
    /// a click on the page.
    pub(crate) fn card_tick(&mut self) {
        if !self.card.made_early
            && self.hwnd != 0
            && self.card.born.elapsed() >= MAKE_AFTER
            && self.app.upgrade().is_some()
        {
            self.make_card_early();
        }
        // Styled even when hidden: a card gone before winit made its window gets it hidden here (and the one made
        // ahead too).
        let unstyled = self.card.window.is_some() && self.card.hwnd.is_none();
        self.style_card();
        if unstyled && self.card.hwnd.is_some() {
            self.write_state();
        }
        self.stamp_card();
        if !self.card.shown {
            return;
        }
        self.place_card();
        let now = Instant::now();
        // Where the window is now (it sits a few px low while it rises in), not only where it settles.
        let at = shown_rect(self.card.placed, self.card.at);
        let over = !self.e2e && at.zip(cursor()).is_some_and(|(r, p)| inside(p, r));
        self.card.idle_since = idle_from(
            over,
            self.card.mode == Mode::Full,
            self.card.idle_since,
            now,
        );
        if !self.e2e {
            // SAFETY: GetAsyncKeyState only reads the button's state.
            let down = unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(i32::from(
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON,
                ))
            } < 0;
            let pressed = down && !self.card.button_down;
            self.card.button_down = down;
            if pressed && !over && self.on_page(cursor()) {
                self.card_page_clicked();
                return;
            }
        }
        let life = crate::quick_prefs::card_life(self.card.close_s);
        let away = now.saturating_duration_since(self.card.idle_since);
        let up = self
            .quick
            .card
            .as_ref()
            .is_some_and(|c| time_up(c, self.card.mode, life, away));
        if up {
            log::info!("the card closed after its time");
            self.close_card(false);
        }
    }

    /// A click on the card that is not on one of its buttons: it goes (a gist, a notice, a question: the question's
    /// menu still waits in the terminal and the bar still refuses to send until it is answered, so nothing is lost).
    /// The full reply is not closed this way (its text and field take clicks): a click outside it or Escape does.
    fn card_clicked(&mut self) {
        if self.card.shown && self.card.mode != Mode::Full {
            self.close_card(true);
        }
    }

    /// The settings page's Quick message card: the reply's time (the choice `i` of
    /// `quick_prefs::CARD_CLOSE_CHOICES`), saved at once; a card on show now counts from now.
    pub(crate) fn set_card_close(&mut self, i: i32) {
        if let Some(secs) = crate::quick_prefs::card_close_choice(i) {
            self.card.close_s = secs;
            self.card.idle_since = Instant::now();
            self.card.close_note =
                crate::quick_prefs::save_card_close(&self.card.settings_file, secs)
                    .inspect_err(|e| log::warn!("the card's time: {e}"))
                    .err()
                    .map(|e| format!("Not saved: {e}"));
        }
        self.sync();
    }

    /// Shows the card's time on the settings page.
    pub(crate) fn show_card_close(&mut self, app: &crate::AppWindow, settings_open: bool) {
        if !settings_open {
            self.card.close_note = None;
        }
        let s = self.card.close_s;
        app.set_card_close(crate::quick_prefs::card_close_index(s));
        let (line, error) = match &self.card.close_note {
            Some(n) => (n.clone(), true),
            None => (card_close_line(s), false),
        };
        app.set_card_close_line(line.into());
        app.set_card_close_error(error);
    }

    /// The e2e state's part for the card's time.
    pub(crate) fn card_close_json(&self, app: &crate::AppWindow) -> serde_json::Value {
        serde_json::json!({
            "secs": self.card.close_s,
            "chosen": app.get_card_close(),
            "line": app.get_card_close_line().to_string(),
            "error": app.get_card_close_error(),
        })
    }

    /// The pointer is over the page area of the main window, and the main window is in front.
    fn on_page(&self, at: Option<(i32, i32)>) -> bool {
        let Some(at) = at else {
            return false;
        };
        // SAFETY: GetForegroundWindow only reads which window is in front.
        if unsafe { GetForegroundWindow() } as isize != self.hwnd {
            return false;
        }
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let p = crate::page_rect(&app);
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        if unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.hwnd as HWND, &raw mut origin)
        } == 0
        {
            return false;
        }
        inside(at, (origin.x + p.x, origin.y + p.y, p.w, p.h))
    }

    /// A click on the page (or the page took the keys): a gist or notice goes; a question stays until answered.
    pub(crate) fn card_page_clicked(&mut self) {
        let closes = self.card.shown
            && self
                .quick
                .card
                .as_ref()
                .is_some_and(|c| c.kind != CardKind::Question);
        if closes {
            self.close_card(false);
        }
    }

    /// The card's window took or lost the keys.
    fn card_focused(&mut self, has: bool) {
        if has {
            self.card.had_keys = true;
            return;
        }
        if !self.card.had_keys {
            return;
        }
        if self.card.mode == Mode::Full {
            self.close_card(false);
        } else {
            self.card.had_keys = false;
            self.card_keys(false);
        }
    }

    /// Read all: the whole reply, with the reply field, which takes the keys.
    fn card_read_all(&mut self) {
        let Some(body) = self.quick.card.as_ref().and_then(|c| c.body.clone()) else {
            return;
        };
        self.card.mode = Mode::Full;
        if let Some(w) = self.card.window.as_ref() {
            w.set_blocks(ModelRc::new(VecModel::from(body_blocks(&body))));
            w.set_mode(1);
        }
        self.card_keys(true);
        if let Some(w) = self.card.window.as_ref() {
            w.invoke_take_keys();
        }
        self.place_card();
        self.write_state();
    }

    /// The card's one button.
    fn card_act(&mut self) {
        let Some(action) = self.quick.card.as_ref().and_then(|c| c.action) else {
            return;
        };
        self.card_action(action);
    }

    /// The full card's reply: sent as the bar sends (the gates, a hold, or a refusal's card in its place).
    fn card_reply(&mut self, text: &str) {
        let text: String = text
            .trim()
            .chars()
            .take(crate::shell::QUICK_TEXT_MAX)
            .collect();
        if text.is_empty() {
            return;
        }
        if let Some(w) = self.card.window.as_ref() {
            w.set_reply(SharedString::default());
        }
        let shown = self.quick.cards;
        match self.quick_send(&text) {
            // A refused send put its own card in this one's place.
            Sent::Refused => {}
            Sent::Now { .. } | Sent::Held if self.quick.cards == shown => self.close_card(true),
            _ => {}
        }
        self.write_state();
    }

    /// A question's option, by its number: typed into the terminal's picker (once per card), while the menu waits.
    fn card_pick(&mut self, n: usize) {
        let Some(card) = self.quick.card.clone() else {
            return;
        };
        if self.card.picked.is_some() || !pickable(&card) {
            return;
        }
        let known = card.questions[0].options.iter().any(|o| o.n == n);
        if !known {
            return;
        }
        if self.card_type_pick(n) {
            self.card.picked = Some(n);
            self.sync_card();
        }
    }

    /// Types the pick's key into the terminal, when the gates allow it. True when it was written.
    fn card_type_pick(&mut self, n: usize) -> bool {
        let (tab, session) = self.quick_facts();
        if !quick_send::may_pick(&tab, &session) {
            log::info!("a card pick was not typed: no menu waits in a ready tab");
            return false;
        }
        let Some(key) = quick_send::pick_key(n) else {
            return false;
        };
        self.term
            .panel
            .as_mut()
            .and_then(|p| p.send_key(&key))
            .is_some()
    }

    /// Other: its field opens and takes the keys.
    fn card_other_chosen(&mut self) {
        let can = self.quick.card.as_ref().is_some_and(pickable) && self.card.picked.is_none();
        if !can {
            return;
        }
        self.card.other_open = true;
        if let Some(w) = self.card.window.as_ref() {
            w.set_other_open(true);
        }
        self.card_keys(true);
        if let Some(w) = self.card.window.as_ref() {
            w.invoke_take_keys();
        }
        self.write_state();
    }

    /// Other's text: its number opens the picker's own field, then the text goes as one paste and Enter apart (only
    /// once the picker's keys are confirmed, [`quick_send::PICKER_KEYS_CONFIRMED`]).
    fn card_other(&mut self, text: &str) {
        let Some(n) = self.quick.card.as_ref().and_then(other_number) else {
            return;
        };
        let text: String = text
            .trim()
            .chars()
            .take(crate::shell::QUICK_TEXT_MAX)
            .collect();
        if text.is_empty() || self.card.picked.is_some() || !self.card_type_pick(n) {
            return;
        }
        self.card.picked = Some(n);
        self.card.key_timer.start(
            slint::TimerMode::SingleShot,
            quick_send::OTHER_AFTER,
            move || {
                let text = text.clone();
                with_ctl(move |c| {
                    let Some(id) = c.term.panel.as_mut().and_then(|p| p.send_text(&text)) else {
                        log::info!("the card's Other text found no ready tab");
                        return;
                    };
                    c.card.key_timer.start(
                        slint::TimerMode::SingleShot,
                        quick_send::ENTER_AFTER,
                        move || {
                            with_ctl(move |c| {
                                if !c.term.panel.as_ref().is_some_and(|p| p.send_enter(id)) {
                                    log::info!("the card's Other Enter found no tab {id}");
                                }
                            })
                        },
                    );
                })
            },
        );
        self.card_keys(false);
        self.sync_card();
    }

    /// The e2e state's `card` part: what shows, its mode, the box it takes (or would take), and its window.
    pub(crate) fn card_json(&self) -> serde_json::Value {
        let w = self.card.window.as_ref();
        let window = self.card.hwnd.map(|h| {
            let r = fb_win::window_park::report(h);
            // SAFETY: plain queries on our own window.
            let (visible, owned) = unsafe {
                (
                    IsWindowVisible(h as HWND) != 0,
                    GetWindow(h as HWND, GW_OWNER) as isize == self.hwnd,
                )
            };
            serde_json::json!({
                "visible": visible,
                "owned": owned,
                "no_activate": r.ex_style & WS_EX_NOACTIVATE != 0,
                "layered": r.ex_style & WS_EX_LAYERED != 0,
                "foreground": r.foreground,
                "rect": [r.rect.0, r.rect.1, r.rect.2, r.rect.3],
                "problems": r.problems(),
            })
        });
        serde_json::json!({
            "shown": self.card.shown,
            "mode": match self.card.mode { Mode::Gist => "gist", Mode::Full => "full" },
            "slint_mode": w.map(CardWindow::get_mode),
            "box": self.card.placed.map(|r| [r.0, r.1, r.2, r.3]),
            "size": [self.card.size.0, self.card.size.1],
            "want_h": w.map(CardWindow::get_want_h),
            "picked": self.card.picked,
            "other_open": self.card.other_open,
            "can_pick": w.map(CardWindow::get_can_pick),
            "other_n": w.map(CardWindow::get_other_n),
            "action": w.map(|w| w.get_action().to_string()),
            "has_body": w.map(CardWindow::get_has_body),
            "blocks": w.map(|w| slint::Model::row_count(&w.get_blocks())),
            "reply": w.map(|w| w.get_reply().to_string()),
            "field_focused": w.map(CardWindow::get_field_focused),
            "timing": self.card.stamps.json(),
            // The motion under way ("in", "out" or "still"), the window's alpha while it moves, the time set.
            "motion": match self.card.motion {
                CardMotion::Still => "still",
                CardMotion::Opening(_) => "in",
                CardMotion::Closing(_) => "out",
            },
            "alpha": self.card.alpha,
            "close_s": self.card.close_s,
            "window": window,
        })
    }

    /// The card window as Slint draws it, written as a PNG (e2e).
    pub(crate) fn card_snapshot(&self, path: &std::path::Path) -> serde_json::Value {
        match self.card.window.as_ref() {
            Some(w) => crate::window_snapshot(w.window(), path),
            None => serde_json::json!({ "error": "no card window" }),
        }
    }

    /// An e2e press on the card, through the same callbacks as the person's click: `read-all`, `close`, `act`,
    /// `other`, `pick` (with `n`), `reply` and `other-text` (with `text`), `page` (a click on the page). `tap-read-all`,
    /// `tap-text` and `tap-option` are real clicks: pointer events into the card's window at those points
    /// (`card.slint`'s `tap-*`), so Slint decides which of its touch areas takes them (its callbacks run a moment
    /// later, once this command is done).
    pub(crate) fn card_press(&mut self, what: &str, n: usize, text: &str) {
        if let Some(at) = what.strip_prefix("tap-") {
            self.card_tap(at);
            self.write_state();
            return;
        }
        match what {
            "read-all" => self.card_read_all(),
            "click" => self.card_clicked(),
            "close" => self.close_card(true),
            "act" => self.card_act(),
            "other" => self.card_other_chosen(),
            "pick" => self.card_pick(n),
            "reply" => self.card_reply(text),
            "other-text" => self.card_other(text),
            "page" => self.card_page_clicked(),
            _ => log::warn!("e2e: no card press {what}"),
        }
        self.write_state();
    }
}

impl Ctl {
    /// A left click through the card window's pointer events at one of its `tap-*` points (e2e).
    fn card_tap(&mut self, at: &str) {
        let Some(w) = self.card.window.as_ref() else {
            log::warn!("e2e: no card window to tap");
            return;
        };
        let (x, y) = match at {
            "read-all" => (w.get_tap_read_all_x(), w.get_tap_read_all_y()),
            "text" => (w.get_tap_text_x(), w.get_tap_text_y()),
            "option" => (w.get_tap_option_x(), w.get_tap_option_y()),
            _ => {
                log::warn!("e2e: no card tap {at}");
                return;
            }
        };
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerMoved { position });
        win.dispatch_event(WindowEvent::PointerPressed { position, button });
        win.dispatch_event(WindowEvent::PointerReleased { position, button });
        win.dispatch_event(WindowEvent::PointerExited);
        log::info!("e2e: card tap {at} at ({x}, {y})");
    }
}

/// A card's text into the window (a new card).
fn fill(w: &CardWindow, card: &CardModel) {
    w.set_mood(slint_mood(card.mood));
    w.set_heading(card.title.as_str().into());
    w.set_has_verdict(!card.verdict.is_empty());
    w.set_verdict(styled(&card.verdict));
    w.set_table(ModelRc::new(VecModel::from(
        card.table
            .iter()
            .map(|r| CardRow { cells: strings(r) })
            .collect::<Vec<_>>(),
    )));
    w.set_has_body(card.body.is_some());
    w.set_blocks(ModelRc::new(VecModel::from(Vec::<CardBlock>::new())));
    let q = card.questions.first();
    w.set_question_header(q.map(|q| q.header.as_str()).unwrap_or_default().into());
    w.set_options(ModelRc::new(VecModel::from(
        q.map(|q| {
            q.options
                .iter()
                .map(|o| CardOption {
                    n: o.n as i32,
                    label: o.label.as_str().into(),
                    description: o.description.as_str().into(),
                    suggested: o.suggested,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default(),
    )));
    w.set_can_pick(pickable(card));
    w.set_other_n(other_number(card).map_or(0, |n| n as i32));
    w.set_action(card.action.map(|a| a.label()).unwrap_or_default().into());
}

/// The card's callbacks and its window's focus.
fn wire_card(w: &CardWindow) {
    w.on_dismiss(|| with_ctl(|c| c.close_card(true)));
    w.on_clicked(|| with_ctl(Ctl::card_clicked));
    w.on_read_all(|| with_ctl(Ctl::card_read_all));
    w.on_act(|| with_ctl(Ctl::card_act));
    w.on_pick(|n| with_ctl(move |c| c.card_pick(usize::try_from(n).unwrap_or(0))));
    w.on_other_chosen(|| with_ctl(Ctl::card_other_chosen));
    w.on_send_reply(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.card_reply(&t))
    });
    w.on_send_other(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.card_other(&t))
    });
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(|_, ev| {
        if let WindowEvent::RedrawRequested = ev {
            crate::quick_stamps::card_frame();
        }
        if let WindowEvent::Focused(has) = ev {
            let has = *has;
            with_ctl(move |c| c.card_focused(has));
        }
        slint::winit_030::EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_glue::{CardAction, Question, QuestionOption};

    fn question(n: usize, multi: bool) -> CardModel {
        CardModel {
            kind: CardKind::Question,
            mood: Mood::Happy,
            title: "Which?".into(),
            verdict: String::new(),
            table: Vec::new(),
            body: None,
            questions: vec![Question {
                text: "Which?".into(),
                header: "Pick".into(),
                multi,
                options: (1..=n)
                    .map(|i| QuestionOption {
                        n: i,
                        label: format!("O{i}"),
                        description: String::new(),
                        suggested: i == 1,
                    })
                    .collect(),
            }],
            action: Some(CardAction::OpenTerminal),
            waits: true,
        }
    }

    #[test]
    fn the_card_sits_16_px_in_from_the_page_area_s_bottom_right() {
        // A page area at (100, 50) on the screen, 1000 by 700 device px, a 340 by 120 card at 1.5 scale.
        assert_eq!(
            place((100, 50, 1000, 700), (340.0, 120.0), 1.5),
            (100 + 1000 - 24 - 510, 50 + 700 - 24 - 180, 510, 180)
        );
        assert_eq!(
            place((0, 0, 800, 600), (340.0, 100.0), 1.0),
            (444, 484, 340, 100)
        );
    }

    #[test]
    fn the_full_card_grows_to_70_percent_and_a_gist_to_the_page() {
        // The full card: its width, and at most 70 % of the page's height.
        assert_eq!(card_size(1, 2000.0, (1200.0, 800.0)), (420.0, 560.0));
        assert_eq!(card_size(1, 300.0, (1200.0, 800.0)), (420.0, 300.0));
        // A gist: as tall as its content, up to the page less its insets.
        assert_eq!(card_size(0, 130.4, (1200.0, 800.0)), (340.0, 130.0));
        assert_eq!(card_size(0, 2000.0, (1200.0, 800.0)), (340.0, 768.0));
        // A question is wider; a narrow page makes every card narrower.
        assert_eq!(card_size(2, 200.0, (1200.0, 800.0)).0, 380.0);
        assert_eq!(card_size(0, 100.0, (300.0, 800.0)).0, 268.0);
    }

    #[test]
    fn only_one_single_choice_question_types_its_pick() {
        let pickable = |c: &CardModel| pickable_with(c, true);
        assert!(pickable(&question(3, false)));
        assert_eq!(other_number_with(&question(3, false), true), Some(4));
        assert!(!pickable(&question(3, true)));
        assert_eq!(other_number_with(&question(3, true), true), None);
        let mut two = question(2, false);
        two.questions.push(two.questions[0].clone());
        assert!(!pickable(&two));
        // Nine options leave no key for Other.
        assert!(!pickable(&question(9, false)));
        let mut reply = question(2, false);
        reply.kind = CardKind::Reply;
        assert!(!pickable(&reply));
        // Until the picker's keys are confirmed on a live Claude Code, no card types a pick.
        assert!(!pickable_with(&question(3, false), false));
        assert_eq!(other_number_with(&question(3, false), false), None);
        assert_eq!(
            super::pickable(&question(3, false)),
            quick_send::PICKER_KEYS_CONFIRMED
        );
    }

    #[test]
    fn the_card_s_modes() {
        assert_eq!(slint_mode(CardKind::Reply, Mode::Gist), 0);
        assert_eq!(slint_mode(CardKind::Reply, Mode::Full), 1);
        assert_eq!(slint_mode(CardKind::Question, Mode::Gist), 2);
        assert_eq!(slint_mode(CardKind::Notice, Mode::Full), 3);
    }

    fn reply_card(action: Option<CardAction>) -> CardModel {
        let mut c = question(2, false);
        c.kind = CardKind::Reply;
        c.questions.clear();
        c.action = action;
        c.waits = false;
        c
    }

    /// A reply's gist goes by its time (Max: 15 s by default, or Off); a question, a refused send, "Claude needs you"
    /// and the full reply wait.
    #[test]
    fn only_a_reply_s_gist_goes_by_its_time() {
        let life = Some(Duration::from_secs(15));
        let reply = reply_card(None);
        // A reply with no message ("The reply is in the terminal", with Open terminal) is a reply: it goes too.
        assert!(time_up(
            &CardModel::from_reply(""),
            Mode::Gist,
            life,
            Duration::from_secs(15)
        ));
        for waits in [
            CardModel::refused(crate::quick_send::Refusal::Waiting),
            CardModel::needs_you(""),
        ] {
            assert!(!time_up(&waits, Mode::Gist, life, Duration::from_secs(60)));
        }
        assert!(!time_up(&reply, Mode::Gist, life, Duration::from_secs(14)));
        assert!(time_up(&reply, Mode::Gist, life, Duration::from_secs(15)));
        // Off: never by time.
        assert!(!time_up(
            &reply,
            Mode::Gist,
            None,
            Duration::from_secs(3600)
        ));
        // Read all's full reply is not on the time.
        assert!(!time_up(&reply, Mode::Full, life, Duration::from_secs(60)));
        // A question and a card with a button wait for their answer.
        assert!(!time_up(
            &question(3, false),
            Mode::Gist,
            life,
            Duration::from_secs(60)
        ));
        // A reply with a button is still a reply: it goes.
        let with_button = reply_card(Some(CardAction::OpenTerminal));
        assert!(time_up(
            &with_button,
            Mode::Gist,
            life,
            Duration::from_secs(15)
        ));
    }

    #[test]
    fn the_card_rises_and_fades_in_then_fades_out() {
        assert_eq!(open_at(Duration::ZERO), (0, RISE));
        assert_eq!(open_at(OPEN_FOR), (255, 0.0));
        assert_eq!(open_at(OPEN_FOR * 3), (255, 0.0));
        // Ease-out: past half its alpha and its way at a third of its time.
        let (a, rise) = open_at(OPEN_FOR / 3);
        assert!(a > 128 && rise < RISE / 2.0, "{a} {rise}");
        // Each step is at least as far as the one before.
        let mut last = 0;
        for ms in 0..=180 {
            let (a, _) = open_at(Duration::from_millis(ms));
            assert!(a >= last);
            last = a;
        }
        assert_eq!(close_at(Duration::ZERO), 255);
        assert_eq!(close_at(CLOSE_FOR), 0);
        assert!(close_at(CLOSE_FOR / 2) > 128);
        // A motion turned midway goes on from the alpha the card has.
        for a in [0u8, 40, 128, 200, 255] {
            let back_in = open_at(open_from(a)).0;
            assert!(back_in.abs_diff(a) <= 2, "{a} {back_in}");
            let back_out = close_at(close_from(a));
            assert!(back_out.abs_diff(a) <= 2, "{a} {back_out}");
        }
        assert!(OPEN_FOR >= Duration::from_millis(160) && OPEN_FOR <= Duration::from_millis(200));
        assert!(CLOSE_FOR <= Duration::from_millis(140));
    }

    #[test]
    fn the_settings_line_says_how_the_card_goes() {
        assert_eq!(
            card_close_line(0),
            "A reply in the corner stays until you click it or the page."
        );
        assert_eq!(
            card_close_line(15),
            "A reply in the corner goes after 15 s with the pointer away. A click on it or on the page closes it \
             too."
        );
        assert!(card_close_line(2).contains("2 s (set in settings.json)"));
        // No AI's name on the settings page.
        for s in [0, 5, 2] {
            assert!(!card_close_line(s).contains("Claude"));
        }
    }

    /// Max, 2026-12-09: "dont have a x to close button". A click on the card closes it instead.
    #[test]
    fn the_card_has_no_close_button() {
        let ui = include_str!("../ui/card.slint");
        assert!(!ui.contains("IconButton") && !ui.contains("Glyphs.close"));
        assert!(ui.contains("clicked => { root.clicked(); }"));
    }

    /// The pointer over the card holds its time; when it leaves, the time counts from that moment (from the top).
    #[test]
    fn the_pointer_over_the_card_holds_its_time_and_leaving_starts_it_again() {
        let t0 = Instant::now();
        let s = |ms| t0 + Duration::from_millis(ms);
        // Away from the start: it counts from the card's show.
        let mut since = t0;
        since = idle_from(false, false, since, s(3000));
        assert_eq!(since, t0);
        // Over it at 10 s and 12 s: held.
        since = idle_from(true, false, since, s(10_000));
        since = idle_from(true, false, since, s(12_000));
        assert_eq!(since, s(12_000));
        // Left at 12.05 s: it counts from the last moment it was over, so 15 s more from there.
        since = idle_from(false, false, since, s(12_050));
        assert_eq!(since, s(12_000));
        let life = Some(Duration::from_secs(15));
        let reply = reply_card(None);
        let away = |now: Instant| now.saturating_duration_since(since);
        assert!(!time_up(&reply, Mode::Gist, life, away(s(26_000))));
        assert!(time_up(&reply, Mode::Gist, life, away(s(27_000))));
        // The full reply is held for as long as it shows.
        assert_eq!(idle_from(false, true, t0, s(5000)), s(5000));
    }

    /// While the card rises in, its window sits lower than its place: the pointer is looked at there.
    #[test]
    fn the_card_s_box_is_where_its_window_is() {
        let placed = Some((100, 200, 340, 120));
        assert_eq!(
            shown_rect(placed, Some((100, 215))),
            Some((100, 215, 340, 120))
        );
        assert_eq!(shown_rect(placed, None), placed);
        assert_eq!(shown_rect(None, Some((1, 2))), None);
        // A click on its bottom strip while it rises is on the card, one just above it is not.
        let r = shown_rect(placed, Some((100, 215))).unwrap();
        assert!(inside((150, 330), r));
        assert!(!inside((150, 205), r));
    }

    #[test]
    fn a_point_is_inside_a_box_up_to_its_far_edges() {
        assert!(inside((10, 10), (10, 10, 5, 5)));
        assert!(inside((14, 14), (10, 10, 5, 5)));
        assert!(!inside((15, 10), (10, 10, 5, 5)));
        assert!(!inside((9, 12), (10, 10, 5, 5)));
    }
}
