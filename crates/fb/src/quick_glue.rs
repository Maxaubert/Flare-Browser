//! The window's side of the quick message bar (docs/quick-message.md 2.1 and 2.2): the bar's keys and motions out, the
//! send into the terminal's AI session with the panel closed (`quick_send.rs` has the gates), the Enter apart, the
//! text held while a session starts, and the card a refused send asks for.
//!
//! The cards are drawn by the corner card window (`card_glue.rs`) from [`QuickUi::card`]: [`Ctl::show_card`] puts one there,
//! and every change of it ends in `Ctl::sync_card`. The card's one button runs [`Ctl::card_action`].

use std::time::{Duration, Instant};

use crate::quick_send::{self, Refusal, SessionFacts, Verdict};
use crate::shell::{self, UiAct};
use crate::term::StartCmd;
use crate::{AppWindow, Ctl, with_ctl};

/// How long the bar's fade out takes (its 160 ms motion and a frame).
const QUICK_FADE: Duration = Duration::from_millis(180);
/// How long its pinch to a dot takes (its 360 ms motion and a frame).
const QUICK_PINCH: Duration = Duration::from_millis(380);
/// The pinch with "Queued" under the dot: the label's 1 s beat.
const QUICK_PINCH_LABEL: Duration = Duration::from_millis(1020);
/// The texts written the e2e state keeps.
const SENT_KEPT: usize = 8;

/// A reply's mood on a card (the faces of `faces.slint`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Happy,
    Excited,
    Sad,
    Lots,
}

impl Mood {
    pub fn word(self) -> &'static str {
        match self {
            Mood::Happy => "happy",
            Mood::Excited => "excited",
            Mood::Sad => "sad",
            Mood::Lots => "lots",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Some(match w {
            "happy" => Mood::Happy,
            "excited" => Mood::Excited,
            "sad" => Mood::Sad,
            "lots" => Mood::Lots,
            _ => return None,
        })
    }
}

/// What a card is: a reply (gist, and its body for Read all), a question of Claude's, or a short notice (a refused
/// send, a prompt that waits for the person).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    Reply,
    Question,
    Notice,
}

impl CardKind {
    pub fn word(self) -> &'static str {
        match self {
            CardKind::Reply => "reply",
            CardKind::Question => "question",
            CardKind::Notice => "notice",
        }
    }
}

/// One option of a question: its number in Claude's picker (from 1), label, description, and whether Claude
/// recommends it (its label ended in "(Recommended)": the card says "Suggested").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub n: usize,
    pub label: String,
    pub description: String,
    pub suggested: bool,
}

/// One question of Claude's (`AskUserQuestion`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    pub header: String,
    pub multi: bool,
    pub options: Vec<QuestionOption>,
}

/// A card's one button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAction {
    /// The terminal panel opens (a prompt waits there).
    OpenTerminal,
    /// `claude` is typed into the terminal's shell, then the refused text is sent once it is ready.
    StartClaude,
}

impl CardAction {
    pub fn label(self) -> &'static str {
        match self {
            CardAction::OpenTerminal => "Open terminal",
            CardAction::StartClaude => "Start Claude",
        }
    }
}

/// A card for the corner card window: the face, a short title, a one or two line verdict, a small table, the body for
/// Read all, the questions of a question card, and its button. All text in it is cleaned (`helper::clean_text`,
/// `helper::clean_body`) before it gets here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardModel {
    pub kind: CardKind,
    pub mood: Mood,
    pub title: String,
    pub verdict: String,
    pub table: Vec<Vec<String>>,
    pub body: Option<String>,
    pub questions: Vec<Question>,
    pub action: Option<CardAction>,
    /// It waits for an answer (a refused send, "Claude needs you", a question): never closed by its time. A reply,
    /// even one with a button, goes by itself.
    pub waits: bool,
}

impl CardModel {
    /// A notice: a face, a title, a verdict and one button; it `waits` for an answer or goes by its time.
    fn notice(
        mood: Mood,
        title: &str,
        verdict: &str,
        action: Option<CardAction>,
        waits: bool,
    ) -> Self {
        CardModel {
            kind: CardKind::Notice,
            mood,
            title: title.into(),
            verdict: verdict.into(),
            table: Vec::new(),
            body: None,
            questions: Vec::new(),
            action,
            waits,
        }
    }

    /// The sad card of a refused send (docs/quick-message.md 2.1).
    pub fn refused(why: Refusal) -> Self {
        match why {
            Refusal::Waiting => Self::notice(
                Mood::Sad,
                "Claude is waiting for you",
                "A question or a permission prompt is open in the terminal. Your message was not sent.",
                Some(CardAction::OpenTerminal),
                true,
            ),
            Refusal::NotRunning => Self::notice(
                Mood::Sad,
                "Claude is not running",
                "The terminal has only a shell, so your message was not sent there.",
                Some(CardAction::StartClaude),
                true,
            ),
            Refusal::NotLinked => Self::notice(
                Mood::Sad,
                "Claude is not connected",
                "Another program runs in the terminal, or Claude was started without Flare Browser. Your message was \
                 not sent.",
                Some(CardAction::OpenTerminal),
                true,
            ),
        }
    }

    /// A prompt in the terminal waits for the person (a permission prompt): the panel is hidden, so the turn would
    /// hang unseen.
    pub fn needs_you(message: &str) -> Self {
        let verdict = if message.is_empty() {
            "A prompt in the terminal waits for your answer."
        } else {
            message
        };
        Self::notice(
            Mood::Sad,
            "Claude needs you",
            verdict,
            Some(CardAction::OpenTerminal),
            true,
        )
    }

    /// The reply card `show_card` asked for, from its request (checked and cleaned again here: the pipe is the
    /// boundary).
    pub fn from_card(params: &serde_json::Value) -> Result<Self, String> {
        let p = crate::helper::card_params(params)?;
        let mood = p["mood"]
            .as_str()
            .and_then(Mood::from_word)
            .unwrap_or(Mood::Happy);
        let table = p["table"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                row.as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| c.as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .collect();
        Ok(CardModel {
            kind: CardKind::Reply,
            mood,
            title: p["title"].as_str().unwrap_or_default().to_string(),
            verdict: p["verdict"].as_str().unwrap_or_default().to_string(),
            table,
            body: p["body"].as_str().map(str::to_string),
            questions: Vec::new(),
            action: None,
            waits: false,
        })
    }

    /// The card of a turn from the bar that ended with no `show_card` (an older session, or Claude forgot): Claude's
    /// last message, its first line as the title, the next as the verdict, all after the first line as the body for
    /// Read all. With no message, the card says the reply is in the terminal.
    pub fn from_reply(message: &str) -> Self {
        let message = crate::helper::clean_body(message, crate::helper::CARD_BODY_MAX);
        let mut lines = message.lines().filter(|l| !l.trim().is_empty());
        let Some(first) = lines.next() else {
            return Self::notice(
                Mood::Happy,
                "Claude replied",
                "The reply is in the terminal.",
                Some(CardAction::OpenTerminal),
                false,
            );
        };
        let title =
            match crate::helper::clean_text(plain_line(first), crate::helper::CARD_TITLE_MAX) {
                t if t.is_empty() => "Claude replied".to_string(),
                t => t,
            };
        let verdict = lines
            .next()
            .map(|l| crate::helper::clean_text(plain_line(l), crate::helper::CARD_VERDICT_MAX))
            .unwrap_or_default();
        let rest = message
            .split_once('\n')
            .map(|(_, r)| r.trim())
            .unwrap_or_default();
        CardModel {
            kind: CardKind::Reply,
            mood: Mood::Happy,
            title,
            verdict,
            table: Vec::new(),
            body: (!rest.is_empty()).then(|| rest.to_string()),
            questions: Vec::new(),
            action: None,
            waits: false,
        }
    }

    /// The question card, from the question hook's request (read again through `helper::question_params`).
    pub fn question(params: &serde_json::Value) -> Option<Self> {
        let p = crate::helper::question_params(&serde_json::json!({ "tool_input": params }))?;
        let questions: Vec<Question> = p["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|q| Question {
                text: q["question"].as_str().unwrap_or_default().to_string(),
                header: q["header"].as_str().unwrap_or_default().to_string(),
                multi: q["multi"] == true,
                options: q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| QuestionOption {
                        n: o["n"].as_u64().unwrap_or(0) as usize,
                        label: o["label"].as_str().unwrap_or_default().to_string(),
                        description: o["description"].as_str().unwrap_or_default().to_string(),
                        suggested: o["suggested"] == true,
                    })
                    .collect(),
            })
            .collect();
        let title = questions
            .first()
            .map(|q| q.text.clone())
            .unwrap_or_default();
        Some(CardModel {
            kind: CardKind::Question,
            mood: Mood::Happy,
            title,
            verdict: String::new(),
            table: Vec::new(),
            body: None,
            questions,
            action: Some(CardAction::OpenTerminal),
            waits: true,
        })
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": self.kind.word(),
            "mood": self.mood.word(),
            "title": self.title,
            "verdict": self.verdict,
            "table": self.table,
            "body": self.body,
            "questions": self.questions.iter().map(|q| serde_json::json!({
                "question": q.text,
                "header": q.header,
                "multi": q.multi,
                "options": q.options.iter().map(|o| serde_json::json!({
                    "n": o.n,
                    "label": o.label,
                    "description": o.description,
                    "suggested": o.suggested,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "action": self.action.map(CardAction::label),
        })
    }
}

/// The notification hook's `params` say Claude is idle at its prompt: no turn runs (an interrupted one has no stop
/// hook) and no menu waits.
fn ends_turn(params: &serde_json::Value) -> bool {
    params["kind"] == "idle_prompt"
}

/// A markdown line as plain text for a title or verdict: its heading, quote or list mark and its bold marks gone.
fn plain_line(l: &str) -> &str {
    l.trim()
        .trim_start_matches(['#', '>', '-', '*', '+'])
        .trim_start()
        .trim_end_matches(['*', '_'])
        .trim_start_matches(['*', '_'])
}

/// A text held until its session is ready.
struct Held {
    text: String,
    since: Instant,
}

/// The quick message bar's part of the controller.
pub struct QuickUi {
    /// The bar's motion out: its end brings the live page back.
    timer: slint::Timer,
    /// The Enter after a paste, and the tab it goes to.
    enter_timer: slint::Timer,
    enter_for: Option<u64>,
    held: Option<Held>,
    /// The text of the last refused send, for the card's "Start Claude".
    refused: Option<String>,
    /// A permission prompt or a question menu waits in the terminal (set by the helper's hooks). Cleared late, never
    /// early: by the question's answer, the next prompt, the turn's end or the shell's end (a stale flag costs one
    /// refused send; an early clear would paste the text into the menu).
    pub waiting: bool,
    /// The texts the bar wrote, waiting for their prompt hook's match (docs/quick-message.md 2.3).
    bar: crate::helper::BarSends,
    /// The turn under way came from the bar, and whether its `show_card` came.
    pub bar_turn: bool,
    carded: bool,
    /// The last card asked for (the card window shows it, plan step 8).
    pub card: Option<CardModel>,
    /// The last texts written, oldest first, and the cards asked for (e2e).
    sent: Vec<String>,
    /// How many cards were asked for: the card window starts a new one when it changes.
    pub cards: u64,
    /// The field lost the keys: what happened is read when this ends ([`Ctl::quick_blur_settled`]); the open bar's
    /// watch.
    blur_timer: slint::Timer,
    watch_timer: slint::Timer,
    /// Take-backs in a row that did not give the field the keys, and how often it lost them in all (e2e).
    take_backs: u32,
    blurs: u64,
    /// How long the last open took to show (`quick_stamps`).
    pub stamps: crate::quick_stamps::Stamps,
}

impl QuickUi {
    pub fn new() -> Self {
        Self {
            timer: slint::Timer::default(),
            enter_timer: slint::Timer::default(),
            enter_for: None,
            held: None,
            refused: None,
            waiting: false,
            bar: crate::helper::BarSends::default(),
            bar_turn: false,
            carded: false,
            card: None,
            sent: Vec::new(),
            cards: 0,
            blur_timer: slint::Timer::default(),
            watch_timer: slint::Timer::default(),
            take_backs: 0,
            blurs: 0,
            stamps: crate::quick_stamps::Stamps::new("quick bar"),
        }
    }

    /// A turn began (the prompt hook, `prompt` its key when the hook had one): whether the bar wrote its prompt. No
    /// menu waits once a prompt was submitted.
    fn turn_start(&mut self, prompt: Option<&str>, now: Instant) -> bool {
        self.waiting = false;
        self.bar_turn = self.bar.take(prompt, now);
        self.carded = false;
        self.bar_turn
    }

    /// A turn ended (the stop hook's `params`): a turn from the bar that showed no card gets one from Claude's last
    /// message. A stop of a turn a stop hook continued (`again`) makes no card.
    fn turn_stop(&mut self, params: &serde_json::Value) -> Option<CardModel> {
        let card = (self.bar_turn && !self.carded && params["again"] != true)
            .then(|| CardModel::from_reply(params["message"].as_str().unwrap_or_default()));
        self.waiting = false;
        self.bar_turn = false;
        self.carded = false;
        // The texts queued behind this turn become prompts now.
        self.bar.stopped(Instant::now());
        card
    }

    /// The card in the corner is a question.
    fn asking(&self) -> bool {
        self.card
            .as_ref()
            .is_some_and(|c| c.kind == CardKind::Question)
    }

    /// Claude asks (`phase` "open": a menu waits in the terminal, the question card shows) or its question was
    /// answered (`phase` "done": the question card goes).
    fn question(&mut self, params: &serde_json::Value) -> Result<Option<CardModel>, String> {
        match params["phase"].as_str() {
            Some("open") => {
                let card = CardModel::question(params).ok_or("give questions")?;
                self.waiting = true;
                Ok(Some(card))
            }
            Some("done") => {
                self.waiting = false;
                if self.asking() {
                    self.card = None;
                }
                Ok(None)
            }
            _ => Err("phase is open or done".to_string()),
        }
    }

    /// Claude Code's notification: a permission prompt or a dialog waits in the terminal, so a send is refused until
    /// it is answered, and the card says so (not over a question card, which says it already). The permission hook's
    /// notice comes at once and sets the wait with no card (the notification's card follows if nobody answers). Claude
    /// idle after its reply means no menu is open: the wait ends, with no card (an interrupted turn has no stop hook,
    /// so this ends a wait it left). Other kinds change nothing.
    fn notice(&mut self, params: &serde_json::Value) -> Option<CardModel> {
        let kind = params["kind"].as_str().unwrap_or_default();
        if ends_turn(params) {
            self.waiting = false;
            // A turn that ended with no stop hook: the texts queued behind it are due now.
            self.bar.stopped(Instant::now());
            return None;
        }
        if kind == crate::helper::PERMISSION_ASKED {
            self.waiting = true;
            return None;
        }
        if !waits_for_you(kind) {
            return None;
        }
        self.waiting = true;
        if self.asking() {
            return None;
        }
        let message = crate::helper::clean_text(
            params["message"].as_str().unwrap_or_default(),
            crate::helper::CARD_VERDICT_MAX,
        );
        Some(CardModel::needs_you(&message))
    }

    /// The person pressed Escape in the terminal: Claude Code closes a menu with it and stops a turn, and an
    /// interrupted turn runs no stop hook. So no menu waits and the turn is no bar turn any more.
    pub fn escaped(&mut self) {
        self.waiting = false;
        self.bar_turn = false;
        self.carded = false;
        self.bar.stopped(Instant::now());
    }

    /// The session's shell ended: no turn runs and no menu waits.
    pub fn session_ended(&mut self) {
        self.waiting = false;
        self.bar_turn = false;
        self.carded = false;
    }

    /// A text waits for its session.
    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// The e2e state's part.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "sent": self.sent,
            "held": self.held.as_ref().map(|h| h.text.clone()),
            "waiting": self.waiting,
            "bar_turn": self.bar_turn,
            "bar_sends": self.bar.len(),
            "card": self.card.as_ref().map(CardModel::to_json),
            "cards": self.cards,
        })
    }
}

/// What a send did, for the bar's way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// Written; `queued`: a turn runs, so the AI takes it after.
    Now { queued: bool },
    /// Held until the session is ready.
    Held,
    /// Not written: a card says why.
    Refused,
}

impl Ctl {
    /// Ctrl+Space: the bar shows (it draws once the still covers the page) and its empty field takes the keys.
    /// `fresh`: it was closed; else it was open, and its text stays.
    pub(crate) fn focus_quick(&mut self, fresh: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.real_focus {
            // SAFETY: SetFocus on our own live window, from its own thread.
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd as *mut _);
            }
        }
        if fresh {
            self.quick.stamps.start(std::time::Instant::now());
            self.quick.take_backs = 0;
            self.quick_watch_start();
            // A pinch still under way ends: the bar opens whole.
            self.quick.timer.stop();
            app.set_quick_sent(false);
            app.set_quick_label("".into());
        }
        app.set_quick_open(true);
        if fresh {
            app.invoke_focus_quick();
        } else {
            app.invoke_refocus_quick();
        }
    }

    /// Notes how far the bar's open has come (`quick_stamps`): the still came, the view hid, nothing covers the page
    /// area any more, the main window's next frame. Called at each sync, at the cover's end and on the tick.
    pub(crate) fn stamp_bar(&mut self) {
        if !self.quick.stamps.running() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let now = std::time::Instant::now();
        let still = self.shell.still().0.is_some();
        let show_still = app.get_show_still();
        // The still's own time, from its ask (made in the same turn as the key's open) to its arrival.
        let still_ms = self.shell.still_times().last().map(|t| t.0);
        let s = &mut self.quick.stamps;
        if still {
            match still_ms {
                Some(ms) => s.mark_ms("still", ms),
                None => s.mark("still", now),
            }
        }
        if show_still {
            s.mark("hidden", now);
        }
        if show_still && self.cover.is_none() && !s.has("unveiled") {
            if self.e2e {
                // A parked window draws only for a shot: its frame is no measure.
                s.end("unveiled", now);
                return;
            }
            s.mark("unveiled", now);
            crate::quick_stamps::wait_main_frame();
        }
        if s.has("unveiled")
            && let Some(at) = crate::quick_stamps::take_main_frame()
        {
            s.end("frame", at);
        }
        s.give_up(now);
    }

    /// Escape or a click outside the bar.
    fn quick_close(&mut self) {
        let acts = self.shell.close_quick(self.omni_fade());
        if self.shell.quick() == shell::Omni::Closing {
            self.quick_motion_out(false, false);
        }
        self.apply(acts);
    }

    /// Enter in the bar: the text is sent (or held, or refused with a card) first, then the bar leaves by the way
    /// that tells which: a pinch to a dot when it went or waits ("Queued" under the dot when the AI is busy or the
    /// session is starting), a plain fade when it was refused.
    fn quick_submit(&mut self, text: &str) {
        let acts = self.shell.submit_quick(text, self.omni_fade());
        let mut rest = Vec::new();
        let mut sent = None;
        for act in acts {
            match act {
                UiAct::QuickSend(t) => sent = Some(self.quick_send(&t)),
                a => rest.push(a),
            }
        }
        if self.shell.quick() == shell::Omni::Closing {
            let pinch = matches!(sent, Some(Sent::Now { .. } | Sent::Held));
            let queued = matches!(sent, Some(Sent::Now { queued: true } | Sent::Held));
            self.quick_motion_out(pinch, queued);
        }
        self.apply(rest);
    }

    /// The bar's motion out over the still, and the timer that brings the live page back at its end. One timer,
    /// started again by each close: a reopen and a close within the motion leave only the last motion's end.
    fn quick_motion_out(&mut self, pinch: bool, queued: bool) {
        if let Some(app) = self.app.upgrade() {
            app.set_quick_label(if queued { "Queued" } else { "" }.into());
            app.set_quick_sent(pinch);
        }
        let wait = match (pinch, queued) {
            (false, _) => QUICK_FADE,
            (true, false) => QUICK_PINCH,
            (true, true) => QUICK_PINCH_LABEL,
        };
        self.quick
            .timer
            .start(slint::TimerMode::SingleShot, wait, || {
                with_ctl(Ctl::quick_faded)
            });
    }

    /// The bar's motion out is over. When another control took the keys meanwhile, it keeps them.
    fn quick_faded(&mut self) {
        let mut acts = self.shell.finish_quick();
        let taken = self.app.upgrade().is_some_and(|app| {
            app.get_address_focused()
                || app.get_find_focused()
                || app.get_term_focused()
                || app.get_downloads_focused()
                || app.get_shield_focused()
                || app.get_extensions_focused()
                || app.get_settings_focused()
                || app.get_omni_focused()
        });
        if taken {
            acts.clear();
        }
        self.apply(acts);
    }

    /// The bar's field lost the keys while it was open. With no real focus (the e2e's parked window, which has no keys
    /// to give back) the bar closes at once. Else what happened is read a moment later ([`Ctl::quick_blur_settled`]):
    /// the window's own focus messages (its activation, the input method's context) can take the field's focus away
    /// and give it back as they settle, with the keys never leaving the window.
    fn quick_blurred(&mut self) {
        self.quick.blurs += 1;
        if !self.real_focus {
            self.quick_close();
            return;
        }
        self.quick
            .blur_timer
            .start(slint::TimerMode::SingleShot, BLUR_SETTLE, || {
                with_ctl(Ctl::quick_blur_settled)
            });
    }

    /// Starts the open bar's watch (real focus only): every [`QUICK_WATCH`] it looks whether its field still has the
    /// keys, as the field's focus can go and come back faster than its change is told. It stops when the bar closes.
    fn quick_watch_start(&mut self) {
        if !self.real_focus {
            return;
        }
        self.quick
            .watch_timer
            .start(slint::TimerMode::Repeated, QUICK_WATCH, || {
                with_ctl(|c| {
                    if c.shell.quick() == shell::Omni::Open {
                        c.quick_blur_settled();
                    } else {
                        c.quick.watch_timer.stop();
                    }
                })
            });
    }

    /// Where the bar field's keys went. It has them: nothing to do. Another control of the window took them (the
    /// address field, the terminal, a page of the window's own, the toolbar's popup): the bar closes. The whole window
    /// lost them to another app: the bar stays, as the centered bar does. Else nobody chose to take them (they are in
    /// the window itself, or in the page's view, which the bar covers and no click can reach; a page's script can focus
    /// its own field): the field takes them back. The watch looks again; [`TAKE_BACKS`] in a row that did not give the
    /// field the keys close the bar.
    fn quick_blur_settled(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.shell.quick() != shell::Omni::Open {
            return;
        }
        if app.get_quick_focused() {
            // The field has the keys (again): a page that takes them now and then is answered each time.
            self.quick.take_backs = 0;
            return;
        }
        // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
        let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        if front as isize != self.hwnd {
            return;
        }
        let other = app.get_address_focused()
            || app.get_find_focused()
            || app.get_term_focused()
            || app.get_downloads_focused()
            || app.get_shield_focused()
            || app.get_extensions_focused()
            || app.get_settings_focused()
            || app.get_omni_focused()
            || self.shell.ext_popup().is_some();
        let keys_at = fb_win::page_key::focused_class();
        if other || self.quick.take_backs >= TAKE_BACKS {
            log::info!(
                "the quick bar closes: its field lost the keys (another control has them: {other}, the keys at {keys_at:?})"
            );
            self.quick_close();
            return;
        }
        self.quick.take_backs += 1;
        log::info!(
            "the quick bar's field lost the keys to nobody (the keys at {keys_at:?}): taken back"
        );
        self.focus_quick(false);
    }
    /// What the gates see now.
    pub(crate) fn quick_facts(&self) -> (quick_send::TabFacts, SessionFacts) {
        let tab = self
            .term
            .panel
            .as_ref()
            .map(crate::term::Panel::send_facts)
            .unwrap_or_default();
        let session = SessionFacts {
            waiting: self.quick.waiting,
            busy: self.helper.turn_on,
        };
        (tab, session)
    }

    /// What a send with no session starts: `claude`, whatever new terminal tabs start with. Under the e2e only the
    /// test's own stand-in (its "New terminal tabs start with" command), never the person's real tool; none when
    /// it set none.
    fn quick_start_cmd(&self) -> Option<StartCmd> {
        if self.e2e {
            return self.term.prefs.start_cmd();
        }
        Some(StartCmd {
            bytes: quick_send::START_COMMAND.to_vec(),
            name: Some(quick_send::START_NAME.to_string()),
        })
    }

    /// The bar's text to the terminal's AI session, through the gates: written now, held while a session starts
    /// (one is started hidden when there is none), or refused with a card.
    pub(crate) fn quick_send(&mut self, text: &str) -> Sent {
        let (tab, session) = self.quick_facts();
        match quick_send::decide(&tab, &session) {
            Verdict::Send { queued } => {
                if self.quick_write(text) {
                    Sent::Now { queued }
                } else {
                    self.quick_refuse(Refusal::NotRunning, text);
                    Sent::Refused
                }
            }
            Verdict::Start => {
                let started = self
                    .quick_start_cmd()
                    .is_some_and(|start| self.start_terminal_hidden(start));
                if started {
                    self.quick_hold(text);
                    Sent::Held
                } else {
                    self.quick_refuse(Refusal::NotRunning, text);
                    Sent::Refused
                }
            }
            Verdict::Hold => {
                self.quick_hold(text);
                Sent::Held
            }
            Verdict::Refuse(why) => {
                self.quick_refuse(why, text);
                Sent::Refused
            }
        }
    }

    /// Writes the text as one paste into the tab in front, and Enter apart a moment later (from a timer, never a wait
    /// here). False when the tab could not take it.
    fn quick_write(&mut self, text: &str) -> bool {
        // An Enter still due from a send a moment ago goes first, so the two texts stay apart.
        if let Some(id) = self.quick.enter_for.take() {
            self.quick.enter_timer.stop();
            self.quick_enter(id);
        }
        let Some(id) = self.term.panel.as_mut().and_then(|p| p.send_text(text)) else {
            return false;
        };
        // Its prompt hook will say the turn came from the bar (the note asks for the card).
        self.quick
            .bar
            .sent(text, Instant::now(), self.helper.turn_on);
        self.quick.sent.push(text.to_string());
        if self.quick.sent.len() > SENT_KEPT {
            self.quick.sent.remove(0);
        }
        self.quick.enter_for = Some(id);
        self.quick.enter_timer.start(
            slint::TimerMode::SingleShot,
            quick_send::ENTER_AFTER,
            || {
                with_ctl(|c| {
                    if let Some(id) = c.quick.enter_for.take() {
                        c.quick_enter(id);
                    }
                })
            },
        );
        true
    }

    /// The Enter after a paste, into the tab it went to (if that tab is still there and its shell has not ended).
    fn quick_enter(&mut self, id: u64) {
        let written = self.term.panel.as_ref().is_some_and(|p| p.send_enter(id));
        if !written {
            log::info!("the quick message's Enter found no tab {id}");
        }
    }

    /// Holds the text until its session is ready. A second text while one is held joins it (a blank line between):
    /// both go as one message, none is lost; the wait goes on from the first.
    fn quick_hold(&mut self, text: &str) {
        let held = match self.quick.held.take() {
            Some(old) => Held {
                text: join_held(&old.text, text),
                since: old.since,
            },
            None => Held {
                text: text.to_string(),
                since: Instant::now(),
            },
        };
        self.quick.held = Some(held);
        self.set_tick_rate();
        self.write_state();
    }

    /// The terminal's tick: a held text goes once its session is ready, or gives up with a card.
    pub(crate) fn quick_hold_tick(&mut self) {
        let Some(since) = self.quick.held.as_ref().map(|h| h.since) else {
            return;
        };
        let (tab, session) = self.quick_facts();
        match quick_send::held(&tab, &session, since.elapsed()) {
            Verdict::Hold | Verdict::Start => {}
            Verdict::Send { .. } => {
                if let Some(h) = self.quick.held.take() {
                    if !self.quick_write(&h.text) {
                        self.quick_refuse(Refusal::NotRunning, &h.text);
                    }
                    self.write_state();
                }
            }
            Verdict::Refuse(why) => {
                if let Some(h) = self.quick.held.take() {
                    self.quick_refuse(why, &h.text);
                }
            }
        }
    }

    /// The text was not sent: the card says why, and keeps the text for its "Start Claude".
    fn quick_refuse(&mut self, why: Refusal, text: &str) {
        log::info!("a quick message was not sent: {why:?}");
        self.quick.refused = Some(text.to_string());
        self.show_card(CardModel::refused(why));
    }

    /// A card for the corner, in place of the one there (the card window shows it as a gist).
    pub(crate) fn show_card(&mut self, card: CardModel) {
        log::info!("card: {} ({})", card.title, card.mood.word());
        self.quick.card = Some(card);
        self.quick.cards += 1;
        self.sync_card();
        self.write_state();
    }

    /// A turn of Claude's began (the prompt hook): whether its prompt is one the bar wrote (`prompt`: its key, when
    /// the hook had one). No menu waits once a prompt was submitted.
    pub(crate) fn quick_turn_start(&mut self, prompt: Option<&str>) -> bool {
        let quick = self.quick.turn_start(prompt, Instant::now());
        self.write_state();
        quick
    }

    /// A turn of Claude's ended (the stop hook's `params`): see [`QuickUi::turn_stop`].
    pub(crate) fn quick_turn_stop(&mut self, params: &serde_json::Value) {
        match self.quick.turn_stop(params) {
            Some(c) => self.show_card(c),
            None => self.write_state(),
        }
    }

    /// The helper's `card` request (`show_card`): the reply card.
    pub(crate) fn helper_card(&mut self, params: &serde_json::Value) -> Result<(), String> {
        let card = CardModel::from_card(params)?;
        self.quick.carded = true;
        self.show_card(card);
        Ok(())
    }

    /// The helper's `question` request: see [`QuickUi::question`].
    pub(crate) fn helper_question(&mut self, params: &serde_json::Value) -> Result<(), String> {
        match self.quick.question(params)? {
            Some(c) => self.show_card(c),
            None => {
                self.sync_card();
                self.write_state();
            }
        }
        Ok(())
    }

    /// The helper's `session` request: its MCP server (`pid`), started by a Claude Code session in terminal tab `term`
    /// (its `FB_TERM_ID`), runs. The bar sends to that tab for as long as the process runs.
    pub(crate) fn helper_session(&mut self, params: &serde_json::Value) -> Result<(), String> {
        let (term, pid) = crate::helper::session_params(params).ok_or("give term and pid")?;
        let known = self
            .term
            .panel
            .as_mut()
            .is_some_and(|p| p.ai_started(term, pid));
        if !known {
            return Err("no such terminal tab or process".to_string());
        }
        log::info!("an AI session runs in terminal tab {term}");
        // A text held for this session may go now.
        self.quick_hold_tick();
        self.write_state();
        Ok(())
    }

    /// The helper's `notice` request: see [`QuickUi::notice`].
    pub(crate) fn helper_notice(&mut self, params: &serde_json::Value) {
        if ends_turn(params) {
            // An interrupted turn has no stop hook: Claude idle ends it, so a send is not "Queued" for nothing.
            self.helper.turn_on = false;
        }
        match self.quick.notice(params) {
            Some(c) => self.show_card(c),
            None => self.write_state(),
        }
    }

    /// The card's button.
    pub(crate) fn card_action(&mut self, action: CardAction) {
        self.quick.card = None;
        match action {
            CardAction::OpenTerminal => {
                if !(self.term.panel.is_some() && self.term.dock.open) {
                    self.toggle_terminal();
                }
            }
            CardAction::StartClaude => {
                let (tab, _) = self.quick_facts();
                let started = if tab.tab && !tab.ended && !quick_send::may_type_start(&tab) {
                    // Since the card came, the tool started (or is starting, or a program with bracketed paste
                    // runs): the start command would land in its input box as a prompt. The text waits for it.
                    true
                } else {
                    match self.quick_start_cmd() {
                        Some(start) => {
                            let typed = self
                                .term
                                .panel
                                .as_mut()
                                .is_some_and(|p| p.start_in_front(start.clone()));
                            typed || self.start_terminal_hidden(start)
                        }
                        None => false,
                    }
                };
                match self.quick.refused.take() {
                    Some(text) if started => self.quick_hold(&text),
                    Some(text) => self.quick_refuse(Refusal::NotRunning, &text),
                    None => {}
                }
            }
        }
        self.sync_card();
        self.write_state();
    }

    /// Shows the bar's state at a sync.
    pub(crate) fn show_quick(&self, app: &AppWindow, open: bool) {
        app.set_quick_open(open);
    }

    /// The e2e state's `quick` part: the shell's state, the bar as drawn, and the sends.
    pub(crate) fn quick_json(&self, app: &AppWindow) -> serde_json::Value {
        let mut v = self.quick.json();
        v["state"] = serde_json::json!(match self.shell.quick() {
            shell::Omni::Closed => "closed",
            shell::Omni::Open => "open",
            shell::Omni::Closing => "closing",
        });
        v["drawn"] = serde_json::json!(app.get_quick_drawn());
        v["focused"] = serde_json::json!(app.get_quick_focused());
        v["text"] = serde_json::json!(app.get_quick_text().to_string());
        v["shown"] = serde_json::json!(app.get_quick_shown());
        v["pinched"] = serde_json::json!(app.get_quick_pinched());
        v["sent_motion"] = serde_json::json!(app.get_quick_sent());
        v["label"] = serde_json::json!(app.get_quick_label().to_string());
        v["box"] = serde_json::json!([
            app.get_quick_x(),
            app.get_quick_y(),
            app.get_quick_w(),
            app.get_quick_h()
        ]);
        v["backdrop"] = serde_json::json!(app.get_quick_backdrop());
        v["busy"] = serde_json::json!(self.helper.turn_on);
        // How often the field lost the keys and took them back, and the window that has the keys now.
        v["blurs"] = serde_json::json!(self.quick.blurs);
        v["take_backs"] = serde_json::json!(self.quick.take_backs);
        v["keys_at"] = serde_json::json!(fb_win::page_key::focused_class());
        v["timing"] = self.quick.stamps.json();
        v
    }
}

/// How long after the bar's field lost the keys the window looks where they went.
const BLUR_SETTLE: std::time::Duration = std::time::Duration::from_millis(80);

/// How often the open bar looks whether its field still has the keys.
const QUICK_WATCH: std::time::Duration = std::time::Duration::from_millis(250);

/// How many take-backs in a row that leave the field without the keys close the bar.
const TAKE_BACKS: u32 = 3;

/// The bar's callbacks.
pub fn wire_quick(app: &AppWindow) {
    app.on_quick_submit(|text| {
        let text = text.to_string();
        with_ctl(move |c| c.quick_submit(&text))
    });
    app.on_quick_escape(|| with_ctl(Ctl::quick_close));
    app.on_quick_dismissed(|| with_ctl(Ctl::quick_close));
    app.on_quick_blurred(|| with_ctl(Ctl::quick_blurred));
}

/// The notification kinds that mean a prompt in the terminal waits for the person's answer.
fn waits_for_you(kind: &str) -> bool {
    matches!(
        kind,
        "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog"
    )
}

/// A held text and a new one, as one message (at most [`shell::QUICK_TEXT_MAX`] characters).
fn join_held(old: &str, new: &str) -> String {
    format!("{old}\n\n{new}")
        .chars()
        .take(shell::QUICK_TEXT_MAX)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_held_text_joins_the_first() {
        assert_eq!(join_held("one", "two"), "one\n\ntwo");
        let long = "x".repeat(shell::QUICK_TEXT_MAX);
        assert_eq!(
            join_held(&long, "more").chars().count(),
            shell::QUICK_TEXT_MAX
        );
    }

    #[test]
    fn a_refused_send_s_card_says_why_with_one_button() {
        let c = CardModel::refused(Refusal::Waiting);
        assert_eq!(
            (c.mood, c.title.as_str(), c.action),
            (
                Mood::Sad,
                "Claude is waiting for you",
                Some(CardAction::OpenTerminal)
            )
        );
        let c = CardModel::refused(Refusal::NotRunning);
        assert_eq!(c.title, "Claude is not running");
        assert_eq!(c.action.map(CardAction::label), Some("Start Claude"));
        assert_eq!(c.to_json()["action"], "Start Claude");
        assert_eq!(c.to_json()["kind"], "notice");
        // A program with bracketed paste but no session: nothing is typed into it, the terminal opens.
        let c = CardModel::refused(Refusal::NotLinked);
        assert_eq!(c.title, "Claude is not connected");
        assert_eq!(c.action, Some(CardAction::OpenTerminal));
        // A refused send and "Claude needs you" wait for an answer: never closed by time.
        for why in [Refusal::Waiting, Refusal::NotRunning, Refusal::NotLinked] {
            assert!(CardModel::refused(why).waits);
        }
        assert!(CardModel::needs_you("").waits);
    }

    #[test]
    fn show_card_s_request_becomes_a_reply_card() {
        let c = CardModel::from_card(&serde_json::json!({
            "mood": "excited", "title": "Found\u{200B} it", "verdict": "Kjell, 189 kr.",
            "table": [["Shop", "Price"], ["Kjell", "189 kr"]], "body": "## All\n\n- one"
        }))
        .unwrap();
        assert_eq!(c.kind, CardKind::Reply);
        assert_eq!(c.mood, Mood::Excited);
        assert_eq!(c.title, "Found it");
        assert_eq!(
            c.table,
            vec![vec!["Shop", "Price"], vec!["Kjell", "189 kr"]]
        );
        assert_eq!(c.body.as_deref(), Some("## All\n\n- one"));
        assert_eq!(c.action, None);
        assert!(!c.waits);
        // Checked again in the app: the pipe is the boundary.
        assert!(
            CardModel::from_card(
                &serde_json::json!({"mood": "upset", "title": "t", "verdict": "v"})
            )
            .is_err()
        );
    }

    #[test]
    fn a_turn_with_no_card_gets_one_from_claude_s_last_message() {
        let c = CardModel::from_reply(
            "**Kjell is cheapest**\n\nAt 189 kr, in stock.\n\n| a | b |\n|---|---|\n",
        );
        assert_eq!(c.kind, CardKind::Reply);
        assert_eq!(c.mood, Mood::Happy);
        assert_eq!(c.title, "Kjell is cheapest");
        assert_eq!(c.verdict, "At 189 kr, in stock.");
        assert_eq!(
            c.body.as_deref(),
            Some("At 189 kr, in stock.\n\n| a | b |\n|---|---|")
        );
        // One line only: a title, no body.
        let c = CardModel::from_reply("# Done.");
        assert_eq!(
            (c.title.as_str(), c.verdict.as_str(), c.body),
            ("Done.", "", None)
        );
        // No message: the reply is in the terminal.
        let c = CardModel::from_reply(" \n ");
        assert_eq!(c.title, "Claude replied");
        assert_eq!(c.action, Some(CardAction::OpenTerminal));
        // It is a reply, so it goes by its time even with its button (Max: reply cards go by themselves).
        assert!(!c.waits);
        assert!(!CardModel::from_reply("").waits);
        assert!(!CardModel::from_reply("# Done.").waits);
        // A title of marks only.
        assert_eq!(CardModel::from_reply("---\ntext").title, "Claude replied");
    }

    #[test]
    fn the_bar_s_turn_gets_one_card() {
        let t0 = Instant::now();
        let mut q = QuickUi::new();
        // A prompt the bar did not write: no card at its end.
        assert!(!q.turn_start(Some("typed"), t0));
        assert_eq!(
            q.turn_stop(&serde_json::json!({"phase": "stop", "message": "Hi"})),
            None
        );
        // The bar's prompt with no show_card: the card from the last message.
        q.bar.sent("find a cable", t0, false);
        assert!(q.turn_start(Some(&crate::helper::prompt_key("find a cable")), t0));
        let c = q
            .turn_stop(&serde_json::json!({"phase": "stop", "message": "Kjell, 189 kr."}))
            .unwrap();
        assert_eq!(c.title, "Kjell, 189 kr.");
        assert!(!q.bar_turn);
        // A second stop (a stop hook continued the turn) makes none.
        assert_eq!(
            q.turn_stop(&serde_json::json!({"phase": "stop", "again": true})),
            None
        );
        // The bar's prompt with show_card: no second card.
        q.bar.sent("again", t0, false);
        assert!(q.turn_start(Some("again"), t0));
        q.carded = true;
        assert_eq!(
            q.turn_stop(&serde_json::json!({"phase": "stop", "message": "x"})),
            None
        );
        // A continued turn's stop of a bar turn with no card: none either (the first stop made it).
        q.bar.sent("third", t0, false);
        assert!(q.turn_start(Some("third"), t0));
        assert_eq!(
            q.turn_stop(&serde_json::json!({"phase": "stop", "again": true})),
            None
        );
    }

    #[test]
    fn a_question_or_a_permission_prompt_makes_the_bar_wait() {
        let mut q = QuickUi::new();
        let open = serde_json::json!({"phase": "open", "questions": [
            {"question": "Which?", "header": "Pick", "multi": false, "options": [
                {"n": 1, "label": "A", "description": "", "suggested": true}, {"n": 2, "label": "B"}
            ]}
        ]});
        let card = q.question(&open).unwrap().unwrap();
        assert!(q.waiting);
        assert_eq!(card.kind, CardKind::Question);
        assert_eq!(card.title, "Which?");
        assert_eq!(card.questions[0].options[0].n, 1);
        assert!(card.questions[0].options[0].suggested);
        assert!(!card.questions[0].options[1].suggested);
        assert_eq!(card.to_json()["questions"][0]["options"][1]["label"], "B");
        q.card = Some(card);
        // A permission notification for the same wait does not cover the question card.
        let perm = serde_json::json!({"kind": "permission_prompt", "message": "Claude needs your permission to use Bash"});
        assert_eq!(q.notice(&perm), None);
        assert!(q.waiting);
        // Answered: the question card goes, the bar sends again.
        assert_eq!(q.question(&serde_json::json!({"phase": "done"})), Ok(None));
        assert!(!q.waiting && q.card.is_none());
        assert!(q.question(&serde_json::json!({"phase": "open"})).is_err());
        assert!(q.question(&serde_json::json!({})).is_err());
        // A permission prompt alone: the "Claude needs you" card.
        let c = q.notice(&perm).unwrap();
        assert!(q.waiting);
        assert_eq!(c.title, "Claude needs you");
        assert_eq!(c.verdict, "Claude needs your permission to use Bash");
        assert_eq!(c.action, Some(CardAction::OpenTerminal));
        // The next prompt, the turn's end or the shell's end clears the wait.
        q.turn_start(None, Instant::now());
        assert!(!q.waiting);
        q.notice(&perm);
        q.turn_stop(&serde_json::json!({"phase": "stop"}));
        assert!(!q.waiting);
        q.notice(&perm);
        q.session_ended();
        assert!(!q.waiting);
        // Claude idle after its reply: no wait, no card (a send goes into an idle prompt).
        let idle = serde_json::json!({"kind": "idle_prompt", "message": "Claude is waiting for your input"});
        // It also ends the turn the glue keeps (`helper.turn_on`); the others do not.
        assert!(ends_turn(&idle) && !ends_turn(&perm));
        assert_eq!(q.notice(&idle), None);
        assert!(!q.waiting);
        // An interrupted turn has no stop hook: Claude idle ends the wait it left, with no card, and a long text queued
        // behind it is due now (its paste line is taken for it).
        let pasted = Some("[Pastedtext#1+40lines]");
        q.bar.sent("queued", Instant::now(), true);
        q.notice(&perm);
        assert_eq!(q.notice(&idle), None);
        assert!(!q.waiting);
        assert!(q.bar.take(pasted, Instant::now()));
        // Escape does the same.
        q.bar.sent("queued", Instant::now(), true);
        assert!(!q.bar.take(pasted, Instant::now()), "not due yet");
        q.escaped();
        assert!(q.bar.take(pasted, Instant::now()));
        // The permission hook comes at once: the wait, no card (the notification's card comes later if unanswered).
        let asked = serde_json::json!({"kind": crate::helper::PERMISSION_ASKED});
        assert_eq!(q.notice(&asked), None);
        assert!(q.waiting);
        // Escape in the terminal closes a menu and stops a turn.
        q.bar_turn = true;
        q.escaped();
        assert!(!q.waiting && !q.bar_turn);
        // Kinds that say nothing of a prompt change nothing.
        q.notice(&asked);
        assert_eq!(q.notice(&serde_json::json!({"kind": "auth_success"})), None);
        assert!(q.waiting);
    }
}
