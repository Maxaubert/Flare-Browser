//! The chat as the page draws it, built from a tool's [`Event`]s. Pure.

use crate::event::{Ask, Command, End, Event};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub id: String,
    pub title: String,
    /// `None` while it runs.
    pub ok: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Mine {
        id: String,
        text: String,
    },
    Answer {
        text: String,
        steps: Vec<Step>,
        /// `None` while it is written.
        end: Option<End>,
    },
}

/// What the list in the sidebar shows of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Working,
    NeedsYou,
}

#[derive(Debug, Default)]
pub struct Chat {
    pub items: Vec<Item>,
    pub asks: Vec<Ask>,
    pub commands: Vec<Command>,
    pub session: String,
    pub model: String,
    /// The messages the tool has not taken yet, and whether a turn for one it took runs.
    sent: Vec<String>,
    /// Those it had not taken when it was stopped: it drops them (seen with 2.1.358), but may still take one.
    stopped: Vec<String>,
    running: bool,
}

impl Chat {
    /// The person's message went to the tool.
    pub fn sent(&mut self, id: &str, text: &str) {
        self.sent.push(id.to_string());
        self.items.push(Item::Mine {
            id: id.to_string(),
            text: text.to_string(),
        });
    }

    /// The person answered the question `id`.
    pub fn answered(&mut self, id: &str) {
        self.asks.retain(|a| a.id != id);
    }

    pub fn state(&self) -> State {
        if !self.asks.is_empty() {
            State::NeedsYou
        } else if self.running || !self.sent.is_empty() {
            State::Working
        } else {
            State::Idle
        }
    }

    pub fn apply(&mut self, e: Event) {
        match e {
            Event::Ready { session, model } => (self.session, self.model) = (session, model),
            Event::Commands(c) => self.commands = c,
            Event::Took(id) => {
                let before = self.sent.len() + self.stopped.len();
                self.sent.retain(|s| *s != id);
                self.stopped.retain(|s| *s != id);
                self.running |= self.sent.len() + self.stopped.len() < before;
            }
            Event::Text(t) => self.answer().0.push_str(&t),
            Event::Step { id, title } => self.answer().1.push(Step {
                id,
                title,
                ok: None,
            }),
            Event::StepDone { id, ok } => {
                let steps = self.items.iter_mut().rev().filter_map(|i| match i {
                    Item::Answer { steps, .. } => Some(steps),
                    Item::Mine { .. } => None,
                });
                if let Some(s) = steps.flatten().find(|s| s.id == id) {
                    s.ok = Some(ok);
                }
            }
            Event::Ask(a) => self.asks.push(a),
            Event::AskGone(id) => self.answered(&id),
            Event::TurnEnd(end) => {
                // A turn of its own (after a resume, say) that said nothing is not the answer to a message.
                if end == End::Stopped {
                    self.stopped.append(&mut self.sent);
                }
                if self.running || end != End::Done || self.open() {
                    self.close(end);
                }
                self.running = false;
                self.asks.clear();
            }
            Event::Closed { error } => {
                let owed = self.state() != State::Idle;
                let how = End::Failed(error.unwrap_or_default());
                let open = self.open();
                if let Some(Item::Answer {
                    text,
                    steps,
                    end: Some(end @ End::Failed(_)),
                }) = self.items.last_mut()
                    && owed
                    && text.is_empty()
                    && steps.is_empty()
                {
                    // It said that it failed, and then ended: that is one answer.
                    *end = how;
                } else if owed || open {
                    self.close(how);
                }
                self.running = false;
                self.sent.clear();
                self.stopped.clear();
                self.asks.clear();
            }
        }
    }

    /// An answer is being written.
    fn open(&self) -> bool {
        matches!(self.items.last(), Some(Item::Answer { end: None, .. }))
    }

    fn answer(&mut self) -> (&mut String, &mut Vec<Step>) {
        // A message sent while the tool works stands under the answer it interrupts: that answer goes on above it.
        let at = self
            .items
            .iter()
            .rposition(|i| matches!(i, Item::Answer { end: None, .. }));
        let at = at.unwrap_or_else(|| {
            self.items.push(Item::Answer {
                text: String::new(),
                steps: Vec::new(),
                end: None,
            });
            self.items.len() - 1
        });
        match &mut self.items[at] {
            Item::Answer { text, steps, .. } => (text, steps),
            Item::Mine { .. } => unreachable!("`at` is an answer"),
        }
    }

    fn close(&mut self, how: End) {
        self.answer();
        for i in self.items.iter_mut().rev() {
            if let Item::Answer { steps, end, .. } = i
                && end.is_none()
            {
                for s in steps.iter_mut().filter(|s| s.ok.is_none()) {
                    s.ok = Some(how == End::Done);
                }
                *end = Some(how);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::AskKind;

    fn play(c: &mut Chat, events: &[Event]) {
        events.iter().for_each(|e| c.apply(e.clone()));
    }

    fn answer(text: &str, end: Option<End>) -> Item {
        Item::Answer {
            text: text.into(),
            steps: Vec::new(),
            end,
        }
    }

    #[test]
    fn a_stop_before_the_message_was_taken_ends_it() {
        let mut c = Chat::default();
        c.sent("a", "Hi");
        play(&mut c, &[Event::TurnEnd(End::Stopped)]);
        assert_eq!((c.state(), c.items.len()), (State::Idle, 2));
        c.sent("b", "Again");
        assert_eq!(c.state(), State::Working);
        play(
            &mut c,
            &[Event::Took("b".into()), Event::TurnEnd(End::Done)],
        );
        assert_eq!(c.state(), State::Idle);
        // Taken after all: it works on it.
        play(&mut c, &[Event::Took("a".into())]);
        assert_eq!(c.state(), State::Working);
    }

    #[test]
    fn a_message_works_until_its_own_turn_ends() {
        let mut c = Chat::default();
        c.sent("a", "Hi");
        assert_eq!(c.state(), State::Working);
        // An empty turn before the message is taken (after a resume) answers nothing.
        play(&mut c, &[Event::TurnEnd(End::Done)]);
        assert_eq!((c.state(), c.items.len()), (State::Working, 1));
        play(
            &mut c,
            &[
                Event::Took("a".into()),
                Event::Text("Hel".into()),
                Event::Text("lo".into()),
            ],
        );
        assert_eq!(c.items[1], answer("Hello", None));
        play(&mut c, &[Event::TurnEnd(End::Done)]);
        assert_eq!(
            (c.state(), &c.items[1]),
            (State::Idle, &answer("Hello", Some(End::Done)))
        );
    }

    #[test]
    fn a_question_needs_the_person_until_it_is_answered_or_gone() {
        let mut c = Chat::default();
        c.sent("a", "Hi");
        let ask = |id: &str| {
            Event::Ask(Ask {
                id: id.into(),
                kind: AskKind::Questions(Vec::new()),
            })
        };
        play(&mut c, &[Event::Took("a".into()), ask("1"), ask("2")]);
        assert_eq!(c.state(), State::NeedsYou);
        c.answered("1");
        play(&mut c, &[Event::AskGone("2".into())]);
        assert_eq!(c.state(), State::Working);
    }

    #[test]
    fn a_message_sent_meanwhile_does_not_split_the_answer() {
        let mut c = Chat::default();
        c.sent("a", "One");
        play(&mut c, &[Event::Took("a".into()), Event::Text("x".into())]);
        c.sent("b", "Two");
        play(
            &mut c,
            &[Event::Text("y".into()), Event::TurnEnd(End::Done)],
        );
        assert_eq!(c.items[1], answer("xy", Some(End::Done)));
        assert_eq!(
            (c.items.len(), c.state()),
            (3, State::Working),
            "the second one waits"
        );
    }

    #[test]
    fn a_start_that_fails_twice_over_is_one_answer() {
        let mut c = Chat::default();
        c.sent("a", "Hi");
        play(
            &mut c,
            &[
                Event::TurnEnd(End::Failed(String::new())),
                Event::Closed {
                    error: Some("why".into()),
                },
            ],
        );
        assert_eq!(c.items[1..], [answer("", Some(End::Failed("why".into())))]);
        assert_eq!(c.state(), State::Idle);
    }

    #[test]
    fn a_tool_that_ends_leaves_nothing_waiting() {
        let mut c = Chat::default();
        c.sent("a", "Hi");
        let step = Event::Step {
            id: "s".into(),
            title: "Read x".into(),
        };
        play(
            &mut c,
            &[
                Event::Took("a".into()),
                step,
                Event::Closed {
                    error: Some("gone".into()),
                },
            ],
        );
        assert_eq!(c.state(), State::Idle);
        let Item::Answer { steps, end, .. } = &c.items[1] else {
            panic!("no answer");
        };
        assert_eq!(
            (steps[0].ok, end),
            (Some(false), &Some(End::Failed("gone".into())))
        );
        // With nothing owed, the end of the process is no news.
        let mut c = Chat::default();
        play(&mut c, &[Event::Closed { error: None }]);
        assert!(c.items.is_empty());
    }
}
