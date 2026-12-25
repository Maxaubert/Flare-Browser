//! The errors of a page this PC serves itself (localhost), heard through the DevTools domains Runtime and Log: failed
//! `console` calls, uncaught exceptions and failed requests. Only a tab's page at a local address is watched
//! ([`crate::url::is_local_url`]), and only while its document is there: each new document begins with
//! [`IssueNews::Cleared`]. No other site ever runs with the domains on for this.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::Value;
use webview2_com::ContentLoadingEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::BOOL;

use crate::backend::{IssueKind, IssueNews, PageIssue, ViewSink, WebEvent};
use crate::bridge::{call, get_string, hear_start};
use crate::runtime_use::RuntimeUse;
use crate::url::is_local_url;

const TEXT_MAX: usize = 500;
const URL_MAX: usize = 300;
/// The errors sent in full a second; the rest only count.
const PER_SECOND: u32 = 50;
/// The errors of one document that are counted one by one; after them they are counted in lots.
const ONE_BY_ONE: u32 = 200;
/// No more of one event is read (UTF-16 characters): a page may log a text of any size.
const EVENT_MAX: usize = 64 * 1024;
/// The engine keeps what a page logs and throws while the domain is on: it is told to let go after this many.
const RELEASE_EVERY: u32 = 100;
const CONSOLE_CALL: &str = "Runtime.consoleAPICalled";
const EXCEPTION: &str = "Runtime.exceptionThrown";
const LOG_ENTRY: &str = "Log.entryAdded";

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The first place of a stack trace: its address and line (from 1).
fn first_place(stack: &Value) -> Option<(&str, u32)> {
    let f = stack["callFrames"].get(0)?;
    Some((f["url"].as_str()?, line_of(&f["lineNumber"])))
}

/// A line as people count it (the engine counts from 0).
fn line_of(v: &Value) -> u32 {
    let n = v.as_u64().and_then(|n| u32::try_from(n).ok());
    n.map_or(0, |n| n.saturating_add(1))
}

fn issue(kind: IssueKind, text: &str, url: &str, line: u32) -> Option<PageIssue> {
    if url.starts_with("chrome-extension://") {
        return None;
    }
    Some(PageIssue {
        kind,
        text: cut(text, TEXT_MAX),
        url: cut(url, URL_MAX),
        line,
    })
}

/// A logged value as text.
fn shown(v: &Value) -> String {
    match &v["value"] {
        Value::String(s) => s.clone(),
        Value::Null => (v["description"].as_str())
            .or(v["type"].as_str())
            .unwrap_or_default()
            .to_string(),
        other => other.to_string(),
    }
}

/// The event may be an error, by its text alone: most are plain logs, and those are not read.
fn may_be_error(name: &str, json: &str) -> bool {
    match name {
        CONSOLE_CALL => json.contains(r#""type":"error""#) || json.contains(r#""type":"assert""#),
        LOG_ENTRY => json.contains(r#""level":"error""#) && !json.contains("403 (Blocked)"),
        _ => true,
    }
}

/// An error whose event is too long to be read.
fn too_long(name: &str) -> PageIssue {
    PageIssue {
        kind: if name == EXCEPTION {
            IssueKind::Exception
        } else {
            IssueKind::Console
        },
        text: "An error with a very long text".to_string(),
        url: String::new(),
        line: 0,
    }
}

/// A `Runtime.consoleAPICalled` event: the error it is, if it is one.
fn console(json: &str) -> Option<PageIssue> {
    let v: Value = serde_json::from_str(json).ok()?;
    let kind = v["type"].as_str()?;
    if !matches!(kind, "error" | "assert") {
        return None;
    }
    let mut text = if kind == "assert" {
        "Assertion failed: "
    } else {
        ""
    }
    .to_string();
    for (i, a) in v["args"].as_array()?.iter().take(8).enumerate() {
        if i > 0 {
            text.push(' ');
        }
        text.push_str(&cut(&shown(a), TEXT_MAX));
    }
    let (url, line) = first_place(&v["stackTrace"]).unwrap_or_default();
    issue(IssueKind::Console, &text, url, line)
}

/// A `Runtime.exceptionThrown` event.
fn exception(json: &str) -> Option<PageIssue> {
    let v: Value = serde_json::from_str(json).ok()?;
    let d = &v["exceptionDetails"];
    let mut text = d["text"].as_str().unwrap_or("Uncaught").to_string();
    if d["exception"].is_object() {
        // An error's description is its message and then its stack.
        let what = shown(&d["exception"]);
        let first = what.lines().next().unwrap_or_default();
        if !text.contains(first) {
            text = format!("{text} {first}");
        }
    }
    let (url, line) = first_place(&d["stackTrace"]).unwrap_or((
        d["url"].as_str().unwrap_or_default(),
        line_of(&d["lineNumber"]),
    ));
    issue(IssueKind::Exception, &text, url, line)
}

/// A `Log.entryAdded` event: a request that failed, or an error of the engine's own (a refused script). Not a missing
/// `favicon.ico` (every page is asked for one), nor what the ad blocker stopped.
fn log_entry(json: &str) -> Option<PageIssue> {
    let v: Value = serde_json::from_str(json).ok()?;
    let e = &v["entry"];
    if e["level"] != "error" {
        return None;
    }
    let (text, url) = (e["text"].as_str()?, e["url"].as_str().unwrap_or_default());
    let kind = if e["source"] == "network" {
        let path = url.split(['?', '#']).next().unwrap_or_default();
        if path.ends_with("/favicon.ico") || text.ends_with("403 (Blocked)") {
            return None;
        }
        IssueKind::Request
    } else {
        IssueKind::Console
    };
    let line = if kind == IssueKind::Request {
        0
    } else {
        line_of(&e["lineNumber"])
    };
    issue(kind, text, url, line)
}

/// A page may throw thousands of errors a second: how many are sent on.
#[derive(Clone, Copy, Debug, Default)]
struct Pace {
    second: Option<Instant>,
    in_second: u32,
    /// Errors of this document, and those not told yet.
    all: u32,
    owed: u32,
}

/// What to say of one more error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Say {
    /// All of it, and first that so many more came.
    Full(u32),
    Count(u32),
    Nothing,
}

impl Pace {
    /// One more error would be told in full now: only then is it worth reading.
    fn full(&self, now: Instant) -> bool {
        self.in_second < PER_SECOND
            || self
                .second
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1))
    }

    fn one_more(&mut self, now: Instant) -> Say {
        self.all = self.all.saturating_add(1);
        let over = |t: Instant| now.saturating_duration_since(t) >= Duration::from_secs(1);
        if self.second.is_none_or(over) {
            self.second = Some(now);
            self.in_second = 0;
        }
        if self.in_second < PER_SECOND {
            self.in_second += 1;
            return Say::Full(std::mem::take(&mut self.owed));
        }
        self.owed += 1;
        if self.all <= ONE_BY_ONE || self.owed >= PER_SECOND {
            return Say::Count(std::mem::take(&mut self.owed));
        }
        Say::Nothing
    }
}

/// Reads one DevTools event's parameters.
type Read = fn(&str) -> Option<PageIssue>;

/// Watches the page `webview` of a tab from now on.
pub(crate) fn watch(webview: &ICoreWebView2, runtime: Rc<RuntimeUse>, sink: ViewSink) {
    let pace = Rc::new(Cell::new(Pace::default()));
    // Each new document says so here before its first script runs, a reload too. The engine's own error page is none.
    {
        let (runtime, pace, sink) = (Rc::clone(&runtime), Rc::clone(&pace), sink.clone());
        let h = ContentLoadingEventHandler::create(Box::new(move |w, args| {
            let Some(w) = w else { return Ok(()) };
            let mut error_page = BOOL(0);
            if let Some(a) = args {
                // SAFETY: `a` is the live argument of this callback; `error_page` is a valid out value.
                let _ = unsafe { a.IsErrorPage(&mut error_page) };
            }
            // SAFETY: `w` is the live sender of this callback.
            let url = get_string(|p| unsafe { w.Source(p) });
            let want = is_local_url(&url) && !error_page.as_bool();
            if want || runtime.watching() {
                pace.set(Pace::default());
                sink.send(|tab| WebEvent::Issue {
                    tab,
                    news: IssueNews::Cleared,
                });
            }
            runtime.set_watch(&w, want);
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
        let _ = unsafe { webview.add_ContentLoading(&h, &mut token) };
    }
    // In a flood the errors over the limit are counted unread.
    let say = Rc::new(move |read: &dyn Fn() -> Option<PageIssue>| {
        let (now, mut p) = (Instant::now(), pace.get());
        let i = if p.full(now) {
            let Some(i) = read() else { return };
            Some(i)
        } else {
            None
        };
        let news = p.one_more(now);
        pace.set(p);
        let send = |news: IssueNews| sink.send(|tab| WebEvent::Issue { tab, news });
        match (news, i) {
            (Say::Full(more), Some(i)) => {
                if more > 0 {
                    send(IssueNews::More(more));
                }
                send(IssueNews::Add(i));
            }
            (Say::Full(more), None) => send(IssueNews::More(more + 1)),
            (Say::Count(n), _) => send(IssueNews::More(n)),
            (Say::Nothing, _) => {}
        }
    });
    let events: [(&'static str, Read); 3] = [
        (CONSOLE_CALL, console),
        (EXCEPTION, exception),
        (LOG_ENTRY, log_entry),
    ];
    // What the page logged and threw since the engine let go of it: both are kept in the same group.
    let kept = Rc::new(Cell::new(0u32));
    for (name, read) in events {
        let (runtime, say, kept) = (Rc::clone(&runtime), Rc::clone(&say), Rc::clone(&kept));
        hear_start(webview, name, EVENT_MAX, move |w, json, end| {
            // The bridge has the domain on for pages of its own: those are not watched.
            if !runtime.watching() {
                return;
            }
            if name != LOG_ENTRY {
                kept.set(kept.get() + 1);
                if kept.get() >= RELEASE_EVERY {
                    kept.set(0);
                    let group = r#"{"objectGroup":"console"}"#;
                    call(w, "Runtime.releaseObjectGroup", group, |_| {});
                }
            }
            // The names are in the order of the alphabet: a call's `type` is its last.
            let told = match end.as_deref() {
                Some(end) if name == CONSOLE_CALL => end,
                _ => json.as_str(),
            };
            if may_be_error(name, told) {
                say(&|| {
                    if end.is_some() {
                        Some(too_long(name))
                    } else {
                        read(&json)
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(i: Option<PageIssue>) -> Option<(IssueKind, String, String, u32)> {
        i.map(|i| (i.kind, i.text, i.url, i.line))
    }

    #[test]
    fn a_console_error_is_read_and_a_log_is_not() {
        let place =
            r#""stackTrace":{"callFrames":[{"url":"http://localhost:1/a.js","lineNumber":3}]}"#;
        let e = |kind: &str, args: &str| {
            parts(console(&format!(
                r#"{{"type":"{kind}","args":[{args}],{place}}}"#
            )))
        };
        assert_eq!(
            e(
                "error",
                r#"{"type":"string","value":"bad"},{"type":"number","value":3},{"type":"object","description":"Object"},{"type":"undefined"}"#
            ),
            Some((
                IssueKind::Console,
                "bad 3 Object undefined".into(),
                "http://localhost:1/a.js".into(),
                4
            ))
        );
        assert_eq!(
            e("assert", r#"{"type":"string","value":"x"}"#).unwrap().1,
            "Assertion failed: x"
        );
        assert_eq!(
            e("log", r#"{"type":"string","value":"\"type\":\"error\""}"#),
            None
        );
        assert_eq!(e("warning", ""), None);
        // What is read at all, by the text alone.
        assert!(may_be_error(CONSOLE_CALL, r#"{"type":"error","args":[]}"#));
        assert!(!may_be_error(
            CONSOLE_CALL,
            r#"{"type":"log","args":[{"type":"object","subtype":"error"}]}"#
        ));
        assert!(may_be_error(EXCEPTION, "{}"));
        assert!(!may_be_error(
            LOG_ENTRY,
            r#"{"entry":{"level":"error","text":"a status of 403 (Blocked)"}}"#
        ));
        assert_eq!(parts(console("nope")), None);
    }

    #[test]
    fn an_exception_is_its_message_and_place() {
        let i = exception(
            r#"{"exceptionDetails":{"text":"Uncaught","lineNumber":9,"url":"http://localhost:1/x","exception":{"type":"object","description":"TypeError: no\n    at f (x:1)"},"stackTrace":{"callFrames":[{"url":"http://localhost:1/b.js","lineNumber":0}]}}}"#,
        );
        assert_eq!(
            parts(i),
            Some((
                IssueKind::Exception,
                "Uncaught TypeError: no".into(),
                "http://localhost:1/b.js".into(),
                1
            ))
        );
        // One with no stack (a syntax error) has its own place; one of an extension is not the page's.
        let i = exception(
            r#"{"exceptionDetails":{"text":"Uncaught","lineNumber":9,"url":"http://localhost:1/x","exception":{"value":"text"}}}"#,
        );
        assert_eq!(
            parts(i).map(|p| (p.1, p.3)),
            Some(("Uncaught text".into(), 10))
        );
        assert!(
            exception(
                r#"{"exceptionDetails":{"text":"Uncaught","url":"chrome-extension://a/b.js"}}"#
            )
            .is_none()
        );
    }

    #[test]
    fn a_failed_request_counts_and_a_missing_icon_or_a_blocked_ad_does_not() {
        let e = |source: &str, level: &str, text: &str, url: &str| {
            parts(log_entry(&format!(
                r#"{{"entry":{{"source":"{source}","level":"{level}","text":"{text}","url":"{url}","lineNumber":0}}}}"#
            )))
        };
        let gone = "Failed to load resource: the server responded with a status of 404 (Not Found)";
        assert_eq!(
            e("network", "error", gone, "http://localhost:1/a.png"),
            Some((
                IssueKind::Request,
                gone.into(),
                "http://localhost:1/a.png".into(),
                0
            ))
        );
        assert_eq!(
            e(
                "network",
                "error",
                gone,
                "http://localhost:1/favicon.ico?v=2"
            ),
            None
        );
        let blocked =
            "Failed to load resource: the server responded with a status of 403 (Blocked)";
        assert_eq!(e("network", "error", blocked, "http://ads.test/a.js"), None);
        assert_eq!(e("network", "warning", gone, ""), None);
        assert_eq!(
            e("security", "error", "Refused", "http://localhost:1/").map(|p| p.0),
            Some(IssueKind::Console)
        );
    }

    #[test]
    fn long_texts_are_cut() {
        let long = "x".repeat(2000);
        let i = issue(IssueKind::Console, &long, &long, 1).unwrap();
        assert_eq!((i.text.len(), i.url.len()), (TEXT_MAX, URL_MAX));
    }

    #[test]
    fn a_flood_is_counted_and_not_sent() {
        let t = Instant::now();
        let mut p = Pace::default();
        let (mut full, mut told, mut events) = (0, 0, 0);
        for n in 0..10_000 {
            assert_eq!(p.full(t), n < PER_SECOND, "read only what is sent");
            match p.one_more(t) {
                Say::Full(n) => {
                    full += 1;
                    told += 1 + n;
                    events += 1;
                }
                Say::Count(n) => {
                    told += n;
                    events += 1;
                }
                Say::Nothing => {}
            }
        }
        assert_eq!(full, PER_SECOND);
        assert!(told > 10_000 - PER_SECOND, "{told}");
        assert!(events < 500, "{events}");
        // The next second tells the rest with its first one.
        assert!(p.full(t + Duration::from_secs(1)));
        let Say::Full(rest) = p.one_more(t + Duration::from_secs(1)) else {
            panic!("the next second is sent in full");
        };
        assert_eq!(told + rest, 10_000);
    }
}
