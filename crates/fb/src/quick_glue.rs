//! The window's side of the quick message bar (docs/quick-message.md 2.1 and 2.2): the bar's keys and motions out, the
//! send into the terminal's AI session with the panel closed (`quick_send.rs` has the gates), the Enter apart, the
//! text held while a session starts, and the card a refused send asks for.
//!
//! The cards are drawn by the corner card window (`card_glue.rs`) from [`QuickUi::queue`]: [`Ctl::show_card`] puts one
//! there, and every change of it ends in `Ctl::sync_card`. The card's one button runs [`Ctl::card_action`].
//!
//! What an agent does is kept per terminal tab ([`QuickUi::sessions`], docs/quick-message.md 2.8): a hook's request
//! changes its own tab's session only ([`Ctl::sender_tab`]), and every text that is written later (a held one, one behind
//! `/model`, the Enter, a card's reply) names the tab it is for.

use std::collections::HashMap;
use std::time::Instant;

use crate::agents::{Session, Wait};
use crate::card_queue::CardQueue;
use crate::quick_agent::{Agent, Running};
use crate::quick_attach::{self, Attachment};
use crate::quick_send::{self, Refusal, SessionFacts, Verdict};
use crate::shell::{self, UiAct};
use crate::term::{StartCmd, TermTab};
use crate::{AppWindow, Ctl, with_win};

/// The texts written the e2e state keeps.
const SENT_KEPT: usize = 8;
/// How long after a line typed before a text (`/model opus`) the text goes: the session takes the line first.
const PRELUDE_GAP: std::time::Duration = std::time::Duration::from_millis(700);
/// How often the screen is looked at after that, while the session has not said that it took the line, and how many of
/// its last rows.
const LINE_LOOK: std::time::Duration = std::time::Duration::from_millis(200);
const LINE_ROWS: usize = 24;
/// How long after a send to an agent with no hooks its send dot fades (or the "replies are in the terminal" card
/// comes): after the bar's motion out.
const HOOKLESS_FADE: std::time::Duration = std::time::Duration::from_millis(1200);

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
    /// The chat it is from opens in the panel.
    OpenChat,
    /// `claude` is typed into the terminal's shell, then the refused text is sent once it is ready.
    StartClaude,
}

impl CardAction {
    pub fn label(self) -> &'static str {
        match self {
            CardAction::OpenTerminal => "Open terminal",
            CardAction::OpenChat => "Open chat",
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
    /// The agent the "Start" button starts (its name on the button).
    pub start_name: String,
    /// The terminal tab whose agent sent it (0: a request that named none, with no terminal). None: the person caused
    /// it (a refused send).
    pub from: Option<u64>,
    /// The terminal tab a refused text was for: the button acts there, whatever tab is in front by then.
    pub to: Option<u64>,
    /// The agent waits for the person's answer (a question, a permission prompt).
    pub blocking: bool,
    /// The chat's question it shows, by its id.
    pub ask: String,
}

/// Who a text is for: a terminal tab (None: there was none), and whether it answers a card of the agent there. Such a
/// reply is part of that agent's conversation, so a refusal never offers to start another one with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct To {
    tab: Option<u64>,
    reply: bool,
}

impl CardModel {
    /// A notice: a face, a title, a verdict and one button.
    fn notice(mood: Mood, title: &str, verdict: &str, action: Option<CardAction>) -> Self {
        CardModel {
            kind: CardKind::Notice,
            mood,
            title: title.into(),
            verdict: verdict.into(),
            table: Vec::new(),
            body: None,
            questions: Vec::new(),
            action,
            start_name: "Claude".into(),
            from: None,
            to: None,
            blocking: false,
            ask: String::new(),
        }
    }

    /// The button's label ("Start Codex" for the agent picked).
    pub fn action_label(&self) -> Option<String> {
        self.action.map(|a| match a {
            CardAction::StartClaude => format!("Start {}", self.start_name),
            a => a.label().to_string(),
        })
    }

    /// The sad card of a refused send (docs/quick-message.md 2.1), for Claude.
    #[cfg(test)]
    pub fn refused(why: Refusal) -> Self {
        Self::refused_for(why, "Claude")
    }

    /// [`CardModel::refused`] for the agent `name` picked in the bar (docs/quick-message.md 2.7).
    pub fn refused_for(why: Refusal, name: &str) -> Self {
        let claude = name == "Claude";
        let mut c = match why {
            Refusal::Waiting => Self::notice(
                Mood::Sad,
                &format!("{name} is waiting for you"),
                "A question or a permission prompt is open in the terminal. Your message was not sent.",
                Some(CardAction::OpenTerminal),
            ),
            Refusal::NotRunning => Self::notice(
                Mood::Sad,
                &format!("{name} is not running"),
                "No agent runs in the terminal in front, so your message was not sent there.",
                Some(CardAction::StartClaude),
            ),
            Refusal::NotLinked if claude => Self::notice(
                Mood::Sad,
                "Claude is not connected",
                "Another program runs in the terminal, or Claude was started without Flare Browser. Your message was \
                 not sent.",
                Some(CardAction::OpenTerminal),
            ),
            Refusal::NotLinked => Self::notice(
                Mood::Sad,
                &format!("{name} is not connected"),
                "Another program runs in the terminal. Your message was not sent.",
                Some(CardAction::OpenTerminal),
            ),
        };
        c.start_name = name.to_string();
        c
    }

    /// A reply on a card that did not go to its agent. `who`: the agent and its number ("" once its tab is closed);
    /// `open`: its tab is still there, so the button goes to it. No "Start": a new session does not know the
    /// conversation, and the one picked in the bar may be another agent.
    fn reply_refused(why: Refusal, who: &str, open: bool) -> Self {
        const KEPT: &str = "Your reply was not sent. The quick message bar keeps it.";
        let (title, said) = match why {
            _ if !open => (
                "That agent is gone".to_string(),
                "Its terminal tab is closed.",
            ),
            Refusal::Waiting => (
                format!("{who} is waiting for you"),
                "A question or a permission prompt is open in its terminal.",
            ),
            Refusal::NotRunning => (
                format!("{who} is not running"),
                "No agent runs in its terminal.",
            ),
            Refusal::NotLinked => (
                format!("{who} is not connected"),
                "Another program runs in its terminal.",
            ),
        };
        let action = open.then_some(CardAction::OpenTerminal);
        Self::notice(Mood::Sad, &title, &format!("{said} {KEPT}"), action)
    }

    /// The errors of a page did not go to the agent `who`. `open`: its tab is still there. No text of the person's is in
    /// it, so nothing is kept and nothing is offered to start: the count is still there to click.
    fn page_refused(why: Refusal, who: &str, open: bool) -> Self {
        const LOST: &str = "The page's errors were not sent.";
        let (title, said) = match why {
            Refusal::Waiting => (
                format!("{who} is waiting for you"),
                "A question or a permission prompt is open in its terminal.",
            ),
            Refusal::NotRunning => (
                format!("{who} did not start"),
                "Its command may be missing or may have failed.",
            ),
            Refusal::NotLinked => (
                format!("{who} is not connected"),
                "Another program runs in its terminal, or it was started without Flare Browser.",
            ),
        };
        let action = open.then_some(CardAction::OpenTerminal);
        Self::notice(Mood::Sad, &title, &format!("{said} {LOST}"), action)
    }

    /// The errors of a page waited for the agent `who`, which runs in its tab and is not connected.
    fn page_not_ready(who: &str) -> Self {
        Self::notice(
            Mood::Sad,
            &format!("{who} is not ready"),
            "It runs, but it is not connected yet. It may wait for you in its terminal, to sign in for example. The \
             page's errors were not sent.",
            Some(CardAction::OpenTerminal),
        )
    }

    /// The errors of a page while a text waits for `who` already: `same`: these errors.
    fn page_waits(who: &str, same: bool) -> Self {
        let said = if same {
            "The page's errors go as soon as it is ready."
        } else {
            "Another message waits for it. The page's errors were not sent: click the count again once it is ready."
        };
        Self::notice(Mood::Happy, &format!("{who} is starting"), said, None)
    }

    /// The tab of agent `who` closes as soon as another agent is ready in its place: a text there would be lost.
    fn closing(who: &str) -> Self {
        Self::notice(
            Mood::Sad,
            &format!("{who} is closing"),
            "The terminal changes to another agent. Your message was not sent. The quick message bar keeps it.",
            None,
        )
    }

    /// A text that waited for agent `who` made room for a newer one to another agent. `open`: its tab is still there.
    /// `kept`: the bar keeps what the person wrote of it.
    fn made_room(who: &str, open: bool, kept: bool) -> Self {
        let (what, said) = if kept {
            (
                "your message",
                "Your next message took its place while it waited. The quick message bar keeps it.",
            )
        } else {
            (
                "the page's errors",
                "Your next message took their place while they waited.",
            )
        };
        Self::notice(
            Mood::Sad,
            &format!("{who} did not get {what}"),
            said,
            open.then_some(CardAction::OpenTerminal),
        )
    }

    /// Agent `who` asked the person something between the bar's paste and its Enter: what was pasted is still in the
    /// terminal, and the person looks there. `open`: its tab is still there.
    fn no_enter(who: &str, open: bool) -> Self {
        Self::notice(
            Mood::Sad,
            &format!("{who} asked you something first"),
            "Your message was not sent. Part of it may still be in the terminal's input line.",
            open.then_some(CardAction::OpenTerminal),
        )
    }

    /// What the window in front shows for this card of an agent in another window ("Claude 2" is `who`): that it waits,
    /// with the button that goes there.
    /// `hush`: its window is private and the one in front is not, so what it asks stays there.
    fn afar(&self, who: &str, hush: bool) -> Self {
        let said = match self.kind {
            _ if hush => "",
            CardKind::Question => &self.title,
            _ => &self.verdict,
        };
        let mut c = Self::needs_you(&crate::helper::clean_text(
            said,
            crate::helper::CARD_VERDICT_MAX,
        ));
        c.title = format!("{who} needs you");
        c.from = self.from;
        c
    }

    /// The model picked starts with `-`: on a start line it would reach the agent as a flag.
    pub fn bad_model() -> Self {
        Self::notice(
            Mood::Sad,
            "That model name cannot be used",
            "It starts with a dash, so the agent would read it as an option. Your message was not sent.",
            None,
        )
    }

    /// A restart with another agent (`name`) did not get it ready: the terminal runs what it ran before. No "Start"
    /// button: the session in front is the old agent's, which the person did not pick.
    pub fn restart_failed(name: &str) -> Self {
        let mut c = Self::notice(
            Mood::Sad,
            &format!("{name} did not start"),
            "Its command may be missing or may have failed. The terminal runs what it ran before, and your message \
             was not sent.",
            Some(CardAction::OpenTerminal),
        );
        c.start_name = name.to_string();
        c
    }

    /// The first message to an agent with no hooks (Codex, Antigravity): no reply card can come.
    pub fn replies_in_terminal(name: &str) -> Self {
        let mut c = Self::notice(
            Mood::Happy,
            &format!("{name} replies in the terminal"),
            "Your message went. Reply cards come from Claude only, so open the terminal to read the answer.",
            Some(CardAction::OpenTerminal),
        );
        c.start_name = name.to_string();
        c
    }

    /// A prompt in the terminal waits for the person (a permission prompt): the panel is hidden, so the turn would
    /// hang unseen.
    pub fn needs_you(message: &str) -> Self {
        let verdict = if message.is_empty() {
            "A prompt in the terminal waits for your answer."
        } else {
            message
        };
        let mut c = Self::notice(
            Mood::Sad,
            "Claude needs you",
            verdict,
            Some(CardAction::OpenTerminal),
        );
        c.blocking = true;
        c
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
            start_name: "Claude".into(),
            from: None,
            to: None,
            blocking: false,
            ask: String::new(),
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
            );
        };
        // The title is plain text (a link keeps its words); the verdict keeps its links.
        let title = match crate::helper::clean_text(
            &crate::card_body::plain(plain_line(first)),
            crate::helper::CARD_TITLE_MAX,
        ) {
            t if t.is_empty() => "Claude replied".to_string(),
            t => t,
        };
        let verdict = lines
            .next()
            .map(|l| {
                crate::card_body::cut_words(
                    &crate::card_body::cut_raw(plain_line(l), crate::helper::CARD_RAW_MAX),
                    crate::helper::CARD_VERDICT_MAX,
                    crate::helper::VERDICT_LINKS,
                )
            })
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
            start_name: "Claude".into(),
            from: None,
            to: None,
            blocking: false,
            ask: String::new(),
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
            start_name: "Claude".into(),
            from: None,
            to: None,
            blocking: true,
            ask: String::new(),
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
            "action": self.action_label(),
            "from": self.from,
            "to": self.to,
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

/// A line typed into the session before a text (`/model opus`), and what the tab runs once it is typed (recorded
/// then, not before: a hold that ends in a refusal changes nothing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Prelude {
    pub line: String,
    pub run: Running,
}

/// A text for an agent, and what of it the person wrote: only that comes back to the bar when it does not go (a page's
/// errors are no text of theirs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Msg {
    pub text: String,
    own: String,
    /// What goes along from a page, kept apart from the words until the write: a cut never cuts its fence.
    pub attach: Vec<Attachment>,
}

impl Msg {
    /// The person's own words.
    fn own(text: &str) -> Self {
        Msg {
            text: text.to_string(),
            own: text.to_string(),
            attach: Vec::new(),
        }
    }

    /// The errors of a page.
    fn page(text: &str) -> Self {
        Msg {
            text: text.to_string(),
            own: String::new(),
            attach: Vec::new(),
        }
    }

    pub fn of_page(&self) -> bool {
        self.own.is_empty()
    }

    /// This one, then `next`, as one. A command (`/clear`, `!ls`) never comes before something of a page (its errors, or
    /// what goes with the words): the agent would take it all as that command's.
    fn then(&self, next: &Msg) -> Msg {
        let of_a_page = |m: &Msg| m.of_page() || !m.attach.is_empty();
        let command = |m: &Msg| !of_a_page(m) && quick_attach::is_command(&m.text);
        if command(self) && of_a_page(next) {
            return next.then(self);
        }
        Msg {
            attach: self.attach.iter().chain(&next.attach).cloned().collect(),
            text: join_held(&self.text, &next.text),
            own: match (self.own.is_empty(), next.own.is_empty()) {
                (true, _) => next.own.clone(),
                (_, true) => self.own.clone(),
                _ => join_held(&self.own, &next.own),
            },
        }
    }
}

/// A text held until its session is ready.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    /// The terminal tab it is for: it goes there only, whatever tab is in front by then.
    tab: Option<u64>,
    /// It answers a card ([`To::reply`]).
    reply: bool,
    msg: Msg,
    since: Instant,
    /// A line typed into the session before the text once it is ready.
    prelude: Option<Prelude>,
}

/// The hold a restart starts with: the texts that waited for the old session (one behind its line, one held) first,
/// then `text`, as one message for the new session's `tab`; a line held for the old session is dropped (it was for the
/// agent that goes); the wait starts `now`, so the new agent gets all of [`quick_send::HOLD_MAX`].
fn restart_hold(
    tab: Option<u64>,
    old: Option<Held>,
    after_prelude: Option<Msg>,
    msg: &Msg,
    now: Instant,
) -> Held {
    let msg = after_prelude
        .into_iter()
        .chain(old.map(|h| h.msg))
        .chain(std::iter::once(msg.clone()))
        .reduce(|a, b| a.then(&b))
        .unwrap_or_default();
    Held {
        tab,
        reply: false,
        msg,
        since: now,
        prelude: None,
    }
}

/// The tab in front once `gone` closed and `stays` took its place: the person who went to another tab meanwhile stays
/// there.
fn front_after(front: Option<u64>, gone: u64, stays: u64) -> Option<u64> {
    if front == Some(gone) {
        Some(stays)
    } else {
        front
    }
}

/// A restart under way (docs/quick-message.md 2.7): the old tab stays, hidden behind the new one, until the new agent
/// took the text; then it closes. When the new agent does not start, the new tab closes and the old one is in front
/// again: its session is its tab's, so it is as its hooks left it.
struct Restart {
    old: u64,
    new: u64,
    /// The new agent's name (the card's).
    name: String,
}

/// The quick message bar's part of the controller.
pub struct QuickUi {
    /// The Enter after a paste, and the tab it goes to.
    enter_timer: slint::Timer,
    enter_for: Option<u64>,
    held: Option<Held>,
    /// The text of the last refused send and the tab it was for, for the card's "Start Claude".
    pub refused: Option<(Option<u64>, Msg)>,
    /// The tab a page's errors started an agent in, and the tab in front before: it goes when the agent does not come.
    page_start: Option<(u64, u64)>,
    /// The texts that were not sent and are not in the bar's field (a held one refused later, a reply from the card), each
    /// with what went with it: the bar opens with the last one, and with the one before it once that is gone.
    drafts: Vec<(String, Vec<Attachment>)>,
    /// What goes with the text in the bar's field.
    pub attach: quick_attach::Attach,
    /// Escape closed the saved prompts' menu, or one was picked: it stays closed until the field begins anew.
    pub slash_shut: bool,
    /// The saved prompts' menu is open with a row that Enter fills in, so the text is no command.
    pub prompt_ready: bool,
    /// The text in the bar's field was sent: the next open starts empty.
    sent_out: bool,
    /// What the agent in each terminal tab does, by the tab's id. Under 0: what came with no terminal tab made yet; it
    /// goes to the first tab made ([`QuickUi::adopt`]).
    pub sessions: HashMap<u64, Session>,
    /// The terminal tab the last text of the bar went to: its send dot takes that tab's events only.
    dot_tab: Option<u64>,
    /// For a chat: a turn ran there as the text went.
    dot_behind: bool,
    /// The card on show and the ones that wait behind it.
    pub queue: CardQueue,
    /// The last texts written, oldest first, and the cards asked for (e2e).
    sent: Vec<String>,
    /// How many cards were asked for: the card window starts a new one when it changes.
    pub cards: u64,
    /// How long the last open took to show (`quick_stamps`).
    pub stamps: crate::quick_stamps::Stamps,
    /// A text that waits for the line typed before it (`/model opus`) to be taken, and the tab it goes to.
    after_prelude: Option<(u64, Msg)>,
    /// The Enter due ([`QuickUi::enter_for`]) is a line's: the text behind it goes [`PRELUDE_GAP`] after.
    enter_then_text: bool,
    /// When the first look at the screen after that line was, and whether its "Switch model?" got its Yes.
    line_since: Option<Instant>,
    line_said_yes: bool,
    /// The lines typed before a text (e2e).
    preludes: Vec<String>,
    /// A restart that waits for its new agent.
    restart: Option<Restart>,
}

impl QuickUi {
    pub fn new() -> Self {
        Self {
            enter_timer: slint::Timer::default(),
            enter_for: None,
            held: None,
            refused: None,
            page_start: None,
            drafts: Vec::new(),
            attach: quick_attach::Attach::default(),
            slash_shut: false,
            prompt_ready: false,
            sent_out: false,
            sessions: HashMap::new(),
            dot_tab: None,
            dot_behind: false,
            queue: CardQueue::default(),
            sent: Vec::new(),
            cards: 0,
            stamps: crate::quick_stamps::Stamps::new("quick bar"),
            after_prelude: None,
            enter_then_text: false,
            line_since: None,
            line_said_yes: false,
            preludes: Vec::new(),
            restart: None,
        }
    }

    /// The session of terminal tab `tab`.
    pub fn session(&mut self, tab: u64) -> &mut Session {
        self.sessions.entry(tab).or_default()
    }

    /// What came with no terminal tab made yet goes to the first one, `tab`.
    pub fn adopt(&mut self, tab: u64) {
        if tab != 0
            && let Some(s) = self.sessions.remove(&0)
        {
            self.sessions.entry(tab).or_insert(s);
        }
    }

    /// A turn began in tab `tab` (the prompt hook, `prompt` its key when the hook had one, `task` its first line):
    /// whether the bar wrote its prompt. No menu waits once a prompt was submitted.
    fn turn_start(
        &mut self,
        tab: u64,
        prompt: Option<&str>,
        task: Option<&str>,
        now: Instant,
    ) -> bool {
        self.session(tab).turn_start(prompt, task, now)
    }

    /// The turn in tab `tab` ended (the stop hook's `params`): a turn from the bar that showed no card gets one from
    /// Claude's last message. A stop of a turn a stop hook continued (`again`) makes no card.
    fn turn_stop(&mut self, tab: u64, params: &serde_json::Value) -> Option<CardModel> {
        let s = self.session(tab);
        let card = (s.bar_turn && !s.carded && params["again"] != true)
            .then(|| CardModel::from_reply(params["message"].as_str().unwrap_or_default()));
        // The texts queued behind this turn become prompts now.
        s.quiet(Instant::now());
        s.done = true;
        card
    }

    /// Claude in tab `tab` asks (`phase` "open": a menu waits in the terminal, the question card shows) or its question
    /// was answered (`phase` "done": the question card goes, by the caller).
    fn question(
        &mut self,
        tab: u64,
        params: &serde_json::Value,
    ) -> Result<Option<CardModel>, String> {
        match params["phase"].as_str() {
            Some("open") => {
                let card = CardModel::question(params).ok_or("give questions")?;
                self.session(tab).waits(Wait::Question);
                Ok(Some(card))
            }
            Some("done") => {
                self.session(tab).wait = Wait::None;
                Ok(None)
            }
            _ => Err("phase is open or done".to_string()),
        }
    }

    /// Claude Code's notification from tab `tab`: a permission prompt or a dialog waits in the terminal, so a send is
    /// refused until it is answered, and the card says so (not over the tab's question card, which says it already:
    /// `CardQueue::push`). The permission hook's notice comes at once and sets the wait with no card (the
    /// notification's card follows if nobody answers). Claude idle after its reply means no menu is open and no turn
    /// runs: both end, with no card (an interrupted turn has no stop hook). Other kinds change nothing.
    fn notice(&mut self, tab: u64, params: &serde_json::Value) -> Option<CardModel> {
        let kind = params["kind"].as_str().unwrap_or_default();
        if ends_turn(params) {
            // A turn that ended with no stop hook: the texts queued behind it are due now.
            self.session(tab).quiet(Instant::now());
            return None;
        }
        let asked = kind == crate::helper::PERMISSION_ASKED;
        if !asked && !waits_for_you(kind) {
            return None;
        }
        let s = self.session(tab);
        // The notification of a prompt already known: an answer typed since stays an answer. A question menu keeps its
        // own wait (its hook says when it is answered).
        let answered = kind == "permission_prompt" && s.answered && s.wait == Wait::Prompt;
        if s.wait != Wait::Question && !answered {
            s.waits(Wait::Prompt);
        }
        if asked || answered {
            return None;
        }
        let message = crate::helper::clean_text(
            params["message"].as_str().unwrap_or_default(),
            crate::helper::CARD_VERDICT_MAX,
        );
        Some(CardModel::needs_you(&message))
    }

    /// The person pressed Escape in tab `tab`: Claude Code closes a menu with it and stops a turn, and an interrupted
    /// turn runs no stop hook. So no menu waits and no turn runs any more.
    fn escaped(&mut self, tab: u64) {
        self.session(tab).quiet(Instant::now());
    }

    /// What the bar opens with, `left` being the text still in its field: that text unless it was sent, else the
    /// last refused one, else nothing.
    pub fn open_text(&mut self, left: &str) -> String {
        let sent = std::mem::take(&mut self.sent_out);
        if !sent && !left.trim().is_empty() {
            return left.to_string();
        }
        // What was attached goes with its text. After a send only a command left something here: it stays.
        if let Some((text, with)) = self.drafts.pop() {
            self.attach.list = with;
            return text;
        }
        if !sent {
            self.attach.list.clear();
        }
        String::new()
    }

    /// Everything attached to a text that has not gone yet.
    pub fn attached_mut(&mut self) -> impl Iterator<Item = &mut Attachment> {
        let waiting = (self.held.iter_mut().map(|h| &mut h.msg))
            .chain(self.refused.iter_mut().map(|r| &mut r.1))
            .chain(self.after_prelude.iter_mut().map(|a| &mut a.1));
        (self.attach.list.iter_mut())
            .chain(self.drafts.iter_mut().flat_map(|d| &mut d.1))
            .chain(waiting.flat_map(|m| &mut m.attach))
    }

    /// `msg` was not sent: the bar keeps what the person wrote of it, beside the texts it keeps already.
    pub(crate) fn keep(&mut self, msg: &Msg) {
        if !msg.of_page() {
            self.drop_draft(&msg.own);
            self.drafts.push((msg.own.clone(), msg.attach.clone()));
        }
    }

    /// `text` went to chat `key`; `busy`: a turn ran there, so the send dot waits for the message's own.
    pub fn went_to_chat(&mut self, key: u64, busy: bool, text: String) {
        (self.dot_tab, self.dot_behind) = (Some(key), busy);
        self.sent.push(text);
        if self.sent.len() > SENT_KEPT {
            self.sent.remove(0);
        }
    }

    pub fn dot_for(&self, tab: u64) -> bool {
        self.dot_tab == Some(tab)
    }

    /// The kept text `text` is in the field, or went: it is no draft any more. The others stay.
    fn drop_draft(&mut self, text: &str) {
        self.drafts.retain(|d| d.0 != text);
    }

    /// `text`, refused before, went after all (the card's "Start"): it is no draft any more, nor in the field (`left`).
    fn went(&mut self, text: &str, left: &str) {
        self.drop_draft(text);
        if left.trim() == text.trim() {
            self.sent_out = true;
            self.attach.spend();
        }
    }

    /// The restart's old tab: hidden behind the new one, it is no agent of the list.
    pub fn restart_old(&self) -> Option<u64> {
        self.restart.as_ref().map(|r| r.old)
    }

    /// The numbers the agents of this window have, by their names. A restart's old agent is on its way out: the new one
    /// takes its number.
    pub(crate) fn note_numbers(&self, all: &mut Vec<(String, u32)>) {
        let old = self.restart_old();
        for (_, s) in self.sessions.iter().filter(|(tab, _)| Some(**tab) != old) {
            if let Some((_, name)) = s.agent.as_ref()
                && s.number > 0
            {
                all.push((name.clone(), s.number));
            }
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
            "held": self.held.as_ref().map(|h| h.msg.text.clone()),
            "held_prelude": self.held.as_ref().and_then(|h| h.prelude.as_ref().map(|p| p.line.clone())),
            "restart": self.restart.as_ref().map(|r| serde_json::json!({"old": r.old, "new": r.new})),
            "preludes": self.preludes,
            "after_prelude": self.after_prelude.as_ref().map(|(_, m)| &m.text),
            "queue": self.queue.json(),
            "card": self.queue.shown.as_ref().map(CardModel::to_json),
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
    /// Ctrl+Space: the bar shows in its own window over the live page, its field empty and holding the keys
    /// (`quick_window.rs`). `fresh`: it was closed; else it was open, and its field takes the keys back.
    pub(crate) fn focus_quick(&mut self, fresh: bool) {
        self.open_quick_window(fresh);
        self.stamp_bar();
    }

    /// Notes how far the bar's open has come (`quick_stamps`): its first frame was put on the screen (`drawn`), its
    /// window shown (`shown`), its field took the keys (`focused`, real focus only), and the open's motion ended
    /// (`open`). With Blur or Both, also the still came (`still`) and the view hid behind it (`hidden`): the open's
    /// line is written once it is open and, for those, the view hid. Called at each sync and the motion's end.
    pub(crate) fn stamp_bar(&mut self) {
        if !self.win.quick.stamps.running() {
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let now = std::time::Instant::now();
        let blur = self.win.backdrop.quick().blurs();
        let still = self.shell.still().0.is_some();
        let still_ms = self.shell.still_times().last().map(|t| t.0);
        let s = &mut self.win.quick.stamps;
        if blur && still {
            match still_ms {
                Some(ms) => s.mark_ms("still", ms),
                None => s.mark("still", now),
            }
        }
        if blur && app.get_show_still() {
            s.mark("hidden", now);
        }
        if s.has("open") && (!blur || s.has("hidden")) {
            s.end("ready", now);
            return;
        }
        s.give_up(now);
    }

    /// Escape, its key again, or a click on the bar's glow: the bar closes with its motion (the open played
    /// backward). The keys go back to the page at once.
    pub(crate) fn quick_close(&mut self) {
        // Read before the bar's window hides: a hidden active window leaves this app with none.
        let had_keys = self.quick_had_keys();
        let acts = self.shell.close_quick(self.omni_fade());
        if self.shell.quick() == shell::Omni::Closing {
            self.quick_window_out(false, false);
        }
        self.quick_give_keys(had_keys);
        self.apply(acts);
    }

    /// A click outside the bar (the page, the dim, the window's chrome): it closes. A click on the page or the chrome
    /// made the main window the active one already; a click on the dim (it never takes the keys) leaves them in the
    /// bar's window, so they go back to the page as by Escape.
    pub(crate) fn quick_close_outside(&mut self) {
        self.quick_close();
    }

    /// The bar's window held the keys as it closes: the main window takes them now, and the page if it is live
    /// (with Blur or Both the page comes back at the motion's end, which gives it the keys then).
    fn quick_give_keys(&mut self, give: bool) {
        if !give {
            return;
        }
        self.quick_keys_back();
        if !self.win.backdrop.quick().blurs() && self.shell.quick() == shell::Omni::Closing {
            self.apply(vec![UiAct::FocusPage]);
        }
    }

    /// Enter in the bar: the text is sent (or held, or refused with a card) first, then the bar leaves by the way
    /// that tells which: a pinch to a dot when it went or waits ("Queued" under the dot when the AI is busy or the
    /// session is starting), the open played backward when it was refused.
    pub(crate) fn quick_submit(&mut self, text: &str) {
        // Enter never restarts the terminal without the line that says so: what runs may have changed since the bar
        // was drawn (an agent came up or ended). Then the bar shows it, and the next Enter sends.
        let running = self.bar_runs();
        let restarts = crate::quick_agent::restarts(&self.win.picker.pick, running.as_ref());
        if self
            .win
            .qwin
            .component()
            .is_some_and(|w| w.get_pending() != restarts)
        {
            log::info!("the quick bar's restart line was stale: shown again, nothing sent");
            self.sync_picker();
            self.write_state();
            return;
        }
        let had_keys = self.quick_had_keys();
        let acts = self.shell.submit_quick(text, self.omni_fade());
        let mut rest = Vec::new();
        let mut sent = None;
        let mut said = String::new();
        for act in acts {
            match act {
                UiAct::QuickSend(t) => {
                    let mut msg = Msg::own(&t);
                    if !quick_attach::is_command(&t) {
                        msg.attach.clone_from(&self.win.quick.attach.list);
                    }
                    sent = Some(self.quick_send_msg(&msg));
                    said = t;
                }
                a => rest.push(a),
            }
        }
        if self.shell.quick() == shell::Omni::Closing {
            let pinch = matches!(sent, Some(Sent::Now { .. } | Sent::Held));
            let queued = matches!(sent, Some(Sent::Now { queued: true } | Sent::Held));
            self.quick_window_out(pinch, queued);
        }
        match sent {
            Some(Sent::Now { .. } | Sent::Held) => {
                self.win.quick.sent_out = true;
                if !quick_attach::is_command(text) {
                    self.win.quick.attach.spend();
                }
            }
            // It is in the field still.
            Some(Sent::Refused) => self.win.quick.drop_draft(&said),
            None => {}
        }
        if matches!(sent, Some(Sent::Now { .. } | Sent::Held)) {
            // The send dot follows the pinch (or comes at once with no motion, where the bar closes at once) and
            // waits for Claude to start (`quick_dot.rs`). A text queued behind a turn that runs takes no events of
            // that turn for its own.
            let busy = self.quick_dot_busy();
            self.quick_dot_sent(!busy);
        }
        if sent.is_some() {
            self.quick_give_keys(had_keys);
        }
        self.apply(rest);
    }

    /// The bar's motion out is over (its window hid). When another control took the keys meanwhile, it keeps them.
    pub(crate) fn quick_faded(&mut self) {
        let mut acts = self.shell.finish_quick();
        let taken = self.win.app.upgrade().is_some_and(|app| {
            app.get_address_focused()
                || app.get_find_focused()
                || app.get_term_focused()
                || app.get_downloads_focused()
                || app.get_shield_focused()
                || app.get_extensions_focused()
                || app.get_settings_focused()
                || self.win.owin.focused()
        });
        if taken {
            acts.clear();
        }
        self.apply(acts);
    }

    /// What the gates see now of the terminal's tab in front.
    pub(crate) fn quick_facts(&self) -> (quick_send::TabFacts, SessionFacts) {
        self.quick_facts_of(self.front_tab())
    }

    /// What the gates see now of terminal tab `tab` (None: there is no tab).
    pub(crate) fn quick_facts_of(&self, tab: Option<u64>) -> (quick_send::TabFacts, SessionFacts) {
        let facts = tab
            .and_then(|id| self.win.term.panel.as_ref().map(|p| p.send_facts_of(id)))
            .unwrap_or_default();
        (facts, self.session_facts(tab))
    }

    /// What the hooks said of the session in terminal tab `tab`.
    fn session_facts(&self, tab: Option<u64>) -> SessionFacts {
        let all = &self.win.quick.sessions;
        all.get(&tab.unwrap_or(0))
            .or_else(|| all.get(&0))
            .map(|s| SessionFacts {
                waiting: s.waiting(),
                busy: s.turn_on,
            })
            .unwrap_or_default()
    }

    /// The terminal tab the helper's request came from: the one it names (`term`), or the one in front when it names
    /// none (0 with no tab). None when the tab it names is not open in this window: the request changes nothing (a
    /// late stop out of a closed tab must not end another agent's wait).
    pub(crate) fn sender_tab(&mut self, params: &serde_json::Value) -> Option<u64> {
        if let Some(t) = self.front_tab() {
            self.win.quick.adopt(t);
        }
        match params["term"].as_u64().filter(|&id| id > 0) {
            None => Some(self.front_tab().unwrap_or(0)),
            Some(id) => self
                .win
                .term
                .panel
                .as_ref()
                .is_some_and(|p| p.tabs.iter().any(|t| t.id == id))
                .then_some(id),
        }
    }

    /// The send dot waits for the agent in terminal tab `tab`.
    fn dot_is(&self, tab: u64) -> bool {
        self.win.quick.dot_tab.is_none_or(|t| t == tab)
    }

    /// What a send with no session starts: the agent picked in the bar, with its model (`claude` by default). Under
    /// the e2e only a stand-in (`Ctl::agent_start_cmd`), never the person's real tool; none when it set none.
    fn quick_start_cmd(&self) -> Option<StartCmd> {
        let pick = &self.win.picker.pick;
        let line = crate::quick_agent::start_line(pick).ok()?;
        self.agent_start_cmd(pick.agent, &line)
    }

    /// The bar's text to the terminal's AI session, as the agent and model picked in the bar want it
    /// (docs/quick-message.md 2.7): the terminal restarted with another agent first, or a line typed before the text
    /// (`/model opus`), or only the text. Then through the gates: written now, held while a session starts (one is
    /// started hidden when there is none), or refused with a card.
    pub(crate) fn quick_send(&mut self, text: &str) -> Sent {
        self.quick_send_msg(&Msg::own(text))
    }

    fn quick_send_msg(&mut self, msg: &Msg) -> Sent {
        use crate::quick_agent::Plan;
        if self.quick_chat_on() {
            return self.quick_to_chat(msg);
        }
        let running = self.quick_running();
        let Ok(plan) = crate::quick_agent::plan(&self.win.picker.pick, running.as_ref()) else {
            return self.quick_bad_model(msg);
        };
        log::info!("the quick message's plan: {plan:?}");
        match plan {
            Plan::Send | Plan::Start(_) => self.quick_send_gated(None, msg, None),
            Plan::Prelude(line) => {
                let run = Running {
                    agent: self.win.picker.pick.agent,
                    model: self.win.picker.pick.model.clone(),
                };
                self.quick_send_gated(None, msg, Some(Prelude { line, run }))
            }
            Plan::Restart(line) => self.quick_restart(msg, &line),
        }
    }

    /// The model picked would read as a flag: a card says so.
    fn quick_bad_model(&mut self, msg: &Msg) -> Sent {
        self.win.quick.keep(msg);
        log::info!("a quick message was not sent: the model would read as a flag");
        self.win.quick.refused = (!msg.of_page()).then(|| (None, msg.clone()));
        self.show_card(CardModel::bad_model());
        Sent::Refused
    }

    /// The errors of a page to this window's agent (docs/localhost.md): the one in the terminal tab in front, else one in
    /// another tab, as it runs and never restarted. With none the bar's pick starts in a tab of its own, in front: what
    /// runs in the tab that was there (a shell, the page's own server) goes on and gets nothing typed.
    pub(crate) fn quick_send_page(&mut self, text: &str) -> Sent {
        let msg = Msg::page(text);
        if self.quick_chat_on() {
            return self.quick_to_chat(&msg);
        }
        if let Some(h) = self.win.quick.held.as_ref() {
            log::info!("the page's errors were not sent: another text waits");
            let same = h.msg.text.contains(text);
            let who = self.agent_name(h.tab);
            self.show_card(CardModel::page_waits(&who, same));
            return Sent::Refused;
        }
        if let Some(t) = self.quick_agent_tab() {
            // A text of the person's waits behind a line typed first: joined, a command of theirs would take the
            // page's words for its own.
            if (self.win.quick.after_prelude.as_ref()).is_some_and(|(to, _)| *to == t) {
                log::info!("the page's errors were not sent: a text for the agent is on its way");
                let who = self.agent_name(Some(t));
                self.show_card(CardModel::page_waits(&who, false));
                return Sent::Refused;
            }
            return self.quick_send_gated(Some(t), &msg, None);
        }
        // One that was just started, or waits at its sign-in, gets them once it is connected: not a second one.
        if let Some(t) = self.quick_coming_tab() {
            log::info!("the page's errors wait for the agent that starts in terminal tab {t}");
            let to = To {
                tab: Some(t),
                reply: false,
            };
            self.quick_hold(to, &msg, None);
            return Sent::Held;
        }
        if crate::quick_agent::plan(&self.win.picker.pick, None).is_err() {
            return self.quick_bad_model(&msg);
        }
        let was = self.front_tab();
        if !self.quick_start_hidden() {
            let to = To {
                tab: None,
                reply: false,
            };
            self.quick_refuse(Refusal::NotRunning, to, &msg);
            return Sent::Refused;
        }
        let tab = self.front_tab();
        self.win.quick.page_start = tab.zip(was);
        self.quick_hold(To { tab, reply: false }, &msg, None);
        Sent::Held
    }

    /// The agent of terminal tab `tab` as the list names it, else the one picked in the bar.
    fn agent_name(&self, tab: Option<u64>) -> String {
        let known = self.win.quick.sessions.get(&tab.unwrap_or(0));
        known
            .map(Session::title)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                let p = &self.win.picker;
                let comes = self.term_tab(tab).is_some_and(TermTab::claude_comes);
                let agent = if comes { Agent::Claude } else { p.pick.agent };
                agent.name().into()
            })
    }

    fn term_tab(&self, id: Option<u64>) -> Option<&TermTab> {
        let panel = self.win.term.panel.as_ref()?;
        panel.tabs.iter().find(|t| Some(t.id) == id)
    }

    /// A card's reply to the agent in terminal tab `tab` (`None`: to the bar's own agent, as [`Ctl::quick_send`]). Never
    /// the bar's plan: its pick may be another agent, and it would restart the terminal with that one.
    pub(crate) fn quick_reply(&mut self, tab: Option<u64>, text: &str) -> Sent {
        match tab.filter(|&t| t > 0) {
            Some(t) => self.quick_send_gated(Some(t), &Msg::own(text), None),
            None => self.quick_send(text),
        }
    }

    /// A turn runs in the tab the last text went to: a send dot takes no events of that turn for its own.
    pub(crate) fn quick_dot_busy(&self) -> bool {
        if self
            .win
            .quick
            .dot_tab
            .is_some_and(crate::chat_quick::is_chat)
        {
            return self.win.quick.dot_behind;
        }
        (self.win.quick.dot_tab)
            .and_then(|t| self.win.quick.sessions.get(&t))
            .is_some_and(|s| s.turn_on)
    }

    /// A text through the gates to terminal tab `to` (None: the one in front, or a new one when there is none), with
    /// `prelude` typed first when there is one. A line before the text
    /// while a turn runs waits for the turn's end: Claude Code would queue both and take them as one prompt, so the
    /// line would not run as a command.
    fn quick_send_gated(&mut self, to: Option<u64>, text: &Msg, prelude: Option<Prelude>) -> Sent {
        let tab = to.or_else(|| self.front_tab());
        let whom = To {
            tab,
            reply: to.is_some() && !text.of_page(),
        };
        if tab.is_some() && tab == self.win.quick.restart_old() {
            self.quick_closing(whom, text);
            return Sent::Refused;
        }
        let (facts, session) = self.quick_facts_of(tab);
        match quick_send::decide(&facts, &session) {
            Verdict::Send { queued: true } if prelude.is_some() => {
                log::info!("a line before the text waits for the turn to end");
                self.quick_hold(whom, text, prelude);
                Sent::Held
            }
            Verdict::Send { queued } => {
                let written = tab.is_some_and(|t| match prelude.as_ref() {
                    Some(p) => self.quick_write_prelude(t, p, text),
                    None => self.quick_write(t, text),
                });
                if written {
                    Sent::Now { queued }
                } else {
                    self.quick_refuse(Refusal::NotRunning, whom, text);
                    Sent::Refused
                }
            }
            Verdict::Start => {
                // A reply to an agent whose tab is gone starts nothing: the card says so.
                if to.is_none() && self.quick_start_hidden() {
                    let tab = self.front_tab();
                    // Its start line names the model: no line before the text.
                    self.quick_hold(To { tab, reply: false }, text, None);
                    Sent::Held
                } else {
                    self.quick_refuse(Refusal::NotRunning, whom, text);
                    Sent::Refused
                }
            }
            Verdict::Hold => {
                self.quick_hold(whom, text, prelude);
                Sent::Held
            }
            Verdict::Refuse(why) => {
                self.quick_refuse(why, whom, text);
                Sent::Refused
            }
        }
    }

    /// Starts the agent picked in a new hidden terminal tab (the panel too when there is none); the tab knows the
    /// agent and its model. False when nothing could start.
    fn quick_start_hidden(&mut self) -> bool {
        let Some(start) = self.quick_start_cmd() else {
            return false;
        };
        if !self.start_terminal_hidden(start) {
            return false;
        }
        self.picker_ran(None);
        true
    }

    /// The id of the terminal's tab in front.
    pub(crate) fn front_tab(&self) -> Option<u64> {
        self.win
            .term
            .panel
            .as_ref()
            .and_then(|p| p.active_tab().map(|t| t.id))
    }

    /// Closes terminal tab `id` if it is there; the tab `front` (if there) is in front after.
    fn close_term_tab(&mut self, id: u64, front: Option<u64>) {
        let Some(panel) = self.win.term.panel.as_mut() else {
            return;
        };
        if let Some(i) = panel.tabs.iter().position(|t| t.id == id) {
            panel.close_tab(i);
        }
        if let Some(i) = front.and_then(|f| panel.tabs.iter().position(|t| t.id == f)) {
            panel.pick(i);
        }
    }

    /// Another agent was picked (or a model the agent takes only at its start): a new tab starts with `line` in front
    /// of the terminal's tab, and the text waits until the agent is ready (Max, 2026-12-09: picking another agent
    /// restarts the one terminal with it). The old tab stays behind it until the new agent took the text, then closes
    /// ([`Ctl::quick_restart_done`]); when the new agent does not start, the new tab closes and the old one is in front
    /// again ([`Ctl::quick_restart_failed`]).
    fn quick_restart(&mut self, text: &Msg, line: &str) -> Sent {
        let agent = self.win.picker.pick.agent;
        let whom = To {
            tab: self.front_tab(),
            reply: false,
        };
        let Some(start) = self.agent_start_cmd(agent, line) else {
            self.quick_refuse(Refusal::NotRunning, whom, text);
            return Sent::Refused;
        };
        // A restart of another tab than the one in front (the person went on to it) is given up: this one is not its.
        if self
            .win
            .quick
            .restart
            .as_ref()
            .is_some_and(|r| ![Some(r.old), Some(r.new)].contains(&whom.tab))
        {
            self.quick_restart_displaced();
        }
        // An Enter still due goes to the tab it was for (it stays).
        self.quick_flush_enter();
        // A restart that still waits: its new tab goes, its old one stays the one to go back to.
        let prev = self.win.quick.restart.take();
        let old = match prev.as_ref() {
            Some(r) => Some(r.old),
            None => self.front_tab(),
        };
        if !self.start_terminal_hidden(start) {
            if let Some(r) = prev {
                self.win.quick.restart = Some(r);
            }
            self.quick_refuse(Refusal::NotRunning, whom, text);
            return Sent::Refused;
        }
        let new = self.front_tab();
        // The texts that waited for the agent that goes come along; one for another tab's agent does not.
        let mut froms = vec![old];
        froms.extend(prev.as_ref().map(|r| Some(r.new)));
        let held = self.win.quick.held.take();
        let (held, left) = match held {
            Some(h) if !froms.contains(&h.tab) => (None, Some(h)),
            h => (h, None),
        };
        let behind = self.win.quick.after_prelude.as_ref().map(|(t, _)| Some(*t));
        let behind = if behind.is_some_and(|t| froms.contains(&t)) {
            self.win.quick.after_prelude.take().map(|(_, t)| t)
        } else {
            None
        };
        if let Some(r) = prev.as_ref() {
            self.close_term_tab(r.new, new);
        }
        log::info!("the terminal restarts with {}", agent.word());
        if let (Some(old), Some(new)) = (old, new)
            && old != new
        {
            self.win.quick.restart = Some(Restart {
                old,
                new,
                name: agent.name().into(),
            });
        }
        self.picker_ran(new);
        self.win.quick.dot_tab = new;
        let held = restart_hold(new, held, behind, text, Instant::now());
        self.win.quick.held = Some(held);
        if let Some(h) = left {
            self.text_left(h.tab, h.msg);
        }
        self.set_tick_rate();
        self.sync_picker();
        self.write_state();
        Sent::Held
    }

    /// The new agent took the text: the old tab closes, the new one is in front in its place.
    fn quick_restart_done(&mut self) {
        if let Some(r) = self.win.quick.restart.take() {
            log::info!(
                "the restart is done: terminal tab {} closes, {} stays",
                r.old,
                r.new
            );
            // What the old session's hooks said goes with its tab.
            let front = front_after(self.front_tab(), r.old, r.new);
            self.close_term_tab(r.old, front);
            self.prune_sessions();
            self.sync_picker();
        }
    }

    /// The held text could not go (`why`). In a restart whose old tab still runs: the new tab closes, the old one is in
    /// front again with its session's state, and a card says the agent did not start. A new agent that waits at its
    /// start prompt did start: it stays (the old tab closes), and the card says it waits for the person.
    fn quick_hold_refused(&mut self, why: Refusal, to: To, text: &Msg) {
        let name = self
            .win
            .quick
            .restart
            .as_ref()
            .filter(|r| Some(r.new) == to.tab)
            .map(|r| r.name.clone());
        let Some(name) = name else {
            self.quick_refuse(why, to, text);
            return;
        };
        if why == Refusal::Waiting || !self.quick_restart_undo() {
            self.quick_restart_done();
            self.quick_refuse(why, to, text);
            return;
        }
        self.win.quick.refused = Some((None, text.clone()));
        self.win.quick.keep(text);
        self.sync_picker();
        self.show_card(CardModel::restart_failed(&name));
    }

    /// The restart ends as if it had not begun: the new tab closes and the old one is there again. False (and the
    /// restart stays as it is) with no restart, or when the old tab's shell ended.
    fn quick_restart_undo(&mut self) -> bool {
        let Some(r) = self.win.quick.restart.take() else {
            return false;
        };
        let old_runs = self
            .win
            .term
            .panel
            .as_ref()
            .and_then(|p| p.tabs.iter().find(|t| t.id == r.old))
            .is_some_and(|t| !t.ended());
        if !old_runs {
            self.win.quick.restart = Some(r);
            return false;
        }
        log::info!(
            "the restart with {} ends: terminal tab {} closes, {} stays",
            r.name,
            r.new,
            r.old
        );
        let front = front_after(self.front_tab(), r.new, r.old);
        self.close_term_tab(r.new, front);
        self.prune_sessions();
        true
    }

    /// The person went on to another tab and sent a text there, so the one a restart holds makes room for it: the new
    /// agent never gets it, and the old one stays (its session is worth more than the empty new one).
    fn quick_restart_displaced(&mut self) {
        let Some(name) = self.win.quick.restart.as_ref().map(|r| r.name.clone()) else {
            return;
        };
        let held = self.win.quick.held.take();
        if !self.quick_restart_undo() {
            self.quick_restart_done();
        }
        self.sync_picker();
        if let Some(h) = held {
            log::info!("a held quick message made room for one to another agent");
            self.win.quick.keep(&h.msg);
            self.show_card(CardModel::made_room(&name, false, !h.msg.of_page()));
        }
    }

    /// The sessions of closed terminal tabs go, with the cards that ask for an answer there and the send dot that waits
    /// for them. True when one went.
    pub(crate) fn prune_sessions(&mut self) -> bool {
        let open: Vec<u64> = self
            .win
            .term
            .panel
            .as_ref()
            .map(|p| p.tabs.iter().map(|t| t.id).collect())
            .unwrap_or_default();
        let quick = &mut self.win.quick;
        let gone: Vec<u64> = quick
            .sessions
            .keys()
            .copied()
            .filter(|t| *t != 0 && !open.contains(t))
            .collect();
        for tab in &gone {
            self.win.quick.sessions.remove(tab);
            self.drop_blocking(*tab);
            if self.win.quick.dot_tab == Some(*tab) {
                self.quick_dot_turn_over();
            }
        }
        !gone.is_empty()
    }

    /// Types `p`'s line into the session first (`/model opus`: a paste, then Enter), and the text [`PRELUDE_GAP`]
    /// after that Enter, once the session took the line. The tab runs `p`'s pick from now on. The line is not one of
    /// the bar's sends (no card waits for it). False when the tab could not take it.
    fn quick_write_prelude(&mut self, tab: u64, p: &Prelude, text: &Msg) -> bool {
        let win = self.win_id;
        self.quick_flush_enter();
        let Some(id) = self
            .win
            .term
            .panel
            .as_mut()
            .and_then(|t| t.send_text_to(tab, &p.line))
        else {
            return false;
        };
        log::info!("the quick message types its pick's line first");
        self.win.quick.preludes.push(p.line.clone());
        if self.win.quick.preludes.len() > SENT_KEPT {
            self.win.quick.preludes.remove(0);
        }
        self.picker_ran_as(Some(id), p.run.clone());
        self.win.quick.dot_tab = Some(id);
        self.win.quick.after_prelude = Some(match self.win.quick.after_prelude.take() {
            Some((t, first)) if t == id => (id, first.then(text)),
            other => {
                if let Some((t, first)) = other {
                    self.text_left(Some(t), first);
                }
                (id, text.clone())
            }
        });
        self.win.quick.enter_for = Some(id);
        self.win.quick.enter_then_text = true;
        self.win.quick.line_since = None;
        self.win.quick.line_said_yes = false;
        self.win.quick.enter_timer.start(
            slint::TimerMode::SingleShot,
            quick_send::ENTER_AFTER,
            move || with_win(win, Ctl::quick_enter_due),
        );
        true
    }

    /// The Enter after a paste is due: into its tab, and after a line's Enter the text behind it a moment later.
    fn quick_enter_due(&mut self) {
        let win = self.win_id;
        if let Some(id) = self.win.quick.enter_for.take() {
            let went = self.quick_enter(id);
            if std::mem::take(&mut self.win.quick.enter_then_text) && went {
                slint::Timer::single_shot(PRELUDE_GAP, move || {
                    with_win(win, Ctl::quick_after_prelude)
                });
            }
        }
    }

    /// An Enter still due goes now (before another paste, so two inputs never run together).
    fn quick_flush_enter(&mut self) {
        let win = self.win_id;
        if let Some(id) = self.win.quick.enter_for.take() {
            self.win.quick.enter_timer.stop();
            let went = self.quick_enter(id);
            if std::mem::take(&mut self.win.quick.enter_then_text) && went {
                // The text behind the line still waits its gap.
                slint::Timer::single_shot(PRELUDE_GAP, move || {
                    with_win(win, Ctl::quick_after_prelude)
                });
            }
        }
    }

    /// The text that waited for its line before it goes now, or once the session took the line: in a conversation that
    /// runs, Claude Code asks "Switch model?" first, and a text pasted into that question is lost. The person picked the
    /// model in the list, so the question gets its Yes; one they moved to No is theirs, and the text is refused.
    fn quick_after_prelude(&mut self) {
        use quick_send::ModelLine;
        if self.win.quick.enter_then_text {
            // Its line's Enter has not gone yet: it comes after that one.
            return;
        }
        let waits = self.win.quick.after_prelude.as_ref().map(|(t, _)| *t);
        // The gate again at every look: a permission prompt may have opened while the text waited, and neither the Yes
        // nor the text's Enter may answer it.
        let (facts, session) = self.quick_facts_of(waits);
        let gate = quick_send::decide(&facts, &session);
        if waits.is_some()
            && let Verdict::Refuse(why) = gate
        {
            self.win.quick.line_since = None;
            self.win.quick.line_said_yes = false;
            if let Some((tab, text)) = self.win.quick.after_prelude.take() {
                let to = To {
                    tab: Some(tab),
                    reply: false,
                };
                self.quick_refuse(why, to, &text);
            }
            self.write_state();
            return;
        }
        let rows = waits.and_then(|id| {
            let panel = self.win.term.panel.as_ref()?;
            let tab = panel.tabs.iter().find(|t| t.id == id)?;
            Some((id, tab.last_rows(LINE_ROWS)))
        });
        let mut asks = false;
        if let Some((id, rows)) = rows {
            let line = self.win.quick.preludes.last().cloned().unwrap_or_default();
            let since = *self.win.quick.line_since.get_or_insert_with(Instant::now);
            let seen = quick_send::after_model_line(&rows, &line);
            asks = matches!(seen, ModelLine::AsksYes | ModelLine::Asks);
            let most = match seen {
                ModelLine::Taken => std::time::Duration::ZERO,
                ModelLine::Quiet => quick_send::LINE_QUIET,
                ModelLine::AsksYes | ModelLine::Asks => quick_send::LINE_ASKS,
            };
            if since.elapsed() < most {
                if seen == ModelLine::AsksYes && !self.win.quick.line_said_yes {
                    log::info!("the session asks before it switches the model: yes");
                    self.win.quick.line_said_yes = true;
                    if !self.quick_enter(id) {
                        return;
                    }
                }
                let win = self.win_id;
                slint::Timer::single_shot(LINE_LOOK, move || {
                    with_win(win, Ctl::quick_after_prelude)
                });
                return;
            }
        }
        self.win.quick.line_since = None;
        self.win.quick.line_said_yes = false;
        if let Some((tab, text)) = self.win.quick.after_prelude.take() {
            if asks {
                let to = To {
                    tab: Some(tab),
                    reply: false,
                };
                self.quick_refuse(Refusal::Waiting, to, &text);
            } else if !self.quick_write(tab, &text) {
                let to = To {
                    tab: Some(tab),
                    reply: false,
                };
                self.quick_refuse(Refusal::NotRunning, to, &text);
            }
            self.write_state();
        }
    }

    /// A text went to an agent with no hooks (Codex, Antigravity): no prompt or stop hook will come,
    /// so the send dot fades, and the first time for this agent's start a card says its replies are in the terminal.
    /// `name`: the agent's, as it was at the send (it may have ended since).
    fn quick_hookless_sent(&mut self, tab: u64, name: &str) {
        if self.win.picker.noticed == Some(tab) {
            self.quick_dot_turn_over();
            self.write_state();
        } else {
            self.win.picker.noticed = Some(tab);
            let mut card = CardModel::replies_in_terminal(name);
            card.to = Some(tab);
            self.show_card(card);
        }
    }

    /// Writes the text as one paste into terminal tab `tab`, and Enter apart a moment later (from a timer, never a wait
    /// here). False when the tab could not take it. A text that waits behind a line typed first (`/model opus`) is
    /// joined by this one: both go after the line, in their order.
    fn quick_write(&mut self, tab: u64, msg: &Msg) -> bool {
        let win = self.win_id;
        if let Some((t, first)) = self.win.quick.after_prelude.as_mut()
            && *t == tab
        {
            *first = first.then(msg);
            return true;
        }
        let text = &quick_attach::compose(&msg.text, &msg.attach);
        // An Enter still due from a send a moment ago goes first, so the two texts stay apart.
        self.quick_flush_enter();
        let Some(id) = self
            .win
            .term
            .panel
            .as_mut()
            .and_then(|p| p.send_text_to(tab, text))
        else {
            return false;
        };
        self.win.quick.dot_tab = Some(id);
        let hookless = self
            .win
            .term
            .panel
            .as_ref()
            .and_then(|p| p.tabs.iter().find(|t| t.id == id))
            .filter(|t| !t.hooked())
            .and_then(|t| t.agent.as_ref())
            .filter(|a| !a.agent.hooks())
            .map(|a| a.agent.name());
        if let Some(name) = hookless {
            // No hook will say what it was asked: the bar's text is its task.
            if let Some(task) = crate::agents::task_of(text) {
                self.win.quick.session(id).task = task;
                self.sync_agents(true);
            }
            // After the send dot came (the bar's motion out).
            slint::Timer::single_shot(HOOKLESS_FADE, move || {
                with_win(win, move |c| c.quick_hookless_sent(id, name));
            });
        }
        // Its prompt hook will say the turn came from the bar (the note asks for the card).
        let s = self.win.quick.session(id);
        let busy = s.turn_on;
        s.bar.sent(text, Instant::now(), busy);
        self.win.quick.sent.push(text.to_string());
        if self.win.quick.sent.len() > SENT_KEPT {
            self.win.quick.sent.remove(0);
        }
        self.win.quick.enter_for = Some(id);
        self.win.quick.enter_then_text = false;
        self.win.quick.enter_timer.start(
            slint::TimerMode::SingleShot,
            quick_send::ENTER_AFTER,
            move || with_win(win, Ctl::quick_enter_due),
        );
        true
    }

    /// The Enter after a paste, into the tab it went to (if that tab is still there and its shell has not ended).
    ///
    /// Every Enter of the bar's goes through here. A permission prompt or a question that opened in that tab since the
    /// paste would take it for its answer: no Enter goes then, now or later (by then the input line may hold something
    /// else), a text behind it stays with the bar, and the card says so. False then.
    fn quick_enter(&mut self, id: u64) -> bool {
        if self.session_facts(Some(id)).waiting {
            log::info!("no Enter for the quick message: terminal tab {id} asks the person");
            self.win.quick.line_since = None;
            self.win.quick.line_said_yes = false;
            if let Some((_, text)) = (self.win.quick.after_prelude).take_if(|(t, _)| *t == id) {
                self.win.quick.keep(&text);
            }
            let (who, open) = self.agent_at(Some(id));
            let mut card = CardModel::no_enter(&who, open);
            card.to = Some(id);
            self.show_card(card);
            self.quick_dot_turn_over();
            self.write_state();
            return false;
        }
        let written = self
            .win
            .term
            .panel
            .as_ref()
            .is_some_and(|p| p.send_enter(id));
        if !written {
            log::info!("the quick message's Enter found no tab {id}");
        }
        true
    }

    /// A text that waited for tab `was`'s session makes room for one of another tab: it was not sent, and the card says
    /// so (one text waits at a time).
    fn text_left(&mut self, was: Option<u64>, text: Msg) {
        log::info!("a waiting quick message made room for one to another agent");
        let (who, open) = self.agent_at(was);
        self.win.quick.keep(&text);
        let mut card = CardModel::made_room(&who, open, !text.of_page());
        card.to = was;
        self.show_card(card);
    }

    /// The agent of terminal tab `tab` as the list names it ("Claude 2"; "The agent" when it is not known), and whether
    /// that tab is open.
    fn agent_at(&self, tab: Option<u64>) -> (String, bool) {
        let panel = self.win.term.panel.as_ref();
        let open = panel.is_some_and(|p| p.tabs.iter().any(|t| Some(t.id) == tab));
        let who = tab
            .and_then(|t| self.win.quick.sessions.get(&t))
            .map(Session::title)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "The agent".to_string());
        (who, open)
    }

    /// A text for the tab a restart is about to close: not sent, and the card says so.
    fn quick_closing(&mut self, to: To, text: &Msg) {
        log::info!("a quick message was not sent: its terminal tab is about to close");
        let (who, _) = self.agent_at(to.tab);
        self.win.quick.keep(text);
        self.show_card(CardModel::closing(&who));
    }

    /// Holds the text for its terminal tab until the session there is ready. A second text while one is held joins it (a
    /// blank line between): both go as one message, none is lost; the wait goes on from the first.
    fn quick_hold(&mut self, to: To, text: &Msg, prelude: Option<Prelude>) {
        let To { tab, reply } = to;
        if self
            .win
            .quick
            .restart
            .as_ref()
            .is_some_and(|r| Some(r.new) != tab)
        {
            self.quick_restart_displaced();
        }
        self.win.quick.dot_tab = tab;
        let held = match self.win.quick.held.take() {
            Some(old) if old.tab == tab => Held {
                tab,
                reply: reply || old.reply,
                msg: old.msg.then(text),
                since: old.since,
                prelude: prelude.or(old.prelude),
            },
            old => {
                if let Some(h) = old {
                    self.text_left(h.tab, h.msg);
                }
                Held {
                    tab,
                    reply,
                    msg: text.clone(),
                    since: Instant::now(),
                    prelude,
                }
            }
        };
        self.win.quick.held = Some(held);
        self.set_tick_rate();
        self.write_state();
    }

    /// The terminal's tick: a held text goes to its own tab once the session there is ready, or gives up with a card,
    /// whatever tab is in front (a click in the agent list changes that). A text with a line before it waits while a
    /// turn runs, with no time limit (the turn may be long); its wait starts again at the turn's end.
    pub(crate) fn quick_hold_tick(&mut self) {
        let Some((to, since, prelude)) = self
            .win
            .quick
            .held
            .as_ref()
            .map(|h| (h.tab, h.since, h.prelude.is_some()))
        else {
            return;
        };
        // With its tab gone (the command ran and exited) the facts are none: refused.
        let (tab, session) = self.quick_facts_of(to);
        match quick_send::held(&tab, &session, since.elapsed()) {
            Verdict::Hold | Verdict::Start => {}
            Verdict::Send { queued: true } if prelude => {
                if let Some(h) = self.win.quick.held.as_mut() {
                    h.since = Instant::now();
                }
            }
            Verdict::Send { .. } => {
                if let Some(h) = self.win.quick.held.take() {
                    let written = to.is_some_and(|t| match h.prelude.as_ref() {
                        Some(p) => self.quick_write_prelude(t, p, &h.msg),
                        None => self.quick_write(t, &h.msg),
                    });
                    if written {
                        self.win.quick.page_start = None;
                        if self.win.quick.restart.as_ref().map(|r| r.new) == to {
                            self.quick_restart_done();
                        }
                    } else {
                        let whom = To {
                            tab: h.tab,
                            reply: h.reply,
                        };
                        self.quick_hold_refused(Refusal::NotRunning, whom, &h.msg);
                    }
                    self.write_state();
                }
            }
            Verdict::Refuse(why) => {
                if let Some(h) = self.win.quick.held.take() {
                    let whom = To {
                        tab: h.tab,
                        reply: h.reply,
                    };
                    self.quick_hold_refused(why, whom, &h.msg);
                }
            }
        }
    }

    /// The text for `to` was not sent: the card says why, its button acts on that tab, and it keeps the text for its
    /// "Start". It names the agent that waits, or the one picked in the bar (which "Start" starts).
    fn quick_refuse(&mut self, why: Refusal, to: To, text: &Msg) {
        log::info!("a quick message was not sent: {why:?}");
        if text.of_page() {
            let who = self.agent_name(to.tab);
            let started =
                to.tab.is_some() && self.win.quick.page_start.map(|(new, _)| new) == to.tab;
            // It runs and is not ready: it may ask the person something first.
            let up = why != Refusal::Waiting
                && (self.term_tab(to.tab))
                    .is_some_and(|t| (started && t.runs()) || t.claude_comes());
            let gone = why != Refusal::Waiting && !up && self.quick_page_start_undo(to.tab);
            (self.win.quick.refused, self.win.quick.page_start) = (None, None);
            let open = !gone && self.agent_at(to.tab).1;
            let mut card = if up {
                CardModel::page_not_ready(&who)
            } else {
                CardModel::page_refused(why, &who, open)
            };
            card.to = to.tab.filter(|_| open);
            self.show_card(card);
            return;
        }
        self.win.quick.refused = Some((to.tab, text.clone()));
        self.win.quick.keep(text);
        let (who, open) = self.agent_at(to.tab);
        if to.reply {
            let mut card = CardModel::reply_refused(why, &who, open);
            card.to = to.tab;
            self.show_card(card);
            return;
        }
        let name = self.win.picker.pick.agent.name().to_string();
        let known = self.win.quick.sessions.get(&to.tab.unwrap_or(0));
        let name = match known.map(Session::title) {
            Some(waits) if why == Refusal::Waiting && !waits.is_empty() => waits,
            _ => name,
        };
        let mut card = CardModel::refused_for(why, &name);
        card.to = to.tab;
        self.show_card(card);
    }

    /// The agent that a page's errors started in tab `tab` did not come: the tab closes, and the one that was in front is
    /// there again. False when it is another tab or one the person typed into, or that one is gone.
    fn quick_page_start_undo(&mut self, tab: Option<u64>) -> bool {
        let Some((new, was)) = self.win.quick.page_start.take() else {
            return false;
        };
        let used = self.term_tab(tab).is_some_and(TermTab::typed_in);
        if Some(new) != tab || used || !self.agent_at(Some(was)).1 {
            return false;
        }
        let front = front_after(self.front_tab(), new, was);
        self.close_term_tab(new, front);
        self.prune_sessions();
        self.sync_picker();
        true
    }

    /// An agent of this window waits for the person, who is in another window: that one says so too, or the card would
    /// stay unseen behind it. (A reply does not: it can wait.)
    fn show_card_afar(&mut self, card: &CardModel) {
        let (here, front) = (self.win_id, self.shell.front());
        // A chat's comes in the window in front by itself.
        let chat = card.from.is_some_and(crate::chat_quick::is_chat);
        if !card.blocking || card.from.is_none() || front == here || chat {
            return;
        }
        let who = card
            .from
            .and_then(|t| self.win.quick.sessions.get(&t))
            .map(Session::title)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| card.start_name.clone());
        let hush = self.shell.private_window(here) && !self.shell.private_window(front);
        let afar = card.afar(&who, hush);
        if self.select(front) {
            self.show_card(afar);
            self.select(here);
        }
    }

    /// A card for the corner: on show now, or behind another agent's (`card_queue.rs`).
    pub(crate) fn show_card(&mut self, card: CardModel) {
        let (mood, from) = (card.mood, card.from);
        if !self.win.quick.queue.asked_already(&card) {
            self.show_card_afar(&card);
        }
        let shown = self.win.quick.queue.push(card);
        log::info!(
            "card: {} ({})",
            if shown { "shown" } else { "waits" },
            mood.word()
        );
        if shown {
            self.win.quick.cards += 1;
        }
        // The line that says how many wait changes too.
        self.sync_card();
        // A send dot that waits for it goes into the card's corner (the card is placed by now), or fades when the card
        // waits behind another one.
        if from.is_none_or(|t| self.dot_is(t)) {
            if shown {
                self.quick_dot_card();
            } else {
                self.quick_dot_turn_over();
            }
        }
        self.write_state();
    }

    /// The card on show goes, and the next one that waits comes.
    pub(crate) fn card_next(&mut self) {
        self.win.quick.queue.close(Instant::now());
        self.card_changed();
    }

    /// Nothing waits for the person in terminal tab `tab` any more: its question and "needs you" cards go, in every
    /// window (the one in front may show it too).
    pub(crate) fn drop_blocking(&mut self, tab: u64) {
        self.each_window(|c| {
            let more = c.win.quick.queue.more();
            if c.win.quick.queue.drop_blocking(tab, Instant::now()) {
                c.card_changed();
            } else if more != c.win.quick.queue.more() {
                c.sync_card();
            }
        });
    }

    /// Another card is on show, or none.
    pub(crate) fn card_changed(&mut self) {
        if self.win.quick.queue.shown.is_some() {
            self.win.quick.cards += 1;
        }
        self.sync_card();
    }

    /// A turn of Claude's began in terminal tab `tab` (the prompt hook): whether its prompt is one the bar wrote
    /// (`prompt`: its key, when the hook had one; `task`: its first line). No menu waits once a prompt was submitted.
    pub(crate) fn quick_turn_start(
        &mut self,
        tab: u64,
        prompt: Option<&str>,
        task: Option<&str>,
    ) -> bool {
        let quick = self.win.quick.turn_start(tab, prompt, task, Instant::now());
        self.drop_blocking(tab);
        if quick && self.dot_is(tab) {
            // The bar's own prompt began its turn: the send dot takes this turn's events.
            self.quick_dot_arm();
        }
        self.agents_changed();
        quick
    }

    /// A turn of Claude's ended in terminal tab `tab` (the stop hook's `params`): see [`QuickUi::turn_stop`]. With no
    /// card, a send dot that waits for it fades.
    pub(crate) fn quick_turn_stop(&mut self, tab: u64, params: &serde_json::Value) {
        let card = self.win.quick.turn_stop(tab, params);
        self.drop_blocking(tab);
        match card {
            Some(c) => self.show_card(CardModel {
                from: Some(tab),
                ..c
            }),
            None => {
                if self.dot_is(tab) {
                    self.quick_dot_turn_over();
                }
            }
        }
        self.agents_changed();
    }

    /// Escape was pressed in terminal tab `tab`: see [`QuickUi::escaped`].
    pub(crate) fn quick_escaped(&mut self, tab: u64) {
        self.win.quick.escaped(tab);
        self.drop_blocking(tab);
        if self.dot_is(tab) {
            self.quick_dot_turn_over();
        }
        self.agents_changed();
    }

    /// The helper's `card` request (`show_card`) from terminal tab `tab`: the reply card.
    pub(crate) fn helper_card(
        &mut self,
        tab: Option<u64>,
        params: &serde_json::Value,
    ) -> Result<(), String> {
        let tab = tab.ok_or("the terminal tab is closed")?;
        let card = CardModel::from_card(params)?;
        self.win.quick.session(tab).carded = true;
        self.show_card(CardModel {
            from: Some(tab),
            ..card
        });
        Ok(())
    }

    /// The helper's `question` request from terminal tab `tab`: see [`QuickUi::question`].
    pub(crate) fn helper_question(
        &mut self,
        tab: Option<u64>,
        params: &serde_json::Value,
    ) -> Result<(), String> {
        let Some(tab) = tab else {
            return Ok(());
        };
        match self.win.quick.question(tab, params)? {
            Some(c) => self.show_card(CardModel {
                from: Some(tab),
                ..c
            }),
            None => self.drop_blocking(tab),
        }
        self.agents_changed();
        Ok(())
    }

    /// The helper's `session` request: its MCP server (`pid`), started by a Claude Code session in terminal tab `term`
    /// (its `FB_TERM_ID`), runs. The bar sends to that tab for as long as the process runs.
    pub(crate) fn helper_session(&mut self, params: &serde_json::Value) -> Result<(), String> {
        let (term, pid) = crate::helper::session_params(params).ok_or("give term and pid")?;
        let mut known = false;
        self.each_window(|c| {
            known |= c
                .win
                .term
                .panel
                .as_mut()
                .is_some_and(|p| p.ai_started(term, pid));
        });
        if !known {
            return Err("no such terminal tab or process".to_string());
        }
        log::info!("an AI session runs in terminal tab {term}");
        // A text held for this session may go now.
        self.each_window(Ctl::quick_hold_tick);
        self.write_state();
        Ok(())
    }

    /// The helper's `notice` request from terminal tab `tab`: see [`QuickUi::notice`].
    pub(crate) fn helper_notice(&mut self, tab: Option<u64>, params: &serde_json::Value) {
        let Some(tab) = tab else {
            return;
        };
        let ends = ends_turn(params);
        match self.win.quick.notice(tab, params) {
            // A send dot that waits goes into the card.
            Some(c) => self.show_card(CardModel {
                from: Some(tab),
                ..c
            }),
            None => {
                if ends {
                    self.drop_blocking(tab);
                    if self.dot_is(tab) {
                        self.quick_dot_turn_over();
                    }
                }
            }
        }
        self.agents_changed();
    }

    /// The card's button. It acts on the tab the card is about, not on the one in front.
    pub(crate) fn card_action(&mut self, action: CardAction) {
        let shown = self.win.quick.queue.shown.as_ref();
        let about = shown.and_then(|c| c.from.or(c.to)).filter(|&t| t > 0);
        self.card_next();
        match action {
            CardAction::OpenTerminal if about.is_some() => {
                self.open_agent(about.unwrap_or(0));
            }
            CardAction::OpenTerminal => self.terminal_to_front(),
            CardAction::OpenChat => self.chat_open_key(about),
            CardAction::StartClaude => {
                let refused = self.win.quick.refused.take();
                // The tab the text was for, in front again. Closed since: a new one, never the tab in front.
                let to = refused.as_ref().and_then(|(t, _)| *t);
                let closed = to.is_some_and(|t| !self.agent_at(Some(t)).1);
                if let Some(panel) = self.win.term.panel.as_mut()
                    && let Some(i) = panel.tabs.iter().position(|t| Some(t.id) == to)
                    && i != panel.active
                {
                    panel.pick(i);
                }
                let (tab, _) = self.quick_facts();
                let started =
                    if !closed && tab.tab && !tab.ended && !quick_send::may_type_start(&tab) {
                        // Since the card came, the tool started (or is starting, or a program with bracketed paste
                        // runs): the start command would land in its input box as a prompt. The text waits for it.
                        true
                    } else {
                        match self.quick_start_cmd() {
                            Some(start) => {
                                // Not into a program that runs there (a dev server): then a tab of its own.
                                let typed = self.win.term.panel.as_mut().is_some_and(|p| {
                                    !closed && !p.front_runs() && p.start_in_front(start.clone())
                                });
                                let started = typed || self.start_terminal_hidden(start);
                                if started {
                                    self.picker_ran(None);
                                }
                                started
                            }
                            None => false,
                        }
                    };
                match refused {
                    Some((_, text)) if started => {
                        let left = self.win.qwin.text();
                        self.win.quick.went(&text.own, &left);
                        let tab = self.front_tab();
                        self.quick_hold(To { tab, reply: false }, &text, None);
                    }
                    Some((tab, text)) => {
                        let to = To { tab, reply: false };
                        self.quick_refuse(Refusal::NotRunning, to, &text);
                    }
                    None => {}
                }
            }
        }
        // The terminal can take its time to open, and the clicks made meanwhile wait.
        self.win.quick.queue.click_done(Instant::now());
        self.sync_card();
        self.write_state();
    }

    /// The e2e state's `quick` part: the shell's state, the bar as drawn, its window, and the sends.
    pub(crate) fn quick_json(&self, app: &AppWindow) -> serde_json::Value {
        let mut v = self.win.quick.json();
        // Of the session in the terminal's tab in front.
        let front = self.front_tab();
        let s = self
            .win
            .quick
            .sessions
            .get(&front.unwrap_or(0))
            .or_else(|| self.win.quick.sessions.get(&0));
        v["waiting"] = serde_json::json!(s.is_some_and(Session::waiting));
        v["bar_turn"] = serde_json::json!(s.is_some_and(|s| s.bar_turn));
        v["bar_sends"] = serde_json::json!(s.map_or(0, |s| s.bar.len()));
        v["busy"] = serde_json::json!(s.is_some_and(|s| s.turn_on));
        v["state"] = serde_json::json!(match self.shell.quick() {
            shell::Omni::Closed => "closed",
            shell::Omni::Open => "open",
            shell::Omni::Closing => "closing",
        });
        let w = self.win.qwin.slint_window().is_some();
        v["drawn"] = serde_json::json!(w && self.win.qwin.shown && self.win.qwin.presents > 0);
        v["focused"] = serde_json::json!(self.win.qwin.focused());
        v["text"] = serde_json::json!(self.win.qwin.text());
        // How far the open is (1: fully open), and the pinch.
        v["shown"] = serde_json::json!(if self.win.qwin.shown {
            self.win.qwin.t
        } else {
            0.0
        });
        v["sent_motion"] = serde_json::json!(matches!(
            self.win.qwin.motion,
            crate::quick_window::Motion::Pinch { .. }
        ));
        v["label"] = serde_json::json!(self.quick_label());
        v["box"] = self.quick_box();
        v["backdrop"] = serde_json::json!(app.get_quick_backdrop());
        // How often the window lost the keys and took them back, and the window that has the keys now.
        v["blurs"] = serde_json::json!(self.win.qwin.blurs);
        v["take_backs"] = serde_json::json!(self.win.qwin.take_backs);
        v["keys_at"] = serde_json::json!(fb_win::page_key::focused_class());
        v["timing"] = self.win.quick.stamps.json();
        v["window"] = self.quick_window_json();
        v["attach"] = self.attach_json();
        v
    }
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

    /// Audit 2026-12-23: a text typed in the bar was lost by Escape, a click outside or a refused send.
    #[test]
    fn the_bar_opens_with_the_text_that_was_not_sent() {
        let mut q = QuickUi::new();
        assert_eq!(q.open_text(""), "");
        assert_eq!(q.open_text("half a thought"), "half a thought");
        // Sent: gone, once.
        q.sent_out = true;
        assert_eq!(q.open_text("hello"), "");
        assert_eq!(q.open_text("next"), "next");
        // Held, then refused: back, unless something else was typed; then it comes after that.
        q.sent_out = true;
        q.keep(&Msg::own("held"));
        assert_eq!(q.open_text("held"), "held");
        q.keep(&Msg::own("held"));
        assert_eq!(q.open_text("typed since"), "typed since");
        assert_eq!(q.open_text(""), "held");
        assert_eq!(q.open_text(""), "");
        // Sent by the card's button after all.
        q.keep(&Msg::own("again"));
        q.went("again", "again");
        assert_eq!(q.open_text("again"), "");
    }

    /// Audit 2026-12-25: the second text that was not sent took the place of the first, whose card said it was kept.
    #[test]
    fn every_text_that_was_not_sent_is_kept() {
        let mut q = QuickUi::new();
        q.keep(&Msg::own("the reply"));
        // Half a message was in the field; its send is refused too, and it stays in the field.
        assert_eq!(q.open_text("half"), "half");
        q.keep(&Msg::own("half"));
        q.drop_draft("half");
        assert_eq!(q.open_text("half"), "half");
        assert_eq!(q.open_text(""), "the reply");
        assert_eq!(q.open_text(""), "");
        // Two replies: the last one first, each once, with what went with it.
        let a = Attachment::selection(("T", "https://a.test/"), "x", false).unwrap();
        for m in [
            &Msg {
                attach: vec![a.clone()],
                ..Msg::own("one")
            },
            &Msg::own("two"),
            &Msg::own("two"),
        ] {
            q.keep(m);
        }
        assert_eq!(q.attached_mut().count(), 1);
        assert_eq!(q.open_text(""), "two");
        assert!(q.attach.list.is_empty());
        assert_eq!(q.open_text(""), "one");
        assert_eq!(q.attach.list, [a]);
        assert_eq!(q.open_text(""), "");
    }

    /// What is attached goes with its text: joined, kept, brought back and gone together (quick-message.md 2.9).
    #[test]
    fn what_is_attached_stays_with_its_text() {
        let a = |t: &str| Attachment::selection(("T", "https://a.test/"), t, false).unwrap();
        let with = |text: &str, t: &str| Msg {
            attach: vec![a(t)],
            ..Msg::own(text)
        };
        let both = with("one", "x").then(&with("two", "y"));
        assert_eq!(both.text, "one\n\ntwo");
        assert_eq!(both.attach, [a("x"), a("y")]);
        // A command never leads words that carry something of a page.
        assert_eq!(
            Msg::own("/clear").then(&with("two", "y")).text,
            "two\n\n/clear"
        );
        assert_eq!(Msg::own("/a").then(&Msg::own("b")).text, "/a\n\nb");
        // Nor a page's errors.
        for c in ["/clear", "!ls"] {
            let both = Msg::own(c).then(&Msg::page("The page shows 3 errors"));
            assert_eq!(both.text, format!("The page shows 3 errors\n\n{c}"));
            assert_eq!(both.own, c);
        }
        // The words are cut, never what is attached.
        let long = with(&"w".repeat(shell::QUICK_TEXT_MAX), "x").then(&Msg::own("more"));
        assert_eq!(long.text.chars().count(), shell::QUICK_TEXT_MAX);
        let said = quick_attach::compose(&long.text, &long.attach);
        assert!(said.ends_with(crate::helper::END));

        let mut q = QuickUi::new();
        q.attach.list = vec![a("x")];
        assert_eq!(q.open_text("typed"), "typed");
        assert_eq!(q.attach.list.len(), 1, "typed text keeps it");
        q.open_text(" ");
        assert!(q.attach.list.is_empty(), "with nothing typed it goes");
        // A command went without it: it waits for the next words.
        q.attach.list = vec![a("x")];
        q.sent_out = true;
        assert_eq!(q.open_text("/clear"), "");
        assert_eq!(q.attach.list.len(), 1);
        q.attach.list.clear();
        q.keep(&with("one", "y"));
        assert_eq!(q.attached_mut().count(), 1);
        assert_eq!(q.open_text(""), "one");
        assert_eq!(q.attach.list, [a("y")]);
        // The card's button sent it after all.
        q.went("one", "one");
        assert_eq!(q.open_text("one"), "");
        assert!(q.attach.list.is_empty());
        // The page's errors carry nothing and take nothing.
        q.keep(&with("mine", "y"));
        q.keep(&Msg::page("errors"));
        assert_eq!(q.open_text(""), "mine");
        assert_eq!(q.attach.list.len(), 1);
    }

    /// Review of PR 52: a line held for the old agent (Claude's `/model opus`) never reaches the new one, and the new
    /// agent gets the whole wait.
    #[test]
    fn a_restart_drops_the_old_agent_s_line_and_waits_anew() {
        let t0 = Instant::now();
        let later = t0 + std::time::Duration::from_secs(9);
        let claude = Prelude {
            line: "/model opus".into(),
            run: Running {
                agent: crate::quick_agent::Agent::Claude,
                model: "opus".into(),
            },
        };
        let old = Held {
            tab: Some(1),
            reply: false,
            msg: Msg::own("one"),
            since: t0,
            prelude: Some(claude),
        };
        let h = restart_hold(Some(2), Some(old), None, &Msg::own("two"), later);
        assert_eq!(
            h,
            Held {
                tab: Some(2),
                reply: false,
                msg: Msg::own("one\n\ntwo"),
                since: later,
                prelude: None
            }
        );
        // A text that waited behind a line goes first.
        let zero = Some(Msg::own("zero"));
        let h = restart_hold(None, None, zero, &Msg::own("two"), later);
        assert_eq!(h.msg.text, "zero\n\ntwo");
        let x = Msg::own("x");
        assert_eq!(restart_hold(None, None, None, &x, later).msg, x);
    }

    /// Review of PR 192: a page's errors that were held and then refused took the place of the person's kept text.
    #[test]
    fn a_page_s_errors_never_become_the_bar_s_text() {
        let mut q = QuickUi::new();
        q.keep(&Msg::own("mine"));
        let page = Msg::page("The page shows 3 errors");
        q.keep(&page);
        assert_eq!(q.open_text(""), "mine");
        // Joined by a text of the person's while they waited: that part alone comes back.
        let both = page.then(&Msg::own("and this")).then(&Msg::own("too"));
        assert_eq!(both.text, "The page shows 3 errors\n\nand this\n\ntoo");
        q.keep(&both);
        assert_eq!(q.open_text(""), "and this\n\ntoo");
        assert_eq!(Msg::own("a").then(&page).own, "a");
        for why in [Refusal::Waiting, Refusal::NotRunning, Refusal::NotLinked] {
            let c = CardModel::page_refused(why, "Claude", true);
            assert!(c.verdict.ends_with("errors were not sent."));
            assert_eq!(c.action, Some(CardAction::OpenTerminal));
        }
        let c = CardModel::page_not_ready("Claude");
        assert!(c.verdict.ends_with("errors were not sent.") && !c.verdict.contains("failed"));
        assert_eq!(c.action, Some(CardAction::OpenTerminal));
        let room = CardModel::made_room("Claude", false, false);
        assert!(!room.verdict.contains("keeps"), "{}", room.verdict);
    }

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
    }

    /// Review of PR 190: a reply refused for one agent offered to start another with it.
    #[test]
    fn a_refused_reply_names_its_own_agent_and_starts_none() {
        for why in [Refusal::Waiting, Refusal::NotRunning, Refusal::NotLinked] {
            let c = CardModel::reply_refused(why, "Claude 2", true);
            assert!(c.title.starts_with("Claude 2 is "), "{}", c.title);
            assert_eq!(c.action, Some(CardAction::OpenTerminal));
            // Its tab closed: no button, and no name of an agent that is not there.
            let c = CardModel::reply_refused(why, "The agent", false);
            assert_eq!((c.title.as_str(), c.action), ("That agent is gone", None));
            assert!(c.verdict.contains("bar keeps it"));
        }
        assert_eq!(CardModel::closing("Claude").action, None);
    }

    #[test]
    fn a_question_from_another_window_says_who_asks_and_what() {
        let mut q = QuickUi::new();
        let mut card = q.question(2, &asks()).unwrap().unwrap();
        card.from = Some(2);
        let hushed = card.afar("Claude 2", true);
        assert_eq!(
            (hushed.title.as_str(), hushed.verdict.as_str()),
            (
                "Claude 2 needs you",
                "A prompt in the terminal waits for your answer."
            )
        );
        assert_eq!((hushed.body, hushed.from), (None, Some(2)));
        let c = card.afar("Claude 2", false);
        assert_eq!(
            (c.title.as_str(), c.verdict.as_str()),
            ("Claude 2 needs you", "Which?")
        );
        assert_eq!(
            (c.kind, c.from, c.blocking),
            (CardKind::Notice, Some(2), true)
        );
        assert_eq!(c.action, Some(CardAction::OpenTerminal));
    }

    /// Audit 2026-12-25: Codex was "Codex 2" for good after a change of its model.
    #[test]
    fn a_restarted_agent_takes_the_old_one_s_number() {
        let mut q = QuickUi::new();
        for (tab, number) in [(1, 1), (2, 2)] {
            let s = q.session(tab);
            s.agent = Some((crate::quick_agent::Agent::Codex, "Codex".into()));
            s.number = number;
        }
        let taken = |q: &QuickUi| {
            let mut all = Vec::new();
            q.note_numbers(&mut all);
            let mut all: Vec<u32> = all.into_iter().map(|(_, n)| n).collect();
            all.sort_unstable();
            all
        };
        assert_eq!(taken(&q), [1, 2]);
        q.restart = Some(Restart {
            old: 1,
            new: 3,
            name: "Codex".into(),
        });
        assert_eq!(taken(&q), [2]);
        assert_eq!(crate::agents::free_number(&taken(&q)), 1);
    }

    #[test]
    fn a_restart_s_end_leaves_the_tab_the_person_went_to() {
        // Old 1, new 2: the new one takes the old one's place, and only that.
        assert_eq!(front_after(Some(2), 1, 2), Some(2));
        assert_eq!(front_after(Some(1), 1, 2), Some(2));
        assert_eq!(front_after(Some(3), 1, 2), Some(3));
        assert_eq!(front_after(None, 1, 2), None);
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
        // A title of marks only.
        assert_eq!(CardModel::from_reply("---\ntext").title, "Claude replied");
    }

    #[test]
    fn the_bar_s_turn_gets_one_card() {
        let t0 = Instant::now();
        let mut q = QuickUi::new();
        let start = |q: &mut QuickUi, p: &str| q.turn_start(1, Some(p), None, t0);
        let stop = |q: &mut QuickUi, p: serde_json::Value| q.turn_stop(1, &p);
        // A prompt the bar did not write: no card at its end.
        assert!(!start(&mut q, "typed"));
        assert_eq!(
            stop(
                &mut q,
                serde_json::json!({"phase": "stop", "message": "Hi"})
            ),
            None
        );
        // The bar's prompt with no show_card: the card from the last message.
        q.session(1).bar.sent("find a cable", t0, false);
        assert!(start(&mut q, &crate::helper::prompt_key("find a cable")));
        let c = stop(
            &mut q,
            serde_json::json!({"phase": "stop", "message": "Kjell, 189 kr."}),
        )
        .unwrap();
        assert_eq!(c.title, "Kjell, 189 kr.");
        assert!(!q.session(1).bar_turn);
        // A second stop (a stop hook continued the turn) makes none.
        assert_eq!(
            stop(&mut q, serde_json::json!({"phase": "stop", "again": true})),
            None
        );
        // The bar's prompt with show_card: no second card.
        q.session(1).bar.sent("again", t0, false);
        assert!(start(&mut q, "again"));
        q.session(1).carded = true;
        assert_eq!(
            stop(&mut q, serde_json::json!({"phase": "stop", "message": "x"})),
            None
        );
        // A continued turn's stop of a bar turn with no card: none either (the first stop made it).
        q.session(1).bar.sent("third", t0, false);
        assert!(start(&mut q, "third"));
        assert_eq!(
            stop(&mut q, serde_json::json!({"phase": "stop", "again": true})),
            None
        );
    }

    fn asks() -> serde_json::Value {
        serde_json::json!({"phase": "open", "questions": [
            {"question": "Which?", "header": "Pick", "multi": false, "options": [
                {"n": 1, "label": "A", "description": "", "suggested": true}, {"n": 2, "label": "B"}
            ]}
        ]})
    }

    fn permission() -> serde_json::Value {
        serde_json::json!({"kind": "permission_prompt", "message": "Claude needs your permission to use Bash"})
    }

    #[test]
    fn a_question_or_a_permission_prompt_makes_the_bar_wait() {
        let mut q = QuickUi::new();
        let waits = |q: &mut QuickUi| q.session(1).waiting();
        let card = q.question(1, &asks()).unwrap().unwrap();
        assert!(waits(&mut q));
        assert_eq!(card.kind, CardKind::Question);
        assert!(card.blocking);
        assert_eq!(card.title, "Which?");
        assert_eq!(card.questions[0].options[0].n, 1);
        assert!(card.questions[0].options[0].suggested);
        assert!(!card.questions[0].options[1].suggested);
        assert_eq!(card.to_json()["questions"][0]["options"][1]["label"], "B");
        // A permission notification for the same wait keeps it a question (the queue leaves its card out).
        assert!(q.notice(1, &permission()).is_some_and(|c| c.blocking));
        assert_eq!(q.session(1).wait, Wait::Question);
        // Answered: the bar sends again.
        assert_eq!(
            q.question(1, &serde_json::json!({"phase": "done"})),
            Ok(None)
        );
        assert!(!waits(&mut q));
        assert!(
            q.question(1, &serde_json::json!({"phase": "open"}))
                .is_err()
        );
        assert!(q.question(1, &serde_json::json!({})).is_err());
        // A permission prompt alone: the "Claude needs you" card.
        let c = q.notice(1, &permission()).unwrap();
        assert!(waits(&mut q));
        assert_eq!(c.title, "Claude needs you");
        assert_eq!(c.verdict, "Claude needs your permission to use Bash");
        assert_eq!(c.action, Some(CardAction::OpenTerminal));
        // The next prompt or the turn's end clears the wait.
        q.turn_start(1, None, None, Instant::now());
        assert!(!waits(&mut q));
        q.notice(1, &permission());
        q.turn_stop(1, &serde_json::json!({"phase": "stop"}));
        assert!(!waits(&mut q));
        // An interrupted turn has no stop hook: Claude idle ends the turn and the wait it left, with no card, and a
        // long text queued behind it is due now (its paste line is taken for it).
        let idle = serde_json::json!({"kind": "idle_prompt", "message": "Claude is waiting for your input"});
        let pasted = Some("[Pastedtext#1+40lines]");
        q.session(1).turn_on = true;
        q.session(1).bar.sent("queued", Instant::now(), true);
        q.notice(1, &permission());
        assert_eq!(q.notice(1, &idle), None);
        assert!(!waits(&mut q) && !q.session(1).turn_on);
        assert!(q.session(1).bar.take(pasted, Instant::now()));
        // Escape does the same.
        q.session(1).bar.sent("queued", Instant::now(), true);
        assert!(
            !q.session(1).bar.take(pasted, Instant::now()),
            "not due yet"
        );
        q.escaped(1);
        assert!(q.session(1).bar.take(pasted, Instant::now()));
        // The permission hook comes at once: the wait, no card (the notification's card comes later if unanswered).
        let asked = serde_json::json!({"kind": crate::helper::PERMISSION_ASKED});
        assert_eq!(q.notice(1, &asked), None);
        assert!(waits(&mut q));
        // Answered by a key meanwhile: no late card, and the bar still refuses. The next prompt asks again.
        assert!(q.session(1).typed("1"));
        assert_eq!(q.notice(1, &permission()), None);
        assert!(waits(&mut q));
        q.notice(1, &asked);
        assert!(q.notice(1, &permission()).is_some());
        // Escape in the terminal closes a menu and stops a turn.
        q.session(1).bar_turn = true;
        q.escaped(1);
        assert!(!waits(&mut q) && !q.session(1).bar_turn);
        // Kinds that say nothing of a prompt change nothing.
        q.notice(1, &asked);
        assert_eq!(
            q.notice(1, &serde_json::json!({"kind": "auth_success"})),
            None
        );
        assert!(waits(&mut q));
    }

    #[test]
    fn one_agents_stop_leaves_another_agents_wait() {
        let mut q = QuickUi::new();
        let t0 = Instant::now();
        q.turn_start(1, None, Some("Fix the tests"), t0);
        q.turn_start(2, None, Some("Write the report"), t0);
        q.question(2, &asks()).unwrap();
        q.turn_stop(1, &serde_json::json!({"phase": "stop"}));
        q.escaped(1);
        assert!(q.session(2).waiting() && q.session(2).turn_on);
        assert!(!q.session(1).waiting() && !q.session(1).turn_on);
        // Nor does a text the bar wrote to one match a prompt of the other.
        q.session(1).bar.sent("hello there", t0, false);
        assert!(!q.turn_start(2, Some("hellothere"), None, t0));
        assert!(q.turn_start(1, Some("hellothere"), None, t0));
    }

    #[test]
    fn what_came_before_the_first_tab_goes_to_it() {
        let mut q = QuickUi::new();
        q.question(0, &asks()).unwrap();
        q.adopt(0);
        q.adopt(3);
        assert!(q.session(3).waiting() && !q.sessions.contains_key(&0));
        // Never over a session the tab has.
        q.session(0).turn_on = true;
        q.adopt(3);
        assert!(q.session(3).waiting() && !q.session(3).turn_on);
    }
}
