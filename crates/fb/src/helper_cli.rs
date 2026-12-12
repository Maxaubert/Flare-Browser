//! `FlareBrowser.exe --helper-hook` and `--helper-mcp` (plan PR 18): the two small programs Claude Code starts
//! from a shell in the terminal panel. They run before anything else in `main` (no window, no log, no
//! single-instance lock) and ask the running app over its helper pipe, with the pipe's name, the app's pid and
//! the token from the environment the panel gave the shell. With none of it they do nothing.

use std::io::{BufRead, Read, Write};
use std::time::Duration;

use serde_json::{Value, json};

use crate::helper;
use fb_win::names;

/// How long the hook waits for the app: a prompt must never hang on it.
const HOOK_WAIT: Duration = Duration::from_millis(1000);
/// The largest message the MCP server reads from Claude Code.
const LINE_MAX: usize = 1024 * 1024;

/// The pipe, the app's pid and the token, from the environment.
struct Link {
    pipe: String,
    pid: u32,
    token: String,
}

impl Link {
    fn from_env() -> Option<Self> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Some(Self {
            pipe: get(names::ENV_HELPER_PIPE)?,
            pid: get(names::ENV_HELPER_PID)?.parse().ok()?,
            token: get(names::ENV_HELPER_TOKEN)?,
        })
    }

    fn ask(&self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
        let line = helper::request_within(&self.token, method, params)?;
        match fb_win::helper_pipe::call(&self.pipe, self.pid, &line, wait) {
            Ok(a) => helper::parse_answer(&a),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The hooks. `kind` is the argument after `--helper-hook`: none for the prompt hook, [`helper::HOOK_STOP`] for
/// the stop hook (PR 25).
///
/// The prompt hook tells the app that Claude's turn began (its glow shows) and prints the front tab's note as
/// Claude Code's added context. The stop hook tells the app the turn ended and prints nothing. Silent on any failure
/// (the prompt goes on without it). Always exit code 0.
pub fn hook(kind: Option<&str>) -> u8 {
    // Claude Code sends the hook's input on stdin; it is not needed. Not read, so nothing can block on it.
    let Some(link) = Link::from_env() else {
        return 0;
    };
    if kind == Some(helper::HOOK_STOP) {
        let _ = link.ask("turn", json!({"phase": "stop"}), HOOK_WAIT);
        return 0;
    }
    if kind.is_some() {
        // A kind this exe does not know (a newer settings file): nothing.
        return 0;
    }
    // One request, so the prompt waits at most `HOOK_WAIT` (spec 4.2): the front tab's note, and the turn's start.
    if let Ok(page) = link.ask("page", json!({"turn": "start"}), HOOK_WAIT) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", helper::hook_output(&helper::hook_note(&page)));
        let _ = out.flush();
    }
    0
}

/// The MCP server: JSON-RPC, one message per line, on stdin and stdout, until stdin ends.
pub fn mcp() -> u8 {
    let link = Link::from_env();
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout().lock();
    let mut handle = |msg: &Value| {
        let mut ask = |method: &str, params: Value| match &link {
            Some(l) => {
                let wait = helper::tool_wait(method, &params);
                l.ask(method, params, wait)
            }
            None => Err("this is not a shell in Flare Browser's terminal panel".to_string()),
        };
        let mut actions = || {
            link.as_ref()
                .and_then(|l| l.ask("hello", json!({}), HOOK_WAIT * 2).ok())
                .is_some_and(|h| h["actions"] == true)
        };
        helper::mcp_handle(msg, &mut ask, &mut actions)
    };
    serve_lines(&mut input, &mut out, LINE_MAX, &mut handle);
    0
}

/// One line read by [`next_line`].
#[derive(Debug, PartialEq, Eq)]
enum Line {
    /// A whole line (its `\n` kept, when it had one).
    Msg(Vec<u8>),
    /// A line longer than the limit: the rest of it was skipped, the next line is untouched.
    TooLong,
    /// The input ended (or broke).
    End,
}

/// The next line of `input`, at most `max` bytes before its `\n`. A longer line is skipped to its end in bounded
/// chunks, so the message after it is read whole.
fn next_line(input: &mut impl BufRead, max: usize) -> Line {
    let mut buf = Vec::new();
    match input
        .by_ref()
        .take(max as u64 + 1)
        .read_until(b'\n', &mut buf)
    {
        Ok(0) | Err(_) => return Line::End,
        Ok(_) => {}
    }
    if buf.last() == Some(&b'\n') {
        return if buf.len() - 1 > max {
            Line::TooLong
        } else {
            Line::Msg(buf)
        };
    }
    if buf.len() <= max {
        // The input ended without a line end.
        return Line::Msg(buf);
    }
    // Too long and its end not reached yet: skip to it, a bounded chunk at a time.
    loop {
        let mut chunk = Vec::new();
        match input.by_ref().take(64 * 1024).read_until(b'\n', &mut chunk) {
            Ok(0) | Err(_) => return Line::TooLong,
            Ok(_) if chunk.last() == Some(&b'\n') => return Line::TooLong,
            Ok(_) => {}
        }
    }
}

/// The MCP server's loop: each line a JSON-RPC message for `handle`, each answer one line on `out`. A line too long
/// or not JSON gets a JSON-RPC error (its id cannot be known), so the caller never waits for it.
fn serve_lines(
    input: &mut impl BufRead,
    out: &mut impl Write,
    max: usize,
    handle: &mut dyn FnMut(&Value) -> Option<Value>,
) {
    let error = |code: i64, message: &str| json!({"jsonrpc": "2.0", "id": null, "error": {"code": code, "message": message}});
    loop {
        let answer = match next_line(input, max) {
            Line::End => return,
            Line::TooLong => Some(error(-32600, "request too large")),
            Line::Msg(buf) => match serde_json::from_slice::<Value>(&buf) {
                Ok(msg) => handle(&msg),
                Err(_) if String::from_utf8_lossy(&buf).trim().is_empty() => None,
                Err(_) => Some(error(-32700, "parse error")),
            },
        };
        if let Some(a) = answer {
            let _ = writeln!(out, "{a}");
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(input: &[u8], max: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut handle = |m: &Value| Some(json!({"id": m["id"].clone(), "result": "ok"}));
        serve_lines(&mut &input[..], &mut out, max, &mut handle);
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn a_line_one_byte_too_long_does_not_eat_the_next_message() {
        // 11 bytes and its line end, with a limit of 10: refused, and the message after it is answered.
        let long = format!("{}\n", "x".repeat(11));
        let input = format!("{long}{{\"id\":7}}\n");
        let out = lines(input.as_bytes(), 10);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].contains("-32600"), "{out:?}");
        assert!(out[1].contains("\"id\":7"), "{out:?}");
    }

    #[test]
    fn a_much_longer_line_is_skipped_to_its_end() {
        let input = format!("{}\n{{\"id\":8}}\n", "y".repeat(200_000));
        let out = lines(input.as_bytes(), 10);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].contains("-32600"));
        assert!(out[1].contains("\"id\":8"));
    }

    #[test]
    fn short_lines_blank_lines_and_bad_json() {
        let out = lines(b"{\"id\":1}\n\n  \nnot json\n{\"id\":2}", 100);
        assert_eq!(out.len(), 3, "{out:?}");
        assert!(out[0].contains("\"id\":1"));
        assert!(out[1].contains("-32700"));
        assert!(out[2].contains("\"id\":2"));
        // Exactly the limit is fine.
        let out = lines(b"{\"id\":3}\n", 8);
        assert!(out[0].contains("\"id\":3"), "{out:?}");
    }
}
