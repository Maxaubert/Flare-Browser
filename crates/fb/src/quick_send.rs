//! The quick message bar's send (docs/quick-message.md 2.1): the safety gates, the bytes, and the hold of a text
//! while the AI session starts. Pure: the window's side is `quick_glue.rs`, the write `term::Panel::send_text`.
//!
//! The text is written into the terminal tab as one bracketed paste, then Enter apart a moment later, so the AI
//! tool's input box reads the Enter as a submit and not as a new line in the paste. It is written only when all hold:
//! the tab is there, has not ended and is not starting its tool; a Claude Code session runs in it (the helper's MCP
//! server, which Claude Code starts and which ends with it, said it runs in this tab and still runs); the program asked
//! for bracketed paste (DECSET 2004); and no permission prompt or question menu waits (the helper's hooks say so).
//! Else a card says why. Bracketed paste alone is no proof of Claude: bash, zsh, fish and Python's prompt turn it on
//! too, and there an Enter would run the text as a command.

use std::time::Duration;

/// The Enter that submits the text, written apart from the paste.
pub const SUBMIT: &[u8] = b"\r";
/// How long after the paste the Enter goes.
pub const ENTER_AFTER: Duration = Duration::from_millis(80);
/// The longest a text is held while the session starts (the start's own wait, `term_ready::TIMEOUT`).
pub const HOLD_MAX: Duration = crate::term_ready::TIMEOUT;

/// How long after an "Other" pick its text goes (the picker opens its field first).
pub const OTHER_AFTER: Duration = Duration::from_millis(150);

/// Whether the question card's picks were checked against a live Claude Code: that a digit both selects and submits
/// an option in its picker, and that Other is the number after the options. Not yet (docs/quick-message.md 2.3): until
/// it is, a question card offers no picks, only "Open terminal".
pub const PICKER_KEYS_CONFIRMED: bool = false;

/// The key a question card's pick types into Claude Code's picker: the option's number, 1 to 9 (the picker's own
/// number keys, see [`PICKER_KEYS_CONFIRMED`]). None for any other number.
pub fn pick_key(n: usize) -> Option<Vec<u8>> {
    (1..=9)
        .contains(&n)
        .then(|| vec![b'0' + u8::try_from(n).unwrap_or(0)])
}

/// A question card may type its pick: a question menu waits, and the tab in front is ready (a Claude Code session
/// runs in it, with bracketed paste on), so a digit never lands in a bare shell.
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
    /// A Claude Code session runs in it: the helper's MCP server said so and still runs (`Panel::ai_started`).
    pub live: bool,
    /// An agent with no hooks runs but has not settled yet: bracketed paste has not been on for
    /// `term::AGENT_SETTLE` since its process came up (its start screen may still take keys).
    pub starting: bool,
    /// An agent with no hooks shows one of its start or approval prompts ([`START_PROMPTS`]) on the screen's last
    /// rows: a paste and Enter would answer it.
    pub prompt: bool,
}

/// What the start screens of the agents with no hooks say when they wait for a choice (Codex's folder trust and its
/// sign-in, an update notice). An Enter typed into one makes the choice for the person, so the bar holds its text
/// while one shows, and then refuses it with "is waiting for you". Lower case. Not yet checked against a real Codex or
/// Antigravity start (docs/quick-message.md 2.7, open).
pub const START_PROMPTS: &[&str] = &[
    "allow codex to work in this folder",
    "do you trust",
    "trust the files",
    "trust this folder",
    "press enter to continue",
    "sign in with chatgpt",
    "update available",
];

/// How many of the screen's last rows are looked at for [`START_PROMPTS`].
pub const PROMPT_ROWS: usize = 14;

/// One of [`START_PROMPTS`] shows in `rows` (the screen's last rows).
pub fn start_prompt<S: AsRef<str>>(rows: &[S]) -> bool {
    rows.iter().any(|r| {
        let r = r.as_ref().to_lowercase();
        START_PROMPTS.iter().any(|p| r.contains(p))
    })
}

/// What the screen's last rows say of a `/model` line typed before a text ([`after_model_line`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelLine {
    /// Nothing yet: the line is still being taken, or the session answers in words the bar does not know.
    Quiet,
    /// Claude Code took it ("Set model to ...", "Kept model as ...").
    Taken,
    /// It asks "Switch model?" first (it does in a conversation that is cached for the model before), and an Enter says
    /// Yes: a text pasted now is lost, and its Enter answers.
    AsksYes,
    /// The same question with another row marked (the person moved it): it is theirs to answer.
    Asks,
}

/// What `rows` (the screen's last rows) say of the line `line` (`/model opus`). Words seen in Claude Code 2.1.358.
pub fn after_model_line<S: AsRef<str>>(rows: &[S], line: &str) -> ModelLine {
    let low: Vec<String> = rows.iter().map(|r| r.as_ref().to_lowercase()).collect();
    let marked = |r: &String| r.trim_start().starts_with('\u{276f}');
    if let Some(q) = low.iter().rposition(|r| r.trim() == "switch model?") {
        // The question's own rows, and nothing under them: its marked answer is the last marked row there is.
        if let Some(row) = low[q..].iter().rev().find(|r| marked(r)) {
            if row.contains("1. yes, switch") {
                return ModelLine::AsksYes;
            }
            if row.contains("2. no") {
                return ModelLine::Asks;
            }
        }
    }
    let line = line.to_lowercase();
    let typed = low.iter().rposition(|r| r.contains(&line));
    let said = ["set model to", "kept model"];
    match typed {
        Some(i) if low[i..].iter().any(|r| said.iter().any(|w| r.contains(w))) => ModelLine::Taken,
        _ => ModelLine::Quiet,
    }
}

/// How long a text waits behind its `/model` line for a session that says nothing of it, and how long for one that
/// asks "Switch model?".
pub const LINE_QUIET: Duration = Duration::from_millis(2500);
pub const LINE_ASKS: Duration = Duration::from_secs(10);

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
    t.tab && !t.ended && !t.loading && t.live && t.bracketed && !t.starting && !t.prompt
}

/// The card's "Start Claude" may type the start command into the tab's shell: a live tab with no session and no
/// tool starting, and no program in it that asked for bracketed paste (that may be Claude whose helper is not
/// connected, which would take the word as a prompt).
pub fn may_type_start(t: &TabFacts) -> bool {
    t.tab && !t.ended && !t.loading && !t.live && !t.bracketed
}

/// Why a text was not sent: the card the window shows, with its one button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A shell with no AI tool in it (the tool exited): "Start Claude".
    NotRunning,
    /// A program that asked for bracketed paste runs, but no Claude Code session said it runs there (another program,
    /// a shell such as bash that turns bracketed paste on, or Claude started without the helper): "Open terminal".
    NotLinked,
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
    if s.waiting || (t.live && t.prompt) {
        return Verdict::Refuse(Refusal::Waiting);
    }
    match (t.live, t.bracketed) {
        // An agent with no hooks that came up a moment ago: its start screen may still take the keys.
        (true, true) if t.starting => Verdict::Hold,
        (true, true) => Verdict::Send { queued: s.busy },
        // Claude Code runs but has not drawn its input box yet.
        (true, false) => Verdict::Hold,
        (false, true) => Verdict::Refuse(Refusal::NotLinked),
        (false, false) => Verdict::Refuse(Refusal::NotRunning),
    }
}

/// One look at a held text, `held` after it was held: write it, keep holding, or give up with a card. The tool may
/// say it runs, or turn bracketed paste on, a moment after its first screen, so a tab that is not ready yet is waited
/// for, up to [`HOLD_MAX`]. A tab that went away while held is not started again.
pub fn held(t: &TabFacts, s: &SessionFacts, held: Duration) -> Verdict {
    // A start prompt of an agent with no hooks may be answered by the person in a moment: waited for too.
    if t.live && t.prompt && !s.waiting && held < HOLD_MAX {
        return Verdict::Hold;
    }
    match decide(t, s) {
        Verdict::Send { queued } => Verdict::Send { queued },
        Verdict::Refuse(Refusal::Waiting) => Verdict::Refuse(Refusal::Waiting),
        Verdict::Start => Verdict::Refuse(Refusal::NotRunning),
        _ if held < HOLD_MAX => Verdict::Hold,
        Verdict::Refuse(why) => Verdict::Refuse(why),
        Verdict::Hold => Verdict::Refuse(Refusal::NotRunning),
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
        live: true,
        starting: false,
        prompt: false,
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
            live: false,
            ..READY
        };
        assert!(!ready(&shell));
        assert_eq!(decide(&shell, &IDLE), Verdict::Refuse(Refusal::NotRunning));
        assert!(may_type_start(&shell));
    }

    /// Review of PR 36: bash (readline 8.1+), zsh, fish and Python's prompt turn bracketed paste on too, so a WSL
    /// tab back at its bash prompt after Claude exited must not get the text, nor the start command.
    #[test]
    fn a_shell_with_bracketed_paste_but_no_session_never_gets_the_text() {
        let bash = TabFacts {
            live: false,
            ..READY
        };
        assert!(!ready(&bash));
        assert_eq!(decide(&bash, &IDLE), Verdict::Refuse(Refusal::NotLinked));
        let busy = SessionFacts { busy: true, ..IDLE };
        assert_eq!(decide(&bash, &busy), Verdict::Refuse(Refusal::NotLinked));
        let waiting = SessionFacts {
            waiting: true,
            ..IDLE
        };
        assert!(!may_pick(&bash, &waiting));
        assert!(!may_type_start(&bash));
        // Claude Code runs (its server said so) but has not turned bracketed paste on yet: held, not refused.
        let starting = TabFacts {
            bracketed: false,
            ..READY
        };
        assert_eq!(decide(&starting, &IDLE), Verdict::Hold);
        assert!(!may_type_start(&starting));
        assert!(!may_type_start(&READY));
    }

    /// Review of PR 52: an agent with no hooks that just came up, or shows a start prompt, never gets the paste and
    /// its Enter (the Enter would make the prompt's choice for the person).
    #[test]
    fn a_hookless_agent_s_start_screen_never_gets_the_text() {
        let starting = TabFacts {
            starting: true,
            ..READY
        };
        assert!(!ready(&starting));
        assert_eq!(decide(&starting, &IDLE), Verdict::Hold);
        let s = Duration::from_secs(1);
        assert_eq!(held(&starting, &IDLE, s), Verdict::Hold);
        assert_eq!(
            held(&starting, &IDLE, HOLD_MAX),
            Verdict::Refuse(Refusal::NotRunning)
        );
        let prompt = TabFacts {
            prompt: true,
            ..READY
        };
        assert!(!ready(&prompt));
        assert_eq!(decide(&prompt, &IDLE), Verdict::Refuse(Refusal::Waiting));
        // Held: the person may answer it in a moment.
        assert_eq!(held(&prompt, &IDLE, s), Verdict::Hold);
        assert_eq!(
            held(&prompt, &IDLE, HOLD_MAX),
            Verdict::Refuse(Refusal::Waiting)
        );
        assert!(start_prompt(&[
            "",
            "  Do you trust the files in this folder?"
        ]));
        assert!(start_prompt(&[
            "> 1. Yes, allow Codex to work in this folder"
        ]));
        assert!(!start_prompt(&["args: -m gpt-6", "stand-in ready"]));
        assert!(!start_prompt::<&str>(&[]));
    }

    /// A text sent with another model in a running conversation was lost in this question (2026-12-26).
    #[test]
    fn the_switch_model_question_is_seen() {
        let ask = [
            "\u{276f} /model haiku",
            "  Switch model?",
            "  Your next response will be slower and use more tokens",
            "  \u{276f} 1. Yes, switch to Haiku 5.5",
            "    2. No, go back",
            "  enter to confirm \u{b7} esc to cancel",
        ];
        assert_eq!(after_model_line(&ask, "/model haiku"), ModelLine::AsksYes);
        let mut no = ask;
        no[3] = "    1. Yes, switch to Haiku 5.5";
        no[4] = "  \u{276f} 2. No, go back";
        assert_eq!(after_model_line(&no, "/model haiku"), ModelLine::Asks);
        let taken = [
            "\u{276f} /model haiku",
            "  \u{23bf}  Set model to Haiku 5.5 and saved as your default for new sessions",
            "\u{276f}",
        ];
        assert_eq!(after_model_line(&taken, "/model haiku"), ModelLine::Taken);
        // An answer to an older line is not this one's; a talk about the question is not the question.
        let older = [
            "\u{276f} /model opus",
            "  Set model to Opus 5.6",
            "\u{276f} /model haiku",
        ];
        assert_eq!(after_model_line(&older, "/model haiku"), ModelLine::Quiet);
        let talk = [
            "It asks",
            "Switch model?",
            "and you say 1. Yes, switch",
            "\u{276f}",
        ];
        assert_eq!(after_model_line(&talk, "/model haiku"), ModelLine::Quiet);
        assert_eq!(
            after_model_line::<&str>(&[], "/model haiku"),
            ModelLine::Quiet
        );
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
        assert!(!may_type_start(&ended));
        let loading = TabFacts {
            loading: true,
            bracketed: false,
            live: false,
            ..READY
        };
        assert_eq!(decide(&loading, &IDLE), Verdict::Hold);
        assert!(!may_type_start(&loading));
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
            live: false,
            ..READY
        };
        assert_eq!(held(&loading, &IDLE, s), Verdict::Hold);
        // The cover went but the tool has not turned bracketed paste on yet: still held.
        let early = TabFacts {
            bracketed: false,
            ..READY
        };
        assert_eq!(held(&early, &IDLE, s), Verdict::Hold);
        // Bracketed paste on, but its session has not said it runs yet: still held.
        let unlinked = TabFacts {
            live: false,
            ..READY
        };
        assert_eq!(held(&unlinked, &IDLE, s), Verdict::Hold);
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
        assert_eq!(
            held(&unlinked, &IDLE, HOLD_MAX),
            Verdict::Refuse(Refusal::NotLinked)
        );
        let shell = TabFacts {
            bracketed: false,
            live: false,
            ..READY
        };
        assert_eq!(
            held(&shell, &IDLE, HOLD_MAX),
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
