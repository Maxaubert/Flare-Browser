//! The quick message bar's send (docs/quick-message.md 2.1): the safety gates, the bytes, and the hold of a text
//! while the AI session starts. Pure: the window's side is `quick_glue.rs`, the write `term::Panel::send_text`.
//!
//! The text is written into the terminal tab as one bracketed paste, then Enter apart a moment later, so the AI
//! tool's input box reads the Enter as a submit and not as a new line in the paste. It is written only when all hold:
//! the tab is there, has not ended and is not starting its tool; the program asked for bracketed paste (DECSET 2004:
//! Claude Code does, a bare shell prompt does not, so the text never runs as a shell command); and no permission
//! prompt or question menu waits (the helper's hooks say so). Else a card says why.

use std::time::Duration;

/// The Enter that submits the text, written apart from the paste.
pub const SUBMIT: &[u8] = b"\r";
/// How long after the paste the Enter goes.
pub const ENTER_AFTER: Duration = Duration::from_millis(80);
/// The longest a text is held while the session starts (the start's own wait, `term_ready::TIMEOUT`).
pub const HOLD_MAX: Duration = crate::term_ready::TIMEOUT;
/// What the bar starts when there is no session: Claude, through the helper's shim, whatever new terminal tabs start
/// with.
pub const START_COMMAND: &[u8] = b"claude\r";
/// The tool's name on the terminal's loading cover for that start.
pub const START_NAME: &str = "Claude";

/// How long after an "Other" pick its text goes (the picker opens its field first).
pub const OTHER_AFTER: Duration = Duration::from_millis(150);

/// The key a question card's pick types into Claude Code's picker: the option's number, 1 to 9 (the picker's own
/// number keys; checked against the hooks reference only, not a live Claude Code). None for any other number.
pub fn pick_key(n: usize) -> Option<Vec<u8>> {
    (1..=9)
        .contains(&n)
        .then(|| vec![b'0' + u8::try_from(n).unwrap_or(0)])
}

/// A question card may type its pick: a question menu waits, and the tab in front is there, not starting and not
/// ended, with the AI tool's bracketed paste on (so a digit never lands in a bare shell).
pub fn may_pick(t: &TabFacts, s: &SessionFacts) -> bool {
    s.waiting && ready(t)
}

/// The paste's bytes: the text with its line ends as CR and no control characters (so no escape in it can end the
/// paste early), between the bracketed-paste marks.
pub fn paste(text: &str) -> Vec<u8> {
    crate::term::paste_bytes(text, true)
}

/// What the terminal panel says of its tab in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabFacts {
    /// There is a tab.
    pub tab: bool,
    /// Its shell ended.
    pub ended: bool,
    /// It waits for its start command's tool (`term_ready`).
    pub loading: bool,
    /// The program in it asked for bracketed paste.
    pub bracketed: bool,
}

/// What the rest of the window knows of the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionFacts {
    /// A permission prompt or a question menu waits for the person (the helper's hooks; docs/quick-message.md 2.3).
    pub waiting: bool,
    /// A turn of the AI is running (between its prompt hook and its stop hook): Claude Code queues the text.
    pub busy: bool,
}

/// The tab can take the paste now.
pub fn ready(t: &TabFacts) -> bool {
    t.tab && !t.ended && !t.loading && t.bracketed
}

/// Why a text was not sent: the card the window shows, with its one button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A shell with no AI tool in it (the tool exited, or another program runs): "Start Claude".
    NotRunning,
    /// A permission prompt or question waits in the terminal: "Open terminal".
    Waiting,
}

/// What to do with a text now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Write it. `queued`: a turn runs, so the AI takes it after (the bar says "Queued").
    Send { queued: bool },
    /// There is no session: start one hidden, and hold the text until it is ready.
    Start,
    /// The session is starting: hold the text.
    Hold,
    /// Do not write it; show the card.
    Refuse(Refusal),
}

/// The gate at Enter.
pub fn decide(t: &TabFacts, s: &SessionFacts) -> Verdict {
    if !t.tab || t.ended {
        return Verdict::Start;
    }
    if t.loading {
        return Verdict::Hold;
    }
    if s.waiting {
        return Verdict::Refuse(Refusal::Waiting);
    }
    if !t.bracketed {
        return Verdict::Refuse(Refusal::NotRunning);
    }
    Verdict::Send { queued: s.busy }
}

/// One look at a held text, `held` after it was held: write it, keep holding, or give up with a card. The tool may
/// turn bracketed paste on a moment after its first screen, so a tab that is ready but has no bracketed paste is
/// waited for too, up to [`HOLD_MAX`]. A tab that went away while held is not started again.
pub fn held(t: &TabFacts, s: &SessionFacts, held: Duration) -> Verdict {
    match decide(t, s) {
        Verdict::Send { queued } => Verdict::Send { queued },
        Verdict::Refuse(Refusal::Waiting) => Verdict::Refuse(Refusal::Waiting),
        Verdict::Start => Verdict::Refuse(Refusal::NotRunning),
        Verdict::Hold | Verdict::Refuse(Refusal::NotRunning) if held < HOLD_MAX => Verdict::Hold,
        Verdict::Hold | Verdict::Refuse(Refusal::NotRunning) => {
            Verdict::Refuse(Refusal::NotRunning)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: TabFacts = TabFacts {
        tab: true,
        ended: false,
        loading: false,
        bracketed: true,
    };
    const IDLE: SessionFacts = SessionFacts {
        waiting: false,
        busy: false,
    };

    #[test]
    fn the_paste_is_one_bracketed_paste_with_no_enter_and_no_escapes() {
        assert_eq!(paste("hi"), b"\x1b[200~hi\x1b[201~".to_vec());
        // Lines are CR inside the paste: a new line in the tool's box, never a submit.
        assert_eq!(paste("a\nb\r\nc"), b"\x1b[200~a\rb\rc\x1b[201~".to_vec());
        // A text cannot end the paste early or send its own keys: escapes and other controls are dropped.
        let evil = paste("x\x1b[201~rm -rf .\r\x03\x7f");
        assert_eq!(evil, b"\x1b[200~x[201~rm -rf .\r\x1b[201~".to_vec());
        assert_eq!(evil.iter().filter(|&&b| b == 0x1b).count(), 2);
        assert_eq!(paste("tab\there"), b"\x1b[200~tab\there\x1b[201~".to_vec());
        assert_eq!(
            String::from_utf8(paste("blå ✓")).unwrap(),
            "\x1b[200~blå ✓\x1b[201~"
        );
        assert_eq!(SUBMIT, b"\r");
    }

    #[test]
    fn a_ready_tool_gets_the_text_and_a_busy_one_queues_it() {
        assert!(ready(&READY));
        assert_eq!(decide(&READY, &IDLE), Verdict::Send { queued: false });
        let busy = SessionFacts { busy: true, ..IDLE };
        assert_eq!(decide(&READY, &busy), Verdict::Send { queued: true });
    }

    #[test]
    fn a_bare_shell_never_gets_the_text() {
        let shell = TabFacts {
            bracketed: false,
            ..READY
        };
        assert!(!ready(&shell));
        assert_eq!(decide(&shell, &IDLE), Verdict::Refuse(Refusal::NotRunning));
    }

    #[test]
    fn a_waiting_prompt_refuses_the_text() {
        let waiting = SessionFacts {
            waiting: true,
            ..IDLE
        };
        assert_eq!(decide(&READY, &waiting), Verdict::Refuse(Refusal::Waiting));
    }

    #[test]
    fn no_session_starts_one_and_a_starting_one_holds_the_text() {
        assert_eq!(decide(&TabFacts::default(), &IDLE), Verdict::Start);
        let ended = TabFacts {
            ended: true,
            ..READY
        };
        assert_eq!(decide(&ended, &IDLE), Verdict::Start);
        assert!(!ready(&ended));
        let loading = TabFacts {
            loading: true,
            bracketed: false,
            ..READY
        };
        assert_eq!(decide(&loading, &IDLE), Verdict::Hold);
        assert!(!ready(&TabFacts {
            loading: true,
            ..READY
        }));
    }

    #[test]
    fn a_pick_is_one_digit_and_only_while_a_menu_waits() {
        assert_eq!(pick_key(1), Some(b"1".to_vec()));
        assert_eq!(pick_key(9), Some(b"9".to_vec()));
        assert_eq!(pick_key(0), None);
        assert_eq!(pick_key(10), None);
        let waiting = SessionFacts {
            waiting: true,
            ..IDLE
        };
        assert!(may_pick(&READY, &waiting));
        // No menu waits: a digit would be typed into the prompt.
        assert!(!may_pick(&READY, &IDLE));
        // A bare shell or an ended tab never gets one.
        let shell = TabFacts {
            bracketed: false,
            ..READY
        };
        assert!(!may_pick(&shell, &waiting));
        let ended = TabFacts {
            ended: true,
            ..READY
        };
        assert!(!may_pick(&ended, &waiting));
    }

    #[test]
    fn a_held_text_goes_once_the_tool_is_ready_or_gives_up_after_the_wait() {
        let s = Duration::from_secs(1);
        let loading = TabFacts {
            loading: true,
            bracketed: false,
            ..READY
        };
        assert_eq!(held(&loading, &IDLE, s), Verdict::Hold);
        // The cover went but the tool has not turned bracketed paste on yet: still held.
        let early = TabFacts {
            bracketed: false,
            ..READY
        };
        assert_eq!(held(&early, &IDLE, s), Verdict::Hold);
        assert_eq!(held(&READY, &IDLE, s), Verdict::Send { queued: false });
        // The wait is over: the card.
        assert_eq!(
            held(&early, &IDLE, HOLD_MAX),
            Verdict::Refuse(Refusal::NotRunning)
        );
        assert_eq!(
            held(&loading, &IDLE, HOLD_MAX),
            Verdict::Refuse(Refusal::NotRunning)
        );
        // The tab went away: not started again.
        assert_eq!(
            held(&TabFacts::default(), &IDLE, s),
            Verdict::Refuse(Refusal::NotRunning)
        );
        // A prompt came up: the card at once.
        let waiting = SessionFacts {
            waiting: true,
            ..IDLE
        };
        assert_eq!(held(&READY, &waiting, s), Verdict::Refuse(Refusal::Waiting));
    }
}
