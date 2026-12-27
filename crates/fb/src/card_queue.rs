//! The corner cards of one window, in their order (docs/quick-message.md 2.4): the one on show, and those of other
//! agents that wait behind it. Pure: `quick_glue.rs` fills it, `card_glue.rs` draws the one on show.

use std::time::{Duration, Instant};

use crate::quick_glue::{CardKind, CardModel};

/// The most cards that wait; then the oldest reply goes.
const WAITING_MAX: usize = 20;
/// A click on the page made for the last card must not close the one that came in its place unseen.
const PAGE_CLICK_AFTER: Duration = Duration::from_millis(1500);
/// The same for a second click on the card itself (a double click).
const CARD_CLICK_AFTER: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct CardQueue {
    /// The card on show.
    pub shown: Option<CardModel>,
    waiting: Vec<CardModel>,
    /// When the card on show came out of the queue (None: it came by itself).
    from_queue_at: Option<Instant>,
}

impl CardQueue {
    /// A new card. True when it is on show now; else it waits, or was left out (a notice over its own tab's question,
    /// which says it already).
    pub fn push(&mut self, card: CardModel) -> bool {
        let Some(from) = card.from else {
            // The person caused it (a refused send): it shows now, and the agent's card it covers comes back next.
            if let Some(old) = self.shown.take().filter(|c| c.from.is_some()) {
                self.waiting.insert(0, old);
            }
            return self.show(card, None);
        };
        if self.asked_already(&card) {
            return false;
        }
        self.waiting.retain(|c| c.from != Some(from));
        match self.shown.as_ref().map(|c| c.from) {
            // None on show, or one the person caused with nothing behind it. (With a card behind it, that one's turn
            // comes first: a question it covers must not end up behind a later reply.)
            None => self.show(card, None),
            Some(None) if self.waiting.is_empty() => self.show(card, None),
            // An older one of the same agent.
            Some(f) if f == Some(from) => self.show(card, None),
            Some(_) => {
                // The agents that wait for the person go before the replies.
                let at = if card.blocking {
                    self.waiting.iter().take_while(|c| c.blocking).count()
                } else {
                    self.waiting.len()
                };
                self.waiting.insert(at, card);
                if self.waiting.len() > WAITING_MAX {
                    let oldest = self.waiting.iter().position(|c| !c.blocking).unwrap_or(0);
                    self.waiting.remove(oldest);
                }
                false
            }
        }
    }

    /// `card` is a notice that its tab waits for the person, and that tab's question, here already, says it better.
    pub fn asked_already(&self, card: &CardModel) -> bool {
        let own = |c: &CardModel| c.from == card.from && c.kind == CardKind::Question;
        card.kind == CardKind::Notice
            && card.blocking
            && card.from.is_some()
            && self.shown.iter().chain(&self.waiting).any(own)
    }

    fn show(&mut self, card: CardModel, from_queue_at: Option<Instant>) -> bool {
        self.shown = Some(card);
        self.from_queue_at = from_queue_at;
        true
    }

    /// The card on show goes; the next one that waits comes in its place.
    pub fn close(&mut self, now: Instant) {
        self.shown = None;
        self.from_queue_at = None;
        if !self.waiting.is_empty() {
            let next = self.waiting.remove(0);
            self.show(next, Some(now));
        }
    }

    /// What the last card's click did took until `now`: a second click made meanwhile is still that one's.
    pub fn click_done(&mut self, now: Instant) {
        if let Some(at) = &mut self.from_queue_at {
            *at = now;
        }
    }

    /// Tab `tab` waits for nothing any more: its question and "needs you" cards go. True when the one on show did.
    pub fn drop_blocking(&mut self, tab: u64, now: Instant) -> bool {
        let gone = |c: &CardModel| c.blocking && c.from == Some(tab);
        self.waiting.retain(|c| !gone(c));
        let shown = self.shown.as_ref().is_some_and(gone);
        if shown {
            self.close(now);
        }
        shown
    }

    /// Whose cards wait for an answer.
    pub fn asking(&self) -> Vec<u64> {
        let all = self.shown.iter().chain(&self.waiting);
        all.filter(|c| c.blocking).filter_map(|c| c.from).collect()
    }

    pub fn has_from(&self, from: u64, to: bool) -> bool {
        let mut all = self.shown.iter().chain(&self.waiting);
        all.any(|c| c.from == Some(from) || (to && c.to == Some(from)))
    }

    /// Every card of `from` goes, and with `to` those about a message for it. True when the one on show did.
    pub fn drop_from(&mut self, from: u64, to: bool, now: Instant) -> bool {
        let of = |c: &CardModel| c.from == Some(from) || (to && c.to == Some(from));
        self.waiting.retain(|c| !of(c));
        let shown = self.shown.as_ref().is_some_and(of);
        if shown {
            self.close(now);
        }
        shown
    }

    /// A click counts for the card on show (`page`: a click on the page, else on the card or one of its buttons).
    pub fn may_click(&self, page: bool, now: Instant) -> bool {
        let wait = if page {
            PAGE_CLICK_AFTER
        } else {
            CARD_CLICK_AFTER
        };
        self.from_queue_at
            .is_none_or(|t| now.saturating_duration_since(t) >= wait)
    }

    /// How many wait behind the one on show.
    pub fn more(&self) -> usize {
        self.waiting.len()
    }

    pub fn json(&self) -> serde_json::Value {
        self.waiting
            .iter()
            .map(|c| {
                serde_json::json!({
                    "title": c.title,
                    "kind": c.kind.word(),
                    "from": c.from,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(tab: u64, title: &str) -> CardModel {
        let mut c = CardModel::from_reply(title);
        c.from = Some(tab);
        c
    }

    fn needs(tab: u64) -> CardModel {
        let mut c = CardModel::needs_you("");
        c.from = Some(tab);
        c
    }

    fn question(tab: u64) -> CardModel {
        let mut c = needs(tab);
        c.kind = CardKind::Question;
        c.title = format!("Question {tab}");
        c
    }

    fn refusal() -> CardModel {
        CardModel::replies_in_terminal("Codex")
    }

    fn shown(q: &CardQueue) -> Option<u64> {
        q.shown.as_ref().and_then(|c| c.from)
    }

    #[test]
    fn a_click_whose_work_took_long_still_keeps_the_second_one_off_the_next_card() {
        let t0 = Instant::now();
        let mut q = CardQueue::default();
        q.push(needs(1));
        q.push(needs(2));
        q.close(t0);
        let opened = t0 + Duration::from_millis(900);
        assert!(q.may_click(false, opened), "the test proves nothing");
        q.click_done(opened);
        assert!(!q.may_click(false, opened + Duration::from_millis(100)));
        assert!(q.may_click(false, opened + CARD_CLICK_AFTER));
        // A card that came by itself has no wait.
        let mut q = CardQueue::default();
        q.push(needs(1));
        q.click_done(t0);
        assert!(q.may_click(false, t0));
    }

    #[test]
    fn another_agents_card_waits() {
        let t0 = Instant::now();
        let mut q = CardQueue::default();
        assert!(q.push(reply(1, "First")));
        assert!(!q.push(reply(2, "Second")));
        assert_eq!((shown(&q), q.more()), (Some(1), 1));
        q.close(t0);
        assert_eq!((shown(&q), q.more()), (Some(2), 0));
        // It came by itself: a click made for the last card leaves it.
        let soon = t0 + Duration::from_millis(600);
        assert!(!q.may_click(true, soon) && q.may_click(false, soon));
        assert!(!q.may_click(false, t0));
        assert!(q.may_click(true, t0 + Duration::from_secs(2)));
        q.close(t0);
        assert!(q.shown.is_none());
        assert!(q.push(reply(1, "Third")) && q.may_click(true, t0));
    }

    #[test]
    fn a_question_goes_before_a_reply() {
        let mut q = CardQueue::default();
        q.push(reply(1, "First"));
        q.push(reply(2, "Second"));
        q.push(question(3));
        q.push(needs(4));
        assert_eq!(shown(&q), Some(1), "the card on show is never pushed aside");
        let mut order = Vec::new();
        while q.shown.is_some() {
            order.push(shown(&q));
            q.close(Instant::now());
        }
        assert_eq!(order, [Some(1), Some(3), Some(4), Some(2)]);
    }

    #[test]
    fn the_same_agents_card_replaces_its_own() {
        let mut q = CardQueue::default();
        q.push(reply(1, "Old one"));
        assert!(q.push(reply(1, "New one")));
        assert_eq!(q.shown.as_ref().unwrap().title, "New one");
        q.push(reply(2, "Old two"));
        q.push(reply(2, "New two"));
        assert_eq!(q.more(), 1);
        // A notice never takes the place of its own tab's question, on show or waiting.
        q.push(question(2));
        assert!(!q.push(needs(2)));
        assert_eq!(q.more(), 1);
        q.close(Instant::now());
        assert_eq!(q.shown.as_ref().unwrap().title, "Question 2");
        assert!(!q.push(needs(2)));
        assert_eq!(q.shown.as_ref().unwrap().kind, CardKind::Question);
    }

    #[test]
    fn a_refusal_shows_at_once_and_the_question_returns() {
        let mut q = CardQueue::default();
        q.push(question(1));
        assert!(q.push(refusal()));
        assert_eq!((shown(&q), q.more()), (None, 1));
        // Another refusal takes the first one's place.
        q.push(refusal());
        assert_eq!(q.more(), 1);
        q.close(Instant::now());
        assert_eq!(shown(&q), Some(1));
    }

    /// Review of PR 190: agent 2's reply took the refusal's place and hid agent 1's question behind it.
    #[test]
    fn a_reply_does_not_pass_the_question_a_refusal_covers() {
        let mut q = CardQueue::default();
        q.push(question(1));
        q.push(refusal());
        assert!(!q.push(reply(2, "Later")));
        assert_eq!((shown(&q), q.more()), (None, 2));
        q.close(Instant::now());
        assert_eq!(shown(&q), Some(1));
        q.close(Instant::now());
        assert_eq!(shown(&q), Some(2));
        // The covered agent's own newer card, or one with nothing behind the refusal, shows at once.
        let mut q = CardQueue::default();
        q.push(question(1));
        q.push(refusal());
        assert!(q.push(reply(1, "Answered")));
        assert_eq!((shown(&q), q.more()), (Some(1), 0));
    }

    #[test]
    fn an_answered_question_leaves_the_queue() {
        let t0 = Instant::now();
        let mut q = CardQueue::default();
        q.push(question(1));
        q.push(question(2));
        q.push(question(3));
        assert!(!q.drop_blocking(2, t0));
        assert_eq!(q.more(), 1);
        assert!(q.drop_blocking(1, t0));
        assert_eq!((shown(&q), q.more()), (Some(3), 0));
        // A reply is no question: it stays to be read.
        q.close(t0);
        q.push(reply(1, "Read me"));
        assert!(!q.drop_blocking(1, t0));
        assert_eq!(shown(&q), Some(1));
    }

    #[test]
    fn a_chat_that_is_seen_takes_its_cards_with_it() {
        let (mut q, now) = (CardQueue::default(), Instant::now());
        q.push(reply(1, "a"));
        q.push(reply(2, "b"));
        q.push(needs(3));
        assert!(!q.drop_from(2, false, now));
        assert_eq!((shown(&q), q.more()), (Some(1), 1));
        let mut refused = reply(7, "not sent");
        (refused.from, refused.to) = (None, Some(1));
        assert!(q.drop_from(1, false, now));
        assert_eq!(q.asking(), [3]);
        q.push(refused);
        assert!(!q.drop_from(1, false, now) && q.has_from(1, true) && !q.has_from(1, false));
        q.drop_from(1, true, now);
        assert!(!q.has_from(1, true));
        assert_eq!((shown(&q), q.more()), (Some(3), 0));
    }

    #[test]
    fn the_queue_is_capped() {
        let mut q = CardQueue::default();
        q.push(reply(1, "First"));
        q.push(question(2));
        for i in 0..40 {
            q.push(reply(10 + i, "Reply"));
        }
        assert_eq!(q.more(), WAITING_MAX);
        q.close(Instant::now());
        assert_eq!(shown(&q), Some(2), "the question stayed");
        q.close(Instant::now());
        assert_eq!(shown(&q), Some(31), "the oldest replies went");
    }
}
