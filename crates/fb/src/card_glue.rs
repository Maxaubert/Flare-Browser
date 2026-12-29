//! The corner card's window (docs/quick-message.md 2.4): the cards `quick_glue` asks for (a reply's gist, Read all,
//! a question, a notice) in an owned window of their own at the page area's bottom right, 16 px in, over the live
//! page. `card.slint` draws it; `card_body.rs` splits a reply's markdown.
//!
//! - The window is made the way the detached terminal's is (owned by the main window, so it has no taskbar button and
//!   is minimised with it), borderless and opaque with the system's round corners: the software renderer presents
//!   through GDI with no alpha, so a see-through window would lose its anti-aliased corners.
//! - A gist shows without taking the keys (`WS_EX_NOACTIVATE`; it is shown and hidden by its HWND, because winit
//!   activates a window it shows a second time), so a page's form keeps its caret. It has no close button and no time
//!   (Max, 2026-12-09: "not time based but you remove them by clicking them or clicking something on the site,
//!   otherwise assume the user is reading the message"): a click anywhere on it that is not a link or one of its
//!   buttons closes it, so does a click in the main window, the page or the chrome (the left button's state is looked
//!   at on the tick, with Windows' "pressed since" bit for a click between two looks: a click into the page's view
//!   never reaches the window). A question keeps its own rule: a click on the page leaves it, a click on it closes it.
//!   A notice's text is plain (no links), so any click on it closes it.
//! - Links in a reply (its verdict, its table, the full reply's text and tables; `card_body`) open in the front tab
//!   (`http` and `https` only, checked again at the click) and the card stays. `StyledText` takes every click in its
//!   box, link or not, so a click on a reply's words that is no link is told apart after the fact: each release of
//!   the left button on the card is pending until Slint has run its callbacks for it; a link, a button or an option
//!   claims it (`claim`), else it closes the card (`card_release_done`).
//! - Read all turns it into the full card: it takes the keys, grows up to 70 % of the page height, and closes when it
//!   loses them (a click outside it) or by Escape.
//! - It comes in with a short motion (it rises 10 px and fades in over 180 ms, ease-out) and fades out over 120 ms
//!   before its window hides; none when Windows' animation effects are off. The fade is the window's own alpha: the
//!   window is layered (`WS_EX_LAYERED`) once, when it is styled and still hidden, and stays so for its whole life (alpha
//!   255 when still). Each change of that style drops the window's pixels until the next frame, so turning it on and
//!   off around each motion could flash a blank frame.
//! - Its window is made once, out of sight, a second after the start, so the first card shows at once.
//! - It is placed again on every move and size of the main window and on the 50 ms tick, and kept above the glow's
//!   click-through windows. Under `--e2e` it is parked and unfocusable like every window: the box it would take is in
//!   the state instead.

use std::cell::Cell;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{RDW_FRAME, RDW_INVALIDATE, RedrawWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetWindow, GetWindowLongPtrW, GetWindowRect, HWND_TOP, IsWindowVisible, LWA_ALPHA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};

use crate::card_body::{self, Block};
use crate::chat_quick;
use crate::quick_glue::{CardKind, CardModel, Mood, Sent};
use crate::quick_send;
use crate::term_glue::hwnd_of_window;
use crate::{CardBlock, CardCell, CardOption, CardRow, CardWindow, Ctl, shell::WinId, with_win};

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

/// A left click on the card, as Slint handles it: none, released and not taken yet, or taken by a link, a button or
/// an option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Click {
    Idle,
    Pending,
    Taken,
}

thread_local! {
    /// The click under way (set by the window's own events and Slint's callbacks, on the UI thread, outside the
    /// controller, so it is set while Slint still handles the release).
    static CLICK: Cell<Click> = const { Cell::new(Click::Idle) };
    /// The left button went down on the card (a release with no press there is no click on it).
    static PRESSED: Cell<bool> = const { Cell::new(false) };
}

/// A link, a button or an option took the click under way: it does not close the card.
fn claim() {
    CLICK.with(|c| {
        if c.get() == Click::Pending {
            c.set(Click::Taken);
        }
    });
}

/// A release of the left button on the card begins: pending until Slint ran its callbacks for it.
fn click_begins() {
    CLICK.with(|c| c.set(Click::Pending));
}

/// The click is over: true when nothing took it (a click on the card's words or its ground).
fn click_untaken() -> bool {
    CLICK.with(|c| c.replace(Click::Idle)) == Click::Pending
}

/// Whether the window being made is the card's: it is born shown without activation and with no taskbar button.
pub(crate) fn take_card_next() -> bool {
    CARD_NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// The replies typed and not sent, each kept for the agent it was written to: the field of the next agent's card must
/// not hold it, or an Enter would send it there.
#[derive(Default)]
struct ReplyDrafts {
    /// Whose card the field is on now.
    on: Option<u64>,
    kept: std::collections::HashMap<Option<u64>, String>,
}

impl ReplyDrafts {
    /// The field goes to the card of tab `to`, `typed` being its text: what it holds there.
    fn turn_to(&mut self, to: Option<u64>, typed: &str) -> String {
        if !typed.is_empty() {
            self.kept.insert(self.on, typed.to_string());
        }
        self.on = to;
        self.kept.remove(&to).unwrap_or_default()
    }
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
    pub(crate) shown: bool,
    mode: Mode,
    /// The count of the card on show (`QuickUi::cards`): a new one starts over as a gist.
    showing: u64,
    /// The last address a link of a card opened in the front tab, and how many it opened (the e2e state).
    last_link: Option<String>,
    links_opened: u64,
    /// The left button was down at the last look (a click on the page is its press).
    button_down: bool,
    /// The e2e's press in the main window, for the next tick (`card-press page-tick`).
    e2e_press: bool,
    /// The card took the keys (full mode, or the question's Other field): losing them closes the full card.
    had_keys: bool,
    /// The question's option typed, and the Other field is open.
    picked: Option<usize>,
    other_open: bool,
    /// The Other text and its Enter, after its pick.
    key_timer: slint::Timer,
    /// The box it takes on the screen (device px: x, y, w, h); under the e2e the box it would take.
    placed: Option<(i32, i32, i32, i32)>,
    drafts: ReplyDrafts,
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
}

/// The card's motion: none, coming in since, going out since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardMotion {
    Still,
    Opening(Instant),
    Closing(Instant),
}

impl CardUi {
    pub fn new() -> Self {
        Self {
            window: None,
            hwnd: None,
            shown: false,
            mode: Mode::Gist,
            showing: 0,
            last_link: None,
            links_opened: 0,
            button_down: false,
            e2e_press: false,
            had_keys: false,
            picked: None,
            other_open: false,
            key_timer: slint::Timer::default(),
            placed: None,
            drafts: ReplyDrafts::default(),
            size: (0.0, 0.0),
            at: None,
            stamps: crate::quick_stamps::Stamps::new("quick card"),
            motion: CardMotion::Still,
            motion_timer: slint::Timer::default(),
            alpha: 0,
            repaint: 0,
            born: Instant::now(),
            made_early: false,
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

impl CardUi {
    /// The person types in the card. `active`: the window that is active on this thread (the card's own word of its keys
    /// may still be on its way).
    pub(crate) fn has_keys(&self, active: isize) -> bool {
        self.shown && (self.had_keys || self.hwnd == Some(active))
    }
}

impl Default for CardUi {
    fn default() -> Self {
        Self::new()
    }
}

/// The left button was pressed since the last look (50 ms ago): it is down now and was up then, or Windows says it was
/// pressed since (`since`, the low bit of `GetAsyncKeyState`: a quick click or a tap that came and went between two
/// looks). Another reader of that bit may take it first; the first signal still sees every press that lasts a tick.
fn new_press(down: bool, was_down: bool, since: bool) -> bool {
    (down && !was_down) || since
}

/// A press of the left button (`pressed`: [`new_press`]) is a click in the main window that closes a
/// card: the pointer at `at` inside the main window's client area `window` (screen px: x, y, w, h; the page and the
/// chrome), not over the card, with the main window in front (`front`).
fn window_click(
    pressed: bool,
    over_card: bool,
    front: bool,
    at: Option<(i32, i32)>,
    window: Option<(i32, i32, i32, i32)>,
) -> bool {
    pressed && !over_card && front && at.zip(window).is_some_and(|(p, r)| inside(p, r))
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

/// Markdown for `StyledText` (escaped first, its links checked: `card_body::styled_md`); plain text when it does not
/// parse.
fn styled(md: &str) -> slint::StyledText {
    let md = card_body::styled_md(md);
    slint::StyledText::from_markdown(&md)
        .unwrap_or_else(|_| slint::StyledText::from_plain_text(&md))
}

/// A table's cells as the card draws them: their words, and the address each opens and its host, shown on hover (""
/// for none).
fn cells(v: &[card_body::Cell]) -> ModelRc<CardCell> {
    ModelRc::new(VecModel::from(
        v.iter()
            .map(|c| CardCell {
                text: c.text.as_str().into(),
                link: c.link.as_deref().unwrap_or_default().into(),
                host: c
                    .link
                    .as_deref()
                    .and_then(card_body::link_host)
                    .unwrap_or_default()
                    .into(),
            })
            .collect::<Vec<_>>(),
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
                cells: cells(&[]),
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
                Block::Row { cells: row, head } => {
                    out.kind = 3;
                    out.cells = cells(&row);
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
/// A chat's question is answered through its tool, with no keys.
pub(crate) fn pickable(card: &CardModel) -> bool {
    pickable_with(card, quick_send::PICKER_KEYS_CONFIRMED || of_chat(card))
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

fn of_chat(card: &CardModel) -> bool {
    card.from.is_some_and(chat_quick::is_chat)
}

/// The Other option's number in the picker (after the options), when the card offers it.
fn other_number(card: &CardModel) -> Option<usize> {
    other_number_with(card, quick_send::PICKER_KEYS_CONFIRMED || of_chat(card))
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

/// The window is under an own click-through window (the glow's, a tooltip's) that overlaps it. `skip` is not counted:
/// the send dot, which goes into the card from above.
fn under_own_overlay(
    card: isize,
    owner: isize,
    rect: (i32, i32, i32, i32),
    skip: Option<isize>,
) -> bool {
    // SAFETY: plain queries on window handles; the walk ends at the top (a null window) or the cap.
    unsafe {
        let mut w = GetWindow(card as HWND, GW_HWNDPREV);
        for _ in 0..256 {
            if w.is_null() {
                return false;
            }
            if Some(w as isize) != skip
                && GetWindow(w, GW_OWNER) as isize == owner
                && IsWindowVisible(w) != 0
            {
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

/// The left button: down now, and pressed since the last look (the low bit, which this look clears).
fn left_button() -> (bool, bool) {
    // SAFETY: GetAsyncKeyState only reads the button's state.
    let s = unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(i32::from(
            windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON,
        ))
    };
    (s < 0, s & 1 != 0)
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

impl Ctl {
    /// Shows the card `quick.queue` has on show (a new one as a gist, in place of the old), or hides the window when it holds
    /// none. Every change of the card ends here.
    pub(crate) fn sync_card(&mut self) {
        let Some(card) = self.win.quick.queue.shown.clone() else {
            self.hide_card();
            return;
        };
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.win.card.showing != self.win.quick.cards {
            self.win.card.stamps.start(Instant::now());
        }
        if self.win.card.window.is_none() {
            if !self.make_card_window() {
                return;
            }
            self.win.card.stamps.mark("made", Instant::now());
        }
        // A window made but not styled yet: its HWND may be there by now.
        self.style_card();
        let fresh = self.win.card.showing != self.win.quick.cards;
        let Some(w) = self.win.card.window.as_ref() else {
            return;
        };
        crate::look::join(w, &app);
        if fresh {
            self.win.card.showing = self.win.quick.cards;
            self.win.card.mode = Mode::Gist;
            self.win.card.picked = None;
            self.win.card.other_open = false;
            self.win.card.had_keys = false;
            self.win.card.key_timer.stop();
            // A button held as it comes (a drag on the page) is no click on the page, nor a press from before it came
            // (its low bit is cleared here: the tick does not look while no card shows).
            self.win.card.button_down = true;
            self.win.card.e2e_press = false;
            if !self.e2e {
                left_button();
            }
            fill(w, &card);
            // A reply typed and not sent stays its own agent's.
            let reply = self.win.card.drafts.turn_to(card.from, &w.get_reply());
            w.set_reply(reply.into());
            w.invoke_to_top();
        }
        let who = self.card_agent(card.from);
        let more = self.win.quick.queue.more();
        let of = card.from.filter(|&k| more > 0 && chat_quick::is_chat(k));
        let note = of.map_or_else(|| who.clone(), |k| self.chat_card_name(k));
        w.set_foot_note(card_foot(&note, more).into());
        w.set_agent_name(who.into());
        w.set_mode(slint_mode(card.kind, self.win.card.mode));
        w.set_picked(self.win.card.picked.map_or(0, |n| n as i32));
        w.set_other_open(self.win.card.other_open);
        if !self.win.card.shown {
            self.win.card.shown = true;
            let moves = !app.global::<crate::Motion>().get_reduce();
            match self.win.card.hwnd {
                Some(h) => {
                    // Still on the screen when it was fading out: it comes back from where it is.
                    let fading = matches!(self.win.card.motion, CardMotion::Closing(_));
                    if moves {
                        let from = if fading {
                            open_from(self.win.card.alpha)
                        } else {
                            self.set_card_alpha(0);
                            Duration::ZERO
                        };
                        let now = Instant::now();
                        self.win.card.motion =
                            CardMotion::Opening(now.checked_sub(from).unwrap_or(now));
                        self.start_card_motion();
                    } else {
                        self.win.card.motion = CardMotion::Still;
                        self.win.card.motion_timer.stop();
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
                    self.win.card.alpha = 255;
                    let shown = self
                        .win
                        .card
                        .window
                        .as_ref()
                        .map(slint::ComponentHandle::show);
                    if let Some(Err(e)) = shown {
                        log::warn!("the card window could not show: {e}");
                        self.win.card.shown = false;
                        return;
                    }
                }
            }
            self.win.card.stamps.mark("shown", Instant::now());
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
        let s = &mut self.win.card.stamps;
        if !s.running() {
            return;
        }
        let now = Instant::now();
        if let Some(at) = crate::quick_stamps::take_card_frame() {
            s.end("frame", at);
        } else if self.e2e && s.has("shown") && self.win.card.hwnd.is_some() {
            s.end("ready", now);
        }
        s.give_up(now);
    }

    /// Makes the card's window (not shown yet): owned by the main window from birth, born out of sight, shown without
    /// activation (the attributes hook). False when Slint could not make it.
    fn make_card_window(&mut self) -> bool {
        crate::set_window_owner(self.win.hwnd);
        CARD_NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = CardWindow::new();
        CARD_NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        match made {
            Ok(w) => {
                wire_card(&w, self.win_id);
                self.win.card.window = Some(w);
                self.win.card.hwnd = None;
                self.win.card.shown = false;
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
        self.win.card.made_early = true;
        if self.win.card.window.is_some() || !self.make_card_window() {
            return;
        }
        if let Some(Err(e)) = self.win.card.window.as_ref().map(ComponentHandle::show) {
            log::warn!("the card window could not be made ahead: {e}");
        }
        self.style_card();
    }

    /// The window's alpha (0 to 255: 255 when still). The window stays layered, so this changes no style.
    fn set_card_alpha(&mut self, alpha: u8) {
        if self.win.card.alpha == alpha {
            return;
        }
        self.win.card.alpha = alpha;
        if let Some(h) = self.win.card.hwnd {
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
            SetLayeredWindowAttributes(h as HWND, 0, self.win.card.alpha, LWA_ALPHA);
            RedrawWindow(
                h as HWND,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_FRAME,
            );
        }
        self.win.card.repaint = self.win.card.repaint.wrapping_add(1);
        if let Some(w) = self.win.card.window.as_ref() {
            w.set_repaint(self.win.card.repaint);
            w.window().request_redraw();
        }
    }

    /// Steps the card's motion each 16 ms until it ends.
    fn start_card_motion(&mut self) {
        let win = self.win_id;
        self.win.card.motion_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || with_win(win, Ctl::card_motion_step),
        );
        self.card_motion_step();
    }

    /// One step of the motion: in, its alpha and rise (then it is still, alpha 255); out, its alpha (then its window
    /// hides).
    fn card_motion_step(&mut self) {
        let now = Instant::now();
        match self.win.card.motion {
            CardMotion::Still => self.win.card.motion_timer.stop(),
            CardMotion::Opening(since) => {
                let t = now.saturating_duration_since(since);
                if t >= OPEN_FOR {
                    self.win.card.motion = CardMotion::Still;
                    self.win.card.motion_timer.stop();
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
                    self.win.card.motion = CardMotion::Still;
                    self.win.card.motion_timer.stop();
                    if let Some(h) = self.win.card.hwnd {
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
        if self.win.card.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
            .card
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
        else {
            return;
        };
        self.win.card.hwnd = Some(h);
        self.win.card.stamps.mark("styled", Instant::now());
        if self.e2e {
            if !self.real_focus {
                fb_win::window_park::make_unfocusable(h);
            }
            fb_win::window_park::park(h);
        } else {
            fb_win::window_park::make_unfocusable(h);
            fb_win::dwm::set_round_corners(h);
            fb_win::dwm::set_border(h, &fb_win::dwm::Border::None);
            crate::look::follow_frame(h);
        }
        // Layered for its whole life, so no motion changes its style.
        self.layer_card(h);
        if !self.win.card.shown {
            // SAFETY: our own window.
            unsafe { ShowWindow(h as HWND, SW_HIDE) };
        }
        self.win.card.placed = None;
        self.win.card.size = (0.0, 0.0);
    }

    /// The card takes the keys (`on`: Read all, the Other field) or gives them up (a gist never takes them). Under a
    /// plain e2e it stays unfocusable; Slint's own focus still moves, so the e2e's keys reach its field.
    fn card_keys(&mut self, on: bool) {
        let Some(h) = self.win.card.hwnd else {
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
        if on && self.e2e {
            // On the hidden desktop Windows refuses the foreground and moves the keys about instead.
            crate::quick_window::take_keys(h);
        } else if on && self.real_focus {
            fb_win::window_park::activate(h);
        }
    }

    /// The point `inset` logical px in from the shown card's bottom-left corner (device px on the screen; under the
    /// e2e, of the box it would take), where the send dot goes. None while no card shows or its box is not known.
    pub(crate) fn card_corner(&self, inset: f32) -> Option<(f32, f32)> {
        if !self.win.card.shown {
            return None;
        }
        let (x, y, _, h) = self.win.card.placed?;
        let scale = self.win.app.upgrade()?.window().scale_factor();
        Some((x as f32 + inset * scale, (y + h) as f32 - inset * scale))
    }

    /// The card's size and place: its content's height (up to its cap), at the page area's bottom right. Under the
    /// e2e only its size: the box it would take is kept, the window stays parked.
    pub(crate) fn place_card(&mut self) {
        if !self.win.card.shown {
            return;
        }
        let (Some(app), Some(w)) = (self.win.app.upgrade(), self.win.card.window.as_ref()) else {
            return;
        };
        let scale = app.window().scale_factor().max(0.1);
        let p = crate::page_rect(&app);
        let page = (p.w as f32 / scale, p.h as f32 / scale);
        if page.0 < MIN_PAGE_W || page.1 < 80.0 {
            return;
        }
        let size = card_size(w.get_mode(), w.get_want_h(), page);
        // A size asked for while the window still has the card before may be lost: it is asked for until it is there.
        let has = w.window().size().height as f32;
        if size != self.win.card.size || (has - size.1 * scale).abs() > 2.0 {
            self.win.card.size = size;
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    size.0, size.1,
                )));
        }
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        if unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(
                self.win.hwnd as HWND,
                &raw mut origin,
            )
        } == 0
        {
            return;
        }
        let rect = place((origin.x + p.x, origin.y + p.y, p.w, p.h), size, scale);
        let moved = self
            .win
            .card
            .placed
            .is_none_or(|r| (r.0, r.1) != (rect.0, rect.1));
        self.win.card.placed = Some(rect);
        if self.e2e {
            // The box it would take is the e2e's to read (the window stays parked).
            if moved {
                self.write_state();
            }
            return;
        }
        // Coming in, it rises to its place.
        let rise = match self.win.card.motion {
            CardMotion::Opening(since) => {
                open_at(Instant::now().saturating_duration_since(since)).1
            }
            _ => 0.0,
        };
        let at = (rect.0, rect.1 + (rise * scale).round() as i32);
        if moved || self.win.card.at != Some(at) {
            self.win.card.at = Some(at);
            w.window()
                .set_position(slint::PhysicalPosition::new(at.0, at.1));
        }
        if let Some(h) = self.win.card.hwnd
            && under_own_overlay(h, self.win.hwnd, rect, self.win.qdot.hwnd())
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
        // A send dot on its way into it stays above it, however the card came over it (raised, or shown just now).
        self.quick_dot_over_card();
    }

    /// Hides the card's window (it is kept for the next card).
    fn hide_card(&mut self) {
        self.win.card.key_timer.stop();
        if !self.win.card.shown {
            return;
        }
        self.win.card.shown = false;
        self.win.card.had_keys = false;
        let moves = self
            .win
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if let Some(h) = self.win.card.hwnd {
            if moves {
                // It fades out first, from the alpha it has (255 when still, less while it still comes in); the window
                // hides at the fade's end (`card_motion_step`).
                let back = close_from(self.win.card.alpha);
                let now = Instant::now();
                self.win.card.motion = CardMotion::Closing(now.checked_sub(back).unwrap_or(now));
                self.start_card_motion();
            } else {
                self.win.card.motion = CardMotion::Still;
                self.win.card.motion_timer.stop();
                // SAFETY: our own window.
                unsafe { ShowWindow(h as HWND, SW_HIDE) };
            }
        }
        self.write_state();
    }

    /// Whose card it is, with more than one agent about ("" else).
    fn card_agent(&self, from: Option<u64>) -> String {
        from.filter(|_| self.agents.rows.len() > 1 || self.win.quick.queue.more() > 0)
            .and_then(|t| self.win.quick.sessions.get(&t))
            .map(crate::agents::Session::title)
            .unwrap_or_default()
    }

    /// The cards of `from` go from this window.
    pub(crate) fn card_drop_from(&mut self, from: u64, to: bool) {
        let more = self.win.quick.queue.more();
        if self.win.quick.queue.drop_from(from, to, Instant::now()) {
            self.card_changed();
        } else if more != self.win.quick.queue.more() {
            self.sync_card();
        }
    }

    /// A click on one of the card's buttons or links is meant for it (else for the card before it, whose place it took
    /// a moment ago).
    fn card_takes_click(&self) -> bool {
        self.win.quick.queue.may_click(false, Instant::now())
    }

    /// The card goes (a click on it, Escape, a click in the main window, a full card that lost the keys).
    /// `keys_back`: it held the keys, so the page takes them again.
    fn close_card(&mut self, keys_back: bool) {
        let had = self.win.card.had_keys;
        // The next one that waits comes in its place, or the window hides.
        self.card_next();
        if keys_back && had {
            self.apply(vec![crate::shell::UiAct::FocusPage]);
        }
    }

    /// The 50 ms tick: the window made ahead, its styles once it exists, its place (the main window may have moved),
    /// and a click in the main window (the page or the chrome). No card goes by time.
    pub(crate) fn card_tick(&mut self) {
        if !self.win.card.made_early
            && self.win.hwnd != 0
            && self.win.card.born.elapsed() >= MAKE_AFTER
            && self.win.app.upgrade().is_some()
        {
            self.make_card_early();
        }
        // Styled even when hidden: a card gone before winit made its window gets it hidden here (and the one made
        // ahead too).
        let unstyled = self.win.card.window.is_some() && self.win.card.hwnd.is_none();
        self.style_card();
        if unstyled && self.win.card.hwnd.is_some() {
            self.write_state();
        }
        self.stamp_card();
        if !self.win.card.shown {
            return;
        }
        self.place_card();
        // Where the window is now (it sits a few px low while it rises in), not only where it settles.
        let at = shown_rect(self.win.card.placed, self.win.card.at);
        let client = self.main_client();
        let (pressed, pointer, front) = if self.e2e {
            // The button, the pointer and the front window are the person's own: the e2e's press (`card-press
            // page-tick`) is a click in the middle of the main window, in front.
            let pressed = std::mem::take(&mut self.win.card.e2e_press);
            (
                pressed,
                client.map(|r| (r.0 + r.2 / 2, r.1 + r.3 / 2)),
                true,
            )
        } else {
            let (down, since) = left_button();
            let pressed = new_press(down, self.win.card.button_down, since);
            self.win.card.button_down = down;
            // SAFETY: GetForegroundWindow only reads which window is in front.
            let front = unsafe { GetForegroundWindow() } as isize == self.win.hwnd;
            (pressed, cursor(), front)
        };
        let over = at.zip(pointer).is_some_and(|(r, p)| inside(p, r));
        if window_click(pressed, over, front, pointer, client) {
            self.card_page_clicked();
        }
    }

    /// A click on the card that is not on a link or one of its buttons: it goes (a gist, a notice, a question: the
    /// question's menu still waits in the terminal and the bar still refuses to send until it is answered, so nothing
    /// is lost). The full reply is not closed this way (its text and field take clicks): a click outside it or Escape
    /// does; nor a question while its Other field is open (a click by the field would lose what is typed in it).
    fn card_clicked(&mut self) {
        let free = self.win.card.mode != Mode::Full && !self.win.card.other_open;
        let shown = self.win.quick.queue.shown.clone();
        if shown.is_some_and(|c| self.chat_card_fresh(&c)) {
            return;
        }
        if self.win.card.shown && free && self.win.quick.queue.may_click(false, Instant::now()) {
            self.close_card(true);
        }
    }

    /// A left button's release on the card, once Slint ran its callbacks for it: nothing took it (a click on a
    /// reply's words that is no link: `StyledText` takes those, so the card's own close area never sees them), so the
    /// card goes as on any click on it.
    fn card_release_done(&mut self) {
        if click_untaken() {
            self.card_clicked();
        }
    }

    /// A link in a card: its address opens in the tab in front (only a web page, checked again here: a reference link
    /// in a body is not checked by `card_body`), and the card stays.
    fn card_link(&mut self, url: &str) {
        if !self.card_takes_click() {
            return;
        }
        let Some(url) = card_body::link_target(url) else {
            log::info!("a card's link was not opened: it is not a web page");
            return;
        };
        if self.shell.helper_navigate(&url) {
            log::info!("a card's link opened in the front tab");
            self.win.card.last_link = Some(url);
            self.win.card.links_opened += 1;
            self.sync();
        }
        self.write_state();
    }

    /// The main window's client area on the screen (x, y, w, h: the page and the chrome).
    fn main_client(&self) -> Option<(i32, i32, i32, i32)> {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: plain queries on our own window.
        let ok = unsafe {
            GetClientRect(self.win.hwnd as HWND, &raw mut r) != 0
                && windows_sys::Win32::Graphics::Gdi::ClientToScreen(
                    self.win.hwnd as HWND,
                    &raw mut origin,
                ) != 0
        };
        ok.then_some((origin.x, origin.y, r.right - r.left, r.bottom - r.top))
    }

    /// A click in the main window (the page or the chrome): a gist or notice goes; a question stays until answered.
    pub(crate) fn card_page_clicked(&mut self) {
        let closes = self.win.card.shown
            && self.win.quick.queue.may_click(true, Instant::now())
            && self
                .win
                .quick
                .queue
                .shown
                .as_ref()
                .is_some_and(|c| c.kind != CardKind::Question);
        if closes {
            self.close_card(false);
        }
    }

    /// The card's window took or lost the keys.
    fn card_focused(&mut self, has: bool) {
        if has {
            self.win.card.had_keys = true;
            return;
        }
        if !self.win.card.had_keys {
            return;
        }
        if self.win.card.mode == Mode::Full {
            self.close_card(false);
        } else {
            self.win.card.had_keys = false;
            self.card_keys(false);
        }
    }

    /// Read all: the whole reply, with the reply field, which takes the keys.
    fn card_read_all(&mut self) {
        if !self.card_takes_click() {
            return;
        }
        let Some(body) = self
            .win
            .quick
            .queue
            .shown
            .as_ref()
            .and_then(|c| c.body.clone())
        else {
            return;
        };
        self.win.card.mode = Mode::Full;
        if let Some(w) = self.win.card.window.as_ref() {
            w.set_blocks(ModelRc::new(VecModel::from(body_blocks(&body))));
            w.set_link_hint(SharedString::default());
            w.set_mode(1);
        }
        self.card_keys(true);
        if let Some(w) = self.win.card.window.as_ref() {
            w.invoke_take_keys();
        }
        self.place_card();
        self.write_state();
    }

    /// The card's one button.
    fn card_act(&mut self) {
        let Some(action) = self.win.quick.queue.shown.as_ref().and_then(|c| c.action) else {
            return;
        };
        if !self.card_takes_click() {
            return;
        }
        self.card_action(action);
    }

    /// The full card's reply: to the agent whose card it is, through the bar's gates (written, held, or a refusal's card
    /// in its place).
    fn card_reply(&mut self, text: &str) {
        let text: String = text
            .trim()
            .chars()
            .take(crate::shell::QUICK_TEXT_MAX)
            .collect();
        if text.is_empty() {
            return;
        }
        if let Some(w) = self.win.card.window.as_ref() {
            w.set_reply(SharedString::default());
        }
        let shown = self.win.quick.cards;
        let from = self.win.quick.queue.shown.as_ref().and_then(|c| c.from);
        match self.quick_reply(from, &text) {
            Sent::Now { .. } | Sent::Held if self.win.quick.cards == shown => self.close_card(true),
            // A refused send put its own card in this one's place: the bar keeps the text.
            _ => {}
        }
        self.write_state();
    }

    /// A question's option, by its number: typed into the terminal's picker (once per card), while the menu waits.
    fn card_pick(&mut self, n: usize) {
        let Some(card) = self.win.quick.queue.shown.clone() else {
            return;
        };
        if self.win.card.picked.is_some() || !pickable(&card) || !self.card_takes_click() {
            return;
        }
        let known = card.questions[0].options.iter().any(|o| o.n == n);
        if !known {
            return;
        }
        if of_chat(&card) {
            // The second click of a double click on the card before it is no answer to this one.
            if !self.chat_card_fresh(&card)
                && let Some(label) = self.chat_card_option(&card, n)
            {
                // Its card goes with the question.
                self.chat_card_answer(&card, label);
            }
        } else if self.card_type_pick(n) {
            self.win.card.picked = Some(n);
            self.sync_card();
        }
    }

    /// The terminal tab whose agent asks on the card on show.
    fn card_tab(&self) -> Option<u64> {
        let from = self.win.quick.queue.shown.as_ref().and_then(|c| c.from);
        from.filter(|&t| t > 0).or_else(|| self.front_tab())
    }

    /// Types the pick's key into the terminal, when the gates allow it. True when it was written.
    fn card_type_pick(&mut self, n: usize) -> bool {
        let Some(id) = self.card_tab() else {
            return false;
        };
        let (tab, session) = self.quick_facts_of(Some(id));
        if !quick_send::may_pick(&tab, &session) {
            log::info!("a card pick was not typed: no menu waits in a ready tab");
            return false;
        }
        let Some(key) = quick_send::pick_key(n) else {
            return false;
        };
        self.win
            .term
            .panel
            .as_mut()
            .and_then(|p| p.send_key_to(id, &key))
            .is_some()
    }

    /// Other: its field opens and takes the keys.
    fn card_other_chosen(&mut self) {
        let can = self.win.quick.queue.shown.as_ref().is_some_and(pickable)
            && self.card_takes_click()
            && self.win.card.picked.is_none();
        if !can {
            return;
        }
        self.win.card.other_open = true;
        if let Some(w) = self.win.card.window.as_ref() {
            w.set_other_open(true);
        }
        self.card_keys(true);
        if let Some(w) = self.win.card.window.as_ref() {
            w.invoke_take_keys();
        }
        self.write_state();
    }

    /// Other's text: its number opens the picker's own field, then the text goes as one paste and Enter apart (only
    /// once the picker's keys are confirmed, [`quick_send::PICKER_KEYS_CONFIRMED`]).
    fn card_other(&mut self, text: &str) {
        let win = self.win_id;
        let Some(n) = self.win.quick.queue.shown.as_ref().and_then(other_number) else {
            return;
        };
        let text: String = text
            .trim()
            .chars()
            .take(crate::shell::QUICK_TEXT_MAX)
            .collect();
        if text.is_empty() || self.win.card.picked.is_some() {
            return;
        }
        if let Some(card) = self.win.quick.queue.shown.clone().filter(of_chat) {
            self.card_keys(false);
            if self.chat_card_answer(&card, text) {
                // The card had the keys and is gone.
                self.apply(vec![crate::shell::UiAct::FocusPage]);
            }
            return;
        }
        if !self.card_type_pick(n) {
            return;
        }
        let Some(tab) = self.card_tab() else {
            return;
        };
        self.win.card.picked = Some(n);
        self.win.card.key_timer.start(
            slint::TimerMode::SingleShot,
            quick_send::OTHER_AFTER,
            move || {
                let text = text.clone();
                with_win(win, move |c| {
                    let sent = c.win.term.panel.as_mut();
                    let Some(id) = sent.and_then(|p| p.send_text_to(tab, &text)) else {
                        log::info!("the card's Other text found no ready tab");
                        return;
                    };
                    c.win.card.key_timer.start(
                        slint::TimerMode::SingleShot,
                        quick_send::ENTER_AFTER,
                        move || {
                            with_win(win, move |c| {
                                if !c.win.term.panel.as_ref().is_some_and(|p| p.send_enter(id)) {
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
        let w = self.win.card.window.as_ref();
        let window = self.win.card.hwnd.map(|h| {
            let r = fb_win::window_park::report(h);
            // SAFETY: plain queries on our own window.
            let (visible, owned) = unsafe {
                (
                    IsWindowVisible(h as HWND) != 0,
                    GetWindow(h as HWND, GW_OWNER) as isize == self.win.hwnd,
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
            "shown": self.win.card.shown,
            "mode": match self.win.card.mode { Mode::Gist => "gist", Mode::Full => "full" },
            "slint_mode": w.map(CardWindow::get_mode),
            "box": self.win.card.placed.map(|r| [r.0, r.1, r.2, r.3]),
            "size": [self.win.card.size.0, self.win.card.size.1],
            "want_h": w.map(CardWindow::get_want_h),
            // The card's window has had the keys since it took them (full mode, the Other field).
            "had_keys": self.win.card.had_keys,
            "picked": self.win.card.picked,
            "other_open": self.win.card.other_open,
            "can_pick": w.map(CardWindow::get_can_pick),
            "other_n": w.map(CardWindow::get_other_n),
            "action": w.map(|w| w.get_action().to_string()),
            "has_body": w.map(CardWindow::get_has_body),
            "blocks": w.map(|w| slint::Model::row_count(&w.get_blocks())),
            "reply": w.map(|w| w.get_reply().to_string()),
            "foot_note": w.map(|w| w.get_foot_note().to_string()),
            "agent_name": w.map(|w| w.get_agent_name().to_string()),
            "field_focused": w.map(CardWindow::get_field_focused),
            "timing": self.win.card.stamps.json(),
            // The motion under way ("in", "out" or "still"), the window's alpha while it moves, the time set.
            "motion": match self.win.card.motion {
                CardMotion::Still => "still",
                CardMotion::Opening(_) => "in",
                CardMotion::Closing(_) => "out",
            },
            "alpha": self.win.card.alpha,
            // The address a card's link opened last in the front tab, and how many it opened.
            "last_link": self.win.card.last_link,
            "links_opened": self.win.card.links_opened,
            "window": window,
        })
    }

    /// The card window as Slint draws it, written as a PNG (e2e).
    pub(crate) fn card_snapshot(&self, path: &std::path::Path) -> serde_json::Value {
        match self.win.card.window.as_ref() {
            Some(w) => crate::window_snapshot(w.window(), path),
            None => serde_json::json!({ "error": "no card window" }),
        }
    }

    /// An e2e press on the card, through the same callbacks as the person's click: `read-all`, `close`, `act`,
    /// `other`, `pick` (with `n`), `reply`, `other-text` and `link` (with `text`: the link's address as the card's
    /// text holds it), `page` (a click in the main window). `tap-read-all`, `tap-text`, `tap-option`, `tap-link` (the
    /// verdict's first word), `tap-words` (the verdict's first line, right of its words) and `tap-cell` (the gist
    /// table's second row, first cell) are real clicks: pointer events into the card's window at those points
    /// (`card.slint`'s `tap-*`), so Slint decides which of its items takes them (its callbacks run a moment later,
    /// once this command is done). `post-*` clicks the same points through the window's own mouse messages
    /// (`WM_LBUTTONDOWN` and up, posted), so winit, the window's hook (`wire_card`) and its zero timer run as for the
    /// person's click. `page-tick` is a press in the main window that the next tick finds.
    pub(crate) fn card_press(&mut self, what: &str, n: usize, text: &str) {
        if let Some(at) = what.strip_prefix("post-") {
            self.card_post(at);
            self.write_state();
            return;
        }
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
            "link" => self.card_link(text),
            "page" => self.card_page_clicked(),
            // A press of the button in the middle of the main window, which the next tick finds as it finds the
            // person's own.
            "page-tick" => self.win.card.e2e_press = true,
            _ => log::warn!("e2e: no card press {what}"),
        }
        self.write_state();
    }
}

/// One of the card's `tap-*` points (logical, in its window).
fn tap_point(w: &CardWindow, at: &str) -> Option<(f32, f32)> {
    Some(match at {
        "read-all" => (w.get_tap_read_all_x(), w.get_tap_read_all_y()),
        "text" => (w.get_tap_text_x(), w.get_tap_text_y()),
        "option" => (w.get_tap_option_x(), w.get_tap_option_y()),
        "link" => (w.get_tap_link_x(), w.get_tap_link_y()),
        "words" => (w.get_tap_words_x(), w.get_tap_words_y()),
        "cell" => (w.get_tap_cell_x(), w.get_tap_cell_y()),
        _ => return None,
    })
}

impl Ctl {
    /// A left click through the card window's own mouse messages at one of its `tap-*` points (e2e): a move, a press
    /// and a release, posted to its HWND, so they come through winit as the person's do.
    fn card_post(&mut self, at: &str) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        };
        let (Some(w), Some(h)) = (self.win.card.window.as_ref(), self.win.card.hwnd) else {
            log::warn!("e2e: no card window to click");
            return;
        };
        let Some((x, y)) = tap_point(w, at) else {
            log::warn!("e2e: no card point {at}");
            return;
        };
        let scale = w.window().scale_factor();
        let px = (x * scale).round() as i32;
        let py = (y * scale).round() as i32;
        let lp = ((py as u32 & 0xFFFF) << 16 | (px as u32 & 0xFFFF)) as isize;
        // SAFETY: messages posted to our own window, with a point in its client area.
        unsafe {
            PostMessageW(h as HWND, WM_MOUSEMOVE, 0, lp);
            // MK_LBUTTON: the left button is down.
            PostMessageW(h as HWND, WM_LBUTTONDOWN, 0x0001, lp);
            PostMessageW(h as HWND, WM_LBUTTONUP, 0, lp);
        }
        log::info!("e2e: card click {at} posted at ({px}, {py})");
    }

    /// A left click through the card window's pointer events at one of its `tap-*` points (e2e).
    fn card_tap(&mut self, at: &str) {
        let Some(w) = self.win.card.window.as_ref() else {
            log::warn!("e2e: no card window to tap");
            return;
        };
        let Some((x, y)) = tap_point(w, at) else {
            log::warn!("e2e: no card tap {at}");
            return;
        };
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerMoved { position });
        win.dispatch_event(WindowEvent::PointerPressed { position, button });
        // As the window's own release does (`wire_card`): pending until Slint's callbacks for it ran, which they do
        // within the dispatch (their work runs later, the claim at once).
        click_begins();
        win.dispatch_event(WindowEvent::PointerReleased { position, button });
        win.dispatch_event(WindowEvent::PointerExited);
        log::info!("e2e: card tap {at} at ({x}, {y})");
        self.card_release_done();
    }
}

/// The line under a card: whose it is, and how many cards wait behind it.
fn card_foot(who: &str, waiting: usize) -> String {
    match (who, waiting) {
        (w, 0) => w.to_string(),
        ("", n) => format!("{n} more waiting"),
        (w, n) => format!("{w} \u{b7} {n} more waiting"),
    }
}

/// A card's text into the window (a new card).
pub(crate) fn fill(w: &CardWindow, card: &CardModel) {
    w.set_mood(slint_mood(card.mood));
    w.set_heading(card.title.as_str().into());
    w.set_has_verdict(!card.verdict.is_empty());
    // A notice ("Claude needs you", a permission prompt) is plain text: an address in it (one Claude wants to fetch)
    // is no link, so a click on it closes the notice as any click does.
    w.set_verdict(match card.kind {
        CardKind::Notice => slint::StyledText::from_plain_text(&card.verdict),
        _ => styled(&card.verdict),
    });
    w.set_link_hint(SharedString::default());
    // A cell may be a link to a page (`show_card`'s cells are markdown).
    w.set_table(ModelRc::new(VecModel::from(
        card.table
            .iter()
            .map(|r| CardRow {
                cells: cells(&r.iter().map(|c| card_body::cell(c)).collect::<Vec<_>>()),
            })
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
    w.set_of_chat(of_chat(card));
    w.set_other_n(other_number(card).map_or(0, |n| n as i32));
    w.set_action(card.action_label().unwrap_or_default().into());
    // What was typed for the question before it.
    w.set_other_text(SharedString::default());
}

/// The card's callbacks and its window's focus. Each callback of a click claims it at once (`claim`), so the release
/// it came from does not close the card as well.
fn wire_card(w: &CardWindow, win: WinId) {
    w.on_dismiss(move || with_win(win, |c| c.close_card(true)));
    w.on_clicked(move || {
        claim();
        with_win(win, Ctl::card_clicked);
    });
    w.on_read_all(move || {
        claim();
        with_win(win, Ctl::card_read_all);
    });
    w.on_act(move || {
        claim();
        with_win(win, Ctl::card_act);
    });
    w.on_pick(move |n| {
        claim();
        with_win(win, move |c| c.card_pick(usize::try_from(n).unwrap_or(0)));
    });
    // An option takes its click even while picks are off.
    w.on_option_touched(claim);
    w.on_other_chosen(move || {
        claim();
        with_win(win, Ctl::card_other_chosen);
    });
    w.on_link(move |url| {
        claim();
        let url = url.to_string();
        with_win(win, move |c| c.card_link(&url));
    });
    w.on_send_reply(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.card_reply(&t))
    });
    w.on_send_other(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.card_other(&t))
    });
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
    w.window().on_winit_window_event(move |w, ev| {
        crate::scale_guard::follow(w, ev);
        if let WindowEvent::RedrawRequested = ev {
            crate::quick_stamps::card_frame();
        }
        // This runs before Slint handles the event: a release is pending now, and its callbacks (run by Slint right
        // after) claim it; the check waits for the next turn of the loop.
        if let WindowEvent::MouseInput {
            state,
            button: MouseButton::Left,
            ..
        } = ev
        {
            match state {
                ElementState::Pressed => PRESSED.with(|p| p.set(true)),
                ElementState::Released => {
                    if PRESSED.with(|p| p.replace(false)) {
                        click_begins();
                        slint::Timer::single_shot(Duration::ZERO, move || {
                            with_win(win, Ctl::card_release_done);
                        });
                    }
                }
            }
        }
        if let WindowEvent::CursorLeft { .. } = ev {
            PRESSED.with(|p| p.set(false));
        }
        if let WindowEvent::Focused(has) = ev {
            let has = *has;
            with_win(win, move |c| c.card_focused(has));
        }
        slint::winit_030::EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_glue::{CardAction, Question, QuestionOption};

    /// Review of PR 190: a reply half typed to one agent showed in the next agent's card.
    #[test]
    fn a_half_typed_reply_stays_with_its_agent() {
        let mut d = ReplyDrafts::default();
        assert_eq!(d.turn_to(Some(1), ""), "");
        assert_eq!(d.turn_to(Some(2), "for one"), "");
        // A refusal's card between, and a text for the second agent.
        assert_eq!(d.turn_to(None, "for two"), "");
        assert_eq!(d.turn_to(Some(1), ""), "for one");
        // A newer card of the same agent keeps it; once sent it is gone.
        assert_eq!(d.turn_to(Some(1), "for one, more"), "for one, more");
        assert_eq!(d.turn_to(Some(2), ""), "for two");
        assert_eq!(d.turn_to(Some(1), ""), "");
    }

    #[test]
    fn the_foot_says_whose_card_and_how_many_wait() {
        assert_eq!(card_foot("", 0), "");
        assert_eq!(card_foot("Claude 2", 0), "Claude 2");
        assert_eq!(card_foot("", 2), "2 more waiting");
        assert_eq!(card_foot("Claude", 1), "Claude \u{b7} 1 more waiting");
    }

    fn question(n: usize, multi: bool) -> CardModel {
        CardModel {
            kind: CardKind::Question,
            mood: Mood::Happy,
            title: "Which?".into(),
            verdict: String::new(),
            start_name: "Claude".into(),
            from: None,
            to: None,
            blocking: false,
            ask: String::new(),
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

    /// Max, 2026-12-09: "dont have a x to close button". A click on the card closes it instead.
    #[test]
    fn the_card_has_no_close_button() {
        let ui = include_str!("../ui/card.slint");
        assert!(!ui.contains("IconButton") && !ui.contains("Glyphs.close"));
        assert!(ui.contains("clicked => { root.clicked(); }"));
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

    /// Max, 2026-12-09: "not time based". Nothing of a time is left in the card.
    #[test]
    fn no_card_goes_by_time() {
        let src = include_str!("card_glue.rs");
        let code = src.split("#[cfg(test)]").next().unwrap_or_default();
        for gone in ["card_life", "close_s", "idle_since", "time_up"] {
            assert!(!code.contains(gone), "{gone}");
        }
        let settings = include_str!("../ui/settings.slint");
        assert!(!settings.contains("Close reply cards after"));
        assert!(!settings.contains("card-close"));
    }

    /// A press in the main window (the page or the chrome) closes a card; one on the card, with another app in front,
    /// outside the window, or a button held since before, does not.
    #[test]
    fn a_click_in_the_main_window_closes_a_card() {
        let win = Some((100, 50, 800, 600));
        // The page and the chrome (the top row) alike.
        assert!(window_click(true, false, true, Some((500, 400)), win));
        assert!(window_click(true, false, true, Some((120, 55)), win));
        // Over the card, a held button, another app in front, outside the window, no pointer, no window.
        assert!(!window_click(true, true, true, Some((500, 400)), win));
        assert!(!window_click(false, false, true, Some((500, 400)), win));
        assert!(!window_click(true, false, false, Some((500, 400)), win));
        assert!(!window_click(true, false, true, Some((950, 400)), win));
        assert!(!window_click(true, false, true, None, win));
        assert!(!window_click(true, false, true, Some((500, 400)), None));
    }

    /// A press between two looks: a quick click or a tap that is down and up again before the next tick is still a
    /// press (Windows' "pressed since" bit); a button held across ticks is one press, not one per tick.
    #[test]
    fn a_click_between_two_ticks_is_still_a_press() {
        // Up at both looks, pressed and let go between them.
        assert!(new_press(false, false, true));
        // Down now, up before: a press, with or without the bit (another reader may have taken it).
        assert!(new_press(true, false, false));
        assert!(new_press(true, false, true));
        // Held since the last look, nothing new.
        assert!(!new_press(true, true, false));
        // Let go and pressed again between two looks while it seemed held.
        assert!(new_press(true, true, true));
        // Up, nothing since.
        assert!(!new_press(false, true, false));
        assert!(!new_press(false, false, false));
        let win = Some((100, 50, 800, 600));
        assert!(window_click(
            new_press(false, false, true),
            false,
            true,
            Some((500, 400)),
            win
        ));
    }

    /// A release on the card is pending until Slint's callbacks for it ran: a link, a button or an option takes it
    /// (the card stays), else it closes the card.
    #[test]
    fn a_click_a_link_takes_does_not_close_the_card() {
        // Nothing took it: the card goes.
        click_begins();
        assert!(click_untaken());
        // A link (or a button, or an option) took it: the card stays.
        click_begins();
        claim();
        assert!(!click_untaken());
        // Over: a claim with no click under way changes nothing, and the next click starts over.
        claim();
        assert!(!click_untaken());
        click_begins();
        assert!(click_untaken());
    }

    /// Every link, button and option of `card.slint` reaches its callback, so it claims its click.
    #[test]
    fn the_card_s_links_and_options_have_their_callbacks() {
        let ui = include_str!("../ui/card.slint");
        assert!(ui.matches("link-clicked(l) => { root.link(l); }").count() >= 2);
        assert!(ui.contains("touched => { root.option-touched(); }"));
        assert!(ui.contains("mouse-cursor: root.cell.link != \"\" ? pointer : default;"));
    }

    #[test]
    fn a_point_is_inside_a_box_up_to_its_far_edges() {
        assert!(inside((10, 10), (10, 10, 5, 5)));
        assert!(inside((14, 14), (10, 10, 5, 5)));
        assert!(!inside((15, 10), (10, 10, 5, 5)));
        assert!(!inside((9, 12), (10, 10, 5, 5)));
    }
}
