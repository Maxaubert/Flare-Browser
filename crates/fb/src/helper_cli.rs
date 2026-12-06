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
/// How long a tool waits (the app itself gives up on a page after 10 seconds).
const TOOL_WAIT: Duration = Duration::from_secs(15);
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
        let line = helper::request(&self.token, method, params);
        match fb_win::helper_pipe::call(&self.pipe, self.pid, &line, wait) {
            Ok(a) => helper::parse_answer(&a),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The prompt hook: prints the front tab's note as Claude Code's added context. Silent on any failure (the
/// prompt goes on without it). Always exit code 0.
pub fn hook() -> u8 {
    // Claude Code sends the hook's input on stdin; it is not needed. Not read, so nothing can block on it.
    let Some(link) = Link::from_env() else {
        return 0;
    };
    if let Ok(page) = link.ask("page", json!({}), HOOK_WAIT) {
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
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match input
            .by_ref()
            .take(LINE_MAX as u64 + 1)
            .read_until(b'\n', &mut buf)
        {
            Ok(0) | Err(_) => return 0,
            Ok(_) => {}
        }
        if buf.len() > LINE_MAX {
            // Too long: skip the rest of the line.
            let mut rest = Vec::new();
            if input.read_until(b'\n', &mut rest).is_err() {
                return 0;
            }
            continue;
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&buf) else {
            if String::from_utf8_lossy(&buf).trim().is_empty() {
                continue;
            }
            let e = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}});
            let _ = writeln!(out, "{e}");
            let _ = out.flush();
            continue;
        };
        let mut ask = |method: &str, params: Value| match &link {
            Some(l) => l.ask(method, params, TOOL_WAIT),
            None => Err("this is not a shell in Flare Browser's terminal panel".to_string()),
        };
        let mut navigation = || {
            link.as_ref()
                .and_then(|l| l.ask("hello", json!({}), HOOK_WAIT * 2).ok())
                .is_some_and(|h| h["navigation"] == true)
        };
        if let Some(answer) = helper::mcp_handle(&msg, &mut ask, &mut navigation) {
            let _ = writeln!(out, "{answer}");
            let _ = out.flush();
        }
    }
}
