//! A new terminal tab that starts an AI tool waits behind a loading cover until the tool has drawn its first screen
//! (PR 30; Max, 2026-12-07, verbatim: "when i now open the terminal with claude it still shows me the empty terminal
//! then loads claude i want it to have claude open immediately when i open the terminal, maybe open it in the
//! background immediately on browser launch and for new tabs maybe show a loading icon instead of the blank terminal
//! until its loaded").
//!
//! The start command is typed into the shell (`term_prefs::start_bytes`), so the screen first shows the shell's
//! prompt and the command's echo. The tool is there when something shows below that echo, the screen switches to the
//! alternate screen, or the echo is gone from a screen that is not blank (the tool cleared it and drew its own). The
//! newline right after Enter is not enough: the rows below the echo must hold text. A start that never draws (a
//! command that hangs) lets the cover go after [`TIMEOUT`], and a tab whose shell failed shows its error at once.

use std::time::{Duration, Instant};

/// The longest the cover stays.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// A tab's wait for its start command.
#[derive(Clone, Debug)]
pub struct Loading {
    /// The tool's name for "Starting <name>...".
    pub name: String,
    /// What the echo of the command holds (its first word).
    word: String,
    since: Instant,
    /// The echo has been seen.
    seen: bool,
}

impl Loading {
    /// A wait for `command` (the typed bytes, Enter included), named `name`.
    pub fn new(command: &[u8], name: &str, now: Instant) -> Self {
        Self {
            name: name.to_string(),
            word: echo_word(command),
            since: now,
            seen: false,
        }
    }

    /// One look at the screen: true when the wait is over.
    pub fn done(&mut self, rows: &[String], alt_screen: bool, failed: bool, now: Instant) -> bool {
        if failed || now.duration_since(self.since) >= TIMEOUT {
            return true;
        }
        let (seen, ready) = step(self.seen, rows, &self.word, alt_screen);
        self.seen = seen;
        ready
    }

    /// The text of the loading cover.
    pub fn label(&self) -> String {
        format!("Starting {}...", self.name)
    }
}

/// The command's first word, as the shell echoes it (an empty command: none, so only the timeout or a failure ends
/// the wait).
pub fn echo_word(command: &[u8]) -> String {
    String::from_utf8_lossy(command)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The readiness rule over the screen's rows (top to bottom): `seen` is whether the echo was seen at an earlier look.
/// Gives (the echo seen by now, the tool is ready).
pub fn step(seen: bool, rows: &[String], word: &str, alt_screen: bool) -> (bool, bool) {
    if word.is_empty() {
        return (seen, false);
    }
    // The first row with the word: a fresh tab's screen holds the prompt and the echo first, and the tool's own output
    // (an error that names the command) comes below it.
    let echo = rows.iter().position(|r| r.contains(word));
    let seen = seen || echo.is_some();
    if !seen {
        return (false, false);
    }
    if alt_screen {
        return (true, true);
    }
    let ready = match echo {
        Some(i) => rows[i + 1..].iter().any(|r| !r.trim().is_empty()),
        // The echo is gone: the tool cleared the screen; ready once it drew something.
        None => rows.iter().any(|r| !r.trim().is_empty()),
    };
    (true, ready)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn the_echo_word_is_the_command_s_first_word() {
        assert_eq!(echo_word(b"claude\r"), "claude");
        assert_eq!(
            echo_word(b"Start-Sleep -Milliseconds 2500; Write-Output ok\r"),
            "Start-Sleep"
        );
        assert_eq!(echo_word(b"  \r"), "");
    }

    #[test]
    fn a_blank_screen_or_the_prompt_alone_is_not_ready() {
        assert_eq!(
            step(false, &rows(&["", "", ""]), "claude", false),
            (false, false)
        );
        assert_eq!(
            step(
                false,
                &rows(&["PS C:\\Users\\me> ", "", ""]),
                "claude",
                false
            ),
            (false, false),
            "the prompt before the echo"
        );
    }

    #[test]
    fn the_newline_after_enter_is_not_ready() {
        let r = rows(&["PS C:\\Users\\me> claude", "", ""]);
        assert_eq!(step(false, &r, "claude", false), (true, false));
    }

    #[test]
    fn text_below_the_echo_is_ready() {
        let r = rows(&["PS C:\\Users\\me> claude", "", " Welcome to the tool", ""]);
        assert_eq!(step(false, &r, "claude", false), (true, true));
        let err = rows(&["PS> agy", "agy: The term 'agy' is not recognized", ""]);
        assert_eq!(
            step(false, &err, "agy", false),
            (true, true),
            "an error shows too"
        );
    }

    #[test]
    fn the_alternate_screen_is_ready_once_the_echo_was_seen() {
        assert_eq!(step(true, &rows(&["", ""]), "claude", true), (true, true));
        assert_eq!(
            step(false, &rows(&["", ""]), "claude", true),
            (false, false),
            "not before the echo (the shell's own repaint)"
        );
    }

    #[test]
    fn a_cleared_screen_redrawn_by_the_tool_is_ready() {
        assert_eq!(
            step(true, &rows(&["", "", ""]), "claude", false),
            (true, false)
        );
        assert_eq!(
            step(
                true,
                &rows(&["> ", "  ? for shortcuts", ""]),
                "claude",
                false
            ),
            (true, true)
        );
    }

    #[test]
    fn the_wait_ends_on_a_failure_or_after_the_timeout() {
        let t0 = Instant::now();
        let mut l = Loading::new(b"claude\r", "Claude", t0);
        assert_eq!(l.label(), "Starting Claude...");
        let blank = rows(&["", ""]);
        assert!(!l.done(&blank, false, false, t0 + Duration::from_secs(1)));
        assert!(l.done(&blank, false, true, t0 + Duration::from_secs(1)));
        assert!(l.done(&blank, false, false, t0 + TIMEOUT));
        let mut empty = Loading::new(b"\r", "x", t0);
        assert!(!empty.done(&rows(&["PS> ", "text"]), true, false, t0));
    }

    #[test]
    fn the_echo_seen_once_is_kept() {
        let t0 = Instant::now();
        let mut l = Loading::new(b"claude\r", "Claude", t0);
        assert!(!l.done(&rows(&["PS> claude", ""]), false, false, t0));
        // The tool cleared the screen and drew its box.
        assert!(l.done(&rows(&["+------+", "| >    |"]), false, false, t0));
    }
}
