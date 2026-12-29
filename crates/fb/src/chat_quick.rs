//! The chat's side of the quick message bar, the corner cards and the localhost button (docs/chat-plan.md step 4).
//!
//! A chat has a number ([`Key`]) beside its id, far from every terminal tab's: the card queue and the send dot take it
//! where they take a terminal tab's, and nothing they do for one lands in the other.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use fb_agents::chat::{Item, State};
use fb_agents::{Ask, AskKind, End, Reply};
use serde_json::Value;

use crate::chat_files::With;
use crate::chat_glue::ANSWER_AFTER;
use crate::chat_list::One;
use crate::chat_tools;
use crate::helper::{self, CARD_TITLE_MAX, CARD_VERDICT_MAX};
use crate::quick_agent::{Agent, Pick, Running};
use crate::quick_attach::{self, Attachment};
use crate::quick_glue::{
    CardAction, CardKind, CardModel, Mood, Msg, Question, QuestionOption, Sent,
};
use crate::shell::WinId;
use crate::{Ctl, library};

/// Terminal tabs count up from 1, a million a window: no window has these.
pub const KEYS: u64 = 9_000_000_000_001;
/// A quick message goes on in the last chat for this long.
const GOES_ON: Duration = Duration::from_secs(3600);

/// A chat's number for this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(pub u64);

impl Default for Key {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(KEYS);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

pub fn is_chat(key: u64) -> bool {
    key >= KEYS
}

/// What a chat owes the person outside its panel.
#[derive(Default)]
pub struct Told {
    /// The window its last quick message came from, and that message's id.
    win: Option<WinId>,
    msg: String,
    /// The next turn is a quick message's that nobody sees in the panel: its prompt note asks for a card.
    pub quick: bool,
    /// That message's own turn runs.
    mine: bool,
    /// A card of the turn that runs came already.
    carded: bool,
    /// The question a card was made for, or that the person saw in the panel.
    pub ask: String,
}

/// What the cards and the send dot hear of a chat, in the order it happened.
#[derive(Debug, PartialEq)]
pub enum News {
    /// The quick message's own turn began.
    Began,
    /// A turn ended with this text; `carded`: Claude made its card; `mine`: the quick message is done with.
    Over {
        text: String,
        end: End,
        carded: bool,
        mine: bool,
    },
}

impl Told {
    /// Message `msg` went from the bar of window `win`; `quick`: nobody sees the chat. A turn that runs is not its own.
    pub fn sent(&mut self, win: WinId, msg: String, quick: bool) {
        (self.win, self.msg) = (Some(win), msg);
        (self.quick, self.mine) = (quick, false);
    }

    pub fn took(&mut self, msg: &str) -> Option<News> {
        // Taken into a turn that runs: a card from before it says nothing about this message.
        self.carded = false;
        if self.msg.is_empty() || msg != self.msg {
            return None;
        }
        self.mine = true;
        Some(News::Began)
    }

    /// An answer of `chat` ended; `idle`: and no message waits there.
    pub fn over(&mut self, chat: &fb_agents::Chat, idle: bool) -> Option<News> {
        let carded = std::mem::take(&mut self.carded);
        let mine = std::mem::take(&mut self.mine) || idle;
        if mine {
            (self.quick, self.msg) = (false, String::new());
        }
        chat.items.iter().rev().find_map(|i| match i {
            Item::Answer {
                text, end: Some(e), ..
            } => Some(News::Over {
                text: text.clone(),
                end: e.clone(),
                carded,
                mine,
            }),
            _ => None,
        })
    }

    pub fn win(&self) -> Option<WinId> {
        self.win
    }
}

/// The chat a quick message goes on in, of `(id, the person's last message, its last change)`: the one
/// the person wrote in last, unless nothing happened there for long at `now` (ms).
fn goes_on<'a>(all: impl Iterator<Item = (&'a str, i64, i64)>, now: i64) -> Option<&'a str> {
    all.max_by_key(|c| c.1)
        .filter(|c| now - c.2 < GOES_ON.as_millis() as i64)
        .map(|c| c.0)
}

/// What the chat shows for a message: the person's words, and a short line for each thing of the page that goes along.
fn shown(words: &str, attach: &[Attachment]) -> String {
    let mut out = words.to_string();
    for a in attach {
        out += &format!("\n\nWith it: {}", a.label());
    }
    out.trim_start().to_string()
}

/// A page's errors without the marks that are for the tool only.
fn shown_errors(text: &str) -> String {
    let lines = text
        .lines()
        .filter(|l| ![helper::BEGIN, helper::END].contains(l));
    lines.collect::<Vec<_>>().join("\n")
}

/// What a tool wants to do, for the card: the command, file or address alone when it leads, else its name and all of it.
fn asks_for(tool: &str, detail: &[(String, String)]) -> String {
    const PLAIN: [&str; 5] = ["command", "file_path", "notebook_path", "url", "path"];
    let named = tool.starts_with("mcp__");
    match detail.first() {
        Some((k, v)) if !named && PLAIN.contains(&k.as_str()) => v.clone(),
        _ => {
            let name = named.then(|| tool.to_string());
            let all = detail.iter().map(|(k, v)| format!("{k}: {v}"));
            name.into_iter().chain(all).collect::<Vec<_>>().join(", ")
        }
    }
}

/// The card of a question: one with options is answered on it, a permission in the chat, where all of it shows.
pub(crate) fn ask_card(key: u64, who: &str, a: &Ask) -> CardModel {
    let mut c = match &a.kind {
        AskKind::Permission {
            tool,
            title,
            detail,
            ..
        } => {
            let what = asks_for(tool, detail);
            let mut c = CardModel::needs_you(&helper::clean_text(&what, CARD_VERDICT_MAX));
            c.title = helper::clean_text(&format!("{who} asks: {title}?"), CARD_TITLE_MAX);
            if what.is_empty() {
                c.verdict = "It waits for your answer in the chat.".into();
            }
            c
        }
        // A secret is typed in the chat, in a field that does not show it.
        AskKind::Questions(all) if all.iter().any(|q| q.secret) => {
            let mut c = CardModel::needs_you("It waits for your answer in the chat.");
            c.title = helper::clean_text(&format!("{who} asks you something"), CARD_TITLE_MAX);
            c
        }
        AskKind::Questions(all) => {
            let mut c = CardModel::needs_you("");
            c.kind = CardKind::Question;
            c.mood = Mood::Happy;
            c.verdict = String::new();
            c.questions = all.iter().map(question).collect();
            c.title = c
                .questions
                .first()
                .map(|q| q.text.clone())
                .unwrap_or_default();
            c
        }
    };
    (c.action, c.from) = (Some(CardAction::OpenChat), Some(key));
    c.ask.clone_from(&a.id);
    c
}

fn question(q: &fb_agents::Question) -> Question {
    let option = |(n, (label, about)): (usize, &(String, String))| QuestionOption {
        n: n + 1,
        label: helper::clean_text(label, helper::FIELD_MAX),
        description: helper::clean_text(about, helper::FIELD_MAX),
        suggested: false,
    };
    Question {
        text: helper::clean_text(&q.text, helper::FIELD_MAX),
        header: String::new(),
        multi: q.many,
        options: q.options.iter().enumerate().map(option).collect(),
    }
}

/// The card of a turn that ended out of sight. None: the person stopped it.
pub(crate) fn end_card(key: u64, who: &str, text: &str, end: &End) -> Option<CardModel> {
    let mut c = match end {
        End::Stopped => return None,
        End::Done if text.trim().is_empty() => {
            let mut c = CardModel::from_reply("");
            c.title = format!("{who} replied");
            c.verdict = "The reply is in the chat.".into();
            c
        }
        End::Done => {
            let mut c = CardModel::from_reply(text);
            if c.title == "Claude replied" {
                c.title = format!("{who} replied");
            }
            c
        }
        End::Failed(why) => {
            // A notice: its words are plain text, with no links.
            let mut c = CardModel::needs_you("");
            (c.title, c.blocking) = ("That did not work".into(), false);
            c.verdict = match helper::clean_text(why, CARD_VERDICT_MAX) {
                w if w.is_empty() => "The chat says more.".into(),
                w => w,
            };
            c
        }
    };
    to_chat(&mut c, key);
    Some(c)
}

/// A reply's card is the short of it; all of it is in the chat, one click away.
fn to_chat(c: &mut CardModel, key: u64) {
    c.body = None;
    (c.action, c.from) = (Some(CardAction::OpenChat), Some(key));
}

/// How many answers of `c` ended.
pub fn ended(c: &One) -> usize {
    let over = |i: &&Item| matches!(i, Item::Answer { end: Some(_), .. });
    c.chat.items.iter().filter(over).count()
}

impl Ctl {
    /// Messages of this window may go to the chat.
    pub(crate) fn quick_chat_on(&self) -> bool {
        self.chat.on && !self.shell.private() && !self.ending
    }

    /// What the bar's pick is held against: the terminal's agent, or for the chat the pick itself (it takes any model
    /// at once, and nothing restarts).
    pub(crate) fn bar_runs(&self) -> Option<Running> {
        if self.quick_chat_on() {
            let p = &self.win.picker.pick;
            return Some(Running {
                agent: p.agent,
                model: p.model.clone(),
            });
        }
        self.quick_running()
    }

    /// The same as the bar opens: with the chat on, its last pick counts, not what the terminal runs.
    pub(crate) fn bar_runs_at_open(&self) -> Option<Running> {
        if self.quick_chat_on() {
            return None;
        }
        self.quick_running()
    }

    /// The chat the bar's text goes on in: the one in the panel, else the last one used in the past hour.
    fn quick_goes_to(&self) -> Option<String> {
        let chats = &self.chat.chats;
        if let Some(id) = self.chat_in_panel()
            && chats.all.iter().any(|c| c.id == id)
        {
            return Some(id.to_string());
        }
        let all = chats.all.iter().filter(|c| !c.empty());
        let all = all.map(|c| (c.id.as_str(), c.head.used, c.last()));
        goes_on(all, library::now_ms()).map(str::to_string)
    }

    /// The tool and model of that chat: the bar opens with them, so that a message changes no chat's tool by itself. Not
    /// after a pick in the bar that no message went with yet.
    pub(crate) fn bar_pick_of_chat(&self) -> Option<Pick> {
        if self.chat.bar_picked {
            return None;
        }
        let id = self.quick_chat_on().then(|| self.quick_goes_to())??;
        let c = self.chat.chats.all.iter().find(|c| c.id == id)?;
        chat_tools::fits(&c.head.pick).then(|| c.head.pick.clone())
    }

    /// The tool of the chat `key`.
    pub(crate) fn chat_agent(&mut self, key: u64) -> Option<Agent> {
        self.chat_of(key).map(|c| c.head.pick.agent)
    }

    fn chat_of(&mut self, key: u64) -> Option<&mut One> {
        self.chat.chats.all.iter_mut().find(|c| c.key.0 == key)
    }

    /// The chat on the screen: the panel shows it (not the list), in any window.
    fn chat_in_panel(&self) -> Option<&str> {
        let c = &self.chat;
        (c.open_in.is_some() && !c.chats.listing).then_some(c.chats.shown.as_str())
    }

    /// The bar's text, or a page's errors, to the chat: the one in the panel, else the last one used in the past hour, else
    /// a new one. The panel stays as it is.
    pub(crate) fn quick_to_chat(&mut self, msg: &Msg) -> Sent {
        let of_bar = !msg.of_page();
        let pick = self.win.picker.pick.clone();
        match self.quick_goes_to() {
            Some(id) if self.chat_in_panel() == Some(&id) => {}
            Some(id) => self.chat_to(&id),
            None => self.chat_empty(),
        }
        let mut id = self.chat.chats.shown.clone();
        // For another tool than the one at work there: that work goes on, and this gets a chat of its own.
        let works = |c: &mut One| c.busy() && c.other_tool(pick.agent);
        if of_bar && self.chat.chats.get(&id).is_some_and(works) {
            self.chat_empty();
            id.clone_from(&self.chat.chats.shown);
        }
        let win = self.win_id;
        let Some(c) = self.chat.chats.get(&id) else {
            return self.chat_not_sent(msg);
        };
        let (key, state, who) = (c.key.0, c.chat.state(), c.speaker());
        if state == State::NeedsYou {
            log::info!("a quick message was not sent: the chat waits for the person");
            self.win.quick.refused = None;
            self.win.quick.keep(msg);
            let mut card = CardModel::needs_you(if of_bar {
                "Answer it in the chat. Your message was not sent, and the bar keeps it."
            } else {
                "Answer it in the chat. The page's errors were not sent."
            });
            card.title = format!("{who} asked you something first");
            (card.action, card.to, card.blocking) = (Some(CardAction::OpenChat), Some(key), false);
            self.show_card(card);
            return Sent::Refused;
        }
        if of_bar {
            self.chat_model(&id, pick);
            self.chat.bar_picked = false;
        }
        let told = quick_attach::compose(&msg.text, &msg.attach);
        let shows = if of_bar {
            shown(&msg.text, &msg.attach)
        } else {
            shown_errors(&msg.text)
        };
        let seen = self.chat_seen_now(&id);
        let draft = self.chat.chats.get(&id).map(|c| c.draft.clone());
        let Some(sent) = self.chat_say(&id, shows, Some((told.clone(), !seen)), With::default())
        else {
            return self.chat_not_sent(msg);
        };
        if let Some(c) = self.chat.chats.get(&id) {
            // What is typed in the panel and not sent stays there.
            c.draft = draft.unwrap_or_default();
            let old = c.told.win;
            c.told.sent(win, sent, !seen);
            if old != Some(win) {
                // Only one window hears of the chat.
                self.chat_dot_over(old, key);
            }
        }
        let busy = state == State::Working;
        self.win.quick.went_to_chat(key, busy, told);
        if of_bar {
            self.save_pick();
        }
        self.chat_push(false);
        Sent::Now { queued: busy }
    }

    /// The chat could not take `msg`: the bar keeps it, and a card says so.
    fn chat_not_sent(&mut self, msg: &Msg) -> Sent {
        log::warn!("a quick message was not sent: no chat took it");
        self.win.quick.refused = None;
        self.win.quick.keep(msg);
        let mut card = CardModel::needs_you("The chat did not take it. Try it again.");
        card.title = "Your message was not sent".into();
        (card.action, card.blocking) = (Some(CardAction::OpenChat), false);
        self.show_card(card);
        Sent::Refused
    }

    /// Chat `id` is on the screen, in a window that is in front.
    fn chat_seen_now(&self, id: &str) -> bool {
        self.chat.chats.shown == id && self.chat_seen()
    }

    /// The window a chat's card comes in: the one in front, else the one its message came from; never a private one.
    fn chat_card_win(&self, sent_from: Option<WinId>) -> Option<WinId> {
        let front = self.shell.front();
        let last = self.shell.normal_window();
        let all = [Some(front), sent_from, self.chat.open_in, last];
        all.into_iter().flatten().find(|w| {
            (*w == self.win_id || self.parked.contains_key(w)) && !self.shell.private_window(*w)
        })
    }

    /// Chat `id` heard from its tool: its cards and the send dot follow, in that order.
    pub(crate) fn chat_news(&mut self, id: &str, news: Vec<News>) {
        let seen = self.chat_seen_now(id);
        let c = self.chat.chats.get(id);
        let Some((key, from, who)) = c.map(|c| (c.key.0, c.told.win, c.speaker())) else {
            return;
        };
        for n in news {
            match n {
                News::Began => self.in_window(from, |c| {
                    if c.win.quick.dot_for(key) {
                        c.quick_dot_arm();
                    }
                }),
                News::Over {
                    text,
                    end,
                    carded,
                    mine,
                } => {
                    if mine {
                        // A tool that failed before it took the message leaves the dot unarmed.
                        self.in_window(from, |c| {
                            if c.win.quick.dot_for(key) {
                                c.quick_dot_arm();
                            }
                        });
                    }
                    if !seen
                        && !(carded && end == End::Done)
                        && let Some(card) = end_card(key, who, &text, &end)
                    {
                        self.chat_card(from, card);
                    }
                    if mine {
                        // On its way into a card already, it hears nothing of this.
                        self.chat_dot_over(from, key);
                    }
                }
            }
        }
        self.chat_ask_card(id);
    }

    /// The send dot in window `from` waits for chat `key` no more.
    pub(crate) fn chat_dot_over(&mut self, from: Option<WinId>, key: u64) {
        self.in_window(from, |c| {
            if c.win.quick.dot_for(key) {
                // One that waits behind a running turn hears nothing before.
                c.quick_dot_arm();
                c.quick_dot_turn_over();
            }
        });
    }

    /// The first open question of chat `id` has a card while nobody sees it in the panel; one that is answered has none.
    pub(crate) fn chat_ask_card(&mut self, id: &str) {
        let seen = self.chat_seen_now(id);
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        let (key, from, who) = (c.key.0, c.told.win, c.speaker());
        let first = c.chat.asks.first();
        let now = first.map(|a| a.id.clone()).unwrap_or_default();
        if c.told.ask == now {
            return;
        }
        let card = first.filter(|_| !seen).map(|a| ask_card(key, who, a));
        // It takes the place of a card Claude made in this turn, so the turn's end has one again.
        c.told.carded &= card.is_none();
        // With no window to show it in, it waits for one (`chat_asks_wait`).
        let place = card.is_none() || self.chat_card_win(from).is_some();
        if let Some(c) = self.chat.chats.get(id) {
            c.told.ask = if place { now } else { String::new() };
        }
        self.drop_blocking(key);
        if let Some(card) = card {
            self.chat_card(from, card);
        }
    }

    /// The questions that have no card yet get one, once there is a window for it.
    pub(crate) fn chat_asks_wait(&mut self) {
        let waits = |c: &&One| c.chat.asks.first().is_some_and(|a| a.id != c.told.ask);
        let all = self.chat.chats.all.iter().filter(waits);
        let ids: Vec<_> = all
            .filter(|c| self.chat_card_win(c.told.win).is_some())
            .map(|c| c.id.clone())
            .collect();
        ids.iter().for_each(|id| self.chat_ask_card(id));
    }

    /// This window closes: the questions on its cards come again in another one.
    pub(crate) fn chat_asks_again(&mut self) {
        for key in self.win.quick.queue.asking() {
            if let Some(c) = self.chat_of(key) {
                c.told.ask.clear();
            }
        }
    }

    /// The question of `card` came just now, or moved up: a click under way was not meant for it.
    pub(crate) fn chat_card_fresh(&self, card: &CardModel) -> bool {
        let c = self
            .chat
            .chats
            .all
            .iter()
            .find(|c| Some(c.key.0) == card.from);
        c.and_then(|c| c.asked_at.get(&card.ask))
            .is_some_and(|t| t.elapsed() < ANSWER_AFTER)
    }

    /// Option `n` of the question of `card`, in Claude's own words.
    pub(crate) fn chat_card_option(&self, card: &CardModel, n: usize) -> Option<String> {
        let c = self
            .chat
            .chats
            .all
            .iter()
            .find(|c| Some(c.key.0) == card.from)?;
        let ask = c.chat.asks.iter().find(|a| a.id == card.ask)?;
        let AskKind::Questions(all) = &ask.kind else {
            return None;
        };
        let option = all.first()?.options.get(n.checked_sub(1)?)?;
        Some(option.0.clone())
    }

    fn chat_card(&mut self, from: Option<WinId>, card: CardModel) {
        let win = self.chat_card_win(from);
        if win.is_some() {
            self.in_window(win, |c| c.show_card(card));
        }
    }

    /// Runs `f` in window `win`, when it is still there.
    fn in_window(&mut self, win: Option<WinId>, f: impl FnOnce(&mut Self)) {
        let back = self.win_id;
        if win.is_some_and(|w| self.select(w)) {
            f(self);
            self.select(back);
        }
    }

    /// The person sees chat `key` now, or it is gone: its cards go, in every window. `to`: also those that say a message
    /// did not go to it.
    pub(crate) fn chat_cards_go(&mut self, key: u64, to: bool) {
        let has = |ui: &crate::win_ui::WinUi| ui.quick.queue.has_from(key, to);
        if has(&self.win) || self.parked.values().any(has) {
            self.each_window(|c| c.card_drop_from(key, to));
        }
    }

    /// `show_card` out of a chat's own tool.
    pub(crate) fn chat_helper_card(&mut self, key: u64, params: &Value) -> Result<(), String> {
        let mut card = CardModel::from_card(params)?;
        to_chat(&mut card, key);
        let c = self.chat_of(key).ok_or("the chat is closed")?;
        let (id, from) = (c.id.clone(), c.told.win);
        if !std::mem::replace(&mut c.told.carded, true) && !self.chat_seen_now(&id) {
            self.chat_card(from, card);
        }
        Ok(())
    }

    /// The turn that begins in the chat `params` names is a quick message's, which nobody sees in the panel.
    pub(crate) fn chat_quick_turn(&mut self, params: &Value) -> bool {
        let c = params["term"].as_u64().and_then(|k| self.chat_of(k));
        c.is_some_and(|c| c.told.quick)
    }

    /// The card's button: chat `key` in this window's panel.
    pub(crate) fn chat_open_key(&mut self, key: Option<u64>) {
        if let Some(id) = key.and_then(|k| self.chat_of(k)).map(|c| c.id.clone()) {
            self.chat_pick(&id);
        }
        self.chat_open();
    }

    /// The card on show asks for a chat: `text` is the answer. True when the chat took it.
    pub(crate) fn chat_card_answer(&mut self, card: &CardModel, text: String) -> bool {
        let Some(id) = card
            .from
            .and_then(|k| self.chat_of(k))
            .map(|c| c.id.clone())
        else {
            return false;
        };
        let open = |c: &One| c.chat.asks.iter().any(|a| a.id == card.ask);
        if !self.chat.chats.get(&id).is_some_and(|c| open(c)) {
            return false;
        }
        self.chat_answer(&id, &card.ask, &Reply::Answers(vec![text]));
        let took = !self.chat.chats.get(&id).is_some_and(|c| open(c));
        self.chat_push(false);
        took
    }

    /// The name of the chat a card is from, when there may be a doubt.
    pub(crate) fn chat_card_name(&self, key: u64) -> String {
        let c = self.chat.chats.all.iter().find(|c| c.key.0 == key);
        c.map(|c| helper::clean_text(&c.head.title, 28))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_message_goes_on_for_an_hour() {
        let hour = GOES_ON.as_millis() as i64;
        let all = || [("a", 5, 20), ("b", 9, 9), ("c", 7, 7)].into_iter();
        assert_eq!(goes_on(all(), 10), Some("b"));
        assert_eq!(goes_on(all(), 8 + hour), Some("b"));
        assert_eq!(goes_on(all(), 9 + hour), None);
        assert_eq!(goes_on([].into_iter(), 0), None);
        // A clock that was set back.
        assert_eq!(goes_on(all(), 0), Some("b"));
    }

    #[test]
    fn each_chat_has_a_number_no_terminal_tab_has() {
        let (a, b) = (Key::default(), Key::default());
        assert!(a != b && is_chat(a.0) && is_chat(b.0));
        assert!(!is_chat(4_000 * 1_000_000));
        let term = serde_json::json!({"term": a.0});
        assert!(helper::sender_window(&term).is_none_or(|w| w > 1_000_000));
    }

    #[test]
    fn a_question_is_answered_on_its_card_and_a_permission_in_the_chat() {
        let ask = |kind| Ask {
            id: "q".into(),
            kind,
        };
        let c = ask_card(
            KEYS,
            "Claude",
            &ask(AskKind::Permission {
                tool: "Bash".into(),
                title: "Run a command".into(),
                detail: vec![("command".into(), "del x\nrest".into())],
                for_chat: vec!["all".into()],
            }),
        );
        assert_eq!((c.kind, c.blocking), (CardKind::Notice, true));
        assert_eq!(c.title, "Claude asks: Run a command?");
        assert!(c.verdict.starts_with("del x") && c.questions.is_empty());
        assert_eq!(c.action, Some(CardAction::OpenChat));
        let c = ask_card(
            KEYS,
            "Claude",
            &ask(AskKind::Questions(vec![fb_agents::Question {
                text: "Which?".into(),
                options: vec![
                    ("One".into(), "the first".into()),
                    ("Two".into(), String::new()),
                ],
                many: false,
                secret: false,
            }])),
        );
        let secret = fb_agents::Question {
            text: "The password?".into(),
            options: Vec::new(),
            many: false,
            secret: true,
        };
        let s = ask_card(KEYS, "Codex", &ask(AskKind::Questions(vec![secret])));
        assert!(s.questions.is_empty() && !crate::card_glue::pickable(&s));
        assert_eq!(s.action, Some(CardAction::OpenChat));
        assert_eq!((c.kind, c.title.as_str()), (CardKind::Question, "Which?"));
        assert_eq!((c.questions[0].options[1].n, c.ask.as_str()), (2, "q"));
        assert!(crate::card_glue::pickable(&c));
    }

    #[test]
    fn a_permission_card_names_what_is_not_plain() {
        let d = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            all.iter()
                .map(|(a, b)| ((*a).into(), (*b).into()))
                .collect()
        };
        assert_eq!(
            asks_for(
                "Bash",
                &d(&[("command", "del *.log"), ("description", "x")])
            ),
            "del *.log"
        );
        assert_eq!(
            asks_for("mcp__mail__send", &d(&[("attachments", "[]"), ("to", "a")])),
            "mcp__mail__send, attachments: [], to: a"
        );
        assert_eq!(asks_for("Task", &d(&[("deep", "false")])), "deep: false");
        assert_eq!(asks_for("Task", &[]), "");
    }

    #[test]
    fn a_turn_that_ended_has_a_card_unless_the_person_stopped_it() {
        let c = end_card(KEYS, "Claude", "Done.\nAll of it.\nMore.", &End::Done).unwrap();
        assert_eq!((c.title.as_str(), c.body), ("Done.", None));
        assert_eq!(c.action, Some(CardAction::OpenChat));
        assert!(
            end_card(KEYS, "Claude", "", &End::Done)
                .unwrap()
                .verdict
                .contains("in the chat")
        );
        assert_eq!(end_card(KEYS, "Claude", "x", &End::Stopped), None);
        let c = end_card(KEYS, "Claude", "x", &End::Failed("No sign-in.".into())).unwrap();
        assert_eq!((c.mood, c.verdict.as_str()), (Mood::Sad, "No sign-in."));
    }

    #[test]
    fn a_quick_message_behind_a_running_turn_keeps_its_own_card_and_dot() {
        use fb_agents::Event;
        let mut c = One::new("c".into(), &Default::default());
        c.said("a", "one", Vec::new());
        assert_eq!(c.apply_told(Event::Took("a".into())), []);
        c.said("b", "two", Vec::new());
        (c.told.msg, c.told.quick, c.told.carded) = ("b".into(), true, true);
        c.apply_told(Event::Text("A".into()));
        let over = |text: &str, carded, mine| News::Over {
            text: text.into(),
            end: End::Done,
            carded,
            mine,
        };
        // The first turn's end: its card came already, and the second message is not done with.
        assert_eq!(
            c.apply_told(Event::TurnEnd(End::Done)),
            [over("A", true, false)]
        );
        assert!(c.told.quick);
        assert_eq!(c.apply_told(Event::Took("b".into())), [News::Began]);
        c.apply_told(Event::Text("B".into()));
        assert_eq!(
            c.apply_told(Event::TurnEnd(End::Done)),
            [over("B", false, true)]
        );
        assert!(!c.told.quick);
        // Claude takes it into the turn that runs: the card from before it is not its card.
        c.said("e", "five", Vec::new());
        c.apply_told(Event::Took("e".into()));
        c.told.carded = true;
        c.said("f", "six", Vec::new());
        c.told.msg = "f".into();
        assert_eq!(c.apply_told(Event::Took("f".into())), [News::Began]);
        c.apply_told(Event::Text("F".into()));
        assert_eq!(
            c.apply_told(Event::TurnEnd(End::Done)),
            [over("F", false, true)]
        );
        // The same with an answer begun: that one ends there, and has its own card.
        c.said("j", "seven", Vec::new());
        c.apply_told(Event::Took("j".into()));
        c.apply_told(Event::Text("J".into()));
        c.said("k", "eight", Vec::new());
        c.told.sent(WinId(1), "k".into(), true);
        let n = c.apply_told(Event::Took("k".into()));
        assert_eq!(n, [over("J", false, false), News::Began]);
        c.apply_told(Event::Text("K".into()));
        assert_eq!(
            c.apply_told(Event::TurnEnd(End::Done)),
            [over("K", false, true)]
        );
        // Two quick messages in a row: the first one's end is not the second one's.
        let quick = |c: &mut One, m: &str| {
            c.said(m, m, Vec::new());
            c.told.sent(WinId(1), m.into(), true);
        };
        quick(&mut c, "g");
        assert_eq!(c.apply_told(Event::Took("g".into())), [News::Began]);
        quick(&mut c, "h");
        c.apply_told(Event::Text("G".into()));
        assert_eq!(
            c.apply_told(Event::TurnEnd(End::Done)),
            [over("G", false, false)]
        );
        assert!(c.told.quick);
        assert_eq!(c.apply_told(Event::Took("h".into())), [News::Began]);
        c.apply_told(Event::Text("H".into()));
        assert_eq!(
            c.apply_told(Event::TurnEnd(End::Done)),
            [over("H", false, true)]
        );
        // A start that fails in two steps: the last words count.
        quick(&mut c, "i");
        c.apply_told(Event::TurnEnd(End::Failed("raw".into())));
        let n = c.apply_told(Event::Closed {
            error: Some("why".into()),
        });
        let [News::Over { end, mine, .. }] = &n[..] else {
            panic!("{n:?}")
        };
        assert_eq!((end, mine), (&End::Failed("why".into()), &true));
        // The tool ended before it took the message.
        c.said("d", "three", Vec::new());
        c.told.msg = "d".into();
        let n = c.apply_told(Event::Closed {
            error: Some("x".into()),
        });
        assert!(matches!(n[..], [News::Over { mine: true, .. }]), "{n:?}");
    }

    #[test]
    fn the_marks_for_the_tool_are_not_shown() {
        let t = format!("Two errors.\n{}\nx\n{}", helper::BEGIN, helper::END);
        assert_eq!(shown_errors(&t), "Two errors.\nx");
        assert_eq!(shown("hi", &[]), "hi");
    }
}
