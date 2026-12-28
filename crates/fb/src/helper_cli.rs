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
/// How many times the MCP server tries to tell the app its session (once at its start, then before its next
/// messages until the app answered).
const SESSION_TRIES: u32 = 4;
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
        let term = std::env::var(names::ENV_TERM_ID).ok();
        let params = helper::with_term(method, params, term.as_deref());
        let params = helper::with_sender(method, params, term.as_deref(), std::process::id());
        let line = helper::request_within(&self.token, method, params)?;
        match fb_win::helper_pipe::call(&self.pipe, self.pid, &line, wait) {
            Ok(a) => helper::parse_answer(&a),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The hooks. `kind` is the argument after `--helper-hook`: none for the prompt hook, [`helper::HOOK_STOP`] for
/// the stop hook (PR 25), [`helper::HOOK_ASK`] and [`helper::HOOK_ASKED`] around Claude's question, and
/// [`helper::HOOK_NOTIFY`] for Claude Code's notifications (docs/quick-message.md 2.3).
///
/// The prompt hook tells the app that Claude's turn began (its glow shows) and prints the front tab's note as
/// Claude Code's added context. The others tell the app what happened and print nothing: no decision, so Claude's own
/// picker and prompts work as ever. Silent on any failure (the prompt goes on without it). Always exit code 0.
pub fn hook(kind: Option<&str>) -> u8 {
    let Some(link) = Link::from_env() else {
        return 0;
    };
    let mut ask = |method: &str, params: Value| link.ask(method, params, HOOK_WAIT);
    let mut input = |wait: Duration| read_input(std::io::stdin(), INPUT_MAX, wait);
    let mut out = std::io::stdout().lock();
    run_hook(kind, &mut input, &mut ask, &mut transcript_tail, &mut out);
    0
}

/// The most bytes of a hook's input read (Claude Code's JSON on stdin), and of a transcript's tail.
const INPUT_MAX: usize = 256 * 1024;
/// How long the stop and question hooks wait for their input: with the pipe's [`HOOK_WAIT`] well inside the hook's
/// 5 seconds.
const INPUT_WAIT: Duration = Duration::from_secs(2);
/// How long the prompt hook waits for its input: the prompt waits on it.
const PROMPT_INPUT_WAIT: Duration = Duration::from_millis(500);

/// One hook run: `input` reads the hook's input (waiting at most the time given), `ask` sends one request to the app,
/// `tail` reads a transcript's tail, `out` is the hook's stdout. Only the prompt hook prints; a kind this exe does not
/// know (a newer settings file) reads nothing, sends nothing and prints nothing.
fn run_hook(
    kind: Option<&str>,
    input: &mut dyn FnMut(Duration) -> Value,
    ask: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
    tail: &mut dyn FnMut(&str) -> Option<String>,
    out: &mut dyn Write,
) {
    match kind {
        // One request, so the prompt waits at most `HOOK_WAIT` (spec 4.2): the front tab's note, and the turn's start.
        None => {
            let params = helper::prompt_params(&input(PROMPT_INPUT_WAIT));
            if let Ok(page) = ask("page", params) {
                let _ = writeln!(out, "{}", helper::hook_output(&helper::hook_note(&page)));
                let _ = out.flush();
            }
        }
        // A stop goes on every path (a broken or late input too), or the turn would never end in the app.
        Some(helper::HOOK_STOP) => {
            let params = helper::stop_params(&input(INPUT_WAIT), tail);
            let _ = ask("turn", params);
        }
        Some(helper::HOOK_ASK) => {
            if let Some(params) = helper::question_params(&input(INPUT_WAIT)) {
                let _ = ask("question", params);
            }
        }
        Some(helper::HOOK_ASKED) => {
            let _ = ask("question", json!({"phase": "done"}));
        }
        Some(helper::HOOK_NOTIFY) => {
            let _ = ask("notice", helper::notice_params(&input(INPUT_WAIT)));
        }
        // Its input is not needed: that a permission prompt opens is all the app is told.
        Some(helper::HOOK_PERMIT) => {
            let _ = ask("notice", json!({"kind": helper::PERMISSION_ASKED}));
        }
        Some(_) => {}
    }
}

/// The hook's input: one JSON value from `reader`, at most `max` bytes, waited for at most `wait`. It is read on a
/// thread, a chunk at a time, and parsed as the chunks come, so it needs no end of input; a late, broken or larger
/// input is `Null` (the thread is left behind: the hook ends soon after).
fn read_input(reader: impl Read + Send + 'static, max: usize, wait: Duration) -> Value {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    let end = std::time::Instant::now() + wait;
    let mut got = Vec::new();
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        // sync-ok: a hook's own small process, never the app's UI thread; bounded by `wait`.
        match rx.recv_timeout(left) {
            Ok(chunk) => {
                got.extend_from_slice(&chunk);
                if got.len() > max {
                    return Value::Null;
                }
                if let Ok(v) = serde_json::from_slice::<Value>(&got) {
                    return v;
                }
            }
            // The input ended (or the time ran out): what came, if it is whole.
            Err(_) => return serde_json::from_slice(&got).unwrap_or(Value::Null),
        }
    }
}

/// The last reply in the tail of the transcript at `path` (its last [`INPUT_MAX`] bytes; a `.jsonl` file only).
fn transcript_tail(path: &str) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    let path = std::path::Path::new(path);
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
    {
        return None;
    }
    // sync-ok: a hook's own small process; one capped read of a local file.
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.seek(SeekFrom::End(0)).ok()?;
    f.seek(SeekFrom::Start(len.saturating_sub(INPUT_MAX as u64)))
        .ok()?;
    // A transcript that grew since the seek is read to the same length.
    let bytes = fb_guard::read_capped(f.take(INPUT_MAX as u64), INPUT_MAX as u64).ok()?;
    helper::last_reply(&String::from_utf8_lossy(&bytes))
}

/// The MCP server: JSON-RPC, one message per line, on stdin and stdout, until stdin ends.
pub fn mcp() -> u8 {
    let link = Link::from_env();
    // The app is told this process runs in its terminal tab: it lives exactly as long as the Claude Code session that
    // started it, which is the quick message bar's proof that Claude (not a bare shell) runs there. A busy app may
    // miss the first word, so it is said again before the next messages, a few times at most.
    let session = link.as_ref().and_then(|_| {
        let term = std::env::var(names::ENV_TERM_ID).ok();
        helper::session_request(term.as_deref(), std::process::id())
    });
    let mut tries = 0;
    let mut tell = || {
        let (Some(l), Some(params)) = (&link, &session) else {
            return;
        };
        if tries < SESSION_TRIES {
            tries += 1;
            if l.ask("session", params.clone(), HOOK_WAIT).is_ok() {
                tries = SESSION_TRIES;
            }
        }
    };
    tell();
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout().lock();
    let mut handle = |msg: &Value| {
        tell();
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

    /// One hook run with a fake app: the requests sent, and what the hook printed.
    fn run(kind: Option<&str>, input: Value) -> (Vec<(String, Value)>, String) {
        let mut sent = Vec::new();
        let mut out = Vec::new();
        let mut give = move |_: Duration| input.clone();
        let mut ask = |m: &str, p: Value| {
            sent.push((m.to_string(), p));
            Ok(json!({"tab": "t1", "title": "T", "url": "https://e.x/", "quick": true}))
        };
        let mut tail = |_: &str| Some("from the transcript".to_string());
        run_hook(kind, &mut give, &mut ask, &mut tail, &mut out);
        (sent, String::from_utf8(out).unwrap())
    }

    #[test]
    fn only_the_prompt_hook_prints() {
        let (sent, out) = run(None, json!({"prompt": "find a\ncable"}));
        assert_eq!(
            sent,
            [(
                "page".to_string(),
                json!({"turn": "start", "prompt": "findacable"})
            )]
        );
        let v: Value = serde_json::from_str(out.trim()).unwrap();
        let note = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(note.ends_with(helper::QUICK_RULE), "{note}");

        // The stop hook: Claude's last message, nothing printed (Claude Code could read output as a decision).
        let (sent, out) = run(
            Some(helper::HOOK_STOP),
            json!({"last_assistant_message": "Done."}),
        );
        assert_eq!(
            sent,
            [(
                "turn".to_string(),
                json!({"phase": "stop", "message": "Done."})
            )]
        );
        assert!(out.is_empty());
        // A late or broken input still ends the turn; the transcript is read when the field is missing.
        let (sent, _) = run(Some(helper::HOOK_STOP), Value::Null);
        assert_eq!(sent, [("turn".to_string(), json!({"phase": "stop"}))]);
        let (sent, _) = run(
            Some(helper::HOOK_STOP),
            json!({"transcript_path": "a.jsonl"}),
        );
        assert_eq!(sent[0].1["message"], "from the transcript");

        // The question before and after, and a notification: one request each, nothing printed.
        let q = json!({"tool_input": {"questions": [{"question": "Which?", "options": [{"label": "A"}]}]}});
        let (sent, out) = run(Some(helper::HOOK_ASK), q);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "question");
        assert_eq!(sent[0].1["phase"], "open");
        assert!(out.is_empty());
        // No question in the input: nothing sent.
        let (sent, _) = run(Some(helper::HOOK_ASK), Value::Null);
        assert!(sent.is_empty());
        let (sent, out) = run(Some(helper::HOOK_ASKED), Value::Null);
        assert_eq!(sent, [("question".to_string(), json!({"phase": "done"}))]);
        assert!(out.is_empty());
        let (sent, out) = run(
            Some(helper::HOOK_NOTIFY),
            json!({"notification_type": "permission_prompt", "message": "Claude needs your permission"}),
        );
        assert_eq!(sent[0].0, "notice");
        assert_eq!(sent[0].1["kind"], "permission_prompt");
        assert!(out.is_empty());
        // The permission hook: at once, no input read, no decision printed (Claude Code's prompt shows as ever).
        let mut sent = Vec::new();
        let mut out = Vec::new();
        run_hook(
            Some(helper::HOOK_PERMIT),
            &mut |_: Duration| panic!("no input is read"),
            &mut |m: &str, p: Value| {
                sent.push((m.to_string(), p));
                Ok(json!({}))
            },
            &mut |_: &str| None,
            &mut out,
        );
        assert_eq!(
            sent,
            [(
                "notice".to_string(),
                json!({"kind": helper::PERMISSION_ASKED})
            )]
        );
        assert!(out.is_empty());

        // A kind this exe does not know: nothing at all.
        let (sent, out) = run(Some("future-kind"), json!({}));
        assert!(sent.is_empty() && out.is_empty());
    }

    /// A reader that gives its bytes, then never ends (Claude Code may keep stdin open).
    struct Open(Vec<u8>);

    impl Read for Open {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                std::thread::park();
                return Ok(0);
            }
            let n = buf.len().min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }

    #[test]
    fn the_input_is_read_within_its_limits() {
        let wait = Duration::from_secs(2);
        // A whole value is taken as it comes, with no end of input.
        let t0 = std::time::Instant::now();
        let v = read_input(Open(br#"{"prompt": "hi"}"#.to_vec()), 1024, wait);
        assert_eq!(v["prompt"], "hi");
        assert!(t0.elapsed() < wait, "{:?}", t0.elapsed());
        // A value in many chunks.
        let big = json!({"last_assistant_message": "x".repeat(200_000)}).to_string();
        let v = read_input(Open(big.clone().into_bytes()), INPUT_MAX, wait);
        assert_eq!(
            v["last_assistant_message"].as_str().map(str::len),
            Some(200_000)
        );
        // Too large: nothing.
        assert_eq!(read_input(Open(big.into_bytes()), 1000, wait), Value::Null);
        // A cut value that never ends: nothing, after the wait.
        let t0 = std::time::Instant::now();
        let v = read_input(
            Open(b"{\"prompt\": \"h".to_vec()),
            1024,
            Duration::from_millis(200),
        );
        assert_eq!(v, Value::Null);
        assert!(t0.elapsed() >= Duration::from_millis(200));
        // An input that ends at once.
        assert_eq!(read_input(&b""[..], 1024, wait), Value::Null);
    }

    #[test]
    fn the_transcript_s_tail_is_read_from_a_jsonl_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let line = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "The end."}]}});
        // Lines well past the tail's size before the reply.
        let filler = format!("{}\n", json!({"type": "system", "x": "y".repeat(1000)})).repeat(400);
        let f = dir.path().join("t.jsonl");
        std::fs::write(&f, format!("{filler}{line}\n")).unwrap();
        assert_eq!(
            transcript_tail(f.to_str().unwrap()).as_deref(),
            Some("The end.")
        );
        let txt = dir.path().join("t.txt");
        std::fs::write(&txt, format!("{line}\n")).unwrap();
        assert_eq!(transcript_tail(txt.to_str().unwrap()), None);
        assert_eq!(
            transcript_tail(dir.path().join("none.jsonl").to_str().unwrap()),
            None
        );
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
