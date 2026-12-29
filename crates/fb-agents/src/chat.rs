//! The chat as the page draws it, built from a tool's [`Event`]s. Pure.

use std::sync::Arc;

use crate::event::{Ask, AskKind, Command, End, Event, Reply};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub id: String,
    pub title: String,
    /// `None` while it runs.
    pub ok: Option<bool>,
}

/// A file or picture that went with a message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attached {
    /// As the person knows it.
    pub name: String,
    /// Its path from the chat's folder, with `/`.
    pub file: String,
    pub picture: bool,
    /// A small one of a picture for the page (a `data:` address), empty for none.
    pub preview: Arc<str>,
}

/// What stands for a secret answer: the chat goes to a file, to the page and to the next tool.
pub const ANSWERED: &str = "Answered";

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Mine {
        id: String,
        text: String,
        files: Vec<Attached>,
    },
    Answer {
        text: String,
        steps: Vec<Step>,
        /// `None` while it is written.
        end: Option<End>,
    },
    /// Questions the tool asked, each with the person's answer (empty: skipped, [`ANSWERED`] for a secret one). What it says
    /// next is an answer of its own.
    Asked(Vec<(String, String)>),
    /// The app's own line between them ("Codex goes on from here").
    Note(String),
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
        self.sent_with(id, text, Vec::new());
    }

    /// The same, with `files`.
    pub fn sent_with(&mut self, id: &str, text: &str, files: Vec<Attached>) {
        self.sent.push(id.to_string());
        self.items.push(Item::Mine {
            id: id.to_string(),
            text: text.to_string(),
            files,
        });
    }

    pub fn note(&mut self, text: &str) {
        self.items.push(Item::Note(text.to_string()));
    }

    /// The person answered the question `id`.
    pub fn answered(&mut self, id: &str) {
        self.asks.retain(|a| a.id != id);
    }

    /// The person's reply to the question `id`. Questions stay in the chat with their answers.
    pub fn replied(&mut self, id: &str, how: &Reply) {
        let ask = self.asks.iter().find(|a| a.id == id);
        if let Some(AskKind::Questions(all)) = ask.map(|a| &a.kind) {
            let said = |n: usize| match how {
                Reply::Answers(a) => match a.get(n) {
                    Some(a) if all[n].secret && !a.is_empty() => ANSWERED.to_string(),
                    a => a.cloned().unwrap_or_default(),
                },
                _ => String::new(),
            };
            let all = all.iter().enumerate();
            let asked = Item::Asked(all.map(|(n, q)| (q.text.clone(), said(n))).collect());
            // Above messages that wait.
            let at = self.writing();
            if at.is_some() {
                self.close(End::Done);
            }
            let waits = |i: &Item| matches!(i, Item::Mine { id, .. } if self.sent.contains(id));
            let end = self.items.iter().position(waits);
            let at = at.map_or(end.unwrap_or(self.items.len()), |n| n + 1);
            self.items.insert(at, asked);
        }
        self.answered(id);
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
                if self.sent.len() + self.stopped.len() == before {
                    return;
                }
                self.running = true;
                // Taken into the turn that runs: what comes now answers this message, and stands under it.
                let mine = |i: &Item| matches!(i, Item::Mine { id: m, .. } if *m == id);
                let at = self.items.iter().position(mine);
                if at > self.writing() && self.writing().is_some() {
                    self.close(End::Done);
                }
            }
            Event::Text(t) => self.answer().0.push_str(&t),
            // One that says nothing to the person (`claude::quiet`).
            Event::Step { title, .. } if title.is_empty() => {}
            Event::Step { id, title } => self.answer().1.push(Step {
                id,
                title,
                ok: None,
            }),
            Event::StepDone { id, ok } => {
                let steps = self.items.iter_mut().rev().filter_map(|i| match i {
                    Item::Answer { steps, .. } => Some(steps),
                    Item::Mine { .. } | Item::Asked(_) | Item::Note(_) => None,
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
                self.running = false;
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

    /// The answer that is being written, above messages that wait.
    fn writing(&self) -> Option<usize> {
        let open = |i: &Item| matches!(i, Item::Answer { end: None, .. });
        self.items.iter().rposition(open)
    }

    fn answer(&mut self) -> (&mut String, &mut Vec<Step>) {
        // A message the tool has not taken yet stands under the answer: that answer goes on, or begins, above it.
        let at = self.writing().unwrap_or_else(|| {
            let waits = |i: &Item| matches!(i, Item::Mine { id, .. } if self.sent.contains(id));
            let at = self.items.iter().position(waits);
            // With no turn for a message, it is about all that wait (a start that failed).
            let at = at.filter(|_| self.running).unwrap_or(self.items.len());
            self.items.insert(
                at,
                Item::Answer {
                    text: String::new(),
                    steps: Vec::new(),
                    end: None,
                },
            );
            at
        });
        match &mut self.items[at] {
            Item::Answer { text, steps, .. } => (text, steps),
            Item::Mine { .. } | Item::Asked(_) | Item::Note(_) => unreachable!("`at` is an answer"),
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

    #[test]
    fn what_follows_a_question_is_an_answer_of_its_own() {
        let mut c = Chat::default();
        c.sent("a", "help");
        let ask = Event::Ask(Ask {
            id: "q".into(),
            kind: AskKind::Questions(vec![crate::event::Question {
                text: "Which one?".into(),
                options: vec![],
                many: false,
                secret: false,
            }]),
        });
        let quiet = Event::Step {
            id: "s".into(),
            title: String::new(),
        };
        let took = Event::Took("a".into());
        play(&mut c, &[took, Event::Text("First.".into()), quiet, ask]);
        c.sent("b", "and this");
        c.replied("q", &Reply::Answers(vec!["The red".into()]));
        assert_eq!(c.state(), State::Working);
        play(&mut c, &[Event::Text("Then.".into())]);
        assert_eq!(c.items[1], answer("First.", Some(End::Done)));
        let asked = vec![("Which one?".to_string(), "The red".to_string())];
        assert_eq!(c.items[2], Item::Asked(asked));
        assert_eq!(c.items[3], answer("Then.", None));
        assert!(matches!(&c.items[4], Item::Mine { id, .. } if id == "b"));
    }

    #[test]
    fn a_secret_answer_is_not_kept() {
        let mut c = Chat::default();
        let q = |text: &str, secret| crate::event::Question {
            text: text.into(),
            options: vec![],
            many: false,
            secret,
        };
        let kind = AskKind::Questions(vec![q("Name?", false), q("Key?", true)]);
        for how in [
            Reply::Answers(vec!["me".into(), "hunter2".into()]),
            Reply::Deny,
        ] {
            let ask = Ask {
                id: "q".into(),
                kind: kind.clone(),
            };
            play(&mut c, &[Event::Ask(ask)]);
            c.replied("q", &how);
        }
        let all = |a: &str, b: &str| {
            Item::Asked(vec![("Name?".into(), a.into()), ("Key?".into(), b.into())])
        };
        assert_eq!(c.items, [all("me", ANSWERED), all("", "")]);
    }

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
    fn a_message_taken_into_the_running_turn_has_its_answer_under_it() {
        let mut c = Chat::default();
        c.sent("a", "One");
        play(&mut c, &[Event::Took("a".into()), Event::Text("x".into())]);
        c.sent("b", "Two");
        c.sent("d", "Three");
        play(&mut c, &[Event::Took("b".into()), Event::Text("y".into())]);
        assert_eq!(c.items[1], answer("x", Some(End::Done)));
        assert_eq!(c.items[3], answer("y", None));
        assert!(matches!(&c.items[4], Item::Mine { id, .. } if id == "d"));
        // The third one gets a turn of its own.
        play(
            &mut c,
            &[
                Event::TurnEnd(End::Done),
                Event::Took("d".into()),
                Event::Text("z".into()),
                Event::TurnEnd(End::Done),
            ],
        );
        assert_eq!(c.items[3], answer("y", Some(End::Done)));
        assert_eq!(c.items[5], answer("z", Some(End::Done)));
        assert_eq!((c.items.len(), c.state()), (6, State::Idle));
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
