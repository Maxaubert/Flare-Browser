//! The window's side of the quick message bar (docs/quick-message.md 2.1 and 2.2): the bar's keys and motions out, the
//! send into the terminal's AI session with the panel closed (`quick_send.rs` has the gates), the Enter apart, the
//! text held while a session starts, and the card a refused send asks for.
//!
//! The cards are drawn by the corner card window (plan step 8); until it exists, [`Ctl::show_card`] keeps the last
//! request (the e2e state shows it) and logs it. The card's one button runs [`Ctl::card_action`].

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
#[allow(dead_code)] // The reply cards (plan steps 7 and 8) use the others.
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

/// A card for the corner card window: the face, a short title, a one or two line verdict, and its button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardModel {
    pub mood: Mood,
    pub title: String,
    pub verdict: String,
    pub action: Option<CardAction>,
}

impl CardModel {
    /// The sad card of a refused send (docs/quick-message.md 2.1).
    pub fn refused(why: Refusal) -> Self {
        match why {
            Refusal::Waiting => CardModel {
                mood: Mood::Sad,
                title: "Claude is waiting for you".into(),
                verdict: "A question or a permission prompt is open in the terminal. Your message was not sent."
                    .into(),
                action: Some(CardAction::OpenTerminal),
            },
            Refusal::NotRunning => CardModel {
                mood: Mood::Sad,
                title: "Claude is not running".into(),
                verdict: "The terminal has only a shell, so your message was not sent there.".into(),
                action: Some(CardAction::StartClaude),
            },
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "mood": self.mood.word(),
            "title": self.title,
            "verdict": self.verdict,
            "action": self.action.map(CardAction::label),
        })
    }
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
    /// A permission prompt or a question menu waits in the terminal (set by the helper's hooks, plan step 7).
    pub waiting: bool,
    /// The last card asked for (the card window shows it, plan step 8).
    pub card: Option<CardModel>,
    /// The last texts written, oldest first, and the cards asked for (e2e).
    sent: Vec<String>,
    cards: u64,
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
            card: None,
            sent: Vec::new(),
            cards: 0,
        }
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

    /// The bar's field lost the keys while it was open: to another control in the window, the bar closes; not when
    /// the whole window lost them to another app (the bar stays, as the centered bar does).
    fn quick_blurred(&mut self) {
        // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
        let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        if self.real_focus && front as isize != self.hwnd {
            return;
        }
        self.quick_close();
    }

    /// What the gates see now.
    fn quick_facts(&self) -> (quick_send::TabFacts, SessionFacts) {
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

    /// A card for the corner (the card window, plan step 8, draws it; until then it is kept for the e2e).
    pub(crate) fn show_card(&mut self, card: CardModel) {
        log::info!("card: {} ({})", card.title, card.mood.word());
        self.quick.card = Some(card);
        self.quick.cards += 1;
        self.write_state();
    }

    /// The card's button.
    #[allow(dead_code)] // The card window (plan step 8) calls it.
    pub(crate) fn card_action(&mut self, action: CardAction) {
        self.quick.card = None;
        match action {
            CardAction::OpenTerminal => {
                if !(self.term.panel.is_some() && self.term.dock.open) {
                    self.toggle_terminal();
                }
            }
            CardAction::StartClaude => {
                let started = match self.quick_start_cmd() {
                    Some(start) => {
                        let typed = self
                            .term
                            .panel
                            .as_mut()
                            .is_some_and(|p| p.start_in_front(start.clone()));
                        typed || self.start_terminal_hidden(start)
                    }
                    None => false,
                };
                match self.quick.refused.take() {
                    Some(text) if started => self.quick_hold(&text),
                    Some(text) => self.quick_refuse(Refusal::NotRunning, &text),
                    None => {}
                }
            }
        }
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
        v
    }
}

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
    }
}
